//! 後回しにする（SkipItem）。
//!
//! 文書: docs/workflows/skip-item.md
//! 仕様: docs/workflows/skip-item.qnt（ステップ）、docs/workflows/decision-queue.qnt（状態の遷移・守る性質・シナリオ）

use super::queue::{Awaiting, DecisionQueue, Saved, index_of};
use super::simple_types::ItemId;

/// 失敗（SkipItemError）。どちらも何も保存しない
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipItemError {
    /// 確認ダイアログを開いている
    SkipDialogOpen,
    /// 項目がキューにない
    SkipItemNotInQueue,
}

/// 後回しにする（SkipItem）: 確認中でない → 項目 → キューの最後へ回し、後回しの印を付ける。
/// 猶予中の操作・監査ログ・提案は変えず、イベントも出さない
pub fn skip_item(db: &DecisionQueue, id: &ItemId) -> Result<Saved, SkipItemError> {
    match db.awaiting() {
        Awaiting::Showing(_) => Err(SkipItemError::SkipDialogOpen),
        Awaiting::NoDialog => {
            let index = index_of(db.queue(), id).ok_or(SkipItemError::SkipItemNotInQueue)?;
            let mut queue = db.queue().to_vec();
            let item = queue.remove(index);
            queue.push(item.into_skipped());
            Ok(Saved::new(db.clone().with_queue(queue), Vec::new()))
        }
    }
}
