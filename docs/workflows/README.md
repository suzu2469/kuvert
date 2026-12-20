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
| 取り込む・Linear（IngestLinearNotifications） | コマンド | 時計（60 秒）・SourceReconnected | [ingest-linear.md](ingest-linear.md) | [ingest-linear.qnt](ingest-linear.qnt) |
| 取り込む・Hermes（IngestHermesWaits） | コマンド | webhook・取り直し | [ingest-hermes.md](ingest-hermes.md) | [ingest-hermes.qnt](ingest-hermes.qnt) |
| 取り込む・Slack（IngestSlackWaits。3 回目） | コマンド | 時計（60 秒）・SourceReconnected | [ingest-slack.md](ingest-slack.md) | [ingest-slack.qnt](ingest-slack.qnt) |
| 提案を作る（ProposeAction） | コマンド | ItemIngested・起動・「もう一度」 | [propose-action.md](propose-action.md) | [propose-action.qnt](propose-action.qnt) |
| 提案を作り直す（RemakeProposal） | コマンド | 直しの文章を送る | [remake-proposal.md](remake-proposal.md) | [remake-proposal.qnt](remake-proposal.qnt) |
| 提案を承認する（AcceptProposal） | コマンド | 提案の承認ボタン | [accept-proposal.md](accept-proposal.md) | [accept-proposal.qnt](accept-proposal.qnt) |
| 後回しにする（SkipItem） | コマンド | 後回しのボタン | [skip-item.md](skip-item.md) | [skip-item.qnt](skip-item.qnt) |
| 各サービスに反映する（ApplyToSource。Hermes への返事と、Slack への返信・リアクション） | コマンド | ActionFinalized・再試行 | [apply-to-source.md](apply-to-source.md) | [apply-to-source.qnt](apply-to-source.qnt) |

共通のデータと判断（項目の種類の表、確認の決まり、中身が操作に合うか、項目を足す、猶予を始める、確定する）は [queue.qnt](queue.qnt)。どのワークフローも同じ状態（キュー・確認待ち・猶予中・確定済み・スヌーズ中・解消済み・提案・カーソル・監査ログ）を変えるので、状態の遷移、外の世界（Linear・Hermes・Slack・Claude）、ワークフローをまたいで守る性質、シナリオは [decision-queue.qnt](decision-queue.qnt) にまとめました。

## ワークフローにしないもの（ルール11）

- **表示する項目（VisibleItems）**: 見てよいものを絞り込んで並べるだけの薄いクエリ。キューの項目を読む関数を受け取る domain の小さな関数にする。
  - ソースで絞る（すべて、または1つ）。
  - 検索語を、タイトル・参照・相手・理由に含むか（大文字と小文字を区別しない）。通知の本文は検索しない（信頼できない入力を判断に使わない。モックと同じ）。
  - 並び順: 新しい順、古い順、ソース順（GitHub, Gmail, Slack, Linear, Claude Code, Hermes。同じソースの中は新しい順）、そして既定の「Hermes の待ちを先に、あとは届いた順」（合意 4）。既定の並び順では、後回しにした項目を最後に、後回しにした順に並べる（合意 B9）。
  - 選んでいる項目は、表示している項目の中だけ。
- **下書きを直す・質問に答えを入れる・設定を変える**: 確定まで外に何も出ない入力の保持で、ルールがない。形式仕様では世界の変化として書いた（確認ダイアログを開いている間の編集も含む）。
- **提案を作るモデルを選ぶ（設定）**: 値の制約だけ。モデル（ModelId）は空でない文字列の単純型で、既定は `claude-opus-5-5`（A2）。変えても、作ってある提案は作り直さない。Claude と Linear の API キーは資格情報ストアに置く（A4。設定の画面で入れる。ワークフローではない）。
- **開く・提案の下書きを写す**: 元のページを開く、クリップボードに写すだけで、キューを変えない。
- **リアクションの絵文字を選ぶ**（3 回目）: 下書きと同じ、確定まで外に何も出ない入力（ReactionPick）。選べる絵文字の集合に入っているかは、操作を選ぶ（BuildContent）が確かめる。
- **Slack に接続する（トークンを貼る）**（3 回目）: 設定の画面で、自分の Slack アプリのユーザートークンを資格情報ストアに置く。`auth.test` で確かめ、ワークスペースとユーザーの ID を覚える（再認証は「ソースに再接続する」）。何日前から読むか、読む間隔は infrastructure の設定。
- **Slack の読み取りと、送り直しの時計**（3 回目）: どの API をどの順で読むか、`Retry-After` まで待つ、時間切れから 30 秒待って確かめる、は infrastructure の決まり。ドメインに届くのは知らせ（SlackSignal）と答え（SlackAnswer・SlackCheck）だけ。

## イベントのつながり

```mermaid
flowchart LR
  Linear["Linear（読むだけ）"] --> IngestL["取り込む・Linear"]
  HermesW["Hermes の webhook・取り直し"] --> IngestH["取り込む・Hermes"]
  SlackR["Slack（ユーザートークンで読む）"] --> IngestS["取り込む・Slack"]
  Clock["時計"] --> IngestL
  Clock --> IngestS
  IngestL -- ItemIngested --> Propose["提案を作る（Claude）"]
  IngestH -- ItemIngested --> Propose
  IngestS -- "ItemIngested（更新でも）" --> Propose
  UI["画面の操作"] --> Remake["提案を作り直す"]
  UI --> Accept["提案を承認する"]
  UI --> Choose["操作を選ぶ"]
  UI --> Skip["後回しにする"]
  UI --> Snooze["スヌーズする"]
  UI --> Answer["送る前の確認に答える"]
  UI --> Undo["取り消す"]
  UI --> Reconnect["ソースに再接続する"]
  Accept -- 確認が要る --> Answer
  Choose -- 確認が要る --> Answer
  Accept -- 確認が要らない --> Grace(("猶予中"))
  Choose -- 確認が要らない --> Grace
  Answer -- 進める --> Grace
  Snooze --> Grace
  Undo -- 猶予の間だけ --> Queue(("キュー"))
  Clock --> Finalize["猶予が切れて確定する"]
  Clock --> Wake["スヌーズが明ける"]
  Grace --> Finalize
  Finalize -- ActionFinalized --> Apply["各サービスに反映する（Hermes への返事、Slack への返信・リアクション）"]
  Choose -- "ActionFinalized（前の猶予中の操作）" --> Apply
  UI -- 再試行 --> Apply
  Apply --> HermesG["Hermes のゲートウェイ"]
  Apply --> SlackW["Slack（chat.postMessage・reactions.add）"]
  Wake --> Queue
  Reconnect -- SourceReconnected --> IngestL
  Reconnect -- SourceReconnected --> IngestS
```

ActionFinalized は、監査ログの「確定」と同じトランザクションでアウトボックスに記録し、コミットの後に各サービスに反映する、へ届く（ルール15。少なくとも1回）。ItemIngested も、項目と同じトランザクションで記録する。外部へ送るのは Hermes への返事と、Slack への返信・リアクションだけ（A3 と 3 回目）。

## 状態の流れ

```
項目:   （取り込み）→ キュー → （確認待ち。項目はキューに残る）→ 猶予中 → 確定済み
                       ↘ 後回し（キューの最後へ）      ↘ スヌーズなら スヌーズ中 → キュー
                                              猶予中 → 取り消し → キュー（元の位置）
        Hermes 側で解消: キュー・スヌーズ中 → 解消済み。猶予中・確定済みは場所を変えず、返事を送らない
        Slack: 同じ会話の新しいメッセージ → 同じ項目を更新（キュー・スヌーズ中）。猶予中は変えない。確定済み・解消済みなら新しい項目
               Slack で答えた: キュー・スヌーズ中 → 解消済み。猶予中は場所を変えず、返信を送らない
提案:   まだない → 提案がある OR 作れなかった。作れなかった →（もう一度）→ …。提案がある →（作り直す）→ 提案がある
返信:   未確認の下書き（または提案）→ プレビュー（確認ダイアログ）→ 確認済みの操作 → 猶予中の操作 → 確定した操作 OR 取り消した操作
監査ログの記録: 猶予中 → 確定 OR 取り消し（一度決まったら変わらない）
外部への反映:   まだ → 届いた OR 答えられなかった OR 送れなかった（→ 再試行）。Hermes・Slack 以外・スヌーズ・完了は「まだ」のまま（反映しない）
                Slack: まだ・送れなかった →（送る前の記録）→ 届いたか分からない → 届いた OR 送れなかった OR 答えられなかった
                       届いたか分からない →（確かめる）→ 届いた OR 送れなかった
```

## 形式仕様の検査

各 `.qnt` の先頭のコメントに、検査のコマンドがあります。このフォルダーで実行します（Node.js が要ります）。

```
npx @informalsystems/quint@0.35.0 test decision-queue.qnt
npx @informalsystems/quint@0.35.0 run decision-queue.qnt --max-steps=45 --max-samples=50000
npx @informalsystems/quint@0.35.0 test summarize-inflow.qnt
npx @informalsystems/quint@0.35.0 run summarize-inflow.qnt --max-steps=30 --max-samples=20000
```

全部の検査と、守る性質を1つずつわざと壊して違反が出ることの確認は、リポジトリのルートで `python scripts/check-specs.py`（最後の行が `ALL CHECKS PASSED`）。CI の `specs` ジョブも同じものを流す。スクリプトは、どれかの observation に1件も届かなかったとき、どれかの `run` が通ったと報告されなかったときも失敗にする。

3 回目で Slack の組（取り込みと送信）を足した。`step` の 10 回に 3 回が Slack の組になるので、合意済みの組が前と同じ数だけ動くよう、decision-queue.qnt は 1 回の実行を 45 歩、標本を 50000 にした（いちばん少ない observation でも 10 件前後に届く）。

## 合意したこと（2026-12-17）

operator と次のとおり合意した（すべておすすめの案）。仕様と各文書の「決めたこと」はこれに合わせてある。

1. 相手に届く操作（返信・リアクション・承認・マージ）は、設定に関係なくいつも確認する。設定の「返信とメール」「承認とマージ」は置かない。
2. 次の操作を始めたら、前の猶予中の操作はその場で確定する（猶予中は高々1つ）。
3. 猶予の終わりは時刻で判定し、過ぎたら確定の処理が動く前でも取り消せない。
4. 既定の並び順は「Hermes の待ちを先に、あとは届いた順」。新しい順・古い順・ソース別は選択肢として残す。
5. 流入が0件のとき、割合は「—」と表示する。
6. 20:00 を過ぎたら、スヌーズの選択肢から「今夜」を外す。
7. 取り込みは、キュー・猶予中・確定済み・スヌーズ中のどこかにある項目を足し直さない（取り込みの仕様で決める）。→ 今回の案: [ingest-linear.md](ingest-linear.md)、[ingest-hermes.md](ingest-hermes.md)。5つ目の場所「解消済み」を足した。
8. 「各サービスに反映する」の仕様は、外部へ送る段階で別に合意する。→ 今回の案: [apply-to-source.md](apply-to-source.md)（Hermes への返事だけ）。

## 合意したこと（2026-12-17、2 回目: 取り込み・提案・Hermes への返事）

operator と次のとおり合意した（すべておすすめの案）。各文書の「合意 BN」はこれを指す。

- B1. Hermes の完了報告と停止・エラーは毎回出し、同じセッションで次の待ちが来たら前の完了報告・停止を解消にする。`sudo` と `secret` の入力要求は出さない。
- B2. Hermes の承認の選択肢は once・deny・session の 3 つ。`always` は出さず、ターミナルに任せる。
- B3. 対応する Hermes の最低の版は v1.0.0。それより前の版では、接続の設定に「v1.0.0 以上が必要」と出す。
- B4. 項目の見出しは「Hermes が実行の許可を求めています」「Hermes が質問しています（N 件）」「Hermes の作業が終わりました」「Hermes が止まりました」。コマンドの中身は信頼できない文として詳細に出す。
- B5. kuvert を閉じている間に終わったターンとエラーは拾わない（webhook と取り直しのまま。プラグインは入れない）。
- B6. Linear の項目を承認したら、ローカルで片付けるだけ。提案に「Linear でやること」（コメントの下書き、状態の案）を付け、「写して Linear で開く」ボタンを置く（キューは変えない）。
- B7. 取り込む Linear の通知は、担当・メンション・自分の課題へのコメント・期限・ブロックの 5 種類。状態の変更・リアクション・購読は取り込まない。
- B8. Hermes に送れなかったら、5 秒後に自動で 1 回だけ送り直す。それでも届かなければ「送れなかった」と再試行ボタンを出す。
- B9. 後回しにした項目は、Hermes の待ちでも最後に並べる（合意 4 の既定の並びに足す）。
- B10. 課題の「状態の変更」は、操作の表からも型からも外す。Linear に書く段階で戻す。
- B11. 作り直す前の提案は置き換えて捨てる（監査ログにも残さない）。
- B12. Hermes への次の指示は、設定「エージェントへの回答」に従って確認する（回答・拒否と同じ）。
- B13. Hermes の承認は、すべて破壊的として扱い、許可するときはいつも確認する。

## 合意したこと（2026-12-20、3 回目: Slack）

operator と次のとおり合意した（C1〜C8 のすべてでおすすめの案。C1 は MCP を確かめた後に Web API を選んだ。理由と代案は [ADR 0001](../adr/0001-slack-connection.md)）。各文書の「合意 CN」はこれを指す。

- C1. 接続は、自分の Slack アプリ（README のマニフェストから自分のワークスペースに作る内部アプリ）のユーザートークン（`xoxp-`）を設定に貼る。トークンの回転は切る。権限は search:read、channels:history、groups:history、im:history、mpim:history、channels:read、groups:read、im:read、mpim:read、users:read、chat:write、reactions:write。
- C2. 取り込むのは、1対1・グループ DM（最新が自分でない）、自分へのメンション、自分が書いたスレッドへの返信。@here・@channel・ユーザーグループ、ボット・アプリの投稿は取り込まない。ミュートは区別しない。1 つの会話（DM、スレッド）を 1 つの項目にし、新しいメッセージで更新する。
- C3. 自分が Slack で返信した、または最新のメッセージにリアクションした、メッセージ・スレッドが消えたら解消にする。答えた後に新しいメッセージがあれば解消にしない。スヌーズ中の項目は、スヌーズのまま更新する。
- C4. 送るのは、スレッドへの返信（DM はスレッドでなければその DM へ）と、4 つの絵文字（✅ white_check_mark、👀 eyes、👍 +1、🙏 pray）のリアクション。完了はローカルで片付けるだけで、Slack を既読にしない。
- C5. Slack に送る前に「届いたか分からない」を保存する。時間切れ・5xx・internal_error のときは 30 秒待ってから会話を読み、自分の同じ文面の投稿があれば「届いた」、なければ 1 回だけ送り直す（合意 B8 の 1 回）。リアクションは付け直して確かめる。
- C6. 初めて接続したときは過去 3 日分を読み、以後 60 秒ごとに読む。HTTP 429 は Retry-After まで、そのメソッドだけ止める。
- C7. Slack の項目にも AI の提案を作る（返信の下書き、4 つの絵文字のリアクション、完了のどれか）。メッセージを Anthropic の API に送ってよい（A5 に Slack を足す）。新しいメッセージが来たら作り直す。
- C8. トークンが無効（invalid_auth・token_revoked・account_inactive）か権限が足りない（missing_scope）ときは「再認証が必要」にし、理由と足りない権限を出す。再接続は貼り直しで、前と同じワークスペース・同じユーザーのときだけ通す。

3 回目で足したもの: 取り込む・Slack（[ingest-slack.md](ingest-slack.md)）。広げたもの: 各サービスに反映する（Slack への返信・リアクション）、操作を選ぶ（リアクションの絵文字）、ソースに再接続する（Slack のトークンの貼り直し）、提案を作る（Slack の項目）。足した守る性質: slackPostsAtMostOncePerEntry、slackRecordsMatchSlack、slackMessagesNeverLostOrDoubled、slackResolvedOnlyWhenAnswered、reactionsComeFromAllowedSet、slackDecisionsSeeLatestMessage、slackGetsOnlyRepliesAndReactions。広げた性質: reflectedOnlyAfterDelivery、noReplyToResolvedWait。nothingIsSentExceptToHermes は名前を残し、「Hermes のゲートウェイに送るのは Hermes の項目だけ」の意味にした。2 回目から変えたこと: Slack は送る前に「届いたか分からない」を保存する（Slack には冪等キーがない）。

見つけた不具合（3 回目の仕様を書いたときに、2 回目のコードで）:

1. リアクションに、どの絵文字かがなかった（`build_content` が React を中身なしにした）。3 回目で `Content::Reaction` を足した。
2. Hermes への返事の記録が、もう決まった記録を上書きしえた（5 秒後の自動の送り直しと再試行が同時に動くと「届いた」が「答えられなかった」になる）。記録ごとに同時に送るのは 1 件だけにした。
3. `quint run` は observation に 1 件も届かなくても通っていた。検査のスクリプトが件数を確かめるようにした。

## operator がもう決めたこと（今回の前提）

- A1. AI は1件ごとに推奨案を1つ出す。ユーザーはそのまま承認するか、文章で直しを伝える（直すと AI が作り直す）。AI は提案まで。承認された操作だけをアプリのコードが実行する。
- A2. Claude API を直接呼ぶ。モデルは設定で選べる（既定 `claude-opus-5-5`）。
- A3. 外部への送信は Hermes への返事だけ。Linear への書き込み（コメント、ステータス変更、Issue 作成、既読化）は入れない。
- A4. 保存は SQLite、API キーは OS の資格情報ストア（Windows の資格情報マネージャー、macOS のキーチェーン）。
- A5. Linear の通知と Hermes の待ちの中身を Anthropic の API に送ってよい。ソースごとに提案を切る設定は作らない。
- 範囲外: Slack・Gmail・GitHub・Claude Code の取り込みと反映、メニューバー常駐と OS の通知、Linear への書き込み。
  （3 回目で、Slack の取り込みと、Slack への返信・リアクションを範囲に入れた。上の「合意したこと（3 回目）」）

## 実装のときに直したこと

Rust で書いたときに分かったことで、仕様と文書を先に直して検査を通し直した。判断と守る性質は変えていない。

- 監査ログの記録に、猶予を始めた時刻（`at`）を足した。監査ログの画面の「時刻」に要る。
- スヌーズの操作（`SnoozeUntil`）に、選んだ選択肢を足した。監査ログに「スヌーズ（明日の朝）」と出すため。
- 確認済みの返信（`ConfirmedReply`）を、確認済みの操作（`ConfirmedAction`）と呼ぶことにした。承認・マージ・許可も同じ段階を通るため。
- （3 回目の合意の後）Slack の画面に要るものを型に足した（どの判断も読まない）: メッセージの表示（`MessageLine`: 送り手の名前・時刻・本文。項目の `messages`）、会話の名前と「Slack で開く」のリンク（`SlackThreadRef` の `label`・`permalink`）、再認証が必要な理由（`NeedsReauth(AuthProblem)`: トークンが無効、または足りない権限の名前。合意 C8）、Slack のトークンの持ち主（`slackAccount`）。run slackDmBecomesOneItemThatUpdatesTest がメッセージの表示の足し方を、slackTokenRevokedTest と slackReconnectNeedsTheSameAccountTest が理由を確かめる。
- （3 回目の合意の後）再接続の「同じワークスペース・同じユーザーのときだけ通す」（合意 C8）を、reconnect-source.qnt のステップ（`checkReauth`、失敗 `DifferentSlackAccount`）と性質 slackReconnectKeepsTheAccount にした。壊して（別の人のトークンでも通す）違反が出ることを確かめた。
- （2 回目の合意の後）提案（`Proposal`）に、画面に出す説明（`ProposalNote`: AI の理由と、Linear の項目なら「Linear でやること」= コメントの下書きと状態の案）を足した。表示するだけの信頼できない文で、どの判断の関数も読まない。Linear でやることは Linear の項目の提案にだけ残す（性質 `linearTodoOnlyOnLinearItems` を足し、壊して違反が出ることを確かめた）。

## Rust への対応（合意の後に書く人へ）

| sstack | Rust |
|---|---|
| 制約付きの単純型 | newtype とスマートコンストラクタ。フィールドは非公開で、`parse` / `TryFrom` だけが作る（`ItemId`、`ReplyText`（空・空白だけを拒む）、`InstructionText`、`CorrectionText`（同じ）、`ModelId`（空を拒む）、`Percent`（0〜100）、`LinearCursor`、`IdempotencyKey`（記録 ID から））。値の決まった選択（取り消しの猶予 5・10・30 秒）は enum |
| 選択肢（OR） | enum。`match` は `_` を書かずに全部の場合を並べる（`clippy::wildcard_enum_match_arm` を deny）。`ProposalState`、`Basis`、`Reflection`、`HermesSignal`、`HermesWaitKind`、`HermesReply`、`HermesAnswer`、`LinearPage`、`ClaudeAnswer` |
| ライフサイクル | 段階ごとの型。`UnconfirmedDraft` → `Preview` → `ConfirmedAction` → `PendingAction` → `FinalizedAction` / `UndoneAction`。提案は `Proposal`（`ParseProposal` だけが作る。表にある操作と合う中身だけ）→ 承認で `Preview` か `PendingAction`。返事は `ReplyRequest`（`decide_reply` だけが作る）→ `HermesAnswer` → 記録 |
| エラー | ワークフローごとに `Result<_, ChooseActionError>` などのエラーの enum。ドメインで `panic!`・`unwrap`・`expect` を使わない |
| I/O は依存 | 現在時刻（`Clock`）、スヌーズの時刻（`ResolveSnoozeTime`）、再認証（`Reauthenticate`）、Linear を読む（`FetchLinearNotifications`）、Claude に聞く（`AskClaude`）、Hermes に送る（`SendToHermes`）、API キー（`LoadSecret`。資格情報ストア）、読み込みと保存（SQLite）は、ワークフローに引数で渡す（trait か関数）。ドメインのクレートは時計・HTTP・WebSocket・SQLite・GPUI・資格情報ストアに依存しない |
| 境界の DTO | Linear の GraphQL の応答、Hermes の webhook の本文とゲートウェイのフレーム、Claude の構造化出力は infrastructure の serde の構造体。DTO → 未検証 → 検証済みのドメイン型（`TryFrom`）。ドメイン型に `Deserialize` を付けない |
| 信頼できない入力 | 通知の本文、Hermes のコマンド・質問の文・完了報告、AI の説明文は `UntrustedText` で包み、表示するときと AI への依頼（区切って入れる）にだけ使う。どの判断の関数も引数に取らない |
| Slack（3 回目） | `SourceRef::Slack { channel, thread_ts: Option<SlackTs>, latest: SlackTs, permalink }`（仕様の SlackThreadRef。conversation は channel と thread_ts）。`SlackTs` は `"秒.連番"` を (秒, 連番) で比べる newtype。`DecisionQueue.slack_covered: BTreeMap<SlackConversation, SlackTs>`。本文は今の `ItemBody::Thread { messages, draft }` に、選んだリアクション `reaction: Option<SlackReaction>` を足す。`SlackReaction` は 4 つの enum（合意 C4）で、`Content::Reaction(SlackReaction)`。`Reflection::Unconfirmed`、`AuthProblem`（`Connection::NeedsReauth(Outage { since, problem })`）、`SlackAccount`（`DecisionQueue.slack_account: Option<SlackAccount>`）、`ReauthResult::SlackTokenOf(SlackAccount)`、`ReplyPlan::SendToSlack(SlackReply)`、`ReplyDecision::{SlackCheckFirst, SlackSendNow}`、`SlackAnswer`、`SlackCheck`、`SlackSignal`、`IngestSlackError`。依存は `SendToSlack`、`FindMyPost`（どちらも kuvert-runtime で kuvert-slack の DTO を使う）。送る前の記録は「まだ・送れなかった のときだけ 届いたか分からない にする」条件付きの保存にする |
| ワークフロー | 読み込み → 判断（純粋関数）→ 保存。保存は「状態とイベントをまとめて」1つの関数（1トランザクション）。外部の呼び出し（Claude、Hermes）の前後で読み込みと保存を分け、呼び出しの間トランザクションを開けたままにしない |
