// 判断待ちキュー（DecisionQueue）の状態の遷移と、ワークフローをまたいで守る性質
//
// 各ワークフローの判断（choose-action.qnt など）を import して使い、ここでは書き直さない。ここに書くのは、
// 保存される状態、1回の実行ごとの遷移、利用者・時計・Linear・Hermes・Slack・Claude が変える世界、守る性質、届いてほしい結果、
// シナリオ。流れの説明は README.md と各ワークフローの文書。
// 検査（このフォルダーで実行する）:
//   quint typecheck decision-queue.qnt
//   quint test decision-queue.qnt
//   quint run decision-queue.qnt --max-steps=45 --max-samples=50000
//   （3 回目で Slack の組を足し、10 歩に 3 歩が Slack になったので、合意済みの組が前と同じだけ動くよう 45 歩にした）
//
// 仕様に書いたこと / 書かなかったこと:
// - 保存先は1つ（Db）。1回のワークフローの実行を、Db への1回の書き込みとアウトボックスへの追記で表す。
// - 利用者が下書きを直す・質問に答えを入れる・設定を変える、時計が進む、ソースの認証が切れる、Linear に通知が増える、
//   Hermes に待ちができる・ターミナルで答える、はワークフローではなく世界の変化として書いた。
// - 確認ダイアログを開いている間の下書きの編集も選べるようにした（画面では塞いでいるが、性質はそれに頼らない）。
// - 検査を始めるとき、キューにはサンプルの4件がある（取り込み済み）。Linear の通知3件と Hermes の待ち3件が、
//   検査の途中で届きうる。
// - Hermes の webhook は、何度でも、遅れて、または届かずに終わる（取り直しが拾う）。アウトボックスの ActionFinalized
//   も何度でも届く（少なくとも1回）。「送れなかった」の再試行も同じ遷移（replySend）で表す。
// - Hermes への送信はトランザクションの外。送る（replySend）と記録する（replyRecord）を別の遷移にし、その間で
//   落ちる（crashAfterSend）も書いた。Hermes が受け付けたのに応答が届かない（ResponseLost）も書いた。
// - Claude の答えは、検査では候補の集合から選ぶ（呼べない、形が崩れた、表にない操作、合わない中身、正しい提案）。
// - Slack（3 回目）: 会話は2つ（スレッド C0EXAMPLE1-t1 と DM D0EXAMPLE1）。他の人の投稿、自分が Slack で直接答える、
//   スレッドが消える、は世界の変化。定期の読み取りは、世界にあるメッセージ・答えから知らせを選ぶ（何度でも、古いものも）。
//   Slack への送信は、送る前の記録（Unconfirmed）を保存する遷移（replySend）、送って結果を記録する遷移（slackPost）、
//   確かめる遷移（replySend の SlackCheckFirst）に分けた。送信と記録の間で落ちる・送る前に落ちる・時間切れで届くか
//   分からない（slackLimbo。後で届くか、届かずに終わる）も書いた。
// - 前提（Slack）: 確かめるのは、時間切れになった送信の行方が決まった後（slackLimbo にその記録の送信がない）。実装では、
//   時間切れから十分に待ってから読む（合意 C5）。確かめは、その記録の投稿（同じ文面の自分の投稿）を見つける。
module decisionQueue {

  import queue.* from "./queue"
  import chooseAction as CA from "./choose-action"
  import snoozeItem as SI from "./snooze-item"
  import answerConfirmation as AC from "./answer-confirmation"
  import undoPendingAction as UP from "./undo-pending-action"
  import finalizePendingAction as FP from "./finalize-pending-action"
  import wakeSnoozedItems as WS from "./wake-snoozed-items"
  import reconnectSource as RS from "./reconnect-source"
  import ingestLinear as IL from "./ingest-linear"
  import ingestHermes as IH from "./ingest-hermes"
  import proposeAction as PA from "./propose-action"
  import remakeProposal as RP from "./remake-proposal"
  import acceptProposal as AP from "./accept-proposal"
  import skipItem as SK from "./skip-item"
  import applyToSource as AS from "./apply-to-source"
  import ingestSlack as IS from "./ingest-slack"

  // =====================================================================
  // ワークフローの名前と失敗（検査の記録に使う）
  // =====================================================================

  type Workflow =
    | ChooseActionWf | SnoozeItemWf | AnswerConfirmationWf | UndoWf | FinalizeWf | WakeWf | ReconnectWf
    | IngestLinearWf | IngestHermesWf | ProposeWf | RemakeWf | AcceptProposalWf | SkipWf | ApplyWf | IngestSlackWf

  type WorkflowError =
    | ChooseActionFailed(CA::ChooseActionError)
    | SnoozeItemFailed(SI::SnoozeItemError)
    | AnswerConfirmationFailed(AC::AnswerConfirmationError)
    | UndoFailed(UP::UndoError)
    | FinalizeFailed(FP::FinalizeError)
    | ReconnectFailed(RS::ReconnectError)
    | IngestLinearFailed(IL::IngestLinearError)
    | IngestHermesFailed(IH::IngestHermesError)
    | ProposeFailed(PA::ProposeActionError)
    | RemakeProposalFailed(RP::RemakeProposalError)
    | AcceptFailed(AP::AcceptProposalError)
    | SkipFailed(SK::SkipItemError)
    | ApplyFailed(AS::ApplyToSourceError)
    | IngestSlackFailed(IS::IngestSlackError)

  pure def mapErr(r: Result[Saved, e], f: e => WorkflowError): Result[Saved, WorkflowError] =
    match r {
      | Ok(saved) => Ok(saved)
      | Err(error) => Err(f(error))
    }

  // =====================================================================
  // 検査で使う世界（サンプルの架空の項目。design/sample-data.js から4件と、これから届く通知・待ち）
  // =====================================================================

  /// Claude Code の許可の要求。破壊的変更（DROP TABLE 1 件）を含む
  pure val PERMISSION: Item = {
    id: "cc-migrate", source: ClaudeCode, kind: Permission, destructive: true,
    draft: NoDraft, questions: [], answers: Map(), sourceRef: OtherRef, skipped: false, reaction: NoReactionPicked, messages: [],
  }
  /// Slack のスレッド（会話 C0EXAMPLE1-t1 の、ts 1 のメッセージ）。下書きがある
  pure val THREAD: Item = {
    id: "sl-release", source: Slack, kind: Thread, destructive: false,
    draft: DraftText("draft-a"), questions: [], answers: Map(),
    sourceRef: SlackThread({ conversation: "C0EXAMPLE1-t1", latest: 1, label: "C0EXAMPLE1-t1", permalink: "" }),
    skipped: false, reaction: NoReactionPicked, messages: [{ from: "other", at: 1, text: "" }],
  }
  /// Gmail の束ねたお知らせ。まとめてアーカイブするだけ（スヌーズできない）
  pure val BUNDLE: Item = {
    id: "gm-billing", source: Gmail, kind: Bundle, destructive: false,
    draft: NoDraft, questions: [], answers: Map(), sourceRef: OtherRef, skipped: false, reaction: NoReactionPicked, messages: [],
  }

  /// Hermes の待ち。hm-db（セッション s2 の質問。選択肢の質問2つと自由に書く質問1つ）は検査の最初からキューにある
  pure val HERMES_WAITS: List[IH::HermesWait] = [
    { itemId: "hm-db", session: "s2", wait: IH::ClarifyWait([ChoiceQuestion, ChoiceQuestion, FreeQuestion]) },
    { itemId: "hm-approve", session: "s1", wait: IH::ApprovalWait },
    { itemId: "hm-turn", session: "s1", wait: IH::TurnEndedWait },
    { itemId: "hm-stop", session: "s2", wait: IH::StoppedWait },
  ]
  pure val HERMES_WAIT_IDS: Set[ItemId] = Set("hm-db", "hm-approve", "hm-turn", "hm-stop")
  pure def hermesWait(id: ItemId): IH::HermesWait =
    HERMES_WAITS.foldl(HERMES_WAITS[0], (found, w) => if (w.itemId == id) w else found)

  /// Hermes の質問（hm-db）
  pure val CLARIFY: Item = IH::toItem(hermesWait("hm-db"))
  pure val APPROVAL: Item = IH::toItem(hermesWait("hm-approve"))
  pure val TURN: Item = IH::toItem(hermesWait("hm-turn"))
  pure val STOP: Item = IH::toItem(hermesWait("hm-stop"))

  /// Linear の通知（番号の順）。3つ目はリアクションで、取り込まない
  pure val LINEAR_NOTIFICATIONS: List[IL::LinearNotification] = [
    { seq: 1, itemId: "ln-214", notificationType: IL::AssignedToYou },
    { seq: 2, itemId: "ln-215", notificationType: IL::Mentioned },
    { seq: 3, itemId: "ln-216", notificationType: IL::Reacted },
  ]
  pure val LN_214: Item = IL::toItem(LINEAR_NOTIFICATIONS[0], Issue)
  pure val LN_215: Item = IL::toItem(LINEAR_NOTIFICATIONS[1], Issue)

  /// 番号が from から to までの Linear の通知（古い順）
  pure def pageOf(fromSeq: int, toSeq: int): List[IL::LinearNotification] =
    LINEAR_NOTIFICATIONS.select(n => n.seq >= fromSeq and n.seq <= toSeq)

  /// Slack の会話（スレッドと DM）。ts は会話をまたいで 1 から増える。他の人の投稿は ts が SLACK_MAX_TS まで
  pure val SLACK_THREAD: str = "C0EXAMPLE1-t1"
  pure val SLACK_DM: str = "D0EXAMPLE1"
  pure val SLACK_CONVERSATIONS: Set[str] = Set(SLACK_THREAD, SLACK_DM)
  pure val SLACK_MAX_TS: int = 6
  /// 腐敗防止層が作る項目の ID（会話と、項目を始めたメッセージの ts から。sl-<会話>-<ts>）
  pure val SLACK_ITEM_IDS: (str, int) -> ItemId = Map(
    (SLACK_THREAD, 1) -> "sl-release", (SLACK_THREAD, 2) -> "sl-t1-2", (SLACK_THREAD, 3) -> "sl-t1-3",
    (SLACK_THREAD, 4) -> "sl-t1-4", (SLACK_THREAD, 5) -> "sl-t1-5", (SLACK_THREAD, 6) -> "sl-t1-6",
    (SLACK_DM, 1) -> "sl-dm-1", (SLACK_DM, 2) -> "sl-dm-2", (SLACK_DM, 3) -> "sl-dm-3",
    (SLACK_DM, 4) -> "sl-dm-4", (SLACK_DM, 5) -> "sl-dm-5", (SLACK_DM, 6) -> "sl-dm-6",
  )
  /// 表示（送り手・時刻・本文、会話の名前、リンク）は検査では区別しない
  pure def slackMessage(conversation: str, ts: int): IS::SlackMessage = {
    conversation: conversation, ts: ts, itemId: SLACK_ITEM_IDS.get((conversation, ts)),
    line: { from: "other", at: ts, text: "" }, label: conversation, permalink: "",
  }
  /// Slack のトークンの持ち主（自分と、別の人）
  pure val SLACK_ME: SlackAccount = { team: "T0EXAMPLE1", user: "U0EXAMPLE1" }
  pure val SLACK_OTHER: SlackAccount = { team: "T0EXAMPLE1", user: "U0EXAMPLE2" }
  /// 検査の途中で取り込みうる Slack の項目（sl-release は THREAD として最初からキューにある）
  pure val SLACK_ITEMS: List[Item] =
    SLACK_ITEM_IDS.keys().fold([], (acc, k) => if (SLACK_ITEM_IDS.get(k) == "sl-release") acc else acc.append(IS::toItem(slackMessage(k._1, k._2))))

  pure val ALL_ITEMS: List[Item] = [PERMISSION, THREAD, CLARIFY, BUNDLE]
  pure val CATALOG: List[Item] = ALL_ITEMS.concat([LN_214, LN_215, APPROVAL, TURN, STOP]).concat(SLACK_ITEMS)
  pure val ITEM_IDS: Set[ItemId] = CATALOG.foldl(Set("ln-216"), (ids, element) => ids.union(Set(element.id)))

  pure def sampleItem(id: ItemId): Item =
    CATALOG.foldl(PERMISSION, (found, element) => if (element.id == id) element else found)

  pure val ALL_KINDS: Set[ActionKind] = Set(
    Approve, Merge, SendReply, React, Allow, Deny, AllowForSession, AnswerAgent, SendInstruction,
    Rerun, MarkDone, Archive, ArchiveAll,
  )
  pure val ALL_SOURCES: Set[Source] = Set(GitHub, Gmail, Slack, Linear, ClaudeCode, Hermes)
  pure val SNOOZE_OPTIONS: Set[SnoozeOption] = Set(InOneHour, Tonight, TomorrowMorning, NextWeek)
  pure val DRAFT_TEXTS: Set[str] = Set("", "  ", "draft-a", "draft-b")
  pure val ANSWER_TEXTS: Set[str] = Set("choice-1", "choice-2")
  pure val CLOCK_STEPS: Set[Time] = Set(1, 5, 10, 30, 3600, 86400, 604800)
  pure val CORRECTION_TEXTS: Set[str] = Set("", "  ", "shorter")
  pure val MODELS: Set[ModelId] = Set(DEFAULT_MODEL, "claude-other")

  /// Claude が提案しうる中身（検査の候補）
  pure val ANSWERS_FULL: Content = AgentAnswers(Map(0 -> "choice-1", 1 -> "choice-2"))
  pure val CONTENTS: Set[Content] = Set(
    NoContent, ReplyBody("ai-reply"), ReplyBody("  "), Instruction("go-on"), Instruction(""),
    ANSWERS_FULL, AgentAnswers(Map(0 -> "choice-1")), Reaction("eyes"), Reaction("party_parrot"),
  )
  /// 選びうるリアクション（検査の候補）。party_parrot は選べるリアクションの集合にない
  pure val REACTION_PICKS: Set[str] = Set("eyes", "+1", "party_parrot")
  /// Claude が付けうる説明（検査の候補）。理由だけ、または理由と Linear でやること
  pure val NOTE: ProposalNote = { rationale: "why", linearTodo: NoLinearTodo }
  pure val LINEAR_NOTE: ProposalNote = { rationale: "why", linearTodo: LinearSteps({ comment: "comment-draft", state: "In Review" }) }
  pure val SUGGESTIONS: Set[{ kind: ActionKind, content: Content, note: ProposalNote }] =
    ALL_KINDS.map(k => CONTENTS.map(c => Set(NOTE, LINEAR_NOTE).map(n => { kind: k, content: c, note: n })).flatten()).flatten()
  pure val CLAUDE_ANSWERS: Set[PA::ClaudeAnswer] =
    Set(PA::ClaudeUnavailable, PA::ClaudeGarbled).union(SUGGESTIONS.map(s => PA::ClaudeSuggests(s)))
  /// 項目に合う提案（検査が承認まで届きやすいように）
  pure def goodSuggestions(target: Item): Set[PA::ClaudeAnswer] =
    SUGGESTIONS.filter(s => actionsFor(target.kind).contains(s.kind) and contentFits(target, s.kind, s.content))
      .map(s => PA::ClaudeSuggests(s))

  /// 依存: スヌーズの時刻を求める（ResolveSnoozeTime）。検査では現在時刻からの秒数
  pure def resolveSnoozeTime(option: SnoozeOption, t: Time): Time =
    match option {
      | InOneHour => t + 3600
      | Tonight => t + 18000
      | TomorrowMorning => t + 64800
      | NextWeek => t + 518400
    }

  /// モックの初期設定: エージェントへの回答・片付けは確認しない、取り消しの猶予は 10 秒、モデルは既定。Linear は再認証が必要
  pure val INITIAL_DB: Db = {
    queue: ALL_ITEMS,
    awaiting: NoDialog,
    pending: NothingPending,
    finalized: Set(),
    snoozed: [],
    dismissed: Set(),
    resolvedWaits: Set(),
    proposals: Map(),
    linearCursor: 0,
    slackCovered: Map(SLACK_THREAD -> 1),
    log: [],
    sources: Map(GitHub -> Connected, Gmail -> Connected, Slack -> Connected, Linear -> NeedsReauth(TokenRejected("expired")), ClaudeCode -> Connected, Hermes -> Connected),
    slackAccount: ConnectedAs(SLACK_ME),
    settings: { confirm: Map(AgentCategory -> false, HousekeepingCategory -> false), grace: 10, model: DEFAULT_MODEL },
  }

  // ---------------------------------------------------------------------
  // 外の世界（実装の状態ではない）: Linear の通知、Hermes の待ちと、kuvert の返事で Hermes に起きたこと
  // ---------------------------------------------------------------------

  /// Hermes が kuvert の返事で動いた1回（承認・回答を受け付けた、指示を受け付けた）
  type Effect = { itemId: ItemId, entryId: EntryId, key: int }
  /// kuvert が外部へ送った1回（どのソースへ、送ったときに kuvert がその待ちを解消済みと知っていたか）
  type SendCall = { entryId: EntryId, source: Source, resolvedAtSend: bool }
  /// Slack の会話の投稿。mine は自分の投稿（kuvert から送ったものは entryId が記録 ID、手で書いたものは -1）
  type SlackPost = { conversation: str, ts: int, mine: bool, entryId: EntryId, text: str }
  /// 自分が付けたリアクション（会話、付けたメッセージの ts、絵文字）。Slack は同じものを2つ付けない（already_reacted）
  type SlackReactionMark = { conversation: str, target: int, name: str }
  /// kuvert が Slack を呼んだ1回（どの記録の、どの操作か、送ると決めたときに解消済みと知っていたか）
  type SlackCall = { entryId: EntryId, source: Source, kind: ActionKind, resolvedAtSend: bool }
  type World = {
    // Linear に出た通知の数（番号 1 から）
    linearPublished: int,
    // Hermes が出した待ちと、まだ開いている待ち
    hermesRaised: Set[ItemId],
    hermesOpen: Set[ItemId],
    effects: List[Effect],
    // prompt.submit で受け付けた input_id
    admitted: Set[int],
    sendCalls: List[SendCall],
    // Slack: 最後の ts、会話の投稿、自分のリアクション、消えた会話、時間切れで行方の決まっていない送信、kuvert の呼び出し
    slackTs: int,
    slackPosts: List[SlackPost],
    slackReactions: Set[SlackReactionMark],
    slackGone: Set[str],
    slackLimbo: List[AS::SlackRequest],
    slackCalls: List[SlackCall],
  }
  pure val INITIAL_WORLD: World = {
    linearPublished: 0, hermesRaised: Set("hm-db"), hermesOpen: Set("hm-db"), effects: [], admitted: Set(), sendCalls: [],
    slackTs: 1, slackPosts: [{ conversation: SLACK_THREAD, ts: 1, mine: false, entryId: -1, text: "" }],
    slackReactions: Set(), slackGone: Set(), slackLimbo: [], slackCalls: [],
  }

  /// Slack への送信の様子 = 届いて応答もある OR 送れなかった（429・送る前の失敗）OR 届いたが応答が届かない
  ///   OR 時間切れ（届くかは後で決まる）OR 認証が切れていた OR 送る前に落ちた OR 届いた後、記録の前に落ちた
  type SlackMode = SlackUp | SlackRefused | SlackLost | SlackTimeout | SlackAuthRevoked | SlackCrashBeforePost | SlackCrashAfterPost

  /// Slack に投稿・リアクションが届く（腐敗防止層の向こうで起きること）
  pure def slackLands(w: World, request: AS::SlackRequest): World =
    match request.reply {
      | PostReply(text) => {
          ...w,
          slackTs: w.slackTs + 1,
          slackPosts: w.slackPosts.append({ conversation: request.target.conversation, ts: w.slackTs + 1, mine: true, entryId: request.entryId, text: text }),
        }
      | AddReaction(name) => { ...w, slackReactions: w.slackReactions.union(Set({ conversation: request.target.conversation, target: request.target.latest, name: name })) }
    }

  /// Slack に、この依頼の投稿・リアクションがあるか（確かめる FindMyPost が見つけるもの）
  pure def slackHas(w: World, request: AS::SlackRequest): bool =
    match request.reply {
      | PostReply(_) => w.slackPosts.select(p => p.entryId == request.entryId).length() > 0
      | AddReaction(name) => w.slackReactions.contains({ conversation: request.target.conversation, target: request.target.latest, name: name })
    }

  /// 会話で、自分がいちばん最後に答えた ts（手で書いた投稿も kuvert の投稿も。なければ 0）
  pure def myLatestAnswer(w: World, conversation: str): int =
    w.slackPosts.foldl(0, (latest, p) => if (p.mine and p.conversation == conversation and p.ts > latest) p.ts else latest)

  /// 会話の、他の人の投稿で、まだ見えるもの（消えた会話のものは見えない）
  pure def visibleOthersPosts(w: World): Set[SlackPost] =
    w.slackPosts.foldl(Set(), (ps, p) => if (not(p.mine) and not(w.slackGone.contains(p.conversation))) ps.union(Set(p)) else ps)

  /// ゲートウェイの様子 = つながる OR つながらない OR 受け付けたが応答が届かない（時間切れ）
  type GatewayMode = GatewayUp | GatewayDown | ResponseLost

  /// Hermes が返事を受け取る（腐敗防止層の向こうで起きること。実験で確かめた振る舞い）
  pure def hermesReceive(w: World, request: AS::ReplyRequest, source: Source, resolved: bool, mode: GatewayMode): { world: World, answer: AS::HermesAnswer } = {
    val called = { ...w, sendCalls: w.sendCalls.append({ entryId: request.entryId, source: source, resolvedAtSend: resolved }) }
    val effect = { itemId: request.itemId, entryId: request.entryId, key: request.key }
    val outcome = match request.reply {
      // prompt.submit: 同じ input_id なら同じ受付を返し、2回目は届けない
      | PromptReply(_) =>
        if (called.admitted.contains(request.key)) { world: called, answer: AS::HermesAccepted }
        else {
          world: { ...called, admitted: called.admitted.union(Set(request.key)), effects: called.effects.append(effect), hermesOpen: called.hermesOpen.exclude(Set(request.itemId)) },
          answer: AS::HermesAccepted,
        }
      // approval.respond・clarify.lock: 開いている待ちにだけ1回。あとは already_resolved・stale_generation・expired
      | _ =>
        if (called.hermesOpen.contains(request.itemId)) {
          world: { ...called, effects: called.effects.append(effect), hermesOpen: called.hermesOpen.exclude(Set(request.itemId)) },
          answer: AS::HermesAccepted,
        }
        else { world: called, answer: AS::HermesAlreadyResolved }
    }
    match mode {
      | GatewayDown => { world: called, answer: AS::HermesUnreachable }
      | ResponseLost => { world: outcome.world, answer: AS::HermesUnreachable }
      | GatewayUp => outcome
    }
  }

  // =====================================================================
  // 状態
  // =====================================================================

  /// 保存される状態（キュー、確認待ち、猶予中、確定済み、スヌーズ中、解消済み、提案、カーソル、監査ログ、接続、設定）
  var db: Db
  /// アウトボックス（各サービスに反映する・取り込み・提案を作るに知らせるイベント）
  var outbox: List[QueueEvent]
  /// 外の世界: 現在時刻（依存 Clock が答える）
  var now: Time
  /// 外の世界: Linear と Hermes
  var world: World
  /// Hermes に送って、まだ記録していない返事（処理の途中。DB にはない。空か1つ）
  var inFlight: List[{ request: AS::ReplyRequest, answer: AS::HermesAnswer }]
  /// Slack に送ると決めて、送る前の記録を保存した依頼（処理の途中。DB にはない。空か1つ）。resolvedAtDecision は検査の記録
  var slackInFlight: List[{ request: AS::SlackRequest, resolvedAtDecision: bool }]

  // 検査のための記録（実装にはない）: 直前の遷移、遷移の前の状態、記録を作ったときの設定、確定・取り消しの履歴、
  // 知っている項目、送れなかったことのある記録、送信と記録の間で落ちた記録、直前の遷移の補足
  type LastRun = NotRunYet | Ran(Workflow) | Rejected(WorkflowError) | WorldChanged | ExternalCall | Crashed
  type Note =
    | NoNote | LinearPageOverlapped | TurnSuperseded
    | NothingSentNote | AlreadyHandledNote | NotSentResolvedNote | ReplyRecorded(AS::HermesAnswer)
    | SlackUpdatedNote | SlackWriteAheadNote | SlackCheckedNote(AS::SlackCheck) | SlackRecorded(AS::SlackAnswer)
  type Checks = {
    settingsAtChoice: EntryId -> Settings,
    everFinalized: Set[EntryId],
    everUndone: Set[EntryId],
    undoneAt: EntryId -> Time,
    known: Set[ItemId],
    everSendFailed: Set[EntryId],
    crashedEntries: Set[EntryId],
    // Slack: 会話ごとに、どれかの項目が見た最新のメッセージの ts。提案を作ったときに項目が見ていた ts。
    // 解消にしたときに項目が見ていたもの。「届いたか分からない」になったことのある記録
    slackSeen: str -> int,
    proposedOn: ItemId -> int,
    slackResolvedSeen: ItemId -> SlackThreadRef,
    everUnconfirmed: Set[EntryId],
  }
  var lastRun: LastRun
  var note: Note
  var dbBefore: Db
  var outboxBefore: List[QueueEvent]
  var checks: Checks

  pure def idsOf(items: List[Item]): Set[ItemId] = items.foldl(Set(), (ids, element) => ids.union(Set(element.id)))

  action init = all {
    db' = INITIAL_DB,
    outbox' = [],
    now' = 0,
    world' = INITIAL_WORLD,
    inFlight' = [],
    slackInFlight' = [],
    lastRun' = NotRunYet,
    note' = NoNote,
    dbBefore' = INITIAL_DB,
    outboxBefore' = [],
    checks' = {
      settingsAtChoice: Map(), everFinalized: Set(), everUndone: Set(), undoneAt: Map(),
      known: idsOf(ALL_ITEMS), everSendFailed: Set(), crashedEntries: Set(),
      slackSeen: Map(SLACK_THREAD -> 1), proposedOn: Map(), slackResolvedSeen: Map(), everUnconfirmed: Set(),
    },
  }

  pure def idsInState(log: List[LogEntry], state: EntryState): Set[EntryId] =
    log.foldl(Set(), (ids, entry) => if (entry.state == state) ids.union(Set(entry.id)) else ids)

  pure def idsInPlaces(d: Db): Set[ItemId] = {
    val pendingIds = match d.pending {
      | NothingPending => Set()
      | GraceRunning(p) => Set(p.item.id)
    }
    idsOf(d.queue).union(pendingIds).union(d.finalized).union(d.snoozed.foldl(Set(), (ids, s) => ids.union(Set(s.item.id)))).union(d.dismissed)
  }

  pure def updateChecks(c: Checks, newDb: Db, settings: Settings, t: Time): Checks = {
    val undone = idsInState(newDb.log, EntryUndone)
    {
      ...c,
      settingsAtChoice: newDb.log.foldl(c.settingsAtChoice, (m, entry) =>
        if (m.keys().contains(entry.id)) m else m.put(entry.id, settings)),
      everFinalized: c.everFinalized.union(idsInState(newDb.log, EntryFinalized)),
      everUndone: c.everUndone.union(undone),
      undoneAt: undone.fold(c.undoneAt, (m, id) => if (m.keys().contains(id)) m else m.put(id, t)),
      known: c.known.union(idsInPlaces(newDb)),
      everSendFailed: c.everSendFailed.union(newDb.log.foldl(Set(), (ids, entry) => if (entry.reflection == SendFailed) ids.union(Set(entry.id)) else ids)),
    }
  }

  /// Slack の項目が見ている会話の参照（Slack の項目でなければ空）
  pure def slackRefs(target: Item): Set[SlackThreadRef] =
    match target.sourceRef {
      | SlackThread(r) => Set(r)
      | HermesSession(_) => Set()
      | OtherRef => Set()
    }

  /// 項目が見ていた Slack の会話の参照（キュー・スヌーズ中・猶予中の項目、なければ監査ログの記録から）
  pure def slackRefOf(d: Db, id: ItemId): Set[SlackThreadRef] = {
    val fromItems = IH::itemsInPlay(d).foldl(Set(), (refs, element) => if (element.id == id) refs.union(slackRefs(element)) else refs)
    val fromLog = d.log.foldl(Set(), (refs, entry) => if (entry.itemId == id) match entry.sourceRef {
      | SlackThread(r) => refs.union(Set(r))
      | HermesSession(_) => refs
      | OtherRef => refs
    } else refs)
    if (fromItems != Set()) fromItems else fromLog
  }

  pure def updateSlackChecks(c: Checks, oldDb: Db, newDb: Db): Checks = {
    val seen = IH::itemsInPlay(newDb).foldl(c.slackSeen, (m, element) => slackRefs(element).fold(m, (m2, r) =>
      if (m2.keys().contains(r.conversation) and m2.get(r.conversation) >= r.latest) m2 else m2.put(r.conversation, r.latest)))
    val proposed = newDb.proposals.keys().fold(c.proposedOn, (m, id) => match newDb.proposals.get(id) {
      | Proposed(p) => if (proposalOf(oldDb, id) == Proposed(p)) m
          else newDb.queue.select(element => element.id == id).foldl(m, (m2, element) => slackRefs(element).fold(m2, (m3, r) => m3.put(id, r.latest)))
      | _ => m
    })
    val resolvedNow = newDb.resolvedWaits.exclude(oldDb.resolvedWaits)
    {
      ...c,
      slackSeen: seen,
      proposedOn: proposed,
      slackResolvedSeen: resolvedNow.fold(c.slackResolvedSeen, (m, id) => slackRefOf(oldDb, id).fold(m, (m2, r) => m2.put(id, r))),
      everUnconfirmed: c.everUnconfirmed.union(newDb.log.foldl(Set(), (ids, entry) => if (entry.reflection == Unconfirmed) ids.union(Set(entry.id)) else ids)),
    }
  }

  /// 1回のワークフローの実行。成功なら状態とイベントをまとめて保存する。失敗なら何も保存しない
  action commitAll(name: Workflow, result: Result[Saved, WorkflowError], n: Note,
                   nextInFlight: List[{ request: AS::ReplyRequest, answer: AS::HermesAnswer }],
                   nextSlackInFlight: List[{ request: AS::SlackRequest, resolvedAtDecision: bool }]): bool = {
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
      world' = world,
      inFlight' = nextInFlight,
      slackInFlight' = nextSlackInFlight,
      dbBefore' = db,
      outboxBefore' = outbox,
      lastRun' = match result {
        | Ok(_) => Ran(name)
        | Err(error) => Rejected(error)
      },
      note' = n,
      checks' = updateSlackChecks(updateChecks(checks, newDb, db.settings, now), db, newDb),
    }
  }

  action commit(name: Workflow, result: Result[Saved, WorkflowError], n: Note, nextInFlight: List[{ request: AS::ReplyRequest, answer: AS::HermesAnswer }]): bool =
    commitAll(name, result, n, nextInFlight, slackInFlight)

  action record(name: Workflow, result: Result[Saved, WorkflowError]): bool = commit(name, result, NoNote, inFlight)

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

  /// 取り込む・Linear。読めた通知に、もう知っている項目が混じっていたら補足に残す
  action runIngestLinear(page: IL::LinearPage): bool = {
    val overlapped = match page {
      | Fetched(notifications) => notifications.select(n => IL::classify(n.notificationType) != Set() and isKnown(db, n.itemId)).length() > 0
      | _ => false
    }
    commit(IngestLinearWf, mapErr(IL::ingestLinear(db, page), e => IngestLinearFailed(e)), if (overlapped) LinearPageOverlapped else NoNote, inFlight)
  }

  /// 取り込む・Hermes。前の完了報告・停止を解消にしたら補足に残す
  action runIngestHermes(signal: IH::HermesSignal): bool = {
    val superseded = match signal {
      | WaitOpened(w) => not(isKnown(db, w.itemId)) and IH::supersededTurns(db, w).size() > 0
      | _ => false
    }
    commit(IngestHermesWf, mapErr(IH::ingestHermes(db, signal), e => IngestHermesFailed(e)), if (superseded) TurnSuperseded else NoNote, inFlight)
  }

  action runPropose(id: ItemId, answer: PA::ClaudeAnswer): bool =
    record(ProposeWf, mapErr(PA::proposeAction(db, id, answer), e => ProposeFailed(e)))

  action runRemake(id: ItemId, correction: str, answer: PA::ClaudeAnswer): bool =
    record(RemakeWf, mapErr(RP::remakeProposal(db, { itemId: id, correction: correction }, answer), e => RemakeProposalFailed(e)))

  action runAccept(id: ItemId): bool =
    record(AcceptProposalWf, mapErr(AP::acceptProposal(db, id, now), e => AcceptFailed(e)))

  action runSkip(id: ItemId): bool =
    record(SkipWf, mapErr(SK::skipItem(db, id), e => SkipFailed(e)))

  /// 取り込む・Slack。キュー・スヌーズ中の項目を新しいメッセージで更新したら補足に残す
  action runIngestSlack(signal: IS::SlackSignal): bool = {
    val updated = match signal {
      | MessageSeen(m) => and {
          db.sources.get(Slack) == Connected,
          m.ts > IS::coveredUpTo(db, m.conversation),
          IS::waitingItemsFor(db, m.conversation).length() > 0,
        }
      | _ => false
    }
    commit(IngestSlackWf, mapErr(IS::ingestSlack(db, signal), e => IngestSlackFailed(e)), if (updated) SlackUpdatedNote else NoNote, inFlight)
  }

  pure def sourceOfEntry(log: List[LogEntry], id: EntryId): Source =
    log.foldl(GitHub, (found, entry) => if (entry.id == id) entry.source else found)

  /// Hermes に送る（外の世界への働きかけ。DB には書かない）。答えは記録するまで処理の途中に持つ
  action sendToHermes(request: AS::ReplyRequest, mode: GatewayMode): bool = {
    val received = hermesReceive(world, request, sourceOfEntry(db.log, request.entryId), db.resolvedWaits.contains(request.itemId), mode)
    all {
      db' = db,
      outbox' = outbox,
      now' = now,
      world' = received.world,
      inFlight' = [{ request: request, answer: received.answer }],
      slackInFlight' = slackInFlight,
      dbBefore' = db,
      outboxBefore' = outbox,
      lastRun' = ExternalCall,
      note' = NoNote,
      checks' = checks,
    }
  }

  /// 各サービスに反映する（ActionFinalized が届いた、または「送れなかった」の再試行）: 送る前の判断。
  /// 送るものがない・もう済んでいる・解消済みなら、ここで終わる（解消済みは「答えられなかった」を保存する）
  action replySend(entryId: EntryId, mode: GatewayMode): bool = all {
    inFlight == [],
    slackInFlight == [],
    match AS::decideReply(db, entryId) {
      | Err(error) => commit(ApplyWf, Err(ApplyFailed(error)), NoNote, inFlight)
      | Ok(decision) => match decision {
        | NothingToSend => commit(ApplyWf, Ok({ db: db, events: [] }), NothingSentNote, inFlight)
        | AlreadyHandled => commit(ApplyWf, Ok({ db: db, events: [] }), AlreadyHandledNote, inFlight)
        | SkipResolved(saved) => commit(ApplyWf, Ok(saved), NotSentResolvedNote, inFlight)
        | MustSend(request) => sendToHermes(request, mode)
        | SlackCheckFirst(request) => slackCheck(request)
        | SlackSendNow(r) =>
          commitAll(ApplyWf, Ok(r.saved), SlackWriteAheadNote, inFlight,
            [{ request: r.request, resolvedAtDecision: db.resolvedWaits.contains(r.request.itemId) }])
      }
    },
  }

  /// Slack を読んで確かめる（FindMyPost は読むだけ）。結果を記録する（1つのトランザクション）。
  /// 前提: その記録の、時間切れになった送信の行方が決まっている
  action slackCheck(request: AS::SlackRequest): bool = {
    val found = if (slackHas(world, request)) AS::FoundMine else AS::NotFoundMine
    all {
      world.slackLimbo.select(r => r.entryId == request.entryId).length() == 0,
      commit(ApplyWf, Ok(AS::recordSlackCheck(db, request, found)), SlackCheckedNote(found), inFlight),
    }
  }

  pure def kindOfEntry(log: List[LogEntry], id: EntryId): ActionKind =
    log.foldl(MarkDone, (found, entry) => if (entry.id == id) match entry.operation {
      | Act(a) => a.kind
      | SnoozeUntil(_) => found
    } else found)

  /// Slack に送り（chat.postMessage・reactions.add。トランザクションの外）、結果を記録する（1つのトランザクション）。
  /// 落ちる様子では、送った結果は記録されない（送る前の記録「届いたか分からない」が残る）
  action slackPost(mode: SlackMode): bool = all {
    slackInFlight.length() == 1,
    inFlight == [],
    {
      val request = slackInFlight[0].request
      val gone = world.slackGone.contains(request.target.conversation)
      val call = { entryId: request.entryId, source: sourceOfEntry(db.log, request.entryId), kind: kindOfEntry(db.log, request.entryId), resolvedAtSend: slackInFlight[0].resolvedAtDecision }
      val called = { ...world, slackCalls: world.slackCalls.append(call) }
      // 送った後の世界と、Slack の答え（落ちたときは記録しない）
      val outcome: { world: World, answer: AS::SlackAnswer, recorded: bool } = match mode {
        | SlackUp => if (gone) { world: called, answer: AS::SlackTargetGone, recorded: true } else { world: slackLands(called, request), answer: AS::SlackPosted, recorded: true }
        | SlackRefused => { world: called, answer: AS::SlackNotPosted, recorded: true }
        | SlackLost => if (gone) { world: called, answer: AS::SlackTargetGone, recorded: true } else { world: slackLands(called, request), answer: AS::SlackOutcomeUnknown, recorded: true }
        | SlackTimeout => { world: { ...called, slackLimbo: called.slackLimbo.append(request) }, answer: AS::SlackOutcomeUnknown, recorded: true }
        | SlackAuthRevoked => { world: called, answer: AS::SlackAuthRejected(TokenRejected("token_revoked")), recorded: true }
        | SlackCrashBeforePost => { world: world, answer: AS::SlackOutcomeUnknown, recorded: false }
        | SlackCrashAfterPost => { world: if (gone) called else slackLands(called, request), answer: AS::SlackOutcomeUnknown, recorded: false }
      }
      val saved = AS::recordSlackReply(db, request, outcome.answer)
      val newDb = if (outcome.recorded) saved.db else db
      all {
        db' = newDb,
        outbox' = outbox,
        now' = now,
        world' = outcome.world,
        inFlight' = inFlight,
        slackInFlight' = [],
        dbBefore' = db,
        outboxBefore' = outbox,
        lastRun' = if (outcome.recorded) Ran(ApplyWf) else Crashed,
        note' = if (outcome.recorded) SlackRecorded(outcome.answer) else NoNote,
        checks' = if (outcome.recorded) updateSlackChecks(updateChecks(checks, newDb, db.settings, now), db, newDb)
                  else { ...checks, crashedEntries: checks.crashedEntries.union(Set(request.entryId)) },
      }
    },
  }

  /// 送った結果を記録する（1つのトランザクション）
  action replyRecord: bool = all {
    inFlight.length() == 1,
    commit(ApplyWf, Ok(AS::recordReply(db, inFlight[0].request, inFlight[0].answer)), ReplyRecorded(inFlight[0].answer), []),
  }

  /// 送信と記録の間で落ちる。送った結果は記録されない（「まだ」または「送れなかった」のまま。後で送り直す）
  action crashAfterSend: bool = all {
    inFlight.length() == 1,
    db' = db,
    outbox' = outbox,
    now' = now,
    world' = world,
    inFlight' = [],
    slackInFlight' = slackInFlight,
    dbBefore' = db,
    outboxBefore' = outbox,
    lastRun' = Crashed,
    note' = NoNote,
    checks' = { ...checks, crashedEntries: checks.crashedEntries.union(Set(inFlight[0].request.entryId)) },
  }

  // ---------------------------------------------------------------------
  // 世界の変化（ワークフローではない）
  // ---------------------------------------------------------------------

  action changeWorld(newDb: Db, newNow: Time, newWorld: World): bool = all {
    db' = newDb,
    outbox' = outbox,
    now' = newNow,
    world' = newWorld,
    inFlight' = inFlight,
    slackInFlight' = slackInFlight,
    dbBefore' = db,
    outboxBefore' = outbox,
    lastRun' = WorldChanged,
    note' = NoNote,
    checks' = checks,
  }

  pure def updateItem(queue: List[Item], id: ItemId, f: Item => Item): List[Item] =
    queue.foldl([], (acc, element) => acc.append(if (element.id == id) f(element) else element))

  /// 利用者が下書きを直す（キューにあり、下書きのある項目だけ）
  action editDraft(id: ItemId, text: str): bool = all {
    db.queue.select(element => element.id == id and element.draft != NoDraft).length() > 0,
    changeWorld({ ...db, queue: updateItem(db.queue, id, element => { ...element, draft: DraftText(text) }) }, now, world),
  }

  /// 利用者が質問に答えを入れる（キューにある項目の、ある質問だけ）
  action answerQuestion(id: ItemId, index: int, answer: str): bool = all {
    db.queue.select(element => element.id == id and index < element.questions.length()).length() > 0,
    changeWorld({ ...db, queue: updateItem(db.queue, id, element => { ...element, answers: element.answers.put(index, answer) }) }, now, world),
  }

  /// 利用者が設定を変える（送る前の確認と、取り消しの猶予）
  action changeSettings(confirmAgent: bool, confirmHousekeeping: bool, grace: Time): bool =
    changeWorld({ ...db, settings: { ...db.settings, confirm: Map(AgentCategory -> confirmAgent, HousekeepingCategory -> confirmHousekeeping), grace: grace } }, now, world)

  /// 利用者が提案を作るモデルを変える（ワークフローではない。作ってある提案は作り直さない）
  action changeModel(model: ModelId): bool = changeWorld({ ...db, settings: { ...db.settings, model: model } }, now, world)

  /// 時計が進む
  action advanceClock(seconds: Time): bool = changeWorld(db, now + seconds, world)

  /// ソースの認証が切れる
  action sourceBreaks(source: Source): bool = changeWorld({ ...db, sources: db.sources.set(source, NeedsReauth(TokenRejected("expired"))) }, now, world)

  /// Linear に次の通知が出る
  action linearPublishes: bool = all {
    world.linearPublished < LINEAR_NOTIFICATIONS.length(),
    changeWorld(db, now, { ...world, linearPublished: world.linearPublished + 1 }),
  }

  /// Hermes に待ちができる
  action hermesRaises(id: ItemId): bool = all {
    HERMES_WAIT_IDS.contains(id),
    not(world.hermesRaised.contains(id)),
    changeWorld(db, now, { ...world, hermesRaised: world.hermesRaised.union(Set(id)), hermesOpen: world.hermesOpen.union(Set(id)) }),
  }

  /// ターミナルで答える（承認・質問に答えた、次の指示を出した）。Hermes の待ちは閉じる
  action terminalAnswers(id: ItemId): bool = all {
    world.hermesOpen.contains(id),
    changeWorld(db, now, { ...world, hermesOpen: world.hermesOpen.exclude(Set(id)) }),
  }

  /// 利用者がリアクションを選ぶ（キューにあり、リアクションを選べる項目だけ）
  action pickReaction(id: ItemId, name: str): bool = all {
    db.queue.select(element => element.id == id and actionsFor(element.kind).contains(React)).length() > 0,
    changeWorld({ ...db, queue: updateItem(db.queue, id, element => { ...element, reaction: ReactionPicked(name) }) }, now, world),
  }

  /// Slack で他の人が投稿する（スレッドか DM。ts は次の番号）
  action slackOthersPost(conversation: str): bool = all {
    world.slackTs < SLACK_MAX_TS,
    not(world.slackGone.contains(conversation)),
    changeWorld(db, now, {
      ...world,
      slackTs: world.slackTs + 1,
      slackPosts: world.slackPosts.append({ conversation: conversation, ts: world.slackTs + 1, mine: false, entryId: -1, text: "" }),
    }),
  }

  /// 自分が Slack で直接答える（kuvert を通さない返信。リアクションも同じ扱い）
  action slackIAnswer(conversation: str): bool = all {
    world.slackTs < SLACK_MAX_TS + 3,
    not(world.slackGone.contains(conversation)),
    world.slackPosts.select(p => not(p.mine) and p.conversation == conversation).length() > 0,
    changeWorld(db, now, {
      ...world,
      slackTs: world.slackTs + 1,
      slackPosts: world.slackPosts.append({ conversation: conversation, ts: world.slackTs + 1, mine: true, entryId: -1, text: "by-hand" }),
    }),
  }

  /// 会話のメッセージ・スレッドが消える（削除、アーカイブ）
  action slackDeleted(conversation: str): bool = all {
    not(world.slackGone.contains(conversation)),
    changeWorld(db, now, { ...world, slackGone: world.slackGone.union(Set(conversation)) }),
  }

  /// 時間切れになった送信の行方が決まる（届く、または届かずに終わる）
  action slackTimeoutSettles(lands: bool): bool = all {
    world.slackLimbo.length() > 0,
    {
      val request = world.slackLimbo[0]
      val rest = { ...world, slackLimbo: world.slackLimbo.slice(1, world.slackLimbo.length()) }
      changeWorld(db, now, if (lands and not(world.slackGone.contains(request.target.conversation))) slackLands(rest, request) else rest)
    },
  }

  /// 定期の読み取りが届けうる「自分が答えた」（自分の投稿の ts のどれか。古いものも。消えた会話は十分大きい ts）
  pure def answerMarks(w: World, conversation: str): Set[int] = {
    val mine = w.slackPosts.foldl(Set(), (ts, p) => if (p.mine and p.conversation == conversation) ts.union(Set(p.ts)) else ts)
    if (w.slackGone.contains(conversation)) mine.union(Set(100)) else mine
  }

  pure def finalizedEntryIds(events: List[QueueEvent]): Set[EntryId] =
    events.foldl(Set(), (ids, event) => match event {
      | ActionFinalized(f) => ids.union(Set(f.entryId))
      | _ => ids
    })

  /// 取り直しで分かる、今開いている承認と質問
  def openApprovalsAndQuestions: Set[ItemId] =
    world.hermesOpen.filter(id => Set(Permission, Clarify).contains(sampleItem(id).kind))

  // 1歩の選び方: まず5つの組から1つ（組の中が全部選べなければ別の組）、次に組の中から1つを選ぶ。
  // 組に分けたのは、検査が深い流れ（取り込み → 提案 → 承認 → 確定 → 返事）まで届くようにするため。どの遷移も、
  // その状態で本当に起きうるものだけ（新しい振る舞いは足していない）

  /// キューのコマンドと、利用者・時計の世界の変化（合意済みの範囲）
  action queueStep = any {
    { nondet id = ITEM_IDS.oneOf()
      nondet kind = ALL_KINDS.oneOf()
      runChooseAction(id, kind) },
    // キューにある項目の、選べる操作から選ぶ（検査が確定まで届きやすいように）
    { nondet id = idsOf(db.queue).oneOf()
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
      nondet reauth = Set(RS::ReauthSucceeded, RS::ReauthRejected, RS::SlackTokenOf(SLACK_ME), RS::SlackTokenOf(SLACK_OTHER)).oneOf()
      runReconnect(source, reauth) },
    { nondet id = idsOf(db.queue.select(element => element.draft != NoDraft)).oneOf()
      nondet text = DRAFT_TEXTS.oneOf()
      editDraft(id, text) },
    { nondet id = idsOf(db.queue.select(element => element.questions != [])).oneOf()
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

  /// 取り込み（Linear と Hermes）と、その外の世界の変化
  action intakeStep = any {
    // 取り込む・Linear: カーソルの次（または1つ前から。ページの重なり）から、出ている通知のどこかまで
    { nondet fromSeq = Set(db.linearCursor, db.linearCursor + 1).oneOf()
      nondet toSeq = db.linearCursor.to(if (world.linearPublished > db.linearCursor) world.linearPublished else db.linearCursor).oneOf()
      nondet page = Set(IL::Fetched(pageOf(fromSeq, toSeq)), IL::Unauthorized, IL::Unreachable).oneOf()
      runIngestLinear(page) },
    linearPublishes,
    all { db.sources.get(Linear) != Connected, runReconnect(Linear, RS::ReauthSucceeded) },
    // 取り込む・Hermes: 待ちが始まった（何度でも）、解消された（何度でも）、取り直し
    { nondet id = world.hermesRaised.oneOf()
      runIngestHermes(IH::WaitOpened(hermesWait(id))) },
    { nondet id = world.hermesRaised.exclude(world.hermesOpen).oneOf()
      runIngestHermes(IH::WaitSettled(id)) },
    runIngestHermes(IH::OpenWaitsListed(openApprovalsAndQuestions)),
    { nondet id = HERMES_WAIT_IDS.oneOf()
      hermesRaises(id) },
    { nondet id = world.hermesOpen.oneOf()
      terminalAnswers(id) },
  }

  /// 提案（作る・作り直す・承認する）と後回し、モデルの設定
  action proposalStep = any {
    // 提案を作る: どんな答えでも / 項目に合う答え
    { nondet id = ITEM_IDS.oneOf()
      nondet answer = CLAUDE_ANSWERS.oneOf()
      runPropose(id, answer) },
    { nondet id = idsOf(db.queue).oneOf()
      nondet answer = goodSuggestions(sampleItem(id)).oneOf()
      runPropose(id, answer) },
    // 提案を作り直す
    { nondet id = idsOf(db.queue).oneOf()
      nondet correction = CORRECTION_TEXTS.oneOf()
      nondet answer = CLAUDE_ANSWERS.union(goodSuggestions(sampleItem(id))).oneOf()
      runRemake(id, correction, answer) },
    { nondet id = ITEM_IDS.oneOf()
      runAccept(id) },
    { nondet id = idsOf(db.queue).oneOf()
      runAccept(id) },
    { nondet id = ITEM_IDS.oneOf()
      runSkip(id) },
    { nondet model = MODELS.oneOf()
      changeModel(model) },
  }

  /// Hermes の待ちを片付ける流れ（上の組と同じ遷移を、Hermes の項目に絞ったもの）
  action hermesPathStep = any {
    { nondet id = HERMES_WAIT_IDS.oneOf()
      hermesRaises(id) },
    { nondet id = world.hermesRaised.filter(id => not(isKnown(db, id))).oneOf()
      runIngestHermes(IH::WaitOpened(hermesWait(id))) },
    { nondet id = idsOf(db.queue).filter(id => proposalOf(db, id) == NoProposal).oneOf()
      nondet answer = goodSuggestions(sampleItem(id)).oneOf()
      runPropose(id, answer) },
    { nondet id = idsOf(db.queue).filter(id => match proposalOf(db, id) { | Proposed(_) => true | _ => false }).oneOf()
      runAccept(id) },
    { nondet id = idsOf(db.queue).filter(id => sampleItem(id).source == Hermes).oneOf()
      nondet kind = actionsFor(sampleItem(id).kind).oneOf()
      runChooseAction(id, kind) },
    { nondet id = idsOf(db.queue).filter(id => Set(TurnEnded, AgentStopped).contains(sampleItem(id).kind)).oneOf()
      nondet text = Set("  ", "draft-b").oneOf()
      editDraft(id, text) },
    advanceToGraceEnd,
    runFinalize,
  }

  /// 各サービスに反映する（ActionFinalized が何度でも届く。再試行も同じ）と、送信と記録の間で落ちる
  action replyStep = any {
    { nondet entryId = finalizedEntryIds(outbox).oneOf()
      nondet mode = Set(GatewayUp, GatewayDown, ResponseLost).oneOf()
      replySend(entryId, mode) },
    { nondet entryId = unsettledHermesEntries.oneOf()
      nondet mode = Set(GatewayUp, GatewayDown, ResponseLost).oneOf()
      replySend(entryId, mode) },
    replyRecord,
    crashAfterSend,
  }

  /// Slack の取り込み（知らせは世界にあるメッセージ・答えから。何度でも、古いものも）と、その外の世界の変化
  action slackIntakeStep = any {
    { nondet p = visibleOthersPosts(world).oneOf()
      runIngestSlack(IS::MessageSeen(slackMessage(p.conversation, p.ts))) },
    { nondet conversation = SLACK_CONVERSATIONS.oneOf()
      nondet upTo = answerMarks(world, conversation).oneOf()
      runIngestSlack(IS::WaitAnswered({ conversation: conversation, upTo: upTo })) },
    { nondet signal = Set(
        IS::PollAuthFailed(TokenRejected("token_revoked")), IS::PollAuthFailed(ScopeMissing("chat:write")),
        IS::PollRateLimited, IS::PollUnreachable,
      ).oneOf()
      runIngestSlack(signal) },
    // 再接続: 自分のトークン、または別の人のトークンを貼る
    { nondet owner = Set(SLACK_ME, SLACK_OTHER).oneOf()
      all { db.sources.get(Slack) != Connected, runReconnect(Slack, RS::SlackTokenOf(owner)) } },
    { nondet conversation = SLACK_CONVERSATIONS.oneOf()
      slackOthersPost(conversation) },
    { nondet conversation = SLACK_CONVERSATIONS.oneOf()
      slackIAnswer(conversation) },
    { nondet conversation = SLACK_CONVERSATIONS.oneOf()
      slackDeleted(conversation) },
  }

  /// Slack の項目を片付けて送る流れ（上の組と同じ遷移を、Slack の項目に絞ったもの）
  action slackPathStep = any {
    { nondet conversation = SLACK_CONVERSATIONS.oneOf()
      slackOthersPost(conversation) },
    { nondet p = visibleOthersPosts(world).filter(p => p.ts > IS::coveredUpTo(db, p.conversation)).oneOf()
      runIngestSlack(IS::MessageSeen(slackMessage(p.conversation, p.ts))) },
    { nondet id = idsOf(db.queue).filter(id => sampleItem(id).source == Slack).oneOf()
      nondet name = REACTION_PICKS.oneOf()
      pickReaction(id, name) },
    { nondet id = idsOf(db.queue).filter(id => sampleItem(id).source == Slack).oneOf()
      editDraft(id, "draft-b") },
    { nondet id = idsOf(db.queue).filter(id => sampleItem(id).source == Slack).oneOf()
      nondet kind = Set(SendReply, React, MarkDone).oneOf()
      runChooseAction(id, kind) },
    { nondet id = idsOf(db.queue).filter(id => sampleItem(id).source == Slack and proposalOf(db, id) == NoProposal).oneOf()
      nondet answer = goodSuggestions(sampleItem(id)).oneOf()
      runPropose(id, answer) },
    { nondet id = idsOf(db.queue).filter(id => sampleItem(id).source == Slack).oneOf()
      runAccept(id) },
    runAnswerConfirmation(AC::Proceed),
    advanceToGraceEnd,
    runFinalize,
    { nondet entryId = unsettledSlackEntries.oneOf()
      replySend(entryId, GatewayUp) },
    // 送る: 届く（よくある場合）と、どの様子でも
    slackPost(SlackUp),
    { nondet mode = Set(SlackUp, SlackRefused, SlackLost, SlackTimeout, SlackAuthRevoked, SlackCrashBeforePost, SlackCrashAfterPost).oneOf()
      slackPost(mode) },
    { nondet lands = Set(true, false).oneOf()
      slackTimeoutSettles(lands) },
    { nondet conversation = SLACK_CONVERSATIONS.oneOf()
      slackDeleted(conversation) },
    { nondet conversation = SLACK_CONVERSATIONS.oneOf()
      slackIAnswer(conversation) },
    { nondet conversation = SLACK_CONVERSATIONS.oneOf()
      nondet upTo = answerMarks(world, conversation).oneOf()
      runIngestSlack(IS::WaitAnswered({ conversation: conversation, upTo: upTo })) },
  }

  /// Slack への送信（上の組と同じ遷移を、確定した Slack の記録に絞ったもの）: ActionFinalized が何度でも届く・送り直す、
  /// どの様子でも送る（応答が届かない・記録の前に落ちる、を多めに）、時間切れの行方が決まる
  action slackSendStep = any {
    advanceToGraceEnd,
    runFinalize,
    { nondet entryId = unsettledSlackEntries.oneOf()
      replySend(entryId, GatewayUp) },
    { nondet entryId = finalizedEntryIds(outbox).filter(id => sourceOfEntry(db.log, id) == Slack).oneOf()
      replySend(entryId, GatewayUp) },
    slackPost(SlackUp),
    slackPost(SlackLost),
    slackPost(SlackCrashAfterPost),
    { nondet mode = Set(SlackRefused, SlackTimeout, SlackAuthRevoked, SlackCrashBeforePost).oneOf()
      slackPost(mode) },
    { nondet lands = Set(true, false).oneOf()
      slackTimeoutSettles(lands) },
  }

  // Hermes の流れと返事の組は、深い流れに届きやすいよう2回ずつ並べた（重みが2倍になる）。
  // Slack の組（3 回目）は、合意済みの組の重みを下げないよう、別の枝にした（合意済みの7つの組と Slack の組を 7:3）
  action agreedStep = any { queueStep, intakeStep, proposalStep, hermesPathStep, hermesPathStep, replyStep, replyStep }
  action slackStep = any { slackIntakeStep, slackPathStep, slackPathStep, slackSendStep, slackSendStep }
  action step = any { agreedStep, agreedStep, agreedStep, agreedStep, agreedStep, agreedStep, agreedStep, slackStep, slackStep, slackStep }

  /// 時計が猶予の終わりまで進む（猶予中の操作があるときだけ）
  action advanceToGraceEnd: bool = {
    val ends = match db.pending {
      | NothingPending => now
      | GraceRunning(p) => p.endsAt
    }
    all { ends > now, changeWorld(db, ends, world) }
  }

  /// Slack の確定した記録で、まだ「届いた」「答えられなかった」になっていないもの（送り直し・確かめの対象）
  def unsettledSlackEntries: Set[EntryId] =
    db.log.foldl(Set(), (ids, entry) =>
      if (entry.source == Slack and entry.state == EntryFinalized and not(Set(Reflected, NotAnswerable).contains(entry.reflection)))
        ids.union(Set(entry.id)) else ids)

  /// Hermes の確定した記録で、まだ「届いた」「答えられなかった」になっていないもの
  def unsettledHermesEntries: Set[EntryId] =
    db.log.foldl(Set(), (ids, entry) =>
      if (entry.source == Hermes and entry.state == EntryFinalized and not(Set(Reflected, NotAnswerable).contains(entry.reflection)))
        ids.union(Set(entry.id)) else ids)

  // =====================================================================
  // 守る性質（invariant）
  // =====================================================================

  pure def allEntries(log: List[LogEntry], p: LogEntry => bool): bool =
    log.foldl(true, (ok, entry) => ok and p(entry))

  pure def anyEntry(log: List[LogEntry], p: LogEntry => bool): bool =
    log.foldl(false, (found, entry) => found or p(entry))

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

  /// 破壊的な許可（許可・このセッションでは常に許可）は、設定に関係なく、AI の提案から始めても確認を通る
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

  /// 項目は、キュー・猶予中・確定済み・スヌーズ中・解消済みのどれか1か所にだけある（消えない。取り込みで二重にならない）
  invariant everyItemInExactlyOnePlace = and {
    ITEM_IDS.forall(id => placesOf(db, id) <= 1),
    checks.known.forall(id => placesOf(db, id) == 1),
  }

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

  /// エージェントへの回答は、選択肢のある質問すべてに答えたときだけ（AI の提案の回答も同じ）
  invariant answersOnlyWhenAllChoicesAnswered =
    allEntries(db.log, entry => kindOf(entry.operation).contains(AnswerAgent) implies match contentOf(entry.operation) {
      | AgentAnswers(answers) => {
        val questions = sampleItem(entry.itemId).questions
        questions.indices().forall(i => questions[i] == ChoiceQuestion implies answers.keys().contains(i))
      }
      | _ => false
    })

  /// 返信の送信とエージェントへの次の指示は、文面が空でないときだけ
  invariant repliesAreNeverBlank =
    allEntries(db.log, entry => and {
      kindOf(entry.operation).contains(SendReply) implies match contentOf(entry.operation) {
        | ReplyBody(text) => not(isBlank(text))
        | _ => false
      },
      kindOf(entry.operation).contains(SendInstruction) implies match contentOf(entry.operation) {
        | Instruction(text) => not(isBlank(text))
        | _ => false
      },
    })

  /// 確認を通った操作の中身（返信の本文、回答、指示）は、確認ダイアログで見せた中身と同じ
  invariant confirmedContentIsWhatWasShown =
    allEntries(db.log, entry => match entry.confirmation {
      | ConfirmedInDialog(shown) => contentOf(entry.operation) == shown
      | NoDialogNeeded => true
    })

  /// Slack に、この記録の投稿・リアクションが届いているか（Slack の記録だけ）
  pure def slackDelivered(w: World, entry: LogEntry): bool =
    entry.source == Slack and match entry.operation {
      | Act(a) => match a.content {
        | ReplyBody(_) => a.kind == SendReply and w.slackPosts.select(p => p.entryId == entry.id).length() > 0
        | Reaction(name) => a.kind == React and match entry.sourceRef {
          | SlackThread(r) => w.slackReactions.contains({ conversation: r.conversation, target: r.latest, name: name })
          | HermesSession(_) => false
          | OtherRef => false
        }
        | _ => false
      }
      | SnoozeUntil(_) => false
    }

  /// 「届いた」は、Hermes が返事を受け付けた後、または Slack に投稿・リアクションが届いた後にだけ記録する
  invariant reflectedOnlyAfterDelivery =
    allEntries(db.log, entry => entry.reflection == Reflected implies
      (world.effects.select(e => e.entryId == entry.id).length() > 0 or slackDelivered(world, entry)))

  /// Hermes のゲートウェイに送るのは、Hermes の項目の返事だけ（Linear にも、ほかのソースにも Hermes 経由で送らない）。
  /// 名前は 2 回目のまま。Slack への送信は slackGetsOnlyRepliesAndReactions が見る
  invariant nothingIsSentExceptToHermes = world.sendCalls.select(c => c.source != Hermes).length() == 0

  /// Hermes への返事は、確定した記録1件につき高々1回届く（送り直しても、記録の前に落ちても二重にならない）
  invariant hermesGetsAtMostOneReplyPerEntry =
    world.effects.foldl(true, (ok, e) => ok and world.effects.select(x => x.entryId == e.entryId).length() == 1)

  /// kuvert が解消を知っている待ち（Hermes 側・Slack 側で答え済み）には、返事を送らない
  invariant noReplyToResolvedWait = and {
    world.sendCalls.select(c => c.resolvedAtSend).length() == 0,
    world.slackCalls.select(c => c.resolvedAtSend).length() == 0,
  }

  // --- Slack（3 回目） ---

  /// Slack への投稿は、確定した記録1件につき高々1回（送り直しても、記録の前に落ちても、時間切れの後でも二重にならない）
  invariant slackPostsAtMostOncePerEntry =
    world.slackPosts.foldl(true, (ok, p) => ok and (p.entryId < 0 or world.slackPosts.select(x => x.entryId == p.entryId).length() == 1))

  /// 監査ログの Slack の記録は、Slack で起きたことと食い違わない。「送れなかった」「答えられなかった」と記録した操作は
  /// Slack に届いていない（届いていれば、確かめて「届いた」にする）
  invariant slackRecordsMatchSlack =
    allEntries(db.log, entry => (entry.source == Slack and Set(SendFailed, NotAnswerable).contains(entry.reflection))
      implies not(slackDelivered(world, entry)))

  /// Slack の会話ごとに、キュー・スヌーズ中・猶予中の項目は高々1つ。会話のカーソルは、どれかの項目が見たメッセージより
  /// 先に進まない（項目にしていないメッセージを飛ばさない）
  invariant slackMessagesNeverLostOrDoubled =
    SLACK_CONVERSATIONS.forall(c => and {
      IH::itemsInPlay(db).select(element => IS::isFor(element, c)).length() <= 1,
      IS::coveredUpTo(db, c) <= (if (checks.slackSeen.keys().contains(c)) checks.slackSeen.get(c) else 0),
    })

  /// Slack の待ちを解消にするのは、項目が見た最新のメッセージに自分が Slack で答えた（または消えた）ときだけ
  invariant slackResolvedOnlyWhenAnswered =
    checks.slackResolvedSeen.keys().forall(id => {
      val r = checks.slackResolvedSeen.get(id)
      world.slackGone.contains(r.conversation) or myLatestAnswer(world, r.conversation) >= r.latest
    })

  /// リアクションは、選べるリアクションの集合の絵文字だけ（手で選んでも、AI の提案を承認しても）
  invariant reactionsComeFromAllowedSet = and {
    allEntries(db.log, entry => kindOf(entry.operation).contains(React) implies match contentOf(entry.operation) {
      | Reaction(name) => SLACK_REACTIONS.contains(name)
      | _ => false
    }),
    match db.awaiting {
      | Showing(preview) => preview.kind == React implies match preview.content {
        | Reaction(name) => SLACK_REACTIONS.contains(name)
        | _ => false
      }
      | NoDialog => true
    },
  }

  /// Slack の項目の提案と確認ダイアログは、項目が見ている最新のメッセージに向けたもの（新しいメッセージが来たら、
  /// 古い提案は捨て、開いていた確認ダイアログは閉じる）
  invariant slackDecisionsSeeLatestMessage = and {
    db.queue.select(element => element.source == Slack).foldl(true, (ok, element) => ok and match proposalOf(db, element.id) {
      | Proposed(_) => checks.proposedOn.keys().contains(element.id) and slackRefs(element).forall(r => checks.proposedOn.get(element.id) == r.latest)
      | NoProposal => true
      | ProposalFailed(_) => true
    }),
    match db.awaiting {
      | Showing(preview) => db.queue.select(element => element.id == preview.item.id).foldl(true, (ok, element) => ok and element.sourceRef == preview.item.sourceRef)
      | NoDialog => true
    },
  }

  /// Slack に送るのは、Slack の項目への返信とリアクションだけ（完了・スヌーズでは何も送らない。既読にもしない）
  invariant slackGetsOnlyRepliesAndReactions =
    world.slackCalls.foldl(true, (ok, c) => ok and c.source == Slack and Set(SendReply, React).contains(c.kind))

  /// 再接続は、Slack のトークンの持ち主を変えない（別の人のトークンを貼っても通さない。別の人として返信しないため。合意 C8）
  invariant slackReconnectKeepsTheAccount =
    lastRun == Ran(ReconnectWf) implies (dbBefore.slackAccount == NoSlackAccount or db.slackAccount == dbBefore.slackAccount)

  /// 解消された待ちは、キューにもスヌーズ中にも確認ダイアログにもない
  invariant resolvedWaitsLeaveTheQueue =
    db.resolvedWaits.forall(id => and {
      indexOf(db.queue, id) < 0,
      db.snoozed.select(s => s.item.id == id).length() == 0,
      match db.awaiting {
        | Showing(preview) => preview.item.id != id
        | NoDialog => true
      },
    })

  /// Linear の読み取りのカーソルは、取り込んでいない通知を飛ばさない（カーソルまでの取り込む通知は、どれも項目になっている）
  invariant noLostLinearNotifications =
    LINEAR_NOTIFICATIONS.indices().forall(i => {
      val n = LINEAR_NOTIFICATIONS[i]
      (n.seq <= db.linearCursor and IL::classify(n.notificationType) != Set()) implies isKnown(db, n.itemId)
    })

  /// AI の提案は、項目の種類の表にある操作と、その操作に合う中身だけ
  invariant proposalsComeFromItemKind =
    db.proposals.keys().forall(id => match db.proposals.get(id) {
      | Proposed(p) => actionsFor(sampleItem(id).kind).contains(p.kind) and contentFits(sampleItem(id), p.kind, p.content)
      | NoProposal => true
      | ProposalFailed(_) => true
    })

  /// 「Linear でやること」は Linear の項目の提案にだけ付く（表示するだけ。合意 B6）
  invariant linearTodoOnlyOnLinearItems =
    db.proposals.keys().forall(id => match db.proposals.get(id) {
      | Proposed(p) => sampleItem(id).source != Linear implies p.note.linearTodo == NoLinearTodo
      | NoProposal => true
      | ProposalFailed(_) => true
    })

  /// 提案を作る・作り直すは、提案のほかは何も変えない（承認なしに、猶予にも確定にも監査ログにも進まない）
  invariant proposalsNeverActOnTheirOwn =
    Set(Ran(ProposeWf), Ran(RemakeWf)).contains(lastRun) implies and {
      { ...db, proposals: dbBefore.proposals } == dbBefore,
      outbox == outboxBefore,
    }

  /// 提案を承認して始めた操作（確認ダイアログも含む）は、承認した提案の操作と中身のまま
  invariant acceptedProposalIsWhatWasProposed = and {
    allEntries(db.log, entry => match entry.basis {
      | ByProposal(p) => entry.operation == Act({ kind: p.kind, content: p.content })
      | ByHand => true
    }),
    match db.awaiting {
      | Showing(preview) => match preview.basis {
        | ByProposal(p) => preview.kind == p.kind and preview.content == p.content
        | ByHand => true
      }
      | NoDialog => true
    },
  }

  /// 作り直した提案は、空でない直しの文章から作った（最初の提案は直しなし）
  invariant remakeNeedsCorrection =
    db.proposals.keys().forall(id => match db.proposals.get(id) {
      | Proposed(p) => match p.correction {
        | NoCorrection => p.revision == 0
        | CorrectionText(text) => p.revision > 0 and not(isBlank(text))
      }
      | NoProposal => true
      | ProposalFailed(_) => true
    })

  /// 後回しは、キューの並びのほかは何も変えない（何も実行せず、記録も送信もしない）
  invariant skipChangesOnlyOrder =
    lastRun == Ran(SkipWf) implies and {
      { ...db, queue: dbBefore.queue } == dbBefore,
      outbox == outboxBefore,
      db.queue.length() == dbBefore.queue.length(),
      idsOf(db.queue) == idsOf(dbBefore.queue),
    }

  /// どのワークフローも、失敗したら何も保存せず、イベントも出さない
  invariant failureSavesNothing =
    match lastRun {
      | Rejected(_) => db == dbBefore and outbox == outboxBefore
      | Ran(_) => true
      | WorldChanged => true
      | ExternalCall => true
      | Crashed => true
      | NotRunYet => true
    }

  pure def finalizedEventsFor(events: List[QueueEvent], id: EntryId): int =
    events.select(event => match event {
      | ActionFinalized(f) => f.entryId == id
      | _ => false
    }).length()

  /// 「操作が確定した」は確定した記録ごとに1つだけ。猶予中・取り消した操作には出さない
  invariant oneEventPerFinalizedEntry =
    allEntries(db.log, entry =>
      finalizedEventsFor(outbox, entry.id) == (if (entry.state == EntryFinalized) 1 else 0))

  /// 選んだ操作は、項目の種類で決まる表にあるものだけ（通知の本文の中身でも、AI の提案でも増えない）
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
      | _ => false
    }).length()

  pure def isByProposal(basis: Basis): bool =
    match basis {
      | ByProposal(_) => true
      | ByHand => false
    }

  pure def isFailedProposal(state: ProposalState): bool =
    match state {
      | ProposalFailed(_) => true
      | _ => false
    }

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
  observation rejectedBlankInstruction = lastRun == Rejected(ChooseActionFailed(CA::BlankInstruction))
  observation rejectedUnanswered = lastRun == Rejected(ChooseActionFailed(CA::UnansweredQuestions))
  observation rejectedDialogOpen = lastRun == Rejected(ChooseActionFailed(CA::ConfirmationOpen))
  observation rejectedGraceExpired = lastRun == Rejected(UndoFailed(UP::GraceExpired))
  observation rejectedNothingToUndo = lastRun == Rejected(UndoFailed(UP::NothingToUndo))
  observation rejectedNotSnoozable = lastRun == Rejected(SnoozeItemFailed(SI::NotSnoozable))
  observation rejectedReauth = lastRun == Rejected(ReconnectFailed(RS::ReauthFailed))

  // --- 取り込み ---
  /// Linear の通知が項目になる
  observation linearIngested = lastRun == Ran(IngestLinearWf) and db.queue.length() > dbBefore.queue.length()
  /// Linear のページの重なり（もう取り込んだ通知）を捨てる
  observation linearOverlapDropped = note == LinearPageOverlapped
  /// Linear の認証が切れていたら、再認証が必要にして読み取りを止める
  observation linearLostAuth = and {
    lastRun == Ran(IngestLinearWf),
    db.sources.get(Linear) != Connected,
    dbBefore.sources.get(Linear) == Connected,
  }
  observation rejectedLinearNotConnected = lastRun == Rejected(IngestLinearFailed(IL::LinearNotConnected))
  /// Hermes の待ちが項目になる
  observation hermesIngested = lastRun == Ran(IngestHermesWf) and db.queue.length() > dbBefore.queue.length()
  /// 同じ待ちの知らせ（webhook の再送・取り直し）を捨てる
  observation duplicateWaitDropped = lastRun == Rejected(IngestHermesFailed(IH::AlreadyKnown))
  /// Hermes 側で解消された待ちを、キューから外す
  observation resolvedElsewhere = lastRun == Ran(IngestHermesWf) and db.dismissed.size() > dbBefore.dismissed.size()
  /// 同じセッションの新しい待ちで、前の完了報告・停止を解消にする
  observation turnSuperseded = note == TurnSuperseded

  // --- 提案 ---
  /// 取り込み → 提案 → 承認 → Hermes に返事が届く
  observation proposedAcceptedAndDelivered =
    anyEntry(db.log, entry => entry.source == Hermes and entry.reflection == Reflected and isByProposal(entry.basis))
  /// 提案を作れなかった項目を、手で処理して確定する
  observation proposalFailedHandledByHand =
    anyEntry(db.log, entry => entry.state == EntryFinalized and entry.basis == ByHand and isFailedProposal(proposalOf(db, entry.itemId)))
  /// 表にない操作・合わない中身・形の崩れた応答を捨てる
  pure def newFailures(before: Db, after: Db): Set[ProposalFailure] =
    after.proposals.keys().fold(Set(), (found, id) => match after.proposals.get(id) {
      | ProposalFailed(f) => if (proposalOf(before, id) != ProposalFailed(f)) found.union(Set(f)) else found
      | _ => found
    })
  observation proposalDiscarded =
    lastRun == Ran(ProposeWf) and newFailures(dbBefore, db).exists(f => Set(ActionNotInTable, ContentInvalid, MalformedAnswer).contains(f))
  /// Claude を呼べなかった（提案なしで手で処理する）
  observation proposalCallFailed = lastRun == Ran(ProposeWf) and newFailures(dbBefore, db).contains(CallFailed)
  /// 作り直す
  observation proposalRemade = lastRun == Ran(RemakeWf)
  observation rejectedBlankCorrection = lastRun == Rejected(RemakeProposalFailed(RP::BlankCorrection))
  /// 作り直しに失敗しても、前の提案が残る
  observation remakeFailedKeptPrevious = match lastRun {
    | Rejected(error) => match error {
      | RemakeProposalFailed(remakeError) => match remakeError {
        | RemakeFailed(_) => db.proposals.keys().exists(id => match db.proposals.get(id) {
          | Proposed(_) => true
          | _ => false
        })
        | _ => false
      }
      | _ => false
    }
    | _ => false
  }
  /// AI が破壊的な許可を提案しても、承認すると確認ダイアログが開く
  observation destructiveProposalAsked = lastRun == Ran(AcceptProposalWf) and match db.awaiting {
    | Showing(preview) => preview.item.destructive and isByProposal(preview.basis)
    | NoDialog => false
  }
  /// 後回しにする
  observation skipped = lastRun == Ran(SkipWf)

  // --- Hermes への返事 ---
  /// Hermes 以外の確定（Linear の完了など）は、何も送らずに終える
  observation nothingSentForLocalOnly = note == NothingSentNote
  /// 重複して届いた ActionFinalized を捨てる
  observation duplicateFinalizedIgnored = note == AlreadyHandledNote
  /// 解消済みの待ちには送らない
  observation notSentBecauseResolved = note == NotSentResolvedNote
  /// Hermes 側で先に答えられていた（already_resolved）
  observation hermesSaidAlreadyResolved = note == ReplyRecorded(AS::HermesAlreadyResolved)
  /// 送れなかった → 送り直して届く
  observation sendFailedThenDelivered =
    anyEntry(db.log, entry => entry.reflection == Reflected and checks.everSendFailed.contains(entry.id))
  /// 送信と記録の間で落ちた後に送り直して、届いた（二重にならない）
  observation crashedThenResolved =
    anyEntry(db.log, entry => checks.crashedEntries.contains(entry.id) and Set(Reflected, NotAnswerable).contains(entry.reflection))
  /// 次の指示が届く
  observation instructionDelivered =
    anyEntry(db.log, entry => kindOf(entry.operation).contains(SendInstruction) and entry.reflection == Reflected)

  // --- Slack（3 回目） ---
  /// Slack のメッセージが新しい項目になる
  observation slackIngested = lastRun == Ran(IngestSlackWf) and db.queue.length() > dbBefore.queue.length()
  /// 新しいメッセージで、キュー・スヌーズ中の項目を更新する（項目は増えない）
  observation slackItemUpdated = note == SlackUpdatedNote
  /// 更新で、開いていた確認ダイアログを閉じる
  observation slackDialogClosedByNewMessage = note == SlackUpdatedNote and dbBefore.awaiting != NoDialog and db.awaiting == NoDialog
  /// もう項目にしたメッセージ（読む範囲の重なり）を捨てる
  observation slackDuplicateDropped = lastRun == Rejected(IngestSlackFailed(IS::AlreadyCovered))
  /// 猶予中の項目の会話に新しいメッセージが来ても、今は変えない
  observation slackBusyDeferred = lastRun == Rejected(IngestSlackFailed(IS::SlackItemBusy))
  /// 確定・解消した会話に新しいメッセージが来て、新しい項目になる
  observation slackReopenedAsNewItem = and {
    lastRun == Ran(IngestSlackWf),
    db.queue.length() > dbBefore.queue.length(),
    db.queue.select(element => element.source == Slack).foldl(false, (found, element) =>
      found or (element.id != "sl-release" and IS::isFor(element, SLACK_THREAD))),
  }
  /// 自分が Slack で答えた待ちを、キューから外す
  observation slackAnsweredInSlack = lastRun == Ran(IngestSlackWf) and db.dismissed.size() > dbBefore.dismissed.size()
  /// 答えた後に、また話しかけられている（解消にしない）
  observation slackNewerMessageKeepsItem = lastRun == Rejected(IngestSlackFailed(IS::NewerMessageWaiting))
  /// Slack の認証が切れていたら、再認証が必要にして読み取りを止める
  observation slackLostAuth = and {
    lastRun == Ran(IngestSlackWf),
    db.sources.get(Slack) != Connected,
    dbBefore.sources.get(Slack) == Connected,
  }
  observation rejectedSlackNotConnected = lastRun == Rejected(IngestSlackFailed(IS::SlackNotConnected))
  observation slackRateLimited = lastRun == Rejected(IngestSlackFailed(IS::SlackRateLimited))
  /// Slack に再接続する
  observation slackReconnected = lastRun == Ran(ReconnectWf) and outbox.length() > 0 and outbox[outbox.length() - 1] == SourceReconnected(Slack)
  /// リアクションを選ばずに、または選べない絵文字でリアクションしようとする
  observation rejectedNoReaction = lastRun == Rejected(ChooseActionFailed(CA::NoReactionChosen))
  observation rejectedReactionNotOffered = lastRun == Rejected(ChooseActionFailed(CA::ReactionNotOffered))
  /// Slack に返信が届く（1回）
  observation slackReplyDelivered =
    anyEntry(db.log, entry => entry.source == Slack and kindOf(entry.operation).contains(SendReply) and entry.reflection == Reflected)
  /// Slack にリアクションが届く
  observation slackReactionDelivered =
    anyEntry(db.log, entry => entry.source == Slack and kindOf(entry.operation).contains(React) and entry.reflection == Reflected)
  /// AI の提案を承認した返信が Slack に届く
  observation slackProposalDelivered =
    anyEntry(db.log, entry => entry.source == Slack and entry.reflection == Reflected and isByProposal(entry.basis))
  /// 届いたか分からない送信を、確かめて「届いた」にする（送り直さない）
  observation slackCheckFoundPost = note == SlackCheckedNote(AS::FoundMine)
  /// 確かめて見つからず「送れなかった」にし、送り直して届く
  observation slackCheckedThenResent =
    anyEntry(db.log, entry => entry.source == Slack and entry.reflection == Reflected and checks.everSendFailed.contains(entry.id) and checks.everUnconfirmed.contains(entry.id))
  /// 送信と記録の間で落ちた後に、確かめて済ませる
  observation slackCrashedThenSettled =
    anyEntry(db.log, entry => entry.source == Slack and checks.crashedEntries.contains(entry.id) and Set(Reflected, NotAnswerable).contains(entry.reflection))
  /// 猶予の間に Slack で答えた待ちには、送らない
  observation slackNotSentBecauseAnswered = note == NotSentResolvedNote and dbBefore.log.select(e => e.source == Slack).length() > 0
    and anyEntry(db.log, entry => entry.source == Slack and entry.reflection == NotAnswerable)
  /// 行き先が消えていて、答えられない
  observation slackTargetGone = note == SlackRecorded(AS::SlackTargetGone)
  /// 送るときに認証が切れていた（再認証が必要にする）
  observation slackSendLostAuth = match note {
    | SlackRecorded(answer) => match answer {
      | SlackAuthRejected(_) => true
      | _ => false
    }
    | _ => false
  }
  /// 権限が足りないと分かり、再認証が必要にする（足りない権限の名前を出す）
  observation slackScopeMissing = lastRun == Ran(IngestSlackWf) and db.sources.get(Slack) == NeedsReauth(ScopeMissing("chat:write"))
  /// 別の人の Slack のトークンでは再接続しない
  observation rejectedDifferentSlackAccount = lastRun == Rejected(ReconnectFailed(RS::DifferentSlackAccount))
  /// Slack の項目の完了は、何も送らない
  observation slackDoneSendsNothing = note == NothingSentNote and anyEntry(db.log, entry => entry.source == Slack and kindOf(entry.operation).contains(MarkDone) and entry.state == EntryFinalized)

  // =====================================================================
  // シナリオ（run）。同じ場合を単体テストにも書く
  // =====================================================================

  pure def pendingOperation(d: Db): Set[Operation] =
    match d.pending {
      | NothingPending => Set()
      | GraceRunning(p) => Set(p.operation)
    }

  /// 返信は、プレビュー → 確認 → 猶予 → 確定の順に進み、確定で「操作が確定した」を1つ出す。
  /// Slack には、送る前の記録（届いたか分からない）を保存してから1回送る（3 回目で「Slack には何も送らない」から変えた）
  run replyGoesThroughPreviewGraceAndFinalizeTest =
    init
      .then(runChooseAction("sl-release", SendReply))
      .expect(and {
        db.awaiting == Showing({ item: THREAD, kind: SendReply, content: ReplyBody("draft-a"), basis: ByHand }),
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
      .then(replySend(0, GatewayUp))
      .expect(and { note == SlackWriteAheadNote, world.sendCalls == [], db.log[0].reflection == Unconfirmed, slackInFlight.length() == 1 })
      .then(slackPost(SlackUp))
      .expect(and {
        db.log[0].reflection == Reflected,
        world.slackPosts.select(p => p.entryId == 0) == [{ conversation: SLACK_THREAD, ts: 2, mine: true, entryId: 0, text: "draft-a" }],
        world.slackCalls == [{ entryId: 0, source: Slack, kind: SendReply, resolvedAtSend: false }],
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
        db.log[0].basis == ByHand,
      })

  /// エージェントへの回答の確認を切っていても、破壊的な許可は確認ダイアログを開く
  run destructiveAllowAsksEvenWhenSettingIsOffTest =
    init
      .then(runChooseAction("cc-migrate", Allow))
      .expect(and {
        db.awaiting == Showing({ item: PERMISSION, kind: Allow, content: NoContent, basis: ByHand }),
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
      .expect(db.awaiting == Showing({ item: THREAD, kind: MarkDone, content: NoContent, basis: ByHand }))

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
      .expect(and { lastRun == Rejected(ReconnectFailed(RS::ReauthFailed)), db.sources.get(Linear) == NeedsReauth(TokenRejected("expired")) })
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

  // --- 取り込み・提案・後回し・Hermes への返事 ---

  pure val ANSWER_PROPOSAL: Proposal = { kind: AnswerAgent, content: ANSWERS_FULL, model: DEFAULT_MODEL, revision: 0, correction: NoCorrection, note: NOTE }

  /// 質問の待ちに AI が回答を提案し、そのまま承認すると、猶予の後に Hermes へ1回届く。「届いた」は受け付けられた後に記録する
  run clarifyProposalIsAcceptedAndDeliveredTest =
    init
      .then(runPropose("hm-db", PA::ClaudeSuggests({ kind: AnswerAgent, content: ANSWERS_FULL, note: NOTE })))
      .expect(and {
        proposalOf(db, "hm-db") == Proposed(ANSWER_PROPOSAL),
        db.queue == ALL_ITEMS,
        db.log == [],
        outbox == [],
      })
      .then(runAccept("hm-db"))
      .expect(and {
        db.awaiting == NoDialog,
        pendingOperation(db) == Set(Act({ kind: AnswerAgent, content: ANSWERS_FULL })),
        db.log[0].basis == ByProposal(ANSWER_PROPOSAL),
      })
      .then(advanceClock(10))
      .then(runFinalize)
      .then(replySend(0, GatewayUp))
      .expect(and {
        inFlight.length() == 1,
        world.effects == [{ itemId: "hm-db", entryId: 0, key: 0 }],
        db.log[0].reflection == NotReflected,
      })
      .then(replyRecord)
      .expect(and { db.log[0].reflection == Reflected, inFlight == [], world.hermesOpen == Set() })
      // 同じ ActionFinalized がもう一度届いても、送らない
      .then(replySend(0, GatewayUp))
      .expect(and { note == AlreadyHandledNote, world.effects.length() == 1, world.sendCalls.length() == 1 })

  /// Hermes の承認の待ちを取り込み（同じ webhook の2回目は捨てる）、AI が許可を提案しても、承認すると確認ダイアログが開く
  run approvalProposalStillAsksTest =
    init
      .then(hermesRaises("hm-approve"))
      .then(runIngestHermes(IH::WaitOpened(hermesWait("hm-approve"))))
      .expect(and { db.queue == ALL_ITEMS.append(APPROVAL), outbox == [ItemIngested("hm-approve")], APPROVAL.destructive })
      .then(runIngestHermes(IH::WaitOpened(hermesWait("hm-approve"))))
      .expect(and { lastRun == Rejected(IngestHermesFailed(IH::AlreadyKnown)), db == dbBefore, outbox == outboxBefore })
      .then(runPropose("hm-approve", PA::ClaudeSuggests({ kind: Allow, content: NoContent, note: NOTE })))
      .then(runAccept("hm-approve"))
      .expect(and {
        db.awaiting == Showing({ item: APPROVAL, kind: Allow, content: NoContent,
          basis: ByProposal({ kind: Allow, content: NoContent, model: DEFAULT_MODEL, revision: 0, correction: NoCorrection, note: NOTE }) }),
        db.pending == NothingPending,
      })
      .then(runAnswerConfirmation(AC::Proceed))
      .then(advanceClock(10))
      .then(runFinalize)
      .then(replySend(0, GatewayUp))
      .then(replyRecord)
      .expect(and {
        db.log[0].confirmation == ConfirmedInDialog(NoContent),
        db.log[0].reflection == Reflected,
        world.sendCalls == [{ entryId: 0, source: Hermes, resolvedAtSend: false }],
      })

  /// 提案を作れなければ、その理由を保存し、項目は手で処理できる（承認する提案はない）
  run proposalFailureLeavesItemForHandTest =
    init
      .then(runPropose("sl-release", PA::ClaudeUnavailable))
      .expect(and { proposalOf(db, "sl-release") == ProposalFailed(CallFailed), db.queue == ALL_ITEMS, db.log == [] })
      .then(runAccept("sl-release"))
      .expect(and { lastRun == Rejected(AcceptFailed(AP::NoProposalToAccept)), db == dbBefore })
      .then(runChooseAction("sl-release", MarkDone))
      .expect(and { lastRun == Ran(ChooseActionWf), db.log[0].basis == ByHand })

  /// 表にない操作、操作に合わない中身、形の崩れた応答は捨てる。作れなかった項目は、もう一度頼める。提案があれば作り直しで
  run unusableProposalsAreDiscardedTest =
    init
      .then(runPropose("gm-billing", PA::ClaudeSuggests({ kind: Merge, content: NoContent, note: NOTE })))
      .expect(proposalOf(db, "gm-billing") == ProposalFailed(ActionNotInTable))
      .then(runPropose("sl-release", PA::ClaudeSuggests({ kind: SendReply, content: ReplyBody("  "), note: NOTE })))
      .expect(proposalOf(db, "sl-release") == ProposalFailed(ContentInvalid))
      .then(runPropose("hm-db", PA::ClaudeSuggests({ kind: AnswerAgent, content: AgentAnswers(Map(0 -> "choice-1")), note: NOTE })))
      .expect(proposalOf(db, "hm-db") == ProposalFailed(ContentInvalid))
      .then(runPropose("cc-migrate", PA::ClaudeGarbled))
      .expect(proposalOf(db, "cc-migrate") == ProposalFailed(MalformedAnswer))
      .then(runPropose("gm-billing", PA::ClaudeSuggests({ kind: ArchiveAll, content: NoContent, note: NOTE })))
      .expect(proposalOf(db, "gm-billing") == Proposed({ kind: ArchiveAll, content: NoContent, model: DEFAULT_MODEL, revision: 0, correction: NoCorrection, note: NOTE }))
      .then(runPropose("gm-billing", PA::ClaudeSuggests({ kind: ArchiveAll, content: NoContent, note: NOTE })))
      .expect(and { lastRun == Rejected(ProposeFailed(PA::AlreadyProposed)), db == dbBefore })

  /// 作り直しは直しの文章が要る。失敗しても前の提案が残る。作り直した提案が前の提案を置き換え、承認すると見せるのは新しい本文
  run remakeNeedsCorrectionAndReplacesTest =
    init
      .then(runPropose("sl-release", PA::ClaudeSuggests({ kind: SendReply, content: ReplyBody("ai-reply"), note: LINEAR_NOTE })))
      .expect(proposalOf(db, "sl-release") == Proposed({ kind: SendReply, content: ReplyBody("ai-reply"), model: DEFAULT_MODEL, revision: 0, correction: NoCorrection, note: NOTE }))
      .then(runRemake("sl-release", "  ", PA::ClaudeSuggests({ kind: SendReply, content: ReplyBody("draft-b"), note: NOTE })))
      .expect(and { lastRun == Rejected(RemakeProposalFailed(RP::BlankCorrection)), db == dbBefore })
      .then(runRemake("sl-release", "shorter", PA::ClaudeUnavailable))
      .expect(and { lastRun == Rejected(RemakeProposalFailed(RP::RemakeFailed(CallFailed))), db == dbBefore })
      .then(changeModel("claude-other"))
      .then(runRemake("sl-release", "shorter", PA::ClaudeSuggests({ kind: SendReply, content: ReplyBody("draft-b"), note: NOTE })))
      .expect(proposalOf(db, "sl-release") == Proposed({
        kind: SendReply, content: ReplyBody("draft-b"), model: "claude-other", revision: 1, correction: CorrectionText("shorter"), note: NOTE,
      }))
      .then(runAccept("sl-release"))
      .expect(db.awaiting == Showing({ item: THREAD, kind: SendReply, content: ReplyBody("draft-b"),
        basis: ByProposal({ kind: SendReply, content: ReplyBody("draft-b"), model: "claude-other", revision: 1, correction: CorrectionText("shorter"), note: NOTE }) }))

  /// 後回しにすると、項目はキューの最後に回り、ほかは何も変わらない（猶予中の操作も確定しない）。確認ダイアログを開いている間はできない
  run skipMovesItemToTheEndTest =
    init
      .then(runChooseAction("gm-billing", ArchiveAll))
      .then(runSkip("cc-migrate"))
      .expect(and {
        db.queue == [THREAD, CLARIFY, { ...PERMISSION, skipped: true }],
        pendingOperation(db) == Set(Act({ kind: ArchiveAll, content: NoContent })),
        db.log.length() == 1,
        db.log[0].state == EntryPending,
        outbox == [],
      })
      .then(runChooseAction("sl-release", SendReply))
      .then(runSkip("gm-billing"))
      .expect(and { lastRun == Rejected(SkipFailed(SK::SkipDialogOpen)), db == dbBefore })

  /// Linear は再接続してから読む。重なったページの通知とリアクションは足さない。完了しても Linear には何も送らない。
  /// 認証が切れたら再認証が必要にして、読み取りを止める
  run linearIsReadButNeverWrittenTest =
    init
      .then(runIngestLinear(IL::Fetched([])))
      .expect(lastRun == Rejected(IngestLinearFailed(IL::LinearNotConnected)))
      .then(runReconnect(Linear, RS::ReauthSucceeded))
      .then(linearPublishes)
      .then(linearPublishes)
      .then(linearPublishes)
      .then(runIngestLinear(IL::Fetched(pageOf(1, 3))))
      .expect(and {
        db.queue == ALL_ITEMS.concat([LN_214, LN_215]),
        db.linearCursor == 3,
        outbox == [SourceReconnected(Linear), ItemIngested("ln-214"), ItemIngested("ln-215")],
      })
      .then(runIngestLinear(IL::Fetched(pageOf(2, 3))))
      .expect(and { note == LinearPageOverlapped, db == dbBefore, outbox == outboxBefore })
      .then(runPropose("ln-214", PA::ClaudeSuggests({ kind: MarkDone, content: NoContent, note: LINEAR_NOTE })))
      .expect(proposalOf(db, "ln-214") == Proposed({ kind: MarkDone, content: NoContent, model: DEFAULT_MODEL, revision: 0, correction: NoCorrection, note: LINEAR_NOTE }))
      .then(runChooseAction("ln-214", MarkDone))
      .then(advanceClock(10))
      .then(runFinalize)
      .then(replySend(0, GatewayUp))
      .expect(and { note == NothingSentNote, world.sendCalls == [], db.log[0].reflection == NotReflected })
      .then(runIngestLinear(IL::Unauthorized))
      .expect(db.sources.get(Linear) == NeedsReauth(TokenRejected("unauthorized")))
      .then(runIngestLinear(IL::Fetched([])))
      .expect(lastRun == Rejected(IngestLinearFailed(IL::LinearNotConnected)))

  /// ターミナルで答えられた待ちは、キューから外れ、開いていた確認ダイアログも閉じる
  run settledWaitLeavesQueueAndDialogTest =
    init
      .then(changeSettings(true, false, 10))
      .then(runPropose("hm-db", PA::ClaudeSuggests({ kind: AnswerAgent, content: ANSWERS_FULL, note: NOTE })))
      .then(runAccept("hm-db"))
      .expect(db.awaiting != NoDialog)
      .then(terminalAnswers("hm-db"))
      .then(runIngestHermes(IH::WaitSettled("hm-db")))
      .expect(and {
        db.queue == [PERMISSION, THREAD, BUNDLE],
        db.awaiting == NoDialog,
        db.dismissed == Set("hm-db"),
        db.resolvedWaits == Set("hm-db"),
      })
      .then(runIngestHermes(IH::WaitSettled("hm-db")))
      .expect(lastRun == Rejected(IngestHermesFailed(IH::AlreadyResolved)))
      .then(runIngestHermes(IH::WaitOpened(hermesWait("hm-db"))))
      .expect(lastRun == Rejected(IngestHermesFailed(IH::AlreadyKnown)))

  /// 猶予中に解消された待ちは、確定しても返事を送らず「答えられなかった」にする
  run resolvedDuringGraceGetsNoReplyTest =
    init
      .then(hermesRaises("hm-approve"))
      .then(runIngestHermes(IH::WaitOpened(hermesWait("hm-approve"))))
      .then(runChooseAction("hm-approve", Deny))
      .then(terminalAnswers("hm-approve"))
      .then(runIngestHermes(IH::WaitSettled("hm-approve")))
      .expect(and { db.resolvedWaits == Set("hm-approve"), db.dismissed == Set(), pendingOperation(db) == Set(Act({ kind: Deny, content: NoContent })) })
      .then(advanceClock(10))
      .then(runFinalize)
      .then(replySend(0, GatewayUp))
      .expect(and { note == NotSentResolvedNote, world.sendCalls == [], db.log[0].reflection == NotAnswerable })

  /// 猶予中に解消された待ちのスヌーズは、確定してもスヌーズ中に入れず解消済みにする（後でキューに戻らない）
  run snoozedWaitResolvedDuringGraceIsDismissedTest =
    init
      .then(runSnoozeItem("hm-db", InOneHour))
      .then(terminalAnswers("hm-db"))
      .then(runIngestHermes(IH::WaitSettled("hm-db")))
      .then(advanceClock(10))
      .then(runFinalize)
      .expect(and { db.snoozed == [], db.dismissed == Set("hm-db"), db.resolvedWaits == Set("hm-db") })
      .then(advanceClock(3600))
      .then(runWake)
      .expect(db.queue == [PERMISSION, THREAD, BUNDLE])

  /// 猶予中に解消された待ちを取り消すと、キューに戻さず解消済みにする
  run undoAfterResolvedDismissesTest =
    init
      .then(hermesRaises("hm-approve"))
      .then(runIngestHermes(IH::WaitOpened(hermesWait("hm-approve"))))
      .then(runChooseAction("hm-approve", Deny))
      .then(runIngestHermes(IH::OpenWaitsListed(Set("hm-db"))))
      .expect(db.resolvedWaits == Set("hm-approve"))
      .then(runUndo)
      .expect(and { db.queue == ALL_ITEMS, db.dismissed == Set("hm-approve"), db.log[0].state == EntryUndone })

  /// webhook が届かなくても、取り直しで開いていない承認を見つけて解消にする
  run reconcileResolvesMissedSettleTest =
    init
      .then(hermesRaises("hm-approve"))
      .then(runIngestHermes(IH::WaitOpened(hermesWait("hm-approve"))))
      .then(terminalAnswers("hm-approve"))
      .then(runIngestHermes(IH::OpenWaitsListed(Set("hm-db"))))
      .expect(and { db.queue == ALL_ITEMS, db.dismissed == Set("hm-approve") })

  /// 同じセッションで新しい待ちが届いたら、前の完了報告を解消にする
  run newWaitSupersedesTurnReportTest =
    init
      .then(hermesRaises("hm-turn"))
      .then(runIngestHermes(IH::WaitOpened(hermesWait("hm-turn"))))
      .then(hermesRaises("hm-approve"))
      .then(runIngestHermes(IH::WaitOpened(hermesWait("hm-approve"))))
      .expect(and {
        note == TurnSuperseded,
        db.queue == ALL_ITEMS.append(APPROVAL),
        db.dismissed == Set("hm-turn"),
        db.resolvedWaits == Set("hm-turn"),
      })

  /// 次の指示: 届かなければ「送れなかった」。応答が届かなくても（Hermes は受け付けていた）、送り直しは同じ input_id なので
  /// 2回目は届かず、「届いた」になる
  run failedInstructionIsRetriedOnceTest =
    init
      .then(hermesRaises("hm-turn"))
      .then(runIngestHermes(IH::WaitOpened(hermesWait("hm-turn"))))
      .then(runChooseAction("hm-turn", SendInstruction))
      .expect(lastRun == Rejected(ChooseActionFailed(CA::BlankInstruction)))
      .then(editDraft("hm-turn", "draft-b"))
      .then(runChooseAction("hm-turn", SendInstruction))
      .then(advanceClock(10))
      .then(runFinalize)
      .then(replySend(0, GatewayDown))
      .then(replyRecord)
      .expect(and { db.log[0].reflection == SendFailed, world.effects == [] })
      .then(replySend(0, ResponseLost))
      .then(replyRecord)
      .expect(and { db.log[0].reflection == SendFailed, world.effects.length() == 1 })
      .then(replySend(0, GatewayUp))
      .then(replyRecord)
      .expect(and { db.log[0].reflection == Reflected, world.effects == [{ itemId: "hm-turn", entryId: 0, key: 0 }], world.sendCalls.length() == 3 })

  /// 送信と記録の間で落ちても、送り直しで指示は二重に届かない
  run crashBetweenSendAndRecordSendsNoSecondInstructionTest =
    init
      .then(hermesRaises("hm-stop"))
      .then(runIngestHermes(IH::WaitOpened(hermesWait("hm-stop"))))
      .then(editDraft("hm-stop", "draft-a"))
      .then(runChooseAction("hm-stop", SendInstruction))
      .then(advanceClock(10))
      .then(runFinalize)
      .then(replySend(0, GatewayUp))
      .then(crashAfterSend)
      .expect(and { db.log[0].reflection == NotReflected, world.effects.length() == 1, inFlight == [] })
      .then(replySend(0, GatewayUp))
      .then(replyRecord)
      .expect(and { db.log[0].reflection == Reflected, world.effects.length() == 1 })

  /// ターミナルで先に答えられた承認は、Hermes が受け付けない。「答えられなかった」にして、その待ちを解消にする
  run hermesAlreadyResolvedIsRecordedTest =
    init
      .then(hermesRaises("hm-approve"))
      .then(runIngestHermes(IH::WaitOpened(hermesWait("hm-approve"))))
      .then(runChooseAction("hm-approve", Deny))
      .then(advanceClock(10))
      .then(runFinalize)
      .then(terminalAnswers("hm-approve"))
      .then(replySend(0, GatewayUp))
      .then(replyRecord)
      .expect(and {
        db.log[0].reflection == NotAnswerable,
        db.resolvedWaits == Set("hm-approve"),
        world.effects == [],
      })

  // --- Slack（3 回目） ---

  pure val DM2: Item = IS::toItem(slackMessage(SLACK_DM, 2))

  /// DM のメッセージが1つの項目になり、同じメッセージの2回目は捨てる。次のメッセージは同じ項目を更新し、古いメッセージに
  /// 向けた提案を捨て、開いていた確認ダイアログを閉じる
  run slackDmBecomesOneItemThatUpdatesTest =
    init
      .then(slackOthersPost(SLACK_DM))
      .then(runIngestSlack(IS::MessageSeen(slackMessage(SLACK_DM, 2))))
      .expect(and { db.queue == ALL_ITEMS.append(DM2), outbox == [ItemIngested("sl-dm-2")], db.slackCovered.get(SLACK_DM) == 2 })
      .then(runIngestSlack(IS::MessageSeen(slackMessage(SLACK_DM, 2))))
      .expect(and { lastRun == Rejected(IngestSlackFailed(IS::AlreadyCovered)), db == dbBefore })
      .then(runPropose("sl-dm-2", PA::ClaudeSuggests({ kind: SendReply, content: ReplyBody("ai-reply"), note: NOTE })))
      .then(runAccept("sl-dm-2"))
      .expect(db.awaiting != NoDialog)
      .then(slackOthersPost(SLACK_DM))
      .then(runIngestSlack(IS::MessageSeen(slackMessage(SLACK_DM, 3))))
      .expect(and {
        note == SlackUpdatedNote,
        db.queue == ALL_ITEMS.append({
          ...DM2,
          sourceRef: SlackThread(IS::refOf(slackMessage(SLACK_DM, 3))),
          messages: [slackMessage(SLACK_DM, 2).line, slackMessage(SLACK_DM, 3).line],
        }),
        db.awaiting == NoDialog,
        proposalOf(db, "sl-dm-2") == NoProposal,
        outbox == [ItemIngested("sl-dm-2"), ItemIngested("sl-dm-2")],
      })

  /// 応答が届かなかった返信は、送り直す前に Slack を読んで確かめ、見つかったので送らずに「届いた」にする
  run slackReplyIsPostedOnceWhenTheResponseIsLostTest =
    init
      .then(runChooseAction("sl-release", SendReply))
      .then(runAnswerConfirmation(AC::Proceed))
      .then(advanceClock(10))
      .then(runFinalize)
      .then(replySend(0, GatewayUp))
      .then(slackPost(SlackLost))
      .expect(and { db.log[0].reflection == Unconfirmed, world.slackPosts.select(p => p.entryId == 0).length() == 1 })
      .then(replySend(0, GatewayUp))
      .expect(and { note == SlackCheckedNote(AS::FoundMine), db.log[0].reflection == Reflected, slackInFlight == [] })
      .then(replySend(0, GatewayUp))
      .expect(and { note == AlreadyHandledNote, world.slackPosts.select(p => p.entryId == 0).length() == 1, world.slackCalls.length() == 1 })

  /// 送信と記録の間で落ちても、送る前の記録が残っているので、確かめて「届いた」にする（2回目は送らない）
  run slackCrashAfterPostIsCheckedNotResentTest =
    init
      .then(runChooseAction("sl-release", SendReply))
      .then(runAnswerConfirmation(AC::Proceed))
      .then(advanceClock(10))
      .then(runFinalize)
      .then(replySend(0, GatewayUp))
      .then(slackPost(SlackCrashAfterPost))
      .expect(and { lastRun == Crashed, db.log[0].reflection == Unconfirmed, slackInFlight == [] })
      .then(replySend(0, GatewayUp))
      .expect(and { db.log[0].reflection == Reflected, world.slackPosts.select(p => p.entryId == 0).length() == 1 })

  /// 時間切れの送信が結局届かなかったら、確かめて「送れなかった」にし、次の送り直しで1回だけ届く
  run slackTimeoutThatNeverLandsIsResentOnceTest =
    init
      .then(runChooseAction("sl-release", SendReply))
      .then(runAnswerConfirmation(AC::Proceed))
      .then(advanceClock(10))
      .then(runFinalize)
      .then(replySend(0, GatewayUp))
      .then(slackPost(SlackTimeout))
      .expect(and { db.log[0].reflection == Unconfirmed, world.slackLimbo.length() == 1 })
      .then(slackTimeoutSettles(false))
      .then(replySend(0, GatewayUp))
      .expect(and { note == SlackCheckedNote(AS::NotFoundMine), db.log[0].reflection == SendFailed })
      .then(replySend(0, GatewayUp))
      .then(slackPost(SlackUp))
      .expect(and { db.log[0].reflection == Reflected, world.slackPosts.select(p => p.entryId == 0).length() == 1, world.slackCalls.length() == 2 })

  /// 自分が Slack で答えたら、項目はキューから外れる。答えた後にまた話しかけられていたら外さない。解消した後の新しい
  /// メッセージは、新しい項目になる
  run slackAnsweredInSlackLeavesQueueTest =
    init
      .then(slackIAnswer(SLACK_THREAD))
      .then(slackOthersPost(SLACK_THREAD))
      .then(runIngestSlack(IS::MessageSeen(slackMessage(SLACK_THREAD, 3))))
      .then(runIngestSlack(IS::WaitAnswered({ conversation: SLACK_THREAD, upTo: 2 })))
      .expect(and { lastRun == Rejected(IngestSlackFailed(IS::NewerMessageWaiting)), db == dbBefore })
      .then(slackIAnswer(SLACK_THREAD))
      .then(runIngestSlack(IS::WaitAnswered({ conversation: SLACK_THREAD, upTo: 4 })))
      .expect(and { db.queue == [PERMISSION, CLARIFY, BUNDLE], db.dismissed == Set("sl-release"), db.resolvedWaits == Set("sl-release") })
      .then(slackOthersPost(SLACK_THREAD))
      .then(runIngestSlack(IS::MessageSeen(slackMessage(SLACK_THREAD, 5))))
      .expect(and {
        db.queue == [PERMISSION, CLARIFY, BUNDLE, IS::toItem(slackMessage(SLACK_THREAD, 5))],
        outbox == [ItemIngested("sl-release"), ItemIngested("sl-t1-5")],
      })

  /// 猶予の間に Slack で答えた待ちは、確定しても送らず「答えられなかった」にする
  run slackAnsweredDuringGraceSendsNothingTest =
    init
      .then(runChooseAction("sl-release", SendReply))
      .then(runAnswerConfirmation(AC::Proceed))
      .then(slackIAnswer(SLACK_THREAD))
      .then(runIngestSlack(IS::WaitAnswered({ conversation: SLACK_THREAD, upTo: 2 })))
      .expect(and { db.resolvedWaits == Set("sl-release"), db.dismissed == Set(), pendingOperation(db) == Set(Act({ kind: SendReply, content: ReplyBody("draft-a") })) })
      .then(advanceClock(10))
      .then(runFinalize)
      .then(replySend(0, GatewayUp))
      .expect(and { note == NotSentResolvedNote, db.log[0].reflection == NotAnswerable, world.slackCalls == [] })

  /// 猶予中の項目の会話に新しいメッセージが来ても、項目は変えない。確定の後の読み取りで、新しい項目になる。完了は Slack に何も送らない
  run slackNewMessageDuringGraceTest =
    init
      .then(runChooseAction("sl-release", MarkDone))
      .then(slackOthersPost(SLACK_THREAD))
      .then(runIngestSlack(IS::MessageSeen(slackMessage(SLACK_THREAD, 2))))
      .expect(and { lastRun == Rejected(IngestSlackFailed(IS::SlackItemBusy)), db == dbBefore })
      .then(advanceClock(10))
      .then(runFinalize)
      .then(replySend(0, GatewayUp))
      .expect(and { note == NothingSentNote, world.slackCalls == [] })
      .then(runIngestSlack(IS::MessageSeen(slackMessage(SLACK_THREAD, 2))))
      .expect(and { db.queue == [PERMISSION, CLARIFY, BUNDLE, IS::toItem(slackMessage(SLACK_THREAD, 2))], db.finalized == Set("sl-release") })

  /// リアクションは、選んだ絵文字が選べる集合にあるときだけ。確認を通り、最新のメッセージに1回だけ付く
  run slackReactionTest =
    init
      .then(runChooseAction("sl-release", React))
      .expect(and { lastRun == Rejected(ChooseActionFailed(CA::NoReactionChosen)), db == dbBefore })
      .then(pickReaction("sl-release", "party_parrot"))
      .then(runChooseAction("sl-release", React))
      .expect(lastRun == Rejected(ChooseActionFailed(CA::ReactionNotOffered)))
      .then(pickReaction("sl-release", "eyes"))
      .then(runChooseAction("sl-release", React))
      .expect(match db.awaiting {
        | Showing(preview) => preview.content == Reaction("eyes")
        | NoDialog => false
      })
      .then(runAnswerConfirmation(AC::Proceed))
      .then(advanceClock(10))
      .then(runFinalize)
      .then(replySend(0, GatewayUp))
      .then(slackPost(SlackCrashAfterPost))
      .expect(and { db.log[0].reflection == Unconfirmed, world.slackReactions == Set({ conversation: SLACK_THREAD, target: 1, name: "eyes" }) })
      .then(replySend(0, GatewayUp))
      .expect(and { note == SlackCheckedNote(AS::FoundMine), db.log[0].reflection == Reflected })

  /// トークンが無効になったら、読み取りを止めて再認証を待つ。送るときに無効なら「送れなかった」にして再認証が必要にする
  run slackTokenRevokedTest =
    init
      .then(runIngestSlack(IS::PollAuthFailed(TokenRejected("token_revoked"))))
      .expect(db.sources.get(Slack) == NeedsReauth(TokenRejected("token_revoked")))
      .then(runIngestSlack(IS::PollUnreachable))
      .expect(lastRun == Rejected(IngestSlackFailed(IS::SlackNotConnected)))
      .then(runReconnect(Slack, RS::SlackTokenOf(SLACK_ME)))
      .expect(and { db.sources.get(Slack) == Connected, outbox == [SourceReconnected(Slack)] })
      .then(runChooseAction("sl-release", SendReply))
      .then(runAnswerConfirmation(AC::Proceed))
      .then(advanceClock(10))
      .then(runFinalize)
      .then(replySend(0, GatewayUp))
      .then(slackPost(SlackAuthRevoked))
      .expect(and { db.log[0].reflection == SendFailed, db.sources.get(Slack) == NeedsReauth(TokenRejected("token_revoked")), world.slackPosts.length() == 1 })

  /// 権限が足りなければ、足りない権限の名前を持って再認証が必要にする。貼り直したトークンが別の人のもの、または持ち主の
  /// 分からないものなら通さない（何も変えない）。同じ持ち主のトークンなら接続済みに戻る
  run slackReconnectNeedsTheSameAccountTest =
    init
      .then(runIngestSlack(IS::PollAuthFailed(ScopeMissing("chat:write"))))
      .expect(db.sources.get(Slack) == NeedsReauth(ScopeMissing("chat:write")))
      .then(runReconnect(Slack, RS::SlackTokenOf(SLACK_OTHER)))
      .expect(and { lastRun == Rejected(ReconnectFailed(RS::DifferentSlackAccount)), db == dbBefore, outbox == [] })
      .then(runReconnect(Slack, RS::ReauthSucceeded))
      .expect(and { lastRun == Rejected(ReconnectFailed(RS::ReauthFailed)), db == dbBefore })
      .then(runReconnect(Slack, RS::SlackTokenOf(SLACK_ME)))
      .expect(and {
        db.sources.get(Slack) == Connected,
        db.slackAccount == ConnectedAs(SLACK_ME),
        outbox == [SourceReconnected(Slack)],
      })

  /// スレッドが消えていたら、返信は「答えられなかった」になり、待ちを解消にする
  run slackDeletedThreadTest =
    init
      .then(runChooseAction("sl-release", SendReply))
      .then(runAnswerConfirmation(AC::Proceed))
      .then(advanceClock(10))
      .then(runFinalize)
      .then(slackDeleted(SLACK_THREAD))
      .then(replySend(0, GatewayUp))
      .then(slackPost(SlackUp))
      .expect(and {
        note == SlackRecorded(AS::SlackTargetGone),
        db.log[0].reflection == NotAnswerable,
        db.resolvedWaits == Set("sl-release"),
        world.slackPosts.length() == 1,
      })
}
