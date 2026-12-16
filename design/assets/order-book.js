// Display only. Never trim, reorder or reprice the input used by the swap engine.
(function () {
  "use strict";
  const limit = 30;
  const positive = n => Number.isSafeInteger(n) && n > 0;
  const valid = o => positive(o.sats) && positive(o.gnr);
  const newest = (a, b) => b.listed - a.listed || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0);

  // A board without listing times can still show every offer in price order.
  function dated(offers) {
    return offers.length <= limit || offers.every(o => positive(o.listed));
  }
  function priceAsc(a, b) {
    if (!valid(a) || !valid(b)) return Number(valid(b)) - Number(valid(a));
    const diff = BigInt(a.sats) * BigInt(b.gnr) - BigInt(b.sats) * BigInt(a.gnr);
    return diff < 0n ? -1 : diff > 0n ? 1 : newest(a, b);
  }
  function view(offers, latest, compare = priceAsc) {
    let rows = offers.slice();
    if (latest && rows.length > limit && dated(rows)) rows = rows.sort(newest).slice(0, limit);
    return rows.sort(compare);
  }

  // The board publishes sat/GNR × 10^6 as an integer string. Do not use a
  // rounded fiat value, a forming estimate or a stale last trade as a baseline.
  function reference(snapshot) {
    const m = snapshot && snapshot.market;
    if (!m || m.status !== "verified" || !positive(m.priced) ||
        !["reliable", "moderate", "low_liquidity", "low_confidence"].includes(m.market_status) ||
        !Number.isSafeInteger(m.freshness_secs) || m.freshness_secs < 0 || m.freshness_secs > 72 * 3600 ||
        typeof snapshot.price_scaled !== "string" || !/^[1-9]\d{0,38}$/.test(snapshot.price_scaled) ||
        Number(snapshot.price_scaled) / 1e6 !== m.price) return null;
    return { price: m.price, scaled: BigInt(snapshot.price_scaled) };
  }
  function premium(o, ref) {
    return !!ref && valid(o) && BigInt(o.sats) * 100000000n * 1000000n >= 2n * BigInt(o.gnr) * ref.scaled;
  }

  // Check the exact amounts behind the live summary, even if that offer
  // predates the current page. A stale or mismatched quote gets no badge.
  function topPremium(offers, side, quote, ref) {
    if (!ref || !Number.isFinite(quote) || quote <= 0) return false;
    const best = offers.filter(o => o.side === side && o.online === true && valid(o))
      .reduce((a, b) => !a || (side === "sell_gnr" ? priceAsc(b, a) < 0 : priceAsc(b, a) > 0) ? b : a, null);
    return !!best && Math.abs(best.sats * 1e8 / best.gnr - quote) <= 1e-6 && premium(best, ref);
  }

  // Consult the unfiltered book. A missing page, an offline maker or a pending
  // swap must never be presented as evidence of a shortage.
  function availability(loaded, offers, pending, side, market, ref) {
    if (!loaded) return "unavailable";
    const listed = offers.filter(o => o.side === side);
    if (listed.length) return listed.some(o => o.online !== false || o.mine) ? "open" : "offline";
    if (pending.some(o => o.side === side)) return "pending";
    if (side === "sell_gnr" && ref && market.asks === 0 && market.best_ask == null) return "scarce";
    return "empty";
  }

  window.GKBook = Object.freeze({ limit, dated, priceAsc, view, reference, premium, topPremium, availability });
})();
