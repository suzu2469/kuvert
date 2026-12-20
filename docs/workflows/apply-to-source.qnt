// 各サービスに反映する（ApplyToSource）の形式仕様。Hermes への返事と、Slack への返信・リアクションを送る
//
// 流れの説明は apply-to-source.md。状態の遷移・守る性質・シナリオは decision-queue.qnt。
// 検査（このフォルダーで実行する）:
//   quint typecheck apply-to-source.qnt
//   quint test decision-queue.qnt
//
// 仕様に書いたこと / 書かなかったこと:
// - 起動は ActionFinalized（コミットの後にアウトボックスから。少なくとも1回届く）と、「送れなかった」の再試行。
//   どちらも同じ判断を通る。
// - 送る（SendToHermes。attach → session.resume → 返事 → session.detach）は外の世界への働きかけで、
//   トランザクションの外。送る前の判断（decideReply）と、送った結果の記録（recordReply）を分けて書いた。
//   その間で落ちる場合は decision-queue.qnt に書いた。
// - 冪等キー（idempotencyKey）は記録 ID から決める。prompt.submit の input_id に使い、送り直しても Hermes は
//   同じ指示を2回受け付けない。承認と質問は Hermes が待ちごとに1回しか受け付けない（2回目は stale_generation /
//   expired）。
// - Hermes の答えは3つにまとめた: 受け付けた / もう解消されている（already_resolved・stale_generation・expired）/
//   届かなかった（ゲートウェイがない、attach の失敗、時間切れ、invalid_params）。時間切れは、Hermes が受け付けて
//   いても kuvert には「届かなかった」に見える。
// - Hermes・Slack 以外（Linear など）とスヌーズと完了には、何も送らない。外部への反映は「まだ」のまま。
// - Slack（chat.postMessage）には冪等キーがない。だから Slack へ送る前に「届いたか分からない」（Unconfirmed）を
//   先に保存し（送る前の記録）、その状態の記録を送り直すときは、先に Slack を読んで自分の投稿・リアクションを探す
//   （確かめる）。見つかれば「届いた」、なければ「送れなかった」にして、次の送り直しで送る。
//   前提: 確かめるのは、前の送信が Slack で終わった後（時間切れから十分待つ。合意 C5）。
// - Slack の答えは5つにまとめた: 投稿できた（リアクションの already_reacted も）/ 投稿していない（429・送る前の失敗）/
//   分からない（時間切れ・5xx・internal_error・fatal_error）/ 行き先がない（channel_not_found・thread_not_found・
//   message_not_found・is_archived・スレッドのロックなど）/ 認証・権限（invalid_auth・token_revoked・missing_scope）。
// - 結果の記録は、もう「届いた」「答えられなかった」になった記録を変えない（同じ記録を2つの処理が送ったときも）。
module applyToSource {

  import queue.* from "./queue"

  /// Hermes への返事（HermesReply）= 承認の答え（once・deny・session）OR 質問への回答（clarify.lock）
  ///   OR 次の指示（prompt.submit）
  type HermesReply = ApprovalReply(ActionKind) | ClarifyReply(int -> str) | PromptReply(str)

  /// Slack への返信（SlackReply）= スレッドへの返信（DM ならその DM へ）OR 項目が見た最新のメッセージへのリアクション
  type SlackReply = PostReply(str) | AddReaction(str)

  /// 反映の計画（ReplyPlan）= 何も送らない OR Hermes に返事する OR Slack に返信する
  type ReplyPlan = NoSend | SendToHermes(HermesReply) | SendToSlack(SlackReply)

  /// Slack に送る依頼（SlackRequest）。行き先は記録の参照（会話と、項目が見た最新のメッセージ）から決める
  type SlackRequest = { entryId: EntryId, itemId: ItemId, target: SlackThreadRef, reply: SlackReply }

  /// Hermes に送る依頼（ReplyRequest）。key は冪等キー（記録 ID から決める）
  type ReplyRequest = { entryId: EntryId, itemId: ItemId, reply: HermesReply, key: int }

  /// 送る前の判断の結果（ReplyDecision）
  type ReplyDecision =
    // 送るものがない（Hermes 以外、スヌーズ、完了）。何も保存しない
    | NothingToSend
    // もう届いた、または答えられなかったと記録してある（重複して届いた ActionFinalized）。何も保存しない
    | AlreadyHandled
    // Hermes 側で解消済みなので送らない。「答えられなかった」を保存する
    | SkipResolved(Saved)
    // Hermes に送る
    | MustSend(ReplyRequest)
    // Slack に送りかけた記録（届いたか分からない）。送る前に、Slack を読んで確かめる。何も保存しない
    | SlackCheckFirst(SlackRequest)
    // Slack に送る。先に「届いたか分からない」を保存してから（saved）、送る
    | SlackSendNow({ saved: Saved, request: SlackRequest })

  /// 依存の答え: Hermes に送る（SendToHermes）
  type HermesAnswer = HermesAccepted | HermesAlreadyResolved | HermesUnreachable

  /// 依存の答え: Slack に送る（SendToSlack。chat.postMessage・reactions.add）
  type SlackAnswer =
    // 投稿できた（ok: true。リアクションの already_reacted も同じ）
    | SlackPosted
    // 投稿していない（HTTP 429、送る前の通信の失敗）
    | SlackNotPosted
    // 投稿したか分からない（時間切れ、5xx、internal_error・fatal_error）
    | SlackOutcomeUnknown
    // 行き先がもうない（channel_not_found・thread_not_found・message_not_found・is_archived・スレッドのロック・not_in_channel）
    | SlackTargetGone
    // 認証・権限（invalid_auth・token_revoked・account_inactive・missing_scope）。理由つき
    | SlackAuthRejected(AuthProblem)

  /// 依存の答え: Slack を読んで確かめる（FindMyPost。conversations.replies / conversations.history）。
  /// 記録の時刻より後の、自分の同じ文面の投稿（リアクションなら、そのメッセージへの自分の同じリアクション）があったか。
  /// 実装では、リアクションの確かめは同じリアクションをもう一度付ける（already_reacted でも ok でも FoundMine）
  type SlackCheck = FoundMine | NotFoundMine

  /// 失敗（ApplyToSourceError）= 確定した記録がない。記録と ActionFinalized は同じトランザクションで保存するので、
  /// この仕様では起きない（失敗が1種類なのでレコードにした。Quint の和型の注意点）
  type ApplyToSourceError = { unknownEntry: EntryId }

  /// ステップ1: 記録を読み込む（FindEntry）
  pure def findEntry(db: Db, entryId: EntryId): Result[LogEntry, ApplyToSourceError] =
    db.log.foldl(Err({ unknownEntry: entryId }), (found, entry) => if (entry.id == entryId and entry.state == EntryFinalized) Ok(entry) else found)

  /// ステップ2（Hermes）: 何を送るかを決める（PlanHermesReply）。Hermes の承認・質問・次の指示だけ
  pure def planHermesReply(entry: LogEntry): ReplyPlan =
    if (entry.source == Hermes) match entry.operation {
      | SnoozeUntil(_) => NoSend
      | Act(a) => match a.kind {
        | Allow => SendToHermes(ApprovalReply(Allow))
        | Deny => SendToHermes(ApprovalReply(Deny))
        | AllowForSession => SendToHermes(ApprovalReply(AllowForSession))
        | AnswerAgent => match a.content {
          | AgentAnswers(answers) => SendToHermes(ClarifyReply(answers))
          | _ => NoSend
        }
        | SendInstruction => match a.content {
          | Instruction(text) => SendToHermes(PromptReply(text))
          | _ => NoSend
        }
        | _ => NoSend
      }
    } else NoSend

  /// ステップ2（Slack）: 何を送るかを決める（PlanSlackReply）。Slack の返信とリアクションだけ。完了はローカルで片付けるだけで、
  /// Slack には何も送らない（既読にもしない。合意 C4）
  pure def planSlackReply(entry: LogEntry): ReplyPlan =
    match entry.sourceRef {
      | SlackThread(_) => match entry.operation {
        | SnoozeUntil(_) => NoSend
        | Act(a) => match a.kind {
          | SendReply => match a.content {
            | ReplyBody(text) => SendToSlack(PostReply(text))
            | _ => NoSend
          }
          | React => match a.content {
            | Reaction(name) => SendToSlack(AddReaction(name))
            | _ => NoSend
          }
          | MarkDone => NoSend
          | _ => NoSend
        }
      }
      | HermesSession(_) => NoSend
      | OtherRef => NoSend
    }

  /// ステップ2: 何を送るかを決める（PlanReply）。Slack の項目は Slack へ、それ以外は Hermes の判断へ。ほかのソースには送らない
  pure def planReply(entry: LogEntry): ReplyPlan =
    if (entry.source == Slack) planSlackReply(entry) else planHermesReply(entry)

  /// 冪等キー（IdempotencyKey）。記録ごとに決まり、送り直しても変わらない
  pure def idempotencyKey(entry: LogEntry): int = entry.id

  /// Slack の行き先（記録の参照から。Slack の記録でなければ使わない）
  pure def slackTarget(entry: LogEntry): SlackThreadRef =
    match entry.sourceRef {
      | SlackThread(r) => r
      | HermesSession(_) => { conversation: "", latest: 0, label: "", permalink: "" }
      | OtherRef => { conversation: "", latest: 0, label: "", permalink: "" }
    }

  /// Slack に送る前に判断する（DecideSlackReply）: もう済んでいるか → 送りかけていたら確かめる → Slack 側で答え済みか →
  /// 「届いたか分からない」を保存してから送る。送りかけた記録は、ほかの判断より先に確かめる（届いているかを知る前に
  /// 記録を「答えられなかった」などに変えない）
  pure def decideSlackReply(db: Db, entry: LogEntry, reply: SlackReply): ReplyDecision = {
    val request = { entryId: entry.id, itemId: entry.itemId, target: slackTarget(entry), reply: reply }
    if (Set(Reflected, NotAnswerable).contains(entry.reflection)) AlreadyHandled
    else if (entry.reflection == Unconfirmed) SlackCheckFirst(request)
    else if (db.resolvedWaits.contains(request.itemId))
      SkipResolved({ db: { ...db, log: setReflection(db.log, entry.id, NotAnswerable) }, events: [] })
    else SlackSendNow({ saved: { db: { ...db, log: setReflection(db.log, entry.id, Unconfirmed) }, events: [] }, request: request })
  }

  /// 送る前に判断する（DecideReply）: 記録 → 何を送るか → もう済んでいるか → Hermes 側で解消済みか → 送る
  /// （Slack は DecideSlackReply）
  pure def decideReply(db: Db, entryId: EntryId): Result[ReplyDecision, ApplyToSourceError] =
    match findEntry(db, entryId) {
      | Err(error) => Err(error)
      | Ok(entry) => match planReply(entry) {
        | NoSend => Ok(NothingToSend)
        | SendToSlack(reply) => Ok(decideSlackReply(db, entry, reply))
        | SendToHermes(reply) =>
          if (Set(Reflected, NotAnswerable).contains(entry.reflection)) Ok(AlreadyHandled)
          else if (db.resolvedWaits.contains(entry.itemId))
            Ok(SkipResolved({ db: { ...db, log: setReflection(db.log, entryId, NotAnswerable) }, events: [] }))
          else Ok(MustSend({ entryId: entryId, itemId: entry.itemId, reply: reply, key: idempotencyKey(entry) }))
      }
    }

  /// 送った結果を記録する（RecordReply）。「届いた」は Hermes が受け付けたときだけ。もう解消されていたら
  /// 「答えられなかった」にして、その待ちを解消にする。届かなかったら「送れなかった」（再試行できる）
  pure def recordReply(db: Db, request: ReplyRequest, answer: HermesAnswer): Saved =
    match answer {
      | HermesAccepted => { db: { ...db, log: setReflection(db.log, request.entryId, Reflected) }, events: [] }
      | HermesAlreadyResolved => {
          db: { ...db, log: setReflection(db.log, request.entryId, NotAnswerable), resolvedWaits: db.resolvedWaits.union(Set(request.itemId)) },
          events: [],
        }
      | HermesUnreachable => { db: { ...db, log: setReflection(db.log, request.entryId, SendFailed) }, events: [] }
    }

  /// 記録の「外部への反映」が、もう変わらない状態（届いた・答えられなかった）か
  pure def isSettled(log: List[LogEntry], id: EntryId): bool =
    log.foldl(false, (found, entry) => found or (entry.id == id and Set(Reflected, NotAnswerable).contains(entry.reflection)))

  /// 記録の「外部への反映」を変える。もう変わらない状態の記録はそのまま（同じ記録を2つの処理が送ったときも、
  /// 「届いた」を「答えられなかった」で上書きしない）
  pure def settle(db: Db, id: EntryId, reflection: Reflection): Db =
    if (isSettled(db.log, id)) db else { ...db, log: setReflection(db.log, id, reflection) }

  /// Slack に送った結果を記録する（RecordSlackReply）。「届いた」は Slack が受け付けたときだけ。分からなければ
  /// 「届いたか分からない」のまま（送り直す前に確かめる）。行き先がなければ「答えられなかった」にして待ちを解消にする。
  /// 認証・権限なら「送れなかった」にして、Slack の接続を「再認証が必要」にする
  pure def recordSlackReply(db: Db, request: SlackRequest, answer: SlackAnswer): Saved =
    match answer {
      | SlackPosted => { db: settle(db, request.entryId, Reflected), events: [] }
      | SlackNotPosted => { db: settle(db, request.entryId, SendFailed), events: [] }
      | SlackOutcomeUnknown => { db: settle(db, request.entryId, Unconfirmed), events: [] }
      | SlackTargetGone => {
          db: { ...settle(db, request.entryId, NotAnswerable), resolvedWaits: db.resolvedWaits.union(Set(request.itemId)) },
          events: [],
        }
      | SlackAuthRejected(problem) => { db: { ...settle(db, request.entryId, SendFailed), sources: db.sources.set(Slack, NeedsReauth(problem)) }, events: [] }
    }

  /// 確かめた結果を記録する（RecordSlackCheck）。自分の投稿・リアクションがあれば「届いた」、なければ「送れなかった」
  /// （次の送り直しで送る。そのときに Slack 側で答え済みかも見る）
  pure def recordSlackCheck(db: Db, request: SlackRequest, check: SlackCheck): Saved =
    match check {
      | FoundMine => { db: settle(db, request.entryId, Reflected), events: [] }
      | NotFoundMine => { db: settle(db, request.entryId, SendFailed), events: [] }
    }
}
