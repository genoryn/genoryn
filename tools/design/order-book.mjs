/* Offline UI checks. Run with node tools/design/order-book.mjs. */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { setImmediate } from "node:timers/promises";
import { runInNewContext } from "node:vm";

const read = file => readFileSync(new URL("../../" + file, import.meta.url), "utf8");
const window = { addEventListener() {} };
runInNewContext(read("design/assets/order-book.js"), { window, GKValue: { btc: String } });
const { GKBook: book } = window;
const market = { price: 100, status: "verified", market_status: "moderate", priced: 20,
  freshness_secs: 15, asks: 0, best_ask: null };
const snapshot = { market, price_scaled: "100000000" };
const ref = book.reference(snapshot);
function offer(price, listed = 1, side = "sell_gnr") {
  return { id: listed.toString(16).padStart(32, "0"), side, listed, price, online: true,
    backed: side === "sell_gnr", deposited: side === "buy_gnr", expires: 20000, expires_in: 20000,
    gnr: 100e8, sats: price * 100, gnr_text: "100", btc_text: String(price / 1e6) };
}
const orders = Array.from({ length: 33 }, (_, i) => offer(i < 3 ? 100 + i : 232 - i, i + 1));

test("low confidence can hold the reference while the recent median and last swap differ", () => {
  const m = { ...market, algorithm: "gnr-price-3.1", price: 165.471072, target: 165.471072,
    recent_price: 222, book: null, quiet: false, confidence_score: 26, market_status: "low_confidence" };
  const readSignals = patch => book.indicators({ market: { ...m, ...patch }, price_scaled: "165471072" });
  assert.equal(readSignals().recent, 222);
  assert.equal(readSignals().held, true);
  assert.equal(readSignals({confidence_score: 40}).held, false);
  assert.equal(readSignals({target: 200}).held, false);
  assert.equal(readSignals({book: {mid: 199}}).held, false);
  assert.equal(readSignals({book: {mid: 165.471072}}).bookDriven, true);
  assert.equal(readSignals({book: {mid: 199}}).bookDriven, false);
  assert.equal(readSignals({book: {mid: 165.471072},confidence_score:40}).bookDriven, false);
  assert.equal(readSignals({quiet: true}).held, false);
  assert.equal(readSignals({recent_price: Infinity}).recent, null);
  assert.equal(readSignals({algorithm: "gnr-price-2"}), null);
  assert.equal(readSignals({market_status: "stale"}), null);
  assert.equal(readSignals({price: 222}), null);
  assert.equal(m.price, 165.471072);
});

test("highest funded bids first, newer ties first, offline orders last and amounts compared exactly", () => {
  const b = (n, t) => offer(n, t, "buy_gnr");
  const rows = [b(122, 3), b(150, 1), b(150, 2), { ...b(900, 4), online:false }];
  assert.deepEqual(book.view(rows, false, book.priceDesc, true).map(o=>o.listed), [2,1,3,4]);
  assert.equal(book.priceDesc({sats:0},rows[1]),1);
  const a = {gnr: 8000000000000001, sats: 8000000000000000};
  const z = {gnr: 8000000000000002, sats: 8000000000000001};
  assert.equal(book.priceDesc(a,z), 1);
});

test("online BTC offered, actual BTC asked and reference value remain distinct", () => {
  const bid = offer(150,1,"buy_gnr"), ask = offer(220,2);
  const rows = [ask,bid,offer(249,3),{...bid, online:false}, {...bid, board_online:false, mine:true},
    {...ask,backed:false},{...bid,deposited:false},{...bid,expires_in:0},{...bid,expires:1}];
  const before = structuredClone(rows);
  const v = book.depth(rows, 10000e8, ref, 50000, 2);
  assert.equal(v.bids.count,1);
  assert.equal(v.bids.btc,"0.00015 BTC");
  assert.equal(v.bids.usd,"$7.50");
  assert.equal(v.asks.count,2);
  assert.equal(v.asks.price,220);
  assert.equal(v.asks.gnr,"200 GNR");
  assert.equal(v.asks.btc,"0.000469 BTC");
  assert.equal(v.asks.usd,"$23.45");
  assert.equal(v.asks.marketUsd,"$10.00");
  assert.equal(v.asks.marketBtc,"0.0002 BTC");
  assert.equal(v.cap.usd,"$500.00");
  assert.equal(v.cap.btc,"0.01 BTC");
  assert.deepEqual(rows,before);
});

test("sum all pages before rounding and never substitute missing rates or invalid data", () => {
  const v = book.depth(orders,0,null,0);
  assert.equal(v.asks.count,33);
  assert.equal(v.asks.gnr,"3,300 GNR");
  assert.equal(v.asks.marketUsd,"—");
  assert.equal(v.asks.usd,"—");
  assert.equal(v.cap,null);
  assert.equal(v.bids.btc,"0 BTC");
  assert.equal(book.depth(null,100e8,ref,40000).asks,null);
  assert.equal(book.depth([orders[0],orders[0]],1,ref,40000).asks,null);
  assert.equal(book.depth([{...orders[0],sats:1e19}],1,ref,40000).asks,null);
  const rare = book.depth([{...orders[0],gnr:1,sats:1}],1,ref,40000);
  assert.equal(rare.asks.usd,"< $0.01");
  assert.equal(rare.asks.marketBtc,"< 0.00000001 BTC");
  assert.equal(rare.asks.gnr,"0.00000001 GNR");
  assert.equal(book.depth(orders,100e8,ref,0).cap.btc,"0.0001 BTC");
});

test("take newest 30 by listing time before sorting by price, leave full input intact", () => {
  const before = structuredClone(orders);
  const latest = book.view(orders, true);
  assert.equal(latest.length, 30);
  assert.deepEqual(latest.map(o => o.price), Array.from({ length: 30 }, (_, i) => 200 + i));
  assert.equal(book.view(orders, false)[0].price, 100);
  assert.equal(book.view(orders, false).length, 33);
  assert.deepEqual(orders, before);
  const legacy = orders.map(o => ({ ...o, listed: null }));
  assert.equal(book.dated(legacy), false);
  assert.equal(book.view(legacy, true).length, legacy.length);
  assert.equal(book.view(orders, true, (a, b) => a.listed - b.listed)[0].listed, 4);
});

test("premium threshold includes exactly twice the price without floating point rounding", () => {
  assert.equal(book.premium(offer(199.99), ref), false);
  assert.equal(book.premium(offer(200), ref), true);
  assert.equal(book.premium(offer(201), ref), true);
  const precise = book.reference({ market: { ...market, price: 123.456789 }, price_scaled: "123456789" });
  const exact = { gnr: 50000000000000, sats: 123456789 };
  assert.equal(book.premium(exact, precise), true);
  assert.equal(book.premium({ ...exact, gnr: exact.gnr + 1 }, precise), false);
  assert.equal(book.premium({ ...exact, gnr: Number.MAX_SAFE_INTEGER + 1 }, precise), false);
  const small = { gnr: 8000000000000001, sats: 8000000000000000 };
  const large = { gnr: 8000000000000002, sats: 8000000000000001 };
  assert.equal(small.sats / small.gnr, large.sats / large.gnr);
  assert.equal(book.priceAsc(small, large), -1);
});

test("offline sellers stay behind every online seller, even at page boundaries", () => {
  const list = [offer(900, 1), ...orders.map(o => ({ ...o, listed: o.listed + 1, online: false }))];
  for (const latest of [false, true]) {
    assert.equal(book.view(list, latest).length, 1);
    const sorted = book.view(list, latest, undefined, true);
    assert.equal(sorted[0].price, 900);
    assert.ok(sorted.slice(1).every(o => o.online === false));
    assert.equal(sorted.length, latest ? 30 : 34);
    assert.equal(sorted[1].price, latest ? 200 : 100);
  }
  const alternate = book.view(list, true, (a, b) => b.listed - a.listed, true);
  assert.equal(alternate[0].online, true);
  assert.equal(alternate[1].listed, 34);
});

test("latest completion comes from the claim and never an unclaimed quote or median", () => {
  const a = { ...offer(170), at: 2, claim: { time: 10 } };
  const b = { ...offer(212), at: 3, claim: { time: 10 } };
  const items = [a, offer(220), b, { ...b, at: 4, claim: { time: 9 } }];
  assert.equal(book.lastSwap(items), b);
  assert.equal(book.lastSwap([offer(220), null, { ...b, price: 0 }]), null);
  assert.equal(book.lastSwap(null), null);
  assert.equal(book.unitUSD(212, 44195), "$0.093693");
  assert.equal(book.unitUSD(140, 50000), "$0.07");
  assert.equal(book.unitUSD(212, 0), "");
  assert.equal(book.unitBTC(165.471072), "0.00000165471072 BTC");
  assert.equal(book.unitBTC(0.000001), "0.00000000000001 BTC");
});

test("best quote uses the matching online offer and never an offline or stale price", () => {
  const asks = [offer(201), offer(200), { ...offer(105), online: false }];
  assert.equal(book.topPremium(asks, "sell_gnr", 200, ref), true);
  assert.equal(book.topPremium(asks, "sell_gnr", 201, ref), false);
  assert.equal(book.topPremium(asks, "sell_gnr", 200, null), false);
  assert.equal(book.topPremium([offer(220, 1, "buy_gnr"), offer(150, 2, "buy_gnr")], "buy_gnr", 220, ref), true);
  assert.equal(book.topPremium([offer(199.99)], "sell_gnr", 199.99, ref), false);
});

test("missing, stale, inconsistent and forming prices cannot trigger warnings", () => {
  for (const overrides of [{ status: "forming" }, { market_status: "stale" }, { market_status: "insufficient" },
    { freshness_secs: 259201 }, { price: 1 }, { price: 0 }, { priced: 0 }, { price: NaN }]) {
    assert.equal(book.reference({ ...snapshot, market: { ...market, ...overrides } }), null);
  }
  for (const price_scaled of [null, "0", "-1", "1e8", "9".repeat(200), undefined]) {
    assert.equal(book.reference({ market, price_scaled }), null);
  }
  assert.equal(book.premium(offer(300), null), false);
});

test("only a fresh, complete, genuinely empty sell book signals scarcity", () => {
  const state = (offers, pending, loaded = true, price = ref) =>
    book.availability(loaded, offers, pending, "sell_gnr", market, price);
  assert.equal(state([], []), "scarce");
  assert.equal(state([offer(100, 1, "buy_gnr")], []), "scarce");
  assert.equal(state([], [], false), "unavailable");
  assert.equal(state([], [], true, null), "empty");
  assert.equal(state([{ ...offer(110), online: false }], []), "offline");
  assert.equal(state([], [offer(110)]), "pending");
  assert.equal(state(orders, []), "open");
  assert.equal(book.availability(true, [], [], "buy_gnr", market, ref), "empty");
  assert.equal(book.availability(true, [], [], "sell_gnr", { ...market, asks: 1 }, ref), "empty");
});

// Drive the real renderers with synthetic responses and minimal DOM stubs. Never
// contact a node, load a wallet, or invoke a trading action.
function context() {
  const buttons = [{}, {}].map(() => ({ setAttribute() {} }));
  const nodes = new Map();
  const $ = id => {
    if (!nodes.has(id)) nodes.set(id, { options: [{}], classList: { toggle() {} },
      setAttribute() {}, addEventListener() {}, querySelector: () => ({}), querySelectorAll: () => buttons });
    return nodes.get(id);
  };
  const both = orders.concat(orders.map(o => offer(o.price, o.listed + 100, "buy_gnr")));
  const BD = { offers: both, in_progress: [], offers_loaded: true, market_live: true, market: snapshot };
  return { $, BD, window, GKBook: book, T: String, TE: String, Tn: String, GKI18N: { num: String, path: String },
    GKValue: { btc: String, usd: String }, esc: String, fmtPx: String, pxMain: String, pxSub: () => "",
    jsq: JSON.stringify, bdAgo: String, bdCodeBtn: () => "", gnrShort: String, btcUsd: () => 0, SW: { active: true },
    bdMkt: () => market, BDV: { tab: "book", sort: "price", page: 0, per: 30, latest: true } };
}
const count = (html, value) => html.split(value).length - 1;
test("desktop renders both sides, retains trade controls and distinguishes filters and cached data", () => {
  const c = context(), html = read("apps/krypton-wallet/src/ui.html");
  c.ResizeObserver = class { observe() {} };
  c.document = { fonts: { ready: Promise.resolve() } };
  const cells = ["Price per GNR", "GNR", "Total", ""].map(textContent => ({textContent}));
  for (const id of ["bdAskRows", "bdBidRows"]) {
    c.$(id).closest = () => ({tHead: {rows: [{cells}]}});
  }
  runInNewContext(html.slice(html.indexOf("function bdList()"), html.indexOf("function renderMine()")), c);
  c.renderBook();
  for (const id of ["bdAskRows", "bdBidRows"]) {
    const rows = c.$(id).innerHTML;
    for (const mark of ["bd-expensive", "bd-premium", "boardTake("]) assert.equal(count(rows, mark), 30);
    assert.match(rows, id === "bdAskRows" ? /200<\/b>.*229<\/b>/s : /229<\/b>.*200<\/b>/s);
    assert.equal(count(rows, 'class="mono r bd-cb"'), 30);
  }
  c.BDV.latest = false;
  c.renderBook();
  assert.match(c.$("bdAskRows").innerHTML, /100<\/b>/);
  c.BDV.min = "101";
  c.renderBook();
  assert.match(c.$("bdAskRows").innerHTML, /No offers match/);
  c.BDV.min = "";
  c.BD.offers = [{ ...offer(50, 2), online: false }, offer(100)];
  c.renderBook();
  assert.doesNotMatch(c.$("bdAskRows").innerHTML, /bd-off/);
  c.BDV.showOffline = true;
  c.renderBook();
  const bookRows = c.$("bdAskRows").innerHTML;
  assert.ok(bookRows.indexOf("100</b>") < bookRows.indexOf("50</b>"));
  assert.match(bookRows, /bd-off/);
  assert.match(bookRows, /offline/);
  assert.equal(count(bookRows, "boardTake("), 1);
  c.BD.offers = [];
  c.renderBook();
  assert.match(c.$("bdAskRows").innerHTML, /bd-scarcity/);
  c.BD.market_live = false;
  c.renderBook();
  assert.doesNotMatch(c.$("bdAskRows").innerHTML, /bd-scarcity/);
});

async function website(c, offers, snapshot) {
  const clicks = [];
  Object.assign(c, { location: { hash: "" }, setInterval() {},
    document: { getElementById: id => ["qxSell", "mkDepthChart", "mktBtc"].includes(id) ? null : c.$(id),
      addEventListener: (type, handler) => { if (type === "click") clicks.push(handler); } },
    gk: { esc: String, api: async path => path.endsWith("/offers") ? offers() :
      path.endsWith("/market") ? snapshot : {} } });
  runInNewContext(read("website/market.js"), c);
  await setImmediate();
  return clicks;
}

test("website defaults to the best 30 on each side and keeps full totals in the latest filter", async () => {
  const c = context();
  const clicks = await website(c, () => ({ ...c.BD, now: 1 }), snapshot);
  assert.match(c.$("mkSell").innerHTML,/100<\/b>.*226<\/b>/);
  assert.match(c.$("mkBuy").innerHTML,/229<\/b>.*200<\/b>/);
  assert.equal(count(c.$("mkSell").innerHTML,"mk-premium"),27);
  for (const id of ["mkSell", "mkBuy"]) assert.match(c.$(id + "P").innerHTML,/1 \/ 2/);
  clicks.forEach(click => click({ target: { closest: selector => selector.includes("#mkScope") ? { dataset: { scope: "latest" } } : null } }));
  for (const id of ["mkSell", "mkBuy"]) {
    const rows = c.$(id).innerHTML;
    assert.equal(count(rows, "mk-premium"), 30);
    assert.match(rows, id === "mkSell" ? /200<\/b>.*229<\/b>/ : /229<\/b>.*200<\/b>/);
    assert.match(c.$(id + "All").textContent, /3300 GNR/);
  }
});

test("website displays scarcity near the quote and in the book only while both responses are valid", async () => {
  const c = context();
  const empty = () => ({ offers: [], in_progress: [], now: 1 });
  await website(c, empty, snapshot);
  assert.equal(c.$("mkAsk").textContent, "No GNR for sale");
  assert.match(c.$("mkSell").innerHTML, /mk-scarcity.*Market price.*100/);
  await website(c, empty, { ...snapshot, market: { ...market, market_status: "stale" } });
  assert.doesNotMatch(c.$("mkSell").innerHTML, /mk-scarcity/);
  await website(c, () => { throw Error("offline"); }, snapshot);
  assert.match(c.$("mkSell").innerHTML, /Order book unavailable/);
  assert.equal(c.$("mkAsk").textContent, "—");
});
