//! 各サービスに反映する（ApplyToSource）。Hermes への返事と、Slack への返信・リアクションを送る。
//!
//! 文書: docs/workflows/apply-to-source.md
//! 仕様: docs/workflows/apply-to-source.qnt（ステップ。関数の名前と順番はそろえてある）、
//!       docs/workflows/decision-queue.qnt（状態の遷移・守る性質・シナリオ）
//!
//! 起動は ActionFinalized（コミットの後にアウトボックスから。少なくとも1回届く）と、「送れなかった」の再試行。
//! 送る（SendToHermes・SendToSlack）と確かめる（FindMyPost）は kuvert-runtime でトランザクションの外。送る前の判断
//! （decide_reply）と、送った結果の記録（record_reply・record_slack_reply・record_slack_check）を分けた。
//! Slack には冪等キーがないので、送る前に「届いたか分からない」を保存し（SlackSendNow の Saved）、その記録を送り直す
//! ときは先に Slack を読んで確かめる（SlackCheckFirst）。同じ記録を同時に送るのは1件だけ（runtime が判断と同じ
//! トランザクションで決める）。

use super::queue::{
    ActionKind, AgentAnswers, AuditEntry, AuthProblem, Connection, Content, DecisionQueue,
    EntryState, Operation, Outage, Reflection, Saved, SlackReaction, SlackThreadRef, Source,
    SourceRef,
};
use super::simple_types::{EntryId, IdempotencyKey, InstructionText, ItemId, ReplyText, Timestamp};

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

/// Slack への返信（SlackReply）= スレッドへの返信（DM ならその DM へ）OR 項目が見た最新のメッセージへのリアクション
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SlackReply {
    PostReply(ReplyText),
    AddReaction(SlackReaction),
}

/// 反映の計画（ReplyPlan）= 何も送らない OR Hermes に返事する OR Slack に返信する
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReplyPlan {
    NoSend,
    SendToHermes(HermesReply),
    SendToSlack(SlackReply),
}

/// Slack に送る依頼（SlackRequest）。行き先は記録の参照（会話と、項目が見た最新のメッセージ）。作れるのは decide_reply だけ
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlackRequest {
    entry_id: EntryId,
    item_id: ItemId,
    target: SlackThreadRef,
    reply: SlackReply,
}

impl SlackRequest {
    pub fn entry_id(&self) -> EntryId {
        self.entry_id
    }
    pub fn item_id(&self) -> &ItemId {
        &self.item_id
    }
    pub fn target(&self) -> &SlackThreadRef {
        &self.target
    }
    pub fn reply(&self) -> &SlackReply {
        &self.reply
    }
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
    /// 送るものがない（Hermes・Slack 以外、スヌーズ、完了）。何も保存しない
    NothingToSend,
    /// もう届いた、または答えられなかったと記録してある（重複して届いた ActionFinalized）。何も保存しない
    AlreadyHandled,
    /// 相手側で解消済みなので送らない。「答えられなかった」を保存する
    SkipResolved(Box<Saved>),
    /// Hermes に送る
    MustSend(ReplyRequest),
    /// Slack に送りかけた記録（届いたか分からない）。送る前に、Slack を読んで確かめる。何も保存しない
    SlackCheckFirst(SlackRequest),
    /// Slack に送る。先に「届いたか分からない」を保存してから（Saved）、送る
    SlackSendNow(Box<Saved>, SlackRequest),
}

/// 依存の答え: Hermes に送る（SendToHermes）= 受け付けた OR もう解消されている（already_resolved・
/// stale_generation・expired）OR 届かなかった（ゲートウェイがない、attach の失敗、時間切れ、invalid_params）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HermesAnswer {
    HermesAccepted,
    HermesAlreadyResolved,
    HermesUnreachable,
}

/// 依存の答え: Slack に送る（SendToSlack。chat.postMessage・reactions.add）
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SlackAnswer {
    /// 投稿できた（ok: true。リアクションの already_reacted も同じ）
    SlackPosted,
    /// 投稿していない（HTTP 429、送る前の通信の失敗）
    SlackNotPosted,
    /// 投稿したか分からない（時間切れ、5xx、internal_error・fatal_error）
    SlackOutcomeUnknown,
    /// 行き先がもうない（channel_not_found・thread_not_found・message_not_found・is_archived・スレッドのロック・
    /// not_in_channel）
    SlackTargetGone,
    /// 認証・権限（invalid_auth・token_revoked・account_inactive・missing_scope）。理由つき
    SlackAuthRejected(AuthProblem),
}

/// 依存の答え: Slack を読んで確かめる（FindMyPost。conversations.replies / conversations.history）。
/// 記録の時刻より後の、自分の同じ文面の投稿（リアクションなら、同じリアクションを付け直して ok か already_reacted）が
/// あったか
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlackCheck {
    FoundMine,
    NotFoundMine,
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

/// ステップ2（Hermes）: 何を送るかを決める（PlanHermesReply）。Hermes の承認・質問・次の指示だけ
pub fn plan_hermes_reply(entry: &AuditEntry) -> ReplyPlan {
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
                | Content::Instruction(_)
                | Content::Reaction(_),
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

/// ステップ2（Slack）: 何を送るかを決める（PlanSlackReply）。Slack の返信とリアクションだけ。完了はローカルで
/// 片付けるだけで、Slack には何も送らない（既読にもしない。合意 C4）
pub fn plan_slack_reply(entry: &AuditEntry) -> ReplyPlan {
    if entry.source_ref().slack().is_none() {
        return ReplyPlan::NoSend;
    }
    match entry.operation() {
        Operation::SnoozeUntil { .. } => ReplyPlan::NoSend,
        Operation::Act { kind, content } => match (kind, content) {
            (ActionKind::SendReply, Content::ReplyBody(text)) => {
                ReplyPlan::SendToSlack(SlackReply::PostReply(text.clone()))
            }
            (ActionKind::React, Content::Reaction(reaction)) => {
                ReplyPlan::SendToSlack(SlackReply::AddReaction(*reaction))
            }
            (ActionKind::MarkDone, _) => ReplyPlan::NoSend,
            (
                ActionKind::SendReply | ActionKind::React,
                Content::NoContent
                | Content::ReplyBody(_)
                | Content::AgentAnswers(_)
                | Content::Instruction(_)
                | Content::Reaction(_),
            )
            | (
                ActionKind::Approve
                | ActionKind::Merge
                | ActionKind::Allow
                | ActionKind::Deny
                | ActionKind::AllowForSession
                | ActionKind::AnswerAgent
                | ActionKind::SendInstruction
                | ActionKind::Rerun
                | ActionKind::Archive
                | ActionKind::ArchiveAll,
                _,
            ) => ReplyPlan::NoSend,
        },
    }
}

/// ステップ2: 何を送るかを決める（PlanReply）。Slack の項目は Slack へ、それ以外は Hermes の判断へ。ほかのソースには
/// 送らない
pub fn plan_reply(entry: &AuditEntry) -> ReplyPlan {
    if entry.source() == Source::Slack {
        plan_slack_reply(entry)
    } else {
        plan_hermes_reply(entry)
    }
}

/// 冪等キー（IdempotencyKey）。記録ごとに決まり、送り直しても変わらない
pub fn idempotency_key(entry: &AuditEntry) -> IdempotencyKey {
    IdempotencyKey::of(entry.id(), entry.item_id())
}

/// Slack の行き先（記録の参照から。Slack の記録でなければ、なし）
pub fn slack_target(entry: &AuditEntry) -> Option<SlackThreadRef> {
    entry.source_ref().slack().cloned()
}

/// Slack に送る前に判断する（DecideSlackReply）: もう済んでいるか → 送りかけていたら確かめる → Slack 側で答え済みか →
/// 「届いたか分からない」を保存してから送る。送りかけた記録は、ほかの判断より先に確かめる
pub fn decide_slack_reply(
    db: &DecisionQueue,
    entry: &AuditEntry,
    reply: SlackReply,
) -> ReplyDecision {
    let Some(target) = slack_target(entry) else {
        return ReplyDecision::NothingToSend;
    };
    let request = SlackRequest {
        entry_id: entry.id(),
        item_id: entry.item_id().clone(),
        target,
        reply,
    };
    match entry.reflection() {
        Reflection::Reflected | Reflection::NotAnswerable => ReplyDecision::AlreadyHandled,
        Reflection::Unconfirmed => ReplyDecision::SlackCheckFirst(request),
        Reflection::NotReflected | Reflection::SendFailed => {
            if db.resolved_waits().contains(request.item_id()) {
                ReplyDecision::SkipResolved(Box::new(Saved::new(
                    db.clone()
                        .with_reflection(entry.id(), Reflection::NotAnswerable),
                    Vec::new(),
                )))
            } else {
                ReplyDecision::SlackSendNow(
                    Box::new(Saved::new(
                        db.clone()
                            .with_reflection(entry.id(), Reflection::Unconfirmed),
                        Vec::new(),
                    )),
                    request,
                )
            }
        }
    }
}

/// 送る前に判断する（DecideReply）: 記録 → 何を送るか → もう済んでいるか → Hermes 側で解消済みか → 送る
/// （Slack は DecideSlackReply）
pub fn decide_reply(
    db: &DecisionQueue,
    entry_id: EntryId,
) -> Result<ReplyDecision, ApplyToSourceError> {
    let entry = find_entry(db, entry_id)?;
    match plan_reply(entry) {
        ReplyPlan::NoSend => Ok(ReplyDecision::NothingToSend),
        ReplyPlan::SendToSlack(reply) => Ok(decide_slack_reply(db, entry, reply)),
        ReplyPlan::SendToHermes(reply) => match entry.reflection() {
            Reflection::Reflected | Reflection::NotAnswerable => Ok(ReplyDecision::AlreadyHandled),
            Reflection::NotReflected | Reflection::SendFailed | Reflection::Unconfirmed => {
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

/// 記録の「外部への反映」が、もう変わらない状態（届いた・答えられなかった）か
pub fn is_settled(db: &DecisionQueue, id: EntryId) -> bool {
    db.entry(id).is_some_and(|entry| {
        matches!(
            entry.reflection(),
            Reflection::Reflected | Reflection::NotAnswerable
        )
    })
}

/// 記録の「外部への反映」を変える。もう変わらない状態の記録はそのまま（同じ記録を2つの処理が送ったときも、
/// 「届いた」を「答えられなかった」で上書きしない）
pub fn settle(db: DecisionQueue, id: EntryId, reflection: Reflection) -> DecisionQueue {
    if is_settled(&db, id) {
        db
    } else {
        db.with_reflection(id, reflection)
    }
}

/// Slack に送った結果を記録する（RecordSlackReply）。「届いた」は Slack が受け付けたときだけ。分からなければ
/// 「届いたか分からない」のまま（送り直す前に確かめる）。行き先がなければ「答えられなかった」にして待ちを解消にする。
/// 認証・権限なら「送れなかった」にして、Slack の接続を「再認証が必要」（理由つき）にする
pub fn record_slack_reply(
    db: &DecisionQueue,
    request: &SlackRequest,
    answer: &SlackAnswer,
    now: Timestamp,
) -> Saved {
    let db = db.clone();
    let id = request.entry_id;
    let next = match answer {
        SlackAnswer::SlackPosted => settle(db, id, Reflection::Reflected),
        SlackAnswer::SlackNotPosted => settle(db, id, Reflection::SendFailed),
        SlackAnswer::SlackOutcomeUnknown => settle(db, id, Reflection::Unconfirmed),
        SlackAnswer::SlackTargetGone => {
            settle(db, id, Reflection::NotAnswerable).with_resolved_wait(request.item_id.clone())
        }
        SlackAnswer::SlackAuthRejected(problem) => {
            let settled = settle(db, id, Reflection::SendFailed);
            let sources = settled.sources().clone().set(
                Source::Slack,
                Connection::NeedsReauth(Outage {
                    since: now,
                    problem: problem.clone(),
                }),
            );
            settled.with_sources(sources)
        }
    };
    Saved::new(next, Vec::new())
}

/// 確かめた結果を記録する（RecordSlackCheck）。自分の投稿・リアクションがあれば「届いた」、なければ「送れなかった」
/// （次の送り直しで送る。そのときに Slack 側で答え済みかも見る）
pub fn record_slack_check(db: &DecisionQueue, request: &SlackRequest, check: SlackCheck) -> Saved {
    let db = db.clone();
    let next = match check {
        SlackCheck::FoundMine => settle(db, request.entry_id, Reflection::Reflected),
        SlackCheck::NotFoundMine => settle(db, request.entry_id, Reflection::SendFailed),
    };
    Saved::new(next, Vec::new())
}
