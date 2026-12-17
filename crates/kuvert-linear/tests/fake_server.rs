//! The client against a local fake Linear: the request it sends, the pages it reads, and how each
//! failure maps to [`Error`]. Payloads under `tests/fixtures` are fictional but keep Linear's shapes.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use chrono::{DateTime, TimeZone, Utc};
use kuvert_linear::{Client, Error};
use serde_json::Value;

const KEY: &str = "lin_api_fictional0000000000000000";

struct Canned {
    status: u16,
    headers: Vec<(&'static str, String)>,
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

#[derive(Default)]
struct Fake {
    replies: Mutex<VecDeque<Canned>>,
    seen: Mutex<Vec<(HeaderMap, Value)>>,
}

async fn graphql(State(fake): State<Arc<Fake>>, headers: HeaderMap, body: String) -> Response {
    fake.seen
        .lock()
        .unwrap()
        .push((headers, serde_json::from_str(&body).unwrap()));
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
    let app = Router::new()
        .route("/graphql", post(graphql))
        .with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = Client::with_endpoint(KEY, format!("http://{addr}/graphql"), timeout).unwrap();
    (client, fake)
}

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

fn at(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

#[tokio::test]
async fn reads_every_page_newer_than_the_cursor() {
    let (client, fake) = serve(
        vec![
            canned(200, &fixture("notifications.page1.json")),
            canned(200, &fixture("notifications.page2.json")),
        ],
        Duration::from_secs(5),
    )
    .await;
    let since = at("2026-12-15T00:00:00Z");
    let all = client.notifications_since(Some(since)).await.unwrap();

    let seen = fake.seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    for (headers, body) in seen.iter() {
        assert_eq!(
            headers["authorization"], KEY,
            "a personal key goes in Authorization as is, no Bearer"
        );
        assert!(
            body["query"]
                .as_str()
                .unwrap()
                .trim_start()
                .starts_with("query ")
        );
        assert!(!body["query"].as_str().unwrap().contains("mutation"));
        assert_eq!(
            body["variables"]["filter"]["updatedAt"]["gt"],
            "2026-12-15T00:00:00.000Z"
        );
    }
    assert_eq!(seen[0].1["variables"]["after"], Value::Null);
    assert_eq!(seen[1].1["variables"]["after"], "cursor-page-2");

    assert_eq!(all.len(), 3);
    let comment = &all[0];
    assert_eq!(comment.kind, "issueNewComment");
    assert_eq!(comment.actor.as_deref(), Some("mika-dev"));
    assert_eq!(comment.read_at, None);
    let issue = comment.issue.as_ref().unwrap();
    assert_eq!(
        (
            issue.identifier.as_str(),
            issue.state.as_str(),
            issue.state_type.as_str()
        ),
        ("LUM-42", "In Review", "started")
    );
    assert!(
        comment
            .comment
            .as_ref()
            .unwrap()
            .body
            .starts_with("Could you check")
    );

    let assigned = &all[1];
    assert_eq!(assigned.archived_at, Some(at("2026-12-16T08:01:44.512Z")));
    assert!(assigned.read_at.is_some() && assigned.comment.is_none());

    let project = &all[2];
    assert_eq!(project.issue, None);
    assert_eq!(
        project.actor.as_deref(),
        Some("Lumen Release Bot"),
        "a bot's name stands in for a user"
    );
}

#[tokio::test]
async fn first_poll_sends_no_filter() {
    let (client, fake) = serve(
        vec![canned(200, &fixture("notifications.page2.json"))],
        Duration::from_secs(5),
    )
    .await;
    let page = client.notifications_page(None, None).await.unwrap();
    assert_eq!(page.next, None);
    assert_eq!(
        fake.seen.lock().unwrap()[0].1["variables"]["filter"],
        Value::Null
    );
}

async fn error_for(reply: Canned) -> Error {
    let (client, _) = serve(vec![reply], Duration::from_millis(300)).await;
    client.notifications_page(None, None).await.unwrap_err()
}

#[tokio::test]
async fn a_bad_key_is_unauthorized() {
    assert!(matches!(
        error_for(canned(401, "")).await,
        Error::Unauthorized
    ));
    // Linear also reports it as a GraphQL error with code AUTHENTICATION_ERROR.
    assert!(matches!(
        error_for(canned(400, &fixture("error.authentication.json"))).await,
        Error::Unauthorized
    ));
}

#[tokio::test]
async fn a_rate_limit_carries_when_to_retry() {
    let mut reply = canned(429, &fixture("error.ratelimited.json"));
    reply.headers = vec![
        ("retry-after", "42".into()),
        ("x-ratelimit-requests-reset", "1797465600000".into()),
    ];
    match error_for(reply).await {
        Error::RateLimited {
            retry_after,
            reset_at,
        } => {
            assert_eq!(retry_after, Some(Duration::from_secs(42)));
            assert_eq!(
                reset_at,
                Utc.timestamp_millis_opt(1_797_465_600_000).single()
            );
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn server_errors_timeouts_and_junk_are_told_apart() {
    assert!(matches!(
        error_for(canned(503, "upstream unavailable")).await,
        Error::Server { status: 503 }
    ));
    assert!(matches!(
        error_for(canned(500, "{}")).await,
        Error::Server { status: 500 }
    ));

    let mut slow = canned(200, &fixture("notifications.page2.json"));
    slow.delay = Duration::from_secs(3);
    assert!(matches!(error_for(slow).await, Error::Timeout));

    assert!(matches!(
        error_for(canned(200, "<html>maintenance</html>")).await,
        Error::Malformed(_)
    ));
    assert!(matches!(
        error_for(canned(200, r#"{"data": {"notifications": {}}}"#)).await,
        Error::Malformed(_)
    ));
}

#[tokio::test]
async fn a_graphql_error_is_a_refused_query() {
    match error_for(canned(200, &fixture("error.invalid-input.json"))).await {
        Error::Query {
            status: 200,
            code,
            message,
        } => {
            assert_eq!(code.as_deref(), Some("INVALID_INPUT"));
            assert_eq!(message, "Argument Validation Error");
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_repeated_cursor_stops_the_walk() {
    let page = fixture("notifications.page1.json");
    let (client, _) = serve(
        vec![canned(200, &page), canned(200, &page)],
        Duration::from_secs(5),
    )
    .await;
    assert!(matches!(
        client.notifications_since(None).await,
        Err(Error::Malformed(_))
    ));
}
