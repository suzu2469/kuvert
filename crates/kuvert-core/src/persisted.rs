//! 保存先の形（DTO）: 判断待ちキューの状態とイベントを JSON にし、読み戻す。ドメインの外（境界）。
//!
//! kuvert-runtime の SQLite は、この JSON を状態の1行とアウトボックスの行に書く。ドメインの型には
//! `Deserialize` を付けず、読み戻すときは DTO → 検証 → ドメインの型（スマートコンストラクタを通す）。
//! 形を変えたら `VERSION` を上げ、古い形を読む変換を足す。

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::domain::queue::AuthProblem;
use crate::domain::queue::{
    ActionKind, AgentAnswers, AuditEntry, Awaiting, Basis, BundledThread, Check, ConfirmDisplay,
    Confirmation, Connection, Content, Correction, DecisionQueue, DestructiveChange, EntryState,
    FinalizedAction, HermesWaitRef, Item, ItemBody, LinearTodo, Message, Notice, Operation, Outage,
    PendingAction, PendingSlot, Preview, Proposal, ProposalFailure, ProposalNote, ProposalState,
    Question, QueueEvent, ReactionPick, Reflection, Settings, SlackAccount, SlackConversation,
    SlackReaction, SlackThreadRef, SnoozeOption, SnoozedItem, Source, SourceRef, Sources,
    UnconfirmedDraft,
};
use crate::domain::simple_types::{
    CorrectionText, EntryId, Grace, InstructionText, ItemId, LinearCursor, ModelId, ReplyText,
    SlackTs, Timestamp, UntrustedText, ValidationError,
};

/// 状態の JSON の形の版
pub const VERSION: u32 = 1;

/// 読み戻せなかった理由
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodeError(pub String);

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "saved state: {}", self.0)
    }
}

impl std::error::Error for DecodeError {}

impl From<ValidationError> for DecodeError {
    fn from(e: ValidationError) -> DecodeError {
        DecodeError(e.to_string())
    }
}

impl From<serde_json::Error> for DecodeError {
    fn from(e: serde_json::Error) -> DecodeError {
        DecodeError(e.to_string())
    }
}

/// 状態を JSON にする
pub fn encode_state(db: &DecisionQueue) -> String {
    serde_json::to_string(&DbDto::from(db)).unwrap_or_default()
}

/// JSON から状態を戻す
pub fn decode_state(json: &str) -> Result<DecisionQueue, DecodeError> {
    serde_json::from_str::<DbDto>(json)?.try_into()
}

/// イベントを JSON にする（アウトボックスの1行）
pub fn encode_event(event: &QueueEvent) -> String {
    serde_json::to_string(&EventDto::from(event)).unwrap_or_default()
}

/// JSON からイベントを戻す
pub fn decode_event(json: &str) -> Result<QueueEvent, DecodeError> {
    serde_json::from_str::<EventDto>(json)?.try_into()
}

fn id(raw: &str) -> Result<ItemId, DecodeError> {
    Ok(ItemId::parse(raw)?)
}

fn ts(ms: u64) -> Timestamp {
    Timestamp::from_millis(ms)
}

// ---------------------------------------------------------------------
// 値
// ---------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Copy)]
enum SourceDto {
    GitHub,
    Gmail,
    Slack,
    Linear,
    ClaudeCode,
    Hermes,
}

impl From<Source> for SourceDto {
    fn from(s: Source) -> SourceDto {
        match s {
            Source::GitHub => SourceDto::GitHub,
            Source::Gmail => SourceDto::Gmail,
            Source::Slack => SourceDto::Slack,
            Source::Linear => SourceDto::Linear,
            Source::ClaudeCode => SourceDto::ClaudeCode,
            Source::Hermes => SourceDto::Hermes,
        }
    }
}

impl From<SourceDto> for Source {
    fn from(s: SourceDto) -> Source {
        match s {
            SourceDto::GitHub => Source::GitHub,
            SourceDto::Gmail => Source::Gmail,
            SourceDto::Slack => Source::Slack,
            SourceDto::Linear => Source::Linear,
            SourceDto::ClaudeCode => Source::ClaudeCode,
            SourceDto::Hermes => Source::Hermes,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy)]
enum KindDto {
    Approve,
    Merge,
    SendReply,
    React,
    Allow,
    Deny,
    AllowForSession,
    AnswerAgent,
    SendInstruction,
    Rerun,
    MarkDone,
    Archive,
    ArchiveAll,
}

impl From<ActionKind> for KindDto {
    fn from(k: ActionKind) -> KindDto {
        match k {
            ActionKind::Approve => KindDto::Approve,
            ActionKind::Merge => KindDto::Merge,
            ActionKind::SendReply => KindDto::SendReply,
            ActionKind::React => KindDto::React,
            ActionKind::Allow => KindDto::Allow,
            ActionKind::Deny => KindDto::Deny,
            ActionKind::AllowForSession => KindDto::AllowForSession,
            ActionKind::AnswerAgent => KindDto::AnswerAgent,
            ActionKind::SendInstruction => KindDto::SendInstruction,
            ActionKind::Rerun => KindDto::Rerun,
            ActionKind::MarkDone => KindDto::MarkDone,
            ActionKind::Archive => KindDto::Archive,
            ActionKind::ArchiveAll => KindDto::ArchiveAll,
        }
    }
}

impl From<KindDto> for ActionKind {
    fn from(k: KindDto) -> ActionKind {
        match k {
            KindDto::Approve => ActionKind::Approve,
            KindDto::Merge => ActionKind::Merge,
            KindDto::SendReply => ActionKind::SendReply,
            KindDto::React => ActionKind::React,
            KindDto::Allow => ActionKind::Allow,
            KindDto::Deny => ActionKind::Deny,
            KindDto::AllowForSession => ActionKind::AllowForSession,
            KindDto::AnswerAgent => ActionKind::AnswerAgent,
            KindDto::SendInstruction => ActionKind::SendInstruction,
            KindDto::Rerun => ActionKind::Rerun,
            KindDto::MarkDone => ActionKind::MarkDone,
            KindDto::Archive => ActionKind::Archive,
            KindDto::ArchiveAll => ActionKind::ArchiveAll,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "t")]
enum ContentDto {
    None,
    Reply { text: String },
    Answers { answers: Vec<(usize, String)> },
    Instruction { text: String },
    Reaction { name: String },
}

impl From<&Content> for ContentDto {
    fn from(c: &Content) -> ContentDto {
        match c {
            Content::NoContent => ContentDto::None,
            Content::ReplyBody(t) => ContentDto::Reply {
                text: t.as_str().to_string(),
            },
            Content::AgentAnswers(a) => ContentDto::Answers {
                answers: a.answers().to_vec(),
            },
            Content::Instruction(t) => ContentDto::Instruction {
                text: t.as_str().to_string(),
            },
            Content::Reaction(r) => ContentDto::Reaction {
                name: r.name().to_string(),
            },
        }
    }
}

impl TryFrom<ContentDto> for Content {
    type Error = DecodeError;
    fn try_from(c: ContentDto) -> Result<Content, DecodeError> {
        Ok(match c {
            ContentDto::None => Content::NoContent,
            ContentDto::Reply { text } => Content::ReplyBody(ReplyText::parse(&text)?),
            ContentDto::Answers { answers } => Content::AgentAnswers(AgentAnswers(answers)),
            ContentDto::Instruction { text } => {
                Content::Instruction(InstructionText::parse(&text)?)
            }
            ContentDto::Reaction { name } => Content::Reaction(
                SlackReaction::parse(&name)
                    .ok_or_else(|| DecodeError(format!("reaction {name}")))?,
            ),
        })
    }
}

#[derive(Serialize, Deserialize, Clone, Copy)]
enum SnoozeDto {
    InOneHour,
    Tonight,
    TomorrowMorning,
    NextWeek,
}

impl From<SnoozeOption> for SnoozeDto {
    fn from(o: SnoozeOption) -> SnoozeDto {
        match o {
            SnoozeOption::InOneHour => SnoozeDto::InOneHour,
            SnoozeOption::Tonight => SnoozeDto::Tonight,
            SnoozeOption::TomorrowMorning => SnoozeDto::TomorrowMorning,
            SnoozeOption::NextWeek => SnoozeDto::NextWeek,
        }
    }
}

impl From<SnoozeDto> for SnoozeOption {
    fn from(o: SnoozeDto) -> SnoozeOption {
        match o {
            SnoozeDto::InOneHour => SnoozeOption::InOneHour,
            SnoozeDto::Tonight => SnoozeOption::Tonight,
            SnoozeDto::TomorrowMorning => SnoozeOption::TomorrowMorning,
            SnoozeDto::NextWeek => SnoozeOption::NextWeek,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "t")]
enum OperationDto {
    Act { kind: KindDto, content: ContentDto },
    Snooze { option: SnoozeDto, until: u64 },
}

impl From<&Operation> for OperationDto {
    fn from(o: &Operation) -> OperationDto {
        match o {
            Operation::Act { kind, content } => OperationDto::Act {
                kind: (*kind).into(),
                content: content.into(),
            },
            Operation::SnoozeUntil { option, until } => OperationDto::Snooze {
                option: (*option).into(),
                until: until.millis(),
            },
        }
    }
}

impl TryFrom<OperationDto> for Operation {
    type Error = DecodeError;
    fn try_from(o: OperationDto) -> Result<Operation, DecodeError> {
        Ok(match o {
            OperationDto::Act { kind, content } => Operation::Act {
                kind: kind.into(),
                content: content.try_into()?,
            },
            OperationDto::Snooze { option, until } => Operation::SnoozeUntil {
                option: option.into(),
                until: ts(until),
            },
        })
    }
}

// ---------------------------------------------------------------------
// 項目
// ---------------------------------------------------------------------

#[derive(Serialize, Deserialize)]
struct NoticeDto {
    title: String,
    reason: String,
    why: String,
    who: String,
    crumbs: Vec<String>,
    reference: String,
    url: Option<String>,
    props: Vec<(String, String)>,
    confirm: Option<(String, Vec<(String, String)>)>,
}

impl From<&Notice> for NoticeDto {
    fn from(n: &Notice) -> NoticeDto {
        NoticeDto {
            title: n.title.clone(),
            reason: n.reason.clone(),
            why: n.why.clone(),
            who: n.who.clone(),
            crumbs: n.crumbs.clone(),
            reference: n.reference.clone(),
            url: n.url.clone(),
            props: n.props.clone(),
            confirm: n
                .confirm
                .as_ref()
                .map(|c| (c.title.clone(), c.rows.clone())),
        }
    }
}

impl From<NoticeDto> for Notice {
    fn from(n: NoticeDto) -> Notice {
        Notice {
            title: n.title,
            reason: n.reason,
            why: n.why,
            who: n.who,
            crumbs: n.crumbs,
            reference: n.reference,
            url: n.url,
            props: n.props,
            confirm: n
                .confirm
                .map(|(title, rows)| ConfirmDisplay { title, rows }),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct DraftDto {
    original: String,
    text: String,
}

impl From<&UnconfirmedDraft> for DraftDto {
    fn from(d: &UnconfirmedDraft) -> DraftDto {
        DraftDto {
            original: d.original.clone(),
            text: d.text.clone(),
        }
    }
}

impl From<DraftDto> for UnconfirmedDraft {
    fn from(d: DraftDto) -> UnconfirmedDraft {
        UnconfirmedDraft {
            original: d.original,
            text: d.text,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct MessageDto {
    from: String,
    at: u64,
    text: String,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "t")]
enum QuestionDto {
    Choice {
        prompt: String,
        choices: Vec<String>,
        picked: Option<usize>,
    },
    Free {
        prompt: String,
        text: String,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "t")]
enum BodyDto {
    Permission {
        message: String,
        command: String,
    },
    Review {
        body: String,
        files: Vec<String>,
    },
    Thread {
        messages: Vec<MessageDto>,
        draft: DraftDto,
        /// 選んだリアクションの name（なし = まだ選んでいない）
        #[serde(default)]
        reaction: Option<String>,
    },
    Clarify {
        questions: Vec<QuestionDto>,
    },
    Mail {
        messages: Vec<MessageDto>,
        draft: DraftDto,
    },
    Issue {
        body: String,
    },
    Ci {
        checks: Vec<(String, bool, Option<String>)>,
        more_passed: u32,
    },
    MergeReady {
        body: String,
    },
    Bundle {
        threads: Vec<(String, u64)>,
    },
    TurnEnded {
        report: String,
        draft: DraftDto,
    },
    AgentStopped {
        error: String,
        draft: DraftDto,
    },
}

fn messages_dto(ms: &[Message]) -> Vec<MessageDto> {
    ms.iter()
        .map(|m| MessageDto {
            from: m.from.clone(),
            at: m.at.millis(),
            text: m.text.for_display().to_string(),
        })
        .collect()
}

fn messages_of(ms: Vec<MessageDto>) -> Vec<Message> {
    ms.into_iter()
        .map(|m| Message {
            from: m.from,
            at: ts(m.at),
            text: UntrustedText::new(m.text),
        })
        .collect()
}

impl From<&ItemBody> for BodyDto {
    fn from(b: &ItemBody) -> BodyDto {
        let t = |u: &UntrustedText| u.for_display().to_string();
        match b {
            ItemBody::Permission { message, command } => BodyDto::Permission {
                message: t(message),
                command: t(command),
            },
            ItemBody::Review { body, files } => BodyDto::Review {
                body: t(body),
                files: files.clone(),
            },
            ItemBody::Thread {
                messages,
                draft,
                reaction,
            } => BodyDto::Thread {
                messages: messages_dto(messages),
                draft: draft.into(),
                reaction: match reaction {
                    ReactionPick::NoReactionPicked => None,
                    ReactionPick::ReactionPicked(name) => Some(name.clone()),
                },
            },
            ItemBody::Clarify { questions } => BodyDto::Clarify {
                questions: questions
                    .iter()
                    .map(|q| match q {
                        Question::Choice {
                            prompt,
                            choices,
                            picked,
                        } => QuestionDto::Choice {
                            prompt: prompt.clone(),
                            choices: choices.clone(),
                            picked: *picked,
                        },
                        Question::Free { prompt, text } => QuestionDto::Free {
                            prompt: prompt.clone(),
                            text: text.clone(),
                        },
                    })
                    .collect(),
            },
            ItemBody::Mail { messages, draft } => BodyDto::Mail {
                messages: messages_dto(messages),
                draft: draft.into(),
            },
            ItemBody::Issue { body } => BodyDto::Issue { body: t(body) },
            ItemBody::Ci {
                checks,
                more_passed,
            } => BodyDto::Ci {
                checks: checks
                    .iter()
                    .map(|c| (c.name.clone(), c.passed, c.note.clone()))
                    .collect(),
                more_passed: *more_passed,
            },
            ItemBody::MergeReady { body } => BodyDto::MergeReady { body: t(body) },
            ItemBody::Bundle { threads } => BodyDto::Bundle {
                threads: threads
                    .iter()
                    .map(|b| (t(&b.subject), b.at.millis()))
                    .collect(),
            },
            ItemBody::TurnEnded { report, draft } => BodyDto::TurnEnded {
                report: t(report),
                draft: draft.into(),
            },
            ItemBody::AgentStopped { error, draft } => BodyDto::AgentStopped {
                error: t(error),
                draft: draft.into(),
            },
        }
    }
}

impl From<BodyDto> for ItemBody {
    fn from(b: BodyDto) -> ItemBody {
        let u = UntrustedText::new;
        match b {
            BodyDto::Permission { message, command } => ItemBody::Permission {
                message: u(message),
                command: u(command),
            },
            BodyDto::Review { body, files } => ItemBody::Review {
                body: u(body),
                files,
            },
            BodyDto::Thread {
                messages,
                draft,
                reaction,
            } => ItemBody::Thread {
                messages: messages_of(messages),
                draft: draft.into(),
                reaction: reaction
                    .map_or(ReactionPick::NoReactionPicked, ReactionPick::ReactionPicked),
            },
            BodyDto::Clarify { questions } => ItemBody::Clarify {
                questions: questions
                    .into_iter()
                    .map(|q| match q {
                        QuestionDto::Choice {
                            prompt,
                            choices,
                            picked,
                        } => Question::Choice {
                            prompt,
                            choices,
                            picked,
                        },
                        QuestionDto::Free { prompt, text } => Question::Free { prompt, text },
                    })
                    .collect(),
            },
            BodyDto::Mail { messages, draft } => ItemBody::Mail {
                messages: messages_of(messages),
                draft: draft.into(),
            },
            BodyDto::Issue { body } => ItemBody::Issue { body: u(body) },
            BodyDto::Ci {
                checks,
                more_passed,
            } => ItemBody::Ci {
                checks: checks
                    .into_iter()
                    .map(|(name, passed, note)| Check { name, passed, note })
                    .collect(),
                more_passed,
            },
            BodyDto::MergeReady { body } => ItemBody::MergeReady { body: u(body) },
            BodyDto::Bundle { threads } => ItemBody::Bundle {
                threads: threads
                    .into_iter()
                    .map(|(subject, at)| BundledThread {
                        subject: u(subject),
                        at: ts(at),
                    })
                    .collect(),
            },
            BodyDto::TurnEnded { report, draft } => ItemBody::TurnEnded {
                report: u(report),
                draft: draft.into(),
            },
            BodyDto::AgentStopped { error, draft } => ItemBody::AgentStopped {
                error: u(error),
                draft: draft.into(),
            },
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "t")]
enum SourceRefDto {
    HermesApproval {
        session: String,
        prompt_id: String,
        generation: i64,
    },
    HermesClarifyBatch {
        session: String,
        request_id: String,
        qids: Vec<String>,
    },
    HermesClarify {
        session: String,
        prompt_id: String,
        generation: i64,
    },
    HermesTurn {
        session: String,
        turn_id: String,
    },
    Linear {
        notification_id: String,
        url: Option<String>,
    },
    Slack {
        channel: String,
        thread_ts: Option<String>,
        latest: String,
        label: String,
        permalink: String,
    },
    Other,
}

impl From<&SourceRef> for SourceRefDto {
    fn from(r: &SourceRef) -> SourceRefDto {
        match r {
            SourceRef::Hermes { session_id, wait } => {
                let session = session_id.clone();
                match wait {
                    HermesWaitRef::Approval {
                        prompt_id,
                        generation,
                    } => SourceRefDto::HermesApproval {
                        session,
                        prompt_id: prompt_id.clone(),
                        generation: *generation,
                    },
                    HermesWaitRef::ClarifyBatch { request_id, qids } => {
                        SourceRefDto::HermesClarifyBatch {
                            session,
                            request_id: request_id.clone(),
                            qids: qids.clone(),
                        }
                    }
                    HermesWaitRef::Clarify {
                        prompt_id,
                        generation,
                    } => SourceRefDto::HermesClarify {
                        session,
                        prompt_id: prompt_id.clone(),
                        generation: *generation,
                    },
                    HermesWaitRef::Turn { turn_id } => SourceRefDto::HermesTurn {
                        session,
                        turn_id: turn_id.clone(),
                    },
                }
            }
            SourceRef::Linear {
                notification_id,
                url,
            } => SourceRefDto::Linear {
                notification_id: notification_id.clone(),
                url: url.clone(),
            },
            SourceRef::Slack(s) => SourceRefDto::Slack {
                channel: s.conversation.channel.clone(),
                thread_ts: s
                    .conversation
                    .thread_ts
                    .as_ref()
                    .map(|t| t.as_str().to_string()),
                latest: s.latest.as_str().to_string(),
                label: s.label.clone(),
                permalink: s.permalink.clone(),
            },
            SourceRef::Other => SourceRefDto::Other,
        }
    }
}

impl TryFrom<SourceRefDto> for SourceRef {
    type Error = DecodeError;
    fn try_from(r: SourceRefDto) -> Result<SourceRef, DecodeError> {
        let hermes = |session_id, wait| SourceRef::Hermes { session_id, wait };
        Ok(match r {
            SourceRefDto::HermesApproval {
                session,
                prompt_id,
                generation,
            } => hermes(
                session,
                HermesWaitRef::Approval {
                    prompt_id,
                    generation,
                },
            ),
            SourceRefDto::HermesClarifyBatch {
                session,
                request_id,
                qids,
            } => hermes(session, HermesWaitRef::ClarifyBatch { request_id, qids }),
            SourceRefDto::HermesClarify {
                session,
                prompt_id,
                generation,
            } => hermes(
                session,
                HermesWaitRef::Clarify {
                    prompt_id,
                    generation,
                },
            ),
            SourceRefDto::HermesTurn { session, turn_id } => {
                hermes(session, HermesWaitRef::Turn { turn_id })
            }
            SourceRefDto::Linear {
                notification_id,
                url,
            } => SourceRef::Linear {
                notification_id,
                url,
            },
            SourceRefDto::Slack {
                channel,
                thread_ts,
                latest,
                label,
                permalink,
            } => SourceRef::Slack(SlackThreadRef {
                conversation: SlackConversation {
                    channel,
                    thread_ts: thread_ts.as_deref().map(SlackTs::parse).transpose()?,
                },
                latest: SlackTs::parse(&latest)?,
                label,
                permalink,
            }),
            SourceRefDto::Other => SourceRef::Other,
        })
    }
}

#[derive(Serialize, Deserialize)]
struct ItemDto {
    id: String,
    source: SourceDto,
    received_at: u64,
    notice: NoticeDto,
    destructive: Option<String>,
    body: BodyDto,
    source_ref: SourceRefDto,
    skipped: bool,
}

impl From<&Item> for ItemDto {
    fn from(i: &Item) -> ItemDto {
        ItemDto {
            id: i.id.as_str().to_string(),
            source: i.source.into(),
            received_at: i.received_at.millis(),
            notice: (&i.notice).into(),
            destructive: i.destructive.as_ref().map(|d| d.as_str().to_string()),
            body: (&i.body).into(),
            source_ref: (&i.source_ref).into(),
            skipped: i.skipped,
        }
    }
}

impl TryFrom<ItemDto> for Item {
    type Error = DecodeError;
    fn try_from(i: ItemDto) -> Result<Item, DecodeError> {
        Ok(Item {
            id: id(&i.id)?,
            source: i.source.into(),
            received_at: ts(i.received_at),
            notice: i.notice.into(),
            destructive: i
                .destructive
                .as_deref()
                .map(DestructiveChange::parse)
                .transpose()?,
            body: i.body.into(),
            source_ref: i.source_ref.try_into()?,
            skipped: i.skipped,
        })
    }
}

// ---------------------------------------------------------------------
// 提案・出どころ
// ---------------------------------------------------------------------

#[derive(Serialize, Deserialize)]
struct ProposalDto {
    kind: KindDto,
    content: ContentDto,
    model: String,
    revision: u32,
    correction: Option<String>,
    rationale: String,
    linear_todo: Option<(String, String)>,
}

impl From<&Proposal> for ProposalDto {
    fn from(p: &Proposal) -> ProposalDto {
        ProposalDto {
            kind: p.kind.into(),
            content: (&p.content).into(),
            model: p.model.as_str().to_string(),
            revision: p.revision,
            correction: match &p.correction {
                Correction::NoCorrection => None,
                Correction::CorrectionText(t) => Some(t.as_str().to_string()),
            },
            rationale: p.note.rationale.for_display().to_string(),
            linear_todo: match &p.note.linear_todo {
                LinearTodo::NoLinearTodo => None,
                LinearTodo::LinearSteps { comment, state } => Some((
                    comment.for_display().to_string(),
                    state.for_display().to_string(),
                )),
            },
        }
    }
}

impl TryFrom<ProposalDto> for Proposal {
    type Error = DecodeError;
    fn try_from(p: ProposalDto) -> Result<Proposal, DecodeError> {
        Ok(Proposal {
            kind: p.kind.into(),
            content: p.content.try_into()?,
            model: ModelId::parse(&p.model)?,
            revision: p.revision,
            correction: match p.correction {
                None => Correction::NoCorrection,
                Some(t) => Correction::CorrectionText(CorrectionText::parse(&t)?),
            },
            note: ProposalNote {
                rationale: UntrustedText::new(p.rationale),
                linear_todo: match p.linear_todo {
                    None => LinearTodo::NoLinearTodo,
                    Some((comment, state)) => LinearTodo::LinearSteps {
                        comment: UntrustedText::new(comment),
                        state: UntrustedText::new(state),
                    },
                },
            },
        })
    }
}

#[derive(Serialize, Deserialize, Clone, Copy)]
enum FailureDto {
    CallFailed,
    MalformedAnswer,
    ActionNotInTable,
    ContentInvalid,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "t")]
enum ProposalStateDto {
    Proposed { proposal: ProposalDto },
    Failed { failure: FailureDto },
}

fn basis_dto(b: &Basis) -> Option<ProposalDto> {
    match b {
        Basis::ByHand => None,
        Basis::ByProposal(p) => Some(p.as_ref().into()),
    }
}

fn basis_of(b: Option<ProposalDto>) -> Result<Basis, DecodeError> {
    Ok(match b {
        None => Basis::ByHand,
        Some(p) => Basis::ByProposal(Box::new(p.try_into()?)),
    })
}

// ---------------------------------------------------------------------
// 状態
// ---------------------------------------------------------------------

#[derive(Serialize, Deserialize)]
struct PreviewDto {
    item: ItemDto,
    kind: KindDto,
    content: ContentDto,
    basis: Option<ProposalDto>,
}

#[derive(Serialize, Deserialize)]
struct PendingDto {
    entry: usize,
    item: ItemDto,
    operation: OperationDto,
    index: usize,
    ends_at: u64,
}

#[derive(Serialize, Deserialize)]
struct FinalizedDto {
    entry: usize,
    item: ItemDto,
    operation: OperationDto,
}

#[derive(Serialize, Deserialize, Clone, Copy)]
enum EntryStateDto {
    Pending,
    Finalized,
    Undone,
}

#[derive(Serialize, Deserialize, Clone, Copy)]
enum ReflectionDto {
    NotReflected,
    Reflected,
    SendFailed,
    NotAnswerable,
    Unconfirmed,
}

#[derive(Serialize, Deserialize)]
struct EntryDto {
    id: usize,
    item: String,
    source: SourceDto,
    source_ref: SourceRefDto,
    operation: OperationDto,
    state: EntryStateDto,
    /// 確認ダイアログで見せた中身（確認が要らなかったら None）
    confirmed: Option<ContentDto>,
    basis: Option<ProposalDto>,
    reflection: ReflectionDto,
    at: u64,
    ends_at: u64,
}

#[derive(Serialize, Deserialize)]
struct SettingsDto {
    confirm_agent: bool,
    confirm_housekeeping: bool,
    grace_secs: u64,
    model: String,
}

#[derive(Serialize, Deserialize)]
struct DbDto {
    version: u32,
    queue: Vec<ItemDto>,
    awaiting: Option<PreviewDto>,
    pending: Option<PendingDto>,
    finalized: Vec<FinalizedDto>,
    snoozed: Vec<(ItemDto, u64)>,
    dismissed: Vec<String>,
    resolved_waits: Vec<String>,
    proposals: Vec<(String, ProposalStateDto)>,
    linear_cursor: Option<u64>,
    /// Slack の会話のカーソル（チャンネル、スレッドの親の ts、どの ts まで）
    #[serde(default)]
    slack_covered: Vec<(String, Option<String>, String)>,
    log: Vec<EntryDto>,
    /// 再認証が必要なソース（いつから、無効と言われたトークン・キーのコード）
    needs_reauth: Vec<(SourceDto, u64, String)>,
    /// 再認証が必要なソースのうち、権限が足りないもの（足りない権限の名前）
    #[serde(default)]
    missing_scopes: Vec<(SourceDto, String)>,
    /// Slack のトークンの持ち主（ワークスペースの ID、ユーザーの ID、ワークスペースの名前、ユーザーの名前）
    #[serde(default)]
    slack_account: Option<(String, String, String, String)>,
    settings: SettingsDto,
}

impl From<&DecisionQueue> for DbDto {
    fn from(db: &DecisionQueue) -> DbDto {
        DbDto {
            version: VERSION,
            queue: db.queue.iter().map(ItemDto::from).collect(),
            awaiting: match &db.awaiting {
                Awaiting::NoDialog => None,
                Awaiting::Showing(p) => Some(PreviewDto {
                    item: (&p.item).into(),
                    kind: p.kind.into(),
                    content: (&p.content).into(),
                    basis: basis_dto(&p.basis),
                }),
            },
            pending: match &db.pending {
                PendingSlot::NothingPending => None,
                PendingSlot::GraceRunning(p) => Some(PendingDto {
                    entry: p.entry_id.value(),
                    item: (&p.item).into(),
                    operation: (&p.operation).into(),
                    index: p.index,
                    ends_at: p.ends_at.millis(),
                }),
            },
            finalized: db
                .finalized
                .iter()
                .map(|f| FinalizedDto {
                    entry: f.entry_id.value(),
                    item: (&f.item).into(),
                    operation: (&f.operation).into(),
                })
                .collect(),
            snoozed: db
                .snoozed
                .iter()
                .map(|s| ((&s.item).into(), s.until.millis()))
                .collect(),
            dismissed: db
                .dismissed
                .iter()
                .map(|i| i.as_str().to_string())
                .collect(),
            resolved_waits: db
                .resolved_waits
                .iter()
                .map(|i| i.as_str().to_string())
                .collect(),
            proposals: db
                .proposals
                .iter()
                .filter_map(|(id, state)| {
                    let dto = match state {
                        ProposalState::NoProposal => return None,
                        ProposalState::Proposed(p) => ProposalStateDto::Proposed {
                            proposal: p.as_ref().into(),
                        },
                        ProposalState::ProposalFailed(f) => ProposalStateDto::Failed {
                            failure: match f {
                                ProposalFailure::CallFailed => FailureDto::CallFailed,
                                ProposalFailure::MalformedAnswer => FailureDto::MalformedAnswer,
                                ProposalFailure::ActionNotInTable => FailureDto::ActionNotInTable,
                                ProposalFailure::ContentInvalid => FailureDto::ContentInvalid,
                            },
                        },
                    };
                    Some((id.as_str().to_string(), dto))
                })
                .collect(),
            linear_cursor: db.linear_cursor.map(|c| c.updated_at().millis()),
            slack_covered: db
                .slack_covered
                .iter()
                .map(|(c, ts)| {
                    (
                        c.channel.clone(),
                        c.thread_ts.as_ref().map(|t| t.as_str().to_string()),
                        ts.as_str().to_string(),
                    )
                })
                .collect(),
            log: db.log.iter().map(entry_dto).collect(),
            needs_reauth: Source::ALL
                .into_iter()
                .filter_map(|s| match db.sources.get(s) {
                    Connection::Connected => None,
                    Connection::NeedsReauth(o) => Some((
                        s.into(),
                        o.since.millis(),
                        match &o.problem {
                            AuthProblem::TokenRejected(code) => code.clone(),
                            AuthProblem::ScopeMissing(_) => "missing_scope".to_string(),
                        },
                    )),
                })
                .collect(),
            missing_scopes: Source::ALL
                .into_iter()
                .filter_map(|s| match db.sources.get(s) {
                    Connection::NeedsReauth(Outage {
                        problem: AuthProblem::ScopeMissing(scope),
                        ..
                    }) => Some((s.into(), scope.clone())),
                    Connection::Connected | Connection::NeedsReauth(_) => None,
                })
                .collect(),
            slack_account: db.slack_account.as_ref().map(|a| {
                (
                    a.team_id.clone(),
                    a.user_id.clone(),
                    a.team_name.clone(),
                    a.user_name.clone(),
                )
            }),
            settings: SettingsDto {
                confirm_agent: db.settings.confirm_agent,
                confirm_housekeeping: db.settings.confirm_housekeeping,
                grace_secs: db.settings.grace.seconds(),
                model: db.settings.model.as_str().to_string(),
            },
        }
    }
}

fn entry_dto(e: &AuditEntry) -> EntryDto {
    EntryDto {
        id: e.id.value(),
        item: e.item_id.as_str().to_string(),
        source: e.source.into(),
        source_ref: (&e.source_ref).into(),
        operation: (&e.operation).into(),
        state: match e.state {
            EntryState::Pending => EntryStateDto::Pending,
            EntryState::Finalized => EntryStateDto::Finalized,
            EntryState::Undone => EntryStateDto::Undone,
        },
        confirmed: match &e.confirmation {
            Confirmation::ConfirmedInDialog(c) => Some(c.into()),
            Confirmation::NoDialogNeeded => None,
        },
        basis: basis_dto(&e.basis),
        reflection: match e.reflection {
            Reflection::NotReflected => ReflectionDto::NotReflected,
            Reflection::Reflected => ReflectionDto::Reflected,
            Reflection::SendFailed => ReflectionDto::SendFailed,
            Reflection::NotAnswerable => ReflectionDto::NotAnswerable,
            Reflection::Unconfirmed => ReflectionDto::Unconfirmed,
        },
        at: e.at.millis(),
        ends_at: e.ends_at.millis(),
    }
}

fn entry_of(e: EntryDto) -> Result<AuditEntry, DecodeError> {
    Ok(AuditEntry {
        id: EntryId::next_after(e.id),
        item_id: id(&e.item)?,
        source: e.source.into(),
        source_ref: e.source_ref.try_into()?,
        operation: e.operation.try_into()?,
        state: match e.state {
            EntryStateDto::Pending => EntryState::Pending,
            EntryStateDto::Finalized => EntryState::Finalized,
            EntryStateDto::Undone => EntryState::Undone,
        },
        confirmation: match e.confirmed {
            Some(c) => Confirmation::ConfirmedInDialog(c.try_into()?),
            None => Confirmation::NoDialogNeeded,
        },
        basis: basis_of(e.basis)?,
        reflection: match e.reflection {
            ReflectionDto::NotReflected => Reflection::NotReflected,
            ReflectionDto::Reflected => Reflection::Reflected,
            ReflectionDto::SendFailed => Reflection::SendFailed,
            ReflectionDto::NotAnswerable => Reflection::NotAnswerable,
            ReflectionDto::Unconfirmed => Reflection::Unconfirmed,
        },
        at: ts(e.at),
        ends_at: ts(e.ends_at),
    })
}

impl TryFrom<DbDto> for DecisionQueue {
    type Error = DecodeError;
    fn try_from(d: DbDto) -> Result<DecisionQueue, DecodeError> {
        if d.version != VERSION {
            return Err(DecodeError(format!("unknown version {}", d.version)));
        }
        let items = |v: Vec<ItemDto>| -> Result<Vec<Item>, DecodeError> {
            v.into_iter().map(Item::try_from).collect()
        };
        let scopes: BTreeMap<Source, String> = d
            .missing_scopes
            .into_iter()
            .map(|(s, scope)| (Source::from(s), scope))
            .collect();
        let sources =
            d.needs_reauth
                .into_iter()
                .fold(Sources::default(), |acc, (s, since, code)| {
                    let source = Source::from(s);
                    let problem = match scopes.get(&source) {
                        Some(scope) => AuthProblem::ScopeMissing(scope.clone()),
                        None => AuthProblem::TokenRejected(code),
                    };
                    acc.set(
                        source,
                        Connection::NeedsReauth(Outage {
                            since: ts(since),
                            problem,
                        }),
                    )
                });
        let slack_covered = d
            .slack_covered
            .into_iter()
            .map(|(channel, thread_ts, covered)| {
                Ok((
                    SlackConversation {
                        channel,
                        thread_ts: thread_ts.as_deref().map(SlackTs::parse).transpose()?,
                    },
                    SlackTs::parse(&covered)?,
                ))
            })
            .collect::<Result<BTreeMap<_, _>, DecodeError>>()?;
        let proposals = d
            .proposals
            .into_iter()
            .map(|(item, state)| {
                let state = match state {
                    ProposalStateDto::Proposed { proposal } => {
                        ProposalState::Proposed(Box::new(proposal.try_into()?))
                    }
                    ProposalStateDto::Failed { failure } => {
                        ProposalState::ProposalFailed(match failure {
                            FailureDto::CallFailed => ProposalFailure::CallFailed,
                            FailureDto::MalformedAnswer => ProposalFailure::MalformedAnswer,
                            FailureDto::ActionNotInTable => ProposalFailure::ActionNotInTable,
                            FailureDto::ContentInvalid => ProposalFailure::ContentInvalid,
                        })
                    }
                };
                Ok((id(&item)?, state))
            })
            .collect::<Result<BTreeMap<ItemId, ProposalState>, DecodeError>>()?;
        Ok(DecisionQueue {
            queue: items(d.queue)?,
            awaiting: match d.awaiting {
                None => Awaiting::NoDialog,
                Some(p) => Awaiting::Showing(Box::new(Preview {
                    item: p.item.try_into()?,
                    kind: p.kind.into(),
                    content: p.content.try_into()?,
                    basis: basis_of(p.basis)?,
                })),
            },
            pending: match d.pending {
                None => PendingSlot::NothingPending,
                Some(p) => PendingSlot::GraceRunning(Box::new(PendingAction {
                    entry_id: EntryId::next_after(p.entry),
                    item: p.item.try_into()?,
                    operation: p.operation.try_into()?,
                    index: p.index,
                    ends_at: ts(p.ends_at),
                })),
            },
            finalized: d
                .finalized
                .into_iter()
                .map(|f| {
                    Ok(FinalizedAction {
                        entry_id: EntryId::next_after(f.entry),
                        item: f.item.try_into()?,
                        operation: f.operation.try_into()?,
                    })
                })
                .collect::<Result<_, DecodeError>>()?,
            snoozed: d
                .snoozed
                .into_iter()
                .map(|(item, until)| {
                    Ok(SnoozedItem {
                        item: item.try_into()?,
                        until: ts(until),
                    })
                })
                .collect::<Result<_, DecodeError>>()?,
            dismissed: d
                .dismissed
                .iter()
                .map(|i| id(i))
                .collect::<Result<_, _>>()?,
            resolved_waits: d
                .resolved_waits
                .iter()
                .map(|i| id(i))
                .collect::<Result<BTreeSet<_>, _>>()?,
            proposals,
            linear_cursor: d.linear_cursor.map(|c| LinearCursor::at(ts(c))),
            slack_covered,
            log: d.log.into_iter().map(entry_of).collect::<Result<_, _>>()?,
            sources,
            slack_account: d
                .slack_account
                .map(|(team_id, user_id, team_name, user_name)| SlackAccount {
                    team_id,
                    user_id,
                    team_name,
                    user_name,
                }),
            settings: Settings::new(
                d.settings.confirm_agent,
                d.settings.confirm_housekeeping,
                Grace::from_seconds(d.settings.grace_secs)?,
            )
            .with_model(ModelId::parse(&d.settings.model)?),
        })
    }
}

// ---------------------------------------------------------------------
// イベント（アウトボックス）
// ---------------------------------------------------------------------

#[derive(Serialize, Deserialize)]
#[serde(tag = "t")]
enum EventDto {
    ActionFinalized {
        entry: usize,
        item: String,
        source: SourceDto,
        operation: OperationDto,
    },
    SourceReconnected {
        source: SourceDto,
    },
    ItemIngested {
        item: String,
    },
}

impl From<&QueueEvent> for EventDto {
    fn from(e: &QueueEvent) -> EventDto {
        match e {
            QueueEvent::ActionFinalized {
                entry_id,
                item_id,
                source,
                operation,
            } => EventDto::ActionFinalized {
                entry: entry_id.value(),
                item: item_id.as_str().to_string(),
                source: (*source).into(),
                operation: operation.into(),
            },
            QueueEvent::SourceReconnected(s) => EventDto::SourceReconnected {
                source: (*s).into(),
            },
            QueueEvent::ItemIngested(i) => EventDto::ItemIngested {
                item: i.as_str().to_string(),
            },
        }
    }
}

impl TryFrom<EventDto> for QueueEvent {
    type Error = DecodeError;
    fn try_from(e: EventDto) -> Result<QueueEvent, DecodeError> {
        Ok(match e {
            EventDto::ActionFinalized {
                entry,
                item,
                source,
                operation,
            } => QueueEvent::ActionFinalized {
                entry_id: EntryId::next_after(entry),
                item_id: id(&item)?,
                source: source.into(),
                operation: operation.try_into()?,
            },
            EventDto::SourceReconnected { source } => QueueEvent::SourceReconnected(source.into()),
            EventDto::ItemIngested { item } => QueueEvent::ItemIngested(id(&item)?),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::SampleData;

    #[test]
    fn the_sample_round_trips() {
        let sample = SampleData::bundled().unwrap();
        let db = DecisionQueue::new(sample.items, sample.sources, Settings::default());
        let back = decode_state(&encode_state(&db)).unwrap();
        assert_eq!(back, db);
    }

    #[test]
    fn an_unknown_version_is_refused() {
        let json = encode_state(&DecisionQueue::new(
            Vec::new(),
            Sources::default(),
            Settings::default(),
        ))
        .replace("\"version\":1", "\"version\":99");
        assert!(decode_state(&json).is_err());
    }
}
