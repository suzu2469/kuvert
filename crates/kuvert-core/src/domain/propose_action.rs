//! 提案を作る（ProposeAction）。
//!
//! 文書: docs/workflows/propose-action.md
//! 仕様: docs/workflows/propose-action.qnt（ステップ）、docs/workflows/decision-queue.qnt（状態の遷移・守る性質・シナリオ）
//!
//! Claude に聞く（AskClaude）のは kuvert-runtime。呼ぶ前に `prepare_proposal`（項目 → まだ提案がないか → 依頼）、
//! 答えが来たらもう一度読み込んで `propose_action`（仕様と同じ判断）を通す。呼んでいる間トランザクションを開けない。

use super::queue::{
    ActionKind, Correction, DecisionQueue, Item, LinearTodo, Proposal, ProposalFailure,
    ProposalNote, ProposalState, Saved, Source, SuggestedContent, actions_for, content_fits,
    index_of, proposal_of,
};
use super::simple_types::{ItemId, ModelId};

/// AI の提案（まだ型付きではない）: 操作の種類と中身と、表示する説明
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    pub kind: ActionKind,
    pub content: SuggestedContent,
    pub note: ProposalNote,
}

/// 依存の答え: Claude に聞く（AskClaude）。構造化出力を DTO にしたもの
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClaudeAnswer {
    /// 呼べなかった（通信・API のエラー・時間切れ・API キーがない）
    ClaudeUnavailable,
    /// 応答の形が崩れていた（決めた形の JSON にならない）
    ClaudeGarbled,
    /// 操作の種類と中身の提案と説明
    ClaudeSuggests(Suggestion),
}

/// 失敗（ProposeActionError）。どちらも何も保存しない
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProposeActionError {
    /// 項目がキューにない（提案を待つ間に、片付けた・スヌーズした・解消された）
    ProposalItemNotInQueue,
    /// もう提案がある（作り直しは、提案を作り直す）
    AlreadyProposed,
}

/// AI への依頼（ProposalRequest）。項目（種類・質問の形と、信頼できない本文。腐敗防止層が区切って入れる）、
/// 選んでよい操作（表のとおり）、直しの文章、作り直す前の提案、モデル
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProposalRequest {
    pub item: Item,
    pub offered: Vec<ActionKind>,
    pub correction: Correction,
    pub previous: Option<Proposal>,
    pub model: ModelId,
}

/// ステップ: 依頼を組み立てる（BuildProposalRequest）
pub fn build_request(
    target: &Item,
    correction: Correction,
    previous: Option<Proposal>,
    model: &ModelId,
) -> ProposalRequest {
    ProposalRequest {
        item: target.clone(),
        offered: actions_for(target.kind()).to_vec(),
        correction,
        previous,
        model: model.clone(),
    }
}

/// 表示する説明を項目に合わせる（ShapeNote）。Linear でやることは Linear の項目にだけ残す。判断はしない
pub fn shape_note(target: &Item, note: ProposalNote) -> ProposalNote {
    match target.source() {
        Source::Linear => note,
        Source::GitHub | Source::Gmail | Source::Slack | Source::ClaudeCode | Source::Hermes => {
            ProposalNote {
                linear_todo: LinearTodo::NoLinearTodo,
                ..note
            }
        }
    }
}

/// ステップ: 応答を型付きの提案にする（ParseProposal）。表にない操作、操作に合わない中身、形の崩れた応答は捨てる
pub fn parse_proposal(
    target: &Item,
    answer: ClaudeAnswer,
    model: &ModelId,
    revision: u32,
    correction: Correction,
) -> Result<Proposal, ProposalFailure> {
    match answer {
        ClaudeAnswer::ClaudeUnavailable => Err(ProposalFailure::CallFailed),
        ClaudeAnswer::ClaudeGarbled => Err(ProposalFailure::MalformedAnswer),
        ClaudeAnswer::ClaudeSuggests(s) => {
            if !actions_for(target.kind()).contains(&s.kind) {
                return Err(ProposalFailure::ActionNotInTable);
            }
            let content =
                content_fits(target, s.kind, &s.content).ok_or(ProposalFailure::ContentInvalid)?;
            Ok(Proposal::new(
                s.kind,
                content,
                model.clone(),
                revision,
                correction,
                shape_note(target, s.note),
            ))
        }
    }
}

/// ステップ1: 項目を読み込む（FindItem）
pub fn find_item<'a>(db: &'a DecisionQueue, id: &ItemId) -> Result<&'a Item, ProposeActionError> {
    index_of(db.queue(), id)
        .and_then(|i| db.queue().get(i))
        .ok_or(ProposeActionError::ProposalItemNotInQueue)
}

/// ステップ2: まだ提案がないかを確かめる（EnsureNoProposal）。作れなかった項目は、もう一度作ってよい（手で頼んだとき）
pub fn ensure_no_proposal<'a>(
    db: &DecisionQueue,
    id: &'a ItemId,
) -> Result<&'a ItemId, ProposeActionError> {
    match proposal_of(db, id) {
        ProposalState::Proposed(_) => Err(ProposeActionError::AlreadyProposed),
        ProposalState::NoProposal | ProposalState::ProposalFailed(_) => Ok(id),
    }
}

/// 呼ぶ前の判断: 項目 → まだ提案がないか → 依頼を組み立てる（Claude に聞くのは runtime）
pub fn prepare_proposal(
    db: &DecisionQueue,
    id: &ItemId,
) -> Result<ProposalRequest, ProposeActionError> {
    let target = find_item(db, id)?;
    ensure_no_proposal(db, id)?;
    Ok(build_request(
        target,
        Correction::NoCorrection,
        None,
        db.settings().model(),
    ))
}

/// 提案を作る（ProposeAction）: 項目 → まだ提案がないか → （聞いた答えを）型付きの提案にする → 保存する。
/// 作れなかったら、その理由を保存する（成功。項目は手で処理できる）。キュー・猶予中・監査ログは変えない
pub fn propose_action(
    db: &DecisionQueue,
    id: &ItemId,
    answer: ClaudeAnswer,
) -> Result<Saved, ProposeActionError> {
    let target = find_item(db, id)?;
    ensure_no_proposal(db, id)?;
    let state = match parse_proposal(
        target,
        answer,
        db.settings().model(),
        0,
        Correction::NoCorrection,
    ) {
        Ok(proposal) => ProposalState::Proposed(Box::new(proposal)),
        Err(failure) => ProposalState::ProposalFailed(failure),
    };
    Ok(Saved::new(
        db.clone().with_proposal(id.clone(), state),
        Vec::new(),
    ))
}
