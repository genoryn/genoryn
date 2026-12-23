(() => {
  "use strict";
  const byId = id => document.getElementById(id);
  const menu = document.querySelector(".nav-lang-btn");
  menu?.addEventListener("click", () => menu.setAttribute("aria-expanded", String(menu.getAttribute("aria-expanded") !== "true")));
  document.addEventListener("click", event => {
    if (!event.target.closest(".nav-lang")) menu?.setAttribute("aria-expanded", "false");
  });
  document.addEventListener("keydown", event => {
    if (event.key === "Escape") menu?.setAttribute("aria-expanded", "false");
  });
  byId("theme").onclick = () => {
    const html = document.documentElement;
    html.dataset.theme = html.dataset.theme === "dark" ? "light" : "dark";
    try { localStorage.setItem("gk-theme", html.dataset.theme); } catch {}
  };
  function revealStep() {
    const step = byId(location.hash.slice(1));
    const guide = byId("seed-guide");
    if (!step || !guide?.contains(step)) return;
    guide.open = true;
    if (step.matches("details.seed-step")) step.open = true;
    step.scrollIntoView({block:"start"});
  }
  window.addEventListener("hashchange", revealStep);
  document.addEventListener("click", event => {
    const link = event.target.closest("a[href^='#']");
    if (link && link.hash === location.hash && !event.ctrlKey && !event.metaKey && !event.shiftKey) revealStep();
  });
  revealStep();

  let note;
  byId("copyAddress").onclick = async () => {
    const address = byId("seedAddress");
    let success = false;
    try {
      await navigator.clipboard.writeText(address.textContent);
      success = true;
    } catch {
      const range = document.createRange();
      range.selectNodeContents(address);
      const selection = window.getSelection();
      selection?.removeAllRanges();
      selection?.addRange(range);
    }
    byId("copyOk").hidden = !success;
    byId("copyHint").hidden = success;
    clearTimeout(note);
    note = setTimeout(() => {
      byId("copyOk").hidden = byId("copyHint").hidden = true;
    }, 2400);
  };

  // Decorative radial count. A public aggregate never reveals individual peer addresses.
  const rays = byId("seedRays");
  function drawPeers(count) {
    const n = Math.min(count, 100);
    if (rays.childElementCount === n * 2) return;
    const content = document.createDocumentFragment();
    for (let i = 0; i < n; i++) {
      const theta = (i / n * 2 - 0.5) * Math.PI;
      const x = Math.cos(theta), y = Math.sin(theta);
      const radius = 72 + (i * 19 % 31);
      const ray = document.createElementNS(rays.namespaceURI, "path");
      const dot = document.createElementNS(rays.namespaceURI, "circle");
      ray.setAttribute("d", "M" + x*55 + " " + y*55 + "L" + x*radius + " " + y*radius);
      dot.setAttribute("cx", x*radius);
      dot.setAttribute("cy", y*radius);
      dot.setAttribute("r", i % 5 === 0 ? 2.4 : 1.65);
      content.append(ray, dot);
    }
    rays.replaceChildren(content);
  }

  const genesis = "3c10136cd72a74d673257249752522e0102b6268f5b8c348ba34ae36740ca3b3";
  const integer = value => Number.isSafeInteger(value) && value >= 0;
  const format = new Intl.NumberFormat(document.documentElement.lang, {maximumFractionDigits: 2});
  const clock = timestamp => new Date(timestamp).toISOString().slice(11,19) + " UTC";
  const pad = n => String(n).padStart(2,"0");
  const uptime = s => [Math.floor(s/3600), Math.floor(s/60)%60, s%60].map(pad).join(":");
  const fields = document.querySelectorAll("[data-stat]");
  function paint(status, values, time, count) {
    for (const el of byId("seedState").querySelectorAll("span")) el.hidden = el.id !== status;
    for (const el of fields) el.textContent = values[el.dataset.stat] ?? "—";
    byId("at").textContent = time;
    document.body.classList.toggle("connected", status === "seedSync");
    drawPeers(count);
  }

  // The status compares the seed with its own connected peers. It is never a
  // promise that the viewer's device can reach the P2P port or verify funds.
  function show(info, observed) {
    if (info.network !== "mainnet" || info.chain_id !== "genoryn-krypton-mainnet-1" ||
        info.genesis !== genesis || !integer(info.height) || !integer(info.best_peer_height) ||
        !integer(info.peers) || !integer(info.timestamp) || info.timestamp > 253402300799 ||
        typeof info.tip !== "string" || !/^[a-f0-9]{64}$/.test(info.tip)) throw Error();
    const known = info.peers > 0 && info.best_peer_height > 0;
    const lag = Math.max(0, info.best_peer_height - info.height);
    const age = observed / 1000 - info.timestamp;
    const status = !info.peers ? "seedAlone" : !known ? "seedUncertain" :
      lag ? "seedBehind" : age < -120 || age > 900 ? "seedUncertain" : "seedSync";
    const d = info.difficulty;
    const rate = info.hashrate;
    const values = {
      peers:format.format(info.peers), height:"#" + format.format(info.height),
      best_peer_height:known ? "#" + format.format(info.best_peer_height) : null,
      lag:known ? format.format(lag) : null,
      blockTime:clock(info.timestamp * 1000),
      uptime:integer(info.uptime) ? uptime(info.uptime) : null,
      mempool:integer(info.mempool) ? format.format(info.mempool) : null,
      hashrate:Number.isFinite(rate) && rate >= 0 ? format.format(rate / 1e9) + " GH/s" : null,
      difficulty:typeof d === "string" && /^\d{1,40}$/.test(d) ? format.format(BigInt(d)) : null,
      tip:info.tip, genesis,
      version:typeof info.version === "string" && /^kryptond\/\d{1,5}\.\d{1,5}\.\d{1,5}$/.test(info.version) ? info.version : null
    };
    paint(status, values, clock(observed), info.peers);
  }

  const refresh = byId("refreshSeed");
  let busy = false, last = -Infinity, goodUntil = 0;
  function unavailable() { paint("seedError", {}, "—", 0); }
  async function update() {
    if (document.hidden || busy || performance.now() - last < 5000) return;
    if (Date.now() > goodUntil && goodUntil > 0) unavailable();
    last = performance.now();
    refresh.disabled = busy = true;
    const controller = new AbortController(), timeout = setTimeout(() => controller.abort(), 8500);
    try {
      if (location.origin !== "https://genoryn.net") throw Error();
      const res = await fetch("/v1/info", {
        signal:controller.signal, credentials:"omit", cache:"no-store", redirect:"error", referrerPolicy:"no-referrer"
      });
      if (!res.ok || Number(res.headers.get("age")) > 90 ||
          Number(res.headers.get("content-length")) > 65536) throw Error();
      const text = await res.text();
      if (text.length > 65536) throw Error();
      const observed = Date.parse(res.headers.get("date"));
      if (!Number.isFinite(observed) || Math.abs(Date.now() - observed) > 90000) throw Error();
      show(JSON.parse(text), observed);
      goodUntil = observed + 90000;
    } catch { unavailable(); }
    finally {
      clearTimeout(timeout);
      busy = false;
      setTimeout(() => { if (!busy) refresh.disabled = false; }, Math.max(0, 5000 - (performance.now() - last)));
    }
  }
  refresh.onclick = update;
  document.addEventListener("visibilitychange", update);
  window.addEventListener("pageshow", update);
  setInterval(update, 30000);
  update();
})();


// Read-only illustrations. The examples never access wallet or network data.
(() => {
  const paper = document.getElementById("whitepaper");
  if (!paper) return;
  const form = paper.querySelector(".wp-payment");
  const model = paper.querySelector(".wp-issuance");
  if (form && model) {
    const tabs = form.querySelectorAll(".wp-switch button");
    const values = Array.from(form.querySelectorAll("dd")).slice(0, 3);
    const original = values.map(n => n.textContent);
    const hidden = form.querySelector("#wp-hidden").textContent;
    const feedback = form.querySelectorAll(".wp-feedback span");
    function selectMode(mode) {
      tabs.forEach((tab, i) => tab.setAttribute("aria-pressed", String(i === mode)));
      form.classList.toggle("wp-public", mode === 1);
      values.forEach((n, i) => {
        n.textContent = mode ? hidden : original[i];
        n.translate = !!mode;
      });
      feedback.forEach((n, i) => n.hidden = i !== mode);
    }
    tabs.forEach((button, mode) => button.addEventListener("click", () => selectMode(mode)));
    form.querySelector(".wp-switch").hidden = false;
    selectMode(0);

    // Match the mainnet subsidy schedule in krypton-core/src/emission.rs.
    // Height zero has no subsidy. The first payment follows at height one.
    const bars = model.querySelectorAll("button");
    const heights = new Intl.NumberFormat(document.documentElement.lang);
    const amounts = new Intl.NumberFormat(document.documentElement.lang, {maximumFractionDigits: 8});
    const first = i => heights.format(1 + 2100000 * i);
    const subsidy = i => amounts.format(Math.floor(500000000 / 2 ** i) / 100000000);
    function choose(n) {
      bars.forEach((b, i) => b.setAttribute("aria-pressed", String(n === i)));
      model.querySelector("#wp-height").textContent = first(n);
      model.querySelector("#wp-amount").textContent = subsidy(n);
    }
    bars.forEach((b, i) => {
      b.title = "#" + first(i) + " · " + subsidy(i) + " GNR";
      b.setAttribute("aria-label", i + " · " + b.title);
      b.addEventListener("click", () => choose(i));
    });
    choose(0);
    model.hidden = false;
  }

  // An engraved line pattern, drawn once and kept outside the text column.
  const group = document.getElementById("wp-lines");
  if (!group) return;
  for (let i = 0; i < 34; i++) {
    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    const d = "M -40 " + (60 + 9 * i) + " C 105 " + (685 - i * 14) +
      " 265 " + (55 + 6 * i) + " 495 " + (240 + 4 * i) +
      " S 760 " + (140 + i * 3) + " 970 " + (245 + 3 * i) +
      " C 1170 " + (500 - i * 12) + " 1250 " + (-155 + 20 * i) + " 1490 " + (333 - 6 * i);
    path.setAttribute("d", d);
    path.setAttribute("vector-effect", "non-scaling-stroke");
    group.append(path);
  }
})();
