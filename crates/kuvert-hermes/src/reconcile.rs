//! Rebuild the open waits from the gateway alone.
//!
//! Outbound webhooks are best effort: one retry, then dropped, and nothing is queued while kuvert
//! is not listening. On start (and from time to time) kuvert asks the gateway instead: every live
//! session, joined for a moment as a viewer, lists the prompts still open.

use serde::Serialize;
use serde_json::{Map, Value};

use crate::gateway::{Gateway, GatewayError};
use crate::signal::{Prompt, Question};

#[derive(Debug, Clone, Serialize)]
pub struct OpenWait {
    pub session_id: String,
    pub prompt: Prompt,
}

#[derive(Debug, Clone, Serialize)]
pub struct Reconciled {
    pub waits: Vec<OpenWait>,
    /// Sessions that could not be read, with the reason. A partial answer is still useful.
    pub skipped: Vec<(String, String)>,
}

pub async fn open_waits(gateway: &Gateway) -> Result<Reconciled, GatewayError> {
    let mut waits = Vec::new();
    let mut skipped = Vec::new();
    for session in gateway.active_sessions().await? {
        let snapshot = match gateway.resume(&session.id).await {
            Ok(s) => s,
            Err(e) => {
                skipped.push((session.id.clone(), e.to_string()));
                continue;
            }
        };
        for p in &snapshot.prompts {
            if let Some(prompt) = from_snapshot_prompt(p) {
                waits.push(OpenWait {
                    session_id: session.id.clone(),
                    prompt,
                });
            }
        }
        for r in &snapshot.open_requests {
            if let Some(prompt) = from_open_request(r) {
                waits.push(OpenWait {
                    session_id: session.id.clone(),
                    prompt,
                });
            }
        }
        if let Err(e) = gateway
            .detach(&snapshot.session_id, &snapshot.subscription_id)
            .await
        {
            skipped.push((session.id.clone(), format!("detach: {e}")));
        }
    }
    Ok(Reconciled { waits, skipped })
}

fn s(map: &Map<String, Value>, key: &str) -> String {
    map.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn strings(map: &Map<String, Value>, key: &str) -> Vec<String> {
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

/// A `prompts[]` entry of `session.resume`: an `approval.request` / `clarify.request` still open.
pub fn from_snapshot_prompt(p: &Value) -> Option<Prompt> {
    let m = p.as_object()?;
    let generation = m.get("execution_generation")?.as_i64()?;
    let prompt_id = m.get("prompt_id")?.as_str()?.to_owned();
    match m.get("kind")?.as_str()? {
        "approval" => Some(Prompt::Approval {
            prompt_id,
            execution_generation: generation,
            command: s(m, "command"),
            description: s(m, "description"),
            choices: strings(m, "choices"),
        }),
        "clarify" => Some(Prompt::Clarify {
            prompt_id,
            execution_generation: generation,
            question: s(m, "question"),
            choices: strings(m, "choices"),
        }),
        kind => Some(Prompt::AnswerInTerminal {
            prompt_id,
            kind: kind.to_owned(),
        }),
    }
}

/// An `open_requests[]` entry: a server request frame (`{id, method, params}`) still open.
pub fn from_open_request(r: &Value) -> Option<Prompt> {
    let m = r.as_object()?;
    let id = m.get("id")?.as_str()?.to_owned();
    let method = m.get("method")?.as_str()?;
    match method {
        "clarify" => {
            let questions: Vec<Question> = m
                .get("params")
                .and_then(|p| p.get("questions"))
                .and_then(|q| serde_json::from_value(q.clone()).ok())
                .unwrap_or_default();
            Some(Prompt::ClarifyBatch {
                request_id: id,
                questions,
            })
        }
        "sudo" | "secret" | "vault.code" | "vault.unlock_prompt" | "vault.save_login" => {
            Some(Prompt::AnswerInTerminal {
                prompt_id: id,
                kind: method.to_owned(),
            })
        }
        // Window requests (theme, tour, preview, reads) are for a client app, not a person.
        _ => None,
    }
}
