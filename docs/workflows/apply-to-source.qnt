// 各サービスに反映する（ApplyToSource）の形式仕様。今回は Hermes への返事だけを送る（A3）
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
// - Hermes 以外（Linear など）とスヌーズと完了には、何も送らない。外部への反映は「まだ」のまま。
module applyToSource {

  import queue.* from "./queue"

  /// Hermes への返事（HermesReply）= 承認の答え（once・deny・session）OR 質問への回答（clarify.lock）
  ///   OR 次の指示（prompt.submit）
  type HermesReply = ApprovalReply(ActionKind) | ClarifyReply(int -> str) | PromptReply(str)

  /// 反映の計画（ReplyPlan）= 何も送らない OR Hermes に返事する
  type ReplyPlan = NoSend | SendToHermes(HermesReply)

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

  /// 依存の答え: Hermes に送る（SendToHermes）
  type HermesAnswer = HermesAccepted | HermesAlreadyResolved | HermesUnreachable

  /// 失敗（ApplyToSourceError）= 確定した記録がない。記録と ActionFinalized は同じトランザクションで保存するので、
  /// この仕様では起きない（失敗が1種類なのでレコードにした。Quint の和型の注意点）
  type ApplyToSourceError = { unknownEntry: EntryId }

  /// ステップ1: 記録を読み込む（FindEntry）
  pure def findEntry(db: Db, entryId: EntryId): Result[LogEntry, ApplyToSourceError] =
    db.log.foldl(Err({ unknownEntry: entryId }), (found, entry) => if (entry.id == entryId and entry.state == EntryFinalized) Ok(entry) else found)

  /// ステップ2: 何を送るかを決める（PlanReply）。Hermes の承認・質問・次の指示だけ。ほかのソースには送らない
  pure def planReply(entry: LogEntry): ReplyPlan =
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

  /// 冪等キー（IdempotencyKey）。記録ごとに決まり、送り直しても変わらない
  pure def idempotencyKey(entry: LogEntry): int = entry.id

  /// 送る前に判断する（DecideReply）: 記録 → 何を送るか → もう済んでいるか → Hermes 側で解消済みか → 送る
  pure def decideReply(db: Db, entryId: EntryId): Result[ReplyDecision, ApplyToSourceError] =
    match findEntry(db, entryId) {
      | Err(error) => Err(error)
      | Ok(entry) => match planReply(entry) {
        | NoSend => Ok(NothingToSend)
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
}
