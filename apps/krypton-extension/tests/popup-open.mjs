/* How reliably and how fast the popup opens: the page opened again and again with the service
   worker warm, stopped (cold), stopped in the middle of the first request, right after the
   browser started, while the worker is busy deriving a key, and opened again quickly several
   times. A throwaway wallet in a throwaway profile; every name resolves to nothing (the
   browser reaches no server), so a mainnet build only fails its sync, as offline.

     node apps/krypton-extension/tests/popup-open.mjs [--ext <unpacked dir>] [--n 50] [--label before]

   Per open: first paint (ms after navigation), the first view (the wallet, its unlock screen
   or a clear error with Retry), and failures: nothing painted within 300 ms, no view within
   10 s, a page error, or the page stuck. Numbers go to <tmp>/popup-open-<label>.json. */
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const args = process.argv.slice(2);
const opt = (f, d) => { const i = args.indexOf(f); return i >= 0 && args[i + 1] ? args[i + 1] : d; };
const EXT = path.resolve(opt("--ext", path.join(HERE, "..", "dist", "extension")));
const N = Number(opt("--n", "50"));
const LABEL = opt("--label", "run");
const TMP = path.join(os.tmpdir(), "gk-1070-extapp");
const PW = process.env.PLAYWRIGHT_DIR || path.join(os.homedir(), "Downloads", "genoryn-ref", "qa", "node_modules", "playwright");
const { chromium } = await import(pathToFileURL(path.join(PW, "index.mjs")).href);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const PASS = "throwaway popup test passphrase 31";
fs.mkdirSync(TMP, { recursive: true });
const PROFILE = fs.mkdtempSync(path.join(TMP, "popup-"));

async function launch() {
  const ctx = await chromium.launchPersistentContext(PROFILE, {
    channel: "chromium", headless: !args.includes("--headed"), viewport: { width: 360, height: 600 },
    args: [`--disable-extensions-except=${EXT}`, `--load-extension=${EXT}`, "--host-resolver-rules=MAP * ~NOTFOUND"],
  });
  let [sw] = ctx.serviceWorkers();
  if (!sw) sw = await ctx.waitForEvent("serviceworker", { timeout: 30000 });
  return { ctx, id: new URL(sw.url()).host };
}

const errors = [];
/* One open: what the page shows, and when. */
async function openOnce(B, tag, during) {
  const page = await B.ctx.newPage();
  const errs = [];
  page.on("pageerror", (e) => errs.push(e.message));
  page.on("console", (m) => { if (m.type() === "error") errs.push(m.text()); });
  const t0 = Date.now();
  let r = { tag, ok: false };
  try {
    await page.goto(`chrome-extension://${B.id}/popup.html`, { waitUntil: "commit", timeout: 10000 });
    // Something on the screen: the branded loading screen or the page itself.
    const first = await page.waitForFunction(() => {
      const vis = (id) => { const e = document.getElementById(id); return e && !e.classList.contains("hidden") && e.getBoundingClientRect().width > 0; };
      return vis("boot") || vis("shell") ? Math.round(performance.now()) : false;
    }, null, { timeout: 10000, polling: "raf" }).then((h) => h.jsonValue(), () => null);
    if (during) await during(page);
    const view = await page.waitForFunction(() => {
      const shell = document.getElementById("shell"), main = document.getElementById("main");
      if (document.querySelector("[data-boot-failed]") || /did not start|did not answer/i.test(main ? main.innerText : "")) return "failed";
      if (shell && !shell.classList.contains("hidden") && main.children.length) return "view";
      return false;
    }, null, { timeout: 10000, polling: "raf" }).then((h) => h.jsonValue(), () => "timeout");
    const m = await page.evaluate(() => {
      const fcp = performance.getEntriesByType("paint").find((p) => p.name === "first-contentful-paint");
      return { fcp: fcp ? Math.round(fcp.startTime) : null, at: Math.round(performance.now()), text: (document.getElementById("main") || document.body).innerText.slice(0, 120) };
    }).catch((e) => ({ fcp: null, at: null, text: "evaluate failed: " + e.message }));
    r = { tag, ok: view === "view", view, first_render: first, fcp: m.fcp, first_view: m.at, wall: Date.now() - t0, text: m.text.replace(/\s+/g, " "), errors: errs.slice(0, 3) };
    if (first == null || first > 300) r.ok = false, r.why = "nothing on the screen within 300 ms";
    if (view !== "view") r.why = view === "failed" ? "engine error shown" : "no view within 10 s";
    if (errs.length) r.why = (r.why ? r.why + "; " : "") + "page error";
  } catch (e) { r.why = "open failed: " + e.message; }
  await page.close().catch(() => {});
  if (!r.ok) errors.push(r);
  return r;
}

/* The real toolbar popup (chrome.action.openPopup from a page of the extension in the active
   tab), watched over CDP: Playwright does not list popups as pages. */
async function realPopup(B, tag, during) {
  if (!B.cdp) {
    B.cdp = await B.ctx.newCDPSession(B.ctl);
    B.waiting = new Map(); B.seq = 0; B.closed = new Set();
    B.cdp.on("Target.receivedMessageFromTarget", (e) => { const m = JSON.parse(e.message); const w = B.waiting.get(m.id); if (w) { B.waiting.delete(m.id); w(m); } });
  }
  const t0 = Date.now();
  let r = { tag, ok: false }, sessionId = null;
  const ev = (expression) => new Promise((res) => {
    const id = ++B.seq; B.waiting.set(id, res);
    B.cdp.send("Target.sendMessageToTarget", { sessionId, message: JSON.stringify({ id, method: "Runtime.evaluate", params: { expression, returnByValue: true } }) }).catch(() => { B.waiting.delete(id); res({}); });
    setTimeout(() => { if (B.waiting.delete(id)) res({}); }, 2000);
  });
  try {
    // Right after a popup closed, Chrome refuses the next one for a moment: asked again then.
    let opened = "";
    for (let k = 0; k < 20 && opened !== "ok"; k++) {
      opened = await B.ctl.evaluate(() => chrome.action.openPopup().then(() => "ok", (e) => "error: " + e.message));
      if (opened !== "ok") await sleep(100);
    }
    if (opened !== "ok") throw new Error("openPopup " + opened);
    let target = null;
    for (let i = 0; i < 200 && !target; i++) {
      target = (await B.cdp.send("Target.getTargets")).targetInfos.find((t) => t.type === "page" && /\/popup\.html(#|$)/.test(t.url) && !B.closed.has(t.targetId));
      if (!target) await sleep(10);
    }
    if (!target) throw new Error("no popup target: " + (await B.cdp.send("Target.getTargets")).targetInfos.map((t) => t.type + " " + t.url.slice(-30)).join(", "));
    ({ sessionId } = await B.cdp.send("Target.attachToTarget", { targetId: target.targetId, flatten: false }));
    if (during) await during();
    const probe = `(() => { const vis = (id) => { const e = document.getElementById(id); return !!e && !e.classList.contains("hidden") && e.getBoundingClientRect().width > 0; };
      const main = document.getElementById("main"), t = main ? main.innerText : "";
      const fcp = performance.getEntriesByType("paint").find((p) => p.name === "first-contentful-paint");
      const failed = !!document.querySelector("[data-boot-failed]") || /did not start|did not answer/i.test(t);
      return { now: Math.round(performance.now()), shown: vis("boot") || vis("shell"), view: failed ? "failed" : vis("shell") && main && main.children.length ? "view" : null, fcp: fcp ? Math.round(fcp.startTime) : null, text: t.slice(0, 120) }; })()`;
    let first = null, last = {};
    const end = Date.now() + 10000;
    while (Date.now() < end) {
      const m = await ev(probe);
      last = (m.result && m.result.result && m.result.result.value) || last;
      if (last.shown && first == null) first = last.fcp != null ? last.fcp : last.now;
      if (last.view) break;
      await sleep(15);
    }
    r = { tag, ok: last.view === "view", view: last.view || "timeout", first_render: first, fcp: last.fcp, first_view: last.view ? last.now : null, wall: Date.now() - t0, text: String(last.text || "").replace(/\s+/g, " ") };
    if (first == null || first > 300) r.ok = false, r.why = "nothing on the screen within 300 ms";
    if (r.view !== "view") r.why = r.view === "failed" ? "engine error shown" : "no view within 10 s";
  } catch (e) { r.why = "open failed: " + e.message; }
  if (sessionId) await B.cdp.send("Target.detachFromTarget", { sessionId }).catch(() => {});
  // Close every popup, so the next one can open.
  for (const t of (await B.cdp.send("Target.getTargets").catch(() => ({ targetInfos: [] }))).targetInfos) {
    if (t.type === "page" && /\/popup\.html(#|$)/.test(t.url)) { B.closed.add(t.targetId); await B.cdp.send("Target.closeTarget", { targetId: t.targetId }).catch(() => {}); }
  }
  await sleep(150);
  if (!r.ok) errors.push(r);
  return r;
}

async function stopWorkers(B) {
  const p = B.ctl;
  const cdp = await B.ctx.newCDPSession(p);
  await cdp.send("ServiceWorker.enable");
  await cdp.send("ServiceWorker.stopAllWorkers");
  await cdp.detach().catch(() => {});
}

const stats = (rs) => {
  const ok = rs.filter((r) => r.ok), q = (k, f) => { const v = rs.map((r) => r[k]).filter((x) => x != null).sort((a, b) => a - b); return v.length ? v[Math.min(v.length - 1, Math.floor(f * v.length))] : null; };
  return { n: rs.length, failed: rs.length - ok.length, fail_rate: +((rs.length - ok.length) / rs.length).toFixed(3), render_p50: q("first_render", 0.5), render_p95: q("first_render", 0.95), view_p50: q("first_view", 0.5), view_p95: q("first_view", 0.95), view_max: q("first_view", 1), engine_error: rs.filter((r) => r.view === "failed").length };
};

const out = { ext: EXT, label: LABEL, n: N, scenarios: {} };
let B = await launch();
B.ctl = await B.ctx.newPage();
await B.ctl.goto(`chrome-extension://${B.id}/popup.html`);
await B.ctl.waitForSelector("#newPass", { timeout: 30000 });
const hello = () => B.ctl.evaluate(() => chrome.runtime.sendMessage({ type: "hello" }));
const api = (m, p, b) => B.ctl.evaluate(([m, p, b]) => chrome.runtime.sendMessage({ type: "api", method: m, path: p, body: b }), [m, p, b || null]);
/* --node <url>: a devnet node of this computer, so the wallet really syncs during the opens. */
if (opt("--node", "")) await api("POST", "/api/settings", { mode: "light", nodes: [opt("--node", "")] });
/* --node <url>: a devnet node of this computer, so the wallet really syncs during the opens. */
if (opt("--node", "")) await api("POST", "/api/settings", { mode: "light", nodes: [opt("--node", "")] });
/* A throwaway wallet: its words are read only to pass the check, never printed or kept. */
await B.ctl.fill("#newPass", PASS);
await B.ctl.fill("#newPass2", PASS);
await B.ctl.click('[data-action="onb-create"]');
await B.ctl.waitForSelector(".words div", { timeout: 120000 });
{
  const words = await B.ctl.$$eval(".words div", (d) => d.map((x) => x.lastChild.textContent));
  await B.ctl.click('[data-action="words-done"]');
  await sleep(300);
  for (const inp of await B.ctl.$$('input[id^="ck"]')) await inp.fill(words[Number((await inp.getAttribute("id")).slice(2))]);
  await B.ctl.click('[data-action="words-check"]');
  words.fill("");
}
await B.ctl.waitForSelector("#bal", { timeout: 60000 });
await B.ctl.goto("about:blank");
console.log(`extension ${B.id}, wallet created; ${N} opens per scenario`);

const ONLY = new RegExp(opt("--only", "."));
const run = async (name, f) => {
  if (!ONLY.test(name)) return;
  const rs = [];
  for (let i = 0; i < N; i++) rs.push(await f(i));
  out.scenarios[name] = { ...stats(rs), samples: rs.slice(0, 5), worst: rs.filter((r) => !r.ok).slice(0, 5) };
  console.log(name.padEnd(18), JSON.stringify(stats(rs)));
};

await run("warm", () => openOnce(B, "warm"));
await run("cold", async () => { await stopWorkers(B); await sleep(300); return openOnce(B, "cold"); });
await run("killed-mid-request", async () => openOnce(B, "kill", async () => { await sleep(40 + Math.random() * 120); await stopWorkers(B); }));
await run("rapid-reopen", async () => {
  for (let k = 0; k < 4; k++) { const p = await B.ctx.newPage(); p.goto(`chrome-extension://${B.id}/popup.html`).catch(() => {}); await sleep(60 + Math.random() * 150); await p.close().catch(() => {}); }
  return openOnce(B, "rapid");
});
await run("busy-unlock", async () => {
  await B.ctl.goto(`chrome-extension://${B.id}/popup.html`).catch(() => {});
  await sleep(200);
  const u = api("POST", "/api/unlock", { password: PASS }).catch(() => {});
  await sleep(20);
  const r = await openOnce(B, "busy");
  await u;
  await B.ctl.goto("about:blank").catch(() => {});
  return r;
});

/* The real toolbar popup: opened from a page of the extension in the active tab. */
await B.ctl.goto(`chrome-extension://${B.id}/app.html#about`);
await B.ctl.waitForSelector("#shell:not(.hidden)", { timeout: 30000 }).catch(() => {});
await run("popup-warm", () => realPopup(B, "popup-warm"));
await run("popup-cold", async () => { await stopWorkers(B); return realPopup(B, "popup-cold"); });
await run("popup-killed", () => realPopup(B, "popup-killed", async () => { await sleep(30 + Math.random() * 120); await stopWorkers(B); }));
await run("popup-busy", async () => {
  const u = api("POST", "/api/unlock", { password: PASS }).catch(() => {});
  await sleep(20);
  const r = await realPopup(B, "popup-busy");
  await u;
  return r;
});

/* Right after the browser starts (the worker and the engine start with the first page). */
const starts = [];
const nStart = ONLY.test("browser-start") ? Math.max(5, Math.round(N / 5)) : 0;
for (let i = 0; i < nStart; i++) {
  await B.ctx.close();
  B = await launch();
  B.ctl = await B.ctx.newPage();
  starts.push(await openOnce(B, "browser-start"));
}
if (starts.length) {
  out.scenarios["browser-start"] = { ...stats(starts), samples: starts.slice(0, 5), worst: starts.filter((r) => !r.ok).slice(0, 5) };
  console.log("browser-start".padEnd(18), JSON.stringify(stats(starts)));
}

try { out.hello = await B.ctl.evaluate(() => chrome.runtime.sendMessage({ type: "hello" })); } catch (e) {}
await B.ctx.close();
fs.rmSync(PROFILE, { recursive: true, force: true });
const file = path.join(TMP, `popup-open-${LABEL}.json`);
fs.writeFileSync(file, JSON.stringify(out, null, 1));
const all = Object.values(out.scenarios).reduce((a, s) => a + s.failed, 0), total = Object.values(out.scenarios).reduce((a, s) => a + s.n, 0);
console.log(`\n${total - all}/${total} opens good; details in ${file}`);
for (const e of errors.slice(0, 12)) console.log("  -", e.tag, e.why, JSON.stringify({ fcp: e.fcp, view: e.first_view, text: (e.text || "").slice(0, 80), err: e.errors }));
process.exit(all ? 1 : 0);
