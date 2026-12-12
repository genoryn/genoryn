/* The extension with the real engine (wasm) against a devnet node of this computer.

     node apps/krypton-extension/build.mjs --network devnet --target-dir <dir>
     kryptond --network devnet --no-seeds --listen 127.0.0.1:34700 --rpc 127.0.0.1:34701 --data-dir <dir>
     node apps/krypton-extension/tests/real-devnet.mjs [--node http://127.0.0.1:34701] [--miner <krypton-miner.exe>]

   Two browser profiles (wallets A and B). A CPU miner (2 threads) pays A; A sends to B with
   the proof built in the service worker; history, contacts, a time vault, lock and unlock,
   and a restart of the service worker (wallets lock, the state stays, sync goes on).
   Timings and the engine's memory are printed; screenshots go to shots-real. */
import { spawn } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const args = process.argv.slice(2);
const opt = (f, d) => { const i = args.indexOf(f); return i >= 0 && args[i + 1] ? args[i + 1] : d; };
const TMP = path.join(os.tmpdir(), "gk-1069-extapp");
const EXT = path.resolve(opt("--ext", path.join(HERE, "..", "dist-devnet", "extension")));
const NODE = opt("--node", "http://127.0.0.1:34701");
/* No swaps in this test: the Bitcoin connection points at a port of this test where nothing
   listens, so the engine's devnet default (a regtest node on 127.0.0.1:18443) is never asked. */
const BTC = opt("--btc", "esplora:http://127.0.0.1:34709");
const MINER = opt("--miner", path.join(os.tmpdir(), "gk-1069-extapp-target", "native", "release", "krypton-miner.exe"));
const SHOTS = path.resolve(opt("--shots", path.join(TMP, "shots-real")));
const PW = process.env.PLAYWRIGHT_DIR || path.join(os.homedir(), "Downloads", "genoryn-ref", "qa", "node_modules", "playwright");
const { chromium } = await import(pathToFileURL(path.join(PW, "index.mjs")).href);

const PASS_A = "correct horse battery staple alpha 7";
const PASS_B = "violet lantern fjord meadow bravo 9";
const GNR = 100000000;
fs.mkdirSync(SHOTS, { recursive: true });
const results = [], numbers = {}, problems = [];
const ok = (name, cond, detail) => { results.push([cond ? "PASS" : "FAIL", name, detail == null ? "" : String(detail)]); console.log(`${cond ? "PASS" : "FAIL"}  ${name}${detail != null ? "  " + detail : ""}`); if (!cond) problems.push(name); };
const note = (k, v) => { numbers[k] = v; console.log(`      ${k}: ${typeof v === "object" ? JSON.stringify(v) : v}`); };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const t0 = Date.now(), el = () => `${Math.round((Date.now() - t0) / 1000)}s`;

async function nodeInfo() { const r = await fetch(NODE + "/v1/info"); return r.json(); }

async function launch(name) {
  const dir = fs.mkdtempSync(path.join(TMP, `real-${name}-`));
  const ctx = await chromium.launchPersistentContext(dir, {
    channel: "chromium", headless: !args.includes("--headed"), viewport: { width: 360, height: 600 },
    args: [`--disable-extensions-except=${EXT}`, `--load-extension=${EXT}`],
  });
  let [sw] = ctx.serviceWorkers();
  if (!sw) sw = await ctx.waitForEvent("serviceworker", { timeout: 30000 });
  return { ctx, dir, id: new URL(sw.url()).host, name };
}
function watch(page, label) {
  page.on("console", (m) => { if (m.type() === "error" || /Content Security Policy|Refused to/i.test(m.text())) problems.push(`${label} console: ${m.text()}`); });
  page.on("pageerror", (e) => problems.push(`${label} page error: ${e.message}`));
}
async function open(p, surface = "popup", size = { width: 360, height: 600 }) {
  const page = await p.ctx.newPage();
  watch(page, `${p.name} ${surface}`);
  await page.setViewportSize(size);
  await page.goto(`chrome-extension://${p.id}/${surface}.html`);
  await page.waitForSelector("#shell:not(.hidden)", { timeout: 60000 });
  return page;
}
const api = (page, method, pathq, body) => page.evaluate(([m, pq, b]) => chrome.runtime.sendMessage({ type: "api", method: m, path: pq, body: b }), [method, pathq, body || null]);
const hello = (page) => page.evaluate(() => chrome.runtime.sendMessage({ type: "hello" }));
const state = async (page) => (await api(page, "GET", "/api/state")).data || {};
async function until(page, what, test, maxSecs, every = 3000) {
  const end = Date.now() + maxSecs * 1000;
  let s, last = 0;
  for (;;) {
    s = await state(page);
    if (test(s)) return s;
    if (Date.now() > end) throw new Error(`timed out waiting for ${what} (height ${s.synced_height}, spendable ${s.balance && s.balance.spendable}, error ${s.error})`);
    if (Date.now() - last > 30000) { last = Date.now(); console.log(`      … ${what}: synced ${s.synced_height}, spendable ${s.balance ? s.balance.spendable / GNR : "-"}${s.error ? ", " + s.error : ""} (${el()})`); }
    await sleep(every);
  }
}
async function shot(page, name) { await page.screenshot({ path: path.join(SHOTS, name + ".png") }); }
async function nav(page, v) { await page.evaluate((x) => { location.hash = "#" + x; }, v); await sleep(900); }
async function swStats(p, page) {
  const h = await hello(page);
  let heap = null;
  const sw = p.ctx.serviceWorkers()[0];
  if (sw) { try { heap = await sw.evaluate(() => (performance.memory ? performance.memory.usedJSHeapSize : null)); } catch (e) {} }
  return { wasm_mib: +(h.stats.wasm_bytes / 1048576).toFixed(1), js_heap_mib: heap == null ? null : +(heap / 1048576).toFixed(1), init_ms: h.stats.init_ms, started: h.started };
}

/* Creates the first wallet in the page, through the words and their check. */
async function createWallet(page, pass, tag) {
  await page.fill("#newPass", pass);
  await page.fill("#newPass2", pass);
  const t = Date.now();
  await page.click('[data-action="onb-create"]');
  await page.waitForSelector(".words div", { timeout: 120000 });
  note(`${tag} create (new 24 words, file encrypted with Argon2id 256 MiB) ms`, Date.now() - t);
  await shot(page, `${tag}-words`);
  const words = await page.$$eval(".words div", (d) => d.map((x) => x.lastChild.textContent));
  await page.click('[data-action="words-done"]');
  await sleep(300);
  for (const inp of await page.$$('input[id^="ck"]')) await inp.fill(words[Number((await inp.getAttribute("id")).slice(2))]);
  await page.click('[data-action="words-check"]');
  await page.waitForSelector("#bal", { timeout: 60000 });
  return words;
}

let miner = null;
const A = await launch("A");
const B = await launch("B");
try {
  const info0 = await nodeInfo();
  ok("devnet node answers", info0.network === "devnet", `height ${info0.height}`);

  /* ---- Wallet A: the node, then the first wallet ---- */
  let pa = await open(A);
  const h0 = await hello(pa);
  ok("real engine loaded in the service worker", h0.mock === false && h0.network === "devnet", JSON.stringify(h0.stats));
  note("wasm load + compile in the worker ms", h0.stats.init_ms);
  let s = await state(pa);
  ok("/api/state says extension: true", s.extension === true);
  const set = await api(pa, "POST", "/api/settings", { mode: "light", nodes: [NODE], btc_backend: BTC });
  ok("node set before the first wallet (no password needed yet)", set.ok, set.error);
  const sw0 = await api(pa, "GET", "/api/swaps");
  ok("Bitcoin connection is this test's own (unused) port", !sw0.ok || sw0.data.btc_backend === BTC, sw0.ok ? sw0.data.btc_backend : sw0.error);
  await pa.reload();
  await pa.waitForSelector("#newPass", { timeout: 30000 });
  await shot(pa, "A-welcome");
  await createWallet(pa, PASS_A, "A");
  s = await state(pa);
  ok("wallet A created and unlocked", s.unlocked && s.exists, s.active && s.active.name);
  const addrA = s.address;
  note("A full address length", addrA.length);
  note("A after create", await swStats(A, pa));

  /* The optional permission flow: a node on another host needs the browser's permission. */
  await nav(pa, "settings");
  await pa.fill("#nodes", "https://node.example.org");
  await pa.click('[data-action="save-nodes"]');
  // The browser is asked only after the wallet's password was accepted.
  await pa.waitForSelector("#mPass", { timeout: 10000 });
  ok("the password comes before any browser permission", !(await pa.evaluate(() => chrome.permissions.contains({ origins: ["https://node.example.org/*"] }))));
  await pa.fill("#mPass", PASS_A);
  await pa.click("#mOk");
  // Headless, the browser's question stays unanswered: nothing may be saved while it waits.
  await sleep(5000);
  const toastText = (await pa.textContent("#toast")) || "";
  const after = await state(pa);
  ok("a node on a host without permission is not saved", JSON.stringify(after.settings.nodes) === JSON.stringify([NODE]), toastText);
  const contains = await pa.evaluate(() => chrome.permissions.contains({ origins: ["https://node.example.org/*"] }));
  ok("no permission for that host was granted by itself", contains === false);
  const direct = await api(pa, "GET", "/api/fees");
  ok("the default node of this computer is reached (host permission of the devnet build)", direct.ok && direct.data.min > 0, JSON.stringify(direct.data || direct.error));
  await shot(pa, "A-settings");

  /* Unlock timing: in the page, and the engine's own time for the request. */
  await nav(pa, "home");
  await pa.click('[data-action="lock-now"]');
  await pa.waitForSelector("#unlockPass", { timeout: 30000 });
  await shot(pa, "A-unlock");
  await pa.fill("#unlockPass", PASS_A);
  let t = Date.now();
  await pa.click('[data-action="unlock"]');
  await pa.waitForSelector('[data-action="lock-now"]', { timeout: 120000 });
  note("A unlock in the page (click to wallet shown) ms", Date.now() - t);
  await api(pa, "POST", "/api/lock", {});
  const un = await api(pa, "POST", "/api/unlock", { password: PASS_A });
  ok("unlock through the engine", un.ok, un.error);
  note("A unlock: engine time in the worker (Argon2id 256 MiB) ms", un.ms);
  const bad = await api(pa, "POST", "/api/wallets/unlock", { id: (await state(pa)).active.id, password: "not the password at all" });
  ok("a wrong password is refused", !bad.ok && /wrong password/.test(bad.error), bad.error);
  note("A after unlock", await swStats(A, pa));
  const grow = [];
  for (let i = 0; i < 3; i++) {
    await api(pa, "POST", "/api/lock", {});
    const r = await api(pa, "POST", "/api/unlock", { password: PASS_A });
    grow.push({ ms: r.ms, wasm_mib: (await swStats(A, pa)).wasm_mib });
  }
  note("three more unlocks: engine ms and wasm memory after each", grow);

  /* ---- Mining into A ---- */
  const addrFile = path.join(TMP, "minerA.addr");
  fs.writeFileSync(addrFile, addrA);
  miner = spawn(MINER, ["--node", NODE, "--address-file", addrFile, "--backend", "cpu", "--threads", "2"], { stdio: ["ignore", "ignore", fs.openSync(path.join(TMP, "miner.log"), "w")] });
  ok("CPU miner started (2 threads)", !!miner.pid, MINER);
  t = Date.now();
  s = await until(pa, "mined GNR spendable in A", (x) => x.balance && x.balance.spendable >= 15 * GNR, 1500);
  note("A spendable GNR", s.balance.spendable / GNR);
  note("time from miner start to 15 GNR spendable s", Math.round((Date.now() - t) / 1000));
  await nav(pa, "home");
  await sleep(800);
  await shot(pa, "A-home-mined");

  /* ---- Wallet B in a second browser profile ---- */
  const pb = await open(B);
  await api(pb, "POST", "/api/settings", { mode: "light", nodes: [NODE], btc_backend: BTC });
  await pb.reload();
  await pb.waitForSelector("#newPass", { timeout: 30000 });
  await createWallet(pb, PASS_B, "B");
  const sb0 = await state(pb);
  const addrB = sb0.address;
  ok("wallet B created in a second profile", !!addrB && addrB !== addrA);

  /* ---- A sends to B: the proof is built in A's service worker ---- */
  await nav(pa, "send");
  await pa.fill("#to", addrB);
  await pa.dispatchEvent("#to", "input");
  await pa.waitForSelector("#toCheck .ac.ok", { timeout: 20000 });
  await pa.fill("#amount", "2.5");
  await pa.fill("#memo", "From A to B (e2e)");
  await shot(pa, "A-send-filled");
  await pa.click('[data-action="send"]');
  await pa.waitForSelector("#mPass", { timeout: 60000 });
  const conf = await pa.textContent("#mBody");
  ok("confirm screen shows amount, fee and recipient", /2\.5/.test(conf) && /fee/i.test(conf) && /dgnrs1/.test(conf));
  await shot(pa, "A-send-confirm");
  await pa.fill("#mPass", PASS_A);
  t = Date.now();
  await pa.click("#mOk");
  await sleep(2500);
  await shot(pa, "A-send-progress");
  await pa.waitForSelector('#mTitle:has-text("Payment sent")', { timeout: 900000 });
  note("A send: password check + STARK proof + broadcast, in the worker ms", Date.now() - t);
  note("A after send", await swStats(A, pa));
  await shot(pa, "A-send-done");
  await pa.click("#mOk");
  const sa = await state(pa);
  const sent = (sa.recent || []).find((h) => h.kind === "out" && h.memo === "From A to B (e2e)");
  ok("the payment is in A's history", !!sent, sent && `${sent.txid.slice(0, 16)}… amount ${sent.amount / GNR}, fee ${sent.fee / GNR}`);

  /* ---- B receives it ---- */
  t = Date.now();
  const sb = await until(pb, "B receives 2.5 GNR in a block", (x) => (x.recent || []).some((h) => h.kind === "in" && h.amount === 2.5 * GNR && h.height != null), 900);
  note("B: from send to received in a block s", Math.round((Date.now() - t) / 1000));
  ok("B's balance holds the payment", sb.balance.total >= 2.5 * GNR, sb.balance.total / GNR);
  await nav(pb, "home");
  await shot(pb, "B-home-received");
  await nav(pb, "history");
  await sleep(1200);
  await shot(pb, "B-history");

  /* A payment proof made by A, checked by B. */
  const proof = await api(pa, "POST", "/api/proof", { txid: sent.txid });
  ok("A makes a payment proof", proof.ok && /^[a-z]*pay1[a-z0-9]+$/.test(proof.data.proof), proof.ok ? `${proof.data.proof.slice(0, 12)}… (${proof.data.proof.length} chars)` : proof.error);
  const ver = await api(pb, "POST", "/api/verify-proof", { proof: proof.data.proof });
  ok("B verifies it: paid to this wallet", ver.ok && ver.data.recipient_confirmed === true && ver.data.value === 2.5 * GNR, JSON.stringify(ver.data || ver.error).slice(0, 200));

  /* ---- History and contacts in A ---- */
  await nav(pa, "history");
  await sleep(1500);
  await shot(pa, "A-history");
  await pa.click("#hist .rc >> nth=0");
  await sleep(500);
  await shot(pa, "A-history-detail");
  await pa.click("#mOk");
  await nav(pa, "contacts");
  await pa.click('[data-action="ct-new"]');
  await pa.fill("#ctName", "Bob (wallet B)");
  await pa.fill("#ctAddr", sb0.short);
  await pa.fill("#ctNote", "second profile");
  await pa.click("#mOk");
  await sleep(1500);
  const cts = await api(pa, "GET", "/api/contacts");
  ok("contact saved in A's wallet file", cts.ok && cts.data.contacts.some((c) => c.name === "Bob (wallet B)" && c.short === sb0.short));
  await shot(pa, "A-contacts");

  /* ---- A time vault ---- */
  await nav(pa, "vaults");
  await sleep(1200);
  await pa.fill("#vtAmount", "1");
  await pa.fill("#vtLen", "30");
  await pa.selectOption("#vtUnit", "1");
  await pa.fill("#vtLabel", "E2E time vault");
  await pa.click('[data-action="vt-create"]');
  await pa.waitForSelector("#mPass", { timeout: 30000 });
  await shot(pa, "A-vault-confirm");
  await pa.fill("#mPass", PASS_A);
  t = Date.now();
  await pa.click("#mOk");
  await pa.waitForFunction(() => /Locked\. It shows below|Locked/.test(document.querySelector("#toast") ? document.querySelector("#toast").textContent : ""), null, { timeout: 900000 }).catch(() => {});
  note("A vault create (proof + broadcast) ms", Date.now() - t);
  let vl = await api(pa, "GET", "/api/vaults");
  ok("the time vault is listed", vl.ok && vl.data.vaults.some((v) => v.kind === "time" && v.label === "E2E time vault"), vl.error || JSON.stringify(vl.data.vaults.map((v) => [v.kind, v.label, v.confirmed])));
  let vs = null;
  for (const end = Date.now() + 300000; Date.now() < end; await sleep(3000)) {
    const v = (await api(pa, "GET", "/api/vaults")).data;
    vs = v && v.vaults.find((y) => y.label === "E2E time vault");
    if (vs && vs.confirmed) break;
  }
  ok("the vault is in a block and counts down", vs && vs.confirmed && vs.open, vs && `refund at ${vs.refund_height}, ${vs.blocks_left} blocks left`);
  await nav(pa, "vaults");
  await sleep(1500);
  await shot(pa, "A-vaults");

  /* ---- The service worker is stopped and started again ---- */
  const before = await state(pa);
  const st0 = await swStats(A, pa);
  const cdp = await A.ctx.newCDPSession(pa);
  let stopped = "ServiceWorker.stopAllWorkers";
  try { await cdp.send("ServiceWorker.enable"); await cdp.send("ServiceWorker.stopAllWorkers"); } catch (e) { stopped = "closing every page: " + e.message; }
  for (const pg of A.ctx.pages()) await pg.close();
  await sleep(8000);
  pa = await open(A);
  const st1 = await swStats(A, pa);
  ok("the service worker was restarted", st1.started !== st0.started, `${stopped}; started ${st0.started} -> ${st1.started}`);
  let s2 = await state(pa);
  ok("after the restart the wallet is locked", s2.exists === true && s2.unlocked === false);
  await shot(pa, "A-after-restart-locked");
  await pa.fill("#unlockPass", PASS_A);
  t = Date.now();
  await pa.click('[data-action="unlock"]');
  await pa.waitForSelector('[data-action="lock-now"]', { timeout: 120000 });
  note("A unlock after the restart (wasm reloaded, key derivation) ms", Date.now() - t);
  const tipNow = (await nodeInfo()).height;
  t = Date.now();
  s2 = await until(pa, "re-sync after the restart", (x) => x.synced_height >= tipNow, 600, 1000);
  note("re-sync to the node's tip after the restart ms", Date.now() - t);
  ok("state kept across the restart: history, contacts, vault", (s2.recent || []).some((h) => h.txid === sent.txid)
    && (await api(pa, "GET", "/api/contacts")).data.contacts.length === 1
    && (await api(pa, "GET", "/api/vaults")).data.vaults.some((v) => v.label === "E2E time vault"));
  ok("balance after re-sync is at least what it was (mining goes on)", s2.balance.total >= before.balance.total, `${before.balance.total / GNR} -> ${s2.balance.total / GNR}`);
  note("A after restart and re-sync", await swStats(A, pa));
  const store = await pa.evaluate(async () => { const all = await chrome.storage.local.get(null); return Object.fromEntries(Object.entries(all).map(([k, v]) => [k, typeof v === "string" ? v.length : JSON.stringify(v).length])); });
  note("chrome.storage.local keys and sizes (base64 chars)", store);
  const bytes = await pa.evaluate(() => chrome.storage.local.getBytesInUse(null));
  note("chrome.storage.local bytes in use", bytes);

  /* ---- The full tab ---- */
  const tab = await open(A, "app", { width: 1280, height: 800 });
  for (const v of ["home", "history", "contacts", "vaults", "send", "receive", "settings", "security"]) {
    await nav(tab, v);
    await sleep(700);
    await tab.screenshot({ path: path.join(SHOTS, `A-tab-1280-${v}.png`), fullPage: true });
  }
  await nav(pa, "home");
  await sleep(1000);
  await shot(pa, "A-home-final");
} catch (e) {
  ok("run finished", false, e.message);
} finally {
  if (miner) { try { miner.kill(); } catch (e) {} }
  await A.ctx.close().catch(() => {});
  await B.ctx.close().catch(() => {});
  for (const d of [A.dir, B.dir]) fs.rmSync(d, { recursive: true, force: true });
}
const failed = results.filter((r) => r[0] === "FAIL").length;
console.log(`\n${results.length - failed} passed, ${failed} failed, ${problems.length} problems (${el()})`);
for (const p of [...new Set(problems)]) console.log("  - " + p);
fs.writeFileSync(path.join(SHOTS, "numbers.json"), JSON.stringify(numbers, null, 1));
process.exit(failed || problems.length ? 1 : 0);
