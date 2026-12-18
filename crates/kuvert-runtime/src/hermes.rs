//! Hermes (ingest-hermes's and apply-to-source's dependencies): webhook deliveries and the gateway's
//! open waits → the domain's `HermesSignal`; a `ReplyRequest` → one gateway call → `HermesAnswer`.
//!
//! Spec: docs/workflows/ingest-hermes.md ("腐敗防止層がすること", the wait table: item ids from the
//! wait ids, `always` and sudo/secret never offered) and apply-to-source.md (approval.respond,
//! clarify.lock per question, prompt.submit with the idempotency key as input_id).

use std::collections::BTreeSet;

use kuvert_core::domain::apply_to_source::{HermesAnswer, HermesReply, ReplyRequest};
use kuvert_core::domain::ingest_hermes::{HermesSignal, HermesWait, HermesWaitKind};
use kuvert_core::domain::queue::{HermesWaitRef, Notice, Question, SourceRef};
use kuvert_core::domain::simple_types::{ItemId, Timestamp, UntrustedText};
use kuvert_hermes::gateway::{AttachMode, Gateway, GatewayError, HermesCommand, attach};
use kuvert_hermes::reconcile::open_waits;
use kuvert_hermes::signal::{Delivery, Prompt, Signal, TurnOutcome};
use serde_json::Value;

/// The oldest Hermes kuvert works with (agreement B3).
pub const MIN_VERSION: (u64, u64, u64) = (1, 0, 0);

fn item(raw: &str) -> Option<ItemId> {
    ItemId::parse(&format!("hm-{raw}")).ok()
}

fn short(session_id: &str) -> String {
    let s = session_id.strip_prefix("local-").unwrap_or(session_id);
    s.chars().take(8).collect()
}

/// B4: the item headings.
const TITLE_APPROVAL: &str = "Hermes が実行の許可を求めています";
const TITLE_DONE: &str = "Hermes の作業が終わりました";
const TITLE_STOPPED: &str = "Hermes が止まりました";

fn title_questions(n: usize) -> String {
    format!("Hermes が質問しています（{n} 件）")
}

/// `why`, the line under the heading, is short data: the session. The wait's own text
/// (command, question, error, report) is untrusted and long, and the body shows it in full.
fn notice(title: String, reason: &str, session_id: &str, cwd: Option<&str>) -> Notice {
    Notice {
        title,
        reason: reason.to_owned(),
        why: format!("セッション {}", short(session_id)),
        who: "Hermes".to_owned(),
        crumbs: cwd.map(|c| vec![c.to_owned()]).unwrap_or_default(),
        reference: short(session_id),
        url: None,
        props: Vec::new(),
        confirm: None,
    }
}

fn question(prompt: &str, choices: &[String]) -> Question {
    if choices.is_empty() {
        Question::Free {
            prompt: prompt.to_owned(),
            text: String::new(),
        }
    } else {
        Question::Choice {
            prompt: prompt.to_owned(),
            // Hermes marks its first choice " (Recommended)"; the answer is the bare choice.
            choices: choices
                .iter()
                .map(|c| c.strip_suffix(" (Recommended)").unwrap_or(c).to_owned())
                .collect(),
            picked: None,
        }
    }
}

/// An open prompt → a wait. sudo/secret/vault prompts are answered in the terminal (B1): none.
pub fn wait_of(
    session_id: &str,
    prompt: &Prompt,
    now: Timestamp,
    cwd: Option<&str>,
) -> Option<HermesWait> {
    let (item_id, wait_ref, wait, reason, title) = match prompt {
        Prompt::Approval {
            prompt_id,
            execution_generation,
            command,
            description,
            ..
        } => (
            item(prompt_id)?,
            HermesWaitRef::Approval {
                prompt_id: prompt_id.clone(),
                generation: *execution_generation,
            },
            HermesWaitKind::ApprovalWait {
                command: UntrustedText::new(command.clone()),
                description: UntrustedText::new(description.clone()),
            },
            "承認待ち",
            TITLE_APPROVAL.to_owned(),
        ),
        Prompt::ClarifyBatch {
            request_id,
            questions,
        } => (
            item(request_id)?,
            HermesWaitRef::ClarifyBatch {
                request_id: request_id.clone(),
                qids: questions.iter().map(|q| q.qid.clone()).collect(),
            },
            HermesWaitKind::ClarifyWait {
                questions: questions
                    .iter()
                    .map(|q| question(&q.question, &q.choices))
                    .collect(),
            },
            "質問",
            title_questions(questions.len()),
        ),
        Prompt::Clarify {
            prompt_id,
            execution_generation,
            question: text,
            choices,
        } => (
            item(prompt_id)?,
            HermesWaitRef::Clarify {
                prompt_id: prompt_id.clone(),
                generation: *execution_generation,
            },
            HermesWaitKind::ClarifyWait {
                questions: vec![question(text, choices)],
            },
            "質問",
            title_questions(1),
        ),
        Prompt::AnswerInTerminal { .. } => return None,
    };
    Some(HermesWait {
        item_id,
        session_id: session_id.to_owned(),
        wait_ref,
        wait,
        received_at: now,
        notice: notice(title, reason, session_id, cwd),
    })
}

fn turn_wait(
    session_id: &str,
    turn_id: &str,
    kind: HermesWaitKind,
    now: Timestamp,
    cwd: Option<&str>,
) -> Option<HermesWait> {
    let (title, reason) = match &kind {
        HermesWaitKind::StoppedWait { .. } => (TITLE_STOPPED, "停止"),
        HermesWaitKind::TurnEndedWait { .. } => (TITLE_DONE, "完了報告"),
        HermesWaitKind::ApprovalWait { .. } | HermesWaitKind::ClarifyWait { .. } => {
            (TITLE_APPROVAL, "")
        }
    };
    Some(HermesWait {
        item_id: item(&format!("turn-{turn_id}"))?,
        session_id: session_id.to_owned(),
        wait_ref: HermesWaitRef::Turn {
            turn_id: turn_id.to_owned(),
        },
        wait: kind,
        received_at: now,
        notice: notice(title.to_owned(), reason, session_id, cwd),
    })
}

/// One webhook delivery → a signal for the domain. `last_report` is the session's latest
/// assistant text (from `post_llm_call`), the body of a completed turn's report.
pub fn signal_of(
    delivery: &Delivery,
    now: Timestamp,
    last_report: Option<&str>,
) -> Option<HermesSignal> {
    let cwd = delivery.cwd.as_deref();
    let turn_id = || {
        delivery
            .extra
            .get("turn_id")
            .and_then(Value::as_str)
            .map_or_else(|| delivery.delivery_id.clone(), str::to_owned)
    };
    let wait = match delivery.signal() {
        Signal::PromptOpened { session_id, prompt } => wait_of(&session_id, &prompt, now, cwd)?,
        Signal::PromptSettled { prompt_id, .. } => {
            return Some(HermesSignal::WaitSettled(item(&prompt_id)?));
        }
        Signal::TurnEnded {
            session_id,
            outcome,
            exit_reason,
        } => {
            let kind = match outcome {
                TurnOutcome::Completed => HermesWaitKind::TurnEndedWait {
                    report: UntrustedText::new(last_report.unwrap_or_default()),
                },
                TurnOutcome::Interrupted | TurnOutcome::Failed => HermesWaitKind::StoppedWait {
                    error: UntrustedText::new(exit_reason.unwrap_or_else(|| "interrupted".into())),
                },
            };
            turn_wait(&session_id, &turn_id(), kind, now, cwd)?
        }
        Signal::ApiError {
            session_id,
            status_code,
            reason,
        } => {
            let error = match (status_code, reason) {
                (Some(c), Some(r)) => format!("HTTP {c}: {r}"),
                (Some(c), None) => format!("HTTP {c}"),
                (None, Some(r)) => r,
                (None, None) => "api_request_error".to_owned(),
            };
            turn_wait(
                &session_id,
                &format!("err-{}", delivery.delivery_id),
                HermesWaitKind::StoppedWait {
                    error: UntrustedText::new(error),
                },
                now,
                cwd,
            )?
        }
        Signal::Ignored { .. } => return None,
    };
    Some(HermesSignal::WaitOpened(Box::new(wait)))
}

/// `post_llm_call`'s assistant text, kept as the next completed turn's report.
pub fn report_of(delivery: &Delivery) -> Option<String> {
    if delivery.hook_event_name != "post_llm_call" {
        return None;
    }
    delivery
        .extra
        .get("assistant_response")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

/// The `hermes` version in `hermes --version` output (`v1.2.3` or `1.2.3`).
pub fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    text.split(|c: char| c.is_whitespace() || c == '(' || c == ',')
        .map(|w| w.trim_start_matches('v'))
        .find_map(|w| {
            let mut parts = w.split('.');
            let a = parts.next()?.parse().ok()?;
            let b = parts.next()?.parse().ok()?;
            let c: String = parts
                .next()?
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            Some((a, b, c.parse().ok()?))
        })
}

/// `hermes --version`.
pub async fn version(command: &HermesCommand) -> Result<String, String> {
    let out = tokio::process::Command::new(&command.program)
        .arg("--version")
        .envs(command.envs.iter().map(|(k, v)| (k, v)))
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .map_err(|e| e.to_string())?;
    // The first line names the version; the rest is install details.
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .to_owned())
}

/// The gateway connection, opened when needed and dropped on a transport error.
pub struct Link {
    command: HermesCommand,
    gateway: Option<Gateway>,
}

impl Link {
    pub fn new(command: HermesCommand) -> Link {
        Link {
            command,
            gateway: None,
        }
    }

    async fn gateway(&mut self) -> Result<&mut Gateway, GatewayError> {
        if self.gateway.is_none() {
            let info = attach(&self.command, AttachMode::Discover).await?;
            self.gateway = Some(Gateway::connect(&info, None).await?);
        }
        match self.gateway.as_mut() {
            Some(g) => {
                // Nothing subscribes to events; drop whatever the gateway pushed.
                while g.next_incoming(std::time::Duration::ZERO).await.is_some() {}
                Ok(g)
            }
            None => Err(GatewayError::Closed),
        }
    }

    fn on_error(&mut self, e: &GatewayError) {
        if !matches!(e, GatewayError::Remote { .. }) {
            self.gateway = None;
        }
    }

    /// Send one reply (one attempt).
    pub async fn send(&mut self, request: &ReplyRequest) -> HermesAnswer {
        let result = match self.gateway().await {
            Ok(g) => send_on(g, request).await,
            Err(e) => Err(e),
        };
        match result {
            Ok(answer) => answer,
            Err(e) => {
                self.on_error(&e);
                answer_of_error(&e)
            }
        }
    }

    /// The open approvals and questions in every active session, and whether the list is whole
    /// (no session failed to read).
    pub async fn open(&mut self, now: Timestamp) -> Result<(Vec<HermesWait>, bool), GatewayError> {
        let result = match self.gateway().await {
            Ok(g) => open_waits(g).await,
            Err(e) => Err(e),
        };
        match result {
            Ok(r) => Ok((
                r.waits
                    .iter()
                    .filter_map(|w| wait_of(&w.session_id, &w.prompt, now, None))
                    .collect(),
                r.skipped.is_empty(),
            )),
            Err(e) => {
                self.on_error(&e);
                Err(e)
            }
        }
    }
}

/// The waits a reconcile found, as the two signals the domain takes.
pub fn reconcile_signals(waits: Vec<HermesWait>, whole: bool) -> Vec<HermesSignal> {
    let ids: BTreeSet<ItemId> = waits.iter().map(|w| w.item_id.clone()).collect();
    let mut out: Vec<HermesSignal> = waits
        .into_iter()
        .map(|w| HermesSignal::WaitOpened(Box::new(w)))
        .collect();
    if whole {
        out.push(HermesSignal::OpenWaitsListed(ids));
    }
    out
}

/// A refusal about the wait itself (stale generation, unknown or settled prompt) means it is no
/// longer answerable; anything else is a failed send, retried.
fn answer_of_error(e: &GatewayError) -> HermesAnswer {
    match e {
        GatewayError::Remote { code, .. } if (4000..5000).contains(code) => {
            HermesAnswer::HermesAlreadyResolved
        }
        GatewayError::Remote { .. }
        | GatewayError::Attach(_)
        | GatewayError::Socket(_)
        | GatewayError::Protocol(_)
        | GatewayError::Timeout(_)
        | GatewayError::Closed => HermesAnswer::HermesUnreachable,
    }
}

fn status(v: &Value) -> &str {
    v.get("status").and_then(Value::as_str).unwrap_or_default()
}

/// A reply is sent as one more viewer of the session: resume → answer → detach (the terminal
/// that started the session stays attached).
async fn send_on(g: &Gateway, request: &ReplyRequest) -> Result<HermesAnswer, GatewayError> {
    let SourceRef::Hermes { session_id, wait } = request.source_ref() else {
        return Ok(HermesAnswer::HermesAlreadyResolved);
    };
    let snapshot = g.resume(session_id).await?;
    let result = answer_in(g, session_id, wait, request).await;
    let _ = g
        .detach(&snapshot.session_id, &snapshot.subscription_id)
        .await;
    result
}

async fn answer_in(
    g: &Gateway,
    session_id: &str,
    wait: &HermesWaitRef,
    request: &ReplyRequest,
) -> Result<HermesAnswer, GatewayError> {
    match (request.reply(), wait) {
        (
            HermesReply::ApprovalReply(choice),
            HermesWaitRef::Approval {
                prompt_id,
                generation,
            },
        ) => {
            let v = g
                .respond_approval(session_id, *generation, prompt_id, choice.wire())
                .await?;
            Ok(match status(&v) {
                "already_resolved" => HermesAnswer::HermesAlreadyResolved,
                _ => HermesAnswer::HermesAccepted,
            })
        }
        (HermesReply::ClarifyReply(answers), HermesWaitRef::ClarifyBatch { request_id, qids }) => {
            let mut accepted = false;
            for (index, answer) in answers.answers() {
                let Some(qid) = qids.get(*index) else {
                    continue;
                };
                let v = g.lock_clarify(request_id, qid, answer).await?;
                match status(&v) {
                    "expired" if !accepted => return Ok(HermesAnswer::HermesAlreadyResolved),
                    _ => accepted = true,
                }
            }
            Ok(HermesAnswer::HermesAccepted)
        }
        (
            HermesReply::ClarifyReply(answers),
            HermesWaitRef::Clarify {
                prompt_id,
                generation,
            },
        ) => {
            let answer = answers.get(0).unwrap_or_default();
            let v = g
                .respond_clarify(session_id, *generation, prompt_id, answer)
                .await?;
            Ok(match status(&v) {
                "already_resolved" | "expired" => HermesAnswer::HermesAlreadyResolved,
                _ => HermesAnswer::HermesAccepted,
            })
        }
        (HermesReply::PromptReply(text), HermesWaitRef::Turn { .. }) => {
            g.submit(session_id, request.key().as_str(), text.as_str())
                .await?;
            Ok(HermesAnswer::HermesAccepted)
        }
        (
            HermesReply::ApprovalReply(_)
            | HermesReply::ClarifyReply(_)
            | HermesReply::PromptReply(_),
            HermesWaitRef::Approval { .. }
            | HermesWaitRef::ClarifyBatch { .. }
            | HermesWaitRef::Clarify { .. }
            | HermesWaitRef::Turn { .. },
        ) => Ok(HermesAnswer::HermesAlreadyResolved),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Delivery {
        let path = format!(
            "{}/../../conformance/hermes/fixtures/v1.0.0/webhooks/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let text = std::fs::read_to_string(path).unwrap();
        // Fixture files hold one or more {"delivery": …} objects, one after another.
        let first: Value = serde_json::Deserializer::from_str(&text)
            .into_iter::<Value>()
            .next()
            .unwrap()
            .unwrap();
        serde_json::from_value(first["delivery"].clone()).unwrap()
    }

    #[test]
    fn a_recorded_approval_becomes_a_destructive_wait() {
        let Some(HermesSignal::WaitOpened(w)) = signal_of(
            &fixture("on_session_prompt.approval"),
            Timestamp::from_secs(1),
            None,
        ) else {
            panic!("opened");
        };
        assert!(w.item_id.as_str().starts_with("hm-"));
        assert!(matches!(w.wait_ref, HermesWaitRef::Approval { .. }));
        assert!(matches!(w.wait, HermesWaitKind::ApprovalWait { .. }));
    }

    #[test]
    fn a_recorded_clarify_becomes_questions() {
        let Some(HermesSignal::WaitOpened(w)) = signal_of(
            &fixture("on_session_prompt.clarify"),
            Timestamp::from_secs(1),
            None,
        ) else {
            panic!("opened");
        };
        let HermesWaitKind::ClarifyWait { questions } = &w.wait else {
            panic!("clarify");
        };
        assert!(!questions.is_empty());
    }

    #[test]
    fn a_settle_names_the_same_item_as_the_open() {
        let opened = signal_of(
            &fixture("on_session_prompt.approval"),
            Timestamp::from_secs(1),
            None,
        );
        let settled = signal_of(
            &fixture("on_session_prompt_settled.resolved"),
            Timestamp::from_secs(2),
            None,
        );
        let (Some(HermesSignal::WaitOpened(w)), Some(HermesSignal::WaitSettled(id))) =
            (opened, settled)
        else {
            panic!("opened and settled");
        };
        assert!(id.as_str().starts_with("hm-"));
        assert_ne!(w.item_id.as_str(), "hm-");
    }

    #[test]
    fn turns_end_as_reports_or_stops() {
        let done = signal_of(
            &fixture("on_session_end.completed"),
            Timestamp::from_secs(1),
            Some("done"),
        );
        let Some(HermesSignal::WaitOpened(w)) = done else {
            panic!("opened");
        };
        assert!(matches!(w.wait, HermesWaitKind::TurnEndedWait { .. }));
        let stopped = signal_of(
            &fixture("on_session_end.interrupted"),
            Timestamp::from_secs(1),
            None,
        );
        let Some(HermesSignal::WaitOpened(w)) = stopped else {
            panic!("opened");
        };
        assert!(matches!(w.wait, HermesWaitKind::StoppedWait { .. }));
        assert!(report_of(&fixture("post_llm_call")).is_some());
    }

    #[test]
    fn the_line_under_the_heading_is_the_session_not_the_report() {
        let report = "## 変更の概要\n\n- 正規化を追加\n- 書き出しを分けた";
        let Some(HermesSignal::WaitOpened(w)) = signal_of(
            &fixture("on_session_end.completed"),
            Timestamp::from_secs(1),
            Some(report),
        ) else {
            panic!("opened");
        };
        let why = &w.notice.why;
        assert!(why.starts_with("セッション "), "{why}");
        assert!(!why.contains('\n') && !why.contains('#'), "{why}");
        let HermesWaitKind::TurnEndedWait { report: body } = &w.wait else {
            panic!("a report");
        };
        assert_eq!(
            body.for_display(),
            report,
            "the body keeps the whole report"
        );
    }

    #[test]
    fn versions_are_read() {
        assert_eq!(parse_version("Hermes Agent v1.0.0"), Some((1, 0, 0)));
        assert_eq!(parse_version("hermes 0.9.12 (abc)"), Some((0, 9, 12)));
        assert_eq!(parse_version("nothing"), None);
    }

    #[test]
    fn refusals_about_the_wait_are_already_resolved() {
        let stale = GatewayError::Remote {
            method: "approval.respond".into(),
            code: 4001,
            message: "stale_generation".into(),
            data: Box::new(Value::Null),
        };
        assert_eq!(answer_of_error(&stale), HermesAnswer::HermesAlreadyResolved);
        assert_eq!(
            answer_of_error(&GatewayError::Closed),
            HermesAnswer::HermesUnreachable
        );
    }
}
