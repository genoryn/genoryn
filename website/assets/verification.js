/* Read-only public evidence. The fixed sample stays usable without the API. */
(() => {
  'use strict';
  const byId = name => document.getElementById('qv-' + name);
  const locale = document.documentElement.lang;
  const number = new Intl.NumberFormat(locale, {maximumFractionDigits: 8});
  const percent = new Intl.NumberFormat(locale, {style: 'percent', maximumFractionDigits: 2});
  const whole = n => Number.isSafeInteger(n) && n >= 0;
  const utc = t => new Date(t * 1000).toISOString().slice(0,16).replace('T', ' ');
  const bars = byId('bars');
  const fixed = byId('fixed');
  const recent = byId('recent');
  const source = byId('source');
  const latestURL = '/v1/blocks?count=100';
  const snapshot = ['ids','largest','range','times','others'].map(k => [byId(k), byId(k).textContent]);
  const fixedRows = bars.cloneNode(true);
  const fixedURL = source.getAttribute('href');
  let selection = 0;

  async function get(url) {
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), 9500);
    try {
      const response = await fetch(url, {
        signal: controller.signal, cache: 'no-store', credentials: 'omit',
        redirect: 'error', headers: {Accept: 'application/json'}
      });
      if (!response.ok) throw Error('data unavailable');
      return await response.json();
    } finally {
      clearTimeout(timer);
    }
  }

  function showFixed(failed) {
    ++selection;
    for (const [element, text] of snapshot) element.textContent = text;
    bars.replaceChildren(...fixedRows.cloneNode(true).children);
    source.href = fixedURL;
    recent.setAttribute('aria-pressed', 'false');
    fixed.setAttribute('aria-pressed', 'true');
    byId('error').hidden = !failed;
    byId('tabs').removeAttribute('aria-busy');
  }

  async function showLatest() {
    if (byId('tabs').hasAttribute('aria-busy')) return;
    const request = ++selection;
    byId('tabs').setAttribute('aria-busy', 'true');
    try {
      const data = await get(latestURL);
      if (request !== selection) return;
      if (!Array.isArray(data) || data.length !== 100) throw Error('incomplete sample');
      data.sort((a,b) => a.height - b.height);
      const counts = new Map();
      for (const [i, block] of data.entries()) {
        if (!whole(block.height) || block.height !== data[0].height + i ||
            !whole(block.timestamp) || block.timestamp < 1793738591 || block.timestamp > 8640000000000 ||
            typeof block.miner !== 'string' || !/^[a-f0-9]{64}$/.test(block.miner)) throw Error('invalid sample');
        counts.set(block.miner, (counts.get(block.miner) || 0) + 1);
      }
      const top = [...counts].sort((a,b) => b[1] - a[1] || a[0].localeCompare(b[0])).slice(0,4);
      const rows = top.map(([key,count]) => {
        const row = document.createElement('li');
        const id = document.createElement('span');
        id.textContent = key.slice(0,6) + '…' + key.slice(-5);
        id.title = key;
        const meter = document.createElement('meter');
        meter.max = data.length;
        meter.value = count;
        const label = document.createElement('b');
        label.textContent = number.format(count);
        row.append(id, meter, label);
        return row;
      });
      bars.replaceChildren(...rows);
      byId('others').textContent = number.format(data.length - top.reduce((n, pair) => n + pair[1],0));
      byId('ids').textContent = number.format(counts.size);
      byId('largest').textContent = percent.format(top[0][1] / data.length);
      byId('range').textContent = '#' + number.format(data[0].height) + ' – #' + number.format(data[99].height);
      byId('times').textContent = utc(data[0].timestamp) + ' – ' + utc(data[99].timestamp) + ' UTC';
      // Pin the JSON link to the exact sample even if another block arrives.
      source.href = latestURL + '&from=' + data[99].height;
      recent.setAttribute('aria-pressed', 'true');
      fixed.setAttribute('aria-pressed', 'false');
      byId('error').hidden = true;
      byId('tabs').removeAttribute('aria-busy');
    } catch {
      if (request === selection) showFixed(true);
    }
  }

  async function supply() {
    const data = await get('/v1/supply');
    if (![data.height, data.issued, data.max_supply, data.next_halving_height, data.subsidy].every(whole) ||
        data.height < 1 || data.max_supply !== 2100000000000000 || data.issued > data.max_supply ||
        data.issued === 0 || data.halving_interval !== 2100000 || data.subsidy > 500000000 ||
        data.next_halving_height <= data.height) return;
    const share = data.issued / data.max_supply;
    const gnr = n => number.format(n / 100000000);
    byId('issued').textContent = gnr(data.issued);
    byId('height').textContent = '#' + number.format(data.height);
    byId('cap').textContent = gnr(data.max_supply) + ' GNR';
    byId('subsidy').textContent = gnr(data.subsidy) + ' GNR';
    byId('halving').textContent = '#' + number.format(data.next_halving_height);
    byId('pct').textContent = percent.format(share);
    byId('arc').setAttribute('stroke-dasharray', (100 * share) + ' 100');
    byId('offline').hidden = true;
    byId('online').hidden = false;
  }
  byId('tabs').hidden = false;
  recent.addEventListener('click', showLatest);
  fixed.addEventListener('click', () => showFixed(false));
  showLatest();
  supply().catch(() => { /* Snapshot already includes its height and source. */ });
})();
