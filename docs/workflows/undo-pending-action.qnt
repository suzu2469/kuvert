// 取り消す（UndoPendingAction）の形式仕様
//
// 流れの説明は undo-pending-action.md。状態の遷移・守る性質・シナリオは decision-queue.qnt。
// 検査（このフォルダーで実行する）:
//   quint typecheck undo-pending-action.qnt
//   quint test decision-queue.qnt
//
// 仕様に書いたこと / 書かなかったこと:
// - 猶予の終わりは時刻で決める。終わりの時刻を過ぎていれば、確定の処理がまだ動いていなくても取り消せない（GraceExpired）。
//   モックはタイマーが確定を動かすまで取り消せる（最大 200ms のずれ）。時刻で決めることで合意した（合意 3）。
// - 猶予の間に Hermes 側で待ちが解消されていたら、取り消した項目はキューに戻さず、解消済みにする（もう答えられない）。
module undoPendingAction {

  import queue.* from "./queue"

  /// 失敗（UndoError）
  type UndoError =
    // 猶予中の操作がない（確定した操作は取り消せない）
    | NothingToUndo
    // 猶予の終わりを過ぎている
    | GraceExpired

  /// ステップ1: 猶予中の操作を読み込む
  pure def findPending(db: Db): Result[Pending, UndoError] =
    match db.pending {
      | NothingPending => Err(NothingToUndo)
      | GraceRunning(p) => Ok(p)
    }

  /// ステップ2: 猶予の間かを確かめる（現在時刻 < 猶予の終わり）
  pure def ensureWithinGrace(p: Pending, now: Time): Result[Pending, UndoError] =
    if (now < p.endsAt) Ok(p) else Err(GraceExpired)

  /// 取り消す（UndoPendingAction）: 猶予中の操作 → 猶予の間か → 項目を元の位置に戻し（解消済みの待ちなら解消済みへ）、
  /// 記録を取り消しにする
  pure def undoPendingAction(db: Db, now: Time): Result[Saved, UndoError] =
    match findPending(db) {
      | Err(error) => Err(error)
      | Ok(found) => match ensureWithinGrace(found, now) {
        | Err(error) => Err(error)
        | Ok(p) =>
          val resolved = db.resolvedWaits.contains(p.item.id)
          Ok({
            db: {
              ...db,
              queue: if (resolved) db.queue else insertAt(db.queue, p.index, p.item),
              dismissed: if (resolved) db.dismissed.union(Set(p.item.id)) else db.dismissed,
              pending: NothingPending,
              log: setEntryState(db.log, p.entryId, EntryUndone),
            },
            events: [],
          })
      }
    }
}
