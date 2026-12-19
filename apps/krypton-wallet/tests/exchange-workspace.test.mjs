import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';

const html = readFileSync(new URL('../src/ui.html', import.meta.url), 'utf8');
const market = html.slice(html.indexOf('id="tab-market"'), html.indexOf('id="tab-publish"'));
const start = html.indexOf('function mkScreen(');
const navigation = html.slice(start, html.indexOf('function mkOpenPublish(', start));

function workspace() {
  const nodes = new Map();
  let focused;
  function $(id) {
    if (!nodes.has(id)) nodes.set(id, {
      classList: { toggle(name, value) { this[name] = value; } },
      setAttribute(name, value) { this[name] = value; },
      getAttribute(name) { return this[name]; },
      focus() { focused = id; },
    });
    return nodes.get(id);
  }
  const ctx = { $, T: s => s };
  runInNewContext(navigation, ctx);
  return { ...ctx, focus: () => focused };
}

test('Exchange balances and funding actions precede every trading pane', () => {
  const balances = market.slice(0, market.indexOf('id="mkBar"'));
  for (const control of ['data-tb="gnr"', 'data-tb="btc"', "homeGo('receive')", 'btcAdd()', 'btcSend()']) {
    assert.equal(balances.split(control).length, 2, control);
    assert.equal(market.split(control).length, 2, control);
  }
  assert.ok(market.indexOf('id="mkBar"') < market.indexOf('id="mkDeck"'));
});

test('All offers replaces the compact book, preserving the draft and exposing management controls', () => {
  const { $, mkScreen, mkReturn, focus } = workspace();
  for (const id of ['mkBook', 'mkLadder', 'mkAll', 'mkDetail', 'bdTab', 'bdScope', 'bdOffline',
    'bdAskRows', 'bdBidRows', 'bdMineMini', 'mkBack', 'mkQuick', 'mkOrders', 'mkPrints']) {
    assert.equal(market.split('id="' + id + '"').length, 2, id);
  }
  assert.ok(market.includes('id="mkDetail" class="mk-panel" hidden'));
  mkScreen('book');
  $('bdGnr').value = '23.4501';
  $('mkOffer').scrollTop = 53;
  for (const full of [true, false]) {
    if (full) mkScreen('all');
    else mkReturn();
    assert.equal($('mkDeck').hidden, full);
    assert.equal($('mkSmall').hidden, full);
    assert.equal($('mkDetail').hidden, !full);
    assert.equal($('mkBack').hidden, !full);
    assert.equal($('mkOverview').hidden, true);
    assert.equal(focus(), full ? 'mkBack' : 'mkAll');
  }
  assert.equal($('mkBookTab')['aria-pressed'], 'true');
  assert.equal($('bdGnr').value, '23.4501');
  assert.equal($('mkOffer').scrollTop, 53);
});

test('Market details returns to the selected narrow pane and resets chart expansion', () => {
  const { $, mkScreen, mkReturn, focus } = workspace();
  for (const pane of ['plot', 'trade', 'book']) {
    mkScreen(pane);
    $('mkDeck').classList.wide = true;
    mkScreen('info');
    assert.ok($('mkOverview').hidden === false && $('mkMore').open);
    assert.ok($('mkDeck').hidden && $('mkDetail').hidden);
    mkReturn();
    assert.equal(focus(), 'mkInfo');
    assert.equal($('tab-market')['data-pane'], pane);
    assert.equal($('mkDeck').classList.wide, false);
    assert.equal($('mkWide')['aria-pressed'], 'false');
    assert.ok($('mkOverview').hidden && $('mkDetail').hidden);
    for (const label of ['Plot', 'Trade', 'Book']) {
      const tab = $('mk' + label + 'Tab');
      assert.equal(tab['aria-pressed'], String(label.toLowerCase() === pane));
      assert.equal(tab.classList.on, label.toLowerCase() === pane);
    }
  }
});

test('the order book owns all three panels and supports roving keyboard focus', () => {
  const book = market.slice(market.indexOf('id="mkBook"'), market.indexOf('id="mkTicket"'));
  assert.equal((book.match(/role="tab"/g) || []).length, 3);
  assert.ok(!market.includes('id="mkRecent"'));
  const { $, focus } = workspace();
  const drawn = [];
  const ctx = { $, mkLadder: () => drawn.push('mkBookPanel'), mkPrints: () => drawn.push('mkPrints'),
    mkDrawOrders: () => drawn.push('mkOrders') };
  runInNewContext(html.slice(html.indexOf('function mkActivity('), html.indexOf('async function mkReviewOrder(')), ctx);
  const ids = ['mkLadderTab', 'mkTradesTab', 'mkOrdersTab'];
  const panels = ['mkBookPanel', 'mkPrints', 'mkOrders'];
  const list = $('mkBookTabs');
  list.children = ids.map((id, i) => {
    const panel = panels[i], tab = $(id);
    assert.ok(book.includes('id="' + panel + '" role="tabpanel" aria-labelledby="' + id + '"'));
    assert.equal(market.split('id="' + panel + '"').length, 2);
    tab.id = id;
    tab.setAttribute('aria-controls', panel);
    tab.click = () => ctx.mkActivity(tab);
    return tab;
  });
  $('mkLadderTab').focus();
  $('bdFindIn').value = 'draft';
  $('mkOrders').scrollTop = 83;
  for (const [key, selected] of [['ArrowLeft', 2], ['ArrowRight', 0], ['ArrowRight', 1], ['End', 2], ['Home', 0]]) {
    let handled = false;
    ctx.mkActivityKey({key, currentTarget: list, target: $(focus()), preventDefault() { handled = true; }});
    assert.ok(handled);
    assert.equal(focus(), ids[selected]);
    assert.equal(drawn.at(-1), panels[selected]);
    list.children.forEach((tab, i) => {
      assert.equal(tab.tabIndex, i === selected ? 0 : -1);
      assert.equal(tab['aria-selected'], String(i === selected));
      assert.equal($(panels[i]).hidden, i !== selected);
    });
  }
  ctx.mkActivityKey({key: 'Tab', currentTarget: list, target: $(focus())});
  assert.equal(drawn.length, 5);
  assert.equal($('bdFindIn').value, 'draft');
  assert.equal($('mkOrders').scrollTop, 83);
});

test('the compact ladder displays the best 30 per side against the spread and respects manual scroll', () => {
  const { $ } = workspace();
  const root = $('mkLadder');
  const lists = [];
  const element = () => ({
    children: [], dataset: {}, style: {setProperty() {}}, classList: {add() {}},
    appendChild(node) { this.children.push(node); },
    get clientHeight() { return 100; },
    get scrollHeight() { return Math.max(this.clientHeight, this.children.length * 25); },
    set scrollTop(top) { this.offset = Math.min(top, this.scrollHeight - this.clientHeight); },
    get scrollTop() { return this.offset || 0; }
  });
  Object.assign(root, {clientWidth: 320, contains: () => false, querySelectorAll: () => lists,
    replaceChildren() { lists.length = 0; },
    appendChild(node) { if (node.className !== 'mk-midline') lists.push(node.children[0]); }});
  const offers = ['sell_gnr', 'buy_gnr'].flatMap((side, j) =>
    Array.from({length: 35}, (_, i) => {
      const price = j ? 90 - i : 100 + i, amount = i % 2 ? 200 : 300;
      return {side, id: String(100 * j + i).padStart(32, '0'), price, gnr: amount * 1e8,
        sats: amount * price, backed: !j, deposited: !!j, board_online: true, online: true, expires_in: 3600};
    }).reverse());
  const prices = new Map(offers.map(o => [o.id, o.price]));
  const ctx = { $, document: {createElement: element}, BD: {offers, offers_loaded: true}, S: {},
    displayRate: () => 0, bdMkt: () => ({}), bdReference: () => null, coin: String, TE: String,
    esc: String, btcFmt: String, gnrShort: String, offerCode: String, GKBook: {premium: () => false} };
  runInNewContext(html.slice(html.indexOf('function mkLadder('), html.indexOf('function mkRecentOrders(')), ctx);
  ctx.mkLadder();
  const displayed = list => list.children.map(button => prices.get(button.dataset.offer));
  assert.deepEqual(displayed(lists[0]), Array.from({length: 30}, (_, i) => 129 - i));
  assert.deepEqual(displayed(lists[1]), Array.from({length: 30}, (_, i) => 90 - i));
  assert.deepEqual(offers.map(o => o.id), [...prices.keys()]);
  assert.equal(lists[0].scrollTop, 650);
  assert.equal(lists[1].scrollTop, 0);
  lists[0].scrollTop = 645; // A WebKit reflow clamped the offset before the next refresh.
  ctx.mkLadder();
  assert.equal(lists[0].scrollTop, 650);
  lists[0].scrollTop = 0;
  lists[1].scrollTop = 81;
  ctx.mkLadder();
  assert.equal(lists[0].scrollTop, 0);
  assert.equal(lists[1].scrollTop, 81);
  lists[0].scrollTop = 650;
  ctx.BD.offers = offers.filter(o => o.price < 129);
  ctx.mkLadder();
  assert.equal(lists[0].scrollTop, 625);
  assert.equal(displayed(lists[0]).at(-1), 100);
});

const history = {};
runInNewContext(
  html.slice(html.indexOf('function mkChartWindow('), html.indexOf('const TAPE=')) +
  html.slice(html.indexOf('async function mkTradePages('), html.indexOf('async function mkHistory(')),
  history
);

test('chart inspection keeps its UTC candle and fixed value slots across board refreshes', () => {
  const { $ } = workspace();
  const day = 86400, now = 120 * day + 100;
  const row = (days, gnr, sats) => ({at: now - days * day, hash: String(days).repeat(64),
    claim: {}, verified: true, gnr, sats});
  const TAPE = {days: 31, period: day, rows: [row(0, 1e8, 12000), row(1, 119999999, 12456)]};
  const plot = $('mkPlot'), head = $('mkOHLC');
  Object.assign(plot, {clientWidth: 410, clientHeight: 230, matches: () => true, getBoundingClientRect: () => ({left: 0})});
  const ctx = { $, TAPE, S: {}, BD: {}, CUR: 'market', Date: class extends Date {static now() {return now * 1000;}},
    T: String, TE: String, esc: String, displayRate: () => 0, GKI18N: {num: String},
    mkLadder() {}, mkDrawOrders() {}, mkPrints() {}, mkRedraw: null };
  runInNewContext(html.slice(html.indexOf('function mkCandles('), html.indexOf('const TAPE=')) +
    html.slice(html.indexOf('function mkTape('), html.indexOf('async function mkTradePages(')), ctx);
  ctx.mkTape();
  const latest = head.innerHTML;
  plot.onpointermove({clientX: 0});
  const previous = head.innerHTML;
  assert.notEqual(latest, previous);
  for (const candle of [latest, previous]) {
    assert.equal((candle.match(/class="mk-meta"/g) || []).length, 2);
    assert.equal((candle.match(/<span>[OHLC] <b>/g) || []).length, 4);
  }
  TAPE.rows.push(row(2, 1e8, 12999));
  ctx.mkTape();
  assert.equal(head.innerHTML, previous);
  plot.onpointerleave();
  assert.equal(head.innerHTML, latest);
  plot.onkeydown({key: 'ArrowLeft', preventDefault() {}});
  assert.equal(head.innerHTML, previous);
  plot.onkeydown({key: 'ArrowRight', preventDefault() {}});
  assert.equal(head.innerHTML, latest);
});

test('Monthly default and range presets cover the same UTC buckets at every viewport width', () => {
  assert.ok(market.includes('value="31" selected>1M'));
  const day = 86400, end = day * 120;
  for (const [days, interval, count] of [[1,900,96], [1,3600,24], [7,14400,42], [31,day,31], [93,day,93], [0,day,101]]) {
    const window = history.mkChartWindow(days, interval, end + 60, end - 100 * day);
    assert.deepEqual({ ...window }, { end, count, begin: end - (count - 1) * interval });
  }
  assert.equal(history.mkChartWindow(0, day, end, end).count, 1);
  assert.equal(history.mkChartWindow(0, day, end).count, 1);
});

test('Older verified pages are bounded and reused only on overlapping refreshes', async () => {
  const calls = [];
  const rows = Array.from({ length: 2034 }, (_, id) => ({hash: String(id).padStart(64, '0')}));
  async function read(offset) {
    calls.push(offset);
    return {offset, total: rows.length, more: rows.length > offset + 200, swaps: rows.slice(offset, offset + 200)};
  }
  const snapshot = await history.mkTradePages(read, []);
  assert.equal(snapshot.capped, true);
  assert.equal(snapshot.rows.length, 2000);
  assert.equal(calls.length, 10);
  calls.length = 0;
  rows.unshift({hash: 'a'.repeat(64)});
  const refreshed = await history.mkTradePages(read, snapshot.rows, snapshot.total);
  assert.deepEqual(calls, [0]);
  assert.deepEqual([...refreshed.rows], rows.slice(0, 2000));
  calls.length = 0;
  rows[199] = {hash: 'b'.repeat(64)};
  const changed = await history.mkTradePages(read, refreshed.rows, refreshed.total);
  assert.equal(calls.length, 10);
  assert.deepEqual([...changed.rows], rows.slice(0, 2000));
});

test('A failed or inconsistent page never substitutes unverified trades for historical candles', async () => {
  const swaps = Array.from({length: 200}, (_, id) => ({hash: String(id)}));
  const head = {swaps, total: 400, more: true};
  await assert.rejects(history.mkTradePages(async () => ({...head, fallback: true}), []));
  for (const next of [{...head, offset: 0}, {...head, offset: 200, total: 401}, {...head, offset: 200, fallback: true}, null]) {
    const result = await history.mkTradePages(async offset => offset ? next : head, []);
    assert.ok(result.capped);
    assert.equal(result.rows.length, 200);
  }
});
