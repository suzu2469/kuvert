//! kuvert の runtime: 保存先（SQLite）と、取り込み・提案・返事を動かすもの。画面（kuvert-app）はここに
//! コマンドを送り、状態の写し（Snapshot）を受け取るだけ。
//!
//! - `store`: 状態・アウトボックス・処理済みの delivery_id を1トランザクションで書く保存先

pub mod store;
