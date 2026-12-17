//! Command-line driver for the Hermes conformance run (`conformance/hermes/run.py`).
//!
//! Each subcommand attaches to the gateway, does one thing, and prints one JSON object:
//! `{"ok": true, "result": …}` or `{"ok": false, "error": "…", "data": …}`.
//! `listen` instead runs the webhook receiver and appends what it accepts to a JSONL file.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::Context;
use clap::{Parser, Subcommand};
use kuvert_hermes::gateway::{
    self, AttachMode, Gateway, GatewayError, HermesCommand, Incoming, Recorder,
};
use kuvert_hermes::{reconcile, webhook};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;

#[derive(Parser)]
struct Cli {
    /// The `hermes` program (an installed binary or a wrapper around a checkout).
    #[arg(long, default_value = "hermes", global = true)]
    hermes: PathBuf,
    /// Extra environment for `hermes`, as KEY=VALUE (HERMES_HOME, HOME, …).
    #[arg(long = "env", global = true)]
    envs: Vec<String>,
    /// Append every WebSocket frame to this JSONL file.
    #[arg(long, global = true)]
    frames: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Receive outbound webhooks on 127.0.0.1 and append accepted deliveries to a file.
    Listen {
        #[arg(long, default_value = "127.0.0.1:47811")]
        bind: String,
        #[arg(long, default_value = "KUVERT_HERMES_SECRET")]
        secret_env: String,
        #[arg(long)]
        out: PathBuf,
    },
    /// `hermes gateway attach --json`, without the ticket.
    Attach {
        #[arg(long)]
        start: bool,
    },
    /// List the open waits of every live session from the gateway alone.
    Reconcile,
    Approve {
        #[arg(long)]
        session: String,
        #[arg(long)]
        prompt_id: String,
        #[arg(long)]
        generation: i64,
        #[arg(long)]
        choice: String,
    },
    ClarifyLock {
        #[arg(long)]
        session: String,
        #[arg(long)]
        request_id: String,
        #[arg(long, default_value = "q0")]
        qid: String,
        #[arg(long)]
        answer: String,
    },
    Submit {
        #[arg(long)]
        session: String,
        #[arg(long)]
        input_id: String,
        #[arg(long)]
        text: String,
    },
    Transcript {
        #[arg(long)]
        session: String,
        #[arg(long, default_value_t = 5)]
        limit: u32,
    },
    /// One raw call; with --session, joined to that session first.
    Raw {
        #[arg(long)]
        session: Option<String>,
        #[arg(long)]
        method: String,
        #[arg(long, default_value = "{}")]
        params: String,
    },
    /// Stay connected (optionally joined to a session) and report what arrives.
    Hold {
        #[arg(long)]
        session: Option<String>,
        #[arg(long)]
        secs: u64,
        /// Send `client.capabilities {server_requests: true}` first.
        #[arg(long)]
        caps: bool,
        /// Answer every server request frame with JSON-RPC error -32601.
        #[arg(long)]
        refuse_requests: bool,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let mut envs = Vec::new();
    for kv in &cli.envs {
        let (k, v) = kv.split_once('=').context("--env takes KEY=VALUE")?;
        envs.push((k.to_owned(), v.to_owned()));
    }
    let hermes = HermesCommand {
        program: cli.hermes.clone(),
        envs,
    };
    let recorder = match &cli.frames {
        Some(p) => Some(Recorder::open(p).await?),
        None => None,
    };
    let outcome = match cli.command {
        Command::Listen {
            bind,
            secret_env,
            out,
        } => return listen(&bind, &secret_env, out).await,
        Command::Attach { start } => {
            let mode = if start {
                AttachMode::Start
            } else {
                AttachMode::Discover
            };
            gateway::attach(&hermes, mode).await.map(|a| {
                json!({"url": a.url, "protocol": a.protocol, "endpoint": a.endpoint, "client_code_sha": a.client_code_sha})
            })
        }
        command => run(&hermes, recorder, command).await,
    };
    let line = match outcome {
        Ok(result) => json!({"ok": true, "result": result}),
        Err(GatewayError::Remote {
            method,
            code,
            message,
            data,
        }) => {
            json!({"ok": false, "error": "remote", "method": method, "code": code, "message": message, "data": data})
        }
        Err(e) => json!({"ok": false, "error": e.to_string()}),
    };
    println!("{line}");
    Ok(())
}

async fn listen(bind: &str, secret_env: &str, out: PathBuf) -> anyhow::Result<()> {
    let secret = std::env::var(secret_env).with_context(|| format!("{secret_env} is not set"))?;
    let (tx, mut rx) = tokio::sync::mpsc::channel(256);
    let app = webhook::Receiver::new(secret.into_bytes(), tx).router();
    let listener = tokio::net::TcpListener::bind(bind).await?;
    eprintln!("listening on http://{bind}{}", webhook::PATH);
    tokio::spawn(async move { axum::serve(listener, app).await });
    let mut file = tokio::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&out)
        .await?;
    while let Some(received) = rx.recv().await {
        let line = json!({"received_at": chrono::Utc::now().to_rfc3339(), "signal": received.signal, "delivery": received.delivery});
        file.write_all(format!("{line}\n").as_bytes()).await?;
        file.flush().await?;
    }
    Ok(())
}

async fn connect(
    hermes: &HermesCommand,
    recorder: Option<Recorder>,
) -> Result<Gateway, GatewayError> {
    let info = gateway::attach(hermes, AttachMode::Discover).await?;
    Gateway::connect(&info, recorder).await
}

async fn run(
    hermes: &HermesCommand,
    recorder: Option<Recorder>,
    command: Command,
) -> Result<Value, GatewayError> {
    let mut gw = connect(hermes, recorder).await?;
    let result = match command {
        Command::Reconcile => serde_json::to_value(reconcile::open_waits(&gw).await?).unwrap(),
        Command::Approve {
            session,
            prompt_id,
            generation,
            choice,
        } => {
            joined(
                &gw,
                &session,
                gw.respond_approval(&session, generation, &prompt_id, &choice),
            )
            .await?
        }
        Command::ClarifyLock {
            session,
            request_id,
            qid,
            answer,
        } => joined(&gw, &session, gw.lock_clarify(&request_id, &qid, &answer)).await?,
        Command::Submit {
            session,
            input_id,
            text,
        } => joined(&gw, &session, gw.submit(&session, &input_id, &text)).await?,
        Command::Transcript { session, limit } => gw.transcript_tail(&session, limit).await?,
        Command::Raw {
            session,
            method,
            params,
        } => {
            let params: Value =
                serde_json::from_str(&params).map_err(|e| GatewayError::Socket(e.to_string()))?;
            match session {
                Some(s) => joined(&gw, &s, gw.call(&method, params)).await?,
                None => gw.call(&method, params).await?,
            }
        }
        Command::Hold {
            session,
            secs,
            caps,
            refuse_requests,
        } => hold(&mut gw, session, secs, caps, refuse_requests).await?,
        Command::Listen { .. } | Command::Attach { .. } => unreachable!(),
    };
    gw.close().await;
    Ok(result)
}

/// Join the session, run `action`, leave. Joining is what entitles a viewer to answer its prompts.
async fn joined(
    gw: &Gateway,
    session: &str,
    action: impl std::future::Future<Output = Result<Value, GatewayError>>,
) -> Result<Value, GatewayError> {
    let snapshot = gw.resume(session).await?;
    let result = action.await;
    let detached = gw
        .detach(&snapshot.session_id, &snapshot.subscription_id)
        .await;
    let value = result?;
    Ok(json!({"answer": value, "detach": detached.map_err(|e| e.to_string())}))
}

async fn hold(
    gw: &mut Gateway,
    session: Option<String>,
    secs: u64,
    caps: bool,
    refuse: bool,
) -> Result<Value, GatewayError> {
    let mut caps_reply = Value::Null;
    if caps {
        caps_reply = gw
            .call("client.capabilities", json!({"server_requests": true}))
            .await?;
    }
    let snapshot = match &session {
        Some(s) => Some(gw.resume(s).await?),
        None => None,
    };
    let deadline = Instant::now() + Duration::from_secs(secs);
    let mut events: Vec<String> = Vec::new();
    let mut requests: Vec<Value> = Vec::new();
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match gw.next_incoming(left).await {
            Some(Incoming::Event { kind, .. }) => events.push(kind),
            Some(Incoming::ServerRequest { id, method, params }) => {
                requests.push(json!({"id": id, "method": method, "params": params}));
                if refuse {
                    // Raw frame: a JSON-RPC error reply to the server's request id.
                    gw.call_raw_reply(
                        &id,
                        json!({"code": -32601, "message": "not implemented by kuvert"}),
                    )
                    .await?;
                }
            }
            None => break,
        }
    }
    if let (Some(s), Some(snap)) = (&session, &snapshot) {
        let _ = gw.detach(s, &snap.subscription_id).await;
    }
    events.retain(|k| k != "thinking.delta" && k != "message.delta");
    Ok(json!({"capabilities": caps_reply, "server_requests": requests, "events": events}))
}
