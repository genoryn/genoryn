/* Diagnostic: one profile mines, publishes a Quick Swap sell offer, and the service worker's
   diagnostics (requests still running, background errors) are printed every 15 s.
   Same setup as real-swap.mjs. */
import { spawn } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { HERE, TMP, opt, GNR, sleep, report, launch, open, api, state, until, createWallet } from "./realkit.mjs";

const EXT = path.resolve(opt("--ext", path.join(HERE, "..", "dist-devnet", "extension")));
const NODE = opt("--node", "http://127.0.0.1:34701");
const MINER = path.join(os.tmpdir(), "gk-1069-extapp-target", "native", "release", "krypton-miner.exe");
const R = report(path.join(TMP, "shots-diag"));
const PASS = "correct horse battery staple alpha 7";
const withTimeout = (p, ms) => Promise.race([p, sleep(ms).then(() => ({ timeout: true }))]);
const diag = (page) => withTimeout(page.evaluate(() => chrome.runtime.sendMessage({ type: "diag" })), 5000);

const A = await launch(EXT, "D");
let miner = null;
try {
  const pa = await open(A, R);
  await api(pa, "POST", "/api/settings", { mode: "light", nodes: [NODE] });
  await pa.reload();
  await createWallet(R, pa, PASS, "D");
  const sw = await api(pa, "POST", "/api/swap/settings", { backend: "rpc:http://gkx:gkxpass@127.0.0.1:34721", network: "regtest", password: PASS });
  R.ok("bitcoin connection", sw.ok, sw.error);
  await api(pa, "POST", "/api/auto-lock", { minutes: 240, password: PASS });
  const addr = (await state(pa)).address;
  fs.writeFileSync(path.join(TMP, "minerD.addr"), addr);
  miner = spawn(MINER, ["--node", NODE, "--address-file", path.join(TMP, "minerD.addr"), "--backend", "cpu", "--threads", "2"], { stdio: "ignore" });
  await until(R, "20 GNR", () => state(pa), (s) => s.balance && s.balance.spendable >= 20 * GNR, 1200, 5000);
  const t = Date.now();
  const auto = !process.argv.includes("--plain");
  const pub = await withTimeout(api(pa, "POST", "/api/board/publish", Object.assign({ side: "sell_gnr", gnr: "6", btc: "0.006", address: "", hours: 24, password: PASS, balance: true }, auto ? { auto: true, min: "" } : {})), 120000);
  R.note(`publish answer (${auto ? "Quick Swap offer" : "plain offer"})`, pub.timeout ? "TIMEOUT" : pub.ok ? pub.data : pub.error);
  R.note("publish ms", Date.now() - t);
  let sleeps0 = 0, stuck = 0;
  for (let i = 0; i < 30; i++) {
    await sleep(15000);
    const d = await diag(pa);
    const st = await withTimeout(api(pa, "GET", "/api/state"), 10000);
    // Avoid stacking probes during a slow read. Diagnostics do not expose routes.
    const bd = (d.pending || []).some((x) => x.m === "GET") ? { timeout: true, skipped: true } : await withTimeout(api(pa, "GET", "/api/board"), 15000);
    const offers = (await (await fetch(NODE + "/v1/swap/offers")).json()).offers || [];
    const h = d.host || {};
    R.log(`#${i} pending=${(d.pending || []).length}${(d.pending || []).length ? " oldest " + (d.pending || [])[0].m + " " + Math.round((d.pending || [])[0].age_ms / 1000) + "s" : ""} tick_age=${d.tick_age_ms == null ? "-" : Math.round(d.tick_age_ms / 1000) + "s"} sleeps+${(h.sleeps || 0) - sleeps0} http_running=${JSON.stringify(h.running || [])} last_http=${JSON.stringify((h.last_http || []).slice(-4))} errs=${JSON.stringify((d.tick_errors || []).slice(-1))} state=${st.timeout ? "TIMEOUT" : st.ok ? "ok" : st.error} board=${bd.timeout ? (bd.skipped ? "STILL WAITING" : "TIMEOUT") : bd.ok ? JSON.stringify((bd.data.my_offers || []).map((o) => [o.gnr_text, o.preparing, (o.status || "").slice(0, 70)])) : bd.error} node_offers=${offers.length}`);
    if ((d.uncaught || []).length) R.log(`uncaught in the worker: ${JSON.stringify(d.uncaught)}`);
    sleeps0 = h.sleeps || 0;
    if (offers.length >= (auto ? 2 : 1)) break;
    if (d.tick_age_ms > 90000 && ++stuck > 2) break;
  }
} catch (e) {
  R.ok("run", false, e.stack || e.message);
} finally {
  if (miner) miner.kill();
  await A.ctx.close().catch(() => {});
  fs.rmSync(A.dir, { recursive: true, force: true });
}
process.exit(R.finish());
