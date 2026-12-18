// 後回しにする（SkipItem）の形式仕様
//
// 流れの説明は skip-item.md。状態の遷移・守る性質・シナリオは decision-queue.qnt。
// 検査（このフォルダーで実行する）:
//   quint typecheck skip-item.qnt
//   quint test decision-queue.qnt
//
// 仕様に書いたこと / 書かなかったこと:
// - 何もせずキューの最後へ回し、後回しの印を付ける。猶予中の操作・監査ログ・提案は変えず、イベントも出さない。
// - 表示の並び順は「表示する項目」のクエリが決める（後回しの印のない項目を先に、印のある項目は後回しにした順）。
module skipItem {

  import queue.* from "./queue"

  /// 失敗（SkipItemError）。どちらも何も保存しない
  type SkipItemError =
    // 確認ダイアログを開いている
    | SkipDialogOpen
    // 項目がキューにない
    | SkipItemNotInQueue

  /// 後回しにする（SkipItem）: 確認中でない → 項目 → キューの最後へ回し、後回しの印を付ける
  pure def skipItem(db: Db, id: ItemId): Result[Saved, SkipItemError] =
    match db.awaiting {
      | Showing(_) => Err(SkipDialogOpen)
      | NoDialog =>
        val index = indexOf(db.queue, id)
        if (index < 0) Err(SkipItemNotInQueue)
        else Ok({ db: { ...db, queue: removeAt(db.queue, index).append({ ...db.queue[index], skipped: true }) }, events: [] })
    }
}
