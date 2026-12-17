//! スヌーズが明ける（WakeSnoozedItems）。
//!
//! 文書: docs/workflows/wake-snoozed-items.md
//! 仕様: docs/workflows/wake-snoozed-items.qnt、docs/workflows/decision-queue.qnt（状態の遷移・守る性質・シナリオ）

use super::dependencies::{Clock, QueueStore};
use super::queue::{DecisionQueue, Saved};
use super::simple_types::Timestamp;

/// スヌーズが明ける（WakeSnoozedItems）: 時刻が来た（いつまで ≦ 現在時刻）スヌーズ中の項目を、キューの最後に戻す。失敗はない
pub fn wake_snoozed_items(db: &DecisionQueue, now: Timestamp) -> Saved {
    Saved::new(db.clone().into_woken(now), Vec::new())
}

/// ワークフロー: 読み込み → 判断（wake_snoozed_items）→ 保存。戻した項目の数を返す
pub fn run(store: &mut impl QueueStore, clock: &impl Clock) -> usize {
    let before = store.load();
    let saved = wake_snoozed_items(&before, clock.now());
    let woken = saved
        .db()
        .queue()
        .len()
        .saturating_sub(before.queue().len());
    store.save(saved);
    woken
}
