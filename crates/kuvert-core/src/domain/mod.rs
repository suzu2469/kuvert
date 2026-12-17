//! 判断待ちキュー（DecisionQueue）のドメイン。型・ワークフロー・薄いクエリ。I/O は引数で受け取る。
//!
//! 文書: docs/workflows/README.md（ワークフローの一覧、Rust への対応）、docs/glossary.md
//! 仕様: docs/workflows/*.qnt（検査は scripts/check-specs.py）
//!
//! 仕様の1ステップ = 同じ名前・同じ順番の関数1つ。各ワークフローは
//! 「読み込み → 判断（純粋関数）→ 保存」の `run` と、判断の純粋関数（仕様と同じ名前）を持つ。
//! 失敗したら何も保存しない。

#![deny(
    clippy::wildcard_enum_match_arm,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic
)]

pub mod answer_confirmation;
pub mod choose_action;
pub mod dependencies;
pub mod finalize_pending_action;
pub mod queue;
pub mod reconnect_source;
pub mod simple_types;
pub mod snooze_item;
pub mod summarize_inflow;
pub mod undo_pending_action;
pub mod visible_items;
pub mod wake_snoozed_items;
