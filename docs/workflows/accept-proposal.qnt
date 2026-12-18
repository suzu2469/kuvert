// 提案を承認する（AcceptProposal）の形式仕様
//
// 流れの説明は accept-proposal.md。状態の遷移・守る性質・シナリオは decision-queue.qnt。
// 検査（このフォルダーで実行する）:
//   quint typecheck accept-proposal.qnt
//   quint test decision-queue.qnt
//
// 仕様に書いたこと / 書かなかったこと:
// - 提案をそのまま承認したときの流れ。確認が要るか・猶予・監査ログは、操作を選ぶ（choose-action.qnt）と同じ
//   判断（decideConfirmation）を通る。提案だからといって確認を飛ばさない。
// - 中身は提案の中身。下書きや入力中の回答から作り直さない（下書きを直して送るなら、操作を選ぶ）。
module acceptProposal {

  import queue.* from "./queue"
  import chooseAction as CA from "./choose-action"

  /// 失敗（AcceptProposalError）。どれも何も保存しない
  type AcceptProposalError =
    // 確認ダイアログを開いている
    | AcceptDialogOpen
    // 項目がキューにない
    | AcceptItemNotInQueue
    // 承認できる提案がない（まだない・作れなかった）
    | NoProposalToAccept

  /// ステップ1: 確認中でないかを確かめる
  pure def ensureNoDialog(db: Db): Result[Db, AcceptProposalError] =
    match db.awaiting {
      | NoDialog => Ok(db)
      | Showing(_) => Err(AcceptDialogOpen)
    }

  /// ステップ2: 項目を読み込む（FindItem）
  pure def findItem(db: Db, id: ItemId): Result[Item, AcceptProposalError] = {
    val index = indexOf(db.queue, id)
    if (index < 0) Err(AcceptItemNotInQueue) else Ok(db.queue[index])
  }

  /// ステップ3: 提案を読み込む（FindProposal）
  pure def findProposal(db: Db, id: ItemId): Result[Proposal, AcceptProposalError] =
    match proposalOf(db, id) {
      | Proposed(p) => Ok(p)
      | NoProposal => Err(NoProposalToAccept)
      | ProposalFailed(_) => Err(NoProposalToAccept)
    }

  /// 提案を承認する（AcceptProposal）: 確認中でない → 項目 → 提案 → 確認が要るかを決める（操作を選ぶと同じ）
  pure def acceptProposal(db: Db, id: ItemId, now: Time): Result[Saved, AcceptProposalError] =
    match ensureNoDialog(db) {
      | Err(error) => Err(error)
      | Ok(_) => match findItem(db, id) {
        | Err(error) => Err(error)
        | Ok(target) => match findProposal(db, id) {
          | Err(error) => Err(error)
          | Ok(p) => Ok(CA::decideConfirmation(db, target, p.kind, p.content, ByProposal(p), now))
        }
      }
    }
}
