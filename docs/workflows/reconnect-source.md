# ソースに再接続する（ReconnectSource）

- コンテキスト: 判断待ちキュー（ソースの接続が大きくなったら、別のコンテキストに分ける）
- 種類: コマンドのワークフロー（小さい）
- 起動: 「取得できません」のバナー、または設定の接続の「再接続」
- 操作する人と権限: 自分
- 形式仕様: [reconnect-source.qnt](reconnect-source.qnt)（ステップ）、[decision-queue.qnt](decision-queue.qnt)（状態の遷移・守る性質・シナリオ）

## 流れ

```
workflow "ソースに再接続する" =
    入力: ソース
    出力（成功）: ソースに再接続した（SourceReconnected）
    出力（失敗）: もう接続している（AlreadyConnected）OR 再認証が通らなかった（ReauthFailed）
                OR Slack: 貼ったトークンが別の人のもの（DifferentSlackAccount）
    保存: ソースの接続の状態、Slack のトークンの持ち主と SourceReconnected（まとめて）

    // ステップ1
    接続の状態を読み込む
    接続済みなら: もう接続しているで終わる（何も保存しない）

    // ステップ2
    再認証する（Reauthenticate。OAuth、API キーの入れ直し、キーチェーン）。答えを確かめる（CheckReauth）
    通らなければ: 再認証が通らなかったで終わる（何も保存しない）
    Slack: 貼ったトークンの持ち主（auth.test のワークスペースとユーザー）が前と違えば: 別の人のトークンで終わる（何も保存しない）。
           持ち主の分からない答えは通さない。初めてなら持ち主を覚える

    // ステップ3
    接続済みとして保存し、SourceReconnected を出す
```

## データ

```
data ソースの接続（Connection） = 接続済み OR 再認証が必要（理由: トークン・キーが無効（そのコード）OR 権限が足りない（足りない権限の名前））
data Slack のトークンの持ち主（SlackAccount） = ワークスペースの ID AND ユーザーの ID（画面には名前も出す）
data 再認証の答え（ReauthResult） = 通った OR 通らなかった OR Slack のトークンが通った（その持ち主）
```

## イベントのつながり

- 前: 画面の操作
- 後: SourceReconnected → 取り込み（Linear・Slack なら、すぐに読む。[ingest-linear.md](ingest-linear.md)、[ingest-slack.md](ingest-slack.md)）

## 決めたこと・未決事項

- モックは押せば接続済みにする。本物は再認証が通ったときだけ接続済みにする。
- 再接続してもキューの項目は変えない。
- Linear の再認証は、個人の API キーを入れ直して資格情報ストア（Windows の資格情報マネージャー、macOS のキーチェーン）に保存し直すこと。
- （3 回目）Slack の再認証は、自分の Slack アプリのユーザートークン（`xoxp-`）を設定に貼り直すこと（合意 C1）。`auth.test` が通り、前と同じワークスペース・同じユーザーのときだけ「通った」にする（別の人のトークンを貼ると、別の人として返信してしまうため）。初めての接続も同じ確かめをして、ワークスペースとユーザーの ID を覚える。
- Slack が「再認証が必要」になるのは、読み取りか送信で、トークンが無効（`invalid_auth`・`token_revoked`・`account_inactive`）か権限が足りない（`missing_scope`）と分かったとき（合意 C8）。権限が足りないときは、足りない権限の名前を出し、Slack アプリの設定で足して入れ直す（トークンが変わる）よう案内する。
