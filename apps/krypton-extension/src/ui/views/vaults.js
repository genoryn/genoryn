/* Vaults: GNR locked on chain until a date, by the rules of atomic swaps. The engine sends
   what is due by itself; this page makes vaults and shows where they stand. */
import { T, TE, TH, Tn, TR, num } from "../i18n.js";
import { esc, fmtDate, left } from "../format.js";
import { $, actions, ask, takePass, toast, icon, put, copyText, show } from "../dom.js";
import { api } from "../api.js";
import { store } from "../state.js";
import { current } from "../shell.js";
import { sound } from "../sounds.js";

let VT = { vaults: [] }, KIND = "time", busy = false, wordT = 0, seenOpen = null;
const WHAT = {
  time: () => T("Nobody can move it before the date: not you, and not someone who has this wallet or its 24 words. At the date it comes back to this wallet by itself, the next time the wallet is open."),
  transfer: () => T("The GNR goes to the recipient at the date, also while this wallet is closed if the recipient's wallet or a node sends it. Until then you can cancel it and have it back."),
  inheritance: () => T("The GNR goes to your heir unless you renew it before the date. Renewing locks it again for the same time and costs two small fees. The heir needs nothing but a wallet with that address: from version 1.0.67 it finds the inheritance and takes it at the date by itself."),
};
const WORD = {
  time: () => T("The GNR then opens into a vault wallet that only your 24 words and this word open together. Someone who steals the 24 words or the wallet file cannot spend it, before the date or after."),
  transfer: () => T("Only you can then cancel it, and only with the word: someone who steals the 24 words or the wallet file cannot cancel it to take the GNR."),
  inheritance: () => T("Only you can then renew or cancel it, and only with the word: someone who steals the 24 words or the wallet file cannot cancel it to take the GNR. If the word is lost, you can no longer renew it, and the heir receives it at the date."),
};

function title(v) {
  if (v.role === "recipient") return v.kind === "inheritance" ? T("Inheritance for you") : T("Transfer to you");
  if (v.role === "helper") return T("Sent for someone else");
  if (v.kind === "time") return v.early ? T("Time vault, opens early with its word") : T("Time vault");
  return v.kind === "inheritance" ? T("Inheritance") : T("Scheduled transfer");
}
function state(v) {
  const at = num(v.refund_height);
  if (v.open && !v.confirmed) return [T("Locking"), T("Waiting for its first block.")];
  if (v.open) {
    if (v.pending) return [T("On its way"), T("Its transaction waits for a block.")];
    if (v.renew) return [T("Renewing"), T("Cancelled to be renewed: it is locked again after the next block.")];
    if (v.due) return [T("Due"), v.role === "owner" && v.kind === "time" ? T("The date has come: it opens with the next round of this wallet.") : T("The date has come: it is sent with the next round of a wallet that can send it.")];
    if (v.role === "recipient") return [T("Coming"), T("It is yours from block {h}. The sender can still cancel it until then.", { h: at })];
    if (v.kind === "time") return [T("Locked"), v.early ? T("Locked until block {h}. Only the vault word opens it sooner.", { h: at }) : T("Locked until block {h}. Nobody can open it sooner.", { h: at })];
    if (v.kind === "transfer") return [T("Scheduled"), T("Goes to the recipient at block {h}. You can cancel it until then.", { h: at })];
    return [T("Active"), T("Goes to the heir at block {h} unless you renew it before then.", { h: at })];
  }
  if (v.path === "refund") return [T("Done"), v.kind === "time" ? (v.word ? T("Opened into its vault wallet.") : T("Opened: the GNR is back in this wallet.")) : v.kind === "inheritance" ? T("Went to the heir.") : T("Delivered to the recipient.")];
  if (v.path === "claim") return v.kind === "time" ? [T("Opened"), T("Opened before the date with the vault word, into its vault wallet.")] : [T("Cancelled"), v.word ? T("Cancelled: back in its vault wallet.") : T("Cancelled: the GNR came back to this wallet.")];
  return [T("Spent"), T("Spent at block {h}.", { h: num(v.spent_height || 0) })];
}

/* A ring that fills as the date comes: start to unlock, by blocks. */
function ring(frac, label) {
  const r = 26, c = 2 * Math.PI * r, off = c * (1 - Math.max(0, Math.min(1, frac)));
  return `<div class="vt-ring" role="img" aria-label="${esc(label)}"><svg viewBox="0 0 64 64" aria-hidden="true"><circle class="t" cx="32" cy="32" r="${r}"/>${frac > 0.005 ? `<circle class="v" cx="32" cy="32" r="${r}" stroke-dasharray="${c.toFixed(2)}" stroke-dashoffset="${off.toFixed(2)}"/>` : ""}</svg><b>${Math.round(frac * 100)}%</b></div>`;
}

function card(v) {
  const [pill, text] = state(v), tip = Number(VT.tip || 0);
  const start = Number(v.height || tip), span = Math.max(1, v.refund_height - start), frac = v.open ? Math.min(1, Math.max(0, (tip - start) / span)) : 1;
  const who = v.recipient && v.recipient.length > 24 ? v.recipient.slice(0, 12) + "…" + v.recipient.slice(-6) : v.recipient;
  const sub = [v.label ? esc(v.label) : "", who ? TE("to {who}", { who }) : "", v.word ? TE("vault word") : ""].filter(Boolean).join(" · ");
  const id = esc(v.id), acts = [];
  if (v.can_cancel) acts.push(`<button class="btn" type="button" data-action="vt-cancel" data-id="${id}">${v.kind === "time" ? TE("Take out now") : TE("Cancel")}</button>`);
  if (v.can_renew && !v.renew) acts.push(`<button class="btn btn-primary" type="button" data-action="vt-renew" data-id="${id}">${TE("Renew")}</button>`);
  if (v.can_refund) acts.push(`<button class="btn btn-primary" type="button" data-action="vt-refund" data-id="${id}">${v.role === "owner" && v.kind === "time" ? TE("Open now") : TE("Send now")}</button>`);
  if (v.can_code) acts.push(`<button class="btn" type="button" data-action="vt-code" data-id="${id}" data-kind="${esc(v.kind)}">${v.kind === "inheritance" ? TE("Inheritance code") : TE("Transfer code")}</button>`);
  if (v.can_forget) acts.push(`<button class="btn" type="button" data-action="vt-forget" data-id="${id}">${TE("Remove")}</button>`);
  const ic = v.kind === "time" ? "lock" : v.kind === "inheritance" ? "key" : "send";
  return `<div class="glass vt-card${v.open ? "" : " done"}"><div class="vt-top">${icon(ic)}<div><b>${esc(title(v))}</b>${sub ? `<span>${sub}</span>` : ""}</div><span class="pill">${esc(pill)}</span></div>
    <div class="vt-mid">${v.open ? ring(frac, T("{pct} % of the time has passed", { pct: Math.round(frac * 100) })) : ""}<div class="vt-amt">${esc(v.value_text)} GNR<small>${TE("{amount} GNR after its own fee", { amount: v.receive_text })}</small>
    ${v.open ? `<span class="vt-count">${v.due ? TE("now") : esc(left(v.secs_left)) + " · " + esc(fmtDate(v.secs_left))}<b>${TE("block {h}", { h: num(v.refund_height) })}</b></span>` : ""}</div></div>
    <p class="vt-status">${esc(text)}${v.open && v.watched ? " " + TE("Nodes send it at the date if no wallet does.") : ""}</p>
    ${v.open && v.error ? `<p class="vt-warn">${TE("Sending it failed; the wallet tries again later.")} <span class="muted">${esc(TR(v.error))}</span></p>` : ""}
    ${acts.length ? `<div class="vt-acts">${acts.join("")}</div>` : ""}</div>`;
}

/* The three totals of the vaults: locked, opening within a week, and done. */
function summary() {
  const open = (VT.vaults || []).filter((v) => v.open), soon = open.filter((v) => v.secs_left <= 7 * 86400);
  const sum = (l) => l.reduce((a, v) => a + Number(v.value || 0), 0) / 1e8;
  const k = (l, v, sub) => `<div class="kpi"><span>${l}</span><b>${esc(num(v, { maximumFractionDigits: 2 }))} GNR</b><em>${esc(sub)}</em></div>`;
  return `<div class="kpis">${k(TE("Locked"), sum(open), Tn(open.length, "{n} vault", "{n} vaults"))}${k(TE("Opening within a week"), sum(soon), Tn(soon.length, "{n} vault", "{n} vaults"))}</div>`;
}

function blocks() { return Math.round(Number(($("vtLen") || {}).value || 0) * Number(($("vtUnit") || {}).value || 1)); }
function when() { const b = blocks(), tip = Number(VT.tip || 0), w = $("vtWhen"); if (w) w.textContent = b > 0 ? T("Block {h}, about {date}", { h: num(tip + b), date: fmtDate(b * Number(VT.block_secs || 60)) }) : ""; }

import { PAYMENTS_ONLY } from "../../distribution.js";
export const vaults = {
  icon: "vault",
  title: () => T("Vaults"),
  sub: () => T("GNR put away on the chain until a date you choose."),
  render() {
    if (PAYMENTS_ONLY) return `<div id="vtSum"></div><div class="vt-list" id="vtList"><p class="muted">${TE("Loading…")}</p></div>`;
    const k = (id, l) => `<button type="button" data-action="vt-kind" data-kind="${id}" class="${KIND === id ? "on" : ""}" aria-pressed="${KIND === id}">${l}</button>`;
    return `<div id="vtSum"></div><div class="vt-list" id="vtList"><p class="muted">${TE("Loading…")}</p></div>
    <section class="glass card span">
      <div class="card-h"><h2>${icon("lock")}${TE("New vault")}</h2><span class="pill mono" id="vtLocked"></span></div>
      <p class="muted">${TE("Put GNR away on the chain itself, until a date you choose. The chain keeps the date, not this computer: nobody can move a vault sooner, and nobody can send it anywhere but where you decided. No company, node or other person holds anything.")}</p>
      <div class="seg vt-kinds" role="group" aria-label="${TE("Kind of vault")}">${k("time", TE("Time vault"))}${k("transfer", TE("Scheduled transfer"))}${k("inheritance", TE("Inheritance"))}</div>
      <p class="vt-what">${esc(WHAT[KIND]())}</p>
      <div class="vt-form">
        <div><label for="vtAmount">${TE("Amount (GNR)")}</label><input id="vtAmount" inputmode="decimal" autocomplete="off" placeholder="100"></div>
        <div><label for="vtLen">${KIND === "inheritance" ? TE("Renew at least every") : KIND === "transfer" ? TE("Send in") : TE("Locked for")}</label><div class="vt-len"><input id="vtLen" type="number" min="1" step="1" value="1" data-input="vt-when"><select id="vtUnit" aria-label="${TE("Unit of time")}" data-change="vt-when"><option value="60">${TE("hours")}</option><option value="1440">${TE("days")}</option><option value="10080">${TE("weeks")}</option><option value="43830">${TE("months")}</option><option value="525960" selected>${TE("years")}</option><option value="1">${TE("blocks")}</option></select></div><div class="vt-when muted" id="vtWhen"></div></div>
        ${KIND === "time" ? "" : `<div><label for="vtRcp">${KIND === "inheritance" ? TE("Heir's address") : TE("Recipient's address")}</label><input id="vtRcp" class="mono" autocomplete="off" spellcheck="false" placeholder="${TE("Full or short address")}"></div>`}
        <div><label for="vtLabel">${TE("Name (kept on this computer only)")}</label><input id="vtLabel" maxlength="60" autocomplete="off" placeholder="${TE("Savings")}"></div>
      </div>
      <div class="vt-word">
        <label class="mcheck"><input type="checkbox" id="vtUseWord" data-change="vt-word-on"> ${TE("Protect it with a vault word")}</label>
        <p class="vt-small muted">${esc(WORD[KIND]())}</p>
        <div id="vtWordBox" class="hidden">
          <div class="vt-wordrow"><input id="vtWord" type="password" autocomplete="off" spellcheck="false" placeholder="${TE("Vault word")}" data-input="vt-word-check"><button class="btn" type="button" data-action="vt-suggest">${TE("Suggest six words")}</button></div>
          <input id="vtWord2" type="password" autocomplete="off" spellcheck="false" placeholder="${TE("Repeat the vault word")}">
          <div class="vt-meter" id="vtMeter"></div>
          ${KIND === "time" ? `<label class="mcheck"><input type="checkbox" id="vtEarly"> ${TE("Let the vault word open it before the date")}</label>` : ""}
        </div>
      </div>
      <p class="vt-fees muted" id="vtFees"></p>
      <button class="btn btn-primary wide" id="vtCreateBtn" data-action="vt-create">${KIND === "inheritance" ? TE("Create inheritance") : KIND === "transfer" ? TE("Schedule transfer") : TE("Create vault")}</button>
    </section>`;
  },
  every: 15000,
  after() { if (!PAYMENTS_ONLY) when(); this.load(); },
  poll() { if (!busy) this.load(true); },
  async load(poll) {
    if (!store.S.unlocked) return;
    try { VT = await api("/api/vaults", null, { poll }); } catch (e) { if (!e.walletChanged) put("vtList", `<p class="muted">${esc(e.message)}</p>`); return; }
    if (current() !== "vaults") return;
    const opened = (VT.vaults || []).filter((v) => !v.open && v.path === "refund").map((v) => v.id);
    if (seenOpen && opened.some((id) => !seenOpen.has(id))) sound("vault");
    seenOpen = new Set(opened);
    if (PAYMENTS_ONLY) {
      const items = VT.vaults || [];
      put("vtSum", items.length ? `<section class="glass card">${summary()}</section>` : "");
      put("vtList", items.length ? items.map(card).join("") : `<p class="muted empty">${TE("Vaults")} · 0</p>`);
      return;
    }
    $("vtLocked").textContent = T("{amount} GNR in vaults", { amount: VT.locked_text || "0" });
    $("vtCreateBtn").disabled = !VT.active;
    put("vtSum", (VT.vaults || []).length ? `<section class="glass card">${summary()}</section>` : "");
    put("vtList", (VT.vaults || []).length ? VT.vaults.map(card).join("") : `<p class="muted vt-none empty">${icon("vault")}${TE("No vaults yet. The form below makes one.")}</p>`);
    $("vtFees").textContent = !VT.active && VT.reason ? TR(VT.reason) : VT.spend_fee_text ? T("Locking costs one ordinary fee. When the vault opens, {fee} GNR of it pays the fee of its own transaction, fixed now so that it finds a block even years later.", { fee: VT.spend_fee_text }) : "";
    when();
  },
};

const find = (id) => (VT.vaults || []).find((v) => v.id === id) || {};
const wordField = () => `<label for="vtAskWord" class="mpass-l">${TE("Vault word")}</label><input id="vtAskWord" type="password" autocomplete="off" spellcheck="false">`;
const takeWord = () => { const i = $("vtAskWord"), v = i ? i.value : ""; if (i) i.value = ""; return v; };
async function vtDo(path, body, done) {
  if (busy) return null;
  busy = true;
  try { const r = await api(path, body); if (done) toast(done); await vaults.load(); return r; }
  catch (e) { toast(e.message, true); return null; }
  finally { busy = false; }
}

actions({
  "vt-kind"(el) { KIND = el.dataset.kind; const root = $("main"); if (root) { root.innerHTML = vaults.render(); vaults.after(); } },
  "vt-when"() { when(); },
  "vt-word-on"(el) { show("vtWordBox", el.checked); },
  async "vt-suggest"() {
    try { const r = await api("/api/vaults/word/suggest", {}); $("vtWord").value = r.word; $("vtWord2").value = r.word; $("vtWord").type = "text"; $("vtWord2").type = "text"; toast(T("Write these six words down, in this order.")); } catch (e) { toast(e.message, true); }
  },
  "vt-word-check"(el) {
    clearTimeout(wordT);
    const w = el.value, m = $("vtMeter");
    if (!w) { m.textContent = ""; m.classList.remove("ok"); return; }
    wordT = setTimeout(async () => { try { const r = await api("/api/vaults/word/check", { word: w }); m.classList.toggle("ok", !!r.ok); m.textContent = r.ok ? T("Strong enough. Keep it safe.") : TR(r.problem); } catch (e) {} }, 350);
  },
  async "vt-create"() {
    const k = KIND, amount = $("vtAmount").value.trim(), b = blocks(), useWord = $("vtUseWord").checked, early = k === "time" && useWord && $("vtEarly") && $("vtEarly").checked, rcp = $("vtRcp") ? $("vtRcp").value.trim() : "";
    if (!amount) return toast(T("Enter the amount"), true);
    if (!(b >= Number(VT.min_blocks || 1))) return toast(T("A vault lasts at least {n} blocks", { n: VT.min_blocks }), true);
    if (b > Number(VT.max_blocks || Infinity)) return toast(T("A vault lasts at most about ten years"), true);
    if (k !== "time" && !rcp) return toast(T("Enter the recipient's address"), true);
    let word = "";
    if (useWord) { word = $("vtWord").value; if (!word) return toast(T("Enter the vault word"), true); if (word !== $("vtWord2").value) return toast(T("The two vault words differ"), true); }
    const v = { amount, h: num(Number(VT.tip || 0) + b), date: fmtDate(b * Number(VT.block_secs || 60)), who: rcp.length > 40 ? rcp.slice(0, 16) + "…" + rcp.slice(-8) : rcp };
    const main = k === "time" ? TH("**{amount} GNR** are locked until block {h}, about {date}.", v) + " " + (early ? TE("The vault word opens it sooner.") : TE("Nobody can open it sooner, you included."))
      : k === "transfer" ? TH("**{amount} GNR** go to {who} at block {h}, about {date}. You can cancel until then.", v)
      : TH("**{amount} GNR** go to {who} at block {h}, about {date}, unless you renew before then.", v);
    if (!(await ask({ title: k === "time" ? T("Create this vault?") : k === "transfer" ? T("Schedule this transfer?") : T("Create this inheritance?"), icon: "lock", ok: T("Lock it"), pass: true,
      body: `<p class="mtext">${main}</p>${useWord ? `<p class="mtext">${TH("**Without the vault word this GNR is lost for good.** Write it down now if you have not.")}</p>` : ""}<p class="mtext muted">${TE("Proving the transaction takes a moment.")}</p>` }))) { takePass(); return; }
    const r = await vtDo("/api/vaults/create", { kind: k, amount, blocks: b, word, early, recipient: rcp, label: $("vtLabel").value.trim(), keep_private: false, password: takePass() }, T("Locked. It shows below and counts down once it is in a block."));
    if (r) { ["vtAmount", "vtLabel", "vtWord", "vtWord2"].forEach((i) => { if ($(i)) $(i).value = ""; }); if ($("vtRcp")) $("vtRcp").value = ""; sound("vault"); }
  },
  async "vt-cancel"(el) {
    const v = find(el.dataset.id), early = v.kind === "time";
    const body = early ? TE("The vault opens now, before its date. Its GNR goes into its vault wallet, and after the next block everything in that vault wallet (also what other vaults of the same word put there) moves to this wallet; the word stays in memory for half an hour for that, or until the wallet is locked.") : v.word ? TE("The GNR goes back into its vault wallet, and after the next block everything in that vault wallet (also what other vaults of the same word put there) moves to this wallet.") : TE("The GNR comes back to this wallet. The recipient gets nothing.");
    if (!(await ask({ title: early ? T("Take it out now?") : T("Cancel it?"), icon: "lock", ok: early ? T("Take out") : T("Cancel it"), cancel: T("Keep it"), danger: !early, pass: true, body: `<p class="mtext">${body}</p>${v.word ? wordField() : ""}` }))) { takeWord(); takePass(); return; }
    const word = takeWord();
    await vtDo("/api/vaults/cancel", { id: v.id, word, password: takePass() }, T("Sent. It is done once it is in a block."));
  },
  async "vt-renew"(el) {
    const v = find(el.dataset.id);
    if (!(await ask({ title: T("Renew the inheritance?"), icon: "key", ok: T("Renew"), pass: true, body: `<p class="mtext">${TE("It is cancelled now and locked again for the same time once that is in a block (two small fees). Keep the wallet open for a few minutes.")}</p>${v.word ? wordField() : ""}` }))) { takeWord(); takePass(); return; }
    const word = takeWord();
    await vtDo("/api/vaults/renew", { id: v.id, word, password: takePass() }, T("Renewing: it is locked again after the next block."));
  },
  async "vt-refund"(el) { await vtDo("/api/vaults/refund", { id: el.dataset.id }, T("Sent. It is done once it is in a block.")); },
  async "vt-code"(el) {
    const kind = el.dataset.kind, t = kind === "inheritance" ? T("Inheritance code") : T("Transfer code");
    if (!(await ask({ title: t, icon: "docs", ok: T("Show"), pass: true, body: `<p class="mtext">${TE("With this code anyone can send the GNR to its recipient once the date has come, and nowhere else. It shows the recipient's address and the amount: give it only to people you trust, such as the heir. The heir's own wallet does not need it, it finds the inheritance by itself. After a renewal there is a new code.")}</p>` }))) { takePass(); return; }
    try {
      const r = await api("/api/vaults/code", { id: el.dataset.id, password: takePass() });
      if (await ask({ title: t, icon: "docs", ok: T("Copy"), cancel: T("Close"), body: `<textarea rows="6" readonly aria-label="${esc(t)}" class="mono code-box">${esc(r.code)}</textarea>` })) copyText(r.code, T("Copied"));
    } catch (e) { toast(e.message, true); }
  },
  async "vt-forget"(el) {
    if (!(await ask({ title: T("Remove it from the list?"), icon: "docs", ok: T("Remove"), danger: true, pass: true, body: `<p class="mtext">${TE("Until it is paid, a vault for you is not your coins: anyone can send notes that look like one. Removed, this wallet no longer follows it or sends it to itself at its date. You can bring it back under Show removed. If it was real and is sent to you anyway, you still receive it.")}</p>` }))) { takePass(); return; }
    await vtDo("/api/vaults/forget", { id: el.dataset.id, password: takePass() }, T("Removed."));
  },
});
