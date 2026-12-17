//! 各サービスに反映する（ApplyToSource）。今回は Hermes への返事だけを送る（A3）。
//!
//! 文書: docs/workflows/apply-to-source.md
//! 仕様: docs/workflows/apply-to-source.qnt（ステップ）、docs/workflows/decision-queue.qnt（状態の遷移・守る性質・シナリオ）
//!
//! 起動は ActionFinalized（コミットの後にアウトボックスから。少なくとも1回届く）と、「送れなかった」の再試行。
//! 送る（SendToHermes）は kuvert-runtime でトランザクションの外。送る前の判断（decide_reply）と、送った結果の記録
//! （record_reply）を分けた。

use super::queue::{
    ActionKind, AgentAnswers, AuditEntry, Content, DecisionQueue, EntryState, Operation,
    Reflection, Saved, Source, SourceRef,
};
use super::simple_types::{EntryId, IdempotencyKey, InstructionText, ItemId};

/// Hermes の承認の答え（once・deny・session。always は出さずターミナルに任せる。合意 B2）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApprovalChoice {
    Once,
    Deny,
    Session,
}

impl ApprovalChoice {
    /// approval.respond の choice
    pub fn wire(self) -> &'static str {
        match self {
            ApprovalChoice::Once => "once",
            ApprovalChoice::Deny => "deny",
            ApprovalChoice::Session => "session",
        }
    }
}

/// Hermes への返事（HermesReply）= 承認の答え OR 質問への回答 OR 次の指示（prompt.submit）
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HermesReply {
    ApprovalReply(ApprovalChoice),
    ClarifyReply(AgentAnswers),
    PromptReply(InstructionText),
}

/// 反映の計画（ReplyPlan）= 何も送らない OR Hermes に返事する
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReplyPlan {
    NoSend,
    SendToHermes(HermesReply),
}

/// Hermes に送る依頼（ReplyRequest）。key は冪等キー（記録 ID から決める）。作れるのは decide_reply だけ
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplyRequest {
    entry_id: EntryId,
    item_id: ItemId,
    source_ref: SourceRef,
    reply: HermesReply,
    key: IdempotencyKey,
}

impl ReplyRequest {
    pub fn entry_id(&self) -> EntryId {
        self.entry_id
    }
    pub fn item_id(&self) -> &ItemId {
        &self.item_id
    }
    pub fn source_ref(&self) -> &SourceRef {
        &self.source_ref
    }
    pub fn reply(&self) -> &HermesReply {
        &self.reply
    }
    pub fn key(&self) -> &IdempotencyKey {
        &self.key
    }
}

/// 送る前の判断の結果（ReplyDecision）
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReplyDecision {
    /// 送るものがない（Hermes 以外、スヌーズ、完了）。何も保存しない
    NothingToSend,
    /// もう届いた、または答えられなかったと記録してある（重複して届いた ActionFinalized）。何も保存しない
    AlreadyHandled,
    /// Hermes 側で解消済みなので送らない。「答えられなかった」を保存する
    SkipResolved(Box<Saved>),
    /// Hermes に送る
    MustSend(ReplyRequest),
}

/// 依存の答え: Hermes に送る（SendToHermes）= 受け付けた OR もう解消されている（already_resolved・
/// stale_generation・expired）OR 届かなかった（ゲートウェイがない、attach の失敗、時間切れ、invalid_params）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HermesAnswer {
    HermesAccepted,
    HermesAlreadyResolved,
    HermesUnreachable,
}

/// 失敗（ApplyToSourceError）= 確定した記録がない
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApplyToSourceError {
    UnknownEntry(EntryId),
}

/// ステップ1: 記録を読み込む（FindEntry）。確定した記録だけ
pub fn find_entry(
    db: &DecisionQueue,
    entry_id: EntryId,
) -> Result<&AuditEntry, ApplyToSourceError> {
    db.log()
        .iter()
        .find(|entry| entry.id() == entry_id && entry.state() == EntryState::Finalized)
        .ok_or(ApplyToSourceError::UnknownEntry(entry_id))
}

/// ステップ2: 何を送るかを決める（PlanReply）。Hermes の承認・質問・次の指示だけ。ほかのソースには送らない
pub fn plan_reply(entry: &AuditEntry) -> ReplyPlan {
    if entry.source() != Source::Hermes {
        return ReplyPlan::NoSend;
    }
    match entry.operation() {
        Operation::SnoozeUntil { .. } => ReplyPlan::NoSend,
        Operation::Act { kind, content } => match (kind, content) {
            (ActionKind::Allow, _) => {
                ReplyPlan::SendToHermes(HermesReply::ApprovalReply(ApprovalChoice::Once))
            }
            (ActionKind::Deny, _) => {
                ReplyPlan::SendToHermes(HermesReply::ApprovalReply(ApprovalChoice::Deny))
            }
            (ActionKind::AllowForSession, _) => {
                ReplyPlan::SendToHermes(HermesReply::ApprovalReply(ApprovalChoice::Session))
            }
            (ActionKind::AnswerAgent, Content::AgentAnswers(answers)) => {
                ReplyPlan::SendToHermes(HermesReply::ClarifyReply(answers.clone()))
            }
            (ActionKind::SendInstruction, Content::Instruction(text)) => {
                ReplyPlan::SendToHermes(HermesReply::PromptReply(text.clone()))
            }
            (
                ActionKind::AnswerAgent | ActionKind::SendInstruction,
                Content::NoContent
                | Content::ReplyBody(_)
                | Content::AgentAnswers(_)
                | Content::Instruction(_),
            )
            | (
                ActionKind::Approve
                | ActionKind::Merge
                | ActionKind::SendReply
                | ActionKind::React
                | ActionKind::Rerun
                | ActionKind::MarkDone
                | ActionKind::Archive
                | ActionKind::ArchiveAll,
                _,
            ) => ReplyPlan::NoSend,
        },
    }
}

/// 冪等キー（IdempotencyKey）。記録ごとに決まり、送り直しても変わらない
pub fn idempotency_key(entry: &AuditEntry) -> IdempotencyKey {
    IdempotencyKey::of(entry.id(), entry.item_id())
}

/// 送る前に判断する（DecideReply）: 記録 → 何を送るか → もう済んでいるか → Hermes 側で解消済みか → 送る
pub fn decide_reply(
    db: &DecisionQueue,
    entry_id: EntryId,
) -> Result<ReplyDecision, ApplyToSourceError> {
    let entry = find_entry(db, entry_id)?;
    match plan_reply(entry) {
        ReplyPlan::NoSend => Ok(ReplyDecision::NothingToSend),
        ReplyPlan::SendToHermes(reply) => match entry.reflection() {
            Reflection::Reflected | Reflection::NotAnswerable => Ok(ReplyDecision::AlreadyHandled),
            Reflection::NotReflected | Reflection::SendFailed => {
                if db.resolved_waits().contains(entry.item_id()) {
                    Ok(ReplyDecision::SkipResolved(Box::new(Saved::new(
                        db.clone()
                            .with_reflection(entry_id, Reflection::NotAnswerable),
                        Vec::new(),
                    ))))
                } else {
                    Ok(ReplyDecision::MustSend(ReplyRequest {
                        entry_id,
                        item_id: entry.item_id().clone(),
                        source_ref: entry.source_ref().clone(),
                        reply,
                        key: idempotency_key(entry),
                    }))
                }
            }
        },
    }
}

/// 送った結果を記録する（RecordReply）。「届いた」は Hermes が受け付けたときだけ。もう解消されていたら
/// 「答えられなかった」にして、その待ちを解消にする。届かなかったら「送れなかった」（再試行できる）
pub fn record_reply(db: &DecisionQueue, request: &ReplyRequest, answer: HermesAnswer) -> Saved {
    let next = match answer {
        HermesAnswer::HermesAccepted => db
            .clone()
            .with_reflection(request.entry_id, Reflection::Reflected),
        HermesAnswer::HermesAlreadyResolved => db
            .clone()
            .with_reflection(request.entry_id, Reflection::NotAnswerable)
            .with_resolved_wait(request.item_id.clone()),
        HermesAnswer::HermesUnreachable => db
            .clone()
            .with_reflection(request.entry_id, Reflection::SendFailed),
    };
    Saved::new(next, Vec::new())
}
