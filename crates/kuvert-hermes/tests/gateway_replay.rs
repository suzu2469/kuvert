//! The gateway client against a local WebSocket server that replays what a real Hermes sent
//! (conformance/hermes/fixtures/<version>/frames). Each step checks the frame kuvert sends has the
//! recorded method and parameter names, then answers with the recorded reply.

use std::fs;
use std::path::{Path, PathBuf};

use futures_util::{SinkExt, StreamExt};
use kuvert_hermes::gateway::{AttachInfo, Gateway, GatewayError, Incoming, PROTOCOL};
use serde_json::Value;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use tokio_tungstenite::tungstenite::http::HeaderValue;

fn versions() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/hermes/fixtures");
    let mut dirs: Vec<PathBuf> = fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    dirs
}

fn frame(version: &Path, name: &str) -> Value {
    let path = version.join("frames").join(format!("{name}.json"));
    serde_json::from_str(&fs::read_to_string(&path).unwrap())
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn keys(v: &Value) -> Vec<String> {
    let mut k: Vec<String> = v
        .as_object()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    k.sort();
    k
}

/// Serves one connection: answers each request with the next recorded exchange, and after the
/// first reply pushes `pushes` (events, server requests) as Hermes would.
async fn replay(script: Vec<Value>, pushes: Vec<Value>, select_protocol: bool) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        // The signature is tungstenite's handshake callback; its error type is not ours to shrink.
        #[allow(clippy::result_large_err)]
        let callback = |req: &Request, mut resp: Response| {
            let offered = req
                .headers()
                .get("sec-websocket-protocol")
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned();
            assert!(
                offered.split(", ").any(|p| p == PROTOCOL),
                "offered {offered}"
            );
            assert!(req.headers().get("origin").is_none(), "no Origin header");
            if select_protocol {
                resp.headers_mut()
                    .insert("sec-websocket-protocol", HeaderValue::from_static(PROTOCOL));
            }
            Ok(resp)
        };
        let mut ws = tokio_tungstenite::accept_hdr_async(tcp, callback)
            .await
            .unwrap();
        let mut pushes = Some(pushes);
        for exchange in script {
            let Some(Ok(Message::Text(text))) = ws.next().await else {
                return;
            };
            let sent: Value = serde_json::from_str(text.as_str()).unwrap();
            let recorded = &exchange["sent"];
            assert_eq!(sent["method"], recorded["method"]);
            assert_eq!(
                keys(&sent["params"]),
                keys(&recorded["params"]),
                "params of {}",
                sent["method"]
            );
            let mut reply = exchange["received"].clone();
            reply["id"] = sent["id"].clone();
            ws.send(Message::text(reply.to_string())).await.unwrap();
            for push in pushes.take().unwrap_or_default() {
                ws.send(Message::text(push.to_string())).await.unwrap();
            }
        }
        while let Some(Ok(message)) = ws.next().await {
            if message.is_close() {
                break;
            }
        }
    });
    url
}

fn attach_info(url: String) -> AttachInfo {
    AttachInfo {
        url,
        protocol: PROTOCOL.into(),
        protocols: vec![PROTOCOL.into(), "ticket.fictional".into()],
        endpoint: Value::Null,
        client_code_sha: None,
    }
}

#[tokio::test]
async fn answers_a_recorded_session_end_to_end() {
    for version in versions() {
        let v = version.display().to_string();
        let names = [
            "session.active_list.ok",
            "session.resume.with-approval",
            "approval.respond.stale_generation",
            "approval.respond.resolved",
            "approval.respond.already_resolved",
            "clarify.lock.expired",
            "prompt.submit.queued",
            "session.transcript.ok",
            "session.detach.ok",
        ];
        let script: Vec<Value> = names.iter().map(|n| frame(&version, n)).collect();
        let pushes = vec![
            frame(&version, "event.approval.settled")["received"].clone(),
            frame(&version, "server-request.clarify")["received"].clone(),
        ];
        let url = replay(script.clone(), pushes, true).await;
        let mut gw = Gateway::connect(&attach_info(url), None).await.expect(&v);

        gw.active_sessions().await.expect(&v);

        let resume = &script[1]["sent"]["params"];
        let snapshot = gw
            .resume(resume["session_id"].as_str().unwrap())
            .await
            .expect(&v);
        assert!(!snapshot.subscription_id.is_empty(), "{v}");
        assert!(
            snapshot.prompts.iter().any(|p| p["kind"] == "approval"),
            "{v}: {:?}",
            snapshot.prompts
        );

        let answer = |i: usize| script[i]["sent"]["params"].clone();
        let stale = answer(2);
        match gw
            .respond_approval(
                stale["session_id"].as_str().unwrap(),
                stale["execution_generation"].as_i64().unwrap(),
                stale["prompt_id"].as_str().unwrap(),
                stale["choice"].as_str().unwrap(),
            )
            .await
        {
            Err(GatewayError::Remote {
                method, code, data, ..
            }) => {
                assert_eq!((method.as_str(), code), ("approval.respond", 4001), "{v}");
                assert_eq!(data["reason"], "stale_generation", "{v}");
            }
            other => panic!("{v}: {other:?}"),
        }
        for (i, status) in [(3, "resolved"), (4, "already_resolved")] {
            let p = answer(i);
            let reply = gw
                .respond_approval(
                    p["session_id"].as_str().unwrap(),
                    p["execution_generation"].as_i64().unwrap(),
                    p["prompt_id"].as_str().unwrap(),
                    p["choice"].as_str().unwrap(),
                )
                .await
                .expect(&v);
            assert_eq!(reply["status"], status, "{v}");
        }

        let lock = answer(5);
        let reply = gw
            .lock_clarify(
                lock["request_id"].as_str().unwrap(),
                lock["question_id"].as_str().unwrap(),
                lock["answer"].as_str().unwrap(),
            )
            .await
            .expect(&v);
        assert_eq!(reply["status"], "expired", "{v}");

        let submit = answer(6);
        let reply = gw
            .submit(
                submit["session_id"].as_str().unwrap(),
                submit["input_id"].as_str().unwrap(),
                submit["text"].as_str().unwrap(),
            )
            .await
            .expect(&v);
        assert_eq!(reply["status"], "queued", "{v}");

        let transcript = answer(7);
        gw.transcript_tail(transcript["session_id"].as_str().unwrap(), 5)
            .await
            .expect(&v);
        gw.detach(&snapshot.session_id, &snapshot.subscription_id)
            .await
            .expect(&v);

        let mut incoming = Vec::new();
        while let Some(i) = gw
            .next_incoming(std::time::Duration::from_millis(200))
            .await
        {
            incoming.push(i);
        }
        assert!(
            incoming
                .iter()
                .any(|i| matches!(i, Incoming::Event { kind, .. } if kind == "approval.settled")),
            "{v}: {incoming:?}"
        );
        assert!(
            incoming
                .iter()
                .any(|i| matches!(i, Incoming::ServerRequest { id, method, .. }
                if method == "clarify" && id.starts_with("srq-"))),
            "{v}: {incoming:?}"
        );
        gw.close().await;
    }
}

#[tokio::test]
async fn a_gateway_that_does_not_pick_the_protocol_is_refused() {
    let url = replay(Vec::new(), Vec::new(), false).await;
    match Gateway::connect(&attach_info(url), None).await {
        // tungstenite already refuses a handshake that selects no offered subprotocol; the
        // client's own check covers a server that selects something else.
        Err(GatewayError::Protocol(_)) => {}
        Err(GatewayError::Socket(e)) if e.contains("SubProtocol") => {}
        Err(other) => panic!("{other:?}"),
        Ok(_) => panic!("connected without {PROTOCOL}"),
    }
}
