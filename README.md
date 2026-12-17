# kuvert

Slack・Gmail・GitHub・Linear・AI エージェント（Claude Code、Hermes）から届く「自分の判断待ち」を 1 つのキューに集め、キーボードで 1 件ずつ処理するデスクトップアプリ。GPUI（Rust）製で、macOS と Windows で動く。

今の版は架空のサンプルデータで動き、どのサービスにも送信しない。

## インストール

[Releases](../../releases) から入手する。

- macOS（Apple Silicon）: `kuvert-<tag>-macos-arm64.dmg` を開き、`kuvert.app` を Applications に入れる。Developer ID で署名していないので、初回は Finder で右クリック →「開く」。
- Windows（x64）: `kuvert-<tag>-windows-x64-setup.exe` を実行する。ユーザー単位でインストールし、管理者権限は要らない。

`SHA256SUMS.txt` で取得したファイルを確かめられる。

## 開発

ツールチェーンは `rust-toolchain.toml`（Rust 1.98.0）に従う。

```sh
cargo run -p kuvert-app          # アプリ
cargo test -p kuvert-core        # ドメインのテスト
python scripts/check-specs.py    # 仕様（Quint）の検査。node が要る
node design/test/flow.mjs        # HTML モックの動作確認。Chrome が要る
```

| 場所 | 中身 |
| --- | --- |
| `crates/kuvert-core` | 判断待ちキューのドメイン（UI に依存しない） |
| `crates/kuvert-app` | GPUI の画面とキー操作 |
| `crates/kuvert-hermes` | Hermes Agent との連携（webhook の受信とゲートウェイへの返事） |
| `crates/kuvert-linear` | Linear の通知を読む（読み取り専用） |
| `crates/kuvert-claude` | Claude API（構造化出力とモデル一覧） |
| `crates/kuvert-secrets` | API キーを OS の資格情報ストアに置く |
| `conformance/hermes` | 実際の Hermes を相手にした連携の確認スクリプトと記録 |
| `docs/workflows` | ワークフローの文書と Quint の形式仕様 |
| `design` | HTML の画面モック |
| `packaging`, `scripts` | インストーラの作成とライセンス表記 |

`v*` のタグを push すると、GitHub Actions が `.dmg` と `setup.exe` を作ってそのタグのリリースに付ける。

## ライセンス

MIT（`LICENSE`）。インストーラには依存ライブラリのライセンス表記（`THIRD_PARTY_NOTICES.txt`）を同梱している。`design/vendor/tone` は Tone UI（MIT）。
