//! 操作を選ぶ（ChooseAction）。
//!
//! 文書: docs/workflows/choose-action.md
//! 仕様: docs/workflows/choose-action.qnt（ステップ）、docs/workflows/decision-queue.qnt（状態の遷移・守る性質・シナリオ）

use super::queue::{
    ActionKind, AgentAnswers, Awaiting, Basis, Confirmation, Content, DecisionQueue, Item,
    Operation, Preview, ReactionPick, Saved, SlackReaction, actions_for, index_of, needs_confirm,
    start_grace, unanswered_count,
};
use super::simple_types::{InstructionText, ItemId, ReplyText, Timestamp};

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
    /// 項目がキューにない（猶予中・確定済み・スヌーズ中・解消済み・知らない項目）
    ItemNotInQueue,
    /// この項目の種類では選べない操作
    ActionNotOffered,
    /// 下書きが空か空白だけ（送信）
    BlankReply,
    /// 次の指示が空か空白だけ（エージェントへの次の指示）
    BlankInstruction,
    /// 選択肢のある質問に答えていない（エージェントへの回答）
    UnansweredQuestions,
    /// リアクションの絵文字をまだ選んでいない（リアクション）
    NoReactionChosen,
    /// 選んだ絵文字が、選べるリアクションの集合にない（リアクション）
    ReactionNotOffered,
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

/// ステップ4: 操作の中身を作る（BuildContent）。送信と次の指示は空でない下書きから、回答は選択肢の質問すべての答えから、
/// リアクションは選んだ絵文字（選べる集合の中だけ）から
pub fn build_content(target: &Item, kind: ActionKind) -> Result<Content, ChooseActionError> {
    match kind {
        ActionKind::SendReply => target
            .draft()
            .and_then(|draft| ReplyText::parse(draft.text()).ok())
            .map(Content::ReplyBody)
            .ok_or(ChooseActionError::BlankReply),
        ActionKind::SendInstruction => target
            .draft()
            .and_then(|draft| InstructionText::parse(draft.text()).ok())
            .map(Content::Instruction)
            .ok_or(ChooseActionError::BlankInstruction),
        ActionKind::AnswerAgent => {
            if unanswered_count(target) > 0 {
                Err(ChooseActionError::UnansweredQuestions)
            } else {
                Ok(Content::AgentAnswers(AgentAnswers::of(target)))
            }
        }
        ActionKind::React => match target.reaction() {
            ReactionPick::ReactionPicked(name) => SlackReaction::parse(name)
                .map(Content::Reaction)
                .ok_or(ChooseActionError::ReactionNotOffered),
            ReactionPick::NoReactionPicked => Err(ChooseActionError::NoReactionChosen),
        },
        ActionKind::Approve
        | ActionKind::Merge
        | ActionKind::Allow
        | ActionKind::Deny
        | ActionKind::AllowForSession
        | ActionKind::Rerun
        | ActionKind::MarkDone
        | ActionKind::Archive
        | ActionKind::ArchiveAll => Ok(Content::NoContent),
    }
}

/// ステップ5: 確認が要るかを決める（DecideConfirmation）。要れば確認待ちとして保存し、要らなければ猶予を始める。
/// 出どころ（手で選んだ / 提案を承認した）は、プレビューと監査ログの記録に残す
pub fn decide_confirmation(
    db: &DecisionQueue,
    target: &Item,
    kind: ActionKind,
    content: Content,
    basis: Basis,
    now: Timestamp,
) -> Saved {
    if needs_confirm(db.settings(), target, kind) {
        Saved::new(
            db.clone()
                .with_awaiting(Awaiting::Showing(Box::new(Preview::new(
                    target.clone(),
                    kind,
                    content,
                    basis,
                )))),
            Vec::new(),
        )
    } else {
        start_grace(
            db.clone(),
            target.clone(),
            Operation::Act { kind, content },
            Confirmation::NoDialogNeeded,
            basis,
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
    Ok(decide_confirmation(
        db,
        target,
        kind,
        content,
        Basis::ByHand,
        now,
    ))
}
