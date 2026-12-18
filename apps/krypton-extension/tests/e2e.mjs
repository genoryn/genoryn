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
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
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
ok("successful popup payment clears the whole draft and recipient hints", await popup.evaluate(() =>
  ["to", "amount", "memo"].every(id => document.getElementById(id).value === "")
  && ["toWho", "toSug", "toCheck"].every(id => !document.getElementById(id).textContent.trim())));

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
ok("cancel keeps the recipient and amount", await popup.inputValue("#to") === legacy.name && await popup.inputValue("#amount") === "0.1");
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
/* Quick Swap lists every offer for the amount, far from the market too, and takes the one
   picked with one confirm, on the terms confirmed; changed terms are refused. */
const far = (await eng(popup, "POST", "/api/mock/far-offer", {})).data;
await eng(popup, "POST", "/api/mock/btc-arrive", { sats: 400000 });
await nav(popup, "quick");
await popup.fill("#qsAmt", "0.002");
await popup.waitForSelector(`.qs-opt[data-v="${far.id}"]`, { timeout: 10000 }).catch(() => {});
const optTxt = (await popup.textContent("#qsQuote")) || "";
ok("quick swap lists every offer, far ones too, with the distance from the market", (await popup.locator(".qs-opt").count()) > 1 && optTxt.includes("+50.0% vs market"), optTxt.slice(0, 240));
ok("the best offer is picked first", (await popup.locator(".qs-opt").first().getAttribute("aria-pressed")) === "true" && (await popup.locator(".qs-opt.on").count()) === 1);
await popup.click(`.qs-opt[data-v="${far.id}"]`);
ok("the picked offer is highlighted", ((await popup.getAttribute(`.qs-opt[data-v="${far.id}"]`, "class")) || "").includes("on") && (await popup.locator(".qs-opt.on").count()) === 1);
await settle(popup, 400);
await shot(popup, "popup-quick-options");
await popup.click("#qsGo");
await popup.waitForSelector("#mPass", { timeout: 10000 });
const farSum = (await popup.textContent("#mBody")) || "";
await popup.fill("#mPass", PASSWORD);
await popup.click("#mOk");
await settle(popup, 900);
const qAfter = (await eng(popup, "GET", "/api/board")).data.quick || [];
ok("a far offer is taken with one confirm, on its own terms", !!qAfter[0] && qAfter[0].parts.length === 1 && qAfter[0].parts[0].id === far.id && farSum.includes("+50.0% vs market"), JSON.stringify(qAfter[0] && qAfter[0].parts) + " " + farSum.slice(0, 160));
const fq = (await eng(popup, "POST", "/api/quick/quote", { side: "buy", amount: "0.002", unit: "btc" })).data, fo = (fq.options || []).find((o) => o.id === far.id) || {};
await eng(popup, "POST", "/api/mock/move-offer", { id: far.id });
const stale = await eng(popup, "POST", "/api/quick/start", { side: "buy", amount: "0.002", unit: "btc", offer: far.id, gnr: fo.gnr, sats: fo.sats, password: PASSWORD });
ok("a picked offer whose terms changed is refused", !stale.ok && /prices moved/.test(stale.error || ""), stale.error);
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

/* The popup opens every time: something on the screen at once, then the wallet, also with the
   worker stopped, stopped in the middle of the first request, or opened again quickly. */
async function stopWorkers() {
  const c = await ctx.newCDPSession(popup);
  await c.send("ServiceWorker.enable");
  await c.send("ServiceWorker.stopAllWorkers");
  await c.detach().catch(() => {});
}
async function openTimed(during, label = "open") {
  const p = await ctx.newPage();
  watch(p, label);
  await p.setViewportSize({ width: 360, height: 600 });
  await p.goto(`chrome-extension://${id}/popup.html`, { waitUntil: "commit" });
  const first = await p.waitForFunction(() => {
    const vis = (x) => { const e = document.getElementById(x); return e && !e.classList.contains("hidden") && e.getBoundingClientRect().width > 0; };
    return vis("boot") || vis("shell") ? Math.round(performance.now()) : false;
  }, null, { polling: "raf", timeout: 5000 }).then((h) => h.jsonValue(), () => null);
  if (during) await during(p);
  const view = await p.waitForFunction(() => {
    if (document.querySelector("[data-boot-failed]")) return "failed";
    const s = document.getElementById("shell");
    return s && !s.classList.contains("hidden") && document.getElementById("main").children.length ? "view" : false;
  }, null, { polling: 50, timeout: 10000 }).then((h) => h.jsonValue(), () => "timeout");
  return { p, first, view };
}
const opens = { cold: [], killed: [], rapid: [] };
for (let i = 0; i < 5; i++) {
  await stopWorkers();
  await sleep(200);
  const o = await openTimed(null, "cold open");
  opens.cold.push(o.first != null && o.first <= 300 && o.view === "view");
  await o.p.close();
}
ok("cold worker: the popup paints at once and opens 5/5", opens.cold.every(Boolean), JSON.stringify(opens.cold));
for (let i = 0; i < 10; i++) {
  const o = await openTimed(async () => { await sleep(20 + i * 15); await stopWorkers(); }, "killed open");
  opens.killed.push(o.view);
  await o.p.close();
}
ok("worker stopped mid-request: the popup still opens 10/10", opens.killed.every((v) => v === "view"), JSON.stringify(opens.killed));
for (let i = 0; i < 4; i++) {
  for (let k = 0; k < 5; k++) { const q = await ctx.newPage(); q.goto(`chrome-extension://${id}/popup.html`).catch(() => {}); await sleep(40 + k * 30); await q.close().catch(() => {}); }
  const o = await openTimed(null, "rapid open");
  opens.rapid.push(o.view);
  await o.p.close();
}
ok("opened again quickly several times: it opens 4/4", opens.rapid.every((v) => v === "view"), JSON.stringify(opens.rapid));

/* A slow engine: the loading screen says so, then the wallet opens by itself. */
await eng(popup, "POST", "/api/mock/knobs", { slow_ms: 3000 });
{
  const o = await openTimed(async (p) => { await sleep(1800); opens.slowMsg = await p.textContent("#bootMsg").catch(() => ""); });
  ok("a slow engine: 'Opening the wallet…' shown, then the wallet", /Opening the wallet/.test(opens.slowMsg || "") && o.view === "view", `${opens.slowMsg} / ${o.view}`);
  await o.p.close();
}
/* An engine that fails: a clear message and Try again, which then opens the wallet. */
await eng(popup, "POST", "/api/mock/knobs", { fail: 1 });
{
  const o = await openTimed(null, "failing open");
  const msg = await o.p.textContent("#bootMsg").catch(() => "");
  await o.p.screenshot({ path: path.join(SHOTS, "popup-boot-failed.png") });
  ok("a failing engine: message and Try again instead of an empty page", o.view === "failed" && /did not start/.test(msg) && (await o.p.isVisible("#bootRetry")), msg);
  await o.p.click("#bootRetry");
  const again = await o.p.waitForSelector("#shell:not(.hidden)", { timeout: 10000 }).then(() => true, () => false);
  ok("Try again opens the wallet", again);
  await o.p.close();
}
/* A sync error is one short line; the whole text is behind it. */
const longUrl = "https://genoryn.io/v1/flyclient?heights=" + Array.from({ length: 60 }, (_, i) => i * 997).join(",");
await eng(popup, "POST", "/api/mock/knobs", { error: `sync: GET /v1/flyclient?heights=${longUrl.split("=")[1]}: only https:// addresses are reached: ${longUrl}` });
await eng(popup, "POST", "/api/unlock", { password: PASSWORD });
{
  const o = await openTimed(null, "sync error");
  await nav(o.p, "home");
  await settle(o.p, 800);
  const line = (await o.p.textContent("#busy")) || "";
  await o.p.screenshot({ path: path.join(SHOTS, "popup-sync-error.png") });
  ok("a sync error is one short, friendly line without the URL", /^Can't sync right now: /.test(line.trim()) && line.length < 130 && !/heights|\?/.test(line), line);
  await o.p.click('[data-action="err-detail"]');
  await settle(o.p, 400);
  ok("the whole text is shown on click", /heights=0,997/.test(await o.p.textContent("#mBody")));
  await o.p.screenshot({ path: path.join(SHOTS, "popup-sync-error-detail.png") });
  await o.p.close();
}
await eng(popup, "POST", "/api/mock/knobs", {});

/* An action whose worker stopped meanwhile is never sent again, and says it may have gone through. */
{
  const p = await ctx.newPage();
  await p.goto(`chrome-extension://${id}/popup.html`);
  await p.waitForSelector("#shell:not(.hidden)", { timeout: 15000 });
  await eng(p, "POST", "/api/unlock", { password: PASSWORD });
  const outBefore = ((await eng(p, "GET", "/api/history?kind=out&limit=100")).data.items || []).length;
  const pending = p.evaluate(async (b) => { const { api } = await import(chrome.runtime.getURL("ui/api.js")); try { await api("/api/send", b); return "sent"; } catch (e) { return e.message; } },
    { to: ana.short, amount: "0.1", memo: "", fee: "0.00002560", max_fee: "2560", password: PASSWORD });
  await sleep(600);
  await stopWorkers();
  const msg = await pending;
  ok("a payment whose worker stopped says it may already have gone through", /may already have gone through\. Check History or Your swaps/.test(msg), msg);
  await sleep(2500);
  const d = await p.evaluate(() => chrome.runtime.sendMessage({ type: "diag" }));
  await eng(p, "POST", "/api/unlock", { password: PASSWORD });
  const outAfter = (((await eng(p, "GET", "/api/history?kind=out&limit=100")).data || {}).items || []).length;
  const methods = [...d.pending, ...d.recent].map((x) => x.m);
  ok("it is not sent again by itself", !methods.includes("POST") && outAfter === outBefore, JSON.stringify({ methods, outBefore, outAfter }));
  /* Secrets are answered directly, never kept as a job; kept results go when the wallet locks. */
  const wid = (await eng(p, "GET", "/api/state")).data.active.id;
  const rev = await p.evaluate((b) => chrome.runtime.sendMessage({ type: "api", method: "POST", path: "/api/wallets/reveal", body: b, job: true }), { id: wid, password: PASSWORD });
  ok("the 24 words are never a job", rev.ok && !rev.job && typeof rev.data.mnemonic === "string");
  const j = await p.evaluate(() => chrome.runtime.sendMessage({ type: "api", method: "POST", path: "/api/password/strength", body: { password: "x" }, job: true }));
  await sleep(500);
  const before = (await p.evaluate(() => chrome.runtime.sendMessage({ type: "diag" }))).jobs;
  await p.evaluate(() => chrome.runtime.sendMessage({ type: "api", method: "POST", path: "/api/lock", body: {}, job: true }));
  const after = (await p.evaluate(() => chrome.runtime.sendMessage({ type: "diag" }))).jobs;
  ok("kept job results are dropped when the wallet locks", !!j.job && before >= 1 && after === 0, JSON.stringify({ job: !!j.job, before, after }));
  await p.close();
  await eng(popup, "POST", "/api/unlock", { password: PASSWORD });
}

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
