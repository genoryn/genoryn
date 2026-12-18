import assert from "node:assert/strict";
import { test } from "node:test";
import { readFileSync } from "node:fs";
import { createHash } from "node:crypto";
import { shareableAtoms, shareBalance } from "../src/ui/balance-share.js";
import { createRequestGuard } from "../src/request-guard.js";
import "../../../design/assets/balance-view.js";

// Synthetic browser requests with ephemeral test keys. No real engine, node,
// wallet, clipboard, browser profile, or website is accessed.
function fixture(atoms = 120000003) {
  const now = Date.now();
  const state = {
    network:"mainnet", extension:true, active:{id:"test"}, unlocked:true,
    walletEpoch:"worker-2", readAt:now, infoAt:now, busy:"", error:"",
    tip:{network:"mainnet", height:19}, synced_height:19,
    balance:{ total:999999999, spendable:atoms }
  };
  const wallet = {
    id:"test", active:true, unlocked:true, balance_is_last_known:false, synced:19,
    balance:{ spendable:atoms }
  };
  const list = { walletEpoch:"worker-2", readAt:now, active:"test", wallets:[wallet] };
  const copies = [];
  const io = {
    current: () => true, state: () => state, registry: async () => list,
    approve: async () => true, copy: async value => copies.push(value)
  };
  return {state, wallet, list, io, copies, now};
}

async function request(host = "genoryn.trade") {
  globalThis.location = { origin: "https://" + host };
  try { return await globalThis.GNRView.begin(); }
  finally { delete globalThis.location; }
}

test("both sites receive only the explicitly reviewed spendable atoms, no BTC", async () => {
  for (const [host,atoms] of [["genoryn.trade",1],["genoryn.exchange",120000003]]) {
    const req = await request(host);
    const {io,copies} = fixture(atoms);
    io.approve = async (review, value) => {
      assert.deepEqual(review, { host, code:req.code, expires:req.expires });
      assert.match(review.code, /^[A-F0-9]{5}-[A-F0-9]{5}$/);
      assert.equal(value, atoms);
      return true;
    };
    assert.equal(await shareBalance(req.text, io), true);
    assert.equal(copies.length, 1);
    assert.match(copies[0], /^GNRB1:[A-Za-z0-9_-]{512}$/);
    const received = await req.read(copies[0]);
    assert.deepEqual(received, { source:"extension", at:received.at, gnr:atoms, btc:null });
    await assert.rejects(() => req.read(copies[0]));
  }
});

test("invalid input, cancellation, stale identity or amount never copy a reply", async () => {
  const req = await request();
  const denied = fixture();
  denied.io.approve = async () => false;
  assert.equal(await shareBalance(req.text, denied.io), false);
  assert.deepEqual(denied.copies, []);
  const invalid = fixture();
  let reads = 0;
  invalid.io.registry = async () => { reads++; return invalid.list; };
  for (const text of ["", "https://genoryn.trade", req.text + "!", req.text.replace(":t:", ":x:"),
                      req.text.replace(/:\d{10}:/, ":1000000000:")]) {
    await assert.rejects(() => shareBalance(text, invalid.io));
  }
  assert.equal(reads, 0);
  assert.deepEqual(invalid.copies, []);
  for (const after of [2,3]) {
    for (const change of [
      f => { f.state.balance.spendable = f.wallet.balance.spendable = 100; },
      f => { f.state.walletEpoch = f.list.walletEpoch = "new-worker-3"; },
      f => { f.state.unlocked = false; },
      f => { f.wallet.unlocked = false; },
      f => { f.list.active = "different"; }
    ]) {
      const f = fixture();
      let count = 0;
      f.io.registry = async () => { if (++count === after) change(f); return f.list; };
      await assert.rejects(() => shareBalance(req.text, f.io), /stale/);
      assert.deepEqual(f.copies, []);
    }
  }
  req.cancel();
});

test("losing the active page or expiring during confirmation prevents copying", async t => {
  const req = await request();
  const hidden = fixture();
  let focused = true;
  hidden.io.current = () => focused;
  hidden.io.approve = async () => { focused = false; return true; };
  await assert.rejects(() => shareBalance(req.text, hidden.io), /stale/);
  assert.deepEqual(hidden.copies, []);
  const timeout = fixture();
  timeout.io.approve = async () => {
    t.mock.method(Date, "now", () => req.expires * 1000);
    return true;
  };
  await assert.rejects(() => shareBalance(req.text, timeout.io), /stale/);
  assert.deepEqual(timeout.copies, []);
  req.cancel();
});

test("reject stale polls, wrong network, last-known balances and non-atomic values", () => {
  for (const value of [0, 2100000000000000, 2100000000000001, -1, NaN, "10", null, 1.2]) {
    const {state,list,now} = fixture(value);
    assert.equal(shareableAtoms(state, list, now), [0,2100000000000000].includes(value) ? value : null);
  }
  for (const change of [
    f => { f.state.network = "devnet"; },
    f => { f.state.tip.network = "devnet"; },
    f => { f.state.busy = "send"; },
    f => { f.state.error = "sync"; },
    f => { f.state.tip.height++; },
    f => { f.state.infoAt -= 45001; },
    f => { f.state.readAt -= 12001; },
    f => { f.list.readAt -= 5001; },
    f => { f.state.readAt++; },
    f => { f.wallet.balance_is_last_known = true; },
    f => { f.wallet.synced--; },
    f => { f.list.walletEpoch = "worker-3"; }
  ]) {
    const f = fixture();
    change(f);
    assert.equal(shareableAtoms(f.state, f.list, f.now), null);
  }
});

test("another extension tab switching away and back advances the review epoch", async () => {
  const guard = createRequestGuard();
  const engine = {handle: async () => "{}"};
  const before = guard.generation();
  await guard(engine, {method:"GET",path:"/api/wallets?_poll=1"});
  assert.equal(guard.generation(), before);
  for (const id of ["other", "original"]) {
    await guard(engine, {method:"POST",path:"/api/wallets/use",body:{id}});
  }
  assert.equal(guard.generation(), before + 2);
});

test("all ten extension catalogs include the review and consent text", () => {
  const read = p => readFileSync(new URL("../" + p, import.meta.url), "utf8");
  const section = read("src/ui/views/wallet.js").split("function canShareBalance()")[1].split("function canReview()")[0];
  const labels = [...section.matchAll(/\bTE?\("([^"]+)"\)/g)].map(m => m[1]).filter(s => !["Spendable","Expires"].includes(s));
  assert.ok(labels.length >= 9);
  for (const lang of ["en","de","fr","es","pt","ru","tr","zh-cn","ja","ko"]) {
    const dict = JSON.parse(read("locales/" + lang + "/ext.json"));
    for (const text of labels) {
      const key = createHash("sha256").update(text).digest("hex").slice(0,10);
      assert.ok(dict[key]?.trim(), lang + " " + text);
      if (lang === "en") assert.equal(dict[key], text);
    }
  }
});
