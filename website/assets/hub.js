(() => {
  "use strict";
  const menu = document.querySelector(".nav-lang-btn");
  menu.onclick = () => menu.setAttribute("aria-expanded", String(menu.getAttribute("aria-expanded") !== "true"));
  document.addEventListener("click", e => { if (!e.target.closest(".nav-lang")) menu.setAttribute("aria-expanded","false"); });
  document.addEventListener("keydown", e => { if (e.key === "Escape") menu.setAttribute("aria-expanded","false"); });
  document.getElementById("theme").onclick = () => {
    const d = document.documentElement.dataset;
    d.theme = d.theme === "dark" ? "light" : "dark";
    try { localStorage.setItem("gk-theme",d.theme); } catch {}
  };
  const rings = document.getElementById("orbits");
  for (let i = 0; i < 64; ++i) {
    const angle = i * Math.PI / 32;
    const el = document.createElementNS(rings.namespaceURI,"ellipse");
    el.setAttribute("cx", 200); el.setAttribute("cy", 200);
    el.setAttribute("rx", 156 + 26 * Math.cos(angle * 3));
    el.setAttribute("ry", 73 + 10 * Math.sin(angle * 5));
    el.setAttribute("transform", "rotate(" + i * 360 / 64 + " 200 200)");
    el.setAttribute("opacity", .38 + Math.sin(angle * 2) * .27);
    rings.append(el);
  }
  // Decorative wave lines stay independent of the reported network samples.
  if (document.body.dataset.page === "hub") {
    const svg = (tag, attrs) => {
      const el = document.createElementNS("http://www.w3.org/2000/svg", tag);
      for (const [name, value] of Object.entries(attrs)) el.setAttribute(name, value);
      return el;
    };
    const sections = [...document.querySelectorAll(".hero, .org-portals, footer")];
    for (const section of sections) {
      const field = svg("svg", {class:"org-waves", viewBox:"0 0 1200 340",
        preserveAspectRatio:"none", "aria-hidden":"true", focusable:"false"});
      for (let layer=0; layer<2; layer++) {
        const band = svg("g", {class:"org-band"});
        for (let i=0; i<10; i++) {
          const offset = 5 * i, y = 225 + 30 * layer;
          const path = "M-80 " + (y - offset) +
            " C170 " + (90 + offset) + " 340 " + (425 - offset * 2) + " 600 " + (196 + offset) +
            " S935 " + (4 - offset) + " 1280 " + (228 + offset * 2);
          band.append(svg("path",{d:path, opacity: (i + 3) / 14}));
          if (i === 6) band.append(svg("path", {d:path, class:"org-photon", pathLength:1000}));
        }
        field.append(band);
      }
      section.prepend(field);
    }
    // CSS handles motion. No frame loop, browser fingerprinting or pointer tracking.
    const hidden = () => document.body.classList.toggle("org-paused", document.hidden);
    hidden();
    document.addEventListener("visibilitychange", hidden);
    if ("IntersectionObserver" in window) {
      const observer = new IntersectionObserver(entries => {
        entries.forEach(entry => entry.target.classList.toggle("org-paused", !entry.isIntersecting));
      });
      sections.forEach(el => observer.observe(el));
    }
  }
  const fields = [...document.querySelectorAll("[data-stat]")];
  const at = document.getElementById("at");
  const format = new Intl.NumberFormat(document.documentElement.lang, { maximumFractionDigits: 2 });
  const network = document.body.dataset.page === "seed";
  if (network) {
    // Native <details> stays usable offline. A direct OS or troubleshooting
    // link opens its panel even when the visitor follows the same hash twice.
    function revealStep() {
      const step = document.getElementById(location.hash.slice(1));
      if (!step?.matches("details.seed-step")) return;
      step.open = true;
      step.scrollIntoView({block:"start"});
    }
    window.addEventListener("hashchange",revealStep);
    document.addEventListener("click", event => {
      const link = event.target.closest("a[href^='#']");
      if (link && link.hash === location.hash && !event.ctrlKey && !event.metaKey && !event.shiftKey) revealStep();
    });
    revealStep();
  }
  let busy = false;
  async function update() {
    if (document.hidden || busy) return;
    busy = true;
    const controller = new AbortController(), timeout = setTimeout(() => controller.abort(), 9000);
    try {
      if (network && location.hostname !== "genoryn.net") throw Error();
      const r = await fetch("/v1/info",{signal:controller.signal,cache:"no-store",credentials:"omit"});
      if (!r.ok) throw Error();
      const j = await r.json();
      if (j.chain_id !== "genoryn-krypton-mainnet-1" || j.genesis !== "3c10136cd72a74d673257249752522e0102b6268f5b8c348ba34ae36740ca3b3" || !Number.isSafeInteger(j.height)) throw Error();
      fields.forEach(el => {
        const key = el.dataset.stat, value = j[key];
        let s = "—";
        if (key === "hashrate" && Number.isFinite(value)) s = format.format(value/1e9) + " GH/s";
        else if (Number.isSafeInteger(value)) s = (key === "height" ? "#" : "") + format.format(value);
        else if (key === "difficulty" && /^\d{1,40}$/.test(value)) s = format.format(BigInt(value));
        else if ((key === "genesis" || key === "tip") && /^[a-f0-9]{64}$/.test(value)) s = value;
        else if (key === "version" && /^kryptond\/[\d.]+$/.test(value)) s = value;
        el.textContent = s;
      });
      document.body.classList.toggle("connected", j.peers > 0 && j.height >= j.best_peer_height - 1);
      at.textContent = network && j.best_peer_height > j.height + 1 ? format.format(j.height*100/j.best_peer_height) + " %" : new Date().toISOString().slice(11,19) + " UTC";
    } catch {
      document.body.classList.remove("connected");
      fields.forEach(el => {el.textContent="—";});
      at.textContent = "—";
    } finally { clearTimeout(timeout); busy = false; }
  }
  document.addEventListener("visibilitychange",update);
  setInterval(update, 30000);
  update();
})();
