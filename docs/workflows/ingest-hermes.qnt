// 取り込む・Hermes（IngestHermesWaits）の形式仕様
//
// 流れの説明は ingest-hermes.md。状態の遷移・守る性質・シナリオは decision-queue.qnt。
// 検査（このフォルダーで実行する）:
//   quint typecheck ingest-hermes.qnt
//   quint test decision-queue.qnt
//
// 仕様に書いたこと / 書かなかったこと:
// - webhook の署名・時刻・delivery_id による重複の除去と、ゲートウェイからの取り直し（session.active_list →
//   session.resume）は腐敗防止層（infrastructure）がする。ここに届くのは、それを Hermes の知らせ（HermesSignal）に
//   直したもの: 待ちが始まった / 待ちが解消された / 取り直しで分かった、今開いている承認と質問。
//   同じ知らせが何度届いても、順番が入れ替わってもよい（webhook の再送、取り直しとの重なり）。
// - 待ちの ID（prompt_id など）から項目の ID を決めるのも腐敗防止層。同じ待ちはいつも同じ項目の ID になる。
// - Hermes の承認（Dangerous Command）は、すべて破壊的として扱う。コマンドの中身は信頼できない文なので、
//   中身を見て破壊的かを決めない（承認はいつも確認ダイアログを通る）。
// - 完了報告と停止の項目は、同じセッションで新しい待ちが届いたら解消にする（ターミナルで次の指示を出した、など）。
module ingestHermes {

  import queue.* from "./queue"

  /// Hermes の待ちの種類（HermesWaitKind）= 権限の承認・拒否 OR 質問への回答 OR 完了報告と次の指示 OR 停止・エラー
  type HermesWaitKind = ApprovalWait | ClarifyWait(List[Question]) | TurnEndedWait | StoppedWait

  /// Hermes の待ち（HermesWait）
  type HermesWait = { itemId: ItemId, session: str, wait: HermesWaitKind }

  /// Hermes の知らせ（HermesSignal）= 待ちが始まった OR 待ちが解消された OR 取り直しで分かった、今開いている承認と質問
  type HermesSignal = WaitOpened(HermesWait) | WaitSettled(ItemId) | OpenWaitsListed(Set[ItemId])

  /// 失敗（IngestHermesError）。どれも何も保存しない
  type IngestHermesError =
    // 知っている待ち（キュー・猶予中・確定済み・スヌーズ中・解消済みのどこかにある）。足さない
    | AlreadyKnown
    // 知らない待ちが解消された（kuvert が受け取る前に解消した）。何もしない
    | UnknownWait
    // もう解消にしてある
    | AlreadyResolved

  /// 待ち → 項目（ToItem）
  pure def toItem(w: HermesWait): Item = {
    val base = {
      id: w.itemId, source: Hermes, kind: Permission, destructive: false,
      draft: NoDraft, questions: [], answers: Map(), sourceRef: HermesSession(w.session), skipped: false, reaction: NoReactionPicked, messages: [],
    }
    match w.wait {
      | ApprovalWait => { ...base, kind: Permission, destructive: true }
      | ClarifyWait(questions) => { ...base, kind: Clarify, questions: questions }
      | TurnEndedWait => { ...base, kind: TurnEnded, draft: DraftText("") }
      | StoppedWait => { ...base, kind: AgentStopped, draft: DraftText("") }
    }
  }

  /// キュー・スヌーズ中・猶予中にある項目
  pure def itemsInPlay(db: Db): List[Item] = {
    val pendingItems = match db.pending {
      | NothingPending => []
      | GraceRunning(p) => [p.item]
    }
    db.queue.concat(db.snoozed.foldl([], (acc, s) => acc.append(s.item))).concat(pendingItems)
  }

  pure def opKindIn(operation: Operation, kinds: Set[ActionKind]): bool =
    match operation {
      | Act(a) => kinds.contains(a.kind)
      | SnoozeUntil(_) => false
    }

  /// 待ちを解消にする（ResolveWait）。キューかスヌーズ中にあれば外して解消済みに置き、その項目の確認ダイアログは閉じる。
  /// 猶予中・確定済みなら場所は変えない。どこにあっても「解消された待ち」に入れる（返事を送らない）
  pure def resolveWait(db: Db, id: ItemId): Db = {
    val leaves = indexOf(db.queue, id) >= 0 or db.snoozed.select(s => s.item.id == id).length() > 0
    {
      ...db,
      queue: db.queue.select(element => element.id != id),
      snoozed: db.snoozed.select(s => s.item.id != id),
      awaiting: match db.awaiting {
        | Showing(preview) => if (preview.item.id == id) NoDialog else db.awaiting
        | NoDialog => NoDialog
      },
      dismissed: if (leaves) db.dismissed.union(Set(id)) else db.dismissed,
      resolvedWaits: db.resolvedWaits.union(Set(id)),
    }
  }

  pure def resolveAll(db: Db, ids: Set[ItemId]): Db = ids.fold(db, (d, id) => resolveWait(d, id))

  /// 同じセッションの、前の完了報告・停止の項目（SupersededTurns）。まだ届けていない次の指示の記録も含める
  pure def supersededTurns(db: Db, w: HermesWait): Set[ItemId] = {
    val fromItems = itemsInPlay(db).foldl(Set(), (ids, element) =>
      if (Set(TurnEnded, AgentStopped).contains(element.kind) and element.sourceRef == HermesSession(w.session)) ids.union(Set(element.id)) else ids)
    val fromLog = db.log.foldl(Set(), (ids, entry) =>
      if (entry.sourceRef == HermesSession(w.session) and opKindIn(entry.operation, Set(SendInstruction))) ids.union(Set(entry.itemId)) else ids)
    fromItems.union(fromLog).exclude(Set(w.itemId)).exclude(db.resolvedWaits)
  }

  /// 取り直しで開いていなかった承認・質問（MissingWaits）。キュー・スヌーズ中・猶予中の項目と、まだ届けていない記録から
  pure def missingWaits(db: Db, openWaits: Set[ItemId]): Set[ItemId] = {
    val fromItems = itemsInPlay(db).foldl(Set(), (ids, element) =>
      if (element.source == Hermes and Set(Permission, Clarify).contains(element.kind)) ids.union(Set(element.id)) else ids)
    val fromLog = db.log.foldl(Set(), (ids, entry) =>
      if (entry.source == Hermes and entry.state == EntryFinalized
          and opKindIn(entry.operation, Set(Allow, Deny, AllowForSession, AnswerAgent))
          and not(Set(Reflected, NotAnswerable).contains(entry.reflection))) ids.union(Set(entry.itemId)) else ids)
    fromItems.union(fromLog).exclude(openWaits).exclude(db.resolvedWaits)
  }

  /// 取り込む・Hermes（IngestHermesWaits）
  /// 待ちが始まった: 知っている待ちなら足さない → 同じセッションの前の完了報告・停止を解消にする → 項目を足す
  /// 待ちが解消された: 知らない・もう解消済みなら何もしない → 解消にする
  /// 取り直し: 開いていなかった承認・質問を解消にする（新しい待ちは、取り直しが「待ちが始まった」として別に届ける）
  pure def ingestHermes(db: Db, signal: HermesSignal): Result[Saved, IngestHermesError] =
    match signal {
      | WaitOpened(w) =>
        if (isKnown(db, w.itemId)) Err(AlreadyKnown)
        else Ok(addIfNew({ db: resolveAll(db, supersededTurns(db, w)), events: [] }, toItem(w)))
      | WaitSettled(id) =>
        if (not(isKnown(db, id))) Err(UnknownWait)
        else if (db.resolvedWaits.contains(id)) Err(AlreadyResolved)
        else Ok({ db: resolveWait(db, id), events: [] })
      | OpenWaitsListed(openWaits) => Ok({ db: resolveAll(db, missingWaits(db, openWaits)), events: [] })
    }
}
