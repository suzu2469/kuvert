//! スヌーズする（SnoozeItem）。
//!
//! 文書: docs/workflows/snooze-item.md
//! 仕様: docs/workflows/snooze-item.qnt（ステップ）、docs/workflows/decision-queue.qnt（状態の遷移・守る性質・シナリオ）

use super::dependencies::{Clock, QueueStore};
use super::queue::{
    Awaiting, Confirmation, DecisionQueue, Item, Operation, QueueEvent, Saved, SnoozeOption,
    index_of, is_snoozable, start_grace,
};
use super::simple_types::{ItemId, Timestamp};

/// 入力（SnoozeItemCommand）= 項目 AND スヌーズの選択肢
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnoozeItemCommand {
    pub item_id: ItemId,
    pub option: SnoozeOption,
}

/// 失敗（SnoozeItemError）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnoozeItemError {
    /// 確認ダイアログを開いている
    DialogIsOpen,
    /// 項目がキューにない
    NotInQueue,
    /// スヌーズできない種類（束ねたお知らせ）
    NotSnoozable,
}

/// 依存: スヌーズの時刻を求める（ResolveSnoozeTime）。答えは現在時刻より後
pub trait ResolveSnoozeTime {
    fn resolve(&self, option: SnoozeOption, now: Timestamp) -> Timestamp;
}

/// ステップ1: 確認中でないかを確かめる
pub fn ensure_no_dialog(db: &DecisionQueue) -> Result<&DecisionQueue, SnoozeItemError> {
    match db.awaiting() {
        Awaiting::NoDialog => Ok(db),
        Awaiting::Showing(_) => Err(SnoozeItemError::DialogIsOpen),
    }
}

/// ステップ2: 項目を読み込む（FindItem）
pub fn find_item<'a>(db: &'a DecisionQueue, id: &ItemId) -> Result<&'a Item, SnoozeItemError> {
    index_of(db.queue(), id)
        .and_then(|i| db.queue().get(i))
        .ok_or(SnoozeItemError::NotInQueue)
}

/// ステップ3: スヌーズできる種類かを確かめる
pub fn ensure_snoozable(target: &Item) -> Result<&Item, SnoozeItemError> {
    if is_snoozable(target.kind()) {
        Ok(target)
    } else {
        Err(SnoozeItemError::NotSnoozable)
    }
}

/// スヌーズする（SnoozeItem）: 確認中でない → 項目 → スヌーズできるか → 時刻を求める → 猶予を始める（確認なし）
pub fn snooze_item(
    db: &DecisionQueue,
    command: &SnoozeItemCommand,
    now: Timestamp,
    resolve: &impl ResolveSnoozeTime,
) -> Result<Saved, SnoozeItemError> {
    let db = ensure_no_dialog(db)?;
    let found = find_item(db, &command.item_id)?;
    let target = ensure_snoozable(found)?;
    let until = resolve.resolve(command.option, now);
    Ok(start_grace(
        db.clone(),
        target.clone(),
        Operation::SnoozeUntil {
            option: command.option,
            until,
        },
        Confirmation::NoDialogNeeded,
        now,
    ))
}

/// ワークフロー: 読み込み → 判断（snooze_item）→ 保存。失敗したら何も保存しない
pub fn run(
    store: &mut impl QueueStore,
    clock: &impl Clock,
    resolve: &impl ResolveSnoozeTime,
    command: &SnoozeItemCommand,
) -> Result<Vec<QueueEvent>, SnoozeItemError> {
    let saved = snooze_item(&store.load(), command, clock.now(), resolve)?;
    let events = saved.events().to_vec();
    store.save(saved);
    Ok(events)
}
