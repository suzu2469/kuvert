//! 判断待ちキュー（DecisionQueue）の共通のデータと判断。
//!
//! 文書: docs/workflows/README.md、docs/glossary.md
//! 仕様: docs/workflows/queue.qnt（型と共通の判断。名前と順番はそろえてある）
//!
//! 仕様の Item は1つのレコードにまとめてあるが、ここでは種類ごとの本文（ItemBody）にした
//! （README の「Rust への対応」）。下書きはスレッドとメール、質問はエージェントの質問だけが持つ。

use super::simple_types::{
    EntryId, Grace, ItemId, Percent, ReplyText, Timestamp, UntrustedText, ValidationError,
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
}

/// 操作の種類（ActionKind）。スヌーズは時刻を伴うので別のコマンド、「開く」はドメインの操作ではない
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
    SetStatus,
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
    original: String,
    text: String,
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
        next_status: String,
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

/// 判断待ちの項目（Item）
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    id: ItemId,
    source: Source,
    received_at: Timestamp,
    notice: Notice,
    destructive: Option<DestructiveChange>,
    body: ItemBody,
}

impl Item {
    pub fn new(
        id: ItemId,
        source: Source,
        received_at: Timestamp,
        notice: Notice,
        destructive: Option<DestructiveChange>,
        body: ItemBody,
    ) -> Item {
        Item {
            id,
            source,
            received_at,
            notice,
            destructive,
            body,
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
        }
    }

    pub fn draft(&self) -> Option<&UnconfirmedDraft> {
        match &self.body {
            ItemBody::Thread { draft, .. } | ItemBody::Mail { draft, .. } => Some(draft),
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
            | ItemBody::Bundle { .. } => &[],
        }
    }

    /// 下書きを直した項目（下書きのない種類はそのまま）
    fn with_draft(self, text: String) -> Item {
        let body = match self.body {
            ItemBody::Thread { messages, draft } => ItemBody::Thread {
                messages,
                draft: draft.edited(text),
            },
            ItemBody::Mail { messages, draft } => ItemBody::Mail {
                messages,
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
            | ItemBody::Bundle { .. }) => other,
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
pub struct AgentAnswers(Vec<(usize, String)>);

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

    pub fn answers(&self) -> &[(usize, String)] {
        &self.0
    }
}

/// 操作の中身（Content）= なし OR 返信の本文 OR エージェントへの回答
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    NoContent,
    ReplyBody(ReplyText),
    AgentAnswers(AgentAnswers),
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

/// 設定（Settings）。送る前の確認（区分ごと）と取り消しの猶予
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    confirm_agent: bool,
    confirm_housekeeping: bool,
    grace: Grace,
}

impl Default for Settings {
    /// モックの初期設定: エージェントへの回答・片付けは確認しない、猶予は 10 秒
    fn default() -> Settings {
        Settings::new(false, false, Grace::TenSeconds)
    }
}

impl Settings {
    pub const fn new(confirm_agent: bool, confirm_housekeeping: bool, grace: Grace) -> Settings {
        Settings {
            confirm_agent,
            confirm_housekeeping,
            grace,
        }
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

    pub const fn with_confirm(self, category: ConfirmCategory, on: bool) -> Settings {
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

    pub const fn with_grace(self, grace: Grace) -> Settings {
        Settings { grace, ..self }
    }
}

/// プレビュー（Preview）。確認ダイアログで見せるもの。見せた中身がそのまま確定する。
/// 作れるのは「操作を選ぶ」の「確認が要るかを決める」だけ
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    item: Item,
    kind: ActionKind,
    content: Content,
}

impl Preview {
    pub(crate) fn new(item: Item, kind: ActionKind, content: Content) -> Preview {
        Preview {
            item,
            kind,
            content,
        }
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

    /// 確認する（Preview → ConfirmedAction）。見せた中身のまま。項目はキューにある今の項目
    pub(crate) fn confirm(self, current: Item) -> ConfirmedAction {
        ConfirmedAction {
            item: current,
            kind: self.kind,
            content: self.content,
        }
    }
}

/// 確認済みの操作（ConfirmedAction）。Preview::confirm からしか作れない
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfirmedAction {
    item: Item,
    kind: ActionKind,
    content: Content,
}

impl ConfirmedAction {
    /// 猶予を始めるための、項目・操作・確認を通ったこと（見せた中身つき）
    pub(crate) fn into_grace(self) -> (Item, Operation, Confirmation) {
        let confirmation = Confirmation::ConfirmedInDialog(self.content.clone());
        (
            self.item,
            Operation::Act {
                kind: self.kind,
                content: self.content,
            },
            confirmation,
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
    entry_id: EntryId,
    item: Item,
    operation: Operation,
    index: usize,
    ends_at: Timestamp,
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
    entry_id: EntryId,
    item: Item,
    operation: Operation,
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
    item: Item,
    until: Timestamp,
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

/// 外部への反映 = まだ OR 反映した。このコンテキストは「反映した」を書かない
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reflection {
    NotReflected,
    Reflected,
}

/// 監査ログの記録（AuditEntry）
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditEntry {
    id: EntryId,
    item_id: ItemId,
    source: Source,
    operation: Operation,
    state: EntryState,
    confirmation: Confirmation,
    reflection: Reflection,
    at: Timestamp,
    ends_at: Timestamp,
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
    /// 猶予を始めた時刻
    pub fn at(&self) -> Timestamp {
        self.at
    }
    pub fn ends_at(&self) -> Timestamp {
        self.ends_at
    }
}

/// 再認証が必要になった時刻と理由（表示だけに使う）
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outage {
    pub since: Timestamp,
    pub error: String,
}

/// ソースの接続（Connection）= 接続済み OR 再認証が必要
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Connection {
    Connected,
    NeedsReauth(Outage),
}

/// ソースごとの接続
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sources {
    github: Connection,
    gmail: Connection,
    slack: Connection,
    linear: Connection,
    claude_code: Connection,
    hermes: Connection,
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
    /// 操作が確定した → 各サービスに反映する（apply-to-source.md。仕様は未決）
    ActionFinalized {
        entry_id: EntryId,
        item_id: ItemId,
        source: Source,
        operation: Operation,
    },
    /// ソースに再接続した → 取り込み（このコンテキストの外）
    SourceReconnected(Source),
}

/// 保存される状態（Db）。1つのトランザクションで、まとめて書き込む
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecisionQueue {
    queue: Vec<Item>,
    awaiting: Awaiting,
    pending: PendingSlot,
    finalized: Vec<FinalizedAction>,
    snoozed: Vec<SnoozedItem>,
    log: Vec<AuditEntry>,
    sources: Sources,
    settings: Settings,
}

impl DecisionQueue {
    /// 取り込みが集めた項目から始める（確認待ち・猶予中・記録はなし）
    pub fn new(queue: Vec<Item>, sources: Sources, settings: Settings) -> DecisionQueue {
        DecisionQueue {
            queue,
            awaiting: Awaiting::NoDialog,
            pending: PendingSlot::NothingPending,
            finalized: Vec::new(),
            snoozed: Vec::new(),
            log: Vec::new(),
            sources,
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

    /// 項目がどこにあっても見つける（キュー・猶予中・確定済み・スヌーズ中のどれか1か所にある）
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

    /// 利用者が設定を変える
    pub fn change_settings(self, settings: Settings) -> DecisionQueue {
        DecisionQueue { settings, ..self }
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

    pub(crate) fn into_undone(self, undone: UndoneAction) -> DecisionQueue {
        let entry_id = undone.entry_id;
        DecisionQueue {
            queue: insert_at(self.queue, undone.index, undone.item),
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

/// 項目の種類で選べる操作（各ソースの取り込みが決める表。本文の中身では増えない）。主な操作が先頭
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
        ItemKind::Issue => &[ActionKind::SetStatus, ActionKind::MarkDone],
        ItemKind::Ci => &[ActionKind::Rerun, ActionKind::MarkDone],
        ItemKind::MergeReady => &[ActionKind::Merge, ActionKind::MarkDone],
        ItemKind::Bundle => &[ActionKind::ArchiveAll],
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
        | ItemKind::MergeReady => true,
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
        ActionKind::Deny | ActionKind::AnswerAgent => {
            ConfirmPolicy::BySetting(ConfirmCategory::Agent)
        }
        ActionKind::SendReply | ActionKind::React | ActionKind::Approve | ActionKind::Merge => {
            ConfirmPolicy::AlwaysConfirm
        }
        ActionKind::SetStatus
        | ActionKind::Rerun
        | ActionKind::MarkDone
        | ActionKind::Archive
        | ActionKind::ArchiveAll => ConfirmPolicy::BySetting(ConfirmCategory::Housekeeping),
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

/// 猶予中の操作を確定する（FinalizePending）。項目は確定済み（スヌーズならスヌーズ中）へ移り、
/// 「操作が確定した」を出す。猶予中の操作がなければ何もしない
pub fn finalize_current(db: DecisionQueue) -> Saved {
    let DecisionQueue {
        queue,
        awaiting,
        pending,
        mut finalized,
        mut snoozed,
        log,
        sources,
        settings,
    } = db;
    match pending {
        PendingSlot::NothingPending => Saved::new(
            DecisionQueue {
                queue,
                awaiting,
                pending: PendingSlot::NothingPending,
                finalized,
                snoozed,
                log,
                sources,
                settings,
            },
            Vec::new(),
        ),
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
                Operation::SnoozeUntil { until, .. } => snoozed.push(SnoozedItem {
                    item: done.item,
                    until,
                }),
                Operation::Act { .. } => finalized.push(done),
            }
            Saved::new(
                DecisionQueue {
                    queue,
                    awaiting,
                    pending: PendingSlot::NothingPending,
                    finalized,
                    snoozed,
                    log: set_entry_state(log, entry_id, EntryState::Finalized),
                    sources,
                    settings,
                },
                vec![event],
            )
        }
    }
}

/// 猶予を始める（StartGrace）。先に、前の猶予中の操作を確定する（猶予中の操作は高々1つ）。
/// 項目をキューから外し、猶予中の操作と監査ログの記録（猶予中）を作る。確認待ちは閉じる
pub(crate) fn start_grace(
    db: DecisionQueue,
    target: Item,
    operation: Operation,
    confirmation: Confirmation,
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
        operation: operation.clone(),
        state: EntryState::Pending,
        confirmation,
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
