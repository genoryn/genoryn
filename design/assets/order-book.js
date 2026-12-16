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
  function comparePrice(a, b, direction) {
    if (!valid(a) || !valid(b)) return Number(valid(b)) - Number(valid(a));
    const diff = BigInt(a.sats) * BigInt(b.gnr) - BigInt(b.sats) * BigInt(a.gnr);
    return diff < 0n ? -direction : diff > 0n ? direction : newest(a, b);
  }
  const priceAsc = (a, b) => comparePrice(a, b, 1);
  const priceDesc = (a, b) => comparePrice(a, b, -1);
  function view(offers, latest, compare = priceAsc, showOffline = false) {
    let rows = showOffline ? offers.slice() : offers.filter(o => o.online !== false);
    // Keep online makers ahead on every page. Select the newest listings
    // within each group before applying the user's display sort.
    const availabilityOrder = (a, b) => Number(a.online === false) - Number(b.online === false);
    if (latest && rows.length > limit && dated(rows)) {
      rows = rows.sort((a, b) => availabilityOrder(a, b) || newest(a, b)).slice(0, limit);
    }
    return rows.sort((a, b) => availabilityOrder(a, b) || compare(a, b));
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
  // Display the board's faster indicator independently. Only the published
  // reference may drive order comparisons. Never infer a hold from price alone.
  function indicators(snapshot) {
    const m = snapshot?.market;
    if (m?.algorithm !== "gnr-price-3.1" || !reference(snapshot)) return null;
    const recent = Number.isFinite(m.recent_price) && m.recent_price > 0 ? m.recent_price : null;
    const held = m.book === null && m.quiet === false && m.target === m.price &&
      Number.isInteger(m.confidence_score) && m.confidence_score >= 0 && m.confidence_score < 40;
    const bookDriven = Number.isInteger(m.confidence_score) && m.confidence_score >= 0 &&
      (m.confidence_score < 40 || m.quiet === true) && Number.isFinite(m.book?.mid) &&
      m.book.mid > 0 && m.target === m.book.mid && m.price === m.target;
    return { recent, held, bookDriven };
  }

  // An amount on a bid is BTC offered; an amount on an ask is BTC requested.
  // Neither is a settled trade. Aggregate the complete online book independently
  // of the view (filters, pagination, my orders and offline toggle).
  function depth(offers, issued, ref, btcUsd, now) {
    const coin = 100000000n, micro = 1000000n;
    const scale = coin * micro; // GNR atoms x micro-sat/GNR to satoshis
    const lang = window.GKI18N?.lang || "en";
    const amount = new Intl.NumberFormat(lang, { maximumFractionDigits: 8 });
    const usd = new Intl.NumberFormat(lang, { style: "currency", currency: "USD",
      currencyDisplay: "narrowSymbol", minimumFractionDigits: 2, maximumFractionDigits: 2 });
    const decimal = amount.formatToParts(1.1).find(p => p.type === "decimal").value;
    const rate = Number.isFinite(btcUsd) && btcUsd > 0 && positive(Math.round(btcUsd * 1e6))
      ? BigInt(Math.round(btcUsd * 1e6)) : null;
    const referenceOK = typeof ref?.scaled === "bigint" && ref.scaled > 0n;
    const round = (value, div) => (value + div / 2n) / div;
    function units(atoms, symbol) {
      const tail = (atoms % coin).toString().padStart(8, "0").replace(/0+$/, "");
      return amount.format(atoms / coin) + (tail ? decimal + tail : "") + " " + symbol;
    }
    // Keep the order totals in base units until the final formatting step.
    function dollars(n, div) {
      if (rate === null) return "—";
      const cents = round(n * rate * 100n, div * coin * micro);
      if (n > 0n && cents === 0n) return "< " + usd.format(0.01);
      return usd.formatToParts(cents / 100n).map(p =>
        p.type === "fraction" ? (cents % 100n).toString().padStart(2, "0") : p.value).join("");
    }
    function value(atoms) {
      if (!referenceOK) return null;
      const n = atoms * ref.scaled, sats = round(n, scale);
      return { gnr: units(atoms, "GNR"), btc: n > 0n && !sats ? "< " + units(1n, "BTC") : units(sats, "BTC"),
        usd: dollars(n, scale) };
    }
    const cap = positive(issued) && issued <= 21000000e8 ? value(BigInt(issued)) : null;
    if (!Array.isArray(offers)) return { cap, bids: null, asks: null };
    function sideTotal(side, flag, compare) {
      const ids = new Set();
      let gnr = 0n, sats = 0n, best = null;
      for (const o of offers) {
        if (!o || o.side !== side || (o.board_online ?? o.online) !== true || o[flag] !== true) continue;
        if ((o.expires_in != null && !(o.expires_in > 0)) ||
            (now > 0 && o.expires != null && !(o.expires > now))) continue;
        // Missing/ambiguous data must not produce a plausible partial sum.
        if (!valid(o) || typeof o.id !== "string" || !o.id || ids.has(o.id)) return null;
        ids.add(o.id);
        gnr += BigInt(o.gnr);
        sats += BigInt(o.sats);
        if (!best || compare(o, best) < 0) best = o;
      }
      const mark = value(gnr);
      return { count: ids.size, price: best ? best.sats * 1e8 / best.gnr : null,
        gnr: units(gnr, "GNR"), btc: units(sats, "BTC"), usd: dollars(sats, 1n),
        marketBtc: mark?.btc ?? "—", marketUsd: mark?.usd ?? "—" };
    }
    return { cap, bids: sideTotal("buy_gnr", "deposited", priceDesc),
      asks: sideTotal("sell_gnr", "backed", priceAsc) };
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

  // The GNR claim is the completion event. A market median, unclaimed offer
  // or in-progress swap must never replace the last execution.
  function lastSwap(recent) {
    if (!Array.isArray(recent)) return null;
    return recent.reduce((best, t) => {
      if (!t || !t.claim || !positive(t.claim.time) || !valid(t) ||
          !Number.isFinite(t.price) || t.price <= 0) return best;
      if (!best || t.claim.time > best.claim.time ||
          (t.claim.time === best.claim.time && (t.at || 0) > (best.at || 0))) return t;
      return best;
    }, null);
  }

  function unitBTC(p) {
    if (!Number.isFinite(p) || p <= 0) return "—";
    if (Number.isInteger(p) && p < 1e8) return GKValue.btc(p);
    const btc = p / 1e8;
    const text = new Intl.NumberFormat(window.GKI18N?.lang || "en", { maximumFractionDigits: 14 })
      .format(Math.max(1e-14, btc));
    return (btc < 1e-14 ? "< " : "") + text + " BTC";
  }
  function unitUSD(p, rate) {
    if (!Number.isFinite(p) || p <= 0 || !Number.isFinite(rate) || rate <= 0) return "";
    const usd = p * rate / 1e8;
    if (!Number.isFinite(usd)) return "";
    const text = new Intl.NumberFormat(window.GKI18N?.lang || "en", {
      style: "currency", currency: "USD", currencyDisplay: "narrowSymbol",
      minimumFractionDigits: 2, maximumFractionDigits: usd < 1 ? 6 : 4
    }).format(Math.max(1e-6, usd));
    return (usd < 1e-6 ? "< " : "") + text;
  }

  window.GKBook = Object.freeze({ limit, dated, priceAsc, priceDesc, view, reference, indicators, depth, premium, topPremium, availability,
    lastSwap, unitBTC, unitUSD });
})();
