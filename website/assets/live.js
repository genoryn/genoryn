/* genoryn.live • public, read-only snapshots from one Mainnet node. */
(() => {
  "use strict";
  const $ = id => document.getElementById(id);
  const dash = "—";
  const integer = n => Number.isSafeInteger(n) && n >= 0;
  const numeric = n => Number.isFinite(n) && n >= 0;
  const num = (n, decimals = 0) => numeric(n)
    ? GKI18N.num(n, { maximumFractionDigits: decimals }) : dash;
  const amount = n => integer(n) ? num(n / 1e8, 8) : dash;
  const gnr = n => integer(n) ? amount(n) + " GNR" : dash;
  const hash = h => typeof h === "string" && /^[a-f0-9]{64}$/i.test(h);
  const short = h => hash(h) ? h.slice(0, 8) + "…" + h.slice(-6) : dash;
  const utc = timestamp => integer(timestamp) && timestamp < 253402300800
    ? new Date(timestamp * 1000).toISOString().slice(0, 19).replace("T", " ") : dash;
  const now = () => Math.floor(Date.now() / 1000);
  const text = (id, value) => { $(id).textContent = value; };
  const url = height => "https://genoryn.io" + GKI18N.path("/explorer") + "#/block/" + height;
  const decimal = s => typeof s === "string" && /^\d{1,40}$/.test(s);
  const blockSize = 25;
  let tip = null, history = [], blocks = [], range = "24h", from = null;
  let map, chart, mapAt = 0, refreshing = false, lastPoll = 0;
  const requests = new Map();

  // Only the four constant public paths below are used. Superseded responses
  // cannot repaint a newer time range or a different page of the block list.
  async function load(key, path, show, failed) {
    requests.get(key)?.abort();
    const controller = new AbortController();
    requests.set(key, controller);
    const timeout = setTimeout(() => controller.abort(), 12000);
    try {
      const r = await fetch(path, {
        method: "GET", mode: "same-origin", credentials: "omit", redirect: "error",
        headers: { accept: "application/json" }, signal: controller.signal
      });
      if (!r.ok) throw new Error();
      const data = await r.json();
      if (requests.get(key) === controller) show(data);
    } catch {
      if (requests.get(key) === controller) failed();
    } finally {
      clearTimeout(timeout);
      if (requests.get(key) === controller) requests.delete(key);
    }
  }

  function fitDifficulty() {
    const el = $("difficulty");
    const value = tip?.difficulty;
    el.title = decimal(value) ? BigInt(value).toLocaleString(GKI18N.lang) : "";
    el.textContent = el.title || dash;
    if (el.title && el.scrollWidth > el.clientWidth) {
      el.textContent = BigInt(value).toLocaleString(GKI18N.lang, {
        notation: "compact", maximumSignificantDigits: 5
      });
    }
  }
  if (window.ResizeObserver) new ResizeObserver(fitDifficulty).observe($("difficulty"));
  else window.addEventListener("resize", fitDifficulty);

  function renderInfo(i) {
    for (const id of ["height", "tipHash"]) {
      if (i) $(id).href = url(i.height);
      else $(id).removeAttribute("href");
    }
    text("height", i ? "#" + num(i.height) : dash);
    text("blockTime", i && utc(i.timestamp) !== dash ? utc(i.timestamp) + " UTC" : dash);
    text("rate", numeric(i?.hashrate) ? GKCharts.fmtRate(i.hashrate) : dash);
    fitDifficulty();
    text("shareDifficulty", decimal(i?.share_difficulty)
      ? T("Share difficulty {n}", { n: BigInt(i.share_difficulty).toLocaleString(GKI18N.lang) }) : dash);
    const supply = integer(i?.supply) && integer(i.max_supply) && i.max_supply > 0 && i.max_supply >= i.supply;
    text("supply", supply ? num(i.supply / 1e8, 2) : dash);
    text("fraction", supply ? T("{n}% of maximum supply", { n: num(100 * i.supply / i.max_supply, 3) }) : dash);
    text("max", gnr(i?.max_supply));
    text("remaining", supply ? gnr(i.max_supply - i.supply) : dash);
    text("reward", gnr(i?.next_subsidy));
    text("pool", gnr(i?.reward_pool));
    text("notes", num(i?.note_count));
    text("mempool", num(i?.mempool));
    text("pending", num(i?.shares_pending));
    text("best", num(i?.best_peer_height));
    text("version", typeof i?.version === "string" ? i.version.slice(0, 60) : dash);
    text("pow", typeof i?.crypto?.pow === "string" ? i.crypto.pow.slice(0, 60) : dash);
    for (const [id, h] of [["tipHash", i?.tip], ["rootHash", i?.note_root], ["genesis", i?.genesis]]) {
      $(id).title = hash(h) ? h : "";
      text(id, short(h));
    }
    $("jump").max = i ? String(i.height) : "";
    $("status").dataset.online = String(!!i);
    text("status", i ? T("Live") : T("Node unavailable"));
    text("updated", i ? utc(now()).slice(11) + " UTC" : "");
    $("status").title = $("updated").textContent;
  }

  function mapLabel(p, kind) {
    if (!p) return "";
    if (kind === "tip") return TE("Block {n}", { n: num(p.height) });
    if (p.what === "miner") return TE("Miner {id} · {n} shares", { id: p.id, n: num(p.shares) });
    if (p.what === "paid") return TE("Payout {n}", { n: gnr(p.value) });
    if (p.what === "node") return TE("Public node · {n} peers", { n: num(p.peers) });
    return TE("Peer · block {n}", { n: num(p.height) });
  }
  function drawMap(d) {
    mapAt = d?.at || 0;
    text("snapshot", d ? utc(d.at).slice(11) + " UTC" : "");
    text("miners", num(d?.miners_total));
    text("peers", num(d?.peers_total));
    text("payouts", num(d?.tip?.payouts_total));
    text("inbound", num(d?.node?.inbound));
    text("seen", num(d?.nodes_24h));
    text("seenLabel", integer(d?.nodes_hours) ? T("Nodes seen · {n}h", { n: d.nodes_hours }) : T("Nodes seen"));
    $("map").hidden = !d;
    $("mapWait").hidden = !!d;
    for (const button of world.querySelectorAll("button:not(#expand)")) button.disabled = !d;
    if (!d) {
      text("mapWait", T("Map unavailable. Retrying automatically."));
      return;
    }
    if (!map) {
      map = GKNetMap.mount($("map"), {
        me: { nodeLabel: "genoryn.io" }, rings: true, describe: mapLabel,
        mode: $("modes").querySelector('[aria-pressed="true"]').dataset.mode,
        aria: T("Live map of the Genoryn network")
      });
    }
    map.update(d);
  }
  const getMap = () => load("map", "/v1/netmap", d => {
    if (d?.network !== "mainnet" || !integer(d.at) || d.at < now() - 180 || d.at > now() + 120 ||
        !integer(d.tip?.height) || !Array.isArray(d.peers) || !Array.isArray(d.miners)) throw new Error();
    drawMap(d);
  }, () => drawMap(null));

  const metrics = {
    hashrate: [GKCharts.fmtRate, T("Estimated from work across at least ten blocks when available.")],
    difficulty: [GKCharts.fmtNum, T("Mean mining difficulty in each sample.")],
    block_time: [n => num(n, 1) + " s", T("Mean seconds per block in each sample.")],
    txs: [GKCharts.fmtNum, T("Total transactions in each sample."), "bars"],
    miners: [GKCharts.fmtNum, T("Distinct mining addresses in each sample."), "bars"],
    shares: [n => num(n, 1), T("Mean shares per block in each sample."), "bars"],
    issued: [n => GKCharts.fmtNum(n / 1e8) + " GNR", T("Total GNR issued through each sample’s final block.")]
  };
  function plot(message) {
    const key = $("metric").value;
    const [fmt, note, kind] = metrics[key];
    const data = history.map(p => ({ t: p.t, h: p.h, v: numeric(p[key]) ? p[key] : null }));
    const values = data.map(p => p.v).filter(numeric);
    const ok = !!values.length;
    $("chart").hidden = !ok;
    $("chartWait").hidden = ok;
    text("chartWait", ok ? "" : message || T("No samples in this range."));
    text("chartNote", note);
    text("low", ok ? fmt(Math.min(...values)) : dash);
    text("high", ok ? fmt(Math.max(...values)) : dash);
    text("last", numeric(data.at(-1)?.v) ? fmt(data.at(-1).v) : dash);
    if (!ok) return;
    const opts = { fmt, kind: kind || "area", zero: !!kind, height: 225, label: $("metric").selectedOptions[0].textContent };
    if (chart) chart.update(data, opts);
    else chart = GKCharts.chart($("chart"), data, opts);
  }
  function getHistory() {
    return load("history", "/v1/stats?range=" + range, d => {
      if (d?.range !== range || !Array.isArray(d.points) ||
          !d.points.every(p => integer(p?.h) && utc(p.t) !== dash)) throw new Error();
      history = d.points;
      plot();
    }, () => {
      history = [];
      plot(T("History unavailable. Retrying automatically."));
    });
  }

  function renderBlocks(message) {
    const visible = blocks.filter(b => !$("txOnly").checked || b.txs > 0);
    const headers = [...document.querySelectorAll(".ledger th")];
    const fragment = document.createDocumentFragment();
    for (const b of visible) {
      const row = document.createElement("tr");
      const cells = ["#" + num(b.height), utc(b.timestamp), short(b.hash), num(b.txs), num(b.shares), num(b.size), amount(b.subsidy), amount(b.fees)];
      cells.forEach((value, k) => {
        const cell = document.createElement("td");
        cell.dataset.label = headers[k].textContent;
        if (k === 0 || k === 2) {
          const a = document.createElement("a");
          a.href = url(b.height);
          a.textContent = value;
          a.title = b.hash;
          cell.append(a);
        } else cell.textContent = value;
        row.append(cell);
      });
      fragment.append(row);
    }
    $("rows").replaceChildren(fragment);
    $("blockWait").hidden = !!visible.length;
    text("blockWait", message || T("No matching blocks on this page."));
    const sum = key => num(visible.reduce((total, b) => total + b[key], 0));
    text("totals", visible.length ? T("Shown here · {n} blocks · {txs} transactions · {bytes} bytes",
      { n: num(visible.length), txs: sum("txs"), bytes: sum("size") }) : "");
    $("older").disabled = !blocks.length || blocks.at(-1).height === 0;
    $("newer").disabled = !blocks.length || !tip || blocks[0].height >= tip.height;
    $("latest").disabled = from === null && !$("txOnly").checked;
  }
  function getBlocks(height = from) {
    if (from !== height) {
      from = height;
      $("jump").value = from === null ? "" : String(from);
      document.querySelector(".table-wrap").scrollTop = 0;
      blocks = [];
      renderBlocks(T("Loading blocks…"));
    }
    return load("blocks", "/v1/blocks?count=" + blockSize + (from === null ? "" : "&from=" + from), rows => {
      if (!Array.isArray(rows) || !rows.length || rows.length > blockSize || rows.some((b, index) =>
        !integer(b?.height) || !hash(b.hash) || utc(b.timestamp) === dash ||
        !integer(b.size) || !integer(b.txs) || !integer(b.shares) ||
        (index && b.height !== rows[index - 1].height - 1))) throw new Error();
      blocks = rows;
      renderBlocks();
    }, () => {
      blocks = [];
      renderBlocks(T("Blocks unavailable. Retrying automatically."));
    });
  }
  async function refresh(force = false) {
    if (refreshing || document.hidden) return;
    refreshing = true;
    $("reload").disabled = true;
    lastPoll = now();
    let changed = false;
    await load("info", "/v1/info", i => {
      if (i?.network !== "mainnet" || !integer(i.height) || !hash(i.tip)) throw new Error();
      changed = i.tip !== tip?.tip;
      tip = i;
      renderInfo(i);
    }, () => {
      for (const r of requests.values()) r.abort();
      requests.clear();
      tip = null;
      blocks = [];
      history = [];
      renderInfo(null);
      renderBlocks(T("Waiting for Mainnet data."));
      plot(T("Waiting for Mainnet data."));
      drawMap(null);
    });
    if (tip) {
      const work = [];
      if (force || now() - mapAt >= 60) work.push(getMap());
      if (force || changed || !history.length) work.push(getHistory());
      if (force || !blocks.length || (changed && from === null)) work.push(getBlocks());
      await Promise.allSettled(work);
    }
    refreshing = false;
    $("reload").disabled = false;
  }
  $("reload").onclick = () => refresh(true);
  $("metric").onchange = () => plot(tip ? "" : T("Waiting for Mainnet data."));
  function select(group, button) {
    for (const b of $(group).querySelectorAll("button")) b.setAttribute("aria-pressed", String(b === button));
  }
  $("ranges").onclick = e => {
    const btn = e.target.closest("[data-range]");
    if (!btn || range === btn.dataset.range) return;
    select("ranges", btn);
    range = btn.dataset.range;
    history = [];
    plot(tip ? T("Loading history…") : T("Waiting for Mainnet data."));
    if (tip) getHistory();
  };
  $("modes").onclick = e => {
    const btn = e.target.closest("[data-mode]");
    if (!btn) return;
    select("modes", btn);
    map?.setMode(btn.dataset.mode);
  };
  $("zoomIn").onclick = () => map?.zoomBy(0.82);
  $("zoomOut").onclick = () => map?.zoomBy(1.22);
  $("reset").onclick = () => map?.reset();
  $("txOnly").onchange = () => renderBlocks();
  $("find").onsubmit = e => {
    e.preventDefault();
    const h = $("jump").valueAsNumber;
    if (tip && integer(h) && h <= tip.height) getBlocks(h);
  };
  $("newer").onclick = () => getBlocks(blocks[0].height + blockSize >= tip.height ? null : blocks[0].height + blockSize);
  $("older").onclick = () => getBlocks(blocks.at(-1).height - 1);
  $("latest").onclick = () => {
    $("find").reset();
    if (tip) getBlocks(null);
  };
  renderBlocks(T("Loading blocks…"));

  const world = $("world");
  function screen(on) {
    world.classList.toggle("wide", on);
    document.body.classList.toggle("expanded", on);
    $("expand").setAttribute("aria-pressed", String(on));
    $("expand").title = on ? T("Exit full screen") : T("Full screen");
    $("expand").setAttribute("aria-label", $("expand").title);
    $("expand").querySelector("use").setAttribute("href", on ? "#lv-close" : "#lv-expand");
    for (const el of document.querySelectorAll("body > header, body > footer, main > :not(.stage), .history")) el.inert = on;
    $("expand").focus({ preventScroll: true });
  }
  $("expand").onclick = async () => {
    if (document.fullscreenElement) return document.exitFullscreen();
    if (world.classList.contains("wide")) return screen(false);
    try {
      await world.requestFullscreen();
    } catch {
      screen(true);
    }
  };
  document.addEventListener("fullscreenchange", () => screen(document.fullscreenElement === world));

  $("theme").onclick = () => {
    const root = document.documentElement;
    root.dataset.theme = root.dataset.theme === "light" ? "dark" : "light";
    try { localStorage.setItem("gk-theme", root.dataset.theme); } catch {}
  };
  const lang = document.querySelector(".nav-lang-btn");
  if (lang) {
    lang.onclick = () => lang.setAttribute("aria-expanded", String(lang.getAttribute("aria-expanded") !== "true"));
    document.addEventListener("click", e => {
      if (!e.target.closest(".nav-lang")) lang.setAttribute("aria-expanded", "false");
    });
  }
  document.addEventListener("keydown", e => {
    if (e.key !== "Escape") return;
    if (!document.fullscreenElement && world.classList.contains("wide")) screen(false);
    if (lang?.getAttribute("aria-expanded") === "true") {
      lang.setAttribute("aria-expanded", "false");
      lang.focus();
    }
  });
  refresh();
  setInterval(() => refresh(), 30000);
  document.addEventListener("visibilitychange", () => { if (!document.hidden && now() - lastPoll > 15) refresh(); });
})();
