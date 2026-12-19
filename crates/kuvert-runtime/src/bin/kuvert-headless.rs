//! A headless kuvert for the end-to-end test (CI) and local runs: the runtime, driven over
//! stdin/stdout, without a window.
//!
//! The first stdin line is JSON with the secrets (CI has no credential store):
//! `{"anthropic": "...", "linear": "...", "hermes_webhook_secret": "..."}` (any may be absent).
//! Then one command per line; each prints one JSON line:
//!
//! - `snapshot` — the queue, proposals, pending action, audit log, outbox and runtime status
//! - `choose <item> <action>`, `accept <item>`, `confirm`, `cancel`, `skip <item>`, `undo`
//! - `answer <item> <question> <choice>` (indices), `write <item> <question> <text…>`,
//!   `draft <item> <text…>`
//! - `retry-proposal <item>`, `remake <item> <text…>`, `retry-reply <entry>`
//! - `poll`, `reconcile`, `quit`
//!
//! Flags: `--hermes <command>` turns the Hermes integration on; `--webhook-port <port>`.
//! The data directory and endpoints come from the test-only `KUVERT_*` variables.

use std::io::{BufRead, Write};
use std::sync::Arc;

use kuvert_core::command::{Change, Command, Request, WorkflowError};
use kuvert_core::domain::answer_confirmation::ConfirmationAnswer;
use kuvert_core::domain::choose_action::ChooseActionCommand;
use kuvert_core::domain::queue::{
    Awaiting, Content, DecisionQueue, EntryState, LinearTodo, PendingSlot, ProposalFailure,
    ProposalState, QuestionAnswer, Reflection,
};
use kuvert_core::domain::remake_proposal::RemakeProposalCommand;
use kuvert_core::domain::simple_types::{EntryId, ItemId, Timestamp};
use kuvert_core::engine::Engine;
use kuvert_runtime::claude::{kind_name, kind_of};
use kuvert_runtime::config::Config;
use kuvert_runtime::runtime::{HermesState, LinkState, Runtime, Status};
use kuvert_runtime::secrets::MemorySecrets;
use kuvert_secrets::Secret;
use serde_json::{Value, json};

fn now() -> Timestamp {
    Timestamp::from_millis(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(0)),
    )
}

fn content(c: &Content) -> Value {
    match c {
        Content::NoContent => Value::Null,
        Content::ReplyBody(t) => json!({"reply": t.as_str()}),
        Content::Instruction(t) => json!({"instruction": t.as_str()}),
        Content::AgentAnswers(a) => json!({"answers": a.answers()}),
    }
}

fn proposal(state: &ProposalState) -> Value {
    match state {
        ProposalState::NoProposal => Value::Null,
        ProposalState::Proposed(p) => json!({
            "kind": kind_name(p.kind()),
            "content": content(p.content()),
            "revision": p.revision(),
            "model": p.model().as_str(),
            "rationale": p.note().rationale.for_display(),
            "linear_todo": match &p.note().linear_todo {
                LinearTodo::NoLinearTodo => Value::Null,
                LinearTodo::LinearSteps { comment, state } =>
                    json!({"comment": comment.for_display(), "state": state.for_display()}),
            },
        }),
        ProposalState::ProposalFailed(f) => json!({"failed": match f {
            ProposalFailure::CallFailed => "call_failed",
            ProposalFailure::MalformedAnswer => "malformed",
            ProposalFailure::ActionNotInTable => "not_offered",
            ProposalFailure::ContentInvalid => "content_invalid",
        }}),
    }
}

fn link(l: &LinkState) -> Value {
    match l {
        LinkState::NoKey => json!("no_key"),
        LinkState::Unknown => json!("unknown"),
        LinkState::Ok => json!("ok"),
        LinkState::Failing(m) => json!({"failing": m}),
    }
}

fn status(s: &Status) -> Value {
    json!({
        "hermes": match &s.hermes {
            HermesState::Off => json!("off"),
            HermesState::Ready { version } => json!({"ready": version}),
            HermesState::TooOld { version } => json!({"too_old": version}),
            HermesState::NoCommand { message } => json!({"no_command": message}),
            HermesState::PortBusy { message } => json!({"port_busy": message}),
        },
        "webhook_url": s.webhook_url,
        "linear": link(&s.linear),
        "claude": link(&s.claude),
        "models": s.models,
        "proposing": s.proposing.iter().map(ItemId::as_str).collect::<Vec<_>>(),
        "remake_failed": s.remake_failed.iter().map(ItemId::as_str).collect::<Vec<_>>(),
    })
}

fn snapshot(rt: &Runtime) -> Value {
    let db: &DecisionQueue = rt.db();
    let item = |i: &kuvert_core::domain::queue::Item| {
        json!({
            "id": i.id().as_str(),
            "source": format!("{:?}", i.source()),
            "kind": format!("{:?}", i.kind()),
            "title": i.notice().title,
            "skipped": i.skipped(),
            "destructive": i.is_destructive(),
            "proposal": proposal(kuvert_core::domain::queue::proposal_of(db, i.id())),
        })
    };
    json!({
        "revision": rt.revision(),
        "queue": db.queue().iter().map(item).collect::<Vec<_>>(),
        "awaiting": match db.awaiting() {
            Awaiting::NoDialog => Value::Null,
            Awaiting::Showing(p) => json!({"item": p.item().id().as_str(), "kind": kind_name(p.kind())}),
        },
        "pending": match db.pending() {
            PendingSlot::NothingPending => Value::Null,
            PendingSlot::GraceRunning(p) => json!({"item": p.item().id().as_str(), "entry": p.entry_id().value()}),
        },
        "finalized": db.finalized().iter().map(|f| f.item().id().as_str()).collect::<Vec<_>>(),
        "snoozed": db.snoozed().iter().map(|s| s.item().id().as_str()).collect::<Vec<_>>(),
        "dismissed": db.dismissed().iter().map(ItemId::as_str).collect::<Vec<_>>(),
        "resolved": db.resolved_waits().iter().map(ItemId::as_str).collect::<Vec<_>>(),
        "log": db.log().iter().map(|e| json!({
            "entry": e.id().value(),
            "item": e.item_id().as_str(),
            "state": match e.state() {
                EntryState::Pending => "pending",
                EntryState::Finalized => "finalized",
                EntryState::Undone => "undone",
            },
            "reflection": match e.reflection() {
                Reflection::NotReflected => "not_reflected",
                Reflection::Reflected => "reflected",
                Reflection::SendFailed => "send_failed",
                Reflection::NotAnswerable => "not_answerable",
            },
        })).collect::<Vec<_>>(),
        "linear_cursor": db.linear_cursor().map(|c| c.updated_at().millis()),
        "outbox": rt.outbox_len(),
        "status": status(&rt.status()),
    })
}

fn id(word: Option<&str>) -> Result<ItemId, String> {
    ItemId::parse(word.unwrap_or_default()).map_err(|e| e.to_string())
}

fn rest(words: &[&str]) -> String {
    words.join(" ")
}

fn run(rt: &mut Runtime, line: &str) -> Result<Value, String> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let exec = |rt: &mut Runtime, c: Command| -> Result<Value, String> {
        rt.execute(c, now())
            .map(|events| json!({"events": events.len()}))
            .map_err(|e: WorkflowError| format!("{e:?}"))
    };
    match words.as_slice() {
        ["snapshot"] => {
            rt.sync();
            Ok(snapshot(rt))
        }
        ["choose", item, action] => {
            let kind = kind_of(action).ok_or_else(|| format!("unknown action {action}"))?;
            exec(
                rt,
                Command::ChooseAction(ChooseActionCommand {
                    item_id: id(Some(item))?,
                    kind,
                }),
            )
        }
        ["accept", item] => exec(rt, Command::Accept(id(Some(item))?)),
        ["confirm"] => exec(rt, Command::AnswerConfirmation(ConfirmationAnswer::Proceed)),
        ["cancel"] => exec(rt, Command::AnswerConfirmation(ConfirmationAnswer::Cancel)),
        ["skip", item] => exec(rt, Command::Skip(id(Some(item))?)),
        ["undo"] => exec(rt, Command::Undo),
        ["answer", item, q, c] => {
            let q = q.parse().map_err(|_| "question index")?;
            let c = c.parse().map_err(|_| "choice index")?;
            rt.change(Change::AnswerQuestion(
                id(Some(item))?,
                q,
                QuestionAnswer::Pick(c),
            ));
            Ok(json!({}))
        }
        ["write", item, q, text @ ..] => {
            let q = q.parse().map_err(|_| "question index")?;
            rt.change(Change::AnswerQuestion(
                id(Some(item))?,
                q,
                QuestionAnswer::Write(rest(text)),
            ));
            Ok(json!({}))
        }
        ["draft", item, text @ ..] => {
            rt.change(Change::EditDraft(id(Some(item))?, rest(text)));
            Ok(json!({}))
        }
        ["retry-proposal", item] => {
            rt.request(Request::Propose(id(Some(item))?));
            Ok(json!({}))
        }
        ["remake", item, text @ ..] => {
            rt.request(Request::Remake(RemakeProposalCommand {
                item_id: id(Some(item))?,
                correction: rest(text),
            }));
            Ok(json!({}))
        }
        ["retry-reply", entry] => {
            let n: usize = entry.parse().map_err(|_| "entry number")?;
            let entry: EntryId = rt
                .db()
                .log()
                .iter()
                .map(|e| e.id())
                .find(|e| e.value() == n)
                .ok_or("no such entry")?;
            rt.request(Request::Reply(entry));
            Ok(json!({}))
        }
        ["poll"] => {
            rt.poll_linear();
            Ok(json!({}))
        }
        ["reconcile"] => {
            rt.reconcile();
            Ok(json!({}))
        }
        _ => Err(format!("unknown command: {line}")),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let flag = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let stdin = std::io::stdin();
    let mut lines = stdin.lock().lines();
    let first: Value = lines
        .next()
        .and_then(Result::ok)
        .and_then(|l| serde_json::from_str(&l).ok())
        .unwrap_or(Value::Null);
    let secrets = MemorySecrets::default();
    for (key, secret) in [
        ("anthropic", Secret::AnthropicApiKey),
        ("linear", Secret::LinearApiKey),
        ("hermes_webhook_secret", Secret::HermesWebhookSecret),
        ("slack", Secret::SlackUserToken),
    ] {
        if let Some(v) = first.get(key).and_then(Value::as_str) {
            let _ = kuvert_runtime::secrets::Secrets::set(&secrets, secret, v);
        }
    }
    let config = Config::from_env();
    let mut rt = match Runtime::start(config, Arc::new(secrets), None) {
        Ok(rt) => rt,
        Err(e) => {
            println!("{}", json!({"ok": false, "error": e.to_string()}));
            std::process::exit(1);
        }
    };
    if let Some(port) = flag("--webhook-port").and_then(|p| p.parse().ok()) {
        rt.set_webhook_port(port);
    }
    if let Some(hermes) = flag("--hermes") {
        rt.set_hermes(true, &hermes);
    }
    println!("{}", json!({"ok": true, "ready": true}));
    let mut out = std::io::stdout();
    for line in lines {
        let Ok(line) = line else { break };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if line == "quit" {
            break;
        }
        let reply = match run(&mut rt, line) {
            Ok(v) => json!({"ok": true, "result": v}),
            Err(e) => json!({"ok": false, "error": e}),
        };
        let _ = writeln!(out, "{reply}");
        let _ = out.flush();
    }
    rt.shutdown();
}
