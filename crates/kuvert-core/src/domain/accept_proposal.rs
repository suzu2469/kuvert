//! 提案を承認する（AcceptProposal）。
//!
//! 文書: docs/workflows/accept-proposal.md
//! 仕様: docs/workflows/accept-proposal.qnt（ステップ）、docs/workflows/decision-queue.qnt（状態の遷移・守る性質・シナリオ）

use super::choose_action::decide_confirmation;
use super::queue::{
    Awaiting, Basis, DecisionQueue, Item, Proposal, ProposalState, Saved, index_of, proposal_of,
};
use super::simple_types::{ItemId, Timestamp};

/// 失敗（AcceptProposalError）。どれも何も保存しない
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AcceptProposalError {
    /// 確認ダイアログを開いている
    AcceptDialogOpen,
    /// 項目がキューにない
    AcceptItemNotInQueue,
    /// 承認できる提案がない（まだない・作れなかった）
    NoProposalToAccept,
}

/// ステップ1: 確認中でないかを確かめる
pub fn ensure_no_dialog(db: &DecisionQueue) -> Result<&DecisionQueue, AcceptProposalError> {
    match db.awaiting() {
        Awaiting::NoDialog => Ok(db),
        Awaiting::Showing(_) => Err(AcceptProposalError::AcceptDialogOpen),
    }
}

/// ステップ2: 項目を読み込む（FindItem）
pub fn find_item<'a>(db: &'a DecisionQueue, id: &ItemId) -> Result<&'a Item, AcceptProposalError> {
    index_of(db.queue(), id)
        .and_then(|i| db.queue().get(i))
        .ok_or(AcceptProposalError::AcceptItemNotInQueue)
}

/// ステップ3: 提案を読み込む（FindProposal）
pub fn find_proposal<'a>(
    db: &'a DecisionQueue,
    id: &ItemId,
) -> Result<&'a Proposal, AcceptProposalError> {
    match proposal_of(db, id) {
        ProposalState::Proposed(p) => Ok(p.as_ref()),
        ProposalState::NoProposal | ProposalState::ProposalFailed(_) => {
            Err(AcceptProposalError::NoProposalToAccept)
        }
    }
}

/// 提案を承認する（AcceptProposal）: 確認中でない → 項目 → 提案 → 確認が要るかを決める（操作を選ぶと同じ）。
/// 中身は提案の中身（下書きや入力中の回答から作り直さない）
pub fn accept_proposal(
    db: &DecisionQueue,
    id: &ItemId,
    now: Timestamp,
) -> Result<Saved, AcceptProposalError> {
    let db = ensure_no_dialog(db)?;
    let target = find_item(db, id)?;
    let p = find_proposal(db, id)?;
    Ok(decide_confirmation(
        db,
        target,
        p.kind(),
        p.content().clone(),
        Basis::ByProposal(Box::new(p.clone())),
        now,
    ))
}
