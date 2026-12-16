/* Offline exchange, homepage and trade history rendering tests. */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { setImmediate } from "node:timers/promises";
import { createContext, runInContext } from "node:vm";

const read = file => readFileSync(new URL("../../" + file, import.meta.url), "utf8");
const offer = { id: "a".repeat(32), side: "sell_gnr", listed: 1, expires: 10000, backed: true,
  online: true, gnr: 20000000000, sats: 33100, price: 165.5 };
const completed = { ...offer, claim: { time: 1700000000, height: 3, txid: "b".repeat(64) }, at: 1700000001 };
const reported = { ...offer, price: 999, at: 1700000005, claim: null };
const market = { price: 200, best_ask: 165.5, last_price: 999 };

function page(rate) {
  const nodes = new Map(), clicks = [];
  const node = id => {
    if (!nodes.has(id)) nodes.set(id, { classList: { toggle() {} }, addEventListener() {},
      setAttribute(key, value) { this[key] = value; },
      querySelector: () => ({}), querySelectorAll: () => [node("latest"), node("all")] });
    return nodes.get(id);
  };
  const c = createContext({
    location: { hash: "#offer=aaaaaaaaaaaa" }, setInterval() {}, addEventListener() {},
    document: { readyState: "loading", addEventListener(type, fn) { if (type === "click") clicks.push(fn); }, querySelector: () => null,
      querySelectorAll: query => query.startsWith("[data-mk-") ? [node(query)] : [],
      getElementById: id => ["qxSell", "mkDepthChart", "mktBtc"].includes(id) ? null : node(id) },
    T: (s, args) => s.replace(/\{(\w+)\}/g, (_, k) => args[k]), Tn: String,
    GKI18N: { lang: "en", num: (v, opts) => Number(v).toLocaleString("en-US", opts), path: String },
    gk: { mk: market, mkRecent: [reported, completed], btcUsd: rate, esc: String, old: () => false,
      api: async path => path.endsWith("/offers") ? { offers: [offer], in_progress: [], now: 150 } :
        path.endsWith("/market") ? { market, recent: [reported, completed] } : { USD: rate } }
  });
  c.window = c;
  runInContext(read("design/assets/value.js"), c);
  runInContext(read("design/assets/order-book.js"), c);
  const toggle = scope => clicks.forEach(fn => fn({ target: {
    closest: selector => selector.includes("#mkScope") ? { dataset: { scope } } : null
  } }));
  return { c, node, toggle };
}

test("exchange offers, shared links and completed cards keep both precise unit price and full BTC total", async () => {
  for (const rate of [50000, 0]) {
    const { c, node } = page(rate);
    runInContext(read("website/market.js"), c);
    await setImmediate();
    for (const id of ["mkSell", "mkFound", "mkRecent"]) {
      const html = node(id).innerHTML;
      assert.match(html, /0\.000001655 BTC/);
      assert.match(html, /0\.000331/);
      if (rate) {
        assert.match(html, /\$0\.08275.*0\.000001655 BTC/);
        assert.match(html, /\$16\.55/);
        if (id !== "mkRecent") assert.match(html, /\$16\.55.*0\.000331 BTC/);
      } else assert.doesNotMatch(html, /\$/);
    }
  }
});

test("last swap uses a completed claim and never substitutes a later report or market average", () => {
  const src = read("website/site.js");
  const { c, node } = page(50000);
  runInContext(src.slice(src.indexOf("gk.value = function"), src.indexOf("// Home: the price of every")), c);
  c.gk.value();
  assert.equal(node("[data-mk-last-full]").textContent, "$0.08275");
  assert.match(node("[data-mk-last-amt]").textContent, /0\.000001655 BTC · 200 GNR for 0\.000331 BTC/);
  c.gk.btcUsd = 0;
  c.gk.value();
  assert.equal(node("[data-mk-last-full]").textContent, "0.000001655 BTC");
  c.gk.mkRecent = [reported];
  c.gk.value();
  assert.equal(node("[data-mk-last-full]").textContent, "no swap yet");
  assert.equal(node("[data-mk-last-amt]").textContent, "");
});

test("trade history retains timestamp, precise BTC unit price and settlement amount", () => {
  const src = read("website/trades.js").split("// Calendar days match")[0];
  const { c } = page(50000);
  runInContext(src + "window.render = (rate, x) => { st.btc = rate; return row(x); }; })();", c);
  const html = c.render(50000, completed);
  assert.match(html, /2023.*\$0\.08275.*0\.000001655 BTC.*0\.000331 BTC.*\$16\.55/);
  assert.doesNotMatch(c.render(0, completed), /\$/);
});

test("offline filter keeps counts, avoids false scarcity and exposes all pages", async () => {
  const { c, node, toggle } = page(50000);
  const offline = { ...offer, online: false };
  const bids = Array.from({ length: 31 }, (_, i) => ({
    ...offer, id: i.toString(16).padStart(32, "0"), side: "buy_gnr", listed: i + 1,
    deposited: true, backed: false, online: i !== 0
  }));
  const get = c.gk.api;
  c.gk.api = async path => path.endsWith("/offers") ?
    { offers: [offline, ...bids], in_progress: [], now: 150 } : get(path);
  runInContext(read("website/market.js"), c);
  await setImmediate();
  assert.match(node("mkSell").innerHTML, /Only offline offers/);
  assert.doesNotMatch(node("mkSell").innerHTML, /mk-scarcity/);
  assert.equal(node("mkOffline").textContent, "Show offline offers · 2");
  assert.equal(node("mkOffline")["aria-pressed"], "false");
  const totals = node("mkBuyN").innerHTML;
  toggle("offline");
  assert.match(node("mkSell").innerHTML, /mk-off/);
  assert.match(node("mkBuyP").innerHTML, /1 \/ 2/);
  assert.equal(node("mkBuyN").innerHTML, totals);
  assert.equal(node("all")["aria-pressed"], "true");
  assert.equal(node("mkOffline")["aria-pressed"], "true");
  toggle("offline");
  assert.equal(node("mkOffline")["aria-pressed"], "false");
  assert.equal(node("all")["aria-pressed"], "true");
  assert.match(node("mkSell").innerHTML, /Only offline offers/);
});
