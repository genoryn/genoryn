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
  function render(view, liquidity) {
    show("pulsePrice", view.price ? GKBook.unitUSD(view.price.price, view.usd) || "—" : "—");
    show("pulseCap", liquidity.cap?.usd || "—");
    show("pulseWanted", liquidity.bids?.gnr.replace(/ GNR$/, "") ?? "—");
    for (const [label, side] of [["Bid", liquidity.bids], ["Ask", liquidity.asks]]) {
      show("pulse" + label + "Count", side ? "(" + GKI18N.num(side.count) + ")" : "");
      show("pulse" + label + "Value", side?.usd ?? "—");
      show("pulse" + label + "Btc", side?.btc ?? "—");
    }
  }
  window.GKPulse = Object.freeze({ quote, book, render, show });
})();
