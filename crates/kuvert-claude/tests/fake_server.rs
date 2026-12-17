//! The client against a local fake Claude API: the request it sends, the replies it reads, and how
//! each failure maps to [`Error`]. Payloads under `tests/fixtures` are fictional but keep the
//! documented shapes.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use kuvert_claude::{API_VERSION, Client, DEFAULT_MODEL, Error, Message, Role, StructuredRequest};
use serde_json::{Value, json};

const KEY: &str = "fictional-test-key";

struct Canned {
    status: u16,
    headers: Vec<(&'static str, &'static str)>,
    body: String,
    delay: Duration,
}

fn canned(status: u16, body: &str) -> Canned {
    Canned {
        status,
        headers: Vec::new(),
        body: body.to_owned(),
        delay: Duration::ZERO,
    }
}

struct Seen {
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: String,
}

#[derive(Default)]
struct Fake {
    replies: Mutex<VecDeque<Canned>>,
    seen: Mutex<Vec<Seen>>,
}

async fn any(
    State(fake): State<Arc<Fake>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: String,
) -> Response {
    fake.seen.lock().unwrap().push(Seen {
        method,
        uri,
        headers,
        body,
    });
    let reply = fake
        .replies
        .lock()
        .unwrap()
        .pop_front()
        .expect("an unexpected request");
    tokio::time::sleep(reply.delay).await;
    let mut response = (StatusCode::from_u16(reply.status).unwrap(), reply.body).into_response();
    response
        .headers_mut()
        .insert("content-type", "application/json".parse().unwrap());
    for (k, v) in reply.headers {
        response.headers_mut().insert(k, v.parse().unwrap());
    }
    response
}

async fn serve(replies: Vec<Canned>, timeout: Duration) -> (Client, Arc<Fake>) {
    let fake = Arc::new(Fake {
        replies: Mutex::new(replies.into()),
        ..Fake::default()
    });
    let app = Router::new().fallback(any).with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (
        Client::with_base_url(KEY, format!("http://{addr}/"), timeout).unwrap(),
        fake,
    )
}

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "action": {"type": "string", "enum": ["reply", "skip"]},
            "body": {"type": "string"},
            "reason": {"type": "string"}
        },
        "required": ["action", "body", "reason"],
        "additionalProperties": false
    })
}

fn messages() -> Vec<Message> {
    vec![Message {
        role: Role::User,
        content: "LUM-42: mika-dev asked whether the fix covers legacy palettes.".into(),
    }]
}

async fn ask(client: &Client) -> Result<kuvert_claude::StructuredReply, Error> {
    let (schema, messages) = (schema(), messages());
    client
        .structured(&StructuredRequest {
            model: DEFAULT_MODEL,
            max_tokens: 1024,
            system: Some("Propose one action for the item."),
            messages: &messages,
            schema: &schema,
        })
        .await
}

#[tokio::test]
async fn sends_the_schema_in_output_config_and_returns_the_json() {
    let (client, fake) = serve(
        vec![canned(200, &fixture("messages.proposal.json"))],
        Duration::from_secs(5),
    )
    .await;
    let reply = ask(&client).await.unwrap();

    let seen = fake.seen.lock().unwrap();
    let request = &seen[0];
    assert_eq!(
        (request.method.as_str(), request.uri.path()),
        ("POST", "/v1/messages")
    );
    assert_eq!(request.headers["x-api-key"], KEY);
    assert_eq!(request.headers["anthropic-version"], API_VERSION);
    let body: Value = serde_json::from_str(&request.body).unwrap();
    assert_eq!(body["model"], "claude-opus-5-5");
    assert_eq!(body["max_tokens"], 1024);
    assert_eq!(body["system"], "Propose one action for the item.");
    assert_eq!(body["messages"][0]["role"], "user");
    assert_eq!(body["output_config"]["format"]["type"], "json_schema");
    assert_eq!(body["output_config"]["format"]["schema"], schema());
    assert!(
        body.get("output_format").is_none(),
        "the deprecated beta parameter is not sent"
    );

    assert_eq!(reply.model, "claude-opus-5-5");
    assert_eq!(reply.id, "msg_01FictionalProposal0000001");
    assert_eq!(reply.value["action"], "reply");
    assert!(
        reply.value["body"]
            .as_str()
            .unwrap()
            .contains("legacy palette")
    );
    assert_eq!(
        (reply.usage.input_tokens, reply.usage.output_tokens),
        (812, 64)
    );
}

#[tokio::test]
async fn a_refusal_or_a_cut_off_reply_is_not_returned_as_json() {
    let (client, _) = serve(
        vec![
            canned(200, &fixture("messages.refusal.json")),
            canned(200, &fixture("messages.max_tokens.json")),
        ],
        Duration::from_secs(5),
    )
    .await;
    match ask(&client).await.unwrap_err() {
        Error::Refused {
            category,
            explanation,
        } => {
            assert_eq!(category.as_deref(), Some("reasoning_extraction"));
            assert!(explanation.is_some());
        }
        other => panic!("{other:?}"),
    }
    assert!(
        matches!(ask(&client).await.unwrap_err(), Error::Incomplete { stop_reason } if stop_reason == "max_tokens")
    );
}

#[tokio::test]
async fn lists_every_page_of_models() {
    let (client, fake) = serve(
        vec![
            canned(200, &fixture("models.page1.json")),
            canned(200, &fixture("models.page2.json")),
        ],
        Duration::from_secs(5),
    )
    .await;
    let models = client.models().await.unwrap();
    let ids: Vec<_> = models.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "claude-opus-5-5",
            "claude-sonnet-5",
            "claude-haiku-4-5-20251001"
        ]
    );
    assert_eq!(models[0].display_name, "Claude Opus 5.5");

    let seen = fake.seen.lock().unwrap();
    assert_eq!(
        (seen[0].method.as_str(), seen[0].uri.path()),
        ("GET", "/v1/models")
    );
    assert_eq!(seen[0].headers["x-api-key"], KEY);
    assert!(!seen[0].uri.query().unwrap_or("").contains("after_id"));
    assert!(
        seen[1]
            .uri
            .query()
            .unwrap()
            .contains("after_id=claude-sonnet-5")
    );
}

async fn error_for(reply: Canned) -> Error {
    let (client, _) = serve(vec![reply], Duration::from_millis(300)).await;
    ask(&client).await.unwrap_err()
}

#[tokio::test]
async fn http_errors_map_to_their_kind() {
    assert!(matches!(
        error_for(canned(401, &fixture("error.authentication.json"))).await,
        Error::Unauthorized { message } if message == "invalid x-api-key"
    ));
    assert!(matches!(
        error_for(canned(400, &fixture("error.invalid_request.json"))).await,
        Error::InvalidRequest { message } if message.contains("too complex")
    ));
    assert!(matches!(
        error_for(canned(404, &fixture("error.not_found.json"))).await,
        Error::Api { status: 404, kind, .. } if kind == "not_found_error"
    ));
    assert!(matches!(
        error_for(canned(500, &fixture("error.api.json"))).await,
        Error::Server { status: 500, .. }
    ));
    assert!(matches!(
        error_for(canned(502, "<html>bad gateway</html>")).await,
        Error::Server { status: 502, .. }
    ));
}

#[tokio::test]
async fn rate_limits_and_overload_carry_retry_after() {
    let mut limited = canned(429, &fixture("error.rate_limit.json"));
    limited.headers = vec![("retry-after", "17")];
    assert!(matches!(
        error_for(limited).await,
        Error::RateLimited { retry_after: Some(d), .. } if d == Duration::from_secs(17)
    ));
    let mut overloaded = canned(529, &fixture("error.overloaded.json"));
    overloaded.headers = vec![("retry-after", "3")];
    assert!(matches!(
        error_for(overloaded).await,
        Error::Overloaded { retry_after: Some(d), .. } if d == Duration::from_secs(3)
    ));
    // A spend-cap 429 has no retry-after.
    assert!(matches!(
        error_for(canned(429, &fixture("error.rate_limit.json"))).await,
        Error::RateLimited {
            retry_after: None,
            ..
        }
    ));
}

#[tokio::test]
async fn timeouts_and_malformed_replies() {
    let mut slow = canned(200, &fixture("messages.proposal.json"));
    slow.delay = Duration::from_secs(3);
    assert!(matches!(error_for(slow).await, Error::Timeout));

    assert!(matches!(
        error_for(canned(200, "not json")).await,
        Error::Malformed(_)
    ));
    let not_json_text = json!({
        "id": "msg_x", "type": "message", "role": "assistant", "model": "claude-opus-5-5",
        "content": [{"type": "text", "text": "Sure! Here is the JSON"}],
        "stop_reason": "end_turn", "usage": {"input_tokens": 1, "output_tokens": 1}
    });
    assert!(matches!(
        error_for(canned(200, &not_json_text.to_string())).await,
        Error::Malformed(_)
    ));
}

#[tokio::test]
async fn a_thinking_block_before_the_text_is_skipped() {
    let reply = json!({
        "id": "msg_y", "type": "message", "role": "assistant", "model": "claude-opus-5-5",
        "content": [
            {"type": "thinking", "thinking": "The comment asks a yes/no question.", "signature": "sig"},
            {"type": "text", "text": "{\"action\":\"skip\",\"body\":\"\",\"reason\":\"FYI only\"}"}
        ],
        "stop_reason": "end_turn", "usage": {"input_tokens": 5, "output_tokens": 7}
    });
    let (client, _) = serve(
        vec![canned(200, &reply.to_string())],
        Duration::from_secs(5),
    )
    .await;
    assert_eq!(ask(&client).await.unwrap().value["action"], "skip");
}
