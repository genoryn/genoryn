/* The network map: the Genoryn network as a live 3D graph (WebGL, no library), from a node's
   /v1/netmap snapshot. The latest block sits in the middle; the miners of the last blocks
   around it (bigger the more they mined), the addresses the block paid further out, and the
   node with its peers beside it. A new snapshot comes once a minute: points that join light
   up, points that leave fade, and payouts run along their lines as pulses.

   GKNetMap.mount(el, {mini, mode: "network" | "miners", me: {owner, node}, labels, onSelect,
   onEvent}) returns {update(data), setMode(m), destroy()}. Without WebGL it draws in 2D. */
(function () {
  "use strict";
  var COL = {
    tip: [0.91, 0.71, 0.39], hub: [0.16, 0.34, 0.86], peer: [0.09, 0.62, 0.23], old: [0.36, 0.48, 0.38],
    miner: [0.65, 0.79, 0.48], top: [0.80, 0.93, 0.56], payee: [0.62, 0.64, 0.66], me: [0.22, 1.0, 0.53]
  };
  var reduced = window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)").matches;

  function hash(s) { var h = 2166136261; for (var i = 0; i < s.length; i++) { h ^= s.charCodeAt(i); h = Math.imul(h, 16777619); } return h >>> 0; }
  // A stable point on a sphere for an id: the same id always lands in the same place.
  function spot(id, r, cx, cy, cz) {
    var h = hash(id), u = (h & 0xffff) / 65535, v = (h >>> 16) / 65535;
    var th = 2 * Math.PI * u, ph = Math.acos(2 * v - 1);
    return [cx + r * Math.sin(ph) * Math.cos(th), cy + r * Math.cos(ph) * 0.8, cz + r * Math.sin(ph) * Math.sin(th)];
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
      peers_total: num(d.peers_total), miners_total: num(d.miners_total),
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
      var w = (m.shares + 32 * m.blocks) / most, r = (mode === "miners" ? 0.32 : 0.42) + (1 - Math.sqrt(w)) * (mode === "miners" ? 0.9 : 0.55);
      var n = add({ id: "o:" + m.id, kind: mine(m.id) ? "me" : i < 5 ? "top" : "miner", label: mine(m.id) ? (me.youMining || "You, mining") : i < 5 ? m.id.slice(0, 8) : "", size: 5 + 11 * Math.sqrt(w), pos: spot(m.id, r, 0, 0, 0), info: { what: "miner", id: m.id, shares: m.shares, blocks: m.blocks, last: m.last } });
      n.rank = i;
      edges.push({ a: "tip", b: n.id, w: 0.15 + 0.5 * w, pulse: false });
    });
    if (mode !== "miners") {
      (tip.payouts || []).forEach(function (p) {
        var id = "o:" + p.to, n = by[id];
        if (!n) n = add({ id: id, kind: mine(p.to) ? "me" : "payee", label: mine(p.to) ? (me.youPaid || "You, paid") : "", size: 4.5, pos: spot(p.to, 0.95, 0, 0, 0), info: { what: "paid", id: p.to } });
        n.info.value = (n.info.value || 0) + p.value;
        edges.push({ a: "tip", b: id, w: 0.35, pulse: true });
      });
      var hc = [-1.25, 0.1, 0.25];
      add({ id: "hub", kind: "hub", label: me && me.nodeLabel ? me.nodeLabel : "node", size: 12, pos: hc, info: { what: "node", agent: d.node && d.node.agent, peers: d.peers_total, height: d.node && d.node.height } });
      edges.push({ a: "hub", b: "tip", w: 0.7, pulse: false });
      (d.peers || []).forEach(function (p) {
        var old = hubV && verNum(p.agent) && verNum(p.agent) < hubV;
        add({ id: "p:" + p.id, kind: old ? "old" : "peer", label: "", size: 5.5, pos: spot(p.id, 0.42 + (hash(p.id) % 100) / 400, hc[0], hc[1], hc[2]), info: { what: "peer", id: p.id, agent: p.agent, height: p.height, inbound: p.inbound, since: p.since } });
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
  function view(yaw, pitch, dist) {
    var cy = Math.cos(yaw), sy = Math.sin(yaw), cp = Math.cos(pitch), sp = Math.sin(pitch);
    var ry = [cy, 0, -sy, 0, 0, 1, 0, 0, sy, 0, cy, 0, 0, 0, 0, 1];
    var rx = [1, 0, 0, 0, 0, cp, sp, 0, 0, -sp, cp, 0, 0, 0, 0, 1];
    var tr = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0.35, 0, -dist, 1];
    return mul(tr, mul(rx, ry));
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
  var PV = "attribute vec3 p;attribute float s;attribute vec4 c;uniform mat4 m;uniform float k;varying vec4 v;" +
    "void main(){vec4 q=m*vec4(p,1.0);gl_Position=q;gl_PointSize=max(2.0,s*k/q.w);v=c;}";
  var PF = "precision mediump float;varying vec4 v;void main(){vec2 d=gl_PointCoord-0.5;float r=length(d);if(r>0.5)discard;" +
    "float core=smoothstep(0.5,0.40,r);float rim=smoothstep(0.30,0.46,r)*core*0.35;gl_FragColor=vec4(v.rgb*(1.0+rim*0.6),v.a*core);}";
  var LV = "attribute vec3 p;attribute vec4 c;uniform mat4 m;varying vec4 v;void main(){gl_Position=m*vec4(p,1.0);v=c;}";
  var LF = "precision mediump float;varying vec4 v;void main(){gl_FragColor=v;}";

  /* The map's own styles: a dark sky in both themes, labels and the hover card. */
  function style() {
    if (document.getElementById("nm-style")) return;
    var st = document.createElement("style"); st.id = "nm-style";
    st.textContent = ".nm-host{position:relative;overflow:hidden;background:radial-gradient(120% 90% at 50% 45%,#141a16 0%,#0b0e0c 60%,#070908 100%);border-radius:inherit;touch-action:none}" +
      ".nm-canvas{position:absolute;inset:0;display:block;cursor:grab}.nm-canvas:active{cursor:grabbing}" +
      ".nm-labels{position:absolute;inset:0;pointer-events:none}" +
      ".nm-l{position:absolute;left:0;top:0;margin:-24px 0 0 -40px;width:80px;text-align:center;font:600 10.5px/1.2 ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;color:#cfe8d4;text-shadow:0 0 6px #000,0 0 2px #000;white-space:nowrap;letter-spacing:.02em}" +
      ".nm-l.nm-me{color:#4dff90;font-size:12px}.nm-l.nm-tip{color:#f2c27a}.nm-l.nm-hub{color:#8fb0ff}" +
      ".nm-card{position:absolute;left:0;top:0;max-width:260px;padding:8px 10px;border-radius:8px;background:rgba(8,12,10,.92);border:1px solid rgba(120,200,140,.35);color:#d8eadb;font:12px/1.45 ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;pointer-events:none;z-index:2;box-shadow:0 6px 24px rgba(0,0,0,.5)}" +
      ".nm-card b{color:#7dffa8;font-weight:600}";
    document.head.appendChild(st);
  }

  function mount(el, opts) {
    opts = opts || {};
    style();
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
    try { gl = canvas.getContext("webgl", { antialias: true, premultipliedAlpha: false }) || null; } catch (e) { gl = null; }
    var ctx2 = gl ? null : canvas.getContext("2d");
    var pp, lp, buf = {};
    if (gl) {
      pp = program(gl, PV, PF); lp = program(gl, LV, LF);
      if (!pp || !lp) { gl = null; ctx2 = canvas.getContext("2d"); }
      else ["pp", "pc", "ps", "lp", "lc"].forEach(function (k) { buf[k] = gl.createBuffer(); });
    }
    var state = { nodes: [], edges: [], byId: {} };
    var yaw = 0.6, pitch = 0.32, dist = mini ? 3.6 : 3.3, t0 = performance.now(), last = t0, raf = 0, visible = true, hover = null;
    var drag = null, W = 0, H = 0, dpr = 1, lastData = null;

    function resize() {
      dpr = Math.min(2, window.devicePixelRatio || 1);
      W = Math.max(1, el.clientWidth); H = Math.max(1, el.clientHeight);
      canvas.width = Math.round(W * dpr); canvas.height = Math.round(H * dpr);
      canvas.style.width = W + "px"; canvas.style.height = H + "px";
    }
    resize();
    var ro = window.ResizeObserver ? new ResizeObserver(function () { resize(); kick(); }) : null;
    if (ro) ro.observe(el); else window.addEventListener("resize", resize);
    var io = window.IntersectionObserver ? new IntersectionObserver(function (e) { visible = e[0].isIntersecting; if (visible) kick(); }) : null;
    if (io) io.observe(el);

    function update(data) {
      if (!data) return;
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
      state.edges = g.edges;
      if (data.tip && data.tip.height !== prevTip) {
        events.push({ kind: "block", height: data.tip.height, miner: data.tip.miner, payouts: data.tip.payouts_total, shares: (data.tip.shares || []).length });
        state.burst = now;
      }
      if (opts.onEvent) events.forEach(function (e) { try { opts.onEvent(e, data); } catch (x) {} });
      kick();
    }

    function colorOf(n, alpha) { var c = COL[n.kind] || COL.payee; return [c[0], c[1], c[2], alpha]; }

    function frame(now) {
      raf = 0;
      var dt = Math.min(0.05, (now - last) / 1000); last = now;
      if (!drag && !reduced) yaw += dt * (mini ? 0.08 : 0.05);
      var t = (now - t0) / 1000, k = 1 - Math.pow(0.02, dt);
      var live = [];
      state.nodes.forEach(function (n) {
        var gone = n.dying ? Math.min(1, (now - n.dying) / 1200) : 0;
        if (gone >= 1) { delete state.byId[n.id]; return; }
        for (var i = 0; i < 3; i++) n.cur[i] += (n.target[i] - n.cur[i]) * k;
        var a = Math.min(1, (now - n.born) / 900) * (1 - gone);
        var wob = reduced || n.kind === "tip" ? 0 : 0.012;
        n.draw = [n.cur[0] + Math.sin(t * 0.7 + n.phase) * wob, n.cur[1] + Math.cos(t * 0.6 + n.phase * 1.3) * wob, n.cur[2] + Math.sin(t * 0.5 + n.phase * 0.7) * wob];
        n.alpha = a;
        live.push(n);
      });
      state.nodes = live;
      var asp = W / H, M = mul(persp(0.9, asp, 0.1, 50), view(yaw, pitch, dist));
      var pulses = [];
      if (!reduced) {
        var burst = state.burst ? Math.max(0, 1 - (now - state.burst) / 4000) : 0;
        state.edges.forEach(function (e, i) {
          if (!e.pulse) return;
          var a = state.byId[e.a], b = state.byId[e.b]; if (!a || !b || !a.draw || !b.draw) return;
          var f = ((t * 0.35 + (i * 0.137) % 1) % 1);
          pulses.push({ p: [a.draw[0] + (b.draw[0] - a.draw[0]) * f, a.draw[1] + (b.draw[1] - a.draw[1]) * f, a.draw[2] + (b.draw[2] - a.draw[2]) * f], a: 0.55 + burst * 0.45 });
        });
      }
      if (gl) drawGL(M, pulses); else draw2D(M, pulses);
      placeLabels(M);
      var moving = !reduced || state.nodes.some(function (n) { return n.alpha < 1 || Math.abs(n.cur[0] - n.target[0]) > 1e-3; });
      if (visible && !document.hidden && moving) raf = requestAnimationFrame(frame);
    }
    function kick() { if (!raf) raf = requestAnimationFrame(frame); }

    function drawGL(M, pulses) {
      gl.viewport(0, 0, canvas.width, canvas.height);
      gl.clearColor(0, 0, 0, 0); gl.clear(gl.COLOR_BUFFER_BIT);
      gl.enable(gl.BLEND); gl.blendFunc(gl.SRC_ALPHA, gl.ONE);
      var L = [], LC = [];
      state.edges.forEach(function (e) {
        var a = state.byId[e.a], b = state.byId[e.b]; if (!a || !b || !a.draw || !b.draw) return;
        var al = Math.min(a.alpha, b.alpha) * (mini ? 0.16 : 0.22) * (0.5 + e.w), hot = hover && (hover === a || hover === b);
        L.push(a.draw[0], a.draw[1], a.draw[2], b.draw[0], b.draw[1], b.draw[2]);
        var c = hot ? [0.6, 1, 0.7, 0.7] : [0.55, 0.7, 0.6, al];
        LC.push(c[0], c[1], c[2], c[3], c[0], c[1], c[2], c[3]);
      });
      gl.useProgram(lp);
      gl.uniformMatrix4fv(gl.getUniformLocation(lp, "m"), false, new Float32Array(M));
      bind(lp, "p", buf.lp, L, 3); bind(lp, "c", buf.lc, LC, 4);
      gl.drawArrays(gl.LINES, 0, L.length / 3);
      var P = [], C = [], S = [], sc = mini ? 0.75 : 1;
      gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);
      state.nodes.map(function (n) { return [apply(M, n.draw)[2], n]; }).sort(function (a, b) { return b[0] - a[0]; }).forEach(function (x) {
        var n = x[1];
        var big = n === hover ? 1.35 : 1;
        P.push(n.draw[0], n.draw[1], n.draw[2]); S.push(n.size * sc * big);
        var c = colorOf(n, n.alpha); C.push(c[0], c[1], c[2], c[3]);
      });
      gl.useProgram(pp);
      gl.uniformMatrix4fv(gl.getUniformLocation(pp, "m"), false, new Float32Array(M));
      gl.uniform1f(gl.getUniformLocation(pp, "k"), dpr * (mini ? 4.2 : 6));
      bind(pp, "p", buf.pp, P, 3); bind(pp, "c", buf.pc, C, 4); bind(pp, "s", buf.ps, S, 1);
      gl.drawArrays(gl.POINTS, 0, P.length / 3);
      if (pulses.length) {
        var Q = [], QC = [], QS = [];
        pulses.forEach(function (q) { Q.push(q.p[0], q.p[1], q.p[2]); QS.push(3.2 * sc); QC.push(0.9, 1, 0.8, q.a); });
        gl.blendFunc(gl.SRC_ALPHA, gl.ONE);
        bind(pp, "p", buf.pp, Q, 3); bind(pp, "c", buf.pc, QC, 4); bind(pp, "s", buf.ps, QS, 1);
        gl.drawArrays(gl.POINTS, 0, Q.length / 3);
      }
    }
    function bind(prog, name, b, data, size) {
      var loc = gl.getAttribLocation(prog, name);
      gl.bindBuffer(gl.ARRAY_BUFFER, b);
      gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(data), gl.DYNAMIC_DRAW);
      gl.enableVertexAttribArray(loc);
      gl.vertexAttribPointer(loc, size, gl.FLOAT, false, 0, 0);
    }
    function screen(M, p) { var q = apply(M, p); return [(q[0] * 0.5 + 0.5) * W, (1 - (q[1] * 0.5 + 0.5)) * H, q[2]]; }
    function draw2D(M, pulses) {
      var c = ctx2; c.setTransform(dpr, 0, 0, dpr, 0, 0); c.clearRect(0, 0, W, H);
      c.globalCompositeOperation = "lighter";
      state.edges.forEach(function (e) {
        var a = state.byId[e.a], b = state.byId[e.b]; if (!a || !b || !a.draw || !b.draw) return;
        var p = screen(M, a.draw), q = screen(M, b.draw);
        c.strokeStyle = "rgba(140,180,150," + (Math.min(a.alpha, b.alpha) * 0.2) + ")"; c.lineWidth = 1;
        c.beginPath(); c.moveTo(p[0], p[1]); c.lineTo(q[0], q[1]); c.stroke();
      });
      var dot = function (p, r, col, a) {
        var s = screen(M, p), rr = Math.max(1.5, r * 3 / s[2] * (mini ? 0.75 : 1));
        var g = c.createRadialGradient(s[0], s[1], 0, s[0], s[1], rr);
        g.addColorStop(0, "rgba(" + col.map(function (x) { return Math.round(x * 255); }).join(",") + "," + a + ")");
        g.addColorStop(1, "rgba(0,0,0,0)");
        c.fillStyle = g; c.beginPath(); c.arc(s[0], s[1], rr, 0, 7); c.fill();
      };
      state.nodes.forEach(function (n) { dot(n.draw, n.size, COL[n.kind] || COL.payee, n.alpha); });
      pulses.forEach(function (q) { dot(q.p, 3, [0.9, 1, 0.8], q.a); });
      c.globalCompositeOperation = "source-over";
    }
    function placeLabels(M) {
      var want = state.nodes.filter(function (n) { return n.label && n.alpha > 0.3 && (!mini || n.kind === "me" || n.kind === "tip"); });
      if (opts.labels === false) want = want.filter(function (n) { return n.kind === "me"; });
      var html = "";
      want.forEach(function (n) {
        var s = screen(M, n.draw); if (s[2] <= 0 || s[0] < 0 || s[1] < 0 || s[0] > W || s[1] > H) return;
        html += "<span class=\"nm-l nm-" + n.kind + "\" style=\"transform:translate(" + Math.round(s[0]) + "px," + Math.round(s[1]) + "px)\">" + esc(n.label) + "</span>";
      });
      labels.innerHTML = html;
    }
    function esc(s) { return String(s).replace(/[&<>"']/g, function (c) { return { "&": "&amp;", "<": "&lt;", ">": "&gt;", "\"": "&quot;", "'": "&#39;" }[c]; }); }
    function pick(x, y) {
      var asp = W / H, M = mul(persp(0.9, asp, 0.1, 50), view(yaw, pitch, dist)), best = null, bd = 18 * 18;
      state.nodes.forEach(function (n) { if (!n.draw) return; var s = screen(M, n.draw), d = (s[0] - x) * (s[0] - x) + (s[1] - y) * (s[1] - y); if (d < bd) { bd = d; best = n; } });
      return best;
    }
    function describe(n) { return opts.describe ? opts.describe(n.info, n.kind) : esc(n.info && (n.info.id || n.info.what || "")); }
    canvas.addEventListener("pointerdown", function (e) { drag = { x: e.clientX, y: e.clientY, yaw: yaw, pitch: pitch, moved: false }; canvas.setPointerCapture(e.pointerId); });
    canvas.addEventListener("pointermove", function (e) {
      var r = canvas.getBoundingClientRect();
      if (drag) {
        var dx = e.clientX - drag.x, dy = e.clientY - drag.y;
        if (Math.abs(dx) + Math.abs(dy) > 3) drag.moved = true;
        yaw = drag.yaw + dx * 0.006; pitch = Math.max(-1.2, Math.min(1.2, drag.pitch + dy * 0.006)); kick(); return;
      }
      var n = pick(e.clientX - r.left, e.clientY - r.top);
      if (n !== hover) { hover = n; kick(); }
      if (n && !mini) { tipEl.hidden = false; tipEl.innerHTML = describe(n); tipEl.style.transform = "translate(" + Math.round(e.clientX - r.left + 14) + "px," + Math.round(e.clientY - r.top + 10) + "px)"; }
      else tipEl.hidden = true;
    });
    canvas.addEventListener("pointerleave", function () { hover = null; tipEl.hidden = true; kick(); });
    canvas.addEventListener("pointerup", function (e) {
      var was = drag; drag = null;
      if (was && !was.moved) {
        var r = canvas.getBoundingClientRect(), n = pick(e.clientX - r.left, e.clientY - r.top);
        if (opts.onSelect) opts.onSelect(n ? { kind: n.kind, info: n.info } : null);
      }
    });
    if (!mini) canvas.addEventListener("wheel", function (e) { e.preventDefault(); dist = Math.max(1.6, Math.min(7, dist * (e.deltaY > 0 ? 1.08 : 0.93))); kick(); }, { passive: false });
    document.addEventListener("visibilitychange", function () { if (!document.hidden) kick(); });
    canvas.addEventListener("webglcontextlost", function (e) { e.preventDefault(); });
    canvas.addEventListener("webglcontextrestored", function () { el.innerHTML = ""; var m = mount(el, opts); if (lastData) m.update(lastData); });

    return {
      update: update,
      setMode: function (m) { if (m === mode) return; mode = m; state = { nodes: [], edges: [], byId: {} }; if (lastData) update(lastData); },
      setMe: function (m) { me = m; },
      destroy: function () { if (raf) cancelAnimationFrame(raf); if (ro) ro.disconnect(); if (io) io.disconnect(); el.innerHTML = ""; },
      size: function () { return state.nodes.length; }
    };
  }
  window.GKNetMap = { mount: mount, graph: graph };
})();
