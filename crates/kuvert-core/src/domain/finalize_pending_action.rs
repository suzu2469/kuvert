//! 猶予が切れて確定する（FinalizePendingAction）。
//!
//! 文書: docs/workflows/finalize-pending-action.md
//! 仕様: docs/workflows/finalize-pending-action.qnt（ステップ）、docs/workflows/decision-queue.qnt（状態の遷移・守る性質・シナリオ）

use super::dependencies::{Clock, QueueStore};
use super::queue::{
    DecisionQueue, PendingAction, PendingSlot, QueueEvent, Saved, finalize_current,
};
use super::simple_types::Timestamp;

/// 失敗（FinalizeError）。どちらも「まだ確定するものがない」で、何も保存しない
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FinalizeError {
    NothingToFinalize,
    GraceNotOver,
}

/// ステップ1: 猶予中の操作を読み込む
pub fn find_pending(db: &DecisionQueue) -> Result<&PendingAction, FinalizeError> {
    match db.pending() {
        PendingSlot::NothingPending => Err(FinalizeError::NothingToFinalize),
        PendingSlot::GraceRunning(p) => Ok(p.as_ref()),
    }
}

/// ステップ2: 猶予の終わりを過ぎたかを確かめる（現在時刻 ≧ 猶予の終わり）
pub fn ensure_grace_over(
    p: &PendingAction,
    now: Timestamp,
) -> Result<&PendingAction, FinalizeError> {
    if now >= p.ends_at() {
        Ok(p)
    } else {
        Err(FinalizeError::GraceNotOver)
    }
}

/// 猶予が切れて確定する（FinalizePendingAction）: 猶予中の操作 → 猶予の終わりを過ぎたか → 確定する（FinalizePending。共通）
pub fn finalize_pending_action(db: &DecisionQueue, now: Timestamp) -> Result<Saved, FinalizeError> {
    let p = find_pending(db)?;
    ensure_grace_over(p, now)?;
    Ok(finalize_current(db.clone()))
}

/// ワークフロー: 読み込み → 判断（finalize_pending_action）→ 保存。失敗したら何も保存しない
pub fn run(
    store: &mut impl QueueStore,
    clock: &impl Clock,
) -> Result<Vec<QueueEvent>, FinalizeError> {
    let saved = finalize_pending_action(&store.load(), clock.now())?;
    let events = saved.events().to_vec();
    store.save(saved);
    Ok(events)
}
