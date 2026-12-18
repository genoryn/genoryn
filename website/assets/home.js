// The homepage and exchange use the same order-book calculations. No
// completed swap, nominal quote or offline offer adds to deposited BTC.
(function () {
  "use strict";
  const integer = v => Number.isSafeInteger(v) && v >= 0;
  const fresh = (at, now, age) => integer(at) && at > 0 && at >= now - age && at <= now + 60;

  function quote(snapshot, fx, now) {
    const current = fresh(snapshot?.now, now, 180);
    const market = current ? snapshot.market : null;
    const price = market && fresh(snapshot.price_at, now, 180) &&
      market.reference_price === market.price ? GKBook.reference(snapshot) : null;
    const usd = fresh(fx?.time, now, 1800) && Number.isFinite(fx.USD) &&
      fx.USD > 0 && integer(Math.round(fx.USD * 1e6)) && Math.round(fx.USD * 1e6) > 0 ? fx.USD : 0;
    return { market, price, usd };
  }

  function book(orders, supply, view, now) {
    const active = fresh(orders?.now, now, 120) ? orders : null;
    return GKBook.depth(active?.offers, active?.issued || supply, view.price, view.usd, Math.max(active?.now || now, now));
  }

  // Long translated currencies, larger text and browser zoom can change the
  // width even after the initial paint. Never break a number into digits.
  const board = document.querySelector(".pulse-grid");
  let frame;
  function fit() {
    if (!board || frame) return;
    frame = requestAnimationFrame(() => {
      frame = null;
      const fields = [...board.querySelectorAll("b, small")];
      fields.forEach(el => { el.style.fontSize = ""; });
      const sizes = fields.map(el => el.scrollWidth > el.clientWidth && el.clientWidth > 0
        ? parseFloat(getComputedStyle(el).fontSize) * (el.clientWidth - 1) / el.scrollWidth : 0);
      fields.forEach((el, i) => { if (sizes[i]) el.style.fontSize = Math.max(el.tagName === "SMALL" ? 11 : 13, Math.floor(sizes[i])) + "px"; });
    });
  }
  if (board) {
    if (window.ResizeObserver) new ResizeObserver(fit).observe(board);
    else window.addEventListener("resize", fit);
    document.fonts?.ready.then(fit);
  }
  function show(id, value) {
    const el = document.getElementById(id);
    if (!el || el.textContent === value) return;
    el.textContent = value;
    fit();
  }
  // Current reference and historical executions are separate series. A 24h
  // view costs no new request. Longer ranges share one user-initiated read.
  function priceTrend(root) {
    const day = 86400, clock = () => Math.floor(Date.now() / 1000);
    const get = id => document.getElementById(id);
    const plot = get("trendPlot"), filters = root.closest("#homeDash").querySelector(".gk-range");
    const positive = n => Number.isFinite(n) && n >= 1e-10 && n <= 1e24;
    let period = "24h", view, chart, summary, pending = false, unavailable = false;
    function intraday(now) {
      const samples = view?.market && window.gk?.mkRecent;
      if (!Array.isArray(samples)) return [];
      const seen = new Set(), points = [];
      for (const swap of samples.slice(0, 50)) {
        const t = swap?.claim?.time, h = swap?.claim?.height;
        if (swap?.verified !== true || !integer(h) || !integer(t) || t < now - day || t > now ||
            !positive(swap.price) || !integer(swap.gnr) || !swap.gnr || !integer(swap.sats) || !swap.sats ||
            typeof swap.hash !== "string" || !/^[a-f0-9]{64}$/i.test(swap.hash) || seen.has(swap.hash)) continue;
        seen.add(swap.hash);
        points.push({ t, h, v: swap.price });
      }
      return points.sort((a, b) => a.t - b.t || a.h - b.h);
    }
    function daily() {
      if (!summary) return [];
      const today = summary.now - summary.now % day;
      const since = period === "all" ? 0 : today - (period === "7d" ? 6 : 29) * day;
      const rows = new Map();
      for (const row of summary.days) {
        const t = row?.day, value = row?.verified_figures?.median;
        if (integer(t) && t >= since && t <= today && t % day === 0 &&
            integer(row.verified) && row.verified && positive(value)) rows.set(t, value);
      }
      const points = [];
      let prev;
      for (const t of [...rows.keys()].sort((a, b) => a - b)) {
        // Missing days break the line, never turn into zero prices.
        if (t > prev + day) points.push({ t: prev + day, v: null });
        points.push({ t: Math.min(t + day / 2, summary.now), v: rows.get(t) });
        prev = t;
      }
      return points;
    }
    function draw() {
      const isDay = period === "24h", now = clock(), usd = view?.usd || 0;
      const points = isDay ? intraday(now) : daily();
      const values = points.filter(p => p.v != null).map(p => p.v);
      const ref = view?.price?.price, empty = "—";
      const price = v => usd ? GKBook.unitUSD(v, usd) : GKBook.unitBTC(v);
      const delta = values.length > 1 ? values.at(-1) / values[0] - 1 : null;
      const low = Math.min(...values), high = Math.max(...values);
      show("trendPrice", ref ? price(ref) : empty);
      show("trendBtc", ref && usd ? GKBook.unitBTC(ref) : "");
      show("trendLow", values.length ? price(low) : empty);
      show("trendHigh", values.length ? price(high) : empty);
      show("trendChange", delta == null ? empty : GKI18N.num(delta, {
        style: "percent", signDisplay: "exceptZero", maximumFractionDigits: 2
      }));
      get("trendSwaps").hidden = !isDay;
      get("trendDays").hidden = isDay;
      get("trendFx").hidden = !usd;
      const label = get(isDay ? "trendSwaps" : "trendDays").textContent;
      const end = isDay ? now : summary?.now || now;
      show("trendAt", !isDay && summary ? new Date(end * 1000).toISOString().slice(0, 16).replace("T", " ") + " UTC" : "");
      const midnight = end - end % day;
      const start = isDay ? end - day : period === "all"
        ? Math.min(midnight - day, Math.floor((points[0]?.t || midnight) / day) * day)
        : midnight - (period === "7d" ? 6 : 29) * day;
      const loading = isDay ? !window.gk?.mkRecent : pending;
      const message = loading ? T("Loading history…")
        : (isDay ? !view?.market : unavailable) ? T("The node API is not reachable right now.") : T("No verified swap in this period");
      // Long translated empty states need a wrapping text box on phones.
      if (!values.length) plot.dataset.empty = message;
      else delete plot.dataset.empty;
      const pad = Math.max((high - low) * .08, high * .005);
      const opts = {
        kind: "area", straight: true, zero: false, points: points.length <= 120,
        height: 230, label, span: [start, end], empty: message,
        range: values.length ? [Math.max(0, low - pad), high + pad] : undefined,
        tipTime: isDay ? undefined : p => new Date(p.t * 1000).toLocaleDateString(GKI18N.lang,
          { day: "numeric", month: "short", year: "numeric", timeZone: "UTC" }) + " UTC",
        fmt: (v, axis) => {
          if (!axis) return usd ? price(v) + " · " + GKBook.unitBTC(v) : GKBook.unitBTC(v);
          const n = usd ? v * usd / 1e8 : v;
          const compact = GKI18N.num(n, { maximumSignificantDigits: 4, notation: Math.abs(n) >= 10000 ? "compact" : "standard" });
          return usd ? "$" + compact : compact + " sat";
        }
      };
      plot._leave?.();
      if (chart) chart.update(points, opts);
      else chart = GKCharts.chart(plot, points, opts);
    }
    async function history() {
      if (pending || (summary && fresh(summary.now, clock(), 300))) return;
      pending = true;
      unavailable = false;
      summary = null;
      const controller = new AbortController();
      const timeout = setTimeout(() => controller.abort(), 8500);
      try {
        const result = await window.gk.api("/v1/swap/history/summary", controller.signal);
        if (!Array.isArray(result?.days) || result.days.length > 40000 || !fresh(result.now, clock(), 300)) throw new Error();
        summary = result;
      } catch {
        unavailable = true;
      } finally {
        clearTimeout(timeout);
        pending = false;
        if (period !== "24h") draw();
      }
    }
    filters.addEventListener("click", event => {
      const range = event.target.closest("button[data-range]")?.dataset.range;
      if (!["24h", "7d", "30d", "all"].includes(range)) return;
      period = range;
      if (range !== "24h") history();
      draw();
    });
    return latest => { view = latest; draw(); };
  }
  const trend = document.querySelector("#homeTrend");
  const paintTrend = trend && window.GKCharts && priceTrend(trend);

  function render(view, liquidity) {
    show("pulsePrice", view.price ? GKBook.unitUSD(view.price.price, view.usd) || "—" : "—");
    show("pulseCap", liquidity.cap?.usd || "—");
    show("pulseWanted", liquidity.bids?.gnr.replace(/ GNR$/, "") ?? "—");
    for (const [label, side] of [["Bid", liquidity.bids], ["Ask", liquidity.asks]]) {
      show("pulse" + label + "Count", side ? "(" + GKI18N.num(side.count) + ")" : "");
      show("pulse" + label + "Value", side?.usd ?? "—");
      show("pulse" + label + "Btc", side?.btc ?? "—");
    }
    if (paintTrend) paintTrend(view);
  }
  window.GKPulse = Object.freeze({ quote, book, render, show });
})();
