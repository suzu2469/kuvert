//! Slack, the anti-corruption layer (ingest-slack.md「読み取り」, apply-to-source.md): reads Slack
//! with the person's own user token and turns what it sees into `SlackSignal`s; sends a reply or a
//! reaction and turns Slack's answer into a `SlackAnswer`; checks whether an attempt whose answer
//! was lost landed (FindMyPost → `SlackCheck`).
//!
//! Slack text is untrusted. It is made readable for display only (`<@U…>` → `@名前`, links, `&amp;`)
//! and never decides anything; the domain compares conversations, timestamps and IDs only.
//! kuvert never marks anything read in Slack (C4).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::{Duration, Instant};

use kuvert_core::domain::apply_to_source::{SlackAnswer, SlackCheck, SlackReply, SlackRequest};
use kuvert_core::domain::ingest_hermes::items_in_play;
use kuvert_core::domain::ingest_slack::{SlackMessage, SlackSignal};
use kuvert_core::domain::queue::{
    AuthProblem, DecisionQueue, Message as Line, SlackAccount, SlackConversation, Source,
};
use kuvert_core::domain::simple_types::{ItemId, SlackTs, Timestamp, UntrustedText};
use kuvert_slack::{Client, ConversationType, Error, Message, SearchMatch};

/// C6: on the first connect, the last 3 days are read.
pub const FIRST_READ: Duration = Duration::from_secs(3 * 24 * 60 * 60);
/// C5: after a send whose answer was lost, the conversation is read this long after.
pub const CHECK_AFTER: Duration = Duration::from_secs(30);
/// How long a method pauses after HTTP 429 when Slack sends no `Retry-After`.
const DEFAULT_PAUSE: Duration = Duration::from_secs(60);
/// Pages of search results read per poll (100 matches each).
const SEARCH_PAGES: u32 = 3;

/// Error codes that mean the reply's destination is gone (apply-to-source.md, RecordSlackReply).
const TARGET_GONE: &[&str] = &[
    "channel_not_found",
    "thread_not_found",
    "message_not_found",
    "is_archived",
    "not_in_channel",
    "restricted_action_thread_locked",
    "cannot_reply_to_message",
];
/// Error codes after which a write may have happened (Slack: "some aspect of the operation
/// succeeded before the error was raised").
const OUTCOME_UNKNOWN: &[&str] = &["internal_error", "fatal_error"];

/// Every page of a cursor-paged read: `read_all!(cursor => client.some_page(.., cursor, ..))`.
macro_rules! read_all {
    ($cursor:ident => $page:expr) => {{
        let mut out: Vec<Message> = Vec::new();
        let mut next: Option<String> = None;
        let mut result: Result<(), Error> = Ok(());
        for _ in 0..20 {
            let $cursor = next.as_deref();
            match $page.await {
                Ok(p) => {
                    out.extend(p.items);
                    match p.next_cursor {
                        Some(n) => next = Some(n),
                        None => break,
                    }
                }
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
        }
        result.map(|()| out)
    }};
}

/// A Slack `ts` for a time (`秒.マイクロ秒`).
pub fn ts_of(t: Timestamp) -> String {
    let ms = t.millis();
    format!("{}.{:06}", ms / 1000, (ms % 1000) * 1000)
}

/// Why the token no longer works, for 再認証が必要 (C8). `None` for other errors.
pub fn problem_of(e: &Error) -> Option<AuthProblem> {
    match e {
        Error::Unauthorized(code) => Some(AuthProblem::TokenRejected(code.clone())),
        Error::MissingScope { needed, .. } => Some(AuthProblem::ScopeMissing(
            needed.clone().unwrap_or_else(|| "?".to_owned()),
        )),
        Error::RateLimited { .. }
        | Error::NotFound(_)
        | Error::Api(_)
        | Error::Transport(_)
        | Error::NoAnswer(_)
        | Error::Decode(_) => None,
    }
}

/// Slack's answer to a post or a reaction → the domain's `SlackAnswer`, and how long to wait
/// before a resend (HTTP 429's `Retry-After`).
pub fn answer_of(result: &Result<(), Error>) -> (SlackAnswer, Option<Duration>) {
    let Err(e) = result else {
        return (SlackAnswer::SlackPosted, None);
    };
    if let Some(problem) = problem_of(e) {
        return (SlackAnswer::SlackAuthRejected(problem), None);
    }
    let answer = match e {
        Error::RateLimited { retry_after } => {
            return (SlackAnswer::SlackNotPosted, *retry_after);
        }
        Error::NotFound(_) => SlackAnswer::SlackTargetGone,
        Error::Api(code) if TARGET_GONE.contains(&code.as_str()) => SlackAnswer::SlackTargetGone,
        Error::Api(code) if OUTCOME_UNKNOWN.contains(&code.as_str()) => {
            SlackAnswer::SlackOutcomeUnknown
        }
        // A refusal (`msg_too_long`, `restricted_action`, …) posted nothing.
        Error::Api(_) | Error::Transport(_) => SlackAnswer::SlackNotPosted,
        Error::NoAnswer(_) | Error::Decode(_) => SlackAnswer::SlackOutcomeUnknown,
        Error::Unauthorized(_) | Error::MissingScope { .. } => SlackAnswer::SlackNotPosted,
    };
    (answer, None)
}

/// SendToSlack: one `chat.postMessage` (into the thread, or the DM when not threaded) or one
/// `reactions.add` on the newest message the item saw.
pub async fn send(client: &Client, request: &SlackRequest) -> (SlackAnswer, Option<Duration>) {
    let target = request.target();
    let channel = target.conversation.channel.as_str();
    let result = match request.reply() {
        SlackReply::PostReply(text) => client
            .post_message(
                channel,
                text.as_str(),
                target.conversation.thread_ts.as_ref().map(SlackTs::as_str),
            )
            .await
            .map(|_| ()),
        SlackReply::AddReaction(reaction) => {
            client
                .add_reaction(channel, target.latest.as_str(), reaction.name())
                .await
        }
    };
    answer_of(&result)
}

/// The text as Slack stores it: `&`, `<` and `>` escaped (formatting-message-text).
pub fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// FindMyPost: did the attempt land? A reply: my own message, posted at or after `since`, whose
/// text equals the sent text after Slack's escaping. A reaction: add it again (`already_reacted`
/// counts). `None` when Slack could not be read (the entry stays 届いたか分からない).
pub async fn find_my_post(
    client: &Client,
    request: &SlackRequest,
    me: &str,
    since: Timestamp,
) -> Option<SlackCheck> {
    let target = request.target();
    let channel = target.conversation.channel.as_str();
    match request.reply() {
        SlackReply::AddReaction(reaction) => {
            match client
                .add_reaction(channel, target.latest.as_str(), reaction.name())
                .await
            {
                Ok(()) => Some(SlackCheck::FoundMine),
                Err(_) => None,
            }
        }
        SlackReply::PostReply(text) => {
            let oldest = ts_of(since);
            let want = escaped(text.as_str());
            let messages = match &target.conversation.thread_ts {
                Some(parent) => {
                    read_all!(cursor => client.replies_page(channel, parent.as_str(), Some(&oldest), cursor))
                }
                None => {
                    read_all!(cursor => client.history_page(channel, Some(&oldest), cursor, 200))
                }
            };
            let since_ts = SlackTs::parse(&oldest).ok()?;
            let found = messages.ok()?.iter().any(|m| {
                m.user.as_deref() == Some(me)
                    && m.text == want
                    && SlackTs::parse(&m.ts).is_ok_and(|ts| ts >= since_ts)
            });
            Some(if found {
                SlackCheck::FoundMine
            } else {
                SlackCheck::NotFoundMine
            })
        }
    }
}

/// Mentions, channel references, links and escapes made readable (display only).
pub fn readable(text: &str, names: &HashMap<String, String>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('<') {
        out += &rest[..start];
        let Some(len) = rest[start..].find('>') else {
            out += &rest[start..];
            rest = "";
            break;
        };
        let inner = &rest[start + 1..start + len];
        let (target, label) = inner.split_once('|').unwrap_or((inner, ""));
        out += &match target.chars().next() {
            Some('@') => {
                let id = &target[1..];
                let name = names
                    .get(id)
                    .cloned()
                    .unwrap_or_else(|| label_or(label, id));
                format!("@{name}")
            }
            Some('#') => format!("#{}", label_or(label, &target[1..])),
            Some('!') => match target {
                "!here" | "!channel" | "!everyone" => format!("@{}", &target[1..]),
                _ => label_or(label, &target[1..]),
            },
            _ => label_or(label, target),
        };
        rest = &rest[start + len + 1..];
    }
    out += rest;
    out.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn label_or(label: &str, fallback: &str) -> String {
    if label.is_empty() {
        fallback.to_owned()
    } else {
        label.trim_start_matches('@').to_owned()
    }
}

/// User IDs mentioned as `<@U…>` in a text.
fn mentioned(text: &str) -> Vec<String> {
    text.split("<@")
        .skip(1)
        .filter_map(|s| {
            let end = s.find(['>', '|'])?;
            Some(s[..end].to_owned())
        })
        .collect()
}

/// The item ID: `sl-<channel>-<thread parent ts>-<ts>` (no parent for a DM's top level).
pub fn item_id(conversation: &SlackConversation, ts: &SlackTs) -> Option<ItemId> {
    let raw = match &conversation.thread_ts {
        Some(parent) => format!(
            "sl-{}-{}-{}",
            conversation.channel,
            parent.as_str(),
            ts.as_str()
        ),
        None => format!("sl-{}-{}", conversation.channel, ts.as_str()),
    };
    ItemId::parse(&raw).ok()
}

/// A conversation found by one of the reads, with what the item shows.
struct Found {
    conversation: SlackConversation,
    label: String,
    reason: &'static str,
    /// Only messages at or after this ts start an item (a mention's own ts on first discovery).
    from: Option<SlackTs>,
    messages: Vec<Message>,
}

/// What one poll saw.
pub struct Polled {
    pub signals: Vec<SlackSignal>,
}

/// The poller's memory between polls: user names and the methods paused by HTTP 429.
#[derive(Default)]
pub struct Poller {
    names: HashMap<String, String>,
    bots: BTreeSet<String>,
    paused: HashMap<&'static str, Instant>,
}

/// A read failed in a way that ends the poll.
enum Stop {
    Auth(AuthProblem),
    Unreachable,
}

impl Poller {
    fn paused(&self, method: &str) -> bool {
        self.paused
            .get(method)
            .is_some_and(|until| Instant::now() < *until)
    }

    /// Sort an error: 429 pauses the method (the read is skipped this time), auth stops the
    /// poll, NotFound is the caller's, anything else counts as unreachable.
    fn sort(
        &mut self,
        method: &'static str,
        e: Error,
        signals: &mut Vec<SlackSignal>,
    ) -> Result<(), Stop> {
        if let Some(problem) = problem_of(&e) {
            return Err(Stop::Auth(problem));
        }
        match e {
            Error::RateLimited { retry_after } => {
                self.paused.insert(
                    method,
                    Instant::now() + retry_after.unwrap_or(DEFAULT_PAUSE),
                );
                signals.push(SlackSignal::PollRateLimited);
                Ok(())
            }
            Error::NotFound(_) | Error::Api(_) | Error::Decode(_) => Ok(()),
            Error::Transport(_) | Error::NoAnswer(_) => Err(Stop::Unreachable),
            Error::Unauthorized(_) | Error::MissingScope { .. } => Ok(()),
        }
    }

    /// A user's display name (cached; the ID when it cannot be read).
    pub async fn name(&mut self, client: &Client, id: &str) -> String {
        if let Some(n) = self.names.get(id) {
            return n.clone();
        }
        if self.paused("users.info") {
            return id.to_owned();
        }
        match client.user(id).await {
            Ok(u) => {
                let name = u
                    .display_name
                    .clone()
                    .or(u.real_name.clone())
                    .unwrap_or(u.name.clone());
                if u.is_bot {
                    self.bots.insert(id.to_owned());
                }
                self.names.insert(id.to_owned(), name.clone());
                name
            }
            Err(Error::RateLimited { retry_after }) => {
                self.paused.insert(
                    "users.info",
                    Instant::now() + retry_after.unwrap_or(DEFAULT_PAUSE),
                );
                id.to_owned()
            }
            Err(_) => id.to_owned(),
        }
    }

    /// Read Slack once (ingest-slack.md「読み取り」1〜4) and return the signals, per conversation
    /// oldest first. `since` is where conversations without a cursor start (3 days back on the
    /// first connect); `workspace_url` builds the 「Slack で開く」 links.
    pub async fn poll(
        &mut self,
        client: &Client,
        db: &DecisionQueue,
        me: &SlackAccount,
        workspace_url: &str,
        since: Timestamp,
    ) -> Polled {
        let mut signals = Vec::new();
        match self
            .read(client, db, me, workspace_url, since, &mut signals)
            .await
        {
            Ok(()) => {}
            Err(Stop::Auth(problem)) => signals.push(SlackSignal::PollAuthFailed(problem)),
            Err(Stop::Unreachable) => signals.push(SlackSignal::PollUnreachable),
        }
        Polled { signals }
    }

    async fn read(
        &mut self,
        client: &Client,
        db: &DecisionQueue,
        me: &SlackAccount,
        workspace_url: &str,
        since: Timestamp,
        signals: &mut Vec<SlackSignal>,
    ) -> Result<(), Stop> {
        let covered = db.slack_covered().clone();
        let since_ts = ts_of(since);
        let oldest_for = |c: &SlackConversation| {
            covered
                .get(c)
                .map_or_else(|| since_ts.clone(), |t| t.as_str().to_owned())
        };
        let mut found: Vec<Found> = Vec::new();

        // 1. DMs (one-to-one and group).
        if !self.paused("conversations.list") && !self.paused("conversations.history") {
            let mut cursor: Option<String> = None;
            let mut dms = Vec::new();
            loop {
                match client
                    .conversations_page(
                        &[ConversationType::Im, ConversationType::Mpim],
                        cursor.as_deref(),
                    )
                    .await
                {
                    Ok(page) => {
                        dms.extend(page.items);
                        match page.next_cursor {
                            Some(c) => cursor = Some(c),
                            None => break,
                        }
                    }
                    Err(e) => {
                        self.sort("conversations.list", e, signals)?;
                        break;
                    }
                }
            }
            for dm in dms {
                let conversation = SlackConversation {
                    channel: dm.id.clone(),
                    thread_ts: None,
                };
                let label = if dm.is_im {
                    match &dm.user {
                        Some(u) => self.name(client, u).await,
                        None => dm.id.clone(),
                    }
                } else {
                    group_label(dm.name.as_deref().unwrap_or(&dm.id))
                };
                let reason = if dm.is_im { "DM" } else { "グループ DM" };
                let oldest = oldest_for(&conversation);
                let messages = match read_all!(c => client.history_page(&dm.id, Some(&oldest), c, 200))
                {
                    Ok(m) => m,
                    Err(e) => {
                        self.sort("conversations.history", e, signals)?;
                        continue;
                    }
                };
                // Threads inside the DM are conversations of their own.
                for parent in messages.iter().filter(|m| m.reply_count.unwrap_or(0) > 0) {
                    let Ok(parent_ts) = SlackTs::parse(&parent.ts) else {
                        continue;
                    };
                    let thread = SlackConversation {
                        channel: dm.id.clone(),
                        thread_ts: Some(parent_ts),
                    };
                    if let Some(f) = self
                        .thread(
                            client,
                            &thread,
                            &oldest_for(&thread),
                            &label,
                            reason,
                            None,
                            signals,
                        )
                        .await?
                    {
                        found.push(f);
                    }
                }
                found.push(Found {
                    conversation,
                    label,
                    reason,
                    from: None,
                    messages,
                });
            }
        }

        // 2. Mentions of me, and 3. replies in threads I wrote in.
        let after = chrono::DateTime::from_timestamp_millis(
            i64::try_from(since.millis().saturating_sub(24 * 60 * 60 * 1000)).unwrap_or(0),
        )
        .map_or_else(String::new, |d| d.format("%Y-%m-%d").to_string());
        let mut seen: BTreeSet<SlackConversation> = BTreeSet::new();
        for (query, reason) in [
            (format!("<@{}> after:{after}", me.user_id), "メンション"),
            (
                format!("from:<@{}> is:thread after:{after}", me.user_id),
                "スレッドの返信",
            ),
        ] {
            if self.paused("search.messages") {
                break;
            }
            let mut matches: Vec<SearchMatch> = Vec::new();
            for page in 1..=SEARCH_PAGES {
                match client.search_messages(&query, page).await {
                    Ok(p) => {
                        let last = p.page >= p.pages;
                        matches.extend(p.matches);
                        if last {
                            break;
                        }
                    }
                    Err(e) => {
                        self.sort("search.messages", e, signals)?;
                        break;
                    }
                }
            }
            for m in matches {
                if m.channel.is_im || m.channel.is_mpim {
                    continue;
                }
                let Ok(ts) = SlackTs::parse(&m.ts) else {
                    continue;
                };
                let parent = m
                    .thread_ts
                    .as_deref()
                    .and_then(|t| SlackTs::parse(t).ok())
                    .unwrap_or_else(|| ts.clone());
                let conversation = SlackConversation {
                    channel: m.channel.id.clone(),
                    thread_ts: Some(parent),
                };
                if !seen.insert(conversation.clone()) {
                    continue;
                }
                let first = !covered.contains_key(&conversation);
                let from = (reason == "メンション" && first).then_some(ts);
                let label = format!("#{}", m.channel.name);
                if let Some(f) = self
                    .thread(
                        client,
                        &conversation,
                        &oldest_for(&conversation),
                        &label,
                        reason,
                        from,
                        signals,
                    )
                    .await?
                {
                    found.push(f);
                }
            }
        }

        // Turn what was read into signals, per conversation oldest first.
        for f in &found {
            self.signals_of(client, f, &me.user_id, workspace_url, signals)
                .await;
        }

        // 4. Where each open item stands: answered by me, gone, or newer messages.
        let open: Vec<(ItemId, kuvert_core::domain::queue::SlackThreadRef)> = items_in_play(db)
            .into_iter()
            .filter(|i| i.source() == Source::Slack && !db.resolved_waits().contains(i.id()))
            .filter_map(|i| i.source_ref().slack().map(|r| (i.id().clone(), r.clone())))
            .collect();
        for (_, r) in open {
            let channel = r.conversation.channel.clone();
            let read = match &r.conversation.thread_ts {
                Some(parent) => {
                    if self.paused("conversations.replies") {
                        continue;
                    }
                    read_all!(c => client.replies_page(&channel, parent.as_str(), None, c))
                }
                None => {
                    if self.paused("conversations.history") {
                        continue;
                    }
                    let oldest = ts_of(Timestamp::from_millis(
                        r.latest.at().millis().saturating_sub(1000),
                    ));
                    read_all!(c => client.history_page(&channel, Some(&oldest), c, 200))
                }
            };
            let messages = match read {
                Ok(m) => m,
                Err(Error::NotFound(_)) => {
                    signals.push(SlackSignal::WaitAnswered {
                        conversation: r.conversation.clone(),
                        up_to: SlackTs::after_everything(),
                    });
                    continue;
                }
                Err(e) => {
                    let method = if r.conversation.thread_ts.is_some() {
                        "conversations.replies"
                    } else {
                        "conversations.history"
                    };
                    self.sort(method, e, signals)?;
                    continue;
                }
            };
            let latest = messages
                .iter()
                .find(|m| SlackTs::parse(&m.ts).is_ok_and(|ts| ts == r.latest));
            match latest {
                None => signals.push(SlackSignal::WaitAnswered {
                    conversation: r.conversation.clone(),
                    up_to: SlackTs::after_everything(),
                }),
                Some(m) => {
                    let reacted = m
                        .reactions
                        .iter()
                        .any(|x| x.users.iter().any(|u| u == &me.user_id));
                    if reacted {
                        signals.push(SlackSignal::WaitAnswered {
                            conversation: r.conversation.clone(),
                            up_to: r.latest.clone(),
                        });
                    }
                    let newer: Vec<Message> = messages
                        .iter()
                        .filter(|m| SlackTs::parse(&m.ts).is_ok_and(|ts| ts > r.latest))
                        .cloned()
                        .collect();
                    let f = Found {
                        conversation: r.conversation.clone(),
                        label: r.label.clone(),
                        reason: "",
                        from: None,
                        messages: newer,
                    };
                    self.signals_of(client, &f, &me.user_id, workspace_url, signals)
                        .await;
                }
            }
        }
        Ok(())
    }

    /// One thread from `oldest`. `None` when it is gone or paused.
    #[allow(clippy::too_many_arguments)]
    async fn thread(
        &mut self,
        client: &Client,
        conversation: &SlackConversation,
        oldest: &str,
        label: &str,
        reason: &'static str,
        from: Option<SlackTs>,
        signals: &mut Vec<SlackSignal>,
    ) -> Result<Option<Found>, Stop> {
        if self.paused("conversations.replies") {
            return Ok(None);
        }
        let Some(parent) = &conversation.thread_ts else {
            return Ok(None);
        };
        match read_all!(c => client.replies_page(&conversation.channel, parent.as_str(), Some(oldest), c))
        {
            Ok(messages) => Ok(Some(Found {
                conversation: conversation.clone(),
                label: label.to_owned(),
                reason,
                from,
                messages,
            })),
            Err(e) => {
                self.sort("conversations.replies", e, signals)?;
                Ok(None)
            }
        }
    }

    /// A conversation's messages → signals: my newest answer (WaitAnswered), then the other
    /// people's messages after it (MessageSeen), oldest first. Bots, apps and joins are skipped.
    async fn signals_of(
        &mut self,
        client: &Client,
        f: &Found,
        me: &str,
        workspace_url: &str,
        signals: &mut Vec<SlackSignal>,
    ) {
        let mut messages: BTreeMap<SlackTs, &Message> = BTreeMap::new();
        for m in &f.messages {
            let plain = m.subtype.is_none() || m.subtype.as_deref() == Some("thread_broadcast");
            if m.bot_id.is_some() || !plain {
                continue;
            }
            // A DM's top level holds thread parents only as messages; their replies are read as
            // the thread's own conversation.
            if let (None, Some(t)) = (&f.conversation.thread_ts, &m.thread_ts)
                && t != &m.ts
            {
                continue;
            }
            if let Ok(ts) = SlackTs::parse(&m.ts) {
                messages.insert(ts, m);
            }
        }
        let mine = messages
            .iter()
            .filter(|(_, m)| m.user.as_deref() == Some(me))
            .map(|(ts, _)| ts.clone())
            .next_back();
        if let Some(up_to) = &mine {
            signals.push(SlackSignal::WaitAnswered {
                conversation: f.conversation.clone(),
                up_to: up_to.clone(),
            });
        }
        for (ts, m) in messages {
            let Some(user) = m.user.as_deref() else {
                continue;
            };
            if user == me
                || mine.as_ref().is_some_and(|t| &ts <= t)
                || f.from.as_ref().is_some_and(|from| &ts < from)
            {
                continue;
            }
            let from = self.name(client, user).await;
            if self.bots.contains(user) {
                continue;
            }
            for id in mentioned(&m.text) {
                self.name(client, &id).await;
            }
            let Some(item_id) = item_id(&f.conversation, &ts) else {
                continue;
            };
            signals.push(SlackSignal::MessageSeen(Box::new(SlackMessage {
                conversation: f.conversation.clone(),
                item_id,
                line: Line {
                    from,
                    at: ts.at(),
                    text: UntrustedText::new(readable(&m.text, &self.names)),
                },
                label: f.label.clone(),
                permalink: permalink(workspace_url, &f.conversation, &ts),
                reason: if f.reason.is_empty() {
                    "Slack".to_owned()
                } else {
                    f.reason.to_owned()
                },
                ts,
            })));
        }
    }
}

/// A group DM's name (`mpdm-mika--taro--me-1`) → `mika, taro, me`.
fn group_label(name: &str) -> String {
    let inner = name.strip_prefix("mpdm-").unwrap_or(name);
    let inner = inner
        .rsplit_once('-')
        .filter(|(_, n)| n.chars().all(|c| c.is_ascii_digit()))
        .map_or(inner, |(head, _)| head);
    inner.split("--").collect::<Vec<_>>().join(", ")
}

/// 「Slack で開く」: `https://<workspace>/archives/<channel>/p<ts digits>` (and the thread).
pub fn permalink(workspace_url: &str, c: &SlackConversation, ts: &SlackTs) -> String {
    if workspace_url.is_empty() {
        return String::new();
    }
    let base = workspace_url.trim_end_matches('/');
    let digits: String = ts.as_str().chars().filter(char::is_ascii_digit).collect();
    match &c.thread_ts {
        Some(parent) => format!(
            "{base}/archives/{}/p{digits}?thread_ts={}&cid={}",
            c.channel,
            parent.as_str(),
            c.channel
        ),
        None => format!("{base}/archives/{}/p{digits}", c.channel),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_made_readable_for_display() {
        let names = HashMap::from([("U0EXAMPLE2".to_owned(), "mika".to_owned())]);
        assert_eq!(
            readable(
                "<@U0EXAMPLE2> see <#C0EXAMPLE1|general>, <https://example.com|the doc> &amp; <!here> a &lt;b&gt;",
                &names
            ),
            "@mika see #general, the doc & @here a <b>"
        );
        assert_eq!(readable("<@U0UNKNOWN>", &names), "@U0UNKNOWN");
        assert_eq!(readable("no tags", &names), "no tags");
    }

    #[test]
    fn the_sent_text_is_compared_after_slacks_escaping() {
        assert_eq!(escaped("a < b && c > d"), "a &lt; b &amp;&amp; c &gt; d");
    }

    #[test]
    fn answers_map_to_the_four_outcomes() {
        let a = |e: Error| answer_of(&Err(e)).0;
        assert_eq!(answer_of(&Ok(())).0, SlackAnswer::SlackPosted);
        assert_eq!(
            answer_of(&Err(Error::RateLimited {
                retry_after: Some(Duration::from_secs(7))
            })),
            (SlackAnswer::SlackNotPosted, Some(Duration::from_secs(7)))
        );
        assert_eq!(
            a(Error::Transport("refused".into())),
            SlackAnswer::SlackNotPosted
        );
        assert_eq!(
            a(Error::NoAnswer("timeout".into())),
            SlackAnswer::SlackOutcomeUnknown
        );
        assert_eq!(
            a(Error::Api("internal_error".into())),
            SlackAnswer::SlackOutcomeUnknown
        );
        assert_eq!(
            a(Error::Api("fatal_error".into())),
            SlackAnswer::SlackOutcomeUnknown
        );
        assert_eq!(
            a(Error::Api("is_archived".into())),
            SlackAnswer::SlackTargetGone
        );
        assert_eq!(
            a(Error::NotFound("thread_not_found".into())),
            SlackAnswer::SlackTargetGone
        );
        assert_eq!(
            a(Error::Unauthorized("token_revoked".into())),
            SlackAnswer::SlackAuthRejected(AuthProblem::TokenRejected("token_revoked".into()))
        );
        assert_eq!(
            a(Error::MissingScope {
                needed: Some("chat:write".into()),
                provided: None
            }),
            SlackAnswer::SlackAuthRejected(AuthProblem::ScopeMissing("chat:write".into()))
        );
    }

    #[test]
    fn ids_and_links_follow_the_conversation() {
        let parent = SlackTs::parse("1797412800.000100").unwrap();
        let ts = SlackTs::parse("1797412900.000200").unwrap();
        let thread = SlackConversation {
            channel: "C0EXAMPLE1".into(),
            thread_ts: Some(parent),
        };
        let dm = SlackConversation {
            channel: "D0EXAMPLE1".into(),
            thread_ts: None,
        };
        assert_eq!(
            item_id(&thread, &ts).unwrap().as_str(),
            "sl-C0EXAMPLE1-1797412800.000100-1797412900.000200"
        );
        assert_eq!(
            item_id(&dm, &ts).unwrap().as_str(),
            "sl-D0EXAMPLE1-1797412900.000200"
        );
        assert_eq!(
            permalink("https://example-co.slack.com/", &thread, &ts),
            "https://example-co.slack.com/archives/C0EXAMPLE1/p1797412900000200?thread_ts=1797412800.000100&cid=C0EXAMPLE1"
        );
        assert_eq!(group_label("mpdm-mika--taro--me-1"), "mika, taro, me");
        assert_eq!(
            ts_of(Timestamp::from_millis(1_797_412_900_123)),
            "1797412900.123000"
        );
    }
}
