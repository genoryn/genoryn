/* Wallets, Security, Settings and About. */
import { T, TE, TH, LANGS, LANG_NAMES, getLang } from "../i18n.js";
import { esc, gnr, midAddr, maskUrl, URL_MASK } from "../format.js";
import { $, actions, ask, takePass, toast, icon, coin, put, download, show } from "../dom.js";
import { api } from "../api.js";
import { store, refresh, loadWallets, setPref, useWallet } from "../state.js";
import { go, current, desktopNote, privacyNote, applyLanguage, surface, openInTab } from "../shell.js";
import { SOUNDS, sound, setSoundPrefs, soundPrefs } from "../sounds.js";
import { startAdding, lockLabel, lockNow, LOCK_MINUTES, gateRoute } from "./gate.js";
import { checkUrl, originPattern, DEFAULT_ORIGINS } from "../../host.js";

/* ---- Wallets ---- */
const WV = { unlocking: null };
function walletRows() {
  const W = store.W;
  if (!W) return `<p class="muted">${TE("Loading…")}</p>`;
  return W.wallets.map((w) => {
    const id = esc(w.id), b = w.balance, unl = WV.unlocking === w.id;
    return `<div class="wrow${w.active ? " active" : ""}${w.unlocked ? " open" : ""}" role="listitem">
      ${icon(w.unlocked ? "unlock" : "lock")}
      <div class="wn"><b>${esc(w.name)}${w.active ? ' <span class="pill">' + TE("active") + "</span>" : ""}</b><span class="mono">${w.short ? esc(midAddr(w.short, 14, 8)) : TE("address appears after the first unlock")}</span></div>
      <div class="wb">${b ? gnr(b.total) + " <small>GNR" + (w.balance_is_last_known ? " · " + TE("last known") : "") + "</small>" : "<small>" + TE("hidden while locked") + "</small>"}</div>
      <div class="wa">${unl ? `<input type="password" id="wpw" placeholder="${TE("Password of “{name}”", { name: w.name })}" autocomplete="current-password" data-enter="w-unlock" data-id="${id}"><button class="btn btn-primary" data-action="w-unlock" data-id="${id}">${TE("Unlock")}</button>`
        : (w.unlocked ? `<button class="btn" data-action="w-lock" data-id="${id}">${TE("Lock")}</button>` : `<button class="btn btn-primary" data-action="w-unlock-ask" data-id="${id}">${TE("Unlock")}</button>`)}
        ${w.active ? "" : `<button class="btn" data-action="w-use" data-id="${id}">${TE("Use")}</button>`}
        <button class="btn" data-action="w-rename" data-id="${id}">${TE("Rename")}</button>
        <button class="btn btn-danger-soft" data-action="w-remove" data-id="${id}">${TE("Delete")}</button></div></div>`;
  }).join("") || `<div class="wempty empty">${icon("wallets")}${TE("No wallets yet.")}</div>`;
}
export const wallets = {
  icon: "wallets",
  title: () => T("Wallets"),
  sub: () => T("Every wallet of this browser, each with its own 24 words and password."),
  render() {
    const t = (store.W && store.W.total) || {};
    return `<section class="glass card">
      <div class="allw-sum" id="wSum"><div><em>${TE("Total")}</em><b>${gnr(t.total)}</b></div><div><em>${TE("Spendable")}</em><b>${gnr(t.spendable)}</b></div><div><em>${TE("Wallets")}</em><b>${(store.W && store.W.wallets.length) || 0}</b></div></div>
      <div class="toolbar"><button class="btn btn-primary" data-action="w-add">${icon("plus")}${TE("Add wallet")}</button><button class="btn" data-action="w-lock-all">${icon("lock")}${TE("Lock all")}</button></div>
      <div class="wrows" id="wList" role="list">${walletRows()}</div>
      <p class="hero-note">${TE("Locked wallets count with their last known balance. Each wallet asks for its own password again after the automatic lock.")}</p>
    </section>`;
  },
  async after() { await loadWallets(); if (current() === "wallets") { const root = $("main"); root.innerHTML = this.render(); } },
};

/* ---- Security ---- */
let REVEAL_T = 0, revealGeneration = 0;
const wOpts = () => ((store.W && store.W.wallets) || (store.S.wallet_names || [])).map((w) => `<option value="${esc(w.id)}"${w.id === (store.S.active || {}).id ? " selected" : ""}>${esc(w.name)}</option>`).join("");
const meter = (id) => `<div class="pw-meter" data-for="${id}"><i><s></s></i><span></span></div>`;
export const security = {
  icon: "security",
  title: () => T("Security"),
  sub: () => T("Passwords and locks of your wallets."),
  render() {
    const m = lockNow();
    const lk = (v) => `<button type="button" data-action="lock-time" data-m="${v}" class="${m === v ? "on" : ""}" aria-pressed="${m === v}">${esc(lockLabel(v))}</button>`;
    return `<section class="glass card"><h2>${icon("lock")}${TE("Automatic lock")}</h2>
      <div class="seg" role="group" aria-label="${TE("Automatic lock")}">${LOCK_MINUTES.map(lk).join("")}</div>
      <p class="muted">${TE("Unlocked wallets lock themselves after {time} without use.", { time: lockLabel(m) })} ${TE("Closing the browser, or Chrome stopping the extension in the background, locks them at once.")}</p></section>
    <section class="glass card"><h2>${icon("key")}${TE("Recovery phrase")}</h2>
      <p class="warn">${TH("**Never share your 24 words.** No one from Genoryn will ever ask for them: not support, not a website, not another extension. Whoever has them can take every coin.")}</p>
      <label for="revSel">${TE("Wallet")}</label><select id="revSel" data-change="reveal-hide">${wOpts()}</select>
      <label for="revPass">${TE("Wallet password")}</label><input id="revPass" type="password" autocomplete="current-password" data-enter="reveal">
      <div class="row-flex"><button class="btn btn-primary" data-action="reveal">${TE("Show the 24 words")}</button><button class="btn hidden" id="revHide" data-action="reveal-hide">${TE("Hide")}</button></div>
      <p class="muted hidden" id="revFor"></p><div id="revWords" class="words" translate="no"></div></section>
    <section class="glass card"><h2>${icon("download")}${TE("Backup file")}</h2>
      <p class="muted">${TE("One wallet's file, encrypted again under a password you choose. It opens in this extension and in the desktop wallet.")}</p>
      <label for="bakSel">${TE("Wallet")}</label><select id="bakSel">${wOpts()}</select>
      <label for="bakPass">${TE("Wallet password")}</label><input id="bakPass" type="password" autocomplete="current-password">
      <label for="bakNew">${TE("Password of the backup file (12+ characters)")}</label><input id="bakNew" type="password" autocomplete="new-password" data-input="pw-meter">${meter("bakNew")}
      <label for="bakNew2">${TE("Repeat the password")}</label><input id="bakNew2" type="password" autocomplete="new-password">
      <div class="row-flex"><button class="btn btn-primary" data-action="bak-export">${TE("Save backup file")}</button><button class="btn" data-action="bak-import">${TE("Import a backup file")}</button></div></section>
    <section class="glass card"><h2>${icon("security")}${TE("Change password")}</h2>
      <label for="cpOld">${TE("Current password")}</label><input id="cpOld" type="password" autocomplete="current-password">
      <label for="cpNew">${TE("New password")}</label><input id="cpNew" type="password" autocomplete="new-password" data-input="pw-meter">${meter("cpNew")}
      <label for="cpNew2">${TE("Repeat the new password")}</label><input id="cpNew2" type="password" autocomplete="new-password">
      <button class="btn btn-primary" data-action="change-pass" id="cpBtn">${TE("Change password")}</button></section>`;
  },
  after() { if (!store.W) loadWallets(); },
  leave() { revealHide(); },
};
function revealHide() {
  revealGeneration++;
  clearTimeout(REVEAL_T);
  const words = $("revWords"), pass = $("revPass"), label = $("revFor");
  if (words) words.replaceChildren();
  if (pass) pass.value = "";
  if (label) label.textContent = "";
  show("revFor", false); show("revHide", false);
}

/* ---- Settings ---- */
import { PAYMENTS_ONLY } from "../../distribution.js";
export const settings = {
  icon: "settings",
  title: () => T("Settings"),
  sub: () => T("Language, display and how this wallet connects."),
  render() {
    const p = store.prefs, sp = soundPrefs(), nodes = ((store.S.settings && store.S.settings.nodes) || []).join("\n");
    const cur = p.currency || "usd", theme = document.documentElement.getAttribute("data-theme");
    const seg = (a, v, on, l) => `<button type="button" data-action="${a}" data-v="${v}" class="${on ? "on" : ""}" aria-pressed="${on}">${l}</button>`;
    const sname = { received: T("Payment received"), sent: T("Payment sent"), swap: T("Swap or purchase done"), vault: T("Vault opened"), error: T("Error") };
    return `<section class="glass card"><h2>${icon("globe")}${TE("Language and display")}</h2>
      <label for="langSel">${TE("Language")}</label><select id="langSel" data-change="set-lang">${LANGS.map((l) => `<option value="${l}"${l === getLang() ? " selected" : ""}>${esc(LANG_NAMES[l])}</option>`).join("")}</select>
      <label>${TE("Theme")}</label><div class="seg" role="group" aria-label="${TE("Theme")}">${seg("set-theme", "dark", theme !== "light", TE("Dark"))}${seg("set-theme", "light", theme === "light", TE("Light"))}</div>
      <label>${TE("Show the value in")}</label><div class="seg" role="group" aria-label="${TE("Show the value in")}">${seg("set-cur", "usd", cur === "usd", TE("US dollars"))}${seg("set-cur", "btc", cur === "btc", TE("Bitcoin"))}${seg("set-cur", "none", cur === "none", TE("Hide"))}</div>
      <p class="hero-note">${TE("Values come from the offer board's market price: what people pay each other in atomic swaps.")}</p></section>
    <section class="glass card"><h2>${icon("sound")}${TE("Sounds")}</h2>
      <label class="mcheck"><input type="checkbox" id="sndOn" data-change="snd-on"${sp.on ? " checked" : ""}> ${TE("Play sounds")}</label>
      <div class="snd-list${sp.on ? "" : " off"}" id="sndList">${SOUNDS.map((s) => `<div class="snd-row"><label class="mcheck"><input type="checkbox" data-change="snd-one" data-s="${s}"${sp[s] !== false ? " checked" : ""}> ${esc(sname[s])}</label><button type="button" class="btn btn-sm" data-action="snd-play" data-s="${s}" aria-label="${TE("Play")}">▶</button></div>`).join("")}</div></section>
    <section class="glass card"><h2>${icon("globe")}${TE("Nodes")}</h2>
      <p class="muted">${TE("The nodes this wallet reads the chain from, one per line. It checks what they send (proof of work, then every block against it), so a node can hide payments for a while but cannot invent any.")}</p>
      <textarea id="nodes" class="mono" rows="3" spellcheck="false" autocomplete="off">${esc(nodes)}</textarea>
      <button class="btn btn-primary" data-action="save-nodes">${TE("Save")}</button></section>
    ${PAYMENTS_ONLY ? `<details class="glass card"><summary>${TE("Swaps")} · ${TE("Vaults")} · BTC</summary>
      <div class="row-flex">
        <button class="btn" data-action="go" data-to="swaps">${TE("Your swaps")}</button>
        <button class="btn" data-action="go" data-to="refunds">${TE("Refunds")}</button>
        <button class="btn" data-action="go" data-to="bitcoin">${TE("Bitcoin balance")}</button>
        <button class="btn" data-action="go" data-to="vaults">${TE("Vaults")}</button>
      </div></details>` : ""}
    <section class="glass card"><h2>${coin("btc", "coin-h")}${TE("Bitcoin connection")}</h2>
      <p class="muted">${TE("An Esplora server (the API of mempool.space and blockstream.info, or your own) for the Bitcoin balance and swaps.")}</p>
      <input id="esplora" class="mono" spellcheck="false" autocomplete="off" placeholder="https://mempool.space/api">
      <button class="btn btn-primary" data-action="save-esplora">${TE("Save")}</button>
      <p class="hero-note">${TE("A server the extension has not used before is asked for once: the browser shows a request to let the extension reach it.")}</p></section>
    ${privacyNote()}${desktopNote(true)}`;
  },
  async after() {
    try { const r = await api("/api/swaps"); if ($("esplora") && document.activeElement !== $("esplora")) showBtcBackend(r.btc_backend); } catch (e) {}
  },
};

/* The Bitcoin connection as shown: a node's password is never put on the screen. */
const BTC_SHOWN = { text: "" };
function showBtcBackend(b) {
  BTC_SHOWN.text = maskUrl(b).replace(/^esplora:/, "");
  const e = $("esplora");
  if (e) e.value = BTC_SHOWN.text;
}

/* The origins of `urls` the extension may not reach yet (throws on an address it can never use). */
async function missing(urls) {
  const want = [];
  for (const raw of urls) {
    let u;
    try { u = checkUrl(raw); } catch (e) { throw new Error(T("not a node address: {url}", { url: raw })); }
    if (!DEFAULT_ORIGINS.includes(u.origin)) want.push(originPattern(u));
  }
  return want.length && !(await chrome.permissions.contains({ origins: want })) ? want : [];
}
/* Asks the browser for `want`. It needs a click just before: called right after the password
   dialog's OK; if the browser no longer counts that click, the user is asked to click once more. */
async function grant(want) {
  if (!want.length) return true;
  try { return await chrome.permissions.request({ origins: want }); } catch (e) {}
  if (!(await ask({ title: T("Allow the extension to reach this server?"), icon: "globe", ok: T("Continue"), body: `<p class="mtext">${TE("The browser asks you next whether the extension may reach:")}</p><p class="mtext mono">${esc(want.join(" "))}</p>` }))) return false;
  try { return await chrome.permissions.request({ origins: want }); } catch (e) { return false; }
}
/* Saves a new source: the password first (cancelled: the browser is not asked), then the
   browser's permission for a new server, then `save(password)`. Nothing is saved without the
   permission, and a permission given for a save the engine refused is taken back. */
async function saveSource(title, want, save) {
  const ok = await ask({ pass: true, title, icon: "globe", ok: T("Save"), body: `<p class="mtext">${TE("What this source reports decides which payments the wallet sees. Use only sources you trust.")}</p>` });
  const password = takePass();
  if (!ok) return null;
  if (!(await grant(want))) { toast(T("The browser did not allow the extension to reach this server."), true); return null; }
  try { return await save(password); } catch (e) {
    if (want.length) { try { await chrome.permissions.remove({ origins: want }); } catch (x) {} }
    toast(e.message, true);
    return null;
  }
}

/* ---- About ---- */
export const about = {
  icon: "about",
  title: () => T("About"),
  sub: () => T("Version, open source and how to check this extension."),
  render() {
    const a = (href, ic, label) => `<a class="btn" href="${href}" target="_blank" rel="noopener noreferrer">${icon(ic)}${label}</a>`;
    return `<section class="glass card"><div class="about-mark"><img src="assets/genoryn-mark-dark.svg" alt="" class="mk-dark"><img src="assets/genoryn-mark-light.svg" alt="" class="mk-light"><div><b>Genoryn Krypton Wallet</b><span>${TE("Browser extension")} · ${TE("version {v}", { v: store.version })}${store.S.network ? " · " + esc(store.S.network) : ""}</span></div></div>
      <p class="muted">${PAYMENTS_ONLY ? TE("Send") + " · " + TE("Receive") + " · " + TE("History") + ". " + TE("Keys never leave this computer.") : TE("A quantum-resistant, private wallet for GNR in your browser: shielded payments with zk-STARK proofs, vaults, and atomic swaps with bitcoin. Your keys and your 24 words stay inside this extension, encrypted with your password.")}</p>
      <div class="links">${a("https://github.com/genoryn/genoryn", "code", TE("Source code"))}${a("https://genoryn.io/", "globe", TE("Website"))}${a("https://genoryn.io/docs", "docs", TE("Docs"))}${a("https://genoryn.io/audits", "security", TE("Audits"))}</div></section>
    <section class="glass card"><h2>${icon("docs")}${TE("Wallet guide")}</h2>
      <dl class="how-to">
        <dt>${icon("download")}${TE("Receive")}</dt><dd>${TE("Share only your GNR address or QR code. Keep your 24 words offline.")}</dd>
        <dt>${icon("send")}${TE("Send")}</dt><dd>${TE("Check the full address, network, amount and fee before confirming.")}</dd>
        <dt>${icon("history")}${TE("History")}</dt><dd>${TE("Open a payment to check confirmations and available proofs.")}</dd>
        <dt>${icon("security")}${TE("Security")}</dt><dd>${TE("Never send money or files in chat. Never share your password or recovery phrase.")}</dd>
      </dl>
      <div class="links">
        ${a("https://genoryn.org/", "globe", "Genoryn Hub")}
        ${a("https://genoryn.app/", "download", "Genoryn Apps")}
        ${a("https://genoryn.community/", "contacts", "Genoryn Community")}
        ${a("https://genoryn.chat/", "send", "Genoryn Chat")}
        ${a("https://genoryn.live/", "chart", "Genoryn Live")}
      </div>
    </section>
    <section class="glass card"><h2>${icon("security")}${TE("Check this extension")}</h2>
      <p class="muted">${TE("It is open source and has no remote code: everything it runs is in the package you installed. Each release lists the SHA-256 of genoryn-extension-{v}.zip in SHA256SUMS, signed with the project's post-quantum key. Compare it with your file before you load it unpacked, and install only from genoryn.io or the Chrome Web Store.", { v: store.version })}</p>
      <a class="btn" href="https://genoryn.io/download" target="_blank" rel="noopener noreferrer">${icon("download")}genoryn.io/download</a></section>
    ${privacyNote()}${desktopNote(true)}`;
  },
};

actions({
  "w-add"() { startAdding(); go("welcome"); },
  async "w-lock-all"() {
    if (!(await ask({ title: T("Lock all wallets?"), icon: "lock", ok: T("Lock all"), body: '<p class="mtext">' + TE("Each wallet asks for its own password again.") + "</p>" }))) return;
    try { await api("/api/wallets/lock-all", {}); } catch (e) { toast(e.message, true); }
    await refresh(); go("home");
  },
  "w-unlock-ask"(el) { WV.unlocking = el.dataset.id; put("wList", walletRows()); setTimeout(() => $("wpw") && $("wpw").focus(), 0); },
  async "w-unlock"(el) {
    const i = $("wpw");
    try {
      await api("/api/wallets/unlock", { id: el.dataset.id, password: i ? i.value : "" });
      if (i) i.value = "";
      WV.unlocking = null;
      toast(T("Unlocked"));
    } catch (e) { toast(e.message, true); }
    await loadWallets(); put("wList", walletRows()); refresh();
  },
  async "w-lock"(el) { try { await api("/api/wallets/lock", { id: el.dataset.id }); } catch (e) { toast(e.message, true); } await loadWallets(); await refresh(); if (store.S.unlocked) put("wList", walletRows()); else go("home"); },
  async "w-use"(el) {
    try { await useWallet(el.dataset.id); } catch (e) { return toast(e.message, true); }
    await loadWallets();
    const w = store.W && store.W.wallets.find((x) => x.id === el.dataset.id);
    toast(T("Switched to “{name}”", { name: w ? w.name : "" }));
    if (store.S.unlocked) put("wList", walletRows()); else go("home");
  },
  async "w-rename"(el) {
    const w = store.W.wallets.find((x) => x.id === el.dataset.id);
    const n = await ask({ title: T("Rename wallet"), icon: "wallet", ok: T("Save"), input: { value: w ? w.name : "", max: 40, placeholder: T("Wallet name") } });
    if (n == null || !String(n).trim()) return;
    try { await api("/api/wallets/rename", { id: el.dataset.id, name: n.trim() }); } catch (e) { toast(e.message, true); }
    await loadWallets(); put("wList", walletRows()); refresh();
  },
  async "w-remove"(el) {
    const w = store.W.wallets.find((x) => x.id === el.dataset.id) || {}, bal = w.balance ? Number(w.balance.total || 0) : null;
    if (!(await ask({ title: T("Delete “{name}” from this computer?", { name: w.name }), icon: "lock", ok: T("Delete wallet"), danger: true, pass: true,
      body: `<div class="rm-sum">${coin("gnr", "rm-coin")}<div><b>${bal == null ? TE("Balance not known yet") : gnr(bal) + " GNR"}</b><span>${bal == null ? TE("Unlock it once to see its balance.") : w.balance_is_last_known ? TE("last known balance") : TE("balance now")}</span></div></div>
      <p class="mtext">${TE("Its coins stay on the chain. Only its 24 words bring them back on this or any other computer: without them, deleting it loses the coins for good.")}</p>
      <div class="rm-modes"><label class="mcheck"><input type="radio" name="rmMode" id="rmKeep" checked> <span><b>${TE("Remove and keep an encrypted copy")}</b> ${TE("The wallet's encrypted file stays in this browser's storage. Recommended.")}</span></label>
      <label class="mcheck"><input type="radio" name="rmMode"> <span><b>${TE("Delete permanently")}</b> ${TE("The file and every earlier removed copy of it are deleted from this browser.")}</span></label></div>
      <label class="mcheck"><input type="checkbox" id="rmWords"> ${TE("I have this wallet's 24 words written down")}</label>
      <p class="mtext muted">${TE("A wallet with a swap in progress or an offer on the board cannot be deleted until they are finished: only it can take its coins back from them.")}</p>` }))) { takePass(); return; }
    const pw = takePass(), words = $("rmWords") && $("rmWords").checked, permanent = !($("rmKeep") && $("rmKeep").checked);
    if (!words) return toast(T("Write down this wallet's 24 words first, then tick the box"), true);
    if (!pw) return toast(T("Enter this wallet's password"), true);
    try { await api("/api/wallets/remove", { id: w.id, password: pw, permanent }); toast(permanent ? T("“{name}” deleted permanently", { name: w.name }) : T("“{name}” removed; an encrypted copy stays in this browser", { name: w.name })); } catch (e) { toast(e.message, true); }
    await loadWallets(); await refresh();
    if (store.S.exists && store.S.unlocked) put("wList", walletRows()); else go("home");
  },
  async reveal() {
    const selector = $("revSel"), id = selector.value, pw = $("revPass").value;
    if (!pw) return toast(T("Enter the password of this wallet"), true);
    revealHide();
    const generation = revealGeneration;
    try {
      const r = await api("/api/wallets/reveal", { id, password: pw });
      if (generation !== revealGeneration || selector !== $("revSel") || selector.value !== id) return;
      $("revWords").innerHTML = r.mnemonic.split(/\s+/).map((w, i) => `<div><span>${i + 1}</span>${esc(w)}</div>`).join("");
      const opt = $("revSel").selectedOptions[0];
      $("revFor").textContent = T("The 24 words of “{name}”, and of no other wallet.", { name: opt ? opt.textContent : "" }) + " " + T("They hide again in a minute.");
      show("revFor", true); show("revHide", true);
      clearTimeout(REVEAL_T); REVEAL_T = setTimeout(revealHide, 60000);
    } catch (e) { toast(e.message, true); }
  },
  "reveal-hide"() { revealHide(); },
  async "bak-export"(el) {
    const id = $("bakSel").value, pw = $("bakPass").value, n1 = $("bakNew").value, n2 = $("bakNew2").value;
    if (!pw) return toast(T("Enter the password of this wallet"), true);
    if (n1.length < 12) return toast(T("Use at least 12 characters"), true);
    if (n1 !== n2) return toast(T("The new passwords do not match"), true);
    el.disabled = true;
    try {
      const r = await api("/api/wallets/export", { id, password: pw, backup_password: n1 });
      ["bakPass", "bakNew", "bakNew2"].forEach((i) => { $(i).value = ""; });
      download(r.name, r.data);
      toast(T("Backup saved: {file}", { file: r.name }));
    } catch (e) { toast(e.message, true); } finally { el.disabled = false; }
  },
  "bak-import"() { if (surface() === "popup") return openInTab("#welcome/import"); gateRoute("welcome/import"); go("home"); },
  async "change-pass"(el) {
    const id = (store.S.active || {}).id, o = $("cpOld").value, n = $("cpNew").value, n2 = $("cpNew2").value;
    if (!o || !n) return toast(T("Enter the current and the new password"), true);
    if (n !== n2) return toast(T("The new passwords do not match"), true);
    el.disabled = true; el.textContent = T("Re-encrypting…");
    try {
      await api("/api/wallets/password", { id, old: o, new: n });
      ["cpOld", "cpNew", "cpNew2"].forEach((i) => { $(i).value = ""; });
      ask({ title: T("Password changed"), icon: "lock", ok: T("OK"), hideCancel: true, body: '<p class="mtext">' + TE("The wallet file is now encrypted with the new password; the old one no longer opens it. Older copies of the file (backups) still open with the old password, so replace them too.") + "</p>" });
    } catch (e) { toast(e.message, true); }
    el.disabled = false; el.textContent = T("Change password");
  },
  async "lock-time"(el) {
    const m = Number(el.dataset.m), cur = lockNow();
    if (m === cur || !LOCK_MINUTES.includes(m)) return;
    let password = "";
    if (m > cur) {
      const ok = await ask({ pass: true, icon: "lock", title: T("Keep wallets open for {time}?", { time: lockLabel(m) }), ok: T("Confirm"), body: `<p class="mtext">${TE("An unlocked wallet can spend without its password. The longer it stays open, the longer anyone at this computer could use it.")}</p>` });
      password = takePass();
      if (!ok) return;
    }
    try { await api("/api/auto-lock", m > cur ? { minutes: m, password } : { minutes: m }); await refresh(); toast(T("Wallets now lock themselves after {time}.", { time: lockLabel(m) })); go("security", true); } catch (e) { toast(e.message, true); }
  },
  async "set-lang"(el) { setPref("lang", el.value); await applyLanguage(el.value); },
  "set-theme"(el) {
    const t = el.dataset.v;
    document.documentElement.setAttribute("data-theme", t);
    try { localStorage.setItem("gk-theme", t); } catch (e) {}
    go("settings", true);
  },
  "set-cur"(el) { setPref("currency", el.dataset.v); go("settings", true); },
  "snd-on"(el) { const p = Object.assign(soundPrefs(), { on: el.checked }); setSoundPrefs(p); setPref("sounds", p); $("sndList").classList.toggle("off", !el.checked); },
  "snd-one"(el) { const p = soundPrefs(); p[el.dataset.s] = el.checked; setSoundPrefs(p); setPref("sounds", p); if (el.checked) sound(el.dataset.s, true); },
  "snd-play"(el) { sound(el.dataset.s, true); },
  async "save-nodes"() {
    const nodes = $("nodes").value.split("\n").map((s) => s.trim()).filter(Boolean), cur = (store.S.settings && store.S.settings.nodes) || [];
    if (!nodes.length) return toast(T("name at least one node"), true);
    if (nodes.join("\n") === cur.join("\n")) return toast(T("Saved"));
    let want;
    try { want = await missing(nodes); } catch (e) { return toast(e.message, true); }
    const r = await saveSource(T("Change the nodes this wallet reads from?"), want, (password) => api("/api/settings", { mode: "light", nodes, password }));
    if (!r) return;
    await refresh(); toast(T("Saved"));
  },
  async "save-esplora"() {
    const typed = $("esplora").value.trim();
    if (typed === BTC_SHOWN.text) return toast(T("Saved"));
    // The engine names its Bitcoin connection "esplora:<url>" (or "rpc:<url>" for a node of this computer).
    const backend = !typed || /^(esplora|rpc):/.test(typed) ? typed : "esplora:" + typed;
    let want = [];
    if (backend) {
      let reach;
      try {
        const u = new URL(backend.replace(/^(esplora|rpc):/, ""));
        if (decodeURIComponent(u.password) === URL_MASK) return toast(T("Type the password of the Bitcoin node again: it is never shown here."), true);
        u.username = ""; u.password = ""; reach = u.href;
      } catch (e) { return toast(T("use esplora:https://… or a node on this computer (rpc:http://user:pass@127.0.0.1:8332)"), true); }
      try { want = await missing([reach]); } catch (e) { return toast(e.message, true); }
    }
    const r = await saveSource(T("Change where the wallet reads Bitcoin from?"), want, (password) => api("/api/swap/settings", { backend, password }));
    if (!r) return;
    store.BTC = null;
    showBtcBackend(r.btc_backend);
    toast(T("Saved"));
  },
});
