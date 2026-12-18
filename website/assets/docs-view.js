/* Documentation only. All metrics come from one public, read-only chain snapshot. */
(() => {
  "use strict";
  const root = document.querySelector("body[data-page='docs'] .docs");
  if (!root) return;

  // Reuse the navigation sprite after localization so headings and links keep their anchors.
  const icons = {
    overview: "home", quickstart: "star", install: "download", wallet: "wallet",
    recovery: "term", "wallet-security": "check", updates: "news", "new-1069": "history",
    privacy: "eye", crypto: "audit", quantum: "check", emission: "coins", scarcity: "gauge",
    launch: "star", mining: "mining", rewards: "coin", calculator: "gauge", kryptohash: "node",
    swaps: "swap", board: "market", follow: "gauge", market: "market", consensus: "check",
    transactions: "swap", proofs: "audit", light: "wallet", p2p: "globe", node: "node",
    cli: "window", api: "docs", rpc: "node", ws: "globe", sdk: "window", integration: "swap",
    security: "audit", troubleshooting: "bug", upgrades: "history", governance: "people",
    faq: "help", glossary: "docs"
  };
  function decorate(element, name) {
    const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
    const use = document.createElementNS(svg.namespaceURI, "use");
    svg.setAttribute("aria-hidden", "true");
    svg.setAttribute("class", "dv-ic");
    use.setAttribute("href", "#n-" + name);
    svg.append(use);
    element.prepend(svg);
  }
  root.querySelectorAll(".docs-body section[id] > h2").forEach(el => decorate(el, icons[el.parentNode.id] || "docs"));
  root.querySelectorAll(".toc a").forEach(el => decorate(el, icons[el.hash.slice(1)] || "audit"));
  const toc = root.querySelector("#toc");
  const toggle = root.querySelector(".toc-toggle");
  decorate(toggle, "menu");
  const current = document.createElement("span");
  current.className = "dv-current";
  current.setAttribute("aria-hidden", "true");
  toggle.append(current);
  // Follow site.js's section selection instead of running a second scroll spy.
  function showCurrent() {
    current.textContent = toc.querySelector("a.on")?.textContent || "";
  }
  new MutationObserver(showCurrent).observe(toc, {subtree:true, attributes:true, attributeFilter:["class"]});
  showCurrent();
  document.addEventListener("keydown", event => {
    if (event.key === "Escape" && toc.classList.contains("open")) {
      window.docsToc(false);
      toggle.focus({preventScroll:true});
    }
  });

  const figure = root.querySelector(".dv-history");
  const plot = figure.querySelector("#dv-plot");
  const controls = figure.querySelector(".dv-controls");
  const buttons = [...controls.querySelectorAll("button[data-metric]")];
  const fallback = figure.querySelector("#dv-fallback");
  const last = figure.querySelector("#dv-last");
  const stamp = figure.querySelector("#dv-stamp");
  if (!window.gk || !window.GKCharts) return;
  const seconds = new Intl.NumberFormat(document.documentElement.lang, {maximumFractionDigits: 1});
  const formats = {hashrate: GKCharts.fmtRate, difficulty: GKCharts.fmtNum,
    block_time: n => seconds.format(n) + " s", txs: GKCharts.fmtNum};
  let active = buttons[0], points = [], chart, loading = false;
  function render() {
    const key = active.dataset.metric;
    const rows = points.map(p => ({h: p.h, t: p.t, v: Number.isFinite(p[key]) && p[key] >= 0 ? p[key] : null}));
    const latest = rows[rows.length - 1];
    const ok = rows.some(row => row.v !== null);
    plot.hidden = !ok;
    fallback.hidden = ok;
    controls.hidden = !points.length;
    buttons.forEach(b => b.setAttribute("aria-pressed", String(b === active)));
    figure.querySelectorAll("[data-note]").forEach(el => el.hidden = !ok || el.dataset.note !== key);
    const fmt = formats[key];
    last.textContent = latest && latest.v !== null ? fmt(latest.v) : "—";
    stamp.textContent = "";
    stamp.removeAttribute("datetime");
    if (!ok) return;
    const iso = new Date(latest.t * 1000).toISOString();
    stamp.dateTime = iso;
    stamp.textContent = iso.slice(0,16).replace("T"," ") + " UTC";
    const bars = key === "txs";
    const opts = {height: 196, label: active.textContent, fmt, kind: bars ? "bars" : "area",
      integer: bars, straight: true, zero: bars};
    if (chart) chart.update(rows,opts);
    else chart = GKCharts.chart(plot,rows,opts);
  }
  buttons.forEach(button => button.addEventListener("click", () => { active = button; render(); }));
  async function refresh() {
    if (loading || document.hidden) return;
    loading = true;
    figure.setAttribute("aria-busy","true");
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), 9000);
    try {
      const data = await gk.api("/v1/stats?range=24h", controller.signal);
      const now = Math.floor(Date.now()/1000);
      if (data?.range !== "24h" || !Array.isArray(data.points) || data.points.length > 512 ||
          data.points.some(p => !Number.isSafeInteger(p?.h) || p.h < 0 || !Number.isSafeInteger(p.t) ||
            p.t < now - 90000 || p.t > now + 300)) throw new Error();
      points = data.points;
    } catch {
      points = [];
    } finally {
      clearTimeout(timer);
      loading = false;
      figure.removeAttribute("aria-busy");
      render();
    }
  }
  document.addEventListener("visibilitychange",refresh);
  setInterval(refresh,120000);
  refresh();
})();
