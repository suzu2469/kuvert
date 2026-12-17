//! What kuvert learns from one Hermes outbound-webhook delivery.
//!
//! Hermes posts a JSON body per hook event (`hooks.outbound` in `config.yaml`). Only the events
//! below turn into something for kuvert's queue; everything else is [`Signal::Ignored`].

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The body of one outbound-webhook POST, as Hermes sends it.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Delivery {
    pub hook_event_name: String,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub extra: Map<String, Value>,
    pub delivery_id: String,
    pub timestamp: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "signal", rename_all = "snake_case")]
pub enum Signal {
    /// Hermes is waiting for a person (`on_session_prompt`).
    PromptOpened {
        session_id: String,
        prompt: Prompt,
    },
    /// That wait ended, from any surface (`on_session_prompt_settled`).
    PromptSettled {
        session_id: String,
        prompt_id: String,
        reason: Option<String>,
    },
    /// A turn ended (`on_session_end`). Not sent for a turn the provider failed: see [`Signal::ApiError`].
    TurnEnded {
        session_id: String,
        outcome: TurnOutcome,
        exit_reason: Option<String>,
    },
    /// One provider call failed (`api_request_error`). A retried call can still succeed, so this is
    /// a hint to look at the session, not a verdict on the turn.
    ApiError {
        session_id: String,
        status_code: Option<i64>,
        reason: Option<String>,
    },
    Ignored {
        event: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Prompt {
    /// Answered with `approval.respond {session_id, execution_generation, prompt_id, choice}`.
    Approval {
        prompt_id: String,
        execution_generation: i64,
        command: String,
        description: String,
        choices: Vec<String>,
    },
    /// A clarify batch sent as a server request frame (`srq-…`). Answered one question at a time
    /// with `clarify.lock {request_id, question_id, answer}`.
    ClarifyBatch {
        request_id: String,
        questions: Vec<Question>,
    },
    /// A single clarify opened as a `clarify.request` event. Answered with `clarify.respond`.
    Clarify {
        prompt_id: String,
        execution_generation: i64,
        question: String,
        choices: Vec<String>,
    },
    /// sudo, secret, vault.*: kuvert only tells the user to answer in the terminal.
    AnswerInTerminal { prompt_id: String, kind: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Question {
    pub qid: String,
    pub question: String,
    #[serde(default)]
    pub choices: Vec<String>,
    #[serde(default)]
    pub multi_select: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnOutcome {
    Completed,
    Interrupted,
    Failed,
}

fn str_of(map: &Map<String, Value>, key: &str) -> Option<String> {
    map.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn strings_of(map: &Map<String, Value>, key: &str) -> Vec<String> {
    map.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

impl Delivery {
    pub fn signal(&self) -> Signal {
        let extra = &self.extra;
        let session_id = self.session_id.clone();
        match self.hook_event_name.as_str() {
            "on_session_prompt" => match prompt_of(extra) {
                Some(prompt) => Signal::PromptOpened { session_id, prompt },
                None => Signal::Ignored {
                    event: self.hook_event_name.clone(),
                },
            },
            "on_session_prompt_settled" => match str_of(extra, "prompt_id") {
                Some(prompt_id) => Signal::PromptSettled {
                    session_id,
                    prompt_id,
                    reason: str_of(extra, "reason"),
                },
                None => Signal::Ignored {
                    event: self.hook_event_name.clone(),
                },
            },
            "on_session_end" => {
                let flag = |k: &str| extra.get(k).and_then(Value::as_bool).unwrap_or(false);
                let outcome = if flag("interrupted") {
                    TurnOutcome::Interrupted
                } else if flag("failed") || !flag("completed") {
                    TurnOutcome::Failed
                } else {
                    TurnOutcome::Completed
                };
                Signal::TurnEnded {
                    session_id,
                    outcome,
                    exit_reason: str_of(extra, "turn_exit_reason"),
                }
            }
            "api_request_error" => Signal::ApiError {
                session_id,
                status_code: extra.get("status_code").and_then(Value::as_i64),
                reason: str_of(extra, "reason"),
            },
            other => Signal::Ignored {
                event: other.to_owned(),
            },
        }
    }
}

fn prompt_of(extra: &Map<String, Value>) -> Option<Prompt> {
    let kind = str_of(extra, "kind")?;
    let prompt_id = str_of(extra, "prompt_id")?;
    let generation = extra.get("execution_generation").and_then(Value::as_i64);
    let empty = Map::new();
    let params = extra
        .get("params")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    Some(match (kind.as_str(), generation) {
        ("approval", Some(execution_generation)) => Prompt::Approval {
            prompt_id,
            execution_generation,
            command: str_of(params, "command").unwrap_or_default(),
            description: str_of(params, "description").unwrap_or_default(),
            choices: strings_of(params, "choices"),
        },
        ("clarify", None) => Prompt::ClarifyBatch {
            request_id: prompt_id,
            questions: params
                .get("questions")
                .and_then(|q| serde_json::from_value(q.clone()).ok())
                .unwrap_or_default(),
        },
        ("clarify", Some(execution_generation)) => Prompt::Clarify {
            prompt_id,
            execution_generation,
            question: str_of(params, "question").unwrap_or_default(),
            choices: strings_of(params, "choices"),
        },
        _ => Prompt::AnswerInTerminal { prompt_id, kind },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn delivery(event: &str, extra: Value) -> Delivery {
        serde_json::from_value(serde_json::json!({
            "hook_event_name": event, "profile": "default", "session_id": "local-abc",
            "tool_name": null, "tool_input": null, "cwd": "/x", "extra": extra,
            "delivery_id": "d1", "timestamp": "2026-12-14T16:33:09.000000Z"
        }))
        .unwrap()
    }

    #[test]
    fn approval_prompt() {
        let d = delivery(
            "on_session_prompt",
            serde_json::json!({
            "kind": "approval", "prompt_id": "p1", "execution_generation": 1,
            "params": {"command": "rm -r -- /t", "description": "delete in root path",
                       "choices": ["once", "deny", "session", "always"], "timeout_s": 600}}),
        );
        assert_eq!(
            d.signal(),
            Signal::PromptOpened {
                session_id: "local-abc".into(),
                prompt: Prompt::Approval {
                    prompt_id: "p1".into(),
                    execution_generation: 1,
                    command: "rm -r -- /t".into(),
                    description: "delete in root path".into(),
                    choices: vec![
                        "once".into(),
                        "deny".into(),
                        "session".into(),
                        "always".into()
                    ],
                },
            }
        );
    }

    #[test]
    fn clarify_batch_prompt() {
        let d = delivery(
            "on_session_prompt",
            serde_json::json!({
            "kind": "clarify", "prompt_id": "srq-1", "execution_generation": null,
            "params": {"session_id": "local-abc", "questions": [
                {"qid": "q0", "question": "Which?", "choices": ["a", "b"], "multi_select": false}]}}),
        );
        let Signal::PromptOpened {
            prompt:
                Prompt::ClarifyBatch {
                    request_id,
                    questions,
                },
            ..
        } = d.signal()
        else {
            panic!("not a clarify batch");
        };
        assert_eq!(request_id, "srq-1");
        assert_eq!(questions[0].qid, "q0");
    }

    #[test]
    fn turn_outcomes() {
        let end = |c, i, f| {
            delivery(
                "on_session_end",
                serde_json::json!({"completed": c, "interrupted": i, "failed": f}),
            )
        };
        let outcome = |d: Delivery| match d.signal() {
            Signal::TurnEnded { outcome, .. } => outcome,
            s => panic!("{s:?}"),
        };
        assert_eq!(outcome(end(true, false, false)), TurnOutcome::Completed);
        assert_eq!(outcome(end(false, true, false)), TurnOutcome::Interrupted);
        assert_eq!(outcome(end(false, false, true)), TurnOutcome::Failed);
    }

    #[test]
    fn sudo_goes_to_terminal() {
        let d = delivery(
            "on_session_prompt",
            serde_json::json!({"kind": "sudo", "prompt_id": "srq-2", "execution_generation": null, "params": {}}),
        );
        assert!(matches!(
            d.signal(),
            Signal::PromptOpened {
                prompt: Prompt::AnswerInTerminal { .. },
                ..
            }
        ));
    }
}
