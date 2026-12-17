# 判断待ちキュー（DecisionQueue）のワークフロー

kuvert のドメインのワークフローの文書と形式仕様（Quint）です。型や実装より先に書き、operator と合意してから Rust で書きます。
書き方は sstack の `references/workflow-document.md` と `references/formal-spec.md` に従います（TypeScript 版の、言語に依らない部分）。振る舞いの基準は `design/app.js`（モック）で、製品の要求と違うところは各文書の「決めたこと・未決事項」に書きました。

| ワークフロー | 種類 | 起動 | 文書 | 形式仕様 |
|---|---|---|---|---|
| 操作を選ぶ（ChooseAction） | コマンド | 操作のボタン・キー | [choose-action.md](choose-action.md) | [choose-action.qnt](choose-action.qnt) |
| 送る前の確認に答える（AnswerConfirmation） | コマンド | 確認ダイアログ | [answer-confirmation.md](answer-confirmation.md) | [answer-confirmation.qnt](answer-confirmation.qnt) |
| スヌーズする（SnoozeItem） | コマンド | スヌーズのメニュー | [snooze-item.md](snooze-item.md) | [snooze-item.qnt](snooze-item.qnt) |
| 取り消す（UndoPendingAction） | コマンド | トースト・Z | [undo-pending-action.md](undo-pending-action.md) | [undo-pending-action.qnt](undo-pending-action.qnt) |
| 猶予が切れて確定する（FinalizePendingAction） | コマンド | 時計 | [finalize-pending-action.md](finalize-pending-action.md) | [finalize-pending-action.qnt](finalize-pending-action.qnt) |
| スヌーズが明ける（WakeSnoozedItems） | コマンド | 時計 | [wake-snoozed-items.md](wake-snoozed-items.md) | [wake-snoozed-items.qnt](wake-snoozed-items.qnt) |
| ソースに再接続する（ReconnectSource） | コマンド | バナー・設定 | [reconnect-source.md](reconnect-source.md) | [reconnect-source.qnt](reconnect-source.qnt) |
| 流入を集計する（SummarizeInflow） | クエリ | 流入の画面 | [summarize-inflow.md](summarize-inflow.md) | [summarize-inflow.qnt](summarize-inflow.qnt) |
| 各サービスに反映する（ApplyToSource） | コマンド | ActionFinalized | [apply-to-source.md](apply-to-source.md) | 未決（今回は外部へ送らない） |

共通のデータと判断（確認の決まり、猶予を始める、確定する）は [queue.qnt](queue.qnt)。7つのコマンドは同じ状態（キュー・確認待ち・猶予中・確定済み・スヌーズ中・監査ログ）を変えるので、状態の遷移、ワークフローをまたいで守る性質、シナリオは [decision-queue.qnt](decision-queue.qnt) にまとめました。

## ワークフローにしないもの（ルール11）

- **表示する項目（VisibleItems）**: 見てよいものを絞り込んで並べるだけの薄いクエリ。キューの項目を読む関数を受け取る domain の小さな関数にする。
  - ソースで絞る（すべて、または1つ）。
  - 検索語を、タイトル・参照・相手・理由に含むか（大文字と小文字を区別しない）。通知の本文は検索しない（信頼できない入力を判断に使わない。モックと同じ）。
  - 並び順: 新しい順、古い順、ソース順（GitHub, Gmail, Slack, Linear, Claude Code, Hermes。同じソースの中は新しい順）、そして既定の「Hermes の待ちを先に、あとは届いた順」（合意 4）。
  - 選んでいる項目は、表示している項目の中だけ。
- **下書きを直す・質問に答えを入れる・設定を変える**: 確定まで外に何も出ない入力の保持で、ルールがない。形式仕様では世界の変化として書いた（確認ダイアログを開いている間の編集も含む）。
- **開く**: 元のページを開くだけで、キューを変えない。

## イベントのつながり

```mermaid
flowchart LR
  UI["画面の操作"] --> Choose["操作を選ぶ"]
  UI --> Snooze["スヌーズする"]
  UI --> Answer["送る前の確認に答える"]
  UI --> Undo["取り消す"]
  UI --> Reconnect["ソースに再接続する"]
  Choose -- 確認が要る --> Answer
  Choose -- 確認が要らない --> Grace(("猶予中"))
  Answer -- 進める --> Grace
  Snooze --> Grace
  Undo -- 猶予の間だけ --> Queue(("キュー"))
  Clock["時計"] --> Finalize["猶予が切れて確定する"]
  Clock --> Wake["スヌーズが明ける"]
  Grace --> Finalize
  Finalize -- ActionFinalized --> Apply["各サービスに反映する（未決）"]
  Choose -- "ActionFinalized（前の猶予中の操作）" --> Apply
  Wake --> Queue
  Reconnect -- SourceReconnected --> Ingest["取り込み（範囲の外）"]
```

ActionFinalized は、監査ログの「確定」と同じトランザクションでアウトボックスに記録し、コミットの後に各サービスに反映する、へ届く（ルール15）。今回のアプリはサンプルで動き、反映は動かさない。

## 状態の流れ

```
項目:   キュー → （確認待ち。項目はキューに残る）→ 猶予中 → 確定済み
                                                  ↘ スヌーズなら スヌーズ中 → キュー
                                       猶予中 → 取り消し → キュー（元の位置）
返信:   未確認の下書き → プレビュー（確認ダイアログ）→ 確認済みの操作 → 猶予中の操作 → 確定した操作 OR 取り消した操作
監査ログの記録: 猶予中 → 確定 OR 取り消し（一度決まったら変わらない）。外部への反映は「まだ」のまま
```

## 形式仕様の検査

各 `.qnt` の先頭のコメントに、検査のコマンドがあります。このフォルダーで実行します（Node.js が要ります）。

```
npx @informalsystems/quint@0.35.0 test decision-queue.qnt
npx @informalsystems/quint@0.35.0 run decision-queue.qnt --max-steps=30 --max-samples=20000
npx @informalsystems/quint@0.35.0 test summarize-inflow.qnt
npx @informalsystems/quint@0.35.0 run summarize-inflow.qnt --max-steps=30 --max-samples=20000
```

全部の検査と、守る性質を1つずつわざと壊して違反が出ることの確認は、リポジトリのルートで `python scripts/check-specs.py`（最後の行が `ALL CHECKS PASSED`）。CI の `specs` ジョブも同じものを流す。

## 合意したこと（2026-12-17）

operator と次のとおり合意した（すべておすすめの案）。仕様と各文書の「決めたこと」はこれに合わせてある。

1. 相手に届く操作（返信・リアクション・承認・マージ）は、設定に関係なくいつも確認する。設定の「返信とメール」「承認とマージ」は置かない。
2. 次の操作を始めたら、前の猶予中の操作はその場で確定する（猶予中は高々1つ）。
3. 猶予の終わりは時刻で判定し、過ぎたら確定の処理が動く前でも取り消せない。
4. 既定の並び順は「Hermes の待ちを先に、あとは届いた順」。新しい順・古い順・ソース別は選択肢として残す。
5. 流入が0件のとき、割合は「—」と表示する。
6. 20:00 を過ぎたら、スヌーズの選択肢から「今夜」を外す。
7. 取り込みは、キュー・猶予中・確定済み・スヌーズ中のどこかにある項目を足し直さない（取り込みの仕様で決める）。
8. 「各サービスに反映する」の仕様は、外部へ送る段階で別に合意する。

## 実装のときに直したこと

Rust で書いたときに分かったことで、仕様と文書を先に直して検査を通し直した。判断と守る性質は変えていない。

- 監査ログの記録に、猶予を始めた時刻（`at`）を足した。監査ログの画面の「時刻」に要る。
- スヌーズの操作（`SnoozeUntil`）に、選んだ選択肢を足した。監査ログに「スヌーズ（明日の朝）」と出すため。
- 確認済みの返信（`ConfirmedReply`）を、確認済みの操作（`ConfirmedAction`）と呼ぶことにした。承認・マージ・許可も同じ段階を通るため。

## Rust への対応（合意の後に書く人へ）

| sstack | Rust |
|---|---|
| 制約付きの単純型 | newtype とスマートコンストラクタ。フィールドは非公開で、`parse` / `TryFrom` だけが作る（`ItemId`、`ReplyText`（空・空白だけを拒む）、`Percent`（0〜100））。値の決まった選択（取り消しの猶予 5・10・30 秒）は enum |
| 選択肢（OR） | enum。`match` は `_` を書かずに全部の場合を並べる（`clippy::wildcard_enum_match_arm` を deny） |
| ライフサイクル | 段階ごとの型。`UnconfirmedDraft` → `Preview` → `ConfirmedAction` → `PendingAction` → `FinalizedAction` / `UndoneAction`。遷移は前の段階の値を消費する関数（`fn confirm(preview: Preview) -> ConfirmedAction`）にし、確認済みの操作は `Preview` からしか作れない（合意の時点では `ConfirmedReply`。承認・マージ・許可も同じ段階を通るので、実装のときに名前を直した） |
| エラー | ワークフローごとに `Result<_, ChooseActionError>` などのエラーの enum。ドメインで `panic!`・`unwrap`・`expect` を使わない |
| I/O は依存 | 現在時刻（`Clock`）、スヌーズの時刻（`ResolveSnoozeTime`）、再認証（`Reauthenticate`）、読み込みと保存は、ワークフローに引数で渡す（trait か関数）。ドメインのクレートは時計・HTTP・SQLite・GPUI に依存しない |
| 境界の DTO | サンプルの JSON（`sample-data.js` の形）は infrastructure の serde の構造体。DTO → 未検証 → 検証済みのドメイン型（`TryFrom`）。ドメイン型に `Deserialize` を付けない |
| 信頼できない入力 | 通知の本文は `UntrustedText` で包み、表示するときだけ取り出す。どの判断の関数も引数に取らない |
| ワークフロー | 読み込み → 判断（純粋関数）→ 保存。保存は「状態とイベントをまとめて」1つの関数（1トランザクション） |
