/* What the tests of the real engine share: a browser profile with the unpacked extension,
   requests to its engine as a page of it makes them, waiting for a state, screenshots, and
   a regtest bitcoind's JSON-RPC. */
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

export const HERE = path.dirname(fileURLToPath(import.meta.url));
export const TMP = path.join(os.tmpdir(), "gk-1069-extapp");
export const args = process.argv.slice(2);
export const opt = (f, d) => { const i = args.indexOf(f); return i >= 0 && args[i + 1] ? args[i + 1] : d; };
export const GNR = 100000000;
export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const PW = process.env.PLAYWRIGHT_DIR || path.join(os.homedir(), "Downloads", "genoryn-ref", "qa", "node_modules", "playwright");
const { chromium } = await import(pathToFileURL(path.join(PW, "index.mjs")).href);

export function report(shots) {
  fs.mkdirSync(shots, { recursive: true });
  const t0 = Date.now(), results = [], numbers = {}, problems = [];
  const el = () => `${Math.round((Date.now() - t0) / 1000)}s`;
  return {
    results, numbers, problems, el,
    ok(name, cond, detail) { results.push([cond ? "PASS" : "FAIL", name, detail == null ? "" : String(detail)]); console.log(`${cond ? "PASS" : "FAIL"}  ${name}${detail != null ? "  " + String(detail).slice(0, 300) : ""}  (${el()})`); if (!cond) problems.push(name); },
    note(k, v) { numbers[k] = v; console.log(`      ${k}: ${typeof v === "object" ? JSON.stringify(v) : v}`); },
    log(m) { console.log(`      ${m} (${el()})`); },
    async shot(page, name) { try { await page.screenshot({ path: path.join(shots, name + ".png") }); } catch (e) {} },
    finish() {
      const failed = results.filter((r) => r[0] === "FAIL").length;
      console.log(`\n${results.length - failed} passed, ${failed} failed, ${problems.length} problems (${el()})`);
      for (const p of [...new Set(problems)]) console.log("  - " + p);
      fs.writeFileSync(path.join(shots, "numbers-" + path.basename(process.argv[1], ".mjs") + ".json"), JSON.stringify(numbers, null, 1));
      return failed || problems.length ? 1 : 0;
    },
  };
}

export async function launch(ext, name) {
  const dir = fs.mkdtempSync(path.join(TMP, `real-${name}-`));
  const ctx = await chromium.launchPersistentContext(dir, {
    channel: "chromium", headless: !args.includes("--headed"), viewport: { width: 360, height: 600 },
    args: [`--disable-extensions-except=${ext}`, `--load-extension=${ext}`],
  });
  let [sw] = ctx.serviceWorkers();
  if (!sw) sw = await ctx.waitForEvent("serviceworker", { timeout: 30000 });
  return { ctx, dir, id: new URL(sw.url()).host, name };
}

export async function open(p, R, surface = "popup", size = { width: 360, height: 600 }) {
  const page = await p.ctx.newPage();
  page.on("console", (m) => { if (m.type() === "error" || /Content Security Policy|Refused to/i.test(m.text())) R.problems.push(`${p.name} ${surface} console: ${m.text()}`); });
  page.on("pageerror", (e) => R.problems.push(`${p.name} ${surface} page error: ${e.message}`));
  await page.setViewportSize(size);
  await page.goto(`chrome-extension://${p.id}/${surface}.html`);
  await page.waitForSelector("#shell:not(.hidden)", { timeout: 60000 });
  return page;
}

export const api = (page, method, pathq, body) => page.evaluate(([m, pq, b]) => chrome.runtime.sendMessage({ type: "api", method: m, path: pq, body: b }), [method, pathq, body || null]);
export const hello = (page) => page.evaluate(() => chrome.runtime.sendMessage({ type: "hello" }));
export const state = async (page) => (await api(page, "GET", "/api/state")).data || {};
export async function nav(page, v) { await page.evaluate((x) => { location.hash = "#" + x; }, v); await sleep(900); }

/* Polls `get()` until `test` holds; logs every 30 s, with `describe(v)` when given. */
export async function until(R, what, get, test, maxSecs, every = 3000, describe) {
  const end = Date.now() + maxSecs * 1000;
  let v, last = Date.now();
  for (;;) {
    v = await get();
    if (test(v)) return v;
    if (Date.now() > end) throw new Error(`timed out waiting for ${what}${describe ? ": " + describe(v) : ""}`);
    if (Date.now() - last > 30000) { last = Date.now(); R.log(`… ${what}${describe ? ": " + describe(v) : ""}`); }
    await sleep(every);
  }
}

export async function createWallet(R, page, pass, tag) {
  await page.waitForSelector("#newPass", { timeout: 60000 });
  await page.fill("#newPass", pass);
  await page.fill("#newPass2", pass);
  const t = Date.now();
  await page.click('[data-action="onb-create"]');
  await page.waitForSelector(".words div", { timeout: 120000 });
  R.note(`${tag} create ms`, Date.now() - t);
  const words = await page.$$eval(".words div", (d) => d.map((x) => x.lastChild.textContent));
  await page.click('[data-action="words-done"]');
  await sleep(300);
  for (const inp of await page.$$('input[id^="ck"]')) await inp.fill(words[Number((await inp.getAttribute("id")).slice(2))]);
  await page.click('[data-action="words-check"]');
  await page.waitForSelector("#bal", { timeout: 60000 });
  return words;
}

export async function unlockInPage(page, pass) {
  await page.waitForSelector("#unlockPass", { timeout: 60000 });
  await page.fill("#unlockPass", pass);
  const t = Date.now();
  await page.click('[data-action="unlock"]');
  await page.waitForSelector('[data-action="lock-now"]', { timeout: 120000 });
  return Date.now() - t;
}

/* Stops the profile's service worker (CDP) and closes its pages; the next page starts it again. */
export async function restartWorker(p, page) {
  const before = (await hello(page)).started;
  const cdp = await p.ctx.newCDPSession(page);
  await cdp.send("ServiceWorker.enable");
  await cdp.send("ServiceWorker.stopAllWorkers");
  for (const pg of p.ctx.pages()) await pg.close();
  await sleep(5000);
  return before;
}

export function bitcoind(url, user, pass) {
  const auth = "Basic " + Buffer.from(`${user}:${pass}`).toString("base64");
  return async (method, params = [], wallet) => {
    const r = await fetch(url + (wallet ? `/wallet/${wallet}` : ""), { method: "POST", headers: { authorization: auth, "content-type": "application/json" }, body: JSON.stringify({ jsonrpc: "1.0", id: 1, method, params }) });
    const j = await r.json();
    if (j.error) throw new Error(`${method}: ${j.error.message}`);
    return j.result;
  };
}
