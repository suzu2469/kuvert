# kuvert デザインモック

自分の判断待ちを 1 件ずつ処理するデスクトップアプリの画面モック。表示している項目は `design/sample-data.mjs` の架空のサンプルで、実在の組織・人・メールとは関係しない。どのソースにも送信しない。

## 作る

```sh
node design/build.mjs
```

`design/index.html` と `design/states.html` を生成する（生成物はコミットしない）。

## 画面

- `design/index.html`: キュー、監査ログ、流入と計測、ソースと設定（`#/queue`、`#/log`、`#/metrics`、`#/sources`）
- `design/states.html`: 読み込み中、空、エラー、確認、取り消し猶予、未送信、失敗、確認済み、下書きと確定本文

## 確かめる

```sh
HALLMARK_PUPPETEER=<puppeteer-core のあるフォルダ> CHROME_PATH=<chrome.exe> node design/test/flow.mjs
```

一覧と詳細の行き来、キー操作、確認、取り消し、並び順、下書きの編集量、狭い窓での表示、監査ログが「送った」と書かないこと、Nord の配色、アクセント色を待機状態で使わないこと、UI に説明文がないことを 60 項目で確かめる。
