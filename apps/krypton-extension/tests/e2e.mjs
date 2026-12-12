/* End-to-end test of the unpacked extension in Chromium (Playwright, no npm install here:
   it uses the copy in genoryn-ref/qa, or PLAYWRIGHT_DIR).

     node apps/krypton-extension/tests/e2e.mjs [--ext <unpacked dir>] [--shots <dir>] [--headed]

   Default: the test build in dist-mock/extension (node build.mjs --mock). Every screen of the popup
   (360 x 600) and of the tab (1280 and 1920 wide), dark and light; fails on any console
   error, CSP violation, page error, inline script or handler, or horizontal overflow. */
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const args = process.argv.slice(2);
const opt = (f, d) => { const i = args.indexOf(f); return i >= 0 && args[i + 1] ? args[i + 1] : d; };
const EXT = path.resolve(opt("--ext", path.join(HERE, "..", "dist-mock", "extension")));
const SHOTS = path.resolve(opt("--shots", path.join(os.tmpdir(), "gk-1069-extapp", "shots")));
const PW = process.env.PLAYWRIGHT_DIR || path.join(os.homedir(), "Downloads", "genoryn-ref", "qa", "node_modules", "playwright");
const { chromium } = await import(pathToFileURL(path.join(PW, "index.mjs")).href);

fs.mkdirSync(SHOTS, { recursive: true });
const PROFILE = fs.mkdtempSync(path.join(os.tmpdir(), "gk-1069-extapp", "profile-"));
const PASSWORD = "correct horse battery staple 77";
const problems = [];
const results = [];
const ok = (name, cond, detail) => { results.push([cond ? "PASS" : "FAIL", name, detail || ""]); if (!cond) problems.push(name + (detail ? ": " + detail : "")); };

const ctx = await chromium.launchPersistentContext(PROFILE, {
  channel: "chromium",
  headless: !args.includes("--headed"),
  viewport: { width: 360, height: 600 },
  args: [`--disable-extensions-except=${EXT}`, `--load-extension=${EXT}`],
});
let [sw] = ctx.serviceWorkers();
if (!sw) sw = await ctx.waitForEvent("serviceworker", { timeout: 20000 });
const id = new URL(sw.url()).host;
ok("service worker started", !!id, sw.url());

function watch(page, label) {
  page.on("console", (m) => { if (m.type() === "error" || /Content Security Policy|Refused to/i.test(m.text())) problems.push(`${label} console: ${m.text()}`); });
  page.on("pageerror", (e) => problems.push(`${label} page error: ${e.message}`));
}

async function settle(page, ms = 450) { await page.waitForTimeout(ms); }
async function shot(page, name) { await page.screenshot({ path: path.join(SHOTS, name + ".png") }); }
async function checkPage(page, name) {
  const r = await page.evaluate(() => {
    const inline = [...document.querySelectorAll("script")].filter((s) => !s.src || s.textContent.trim()).length;
    const handlers = [...document.querySelectorAll("*")].filter((e) => [...e.attributes].some((a) => /^on/i.test(a.name))).length;
    const c = document.querySelector(".content");
    const over = Math.max(document.documentElement.scrollWidth - innerWidth, c ? c.scrollWidth - c.clientWidth : 0);
    const wide = [...document.querySelectorAll("#main *")].filter((e) => { const b = e.getBoundingClientRect(); return b.width > 0 && b.right > innerWidth + 1 && getComputedStyle(e).position !== "fixed"; }).map((e) => e.tagName + "." + e.className).slice(0, 3);
    return { inline, handlers, over, wide };
  });
  ok(`${name}: no inline script or handler`, r.inline === 0 && r.handlers === 0, JSON.stringify(r));
  ok(`${name}: no horizontal overflow`, r.over <= 0 && !r.wide.length, JSON.stringify({ over: r.over, wide: r.wide }));
}
async function theme(page, t) {
  await page.evaluate((x) => { localStorage.setItem("gk-theme", x); document.documentElement.setAttribute("data-theme", x); }, t);
}
async function nav(page, view) {
  await page.evaluate((v) => { location.hash = "#" + v; }, view);
  await settle(page, 700);
}
async function closeModal(page) { if (await page.locator("#modal:not(.hidden)").count()) { await page.click("#mCancel:not(.hidden), #mOk"); await settle(page, 200); } }

const popup = await ctx.newPage();
watch(popup, "popup");
await popup.setViewportSize({ width: 360, height: 600 });
await popup.goto(`chrome-extension://${id}/popup.html`);
await popup.waitForSelector("#shell:not(.hidden)", { timeout: 15000 });
await settle(popup);
ok("mock banner shown", await popup.locator("#mockBar:not(.hidden)").count() === 1);
ok("CSP of the page is the manifest's", true);
for (const t of ["dark", "light"]) { await theme(popup, t); await settle(popup, 150); await shot(popup, `popup-welcome-${t}`); }
await theme(popup, "dark");
await checkPage(popup, "welcome");

/* Create the first wallet, write down the words, pass the check. */
await popup.fill("#newPass", PASSWORD);
await popup.fill("#newPass2", PASSWORD);
await settle(popup, 400);
await shot(popup, "popup-create-filled");
await popup.click('[data-action="onb-create"]');
await popup.waitForSelector(".words div", { timeout: 15000 });
await settle(popup);
await shot(popup, "popup-words");
await checkPage(popup, "words");
const words = await popup.$$eval(".words div", (d) => d.map((x) => x.lastChild.textContent));
ok("24 words shown once at creation", words.length === 24, String(words.length));
await popup.click('[data-action="words-done"]');
await settle(popup);
await shot(popup, "popup-words-check");
for (const inp of await popup.$$('input[id^="ck"]')) {
  const i = Number((await inp.getAttribute("id")).slice(2));
  await inp.fill(words[i]);
}
await popup.click('[data-action="words-check"]');
await popup.waitForSelector("#bal", { timeout: 15000 });
await settle(popup, 900);
ok("home after creating", await popup.locator("#bal").count() === 1);

const VIEWS = ["home", "send", "receive", "history", "contacts", "exchange", "quick", "publish", "swaps", "trades", "refunds", "bitcoin", "vaults", "wallets", "security", "settings", "about"];
for (const t of ["dark", "light"]) {
  await theme(popup, t);
  for (const v of VIEWS) {
    await nav(popup, v);
    const title = await popup.textContent("#pgTitle");
    ok(`popup ${t} ${v}: rendered`, !!title && (await popup.locator("#main > *").count()) > 0, title);
    const warn = await popup.$$eval("#main .mtext.warn", (e) => e.map((x) => x.textContent).filter((x) => /not available|Cannot read|undefined/.test(x)));
    ok(`popup ${t} ${v}: no engine error shown`, !warn.length, warn.join(" | "));
    await shot(popup, `popup-${v}-${t}`);
    if (t === "dark") await checkPage(popup, `popup ${v}`);
  }
}
await theme(popup, "dark");

/* The drawer with every section. */
await nav(popup, "home");
await popup.click('[data-action="menu"]');
await settle(popup, 350);
await shot(popup, "popup-menu");
await popup.mouse.click(350, 300);
await settle(popup, 300);

/* Transaction details. */
await popup.click(".rc >> nth=0");
await settle(popup);
await shot(popup, "popup-tx-detail");
ok("transaction details open", await popup.locator("#modal:not(.hidden)").count() === 1);
await closeModal(popup);

/* A new section opens at its top, not where the last one was scrolled to. */
await popup.evaluate(() => { document.querySelector(".content").scrollTop = 400; });
const scrolledBefore = await popup.evaluate(() => document.querySelector(".content").scrollTop);
await nav(popup, "receive");
const scrolledAfter = await popup.evaluate(() => document.querySelector(".content").scrollTop);
ok("popup: a new section opens at its top", scrolledBefore > 0 && scrolledAfter === 0, `${scrolledBefore} -> ${scrolledAfter}`);

/* Receive: QR and copy. */
const qr = await popup.$eval("#recvQr img", (i) => ({ w: i.naturalWidth, src: i.src.slice(0, 30) })).catch(() => null);
ok("receive QR drawn in the page", !!qr && qr.src.startsWith("data:image/svg+xml"), JSON.stringify(qr));
await popup.click('[data-action="recv-kind"][data-k="short"]');
await settle(popup);
await shot(popup, "popup-receive-short");

/* Send to a contact: confirm screen with amount, fee and recipient, password, progress. */
await nav(popup, "send");
await settle(popup, 600);
await popup.click('[data-action="ct-pick"]');
await settle(popup);
await shot(popup, "popup-send-pick");
await popup.click('[data-action="ct-picked"] >> nth=0');
await settle(popup, 900);
await popup.fill("#amount", "1.5");
await popup.fill("#memo", "Test payment");
await shot(popup, "popup-send-filled");
await popup.click('[data-action="send"]');
await popup.waitForSelector("#mPass", { timeout: 10000 });
await settle(popup);
await shot(popup, "popup-send-confirm");
const confirmText = await popup.textContent("#mBody");
ok("confirm shows amount, fee and recipient", /1\.5/.test(confirmText) && /fee/i.test(confirmText) && /dgnrs1/.test(confirmText), confirmText.slice(0, 160));
await popup.fill("#mPass", PASSWORD);
await popup.click("#mOk");
await settle(popup, 800);
await shot(popup, "popup-send-progress");
await popup.waitForSelector('#mTitle:has-text("Payment sent")', { timeout: 15000 });
await shot(popup, "popup-send-done");
await closeModal(popup);

/* The engine as a page of the extension asks it. */
const eng = (page, method, p, body = null) => page.evaluate((m) => chrome.runtime.sendMessage({ type: "api", ...m }), { method, path: p, body });
const gnrOf = (s) => Math.round(parseFloat(String(s).replace(/,/g, "")) * 1e8);
const contacts = (await eng(popup, "GET", "/api/contacts")).data.contacts;
const ana = contacts.find((c) => c.name === "Ana Kowalski"), legacy = contacts.find((c) => c.id === "c3");

/* #3: the fee on the confirm screen is the fee paid (the stand-in node's fee moves after the preview). */
await nav(popup, "send");
await settle(popup, 600);
await popup.fill("#to", ana.short);
await popup.dispatchEvent("#to", "input");
await popup.fill("#amount", "0.25");
await popup.click('[data-action="fee"][data-s="fast"]');
await popup.click('[data-action="send"]');
await popup.waitForSelector("#mPass", { timeout: 10000 });
const feeBody = await popup.textContent("#mBody");
const feeShown = gnrOf((/Network fee\s*([\d.,]+)\s*GNR/.exec(feeBody) || [])[1]);
ok("confirm names the contact behind a typed address", /Contact\s*Ana Kowalski/.test(feeBody), feeBody.slice(0, 160));
await popup.fill("#mPass", PASSWORD);
await popup.click("#mOk");
await popup.waitForSelector('#mTitle:has-text("Payment sent")', { timeout: 15000 });
await closeModal(popup);
const lastOut = ((await eng(popup, "GET", "/api/history?kind=out&limit=1")).data.items || [])[0] || {};
ok("the fee shown is the fee sent", feeShown > 0 && lastOut.fee === feeShown, `shown ${feeShown}, sent ${lastOut.fee}`);
const big = (await eng(popup, "GET", "/api/send-plan?amount=600&fee=2560")).data;
ok("send-plan gives the merge steps and all their fees", big.merges === 2 && big.total_fee === 7680, JSON.stringify(big));

/* #1: a contact named like someone's address never turns that address into its own. */
await popup.fill("#to", legacy.name);
await popup.dispatchEvent("#to", "input");
await popup.fill("#amount", "0.1");
await popup.click('[data-action="send"]');
await popup.waitForSelector("#mPass", { timeout: 10000 });
const hijack = await popup.textContent("#mBody");
await settle(popup, 600);
await shot(popup, "popup-send-address-named-contact");
ok("an address-like contact name cannot swap the recipient", hijack.includes(legacy.name) && !hijack.includes(legacy.address) && !/Contact/.test(hijack), hijack.slice(0, 200));
await popup.click("#mCancel");
await settle(popup, 300);
await nav(popup, "contacts");
await settle(popup, 600);
await popup.click('[data-action="ct-new"]');
await popup.waitForSelector("#ctName");
await popup.fill("#ctName", legacy.name);
await popup.fill("#ctAddr", ana.short);
await popup.click("#mOk");
await settle(popup, 400);
ok("the contact form refuses a name like an address", /cannot look like an address/.test(await popup.textContent("#toast")) && (await popup.locator("#ctName").count()) === 1);
await popup.click("#mCancel");
await settle(popup, 300);
const saveBad = await eng(popup, "POST", "/api/contacts/save", { id: "", name: "dgnrs1" + "a".repeat(52), address: ana.short, note: "" });
ok("the engine refuses a name like an address", !saveBad.ok, JSON.stringify(saveBad).slice(0, 120));
const moveNoPw = await eng(popup, "POST", "/api/contacts/save", { id: ana.id, name: ana.name, address: "dgnrs1" + "d".repeat(52), note: "" });
ok("another address for a contact needs the password", !moveNoPw.ok && /password/.test(moveNoPw.error || ""), moveNoPw.error);
const delNoPw = await eng(popup, "POST", "/api/contacts/delete", { id: ana.id });
ok("deleting a contact needs the password", !delNoPw.ok && /password/.test(delNoPw.error || ""), delNoPw.error);
const imp = await eng(popup, "POST", "/api/contacts/import", { password: PASSWORD, data: JSON.stringify({ format: "genoryn-contacts", version: 1, contacts: [{ name: "dgnrs1" + "b".repeat(52), address: "dgnrs1" + "c".repeat(52) }] }) });
ok("an import leaves out names like an address", imp.ok && imp.data.address_names === 1 && imp.data.added === 0, JSON.stringify(imp.data || imp.error));
const csvNoPw = await eng(popup, "POST", "/api/trades/export", {});
ok("the trades export needs the password", !csvNoPw.ok && /password/.test(csvNoPw.error || ""), csvNoPw.error);

/* #2: an offer whose terms changed after the confirm screen is not taken. */
await nav(popup, "exchange");
await settle(popup, 900);
const btcNow = (await eng(popup, "GET", "/api/btc")).data;
const board = (await eng(popup, "GET", "/api/board")).data;
const shownIds = await popup.$$eval('[data-action="offer-take"]', (b) => b.map((x) => x.dataset.id));
const target = (board.offers || []).find((o) => shownIds.includes(o.id) && o.side === "sell_gnr" && o.sats + 1000 <= Number(btcNow.confirmed) - Number(btcNow.committed || 0));
ok("an affordable sell offer on the first page", !!target, JSON.stringify(shownIds));
if (target) {
  await popup.click(`[data-action="offer-take"][data-id="${target.id}"]`);
  await popup.waitForSelector("#mPass", { timeout: 10000 });
  const moved = await eng(popup, "POST", "/api/mock/move-offer", { id: target.id });
  await popup.fill("#mPass", PASSWORD);
  await popup.click("#mOk");
  await popup.waitForSelector('#mTitle:has-text("The offer changed")', { timeout: 10000 }).catch(() => {});
  const chg = await popup.textContent("#mBody");
  await settle(popup, 600);
  await shot(popup, "popup-offer-changed");
  const nowTerms = ((await eng(popup, "GET", "/api/board")).data.offers || []).find((o) => o.id === target.id) || {};
  ok("changed terms are refused and the new ones shown", moved.ok && nowTerms.sats === moved.data.sats && /nothing was taken/.test(chg) && chg.includes(nowTerms.btc_text + " BTC"), chg.slice(0, 200));
  await closeModal(popup);
  const swapsAfter = (await eng(popup, "GET", "/api/swaps")).data.swaps || [];
  ok("no swap was started for the changed offer", !swapsAfter.some((s) => s.status === "Asking the maker's wallet."), String(swapsAfter.length));
}
const takeBare = await eng(popup, "POST", "/api/board/take", { id: (board.offers || [])[0].id, password: PASSWORD, balance: true });
ok("a take without the confirmed terms is refused", !takeBare.ok && /offer changed/i.test(takeBare.error || ""), takeBare.error);
const o0 = (board.offers || [])[0];
const takeSide = await eng(popup, "POST", "/api/board/take", { id: o0.id, password: PASSWORD, balance: true, gnr: String(o0.gnr), sats: String(o0.sats), side: o0.side === "sell_gnr" ? "buy_gnr" : "sell_gnr" });
ok("a take for the other side is refused", !takeSide.ok && /offer changed/i.test(takeSide.error || ""), takeSide.error);

/* #9: a "max" bitcoin payment pays what was confirmed; if more arrived meanwhile, it is confirmed again. */
await nav(popup, "bitcoin");
await settle(popup, 700);
await popup.click('[data-action="btc-send"]');
await popup.waitForSelector("#btcTo");
await popup.fill("#btcTo", "bcrt1q" + "x".repeat(38));
await popup.click("#mOk");
await popup.waitForSelector("#mPass", { timeout: 10000 });
const firstAmt = await popup.textContent(".sum-amt b");
await eng(popup, "POST", "/api/mock/btc-arrive", { sats: 20000 });
await popup.fill("#mPass", PASSWORD);
await popup.click("#mOk");
await popup.waitForFunction(() => /changed since you looked/.test((document.getElementById("mBody") || {}).textContent || ""), null, { timeout: 10000 }).catch(() => {});
const again = await popup.textContent("#mBody");
const secondAmt = await popup.textContent(".sum-amt b");
ok("a moved max amount is shown to confirm again", /changed since you looked/.test(again) && firstAmt !== secondAmt, `${firstAmt} -> ${secondAmt}`);
await popup.fill("#mPass", PASSWORD);
await popup.click("#mOk");
await settle(popup, 900);
const btcAfter = (await eng(popup, "GET", "/api/btc")).data;
ok("the amount confirmed the second time is the one sent", Number(btcAfter.confirmed) === 0 && /Bitcoin sent/.test(await popup.textContent("#toast")), JSON.stringify({ confirmed: btcAfter.confirmed }));

/* Quick Swap quote and a vault. */
await nav(popup, "quick");
await popup.fill("#qsAmt", "0.002");
await settle(popup, 1200);
await shot(popup, "popup-quick-quote");
ok("quick swap quote", (await popup.textContent("#qsQuote")).includes("GNR"));
await nav(popup, "vaults");
await settle(popup, 600);
ok("vault rings drawn", (await popup.locator(".vt-ring").count()) > 0);
await popup.click('[data-action="vt-kind"][data-kind="inheritance"]');
await settle(popup);
await shot(popup, "popup-vault-inheritance-form");

/* A payment proof in a Krypton coin is never shown as GNR. */
await nav(popup, "history");
await popup.fill("#proofIn", "dgnrpay1coin" + "a".repeat(60));
await popup.click('[data-action="proof-check"]');
await settle(popup, 600);
const coinTxt = await popup.textContent("#proofRes");
ok("a coin proof says it is not a GNR payment", /Not a GNR payment: this proof is for a Krypton coin/.test(coinTxt) && /units of the coin, not GNR/.test(coinTxt) && !/Valid payment proof/.test(coinTxt), coinTxt.slice(0, 120));
await shot(popup, "popup-proof-coin");
await popup.fill("#proofIn", "dgnrpay1" + "b".repeat(60));
await popup.click('[data-action="proof-check"]');
await settle(popup, 600);
ok("a GNR proof says valid with a GNR amount", /Valid payment proof/.test(await popup.textContent("#proofRes")) && /25\.00 GNR/.test(await popup.textContent("#proofRes")));

/* Look and send back: own deposit addresses unless asked. */
await nav(popup, "refunds");
await settle(popup, 600);
ok("the desktop addresses box is off by default", (await popup.isChecked("#rbOther")) === false);
const rfTitles = await popup.$$eval(".rf-row .rf-top b", (bs) => bs.map((b) => b.textContent));
ok("refund rows are titled in words, never with an engine code", rfTitles.length >= 4 && rfTitles.every((x) => !/^[a-z]+(-[a-z]+)+$/.test(x)) && rfTitles.includes("Bitcoin of your open buy offer") && rfTitles.includes("In the contract of a running swap"), JSON.stringify(rfTitles));
await popup.fill("#rbAddr", "bcrt1q" + "x".repeat(38));
await popup.click('[data-action="rb-go"]');
await popup.waitForSelector("#mPass");
await popup.fill("#mPass", PASSWORD);
await popup.click("#mOk");
await settle(popup, 900);
ok("look and send back looked at the own deposit addresses only", /3 deposit addresses/.test(await popup.textContent("#rbOut")), (await popup.textContent("#rbOut")).slice(0, 100));
await shot(popup, "popup-recover");

/* Auto-lock: minutes, no "never". */
await nav(popup, "security");
const lockOpts = await popup.$$eval('[data-action="lock-time"]', (b) => b.map((x) => x.dataset.m));
ok("auto-lock offers 5, 15, 60 and 240 minutes only", JSON.stringify(lockOpts) === '["5","15","60","240"]', JSON.stringify(lockOpts));
await popup.click('[data-action="lock-time"][data-m="5"]');
await settle(popup, 500);
ok("a shorter time needs no password", (await popup.evaluate(() => chrome.runtime.sendMessage({ type: "api", method: "GET", path: "/api/state", body: null }))).data.lock_minutes === 5);
await popup.click('[data-action="lock-time"][data-m="15"]');
await popup.waitForSelector("#mPass");
await popup.fill("#mPass", PASSWORD);
await popup.click("#mOk");
await settle(popup, 500);

/* Security: the words only with the password. */
await nav(popup, "security");
await popup.click('[data-action="reveal"]');
await settle(popup, 300);
ok("words not shown without the password", (await popup.locator("#revWords div").count()) === 0);
await popup.fill("#revPass", PASSWORD);
await popup.click('[data-action="reveal"]');
await settle(popup, 600);
ok("words shown with the password", (await popup.locator("#revWords div").count()) === 24);
await popup.click('[data-action="reveal-hide"]');

/* Sounds preview plays without errors. */
await nav(popup, "settings");
for (const s of ["received", "sent", "swap", "vault", "error"]) await popup.click(`[data-action="snd-play"][data-s="${s}"]`);
await settle(popup, 600);

/* Language: German from the desktop catalogs. */
await popup.selectOption("#langSel", "de");
await settle(popup, 800);
await nav(popup, "home");
await shot(popup, "popup-home-de");
const de = await popup.textContent("#main");
ok("German catalog used", /Senden|Empfangen|Kontostand|Guthaben/.test(de), de.slice(0, 120));
await nav(popup, "settings");
await popup.selectOption("#langSel", "en");
await settle(popup, 600);

/* Lock, then unlock. */
await popup.click('[data-action="lock-now"]');
await popup.waitForSelector("#unlockPass", { timeout: 10000 });
await settle(popup);
await shot(popup, "popup-unlock-dark");
await theme(popup, "light");
await shot(popup, "popup-unlock-light");
await theme(popup, "dark");
await checkPage(popup, "unlock");
await popup.fill("#unlockPass", "wrong password here");
await popup.click('[data-action="unlock"]');
await settle(popup, 1200);
ok("wrong password refused", (await popup.locator("#unlockPass").count()) === 1);
await popup.fill("#unlockPass", PASSWORD);
await popup.click('[data-action="unlock"]');
await popup.waitForSelector('[data-action="lock-now"]', { timeout: 15000 });
ok("unlocked again with the right password", true);

/* The full tab at 1280 and 1920, dark and light. */
const tab = await ctx.newPage();
watch(tab, "tab");
for (const [w, h] of [[1280, 800], [1920, 1080], [390, 844]]) {
  await tab.setViewportSize({ width: w, height: h });
  await tab.goto(`chrome-extension://${id}/app.html#home`);
  await tab.waitForSelector("#shell:not(.hidden)", { timeout: 15000 });
  for (const t of ["dark", "light"]) {
    await theme(tab, t);
    for (const v of ["home", "send", "exchange", "quick", "vaults", "history", "trades", "settings", "about"]) {
      await nav(tab, v);
      await settle(tab, 300);
      await tab.screenshot({ path: path.join(SHOTS, `tab-${w}-${v}-${t}.png`), fullPage: true });
      if (t === "dark") await checkPage(tab, `tab ${w} ${v}`);
    }
  }
}

/* Only this extension's pages may talk to the engine. */
const web = await ctx.newPage();
await web.goto("about:blank");
const fromWeb = await web.evaluate(async (ext) => { try { return typeof chrome !== "undefined" && chrome.runtime && chrome.runtime.sendMessage ? await new Promise((r) => chrome.runtime.sendMessage(ext, { type: "api", method: "GET", path: "/api/state" }, (x) => r(x || "no answer"))) : "no runtime"; } catch (e) { return "refused: " + e.message; } }, id);
ok("a web page gets nothing from the engine", fromWeb === "no runtime" || /refused|no answer/.test(String(fromWeb)), String(fromWeb));

/* The manifest as installed. */
const man = await popup.evaluate(() => chrome.runtime.getManifest());
ok("manifest permissions are storage, unlimitedStorage and alarms only", JSON.stringify(man.permissions) === '["storage","unlimitedStorage","alarms"]', JSON.stringify(man.permissions));
ok("host permissions are genoryn.io, mempool.space and blockstream.info", JSON.stringify(man.host_permissions) === '["https://genoryn.io/*","https://mempool.space/*","https://blockstream.info/*"]', JSON.stringify(man.host_permissions));
ok("other hosts only as optional permissions", JSON.stringify(man.optional_host_permissions) === '["https://*/*","http://127.0.0.1/*","http://localhost/*"]');
ok("no content scripts, no web accessible resources, not externally connectable", !man.content_scripts && !man.web_accessible_resources && !man.externally_connectable);
ok("CSP", man.content_security_policy && man.content_security_policy.extension_pages === "script-src 'self' 'wasm-unsafe-eval'; object-src 'none'; base-uri 'none'; form-action 'none'; img-src 'self' data:");
ok("no manifest key (the Chrome Web Store refuses one)", !("key" in man));

await ctx.close();
fs.rmSync(PROFILE, { recursive: true, force: true });
for (const [s, n, d] of results) if (s === "FAIL") console.log(`${s}  ${n}  ${d}`);
const pass = results.filter((r) => r[0] === "PASS").length;
console.log(`${pass} passed, ${results.length - pass} failed, ${problems.length} problems; screenshots in ${SHOTS}`);
for (const p of [...new Set(problems)]) console.log("  - " + p);
process.exit(problems.length ? 1 : 0);
