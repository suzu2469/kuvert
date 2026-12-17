//! kuvert's Claude API client: one Messages call that returns JSON matching a schema, and the
//! model list for settings.
//!
//! Structured output uses the documented JSON outputs mechanism, `output_config.format` with
//! `type: "json_schema"` (<https://platform.claude.com/docs/en/build-with-claude/structured-outputs>):
//! the reply's text block is JSON that matches the schema. Checking the value against kuvert's
//! own types is the caller's job; this crate returns it as a [`serde_json::Value`].

use std::time::Duration;

use chrono::{DateTime, Utc};
use reqwest::header::{HeaderMap, RETRY_AFTER};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const BASE_URL: &str = "https://api.anthropic.com";
/// `anthropic-version` (<https://platform.claude.com/docs/en/api/versioning>).
pub const API_VERSION: &str = "2026-10-21";
pub const DEFAULT_MODEL: &str = "claude-opus-5-5";
/// Generous: the first request with a new schema waits for its grammar to compile.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// 401 `authentication_error`.
    #[error("the Claude API rejected the API key: {message}")]
    Unauthorized { message: String },
    /// 400 `invalid_request_error` (also a schema too complex to compile, or a spend limit).
    #[error("the Claude API refused the request: {message}")]
    InvalidRequest { message: String },
    /// 429 `rate_limit_error`.
    #[error("Claude API rate limit reached: {message}")]
    RateLimited {
        retry_after: Option<Duration>,
        message: String,
    },
    /// 529 `overloaded_error`.
    #[error("the Claude API is overloaded: {message}")]
    Overloaded {
        retry_after: Option<Duration>,
        message: String,
    },
    /// 500 and other 5xx.
    #[error("Claude API server error (HTTP {status}): {message}")]
    Server { status: u16, message: String },
    /// Any other HTTP error (402 billing, 403 permission, 404 unknown model, 413 too large, …).
    #[error("Claude API error (HTTP {status}, {kind}): {message}")]
    Api {
        status: u16,
        kind: String,
        message: String,
    },
    #[error("the request to the Claude API timed out")]
    Timeout,
    #[error("could not reach the Claude API: {0}")]
    Network(String),
    /// A 200 whose body is not the documented shape, or whose text is not JSON.
    #[error("unexpected response from the Claude API: {0}")]
    Malformed(String),
    /// `stop_reason: "refusal"`: the output need not match the schema.
    #[error("Claude declined ({category:?}): {explanation:?}")]
    Refused {
        category: Option<String>,
        explanation: Option<String>,
    },
    /// Stopped before the JSON was complete (`max_tokens`, `model_context_window_exceeded`, …).
    #[error("Claude stopped early ({stop_reason})")]
    Incomplete { stop_reason: String },
    #[error("could not set up the HTTP client: {0}")]
    Setup(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Message {
    pub role: Role,
    pub content: String,
}

/// One Messages call whose reply must match `schema`. The last message must be the user's:
/// prefilling an assistant turn is incompatible with JSON outputs.
#[derive(Debug, Clone)]
pub struct StructuredRequest<'a> {
    pub model: &'a str,
    pub max_tokens: u32,
    pub system: Option<&'a str>,
    pub messages: &'a [Message],
    /// A JSON Schema within the documented subset (objects need `additionalProperties: false`).
    pub schema: &'a Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StructuredReply {
    /// The message id (`msg_…`).
    pub id: String,
    /// The model that answered.
    pub model: String,
    pub value: Value,
    pub usage: Usage,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    #[serde(default)]
    pub cache_creation_input_tokens: Option<u64>,
    #[serde(default)]
    pub cache_read_input_tokens: Option<u64>,
}

/// One entry of `GET /v1/models`, for the settings list.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Model {
    pub id: String,
    pub display_name: String,
    pub created_at: DateTime<Utc>,
}

/// The API key is never printed: `Client` does not implement `Debug`.
pub struct Client {
    http: reqwest::Client,
    base_url: String,
    api_key: String,
}

impl Client {
    pub fn new(api_key: impl Into<String>) -> Result<Self, Error> {
        Self::with_base_url(api_key, BASE_URL, DEFAULT_TIMEOUT)
    }

    /// Same client against another base URL (a local fake in tests).
    pub fn with_base_url(
        api_key: impl Into<String>,
        base_url: impl Into<String>,
        timeout: Duration,
    ) -> Result<Self, Error> {
        let http = reqwest::Client::builder()
            .timeout(timeout)
            .build()
            .map_err(|e| Error::Setup(e.to_string()))?;
        Ok(Self {
            http,
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            api_key: api_key.into(),
        })
    }

    /// `POST /v1/messages` with `output_config.format`, returning the reply's JSON.
    pub async fn structured(
        &self,
        request: &StructuredRequest<'_>,
    ) -> Result<StructuredReply, Error> {
        let mut body = json!({
            "model": request.model,
            "max_tokens": request.max_tokens,
            "messages": request.messages,
            "output_config": {"format": {"type": "json_schema", "schema": request.schema}},
        });
        if let Some(system) = request.system {
            body["system"] = json!(system);
        }
        let builder = self
            .http
            .post(format!("{}/v1/messages", self.base_url))
            .json(&body);
        let reply: MessageResponse = self.send(builder).await?;
        reply.into_structured()
    }

    /// `GET /v1/models`, every page, newest first.
    pub async fn models(&self) -> Result<Vec<Model>, Error> {
        let mut models = Vec::new();
        let mut after: Option<String> = None;
        loop {
            let mut builder = self
                .http
                .get(format!("{}/v1/models", self.base_url))
                .query(&[("limit", "1000")]);
            if let Some(after) = &after {
                builder = builder.query(&[("after_id", after.as_str())]);
            }
            let page: ModelPage = self.send(builder).await?;
            models.extend(page.data);
            match (page.has_more, page.last_id) {
                (true, Some(last)) if after.as_deref() != Some(last.as_str()) => after = Some(last),
                (true, _) => return Err(Error::Malformed("has_more without a new last_id".into())),
                (false, _) => return Ok(models),
            }
        }
    }

    async fn send<T: serde::de::DeserializeOwned>(
        &self,
        builder: reqwest::RequestBuilder,
    ) -> Result<T, Error> {
        let response = builder
            .header("x-api-key", &self.api_key)
            .header("anthropic-version", API_VERSION)
            .send()
            .await
            .map_err(transport)?;
        let status = response.status().as_u16();
        let headers = response.headers().clone();
        let bytes = response.bytes().await.map_err(transport)?;
        if !(200..300).contains(&status) {
            return Err(http_error(status, &headers, &bytes));
        }
        serde_json::from_slice(&bytes).map_err(|e| Error::Malformed(e.to_string()))
    }
}

fn transport(e: reqwest::Error) -> Error {
    if e.is_timeout() {
        Error::Timeout
    } else {
        Error::Network(e.to_string())
    }
}

/// The documented error shape: `{"type": "error", "error": {"type", "message"}, "request_id"}`.
fn http_error(status: u16, headers: &HeaderMap, body: &[u8]) -> Error {
    #[derive(Deserialize)]
    struct Envelope {
        error: Detail,
    }
    #[derive(Deserialize)]
    struct Detail {
        #[serde(rename = "type")]
        kind: String,
        message: String,
    }
    let (kind, message) = match serde_json::from_slice::<Envelope>(body) {
        Ok(e) => (e.error.kind, e.error.message),
        Err(_) => (
            String::new(),
            String::from_utf8_lossy(&body[..body.len().min(200)]).into_owned(),
        ),
    };
    let retry_after = headers
        .get(RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|s| s.is_finite() && *s >= 0.0)
        .map(Duration::from_secs_f64);
    match status {
        400 => Error::InvalidRequest { message },
        401 => Error::Unauthorized { message },
        429 => Error::RateLimited {
            retry_after,
            message,
        },
        529 => Error::Overloaded {
            retry_after,
            message,
        },
        500.. => Error::Server { status, message },
        _ => Error::Api {
            status,
            kind,
            message,
        },
    }
}

#[derive(Deserialize)]
struct MessageResponse {
    id: String,
    model: String,
    content: Vec<Value>,
    stop_reason: Option<String>,
    #[serde(default)]
    stop_details: Option<StopDetails>,
    usage: Usage,
}

#[derive(Deserialize)]
struct StopDetails {
    #[serde(default)]
    category: Option<String>,
    #[serde(default)]
    explanation: Option<String>,
}

impl MessageResponse {
    fn into_structured(self) -> Result<StructuredReply, Error> {
        match self.stop_reason.as_deref() {
            Some("end_turn") => {}
            Some("refusal") => {
                let details = self.stop_details.unwrap_or(StopDetails {
                    category: None,
                    explanation: None,
                });
                return Err(Error::Refused {
                    category: details.category,
                    explanation: details.explanation,
                });
            }
            Some(other) => {
                return Err(Error::Incomplete {
                    stop_reason: other.to_owned(),
                });
            }
            None => return Err(Error::Malformed("no stop_reason".into())),
        }
        // Thinking blocks may precede it; the JSON is the text.
        let text: String = self
            .content
            .iter()
            .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|block| block.get("text").and_then(Value::as_str))
            .collect();
        if text.is_empty() {
            return Err(Error::Malformed("no text block in the reply".into()));
        }
        let value = serde_json::from_str(&text)
            .map_err(|e| Error::Malformed(format!("the text is not JSON: {e}")))?;
        Ok(StructuredReply {
            id: self.id,
            model: self.model,
            value,
            usage: self.usage,
        })
    }
}

#[derive(Deserialize)]
struct ModelPage {
    data: Vec<Model>,
    has_more: bool,
    #[serde(default)]
    last_id: Option<String>,
}
