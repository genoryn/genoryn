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

const history = {};
runInNewContext(
  html.slice(html.indexOf('function mkChartWindow('), html.indexOf('const TAPE=')) +
  html.slice(html.indexOf('async function mkTradePages('), html.indexOf('async function mkHistory(')),
  history
);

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
