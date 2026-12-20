// ソースに再接続する（ReconnectSource）の形式仕様
//
// 流れの説明は reconnect-source.md。状態の遷移・守る性質・シナリオは decision-queue.qnt。
// 検査（このフォルダーで実行する）:
//   quint typecheck reconnect-source.qnt
//   quint test decision-queue.qnt
//
// 仕様に書いたこと / 書かなかったこと:
// - 再認証（OAuth、API キーの入れ直し、キーチェーン）は依存（Reauthenticate）。答えは「通った / 通らなかった」と、
//   Slack なら「貼ったトークンの持ち主」（auth.test のワークスペースとユーザー）。Slack は、前と同じ持ち主のときだけ通す
//   （別の人として返信しないため。合意 C8）。初めてなら持ち主を覚える。
// - 再接続しても、キューの項目は変えない。取り込みを再開するのは SourceReconnected を受けた取り込み（範囲の外）。
module reconnectSource {

  import queue.* from "./queue"

  /// 依存の答え: 再認証する（Reauthenticate）= 通った（Linear・Hermes）OR 通らなかった
  ///   OR Slack のトークンが通った（その持ち主）
  type ReauthResult = ReauthSucceeded | ReauthRejected | SlackTokenOf(SlackAccount)

  /// 失敗（ReconnectError）
  type ReconnectError =
    // もう接続している
    | AlreadyConnected
    // 再認証が通らなかった
    | ReauthFailed
    // Slack: 貼ったトークンが、前と別のワークスペース・ユーザーのもの
    | DifferentSlackAccount

  /// ステップ1: 接続の状態を読み込み、再認証が必要かを確かめる
  pure def ensureNeedsReauth(db: Db, source: Source): Result[Source, ReconnectError] =
    match db.sources.get(source) {
      | Connected => Err(AlreadyConnected)
      | NeedsReauth(_) => Ok(source)
    }

  /// ステップ2: 再認証の答えを確かめる（CheckReauth）。通らなければ失敗。Slack は持ち主のあるトークンだけで、
  /// 前と同じ持ち主のときだけ通す。初めてなら持ち主を覚える。答えは、保存する Slack の接続先
  pure def checkReauth(db: Db, source: Source, reauth: ReauthResult): Result[SlackAccountState, ReconnectError] =
    match reauth {
      | ReauthRejected => Err(ReauthFailed)
      | ReauthSucceeded => if (source == Slack) Err(ReauthFailed) else Ok(db.slackAccount)
      | SlackTokenOf(owner) =>
        if (source != Slack) Err(ReauthFailed)
        else match db.slackAccount {
          | NoSlackAccount => Ok(ConnectedAs(owner))
          | ConnectedAs(account) => if (account == owner) Ok(db.slackAccount) else Err(DifferentSlackAccount)
        }
    }

  /// ソースに再接続する（ReconnectSource）: 再認証が必要か → 再認証の答え（Slack は同じ持ち主か）→ 接続済みとして保存し、
  /// SourceReconnected を出す
  pure def reconnectSource(db: Db, source: Source, reauth: ReauthResult): Result[Saved, ReconnectError] =
    match ensureNeedsReauth(db, source) {
      | Err(error) => Err(error)
      | Ok(_) => match checkReauth(db, source, reauth) {
        | Err(error) => Err(error)
        | Ok(account) => Ok({
            db: { ...db, sources: db.sources.set(source, Connected), slackAccount: account },
            events: [SourceReconnected(source)],
          })
      }
    }
}
