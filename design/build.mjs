// Renders index.html and states.html from sample-data.mjs. The sample is
// made up; the only other text is UI labels and the one reply draft.
import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import D from "./sample-data.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));

// ---------- helpers ----------
const esc = (s = "") => String(s).replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
const attr = (o) => esc(JSON.stringify(o));
const J = (iso) => new Date(Date.parse(iso) + 9 * 3600e3);
const md = (iso) => { const d = J(iso); return `${d.getUTCMonth() + 1}/${d.getUTCDate()}`; };
const hm = (iso) => { const d = J(iso); return `${String(d.getUTCHours()).padStart(2, "0")}:${String(d.getUTCMinutes()).padStart(2, "0")}`; };
const hms = (iso) => { const d = J(iso); return `${hm(iso)}:${String(d.getUTCSeconds()).padStart(2, "0")}`; };
const mdhm = (iso) => `${md(iso)} ${hm(iso)}`;
const TODAY = "12/15";
const short = (iso) => (md(iso) === TODAY ? hm(iso) : md(iso));
const t = (iso, text = mdhm(iso)) => `<time class="num" datetime="${esc(iso)}">${esc(text)}</time>`;
const m = (s) => `<span class="num">${esc(s)}</span>`;
const n = (x) => Number(x).toLocaleString("en-US");
const diff = (a, d) => `<span class="num"><span class="plus">+${n(a)}</span> <span class="minus">−${n(d)}</span></span>`;
const cleanBody = (s, lines = 6) => s.replace(/^#+\s*/gm, "").replace(/`/g, "").replace(/\*\*/g, "").replace(/\n{3,}/g, "\n\n").split("\n").slice(0, lines).join("\n").trim();
const gh = (repo, num) => D.github.items.find((i) => i.repo === repo && i.number === num);

// one icon set, drawn for this app on a 16px grid
const ICONS = {
  inbox: '<path d="M2.5 9h3.2l1 1.8h2.6l1-1.8h3.2"/><path d="M4 3.5h8l1.5 5.5v3.5h-11V9z"/>',
  log: '<path d="M6 4.5h7M6 8h7M6 11.5h7M3 4.5h.5M3 8h.5M3 11.5h.5"/>',
  chart: '<path d="M3 13.5V8.5M8 13.5v-11M13 13.5v-7"/>',
  plug: '<path d="M6 2.5v3M10 2.5v3M4.5 5.5h7v2a3.5 3.5 0 0 1-7 0z"/><path d="M8 11v2.5"/>',
  pr: '<circle cx="4.5" cy="3.5" r="1.5"/><circle cx="4.5" cy="12.5" r="1.5"/><circle cx="11.5" cy="12.5" r="1.5"/><path d="M4.5 5v6M11.5 11V6.5a2 2 0 0 0-2-2H8M9.5 3 8 4.5 9.5 6"/>',
  issue: '<circle cx="8" cy="8" r="5.5"/><path d="M8 7.2v1.6"/>',
  mail: '<rect x="2.5" y="3.5" width="11" height="9" rx="1.5"/><path d="m3 4.5 5 4 5-4"/>',
  agent: '<rect x="2" y="3" width="12" height="10" rx="2"/><path d="m5 6.5 2 1.5-2 1.5M8.5 10h2.5"/>',
  stack: '<path d="m8 2.5 5.5 3L8 8.5 2.5 5.5z"/><path d="m2.5 8.5 5.5 3 5.5-3M2.5 11 8 14l5.5-3"/>',
  up: '<path d="m4.5 10 3.5-3.5 3.5 3.5"/>',
  down: '<path d="m4.5 6 3.5 3.5L11.5 6"/>',
  right: '<path d="m6.5 4.5 3.5 3.5-3.5 3.5"/>',
  menu: '<path d="M2.5 4.5h11M2.5 8h11M2.5 11.5h11"/>',
  clock: '<circle cx="8" cy="8" r="5.5"/><path d="M8 5v3l2 1.5"/>',
  keys: '<rect x="1.5" y="4" width="13" height="8" rx="1.5"/><path d="M4 7h.5M6.5 7h.5M9 7h.5M11.5 7h.5M5 9.5h6"/>',
  check: '<circle cx="8" cy="8" r="5.5"/><path d="m5.5 8 1.8 1.8L10.5 6.5"/>',
  out: '<path d="M9.5 2.5h4v4M13.5 2.5 8 8M11.5 9.5v3a1 1 0 0 1-1 1h-7a1 1 0 0 1-1-1v-7a1 1 0 0 1 1-1h3"/>',
};
const sprite = `<svg class="sprite" aria-hidden="true" focusable="false"><defs>${Object.entries(ICONS).map(([k, d]) => `<symbol id="i-${k}" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round">${d}</symbol>`).join("")}</defs></svg>`;
const ic = (id, cls = "ic") => `<svg class="${cls}" aria-hidden="true" focusable="false"><use href="#i-${id}"/></svg>`;

// ---------- the queue, in the shape the app assembles ----------
const prReview = gh("api", 142), prMerge = gh("web", 88), prCi = gh("infra", 305);
const issue = gh("mobile", 77);
const reply = D.gmail.reply, bundle = D.gmail.bundle, hq = D.hermesItem;
const ME = "自分";
const unassigned = D.github.items.filter((i) => i.reason === "assign" && !i.closed && i.assignedNow === false);
const later = { label: "あとで", key: "s", kind: "reversible", typed: { type: "Snooze", until: "明日 09:00" }, done: "あとで" };
const dismiss = (target) => ({ label: "外す", key: "e", kind: "reversible", typed: { type: "MarkDone", target }, done: "済み" });
const openIn = (label, href) => ({ label, key: "o", kind: "open", href });
const draftText = "取引先A 担当B様\n\nお世話になっております。\nご連絡ありがとうございます。来週は火曜 14 時か木曜 10 時でしたら伺えます。\nご都合のよい方をお知らせください。\n\nよろしくお願いいたします。";
const failing = prCi.checks?.failing ?? 0;

const items = [
  {
    id: "hermes-" + hq.session, src: "Hermes", icon: "agent", ref: hq.session, label: `Hermes ${hq.session}`, at: hq.at, agent: true,
    title: `DB 移行について ${hq.questions.length} つの質問`, reason: "回答待ち", who: "Hermes",
    props: [["ソース", "Hermes"], ["セッション", m(hq.session)], ["質問", m(`${hq.questions.length} 件`)], ["時間切れ", t(hq.at, hms(hq.at))]],
    questions: hq.questions,
    actions: [
      { label: "次へ", key: "Enter", kind: "step", primary: true },
      { label: "前の質問", key: "p", kind: "step-back" },
      later,
    ],
  },
  {
    id: "gh-88", src: "GitHub", icon: "pr", ref: `${prMerge.repo}#${prMerge.number}`, label: `${prMerge.repo} #${prMerge.number}`, at: prMerge.at,
    title: prMerge.title, reason: "自分で担当", who: "あなた",
    props: [["リポジトリ", prMerge.repo], ["変更", `${diff(prMerge.additions, prMerge.deletions)}　${prMerge.files} ファイル`], ["CI", `<span class="ok">${prMerge.checks.total} 件成功</span>`], ["作成者", "あなた"], ["担当にした日", t(prMerge.assigner.at)]],
    quoted: cleanBody(prMerge.body.split("|")[0], 4),
    actions: [
      { label: "マージ", key: "m", kind: "outbound", primary: true, typed: { type: "MergePullRequest", repo: prMerge.repo, pull: prMerge.number, method: "リポジトリの既定", as: ME }, done: "マージ" },
      openIn("差分", prMerge.url + "/files"),
      later, dismiss(`${prMerge.repo}#${prMerge.number}`),
    ],
  },
  {
    id: "gh-142", src: "GitHub", icon: "pr", ref: `${prReview.repo}#${prReview.number}`, label: `${prReview.repo} #${prReview.number}`, at: prReview.at,
    title: prReview.title, reason: "レビュー依頼", who: prReview.author,
    props: [["リポジトリ", prReview.repo], ["変更", `${diff(prReview.additions, prReview.deletions)}　${prReview.files} ファイル`], ["CI", `<span class="ok">${prReview.checks.total} 件成功</span>`], ["依頼者", esc(prReview.author)], ["レビュー", m(`${prReview.reviews.length} 件`)]],
    quoted: cleanBody(prReview.body, 6),
    actions: [
      { label: "承認", key: "a", kind: "outbound", primary: true, typed: { type: "SubmitReview", repo: prReview.repo, pull: prReview.number, event: "APPROVE", body: "（なし）", as: ME }, done: "承認" },
      { label: "コメント", key: "r", kind: "compose", typed: { type: "Reply", target: `${prReview.repo}#${prReview.number}`, as: ME } },
      openIn("差分", prReview.url + "/files"),
      later, dismiss(`${prReview.repo}#${prReview.number}`),
    ],
  },
  {
    id: "gh-305", src: "GitHub", icon: "pr", ref: `${prCi.repo}#${prCi.number}`, label: `${prCi.repo} #${prCi.number}`, at: prCi.at,
    title: prCi.title, reason: "CI 失敗", who: "CI",
    props: [["リポジトリ", prCi.repo], ["変更", `${diff(prCi.additions, prCi.deletions)}　${prCi.files} ファイル`], ["CI", `<span class="bad">${prCi.checks.total} 件中 ${failing} 件失敗</span>`], ["作成者", "あなた"], ["Linear", m("ENG-214")]],
    quoted: cleanBody(prCi.body, 5),
    actions: [
      { label: "再実行", key: "t", kind: "outbound", primary: true, typed: { type: "RerunFailedJobs", repo: prCi.repo, pull: prCi.number, as: ME }, done: "再実行" },
      openIn("Checks", prCi.url + "/checks"),
      later, dismiss(`${prCi.repo}#${prCi.number}`),
    ],
  },
  {
    id: "gm-reply", src: "Gmail", icon: "mail", ref: "Gmail", label: reply.subject, at: reply.at, draft: draftText,
    title: reply.subject, reason: "返信待ち", who: reply.from,
    props: [["ソース", "Gmail"], ["差出人", esc(reply.from)], ["スレッド", m(`${reply.messages} 通`)], ["前回の返信", t(reply.lastSentAt)], ["状態", "既読"]],
    quoted: reply.snippet.replace(/\s*=+\s*$/, "").replace(/。\s+/g, "。\n"),
    actions: [
      { label: "返信", key: "Enter", kind: "outbound", primary: true, fromDraft: true, typed: { type: "Reply", thread: reply.threadId, to: reply.from, as: "自分のアドレス" }, done: "返信" },
      { label: "編集", key: "r", kind: "edit" },
      { label: "アーカイブ", key: "e", kind: "reversible", typed: { type: "Archive", thread: reply.threadId, markRead: true }, done: "アーカイブ" },
      later,
    ],
  },
  {
    id: "gm-bundle", src: "Gmail", icon: "mail", ref: "Gmail", label: bundle.subject, at: bundle.last,
    title: bundle.subject, reason: "要確認", who: bundle.from,
    props: [["ソース", "Gmail"], ["差出人", esc(bundle.from)], ["束ねた数", m(`${bundle.messages} 通`)], ["最初", t(bundle.first)], ["最後", t(bundle.last)], ["状態", "未読"]],
    quoted: bundle.snippet.replace(/。\s*/g, "。\n").trim(),
    actions: [
      { label: "アーカイブ", key: "e", kind: "reversible", primary: true, typed: { type: "Archive", threads: bundle.threadIds, markRead: true }, done: "アーカイブ" },
      openIn("Gmail", `https://mail.google.com/mail/u/0/#inbox/${bundle.threadIds[0]}`),
      later,
    ],
  },
  {
    id: "gh-77", src: "GitHub", icon: "issue", ref: `${issue.repo}#${issue.number}`, label: `${issue.repo} #${issue.number}`, at: issue.at,
    title: issue.title, reason: "自分で担当", who: "あなた",
    props: [["リポジトリ", issue.repo], ["作成", "linear[bot]"], ["Linear", `<span class="state--off">未接続</span>`], ["担当にした日", t(issue.assigner.at)]],
    quoted: cleanBody(issue.body, 6),
    actions: [
      { label: "ステータス", key: "Enter", kind: "outbound", primary: true, disabled: true, typed: { type: "SetStatus" } },
      openIn("GitHub", issue.url),
      later, dismiss(`${issue.repo}#${issue.number}`),
    ],
  },
];
items.sort((a, b) => Date.parse(b.at) - Date.parse(a.at));

// ---------- renderers ----------
const keyLabel = (k) => (k === "Enter" ? "↵" : k.toUpperCase());
const wrapTables = (html) => html.replace(/<table class="table">/g, '<div class="table-wrap" tabindex="0" role="region" aria-label="表"><table class="table">').replace(/<\/table>/g, "</table></div>");
const button = (a) => {
  const cls = a.primary ? "btn btn--primary" : "btn";
  const data = `data-kind="${a.kind}" data-key="${esc(a.key)}"${a.typed ? ` data-typed="${attr(a.typed)}"` : ""}${a.done ? ` data-done="${esc(a.done)}"` : ""}${a.fromDraft ? " data-from-draft" : ""}`;
  const k = `<kbd aria-hidden="true">${keyLabel(a.key)}</kbd>`;
  if (a.kind === "open") return `<a class="btn" href="${esc(a.href)}" target="_blank" rel="noopener" ${data}>${ic("out")}${esc(a.label)}${k}</a>`;
  return `<button class="${cls}" type="button" ${data}${a.disabled ? ' aria-disabled="true"' : ""}>${esc(a.label)}${k}</button>`;
};
const props = (p) => `<dl class="props__list">${p.map(([k, v]) => `<div><dt>${esc(k)}</dt><dd>${v}</dd></div>`).join("")}</dl>`;
const splitQ = (q) => { const r = q.match(/^(.*?)（(.*)）$/); return r ? [r[1], r[2]] : [q, null]; };
const questionsBlock = (it) => {
  const qs = it.questions;
  const steps = `<div class="steps" aria-hidden="true">${qs.map((_, i) => `<span${i === 0 ? ' aria-current="step"' : ""}></span>`).join("")}</div>`;
  return steps + qs.map((q, i) => {
    const [head, note] = splitQ(q.question);
    const name = `${it.id}-q${i}`;
    const choices = q.choices ? `<fieldset class="choices"><legend class="visually-hidden">答え</legend>${q.choices.map((c, j) => `<div class="choice"><input type="radio" name="${name}" id="${name}-${j}" value="${j}"><label for="${name}-${j}"><kbd aria-hidden="true">${j + 1}</kbd><span>${esc(c)}</span></label></div>`).join("")}</fieldset>` : "";
    const other = q.choices
      ? `<div class="field"><label for="${name}-other">ほかの答え</label><input class="input" id="${name}-other" name="${name}-other" type="text" autocomplete="off"><p class="field__help" aria-live="polite"></p></div>`
      : `<div class="field"><label for="${name}-other">答え</label><textarea class="input" id="${name}-other" name="${name}-other" rows="3"></textarea><p class="field__help" aria-live="polite"></p></div>`;
    return `<section class="q" data-q="${i}" aria-labelledby="${name}-h"><h2 id="${name}-h">${esc(head)}</h2>${note ? `<p class="q__note">${esc(note)}</p>` : ""}${choices}${other}</section>`;
  }).join("");
};
const whyLine = (it) => `<p class="why"><span class="pill">${esc(it.reason)}</span><span>${esc(it.who)}</span>${t(it.at)}</p>`;
const itemHtml = (it) => `
<article class="item${it.agent ? " item--agent" : ""}" id="${it.id}" data-id="${it.id}" data-at="${esc(it.at)}" data-src="${esc(it.src)}" data-label="${esc(it.label)}" aria-labelledby="${it.id}-title">
  <div class="item__main">
    <h1 id="${it.id}-title">${esc(it.title)}</h1>
    ${whyLine(it)}
    ${it.quoted ? `<blockquote class="body">${esc(it.quoted)}</blockquote>` : ""}
    ${it.questions ? questionsBlock(it) : ""}
    ${it.draft ? `<div class="field draft"><div class="field__row"><label for="${it.id}-draft">下書き</label><span class="field__meta num" data-edit-count aria-live="polite"></span></div><textarea class="input input--draft" id="${it.id}-draft" name="draft" rows="7" data-original="${esc(it.draft)}">${esc(it.draft)}</textarea></div>` : ""}
    <div class="field composer" hidden><label for="${it.id}-comment">コメント</label><textarea class="input" id="${it.id}-comment" name="comment" rows="4"></textarea></div>
    <div class="actions" role="group" aria-label="操作">
      ${it.actions.map(button).join("\n      ")}
    </div>
    <div class="preview-slot"></div>
  </div>
  <aside class="props" aria-label="詳細">${props(it.props)}</aside>
</article>`;
const rowHtml = (it) => `<li class="row" data-for="${it.id}"><a class="row__link" href="#/queue/${it.id}">${ic(it.icon, "ic row__ic")}<span class="row__ref">${esc(it.ref)}</span><span class="row__title">${esc(it.title)}</span><span class="row__reason"><span class="pill">${esc(it.reason)}</span></span><span class="row__who">${esc(it.who)}</span><span class="row__time">${t(it.at, short(it.at))}</span></a></li>`;

// ---------- FYI counts for the replayed day ----------
const today = D.daily.at(-1);
const ghToday = today.ghAction + today.ghSelf + today.ghFyi;
const ghQueuedToday = items.filter((i) => i.src === "GitHub" && md(i.at) === TODAY).length;
const gmToday = today.gmBulk + today.gmOther;

// ---------- metrics ----------
const A = D.analysis;
const self = A.github.reasons.find((r) => r[0] === "author")[1];
const chart = () => {
  const W = 1160, L = 96, R = 12, cols = D.daily.length, cw = (W - L - R) / cols, bw = Math.max(4, cw - 8);
  const rows = [
    { name: "GitHub", h: 110, cap: 40, segs: [["ghAction", "c1"], ["ghFyi", "c2"], ["ghSelf", "c3"]] },
    { name: "Gmail", h: 110, cap: 90, segs: [["gmOther", "c4"], ["gmBulk", "c2"]] },
    { name: "Hermes", h: 48, cap: 14, segs: [["hermes", "c4"]] },
  ];
  let y = 8, out = "";
  for (const row of rows) {
    const base = y + row.h;
    out += `<text class="lbl" x="0" y="${base - 4}">${row.name}</text><line class="axis" x1="${L}" x2="${W - R}" y1="${base + 0.5}" y2="${base + 0.5}"/>`;
    D.daily.forEach((d, i) => {
      let acc = 0;
      const x = L + i * cw + (cw - bw) / 2;
      const sum = row.segs.reduce((s, [k]) => s + d[k], 0);
      for (const [k, cls] of row.segs) {
        const v = d[k]; if (!v) continue;
        const v0 = Math.min(acc, row.cap), v1 = Math.min(acc + v, row.cap);
        acc += v;
        if (v1 <= v0) continue;
        const h0 = (v0 / row.cap) * row.h, h1 = (v1 / row.cap) * row.h;
        out += `<rect class="${cls}" x="${x.toFixed(1)}" y="${(base - h1).toFixed(1)}" width="${bw.toFixed(1)}" height="${(h1 - h0).toFixed(1)}" rx="1.5"><title>${d.date} ${row.name} ${k} ${v}</title></rect>`;
      }
      if (sum > row.cap) out += `<line class="cut" x1="${x - 1}" x2="${x + bw + 1}" y1="${base - row.h + 10}" y2="${base - row.h + 6}"/><text class="v" x="${x + bw + 6}" y="${base - row.h + 12}">${sum}</text>`;
    });
    y = base + 28;
  }
  const ticks = D.daily.map((d, i) => [d, i]).filter(([, i]) => i % 7 === 0 || i === cols - 1);
  out += ticks.map(([d, i]) => `<text class="v" x="${L + i * cw + cw / 2}" y="${y}" text-anchor="middle">${Number(d.date.slice(5, 7))}/${Number(d.date.slice(8))}</text>`).join("");
  return `<svg class="chart" viewBox="0 0 ${W} ${y + 8}" role="img" aria-label="11/18 から 12/15 までの 1 日ごとの流入">${out}</svg>`;
};
const phead = (id, title, tools = "", after = "") => `<header class="phead"><h1 class="phead__title" id="${id}">${title}</h1>${after}${tools ? `<div class="phead__tools">${tools}</div>` : ""}</header>`;
const count = (src) => items.filter((i) => i.src === src).length;
const metricsView = `
<section class="view" data-view="metrics" id="metrics" aria-labelledby="metrics-h">
  ${phead("metrics-h", "流入と計測", `<span class="phead__meta">11/18 から 12/15</span>`)}
  <div class="pbody">
    <dl class="readings">
      <div><dt>GitHub</dt><dd><span class="reading">${n(A.github.notifications)}</span><span class="reading-sub"><span>要対応 ${A.github.needs_action}</span><span>自分の操作 ${self}</span></span></dd></div>
      <div><dt>Gmail</dt><dd><span class="reading">${n(A.gmail.threads)}</span><span class="reading-sub"><span>一括配信 ${n(A.gmail.bulk_threads)}</span><span>返信 ${A.gmail.reaction.replied}</span></span></dd></div>
      <div><dt>Hermes</dt><dd><span class="reading">${D.hermes.events}</span><span class="reading-sub"><span>時間切れ ${D.hermes.outcomes.timed_out ?? 0}</span></span></dd></div>
      <div><dt>キュー</dt><dd><span class="reading">${items.length}</span><span class="reading-sub"><span>GitHub ${count("GitHub")}</span><span>Gmail ${count("Gmail")}</span><span>Hermes ${count("Hermes")}</span></span></dd></div>
    </dl>
    <section class="block" aria-labelledby="daily-h">
      <h2 id="daily-h">1 日ごとの流入</h2>
      ${chart()}
      <ul class="legend"><li><i class="c1"></i>要対応</li><li><i class="c3"></i>自分の操作</li><li><i class="c2"></i>FYI と一括配信</li><li><i class="c4"></i>個別</li></ul>
    </section>
    <section class="block" aria-labelledby="rules-h">
      <h2 id="rules-h">キューに入れないもの</h2>
      <table class="table">
        <thead><tr><th scope="col">規則</th><th scope="col">ソース</th><th scope="col" class="num">件数</th></tr></thead>
        <tbody>
          <tr><td>自分の操作による通知</td><td>GitHub</td><td class="num">${self} / ${A.github.notifications}</td></tr>
          <tr><td>ソース側で完了済み</td><td>GitHub</td><td class="num">${D.github.alreadyClosed} / ${D.github.actionableUnread}</td></tr>
          <tr><td>bot のメンション</td><td>GitHub</td><td class="num">3 / 3</td></tr>
          <tr><td>コミットへのメンション</td><td>GitHub</td><td class="num">2</td></tr>
          <tr><td>担当から外れたもの</td><td>GitHub</td><td class="num">${unassigned.length}</td></tr>
          <tr><td>Linear 由来の Issue</td><td>GitHub</td><td class="num">2</td></tr>
          <tr><td>一括配信</td><td>Gmail</td><td class="num">${n(A.gmail.bulk_threads)} / ${n(A.gmail.threads)}</td></tr>
          <tr><td>同じ差出人と件名</td><td>Gmail</td><td class="num">${bundle.messages} → 1</td></tr>
        </tbody>
      </table>
    </section>
    <section class="block" aria-labelledby="before-h">
      <h2 id="before-h">導入前の反応</h2>
      <table class="table">
        <thead><tr><th scope="col">ソース</th><th scope="col" class="num">返信と回答</th><th scope="col" class="num">既読のみ</th><th scope="col" class="num">未読と時間切れ</th></tr></thead>
        <tbody>
          <tr><td>Gmail</td><td class="num">${A.gmail.reaction.replied}</td><td class="num">${A.gmail.reaction.read_only}</td><td class="num">${n(A.gmail.reaction.unread_ignored)}</td></tr>
          <tr><td>GitHub</td><td class="num">未復元</td><td class="num">${A.github.notifications - A.github.unread}</td><td class="num">${A.github.unread}</td></tr>
          <tr><td>Hermes</td><td class="num">${D.hermes.outcomes.submitted ?? 0}</td><td class="num">なし</td><td class="num">${D.hermes.outcomes.timed_out ?? 0}</td></tr>
        </tbody>
      </table>
    </section>
    <section class="block" aria-labelledby="week-h">
      <h2 id="week-h">1 週間の計測</h2>
      <table class="table">
        <thead><tr><th scope="col">指標</th><th scope="col">基準値</th><th scope="col">いま</th></tr></thead>
        <tbody>
          <tr><td>受信箱ゼロまでの時間</td><td>未計測</td><td class="state--off">記録なし</td></tr>
          <tr><td>Slack と Gmail を直接開いた回数</td><td>未計測</td><td class="state--off">記録なし</td></tr>
          <tr><td>エージェント操作の取り消し率</td><td>なし</td><td class="state--off" data-metric="undo">記録なし</td></tr>
          <tr><td>下書きの編集量</td><td>なし</td><td class="state--off" data-metric="edit">記録なし</td></tr>
        </tbody>
      </table>
    </section>
  </div>
</section>`;

// ---------- sources and settings ----------
const lastGh = D.github.items.map((i) => i.at).sort().pop();
const pend = `<span class="pill pill--quiet" data-pending>未決定</span>`;
const radio = (name, opts) => `<div class="opts">${opts.map(([v, l, dis]) => `<label class="opt"><input type="radio" name="${name}" value="${esc(v)}"${dis ? " disabled" : ""}> ${esc(l)}</label>`).join("")}</div>`;
const check = (name, opts) => `<div class="opts">${opts.map(([v, l]) => `<label class="opt"><input type="checkbox" name="${name}" value="${esc(v)}"> ${esc(l)}</label>`).join("")}</div>`;
const sourcesView = `
<section class="view" data-view="sources" id="sources" aria-labelledby="sources-h">
  ${phead("sources-h", "ソースと設定")}
  <div class="pbody">
    <section class="block block--first" aria-labelledby="src-h">
      <h2 id="src-h">ソース</h2>
      <table class="table">
        <thead><tr><th scope="col">ソース</th><th scope="col">状態</th><th scope="col">認証</th><th scope="col">取り込み</th><th scope="col">位置</th></tr></thead>
        <tbody>
          <tr><td>GitHub</td><td>接続済み</td><td>gh CLI</td><td>ポーリング</td><td>${t(lastGh)}</td></tr>
          <tr><td>Gmail</td><td class="state--warn">クォータ制限</td><td>OAuth</td><td>ポーリング、Pub/Sub pull（実験）</td><td>${t(reply.at)}</td></tr>
          <tr><td>Hermes</td><td>読み取りのみ</td><td>state.db</td><td>未定（実験）</td><td>${t(hq.at, `${md(hq.at)} ${hms(hq.at)}`)}</td></tr>
          <tr><td>Slack</td><td class="state--off">未接続</td><td>ユーザートークン</td><td>Socket Mode（実験）</td><td class="state--off">なし</td></tr>
          <tr><td>Linear</td><td class="state--off">未接続</td><td>API キー</td><td>GraphQL（実験）</td><td class="state--off">なし</td></tr>
          <tr><td>Claude Code</td><td class="state--off">未設定</td><td>フック</td><td>ローカル HTTP</td><td class="state--off">なし</td></tr>
        </tbody>
      </table>
    </section>
    <section class="block" aria-labelledby="decide-h">
      <h2 id="decide-h">決めること</h2>
      <form class="decide" data-settings>
        <fieldset><legend>処理の順番 <span class="pill pill--quiet">未決定</span></legend>${radio("order", [["new", "新しい順"], ["old", "古い順"], ["source", "ソースごと"], ["score", "重要度順", true]])}</fieldset>
        <fieldset><legend>確認なしで実行する操作 ${pend}</legend>${check("auto", [["MarkDone", "外す"], ["Archive", "アーカイブ"], ["Snooze", "あとで"], ["RerunFailedJobs", "CI の再実行"], ["MergePullRequest", "マージ"], ["SubmitReview", "レビューの承認"], ["Reply", "返信"], ["AnswerAgent", "エージェントへの回答"]])}</fieldset>
        <fieldset><legend>元のサービスに反映 ${pend}</legend>${radio("writeback", [["all", "既読と完了を反映"], ["none", "反映しない"], ["per", "ソースごと"]])}</fieldset>
        <fieldset><legend>本文をクラウドの LLM に送る ${pend}</legend>${radio("cloud", [["none", "送らない"], ["meta", "件名と差出人だけ"], ["body", "本文も送る"]])}</fieldset>
        <fieldset><legend>下書きの口調 ${pend}</legend>${radio("tone", [["self", "過去の送信文に寄せる"], ["polite", "丁寧"], ["short", "短く"]])}</fieldset>
        <fieldset><legend>最初に扱う範囲 ${pend}</legend>${check("scope", [["github", "GitHub"], ["gmail", "Gmail"], ["hermes", "Hermes"], ["slack", "Slack"], ["linear", "Linear"], ["claude", "Claude Code"]])}</fieldset>
        <fieldset><legend>配布 ${pend}</legend>${radio("audience", [["me", "自分用"], ["product", "他の人にも配る"]])}</fieldset>
      </form>
    </section>
  </div>
</section>`;

// ---------- log ----------
const logView = `
<section class="view" data-view="log" id="log" aria-labelledby="log-h">
  ${phead("log-h", "監査ログ")}
  <div class="pbody">
    <ol class="trail" data-trail hidden></ol>
    <div class="empty" data-trail-empty>${ic("log", "ic ic--lg")}<p>記録なし</p></div>
  </div>
</section>`;

// ---------- page ----------
const head = (title, desc) => `<!doctype html>
<html lang="ja">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${title}</title>
<meta name="description" content="${desc}">
<script>document.documentElement.classList.add('js');</script>
<link rel="preconnect" href="https://fonts.googleapis.com">
<link rel="preconnect" href="https://fonts.gstatic.com" crossorigin>
<link href="https://fonts.googleapis.com/css2?family=Inter:wght@400;500&family=Noto+Sans+JP:wght@400;500&family=JetBrains+Mono:wght@400&display=swap" rel="stylesheet">
<link rel="stylesheet" href="./app.css">
</head>`;
const navLink = (current, view, icon, label, extra = "") => `<a href="./index.html#/${view}"${current === view ? ' aria-current="page"' : ""}>${ic(icon)}<span class="side__label">${label}</span>${extra}</a>`;
const bar = (current) => `
<a class="skip" href="#main">本文へ移動</a>
<header class="side" data-side>
  <div class="side__top">
    <a class="ws" href="./index.html#/queue" aria-label="kuvert のキュー"><span class="ws__mark" aria-hidden="true">k</span><span class="ws__name">kuvert</span></a>
    <button class="icon-btn side__menu" type="button" aria-expanded="false" aria-controls="side-nav" aria-label="メニュー" data-side-toggle>${ic("menu")}</button>
  </div>
  <nav class="side__nav" id="side-nav" aria-label="画面">
    ${navLink(current, "queue", "inbox", "キュー", `<span class="n" data-count>${items.length}</span>`)}
    ${navLink(current, "log", "log", "監査ログ")}
    ${navLink(current, "metrics", "chart", "流入と計測")}
    ${navLink(current, "sources", "plug", "ソースと設定")}
  </nav>
  <div class="side__foot">
    <p class="replay"><span class="pill pill--quiet">サンプル</span></p>
    <button class="icon-btn" type="button" data-open-keys aria-label="キー操作">${ic("keys")}</button>
  </div>
</header>`;
const keysDialog = `
<dialog class="keys" aria-labelledby="keys-h">
  <h2 id="keys-h">キー操作</h2>
  <dl>
    <dt><kbd>J</kbd><kbd>K</kbd></dt><dd>移動</dd>
    <dt><kbd>↵</kbd><kbd>O</kbd></dt><dd>開く</dd>
    <dt><kbd>U</kbd><kbd>Esc</kbd></dt><dd>一覧へ</dd>
    <dt><kbd>↵</kbd></dt><dd>実行、送る</dd>
    <dt><kbd>Ctrl</kbd><kbd>↵</kbd></dt><dd>入力欄から送る</dd>
    <dt><kbd>Z</kbd></dt><dd>取り消し</dd>
    <dt><kbd>E</kbd></dt><dd>外す</dd>
    <dt><kbd>S</kbd></dt><dd>あとで</dd>
    <dt><kbd>1</kbd><kbd>4</kbd></dt><dd>答えを選ぶ</dd>
    <dt><kbd>G</kbd><kbd>Q</kbd></dt><dd>キュー</dd>
    <dt><kbd>G</kbd><kbd>L</kbd></dt><dd>監査ログ</dd>
    <dt><kbd>G</kbd><kbd>M</kbd></dt><dd>流入と計測</dd>
    <dt><kbd>G</kbd><kbd>S</kbd></dt><dd>ソースと設定</dd>
  </dl>
  <form method="dialog"><button class="btn" type="submit">閉じる<kbd aria-hidden="true">Esc</kbd></button></form>
</dialog>`;
const toast = `
<div class="undo" data-undo role="status" aria-live="polite" hidden>
  <div class="undo__box"><p class="undo__text" data-undo-text></p><button class="btn" type="button" data-undo-btn>取り消す<kbd aria-hidden="true">Z</kbd></button><span class="undo__bar" aria-hidden="true"></span></div>
</div>`;

const index = `${head("kuvert", "自分の判断待ちを 1 件ずつ処理するデスクトップアプリのモック。")}
<body>
${sprite}
<div class="shell">
${bar("queue")}
<main id="main" class="panel">
<section class="view is-active" data-view="queue" id="queue" aria-label="キュー">
  <div class="inbox" data-inbox>
    ${phead("queue-h", "キュー", `
      <fieldset class="seg" data-order>
        <legend class="visually-hidden">並び順</legend>
        <div class="seg__row">
          <input type="radio" name="qorder" id="o-new" value="new" checked><label for="o-new">新しい順</label>
          <input type="radio" name="qorder" id="o-old" value="old"><label for="o-old">古い順</label>
          <input type="radio" name="qorder" id="o-src" value="source"><label for="o-src">ソースごと</label>
        </div>
      </fieldset>`, `<span class="phead__count num" data-count>${items.length}</span>`)}
    <ol class="rows" data-rows aria-labelledby="queue-h">${items.map(rowHtml).join("")}</ol>
    <a class="bundle" href="#/metrics">${ic("stack", "ic row__ic")}<span class="bundle__name">束ねた FYI</span><span class="pill">GitHub ${ghToday - ghQueuedToday}</span><span class="pill">Gmail ${gmToday}</span></a>
    <div class="empty" data-queue-empty hidden>${ic("check", "ic ic--lg")}<p>すべて処理済み</p></div>
  </div>
  <div class="detail" data-detail>
    <header class="phead">
      <nav class="crumbs" aria-label="場所"><a href="#/queue" data-back>キュー</a>${ic("right")}<span data-crumb></span></nav>
      <div class="phead__tools">
        <span class="phead__meta num" data-pos></span>
        <button class="icon-btn" type="button" data-step-item="-1" aria-label="前の項目">${ic("up")}</button>
        <button class="icon-btn" type="button" data-step-item="1" aria-label="次の項目">${ic("down")}</button>
      </div>
    </header>
    <div class="items" data-items>
      ${items.map(itemHtml).join("\n")}
    </div>
  </div>
</section>
${logView}
${metricsView}
${sourcesView}
</main>
</div>
${toast}
${keysDialog}
<script src="./app.js" defer></script>
</body>
</html>
`;
writeFileSync(join(HERE, "index.html"), wrapTables(index));

// ---------- states sheet ----------
const pReview = items.find((i) => i.id === "gh-142");
const approve = pReview.actions[0];
const typedDl = (o) => `<dl class="typed"><dt class="typed__name">${esc(o.type)}</dt>${Object.entries(o).filter(([k]) => k !== "type").map(([k, v]) => `<dt>${esc(k)}</dt><dd>${esc(Array.isArray(v) ? v.join("\n") : v)}</dd>`).join("")}</dl>`;
const spec = (title, body) => `<figure class="specimen"><figcaption>${title}</figcaption><div class="frame">${body}</div></figure>`;
const skelRows = `<div class="skel" aria-hidden="true">${[80, 64, 72, 56, 68].map((w) => `<div class="skel__row"><span class="skel__ic"></span><span class="skel__ref"></span><span style="--w: ${w}%"></span></div>`).join("")}</div><p class="visually-hidden">読み込み中</p>`;
const states = `${head("kuvert 状態", "kuvert の各状態。")}
<body>
${sprite}
<div class="shell">
${bar("")}
<main id="main" class="panel">
<section class="view is-active" aria-labelledby="states-h">
  ${phead("states-h", "状態")}
  <div class="pbody specimens">
    ${spec("読み込み中", skelRows)}
    ${spec("空", `<div class="empty">${ic("check", "ic ic--lg")}<p>すべて処理済み</p></div>`)}
    ${spec("取り込みのエラー", `<div class="alert" role="alert"><p>Gmail のクォータ超過</p><code>HttpError 403: Quota exceeded for quota metric 'Total Query Cost' and limit 'Units per minute per user'</code><div class="actions"><button class="btn" type="button">再試行</button></div></div>`)}
    ${spec("集計のエラー（見本）", `<div class="alert" role="alert"><p>GitHub を読めません</p><code>gh api /notifications: HTTP 401: Bad credentials</code><div class="actions"><a class="btn" href="./index.html#/sources">ソースと設定</a></div></div>`)}
    ${spec("設定のエラー（見本）", `<div class="alert" role="alert"><p>設定を読めません</p><code>sources.json: Unexpected end of JSON input</code><div class="actions"><button class="btn" type="button">作り直す</button></div></div>`)}
    ${spec("確認", `<div class="preview"><h2>確認</h2>${typedDl(approve.typed)}<div class="actions"><button class="btn btn--primary" type="button">送る<kbd aria-hidden="true">↵</kbd></button><button class="btn" type="button">戻る<kbd aria-hidden="true">Esc</kbd></button></div></div>`)}
    ${spec("取り消し猶予", `<div class="undo is-running" style="--grace: 10s"><div class="undo__box"><p class="undo__text">${esc(pReview.label)} 承認<small>7 秒</small></p><button class="btn" type="button">取り消す<kbd aria-hidden="true">Z</kbd></button><span class="undo__bar" aria-hidden="true"></span></div></div>`)}
    ${spec("未送信", `<div class="undo is-settled"><div class="undo__box"><p class="undo__text">未送信<small>${esc(pReview.label)} 承認</small></p><a class="btn" href="./index.html#/log">監査ログ</a></div></div>`)}
    ${spec("送信の失敗（見本）", `<div class="alert" role="alert"><p>${esc(items.find((i) => i.id === "gh-88").label)} を承認できません</p><code>422 Unprocessable Entity: Can not approve your own pull request</code><div class="actions"><button class="btn btn--primary" type="button">マージ<kbd aria-hidden="true">M</kbd></button><button class="btn" type="button">キューに戻す</button></div></div>`)}
    ${spec("ソースで確認済み（見本）", `<div class="verified"><p>${ic("check")}${esc(pReview.label)} 承認済み</p><dl class="trail__steps"><dt>確定</dt><dd>${m("10:41:05")}</dd><dt>送信</dt><dd>${m("10:41:15")}</dd><dt>読み直し</dt><dd class="code">GET /repos/…/pulls/${prReview.number}/reviews  ${esc(ME)} APPROVED</dd></dl></div>`)}
    ${spec("下書きと送信した本文", `<div class="pair"><div class="field"><label for="s-draft">下書き</label><textarea class="input input--draft" id="s-draft" rows="7">${esc(draftText)}</textarea></div><div class="field"><p class="field__label">送信した本文 ${m("10:44:02")}</p><div class="sent-body">${esc(draftText)}</div></div></div>`)}
  </div>
</section>
</main>
</div>
${keysDialog}
<script src="./app.js" defer></script>
</body>
</html>
`;
writeFileSync(join(HERE, "states.html"), states);
console.log(`index.html: ${items.length} items; states.html written`);
