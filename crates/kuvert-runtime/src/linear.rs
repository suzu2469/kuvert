//! Reading Linear (ingest-linear's dependency): notifications updated after the cursor, oldest
//! first, as the domain's `LinearPage`. Linear is read only (agreement A3): the client sends only
//! the notifications query.
//!
//! Spec: docs/workflows/ingest-linear.md (the type table; an archived notification was cleared in
//! Linear and is read but not ingested).

use chrono::{DateTime, TimeZone, Utc};
use kuvert_core::domain::ingest_linear::{LinearNotification, LinearNotificationType, LinearPage};
use kuvert_core::domain::queue::Notice;
use kuvert_core::domain::simple_types::{ItemId, LinearCursor, Timestamp, UntrustedText};
use kuvert_linear::{Client, Error, Notification};

/// Linear's `type` → the spec's notification type.
pub fn notification_type(n: &Notification) -> LinearNotificationType {
    if n.archived_at.is_some() {
        return LinearNotificationType::NotIngested;
    }
    match n.kind.as_str() {
        "issueAssignedToYou" => LinearNotificationType::AssignedToYou,
        "issueMention" | "issueCommentMention" => LinearNotificationType::Mentioned,
        "issueNewComment" => LinearNotificationType::CommentOnYourIssue,
        "issueDue" => LinearNotificationType::Due,
        "issueBlocking" => LinearNotificationType::Blocking,
        "issueStatusChanged" => LinearNotificationType::StatusChanged,
        "issueEmojiReaction" | "issueCommentReaction" | "issueReaction" => {
            LinearNotificationType::Reacted
        }
        _ => LinearNotificationType::NotIngested,
    }
}

fn reason(t: LinearNotificationType) -> &'static str {
    match t {
        LinearNotificationType::AssignedToYou => "あなたに割り当て",
        LinearNotificationType::Mentioned => "メンション",
        LinearNotificationType::CommentOnYourIssue => "新しいコメント",
        LinearNotificationType::Due => "期限",
        LinearNotificationType::Blocking => "ブロック",
        LinearNotificationType::StatusChanged
        | LinearNotificationType::Reacted
        | LinearNotificationType::NotIngested => "",
    }
}

fn ms(t: DateTime<Utc>) -> Timestamp {
    Timestamp::from_millis(u64::try_from(t.timestamp_millis()).unwrap_or(0))
}

fn utc(t: Timestamp) -> Option<DateTime<Utc>> {
    Utc.timestamp_millis_opt(i64::try_from(t.millis()).ok()?)
        .single()
}

/// One notification → the domain's notification. None when it has no id to make an item of.
pub fn to_notification(n: &Notification) -> Option<LinearNotification> {
    let kind = notification_type(n);
    let item_id = ItemId::parse(&format!("ln-{}", n.id)).ok()?;
    let (title, reference, url, mut props) = match &n.issue {
        Some(i) => (
            format!("{} {}", i.identifier, i.title),
            i.identifier.clone(),
            Some(i.url.clone()),
            vec![("状態".to_owned(), i.state.clone())],
        ),
        None => (n.kind.clone(), String::new(), None, Vec::new()),
    };
    let url = n.comment.as_ref().map(|c| c.url.clone()).or(url);
    let body = n
        .comment
        .as_ref()
        .map(|c| c.body.clone())
        .unwrap_or_default();
    if let Some(actor) = &n.actor {
        props.push(("送り主".to_owned(), actor.clone()));
    }
    Some(LinearNotification {
        updated_at: LinearCursor::at(ms(n.updated_at)),
        item_id,
        notification_type: kind,
        notification_id: n.id.clone(),
        url: url.clone(),
        received_at: ms(n.created_at),
        notice: Notice {
            title,
            reason: reason(kind).to_owned(),
            why: match &n.actor {
                Some(a) if !reason(kind).is_empty() => format!("{} · {a}", reason(kind)),
                Some(_) | None => reason(kind).to_owned(),
            },
            who: n.actor.clone().unwrap_or_default(),
            crumbs: Vec::new(),
            reference,
            url,
            props,
            confirm: None,
        },
        body: UntrustedText::new(body),
    })
}

/// Notifications (any order) → a page, oldest first.
pub fn to_page(notifications: &[Notification]) -> LinearPage {
    let mut page: Vec<LinearNotification> =
        notifications.iter().filter_map(to_notification).collect();
    page.sort_by_key(|n| n.updated_at);
    LinearPage::Fetched(page)
}

/// Read everything after the cursor. A refused key → unauthorized; anything else → unreachable.
pub async fn fetch(client: &Client, cursor: Option<LinearCursor>) -> LinearPage {
    let since = cursor.and_then(|c| utc(c.updated_at()));
    match client.notifications_since(since).await {
        Ok(ns) => to_page(&ns),
        Err(Error::Unauthorized) => LinearPage::Unauthorized,
        Err(_) => LinearPage::Unreachable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kuvert_linear::Issue;

    fn n(id: &str, kind: &str, updated: i64) -> Notification {
        Notification {
            id: id.into(),
            kind: kind.into(),
            category: "assignments".into(),
            created_at: Utc.timestamp_millis_opt(updated).unwrap(),
            updated_at: Utc.timestamp_millis_opt(updated).unwrap(),
            read_at: None,
            archived_at: None,
            snoozed_until_at: None,
            actor: Some("Mika Tanaka".into()),
            issue: Some(Issue {
                identifier: "LUM-42".into(),
                title: "Fix the palette".into(),
                url: "https://linear.example/LUM-42".into(),
                state: "Todo".into(),
                state_type: "unstarted".into(),
            }),
            comment: None,
        }
    }

    #[test]
    fn a_page_is_oldest_first_and_typed() {
        let LinearPage::Fetched(page) = to_page(&[
            n("b", "issueMention", 2000),
            n("a", "issueAssignedToYou", 1000),
            n("c", "issueStatusChanged", 3000),
        ]) else {
            panic!("fetched");
        };
        let ids: Vec<_> = page.iter().map(|p| p.item_id.as_str()).collect();
        assert_eq!(ids, ["ln-a", "ln-b", "ln-c"]);
        assert_eq!(
            page[0].notification_type,
            LinearNotificationType::AssignedToYou
        );
        assert_eq!(
            page[2].notification_type,
            LinearNotificationType::StatusChanged
        );
        assert_eq!(page[0].notice.title, "LUM-42 Fix the palette");
    }

    #[test]
    fn an_archived_notification_is_not_ingested() {
        let mut x = n("a", "issueAssignedToYou", 1000);
        x.archived_at = Some(x.updated_at);
        assert_eq!(notification_type(&x), LinearNotificationType::NotIngested);
    }
}
