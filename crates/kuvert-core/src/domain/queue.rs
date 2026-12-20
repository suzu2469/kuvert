//! 判断待ちキュー（DecisionQueue）の共通のデータと判断。
//!
//! 文書: docs/workflows/README.md、docs/glossary.md
//! 仕様: docs/workflows/queue.qnt（型と共通の判断。名前と順番はそろえてある）
//!
//! 仕様の Item は1つのレコードにまとめてあるが、ここでは種類ごとの本文（ItemBody）にした
//! （README の「Rust への対応」）。下書きはスレッド・メール・完了報告・停止、質問はエージェントの質問だけが持つ。
//! ソースの参照（SourceRef）は、仕様の HermesSession のほかに、返事に要る Hermes の prompt_id・世代・qid と、
//! Linear の通知 ID・URL を持つ（queue.qnt の注記のとおり infrastructure が使う。判断はセッションだけを見る）。
//! Slack の参照は仕様の SlackThreadRef と同じ形（会話 = チャンネルとスレッドの親の ts）。
//! 画面に出すだけのもの（メッセージの表示、会話の名前、リンク、再認証の理由、Slack の持ち主の名前）は、どの判断も読まない。

use std::collections::{BTreeMap, BTreeSet};

use super::simple_types::{
    CorrectionText, EntryId, Grace, InstructionText, ItemId, LinearCursor, ModelId, Percent,
    ReplyText, SlackTs, Timestamp, UntrustedText, ValidationError,
};

// =====================================================================
// データ（data）
// =====================================================================

/// ソース（Source）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Source {
    GitHub,
    Gmail,
    Slack,
    Linear,
    ClaudeCode,
    Hermes,
}

impl Source {
    /// サイドバーと「ソース別」の順番
    pub const ALL: [Source; 6] = [
        Source::GitHub,
        Source::Gmail,
        Source::Slack,
        Source::Linear,
        Source::ClaudeCode,
        Source::Hermes,
    ];

    pub const fn order(self) -> usize {
        match self {
            Source::GitHub => 0,
            Source::Gmail => 1,
            Source::Slack => 2,
            Source::Linear => 3,
            Source::ClaudeCode => 4,
            Source::Hermes => 5,
        }
    }
}

/// 項目の種類（ItemKind）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ItemKind {
    Permission,
    Review,
    Thread,
    Clarify,
    Mail,
    Issue,
    Ci,
    MergeReady,
    Bundle,
    TurnEnded,
    AgentStopped,
}

/// 操作の種類（ActionKind）。スヌーズは時刻を伴うので別のコマンド、「開く」はドメインの操作ではない。
/// 状態の変更（SetStatus）は、Linear に書かないので外した（A3・合意 B10）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ActionKind {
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

/// 質問（Question）= 選択肢のある質問 OR 自由に書く質問。答えも一緒に持つ
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Question {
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

impl Question {
    pub fn prompt(&self) -> &str {
        match self {
            Question::Choice { prompt, .. } | Question::Free { prompt, .. } => prompt,
        }
    }

    /// 答えた文面（選んだ選択肢、または空でない自由回答）
    pub fn answer(&self) -> Option<&str> {
        match self {
            Question::Choice {
                choices, picked, ..
            } => picked.and_then(|i| choices.get(i)).map(String::as_str),
            Question::Free { text, .. } => Some(text.as_str()).filter(|t| !t.is_empty()),
        }
    }
}

/// 未確認の下書き（UnconfirmedDraft）。まだ確認ダイアログを通っていない返信の文面。空でもよい
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnconfirmedDraft {
    pub(crate) original: String,
    pub(crate) text: String,
}

impl UnconfirmedDraft {
    pub fn new(original: impl Into<String>) -> UnconfirmedDraft {
        let original = original.into();
        UnconfirmedDraft {
            text: original.clone(),
            original,
        }
    }

    /// 取り込みが作った文面（編集した文字数を数えるため）
    pub fn original(&self) -> &str {
        &self.original
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    fn edited(self, text: String) -> UnconfirmedDraft {
        UnconfirmedDraft { text, ..self }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub from: String,
    pub at: Timestamp,
    pub text: UntrustedText,
}

/// 選べるリアクション（SLACK_REACTIONS）。✅ 済み、👀 見ます、👍 了解、🙏 ありがとう（合意 C4）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SlackReaction {
    WhiteCheckMark,
    Eyes,
    PlusOne,
    Pray,
}

impl SlackReaction {
    pub const ALL: [SlackReaction; 4] = [
        SlackReaction::WhiteCheckMark,
        SlackReaction::Eyes,
        SlackReaction::PlusOne,
        SlackReaction::Pray,
    ];

    /// Slack の絵文字の name（reactions.add の name）
    pub const fn name(self) -> &'static str {
        match self {
            SlackReaction::WhiteCheckMark => "white_check_mark",
            SlackReaction::Eyes => "eyes",
            SlackReaction::PlusOne => "+1",
            SlackReaction::Pray => "pray",
        }
    }

    /// 画面に出す絵文字
    pub const fn emoji(self) -> &'static str {
        match self {
            SlackReaction::WhiteCheckMark => "✅",
            SlackReaction::Eyes => "👀",
            SlackReaction::PlusOne => "👍",
            SlackReaction::Pray => "🙏",
        }
    }

    /// 選べる集合に入っている name だけ（SLACK_REACTIONS.contains）
    pub fn parse(name: &str) -> Option<SlackReaction> {
        SlackReaction::ALL.into_iter().find(|r| r.name() == name)
    }
}

/// 選んだリアクション（ReactionPick）= まだ選んでいない OR 選んだ絵文字の name。下書きと同じく、確定まで外に何も
/// 出ない入力。選べる集合に入っているかは、操作を選ぶ（build_content）が確かめる
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReactionPick {
    NoReactionPicked,
    ReactionPicked(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    pub passed: bool,
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BundledThread {
    pub subject: UntrustedText,
    pub at: Timestamp,
}

/// 項目の種類ごとの本文。通知の本文は UntrustedText
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ItemBody {
    Permission {
        message: UntrustedText,
        command: UntrustedText,
    },
    Review {
        body: UntrustedText,
        files: Vec<String>,
    },
    Thread {
        messages: Vec<Message>,
        draft: UnconfirmedDraft,
        reaction: ReactionPick,
    },
    Clarify {
        questions: Vec<Question>,
    },
    Mail {
        messages: Vec<Message>,
        draft: UnconfirmedDraft,
    },
    Issue {
        body: UntrustedText,
    },
    Ci {
        checks: Vec<Check>,
        more_passed: u32,
    },
    MergeReady {
        body: UntrustedText,
    },
    Bundle {
        threads: Vec<BundledThread>,
    },
    /// Hermes の完了報告。次の指示の下書きを持つ
    TurnEnded {
        report: UntrustedText,
        draft: UnconfirmedDraft,
    },
    /// Hermes の停止・エラー。次の指示の下書きを持つ
    AgentStopped {
        error: UntrustedText,
        draft: UnconfirmedDraft,
    },
}

/// 確認ダイアログに出す行（取り込みが用意した表示。判断には使わない）
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfirmDisplay {
    pub title: String,
    pub rows: Vec<(String, String)>,
}

/// 項目の見出しと属性（取り込みが用意した表示。検索はここだけを見る。判断には使わない）
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    pub reason: String,
    pub why: String,
    pub who: String,
    pub crumbs: Vec<String>,
    pub reference: String,
    pub url: Option<String>,
    pub props: Vec<(String, String)>,
    pub confirm: Option<ConfirmDisplay>,
}

/// 破壊的変更（Destructive）の中身（例: DROP TABLE 1 件）。あるかどうかを取り込みが決める
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DestructiveChange(String);

impl DestructiveChange {
    pub fn parse(raw: &str) -> Result<DestructiveChange, ValidationError> {
        if raw.trim().is_empty() {
            Err(ValidationError::Blank("DestructiveChange"))
        } else {
            Ok(DestructiveChange(raw.to_string()))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Hermes の待ちの、返事に要る参照（どの答え方をするか）
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HermesWaitRef {
    /// approval.respond
    Approval { prompt_id: String, generation: i64 },
    /// clarify.lock（質問ごとの qid）
    ClarifyBatch {
        request_id: String,
        qids: Vec<String>,
    },
    /// clarify.respond（質問1つ）
    Clarify { prompt_id: String, generation: i64 },
    /// 完了報告・停止（返事は prompt.submit の次の指示）
    Turn { turn_id: String },
}

/// Slack の会話（SlackConversation）。返信の行き先: チャンネル（DM も）と、スレッドの親の ts（なければスレッドでない）。
/// DM はスレッドでなければその DM へ返す（合意 C4）。仕様の conversation（1つの文字列）
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SlackConversation {
    pub channel: String,
    pub thread_ts: Option<SlackTs>,
}

/// Slack の会話の参照（SlackThreadRef）。latest は、この項目が見た他の人の最新のメッセージの ts（リアクションは
/// このメッセージに付ける。確かめもここから読む）。label（#チャンネル、または DM の相手の名前）と permalink（最新の
/// メッセージの「Slack で開く」）は表示だけ
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlackThreadRef {
    pub conversation: SlackConversation,
    pub latest: SlackTs,
    pub label: String,
    pub permalink: String,
}

/// ソースの参照（SourceRef）= Hermes のセッションと待ち OR Slack の会話 OR Linear の通知 OR それ以外
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceRef {
    Hermes {
        session_id: String,
        wait: HermesWaitRef,
    },
    Slack(SlackThreadRef),
    Linear {
        notification_id: String,
        url: Option<String>,
    },
    Other,
}

impl SourceRef {
    /// Hermes のセッション（仕様の HermesSession。判断が見るのはこれだけ）
    pub fn hermes_session(&self) -> Option<&str> {
        match self {
            SourceRef::Hermes { session_id, .. } => Some(session_id),
            SourceRef::Slack(_) | SourceRef::Linear { .. } | SourceRef::Other => None,
        }
    }

    /// Slack の会話の参照（仕様の SlackThread）
    pub fn slack(&self) -> Option<&SlackThreadRef> {
        match self {
            SourceRef::Slack(r) => Some(r),
            SourceRef::Hermes { .. } | SourceRef::Linear { .. } | SourceRef::Other => None,
        }
    }
}

/// 判断待ちの項目（Item）
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub(crate) id: ItemId,
    pub(crate) source: Source,
    pub(crate) received_at: Timestamp,
    pub(crate) notice: Notice,
    pub(crate) destructive: Option<DestructiveChange>,
    pub(crate) body: ItemBody,
    pub(crate) source_ref: SourceRef,
    pub(crate) skipped: bool,
}

impl Item {
    pub fn new(
        id: ItemId,
        source: Source,
        received_at: Timestamp,
        notice: Notice,
        destructive: Option<DestructiveChange>,
        body: ItemBody,
        source_ref: SourceRef,
    ) -> Item {
        Item {
            id,
            source,
            received_at,
            notice,
            destructive,
            body,
            source_ref,
            skipped: false,
        }
    }

    pub fn source_ref(&self) -> &SourceRef {
        &self.source_ref
    }

    /// 後回しにしたか（表示の並び順で、後回しにしていない項目の後ろに並ぶ）
    pub fn skipped(&self) -> bool {
        self.skipped
    }

    pub(crate) fn into_skipped(self) -> Item {
        Item {
            skipped: true,
            ..self
        }
    }

    pub fn id(&self) -> &ItemId {
        &self.id
    }
    pub fn source(&self) -> Source {
        self.source
    }
    pub fn received_at(&self) -> Timestamp {
        self.received_at
    }
    pub fn notice(&self) -> &Notice {
        &self.notice
    }
    pub fn destructive(&self) -> Option<&DestructiveChange> {
        self.destructive.as_ref()
    }
    pub fn body(&self) -> &ItemBody {
        &self.body
    }

    /// 破壊的変更を含む許可の要求か
    pub fn is_destructive(&self) -> bool {
        self.destructive.is_some()
    }

    pub fn kind(&self) -> ItemKind {
        match &self.body {
            ItemBody::Permission { .. } => ItemKind::Permission,
            ItemBody::Review { .. } => ItemKind::Review,
            ItemBody::Thread { .. } => ItemKind::Thread,
            ItemBody::Clarify { .. } => ItemKind::Clarify,
            ItemBody::Mail { .. } => ItemKind::Mail,
            ItemBody::Issue { .. } => ItemKind::Issue,
            ItemBody::Ci { .. } => ItemKind::Ci,
            ItemBody::MergeReady { .. } => ItemKind::MergeReady,
            ItemBody::Bundle { .. } => ItemKind::Bundle,
            ItemBody::TurnEnded { .. } => ItemKind::TurnEnded,
            ItemBody::AgentStopped { .. } => ItemKind::AgentStopped,
        }
    }

    pub fn draft(&self) -> Option<&UnconfirmedDraft> {
        match &self.body {
            ItemBody::Thread { draft, .. }
            | ItemBody::Mail { draft, .. }
            | ItemBody::TurnEnded { draft, .. }
            | ItemBody::AgentStopped { draft, .. } => Some(draft),
            ItemBody::Permission { .. }
            | ItemBody::Review { .. }
            | ItemBody::Clarify { .. }
            | ItemBody::Issue { .. }
            | ItemBody::Ci { .. }
            | ItemBody::MergeReady { .. }
            | ItemBody::Bundle { .. } => None,
        }
    }

    pub fn questions(&self) -> &[Question] {
        match &self.body {
            ItemBody::Clarify { questions } => questions,
            ItemBody::Permission { .. }
            | ItemBody::Review { .. }
            | ItemBody::Thread { .. }
            | ItemBody::Mail { .. }
            | ItemBody::Issue { .. }
            | ItemBody::Ci { .. }
            | ItemBody::MergeReady { .. }
            | ItemBody::Bundle { .. }
            | ItemBody::TurnEnded { .. }
            | ItemBody::AgentStopped { .. } => &[],
        }
    }

    /// 選んだリアクション（リアクションを選べるスレッドだけが持つ。ほかは「まだ選んでいない」）
    pub fn reaction(&self) -> &ReactionPick {
        const NONE: &ReactionPick = &ReactionPick::NoReactionPicked;
        match &self.body {
            ItemBody::Thread { reaction, .. } => reaction,
            ItemBody::Permission { .. }
            | ItemBody::Review { .. }
            | ItemBody::Clarify { .. }
            | ItemBody::Mail { .. }
            | ItemBody::Issue { .. }
            | ItemBody::Ci { .. }
            | ItemBody::MergeReady { .. }
            | ItemBody::Bundle { .. }
            | ItemBody::TurnEnded { .. }
            | ItemBody::AgentStopped { .. } => NONE,
        }
    }

    /// リアクションを選んだ項目（スレッドでなければそのまま）
    fn with_reaction(self, name: String) -> Item {
        let body = match self.body {
            ItemBody::Thread {
                messages, draft, ..
            } => ItemBody::Thread {
                messages,
                draft,
                reaction: ReactionPick::ReactionPicked(name),
            },
            other @ (ItemBody::Permission { .. }
            | ItemBody::Review { .. }
            | ItemBody::Clarify { .. }
            | ItemBody::Mail { .. }
            | ItemBody::Issue { .. }
            | ItemBody::Ci { .. }
            | ItemBody::MergeReady { .. }
            | ItemBody::Bundle { .. }
            | ItemBody::TurnEnded { .. }
            | ItemBody::AgentStopped { .. }) => other,
        };
        Item { body, ..self }
    }

    /// Slack の項目が新しいメッセージを見たことにする（取り込む・Slack の withLatest）。参照を新しくし、メッセージの
    /// 表示を足し、見出しの送り手とリンクを新しくする。下書き・選んだリアクション・後回し・届いた時刻はそのまま
    pub(crate) fn with_latest(self, reference: SlackThreadRef, line: Message) -> Item {
        let body = match self.body {
            ItemBody::Thread {
                mut messages,
                draft,
                reaction,
            } => {
                messages.push(line.clone());
                ItemBody::Thread {
                    messages,
                    draft,
                    reaction,
                }
            }
            other @ (ItemBody::Permission { .. }
            | ItemBody::Review { .. }
            | ItemBody::Clarify { .. }
            | ItemBody::Mail { .. }
            | ItemBody::Issue { .. }
            | ItemBody::Ci { .. }
            | ItemBody::MergeReady { .. }
            | ItemBody::Bundle { .. }
            | ItemBody::TurnEnded { .. }
            | ItemBody::AgentStopped { .. }) => other,
        };
        let notice = Notice {
            who: line.from,
            url: Some(reference.permalink.clone()).filter(|u| !u.is_empty()),
            ..self.notice
        };
        Item {
            body,
            notice,
            source_ref: SourceRef::Slack(reference),
            ..self
        }
    }

    /// 下書きを直した項目（下書きのない種類はそのまま）
    fn with_draft(self, text: String) -> Item {
        let body = match self.body {
            ItemBody::Thread {
                messages,
                draft,
                reaction,
            } => ItemBody::Thread {
                messages,
                draft: draft.edited(text),
                reaction,
            },
            ItemBody::Mail { messages, draft } => ItemBody::Mail {
                messages,
                draft: draft.edited(text),
            },
            ItemBody::TurnEnded { report, draft } => ItemBody::TurnEnded {
                report,
                draft: draft.edited(text),
            },
            ItemBody::AgentStopped { error, draft } => ItemBody::AgentStopped {
                error,
                draft: draft.edited(text),
            },
            other @ (ItemBody::Permission { .. }
            | ItemBody::Review { .. }
            | ItemBody::Clarify { .. }
            | ItemBody::Issue { .. }
            | ItemBody::Ci { .. }
            | ItemBody::MergeReady { .. }
            | ItemBody::Bundle { .. }) => other,
        };
        Item { body, ..self }
    }

    /// 質問に答えを入れた項目（質問の範囲の外・種類の違う答えはそのまま）
    fn with_answer(self, index: usize, answer: QuestionAnswer) -> Item {
        let body = match self.body {
            ItemBody::Clarify { questions } => ItemBody::Clarify {
                questions: questions
                    .into_iter()
                    .enumerate()
                    .map(|(i, q)| {
                        if i == index {
                            answer.clone().apply(q)
                        } else {
                            q
                        }
                    })
                    .collect(),
            },
            other @ (ItemBody::Permission { .. }
            | ItemBody::Review { .. }
            | ItemBody::Thread { .. }
            | ItemBody::Mail { .. }
            | ItemBody::Issue { .. }
            | ItemBody::Ci { .. }
            | ItemBody::MergeReady { .. }
            | ItemBody::Bundle { .. }
            | ItemBody::TurnEnded { .. }
            | ItemBody::AgentStopped { .. }) => other,
        };
        Item { body, ..self }
    }
}

/// 利用者が質問に入れる答え
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuestionAnswer {
    Pick(usize),
    Write(String),
}

impl QuestionAnswer {
    fn apply(self, question: Question) -> Question {
        match (question, self) {
            (
                Question::Choice {
                    prompt, choices, ..
                },
                QuestionAnswer::Pick(c),
            ) if c < choices.len() => Question::Choice {
                prompt,
                choices,
                picked: Some(c),
            },
            (Question::Free { prompt, .. }, QuestionAnswer::Write(text)) => {
                Question::Free { prompt, text }
            }
            (question @ Question::Choice { .. }, QuestionAnswer::Pick(_))
            | (question @ Question::Choice { .. }, QuestionAnswer::Write(_))
            | (question @ Question::Free { .. }, QuestionAnswer::Pick(_)) => question,
        }
    }
}

/// エージェントへの回答（質問の番号 → 回答）。答えた質問だけ
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentAnswers(pub(crate) Vec<(usize, String)>);

impl AgentAnswers {
    pub(crate) fn of(item: &Item) -> AgentAnswers {
        AgentAnswers(
            item.questions()
                .iter()
                .enumerate()
                .filter_map(|(i, q)| q.answer().map(|a| (i, a.to_string())))
                .collect(),
        )
    }

    pub(crate) fn from_pairs(pairs: Vec<(usize, String)>) -> AgentAnswers {
        AgentAnswers(pairs)
    }

    pub fn answers(&self) -> &[(usize, String)] {
        &self.0
    }

    /// 質問の番号の答え
    pub fn get(&self, index: usize) -> Option<&str> {
        self.0
            .iter()
            .find(|(i, _)| *i == index)
            .map(|(_, a)| a.as_str())
    }
}

/// 操作の中身（Content）= なし OR 返信の本文 OR エージェントへの回答 OR エージェントへの次の指示
///   OR リアクションの絵文字（選べる集合の中だけ）
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    NoContent,
    ReplyBody(ReplyText),
    AgentAnswers(AgentAnswers),
    Instruction(InstructionText),
    Reaction(SlackReaction),
}

/// スヌーズの選択肢（SnoozeOption）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SnoozeOption {
    InOneHour,
    Tonight,
    TomorrowMorning,
    NextWeek,
}

impl SnoozeOption {
    pub const ALL: [SnoozeOption; 4] = [
        SnoozeOption::InOneHour,
        SnoozeOption::Tonight,
        SnoozeOption::TomorrowMorning,
        SnoozeOption::NextWeek,
    ];
}

/// 猶予中・確定済みの操作（Operation）= 型付きの操作と中身 OR スヌーズ（選んだ選択肢と、いつまで）
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Operation {
    Act {
        kind: ActionKind,
        content: Content,
    },
    SnoozeUntil {
        option: SnoozeOption,
        until: Timestamp,
    },
}

/// 直しの文章（Correction）= なし（最初の提案）OR 直しの文章（空・空白だけは不可）
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Correction {
    NoCorrection,
    CorrectionText(CorrectionText),
}

/// Linear でやること（LinearTodo）= なし OR コメントの下書きと状態の案（合意 B6）。写して Linear で開くだけで、
/// kuvert は Linear に書かない（A3）。どちらかが空でもよい
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinearTodo {
    NoLinearTodo,
    LinearSteps {
        comment: UntrustedText,
        state: UntrustedText,
    },
}

/// 提案の説明（ProposalNote）。AI の理由と Linear でやること。どちらも AI の出力で、表示するだけの信頼できない文。
/// どの判断の関数も読まない
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProposalNote {
    pub rationale: UntrustedText,
    pub linear_todo: LinearTodo,
}

/// AI の提案（Proposal）。型付きの操作と中身、どのモデルで作ったか、何回目の作り直しか、どの直しで作ったか、
/// 画面に出す説明。作れるのは「型付きの提案にする」（propose_action::parse_proposal）だけ
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proposal {
    pub(crate) kind: ActionKind,
    pub(crate) content: Content,
    pub(crate) model: ModelId,
    pub(crate) revision: u32,
    pub(crate) correction: Correction,
    pub(crate) note: ProposalNote,
}

impl Proposal {
    pub(crate) fn new(
        kind: ActionKind,
        content: Content,
        model: ModelId,
        revision: u32,
        correction: Correction,
        note: ProposalNote,
    ) -> Proposal {
        Proposal {
            kind,
            content,
            model,
            revision,
            correction,
            note,
        }
    }

    pub fn kind(&self) -> ActionKind {
        self.kind
    }
    pub fn content(&self) -> &Content {
        &self.content
    }
    pub fn model(&self) -> &ModelId {
        &self.model
    }
    pub fn revision(&self) -> u32 {
        self.revision
    }
    pub fn correction(&self) -> &Correction {
        &self.correction
    }
    pub fn note(&self) -> &ProposalNote {
        &self.note
    }
}

/// 提案を作れなかった理由（ProposalFailure）= 呼び出しに失敗した OR 応答の形が崩れていた OR 表にない操作だった
///   OR 中身が操作に合わない
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProposalFailure {
    CallFailed,
    MalformedAnswer,
    ActionNotInTable,
    ContentInvalid,
}

/// 項目の提案の状態（ProposalState）= まだない OR 提案がある OR 作れなかった（手で処理する）
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProposalState {
    NoProposal,
    Proposed(Box<Proposal>),
    ProposalFailed(ProposalFailure),
}

/// 操作の出どころ（Basis）= 手で選んだ OR AI の提案をそのまま承認した（その提案つき）
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Basis {
    ByHand,
    ByProposal(Box<Proposal>),
}

/// 設定で確認を外せる区分（ConfirmCategory）= エージェントへの回答 OR 片付け
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmCategory {
    Agent,
    Housekeeping,
}

impl ConfirmCategory {
    pub const ALL: [ConfirmCategory; 2] = [ConfirmCategory::Agent, ConfirmCategory::Housekeeping];
}

/// 確認の決まり（ConfirmPolicy）= いつも確認する OR 設定に従う
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmPolicy {
    AlwaysConfirm,
    BySetting(ConfirmCategory),
}

/// 設定（Settings）。送る前の確認（区分ごと）、取り消しの猶予、提案を作るモデル
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub(crate) confirm_agent: bool,
    pub(crate) confirm_housekeeping: bool,
    pub(crate) grace: Grace,
    pub(crate) model: ModelId,
}

impl Default for Settings {
    /// モックの初期設定: エージェントへの回答・片付けは確認しない、猶予は 10 秒、モデルは既定
    fn default() -> Settings {
        Settings::new(false, false, Grace::TenSeconds)
    }
}

impl Settings {
    pub fn new(confirm_agent: bool, confirm_housekeeping: bool, grace: Grace) -> Settings {
        Settings {
            confirm_agent,
            confirm_housekeeping,
            grace,
            model: ModelId::default(),
        }
    }

    pub fn model(&self) -> &ModelId {
        &self.model
    }

    pub fn with_model(self, model: ModelId) -> Settings {
        Settings { model, ..self }
    }

    pub const fn confirms(&self, category: ConfirmCategory) -> bool {
        match category {
            ConfirmCategory::Agent => self.confirm_agent,
            ConfirmCategory::Housekeeping => self.confirm_housekeeping,
        }
    }

    pub const fn grace(&self) -> Grace {
        self.grace
    }

    pub fn with_confirm(self, category: ConfirmCategory, on: bool) -> Settings {
        match category {
            ConfirmCategory::Agent => Settings {
                confirm_agent: on,
                ..self
            },
            ConfirmCategory::Housekeeping => Settings {
                confirm_housekeeping: on,
                ..self
            },
        }
    }

    pub fn with_grace(self, grace: Grace) -> Settings {
        Settings { grace, ..self }
    }
}

/// プレビュー（Preview）。確認ダイアログで見せるもの。見せた中身がそのまま確定する。
/// 作れるのは「操作を選ぶ」の「確認が要るかを決める」だけ（提案を承認する、も同じ判断を通る）
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    pub(crate) item: Item,
    pub(crate) kind: ActionKind,
    pub(crate) content: Content,
    pub(crate) basis: Basis,
}

impl Preview {
    pub(crate) fn new(item: Item, kind: ActionKind, content: Content, basis: Basis) -> Preview {
        Preview {
            item,
            kind,
            content,
            basis,
        }
    }

    pub fn basis(&self) -> &Basis {
        &self.basis
    }

    pub fn item(&self) -> &Item {
        &self.item
    }
    pub fn kind(&self) -> ActionKind {
        self.kind
    }
    pub fn content(&self) -> &Content {
        &self.content
    }

    /// 確認する（Preview → ConfirmedAction）。見せた中身のまま、出どころもプレビューのまま。項目はキューにある今の項目
    pub(crate) fn confirm(self, current: Item) -> ConfirmedAction {
        ConfirmedAction {
            item: current,
            kind: self.kind,
            content: self.content,
            basis: self.basis,
        }
    }
}

/// 確認済みの操作（ConfirmedAction）。Preview::confirm からしか作れない
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfirmedAction {
    item: Item,
    kind: ActionKind,
    content: Content,
    basis: Basis,
}

impl ConfirmedAction {
    /// 猶予を始めるための、項目・操作・確認を通ったこと（見せた中身つき）・出どころ
    pub(crate) fn into_grace(self) -> (Item, Operation, Confirmation, Basis) {
        let confirmation = Confirmation::ConfirmedInDialog(self.content.clone());
        (
            self.item,
            Operation::Act {
                kind: self.kind,
                content: self.content,
            },
            confirmation,
            self.basis,
        )
    }
}

/// 送る前の確認（Awaiting）= 開いていない OR プレビューを見せている
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Awaiting {
    NoDialog,
    Showing(Box<Preview>),
}

/// 猶予中の操作（PendingAction）。index はキューで項目があった位置（取り消したら戻す）。
/// 作れるのは「猶予を始める」だけ
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingAction {
    pub(crate) entry_id: EntryId,
    pub(crate) item: Item,
    pub(crate) operation: Operation,
    pub(crate) index: usize,
    pub(crate) ends_at: Timestamp,
}

impl PendingAction {
    pub fn entry_id(&self) -> EntryId {
        self.entry_id
    }
    pub fn item(&self) -> &Item {
        &self.item
    }
    pub fn operation(&self) -> &Operation {
        &self.operation
    }
    pub fn index(&self) -> usize {
        self.index
    }
    pub fn ends_at(&self) -> Timestamp {
        self.ends_at
    }

    /// 確定する（PendingAction → FinalizedAction）
    pub(crate) fn finalize(self) -> FinalizedAction {
        FinalizedAction {
            entry_id: self.entry_id,
            item: self.item,
            operation: self.operation,
        }
    }

    /// 取り消す（PendingAction → UndoneAction）
    pub(crate) fn undo(self) -> UndoneAction {
        UndoneAction {
            entry_id: self.entry_id,
            item: self.item,
            index: self.index,
        }
    }
}

/// 猶予中の枠 = なし OR 猶予中の操作（高々1つ）
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingSlot {
    NothingPending,
    GraceRunning(Box<PendingAction>),
}

/// 確定した操作（FinalizedAction）。もう取り消せない
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FinalizedAction {
    pub(crate) entry_id: EntryId,
    pub(crate) item: Item,
    pub(crate) operation: Operation,
}

impl FinalizedAction {
    pub fn entry_id(&self) -> EntryId {
        self.entry_id
    }
    pub fn item(&self) -> &Item {
        &self.item
    }
    pub fn operation(&self) -> &Operation {
        &self.operation
    }
}

/// 取り消した操作（UndoneAction）。項目はキューの元の位置に戻る
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndoneAction {
    entry_id: EntryId,
    item: Item,
    index: usize,
}

impl UndoneAction {
    pub fn entry_id(&self) -> EntryId {
        self.entry_id
    }
    pub fn item(&self) -> &Item {
        &self.item
    }
    pub fn index(&self) -> usize {
        self.index
    }
}

/// スヌーズ中の項目（SnoozedItem）
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnoozedItem {
    pub(crate) item: Item,
    pub(crate) until: Timestamp,
}

impl SnoozedItem {
    pub fn item(&self) -> &Item {
        &self.item
    }
    pub fn until(&self) -> Timestamp {
        self.until
    }
}

/// 監査ログの記録の状態 = 猶予中 OR 確定 OR 取り消し
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryState {
    Pending,
    Finalized,
    Undone,
}

/// 確認を通ったか = 確認ダイアログで見せた中身つき OR 確認が要らなかった
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Confirmation {
    ConfirmedInDialog(Content),
    NoDialogNeeded,
}

/// 外部への反映（Reflection）= まだ（反映しない操作もこのまま）OR 届いた OR 送れなかった（再送できる）
///   OR 答えられなかった（Hermes 側・Slack 側で解消済み、行き先がない）
///   OR 届いたか分からない（Slack に送り始めた。送り直す前に Slack を読んで確かめる）。「届いた」は、各サービスに
///   反映する（apply_to_source）が、送信が受け付けられた後にだけ書く
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reflection {
    NotReflected,
    Reflected,
    SendFailed,
    NotAnswerable,
    Unconfirmed,
}

/// 監査ログの記録（AuditEntry）
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditEntry {
    pub(crate) id: EntryId,
    pub(crate) item_id: ItemId,
    pub(crate) source: Source,
    pub(crate) source_ref: SourceRef,
    pub(crate) operation: Operation,
    pub(crate) state: EntryState,
    pub(crate) confirmation: Confirmation,
    pub(crate) basis: Basis,
    pub(crate) reflection: Reflection,
    pub(crate) at: Timestamp,
    pub(crate) ends_at: Timestamp,
}

impl AuditEntry {
    pub fn id(&self) -> EntryId {
        self.id
    }
    pub fn item_id(&self) -> &ItemId {
        &self.item_id
    }
    pub fn source(&self) -> Source {
        self.source
    }
    pub fn operation(&self) -> &Operation {
        &self.operation
    }
    pub fn state(&self) -> EntryState {
        self.state
    }
    pub fn confirmation(&self) -> &Confirmation {
        &self.confirmation
    }
    pub fn reflection(&self) -> Reflection {
        self.reflection
    }
    pub fn source_ref(&self) -> &SourceRef {
        &self.source_ref
    }
    pub fn basis(&self) -> &Basis {
        &self.basis
    }
    /// 猶予を始めた時刻
    pub fn at(&self) -> Timestamp {
        self.at
    }
    pub fn ends_at(&self) -> Timestamp {
        self.ends_at
    }
}

/// 再認証が必要な理由（AuthProblem）= トークン・キーが無効（そのコード）OR 権限が足りない（足りない権限の名前）。
/// 画面に出すだけ（合意 C8）
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuthProblem {
    TokenRejected(String),
    ScopeMissing(String),
}

/// 再認証が必要になった時刻と理由（表示だけに使う）
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outage {
    pub since: Timestamp,
    pub problem: AuthProblem,
}

/// ソースの接続（Connection）= 接続済み OR 再認証が必要（いつから、理由）
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Connection {
    Connected,
    NeedsReauth(Outage),
}

/// Slack のトークンの持ち主（SlackAccount）。ワークスペースとユーザーの ID（auth.test）。名前は表示だけで、
/// 同じ持ち主かは ID だけで比べる
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlackAccount {
    pub team_id: String,
    pub user_id: String,
    pub team_name: String,
    pub user_name: String,
}

impl SlackAccount {
    /// 同じワークスペース・同じユーザーか（仕様の `account == owner`）
    pub fn same_owner(&self, other: &SlackAccount) -> bool {
        self.team_id == other.team_id && self.user_id == other.user_id
    }
}

/// ソースごとの接続
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sources {
    pub(crate) github: Connection,
    pub(crate) gmail: Connection,
    pub(crate) slack: Connection,
    pub(crate) linear: Connection,
    pub(crate) claude_code: Connection,
    pub(crate) hermes: Connection,
}

impl Default for Sources {
    fn default() -> Sources {
        Sources {
            github: Connection::Connected,
            gmail: Connection::Connected,
            slack: Connection::Connected,
            linear: Connection::Connected,
            claude_code: Connection::Connected,
            hermes: Connection::Connected,
        }
    }
}

impl Sources {
    pub fn get(&self, source: Source) -> &Connection {
        match source {
            Source::GitHub => &self.github,
            Source::Gmail => &self.gmail,
            Source::Slack => &self.slack,
            Source::Linear => &self.linear,
            Source::ClaudeCode => &self.claude_code,
            Source::Hermes => &self.hermes,
        }
    }

    pub fn set(self, source: Source, connection: Connection) -> Sources {
        match source {
            Source::GitHub => Sources {
                github: connection,
                ..self
            },
            Source::Gmail => Sources {
                gmail: connection,
                ..self
            },
            Source::Slack => Sources {
                slack: connection,
                ..self
            },
            Source::Linear => Sources {
                linear: connection,
                ..self
            },
            Source::ClaudeCode => Sources {
                claude_code: connection,
                ..self
            },
            Source::Hermes => Sources {
                hermes: connection,
                ..self
            },
        }
    }
}

/// 他のワークフローに知らせるイベント
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QueueEvent {
    /// 操作が確定した → 各サービスに反映する（apply_to_source。今回は Hermes への返事だけ）
    ActionFinalized {
        entry_id: EntryId,
        item_id: ItemId,
        source: Source,
        operation: Operation,
    },
    /// ソースに再接続した → 取り込み（Linear なら、すぐに読みに行く）
    SourceReconnected(Source),
    /// 項目を取り込んだ → 提案を作る
    ItemIngested(ItemId),
}

/// 保存される状態（Db）。1つのトランザクションで、まとめて書き込む
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecisionQueue {
    pub(crate) queue: Vec<Item>,
    pub(crate) awaiting: Awaiting,
    pub(crate) pending: PendingSlot,
    pub(crate) finalized: Vec<FinalizedAction>,
    pub(crate) snoozed: Vec<SnoozedItem>,
    /// 解消済み: Hermes 側で解消された待ちで、キュー・スヌーズ中から外した項目
    pub(crate) dismissed: Vec<ItemId>,
    /// Hermes 側で解消された待ち（この項目には返事を送らない）
    pub(crate) resolved_waits: BTreeSet<ItemId>,
    /// 項目ごとの AI の提案（ないキーは「まだない」）
    pub(crate) proposals: BTreeMap<ItemId, ProposalState>,
    /// Linear の読み取りのカーソル（なし = まだ読んでいない）
    pub(crate) linear_cursor: Option<LinearCursor>,
    /// Slack の会話ごとに、どの ts までの他の人のメッセージを項目にしたか（会話のカーソル。kuvert の中だけにある）
    pub(crate) slack_covered: BTreeMap<SlackConversation, SlackTs>,
    pub(crate) log: Vec<AuditEntry>,
    pub(crate) sources: Sources,
    /// Slack のトークンの持ち主（なし = まだトークンを貼っていない。再接続は同じ持ち主のときだけ通す）
    pub(crate) slack_account: Option<SlackAccount>,
    pub(crate) settings: Settings,
}

impl DecisionQueue {
    /// 取り込みが集めた項目から始める（確認待ち・猶予中・記録・提案はなし）
    pub fn new(queue: Vec<Item>, sources: Sources, settings: Settings) -> DecisionQueue {
        DecisionQueue {
            queue,
            awaiting: Awaiting::NoDialog,
            pending: PendingSlot::NothingPending,
            finalized: Vec::new(),
            snoozed: Vec::new(),
            dismissed: Vec::new(),
            resolved_waits: BTreeSet::new(),
            proposals: BTreeMap::new(),
            linear_cursor: None,
            slack_covered: BTreeMap::new(),
            log: Vec::new(),
            sources,
            slack_account: None,
            settings,
        }
    }

    pub fn queue(&self) -> &[Item] {
        &self.queue
    }
    pub fn awaiting(&self) -> &Awaiting {
        &self.awaiting
    }
    pub fn pending(&self) -> &PendingSlot {
        &self.pending
    }
    pub fn finalized(&self) -> &[FinalizedAction] {
        &self.finalized
    }
    pub fn snoozed(&self) -> &[SnoozedItem] {
        &self.snoozed
    }
    pub fn dismissed(&self) -> &[ItemId] {
        &self.dismissed
    }
    pub fn resolved_waits(&self) -> &BTreeSet<ItemId> {
        &self.resolved_waits
    }
    pub fn proposals(&self) -> &BTreeMap<ItemId, ProposalState> {
        &self.proposals
    }
    pub fn linear_cursor(&self) -> Option<LinearCursor> {
        self.linear_cursor
    }
    pub fn slack_covered(&self) -> &BTreeMap<SlackConversation, SlackTs> {
        &self.slack_covered
    }
    pub fn slack_account(&self) -> Option<&SlackAccount> {
        self.slack_account.as_ref()
    }
    pub fn log(&self) -> &[AuditEntry] {
        &self.log
    }
    pub fn sources(&self) -> &Sources {
        &self.sources
    }
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn find_in_queue(&self, id: &ItemId) -> Option<&Item> {
        self.queue.iter().find(|item| item.id() == id)
    }

    /// 項目がどこにあっても見つける（キュー・猶予中・確定済み・スヌーズ中。解消済みは ID だけを持つ）
    pub fn find_anywhere(&self, id: &ItemId) -> Option<&Item> {
        let pending = match &self.pending {
            PendingSlot::NothingPending => None,
            PendingSlot::GraceRunning(p) => Some(p.item()),
        };
        self.find_in_queue(id)
            .or(pending.filter(|item| item.id() == id))
            .or(self
                .finalized
                .iter()
                .map(FinalizedAction::item)
                .find(|item| item.id() == id))
            .or(self
                .snoozed
                .iter()
                .map(SnoozedItem::item)
                .find(|item| item.id() == id))
    }

    /// 監査ログの記録
    pub fn entry(&self, id: EntryId) -> Option<&AuditEntry> {
        self.log.iter().find(|entry| entry.id == id)
    }

    // ---------------------------------------------------------------------
    // 世界の変化（ワークフローではない。ルール11。確定まで外に何も出ない入力の保持と設定）
    // ---------------------------------------------------------------------

    /// 利用者が下書きを直す（キューにあり、下書きのある項目だけ）
    pub fn edit_draft(self, id: &ItemId, text: String) -> DecisionQueue {
        self.update_queued(id, |item| item.with_draft(text))
    }

    /// 利用者が質問に答えを入れる（キューにある項目の、ある質問だけ）
    pub fn answer_question(
        self,
        id: &ItemId,
        index: usize,
        answer: QuestionAnswer,
    ) -> DecisionQueue {
        self.update_queued(id, |item| item.with_answer(index, answer))
    }

    /// 利用者が設定を変える（モデルを変えても、作ってある提案は作り直さない）
    pub fn change_settings(self, settings: Settings) -> DecisionQueue {
        DecisionQueue { settings, ..self }
    }

    /// 利用者がリアクションの絵文字を選ぶ（キューにあり、リアクションを選べる項目だけ。仕様の pickReaction）
    pub fn pick_reaction(self, id: &ItemId, name: String) -> DecisionQueue {
        match self.find_in_queue(id) {
            Some(item) if actions_for(item.kind()).contains(&ActionKind::React) => {
                self.update_queued(id, |item| item.with_reaction(name))
            }
            Some(_) | None => self,
        }
    }

    /// Slack にトークンを貼った（設定。ワークフローではない）: まだ持ち主を知らなければ覚える。知っていれば変えない
    /// （別の持ち主に変えるのは、トークンを消してから。再接続は reconnect_source が同じ持ち主だけを通す）
    pub fn remember_slack_account(self, account: SlackAccount) -> DecisionQueue {
        match self.slack_account {
            Some(_) => self,
            None => DecisionQueue {
                slack_account: Some(account),
                ..self
            },
        }
    }

    /// Slack のトークンを消した（設定）: 持ち主を忘れる
    pub fn forget_slack_account(self) -> DecisionQueue {
        DecisionQueue {
            slack_account: None,
            ..self
        }
    }

    fn update_queued(self, id: &ItemId, f: impl FnOnce(Item) -> Item) -> DecisionQueue {
        match index_of(&self.queue, id) {
            None => self,
            Some(i) => {
                let mut queue = self.queue;
                let item = queue.remove(i);
                queue.insert(i, f(item));
                DecisionQueue { queue, ..self }
            }
        }
    }

    // 状態を書き換えるのは、このモジュールとワークフローのモジュールだけ
    pub(crate) fn with_awaiting(self, awaiting: Awaiting) -> DecisionQueue {
        DecisionQueue { awaiting, ..self }
    }

    pub(crate) fn with_sources(self, sources: Sources) -> DecisionQueue {
        DecisionQueue { sources, ..self }
    }

    pub(crate) fn with_queue(self, queue: Vec<Item>) -> DecisionQueue {
        DecisionQueue { queue, ..self }
    }

    pub(crate) fn with_proposal(self, id: ItemId, state: ProposalState) -> DecisionQueue {
        let mut proposals = self.proposals;
        proposals.insert(id, state);
        DecisionQueue { proposals, ..self }
    }

    pub(crate) fn with_linear_cursor(self, cursor: Option<LinearCursor>) -> DecisionQueue {
        DecisionQueue {
            linear_cursor: cursor,
            ..self
        }
    }

    /// 会話のカーソルを置く（取り込む・Slack。初期設定とテストにも使う）
    pub fn with_slack_covered(self, conversation: SlackConversation, ts: SlackTs) -> DecisionQueue {
        let mut slack_covered = self.slack_covered;
        slack_covered.insert(conversation, ts);
        DecisionQueue {
            slack_covered,
            ..self
        }
    }

    pub(crate) fn with_slack_account(self, slack_account: Option<SlackAccount>) -> DecisionQueue {
        DecisionQueue {
            slack_account,
            ..self
        }
    }

    pub(crate) fn with_proposals(
        self,
        proposals: BTreeMap<ItemId, ProposalState>,
    ) -> DecisionQueue {
        DecisionQueue { proposals, ..self }
    }

    pub(crate) fn with_snoozed(self, snoozed: Vec<SnoozedItem>) -> DecisionQueue {
        DecisionQueue { snoozed, ..self }
    }

    pub(crate) fn with_reflection(self, id: EntryId, reflection: Reflection) -> DecisionQueue {
        let log = self
            .log
            .into_iter()
            .map(|entry| {
                if entry.id == id {
                    AuditEntry {
                        reflection,
                        ..entry
                    }
                } else {
                    entry
                }
            })
            .collect();
        DecisionQueue { log, ..self }
    }

    /// 「解消された待ち」に入れる（この項目には返事を送らない）
    pub(crate) fn with_resolved_wait(self, id: ItemId) -> DecisionQueue {
        let mut resolved_waits = self.resolved_waits;
        resolved_waits.insert(id);
        DecisionQueue {
            resolved_waits,
            ..self
        }
    }

    /// 待ちを解消にする（ResolveWait）。キューかスヌーズ中にあれば外して解消済みに置き、その項目の確認ダイアログは閉じる。
    /// 猶予中・確定済みなら場所は変えない。どこにあっても「解消された待ち」に入れる（ingest-hermes.qnt の resolveWait）
    pub(crate) fn resolve_wait(self, id: &ItemId) -> DecisionQueue {
        let leaves =
            index_of(&self.queue, id).is_some() || self.snoozed.iter().any(|s| s.item.id() == id);
        let awaiting = match self.awaiting {
            Awaiting::Showing(preview) if preview.item.id() == id => Awaiting::NoDialog,
            other @ (Awaiting::Showing(_) | Awaiting::NoDialog) => other,
        };
        let mut dismissed = self.dismissed;
        if leaves && !dismissed.contains(id) {
            dismissed.push(id.clone());
        }
        DecisionQueue {
            queue: self
                .queue
                .into_iter()
                .filter(|item| item.id() != id)
                .collect(),
            snoozed: self
                .snoozed
                .into_iter()
                .filter(|s| s.item.id() != id)
                .collect(),
            awaiting,
            dismissed,
            ..self
        }
        .with_resolved_wait(id.clone())
    }

    /// 取り消す（UndoneAction）。項目は元の位置に戻る。猶予の間に Hermes 側で解消された待ちなら、解消済みへ
    pub(crate) fn into_undone(self, undone: UndoneAction) -> DecisionQueue {
        let entry_id = undone.entry_id;
        let resolved = self.resolved_waits.contains(undone.item.id());
        let (queue, dismissed) = if resolved {
            let mut dismissed = self.dismissed;
            dismissed.push(undone.item.id().clone());
            (self.queue, dismissed)
        } else {
            (
                insert_at(self.queue, undone.index, undone.item),
                self.dismissed,
            )
        };
        DecisionQueue {
            queue,
            dismissed,
            pending: PendingSlot::NothingPending,
            log: set_entry_state(self.log, entry_id, EntryState::Undone),
            ..self
        }
    }

    /// 時刻が来たスヌーズ中の項目を、キューの最後に戻す
    pub(crate) fn into_woken(self, now: Timestamp) -> DecisionQueue {
        let (due, rest): (Vec<SnoozedItem>, Vec<SnoozedItem>) =
            self.snoozed.into_iter().partition(|s| s.until <= now);
        let mut queue = self.queue;
        queue.extend(due.into_iter().map(|s| s.item));
        DecisionQueue {
            queue,
            snoozed: rest,
            ..self
        }
    }
}

/// ワークフローが成功したときに保存するもの: 新しい状態と、出すイベント
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Saved {
    db: DecisionQueue,
    events: Vec<QueueEvent>,
}

impl Saved {
    pub(crate) fn new(db: DecisionQueue, events: Vec<QueueEvent>) -> Saved {
        Saved { db, events }
    }

    pub fn db(&self) -> &DecisionQueue {
        &self.db
    }

    pub fn events(&self) -> &[QueueEvent] {
        &self.events
    }

    pub fn into_parts(self) -> (DecisionQueue, Vec<QueueEvent>) {
        (self.db, self.events)
    }
}

// =====================================================================
// 共通の判断（どのワークフローからも使う純粋関数）。queue.qnt と同じ名前・同じ順番
// =====================================================================

/// 項目の種類で選べる操作（各ソースの取り込みが決める表。本文の中身でも AI の提案でも増えない）。主な操作が先頭
pub fn actions_for(kind: ItemKind) -> &'static [ActionKind] {
    match kind {
        ItemKind::Permission => &[
            ActionKind::Allow,
            ActionKind::Deny,
            ActionKind::AllowForSession,
        ],
        ItemKind::Review => &[ActionKind::Approve, ActionKind::MarkDone],
        ItemKind::Thread => &[
            ActionKind::SendReply,
            ActionKind::React,
            ActionKind::MarkDone,
        ],
        ItemKind::Clarify => &[ActionKind::AnswerAgent],
        ItemKind::Mail => &[ActionKind::SendReply, ActionKind::Archive],
        ItemKind::Issue => &[ActionKind::MarkDone],
        ItemKind::Ci => &[ActionKind::Rerun, ActionKind::MarkDone],
        ItemKind::MergeReady => &[ActionKind::Merge, ActionKind::MarkDone],
        ItemKind::Bundle => &[ActionKind::ArchiveAll],
        ItemKind::TurnEnded | ItemKind::AgentStopped => {
            &[ActionKind::SendInstruction, ActionKind::MarkDone]
        }
    }
}

/// スヌーズできる種類か（束ねたお知らせはまとめてアーカイブするだけ）
pub fn is_snoozable(kind: ItemKind) -> bool {
    match kind {
        ItemKind::Permission
        | ItemKind::Review
        | ItemKind::Thread
        | ItemKind::Clarify
        | ItemKind::Mail
        | ItemKind::Issue
        | ItemKind::Ci
        | ItemKind::MergeReady
        | ItemKind::TurnEnded
        | ItemKind::AgentStopped => true,
        ItemKind::Bundle => false,
    }
}

/// 確認の決まり。破壊的な許可と、相手に届く操作（返信・リアクション・承認・マージ）は、設定に関係なくいつも確認する
pub fn confirm_policy(target: &Item, kind: ActionKind) -> ConfirmPolicy {
    let destructive_or_agent = if target.is_destructive() {
        ConfirmPolicy::AlwaysConfirm
    } else {
        ConfirmPolicy::BySetting(ConfirmCategory::Agent)
    };
    match kind {
        ActionKind::Allow | ActionKind::AllowForSession => destructive_or_agent,
        ActionKind::Deny | ActionKind::AnswerAgent | ActionKind::SendInstruction => {
            ConfirmPolicy::BySetting(ConfirmCategory::Agent)
        }
        ActionKind::SendReply | ActionKind::React | ActionKind::Approve | ActionKind::Merge => {
            ConfirmPolicy::AlwaysConfirm
        }
        ActionKind::Rerun | ActionKind::MarkDone | ActionKind::Archive | ActionKind::ArchiveAll => {
            ConfirmPolicy::BySetting(ConfirmCategory::Housekeeping)
        }
    }
}

/// 確認が要るか（NeedsConfirmation）
pub fn needs_confirm(settings: &Settings, target: &Item, kind: ActionKind) -> bool {
    match confirm_policy(target, kind) {
        ConfirmPolicy::AlwaysConfirm => true,
        ConfirmPolicy::BySetting(category) => settings.confirms(category),
    }
}

/// 選択肢のある質問のうち、まだ答えていないものの数
pub fn unanswered_count(target: &Item) -> usize {
    target
        .questions()
        .iter()
        .filter(|q| match q {
            Question::Choice { picked, .. } => picked.is_none(),
            Question::Free { .. } => false,
        })
        .count()
}

/// AI が出した、まだ型付きでない中身（SuggestedContent）。腐敗防止層が Claude の構造化出力から作る
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SuggestedContent {
    NoContent,
    Reply(String),
    Instruction(String),
    /// 質問の番号 → 回答
    Answers(Vec<(usize, String)>),
    /// リアクションの絵文字の name
    Reaction(String),
}

/// 操作の中身が、操作の種類に合っているか（ContentFits）。合えば型付きの中身にする。送信と次の指示は空でない文、
/// 回答は選択肢の質問すべての答え（質問の番号の範囲の中だけ）、リアクションは選べる絵文字の1つ、それ以外は中身なし。
/// AI の提案を型付きにするときに使う
pub fn content_fits(
    target: &Item,
    kind: ActionKind,
    content: &SuggestedContent,
) -> Option<Content> {
    match kind {
        ActionKind::SendReply => match content {
            SuggestedContent::Reply(text) => ReplyText::parse(text).ok().map(Content::ReplyBody),
            SuggestedContent::NoContent
            | SuggestedContent::Instruction(_)
            | SuggestedContent::Answers(_)
            | SuggestedContent::Reaction(_) => None,
        },
        ActionKind::SendInstruction => match content {
            SuggestedContent::Instruction(text) => {
                InstructionText::parse(text).ok().map(Content::Instruction)
            }
            SuggestedContent::NoContent
            | SuggestedContent::Reply(_)
            | SuggestedContent::Answers(_)
            | SuggestedContent::Reaction(_) => None,
        },
        ActionKind::AnswerAgent => match content {
            SuggestedContent::Answers(answers) => {
                let questions = target.questions();
                let in_range = answers.iter().all(|(i, _)| *i < questions.len());
                let every_choice = questions.iter().enumerate().all(|(i, q)| match q {
                    Question::Choice { .. } => answers.iter().any(|(j, _)| *j == i),
                    Question::Free { .. } => true,
                });
                (in_range && every_choice)
                    .then(|| Content::AgentAnswers(AgentAnswers::from_pairs(answers.clone())))
            }
            SuggestedContent::NoContent
            | SuggestedContent::Reply(_)
            | SuggestedContent::Instruction(_)
            | SuggestedContent::Reaction(_) => None,
        },
        ActionKind::React => match content {
            SuggestedContent::Reaction(name) => SlackReaction::parse(name).map(Content::Reaction),
            SuggestedContent::NoContent
            | SuggestedContent::Reply(_)
            | SuggestedContent::Instruction(_)
            | SuggestedContent::Answers(_) => None,
        },
        ActionKind::Approve
        | ActionKind::Merge
        | ActionKind::Allow
        | ActionKind::Deny
        | ActionKind::AllowForSession
        | ActionKind::Rerun
        | ActionKind::MarkDone
        | ActionKind::Archive
        | ActionKind::ArchiveAll => match content {
            SuggestedContent::NoContent => Some(Content::NoContent),
            SuggestedContent::Reply(_)
            | SuggestedContent::Instruction(_)
            | SuggestedContent::Answers(_)
            | SuggestedContent::Reaction(_) => None,
        },
    }
}

/// キューでの位置
pub fn index_of(queue: &[Item], id: &ItemId) -> Option<usize> {
    queue.iter().position(|item| item.id() == id)
}

fn remove_at(mut xs: Vec<Item>, i: usize) -> Vec<Item> {
    if i < xs.len() {
        xs.remove(i);
    }
    xs
}

fn insert_at(mut xs: Vec<Item>, i: usize, x: Item) -> Vec<Item> {
    let at = i.min(xs.len());
    xs.insert(at, x);
    xs
}

fn set_entry_state(log: Vec<AuditEntry>, id: EntryId, state: EntryState) -> Vec<AuditEntry> {
    log.into_iter()
        .map(|entry| {
            if entry.id == id {
                AuditEntry { state, ..entry }
            } else {
                entry
            }
        })
        .collect()
}

/// 項目の提案の状態（ないキーは「まだない」）
pub fn proposal_of<'a>(db: &'a DecisionQueue, id: &ItemId) -> &'a ProposalState {
    const NONE: &ProposalState = &ProposalState::NoProposal;
    db.proposals.get(id).unwrap_or(NONE)
}

/// 項目がいくつの場所にあるか（キュー・猶予中・確定済み・スヌーズ中・解消済み）
pub fn places_of(db: &DecisionQueue, id: &ItemId) -> usize {
    let in_queue = db.queue.iter().filter(|item| item.id() == id).count();
    let in_pending = match &db.pending {
        PendingSlot::NothingPending => 0,
        PendingSlot::GraceRunning(p) => usize::from(p.item.id() == id),
    };
    let in_finalized = db.finalized.iter().filter(|f| f.item.id() == id).count();
    let in_snoozed = db.snoozed.iter().filter(|s| s.item.id() == id).count();
    let in_dismissed = db.dismissed.iter().filter(|d| *d == id).count();
    in_queue + in_pending + in_finalized + in_snoozed + in_dismissed
}

/// 項目を知っているか（IsKnown）: キュー・猶予中・確定済み・スヌーズ中・解消済みのどこかにある（合意 7）
pub fn is_known(db: &DecisionQueue, id: &ItemId) -> bool {
    places_of(db, id) > 0
}

/// 項目を足す（AddIfNew。取り込みの共通）。知っている項目は足さない。足したら「項目を取り込んだ」を出す
pub fn add_if_new(saved: Saved, new_item: Item) -> Saved {
    if is_known(&saved.db, new_item.id()) {
        saved
    } else {
        let (db, mut events) = saved.into_parts();
        events.push(QueueEvent::ItemIngested(new_item.id().clone()));
        let mut queue = db.queue;
        queue.push(new_item);
        Saved::new(DecisionQueue { queue, ..db }, events)
    }
}

/// 猶予中の操作を確定する（FinalizePending）。項目は確定済み（スヌーズならスヌーズ中。ただし猶予の間に Hermes 側で
/// 解消された待ちは解消済み）へ移り、「操作が確定した」を出す。猶予中の操作がなければ何もしない
pub fn finalize_current(db: DecisionQueue) -> Saved {
    let DecisionQueue {
        pending,
        mut finalized,
        mut snoozed,
        mut dismissed,
        log,
        ..
    } = db.clone();
    match pending {
        PendingSlot::NothingPending => Saved::new(db, Vec::new()),
        PendingSlot::GraceRunning(p) => {
            let done = (*p).finalize();
            let event = QueueEvent::ActionFinalized {
                entry_id: done.entry_id,
                item_id: done.item.id().clone(),
                source: done.item.source(),
                operation: done.operation.clone(),
            };
            let entry_id = done.entry_id;
            match done.operation {
                Operation::SnoozeUntil { until, .. } => {
                    if db.resolved_waits.contains(done.item.id()) {
                        dismissed.push(done.item.id().clone());
                    } else {
                        snoozed.push(SnoozedItem {
                            item: done.item,
                            until,
                        });
                    }
                }
                Operation::Act { .. } => finalized.push(done),
            }
            Saved::new(
                DecisionQueue {
                    pending: PendingSlot::NothingPending,
                    finalized,
                    snoozed,
                    dismissed,
                    log: set_entry_state(log, entry_id, EntryState::Finalized),
                    ..db
                },
                vec![event],
            )
        }
    }
}

/// 猶予を始める（StartGrace）。先に、前の猶予中の操作を確定する（猶予中の操作は高々1つ）。
/// 項目をキューから外し、猶予中の操作と監査ログの記録（猶予中、出どころつき）を作る。確認待ちは閉じる
pub(crate) fn start_grace(
    db: DecisionQueue,
    target: Item,
    operation: Operation,
    confirmation: Confirmation,
    basis: Basis,
    now: Timestamp,
) -> Saved {
    let (base, events) = finalize_current(db).into_parts();
    let index = index_of(&base.queue, target.id()).unwrap_or(base.queue.len());
    let entry_id = EntryId::next_after(base.log.len());
    let ends_at = now.plus_secs(base.settings.grace().seconds());
    let entry = AuditEntry {
        id: entry_id,
        item_id: target.id().clone(),
        source: target.source(),
        source_ref: target.source_ref().clone(),
        operation: operation.clone(),
        state: EntryState::Pending,
        confirmation,
        basis,
        reflection: Reflection::NotReflected,
        at: now,
        ends_at,
    };
    let mut log = base.log;
    log.push(entry);
    Saved::new(
        DecisionQueue {
            queue: remove_at(base.queue, index),
            awaiting: Awaiting::NoDialog,
            pending: PendingSlot::GraceRunning(Box::new(PendingAction {
                entry_id,
                item: target,
                operation,
                index,
                ends_at,
            })),
            log,
            ..base
        },
        events,
    )
}

/// 割合（Share）の Percent を、四捨五入した値から作る（100 を超える値は 100 にする）
pub(crate) fn percent_saturating(value: u64) -> Percent {
    Percent::saturating(value)
}
