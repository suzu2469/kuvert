// Drives index.html and states.html in headless Chrome over the DevTools
// protocol (no npm dependencies) and checks the flows the mock promises.
//   node design/test/flow.mjs            CHROME_PATH=<chrome> to override
//   KUVERT_SHOTS=<dir> node design/test/flow.mjs   also saves screenshots
import { spawn } from "node:child_process";
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const DESIGN = resolve(HERE, "..");
const SHOTS = process.env.KUVERT_SHOTS ? resolve(process.env.KUVERT_SHOTS) : null;
const CHROME = process.env.CHROME_PATH || {
  win32: "C:/Program Files/Google/Chrome/Application/chrome.exe",
  darwin: "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
}[process.platform] || "google-chrome";
const URL_PLAIN = pathToFileURL(join(DESIGN, "index.html")).href;
const URL_INDEX = URL_PLAIN + "?grace=1"; // 1-second undo window so the tests do not wait
const URL_STATES = pathToFileURL(join(DESIGN, "states.html")).href;

let passed = 0, failed = 0;
function check(name, ok, detail = "") {
  if (ok) { passed++; console.log("PASS " + name); }
  else { failed++; console.log("FAIL " + name + (detail ? " — " + detail : "")); }
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// ---------- minimal CDP client ----------

async function launch() {
  const profile = mkdtempSync(join(tmpdir(), "kuvert-cdp-"));
  const proc = spawn(CHROME, ["--headless=new", "--remote-debugging-port=0", `--user-data-dir=${profile}`,
    "--no-first-run", "--no-default-browser-check", "--disable-extensions", "--allow-file-access-from-files", "about:blank"],
    { stdio: ["ignore", "ignore", "pipe"] });
  const wsUrl = await new Promise((res, rej) => {
    let buf = "";
    const to = setTimeout(() => rej(new Error("Chrome did not start: " + CHROME)), 20000);
    proc.stderr.on("data", (d) => {
      buf += d;
      const m = buf.match(/DevTools listening on (ws:\/\/\S+)/);
      if (m) { clearTimeout(to); res(m[1]); }
    });
    proc.on("error", rej);
  });
  const ws = new WebSocket(wsUrl);
  await new Promise((r, j) => { ws.onopen = r; ws.onerror = j; });
  let id = 0;
  const waiters = new Map(), listeners = new Set();
  ws.onmessage = (ev) => {
    const m = JSON.parse(ev.data);
    if (m.id && waiters.has(m.id)) {
      const w = waiters.get(m.id); waiters.delete(m.id);
      m.error ? w.rej(new Error(m.error.message)) : w.res(m.result);
    } else listeners.forEach((f) => f(m));
  };
  const send = (method, params = {}, sessionId) => new Promise((res, rej) => {
    const i = ++id; waiters.set(i, { res, rej });
    ws.send(JSON.stringify({ id: i, method, params, sessionId }));
  });
  const close = async () => {
    try { await send("Browser.close"); } catch { /* already gone */ }
    ws.close();
    await sleep(300);
    try { rmSync(profile, { recursive: true, force: true }); } catch { /* locked on Windows */ }
  };
  return { send, listeners, close };
}

const KEYS = {
  Enter: { code: "Enter", vk: 13, text: "\r" }, Escape: { code: "Escape", vk: 27 },
  ArrowDown: { code: "ArrowDown", vk: 40 }, ArrowUp: { code: "ArrowUp", vk: 38 },
  "/": { code: "Slash", vk: 191, text: "/" }, "?": { code: "Slash", vk: 191, text: "?", mods: 8 },
};

async function page(b, w = 1440, h = 900) {
  const { targetId } = await b.send("Target.createTarget", { url: "about:blank" });
  const { sessionId } = await b.send("Target.attachToTarget", { targetId, flatten: true });
  const s = (m, p) => b.send(m, p, sessionId);
  const errors = [];
  b.listeners.add((m) => {
    if (m.sessionId !== sessionId) return;
    if (m.method === "Runtime.exceptionThrown") errors.push(m.params.exceptionDetails.exception?.description || m.params.exceptionDetails.text);
    if (m.method === "Runtime.consoleAPICalled" && m.params.type === "error") errors.push(m.params.args.map((a) => a.value ?? a.description).join(" "));
    if (m.method === "Log.entryAdded" && m.params.entry.level === "error") errors.push(m.params.entry.text);
  });
  await s("Runtime.enable"); await s("Page.enable"); await s("Log.enable");
  await s("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: "light" }] });
  const p = {
    errors,
    async size(width, height, mobile = false) { await s("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile }); },
    async go(url) {
      await s("Page.navigate", { url: "about:blank" }); // a hash-only change would keep the old state
      await sleep(50);
      await s("Page.navigate", { url });
      for (let i = 0; i < 100; i++) { await sleep(50); if ((await p.eval("document.readyState")) === "complete") break; }
      await sleep(120);
    },
    async eval(expr) {
      const r = await s("Runtime.evaluate", { expression: expr, returnByValue: true, awaitPromise: true });
      if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description || r.exceptionDetails.text);
      return r.result.value;
    },
    async key(key, mods = 0) {
      const k = KEYS[key];
      if (k) {
        const m = mods | (k.mods || 0);
        await s("Input.dispatchKeyEvent", { type: k.text ? "keyDown" : "rawKeyDown", key, code: k.code, windowsVirtualKeyCode: k.vk, text: m & 2 ? undefined : k.text, modifiers: m });
        await s("Input.dispatchKeyEvent", { type: "keyUp", key, code: k.code, windowsVirtualKeyCode: k.vk, modifiers: m });
      } else {
        const vk = key.toUpperCase().charCodeAt(0);
        await s("Input.dispatchKeyEvent", { type: "keyDown", key, code: /[a-z]/i.test(key) ? "Key" + key.toUpperCase() : "Digit" + key, text: key, windowsVirtualKeyCode: vk, modifiers: mods });
        await s("Input.dispatchKeyEvent", { type: "keyUp", key, windowsVirtualKeyCode: vk, modifiers: mods });
      }
      await sleep(60);
    },
    async type(text) { await s("Input.insertText", { text }); await sleep(60); },
    async click(sel) {
      const box = await p.eval(`(() => { const e = document.querySelector(${JSON.stringify(sel)}); if (!e) return null; e.scrollIntoView({block:"nearest"}); const r = e.getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; })()`);
      if (!box) throw new Error("no element " + sel);
      for (const type of ["mousePressed", "mouseReleased"]) await s("Input.dispatchMouseEvent", { type, x: box[0], y: box[1], button: "left", clickCount: 1 });
      await sleep(80);
    },
    async shot(name) {
      if (!SHOTS) return;
      mkdirSync(SHOTS, { recursive: true });
      const { data } = await s("Page.captureScreenshot", { format: "png" });
      writeFileSync(join(SHOTS, name + ".png"), Buffer.from(data, "base64"));
    },
    async setSetting(key, value) {
      await p.eval(`(() => { const s = document.querySelector('[data-setting="${key}"]'); s.value = ${JSON.stringify(value)}; s.dispatchEvent(new Event("change", { bubbles: true })); })()`);
    },
    text: (sel) => p.eval(`(document.querySelector(${JSON.stringify(sel)})||{}).textContent||""`),
    count: (sel) => p.eval(`document.querySelectorAll(${JSON.stringify(sel)}).length`),
    visible: (sel) => p.eval(`(() => { const e = document.querySelector(${JSON.stringify(sel)}); return !!e && e.offsetWidth > 0 && e.offsetHeight > 0; })()`),
    mode: () => p.eval(`document.querySelector('.queue').getAttribute('data-mode')`),
    selected: () => p.eval(`(document.querySelector('.row[data-selected="true"]')||{}).dataset?.id||null`),
    dialogOpen: (id) => p.eval(`document.getElementById(${JSON.stringify(id)}).open`),
    items: () => p.eval(`window.KuvertUI.state.items.length`),
    log: () => p.eval(`window.KuvertUI.state.log.filter(e => e.live).map(e => ({ verb: e.verb, state: e.state, text: e.text }))`),
  };
  await p.size(w, h);
  return p;
}

// ---------- tests ----------

const b = await launch();
try {
  const p = await page(b);

  // load: the whole list first
  await p.go(URL_INDEX);
  check("index: html lang is ja", (await p.eval("document.documentElement.lang")) === "ja");
  check("index: 9 items in the queue", (await p.count(".row")) === 9);
  check("index: lands on the list, not an item", (await p.mode()) === "list" && !(await p.visible(".detail-pane")));
  check("index: newest item is selected first", (await p.selected()) === "cc-migrate");
  const font = await p.eval("getComputedStyle(document.body).fontFamily");
  check("index: Japanese font stack (no Simplified Chinese face first)", /Yu Gothic UI|Hiragino Sans/.test(font) && !/^"?(PingFang SC|Microsoft YaHei)/.test(font), font.slice(0, 80));
  check("index: list has keyboard focus on load", await p.eval("document.activeElement.matches('[data-list]')"));
  check("index: a source that cannot be fetched shows in the queue", (await p.text("[data-banners]")).includes("Linear から取得できません"));
  check("index: and in the sidebar", (await p.count('[data-filter="linear"] .nav__alert')) === 1);
  await p.shot("01-queue");

  // j / k on the list, Enter opens, Esc returns
  await p.key("j");
  check("j: moves to the next row", (await p.selected()) === "gh-142");
  await p.key("k");
  check("k: moves back", (await p.selected()) === "cc-migrate");
  await p.key("ArrowDown");
  check("↓: moves like j", (await p.selected()) === "gh-142");
  await p.key("Enter");
  check("Enter: opens the selected item", (await p.mode()) === "detail" && (await p.text("#detail-title")) === "トークンの有効期限を設定から読む" && !(await p.visible(".list-pane")));
  check("detail: why-now line under the title", (await p.text(".why")).includes("mika-dev がレビューを依頼") && (await p.text(".why__wait")) === "35 分待ち");
  check("detail: properties sit in their own column", await p.visible(".detail__aside .props"));
  check("detail: buttons carry their key", (await p.text('[data-act="approve"] .btn-key')) === "A" && (await p.text('[data-act="done"] .btn-key')) === "E");
  await p.shot("02-detail");
  await p.key("j");
  check("j in an item: opens the next item", (await p.mode()) === "detail" && (await p.text("#detail-title")) === "v2.4 リリースノートの確認");
  await p.key("k");
  await p.key("Escape");
  check("Esc: back to the list, selection kept", (await p.mode()) === "list" && (await p.selected()) === "gh-142" && (await p.eval("document.activeElement.matches('[data-list]')")));

  // confirm, cancel
  await p.key("a");
  check("a on a review: opens the confirm dialog", await p.dialogOpen("confirm"));
  check("confirm: shows who is notified", (await p.text("[data-confirm-rows]")).includes("mika-dev"));
  await p.shot("03-confirm");
  await p.key("Escape");
  check("Esc: closes the dialog without acting", !(await p.dialogOpen("confirm")) && (await p.count(".row")) === 9 && (await p.log()).length === 0);

  // confirm, then undo within the grace period
  await p.key("a");
  await p.key("Enter", 2);
  check("Ctrl+Enter in the dialog: commits", (await p.count(".row")) === 8);
  check("commit: selection moves to the next row", (await p.selected()) === "sl-release");
  check("commit: undo toast is shown", (await p.text("[data-toasts]")).includes("取り消す"));
  check("commit: audit log holds it as pending", (await p.log())[0]?.state === "pending");
  await p.shot("04-toast");
  await p.key("z");
  check("z: restores the item", (await p.count(".row")) === 9 && (await p.selected()) === "gh-142");
  check("z: log records the undo", (await p.log())[0]?.state === "undone");
  check("z: toast is gone", (await p.count("[data-toasts] .toast")) === 0);

  // confirm with Enter on the focused button, let the grace period pass
  await p.key("a");
  check("confirm: the confirm button has focus", await p.eval("document.activeElement.matches('[data-confirm-ok]')"));
  await p.key("Enter");
  await sleep(1400);
  check("grace period: entry becomes confirmed", (await p.log())[0]?.state === "done");
  check("grace period: toast closes", (await p.count("[data-toasts] .toast")) === 0);

  // destructive agent command: always confirmed, even with agent answers set to 確認しない
  await p.go(URL_INDEX + "#/queue/cc-migrate");
  check("hash: deep link opens the item", (await p.mode()) === "detail" && (await p.selected()) === "cc-migrate");
  check("destructive: DROP is a flagged property", (await p.text(".props dd.danger")).includes("DROP TABLE 1 件"));
  check("destructive: 常に許可 sits apart as a quiet button", await p.eval("!!document.querySelector('.act-spacer ~ [data-act=allowSession][data-variant=ghost]')"));
  await p.key("a");
  check("destructive: 許可 opens the confirm dialog", (await p.dialogOpen("confirm")) && (await p.text("[data-confirm-rows]")).includes("DROP TABLE 1 件"));
  await p.shot("05-destructive");
  await p.key("Escape");
  check("destructive: cancelling leaves it queued", (await p.items()) === 9 && (await p.log()).length === 0);
  await p.key("d");
  check("d: 拒否 needs no dialog", !(await p.dialogOpen("confirm")) && (await p.log())[0]?.verb === "拒否");

  // reply: edit the draft, send what was edited, move on to the next item
  await p.go(URL_INDEX + "#/queue/gm-meeting");
  check("reply: draft starts unedited", (await p.text("[data-edit-count]")) === "未編集");
  await p.key("r");
  check("r: focuses the draft", await p.eval("document.activeElement.matches('[data-draft]')"));
  await p.eval("(() => { const t = document.querySelector('[data-draft]'); t.selectionStart = t.selectionEnd = t.value.length; })()");
  await p.type("\n追伸です");
  check("reply: edit count follows the draft", (await p.text("[data-edit-count]")) === "編集 5 文字");
  await p.shot("06-compose");
  await p.key("Enter", 2);
  check("Ctrl+Enter in the draft: confirm shows the edited text", (await p.text("[data-confirm-text]")).includes("追伸です"));
  await p.click("[data-confirm-ok]");
  const sent = (await p.log())[0];
  check("reply: the confirmed text is what was edited", sent?.verb === "返信" && sent.text.includes("追伸です"));
  check("reply: the next item opens", (await p.mode()) === "detail" && (await p.text("#detail-title")) === "通知設定が保存されない");

  // agent question: answer needs every choice
  await p.go(URL_INDEX + "#/queue/hm-db");
  check("answer: disabled until each choice is picked", await p.eval("document.querySelector('[data-act=answer]').disabled"));
  await p.click('.qa input[value="今夜 22 時"]');
  await p.click('.qa input[value="7 日残して削除"]');
  check("answer: enabled once picked", !(await p.eval("document.querySelector('[data-act=answer]').disabled")));
  await p.shot("07-clarify");
  await p.key("a");
  const answered = (await p.log())[0];
  check("a on a focused radio: answers without a dialog", answered?.verb === "回答" && answered.text.includes("今夜 22 時") && !(await p.dialogOpen("confirm")));

  // archive needs no dialog; snooze picks a time
  await p.go(URL_INDEX + "#/queue/gm-billing");
  await p.key("e");
  check("e: archives without a dialog", (await p.items()) === 8 && (await p.log())[0]?.verb === "アーカイブ");
  await p.go(URL_INDEX + "#/queue/ln-214");
  await p.key("s");
  check("s: opens the snooze menu", await p.dialogOpen("snooze"));
  await p.shot("08-snooze");
  await p.key("3");
  check("snooze: number key picks the option", (await p.log())[0]?.verb === "スヌーズ（明日の朝）");

  // CI item
  await p.go(URL_INDEX + "#/queue/gh-305");
  check("ci: failing checks are listed", (await p.count('.checks [data-ok="false"]')) === 2);
  await p.shot("09-ci");

  // settings drive the flow: undo window and confirmation
  await p.go(URL_PLAIN);
  await p.key("j"); await p.key("e");
  check("grace: default undo window is 10 seconds", (await p.text("[data-left]")) === "あと 10 秒");
  await p.key("z");
  await p.key("g"); await p.key("s");
  await p.setSetting("grace", "30 秒");
  await p.setSetting("confirm:agent", "毎回確認");
  await p.key("g"); await p.key("q");
  await p.key("j"); await p.key("e");
  check("grace: the setting changes the undo window", (await p.text("[data-left]")) === "あと 30 秒");
  await p.key("z");
  await p.key("k"); await p.key("k");
  check("settings: back on the first row", (await p.selected()) === "cc-migrate");
  await p.key("d");
  check("confirm setting: agent answers now ask first", await p.dialogOpen("confirm"));
  await p.key("Escape");

  // filter, search, sort
  await p.go(URL_INDEX);
  await p.click('[data-filter="github"]');
  check("sidebar: source filter keeps only that source", (await p.count(".row")) === 3 && (await p.eval("[...document.querySelectorAll('.row')].every(r => r.querySelector('.row__meta').textContent.includes('example-org'))")));
  check("sidebar: the filter is marked current", await p.eval("document.querySelector('[data-filter=github]').getAttribute('aria-current') === 'true' && !document.querySelector('[data-view-link=queue]').classList.contains('tone-nav-item-active')"));
  check("sidebar: banner only for the filtered source", (await p.count("[data-banners] .banner")) === 0);
  await p.click('[data-view-link="queue"]');
  check("sidebar: キュー clears the filter", (await p.count(".row")) === 9);
  await p.key("/");
  check("/: focuses the search box", await p.eval("document.activeElement.matches('[data-search]')"));
  await p.type("DB");
  check("search: narrows the list", (await p.count(".row")) === 2);
  await p.key("Escape");
  check("search: Esc clears it and returns to the list", (await p.count(".row")) === 9 && (await p.eval("document.activeElement.matches('[data-list]')")));
  await p.click('[data-sort="old"]');
  check("sort: oldest first", (await p.eval("document.querySelector('.row').dataset.id")) === "gm-billing");
  await p.click('[data-sort="source"]');
  check("sort: by source groups the rows", (await p.count(".list__group")) === 6 && (await p.text(".list__group")) === "GitHub");

  // other views
  await p.key("g"); await p.key("l");
  check("g l: audit log view", await p.eval("!document.querySelector('[data-view=log]').hidden"));
  check("log: never claims anything was sent", !/送りました|送信しました|送信済み|送信完了/.test(await p.text("[data-log]")));
  await p.shot("10-log");
  await p.key("g"); await p.key("m");
  check("g m: inflow view with 28 days", (await p.count(".bar")) === 28 && (await p.count(".kpi")) === 4);
  check("inflow: bars have height", await p.eval("[...document.querySelectorAll('.bar')].filter(b => b.getBoundingClientRect().height > 4).length >= 20"));
  check("inflow: chart title differs from the KPI labels", !(await p.eval("[...document.querySelectorAll('.kpi__label')].some(l => l.textContent === document.getElementById('chart-title').textContent)")));
  await p.shot("11-metrics");
  await p.key("g"); await p.key("s");
  check("g s: settings view", (await p.count("[data-settings] .tone-settings-row")) === 13);
  await p.click("[data-switch]");
  check("settings: switch toggles", (await p.eval("document.querySelector('[data-switch]').getAttribute('aria-checked')")) === "false");
  check("settings: expired source is flagged", (await p.text("[data-settings]")).includes("再認証が必要"));
  await p.shot("12-settings");
  await p.click('[data-settings] [data-reconnect="linear"]');
  check("reconnect: settings row turns connected", !(await p.text("[data-settings]")).includes("再認証が必要"));
  await p.key("g"); await p.key("q");
  check("reconnect: queue banner and sidebar alert clear", (await p.count("[data-banners] .banner")) === 0 && (await p.count(".nav__alert")) === 0);
  await p.key("?");
  check("?: keyboard reference opens", (await p.count("[data-keys] dt")) >= 15);
  await p.shot("13-keys");
  await p.key("Escape");
  check("keyboard reference: Esc closes", !(await p.dialogOpen("keys")));

  // chrome carries no explanatory sentences (list and item)
  const CHROME_SEL = "[...document.querySelectorAll('.side, .pane__head, .banners, .detail__bar, .detail__actions, .page__head')].map(e => e.textContent).join(' ')";
  const chromeList = await p.eval(CHROME_SEL);
  await p.key("Enter");
  const chromeItem = await p.eval(CHROME_SEL);
  check("chrome: no explanatory sentences", !/[。]/.test(chromeList + chromeItem));
  await p.key("Escape");

  // theme
  const bgLight = await p.eval("getComputedStyle(document.body).backgroundColor");
  await p.click("[data-theme-toggle]");
  check("theme: toggles dark", await p.eval("document.documentElement.classList.contains('dark')"));
  check("theme: dark changes the canvas", (await p.eval("getComputedStyle(document.body).backgroundColor")) !== bgLight);
  await p.shot("14-dark");
  await p.eval("document.querySelector('[data-list]').focus()");
  await p.key("Enter");
  await p.shot("15-dark-detail");
  await p.go(URL_INDEX);
  check("theme: the choice survives a reload", await p.eval("document.documentElement.classList.contains('dark')"));
  await p.click("[data-theme-toggle]");

  // clear the whole queue: inbox zero
  await p.go(URL_INDEX);
  for (let i = 0; i < 12 && (await p.items()); i++) {
    const it = await p.eval("window.KuvertUI.state.items.find(x => x.id === window.KuvertUI.state.sel).actions");
    if (it.includes("snooze")) { await p.key("s"); await p.key("1"); } else await p.key("e");
  }
  await sleep(1300);
  check("inbox zero: empty state after the last item", (await p.count(".row")) === 0 && (await p.text("[data-list-empty]")).includes("受信箱ゼロ"));
  await p.shot("16-zero");

  // narrow window
  await p.size(390, 844, true);
  await p.go(URL_INDEX);
  check("390px: sidebar is tucked away", await p.eval("getComputedStyle(document.querySelector('[data-side]')).visibility === 'hidden'"));
  check("390px: sort control is a 44px touch target", await p.eval("document.querySelector('.tone-segmented-item').getBoundingClientRect().height >= 44"));
  await p.click('.row[data-id="gh-142"]');
  check("390px: tapping a row opens its detail", (await p.visible(".detail-pane")) && !(await p.visible(".list-pane")));
  check("390px: no horizontal overflow", await p.eval("document.documentElement.scrollWidth <= innerWidth"));
  await p.shot("17-phone-detail");
  await p.click(".detail-pane [data-back]");
  check("390px: back returns to the list", await p.visible(".list-pane"));
  await p.click(".list-pane [data-side-open]");
  await sleep(300);
  check("390px: menu opens the sidebar", await p.eval("getComputedStyle(document.querySelector('[data-side]')).visibility === 'visible'"));
  await p.shot("18-phone-side");
  await p.key("Escape");
  await sleep(300);
  check("390px: Esc closes the sidebar", await p.eval("getComputedStyle(document.querySelector('[data-side]')).visibility === 'hidden'"));

  check("index: no console errors (incl. CSP)", p.errors.length === 0, p.errors.slice(0, 3).join(" | "));

  // states page
  const q = await page(b);
  await q.go(URL_STATES);
  check("states: 8 specimens", (await q.count(".specimen")) === 8);
  check("states: no console errors", q.errors.length === 0, q.errors.slice(0, 3).join(" | "));
  await q.shot("19-states");

  // static rules
  const css = readFileSync(join(DESIGN, "app.css"), "utf8");
  check("app.css: no hard-coded colours", !/#[0-9a-f]{3,8}\b|rgba?\(|hsla?\(/i.test(css.replace(/\/\*[\s\S]*?\*\//g, "")));
  check("app.css: no transition: all", !/transition\s*:\s*all/.test(css));
} finally {
  await b.close();
}

console.log(`\n${passed}/${passed + failed} passed`);
process.exit(failed ? 1 : 0);
