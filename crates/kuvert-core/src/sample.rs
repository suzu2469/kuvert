//! 境界: サンプルの JSON（`design/sample-data.js` の形。`node scripts/export-sample.mjs` で書き出す）。
//!
//! serde の DTO はここだけに置き、`TryFrom` で検証してドメインの型にする（ドメインの型に `Deserialize` は付けない）。
//! 文書: docs/workflows/README.md（Rust への対応「境界の DTO」）

use std::collections::HashMap;

use serde::Deserialize;

use crate::domain::queue::{
    AuthProblem, BundledThread, Check, ConfirmDisplay, Connection, DestructiveChange, EntryState,
    Item, ItemBody, Message, Notice, Outage, Question, ReactionPick, Source, SourceRef, Sources,
    UnconfirmedDraft,
};
use crate::domain::simple_types::{ItemId, Timestamp, UntrustedText};
use crate::domain::summarize_inflow::{DayCount, SourceCounts};
use crate::time::{parse_date_jst, parse_iso};

/// サンプルを読めなかった理由
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SampleError(pub String);

impl std::fmt::Display for SampleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SampleError {}

/// サンプルにある、アプリを始める前の監査ログ（表示だけ。この実行で作った記録ではない）
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PastEntry {
    pub at: Timestamp,
    pub verb: String,
    pub target: String,
    pub source: Source,
    pub state: EntryState,
}

/// 1日の流入と、その日付（日付はグラフの表示だけに使う）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DailyInflow {
    pub date: Timestamp,
    pub count: DayCount,
}

/// 検証済みのサンプル
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SampleData {
    /// サンプルの「今」（アプリはこれに起動からの経過時間を足す）
    pub now: Timestamp,
    pub items: Vec<Item>,
    pub sources: Sources,
    /// ソースごとの取得の方法（設定の画面に出す）
    pub via: Vec<(Source, String)>,
    pub history: Vec<PastEntry>,
    pub daily: Vec<DailyInflow>,
    pub baseline_inbox_zero_min: u32,
}

impl SampleData {
    /// 同梱のサンプル（`crates/kuvert-core/sample.json`）
    pub fn bundled() -> Result<SampleData, SampleError> {
        SampleData::parse(include_str!("../sample.json"))
    }

    pub fn parse(json: &str) -> Result<SampleData, SampleError> {
        let dto: SampleDto = serde_json::from_str(json).map_err(|e| SampleError(e.to_string()))?;
        SampleData::try_from(dto)
    }
}

// ---------- DTO（形だけを確かめる） ----------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SampleDto {
    now: String,
    items: Vec<ItemDto>,
    log: Vec<LogDto>,
    daily: Vec<DailyDto>,
    sources: Vec<SourceDto>,
    baseline_inbox_zero_min: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ItemDto {
    id: String,
    #[serde(rename = "ref")]
    reference: String,
    source: String,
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
    confirm: Option<ConfirmDto>,
    message: Option<String>,
    command: Option<String>,
    body: Option<String>,
    files: Option<Vec<String>>,
    thread: Option<Vec<MessageDto>>,
    draft: Option<String>,
    questions: Option<Vec<QuestionDto>>,
    checks: Option<Vec<CheckDto>>,
    checks_more: Option<u32>,
    bundle: Option<Vec<BundleDto>>,
}

#[derive(Deserialize)]
struct ConfirmDto {
    title: String,
    rows: Vec<(String, String)>,
}

#[derive(Deserialize)]
struct MessageDto {
    from: String,
    at: String,
    text: String,
}

#[derive(Deserialize)]
struct QuestionDto {
    q: String,
    choices: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct CheckDto {
    name: String,
    ok: bool,
    note: Option<String>,
}

#[derive(Deserialize)]
struct BundleDto {
    subject: String,
    at: String,
}

#[derive(Deserialize)]
struct LogDto {
    at: String,
    verb: String,
    target: String,
    source: String,
    state: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DailyDto {
    date: String,
    by_source: HashMap<String, u32>,
    total: u32,
    needs: u32,
    targets: u32,
}

#[derive(Deserialize)]
struct SourceDto {
    id: String,
    via: String,
    state: String,
    since: Option<String>,
    error: Option<String>,
}

// ---------- DTO → ドメイン（検証つき） ----------

fn error(text: impl Into<String>) -> SampleError {
    SampleError(text.into())
}

fn time(raw: &str) -> Result<Timestamp, SampleError> {
    parse_iso(raw)
        .map(Timestamp::from_millis)
        .ok_or_else(|| error(format!("bad time {raw}")))
}

fn need<T>(value: Option<T>, id: &str, field: &str) -> Result<T, SampleError> {
    value.ok_or_else(|| error(format!("{id}: {field} missing")))
}

/// ソースの名前（サンプルの書き方）→ ソース
pub fn parse_source(raw: &str) -> Result<Source, SampleError> {
    match raw {
        "github" => Ok(Source::GitHub),
        "gmail" => Ok(Source::Gmail),
        "slack" => Ok(Source::Slack),
        "linear" => Ok(Source::Linear),
        "claude" => Ok(Source::ClaudeCode),
        "hermes" => Ok(Source::Hermes),
        other => Err(error(format!("unknown source {other}"))),
    }
}

fn messages(raw: Option<Vec<MessageDto>>, id: &str) -> Result<Vec<Message>, SampleError> {
    need(raw, id, "thread")?
        .into_iter()
        .map(|m| {
            Ok(Message {
                from: m.from,
                at: time(&m.at)?,
                text: UntrustedText::new(m.text),
            })
        })
        .collect()
}

impl TryFrom<ItemDto> for Item {
    type Error = SampleError;

    fn try_from(dto: ItemDto) -> Result<Item, SampleError> {
        let id = ItemId::parse(&dto.id).map_err(|e| error(e.to_string()))?;
        let key = dto.id.as_str();
        let untrusted =
            |v: Option<String>, field: &str| need(v, key, field).map(UntrustedText::new);
        let body = match dto.kind.as_str() {
            "permission" => ItemBody::Permission {
                message: untrusted(dto.message, "message")?,
                command: untrusted(dto.command, "command")?,
            },
            "review" => ItemBody::Review {
                body: untrusted(dto.body, "body")?,
                files: need(dto.files, key, "files")?,
            },
            "thread" => ItemBody::Thread {
                messages: messages(dto.thread, key)?,
                draft: UnconfirmedDraft::new(need(dto.draft, key, "draft")?),
                reaction: ReactionPick::NoReactionPicked,
            },
            "mail" => ItemBody::Mail {
                messages: messages(dto.thread, key)?,
                draft: UnconfirmedDraft::new(need(dto.draft, key, "draft")?),
            },
            "clarify" => ItemBody::Clarify {
                questions: need(dto.questions, key, "questions")?
                    .into_iter()
                    .map(|q| match q.choices {
                        Some(choices) => Question::Choice {
                            prompt: q.q,
                            choices,
                            picked: None,
                        },
                        None => Question::Free {
                            prompt: q.q,
                            text: String::new(),
                        },
                    })
                    .collect(),
            },
            "issue" => ItemBody::Issue {
                body: untrusted(dto.body, "body")?,
            },
            "ci" => ItemBody::Ci {
                checks: need(dto.checks, key, "checks")?
                    .into_iter()
                    .map(|c| Check {
                        name: c.name,
                        passed: c.ok,
                        note: c.note,
                    })
                    .collect(),
                more_passed: dto.checks_more.unwrap_or(0),
            },
            "merge" => ItemBody::MergeReady {
                body: untrusted(dto.body, "body")?,
            },
            "bundle" => ItemBody::Bundle {
                threads: need(dto.bundle, key, "bundle")?
                    .into_iter()
                    .map(|b| {
                        Ok(BundledThread {
                            subject: UntrustedText::new(b.subject),
                            at: time(&b.at)?,
                        })
                    })
                    .collect::<Result<_, SampleError>>()?,
            },
            other => return Err(error(format!("{key}: unknown kind {other}"))),
        };
        let destructive = dto
            .destructive
            .as_deref()
            .map(DestructiveChange::parse)
            .transpose()
            .map_err(|e| error(e.to_string()))?;
        Ok(Item::new(
            id,
            parse_source(&dto.source)?,
            time(&dto.at)?,
            Notice {
                title: dto.title,
                reason: dto.reason,
                why: dto.why,
                who: dto.who,
                crumbs: dto.crumbs,
                reference: dto.reference,
                url: dto.url,
                props: dto.props,
                confirm: dto.confirm.map(|c| ConfirmDisplay {
                    title: c.title,
                    rows: c.rows,
                }),
            },
            destructive,
            body,
            SourceRef::Other,
        ))
    }
}

impl TryFrom<DailyDto> for DailyInflow {
    type Error = SampleError;

    fn try_from(dto: DailyDto) -> Result<DailyInflow, SampleError> {
        let by_source = dto.by_source.iter().try_fold(
            SourceCounts::default(),
            |counts, (name, n)| -> Result<SourceCounts, SampleError> {
                Ok(counts.with(parse_source(name)?, *n))
            },
        )?;
        Ok(DailyInflow {
            date: parse_date_jst(&dto.date)
                .map(Timestamp::from_millis)
                .ok_or_else(|| error(format!("bad date {}", dto.date)))?,
            count: DayCount {
                total: dto.total,
                needs: dto.needs,
                targets: dto.targets,
                by_source,
            },
        })
    }
}

impl TryFrom<SampleDto> for SampleData {
    type Error = SampleError;

    fn try_from(dto: SampleDto) -> Result<SampleData, SampleError> {
        let items = dto
            .items
            .into_iter()
            .map(Item::try_from)
            .collect::<Result<_, _>>()?;
        let history = dto
            .log
            .into_iter()
            .map(|l| {
                let state = match l.state.as_str() {
                    "pending" => EntryState::Pending,
                    "done" => EntryState::Finalized,
                    "undone" => EntryState::Undone,
                    other => return Err(error(format!("unknown log state {other}"))),
                };
                Ok(PastEntry {
                    at: time(&l.at)?,
                    verb: l.verb,
                    target: l.target,
                    source: parse_source(&l.source)?,
                    state,
                })
            })
            .collect::<Result<_, SampleError>>()?;
        let daily = dto
            .daily
            .into_iter()
            .map(DailyInflow::try_from)
            .collect::<Result<_, _>>()?;
        let mut sources = Sources::default();
        let mut via = Vec::new();
        for s in dto.sources {
            let source = parse_source(&s.id)?;
            let connection = match s.state.as_str() {
                "ok" => Connection::Connected,
                "auth" => Connection::NeedsReauth(Outage {
                    since: time(&need(s.since, &s.id, "since")?)?,
                    problem: AuthProblem::TokenRejected(s.error.unwrap_or_default()),
                }),
                other => return Err(error(format!("{}: unknown state {other}", s.id))),
            };
            sources = sources.set(source, connection);
            via.push((source, s.via));
        }
        Ok(SampleData {
            now: time(&dto.now)?,
            items,
            sources,
            via,
            history,
            daily,
            baseline_inbox_zero_min: dto.baseline_inbox_zero_min,
        })
    }
}
