//! 保存先とワークフローをつなぐ口（Engine）。画面（Session）はこれだけを知る。
//!
//! 本物は kuvert-runtime（SQLite、別スレッド、外部の呼び出し）。`MemoryEngine` はメモリに置くだけの実装で、
//! 外部の呼び出し（Request）はしない（テスト用）。

use crate::command::{Change, Command, Request, WorkflowError, change, execute};
use crate::domain::queue::{DecisionQueue, QueueEvent};
use crate::domain::simple_types::Timestamp;

pub trait Engine {
    /// 1回のワークフロー: 判断して、成功なら状態とイベントをまとめて保存する。失敗なら何も保存しない
    fn execute(
        &mut self,
        command: Command,
        now: Timestamp,
    ) -> Result<Vec<QueueEvent>, WorkflowError>;
    /// 世界の変化を保存する
    fn change(&mut self, change: Change);
    /// 外部の呼び出しが要る頼みごと（結果は後で状態に現れる）
    fn request(&mut self, request: Request);
    /// 今の状態
    fn db(&self) -> &DecisionQueue;
    /// 保存先の最新を読み直す（取り込みや提案で変わった）。変わったら true
    fn sync(&mut self) -> bool;
}

/// メモリに置くだけの Engine（テスト用。外部へは何もしない）
#[derive(Clone, Debug)]
pub struct MemoryEngine {
    db: DecisionQueue,
    outbox: Vec<QueueEvent>,
    requests: Vec<Request>,
}

impl MemoryEngine {
    pub fn new(db: DecisionQueue) -> MemoryEngine {
        MemoryEngine {
            db,
            outbox: Vec::new(),
            requests: Vec::new(),
        }
    }

    pub fn outbox(&self) -> &[QueueEvent] {
        &self.outbox
    }

    pub fn requests(&self) -> &[Request] {
        &self.requests
    }
}

impl Engine for MemoryEngine {
    fn execute(
        &mut self,
        command: Command,
        now: Timestamp,
    ) -> Result<Vec<QueueEvent>, WorkflowError> {
        let (db, events) = execute(&self.db, &command, now)?.into_parts();
        self.db = db;
        self.outbox.extend(events.iter().cloned());
        Ok(events)
    }

    fn change(&mut self, c: Change) {
        self.db = change(&self.db, &c).into_parts().0;
    }

    fn request(&mut self, request: Request) {
        self.requests.push(request);
    }

    fn db(&self) -> &DecisionQueue {
        &self.db
    }

    fn sync(&mut self) -> bool {
        false
    }
}
