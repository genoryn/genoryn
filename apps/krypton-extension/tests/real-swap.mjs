/* Atomic swaps, refunds, a vault and several wallets with the real engine, in two browser
   profiles, against a devnet node and a regtest bitcoind of this computer.

     node apps/krypton-extension/build.mjs --network devnet --target-dir <dir>
     kryptond --network devnet --no-seeds --listen 127.0.0.1:34700 --rpc 127.0.0.1:34701 --data-dir <dir>
     bitcoind -regtest -port=34720 -rpcport=34721 -rpcuser=gkx -rpcpassword=gkxpass -txindex=1 (wallet "fund" with coins)
     node apps/krypton-extension/tests/real-swap.mjs

   A mines GNR and publishes a Quick Swap sell offer; B adds regtest bitcoin to its balance
   and buys with Quick Swap; A's service worker is stopped mid-swap; the swap must complete
   on both chains. Then B's buy offer expires and its bitcoin comes back to the balance with
   a proof that checks; Look and send back looks at B's own deposit addresses; A's time vault
   pays out at its date; A adds, switches, renames and removes a wallet; A locks itself when
   left idle with the page open; screenshots of popup and tab. */
import { spawn } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { HERE, TMP, opt, GNR, sleep, report, launch, open, api, hello, state, nav, until, createWallet, unlockInPage, restartWorker, bitcoind } from "./realkit.mjs";

const EXT = path.resolve(opt("--ext", path.join(HERE, "..", "dist-devnet", "extension")));
const NODE = opt("--node", "http://127.0.0.1:34701");
const BTC_RPC = opt("--btc-rpc", "http://127.0.0.1:34721");
const BTC_USER = "gkx", BTC_PASS = "gkxpass";
const BACKEND = `rpc:http://${BTC_USER}:${BTC_PASS}@127.0.0.1:34721`;
const MINER = opt("--miner", path.join(os.tmpdir(), "gk-1069-extapp-target", "native", "release", "krypton-miner.exe"));
const R = report(path.resolve(opt("--shots", path.join(TMP, "shots-real"))));
const { ok, note, log, shot } = R;
const PASS_A = "correct horse battery staple alpha 7";
const PASS_B = "violet lantern fjord meadow bravo 9";
const btc = bitcoind(BTC_RPC, BTC_USER, BTC_PASS);
const nodeGet = async (p) => (await fetch(NODE + p)).json();

let miner = null, regtestTimer = null, fundAddr = null;
const A = await launch(EXT, "A");
const B = await launch(EXT, "B");

async function setup(p, pass, tag) {
  const page = await open(p, R);
  const s = await api(page, "POST", "/api/settings", { mode: "light", nodes: [NODE] });
  ok(`${tag}: node set`, s.ok, s.error);
  await page.reload();
  await createWallet(R, page, pass, tag);
  const sw = await api(page, "POST", "/api/swap/settings", { backend: BACKEND, network: "regtest", password: pass });
  ok(`${tag}: Bitcoin connection is this test's regtest bitcoind`, sw.ok && /34721/.test(sw.data.btc_backend) && sw.data.btc_network === "regtest", sw.ok ? `${sw.data.btc_backend.replace(/\/\/[^@]*@/, "//***@")} ${sw.data.btc_network}` : sw.error);
  const lk = await api(page, "POST", "/api/auto-lock", { minutes: 240, password: pass });
  ok(`${tag}: auto-lock set to 240 minutes (password asked for the longer time)`, lk.ok && lk.data.minutes === 240, lk.error);
  return page;
}
const swaps = async (page) => ((await api(page, "GET", "/api/swaps")).data || {}).swaps || [];
const btcInfo = async (page) => (await api(page, "GET", "/api/btc")).data || {};

try {
  ok("devnet node answers", (await nodeGet("/v1/info")).network === "devnet");
  ok("regtest bitcoind answers", (await btc("getblockchaininfo")).chain === "regtest");
  fundAddr = await btc("getnewaddress", [], "fund");
  regtestTimer = setInterval(() => { btc("generatetoaddress", [1, fundAddr]).catch(() => {}); }, 15000);

  let pa = await setup(A, PASS_A, "A");
  const pb = await setup(B, PASS_B, "B");
  const addrA = (await state(pa)).address;

  /* GNR for A; bitcoin for B's balance. */
  fs.writeFileSync(path.join(TMP, "minerA.addr"), addrA);
  miner = spawn(MINER, ["--node", NODE, "--address-file", path.join(TMP, "minerA.addr"), "--backend", "cpu", "--threads", "2"], { stdio: ["ignore", "ignore", fs.openSync(path.join(TMP, "miner-swap.log"), "w")] });
  const balB = await btcInfo(pb);
  ok("B has a Bitcoin balance address of its own", /^bcrt1/.test(balB.address || ""), balB.address);
  const fundTx = await btc("sendtoaddress", [balB.address, 0.05], "fund");
  await btc("generatetoaddress", [1, fundAddr]);
  note("regtest funding of B's balance", fundTx);
  let t = Date.now();
  const bb = await until(R, "B's 0.05 BTC confirmed in its balance", () => btcInfo(pb), (b) => Number(b.confirmed) >= 5000000, 600, 5000);
  note("B balance seen confirmed after s", Math.round((Date.now() - t) / 1000));
  await nav(pb, "bitcoin");
  await sleep(1500);
  await shot(pb, "swap-B-bitcoin-funded");
  t = Date.now();
  await until(R, "A has 20 GNR spendable", () => state(pa), (s) => s.balance && s.balance.spendable >= 20 * GNR, 1800, 5000);
  note("A: 20 GNR spendable after s", Math.round((Date.now() - t) / 1000));

  /* A publishes a Quick Swap sell offer in the page: 6 GNR for 0.006 BTC, into its balance. */
  await nav(pa, "publish");
  await sleep(1500);
  await pa.fill("#pubGnr", "6");
  /* Cheaper than every sell offer on the board (lots left by earlier runs' wallets, which no
     longer answer, too), so Quick Swap takes A's lot first; within 10 % of the market. */
  const listed = ((await api(pb, "GET", "/api/board")).data.offers || []).filter((o) => o.side === "sell_gnr").map((o) => o.price);
  const perGnr = Math.max(86000, Math.min(95000, ...listed.map((p) => p - 300)));
  await pa.fill("#pubBtc", (perGnr * 6 / 1e8).toFixed(8));
  note("A's price per GNR (sat), below every listed sell offer", perGnr);
  await pa.check("#pubAuto");
  await pa.selectOption("#pubDur", "24");
  await shot(pa, "swap-A-publish");
  await pa.click('[data-action="pub-go"]');
  await pa.waitForSelector("#mPass");
  await pa.fill("#mPass", PASS_A);
  t = Date.now();
  await pa.click("#mOk");
  await sleep(2500);
  const toastPub = await pa.textContent("#toast");
  ok("A's Quick Swap offer saved", /lot/.test(toastPub || ""), toastPub);
  const seen = await until(R, "a Quick Swap sell offer of A online on B's board", async () => ({ b: (await api(pb, "GET", "/api/board")).data || {}, a: (await api(pa, "GET", "/api/board")).data || {}, s: await state(pa) }),
    (x) => { const mine = new Set((x.a.my_offers || []).map((o) => o.id)); return (x.b.offers || []).some((o) => mine.has(o.id) && o.side === "sell_gnr" && o.auto && o.online !== false); }, 1200, 5000,
    (x) => `A: ${JSON.stringify((x.a.my_offers || []).map((o) => [o.gnr_text, o.preparing, o.status, o.stopped]))} err=${x.s.error || "-"} board_err=${x.a.error || x.a.last || "-"}; B sees ${(x.b.offers || []).length} offers`);
  const board = seen.b;
  note("A's first lot listed on the board after s", Math.round((Date.now() - t) / 1000));
  note("sell offers on the board", (board.offers || []).filter((o) => o.side === "sell_gnr").map((o) => `${o.gnr_text} GNR / ${o.btc_text} BTC${o.auto ? " quick" : ""}`));

  /* B buys 2 GNR with Quick Swap in the page. */
  await nav(pb, "quick");
  await sleep(1500);
  await pb.click('[data-action="qs-unit"][data-v="gnr"]');
  await sleep(500);
  await pb.fill("#qsAmt", "2");
  await pb.dispatchEvent("#qsAmt", "input");
  await pb.waitForFunction(() => { const b = document.getElementById("qsGo"); return b && !b.disabled; }, null, { timeout: 60000 });
  await shot(pb, "swap-B-quick-quote");
  note("B quote", (await pb.textContent("#qsQuote")).replace(/\s+/g, " ").slice(0, 200));
  await pb.click("#qsGo");
  await pb.waitForSelector("#mPass");
  await shot(pb, "swap-B-quick-confirm");
  await pb.fill("#mPass", PASS_B);
  const tSwap = Date.now();
  await pb.click("#mOk");
  const started = await pb.waitForFunction(() => /Quick Swap started/.test(document.getElementById("toast").textContent), null, { timeout: 120000 }).then(() => true, () => false);
  ok("B's Quick Swap started", started, await pb.textContent("#toast"));
  note("B Quick Swap: confirm to started (includes the board's proof of work) ms", Date.now() - tSwap);

  /* Follow both sides; stop A's service worker once its GNR is locked. */
  let restarted = false, lastA = "", lastB = "";
  const stagesSeen = [];
  const done = await until(R, "the swap done on both sides", async () => {
    const sa = await swaps(pa).catch(() => []), sb = await swaps(pb).catch(() => []);
    const a = sa[0], b = sb[0];
    const st = `${a ? a.stage : "-"} / ${b ? b.stage : "-"}`;
    if (a && a.stage !== lastA) { lastA = a.stage; stagesSeen.push(`A ${a.stage} @${Math.round((Date.now() - tSwap) / 1000)}s`); }
    if (b && b.stage !== lastB) { lastB = b.stage; stagesSeen.push(`B ${b.stage} @${Math.round((Date.now() - tSwap) / 1000)}s`); }
    if (!restarted && a && ["locked", "await_deposit", "deposited"].includes(a.stage)) {
      restarted = true;
      log(`stopping A's service worker at stage ${a.stage}`);
      await nav(pa, "swaps"); await sleep(1200); await shot(pa, "swap-A-before-restart");
      const before = await restartWorker(A, pa);
      pa = await open(A, R);
      const after = (await hello(pa)).started;
      ok("A's service worker stopped mid-swap and started again", after !== before, `stage ${a.stage}`);
      const s = await state(pa);
      ok("after the restart A is locked, the swap kept", s.exists && !s.unlocked);
      note("A unlock after the mid-swap restart ms", await unlockInPage(pa, PASS_A));
    }
    return { a, b, st };
  }, (x) => x.a && x.b && x.a.stage === "done" && x.b.stage === "done", 3600, 5000);
  note("swap stages (seconds after B pressed Buy)", stagesSeen);
  note("swap: from Buy to done on both sides s", Math.round((Date.now() - tSwap) / 1000));
  ok("the swap completed on both sides", done.a.stage === "done" && done.b.stage === "done");
  await nav(pb, "swaps"); await sleep(1500); await shot(pb, "swap-B-done");
  await nav(pa, "swaps"); await sleep(1500); await shot(pa, "swap-A-done");

  /* Both chains. */
  const sb = await state(pb), ba = await btcInfo(pa);
  ok("B received the GNR", sb.balance.total >= 1.99 * GNR, `${sb.balance.total / GNR} GNR`);
  ok("A received the bitcoin in its balance", Number(ba.total) >= 2 * perGnr - 5000, `${ba.total / 1e8} BTC`);
  const claim = done.a.btc_spend;
  if (claim) {
    const tx = await btc("getrawtransaction", [claim, true]);
    const prev = await btc("getrawtransaction", [tx.vin[0].txid, true]);
    const paidTo = prev.vout[tx.vin[0].vout].scriptPubKey.address;
    ok("bitcoin chain: A's claim spends the swap contract and is in a block", tx.confirmations >= 1 && paidTo === done.a.htlc_address, `${claim.slice(0, 16)}… ${tx.confirmations} conf, contract ${paidTo}`);
  } else ok("bitcoin chain: A's swap names its claim transaction", false, JSON.stringify(done.a).slice(0, 300));
  const gin = (sb.recent || []).find((h) => h.kind === "in" && h.height != null);
  if (gin) {
    const info = await nodeGet("/v1/info");
    ok("GNR chain: B's claim is in a block", gin.height <= info.height, `block ${gin.height}, +${gin.amount / GNR} GNR`);
  } else ok("GNR chain: B's claim is in a block", false, JSON.stringify(sb.recent).slice(0, 200));
  const mineB = (await api(pb, "GET", "/api/trades/mine")).data, mineA = (await api(pa, "GET", "/api/trades/mine")).data;
  ok("the trade is in both wallets' trade history", (mineB.trades || []).length >= 1 && (mineA.trades || []).length >= 1, `${(mineB.trades || [])[0] && mineB.trades[0].side} / ${(mineA.trades || [])[0] && mineA.trades[0].side}`);
  const csvNoPw = await api(pb, "POST", "/api/trades/export", {});
  ok("trade history export needs the password", !csvNoPw.ok, csvNoPw.error);
  const csv = await api(pb, "POST", "/api/trades/export", { password: PASS_B });
  ok("trade history export gives a CSV", csv.ok && /\n/.test(csv.data.csv), csv.ok ? csv.data.name : csv.error);

  /* B's buy offer that expires: published for 1 hour, paid from the balance. */
  await nav(pb, "publish");
  await sleep(1500);
  await pb.click('[data-action="pub-side"][data-v="buy_gnr"]');
  await sleep(800);
  await pb.fill("#pubGnr", "3");
  await pb.fill("#pubBtc", "0.004");
  await pb.selectOption("#pubDur", "1");
  await pb.click('[data-action="pub-go"]');
  await pb.waitForSelector("#mPass");
  await pb.fill("#mPass", PASS_B);
  await pb.click("#mOk");
  await sleep(3000);
  const tBuy = Date.now();
  note("B buy offer published", await pb.textContent("#toast"));
  await shot(pb, "swap-B-buy-offer");
  const buyListed = (async () => {
    for (let i = 0; i < 180; i++) {
      const b = (await api(pa, "GET", "/api/board").catch(() => ({}))).data || {};
      if ((b.offers || []).some((o) => o.side === "buy_gnr")) return { secs: Math.round((Date.now() - tBuy) / 1000) };
      await sleep(10000);
    }
    const mine = (await api(pb, "GET", "/api/board").catch(() => ({}))).data || {};
    return { secs: null, status: JSON.stringify((mine.my_offers || []).map((o) => [o.side, o.status, o.cancelled])) };
  })();

  /* Meanwhile on A: a time vault paid out at its date. */
  await nav(pa, "vaults");
  await sleep(1500);
  await pa.fill("#vtAmount", "1");
  await pa.fill("#vtLen", "12");
  await pa.selectOption("#vtUnit", "1");
  await pa.fill("#vtLabel", "Pays out in 12 blocks");
  await pa.click('[data-action="vt-create"]');
  await pa.waitForSelector("#mPass");
  await pa.fill("#mPass", PASS_A);
  t = Date.now();
  await pa.click("#mOk");
  const vt = await until(R, "the vault listed", async () => (await api(pa, "GET", "/api/vaults")).data, (v) => v && v.vaults.some((x) => x.label === "Pays out in 12 blocks"), 300, 3000);
  const v0 = vt.vaults.find((x) => x.label === "Pays out in 12 blocks");
  ok("time vault created and listed", !!v0, `refund at block ${v0.refund_height}`);
  await sleep(1500); await shot(pa, "vault-A-locked");
  const vEnd = await until(R, "the vault paid out at its date", async () => ((await api(pa, "GET", "/api/vaults")).data.vaults || []).find((x) => x.id === v0.id), (x) => x && !x.open && x.path === "refund", 1800, 5000);
  note("vault: from create to paid out s", Math.round((Date.now() - t) / 1000));
  ok("the vault paid out at its date", vEnd.path === "refund", `spent at block ${vEnd.spent_height}`);
  await nav(pa, "vaults"); await sleep(1500); await shot(pa, "vault-A-paid-out");

  /* A: a second wallet, switch, rename, remove with a kept copy. */
  await nav(pa, "wallets");
  await sleep(1200);
  await pa.click('[data-action="w-add"]');
  await pa.waitForSelector("#newPass");
  await pa.fill("#newName", "Second wallet");
  await pa.fill("#newPass", "second wallet strong pass 42");
  await pa.fill("#newPass2", "second wallet strong pass 42");
  await pa.click('[data-action="onb-create"]');
  await pa.waitForSelector("#mPass");
  await pa.fill("#mPass", PASS_A);
  await pa.click("#mOk");
  await pa.waitForSelector(".words div", { timeout: 60000 });
  const w2 = await pa.$$eval(".words div", (d) => d.map((x) => x.lastChild.textContent));
  await pa.click('[data-action="words-done"]');
  for (const inp of await pa.$$('input[id^="ck"]')) await inp.fill(w2[Number((await inp.getAttribute("id")).slice(2))]);
  await pa.click('[data-action="words-check"]');
  await pa.waitForSelector("#bal");
  let W = (await api(pa, "GET", "/api/wallets")).data;
  const second = W.wallets.find((w) => w.name === "Second wallet"), main = W.wallets.find((w) => w !== second);
  ok("second wallet added and active", W.wallets.length === 2 && second && second.active);
  await nav(pa, "wallets"); await sleep(1500); await shot(pa, "wallets-A-two");
  await pa.click(`[data-action="w-rename"][data-id="${second.id}"]`);
  await pa.waitForSelector("#mInput");
  await pa.fill("#mInput", "Savings");
  await pa.click("#mOk");
  await sleep(1200);
  await pa.click(`[data-action="w-use"][data-id="${main.id}"]`);
  await sleep(1500);
  W = (await api(pa, "GET", "/api/wallets")).data;
  ok("renamed and switched back to the main wallet", W.wallets.some((w) => w.name === "Savings") && W.wallets.find((w) => w.id === main.id).active);
  await nav(pa, "wallets"); await sleep(1200);
  await pa.click(`[data-action="w-remove"][data-id="${second.id}"]`);
  await pa.waitForSelector("#mPass");
  await pa.check("#rmWords");
  await pa.fill("#mPass", "second wallet strong pass 42");
  await pa.click("#mOk");
  await sleep(2000);
  W = (await api(pa, "GET", "/api/wallets")).data;
  const keys = await pa.evaluate(async () => Object.keys(await chrome.storage.local.get(null)));
  ok("removed with an encrypted copy kept in the browser", W.wallets.length === 1 && keys.some((k) => k.startsWith("e:devnet/removed/")), keys.filter((k) => /removed|wallet\//.test(k)).join(", "));
  await shot(pa, "wallets-A-after-remove");

  /* Screenshots of every surface. */
  for (const [p, page, who] of [[A, pa, "A"], [B, pb, "B"]]) {
    for (const v of ["home", "exchange", "quick", "swaps", "trades", "refunds", "bitcoin", "vaults", "history", "wallets"]) { await nav(page, v); await sleep(1000); await shot(page, `final-${who}-popup-${v}`); }
    for (const [w, h] of [[1280, 800], [1920, 1080]]) {
      const tab = await open(p, R, "app", { width: w, height: h });
      for (const v of ["home", "exchange", "swaps", "trades", "refunds", "vaults", "wallets"]) { await nav(tab, v); await sleep(1000); await tab.screenshot({ path: path.join(TMP, "shots-real", `final-${who}-tab-${w}-${v}.png`), fullPage: true }); }
      await tab.close();
    }
  }

  /* B's buy offer ends: its bitcoin goes back to the balance, with a proof that checks. */
  const bl = await buyListed;
  ok("B's funded buy offer is listed on A's board", bl.secs != null, bl.secs != null ? `after ${bl.secs} s` : bl.status);
  const rf = await until(R, "B's expired buy offer refunded to the balance", async () => (await api(pb, "GET", "/api/refunds?fresh=1")).data || {}, (d) => (d.rows || []).some((r) => /offer-(ended|cancelled|down)/.test(r.kind) && r.state === "balance" && r.proof), 6000, 30000);
  note("buy offer: from publish to refunded in the balance s", Math.round((Date.now() - tBuy) / 1000));
  const row = rf.rows.find((r) => /offer-(ended|cancelled|down)/.test(r.kind) && r.state === "balance");
  ok("refund row in Refunds", !!row, `${row.kind} ${row.sats / 1e8} BTC`);
  const chk = await api(pb, "POST", "/api/refunds/check", { text: row.proof });
  ok("the offer ended by its time (not cancelled or taken down)", row.kind === "offer-ended", row.kind);
  /* The chain cannot show that bitcoin came from an offer (that is the wallet's own account):
     for an offer refund the engine's full answer is "partial" with only kind_unchecked open. */
  const rep = chk.ok && chk.data.kind === "proof" ? chk.data.report : null;
  const openChecks = rep ? (rep.checks || []).filter((c) => c.level === "unknown" || c.level === "bad").map((c) => c.code) : [];
  ok("its proof checks against the Bitcoin chain", !!rep && (rep.verdict === "matches" || (rep.verdict === "partial" && openChecks.join() === "kind_unchecked")), rep ? `${rep.verdict}: ${(rep.checks || []).map((c) => c.code + ":" + c.level).join(" ")}` : chk.error);
  await nav(pb, "refunds"); await sleep(2000); await shot(pb, "refunds-B");
  await pb.fill("#rfIn", row.proof);
  await pb.click('[data-action="rf-check"]');
  await sleep(4000);
  await shot(pb, "refunds-B-proof-checked");
  const outText = await pb.textContent("#rfOut");
  ok("the page shows the proof's verdict and why", rep && rep.verdict === "matches" ? /matches the Bitcoin chain/.test(outText) : /checked only in part/.test(outText) && /cannot be told from the Bitcoin chain/.test(outText) && !/✗/.test(outText), outText.slice(0, 160));

  /* Look and send back, own deposit addresses only (the default). */
  const to = await btc("getnewaddress", [], "fund");
  await pb.fill("#rbAddr", to);
  ok("desktop addresses are not looked at by default", (await pb.isChecked("#rbOther")) === false);
  await pb.click('[data-action="rb-go"]');
  await pb.waitForSelector("#mPass");
  await pb.fill("#mPass", PASS_B);
  await pb.click("#mOk");
  await pb.waitForFunction(() => { const o = document.getElementById("rbOut"); return o && !/Looking at/.test(o.textContent) && o.textContent.trim().length > 0; }, null, { timeout: 180000 });
  note("look and send back said", (await pb.textContent("#rbOut")).replace(/\s+/g, " ").slice(0, 300));
  await shot(pb, "refunds-B-look-and-send-back");

  /* A left idle with its page open (the page keeps asking on a timer) locks itself. */
  const lk5 = await api(pa, "POST", "/api/auto-lock", { minutes: 5 });
  ok("a shorter auto-lock needs no password", lk5.ok && lk5.data.minutes === 5, lk5.error);
  await nav(pa, "home");
  const tIdle = Date.now();
  await pa.waitForSelector("#unlockPass", { timeout: 420000 }).catch(() => {});
  const idle = Math.round((Date.now() - tIdle) / 1000);
  ok("an open but unused page lets the wallet lock itself after 5 minutes", (await pa.locator("#unlockPass").count()) === 1 && idle >= 290, `${idle} s`);
  await shot(pa, "autolock-A-locked");
} catch (e) {
  ok("run finished", false, e.stack || e.message);
} finally {
  if (miner) { try { miner.kill(); } catch (e) {} }
  clearInterval(regtestTimer);
  await A.ctx.close().catch(() => {});
  await B.ctx.close().catch(() => {});
  for (const d of [A.dir, B.dir]) fs.rmSync(d, { recursive: true, force: true });
}
process.exit(R.finish());
