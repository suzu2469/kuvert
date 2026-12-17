//! decision-queue.qnt の `run` 1 本 = この単体テスト 1 本（同じ名前を snake_case にした）。
//!
//! 仕様: docs/workflows/decision-queue.qnt（シナリオ）。世界（INITIAL_DB、4 件、時刻 0、Linear は再認証が必要、
//! 確認はエージェント・片付けとも切、猶予 10 秒）と依存（ResolveSnoozeTime は現在時刻からの秒数）も仕様と同じ。
//! どのワークフローも、失敗したら状態もアウトボックスも変えないことを `World::run` が毎回確かめる。

use kuvert_core::domain::answer_confirmation::{self, AnswerConfirmationError, ConfirmationAnswer};
use kuvert_core::domain::choose_action::{self, ChooseActionCommand, ChooseActionError};
use kuvert_core::domain::finalize_pending_action::{self, FinalizeError};
use kuvert_core::domain::queue::{
    ActionKind, Awaiting, Confirmation, Connection, Content, DecisionQueue, DestructiveChange,
    EntryState, Item, ItemBody, Notice, Operation, Outage, PendingSlot, Question, QuestionAnswer,
    QueueEvent, Reflection, Settings, SnoozeOption, Source, Sources, UnconfirmedDraft,
};
use kuvert_core::domain::reconnect_source::{self, ReauthResult, Reauthenticate, ReconnectError};
use kuvert_core::domain::simple_types::{Grace, ItemId, ReplyText, Timestamp, UntrustedText};
use kuvert_core::domain::snooze_item::{
    self, ResolveSnoozeTime, SnoozeItemCommand, SnoozeItemError,
};
use kuvert_core::domain::undo_pending_action::{self, UndoError};
use kuvert_core::domain::wake_snoozed_items;
use kuvert_core::store::InMemoryQueue;

// =====================================================================
// 検査で使う世界（decision-queue.qnt と同じ）
// =====================================================================

fn id(s: &str) -> ItemId {
    ItemId::parse(s).unwrap()
}

fn notice(reference: &str) -> Notice {
    Notice {
        title: reference.to_string(),
        reason: String::new(),
        why: String::new(),
        who: String::new(),
        crumbs: Vec::new(),
        reference: reference.to_string(),
        url: None,
        props: Vec::new(),
        confirm: None,
    }
}

/// Claude Code の許可の要求。破壊的変更を含む
fn permission() -> Item {
    Item::new(
        id("cc-migrate"),
        Source::ClaudeCode,
        Timestamp::from_secs(0),
        notice("cc-migrate"),
        Some(DestructiveChange::parse("DROP TABLE 1 件").unwrap()),
        ItemBody::Permission {
            message: UntrustedText::new("migrate"),
            command: UntrustedText::new("npm run db:migrate"),
        },
    )
}

/// Slack のスレッド。下書きがある
fn thread() -> Item {
    Item::new(
        id("sl-release"),
        Source::Slack,
        Timestamp::from_secs(0),
        notice("sl-release"),
        None,
        ItemBody::Thread {
            messages: Vec::new(),
            draft: UnconfirmedDraft::new("draft-a"),
        },
    )
}

/// Hermes の質問。選択肢の質問2つと、自由に書く質問1つ
fn clarify() -> Item {
    let choice = |p: &str| Question::Choice {
        prompt: p.to_string(),
        choices: vec!["choice-1".to_string(), "choice-2".to_string()],
        picked: None,
    };
    Item::new(
        id("hm-db"),
        Source::Hermes,
        Timestamp::from_secs(0),
        notice("hm-db"),
        None,
        ItemBody::Clarify {
            questions: vec![
                choice("q0"),
                choice("q1"),
                Question::Free {
                    prompt: "q2".to_string(),
                    text: String::new(),
                },
            ],
        },
    )
}

/// Gmail の束ねたお知らせ。まとめてアーカイブするだけ（スヌーズできない）
fn bundle() -> Item {
    Item::new(
        id("gm-billing"),
        Source::Gmail,
        Timestamp::from_secs(0),
        notice("gm-billing"),
        None,
        ItemBody::Bundle {
            threads: Vec::new(),
        },
    )
}

fn all_items() -> Vec<Item> {
    vec![permission(), thread(), clarify(), bundle()]
}

/// 依存: スヌーズの時刻を求める。検査では現在時刻からの秒数（decision-queue.qnt の resolveSnoozeTime）
struct Offsets;

impl ResolveSnoozeTime for Offsets {
    fn resolve(&self, option: SnoozeOption, now: Timestamp) -> Timestamp {
        now.plus_secs(match option {
            SnoozeOption::InOneHour => 3600,
            SnoozeOption::Tonight => 18000,
            SnoozeOption::TomorrowMorning => 64800,
            SnoozeOption::NextWeek => 518400,
        })
    }
}

/// 依存: 再認証の答え
struct Reauth(ReauthResult);

impl Reauthenticate for Reauth {
    fn reauthenticate(&self, _source: Source) -> ReauthResult {
        self.0
    }
}

/// 保存される状態とアウトボックスと時計（decision-queue.qnt の db・outbox・now）
struct World {
    store: InMemoryQueue,
    now: Timestamp,
}

impl World {
    /// init: モックの初期設定。Linear は再認証が必要
    fn init() -> World {
        let sources = Sources::default().set(
            Source::Linear,
            Connection::NeedsReauth(Outage {
                since: Timestamp::from_secs(0),
                error: "expired".to_string(),
            }),
        );
        World {
            store: InMemoryQueue::new(DecisionQueue::new(
                all_items(),
                sources,
                Settings::default(),
            )),
            now: Timestamp::from_secs(0),
        }
    }

    fn db(&self) -> &DecisionQueue {
        self.store.db()
    }

    fn outbox(&self) -> &[QueueEvent] {
        self.store.outbox()
    }

    /// 1回のワークフローの実行。失敗なら何も保存しない（failureSavesNothing）ことを確かめる
    fn run<T, E: std::fmt::Debug>(
        &mut self,
        f: impl FnOnce(&mut InMemoryQueue, Timestamp) -> Result<T, E>,
    ) -> Result<T, E> {
        let (db, outbox) = (self.db().clone(), self.outbox().to_vec());
        let result = f(&mut self.store, self.now);
        if let Err(e) = &result {
            assert_eq!(self.db(), &db, "{e:?} saved state");
            assert_eq!(self.outbox(), &outbox[..], "{e:?} sent events");
        }
        result
    }

    fn choose(
        &mut self,
        item: &str,
        kind: ActionKind,
    ) -> Result<Vec<QueueEvent>, ChooseActionError> {
        let command = ChooseActionCommand {
            item_id: id(item),
            kind,
        };
        self.run(|store, now| choose_action::run(store, &now, &command))
    }

    fn answer(
        &mut self,
        answer: ConfirmationAnswer,
    ) -> Result<Vec<QueueEvent>, AnswerConfirmationError> {
        self.run(|store, now| answer_confirmation::run(store, &now, answer))
    }

    fn snooze(
        &mut self,
        item: &str,
        option: SnoozeOption,
    ) -> Result<Vec<QueueEvent>, SnoozeItemError> {
        let command = SnoozeItemCommand {
            item_id: id(item),
            option,
        };
        self.run(|store, now| snooze_item::run(store, &now, &Offsets, &command))
    }

    fn undo(&mut self) -> Result<Vec<QueueEvent>, UndoError> {
        self.run(|store, now| undo_pending_action::run(store, &now))
    }

    fn finalize(&mut self) -> Result<Vec<QueueEvent>, FinalizeError> {
        self.run(|store, now| finalize_pending_action::run(store, &now))
    }

    fn wake(&mut self) -> usize {
        wake_snoozed_items::run(&mut self.store, &self.now)
    }

    fn reconnect(
        &mut self,
        source: Source,
        answer: ReauthResult,
    ) -> Result<Vec<QueueEvent>, ReconnectError> {
        self.run(|store, _| reconnect_source::run(store, &Reauth(answer), source))
    }

    // 世界の変化（ワークフローではない）

    fn edit_draft(&mut self, item: &str, text: &str) {
        let item = id(item);
        self.store
            .change(|db| db.edit_draft(&item, text.to_string()));
    }

    fn answer_question(&mut self, item: &str, index: usize, choice: usize) {
        let item = id(item);
        self.store
            .change(|db| db.answer_question(&item, index, QuestionAnswer::Pick(choice)));
    }

    fn change_settings(&mut self, agent: bool, housekeeping: bool, grace: Grace) {
        self.store
            .change(|db| db.change_settings(Settings::new(agent, housekeeping, grace)));
    }

    fn advance_clock(&mut self, secs: u64) {
        self.now = self.now.plus_secs(secs);
    }

    // 観察

    fn queue_ids(&self) -> Vec<&str> {
        self.db().queue().iter().map(|i| i.id().as_str()).collect()
    }

    fn finalized_ids(&self) -> Vec<&str> {
        self.db()
            .finalized()
            .iter()
            .map(|f| f.item().id().as_str())
            .collect()
    }

    fn pending_operation(&self) -> Option<&Operation> {
        match self.db().pending() {
            PendingSlot::NothingPending => None,
            PendingSlot::GraceRunning(p) => Some(p.operation()),
        }
    }

    fn showing(&self) -> Option<(&str, ActionKind, &Content)> {
        match self.db().awaiting() {
            Awaiting::NoDialog => None,
            Awaiting::Showing(p) => Some((p.item().id().as_str(), p.kind(), p.content())),
        }
    }

    fn finalized_events(&self) -> usize {
        self.outbox()
            .iter()
            .filter(|e| matches!(e, QueueEvent::ActionFinalized { .. }))
            .count()
    }
}

fn reply(text: &str) -> Content {
    Content::ReplyBody(ReplyText::parse(text).unwrap())
}

fn act(kind: ActionKind, content: Content) -> Operation {
    Operation::Act { kind, content }
}

// =====================================================================
// シナリオ（run）
// =====================================================================

/// replyGoesThroughPreviewGraceAndFinalizeTest
#[test]
fn reply_goes_through_preview_grace_and_finalize() {
    let mut w = World::init();
    w.choose("sl-release", ActionKind::SendReply).unwrap();
    assert_eq!(
        w.showing(),
        Some(("sl-release", ActionKind::SendReply, &reply("draft-a")))
    );
    assert_eq!(w.db().queue(), &all_items()[..]);
    assert!(w.db().log().is_empty());

    w.answer(ConfirmationAnswer::Proceed).unwrap();
    assert_eq!(w.showing(), None);
    assert_eq!(
        w.pending_operation(),
        Some(&act(ActionKind::SendReply, reply("draft-a")))
    );
    assert_eq!(w.queue_ids(), ["cc-migrate", "hm-db", "gm-billing"]);
    assert!(w.outbox().is_empty());

    w.advance_clock(10);
    w.finalize().unwrap();
    assert_eq!(w.finalized_ids(), ["sl-release"]);
    assert_eq!(w.db().pending(), &PendingSlot::NothingPending);
    match w.outbox() {
        [
            QueueEvent::ActionFinalized {
                entry_id,
                item_id,
                source,
                operation,
            },
        ] => {
            assert_eq!(entry_id.value(), 0);
            assert_eq!(item_id.as_str(), "sl-release");
            assert_eq!(*source, Source::Slack);
            assert_eq!(operation, &act(ActionKind::SendReply, reply("draft-a")));
        }
        other => panic!("outbox {other:?}"),
    }
    let entry = &w.db().log()[0];
    assert_eq!(entry.state(), EntryState::Finalized);
    assert_eq!(
        entry.confirmation(),
        &Confirmation::ConfirmedInDialog(reply("draft-a"))
    );
    assert_eq!(entry.reflection(), Reflection::NotReflected);
    assert_eq!(entry.at(), Timestamp::from_secs(0));
}

/// cancelKeepsItemInQueueTest
#[test]
fn cancel_keeps_item_in_queue() {
    let mut w = World::init();
    w.choose("sl-release", ActionKind::SendReply).unwrap();
    w.answer(ConfirmationAnswer::Cancel).unwrap();
    assert_eq!(w.showing(), None);
    assert_eq!(w.db().queue(), &all_items()[..]);
    assert!(w.db().log().is_empty());
    assert_eq!(w.db().pending(), &PendingSlot::NothingPending);
}

/// blankDraftCannotBeSentTest
#[test]
fn blank_draft_cannot_be_sent() {
    let mut w = World::init();
    w.edit_draft("sl-release", "  ");
    assert_eq!(
        w.choose("sl-release", ActionKind::SendReply),
        Err(ChooseActionError::BlankReply)
    );
}

/// answerNeedsAllChoicesTest
#[test]
fn answer_needs_all_choices() {
    let mut w = World::init();
    w.answer_question("hm-db", 0, 0);
    assert_eq!(
        w.choose("hm-db", ActionKind::AnswerAgent),
        Err(ChooseActionError::UnansweredQuestions)
    );
    w.answer_question("hm-db", 1, 1);
    w.choose("hm-db", ActionKind::AnswerAgent).unwrap();
    match w.pending_operation() {
        Some(Operation::Act {
            kind: ActionKind::AnswerAgent,
            content: Content::AgentAnswers(answers),
        }) => assert_eq!(
            answers.answers(),
            [(0, "choice-1".to_string()), (1, "choice-2".to_string())]
        ),
        other => panic!("pending {other:?}"),
    }
    assert_eq!(
        w.db().log()[0].confirmation(),
        &Confirmation::NoDialogNeeded
    );
}

/// destructiveAllowAsksEvenWhenSettingIsOffTest
#[test]
fn destructive_allow_asks_even_when_setting_is_off() {
    let mut w = World::init();
    assert!(
        !w.db()
            .settings()
            .confirms(kuvert_core::domain::queue::ConfirmCategory::Agent)
    );
    w.choose("cc-migrate", ActionKind::Allow).unwrap();
    assert_eq!(
        w.showing(),
        Some(("cc-migrate", ActionKind::Allow, &Content::NoContent))
    );
    assert_eq!(w.db().pending(), &PendingSlot::NothingPending);
}

/// denyFollowsSettingTest
#[test]
fn deny_follows_setting() {
    let mut w = World::init();
    w.choose("cc-migrate", ActionKind::Deny).unwrap();
    assert_eq!(w.showing(), None);
    assert_eq!(
        w.pending_operation(),
        Some(&act(ActionKind::Deny, Content::NoContent))
    );
}

/// housekeepingFollowsSettingTest
#[test]
fn housekeeping_follows_setting() {
    let mut w = World::init();
    w.change_settings(false, true, Grace::TenSeconds);
    w.choose("sl-release", ActionKind::MarkDone).unwrap();
    assert_eq!(
        w.showing(),
        Some(("sl-release", ActionKind::MarkDone, &Content::NoContent))
    );
}

/// dialogBlocksOtherActionsTest
#[test]
fn dialog_blocks_other_actions() {
    let mut w = World::init();
    w.choose("sl-release", ActionKind::SendReply).unwrap();
    assert_eq!(
        w.choose("gm-billing", ActionKind::ArchiveAll),
        Err(ChooseActionError::ConfirmationOpen)
    );
}

/// undoPutsItemBackAtSamePlaceTest
#[test]
fn undo_puts_item_back_at_same_place() {
    let mut w = World::init();
    w.choose("sl-release", ActionKind::MarkDone).unwrap();
    assert_eq!(w.queue_ids(), ["cc-migrate", "hm-db", "gm-billing"]);
    w.advance_clock(9);
    w.undo().unwrap();
    assert_eq!(w.db().queue(), &all_items()[..]);
    assert_eq!(w.db().pending(), &PendingSlot::NothingPending);
    assert_eq!(w.db().log()[0].state(), EntryState::Undone);
    assert!(w.outbox().is_empty());
}

/// undoAfterGraceIsRejectedTest
#[test]
fn undo_after_grace_is_rejected() {
    let mut w = World::init();
    w.choose("sl-release", ActionKind::MarkDone).unwrap();
    w.advance_clock(10);
    assert_eq!(w.undo(), Err(UndoError::GraceExpired));
    w.finalize().unwrap();
    assert_eq!(w.finalized_ids(), ["sl-release"]);
    assert_eq!(w.undo(), Err(UndoError::NothingToUndo));
}

/// finalizeBeforeGraceDoesNothingTest
#[test]
fn finalize_before_grace_does_nothing() {
    let mut w = World::init();
    w.choose("sl-release", ActionKind::MarkDone).unwrap();
    w.advance_clock(9);
    assert_eq!(w.finalize(), Err(FinalizeError::GraceNotOver));
}

/// nextActionFinalizesPreviousTest
#[test]
fn next_action_finalizes_previous() {
    let mut w = World::init();
    w.choose("sl-release", ActionKind::MarkDone).unwrap();
    let events = w.choose("gm-billing", ActionKind::ArchiveAll).unwrap();
    assert_eq!(w.finalized_ids(), ["sl-release"]);
    assert_eq!(
        w.pending_operation(),
        Some(&act(ActionKind::ArchiveAll, Content::NoContent))
    );
    assert_eq!(events, w.outbox());
    match w.outbox() {
        [
            QueueEvent::ActionFinalized {
                entry_id,
                item_id,
                source,
                operation,
            },
        ] => {
            assert_eq!(
                (entry_id.value(), item_id.as_str(), *source),
                (0, "sl-release", Source::Slack)
            );
            assert_eq!(operation, &act(ActionKind::MarkDone, Content::NoContent));
        }
        other => panic!("outbox {other:?}"),
    }
}

/// editDuringDialogDoesNotChangeConfirmedBodyTest
#[test]
fn edit_during_dialog_does_not_change_confirmed_body() {
    let mut w = World::init();
    w.choose("sl-release", ActionKind::SendReply).unwrap();
    w.edit_draft("sl-release", "draft-b");
    w.answer(ConfirmationAnswer::Proceed).unwrap();
    assert_eq!(
        w.pending_operation(),
        Some(&act(ActionKind::SendReply, reply("draft-a")))
    );
}

/// snoozeReturnsItemWhenTimeComesTest
#[test]
fn snooze_returns_item_when_time_comes() {
    let mut w = World::init();
    w.snooze("sl-release", SnoozeOption::InOneHour).unwrap();
    w.advance_clock(10);
    w.finalize().unwrap();
    let snoozed: Vec<(&Item, Timestamp)> = w
        .db()
        .snoozed()
        .iter()
        .map(|s| (s.item(), s.until()))
        .collect();
    assert_eq!(snoozed, [(&thread(), Timestamp::from_secs(3600))]);
    assert_eq!(w.queue_ids(), ["cc-migrate", "hm-db", "gm-billing"]);
    w.advance_clock(3590);
    assert_eq!(w.wake(), 1);
    assert!(w.db().snoozed().is_empty());
    assert_eq!(
        w.db().queue(),
        &[permission(), clarify(), bundle(), thread()][..]
    );
}

/// bundleCannotBeSnoozedTest
#[test]
fn bundle_cannot_be_snoozed() {
    let mut w = World::init();
    assert_eq!(
        w.snooze("gm-billing", SnoozeOption::Tonight),
        Err(SnoozeItemError::NotSnoozable)
    );
}

/// actionNotOfferedTest
#[test]
fn action_not_offered() {
    let mut w = World::init();
    assert_eq!(
        w.choose("sl-release", ActionKind::Merge),
        Err(ChooseActionError::ActionNotOffered)
    );
}

/// reconnectTest
#[test]
fn reconnect() {
    let mut w = World::init();
    assert_eq!(
        w.reconnect(Source::Linear, ReauthResult::ReauthRejected),
        Err(ReconnectError::ReauthFailed)
    );
    assert!(matches!(
        w.db().sources().get(Source::Linear),
        Connection::NeedsReauth(_)
    ));
    w.reconnect(Source::Linear, ReauthResult::ReauthSucceeded)
        .unwrap();
    assert_eq!(w.db().sources().get(Source::Linear), &Connection::Connected);
    assert_eq!(w.outbox(), [QueueEvent::SourceReconnected(Source::Linear)]);
    assert_eq!(
        w.reconnect(Source::Slack, ReauthResult::ReauthSucceeded),
        Err(ReconnectError::AlreadyConnected)
    );
}

/// inboxZeroTest
#[test]
fn inbox_zero() {
    let mut w = World::init();
    w.choose("gm-billing", ActionKind::ArchiveAll).unwrap();
    w.choose("sl-release", ActionKind::MarkDone).unwrap();
    w.choose("cc-migrate", ActionKind::Deny).unwrap();
    w.snooze("hm-db", SnoozeOption::TomorrowMorning).unwrap();
    assert!(w.db().queue().is_empty());
    let mut finalized = w.finalized_ids();
    finalized.sort_unstable();
    assert_eq!(finalized, ["cc-migrate", "gm-billing", "sl-release"]);
    assert_eq!(w.finalized_events(), 3);
    assert_eq!(
        w.pending_operation(),
        Some(&Operation::SnoozeUntil {
            option: SnoozeOption::TomorrowMorning,
            until: Timestamp::from_secs(64800),
        })
    );
}
