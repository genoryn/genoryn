/* genoryn.io/exchange and /swap: the live offer board, market price and Quick Swap, read from the node's /v1/swap API. */
(function () {
  var PER = 30, latest = true, showOffline = false, page = { sell: 0, buy: 0 }, data = { offers: [], pending: [], market: {}, recent: [], btc: 0, now: 0 };
  var $ = function (id) { return document.getElementById(id); };
  var e = function (s) { return gk.esc(s); };
  // The order book and Quick Swap share this file. Only the book loads the
  // precise unit-price formatters, and totals always use the original satoshis.
  var sat = function (p) { return window.GKBook ? GKBook.unitBTC(p) : GKValue.btc(p); };
  var usd = function (p) { return window.GKBook ? GKBook.unitUSD(p, data.btc) : data.btc > 0 && p != null ? GKValue.usd(p * data.btc / 1e8) : ""; };
  var quote = function (p) { return [usd(p), sat(p)].filter(Boolean).join(" · "); };
  var gnr = function (v) { return GKI18N.num(v / 1e8, { maximumFractionDigits: 8 }); };
  var gnr2 = function (v) { return GKI18N.num(v / 1e8, { maximumFractionDigits: 2 }); };
  var btc = function (v) { return GKI18N.num(v / 1e8, { minimumFractionDigits: 4, maximumFractionDigits: 8 }); };
  var ago = function (s) { return s >= 3600 ? T("{n} h", { n: Math.floor(s / 3600) }) : T("{n} min", { n: Math.max(1, Math.floor(s / 60)) }); };
  var price = function (o) { return o.sats / (o.gnr / 1e8); };
  var explorer = GKI18N.path("/explorer");

  var dollars = function (sats) { return data.btc > 0 ? GKValue.usd(sats * data.btc / 1e8) : ""; };
  var left = function (s) {
    var d = s / 86400;
    return s < 3600 ? T("{n} min", { n: Math.max(1, Math.floor(s / 60)) }) : s < 172800 ? T("{n} h", { n: Math.floor(s / 3600) })
      : d < 60 ? Tn(Math.floor(d), "{n} day", "{n} days") : d < 365 ? Tn(Math.floor(d / 30.44), "{n} month", "{n} months") : T("1 year");
  };
  var cell = function (main, sub) { return "<b>" + main + "</b>" + (sub ? "<em>" + sub + "</em>" : ""); };
  var offersN = function (n) { return Tn(n, "{n} offer", "{n} offers"); };
  // The market price, once completed swaps set one (the board's `priced` swaps).
  var mprice = function () { var m = data.market || {}; return m.price != null && Number(m.priced) >= 1 ? Number(m.price) : null; };
  // An offer's distance from the market price, and a mark when it is more than 25 % away.
  function vsMarket(p, high) {
    if (!data.ref) return "";
    var d = (p / data.ref.price - 1) * 100;
    return "<span class=\"mk-vs\">" + (d >= 0 ? "+" : "") + e(GKI18N.num(d, { minimumFractionDigits: 1, maximumFractionDigits: 1 })) + " %</span>" +
      (Math.abs(d) > 25 ? "<i class=\"" + (high ? "mk-premium" : "mk-far") + "\" title=\"" + e(T("More than 25 % from the market price: Quick Swap never takes it, and it is not counted as ready to swap")) + "\">" + e(high ? T("≥2× market price") : T("far from market")) + "</i>" : "");
  }

  // An offer's code: the first 12 hex digits of its id, in groups. It only finds the offer;
  // taking it is done in the wallet, with every check a take always has.
  function code(id) { var h = String(id || "").slice(0, 12).toUpperCase(); return "GNR-" + h.slice(0, 4) + "-" + h.slice(4, 8) + "-" + h.slice(8, 12); }
  function hexOf(t) {
    var x = String(t || "").trim().split(/[=\/#]/).pop().replace(/^gnr-/i, "").replace(/-/g, "").toLowerCase();
    return /^[0-9a-f]{12,32}$/.test(x) ? x : null;
  }
  function codeBtn(o) { return "<button type=\"button\" class=\"mk-code\" data-code=\"" + e(String(o.id).toLowerCase().replace(/[^0-9a-f]/g, "").slice(0, 32)) + "\" title=\"" + e(T("Copy this offer's code to share it")) + "\">" + e(code(o.id)) + "</button>"; }
  var found = null;
  function show(hex, list, running) {
    var host = $("mkFound"); if (!host) return;
    found = hex;
    document.querySelectorAll(".mk-table tr.mk-hit").forEach(function (r) { r.classList.remove("mk-hit"); });
    var o = list[0];
    if (list.length > 1) {
      host.innerHTML = "<div class=\"glass mk-found\"><h3>" + e(T("Several offers have this code")) + "</h3><p class=\"muted\">" + e(T("More than one offer matches. Someone may be copying a code: take an offer only from a link with its whole id, or compare amount and price with what its maker told you.")) + "</p>" +
        list.map(function (x) { return "<div class=\"row\"><span>" + e(String(x.id)) + "</span><b>" + e((x.side === "sell_gnr" ? T("Sells {gnr} GNR", { gnr: gnr(x.gnr) }) : T("Buys {gnr} GNR", { gnr: gnr(x.gnr) })) + " · " + quote(price(x))) + "</b></div>"; }).join("") + "</div>";
      return;
    }
    if (!o) {
      host.innerHTML = "<div class=\"glass mk-found\"><h3>" + e(T("Not on the board")) + "</h3><p class=\"muted\">" + e(running ? T("A swap of this offer is already running: someone took it.") : T("No offer on the board has this code. It may have been taken, cancelled or expired, or the code is mistyped.")) + "</p></div>";
      return;
    }
    var sell = o.side === "sell_gnr", p = price(o), mp = data.ref && data.ref.price, d = mp ? (p / mp - 1) * 100 : null;
    var row = function (k, v) { return "<div class=\"row\"><span>" + e(k) + "</span><b>" + v + "</b></div>"; };
    host.innerHTML = "<div class=\"glass mk-found\"><h3>" + e(sell ? T("Sells {gnr} GNR", { gnr: gnr(o.gnr) }) : T("Buys {gnr} GNR", { gnr: gnr(o.gnr) })) + "</h3>" +
      row(T("Code"), e(code(o.id))) +
      row(sell ? T("For") : T("Pays"), e([dollars(o.sats), btc(o.sats) + " BTC"].filter(Boolean).join(" · "))) +
      row(T("Price per GNR"), e(quote(p)) + (data.ref ? " · " + vsMarket(p, GKBook.premium(o, data.ref)) : "")) +
      row(T("Backing"), e(sell ? T("its GNR is proven") : T("its bitcoin is deposited"))) +
      row(T("Maker"), e(o.online === false ? T("offline") : T("online"))) +
      (d != null && Math.abs(d) > 25 ? "<p class=\"warn\">" + e(T("This price is more than 25 % from the market price. Check it before you take the offer.")) + "</p>" : "") +
      "<p class=\"muted\">" + e(T("To take it, open the wallet: Market, Find an offer by its code, and paste the code. The wallet asks for your password and shows every rule again before anything is locked or paid.")) + "</p></div>";
    var r = document.querySelector(".mk-table tr[data-id=\"" + String(o.id).replace(/[^0-9a-f]/g, "") + "\"]");
    if (r) r.classList.add("mk-hit");
  }
  function find(t) {
    var hex = hexOf(t);
    if (!hex) { var host = $("mkFound"); if (host) host.innerHTML = "<div class=\"glass mk-found\"><p class=\"muted\">" + e(T("That is not an offer code: it looks like GNR-7F3A-92D0-11BC")) + "</p></div>"; return; }
    var box = $("mkFindIn");
    if (box && !box.value) box.value = code(hex);
    var hits = (data.offers || []).filter(function (o) { return String(o.id).indexOf(hex) === 0; });
    if (hits.length) return show(hex, hits, false);
    gk.api("/v1/swap/offer/" + encodeURIComponent(hex)).then(function (r) { show(hex, [], !!(r && r.in_progress)); }).catch(function () { show(hex, [], false); });
  }

  function rows(list, kind, when) {
    var big = Math.max.apply(null, list.map(function (o) { return o.gnr; }).concat([1]));
    return list.map(function (o) {
      var p = price(o), off = o.online === false, w = Math.max(2, Math.round(o.gnr / big * 100));
      var high = kind !== "pend" && GKBook.premium(o, data.ref);
      var unitUSD = usd(p), totalUSD = dollars(o.sats), totalBTC = e(btc(o.sats) + " BTC");
      var quick = o.auto ? "<span class=\"mk-qtag\" title=\"" + e(T("Quick Swap: anyone can swap any part of it, in one click")) + "\">Quick</span>" : "";
      var deposit = o.deposited ? "<i class=\"mk-ok\" title=\"" + e(T("The buyer's bitcoin is deposited: the board found it on the Bitcoin chain, and the buyer's wallet pays the swap by itself")) + "\">✓</i>" : "";
      var unit = "<div class=\"mk-quote-line\"><b>" + e(unitUSD || sat(p)) + "</b>" + quick + (kind === "pend" ? "" : vsMarket(p, high)) + "</div>" +
        (unitUSD ? "<em>" + e(sat(p)) + "</em>" : "");
      return "<tr class=\"" + (off ? "mk-off" : "") + (high ? " mk-expensive" : "") + (found && String(o.id).indexOf(found) === 0 ? " mk-hit" : "") + "\" data-id=\"" + e(String(o.id).replace(/[^0-9a-f]/g, "")) + "\" style=\"--depth:" + w + "%\">" +
        "<td class=\"mk-px\"><div class=\"mk-pxw\"><span class=\"mk-live" + (off ? " off" : "") + "\" title=\"" + e(off ? T("Maker offline: it cannot be taken until the maker's wallet is back") : T("Maker online: the swap starts within seconds")) + "\"></span><div>" + unit + (kind === "pend" ? "" : codeBtn(o)) + "</div></div></td>" +
        "<td class=\"num\">" + cell(gnr(o.gnr) + (o.backed ? "<i class=\"mk-ok\" title=\"" + e(T("The seller's GNR is set aside and proven to the board")) + "\">✓</i>" : ""), kind === "pend" ? e(o.funded ? T("bitcoin paid") : T("taken, not paid yet")) : "") + "</td>" +
        "<td class=\"num mk-total\">" + (totalUSD ? cell(e(totalUSD), totalBTC + deposit) : cell(totalBTC + deposit, "")) + "</td>" +
        "<td class=\"num\">" + e(when(o)) + "</td></tr>";
    }).join("");
  }

  // Use atomic units across all pages. The desktop wallet does its own
  // eligibility and price checks before it can authorize any swap.
  function bookTotal(kind, list) {
    var el = $(kind === "sell" ? "mkSellAll" : "mkBuyAll");
    if (!el) return;
    var counts = new Map(), g = 0n, b = 0n, n = 0;
    data.offers.forEach(function (o) { counts.set(o.id, (counts.get(o.id) || 0) + 1); });
    list.forEach(function (o) {
      if (!o.id || counts.get(o.id) !== 1 || o.online !== true ||
          !(o.expires > Number(data.now) + 900) ||
          !Number.isSafeInteger(o.gnr) || o.gnr <= 0 || !Number.isSafeInteger(o.sats) || o.sats < 10000) return;
      g += BigInt(o.gnr); b += BigInt(o.sats); n++;
    });
    function units(v) {
      var fraction = String(v % 100000000n).padStart(8, "0").replace(/0+$/, "");
      return String(v / 100000000n) + (fraction ? "." + fraction : "");
    }
    var amount = units(g) + " GNR", bitcoin = units(b) + " BTC";
    el.textContent = n ? (kind === "sell" ? bitcoin + " → " + amount : amount + " → " + bitcoin) : T("none yet");
  }

  function table(kind, list, recent) {
    var side = kind === "sell" ? "sell_gnr" : "buy_gnr";
    var state = GKBook.availability(data.loaded, list, data.pending, side, data.market, data.ref);
    if (kind === "sell") {
      $("mkAsk").classList.toggle("mk-supply", state === "scarce");
      if (state === "scarce") $("mkAsk").textContent = T("No GNR for sale");
    }
    var sell = kind === "sell";
    $(sell ? "mkAskPremium" : "mkBidPremium").textContent =
      data.loaded && GKBook.topPremium(list, side, sell ? data.market.best_ask : data.market.best_bid, data.ref)
        ? T("≥2× market price") : "";
    bookTotal(kind, list);
    var visible = GKBook.view(list, recent, undefined, showOffline), pages = Math.max(1, Math.ceil(visible.length / PER));
    page[kind] = Math.min(page[kind], pages - 1);
    var shown = visible.slice(page[kind] * PER, (page[kind] + 1) * PER);
    var g = list.reduce(function (s, o) { return s + o.gnr; }, 0), b = list.reduce(function (s, o) { return s + o.sats; }, 0);
    var on = list.filter(function (o) { return o.online !== false; }).length;
    // Sell offers: the GNR on offer and its worth at the market price; what is asked for it is
    // named as such. Buy offers: the bitcoin on deposit.
    var mp = mprice(), worth = mp ? dollars(g / 1e8 * mp) : "";
    var sums = kind === "sell"
      ? gnr2(g) + " GNR" + (worth ? " · <b>≈ " + worth + "</b> " + e(T("at the market price")) : "") + " · " + e(T("asked: {btc} BTC", { btc: btc(b) }))
      : btc(b) + " BTC" + (dollars(b) ? " · <b>≈ " + dollars(b) + "</b>" : "") + " " + e(T("on deposit")) + " · " + e(T("for {gnr} GNR", { gnr: gnr2(g) }));
    $(kind === "sell" ? "mkSellN" : "mkBuyN").innerHTML = list.length
      ? e(T("{n} online", { n: on })) + (list.length > on ? " · " + e(T("{n} offline", { n: list.length - on })) : "") + "<br>" + sums
      : state === "unavailable" ? "—" : e(T("none yet"));
    var empty = state === "unavailable" ? e(T("Order book unavailable")) :
      state === "offline" ? e(T("Only offline offers")) :
      state === "pending" ? e(T("Swaps in progress · no open offers")) :
      state === "scarce" ? '<span class="mk-scarcity">' + e(T("No GNR for sale")) + '</span> ' +
        e(T("Market price")) + " · " + e(usd(data.ref.price) || sat(data.ref.price)) :
      e(kind === "sell" ? T("No sell offers yet. Publish one in the wallet's Exchange tab.") : T("No buy offers yet. Publish one in the wallet's Exchange tab."));
    $(kind === "sell" ? "mkSell" : "mkBuy").innerHTML = shown.length
      ? rows(shown, kind, function (o) { return left(Math.max(0, o.expires - data.now)); })
      : "<tr><td colspan=\"4\" class=\"muted mk-empty\">" + empty + "</td></tr>";
    var pg = $(kind === "sell" ? "mkSellP" : "mkBuyP");
    pg.innerHTML = pages > 1
      ? "<button class=\"btn\" data-mk=\"" + kind + "\" data-d=\"-1\"" + (page[kind] ? "" : " disabled") + ">‹</button><span>" + (page[kind] + 1) + " / " + pages + "</span><button class=\"btn\" data-mk=\"" + kind + "\" data-d=\"1\"" + (page[kind] < pages - 1 ? "" : " disabled") + ">›</button>"
      : "";
  }

  function render() {
    if (!$("mkSell")) return;
    var m = data.market || {}, np = Number(m.priced) || 0;
    var how = m.status === "verified" ? Tn(np, "median of {n} verified swap", "median of {n} verified swaps") : m.status === "forming" ? T("forming") + ": " + Tn(np, "average of {n} swap", "average of {n} swaps") : Tn(np, "average of {n} swap", "average of {n} swaps");
    var extra = (m.change_24h != null ? " · " + T("24 h: {pct} %", { pct: (m.change_24h > 0 ? "+" : "") + GKI18N.num(m.change_24h, { maximumFractionDigits: 1 }) }) : "") +
      (m.freshness_secs != null ? " · " + T("newest verified swap {t} ago", { t: ago(m.freshness_secs) }) : "");
    var signal = GKBook.indicators(data.snapshot);
    if (signal) {
      how = T("Reference price");
      if (signal.recent) how += " · " + T("Recent median") + " " + (usd(signal.recent) || sat(signal.recent));
      if (signal.held) how += " · " + T("Reference held · low confidence and no qualifying two-sided book");
      extra = "";
    }
    $("mkPriceL").textContent = !data.snapshot ? T("price unavailable") : m.price != null ? how + (m.volatile ? " · " + T("catching up with recent swaps") : "") + extra : T("after the first completed swap");
    if ($("mkDepthChart")) gk.depthChart($("mkDepthChart"), data.offers, mprice(), sat);
    // Dollars first at today's BTC price, the offer's own price in bitcoin under it.
    $("mkAsk").textContent = m.best_ask != null ? usd(m.best_ask) || sat(m.best_ask) : "—"; $("mkAskU").textContent = m.best_ask != null && usd(m.best_ask) ? sat(m.best_ask) : "";
    $("mkAskN").textContent = m.asks ? "(" + m.asks + ")" : "";
    $("mkBid").textContent = m.best_bid != null ? usd(m.best_bid) || sat(m.best_bid) : "—"; $("mkBidU").textContent = m.best_bid != null && usd(m.best_bid) ? sat(m.best_bid) : "";
    $("mkBidN").textContent = m.bids ? "(" + m.bids + ")" : "";
    $("mkVol").textContent = Tn(m.trades || 0, "{n} swap", "{n} swaps");
    $("mkVolU").textContent = gnr(m.volume_gnr || 0) + " GNR · " + T("{n} running", { n: m.pending || 0 });
    var asks = data.offers.filter(function (o) { return o.side === "sell_gnr"; });
    var bids = data.offers.filter(function (o) { return o.side === "buy_gnr"; });
    var visible = function (o) { return showOffline || o.online !== false; };
    var dated = GKBook.dated(asks.filter(visible)) && GKBook.dated(bids.filter(visible)), recent = latest && dated;
    var offline = data.offers.filter(function (o) { return o.online === false; }).length;
    var scope = $("mkScope"), buttons = scope.querySelectorAll("button");
    scope.hidden = false;
    scope.setAttribute("aria-label", T("Open offers"));
    buttons[0].textContent = T("Latest 30 per side");
    buttons[0].disabled = !dated;
    buttons[0].setAttribute("aria-pressed", String(recent));
    buttons[1].textContent = T("All offers");
    buttons[1].setAttribute("aria-pressed", String(!recent));
    $("mkOffline").textContent = T("Show offline offers") + " · " + GKI18N.num(offline);
    $("mkOffline").setAttribute("aria-pressed", String(showOffline));
    $("mkOffline").disabled = !showOffline && !offline;
    scope.querySelector("span").textContent = T("Lowest price first");
    $("mkAvailable").hidden = !(data.loaded && m.best_ask && m.best_bid && asks.some(function (o) { return o.online; }) && bids.some(function (o) { return o.online; }));
    table("sell", asks, recent); table("buy", bids, recent);
    // A swap runs once its bitcoin is paid; an offer that was only taken may never be.
    var paid = data.pending.filter(function (o) { return o.funded; }), wait = data.pending.length - paid.length;
    var pb = paid.reduce(function (s, o) { return s + o.sats; }, 0);
    $("mkPendN").innerHTML = (paid.length ? e(T("{n} paid and running", { n: paid.length })) + " · " + btc(pb) + " BTC" + (dollars(pb) ? " · <b>≈ " + dollars(pb) + "</b>" : "") : e(T("none paid right now"))) +
      (wait ? "<br>" + e(T("{n} taken, not paid yet", { n: wait })) : "");
    $("mkPend").innerHTML = data.pending.length
      ? rows(data.pending, "pend", function (o) { return T("{t} ago", { t: left(Math.max(0, data.now - (o.since || data.now))) }); })
      : "<tr><td colspan=\"4\" class=\"muted mk-empty\">" + e(T("No swap running right now.")) + "</td></tr>";
    var all = data.recent;
    $("mkRecentN").textContent = all.length ? "· " + all.length : "";
    $("mkRecent").innerHTML = all.length ? all.map(card).join("") : "<p class=\"muted\">" + e(T("No completed swaps yet.")) + "</p>";
    history();
    totals();
  }
  // What the board holds. Every offer on it has its coins behind it, so these are sums of
  // coins that exist. "For sale" is GNR its sellers have proven: the amount, its share of all
  // GNR issued, and its worth at the market price (what the sellers ask for it is another
  // figure, and is named as such). "Wanted" is bitcoin the board found at its buyers'
  // deposits. Swaps running and swaps done are counted by the bitcoin paid in them.
  function totals() {
    if (!$("mktBtc")) return;
    var sum = function (l, k) { return l.reduce(function (a, o) { return a + Number(o[k] || 0); }, 0); };
    var put = function (id, l, none) {
      var s = sum(l, "sats"), g = sum(l, "gnr");
      $(id).textContent = l.length ? (dollars(s) || btc(s) + " BTC") : "—";
      $(id + "N").textContent = l.length ? gnr(g) + " GNR · " + btc(s) + " BTC · " + Tn(l.length, "{n} swap", "{n} swaps") : none;
    };
    $("mktBtc").textContent = data.btc > 0 ? GKValue.usd(data.btc) : "—";
    $("mktBtcN").textContent = data.btc > 0 ? T("per bitcoin") : T("the price could not be read");
    var sells = data.offers.filter(function (o) { return o.side === "sell_gnr"; }), buys = data.offers.filter(function (o) { return o.side === "buy_gnr"; });
    var g = data.forSale != null ? data.forSale : sum(sells, "gnr"), asked = sum(sells, "sats"), mp = mprice();
    $("mktSell").textContent = sells.length ? gnr2(g) + " GNR" : "—";
    $("mktSellN").textContent = sells.length ? [
      data.issued > 0 ? T("{pct} % of all GNR issued", { pct: GKI18N.num(g / data.issued * 100, { maximumFractionDigits: 2 }) }) : "",
      mp ? T("worth {value} at the market price", { value: dollars(g / 1e8 * mp) || btc(g / 1e8 * mp) + " BTC" }) : "",
      T("its sellers ask {btc} BTC in all", { btc: btc(asked) }),
      Tn(sells.length, "{n} sell offer", "{n} sell offers")
    ].filter(Boolean).join(" · ") : T("no sell offers");
    var w = data.wanted != null ? data.wanted : sum(buys, "sats");
    $("mktBuy").textContent = buys.length ? btc(w) + " BTC" : "—";
    $("mktBuyN").textContent = buys.length ? [
      dollars(w) ? "≈ " + dollars(w) : "",
      T("on deposit, found on the Bitcoin chain"),
      T("for {gnr} GNR", { gnr: gnr2(sum(buys, "gnr")) }),
      Tn(buys.length, "{n} buy offer", "{n} buy offers")
    ].filter(Boolean).join(" · ") : T("no buy offers");
    var paidNow = data.pending.filter(function (o) { return o.funded; }), waiting = data.pending.length - paidNow.length;
    put("mktProg", paidNow, waiting ? "" : T("none right now"));
    if (waiting) $("mktProgN").textContent += (paidNow.length ? " · " : "") + T("{n} taken, not paid yet", { n: waiting });
    put("mktDone", data.recent, T("no swaps yet"));
    depth();
  }
  // How much can be swapped near the market price: GNR offered and bitcoin bid within 2, 5,
  // 10 and 20 % of it, by makers online now (the depth trackers judge a market by).
  function depth() {
    var host = $("mktDepth"), mp = mprice();
    if (!host) return;
    if (!mp) { host.innerHTML = ""; return; }
    var on = data.offers.filter(function (o) { return o.online !== false; });
    var within = function (side, pct) { return on.filter(function (o) { return o.side === side && Math.abs(price(o) / mp - 1) <= pct / 100; }); };
    host.innerHTML = "<em>" + e(T("Near the market price (online offers: GNR for sale · bitcoin bid)")) + "</em>" + [2, 5, 10, 20].map(function (p) {
      var a = within("sell_gnr", p), b = within("buy_gnr", p);
      return "<span><b>±" + p + " %</b>" + gnr(a.reduce(function (s, o) { return s + o.gnr; }, 0)) + " GNR · " + btc(b.reduce(function (s, o) { return s + o.sats; }, 0)) + " BTC</span>";
    }).join("");
  }
  // Price history: one point per completed swap, oldest first.
  var charts = {};
  function draw(id, series, opts) {
    var host = $(id);
    if (!host || !window.GKCharts) return;
    if (charts[id]) charts[id].update(series, opts); else charts[id] = GKCharts.chart(host, series, opts);
  }
  function history() {
    if (!window.GKCharts || !$("mkChartPrice")) return;
    var at = function (x) { return (x.claim && x.claim.time) || x.at; };
    var all = data.recent.slice().sort(function (a, b) { return at(a) - at(b); });
    var pick = function (f) { return all.map(function (x) { return { t: at(x), v: f(x), h: x.claim ? x.claim.height : null }; }); };
    // In dollars at today's BTC price when it is known (the same curve, scaled), the price in
    // bitcoin in the tip.
    var k = data.btc > 0 ? data.btc / 1e8 : 1;
    var pxFmt = function (v, axis) { return data.btc > 0 ? (axis ? GKValue.usd(v) : quote(v / k)) : axis ? GKCharts.fmtNum(v) + " sat" : sat(v); };
    draw("mkChartPrice", pick(function (x) { return (Number(x.price) || 0) * k; }), { kind: "area", straight: true, points: true, fmt: pxFmt,
      label: data.btc > 0 ? T("Price per GNR of every completed swap, in dollars at today's BTC price") : T("Price per GNR of every completed swap"), height: 230 });
    draw("mkChartVol", pick(function (x) { return Number(x.gnr || 0) / 1e8; }), { kind: "bars", fmt: function (v, axis) { return axis ? GKCharts.fmtNum(v) : gnr(v * 1e8) + " GNR"; }, label: T("GNR traded in each swap"), height: 230 });
    draw("mkChartBtc", pick(function (x) { return Number(x.sats || 0); }), { kind: "bars", fmt: function (v, axis) { return axis ? GKCharts.fmtNum(v) + " sat" : btc(v) + " BTC" + (dollars(v) ? " · ≈ " + dollars(v) : ""); }, label: T("Bitcoin paid in each swap"), height: 200 });
    var last = GKBook.lastSwap(all);
    $("mkHistLast").textContent = last ? T("last {price}", { price: quote(last.price) }) : T("no swaps yet");
    $("mkHistVol").textContent = all.length ? gnr(all.reduce(function (a, x) { return a + Number(x.gnr || 0); }, 0)) + " GNR" : "—";
    $("mkHistBtc").textContent = all.length ? btc(all.reduce(function (a, x) { return a + Number(x.sats || 0); }, 0)) + " BTC" : "—";
  }
  function hashrate() {
    if (!window.GKCharts || !$("mkChartRate")) return;
    gk.api("/v1/stats?range=7d").then(function (s) {
      draw("mkChartRate", (s.points || []).map(function (p) { return { t: p.t, v: p.hashrate, h: p.h }; }), { kind: "area", fmt: GKCharts.fmtRate, label: T("Network hashrate, last 7 days"), height: 200 });
      $("mkHistRate").textContent = gk.rate((s.summary || {}).hashrate);
    }).catch(function () {});
  }
  var short = function (h) { return h ? h.slice(0, 10) + "…" + h.slice(-8) : "—"; };
  var when = function (t) {
    if (!t) return "—";
    try { return new Date(t * 1000).toLocaleString(GKI18N.lang, { day: "numeric", month: "short", year: "numeric", hour: "2-digit", minute: "2-digit", timeZoneName: "short" }); }
    catch (x) { return new Date(t * 1000).toISOString().slice(0, 16).replace("T", " ") + " UTC"; }
  };
  function card(t) {
    var c = t.claim, conf = Number(t.confirmations || 0);
    var hash = function (label, v) {
      return "<div class=\"mk-sw-h\"><span>" + e(label) + "</span><code title=\"" + e(v) + "\">" + e(short(v)) + "</code>" +
        "<button type=\"button\" class=\"mk-copy\" data-copy=\"" + e(v) + "\" aria-label=\"" + e(T("Copy {what}", { what: label })) + "\">" + e(T("Copy")) + "</button></div>";
    };
    var step = function (on, label, sub) {
      return "<li class=\"" + (on ? "on" : "") + "\"><i aria-hidden=\"true\"></i><b>" + e(label) + "</b><span>" + e(sub) + "</span></li>";
    };
    var h = GKI18N.num(Number(c ? c.height : 0));
    var usdPrice = usd(t.price), unit = usdPrice || sat(t.price);
    var label = e(T("{price} per GNR", { price: unit })).replace(e(unit), function (v) { return "<b>" + v + "</b>"; });
    var totalUSD = dollars(t.sats);
    return "<article class=\"glass mk-sw\">" +
      "<header class=\"mk-sw-top\">" +
        "<div class=\"mk-sw-price\">" + label + (usdPrice ? " <span>" + e(sat(t.price)) + (gk.old(c ? c.time : t.at) ? " · " + e(T("dollars at today's BTC price")) : "") + "</span>" : "") + "</div>" +
        "<span class=\"mk-sw-badge" + (c ? "" : " wait") + "\">" + e(c ? T("Completed") : T("Reported")) + "</span>" +
      "</header>" +
      "<div class=\"mk-sw-details\">" +
        "<div class=\"mk-sw-amt\"><span class=\"mk-sw-coin\">" + GKValue.coin("gnr") + "<b>" + gnr(t.gnr) + "</b><em>GNR</em></span>" +
        "<span class=\"mk-sw-arrow\" aria-hidden=\"true\">⇄</span>" +
        "<span class=\"mk-sw-coin\">" + GKValue.coin("btc") + "<b>" + btc(t.sats) + "</b><em>BTC</em></span>" +
        (totalUSD ? "<span class=\"mk-sw-usd\">≈ " + e(totalUSD) + "</span>" : "") + "</div>" +
        "<span class=\"mk-sw-when\">" + e(c ? when(c.time) + " · " + T("{t} ago", { t: ago(Math.max(0, data.now - c.time)) }) : T("{t} ago", { t: ago(Math.max(0, data.now - t.at)) })) + "</span></div>" +
      "<ol class=\"mk-sw-steps\">" +
        step(true, T("GNR locked"), T("for the buyer only")) +
        step(!!c, T("Bitcoin paid"), T("into the bitcoin contract")) +
        step(!!c, T("Secret revealed"), T("the seller took the bitcoin")) +
        step(!!c, T("GNR claimed"), c ? T("block #{h}", { h: h }) : T("waiting")) +
      "</ol>" +
      (c ? "<div class=\"mk-sw-links\"><a href=\"" + explorer + "#/tx/" + e(c.txid) + "\">" + e(T("GNR claim {tx}", { tx: short(c.txid) })) + " ↗</a>" +
        "<a href=\"" + explorer + "#/block/" + Number(c.height) + "\">" + e(T("Block #{h}", { h: h })) + " · " + e(Tn(conf, "{n} confirmation", "{n} confirmations", { n: GKI18N.num(conf) })) + "</a></div>" : "") +
      "<details class=\"mk-sw-more\"><summary>" + e(T("What the blockchain proves")) + "</summary>" +
        hash(T("Hash lock (SHA-256)"), t.hash) +
        (c ? hash(T("Secret revealed"), c.secret) : "") +
        (c ? "<p>" + e(T("The secret hashes to the lock, and the same secret unlocked the bitcoin side. The GNR could only have been refunded to the seller from block #{h}; it was claimed before that.", { h: GKI18N.num(Number(c.refund_height)) })) + "</p>" : "<p>" + e(T("Counted once its claim is on chain.")) + "</p>") +
      "</details></article>";
  }
  // Quick Swap: what the board can swap right now, and what an amount would get. The plan is
  // the wallet's own (best price first, whole offers where they fit, at most three parts).
  var qx = { side: "buy", unit: "usd" };
  var MIN_PART_SATS = 10000, MIN_PART_GNR = 3 * 2560;
  function quickAll(buying) {
    return data.offers.filter(function (o) {
      return o.auto && o.online !== false && o.side === (buying ? "sell_gnr" : "buy_gnr") && (buying ? o.backed : o.deposited);
    });
  }
  // The wallet's price guard (1.0.48): no part more than 20 % from the market price, 10 %
  // while the price is forming or the market is thin; without a market price, the best
  // Quick Swap offer is the measure.
  function guardPct() {
    var m = data.market || {};
    return m.status === "verified" && m.depth !== "thin" ? 20 : 10;
  }
  function guardLimit(buying, list) {
    var ref = mprice();
    if (ref == null) {
      var ps = list.map(price);
      if (!ps.length) return null;
      ref = buying ? Math.min.apply(null, ps) : Math.max.apply(null, ps);
    }
    return ref * (1 + (buying ? 1 : -1) * guardPct() / 100);
  }
  function quickOffers(buying) {
    var all = quickAll(buying), lim = guardLimit(buying, all);
    return all.filter(function (o) { return lim == null || (buying ? price(o) <= lim * (1 + 1e-9) : price(o) >= lim * (1 - 1e-9)); });
  }
  // Bitcoin for g GNR of an offer at its price, rounded for its maker (BigInt: no overflow).
  function partSats(o, g) {
    if (g <= 0 || g > o.gnr) return null;
    if (g === o.gnr) return o.sats;
    var n = BigInt(Math.round(g)) * BigInt(o.sats), d = BigInt(o.gnr);
    return Number(o.side === "sell_gnr" ? (n + d - 1n) / d : n / d);
  }
  function plan(buying, want, inSats) {
    var v = quickOffers(buying).slice().sort(function (a, b) {
      return (buying ? price(a) - price(b) : price(b) - price(a)) || b.gnr - a.gnr;
    });
    var left = want, parts = [];
    for (var i = 0; i < v.length && parts.length < 3 && left > 0; i++) {
      var o = v[i], g;
      if (!inSats) g = Math.min(left, o.gnr);
      else if (left >= o.sats) g = o.gnr;
      else { g = Math.floor(left * o.gnr / o.sats); while (g > 0 && partSats(o, g) > left) g--; }
      var s = partSats(o, g);
      if (s == null) continue;
      var whole = g === o.gnr;
      if (!whole && (g < Math.max((o.auto && o.auto.min) || 0, MIN_PART_GNR) || s < MIN_PART_SATS)) continue;
      left -= inSats ? Math.min(s, left) : g;
      parts.push({ gnr: g, sats: s });
    }
    return parts;
  }
  function quick() {
    if (!$("qxSell")) return;
    var k = data.quick || null;
    // What Quick Swap takes: the online Quick Swap offers within the price guard.
    var side = function (buying) {
      var v = quickOffers(buying), all = quickAll(buying), ps = v.map(price);
      return {
        offers: v.length, far: all.length - v.length,
        gnr: v.reduce(function (a, o) { return a + o.gnr; }, 0), sats: v.reduce(function (a, o) { return a + o.sats; }, 0),
        best: ps.length ? (buying ? Math.min.apply(null, ps) : Math.max.apply(null, ps)) : null
      };
    };
    var s = side(true), b = side(false), n = s.offers + b.offers, far = s.far + b.far;
    var left = function (x) { return x.far ? " · " + Tn(x.far, "{n} far from the market, left out", "{n} far from the market, left out") : ""; };
    $("qxLiveBox").classList.toggle("off", !n);
    var now = new Date().toLocaleTimeString(GKI18N.lang, { hour: "2-digit", minute: "2-digit", second: "2-digit" });
    var paused = (data.market || {}).volatile;
    $("qxLive").textContent = !k ? T("Quick Swap starts with wallet 1.0.46") : paused ? T("Paused: the price is catching up with recent swaps") : n ? Tn(n, "{n} offer online, updated {time}", "{n} offers online, updated {time}", { time: now }) : far ? T("Nothing near the market price right now") : T("No Quick Swap offer online right now");
    tween($("qxSell"), s.offers ? gnr(s.gnr) + " GNR" : "—");
    $("qxSellN").textContent = (s.offers ? T("from {price} per GNR", { price: sat(s.best) + (usd(s.best) ? " · " + usd(s.best) : "") }) + " · " + offersN(s.offers) : T("no sell offer online")) + left(s);
    tween($("qxBuy"), b.offers ? (dollars(b.sats) || btc(b.sats) + " BTC") : "—");
    $("qxBuyN").textContent = (b.offers ? btc(b.sats) + " BTC · " + T("up to {price} per GNR", { price: sat(b.best) }) + " · " + offersN(b.offers) : T("no buy offer online")) + left(b);
    tween($("qxRun"), k ? String(Number(k.parts_in_progress || 0)) : "—");
    qcalc();
  }
  // A typed amount, in the page language's own way of writing decimals ("1,000.5" or "1.000,5").
  var decimalComma = GKI18N.num(1.5).indexOf(",") >= 0;
  function amount(s) {
    s = String(s).replace(/[\s\u00a0\u202f']/g, "");
    s = decimalComma ? s.replace(/\./g, "").replace(",", ".") : s.replace(/,/g, "");
    return Number(s);
  }
  // Numbers that change glow once.
  function tween(el, text) {
    if (el.textContent === text) return;
    el.textContent = text;
    el.classList.remove("qx-bump"); void el.offsetWidth; el.classList.add("qx-bump");
  }
  function qcalc() {
    if (!$("qxAmt")) return;
    var buy = qx.side === "buy", raw = amount($("qxAmt").value);
    var gUnit = qx.unit === "gnr";
    $("qxInL").textContent = gUnit ? (buy ? T("You get") : T("You sell")) : (buy ? T("You pay") : T("You receive"));
    $("qxOutL").textContent = gUnit ? (buy ? T("You would pay about") : T("You would receive about")) : (buy ? T("You would get about") : T("You would sell about"));
    $("qxAmt").placeholder = qx.unit === "usd" ? "100" : qx.unit === "btc" ? "0.001" : "100";
    if (!(raw > 0)) { $("qxOut").textContent = "—"; $("qxOutN").textContent = T("Type an amount to see what the board gives for it now."); return; }
    var want = gUnit ? Math.round(raw * 1e8) : qx.unit === "btc" ? Math.round(raw * 1e8) : data.btc > 0 ? Math.round(raw / data.btc * 1e8) : 0;
    if (!want) { $("qxOut").textContent = "—"; $("qxOutN").textContent = T("The bitcoin price could not be read; use BTC or GNR."); return; }
    var p = plan(buy, want, !gUnit);
    var g = p.reduce(function (a, x) { return a + x.gnr; }, 0), s = p.reduce(function (a, x) { return a + x.sats; }, 0);
    if (!p.length) {
      $("qxOut").textContent = "—";
      $("qxOutN").textContent = quickOffers(buy).length ? T("That is less than the smallest part of the offers online (at least 10,000 sat).")
        : quickAll(buy).length ? T("Every Quick Swap offer online is further from the market price than Quick Swap goes ({pct} %). It can still be taken on the board, one offer at a time.", { pct: guardPct() })
        : T("No Quick Swap offer is online on this side right now.");
      return;
    }
    $("qxOut").textContent = gUnit ? btc(s) + " BTC" : gnr(g) + " GNR";
    var short = gUnit ? g < want : s + MIN_PART_SATS < want;
    $("qxOutN").textContent = T("{price} per GNR on average", { price: sat(s / (g / 1e8)) }) + (dollars(s) ? " · ≈ " + dollars(s) : "") + " · " + Tn(p.length, "{n} part", "{n} parts") +
      (short ? " · " + T("the board has less than that right now") : "") + ". " + T("Plus the bitcoin network fee.") + " " +
      T("No part is more than {pct} % from the market price.", { pct: guardPct() });
  }
  document.addEventListener("click", function (ev) {
    var t = ev.target.closest ? ev.target.closest("#qxSide button, #qxUnit button") : null;
    if (!t) return;
    if (t.dataset.s) { qx.side = t.dataset.s; document.querySelectorAll("#qxSide button").forEach(function (x) { x.classList.toggle("on", x === t); }); }
    if (t.dataset.u) { qx.unit = t.dataset.u; document.querySelectorAll("#qxUnit button").forEach(function (x) { x.classList.toggle("on", x === t); }); }
    qcalc();
  });
  if ($("qxAmt")) $("qxAmt").addEventListener("input", qcalc);
  var generation = 0;
  function load() {
    var request = ++generation;
    Promise.all([
      gk.api("/v1/swap/offers").catch(function () { return {}; }),
      gk.api("/v1/swap/market").catch(function () { return {}; }),
      gk.api("/v1/btc-price").catch(function () { return {}; }),
      gk.api("/v1/info").catch(function () { return null; })
    ]).then(function (r) {
      if (request !== generation) return;
      // Only offers with their coins behind them are shown, whatever the board answers: GNR it
      // has proven, bitcoin it has found (a board from 1.0.56 lists nothing else).
      var raw = Array.isArray(r[0].offers) ? r[0].offers : [];
      data.offers = raw.filter(function (o) { return o && (o.side === "sell_gnr" ? o.backed : o.side === "buy_gnr" && o.deposited); });
      data.pending = Array.isArray(r[0].in_progress) ? r[0].in_progress : [];
      data.loaded = Array.isArray(r[0].offers) && data.offers.length === raw.length && Array.isArray(r[0].in_progress);
      data.ref = $("mkSell") ? GKBook.reference(r[1]) : null;
      data.now = r[0].now || Date.now() / 1000;
      data.forSale = r[0].for_sale_gnr != null ? Number(r[0].for_sale_gnr) : null;
      data.wanted = r[0].wanted_sats != null ? Number(r[0].wanted_sats) : null;
      data.issued = Number(r[0].issued) || 0;
      data.market = r[1].market || {}; data.recent = r[1].recent || []; data.quick = r[1].quick || null;
      data.btc = Number(r[2].USD) || 0;
      data.snapshot = r[1].market ? r[1] : null;
      if ($("mkSell") && gk.value) {
        gk.mk = data.market;
        gk.mkRecent = data.recent;
        gk.btcUsd = data.btc;
        gk.value(r[3]);
        var live = document.querySelector(".mk-hero-price .hp-live");
        if (live) live.hidden = !data.snapshot;
        if (!data.snapshot) {
          document.querySelectorAll(".mk-hero-price [data-mk-usd],.mk-hero-price [data-mk-sat],.mk-hero-price [data-mk-last-full],.mk-hero-price [data-ix-conf]").forEach(function (el) { el.textContent = "—"; });
        }
      }
      render();
      quick();
      // A shared link (market#offer=<code>) opens the offer once the board is in.
      if (!found) { var m = /offer=([0-9a-fA-F-]{12,40})/.exec(location.hash); if (m) find(m[1]); }
    });
  }
  window.addEventListener("hashchange", function () { var m = /offer=([0-9a-fA-F-]{12,40})/.exec(location.hash); if (m) find(m[1]); });
  var ff = $("mkFind");
  if (ff) ff.addEventListener("submit", function (ev) { ev.preventDefault(); find($("mkFindIn").value); });
  document.addEventListener("click", function (ev) {
    var scope = ev.target.closest ? ev.target.closest("#mkScope [data-scope]") : null;
    if (scope) {
      if (scope.dataset.scope === "offline") {
        showOffline = !showOffline;
        if (showOffline) {
          var asks = data.offers.filter(function (o) { return o.side === "sell_gnr"; }).length;
          if (Math.max(asks, data.offers.length - asks) > PER) latest = false;
        }
      } else latest = scope.dataset.scope === "latest";
      page.sell = page.buy = 0;
      render();
      return;
    }
    var cb = ev.target.closest ? ev.target.closest("[data-code]") : null;
    if (cb) {
      var hx = cb.getAttribute("data-code");
      navigator.clipboard && navigator.clipboard.writeText(code(hx) + "  https://genoryn.io/exchange#offer=" + hx.toLowerCase().replace(/[^0-9a-f]/g, "")).then(function () {
        var was = cb.textContent; cb.textContent = T("Copied"); setTimeout(function () { cb.textContent = was; }, 1400);
      });
      return;
    }
    var cp = ev.target.closest ? ev.target.closest("[data-copy]") : null;
    if (cp) {
      navigator.clipboard && navigator.clipboard.writeText(cp.getAttribute("data-copy")).then(function () {
        cp.textContent = T("Copied"); setTimeout(function () { cp.textContent = T("Copy"); }, 1400);
      });
      return;
    }
    var b = ev.target.closest ? ev.target.closest("[data-mk]") : null;
    if (!b) return;
    page[b.getAttribute("data-mk")] += Number(b.getAttribute("data-d"));
    render();
  });
  document.addEventListener("visibilitychange", function () { if (!document.hidden) load(); });
  load();
  hashrate();
  setInterval(function () { if (!document.hidden) load(); }, 15000);
  setInterval(function () { if (!document.hidden) hashrate(); }, 300000);
})();
