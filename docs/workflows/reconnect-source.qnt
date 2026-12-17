// ソースに再接続する（ReconnectSource）の形式仕様
//
// 流れの説明は reconnect-source.md。状態の遷移・守る性質・シナリオは decision-queue.qnt。
// 検査（このフォルダーで実行する）:
//   quint typecheck reconnect-source.qnt
//   quint test decision-queue.qnt
//
// 仕様に書いたこと / 書かなかったこと:
// - 再認証（OAuth、API キーの入れ直し、キーチェーン）は依存（Reauthenticate）。答えは「通った / 通らなかった」だけ。
// - 再接続しても、キューの項目は変えない。取り込みを再開するのは SourceReconnected を受けた取り込み（範囲の外）。
module reconnectSource {

  import queue.* from "./queue"

  /// 依存の答え: 再認証する（Reauthenticate）
  type ReauthResult = ReauthSucceeded | ReauthRejected

  /// 失敗（ReconnectError）
  type ReconnectError =
    // もう接続している
    | AlreadyConnected
    // 再認証が通らなかった
    | ReauthFailed

  /// ステップ1: 接続の状態を読み込み、再認証が必要かを確かめる
  pure def ensureNeedsReauth(db: Db, source: Source): Result[Source, ReconnectError] =
    match db.sources.get(source) {
      | Connected => Err(AlreadyConnected)
      | NeedsReauth => Ok(source)
    }

  /// ソースに再接続する（ReconnectSource）: 再認証が必要か → 再認証する → 接続済みとして保存し、SourceReconnected を出す
  pure def reconnectSource(db: Db, source: Source, reauth: ReauthResult): Result[Saved, ReconnectError] =
    match ensureNeedsReauth(db, source) {
      | Err(error) => Err(error)
      | Ok(_) => match reauth {
        | ReauthRejected => Err(ReauthFailed)
        | ReauthSucceeded => Ok({
            db: { ...db, sources: db.sources.set(source, Connected) },
            events: [SourceReconnected(source)],
          })
      }
    }
}
