//! decision-queue.qnt の `run` 1 本 = この単体テスト 1 本（同じ名前を snake_case にした。34 本）。
//!
//! 仕様: docs/workflows/decision-queue.qnt（シナリオ）。世界（INITIAL_DB、4 件、時刻 0、Linear は再認証が必要、
//! 確認はエージェント・片付けとも切、猶予 10 秒、モデルは既定）、届きうる Linear の通知と Hermes の待ち、
//! Hermes が返事を受け取る様子（hermesReceive）も仕様と同じ。
//! ワークフローは `kuvert_core::command::execute`（保存先が使うのと同じ入口）で動かし、失敗したら状態も
//! アウトボックスも変えないこと（failureSavesNothing）を `World::run` が毎回確かめる。

use std::collections::BTreeSet;

use kuvert_core::command::{Change, Command, WorkflowError, execute};
use kuvert_core::domain::accept_proposal::AcceptProposalError;
use kuvert_core::domain::answer_confirmation::ConfirmationAnswer;
use kuvert_core::domain::apply_to_source::{
    HermesAnswer, HermesReply, ReplyDecision, ReplyRequest, decide_reply,
};
use kuvert_core::domain::choose_action::{ChooseActionCommand, ChooseActionError};
use kuvert_core::domain::finalize_pending_action::FinalizeError;
use kuvert_core::domain::ingest_hermes::{
    HermesSignal, HermesWait, HermesWaitKind, IngestHermesError,
};
use kuvert_core::domain::ingest_linear::{
    IngestLinearError, LinearNotification, LinearNotificationType, LinearPage,
};
use kuvert_core::domain::propose_action::{ClaudeAnswer, ProposeActionError, Suggestion};
use kuvert_core::domain::queue::{
    ActionKind, AuditEntry, Awaiting, Basis, Confirmation, Connection, Content, Correction,
    DecisionQueue, DestructiveChange, EntryState, HermesWaitRef, Item, ItemBody, LinearTodo,
    Notice, Operation, Outage, PendingSlot, Proposal, ProposalFailure, ProposalNote, ProposalState,
    Question, QuestionAnswer, QueueEvent, Reflection, Settings, SnoozeOption, Source, SourceRef,
    Sources, SuggestedContent, UnconfirmedDraft, proposal_of,
};
use kuvert_core::domain::reconnect_source::{ReauthResult, ReconnectError};
use kuvert_core::domain::remake_proposal::{RemakeProposalCommand, RemakeProposalError};
use kuvert_core::domain::simple_types::{
    EntryId, Grace, ItemId, LinearCursor, ModelId, ReplyText, Timestamp, UntrustedText,
};
use kuvert_core::domain::skip_item::SkipItemError;
use kuvert_core::domain::snooze_item::{SnoozeItemCommand, SnoozeItemError};
use kuvert_core::domain::undo_pending_action::UndoError;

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

/// Claude Code の許可の要求。破壊的変更（DROP TABLE 1 件）を含む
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
        SourceRef::Other,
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
        SourceRef::Other,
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
        SourceRef::Other,
    )
}

/// Hermes の待ち。hm-db（セッション s2 の質問。選択肢の質問2つと自由に書く質問1つ）は検査の最初からキューにある
fn hermes_wait(item: &str) -> HermesWait {
    let choice = |p: &str| Question::Choice {
        prompt: p.to_string(),
        choices: vec!["choice-1".to_string(), "choice-2".to_string()],
        picked: None,
    };
    let (session, wait_ref, wait) = match item {
        "hm-db" => (
            "s2",
            HermesWaitRef::ClarifyBatch {
                request_id: "srq-db".to_string(),
                qids: vec!["q0".into(), "q1".into(), "q2".into()],
            },
            HermesWaitKind::ClarifyWait {
                questions: vec![
                    choice("q0"),
                    choice("q1"),
                    Question::Free {
                        prompt: "q2".to_string(),
                        text: String::new(),
                    },
                ],
            },
        ),
        "hm-approve" => (
            "s1",
            HermesWaitRef::Approval {
                prompt_id: "p-approve".to_string(),
                generation: 1,
            },
            HermesWaitKind::ApprovalWait {
                command: UntrustedText::new("rm -r -- /tmp/x"),
                description: UntrustedText::new("delete"),
            },
        ),
        "hm-turn" => (
            "s1",
            HermesWaitRef::Turn {
                turn_id: "t1".to_string(),
            },
            HermesWaitKind::TurnEndedWait {
                report: UntrustedText::new("done"),
            },
        ),
        _ => (
            "s2",
            HermesWaitRef::Turn {
                turn_id: "t2".to_string(),
            },
            HermesWaitKind::StoppedWait {
                error: UntrustedText::new("provider error"),
            },
        ),
    };
    HermesWait {
        item_id: id(item),
        session_id: session.to_string(),
        wait_ref,
        wait,
        received_at: Timestamp::from_secs(0),
        notice: notice(item),
    }
}

fn opened(item: &str) -> HermesSignal {
    HermesSignal::WaitOpened(Box::new(hermes_wait(item)))
}

fn clarify() -> Item {
    kuvert_core::domain::ingest_hermes::to_item(&hermes_wait("hm-db"))
}

fn all_items() -> Vec<Item> {
    vec![permission(), thread(), clarify(), bundle()]
}

/// Linear の通知（番号の順）。3つ目はリアクションで、取り込まない
fn linear_notification(seq: u64) -> LinearNotification {
    let (item, kind) = match seq {
        1 => ("ln-214", LinearNotificationType::AssignedToYou),
        2 => ("ln-215", LinearNotificationType::Mentioned),
        _ => ("ln-216", LinearNotificationType::Reacted),
    };
    LinearNotification {
        updated_at: LinearCursor::at(Timestamp::from_secs(seq)),
        item_id: id(item),
        notification_type: kind,
        notification_id: format!("n{seq}"),
        url: Some(format!("https://linear.example/{item}")),
        received_at: Timestamp::from_secs(seq),
        notice: notice(item),
        body: UntrustedText::new("issue body"),
    }
}

/// 番号が from から to までの Linear の通知（古い順）
fn page_of(from: u64, to: u64) -> LinearPage {
    LinearPage::Fetched((from..=to).map(linear_notification).collect())
}

/// Claude が付けうる説明（検査の候補）。理由だけ、または理由と Linear でやること
fn note() -> ProposalNote {
    ProposalNote {
        rationale: UntrustedText::new("why"),
        linear_todo: LinearTodo::NoLinearTodo,
    }
}

fn linear_note() -> ProposalNote {
    ProposalNote {
        rationale: UntrustedText::new("why"),
        linear_todo: LinearTodo::LinearSteps {
            comment: UntrustedText::new("comment-draft"),
            state: UntrustedText::new("In Review"),
        },
    }
}

fn suggests(kind: ActionKind, content: SuggestedContent, note: ProposalNote) -> ClaudeAnswer {
    ClaudeAnswer::ClaudeSuggests(Suggestion {
        kind,
        content,
        note,
    })
}

fn answers_full() -> SuggestedContent {
    SuggestedContent::Answers(vec![(0, "choice-1".into()), (1, "choice-2".into())])
}

/// ゲートウェイの様子 = つながる OR つながらない OR 受け付けたが応答が届かない（時間切れ）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GatewayMode {
    GatewayUp,
    GatewayDown,
    ResponseLost,
}

/// kuvert が外部へ送った1回
#[derive(Clone, Debug, PartialEq, Eq)]
struct SendCall {
    entry: EntryId,
    source: Source,
    resolved_at_send: bool,
}

/// Hermes が kuvert の返事で動いた1回（受け付けた承認・回答・指示）
#[derive(Clone, Debug, PartialEq, Eq)]
struct Effect {
    item: ItemId,
    entry: EntryId,
    key: String,
}

/// 外の世界: Hermes の待ちと、kuvert の返事で Hermes に起きたこと（decision-queue.qnt の World）
#[derive(Clone, Debug, Default)]
struct Hermes {
    open: BTreeSet<ItemId>,
    effects: Vec<Effect>,
    admitted: BTreeSet<String>,
    send_calls: Vec<SendCall>,
}

impl Hermes {
    /// Hermes が返事を受け取る（hermesReceive。実験で確かめた振る舞い）
    fn receive(
        &mut self,
        request: &ReplyRequest,
        source: Source,
        resolved: bool,
        mode: GatewayMode,
    ) -> HermesAnswer {
        self.send_calls.push(SendCall {
            entry: request.entry_id(),
            source,
            resolved_at_send: resolved,
        });
        if mode == GatewayMode::GatewayDown {
            return HermesAnswer::HermesUnreachable;
        }
        let effect = Effect {
            item: request.item_id().clone(),
            entry: request.entry_id(),
            key: request.key().as_str().to_string(),
        };
        let answer = match request.reply() {
            // prompt.submit: 同じ input_id なら同じ受付を返し、2回目は届けない
            HermesReply::PromptReply(_) => {
                if self.admitted.insert(effect.key.clone()) {
                    self.open.remove(&effect.item);
                    self.effects.push(effect);
                }
                HermesAnswer::HermesAccepted
            }
            // approval.respond・clarify.lock: 開いている待ちにだけ1回
            HermesReply::ApprovalReply(_) | HermesReply::ClarifyReply(_) => {
                if self.open.remove(&effect.item) {
                    self.effects.push(effect);
                    HermesAnswer::HermesAccepted
                } else {
                    HermesAnswer::HermesAlreadyResolved
                }
            }
        };
        match mode {
            GatewayMode::ResponseLost => HermesAnswer::HermesUnreachable,
            GatewayMode::GatewayUp | GatewayMode::GatewayDown => answer,
        }
    }
}

/// 直前の「各サービスに反映する」の補足（decision-queue.qnt の Note）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Note {
    Quiet,
    NothingSent,
    AlreadyHandled,
    NotSentResolved,
}

/// 保存される状態・アウトボックス・時計・外の世界・処理の途中の返事（decision-queue.qnt の var）
struct World {
    db: DecisionQueue,
    outbox: Vec<QueueEvent>,
    now: Timestamp,
    hermes: Hermes,
    in_flight: Option<(ReplyRequest, HermesAnswer)>,
    note: Note,
}

impl World {
    /// init: モックの初期設定。Linear は再認証が必要。Hermes では hm-db が開いている
    fn init() -> World {
        let sources = Sources::default().set(
            Source::Linear,
            Connection::NeedsReauth(Outage {
                since: Timestamp::from_secs(0),
                error: "expired".to_string(),
            }),
        );
        World {
            db: DecisionQueue::new(all_items(), sources, Settings::default()),
            outbox: Vec::new(),
            now: Timestamp::from_secs(0),
            hermes: Hermes {
                open: [id("hm-db")].into(),
                ..Hermes::default()
            },
            in_flight: None,
            note: Note::Quiet,
        }
    }

    /// 1回のワークフローの実行（commit）。成功なら状態とイベントをまとめて保存する。
    /// 失敗なら何も保存しない（failureSavesNothing）ことを確かめる
    fn run(&mut self, command: Command) -> Result<Vec<QueueEvent>, WorkflowError> {
        let before = (self.db.clone(), self.outbox.clone());
        let result = execute(&self.db, &command, self.now).map(|saved| {
            let (db, events) = saved.into_parts();
            self.db = db;
            self.outbox.extend(events.iter().cloned());
            events
        });
        if let Err(e) = &result {
            assert_eq!(self.db, before.0, "{e:?} saved state");
            assert_eq!(self.outbox, before.1, "{e:?} sent events");
        }
        self.note = Note::Quiet;
        result
    }

    fn choose(&mut self, item: &str, kind: ActionKind) -> Result<Vec<QueueEvent>, WorkflowError> {
        self.run(Command::ChooseAction(ChooseActionCommand {
            item_id: id(item),
            kind,
        }))
    }

    fn answer(&mut self, answer: ConfirmationAnswer) -> Result<Vec<QueueEvent>, WorkflowError> {
        self.run(Command::AnswerConfirmation(answer))
    }

    fn snooze(
        &mut self,
        item: &str,
        option: SnoozeOption,
    ) -> Result<Vec<QueueEvent>, WorkflowError> {
        self.run(Command::Snooze(SnoozeItemCommand {
            item_id: id(item),
            option,
        }))
    }

    fn propose(
        &mut self,
        item: &str,
        answer: ClaudeAnswer,
    ) -> Result<Vec<QueueEvent>, WorkflowError> {
        self.run(Command::Propose(id(item), answer))
    }

    fn remake(
        &mut self,
        item: &str,
        correction: &str,
        answer: ClaudeAnswer,
    ) -> Result<Vec<QueueEvent>, WorkflowError> {
        self.run(Command::Remake(
            RemakeProposalCommand {
                item_id: id(item),
                correction: correction.to_string(),
            },
            answer,
        ))
    }

    fn ingest_hermes(&mut self, signal: HermesSignal) -> Result<Vec<QueueEvent>, WorkflowError> {
        self.run(Command::IngestHermes(signal))
    }

    /// 各サービスに反映する: 送る前の判断。送るものがない・もう済んでいる・解消済みなら、ここで終わる
    fn reply_send(&mut self, entry: usize, mode: GatewayMode) {
        assert!(self.in_flight.is_none());
        let entry = entry_id(&self.db, entry);
        match decide_reply(&self.db, entry).unwrap() {
            ReplyDecision::NothingToSend => self.note = Note::NothingSent,
            ReplyDecision::AlreadyHandled => self.note = Note::AlreadyHandled,
            ReplyDecision::SkipResolved(saved) => {
                let (db, events) = saved.into_parts();
                assert!(events.is_empty());
                self.db = db;
                self.note = Note::NotSentResolved;
            }
            ReplyDecision::MustSend(request) => {
                let source = self.db.entry(entry).unwrap().source();
                let resolved = self.db.resolved_waits().contains(request.item_id());
                let answer = self.hermes.receive(&request, source, resolved, mode);
                self.in_flight = Some((request, answer));
                self.note = Note::Quiet;
            }
        }
    }

    /// 送った結果を記録する（1つのトランザクション）
    fn reply_record(&mut self) {
        let (request, answer) = self.in_flight.take().unwrap();
        self.run(Command::RecordReply(request, answer)).unwrap();
    }

    /// 送信と記録の間で落ちる。送った結果は記録されない
    fn crash_after_send(&mut self) {
        assert!(self.in_flight.take().is_some());
    }

    // 世界の変化（ワークフローではない）

    fn edit_draft(&mut self, item: &str, text: &str) {
        self.db =
            kuvert_core::command::change(&self.db, &Change::EditDraft(id(item), text.to_string()))
                .into_parts()
                .0;
    }

    fn answer_question(&mut self, item: &str, index: usize, choice: usize) {
        self.db = kuvert_core::command::change(
            &self.db,
            &Change::AnswerQuestion(id(item), index, QuestionAnswer::Pick(choice)),
        )
        .into_parts()
        .0;
    }

    fn change_settings(&mut self, agent: bool, housekeeping: bool) {
        let settings = Settings::new(agent, housekeeping, Grace::TenSeconds)
            .with_model(self.db.settings().model().clone());
        self.db = kuvert_core::command::change(&self.db, &Change::Settings(settings))
            .into_parts()
            .0;
    }

    fn change_model(&mut self, model: &str) {
        let settings = self
            .db
            .settings()
            .clone()
            .with_model(ModelId::parse(model).unwrap());
        self.db = kuvert_core::command::change(&self.db, &Change::Settings(settings))
            .into_parts()
            .0;
    }

    fn advance_clock(&mut self, secs: u64) {
        self.now = self.now.plus_secs(secs);
    }

    fn hermes_raises(&mut self, item: &str) {
        self.hermes.open.insert(id(item));
    }

    fn terminal_answers(&mut self, item: &str) {
        self.hermes.open.remove(&id(item));
    }

    // 観察

    fn queue_ids(&self) -> Vec<&str> {
        self.db.queue().iter().map(|i| i.id().as_str()).collect()
    }

    fn finalized_ids(&self) -> Vec<&str> {
        self.db
            .finalized()
            .iter()
            .map(|f| f.item().id().as_str())
            .collect()
    }

    fn dismissed_ids(&self) -> Vec<&str> {
        self.db.dismissed().iter().map(ItemId::as_str).collect()
    }

    fn resolved_ids(&self) -> Vec<&str> {
        self.db
            .resolved_waits()
            .iter()
            .map(ItemId::as_str)
            .collect()
    }

    fn pending_operation(&self) -> Option<&Operation> {
        match self.db.pending() {
            PendingSlot::NothingPending => None,
            PendingSlot::GraceRunning(p) => Some(p.operation()),
        }
    }

    fn showing(&self) -> Option<(&str, ActionKind, &Content, &Basis)> {
        match self.db.awaiting() {
            Awaiting::NoDialog => None,
            Awaiting::Showing(p) => {
                Some((p.item().id().as_str(), p.kind(), p.content(), p.basis()))
            }
        }
    }

    fn entry(&self, n: usize) -> &AuditEntry {
        &self.db.log()[n]
    }

    fn finalized_events(&self) -> usize {
        self.outbox
            .iter()
            .filter(|e| matches!(e, QueueEvent::ActionFinalized { .. }))
            .count()
    }

    fn proposal(&self, item: &str) -> &ProposalState {
        proposal_of(&self.db, &id(item))
    }
}

fn entry_id(db: &DecisionQueue, n: usize) -> EntryId {
    db.log()[n].id()
}

fn reply(text: &str) -> Content {
    Content::ReplyBody(ReplyText::parse(text).unwrap())
}

fn act(kind: ActionKind, content: Content) -> Operation {
    Operation::Act { kind, content }
}

fn proposed(
    kind: ActionKind,
    content: Content,
    model: &str,
    revision: u32,
    correction: Option<&str>,
    note: ProposalNote,
) -> (ActionKind, Content, ModelId, u32, Correction, ProposalNote) {
    (
        kind,
        content,
        ModelId::parse(model).unwrap(),
        revision,
        correction.map_or(Correction::NoCorrection, |c| {
            Correction::CorrectionText(
                kuvert_core::domain::simple_types::CorrectionText::parse(c).unwrap(),
            )
        }),
        note,
    )
}

fn parts(p: &Proposal) -> (ActionKind, Content, ModelId, u32, Correction, ProposalNote) {
    (
        p.kind(),
        p.content().clone(),
        p.model().clone(),
        p.revision(),
        p.correction().clone(),
        p.note().clone(),
    )
}

fn proposal_parts(
    state: &ProposalState,
) -> Option<(ActionKind, Content, ModelId, u32, Correction, ProposalNote)> {
    match state {
        ProposalState::Proposed(p) => Some(parts(p)),
        ProposalState::NoProposal | ProposalState::ProposalFailed(_) => None,
    }
}

fn basis_parts(
    basis: &Basis,
) -> Option<(ActionKind, Content, ModelId, u32, Correction, ProposalNote)> {
    match basis {
        Basis::ByProposal(p) => Some(parts(p)),
        Basis::ByHand => None,
    }
}

fn answers_content() -> Content {
    let db = DecisionQueue::new(vec![clarify()], Sources::default(), Settings::default());
    let db = kuvert_core::command::change(
        &db,
        &Change::AnswerQuestion(id("hm-db"), 0, QuestionAnswer::Pick(0)),
    )
    .into_parts()
    .0;
    let db = kuvert_core::command::change(
        &db,
        &Change::AnswerQuestion(id("hm-db"), 1, QuestionAnswer::Pick(1)),
    )
    .into_parts()
    .0;
    let item = db.queue()[0].clone();
    match kuvert_core::domain::choose_action::build_content(&item, ActionKind::AnswerAgent) {
        Ok(c) => c,
        Err(e) => panic!("{e:?}"),
    }
}

const DEFAULT_MODEL: &str = "claude-opus-5-5";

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
        Some((
            "sl-release",
            ActionKind::SendReply,
            &reply("draft-a"),
            &Basis::ByHand
        ))
    );
    assert_eq!(w.db.queue(), &all_items()[..]);
    assert!(w.db.log().is_empty());

    w.answer(ConfirmationAnswer::Proceed).unwrap();
    assert_eq!(w.showing(), None);
    assert_eq!(
        w.pending_operation(),
        Some(&act(ActionKind::SendReply, reply("draft-a")))
    );
    assert_eq!(w.queue_ids(), ["cc-migrate", "hm-db", "gm-billing"]);
    assert!(w.outbox.is_empty());

    w.advance_clock(10);
    w.run(Command::Finalize).unwrap();
    assert_eq!(w.finalized_ids(), ["sl-release"]);
    assert_eq!(w.db.pending(), &PendingSlot::NothingPending);
    assert_eq!(
        w.outbox,
        [QueueEvent::ActionFinalized {
            entry_id: entry_id(&w.db, 0),
            item_id: id("sl-release"),
            source: Source::Slack,
            operation: act(ActionKind::SendReply, reply("draft-a")),
        }]
    );
    assert_eq!(w.entry(0).state(), EntryState::Finalized);
    assert_eq!(
        w.entry(0).confirmation(),
        &Confirmation::ConfirmedInDialog(reply("draft-a"))
    );
    assert_eq!(w.entry(0).reflection(), Reflection::NotReflected);
    assert_eq!(w.entry(0).at(), Timestamp::from_secs(0));

    w.reply_send(0, GatewayMode::GatewayUp);
    assert_eq!(w.note, Note::NothingSent);
    assert!(w.hermes.send_calls.is_empty());
    assert_eq!(w.entry(0).reflection(), Reflection::NotReflected);
}

/// cancelKeepsItemInQueueTest
#[test]
fn cancel_keeps_item_in_queue() {
    let mut w = World::init();
    w.choose("sl-release", ActionKind::SendReply).unwrap();
    w.answer(ConfirmationAnswer::Cancel).unwrap();
    assert_eq!(w.showing(), None);
    assert_eq!(w.db.queue(), &all_items()[..]);
    assert!(w.db.log().is_empty());
    assert_eq!(w.db.pending(), &PendingSlot::NothingPending);
}

/// blankDraftCannotBeSentTest
#[test]
fn blank_draft_cannot_be_sent() {
    let mut w = World::init();
    w.edit_draft("sl-release", "  ");
    assert_eq!(
        w.choose("sl-release", ActionKind::SendReply),
        Err(WorkflowError::ChooseAction(ChooseActionError::BlankReply))
    );
}

/// answerNeedsAllChoicesTest
#[test]
fn answer_needs_all_choices() {
    let mut w = World::init();
    w.answer_question("hm-db", 0, 0);
    assert_eq!(
        w.choose("hm-db", ActionKind::AnswerAgent),
        Err(WorkflowError::ChooseAction(
            ChooseActionError::UnansweredQuestions
        ))
    );
    w.answer_question("hm-db", 1, 1);
    w.choose("hm-db", ActionKind::AnswerAgent).unwrap();
    assert_eq!(
        w.pending_operation(),
        Some(&act(ActionKind::AnswerAgent, answers_content()))
    );
    assert_eq!(w.entry(0).confirmation(), &Confirmation::NoDialogNeeded);
    assert_eq!(w.entry(0).basis(), &Basis::ByHand);
}

/// destructiveAllowAsksEvenWhenSettingIsOffTest
#[test]
fn destructive_allow_asks_even_when_setting_is_off() {
    let mut w = World::init();
    w.choose("cc-migrate", ActionKind::Allow).unwrap();
    assert_eq!(
        w.showing(),
        Some((
            "cc-migrate",
            ActionKind::Allow,
            &Content::NoContent,
            &Basis::ByHand
        ))
    );
    assert_eq!(w.db.pending(), &PendingSlot::NothingPending);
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
    w.change_settings(false, true);
    w.choose("sl-release", ActionKind::MarkDone).unwrap();
    assert_eq!(
        w.showing(),
        Some((
            "sl-release",
            ActionKind::MarkDone,
            &Content::NoContent,
            &Basis::ByHand
        ))
    );
}

/// dialogBlocksOtherActionsTest
#[test]
fn dialog_blocks_other_actions() {
    let mut w = World::init();
    w.choose("sl-release", ActionKind::SendReply).unwrap();
    assert_eq!(
        w.choose("gm-billing", ActionKind::ArchiveAll),
        Err(WorkflowError::ChooseAction(
            ChooseActionError::ConfirmationOpen
        ))
    );
}

/// undoPutsItemBackAtSamePlaceTest
#[test]
fn undo_puts_item_back_at_same_place() {
    let mut w = World::init();
    w.choose("sl-release", ActionKind::MarkDone).unwrap();
    assert_eq!(w.queue_ids(), ["cc-migrate", "hm-db", "gm-billing"]);
    w.advance_clock(9);
    w.run(Command::Undo).unwrap();
    assert_eq!(w.db.queue(), &all_items()[..]);
    assert_eq!(w.db.pending(), &PendingSlot::NothingPending);
    assert_eq!(w.entry(0).state(), EntryState::Undone);
    assert!(w.outbox.is_empty());
}

/// undoAfterGraceIsRejectedTest
#[test]
fn undo_after_grace_is_rejected() {
    let mut w = World::init();
    w.choose("sl-release", ActionKind::MarkDone).unwrap();
    w.advance_clock(10);
    assert_eq!(
        w.run(Command::Undo),
        Err(WorkflowError::Undo(UndoError::GraceExpired))
    );
    w.run(Command::Finalize).unwrap();
    assert_eq!(w.finalized_ids(), ["sl-release"]);
    assert_eq!(
        w.run(Command::Undo),
        Err(WorkflowError::Undo(UndoError::NothingToUndo))
    );
}

/// finalizeBeforeGraceDoesNothingTest
#[test]
fn finalize_before_grace_does_nothing() {
    let mut w = World::init();
    w.choose("sl-release", ActionKind::MarkDone).unwrap();
    w.advance_clock(9);
    assert_eq!(
        w.run(Command::Finalize),
        Err(WorkflowError::Finalize(FinalizeError::GraceNotOver))
    );
}

/// nextActionFinalizesPreviousTest
#[test]
fn next_action_finalizes_previous() {
    let mut w = World::init();
    w.choose("sl-release", ActionKind::MarkDone).unwrap();
    w.choose("gm-billing", ActionKind::ArchiveAll).unwrap();
    assert_eq!(w.finalized_ids(), ["sl-release"]);
    assert_eq!(
        w.pending_operation(),
        Some(&act(ActionKind::ArchiveAll, Content::NoContent))
    );
    assert_eq!(
        w.outbox,
        [QueueEvent::ActionFinalized {
            entry_id: entry_id(&w.db, 0),
            item_id: id("sl-release"),
            source: Source::Slack,
            operation: act(ActionKind::MarkDone, Content::NoContent),
        }]
    );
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

/// snoozeReturnsItemWhenTimeComesTest（スヌーズの時刻は日本時間の暦。1 時間後は今 + 3600 秒）
#[test]
fn snooze_returns_item_when_time_comes() {
    let mut w = World::init();
    w.snooze("sl-release", SnoozeOption::InOneHour).unwrap();
    w.advance_clock(10);
    w.run(Command::Finalize).unwrap();
    let snoozed: Vec<_> =
        w.db.snoozed()
            .iter()
            .map(|s| (s.item().id().as_str(), s.until()))
            .collect();
    assert_eq!(snoozed, [("sl-release", Timestamp::from_secs(3600))]);
    assert_eq!(w.queue_ids(), ["cc-migrate", "hm-db", "gm-billing"]);
    w.advance_clock(3590);
    w.run(Command::Wake).unwrap();
    assert!(w.db.snoozed().is_empty());
    assert_eq!(
        w.queue_ids(),
        ["cc-migrate", "hm-db", "gm-billing", "sl-release"]
    );
}

/// bundleCannotBeSnoozedTest
#[test]
fn bundle_cannot_be_snoozed() {
    let mut w = World::init();
    assert_eq!(
        w.snooze("gm-billing", SnoozeOption::Tonight),
        Err(WorkflowError::Snooze(SnoozeItemError::NotSnoozable))
    );
}

/// actionNotOfferedTest
#[test]
fn action_not_offered() {
    let mut w = World::init();
    assert_eq!(
        w.choose("sl-release", ActionKind::Merge),
        Err(WorkflowError::ChooseAction(
            ChooseActionError::ActionNotOffered
        ))
    );
}

/// reconnectTest
#[test]
fn reconnect() {
    let mut w = World::init();
    assert_eq!(
        w.run(Command::Reconnect(
            Source::Linear,
            ReauthResult::ReauthRejected
        )),
        Err(WorkflowError::Reconnect(ReconnectError::ReauthFailed))
    );
    assert!(matches!(
        w.db.sources().get(Source::Linear),
        Connection::NeedsReauth(_)
    ));
    w.run(Command::Reconnect(
        Source::Linear,
        ReauthResult::ReauthSucceeded,
    ))
    .unwrap();
    assert_eq!(w.db.sources().get(Source::Linear), &Connection::Connected);
    assert_eq!(w.outbox, [QueueEvent::SourceReconnected(Source::Linear)]);
    assert_eq!(
        w.run(Command::Reconnect(
            Source::Slack,
            ReauthResult::ReauthSucceeded
        )),
        Err(WorkflowError::Reconnect(ReconnectError::AlreadyConnected))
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
    assert!(w.db.queue().is_empty());
    let mut finalized = w.finalized_ids();
    finalized.sort_unstable();
    assert_eq!(finalized, ["cc-migrate", "gm-billing", "sl-release"]);
    assert_eq!(w.finalized_events(), 3);
    assert!(matches!(
        w.pending_operation(),
        Some(Operation::SnoozeUntil {
            option: SnoozeOption::TomorrowMorning,
            ..
        })
    ));
}

// --- 取り込み・提案・後回し・Hermes への返事 ---

/// clarifyProposalIsAcceptedAndDeliveredTest
#[test]
fn clarify_proposal_is_accepted_and_delivered() {
    let mut w = World::init();
    w.propose(
        "hm-db",
        suggests(ActionKind::AnswerAgent, answers_full(), note()),
    )
    .unwrap();
    let expected = proposed(
        ActionKind::AnswerAgent,
        answers_content(),
        DEFAULT_MODEL,
        0,
        None,
        note(),
    );
    assert_eq!(proposal_parts(w.proposal("hm-db")), Some(expected.clone()));
    assert_eq!(w.db.queue(), &all_items()[..]);
    assert!(w.db.log().is_empty());
    assert!(w.outbox.is_empty());

    w.run(Command::Accept(id("hm-db"))).unwrap();
    assert_eq!(w.showing(), None);
    assert_eq!(
        w.pending_operation(),
        Some(&act(ActionKind::AnswerAgent, answers_content()))
    );
    assert_eq!(basis_parts(w.entry(0).basis()), Some(expected));

    w.advance_clock(10);
    w.run(Command::Finalize).unwrap();
    w.reply_send(0, GatewayMode::GatewayUp);
    assert!(w.in_flight.is_some());
    assert_eq!(w.hermes.effects.len(), 1);
    assert_eq!(w.hermes.effects[0].item, id("hm-db"));
    assert_eq!(w.entry(0).reflection(), Reflection::NotReflected);

    w.reply_record();
    assert_eq!(w.entry(0).reflection(), Reflection::Reflected);
    assert!(w.in_flight.is_none());
    assert!(w.hermes.open.is_empty());

    // 同じ ActionFinalized がもう一度届いても、送らない
    w.reply_send(0, GatewayMode::GatewayUp);
    assert_eq!(w.note, Note::AlreadyHandled);
    assert_eq!(w.hermes.effects.len(), 1);
    assert_eq!(w.hermes.send_calls.len(), 1);
}

/// approvalProposalStillAsksTest
#[test]
fn approval_proposal_still_asks() {
    let mut w = World::init();
    w.hermes_raises("hm-approve");
    w.ingest_hermes(opened("hm-approve")).unwrap();
    assert_eq!(
        w.queue_ids(),
        [
            "cc-migrate",
            "sl-release",
            "hm-db",
            "gm-billing",
            "hm-approve"
        ]
    );
    assert_eq!(w.outbox, [QueueEvent::ItemIngested(id("hm-approve"))]);
    assert!(w.db.queue()[4].is_destructive());
    assert_eq!(
        w.ingest_hermes(opened("hm-approve")),
        Err(WorkflowError::IngestHermes(IngestHermesError::AlreadyKnown))
    );

    w.propose(
        "hm-approve",
        suggests(ActionKind::Allow, SuggestedContent::NoContent, note()),
    )
    .unwrap();
    w.run(Command::Accept(id("hm-approve"))).unwrap();
    let (shown, kind, content, basis) = w.showing().unwrap();
    assert_eq!(
        (shown, kind, content),
        ("hm-approve", ActionKind::Allow, &Content::NoContent)
    );
    assert_eq!(
        basis_parts(basis),
        Some(proposed(
            ActionKind::Allow,
            Content::NoContent,
            DEFAULT_MODEL,
            0,
            None,
            note()
        ))
    );
    assert_eq!(w.db.pending(), &PendingSlot::NothingPending);

    w.answer(ConfirmationAnswer::Proceed).unwrap();
    w.advance_clock(10);
    w.run(Command::Finalize).unwrap();
    w.reply_send(0, GatewayMode::GatewayUp);
    w.reply_record();
    assert_eq!(
        w.entry(0).confirmation(),
        &Confirmation::ConfirmedInDialog(Content::NoContent)
    );
    assert_eq!(w.entry(0).reflection(), Reflection::Reflected);
    assert_eq!(
        w.hermes.send_calls,
        [SendCall {
            entry: entry_id(&w.db, 0),
            source: Source::Hermes,
            resolved_at_send: false
        }]
    );
}

/// proposalFailureLeavesItemForHandTest
#[test]
fn proposal_failure_leaves_item_for_hand() {
    let mut w = World::init();
    w.propose("sl-release", ClaudeAnswer::ClaudeUnavailable)
        .unwrap();
    assert_eq!(
        w.proposal("sl-release"),
        &ProposalState::ProposalFailed(ProposalFailure::CallFailed)
    );
    assert_eq!(w.db.queue(), &all_items()[..]);
    assert!(w.db.log().is_empty());
    assert_eq!(
        w.run(Command::Accept(id("sl-release"))),
        Err(WorkflowError::Accept(
            AcceptProposalError::NoProposalToAccept
        ))
    );
    w.choose("sl-release", ActionKind::MarkDone).unwrap();
    assert_eq!(w.entry(0).basis(), &Basis::ByHand);
}

/// unusableProposalsAreDiscardedTest
#[test]
fn unusable_proposals_are_discarded() {
    let mut w = World::init();
    w.propose(
        "gm-billing",
        suggests(ActionKind::Merge, SuggestedContent::NoContent, note()),
    )
    .unwrap();
    assert_eq!(
        w.proposal("gm-billing"),
        &ProposalState::ProposalFailed(ProposalFailure::ActionNotInTable)
    );
    w.propose(
        "sl-release",
        suggests(
            ActionKind::SendReply,
            SuggestedContent::Reply("  ".into()),
            note(),
        ),
    )
    .unwrap();
    assert_eq!(
        w.proposal("sl-release"),
        &ProposalState::ProposalFailed(ProposalFailure::ContentInvalid)
    );
    w.propose(
        "hm-db",
        suggests(
            ActionKind::AnswerAgent,
            SuggestedContent::Answers(vec![(0, "choice-1".into())]),
            note(),
        ),
    )
    .unwrap();
    assert_eq!(
        w.proposal("hm-db"),
        &ProposalState::ProposalFailed(ProposalFailure::ContentInvalid)
    );
    w.propose("cc-migrate", ClaudeAnswer::ClaudeGarbled)
        .unwrap();
    assert_eq!(
        w.proposal("cc-migrate"),
        &ProposalState::ProposalFailed(ProposalFailure::MalformedAnswer)
    );
    w.propose(
        "gm-billing",
        suggests(ActionKind::ArchiveAll, SuggestedContent::NoContent, note()),
    )
    .unwrap();
    assert_eq!(
        proposal_parts(w.proposal("gm-billing")),
        Some(proposed(
            ActionKind::ArchiveAll,
            Content::NoContent,
            DEFAULT_MODEL,
            0,
            None,
            note()
        ))
    );
    assert_eq!(
        w.propose(
            "gm-billing",
            suggests(ActionKind::ArchiveAll, SuggestedContent::NoContent, note())
        ),
        Err(WorkflowError::Propose(ProposeActionError::AlreadyProposed))
    );
}

/// remakeNeedsCorrectionAndReplacesTest
#[test]
fn remake_needs_correction_and_replaces() {
    let mut w = World::init();
    w.propose(
        "sl-release",
        suggests(
            ActionKind::SendReply,
            SuggestedContent::Reply("ai-reply".into()),
            linear_note(),
        ),
    )
    .unwrap();
    // Slack の項目の提案に Linear でやることは残らない
    assert_eq!(
        proposal_parts(w.proposal("sl-release")),
        Some(proposed(
            ActionKind::SendReply,
            reply("ai-reply"),
            DEFAULT_MODEL,
            0,
            None,
            note()
        ))
    );
    let draft_b = || {
        suggests(
            ActionKind::SendReply,
            SuggestedContent::Reply("draft-b".into()),
            note(),
        )
    };
    assert_eq!(
        w.remake("sl-release", "  ", draft_b()),
        Err(WorkflowError::Remake(RemakeProposalError::BlankCorrection))
    );
    assert_eq!(
        w.remake("sl-release", "shorter", ClaudeAnswer::ClaudeUnavailable),
        Err(WorkflowError::Remake(RemakeProposalError::RemakeFailed(
            ProposalFailure::CallFailed
        )))
    );
    w.change_model("claude-other");
    w.remake("sl-release", "shorter", draft_b()).unwrap();
    let expected = proposed(
        ActionKind::SendReply,
        reply("draft-b"),
        "claude-other",
        1,
        Some("shorter"),
        note(),
    );
    assert_eq!(
        proposal_parts(w.proposal("sl-release")),
        Some(expected.clone())
    );
    w.run(Command::Accept(id("sl-release"))).unwrap();
    let (shown, kind, content, basis) = w.showing().unwrap();
    assert_eq!(
        (shown, kind, content),
        ("sl-release", ActionKind::SendReply, &reply("draft-b"))
    );
    assert_eq!(basis_parts(basis), Some(expected));
}

/// skipMovesItemToTheEndTest
#[test]
fn skip_moves_item_to_the_end() {
    let mut w = World::init();
    w.choose("gm-billing", ActionKind::ArchiveAll).unwrap();
    w.run(Command::Skip(id("cc-migrate"))).unwrap();
    assert_eq!(w.queue_ids(), ["sl-release", "hm-db", "cc-migrate"]);
    assert!(w.db.queue()[2].skipped());
    assert!(!w.db.queue()[0].skipped());
    assert_eq!(
        w.pending_operation(),
        Some(&act(ActionKind::ArchiveAll, Content::NoContent))
    );
    assert_eq!(w.db.log().len(), 1);
    assert_eq!(w.entry(0).state(), EntryState::Pending);
    assert!(w.outbox.is_empty());

    w.choose("sl-release", ActionKind::SendReply).unwrap();
    assert_eq!(
        w.run(Command::Skip(id("gm-billing"))),
        Err(WorkflowError::Skip(SkipItemError::SkipDialogOpen))
    );
}

/// linearIsReadButNeverWrittenTest
#[test]
fn linear_is_read_but_never_written() {
    let mut w = World::init();
    assert_eq!(
        w.run(Command::IngestLinear(LinearPage::Fetched(Vec::new()))),
        Err(WorkflowError::IngestLinear(
            IngestLinearError::LinearNotConnected
        ))
    );
    w.run(Command::Reconnect(
        Source::Linear,
        ReauthResult::ReauthSucceeded,
    ))
    .unwrap();
    w.run(Command::IngestLinear(page_of(1, 3))).unwrap();
    assert_eq!(
        w.queue_ids(),
        [
            "cc-migrate",
            "sl-release",
            "hm-db",
            "gm-billing",
            "ln-214",
            "ln-215"
        ]
    );
    assert_eq!(
        w.db.linear_cursor(),
        Some(LinearCursor::at(Timestamp::from_secs(3)))
    );
    assert_eq!(
        w.outbox,
        [
            QueueEvent::SourceReconnected(Source::Linear),
            QueueEvent::ItemIngested(id("ln-214")),
            QueueEvent::ItemIngested(id("ln-215")),
        ]
    );

    // 重なったページ: 何も変わらない
    let before = (w.db.clone(), w.outbox.clone());
    w.run(Command::IngestLinear(page_of(2, 3))).unwrap();
    assert_eq!((w.db.clone(), w.outbox.clone()), before);

    // Linear の項目の提案は、Linear でやることを持つ
    w.propose(
        "ln-214",
        suggests(
            ActionKind::MarkDone,
            SuggestedContent::NoContent,
            linear_note(),
        ),
    )
    .unwrap();
    assert_eq!(
        proposal_parts(w.proposal("ln-214")),
        Some(proposed(
            ActionKind::MarkDone,
            Content::NoContent,
            DEFAULT_MODEL,
            0,
            None,
            linear_note()
        ))
    );

    w.choose("ln-214", ActionKind::MarkDone).unwrap();
    w.advance_clock(10);
    w.run(Command::Finalize).unwrap();
    w.reply_send(0, GatewayMode::GatewayUp);
    assert_eq!(w.note, Note::NothingSent);
    assert!(w.hermes.send_calls.is_empty());
    assert_eq!(w.entry(0).reflection(), Reflection::NotReflected);

    w.run(Command::IngestLinear(LinearPage::Unauthorized))
        .unwrap();
    assert!(matches!(
        w.db.sources().get(Source::Linear),
        Connection::NeedsReauth(_)
    ));
    assert_eq!(
        w.run(Command::IngestLinear(LinearPage::Fetched(Vec::new()))),
        Err(WorkflowError::IngestLinear(
            IngestLinearError::LinearNotConnected
        ))
    );
}

/// settledWaitLeavesQueueAndDialogTest
#[test]
fn settled_wait_leaves_queue_and_dialog() {
    let mut w = World::init();
    w.change_settings(true, false);
    w.propose(
        "hm-db",
        suggests(ActionKind::AnswerAgent, answers_full(), note()),
    )
    .unwrap();
    w.run(Command::Accept(id("hm-db"))).unwrap();
    assert!(w.showing().is_some());
    w.terminal_answers("hm-db");
    w.ingest_hermes(HermesSignal::WaitSettled(id("hm-db")))
        .unwrap();
    assert_eq!(w.queue_ids(), ["cc-migrate", "sl-release", "gm-billing"]);
    assert_eq!(w.showing(), None);
    assert_eq!(w.dismissed_ids(), ["hm-db"]);
    assert_eq!(w.resolved_ids(), ["hm-db"]);
    assert_eq!(
        w.ingest_hermes(HermesSignal::WaitSettled(id("hm-db"))),
        Err(WorkflowError::IngestHermes(
            IngestHermesError::AlreadyResolved
        ))
    );
    assert_eq!(
        w.ingest_hermes(opened("hm-db")),
        Err(WorkflowError::IngestHermes(IngestHermesError::AlreadyKnown))
    );
}

/// resolvedDuringGraceGetsNoReplyTest
#[test]
fn resolved_during_grace_gets_no_reply() {
    let mut w = World::init();
    w.hermes_raises("hm-approve");
    w.ingest_hermes(opened("hm-approve")).unwrap();
    w.choose("hm-approve", ActionKind::Deny).unwrap();
    w.terminal_answers("hm-approve");
    w.ingest_hermes(HermesSignal::WaitSettled(id("hm-approve")))
        .unwrap();
    assert_eq!(w.resolved_ids(), ["hm-approve"]);
    assert!(w.dismissed_ids().is_empty());
    assert_eq!(
        w.pending_operation(),
        Some(&act(ActionKind::Deny, Content::NoContent))
    );
    w.advance_clock(10);
    w.run(Command::Finalize).unwrap();
    w.reply_send(0, GatewayMode::GatewayUp);
    assert_eq!(w.note, Note::NotSentResolved);
    assert!(w.hermes.send_calls.is_empty());
    assert_eq!(w.entry(0).reflection(), Reflection::NotAnswerable);
}

/// snoozedWaitResolvedDuringGraceIsDismissedTest
#[test]
fn snoozed_wait_resolved_during_grace_is_dismissed() {
    let mut w = World::init();
    w.snooze("hm-db", SnoozeOption::InOneHour).unwrap();
    w.terminal_answers("hm-db");
    w.ingest_hermes(HermesSignal::WaitSettled(id("hm-db")))
        .unwrap();
    w.advance_clock(10);
    w.run(Command::Finalize).unwrap();
    assert!(w.db.snoozed().is_empty());
    assert_eq!(w.dismissed_ids(), ["hm-db"]);
    assert_eq!(w.resolved_ids(), ["hm-db"]);
    w.advance_clock(3600);
    w.run(Command::Wake).unwrap();
    assert_eq!(w.queue_ids(), ["cc-migrate", "sl-release", "gm-billing"]);
}

/// undoAfterResolvedDismissesTest
#[test]
fn undo_after_resolved_dismisses() {
    let mut w = World::init();
    w.hermes_raises("hm-approve");
    w.ingest_hermes(opened("hm-approve")).unwrap();
    w.choose("hm-approve", ActionKind::Deny).unwrap();
    w.ingest_hermes(HermesSignal::OpenWaitsListed([id("hm-db")].into()))
        .unwrap();
    assert_eq!(w.resolved_ids(), ["hm-approve"]);
    w.run(Command::Undo).unwrap();
    assert_eq!(w.db.queue(), &all_items()[..]);
    assert_eq!(w.dismissed_ids(), ["hm-approve"]);
    assert_eq!(w.entry(0).state(), EntryState::Undone);
}

/// reconcileResolvesMissedSettleTest
#[test]
fn reconcile_resolves_missed_settle() {
    let mut w = World::init();
    w.hermes_raises("hm-approve");
    w.ingest_hermes(opened("hm-approve")).unwrap();
    w.terminal_answers("hm-approve");
    w.ingest_hermes(HermesSignal::OpenWaitsListed([id("hm-db")].into()))
        .unwrap();
    assert_eq!(w.db.queue(), &all_items()[..]);
    assert_eq!(w.dismissed_ids(), ["hm-approve"]);
}

/// newWaitSupersedesTurnReportTest
#[test]
fn new_wait_supersedes_turn_report() {
    let mut w = World::init();
    w.hermes_raises("hm-turn");
    w.ingest_hermes(opened("hm-turn")).unwrap();
    w.hermes_raises("hm-approve");
    w.ingest_hermes(opened("hm-approve")).unwrap();
    assert_eq!(
        w.queue_ids(),
        [
            "cc-migrate",
            "sl-release",
            "hm-db",
            "gm-billing",
            "hm-approve"
        ]
    );
    assert_eq!(w.dismissed_ids(), ["hm-turn"]);
    assert_eq!(w.resolved_ids(), ["hm-turn"]);
}

/// failedInstructionIsRetriedOnceTest
#[test]
fn failed_instruction_is_retried_once() {
    let mut w = World::init();
    w.hermes_raises("hm-turn");
    w.ingest_hermes(opened("hm-turn")).unwrap();
    assert_eq!(
        w.choose("hm-turn", ActionKind::SendInstruction),
        Err(WorkflowError::ChooseAction(
            ChooseActionError::BlankInstruction
        ))
    );
    w.edit_draft("hm-turn", "draft-b");
    w.choose("hm-turn", ActionKind::SendInstruction).unwrap();
    w.advance_clock(10);
    w.run(Command::Finalize).unwrap();
    w.reply_send(0, GatewayMode::GatewayDown);
    w.reply_record();
    assert_eq!(w.entry(0).reflection(), Reflection::SendFailed);
    assert!(w.hermes.effects.is_empty());
    w.reply_send(0, GatewayMode::ResponseLost);
    w.reply_record();
    assert_eq!(w.entry(0).reflection(), Reflection::SendFailed);
    assert_eq!(w.hermes.effects.len(), 1);
    w.reply_send(0, GatewayMode::GatewayUp);
    w.reply_record();
    assert_eq!(w.entry(0).reflection(), Reflection::Reflected);
    assert_eq!(w.hermes.effects.len(), 1);
    assert_eq!(w.hermes.effects[0].item, id("hm-turn"));
    assert_eq!(w.hermes.send_calls.len(), 3);
}

/// crashBetweenSendAndRecordSendsNoSecondInstructionTest
#[test]
fn crash_between_send_and_record_sends_no_second_instruction() {
    let mut w = World::init();
    w.hermes_raises("hm-stop");
    w.ingest_hermes(opened("hm-stop")).unwrap();
    w.edit_draft("hm-stop", "draft-a");
    w.choose("hm-stop", ActionKind::SendInstruction).unwrap();
    w.advance_clock(10);
    w.run(Command::Finalize).unwrap();
    w.reply_send(0, GatewayMode::GatewayUp);
    w.crash_after_send();
    assert_eq!(w.entry(0).reflection(), Reflection::NotReflected);
    assert_eq!(w.hermes.effects.len(), 1);
    assert!(w.in_flight.is_none());
    w.reply_send(0, GatewayMode::GatewayUp);
    w.reply_record();
    assert_eq!(w.entry(0).reflection(), Reflection::Reflected);
    assert_eq!(w.hermes.effects.len(), 1);
}

/// hermesAlreadyResolvedIsRecordedTest
#[test]
fn hermes_already_resolved_is_recorded() {
    let mut w = World::init();
    w.hermes_raises("hm-approve");
    w.ingest_hermes(opened("hm-approve")).unwrap();
    w.choose("hm-approve", ActionKind::Deny).unwrap();
    w.advance_clock(10);
    w.run(Command::Finalize).unwrap();
    w.terminal_answers("hm-approve");
    w.reply_send(0, GatewayMode::GatewayUp);
    w.reply_record();
    assert_eq!(w.entry(0).reflection(), Reflection::NotAnswerable);
    assert_eq!(w.resolved_ids(), ["hm-approve"]);
    assert!(w.hermes.effects.is_empty());
}

// =====================================================================
// 仕様の run ではないが、型が守ること（スマートコンストラクタと表）
// =====================================================================

/// 承認は once・deny・session の 3 つだけ（合意 B2）。Hermes 以外には何も送らない
#[test]
fn approval_choices_are_the_agreed_three() {
    use kuvert_core::domain::apply_to_source::ApprovalChoice;
    let wires: Vec<_> = [
        ApprovalChoice::Once,
        ApprovalChoice::Deny,
        ApprovalChoice::Session,
    ]
    .iter()
    .map(|c| c.wire())
    .collect();
    assert_eq!(wires, ["once", "deny", "session"]);
}
