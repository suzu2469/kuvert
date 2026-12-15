// Drives the mock in Chrome: keys, preview, confirm, undo, log, order, draft edits.
// Usage: HALLMARK_PUPPETEER=<dir with puppeteer-core> CHROME_PATH=<chrome> node design/test/flow.mjs
import { createRequire } from "node:module";
import { pathToFileURL, fileURLToPath } from "node:url";
import { dirname, join } from "node:path";
import { mkdirSync } from "node:fs";

const req = createRequire(join(process.env.HALLMARK_PUPPETEER, "package.json"));
const puppeteer = (await import(pathToFileURL(req.resolve("puppeteer-core")).href)).default;
const HERE = dirname(fileURLToPath(import.meta.url));
const SHOTS = join(HERE, "..", ".hallmark", "flow");
mkdirSync(SHOTS, { recursive: true });
const url = pathToFileURL(join(HERE, "..", "index.html")).href;

const browser = await puppeteer.launch({ executablePath: process.env.CHROME_PATH, headless: true, args: ["--no-sandbox"] });
const page = await browser.newPage();
await page.setViewport({ width: 1280, height: 800 });
const errors = [];
page.on("pageerror", (e) => errors.push(String(e)));
await page.goto(url + "#/queue", { waitUntil: "networkidle0" });
await page.evaluate(() => sessionStorage.clear());
await page.reload({ waitUntil: "networkidle0" });

const results = [];
const check = (name, ok, detail = "") => results.push({ name, ok: Boolean(ok), detail });
const cur = () => page.$eval(".item.is-current", (e) => e.dataset.id).catch(() => null);
const cursor = () => page.$eval(".row.is-cursor", (e) => e.dataset.for).catch(() => null);
const mode = () => page.evaluate(() => (document.querySelector("[data-detail]").classList.contains("is-open") ? "detail" : "list"));
const visibleRows = () => page.$$eval(".row:not([hidden])", (els) => els.map((e) => e.dataset.for));
const count = () => page.$eval("[data-count]", (e) => e.textContent);
const press = async (k, mods = []) => { for (const m of mods) await page.keyboard.down(m); await page.keyboard.press(k); for (const m of mods.reverse()) await page.keyboard.up(m); await new Promise((r) => setTimeout(r, 120)); };
const blur = () => page.evaluate(() => document.activeElement?.blur());

// ---------- the list is the top page ----------
const N = await page.$$eval(".item", (els) => els.length);
check("the top page is the list", (await mode()) === "list");
check(`the list shows all ${N} items`, (await visibleRows()).length === N);
check("no item detail shows on the list", (await cur()) === null);
check("the cursor starts on the newest (Hermes)", (await cursor())?.startsWith("hermes-"));
check(`count shows ${N}`, (await count()) === String(N));
check("unopened rows read as unread", await page.$$eval(".row", (els) => els.every((e) => !e.classList.contains("is-read"))));
check("the side panel shows the four views", (await page.$$eval(".side__nav a", (as) => as.filter((a) => a.getBoundingClientRect().height > 0).length)) === 4);
check("the panel marks the queue as current", (await page.$eval(".side__nav a[aria-current]", (a) => a.textContent)).includes("キュー"));
const panel = await page.$eval("[data-side]", (s) => { const r = s.getBoundingClientRect(); return { x: r.left, w: r.width, h: r.height }; });
check("the panel sits on the left, full height", panel.x === 0 && panel.w > 180 && panel.w < 260 && panel.h >= 800, JSON.stringify(panel));
check("the menu button is hidden while the panel is open on a wide window", await page.$eval("[data-side-toggle]", (b) => getComputedStyle(b).display === "none"));
const theme = await page.evaluate(() => ({ ground: getComputedStyle(document.body).backgroundColor, panel: getComputedStyle(document.querySelector(".panel")).backgroundColor }));
check("Nord: the panel is Polar Night nord0 on a darker ground", theme.panel === "rgb(46, 52, 64)" && theme.ground !== theme.panel, JSON.stringify(theme));
const accentUse = await page.evaluate(() => {
  const frost = "rgb(136, 192, 208)";
  return [...document.querySelectorAll("body *")].filter((e) => e.getClientRects().length && ["color", "backgroundColor", "borderTopColor", "borderLeftColor", "fill"].some((p) => getComputedStyle(e)[p] === frost)).map((e) => e.className || e.tagName);
});
check("the list uses no accent colour at rest", accentUse.length === 0, accentUse.slice(0, 6).join(","));
await page.screenshot({ path: join(SHOTS, "0-list.png") });
await press("j");
check("j moves the list cursor", (await cursor()) === "gh-88");
await press("k");
check("k moves it back", (await cursor())?.startsWith("hermes-"));

// ---------- open, answer the agent ----------
await press("Enter");
check("Enter opens the selected item", (await mode()) === "detail" && (await cur())?.startsWith("hermes-"));
check("the detail shows its position", (await page.$eval("[data-pos]", (e) => e.textContent)) === `1 / ${N}`);
await page.screenshot({ path: join(SHOTS, "0-detail.png") });
await press("Enter");
check("empty answer is refused", await page.$eval(".item.is-current .q.is-current .input", (e) => e.getAttribute("aria-invalid") === "true"));
for (let i = 0; i < 4; i++) { await blur(); await press("1"); await blur(); await press("Enter"); }
check("stepper reached question 5", (await page.$eval(".item.is-current", (e) => e.dataset.q)) === "4");
await blur(); await press("Enter");
check("AnswerAgent preview opens", await page.$eval(".item.is-current .preview .typed__name", (e) => e.textContent) === "AnswerAgent");
const answers = await page.$eval(".item.is-current .preview .typed", (e) => e.textContent);
check("preview lists five answers", (answers.match(/\d\. /g) || []).length === 5, answers.slice(0, 120));
await page.screenshot({ path: join(SHOTS, "1-preview-answer.png") });
await press("Escape");
check("Esc closes the preview and stays on the item", !(await page.$(".item.is-current .preview")) && (await mode()) === "detail");
await press("Enter"); // re-open from question 5 (current step)
await press("Enter"); // confirm
check("after a confirm the detail moves to the next item", (await mode()) === "detail" && (await cur()) === "gh-88");
check(`count is ${N - 1} during grace`, (await count()) === String(N - 1));
check("undo strip running", await page.$eval("[data-undo]", (e) => !e.hidden && e.classList.contains("is-running")));
await page.screenshot({ path: join(SHOTS, "2-grace.png") });
await press("z");
check("z undoes and reopens the item", (await cur())?.startsWith("hermes-"));
check(`count is ${N} after undo`, (await count()) === String(N));

// ---------- back to the list ----------
await press("u");
check("u returns to the list", (await mode()) === "list");
check("the opened row now reads as read", await page.$eval(".row.is-cursor", (e) => e.classList.contains("is-read") && e.dataset.for.startsWith("hermes-")));
await press("j");
await press("s");
check("s snoozes straight from the list", (await mode()) === "list" && !(await visibleRows()).includes("gh-88") && (await count()) === String(N - 1));
check("the cursor moves to the following row", (await cursor()) === "gh-142", `${await cursor()} rows=${(await visibleRows()).join(",")}`);
await press("z");
check("z brings the row back to the list", (await visibleRows()).includes("gh-88") && (await cursor()) === "gh-88");

// ---------- open by click, step with j/k ----------
await page.click('.row[data-for="gh-142"] .row__link');
await new Promise((r) => setTimeout(r, 150));
check("clicking a row opens it", (await mode()) === "detail" && (await cur()) === "gh-142");
await press("k");
check("k in the detail goes to the previous item", (await cur()) === "gh-88");
await press("j");
check("j in the detail goes to the next item", (await cur()) === "gh-142");

// approve #142 and let the grace run out
await press("a");
check("approve preview shows SubmitReview", (await page.$eval(".item.is-current .preview .typed__name", (e) => e.textContent)) === "SubmitReview");
await press("Enter");
check("after a confirm the detail moves to the following item, not the head", (await cur()) === "gh-305");
await new Promise((r) => setTimeout(r, 10600));
const settled = await page.$eval("[data-undo-text]", (e) => e.textContent);
check("after grace: says nothing was sent", settled.startsWith("未送信"), settled);
await page.screenshot({ path: join(SHOTS, "3-unsent.png") });

// order: oldest first, on the list
await press("Escape");
check("Esc returns to the list", (await mode()) === "list");
await page.click('label[for="o-old"]');
check("oldest first puts #77 on top", (await visibleRows())[0] === "gh-77" && (await cursor()) === "gh-77", `${await cursor()} rows=${(await visibleRows()).join(",")}`);
await page.click('label[for="o-new"]');

// Gmail draft: edit, confirm, edit count logged
await page.goto(url + "#/queue/gm-reply", { waitUntil: "networkidle0" });
check("deep link opens the Gmail item", (await cur()) === "gm-reply");
await page.focus("#gm-reply-draft");
await page.keyboard.down("Control"); await page.keyboard.press("End"); await page.keyboard.up("Control");
await page.keyboard.type("\n追伸: 日程の候補は平日の夜だと助かります。");
const help = await page.$eval("#gm-reply [data-edit-count]", (e) => e.textContent);
check("draft edit is counted", /^\d+ 文字変更$/.test(help), help);
await press("Enter", ["Control"]);
check("Ctrl+Enter from the draft opens the Reply preview", (await page.$eval(".item.is-current .preview .typed__name", (e) => e.textContent)) === "Reply");
await page.screenshot({ path: join(SHOTS, "4-preview-reply.png") });
await press("Enter");
await page.reload({ waitUntil: "networkidle0" }); // leave mid-grace: nothing may be sent

// disabled primary does nothing
await page.goto(url + "#/queue/gh-77", { waitUntil: "networkidle0" });
await press("Enter");
check("disabled SetStatus opens no preview", !(await page.$(".item.is-current .preview")));
check("an item the user was unassigned from is not queued", !(await page.$("#gh-91")));

// the log, reached from the panel
await page.goto(url + "#/queue", { waitUntil: "networkidle0" });
await page.click('.side__nav a[href$="#/log"]');
await new Promise((r) => setTimeout(r, 150));
check("the panel link opens the log and marks it current", (await page.$eval(".side__nav a[aria-current]", (a) => a.textContent)).includes("監査ログ") && (await page.$eval('[data-view="log"]', (v) => v.classList.contains("is-active"))));
const rows = await page.$$eval("[data-trail] > li", (els) => els.map((e) => e.textContent));
check("log has the confirmed and undone entries", rows.length >= 4, `${rows.length} rows`);
check("log records an undo", rows.some((r) => r.includes("取り消し")));
check("log records the draft edit", rows.some((r) => r.includes("下書きの編集")));
check("log never claims a send", rows.every((r) => !/送りました|送信しました/.test(r)));
check("a grace cut short by leaving the page is logged as not sent", rows.some((r) => r.includes("中断、未送信")));
await page.screenshot({ path: join(SHOTS, "5-log.png"), fullPage: true });
await page.goto(url + "#/metrics", { waitUntil: "networkidle0" });
await page.screenshot({ path: join(SHOTS, "6-metrics.png"), fullPage: true });
await page.goto(url + "#/sources", { waitUntil: "networkidle0" });
await page.screenshot({ path: join(SHOTS, "7-sources.png"), fullPage: true });

// a narrow window: tables scroll in their own box, preview and grace stay readable
await page.setViewport({ width: 375, height: 760 });
await page.goto(url + "#/sources", { waitUntil: "networkidle0" });
const wrap = await page.$eval("#sources .table-wrap", (w) => ({ sw: w.scrollWidth, cw: w.clientWidth, ox: getComputedStyle(w).overflowX }));
check("375: the sources table scrolls inside its box", wrap.sw <= wrap.cw || wrap.ox === "auto", JSON.stringify(wrap));
check("375: the page itself does not overflow", await page.evaluate(() => document.documentElement.scrollWidth <= 375));
const tabShown = await page.$eval(".side__nav a[aria-current]", (a) => a.getBoundingClientRect().height === 0);
check("375: the panel folds into a menu", tabShown && (await page.$eval("[data-side-toggle]", (b) => getComputedStyle(b).display !== "none")));
await page.click("[data-side-toggle]");
const menuOpen = await page.$eval(".side__nav a[aria-current]", (a) => ({ h: a.getBoundingClientRect().height, text: a.textContent, expanded: document.querySelector("[data-side-toggle]").getAttribute("aria-expanded") }));
check("375: the menu opens and marks the current view", menuOpen.h > 0 && menuOpen.text.includes("ソースと設定") && menuOpen.expanded === "true", JSON.stringify(menuOpen));
await page.screenshot({ path: join(SHOTS, "8-menu-375.png") });
await page.keyboard.press("Escape");
check("375: Esc closes the menu", (await page.$eval("[data-side-toggle]", (b) => b.getAttribute("aria-expanded"))) === "false");
await page.screenshot({ path: join(SHOTS, "8-sources-375.png") });
await page.evaluate(() => sessionStorage.clear());
await page.goto(url + "#/queue/gh-142", { waitUntil: "networkidle0" });
await press("a");
await page.screenshot({ path: join(SHOTS, "9-preview-375.png") });
const typedWidth = await page.$eval(".item.is-current .preview .typed dd", (d) => d.getBoundingClientRect().width);
check("375: typed values get the full width", typedWidth > 200, String(typedWidth));
await press("Enter");
await page.screenshot({ path: join(SHOTS, "10-grace-375.png") });
await press("z");
await page.goto(url + "#/queue", { waitUntil: "networkidle0" });
await page.screenshot({ path: join(SHOTS, "11-list-375.png") });
check("375: the list does not overflow", await page.evaluate(() => document.documentElement.scrollWidth <= 375));
check("375: the order labels stay on one line", await page.$$eval(".seg label", (ls) => ls.every((l) => l.getBoundingClientRect().height <= 40)));

// no explanatory sentences in the chrome: only the items' own content (bodies, questions) may run as prose
await page.setViewport({ width: 1280, height: 800 });
const prose = [];
for (const v of ["queue", "log", "metrics", "sources"]) {
  await page.goto(url + "#/" + v, { waitUntil: "networkidle0" });
  prose.push(...(await page.$$eval("p, figcaption, legend, label, h1, h2, td, th, dd, li, span", (els) => els.filter((e) => e.getClientRects().length && !e.closest(".body, .q, .item, .chart") && /[。]/.test(e.textContent)).map((e) => e.textContent.trim().slice(0, 40)))));
}
check("the UI carries no explanatory sentences", prose.length === 0, [...new Set(prose)].slice(0, 5).join(" | "));
check("no script errors", errors.length === 0, errors.join(" | "));
await browser.close();
for (const r of results) console.log(`${r.ok ? "PASS" : "FAIL"}  ${r.name}${r.detail && !r.ok ? `  (${r.detail})` : ""}`);
const failed = results.filter((r) => !r.ok).length;
console.log(`${results.length - failed}/${results.length} passed`);
process.exit(failed ? 1 : 0);
