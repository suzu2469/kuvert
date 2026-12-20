//! 判断待ちキュー（DecisionQueue）のドメイン。型・ワークフロー・薄いクエリ。I/O は引数で受け取る。
//!
//! 文書: docs/workflows/README.md（ワークフローの一覧、Rust への対応）、docs/glossary.md
//! 仕様: docs/workflows/*.qnt（検査は scripts/check-specs.py）
//!
//! 仕様の1ステップ = 同じ名前・同じ順番の関数1つ。各ワークフローは、仕様と同じ名前の判断の純粋関数
//! （`Result<Saved, E>`）を持つ。「読み込み → 判断 → 保存」は kuvert-runtime の保存先が1か所でする
//! （`Saved` を1トランザクションで書く。`Err` なら何も書かない）。

#![deny(
    clippy::wildcard_enum_match_arm,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic
)]

pub mod accept_proposal;
pub mod answer_confirmation;
pub mod apply_to_source;
pub mod choose_action;
pub mod dependencies;
pub mod finalize_pending_action;
pub mod ingest_hermes;
pub mod ingest_linear;
pub mod ingest_slack;
pub mod propose_action;
pub mod queue;
pub mod reconnect_source;
pub mod remake_proposal;
pub mod simple_types;
pub mod skip_item;
pub mod snooze_item;
pub mod summarize_inflow;
pub mod undo_pending_action;
pub mod visible_items;
pub mod wake_snoozed_items;
