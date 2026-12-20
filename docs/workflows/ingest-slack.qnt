// 取り込む・Slack（IngestSlackWaits）の形式仕様
//
// 流れの説明は ingest-slack.md。状態の遷移・守る性質・シナリオは decision-queue.qnt。
// 検査（このフォルダーで実行する）:
//   quint typecheck ingest-slack.qnt
//   quint test decision-queue.qnt
//
// 仕様に書いたこと / 書かなかったこと:
// - Slack を読むのは infrastructure（定期の読み取り。search.messages・conversations.history・conversations.replies）。
//   ここに届くのは、それを Slack の知らせ（SlackSignal）に直したもの: 他の人のメッセージを見た / 自分が Slack で答えた
//   （返信・リアクション）か、メッセージが消えた / 読み取りの失敗（認証・権限、回数の制限、つながらない）。
//   同じ知らせが何度届いても、古い知らせが後から届いてもよい（読む範囲を重ねて読むため）。
// - どのメッセージを知らせるか（DM、自分へのメンション、自分が書いたスレッドへの返信。ボット・@here は除く）は
//   腐敗防止層が決める（表は ingest-slack.md）。メッセージの本文は表示と AI への依頼にだけ使い、ここには書かない。
// - 項目の ID は、会話と、その項目を始めたメッセージの ts から腐敗防止層が作る（sl-<会話>-<ts>）。同じメッセージは
//   いつも同じ ID になる。
// - 会話ごとに、キュー・スヌーズ中・猶予中の項目は高々1つ。新しいメッセージは、その項目を更新する（項目を増やさない）。
//   猶予中の項目は変えない（見せたものを確定するため）。その知らせは捨て、猶予が終わった後の読み取りが拾い直す。
// - 「自分が答えた」は、自分のメッセージ、または他の人の最新のメッセージへの自分のリアクションの ts（upTo）で届く。
//   項目が見た最新のメッセージが upTo より新しければ、解消にしない（答えた後に、また話しかけられている）。
// - 解消は Hermes と同じ（ResolveWait。キュー・スヌーズ中なら外して解消済みに置き、猶予中・確定済みなら場所を変えず、
//   どこにあっても「解消された待ち」に入れて返信を送らない）。
module ingestSlack {

  import queue.* from "./queue"
  import ingestHermes as IH from "./ingest-hermes"

  /// Slack のメッセージ（腐敗防止層が API の応答から作る。取り込む種類のメッセージだけ）。line・label・permalink は
  /// 画面に出すだけ（送り手の名前・時刻・本文、会話の名前、リンク）
  type SlackMessage = { conversation: str, ts: int, itemId: ItemId, line: MessageLine, label: str, permalink: str }

  /// Slack の知らせ（SlackSignal）
  type SlackSignal =
    // 他の人のメッセージを見た（新しい待ち、または待ちの更新）
    | MessageSeen(SlackMessage)
    // 自分が Slack で答えた（upTo の ts までのメッセージに答えた）、またはメッセージ・スレッドが消えた（upTo は十分大きい ts）
    | WaitAnswered({ conversation: str, upTo: int })
    // 認証が通らない・権限が足りない（invalid_auth・token_revoked・account_inactive・missing_scope）。理由つき
    | PollAuthFailed(AuthProblem)
    // 回数の制限（HTTP 429。Retry-After まで待つ）
    | PollRateLimited
    // つながらない（通信・Slack の障害）
    | PollUnreachable

  /// 失敗（IngestSlackError）。どれも何も保存しない
  type IngestSlackError =
    // 再認証が必要なので読まない（再接続すると SourceReconnected で、すぐ読む）
    | SlackNotConnected
    // もう項目にしたメッセージ（読む範囲の重なり、古い知らせ）
    | AlreadyCovered
    // この会話の項目は猶予中（見せたものを確定するまで変えない。猶予の後の読み取りが拾い直す）
    | SlackItemBusy
    // 答えた会話に、開いている項目がない（もう片付けた、知らない会話）
    | NoOpenSlackWait
    // 答えた後に、また他の人のメッセージがある（項目は開いたまま）
    | NewerMessageWaiting
    // 回数の制限
    | SlackRateLimited
    // つながらない
    | SlackUnreachable

  /// メッセージの会話の参照（そのメッセージを最新として見る）
  pure def refOf(m: SlackMessage): SlackThreadRef =
    { conversation: m.conversation, latest: m.ts, label: m.label, permalink: m.permalink }

  /// メッセージ → 項目（ToItem）。下書きは空、リアクションは未選択、破壊的でないスレッド。メッセージは表示に持つ
  pure def toItem(m: SlackMessage): Item = {
    id: m.itemId, source: Slack, kind: Thread, destructive: false,
    draft: DraftText(""), questions: [], answers: Map(), sourceRef: SlackThread(refOf(m)),
    skipped: false, reaction: NoReactionPicked, messages: [m.line],
  }

  /// 項目が、この Slack の会話のものか
  pure def isFor(target: Item, conversation: str): bool =
    match target.sourceRef {
      | SlackThread(r) => r.conversation == conversation
      | HermesSession(_) => false
      | OtherRef => false
    }

  /// 項目が見た最新のメッセージの ts（Slack の項目でなければ 0）
  pure def latestOf(target: Item): int =
    match target.sourceRef {
      | SlackThread(r) => r.latest
      | HermesSession(_) => 0
      | OtherRef => 0
    }

  /// 会話のカーソル（どの ts までのメッセージを項目にしたか。ないキーは 0）
  pure def coveredUpTo(db: Db, conversation: str): int =
    if (db.slackCovered.keys().contains(conversation)) db.slackCovered.get(conversation) else 0

  /// 会話の、キュー・スヌーズ中にある項目
  pure def waitingItemsFor(db: Db, conversation: str): List[Item] =
    db.queue.concat(db.snoozed.foldl([], (acc, s) => acc.append(s.item))).select(element => isFor(element, conversation))

  /// 会話の項目が猶予中か
  pure def isPendingFor(db: Db, conversation: str): bool =
    match db.pending {
      | NothingPending => false
      | GraceRunning(p) => isFor(p.item, conversation)
    }

  /// 項目が新しいメッセージを見たことにする（下書き・選んだリアクション・後回しはそのまま。メッセージの表示は足す）
  pure def withLatest(target: Item, m: SlackMessage): Item =
    { ...target, sourceRef: SlackThread(refOf(m)), messages: target.messages.append(m.line) }

  /// ステップ1: 接続しているかを確かめる（EnsureConnected）
  pure def ensureConnected(db: Db): Result[Db, IngestSlackError] =
    match db.sources.get(Slack) {
      | Connected => Ok(db)
      | NeedsReauth(_) => Err(SlackNotConnected)
    }

  /// 待ちを更新する（UpdateWait）。キュー・スヌーズ中の項目に新しいメッセージを見せ、その項目の提案を捨て
  /// （古いメッセージに向けて作った提案だから）、その項目の確認ダイアログを閉じる（見せたものが古くなったから）。
  /// 項目の場所と並びは変えない。提案を作り直すために ItemIngested を出す
  pure def updateWait(db: Db, m: SlackMessage): Saved = {
    val updated = waitingItemsFor(db, m.conversation)
    {
      db: {
        ...db,
        queue: db.queue.foldl([], (acc, element) => acc.append(if (isFor(element, m.conversation)) withLatest(element, m) else element)),
        snoozed: db.snoozed.foldl([], (acc, s) => acc.append(if (isFor(s.item, m.conversation)) { ...s, item: withLatest(s.item, m) } else s)),
        proposals: updated.foldl(db.proposals, (ps, element) => ps.put(element.id, NoProposal)),
        awaiting: match db.awaiting { | Showing(preview) => if (isFor(preview.item, m.conversation)) NoDialog else db.awaiting | NoDialog => NoDialog },
        slackCovered: db.slackCovered.put(m.conversation, m.ts),
      },
      events: updated.foldl([], (es, element) => es.append(ItemIngested(element.id))),
    }
  }

  /// メッセージを見た（AddOrUpdateWait）: もう項目にした → 捨てる。キュー・スヌーズ中に項目がある → 更新する。
  /// 猶予中 → 今は変えない。どこにもない（確定済み・解消済みだけ、または初めての会話）→ 新しい項目を足す
  pure def messageSeen(db: Db, m: SlackMessage): Result[Saved, IngestSlackError] =
    if (m.ts <= coveredUpTo(db, m.conversation)) Err(AlreadyCovered)
    else if (waitingItemsFor(db, m.conversation).length() > 0) Ok(updateWait(db, m))
    else if (isPendingFor(db, m.conversation)) Err(SlackItemBusy)
    else Ok(addIfNew({ db: { ...db, slackCovered: db.slackCovered.put(m.conversation, m.ts) }, events: [] }, toItem(m)))

  /// 自分が答えた（ResolveIfAnswered）: 会話の開いている項目（キュー・スヌーズ中・猶予中で、まだ解消していないもの）を探し、
  /// 項目が見た最新のメッセージに答えていれば解消にする
  pure def waitAnswered(db: Db, conversation: str, upTo: int): Result[Saved, IngestSlackError] = {
    val openItems = IH::itemsInPlay(db).select(element => isFor(element, conversation) and not(db.resolvedWaits.contains(element.id)))
    if (openItems.length() == 0) Err(NoOpenSlackWait)
    else if (latestOf(openItems[0]) > upTo) Err(NewerMessageWaiting)
    else Ok({ db: IH::resolveWait(db, openItems[0].id), events: [] })
  }

  /// 取り込む・Slack（IngestSlackWaits）: 接続しているか → 知らせごとに 足す・更新する・解消にする。
  /// 認証が通らなければ、接続を「再認証が必要」にして終える（成功。読み取りは止まる）
  pure def ingestSlack(db: Db, signal: SlackSignal): Result[Saved, IngestSlackError] =
    match ensureConnected(db) {
      | Err(error) => Err(error)
      | Ok(_) => match signal {
        | PollAuthFailed(problem) => Ok({ db: { ...db, sources: db.sources.set(Slack, NeedsReauth(problem)) }, events: [] })
        | PollRateLimited => Err(SlackRateLimited)
        | PollUnreachable => Err(SlackUnreachable)
        | MessageSeen(m) => messageSeen(db, m)
        | WaitAnswered(a) => waitAnswered(db, a.conversation, a.upTo)
      }
    }
}
