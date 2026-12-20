// 操作を選ぶ（ChooseAction）の形式仕様
//
// 流れの説明は choose-action.md。型・ステップの名前は、文書の括弧の中にそろえる。
// 状態の遷移・守る性質・シナリオは decision-queue.qnt（ほかのワークフローと同じ状態を変えるため、まとめて検査する）。
// 検査（このフォルダーで実行する）:
//   quint typecheck choose-action.qnt
//   quint test decision-queue.qnt
//
// 仕様に書いたこと / 書かなかったこと:
// - 「開く」は外のアプリで元のページを開くだけで、キューを変えないので、ここには書かない。
// - 前提: 確認ダイアログを開いている間は、別の操作を選べない（ConfirmationOpen）。画面はダイアログで塞いでいるが、
//   ドメインでも同じ答えにする。
// - 確認が要るかを決める（decideConfirmation）は、提案を承認する（accept-proposal.qnt）も使う。
module chooseAction {

  import queue.* from "./queue"

  /// 入力（ChooseActionCommand）= 項目 AND 操作の種類
  type ChooseActionCommand = { itemId: ItemId, kind: ActionKind }

  /// 失敗（ChooseActionError）
  type ChooseActionError =
    // 確認ダイアログを開いている
    | ConfirmationOpen
    // 項目がキューにない（猶予中・確定済み・スヌーズ中・解消済み・知らない項目）
    | ItemNotInQueue
    // この項目の種類では選べない操作
    | ActionNotOffered
    // 下書きが空か空白だけ（送信）
    | BlankReply
    // 次の指示が空か空白だけ（エージェントへの次の指示）
    | BlankInstruction
    // 選択肢のある質問に答えていない（エージェントへの回答）
    | UnansweredQuestions
    // リアクションの絵文字をまだ選んでいない（リアクション）
    | NoReactionChosen
    // 選んだ絵文字が、選べるリアクションの集合にない（リアクション）
    | ReactionNotOffered

  /// ステップ1: 確認中でないかを確かめる（EnsureNoDialog）
  pure def ensureNoDialog(db: Db): Result[Db, ChooseActionError] =
    match db.awaiting {
      | NoDialog => Ok(db)
      | Showing(_) => Err(ConfirmationOpen)
    }

  /// ステップ2: 項目を読み込む（FindItem）
  pure def findItem(db: Db, id: ItemId): Result[Item, ChooseActionError] = {
    val index = indexOf(db.queue, id)
    if (index < 0) Err(ItemNotInQueue) else Ok(db.queue[index])
  }

  /// ステップ3: 選べる操作かを確かめる（EnsureOffered）。表は項目の種類だけで決まる
  pure def ensureOffered(target: Item, kind: ActionKind): Result[ActionKind, ChooseActionError] =
    if (actionsFor(target.kind).contains(kind)) Ok(kind) else Err(ActionNotOffered)

  /// ステップ4: 操作の中身を作る（BuildContent）。送信と次の指示は空でない下書きから、回答は選択肢の質問すべての答えから、
  /// リアクションは選んだ絵文字（決まった集合の中だけ）から
  pure def buildContent(target: Item, kind: ActionKind): Result[Content, ChooseActionError] =
    match kind {
      | SendReply => match target.draft {
        | DraftText(text) => if (isBlank(text)) Err(BlankReply) else Ok(ReplyBody(text))
        | NoDraft => Err(BlankReply)
      }
      | SendInstruction => match target.draft {
        | DraftText(text) => if (isBlank(text)) Err(BlankInstruction) else Ok(Instruction(text))
        | NoDraft => Err(BlankInstruction)
      }
      | AnswerAgent => if (unansweredCount(target) > 0) Err(UnansweredQuestions) else Ok(AgentAnswers(target.answers))
      | Approve => Ok(NoContent)
      | Merge => Ok(NoContent)
      | React => match target.reaction {
        | ReactionPicked(name) => if (SLACK_REACTIONS.contains(name)) Ok(Reaction(name)) else Err(ReactionNotOffered)
        | NoReactionPicked => Err(NoReactionChosen)
      }
      | Allow => Ok(NoContent)
      | Deny => Ok(NoContent)
      | AllowForSession => Ok(NoContent)
      | Rerun => Ok(NoContent)
      | MarkDone => Ok(NoContent)
      | Archive => Ok(NoContent)
      | ArchiveAll => Ok(NoContent)
    }

  /// ステップ5: 確認が要るかを決める（DecideConfirmation）。要れば確認待ちとして保存し、要らなければ猶予を始める。
  /// 出どころ（手で選んだ / 提案を承認した）は、プレビューと監査ログの記録に残す
  pure def decideConfirmation(db: Db, target: Item, kind: ActionKind, content: Content, basis: Basis, now: Time): Saved =
    if (needsConfirm(db.settings, target, kind))
      { db: { ...db, awaiting: Showing({ item: target, kind: kind, content: content, basis: basis }) }, events: [] }
    else
      startGrace(db, target, Act({ kind: kind, content: content }), NoDialogNeeded, basis, now)

  /// 操作を選ぶ（ChooseAction）: 確認中でない → 項目 → 選べる操作 → 中身 → 確認が要るか。最初の失敗で終わる
  pure def chooseAction(db: Db, command: ChooseActionCommand, now: Time): Result[Saved, ChooseActionError] =
    match ensureNoDialog(db) {
      | Err(error) => Err(error)
      | Ok(_) => match findItem(db, command.itemId) {
        | Err(error) => Err(error)
        | Ok(target) => match ensureOffered(target, command.kind) {
          | Err(error) => Err(error)
          | Ok(kind) => match buildContent(target, kind) {
            | Err(error) => Err(error)
            | Ok(content) => Ok(decideConfirmation(db, target, kind, content, ByHand, now))
          }
        }
      }
    }
}
