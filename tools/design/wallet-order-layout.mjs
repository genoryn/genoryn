/* Run from the repository root with PLAYWRIGHT_DIR pointing at Playwright.
   Real desktop markup, fonts and language catalogs. The mock engine is in memory
   and every browser request is fulfilled locally or blocked. No wallet is opened. */
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import path from 'node:path';
import {createRequire} from 'node:module';
import {createEngine} from '../../apps/krypton-extension/src/engine-mock.js';

const {chromium} = createRequire(import.meta.url)(process.env.PLAYWRIGHT_DIR || 'playwright');
const read = file => fs.readFile(file, 'utf8');
const version = (await read('Cargo.toml')).match(/^version = "(\d+\.\d+\.\d+)"/m)[1];
const template = (await read('apps/krypton-wallet/src/ui.html')).replace('<!--FX_HEAD-->', '<!--I18N-->' + await read('design/fx-head.html'));
const news = JSON.parse(await read('apps/krypton-wallet/src/news.json'));
const assets = path.resolve('design/assets');
const origin = 'http://127.0.0.1:30491';
const widths = [1920, 1600, 1511, 1440, 1366, 1280, 1200, 1100, 1024, 960, 900, 780, 640, 561, 520, 390, 360, 320];
const languages = ['en', 'de', 'ru', 'fr', 'es', 'pt', 'tr', 'zh-cn', 'ja', 'ko'];
const failures = [];

// Use the same in-memory API as wallet-smoke.mjs. Exercise ordinary offers,
// eight-decimal amounts, a wide USD total and the high-price warning on both sides.
const now = Math.floor(Date.now() / 1000);
const cases = [[500e8, 70000], [1234567890123, 19876543], [4321098765432, 765432109]];
const offers = ['sell_gnr', 'buy_gnr'].flatMap((side, j) => cases.map(([gnr, sats], i) => ({
  side, gnr, sats, price: sats * 1e8 / gnr, gnr_text: String(gnr / 1e8), btc_text: String(sats / 1e8),
  listed: now - i * 60, id: String(j * cases.length + i + 1).padStart(40, '0'),
  expires: now + 7200, expires_in: 7200, backed: !j, deposited: !!j, online: true, auto: null,
})));
const market = {market: {price: 140, reference_price: 140, priced: 26, verified: 26, status: 'verified', market_status: 'moderate',
  asks: cases.length, bids: cases.length, best_ask: 140, best_bid: 140, confidence: 0.72, freshness_secs: 30},
  recent: [], price_scaled: '140000000', btc_usd: 50000, now, quick: {gnr: 0, sats: 0}};

async function fixture(page, lang) {
  const memory = new Map();
  const engine = await createEngine({get: async k => memory.get(k), set: async (k, v) => memory.set(k, v)});
  await engine.handle('POST', '/api/wallets/add', JSON.stringify({name: 'Layout fixture', password: 'Disposable mock fixture 7823!'}));
  const catalog = lang === 'en' ? '' : await read(`apps/krypton-wallet/locales/build/${lang}.json`);
  const html = template.replace('<html lang="en"', `<html lang="${lang === 'zh-cn' ? 'zh-CN' : lang}"`)
    .replace('<!--I18N-->', () => catalog ? `<script type="application/json" id="gk-i18n-data">${catalog.replaceAll('</', '<\\/')}</script>` : '');
  await page.route('**/*', async route => {
    const req = route.request(), u = new URL(req.url()), name = u.pathname;
    if (u.origin !== origin) return route.abort();
    if (name === '/') return route.fulfill({contentType: 'text/html; charset=utf-8', body: html});
    if (name.startsWith('/assets/')) {
      const file = path.resolve(assets, name.slice(8));
      if (file.startsWith(assets + path.sep)) return route.fulfill({path: file});
    }
    if (!name.startsWith('/api/')) return route.abort();
    if (name === '/api/news') return route.fulfill({json: news});
    let data;
    try {
      data = JSON.parse(await engine.handle(req.method(), name + u.search, req.postData()));
    } catch {
      data = ['/api/chain', '/api/blocks'].includes(name) ? [] : {};
    }
    if (name === '/api/state') Object.assign(data, {version, genesis: '0'.repeat(64), market,
      settings: {...data.settings, language: lang}, miner: {running: false}, tip: {...data.tip, peers: 0, hashrate: 0}});
    if (name === '/api/board') Object.assign(data, {offers, now, market, issued: 7e13,
      in_progress: [], offers_loaded: true, market_live: true});
    return route.fulfill({json: data});
  });
  await page.addInitScript(() => {
    localStorage.setItem('gk-fx', 'low');
    localStorage.setItem('gk-auto-told', '1');
  });
  await page.goto(origin, {waitUntil: 'domcontentloaded'});
  await page.waitForFunction(() => typeof window.goTab === 'function' && !document.querySelector('#tab-wallet').classList.contains('hidden'), null, {timeout: 5000});
  await page.evaluate(() => window.goTab('market'));
  if (await page.locator('#mkSmall').isVisible()) await page.locator('#mkBookTab').click();
  await page.locator('#mkAll').click();
  await page.waitForSelector('#bdBidRows tr td button.btn', {timeout: 5000});
  await page.evaluate(() => document.fonts.ready);
  assert.equal(await page.evaluate(() => document.documentElement.lang.toLowerCase()), lang);
  if (catalog) assert.ok(await page.evaluate(() => document.getElementById('gk-i18n-data') && GKI18N.lang !== 'en'));
}

async function measure(expected) {
  await new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));
  const errors = new Set(), issue = s => errors.add(s);
  const visible = el => el.getClientRects().length && getComputedStyle(el).visibility !== 'hidden';
  const outside = (a, b) => a.left < b.left - 1 || a.right > b.right + 1 || a.top < b.top - 2 || a.bottom > b.bottom + 2;
  const overlap = (a, b) => Math.min(a.right, b.right) - Math.max(a.left, b.left) > 1
    && Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 2;
  let maxLines = 0, rowHeight = 0, totalWidth = Infinity;
  for (const id of ['bdAskRows', 'bdBidRows']) {
    const body = document.getElementById(id), col = body.closest('.bd-col'), table = body.closest('table');
    const box = col.getBoundingClientRect();
    if (box.left < -1 || box.right > innerWidth + 1 || outside(table.getBoundingClientRect(), box)) issue(id + ' table clipped');
    if (body.rows.length !== expected.length) issue(id + ' missing offers');
    const pieces = [];
    function inspect(rect, cell, owner, label) {
      if (!rect.width || !rect.height || outside(rect, cell.getBoundingClientRect()) || outside(rect, box))
        issue(id + ' clipped ' + label);
      for (const other of pieces) {
        if (owner !== other.owner && overlap(rect, other.rect)) issue(id + ' overlap ' + label + ' / ' + other.label);
      }
      pieces.push({rect, owner, label});
    }
    const seen = [];
    for (const row of table.rows) {
      // Cards carry translated labels inside the cells. Their accessible
      // table header remains in the DOM but is visually clipped by design.
      if (!visible(row) || (row.parentElement === table.tHead && getComputedStyle(table.tHead).clipPath !== 'none')) continue;
      if (row.parentElement === body) {
        const totals = [...row.querySelectorAll('.bd-cb,.bd-sb')].filter(visible);
        const action = row.querySelector('button.btn');
        if (!action || !visible(action) || totals.length !== 1) issue(id + ' missing action or total');
        const total = totals[0];
        if (total) {
          seen.push((total.querySelector('small') || total).textContent.match(/[\d.]+(?=\s*BTC)/)?.[0]);
          totalWidth = Math.min(totalWidth, total.getBoundingClientRect().width);
        }
        rowHeight = Math.max(rowHeight, row.getBoundingClientRect().height);
      }
      for (const cell of row.cells) {
        if (!visible(cell)) continue;
        for (const button of cell.querySelectorAll('button')) {
          if (visible(button)) inspect(button.getBoundingClientRect(), cell, button, button.textContent);
        }
        const walker = document.createTreeWalker(cell, NodeFilter.SHOW_TEXT);
        for (let text; (text = walker.nextNode());) {
          const parent = text.parentElement;
          if (!visible(parent)) continue;
          const button = parent.closest('button'), total = parent.closest('.bd-cb,.bd-sb');
          // Wrapping at a decimal or between digits often leaves scrollWidth
          // unchanged. Measure each visible glyph, including localized digits.
          for (const match of text.data.matchAll(/[^\t\n\r ]+/gu)) {
            const word = match[0], range = document.createRange();
            const lines = new Set();
            for (let n = match.index; n < match.index + word.length; n++) {
              range.setStart(text, n);
              range.setEnd(text, n + 1);
              const rect = range.getBoundingClientRect();
              if (rect.width) lines.add(Math.round(rect.top));
            }
            if (total) maxLines = Math.max(maxLines, lines.size);
            if (lines.size > 1 && (total || button || /\d/.test(word)))
              issue(`${id} split "${word}" (${lines.size} lines)`);
            range.setStart(text, match.index);
            range.setEnd(text, match.index + word.length);
            for (const rect of range.getClientRects()) {
              if (rect.width) inspect(rect, button || cell, button || cell, word);
            }
          }
        }
      }
    }
    if (seen.sort().join() !== expected.slice().sort().join()) issue(id + ' missing BTC amount');
  }
  return {errors: [...errors], maxLines, rowHeight: Math.round(rowHeight), totalWidth: Math.round(totalWidth)};
}

const browser = await chromium.launch({headless: true, channel: 'chrome'});
try {
  for (const lang of languages) {
    const page = await browser.newPage({viewport: {width: widths[0], height: 1040}, reducedMotion: 'reduce', serviceWorkers: 'block'});
    page.on('pageerror', e => failures.push(`${lang} ${e.message}`));
    await fixture(page, lang);
    const results = [];
    for (const width of widths) {
      await page.setViewportSize({width, height: 1040});
      const result = await page.evaluate(measure, cases.map(([, sats]) => String(sats / 1e8)));
      results.push(`${width}:${result.totalWidth}/${result.maxLines}/${result.rowHeight}`);
      if (result.errors.length) failures.push(`${lang} ${width}px: ${result.errors.slice(0, 6).join(', ')}`);
    }
    console.log(lang, 'width:totalPx/lines/maxRowPx', results.join(' '));
    await page.close();
  }
} finally {
  await browser.close();
}
if (failures.length) {
  console.error(failures.join('\n'));
  process.exitCode = 1;
} else console.log(`PASS ${languages.length * widths.length} order-book layouts`);
