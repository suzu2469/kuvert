//! ワークフローが引数で受け取る依存（I/O）。ドメインは時計・保存先・HTTP・UI を知らない。
//!
//! 文書: docs/workflows/README.md（Rust への対応「I/O は依存」「ワークフロー」）
//! 仕様: docs/workflows/decision-queue.qnt（commit: 成功なら状態とイベントをまとめて保存、失敗なら何も保存しない）
//!
//! - 現在時刻は `Clock`、スヌーズの時刻は `snooze_item::ResolveSnoozeTime`。
//! - 外部の呼び出し（Linear を読む・Claude に聞く・Hermes に送る・再認証）は、仕様と同じく「依存の答え」
//!   （`LinearPage`・`ClaudeAnswer`・`HermesAnswer`・`ReauthResult`）をワークフローの引数にする。呼ぶのは
//!   kuvert-runtime で、呼んでいる間はトランザクションを開けない（読み込み → 呼ぶ → もう一度読み込んで判断 → 保存）。
//! - 読み込みと保存（状態・アウトボックス・処理済みの delivery_id を1トランザクション）も kuvert-runtime（SQLite）。
//!   どのワークフローも `Result<Saved, E>` を返す純粋関数なので、保存は1か所（`Saved` を書くだけ）で、
//!   `Err` なら何も書かない。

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
