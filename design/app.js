// kuvert mock: routing, the inbox list and the item detail, preview → confirm → undo grace → log.
// Nothing here talks to a source. Every outbound action ends as 未送信.
(() => {
  const $ = (s, el = document) => el.querySelector(s);
  const $$ = (s, el = document) => Array.from(el.querySelectorAll(s));
  const store = {
    get: (k, d) => { try { return JSON.parse(localStorage.getItem(k)) ?? d; } catch { return d; } },
    set: (k, v) => { try { localStorage.setItem(k, JSON.stringify(v)); } catch {} },
  };
  const session = {
    get: (k, d) => { try { return JSON.parse(sessionStorage.getItem(k)) ?? d; } catch { return d; } },
    set: (k, v) => { try { sessionStorage.setItem(k, JSON.stringify(v)); } catch {} },
  };
  const now = () => new Date();
  const hms = (d) => d.toLocaleTimeString("ja-JP", { hour: "2-digit", minute: "2-digit", second: "2-digit", hour12: false });
  const el = (tag, props = {}, ...kids) => {
    const e = document.createElement(tag);
    for (const [k, v] of Object.entries(props)) {
      if (k === "class") e.className = v; else if (k === "text") e.textContent = v; else e.setAttribute(k, v);
    }
    kids.flat().forEach((c) => c != null && e.append(c));
    return e;
  };
  const num = (text) => el("span", { class: "num", text });
  const kbd = (text) => el("kbd", { "aria-hidden": "true", text });

  // ---------- keys dialog and the side panel's menu (both pages) ----------
  const keys = $(".keys");
  $$("[data-open-keys]").forEach((b) => b.addEventListener("click", () => keys?.showModal()));
  const side = $("[data-side]"), sideToggle = $("[data-side-toggle]");
  const setMenu = (open) => { if (!side) return; side.classList.toggle("is-open", open); sideToggle?.setAttribute("aria-expanded", String(open)); };
  sideToggle?.addEventListener("click", () => setMenu(!side.classList.contains("is-open")));
  document.addEventListener("keydown", (e) => { if (e.key === "Escape" && side?.classList.contains("is-open")) { setMenu(false); sideToggle?.focus(); e.stopImmediatePropagation(); } }, true);
  $$(".side__nav a").forEach((a) => a.addEventListener("click", () => setMenu(false)));

  const views = $$("[data-view]");
  if (!views.length) {
    document.addEventListener("keydown", (e) => { if (e.key === "?" && keys && !keys.open) { e.preventDefault(); keys.showModal(); } });
    return;
  }

  // ---------- state ----------
  const items = $$(".item");
  const byId = new Map(items.map((it) => [it.dataset.id, it]));
  const rowById = new Map($$(".row[data-for]").map((r) => [r.dataset.for, r]));
  const gone = new Set();
  const opened = new Set(session.get("kuvert.opened", []));
  let order = store.get("kuvert.order", "new");
  if (!["new", "old", "source"].includes(order)) order = "new";
  let mode = "list";      // "list" | "detail"
  let currentId = null;   // the item open in detail
  let cursorId = null;    // the row selected in the list
  let preview = null;     // { item, action, payload }
  let pending = null;     // { entry, item, outbound, timer, tick }
  let listScroll = 0;
  let log = session.get("kuvert.log", []);
  const saveLog = () => session.set("kuvert.log", log);
  // a grace whose timer died with the page never sent anything
  log.forEach((e) => { if (e.status === "grace") { e.status = "interrupted"; e.settledAt = null; } });
  saveLog();

  const SRC_RANK = { Hermes: 0, GitHub: 1, Gmail: 2 };
  const sorted = () => items.filter((it) => !gone.has(it.dataset.id)).sort((a, b) => {
    const ta = Date.parse(a.dataset.at), tb = Date.parse(b.dataset.at);
    if (order === "old") return ta - tb;
    if (order === "source") return (SRC_RANK[a.dataset.src] - SRC_RANK[b.dataset.src]) || tb - ta;
    return tb - ta;
  });
  const idsInOrder = () => sorted().map((it) => it.dataset.id);

  // ---------- render ----------
  const inbox = $("[data-inbox]"), detail = $("[data-detail]"), rowsEl = $("[data-rows]");
  let shown = "";
  const render = () => {
    const ids = idsInOrder();
    if (!ids.includes(cursorId)) cursorId = ids[0] ?? null;
    if (mode === "detail" && !ids.includes(currentId)) mode = "list";

    // the list
    ids.forEach((id) => {
      const r = rowById.get(id);
      r.hidden = false;
      r.classList.toggle("is-cursor", id === cursorId);
      r.classList.toggle("is-read", opened.has(id));
      rowsEl.append(r);
    });
    rowById.forEach((r, id) => { if (gone.has(id)) { r.hidden = true; r.classList.remove("is-cursor"); } });
    $$("[data-count]").forEach((c) => (c.textContent = String(ids.length)));
    const empty = $("[data-queue-empty]"); if (empty) empty.hidden = ids.length > 0;
    rowsEl.hidden = ids.length === 0;

    // the detail
    items.forEach((it) => it.classList.toggle("is-current", mode === "detail" && it.dataset.id === currentId));
    inbox.classList.toggle("is-hidden", mode === "detail");
    detail.classList.toggle("is-open", mode === "detail");
    if (mode === "detail") {
      const i = ids.indexOf(currentId);
      $("[data-pos]").textContent = `${i + 1} / ${ids.length}`;
      $("[data-crumb]").textContent = byId.get(currentId).dataset.label;
      $('[data-step-item="-1"]').disabled = i <= 0;
      $('[data-step-item="1"]').disabled = i >= ids.length - 1;
    }

    // where the page sits
    const key = mode + ":" + (mode === "detail" ? currentId : "");
    if (key !== shown && $('[data-view="queue"]').classList.contains("is-active")) {
      if (mode === "detail") window.scrollTo({ top: 0 });
      else requestAnimationFrame(() => { window.scrollTo({ top: listScroll }); rowById.get(cursorId)?.scrollIntoView({ block: "nearest" }); });
      shown = key;
    }
    renderLog();
  };

  // ---------- routing ----------
  const route = () => {
    const [, name = "queue", id] = (location.hash.match(/^#\/([a-z]+)(?:\/(.+))?/) || []);
    const view = views.find((v) => v.dataset.view === name) ? name : "queue";
    views.forEach((v) => v.classList.toggle("is-active", v.dataset.view === view));
    $$(".side__nav a").forEach((a) => { if (a.getAttribute("href").endsWith("#/" + view)) a.setAttribute("aria-current", "page"); else a.removeAttribute("aria-current"); });
    setMenu(false);
    if (view === "queue") {
      const open = id && byId.has(id) && !gone.has(id);
      if (open && id !== currentId) cancelPreview();
      if (!open) cancelPreview();
      if (open && mode === "list") listScroll = window.scrollY;
      mode = open ? "detail" : "list";
      if (open) { currentId = id; cursorId = id; opened.add(id); session.set("kuvert.opened", [...opened]); }
      else if (id) history.replaceState(null, "", "#/queue");
    }
    render();
  };
  window.addEventListener("hashchange", route);
  const openItem = (id, replace = false) => {
    if (replace) { history.replaceState(null, "", "#/queue/" + id); route(); } else location.hash = "#/queue/" + id;
  };
  const toList = () => { if (location.hash !== "#/queue") location.hash = "#/queue"; };
  const stepItem = (dir) => {
    const ids = idsInOrder(); const i = ids.indexOf(currentId); const next = ids[i + dir];
    if (next) openItem(next, true);
  };
  $$("[data-step-item]").forEach((b) => b.addEventListener("click", () => stepItem(Number(b.dataset.stepItem))));

  // ---------- the order ----------
  const syncOrderInputs = () => {
    $$('input[name="qorder"]').forEach((r) => (r.checked = r.value === order));
    $$('[data-settings] input[name="order"]').forEach((r) => (r.checked = r.value === order));
  };
  document.addEventListener("change", (e) => {
    const t = e.target;
    if (t.name === "qorder" || (t.name === "order" && t.closest("[data-settings]"))) {
      order = t.value; store.set("kuvert.order", order); syncOrderInputs(); cursorId = null; render();
    }
  });

  // ---------- settings (local only) ----------
  const form = $("[data-settings]");
  if (form) {
    const saved = store.get("kuvert.settings", {});
    $$("input", form).forEach((i) => {
      if (i.name === "order") return;
      const v = saved[i.name];
      if (i.type === "checkbox") i.checked = Array.isArray(v) && v.includes(i.value);
      else i.checked = v === i.value;
    });
    const markPending = () => $$("fieldset", form).forEach((f) => { const p = $("[data-pending]", f); if (p) p.hidden = $$("input", f).some((i) => i.checked); });
    form.addEventListener("change", () => {
      const out = {};
      $$("input", form).forEach((i) => {
        if (i.name === "order") return;
        if (i.type === "checkbox") { out[i.name] ??= []; if (i.checked) out[i.name].push(i.value); }
        else if (i.checked) out[i.name] = i.value;
      });
      store.set("kuvert.settings", out);
      markPending();
    });
    markPending();
  }

  // ---------- agent questions ----------
  const qState = (item) => {
    const qs = $$(".q", item);
    const i = Number(item.dataset.q || 0);
    qs.forEach((q, j) => q.classList.toggle("is-current", j === i));
    $$(".steps span", item).forEach((s, j) => { s.removeAttribute("aria-current"); if (j === i) s.setAttribute("aria-current", "step"); s.classList.toggle("is-done", j < i); });
    const step = $('[data-kind="step"]', item);
    if (step) step.firstChild.textContent = i === qs.length - 1 ? "確認" : "次へ";
    const back = $('[data-kind="step-back"]', item);
    if (back) back.disabled = i === 0;
    return { qs, i };
  };
  items.filter((it) => $(".q", it)).forEach((it) => { it.dataset.q = "0"; qState(it); });
  const answerOf = (q) => {
    const picked = $("input[type=radio]:checked", q);
    const other = $(".input", q);
    return { picked, text: other?.value.trim() || "", label: picked ? picked.nextElementSibling.querySelector("span").textContent : null, other };
  };

  // ---------- draft edits ----------
  const distance = (a, b) => {
    const m = a.length, n = b.length, row = Array.from({ length: n + 1 }, (_, j) => j);
    for (let i = 1; i <= m; i++) { let prev = row[0]; row[0] = i; for (let j = 1; j <= n; j++) { const tmp = row[j]; row[j] = Math.min(row[j] + 1, row[j - 1] + 1, prev + (a[i - 1] === b[j - 1] ? 0 : 1)); prev = tmp; } }
    return row[n];
  };
  $$(".input--draft").forEach((ta) => ta.addEventListener("input", () => {
    const out = ta.parentElement.querySelector("[data-edit-count]");
    const d = distance(ta.dataset.original, ta.value);
    if (out) out.textContent = d ? `${d} 文字変更` : "";
  }));

  // ---------- preview ----------
  function cancelPreview() {
    if (!preview) return;
    const { item } = preview;
    $(".preview-slot", item).replaceChildren();
    $(".actions", item).hidden = false;
    preview = null;
  }
  const openPreview = (item, action, payload) => {
    cancelPreview();
    const typed = { ...JSON.parse(action.dataset.typed || "{}"), ...payload };
    const dl = el("dl", { class: "typed" }, el("dt", { class: "typed__name", text: typed.type }));
    Object.entries(typed).filter(([k]) => k !== "type").forEach(([k, v]) => dl.append(el("dt", { text: k }), el("dd", { text: Array.isArray(v) ? v.join("\n") : String(v) })));
    const confirmBtn = el("button", { class: "btn btn--primary", type: "button" }, "送る", kbd("↵"));
    const backBtn = el("button", { class: "btn", type: "button" }, "戻る", kbd("Esc"));
    confirmBtn.addEventListener("click", confirm);
    backBtn.addEventListener("click", () => { const a = preview?.action; cancelPreview(); a?.focus(); });
    const box = el("section", { class: "preview", "aria-label": "確認" },
      el("h2", { text: "確認" }),
      dl,
      el("div", { class: "actions" }, confirmBtn, backBtn));
    $(".actions", item).hidden = true;
    $(".preview-slot", item).replaceChildren(box);
    preview = { item, action, payload: typed };
    confirmBtn.focus();
  };

  // ---------- commit, undo, settle ----------
  const strip = $("[data-undo]");
  const stripText = $("[data-undo-text]");
  const undoBtn = $("[data-undo-btn]");
  const setStrip = (main, small) => { stripText.replaceChildren(main, small ? el("small", { text: small }) : ""); };
  const targetOf = (item) => item.dataset.label || item.querySelector("h1").textContent;
  const labelOf = (action) => action.dataset.label || action.firstChild?.textContent.trim() || "";

  const settleNow = () => {
    if (!pending) return;
    const { entry, outbound } = pending;
    clearTimeout(pending.timer); clearInterval(pending.tick);
    entry.status = outbound ? "unsent" : "unapplied";
    entry.settledAt = hms(now());
    saveLog();
    pending = null;
    strip.classList.remove("is-running"); strip.classList.add("is-settled");
    undoBtn.hidden = true;
    setStrip(outbound ? "未送信" : "未反映", `${entry.target} ${entry.done}`);
    clearTimeout(strip._hide); strip._hide = setTimeout(() => { strip.hidden = true; }, 6000);
    renderLog();
  };

  const commit = (item, action, payload, outbound) => {
    if (pending) settleNow();
    const grace = outbound ? 10 : 6;
    const typed = { ...JSON.parse(action.dataset.typed || "{}"), ...payload };
    const entry = {
      at: hms(now()), target: targetOf(item), title: item.querySelector("h1").textContent,
      type: typed.type, typed, label: action.dataset.done || labelOf(action), done: action.dataset.done || labelOf(action),
      grace, outbound, status: "grace",
    };
    const draft = $(".input--draft", item);
    if (outbound && action.hasAttribute("data-from-draft") && draft) entry.edit = distance(draft.dataset.original, draft.value);
    log.unshift(entry); saveLog();
    cancelPreview();
    // the item after this one, in the order shown
    const ids = idsInOrder(); const at = ids.indexOf(item.dataset.id);
    const rest = ids.filter((id) => id !== item.dataset.id);
    const following = rest.length ? rest[Math.min(at, rest.length - 1)] : null;
    gone.add(item.dataset.id);
    cursorId = following;
    if (mode === "detail") { if (following) openItem(following, true); else { history.replaceState(null, "", "#/queue"); route(); } }
    else render();
    let left = grace;
    const text = () => setStrip(`${entry.target} ${entry.done}`, `${left} 秒`);
    strip.hidden = false; strip.classList.remove("is-settled"); strip.style.setProperty("--grace", grace + "s");
    strip.classList.remove("is-running"); void strip.offsetWidth; strip.classList.add("is-running");
    undoBtn.hidden = false; clearTimeout(strip._hide);
    text();
    pending = { entry, item, outbound, tick: setInterval(() => { left -= 1; if (left > 0) text(); }, 1000), timer: setTimeout(settleNow, grace * 1000) };
    updateMetrics();
    document.activeElement?.blur();
  };

  const undo = () => {
    if (!pending) return;
    const { entry, item } = pending;
    clearTimeout(pending.timer); clearInterval(pending.tick);
    entry.status = "undone"; entry.settledAt = hms(now()); saveLog();
    pending = null;
    gone.delete(item.dataset.id);
    strip.hidden = true; strip.classList.remove("is-running");
    cursorId = item.dataset.id;
    if (mode === "detail") openItem(item.dataset.id, true); else render();
    updateMetrics();
    document.activeElement?.blur();
  };
  undoBtn?.addEventListener("click", undo);

  const updateMetrics = () => {
    const undone = log.filter((e) => e.status === "undone").length;
    const u = $('[data-metric="undo"]');
    if (u && log.length) { u.textContent = `${undone} / ${log.length}`; u.className = "num"; }
    const edits = log.filter((e) => typeof e.edit === "number" && e.status !== "undone");
    const ed = $('[data-metric="edit"]');
    if (ed && edits.length) { ed.textContent = `${edits.reduce((s, e) => s + e.edit, 0)} 文字`; ed.className = "num"; }
  };

  // ---------- the log ----------
  const STATUS = { grace: "猶予中", interrupted: "中断、未送信", unsent: "未送信", unapplied: "未反映", undone: "取り消し" };
  function renderLog() {
    const trail = $("[data-trail]"), empty = $("[data-trail-empty]");
    if (!trail) return;
    trail.hidden = log.length === 0; empty.hidden = log.length > 0;
    trail.replaceChildren(...log.map((e) => {
      const steps = el("dl", { class: "trail__steps" },
        el("dt", { text: "アクション" }), el("dd", { class: "code", text: e.type }),
        el("dt", { text: "猶予" }), el("dd", {}, num(`${e.grace} 秒`)),
        el("dt", { text: "結果" }), el("dd", {}, STATUS[e.status], e.settledAt ? num(` ${e.settledAt}`) : ""),
        el("dt", { text: "ソースで確認" }), el("dd", { class: "state--off", text: "なし" }));
      if (typeof e.edit === "number") steps.append(el("dt", { text: "下書きの編集" }), el("dd", {}, num(`${e.edit} 文字`)));
      return el("li", { class: "trail__item" },
        el("div", { class: "trail__head" },
          el("time", { class: "num trail__time", text: e.at }),
          el("span", { class: "trail__what" }, e.target),
          el("span", { class: "pill" }, e.label),
          el("span", { class: "trail__status state--off" }, STATUS[e.status])),
        steps);
    }));
  }

  // ---------- actions ----------
  const run = (action) => {
    const item = action.closest(".item");
    if (!item || action.getAttribute("aria-disabled") === "true" || action.disabled) return;
    const kind = action.dataset.kind;
    if (kind === "open") { window.open(action.href, "_blank", "noopener"); return; }
    if (kind === "edit") { $(".input--draft", item)?.focus(); return; }
    if (kind === "compose") { const c = $(".composer", item); c.hidden = false; c.dataset.typed = action.dataset.typed; $("textarea", c).focus(); return; }
    if (kind === "step-back") { item.dataset.q = String(Math.max(0, Number(item.dataset.q) - 1)); qState(item); return; }
    if (kind === "step") {
      const { qs, i } = qState(item);
      const a = answerOf(qs[i]);
      const help = $(".field__help", qs[i]);
      const hasChoices = Boolean($(".choices", qs[i]));
      if (hasChoices && !a.picked && !a.text) {
        a.other.setAttribute("aria-invalid", "true"); a.other.setAttribute("aria-describedby", help.id || (help.id = item.dataset.id + "-h" + i));
        help.textContent = "未回答";
        return;
      }
      a.other?.removeAttribute("aria-invalid"); help.textContent = "";
      if (i < qs.length - 1) { item.dataset.q = String(i + 1); qState(item); $(".q.is-current input, .q.is-current textarea", item)?.focus({ preventScroll: true }); return; }
      const answers = qs.map((q, j) => { const x = answerOf(q); return `${j + 1}. ${x.text || x.label || "おまかせ"}`; });
      const sessionId = item.querySelector(".props dd .num")?.textContent || "";
      const fake = el("button", { "data-typed": JSON.stringify({ type: "AnswerAgent", agent: "hermes", session: sessionId }), "data-done": "回答", "data-label": "回答" });
      item.appendChild(fake); fake.hidden = true;
      openPreview(item, fake, { answers });
      return;
    }
    if (kind === "outbound") {
      const payload = {};
      if (action.hasAttribute("data-from-draft")) payload.body = $(".input--draft", item).value;
      openPreview(item, action, payload);
      return;
    }
    if (kind === "reversible") commit(item, action, {}, false);
  };
  document.addEventListener("click", (e) => {
    const a = e.target.closest(".item .actions [data-kind]");
    if (!a || a.closest(".preview")) return;
    if (a.dataset.kind === "open") return; // the link opens itself
    e.preventDefault(); run(a);
  });
  function confirm() {
    if (!preview) return;
    const { item, action, payload } = preview;
    commit(item, action, payload, true);
  }
  // reversible actions straight from the list: the same buttons the detail shows
  const listAction = (key) => {
    const item = byId.get(cursorId); if (!item) return false;
    const btn = $$(".actions [data-kind=reversible]", item).find((b) => b.dataset.key === key);
    if (!btn) return false;
    run(btn); return true;
  };
  const moveCursor = (dir) => {
    const ids = idsInOrder(); if (!ids.length) return;
    const i = Math.max(0, ids.indexOf(cursorId));
    cursorId = ids[Math.min(ids.length - 1, Math.max(0, i + dir))];
    render();
    rowById.get(cursorId)?.scrollIntoView({ block: "nearest" });
  };

  // ---------- keyboard ----------
  let gPressed = false;
  document.addEventListener("keydown", (e) => {
    if (keys?.open) return;
    const typing = e.target.matches("input[type=text], textarea");
    const inQueue = $('[data-view="queue"]').classList.contains("is-active");
    if (e.key === "Escape") {
      if (preview) { e.preventDefault(); const a = preview.action; cancelPreview(); a?.focus(); }
      else if (typing) e.target.blur();
      else if (inQueue && mode === "detail") { e.preventDefault(); toList(); }
      return;
    }
    if (typing) {
      if (e.key === "Enter" && (e.ctrlKey || e.metaKey) && inQueue) {
        e.preventDefault();
        const item = e.target.closest(".item"); if (!item) return;
        if (preview) return confirm();
        const comp = e.target.closest(".composer");
        if (comp) { const body = e.target.value.trim(); if (!body) return; const fake = el("button", { "data-typed": comp.dataset.typed, "data-done": "コメント", "data-label": "コメント" }); fake.hidden = true; item.appendChild(fake); openPreview(item, fake, { body }); return; }
        const primary = $(".actions .btn--primary", item); if (primary) run(primary);
      }
      return;
    }
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    if (gPressed) { gPressed = false; const map = { q: "queue", l: "log", m: "metrics", s: "sources" }; if (map[e.key]) { e.preventDefault(); location.hash = "#/" + map[e.key]; } return; }
    if (e.key === "g") { gPressed = true; setTimeout(() => (gPressed = false), 1200); return; }
    if (e.key === "?") { e.preventDefault(); keys?.showModal(); return; }
    if (e.key === "z" || e.key === "Z") { if (pending) { e.preventDefault(); undo(); } return; }
    if (!inQueue) return;

    if (mode === "list") {
      if (e.key === "j" || e.key === "k") { e.preventDefault(); moveCursor(e.key === "j" ? 1 : -1); return; }
      if ((e.key === "Enter" || e.key === "o") && !e.target.matches("button, a, input")) { if (cursorId) { e.preventDefault(); openItem(cursorId); } return; }
      if (e.key === "e" || e.key === "s") { if (listAction(e.key)) e.preventDefault(); return; }
      return;
    }

    // detail
    if (preview) { if (e.key === "Enter" && !e.target.matches("button, a")) { e.preventDefault(); confirm(); } return; }
    const item = byId.get(currentId); if (!item) return;
    if (e.key === "u") { e.preventDefault(); toList(); return; }
    if (e.key === "j" || e.key === "k") { e.preventDefault(); stepItem(e.key === "j" ? 1 : -1); return; }
    if (/^[1-9]$/.test(e.key)) {
      const q = $(".q.is-current", item); const r = q && $$("input[type=radio]", q)[Number(e.key) - 1];
      if (r) { e.preventDefault(); r.checked = true; r.focus({ preventScroll: true }); }
      return;
    }
    if (e.key === "Enter") {
      if (e.target.matches("button, a")) return; // native activation
      const primary = $(".actions [data-kind].btn--primary", item); if (primary) { e.preventDefault(); run(primary); } return;
    }
    const btn = $$(".actions [data-kind]", item).find((b) => b.dataset.key === e.key.toLowerCase());
    if (btn) { e.preventDefault(); if (btn.dataset.kind === "open") btn.click(); else run(btn); }
  });

  syncOrderInputs();
  route();
  updateMetrics();
})();
