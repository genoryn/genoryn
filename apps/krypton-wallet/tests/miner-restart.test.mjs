// Exercise only the UI with fake controls and no running miner or wallet.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { runInNewContext } from "node:vm";

const page = readFileSync(new URL("../src/ui.html", import.meta.url), "utf8");
const handlers = page.slice(page.indexOf("async function minerStop("), page.indexOf("async function devices()"));
const render = page.slice(page.indexOf("$('mnRestartLabel').textContent"), page.indexOf("$('wlMine').dataset.state="));
const locked = "{"+page.slice(page.indexOf("const miningNote=$('uMine')"), page.indexOf("return; }", page.indexOf("const miningNote=$('uMine')")))+"}";

function rig() {
  const calls = [];
  const fields = { backend: { value: "cuda" }, cpu: { value: "55" }, mTemp: { value: "80" },
    minerStartBtn: {}, mnRestart: {}, mnRestartLabel: {} };
  const ctx = {
    m: {}, S: { settings: {} }, MN: {}, window: {}, $: id => fields[id],
    T: String, toast() {}, refresh() {}, setTimeout() {},
    api: async (path, args) => calls.push([path, JSON.parse(JSON.stringify(args))])
  };
  runInNewContext(handlers, ctx);
  return { fields, calls, ctx, paint: () => runInNewContext(render, ctx) };
}

test("render and preference changes cannot start a miner", async () => {
  const { fields, calls, ctx, paint } = rig();
  paint();
  assert.equal(fields.mnRestart.checked, true);
  ctx.S.settings.miner_restart = false;
  paint();
  assert.equal(fields.mnRestart.checked, false);
  ctx.m.running = true;
  paint();
  assert.equal(fields.mnRestart.checked, false);
  ctx.S.miner_restart_active = true;
  paint();
  assert.equal(fields.mnRestart.checked, true);
  assert.equal(calls.length, 0);
  fields.mnRestart.checked = false;
  await ctx.minerRestart(fields.mnRestart);
  assert.deepEqual(calls, [["/api/miner/restart", { enabled: false }]]);
});

test("manual Start carries limits plus the visible choice and ignores double clicks", async () => {
  for (const restart of [true, false]) {
    const { fields, calls, ctx } = rig();
    fields.mnRestart.checked = restart;
    await Promise.all([ctx.minerStart(), ctx.minerStart()]);
    assert.deepEqual(calls, [["/api/miner/start", { backend: "cuda", max_cpu: 55, max_temp: 80, restart }]]);
    assert.equal(fields.minerStartBtn.disabled, false);
    assert.match(page, /id="uMineBox".*minerStop\(this\)/);
    await ctx.minerStop({ dataset: {}, textContent: "Stop" });
    assert.deepEqual(calls.at(-1), ["/api/miner/stop", {}]);
  }
});

test("locked wallets expose Stop during a running miner, pending resume or retry, but not after Stop", async () => {
  const { fields, ctx, calls } = rig();
  fields.uMine = {};
  fields.uMineBox = { classList: { toggle(name, hide) {
    assert.equal(name, "hidden");
    fields.uMineBox.hidden = hide;
  } } };
  for (const [state, expected] of [
    [{ miner_resume: true }, "Mining resumes when you unlock the wallet it pays."],
    [{ miner: { running: true }, miner_requested: true }, "Mining · running"],
    [{ miner: { running: true } }, "Mining · running"],
    [{ miner: { running: false }, miner_requested: true }, "Mining · Waiting"],
  ]) {
    ctx.S = state;
    runInNewContext(locked, ctx);
    assert.equal(fields.uMineBox.hidden, false);
    assert.equal(fields.uMine.textContent, expected);
    await ctx.minerStop({ dataset: {}, textContent: "Stop" });
    assert.deepEqual(calls.splice(0), [["/api/miner/stop", {}]]);
    ctx.S = { miner: { running: false }, miner_requested: false, miner_resume: false, settings: { miner_restart: true } };
    runInNewContext(locked, ctx);
    assert.equal(fields.uMineBox.hidden, true);
  }
});
