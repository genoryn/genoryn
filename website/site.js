/* genoryn.io: navbar state, drawer, live network numbers. Small and dependency free. */
(function () {
  var nav = document.getElementById("nav");
  var on = false;
  function onScroll() {
    var s = window.scrollY > 8;
    if (s !== on) { on = s; nav.classList.toggle("scrolled", s); }
  }
  window.addEventListener("scroll", onScroll, { passive: true });
  onScroll();
  // Menus are longer in some languages. When the row does not fit, it first tightens step by
  // step (fit1..fit4 in site.css); only if it still does not fit does the header use the
  // drawer, as on smaller screens. The row is measured by its visible items: the closed
  // dropdown panels are laid out too and would count in scrollWidth.
  var navRow = nav.querySelector(".wrap"), navLinks = nav.querySelector(".nav-links"), navCta = nav.querySelector(".nav-cta");
  var FITS = ["fit1", "fit2", "fit3", "fit4"];
  function navOver() {
    if (!navRow || !navLinks || !navCta || getComputedStyle(navLinks).display === "none") return false;
    var row = navRow.getBoundingClientRect(), pad = parseFloat(getComputedStyle(navRow).paddingRight) || 0;
    var last = navLinks.lastElementChild.getBoundingClientRect().right, cta = navCta.getBoundingClientRect();
    return last > cta.left - 6 || cta.right > row.right - pad + 1;
  }
  function fitNav() {
    nav.classList.remove("nav-compact");
    FITS.forEach(function (c) { nav.classList.remove(c); });
    for (var i = 0; i < FITS.length && navOver(); i++) nav.classList.add(FITS[i]);
    if (navOver()) nav.classList.add("nav-compact");
  }
  fitNav();
  window.addEventListener("resize", fitNav);
  if (document.fonts && document.fonts.ready) document.fonts.ready.then(fitNav);
  var page = document.body.getAttribute("data-page");
  document.querySelectorAll(".nav-links a[data-page]").forEach(function (a) {
    if (a.getAttribute("data-page") === page) { a.classList.add("on", "rail"); a.setAttribute("aria-current", "page"); }
  });
  // Menus of the navbar: they open on hover and on focus by CSS; a click (or a touch)
  // pins one open, and a click elsewhere or Escape closes it.
  var menus = Array.prototype.slice.call(document.querySelectorAll(".nav-dd"));
  function closeMenus(except) {
    menus.forEach(function (d) {
      if (d === except) return;
      d.classList.remove("open");
      d.querySelector(".nav-dd-btn").setAttribute("aria-expanded", "false");
    });
  }
  menus.forEach(function (d) {
    var btn = d.querySelector(".nav-dd-btn");
    if ((" " + (d.getAttribute("data-pages") || "") + " ").indexOf(" " + page + " ") >= 0) btn.classList.add("on");
    btn.addEventListener("click", function (e) {
      e.preventDefault();
      var open = !d.classList.contains("open");
      closeMenus(d);
      d.classList.toggle("open", open);
      btn.setAttribute("aria-expanded", String(open));
    });
    d.addEventListener("keydown", function (e) {
      if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
      var items = Array.prototype.slice.call(d.querySelectorAll(".nav-menu a"));
      var at = items.indexOf(document.activeElement);
      e.preventDefault();
      if (!d.classList.contains("open")) { d.classList.add("open"); btn.setAttribute("aria-expanded", "true"); }
      items[(at + (e.key === "ArrowDown" ? 1 : -1) + items.length) % items.length].focus();
    });
  });
  document.addEventListener("click", function (e) {
    if (!(e.target.closest && e.target.closest(".nav-dd"))) closeMenus(null);
  });
  document.addEventListener("keydown", function (e) {
    if (e.key !== "Escape") return;
    var open = document.querySelector(".nav-dd.open, .nav-dd:focus-within");
    closeMenus(null);
    if (open && open.contains(document.activeElement)) open.querySelector(".nav-dd-btn").blur();
  });
  window.siteDrawer = function (open) {
    document.getElementById("drawer").classList.toggle("open", open);
    document.getElementById("drawerBackdrop").classList.toggle("hidden", !open);
    document.querySelector(".menu-btn").setAttribute("aria-expanded", String(open));
  };
  document.addEventListener("keydown", function (e) { if (e.key === "Escape") window.siteDrawer(false); });
  // Buttons declare their action in data-act: no inline handlers, so the CSP can forbid inline script.
  var acts = {
    theme: function () { window.fxToggleTheme(); },
    "drawer-open": function () { window.siteDrawer(true); },
    "drawer-close": function () { window.siteDrawer(false); },
    toc: function () { if (window.docsToc) window.docsToc(); },
    proof: function () { if (window.exProof) window.exProof(); }
  };
  document.addEventListener("click", function (e) {
    var el = e.target.closest ? e.target.closest("[data-act]") : null;
    var f = el && acts[el.getAttribute("data-act")];
    if (f) { e.preventDefault(); f(); }
  });
  document.addEventListener("submit", function (e) {
    if (e.target.getAttribute("data-act") === "search" && window.exSearch) window.exSearch(e);
  });

  // Payment proofs (gnrpay1…) are never put into an address (history, server and CDN logs):
  // any text that holds "pay1" is treated as a proof, and the proof is taken out of it.
  var looksLikeProof = function (s) { return /pay1/i.test(String(s || "")); };
  var proofIn = function (s) { var m = String(s || "").replace(/\s+/g, "").match(/[a-z]{0,4}pay1[a-z2-7]{40,}/i); return m ? m[0] : ""; };

  // Search (Ctrl+K): every page by a few letters of its name, and the chain by a block height,
  // a hash or an address. What is typed stays in the page until a result is opened.
  if (window.GKCmd) {
    document.querySelectorAll("[data-cmdk-key]").forEach(function (k) { k.textContent = GKCmd.key; });
    var cmdPages = null;
    var cmdList = function () {
      if (cmdPages) return cmdPages;
      var hints = {}, seen = {};
      document.querySelectorAll(".nav-menu a[href]").forEach(function (a) {
        var em = a.querySelector("em");
        if (em && !hints[a.getAttribute("href")]) hints[a.getAttribute("href")] = em.textContent.trim();
      });
      cmdPages = [];
      document.querySelectorAll("#drawer > a[href]").forEach(function (a) {
        var href = a.getAttribute("href"), use = a.querySelector("use"), b = a.querySelector("b"), em = a.querySelector("em");
        if (seen[href]) return;
        seen[href] = 1;
        var label = b ? b.textContent : a.textContent;
        cmdPages.push({ label: label.replace(/\s+/g, " ").trim(), hint: em ? em.textContent.trim() : hints[href] || "", href: href, icon: use ? use.getAttribute("href") : "", words: href });
      });
      return cmdPages;
    };
    GKCmd.setup({
      slash: true,
      text: { title: T("Search"), placeholder: T("Search pages, blocks, transactions, addresses"), empty: T("Nothing found"), move: T("to move"), open: T("to open"), close: T("to close") },
      groups: function () {
        var themeBtn = document.querySelector(".nav-theme");
        return [
          { title: T("Pages"), items: cmdList() },
          { title: T("Actions"), items: [{ label: themeBtn ? themeBtn.getAttribute("aria-label") : "Theme", icon: "#n-theme", run: function () { window.fxToggleTheme(); } }] }
        ];
      },
      query: function (q) {
        q = q.replace(/\s+/g, "");
        if (q.length < 1 || q.length > 4000) return [];
        // A payment proof never goes into an address: the explorer's checker takes it pasted.
        if (looksLikeProof(q)) return [{ group: T("On the chain"), label: T("Check a payment proof"), hint: T("Paste the proof there; it is not put in the address"),
          icon: "#n-explorer", href: GKI18N.path("/explorer") + "#/proof" }];
        var hex = /^[0-9a-fA-F]{64}$/.test(q), num = /^\d{1,10}$/.test(q), addr = /^[a-z]*gnrs?1[a-z2-7]+$/.test(q.toLowerCase());
        if (!hex && !num && !addr && q.length < 24) return [];
        var short = q.length > 26 ? q.slice(0, 12) + "…" + q.slice(-10) : q;
        return [{ group: T("On the chain"), label: num ? T("Block #{h}", { h: GKI18N.num(Number(q)) }) : T("Search the chain for {q}", { q: short }),
          hint: addr ? T("Address") : hex ? T("Block, transaction or nullifier hash") : "", icon: "#n-explorer",
          href: GKI18N.path("/explorer") + "?q=" + encodeURIComponent(q) }];
      }
    });
  }

  // Docs: table of contents drawer (phones) and scrollspy.
  var toc = document.getElementById("toc");
  if (toc) {
    window.docsToc = function (open) {
      var o = open == null ? !toc.classList.contains("open") : open;
      toc.classList.toggle("open", o);
      document.querySelector(".toc-toggle").setAttribute("aria-expanded", String(o));
    };
    toc.addEventListener("click", function (e) { if (e.target.tagName === "A") window.docsToc(false); });
    var links = {};
    toc.querySelectorAll("a").forEach(function (a) { links[a.getAttribute("href").slice(1)] = a; });
    if ("IntersectionObserver" in window) {
      var spy = new IntersectionObserver(function (es) {
        es.forEach(function (en) {
          if (en.isIntersecting && links[en.target.id]) {
            toc.querySelectorAll("a.on").forEach(function (x) { x.classList.remove("on"); });
            links[en.target.id].classList.add("on");
          }
        });
      }, { rootMargin: "-20% 0px -70% 0px" });
      document.querySelectorAll(".docs-body section[id]").forEach(function (s) { spy.observe(s); });
    }
  }

  window.gk = {
    looksLikeProof: looksLikeProof,
    proofIn: proofIn,
    // The Krypton coin a verified payment is counted in, shortened and safe for HTML, or ""
    // for GNR (/v1/verify-payment sends `coin` only for a coin other than GNR).
    proofCoin: function (r) {
      var c = r && r.coin;
      if (c == null || c === "") return "";
      c = String(c);
      return /^[0-9a-f]+$/i.test(c) ? (c.length > 16 ? c.slice(0, 8) + "…" + c.slice(-6) : c) : "?";
    },
    api: function (p, signal) { return fetch(p, { signal, headers: { accept: "application/json" } }).then(function (r) { if (!r.ok) throw new Error(r.status); return r.json(); }); },
    gnr: function (v, d) { return GKI18N.num(Number(v || 0) / 1e8, { minimumFractionDigits: d == null ? 2 : d, maximumFractionDigits: d == null ? 8 : d }); },
    // The blocks of /v1/stats?range=1h, one by one: [{h, t, miners, shares}], where miners is
    // how many different payout addresses the block credits. The node gives one point per
    // block while the hour holds no more than 240 blocks; if it ever holds more, the points
    // are groups of blocks and this returns nothing rather than a figure that is not per block.
    perBlock: function (stats) {
      var pts = ((stats || {}).points || []).filter(function (p) { return p && isFinite(p.h) && isFinite(p.miners); });
      for (var i = 1; i < pts.length; i++) if (Number(pts[i].h) - Number(pts[i - 1].h) !== 1) return [];
      return pts.map(function (p) { return { h: Number(p.h), t: Number(p.t), miners: Number(p.miners), shares: Math.round(Number(p.shares) || 0) }; });
    },
    rate: function (r) { r = Number(r || 0); return r >= 1e15 ? (r / 1e15).toFixed(2) + " PH/s" : r >= 1e12 ? (r / 1e12).toFixed(2) + " TH/s" : r >= 1e9 ? (r / 1e9).toFixed(2) + " GH/s" : r >= 1e6 ? (r / 1e6).toFixed(2) + " MH/s" : r >= 1e3 ? (r / 1e3).toFixed(1) + " kH/s" : r.toFixed(0) + " H/s"; },
    esc: function (s) { return String(s == null ? "" : s).replace(/[&<>"']/g, function (c) { return { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]; }); },
    ago: function (t) {
      var s = Math.max(0, Math.floor(Date.now() / 1000 - t));
      return s < 60 ? T("{n} s ago", { n: s }) : s < 3600 ? T("{n} min ago", { n: Math.floor(s / 60) }) : T("{n} h ago", { n: Math.floor(s / 3600) });
    },
    // How many strong miners the network has, roughly. Nobody can count the machines, so the
    // network's hashrate is divided by 5 MH/s, counted as one strong miner: four computers
    // that mine on their processor (about 1.4 MH/s each) for every one with a mid-range
    // graphics card (about 18.5 MH/s with 1.0.68); most are not top cards (an RTX 5090 does about 125 MH/s with 1.0.69). Never fewer
    // than the addresses that mined in the last hour, each of which is one machine at least.
    // 0 while the hashrate is not known.
    computers: function (hashrate, miners) {
      var est = Number(hashrate || 0) / 5e6;
      if (!(est > 0)) return 0;
      return Math.max(1, Math.round(Math.max(est, Number(miners || 0))));
    },
    // Keeps that number live in the element `id`: the hashrate is read every ten seconds
    // (it changes with every block) and when the page is looked at again, so the number
    // follows the network without the page being loaded again. `miners` gives the count of
    // addresses that mined in the last hour, as the page's map last told it.
    liveComputers: function (id, miners) {
      var show = function () {
        if (document.hidden) return;
        gk.api("/v1/info").then(function (i) {
          var el = document.getElementById(id), c = gk.computers(i && i.hashrate, miners());
          if (el && c) el.textContent = "\u2248 " + GKI18N.num(c);
        }).catch(function () {});
      };
      show();
      setInterval(show, 10000);
      document.addEventListener("visibilitychange", show);
    },
    // The difficulty of the next block: with the hashrate, the measure of the work itself.
    // Whether a swap done at time t is old enough that its dollar value, worked out at today's
    // BTC price (the price of that day is not known here), must say so.
    old: function (t) { return Date.now() / 1000 - Number(t || 0) > 3600; },
    difficulty: function (info) {
      var d = document.getElementById("sDiff");
      if (d && info && info.difficulty && window.GKCharts) d.textContent = GKCharts.fmtNum(Number(info.difficulty));
    }
  };
  // The language picked by hand wins; the browser's language is used once, on the home page.
  document.addEventListener("click", function (e) {
    var a = e.target.closest ? e.target.closest("a[data-lang]") : null;
    if (a) try { localStorage.setItem("gk-lang", a.getAttribute("data-lang")); } catch (x) {}
  });
  (function () {
    if (location.pathname !== "/" || /bot|crawl|spider|slurp|lighthouse/i.test(navigator.userAgent) || navigator.webdriver) return;
    var chosen = null, asked = null;
    try { chosen = localStorage.getItem("gk-lang"); asked = localStorage.getItem("gk-lang-auto"); } catch (x) { return; }
    var have = Array.prototype.map.call(document.querySelectorAll(".nav-lang-menu a[data-lang]"), function (a) { return a.getAttribute("data-lang"); });
    if (chosen) { if (chosen !== "en" && have.indexOf(chosen) >= 0) location.replace("/" + chosen + "/"); return; }
    if (asked) return;
    try { localStorage.setItem("gk-lang-auto", "1"); } catch (x) { return; }
    var want = (navigator.languages || [navigator.language || ""]).map(function (l) { return String(l).toLowerCase(); });
    for (var i = 0; i < want.length; i++) {
      var w = want[i], code = w.indexOf("zh") === 0 ? (/tw|hk|mo|hant/.test(w) ? "" : "zh-cn") : w.split("-")[0];
      if (code === "en") return;
      if (code && have.indexOf(code) >= 0) { location.replace("/" + code + "/"); return; }
    }
  })();

  // The state of the market as the board names it (pricing v2, 1.0.53).
  gk.marketStatus = function (s) {
    return ({ reliable: T("reliable market data"), moderate: T("moderate confidence"), low_liquidity: T("low liquidity"),
      low_confidence: T("low confidence"), stale: T("stale price"), insufficient: T("not enough trading data"), unavailable: T("price unavailable") })[s] || s;
  };
  // Cumulative GNR on offer by price, both sides, around the market price: an SVG (shared by
  // the market page).
  gk.depthChart = function (host, offers, mp, fmt) {
    if (!host) return;
    var side = function (s, asc) {
      return offers.filter(function (o) { return o.side === s && o.online !== false && o.gnr > 0; })
        .map(function (o) { return [o.sats / (o.gnr / 1e8), o.gnr / 1e8]; })
        .sort(function (a, b) { return asc ? a[0] - b[0] : b[0] - a[0]; });
    };
    var asks = side("sell_gnr", true), bids = side("buy_gnr", false);
    if (!asks.length && !bids.length) { host.innerHTML = "<p class=\"muted\">" + gk.esc(T("No offer is online right now.")) + "</p>"; return; }
    var ref = mp || (asks[0] && bids[0] ? (asks[0][0] + bids[0][0]) / 2 : (asks[0] || bids[0])[0]);
    var cum = function (l) { var a = 0; return l.filter(function (x) { return x[0] >= ref / 3 && x[0] <= ref * 3; }).map(function (x) { a += x[1]; return [x[0], a]; }); };
    var A = cum(asks), B = cum(bids), all = A.concat(B);
    if (!all.length) { host.innerHTML = "<p class=\"muted\">" + gk.esc(T("No offer is online near the market price.")) + "</p>"; return; }
    var ps = all.map(function (x) { return x[0]; }).concat([ref]);
    var pmin = Math.min.apply(null, ps), pmax = Math.max.apply(null, ps), vmax = Math.max.apply(null, all.map(function (x) { return x[1]; }));
    var W = Math.max(280, host.clientWidth), H = 190, pl = 6, pr = 6, pt = 10, pb = 24;
    var X = function (p) { var r = Math.log(pmax) - Math.log(pmin); return pl + (r > 0 ? (Math.log(p) - Math.log(pmin)) / r : 0.5) * (W - pl - pr); };
    var Y = function (v) { return pt + (1 - v / vmax) * (H - pt - pb); };
    var path = function (l, end) {
      if (!l.length) return "";
      var d = "M" + X(l[0][0]).toFixed(1) + "," + Y(0).toFixed(1), prev = 0;
      l.forEach(function (x) { d += "L" + X(x[0]).toFixed(1) + "," + Y(prev).toFixed(1) + "L" + X(x[0]).toFixed(1) + "," + Y(x[1]).toFixed(1); prev = x[1]; });
      return d + "L" + end + "," + Y(prev).toFixed(1) + "L" + end + "," + Y(0).toFixed(1) + "Z";
    };
    host.innerHTML = "<svg viewBox=\"0 0 " + W + " " + H + "\" width=\"100%\" height=\"" + H + "\" role=\"img\" aria-label=\"" + gk.esc(T("Market depth")) + "\">" +
      "<path class=\"dp-bid\" d=\"" + path(B, pl) + "\"/><path class=\"dp-ask\" d=\"" + path(A, W - pr) + "\"/>" +
      "<line class=\"dp-ref\" x1=\"" + X(ref).toFixed(1) + "\" x2=\"" + X(ref).toFixed(1) + "\" y1=\"" + pt + "\" y2=\"" + (H - pb) + "\"/>" +
      "<text class=\"gk-axis\" x=\"" + pl + "\" y=\"" + (H - 6) + "\">" + gk.esc(fmt(pmin)) + "</text>" +
      (X(ref) - pl > 110 && W - pr - X(ref) > 110 ? "<text class=\"gk-axis\" x=\"" + X(ref).toFixed(1) + "\" y=\"" + (H - 6) + "\" text-anchor=\"middle\">" + gk.esc(fmt(ref)) + "</text>" : "") +
      "<text class=\"gk-axis\" x=\"" + (W - pr) + "\" y=\"" + (H - 6) + "\" text-anchor=\"end\">" + gk.esc(fmt(pmax)) + "</text></svg>";
  };

  // The GNR price: the offer board's market price, nothing else.
  gk.value = function (info, liquidity) {
    if (!window.GKValue) return;
    var put = function (sel, text) { document.querySelectorAll(sel).forEach(function (el) { el.textContent = text; }); };
    var mk = gk.mk || {}, btc = Number(gk.btcUsd) || 0, book = window.GKBook;
    var sat = book ? book.unitBTC : GKValue.btc;
    var usd = GKValue.market(mk.price, btc);
    var dollars = function (p) {
      if (book) return book.unitUSD(p, btc);
      var v = GKValue.market(p, btc);
      return v != null ? GKValue.usd(v) : "";
    };
    var quote = function (p) { return [dollars(p), sat(p)].filter(Boolean).join(" · "); };
    put("[data-mk-price]", mk.price ? quote(mk.price) : T("no swaps yet"));
    const ask = liquidity ? liquidity.asks?.price : mk.best_ask;
    const bid = liquidity ? liquidity.bids?.price : mk.best_bid;
    put("[data-mk-book]", (ask ? sat(ask) : "—") + " / " + (bid ? sat(bid) : "—"));
    put("[data-mk-ask]", ask ? quote(ask) : "—");
    put("[data-mk-bid]", bid ? quote(bid) : "—");
    // Never multiply the best quote by the whole book. Orders have different
    // prices, and the reference is only a valuation of the GNR on that side.
    if (liquidity) {
      const text = gk.esc;
      const figure = value => '<span class="mk-figure">' + text(value) + '</span>';
      const line = (label, units, value) => '<span class="mk-liq-line"><span>' + text(label) +
        '</span><span class="mk-liq-values">' + figure(units) + figure(value) + '</span></span>';
      const renderSide = (key, side, label) => {
        const p = side && side.price, u = p && dollars(p);
        put("[data-mk-" + key + "-full]", p ? u || sat(p) : "—");
        put("[data-mk-" + key + "-unit]", u ? sat(p) : "");
        put("[data-mk-" + key + "-count]", side ? "(" + GKI18N.num(side.count) + ")" : "");
        document.querySelectorAll("[data-mk-" + key + "-amt]").forEach(function (el) {
          if (!side) { el.textContent = T("Order book unavailable"); return; }
          el.innerHTML = line(label, side.btc, side.usd) + line(T("At reference price"), side.gnr, side.marketUsd);
        });
      };
      renderSide("bid", liquidity.bids, T("Total bids"));
      renderSide("ask", liquidity.asks, T("Total asks"));
      put("[data-mk-online]", T("Online offers · before fees"));
      document.querySelectorAll("[data-mk-cap]").forEach(function (el) {
        const cap = liquidity.cap;
        el.innerHTML = '<span class="eyebrow-s">' + text(T("Market cap")) + '</span>' +
          '<span class="mk-cap-value"><b>' + text(cap ? cap.usd : "—") + '</b>' + (cap ? figure(cap.btc) : "") + '</span>' +
          '<span class="mk-cap-basis">' + text(T("Issued supply × reference price")) + (cap ? figure(cap.gnr) : "") + '</span>';
      });
    }
    // A reported trade can still be waiting for the claim. Never substitute
    // that report or the current reference price for the last completed swap.
    var last = book && book.lastSwap(gk.mkRecent), lu = last && dollars(last.price);
    put("[data-mk-last]", last ? quote(last.price) : T("no swap yet"));
    put("[data-mk-last-full]", last ? lu || sat(last.price) : T("no swap yet"));
    if (last) {
      var exact = function (v) { return GKI18N.num(v / 1e8, { maximumFractionDigits: 8 }); };
      put("[data-mk-last-amt]", (lu ? sat(last.price) + " · " : "") + T("{gnr} GNR for {btc} BTC", { gnr: exact(last.gnr), btc: exact(last.sats) }) +
        (lu && gk.old(last.claim.time) ? " · " + T("in dollars at today's BTC price") : ""));
    } else put("[data-mk-last-amt]", "");
    put("[data-mk-swaps]", T("{done} done · {running} in progress", { done: GKI18N.num(mk.trades || 0), running: GKI18N.num(mk.pending || 0) }));
    var unitUsd = mk.price && dollars(mk.price);
    put("[data-mk-usd]", mk.price ? unitUsd || sat(mk.price) : T("no swaps yet"));
    document.querySelectorAll(".mk-reference > b").forEach(function (el) {
      el.classList.toggle("mk-btc-only", !!mk.price && !unitUsd);
    });
    put("[data-mk-sat]", mk.price ? T("{price} per GNR", { price: sat(mk.price) }) : T("be the first to make an offer"));
    var np = Number(mk.priced) || 0;
    put("[data-mk-src]", mk.price && mk.algorithm === "gnr-price-3.1" ? T("Reference price") : mk.price ? Tn(np, "average of {n} completed swap", "average of {n} completed swaps") : T("set by the first completed swap"));
    var conf = Number(mk.confidence) || 0;
    var depth = { deep: T("deep"), moderate: T("moderate"), thin: T("thin") };
    var dk = mk.depth || (conf >= 0.8 ? "deep" : conf >= 0.4 ? "moderate" : "thin");
    // From 1.0.53 the board names the state of the market and scores the price 0–100.
    put("[data-ix-conf]", mk.market_status ? gk.marketStatus(mk.market_status) + (mk.reference_price != null ? " · " + Number(mk.confidence_score || 0) + "/100" : "")
      : mk.price ? (depth[dk] || dk) + " · " + Math.round(conf * 100) + " %" : "—");
    document.querySelectorAll("[data-ix-bar]").forEach(function (el) { el.style.width = Math.max(2, Math.round(conf * 100)) + "%"; });
    put("[data-main]", usd != null ? GKValue.usd(usd) : mk.price ? sat(mk.price) : "—");
    put("[data-vlabel]", T("GNR price"));
    // What one GPU mines a day, and what that is worth at the market price.
    var g = info ? GKValue.perGpu(info.hashrate, info.next_subsidy) : null;
    if (g != null) {
      put("[data-gpu-gnr]", "≈ " + T("{gnr} GNR a day", { gnr: GKI18N.num(g, { maximumFractionDigits: g < 10 ? 2 : 0 }) }));
      put("[data-gpu-value]", usd != null ? T("{usd} a day at the market price", { usd: GKValue.usd(g * usd) }) : T("no market price yet"));
    }
  };
  // Home: the price of every completed swap, oldest first (one point per swap). The scale comes
  // from the verified swaps (their bitcoin was found on the Bitcoin chain); a reported swap whose
  // bitcoin was not found is a small grey point, and one far off the scale sits at the edge.
  var homePriceChart = null;
  gk.priceChart = function () {
    var host = document.getElementById("homePrice");
    if (!host || !window.GKCharts || !window.GKValue) return;
    var at = function (x) { return (x.claim && x.claim.time) || x.at; };
    var btc = Number(gk.btcUsd) || 0;
    var all = (gk.mkRecent || []).slice().sort(function (a, b) { return at(a) - at(b); });
    var ok = all.filter(function (x) { return x.verified === true; }).map(function (x) { return Number(x.price) || 0; });
    var range;
    if (ok.length && ok.length < all.length) {
      var lo = Math.min.apply(null, ok), hi = Math.max.apply(null, ok), pad = Math.max((hi - lo) * 0.18, hi * 0.04);
      range = [Math.max(0, lo - pad), hi + pad];
    }
    var note = T("reported; its bitcoin was not found");
    // In dollars at today's BTC price when it is known (the same curve, scaled), with the
    // price in bitcoin in the tip.
    var k = btc > 0 ? btc / 1e8 : 1;
    if (range) range = [range[0] * k, range[1] * k];
    var series = all.map(function (x) { var grey = ok.length > 0 && x.verified !== true; return { t: at(x), v: (Number(x.price) || 0) * k, h: x.claim ? x.claim.height : null, soft: grey, note: grey ? note : undefined }; });
    var opts = { kind: "area", straight: true, points: true, zero: false, range: range, ordinal: series.length <= 40, height: 190,
      label: btc > 0 ? T("Price per GNR of every completed swap, in dollars at today's BTC price") : T("Price per GNR of every completed swap"),
      fmt: function (v, axis) { return btc > 0 ? (axis ? GKValue.usd(v) : GKBook.unitUSD(v / k, btc) + " · " + GKBook.unitBTC(v / k)) : axis ? GKCharts.fmtNum(v) + " sat" : GKBook.unitBTC(v); } };
    if (homePriceChart) homePriceChart.update(series, opts); else homePriceChart = GKCharts.chart(host, series, opts);
  };
  // Home: the latest completed swaps, each with its proof on the Genoryn chain.
  gk.swapFeed = function () {
    var list = document.getElementById("homeSwaps");
    if (!list || !window.GKValue) return;
    var put = function (id, t) { var el = document.getElementById(id); if (el) el.textContent = t; };
    var mk = gk.mk || {}, btcUsd = Number(gk.btcUsd) || 0, now = Date.now() / 1000;
    var at = function (x) { return (x.claim && x.claim.time) || x.at || 0; };
    var all = (gk.mkRecent || []).slice().sort(function (a, b) { return at(b) - at(a); });
    var done = all.filter(function (x) { return x.claim; });
    var g = 0, s = 0, count = done.length;
    done.forEach(function (x) { g += Number(x.gnr) || 0; s += Number(x.sats) || 0; });
    // The same figures as the trade history: the whole history, and of it the swaps whose
    // bitcoin was found on the Bitcoin chain where the board tells them apart (1.0.55).
    var tot = gk.swapAll, vf = tot && tot.verified_figures;
    if (tot && vf && Number(tot.verified) > 0) { count = Number(tot.verified); g = Number(vf.gnr) || 0; s = Number(vf.sats) || 0; }
    else if (tot && Number(tot.swaps) > 0) { count = Number(tot.swaps); g = Number(tot.gnr) || 0; s = Number(tot.sats) || 0; }
    var gnr = function (v) { return GKI18N.num(v / 1e8, { maximumFractionDigits: v >= 1e10 ? 0 : 2 }); };
    var btc = function (v) { return GKI18N.num(v / 1e8, { minimumFractionDigits: 4, maximumFractionDigits: 8 }); };
    var ago = function (sec) { return sec >= 86400 ? Tn(Math.floor(sec / 86400), "{n} day", "{n} days") : sec >= 3600 ? T("{n} h", { n: Math.floor(sec / 3600) }) : T("{n} min", { n: Math.max(1, Math.floor(sec / 60)) }); };
    put("hsDone", GKI18N.num(count));
    put("hsGnr", count ? gnr(g) + " GNR" : "—");
    put("hsBtc", count ? btc(s) + " BTC" : "—");
    var last = GKBook.lastSwap(all);
    put("hsLast", last ? T("{t} ago", { t: ago(Math.max(0, now - last.claim.time)) }) : "—");
    put("hsRun", T("Swaps, 24 h") + ": " + T("{done} done · {running} in progress", { done: GKI18N.num(mk.trades || 0), running: GKI18N.num(mk.pending || 0) }));
    var explorer = GKI18N.path("/explorer");
    var e = gk.esc;
    list.innerHTML = all.length ? all.slice(0, 6).map(function (x) {
      var c = x.claim, p = Number(x.price) || 0, u = GKBook.unitUSD(p, btcUsd);
      return "<li class=\"hs-row\">" +
        "<span class=\"hs-pair\"><span class=\"hs-c\">" + GKValue.coin("gnr") + "<b>" + e(gnr(Number(x.gnr) || 0)) + "</b><em>GNR</em></span>" +
        "<i aria-hidden=\"true\">⇄</i><span class=\"hs-c\">" + GKValue.coin("btc") + "<b>" + e(btc(Number(x.sats) || 0)) + "</b><em>BTC</em></span></span>" +
        "<span class=\"hs-px\"><b>" + e(u || GKBook.unitBTC(p)) + "</b>" + (u ? "<em>" + e(GKBook.unitBTC(p)) + "</em>" : "") + "</span>" +
        "<span class=\"hs-when\">" + e(T("{t} ago", { t: ago(Math.max(0, now - at(x))) })) + "</span>" +
        (c ? "<a class=\"hs-proof\" href=\"" + explorer + "#/tx/" + encodeURIComponent(String(c.txid || "")) + "\">" + e(T("Block #{h}", { h: GKI18N.num(Number(c.height) || 0) })) + " ↗</a>"
           : "<span class=\"hs-proof wait\">" + e(T("Reported")) + "</span>") +
        "</li>";
    }).join("") : "<li class=\"hs-empty muted\">" + e(T("No completed swaps yet.")) + "</li>";
  };
  const clock = document.getElementById("authorClock");
  if (clock) {
    const deadline = Date.parse(clock.previousElementSibling.dateTime);
    const unit = new Intl.NumberFormat(GKI18N.lang, {style:"unit", unit:"day", unitDisplay:"short"});
    const two = n => String(n).padStart(2, "0");
    const tick = () => {
      const left = Math.ceil((deadline-Date.now())/1000);
      if (!(left > 0)) {
        clock.textContent = "00:00:00";
        clock.parentElement.querySelector("strong").textContent = T("Talks has closed");
        // Remove the countdown's future-tense note and contact links. Their flex
        // layout can override the browser's default styling for hidden elements.
        const author = clock.closest(".ob-author-body");
        author.querySelectorAll('.author-deadline p, a[href*="/talks"]').forEach(el => el.remove());
        author.querySelectorAll('.ob-author-facts li [href="#n-people"]').forEach(icon => icon.closest("li").remove());
        return;
      }
      clock.textContent = unit.format(Math.floor(left/86400))+" · "+[Math.floor(left/3600)%24,Math.floor(left/60)%60,left%60].map(two).join(":");
      setTimeout(tick, 1000-Date.now()%1000);
    };
    tick();
  }
  // A slow endpoint should never stall the rest of the live display.
  async function liveRead(path) {
    const controller = new AbortController();
    const timeout = setTimeout(() => controller.abort(), 8500);
    try { return await gk.api(path, controller.signal); }
    catch (_) { return null; }
    finally { clearTimeout(timeout); }
  }
  function watchLive(load, interval) {
    let next = 0, timer;
    const refresh = () => {
      clearTimeout(timer);
      if (document.hidden) return;
      if (Date.now() >= next) {
        next = Date.now() + interval;
        load();
      }
      timer = setTimeout(refresh, Math.max(0, next - Date.now()));
    };
    refresh();
    document.addEventListener("visibilitychange", refresh);
    window.addEventListener("pageshow", refresh);
  }
  // Home: the network map, small and live (genoryn.io/network-map has it whole).
  var homeMap = document.getElementById("homeMap");
  if (homeMap && window.GKNetMap) {
    var hm = GKNetMap.mount(homeMap, { zoom: false, labels: false, center: true, dist: homeMap.clientWidth < 560 ? 3.9 : 2.45, me: { nodeLabel: "genoryn.io" }, aria: T("Live map of the Genoryn network") });
    var loadMap = function () {
      gk.api("/v1/netmap").then(function (d) { hm.update(d); }).catch(function () {});
    };
    loadMap();
    setInterval(function () { if (!document.hidden) loadMap(); }, 60000);
  }
  // Home: look up a transaction or a payment proof. A transaction id opens the explorer once the
  // node knows it. A proof is checked here by the node's own /v1/verify-payment, which keeps
  // nothing; the page never puts it in the address bar or in storage, and empties the field once
  // it checks out. Anything else (a block height, an address) goes to the explorer's search.
  var lookup = document.getElementById("lookup");
  if (lookup) {
    var lkIn = document.getElementById("lookupQ"), lkOut = document.getElementById("lookupOut"), lkExp = GKI18N.path("/explorer");
    var lkBtn = lookup.querySelector("button[type=submit]");
    var lkShow = function (html) { lkOut.innerHTML = html; lkOut.hidden = !html; };
    var lkSay = function (cls, title, text) { return '<p class="' + cls + '"><b>' + gk.esc(title) + "</b> " + gk.esc(text) + "</p>"; };
    var lkDown = function () { lkShow(lkSay("bad", T("Not available."), T("The node API is not reachable right now."))); };
    var lkFind = function (id) {
      lkShow('<p class="muted">' + gk.esc(T("Checking…")) + "</p>");
      gk.api("/v1/tx/" + id).then(function () { location.href = lkExp + "#/tx/" + id; }).catch(function (x) {
        if (x.message !== "404") return lkDown();
        gk.api("/v1/block/" + id).then(function () { location.href = lkExp + "#/block/" + id; }).catch(function (y) {
          if (y.message !== "404" && y.message !== "400") return lkDown();
          lkShow(lkSay("bad", T("Not found."), T("The node knows no transaction or block with this id. A payment that was just sent appears within seconds; check the id and try again.")));
        });
      });
    };
    var lkProof = function (r) {
      var e = gk.esc, txid = /^[0-9a-f]{64}$/.test(r.txid) ? r.txid : "", h = Number(r.height) || 0, coin = gk.proofCoin(r);
      var head = coin
        ? lkSay("bad", T("Not a GNR payment:"), T("this proof is for a Krypton coin ({coin}), not for GNR.", { coin: coin }))
        : r.pending
        ? lkSay("warn", T("Payment pending."), T("The payment was sent and is waiting in the mempool, but it is not in a block yet. Check again after the next block (about a minute): only a confirmed payment is final."))
        : r.recipient_verified
          ? lkSay("ok", T("Valid payment proof."), T("The payment below went to the recipient shown."))
          : lkSay("warn", T("Real payment, recipient not verified."), T("The amount below was paid on chain, but the recipient short address was written by the sender and nothing confirms it. To confirm the recipient, check the proof with their full address in the explorer."));
      var rows = [
        [T("Amount"), coin ? e(T("{n} units of coin {coin}", { n: GKI18N.num(Number(r.value) || 0), coin: coin })) : "<b>" + gk.gnr(r.value) + " GNR</b>"],
        [T("Recipient"), '<span class="mono wrap-any">' + e(r.recipient) + "</span>" + (r.recipient_verified ? ' <span class="ok">· ' + e(T("verified")) + "</span>" : ' <span class="warn">· ' + e(T("unverified")) + "</span>")],
        [T("Memo"), e(r.memo) || "—"],
        [T("Transaction"), txid ? '<a class="mono" href="' + lkExp + "#/tx/" + txid + '">' + txid.slice(0, 10) + "…" + txid.slice(-8) + "</a>" : "—"],
        [T("Block"), r.pending ? '<span class="warn">' + e(T("pending · waiting in the mempool")) + "</span>"
          : '<a href="' + lkExp + "#/block/" + h + '">' + h + "</a> · " + e(Tn(Number(r.confirmations) || 0, "{n} confirmation", "{n} confirmations"))]
      ];
      return head + '<div class="kv">' + rows.map(function (x) { return "<div>" + e(x[0]) + "</div><div>" + x[1] + "</div>"; }).join("") + "</div>" +
        '<p class="lookup-more"><a href="' + lkExp + '#/proof">' + e(T("Check a proof with the recipient's full address")) + "</a></p>";
    };
    var lkVerify = function (proof) {
      lkShow('<p class="muted">' + gk.esc(T("Checking…")) + "</p>");
      fetch("/v1/verify-payment", { method: "POST", cache: "no-store", credentials: "omit",
        headers: { "content-type": "application/json", accept: "application/json" }, body: JSON.stringify({ proof: proof, address: null }) })
        .then(function (r) {
          return r.json().catch(function () { return null; }).then(function (j) {
            if (j == null) throw new Error(T("the node did not answer (HTTP {status}); try again in a moment", { status: r.status }));
            if (!r.ok) throw new Error(j.error || r.status);
            return j;
          });
        })
        .then(function (r) { lkIn.value = ""; lkShow(lkProof(r)); })
        .catch(function (x) { lkShow('<p class="bad"><b>' + gk.esc(T("Not valid:")) + "</b> " + gk.esc(x.message) + "</p>"); });
    };
    lookup.addEventListener("submit", function (ev) {
      ev.preventDefault();
      var q = lkIn.value.replace(/\s+/g, "");
      if (!q) { lkShow(""); lkIn.focus(); return; }
      if (gk.looksLikeProof(q)) {
        var proof = gk.proofIn(q);
        if (proof) lkVerify(proof);
        else lkShow(lkSay("bad", T("Not valid:"), T("this does not look like a whole payment proof. Copy the full gnrpay1… text and try again.")));
      } else if (/^[0-9a-f]{64}$/i.test(q)) lkFind(q.toLowerCase());
      else location.href = lkExp + "?q=" + encodeURIComponent(q);
    });
    // The form has no action and the button stays disabled until this handler exists, so
    // Enter before the script runs submits nothing anywhere.
    if (lkBtn) lkBtn.disabled = false;
  }
  // Share one network read between the map, first-screen panel and stats.
  let homeInfo = null, networkRead, refreshPulse;
  if (homeMap) {
    watchLive(async () => {
      networkRead = liveRead("/v1/info");
      const data = await networkRead;
      const i = data?.network === "mainnet" && Number.isSafeInteger(data.height) && data.height >= 0 ? data : null;
      homeInfo = i;
      const hash = Number.isFinite(i?.hashrate) && i.hashrate > 0 ? gk.rate(i.hashrate) : "—";
      const difficulty = Number.isFinite(Number(i?.difficulty)) && Number(i.difficulty) > 0;
      const set = (id, value) => { document.getElementById(id).textContent = value; };
      const dot = document.getElementById("liveDot");
      dot.classList.toggle("ok", !!i);
      dot.classList.toggle("live", !!i);
      dot.classList.toggle("off", !i);
      set("liveText", i ? T("Mainnet is live · block {h}", { h: GKI18N.num(i.height) }) : T("Network status unavailable"));
      set("homeMapRate", hash);
      set("homeMapDiff", difficulty ? GKI18N.num(i.difficulty) : "—");
      document.querySelector(".nm-show-live").style.visibility = hash !== "—" && difficulty ? "visible" : "hidden";
      set("sHeight", i ? GKI18N.num(i.height) : "—");
      if (document.getElementById("pulseHeight")) set("pulseHeight", i ? GKI18N.num(i.height) : "—");
      set("sSupply", i?.supply > 0 ? gk.gnr(i.supply, 0) : "—");
      set("sRate", hash);
      if (difficulty) gk.difficulty(i);
      else set("sDiff", "—");
      window.GKPulse?.show("pulseRate", hash);
      if (refreshPulse) refreshPulse();
    }, 10000);
  }
  // Exchange renders the full price header from the same response as the book.
  if (!document.getElementById("mkSell") && document.querySelector("[data-mk-usd], [data-main], [data-mk-price]")) {
    var homeBook = document.querySelector(".ob-live .mk-break"), marketGeneration = 0;
    const pulse = homeBook && window.GKPulse;
    const now = () => Math.floor(Date.now() / 1000);
    let lastView, ordersRead, ordersAt = 0;
    function readOrders() {
      if (!homeBook) return null;
      // The minute refresh and the visible panel share the same order request.
      if (!ordersRead || Date.now() - ordersAt >= 14000) {
        ordersAt = Date.now();
        ordersRead = liveRead("/v1/swap/offers");
      }
      return ordersRead;
    }
    function renderMarket(view, ref, liquidity, info) {
      gk.value(homeMap ? homeInfo : info, liquidity);
      if (homeBook) {
        var live = document.querySelector(".ob-live .hp-live");
        if (live) live.hidden = !ref;
        if (!ref) {
          document.querySelectorAll("[data-mk-usd], [data-mk-sat]").forEach(function (el) { el.textContent = "—"; });
          document.querySelector(".ob-live [data-mk-src]").textContent = T("price unavailable");
        }
        if (view && !view.market) {
          document.querySelectorAll("[data-mk-last-full], [data-mk-swaps]").forEach(el => { el.textContent = "—"; });
        }
      }
    }
    var loadMarket = function () {
      var request = ++marketGeneration;
      var info = homeMap ? networkRead : liveRead("/v1/info");
      var mk = liveRead("/v1/swap/market");
      var btc = liveRead("/v1/btc-price");
      var hist = document.getElementById("homeSwaps") ? liveRead("/v1/swap/history/summary") : null;
      var offers = readOrders();
      if (pulse && request === 1) {
        // The price and book can each render without waiting for the chart.
        let snapshot, fx, orders;
        const paint = () => {
          if (request !== marketGeneration || !snapshot && !orders) return;
          const time = now();
          const view = pulse.quote(snapshot, fx, time);
          pulse.render(view, pulse.book(orders, homeInfo?.supply, view, time));
        };
        refreshPulse = paint;
        mk.then(value => { snapshot = value; paint(); });
        btc.then(value => { fx = value; paint(); });
        offers.then(value => { orders = value; paint(); });
      }
      Promise.all([info, mk, btc, hist, offers]).then(function (r) {
        if (request !== marketGeneration) return;
        refreshPulse = null;
        var snapshot = r[1] || {}, board = r[4] || {}, liquidity;
        const time = now();
        const view = pulse && pulse.quote(snapshot, r[2], time);
        const ref = view ? view.price : window.GKBook?.reference(snapshot);
        gk.mk = view ? { ...view.market, price: ref?.price } : snapshot.market || {};
        gk.mkRecent = (!view || view.market) && Array.isArray(snapshot.recent) ? snapshot.recent : [];
        gk.btcUsd = view ? view.usd : Number(r[2] && r[2].USD) || 0;
        gk.swapAll = r[3] && r[3].all;
        if (homeBook) {
          if (pulse) {
            lastView = view;
            liquidity = pulse.book(board, homeInfo?.supply, view, time);
            pulse.render(view, liquidity);
          } else {
            liquidity = GKBook.depth(board.offers, board.issued || homeInfo?.supply, ref, gk.btcUsd, board.now || time);
          }
        }
        renderMarket(view, ref, liquidity, r[0]);
        gk.priceChart();
        gk.swapFeed();
        const feedDot = document.querySelector(".hs-live .dot");
        if (feedDot) feedDot.style.visibility = view && !view.market ? "hidden" : "visible";
        if (view && !view.market) {
          const list = document.getElementById("homeSwaps");
          if (list) list.textContent = "—";
          for (const id of ["hsRun", "hsLast", ...(!gk.swapAll ? ["hsDone", "hsGnr", "hsBtc"] : [])]) {
            const el = document.getElementById(id);
            if (el) el.textContent = "—";
          }
        }
      });
    };
    watchLive(loadMarket, 60000);
    if (pulse) {
      const panel = document.querySelector(".pulse-board");
      watchLive(async () => {
        if (!lastView || !panel || panel.getBoundingClientRect().bottom < 0 || Date.now() - ordersAt < 14000) return;
        const generation = marketGeneration;
        const orders = await readOrders();
        if (generation !== marketGeneration) return;
        const liquidity = pulse.book(orders, homeInfo?.supply, lastView, now());
        pulse.render(lastView, liquidity);
        renderMarket(lastView, lastView.price, liquidity, homeInfo);
      }, 15000);
    }
  }

// Mining calculator (genoryn.io/mining): live block height and miners from the node.
  var calcEl = document.getElementById("mcCalc");
  if (calcEl && window.GKValue) {
    var liveInfo = {}, liveMk = {}, liveBtc = 0;
    var calc = GKValue.mountCalc(calcEl, function () {
      return { height: liveInfo.height, hashrate: liveInfo.hashrate,
        supply: liveInfo.supply, sat: liveMk.price, btcUsd: liveBtc };
    });
    var loadCalc = function () {
      Promise.all([
        gk.api("/v1/info").then(function (i) { liveInfo = i; }).catch(function () {}),
        gk.api("/v1/swap/market").then(function (m) { liveMk = m.market || {}; }).catch(function () {}),
        gk.api("/v1/btc-price").then(function (p) { liveBtc = Number(p.USD) || 0; }).catch(function () {})
      ]).then(function () {
        calc.update();
        var px = GKValue.market(liveMk.price, liveBtc);
        document.querySelectorAll("[data-usd-gnr]").forEach(function (el) {
          el.textContent = px != null ? "≈ " + GKValue.usd(Number(el.getAttribute("data-usd-gnr")) * px) : T("no market price yet");
        });
      });
    };
    loadCalc();
    setInterval(function () { if (!document.hidden) loadCalc(); }, 60000);
  }
  // Mining page: how many addresses have shares in each block, live.
  var mnAvg = document.getElementById("mnAvg");
  if (mnAvg) {
    var mnSet = function (id, v) { var e = document.getElementById(id); if (e) e.textContent = v; };
    var mnChart = null;
    var mnFmt = function (v, axis) { return axis ? GKI18N.num(v) : Tn(Math.round(v), "{n} address", "{n} addresses"); };
    var loadMiners = function () {
      gk.api("/v1/stats?range=1h").then(function (s) {
        var sm = s.summary || {}, bl = gk.perBlock(s);
        mnSet("mnHour", GKI18N.num(Number(sm.miners_last_hour) || 0));
        mnSet("mnDay", GKI18N.num(Number(sm.miners_24h) || 0));
        if (!bl.length) { mnSet("mnAvg", "—"); mnSet("mnAvgN", T("no figure per block right now")); mnSet("mnLast", "—"); mnSet("mnLastN", "\u00a0"); mnSet("mnRange", "—"); return; }
        var sum = 0, lo = Infinity, hi = 0;
        bl.forEach(function (b) { sum += b.miners; lo = Math.min(lo, b.miners); hi = Math.max(hi, b.miners); });
        var avg = sum / bl.length, last = bl[bl.length - 1];
        var one = { minimumFractionDigits: 1, maximumFractionDigits: 1 };
        mnSet("mnAvg", GKI18N.num(avg, one));
        mnSet("mnAvgN", Tn(bl.length, "over the last {n} block · between {lo} and {hi}", "over the last {n} blocks · between {lo} and {hi}", { lo: GKI18N.num(lo), hi: GKI18N.num(hi) }));
        mnSet("mnLast", GKI18N.num(last.miners));
        mnSet("mnLastN", Tn(last.shares, "block {h} · {n} share", "block {h} · {n} shares", { h: GKI18N.num(last.h) }));
        mnSet("mnRange", T("blocks {a} to {b}", { a: GKI18N.num(bl[0].h), b: GKI18N.num(last.h) }));
        var host = document.getElementById("mnChart");
        if (host && window.GKCharts) {
          var series = bl.map(function (b) { return { t: b.t, v: b.miners, h: b.h, note: Tn(b.shares, "{n} share", "{n} shares") }; });
          var opts = { kind: "bars", ordinal: true, clock: true, integer: true, fmt: mnFmt, height: 190, barMax: 12, target: avg, targetLabel: T("average {n}", { n: GKI18N.num(avg, one) }), label: T("Addresses with shares in each block of the last hour") };
          if (mnChart) mnChart.update(series, opts); else mnChart = GKCharts.chart(host, series, opts);
        }
      }).catch(function () {});
    };
    loadMiners();
    setInterval(function () { if (!document.hidden) loadMiners(); }, 30000);
  }
  var homeNet = document.getElementById("homeNet");
  if (homeNet && window.GKCharts) {
    var homeChart = null;
    var loadNet = function () {
      gk.api("/v1/stats?range=24h").then(function (s) {
        var series = (s.points || []).map(function (p) { return { t: p.t, v: p.hashrate, h: p.h }; });
        if (homeChart) homeChart.update(series);
        else homeChart = GKCharts.chart(document.getElementById("homeChart"), series, { kind: "area", fmt: GKCharts.fmtRate, label: T("Network hashrate, last 24 hours"), height: 170 });
        var sm = s.summary || {};
        document.getElementById("homeRate").textContent = gk.rate(sm.hashrate);
        document.getElementById("homeIssued").textContent = gk.gnr(sm.issued, 0);
        document.getElementById("homeLeft").textContent = gk.gnr(sm.remaining, 0);
        GKCharts.disc(document.getElementById("homeDisc"), Number(sm.issued || 0), Number(sm.max_supply || 21e14));
      }).catch(function () {});
    };
    loadNet();
    setInterval(function () { if (!document.hidden) loadNet(); }, 60000);
  }
  // Home: charts with a time range, the supply disc and the latest blocks.
  var homeDash = document.getElementById("homeDash");
  if (homeDash && window.GKCharts) {
    var hk = function (k, v) { homeDash.querySelectorAll('[data-kpi="' + k + '"]').forEach(function (e) { e.textContent = v; }); };
    var hd = GKCharts.dashboard(homeDash, function (r) { return gk.api("/v1/stats?range=" + r); }, function (s, pts) {
      var last = pts[pts.length - 1] || {};
      var avg = function (k) { return pts.length ? pts.reduce(function (a, p) { return a + Number(p[k] || 0); }, 0) / pts.length : 0; };
      hk("hashrate", gk.rate(s.hashrate));
      hk("shares", T("{n} avg", { n: GKI18N.num(avg("shares"), { minimumFractionDigits: 1, maximumFractionDigits: 1 }) }));
      hk("block_time", T("{n} s avg", { n: avg("block_time").toFixed(0) }));
      hk("difficulty", GKCharts.fmtNum(last.difficulty || 0));
      hk("issued", gk.gnr(s.issued, 0) + " GNR");
      hk("remaining", gk.gnr(s.remaining, 0) + " GNR");
      GKCharts.disc(document.getElementById("homeDisc"), Number(s.issued || 0), Number(s.max_supply || 21e14));
    });
    setInterval(function () { if (!document.hidden) hd.reload(); }, 120000);
  }
  var homeBlocks = document.getElementById("homeBlocks");
  if (homeBlocks) {
    var loadBlocks = function () {
      gk.api("/v1/blocks?count=6").then(function (bs) {
        homeBlocks.innerHTML = bs.map(function (b) {
          var h = Number(b.height), tx = Number(b.txs) || 0, sh = Number(b.shares) || 0;
          return '<a href="' + GKI18N.path("/explorer") + "#/block/" + h + '"><b>#' + GKI18N.num(h) + "</b><span>" + gk.ago(b.timestamp) + "</span><span>" + Tn(sh, "{n} share", "{n} shares") +
            "</span><span>" + T("{n} tx", { n: tx }) + "</span><em>" + gk.gnr((Number(b.subsidy) || 0) + (Number(b.fees) || 0), 2) + " GNR</em></a>";
        }).join("");
      }).catch(function () {});
    };
    loadBlocks();
    setInterval(function () { if (!document.hidden) loadBlocks(); }, 30000);
  }
  if (window.GKCharts) GKCharts.tilt(".tilt-card");

  var h = document.getElementById("sHeight");
  if (h && !homeMap) {
    var load = function () {
      gk.api("/v1/info").then(function (i) {
        h.textContent = GKI18N.num(i.height);
        document.getElementById("sSupply").textContent = gk.gnr(i.supply, 0);
        document.getElementById("sRate").textContent = gk.rate(i.hashrate);
        gk.difficulty(i);
        var lt = document.getElementById("liveText");
        if (lt) lt.textContent = (i.network === "mainnet" ? T("Mainnet is live · block {h}", { h: GKI18N.num(i.height) }) : T("Testnet is live · block {h}", { h: GKI18N.num(i.height) }));
      }).catch(function () {
        var d = document.getElementById("liveDot");
        if (d) { d.classList.remove("ok", "live"); d.classList.add("warn"); }
        var lt = document.getElementById("liveText");
        if (lt) lt.textContent = T("Network status unavailable");
      });
    };
    load();
    setInterval(function () { if (!document.hidden) load(); }, 30000);
  }
})();
