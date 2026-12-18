// Execute the actual Send action against an in-memory popup and a synthetic worker.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { runInNewContext } from "node:vm";
import * as format from "../src/ui/format.js";
import * as i18n from "../src/ui/i18n.js";

const source = readFileSync(new URL("../src/ui/views/wallet.js", import.meta.url), "utf8")
  .replace(/^import .+$/gm, "").replace(/^export const /gm, "const ");
const receipt = { txid: "ab".repeat(32), unconfirmed: null };
const contact = Object.freeze({ id: "1", name: "Example", address: "dgnrs1example", short: "dgnrs1example" });
const initial = ["Example", "1.25", "Demo"];

function fixture() {
  const form = {}, calls = [], dialogs = [], errors = [], actions = {};
  const $ = id => form[id];
  const draw = () => {
    for (const id of ["to", "amount", "memo", "toSug", "toCheck", "toWho", "sendBtn"]) {
      form[id] = { value: "", innerHTML: "", classList: { add() {}, remove() {} }, replaceChildren() { this.innerHTML = ""; } };
    }
    [form.to.value, form.amount.value, form.memo.value] = initial;
    form.toCheck.innerHTML = form.toWho.innerHTML = form.toSug.innerHTML = "Previous contact";
  };
  draw();
  const context = {
    ...format, ...i18n, $, actions: map => Object.assign(actions, map),
    document: { addEventListener() {}, querySelectorAll: () => [] },
    store: { S: { active: { id: "one" } } }, generation: 1,
    walletContext: () => ({ id: "one", generation: context.generation }),
    sameWallet: owner => owner.generation === context.generation,
    setTimeout() {}, clearTimeout() {}, valueOf() {}, takePass() {}, sound() {}, refresh() {},
    link: () => "", icon: () => "", show() {}, toast: s => errors.push(s),
    confirm: () => true, ask: dialog => { dialogs.push(dialog); return context.confirm(); },
    resolve: () => ({ short: contact.short }), submit: () => receipt,
    api: async (path, body, options) => {
      const route = path.split("?")[0];
      if (route === "/api/contacts") return { contacts: Object.freeze([contact]) };
      if (route === "/api/resolve") return context.resolve();
      if (route === "/api/fees") return { normal: 120 };
      if (route === "/api/send-plan") return path.includes("max=1") ? context.max() : {};
      if (route === "/api/send-progress") return {};
      if (route === "/api/address/check") return context.check();
      if (route === "/api/send") {
        calls.push({ to: body.to, amount: body.amount, memo: body.memo, wallet: options.walletId });
        return context.submit();
      }
      throw new Error("Unexpected route: " + path);
    },
  };
  runInNewContext(source + "\nthis.checkNow = () => toCheckNow('dgnrs1example', TO_SEQ);", context);
  return { actions, calls, context, dialogs, draw, errors, form, values: () => [form.to.value, form.amount.value, form.memo.value] };
}

test("a submitted or queued payment clears its contact, amount, memo and stale hints exactly once", async () => {
  for (const unconfirmed of [null, "waiting for a node"]) {
    const f = fixture();
    f.context.submit = () => ({ ...receipt, unconfirmed });
    await Promise.all([f.actions.send(), f.actions.send()]);
    assert.deepEqual(f.calls, [{ to: contact.address, amount: initial[1], memo: initial[2], wallet: "one" }]);
    assert.deepEqual(f.values(), ["", "", ""]);
    for (const id of ["toWho", "toCheck", "toSug"]) assert.equal(f.form[id].innerHTML, "");
    assert.equal(f.dialogs.at(-1).title, unconfirmed ? "Payment not confirmed yet" : "Payment sent");
    await f.actions.send();
    assert.equal(f.calls.length, 1);
  }
});

test("cancel, resolution failure, ambiguous worker loss or send rejection leaves the draft intact", async () => {
  for (const phase of ["confirm", "resolve", "submit", "lost"]) {
    const f = fixture();
    if (phase === "lost") f.context.submit = () => null;
    else f.context[phase] = () => { if (phase === "confirm") return false; throw new Error("Unavailable"); };
    await f.actions.send();
    assert.deepEqual(f.values(), initial);
    assert.equal(f.calls.length, phase === "submit" || phase === "lost" ? 1 : 0);
  }
});

test("a previous payment cannot erase a newer draft, re-rendered form or another wallet", async () => {
  for (const edit of [
    f => { f.form.to.value = "Other"; f.actions["to-input"](f.form.to); },
    f => { f.form.memo.value = "New"; },
    f => { f.form.amount.value = "2.5"; },
    f => { f.form.to.value = "Other"; f.actions["to-input"](f.form.to); f.form.to.value = initial[0]; },
    f => { f.context.generation++; },
    f => f.draw(),
  ]) {
    const f = fixture();
    let expected;
    f.context.submit = () => { edit(f); expected = f.values(); return receipt; };
    await f.actions.send();
    assert.equal(f.calls.length, 1);
    assert.deepEqual(f.values(), expected);
  }
});

test("editing the recipient during resolution invalidates the old confirmation", async () => {
  const f = fixture();
  f.context.resolve = () => { f.form.to.value = "Other"; return { short: contact.short }; };
  await f.actions.send();
  assert.equal(f.calls.length, 0);
  assert.equal(f.dialogs.length, 0);
  assert.equal(f.form.to.value, "Other");
});

test("late address checks and Max results cannot repopulate a cleared form", async () => {
  const f = fixture();
  const max = Promise.withResolvers(), check = Promise.withResolvers();
  f.context.max = () => max.promise;
  f.context.check = () => check.promise;
  let maxResult, lookup;
  f.context.submit = () => { maxResult = f.context.sendMax(); lookup = f.context.checkNow(); return receipt; };
  await f.actions.send();
  max.resolve({ max: 100000000, max_text: "1.0" });
  check.resolve({ valid: true, kind: "full" });
  await Promise.all([maxResult, lookup]);
  assert.deepEqual(f.values(), ["", "", ""]);
  assert.equal(f.form.toCheck.innerHTML, "");
});
