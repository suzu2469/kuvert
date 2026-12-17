// Fictional sample for the design mock. The organisation, repositories,
// people, mail, channels and agent sessions are made up and refer to no real
// account. The shape matches what the app assembles from its sources.
window.KUVERT_SAMPLE = (function () {
  var now = "2026-12-15T15:00:00+09:00";

  var items = [
    {
      id: "cc-migrate", ref: "billing-service", source: "claude", kind: "permission", at: "2026-12-15T14:48:00+09:00",
      title: "staging へのマイグレーション実行を許可しますか",
      reason: "許可待ち", who: "Claude Code", crumbs: ["billing-service", "セッション 7f3e"],
      why: "Claude Code が Bash の実行許可を要求",
      destructive: "DROP TABLE 1 件",
      props: [["破壊的変更", "DROP TABLE 1 件"], ["環境", "staging"], ["プロジェクト", "billing-service"], ["作業フォルダ", "~/src/billing-service"], ["ツール", "Bash"]],
      message: "マイグレーション 3 件を staging に適用します。0042_add_invoice_index、0043_drop_legacy_rates、0044_backfill_currency の順です。",
      command: "npm run db:migrate -- --env staging",
      confirm: { title: "マイグレーションの実行を許可する", rows: [["コマンド", "npm run db:migrate -- --env staging"], ["環境", "staging"], ["破壊的変更", "DROP TABLE 1 件"]] },
      actions: ["allow", "deny", "snooze", "allowSession"]
    },
    {
      id: "gh-142", ref: "example-org/api #142", source: "github", kind: "review", at: "2026-12-15T14:25:00+09:00",
      title: "トークンの有効期限を設定から読む",
      reason: "レビュー依頼", who: "mika-dev", crumbs: ["example-org/api", "#142"],
      why: "mika-dev がレビューを依頼 · CI 成功",
      url: "https://github.com/example-org/api/pull/142",
      props: [["ブランチ", "config-token-ttl → main"], ["変更", "+64 −18 · 4 ファイル"], ["CI", "9 件すべて成功"], ["作成者", "mika-dev"]],
      body: "有効期限がコードに埋め込まれていたので、設定から読むようにしました。\n既定値は今と同じ 1 時間です。設定がないときは既定値を使います。",
      files: ["src/config/auth.ts", "src/token/issue.ts", "test/token.test.ts", "docs/config.md"],
      confirm: { title: "承認レビューを付ける", rows: [["対象", "example-org/api #142"], ["通知される人", "mika-dev"], ["コメント", "なし"]] },
      actions: ["approve", "done", "snooze", "open"]
    },
    {
      id: "sl-release", ref: "#release · ren-ops", source: "slack", kind: "thread", at: "2026-12-15T13:52:00+09:00",
      title: "v2.4 リリースノートの確認",
      reason: "メンション", who: "ren-ops", crumbs: ["#release", "スレッド"],
      why: "ren-ops がスレッドでメンション · 17:00 公開",
      url: "https://example.slack.com/archives/C0RELEASE/p1765774320",
      thread: [
        { from: "ren-ops", at: "2026-12-15T13:40:00+09:00", text: "v2.4 のリリースノートの下書きです。17 時に公開します。" },
        { from: "ren-ops", at: "2026-12-15T13:52:00+09:00", text: "@自分 通知まわりの項目、この書き方で合っていますか？問題なければ OK だけください。" }
      ],
      draft: "見ました。通知設定の項目は「保存されない不具合を修正」にしておいてください。それ以外は OK です。",
      confirm: { title: "スレッドに返信する", rows: [["宛先", "#release のスレッド"], ["見える人", "#release の参加者 14 人"]] },
      actions: ["send", "react", "done", "snooze"]
    },
    {
      id: "hm-db", ref: "セッション a41c09", source: "hermes", kind: "clarify", at: "2026-12-15T13:10:00+09:00",
      title: "ステージング DB の移行について 3 つの質問",
      reason: "回答待ち", who: "Hermes", crumbs: ["セッション a41c09"],
      why: "Hermes が回答を待って停止中 · 質問 3 件",
      questions: [
        { q: "移行はいつ実行しますか？", choices: ["今すぐ", "今夜 22 時", "明日の朝"] },
        { q: "古いインスタンスはどうしますか？", choices: ["7 日残して削除", "すぐ削除", "残す"] },
        { q: "ほかに伝えておくことはありますか？" }
      ],
      actions: ["answer", "snooze"]
    },
    {
      id: "gm-meeting", ref: "Aoi（Lumen Studio）", source: "gmail", kind: "mail", at: "2026-12-15T09:40:00+09:00",
      title: "来週の打ち合わせ日程について",
      reason: "返信待ち", who: "Aoi（Lumen Studio）", crumbs: ["受信トレイ"],
      why: "Aoi（Lumen Studio）が候補日を依頼",
      url: "https://mail.google.com/mail/u/0/#inbox/sample-thread-meeting",
      thread: [
        { from: "Aoi（Lumen Studio）", at: "2026-12-12T10:05:00+09:00", text: "先日はありがとうございました。次回の打ち合わせについてご相談させてください。" },
        { from: "自分", at: "2026-12-12T11:30:00+09:00", text: "ありがとうございます。来週でしたら調整できます。" },
        { from: "Aoi（Lumen Studio）", at: "2026-12-15T09:40:00+09:00", text: "来週のどこかで 30 分ほどお時間をいただけますでしょうか。候補日をいくつかいただけますと幸いです。" }
      ],
      draft: "Aoi さん\n\nご連絡ありがとうございます。\n来週は火曜 14 時か木曜 10 時でしたら伺えます。ご都合のよい方をお知らせください。\n\nよろしくお願いいたします。",
      confirm: { title: "メールを送る", rows: [["宛先", "Aoi（Lumen Studio）"], ["件名", "Re: 来週の打ち合わせ日程について"]] },
      actions: ["send", "archive", "snooze", "open"]
    },
    {
      id: "ln-214", ref: "ENG-214", source: "linear", kind: "issue", at: "2026-12-14T18:20:00+09:00",
      title: "通知設定が保存されない",
      reason: "担当に追加", who: "mika-dev", crumbs: ["ENG", "ENG-214"],
      why: "mika-dev が担当に追加 · 期限 12/18",
      url: "https://linear.app/example/issue/ENG-214",
      props: [["状態", "Todo"], ["優先度", "高"], ["プロジェクト", "Mobile 2.4"], ["期限", "12 月 18 日"]],
      body: "設定画面でメンション通知をオフにして保存しても、開き直すと元に戻る。\niOS と Android の両方で再現する。",
      nextStatus: "進行中にする",
      actions: ["setStatus", "done", "snooze", "open"]
    },
    {
      id: "gh-305", ref: "example-org/infra #305", source: "github", kind: "ci", at: "2026-12-14T11:05:00+09:00",
      title: "ステージングの DB を新しいインスタンスへ移す",
      reason: "CI 失敗", who: "自分の PR", crumbs: ["example-org/infra", "#305"],
      why: "自分の PR で CI が 2 件失敗",
      url: "https://github.com/example-org/infra/pull/305/checks",
      props: [["ブランチ", "move-staging-db → main"], ["変更", "+140 −37 · 6 ファイル"], ["CI", "12 件中 2 件失敗"]],
      checks: [
        { name: "terraform-plan", ok: false, note: "1 件のリソースが削除される計画" },
        { name: "integration (staging)", ok: false, note: "接続先が見つからない" },
        { name: "lint", ok: true }, { name: "unit", ok: true }, { name: "build", ok: true }
      ],
      checksMore: 7,
      actions: ["rerun", "done", "snooze", "open"]
    },
    {
      id: "gh-88", ref: "example-org/web #88", source: "github", kind: "merge", at: "2026-12-13T16:30:00+09:00",
      title: "依存パッケージの更新をまとめる",
      reason: "マージ可能", who: "ren-ops が承認", crumbs: ["example-org/web", "#88"],
      why: "ren-ops が承認 · CI 成功",
      url: "https://github.com/example-org/web/pull/88",
      props: [["ブランチ", "deps-december → main"], ["変更", "+312 −268 · 9 ファイル"], ["CI", "14 件すべて成功"], ["レビュー", "ren-ops が承認"]],
      body: "更新 12 件をまとめました。破壊的変更のあるものは含めていません。",
      confirm: { title: "マージする", rows: [["対象", "example-org/web #88"], ["方法", "Squash"], ["ブランチ", "deps-december → main"]] },
      actions: ["merge", "done", "snooze", "open"]
    },
    {
      id: "gm-billing", ref: "Cloudmeter · 3 スレッド", source: "gmail", kind: "bundle", at: "2026-12-13T09:05:00+09:00",
      title: "Cloudmeter の請求書 3 件",
      reason: "お知らせ", who: "Cloudmeter", crumbs: ["受信トレイ"],
      why: "Cloudmeter から同じ種類のお知らせ 3 件",
      bundle: [
        { subject: "12 月分の請求書が発行されました", at: "2026-12-13T09:05:00+09:00" },
        { subject: "お支払い方法の確認", at: "2026-12-06T09:00:00+09:00" },
        { subject: "11 月分の請求書が発行されました", at: "2026-12-01T09:02:00+09:00" }
      ],
      actions: ["archiveAll", "open"],
      url: "https://mail.google.com/mail/u/0/#search/from%3Acloudmeter"
    }
  ];

  var log = [
    { at: "2026-12-14T17:02:00+09:00", verb: "完了", target: "example-org/web #85", source: "github", state: "done" },
    { at: "2026-12-14T16:40:00+09:00", verb: "返信", target: "#design のスレッド", source: "slack", state: "done" },
    { at: "2026-12-14T10:15:00+09:00", verb: "スヌーズ", target: "ENG-198", source: "linear", state: "undone" }
  ];

  // 28 days of inflow. A fixed pattern, so every render is the same.
  var daily = [];
  var end = Date.parse("2026-12-15T00:00:00+09:00");
  for (var i = 0; i < 28; i++) {
    var t = end - (27 - i) * 86400000;
    var dow = new Date(t + 9 * 3600000).getUTCDay();
    var k = dow === 0 || dow === 6 ? 0.3 : 1;
    var w = function (base, amp, period, phase) {
      return Math.max(0, Math.round((base + amp * Math.sin(((i + phase) * 2 * Math.PI) / period)) * k));
    };
    var bySource = { github: w(11, 4, 5, 0), gmail: w(16, 5, 7, 2), slack: w(7, 3, 4, 1), linear: w(3, 2, 6, 3), claude: w(2, 2, 3, 0), hermes: w(1, 1, 4, 2) };
    var total = 0;
    for (var s in bySource) total += bySource[s];
    daily.push({ date: new Date(t + 9 * 3600000).toISOString().slice(0, 10), bySource: bySource, total: total, needs: Math.round(total * (0.18 + 0.05 * Math.sin(i))), targets: Math.round(total * 0.38) });
  }

  var sources = [
    { id: "github", via: "ポーリング · 60 秒", state: "ok", writeBack: true },
    { id: "gmail", via: "Pub/Sub pull", state: "ok", writeBack: true },
    { id: "slack", via: "Socket Mode", state: "ok", writeBack: true },
    { id: "linear", via: "ポーリング · 60 秒", state: "auth", writeBack: false, since: "2026-12-15T14:52:00+09:00", error: "認証の期限切れ" },
    { id: "claude", via: "フック · ローカル HTTP", state: "ok", writeBack: false },
    { id: "hermes", via: "Webhook · ゲートウェイ", state: "ok", writeBack: false }
  ];

  return { now: now, items: items, log: log, daily: daily, sources: sources, baselineInboxZeroMin: 52 };
})();
