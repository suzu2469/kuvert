//! ソースに再接続する（ReconnectSource）。
//!
//! 文書: docs/workflows/reconnect-source.md
//! 仕様: docs/workflows/reconnect-source.qnt（ステップ）、docs/workflows/decision-queue.qnt（状態の遷移・守る性質・シナリオ）
//!
//! 再認証（API キー・トークンの入れ直し）は kuvert-runtime。Slack は貼ったトークンで `auth.test` を呼び、その持ち主
//! （ワークスペースとユーザー）を答えにする。前と同じ持ち主のときだけ通す（合意 C8）。

use super::queue::{Connection, DecisionQueue, QueueEvent, Saved, SlackAccount, Source};

/// 依存の答え: 再認証する（Reauthenticate）= 通った（Linear・Hermes）OR 通らなかった
///   OR Slack のトークンが通った（その持ち主）
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReauthResult {
    ReauthSucceeded,
    ReauthRejected,
    SlackTokenOf(SlackAccount),
}

/// 失敗（ReconnectError）。どれも何も保存しない
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReconnectError {
    /// もう接続している
    AlreadyConnected,
    /// 再認証が通らなかった
    ReauthFailed,
    /// Slack: 貼ったトークンが、前と別のワークスペース・ユーザーのもの
    DifferentSlackAccount,
}

/// ステップ1: 接続の状態を読み込み、再認証が必要かを確かめる
pub fn ensure_needs_reauth(db: &DecisionQueue, source: Source) -> Result<Source, ReconnectError> {
    match db.sources().get(source) {
        Connection::Connected => Err(ReconnectError::AlreadyConnected),
        Connection::NeedsReauth(_) => Ok(source),
    }
}

/// ステップ2: 再認証の答えを確かめる（CheckReauth）。通らなければ失敗。Slack は持ち主のあるトークンだけで、
/// 前と同じ持ち主のときだけ通す。初めてなら持ち主を覚える。答えは、保存する Slack の接続先
pub fn check_reauth(
    db: &DecisionQueue,
    source: Source,
    reauth: &ReauthResult,
) -> Result<Option<SlackAccount>, ReconnectError> {
    match reauth {
        ReauthResult::ReauthRejected => Err(ReconnectError::ReauthFailed),
        ReauthResult::ReauthSucceeded => {
            if source == Source::Slack {
                Err(ReconnectError::ReauthFailed)
            } else {
                Ok(db.slack_account().cloned())
            }
        }
        ReauthResult::SlackTokenOf(owner) => {
            if source != Source::Slack {
                Err(ReconnectError::ReauthFailed)
            } else {
                match db.slack_account() {
                    None => Ok(Some(owner.clone())),
                    Some(account) => {
                        if account.same_owner(owner) {
                            Ok(Some(account.clone()))
                        } else {
                            Err(ReconnectError::DifferentSlackAccount)
                        }
                    }
                }
            }
        }
    }
}

/// ソースに再接続する（ReconnectSource）: 再認証が必要か → 再認証の答え（Slack は同じ持ち主か）→ 接続済みとして
/// 保存し、SourceReconnected を出す
pub fn reconnect_source(
    db: &DecisionQueue,
    source: Source,
    reauth: &ReauthResult,
) -> Result<Saved, ReconnectError> {
    let source = ensure_needs_reauth(db, source)?;
    let account = check_reauth(db, source, reauth)?;
    let sources = db.sources().clone().set(source, Connection::Connected);
    Ok(Saved::new(
        db.clone().with_sources(sources).with_slack_account(account),
        vec![QueueEvent::SourceReconnected(source)],
    ))
}
