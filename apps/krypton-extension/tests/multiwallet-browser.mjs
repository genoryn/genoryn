/* Synthetic two-tab regression. Run build.mjs --mock first. Never opens real wallets. */
import assert from "node:assert/strict";
import http from "node:http";
import fs from "node:fs/promises";
import path from "node:path";
import { createRequire } from "node:module";
import { createEngine } from "../src/engine-mock.js";
import { createRequestGuard } from "../src/request-guard.js";
const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_DIR || "playwright");
const directory = path.resolve("apps/krypton-extension/dist-mock/extension");
const password = "Disposable synthetic fixture 8362!", memory = new Map();
const engine = await createEngine({ get: async k => memory.get(k), set: async (k, v) => memory.set(k, v) });
const guard = createRequestGuard();
await engine.handle("POST", "/api/wallets/add", JSON.stringify({ name: "Wallet A", password }));
let createdWords = "", holdHistory = false, historyHeld = null, releaseHistory = null, sendCount = 0;
const types = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".json": "application/json", ".svg": "image/svg+xml", ".png": "image/png", ".webp": "image/webp", ".woff2": "font/woff2" };
const server = http.createServer(async (request, response) => {
  try {
    const url = new URL(request.url, "http://localhost");
    if (url.pathname === "/fixture-api") {
      let input = ""; for await (const chunk of request) input += chunk;
      const message = JSON.parse(input);
      let result;
      if (message.type === "hello") result = { mock: true, version: "1.0.72" };
      else {
        try {
          if (message.path === "/api/send") sendCount++;
          const data = JSON.parse(await guard(engine, message));
          if (message.path === "/api/wallets/add" && data.mnemonic) createdWords = data.mnemonic;
          result = { ok: true, data };
          if (message.path.startsWith("/api/history?") && holdHistory) {
            holdHistory = false;
            await new Promise(done => { releaseHistory = done; if (historyHeld) historyHeld(); });
          }
        } catch (error) { result = { ok: false, error: String(error.message || error) }; }
      }
      response.writeHead(200, { "Content-Type": "application/json" }); response.end(JSON.stringify(result)); return;
    }
    const file = path.resolve(directory, "." + decodeURIComponent(url.pathname));
    if (!file.startsWith(directory + path.sep)) throw Error("path");
    response.writeHead(200, { "Content-Type": types[path.extname(file)] || "application/octet-stream" });
    response.end(await fs.readFile(file));
  } catch { response.writeHead(404); response.end(); }
});
await new Promise(done => server.listen(0, "127.0.0.1", done));
const base = "http://127.0.0.1:" + server.address().port;
const browser = await chromium.launch({ headless: true, channel: "chrome" });
const errors = [];
async function open() {
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  page.on("pageerror", error => errors.push(error.message));
  await page.route("**/*", route => route.request().url().startsWith(base) || route.request().url().startsWith("data:") ? route.continue() : route.abort());
  await page.addInitScript(({ base }) => {
    // Never touch the system clipboard while exercising a payment disclosure.
    Object.defineProperty(navigator, "clipboard", { value: {
      writeText: async value => { window.fixtureClipboard = value; },
      readText: async () => window.fixtureClipboard,
    } });
    window.chrome = { runtime: { getURL: p => base + "/" + p, getManifest: () => ({ version: "1.0.72" }), sendMessage: async message => (await fetch(base + "/fixture-api", { method: "POST", body: JSON.stringify(message) })).json(), connect: () => ({ onDisconnect: { addListener() {} }, postMessage() {} }) }, storage: { local: { get: async () => ({}), set: async () => {} } }, tabs: { create() {} } };
  }, { base });
  await page.goto(base + "/app.html");
  await page.waitForSelector(".wchip");
  return page;
}
const navigate = (page, name) => page.evaluate(async name => (await import("/ui/shell.js")).go(name), name);
const refresh = page => page.evaluate(async () => (await import("/ui/state.js")).refresh());
async function choose(page, id) {
  await page.click('[data-action="switcher"]');
  await page.click(`[data-action="pick-wallet"][data-id="${id}"]`);
  await page.waitForFunction(id => document.querySelector(".wchip b")?.textContent === id, id === "main" ? "Wallet A" : id === walletB ? "Wallet B" : "Restored fixture");
}
let walletB;
try {
  const first = await open();
  await navigate(first, "wallets");
  await first.click('[data-action="w-add"]');
  await first.fill("#newName", "Wallet B"); await first.fill("#newPass", password); await first.fill("#newPass2", password);
  await first.click('[data-action="onb-create"]'); await first.fill("#mPass", password); await first.click("#mOk");
  await first.waitForSelector('[data-action="words-done"]');
  await first.click('[data-action="words-done"]');
  const indices = await first.locator('input[id^="ck"]').evaluateAll(nodes => nodes.map(node => Number(node.id.slice(2))));
  assert.equal(indices.length, 3);
  for (const index of indices) await first.fill("#ck" + index, createdWords.split(/\s+/)[index].replace(/-\d+$/, ""));
  await first.click('[data-action="words-check"]');
  await first.waitForFunction(() => document.querySelector("#toast")?.textContent.includes("does not match"));
  assert.equal(await first.locator('input[id^="ck"]').count(), 3, "missing numeric suffixes do not pass the backup check");
  for (const index of indices) await first.fill("#ck" + index, createdWords.split(/\s+/)[index]);
  createdWords = "";
  await first.click('[data-action="words-check"]');
  await first.waitForFunction(() => document.querySelector(".wchip b")?.textContent === "Wallet B");
  walletB = JSON.parse(await engine.handle("GET", "/api/wallets", "")).active;
  assert.notEqual(walletB, "main");

  await navigate(first, "wallets"); await first.click('[data-action="w-add"]');
  await first.click('[data-action="onb-mode"][data-m="restore"]');
  await first.fill("#newName", "Restored fixture"); await first.fill("#newPass", password);
  await first.fill("#restoreWords", Array.from({ length: 24 }, (_, index) => "synthetic-" + index).join(" "));
  await first.click('[data-action="onb-restore"]'); await first.fill("#mPass", password); await first.click("#mOk");
  await first.waitForFunction(() => document.querySelector(".wchip b")?.textContent === "Restored fixture");
  assert.equal(JSON.parse(await engine.handle("GET", "/api/wallets", "")).wallets.length, 3, "create and restore add distinct wallets");
  await choose(first, "main");
  await navigate(first, "history"); await first.waitForFunction(() => document.querySelector("#hist")?.textContent.includes("Invoice 2026-118"));
  await first.locator("#hist .rc.in").first().click();
  assert.equal(await first.locator('[data-action="copy-proof"]').count(), 0, "incoming records have no disclosure");
  await first.click("#mOk");
  await first.locator("#hist .rc.out:has(.rc-proof)").first().click();
  assert.match(await first.innerText("#mBody"), /payment amount, recipient and memo/);
  await first.click('[data-action="copy-proof"]');
  await first.waitForFunction(() => window.fixtureClipboard?.startsWith("gnrpay1"));
  const code = await first.evaluate(() => window.fixtureClipboard);
  const [download] = await Promise.all([first.waitForEvent("download"), first.click('[data-action="save-proof"]')]);
  assert.equal(download.suggestedFilename(), "genoryn-payment-proof.txt");
  assert.ok(await fs.readFile(await download.path(), "utf8") === code, "file and clipboard must contain the same proof");
  await download.delete();
  await first.click("#mOk");
  await first.fill("#proofIn", code);
  await first.click('[data-action="proof-check"]');
  await first.waitForFunction(() => document.querySelector("#proofRes")?.textContent.includes("Valid payment proof"));
  const report = JSON.parse(await engine.handle("POST", "/api/verify-proof", JSON.stringify({ proof: code })));
  assert.ok((await first.innerText("#proofRes")).includes(report.recipient), "show the complete recipient");
  await first.fill("#proofIn", "edited");
  assert.equal(await first.textContent("#proofRes"), "", "editing a proof clears the result");
  const second = await open();
  const held = new Promise(done => { historyHeld = done; }); holdHistory = true;
  await navigate(first, "history"); await held;
  await choose(second, walletB); await refresh(first);
  await first.waitForFunction(() => document.querySelector("#hist")?.textContent.includes("No transactions yet"));
  releaseHistory(); releaseHistory = null;
  await first.waitForTimeout(150);
  assert.doesNotMatch(await first.textContent("#hist"), /Invoice|Coffee|Salary/, "old history cannot repaint the newly selected wallet");

  await choose(second, "main"); await refresh(first);
  await choose(second, walletB); // Deliberately leave the first tab's state at A.
  const unseenSwitch = await first.evaluate(async () => {
    try { await (await import("/ui/api.js")).api("/api/contacts", null, { poll: true }); return false; }
    catch (error) { return error.walletChanged === true; }
  });
  assert.equal(unseenSwitch, true, "a scoped read cannot obtain B while the page still shows A");
  await first.waitForFunction(() => document.querySelector(".wchip b")?.textContent === "Wallet B");
  assert.doesNotMatch(await first.textContent("#toast"), /active wallet changed/, "background resynchronization does not toast a stale-read error");

  await choose(second, "main"); await refresh(first); await navigate(first, "send");
  const contact = JSON.parse(await engine.handle("GET", "/api/contacts", "")).contacts[0];
  await first.fill("#to", contact.address); await first.fill("#amount", "1.5");
  await first.click('[data-action="send"]'); await first.waitForSelector("#mPass");
  await choose(second, walletB); await refresh(first);
  await first.waitForFunction(() => document.querySelector("#modal")?.classList.contains("hidden"));
  assert.equal(await first.locator("#mPass").count(), 0, "cross-tab switch clears the pending password confirmation");
  assert.equal(await first.inputValue("#amount"), "", "send form starts empty for the new wallet");
  assert.equal(sendCount, 0, "switching does not submit or retry a payment");
  await navigate(first, "security");
  await first.fill("#revPass", password);
  await first.click('[data-action="reveal"]');
  await first.waitForSelector("#revWords > div");
  assert.equal(await first.locator("#revWords > div").count(), 24);
  await first.selectOption("#revSel", "main");
  assert.equal(await first.locator("#revWords > div").count(), 0, "selecting another wallet conceals the old phrase");
  // Hold a synthetic response until the user has selected another wallet and come back.
  const delayed = await first.evaluate(async password => {
    const runtime = window.chrome.runtime, original = runtime.sendMessage;
    let release, notify;
    const ready = new Promise(resolve => { notify = resolve; });
    const pending = new Promise(resolve => { release = resolve; });
    runtime.sendMessage = async message => {
      const result = await original(message);
      if (message.path === "/api/wallets/reveal") { notify(); await pending; }
      return result;
    };
    document.querySelector("#revPass").value = password;
    document.querySelector('[data-action="reveal"]').click();
    await ready;
    const selector = document.querySelector("#revSel");
    const id = selector.value;
    selector.value = [...selector.options].find(o => o.value !== id).value;
    selector.dispatchEvent(new Event("change", { bubbles: true }));
    selector.value = id;
    selector.dispatchEvent(new Event("change", { bubbles: true }));
    release();
    runtime.sendMessage = original;
    await new Promise(resolve => setTimeout(resolve, 50));
    return document.querySelectorAll("#revWords > div").length;
  }, password);
  assert.equal(delayed, 0, "a delayed reveal cannot reappear after a selection change");
  for (const operation of ["switch", "lock"]) {
    await navigate(first, "wallets"); await first.click('[data-action="w-add"]');
    await first.fill("#newName", "Backup fixture " + operation);
    await first.fill("#newPass", password); await first.fill("#newPass2", password);
    await first.click('[data-action="onb-create"]'); await first.fill("#mPass", password); await first.click("#mOk");
    await first.waitForSelector('[data-action="words-done"]');
    createdWords = "";
    await refresh(second);
    if (operation === "switch") await choose(second, "main");
    else {
      await second.click('[data-action="lock-now"]');
      await second.waitForSelector("#unlockPass");
    }
    await refresh(first);
    assert.equal(await first.locator(".words > div").count(), 0, "cross-tab " + operation + " clears the new phrase");
    if (operation === "lock") {
      await first.fill("#unlockPass", password);
      await first.click("#unlockBtn");
      await first.waitForSelector(".wchip");
      assert.equal(await first.locator(".words > div").count(), 0, "unlock does not redisplay a phrase");
    }
  }
  assert.deepEqual(errors, []);
  console.log("PASS: extension create, restore, header switch, payment proof export and verification, delayed history isolation, unseen-switch resync and cross-tab payment cancellation");
} finally {
  if (releaseHistory) releaseHistory();
  await browser.close(); await new Promise(done => server.close(done));
}
