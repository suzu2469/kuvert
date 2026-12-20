//! One send per audit entry at a time (bug 2 of the third spec round).
//!
//! 再試行 races the 5 s automatic resend (B8) on one Hermes entry: the first automatic attempt
//! fails, the person presses 再試行 while the resend timer runs, and the resend fires while the
//! retry's reply is still on the wire. Before the fix both decided "send" outside the store
//! transaction, so the resend sent a second answer, Hermes refused it (`stale_generation`), and its
//! record overwrote 届いた with 答えられなかった. Now the decision and the claim on the entry are taken
//! in one transaction, so the resend sees the retry in flight and sends nothing.
//!
//! Hermes is faked: a script stands in for `hermes gateway attach --json` and points at a local
//! WebSocket server that answers the gateway's JSON-RPC.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use kuvert_core::command::{Command, Request};
use kuvert_core::domain::answer_confirmation::ConfirmationAnswer;
use kuvert_core::domain::choose_action::ChooseActionCommand;
use kuvert_core::domain::finalize_pending_action::FinalizeError;
use kuvert_core::domain::ingest_hermes::{HermesSignal, HermesWait, HermesWaitKind};
use kuvert_core::domain::queue::{ActionKind, Awaiting, HermesWaitRef, Notice, Reflection};
use kuvert_core::domain::simple_types::{ItemId, Timestamp, UntrustedText};
use kuvert_core::engine::Engine;
use kuvert_runtime::config::Config;
use kuvert_runtime::runtime::{HermesState, Runtime};
use kuvert_runtime::secrets::MemorySecrets;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{Request as WsRequest, Response};
use tokio_tungstenite::tungstenite::http::HeaderValue;

const PROTOCOL: &str = "hermes-gateway-v1";
/// How long the gateway holds the retry's `approval.respond` before accepting it.
const RETRY_HELD_FOR: Duration = Duration::from_secs(4);

/// The fake gateway: the 1st `approval.respond` fails (the automatic attempt), the 2nd is held and
/// accepted (再試行), any later one is refused as `stale_generation` (the prompt is answered).
async fn gateway(responds: Arc<AtomicUsize>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((tcp, _)) = listener.accept().await else {
                return;
            };
            let responds = responds.clone();
            tokio::spawn(async move {
                #[allow(clippy::result_large_err)]
                let callback = |_: &WsRequest, mut resp: Response| {
                    resp.headers_mut()
                        .insert("sec-websocket-protocol", HeaderValue::from_static(PROTOCOL));
                    Ok(resp)
                };
                let Ok(ws) = tokio_tungstenite::accept_hdr_async(tcp, callback).await else {
                    return;
                };
                let (sink, mut stream) = ws.split();
                let sink = Arc::new(tokio::sync::Mutex::new(sink));
                while let Some(Ok(Message::Text(text))) = stream.next().await {
                    let frame: Value = serde_json::from_str(text.as_str()).unwrap();
                    let id = frame["id"].clone();
                    let method = frame["method"].as_str().unwrap_or_default().to_owned();
                    let responds = responds.clone();
                    let sink = sink.clone();
                    tokio::spawn(async move {
                        let ok =
                            |result: Value| json!({"jsonrpc": "2.0", "id": id, "result": result});
                        let err = |code: i64, message: &str| json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}});
                        let reply = match method.as_str() {
                            "session.resume" => {
                                ok(json!({"session_id": "s1", "subscription_id": "sub-1"}))
                            }
                            "session.detach" => ok(json!({})),
                            "approval.respond" => match responds.fetch_add(1, Ordering::SeqCst) {
                                0 => err(5000, "gateway busy"),
                                1 => {
                                    tokio::time::sleep(RETRY_HELD_FOR).await;
                                    ok(json!({"status": "ok"}))
                                }
                                _ => err(4009, "stale_generation"),
                            },
                            _ => err(-32601, "method not found"),
                        };
                        let _ = sink
                            .lock()
                            .await
                            .send(Message::text(reply.to_string()))
                            .await;
                    });
                }
            });
        }
    });
    port
}

/// A stand-in for the `hermes` command: every call prints the attach answer.
fn fake_hermes(dir: &Path, port: u16) -> PathBuf {
    let attach = format!(
        r#"{{"url":"ws://127.0.0.1:{port}/","protocol":"{PROTOCOL}","protocols":["{PROTOCOL}"]}}"#
    );
    if cfg!(windows) {
        let path = dir.join("hermes.cmd");
        std::fs::write(&path, format!("@echo off\r\necho {attach}\r\n")).unwrap();
        path
    } else {
        let path = dir.join("hermes");
        std::fs::write(&path, format!("#!/bin/sh\necho '{attach}'\n")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        path
    }
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn now() -> Timestamp {
    Timestamp::from_millis(
        u64::try_from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis(),
        )
        .unwrap(),
    )
}

fn approval() -> HermesWait {
    HermesWait {
        item_id: ItemId::parse("p-approve").unwrap(),
        session_id: "s1".to_owned(),
        wait_ref: HermesWaitRef::Approval {
            prompt_id: "p-approve".to_owned(),
            generation: 1,
        },
        wait: HermesWaitKind::ApprovalWait {
            command: UntrustedText::new("ls"),
            description: UntrustedText::new("list"),
        },
        received_at: now(),
        notice: Notice {
            title: "承認".to_owned(),
            reason: String::new(),
            why: String::new(),
            who: String::new(),
            crumbs: Vec::new(),
            reference: "s1".to_owned(),
            url: None,
            props: Vec::new(),
            confirm: None,
        },
    }
}

/// Wait until `done` holds for the runtime's queue, or fail after `limit`.
fn wait_for(rt: &mut Runtime, limit: Duration, what: &str, done: impl Fn(&Runtime) -> bool) {
    let start = Instant::now();
    loop {
        rt.sync();
        if done(rt) {
            return;
        }
        assert!(
            start.elapsed() < limit,
            "timed out waiting for {what}: log {:?}, status {:?}",
            rt.db().log(),
            rt.status().hermes
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn reflection(rt: &Runtime) -> Option<Reflection> {
    rt.db().log().first().map(|e| e.reflection())
}

#[test]
fn a_retry_racing_the_automatic_resend_sends_once_and_keeps_delivered() {
    let responds = Arc::new(AtomicUsize::new(0));
    let server = tokio::runtime::Runtime::new().unwrap();
    let gateway_port = server.block_on(gateway(responds.clone()));
    let dir = std::env::temp_dir().join(format!(
        "kuvert-one-send-{}-{}",
        std::process::id(),
        now().millis()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let hermes = fake_hermes(&dir, gateway_port);
    let config = Config {
        sample: false,
        data_dir: dir.clone(),
        ..Config::from_env()
    };
    let mut rt = Runtime::start(config, Arc::new(MemorySecrets::with(&[])), None).unwrap();
    rt.set_webhook_port(free_port());
    rt.set_hermes(true, hermes.to_str().unwrap());
    wait_for(&mut rt, Duration::from_secs(20), "Hermes ready", |rt| {
        matches!(rt.status().hermes, HermesState::Ready { .. })
    });

    // An approval comes in; the person allows it and the grace period ends.
    let t = now();
    rt.execute(
        Command::IngestHermes(HermesSignal::WaitOpened(Box::new(approval()))),
        t,
    )
    .unwrap();
    rt.execute(
        Command::ChooseAction(ChooseActionCommand {
            item_id: ItemId::parse("p-approve").unwrap(),
            kind: ActionKind::Allow,
        }),
        t,
    )
    .unwrap();
    if !matches!(rt.db().awaiting(), Awaiting::NoDialog) {
        rt.execute(Command::AnswerConfirmation(ConfirmationAnswer::Proceed), t)
            .unwrap();
    }
    match rt.execute(Command::Finalize, t.plus_secs(60)) {
        Ok(_)
        | Err(kuvert_core::command::WorkflowError::Finalize(FinalizeError::NothingToFinalize)) => {}
        Err(e) => panic!("{e:?}"),
    }

    // The automatic attempt fails; the resend is due 5 s later.
    wait_for(
        &mut rt,
        Duration::from_secs(20),
        "the first attempt to fail",
        |rt| reflection(rt) == Some(Reflection::SendFailed),
    );
    let failed_at = Instant::now();
    // 再試行 while the resend timer runs; the gateway holds this reply past the resend.
    std::thread::sleep(Duration::from_millis(1500));
    let entry = rt.db().log()[0].id();
    rt.request(Request::Reply(entry));
    // Past the retry's held answer, the resend (5 s after the failure) and anything it sent.
    std::thread::sleep(Duration::from_secs(12).saturating_sub(failed_at.elapsed()));
    rt.sync();

    assert_eq!(
        reflection(&rt),
        Some(Reflection::Reflected),
        "届いた must stay 届いた"
    );
    assert_eq!(
        responds.load(Ordering::SeqCst),
        2,
        "one failed attempt and one delivered retry, no third answer"
    );
    rt.shutdown();
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}
