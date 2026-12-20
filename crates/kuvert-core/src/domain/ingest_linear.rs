//! 取り込む・Linear（IngestLinearNotifications）。
//!
//! 文書: docs/workflows/ingest-linear.md（通知の種類の表）
//! 仕様: docs/workflows/ingest-linear.qnt（ステップ）、docs/workflows/decision-queue.qnt（状態の遷移・守る性質・シナリオ）
//!
//! Linear を読む（FetchLinearNotifications）のは kuvert-runtime。読めた通知を腐敗防止層が `LinearNotification`
//! にして、ここへ `LinearPage` として渡す。Linear には何も書かない（A3）。

use super::queue::{
    AuthProblem, Connection, DecisionQueue, Item, ItemBody, ItemKind, Notice, Outage, Saved,
    Source, SourceRef, add_if_new,
};
use super::simple_types::{ItemId, LinearCursor, Timestamp, UntrustedText};

/// Linear の通知の種類（LinearNotificationType。API の `type`）。表は ingest-linear.md
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinearNotificationType {
    /// 担当になった（issueAssignedToYou）
    AssignedToYou,
    /// メンションされた（issueMention・issueCommentMention）
    Mentioned,
    /// 自分の課題へのコメント（issueNewComment）
    CommentOnYourIssue,
    /// 期限が近い・過ぎた（issueDue）
    Due,
    /// ブロックしている・されている（issueBlocking）
    Blocking,
    /// 自分の課題の状態が変わった（issueStatusChanged。合意 B7 で取り込まない）
    StatusChanged,
    /// リアクション（issueCommentReaction・issueReaction）
    Reacted,
    /// 購読している課題の更新・プロジェクトの更新・上にない種類
    NotIngested,
}

/// Linear の通知（腐敗防止層が API の応答から作る）。表示に使うもの（見出し・本文）は信頼できない入力で、
/// 項目の種類は通知の種類だけで決める
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinearNotification {
    /// 更新時刻（カーソルの順）
    pub updated_at: LinearCursor,
    /// 通知 ID から作った項目 ID
    pub item_id: ItemId,
    pub notification_type: LinearNotificationType,
    pub notification_id: String,
    pub url: Option<String>,
    pub received_at: Timestamp,
    pub notice: Notice,
    pub body: UntrustedText,
}

/// 依存の答え: 通知を読む（FetchLinearNotifications）。読めた通知はカーソルより後、古い順、途中を抜かさない
/// （もう処理した通知が混じってもよい）
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinearPage {
    Fetched(Vec<LinearNotification>),
    Unauthorized,
    Unreachable,
}

/// 失敗（IngestLinearError）。どちらも何も保存しない（次の定期の読み取りで、もう一度読む）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IngestLinearError {
    /// 再認証が必要なので読まない（再接続すると SourceReconnected で、すぐ読む）
    LinearNotConnected,
    /// つながらない（通信・Linear の障害）
    LinearUnreachable,
}

/// 通知の種類 → 項目の種類（ClassifyNotification）。取り込まない種類は「なし」
pub fn classify(t: LinearNotificationType) -> Option<ItemKind> {
    match t {
        LinearNotificationType::AssignedToYou
        | LinearNotificationType::Mentioned
        | LinearNotificationType::CommentOnYourIssue
        | LinearNotificationType::Due
        | LinearNotificationType::Blocking => Some(ItemKind::Issue),
        LinearNotificationType::StatusChanged
        | LinearNotificationType::Reacted
        | LinearNotificationType::NotIngested => None,
    }
}

/// 通知 → 項目（ToItem）。下書きも質問もない、破壊的でない課題
pub fn to_item(n: &LinearNotification) -> Item {
    Item::new(
        n.item_id.clone(),
        Source::Linear,
        n.received_at,
        n.notice.clone(),
        None,
        ItemBody::Issue {
            body: n.body.clone(),
        },
        SourceRef::Linear {
            notification_id: n.notification_id.clone(),
            url: n.url.clone(),
        },
    )
}

/// ステップ1: 接続しているかを確かめる（EnsureConnected）
pub fn ensure_connected(db: &DecisionQueue) -> Result<&DecisionQueue, IngestLinearError> {
    match db.sources().get(Source::Linear) {
        Connection::Connected => Ok(db),
        Connection::NeedsReauth(_) => Err(IngestLinearError::LinearNotConnected),
    }
}

/// ステップ3: 新しい項目を足し（AddIfNew。知っている項目は足さない）、カーソルを読んだ最後の通知まで進める（AdvanceCursor）
pub fn add_notifications(db: &DecisionQueue, notifications: &[LinearNotification]) -> Saved {
    let added =
        notifications.iter().fold(
            Saved::new(db.clone(), Vec::new()),
            |saved, n| match classify(n.notification_type) {
                Some(_) => add_if_new(saved, to_item(n)),
                None => saved,
            },
        );
    let last = notifications
        .iter()
        .map(|n| n.updated_at)
        .fold(db.linear_cursor(), |cursor, at| {
            Some(cursor.map_or(at, |c| c.max(at)))
        });
    let (next, events) = added.into_parts();
    Saved::new(next.with_linear_cursor(last), events)
}

/// 取り込む・Linear（IngestLinearNotifications）: 接続しているか → 読む → 新しい項目を足してカーソルを進める。
/// 認証が通らなければ、接続を「再認証が必要」にして終える（成功。読み取りは止まる）
pub fn ingest_linear(
    db: &DecisionQueue,
    page: &LinearPage,
    now: Timestamp,
) -> Result<Saved, IngestLinearError> {
    let db = ensure_connected(db)?;
    match page {
        LinearPage::Unreachable => Err(IngestLinearError::LinearUnreachable),
        LinearPage::Unauthorized => {
            let sources = db.sources().clone().set(
                Source::Linear,
                Connection::NeedsReauth(Outage {
                    since: now,
                    problem: AuthProblem::TokenRejected("unauthorized".to_string()),
                }),
            );
            Ok(Saved::new(db.clone().with_sources(sources), Vec::new()))
        }
        LinearPage::Fetched(notifications) => Ok(add_notifications(db, notifications)),
    }
}
