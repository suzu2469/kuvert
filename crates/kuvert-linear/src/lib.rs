//! kuvert's read-only Linear client: the viewer's notifications, newer than a cursor.
//!
//! Field names follow Linear's published schema, `packages/sdk/src/schema.graphql` in
//! <https://github.com/linear/linear> (checked at c63e12e, 2026-12-09): `Query.notifications`,
//! the `Notification` interface and `IssueNotification`.
//!
//! Read-only by construction: the only documents this crate can send are the [`Query`] constants
//! in [`queries`], a [`Query`] cannot be built outside this crate, and a test rejects any document
//! that is not a `query` operation. kuvert never comments, changes status, creates issues or marks
//! notifications read in Linear.

use std::time::Duration;

use chrono::{DateTime, TimeZone, Utc};
use reqwest::header::{AUTHORIZATION, HeaderMap, RETRY_AFTER};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const ENDPOINT: &str = "https://api.linear.app/graphql";
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
/// Results per page (Linear accepts 1 to 250).
pub const PAGE_SIZE: u32 = 100;

/// A GraphQL document this crate may send. Only [`queries`] can make one, and no public method
/// takes one: callers get typed reads such as [`Client::notifications_page`].
pub struct Query {
    name: &'static str,
    document: &'static str,
}

impl Query {
    pub fn document(&self) -> &'static str {
        self.document
    }
}

pub mod queries {
    use super::Query;

    /// The viewer's notifications, archived ones included (archiving in Linear is how a person
    /// clears one), most recently updated first.
    pub const NOTIFICATIONS: Query = Query {
        name: "KuvertNotifications",
        document: r#"query KuvertNotifications($first: Int!, $after: String, $filter: NotificationFilter) {
  notifications(first: $first, after: $after, filter: $filter, includeArchived: true, orderBy: updatedAt) {
    nodes {
      __typename
      id
      type
      category
      createdAt
      updatedAt
      readAt
      archivedAt
      snoozedUntilAt
      actor { displayName }
      botActor { name }
      externalUserActor { displayName }
      ... on IssueNotification {
        issue { identifier title url state { name type } }
        comment { body url }
      }
    }
    pageInfo { hasNextPage endCursor }
  }
}"#,
    };

    /// Every document the client can send.
    pub const ALL: &[&Query] = &[&NOTIFICATIONS];
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Linear rejected the API key")]
    Unauthorized,
    #[error("Linear rate limit reached")]
    RateLimited {
        /// From `Retry-After` (seconds).
        retry_after: Option<Duration>,
        /// From `X-RateLimit-Requests-Reset` (UTC epoch milliseconds).
        reset_at: Option<DateTime<Utc>>,
    },
    #[error("Linear server error (HTTP {status})")]
    Server { status: u16 },
    #[error("the request to Linear timed out")]
    Timeout,
    #[error("could not reach Linear: {0}")]
    Network(String),
    /// Any other refusal: a GraphQL error in a 200, or another 4xx.
    #[error("Linear refused the query (HTTP {status}, {code:?}): {message}")]
    Query {
        status: u16,
        code: Option<String>,
        message: String,
    },
    #[error("unexpected response from Linear: {0}")]
    Malformed(String),
    #[error("could not set up the HTTP client: {0}")]
    Setup(String),
}

/// One notification, as kuvert reads it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Notification {
    pub id: String,
    /// Linear's `type`, e.g. `issueNewComment`, `issueAssignedToYou`, `issueStatusChanged`.
    pub kind: String,
    /// Linear's `category`, e.g. `commentsAndReplies`, `assignments`.
    pub category: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub read_at: Option<DateTime<Utc>>,
    pub archived_at: Option<DateTime<Utc>>,
    pub snoozed_until_at: Option<DateTime<Utc>>,
    /// Display name of the user, bot or external user who caused it.
    pub actor: Option<String>,
    /// Set for issue notifications only.
    pub issue: Option<Issue>,
    pub comment: Option<Comment>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Issue {
    /// e.g. `LUM-42`.
    pub identifier: String,
    pub title: String,
    pub url: String,
    /// Workflow state name, e.g. `In Progress`.
    pub state: String,
    /// Workflow state type: `triage`, `backlog`, `unstarted`, `started`, `completed` or `canceled`.
    pub state_type: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Comment {
    pub body: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub notifications: Vec<Notification>,
    /// Cursor for the next page; `None` on the last page.
    pub next: Option<String>,
}

/// The API key is never printed: `Client` does not implement `Debug`.
pub struct Client {
    http: reqwest::Client,
    endpoint: String,
    api_key: String,
}

impl Client {
    pub fn new(api_key: impl Into<String>) -> Result<Self, Error> {
        Self::with_endpoint(api_key, ENDPOINT, DEFAULT_TIMEOUT)
    }

    /// Same client against another endpoint (a local fake in tests).
    pub fn with_endpoint(
        api_key: impl Into<String>,
        endpoint: impl Into<String>,
        timeout: Duration,
    ) -> Result<Self, Error> {
        let http = reqwest::Client::builder()
            .timeout(timeout)
            .build()
            .map_err(|e| Error::Setup(e.to_string()))?;
        Ok(Self {
            http,
            endpoint: endpoint.into(),
            api_key: api_key.into(),
        })
    }

    /// One page of notifications updated after `since` (all of them when `None`).
    pub async fn notifications_page(
        &self,
        since: Option<DateTime<Utc>>,
        after: Option<&str>,
    ) -> Result<Page, Error> {
        let filter = since.map(|t| json!({"updatedAt": {"gt": t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)}}));
        let variables = json!({"first": PAGE_SIZE, "after": after, "filter": filter});
        let data: NotificationsData = self.run(&queries::NOTIFICATIONS, variables).await?;
        let connection = data.notifications;
        let next = match (
            connection.page_info.has_next_page,
            connection.page_info.end_cursor,
        ) {
            (true, Some(cursor)) => Some(cursor),
            (true, None) => return Err(Error::Malformed("hasNextPage without endCursor".into())),
            (false, _) => None,
        };
        Ok(Page {
            notifications: connection
                .nodes
                .into_iter()
                .map(Notification::from)
                .collect(),
            next,
        })
    }

    /// Every notification updated after `since`, across pages. The newest `updated_at` among them
    /// is the cursor for the next call.
    pub async fn notifications_since(
        &self,
        since: Option<DateTime<Utc>>,
    ) -> Result<Vec<Notification>, Error> {
        let mut all = Vec::new();
        let mut after: Option<String> = None;
        loop {
            let page = self.notifications_page(since, after.as_deref()).await?;
            all.extend(page.notifications);
            match page.next {
                Some(next) if after.as_deref() == Some(next.as_str()) => {
                    return Err(Error::Malformed(format!("cursor {next} repeated")));
                }
                Some(next) => after = Some(next),
                None => return Ok(all),
            }
        }
    }

    async fn run<T: serde::de::DeserializeOwned>(
        &self,
        query: &Query,
        variables: Value,
    ) -> Result<T, Error> {
        let body =
            json!({"query": query.document, "operationName": query.name, "variables": variables});
        let response = self
            .http
            .post(&self.endpoint)
            .header(AUTHORIZATION, &self.api_key)
            .json(&body)
            .send()
            .await
            .map_err(transport)?;
        let status = response.status().as_u16();
        let headers = response.headers().clone();
        let bytes = response.bytes().await.map_err(transport)?;
        read_response(status, &headers, &bytes)
    }
}

fn transport(e: reqwest::Error) -> Error {
    if e.is_timeout() {
        Error::Timeout
    } else {
        Error::Network(e.to_string())
    }
}

#[derive(Deserialize)]
struct GraphQlResponse<T> {
    data: Option<T>,
    #[serde(default)]
    errors: Vec<GraphQlError>,
}

#[derive(Deserialize)]
struct GraphQlError {
    #[serde(default)]
    message: String,
    #[serde(default)]
    extensions: Option<Value>,
}

impl GraphQlError {
    fn code(&self) -> Option<&str> {
        self.extensions.as_ref()?.get("code")?.as_str()
    }
}

fn read_response<T: serde::de::DeserializeOwned>(
    status: u16,
    headers: &HeaderMap,
    body: &[u8],
) -> Result<T, Error> {
    let parsed: Option<GraphQlResponse<Value>> = serde_json::from_slice(body).ok();
    let errors = parsed
        .as_ref()
        .map(|p| p.errors.as_slice())
        .unwrap_or_default();
    let has_code = |code: &str| errors.iter().any(|e| e.code() == Some(code));
    if status == 401 || has_code("AUTHENTICATION_ERROR") {
        return Err(Error::Unauthorized);
    }
    if status == 429 || has_code("RATELIMITED") {
        return Err(Error::RateLimited {
            retry_after: header_u64(headers, RETRY_AFTER.as_str()).map(Duration::from_secs),
            reset_at: header_u64(headers, "x-ratelimit-requests-reset")
                .and_then(|ms| Utc.timestamp_millis_opt(ms as i64).single()),
        });
    }
    if status >= 500 {
        return Err(Error::Server { status });
    }
    if let Some(first) = errors.first() {
        return Err(Error::Query {
            status,
            code: first.code().map(str::to_owned),
            message: first.message.clone(),
        });
    }
    if !(200..300).contains(&status) {
        return Err(Error::Query {
            status,
            code: None,
            message: String::from_utf8_lossy(&body[..body.len().min(200)]).into_owned(),
        });
    }
    let data = parsed
        .and_then(|p| p.data)
        .ok_or_else(|| Error::Malformed("no data in the response".into()))?;
    serde_json::from_value(data).map_err(|e| Error::Malformed(e.to_string()))
}

fn header_u64(headers: &HeaderMap, name: &str) -> Option<u64> {
    headers.get(name)?.to_str().ok()?.trim().parse().ok()
}

// ---- Wire shapes (camelCase, as Linear sends them) -----------------------------------------

#[derive(Deserialize)]
struct NotificationsData {
    notifications: Connection,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Connection {
    nodes: Vec<WireNotification>,
    page_info: PageInfo,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageInfo {
    has_next_page: bool,
    end_cursor: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireNotification {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    category: String,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    read_at: Option<DateTime<Utc>>,
    archived_at: Option<DateTime<Utc>>,
    snoozed_until_at: Option<DateTime<Utc>>,
    actor: Option<DisplayName>,
    bot_actor: Option<BotName>,
    external_user_actor: Option<DisplayName>,
    #[serde(default)]
    issue: Option<WireIssue>,
    #[serde(default)]
    comment: Option<WireComment>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DisplayName {
    display_name: String,
}

#[derive(Deserialize)]
struct BotName {
    name: Option<String>,
}

#[derive(Deserialize)]
struct WireIssue {
    identifier: String,
    title: String,
    url: String,
    state: WireState,
}

#[derive(Deserialize)]
struct WireState {
    name: String,
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Deserialize)]
struct WireComment {
    body: String,
    url: String,
}

impl From<WireNotification> for Notification {
    fn from(n: WireNotification) -> Self {
        let actor = n
            .actor
            .map(|a| a.display_name)
            .or(n.bot_actor.and_then(|b| b.name))
            .or(n.external_user_actor.map(|a| a.display_name));
        Self {
            id: n.id,
            kind: n.kind,
            category: n.category,
            created_at: n.created_at,
            updated_at: n.updated_at,
            read_at: n.read_at,
            archived_at: n.archived_at,
            snoozed_until_at: n.snoozed_until_at,
            actor,
            issue: n.issue.map(|i| Issue {
                identifier: i.identifier,
                title: i.title,
                url: i.url,
                state: i.state.name,
                state_type: i.state.kind,
            }),
            comment: n.comment.map(|c| Comment {
                body: c.body,
                url: c.url,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_document_is_a_query_and_nothing_else() {
        for q in queries::ALL {
            let doc = q.document.trim_start();
            assert!(
                doc.starts_with(&format!("query {}", q.name)),
                "{} is not a named query",
                q.name
            );
            let lower = doc.to_ascii_lowercase();
            assert!(
                !lower.contains("mutation"),
                "{} mentions a mutation",
                q.name
            );
            assert!(
                !lower.contains("subscription "),
                "{} is a subscription",
                q.name
            );
            assert_eq!(
                doc.matches('{').count(),
                doc.matches('}').count(),
                "{} is unbalanced",
                q.name
            );
        }
    }
}
