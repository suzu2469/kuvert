//! 保存先（SQLite）: 判断待ちキューの状態・アウトボックス・処理済みの webhook の delivery_id と、runtime の設定。
//!
//! 仕様: docs/workflows/decision-queue.qnt（commit: 成功なら状態とイベントをまとめて保存、失敗なら何も保存しない）、
//! README の「Rust への対応」（保存は1つの関数・1トランザクション。外部の呼び出しの間トランザクションを開けない）。
//!
//! - 状態は JSON 1 行（kuvert_core::persisted）。イベントはアウトボックスの行（処理したら done）。
//! - `commit` は1トランザクションで、状態・イベント・delivery_id を書く。同じ delivery_id は2回目を何もしない（冪等）。
//! - API キーはここに置かない（資格情報ストア）。
//! - 形は PRAGMA user_version で版を持ち、開くときに順に上げる（migrations）。

use std::path::Path;

use kuvert_core::command::{Change, Command, WorkflowError, change, execute};
use kuvert_core::domain::queue::{DecisionQueue, QueueEvent, Saved, Settings, Sources};
use kuvert_core::domain::simple_types::Timestamp;
use kuvert_core::persisted::{DecodeError, decode_event, decode_state, encode_event, encode_state};
use rusqlite::{Connection, OptionalExtension, params};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Decode(#[from] DecodeError),
    #[error("the data file was written by a newer kuvert (schema {0})")]
    TooNew(i64),
}

/// 1行ずつ順に当てる形の変更。添字 + 1 が、当てた後の user_version
const MIGRATIONS: &[&str] = &[
    // 1: 状態（1行）、アウトボックス、処理済みの delivery_id、runtime の設定
    "CREATE TABLE state (id INTEGER PRIMARY KEY CHECK (id = 1), body TEXT NOT NULL, revision INTEGER NOT NULL);
     CREATE TABLE outbox (seq INTEGER PRIMARY KEY AUTOINCREMENT, event TEXT NOT NULL, done INTEGER NOT NULL DEFAULT 0);
     CREATE TABLE deliveries (delivery_id TEXT PRIMARY KEY, at INTEGER NOT NULL);
     CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
];

/// アウトボックスの1行
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxRow {
    pub seq: i64,
    pub event: QueueEvent,
}

/// 1回のワークフローを保存した結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Committed {
    /// 保存した。出したイベント
    Saved(Vec<QueueEvent>),
    /// 成功したが、状態もイベントも変わらない（書かない。時計の確定・起こすが空振りしたとき）
    Unchanged,
    /// ワークフローが失敗した（何も保存していない）
    Rejected(WorkflowError),
    /// この delivery_id は処理済み（何も保存していない）
    Duplicate,
}

pub struct Store {
    conn: Connection,
}

impl Store {
    /// ファイルを開く（なければ作る）。形を最新に上げる
    pub fn open(path: &Path) -> Result<Store, StoreError> {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        Store::init(Connection::open(path)?)
    }

    /// メモリだけ（サンプルとテスト）
    pub fn in_memory() -> Result<Store, StoreError> {
        Store::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Store, StoreError> {
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")?;
        let mut store = Store { conn };
        store.migrate()?;
        Ok(store)
    }

    fn migrate(&mut self) -> Result<(), StoreError> {
        let version: i64 = self
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))?;
        let latest = MIGRATIONS.len() as i64;
        if version > latest {
            return Err(StoreError::TooNew(version));
        }
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(version as usize) {
            let tx = self.conn.transaction()?;
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", (i + 1) as i64)?;
            tx.commit()?;
        }
        Ok(())
    }

    /// 形の版（テスト用）
    pub fn schema_version(&self) -> Result<i64, StoreError> {
        Ok(self
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))?)
    }

    /// 今の状態。初めて開いたときは空のキュー（受信箱ゼロ）
    pub fn load(&self) -> Result<DecisionQueue, StoreError> {
        let body: Option<String> = self
            .conn
            .query_row("SELECT body FROM state WHERE id = 1", [], |r| r.get(0))
            .optional()?;
        match body {
            Some(json) => Ok(decode_state(&json)?),
            None => Ok(DecisionQueue::new(
                Vec::new(),
                Sources::default(),
                Settings::default(),
            )),
        }
    }

    /// 判断と保存を1つのトランザクションで（各サービスに反映する: 送る前の判断と、記録ごとに同時に送るのは1件だけ
    /// の印、送る前の記録）。`decide` が保存するものを返したときだけ書く
    pub fn transact<T>(
        &mut self,
        decide: impl FnOnce(&DecisionQueue) -> (Option<Saved>, T),
    ) -> Result<T, StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let body: Option<String> = tx
            .query_row("SELECT body FROM state WHERE id = 1", [], |r| r.get(0))
            .optional()?;
        let db = match body {
            Some(json) => decode_state(&json)?,
            None => DecisionQueue::new(Vec::new(), Sources::default(), Settings::default()),
        };
        let (saved, out) = decide(&db);
        if let Some(saved) = saved {
            let (db, events) = saved.into_parts();
            tx.execute(
                "INSERT INTO state (id, body, revision) VALUES (1, ?1, 1)
                 ON CONFLICT(id) DO UPDATE SET body = excluded.body, revision = revision + 1",
                params![encode_state(&db)],
            )?;
            for event in &events {
                tx.execute(
                    "INSERT INTO outbox (event) VALUES (?1)",
                    params![encode_event(event)],
                )?;
            }
        }
        tx.commit()?;
        Ok(out)
    }

    /// 状態を初めに置く（サンプル）。もう状態があれば何もしない
    pub fn seed(&mut self, db: &DecisionQueue) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT OR IGNORE INTO state (id, body, revision) VALUES (1, ?1, 0)",
            params![encode_state(db)],
        )?;
        Ok(())
    }

    /// 保存（1トランザクション）: 状態とイベントと delivery_id をまとめて書く。
    /// delivery_id が処理済みなら何も書かずに false
    pub fn save(
        &mut self,
        saved: Saved,
        delivery: Option<(&str, Timestamp)>,
    ) -> Result<bool, StoreError> {
        let tx = self.conn.transaction()?;
        if let Some((id, at)) = delivery {
            let inserted = tx.execute(
                "INSERT OR IGNORE INTO deliveries (delivery_id, at) VALUES (?1, ?2)",
                params![id, at.millis() as i64],
            )?;
            if inserted == 0 {
                return Ok(false);
            }
        }
        let (db, events) = saved.into_parts();
        tx.execute(
            "INSERT INTO state (id, body, revision) VALUES (1, ?1, 1)
             ON CONFLICT(id) DO UPDATE SET body = excluded.body, revision = revision + 1",
            params![encode_state(&db)],
        )?;
        for event in &events {
            tx.execute(
                "INSERT INTO outbox (event) VALUES (?1)",
                params![encode_event(event)],
            )?;
        }
        tx.commit()?;
        Ok(true)
    }

    /// 1回のワークフロー: 読み込み → 判断（kuvert_core::command::execute）→ 保存。失敗なら何も保存しない
    pub fn commit(
        &mut self,
        command: &Command,
        now: Timestamp,
        delivery: Option<&str>,
    ) -> Result<Committed, StoreError> {
        if let Some(id) = delivery
            && self.delivered(id)?
        {
            return Ok(Committed::Duplicate);
        }
        let db = self.load()?;
        match execute(&db, command, now) {
            Err(e) => Ok(Committed::Rejected(e)),
            Ok(saved) => {
                if saved.events().is_empty() && saved.db() == &db {
                    return Ok(Committed::Unchanged);
                }
                let events = saved.events().to_vec();
                if self.save(saved, delivery.map(|id| (id, now)))? {
                    Ok(Committed::Saved(events))
                } else {
                    Ok(Committed::Duplicate)
                }
            }
        }
    }

    /// 世界の変化（下書き・回答・設定）を保存する
    pub fn change(&mut self, c: &Change) -> Result<(), StoreError> {
        let saved = change(&self.load()?, c);
        self.save(saved, None)?;
        Ok(())
    }

    pub fn delivered(&self, delivery_id: &str) -> Result<bool, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT 1 FROM deliveries WHERE delivery_id = ?1",
                params![delivery_id],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// まだ処理していないアウトボックスの行（古い順）
    pub fn pending_events(&self) -> Result<Vec<OutboxRow>, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT seq, event FROM outbox WHERE done = 0 ORDER BY seq")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
        let mut out = Vec::new();
        for row in rows {
            let (seq, json) = row?;
            out.push(OutboxRow {
                seq,
                event: decode_event(&json)?,
            });
        }
        Ok(out)
    }

    /// アウトボックスの行を処理済みにする
    pub fn mark_done(&mut self, seq: i64) -> Result<(), StoreError> {
        self.conn
            .execute("UPDATE outbox SET done = 1 WHERE seq = ?1", params![seq])?;
        Ok(())
    }

    /// runtime の設定（Hermes を使うか、hermes のパスなど）
    pub fn meta(&self, key: &str) -> Result<Option<String>, StoreError> {
        Ok(self
            .conn
            .query_row("SELECT value FROM meta WHERE key = ?1", params![key], |r| {
                r.get(0)
            })
            .optional()?)
    }

    pub fn set_meta(&mut self, key: &str, value: &str) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }
}
