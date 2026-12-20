//! 取り込む・Slack（IngestSlackWaits）。
//!
//! 文書: docs/workflows/ingest-slack.md（どのメッセージを取り込むかの表、読み取りの順番）
//! 仕様: docs/workflows/ingest-slack.qnt（ステップ。関数の名前と順番はそろえてある）、
//!       docs/workflows/decision-queue.qnt（状態の遷移・守る性質・シナリオ）
//!
//! Slack を読むのは kuvert-runtime（腐敗防止層。search.messages・conversations.history・conversations.replies）。
//! ここに届くのは、それを Slack の知らせ（SlackSignal）に直したもの。同じ知らせが何度届いても、古い知らせが後から
//! 届いてもよい（会話のカーソルで捨てる）。メッセージの本文は信頼できない入力で、表示と AI への依頼にだけ使う。
//! Slack には何も書かない（既読にもしない。合意 C4）。

use super::ingest_hermes::items_in_play;
use super::queue::{
    AuthProblem, Awaiting, Connection, DecisionQueue, Item, ItemBody, Message, Notice, Outage,
    QueueEvent, ReactionPick, Saved, SlackConversation, SlackThreadRef, Source, SourceRef,
    UnconfirmedDraft, add_if_new,
};
use super::simple_types::{ItemId, SlackTs, Timestamp};

/// Slack のメッセージ（腐敗防止層が API の応答から作る。取り込む種類のメッセージだけ）。line・label・permalink・
/// reason は画面に出すだけ（送り手の名前・時刻・本文、会話の名前、リンク、理由の表示）
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlackMessage {
    pub conversation: SlackConversation,
    pub ts: SlackTs,
    /// 会話と、項目を始めたメッセージの ts から作った項目 ID（同じメッセージはいつも同じ ID）
    pub item_id: ItemId,
    pub line: Message,
    pub label: String,
    pub permalink: String,
    /// 理由の表示（DM、グループ DM、メンション、スレッドの返信）
    pub reason: String,
}

/// Slack の知らせ（SlackSignal）
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SlackSignal {
    /// 他の人のメッセージを見た（新しい待ち、または待ちの更新）
    MessageSeen(Box<SlackMessage>),
    /// 自分が Slack で答えた（up_to の ts までのメッセージに答えた）、またはメッセージ・スレッドが消えた
    /// （up_to は `SlackTs::after_everything`）
    WaitAnswered {
        conversation: SlackConversation,
        up_to: SlackTs,
    },
    /// 認証が通らない・権限が足りない（invalid_auth・token_revoked・account_inactive・missing_scope）。理由つき
    PollAuthFailed(AuthProblem),
    /// 回数の制限（HTTP 429。Retry-After まで待つ）
    PollRateLimited,
    /// つながらない（通信・Slack の障害）
    PollUnreachable,
}

/// 失敗（IngestSlackError）。どれも何も保存しない
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IngestSlackError {
    /// 再認証が必要なので読まない（再接続すると SourceReconnected で、すぐ読む）
    SlackNotConnected,
    /// もう項目にしたメッセージ（読む範囲の重なり、古い知らせ）
    AlreadyCovered,
    /// この会話の項目は猶予中（見せたものを確定するまで変えない。猶予の後の読み取りが拾い直す）
    SlackItemBusy,
    /// 答えた会話に、開いている項目がない（もう片付けた、知らない会話）
    NoOpenSlackWait,
    /// 答えた後に、また他の人のメッセージがある（項目は開いたまま）
    NewerMessageWaiting,
    /// 回数の制限
    SlackRateLimited,
    /// つながらない
    SlackUnreachable,
}

/// メッセージの会話の参照（そのメッセージを最新として見る）
pub fn ref_of(m: &SlackMessage) -> SlackThreadRef {
    SlackThreadRef {
        conversation: m.conversation.clone(),
        latest: m.ts.clone(),
        label: m.label.clone(),
        permalink: m.permalink.clone(),
    }
}

/// メッセージ → 項目（ToItem）。下書きは空、リアクションは未選択、破壊的でないスレッド。メッセージは表示に持つ
pub fn to_item(m: &SlackMessage) -> Item {
    Item::new(
        m.item_id.clone(),
        Source::Slack,
        m.line.at,
        Notice {
            title: m.label.clone(),
            reason: m.reason.clone(),
            why: m.reason.clone(),
            who: m.line.from.clone(),
            crumbs: Vec::new(),
            reference: m.label.clone(),
            url: Some(m.permalink.clone()).filter(|u| !u.is_empty()),
            props: Vec::new(),
            confirm: None,
        },
        None,
        ItemBody::Thread {
            messages: vec![m.line.clone()],
            draft: UnconfirmedDraft::new(""),
            reaction: ReactionPick::NoReactionPicked,
        },
        SourceRef::Slack(ref_of(m)),
    )
}

/// 項目が、この Slack の会話のものか
pub fn is_for(target: &Item, conversation: &SlackConversation) -> bool {
    target
        .source_ref()
        .slack()
        .is_some_and(|r| &r.conversation == conversation)
}

/// 項目が見た最新のメッセージの ts（Slack の項目でなければ、なし。仕様の 0）
pub fn latest_of(target: &Item) -> Option<&SlackTs> {
    target.source_ref().slack().map(|r| &r.latest)
}

/// 会話のカーソル（どの ts までのメッセージを項目にしたか。まだなければ、なし）
pub fn covered_up_to<'a>(
    db: &'a DecisionQueue,
    conversation: &SlackConversation,
) -> Option<&'a SlackTs> {
    db.slack_covered().get(conversation)
}

/// 会話の、キュー・スヌーズ中にある項目
pub fn waiting_items_for<'a>(
    db: &'a DecisionQueue,
    conversation: &SlackConversation,
) -> Vec<&'a Item> {
    db.queue()
        .iter()
        .chain(db.snoozed().iter().map(|s| s.item()))
        .filter(|item| is_for(item, conversation))
        .collect()
}

/// 会話の項目が猶予中か
pub fn is_pending_for(db: &DecisionQueue, conversation: &SlackConversation) -> bool {
    match db.pending() {
        super::queue::PendingSlot::NothingPending => false,
        super::queue::PendingSlot::GraceRunning(p) => is_for(p.item(), conversation),
    }
}

/// 項目が新しいメッセージを見たことにする（下書き・選んだリアクション・後回しはそのまま。メッセージの表示は足す）
pub fn with_latest(target: Item, m: &SlackMessage) -> Item {
    target.with_latest(ref_of(m), m.line.clone())
}

/// ステップ1: 接続しているかを確かめる（EnsureConnected）
pub fn ensure_connected(db: &DecisionQueue) -> Result<&DecisionQueue, IngestSlackError> {
    match db.sources().get(Source::Slack) {
        Connection::Connected => Ok(db),
        Connection::NeedsReauth(_) => Err(IngestSlackError::SlackNotConnected),
    }
}

/// 待ちを更新する（UpdateWait）。キュー・スヌーズ中の項目に新しいメッセージを見せ、その項目の提案を捨て
/// （古いメッセージに向けて作った提案だから）、その項目の確認ダイアログを閉じる（見せたものが古くなったから）。
/// 項目の場所と並びは変えない。提案を作り直すために ItemIngested を出す
pub fn update_wait(db: &DecisionQueue, m: &SlackMessage) -> Saved {
    let conversation = &m.conversation;
    let updated: Vec<ItemId> = waiting_items_for(db, conversation)
        .into_iter()
        .map(|item| item.id().clone())
        .collect();
    let queue = db
        .queue()
        .iter()
        .cloned()
        .map(|item| {
            if is_for(&item, conversation) {
                with_latest(item, m)
            } else {
                item
            }
        })
        .collect();
    let snoozed = db
        .snoozed()
        .iter()
        .cloned()
        .map(|mut s| {
            if is_for(&s.item, conversation) {
                s.item = with_latest(s.item, m);
            }
            s
        })
        .collect();
    let mut proposals = db.proposals().clone();
    for id in &updated {
        proposals.remove(id);
    }
    let awaiting = match db.awaiting() {
        Awaiting::Showing(preview) if is_for(preview.item(), conversation) => Awaiting::NoDialog,
        other @ (Awaiting::Showing(_) | Awaiting::NoDialog) => other.clone(),
    };
    Saved::new(
        db.clone()
            .with_queue(queue)
            .with_snoozed(snoozed)
            .with_proposals(proposals)
            .with_awaiting(awaiting)
            .with_slack_covered(conversation.clone(), m.ts.clone()),
        updated.into_iter().map(QueueEvent::ItemIngested).collect(),
    )
}

/// メッセージを見た（AddOrUpdateWait）: もう項目にした → 捨てる。キュー・スヌーズ中に項目がある → 更新する。
/// 猶予中 → 今は変えない。どこにもない（確定済み・解消済みだけ、または初めての会話）→ 新しい項目を足す
pub fn message_seen(db: &DecisionQueue, m: &SlackMessage) -> Result<Saved, IngestSlackError> {
    if covered_up_to(db, &m.conversation).is_some_and(|covered| m.ts <= *covered) {
        Err(IngestSlackError::AlreadyCovered)
    } else if !waiting_items_for(db, &m.conversation).is_empty() {
        Ok(update_wait(db, m))
    } else if is_pending_for(db, &m.conversation) {
        Err(IngestSlackError::SlackItemBusy)
    } else {
        Ok(add_if_new(
            Saved::new(
                db.clone()
                    .with_slack_covered(m.conversation.clone(), m.ts.clone()),
                Vec::new(),
            ),
            to_item(m),
        ))
    }
}

/// 自分が答えた（ResolveIfAnswered）: 会話の開いている項目（キュー・スヌーズ中・猶予中で、まだ解消していないもの）を
/// 探し、項目が見た最新のメッセージに答えていれば解消にする
pub fn wait_answered(
    db: &DecisionQueue,
    conversation: &SlackConversation,
    up_to: &SlackTs,
) -> Result<Saved, IngestSlackError> {
    let open = items_in_play(db)
        .into_iter()
        .find(|item| is_for(item, conversation) && !db.resolved_waits().contains(item.id()))
        .ok_or(IngestSlackError::NoOpenSlackWait)?;
    if latest_of(open).is_some_and(|latest| latest > up_to) {
        Err(IngestSlackError::NewerMessageWaiting)
    } else {
        Ok(Saved::new(db.clone().resolve_wait(open.id()), Vec::new()))
    }
}

/// 取り込む・Slack（IngestSlackWaits）: 接続しているか → 知らせごとに 足す・更新する・解消にする。
/// 認証が通らなければ、接続を「再認証が必要」（理由つき）にして終える（成功。読み取りは止まる）
pub fn ingest_slack(
    db: &DecisionQueue,
    signal: &SlackSignal,
    now: Timestamp,
) -> Result<Saved, IngestSlackError> {
    let db = ensure_connected(db)?;
    match signal {
        SlackSignal::PollAuthFailed(problem) => {
            let sources = db.sources().clone().set(
                Source::Slack,
                Connection::NeedsReauth(Outage {
                    since: now,
                    problem: problem.clone(),
                }),
            );
            Ok(Saved::new(db.clone().with_sources(sources), Vec::new()))
        }
        SlackSignal::PollRateLimited => Err(IngestSlackError::SlackRateLimited),
        SlackSignal::PollUnreachable => Err(IngestSlackError::SlackUnreachable),
        SlackSignal::MessageSeen(m) => message_seen(db, m),
        SlackSignal::WaitAnswered {
            conversation,
            up_to,
        } => wait_answered(db, conversation, up_to),
    }
}
