// Read-only homepage figures. The exchange's validated reference and the
// board's verified payment volume are different quantities, never proxies.
(function () {
  "use strict";
  const unit = 100000000n;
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

  function volume(snapshot, history, usd, now) {
    const day = fresh(history?.now, now, 180) && history.day;
    const count = day?.verified, atoms = day?.verified_figures?.gnr;
    const valid = integer(count) && integer(day.swaps) && count <= day.swaps &&
      integer(atoms) && (count === 0) === (atoms === 0);
    // Paid BTC can differ from nominal order amounts due to network fees.
    // The market computes this total over the entire rolling day, even when
    // only the most recent 50 trades are included in the response.
    const sats = fresh(snapshot?.now, now, 180) && snapshot.market?.verified_volume_24h;
    const lang = GKI18N.lang;
    const result = { count: "—", gnr: "—", dollars: "—" };
    if (valid) {
      result.count = GKI18N.num(count);
      result.gnr = GKI18N.num(atoms / 1e8, { maximumFractionDigits: atoms >= 1e6 ? 2 : 8 });
    }
    if (!integer(sats) || (valid && (count === 0) !== (sats === 0))) return result;
    if (!usd && sats > 0) return result;
    const money = new Intl.NumberFormat(lang, { style: "currency", currency: "USD", currencyDisplay: "narrowSymbol" });
    const div = unit * 1000000n;
    const cents = (BigInt(sats) * BigInt(Math.round(usd * 1e6)) * 100n + div / 2n) / div;
    result.dollars = sats && !cents ? "< " + money.format(0.01) :
      money.formatToParts(cents / 100n).map(p =>
        p.type === "fraction" ? (cents % 100n).toString().padStart(2, "0") : p.value).join("");
    return result;
  }

  // Long translated currencies, larger text and browser zoom can change the
  // width even after the initial paint. Never break a number into digits.
  const board = document.querySelector(".pulse-grid");
  let frame;
  function fit() {
    if (!board || frame) return;
    frame = requestAnimationFrame(() => {
      frame = null;
      const fields = [...board.querySelectorAll("b")];
      fields.forEach(el => { el.style.fontSize = ""; });
      const sizes = fields.map(el => el.scrollWidth > el.clientWidth && el.clientWidth > 0
        ? parseFloat(getComputedStyle(el).fontSize) * (el.clientWidth - 1) / el.scrollWidth : 0);
      fields.forEach((el, i) => { if (sizes[i]) el.style.fontSize = Math.max(13, Math.floor(sizes[i])) + "px"; });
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
  function render(view, cap, day) {
    show("pulsePrice", view.price ? GKBook.unitUSD(view.price.price, view.usd) || "—" : "—");
    show("pulseCap", cap?.usd || "—");
    show("pulseSwaps", day.count);
    show("pulseGnr", day.gnr);
    show("pulseUsd", day.dollars);
  }
  window.GKPulse = Object.freeze({ quote, volume, render, show });
})();
