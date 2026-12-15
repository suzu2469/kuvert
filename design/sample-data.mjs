// Sample data for the design mock. Everything here is made up: the
// organisation, repositories, people, mail and agent questions do not refer
// to any real account. The shape matches what the app assembles from sources.

const DAY = 86400e3;
const END = Date.parse("2026-12-15T00:00:00+09:00");

// a steady, repeatable month of inflow (no randomness, so every build is identical)
const wave = (i, base, amp, period, phase = 0) => Math.max(0, Math.round(base + amp * Math.sin((i + phase) * (2 * Math.PI) / period)));
const daily = Array.from({ length: 28 }, (_, i) => {
  const d = new Date(END - (27 - i) * DAY + 9 * 3600e3).toISOString().slice(0, 10);
  const weekend = [0, 6].includes(new Date(END - (27 - i) * DAY).getUTCDay());
  const k = weekend ? 0.3 : 1;
  return {
    date: d,
    ghAction: Math.round(wave(i, 2, 1.5, 5) * k),
    ghFyi: Math.round(wave(i, 3, 2, 7, 2) * k),
    ghSelf: Math.round(wave(i, 4, 3, 6, 1) * k) + (i === 21 ? 34 : 0),
    gmBulk: wave(i, 24, 8, 7, 3),
    gmOther: Math.round(wave(i, 4, 3, 4) * k),
    hermes: weekend ? 0 : wave(i, 1, 1, 3),
  };
});

export default {
  sample: true,
  analysis: {
    github: { notifications: 186, unread: 38, needs_action: 41, reasons: [["author", 98], ["ci_activity", 26], ["review_requested", 18], ["mention", 14], ["assign", 9], ["subscribed", 21]] },
    gmail: { threads: 812, bulk_threads: 684, reaction: { replied: 6, read_only: 71, unread_ignored: 735 } },
  },
  hermes: { events: 17, outcomes: { submitted: 14, timed_out: 3 } },
  daily,
  github: {
    actionableUnread: 38,
    alreadyClosed: 9,
    items: [
      {
        repo: "web", number: 88, kind: "PullRequest", reason: "assign", at: "2026-12-15T04:10:00Z",
        title: "依存パッケージの更新をまとめる", url: "https://github.com/example-org/web/pull/88",
        author: "あなた", additions: 312, deletions: 268, files: 9, checks: { total: 14, failing: 0 }, reviews: [],
        assigner: { user: "あなた", at: "2026-12-14T08:20:00Z" }, assignedNow: true, closed: false,
        body: "更新 12 件をまとめる。\n破壊的変更のあるものは含めない。\nビルドとテストは CI で確認済み。",
      },
      {
        repo: "api", number: 142, kind: "PullRequest", reason: "review_requested", at: "2026-12-15T02:25:00Z",
        title: "トークンの有効期限を設定から読む", url: "https://github.com/example-org/api/pull/142",
        author: "dev-a", additions: 64, deletions: 18, files: 4, checks: { total: 9, failing: 0 }, reviews: [],
        assigner: null, assignedNow: null, closed: false,
        body: "## 概要\n有効期限がコードに埋め込まれていたので、設定から読むようにする。\n\n## 確認\n- 既定値は今と同じ 1 時間\n- 設定がないときは既定値を使う",
      },
      {
        repo: "infra", number: 305, kind: "PullRequest", reason: "ci_activity", at: "2026-12-15T00:58:00Z",
        title: "ステージングの DB を新しいインスタンスへ移す", url: "https://github.com/example-org/infra/pull/305",
        author: "あなた", additions: 140, deletions: 37, files: 6, checks: { total: 12, failing: 2 }, reviews: [],
        assigner: null, assignedNow: null, closed: false,
        body: "## 概要\nステージングの DB を新しいインスタンスへ移す。\n\n## 手順\n1. スナップショットから新しいインスタンスを作る\n2. 接続先を切り替える",
      },
      {
        repo: "mobile", number: 77, kind: "Issue", reason: "assign", at: "2026-12-11T01:00:00Z",
        title: "通知の設定画面で保存できない", url: "https://github.com/example-org/mobile/issues/77",
        author: "linear[bot]", assigner: { user: "あなた", at: "2026-12-10T06:40:00Z" }, assignedNow: true, closed: false,
        body: "設定を変えて保存しても、画面を開き直すと元に戻っている。\n\n再現手順\n1. 設定の通知を開く\n2. メンションをオフにして保存\n3. 画面を開き直す",
      },
      {
        repo: "mobile", number: 91, kind: "Issue", reason: "assign", at: "2026-12-10T03:00:00Z",
        title: "起動直後に一覧が空になることがある", url: "https://github.com/example-org/mobile/issues/91",
        author: "dev-b", assigner: { user: "dev-b", at: "2026-12-10T02:00:00Z" }, assignedNow: false, closed: false,
        body: "",
      },
    ],
  },
  gmail: {
    reply: {
      threadId: "sample-thread-reply", subject: "打ち合わせ日程のご相談", from: "取引先A（担当B）", messages: 3,
      at: "2026-12-14T09:30:00Z", lastSentAt: "2026-12-12T02:00:00Z",
      snippet: "いつもお世話になっております。取引先A の担当Bです。 先日の件で、来週どこかで 30 分ほどお時間をいただけますでしょうか。 候補日をいくつかいただけますと幸いです。",
    },
    bundle: {
      threadIds: ["sample-thread-1", "sample-thread-2", "sample-thread-3"], threads: 3, messages: 3,
      subject: "請求書が発行されました", from: "サービスX",
      first: "2026-12-01T00:05:00Z", last: "2026-12-13T00:05:00Z",
      snippet: "サービスX をご利用いただきありがとうございます。 12 月分の請求書が発行されました。 お支払い方法の確認をお願いいたします。",
    },
  },
  hermesItem: {
    session: "a41c09", at: "2026-12-15T05:42:10Z",
    questions: [
      { question: "移行はいつ実行しますか？", choices: ["今すぐ", "今夜 22 時", "明日の朝", "保留"] },
      { question: "古いインスタンスはどうしますか？", choices: ["7 日残して削除", "すぐ削除", "残す"] },
      { question: "移行中はメンテナンス表示を出しますか？", choices: ["出す", "出さない"] },
      { question: "完了の連絡はどこに送りますか？", choices: ["このキュー", "Slack の自分宛 DM", "メール"] },
      { question: "ほかに伝えておくことはありますか？（自由記述）" },
    ],
  },
};
