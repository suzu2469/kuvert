// スヌーズする（SnoozeItem）の形式仕様
//
// 流れの説明は snooze-item.md。状態の遷移・守る性質・シナリオは decision-queue.qnt。
// 検査（このフォルダーで実行する）:
//   quint typecheck snooze-item.qnt
//   quint test decision-queue.qnt
//
// 仕様に書いたこと / 書かなかったこと:
// - 「今夜」「明日の朝」「来週」を時刻にするのは依存（ResolveSnoozeTime。暦とタイムゾーンを知っている）。
//   検査では現在時刻からの秒数で答える（SNOOZE_OFFSETS）。答えは現在時刻より後、が前提。
// - スヌーズは時刻を選ぶこと自体が明示の判断なので、送る前の確認は出さない（モックと同じ）。取り消しの猶予は通す。
// - スヌーズは手で選ぶ（AI はスヌーズを提案しない。提案は項目の種類の表の操作だけ）。
module snoozeItem {

  import queue.* from "./queue"

  /// 入力（SnoozeItemCommand）= 項目 AND スヌーズの選択肢
  type SnoozeItemCommand = { itemId: ItemId, option: SnoozeOption }

  /// 失敗（SnoozeItemError）
  type SnoozeItemError =
    // 確認ダイアログを開いている
    | DialogIsOpen
    // 項目がキューにない
    | NotInQueue
    // スヌーズできない種類（束ねたお知らせ）
    | NotSnoozable

  /// 依存: スヌーズの時刻を求める（ResolveSnoozeTime）
  type ResolveSnoozeTime = (SnoozeOption, Time) => Time

  /// ステップ1: 確認中でないかを確かめる
  pure def ensureNoDialog(db: Db): Result[Db, SnoozeItemError] =
    match db.awaiting {
      | NoDialog => Ok(db)
      | Showing(_) => Err(DialogIsOpen)
    }

  /// ステップ2: 項目を読み込む（FindItem）
  pure def findItem(db: Db, id: ItemId): Result[Item, SnoozeItemError] = {
    val index = indexOf(db.queue, id)
    if (index < 0) Err(NotInQueue) else Ok(db.queue[index])
  }

  /// ステップ3: スヌーズできる種類かを確かめる
  pure def ensureSnoozable(target: Item): Result[Item, SnoozeItemError] =
    if (isSnoozable(target.kind)) Ok(target) else Err(NotSnoozable)

  /// スヌーズする（SnoozeItem）: 確認中でない → 項目 → スヌーズできるか → 時刻を求める → 猶予を始める（確認なし）
  pure def snoozeItem(db: Db, command: SnoozeItemCommand, now: Time, resolve: ResolveSnoozeTime): Result[Saved, SnoozeItemError] =
    match ensureNoDialog(db) {
      | Err(error) => Err(error)
      | Ok(_) => match findItem(db, command.itemId) {
        | Err(error) => Err(error)
        | Ok(found) => match ensureSnoozable(found) {
          | Err(error) => Err(error)
          | Ok(target) => Ok(startGrace(db, target, SnoozeUntil({ option: command.option, until: resolve(command.option, now) }), NoDialogNeeded, ByHand, now))
        }
      }
    }
}
