//! kuvert の判断待ちキュー。UI に依存しない。
//!
//! - `domain`: 型・ワークフロー・薄いクエリ（docs/workflows の仕様どおり。I/O は引数）
//! - `sample`: サンプルの JSON の DTO と、ドメインの型への変換（境界）
//! - `command`・`engine`: 入力をワークフローの呼び出しにする層と、保存先への口（本物は kuvert-runtime）
//! - `persisted`: 保存先（kuvert-runtime の SQLite）に書く JSON の形（DTO）と、読み戻す変換
//! - `calendar`: 依存の実装（日本時間の暦）
//! - `session`: 画面の状態とワークフローの呼び出し
//! - `display`・`time`: 画面に出す言葉と時刻の書き方

pub mod calendar;
pub mod command;
pub mod display;
pub mod domain;
pub mod engine;
pub mod persisted;
pub mod sample;
pub mod session;
pub mod time;
