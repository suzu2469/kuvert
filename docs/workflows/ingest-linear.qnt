// 取り込む・Linear（IngestLinearNotifications）の形式仕様
//
// 流れの説明は ingest-linear.md。状態の遷移・守る性質・シナリオは decision-queue.qnt。
// 検査（このフォルダーで実行する）:
//   quint typecheck ingest-linear.qnt
//   quint test decision-queue.qnt
//
// 仕様に書いたこと / 書かなかったこと:
// - Linear の API を読むのは依存（FetchLinearNotifications）。答えは「読めた（カーソルより後の通知を古い順に、
//   途中を抜かさずに）」「認証が通らない」「つながらない」のどれか。読めた通知に、もう処理した通知が混じってもよい
//   （ページの重なり）。
// - 通知の番号（seq）は Linear の更新時刻と通知 ID の順を表す。カーソルは「この番号までは処理した」。
// - 通知の本文・タイトルは表示するだけで、項目の種類は通知の種類（type）だけで決める。
// - Linear には何も書かない（既読にもしない。A3）。カーソルは kuvert の中だけにある。
module ingestLinear {

  import queue.* from "./queue"

  /// Linear の通知の種類（LinearNotificationType）。検査では代表の4つ。全部の表は ingest-linear.md
  type LinearNotificationType = AssignedToYou | Mentioned | CommentOnYourIssue | Reacted

  /// Linear の通知（腐敗防止層が API の応答から作る）
  type LinearNotification = { seq: int, itemId: ItemId, notificationType: LinearNotificationType }

  /// 依存の答え: 通知を読む（FetchLinearNotifications）
  type LinearPage = Fetched(List[LinearNotification]) | Unauthorized | Unreachable

  /// 失敗（IngestLinearError）。どちらも何も保存しない（次の定期の読み取りで、もう一度読む）
  type IngestLinearError =
    // 再認証が必要なので読まない（再接続すると SourceReconnected で、すぐ読む）
    | LinearNotConnected
    // つながらない（通信・Linear の障害）
    | LinearUnreachable

  /// 通知の種類 → 項目の種類（ClassifyNotification）。取り込まない種類は「なし」
  pure def classify(t: LinearNotificationType): Set[ItemKind] =
    match t {
      | AssignedToYou => Set(Issue)
      | Mentioned => Set(Issue)
      | CommentOnYourIssue => Set(Issue)
      | Reacted => Set()
    }

  /// 通知 → 項目（ToItem）。下書きも質問もない、破壊的でない課題
  pure def toItem(n: LinearNotification, kind: ItemKind): Item = {
    id: n.itemId, source: Linear, kind: kind, destructive: false,
    draft: NoDraft, questions: [], answers: Map(), sourceRef: OtherRef, skipped: false, reaction: NoReactionPicked, messages: [],
  }

  /// ステップ1: 接続しているかを確かめる（EnsureConnected）
  pure def ensureConnected(db: Db): Result[Db, IngestLinearError] =
    match db.sources.get(Linear) {
      | Connected => Ok(db)
      | NeedsReauth(_) => Err(LinearNotConnected)
    }

  /// ステップ3: 新しい項目を足し（AddIfNew。知っている項目は足さない）、カーソルを読んだ最後の通知まで進める（AdvanceCursor）
  pure def addNotifications(db: Db, notifications: List[LinearNotification]): Saved = {
    val added = notifications.foldl({ db: db, events: [] }, (saved, n) =>
      classify(n.notificationType).fold(saved, (s, kind) => addIfNew(s, toItem(n, kind))))
    val last = notifications.foldl(db.linearCursor, (cursor, n) => if (n.seq > cursor) n.seq else cursor)
    { db: { ...added.db, linearCursor: last }, events: added.events }
  }

  /// 取り込む・Linear（IngestLinearNotifications）: 接続しているか → 読む → 新しい項目を足してカーソルを進める。
  /// 認証が通らなければ、接続を「再認証が必要」にして終える（成功。読み取りは止まる）
  pure def ingestLinear(db: Db, page: LinearPage): Result[Saved, IngestLinearError] =
    match ensureConnected(db) {
      | Err(error) => Err(error)
      | Ok(_) => match page {
        | Unreachable => Err(LinearUnreachable)
        | Unauthorized => Ok({ db: { ...db, sources: db.sources.set(Linear, NeedsReauth(TokenRejected("unauthorized"))) }, events: [] })
        | Fetched(notifications) => Ok(addNotifications(db, notifications))
      }
    }
}
