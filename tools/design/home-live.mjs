/* Deterministic homepage figures. Run with node --test tools/design/home-live.mjs. */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { runInNewContext } from "node:vm";

const ui = { document: { querySelector: () => null },
  GKI18N: { lang: "en", num: (n, options) => n.toLocaleString("en-US", options) } };
ui.window = ui;
for (const file of ["design/assets/order-book.js", "website/assets/home.js"]) {
  runInNewContext(readFileSync(new URL("../../" + file, import.meta.url), "utf8"), ui, { filename: file });
}
const { GKBook, GKPulse: { quote, volume } } = ui;
const now = 1800000000;
const fx = { time: now, USD: 50000 };
const market = { status: "verified", market_status: "moderate", price: 140, reference_price: 140,
  priced: 11, freshness_secs: 120, verified_volume_24h: 123456, verified_sats: 990000, trades: 81 };
const snapshot = { now, price_at: now, price_scaled: "140000000", market };
const withMarket = patch => ({ ...snapshot, market: { ...market, ...patch } });
const summary = (verified, gnr) => ({ now, day: { swaps: 81, verified,
  verified_figures: { gnr, sats: 125000 } } });
const history = summary(68, 123456e6);
const figures = (s, h, rate = fx.USD) => ({ ...volume(s, h, rate, now) });
const missing = { count: "—", gnr: "—", dollars: "—" };

test("the homepage uses the same fresh reference and issued-supply cap as the book", () => {
  const { price, usd } = quote(snapshot, fx, now);
  assert.equal(price.scaled, 140000000n);
  assert.equal(GKBook.unitUSD(price.price, usd), "$0.07");
  assert.equal(GKBook.depth(null, 309250e8, price, usd, now).cap.usd, "$21,647.50");
  for (const patch of [{ status: "forming" }, { market_status: "stale" }, { market_status: "unavailable" },
    { priced: 0 }, { reference_price: 141 }, { freshness_secs: 72 * 3600 + 1 }]) {
    assert.equal(quote(withMarket(patch), fx, now).price, null);
  }
  assert.equal(quote({ ...snapshot, price_scaled: "140000001" }, fx, now).price, null);
});

test("snapshot, reference, history and BTC/USD expire independently", () => {
  for (const at of [now - 180, now + 60]) {
    assert.ok(quote({ ...snapshot, now: at, price_at: at }, fx, now).price);
  }
  for (const at of [undefined, now - 181, now + 61, now - 0.5]) {
    const stale = { ...snapshot, now: at };
    assert.equal(quote(stale, fx, now).market, null);
    assert.equal(quote(stale, fx, now).price, null);
    assert.equal(quote({ ...snapshot, price_at: at }, fx, now).price, null);
    assert.equal(figures(stale, history).dollars, "—");
    assert.deepEqual(figures(snapshot, { ...history, now: at }), { ...missing, dollars: "$61.73" });
  }
  assert.equal(quote(snapshot, { ...fx, time: now - 1800 }, now).usd, fx.USD);
  for (const rate of [null, { USD: 50000 }, { ...fx, time: now - 1801 }, { ...fx, time: now + 61 },
    ...[0, -1, Infinity, NaN, "50000", 1e-9, 1e12].map(USD => ({ ...fx, USD }))]) {
    const { price, usd } = quote(snapshot, rate, now);
    assert.equal(usd, 0);
    assert.ok(price);
    assert.equal(GKBook.depth([], 309250e8, price, usd, now).cap.usd, "—");
    assert.deepEqual(figures(snapshot, history, usd), { count: "68", gnr: "1,234.56", dollars: "—" });
  }
});

test("verified daily totals ignore duplicated recent reports and use capped paid BTC", () => {
  const recent = Array(50).fill({ hash: "same", verified: true, gnr: 1e8, sats: 99999 });
  const expected = { count: "68", gnr: "1,234.56", dollars: "$61.73" };
  for (const reports of [[], recent, recent.slice(0, 1)]) {
    const data = { ...withMarket({ status: "forming" }), recent: Object.freeze(reports) };
    const { price, usd } = quote(data, fx, now);
    assert.equal(price, null);
    assert.deepEqual(figures(data, history, usd), expected);
  }
  assert.deepEqual(figures(null, history), { ...expected, dollars: "—" });
  for (const invalid of [null, summary(82, 1), summary(-1, 0), summary(1, 0), summary(0, 1), summary(1, 1.5)]) {
    assert.deepEqual(figures(snapshot, invalid), { ...missing, dollars: "$61.73" });
  }
});

test("confirmed zero, missing data and inconsistent day boundaries stay distinct", () => {
  const empty = withMarket({ verified_volume_24h: 0 });
  assert.deepEqual(figures(empty, summary(0, 0), 0), { count: "0", gnr: "0", dollars: "$0.00" });
  assert.deepEqual(figures(null, null), missing);
  assert.equal(figures(empty, history).dollars, "—");
  assert.equal(figures(snapshot, summary(0, 0)).dollars, "—");
  for (const sats of [undefined, null, -1, 1.2, "123", Number.MAX_SAFE_INTEGER + 1]) {
    assert.deepEqual(figures(withMarket({ verified_volume_24h: sats }), null), missing);
  }
});

test("round only once at the cent and retain small nonzero GNR and USD amounts", () => {
  const small = sats => figures(withMarket({ verified_volume_24h: sats }), summary(1, 1));
  assert.deepEqual(small(1), { count: "1", gnr: "0.00000001", dollars: "< $0.01" });
  assert.equal(small(9).dollars, "< $0.01");
  assert.equal(small(10).dollars, "$0.01");
  assert.equal(small(2009).dollars, "$1.00");
  assert.equal(small(2010).dollars, "$1.01");
});
