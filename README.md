# kuvert

Slack・Gmail・GitHub・Linear・AI エージェント（Claude Code、Hermes）から届く「自分の判断待ち」を 1 つのキューに集め、キーボードで 1 件ずつ処理するデスクトップアプリ。GPUI（Rust）製で、macOS と Windows で動く。

今の版は Hermes Agent（承認・質問・完了報告・停止）と Linear（通知、読み取りだけ）から判断待ちを取り込み、Claude が項目ごとに操作を提案する。返事を送るのは Hermes だけ。データは OS のアプリ用フォルダの SQLite（`%APPDATA%/kuvert`、`~/Library/Application Support/kuvert`）、API キーは OS の資格情報ストアに置く。

## 使い始める

1. 設定（`G` → `S`）の「API キー」に Anthropic と Linear のキーを入れる。キーは資格情報ストアにだけ保存され、画面には「設定済み」とだけ出る。Linear のキーがあると 60 秒ごとに通知を読む。
2. 「提案」でモデルを選ぶ（既定は `claude-opus-5-5`）。
3. Hermes を使うなら「Hermes と連携」をオンにし、`hermes` コマンドの場所を入れる（v1.0.0 以上。Windows のデスクトップ版では、インストール先の `agent-payload\bin\hermes.exe`）。出てきた Webhook の URL と secret を、Hermes のホームにある `config.yaml` と `.env` に書く。Hermes のホームは、既定では `~/.hermes`、Windows のデスクトップ版では `%LOCALAPPDATA%\hermes`。書いたら Hermes を再起動する:

   ```yaml
   hooks:
     outbound:
       - name: kuvert
         url: http://127.0.0.1:47821/hermes/events   # 設定に出る URL
         events: [on_session_prompt, on_session_prompt_settled, on_session_end, post_llm_call, api_request_error]
         secret_env: KUVERT_HERMES_SECRET             # 設定に出る secret を Hermes のホームの .env に
         timeout: 5
   ```

   kuvert は 127.0.0.1 でだけ待ち受け、返事はゲートウェイ（`hermes gateway attach`）経由で送る。

## インストール

[Releases](../../releases) から入手する。

- macOS（Apple Silicon）: `kuvert-<tag>-macos-arm64.dmg` を開き、`kuvert.app` を Applications に入れる。Developer ID で署名していないので、初回は Finder で右クリック →「開く」。
- Windows（x64）: `kuvert-<tag>-windows-x64-setup.exe` を実行する。ユーザー単位でインストールし、管理者権限は要らない。

`SHA256SUMS.txt` で取得したファイルを確かめられる。

## 開発

ツールチェーンは `rust-toolchain.toml`（Rust 1.98.0）に従う。

```sh
cargo run -p kuvert-app          # アプリ
KUVERT_SAMPLE=1 cargo run -p kuvert-app   # 架空のサンプルで（メモリだけ、通信しない）
cargo test -p kuvert-core        # ドメインのテスト（Quint の run 1 本 = テスト 1 本）
cargo test -p kuvert-runtime     # 保存先（SQLite）と取り込みの変換
python scripts/check-specs.py    # 仕様（Quint）の検査。node が要る
node design/test/flow.mjs        # HTML モックの動作確認。Chrome が要る
```

| 場所 | 中身 |
| --- | --- |
| `crates/kuvert-core` | 判断待ちキューのドメイン（UI に依存しない） |
| `crates/kuvert-runtime` | SQLite の保存先と、取り込み・提案・返事を動かすスレッド。`kuvert-headless` は画面なしで動かす（E2E 用） |
| `crates/kuvert-app` | GPUI の画面とキー操作 |
| `crates/kuvert-hermes` | Hermes Agent との連携（webhook の受信とゲートウェイへの返事） |
| `crates/kuvert-linear` | Linear の通知を読む（読み取り専用） |
| `crates/kuvert-slack` | Slack Web API のクライアント（ユーザートークン。DTO を返すだけで、まだ runtime からは使わない） |
| `crates/kuvert-claude` | Claude API（構造化出力とモデル一覧） |
| `crates/kuvert-secrets` | API キーを OS の資格情報ストアに置く |
| `conformance/hermes` | 実際の Hermes を相手にした連携の確認スクリプトと記録 |
| `e2e` | runtime の E2E（隔離した Hermes v1.0.0・偽の Claude・偽の Linear。CI の `e2e`） |
| `docs/workflows` | ワークフローの文書と Quint の形式仕様 |
| `design` | HTML の画面モック |
| `packaging`, `scripts` | インストーラの作成とライセンス表記 |

### テスト用の環境変数

テストとスクリーンショットのためだけのもの。ふだんは設定しない。

| 変数 | 中身 |
| --- | --- |
| `KUVERT_SAMPLE=1` | 架空のサンプルをメモリに置いて動かす（SQLite も通信も使わない） |
| `KUVERT_DATA_DIR` | SQLite を置くフォルダ |
| `KUVERT_LINEAR_ENDPOINT` | Linear の GraphQL の URL（偽のサーバー） |
| `KUVERT_CLAUDE_BASE_URL` | Claude API の URL（偽のサーバー） |
| `KUVERT_SECRET_SERVICE` | 資格情報ストアのサービス名（既定 `kuvert`。テストは `kuvert-selftest`） |
| `KUVERT_SCRIPT` / `KUVERT_EXIT_AFTER_MS` | 起動後に押すキー / 何ミリ秒後に終わるか（スモークとスクリーンショット） |

`v*` のタグを push すると、GitHub Actions が `.dmg` と `setup.exe` を作ってそのタグのリリースに付ける。

## ライセンス

MIT（`LICENSE`）。インストーラには依存ライブラリのライセンス表記（`THIRD_PARTY_NOTICES.txt`）を同梱している。`design/vendor/tone` は Tone UI（MIT）。
