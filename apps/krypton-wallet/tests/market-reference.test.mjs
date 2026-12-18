// Exercise the desktop view with synthetic board snapshots, independent of the wallet and node.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { runInNewContext } from "node:vm";

const read = path => readFileSync(new URL(path, import.meta.url), "utf8");
const ui = read("../src/ui.html");
const window = { GKI18N: { lang: "en" } };
runInNewContext(read("../../../design/assets/order-book.js"), { window, GKValue: { btc: String } });

function part(start, end) {
  const a = ui.indexOf(start), b = ui.indexOf(end, a);
  assert.ok(a >= 0 && b > a);
  return ui.slice(a, b);
}

function desktop() {
  const cells = new Map();
  function $(id) {
    assert.ok(ui.includes('id="' + id + '"'), "missing wallet element " + id);
    if (!cells.has(id)) cells.set(id, {
      classList: { toggle() {} }, parentElement: { querySelector: () => ({}) }, style: {}
    });
    return cells.get(id);
  }
  const now = 1750000000;
  const market = { price: 160.567899, reference_price: 160.567899, priced: 6, status: "verified", market_status: "moderate", freshness_secs: 14 };
  const snapshot = { market, now, price_at: now - 22, price_scaled: "160567899", btc_usd: 62000, btc_usd_at: now - 120 };
  const BD = { offers_loaded: true, offers: [], market_live: true, market: snapshot };
  const ctx = { $, BD, S: {}, Date: { now: () => now * 1000 }, GKBook: window.GKBook, T: String, TR: String, GKI18N: { num: String } };
  runInNewContext([
    part("function marketPerGnr()", "\n"),
    part("const btcUsd=", "function depthChart("),
    part("const bdReference=", "\n"),
    part("function renderBoardSummary()", "async function loadBoard(")
  ].join("\n"), ctx);
  return { ...ctx, market, snapshot, value: id => $(id).textContent };
}

test("Exchange and Swap show the same reference without a Quick Swap listing", () => {
  const d = desktop();
  d.renderBoardSummary();
  for (const id of ["bdUsd", "swPrice"]) assert.equal(d.value(id), "$0.099552");
  for (const id of ["bdPrice", "swPriceBtc"]) assert.equal(d.value(id), "0.00000160567899 BTC");
  assert.equal(d.value("qsDMkt"), "$0.099552 · 0.00000160567899 BTC");
  assert.equal(d.value("swPriceState"), "moderate confidence");
});

test("an unavailable dollar rate never hides bitcoin or fabricates a dollar amount", () => {
  const d = desktop();
  for (const rate of [null, 0, -1, Infinity, "NaN", true, [62000]]) {
    d.snapshot.btc_usd = rate;
    d.renderBoardSummary();
    for (const id of ["bdUsd", "swPrice", "qsDMkt"]) assert.equal(d.value(id), "0.00000160567899 BTC");
    for (const id of ["bdPrice", "swPriceBtc"]) assert.equal(d.value(id), "");
  }
  d.S.market = { btc_usd: "62000.00", btc_usd_at: d.snapshot.now - 1800 };
  d.renderBoardSummary();
  assert.equal(d.value("swPrice"), "$0.099552");
});

test("a stale, inconsistent or offline quote clears all previous price displays", () => {
  for (const invalidate of [
    d => { d.BD.market_live = false; },
    d => { d.market.status = "forming"; },
    d => { d.market.freshness_secs = 72 * 3600 + 1; },
    d => { d.market.market_status = "stale"; },
    d => { d.market.reference_price = 160; },
    d => { delete d.market.reference_price; },
    d => { d.snapshot.price_at = d.snapshot.now + 61; },
    d => { d.snapshot.price_at = d.snapshot.now - 181; },
    d => { d.snapshot.now -= 181; },
    d => { d.snapshot.now += 61; },
    d => { delete d.snapshot.price_at; },
    d => { delete d.snapshot.now; },
    d => { d.snapshot.price_scaled = "160567898"; }
  ]) {
    const d = desktop();
    d.renderBoardSummary();
    invalidate(d);
    d.renderBoardSummary();
    for (const id of ["bdUsd", "swPrice"]) assert.equal(d.value(id), "—");
    for (const id of ["bdPrice", "swPriceBtc"]) assert.equal(d.value(id), "");
    assert.match(d.value("qsDMkt"), /stale price|price unavailable/);
  }
});

test("stale or untrusted FX disappears while a fresh BTC reference remains visible", () => {
  const d = desktop();
  const now = d.snapshot.now;
  d.S.market = d.snapshot;
  d.snapshot.price_at = now - 180;
  d.snapshot.btc_usd_at = now - 1800;
  assert.ok(d.marketPerGnr() > 0);
  for (const at of [now - 1801, now + 61, null, undefined, String(now)]) {
    d.snapshot.btc_usd_at = at;
    d.renderBoardSummary();
    assert.equal(d.marketPerGnr(), null);
    assert.equal(d.value("bdUsd"), "0.00000160567899 BTC");
    assert.equal(d.value("swPrice"), d.value("bdUsd"));
    assert.equal(d.value("swPriceBtc"), "");
  }
  d.snapshot.btc_usd_at = now;
  d.snapshot.price_at = now + 60;
  d.renderBoardSummary();
  assert.equal(d.value("bdUsd"), "$0.099552");
  d.Date.now = () => (now + 181) * 1000;
  d.renderBoardSummary();
  assert.equal(d.value("bdUsd"), "—");
  assert.equal(d.marketPerGnr(), null);
});
