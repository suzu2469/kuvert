//! ソースに再接続する（ReconnectSource）。
//!
//! 文書: docs/workflows/reconnect-source.md
//! 仕様: docs/workflows/reconnect-source.qnt（ステップ）、docs/workflows/decision-queue.qnt（状態の遷移・守る性質・シナリオ）

use super::dependencies::QueueStore;
use super::queue::{Connection, DecisionQueue, QueueEvent, Saved, Source};

/// 依存の答え: 再認証する（Reauthenticate）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReauthResult {
    ReauthSucceeded,
    ReauthRejected,
}

/// 依存: 再認証する（Reauthenticate。OAuth、API キーの入れ直し、キーチェーン）
pub trait Reauthenticate {
    fn reauthenticate(&self, source: Source) -> ReauthResult;
}

/// 失敗（ReconnectError）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReconnectError {
    /// もう接続している
    AlreadyConnected,
    /// 再認証が通らなかった
    ReauthFailed,
}

/// ステップ1: 接続の状態を読み込み、再認証が必要かを確かめる
pub fn ensure_needs_reauth(db: &DecisionQueue, source: Source) -> Result<Source, ReconnectError> {
    match db.sources().get(source) {
        Connection::Connected => Err(ReconnectError::AlreadyConnected),
        Connection::NeedsReauth(_) => Ok(source),
    }
}

/// ソースに再接続する（ReconnectSource）: 再認証が必要か → 再認証の答え → 接続済みとして保存し、SourceReconnected を出す
pub fn reconnect_source(
    db: &DecisionQueue,
    source: Source,
    reauth: ReauthResult,
) -> Result<Saved, ReconnectError> {
    let source = ensure_needs_reauth(db, source)?;
    match reauth {
        ReauthResult::ReauthRejected => Err(ReconnectError::ReauthFailed),
        ReauthResult::ReauthSucceeded => {
            let sources = db.sources().clone().set(source, Connection::Connected);
            Ok(Saved::new(
                db.clone().with_sources(sources),
                vec![QueueEvent::SourceReconnected(source)],
            ))
        }
    }
}

/// ワークフロー: 読み込み → 再認証が必要か → 再認証する（依存）→ 判断（reconnect_source）→ 保存。失敗したら何も保存しない
pub fn run(
    store: &mut impl QueueStore,
    reauthenticate: &impl Reauthenticate,
    source: Source,
) -> Result<Vec<QueueEvent>, ReconnectError> {
    let db = store.load();
    let source = ensure_needs_reauth(&db, source)?;
    let saved = reconnect_source(&db, source, reauthenticate.reauthenticate(source))?;
    let events = saved.events().to_vec();
    store.save(saved);
    Ok(events)
}
