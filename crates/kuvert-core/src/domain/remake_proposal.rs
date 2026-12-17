//! 提案を作り直す（RemakeProposal）。
//!
//! 文書: docs/workflows/remake-proposal.md
//! 仕様: docs/workflows/remake-proposal.qnt（ステップ）、docs/workflows/decision-queue.qnt（状態の遷移・守る性質・シナリオ）
//!
//! Claude に聞くのは kuvert-runtime。呼ぶ前に `prepare_remake`、答えが来たらもう一度読み込んで `remake_proposal`。

use super::propose_action::{ClaudeAnswer, ProposalRequest, build_request, parse_proposal};
use super::queue::{
    Correction, DecisionQueue, Item, ProposalFailure, ProposalState, Saved, index_of, proposal_of,
};
use super::simple_types::{CorrectionText, ItemId};

/// 入力（RemakeProposalCommand）= 項目 AND 直しの文章
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemakeProposalCommand {
    pub item_id: ItemId,
    pub correction: String,
}

/// 失敗（RemakeProposalError）。どれも何も保存しない
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemakeProposalError {
    /// 項目がキューにない
    RemakeItemNotInQueue,
    /// 直しの文章が空か空白だけ
    BlankCorrection,
    /// 作り直せなかった（呼べなかった・形の崩れた応答・表にない操作・中身が合わない）。前の提案は残る
    RemakeFailed(ProposalFailure),
}

/// ステップ1: 項目を読み込む（FindItem）
pub fn find_item<'a>(db: &'a DecisionQueue, id: &ItemId) -> Result<&'a Item, RemakeProposalError> {
    index_of(db.queue(), id)
        .and_then(|i| db.queue().get(i))
        .ok_or(RemakeProposalError::RemakeItemNotInQueue)
}

/// ステップ2: 直しの文章を確かめる（ValidateCorrection）。空・空白だけは不可
pub fn validate_correction(text: &str) -> Result<Correction, RemakeProposalError> {
    CorrectionText::parse(text)
        .map(Correction::CorrectionText)
        .map_err(|_| RemakeProposalError::BlankCorrection)
}

/// 次の作り直しの番号（前の提案があれば +1、なければ 1）
pub fn next_revision(db: &DecisionQueue, id: &ItemId) -> u32 {
    match proposal_of(db, id) {
        ProposalState::Proposed(p) => p.revision().saturating_add(1),
        ProposalState::NoProposal | ProposalState::ProposalFailed(_) => 1,
    }
}

/// 呼ぶ前の判断: 項目 → 直しの文章 → 前の提案と直しで依頼を組み立てる（前の直しの履歴は入れない）
pub fn prepare_remake(
    db: &DecisionQueue,
    command: &RemakeProposalCommand,
) -> Result<ProposalRequest, RemakeProposalError> {
    let target = find_item(db, &command.item_id)?;
    let correction = validate_correction(&command.correction)?;
    let previous = match proposal_of(db, &command.item_id) {
        ProposalState::Proposed(p) => Some(p.as_ref().clone()),
        ProposalState::NoProposal | ProposalState::ProposalFailed(_) => None,
    };
    Ok(build_request(
        target,
        correction,
        previous,
        db.settings().model(),
    ))
}

/// 提案を作り直す（RemakeProposal）: 項目 → 直しの文章 → （聞いた答えを）型付きの提案にする → 置き換える。
/// 前の提案は捨てる（実行していないので監査ログにも残さない。合意 B11）
pub fn remake_proposal(
    db: &DecisionQueue,
    command: &RemakeProposalCommand,
    answer: ClaudeAnswer,
) -> Result<Saved, RemakeProposalError> {
    let target = find_item(db, &command.item_id)?;
    let correction = validate_correction(&command.correction)?;
    let proposal = parse_proposal(
        target,
        answer,
        db.settings().model(),
        next_revision(db, &command.item_id),
        correction,
    )
    .map_err(RemakeProposalError::RemakeFailed)?;
    Ok(Saved::new(
        db.clone().with_proposal(
            command.item_id.clone(),
            ProposalState::Proposed(Box::new(proposal)),
        ),
        Vec::new(),
    ))
}
