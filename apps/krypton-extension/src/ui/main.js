/* Starts a page of the wallet (the popup and the full tab are the same page). */
import { PAYMENTS_ONLY } from "../distribution.js";
import { loadLanguage, firstLanguage, T } from "./i18n.js";
import { $, show } from "./dom.js";
import { hello, keepAlive, loadPrefs } from "./api.js";
import { store, refresh, onState } from "./state.js";
import { register, go, onStateChanged } from "./shell.js";
import { mountIcons } from "./icons.js";
import { setSoundPrefs, sound } from "./sounds.js";
import * as gate from "./views/gate.js";
import { home, send, receive, history, contacts } from "./views/wallet.js";
import { exchange, quick, publish, swaps, trades, refunds, bitcoin } from "./views/exchange.js";
import { vaults } from "./views/vaults.js";
import { wallets, security, settings, about } from "./views/manage.js";

register(
  { home, send, receive, history, contacts, ...(PAYMENTS_ONLY ? {} : { exchange, quick, publish, trades }), swaps, refunds, bitcoin, vaults, wallets, security, settings, about },
  { wordsPending: gate.wordsPending, isAdding: gate.isAdding, wordsHtml: gate.wordsHtml, unlockHtml: gate.unlockHtml, onboardingHtml: gate.onboardingHtml },
);

/* A payment that arrives while a page is open is heard once: what the page saw first counts
   as already known. */
let seen = null, seenWallet = null;
function listen(S) {
  const rows = (S.recent || []).filter((h) => h.kind === "in" || h.incoming);
  const wid = S.active && S.active.id;
  if (!S.unlocked || wid !== seenWallet) { seen = S.unlocked ? new Set(rows.map((h) => h.txid)) : null; seenWallet = S.unlocked ? wid : null; return; }
  if (!seen) { seen = new Set(rows.map((h) => h.txid)); return; }
  if (rows.some((h) => !seen.has(h.txid))) sound("received");
  rows.forEach((h) => seen.add(h.txid));
}

/* While the engine answers the first time, the branded loading screen says what is going on:
   nothing after a moment, then that it is still starting, then (or at once if it failed) a clear
   message and Retry. The first question is asked again on its own meanwhile (api.js). */
let bootTimers = [];
function bootSay(msg, failed) {
  const m = $("bootMsg"), b = $("bootRetry");
  if (!m) return;
  m.textContent = msg;
  show(m, !!msg);
  show(b, !!failed);
  if (failed) $("boot").setAttribute("data-boot-failed", "");
}
function bootWatch() {
  bootTimers.push(setTimeout(() => bootSay(T("Opening the wallet…")), 1200));
  bootTimers.push(setTimeout(() => bootSay(T("The wallet engine is busy (a key derivation or a sync step takes a few seconds). It answers in a moment.")), 5000));
  bootTimers.push(setTimeout(() => bootSay(T("The wallet engine does not answer yet. It keeps trying; you can also try again."), true), 20000));
}
async function firstState() {
  for (let i = 0; ; i++) {
    try { return await refresh(); } catch (e) {
      if (!e.engine || i >= 2) throw e;
    }
  }
}

async function boot() {
  mountIcons();
  $("bootRetry").addEventListener("click", () => location.reload());
  // The first question goes out now, while the page's own settings load.
  const first = firstState();
  first.catch(() => {});
  const [hi, prefs] = await Promise.all([hello(), loadPrefs()]);
  store.prefs = prefs || {};
  store.mock = !!(hi && hi.mock);
  store.version = (hi && hi.version) || chrome.runtime.getManifest().version;
  setSoundPrefs(store.prefs.sounds);
  await loadLanguage(store.prefs.lang || firstLanguage());
  $("bootRetry").textContent = T("Try again");
  bootWatch();
  if (store.mock) {
    const m = $("mockBar");
    m.textContent = T("Test build: a stand-in engine with made-up devnet data. Not a wallet, never use it for real coins.");
    show(m, true);
  }
  gate.gateRoute(location.hash.slice(1));
  try { await first; } catch (e) {
    bootTimers.forEach(clearTimeout);
    bootSay(T("The wallet engine did not start: {reason}", { reason: e.message }), true);
    console.warn("first state:", e.message);
    return;
  }
  bootTimers.forEach(clearTimeout);
  // Background work starts once the first view is there (see background.js).
  keepAlive();
  onState(listen);
  onState(onStateChanged);
  listen(store.S);
  show("boot", false);
  show("shell", true);
  go(location.hash.slice(1) || "home");
  setInterval(() => { if (!document.hidden) refresh(true).catch(() => {}); }, 4000);
  document.addEventListener("visibilitychange", () => { if (!document.hidden) refresh(true).catch(() => {}); });
}

boot().catch((e) => { console.warn(e); bootTimers.forEach(clearTimeout); bootSay(T("The wallet did not open: {reason}", { reason: String(e && e.message || e) }), true); });
