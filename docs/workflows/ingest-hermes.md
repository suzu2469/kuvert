# 取り込む・Hermes（IngestHermesWaits）

- コンテキスト: 判断待ちキュー（Hermes の webhook とゲートウェイは腐敗防止層の向こう）
- 種類: コマンドのワークフロー（イベントで動く）
- 起動: Hermes の webhook（127.0.0.1 で受ける）、ゲートウェイからの取り直し（アプリの起動時と定期的に）
- 操作する人と権限: なし（システムが動かす）
- 形式仕様: [ingest-hermes.qnt](ingest-hermes.qnt)（ステップ）、[decision-queue.qnt](decision-queue.qnt)（状態の遷移・守る性質・シナリオ）

## 流れ

```
workflow "取り込む・Hermes" =
    入力: Hermes の知らせ（HermesSignal）= 待ちが始まった（WaitOpened）
                                        OR 待ちが解消された（WaitSettled）
                                        OR 取り直しで分かった、今開いている承認と質問（OpenWaitsListed）
    出力（成功）: 項目を取り込んだ（ItemIngested）OR 待ちを解消にした
    出力（失敗）: 知っている待ち（AlreadyKnown）OR 知らない待ちが解消された（UnknownWait）
                OR もう解消にしてある（AlreadyResolved）（どれも何も保存しない）
    保存: 新しい項目と ItemIngested、解消にした項目（まとめて）

    待ちが始まった:
        // ステップ1
        知っている待ちか（IsKnown。キュー・猶予中・確定済み・スヌーズ中・解消済み）
        知っていれば: 知っている待ちで終わる（webhook の再送・取り直しとの重なり）
        // ステップ2
        同じセッションの前の完了報告・停止を解消にする（SupersededTurns → ResolveWait）
        // ステップ3
        待ちから項目を作り（ToItem。下の表）、キューの最後に足し、ItemIngested を出す

    待ちが解消された（ターミナルで答えた、時間切れ、ゲートウェイの停止）:
        知らない待ちなら: 何もしない。もう解消にしてあれば: 何もしない
        解消にする（ResolveWait）:
            キューかスヌーズ中にあれば外して解消済みに置く。その項目の確認ダイアログを開いていれば閉じる
            猶予中・確定済みなら場所は変えない（返事を送らないための印だけ付ける）

    取り直し:
        kuvert が持っている承認・質問のうち、Hermes で開いていないもの（MissingWaits）を解消にする
        （まだ知らない待ちは、腐敗防止層が「待ちが始まった」として別に届ける）
```

## 腐敗防止層（infrastructure）がすること

- webhook: 署名（`X-Hermes-Signature-256`）を確かめ、`timestamp` が 5 分以上ずれたものと、処理済みの `delivery_id` を捨てる。署名が合わなければ 401、処理しきれなければ 503 を返す。受け取るイベントは `on_session_prompt`、`on_session_prompt_settled`、`on_session_end`、`post_llm_call`、`api_request_error` だけ。
- 取り直し: 起動時と定期的に `session.active_list` → 待っている会話ごとに `session.resume`（`prompts[]` が承認、`open_requests[]` が質問）。見つけた待ちを「待ちが始まった」として、そのあと開いている承認・質問の一覧を「取り直し」として届ける。
- 項目の ID は待ちの ID から決める（承認と質問は `prompt_id`、完了報告と停止はセッション ID とそのターンの印）。同じ待ちは、webhook でも取り直しでも同じ項目の ID になる。
- 返事に要るもの（セッション ID、`prompt_id`、`execution_generation`、質問の `qid`、会話の作業ディレクトリ）は、項目のソースの参照（SourceRef）に入れる。

## Hermes の待ち → 項目の種類と選べる操作

| 待ち | 届くもの | 項目の種類 | 選べる操作 | 返事（各サービスに反映する） |
|---|---|---|---|---|
| 権限の承認・拒否 | `on_session_prompt`（`kind: approval`）、`prompts[]` | 許可の要求（Permission。いつも破壊的） | 許可（once）、拒否（deny）、このセッションでは常に許可（session）、スヌーズ | `approval.respond` |
| 質問への回答 | `on_session_prompt`（`kind: clarify`）、`open_requests[]` | エージェントの質問（Clarify） | 回答、スヌーズ | `clarify.lock`（質問ごと） |
| 完了報告と次の指示 | `on_session_end`（`completed: true`）。本文は直前の `post_llm_call` | エージェントの完了報告（TurnEnded） | 次の指示、完了（何も送らない）、スヌーズ | `prompt.submit` |
| 停止・エラー | `on_session_end`（`interrupted: true`）、`api_request_error` | エージェントの停止・エラー（AgentStopped） | 次の指示、完了（何も送らない）、スヌーズ | `prompt.submit` |
| 別の場所で答えられた | `on_session_prompt_settled` | （項目を解消にする） | — | — |

`always`（以後ずっと許可）は出さない（合意 B2）。`sudo` と `secret` の入力要求は出さない（合意 B1）。

## データ

```
data Hermes の待ち（HermesWait） = 項目 ID AND セッション AND 待ちの種類
data 待ちの種類（HermesWaitKind） = 権限の承認 OR 質問（質問のリスト）OR 完了報告 OR 停止・エラー
data 解消された待ち（resolvedWaits） = Hermes 側で解消された待ち。返事を送らない
data 解消済み（dismissed） = 解消された待ちのうち、キュー・スヌーズ中から外した項目（項目の5つ目の場所）
```

状態の流れ: 待ち → キュー → …（いつもの流れ）。途中で解消されたら: キュー・スヌーズ中 → 解消済み、猶予中・確定済み → そのまま（返事は送らない）

## イベントのつながり

- 前: Hermes の webhook、取り直しの時計
- 後: ItemIngested → 提案を作る（[propose-action.md](propose-action.md)）

## 決めたこと・未決事項

- Hermes の承認（Dangerous Command）は、すべて破壊的として扱う。コマンドの中身は信頼できない文なので、中身を見て決めない。だから許可・常に許可はいつも確認ダイアログを通る（合意 B13）。
- 同じ待ちを二度足さない（合意 7。解消済みも含めて5か所を見る）。webhook の再送、取り直しとの重なり、順番の入れ替わりがあっても二重にならない。
- 解消された待ち: キュー・スヌーズ中なら外す（解消済み）。確認ダイアログで見せていれば閉じる。猶予中・確定済みなら場所は変えず、返事を送らない。猶予中に取り消したら、キューに戻さず解消済みにする（[undo-pending-action.md](undo-pending-action.md)）。猶予中のスヌーズが確定したら、スヌーズ中ではなく解消済みにする（検査で見つけた。[finalize-pending-action.md](finalize-pending-action.md)）。
- 完了報告・停止は、同じセッションで新しい待ち（次のターンの承認・質問・完了・停止）が届いたら解消にする。ターミナルで次の指示を出した、を kuvert はこれで知る。まだ送っていない kuvert からの次の指示も送らない。
- 取り直しで開いていなかった承認・質問は解消にする（kuvert が止まっていた間に、ターミナルで答えられた・時間切れになった）。取り直しの一覧を取った後に webhook で届いた待ちを消さないよう、腐敗防止層はその待ちを一覧に足して渡す（仕様では一覧と解消を1回の遷移で書いたので、この競合は起きない）。
- kuvert が閉じている間に終わったターンとエラーは拾えない（webhook は再送されない）。プラグインは入れない（合意 B5）。
