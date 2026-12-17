//! 操作を選ぶ（ChooseAction）。
//!
//! 文書: docs/workflows/choose-action.md
//! 仕様: docs/workflows/choose-action.qnt（ステップ）、docs/workflows/decision-queue.qnt（状態の遷移・守る性質・シナリオ）

use super::dependencies::{Clock, QueueStore};
use super::queue::{
    ActionKind, AgentAnswers, Awaiting, Confirmation, Content, DecisionQueue, Item, Operation,
    Preview, QueueEvent, Saved, actions_for, index_of, needs_confirm, start_grace,
    unanswered_count,
};
use super::simple_types::{ItemId, ReplyText, Timestamp};

/// 入力（ChooseActionCommand）= 項目 AND 操作の種類
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChooseActionCommand {
    pub item_id: ItemId,
    pub kind: ActionKind,
}

/// 失敗（ChooseActionError）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChooseActionError {
    /// 確認ダイアログを開いている
    ConfirmationOpen,
    /// 項目がキューにない（猶予中・確定済み・スヌーズ中・知らない項目）
    ItemNotInQueue,
    /// この項目の種類では選べない操作
    ActionNotOffered,
    /// 下書きが空か空白だけ（送信）
    BlankReply,
    /// 選択肢のある質問に答えていない（エージェントへの回答）
    UnansweredQuestions,
}

/// ステップ1: 確認中でないかを確かめる（EnsureNoDialog）
pub fn ensure_no_dialog(db: &DecisionQueue) -> Result<&DecisionQueue, ChooseActionError> {
    match db.awaiting() {
        Awaiting::NoDialog => Ok(db),
        Awaiting::Showing(_) => Err(ChooseActionError::ConfirmationOpen),
    }
}

/// ステップ2: 項目を読み込む（FindItem）
pub fn find_item<'a>(db: &'a DecisionQueue, id: &ItemId) -> Result<&'a Item, ChooseActionError> {
    index_of(db.queue(), id)
        .and_then(|i| db.queue().get(i))
        .ok_or(ChooseActionError::ItemNotInQueue)
}

/// ステップ3: 選べる操作かを確かめる（EnsureOffered）。表は項目の種類だけで決まる
pub fn ensure_offered(target: &Item, kind: ActionKind) -> Result<ActionKind, ChooseActionError> {
    if actions_for(target.kind()).contains(&kind) {
        Ok(kind)
    } else {
        Err(ChooseActionError::ActionNotOffered)
    }
}

/// ステップ4: 操作の中身を作る（BuildContent）。送信は空でない下書きから、回答は選択肢の質問すべての答えから
pub fn build_content(target: &Item, kind: ActionKind) -> Result<Content, ChooseActionError> {
    match kind {
        ActionKind::SendReply => target
            .draft()
            .and_then(|draft| ReplyText::parse(draft.text()).ok())
            .map(Content::ReplyBody)
            .ok_or(ChooseActionError::BlankReply),
        ActionKind::AnswerAgent => {
            if unanswered_count(target) > 0 {
                Err(ChooseActionError::UnansweredQuestions)
            } else {
                Ok(Content::AgentAnswers(AgentAnswers::of(target)))
            }
        }
        ActionKind::Approve
        | ActionKind::Merge
        | ActionKind::React
        | ActionKind::Allow
        | ActionKind::Deny
        | ActionKind::AllowForSession
        | ActionKind::SetStatus
        | ActionKind::Rerun
        | ActionKind::MarkDone
        | ActionKind::Archive
        | ActionKind::ArchiveAll => Ok(Content::NoContent),
    }
}

/// ステップ5: 確認が要るかを決める（DecideConfirmation）。要れば確認待ちとして保存し、要らなければ猶予を始める
pub fn decide_confirmation(
    db: &DecisionQueue,
    target: &Item,
    kind: ActionKind,
    content: Content,
    now: Timestamp,
) -> Saved {
    if needs_confirm(db.settings(), target, kind) {
        Saved::new(
            db.clone()
                .with_awaiting(Awaiting::Showing(Box::new(Preview::new(
                    target.clone(),
                    kind,
                    content,
                )))),
            Vec::new(),
        )
    } else {
        start_grace(
            db.clone(),
            target.clone(),
            Operation::Act { kind, content },
            Confirmation::NoDialogNeeded,
            now,
        )
    }
}

/// 操作を選ぶ（ChooseAction）: 確認中でない → 項目 → 選べる操作 → 中身 → 確認が要るか。最初の失敗で終わる
pub fn choose_action(
    db: &DecisionQueue,
    command: &ChooseActionCommand,
    now: Timestamp,
) -> Result<Saved, ChooseActionError> {
    let db = ensure_no_dialog(db)?;
    let target = find_item(db, &command.item_id)?;
    let kind = ensure_offered(target, command.kind)?;
    let content = build_content(target, kind)?;
    Ok(decide_confirmation(db, target, kind, content, now))
}

/// ワークフロー: 読み込み → 判断（choose_action）→ 保存。失敗したら何も保存しない
pub fn run(
    store: &mut impl QueueStore,
    clock: &impl Clock,
    command: &ChooseActionCommand,
) -> Result<Vec<QueueEvent>, ChooseActionError> {
    let saved = choose_action(&store.load(), command, clock.now())?;
    let events = saved.events().to_vec();
    store.save(saved);
    Ok(events)
}
