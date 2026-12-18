/* Home, Send, Receive, History and Contacts. */
import { getLang, T, TE, TH, Tn, TR } from "../i18n.js";
import { esc, gnr, gnrShort, gnrText, fmtN, fmtTime, midAddr, btcFmt, parseGnr, addrLike, shortReason } from "../format.js";
import { $, actions, ask, takePass, toast, icon, coin, put, copyText, clipHolds, download, show, modalOpen } from "../dom.js";
import { api } from "../api.js";
import { store, refresh, valueOf, walletContext, sameWallet } from "../state.js";
import { go, current, desktopNote, link, surface, openInTab } from "../shell.js";
import { qrImg } from "../qr.js";
import { sound } from "../sounds.js";

const KIND = () => ({ in: T("Received"), out: T("Sent"), mining: T("Mining reward"), merge: T("Notes merged"), returned: T("Not sent · came back") });

/* ---- Home ---- */
import { PAYMENTS_ONLY } from "../../distribution.js";
import { mayReadReference, readReference, priceAmounts } from "../reference.js";

import { offerId, readOffer, offerAmounts } from "../offer-review.js";
import { shareBalance } from "../balance-share.js";

function canShareBalance() {
  return !store.mock && store.S?.network === "mainnet" && store.S.unlocked === true &&
    !!store.S.active?.id;
}

async function confirmBalance({ host, code, expires }, atoms) {
  const end = new Date(expires * 1000).toISOString().slice(11, 19) + " UTC";
  const answer = ask({ title:T("Share balance"), icon:"security", ok:T("Copy reply"),
    body: `<div class="sum offer-sum view-confirm">
      <div class="sum-amt"><span>${esc(store.S.active.name)} · ${TE("Spendable")}</span>
        <b class="offer-long">${esc(gnr(atoms))} GNR</b></div>
      <div class="row" translate="no"><b>https://${esc(host)}</b></div>
      <div class="row" translate="no"><b class="mono view-code">${esc(code)}</b></div>
      <div class="row">${TE("Expires")}<b>${end}</b></div></div>
      <p class="mtext">${TE("Read only. Pasting the reply reveals this amount to the requester. No address, keys or trading access.")}</p>
      <label class="mcheck"><input id="viewConsent" type="checkbox" autocomplete="off"><span>${TE("I created this request in my own browser and verified the site and code there.")}</span></label>`
  });
  const check = $("viewConsent"), ok = $("mOk");
  ok.disabled = true;
  check.addEventListener("change", () => { ok.disabled = !check.checked; });
  check.focus();
  try {
    return await answer === true && check.isConnected && check.checked;
  } finally {
    ok.disabled = false;
    if (!modalOpen() && check.isConnected) $("mBody").replaceChildren();
  }
}

actions({
  async "share-balance"(button) {
    if (!canShareBalance() || modalOpen()) return;
    const owner = walletContext(), epoch = store.S.walletEpoch;
    const current = () => button.isConnected && !document.hidden && document.hasFocus() &&
      !modalOpen() && sameWallet(owner) && epoch === store.S.walletEpoch && canShareBalance();
    button.disabled = true;
    try {
      const pending = ask({ title:T("Share balance"), icon:"security", ok:T("Review"),
        input:{ max:800, placeholder:"GNRV1:…" },
        body:'<p class="mtext">'+TE("Paste your request from genoryn.trade or genoryn.exchange. Never use a request sent by someone else.")+'</p>'
      });
      const field = $("mInput");
      const text = await pending;
      field.value = "";
      if (text == null || !current()) return;
      const copied = await shareBalance(text.trim(), {
        state: () => store.S, current, approve:confirmBalance,
        // The registry read is strictly local and does not reset auto-lock.
        registry: () => api("/api/wallets", null, { poll:true }),
        copy: answer => navigator.clipboard.writeText(answer)
      });
      if (copied) toast(T("Encrypted reply copied. Paste it on the site you verified."));
    } catch (error) {
      if (current()) toast(error?.message === "stale"
        ? T("The wallet changed or is out of sync. Check the balance and start again.")
        : T("Could not copy a reply. Check the request and try again."), true);
    } finally {
      button.disabled = false;
    }
  }
});

function canReview() {
  return !store.mock && mayReadReference(store.S, store.prefs);
}

// Chrome exposes the active URL only on sites the extension can already read.
// Never request tabs, activeTab, site scripts, or external messaging access.
actions({
  async "review-offer"(button) {
    if (!canReview() || modalOpen()) return;
    const owner = walletContext();
    const valid = () => button.isConnected && !document.hidden && !modalOpen() &&
      sameWallet(owner) && canReview();
    button.disabled = true;
    try {
      let value = "";
      try {
        const [tab] = await chrome.tabs.query({active:true, currentWindow:true});
        if (offerId(tab?.url)) value = tab.url;
      } catch { /* Paste works without access to any tab. */ }
      if (!valid()) return;
      const text = await ask({ title:T("Review offer"), icon:"swap", ok:T("Check offer"),
        input:{ value, max:96, placeholder:T("Offer link") },
        body:'<p class="mtext">'+TE("Read only. Check the public order book on genoryn.io. No balance or keys are shared.")+'</p>'
      });
      if (!valid()) return;
      const field = $("mInput");
      if (field) field.value = "";
      if (text == null) return;
      const id = offerId(text);
      if (!id) return toast(T("Invalid offer link"), true);
      const label = button.querySelector("b");
      label.textContent = T("Checking…");
      const row = await readOffer(id);
      if (!valid()) return;
      if (!row) return toast(T("Cannot confirm a live, funded offer with at least 15 minutes left."), true);
      const amounts = offerAmounts(row);
      const end = new Date(row.expires * 1000).toISOString().slice(0,16).replace("T", " ") + " UTC";
      const request = await ask({ title: T("Review offer"), icon:"swap", ok:T("Copy offer ID"), cancel:T("Close"),
        body: `<div class="sum offer-sum"><div class="sum-amt"><span>${row.buy ? TE("Buy GNR") : TE("Sell GNR")}</span><b class="${amounts.gnr.length > 12 ? "offer-long" : ""}">${amounts.gnr} GNR</b><span>↔ ${amounts.btc} BTC</span></div>
          <div class="row">${TE("Price per GNR")}<b>≈ ${amounts.price} sat</b></div>
          <div class="row">${TE("Expires")}<b>${end}</b></div></div>
          <p class="mtext mono offer-id" translate="no">${id}</p>
          <p class="mtext">${TE("Paste the ID in the desktop Exchange. Check the amounts and fees there before confirming.")}</p>`
      });
      if (!request || !valid()) return;
      const now = Math.floor(Date.now() / 1000);
      if (row.at < now - 90 || row.at > now + 30 || row.expires <= now + 900)
        return toast(T("Cannot confirm a live, funded offer with at least 15 minutes left."), true);
      await copyText(id);
    } finally {
      button.disabled = false;
      button.querySelector("b").textContent = T("Review offer");
    }
  },
});

async function refreshReference() {
  const el = $("referencePrice");
  if (!el) return;
  if (store.mock || !mayReadReference(store.S, store.prefs)) { el.textContent = ""; return; }
  if (document.hidden) return;
  const context = walletContext();
  const quote = await readReference(store.S, store.prefs);
  if (!el.isConnected || !sameWallet(context) || !mayReadReference(store.S, store.prefs)) return;
  const [primary, secondary] = priceAmounts(quote, getLang(), store.prefs.currency);
  const html = `<span>${TE("Reference price")}${quote?.low ? " · " + TE("low confidence") : ""}</span>
    <b>1 GNR ≈ ${esc(primary)}</b>${secondary ? `<small>${esc(secondary)}</small>` : ""}`;
  if (el.innerHTML !== html) el.innerHTML = html;
}


function balanceRows(b, S) {
  const row = (label, v, hint) => (v ? `<div class="row"${hint ? ` title="${esc(hint)}"` : ""}>${label}<b>${gnr(v)}</b></div>` : "");
  return `<div class="row">${TE("Spendable")}<b>${gnr(b.spendable)}</b></div>`
    + row(TE("On its way out, not in a block yet"), b.pending, T("Payments you sent that are not in a block yet, with their fees. They have left your balance already. If one never gets into a block, its amount comes back."))
    + row(TE("Maturing mining rewards"), b.immature)
    + row(TE("Locked in swaps"), S.swap_locked)
    + row(TE("Set aside for your sell offers"), S.reserved)
    + row(TE("Incoming, not confirmed yet"), incomingSum(S.incoming));
}
/* Payments to this wallet still in the mempool (the engine lists them; an older answer
   gave their sum). */
function incomingSum(v) {
  return Array.isArray(v) ? v.filter((i) => !i.coin).reduce((a, i) => a + Number(i.value || 0), 0) : Number(v) || 0;
}

// Only a retained disclosure for an outgoing payment can be exported.
const canProve = (h) => h.kind === "out" && h.provable === true && /^[0-9a-f]{64}$/i.test(h.txid || "");
function rcRow(h, i) {
  const back = h.kind === "returned", way = h.height == null && !back;
  const name = back ? T("Not sent") : h.incoming ? T("Receiving") : way && h.kind === "out" ? T("Sending") : KIND()[h.kind] || "";
  const when = back ? T("it did not get into a block in time: the amount is back in your balance")
    : h.incoming ? T("on its way to you · counts once it is in a block")
    : way ? T("on its way · in a block within about a minute")
    : fmtTime(h.time) + " · " + T("block {height}", { height: fmtN(h.height) });
  const amt = back ? gnr(Math.abs(h.amount)) : (h.amount < 0 ? "−" : "+") + gnr(Math.abs(h.amount));
  const ic = { out: "send", in: "download", mining: "mining", merge: "history", returned: "history" }[h.kind] || "history";
  return `<button type="button" class="rc ${esc(h.kind)}${way ? " way" : ""}" data-action="tx-detail" data-src="${i.src}" data-i="${i.i}">
    <span class="rc-ic" aria-hidden="true">${icon(ic)}</span>
    <span class="rc-m"><b>${esc(name)}</b>${canProve(h) ? `<span class="rc-proof">${icon("security")}${TE("Payment proof")}</span>` : ""}<span class="rc-w">${way ? '<i class="way-dot" aria-hidden="true"></i>' : ""}${esc(when)}</span>${h.memo && h.kind !== "mining" ? `<em>${esc(h.memo)}</em>` : ""}</span>
    <span class="rc-a ${back ? "back" : h.amount < 0 ? "out" : "in"}">${coin("gnr", "coin-sm")}<b>${amt}</b></span></button>`;
}

export const home = {
  walletChanged() {
    H.seq++; H.items = []; H.page = 0; H.q = ""; H.kind = "all"; clearTimeout(H.t); HIST = [];
    CT.list = []; CT.loaded = false; CT.wid = null; CT.q = "";
    TO_SEQ++; clearTimeout(TO_T); SEND_MAX = false; SP.on = false;
  },
  icon: "wallet",
  title: () => T("Wallet"),
  sub: () => T("Your balance, sending and receiving, and the network at a glance."),
  render() {
    const S = store.S, b = S.balance || {}, v = valueOf({ krypton: b.total });
    const recent = S.recent || [];
    return `<section class="glass card bal">
      <div class="bal-h"><h2>${icon("wallet")}${TE("Balance")}</h2><span class="net-chip">${esc(S.network || "")}</span></div>
      <div class="big"><span class="coin-big">${coin("gnr")}</span><span id="bal" class="num">${gnr(b.total)}</span><small>GNR</small></div>
      <div class="val-line${v ? "" : " hidden"}" id="balVal">${esc(v)}</div>
      <div class="reference-price" id="referencePrice"></div>
      ${canReview() || canShareBalance() ? `<div class="review-links">
        ${canReview() ? `<button class="btn btn-sm review-link" type="button" data-action="review-offer">${icon("swap")}<b>${TE("Review offer")}</b></button>` : ""}
        ${canShareBalance() ? `<button class="btn btn-sm review-link" type="button" data-action="share-balance">${icon("security")}<b>${TE("Share balance")}</b></button>` : ""}
      </div>` : ""}
      <div class="qa" role="group" aria-label="${TE("Quick actions")}">
        <button type="button" class="qa-b" data-action="go" data-to="send"><span class="qa-i">${icon("send")}</span><b>${TE("Send")}</b></button>
        <button type="button" class="qa-b" data-action="go" data-to="receive"><span class="qa-i">${icon("download")}</span><b>${TE("Receive")}</b></button>
        <button type="button" class="qa-b" data-action="go" data-to="${PAYMENTS_ONLY ? "history" : "quick"}"><span class="qa-i">${icon(PAYMENTS_ONLY ? "history" : "swap")}</span><b>${PAYMENTS_ONLY ? TE("History") : TE("Swap")}</b></button>
      </div>
      <div class="bal-rows" id="balRows">${balanceRows(b, S)}</div>
      <div id="busy" class="bal-busy" role="status" aria-live="polite"></div>
    </section>
    ${PAYMENTS_ONLY ? "" : `<section class="glass card btc-mini" id="btcMini">
      <div class="card-h"><h2>${coin("btc", "coin-h")}${TE("Bitcoin balance")}</h2><button type="button" class="linkbtn" data-action="go" data-to="bitcoin">${TE("Details")}</button></div>
      <b class="btc-n" id="btcMiniN">-</b><em class="muted" id="btcMiniU">&nbsp;</em>
    </section>`}
    <section class="glass card recent">
      <div class="card-h"><h2>${icon("history")}${TE("Latest transactions")}</h2><button type="button" class="linkbtn" data-action="go" data-to="history">${TE("All history")}</button></div>
      <div class="rc-list" id="recent">${recent.length ? recent.map((h, i) => rcRow(h, { src: "recent", i })).join("") : `<p class="muted rc-none empty">${icon("history")}${TE("Nothing yet. What you receive, mine or send shows here, the latest five.")}</p>`}</div>
    </section>
    ${store.prefs.noteHidden ? "" : desktopNote(false, true)}`;
  },
  after() { this.poll(); if (!PAYMENTS_ONLY) btcMini(); },
  poll() {
    const S = store.S, b = S.balance || {};
    void refreshReference();
    const el = $("bal");
    if (el) el.textContent = gnr(b.total);
    const v = valueOf({ krypton: b.total });
    const bv = $("balVal");
    if (bv) { bv.textContent = v; show(bv, !!v); }
    put("balRows", balanceRows(b, S));
    const err = S.error ? engineLine(S.error) : null;
    put("busy", S.busy ? `<span class="bb-line"><i class="mk-dot" aria-hidden="true"></i><span>${esc(TR(S.busy))}</span></span>`
      : err ? `<button type="button" class="bb-err" data-action="err-detail" title="${esc(err.full)}">${icon("about")}<span>${esc(err.line)}</span></button>` : "");
    const recent = S.recent || [];
    put("recent", recent.length ? recent.map((h, i) => rcRow(h, { src: "recent", i })).join("") : `<p class="muted rc-none empty">${icon("history")}${TE("Nothing yet. What you receive, mine or send shows here, the latest five.")}</p>`);
  },
};

/* The engine's last background error as one short line, and in full for the details. */
function engineLine(e) {
  const m = /^(sync|swaps):\s*/.exec(e), rest = m ? e.slice(m[0].length) : e, full = TR(rest);
  const reason = shortReason(full);
  const line = !m ? reason : m[1] === "sync" ? T("Can't sync right now: {reason}", { reason }) : T("Swaps are paused right now: {reason}", { reason });
  return { line, full: (m ? (m[1] === "sync" ? T("Sync") : T("Swaps")) + ": " : "") + full };
}

async function btcMini() {
  const context = walletContext();
  try { const btc = await api("/api/btc"); if (!sameWallet(context)) return; store.BTC = btc; } catch (e) { return; }
  const b = store.BTC, n = $("btcMiniN"), u = $("btcMiniU");
  if (!n) return;
  n.textContent = btcFmt(b.total / 1e8) + " BTC";
  u.textContent = [valueOf({ sats: b.total }), b.total ? (b.confirmed - (b.committed || 0) > 0 ? T("ready to buy") : "") : T("add bitcoin to buy in one click")].filter(Boolean).join(" · ") || " ";
}

/* ---- One transaction, whole ---- */
let HIST = [];
function txDetail(h) {
  const out = h.kind === "out" || h.kind === "returned";
  const row = (k, v) => `<div class="row">${k}<b>${v}</b></div>`;
  const box = (label, v, note) => `<label class="hd-l">${label}</label><div class="hd-a"><span class="mono addr inset hd-v" tabindex="0">${esc(v)}</span><button type="button" class="btn" data-action="copy" data-c="${esc(v)}">${TE("Copy")}</button></div>${note ? `<p class="hd-n">${note}</p>` : ""}`;
  const tx = /^[0-9a-f]{64}$/i.test(h.txid || "") && h.kind !== "merge";
  const type = h.incoming ? TE("Receiving · on its way") : h.height == null && h.kind === "out" ? TE("Sending · on its way") : esc(KIND()[h.kind] || "");
  const who = !out ? (h.kind === "in" ? `<p class="hd-n">${TE("Payments carry no sender address, so the wallet never learns who paid.")}</p>` : "")
    : (h.to ? box(TE("Recipient's short address"), h.to) : `<p class="hd-n">${TE("Recipient: not known to this wallet.")}</p>`) + (h.to_full ? box(TE("Recipient's full address"), h.to_full) : "");
  const acts = [
    tx ? `<a class="btn" href="${esc(link("tx", h.txid))}" target="_blank" rel="noopener noreferrer">${TE("View ↗")}</a>` : h.height != null ? `<a class="btn" href="${esc(link("block", h.height))}" target="_blank" rel="noopener noreferrer">${TE("Block ↗")}</a>` : "",
    out && h.to_full && h.to !== store.S.short ? `<button type="button" class="btn" data-action="ct-new" data-addr="${esc(h.to_full)}">${icon("contacts")}${TE("Save as contact")}</button>` : "",
  ].filter(Boolean).join("");
  ask({
    title: h.kind === "returned" ? T("Not sent") : out ? T("Payment sent") : h.kind === "mining" ? T("Mining reward") : h.kind === "merge" ? T("Notes merged") : T("Payment received"), icon: "history", ok: T("Done"), hideCancel: true,
    body: `<div class="sum">${row(TE("Type"), type)}${row(TE("Amount"), (h.kind === "returned" ? "" : h.amount < 0 ? "−" : "+") + esc(gnr(Math.abs(h.amount))) + " GNR")}${h.fee ? row(TE("Network fee"), esc(gnr(h.fee)) + " GNR") : ""}
      ${row(TE("Block"), h.height != null ? esc(fmtN(h.height)) : h.kind === "returned" ? TE("none: it did not get into a block in time") : TE("not in a block yet"))}${row(TE("Time"), esc(fmtTime(h.time)))}${h.memo ? row(TE("Memo"), esc(h.memo)) : ""}</div>
      ${canProve(h) ? proofActions(h.txid) : ""}
      <div class="hd">${who}${tx ? box(TE("Transaction"), h.txid) : ""}</div>${acts ? `<div class="sent-acts">${acts}</div>` : ""}`,
  });
}

function proofActions(txid) {
  return `<p class="mnote">${TE("Anyone with this proof can see the payment amount, recipient and memo. Share it only with someone you trust.")}</p>
    <div class="sent-acts">
      <button type="button" class="btn btn-primary" data-action="copy-proof" data-tx="${esc(txid)}">${TE("Copy payment proof")}</button>
      <button type="button" class="btn" data-action="save-proof" data-tx="${esc(txid)}">${icon("download")}${TE("Save proof")}</button>
    </div>`;
}

async function exportProof(el, save) {
  const owner = walletContext(), txid = el.dataset.tx;
  if (el.disabled || !owner.unlocked || !owner.id || !/^[0-9a-f]{64}$/i.test(txid || "")) return;
  const active = () => sameWallet(owner) && modalOpen() && el.isConnected && !document.hidden;
  el.disabled = true;
  try {
    const { proof } = await api("/api/proof", { txid }, { walletId: owner.id });
    if (!active()) return;
    if (typeof proof !== "string" || !proof.trim() || proof.length > 4000) throw new Error(T("This proof cannot be shared from this wallet."));
    if (save) return download("genoryn-payment-proof.txt", proof, "text/plain");
    const held = await clipHolds(proof);
    if (active()) toast(held === false ? T("The clipboard holds something else than the proof. Copy it again.") : held === undefined ? T("Could not copy the proof") : T("Payment proof copied"), held === false || held === undefined);
  } catch (e) { if (active()) toast(e.message, true); }
  finally { el.disabled = false; }
}

/* ---- Send ---- */
const FEE = { speed: "normal", opts: null, t: 0 };
const SP = { on: false, t: null };
let SENDING = false, SEND_MAX = false, TO_T = null, TO_SEQ = 0;
let DRAFT_REV = 0, MAX_SEQ = 0;
const acLine = (k, t) => `<span class="ac ${k}"><i aria-hidden="true">${k === "ok" ? "✓" : k === "wait" ? "…" : "!"}</i><span>${esc(t)}</span></span>`;

async function loadFees() {
  FEE.t = Date.now();
  try { FEE.opts = await api("/api/fees"); } catch (e) { return; }
  feePaint();
}
function feePaint() {
  const o = FEE.opts;
  document.querySelectorAll("#feeSeg button").forEach((b) => {
    b.classList.toggle("on", b.dataset.s === FEE.speed);
    b.setAttribute("aria-pressed", String(b.dataset.s === FEE.speed));
    const em = b.querySelector("em");
    if (em && o) em.textContent = gnrShort(o[b.dataset.s]);
  });
  show("feeCustom", FEE.speed === "custom");
  const n = $("feeNote");
  if (n && o) {
    const v = FEE.speed === "custom" ? null : o[FEE.speed];
    n.textContent = (v != null ? T("Fee {amount} GNR", { amount: gnrShort(v) }) + " · " : "") + (o.live ? T("estimated from the network backlog; when blocks have room the lowest fee confirms just as fast.") + " " : "") + T("Fees go to miners. Amounts, sender and recipient are hidden on chain by a zk-STARK proof.");
  }
}
function feeNow() {
  if (FEE.speed === "custom") { const f = parseGnr($("feeCustom").value); return f > 0 ? f : null; }
  return FEE.opts && FEE.opts[FEE.speed] > 0 ? FEE.opts[FEE.speed] : null;
}

function sendProgress(p, busy) {
  const box = $("sendProg");
  if (!box) return;
  if (!p && !busy) { box.innerHTML = ""; show(box, false); return; }
  show(box, true);
  if (!p) { put(box, `<div class="send-busy"><span class="mk-dot"></span><span>${esc(TR(busy))}</span></div>`); return; }
  const total = Number(p.total) || 0, done = Number(p.done) || 0, rtx = Number(p.round_txs) || 0, sent = Number(p.round_sent) || 0, rdone = Number(p.round_done) || 0, st = p.stage;
  const before = done - (st === "waiting" ? rdone : 0), sentAll = st === "sending" ? total : before + (st === "merging" ? sent : rtx), units = 2 * total + 1;
  const pct = Math.max(2, Math.min(100, ((st === "sending" ? 2 * total + 0.5 : sentAll + done) / units) * 100));
  const left = st === "merging" ? rtx - sent : st === "waiting" ? rtx - rdone : 0;
  const title = st === "merging" ? T("Merging your coins") : st === "waiting" ? T("Waiting for the next block") : T("Sending your payment");
  const sub = st === "merging" ? Tn(left, "{n} transaction left to send", "{n} transactions left to send") : st === "waiting" ? Tn(left, "{n} transaction left to confirm", "{n} transactions left to confirm") : T("The coins are merged. Proving the payment takes a few seconds.");
  const at = st === "merging" ? 1 : st === "waiting" ? 2 : 3;
  put(box, `<div class="pp"><div class="pp-h"><b>${esc(title)}</b><span>${esc(sub)}</span></div><div class="pp-bar"><i style="width:${pct.toFixed(1)}%"></i></div>
    <ol class="pp-steps">${[T("Merge"), T("Next block"), T("Send")].map((n, i) => `<li class="${i + 1 < at ? "on" : i + 1 === at ? "now" : ""}">${esc(n)}</li>`).join("")}</ol>
    <p class="pp-note">${TE("Your coins are in many small notes, and one payment can spend two. The wallet merges them first and then sends the payment by itself. Keep the wallet open.")}</p></div>`);
}
async function spPoll() {
  clearTimeout(SP.t);
  if (!SP.on) return;
  try { const r = await api("/api/send-progress", null, { poll: true }); if (SP.on) sendProgress(r.progress, r.busy); } catch (e) {}
  if (SP.on) SP.t = setTimeout(spPoll, 700);
}

async function toCheckNow(v, my) {
  if (my !== TO_SEQ) return;
  const box = $("toCheck");
  const putc = (k, t) => { if (my === TO_SEQ && box) box.innerHTML = acLine(k, t); };
  let r;
  try { r = await api("/api/address/check", { text: v }); } catch (e) { return; }
  if (my !== TO_SEQ) return;
  if (!r.valid) return putc("bad", r.why === "network" ? T("This address is for {network}, not for {here}.", { network: r.network, here: store.S.network || "" })
    : r.kind === "short" ? T("Not a valid short address. Check that it was copied whole.")
    : T("Not a valid address. Check that it was copied whole: a full address has about 2,650 characters and ends in a checksum."));
  if (r.kind === "full") return putc("ok", r.own ? T("Valid full address: your own wallet “{name}”.", { name: r.own }) : T("Valid full address: checksum correct."));
  if (r.found === true) return putc("ok", r.own ? T("Valid short address: your own wallet “{name}”.", { name: r.own }) : T("Valid short address."));
  putc("wait", T("Valid short address. Asking the nodes for the full address behind it…"));
  try { r = await api("/api/address/check", { text: v, lookup: true }); } catch (e) { return; }
  if (my !== TO_SEQ) return;
  putc(r.found ? "ok" : "bad", r.found ? T("Valid short address: the nodes know the full address behind it.") : T("No node knows the full address behind this short address yet. Ask the recipient to publish it, or to give you the full address."));
}

export const send = {
  icon: "send",
  title: () => T("Send"),
  sub: () => T("Private payments: amounts, sender and recipient stay hidden on chain."),
  render() {
    const S = store.S, b = S.balance || {};
    return `<section class="glass card">
      <h2>${icon("send")}${TE("Send privately")}</h2>
      <div class="lbl-h"><label for="to">${TE("To (address, short address or a contact's name)")}</label><button type="button" class="linkbtn" data-action="ct-pick">${icon("contacts")}${TE("Contacts")}</button></div>
      <div class="ct-to"><textarea id="to" class="mono" spellcheck="false" autocomplete="off" data-input="to-input" rows="3"></textarea><div class="ct-sug hidden" id="toSug" role="listbox" aria-label="${TE("Contacts")}"></div></div>
      <div id="toWho" class="ct-who hidden" aria-live="polite"></div>
      <div id="toCheck" class="addr-check" aria-live="polite"></div>
      <label for="amount">${TE("Amount (GNR)")}</label><div class="amt-in"><input id="amount" placeholder="0.0" inputmode="decimal" autocomplete="off" data-input="amount-input"><button type="button" class="btn" data-action="send-max" title="${TE("Everything this wallet can send in one payment, less the network fees")}">${TE("Max")}</button></div>
      <div class="muted small">${TE("Spendable")}: <b class="mono">${gnr(b.spendable)}</b> GNR</div>
      <label for="memo">${TE("Private memo (only the recipient can read it)")}</label><input id="memo" maxlength="120" autocomplete="off" data-input="memo-input">
      <label>${TE("Network fee")}</label>
      <div class="seg fee-seg" id="feeSeg" role="group" aria-label="${TE("Network fee")}">
        <button type="button" data-action="fee" data-s="economy">${TE("Economy")} <em></em></button><button type="button" data-action="fee" data-s="normal">${TE("Normal")} <em></em></button><button type="button" data-action="fee" data-s="fast">${TE("Fast")} <em></em></button><button type="button" data-action="fee" data-s="custom">${TE("Custom")}</button>
      </div>
      <input id="feeCustom" class="hidden" placeholder="${TE("Fee in GNR, e.g. 0.00002")}" inputmode="decimal" aria-label="${TE("Custom fee in GNR")}" data-input="fee-custom">
      <button id="sendBtn" class="btn btn-primary wide" data-action="send">${icon("send")}${TE("Send")}</button>
      <div id="sendProg" class="hidden" role="status" aria-live="polite"></div>
      <p class="hero-note">${TE("The smallest unit of GNR is the krypton: 1 GNR = 100,000,000 krypton.")}</p>
      <p class="hero-note" id="feeNote">${TE("Fees follow the network: when blocks have room the lowest fee confirms just as fast. They go to miners. Amounts, sender and recipient are hidden on chain by a zk-STARK proof.")}</p>
    </section>`;
  },
  after(arg) {
    clearTimeout(TO_T); TO_SEQ++; MAX_SEQ++; SEND_MAX = false;
    feePaint();
    if (!FEE.opts || Date.now() - FEE.t > 60000) loadFees();
    if (arg) { const to = $("to"); to.value = arg; toInput(to); }
    if (SP.on) spPoll();
    ctEnsure();
  },
};

function toInput(el) {
  DRAFT_REV++;
  clearTimeout(TO_T);
  const my = ++TO_SEQ, v = el.value.trim(), box = $("toCheck");
  if (box) box.innerHTML = "";
  if (v) TO_T = setTimeout(() => toCheckNow(v, my), 350);
  ctSug(); toWho();
}

async function sendOnce() {
  const owner = walletContext(), revision = DRAFT_REV;
  const recipient = $("to"), amount = $("amount"), note = $("memo");
  if (!recipient || !amount || !note) return;
  const typed = recipient.value, rawAmount = amount.value, amountText = rawAmount.trim(), memo = note.value;
  // The wallet can finish a job after a page redraw, a wallet switch or another edit.
  const sameDraft = () => sameWallet(owner) && revision === DRAFT_REV
    && recipient === $("to") && amount === $("amount") && note === $("memo")
    && recipient.value === typed && amount.value === rawAmount && note.value === memo;
  if (!typed.trim()) return toast(T("Enter the recipient's address"), true);
  const amt = parseGnr(amountText);
  if (!(amt > 0)) return toast(T("Enter the amount to send"), true);
  let custom = null;
  if (FEE.speed === "custom") {
    const f = $("feeCustom").value.trim();
    if (!f) return toast(T("Enter the fee in GNR"), true);
    custom = parseGnr(f);
    if (!(custom > 0)) return toast(T("Enter a valid fee"), true);
  }
  if (ctStale()) await ctLoad();
  if (!sameDraft()) return;
  // A name is looked up only when the text cannot be an address: a contact named like
  // someone's address must never turn that address into another one.
  const flat = typed.replace(/\s+/g, "").toLowerCase();
  const byName = addrLike(flat) ? null : CT.list.find((x) => x.name.toLowerCase() === typed.trim().toLowerCase()) || null;
  const to = byName ? byName.address : typed.trim();
  let who;
  try { who = await api("/api/resolve?to=" + encodeURIComponent(to)); } catch (e) { if (!sameDraft()) return; return ask({ title: T("Recipient not found"), icon: "about", body: `<p class="mtext">${esc(e.message)}</p>`, ok: T("OK"), hideCancel: true }); }
  if (!sameDraft()) return;
  const shortTyped = !byName && flat.includes("s1") && flat.length < 120;
  const differs = shortTyped && String(who.short || "").toLowerCase() !== flat;
  if (differs) return ask({ title: T("Not the address you typed"), icon: "about", ok: T("OK"), hideCancel: true,
    body: `<p class="mtext warn">${TE("This is not the address you typed. Do not send: check the recipient's address again.")}</p><div class="sum"><div class="row">${TE("You typed")}<b class="mono sum-addr">${esc(flat)}</b></div><div class="row">${TE("It leads to")}<b class="mono sum-addr">${esc(who.short)}</b></div></div>` });
  const contact = byName || CT.list.find((x) => x.address === flat || x.short === flat || (who.short && x.short === who.short)) || null;
  // The fee the confirm screen shows is the fee the payment pays: read again just before.
  if (custom == null) await loadFees();
  if (!sameDraft()) return;
  const feeG = custom != null ? custom : FEE.opts ? Number(FEE.opts[FEE.speed]) : 0;
  if (!(feeG > 0)) return toast(T("The network fee is not known yet; try again in a moment"), true);
  const speed = { economy: TE("Economy"), normal: TE("Normal"), fast: TE("Fast"), custom: TE("Custom") }[FEE.speed];
  let plan = {};
  try { plan = await api("/api/send-plan?amount=" + encodeURIComponent(amountText) + "&fee=" + feeG); } catch (e) {}
  if (!sameDraft()) return;
  const merges = Math.max(0, Number(plan.merges) || 0);
  const totalFee = Number(plan.total_fee) > 0 ? Number(plan.total_fee) : feeG * (merges + 1);
  const sp = store.S.balance && store.S.balance.spendable;
  const ok = await ask({
    title: T("Confirm payment"), icon: "send", ok: T("Send now"), pass: true,
    body: `<div class="sum"><div class="sum-amt"><b>${esc(gnrShort(amt))} GNR</b><span>${who.own ? TE("to your wallet “{name}”", { name: who.own }) : TE("to {address}").replace("{address}", () => '<span class="mono">' + esc(midAddr(who.short, 16, 8)) + "</span>")}</span>${valueOf({ krypton: amt }) ? `<span>${esc(valueOf({ krypton: amt }))}</span>` : ""}</div>
      ${contact ? `<div class="row">${TE("Contact")}<b>${esc(contact.name)}</b></div>` : ""}
      <div class="row">${TE("Recipient")}<b class="mono sum-addr">${esc(who.short)}</b></div>
      <div class="row">${TE("Network fee")}<b>${esc(gnrShort(feeG))} GNR · ${speed}</b></div>
      ${merges ? `<div class="row">${TE("All network fees")}<b>${esc(gnrShort(totalFee))} GNR · ${esc(Tn(merges, "includes {n} merge step", "includes {n} merge steps", { n: merges }))}</b></div>` : ""}
      <div class="row tot">${TE("Total")}<b>${esc(gnrShort(amt + totalFee))} GNR</b></div>
      ${sp != null ? `<div class="row">${TE("Spendable after this")}<b>${esc(gnrShort(Math.max(0, Number(sp) - amt - totalFee)))} GNR</b></div>` : ""}
      ${memo ? `<div class="row">${TE("Private memo")}<b>${esc(memo)}</b></div>` : ""}</div>
      ${byName ? `<p class="mtext">${TE("You typed the contact name “{name}”: the payment goes to the address saved for it, shown above.", { name: byName.name })}</p>` : ""}
      ${plan.merge ? '<div class="sum-note"><b>' + TE("This payment takes a few minutes.") + "</b>" + TE("Your coins are in many small notes (every mining payout is its own note), and one transfer can spend two of them. The wallet first merges them, which takes a few blocks, and then sends the payment by itself. Keep the wallet open until it says “Sent”.") + "</div>" : ""}
      <p class="mtext">${TE("Transfers are final. Amount, sender and recipient stay hidden on chain; proving takes a few seconds.")}</p>`,
  });
  // The fee as the desktop writes it (GNR) and, for the engine's check, the most it may pay per transfer.
  const body = { to, amount: amountText, memo, fee: gnrText(feeG), max_fee: String(feeG), password: takePass() };
  if (!ok || !sameDraft()) return;
  const b = $("sendBtn");
  if (b) { b.disabled = true; b.classList.add("busy"); }
  SP.on = true; spPoll();
  let sent = null;
  try { sent = await api("/api/send", body, { walletId: owner.id }); } catch (e) { toast(e.message, true); if (/fee went up/i.test(e.raw || e.message)) loadFees(); }
  SP.on = false; sendProgress(null, "");
  if (b) { b.disabled = false; b.classList.remove("busy"); }
  if (!sent || !sent.txid) return;
  // An unconfirmed transaction already belongs to the engine's retry queue.
  // Clear the submitted draft only, including contact hints and pending lookups.
  if (sameDraft()) {
    MAX_SEQ++; SEND_MAX = false;
    recipient.value = amount.value = note.value = "";
    toInput(recipient);
    $("toSug").replaceChildren();
  }
  // The node did not say clearly that it took the payment: the engine keeps sending it.
  const unconfirmed = !!sent.unconfirmed;
  if (!unconfirmed) sound("sent");
  await refresh();
  if (!sameWallet(owner)) return;
  const own = who.own;
  ask({
    title: unconfirmed ? T("Payment not confirmed yet") : T("Payment sent"), icon: "send", ok: T("Done"), hideCancel: true,
    body: `<div class="sum"><div class="sum-amt"><b>${esc(gnrShort(amt))} GNR</b><span>${own ? TE("to your wallet “{name}”", { name: own }) : TE("to {address}").replace("{address}", () => '<span class="mono">' + esc(midAddr(who.short, 16, 8)) + "</span>")}</span></div>
      <div class="row">${TE("Status")}<b class="way-b"><i class="way-dot" aria-hidden="true"></i>${unconfirmed ? TE("Not confirmed by the network yet; it will be sent again") : TE("On its way: in a block within about a minute")}</b></div>
      <div class="row">${TE("Network fee")}<b>${esc(gnrShort(totalFee))} GNR</b></div>
      <div class="row">${TE("Transaction")}<b class="mono">${esc(sent.txid.slice(0, 16))}…</b></div></div>
      ${unconfirmed ? '<p class="mtext warn">' + TE("The node did not answer clearly whether it took this payment. The wallet keeps it and sends it again by itself until it is in a block, or undoes it if it can no longer get into one. Do not send it again.") + "</p>" : ""}
      ${own ? "" : proofActions(sent.txid)}
      <div class="sent-acts"><a class="btn" href="${esc(link("tx", sent.txid))}" target="_blank" rel="noopener noreferrer">${TE("View ↗")}</a></div>`,
  });
}

/* ---- Receive ---- */
const RECV = { kind: "full" };
function recvPaint() {
  const S = store.S, full = RECV.kind === "full", a = full ? S.address : S.short;
  document.querySelectorAll("#recvKind button").forEach((x) => { const on = x.dataset.k === RECV.kind; x.classList.toggle("on", on); x.setAttribute("aria-pressed", String(on)); });
  const box = $("recvQr");
  if (!box || !a) return;
  box.replaceChildren(qrImg(a, full ? T("Your full address") : T("Your short address")));
  box.classList.toggle("dense", full);
  $("recvAddr").textContent = a;
  $("recvAddr").classList.toggle("long", full);
  $("recvLead").textContent = full ? T("Your full address. It works always, straight from wallet to wallet.") : T("Your short address. Easier to pass on; the sender's wallet looks the full address up on a node.");
  show("recvRisk", !full); show("pubRow", !full);
  $("recvCheck").innerHTML = "";
  if (!full) checkPublished();
}
async function checkPublished() {
  const context = walletContext();
  try { const result = await api("/api/published"); if (sameWallet(context)) renderPub(result.nodes); } catch (e) {}
}
function renderPub(nodes) {
  const st = $("pubStatus");
  if (!st) return;
  st.innerHTML = nodes.map((n) => `<span class="pchip ${n.ok ? "ok" : n.error ? "bad" : ""}" title="${esc(n.ok ? T("Your short address resolves here") : TR(n.error) || T("Not published here yet"))}">${n.ok ? "✓" : n.error ? "!" : "○"} ${esc(n.node)}</span>`).join("");
  $("pubBtn").textContent = nodes.length && nodes.every((n) => n.ok) ? T("Published") : T("Publish short form");
}

export const receive = {
  icon: "download",
  title: () => T("Receive"),
  sub: () => T("Your address, its QR code and its short form."),
  render() {
    return `<section class="glass card recv">
      <div class="card-h"><h2>${icon("download")}${TE("Receive")}</h2><button type="button" class="info-btn" data-action="addr-info" aria-label="${TE("About full and short addresses")}" title="${TE("Full and short addresses: what they are")}">i</button></div>
      <div class="seg recv-seg" id="recvKind" role="group" aria-label="${TE("Which address")}"><button type="button" data-action="recv-kind" data-k="full">${TE("Full address")}</button><button type="button" data-action="recv-kind" data-k="short">${TE("Short address")}</button></div>
      <button type="button" class="recv-qr" id="recvQr" data-action="recv-zoom" aria-label="${TE("QR code of the address shown. Press to enlarge.")}" title="${TE("Press to enlarge")}"></button>
      <p class="muted" id="recvLead"></p>
      <div class="mono addr inset recv-addr" id="recvAddr" tabindex="0" translate="no"></div>
      <div class="row-flex"><button class="btn btn-primary" type="button" data-action="recv-copy">${TE("Copy address")}</button><span id="pubRow" class="hidden"><button class="btn" type="button" id="pubBtn" data-action="publish" title="${TE("Let genoryn.io and other nodes resolve your short address")}">${TE("Publish short form")}</button></span></div>
      <div id="recvCheck" class="addr-check" aria-live="polite"></div>
      <div id="pubStatus" class="pub-status" aria-live="polite"></div>
      <p class="recv-risk hidden" id="recvRisk">${TH("**A short address needs a node.** The sender's wallet asks a node for your full address and checks that it belongs to the short one, so nobody can put another address in its place. But if no node that knows it answers, nobody can pay to it until one does. Publish it first, and give the full address when it matters.")}</p>
    </section>`;
  },
  after() { recvPaint(); },
};

/* ---- History ---- */
const H = { kind: "all", q: "", page: 0, per: 15, seq: 0, items: [] };
async function loadHistory(poll) {
  const my = ++H.seq, context = walletContext();
  let r;
  try { r = await api(`/api/history?offset=${H.page * H.per}&limit=${H.per}&kind=${H.kind}&q=${encodeURIComponent(H.q)}`, null, { poll }); } catch (e) { if (!e.walletChanged && my === H.seq && sameWallet(context) && current() === "history") put("hist", `<p class="muted">${esc(e.message)}</p>`); return; }
  if (my !== H.seq || !sameWallet(context) || current() !== "history") return;
  H.items = r.items || [];
  HIST = H.items;
  const s = r.sums || {};
  put("hSums", `<div><em>${TE("Received")}</em><b>${gnr(s.received)}</b></div><div><em>${TE("Sent")}</em><b>${gnr(Math.abs(s.sent || 0))}</b></div><div><em>${TE("Mining")}</em><b>${gnr(s.mining)}</b></div><div><em>${TE("Fees")}</em><b>${gnr(s.fees)}</b></div>`);
  put("hist", H.items.length ? H.items.map((h, i) => rcRow(h, { src: "hist", i })).join("") : `<p class="muted rc-none empty">${icon("history")}${r.all ? TE("Nothing matches this filter.") : TE("No transactions yet")}</p>`);
  const pages = Math.max(1, Math.ceil(r.total / H.per));
  put("hPager", pages > 1 ? `<button class="btn" data-action="h-page" data-p="${H.page - 1}" ${H.page ? "" : "disabled"} aria-label="${TE("Previous page")}">‹</button><span>${TE("Page {page} of {pages}", { page: H.page + 1, pages })}</span><button class="btn" data-action="h-page" data-p="${H.page + 1}" ${H.page < pages - 1 ? "" : "disabled"} aria-label="${TE("Next page")}">›</button>` : r.total ? `<span>${esc(Tn(r.total, "{n} entry", "{n} entries"))}</span>` : "");
}

export const history = {
  icon: "history",
  title: () => T("History"),
  sub: () => T("Every payment, with proofs you can share."),
  render() {
    const k = (id, label) => `<button type="button" data-action="h-kind" data-k="${id}" class="${H.kind === id ? "on" : ""}" aria-pressed="${H.kind === id}">${label}</button>`;
    return `<section class="glass card">
      <div class="h-sums" id="hSums"></div>
      <div class="toolbar"><div class="seg" role="group" aria-label="${TE("Filter")}">${k("all", TE("All"))}${k("in", TE("Received"))}${k("out", TE("Sent"))}${k("mining", TE("Mining"))}${k("pending", TE("Pending"))}</div>
        <input id="hQ" type="search" placeholder="${TE("Search memo, transaction or block")}" aria-label="${TE("Search")}" value="${esc(H.q)}" data-input="h-search"></div>
      <div class="rc-list" id="hist"><p class="muted">${TE("Loading…")}</p></div>
      <div class="pager" id="hPager"></div>
    </section>
    <section class="glass card"><h2>${icon("security")}${TE("Check a payment proof")}</h2>
      <p class="muted">${TE("Paste a payment proof someone gave you: the wallet checks it against the chain, here and nowhere else.")}</p>
      <textarea id="proofIn" class="mono" aria-label="${TE("Paste a payment proof")}" data-input="proof-change" maxlength="4000" rows="3" spellcheck="false" autocomplete="off"></textarea>
      <button class="btn btn-primary" data-action="proof-check">${TE("Check")}</button><div id="proofRes" aria-live="polite"></div></section>`;
  },
  every: 8000,
  after() { loadHistory(); },
  leave() { H.seq++; clearTimeout(H.t); H.items = []; HIST = []; },
  poll() { if (store.S.recent && store.S.recent.some((h) => h.height == null)) loadHistory(true); },
};

/* A proof of a payment in a Krypton coin is no GNR payment, however valid it is: its amount
   is in the coin's own units (as on the desktop). */
function proofCoin(r) {
  if (!r || r.coin == null || r.coin === "") return "";
  const h = String(typeof r.coin === "object" ? JSON.stringify(r.coin) : r.coin).replace(/[^0-9a-fA-F]/g, "").toLowerCase();
  return h.length > 12 ? h.slice(0, 8) + "…" + h.slice(-4) : h || "?";
}
function proofReport(r) {
  const coinId = proofCoin(r);
  const head = coinId ? `<p class="mtext warn"><b>${TE("Not a GNR payment: this proof is for a Krypton coin {coin}", { coin: coinId })}</b></p>`
    : r.pending ? `<p class="mtext warn"><b>${TE("Payment pending")}</b> · ${TE("sent and waiting in the mempool, not in a block yet. Check again after the next block (about a minute); only then is it final.")}</p>`
    : r.recipient_confirmed || r.recipient_verified ? `<p class="mtext"><b>✓ ${TE("Valid payment proof")}</b></p>`
    : `<p class="mtext warn"><b>${TE("Real payment, recipient not verified")}</b> · ${TE("the sender wrote the recipient below; ask them to publish their short address, or check it in the recipient's wallet")}</p>`;
  // A proof is checked against an exact amount and recipient. Never show a
  // rounded unsafe integer or an abbreviated address in this result.
  const amount = !Number.isSafeInteger(r.value) || r.value < 0 ? "—"
    : coinId ? T("{amount} units of the coin, not GNR", { amount: fmtN(r.value) }) : gnr(r.value) + " GNR";
  const row = (k, v) => `<div class="row">${k}<b>${v}</b></div>`;
  return head + `<div class="sum">${row(TE("Amount"), esc(amount))}${row(TE("Recipient"), `<span class="mono">${esc(r.recipient)}</span>`)}
    ${row(TE("Paid to"), r.recipient_confirmed ? TE("this wallet") : r.recipient_verified ? TE("the recipient above (verified)") : TE("unverified recipient: ask them to confirm in their wallet"))}
    ${r.txid ? row(TE("Transaction"), `<span class="mono">${esc(r.txid)}</span>`) : ""}
    ${row(TE("Memo"), esc(r.memo) || "-")}${row(TE("Block"), r.pending ? TE("pending · in the mempool") : esc(fmtN(r.height)) + " · " + esc(Tn(Number(r.confirmations) || 0, "{n} confirmations", "{n} confirmations", { n: fmtN(r.confirmations) })))}</div>`;
}

/* ---- Contacts ---- */
const CT = { list: [], loaded: false, wid: null, q: "", max: 1000, sel: -1 };
const ctStale = () => !CT.loaded || CT.wid !== (store.S.active || {}).id;
async function ctLoad() {
  const context = walletContext();
  try { const r = await api("/api/contacts"); if (!sameWallet(context)) return; CT.list = r.contacts || []; CT.max = r.max || 1000; CT.loaded = true; CT.wid = context.id; } catch (e) { if (!sameWallet(context)) return; CT.list = []; CT.loaded = false; }
  ctRender();
}
function ctEnsure() { if (ctStale()) ctLoad(); }
const ctInit = (n) => (Array.from(String(n || "").trim())[0] || "?").toUpperCase();
const ctHas = (c, q) => !q || c.name.toLowerCase().includes(q) || (c.note || "").toLowerCase().includes(q) || c.address.includes(q) || (c.short || "").includes(q);
function ctRender() {
  const box = $("ctList");
  if (!box) return;
  const q = CT.q.toLowerCase(), l = CT.list.filter((c) => ctHas(c, q));
  box.innerHTML = l.length ? l.map((c) => `<div class="ct-row" role="listitem"><span class="ct-av" aria-hidden="true">${esc(ctInit(c.name))}</span><div class="ct-t"><b>${esc(c.name)}</b><span class="mono" title="${esc(c.address)}">${esc(midAddr(c.address, 14, 8))}<i class="ct-kind">${c.full ? TE("full address") : TE("short address")}</i></span>${c.note ? `<em>${esc(c.note)}</em>` : ""}</div>
    <div class="ct-x"><button type="button" class="btn btn-primary" data-action="ct-send" data-id="${esc(c.id)}">${icon("send")}${TE("Send")}</button><button type="button" class="btn" data-action="copy" data-c="${esc(c.address)}">${TE("Copy")}</button><button type="button" class="btn" data-action="ct-edit" data-id="${esc(c.id)}">${TE("Edit")}</button><button type="button" class="btn btn-danger-soft" data-action="ct-del" data-id="${esc(c.id)}">${TE("Delete")}</button></div></div>`).join("")
    : `<p class="muted ct-none empty">${icon("contacts")}${CT.list.length ? TE("No contact matches the search.") : TE("No contacts yet. Add one here, or save the recipient of a payment from its details in History.")}</p>`;
  const n = $("ctN");
  if (n) n.textContent = CT.list.length ? "· " + fmtN(CT.list.length) : "";
}
async function ctEdit(id, preset) {
  const c = id ? CT.list.find((x) => x.id === id) : null;
  if (!c && CT.list.length >= CT.max) return toast(T("The list is full: {n} contacts at most", { n: fmtN(CT.max) }), true);
  let v = Object.assign({ name: "", address: "", note: "" }, c || {}, preset || {});
  for (;;) {
    const ok = await ask({
      title: c ? T("Edit contact") : T("New contact"), icon: "contacts", ok: c ? T("Save") : T("Add contact"),
      body: `<label for="ctName" class="mpass-l">${TE("Name")}</label><input id="ctName" maxlength="60" value="${esc(v.name)}" autocomplete="off">
        <label for="ctAddr" class="mpass-l">${TE("Address (full or short)")}</label><textarea id="ctAddr" class="mono" spellcheck="false" autocomplete="off" rows="3">${esc(v.address)}</textarea>
        <label for="ctNote" class="mpass-l">${TE("Note (optional)")}</label><input id="ctNote" maxlength="300" value="${esc(v.note)}" autocomplete="off">
        <p class="mnote">${TE("Check the address with its owner before you save it: a payment goes to the address, whatever the name says.")}</p>`,
    });
    v = { name: ($("ctName") || {}).value || "", address: ($("ctAddr") || {}).value || "", note: ($("ctNote") || {}).value || "" };
    if (!ok) return null;
    if (addrLike(v.name)) { toast(T("A contact's name cannot look like an address: give it a name a person would use."), true); continue; }
    const body = { id: c ? c.id : "", name: v.name, address: v.address, note: v.note };
    // Another address under a name you already know is confirmed with the password.
    if (c && v.address.replace(/\s+/g, "").toLowerCase() !== String(c.address).toLowerCase()) {
      const okP = await ask({ pass: true, title: T("Change the address of “{name}”?", { name: c.name }), icon: "contacts", ok: T("Change address"), danger: true,
        body: `<p class="mtext warn">${TE("Payments to this contact will go to the new address. Check it with its owner first.")}</p><div class="sum"><div class="row">${TE("Before")}<b class="mono sum-addr">${esc(midAddr(c.address, 16, 8))}</b></div><div class="row">${TE("After")}<b class="mono sum-addr">${esc(midAddr(v.address.replace(/\s+/g, ""), 16, 8))}</b></div></div>` });
      body.password = takePass();
      if (!okP) continue;
    }
    try {
      const r = await api("/api/contacts/save", body);
      toast(c ? T("Contact saved") : T("Contact added"));
      await ctLoad();
      return r.contact;
    } catch (e) { toast(e.message, true); }
  }
}
function ctSugHide() { const b = $("toSug"); if (b) b.classList.add("hidden"); show("toCheck", true); CT.sel = -1; }
function ctSug() {
  const to = $("to"), box = $("toSug");
  if (!to || !box) return;
  const v = to.value.trim();
  if (ctStale() || !v || addrLike(v)) return ctSugHide();
  const q = v.toLowerCase(), l = CT.list.filter((c) => c.name.toLowerCase().includes(q)).slice(0, 6);
  if (!l.length) return ctSugHide();
  box.innerHTML = l.map((c) => `<button type="button" role="option" class="ct-pk" data-action="ct-fill" data-id="${esc(c.id)}"><span class="ct-av" aria-hidden="true">${esc(ctInit(c.name))}</span><span class="ct-t"><b>${esc(c.name)}</b><span class="mono">${esc(midAddr(c.address, 14, 6))}</span></span></button>`).join("");
  box.classList.remove("hidden");
  show("toCheck", false);
}
function toWho() {
  const box = $("toWho"), to = $("to");
  if (!box || !to) return;
  const t = to.value.replace(/\s+/g, "").toLowerCase();
  const c = t && !ctStale() && CT.list.find((x) => x.address === t || x.short === t);
  show(box, !!c);
  box.innerHTML = c ? `${icon("contacts")}${TE("Your contact “{name}”", { name: c.name })}` : "";
}
function ctFill(c) { const to = $("to"); if (!to) return; to.value = c.address; ctSugHide(); toInput(to); }

export const contacts = {
  icon: "contacts",
  title: () => T("Contacts"),
  sub: () => T("The people you pay, by name. Kept in this wallet's encrypted file."),
  render() {
    return `<section class="glass card">
      <div class="card-h"><h2>${icon("contacts")}${TE("Contacts")} <span class="muted" id="ctN"></span></h2></div>
      <div class="toolbar"><input id="ctQ" type="search" placeholder="${TE("Search by name, note or address")}" aria-label="${TE("Search contacts")}" data-input="ct-search" value="${esc(CT.q)}">
        <button class="btn btn-primary" data-action="ct-new">${icon("plus")}${TE("Add contact")}</button></div>
      <div class="ct-list" id="ctList" role="list"><p class="muted">${TE("Loading…")}</p></div>
      <div class="row-flex ct-io"><button class="btn" data-action="ct-import">${TE("Import contacts")}</button><button class="btn" data-action="ct-export">${TE("Export contacts")}</button></div>
      <input type="file" id="ctFile" accept="application/json,.json" class="hidden" data-change="ct-file">
    </section>`;
  },
  after() { ctLoad(); },
};

/* ---- Actions ---- */
actions({
  "tx-detail"(el) {
    const list = el.dataset.src === "recent" ? store.S.recent || [] : HIST;
    const h = list[Number(el.dataset.i)];
    if (h) txDetail(h);
  },
  "copy-proof"(el) { return exportProof(el, false); },
  "save-proof"(el) { return exportProof(el, true); },
  "err-detail"() {
    const S = store.S;
    if (!S.error) return;
    const err = engineLine(S.error);
    ask({ title: T("What the wallet reports"), icon: "about", ok: T("OK"), hideCancel: true, wide: true,
      body: `<p class="mtext">${esc(err.line)}</p><pre class="err-full">${esc(err.full)}</pre><p class="mnote">${TE("The wallet tries again by itself every few seconds. If this stays, check the nodes under Settings.")}</p>` });
  },
  copy(el) { copyText(el.dataset.c); },
  fee(el) {
    FEE.speed = el.dataset.s;
    feePaint();
    if (FEE.speed === "custom") $("feeCustom").focus();
    if (SEND_MAX && feeNow() != null) sendMax();
  },
  "fee-custom"() { if (SEND_MAX) sendMax(); },
  "to-input"(el) { toInput(el); },
  "amount-input"() { DRAFT_REV++; MAX_SEQ++; SEND_MAX = false; },
  "memo-input"() { DRAFT_REV++; },
  "send-max"() { sendMax(); },
  async send() { if (SENDING) return; SENDING = true; try { await sendOnce(); } finally { SENDING = false; } },
  "recv-kind"(el) { RECV.kind = el.dataset.k; recvPaint(); },
  async "recv-copy"() {
    const S = store.S, full = RECV.kind === "full", a = full ? S.address : S.short, box = $("recvCheck");
    if (!a) return;
    const held = await clipHolds(a);
    if (held === undefined) return toast(T("Could not copy: select the address and copy it by hand"), true);
    let v = null;
    try { v = await api("/api/address/check", { text: a }); } catch (e) {}
    const lines = [held === false ? acLine("bad", T("The clipboard holds something else than this address. Another program may have changed it: do not paste it. Copy again and compare the first and the last characters.")) : acLine("ok", held === true ? T("Copied. The clipboard holds exactly this address.") : T("Copied."))];
    if (v && v.valid && v.own) lines.push(acLine("ok", full ? T("A valid {network} address of this wallet: {n} characters, checksum correct.", { network: v.network, n: fmtN(v.chars) }) : T("A valid {network} short address of this wallet.", { network: v.network })));
    else if (v) lines.push(acLine("bad", T("This address did not pass the wallet's own check. Do not use it: restart the wallet and look again.")));
    box.innerHTML = lines.join("");
    toast(held === false ? T("Not copied safely: read the note under the address") : T("Copied"), held === false);
  },
  "recv-zoom"() {
    const S = store.S, full = RECV.kind === "full", a = full ? S.address : S.short;
    if (!a) return;
    ask({ title: full ? T("Your full address") : T("Your short address"), icon: "download", ok: T("Done"), hideCancel: true, wide: true,
      body: `<div class="qr-big${full ? " dense" : ""}" id="qrBig"></div><p class="mtext">${full ? TE("A full address is long, so its code is fine. Let the code fill the camera's picture and hold still. If it does not scan, copy the address instead.") : TE("Scan it with a camera, or copy the address.")}</p>` });
    $("qrBig").replaceChildren(qrImg(a, full ? T("Your full address") : T("Your short address")));
  },
  async publish() {
    const b = $("pubBtn");
    b.disabled = true; b.textContent = T("Publishing…");
    try {
      const r = await api("/api/publish", {});
      renderPub(r.nodes);
      const ok = r.nodes.filter((n) => n.ok).map((n) => n.node);
      toast(T("Published on {nodes}", { nodes: ok.join(", ") }));
    } catch (e) { toast(e.message, true); b.textContent = T("Publish short form"); }
    b.disabled = false;
  },
  "addr-info"() {
    ask({ title: T("Full and short addresses"), icon: "about", ok: T("OK"), hideCancel: true,
      body: '<p class="mtext">' + TH("**The full address** is your wallet's public keys themselves. It has about 2,650 characters, because keys that a quantum computer cannot break are large. Whoever has it can pay you at once, with nobody in between. It ends in a checksum: an address that was cut or mistyped is refused, never paid.") + "</p>"
        + '<p class="mtext">' + TH("**The short address** is a fingerprint of the full one, under 60 characters. It is easy to read out or to print. To pay it, the sender's wallet asks a node for the full address and checks it against the fingerprint, so a node cannot hand out someone else's address. It works once you have published it, and only while a node that knows it answers.") + "</p>"
        + '<p class="mtext">' + TH("**Which one?** The full address whenever you can paste or scan it. The short one where the long one does not fit. Both lead to the same wallet, and neither shows your balance or your payments to anyone.") + "</p>" });
  },
  "proof-change"() { $("proofRes").replaceChildren(); },
  async "proof-check"(el) {
    if (el.disabled) return;
    const box = $("proofRes"), input = $("proofIn"), text = input.value.trim(), owner = walletContext();
    const active = () => sameWallet(owner) && box.isConnected && input.value.trim() === text;
    if (!text) return toast(T("Paste a payment proof"), true);
    el.disabled = true;
    box.innerHTML = `<p class="muted">${TE("Checking…")}</p>`;
    try {
      const report = await api("/api/verify-proof", { proof: text }, { walletId: owner.id });
      if (active()) box.innerHTML = proofReport(report);
    } catch (e) { if (active()) box.innerHTML = `<p class="mtext warn">${esc(e.message)}</p>`; }
    finally { el.disabled = false; }
  },
  "h-kind"(el) { H.kind = el.dataset.k; H.page = 0; document.querySelectorAll('[data-action="h-kind"]').forEach((x) => { x.classList.toggle("on", x === el); x.setAttribute("aria-pressed", String(x === el)); }); loadHistory(); },
  "h-search"(el) { clearTimeout(H.t); H.t = setTimeout(() => { H.q = el.value.trim(); H.page = 0; loadHistory(); }, 250); },
  "h-page"(el) { H.page = Math.max(0, Number(el.dataset.p)); loadHistory(); },
  "ct-search"(el) { CT.q = el.value.trim(); ctRender(); },
  "ct-new"(el) { ctEdit("", el.dataset.addr ? { address: el.dataset.addr } : null); },
  "ct-edit"(el) { ctEdit(el.dataset.id); },
  async "ct-del"(el) {
    const c = CT.list.find((x) => x.id === el.dataset.id);
    if (!c) return;
    const ok = await ask({ pass: true, title: T("Delete “{name}”?", { name: c.name }), icon: "contacts", ok: T("Delete"), danger: true, body: `<p class="mtext">${TE("Only the name goes. Payments to this address stay in your history.")}</p>` });
    const password = takePass();
    if (!ok) return;
    try { await api("/api/contacts/delete", { id: c.id, password }); toast(T("Contact deleted")); ctLoad(); } catch (e) { toast(e.message, true); }
  },
  "ct-send"(el) { const c = CT.list.find((x) => x.id === el.dataset.id); if (c) go("send", false, c.address); },
  "ct-fill"(el) { const c = CT.list.find((x) => x.id === el.dataset.id); if (c) ctFill(c); },
  async "ct-pick"() {
    if (ctStale()) await ctLoad();
    if (!CT.list.length) { if (await ask({ title: T("No contacts yet"), icon: "contacts", ok: T("Open Contacts"), body: `<p class="mtext">${TE("Save the people you pay as contacts, then pick them here by name.")}</p>` })) go("contacts"); return; }
    ask({ title: T("Pay a contact"), icon: "contacts", ok: T("Close"), hideCancel: true,
      body: `<div class="ct-pks">${CT.list.slice(0, 200).map((c) => `<button type="button" class="ct-pk" data-action="ct-picked" data-id="${esc(c.id)}"><span class="ct-av" aria-hidden="true">${esc(ctInit(c.name))}</span><span class="ct-t"><b>${esc(c.name)}</b><span class="mono">${esc(midAddr(c.address, 14, 6))}</span></span></button>`).join("")}</div>` });
  },
  "ct-picked"(el) { const c = CT.list.find((x) => x.id === el.dataset.id); if (c) { $("mOk").click(); ctFill(c); setTimeout(() => $("amount") && $("amount").focus(), 80); } },
  async "ct-import"() {
    if (surface() === "popup") return openInTab("#contacts");
    if (!(await ask({ title: T("Import contacts"), icon: "contacts", ok: T("Choose the file"), body: `<p class="mtext">${TE("A contacts file (JSON) exported by a Genoryn Krypton wallet. Contacts whose address or name is in your list already are left out, so a file cannot put another address under a name you know.")}</p>` }))) return;
    $("ctFile").click();
  },
  async "ct-file"(el) {
    const f = el.files && el.files[0];
    el.value = "";
    if (!f) return;
    if (f.size > 8 * 1024 * 1024) return toast(T("This file is too large for a list of contacts"), true);
    const data = await f.text();
    const ok = await ask({ pass: true, title: T("Import contacts"), icon: "contacts", ok: T("Import"), body: `<p class="mtext">${TE("Confirm with this wallet's password: the names in the file become the names you send to.")}</p><p class="mtext muted">${esc(f.name)}</p>` });
    const password = takePass();
    if (!ok) return;
    try {
      const r = await api("/api/contacts/import", { data, password });
      await ctLoad();
      const left = [r.known ? Tn(r.known, "{n} already in your list", "{n} already in your list", { n: r.known }) : "", r.names ? Tn(r.names, "{n} with a name you use for another address", "{n} with a name you use for another address", { n: r.names }) : "", r.address_names ? Tn(r.address_names, "{n} named like an address", "{n} named like an address", { n: r.address_names }) : "", r.invalid ? Tn(r.invalid, "{n} not valid", "{n} not valid", { n: r.invalid }) : ""].filter(Boolean).join(" · ");
      ask({ title: Tn(r.added, "{n} contact imported", "{n} contacts imported", { n: r.added }), icon: "contacts", ok: T("OK"), hideCancel: true, body: `<p class="mtext">${left ? TE("Left out: {list}.", { list: left }) : TE("Every contact of the file was added.")}</p>` });
    } catch (e) { toast(e.message, true); }
  },
  async "ct-export"() {
    if (!CT.list.length) return toast(T("No contacts yet"), true);
    const ok = await ask({ pass: true, title: T("Export your contacts?"), icon: "contacts", ok: T("Export"), body: `<p class="mtext warn">${TE("The file is not encrypted. Anyone who reads it sees whom you pay, by name and address. Keep it where only you can reach it.")}</p><p class="mtext">${TE("Your browser asks where to save it, or puts it in Downloads.")}</p>` });
    const pw = takePass();
    if (!ok) return;
    try { const r = await api("/api/contacts/export", { password: pw }); download(r.name, r.data, "application/json"); toast(Tn(r.count, "{n} contact exported", "{n} contacts exported", { n: r.count })); } catch (e) { toast(e.message, true); }
  },
});

async function sendMax() {
  const my = ++MAX_SEQ, amount = $("amount"), owner = walletContext();
  const current = () => my === MAX_SEQ && amount && amount === $("amount") && sameWallet(owner);
  const fee = feeNow();
  if (fee == null) return toast(FEE.speed === "custom" ? T("Enter the fee in GNR") : T("The network fee is not known yet; try again in a moment"), true);
  let r;
  try { r = await api("/api/send-plan?max=1&fee=" + fee); } catch (e) { if (current()) toast(e.message, true); return; }
  if (!current()) return;
  if (!(Number(r.max) > 0)) { SEND_MAX = false; return toast(T("Nothing to send: what is spendable does not cover the network fee"), true); }
  const first = !SEND_MAX;
  amount.value = String(r.max_text).replace(/(\.\d*?)0+$/, "$1").replace(/\.$/, "");
  DRAFT_REV++;
  SEND_MAX = true;
  if (r.merge && first) toast(T("Your coins are in many notes, and a transfer spends two: the wallet merges them first, and each merge pays the fee. The amount already allows for that."));
}

document.addEventListener("focusout", (e) => { if (e.target && e.target.id === "to") setTimeout(ctSugHide, 150); });
