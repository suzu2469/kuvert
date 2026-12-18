// 提案を作る（ProposeAction）の形式仕様
//
// 流れの説明は propose-action.md。状態の遷移・守る性質・シナリオは decision-queue.qnt。
// 検査（このフォルダーで実行する）:
//   quint typecheck propose-action.qnt
//   quint test decision-queue.qnt
//
// 仕様に書いたこと / 書かなかったこと:
// - Claude の API を呼ぶのは依存（AskClaude）。答えは「呼べなかった」「形の崩れた応答」「操作と中身の提案」のどれか。
//   呼び出しは数秒かかるので、実装は呼ぶ前に読み込み、答えが来てからもう一度読み込んで判断する。仕様では、答えが来た
//   ときの状態で判断する（その間に項目がキューを出ていたら NotInQueue で何も保存しない）。
// - 依頼に入れる通知の本文は、信頼できない入力として区切って渡す（文書に書いた）。本文は Quint では書かない。
// - AI の説明文（理由、Linear でやること）は表示するだけ。判断に使うのは、提案の操作の種類と中身だけ。
//   Linear でやることは Linear の項目の提案にだけ残す（ほかの項目では捨てる。合意 B6）。
// - 提案は項目ごとに1つ保存し、再起動で作り直さない。作れなかったこと（ProposalFailed）も保存し、自動ではやり直さない。
module proposeAction {

  import queue.* from "./queue"

  /// 依存の答え: Claude に聞く（AskClaude）。構造化出力を DTO にしたもの
  type ClaudeAnswer =
    // 呼べなかった（通信・API のエラー・時間切れ・API キーがない）
    | ClaudeUnavailable
    // 応答の形が崩れていた（決めた形の JSON にならない）
    | ClaudeGarbled
    // 操作の種類と中身の提案と、表示する説明（まだ型付きではない）
    | ClaudeSuggests({ kind: ActionKind, content: Content, note: ProposalNote })

  /// 失敗（ProposeActionError）。どちらも何も保存しない
  type ProposeActionError =
    // 項目がキューにない（提案を待つ間に、片付けた・スヌーズした・解消された）
    | ProposalItemNotInQueue
    // もう提案がある（作り直しは、提案を作り直す）
    | AlreadyProposed

  /// AI への依頼（ProposalRequest）。項目の種類、選んでよい操作（表のとおり）、質問の形、直しの文章。
  /// 通知の本文は信頼できない入力として区切って入れる（ここでは書かない）
  type ProposalRequest = { kind: ItemKind, offered: Set[ActionKind], questions: List[Question], correction: Correction }

  /// ステップ: 依頼を組み立てる（BuildProposalRequest）
  pure def buildRequest(target: Item, correction: Correction): ProposalRequest =
    { kind: target.kind, offered: actionsFor(target.kind), questions: target.questions, correction: correction }

  /// 表示する説明を項目に合わせる（ShapeNote）。Linear でやることは Linear の項目にだけ残す。判断はしない
  pure def shapeNote(target: Item, note: ProposalNote): ProposalNote =
    if (target.source == Linear) note else { ...note, linearTodo: NoLinearTodo }

  /// ステップ: 応答を型付きの提案にする（ParseProposal）。表にない操作、操作に合わない中身、形の崩れた応答は捨てる
  pure def parseProposal(target: Item, answer: ClaudeAnswer, model: ModelId, revision: int, correction: Correction): Result[Proposal, ProposalFailure] =
    match answer {
      | ClaudeUnavailable => Err(CallFailed)
      | ClaudeGarbled => Err(MalformedAnswer)
      | ClaudeSuggests(s) =>
        if (not(actionsFor(target.kind).contains(s.kind))) Err(ActionNotInTable)
        else if (not(contentFits(target, s.kind, s.content))) Err(ContentInvalid)
        else Ok({ kind: s.kind, content: s.content, model: model, revision: revision, correction: correction, note: shapeNote(target, s.note) })
    }

  /// ステップ1: 項目を読み込む（FindItem）
  pure def findItem(db: Db, id: ItemId): Result[Item, ProposeActionError] = {
    val index = indexOf(db.queue, id)
    if (index < 0) Err(ProposalItemNotInQueue) else Ok(db.queue[index])
  }

  /// ステップ2: まだ提案がないかを確かめる（EnsureNoProposal）。作れなかった項目は、もう一度作ってよい（手で頼んだとき）
  pure def ensureNoProposal(db: Db, id: ItemId): Result[ItemId, ProposeActionError] =
    match proposalOf(db, id) {
      | Proposed(_) => Err(AlreadyProposed)
      | NoProposal => Ok(id)
      | ProposalFailed(_) => Ok(id)
    }

  /// 提案を作る（ProposeAction）: 項目 → まだ提案がないか → 依頼を組み立てて聞く → 型付きの提案にする → 保存する。
  /// 作れなかったら、その理由を保存する（成功。項目は手で処理できる）。キュー・猶予中・監査ログは変えない
  pure def proposeAction(db: Db, id: ItemId, answer: ClaudeAnswer): Result[Saved, ProposeActionError] =
    match findItem(db, id) {
      | Err(error) => Err(error)
      | Ok(target) => match ensureNoProposal(db, id) {
        | Err(error) => Err(error)
        | Ok(_) => match parseProposal(target, answer, db.settings.model, 0, NoCorrection) {
          | Ok(proposal) => Ok({ db: { ...db, proposals: db.proposals.put(id, Proposed(proposal)) }, events: [] })
          | Err(failure) => Ok({ db: { ...db, proposals: db.proposals.put(id, ProposalFailed(failure)) }, events: [] })
        }
      }
    }
}
