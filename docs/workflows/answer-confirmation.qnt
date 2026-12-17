// 送る前の確認に答える（AnswerConfirmation）の形式仕様
//
// 流れの説明は answer-confirmation.md。状態の遷移・守る性質・シナリオは decision-queue.qnt。
// 検査（このフォルダーで実行する）:
//   quint typecheck answer-confirmation.qnt
//   quint test decision-queue.qnt
//
// 仕様に書いたこと / 書かなかったこと:
// - 確定する中身は、確認ダイアログで見せた中身（プレビュー）。確認の間に下書きが変わっても、今の下書きから作り直さない。
// - 猶予中に置く項目は、キューにある今の項目（取り消したら、それをキューに戻す）。
// - Hermes 側で待ちが解消されたら、取り込み（ingest-hermes.qnt）がその項目の確認ダイアログを閉じる。だから
//   「見せていた項目がもうキューにない」は、この仕様の中では起きない。
module answerConfirmation {

  import queue.* from "./queue"

  /// 入力（ConfirmationAnswer）= 確定へ進める OR やめる
  type ConfirmationAnswer = Proceed | Cancel

  /// 失敗（AnswerConfirmationError）
  type AnswerConfirmationError =
    // 確認ダイアログを開いていない
    | NoConfirmationOpen
    // 見せていた項目が、もうキューにない
    | ItemNoLongerInQueue

  /// ステップ1: 確認待ちを読み込む（FindPreview）
  pure def findPreview(db: Db): Result[Preview, AnswerConfirmationError] =
    match db.awaiting {
      | NoDialog => Err(NoConfirmationOpen)
      | Showing(preview) => Ok(preview)
    }

  /// ステップ3: 項目がまだキューにあるかを確かめる
  pure def findCurrentItem(db: Db, preview: Preview): Result[Item, AnswerConfirmationError] = {
    val index = indexOf(db.queue, preview.item.id)
    if (index < 0) Err(ItemNoLongerInQueue) else Ok(db.queue[index])
  }

  /// 送る前の確認に答える（AnswerConfirmation）
  /// やめる: 確認待ちを閉じるだけ（項目はキューに残る）
  /// 進める: 見せた中身のまま、確認済みとして猶予を始める（出どころもプレビューのまま）
  pure def answerConfirmation(db: Db, answer: ConfirmationAnswer, now: Time): Result[Saved, AnswerConfirmationError] =
    match findPreview(db) {
      | Err(error) => Err(error)
      | Ok(preview) => match answer {
        | Cancel => Ok({ db: { ...db, awaiting: NoDialog }, events: [] })
        | Proceed => match findCurrentItem(db, preview) {
          | Err(error) => Err(error)
          | Ok(current) => Ok(startGrace(
              db,
              current,
              Act({ kind: preview.kind, content: preview.content }),
              ConfirmedInDialog(preview.content),
              preview.basis,
              now,
            ))
        }
      }
    }
}
