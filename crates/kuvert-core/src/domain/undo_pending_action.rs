//! 取り消す（UndoPendingAction）。
//!
//! 文書: docs/workflows/undo-pending-action.md
//! 仕様: docs/workflows/undo-pending-action.qnt（ステップ）、docs/workflows/decision-queue.qnt（状態の遷移・守る性質・シナリオ）

use super::dependencies::{Clock, QueueStore};
use super::queue::{DecisionQueue, PendingAction, PendingSlot, QueueEvent, Saved};
use super::simple_types::Timestamp;

/// 失敗（UndoError）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UndoError {
    /// 猶予中の操作がない（確定した操作は取り消せない）
    NothingToUndo,
    /// 猶予の終わりを過ぎている
    GraceExpired,
}

/// ステップ1: 猶予中の操作を読み込む
pub fn find_pending(db: &DecisionQueue) -> Result<&PendingAction, UndoError> {
    match db.pending() {
        PendingSlot::NothingPending => Err(UndoError::NothingToUndo),
        PendingSlot::GraceRunning(p) => Ok(p.as_ref()),
    }
}

/// ステップ2: 猶予の間かを確かめる（現在時刻 < 猶予の終わり）
pub fn ensure_within_grace(p: &PendingAction, now: Timestamp) -> Result<&PendingAction, UndoError> {
    if now < p.ends_at() {
        Ok(p)
    } else {
        Err(UndoError::GraceExpired)
    }
}

/// 取り消す（UndoPendingAction）: 猶予中の操作 → 猶予の間か → 項目を元の位置に戻し、記録を取り消しにする（PendingAction → UndoneAction）
pub fn undo_pending_action(db: &DecisionQueue, now: Timestamp) -> Result<Saved, UndoError> {
    let found = find_pending(db)?;
    let p = ensure_within_grace(found, now)?;
    let undone = p.clone().undo();
    Ok(Saved::new(db.clone().into_undone(undone), Vec::new()))
}

/// ワークフロー: 読み込み → 判断（undo_pending_action）→ 保存。失敗したら何も保存しない
pub fn run(store: &mut impl QueueStore, clock: &impl Clock) -> Result<Vec<QueueEvent>, UndoError> {
    let saved = undo_pending_action(&store.load(), clock.now())?;
    let events = saved.events().to_vec();
    store.save(saved);
    Ok(events)
}
