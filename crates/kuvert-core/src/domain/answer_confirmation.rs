//! 送る前の確認に答える（AnswerConfirmation）。
//!
//! 文書: docs/workflows/answer-confirmation.md
//! 仕様: docs/workflows/answer-confirmation.qnt（ステップ）、docs/workflows/decision-queue.qnt（状態の遷移・守る性質・シナリオ）

use super::dependencies::{Clock, QueueStore};
use super::queue::{
    Awaiting, DecisionQueue, Item, Preview, QueueEvent, Saved, index_of, start_grace,
};
use super::simple_types::Timestamp;

/// 入力（ConfirmationAnswer）= 確定へ進める OR やめる
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmationAnswer {
    Proceed,
    Cancel,
}

/// 失敗（AnswerConfirmationError）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnswerConfirmationError {
    /// 確認ダイアログを開いていない
    NoConfirmationOpen,
    /// 見せていた項目が、もうキューにない
    ItemNoLongerInQueue,
}

/// ステップ1: 確認待ちを読み込む（FindPreview）
pub fn find_preview(db: &DecisionQueue) -> Result<&Preview, AnswerConfirmationError> {
    match db.awaiting() {
        Awaiting::NoDialog => Err(AnswerConfirmationError::NoConfirmationOpen),
        Awaiting::Showing(preview) => Ok(preview.as_ref()),
    }
}

/// ステップ3: 項目がまだキューにあるかを確かめる
pub fn find_current_item<'a>(
    db: &'a DecisionQueue,
    preview: &Preview,
) -> Result<&'a Item, AnswerConfirmationError> {
    index_of(db.queue(), preview.item().id())
        .and_then(|i| db.queue().get(i))
        .ok_or(AnswerConfirmationError::ItemNoLongerInQueue)
}

/// 送る前の確認に答える（AnswerConfirmation）
/// やめる: 確認待ちを閉じるだけ（項目はキューに残る）
/// 進める: 見せた中身のまま、確認済み（Preview → ConfirmedAction）として猶予を始める
pub fn answer_confirmation(
    db: &DecisionQueue,
    answer: ConfirmationAnswer,
    now: Timestamp,
) -> Result<Saved, AnswerConfirmationError> {
    let preview = find_preview(db)?;
    match answer {
        ConfirmationAnswer::Cancel => Ok(Saved::new(
            db.clone().with_awaiting(Awaiting::NoDialog),
            Vec::new(),
        )),
        ConfirmationAnswer::Proceed => {
            let current = find_current_item(db, preview)?;
            let (target, operation, confirmation) =
                preview.clone().confirm(current.clone()).into_grace();
            Ok(start_grace(
                db.clone(),
                target,
                operation,
                confirmation,
                now,
            ))
        }
    }
}

/// ワークフロー: 読み込み → 判断（answer_confirmation）→ 保存。失敗したら何も保存しない
pub fn run(
    store: &mut impl QueueStore,
    clock: &impl Clock,
    answer: ConfirmationAnswer,
) -> Result<Vec<QueueEvent>, AnswerConfirmationError> {
    let saved = answer_confirmation(&store.load(), answer, clock.now())?;
    let events = saved.events().to_vec();
    store.save(saved);
    Ok(events)
}
