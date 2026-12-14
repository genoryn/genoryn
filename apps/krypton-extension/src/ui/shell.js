/* The frame around every page: header, the list of sections (a rail in a tab, a drawer and a
   dock in the popup), routing by #hash, and the notes every surface shares. */
import { T, TE, loadLanguage } from "./i18n.js";
import { esc, gnr } from "./format.js";
import { $, actions, ask, icon, show, toast, modalOpen, cancelModal } from "./dom.js";
import { api } from "./api.js";
import { store, refresh, setPref, useWallet } from "./state.js";

const VIEWS = {};
const GATE = {};
let CUR = "home", ARG = null;

export const surface = () => document.documentElement.dataset.surface || "tab";
export const current = () => CUR;
export function register(views, gate) { Object.assign(VIEWS, views); Object.assign(GATE, gate); }

import { PAYMENTS_ONLY } from "../distribution.js";
const NAV = () => [
  { g: T("Wallet"), items: ["home", "send", "receive", "history", "contacts"] },
  ...(PAYMENTS_ONLY ? [] : [{ g: T("Exchange"), items: ["exchange", "quick", "publish", "swaps", "trades", "refunds", "bitcoin"] }]),
  { g: T("Security"), items: PAYMENTS_ONLY ? ["wallets", "security"] : ["vaults", "wallets", "security"] },
  { g: "", items: ["settings", "about"] },
];
const DOCK = PAYMENTS_ONLY ? ["home", "send", "receive", "history"] : ["home", "history", "quick", "vaults"];

/* A page of the explorer on genoryn.io, built only from an id the wallet knows. */
export function link(kind, id) {
  if (kind === "tx" && /^[0-9a-f]{64}$/i.test(String(id))) return "https://genoryn.io/explorer#/tx/" + String(id).toLowerCase();
  if (kind === "block" && /^\d{1,12}$/.test(String(id))) return "https://genoryn.io/explorer#/block/" + id;
  return "https://genoryn.io/explorer";
}

export function openInTab(hash) {
  chrome.tabs.create({ url: chrome.runtime.getURL("app.html") + (hash || "#" + CUR) });
  if (surface() === "popup") window.close();
}

/* What the extension leaves to the desktop wallet, said plainly. */
export function desktopNote(compact, closable) {
  return `<aside class="glass card note-desk${compact ? " compact" : ""}">
    <span class="nd-ic">${icon("display")}</span>
    <div><b>${TE("For every feature, install the desktop wallet")}</b><p>${TE("Mining, your own node, Talks and Tor are in the desktop wallet for Windows and Linux. It opens the same wallets: your 24 words or a backup file.")}</p>
    <a class="btn btn-sm" href="https://genoryn.io/download" target="_blank" rel="noopener noreferrer">${icon("download")}${TE("Download the desktop wallet")}</a></div>
    ${closable ? `<button type="button" class="nd-x" data-action="note-hide" aria-label="${TE("Hide this note")}" title="${TE("Hide this note")}">×</button>` : ""}
  </aside>`;
}
export function privacyNote() {
  return `<section class="glass card note-priv"><h2>${icon("eye")}${TE("Privacy")}</h2>
    <p class="muted">${TE("Payments are shielded: amounts, sender and recipient are hidden on chain. The extension sends nothing about you anywhere: no account, no analytics. It talks only to the GNR nodes and the Bitcoin server under Settings; they see this computer's IP address, as any website does. To hide it as well, the desktop wallet connects through Tor in one click.")}</p></section>`;
}

function railHtml() {
  return NAV().map((grp) => `<div class="rail-group">${grp.g ? `<div class="rail-gh">${esc(grp.g)}</div>` : ""}${grp.items.filter((k) => VIEWS[k]).map((k) => `<button type="button" class="rail${k === CUR ? " on" : ""}" data-action="go" data-to="${k}"${k === CUR ? ' aria-current="page"' : ""}>${icon(VIEWS[k].icon)}<span>${esc(VIEWS[k].title())}</span></button>`).join("")}</div>`).join("")
    + `<div class="rail-foot">${icon("lock")}<span>${TE("Keys never leave this computer.")}</span></div>`;
}
function dockHtml() {
  return DOCK.map((k) => `<button type="button" class="dock-b${k === CUR ? " on" : ""}" data-action="go" data-to="${k}"${k === CUR ? ' aria-current="page"' : ""}>${icon(VIEWS[k].icon)}<span>${esc(k === "quick" ? T("Swap") : VIEWS[k].title())}</span></button>`).join("")
    + `<button type="button" class="dock-b" data-action="menu" aria-expanded="false" aria-controls="rail">${icon("menu")}<span>${TE("More")}</span></button>`;
}
function headerHtml() {
  const S = store.S, app = S.exists && S.unlocked && !gateNow();
  return `<div class="brand"><img src="assets/genoryn-mark-dark.svg" alt="" class="mk-dark"><img src="assets/genoryn-mark-light.svg" alt="" class="mk-light"><b>Genoryn Krypton</b></div>
    ${app ? `<button type="button" class="wchip" data-action="switcher" aria-haspopup="dialog" title="${TE("Switch wallet")}">${icon("wallets")}<b>${esc((S.active && S.active.name) || "")}</b><span class="caret" aria-hidden="true">▾</span></button>` : '<span class="spacer"></span>'}
    <span class="spacer"></span>
    ${surface() === "popup" ? `<button type="button" class="btn icon-only" data-action="open-tab" title="${TE("Open in a tab")}" aria-label="${TE("Open in a tab")}">${icon("window")}</button>` : ""}
    <button type="button" class="btn icon-only" data-action="theme" title="${TE("Theme")}" aria-label="${TE("Toggle light or dark theme")}">${icon("theme")}</button>
    ${app ? `<button type="button" class="btn icon-only" data-action="lock-now" title="${TE("Lock this wallet")}" aria-label="${TE("Lock this wallet")}">${icon("lock")}</button>` : ""}`;
}

let lastGate = "";
let lastWallet = "";
const walletKey = () => `${(store.S.active || {}).id || ""}:${!!store.S.unlocked}`;
/* Draws the section `to` (or the gate the wallet's state calls for). `same`: redraw in place. */
function gateNow() {
  const S = store.S;
  return GATE.wordsPending() ? "words" : !S.exists || GATE.isAdding() ? "welcome" : !S.unlocked ? "unlock" : "";
}

export function go(to, same, arg) {
  lastWallet = walletKey();
  to = String(to || "home").split("/")[0];
  const gate = gateNow();
  if (!Object.hasOwn(VIEWS, to)) to = CUR && VIEWS[CUR] ? CUR : "home";
  const prev = VIEWS[CUR];
  if (prev && prev.leave && (to !== CUR || gate)) prev.leave();
  CUR = to;
  ARG = arg == null ? (same ? ARG : null) : arg;
  if (!gate && location.hash !== "#" + CUR) history.replaceState(null, "", "#" + CUR);
  document.documentElement.dataset.gate = gate;
  $("head").innerHTML = headerHtml();
  const main = $("main");
  if (gate) {
    lastGate = gate;
    show("rail", false); show("dock", false); show("pgHead", false);
    main.innerHTML = gate === "words" ? GATE.wordsHtml() : gate === "unlock" ? GATE.unlockHtml() : GATE.onboardingHtml();
    if (gate === "unlock") setTimeout(() => { const i = $("unlockPass"); if (i && !modalOpen()) i.focus(); }, 30);
    return;
  }
  lastGate = "";
  const v = VIEWS[CUR];
  $("rail").innerHTML = railHtml();
  $("dock").innerHTML = dockHtml();
  show("rail", true); show("dock", true); show("pgHead", true);
  document.documentElement.classList.remove("menu-open");
  $("pgTitle").textContent = v.title();
  $("pgSub").textContent = v.sub ? v.sub() : "";
  main.innerHTML = v.render(ARG);
  v.polled = Date.now();
  if (!same) { main.classList.remove("tab-in"); void main.offsetWidth; main.classList.add("tab-in"); window.scrollTo(0, 0); const sc = main.closest(".content"); if (sc) sc.scrollTop = 0; }
  if (v.after) Promise.resolve(v.after(ARG)).catch((e) => console.error(e));
}

/* After every look at the state: a lock or a new wallet changes the whole page; otherwise
   the section shown updates itself. */
export function onStateChanged() {
  const S = store.S;
  if (walletKey() !== lastWallet) {
    cancelModal();
    const previous = VIEWS[CUR];
    if (previous && previous.leave) previous.leave();
    Object.values(VIEWS).forEach((view) => { if (view.walletChanged) view.walletChanged(); });
    go(CUR);
    return;
  }
  const gate = gateNow();
  if (gate !== lastGate) { if (!modalOpen() || !gate) go(CUR); return; }
  if (gate) return;
  const chip = document.querySelector(".wchip b");
  if (chip && S.active && chip.textContent !== S.active.name) chip.textContent = S.active.name;
  const v = VIEWS[CUR], now = Date.now();
  if (v && v.poll && !modalOpen() && now - (v.polled || 0) >= (v.every || 0)) {
    v.polled = now;
    try { v.poll(); } catch (e) { console.error(e); }
  }
}

export async function applyLanguage(code) {
  await loadLanguage(code);
  go(CUR, true);
}

async function switcher() {
  let W;
  try { W = await api("/api/wallets"); } catch (e) { return toast(e.message, true); }
  store.W = W;
  const rows = W.wallets.map((w) => `<button type="button" class="sw-it${w.active ? " on" : ""}" data-action="pick-wallet" data-id="${esc(w.id)}">${icon(w.unlocked ? "unlock" : "lock")}<span class="swn"><b>${esc(w.name)}</b><small>${w.active ? TE("active") : w.unlocked ? TE("unlocked") : TE("locked")}</small></span><i>${w.balance ? gnr(w.balance.total) : "—"}</i></button>`).join("");
  const r = await ask({ title: T("Switch wallet"), icon: "wallets", ok: T("Manage wallets"), cancel: T("Close"), body: `<div class="sw-list">${rows}</div>` });
  if (r) go("wallets");
}

actions({
  go(el) { go(el.dataset.to); },
  menu(el) {
    const on = !document.documentElement.classList.contains("menu-open");
    document.documentElement.classList.toggle("menu-open", on);
    el.setAttribute("aria-expanded", String(on));
  },
  "open-tab"() { openInTab(); },
  theme() {
    const t = document.documentElement.getAttribute("data-theme") === "light" ? "dark" : "light";
    document.documentElement.setAttribute("data-theme", t);
    try { localStorage.setItem("gk-theme", t); } catch (e) {}
  },
  async "lock-now"() {
    try { await api("/api/lock", {}); } catch (e) { toast(e.message, true); }
    await refresh();
    go(CUR);
  },
  switcher() { switcher(); },
  async "pick-wallet"(el) {
    $("mCancel").click();
    if (el.classList.contains("on")) return;
    try { await useWallet(el.dataset.id); } catch (e) { return toast(e.message, true); }
    toast(T("Switched to “{name}”", { name: (store.S.active && store.S.active.name) || "" }));
    go(CUR);
  },
  "note-hide"() {
    setPref("noteHidden", true);
    const n = document.querySelector(".note-desk");
    if (n) n.remove();
  },
});

document.addEventListener("click", (e) => {
  if (document.documentElement.classList.contains("menu-open") && !e.target.closest("#rail") && !e.target.closest('[data-action="menu"]')) document.documentElement.classList.remove("menu-open");
});
addEventListener("hashchange", () => { const h = location.hash.slice(1); if (h && h.split("/")[0] !== CUR) go(h); });
