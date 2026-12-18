// Exercise the locked startup path, including the lock-policy write that used to
// remove the miner controls before refresh could show the password form.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { runInNewContext } from "node:vm";

const html = readFileSync(new URL("../src/ui.html", import.meta.url), "utf8");
function part(start, end) {
  const a = html.indexOf(start), b = html.indexOf(end, a);
  assert.ok(a >= 0 && b > a, start);
  return html.slice(a, b);
}
const unlock = part('<section id="unlockBox"', "</section>");
const lock = part("function lockLabel(", "async function setLock(");
const startup = part("async function refresh(", "show('app'); loadWallets();") + "}";

function fixture(count = 6) {
  const names = Array.from({ length: count }, (_, i) => ({ id: "w" + i, name: "Wallet " + i, unlocked: false }));
  const state = {
    exists: true, unlocked: false, wallet_count: count, wallet_names: names, active: names.at(-1),
    network: "mainnet", settings: { mode: "full" }, node_running: false, tip: { hashrate: 12000000000 },
    miner: { running: false }, lock_hours: 24,
  };
  const fields = new Map();
  const $ = id => fields.get(id) ?? null;
  for (const [, tag, id] of html.matchAll(/(<[a-z][^<>]*?\sid="([^"]+)"[^<>]*>)/gi)) {
    const classes = new Set((tag.match(/class="([^"]*)"/)?.[1] ?? "").split(/\s+/));
    fields.set(id, { textContent: "", classList: {
      contains: name => classes.has(name),
      toggle: (name, on) => on ? classes.add(name) : classes.delete(name),
    } });
  }
  // DOM textContent replaces all child nodes, including the Stop button.
  const stop = unlock.match(/id="uMineBox"[^>]*>[\s\S]*?<button[^>]*onclick="minerStop\(this\)"[^>]*>[^<]*<\/button>\s*<\/div>/);
  assert.ok(stop && stop[0].includes('id="uMine"'));
  const box = $("uMineBox");
  box.stop = stop[0];
  Object.defineProperty(box, "textContent", { set() { fields.delete("uMine"); delete box.stop; } });
  const ctx = {
    $, S: {}, H: {}, SP: {}, ND: {}, adding: false, lockGrace: 0, window: {},
    document: {
      querySelectorAll: () => [],
      querySelector: selector => selector === "#unlockBox .hero-note" ? box : $(selector.slice(1)),
    },
    api: async path => { assert.equal(path, "/api/state"); return state; },
    T: (text, vars) => text.replace("{time}", vars?.time ?? ""), esc: String, rate: String,
    show: id => $(id).classList.toggle("hidden", false), hide: id => $(id).classList.toggle("hidden", true),
    viewRefresh() {}, renderMarketNotice() {}, nmWide() {}, splashDone() {}, mmRender() {},
    sendProgress() {}, modeRender() {}, renderWork() {},
  };
  runInNewContext(lock + "\n" + startup, ctx);
  return { state, $, fields, refresh: ctx.refresh, hidden: id => $(id).classList.contains("hidden") };
}

test("locked full-node startup keeps the password form and miner controls across policy changes", async () => {
  const { state, $, hidden, refresh } = fixture();
  const label = $("uMine"), stop = $("uMineBox").stop;
  for (const [hours, policy, running] of [[24, /24 hours/, false], [0, /automatic lock is off/i, true],
    [1, /1 hour/, false], [168, /1 week/, true]]) {
    state.lock_hours = hours;
    state.miner.running = running;
    await refresh();
    assert.equal(hidden("wChip"), false);
    assert.equal(hidden("unlockBox"), false);
    assert.ok($("unlockPass") && hidden("app") && hidden("onboard"));
    assert.equal(hidden("uPick"), false);
    assert.equal($("uSel").innerHTML.match(/<option /g).length, 6);
    assert.match($("uSel").innerHTML, /value="w5" selected/);
    assert.match($("unlockPolicy").textContent, policy);
    assert.equal($("uMine"), label);
    assert.equal($("uMineBox").stop, stop);
    assert.equal(hidden("uMineBox"), !running);
  }
});

test("missing optional miner controls never strand a locked user at a blank screen", async () => {
  for (const missing of [["uMine"], ["uMineBox"], ["uMine", "uMineBox"]]) {
    const { state, fields, hidden, refresh } = fixture(1);
    state.miner_resume = true;
    for (const id of missing) fields.delete(id);
    await refresh();
    assert.equal(hidden("unlockBox"), false);
    assert.ok(hidden("uPick") && hidden("app") && hidden("onboard"));
  }
});
