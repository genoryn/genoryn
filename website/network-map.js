/* genoryn.io/network-map: the live 3D map of the network, from the node's /v1/netmap
   snapshot (one a minute), with its figures beside it. */
(function () {
  var num = function (v) { return GKI18N.num(v); };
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
    if (i.what === "peer") return "<b>" + e(T("Node")) + "</b> " + e(i.id) + "<br>" + e(i.agent || "") + "<br>" + e(T("at block {h}", { h: num(i.height) })) + " · " + e(i.inbound ? T("connected to genoryn.io") : T("genoryn.io connected to it"));
    if (i.what === "node") return "<b>genoryn.io</b><br>" + e(i.agent || "") + "<br>" + e(Tn(i.peers || 0, "{n} node connected", "{n} nodes connected"));
    if (kind === "tip") return "<b>" + e(T("Block {h}", { h: num(i.height) })) + "</b><br>" + e(Tn(i.payouts_total || 0, "paid {n} address", "paid {n} addresses")) + "<br>" + e(Tn((i.shares || []).length, "{n} miner sent shares", "{n} miners sent shares"));
    return "";
  };
  var map = GKNetMap.mount(host, { me: { nodeLabel: "genoryn.io" }, describe: describe, aria: T("Live map of the Genoryn network") });
  var at = 0;
  function load() {
    Promise.all([gk.api("/v1/netmap"), gk.api("/v1/info").catch(function () { return null; })]).then(function (r) {
      var d = r[0], info = r[1];
      at = d.at || Date.now() / 1000;
      map.update(d);
      var t = d.tip || {};
      $("nmTip").textContent = t.height != null ? "#" + num(t.height) : "—";
      $("nmTipT").textContent = t.time ? ago(Date.now() / 1000 - t.time) : "";
      $("nmPeers").textContent = num(d.peers_total || 0);
      var newer = (d.peers || []).filter(function (p) { return p.agent === (d.node && d.node.agent); }).length;
      $("nmPeersT").textContent = T("{n} on the latest version", { n: num(newer) });
      // Nodes that met this node in the last 24 hours (nodes from 1.0.66 count them).
      if ($("nmMet")) { $("nmMet").textContent = d.nodes_24h ? num(Math.max(d.nodes_24h, d.peers_total || 0)) : "—"; $("nmMetT").textContent = d.nodes_24h ? T("in the last {h} hours", { h: num(d.nodes_hours || 24) }) : ""; }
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
    }).catch(function () { $("nmUpd").textContent = T("The node did not answer; trying again in a minute."); });
  }
  setInterval(function () {
    if (!at) return;
    var next = Math.max(0, 60 - Math.round(Date.now() / 1000 - at));
    $("nmUpd").textContent = T("live · next update in {n} s", { n: next });
  }, 1000);
  load();
  setInterval(function () { if (!document.hidden) load(); }, 60000);
})();
