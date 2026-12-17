//! The domain types and the one boundary that turns `sample.json` into them.

use serde::Deserialize;

use crate::time::{parse_date_jst, parse_iso};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceId {
    Github,
    Gmail,
    Slack,
    Linear,
    Claude,
    Hermes,
}

pub struct SourceSpec {
    pub name: &'static str,
    /// Icon name the app resolves to a glyph.
    pub icon: &'static str,
}

impl SourceId {
    /// Sidebar and "ソース別" order.
    pub const ALL: [SourceId; 6] = [
        SourceId::Github,
        SourceId::Gmail,
        SourceId::Slack,
        SourceId::Linear,
        SourceId::Claude,
        SourceId::Hermes,
    ];

    pub fn spec(self) -> SourceSpec {
        let (name, icon) = match self {
            SourceId::Github => ("GitHub", "github"),
            SourceId::Gmail => ("Gmail", "gmail"),
            SourceId::Slack => ("Slack", "slack"),
            SourceId::Linear => ("Linear", "linear"),
            SourceId::Claude => ("Claude Code", "claude"),
            SourceId::Hermes => ("Hermes", "hermes"),
        };
        SourceSpec { name, icon }
    }

    pub fn order(self) -> usize {
        Self::ALL.iter().position(|s| *s == self).unwrap_or(0)
    }
}

/// Which "送る前の確認" setting governs an action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmCat {
    Reply,
    Approve,
    Agent,
    House,
}

impl ConfirmCat {
    pub const ALL: [ConfirmCat; 4] = [
        ConfirmCat::Reply,
        ConfirmCat::Approve,
        ConfirmCat::Agent,
        ConfirmCat::House,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ConfirmCat::Reply => "返信とメール",
            ConfirmCat::Approve => "承認とマージ",
            ConfirmCat::Agent => "エージェントへの回答",
            ConfirmCat::House => "完了・アーカイブ・スヌーズ",
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ActionId {
    Approve,
    Merge,
    Send,
    React,
    Allow,
    Deny,
    AllowSession,
    Answer,
    SetStatus,
    Rerun,
    Done,
    Archive,
    ArchiveAll,
    Snooze,
    Open,
}

pub struct ActionSpec {
    pub label: &'static str,
    pub icon: Option<&'static str>,
    pub key: Option<char>,
    pub cat: ConfirmCat,
    pub ok_label: &'static str,
    pub verb: &'static str,
    /// Sits apart from the primary as a ghost button.
    pub quiet: bool,
    /// Leaves the app (opens the source); never confirms.
    pub external: bool,
    /// Asks for a choice (snooze time) instead of confirming.
    pub picker: bool,
}

impl ActionId {
    /// The ACT table from the mock, one row per action.
    pub fn spec(self) -> ActionSpec {
        use ConfirmCat::*;
        let s = |label, icon, key, cat, ok_label, verb| ActionSpec {
            label,
            icon,
            key,
            cat,
            ok_label,
            verb,
            quiet: false,
            external: false,
            picker: false,
        };
        match self {
            ActionId::Approve => s("承認", Some("check"), None, Approve, "承認する", "承認"),
            ActionId::Merge => s(
                "マージ",
                Some("merge"),
                None,
                Approve,
                "マージする",
                "マージ",
            ),
            ActionId::Send => s("送信", Some("send"), None, Reply, "送信する", "返信"),
            ActionId::React => s(
                "OK を付ける",
                Some("thumb"),
                None,
                Reply,
                "付ける",
                "リアクション",
            ),
            ActionId::Allow => s("許可", Some("check"), None, Agent, "許可する", "許可"),
            ActionId::Deny => s("拒否", Some("x"), Some('d'), Agent, "拒否する", "拒否"),
            ActionId::AllowSession => ActionSpec {
                quiet: true,
                ..s(
                    "このセッションでは常に許可",
                    None,
                    None,
                    Agent,
                    "常に許可する",
                    "常に許可",
                )
            },
            ActionId::Answer => s("回答する", Some("send"), None, Agent, "回答する", "回答"),
            ActionId::SetStatus => s("", Some("progress"), None, House, "変更する", "状態を変更"),
            ActionId::Rerun => s(
                "失敗したジョブを再実行",
                Some("refresh"),
                None,
                House,
                "再実行する",
                "再実行",
            ),
            ActionId::Done => s("完了", Some("done"), Some('e'), House, "完了にする", "完了"),
            ActionId::Archive => s(
                "アーカイブ",
                Some("archive"),
                Some('e'),
                House,
                "アーカイブする",
                "アーカイブ",
            ),
            ActionId::ArchiveAll => s(
                "まとめてアーカイブ",
                Some("archive"),
                Some('e'),
                House,
                "アーカイブする",
                "アーカイブ",
            ),
            ActionId::Snooze => ActionSpec {
                picker: true,
                ..s("スヌーズ", Some("clock"), Some('s'), House, "", "スヌーズ")
            },
            ActionId::Open => ActionSpec {
                external: true,
                ..s("開く", Some("external"), Some('o'), House, "", "")
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ItemId(pub String);

#[derive(Clone, Debug, PartialEq)]
pub struct ConfirmSpec {
    pub title: String,
    pub rows: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Msg {
    pub from: String,
    pub at: u64,
    pub text: String,
}

/// A reply the app drafted. `original` is what the sample shipped; `text` is
/// what the user has now. The log records `text`.
#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    pub original: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Question {
    Choice {
        q: String,
        choices: Vec<String>,
        picked: Option<usize>,
    },
    Free {
        q: String,
        text: String,
    },
}

impl Question {
    pub fn prompt(&self) -> &str {
        match self {
            Question::Choice { q, .. } | Question::Free { q, .. } => q,
        }
    }

    pub fn answer(&self) -> Option<&str> {
        match self {
            Question::Choice {
                choices, picked, ..
            } => picked.map(|i| choices[i].as_str()),
            Question::Free { text, .. } => Some(text.as_str()).filter(|t| !t.is_empty()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub name: String,
    pub ok: bool,
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BundleThread {
    pub subject: String,
    pub at: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    Permission { message: String, command: String },
    Review { body: String, files: Vec<String> },
    Thread { msgs: Vec<Msg>, draft: Draft },
    Mail { msgs: Vec<Msg>, draft: Draft },
    Clarify { questions: Vec<Question> },
    Issue { body: String, next_status: String },
    Ci { checks: Vec<Check>, more: u32 },
    Merge { body: String },
    Bundle { threads: Vec<BundleThread> },
}

impl Body {
    pub fn draft(&self) -> Option<&Draft> {
        match self {
            Body::Thread { draft, .. } | Body::Mail { draft, .. } => Some(draft),
            _ => None,
        }
    }

    fn draft_mut(&mut self) -> Option<&mut Draft> {
        match self {
            Body::Thread { draft, .. } | Body::Mail { draft, .. } => Some(draft),
            _ => None,
        }
    }

    pub fn questions(&self) -> Option<&[Question]> {
        match self {
            Body::Clarify { questions } => Some(questions),
            _ => None,
        }
    }

    pub(crate) fn questions_mut(&mut self) -> Option<&mut Vec<Question>> {
        match self {
            Body::Clarify { questions } => Some(questions),
            _ => None,
        }
    }

    pub(crate) fn set_draft(&mut self, text: String) {
        if let Some(d) = self.draft_mut() {
            d.text = text;
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: ItemId,
    pub source: SourceId,
    pub at: u64,
    pub title: String,
    pub reason: String,
    pub why: String,
    pub who: String,
    pub crumbs: Vec<String>,
    pub r#ref: String,
    pub url: Option<String>,
    pub props: Vec<(String, String)>,
    /// What the action destroys (e.g. `DROP TABLE 1 件`). Flagged in the
    /// properties and forces the confirm dialog on allow.
    pub destructive: Option<String>,
    pub confirm: Option<ConfirmSpec>,
    pub actions: Vec<ActionId>,
    pub body: Body,
}

impl Item {
    /// The button label; "状態を変更" shows the issue's next state.
    pub fn action_label(&self, a: ActionId) -> &str {
        match (&self.body, a) {
            (Body::Issue { next_status, .. }, ActionId::SetStatus) => next_status,
            _ => a.spec().label,
        }
    }

    /// The key shown on the button: the primary action takes `A`.
    pub fn key_for(&self, a: ActionId) -> Option<char> {
        if self.actions.first() == Some(&a) {
            Some('a')
        } else {
            a.spec().key
        }
    }

    /// The action a letter key runs on this item (`a` = primary).
    pub fn action_for_key(&self, k: char) -> Option<ActionId> {
        if k == 'a' {
            return self.actions.first().copied();
        }
        self.actions
            .iter()
            .copied()
            .find(|a| a.spec().key == Some(k))
    }

    /// Choice questions still without an answer.
    pub fn unanswered(&self) -> usize {
        self.body.questions().map_or(0, |qs| {
            qs.iter()
                .filter(|q| matches!(q, Question::Choice { picked: None, .. }))
                .count()
        })
    }

    /// Characters changed in the draft (Levenshtein from the original).
    pub fn edit_count(&self) -> usize {
        self.body
            .draft()
            .map_or(0, |d| levenshtein(&d.original, &d.text))
    }

    /// Whether the action can run now (answer needs every choice, send a draft).
    pub fn ready(&self, a: ActionId) -> bool {
        match a {
            ActionId::Answer => self.unanswered() == 0,
            ActionId::Send => self.body.draft().is_some_and(|d| !d.text.trim().is_empty()),
            _ => true,
        }
    }

    /// What the confirm dialog shows for this action.
    pub fn confirm_spec(&self, a: ActionId) -> ConfirmSpec {
        if let Some(c) = &self.confirm
            && self.actions.first() == Some(&a)
        {
            return c.clone();
        }
        let label = self.action_label(a).to_string();
        let mut rows = vec![
            ("操作".to_string(), label.clone()),
            ("対象".to_string(), self.r#ref.clone()),
        ];
        if let Some(d) = &self.destructive {
            rows.push(("破壊的変更".to_string(), d.clone()));
        }
        ConfirmSpec { title: label, rows }
    }

    pub(crate) fn answers_text(&self) -> String {
        self.body
            .questions()
            .unwrap_or_default()
            .iter()
            .map(|q| format!("{} {}", q.prompt(), q.answer().unwrap_or("—")))
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub(crate) fn matches(&self, q: &str) -> bool {
        format!("{} {} {} {}", self.title, self.r#ref, self.who, self.reason)
            .to_lowercase()
            .contains(q)
    }
}

pub fn levenshtein(a: &str, b: &str) -> usize {
    if a == b {
        return 0;
    }
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            let sub = prev[j - 1] + usize::from(a[i - 1] != b[j - 1]);
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(sub);
        }
        prev = cur;
    }
    prev[b.len()]
}

#[derive(Clone, Debug, PartialEq)]
pub enum SourceState {
    Ok,
    /// Cannot fetch: shown as a banner in the queue and an alert in the sidebar.
    Auth {
        since: u64,
        error: String,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub id: SourceId,
    pub via: String,
    pub state: SourceState,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Daily {
    pub date: u64,
    pub by_source: [u32; 6],
    pub total: u32,
    pub needs: u32,
    pub targets: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Polite,
    Brief,
}

impl Tone {
    pub fn label(self) -> &'static str {
        match self {
            Tone::Polite => "丁寧",
            Tone::Brief => "簡潔",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub grace_secs: u32,
    confirm: [bool; 4],
    pub write_back: bool,
    pub tone: Tone,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            grace_secs: 10,
            confirm: [true, true, false, false],
            write_back: true,
            tone: Tone::Polite,
        }
    }
}

impl Settings {
    pub const GRACE_CHOICES: [u32; 3] = [5, 10, 30];

    pub fn confirms(&self, cat: ConfirmCat) -> bool {
        self.confirm[cat.index()]
    }

    pub(crate) fn set_confirm(&mut self, cat: ConfirmCat, on: bool) {
        self.confirm[cat.index()] = on;
    }
}

/// Everything the sample file holds, parsed.
pub struct Sample {
    pub now: u64,
    pub items: Vec<Item>,
    pub log: Vec<(u64, String, String, SourceId, crate::LogState)>,
    pub daily: Vec<Daily>,
    pub sources: Vec<Source>,
    pub baseline_inbox_zero_min: u32,
}

// ---------- the sample.json boundary ----------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawSample {
    now: String,
    items: Vec<RawItem>,
    log: Vec<RawLog>,
    daily: Vec<RawDaily>,
    sources: Vec<RawSource>,
    baseline_inbox_zero_min: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawItem {
    id: String,
    #[serde(rename = "ref")]
    r#ref: String,
    source: SourceId,
    kind: String,
    at: String,
    title: String,
    reason: String,
    who: String,
    crumbs: Vec<String>,
    why: String,
    url: Option<String>,
    #[serde(default)]
    props: Vec<(String, String)>,
    destructive: Option<String>,
    confirm: Option<RawConfirm>,
    actions: Vec<ActionId>,
    message: Option<String>,
    command: Option<String>,
    body: Option<String>,
    files: Option<Vec<String>>,
    thread: Option<Vec<RawMsg>>,
    draft: Option<String>,
    questions: Option<Vec<RawQuestion>>,
    next_status: Option<String>,
    checks: Option<Vec<RawCheck>>,
    checks_more: Option<u32>,
    bundle: Option<Vec<RawBundle>>,
}

#[derive(Deserialize)]
struct RawConfirm {
    title: String,
    rows: Vec<(String, String)>,
}

#[derive(Deserialize)]
struct RawMsg {
    from: String,
    at: String,
    text: String,
}

#[derive(Deserialize)]
struct RawQuestion {
    q: String,
    choices: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct RawCheck {
    name: String,
    ok: bool,
    note: Option<String>,
}

#[derive(Deserialize)]
struct RawBundle {
    subject: String,
    at: String,
}

#[derive(Deserialize)]
struct RawLog {
    at: String,
    verb: String,
    target: String,
    source: SourceId,
    state: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawDaily {
    date: String,
    by_source: std::collections::HashMap<SourceId, u32>,
    total: u32,
    needs: u32,
    targets: u32,
}

#[derive(Deserialize)]
struct RawSource {
    id: SourceId,
    via: String,
    state: String,
    since: Option<String>,
    error: Option<String>,
}

fn ts(s: &str) -> Result<u64, String> {
    parse_iso(s).ok_or_else(|| format!("bad time {s}"))
}

fn need<T>(v: Option<T>, id: &str, field: &str) -> Result<T, String> {
    v.ok_or_else(|| format!("{id}: {field} missing"))
}

fn msgs(raw: Option<Vec<RawMsg>>, id: &str) -> Result<Vec<Msg>, String> {
    need(raw, id, "thread")?
        .into_iter()
        .map(|m| {
            Ok(Msg {
                from: m.from,
                at: ts(&m.at)?,
                text: m.text,
            })
        })
        .collect()
}

fn draft(raw: Option<String>, id: &str) -> Result<Draft, String> {
    let d = need(raw, id, "draft")?;
    Ok(Draft {
        original: d.clone(),
        text: d,
    })
}

impl RawItem {
    fn parse(self) -> Result<Item, String> {
        let id = self.id.as_str();
        let body = match self.kind.as_str() {
            "permission" => Body::Permission {
                message: need(self.message, id, "message")?,
                command: need(self.command, id, "command")?,
            },
            "review" => Body::Review {
                body: need(self.body, id, "body")?,
                files: need(self.files, id, "files")?,
            },
            "thread" => Body::Thread {
                msgs: msgs(self.thread, id)?,
                draft: draft(self.draft, id)?,
            },
            "mail" => Body::Mail {
                msgs: msgs(self.thread, id)?,
                draft: draft(self.draft, id)?,
            },
            "clarify" => Body::Clarify {
                questions: need(self.questions, id, "questions")?
                    .into_iter()
                    .map(|q| match q.choices {
                        Some(choices) => Question::Choice {
                            q: q.q,
                            choices,
                            picked: None,
                        },
                        None => Question::Free {
                            q: q.q,
                            text: String::new(),
                        },
                    })
                    .collect(),
            },
            "issue" => Body::Issue {
                body: need(self.body, id, "body")?,
                next_status: need(self.next_status, id, "nextStatus")?,
            },
            "ci" => Body::Ci {
                checks: need(self.checks, id, "checks")?
                    .into_iter()
                    .map(|c| Check {
                        name: c.name,
                        ok: c.ok,
                        note: c.note,
                    })
                    .collect(),
                more: self.checks_more.unwrap_or(0),
            },
            "merge" => Body::Merge {
                body: need(self.body, id, "body")?,
            },
            "bundle" => Body::Bundle {
                threads: need(self.bundle, id, "bundle")?
                    .into_iter()
                    .map(|b| {
                        Ok(BundleThread {
                            subject: b.subject,
                            at: ts(&b.at)?,
                        })
                    })
                    .collect::<Result<_, String>>()?,
            },
            other => return Err(format!("{id}: unknown kind {other}")),
        };
        Ok(Item {
            id: ItemId(self.id.clone()),
            source: self.source,
            at: ts(&self.at)?,
            title: self.title,
            reason: self.reason,
            why: self.why,
            who: self.who,
            crumbs: self.crumbs,
            r#ref: self.r#ref,
            url: self.url,
            props: self.props,
            destructive: self.destructive,
            confirm: self.confirm.map(|c| ConfirmSpec {
                title: c.title,
                rows: c.rows,
            }),
            actions: self.actions,
            body,
        })
    }
}

impl Sample {
    /// The fictional sample shared with `design/sample-data.js`
    /// (regenerate with `node scripts/export-sample.mjs`).
    pub fn bundled() -> Sample {
        Sample::parse(include_str!("../sample.json")).expect("bundled sample.json parses")
    }

    pub fn parse(json: &str) -> Result<Sample, String> {
        let raw: RawSample = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let items = raw
            .items
            .into_iter()
            .map(RawItem::parse)
            .collect::<Result<_, _>>()?;
        let log = raw
            .log
            .into_iter()
            .map(|l| {
                let state = match l.state.as_str() {
                    "pending" => crate::LogState::Pending,
                    "undone" => crate::LogState::Undone,
                    _ => crate::LogState::Done,
                };
                Ok((ts(&l.at)?, l.verb, l.target, l.source, state))
            })
            .collect::<Result<_, String>>()?;
        let daily = raw
            .daily
            .into_iter()
            .map(|d| {
                let mut by_source = [0; 6];
                for (s, n) in d.by_source {
                    by_source[s.order()] = n;
                }
                Ok(Daily {
                    date: parse_date_jst(&d.date).ok_or_else(|| format!("bad date {}", d.date))?,
                    by_source,
                    total: d.total,
                    needs: d.needs,
                    targets: d.targets,
                })
            })
            .collect::<Result<_, String>>()?;
        let sources = raw
            .sources
            .into_iter()
            .map(|s| {
                let state = if s.state == "ok" {
                    SourceState::Ok
                } else {
                    SourceState::Auth {
                        since: ts(s.since.as_deref().unwrap_or_default())?,
                        error: s.error.unwrap_or_default(),
                    }
                };
                Ok(Source {
                    id: s.id,
                    via: s.via,
                    state,
                })
            })
            .collect::<Result<_, String>>()?;
        Ok(Sample {
            now: ts(&raw.now)?,
            items,
            log,
            daily,
            sources,
            baseline_inbox_zero_min: raw.baseline_inbox_zero_min,
        })
    }
}
