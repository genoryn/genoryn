// Drive both map panels with synthetic snapshots. No node or wallet required.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { runInNewContext } from "node:vm";

const html = readFileSync(new URL("../src/ui.html", import.meta.url), "utf8");
function part(start, end) {
  const a = html.indexOf(start), b = html.indexOf(end, a);
  assert.ok(a >= 0 && b > a);
  return html.slice(a, b);
}

function panels() {
  const fields = new Map(), events = [];
  const now = 1750000000;
  const data = { at: now - 30, tip: { height: 253 }, peers: [], miners: [], peers_total: 0, miners_total: 14 };
  function $(id) {
    assert.ok(html.includes('id="' + id + '"'), id);
    if (!fields.has(id)) fields.set(id, { dataset: {}, textContent: "" });
    return fields.get(id);
  }
  const ctx = {
    $, Date: { now: () => now * 1000 }, GKI18N: { num: String },
    nmClock: String, T: String, nmLine: cls => events.push(cls),
    api: async () => data, nmRender: d => ctx.nmFacts(d)
  };
  runInNewContext([
    part("const NM={", "const nmMe="),
    part("function nmEvent(", "function nmSelect("),
    part("async function nmLoad(", "function nmTab(")
  ].join("\n"), ctx);
  return { ctx, $, data, now, events };
}

test("both panels use one snapshot and distinguish unknown readings from zero", async () => {
  const { ctx, $, now } = panels();
  await ctx.nmLoad();
  for (const prefix of ["wlMap", "nmMap"]) {
    assert.equal($(prefix + "Height").textContent, "253");
    assert.equal($(prefix + "Peers").textContent, "0");
    assert.equal($(prefix + "Miners").textContent, "14");
  }
  assert.equal($("wlMapN").dataset.state, "on");
  ctx.nmStatus((now + 121) * 1000);
  assert.equal($("nmUpd").dataset.state, "wait");
  ctx.nmFacts({});
  assert.equal($("wlMapHeight").textContent, "—");
  assert.equal($("nmMapPeers").textContent, "—");
});

test("concurrent opens share one load and a failed refresh cannot claim to be live", async () => {
  const { ctx, $, data } = panels();
  let reads = 0;
  ctx.api = async () => { reads++; return data; };
  await Promise.all([ctx.nmLoad(), ctx.nmLoad(true)]);
  await ctx.nmLoad();
  assert.equal(reads, 1);
  for (const missing of [async () => ({}), async () => { throw Error("offline"); }]) {
    ctx.api = missing;
    await ctx.nmLoad(true);
    ctx.nmStatus();
    for (const id of ["nmUpd", "wlMapN"]) assert.equal($(id).dataset.state, "wait");
  }
  ctx.api = async () => data;
  await ctx.nmLoad(true);
  assert.equal($("nmUpd").dataset.state, "on");
});

test("switching map views does not double-count the current block", () => {
  const { ctx, events } = panels();
  const block = { kind: "block", height: 253, miner: "example" };
  ctx.nmEvent(block);
  ctx.nmEvent(block);
  ctx.nmEvent({ ...block, height: 254 });
  assert.deepEqual(events, ["nm-block", "nm-block"]);
});
