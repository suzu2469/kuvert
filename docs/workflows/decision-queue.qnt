// 判断待ちキュー（DecisionQueue）の状態の遷移と、ワークフローをまたいで守る性質
//
// 各ワークフローの判断（choose-action.qnt など）を import して使い、ここでは書き直さない。ここに書くのは、
// 保存される状態、1回の実行ごとの遷移、利用者と時計が変える世界、守る性質、届いてほしい結果、シナリオ。
// 流れの説明は README.md と各ワークフローの文書。
// 検査（このフォルダーで実行する）:
//   quint typecheck decision-queue.qnt
//   quint test decision-queue.qnt
//   quint run decision-queue.qnt --max-steps=30 --max-samples=20000
//
// 仕様に書いたこと / 書かなかったこと:
// - 保存先は1つ（Db）。1回のワークフローの実行を、Db への1回の書き込みとアウトボックスへの追記で表す。
// - 利用者が下書きを直す・質問に答えを入れる・設定を変える、時計が進む、ソースの認証が切れる、はワークフローではなく
//   世界の変化（WorldChanged）として書いた。下書きの編集と回答の入力は、確定まで外に何も出ない入力の保持なので、
//   ルールがない（ルール11）。
// - 確認ダイアログを開いている間の下書きの編集も選べるようにした（画面では塞いでいるが、性質はそれに頼らない）。
// - 前提: 項目は検査の最初にすべてキューにあり、新しく届かない（取り込みは範囲の外）。取り込みが、キュー・猶予中・
//   確定済み・スヌーズ中のどこかにある項目をもう一度足さないことは、取り込みの仕様で決める（合意 7）。
// - 各サービスへの反映（ActionFinalized を受けて動く）は書かない。アウトボックスに積むところまで。
module decisionQueue {

  import queue.* from "./queue"
  import chooseAction as CA from "./choose-action"
  import snoozeItem as SI from "./snooze-item"
  import answerConfirmation as AC from "./answer-confirmation"
  import undoPendingAction as UP from "./undo-pending-action"
  import finalizePendingAction as FP from "./finalize-pending-action"
  import wakeSnoozedItems as WS from "./wake-snoozed-items"
  import reconnectSource as RS from "./reconnect-source"

  // =====================================================================
  // ワークフローの名前と失敗（検査の記録に使う）
  // =====================================================================

  type Workflow =
    | ChooseActionWf | SnoozeItemWf | AnswerConfirmationWf | UndoWf | FinalizeWf | WakeWf | ReconnectWf

  type WorkflowError =
    | ChooseActionFailed(CA::ChooseActionError)
    | SnoozeItemFailed(SI::SnoozeItemError)
    | AnswerConfirmationFailed(AC::AnswerConfirmationError)
    | UndoFailed(UP::UndoError)
    | FinalizeFailed(FP::FinalizeError)
    | ReconnectFailed(RS::ReconnectError)

  pure def mapErr(r: Result[Saved, e], f: e => WorkflowError): Result[Saved, WorkflowError] =
    match r {
      | Ok(saved) => Ok(saved)
      | Err(error) => Err(f(error))
    }

  // =====================================================================
  // 検査で使う世界（サンプルの架空の項目。design/sample-data.js から4件）
  // =====================================================================

  /// Claude Code の許可の要求。破壊的変更（DROP TABLE 1 件）を含む
  pure val PERMISSION: Item = {
    id: "cc-migrate", source: ClaudeCode, kind: Permission, destructive: true,
    draft: NoDraft, questions: [], answers: Map(),
  }
  /// Slack のスレッド。下書きがある
  pure val THREAD: Item = {
    id: "sl-release", source: Slack, kind: Thread, destructive: false,
    draft: DraftText("draft-a"), questions: [], answers: Map(),
  }
  /// Hermes の質問。選択肢の質問2つと、自由に書く質問1つ
  pure val CLARIFY: Item = {
    id: "hm-db", source: Hermes, kind: Clarify, destructive: false,
    draft: NoDraft, questions: [ChoiceQuestion, ChoiceQuestion, FreeQuestion], answers: Map(),
  }
  /// Gmail の束ねたお知らせ。まとめてアーカイブするだけ（スヌーズできない）
  pure val BUNDLE: Item = {
    id: "gm-billing", source: Gmail, kind: Bundle, destructive: false,
    draft: NoDraft, questions: [], answers: Map(),
  }

  pure val ALL_ITEMS: List[Item] = [PERMISSION, THREAD, CLARIFY, BUNDLE]
  pure val ITEM_IDS: Set[ItemId] = Set("cc-migrate", "sl-release", "hm-db", "gm-billing")

  pure def sampleItem(id: ItemId): Item =
    ALL_ITEMS.foldl(PERMISSION, (found, element) => if (element.id == id) element else found)

  pure val ALL_KINDS: Set[ActionKind] = Set(
    Approve, Merge, SendReply, React, Allow, Deny, AllowForSession, AnswerAgent,
    SetStatus, Rerun, MarkDone, Archive, ArchiveAll,
  )
  pure val ALL_SOURCES: Set[Source] = Set(GitHub, Gmail, Slack, Linear, ClaudeCode, Hermes)
  pure val SNOOZE_OPTIONS: Set[SnoozeOption] = Set(InOneHour, Tonight, TomorrowMorning, NextWeek)
  pure val DRAFT_TEXTS: Set[str] = Set("", "  ", "draft-a", "draft-b")
  pure val ANSWER_TEXTS: Set[str] = Set("choice-1", "choice-2")
  pure val CLOCK_STEPS: Set[Time] = Set(1, 5, 10, 30, 3600, 86400, 604800)

  /// 依存: スヌーズの時刻を求める（ResolveSnoozeTime）。検査では現在時刻からの秒数
  pure def resolveSnoozeTime(option: SnoozeOption, t: Time): Time =
    match option {
      | InOneHour => t + 3600
      | Tonight => t + 18000
      | TomorrowMorning => t + 64800
      | NextWeek => t + 518400
    }

  /// モックの初期設定: エージェントへの回答・片付けは確認しない、取り消しの猶予は 10 秒。Linear は再認証が必要
  pure val INITIAL_DB: Db = {
    queue: ALL_ITEMS,
    awaiting: NoDialog,
    pending: NothingPending,
    finalized: Set(),
    snoozed: [],
    log: [],
    sources: Map(GitHub -> Connected, Gmail -> Connected, Slack -> Connected, Linear -> NeedsReauth, ClaudeCode -> Connected, Hermes -> Connected),
    settings: { confirm: Map(AgentCategory -> false, HousekeepingCategory -> false), grace: 10 },
  }

  // =====================================================================
  // 状態
  // =====================================================================

  /// 保存される状態（キュー、確認待ち、猶予中、確定済み、スヌーズ中、監査ログ、接続、設定）
  var db: Db
  /// アウトボックス（各サービスに反映する・取り込みに知らせるイベント）
  var outbox: List[QueueEvent]
  /// 外の世界: 現在時刻（依存 Clock が答える）
  var now: Time

  // 検査のための記録（実装にはない）: 直前の遷移、遷移の前の状態、記録を作ったときの設定、確定・取り消しの履歴
  type LastRun = NotRunYet | Ran(Workflow) | Rejected(WorkflowError) | WorldChanged
  type Checks = {
    settingsAtChoice: EntryId -> Settings,
    everFinalized: Set[EntryId],
    everUndone: Set[EntryId],
    undoneAt: EntryId -> Time,
  }
  var lastRun: LastRun
  var dbBefore: Db
  var outboxBefore: List[QueueEvent]
  var checks: Checks

  action init = all {
    db' = INITIAL_DB,
    outbox' = [],
    now' = 0,
    lastRun' = NotRunYet,
    dbBefore' = INITIAL_DB,
    outboxBefore' = [],
    checks' = { settingsAtChoice: Map(), everFinalized: Set(), everUndone: Set(), undoneAt: Map() },
  }

  pure def idsInState(log: List[LogEntry], state: EntryState): Set[EntryId] =
    log.foldl(Set(), (ids, entry) => if (entry.state == state) ids.union(Set(entry.id)) else ids)

  pure def updateChecks(c: Checks, newDb: Db, settings: Settings, t: Time): Checks = {
    val undone = idsInState(newDb.log, EntryUndone)
    {
      settingsAtChoice: newDb.log.foldl(c.settingsAtChoice, (m, entry) =>
        if (m.keys().contains(entry.id)) m else m.put(entry.id, settings)),
      everFinalized: c.everFinalized.union(idsInState(newDb.log, EntryFinalized)),
      everUndone: c.everUndone.union(undone),
      undoneAt: undone.fold(c.undoneAt, (m, id) => if (m.keys().contains(id)) m else m.put(id, t)),
    }
  }

  /// 1回のワークフローの実行。成功なら状態とイベントをまとめて保存する。失敗なら何も保存しない
  action record(name: Workflow, result: Result[Saved, WorkflowError]): bool = {
    val newDb = match result {
      | Ok(saved) => saved.db
      | Err(_) => db
    }
    val newEvents = match result {
      | Ok(saved) => saved.events
      | Err(_) => []
    }
    all {
      db' = newDb,
      outbox' = outbox.concat(newEvents),
      now' = now,
      dbBefore' = db,
      outboxBefore' = outbox,
      lastRun' = match result {
        | Ok(_) => Ran(name)
        | Err(error) => Rejected(error)
      },
      checks' = updateChecks(checks, newDb, db.settings, now),
    }
  }

  action runChooseAction(id: ItemId, kind: ActionKind): bool =
    record(ChooseActionWf, mapErr(CA::chooseAction(db, { itemId: id, kind: kind }, now), e => ChooseActionFailed(e)))

  action runSnoozeItem(id: ItemId, option: SnoozeOption): bool =
    record(SnoozeItemWf, mapErr(SI::snoozeItem(db, { itemId: id, option: option }, now, resolveSnoozeTime), e => SnoozeItemFailed(e)))

  action runAnswerConfirmation(answer: AC::ConfirmationAnswer): bool =
    record(AnswerConfirmationWf, mapErr(AC::answerConfirmation(db, answer, now), e => AnswerConfirmationFailed(e)))

  action runUndo: bool =
    record(UndoWf, mapErr(UP::undoPendingAction(db, now), e => UndoFailed(e)))

  action runFinalize: bool =
    record(FinalizeWf, mapErr(FP::finalizePendingAction(db, now), e => FinalizeFailed(e)))

  action runWake: bool =
    record(WakeWf, Ok(WS::wakeSnoozedItems(db, now)))

  action runReconnect(source: Source, reauth: RS::ReauthResult): bool =
    record(ReconnectWf, mapErr(RS::reconnectSource(db, source, reauth), e => ReconnectFailed(e)))

  // ---------------------------------------------------------------------
  // 世界の変化（ワークフローではない）
  // ---------------------------------------------------------------------

  action changeWorld(newDb: Db, newNow: Time): bool = all {
    db' = newDb,
    outbox' = outbox,
    now' = newNow,
    dbBefore' = db,
    outboxBefore' = outbox,
    lastRun' = WorldChanged,
    checks' = checks,
  }

  pure def updateItem(queue: List[Item], id: ItemId, f: Item => Item): List[Item] =
    queue.foldl([], (acc, element) => acc.append(if (element.id == id) f(element) else element))

  /// 利用者が下書きを直す（キューにあり、下書きのある項目だけ）
  action editDraft(id: ItemId, text: str): bool = all {
    db.queue.select(element => element.id == id and element.draft != NoDraft).length() > 0,
    changeWorld({ ...db, queue: updateItem(db.queue, id, element => { ...element, draft: DraftText(text) }) }, now),
  }

  /// 利用者が質問に答えを入れる（キューにある項目の、ある質問だけ）
  action answerQuestion(id: ItemId, index: int, answer: str): bool = all {
    db.queue.select(element => element.id == id and index < element.questions.length()).length() > 0,
    changeWorld({ ...db, queue: updateItem(db.queue, id, element => { ...element, answers: element.answers.put(index, answer) }) }, now),
  }

  /// 利用者が設定を変える（送る前の確認と、取り消しの猶予）
  action changeSettings(confirmAgent: bool, confirmHousekeeping: bool, grace: Time): bool =
    changeWorld({ ...db, settings: { confirm: Map(AgentCategory -> confirmAgent, HousekeepingCategory -> confirmHousekeeping), grace: grace } }, now)

  /// 時計が進む
  action advanceClock(seconds: Time): bool = changeWorld(db, now + seconds)

  /// ソースの認証が切れる
  action sourceBreaks(source: Source): bool = changeWorld({ ...db, sources: db.sources.set(source, NeedsReauth) }, now)

  action step = any {
    { nondet id = ITEM_IDS.oneOf()
      nondet kind = ALL_KINDS.oneOf()
      runChooseAction(id, kind) },
    // 選べる操作から選ぶ（検査が確定まで届きやすいように）
    { nondet id = ITEM_IDS.oneOf()
      nondet kind = actionsFor(sampleItem(id).kind).oneOf()
      runChooseAction(id, kind) },
    { nondet id = ITEM_IDS.oneOf()
      nondet option = SNOOZE_OPTIONS.oneOf()
      runSnoozeItem(id, option) },
    { nondet answer = Set(AC::Proceed, AC::Cancel).oneOf()
      runAnswerConfirmation(answer) },
    runUndo,
    runFinalize,
    runWake,
    { nondet source = ALL_SOURCES.oneOf()
      nondet reauth = Set(RS::ReauthSucceeded, RS::ReauthRejected).oneOf()
      runReconnect(source, reauth) },
    { nondet id = ITEM_IDS.oneOf()
      nondet text = DRAFT_TEXTS.oneOf()
      editDraft(id, text) },
    { nondet id = ITEM_IDS.oneOf()
      nondet index = 0.to(2).oneOf()
      nondet answer = ANSWER_TEXTS.oneOf()
      answerQuestion(id, index, answer) },
    { nondet confirmAgent = Set(true, false).oneOf()
      nondet confirmHousekeeping = Set(true, false).oneOf()
      nondet grace = GRACE_CHOICES.oneOf()
      changeSettings(confirmAgent, confirmHousekeeping, grace) },
    { nondet seconds = CLOCK_STEPS.oneOf()
      advanceClock(seconds) },
    { nondet source = ALL_SOURCES.oneOf()
      sourceBreaks(source) },
  }

  // =====================================================================
  // 守る性質（invariant）
  // =====================================================================

  pure def allEntries(log: List[LogEntry], p: LogEntry => bool): bool =
    log.foldl(true, (ok, entry) => ok and p(entry))

  pure def kindOf(operation: Operation): Set[ActionKind] =
    match operation {
      | Act(a) => Set(a.kind)
      | SnoozeUntil(_) => Set()
    }

  pure def contentOf(operation: Operation): Content =
    match operation {
      | Act(a) => a.content
      | SnoozeUntil(_) => NoContent
    }

  /// 確認が要る操作は、確認ダイアログを通らずに猶予にも確定にも進まない（記録を作ったときの設定で判定）
  invariant confirmationRequiredGoesThroughDialog =
    allEntries(db.log, entry => match entry.confirmation {
      | ConfirmedInDialog(_) => true
      | NoDialogNeeded => match entry.operation {
        | SnoozeUntil(_) => true
        | Act(a) => and {
          checks.settingsAtChoice.keys().contains(entry.id),
          not(needsConfirm(checks.settingsAtChoice.get(entry.id), sampleItem(entry.itemId), a.kind)),
        }
      }
    })

  /// 破壊的な許可（許可・このセッションでは常に許可）は、設定に関係なく確認を通る
  invariant destructiveAllowAlwaysConfirmed =
    allEntries(db.log, entry =>
      (sampleItem(entry.itemId).destructive and kindOf(entry.operation).exists(k => k == Allow or k == AllowForSession))
        implies entry.confirmation != NoDialogNeeded)

  /// 相手に届く操作（返信・リアクション・承認・マージ）は、設定に関係なく確認を通る
  invariant reachingOthersAlwaysConfirmed =
    allEntries(db.log, entry =>
      kindOf(entry.operation).exists(k => Set(SendReply, React, Approve, Merge).contains(k))
        implies entry.confirmation != NoDialogNeeded)

  /// 猶予中の操作は高々1つ。監査ログの「猶予中」も高々1つで、猶予中の操作と同じ記録を指す
  invariant atMostOnePending = {
    val pendingIds = idsInState(db.log, EntryPending)
    match db.pending {
      | NothingPending => pendingIds.size() == 0
      | GraceRunning(p) => pendingIds == Set(p.entryId)
    }
  }

  pure def placesOf(d: Db, id: ItemId): int = {
    val inQueue = d.queue.select(element => element.id == id).length()
    val inPending = match d.pending {
      | NothingPending => 0
      | GraceRunning(p) => if (p.item.id == id) 1 else 0
    }
    val inFinalized = if (d.finalized.contains(id)) 1 else 0
    val inSnoozed = d.snoozed.select(s => s.item.id == id).length()
    inQueue + inPending + inFinalized + inSnoozed
  }

  /// 項目は、キュー・猶予中・確定済み・スヌーズ中のどれか1か所にだけある（消えない、二重にならない）
  invariant everyItemInExactlyOnePlace = ITEM_IDS.forall(id => placesOf(db, id) == 1)

  pure def stateOf(log: List[LogEntry], id: EntryId): Set[EntryState] =
    log.foldl(Set(), (states, entry) => if (entry.id == id) states.union(Set(entry.state)) else states)

  /// 取り消した操作は確定しない。確定した操作は取り消せない（一度決まった記録の状態は変わらない）
  invariant undoneNeverFinalizedAndFinalizedNeverUndone = and {
    checks.everFinalized.intersect(checks.everUndone) == Set(),
    checks.everFinalized.forall(id => stateOf(db.log, id) == Set(EntryFinalized)),
    checks.everUndone.forall(id => stateOf(db.log, id) == Set(EntryUndone)),
  }

  /// 取り消しは猶予の終わりより前だけ
  invariant undoOnlyWithinGrace =
    allEntries(db.log, entry =>
      checks.undoneAt.keys().contains(entry.id) implies checks.undoneAt.get(entry.id) < entry.endsAt)

  /// エージェントへの回答は、選択肢のある質問すべてに答えたときだけ
  invariant answersOnlyWhenAllChoicesAnswered =
    allEntries(db.log, entry => kindOf(entry.operation).contains(AnswerAgent) implies match contentOf(entry.operation) {
      | AgentAnswers(answers) => {
        val questions = sampleItem(entry.itemId).questions
        questions.indices().forall(i => questions[i] == ChoiceQuestion implies answers.keys().contains(i))
      }
      | ReplyBody(_) => false
      | NoContent => false
    })

  /// 返信の送信は、下書きが空でないときだけ
  invariant repliesAreNeverBlank =
    allEntries(db.log, entry => kindOf(entry.operation).contains(SendReply) implies match contentOf(entry.operation) {
      | ReplyBody(text) => not(isBlank(text))
      | AgentAnswers(_) => false
      | NoContent => false
    })

  /// 確認を通った操作の中身（返信の本文、回答）は、確認ダイアログで見せた中身と同じ
  invariant confirmedContentIsWhatWasShown =
    allEntries(db.log, entry => match entry.confirmation {
      | ConfirmedInDialog(shown) => contentOf(entry.operation) == shown
      | NoDialogNeeded => true
    })

  /// 監査ログは「外部に反映した」と記録しない（反映は各サービスに反映する、の仕事。今回は反映しない）
  invariant auditNeverClaimsReflected = allEntries(db.log, entry => entry.reflection == NotReflected)

  /// どのワークフローも、失敗したら何も保存せず、イベントも出さない
  invariant failureSavesNothing =
    match lastRun {
      | Rejected(_) => db == dbBefore and outbox == outboxBefore
      | Ran(_) => true
      | WorldChanged => true
      | NotRunYet => true
    }

  pure def finalizedEventsFor(events: List[QueueEvent], id: EntryId): int =
    events.select(event => match event {
      | ActionFinalized(f) => f.entryId == id
      | SourceReconnected(_) => false
    }).length()

  /// 「操作が確定した」は確定した記録ごとに1つだけ。猶予中・取り消した操作には出さない
  invariant oneEventPerFinalizedEntry =
    allEntries(db.log, entry =>
      finalizedEventsFor(outbox, entry.id) == (if (entry.state == EntryFinalized) 1 else 0))

  /// 選んだ操作は、項目の種類で決まる表にあるものだけ（通知の本文の中身では増えない）
  invariant actionsComeFromItemKind =
    allEntries(db.log, entry => match entry.operation {
      | Act(a) => actionsFor(sampleItem(entry.itemId).kind).contains(a.kind)
      | SnoozeUntil(_) => isSnoozable(sampleItem(entry.itemId).kind)
    })

  // =====================================================================
  // 届いてほしい結果（observation）。quint run が、それぞれに届いた実行の数を数える
  // =====================================================================

  pure def countFinalizedEvents(events: List[QueueEvent]): int =
    events.select(event => match event {
      | ActionFinalized(_) => true
      | SourceReconnected(_) => false
    }).length()

  /// 猶予が切れて確定に届く
  observation finalizedAfterGrace = lastRun == Ran(FinalizeWf)
  /// 次の操作を始めたことで、前の猶予中の操作が確定する
  observation finalizedEarlyByNextAction =
    lastRun != Ran(FinalizeWf) and countFinalizedEvents(outbox) > countFinalizedEvents(outboxBefore)
  /// 取り消しに届く
  observation undone = lastRun == Ran(UndoWf)
  /// 受信箱ゼロに届く
  observation inboxZero = db.queue == []
  /// 確認ダイアログで進めて猶予に入る
  observation confirmedInDialog = lastRun == Ran(AnswerConfirmationWf) and db.pending != dbBefore.pending
  /// 確認ダイアログでやめる
  observation cancelledInDialog = lastRun == Ran(AnswerConfirmationWf) and db.pending == dbBefore.pending
  /// 確認の設定を切っていても、破壊的な許可で確認ダイアログが開く
  observation destructiveAllowAskedDespiteSetting = and {
    lastRun == Ran(ChooseActionWf),
    not(db.settings.confirm.get(AgentCategory)),
    match db.awaiting {
      | Showing(preview) => preview.item.destructive
      | NoDialog => false
    },
  }
  /// スヌーズが明けて項目がキューに戻る
  observation snoozeWoke = lastRun == Ran(WakeWf) and db.queue.length() > dbBefore.queue.length()
  /// 再接続できる
  observation reconnected = lastRun == Ran(ReconnectWf)
  observation rejectedNotOffered = lastRun == Rejected(ChooseActionFailed(CA::ActionNotOffered))
  observation rejectedBlankReply = lastRun == Rejected(ChooseActionFailed(CA::BlankReply))
  observation rejectedUnanswered = lastRun == Rejected(ChooseActionFailed(CA::UnansweredQuestions))
  observation rejectedDialogOpen = lastRun == Rejected(ChooseActionFailed(CA::ConfirmationOpen))
  observation rejectedGraceExpired = lastRun == Rejected(UndoFailed(UP::GraceExpired))
  observation rejectedNothingToUndo = lastRun == Rejected(UndoFailed(UP::NothingToUndo))
  observation rejectedNotSnoozable = lastRun == Rejected(SnoozeItemFailed(SI::NotSnoozable))
  observation rejectedReauth = lastRun == Rejected(ReconnectFailed(RS::ReauthFailed))

  // =====================================================================
  // シナリオ（run）。同じ場合を単体テストにも書く
  // =====================================================================

  pure def pendingOperation(d: Db): Set[Operation] =
    match d.pending {
      | NothingPending => Set()
      | GraceRunning(p) => Set(p.operation)
    }

  /// 返信は、プレビュー → 確認 → 猶予 → 確定の順に進み、確定で「操作が確定した」を1つ出す。監査ログは反映したと書かない
  run replyGoesThroughPreviewGraceAndFinalizeTest =
    init
      .then(runChooseAction("sl-release", SendReply))
      .expect(and {
        db.awaiting == Showing({ item: THREAD, kind: SendReply, content: ReplyBody("draft-a") }),
        db.queue == ALL_ITEMS,
        db.log == [],
      })
      .then(runAnswerConfirmation(AC::Proceed))
      .expect(and {
        db.awaiting == NoDialog,
        pendingOperation(db) == Set(Act({ kind: SendReply, content: ReplyBody("draft-a") })),
        db.queue == [PERMISSION, CLARIFY, BUNDLE],
        outbox == [],
      })
      .then(advanceClock(10))
      .then(runFinalize)
      .expect(and {
        db.finalized == Set("sl-release"),
        db.pending == NothingPending,
        outbox == [ActionFinalized({ entryId: 0, itemId: "sl-release", source: Slack, operation: Act({ kind: SendReply, content: ReplyBody("draft-a") }) })],
        db.log[0].state == EntryFinalized,
        db.log[0].confirmation == ConfirmedInDialog(ReplyBody("draft-a")),
        db.log[0].reflection == NotReflected,
        db.log[0].at == 0,
      })

  /// 確認でやめたら、項目はキューに残り、何も記録しない
  run cancelKeepsItemInQueueTest =
    init
      .then(runChooseAction("sl-release", SendReply))
      .then(runAnswerConfirmation(AC::Cancel))
      .expect(and { db.awaiting == NoDialog, db.queue == ALL_ITEMS, db.log == [], db.pending == NothingPending })

  /// 下書きが空白だけなら送信できず、何も保存しない
  run blankDraftCannotBeSentTest =
    init
      .then(editDraft("sl-release", "  "))
      .then(runChooseAction("sl-release", SendReply))
      .expect(and { lastRun == Rejected(ChooseActionFailed(CA::BlankReply)), db == dbBefore })

  /// 選択肢の質問に答えていなければ回答できない。答えれば（自由に書く質問は空でもよい）回答が猶予に入る
  run answerNeedsAllChoicesTest =
    init
      .then(answerQuestion("hm-db", 0, "choice-1"))
      .then(runChooseAction("hm-db", AnswerAgent))
      .expect(lastRun == Rejected(ChooseActionFailed(CA::UnansweredQuestions)))
      .then(answerQuestion("hm-db", 1, "choice-2"))
      .then(runChooseAction("hm-db", AnswerAgent))
      .expect(and {
        lastRun == Ran(ChooseActionWf),
        pendingOperation(db) == Set(Act({ kind: AnswerAgent, content: AgentAnswers(Map(0 -> "choice-1", 1 -> "choice-2")) })),
        db.log[0].confirmation == NoDialogNeeded,
      })

  /// エージェントへの回答の確認を切っていても、破壊的な許可は確認ダイアログを開く
  run destructiveAllowAsksEvenWhenSettingIsOffTest =
    init
      .then(runChooseAction("cc-migrate", Allow))
      .expect(and {
        db.awaiting == Showing({ item: PERMISSION, kind: Allow, content: NoContent }),
        db.pending == NothingPending,
      })

  /// 拒否は破壊的でも設定に従う（初期設定では確認なしで猶予に入る）
  run denyFollowsSettingTest =
    init
      .then(runChooseAction("cc-migrate", Deny))
      .expect(and { db.awaiting == NoDialog, pendingOperation(db) == Set(Act({ kind: Deny, content: NoContent })) })

  /// 片付けの確認を入れると、完了も確認ダイアログを開く
  run housekeepingFollowsSettingTest =
    init
      .then(changeSettings(false, true, 10))
      .then(runChooseAction("sl-release", MarkDone))
      .expect(db.awaiting == Showing({ item: THREAD, kind: MarkDone, content: NoContent }))

  /// 確認ダイアログを開いている間は、別の操作を選べない
  run dialogBlocksOtherActionsTest =
    init
      .then(runChooseAction("sl-release", SendReply))
      .then(runChooseAction("gm-billing", ArchiveAll))
      .expect(and { lastRun == Rejected(ChooseActionFailed(CA::ConfirmationOpen)), db == dbBefore })

  /// 取り消すと、項目は元の位置に戻り、記録は取り消しになり、イベントは出ない
  run undoPutsItemBackAtSamePlaceTest =
    init
      .then(runChooseAction("sl-release", MarkDone))
      .expect(db.queue == [PERMISSION, CLARIFY, BUNDLE])
      .then(advanceClock(9))
      .then(runUndo)
      .expect(and {
        db.queue == ALL_ITEMS,
        db.pending == NothingPending,
        db.log[0].state == EntryUndone,
        outbox == [],
      })

  /// 猶予の終わりを過ぎたら取り消せない（確定の処理がまだ動いていなくても）。その後は確定する
  run undoAfterGraceIsRejectedTest =
    init
      .then(runChooseAction("sl-release", MarkDone))
      .then(advanceClock(10))
      .then(runUndo)
      .expect(and { lastRun == Rejected(UndoFailed(UP::GraceExpired)), db == dbBefore })
      .then(runFinalize)
      .expect(db.finalized == Set("sl-release"))
      .then(runUndo)
      .expect(lastRun == Rejected(UndoFailed(UP::NothingToUndo)))

  /// 猶予の終わりの前に確定の処理が呼ばれても、何もしない
  run finalizeBeforeGraceDoesNothingTest =
    init
      .then(runChooseAction("sl-release", MarkDone))
      .then(advanceClock(9))
      .then(runFinalize)
      .expect(and { lastRun == Rejected(FinalizeFailed(FP::GraceNotOver)), db == dbBefore })

  /// 次の操作を始めると、前の猶予中の操作はその場で確定する（猶予中は高々1つ）
  run nextActionFinalizesPreviousTest =
    init
      .then(runChooseAction("sl-release", MarkDone))
      .then(runChooseAction("gm-billing", ArchiveAll))
      .expect(and {
        db.finalized == Set("sl-release"),
        pendingOperation(db) == Set(Act({ kind: ArchiveAll, content: NoContent })),
        outbox == [ActionFinalized({ entryId: 0, itemId: "sl-release", source: Slack, operation: Act({ kind: MarkDone, content: NoContent }) })],
      })

  /// 確認ダイアログを開いた後に下書きが変わっても、確定するのは見せた本文
  run editDuringDialogDoesNotChangeConfirmedBodyTest =
    init
      .then(runChooseAction("sl-release", SendReply))
      .then(editDraft("sl-release", "draft-b"))
      .then(runAnswerConfirmation(AC::Proceed))
      .expect(pendingOperation(db) == Set(Act({ kind: SendReply, content: ReplyBody("draft-a") })))

  /// スヌーズは猶予の後にスヌーズ中になり、時刻が来たらキューに戻る
  run snoozeReturnsItemWhenTimeComesTest =
    init
      .then(runSnoozeItem("sl-release", InOneHour))
      .then(advanceClock(10))
      .then(runFinalize)
      .expect(and { db.snoozed == [{ item: THREAD, until: 3600 }], db.queue == [PERMISSION, CLARIFY, BUNDLE] })
      .then(advanceClock(3590))
      .then(runWake)
      .expect(and { db.snoozed == [], db.queue == [PERMISSION, CLARIFY, BUNDLE, THREAD] })

  /// 束ねたお知らせはスヌーズできない
  run bundleCannotBeSnoozedTest =
    init
      .then(runSnoozeItem("gm-billing", Tonight))
      .expect(and { lastRun == Rejected(SnoozeItemFailed(SI::NotSnoozable)), db == dbBefore })

  /// 項目の種類で選べない操作は選べない
  run actionNotOfferedTest =
    init
      .then(runChooseAction("sl-release", Merge))
      .expect(and { lastRun == Rejected(ChooseActionFailed(CA::ActionNotOffered)), db == dbBefore })

  /// 再認証が通れば接続済みになり、SourceReconnected を出す。通らなければ何も変えない。接続済みなら再接続しない
  run reconnectTest =
    init
      .then(runReconnect(Linear, RS::ReauthRejected))
      .expect(and { lastRun == Rejected(ReconnectFailed(RS::ReauthFailed)), db.sources.get(Linear) == NeedsReauth })
      .then(runReconnect(Linear, RS::ReauthSucceeded))
      .expect(and { db.sources.get(Linear) == Connected, outbox == [SourceReconnected(Linear)] })
      .then(runReconnect(Slack, RS::ReauthSucceeded))
      .expect(lastRun == Rejected(ReconnectFailed(RS::AlreadyConnected)))

  /// 4件を片付けると受信箱ゼロ（最後の1件は猶予中）
  run inboxZeroTest =
    init
      .then(runChooseAction("gm-billing", ArchiveAll))
      .then(runChooseAction("sl-release", MarkDone))
      .then(runChooseAction("cc-migrate", Deny))
      .then(runSnoozeItem("hm-db", TomorrowMorning))
      .expect(and {
        db.queue == [],
        db.finalized == Set("gm-billing", "sl-release", "cc-migrate"),
        countFinalizedEvents(outbox) == 3,
        pendingOperation(db) == Set(SnoozeUntil({ option: TomorrowMorning, until: 64800 })),
      })
}
