// kuvert design mock. Renders the sample from sample-data.js; nothing is sent anywhere.
(function () {
  "use strict";

  var S = window.KUVERT_SAMPLE;
  var NOW = Date.parse(S.now);
  var LOADED = Date.now();
  var params = new URLSearchParams(location.search);
  var GRACE_OVERRIDE = params.has("grace") ? Math.max(1, Number(params.get("grace")) || 1) : null;

  // ---------- helpers ----------

  function $(sel, root) { return (root || document).querySelector(sel); }
  function $$(sel, root) { return Array.prototype.slice.call((root || document).querySelectorAll(sel)); }
  function esc(s) {
    return String(s).replace(/[&<>"']/g, function (c) {
      return { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c];
    });
  }

  var ICON = {
    queue: '<path d="M3.5 13h4.25l1.5 2.5h5.5l1.5-2.5h4.25"/><path d="M6 5h12l2.5 8v5a1.5 1.5 0 0 1-1.5 1.5H5A1.5 1.5 0 0 1 3.5 18v-5z"/>',
    log: '<path d="M9 6.5h11M9 12h11M9 17.5h11"/><path d="M4.5 6.5h.01M4.5 12h.01M4.5 17.5h.01"/>',
    chart: '<path d="M5 19.5v-8M11 19.5v-14M17 19.5v-6M3 19.5h18"/>',
    settings: '<path d="M4 7h9M17 7h3M4 17h3M11 17h9"/><circle cx="15" cy="7" r="2"/><circle cx="9" cy="17" r="2"/>',
    github: '<circle cx="6.5" cy="6" r="2.25"/><circle cx="6.5" cy="18" r="2.25"/><circle cx="17.5" cy="18" r="2.25"/><path d="M6.5 8.25v7.5M17.5 15.75V10a3 3 0 0 0-3-3h-3"/><path d="m13.5 5-2 2 2 2"/>',
    gmail: '<rect x="3.5" y="5.5" width="17" height="13" rx="2"/><path d="m4 7.5 8 5.5 8-5.5"/>',
    slack: '<path d="M5 9.5h15M4 14.5h15M10.5 4.5 8.5 19.5M15.5 4.5l-2 15"/>',
    linear: '<circle cx="12" cy="12" r="8"/><path d="M6.5 13 13 6.5M8 15.5 15.5 8M10.5 17.5l7-7"/>',
    claude: '<rect x="3.5" y="4.5" width="17" height="15" rx="2"/><path d="m7.5 9.5 2.5 2.5-2.5 2.5M12.5 14.5h4"/>',
    hermes: '<rect x="4.5" y="8" width="15" height="11" rx="3"/><path d="M12 8V5.5M9.5 12.75v1.5M14.5 12.75v1.5"/><circle cx="12" cy="4.25" r="1.25"/>',
    check: '<path d="m5 12.5 4.5 4.5L19 7.5"/>',
    done: '<circle cx="12" cy="12" r="8"/><path d="m8.5 12.25 2.5 2.5 4.5-5"/>',
    x: '<path d="M6.5 6.5l11 11M17.5 6.5l-11 11"/>',
    clock: '<circle cx="12" cy="12" r="8"/><path d="M12 7.75V12l3 2"/>',
    archive: '<rect x="3.5" y="4.5" width="17" height="4.5" rx="1"/><path d="M5.5 9v8.5a2 2 0 0 0 2 2h9a2 2 0 0 0 2-2V9M10 13h4"/>',
    undo: '<path d="M9 13.5 4.5 9 9 4.5"/><path d="M4.5 9h10a5 5 0 0 1 0 10H11"/>',
    up: '<path d="m6.5 14.5 5.5-5.5 5.5 5.5"/>',
    down: '<path d="m6.5 9.5 5.5 5.5 5.5-5.5"/>',
    right: '<path d="m9.5 6.5 5.5 5.5-5.5 5.5"/>',
    left: '<path d="m14.5 6.5-5.5 5.5 5.5 5.5"/>',
    external: '<path d="M14 4.5h5.5V10M19.5 4.5l-8 8"/><path d="M17.5 14v4.5a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1v-11a1 1 0 0 1 1-1H10"/>',
    search: '<circle cx="11" cy="11" r="6"/><path d="m19.5 19.5-4.25-4.25"/>',
    sun: '<circle cx="12" cy="12" r="3.75"/><path d="M12 3v1.75M12 19.25V21M5.6 5.6l1.25 1.25M17.15 17.15l1.25 1.25M3 12h1.75M19.25 12H21M5.6 18.4l1.25-1.25M17.15 6.85l1.25-1.25"/>',
    moon: '<path d="M19.5 14.25A7.75 7.75 0 1 1 9.75 4.5a6.25 6.25 0 0 0 9.75 9.75z"/>',
    keyboard: '<rect x="2.5" y="6" width="19" height="12" rx="2"/><path d="M6.5 10h.01M10 10h.01M14 10h.01M17.5 10h.01M8 14h8"/>',
    menu: '<path d="M4 7h16M4 12h16M4 17h16"/>',
    alert: '<path d="M12 4.5 3 19.5h18z"/><path d="M12 10v4M12 16.75v.1"/>',
    refresh: '<path d="M19.5 11A7.5 7.5 0 0 0 6.2 7L4.5 8.75"/><path d="M4.5 4.5v4.25h4.25"/><path d="M4.5 13a7.5 7.5 0 0 0 13.3 4l1.7-1.75"/><path d="M19.5 19.5v-4.25h-4.25"/>',
    send: '<path d="M20 4 4 11l6.5 2.5L13 20z"/><path d="m10.5 13.5 4-4"/>',
    thumb: '<path d="M7.5 11v8.5h-3V11zM7.5 11l3.5-6.5a1.75 1.75 0 0 1 3.2 1.3L13.5 9.5h5a1.75 1.75 0 0 1 1.7 2.1l-1.25 6.25a2 2 0 0 1-2 1.65H7.5"/>',
    merge: '<circle cx="6.5" cy="6" r="2.25"/><circle cx="6.5" cy="18" r="2.25"/><circle cx="17.5" cy="12" r="2.25"/><path d="M6.5 8.25v7.5M8 7.75c2 2.75 4.5 4.25 7.25 4.25"/>',
    progress: '<circle cx="12" cy="12" r="8"/><path d="M12 4a8 8 0 0 1 0 16z"/>'
  };

  function ic(name, cls) {
    return '<svg class="ic' + (cls ? " " + cls : "") + '" viewBox="0 0 24 24" aria-hidden="true" focusable="false">' + (ICON[name] || "") + "</svg>";
  }

  var SOURCES = {
    github: { name: "GitHub", icon: "github" },
    gmail: { name: "Gmail", icon: "gmail" },
    slack: { name: "Slack", icon: "slack" },
    linear: { name: "Linear", icon: "linear" },
    claude: { name: "Claude Code", icon: "claude" },
    hermes: { name: "Hermes", icon: "hermes" }
  };
  var SOURCE_ORDER = ["github", "gmail", "slack", "linear", "claude", "hermes"];

  // Typed actions. cat decides which "送る前の確認" setting applies.
  var ACT = {
    approve: { label: "承認", icon: "check", cat: "approve", ok: "承認する", verb: "承認" },
    merge: { label: "マージ", icon: "merge", cat: "approve", ok: "マージする", verb: "マージ" },
    send: { label: "送信", icon: "send", cat: "reply", ok: "送信する", verb: "返信" },
    react: { label: "OK を付ける", icon: "thumb", cat: "reply", ok: "付ける", verb: "リアクション" },
    allow: { label: "許可", icon: "check", cat: "agent", ok: "許可する", verb: "許可" },
    deny: { label: "拒否", icon: "x", key: "d", cat: "agent", ok: "拒否する", verb: "拒否" },
    allowSession: { label: "このセッションでは常に許可", cat: "agent", ok: "常に許可する", verb: "常に許可", quiet: true },
    answer: { label: "回答する", icon: "send", cat: "agent", ok: "回答する", verb: "回答" },
    setStatus: { label: "", icon: "progress", cat: "house", ok: "変更する", verb: "状態を変更" },
    rerun: { label: "失敗したジョブを再実行", icon: "refresh", cat: "house", ok: "再実行する", verb: "再実行" },
    done: { label: "完了", icon: "done", key: "e", cat: "house", ok: "完了にする", verb: "完了" },
    archive: { label: "アーカイブ", icon: "archive", key: "e", cat: "house", ok: "アーカイブする", verb: "アーカイブ" },
    archiveAll: { label: "まとめてアーカイブ", icon: "archive", key: "e", cat: "house", ok: "アーカイブする", verb: "アーカイブ" },
    snooze: { label: "スヌーズ", icon: "clock", key: "s", cat: "house", verb: "スヌーズ", picker: true },
    open: { label: "開く", icon: "external", key: "o", external: true }
  };

  var CONFIRM_CATS = [["reply", "返信とメール"], ["approve", "承認とマージ"], ["agent", "エージェントへの回答"], ["house", "完了・アーカイブ・スヌーズ"]];

  function actLabel(item, id) { return id === "setStatus" ? item.nextStatus : ACT[id].label; }
  function keyFor(item, id) { return item.actions[0] === id ? "a" : ACT[id].key || null; }

  function pad(n) { return (n < 10 ? "0" : "") + n; }
  function jst(ms) { return new Date(ms + 9 * 3600000); }
  function dayIndex(ms) { return Math.floor((ms + 9 * 3600000) / 86400000); }
  function hm(ms) { var d = jst(ms); return d.getUTCHours() + ":" + pad(d.getUTCMinutes()); }
  function md(ms) { var d = jst(ms); return (d.getUTCMonth() + 1) + "/" + d.getUTCDate(); }
  function fmtShort(iso) {
    var t = Date.parse(iso), diff = dayIndex(NOW) - dayIndex(t);
    return diff === 0 ? hm(t) : diff === 1 ? "昨日" : md(t);
  }
  function fmtLong(iso) {
    var t = Date.parse(iso), diff = dayIndex(NOW) - dayIndex(t);
    return (diff === 0 ? "今日 " : diff === 1 ? "昨日 " : md(t) + " ") + hm(t);
  }
  function waitText(iso) {
    var m = Math.max(1, Math.round((NOW - Date.parse(iso)) / 60000));
    return m < 60 ? m + " 分待ち" : m < 1440 ? Math.floor(m / 60) + " 時間待ち" : Math.floor(m / 1440) + " 日待ち";
  }
  function sampleNowIso() { return new Date(NOW + (Date.now() - LOADED)).toISOString(); }

  function levenshtein(a, b) {
    if (a === b) return 0;
    var prev = [], cur = [], i, j;
    for (j = 0; j <= b.length; j++) prev[j] = j;
    for (i = 1; i <= a.length; i++) {
      cur = [i];
      for (j = 1; j <= b.length; j++) {
        cur[j] = Math.min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (a[i - 1] === b[j - 1] ? 0 : 1));
      }
      prev = cur;
    }
    return prev[b.length];
  }

  // ---------- state ----------

  var state = {
    items: S.items.map(function (it) { return Object.assign({}, it, { original: it.draft || "", answers: {} }); }),
    log: S.log.map(function (e, i) { return Object.assign({ id: "seed-" + i }, e); }),
    sources: S.sources.map(function (s) { return Object.assign({}, s); }),
    settings: { grace: 10, confirm: { reply: true, approve: true, agent: false, house: false }, writeBack: true, tone: "丁寧" },
    view: "queue",
    mode: "list",
    filter: "all",
    sort: "new",
    q: "",
    sel: null,
    pending: null,
    seq: 0
  };

  function visibleItems() {
    var q = state.q.trim().toLowerCase();
    var xs = state.items.filter(function (it) {
      if (state.filter !== "all" && it.source !== state.filter) return false;
      if (!q) return true;
      return (it.title + " " + it.ref + " " + it.who + " " + it.reason).toLowerCase().indexOf(q) >= 0;
    });
    xs.sort(function (a, b) {
      if (state.sort === "source") {
        var d = SOURCE_ORDER.indexOf(a.source) - SOURCE_ORDER.indexOf(b.source);
        if (d) return d;
      }
      var t = Date.parse(b.at) - Date.parse(a.at);
      return state.sort === "old" ? -t : t;
    });
    return xs;
  }

  function byId(id) { return state.items.filter(function (it) { return it.id === id; })[0] || null; }
  function current() {
    var it = byId(state.sel);
    return it && visibleItems().indexOf(it) >= 0 ? it : null;
  }

  // ---------- markup (shared with states.html) ----------

  function rowHTML(it, selected) {
    var src = SOURCES[it.source];
    return '<li class="tone-list-cell row" role="option" id="opt-' + esc(it.id) + '" data-id="' + esc(it.id) + '" data-interactive="true" data-selected="' + selected + '" aria-selected="' + selected + '">' +
      ic(src.icon, "row__icon") +
      '<span class="row__main"><span class="row__title">' + esc(it.title) + '</span>' +
      '<span class="row__meta">' + esc(it.reason) + " · " + esc(it.ref) + "</span></span>" +
      '<time class="row__time" datetime="' + esc(it.at) + '">' + esc(fmtShort(it.at)) + "</time></li>";
  }

  function crumbsHTML(it) {
    var parts = [SOURCES[it.source].name].concat(it.crumbs);
    return parts.map(function (p) { return "<span>" + esc(p) + "</span>"; }).join(ic("right"));
  }

  function propsHTML(it) {
    var rows = [["ソース", SOURCES[it.source].name], ["受信", fmtLong(it.at)]].concat(it.props || []);
    return '<dl class="tone-descriptions props">' + rows.map(function (r) {
      var danger = it.destructive && r[1] === it.destructive;
      return "<dt>" + esc(r[0]) + "</dt><dd" + (danger ? ' class="danger"' : "") + ">" + (danger ? ic("alert") : "") + esc(r[1]) + "</dd>";
    }).join("") + "</dl>";
  }

  function threadHTML(msgs) {
    return '<ol class="thread">' + msgs.map(function (m, i) {
      return '<li class="msg" data-old="' + (i < msgs.length - 1) + '"><div class="msg__head"><span class="msg__from">' + esc(m.from) + '</span><time datetime="' + esc(m.at) + '">' + esc(fmtLong(m.at)) + '</time></div><p class="text">' + esc(m.text) + "</p></li>";
    }).join("") + "</ol>";
  }

  function composeHTML(it) {
    var n = levenshtein(it.original, it.draft);
    return '<section class="compose" aria-labelledby="compose-' + esc(it.id) + '">' +
      '<div class="compose__head"><h3 class="block__title" id="compose-' + esc(it.id) + '">返信</h3><span class="tone-badge" data-tone="neutral">下書き</span>' +
      '<span class="compose__meta" data-edit-count>' + (n ? "編集 " + n + " 文字" : "未編集") + "</span></div>" +
      '<textarea class="tone-input" data-draft rows="7" aria-labelledby="compose-' + esc(it.id) + '">' + esc(it.draft) + "</textarea></section>";
  }

  function qaHTML(it) {
    return '<form class="qa" data-qa>' + it.questions.map(function (q, qi) {
      var name = it.id + "-q" + qi;
      if (!q.choices) {
        return '<fieldset><legend>' + esc(q.q) + '</legend><textarea class="tone-input" rows="3" data-free="' + qi + '" aria-label="' + esc(q.q) + '">' + esc(it.answers[qi] || "") + "</textarea></fieldset>";
      }
      return '<fieldset><legend>' + esc(q.q) + "</legend>" + q.choices.map(function (c) {
        var checked = it.answers[qi] === c ? " checked" : "";
        return '<label class="tone-list-cell choice" data-interactive="true"><input type="radio" name="' + esc(name) + '" value="' + esc(c) + '" data-q="' + qi + '"' + checked + "><span>" + esc(c) + "</span></label>";
      }).join("") + "</fieldset>";
    }).join("") + "</form>";
  }

  function unanswered(it) {
    return it.questions.filter(function (q, qi) { return q.choices && !it.answers[qi]; }).length;
  }

  function bodyHTML(it) {
    var out = [];
    if (it.kind === "permission") {
      out.push('<section class="block"><p class="text">' + esc(it.message) + "</p></section>");
      out.push('<section class="block"><h3 class="block__title">実行するコマンド</h3><pre class="command"><code>' + esc(it.command) + "</code></pre></section>");
    }
    if (it.body) out.push('<section class="block"><h3 class="block__title">本文</h3><p class="text quote">' + esc(it.body) + "</p></section>");
    if (it.files) {
      out.push('<section class="block"><h3 class="block__title">変更したファイル</h3><ul class="files">' + it.files.map(function (f) { return "<li>" + esc(f) + "</li>"; }).join("") + "</ul></section>");
    }
    if (it.checks) {
      out.push('<section class="block"><h3 class="block__title">チェック</h3><ul class="checks">' + it.checks.map(function (c) {
        return '<li data-ok="' + c.ok + '">' + ic(c.ok ? "check" : "x") + '<span class="visually-hidden">' + (c.ok ? "成功" : "失敗") + "</span><span>" + esc(c.name) + "</span>" + (c.note ? '<span class="checks__note">' + esc(c.note) + "</span>" : "") + "</li>";
      }).join("") + (it.checksMore ? '<li class="checks__more">' + ic("check") + "<span>ほか " + it.checksMore + " 件成功</span></li>" : "") + "</ul></section>");
    }
    if (it.bundle) {
      out.push('<section class="block"><h3 class="block__title">スレッド</h3><ul class="bundle">' + it.bundle.map(function (b) {
        return "<li><span>" + esc(b.subject) + '</span><time datetime="' + esc(b.at) + '">' + esc(fmtShort(b.at)) + "</time></li>";
      }).join("") + "</ul></section>");
    }
    if (it.thread) out.push('<section class="block"><h3 class="block__title">スレッド</h3>' + threadHTML(it.thread) + "</section>");
    if (it.questions) out.push(qaHTML(it));
    if (it.draft !== undefined) out.push(composeHTML(it));
    return out.join("");
  }

  function buttonHTML(it, id, variant) {
    var a = ACT[id], label = actLabel(it, id), key = keyFor(it, id);
    var disabled = (id === "answer" && unanswered(it)) || (id === "send" && !it.draft.trim());
    var title = label + (key ? " (" + key.toUpperCase() + ")" : "") + (id === "send" || id === "answer" ? " · Ctrl+Enter" : "");
    return '<button class="tone-btn" type="button" data-variant="' + variant + '" data-size="sm" data-act="' + id + '" title="' + esc(title) + '"' +
      (key ? ' aria-keyshortcuts="' + key.toUpperCase() + '"' : "") + (disabled ? " disabled" : "") + ">" +
      (a.icon ? ic(a.icon) : "") + "<span>" + esc(label) + "</span>" +
      (key ? '<kbd class="btn-key" aria-hidden="true">' + key.toUpperCase() + "</kbd>" : "") + "</button>";
  }

  function actionsHTML(it) {
    var main = [], tail = [];
    it.actions.forEach(function (id, i) {
      var a = ACT[id];
      if (a.external) tail.push(buttonHTML(it, id, "ghost"));
      else if (a.quiet) tail.unshift(buttonHTML(it, id, "ghost"));
      else main.push(buttonHTML(it, id, i === 0 ? "primary" : "secondary"));
    });
    if (it.questions) {
      var left = unanswered(it);
      main.splice(1, 0, '<span class="act-meta" data-qa-left>' + (left ? "未回答 " + left : "") + "</span>");
    }
    return main.join("") + (tail.length ? '<span class="act-spacer"></span>' + tail.join("") : "");
  }

  function detailHTML(it, pos) {
    var src = SOURCES[it.source];
    return '<div class="detail__bar">' +
      '<button class="tone-btn" type="button" data-variant="ghost" data-size="icon-sm" data-back aria-label="キューに戻る" title="キューに戻る (Esc)">' + ic("left") + "</button>" +
      '<nav class="crumbs" aria-label="場所">' + crumbsHTML(it) + "</nav>" +
      (pos ? '<span class="detail__pos">' + pos.i + " / " + pos.n + "</span>" +
        '<button class="tone-btn" type="button" data-variant="ghost" data-size="icon-sm" data-step="-1" aria-label="前の項目" title="前へ (K)">' + ic("up") + "</button>" +
        '<button class="tone-btn" type="button" data-variant="ghost" data-size="icon-sm" data-step="1" aria-label="次の項目" title="次へ (J)">' + ic("down") + "</button>" : "") +
      "</div>" +
      '<div class="detail__scroll"><article class="detail" tabindex="-1" aria-labelledby="detail-title" data-detail-article>' +
      '<div class="detail__main"><header class="detail__head"><h2 class="detail__title" id="detail-title">' + esc(it.title) + "</h2>" +
      '<div class="why">' + ic(src.icon) + '<span class="why__text">' + esc(it.why) + '</span><span class="why__wait">' + esc(waitText(it.at)) + "</span></div>" +
      '<div class="detail__actions">' + actionsHTML(it) + "</div></header>" +
      bodyHTML(it) + "</div>" +
      '<aside class="detail__aside" aria-label="プロパティ">' + propsHTML(it) + "</aside>" +
      "</article></div>";
  }

  function zeroHTML(count) {
    return '<div class="zero">' + ic("done") + '<p class="zero__title">受信箱ゼロ</p>' +
      (count ? '<span class="kpi__sub">' + count + " 件を処理 · " + esc(hm(Date.parse(sampleNowIso()))) + "</span>" : "") + "</div>";
  }

  function toastHTML(entry, left) {
    return '<div class="tone-toast toast" data-mounted="true" role="status">' +
      '<span class="toast__text"><span class="toast__verb">' + esc(entry.verb) + "</span> · " + esc(entry.target) +
      ' <span class="toast__left" data-left>あと ' + left + " 秒</span></span>" +
      '<button class="tone-btn" type="button" data-variant="ghost" data-size="sm" data-undo title="取り消す (Z)" aria-keyshortcuts="Z">' + ic("undo") + '<span>取り消す</span><kbd class="tone-kbd">Z</kbd></button></div>';
  }

  function bannerHTML(src) {
    return '<div class="tone-callout banner" data-tone="neutral" role="status">' + ic("alert", "banner__icon") +
      '<span class="banner__text"><span class="banner__title">' + esc(SOURCES[src.id].name) + ' から取得できません</span><span class="banner__meta">' + esc(hm(Date.parse(src.since))) + " から · " + esc(src.error) + "</span></span>" +
      '<button class="tone-btn" type="button" data-variant="secondary" data-size="sm" data-reconnect="' + esc(src.id) + '">再接続</button></div>';
  }

  function hydrateIcons(root) {
    $$("[data-icon]", root).forEach(function (el) {
      el.outerHTML = ic(el.getAttribute("data-icon"));
    });
  }

  window.KuvertUI = {
    ic: ic, esc: esc, ICON: ICON, SOURCES: SOURCES, rowHTML: rowHTML, detailHTML: detailHTML,
    zeroHTML: zeroHTML, toastHTML: toastHTML, bannerHTML: bannerHTML, hydrateIcons: hydrateIcons, fmtLong: fmtLong, state: state
  };

  if (document.body.getAttribute("data-page") === "states") return;

  // ---------- rendering ----------

  var el = {
    side: $("[data-side]"), scrim: $("[data-side-scrim]"),
    list: $("[data-list]"), listEmpty: $("[data-list-empty]"), banners: $("[data-banners]"), detail: $("[data-detail]"),
    queue: $(".queue"), search: $("[data-search]"), toasts: $("[data-toasts]"),
    confirm: $("#confirm"), snooze: $("#snooze"), keys: $("#keys")
  };

  function brokenSources() { return state.sources.filter(function (s) { return s.state !== "ok"; }); }

  function renderNav() {
    $$("[data-view-link]").forEach(function (a) {
      var v = a.getAttribute("data-view-link");
      var on = v === state.view && (v !== "queue" || state.filter === "all");
      a.classList.toggle("tone-nav-item-active", on);
      if (on) a.setAttribute("aria-current", "page"); else a.removeAttribute("aria-current");
    });
    var counts = { all: state.items.length };
    state.items.forEach(function (it) { counts[it.source] = (counts[it.source] || 0) + 1; });
    $$('[data-count="all"]').forEach(function (n) { n.textContent = counts.all || ""; });
    var broken = brokenSources().map(function (s) { return s.id; });
    $("[data-nav-sources]").innerHTML = SOURCE_ORDER.map(function (k) {
      var on = state.view === "queue" && state.filter === k;
      var bad = broken.indexOf(k) >= 0;
      return '<li><a href="#/queue" data-filter="' + k + '"' + (on ? ' class="tone-nav-item-active" aria-current="true"' : "") + ">" +
        ic(SOURCES[k].icon) + "<span>" + SOURCES[k].name + "</span>" +
        (bad ? ic("alert", "nav__alert") + '<span class="visually-hidden">取得できません</span>' : "") +
        '<span class="nav__count">' + (counts[k] || "") + "</span></a></li>";
    }).join("");
  }

  function renderList() {
    var xs = visibleItems();
    if (!xs.some(function (it) { return it.id === state.sel; })) state.sel = xs.length ? xs[0].id : null;
    var html = "", lastSrc = null;
    xs.forEach(function (it) {
      if (state.sort === "source" && it.source !== lastSrc) {
        html += '<li class="list__group" role="presentation">' + esc(SOURCES[it.source].name) + "</li>";
        lastSrc = it.source;
      }
      html += rowHTML(it, it.id === state.sel);
    });
    el.list.innerHTML = html;
    el.list.hidden = !xs.length;
    if (state.sel) el.list.setAttribute("aria-activedescendant", "opt-" + state.sel); else el.list.removeAttribute("aria-activedescendant");
    $('[data-count="visible"]').textContent = xs.length;
    el.banners.innerHTML = brokenSources().filter(function (s) { return state.filter === "all" || state.filter === s.id; }).map(bannerHTML).join("");
    var processed = state.log.filter(function (e) { return e.live && e.state !== "undone"; }).length;
    el.listEmpty.hidden = !!xs.length;
    el.listEmpty.innerHTML = xs.length ? "" : (state.items.length
      ? '<div class="tone-empty-state"><span>一致する項目はありません</span><button class="tone-btn" type="button" data-variant="secondary" data-size="sm" data-reset-filter>絞り込みを解除</button></div>'
      : zeroHTML(processed));
    $$("[data-sort]").forEach(function (b) { b.setAttribute("aria-checked", String(b.getAttribute("data-sort") === state.sort)); });
    var row = state.sel && document.getElementById("opt-" + state.sel);
    if (row) row.scrollIntoView({ block: "nearest" });
  }

  function renderDetail() {
    var it = current();
    if (state.mode !== "detail" || !it) {
      state.mode = "list";
      el.detail.innerHTML = "";
    } else {
      var xs = visibleItems();
      el.detail.innerHTML = detailHTML(it, { i: xs.indexOf(it) + 1, n: xs.length });
    }
    el.queue.setAttribute("data-mode", state.mode);
  }

  function renderQueue() { renderNav(); renderList(); renderDetail(); }

  function stateCell(e) {
    var map = { pending: ["clock", "猶予中"], done: ["check", "確定"], undone: ["undo", "取り消し"] };
    var m = map[e.state];
    return '<span class="state-cell" data-state="' + e.state + '">' + ic(m[0]) + "<span>" + m[1] + "</span></span>";
  }

  function renderLog() {
    var rows = state.log.map(function (e) {
      return '<tr data-log-id="' + esc(e.id) + '"><td class="num">' + esc(fmtLong(e.at)) + "</td><td>" + esc(e.verb) + "</td><td>" + esc(e.target) + '</td><td><span class="cell-src">' + ic(SOURCES[e.source].icon) + esc(SOURCES[e.source].name) + "</span></td><td>" + stateCell(e) + "</td><td>なし</td></tr>";
    }).join("");
    $("[data-log]").innerHTML = '<div class="tone-table-wrap"><table class="tone-table"><thead><tr><th class="num">時刻</th><th>操作</th><th>対象</th><th>ソース</th><th>状態</th><th>外部への反映</th></tr></thead><tbody>' + rows + "</tbody></table></div>";
  }

  function median(xs) { var s = xs.slice().sort(function (a, b) { return a - b; }); var m = s.length >> 1; return s.length % 2 ? s[m] : Math.round((s[m - 1] + s[m]) / 2); }

  function renderMetrics() {
    var d = S.daily, totals = d.map(function (x) { return x.total; });
    var sum = function (f) { return d.reduce(function (a, x) { return a + f(x); }, 0); };
    var needsPct = Math.round((sum(function (x) { return x.needs; }) / sum(function (x) { return x.total; })) * 100);
    var first = Date.parse(d[0].date + "T00:00:00+09:00"), last = Date.parse(d[d.length - 1].date + "T00:00:00+09:00");
    $("[data-metrics-range]").textContent = md(first) + " – " + md(last) + " · " + d.length + " 日";
    var kpis = [
      ["1 日の流入", median(totals) + " 件", d.length + " 日の中央値"],
      ["要対応の割合", needsPct + "%", median(d.map(function (x) { return x.needs; })) + " 件 / 日"],
      ["対象単位に束ねた件数", median(d.map(function (x) { return x.targets; })) + " 件 / 日", "束ねる前 " + median(totals) + " 件"],
      ["受信箱ゼロまで", S.baselineInboxZeroMin + " 分", d.length + " 日の中央値"]
    ];
    var max = Math.max.apply(null, totals);
    var bars = d.map(function (x) {
      return '<div class="bar" data-h="' + (x.total / max) * 100 + '" data-n="' + (x.total ? (x.needs / x.total) * 100 : 0) + '" title="' + md(Date.parse(x.date + "T00:00:00+09:00")) + " · " + x.total + " 件（要対応 " + x.needs + "）" + '"><span class="bar__needs"></span><span class="bar__fyi"></span></div>';
    }).join("");
    var axis = [0, 7, 14, 21, 27].map(function (i) { return "<span>" + md(Date.parse(d[i].date + "T00:00:00+09:00")) + "</span>"; }).join("");
    var per = SOURCE_ORDER.map(function (k) {
      var total = sum(function (x) { return x.bySource[k]; });
      return '<tr><td><span class="cell-src">' + ic(SOURCES[k].icon) + SOURCES[k].name + '</span></td><td class="num">' + (total / d.length).toFixed(1) + '</td><td class="num">' + total + '</td><td class="num">' + Math.round((total / sum(function (x) { return x.total; })) * 100) + "%</td></tr>";
    }).join("");
    $("[data-metrics]").innerHTML =
      '<div class="kpis">' + kpis.map(function (k) {
        return '<div class="tone-card kpi"><span class="kpi__label">' + k[0] + '</span><span class="kpi__value">' + k[1] + '</span><span class="kpi__sub">' + k[2] + "</span></div>";
      }).join("") + "</div>" +
      '<section class="section chart" aria-labelledby="chart-title"><div class="chart__head"><h2 class="section__title" id="chart-title">日ごとの内訳</h2>' +
      '<ul class="legend"><li><span class="swatch swatch--needs"></span>要対応</li><li><span class="swatch swatch--fyi"></span>そのほか</li></ul></div>' +
      '<div class="bars" role="img" aria-label="' + d.length + ' 日間の流入。最大 ' + max + ' 件">' + bars + '</div><div class="axis">' + axis + "</div></section>" +
      '<section class="section" aria-labelledby="per-title"><h2 class="section__title" id="per-title">ソースごと</h2>' +
      '<div class="tone-table-wrap"><table class="tone-table"><thead><tr><th>ソース</th><th class="num">1 日平均</th><th class="num">' + d.length + ' 日計</th><th class="num">割合</th></tr></thead><tbody>' + per + "</tbody></table></div></section>";
    $$(".bar", $("[data-metrics]")).forEach(function (b) {
      b.style.setProperty("--h", b.getAttribute("data-h") + "%");
      b.style.setProperty("--n", b.getAttribute("data-n") + "%");
    });
  }

  function selectHTML(label, setting, opts, selected) {
    return '<span class="select"><select aria-label="' + esc(label) + '" data-setting="' + esc(setting) + '">' + opts.map(function (o) {
      return "<option" + (o === selected ? " selected" : "") + ">" + esc(o) + "</option>";
    }).join("") + "</select>" + ic("down", "select__chevron") + "</span>";
  }

  function switchHTML(label, setting, on) {
    return '<button class="tone-switch" type="button" role="switch" aria-checked="' + on + '" data-checked="' + on + '" aria-label="' + esc(label) + '" data-switch="' + esc(setting) + '"><span class="tone-switch-thumb"></span></button>';
  }

  function settingsRow(name, sub, end, icon) {
    return '<div class="tone-settings-row"><div class="settings-row__lead">' + (icon ? ic(icon) : "") + '<div class="settings-row__text"><span class="settings-row__name">' + esc(name) + "</span>" + (sub ? '<span class="settings-row__via">' + esc(sub) + "</span>" : "") + '</div></div><div class="settings-row__end">' + end + "</div></div>";
  }

  function renderSettings() {
    var set = state.settings;
    var conn = state.sources.map(function (s) {
      var src = SOURCES[s.id];
      var status = s.state === "ok"
        ? '<span class="conn" data-state="ok">' + ic("check") + "接続済み</span>"
        : '<span class="conn" data-state="auth">' + ic("alert") + '再認証が必要</span><button class="tone-btn" type="button" data-variant="secondary" data-size="sm" data-reconnect="' + esc(s.id) + '">再接続</button>';
      return settingsRow(src.name, s.via, status, src.icon);
    }).join("");
    var confirmRows = CONFIRM_CATS.map(function (c) {
      return settingsRow(c[1], "", selectHTML(c[1], "confirm:" + c[0], ["毎回確認", "確認しない"], set.confirm[c[0]] ? "毎回確認" : "確認しない"));
    }).join("");
    var behaviour = [
      settingsRow("片付けたら元のサービスでも既読にする", "", switchHTML("片付けたら元のサービスでも既読にする", "writeBack", set.writeBack)),
      settingsRow("取り消しの猶予", "", selectHTML("取り消しの猶予", "grace", ["5 秒", "10 秒", "30 秒"], set.grace + " 秒")),
      settingsRow("下書きの口調", "", selectHTML("下書きの口調", "tone", ["丁寧", "簡潔"], set.tone))
    ].join("");
    $("[data-settings]").innerHTML =
      '<section class="section" aria-labelledby="set-conn"><h2 class="section__title" id="set-conn">接続</h2><div class="tone-settings-group">' + conn + "</div></section>" +
      '<section class="section" aria-labelledby="set-confirm"><h2 class="section__title" id="set-confirm">送る前の確認</h2><div class="tone-settings-group">' + confirmRows + "</div></section>" +
      '<section class="section" aria-labelledby="set-behaviour"><h2 class="section__title" id="set-behaviour">動作</h2><div class="tone-settings-group">' + behaviour + "</div></section>";
  }

  function renderView() {
    $$("[data-view]").forEach(function (v) { v.hidden = v.getAttribute("data-view") !== state.view; });
    renderNav();
    if (state.view === "queue") renderQueue();
    if (state.view === "log") renderLog();
    if (state.view === "metrics") renderMetrics();
    if (state.view === "settings") renderSettings();
  }

  // ---------- routing ----------

  function readHash() {
    var parts = location.hash.replace(/^#\/?/, "").split("/");
    state.view = ["queue", "log", "metrics", "settings"].indexOf(parts[0]) >= 0 ? parts[0] : "queue";
    if (state.view === "queue") {
      var id = parts[1] ? decodeURIComponent(parts[1]) : null;
      if (id && byId(id)) { state.sel = id; state.mode = "detail"; } else state.mode = "list";
    }
    renderView();
  }

  function syncHash() {
    var h = state.view !== "queue" ? "#/" + state.view : "#/queue" + (state.mode === "detail" && state.sel ? "/" + encodeURIComponent(state.sel) : "");
    if (location.hash !== h) history.replaceState(null, "", h);
  }

  function go(view) {
    closeSide();
    state.view = view;
    if (view === "queue") state.mode = "list";
    renderView();
    syncHash();
    if (view === "queue") focusList();
  }

  // ---------- selection ----------

  function select(id) {
    state.sel = id;
    renderList();
    if (state.mode === "detail") renderDetail();
    syncHash();
  }

  function openDetail(id) {
    if (id) state.sel = id;
    if (!current()) return;
    state.mode = "detail";
    renderList();
    renderDetail();
    syncHash();
    var art = $("[data-detail-article]", el.detail);
    if (art) art.focus({ preventScroll: true });
  }

  function backToList() {
    state.mode = "list";
    renderDetail();
    renderList();
    syncHash();
    focusList();
  }

  function step(delta) {
    var xs = visibleItems();
    if (!xs.length) return;
    var i = xs.findIndex(function (it) { return it.id === state.sel; });
    var n = Math.min(xs.length - 1, Math.max(0, (i < 0 ? 0 : i) + delta));
    if (state.mode === "detail") openDetail(xs[n].id); else select(xs[n].id);
  }

  function focusList() {
    if (state.mode === "detail") {
      var art = $("[data-detail-article]", el.detail);
      if (art) art.focus({ preventScroll: true });
      return;
    }
    el.list.focus({ preventScroll: true });
  }

  function focusField() {
    var target = $("[data-draft]", el.detail) || $(".qa input, .qa textarea", el.detail) || $(".detail__actions .tone-btn:not([disabled])", el.detail);
    if (target) target.focus();
  }

  // ---------- actions ----------

  function needsConfirm(it, id) {
    var a = ACT[id];
    if (a.picker || a.external) return false;
    if (it.destructive && (id === "allow" || id === "allowSession")) return true;
    return !!state.settings.confirm[a.cat];
  }

  function confirmSpec(it, id) {
    var a = ACT[id];
    if (it.confirm && id === it.actions[0]) return it.confirm;
    var rows = [["操作", actLabel(it, id)], ["対象", it.ref]];
    if (it.destructive) rows.push(["破壊的変更", it.destructive]);
    return { title: actLabel(it, id), rows: rows };
  }

  function run(id, extra) {
    var it = current();
    if (!it || it.actions.indexOf(id) < 0) return;
    var a = ACT[id];
    if (a.external) return; // a real app opens the source; the mock stays put
    if (id === "answer" && unanswered(it)) return;
    if (id === "send" && !it.draft.trim()) return;
    if (a.picker && !extra) return openSnooze(it);
    if (needsConfirm(it, id)) return openConfirm(it, id);
    commit(it, id, extra);
  }

  function openConfirm(it, id) {
    var a = ACT[id], spec = confirmSpec(it, id);
    $("#confirm-title").textContent = spec.title;
    $("[data-confirm-rows]").innerHTML = spec.rows.map(function (r) {
      var danger = it.destructive && r[1] === it.destructive;
      return "<dt>" + esc(r[0]) + "</dt><dd" + (danger ? ' class="danger"' : "") + ">" + (danger ? ic("alert") : "") + esc(r[1]) + "</dd>";
    }).join("");
    var text = $("[data-confirm-text]");
    text.hidden = id !== "send";
    text.textContent = id === "send" ? it.draft : "";
    var ok = $("[data-confirm-ok]");
    ok.textContent = a.ok;
    ok.setAttribute("title", a.ok + " (Ctrl+Enter)");
    el.confirm.dataset.item = it.id;
    el.confirm.dataset.act = id;
    el.confirm.returnValue = "";
    el.confirm.showModal();
    ok.focus();
  }

  el.confirm.addEventListener("close", function () {
    var it = byId(el.confirm.dataset.item);
    if (el.confirm.returnValue === "ok" && it) commit(it, el.confirm.dataset.act);
    else focusList();
  });

  function snoozeOptions() {
    var dow = jst(NOW).getUTCDay(), toMon = ((8 - dow) % 7) || 7;
    return [["1 時間後", hm(NOW + 3600000)], ["今夜", "20:00"], ["明日の朝", md(NOW + 86400000) + " 9:00"], ["来週", md(NOW + toMon * 86400000) + " 9:00"]];
  }

  function openSnooze(it) {
    $("[data-snooze-options]").innerHTML = snoozeOptions().map(function (o, i) {
      return '<button class="tone-btn" type="submit" data-variant="ghost" value="' + i + '" title="' + esc(o[0]) + " (" + (i + 1) + ')"><span>' + esc(o[0]) + '</span><span class="menu__time">' + esc(o[1]) + "</span></button>";
    }).join("");
    el.snooze.dataset.item = it.id;
    el.snooze.returnValue = "";
    el.snooze.showModal();
    $("[data-snooze-options] .tone-btn").focus();
  }

  el.snooze.addEventListener("close", function () {
    var v = el.snooze.returnValue;
    var it = byId(el.snooze.dataset.item);
    if (v !== "" && v !== "cancel" && it) commit(it, "snooze", snoozeOptions()[Number(v)][0]);
    else focusList();
  });

  el.snooze.addEventListener("keydown", function (e) {
    var n = Number(e.key);
    if (n >= 1 && n <= 4) { e.preventDefault(); el.snooze.close(String(n - 1)); }
  });

  function commit(it, id, extra) {
    finalizePending();
    var a = ACT[id];
    var visIndex = visibleItems().indexOf(it);
    var index = state.items.indexOf(it);
    state.items.splice(index, 1);
    var entry = {
      id: "e" + ++state.seq, at: sampleNowIso(), verb: a.verb + (extra ? "（" + extra + "）" : ""),
      target: it.ref, source: it.source, state: "pending", live: true,
      text: id === "send" ? it.draft : id === "answer" ? answersText(it) : null
    };
    state.log.unshift(entry);
    var rest = visibleItems();
    state.sel = rest.length ? rest[Math.min(visIndex, rest.length - 1)].id : null;
    if (!state.sel) state.mode = "list";
    var grace = GRACE_OVERRIDE || state.settings.grace;
    state.pending = { entry: entry, item: it, index: index, endsAt: Date.now() + grace * 1000, timer: null };
    state.pending.timer = setInterval(tick, 200);
    el.toasts.innerHTML = toastHTML(entry, grace);
    renderView();
    syncHash();
    focusList();
  }

  function answersText(it) {
    return it.questions.map(function (q, qi) { return q.q + " " + (it.answers[qi] || "—"); }).join("\n");
  }

  function tick() {
    var p = state.pending;
    if (!p) return;
    var left = Math.ceil((p.endsAt - Date.now()) / 1000);
    var node = $("[data-left]", el.toasts);
    if (node) node.textContent = "あと " + Math.max(left, 0) + " 秒";
    if (left <= 0) finalizePending();
  }

  function finalizePending() {
    var p = state.pending;
    if (!p) return;
    clearInterval(p.timer);
    p.entry.state = "done";
    state.pending = null;
    el.toasts.innerHTML = "";
    if (state.view === "log") renderLog();
    if (state.view === "queue" && !state.items.length) renderList();
  }

  function undo() {
    var p = state.pending;
    if (!p) return;
    clearInterval(p.timer);
    state.items.splice(p.index, 0, p.item);
    p.entry.state = "undone";
    state.pending = null;
    el.toasts.innerHTML = "";
    state.sel = p.item.id;
    if (state.view !== "queue") { renderView(); return; }
    renderQueue();
    syncHash();
    focusList();
  }

  // ---------- side panel (narrow windows) ----------

  function openSide() {
    el.side.setAttribute("data-open", "true");
    el.scrim.hidden = false;
    var first = $(".tone-nav-item-active", el.side) || $("a", el.side);
    if (first) first.focus();
  }

  function closeSide() {
    if (el.side.getAttribute("data-open") !== "true") return;
    el.side.removeAttribute("data-open");
    el.scrim.hidden = true;
  }

  // ---------- theme ----------

  function paintThemeButton() {
    var dark = document.documentElement.classList.contains("dark");
    var b = $("[data-theme-toggle]");
    b.innerHTML = ic(dark ? "sun" : "moon");
    b.setAttribute("aria-pressed", String(dark));
  }

  function toggleTheme() {
    var dark = !document.documentElement.classList.contains("dark");
    document.documentElement.classList.toggle("dark", dark);
    try { localStorage.setItem("kuvert-theme", dark ? "dark" : "light"); } catch (e) { /* storage blocked */ }
    paintThemeButton();
  }

  // ---------- events ----------

  document.addEventListener("click", function (e) {
    var t = e.target.closest("button, a, li.row");
    if (!t) return;
    if (t.matches("li.row")) { openDetail(t.getAttribute("data-id")); return; }
    if (t.hasAttribute("data-act")) { run(t.getAttribute("data-act")); return; }
    if (t.hasAttribute("data-step")) { step(Number(t.getAttribute("data-step"))); return; }
    if (t.hasAttribute("data-back")) { backToList(); return; }
    if (t.hasAttribute("data-undo")) { undo(); return; }
    if (t.hasAttribute("data-sort")) { state.sort = t.getAttribute("data-sort"); renderList(); return; }
    if (t.hasAttribute("data-reconnect")) {
      state.sources.forEach(function (s) { if (s.id === t.getAttribute("data-reconnect")) s.state = "ok"; });
      renderView();
      return;
    }
    if (t.hasAttribute("data-filter")) {
      e.preventDefault();
      state.filter = t.getAttribute("data-filter");
      state.sel = null;
      go("queue");
      return;
    }
    if (t.hasAttribute("data-view-link")) {
      e.preventDefault();
      var v = t.getAttribute("data-view-link");
      if (v === "queue" && state.filter !== "all") { state.filter = "all"; state.sel = null; }
      go(v);
      return;
    }
    if (t.hasAttribute("data-reset-filter")) { state.filter = "all"; state.q = ""; el.search.value = ""; renderQueue(); return; }
    if (t.hasAttribute("data-switch")) {
      var on = t.getAttribute("aria-checked") !== "true";
      t.setAttribute("aria-checked", String(on));
      t.setAttribute("data-checked", String(on));
      state.settings[t.getAttribute("data-switch")] = on;
      return;
    }
    if (t.hasAttribute("data-theme-toggle")) { toggleTheme(); return; }
    if (t.hasAttribute("data-open-keys")) { openKeys(); return; }
    if (t.hasAttribute("data-side-open")) { openSide(); return; }
    if (t.hasAttribute("data-side-close")) { closeSide(); return; }
  });

  el.scrim.addEventListener("click", closeSide);

  $("[data-settings]").addEventListener("change", function (e) {
    var key = e.target.getAttribute("data-setting");
    if (!key) return;
    var v = e.target.value;
    if (key === "grace") state.settings.grace = parseInt(v, 10);
    else if (key === "tone") state.settings.tone = v;
    else if (key.indexOf("confirm:") === 0) state.settings.confirm[key.slice(8)] = v === "毎回確認";
  });

  el.search.addEventListener("input", function () {
    state.q = el.search.value;
    renderList();
  });

  el.detail.addEventListener("input", function (e) {
    var it = current();
    if (!it) return;
    if (e.target.matches("[data-draft]")) {
      it.draft = e.target.value;
      var n = levenshtein(it.original, it.draft);
      $("[data-edit-count]", el.detail).textContent = n ? "編集 " + n + " 文字" : "未編集";
      var send = $('[data-act="send"]', el.detail);
      if (send) send.disabled = !it.draft.trim();
    }
    if (e.target.matches("[data-free]")) it.answers[e.target.getAttribute("data-free")] = e.target.value;
  });

  el.detail.addEventListener("change", function (e) {
    var it = current();
    if (!it || !e.target.matches("input[type=radio][data-q]")) return;
    it.answers[e.target.getAttribute("data-q")] = e.target.value;
    var left = unanswered(it);
    $("[data-qa-left]", el.detail).textContent = left ? "未回答 " + left : "";
    $('[data-act="answer"]', el.detail).disabled = left > 0;
  });

  var KEYS = [
    [["J", "↓"], "次の項目"], [["K", "↑"], "前の項目"], [["Enter"], "開く"], [["Esc"], "キューに戻る"],
    [["A"], "主な操作"], [["E"], "完了・アーカイブ"], [["S"], "スヌーズ"], [["D"], "拒否"], [["R"], "下書きを編集"],
    [["Ctrl", "Enter"], "送信・回答"], [["Z"], "取り消す"], [["/"], "絞り込む"],
    [["G", "Q"], "キュー"], [["G", "L"], "監査ログ"], [["G", "M"], "流入"], [["G", "S"], "設定"], [["?"], "キーボード操作"]
  ];

  function openKeys() {
    $("[data-keys]").innerHTML = KEYS.map(function (k) {
      return "<dt>" + k[0].map(function (x) { return '<kbd class="tone-kbd">' + esc(x) + "</kbd>"; }).join("") + "</dt><dd>" + esc(k[1]) + "</dd>";
    }).join("");
    el.keys.showModal();
  }

  el.keys.addEventListener("close", focusList);

  var gPrefix = 0;

  document.addEventListener("keydown", function (e) {
    var openDialog = $("dialog[open]");
    if (openDialog) {
      if (openDialog === el.confirm && e.key === "Enter" && (e.ctrlKey || e.metaKey)) { e.preventDefault(); el.confirm.close("ok"); }
      return;
    }
    if (e.key === "Enter" && (e.ctrlKey || e.metaKey) && state.view === "queue") {
      e.preventDefault();
      var primary = current();
      if (primary) run(primary.actions[0]);
      return;
    }
    var t = e.target;
    if (t.matches && t.matches("input[type=radio]") && e.key.indexOf("Arrow") === 0) return; // native radio navigation
    var typing = t.matches && t.matches("textarea, select, input:not([type=radio]):not([type=checkbox])");
    if (typing) {
      if (e.key === "Escape") {
        e.preventDefault();
        if (t === el.search && el.search.value) { el.search.value = ""; state.q = ""; renderList(); }
        t.blur();
        focusList();
      } else if (e.key === "Enter" && t === el.search) {
        e.preventDefault();
        focusList();
      }
      return;
    }
    if (e.ctrlKey || e.metaKey || e.altKey) return;

    if (e.key === "Escape") {
      if (el.side.getAttribute("data-open") === "true") { closeSide(); return; }
      if (state.view === "queue" && state.mode === "detail") backToList();
      return;
    }

    var k = e.key.length === 1 ? e.key.toLowerCase() : e.key;
    if (gPrefix && Date.now() - gPrefix < 1200) {
      gPrefix = 0;
      var dest = { q: "queue", l: "log", m: "metrics", s: "settings" }[k];
      if (dest) { e.preventDefault(); go(dest); }
      return;
    }
    if (k === "g") { gPrefix = Date.now(); return; }
    if (e.key === "?") { e.preventDefault(); openKeys(); return; }
    if (k === "z") { e.preventDefault(); undo(); return; }
    if (state.view !== "queue") return;

    var it = current();
    if (k === "j" || e.key === "ArrowDown") { e.preventDefault(); step(1); return; }
    if (k === "k" || e.key === "ArrowUp") { e.preventDefault(); step(-1); return; }
    if (k === "/") { e.preventDefault(); if (state.mode === "detail") backToList(); el.search.focus(); el.search.select(); return; }
    if (!it) return;
    if (e.key === "Enter") {
      if (t.closest && t.closest("button, a")) return;
      e.preventDefault();
      if (state.mode === "list") openDetail(it.id); else focusField();
      return;
    }
    if (k === "a") { e.preventDefault(); run(it.actions[0]); return; }
    if (k === "r") {
      if (it.draft === undefined) return;
      e.preventDefault();
      if (state.mode !== "detail") openDetail(it.id);
      var d = $("[data-draft]", el.detail);
      if (d) d.focus();
      return;
    }
    var byKey = it.actions.filter(function (id) { return ACT[id].key === k; })[0];
    if (byKey) { e.preventDefault(); run(byKey); }
  });

  window.addEventListener("hashchange", readHash);

  hydrateIcons(document);
  $("[data-side-close]").innerHTML = ic("x");
  $$("[data-side-open]").forEach(function (b) { b.innerHTML = ic("menu"); });
  $("[data-open-keys]").innerHTML = ic("keyboard");
  paintThemeButton();
  readHash();
  focusList();
})();
