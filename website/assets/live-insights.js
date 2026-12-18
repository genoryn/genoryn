/* Derived views of the same validated Mainnet snapshots as live.js. No extra polling. */
(() => {
  "use strict";
  const el = id => document.getElementById("ins-" + id);
  const text = (id, value) => { el(id).textContent = value; };
  const dash = "—";
  const valid = n => Number.isFinite(n) && n >= 0;
  const num = (n, digits = 0) => GKI18N.num(n, { maximumFractionDigits: digits });
  function median(values) {
    if (!values.length) return null;
    const sorted = [...values].sort((a, b) => a - b);
    const i = Math.floor(sorted.length / 2);
    return sorted.length % 2 ? sorted[i] : (sorted[i - 1] + sorted[i]) / 2;
  }

  // Durations are relative to the last sample, as in kryptond's Stats::series.
  // txs counts a whole sample, potentially multiple blocks. Never interpolate it.
  const spans = { "1h": [3600, 12], "6h": [21600, 24], "24h": [86400, 24],
    "7d": [604800, 14], "30d": [2592000, 30] };
  const slider = el("index");
  const controls = [...document.querySelectorAll("#insights [data-ins]")];
  let key = "txs", range = "", groups = [], values = [];
  const fmt = value => !valid(value) ? dash : key === "txs" ? num(value) : GKCharts.fmtRate(value);
  function stamp(t, axis = false) {
    const date = new Date(t * 1000).toISOString();
    if (!axis) return date.slice(0, 16).replace("T", " ");
    if (range === "24h") return date.slice(5, 16).replace("T", " ");
    return ["1h", "6h"].includes(range) ? date.slice(11, 16) : date.slice(5, 10);
  }
  function inspect(i) {
    const group = groups[i];
    if (!group) return;
    slider.value = String(i);
    const a = stamp(group.start), b = stamp(group.end);
    const when = a + " – " + (a.slice(0, 10) === b.slice(0, 10) ? b.slice(11) : b) + " UTC";
    const current = fmt(values[i]), previous = values[i - 1];
    const label = controls.find(button => button.dataset.ins === key).textContent;
    slider.setAttribute("aria-valuetext", when + " · " + label + " " + current);
    text("time", when);
    text("value", current);
    let comparison = "";
    if (valid(values[i]) && previous > 0) {
      const change = (values[i] / previous - 1) * 100;
      comparison = (change > 0 ? "+" : change < 0 ? "−" : "") + num(Math.abs(change), 1) + "%";
    }
    text("prev", fmt(previous));
    text("change", comparison);
    el("bars").querySelector(".ins-on")?.classList.remove("ins-on");
    el("bars").children[i].classList.add("ins-on");
  }
  function render(index) {
    values = groups.map(g => {
      const samples = g.points.map(p => p[key]);
      if (!samples.length || !samples.every(valid)) return null;
      const total = samples.reduce((a, b) => a + b, 0);
      return key === "txs" ? total : total / samples.length;
    });
    const data = values.filter(valid);
    const peak = data.length ? Math.max(...data) : null;
    text("median", fmt(median(data)));
    text("peak", fmt(peak));
    slider.disabled = !data.length;
    el("wait").hidden = !!data.length;
    el("bars").replaceChildren();
    if (!data.length) {
      slider.removeAttribute("aria-valuetext");
      text("change", "");
      for (const id of ["start", "end", "prev", "time", "value"]) text(id, dash);
      return;
    }
    text("start", stamp(groups[0].start, true));
    text("end", stamp(groups.at(-1).end, true));
    slider.max = String(groups.length - 1);
    slider.style.setProperty("--step", 100 / groups.length + "%");
    for (const v of values) {
      const bar = document.createElement("span");
      if (valid(v)) {
        const fill = document.createElement("i");
        fill.style.setProperty("--fill", (peak ? 100 * v / peak : 0) + "%");
        bar.append(fill);
      }
      el("bars").append(bar);
    }
    inspect(Math.min(index ?? groups.length - 1, groups.length - 1));
  }
  document.addEventListener("genoryn:history", ({ detail }) => {
    const { points } = detail;
    const selected = range === detail.range && !slider.disabled ? slider.valueAsNumber : null;
    range = detail.range;
    text("range", [...document.querySelectorAll("#ranges [data-range]")]
      .find(button => button.dataset.range === range)?.textContent || "");
    groups = [];
    if (points.length) {
      const end = points.at(-1).t;
      const [duration, count] = spans[range] || [Math.max(1, end - points[0].t), 24];
      const start = Math.max(0, end - duration), step = (end - start) / count;
      const boundary = i => Math.round(start + i * step);
      groups = Array.from({ length: count }, (_, i) => ({
        start: boundary(i), end: boundary(i + 1), points: []
      }));
      for (const p of points) {
        if (p.t < start || p.t > end) continue;
        const bucket = groups.find(g => p.t <= g.end);
        if (bucket) bucket.points.push(p);
      }
    }
    render(selected);
  });
  slider.addEventListener("input", () => inspect(slider.valueAsNumber));
  slider.addEventListener("pointermove", e => {
    if (slider.disabled || e.pointerType !== "mouse" || e.buttons) return;
    const rect = slider.getBoundingClientRect();
    const i = Math.floor((e.clientX - rect.left) / rect.width * groups.length);
    if (i !== slider.valueAsNumber) inspect(i);
  });
  for (const button of controls) button.addEventListener("click", () => {
    key = button.dataset.ins;
    controls.forEach(b => b.setAttribute("aria-pressed", String(b === button)));
    render(slider.disabled ? null : slider.valueAsNumber);
  });

  // Block size is the encoded length returned by block_and_size_at. Consensus
  // compares this length to MAX_BLOCK_BYTES (krypton-core/src/params.rs).
  const limit = 4 * 1024 * 1024;
  document.addEventListener("genoryn:blocks", ({ detail: { blocks } }) => {
    const n = blocks.length, counts = [0, 0, 0, 0, 0], gaps = [];
    let bytes = 0, largest = null, active = 0;
    blocks.forEach((b, i) => {
      if (!largest || b.size > largest.size) largest = b;
      bytes += b.size;
      if (b.txs > 0) active++;
      const older = blocks[i + 1];
      // Exclude the launch interval (genesis to block 1), missing and reversed times.
      if (!older || older.height === 0 || older.height + 1 !== b.height) return;
      const dt = b.timestamp - older.timestamp;
      if (!valid(dt)) return;
      gaps.push(dt);
      counts[Math.min(4, Math.floor(dt / 30))]++;
    });
    text("height", n ? "#" + num(blocks.at(-1).height) + " – #" + num(blocks[0].height) : dash);
    [...el("gaps").children].forEach((row, i) => {
      row.lastElementChild.textContent = gaps.length ? num(counts[i]) : dash;
      const fraction = gaps.length ? counts[i] / gaps.length : 0;
      row.querySelector(".ins-rail").style.setProperty("--fill", 100 * fraction + "%");
    });
    text("mid-time", gaps.length ? num(median(gaps), 1) + " s" : dash);
    text("active", n ? num(active) + " / " + num(n) : dash);
    const usage = n && bytes <= n * limit ? 100 * bytes / (n * limit) : null;
    text("capacity", valid(usage) ? num(usage, 3) + "%" : dash);
    el("fill").style.setProperty("--fill", (usage || 0) + "%");
    const link = el("largest");
    if (largest) {
      link.href = "https://genoryn.io" + GKI18N.path("/explorer") + "#/block/" + largest.height;
      link.title = "#" + num(largest.height) + " · " + num(largest.size) + " B";
      link.textContent = num(largest.size / 1024, 1) + " KiB";
    } else {
      link.removeAttribute("href");
      link.removeAttribute("title");
      link.textContent = dash;
    }
  });
})();
