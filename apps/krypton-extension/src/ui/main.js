/* Starts a page of the wallet (the popup and the full tab are the same page). */
import { loadLanguage, firstLanguage, T, TE } from "./i18n.js";
import { $, show, toast } from "./dom.js";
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
  { home, send, receive, history, contacts, exchange, quick, publish, swaps, trades, refunds, bitcoin, vaults, wallets, security, settings, about },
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

async function boot() {
  mountIcons();
  const [hi, prefs] = await Promise.all([hello(), loadPrefs()]);
  store.prefs = prefs || {};
  store.mock = !!(hi && hi.mock);
  store.version = (hi && hi.version) || chrome.runtime.getManifest().version;
  setSoundPrefs(store.prefs.sounds);
  await loadLanguage(store.prefs.lang || firstLanguage());
  if (store.mock) {
    const m = $("mockBar");
    m.textContent = T("Test build: a stand-in engine with made-up devnet data. Not a wallet, never use it for real coins.");
    show(m, true);
  }
  gate.gateRoute(location.hash.slice(1));
  keepAlive();
  try { await refresh(); } catch (e) {
    $("main").innerHTML = `<section class="gate"><div class="glass card gate-card"><h2>${TE("The wallet engine did not start")}</h2><p class="muted">${TE("Close this window and open the wallet again. If it keeps happening, reinstall the extension from genoryn.io.")}</p></div></section>`;
    show("boot", false); show("shell", true);
    return;
  }
  onState(listen);
  onState(onStateChanged);
  listen(store.S);
  show("boot", false);
  show("shell", true);
  go(location.hash.slice(1) || "home");
  setInterval(() => { if (!document.hidden) refresh(true).catch(() => {}); }, 4000);
  document.addEventListener("visibilitychange", () => { if (!document.hidden) refresh(true).catch(() => {}); });
}

boot().catch((e) => { console.error(e); toast(String(e && e.message || e), true); });
