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
    保存: ソースの接続の状態と SourceReconnected（まとめて）

    // ステップ1
    接続の状態を読み込む
    接続済みなら: もう接続しているで終わる（何も保存しない）

    // ステップ2
    再認証する（Reauthenticate。OAuth、API キーの入れ直し、キーチェーン）
    通らなければ: 再認証が通らなかったで終わる（何も保存しない）

    // ステップ3
    接続済みとして保存し、SourceReconnected を出す
```

## データ

```
data ソースの接続（Connection） = 接続済み OR 再認証が必要
```

## イベントのつながり

- 前: 画面の操作
- 後: SourceReconnected → 取り込み（Linear なら、すぐに読む。[ingest-linear.md](ingest-linear.md)）

## 決めたこと・未決事項

- モックは押せば接続済みにする。本物は再認証が通ったときだけ接続済みにする。
- 再接続してもキューの項目は変えない。
- Linear の再認証は、個人の API キーを入れ直して資格情報ストア（Windows の資格情報マネージャー、macOS のキーチェーン）に保存し直すこと。
