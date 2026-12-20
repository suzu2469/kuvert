# ADR 0001: Slack への接続は、自分の内部アプリのユーザートークンを設定に貼る

- 状態: 決定（2026-12-20、3 回目の合意 C1）
- 関係する文書: [docs/workflows/README.md](../workflows/README.md)（合意したこと（3 回目））、[ingest-slack.md](../workflows/ingest-slack.md)、[reconnect-source.md](../workflows/reconnect-source.md)

## 背景

kuvert は Slack の「自分の返事を待っている会話」を読み、自分として返信とリアクションを返す。そのためには、自分の権限で Slack の Web API を呼ぶトークンが要る。kuvert は自分の PC で動くデスクトップアプリで、サーバーを持たず、クライアントシークレットを配れない。

Slack の決まりで、アプリの種類によって会話を読む API（`conversations.history`・`conversations.replies`）の回数の制限が違う。ワークスペースの中だけの「内部アプリ」は 1 分に 50 回以上・1 回 1000 件まで読める。Marketplace に出さずに配る「配布アプリ」は、2025 年 5 月から 1 分に 1 回・15 件に絞られた。kuvert は 60 秒ごとに読むので、配布アプリでは足りない。

## 決めたこと

利用者が、kuvert の README にあるマニフェストから自分のワークスペースに内部アプリを作り、そのユーザートークン（`xoxp-`）を kuvert の設定に貼る。トークンの回転は切る。トークンは OS の資格情報ストアに置き、SQLite・ログには書かない。

- 権限（ユーザートークンのスコープ）: search:read、channels:history、groups:history、im:history、mpim:history、channels:read、groups:read、im:read、mpim:read、users:read、chat:write、reactions:write。既読にする権限は入れない（合意 C4）。
- 貼ったら `auth.test` で確かめ、ワークスペースとユーザーの ID を覚える。再接続（貼り直し）は、同じワークスペース・同じユーザーのときだけ通す（合意 C8。別の人として返信しないため）。

## 選ばなかった案

- **Slack の MCP サーバー（`https://mcp.slack.com/mcp`）**: operator は最初これを選んだ。調べると、MCP サーバーには動的なクライアント登録がなく、MCP でも自分の Slack アプリ（内部アプリ）を作って MCP を有効にする必要があった。そのうえ道具の結果はモデル向けの Markdown で版の管理がなく、送信は Markdown を Slack の書式に変えるので「同じ文面の自分の投稿」で届いたかを確かめられない（合意 C5 が成り立たない）。operator は「どちらもアプリケーションを使うのであれば API で良い」と答え、Web API にした。
- **OAuth（PKCE）**: クライアントシークレットなしでブラウザから認可できる。ただし kuvert の共通アプリは配布アプリになり、会話を読む回数の制限に当たる。PKCE のリフレッシュトークンは 30 日で切れる。
- **ボットトークンと Socket Mode**: ボットが入ったチャンネルしか読めず、自分の DM を読めない。返信はボットの名前になり、自分としての返事にならない。

## 結果

- 利用者は一度だけ Slack アプリを作る手間がかかる。ワークスペースによっては、アプリを入れるのに管理者の承認が要る。
- kuvert はクライアントシークレットもサーバーも持たない。Linear の API キーと同じ手順（設定に貼る）で使える。
- トークンが無効・権限が足りないと分かったら「再認証が必要」にし、理由と足りない権限の名前を出す（合意 C8）。権限を足すとトークンが変わるので、貼り直してもらう。
