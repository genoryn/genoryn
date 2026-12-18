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
  const decimal = s => typeof s === "string" && /^\d{1,40}$/.test(s);
  const blockSize = 25;
  let tip = null, history = [], blocks = [], range = "24h", from = null;
  let map, chart, mapAt = 0, refreshing = false, lastPoll = 0;
  const requests = new Map();

  // Only public snapshots and a validated block ID are requested. Ignore
  // superseded responses, including closely spaced block searches.
  async function load(key, path, show, failed, read = r => r.json()) {
    requests.get(key)?.abort();
    const controller = new AbortController();
    requests.set(key, controller);
    const timeout = setTimeout(() => controller.abort(), 12000);
    try {
      const r = await fetch(path, {
        method: "GET", mode: "same-origin", credentials: "omit", redirect: "error",
        headers: { accept: "application/json" }, signal: controller.signal
      });
      if (!r.ok) throw Object.assign(new Error(), { status: r.status });
      const data = await read(r);
      if (requests.get(key) === controller) show(data);
    } catch (error) {
      if (requests.get(key) === controller) failed(error);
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
      if (i) $(id).href = localBlock(id === "tipHash" ? i.tip : i.height);
      else $(id).removeAttribute("href");
    }
    text("height", i ? "#" + num(i.height) : dash);
    text("blockTime", i && utc(i.timestamp) !== dash ? utc(i.timestamp) + " UTC" : dash);
    text("rate", numeric(i?.hashrate) ? GKCharts.fmtRate(i.hashrate) : dash);
    // Preserve the node's full estimate, including decimals, next to the scaled rate.
    text("rateFull", numeric(i?.hashrate)
      ? GKI18N.num(i.hashrate, { maximumSignificantDigits: 17 }) + " H/s" : "");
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
  // Point selections, filters and rankings rely exclusively on the existing snapshot.
  let snapshot, picked;
  let detailsOpen = !window.matchMedia("(max-width: 860px)").matches;
  const layer = () => $("modes").querySelector('[aria-pressed="true"]').dataset.mode;
  const label = id => $(id).previousElementSibling.textContent;
  function item(tag, value) {
    const el = document.createElement(tag);
    el.textContent = value;
    return el;
  }
  function details(on) {
    detailsOpen = on;
    $("mapDetails").hidden = !snapshot || !on;
    $("inspect").setAttribute("aria-expanded", String(!$("mapDetails").hidden));
  }
  function showPoint(point, explicit = false) {
    if (!snapshot) return;
    picked = point;
    const d = snapshot, p = point?.info || d.tip, kind = point?.kind || "tip";
    const headings = document.querySelectorAll(".ledger th");
    const stats = $("selectedStats");
    stats.replaceChildren();
    const row = (key, value) => stats.append(item("dt", key), item("dd", value));
    const column = i => headings[i].textContent;
    text("selectedPoint", kind === "tip" ? "#" + num(p.height) : p.what === "node" ? "genoryn.io" : String(p.id || dash).slice(0, 32));
    if (kind === "tip") {
      row(column(1), integer(p.time) ? utc(p.time).slice(11) : dash);
      row(column(3), num(p.txs));
      row(label("payouts"), num(p.payouts_total));
      row(column(2), short(p.hash));
    } else if (p.what === "miner" || p.what === "paid") {
      if (p.what === "miner") {
        row(document.querySelector(".ranking p span").textContent, num(p.blocks));
        row(column(4), num(p.shares));
        row(column(0), num(p.last));
      }
      if (integer(p.value)) row(label("payouts"), gnr(p.value));
    } else {
      row(column(0), num(p.height));
      row(label("version"), typeof p.agent === "string" ? p.agent.slice(0, 45) : dash);
      if (p.what === "node") {
        row(label("peers"), num(p.peers));
        row(label("inbound"), num(d.node?.inbound));
      }
    }
    if (explicit) details(true);
    const mode = layer();
    map?.highlight?.(point && p.id ? info => info.id === p.id :
      mode === "peers" ? info => info.what === "peer" || info.what === "node" :
      mode === "paid" ? info => integer(info.value) : null);
  }
  function mapContext(d) {
    const span = integer(d?.window) ? T("Last {n} blocks", { n: num(d.window) }) : "";
    text("window", span);
    text("leaderWindow", span);
    const recent = $("recentBlocks"), leaders = $("topMiners");
    // Keep displayed records within the same bounded snapshot as netmap3d.
    const list = Array.isArray(d?.blocks) ? d.blocks.slice(0, 12).filter(b => integer(b?.height) && integer(b.time)) : [];
    recent.replaceChildren();
    for (const b of list) {
      const link = item("a", "");
      link.href = localBlock(b.height);
      link.append(item("strong", "#" + num(b.height)), item("time", utc(b.time).slice(11) + " UTC"));
      recent.append(link);
    }
    if (!list.length) recent.textContent = dash;
    const miners = (Array.isArray(d?.miners) ? d.miners.slice(0, 300) : [])
      .filter(m => typeof m?.id === "string" && integer(m.blocks) && integer(m.shares))
      .sort((a, b) => b.blocks - a.blocks || b.shares - a.shares).slice(0, 8);
    leaders.replaceChildren();
    for (const m of miners) {
      const entry = item("li", ""), button = item("button", "");
      button.type = "button";
      button.append(item("strong", m.id.slice(0, 24)), item("span", num(m.blocks)), item("span", num(m.shares)));
      button.onclick = () => {
        $("modes").querySelector('[data-mode="miners"]').click();
        showPoint({ kind: "miner", info: { ...m, what: "miner" } }, true);
        world.scrollIntoView({ block: "start" });
        $("hideDetails").focus({ preventScroll: true });
      };
      entry.append(button);
      leaders.append(entry);
    }
    if (!miners.length) leaders.append(item("li", dash));
  }

  function drawMap(d) {
    snapshot = d;
    details(detailsOpen);
    mapContext(d);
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
      picked = null;
      $("selectedStats").replaceChildren();
      text("selectedPoint", dash);
      text("mapWait", T("Map unavailable. Retrying automatically."));
      return;
    }
    if (!map) {
      map = GKNetMap.mount($("map"), {
        me: { nodeLabel: "genoryn.io" }, rings: true, describe: mapLabel,
        center: true, dist: window.matchMedia("(min-width: 1100px)").matches ? 2.55 : 3.1, mode: layer() === "miners" ? "miners" : "network",
        onSelect: point => showPoint(point, !!point),
        aria: T("Live map of the Genoryn network")
      });
    }
    map.update(d);
    // Refresh the selected details from this snapshot, dropping departed peers or payouts.
    const id = picked?.info?.id;
    const fresh = id && GKNetMap.graph?.(d, layer() === "miners" ? "miners" : "network")
      .nodes.find(n => n.info?.id === id && n.info.what === picked.info.what);
    showPoint(fresh || null);
  }
  const getMap = () => load("map", "/v1/netmap", d => {
    if (d?.network !== "mainnet" || !integer(d.at) || d.at < now() - 180 || d.at > now() + 120 ||
        !integer(d.tip?.height) || !Array.isArray(d.peers) || !Array.isArray(d.miners)) throw new Error();
    drawMap(d);
  }, () => drawMap(null));

  // A lookup is user-initiated (including a shared #block/<id> link).
  // Live polls update the Latest shortcut, never refetch the selected block.
  const localBlock = id => "#block/" + id;
  const explorer = path => "https://genoryn.io" + GKI18N.path("/explorer") + "#/" + path;
  const lookupLabel = $("lookupName").textContent;
  let selected = null, pending = "";
  function blockId(raw) {
    const value = raw.trim();
    if (hash(value)) return value.toLowerCase();
    if (!/^#?\d{1,16}$/.test(value)) return "";
    const h = Number(value.replace(/^#/, ""));
    return integer(h) ? String(h) : "";
  }
  function cancelLookup() {
    requests.get("lookup")?.abort();
    requests.delete("lookup");
    pending = "";
  }
  function lookupControls() {
    const h = selected?.header.height;
    $("previousBlock").disabled = !h;
    $("nextBlock").disabled = !tip || !selected?.confirmations || h >= tip.height;
    $("latestBlock").disabled = !tip || tip.tip === selected?.hash;
    text("latestHeight", tip ? "#" + num(tip.height) : "");
  }
  function lookupStatus(message) {
    selected = null;
    $("lookupBody").replaceChildren();
    text("lookupName", lookupLabel);
    text("lookupTime", "");
    text("lookupStatus", message);
    $("lookupStatus").hidden = !message;
    lookupControls();
  }
  function hashField(value, href) {
    if (!hash(value)) return item("span", dash);
    const row = item("div", "");
    row.className = "hash-field";
    const data = item(href ? "a" : "code", value);
    if (href) data.href = href;
    row.append(data);
    if (navigator.clipboard?.writeText) {
      const copy = item("button", T("Copy"));
      copy.type = "button";
      copy.onclick = async () => {
        try {
          await navigator.clipboard.writeText(value);
          copy.textContent = T("Copied");
          setTimeout(() => { copy.textContent = T("Copy"); }, 1500);
        } catch {
          const selection = window.getSelection();
          selection?.selectAllChildren(data);
        }
      };
      row.append(copy);
    }
    return row;
  }
  function fact(dl, name, value) {
    const box = item("div", ""), dd = item("dd", "");
    dd.append(value);
    box.append(item("dt", name), dd);
    dl.append(box);
  }
  function collection(parent, title, list, render, expanded = false) {
    const details = item("details", ""), summary = item("summary", title);
    summary.append(item("span", num(list.length)));
    details.open = expanded;
    details.append(summary);
    const more = item("button", T("Show more"));
    more.type = "button";
    let cursor = 0;
    function page() {
      const chunk = document.createDocumentFragment();
      const end = Math.min(cursor + 8, list.length);
      for (; cursor < end; cursor++) {
        const group = item("dl", "");
        render(group, list[cursor]);
        chunk.append(group);
      }
      more.before(chunk);
      more.hidden = cursor >= list.length;
    }
    more.onclick = page;
    details.append(more);
    page();
    parent.append(details);
  }
  async function readBlock(response) {
    // Preserve the node's uint64 nonce exactly, even above Number.MAX_SAFE_INTEGER.
    const raw = await response.text();
    return JSON.parse(raw.replace(/([,{]\s*"nonce"\s*:\s*)(0|[1-9]\d{0,19})(?=\s*[,}])/g, '$1"$2"'));
  }
  function renderBlock(b, id) {
    const h = b?.header;
    if (!integer(h?.height) || utc(h.timestamp) === dash || !hash(b.hash) ||
        (hash(id) ? b.hash.toLowerCase() !== id : String(h.height) !== id) ||
        !integer(b.confirmations) || !integer(b.size) || !integer(b.subsidy) || !integer(b.fees) ||
        !Array.isArray(b.txs) || !Array.isArray(b.payouts) || !Array.isArray(b.shares) ||
        !b.txs.every(t => hash(t?.txid) && integer(t.fee)) ||
        !b.payouts.every(p => hash(p?.owner) && integer(p.value)) ||
        !b.shares.every(s => hash(s?.hash) && integer(s.height) && hash(s.miner))) throw new Error();
    const fragment = document.createDocumentFragment();
    const stats = item("dl", "");
    stats.className = "block-stats";
    const headings = document.querySelectorAll(".ledger th");
    fact(stats, T("Confirmations"), b.confirmations ? num(b.confirmations) : T("Not in the main chain"));
    // Confirmations are a point-in-time result. Recheck on demand, never
    // extrapolate them from height alone (a competing block can have zero).
    const checked = item("button", "↻ " + utc(now()).slice(11) + " UTC");
    checked.type = "button";
    checked.title = $("reload").title;
    checked.setAttribute("aria-label", checked.title + " · " + checked.textContent);
    checked.onclick = () => lookup(id);
    stats.lastElementChild.append(checked);
    fact(stats, T("Transactions"), num(b.txs.length));
    fact(stats, headings[5].textContent, num(b.size));
    fact(stats, T("Shares"), num(b.shares.length));
    fact(stats, headings[6].textContent, amount(b.subsidy));
    fact(stats, headings[7].textContent, amount(b.fees));
    const links = item("dl", "");
    links.className = "block-ids";
    fact(links, headings[2].textContent, hashField(b.hash, explorer("block/" + b.hash)));
    fact(links, T("Previous"), hashField(h.prev, h.height ? localBlock(h.prev) : ""));
    fact(links, T("Miner"), hashField(b.miner));
    fragment.append(stats, links);
    const header = item("details", ""), fields = item("dl", "");
    header.append(item("summary", T("Block header")), fields);
    fact(fields, T("Version"), num(h.version));
    fact(fields, T("Difficulty"), decimal(h.difficulty) ? BigInt(h.difficulty).toLocaleString(GKI18N.lang) : dash);
    fact(fields, T("Nonce"), decimal(h.nonce) && BigInt(h.nonce) <= 18446744073709551615n ? h.nonce : dash);
    fact(fields, T("MMR root (light clients)"), hashField(h.mmr_root));
    fact(fields, T("Transaction root"), hashField(h.tx_root));
    fact(fields, T("Share root"), hashField(h.share_root));
    fact(fields, T("Note tree root"), hashField(h.note_root));
    fact(fields, T("Nullifier digest"), hashField(h.nullifier_digest));
    fact(fields, T("Output digest"), hashField(h.output_digest));
    fact(fields, T("Payout digest"), hashField(h.payout_digest));
    fragment.append(header);
    if (b.txs.length) collection(fragment, T("Transactions"), b.txs, (dl, t) => {
      fact(dl, T("Transaction"), hashField(t.txid, explorer("tx/" + t.txid)));
      fact(dl, T("Fee"), gnr(t.fee));
      fact(dl, headings[5].textContent, num(t.size));
      fact(dl, T("Proof") + " · " + headings[5].textContent, num(t.proof_bytes));
      fact(dl, T("Nullifiers"), Array.isArray(t.nullifiers) ? num(t.nullifiers.length) : dash);
      fact(dl, T("Commitments"), Array.isArray(t.commitments) ? num(t.commitments.length) : dash);
    }, true);
    if (b.payouts.length) collection(fragment, T("Payouts"), b.payouts, (dl, p) => {
      fact(dl, T("Miner"), hashField(p.owner));
      fact(dl, T("Paid"), gnr(p.value));
    });
    if (b.shares.length) collection(fragment, T("Shares"), b.shares, (dl, s) => {
      fact(dl, T("Share"), hashField(s.hash));
      fact(dl, T("Miner"), hashField(s.miner));
      const a = item("a", "#" + num(s.height));
      a.href = localBlock(s.height);
      fact(dl, T("Mined on block"), a);
    });
    const link = item("a", lookupLabel + " ↗");
    link.href = explorer("block/" + b.hash);
    link.className = "open-explorer";
    fragment.append(link);
    selected = b;
    text("lookupName", T("Block #{h}", { h: num(h.height) }));
    text("lookupTime", utc(h.timestamp) + " UTC");
    $("lookupBody").replaceChildren(fragment);
    $("lookupStatus").hidden = true;
    lookupControls();
  }
  function lookup(id) {
    cancelLookup();
    $("blockResult").hidden = false;
    $("blockQuery").value = id;
    $("blockQuery").setCustomValidity("");
    $("lookupTitle").focus({ preventScroll: true });
    window.scrollTo({ top: 0 });
    if (!tip) {
      pending = id;
      lookupStatus(T("Waiting for Mainnet data."));
      return;
    }
    lookupStatus(T("Loading blocks…"));
    load("lookup", "/v1/block/" + id, b => renderBlock(b, id), error => {
      lookupStatus(error.status === 404 ? T("Block not found.") : T("The node API is not reachable right now."));
    }, readBlock);
  }
  function goBlock(id) {
    const route = localBlock(id);
    if (location.hash === route) lookup(id);
    else location.hash = route;
  }
  function blockRoute() {
    const id = location.hash.startsWith("#block/") ? blockId(location.hash.slice(7)) : "";
    if (id) lookup(id);
    else if (!$("blockResult").hidden) {
      cancelLookup();
      $("blockResult").hidden = true;
      lookupStatus("");
    }
  }
  $("blockSearch").onsubmit = event => {
    event.preventDefault();
    const id = blockId($("blockQuery").value);
    if (id) goBlock(id);
    else {
      $("blockQuery").setCustomValidity(T("Enter a block height or a 64-character block hash."));
      $("blockQuery").reportValidity();
    }
  };
  $("blockQuery").oninput = () => $("blockQuery").setCustomValidity("");
  $("closeLookup").onclick = () => {
    window.history.replaceState(null, "", "#overview");
    blockRoute();
    $("blockSearch").reset();
    $("blockQuery").setCustomValidity("");
    $("blockQuery").focus({ preventScroll: true });
  };
  $("previousBlock").onclick = () => {
    if (selected?.header.height) goBlock(hash(selected.header.prev) ? selected.header.prev.toLowerCase() : String(selected.header.height - 1));
  };
  $("nextBlock").onclick = () => {
    if (selected?.confirmations && selected.header.height < tip?.height) goBlock(String(selected.header.height + 1));
  };
  $("latestBlock").onclick = () => { if (tip) goBlock(String(tip.height)); };
  window.addEventListener("hashchange", blockRoute);
  blockRoute();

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
  function setHistory(points) {
    history = points;
    document.dispatchEvent(new CustomEvent("genoryn:history", { detail: { range, points: history } }));
  }
  function getHistory() {
    return load("history", "/v1/stats?range=" + range, d => {
      if (d?.range !== range || !Array.isArray(d.points) ||
          !d.points.every(p => integer(p?.h) && utc(p.t) !== dash)) throw new Error();
      setHistory(d.points);
      plot();
    }, () => {
      setHistory([]);
      plot(T("History unavailable. Retrying automatically."));
    });
  }

  function renderBlocks(message) {
    document.dispatchEvent(new CustomEvent("genoryn:blocks", { detail: { blocks, tip } }));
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
          a.href = localBlock(k === 2 ? b.hash : b.height);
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
      lookupControls();
      if (pending) lookup(pending);
      else if (force && !$("blockResult").hidden && !requests.has("lookup")) blockRoute();
    }, () => {
      for (const r of requests.values()) r.abort();
      requests.clear();
      tip = null;
      if (!$("blockResult").hidden) {
        pending = "";
        lookupStatus(T("The node API is not reachable right now."));
      }
      blocks = [];
      setHistory([]);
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
    setHistory([]);
    plot(tip ? T("Loading history…") : T("Waiting for Mainnet data."));
    if (tip) getHistory();
  };
  $("modes").onclick = e => {
    const btn = e.target.closest("[data-mode]");
    if (!btn) return;
    select("modes", btn);
    map?.setMode(btn.dataset.mode === "miners" ? "miners" : "network");
    showPoint(null);
  };
  $("zoomIn").onclick = () => map?.zoomBy(0.82);
  $("zoomOut").onclick = () => map?.zoomBy(1.22);
  $("reset").onclick = () => { map?.reset(); showPoint(null); };
  $("inspect").onclick = () => details(!detailsOpen);
  $("hideDetails").onclick = () => { details(false); $("inspect").focus({ preventScroll: true }); };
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
    for (const el of document.querySelectorAll("body > header, body > footer, main > :not(.stage), .stage > :not(.world)")) el.inert = on;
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
