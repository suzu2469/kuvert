// 判断待ちキュー（DecisionQueue）の共通のデータと判断
//
// 各ワークフローの仕様（choose-action.qnt など）がこれを import する。ワークフローをまたいで守る性質と
// シナリオは decision-queue.qnt にある。流れの説明は README.md と各ワークフローの文書。
// 検査（このフォルダーで実行する）:
//   quint typecheck queue.qnt
//
// 仕様に書いたこと / 書かなかったこと:
// - 時刻は秒の整数（Time）。現在時刻は依存（Clock）から受け取り、ここでは引数にする。
// - 文字列の中身（本文・下書き・回答・指示・直しの文章）は Quint では区別しない。空か空白だけか（isBlank）と、
//   等しいかだけを使う。
// - 通知の本文と AI の説明文（信頼できない入力）は、どの判断の入力にもしない。だから Item には本文の項目を置いていない。
//   提案の説明（ProposalNote: 理由と Linear でやること）は画面に出すために Proposal に持つが、どの判断の関数も読まない。
//   選べる操作は項目の種類（ItemKind。各ソースの取り込みが決める）だけで決まる。
// - 項目の種類ごとに持つもの（下書きは Thread・Mail・完了報告・停止、質問は Clarify）は、ここでは1つのレコードに
//   まとめた。Rust では種類ごとの enum にする（合意のまとめの「Rust への対応」）。
// - ソースの参照（SourceRef）は、Hermes に返事をするのに要るもの（セッション）だけを書いた。実際は Linear の
//   通知 ID、Hermes の prompt_id・execution_generation・質問の qid も持つ（infrastructure が使う）。
module queue {

  type Result[ok, err] = Ok(ok) | Err(err)

  // =====================================================================
  // データ（data）
  // =====================================================================

  type ItemId = str
  type EntryId = int
  /// 秒
  type Time = int
  /// AI のモデルの名前（空でない。既定は claude-opus-5-5）
  type ModelId = str

  /// ソース（Source）
  type Source = GitHub | Gmail | Slack | Linear | ClaudeCode | Hermes

  /// 項目の種類（ItemKind）= 許可の要求 OR レビュー依頼 OR スレッド OR エージェントの質問 OR メール
  ///   OR 課題 OR CI の失敗 OR マージ可能 OR 束ねたお知らせ OR エージェントの完了報告 OR エージェントの停止・エラー
  type ItemKind =
    | Permission | Review | Thread | Clarify | Mail | Issue | Ci | MergeReady | Bundle
    | TurnEnded | AgentStopped

  /// 操作の種類（ActionKind）。スヌーズは時刻を伴うので別のコマンド（snooze-item.qnt）。「開く」はドメインの操作ではない。
  /// 状態の変更（SetStatus）は、Linear に書かないので外した（A3）
  type ActionKind =
    | Approve | Merge | SendReply | React
    | Allow | Deny | AllowForSession | AnswerAgent | SendInstruction
    | Rerun | MarkDone | Archive | ArchiveAll

  /// 質問（Question）= 選択肢のある質問 OR 自由に書く質問
  type Question = ChoiceQuestion | FreeQuestion

  /// 未確認の下書き（UnconfirmedDraft）。ない（NoDraft）OR 下書きの文面
  type Draft = NoDraft | DraftText(str)

  /// ソースの参照（SourceRef）= Hermes のセッション OR それ以外
  type SourceRef = HermesSession(str) | OtherRef

  /// 判断待ちの項目（Item）
  type Item = {
    id: ItemId,
    source: Source,
    kind: ItemKind,
    // 破壊的変更を含む許可の要求か（取り込みが決める）
    destructive: bool,
    draft: Draft,
    questions: List[Question],
    // 質問の番号 → 回答
    answers: int -> str,
    sourceRef: SourceRef,
    // 後回しにしたか（スキップ。表示の並び順で、後回しにしていない項目の後ろに並ぶ）
    skipped: bool,
  }

  /// 操作の中身（Content）= なし OR 返信の本文 OR エージェントへの回答 OR エージェントへの次の指示
  type Content = NoContent | ReplyBody(str) | AgentAnswers(int -> str) | Instruction(str)

  /// スヌーズの選択肢（SnoozeOption）
  type SnoozeOption = InOneHour | Tonight | TomorrowMorning | NextWeek

  /// 猶予中・確定済みの操作（Operation）= 型付きの操作と中身 OR スヌーズ（選んだ選択肢と、いつまで）。
  /// 選択肢は監査ログに出すためだけに持つ（判断には使わない）
  type Operation = Act({ kind: ActionKind, content: Content }) | SnoozeUntil({ option: SnoozeOption, until: Time })

  /// 直しの文章（Correction）= なし（最初の提案）OR 直しの文章（空・空白だけは不可）
  type Correction = NoCorrection | CorrectionText(str)

  /// Linear でやること（LinearTodo）= なし OR コメントの下書きと状態の案（合意 B6）。写して Linear で開くだけで、
  /// kuvert は Linear に書かない（A3）。どちらかが空でもよい
  type LinearTodo = NoLinearTodo | LinearSteps({ comment: str, state: str })

  /// 提案の説明（ProposalNote）。AI の理由（「承認を推奨。理由は〜」）と Linear でやること。どちらも AI の出力で、
  /// 表示するだけの信頼できない文。どの判断の関数も読まない（確認・猶予・送る中身は kind と content だけで決まる）
  type ProposalNote = { rationale: str, linearTodo: LinearTodo }

  /// AI の提案（Proposal）。型付きの操作と中身、どのモデルで作ったか、何回目の作り直しか、どの直しで作ったか、
  /// 画面に出す説明
  type Proposal = { kind: ActionKind, content: Content, model: ModelId, revision: int, correction: Correction, note: ProposalNote }

  /// 提案を作れなかった理由（ProposalFailure）= 呼び出しに失敗した（通信・API・キーがない）
  ///   OR 応答の形が崩れていた OR 表にない操作だった OR 中身が操作に合わない（空の本文、未回答の選択肢など）
  type ProposalFailure = CallFailed | MalformedAnswer | ActionNotInTable | ContentInvalid

  /// 項目の提案の状態（ProposalState）= まだない OR 提案がある OR 作れなかった（手で処理する）
  type ProposalState = NoProposal | Proposed(Proposal) | ProposalFailed(ProposalFailure)

  /// 操作の出どころ（Basis）= 手で選んだ OR AI の提案をそのまま承認した（その提案つき）
  type Basis = ByHand | ByProposal(Proposal)

  /// 設定で確認を外せる区分（ConfirmCategory）= エージェントへの回答 OR 片付け
  type Category = AgentCategory | HousekeepingCategory

  /// 確認の決まり（ConfirmPolicy）= いつも確認する OR 設定に従う
  type ConfirmPolicy = AlwaysConfirm | BySetting(Category)

  /// 設定（Settings）。送る前の確認（区分ごと）、取り消しの猶予（5・10・30 秒）、提案を作るモデル
  type Settings = { confirm: Category -> bool, grace: Time, model: ModelId }

  /// 確認ダイアログで見せるもの（Preview）。見せた中身（content）が、そのまま確定する中身になる
  type Preview = { item: Item, kind: ActionKind, content: Content, basis: Basis }

  /// 送る前の確認（Awaiting）= 開いていない OR プレビューを見せている
  type Awaiting = NoDialog | Showing(Preview)

  /// 猶予中の操作（PendingAction）。index はキューで項目があった位置（取り消したら戻す）
  type Pending = { entryId: EntryId, item: Item, operation: Operation, index: int, endsAt: Time }
  type PendingSlot = NothingPending | GraceRunning(Pending)

  /// スヌーズ中の項目（SnoozedItem）
  type SnoozedItem = { item: Item, until: Time }

  /// 監査ログの記録の状態 = 猶予中 OR 確定 OR 取り消し
  type EntryState = EntryPending | EntryFinalized | EntryUndone

  /// 確認を通ったか = 確認ダイアログで見せた中身つき OR 確認が要らなかった
  type Confirmation = ConfirmedInDialog(Content) | NoDialogNeeded

  /// 外部への反映（Reflection）= まだ（反映しない操作もこのまま）OR 届いた OR 送れなかった（再送できる）
  ///   OR 答えられなかった（Hermes 側で解消済み。送らなかった、または受け付けられなかった）。
  /// 「届いた」は、各サービスに反映する（apply-to-source.qnt）が、送信が受け付けられた後にだけ書く
  type Reflection = NotReflected | Reflected | SendFailed | NotAnswerable

  /// 監査ログの記録（AuditEntry）
  type LogEntry = {
    id: EntryId,
    itemId: ItemId,
    source: Source,
    sourceRef: SourceRef,
    operation: Operation,
    state: EntryState,
    confirmation: Confirmation,
    basis: Basis,
    reflection: Reflection,
    // 猶予を始めた時刻（監査ログに出す）
    at: Time,
    endsAt: Time,
  }

  /// ソースの接続（Connection）= 接続済み OR 再認証が必要
  type Connection = Connected | NeedsReauth

  /// 他のワークフローに知らせるイベント
  type QueueEvent =
    // 操作が確定した → 各サービスに反映する（apply-to-source.qnt。今回は Hermes への返事だけ）
    | ActionFinalized({ entryId: EntryId, itemId: ItemId, source: Source, operation: Operation })
    // ソースに再接続した → 取り込み（Linear なら、すぐに読みに行く）
    | SourceReconnected(Source)
    // 項目を取り込んだ → 提案を作る
    | ItemIngested(ItemId)

  /// 保存される状態（1つのトランザクションで、まとめて書き込む）
  type Db = {
    queue: List[Item],
    awaiting: Awaiting,
    pending: PendingSlot,
    finalized: Set[ItemId],
    snoozed: List[SnoozedItem],
    // 解消済み: Hermes 側で解消された待ちで、キュー・スヌーズ中から外した項目
    dismissed: Set[ItemId],
    // Hermes 側で解消された待ち（この項目には返事を送らない）
    resolvedWaits: Set[ItemId],
    // 項目ごとの AI の提案（ないキーは「まだない」）
    proposals: ItemId -> ProposalState,
    // Linear の読み取りのカーソル（この番号までの通知は処理した）
    linearCursor: int,
    log: List[LogEntry],
    sources: Source -> Connection,
    settings: Settings,
  }

  /// ワークフローが成功したときに保存するもの: 新しい状態と、出すイベント
  type Saved = { db: Db, events: List[QueueEvent] }

  pure val GRACE_CHOICES: Set[Time] = Set(5, 10, 30)
  pure val DEFAULT_MODEL: ModelId = "claude-opus-5-5"

  // =====================================================================
  // 共通の判断（どのワークフローからも使う純粋関数）
  // =====================================================================

  /// 項目の種類で選べる操作（各ソースの取り込みが決める表。本文の中身でも AI の提案でも増えない）
  pure def actionsFor(kind: ItemKind): Set[ActionKind] =
    match kind {
      | Permission => Set(Allow, Deny, AllowForSession)
      | Review => Set(Approve, MarkDone)
      | Thread => Set(SendReply, React, MarkDone)
      | Clarify => Set(AnswerAgent)
      | Mail => Set(SendReply, Archive)
      | Issue => Set(MarkDone)
      | Ci => Set(Rerun, MarkDone)
      | MergeReady => Set(Merge, MarkDone)
      | Bundle => Set(ArchiveAll)
      | TurnEnded => Set(SendInstruction, MarkDone)
      | AgentStopped => Set(SendInstruction, MarkDone)
    }

  /// スヌーズできる種類か（束ねたお知らせはまとめてアーカイブするだけ）
  pure def isSnoozable(kind: ItemKind): bool =
    match kind {
      | Permission => true
      | Review => true
      | Thread => true
      | Clarify => true
      | Mail => true
      | Issue => true
      | Ci => true
      | MergeReady => true
      | Bundle => false
      | TurnEnded => true
      | AgentStopped => true
    }

  /// 確認の決まり。破壊的な許可と、相手に届く操作（返信・リアクション・承認・マージ）は、設定に関係なくいつも確認する
  pure def confirmPolicy(target: Item, kind: ActionKind): ConfirmPolicy =
    match kind {
      | Allow => if (target.destructive) AlwaysConfirm else BySetting(AgentCategory)
      | AllowForSession => if (target.destructive) AlwaysConfirm else BySetting(AgentCategory)
      | Deny => BySetting(AgentCategory)
      | AnswerAgent => BySetting(AgentCategory)
      | SendInstruction => BySetting(AgentCategory)
      | SendReply => AlwaysConfirm
      | React => AlwaysConfirm
      | Approve => AlwaysConfirm
      | Merge => AlwaysConfirm
      | Rerun => BySetting(HousekeepingCategory)
      | MarkDone => BySetting(HousekeepingCategory)
      | Archive => BySetting(HousekeepingCategory)
      | ArchiveAll => BySetting(HousekeepingCategory)
    }

  /// 確認が要るか（NeedsConfirmation）
  pure def needsConfirm(settings: Settings, target: Item, kind: ActionKind): bool =
    match confirmPolicy(target, kind) {
      | AlwaysConfirm => true
      | BySetting(category) => settings.confirm.get(category)
    }

  /// 空か空白だけの文面（Quint では trim を書けないので、検査で使う空白だけの文面を並べる）
  pure val BLANK_TEXTS: Set[str] = Set("", "  ")
  pure def isBlank(text: str): bool = BLANK_TEXTS.contains(text)

  /// 選択肢のある質問のうち、まだ答えていないものの数
  pure def unansweredCount(target: Item): int =
    target.questions.indices().filter(i => target.questions[i] == ChoiceQuestion and not(target.answers.keys().contains(i))).size()

  /// 操作の中身が、操作の種類に合っているか（ContentFits）。送信と次の指示は空でない文、回答は選択肢の質問すべての答え
  /// （質問の番号の範囲の中だけ）、それ以外は中身なし。AI の提案を型付きにするときに使う
  pure def contentFits(target: Item, kind: ActionKind, content: Content): bool =
    match kind {
      | SendReply => match content {
        | ReplyBody(text) => not(isBlank(text))
        | _ => false
      }
      | SendInstruction => match content {
        | Instruction(text) => not(isBlank(text))
        | _ => false
      }
      | AnswerAgent => match content {
        | AgentAnswers(answers) => and {
          answers.keys().forall(i => i >= 0 and i < target.questions.length()),
          target.questions.indices().forall(i => target.questions[i] == ChoiceQuestion implies answers.keys().contains(i)),
        }
        | _ => false
      }
      | _ => content == NoContent
    }

  /// キューでの位置（なければ -1）
  pure def indexOf(queue: List[Item], id: ItemId): int =
    range(0, queue.length()).foldl(-1, (found, i) => if (found < 0 and queue[i].id == id) i else found)

  pure def removeAt(xs: List[a], i: int): List[a] = xs.slice(0, i).concat(xs.slice(i + 1, xs.length()))

  pure def insertAt(xs: List[a], i: int, x: a): List[a] = {
    val at = if (i < xs.length()) i else xs.length()
    xs.slice(0, at).append(x).concat(xs.slice(at, xs.length()))
  }

  pure def setEntryState(log: List[LogEntry], id: EntryId, state: EntryState): List[LogEntry] =
    log.foldl([], (acc, entry) => acc.append(if (entry.id == id) { ...entry, state: state } else entry))

  pure def setReflection(log: List[LogEntry], id: EntryId, reflection: Reflection): List[LogEntry] =
    log.foldl([], (acc, entry) => acc.append(if (entry.id == id) { ...entry, reflection: reflection } else entry))

  /// 項目の提案の状態（ないキーは「まだない」）
  pure def proposalOf(db: Db, id: ItemId): ProposalState =
    if (db.proposals.keys().contains(id)) db.proposals.get(id) else NoProposal

  /// 項目がいくつの場所にあるか（キュー・猶予中・確定済み・スヌーズ中・解消済み）
  pure def placesOf(d: Db, id: ItemId): int = {
    val inQueue = d.queue.select(element => element.id == id).length()
    val inPending = match d.pending {
      | NothingPending => 0
      | GraceRunning(p) => if (p.item.id == id) 1 else 0
    }
    val inFinalized = if (d.finalized.contains(id)) 1 else 0
    val inSnoozed = d.snoozed.select(s => s.item.id == id).length()
    val inDismissed = if (d.dismissed.contains(id)) 1 else 0
    inQueue + inPending + inFinalized + inSnoozed + inDismissed
  }

  /// 項目を知っているか（IsKnown）: キュー・猶予中・確定済み・スヌーズ中・解消済みのどこかにある（合意 7）
  pure def isKnown(d: Db, id: ItemId): bool = placesOf(d, id) > 0

  /// 項目を足す（AddIfNew。取り込みの共通）。知っている項目は足さない。足したら「項目を取り込んだ」を出す
  pure def addIfNew(saved: Saved, newItem: Item): Saved =
    if (isKnown(saved.db, newItem.id)) saved
    else { db: { ...saved.db, queue: saved.db.queue.append(newItem) }, events: saved.events.append(ItemIngested(newItem.id)) }

  /// 猶予中の操作を確定する（FinalizePending）。項目は確定済み（スヌーズならスヌーズ中。ただし猶予の間に Hermes 側で
  /// 解消された待ちは解消済み）へ移り、「操作が確定した」を出す。猶予中の操作がなければ何もしない
  pure def finalizeCurrent(db: Db): Saved =
    match db.pending {
      | NothingPending => { db: db, events: [] }
      | GraceRunning(p) =>
        val placed = match p.operation {
          | SnoozeUntil(s) =>
            if (db.resolvedWaits.contains(p.item.id)) { ...db, dismissed: db.dismissed.union(Set(p.item.id)) }
            else { ...db, snoozed: db.snoozed.append({ item: p.item, until: s.until }) }
          | Act(_) => { ...db, finalized: db.finalized.union(Set(p.item.id)) }
        }
        {
          db: { ...placed, pending: NothingPending, log: setEntryState(db.log, p.entryId, EntryFinalized) },
          events: [ActionFinalized({ entryId: p.entryId, itemId: p.item.id, source: p.item.source, operation: p.operation })],
        }
    }

  /// 猶予を始める（StartGrace）。先に、前の猶予中の操作を確定する（猶予中の操作は高々1つ）。
  /// 項目をキューから外し、猶予中の操作と監査ログの記録（猶予中）を作る。確認待ちは閉じる
  pure def startGrace(db: Db, target: Item, operation: Operation, confirmation: Confirmation, basis: Basis, now: Time): Saved = {
    val previous = finalizeCurrent(db)
    val base = previous.db
    val index = indexOf(base.queue, target.id)
    val entryId = base.log.length()
    val endsAt = now + base.settings.grace
    {
      db: {
        ...base,
        queue: removeAt(base.queue, index),
        awaiting: NoDialog,
        pending: GraceRunning({ entryId: entryId, item: target, operation: operation, index: index, endsAt: endsAt }),
        log: base.log.append({
          id: entryId,
          itemId: target.id,
          source: target.source,
          sourceRef: target.sourceRef,
          operation: operation,
          state: EntryPending,
          confirmation: confirmation,
          basis: basis,
          reflection: NotReflected,
          at: now,
          endsAt: endsAt,
        }),
      },
      events: previous.events,
    }
  }
}
