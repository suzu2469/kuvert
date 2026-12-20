//! kuvert's Slack Web API client: one typed method per Slack call, DTOs out.
//!
//! The client is thin on purpose. It makes exactly the one HTTP request each method names and
//! returns one page; it never retries, sleeps, caches or polls. The runtime owns timers, paging
//! loops and back-off ([`Error::RateLimited`] carries Slack's `Retry-After`).
//!
//! Requests follow the method pages on api.slack.com (cited above each method). Every method here
//! accepts `application/x-www-form-urlencoded` arguments, the one content type all of them list.
//! Methods Slack documents as `GET` send their arguments in the query string, methods it documents
//! as `POST` send them as a form body. The token always travels as `Authorization: Bearer`, never
//! as an argument.
//!
//! Message text comes back exactly as Slack sends it (mrkdwn, `&amp;`-style escapes, `<@U…>`
//! mentions). This crate never unescapes or interprets it.

use std::time::Duration;

use reqwest::header::{HeaderMap, RETRY_AFTER};
use serde::Deserialize;
use serde::de::{DeserializeOwned, IgnoredAny};

pub const BASE_URL: &str = "https://slack.com/api";
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
/// Items per page for `conversations.list` and `conversations.replies` (Slack recommends no more
/// than 200).
pub const PAGE_LIMIT: u32 = 200;
/// Matches per `search.messages` page (Slack's maximum).
pub const SEARCH_PAGE_SIZE: u32 = 100;

/// Error codes that mean the token itself is no good: the person has to sign in again.
const UNAUTHORIZED: &[&str] = &[
    "invalid_auth",
    "not_authed",
    "token_revoked",
    "token_expired",
    "account_inactive",
];
/// Error codes that mean the conversation or message is gone or out of reach.
const NOT_FOUND: &[&str] = &["channel_not_found", "message_not_found", "thread_not_found"];
/// Error codes Slack uses for a rate limit when it answers in the body rather than with HTTP 429.
const RATE_LIMITED: &[&str] = &["ratelimited", "rate_limited"];

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// `invalid_auth`, `not_authed`, `token_revoked`, `token_expired` or `account_inactive`.
    #[error("Slack rejected the token ({0})")]
    Unauthorized(String),
    /// `missing_scope`, with the scopes Slack reports as needed and as granted.
    #[error("the Slack token lacks a scope (needed {needed:?}, granted {provided:?})")]
    MissingScope {
        needed: Option<String>,
        provided: Option<String>,
    },
    /// HTTP 429 (or a `ratelimited` error code), with `Retry-After` in seconds when Slack sent it.
    #[error("Slack rate limit reached")]
    RateLimited { retry_after: Option<Duration> },
    /// `channel_not_found`, `message_not_found` or `thread_not_found`.
    #[error("Slack could not find it ({0})")]
    NotFound(String),
    /// Any other `ok: false`, with Slack's error code.
    #[error("Slack refused the call ({0})")]
    Api(String),
    /// The request never reached Slack: the connection could not be made.
    #[error("could not reach Slack: {0}")]
    Transport(String),
    /// The request may have reached Slack but no answer came back: a timeout after sending, a
    /// broken answer, or an HTTP status other than 2xx and 429 without a Slack error body (5xx).
    /// A write may or may not have happened.
    #[error("no answer from Slack: {0}")]
    NoAnswer(String),
    /// A 2xx answer this crate cannot read.
    #[error("unexpected response from Slack: {0}")]
    Decode(String),
}

/// `auth.test`: who the token belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AuthInfo {
    pub user_id: String,
    pub team_id: String,
    /// The workspace's name, e.g. `Example Co`.
    pub team: String,
    /// The workspace's URL, e.g. `https://example-co.slack.com/`.
    pub url: String,
}

/// The conversation a search match is in. A kind flag Slack leaves out reads as `false`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SearchChannel {
    pub id: String,
    /// The channel's name; for a DM, the other person's user ID.
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub is_channel: bool,
    #[serde(default)]
    pub is_group: bool,
    #[serde(default)]
    pub is_im: bool,
    #[serde(default)]
    pub is_mpim: bool,
    #[serde(default)]
    pub is_private: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchMatch {
    pub channel: SearchChannel,
    pub ts: String,
    /// The thread's parent `ts`, read from the permalink's `thread_ts` query parameter. `None`
    /// when the match is not a thread reply.
    pub thread_ts: Option<String>,
    /// `None` when Slack sends no user or an empty one (bots and integrations).
    pub user: Option<String>,
    pub text: String,
    pub permalink: String,
}

/// One page of `search.messages` matches. Pages are numbered from 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchPage {
    pub matches: Vec<SearchMatch>,
    pub page: u32,
    /// Number of pages; 0 when nothing matched.
    pub pages: u32,
    /// Number of matches across all pages.
    pub total: u32,
}

/// `conversations.list` `types`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConversationType {
    PublicChannel,
    PrivateChannel,
    /// A group DM.
    Mpim,
    /// A one-to-one DM.
    Im,
}

impl ConversationType {
    pub fn as_str(self) -> &'static str {
        match self {
            ConversationType::PublicChannel => "public_channel",
            ConversationType::PrivateChannel => "private_channel",
            ConversationType::Mpim => "mpim",
            ConversationType::Im => "im",
        }
    }
}

/// One conversation from `conversations.list`. A flag Slack leaves out reads as `false`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Conversation {
    pub id: String,
    /// Absent for a one-to-one DM.
    pub name: Option<String>,
    #[serde(default)]
    pub is_channel: bool,
    #[serde(default)]
    pub is_group: bool,
    #[serde(default)]
    pub is_im: bool,
    #[serde(default)]
    pub is_mpim: bool,
    #[serde(default)]
    pub is_private: bool,
    #[serde(default)]
    pub is_archived: bool,
    #[serde(default)]
    pub is_member: bool,
    /// For a one-to-one DM, the other person's user ID.
    pub user: Option<String>,
}

/// One emoji on a message, with the users who added it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Reaction {
    pub name: String,
    #[serde(default)]
    pub users: Vec<String>,
}

/// A message from `conversations.history` or `conversations.replies`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Message {
    pub ts: String,
    /// The thread's parent `ts`; on the parent itself it equals `ts`.
    pub thread_ts: Option<String>,
    pub user: Option<String>,
    pub bot_id: Option<String>,
    /// e.g. `bot_message`, `channel_join`; `None` for a plain message.
    pub subtype: Option<String>,
    /// As Slack sends it, never unescaped.
    #[serde(default)]
    pub text: String,
    /// Set on a thread parent.
    pub reply_count: Option<u32>,
    /// Set on a thread parent: the newest reply's `ts`.
    pub latest_reply: Option<String>,
    /// The emoji on the message (Slack lists at most a sample of the users per emoji).
    #[serde(default)]
    pub reactions: Vec<Reaction>,
}

/// One cursor-paged page. Pass `next_cursor` back to get the next page; `None` on the last one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub next_cursor: Option<String>,
}

/// `users.info`. Names Slack leaves out or sends empty read as `None`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub id: String,
    /// The handle, e.g. `mika`.
    pub name: String,
    pub real_name: Option<String>,
    pub display_name: Option<String>,
    pub is_bot: bool,
}

/// `chat.postMessage`: where the message landed.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Posted {
    pub channel: String,
    pub ts: String,
}

#[derive(Clone, Copy)]
enum Verb {
    Get,
    Post,
}

/// The token is never printed: `Client` does not implement `Debug`.
pub struct Client {
    token: String,
    base_url: String,
    http: reqwest::Client,
}

impl Client {
    pub fn new(token: impl Into<String>) -> Result<Self, Error> {
        Self::with_endpoint(token, BASE_URL, DEFAULT_TIMEOUT)
    }

    /// Same client against another base URL (a local fake in tests). Method names are appended
    /// as `{base_url}/{method}`.
    pub fn with_endpoint(
        token: impl Into<String>,
        base_url: impl Into<String>,
        timeout: Duration,
    ) -> Result<Self, Error> {
        let http = reqwest::Client::builder()
            .timeout(timeout)
            .build()
            .map_err(|e| Error::Transport(e.to_string()))?;
        Ok(Self {
            token: token.into(),
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            http,
        })
    }

    /// <https://api.slack.com/methods/auth.test> (POST)
    pub async fn auth_test(&self) -> Result<AuthInfo, Error> {
        self.call(Verb::Post, "auth.test", &[]).await
    }

    /// <https://api.slack.com/methods/search.messages> (GET, user tokens only)
    ///
    /// One page (from 1) of [`SEARCH_PAGE_SIZE`] matches for `query`, newest first.
    pub async fn search_messages(&self, query: &str, page: u32) -> Result<SearchPage, Error> {
        let page = page.to_string();
        let count = SEARCH_PAGE_SIZE.to_string();
        let args = [
            ("query", query),
            ("count", &count),
            ("page", &page),
            ("sort", "timestamp"),
            ("sort_dir", "desc"),
        ];
        let wire: SearchResponse = self.call(Verb::Get, "search.messages", &args).await?;
        let messages = wire.messages;
        Ok(SearchPage {
            matches: messages
                .matches
                .into_iter()
                .map(SearchMatch::from)
                .collect(),
            page: messages.paging.page,
            pages: messages.paging.pages,
            total: messages.paging.total,
        })
    }

    /// <https://api.slack.com/methods/conversations.list> (GET)
    ///
    /// One page of the conversations of `types` the token's user can see, archived ones left out.
    pub async fn conversations_page(
        &self,
        types: &[ConversationType],
        cursor: Option<&str>,
    ) -> Result<Page<Conversation>, Error> {
        let types = types
            .iter()
            .map(|t| t.as_str())
            .collect::<Vec<_>>()
            .join(",");
        let limit = PAGE_LIMIT.to_string();
        let mut args = vec![
            ("types", types.as_str()),
            ("exclude_archived", "true"),
            ("limit", &limit),
        ];
        push_some(&mut args, "cursor", cursor);
        let wire: ListResponse = self.call(Verb::Get, "conversations.list", &args).await?;
        Ok(page(wire.channels, wire.response_metadata))
    }

    /// <https://api.slack.com/methods/conversations.history> (GET)
    ///
    /// One page of `channel`'s top-level messages after `oldest` (a Slack `ts`), newest first.
    pub async fn history_page(
        &self,
        channel: &str,
        oldest: Option<&str>,
        cursor: Option<&str>,
        limit: u32,
    ) -> Result<Page<Message>, Error> {
        let limit = limit.to_string();
        let mut args = vec![("channel", channel), ("limit", limit.as_str())];
        push_some(&mut args, "oldest", oldest);
        push_some(&mut args, "cursor", cursor);
        let wire: MessagesResponse = self.call(Verb::Get, "conversations.history", &args).await?;
        Ok(page(wire.messages, wire.response_metadata))
    }

    /// <https://api.slack.com/methods/conversations.replies> (GET)
    ///
    /// One page of the thread whose parent is `ts`: the parent first, then replies after `oldest`,
    /// oldest first.
    pub async fn replies_page(
        &self,
        channel: &str,
        ts: &str,
        oldest: Option<&str>,
        cursor: Option<&str>,
    ) -> Result<Page<Message>, Error> {
        let limit = PAGE_LIMIT.to_string();
        let mut args = vec![("channel", channel), ("ts", ts), ("limit", limit.as_str())];
        push_some(&mut args, "oldest", oldest);
        push_some(&mut args, "cursor", cursor);
        let wire: MessagesResponse = self.call(Verb::Get, "conversations.replies", &args).await?;
        Ok(page(wire.messages, wire.response_metadata))
    }

    /// <https://api.slack.com/methods/users.info> (GET)
    pub async fn user(&self, id: &str) -> Result<User, Error> {
        let wire: UserResponse = self.call(Verb::Get, "users.info", &[("user", id)]).await?;
        Ok(User::from(wire.user))
    }

    /// <https://api.slack.com/methods/chat.postMessage> (POST)
    ///
    /// Posts `text` as is to `channel`, as a reply in the thread `thread_ts` when given.
    pub async fn post_message(
        &self,
        channel: &str,
        text: &str,
        thread_ts: Option<&str>,
    ) -> Result<Posted, Error> {
        let mut args = vec![("channel", channel), ("text", text)];
        push_some(&mut args, "thread_ts", thread_ts);
        self.call(Verb::Post, "chat.postMessage", &args).await
    }

    /// <https://api.slack.com/methods/reactions.add> (POST)
    ///
    /// Adds the emoji `name` (without colons) to the message `ts`. Slack's `already_reacted` is
    /// treated as success: the reaction is there either way, so a repeated call converges.
    pub async fn add_reaction(&self, channel: &str, ts: &str, name: &str) -> Result<(), Error> {
        let args = [("channel", channel), ("timestamp", ts), ("name", name)];
        match self
            .call::<IgnoredAny>(Verb::Post, "reactions.add", &args)
            .await
        {
            Ok(_) => Ok(()),
            Err(Error::Api(code)) if code == "already_reacted" => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// <https://api.slack.com/methods/chat.getPermalink> (GET)
    pub async fn permalink(&self, channel: &str, ts: &str) -> Result<String, Error> {
        let args = [("channel", channel), ("message_ts", ts)];
        let wire: PermalinkResponse = self.call(Verb::Get, "chat.getPermalink", &args).await?;
        Ok(wire.permalink)
    }

    async fn call<T: DeserializeOwned>(
        &self,
        verb: Verb,
        method: &str,
        args: &[(&str, &str)],
    ) -> Result<T, Error> {
        let url = format!("{}/{method}", self.base_url);
        let request = match verb {
            Verb::Get => self.http.get(url).query(args),
            Verb::Post => self.http.post(url).form(args),
        };
        let response = request.bearer_auth(&self.token).send().await.map_err(|e| {
            if e.is_connect() {
                Error::Transport(e.to_string())
            } else {
                Error::NoAnswer(e.to_string())
            }
        })?;
        let status = response.status().as_u16();
        let retry_after = retry_after(response.headers());
        let body = response
            .bytes()
            .await
            .map_err(|e| Error::NoAnswer(e.to_string()))?;
        read_response(status, retry_after, &body)
    }
}

fn push_some<'a>(args: &mut Vec<(&'a str, &'a str)>, name: &'a str, value: Option<&'a str>) {
    if let Some(v) = value.filter(|v| !v.is_empty()) {
        args.push((name, v));
    }
}

fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    let seconds = headers
        .get(RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()?;
    Some(Duration::from_secs(seconds))
}

/// Slack answers most failures with HTTP 200 and `ok: false`, so the body decides before the
/// status does; only 429 is read from the status alone.
fn read_response<T: DeserializeOwned>(
    status: u16,
    retry_after: Option<Duration>,
    body: &[u8],
) -> Result<T, Error> {
    if status == 429 {
        return Err(Error::RateLimited { retry_after });
    }
    let success = (200..300).contains(&status);
    match serde_json::from_slice::<Envelope>(body) {
        Ok(envelope) if !envelope.ok => Err(refusal(envelope, retry_after)),
        _ if !success => Err(Error::NoAnswer(format!("Slack answered HTTP {status}"))),
        Ok(_) => serde_json::from_slice(body).map_err(|e| Error::Decode(e.to_string())),
        Err(e) => Err(Error::Decode(e.to_string())),
    }
}

fn refusal(envelope: Envelope, retry_after: Option<Duration>) -> Error {
    let Some(code) = envelope.error else {
        return Error::Decode("ok: false without an error code".into());
    };
    if UNAUTHORIZED.contains(&code.as_str()) {
        Error::Unauthorized(code)
    } else if NOT_FOUND.contains(&code.as_str()) {
        Error::NotFound(code)
    } else if RATE_LIMITED.contains(&code.as_str()) {
        Error::RateLimited { retry_after }
    } else if code == "missing_scope" {
        Error::MissingScope {
            needed: envelope.needed,
            provided: envelope.provided,
        }
    } else {
        Error::Api(code)
    }
}

fn page<T>(items: Vec<T>, metadata: Option<ResponseMetadata>) -> Page<T> {
    Page {
        items,
        next_cursor: metadata
            .and_then(|m| m.next_cursor)
            .filter(|c| !c.is_empty()),
    }
}

/// The `thread_ts` query parameter of a permalink, which Slack adds when the message is a thread
/// reply: `https://example-co.slack.com/archives/C0EXAMPLE1/p1765774400000200?thread_ts=1765774320.000100&cid=C0EXAMPLE1`.
fn thread_ts_of(permalink: &str) -> Option<String> {
    let (_, query) = permalink.split_once('?')?;
    query
        .split('&')
        .find_map(|pair| pair.strip_prefix("thread_ts="))
        .filter(|ts| !ts.is_empty())
        .map(str::to_owned)
}

fn non_empty(s: Option<String>) -> Option<String> {
    s.filter(|s| !s.is_empty())
}

// ---- Wire shapes (snake_case, as Slack sends them) -----------------------------------------

#[derive(Deserialize)]
struct Envelope {
    ok: bool,
    error: Option<String>,
    needed: Option<String>,
    provided: Option<String>,
}

#[derive(Deserialize)]
struct ResponseMetadata {
    next_cursor: Option<String>,
}

#[derive(Deserialize)]
struct SearchResponse {
    messages: SearchMessages,
}

#[derive(Deserialize)]
struct SearchMessages {
    #[serde(default)]
    matches: Vec<WireMatch>,
    paging: Paging,
}

#[derive(Deserialize)]
struct Paging {
    page: u32,
    #[serde(default)]
    pages: u32,
    #[serde(default)]
    total: u32,
}

#[derive(Deserialize)]
struct WireMatch {
    channel: SearchChannel,
    ts: String,
    user: Option<String>,
    #[serde(default)]
    text: String,
    permalink: String,
}

impl From<WireMatch> for SearchMatch {
    fn from(m: WireMatch) -> Self {
        Self {
            thread_ts: thread_ts_of(&m.permalink),
            channel: m.channel,
            ts: m.ts,
            user: non_empty(m.user),
            text: m.text,
            permalink: m.permalink,
        }
    }
}

#[derive(Deserialize)]
struct ListResponse {
    channels: Vec<Conversation>,
    response_metadata: Option<ResponseMetadata>,
}

#[derive(Deserialize)]
struct MessagesResponse {
    messages: Vec<Message>,
    response_metadata: Option<ResponseMetadata>,
}

#[derive(Deserialize)]
struct UserResponse {
    user: WireUser,
}

#[derive(Deserialize)]
struct WireUser {
    id: String,
    name: String,
    real_name: Option<String>,
    #[serde(default)]
    is_bot: bool,
    profile: Option<WireProfile>,
}

#[derive(Deserialize)]
struct WireProfile {
    real_name: Option<String>,
    display_name: Option<String>,
}

impl From<WireUser> for User {
    fn from(u: WireUser) -> Self {
        let (profile_real_name, display_name) = match u.profile {
            Some(p) => (p.real_name, p.display_name),
            None => (None, None),
        };
        Self {
            id: u.id,
            name: u.name,
            real_name: non_empty(u.real_name).or(non_empty(profile_real_name)),
            display_name: non_empty(display_name),
            is_bot: u.is_bot,
        }
    }
}

#[derive(Deserialize)]
struct PermalinkResponse {
    permalink: String,
}
