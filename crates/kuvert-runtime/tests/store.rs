//! The SQLite store: one transaction per save, idempotent deliveries, the outbox, schema versions.

use kuvert_core::command::{Change, Command, WorkflowError};
use kuvert_core::domain::choose_action::{ChooseActionCommand, ChooseActionError};
use kuvert_core::domain::queue::{ActionKind, DecisionQueue, QueueEvent, Settings};
use kuvert_core::domain::simple_types::{ItemId, ModelId, Timestamp};
use kuvert_core::sample::SampleData;
use kuvert_runtime::store::{Committed, Store, StoreError};

fn sample_db() -> DecisionQueue {
    let s = SampleData::bundled().unwrap();
    DecisionQueue::new(s.items, s.sources, Settings::default())
}

fn temp_file(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("kuvert-store-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir.join("kuvert.sqlite3")
}

fn choose(item: &str, kind: ActionKind) -> Command {
    Command::ChooseAction(ChooseActionCommand {
        item_id: ItemId::parse(item).unwrap(),
        kind,
    })
}

#[test]
fn a_first_open_is_an_empty_queue_at_the_latest_schema() {
    let store = Store::in_memory().unwrap();
    assert!(store.load().unwrap().queue().is_empty());
    assert_eq!(store.schema_version().unwrap(), 1);
    assert!(store.pending_events().unwrap().is_empty());
}

#[test]
fn a_save_writes_state_and_events_together_and_survives_a_reopen() {
    let path = temp_file("reopen");
    let now = Timestamp::from_secs(100);
    {
        let mut store = Store::open(&path).unwrap();
        store.seed(&sample_db()).unwrap();
        // 片付け（確認なし）→ 次の操作で前の操作が確定し、ActionFinalized がアウトボックスへ
        assert!(matches!(
            store
                .commit(&choose("gh-142", ActionKind::MarkDone), now, None)
                .unwrap(),
            Committed::Saved(_)
        ));
        let Committed::Saved(events) = store
            .commit(&choose("gm-billing", ActionKind::ArchiveAll), now, None)
            .unwrap()
        else {
            panic!("saved");
        };
        assert!(matches!(events[..], [QueueEvent::ActionFinalized { .. }]));
    }
    let store = Store::open(&path).unwrap();
    let db = store.load().unwrap();
    assert_eq!(db.finalized().len(), 1);
    assert!(
        db.find_in_queue(&ItemId::parse("gh-142").unwrap())
            .is_none()
    );
    let pending = store.pending_events().unwrap();
    assert_eq!(pending.len(), 1);
    assert!(matches!(
        pending[0].event,
        QueueEvent::ActionFinalized { .. }
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn a_failed_workflow_saves_nothing() {
    let mut store = Store::in_memory().unwrap();
    store.seed(&sample_db()).unwrap();
    let before = store.load().unwrap();
    let result = store
        .commit(
            &choose("gm-billing", ActionKind::Merge),
            Timestamp::from_secs(1),
            None,
        )
        .unwrap();
    assert_eq!(
        result,
        Committed::Rejected(WorkflowError::ChooseAction(
            ChooseActionError::ActionNotOffered
        ))
    );
    assert_eq!(store.load().unwrap(), before);
    assert!(store.pending_events().unwrap().is_empty());
}

#[test]
fn the_same_delivery_is_saved_once() {
    let mut store = Store::in_memory().unwrap();
    store.seed(&sample_db()).unwrap();
    let now = Timestamp::from_secs(1);
    let command = choose("gm-billing", ActionKind::ArchiveAll);
    assert!(matches!(
        store.commit(&command, now, Some("d-1")).unwrap(),
        Committed::Saved(_)
    ));
    let after_first = store.load().unwrap();
    assert_eq!(
        store.commit(&command, now, Some("d-1")).unwrap(),
        Committed::Duplicate
    );
    assert_eq!(store.load().unwrap(), after_first);
    assert!(store.delivered("d-1").unwrap());
}

#[test]
fn handled_events_leave_the_outbox() {
    let mut store = Store::in_memory().unwrap();
    store.seed(&sample_db()).unwrap();
    let now = Timestamp::from_secs(1);
    store
        .commit(&choose("gh-142", ActionKind::MarkDone), now, None)
        .unwrap();
    store
        .commit(&choose("gm-billing", ActionKind::ArchiveAll), now, None)
        .unwrap();
    let rows = store.pending_events().unwrap();
    store.mark_done(rows[0].seq).unwrap();
    assert!(store.pending_events().unwrap().is_empty());
}

#[test]
fn changes_and_meta_are_kept() {
    let mut store = Store::in_memory().unwrap();
    let settings = Settings::default().with_model(ModelId::parse("claude-other").unwrap());
    store.change(&Change::Settings(settings.clone())).unwrap();
    assert_eq!(store.load().unwrap().settings(), &settings);
    assert_eq!(store.meta("hermes.enabled").unwrap(), None);
    store.set_meta("hermes.enabled", "true").unwrap();
    store.set_meta("hermes.enabled", "false").unwrap();
    assert_eq!(
        store.meta("hermes.enabled").unwrap().as_deref(),
        Some("false")
    );
}

#[test]
fn a_newer_schema_is_refused() {
    let path = temp_file("newer");
    {
        let store = Store::open(&path).unwrap();
        drop(store);
        let conn = rusqlite_conn(&path);
        conn.pragma_update(None, "user_version", 99).unwrap();
    }
    assert!(matches!(Store::open(&path), Err(StoreError::TooNew(99))));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

fn rusqlite_conn(path: &std::path::Path) -> rusqlite::Connection {
    rusqlite::Connection::open(path).unwrap()
}

#[test]
fn a_workflow_that_changes_nothing_writes_nothing() {
    let mut store = Store::in_memory().unwrap();
    store.seed(&sample_db()).unwrap();
    // Nothing is snoozed: waking succeeds and changes nothing (the clock's tick, every second).
    assert_eq!(
        store
            .commit(&Command::Wake, Timestamp::from_secs(1), None)
            .unwrap(),
        Committed::Unchanged
    );
    assert!(store.pending_events().unwrap().is_empty());
}
