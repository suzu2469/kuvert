//! 取り込む・Hermes（IngestHermesWaits）。
//!
//! 文書: docs/workflows/ingest-hermes.md
//! 仕様: docs/workflows/ingest-hermes.qnt（ステップ）、docs/workflows/decision-queue.qnt（状態の遷移・守る性質・シナリオ）
//!
//! webhook の署名・時刻・delivery_id の重複除去と、ゲートウェイからの取り直しは kuvert-runtime（腐敗防止層）。
//! ここに届くのは、それを Hermes の知らせ（HermesSignal）に直したもの。同じ知らせが何度届いても、順番が入れ替わってもよい。
//! Hermes の承認は、すべて破壊的として扱う（合意 B13。コマンドの中身は信頼できない文なので見ない）。

use std::collections::BTreeSet;

use super::queue::{
    ActionKind, DecisionQueue, DestructiveChange, EntryState, HermesWaitRef, Item, ItemBody,
    ItemKind, Notice, Operation, PendingSlot, Question, Reflection, Saved, Source, SourceRef,
    UnconfirmedDraft, add_if_new, is_known,
};
use super::simple_types::{ItemId, Timestamp, UntrustedText};

/// Hermes の待ちの種類（HermesWaitKind）= 権限の承認・拒否 OR 質問への回答 OR 完了報告と次の指示 OR 停止・エラー
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HermesWaitKind {
    ApprovalWait {
        command: UntrustedText,
        description: UntrustedText,
    },
    ClarifyWait {
        questions: Vec<Question>,
    },
    TurnEndedWait {
        report: UntrustedText,
    },
    StoppedWait {
        error: UntrustedText,
    },
}

/// Hermes の待ち（HermesWait）。待ちの ID から項目の ID を決めるのは腐敗防止層（同じ待ちはいつも同じ項目の ID）
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HermesWait {
    pub item_id: ItemId,
    pub session_id: String,
    pub wait_ref: HermesWaitRef,
    pub wait: HermesWaitKind,
    pub received_at: Timestamp,
    pub notice: Notice,
}

/// Hermes の知らせ（HermesSignal）= 待ちが始まった OR 待ちが解消された OR 取り直しで分かった、今開いている承認と質問
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HermesSignal {
    WaitOpened(Box<HermesWait>),
    WaitSettled(ItemId),
    OpenWaitsListed(BTreeSet<ItemId>),
}

/// 失敗（IngestHermesError）。どれも何も保存しない
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IngestHermesError {
    /// 知っている待ち（キュー・猶予中・確定済み・スヌーズ中・解消済みのどこかにある）。足さない
    AlreadyKnown,
    /// 知らない待ちが解消された（kuvert が受け取る前に解消した）。何もしない
    UnknownWait,
    /// もう解消にしてある
    AlreadyResolved,
}

/// Hermes の承認に付ける破壊的変更の表示（中身は見ない。合意 B13）
const APPROVAL_IS_DESTRUCTIVE: &str = "コマンドの実行";

/// 待ち → 項目（ToItem）
pub fn to_item(w: &HermesWait) -> Item {
    let (destructive, body) = match &w.wait {
        HermesWaitKind::ApprovalWait {
            command,
            description,
        } => (
            DestructiveChange::parse(APPROVAL_IS_DESTRUCTIVE).ok(),
            ItemBody::Permission {
                message: description.clone(),
                command: command.clone(),
            },
        ),
        HermesWaitKind::ClarifyWait { questions } => (
            None,
            ItemBody::Clarify {
                questions: questions.clone(),
            },
        ),
        HermesWaitKind::TurnEndedWait { report } => (
            None,
            ItemBody::TurnEnded {
                report: report.clone(),
                draft: UnconfirmedDraft::new(""),
            },
        ),
        HermesWaitKind::StoppedWait { error } => (
            None,
            ItemBody::AgentStopped {
                error: error.clone(),
                draft: UnconfirmedDraft::new(""),
            },
        ),
    };
    Item::new(
        w.item_id.clone(),
        Source::Hermes,
        w.received_at,
        w.notice.clone(),
        destructive,
        body,
        SourceRef::Hermes {
            session_id: w.session_id.clone(),
            wait: w.wait_ref.clone(),
        },
    )
}

/// キュー・スヌーズ中・猶予中にある項目
pub fn items_in_play(db: &DecisionQueue) -> Vec<&Item> {
    let pending = match db.pending() {
        PendingSlot::NothingPending => None,
        PendingSlot::GraceRunning(p) => Some(p.item()),
    };
    db.queue()
        .iter()
        .chain(db.snoozed().iter().map(|s| s.item()))
        .chain(pending)
        .collect()
}

fn op_kind_in(operation: &Operation, kinds: &[ActionKind]) -> bool {
    match operation {
        Operation::Act { kind, .. } => kinds.contains(kind),
        Operation::SnoozeUntil { .. } => false,
    }
}

/// 待ちを解消にする（ResolveWait）を、いくつかの待ちにまとめて
pub fn resolve_all(db: DecisionQueue, ids: &BTreeSet<ItemId>) -> DecisionQueue {
    ids.iter().fold(db, |d, id| d.resolve_wait(id))
}

/// 同じセッションの、前の完了報告・停止の項目（SupersededTurns）。まだ届けていない次の指示の記録も含める
pub fn superseded_turns(db: &DecisionQueue, w: &HermesWait) -> BTreeSet<ItemId> {
    let same_session = |r: &SourceRef| r.hermes_session() == Some(w.session_id.as_str());
    let from_items = items_in_play(db).into_iter().filter(|item| {
        matches!(item.kind(), ItemKind::TurnEnded | ItemKind::AgentStopped)
            && same_session(item.source_ref())
    });
    let from_log = db.log().iter().filter(|entry| {
        same_session(entry.source_ref())
            && op_kind_in(entry.operation(), &[ActionKind::SendInstruction])
    });
    from_items
        .map(|item| item.id().clone())
        .chain(from_log.map(|entry| entry.item_id().clone()))
        .filter(|id| *id != w.item_id && !db.resolved_waits().contains(id))
        .collect()
}

/// 取り直しで開いていなかった承認・質問（MissingWaits）。キュー・スヌーズ中・猶予中の項目と、まだ届けていない記録から
pub fn missing_waits(db: &DecisionQueue, open_waits: &BTreeSet<ItemId>) -> BTreeSet<ItemId> {
    let from_items = items_in_play(db).into_iter().filter(|item| {
        item.source() == Source::Hermes
            && matches!(item.kind(), ItemKind::Permission | ItemKind::Clarify)
    });
    let from_log = db.log().iter().filter(|entry| {
        entry.source() == Source::Hermes
            && entry.state() == EntryState::Finalized
            && op_kind_in(
                entry.operation(),
                &[
                    ActionKind::Allow,
                    ActionKind::Deny,
                    ActionKind::AllowForSession,
                    ActionKind::AnswerAgent,
                ],
            )
            && !matches!(
                entry.reflection(),
                Reflection::Reflected | Reflection::NotAnswerable
            )
    });
    from_items
        .map(|item| item.id().clone())
        .chain(from_log.map(|entry| entry.item_id().clone()))
        .filter(|id| !open_waits.contains(id) && !db.resolved_waits().contains(id))
        .collect()
}

/// 取り込む・Hermes（IngestHermesWaits）
/// 待ちが始まった: 知っている待ちなら足さない → 同じセッションの前の完了報告・停止を解消にする → 項目を足す
/// 待ちが解消された: 知らない・もう解消済みなら何もしない → 解消にする
/// 取り直し: 開いていなかった承認・質問を解消にする（新しい待ちは、取り直しが「待ちが始まった」として別に届ける）
pub fn ingest_hermes(
    db: &DecisionQueue,
    signal: &HermesSignal,
) -> Result<Saved, IngestHermesError> {
    match signal {
        HermesSignal::WaitOpened(w) => {
            if is_known(db, &w.item_id) {
                Err(IngestHermesError::AlreadyKnown)
            } else {
                let resolved = resolve_all(db.clone(), &superseded_turns(db, w));
                Ok(add_if_new(Saved::new(resolved, Vec::new()), to_item(w)))
            }
        }
        HermesSignal::WaitSettled(id) => {
            if !is_known(db, id) {
                Err(IngestHermesError::UnknownWait)
            } else if db.resolved_waits().contains(id) {
                Err(IngestHermesError::AlreadyResolved)
            } else {
                Ok(Saved::new(db.clone().resolve_wait(id), Vec::new()))
            }
        }
        HermesSignal::OpenWaitsListed(open_waits) => Ok(Saved::new(
            resolve_all(db.clone(), &missing_waits(db, open_waits)),
            Vec::new(),
        )),
    }
}
