/* The network map: the Genoryn network as a live 3D graph (WebGL, no library), from a node's
   /v1/netmap snapshot. The latest block sits in the middle; the miners of the last blocks
   around it (bigger the more they mined), the addresses the block paid further out, and the
   node with its peers beside it. A new snapshot comes once a minute: points that join light
   up, points that leave fade. In the site's black and white: points glow softly and grow dim
   with distance, lines curve like nerves and fade toward their ends, signals run along them,
   the latest block and the node shine, and a new block sends a ring and a burst of signals out
   of the middle. Faint stars behind give the depth away while it turns. Only you are green.

   GKNetMap.mount(el, {mini, zoom, mode: "network" | "miners", me: {owner, node}, labels, onSelect, onHover,
   onEvent, center, dist, rings}) returns {update(data), setMode(m), setMe(me), highlight(fn), zoomBy(f),
   reset(), destroy(), size()}. highlight(fn) keeps the points for which fn(info, kind) is true
   bright and dims the rest (null: all bright). Without WebGL it draws in 2D. */
(function () {
  "use strict";
  // Shades of white, as genoryn.io; green is kept for you alone.
  var COL = {
    tip: [1, 1, 1], hub: [0.92, 0.92, 0.92], peer: [0.72, 0.72, 0.72], old: [0.42, 0.42, 0.42],
    miner: [0.80, 0.80, 0.80], top: [0.97, 0.97, 0.97], payee: [0.55, 0.55, 0.55], me: [0.24, 1.0, 0.52]
  };
  var GREEN = COL.me, WHITE = [1, 1, 1];
  var motion = window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)");

  function hash(s) { var h = 2166136261; for (var i = 0; i < s.length; i++) { h ^= s.charCodeAt(i); h = Math.imul(h, 16777619); } return h >>> 0; }
  // Keep the identity angle stable between snapshots. Distinct radial tracks
  // separate mining weight, payouts and peer direction without inventing links.
  function spot(id, r, cx, cy, cz) {
    var h = hash(id), th = 2 * Math.PI * (h & 65535) / 65536;
    var depth = ((h >>> 16) / 65535 - 0.5) * 0.19;
    return [cx + r * Math.cos(th), cy + r * Math.sin(th), cz + depth + 0.14 * r * Math.sin(th * 2)];
  }
  function verNum(a) { var m = /(\d+)\.(\d+)\.(\d+)/.exec(a || ""); return m ? (+m[1]) * 1e6 + (+m[2]) * 1e3 + (+m[3]) : 0; }

  /* The graph a snapshot stands for: nodes with their target places, and edges. */
  // What a node sent, kept to what an honest one sends: as many points at most, ids as short
  // text, numbers as numbers. A node that sends more, or something else, cannot slow the
  // page or break the drawing.
  function clean(d) {
    d = d && typeof d === "object" ? d : {};
    var str = function (x) { return String(x == null ? "" : x).slice(0, 64); };
    var num = function (x) { x = Number(x); return isFinite(x) ? x : 0; };
    var list = function (a, n) { return Array.isArray(a) ? a.slice(0, n).filter(function (x) { return x && typeof x === "object"; }) : []; };
    var t = d.tip && typeof d.tip === "object" ? d.tip : null, n = d.node && typeof d.node === "object" ? d.node : {};
    return {
      at: num(d.at), every_secs: num(d.every_secs), network: str(d.network), window: num(d.window),
      peers_total: num(d.peers_total), miners_total: num(d.miners_total), nodes_24h: num(d.nodes_24h), nodes_hours: num(d.nodes_hours),
      node: { agent: str(n.agent), height: num(n.height), peers: num(n.peers), inbound: num(n.inbound) },
      peers: list(d.peers, 400).map(function (p) { return { id: str(p.id), agent: str(p.agent), height: num(p.height), inbound: !!p.inbound, since: num(p.since) }; }),
      miners: list(d.miners, 300).map(function (m) { return { id: str(m.id), shares: num(m.shares), blocks: num(m.blocks), last: num(m.last) }; }),
      blocks: list(d.blocks, 12).map(function (b) { return { height: num(b.height), time: num(b.time), miner: str(b.miner), shares: num(b.shares), payouts: num(b.payouts), txs: num(b.txs) }; }),
      tip: t ? { height: num(t.height), hash: str(t.hash), time: num(t.time), miner: str(t.miner), txs: num(t.txs), payouts_total: num(t.payouts_total),
        shares: list(t.shares, 300).map(function (x) { return { miner: str(x.miner), n: num(x.n) }; }),
        payouts: list(t.payouts, 200).map(function (x) { return { to: str(x.to), value: num(x.value) }; }) } : null,
      me: d.me
    };
  }
  function graph(d, mode, me) {
    d = clean(d);
    var nodes = [], edges = [], by = {};
    var add = function (n) { if (by[n.id]) return by[n.id]; by[n.id] = n; nodes.push(n); return n; };
    var tip = d.tip || {}, hubV = verNum(d.node && d.node.agent);
    add({ id: "tip", kind: "tip", label: tip.height != null ? "#" + tip.height : "", size: 20, pos: [0, 0, 0], info: tip });
    var mine = function (id) { return me && me.owner && id === me.owner; };
    var miners = (d.miners || []).slice(0, mode === "miners" ? 300 : 160), most = 1;
    miners.forEach(function (m) { most = Math.max(most, m.shares + 32 * m.blocks); });
    miners.forEach(function (m, i) {
      var w = (m.shares + 32 * m.blocks) / most, r = (mode === "miners" ? 1.32 : 1) * (i < 5 ? 0.31 : w >= 0.12 ? 0.50 : 0.71);
      var n = add({ id: "o:" + m.id, kind: mine(m.id) ? "me" : i < 5 ? "top" : "miner", label: mine(m.id) ? (me.youMining || "You, mining") : i < 5 ? m.id.slice(0, 8) : "", size: 5 + 11 * Math.sqrt(w), pos: spot(m.id, r, 0, 0, 0), info: { what: "miner", id: m.id, shares: m.shares, blocks: m.blocks, last: m.last } });
      n.rank = i;
      edges.push({ a: "tip", b: n.id, w: 0.15 + 0.5 * w, pulse: false });
    });
    if (mode !== "miners") {
      (tip.payouts || []).forEach(function (p) {
        var id = "o:" + p.to, n = by[id];
        if (!n) n = add({ id: id, kind: mine(p.to) ? "me" : "payee", label: mine(p.to) ? (me.youPaid || "You, paid") : "", size: 4.5, pos: spot(p.to, 0.94, 0, 0, 0), info: { what: "paid", id: p.to } });
        n.info.value = (n.info.value || 0) + p.value;
        edges.push({ a: "tip", b: id, w: 0.35, pulse: true });
      });
      var hc = [-1.25, 0.1, 0.25];
      add({ id: "hub", kind: me && me.hubIsMe ? "me" : "hub", label: me && me.nodeLabel ? me.nodeLabel : "node", size: 12, pos: hc, info: { what: "node", agent: d.node && d.node.agent, peers: d.peers_total, height: d.node && d.node.height } });
      edges.push({ a: "hub", b: "tip", w: 0.7, pulse: false });
      (d.peers || []).forEach(function (p) {
        var old = hubV && verNum(p.agent) && verNum(p.agent) < hubV;
        add({ id: "p:" + p.id, kind: old ? "old" : "peer", label: "", size: 5.5, pos: spot(p.id, (p.inbound ? 0.53 : 0.36) + ((hash(p.id) >>> 14) % 3 - 1) * 0.042, hc[0], hc[1], hc[2]), info: { what: "peer", id: p.id, agent: p.agent, height: p.height, inbound: p.inbound, since: p.since } });
        edges.push({ a: "hub", b: "p:" + p.id, w: 0.25, pulse: false });
      });
      if (me && me.node) {
        add({ id: "you", kind: "me", label: me.you || "You", size: 11, pos: [hc[0] - 0.35, hc[1] + 0.45, hc[2] + 0.2], info: { what: "you" } });
        edges.push({ a: "hub", b: "you", w: 0.9, pulse: true });
      }
    }
    return { nodes: nodes, edges: edges };
  }

  /* 4×4 matrices, column-major. */
  function persp(fov, asp, n, f) { var t = 1 / Math.tan(fov / 2); return [t / asp, 0, 0, 0, 0, t, 0, 0, 0, 0, (f + n) / (n - f), -1, 0, 0, 2 * f * n / (n - f), 0]; }
  function mul(a, b) { var o = new Array(16); for (var c = 0; c < 4; c++) for (var r = 0; r < 4; r++) { var s = 0; for (var k = 0; k < 4; k++) s += a[k * 4 + r] * b[c * 4 + k]; o[c * 4 + r] = s; } return o; }
  function view(yaw, pitch, dist, pv) {
    var cy = Math.cos(yaw), sy = Math.sin(yaw), cp = Math.cos(pitch), sp = Math.sin(pitch);
    var ry = [cy, 0, -sy, 0, 0, 1, 0, 0, sy, 0, cy, 0, 0, 0, 0, 1];
    var rx = [1, 0, 0, 0, 0, cp, sp, 0, 0, -sp, cp, 0, 0, 0, 0, 1];
    var tr = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, pv ? 0 : 0.35, 0, -dist, 1];
    var m = mul(tr, mul(rx, ry));
    // Turning around `pv` instead of the middle of the model.
    return pv ? mul(m, [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, -pv[0], -pv[1], -pv[2], 1]) : m;
  }
  function apply(m, p) {
    var x = p[0], y = p[1], z = p[2];
    var w = m[3] * x + m[7] * y + m[11] * z + m[15];
    return [(m[0] * x + m[4] * y + m[8] * z + m[12]) / w, (m[1] * x + m[5] * y + m[9] * z + m[13]) / w, w];
  }

  function shader(gl, type, src) { var s = gl.createShader(type); gl.shaderSource(s, src); gl.compileShader(s); return s; }
  function program(gl, vs, fs) {
    var p = gl.createProgram();
    gl.attachShader(p, shader(gl, gl.VERTEX_SHADER, vs)); gl.attachShader(p, shader(gl, gl.FRAGMENT_SHADER, fs));
    gl.linkProgram(p);
    return gl.getProgramParameter(p, gl.LINK_STATUS) ? p : null;
  }
  // A point is a bright core in a soft halo (its sprite is about twice the core); with g on,
  // only a wide soft glow. Points further away are smaller (perspective) and dimmer (fog:
  // fog.x is where it starts, fog.y where it is deepest).
  var PV = "attribute vec3 p;attribute float s;attribute vec4 c;uniform mat4 m;uniform float k;uniform vec2 fog;varying vec4 v;" +
    "void main(){vec4 q=m*vec4(p,1.0);gl_Position=q;gl_PointSize=max(2.0,1.9*s*k/q.w);" +
    "float f=clamp((fog.y-q.w)/(fog.y-fog.x),0.3,1.0);v=vec4(c.rgb*(0.65+0.35*f),c.a*f);}";
  var PF = "precision mediump float;varying vec4 v;uniform float g;void main(){float r=length(gl_PointCoord-0.5)*2.0;if(r>1.0)discard;" +
    "vec3 col=v.rgb;float a;if(g>0.5){a=exp(-r*r*3.4)*(1.0-r)*v.a;}else{float core=smoothstep(0.32,0.18,r);float glow=exp(-r*r*4.6)*0.6;a=max(core,glow)*v.a;col=mix(v.rgb,vec3(1.0),core*0.3);}" +
    "gl_FragColor=vec4(col*a,a);}";
  var LV = "attribute vec3 p;attribute vec4 c;uniform mat4 m;uniform vec2 fog;varying vec4 v;" +
    "void main(){vec4 q=m*vec4(p,1.0);gl_Position=q;float f=clamp((fog.y-q.w)/(fog.y-fog.x),0.15,1.0);v=vec4(c.rgb,c.a*f);}";
  var LF = "precision mediump float;varying vec4 v;void main(){gl_FragColor=vec4(v.rgb*v.a,v.a);}";

  /* The map's own styles: a dark sky in both themes, labels and the hover card. */
  function style() {
    if (document.getElementById("nm-style")) return;
    var st = document.createElement("style"); st.id = "nm-style";
    st.textContent = ".nm-host{position:relative;overflow:hidden;background:radial-gradient(120% 95% at 50% 42%,#171717 0%,#0b0b0b 52%,#000 100%);border-radius:inherit;touch-action:none}" +
      ".nm-host::after{content:\"\";position:absolute;inset:0;pointer-events:none;border-radius:inherit;background:radial-gradient(130% 100% at 50% 50%,transparent 58%,rgba(0,0,0,.55) 100%)}" +
      ".nm-canvas{position:absolute;inset:0;display:block;cursor:grab}.nm-canvas:active{cursor:grabbing}" +
      ".nm-labels{position:absolute;inset:0;pointer-events:none;z-index:1}" +
      ".nm-l{position:absolute;left:0;top:0;padding:2px 7px 3px;border-radius:999px;background:rgba(0,0,0,.58);border:1px solid rgba(255,255,255,.13);font:600 10.5px/1.25 ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;color:#dcdcdc;white-space:nowrap;letter-spacing:.02em;will-change:transform,opacity;transition:opacity .25s}" +
      ".nm-l.nm-tip{color:#fff;font-size:12px;border-color:rgba(255,255,255,.32);box-shadow:0 0 14px rgba(255,255,255,.18)}.nm-l.nm-hub{color:#fff;border-color:rgba(255,255,255,.24)}" +
      ".nm-l.nm-me{color:#4dff90;font-size:12px;border-color:rgba(77,255,144,.45);box-shadow:0 0 12px rgba(77,255,144,.25)}" +
      ".nm-card{position:absolute;left:0;top:0;max-width:280px;padding:9px 12px;border-radius:10px;background:rgba(0,0,0,.9);border:1px solid rgba(255,255,255,.16);color:#e6e6e6;font:12px/1.5 ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;pointer-events:none;z-index:3;box-shadow:0 0 0 1px rgba(0,0,0,.6),0 10px 30px rgba(0,0,0,.6),0 0 24px rgba(255,255,255,.05);backdrop-filter:blur(6px)}" +
      ".nm-card b{color:#fff;font-weight:600}.nm-card .you,.nm-card.me b{color:#4dff90}";
    document.head.appendChild(st);
  }

  // A buffer of floats that grows when it must and is reused frame after frame, so drawing
  // makes no garbage for the phone to collect.
  function Floats(n) { this.a = new Float32Array(n); this.n = 0; }
  Floats.prototype.need = function (k) {
    if (this.n + k <= this.a.length) return;
    var b = new Float32Array(Math.max(this.a.length * 2, this.n + k)); b.set(this.a.subarray(0, this.n)); this.a = b;
  };
  function Batch() { this.p = new Floats(3072); this.c = new Floats(4096); this.s = new Floats(1024); }
  Batch.prototype.clear = function () { this.p.n = 0; this.c.n = 0; this.s.n = 0; };
  Batch.prototype.vert = function (x, y, z, r, g, b, a, size) {
    var p = this.p, c = this.c;
    p.need(3); c.need(4);
    p.a[p.n++] = x; p.a[p.n++] = y; p.a[p.n++] = z;
    c.a[c.n++] = r; c.a[c.n++] = g; c.a[c.n++] = b; c.a[c.n++] = a;
    if (size != null) { this.s.need(1); this.s.a[this.s.n++] = size; }
  };
  Batch.prototype.count = function () { return this.p.n / 3; };

  // A line bends a little to one side and up or down, the same way for the same two ends, so
  // the graph looks grown rather than drawn with a ruler.
  function bend(e) {
    if (e.bend == null) {
      var h = hash(e.a + ">" + e.b);
      e.bend = ((h & 1) ? 1 : -1) * (0.08 + ((h >>> 1) % 97) / 97 * 0.16);
      e.lift = ((h >>> 9) % 89) / 89 * 0.16 - 0.05;
    }
    return e;
  }
  function ctrl(a, b, e, out) {
    var dx = b[0] - a[0], dy = b[1] - a[1], dz = b[2] - a[2], len = Math.sqrt(dx * dx + dy * dy + dz * dz) || 1, h = Math.sqrt(dx * dx + dz * dz) || 1;
    out[0] = (a[0] + b[0]) / 2 - dz / h * len * e.bend;
    out[1] = (a[1] + b[1]) / 2 + len * e.lift;
    out[2] = (a[2] + b[2]) / 2 + dx / h * len * e.bend;
    return out;
  }
  function qb(a, c, b, t, out) {
    var u = 1 - t, w0 = u * u, w1 = 2 * u * t, w2 = t * t;
    out[0] = w0 * a[0] + w1 * c[0] + w2 * b[0]; out[1] = w0 * a[1] + w1 * c[1] + w2 * b[1]; out[2] = w0 * a[2] + w1 * c[2] + w2 * b[2];
    return out;
  }
  // Faint stars far out: a fixed sky, the same on every visit.
  function stars(n) {
    var out = [];
    for (var i = 0; i < n; i++) {
      var h = hash("star" + i), h2 = hash("rad" + i), u = (h & 0xffff) / 65535, v = (h >>> 16) / 65535;
      var th = 2 * Math.PI * u, ph = Math.acos(2 * v - 1), r = 5 + (h2 % 400) / 100;
      out.push({ p: [r * Math.sin(ph) * Math.cos(th), r * Math.cos(ph), r * Math.sin(ph) * Math.sin(th)], s: 0.9 + ((h2 >>> 9) % 100) / 90, a: 0.16 + ((h2 >>> 17) % 100) / 300, ph: (h2 % 628) / 100 });
    }
    return out;
  }

  function mount(el, opts) {
    opts = opts || {};
    style();
    var disposed = false, reduced = !!(motion && motion.matches);
    var mini = !!opts.mini, mode = opts.mode || "network", me = opts.me || null;
    var canvas = document.createElement("canvas");
    canvas.className = "nm-canvas";
    canvas.setAttribute("role", "img");
    canvas.setAttribute("aria-label", opts.aria || "Live map of the Genoryn network");
    var labels = document.createElement("div"); labels.className = "nm-labels";
    var tipEl = document.createElement("div"); tipEl.className = "nm-card"; tipEl.hidden = true;
    el.classList.add("nm-host");
    el.appendChild(canvas); el.appendChild(labels); el.appendChild(tipEl);
    var gl = null;
    try { gl = canvas.getContext("webgl", { antialias: true, premultipliedAlpha: true, alpha: true }) || null; } catch (e) { gl = null; }
    var ctx2 = gl ? null : canvas.getContext("2d");
    var pp, lp, buf = {}, U = {};
    if (gl) {
      pp = program(gl, PV, PF); lp = program(gl, LV, LF);
      if (!pp || !lp) { gl = null; ctx2 = canvas.getContext("2d"); }
      else {
        ["pp", "pc", "ps", "lp", "lc"].forEach(function (k) { buf[k] = gl.createBuffer(); });
        U = { pm: gl.getUniformLocation(pp, "m"), pk: gl.getUniformLocation(pp, "k"), pf: gl.getUniformLocation(pp, "fog"), pg: gl.getUniformLocation(pp, "g"),
          lm: gl.getUniformLocation(lp, "m"), lf: gl.getUniformLocation(lp, "fog"),
          ap: gl.getAttribLocation(pp, "p"), ac: gl.getAttribLocation(pp, "c"), as: gl.getAttribLocation(pp, "s"), lap: gl.getAttribLocation(lp, "p"), lac: gl.getAttribLocation(lp, "c") };
      }
    }
    var state = { nodes: [], edges: [], byId: {}, sparks: [], rings: [] };
    var sky = stars(mini ? 70 : 170);
    var pivot = mode !== "miners" ? [-0.46, 0.04, 0.10] : [0, 0, 0];
    var dist0 = opts.dist > 0 ? opts.dist : mini ? 3.6 : 3.3;
    var yaw = 0.12, pitch = 0.26, dist = dist0, t0 = performance.now(), last = t0, drawn = 0, raf = 0, visible = true, hover = null;
    var drag = null, W = 0, H = 0, dpr = 1, lastData = null, hl = null, touches = {}, pinch = null, spin = 0, touched = -1e9, lastM = null;
    var lines = new Batch(), pts = new Batch(), glow = new Batch(), A3 = [0, 0, 0], B3 = [0, 0, 0], C3 = [0, 0, 0];
    // The block and the node stay half lit, so the map keeps its bearings.
    var lit = function (n) { if (!hl) return 1; try { return hl(n.info || {}, n.kind) ? 1 : n.kind === "tip" || n.kind === "hub" ? 0.45 : 0.1; } catch (x) { return 1; } };

    function resize() {
      W = Math.max(1, el.clientWidth); H = Math.max(1, el.clientHeight);
      dpr = Math.min(2, window.devicePixelRatio || 1, Math.sqrt((mini ? 650000 : 3400000) / (W * H)));
      canvas.width = Math.round(W * dpr); canvas.height = Math.round(H * dpr);
      canvas.style.width = W + "px"; canvas.style.height = H + "px";
    }
    resize();
    var ro = window.ResizeObserver ? new ResizeObserver(function () { resize(); kick(); }) : null;
    if (ro) ro.observe(el); else window.addEventListener("resize", resize);
    var io = window.IntersectionObserver ? new IntersectionObserver(function (e) { visible = e[0].isIntersecting; if (visible) kick(); }) : null;
    if (io) io.observe(el);

    function update(data) {
      if (disposed || !data) return;
      lastData = data;
      var g = graph(data, mode, me), now = performance.now(), seen = {};
      var old = state.byId, events = [], had = Object.keys(old).length > 0;
      var prevTip = old.tip && old.tip.info && old.tip.info.height;
      g.nodes.forEach(function (n) {
        var o = old[n.id];
        seen[n.id] = true;
        if (o && !o.dying) { o.target = n.pos; o.kind = n.kind; o.label = n.label; o.size = n.size; o.info = n.info; o.rank = n.rank; n = o; }
        else {
          n.target = n.pos; n.cur = n.kind === "tip" ? n.pos.slice() : [n.pos[0] * 0.2, n.pos[1] * 0.2, n.pos[2] * 0.2]; n.born = now; n.dying = 0;
          n.phase = (hash(n.id) % 1000) / 159;
          if (had && n.kind === "peer") events.push({ kind: "peer-join", id: n.info.id, agent: n.info.agent });
          if (had && (n.kind === "miner" || n.kind === "top")) events.push({ kind: "miner", id: n.info.id, shares: n.info.shares });
        }
        state.byId[n.id] = n;
      });
      Object.keys(old).forEach(function (id) {
        if (!seen[id]) { var o = old[id]; if (!o.dying) { o.dying = now; if (o.kind === "peer" || o.kind === "old") events.push({ kind: "peer-leave", id: o.info.id }); } }
      });
      state.nodes = Object.keys(state.byId).map(function (k) { return state.byId[k]; });
      state.edges = g.edges.map(bend);
      if (data.tip && data.tip.height !== prevTip) {
        events.push({ kind: "block", height: data.tip.height, miner: data.tip.miner, payouts: data.tip.payouts_total, shares: (data.tip.shares || []).length });
        state.burst = now;
        // A new block: a ring and a burst of signals out of the middle.
        if (had && !reduced) { state.rings = []; state.rings.push({ t0: now }); state.rings.push({ t0: now + 260 }); }
        state.edges.forEach(function (e) { if (e.a === "tip" && Math.random() < 0.6) spark(e, now, Math.random() * 600); });
      }
      if (opts.onEvent) events.forEach(function (e) { try { opts.onEvent(e, data); } catch (x) {} });
      kick();
    }

    function colorOf(n) { return COL[n.kind] || COL.payee; }
    // A signal running along a line, from one end to the other, like between two neurons.
    function spark(e, now, delay) {
      if (reduced || state.sparks.length >= (mini ? 14 : 44)) return;
      var a = state.byId[e.a], b = state.byId[e.b];
      var green = (a && a.kind === "me") || (b && b.kind === "me");
      state.sparks.push({ e: e, t0: now + (delay || 0), dur: 1100 + Math.random() * 1500, back: Math.random() < 0.35, green: green });
    }
    function sparks(now, dt) {
      if (reduced || !state.edges.length) return;
      // Lines carry signals now and then; payouts and you more often.
      var rate = (mini ? 2.5 : 6) * dt, n = 0;
      while (Math.random() < rate - n && n < 6) {
        var e = state.edges[Math.floor(Math.random() * state.edges.length)];
        if (e && (Math.random() < 0.45 || e.pulse)) spark(e, now, 0);
        n++;
      }
      state.sparks = state.sparks.filter(function (s) {
        var f = (now - s.t0) / s.dur; if (f < 0) return true; if (f >= 1) return false;
        var a = state.byId[s.e.a], b = state.byId[s.e.b]; if (!a || !b || !a.draw || !b.draw) return false;
        ctrl(a.draw, b.draw, s.e, C3);
        var al = Math.sin(Math.PI * f) * Math.min(a.alpha, b.alpha), col = s.green ? GREEN : WHITE;
        for (var i = 0; i < 4; i++) {
          var g = f - i * 0.035; if (g < 0) break;
          qb(a.draw, C3, b.draw, s.back ? 1 - g : g, A3);
          pts.vert(A3[0], A3[1], A3[2], col[0], col[1], col[2], al * [1, 0.5, 0.25, 0.1][i], (mini ? 2.2 : 2.8) - i * 0.4);
        }
        return true;
      });
    }

    function frame(now) {
      raf = 0;
      if (disposed || document.hidden || !visible) return;
      // Cap idle work, but follow an active drag at the display refresh rate.
      if (!drag && !reduced && now - drawn < (mini || !gl ? 40 : 31)) { if (visible && !document.hidden) raf = requestAnimationFrame(frame); return; }
      drawn = now;
      var dt = Math.min(0.05, (now - last) / 1000); last = now;
      var t = (now - t0) / 1000, k = reduced ? 1 : 1 - Math.pow(0.02, dt), idle = Math.min(1, Math.max(0, (now - touched - 1500) / 2500));
      // A slow turn that comes back by itself after a drag, and keeps the drag's swing a moment.
      if (!drag && !reduced) { yaw += dt * spin; spin *= Math.pow(0.05, dt); }
      var live = [];
      state.nodes.forEach(function (n) {
        var gone = n.dying ? (reduced ? 1 : Math.min(1, (now - n.dying) / 1200)) : 0;
        if (gone >= 1) { delete state.byId[n.id]; return; }
        for (var i = 0; i < 3; i++) n.cur[i] += (n.target[i] - n.cur[i]) * k;
        var a = reduced ? 1 : Math.min(1, (now - n.born) / 900) * (1 - gone);
        // Every point breathes a little, each at its own pace.
        if (!reduced && n.kind !== "me") a *= 0.82 + 0.18 * Math.sin(t * (0.9 + (n.phase % 1) * 0.8) + n.phase * 3);
        var want = lit(n);
        n.lit = n.lit == null || reduced ? want : n.lit + (want - n.lit) * Math.min(1, k * 4);
        a *= n.lit;
        var wob = reduced || n.kind === "tip" ? 0 : 0.012;
        n.draw = n.draw || [0, 0, 0];
        n.draw[0] = n.cur[0] + Math.sin(t * 0.7 + n.phase) * wob; n.draw[1] = n.cur[1] + Math.cos(t * 0.6 + n.phase * 1.3) * wob; n.draw[2] = n.cur[2] + Math.sin(t * 0.5 + n.phase * 0.7) * wob;
        n.alpha = a;
        live.push(n);
      });
      state.nodes = live;
      var sway = reduced ? 0 : 0.05 * Math.sin(t * 0.12) * idle;
      var turn = reduced ? 0 : Math.sin(t * 0.16) * 0.23 * idle;
      var aspect = W / H;
      var fit = Math.max(1, (mode === "miners" ? 0.70 : 0.94) / aspect);
      var camera = dist * fit;
      var M = lastM = mul(persp(0.9, aspect, 0.1, 50), view(yaw + turn, pitch + sway, camera, pivot));
      var fog = [Math.max(0.5, camera - 1.2), camera + 2.8];
      build(now, t, dt);
      if (gl) drawGL(M, fog); else draw2D(M, fog);
      placeLabels(M, fog);
      var moving = !reduced && state.nodes.length > 0;
      if (visible && !document.hidden && moving) raf = requestAnimationFrame(frame);
    }
    function kick() { if (!disposed && visible && !document.hidden && !raf) raf = requestAnimationFrame(frame); }

    // Everything of one frame, in three batches: lines, glows and points.
    function build(now, t, dt) {
      lines.clear(); pts.clear(); glow.clear();
      // Stars first: far behind everything, twinkling slowly.
      sky.forEach(function (s) { pts.vert(s.p[0], s.p[1], s.p[2], 1, 1, 1, s.a * (reduced ? 1 : 0.75 + 0.25 * Math.sin(t * 0.8 + s.ph)), s.s); });
      var starsN = pts.count();
      // Subtle moving rim lights give the two centers a visible hierarchy.
      var ring = function (cx, cy, cz, r, al) {
        var count = mini || !gl ? 48 : 84;
        var head = (t * 0.072 + r * 0.48) % 1;
        for (var i = 0; i < count; i++) {
          var a0 = i / count * 2 * Math.PI, a1 = (i + 1) / count * 2 * Math.PI;
          var trail = (head - i / count + 1) % 1;
          var level = al * (reduced || trail > 0.13 ? 1 : 1 + 2.7 * (1 - trail / 0.13));
          lines.vert(cx + r * Math.cos(a0), cy + r * Math.sin(a0), cz + 0.14 * r * Math.sin(a0 * 2), 1, 1, 1, level);
          lines.vert(cx + r * Math.cos(a1), cy + r * Math.sin(a1), cz + 0.14 * r * Math.sin(a1 * 2), 1, 1, 1, level);
        }
      };
      if (state.nodes.length) {
        var scale = mode === "miners" ? 1.32 : 1;
        ring(0, 0, 0, 0.31 * scale, 0.17);
        if (!mini) ring(0, 0, 0, 0.50 * scale, 0.105);
        ring(0, 0, 0, 0.71 * scale, 0.13);
        if (mode !== "miners") {
          if (!mini) ring(-1.25, 0.1, 0.25, 0.36, 0.105);
          ring(-1.25, 0.1, 0.25, 0.53, 0.14);
        }
      }
      // A new block's rings, spreading out of the middle and fading.
      state.rings = state.rings.filter(function (r) {
        var f = (now - r.t0) / 1900; if (f < 0) return true; if (f >= 1) return false;
        var e = 1 - Math.pow(1 - f, 3);
        ring(0, 0, 0, 0.15 + 1.25 * e, 0.32 * (1 - f) * (1 - f));
        return true;
      });
      // Lines: a gentle curve, brightest at the block or the node, fading toward the far end.
      var segs = mini || !gl || state.edges.length > 400 ? 4 : 8;
      state.edges.forEach(function (e) {
        var a = state.byId[e.a], b = state.byId[e.b]; if (!a || !b || !a.draw || !b.draw) return;
        var al = Math.min(a.alpha, b.alpha) * (mini ? 0.16 : 0.22) * (0.5 + e.w), hot = hover && (hover === a || hover === b);
        var mine = a.kind === "me" || b.kind === "me";
        var c = hot ? [1, 1, 1] : mine ? GREEN : WHITE, base = hot ? 0.6 : mine ? Math.min(0.8, al * 2.4) : al;
        ctrl(a.draw, b.draw, e, C3);
        qb(a.draw, C3, b.draw, 0, A3);
        for (var i = 1; i <= segs; i++) {
          var u0 = (i - 1) / segs, u1 = i / segs;
          qb(a.draw, C3, b.draw, u1, B3);
          lines.vert(A3[0], A3[1], A3[2], c[0], c[1], c[2], base * (1 - 0.62 * u0));
          lines.vert(B3[0], B3[1], B3[2], c[0], c[1], c[2], base * (1 - 0.62 * u1));
          A3[0] = B3[0]; A3[1] = B3[1]; A3[2] = B3[2];
        }
      });
      // A wide glow under the latest block, the node and you; the block's flares when it is new.
      var flare = !reduced && state.burst ? Math.max(0, 1 - (now - state.burst) / 1600) : 0;
      state.nodes.forEach(function (n) {
        if (n.kind !== "tip" && n.kind !== "hub" && n.kind !== "me") return;
        var c = colorOf(n), breath = reduced ? 1 : 1 + 0.1 * Math.sin(t * 1.1 + n.phase);
        var s = n.size * (n.kind === "tip" ? 3.6 * (1 + 0.8 * flare * flare) : 3) * breath * (mini ? 0.8 : 1);
        glow.vert(n.draw[0], n.draw[1], n.draw[2], c[0], c[1], c[2], n.alpha * (n.kind === "tip" ? 0.34 + 0.4 * flare : 0.26), s);
      });
      state.nodes.forEach(function (n) {
        var big = n === hover ? 1.4 : n.kind === "tip" ? 1 + 0.06 * Math.sin(t * 2.6) + 0.25 * flare : hl && n.lit > 0.5 ? 1.3 : 1;
        var c = colorOf(n), a = n.alpha * (n.kind === "tip" || n.kind === "me" ? 1 : 0.86);
        pts.vert(n.draw[0], n.draw[1], n.draw[2], c[0], c[1], c[2], a, n.size * (mini ? 0.75 : 1) * big);
      });
      sparks(now, dt);
      pts.stars = starsN;
    }

    function drawGL(M, fog) {
      gl.viewport(0, 0, canvas.width, canvas.height);
      gl.clearColor(0, 0, 0, 0); gl.clear(gl.COLOR_BUFFER_BIT);
      gl.enable(gl.BLEND);
      // Light adds up on black, as glowing cells do.
      gl.blendFuncSeparate(gl.ONE, gl.ONE, gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
      var Mf = new Float32Array(M);
      gl.useProgram(lp);
      // The points' size array stays switched on from the last frame; lines must not read it.
      if (U.as >= 0 && U.as !== U.lap && U.as !== U.lac) gl.disableVertexAttribArray(U.as);
      gl.uniformMatrix4fv(U.lm, false, Mf);
      gl.uniform2f(U.lf, fog[0], fog[1]);
      bind(U.lap, buf.lp, lines.p, 3); bind(U.lac, buf.lc, lines.c, 4);
      gl.drawArrays(gl.LINES, 0, lines.count());
      gl.useProgram(pp);
      gl.uniformMatrix4fv(U.pm, false, Mf);
      gl.uniform1f(U.pk, dpr * (mini ? 4.2 : 6));
      if (glow.count()) {
        gl.uniform1f(U.pg, 1); gl.uniform2f(U.pf, fog[0], fog[1]);
        bind(U.ap, buf.pp, glow.p, 3); bind(U.ac, buf.pc, glow.c, 4); bind(U.as, buf.ps, glow.s, 1);
        gl.drawArrays(gl.POINTS, 0, glow.count());
      }
      gl.uniform1f(U.pg, 0);
      bind(U.ap, buf.pp, pts.p, 3); bind(U.ac, buf.pc, pts.c, 4); bind(U.as, buf.ps, pts.s, 1);
      // The stars keep their own faint light: no fog for them.
      gl.uniform2f(U.pf, 0, 100);
      gl.drawArrays(gl.POINTS, 0, pts.stars);
      gl.uniform2f(U.pf, fog[0], fog[1]);
      gl.drawArrays(gl.POINTS, pts.stars, pts.count() - pts.stars);
    }
    function bind(loc, b, f, size) {
      gl.bindBuffer(gl.ARRAY_BUFFER, b);
      gl.bufferData(gl.ARRAY_BUFFER, f.a.subarray(0, f.n), gl.DYNAMIC_DRAW);
      gl.enableVertexAttribArray(loc);
      gl.vertexAttribPointer(loc, size, gl.FLOAT, false, 0, 0);
    }
    function screen(M, p) { var q = apply(M, p); return [(q[0] * 0.5 + 0.5) * W, (1 - (q[1] * 0.5 + 0.5)) * H, q[2]]; }
    function draw2D(M, fog) {
      var c = ctx2; c.setTransform(dpr, 0, 0, dpr, 0, 0); c.clearRect(0, 0, W, H);
      c.globalCompositeOperation = "lighter";
      var depth = function (w) { return Math.max(0.2, Math.min(1, (fog[1] - w) / (fog[1] - fog[0]))); };
      var L = lines.p.a, LC = lines.c.a;
      for (var i = 0; i + 1 < lines.count(); i += 2) {
        var p = screen(M, [L[i * 3], L[i * 3 + 1], L[i * 3 + 2]]), q = screen(M, [L[i * 3 + 3], L[i * 3 + 4], L[i * 3 + 5]]);
        if (p[2] <= 0 || q[2] <= 0) continue;
        c.strokeStyle = "rgba(" + Math.round(LC[i * 4] * 255) + "," + Math.round(LC[i * 4 + 1] * 255) + "," + Math.round(LC[i * 4 + 2] * 255) + "," + (LC[i * 4 + 3] * depth(p[2])).toFixed(3) + ")";
        c.lineWidth = 1; c.beginPath(); c.moveTo(p[0], p[1]); c.lineTo(q[0], q[1]); c.stroke();
      }
      var dots = function (b, from, to, soft) {
        var P = b.p.a, C = b.c.a, S = b.s.a;
        for (var j = from; j < to; j++) {
          var s = screen(M, [P[j * 3], P[j * 3 + 1], P[j * 3 + 2]]); if (s[2] <= 0) continue;
          var rr = Math.max(1, S[j] * (soft ? 3.2 : 2.6) / s[2] * (mini ? 0.75 : 1)), a = C[j * 4 + 3] * (j < (b.stars || 0) ? 1 : depth(s[2]));
          var g = c.createRadialGradient(s[0], s[1], 0, s[0], s[1], rr);
          g.addColorStop(0, "rgba(" + Math.round(C[j * 4] * 255) + "," + Math.round(C[j * 4 + 1] * 255) + "," + Math.round(C[j * 4 + 2] * 255) + "," + a.toFixed(3) + ")");
          g.addColorStop(1, "rgba(0,0,0,0)");
          c.fillStyle = g; c.beginPath(); c.arc(s[0], s[1], rr, 0, 7); c.fill();
        }
      };
      dots(glow, 0, glow.count(), true);
      dots(pts, 0, pts.count(), false);
      c.globalCompositeOperation = "source-over";
    }
    // Labels: kept as elements that move (never rebuilt each frame), dimmer when far, and
    // one that would cover a more important one is left out.
    var pool = {};
    var order = { me: 0, tip: 1, hub: 2 };
    function placeLabels(M, fog) {
      var want = state.nodes.filter(function (n) { return n.label && n.alpha > 0.3 && (!mini || n.kind === "me" || n.kind === "tip"); });
      if (opts.labels === false) want = want.filter(function (n) { return n.kind === "me"; });
      want.sort(function (a, b) { return (order[a.kind] != null ? order[a.kind] : 3) - (order[b.kind] != null ? order[b.kind] : 3) || (a.rank || 0) - (b.rank || 0); });
      var placed = [], seen = {};
      want.forEach(function (n) {
        var s = screen(M, n.draw); if (s[2] <= 0 || s[0] < -40 || s[1] < -20 || s[0] > W + 40 || s[1] > H + 20) return;
        var lab = pool[n.id];
        if (!lab) { lab = pool[n.id] = { el: document.createElement("span"), text: null, kind: null, w: 0 }; labels.appendChild(lab.el); }
        if (lab.text !== n.label || lab.kind !== n.kind) {
          lab.el.className = "nm-l nm-" + n.kind; lab.el.textContent = n.label; lab.text = n.label; lab.kind = n.kind; lab.w = lab.el.offsetWidth || 60; lab.h = lab.el.offsetHeight || 18;
        }
        var lift = n.size * (mini ? 0.75 : 1) * 6 * 0.5 / Math.max(0.5, s[2]) + 6;
        var x = Math.round(s[0] - lab.w / 2), y = Math.round(s[1] - lift - lab.h);
        var r = [x - 3, y - 2, x + lab.w + 3, y + lab.h + 2];
        var clash = placed.some(function (q) { return r[0] < q[2] && r[2] > q[0] && r[1] < q[3] && r[3] > q[1]; });
        if (clash && n.kind !== "me" && n.kind !== "tip") return;
        placed.push(r);
        seen[n.id] = true;
        var f = Math.max(0.4, Math.min(1, (fog[1] - s[2]) / (fog[1] - fog[0])));
        lab.el.style.transform = "translate(" + x + "px," + y + "px)";
        lab.el.style.opacity = (Math.min(1, n.alpha) * f).toFixed(2);
      });
      Object.keys(pool).forEach(function (id) {
        if (seen[id]) return;
        if (!state.byId[id]) { pool[id].el.remove(); delete pool[id]; } else pool[id].el.style.opacity = "0";
      });
    }
    function pick(x, y) {
      var M = lastM || mul(persp(0.9, W / H, 0.1, 50), view(yaw, pitch, dist, pivot)), best = null, bd = Infinity;
      state.nodes.forEach(function (n) {
        if (!n.draw || n.dying) return;
        var s = screen(M, n.draw), d = (s[0] - x) * (s[0] - x) + (s[1] - y) * (s[1] - y);
        var reach = Math.max(14, n.size * (mini ? 0.75 : 1) * (mini ? 4.2 : 6) / Math.max(0.5, s[2]) * 0.6);
        if (d < reach * reach && d < bd) { bd = d; best = n; }
      });
      return best;
    }
    function esc(s) { return String(s).replace(/[&<>"']/g, function (c) { return { "&": "&amp;", "<": "&lt;", ">": "&gt;", "\"": "&quot;", "'": "&#39;" }[c]; }); }
    function describe(n) { return opts.describe ? opts.describe(n.info, n.kind) : esc(n.info && (n.info.id || n.info.what || "")); }
    var zooms = !mini && opts.zoom !== false;
    var apart = function () { var p = Object.keys(touches).map(function (k) { return touches[k]; }); return p.length < 2 ? 0 : Math.hypot(p[0].x - p[1].x, p[0].y - p[1].y); };
    canvas.addEventListener("pointerdown", function (e) {
      touches[e.pointerId] = { x: e.clientX, y: e.clientY };
      touched = performance.now(); spin = 0;
      try { canvas.setPointerCapture(e.pointerId); } catch (x) {}
      // Two fingers: pinch to zoom, no turning.
      if (zooms && Object.keys(touches).length === 2) { pinch = { d: Math.max(1, apart()), dist: dist }; drag = null; return; }
      drag = { x: e.clientX, y: e.clientY, yaw: yaw, pitch: pitch, moved: false, lx: e.clientX, lt: performance.now(), v: 0 };
    });
    var lift = function (e) { delete touches[e.pointerId]; if (Object.keys(touches).length < 2 && pinch) { pinch = null; drag = null; } };
    canvas.addEventListener("pointercancel", function (e) { lift(e); drag = null; });
    canvas.addEventListener("pointermove", function (e) {
      var r = canvas.getBoundingClientRect();
      if (touches[e.pointerId]) touches[e.pointerId] = { x: e.clientX, y: e.clientY };
      if (pinch) { dist = Math.max(1.6, Math.min(7, pinch.dist * pinch.d / Math.max(1, apart()))); touched = performance.now(); kick(); return; }
      if (drag) {
        var dx = e.clientX - drag.x, dy = e.clientY - drag.y, now = performance.now();
        if (Math.abs(dx) + Math.abs(dy) > 3) drag.moved = true;
        // How fast it is turned, to keep that swing after letting go.
        if (now > drag.lt) { drag.v = 0.7 * drag.v + 0.3 * ((e.clientX - drag.lx) * 0.006) / ((now - drag.lt) / 1000); drag.lx = e.clientX; drag.lt = now; }
        yaw = drag.yaw + dx * 0.006; pitch = Math.max(-1.2, Math.min(1.2, drag.pitch + dy * 0.006)); touched = now; kick(); return;
      }
      var x = e.clientX - r.left, y = e.clientY - r.top, n = pick(x, y);
      if (n !== hover) {
        hover = n; kick();
        canvas.style.cursor = n ? "pointer" : "";
        if (opts.onHover) { try { opts.onHover(n ? { kind: n.kind, info: n.info } : null); } catch (er) {} }
        if (n && !mini) { tipEl.innerHTML = describe(n); tipEl.classList.toggle("me", n.kind === "me"); }
      }
      if (n && !mini) {
        tipEl.hidden = false;
        var cw = tipEl.offsetWidth || 200, ch = tipEl.offsetHeight || 60;
        var tx = x + 16 + cw > W ? x - cw - 12 : x + 16, ty = y + 14 + ch > H ? y - ch - 10 : y + 14;
        tipEl.style.transform = "translate(" + Math.round(Math.max(4, tx)) + "px," + Math.round(Math.max(4, ty)) + "px)";
      } else tipEl.hidden = true;
    });
    canvas.addEventListener("pointerleave", function () { hover = null; tipEl.hidden = true; canvas.style.cursor = ""; if (opts.onHover) { try { opts.onHover(null); } catch (er) {} } kick(); });
    canvas.addEventListener("pointerup", function (e) {
      var pinched = !!pinch;
      lift(e);
      var was = pinched ? null : drag; drag = null;
      if (was && was.moved && performance.now() - was.lt < 120) spin = Math.max(-2.5, Math.min(2.5, was.v));
      if (was && !was.moved) {
        var r = canvas.getBoundingClientRect(), n = pick(e.clientX - r.left, e.clientY - r.top);
        if (opts.onSelect) opts.onSelect(n ? { kind: n.kind, info: n.info } : null);
      }
      touched = performance.now();
    });
    if (zooms) canvas.addEventListener("wheel", function (e) { e.preventDefault(); dist = Math.max(1.6, Math.min(7, dist * (e.deltaY > 0 ? 1.08 : 0.93))); touched = performance.now(); kick(); }, { passive: false });
    function wake() { if (!document.hidden) kick(); }
    function adaptMotion() {
      reduced = motion.matches;
      if (reduced) { spin = 0; state.sparks = []; state.rings = []; }
      kick();
    }
    document.addEventListener("visibilitychange", wake);
    if (motion && motion.addEventListener) motion.addEventListener("change", adaptMotion);
    canvas.addEventListener("webglcontextlost", function (e) { e.preventDefault(); });
    canvas.addEventListener("webglcontextrestored", function () { el.innerHTML = ""; var m = mount(el, opts); if (lastData) m.update(lastData); });

    return {
      update: update,
      setMode: function (m) { if (m === mode) return; mode = m; pivot = mode !== "miners" ? [-0.46, 0.04, 0.10] : [0, 0, 0]; state = { nodes: [], edges: [], byId: {}, sparks: [], rings: [] }; Object.keys(pool).forEach(function (id) { pool[id].el.remove(); delete pool[id]; }); if (lastData) update(lastData); },
      setMe: function (m) { me = m; },
      highlight: function (fn) { hl = typeof fn === "function" ? fn : null; kick(); },
      zoomBy: function (f) { dist = Math.max(1.6, Math.min(7, dist * (Number(f) || 1))); touched = performance.now(); kick(); },
      reset: function () { yaw = 0.12; pitch = 0.26; dist = dist0; spin = 0; kick(); },
      destroy: function () {
        disposed = true;
        document.removeEventListener("visibilitychange", wake);
        if (motion && motion.removeEventListener) motion.removeEventListener("change", adaptMotion);
        if (!ro) window.removeEventListener("resize", resize);
        if (raf) cancelAnimationFrame(raf); if (ro) ro.disconnect(); if (io) io.disconnect(); el.innerHTML = ""; },
      size: function () { return state.nodes.length; }
    };
  }
  window.GKNetMap = { mount: mount, graph: graph };
})();
