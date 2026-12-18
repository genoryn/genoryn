/* genoryn.io/network-map: the live 3D map of the network, from the node's /v1/netmap
   snapshot (one a minute), with its figures beside it and the network's health under it. */
(function () {
  var num = function (v, o) { return GKI18N.num(v, o); };
  var $ = function (id) { return document.getElementById(id); };
  var host = $("nmView");
  if (!host || !window.GKNetMap) return;
  var e = function (s) { return String(s).replace(/[&<>"']/g, function (c) { return { "&": "&amp;", "<": "&lt;", ">": "&gt;", "\"": "&quot;", "'": "&#39;" }[c]; }); };
  var gnr = function (v) { return num(Math.round(v / 1e6) / 100) + " GNR"; };
  var ago = function (s) { return s < 90 ? T("{n} s ago", { n: Math.max(0, Math.round(s)) }) : s < 5400 ? T("{n} min ago", { n: Math.round(s / 60) }) : T("{n} h ago", { n: Math.round(s / 3600) }); };
  var describe = function (i, kind) {
    if (!i) return "";
    if (i.what === "miner") return "<b>" + e(T("Miner")) + "</b> " + e(i.id) + "<br>" + e(Tn(i.shares, "{n} share", "{n} shares")) + " · " + e(Tn(i.blocks, "{n} block found", "{n} blocks found")) + "<br>" + e(T("last seen in block {h}", { h: num(i.last) }));
    if (i.what === "paid") return "<b>" + e(T("Paid by the latest block")) + "</b> " + e(i.id) + (i.value ? "<br>" + e(gnr(i.value)) : "");
    if (i.what === "peer") return "<b>" + e(T("Node")) + "</b> " + e(i.id) + "<br>" + e(i.agent || "") + "<br>" + e(T("at block {h}", { h: num(i.height) })) + " · " + e(i.inbound ? T("connected to genoryn.io") : T("genoryn.io connected to it")) +
      (lag[i.id] === false ? "<br>" + e(T("was at the tip when it connected")) : lag[i.id] ? "<br>" + e(T("was behind when it connected")) : "");
    if (i.what === "node") return "<b>genoryn.io</b><br>" + e(i.agent || "") + "<br>" + e(Tn(i.peers || 0, "{n} node connected", "{n} nodes connected"));
    if (kind === "tip") return "<b>" + e(T("Block {h}", { h: num(i.height) })) + "</b><br>" + e(Tn(i.payouts_total || 0, "paid {n} address", "paid {n} addresses")) + "<br>" + e(Tn((i.shares || []).length, "{n} miner sent shares", "{n} miners sent shares"));
    return "";
  };
  var map = GKNetMap.mount(host, { me: { nodeLabel: "genoryn.io" }, describe: describe, rings: true, aria: T("Live map of the Genoryn network") });
  // Use the native viewport when available, with an in-page alternative on mobile.
  var stage = $("networkViewport"), expand = $("nmExpand"), modal = false, saved = [];
  function expanded(on, fallback) {
    modal = on && fallback;
    stage.classList.toggle("expanded", on);
    document.documentElement.classList.toggle("network-expanded", on);
    expand.setAttribute("aria-pressed", String(on));
    expand.title = on ? T("Exit full screen") : T("Full screen");
    expand.setAttribute("aria-label", expand.title);
    expand.querySelector("path").setAttribute("d", on ? "M6 2v4H2m8-4v4h4m0 4h-4v4m-8-4h4v4" : "M2 6V2h4m4 0h4v4m0 4v4h-4m-4 0H2v-4");
    saved.forEach(function (el) { el.inert = false; });
    saved = [];
    if (modal) {
      for (var p = stage; p && p !== document.body; p = p.parentElement) {
        Array.from(p.parentElement.children).forEach(function (el) {
          if (el !== p && !el.inert) { saved.push(el); el.inert = true; }
        });
      }
    }
    expand.focus({preventScroll:true});
    if (!on) stage.scrollIntoView({block:"nearest"});
  }
  expand.addEventListener("click", async function () {
    if (document.fullscreenElement === stage) {
      try { await document.exitFullscreen(); } catch (_) { /* Esc is still available. */ }
      return;
    }
    if (modal) { expanded(false, false); return; }
    if (document.fullscreenEnabled && stage.requestFullscreen) {
      try { await stage.requestFullscreen(); return; } catch (_) { /* Use the in-page view. */ }
    }
    expanded(true, true);
  });
  document.addEventListener("fullscreenchange", function () { expanded(document.fullscreenElement === stage, false); });
  document.addEventListener("keydown", function (event) {
    if (modal && event.key === "Escape") { event.preventDefault(); expanded(false, false); }
  });
  var at = 0, miners = 0, lag = {};
  // The strong miners of the network, estimated from its hashrate, kept live.
  gk.liveComputers("nmComp", function () { return miners; });

  /* The map's own buttons, for screens without a wheel. */
  document.querySelector(".nm-ctl").addEventListener("click", function (ev) {
    var b = ev.target.closest("button[data-z]");
    if (!b) return;
    var z = b.getAttribute("data-z");
    if (z === "reset") map.reset(); else map.zoomBy(z === "in" ? 0.82 : 1.22);
  });
  var hint = document.querySelector(".nm-hint");
  if (hint) {
    var hide = function () { hint.classList.add("gone"); };
    host.addEventListener("pointerdown", hide, { once: true });
    setTimeout(hide, 12000);
  }

  /* The network's health: only what the snapshot already holds, read in the page. */
  var nh = $("nh"), nhRate = null, nhBt = null, rate = 1 / 60, rateAt = 0, last = null;
  var latest = (nh && nh.getAttribute("data-latest")) || "";
  // Many nodes connect behind and catch up (a wallet's node starts behind when the wallet is
  // opened after a while), so only when half of them were behind does it say something.
  var LAGGING = 0.5;
  function ver(a) { var m = /^([a-z-]+)\/(\d+)\.(\d+)\.(\d+)$/.exec(a || ""); return m ? { name: m[1], v: m[2] + "." + m[3] + "." + m[4], n: (+m[2]) * 1e6 + (+m[3]) * 1e3 + (+m[4]) } : null; }
  var vkey = function (a) { var x = ver(a); return x ? (x.name === "kryptond" ? "" : x.name + " ") + x.v : "other"; };
  var share = function (n, all) { var p = all ? n / all * 100 : 0; return p > 0 && p < 1 ? "<1 %" : num(Math.round(p)) + " %"; };
  var dur = function (s) { s = Math.max(0, Math.round(s)); return s < 90 ? T("{n} s", { n: num(s) }) : T("{n} min", { n: num(s / 60, { maximumFractionDigits: 1 }) }); };
  var set = function (id, v) { var x = $(id); if (x && x.textContent !== v) x.textContent = v; };
  // Blocks a second over the last day, from the hashrate history (one block a minute otherwise).
  function loadRate() {
    if (Date.now() - rateAt < 300000 && nhRate) return Promise.resolve();
    return gk.api("/v1/stats?range=24h").then(function (s) {
      rateAt = Date.now();
      var pts = (s.points || []).filter(function (p) { return p && isFinite(p.t) && isFinite(p.h); });
      if (pts.length > 1) {
        var a = pts[0], b = pts[pts.length - 1];
        if (b.t - a.t > 3600 && b.h > a.h) rate = (b.h - a.h) / (b.t - a.t);
      }
      var series = (s.points || []).map(function (p) { return { t: p.t, v: p.hashrate, h: p.h }; });
      var host = $("nhRateChart");
      if (host && window.GKCharts && series.length) {
        var o = { kind: "area", fmt: GKCharts.fmtRate, label: T("Network hashrate, last 24 hours"), height: 130 };
        if (nhRate) nhRate.update(series, o); else nhRate = GKCharts.chart(host, series, o);
      }
    }).catch(function () {});
  }
  // A node says its height once, when it connects (`since`, to the hour). It was at the tip if
  // that height is no lower than the chain could have been at the start of that hour, give
  // or take what chance does to the number of blocks in that time.
  function behind(p, H, now) {
    var t = p.since > 0 && p.since <= now ? now - p.since : 0, n = t * rate;
    return p.height < H - n - (3 + 2 * Math.sqrt(n));
  }
  function rows(id, list) {
    $(id).innerHTML = list.map(function (r) {
      var inner = "<i" + (r.ring ? " class=\"ring\"" : "") + " style=\"opacity:" + r.op + "\"></i><span>" + e(r.k) + (r.tag ? "<small>" + e(r.tag) + "</small>" : "") + "</span><b>" + e(r.v) + (r.sub ? "<small>" + e(r.sub) + "</small>" : "") + "</b>";
      return r.hl ? "<button type=\"button\" class=\"nh-row\" data-hl=\"" + e(r.hl) + "\" aria-pressed=\"" + (r.hl === pinnedHl) + "\">" + inner + "</button>" : "<div class=\"nh-row\">" + inner + "</div>";
    }).join("");
  }
  function bar(id, parts) {
    $(id).innerHTML = parts.filter(function (p) { return p.n > 0; }).map(function (p) { return "<i style=\"flex-grow:" + p.n + ";opacity:" + p.op + "\"></i>"; }).join("");
  }
  // Which points of the map a line of the panel stands for.
  var pick = function (hl) {
    if (!hl) return null;
    var k = hl.slice(2);
    if (hl[0] === "v") return function (i) { return (i.what === "peer" || i.what === "node") && (k === "old" ? oldKeys[vkey(i.agent)] : vkey(i.agent) === k); };
    return function (i) { return i.what === "peer" && lag[i.id] === (k === "behind"); };
  };
  var oldKeys = {}, pinnedHl = null;
  if (nh) {
    var show = function (hl) { map.highlight(pick(hl || pinnedHl)); };
    nh.addEventListener("pointerover", function (ev) { var r = ev.target.closest("button.nh-row"); if (r && ev.pointerType === "mouse") show(r.getAttribute("data-hl")); });
    nh.addEventListener("pointerout", function (ev) { var r = ev.target.closest("button.nh-row"); if (r && ev.pointerType === "mouse" && !r.contains(ev.relatedTarget)) show(null); });
    nh.addEventListener("focusin", function (ev) { var r = ev.target.closest("button.nh-row"); if (r) show(r.getAttribute("data-hl")); });
    nh.addEventListener("focusout", function () { show(null); });
    nh.addEventListener("click", function (ev) {
      var r = ev.target.closest("button.nh-row");
      if (!r) return;
      var hl = r.getAttribute("data-hl");
      pinnedHl = pinnedHl === hl ? null : hl;
      nh.querySelectorAll("button.nh-row").forEach(function (b) { b.setAttribute("aria-pressed", String(b.getAttribute("data-hl") === pinnedHl)); });
      show(null);
      // On a phone the map is above: bring it into view to show what was picked.
      if (pinnedHl && window.innerWidth < 1000) { var v = document.querySelector(".nm-view").getBoundingClientRect(); if (v.bottom < 60) document.querySelector(".nm-view").scrollIntoView({ behavior: "smooth", block: "start" }); }
    });
  }
  function health(d, info) {
    if (!nh) return;
    var H = (d.node && d.node.height) || (d.tip && d.tip.height) || 0, now = d.at || Date.now() / 1000;
    var peers = (d.peers || []).filter(function (p) { return p && typeof p === "object"; }), all = peers.length;
    var top = Math.max(ver(latest) ? ver(latest).n : 0, ver(d.node && d.node.agent) ? ver(d.node.agent).n : 0);
    var topName = top ? Math.floor(top / 1e6) + "." + Math.floor(top / 1e3) % 1e3 + "." + top % 1e3 : "";

    // Versions.
    var by = {}, newest = 0;
    lag = {};
    var lagN = 0, gaps = [];
    peers.forEach(function (p) {
      var k = vkey(p.agent), x = ver(p.agent);
      (by[k] = by[k] || { k: k, n: 0, num: x ? x.n : -1 }).n++;
      if (x && top && x.n >= top) newest++;
      var b = behind(p, H, now);
      lag[p.id] = b;
      if (b) { lagN++; gaps.push(Math.max(1, Math.round(H - (now - p.since) * rate - p.height))); }
    });
    var groups = Object.keys(by).map(function (k) { return by[k]; }).sort(function (a, b) { return b.num - a.num || b.n - a.n; });
    var shown = groups.slice(0, 5), rest = groups.slice(5), restN = rest.reduce(function (a, g) { return a + g.n; }, 0);
    oldKeys = {};
    rest.forEach(function (g) { oldKeys[g.k] = true; });
    var shade = function (i, g) { return g.num >= top && top ? 1 : Math.max(0.22, 0.7 - i * 0.12); };
    var vrows = shown.map(function (g, i) {
      return { k: g.k === "other" ? T("Other software") : g.k, tag: top && g.num >= top ? (g.num > top ? T("newer") : T("latest")) : "", v: share(g.n, all), op: shade(i, g), hl: "v:" + g.k };
    });
    if (restN) vrows.push({ k: Tn(rest.length, "{n} older version", "{n} older versions"), v: share(restN, all), op: 0.18, hl: "v:old" });
    set("nhVer", all ? share(newest, all) : "—");
    set("nhVerT", topName ? T("run the latest version, {v}", { v: topName }) : T("run the latest version"));
    bar("nhVerBar", vrows.map(function (r, i) { return { n: i < shown.length ? shown[i].n : restN, op: r.op }; }));
    rows("nhVerRows", all ? vrows : [{ k: T("No node is connected to genoryn.io right now."), v: "", op: 0 }]);

    // Agreement on the tip.
    var okN = all - lagN;
    gaps.sort(function (a, b) { return a - b; });
    var gap = gaps.length ? gaps[Math.floor(gaps.length / 2)] : 0;
    set("nhTip", all ? share(okN, all) : "—");
    bar("nhTipBar", [{ n: okN, op: 1 }, { n: lagN, op: 0.3 }]);
    rows("nhTipRows", all ? [
      { k: T("At the tip"), v: share(okN, all), op: 1, hl: "t:ok" },
      { k: T("Behind"), v: share(lagN, all), sub: lagN ? Tn(gap, "typically {n} block", "typically {n} blocks", { n: num(gap) }) : "", op: 0.3, hl: "t:behind" },
      { k: T("genoryn.io is at block"), v: "#" + num(H), op: 1, ring: true }
    ] : []);

    // Block time: the gaps between the latest blocks.
    var bl = (d.blocks || []).filter(function (b) { return b && isFinite(b.time) && isFinite(b.height); }).sort(function (a, b) { return b.height - a.height; });
    var gapsB = [], avg = 0;
    for (var i = 0; i + 1 < bl.length; i++) gapsB.unshift({ t: bl[i].time, v: Math.max(0, bl[i].time - bl[i + 1].time), h: bl[i].height });
    if (gapsB.length) avg = Math.max(0, bl[0].time - bl[bl.length - 1].time) / gapsB.length;
    set("nhBt", gapsB.length ? dur(avg) : "—");
    set("nhBtT", gapsB.length ? Tn(gapsB.length, "on average over the latest {n} block · 1 min expected", "on average over the latest {n} blocks · 1 min expected", { n: num(gapsB.length) }) : T("on average over the latest blocks"));
    var bhost = $("nhBtChart");
    if (bhost && window.GKCharts && gapsB.length) {
      var o = { kind: "bars", ordinal: true, clock: true, height: 130, barMax: 16, target: 60, targetLabel: T("1 min expected"), fmt: function (v, axis) { return axis ? T("{n} s", { n: num(Math.round(v)) }) : dur(v); }, label: T("Time between the latest blocks") };
      var series = gapsB.map(function (g) { return { t: g.t, v: g.v, h: g.h, note: T("block {h}", { h: num(g.h) }) }; });
      if (nhBt) nhBt.update(series, o); else nhBt = GKCharts.chart(bhost, series, o);
    }
    var vs = gapsB.map(function (g) { return g.v; });
    last = { tip: d.tip && d.tip.time, now: now, got: Date.now() / 1000 };
    rows("nhBtRows", gapsB.length ? [
      { k: T("Last block"), v: "", op: 1, ring: true },
      { k: T("Shortest and longest gap"), v: dur(Math.min.apply(null, vs)) + " · " + dur(Math.max.apply(null, vs)), op: 0.4, ring: true }
    ] : []);
    tick();

    // Mining power: the hashrate of the node, and the estimate the side panel keeps live.
    if (info && window.GKCharts) set("nhRate", GKCharts.fmtRate(info.hashrate));

    // The overall state, worst first.
    var age = tipAge(), lagS = all ? lagN / all : 0, newS = all ? newest / all : 1;
    var catching = info && Number(info.best_peer_height) > Number(info.height) + 3;
    var checks = [
      { t: T("New blocks"), s: age > 900 ? "bad" : age > 300 ? "warn" : "ok" },
      { t: T("Block time"), s: !gapsB.length ? "wait" : avg > 150 ? "warn" : "ok" },
      { t: T("Nodes at the tip"), s: !all ? "wait" : lagS >= LAGGING ? "warn" : "ok" },
      { t: T("genoryn.io in step"), s: !info ? "wait" : catching ? "warn" : "ok" },
      { t: T("Latest version"), s: !all ? "wait" : newS < 0.5 ? "warn" : "ok" }
    ];
    $("nhChecks").innerHTML = checks.filter(function (c) { return c.s !== "wait"; }).map(function (c) { return "<li data-s=\"" + c.s + "\">" + e(c.t) + "</li>"; }).join("");
    if (pinnedHl && !nh.querySelector("button.nh-row[data-hl=\"" + pinnedHl.replace(/["\\]/g, "") + "\"]")) { pinnedHl = null; map.highlight(null); }
    var st, why;
    if (age > 900) { st = ["bad", T("No new block for {n} min", { n: num(Math.floor(age / 60)) })]; why = T("A block normally comes about once a minute. A long pause happens when much of the mining stops; the chain goes on as soon as a block is found."); }
    else if (catching) { st = ["warn", T("genoryn.io is catching up")]; why = T("Other nodes have shown blocks that genoryn.io has not added yet, so these figures may be a few blocks late."); }
    else if (gapsB.length && avg > 150) { st = ["warn", T("Blocks are slow")]; why = T("The latest blocks took {t} each on average, against one minute expected. That happens when the hashrate drops, until the difficulty follows.", { t: dur(avg) }); }
    else if (all && lagS >= LAGGING) { st = ["warn", T("Some nodes are behind")]; why = T("{p} of the nodes connected to genoryn.io were behind the chain when they connected. Most are new nodes still downloading the chain; they catch up by themselves.", { p: share(lagN, all) }); }
    else if (all && newS < 0.5) { st = ["warn", T("Many nodes run an older version")]; why = T("Only {p} of the nodes connected to genoryn.io run the latest version. The others miss the latest fixes until they update.", { p: share(newest, all) }); }
    else { st = ["ok", T("Healthy")]; why = all ? T("Blocks come every {t} on average, and {p} of the nodes connected to genoryn.io were at the tip when they connected.", { t: dur(avg || 60), p: share(okN, all) }) : T("Blocks come every {t} on average.", { t: dur(avg || 60) }); }
    state(st[0], st[1], why);
  }
  function state(s, title, why) {
    $("nhBox").setAttribute("data-s", s);
    $("nmChip").setAttribute("data-s", s);
    set("nhState", title);
    set("nhWhy", why);
    set("nmChipT", title);
  }
  // Seconds since the latest block, by the node's clock (the snapshot's time), so a computer
  // whose clock is off does not see the chain stopped.
  function tipAge() { return last && last.tip ? Math.max(0, last.now - last.tip + (Date.now() / 1000 - last.got)) : 0; }
  function tick() {
    var r = document.querySelector("#nhBtRows .nh-row b");
    if (r && last && last.tip) { var t = ago(tipAge()); if (r.textContent !== t) r.textContent = t; }
  }
  // The strong miners, as the side panel shows them (one estimate, one source).
  var comp = $("nmComp");
  if (comp && $("nhComp")) {
    var copy = function () { set("nhComp", comp.textContent); };
    copy();
    if (window.MutationObserver) new MutationObserver(copy).observe(comp, { childList: true, characterData: true, subtree: true });
  }

  function load() {
    Promise.all([gk.api("/v1/netmap"), gk.api("/v1/info").catch(function () { return null; }), loadRate()]).then(function (r) {
      var d = r[0], info = r[1];
      at = d.at || Date.now() / 1000;
      var t = d.tip || {};
      $("nmTip").textContent = t.height != null ? "#" + num(t.height) : "—";
      $("nmTipT").textContent = t.time ? ago(Date.now() / 1000 - t.time) : "";
      miners = d.miners_total || 0;
      $("nmMiners").textContent = num(d.miners_total || 0);
      $("nmMinersT").textContent = T("in the last {n} blocks", { n: num(d.window || 60) });
      $("nmPaid").textContent = num(t.payouts_total || 0);
      $("nmPaidT").textContent = Tn(t.payouts_total || 0, "address", "addresses");
      if (info && window.GKCharts) $("nmRate").textContent = GKCharts.fmtRate(info.hashrate);
      $("nmTop").innerHTML = (d.miners || []).slice(0, 8).map(function (m) {
        return "<li><code>" + e(m.id) + "</code><span>" + e(Tn(m.shares, "{n} share", "{n} shares")) + (m.blocks ? " · " + e(Tn(m.blocks, "{n} block", "{n} blocks")) : "") + "</span></li>";
      }).join("") || "<li class=\"muted\">" + e(T("No miner in the last hour.")) + "</li>";
      $("nmBlocks").innerHTML = (d.blocks || []).slice(0, 8).map(function (b) {
        return "<li><a href=\"/explorer#/block/" + encodeURIComponent(b.height) + "\">#" + e(num(b.height)) + "</a><code>" + e(b.miner) + "</code><span>" + e(Tn(b.payouts, "{n} payout", "{n} payouts")) + "</span></li>";
      }).join("");
      try { health(d, info); } catch (x) { state("wait", T("Network health"), T("The figures could not be read from this snapshot.")); }
      map.update(d);
    }).catch(function () {
      $("nmUpd").textContent = T("The node did not answer; trying again in a minute.");
      state("wait", T("No answer"), T("The node did not answer; trying again in a minute."));
    });
  }
  setInterval(function () {
    tick();
    if (!at) return;
    var next = Math.max(0, 60 - Math.round(Date.now() / 1000 - at));
    $("nmUpd").textContent = T("live · next update in {n} s", { n: next });
  }, 1000);
  load();
  setInterval(function () { if (!document.hidden) load(); }, 60000);
})();
