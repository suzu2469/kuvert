//! 画面と時計と取り込みから届く入力（Command）を、ドメインのワークフローの呼び出しにする（アプリケーションの層）。
//!
//! どの入力も「今の状態 → 判断（純粋関数）→ 保存するもの（Saved）」で、失敗なら `Err` で何も保存しない。
//! 外部への呼び出しの答え（Linear のページ、Claude の答え、Hermes の答え、再認証の答え）は入力に入れて渡すので、
//! ここも純粋。保存先（kuvert-runtime の SQLite、テストのメモリ）は `execute` の結果を1トランザクションで書くだけ。
//!
//! 仕様: docs/workflows/decision-queue.qnt（commit: 成功なら状態とイベントをまとめて保存、失敗なら何も保存しない）

use crate::calendar::JstCalendar;
use crate::domain::accept_proposal::{AcceptProposalError, accept_proposal};
use crate::domain::answer_confirmation::{
    AnswerConfirmationError, ConfirmationAnswer, answer_confirmation,
};
use crate::domain::apply_to_source::{
    HermesAnswer, ReplyRequest, SlackAnswer, SlackCheck, SlackRequest, record_reply,
    record_slack_check, record_slack_reply,
};
use crate::domain::choose_action::{ChooseActionCommand, ChooseActionError, choose_action};
use crate::domain::finalize_pending_action::{FinalizeError, finalize_pending_action};
use crate::domain::ingest_hermes::{HermesSignal, IngestHermesError, ingest_hermes};
use crate::domain::ingest_linear::{IngestLinearError, LinearPage, ingest_linear};
use crate::domain::ingest_slack::{IngestSlackError, SlackSignal, ingest_slack};
use crate::domain::propose_action::{ClaudeAnswer, ProposeActionError, propose_action};
use crate::domain::queue::{DecisionQueue, QuestionAnswer, Saved, Settings, SlackAccount, Source};
use crate::domain::reconnect_source::{ReauthResult, ReconnectError, reconnect_source};
use crate::domain::remake_proposal::{RemakeProposalCommand, RemakeProposalError, remake_proposal};
use crate::domain::simple_types::{EntryId, ItemId, Timestamp};
use crate::domain::skip_item::{SkipItemError, skip_item};
use crate::domain::snooze_item::{SnoozeItemCommand, SnoozeItemError, snooze_item};
use crate::domain::undo_pending_action::{UndoError, undo_pending_action};
use crate::domain::wake_snoozed_items::wake_snoozed_items;

/// 1回のワークフローの入力（README の一覧）
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    ChooseAction(ChooseActionCommand),
    AnswerConfirmation(ConfirmationAnswer),
    Snooze(SnoozeItemCommand),
    Undo,
    Finalize,
    Wake,
    Reconnect(Source, ReauthResult),
    IngestLinear(LinearPage),
    IngestHermes(HermesSignal),
    IngestSlack(SlackSignal),
    Propose(ItemId, ClaudeAnswer),
    Remake(RemakeProposalCommand, ClaudeAnswer),
    Accept(ItemId),
    Skip(ItemId),
    RecordReply(ReplyRequest, HermesAnswer),
    RecordSlackReply(SlackRequest, SlackAnswer),
    RecordSlackCheck(SlackRequest, SlackCheck),
}

/// ワークフローではない世界の変化（ルール11）: 下書き・回答・リアクションの絵文字の入力、設定。確定まで外に何も出ない
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    EditDraft(ItemId, String),
    AnswerQuestion(ItemId, usize, QuestionAnswer),
    /// リアクションの絵文字を選ぶ（Slack の name）
    PickReaction(ItemId, String),
    Settings(Settings),
    /// Slack にトークンを貼った（auth.test の持ち主を、まだ知らなければ覚える）
    RememberSlackAccount(SlackAccount),
    /// Slack のトークンを消した（持ち主を忘れる）
    ForgetSlackAccount,
}

/// 外部の呼び出しが要る頼みごと（runtime が、呼ぶ前の判断 → 呼ぶ → Command の順に進める）
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// 提案を作る（「作れなかった」の「もう一度」）
    Propose(ItemId),
    /// 直しの文章で提案を作り直す
    Remake(RemakeProposalCommand),
    /// 「送れなかった」の再試行
    Reply(EntryId),
    /// 再接続: 鍵を確かめて（ReauthResult）から reconnect-source を進める
    Reconnect(Source),
}

/// どのワークフローが、なぜ失敗したか（何も保存していない）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkflowError {
    ChooseAction(ChooseActionError),
    AnswerConfirmation(AnswerConfirmationError),
    Snooze(SnoozeItemError),
    Undo(UndoError),
    Finalize(FinalizeError),
    Reconnect(ReconnectError),
    IngestLinear(IngestLinearError),
    IngestHermes(IngestHermesError),
    IngestSlack(IngestSlackError),
    Propose(ProposeActionError),
    Remake(RemakeProposalError),
    Accept(AcceptProposalError),
    Skip(SkipItemError),
}

/// 入力を判断する（保存はしない）。スヌーズの時刻は日本時間の暦（JstCalendar）で求める
pub fn execute(
    db: &DecisionQueue,
    command: &Command,
    now: Timestamp,
) -> Result<Saved, WorkflowError> {
    match command {
        Command::ChooseAction(c) => choose_action(db, c, now).map_err(WorkflowError::ChooseAction),
        Command::AnswerConfirmation(a) => {
            answer_confirmation(db, *a, now).map_err(WorkflowError::AnswerConfirmation)
        }
        Command::Snooze(c) => snooze_item(db, c, now, &JstCalendar).map_err(WorkflowError::Snooze),
        Command::Undo => undo_pending_action(db, now).map_err(WorkflowError::Undo),
        Command::Finalize => finalize_pending_action(db, now).map_err(WorkflowError::Finalize),
        Command::Wake => Ok(wake_snoozed_items(db, now)),
        Command::Reconnect(source, reauth) => {
            reconnect_source(db, *source, reauth).map_err(WorkflowError::Reconnect)
        }
        Command::IngestLinear(page) => {
            ingest_linear(db, page, now).map_err(WorkflowError::IngestLinear)
        }
        Command::IngestHermes(signal) => {
            ingest_hermes(db, signal).map_err(WorkflowError::IngestHermes)
        }
        Command::IngestSlack(signal) => {
            ingest_slack(db, signal, now).map_err(WorkflowError::IngestSlack)
        }
        Command::Propose(id, answer) => {
            propose_action(db, id, answer.clone()).map_err(WorkflowError::Propose)
        }
        Command::Remake(c, answer) => {
            remake_proposal(db, c, answer.clone()).map_err(WorkflowError::Remake)
        }
        Command::Accept(id) => accept_proposal(db, id, now).map_err(WorkflowError::Accept),
        Command::Skip(id) => skip_item(db, id).map_err(WorkflowError::Skip),
        Command::RecordReply(request, answer) => Ok(record_reply(db, request, *answer)),
        Command::RecordSlackReply(request, answer) => {
            Ok(record_slack_reply(db, request, answer, now))
        }
        Command::RecordSlackCheck(request, check) => Ok(record_slack_check(db, request, *check)),
    }
}

/// 世界の変化を当てる（保存するのは状態だけ。イベントは出さない）
pub fn change(db: &DecisionQueue, change: &Change) -> Saved {
    let db = db.clone();
    let next = match change {
        Change::EditDraft(id, text) => db.edit_draft(id, text.clone()),
        Change::AnswerQuestion(id, index, answer) => db.answer_question(id, *index, answer.clone()),
        Change::PickReaction(id, name) => db.pick_reaction(id, name.clone()),
        Change::Settings(settings) => db.change_settings(settings.clone()),
        Change::RememberSlackAccount(account) => db.remember_slack_account(account.clone()),
        Change::ForgetSlackAccount => db.forget_slack_account(),
    };
    Saved::new(next, Vec::new())
}
