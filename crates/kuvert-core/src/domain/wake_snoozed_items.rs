//! スヌーズが明ける（WakeSnoozedItems）。
//!
//! 文書: docs/workflows/wake-snoozed-items.md
//! 仕様: docs/workflows/wake-snoozed-items.qnt、docs/workflows/decision-queue.qnt（状態の遷移・守る性質・シナリオ）

use super::queue::{DecisionQueue, Saved};
use super::simple_types::Timestamp;

/// スヌーズが明ける（WakeSnoozedItems）: 時刻が来た（いつまで ≦ 現在時刻）スヌーズ中の項目を、キューの最後に戻す。失敗はない
pub fn wake_snoozed_items(db: &DecisionQueue, now: Timestamp) -> Saved {
    Saved::new(db.clone().into_woken(now), Vec::new())
}
