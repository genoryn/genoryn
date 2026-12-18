import assert from "node:assert/strict";
import { test } from "node:test";
import { host } from "../src/host.js";
import { mayReadReference, priceAmounts, readReference, referencePrice } from "../src/ui/reference.js";

const now = Math.floor(Date.now() / 1000);
const snapshot = {
  now, price_at: now - 30, price_scaled: "305642830",
  market: { status: "verified", market_status: "low_confidence", priced: 11, freshness_secs: 11872,
    price: 305.64283, reference_price: 305.64283 },
};
const fx = { time: now - 600, USD: 44616 };
const state = { network: "mainnet", unlocked: true, settings: { nodes: ["https://genoryn.io"] } };

test("validate fixed-point price, price age, confidence and independent FX expiry", () => {
  const price = referencePrice(snapshot, fx, now);
  assert.equal(price.btc, 305.64283 / 1e8);
  assert.equal(price.low, true);
  assert.deepEqual(priceAmounts(price, "en", "usd"), ["$0.136366", "0.0000030564283 BTC"]);
  assert.deepEqual(priceAmounts(price, "en", "btc"), ["0.0000030564283 BTC"]);
  assert.equal(referencePrice(snapshot, { ...fx, time: now - 1801 }, now).usd, null);
  assert.equal(referencePrice(snapshot, { ...fx, USD: Infinity }, now).usd, null);
  for (const patch of [{ price_scaled: "305642831" }, { price_at: now - 181 }, { now: now + 61 }]) {
    assert.equal(referencePrice({ ...snapshot, ...patch }, fx, now), null);
  }
  for (const patch of [{ status: "forming" }, { freshness_secs: 259201 }, { reference_price: 1 }, { priced: 0 }]) {
    assert.equal(referencePrice({ ...snapshot, market: { ...snapshot.market, ...patch } }, fx, now), null);
  }
});

test("only default mainnet, no private node leaks, no extra permissions or payment fields", async () => {
  const requests = [];
  const http = host.http;
  host.http = async (request) => {
    requests.push(request);
    return { status: 200, body: new TextEncoder().encode(JSON.stringify(request.url.endsWith("market") ? snapshot : fx)) };
  };
  try {
    for (const patch of [{ network: "devnet" }, { unlocked: false }, { settings: {} },
      { settings: { nodes: ["https://genoryn.io.invalid"] } },
      { settings: { nodes: ["https://genoryn.io", "https://private.invalid"] } },
      { settings: { ...state.settings, proxy: "localhost" } }]) {
      assert.equal(await readReference({ ...state, ...patch }, {}), null);
    }
    assert.equal(mayReadReference(state, { currency: "none" }), false);
    assert.equal(requests.length, 0);
    const quotes = await Promise.all([readReference(state, {}), readReference(state, {})]);
    assert.deepEqual(quotes[0], quotes[1]);
    assert.equal(quotes[0].low, true);
    assert.deepEqual(requests, ["swap/market", "btc-price"].map(path => ({
      url: "https://genoryn.io/v1/" + path, timeout: 5000, maxBytes: 65536,
    })));
  } finally { host.http = http; }
});
