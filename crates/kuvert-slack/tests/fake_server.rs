//! The client against a local fake Slack: the request each method sends (verb, path, arguments,
//! encoding, bearer token), the DTOs it reads back, cursor paging, and how each failure maps to
//! [`Error`]. Payloads under `tests/fixtures` are fictional but keep Slack's shapes.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use kuvert_slack::{
    AuthInfo, Client, Conversation, ConversationType, Error, Message, Posted, Reaction, User,
};

const TOKEN: &str = "xoxp-0000-fictional-token";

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

fn ok(fixture_name: &str) -> Canned {
    canned(200, &fixture(fixture_name))
}

fn refused(code: &str) -> Canned {
    canned(200, &format!(r#"{{"ok": false, "error": "{code}"}}"#))
}

/// One request as the fake received it, with the query string and a form body decoded.
struct Seen {
    method: Method,
    path: String,
    authorization: Option<String>,
    content_type: Option<String>,
    query: BTreeMap<String, String>,
    form: BTreeMap<String, String>,
    body: String,
}

#[derive(Default)]
struct Fake {
    replies: Mutex<VecDeque<Canned>>,
    seen: Mutex<Vec<Seen>>,
}

fn decode(query: &str) -> BTreeMap<String, String> {
    let uri: Uri = format!("/?{query}").parse().unwrap();
    Query::<Vec<(String, String)>>::try_from_uri(&uri)
        .unwrap()
        .0
        .into_iter()
        .collect()
}

async fn slack(
    State(fake): State<Arc<Fake>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: String,
) -> Response {
    let header = |name: &str| headers.get(name).map(|v| v.to_str().unwrap().to_owned());
    fake.seen.lock().unwrap().push(Seen {
        method,
        path: uri.path().to_owned(),
        authorization: header("authorization"),
        content_type: header("content-type"),
        query: decode(uri.query().unwrap_or_default()),
        form: decode(&body),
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

async fn serve_with(replies: Vec<Canned>, timeout: Duration) -> (Client, Arc<Fake>) {
    let fake = Arc::new(Fake {
        replies: Mutex::new(replies.into()),
        ..Fake::default()
    });
    let app = Router::new().fallback(slack).with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = Client::with_endpoint(TOKEN, format!("http://{addr}/api/"), timeout).unwrap();
    (client, fake)
}

async fn serve(replies: Vec<Canned>) -> (Client, Arc<Fake>) {
    serve_with(replies, Duration::from_secs(5)).await
}

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

fn args(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn assert_bearer_only(seen: &Seen) {
    assert_eq!(
        seen.authorization.as_deref(),
        Some(format!("Bearer {TOKEN}").as_str()),
        "the token goes in Authorization: Bearer"
    );
    for (k, v) in seen.query.iter().chain(seen.form.iter()) {
        assert_ne!(k, "token", "the token is never an argument");
        assert!(!v.contains(TOKEN), "the token is never an argument");
    }
}

/// A method Slack documents as GET: arguments in the query string, no body.
fn assert_get(seen: &Seen, method: &str, expected: &[(&str, &str)]) {
    assert_eq!(seen.method, Method::GET, "{method}");
    assert_eq!(seen.path, format!("/api/{method}"));
    assert_eq!(seen.query, args(expected), "{method} arguments");
    assert_eq!(seen.body, "", "{method} sends no body");
    assert_bearer_only(seen);
}

/// A method Slack documents as POST: arguments as an application/x-www-form-urlencoded body.
fn assert_post(seen: &Seen, method: &str, expected: &[(&str, &str)]) {
    assert_eq!(seen.method, Method::POST, "{method}");
    assert_eq!(seen.path, format!("/api/{method}"));
    assert_eq!(
        seen.content_type.as_deref(),
        Some("application/x-www-form-urlencoded"),
        "{method} encoding"
    );
    assert_eq!(seen.form, args(expected), "{method} arguments");
    assert!(seen.query.is_empty(), "{method} sends no query string");
    assert_bearer_only(seen);
}

#[tokio::test]
async fn auth_test_says_who_the_token_is() {
    let (client, fake) = serve(vec![ok("auth.test.json")]).await;
    let info = client.auth_test().await.unwrap();
    assert_eq!(
        info,
        AuthInfo {
            user_id: "U0EXAMPLE1".into(),
            team_id: "T0EXAMPLE1".into(),
            team: "Example Co".into(),
            url: "https://example-co.slack.com/".into(),
        }
    );
    assert_post(&fake.seen.lock().unwrap()[0], "auth.test", &[]);
}

#[tokio::test]
async fn search_reads_matches_and_their_threads() {
    let (client, fake) = serve(vec![ok("search.messages.json")]).await;
    let page = client
        .search_messages("to:me after:2026-12-01", 1)
        .await
        .unwrap();
    assert_get(
        &fake.seen.lock().unwrap()[0],
        "search.messages",
        &[
            ("query", "to:me after:2026-12-01"),
            ("page", "1"),
            ("count", "100"),
            ("sort", "timestamp"),
            ("sort_dir", "desc"),
        ],
    );
    assert_eq!((page.page, page.pages, page.total), (1, 1, 3));
    assert_eq!(page.matches.len(), 3);

    let top = &page.matches[0];
    assert_eq!(top.channel.id, "C0EXAMPLE1");
    assert!(top.channel.is_channel && !top.channel.is_im && !top.channel.is_private);
    assert_eq!(top.ts, "1797412800.000100");
    assert_eq!(top.thread_ts, None, "a permalink without thread_ts");
    assert_eq!(top.user.as_deref(), Some("U0EXAMPLE2"));
    assert_eq!(
        top.text, "<@U0EXAMPLE1> can you approve the notes? build &lt;42&gt; &amp; tag :tada:",
        "text stays exactly as Slack sent it"
    );

    let reply = &page.matches[1];
    assert_eq!(reply.thread_ts.as_deref(), Some("1797412800.000100"));
    assert!(reply.permalink.ends_with("&cid=C0EXAMPLE1"));
    assert!(
        !reply.channel.is_group,
        "a kind flag Slack leaves out is false"
    );

    let dm = &page.matches[2];
    assert_eq!(dm.channel.id, "D0EXAMPLE1");
    assert!(dm.channel.is_im && dm.channel.is_private);
    assert_eq!(dm.channel.name, "U0EXAMPLE2");
    assert_eq!(dm.user, None, "an empty user is no user");
}

#[tokio::test]
async fn conversations_walk_pages_by_cursor() {
    let (client, fake) = serve(vec![
        ok("conversations.list.page1.json"),
        ok("conversations.list.page2.json"),
    ])
    .await;
    let types = [ConversationType::Im, ConversationType::Mpim];
    let mut all = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let page = client
            .conversations_page(&types, cursor.as_deref())
            .await
            .unwrap();
        all.extend(page.items);
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }

    let seen = fake.seen.lock().unwrap();
    assert_eq!(seen.len(), 2, "an empty next_cursor ends the walk");
    let first = [
        ("types", "im,mpim"),
        ("exclude_archived", "true"),
        ("limit", "200"),
    ];
    assert_get(&seen[0], "conversations.list", &first);
    let mut second = first.to_vec();
    second.push(("cursor", "ZXhhbXBsZS1jdXJzb3ItMg=="));
    assert_get(&seen[1], "conversations.list", &second);

    assert_eq!(
        all,
        [
            Conversation {
                id: "D0EXAMPLE1".into(),
                name: None,
                is_channel: false,
                is_group: false,
                is_im: true,
                is_mpim: false,
                is_private: false,
                is_archived: false,
                is_member: false,
                user: Some("U0EXAMPLE2".into()),
            },
            Conversation {
                id: "C0EXAMPLE2".into(),
                name: Some("mpdm-mika--rin--sora-1".into()),
                is_channel: false,
                is_group: true,
                is_im: false,
                is_mpim: true,
                is_private: true,
                is_archived: false,
                is_member: true,
                user: None,
            },
        ]
    );
}

#[tokio::test]
async fn history_reads_one_page_after_oldest() {
    let (client, fake) = serve(vec![
        ok("conversations.history.json"),
        ok("conversations.history.json"),
    ])
    .await;
    let page = client
        .history_page(
            "C0EXAMPLE1",
            Some("1797410000.000000"),
            Some("ZXhhbXBsZS1oaXN0b3J5LTE="),
            50,
        )
        .await
        .unwrap();
    client
        .history_page("C0EXAMPLE1", None, None, 20)
        .await
        .unwrap();

    let seen = fake.seen.lock().unwrap();
    assert_get(
        &seen[0],
        "conversations.history",
        &[
            ("channel", "C0EXAMPLE1"),
            ("oldest", "1797410000.000000"),
            ("cursor", "ZXhhbXBsZS1oaXN0b3J5LTE="),
            ("limit", "50"),
        ],
    );
    assert_get(
        &seen[1],
        "conversations.history",
        &[("channel", "C0EXAMPLE1"), ("limit", "20")],
    );

    assert_eq!(
        page.next_cursor.as_deref(),
        Some("ZXhhbXBsZS1oaXN0b3J5LTI=")
    );
    assert_eq!(
        page.items,
        [
            Message {
                ts: "1797416000.000400".into(),
                thread_ts: Some("1797416000.000400".into()),
                user: Some("U0EXAMPLE2".into()),
                bot_id: None,
                subtype: None,
                text: "Deploy window moves to Friday. OK?".into(),
                reply_count: Some(2),
                latest_reply: Some("1797416200.000600".into()),
                reactions: vec![Reaction {
                    name: "eyes".into(),
                    users: vec!["U0EXAMPLE1".into()],
                }],
            },
            Message {
                ts: "1797415000.000300".into(),
                thread_ts: None,
                user: None,
                bot_id: Some("B0EXAMPLE1".into()),
                subtype: Some("bot_message".into()),
                text: "Deploy *finished* in &lt;3 min&gt;".into(),
                reply_count: None,
                latest_reply: None,
                reactions: Vec::new(),
            },
            Message {
                ts: "1797414000.000200".into(),
                thread_ts: None,
                user: Some("U0EXAMPLE1".into()),
                bot_id: None,
                subtype: None,
                text: String::new(),
                reply_count: None,
                latest_reply: None,
                reactions: Vec::new(),
            },
        ]
    );
}

#[tokio::test]
async fn replies_read_a_thread() {
    let (client, fake) = serve(vec![ok("conversations.replies.json")]).await;
    let page = client
        .replies_page(
            "C0EXAMPLE1",
            "1797416000.000400",
            Some("1797416100.000000"),
            None,
        )
        .await
        .unwrap();
    assert_get(
        &fake.seen.lock().unwrap()[0],
        "conversations.replies",
        &[
            ("channel", "C0EXAMPLE1"),
            ("ts", "1797416000.000400"),
            ("oldest", "1797416100.000000"),
            ("limit", "200"),
        ],
    );
    assert_eq!(
        page.next_cursor, None,
        "no response_metadata on the last page"
    );
    assert_eq!(page.items.len(), 2);
    let reply = &page.items[1];
    assert_eq!(reply.thread_ts.as_deref(), Some("1797416000.000400"));
    assert_eq!(reply.text, "<@U0EXAMPLE1> need your call");
}

#[tokio::test]
async fn user_reads_names_and_drops_empty_ones() {
    let (client, fake) = serve(vec![ok("users.info.json"), ok("users.info.bot.json")]).await;
    let person = client.user("U0EXAMPLE2").await.unwrap();
    let bot = client.user("U0EXAMPLE3").await.unwrap();
    let seen = fake.seen.lock().unwrap();
    assert_get(&seen[0], "users.info", &[("user", "U0EXAMPLE2")]);
    assert_get(&seen[1], "users.info", &[("user", "U0EXAMPLE3")]);
    assert_eq!(
        person,
        User {
            id: "U0EXAMPLE2".into(),
            name: "rin".into(),
            real_name: Some("Rin Example".into()),
            display_name: Some("rin.e".into()),
            is_bot: false,
        }
    );
    assert_eq!(
        bot,
        User {
            id: "U0EXAMPLE3".into(),
            name: "deploybot".into(),
            real_name: Some("Deploy Bot".into()),
            display_name: None,
            is_bot: true,
        }
    );
}

#[tokio::test]
async fn post_message_sends_text_as_is() {
    let (client, fake) = serve(vec![
        ok("chat.postMessage.json"),
        ok("chat.postMessage.json"),
    ])
    .await;
    let text = "承認します。\nShip it & tag <v1.2> 100% :+1:";
    let posted = client
        .post_message("C0EXAMPLE1", text, Some("1797412800.000100"))
        .await
        .unwrap();
    client.post_message("C0EXAMPLE1", "hi", None).await.unwrap();

    let seen = fake.seen.lock().unwrap();
    assert_post(
        &seen[0],
        "chat.postMessage",
        &[
            ("channel", "C0EXAMPLE1"),
            ("text", text),
            ("thread_ts", "1797412800.000100"),
        ],
    );
    assert_post(
        &seen[1],
        "chat.postMessage",
        &[("channel", "C0EXAMPLE1"), ("text", "hi")],
    );
    assert_eq!(
        posted,
        Posted {
            channel: "C0EXAMPLE1".into(),
            ts: "1797420000.000700".into(),
        }
    );
}

#[tokio::test]
async fn add_reaction_treats_already_reacted_as_done() {
    let (client, fake) = serve(vec![
        canned(200, r#"{"ok": true}"#),
        refused("already_reacted"),
        refused("invalid_name"),
    ])
    .await;
    client
        .add_reaction("C0EXAMPLE1", "1797412800.000100", "white_check_mark")
        .await
        .unwrap();
    client
        .add_reaction("C0EXAMPLE1", "1797412800.000100", "white_check_mark")
        .await
        .unwrap();
    assert_eq!(
        client
            .add_reaction("C0EXAMPLE1", "1797412800.000100", "no-such-emoji")
            .await,
        Err(Error::Api("invalid_name".into()))
    );
    let seen = fake.seen.lock().unwrap();
    assert_post(
        &seen[0],
        "reactions.add",
        &[
            ("channel", "C0EXAMPLE1"),
            ("timestamp", "1797412800.000100"),
            ("name", "white_check_mark"),
        ],
    );
}

#[tokio::test]
async fn permalink_returns_slacks_url() {
    let (client, fake) = serve(vec![ok("chat.getPermalink.json")]).await;
    let link = client
        .permalink("C0EXAMPLE1", "1797412900.000200")
        .await
        .unwrap();
    assert_get(
        &fake.seen.lock().unwrap()[0],
        "chat.getPermalink",
        &[
            ("channel", "C0EXAMPLE1"),
            ("message_ts", "1797412900.000200"),
        ],
    );
    assert_eq!(
        link,
        "https://example-co.slack.com/archives/C0EXAMPLE1/p1797412900000200?thread_ts=1797412800.000100&cid=C0EXAMPLE1"
    );
}

/// The error a `conversations.history` call gets for one canned reply.
async fn history_error(reply: Canned) -> Error {
    let (client, _) = serve_with(vec![reply], Duration::from_millis(300)).await;
    client
        .history_page("C0EXAMPLE1", None, None, 20)
        .await
        .unwrap_err()
}

#[tokio::test]
async fn a_dead_token_is_unauthorized() {
    for code in [
        "invalid_auth",
        "not_authed",
        "token_revoked",
        "token_expired",
        "account_inactive",
    ] {
        assert_eq!(
            history_error(refused(code)).await,
            Error::Unauthorized(code.into())
        );
    }
}

#[tokio::test]
async fn a_missing_scope_names_what_is_needed() {
    let (client, _) = serve(vec![ok("error.missing_scope.json")]).await;
    assert_eq!(
        client.search_messages("to:me", 1).await,
        Err(Error::MissingScope {
            needed: Some("search:read".into()),
            provided: Some("channels:history,im:history,chat:write".into()),
        })
    );
}

#[tokio::test]
async fn gone_conversations_and_messages_are_not_found() {
    let (client, _) = serve(vec![
        refused("channel_not_found"),
        refused("thread_not_found"),
        refused("message_not_found"),
    ])
    .await;
    assert_eq!(
        client.history_page("C0EXAMPLE9", None, None, 20).await,
        Err(Error::NotFound("channel_not_found".into()))
    );
    assert_eq!(
        client
            .replies_page("C0EXAMPLE1", "1797400000.000000", None, None)
            .await,
        Err(Error::NotFound("thread_not_found".into()))
    );
    assert_eq!(
        client.permalink("C0EXAMPLE1", "1797400000.000000").await,
        Err(Error::NotFound("message_not_found".into()))
    );
}

#[tokio::test]
async fn any_other_refusal_is_an_api_error() {
    let (client, _) = serve(vec![refused("is_archived")]).await;
    assert_eq!(
        client.post_message("C0EXAMPLE1", "hi", None).await,
        Err(Error::Api("is_archived".into()))
    );
}

#[tokio::test]
async fn a_rate_limit_carries_retry_after() {
    let mut limited = canned(429, r#"{"ok": false, "error": "ratelimited"}"#);
    limited.headers = vec![("retry-after", "30".into())];
    assert_eq!(
        history_error(limited).await,
        Error::RateLimited {
            retry_after: Some(Duration::from_secs(30))
        }
    );

    assert_eq!(
        history_error(canned(429, "")).await,
        Error::RateLimited { retry_after: None },
        "429 alone is enough"
    );

    let mut in_body = refused("ratelimited");
    in_body.headers = vec![("retry-after", "5".into())];
    assert_eq!(
        history_error(in_body).await,
        Error::RateLimited {
            retry_after: Some(Duration::from_secs(5))
        },
        "the error code in a 200 counts too"
    );
}

#[tokio::test]
async fn no_answer_from_slack_is_no_answer_and_no_connection_is_transport() {
    assert!(matches!(
        history_error(canned(503, "<html>upstream unavailable</html>")).await,
        Error::NoAnswer(_)
    ));
    assert!(matches!(
        history_error(canned(500, "")).await,
        Error::NoAnswer(_)
    ));

    let mut slow = ok("conversations.history.json");
    slow.delay = Duration::from_secs(3);
    assert!(matches!(history_error(slow).await, Error::NoAnswer(_)));

    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = closed.local_addr().unwrap();
    drop(closed);
    // Long enough for Windows to report the refused connection (it retries the SYN for ~2 s).
    let client =
        Client::with_endpoint(TOKEN, format!("http://{addr}/api"), Duration::from_secs(15))
            .unwrap();
    let refused = client.auth_test().await;
    assert!(matches!(refused, Err(Error::Transport(_))), "{refused:?}");
}

#[tokio::test]
async fn an_unreadable_answer_is_decode() {
    assert!(matches!(
        history_error(canned(200, "<html>maintenance</html>")).await,
        Error::Decode(_)
    ));
    assert!(matches!(
        history_error(canned(200, r#"{"ok": true}"#)).await,
        Error::Decode(_)
    ));
    assert!(matches!(
        history_error(canned(200, r#"{"ok": false}"#)).await,
        Error::Decode(_)
    ));
}
