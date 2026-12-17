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
const { GKBook, GKPulse: { quote, book } } = ui;
const now = 1800000000;
const fx = { time: now, USD: 50000 };
const market = { status: "verified", market_status: "moderate", price: 140, reference_price: 140,
  priced: 11, freshness_secs: 120, best_ask: 110, best_bid: 180 };
const snapshot = { now, price_at: now, price_scaled: "140000000", market };
const view = quote(snapshot, fx, now);
const issued = 309250e8;
const bid = { id: "b1", side: "buy_gnr", online: true, deposited: true, gnr: 100e8, sats: 12000, expires: now + 600 };
const ask = { id: "a1", side: "sell_gnr", online: true, backed: true, gnr: 50e8, sats: 8500, expires: now + 600 };
const offers = [bid, ask, { ...bid, id: "b2", gnr: 200e8, sats: 26000 }, { ...ask, id: "a2", gnr: 200e8, sats: 30000 }];
const board = { now, issued, offers };

test("a fresh reference values issued supply independently of open orders", () => {
  assert.equal(view.price.scaled, 140000000n);
  assert.equal(GKBook.unitUSD(view.price.price, view.usd), "$0.07");
  assert.equal(book(board, null, view, now).cap.usd, "$21,647.50");
  assert.equal(book({ now, offers }, issued, view, now).cap.usd, "$21,647.50");
  assert.equal(book({ now, offers }, null, view, now).cap, null);
  for (const patch of [{ status: "forming" }, { market_status: "stale" }, { market_status: "unavailable" },
    { priced: 0 }, { reference_price: 141 }, { freshness_secs: 72 * 3600 + 1 }]) {
    const unpriced = quote({ ...snapshot, market: { ...market, ...patch } }, fx, now);
    assert.equal(unpriced.price, null);
    const { cap, bids } = book(board, issued, unpriced, now);
    assert.equal(cap, null);
    assert.equal(bids.marketUsd, "—");
    assert.equal(bids.usd, "$19.00");
  }
  assert.equal(quote({ ...snapshot, price_scaled: "140000001" }, fx, now).price, null);
});

test("best prices and totals use only funded, active and unexpired offers", () => {
  const excluded = [
    { ...bid, id: "funding", deposited: false, sats: 50000 },
    { ...ask, id: "backing", backed: false, sats: 100 },
    { ...bid, id: "away", online: false, sats: 50000 },
    { ...ask, id: "inactive", board_online: false, sats: 100 },
    { ...bid, id: "ended", expires_in: 0, sats: 50000 },
    { ...ask, id: "expired", expires: now, sats: 100 }
  ];
  const rows = Object.freeze([...excluded, ...offers]);
  const { bids, asks } = book({ ...board, offers: rows }, issued, view, now);
  assert.deepEqual({ ...bids }, { count: 2, price: 130, gnr: "300 GNR", btc: "0.00038 BTC",
    usd: "$19.00", marketBtc: "0.00042 BTC", marketUsd: "$21.00" });
  assert.deepEqual({ ...asks }, { count: 2, price: 150, gnr: "250 GNR", btc: "0.000385 BTC",
    usd: "$19.25", marketBtc: "0.00035 BTC", marketUsd: "$17.50" });
});

test("a missing, invalid or stale book cannot masquerade as an empty book", () => {
  const empty = book({ ...board, offers: [] }, issued, view, now);
  for (const side of [empty.bids, empty.asks]) {
    assert.equal(side.count, 0);
    assert.equal(side.price, null);
    assert.equal(side.btc, "0 BTC");
    assert.equal(side.gnr, "0 GNR");
    assert.equal(side.usd, "$0.00");
  }
  for (const data of [null, {}, { now, offers: {} }, { now, offers: null },
    ...[undefined, now - 121, now + 61, now - 0.5].map(at => ({ ...board, now: at }))]) {
    const { bids, asks, cap } = book(data, 10000e8, view, now);
    assert.equal(bids, null);
    assert.equal(asks, null);
    assert.equal(cap.usd, "$700.00");
  }
  for (const at of [now - 120, now + 60]) {
    assert.equal(book({ ...board, now: at }, issued, view, now).bids.count, 2);
  }
  for (const invalid of [bid, { ...bid, id: "bad", sats: 0 }, { ...bid, id: "bad", gnr: 1e16 }]) {
    const { bids, asks } = book({ ...board, offers: [bid, ask, invalid] }, issued, view, now);
    assert.equal(bids, null);
    assert.equal(asks.count, 1);
  }
});

test("quote timestamps and BTC/USD freshness are independent of order activity", () => {
  for (const at of [now - 180, now + 60]) {
    assert.ok(quote({ ...snapshot, now: at, price_at: at }, fx, now).price);
  }
  for (const at of [undefined, now - 181, now + 61, now - 0.5]) {
    const stale = quote({ ...snapshot, now: at }, fx, now);
    assert.equal(stale.market, null);
    assert.equal(stale.price, null);
    assert.equal(quote({ ...snapshot, price_at: at }, fx, now).price, null);
    assert.equal(book(board, issued, stale, now).asks.price, 150);
  }
  assert.equal(quote(snapshot, { ...fx, time: now - 1800 }, now).usd, fx.USD);
  for (const rate of [null, { USD: 50000 }, { ...fx, time: now - 1801 }, { ...fx, time: now + 61 },
    ...[0, -1, Infinity, NaN, "50000", 1e-9, 1e12].map(USD => ({ ...fx, USD }))]) {
    const missing = quote(snapshot, rate, now);
    assert.equal(missing.usd, 0);
    assert.ok(missing.price);
    const { bids, asks, cap } = book(board, issued, missing, now);
    assert.equal(bids.btc, "0.00038 BTC");
    assert.equal(asks.gnr, "250 GNR");
    assert.equal(bids.usd, "—");
    assert.equal(asks.marketUsd, "—");
    assert.equal(cap.usd, "—");
  }
});
