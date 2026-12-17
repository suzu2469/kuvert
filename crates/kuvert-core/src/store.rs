//! 依存の実装: 判断待ちキューの保存先（メモリ）とアウトボックス。
//!
//! 保存は状態とイベントを一緒に書く（1つのトランザクション）。今回のアプリは外部へ何も送らないので、
//! アウトボックスのイベントは貯めるだけ（各サービスに反映する、は未決。docs/workflows/apply-to-source.md）。

use crate::domain::dependencies::QueueStore;
use crate::domain::queue::{DecisionQueue, QueueEvent, Saved};

#[derive(Clone, Debug)]
pub struct InMemoryQueue {
    db: DecisionQueue,
    outbox: Vec<QueueEvent>,
}

impl InMemoryQueue {
    pub fn new(db: DecisionQueue) -> InMemoryQueue {
        InMemoryQueue {
            db,
            outbox: Vec::new(),
        }
    }

    /// 今の状態（読むだけ）
    pub fn db(&self) -> &DecisionQueue {
        &self.db
    }

    pub fn outbox(&self) -> &[QueueEvent] {
        &self.outbox
    }

    /// ワークフローではない世界の変化（下書きの編集、回答の入力、設定）を書く
    pub fn change(&mut self, f: impl FnOnce(DecisionQueue) -> DecisionQueue) {
        self.db = f(self.db.clone());
    }
}

impl QueueStore for InMemoryQueue {
    fn load(&self) -> DecisionQueue {
        self.db.clone()
    }

    fn save(&mut self, saved: Saved) {
        let (db, events) = saved.into_parts();
        self.db = db;
        self.outbox.extend(events);
    }
}
