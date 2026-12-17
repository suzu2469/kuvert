//! Client for the Hermes gateway's `hermes-gateway-v1` WebSocket.
//!
//! Connecting: `hermes gateway attach --json` prints the socket URL and a single-use ticket that
//! expires after 30 s, carried as the second WebSocket subprotocol. Run it again for every
//! connection. Dial from loopback with no `Origin` header and check that the server selected
//! `hermes-gateway-v1`.
//!
//! Frames: replies to our requests, `{"method": "event"}` notifications, and server→client
//! requests (`srq-…` ids: clarify batches, sudo, secret). kuvert never answers a server request
//! frame on this socket; it answers clarify batches with `clarify.lock` instead.
//!
//! kuvert connects for one answer and closes again: attach, `session.resume`, the answer,
//! `session.detach`. A held connection would keep a gateway that `attach --start` launched from
//! ever exiting on idle, and it gains nothing, since webhooks already say when to look. It never
//! sends `client.capabilities`: the terminal keeps its prompts either way, and declaring
//! `server_requests` would oblige kuvert to answer every server request (conformance scenarios I, J, K).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::sync::{Mutex, mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;

pub const PROTOCOL: &str = "hermes-gateway-v1";
const CALL_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, thiserror::Error)]
pub enum GatewayError {
    #[error("`hermes gateway attach` failed: {0}")]
    Attach(String),
    #[error("websocket: {0}")]
    Socket(String),
    #[error("the gateway selected subprotocol {0:?}, not {PROTOCOL}")]
    Protocol(Option<String>),
    #[error("{method} failed: {code} {message} {data}")]
    Remote {
        method: String,
        code: i64,
        message: String,
        /// Boxed: with serde_json's `preserve_order` (unified in from the app) a `Value` is large.
        data: Box<Value>,
    },
    #[error("{0} timed out")]
    Timeout(String),
    #[error("the connection closed")]
    Closed,
}

/// How to run the `hermes` command (an installed binary, or a wrapper around a checkout).
#[derive(Debug, Clone)]
pub struct HermesCommand {
    pub program: PathBuf,
    pub envs: Vec<(String, String)>,
}

#[derive(Debug, Clone, Copy)]
pub enum AttachMode {
    /// Attach to a running gateway; never start one.
    Discover,
    /// Start the gateway when none is running (a client's first launch).
    Start,
    /// Restart a gateway that is not ready (crashed, idle-exited, stopped).
    Recover,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AttachInfo {
    pub url: String,
    pub protocol: String,
    pub protocols: Vec<String>,
    #[serde(default)]
    pub endpoint: Value,
    #[serde(default)]
    pub client_code_sha: Option<String>,
}

pub async fn attach(hermes: &HermesCommand, mode: AttachMode) -> Result<AttachInfo, GatewayError> {
    let mut cmd = tokio::process::Command::new(&hermes.program);
    cmd.args(["gateway", "attach", "--json"]);
    match mode {
        AttachMode::Discover => {}
        AttachMode::Start => {
            cmd.arg("--start");
        }
        AttachMode::Recover => {
            cmd.arg("--recover");
        }
    }
    cmd.envs(hermes.envs.iter().map(|(k, v)| (k, v)));
    cmd.stdin(std::process::Stdio::null());
    let out = cmd
        .output()
        .await
        .map_err(|e| GatewayError::Attach(e.to_string()))?;
    let reply: Value = serde_json::from_slice(&out.stdout).map_err(|_| {
        GatewayError::Attach(String::from_utf8_lossy(&out.stderr).trim().to_owned())
    })?;
    if !out.status.success() || reply.get("url").is_none() {
        let message = reply
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("no gateway to attach");
        return Err(GatewayError::Attach(message.to_owned()));
    }
    serde_json::from_value(reply).map_err(|e| GatewayError::Attach(e.to_string()))
}

/// Appends every frame, in and out, to a JSONL file. Tickets never reach a frame.
#[derive(Clone)]
pub struct Recorder(Arc<Mutex<tokio::fs::File>>);

impl Recorder {
    pub async fn open(path: &std::path::Path) -> std::io::Result<Self> {
        let file = tokio::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .await?;
        Ok(Self(Arc::new(Mutex::new(file))))
    }

    async fn write(&self, dir: &str, frame: &Value) {
        let at = chrono::Utc::now().to_rfc3339();
        let mut line = serde_json::to_vec(&json!({"dir": dir, "at": at, "frame": frame})).unwrap();
        line.push(b'\n');
        let _ = self.0.lock().await.write_all(&line).await;
    }
}

#[derive(Debug, Clone)]
pub enum Incoming {
    Event {
        kind: String,
        payload: Value,
        raw: Value,
    },
    ServerRequest {
        id: String,
        method: String,
        params: Value,
    },
}

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Value>>>>;

pub struct Gateway {
    outbox: mpsc::Sender<Message>,
    pending: Pending,
    incoming: mpsc::UnboundedReceiver<Incoming>,
    next_id: AtomicU64,
    recorder: Option<Recorder>,
}

impl Gateway {
    pub async fn connect(
        info: &AttachInfo,
        recorder: Option<Recorder>,
    ) -> Result<Self, GatewayError> {
        let mut request = info
            .url
            .as_str()
            .into_client_request()
            .map_err(|e| GatewayError::Socket(e.to_string()))?;
        let protocols = HeaderValue::from_str(&info.protocols.join(", "))
            .map_err(|e| GatewayError::Socket(e.to_string()))?;
        request
            .headers_mut()
            .insert("Sec-WebSocket-Protocol", protocols);
        let (socket, response) = tokio_tungstenite::connect_async(request)
            .await
            .map_err(|e| GatewayError::Socket(e.to_string()))?;
        let selected = response
            .headers()
            .get("Sec-WebSocket-Protocol")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        if selected.as_deref() != Some(PROTOCOL) {
            return Err(GatewayError::Protocol(selected));
        }
        let (mut sink, mut stream) = socket.split();
        let (outbox, mut outbox_rx) = mpsc::channel::<Message>(64);
        tokio::spawn(async move {
            while let Some(message) = outbox_rx.recv().await {
                if sink.send(message).await.is_err() {
                    break;
                }
            }
            let _ = sink.close().await;
        });
        let pending: Pending = Arc::default();
        let (incoming_tx, incoming) = mpsc::unbounded_channel();
        let reader_pending = pending.clone();
        let reader_recorder = recorder.clone();
        tokio::spawn(async move {
            while let Some(Ok(message)) = stream.next().await {
                let Message::Text(text) = message else {
                    continue;
                };
                let Ok(frame) = serde_json::from_str::<Value>(text.as_str()) else {
                    continue;
                };
                if let Some(r) = &reader_recorder {
                    r.write("in", &frame).await;
                }
                route(frame, &reader_pending, &incoming_tx).await;
            }
            reader_pending.lock().await.clear();
        });
        Ok(Self {
            outbox,
            pending,
            incoming,
            next_id: AtomicU64::new(1),
            recorder,
        })
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value, GatewayError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id, tx);
        let frame = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        if let Some(r) = &self.recorder {
            r.write("out", &frame).await;
        }
        self.outbox
            .send(Message::text(frame.to_string()))
            .await
            .map_err(|_| GatewayError::Closed)?;
        let reply = tokio::time::timeout(CALL_TIMEOUT, rx)
            .await
            .map_err(|_| GatewayError::Timeout(method.to_owned()))?
            .map_err(|_| GatewayError::Closed)?;
        if let Some(error) = reply.get("error") {
            return Err(GatewayError::Remote {
                method: method.to_owned(),
                code: error.get("code").and_then(Value::as_i64).unwrap_or(0),
                message: error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                data: Box::new(error.get("data").cloned().unwrap_or(Value::Null)),
            });
        }
        Ok(reply.get("result").cloned().unwrap_or(Value::Null))
    }

    /// Reply to a server request frame with a JSON-RPC error. kuvert itself never does this (an
    /// error answers the request for every viewer); the conformance run uses it to show why.
    pub async fn call_raw_reply(&self, id: &str, error: Value) -> Result<(), GatewayError> {
        let frame = json!({"jsonrpc": "2.0", "id": id, "error": error});
        if let Some(r) = &self.recorder {
            r.write("out", &frame).await;
        }
        self.outbox
            .send(Message::text(frame.to_string()))
            .await
            .map_err(|_| GatewayError::Closed)
    }

    pub async fn next_incoming(&mut self, wait: Duration) -> Option<Incoming> {
        tokio::time::timeout(wait, self.incoming.recv())
            .await
            .ok()
            .flatten()
    }

    pub async fn close(self) {
        let _ = self.outbox.send(Message::Close(None)).await;
    }

    // ---- Typed calls kuvert uses -------------------------------------------------------------

    pub async fn active_sessions(&self) -> Result<Vec<ActiveSession>, GatewayError> {
        let result = self.call("session.active_list", json!({})).await?;
        Ok(
            serde_json::from_value(result.get("sessions").cloned().unwrap_or(json!([])))
                .unwrap_or_default(),
        )
    }

    /// Join a session as one more viewer. The terminal that started it stays attached.
    pub async fn resume(&self, session_id: &str) -> Result<Snapshot, GatewayError> {
        let result = self
            .call(
                "session.resume",
                json!({"session_id": session_id, "omit_messages": true}),
            )
            .await?;
        serde_json::from_value(result)
            .map_err(|e| GatewayError::Socket(format!("session.resume reply: {e}")))
    }

    pub async fn detach(
        &self,
        session_id: &str,
        subscription_id: &str,
    ) -> Result<Value, GatewayError> {
        self.call(
            "session.detach",
            json!({"session_id": session_id, "subscription_id": subscription_id}),
        )
        .await
    }

    pub async fn respond_approval(
        &self,
        session_id: &str,
        execution_generation: i64,
        prompt_id: &str,
        choice: &str,
    ) -> Result<Value, GatewayError> {
        self.call(
            "approval.respond",
            json!({"session_id": session_id, "execution_generation": execution_generation,
                                             "prompt_id": prompt_id, "choice": choice}),
        )
        .await
    }

    pub async fn respond_clarify(
        &self,
        session_id: &str,
        execution_generation: i64,
        prompt_id: &str,
        answer: &str,
    ) -> Result<Value, GatewayError> {
        self.call(
            "clarify.respond",
            json!({"session_id": session_id, "execution_generation": execution_generation,
                                            "prompt_id": prompt_id, "answer": answer}),
        )
        .await
    }

    pub async fn lock_clarify(
        &self,
        request_id: &str,
        question_id: &str,
        answer: &str,
    ) -> Result<Value, GatewayError> {
        self.call(
            "clarify.lock",
            json!({"request_id": request_id, "question_id": question_id, "answer": answer}),
        )
        .await
    }

    /// `input_id` makes the submit idempotent: a retry with the same id starts nothing new.
    pub async fn submit(
        &self,
        session_id: &str,
        input_id: &str,
        text: &str,
    ) -> Result<Value, GatewayError> {
        self.call(
            "prompt.submit",
            json!({"session_id": session_id, "input_id": input_id, "text": text}),
        )
        .await
    }

    pub async fn transcript_tail(
        &self,
        session_id: &str,
        limit: u32,
    ) -> Result<Value, GatewayError> {
        self.call(
            "session.transcript",
            json!({"session_id": session_id, "order": "latest", "limit": limit}),
        )
        .await
    }
}

async fn route(frame: Value, pending: &Pending, incoming: &mpsc::UnboundedSender<Incoming>) {
    match frame.get("method").and_then(Value::as_str) {
        Some("event") => {
            let params = frame.get("params").cloned().unwrap_or(Value::Null);
            let kind = params
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let payload = params.get("payload").cloned().unwrap_or(Value::Null);
            let _ = incoming.send(Incoming::Event {
                kind,
                payload,
                raw: frame,
            });
        }
        Some(method) => {
            let id = frame
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let params = frame.get("params").cloned().unwrap_or(Value::Null);
            let _ = incoming.send(Incoming::ServerRequest {
                id,
                method: method.to_owned(),
                params,
            });
        }
        None => {
            if let Some(id) = frame.get("id").and_then(Value::as_u64)
                && let Some(tx) = pending.lock().await.remove(&id)
            {
                let _ = tx.send(frame);
            }
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ActiveSession {
    pub id: String,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub preview: Option<String>,
    #[serde(default)]
    pub last_active: Option<f64>,
}

/// The parts of a `session.resume` reply kuvert reads.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Snapshot {
    pub session_id: String,
    pub subscription_id: String,
    #[serde(default)]
    pub running: bool,
    #[serde(default)]
    pub execution_generation: Option<i64>,
    /// Approvals and single clarify prompts still open (`approval.request` / `clarify.request`).
    #[serde(default)]
    pub prompts: Vec<Value>,
    /// Server request frames still open (clarify batches, sudo, secret), replayed for a viewer.
    #[serde(default)]
    pub open_requests: Vec<Value>,
}
