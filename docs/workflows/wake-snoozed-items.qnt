// スヌーズが明ける（WakeSnoozedItems）の形式仕様
//
// 流れの説明は wake-snoozed-items.md。状態の遷移・守る性質・シナリオは decision-queue.qnt。
// 検査（このフォルダーで実行する）:
//   quint typecheck wake-snoozed-items.qnt
//   quint test decision-queue.qnt
//
// 仕様に書いたこと / 書かなかったこと:
// - 時計（タイマー）が呼ぶコマンド。戻す項目がなければ、何も変えずに成功する（失敗はない）。
// - 戻した項目はキューの最後に足す。表示の順番は「表示する項目」のクエリが決める。
module wakeSnoozedItems {

  import queue.* from "./queue"

  /// スヌーズが明ける（WakeSnoozedItems）: 時刻が来たスヌーズ中の項目を、キューに戻す
  pure def wakeSnoozedItems(db: Db, now: Time): Saved = {
    val due = db.snoozed.select(s => s.until <= now)
    val rest = db.snoozed.select(s => s.until > now)
    {
      db: { ...db, queue: due.foldl(db.queue, (q, s) => q.append(s.item)), snoozed: rest },
      events: [],
    }
  }
}
