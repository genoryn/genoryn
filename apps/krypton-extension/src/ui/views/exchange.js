/* Exchange: the price and the offer board, Quick Swap, publishing an offer, your swaps, the
   trade history, refunds, and the Bitcoin balance. Every swap is an atomic swap run by the
   engine; these pages show it and ask before anything is paid or locked. */
import { T, TE, TH, Tn, TR, getLang } from "../i18n.js";
import { esc, gnr, gnrShort, fmtN, btcFmt, fmtPx, btcIn, usd, midAddr, ago, dur, maskUrl } from "../format.js";
import { $, actions, ask, takePass, toast, icon, coin, put, copyText, show, download } from "../dom.js";
import { api } from "../api.js";
import { store, refresh, btcUsd } from "../state.js";
import { go, current } from "../shell.js";
import { qrImg } from "../qr.js";
import { sound } from "../sounds.js";
import { PAYMENTS_ONLY } from "../../distribution.js";

const BDV = { tab: "sell", page: 0, per: 8 };
const mkt = () => (store.BD && store.BD.market && store.BD.market.market) || (store.S.market && store.S.market.market) || {};
const pxMain = (p) => { const u = btcUsd(); return p != null && u > 0 ? usd((p * u) / 1e8) : fmtPx(p); };
const pxSub = (p) => { const u = btcUsd(); return p != null && u > 0 ? fmtPx(p) : ""; };
const mkStatus = (s) => ({ reliable: T("reliable market data"), moderate: T("moderate confidence"), low_liquidity: T("low liquidity"), low_confidence: T("low confidence"), stale: T("stale price"), insufficient: T("not enough trading data"), unavailable: T("price unavailable") })[s] || s;
const bdAgo = (s) => (s >= 172800 ? Tn(Math.floor(s / 86400), "{n} days", "{n} days") : s >= 3600 ? T("{n} h", { n: Math.floor(s / 3600) }) : T("{n} min", { n: Math.max(1, Math.floor(s / 60)) }));

async function loadBoard(poll) {
  try { store.BD = await api("/api/board", null, { poll }); } catch (e) { return null; }
  return store.BD;
}
async function loadBtc(poll) {
  try { store.BTC = await api("/api/btc", null, { poll }); } catch (e) { return null; }
  return store.BTC;
}
const btcFree = (b) => (b ? Math.max(0, Number(b.confirmed || 0) - Number(b.committed || 0)) : 0);

/* The bar at the top of every Exchange page: what can be traded now. */
function tradeBar() {
  const S = store.S, b = store.BTC, sp = Number((S.balance || {}).spendable || 0), u = btcUsd();
  return `<div class="tbar">
    <div>${coin("gnr", "coin-sm")}<b data-tb="gnr">${S.balance ? gnr(sp) + " GNR" : "-"}</b><em>${TE("spendable now")}</em></div>
    <div>${coin("btc", "coin-sm")}<b data-tb="btc">${b ? btcFmt(b.total / 1e8) + " BTC" : "-"}</b><em data-tb="btcu">${b && u && b.total ? esc("≈ " + usd((b.total / 1e8) * u)) : TE("Bitcoin balance")}</em></div>
  </div>`;
}
function paintBar() {
  const S = store.S, b = store.BTC, u = btcUsd();
  document.querySelectorAll('[data-tb="gnr"]').forEach((e) => { e.textContent = S.balance ? gnr((S.balance || {}).spendable) + " GNR" : "-"; });
  document.querySelectorAll('[data-tb="btc"]').forEach((e) => { e.textContent = b ? btcFmt(b.total / 1e8) + " BTC" : "-"; });
  document.querySelectorAll('[data-tb="btcu"]').forEach((e) => { e.textContent = b && u && b.total ? "≈ " + usd((b.total / 1e8) * u) : T("Bitcoin balance"); });
}

/* ---- Exchange: price, order book, your offers ---- */
function priceCard() {
  const m = mkt(), u = btcUsd(), n = (m.asks || 0) + (m.bids || 0), conf = m.confidence != null ? Number(m.confidence) : m.price != null ? 1 : 0;
  return `<section class="glass card mk-price">
    <div class="card-h"><h2>${icon("chart")}${TE("GNR price")}</h2><span class="muted small">${esc(((store.BD && store.BD.board) || "").replace(/^https?:\/\//, ""))}</span></div>
    <div class="big price-big">${esc(m.price != null ? (u ? usd((m.price * u) / 1e8) : fmtPx(m.price)) : n ? T("No swaps yet") : T("No offers yet"))}</div>
    <p class="muted">${esc(m.price != null ? T("Market {price} per GNR", { price: fmtPx(m.price) }) : T("The first completed swap sets the price."))}${m.change_24h != null ? " · " + esc(T("24 h: {pct} %", { pct: (m.change_24h > 0 ? "+" : "") + fmtN(m.change_24h, 1) })) : ""}</p>
    ${m.price != null ? `<div class="conf"><span>${esc(m.market_status ? mkStatus(m.market_status) : T("moderate"))} · ${Math.round(conf * 100)} %</span><i><s style="width:${Math.max(2, Math.round(conf * 100))}%"></s></i></div>` : ""}
    <div class="mk-best">
      <div><em>${TE("Buy at")}</em><b>${esc(m.best_ask ? pxMain(m.best_ask) : "-")}</b><span>${esc(m.best_ask ? pxSub(m.best_ask) : "")}</span></div>
      <div><em>${TE("Sell at")}</em><b>${esc(m.best_bid ? pxMain(m.best_bid) : "-")}</b><span>${esc(m.best_bid ? pxSub(m.best_bid) : "")}</span></div>
      <div><em>${TE("Last swap")}</em><b>${esc(m.last_price ? pxMain(m.last_price) : T("No swap yet"))}</b><span>${esc(T("{n} in 24 h", { n: m.trades || 0 }))}</span></div>
    </div>
    <div class="row-flex"><button class="btn btn-primary" data-action="go" data-to="quick">${icon("bolt")}${TE("Quick Swap")}</button><button class="btn" data-action="go" data-to="publish">${icon("globe")}${TE("Publish an offer")}</button></div>
  </section>`;
}

function offerRows() {
  const BD = store.BD || {}, mp = mkt().price;
  let list;
  if (BDV.tab === "mine") list = (BD.my_offers || []).filter((o) => !o.cancelled && !o.expired && !o.taken);
  else {
    const side = BDV.tab === "sell" ? "sell_gnr" : "buy_gnr";
    list = (BD.offers || []).filter((o) => o.side === side && !o.mine && (o.online !== false)).sort((a, b) => (side === "sell_gnr" ? a.price - b.price : b.price - a.price));
  }
  const pages = Math.max(1, Math.ceil(list.length / BDV.per));
  BDV.page = Math.min(BDV.page, pages - 1);
  const rows = list.slice(BDV.page * BDV.per, (BDV.page + 1) * BDV.per), big = Math.max(1, ...rows.map((o) => o.gnr));
  const vs = (p) => { if (!mp) return ""; const d = (p / mp - 1) * 100; return `<span class="${d >= 0 ? "bd-up" : "bd-dn"}">${d >= 0 ? "+" : ""}${d.toFixed(1)}%</span>`; };
  const act = (o) => BDV.tab === "mine" ? `<button class="btn" data-action="offer-cancel" data-id="${esc(o.id)}">${TE("Cancel")}</button>`
    : `<button class="btn ${o.side === "sell_gnr" ? "btn-primary" : ""}" data-action="offer-take" data-id="${esc(o.id)}">${o.side === "sell_gnr" ? TE("Buy") : TE("Sell")}</button>`;
  const body = rows.length ? rows.map((o) => `<div class="of-row"><i class="bd-depth" style="width:${Math.max(6, Math.round((o.gnr / big) * 100))}%"></i>
      <span class="of-p"><b>${esc(pxMain(o.price))}${o.auto ? ` <em class="bd-q" title="${TE("Quick Swap: anyone can swap any part of it, in one click")}">Quick</em>` : ""}</b><span>${esc(pxSub(o.price))} ${vs(o.price)}</span></span>
      <span class="of-a mono"><b>${esc(gnrShort(o.gnr))} GNR</b><span>${esc(o.btc_text)} BTC</span></span>
      <span class="of-x">${act(o)}</span></div>`).join("")
    : `<p class="muted">${BDV.tab === "mine" ? TE("No open offers. Take one from the book, or publish your own price below.") : BDV.tab === "sell" ? TE("No sell offers yet. Publish one: it sets the first price.") : TE("No buy offers yet.")}</p>`;
  const pager = pages > 1 ? `<div class="pager"><button class="btn" data-action="bd-page" data-p="${BDV.page - 1}" ${BDV.page ? "" : "disabled"} aria-label="${TE("Previous page")}">‹</button><span>${TE("Page {page} of {pages}", { page: BDV.page + 1, pages })}</span><button class="btn" data-action="bd-page" data-p="${BDV.page + 1}" ${BDV.page < pages - 1 ? "" : "disabled"} aria-label="${TE("Next page")}">›</button></div>` : "";
  return body + pager;
}

function bookCard() {
  const BD = store.BD || {}, n = (s) => (BD.offers || []).filter((o) => o.side === s && !o.mine && o.online !== false).length;
  const mine = (BD.my_offers || []).filter((o) => !o.cancelled && !o.expired && !o.taken).length;
  const t = (id, label, c) => `<button type="button" data-action="bd-tab" data-t="${id}" class="${BDV.tab === id ? "on" : ""}" aria-pressed="${BDV.tab === id}">${label} <em>${c}</em></button>`;
  return `<section class="glass card">
    <div class="card-h"><h2>${icon("book")}${TE("Order book")}</h2></div>
    <div class="seg" role="group" aria-label="${TE("Order book")}">${t("sell", TE("Sell offers"), n("sell_gnr"))}${t("buy", TE("Buy offers"), n("buy_gnr"))}${t("mine", TE("Mine"), mine)}</div>
    <div class="of-list" id="ofList">${offerRows()}</div>
    <p class="hero-note">${TE("Every offer has its coins behind it: a seller's GNR is set aside and proven to the board, a buyer's bitcoin waits in their own wallet. Each swap is atomic: both sides are paid, or both keep their coins.")}</p>
  </section>`;
}

export const exchange = {
  icon: "chart",
  title: () => T("Exchange"),
  sub: () => T("The GNR price, every offer on the board, and your own offers."),
  every: 15000,
  render() { return tradeBar() + `<div id="mkPrice">${priceCard()}</div><div id="mkBook">${bookCard()}</div>`; },
  async after(poll) { await Promise.all([loadBoard(poll), loadBtc(poll)]); if (current() !== "exchange") return; paintBar(); put("mkPrice", priceCard()); put("mkBook", bookCard()); },
  poll() { this.after(true); },
};

async function takeOffer(id) {
  const BD = store.BD || {}, o = (BD.offers || []).find((x) => x.id === id);
  if (!o) return toast(T("this offer is no longer on the board"), true);
  const buy = o.side === "sell_gnr", b = store.BTC || (await loadBtc()), free = btcFree(b), need = o.sats + 1000;
  if (buy && !(b && free >= need)) {
    if (await ask({ title: T("Add bitcoin to buy this"), icon: "swap", ok: T("Add bitcoin"), cancel: T("Not now"),
      body: `<p class="mtext">${b ? TH("Buying is paid from your Bitcoin balance. It has **{free} BTC** free and confirmed; this offer needs **{need} BTC** and the network fee.", { free: btcFmt(free / 1e8), need: btcFmt(need / 1e8) }) : TE("Buying is paid from your Bitcoin balance, which could not be read right now: the Bitcoin server did not answer. Try again in a moment.")}</p>
      <p class="mtext">${TE("There is no other way to buy: the seller's wallet locks GNR only for a buyer whose bitcoin it can see, so nobody can take an offer and never pay.")}</p>` })) btcAdd();
    return;
  }
  const u = btcUsd();
  const ok = await ask({
    title: buy ? T("Buy {gnr} GNR for {btc} BTC?", { gnr: gnrShort(o.gnr), btc: o.btc_text }) : T("Sell {gnr} GNR for {btc} BTC?", { gnr: gnrShort(o.gnr), btc: o.btc_text }), icon: "swap", ok: buy ? T("Buy") : T("Sell"), pass: true,
    body: `<div class="sum"><div class="sum-amt"><b>${esc(gnrShort(o.gnr))} GNR</b><span>${buy ? TE("for {amount} BTC", { amount: o.btc_text }) : TE("for {amount} BTC", { amount: o.btc_text })}${u ? " · " + esc(usd((o.sats / 1e8) * u)) : ""}</span></div>
      <div class="row">${TE("Price per GNR")}<b>${esc(fmtPx(o.price))}</b></div>
      <div class="row">${buy ? TE("Paid from") : TE("Paid into")}<b>${TE("your Bitcoin balance")}</b></div></div>
      <div class="rules"><ol>${buy ? `<li>${TH("**The seller's wallet sees your bitcoin, then locks its GNR for you.** Only when that lock has confirmed does your wallet pay the swap contract; then it claims the GNR. You do nothing more.")}</li><li>${TH("**If the offer is gone meanwhile, or the seller does not lock,** nothing is paid and your bitcoin stays in your balance.")}</li>`
        : `<li>${TH("**Your wallet locks the GNR only for a buyer whose bitcoin it has seen** on the Bitcoin chain, in the buyer's own wallet. If they then do not pay, the GNR comes back to you after about 21 hours.")}</li>`}
      <li>${TH("**Keep the wallet open until the swap is done.**")} ${TE("In the browser: keep a page of the wallet open, and the wallet unlocked.")}</li></ol></div>`,
  });
  const pw = takePass();
  if (!ok) return;
  try {
    // The terms confirmed above: the engine refuses if the offer is not the same any more.
    await api("/api/board/take", { id, address: "", password: pw, balance: true, gnr: String(o.gnr), sats: String(o.sats), side: o.side });
    toast(buy ? T("Swap started: paid from your Bitcoin balance once the seller's GNR is locked. Follow it under Your swaps") : T("Swap started: follow it under Your swaps"));
    loadBtc(); go("swaps");
  } catch (e) {
    if (!/offer changed/i.test(e.raw || e.message)) return needBtc(e);
    await loadBoard();
    if (current() === "exchange") { put("mkPrice", priceCard()); put("mkBook", bookCard()); }
    const now = ((store.BD || {}).offers || []).find((x) => x.id === id);
    ask({ title: T("The offer changed"), icon: "swap", ok: T("OK"), hideCancel: true,
      body: `<p class="mtext">${TE("Its terms are not the ones you confirmed, so nothing was taken and nothing was paid. Check the new terms on the board.")}</p>
        <div class="sum"><div class="row">${TE("You confirmed")}<b>${esc(gnrShort(o.gnr))} GNR · ${esc(o.btc_text)} BTC</b></div><div class="row">${TE("Now")}<b>${now ? esc(gnrShort(now.gnr)) + " GNR · " + esc(now.btc_text) + " BTC" : TE("no longer on the board")}</b></div></div>` });
  }
}

async function needBtc(e) {
  if (!/Add bitcoin to your balance first/.test(e.raw || e.message)) return toast(e.message, true);
  if (await ask({ title: T("Add bitcoin to your balance first"), icon: "swap", ok: T("Add bitcoin"), cancel: T("Not now"),
    body: '<p class="mtext">' + esc(e.message) + '</p><p class="mtext">' + TE("Buying is paid from your Bitcoin balance, and from nowhere else. That is how a seller's wallet can see that the bitcoin is there before it locks any GNR, and why nobody can take an offer and never pay.") + "</p>" })) btcAdd();
}

/* ---- Quick Swap ---- */
const QS = { side: "buy", unit: "btc", q: null, seq: 0, t: null, busy: false, pick: "" };
function qsLabels() {
  const buy = QS.side === "buy";
  return QS.unit === "gnr" ? { inL: buy ? T("You get") : T("You sell"), outL: buy ? T("You pay about") : T("You receive about"), inC: "GNR", outC: "btc" }
    : { inL: buy ? T("You pay") : T("You receive"), outL: buy ? T("You get about") : T("You sell about"), inC: QS.unit === "usd" ? "USD" : "BTC", outC: "gnr" };
}
function qsOrders() {
  const l = (store.BD && store.BD.quick) || [];
  if (!l.length) return "";
  const steps = (buy) => buy ? [T("Ask"), T("GNR locked"), T("Pay"), T("Claim"), T("Done")] : [T("Ask"), T("Lock"), T("Paid"), T("Claim"), T("Done")];
  const at = (p) => (p.state === "done" ? 5 : p.state === "asking" ? 0 : ({ requested: 1, accepted: 1, locked: 2, await_deposit: 2, deposited: 3, claiming: 4, done: 5 })[p.stage] || 1);
  return `<section class="glass card"><h2>${icon("history")}${TE("Your Quick Swaps")}</h2>${l.map((o) => `<div class="qso"><div class="qso-head"><b>${o.buying ? TE("Buy GNR") : TE("Sell GNR")}</b><span class="pill ${o.done ? "ok" : ""}">${o.done ? TE("finished") : TE("running")}</span></div>
    <p class="muted small">${esc(TR(o.status) || "")}</p>
    ${(o.parts || []).map((p, i) => `<div class="qsp"><div class="qsp-top"><span>${TH("Part {n} · **{gnr} GNR** for **{btc} BTC**", { n: i + 1, gnr: p.gnr_text, btc: p.btc_text })}</span></div><div class="qsp-steps">${steps(o.buying).map((n, k) => `<i class="${k < at(p) ? "on" : ""}" title="${esc(n)}"></i>`).join("")}</div>${p.status ? `<p class="qsp-msg">${esc(TR(p.status))}</p>` : ""}</div>`).join("")}</div>`).join("")}</section>`;
}

export const quick = {
  icon: "bolt",
  title: () => T("Quick Swap"),
  sub: () => T("Buy or sell GNR at the best prices on the board, in one step."),
  render() {
    const w = qsLabels(), seg = (a, k, v, l) => `<button type="button" data-action="${a}" data-v="${v}" class="${k === v ? "on" : ""}" aria-pressed="${k === v}">${l}</button>`;
    return tradeBar() + `<section class="glass card qs${QS.side === "sell" ? " sell" : ""}" id="qsCard">
      <div class="seg qs-side" role="group" aria-label="${TE("Buy or sell")}">${seg("qs-side", QS.side, "buy", TE("Buy GNR"))}${seg("qs-side", QS.side, "sell", TE("Sell GNR"))}</div>
      <label for="qsAmt" id="qsInL">${esc(w.inL)}</label>
      <div class="qs-in"><input id="qsAmt" inputmode="decimal" placeholder="0" autocomplete="off" data-input="qs-amount"><span class="qs-cur" id="qsCur">${esc(w.inC)}</span><button type="button" class="btn" data-action="qs-max">${TE("Max")}</button></div>
      <div class="seg qs-unit" role="group" aria-label="${TE("Unit")}">${QS.side === "buy" ? seg("qs-unit", QS.unit, "btc", "BTC") : ""}${seg("qs-unit", QS.unit, "gnr", "GNR")}${seg("qs-unit", QS.unit, "usd", "USD")}</div>
      <div class="qs-out" id="qsOutBox"><em id="qsOutL">${esc(w.outL)}</em><b id="qsOut">0</b><span id="qsOutSub" class="muted"></span></div>
      <div class="qs-quote" id="qsQuote"><p class="muted">${TE("Type an amount: the wallet finds the best prices on the board, across up to three offers.")}</p></div>
      <button class="btn btn-primary wide" id="qsGo" data-action="qs-go" disabled>${icon("bolt")}<span id="qsGoT">${QS.side === "buy" ? TE("Buy GNR") : TE("Sell GNR")}</span></button>
      <p class="hero-note">${TE("Each part is its own atomic swap with one offer: both sides are paid, or both keep their coins. Buying is paid from your Bitcoin balance.")}</p>
    </section><div id="qsOrders">${qsOrders()}</div>`;
  },
  every: 15000,
  async after() { await Promise.all([loadBoard(), loadBtc()]); paintBar(); put("qsOrders", qsOrders()); },
  poll() { loadBoard(true).then(() => { if (current() === "quick") put("qsOrders", qsOrders()); }); },
};

function qsAsk() {
  clearTimeout(QS.t);
  const v = ($("qsAmt") || {}).value || "";
  if (!v.trim() || !(Number(v.replace(/,/g, "")) > 0)) {
    QS.q = null;
    $("qsOut").textContent = "0"; $("qsOutSub").textContent = ""; $("qsGo").disabled = true;
    $("qsQuote").innerHTML = `<p class="muted">${TE("Type an amount: the wallet finds the best prices on the board, across up to three offers.")}</p>`;
    return;
  }
  $("qsGo").disabled = true;
  $("qsQuote").innerHTML = '<span class="skel" style="width:85%"></span><span class="skel" style="width:62%"></span>';
  QS.t = setTimeout(qsQuote, 380);
}
async function qsQuote() {
  const my = ++QS.seq, v = $("qsAmt").value.trim();
  let q;
  try { q = await api("/api/quick/quote", { side: QS.side, amount: v, unit: QS.unit }); }
  catch (e) { if (my === QS.seq) { QS.q = null; $("qsQuote").innerHTML = `<div class="qs-why">${esc(e.message)}</div>`; } return; }
  if (my !== QS.seq || current() !== "quick") return;
  QS.q = q;
  const ops = q.options || [], u = Number(q.btc_usd) || btcUsd(), combo = q.parts.length > 1;
  if (!ops.some((o) => o.id === QS.pick)) QS.pick = combo || !ops.length ? "" : ops[0].id;
  if (!ops.length && !q.parts.length) {
    $("qsQuote").innerHTML = `<div class="qs-why">${esc(TR(q.why) || T("Nothing to swap with right now."))}</div><button type="button" class="btn wide qs-pub" data-action="qs-publish">${icon("globe")}${TE("Publish an offer")}</button>`;
    return qsPick();
  }
  const opt = (id, i, o, more) => `<button type="button" class="qs-opt" data-action="qs-pick" data-v="${esc(id)}" style="--i:${Math.min(i, 8)}" aria-pressed="false"><b>${esc(fmtPx(o.price))}</b><em>${u ? esc("≈ " + usd((o.price * u) / 1e8)) : ""}</em><span>${TE("{gnr} GNR for {btc} BTC", { gnr: gnrShort(o.gnr), btc: btcFmt(o.sats / 1e8) })}${more ? " · " + esc(more) : ""}</span><em>${esc(qsVs(o.vs_market))}</em></button>`;
  $("qsQuote").innerHTML = `<div class="qs-opts" role="group" aria-label="${TE("Offers on the board")}">${combo ? opt("", 0, q, Tn(q.parts.length, "across {n} offer", "across {n} offers", { n: q.parts.length })) : ""}${ops.map((o, i) => opt(o.id, i + (combo ? 1 : 0), o)).join("")}</div><div id="qsSel"></div>`;
  qsPick();
}
/* What the user picked: one offer from the list (any price, shown against the market price),
   or the best prices across up to three offers (QS.pick ""). */
function qsSel() {
  const q = QS.q;
  if (!q) return null;
  const o = (q.options || []).find((x) => x.id === QS.pick);
  if (o) return { id: o.id, gnr: o.gnr, sats: o.sats, price: o.price, fee: o.fee, vs: o.vs_market, short: o.short, n: 1 };
  return q.parts.length ? { id: "", gnr: q.gnr, sats: q.sats, price: q.price, fee: q.fee, vs: q.vs_market, short: q.short, n: q.parts.length, limit: q.limit } : null;
}
const qsVs = (v) => (v != null ? T("{pct}% vs market", { pct: (v >= 0 ? "+" : "") + v.toFixed(1) }) : "");
/* Shows the picked offer's terms: the amount box, the rows under the list and the button. */
function qsPick() {
  const q = QS.q;
  if (!q || !$("qsQuote")) return;
  const s = qsSel(), w = qsLabels(), u = Number(q.btc_usd) || btcUsd();
  document.querySelectorAll("#qsQuote .qs-opt").forEach((b) => { const on = !!s && b.dataset.v === s.id; b.classList.toggle("on", on); b.setAttribute("aria-pressed", on); });
  $("qsOut").textContent = s ? (w.outC === "gnr" ? gnrShort(s.gnr) + " GNR" : btcFmt(s.sats / 1e8) + " BTC") : "0";
  $("qsOutSub").textContent = s && u ? "≈ " + usd((s.sats / 1e8) * u) + (s.vs != null ? " · " + qsVs(s.vs) : "") : "";
  const row = (k, v2) => `<span>${k}</span><b>${v2}</b>`, box = $("qsSel");
  if (box) box.innerHTML = s ? `<div class="qs-q">${row(s.n > 1 ? TE("Average price per GNR") : TE("Price per GNR"), esc(fmtPx(s.price) + (u ? " · " + usd((s.price * u) / 1e8) : "")))}${row(q.buying ? TE("You pay") : TE("You receive"), esc(btcFmt(s.sats / 1e8)) + " BTC")}${row(q.buying ? TE("You get") : TE("You sell"), esc(gnrShort(s.gnr)) + " GNR")}${row(TE("Bitcoin network fee"), "≈ " + esc(btcFmt(s.fee / 1e8)) + " BTC")}</div>
    ${s.n > 1 ? `<div class="qs-parts">${q.parts.map((p, i) => `<i>${TE("Part {n}: {amount} GNR at {price}", { n: i + 1, amount: p.gnr_text, price: fmtPx(p.price) })}</i>`).join("")}</div>` : ""}
    ${s.short ? `<div class="qs-why">${s.id ? TE("This offer holds less than that: only {amount} is swapped, nothing more.", { amount: q.buying ? gnrShort(s.gnr) + " GNR" : btcFmt(s.sats / 1e8) + " BTC" }) : TE("The board has less than that at this moment: this swaps {amount}. Swap again later for the rest.", { amount: q.buying ? gnrShort(s.gnr) + " GNR" : btcFmt(s.sats / 1e8) + " BTC" })}</div>` : ""}
    ${!s.id && !q.can && q.why ? `<div class="qs-why">${esc(TR(q.why))}</div>` : ""}` : "";
  $("qsGo").disabled = !(s && (s.id || q.can) && !QS.busy);
}

/* ---- Publish an offer ---- */
const PUB = { side: "sell_gnr" };
export const publish = {
  icon: "globe",
  title: () => T("Publish an offer"),
  sub: () => T("Sell or buy GNR at a price of your own, paid from or into your Bitcoin balance."),
  render() {
    const sell = PUB.side === "sell_gnr", seg = (v, l) => `<button type="button" data-action="pub-side" data-v="${v}" class="${PUB.side === v ? "on" : ""}" aria-pressed="${PUB.side === v}">${l}</button>`;
    const mine = ((store.BD && store.BD.my_offers) || []).filter((o) => !o.cancelled && !o.expired && !o.taken);
    return tradeBar() + `<section class="glass card">
      <div class="seg" role="group" aria-label="${TE("Buy or sell")}">${seg("sell_gnr", TE("Sell GNR"))}${seg("buy_gnr", TE("Buy GNR"))}</div>
      <div class="pub-grid">
        <div><label for="pubGnr">${TE("Amount (GNR)")}</label><input id="pubGnr" inputmode="decimal" autocomplete="off" data-input="pub-calc" placeholder="100"></div>
        <div><label for="pubBtc">${TE("For (BTC)")}</label><input id="pubBtc" inputmode="decimal" autocomplete="off" data-input="pub-calc" placeholder="0.0097"></div>
      </div>
      <p class="pub-per" id="pubPer">${esc(mkt().price ? T("Market price now: {price}. Set any price you like.", { price: fmtPx(mkt().price) }) : T("Set any price you like: your offer can set the first market price."))}</p>
      <label class="mcheck"><input type="checkbox" id="pubAuto" data-change="pub-auto"> <span><b>${TE("Quick Swap offer")}</b> ${TE("Anyone can swap any part of it, in one click. It is listed as up to three lots.")}</span></label>
      <div id="pubAutoBox" class="hidden"><label for="pubMin">${TE("Smallest part (GNR, optional)")}</label><input id="pubMin" inputmode="decimal" autocomplete="off" placeholder="${TE("automatic")}"></div>
      <label for="pubDur">${TE("On the board for")}</label>
      <select id="pubDur"><option value="1">${TE("1 hour")}</option><option value="24" selected>${TE("24 hours")}</option><option value="72">${esc(Tn(3, "{n} days", "{n} days"))}</option><option value="168">${TE("1 week")}</option><option value="720">${TE("1 month")}</option></select>
      ${sell ? `<label class="mcheck"><input type="checkbox" id="pubBal" checked data-change="pub-bal"> ${TE("Receive the bitcoin into my Bitcoin balance")}</label><div id="pubAddrBox" class="hidden"><label for="pubAddr">${TE("Your Bitcoin address to receive the bitcoin")}</label><input id="pubAddr" class="mono" maxlength="100" spellcheck="false" autocomplete="off" placeholder="bc1q…"></div>`
        : `<p class="muted small">${TE("Paid from my Bitcoin balance")} · ${esc(T("{btc} BTC free and confirmed", { btc: btcFmt(btcFree(store.BTC) / 1e8) }))}</p>`}
      <button class="btn btn-primary wide" data-action="pub-go">${icon("globe")}${TE("Publish")}</button>
    </section>
    <section class="glass card"><h2>${icon("book")}${TE("Your open offers")}</h2>${mine.length ? mine.map((o) => `<div class="bd-mine"><span>${o.side === "sell_gnr" ? TE("Selling {amount} GNR", { amount: o.gnr_text }) : TE("Buying {amount} GNR", { amount: o.gnr_text })} · ${esc(fmtPx(o.price))}</span><button class="btn" data-action="offer-cancel" data-id="${esc(o.id)}">${TE("Cancel")}</button></div>`).join("") : `<p class="muted empty">${icon("book")}${TE("No open offers yet. The form above publishes one.")}</p>`}</section>`;
  },
  async after() { await Promise.all([loadBoard(), loadBtc()]); if (current() === "publish") { paintBar(); } },
};

/* ---- Your swaps ---- */
const SW_STEPS2 = () => [T("Request"), T("Accept"), T("GNR locked"), T("Pay"), T("Claim"), T("Done")];
const SW_AT2 = { requested: 1, accepted: 2, locked: 3, await_deposit: 3, deposited: 4, claiming: 5, done: 6, refunding: 4, refunded: 6, failed: 2 };
function swLabel(s) {
  const buy = s.role === "btc_seller";
  if (s.peer_gone) return T("Not paid · GNR returns by itself");
  if (s.stage === "await_deposit" && s.auto_pay) return T("Paying by itself");
  return ({ requested: T("Waiting for the seller"), accepted: buy ? T("Waiting for the GNR lock") : T("Locking the GNR"), locked: T("GNR locked · waiting for payment"), await_deposit: T("Pay now"), deposited: buy ? T("Paid · waiting for the seller") : T("Payment received"), claiming: buy ? T("Claiming your GNR") : T("Taking the bitcoin"), done: T("Done"), refunding: T("Refunding"), refunded: T("Refunded"), failed: T("Stopped") })[s.stage] || s.stage;
}
function swapCard(s) {
  const at = SW_AT2[s.stage] || 0, buy = s.role === "btc_seller";
  const row = (k, v) => (v == null || v === "" ? "" : `<div class="row">${k}<b class="mono">${esc(v)}</b></div>`);
  const log = (s.log || []).slice(-12).reverse().map(([t, m]) => `<li>${esc(new Date(t * 1000).toLocaleString(getLang()))} · ${esc(TR(m))}</li>`).join("");
  return `<div class="glass swc${s.stage === "done" ? " swc-done" : ""}"><div class="swc-head"><span class="swc-pair">${coin(buy ? "btc" : "gnr", "coin-pair")}${coin(buy ? "gnr" : "btc", "coin-pair")}</span><b>${buy ? TE("Buy {amount} GNR", { amount: s.gnr_text }) : TE("Sell {amount} GNR", { amount: s.gnr_text })}</b><span class="muted">${TE("for {amount} BTC", { amount: s.btc_text })}</span><span class="pill${s.stage === "done" ? " ok" : ""}">${esc(swLabel(s))}</span></div>
    <div class="swc-steps">${SW_STEPS2().map((n, i) => `<i class="${i < at ? "on" : ""}">${esc(n)}</i>`).join("")}</div>
    <p class="swc-status">${esc(TR(s.status))}</p>
    ${!s.finished ? `<p class="swc-keep">${TE("Keep this wallet open and unlocked until this swap is done: it finishes the swap soonest. If it closes, the other side's wallet and the nodes that watch swaps can finish it for you, and they can only pay you.")}</p>` : ""}
    ${s.cancellable ? `<div class="swc-acts"><button class="btn" data-action="swap-cancel" data-id="${esc(s.id)}">${TE("Cancel swap")}</button><span class="muted">${buy ? TE("You have paid nothing yet.") : TE("Nothing is locked yet.")}</span></div>` : ""}
    <details><summary>${TE("Details")}</summary>${row(TE("You receive"), s.receive_text)}${row(TE("Your Bitcoin address"), s.btc_address)}${row(TE("Contract address"), s.htlc_address)}${row(TE("GNR refunds to the seller from block"), s.gnr_refund_height)}${row(TE("Bitcoin refunds to the buyer after block"), s.btc_refund_height)}${row(TE("Hash lock"), s.hash)}${row(TE("Swap id"), s.id)}<ol class="swc-log">${log}</ol></details></div>`;
}
const SWS = { d: null, seen: null };
export const swaps = {
  icon: "history",
  title: () => T("Your swaps"),
  sub: () => T("Every swap of this wallet: running, completed and refunded."),
  every: 8000,
  render() { return `<div id="legacyOffers"></div><div id="swList"><p class="muted">${TE("Loading…")}</p></div>`; },
  async after(poll) {
    if (PAYMENTS_ONLY) {
      await loadBoard(poll);
      if (current() !== "swaps") return;
      const open = (store.BD?.my_offers || []).filter(o => !o.cancelled && !o.expired && !o.taken);
      put("legacyOffers", open.map(o => `<div class="glass card row-flex"><span>${esc(gnrShort(o.gnr))} GNR · ${esc(o.btc_text)} BTC</span>
        <button class="btn" data-action="offer-cancel" data-id="${esc(o.id)}">${TE("Cancel the offer")}</button></div>`).join(""));
    }
    try { SWS.d = await api("/api/swaps", null, { poll }); } catch (e) { if (!e.walletChanged) put("swList", `<p class="muted">${esc(e.message)}</p>`); return; }
    const list = SWS.d.swaps || [], live = list.filter((s) => !s.finished), past = list.filter((s) => s.finished);
    const done = list.filter((s) => s.stage === "done").map((s) => s.id);
    if (SWS.seen && done.some((id) => !SWS.seen.has(id))) sound("swap");
    SWS.seen = new Set(done);
    put("swList", (SWS.d.active ? "" : `<div class="glass card warn-card">${esc(TR(SWS.d.reason) || "")}</div>`)
      + `<h3 class="sec-h">${TE("In progress")} <span class="muted">${live.length || ""}</span></h3>` + (live.length ? live.map(swapCard).join("") : `<p class="muted empty">${icon("swap")}${PAYMENTS_ONLY ? "0" : TE("No swap in progress. Take an offer from the board, or publish your own.")}</p>`)
      + (past.length ? `<h3 class="sec-h">${TE("Finished")} <span class="muted">${past.length}</span></h3>` + past.slice(0, 50).map(swapCard).join("") : ""));
  },
  poll() { this.after(true); },
};

/* ---- Trade history ---- */
function lineChart(points) {
  if (points.length < 2) return "";
  const W = 600, H = 150, pad = 8, vs = points.map((p) => p.v), lo = Math.min(...vs), hi = Math.max(...vs), r = hi - lo || 1;
  const xy = points.map((p, i) => [pad + (i / (points.length - 1)) * (W - 2 * pad), H - pad - ((p.v - lo) / r) * (H - 2 * pad)]);
  const d = xy.map((q, i) => (i ? "L" : "M") + q[0].toFixed(1) + "," + q[1].toFixed(1)).join("");
  return `<svg class="th-chart" viewBox="0 0 ${W} ${H}" preserveAspectRatio="none" role="img" aria-label="${TE("Price per GNR, day by day")}"><path class="a" d="${d}L${W - pad},${H}L${pad},${H}Z"/><path class="l" d="${d}"/></svg>`;
}
const TRD = { page: 0, per: 20 };
export const trades = {
  icon: "chart",
  title: () => T("Trade history"),
  sub: () => T("Every completed GNR swap with its price, in charts and in full, and your own trades."),
  render() { return `<section class="glass card" id="thTop"><p class="muted">${TE("Loading…")}</p></section><section class="glass card"><h2>${icon("history")}${TE("Completed swaps")}</h2><div id="thRows"></div></section><section class="glass card"><div class="card-h"><h2>${icon("wallet")}${TE("Your trades")}</h2><button type="button" class="btn btn-sm" data-action="th-csv">${icon("download")}${TE("Export CSV")}</button></div><div id="thMine"></div></section>`; },
  async after() {
    if (!store.BD) await loadBoard();
    const u = btcUsd(), px = (p) => (p == null ? "-" : u ? usd((p * u) / 1e8) : fmtPx(p));
    try {
      const s = await api("/api/trades/summary"), a = (s.all && s.all.verified_figures) || s.all || {}, d = s.day || {};
      const k = (l, v, sub) => `<div class="kpi"><span>${l}</span><b>${esc(v)}</b><em>${esc(sub || "")}</em></div>`;
      put("thTop", `<h2>${icon("chart")}${TE("Price per GNR, day by day")}</h2>${lineChart((s.days || []).filter((x) => x.median).map((x) => ({ v: x.median })))}
        <div class="kpis">${k(T("Median"), px(a.median), fmtPx(a.median))}${k(T("Volume-weighted"), px(a.vwap), fmtPx(a.vwap))}${k(T("Swaps"), fmtN(a.swaps || s.all.swaps), T("{n} in 24 h", { n: d.swaps || 0 }))}${k(T("GNR swapped"), gnrShort(a.gnr), btcFmt((a.sats || 0) / 1e8) + " BTC")}</div>`);
    } catch (e) { put("thTop", `<p class="muted">${esc(e.message)}</p>`); }
    this.page();
    try {
      const r = await api("/api/trades/mine"), l = r.trades || [];
      put("thMine", l.length ? `<div class="th-tbl">${l.slice(0, 50).map((x) => `<div class="th-row"><span>${esc(new Date(x.at * 1000).toLocaleDateString(getLang()))}</span><span class="th-side">${x.side === "buy" ? TE("Bought GNR") : TE("Sold GNR")}</span><b>${esc(px(x.price))}</b><span class="mono">${esc(gnrShort(x.gnr))} GNR</span></div>`).join("")}</div>` : `<p class="muted">${TE("This wallet has not completed a swap yet. Take an offer on the board, or publish your own.")}</p>`);
    } catch (e) { put("thMine", `<p class="muted">${TE("Unlock the wallet to see your own trades.")}</p>`); }
  },
  async page() {
    const u = btcUsd(), px = (p) => (u ? usd((p * u) / 1e8) : fmtPx(p));
    let r;
    try { r = await api(`/api/trades?offset=${TRD.page * TRD.per}&limit=${TRD.per}`); } catch (e) { return put("thRows", `<p class="muted">${esc(e.message)}</p>`); }
    const total = Number(r.total) || 0, pages = Math.max(1, Math.ceil(total / TRD.per));
    put("thRows", ((r.swaps || []).length ? `<div class="th-tbl">${r.swaps.map((x) => `<div class="th-row"><span>${esc(ago(x.at))}</span><b>${esc(px(x.price))}</b><span class="mono">${esc(gnrShort(x.gnr))} GNR</span><span class="mono">${esc(btcFmt(x.sats / 1e8))} BTC${x.verified ? ` <i class="bd-ok" title="${TE("Found on the Bitcoin chain")}">✓</i>` : ""}</span></div>`).join("")}</div>` : `<p class="muted empty">${icon("history")}${TE("No completed swaps yet.")}</p>`)
      + (pages > 1 ? `<div class="pager"><button class="btn" data-action="th-page" data-p="${TRD.page - 1}" ${TRD.page ? "" : "disabled"} aria-label="${TE("Previous page")}">‹</button><span>${TE("Page {n} of {m}", { n: fmtN(TRD.page + 1), m: fmtN(pages) })}</span><button class="btn" data-action="th-page" data-p="${TRD.page + 1}" ${TRD.page < pages - 1 ? "" : "disabled"} aria-label="${TE("Next page")}">›</button></div>` : ""));
  },
};

/* ---- Refunds ---- */
const RF = { d: null, f: "all" };
const RF_KIND = () => ({ "offer-ended": T("Buy offer ended without a seller"), "offer-cancelled": T("Buy offer cancelled"), "offer-down": T("Buy offer taken down by the board"), "offer-left": T("Left over after a buy offer's swap"), "offer-open": T("Bitcoin of your open buy offer"), "take-returned": T("Purchase that did not start"), "swap-refund": T("Swap that did not happen: refund"), "late-refund": T("Payment that bounced: refund"), "extra-refund": T("Extra payment into a contract: refund"), "contract-waiting": T("In a swap contract, waiting for its refund"), "extra-waiting": T("Extra payment in a swap contract"), "balance-added": T("Added to your balance"), "balance-change": T("Change of a payment you made"), "sale-paid": T("Paid for GNR you sold"), "deposit-returned": T("Sent back from a deposit address"), "contract-returned": T("Refunded from a swap contract"), recovered: T("Sent by Look and send back") });
const RF_CHIP = () => ({ balance: T("In your balance"), sent: T("Sent out"), address: T("At your address"), waiting: T("Waiting for its refund"), due: T("Refund due now"), mempool: T("Unconfirmed"), deposit: T("Being sent back"), open: T("Offer open"), unknown: T("Not known") });
const rfAmt = (s) => btcFmt(Number(s || 0) / 1e8) + " BTC";
function rfState(r) {
  const s = r.spent || {}, a = (x) => midAddr(x, 12, 8);
  switch (r.state) {
    case "balance": return T("In your Bitcoin balance now, at {address}.", { address: a(r.address) });
    case "sent": return s.txid ? T("Sent out: {amount} to {address} in transaction {txid}.", { amount: rfAmt(s.sats), address: a(s.to), txid: midAddr(s.txid, 10, 6) }) : T("Spent since.");
    case "address": return T("Paid to your address {address}.", { address: a(r.address) });
    case "waiting": return T("Waiting for its refund height {n}, in about {time} ({blocks} blocks). Then your wallet sends it back to your balance by itself; if it is closed then, the seller's wallet or a watching node sends the refund your wallet signed.", { n: fmtN(r.refund_after), time: dur(r.secs_left), blocks: r.blocks_left });
    case "due": return T("Its time lock is over (block {n}): your wallet sends the refund to your balance now. Keep it running.", { n: fmtN(r.refund_after) });
    case "mempool": return T("On its way: waiting for its first block.");
    case "deposit": return T("At the offer's deposit address {address}. Your wallet sends it back to your balance by itself.", { address: a(r.address) });
    default: return "";
  }
}
function rfRows() {
  const rows = (RF.d && RF.d.rows) || [];
  const pick = { all: () => true, here: (r) => r.state === "balance", wait: (r) => ["waiting", "due", "deposit", "open", "mempool"].includes(r.state), out: (r) => r.state === "sent" || r.state === "address" }[RF.f];
  const list = rows.map((r, i) => [r, i]).filter((x) => pick(x[0]));
  return list.length ? list.map(([r, i]) => `<div class="rf-row"><div class="rf-top"><b>${esc(r.kind === "contract-waiting" && r.running ? T("In the contract of a running swap") : RF_KIND()[r.kind] || r.kind)}</b><span class="pill">${esc(RF_CHIP()[r.state] || r.state)}</span></div><div class="rf-amt mono">${esc(rfAmt(r.sats))}</div><p class="muted small">${esc(rfState(r))}</p>${r.proof ? `<button class="btn" data-action="rf-proof" data-i="${i}">${icon("security")}${TE("Proof")}</button>` : ""}</div>`).join("")
    : `<p class="muted">${rows.length ? TE("Nothing here with this filter.") : TE("No bitcoin has come back to this wallet, and its Bitcoin balance is empty.")}</p>`;
}
export const refunds = {
  icon: "refund",
  title: () => T("Refunds"),
  sub: () => T("Every bitcoin that came back to you or stays in your Bitcoin balance, where it is now, and a proof anyone can check."),
  render() {
    const f = (id, l) => `<button type="button" data-action="rf-f" data-f="${id}" class="${RF.f === id ? "on" : ""}" aria-pressed="${RF.f === id}">${l}</button>`;
    return `<section class="glass card"><div class="kpis" id="rfSum"><p class="muted">${TE("Looking on the Bitcoin chain…")}</p></div>
      <div class="seg" role="group" aria-label="${TE("Filter")}">${f("all", TE("All"))}${f("here", TE("In your balance"))}${f("wait", TE("Waiting"))}${f("out", TE("Sent out"))}</div>
      <div id="rfRows" class="rf-list"></div></section>
      <section class="glass card"><h2>${icon("security")}${TE("Check a proof")}</h2>
      <p class="muted">${TE("Paste a refund proof, a Bitcoin transaction id or a Bitcoin address: the wallet checks it on the Bitcoin chain.")}</p>
      <textarea id="rfIn" class="mono" rows="3" spellcheck="false" autocomplete="off"></textarea>
      <button class="btn btn-primary" data-action="rf-check" id="rfCheckBtn">${TE("Check")}</button><div id="rfOut"></div></section>
      <section class="glass card"><h2>${icon("refund")}${TE("Look and send back")}</h2>
      <p class="muted">${TE("The wallet looks at its deposit addresses for buy offers on the Bitcoin chain and sends what it finds there to the address below. Deposits of offers that are open or in a swap now are left alone. Then it tells you where the rest of your bitcoin is.")}</p>
      <label for="rbAddr">${TE("Enter the Bitcoin address the bitcoin should go to")}</label><input id="rbAddr" class="mono" maxlength="100" spellcheck="false" autocomplete="off" placeholder="bc1q…">
      <label class="mcheck"><input type="checkbox" id="rbOther"> ${TE("Also look through the desktop wallet's deposit addresses")}</label>
      <p class="mnote">${TE("An open offer in the desktop wallet may still need bitcoin at those addresses; it can fail if this sends it away.")}</p>
      <button class="btn btn-primary" data-action="rb-go" id="rbBtn">${TE("Look and send back")}</button><div id="rbOut"></div></section>`;
  },
  async after() {
    try { RF.d = await api("/api/refunds"); } catch (e) { return put("rfRows", `<p class="mtext warn">${esc(e.message)}</p>`); }
    const d = RF.d, k = (l, v, sub) => `<div class="kpi"><span>${l}</span><b>${esc(v)}</b><em>${esc(sub || "")}</em></div>`;
    put("rfSum", k(TE("In your balance"), rfAmt(d.in_balance), d.backend ? T("via {server}", { server: maskUrl(d.backend) }) : "") + k(TE("Waiting for its refund"), rfAmt(d.waiting)) + k(TE("Being sent back"), rfAmt(d.at_deposits)));
    put("rfRows", rfRows());
  },
};
const RF_CK = () => ({ tx_found: T("The transaction {txid} is on the Bitcoin chain."), output: T("Its output {vout} pays {amount} to {address}."), from: T("It spends from {address}."), block: T("It is in block {block} ({time})."), block_now: T("It is in block {block} ({time})."), mempool: T("It waits in the mempool for its first block."), script: T("The contract script is the contract at {contract}, refundable after block {refund_after}."), refund_branch: T("It took output {output} out of the contract by its refund branch, after block {refund_after}: this output was returned."),
  refund_not_funding: T("It takes back {spent}, not the swap's own payment {funding}: this was not the refund of the swap."), contract_claimed: T("The swap's own payment was taken by the seller with the secret, in transaction {txid}: the swap happened, its bitcoin was not refunded."), funding_claimed: T("The swap's own payment was taken by the seller with the secret, in transaction {txid} (the swap happened); this was another payment into the contract."), not_swap_payment: T("Output {output} is not the swap's own payment into the contract ({funding})."), extra_is_funding: T("The output is the swap's own payment ({funding}), not another payment into the contract."),
  kind: T("What it says it was ({kind}) is what the Bitcoin chain shows."), kind_unchecked: T("What it says it was ({kind}) cannot be told from the Bitcoin chain: that is the wallet's own account."), spends_wrong: T("The transaction does not spend {spends}, the output the proof names."), from_witness: T("Its input shows {address} in its witness; the transaction that paid it could not be read to confirm it."), contract_taken: T("The seller took it from the contract with the secret in transaction {txid} (the swap happened)."),
  bad_txid: T("The proof names no valid Bitcoin transaction."), tx_missing: T("The transaction {txid} is not on the Bitcoin chain this wallet reads. (A Bitcoin Core node without -txindex finds a confirmed transaction only in the block a proof names.)"), output_missing: T("The transaction has no output {vout}."), output_address: T("Output {vout} pays {actual}, not {claimed}."), output_amount: T("Output {vout} pays {actual_amount}, not {claimed_amount}."), from_wrong: T("The transaction does not spend from {claimed} (it spends from {actual})."), block_wrong: T("It is in block {actual}, not in block {claimed}."), not_in_block: T("It is not in a block yet, but the proof names block {claimed}."), script_bad: T("The contract script is not a swap contract."), script_address: T("The contract script is not the contract this proof names (that script is the contract at {contract})."), refund_height: T("The contract refunds after block {actual}, not after block {claimed}."), claimed_not_refunded: T("The contract was taken by the seller with the secret (the swap happened); it was not refunded."), not_refund: T("The transaction does not spend the contract by its refund branch."),
  unspent: T("Not spent: the bitcoin is still at {address}."), spent: T("Spent since, in transaction {by_txid}, which pays {by_outs}."), contract_waiting: T("Still in the contract: its refund branch opens after block {refund_after} ({blocks} blocks from now)."), contract_refunded: T("It was refunded from the contract in transaction {txid}."), contract_spent: T("It has left the contract."),
  network: T("This proof is for another Bitcoin network ({proof}); this wallet reads {wallet}."), from_unknown: T("The Bitcoin server could not show whether it spends from {address}."), block_unknown: T("The Bitcoin server could not show the block of this transaction (the proof names block {claimed})."), server: T("The Bitcoin server did not answer: {error}") });
function rfReport(r) {
  if (r.kind === "proof") {
    const rep = r.report || {};
    const v = { matches: ["ok", T("This proof matches the Bitcoin chain."), T("Every fact it names was found on the Bitcoin chain as it says, what it says it was included.")], mismatch: ["bad", T("This proof does NOT match the Bitcoin chain."), T("It is forged or mistaken: see what is marked ✗.")], partial: ["", T("This proof could be checked only in part."), T("Nothing contradicts it; what is marked ? could not be checked.")], network: ["", T("This proof is for another Bitcoin network."), T("Switch the Bitcoin connection to that network to check it.")] }[rep.verdict] || ["", rep.verdict, ""];
    const line = (c) => {
      const vals = {};
      for (const [k, x] of Object.entries(c.vals || {})) vals[k] = x == null ? "-" : typeof x === "object" ? JSON.stringify(x) : String(x);
      const raw = c.vals || {};
      if (raw.sats != null) vals.amount = rfAmt(raw.sats);
      if (c.code === "output_amount") { vals.actual_amount = rfAmt(raw.actual); vals.claimed_amount = rfAmt(raw.claimed); }
      if (Array.isArray(raw.actual)) vals.actual = raw.actual.map((a) => midAddr(a, 12, 8)).join(", ");
      if (raw.by) { vals.by_txid = midAddr(raw.by.txid, 10, 6); vals.by_outs = (raw.by.outputs || []).map((o) => rfAmt(o.sats) + " → " + midAddr(o.address, 12, 8)).join(", "); }
      vals.time = raw.time ? new Date(raw.time * 1000).toLocaleString(getLang()) : "-";
      for (const key of ["address", "txid", "claimed", "contract", "spent", "funding", "output", "spends"]) if (typeof raw[key] === "string" && raw[key].length > 25) vals[key] = midAddr(raw[key], 12, 8);
      const sym = { ok: "✓", bad: "✗", info: "i", unknown: "?" }[c.level] || "·";
      return `<li class="rf-${esc(c.level)}"><i>${sym}</i><span>${esc(T(RF_CK()[c.code] || c.code, vals))}</span></li>`;
    };
    return `<div class="rf-verdict${v[0] ? " rf-" + v[0] : ""}"><span class="rf-ic" aria-hidden="true">${v[0] === "ok" ? "✓" : v[0] === "bad" ? "✗" : "?"}</span><div><b>${esc(v[1])}</b><span>${esc(v[2])}</span></div></div><ul class="rf-checks">${(rep.checks || []).map(line).join("")}</ul>`;
  }
  if (r.kind === "tx") {
    const x = r.tx;
    if (!x) return `<div class="rf-verdict rf-bad"><span class="rf-ic">✗</span><div><b>${TE("This transaction is not on the Bitcoin chain this wallet reads.")}</b><span class="mono">${esc(r.txid)}</span></div></div>`;
    return `<div class="rf-verdict rf-ok"><span class="rf-ic">✓</span><div><b>${TE("This transaction is on the Bitcoin chain.")}</b><span>${x.block ? esc(T("In block {h} ({time}).", { h: x.block, time: new Date(x.time * 1000).toLocaleString(getLang()) })) : TE("It waits in the mempool for its first block.")}</span></div></div>`;
  }
  return `<pre class="rf-proof">${esc(JSON.stringify(r, null, 1))}</pre>`;
}

/* ---- Bitcoin balance ---- */
export const bitcoin = {
  icon: "btc",
  title: () => T("Bitcoin balance"),
  sub: () => PAYMENTS_ONLY ? T("Send out") : T("For Swap and Exchange: buy GNR in one click, and receive the bitcoin of what you sell. An address of this wallet's own, from your 24 words."),
  render() { return `<div id="btcBox"><p class="muted">${TE("Loading this wallet's Bitcoin balance…")}</p></div>`; },
  async after() {
    const b = await loadBtc();
    if (!b) return put("btcBox", `<section class="glass card"><p class="muted">${TE("The Bitcoin server did not answer; trying again.")}</p></section>`);
    const u = btcUsd(), row = (l, s, c) => `<div class="row${c ? " " + c : ""}">${l}<b>${esc(btcFmt(s / 1e8))} BTC${u && s ? ` <span class="muted">≈ ${esc(usd((s / 1e8) * u))}</span>` : ""}</b></div>`;
    put("btcBox", `<section class="glass card btc-card">
      <div class="card-h"><h2>${coin("btc", "coin-h")}${TE("Bitcoin balance")}</h2><span class="net-chip">${esc(b.network === "main" ? "Bitcoin" : b.network)}</span></div>
      <div class="big">${esc(btcFmt(b.total / 1e8))}<small>BTC</small></div>
      <div class="val-line">${esc(u && b.total ? "≈ " + usd((b.total / 1e8) * u) : "")}</div>
      <div class="sum">${row(TE("In a block"), Number(b.confirmed) || 0)}${Number(b.pending) > 0 ? row(TE("Not in a Bitcoin block yet"), Number(b.pending)) : ""}${Number(b.committed) > 0 ? row(TE("Promised to running swaps"), Number(b.committed)) : ""}${row(TE("Total"), Number(b.total) || 0, "tot")}</div>
      ${PAYMENTS_ONLY ? "" : `<label>${TE("Your Bitcoin address")}</label><div class="hd-a"><span class="mono addr inset" translate="no">${esc(b.address || "")}</span><button type="button" class="btn" data-action="copy" data-c="${esc(b.address || "")}">${TE("Copy")}</button></div>
      <button class="btn btn-primary" data-action="btc-add">${TE("Add bitcoin")}</button>`}
      <div class="row-flex"><button class="btn" data-action="btc-send">${TE("Send out")}</button></div>
    </section>`);
  },
};

async function btcAdd() {
  const b = store.BTC || (await loadBtc());
  if (!b) return toast(T("The Bitcoin server did not answer; try again in a moment"), true);
  ask({ title: T("Add bitcoin"), icon: "download", ok: T("Done"), hideCancel: true, wide: true,
    body: `<div class="qr-big" id="btcQr"></div><label>${TE("Your Bitcoin address")}</label><div class="hd-a"><span class="mono addr inset">${esc(b.address)}</span><button type="button" class="btn" data-action="copy" data-c="${esc(b.address)}">${TE("Copy")}</button></div>
    <p class="mtext">${TE("Send bitcoin to this address from any Bitcoin wallet. It counts for buying once it is in a Bitcoin block, usually within about ten minutes.")}</p>` });
  $("btcQr").replaceChildren(qrImg("bitcoin:" + b.address, T("Your Bitcoin address")));
}

let BTC_SENDING = false;
async function btcSend() {
  const b = store.BTC || (await loadBtc());
  if (!b || !b.total) return toast(T("There is no bitcoin in the balance"), true);
  if (BTC_SENDING) return;
  const okS = await ask({ title: T("Send bitcoin out of the balance"), icon: "swap", ok: T("Continue"),
    body: `<p class="mtext">${b.committed ? TE("{amount} BTC can be sent ({held} BTC stays for running swaps). The network fee comes out of it.", { amount: btcFmt(b.free / 1e8), held: btcFmt(b.committed / 1e8) }) : TE("{amount} BTC can be sent. The network fee comes out of it.", { amount: btcFmt(b.free / 1e8) })}</p><label for="btcTo">${TE("To this Bitcoin address")}</label><input id="btcTo" class="mono" placeholder="bc1q…" spellcheck="false" autocomplete="off"><label for="btcAmt">${TE("Amount (BTC), or max")}</label><input id="btcAmt" class="mono" value="max" autocomplete="off">` });
  const addr = (($("btcTo") || {}).value || "").trim(), amt = (($("btcAmt") || {}).value || "max").trim();
  if (!okS) return;
  if (!addr) return toast(T("Enter the Bitcoin address"), true);
  const preview = () => api("/api/btc/send", { address: addr, amount: amt, preview: true });
  let pv;
  try { pv = await preview(); } catch (e) { return toast(e.message, true); }
  // The engine pays only the amount confirmed (`sats`): if the balance or the fee moved
  // meanwhile it refuses, and the new figures are shown to confirm again.
  for (let round = 0; round < 3; round++) {
    const u = btcUsd(), net = pv.network === "main" ? "Bitcoin" : "Bitcoin " + pv.network;
    const okC = await ask({ pass: true, title: T("Confirm the bitcoin payment"), icon: "swap", ok: T("Send now"), danger: true,
      body: `${round ? `<p class="mtext warn">${TE("The amount or the fee changed since you looked. Check it again.")}</p>` : ""}<div class="sum"><div class="sum-amt"><b>${esc(btcFmt(pv.amount / 1e8))} BTC</b>${u ? `<span>≈ ${esc(usd((pv.amount / 1e8) * u))}</span>` : ""}<span>${TE("to")} <span class="mono sum-addr">${esc(pv.address)}</span></span></div>
        <div class="row">${TE("Network")}<b>${esc(net)}</b></div><div class="row">${TE("Network fee, about")}<b>${esc(btcFmt(pv.fee / 1e8))} BTC</b></div>
        <div class="row tot">${TE("Total")}<b>${esc(btcFmt(pv.total / 1e8))} BTC</b></div><div class="row">${TE("Left in the balance")}<b>${esc(btcFmt(pv.left / 1e8))} BTC</b></div></div>
        <p class="mtext">${TE("Bitcoin payments are final: check the address. The exact fee depends on the coins the payment spends; the wallet never pays more than a tenth of the payment in fees. It confirms in about ten minutes.")}</p>` });
    const pw = takePass();
    if (!okC) return;
    BTC_SENDING = true;
    let moved = false;
    try { await api("/api/btc/send", { address: addr, amount: amt, password: pw, sats: String(pv.amount) }); toast(T("Bitcoin sent. It confirms in about ten minutes.")); sound("sent"); return; }
    catch (e) { moved = /amount or the fee changed/i.test(e.raw || e.message); if (!moved) toast(e.message, true); }
    finally { BTC_SENDING = false; store.BTC = null; if (current() === "bitcoin") bitcoin.after(); }
    if (!moved) return;
    try { pv = await preview(); } catch (e) { return toast(e.message, true); }
  }
  toast(T("The amount or the fee keeps changing. Try again in a moment."), true);
}

actions({
  "bd-tab"(el) { BDV.tab = el.dataset.t; BDV.page = 0; put("mkBook", bookCard()); },
  "bd-page"(el) { BDV.page = Math.max(0, Number(el.dataset.p)); put("ofList", offerRows()); },
  "offer-take"(el) { takeOffer(el.dataset.id); },
  async "offer-cancel"(el) {
    const o = ((store.BD && store.BD.my_offers) || []).find((x) => x.id === el.dataset.id) || {}, h = Math.round(((store.BD && store.BD.hold_secs) || 604800) / 86400);
    if (!(await ask({ title: T("Cancel this offer?"), icon: "swap", ok: T("Cancel the offer"), cancel: T("Keep it"),
      body: `<p class="mtext">${o.side === "sell_gnr" ? TH("The offer is taken off the board. Its **{amount} GNR stays committed until {days} days after you published the offer**: until then it cannot be sent, even when the offer is no longer visible.", { amount: o.gnr_text || "", days: h }) : TE("The offer is taken off the board.")}</p>` }))) return;
    try { await api("/api/board/cancel", { id: el.dataset.id }); toast(T("Offer cancelled")); await loadBoard(); go(current(), true); } catch (e) { toast(e.message, true); }
  },
  "qs-side"(el) { QS.side = el.dataset.v; if (QS.side === "sell" && QS.unit === "btc") QS.unit = "gnr"; QS.q = null; go("quick", true); },
  "qs-unit"(el) { QS.unit = el.dataset.v; const amt = $("qsAmt").value; go("quick", true); $("qsAmt").value = amt; qsAsk(); },
  "qs-amount"() { qsAsk(); },
  async "qs-max"() {
    const set = (v) => { $("qsAmt").value = v > 0 ? btcIn(v) : ""; qsAsk(); };
    if (QS.side === "buy") {
      const b = store.BTC || (await loadBtc()), free = btcFree(b) - 3 * ((b && b.pay_fee) || 1000) - 200;
      if (!(free > 0)) return toast(T("There is no free bitcoin in your balance: add bitcoin first"), true);
      if (QS.unit === "btc") return set(free / 1e8);
      const u = btcUsd();
      if (QS.unit === "usd") return u ? set(Math.floor((free / 1e8) * u * 100) / 100) : toast(T("The bitcoin price is not known yet; choose BTC"), true);
      try { const q = await api("/api/quick/quote", { side: "buy", amount: btcIn(free / 1e8), unit: "btc" }); set(Math.floor(Number(q.gnr || 0) * 0.995) / 1e8); } catch (e) { toast(e.message, true); }
      return;
    }
    let r;
    try { r = await api("/api/send-plan?max=1&fee=2560"); } catch (e) { return toast(e.message, true); }
    const g = Math.max(0, Number(r.max || 0) - 3 * 2560);
    if (!(g > 0)) return toast(T("There is no GNR to sell: what is spendable does not cover the network fees"), true);
    if (QS.unit === "gnr") return set(g / 1e8);
    try { const q = await api("/api/quick/quote", { side: "sell", amount: btcIn(g / 1e8), unit: "gnr" }); const s = Number(q.sats || 0) * 0.995, u = btcUsd(); set(QS.unit === "usd" ? Math.floor((s / 1e8) * u * 100) / 100 : Math.floor(s) / 1e8); } catch (e) { toast(e.message, true); }
  },
  "qs-pick"(el) { if (!QS.busy) { QS.pick = el.dataset.v; qsPick(); } },
  "qs-publish"() {
    const n = Number(($("qsAmt").value || "").replace(/,/g, "")), u = btcUsd(), unit = QS.unit;
    PUB.side = QS.side === "buy" ? "buy_gnr" : "sell_gnr";
    go("publish");
    const f = $(unit === "gnr" ? "pubGnr" : "pubBtc"), x = unit === "usd" ? (u ? n / u : 0) : n;
    if (f && x > 0) { f.value = btcIn(x); f.dispatchEvent(new Event("input", { bubbles: true })); f.focus(); }
  },
  async "qs-go"() {
    const q = QS.q, s = qsSel();
    if (!q || !s || !(s.id || q.can)) return;
    const u = Number(q.btc_usd) || btcUsd(), buy = q.buying;
    const okQ = await ask({ pass: true, icon: "swap", ok: buy ? T("Buy now") : T("Sell now"), title: buy ? T("Buy {gnr} GNR for {btc} BTC?", { gnr: gnrShort(s.gnr), btc: btcFmt(s.sats / 1e8) }) : T("Sell {gnr} GNR for {btc} BTC?", { gnr: gnrShort(s.gnr), btc: btcFmt(s.sats / 1e8) }),
      body: `<div class="sum"><div class="sum-amt"><b>${esc(gnrShort(s.gnr))} GNR</b><span>${TE("for {amount} BTC", { amount: btcFmt(s.sats / 1e8) })}${u ? " · " + esc(usd((s.sats / 1e8) * u)) : ""}</span></div><div class="row">${s.n > 1 ? TE("Average price per GNR") : TE("Price per GNR")}<b>${esc(fmtPx(s.price) + (s.vs != null ? " · " + qsVs(s.vs) : ""))}</b></div><div class="row">${TE("Bitcoin network fee")}<b>≈ ${esc(btcFmt(s.fee / 1e8))} BTC</b></div></div>
      <div class="rules"><b>${TE("How a Quick Swap works")}</b><ol><li>${TH("**Each part is its own atomic swap.** Both sides are paid, or both keep their coins.")} ${buy ? TE("You never pay before the GNR is locked for you.") : TE("Your GNR is locked only for a buyer whose bitcoin waits at an address of their own wallet.")}</li>
      <li>${TH("**About {n} minutes**, mostly waiting for the bitcoin confirmation. Keep the wallet running and unlocked until it is done.", { n: q.minutes || 15 })}</li></ol></div>` });
    const pw = takePass();
    if (!okQ) return;
    QS.busy = true; $("qsGo").disabled = true;
    try {
      const terms = s.id ? { offer: s.id, gnr: s.gnr, sats: s.sats } : { limit: s.limit };
      const r = await api("/api/quick/start", { side: QS.side, amount: $("qsAmt").value.trim(), unit: QS.unit, ...terms, password: pw });
      toast(Tn(r.parts, "Quick Swap started: {n} part. Follow it below.", "Quick Swap started: {n} parts. Follow it below.", { n: r.parts }));
      $("qsAmt").value = ""; await loadBoard(); put("qsOrders", qsOrders()); qsAsk();
    } catch (e) { needBtc(e); if (/prices moved|no longer on the board/.test(e.message)) qsAsk(); } finally { QS.busy = false; if (QS.q && $("qsSel")) qsPick(); }
  },
  "pub-side"(el) { PUB.side = el.dataset.v; go("publish", true); },
  "pub-bal"(el) { show("pubAddrBox", !el.checked); },
  "pub-auto"(el) { show("pubAutoBox", el.checked); },
  "pub-calc"() {
    const g = Number($("pubGnr").value), b = Number($("pubBtc").value), mp = mkt().price, out = $("pubPer");
    if (!(g > 0 && b > 0)) { out.textContent = mp ? T("Market price now: {price}. Set any price you like.", { price: fmtPx(mp) }) : T("Set any price you like: your offer can set the first market price."); return; }
    const p = (b * 1e8) / g, d = mp ? (p / mp - 1) * 100 : null, u = btcUsd();
    out.textContent = T("{price} per GNR", { price: fmtPx(p) }) + (u ? " (" + usd((p * u) / 1e8) + ")" : "") + (d != null ? " · " + T("{pct}% vs market", { pct: (d >= 0 ? "+" : "") + d.toFixed(1) }) : "");
  },
  async "pub-go"() {
    const sell = PUB.side === "sell_gnr", bal = !sell || $("pubBal").checked, g = $("pubGnr").value.trim(), b = $("pubBtc").value.trim(), a = bal ? "" : $("pubAddr").value.trim(), hours = Number($("pubDur").value) || 168;
    const auto = $("pubAuto").checked, min = ($("pubMin").value || "").trim();
    if (!g || !b || (!bal && !a)) return toast(T("Enter both amounts and your Bitcoin address"), true);
    const per = (Number(b) * 1e8) / Number(g), u = btcUsd();
    const okP = await ask({ pass: true, title: sell ? T("Sell {gnr} GNR for {btc} BTC?", { gnr: g, btc: b }) : T("Buy {gnr} GNR for {btc} BTC?", { gnr: g, btc: b }), icon: "globe", ok: T("Publish"),
      body: `<div class="sum"><div class="sum-amt"><b>${esc(g)} GNR</b><span>${TE("for {amount} BTC", { amount: b })}${u ? " · " + esc(usd(Number(b) * u)) : ""}</span></div><div class="row">${TE("Price per GNR")}<b>${esc(fmtPx(per))}</b></div><div class="row">${TE("On the board for")}<b>${esc(hours >= 720 ? T("1 month") : hours >= 168 ? T("1 week") : hours >= 48 ? Tn(hours / 24, "{n} days", "{n} days") : hours >= 24 ? T("24 hours") : T("1 hour"))}</b></div></div>
      <p class="mtext">${sell ? TE("Your GNR is set aside for this offer and proven to the board, so a buyer can take it at once. It cannot be sent while the offer is open.") : TE("The bitcoin of this offer is paid from your Bitcoin balance to an address of the offer's own; bitcoin that is not spent comes back to the balance.")}</p>
      ${auto ? `<p class="mtext">${TE("A Quick Swap offer: anyone can swap any part of it, in one click. Keep the wallet running: parts are swapped only while it is online.")}</p>` : ""}` });
    const pw = takePass();
    if (!okP) return;
    try {
      const r = await api("/api/board/publish", Object.assign({ side: PUB.side, gnr: g, btc: b, address: a, hours, password: pw, balance: bal }, auto ? { auto: true, min } : {}));
      toast(r.auto ? Tn(r.lots, "Quick Swap offer saved as {n} lot.", "Quick Swap offer saved as {n} lots.", { n: r.lots }) + " " + (sell ? T("They appear on the board by themselves, one after another, usually within a few minutes.") : T("They appear on the board once the payment from your balance has one confirmation.")) : r.from_balance ? T("Paid from your Bitcoin balance. The offer is published by itself once that payment has one confirmation; see it under Your offers.") : r.listed === false ? T("Your GNR is being set aside. The offer appears on the board by itself, usually after the next block; see it under Mine.") : T("Offer published"));
      await loadBoard(); refresh(); go("publish", true);
    } catch (e) { needBtc(e); }
  },
  async "swap-cancel"(el) {
    if (!(await ask({ title: T("Cancel this swap?"), icon: "swap", ok: T("Cancel swap"), cancel: T("Keep it"), danger: true, body: '<p class="mtext">' + TH("Nothing is locked yet, so nobody loses anything. If you are the buyer, **do not pay the bitcoin** after cancelling (if you do anyway, your wallet refunds it at the timelock). The other side is told through the board.") + "</p>" }))) return;
    try { await api("/api/swap/cancel", { id: el.dataset.id }); toast(T("Swap cancelled")); swaps.after(); } catch (e) { toast(e.message, true); }
  },
  "th-page"(el) { TRD.page = Math.max(0, Number(el.dataset.p)); trades.page(); },
  async "th-csv"() {
    const ok = await ask({ pass: true, title: T("Export your trades?"), icon: "download", ok: T("Export CSV"), body: `<p class="mtext warn">${TE("The file is not encrypted. Anyone who reads it sees every swap of this wallet, with its amounts and prices.")}</p>` });
    const password = takePass();
    if (!ok) return;
    try { const r = await api("/api/trades/export", { password }); download(r.name, r.csv, "text/csv"); toast(T("Saved {name}", { name: r.name })); } catch (e) { toast(e.message, true); }
  },
  "rf-f"(el) { RF.f = el.dataset.f; document.querySelectorAll('[data-action="rf-f"]').forEach((x) => { x.classList.toggle("on", x === el); x.setAttribute("aria-pressed", String(x === el)); }); put("rfRows", rfRows()); },
  async "rf-proof"(el) {
    const r = ((RF.d && RF.d.rows) || [])[Number(el.dataset.i)];
    if (!r || !r.proof) return;
    const ok = await ask({ title: T("Proof of where this bitcoin is"), icon: "refund", ok: T("Copy proof"), cancel: T("Close"), wide: true,
      body: `<p class="mtext">${TE("This is the whole proof, exactly as it is copied. Anyone can check it on mempool.space, or in this wallet under Check a proof.")}</p><pre class="rf-proof">${esc(r.proof)}</pre>
      <ul class="rf-incl"><li>${TH("**Not included:** no private key, no recovery words, no password, nothing that can move any coin. Your GNR address and balance are not in it either.")}</li></ul>` });
    if (ok) copyText(r.proof, T("Copied"));
  },
  async "rf-check"() {
    const t = $("rfIn").value.trim(), b = $("rfCheckBtn");
    if (!t) return toast(T("Paste a proof, a Bitcoin transaction id or a Bitcoin address"), true);
    b.disabled = true;
    $("rfOut").innerHTML = `<p class="muted">${TE("Looking on the Bitcoin chain…")}</p>`;
    try { $("rfOut").innerHTML = rfReport(await api("/api/refunds/check", { text: t })); } catch (e) { $("rfOut").innerHTML = `<p class="mtext warn">${esc(e.message)}</p>`; }
    b.disabled = false;
  },
  async "rb-go"() {
    const a = $("rbAddr").value.trim(), other = $("rbOther").checked, b = $("rbBtn");
    if (!a) return toast(T("Enter the Bitcoin address the bitcoin should go to"), true);
    const ok = await ask({ pass: true, title: T("Look for bitcoin left from buy offers?"), icon: "swap", ok: T("Look and send back"),
      body: `<p class="mtext">${TE("The wallet sends what it finds to {address}. This takes up to a minute.", { address: midAddr(a, 14, 8) })}</p>${other ? `<p class="mtext warn">${TE("An open offer in the desktop wallet may still need bitcoin at those addresses; it can fail if this sends it away.")}</p>` : ""}` });
    const pw = takePass();
    if (!ok) return;
    b.disabled = true;
    $("rbOut").innerHTML = `<p class="muted">${TE("Looking at the deposit addresses…")}</p>`;
    try {
      const r = await api("/api/board/recover-btc", { address: a, password: pw, other_program: other });
      const w = r.where || {}, rows = w.rows || [], tx = (t) => `<div class="mono addr inset">${esc(t)}</div>`;
      const sent = (r.sent || []).length ? `<p class="mtext">${esc(Tn(r.sent.length, "Sent to {address} in {n} transaction:", "Sent to {address} in {n} transactions:", { address: a, n: r.sent.length }))}</p>${r.sent.map(tx).join("")}`
        : `<p class="mtext">${TE("No bitcoin is at the {n} deposit addresses looked at.", { n: r.checked || 0 })}</p>`;
      const back = (r.contracts || []).length ? `<p class="mtext">${esc(Tn(r.contracts.length, "{n} payment left in a swap contract after its time lock was sent back to your Bitcoin balance:", "{n} payments left in swap contracts after their time lock were sent back to your Bitcoin balance:"))}</p>${r.contracts.map(tx).join("")}` : "";
      const where = rows.length ? `<p class="mtext"><b>${TE("Where the rest of your bitcoin is")}</b></p><ul class="rf-incl">${rows.map((x) => `<li><b>${esc(RF_KIND()[x.kind] || x.kind)}</b>: ${esc(rfAmt(x.sats))}. ${esc(rfState(x))}</li>`).join("")}</ul>`
        : `<p class="mtext">${TE("None of your bitcoin is in your Bitcoin balance, in a swap contract or at an offer's deposit. Every refund this wallet knows of is listed under Refunds, each with a proof.")}</p>`;
      const err = (r.errors || []).length ? `<p class="mtext warn">${esc(r.errors.slice(0, 3).map(TR).join("; "))}</p>` : "";
      $("rbOut").innerHTML = sent + back + where + err;
      RF.d = null; refunds.after();
    } catch (e) { $("rbOut").innerHTML = `<p class="mtext warn">${esc(e.message)}</p>`; }
    b.disabled = false;
  },
  "btc-add"() { btcAdd(); },
  "btc-send"() { btcSend(); },
});
