/* No real wallets or network: exercise cross-tab request ordering and stale replies. */
import assert from "node:assert/strict";
import { createRequestGuard } from "../src/request-guard.js";
import { allowedRoute, PAYMENTS_ONLY } from "../src/distribution.js";

// Shipping builds must never strand funds when upgrading from the old exchange UI.
assert.equal(PAYMENTS_ONLY, true);
for (const route of ["board/publish", "board/take", "quick/start", "quick/quote", "swap/request", "swap/accept", "vaults/create"]) {
  for (const suffix of ["", "?_poll=1"]) assert.equal(allowedRoute("/api/" + route + suffix), false, route);
}
for (const route of ["send", "publish", "board/cancel", "board/untake", "board/recover-btc", "refunds", "swap/cancel", "swaps", "btc/send", "vaults/refund", "vaults/sweep"]) {
  assert.equal(allowedRoute("/api/" + route), true, route);
}

const deferred = () => {
  let resolve;
  const promise = new Promise((done) => { resolve = done; });
  return { promise, resolve };
};
let active = "wallet-a";
let pendingRead = null;
const started = deferred(), finish = deferred(), calls = [];
const engine = {
  async handle(method, path, body) {
    const name = path.split("?")[0];
    if (name === "/api/wallets") return JSON.stringify({ active });
    if (name === "/api/state") return JSON.stringify({ active: { id: active } });
    calls.push([name, active]);
    if (name === "/api/history" && pendingRead) {
      const owner = active, wait = pendingRead;
      wait.started.resolve(); await wait.finish.promise;
      return JSON.stringify({ owner });
    }
    if (name === "/api/send") { started.resolve(); await finish.promise; return JSON.stringify({ sentFrom: active }); }
    if (name === "/api/wallets/use") active = JSON.parse(body).id;
    if (name === "/api/fail") throw Error("expected failure");
    return "{}";
  },
};
const guard = createRequestGuard();
const payment = guard(engine, { method: "POST", path: "/api/send", body: {}, walletId: "wallet-a" });
await started.promise;
const switchWallet = guard(engine, { method: "POST", path: "/api/wallets/use", body: { id: "wallet-b" }, walletId: "wallet-a" });
assert.equal(JSON.parse(await guard(engine, { method: "GET", path: "/api/state" })).active.id, "wallet-a", "polling remains responsive while a payment runs");
assert.equal(active, "wallet-a", "a second tab cannot switch during the approved payment");
finish.resolve();
assert.equal(JSON.parse(await payment).sentFrom, "wallet-a");
await switchWallet;
assert.equal(active, "wallet-b");
await assert.rejects(guard(engine, { method: "POST", path: "/api/send", body: {}, walletId: "wallet-a" }), /active wallet changed/);
assert.equal(calls.filter(([name]) => name === "/api/send").length, 1, "stale confirmation never reaches the engine");
await assert.rejects(guard(engine, { method: "POST", path: "/api/fail", body: {}, walletId: "wallet-b" }), /expected failure/);
await guard(engine, { method: "POST", path: "/api/wallets/use", body: { id: "wallet-a" }, walletId: "wallet-b" });
assert.equal(active, "wallet-a", "a rejected mutation does not poison the gate");

await guard(engine, { method: "POST", path: "/api/wallets/use", body: { id: "wallet-b" }, walletId: "wallet-a" });
await assert.rejects(guard(engine, { method: "GET", path: "/api/history", walletId: "wallet-a" }), /active wallet changed/);
assert.equal(calls.some(([name]) => name === "/api/history"), false, "an unseen global switch rejects a scoped read before it reads the wrong wallet");
await guard(engine, { method: "POST", path: "/api/wallets/use", body: { id: "wallet-a" }, walletId: "wallet-b" });
pendingRead = { started: deferred(), finish: deferred() };
const oldRead = guard(engine, { method: "GET", path: "/api/history", walletId: "wallet-a" }).then(() => false, error => /active wallet changed/.test(error.message));
await pendingRead.started.promise;
await guard(engine, { method: "POST", path: "/api/wallets/use", body: { id: "wallet-b" }, walletId: "wallet-a" });
await guard(engine, { method: "POST", path: "/api/wallets/use", body: { id: "wallet-a" }, walletId: "wallet-b" });
pendingRead.finish.resolve();
assert.equal(await oldRead, true, "a delayed read is rejected even after A -> B -> A");
pendingRead = null;

let holdState = null, holdContacts = null, holdReveal = null;
const sent = [];
const stateOf = (id) => ({ exists: true, unlocked: true, active: { id, name: id }, wallet_count: 2 });
globalThis.chrome = { runtime: { async sendMessage(message) {
  sent.push(message);
  const name = message.path.split("?")[0];
  if (name === "/api/state") {
    if (holdState) { const reply = holdState; holdState = null; return reply.promise; }
    return { ok: true, data: stateOf(active) };
  }
  if (message.method === "GET" && message.walletId && message.walletId !== active) return { ok: false, error: "The active wallet changed. Review this action again." };
  if (name === "/api/wallets/use") active = message.body.id;
  if (name === "/api/contacts" && holdContacts) return holdContacts.promise;
  if (["/api/wallets/reveal", "/api/proof", "/api/verify-proof"].includes(name) && holdReveal) return holdReveal.promise;
  return { ok: true, data: {} };
} } };
const { store, refresh, useWallet, walletContext, sameWallet } = await import("../src/ui/state.js");
const { api } = await import("../src/ui/api.js");
await refresh();
assert.equal(store.S.active.id, "wallet-a");
const before = walletContext(), staleState = deferred();
holdState = staleState;
const oldRefresh = refresh(true);
await useWallet("wallet-b");
staleState.resolve({ ok: true, data: stateOf("wallet-a") });
await oldRefresh;
assert.equal(store.S.active.id, "wallet-b", "pre-switch poll cannot overwrite the new wallet");
assert.equal(sameWallet(before), false);
assert.equal(sent.find((m) => m.path === "/api/wallets/use").walletId, "wallet-a", "page mutations carry the original wallet id");

holdContacts = deferred(); holdReveal = deferred();
const contacts = api("/api/contacts").then(() => false, (e) => /active wallet changed/.test(e.message));
const reveal = api("/api/wallets/reveal", { id: "wallet-b", password: "synthetic-test-only" }).then(() => false, (e) => /active wallet changed/.test(e.message));
const disclosures = [api("/api/proof", { txid: "ab".repeat(32) }), api("/api/verify-proof", { proof: "demo" })]
  .map((p) => p.then(() => false, (e) => /active wallet changed/.test(e.message)));
await useWallet("wallet-a");
holdContacts.resolve({ ok: true, data: { contacts: [{ name: "old wallet contact" }] } });
holdReveal.resolve({ ok: true, data: { mnemonic: "synthetic response, no recovery phrase" } });
assert.equal(await contacts, true, "old contacts cannot be applied to the new wallet");
assert.deepEqual(await Promise.all(disclosures), [true, true], "both payment proof endpoints reject stale replies");
assert.equal(await reveal, true, "a stale private reply cannot repaint the new wallet");
assert.equal(sent.find(message => message.path === "/api/contacts").walletId, "wallet-b", "scoped reads carry the displayed wallet id");
assert.equal(sent.filter(message => message.path.startsWith("/api/state")).some(message => message.walletId != null), false, "global state can discover a switch");
active = "wallet-b"; // Another tab changed the engine; this page still displays A.
await assert.rejects(api("/api/history", null, { poll: true }), error => error.walletChanged === true);
await refresh();
assert.equal(store.S.active.id, "wallet-b", "a refused scoped read resynchronizes the displayed wallet");
console.log("PASS: multiwallet gate, responsive reads, stale confirmation/state/contacts/private replies, unseen switch and A -> B -> A reads");
