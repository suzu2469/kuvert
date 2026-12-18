// 提案を作り直す（RemakeProposal）の形式仕様
//
// 流れの説明は remake-proposal.md。状態の遷移・守る性質・シナリオは decision-queue.qnt。
// 検査（このフォルダーで実行する）:
//   quint typecheck remake-proposal.qnt
//   quint test decision-queue.qnt
//
// 仕様に書いたこと / 書かなかったこと:
// - 依頼には、前の提案と直しの文章を入れる（前の直しの履歴は入れない）。
// - 作り直しに失敗したら何も保存しない。前の提案はそのまま残る（画面は「作り直せませんでした」と出す）。
// - 作り直した提案は前の提案を置き換える。前の提案は実行していないので、監査ログには残さない。
module remakeProposal {

  import queue.* from "./queue"
  import proposeAction as PA from "./propose-action"

  /// 入力（RemakeProposalCommand）= 項目 AND 直しの文章
  type RemakeProposalCommand = { itemId: ItemId, correction: str }

  /// 失敗（RemakeProposalError）。どれも何も保存しない
  type RemakeProposalError =
    // 項目がキューにない
    | RemakeItemNotInQueue
    // 直しの文章が空か空白だけ
    | BlankCorrection
    // 作り直せなかった（呼べなかった・形の崩れた応答・表にない操作・中身が合わない）。前の提案は残る
    | RemakeFailed(ProposalFailure)

  /// ステップ1: 項目を読み込む（FindItem）
  pure def findItem(db: Db, id: ItemId): Result[Item, RemakeProposalError] = {
    val index = indexOf(db.queue, id)
    if (index < 0) Err(RemakeItemNotInQueue) else Ok(db.queue[index])
  }

  /// ステップ2: 直しの文章を確かめる（ValidateCorrection）。空・空白だけは不可
  pure def validateCorrection(text: str): Result[Correction, RemakeProposalError] =
    if (isBlank(text)) Err(BlankCorrection) else Ok(CorrectionText(text))

  /// 次の作り直しの番号（前の提案があれば +1、なければ 1）
  pure def nextRevision(db: Db, id: ItemId): int =
    match proposalOf(db, id) {
      | Proposed(p) => p.revision + 1
      | NoProposal => 1
      | ProposalFailed(_) => 1
    }

  /// 提案を作り直す（RemakeProposal）: 項目 → 直しの文章 → 前の提案と直しで依頼して聞く → 型付きの提案にする → 置き換える
  pure def remakeProposal(db: Db, command: RemakeProposalCommand, answer: PA::ClaudeAnswer): Result[Saved, RemakeProposalError] =
    match findItem(db, command.itemId) {
      | Err(error) => Err(error)
      | Ok(target) => match validateCorrection(command.correction) {
        | Err(error) => Err(error)
        | Ok(correction) => match PA::parseProposal(target, answer, db.settings.model, nextRevision(db, command.itemId), correction) {
          | Err(failure) => Err(RemakeFailed(failure))
          | Ok(proposal) => Ok({ db: { ...db, proposals: db.proposals.put(command.itemId, Proposed(proposal)) }, events: [] })
        }
      }
    }
}
