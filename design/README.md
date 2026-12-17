# kuvert デザインモック

自分の判断待ちを 1 件ずつ処理するデスクトップアプリの画面モック。Tone UI（`vendor/tone/tone.css`）の上に、素の HTML / CSS / JS で組んでいる。ビルドは不要。

表示している項目は `sample-data.js` の架空のサンプルで、実在の組織・人・メールとは関係しない。どのソースにも送信しない。

## 開く

- `index.html`: キュー、監査ログ、流入、設定（`#/queue`、`#/log`、`#/metrics`、`#/settings`）
- `states.html`: 読み込み中、受信箱ゼロ、取得できない、送る前の確認、取り消しの猶予、送れなかった、下書きと確定した本文、再認証が必要

`file://` で直接開ける。外部への読み込みはしない（CSP で `self` のみ許可）。

## ファイル

| ファイル | 役割 |
| --- | --- |
| `index.html` / `states.html` | 画面の骨組み |
| `app.css` | レイアウト。色・角丸・影・動きは `--tone-*` トークンだけを使う。日本語のフォントスタックへの上書きもここ |
| `app.js` | 描画、キー操作、確認・取り消し猶予・監査ログ |
| `states.js` | 状態見本の組み立て |
| `sample-data.js` | 架空のサンプル |
| `theme-boot.js` | 初回描画の前にライト / ダークを決める |
| `vendor/tone/` | Tone UI の `tone.css`（MIT、編集しない） |

## 確かめる

```sh
node design/test/flow.mjs                        # CHROME_PATH で Chrome の場所を変えられる
KUVERT_SHOTS=.tone/flow node design/test/flow.mjs  # スクリーンショットも残す
```

npm の依存なしで、Chrome を DevTools Protocol から直接動かす。一覧から開いて Esc で戻る流れ、キー操作（J/K/Enter/Esc/A/E/S/D/R/Z、/、?、G+Q/L/M/S）、確認ダイアログ、取り消し、破壊的なコマンドは設定に関係なく確認すること、設定（取り消しの猶予・送る前の確認）が実際の動きに効くこと、監査ログが「送った」と書かないこと、下書きの編集が確定本文に反映されること、取得できないソースの表示と再接続、受信箱ゼロ、絞り込み・検索・並び順、ライト / ダーク、390px の表示と 44px のタップ領域、CSP 違反を含むコンソールエラーがないこと、を 91 項目で確かめる。

Tone UI の静的監査と表示検証:

```sh
node ~/.agents/skills/tone-ui/scripts/tone.mjs audit design/app.css design/index.html design/states.html --align --receipt
node ~/.agents/skills/tone-ui/scripts/tone.mjs verify design/index.html --review-pack --motion
```
