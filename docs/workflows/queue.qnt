// 判断待ちキュー（DecisionQueue）の共通のデータと判断
//
// 各ワークフローの仕様（choose-action.qnt など）がこれを import する。ワークフローをまたいで守る性質と
// シナリオは decision-queue.qnt にある。流れの説明は README.md と各ワークフローの文書。
// 検査（このフォルダーで実行する）:
//   quint typecheck queue.qnt
//
// 仕様に書いたこと / 書かなかったこと:
// - 時刻は秒の整数（Time）。現在時刻は依存（Clock）から受け取り、ここでは引数にする。
// - 文字列の中身（本文・下書き・回答）は Quint では区別しない。空か空白だけか（isBlank）と、等しいかだけを使う。
// - 通知の本文（信頼できない入力）は、どの判断の入力にもしない。だから Item に本文の項目を置いていない。
//   選べる操作は項目の種類（ItemKind。各ソースの取り込みが決める）だけで決まる。
// - 項目の種類ごとに持つもの（下書きは Thread と Mail、質問は Clarify）は、ここでは1つのレコードにまとめた。
//   Rust では種類ごとの enum にする（合意のまとめの「Rust への対応」）。
module queue {

  type Result[ok, err] = Ok(ok) | Err(err)

  // =====================================================================
  // データ（data）
  // =====================================================================

  type ItemId = str
  type EntryId = int
  /// 秒
  type Time = int

  /// ソース（Source）
  type Source = GitHub | Gmail | Slack | Linear | ClaudeCode | Hermes

  /// 項目の種類（ItemKind）= 許可の要求 OR レビュー依頼 OR スレッド OR エージェントの質問 OR メール
  ///   OR 課題 OR CI の失敗 OR マージ可能 OR 束ねたお知らせ
  type ItemKind = Permission | Review | Thread | Clarify | Mail | Issue | Ci | MergeReady | Bundle

  /// 操作の種類（ActionKind）。スヌーズは時刻を伴うので別のコマンド（snooze-item.qnt）。「開く」はドメインの操作ではない
  type ActionKind =
    | Approve | Merge | SendReply | React
    | Allow | Deny | AllowForSession | AnswerAgent
    | SetStatus | Rerun | MarkDone | Archive | ArchiveAll

  /// 質問（Question）= 選択肢のある質問 OR 自由に書く質問
  type Question = ChoiceQuestion | FreeQuestion

  /// 未確認の下書き（UnconfirmedDraft）。ない（NoDraft）OR 下書きの文面
  type Draft = NoDraft | DraftText(str)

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
  }

  /// 操作の中身（Content）= なし OR 返信の本文 OR エージェントへの回答
  type Content = NoContent | ReplyBody(str) | AgentAnswers(int -> str)

  /// スヌーズの選択肢（SnoozeOption）
  type SnoozeOption = InOneHour | Tonight | TomorrowMorning | NextWeek

  /// 猶予中・確定済みの操作（Operation）= 型付きの操作と中身 OR スヌーズ（選んだ選択肢と、いつまで）。
  /// 選択肢は監査ログに出すためだけに持つ（判断には使わない）
  type Operation = Act({ kind: ActionKind, content: Content }) | SnoozeUntil({ option: SnoozeOption, until: Time })

  /// 設定で確認を外せる区分（ConfirmCategory）= エージェントへの回答 OR 片付け
  type Category = AgentCategory | HousekeepingCategory

  /// 確認の決まり（ConfirmPolicy）= いつも確認する OR 設定に従う
  type ConfirmPolicy = AlwaysConfirm | BySetting(Category)

  /// 設定（Settings）。送る前の確認（区分ごと）と取り消しの猶予（5・10・30 秒）
  type Settings = { confirm: Category -> bool, grace: Time }

  /// 確認ダイアログで見せるもの（Preview）。見せた中身（content）が、そのまま確定する中身になる
  type Preview = { item: Item, kind: ActionKind, content: Content }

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

  /// 外部への反映 = まだ OR 反映した。このコンテキストは「反映した」を書かない（各サービスに反映する、が書く）
  type Reflection = NotReflected | Reflected

  /// 監査ログの記録（AuditEntry）
  type LogEntry = {
    id: EntryId,
    itemId: ItemId,
    source: Source,
    operation: Operation,
    state: EntryState,
    confirmation: Confirmation,
    reflection: Reflection,
    // 猶予を始めた時刻（監査ログに出す）
    at: Time,
    endsAt: Time,
  }

  /// ソースの接続（Connection）= 接続済み OR 再認証が必要
  type Connection = Connected | NeedsReauth

  /// 他のワークフローに知らせるイベント
  type QueueEvent =
    // 操作が確定した → 各サービスに反映する（apply-to-source.md。仕様は未決）
    | ActionFinalized({ entryId: EntryId, itemId: ItemId, source: Source, operation: Operation })
    // ソースに再接続した → 取り込み（このコンテキストの外）
    | SourceReconnected(Source)

  /// 保存される状態（1つのトランザクションで、まとめて書き込む）
  type Db = {
    queue: List[Item],
    awaiting: Awaiting,
    pending: PendingSlot,
    finalized: Set[ItemId],
    snoozed: List[SnoozedItem],
    log: List[LogEntry],
    sources: Source -> Connection,
    settings: Settings,
  }

  /// ワークフローが成功したときに保存するもの: 新しい状態と、出すイベント
  type Saved = { db: Db, events: List[QueueEvent] }

  pure val GRACE_CHOICES: Set[Time] = Set(5, 10, 30)

  // =====================================================================
  // 共通の判断（どのワークフローからも使う純粋関数）
  // =====================================================================

  /// 項目の種類で選べる操作（各ソースの取り込みが決める表。本文の中身では増えない）
  pure def actionsFor(kind: ItemKind): Set[ActionKind] =
    match kind {
      | Permission => Set(Allow, Deny, AllowForSession)
      | Review => Set(Approve, MarkDone)
      | Thread => Set(SendReply, React, MarkDone)
      | Clarify => Set(AnswerAgent)
      | Mail => Set(SendReply, Archive)
      | Issue => Set(SetStatus, MarkDone)
      | Ci => Set(Rerun, MarkDone)
      | MergeReady => Set(Merge, MarkDone)
      | Bundle => Set(ArchiveAll)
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
    }

  /// 確認の決まり。破壊的な許可と、相手に届く操作（返信・リアクション・承認・マージ）は、設定に関係なくいつも確認する
  pure def confirmPolicy(target: Item, kind: ActionKind): ConfirmPolicy =
    match kind {
      | Allow => if (target.destructive) AlwaysConfirm else BySetting(AgentCategory)
      | AllowForSession => if (target.destructive) AlwaysConfirm else BySetting(AgentCategory)
      | Deny => BySetting(AgentCategory)
      | AnswerAgent => BySetting(AgentCategory)
      | SendReply => AlwaysConfirm
      | React => AlwaysConfirm
      | Approve => AlwaysConfirm
      | Merge => AlwaysConfirm
      | SetStatus => BySetting(HousekeepingCategory)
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

  /// 猶予中の操作を確定する（FinalizePending）。項目は確定済み（スヌーズならスヌーズ中）へ移り、
  /// 「操作が確定した」を出す。猶予中の操作がなければ何もしない
  pure def finalizeCurrent(db: Db): Saved =
    match db.pending {
      | NothingPending => { db: db, events: [] }
      | GraceRunning(p) =>
        val placed = match p.operation {
          | SnoozeUntil(s) => { ...db, snoozed: db.snoozed.append({ item: p.item, until: s.until }) }
          | Act(_) => { ...db, finalized: db.finalized.union(Set(p.item.id)) }
        }
        {
          db: { ...placed, pending: NothingPending, log: setEntryState(db.log, p.entryId, EntryFinalized) },
          events: [ActionFinalized({ entryId: p.entryId, itemId: p.item.id, source: p.item.source, operation: p.operation })],
        }
    }

  /// 猶予を始める（StartGrace）。先に、前の猶予中の操作を確定する（猶予中の操作は高々1つ）。
  /// 項目をキューから外し、猶予中の操作と監査ログの記録（猶予中）を作る。確認待ちは閉じる
  pure def startGrace(db: Db, target: Item, operation: Operation, confirmation: Confirmation, now: Time): Saved = {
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
          operation: operation,
          state: EntryPending,
          confirmation: confirmation,
          reflection: NotReflected,
          at: now,
          endsAt: endsAt,
        }),
      },
      events: previous.events,
    }
  }
}
