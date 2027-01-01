// Exercise the actual form handlers using synthetic fields. No wallet, network or credentials.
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

const txid = "e".repeat(64);
const contact = Object.freeze({ address: "gnr1" + "a".repeat(40), name: "Sample" });
function form({ confirm = true, submit = () => ({ txid }), check, maximum, resolve, plan, review, refresh } = {}) {
  const calls = [], receipts = [], notices = [], events = [];
  const fields = new Map();
  function $(id) {
    if (!fields.has(id)) {
      const classes = new Set();
      fields.set(id, Object.assign(new EventTarget(), {
        value: "", innerHTML: "", setAttribute(k, v) { this[k] = v; },
        classList: { add: k => classes.add(k), remove: k => classes.delete(k),
          toggle: (k, on) => on ? classes.add(k) : classes.delete(k), contains: k => classes.has(k) }
      }));
    }
    return fields.get(id);
  }
  function edit(id, value) {
    $(id).value = value;
    $(id).dispatchEvent(new Event("input"));
  }
  const ctx = {
    $, Event, S: { unlocked: true, active: { id: "original" } }, FEE: { speed: "normal", opts: { normal: 2560 } }, SP: {}, window: {},
    CT: { list: [contact], sel: 0 }, ctStale: () => false,
    T: String, TE: String, esc: String, midAddr: String, gnrShort: String,
    setTimeout() {}, clearTimeout() {}, spPoll() {}, sendProgress() {}, refresh() { refresh?.(); },
    toast: text => notices.push(text), ask() { events.push("review"); review?.(); return confirm; },
    takePass() { events.push("drain"); return ""; },
    sentDialog: receipt => receipts.push(receipt), acLine: String,
    async api(url, body) {
      if (url.startsWith("/api/resolve?")) { resolve?.(); return { short: contact.address }; }
      if (url.startsWith("/api/send-plan?max=")) return maximum();
      if (url.startsWith("/api/send-plan?")) { plan?.(); return {}; }
      if (url === "/api/address/check") return check();
      assert.equal(url, "/api/send");
      calls.push(body);
      return submit();
    }
  };
  runInNewContext([
    part("let SEND_MAX=", "setInterval("),
    part("let GNR_SENDING=", "/* The line under the balance"),
    part("function finishPayment(", "function copyProof("),
    part("let TO_T=", "let pubFor="),
    part("function ctFill(", "function ctSend("),
    part("function ctSugHide(", "$('to').addEventListener('focus'")
  ].join("\n"), ctx);
  ctx.ctFill(contact);
  edit("amount", "1.25");
  edit("memo", "Example");
  return Object.assign(ctx, { edit, calls, receipts, notices, events, draft: () => ["to", "amount", "memo"].map(id => $(id).value) });
}

test("an accepted or queued payment clears the form and recipient UI, retaining the receipt", async () => {
  for (const unconfirmed of [false, true]) {
    const f = form({ submit: () => ({ txid, unconfirmed }) });
    f.$("toCheck").innerHTML = "valid";
    f.$("toSug").innerHTML = "old suggestions";
    assert.ok(f.$("toWho").innerHTML);
    await f.send();
    assert.deepEqual(f.draft(), ["", "", ""]);
    for (const id of ["toCheck", "toWho", "toSug"]) assert.equal(f.$(id).innerHTML, "");
    assert.equal(f.$("to")["aria-expanded"], "false");
    assert.equal(f.CT.list[0], contact);
    assert.equal(f.calls[0].to, contact.address);
    assert.equal(f.receipts[0].who.short, contact.address);
    assert.equal(f.receipts[0].memo, "Example");
    assert.equal(f.receipts[0].unconfirmed, unconfirmed);
    await f.send();
    assert.equal(f.calls.length, 1);
  }
});

test("cancellation, failure and missing acceptance evidence preserve the draft", async () => {
  for (const options of [{ confirm: false }, { submit() { throw Error("rejected"); } }, { submit: () => ({}) }]) {
    const f = form(options), before = f.draft();
    await f.send();
    assert.deepEqual(f.draft(), before);
    assert.ok(f.$("toWho").innerHTML);
    assert.equal(f.receipts.length, 0);
    assert.equal(f.calls.length, options.confirm === false ? 0 : 1);
  }
});

test("later edits, even an intentionally re-entered recipient, survive a slow payment", async () => {
  for (const next of ["gnr1" + "b".repeat(40), contact.address]) {
    const f = form({ submit() {
      f.edit("to", next);
      f.edit("memo", "Next");
      return { txid };
    } });
    await f.send();
    assert.deepEqual(f.draft(), [next, "", "Next"]);
    assert.equal(f.calls[0].to, contact.address);
  }
});

test("a previous wallet's response cannot clear another wallet's identical form", async () => {
  const f = form({ submit() { f.S.active = { id: "another" }; return { txid }; } });
  f.S.active = { id: "original" };
  const before = f.draft();
  await f.send();
  assert.deepEqual(f.draft(), before);
  assert.equal(f.calls.length, 1);
  assert.equal(f.receipts.length, 0);
});

test("a changed wallet, recipient, amount, memo or fee invalidates a pending review", async () => {
  for (const phase of ["resolve", "plan", "review"]) {
    for (const change of [
      f => { f.S.active.id = "another"; }, f => { f.S.unlocked = false; },
      f => f.edit("to", contact.address), f => f.edit("amount", "2"),
      f => { f.$("memo").value = "Changed"; },
      f => { f.FEE.speed = "fast"; }, f => { f.FEE.opts.normal++; }, f => { f.S.wallet_ready = false; }
    ]) {
      const f = form({ [phase]: () => change(f) });
      await f.send();
      assert.equal(f.calls.length, 0);
      assert.equal(f.receipts.length, 0);
      assert.deepEqual(f.events, phase === "review" ? ["review", "drain"] : []);
    }
  }
});

test("a lock or wallet switch during refresh hides the previous payment receipt", async () => {
  for (const change of [f => { f.S.active.id = "another"; }, f => { f.S.unlocked = false; }]) {
    const f = form({ refresh: () => change(f) });
    await f.send();
    assert.equal(f.calls.length, 1);
    assert.equal(f.receipts.length, 0);
    assert.deepEqual(f.draft(), ["", "", ""]);
  }
});

test("late validation and Max replies cannot refill a submitted draft", async () => {
  let finishCheck, finishMax;
  const f = form({
    check: () => new Promise(resolve => { finishCheck = resolve; }),
    maximum: () => new Promise(resolve => { finishMax = resolve; })
  });
  const check = f.toCheckNow(contact.address), max = f.sendMax();
  await f.send();
  finishCheck({ valid: true, kind: "full" });
  finishMax({ max: 500000000, max_text: "5.00" });
  await Promise.all([check, max]);
  assert.equal(f.$("toCheck").innerHTML, "");
  assert.deepEqual(f.draft(), ["", "", ""]);
});

test("a new Bitcoin withdrawal opens blank after an explicitly addressed payment", async () => {
  const address = "example-only", forms = [], requests = [];
  const ctx = {
    QS: { bal: { total: 10000, free: 10000 } },
    btcFmt: String, T: String, TE: String, esc: String, btcUsd: () => 0,
    $: id => ({ value: id === "btcTo" ? address : "max" }),
    ask({ body, pass }) {
      if (pass) return true;
      forms.push(body);
      return forms.length === 1;
    },
    takePass: () => "", toast() {}, btcLoad() {},
    api(url, body) {
      assert.equal(url, "/api/btc/send");
      requests.push(body);
      return body.preview ? { address, max: true, amount: 9000, fee: 1000, total: 10000, left: 0, network: "main" } : { txid };
    }
  };
  runInNewContext(part("let BTC_SENDING=", "qsLabels();"), ctx);
  await ctx.btcSend(address);
  await ctx.btcSend();
  assert.equal(requests.length, 2);
  assert.match(forms[0], /value="example-only"/);
  assert.match(forms[1], /id="btcTo"[^>]*value=""/);
});

test("review pins wallet and fee, normalizes small payments and submits once", async () => {
  const f = form();
  f.edit("amount", "0,00000001");
  const requests = [], api = f.api;
  f.api = async (url, body) => {
    requests.push([url, body && { ...body }]);
    return api(url, body);
  };
  await Promise.all([f.send(), f.send()]);
  const posts = requests.filter(([url]) => url === "/api/send");
  assert.equal(posts.length, 1);
  const body = posts[0][1];
  assert.equal(body.wallet_id, "original");
  assert.equal(body.fee, "0.00002560");
  assert.equal(body.amount, "0.00000001");
  assert.ok(requests[0][0].includes("send-plan?amount=0.00000001&fee=2560"));
  assert.deepEqual(f.draft(), ["", "", ""]);
});

test("invalid fee, excess precision or missing plan cannot proceed to send", async () => {
  for (const change of [
    f => { f.FEE.opts = null; },
    f => f.edit("amount", "0.000000001"),
    f => f.edit("amount", "1e-8"),
    f => { f.FEE.speed="custom"; f.$("feeCustom").value = "0.000000009"; },
    f => { const api=f.api; f.api=async (url,body) => {
      if(url.includes("send-plan")) throw Error("not available");
      return api(url,body);
    }; }
  ]) {
    const f = form();
    change(f);
    await f.send();
    assert.equal(f.calls.length,0);
    assert.equal(f.events.length,0);
  }
});
