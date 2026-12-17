//! ワークフローが引数で受け取る依存（I/O）。ドメインは時計・保存先・UI を知らない。
//!
//! 文書: docs/workflows/README.md（Rust への対応「I/O は依存」）
//! 仕様: docs/workflows/decision-queue.qnt（record: 成功なら状態とイベントをまとめて保存、失敗なら何も保存しない）

use super::queue::{DecisionQueue, Saved};
use super::simple_types::Timestamp;

/// 現在時刻（Clock）
pub trait Clock {
    fn now(&self) -> Timestamp;
}

/// 決まった時刻を答える時計（テストと、画面の時計が求めた時刻を渡すとき）
impl Clock for Timestamp {
    fn now(&self) -> Timestamp {
        *self
    }
}

/// 判断待ちキューの読み込みと保存。保存は状態とイベント（アウトボックス）を1つのトランザクションで書く
pub trait QueueStore {
    fn load(&self) -> DecisionQueue;
    fn save(&mut self, saved: Saved);
}
