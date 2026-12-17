// 猶予が切れて確定する（FinalizePendingAction）の形式仕様
//
// 流れの説明は finalize-pending-action.md。状態の遷移・守る性質・シナリオは decision-queue.qnt。
// 検査（このフォルダーで実行する）:
//   quint typecheck finalize-pending-action.qnt
//   quint test decision-queue.qnt
//
// 仕様に書いたこと / 書かなかったこと:
// - 時計（タイマー）が呼ぶコマンド。呼ばれる間隔は書かない。早く呼ばれても、猶予の終わりの前なら何もしない。
// - 次の操作で猶予を始めるときにも、前の猶予中の操作をここと同じ判断（queue.qnt の finalizeCurrent）で確定する。
module finalizePendingAction {

  import queue.* from "./queue"

  /// 失敗（FinalizeError）。どちらも「まだ確定するものがない」で、何も保存しない
  type FinalizeError =
    | NothingToFinalize
    | GraceNotOver

  /// 猶予が切れて確定する（FinalizePendingAction）: 猶予中の操作 → 猶予の終わりを過ぎたか → 確定する
  pure def finalizePendingAction(db: Db, now: Time): Result[Saved, FinalizeError] =
    match db.pending {
      | NothingPending => Err(NothingToFinalize)
      | GraceRunning(p) => if (now >= p.endsAt) Ok(finalizeCurrent(db)) else Err(GraceNotOver)
    }
}
