/* Before the wallet: the first wallet (new, restored from the 24 words, or a desktop backup
   file), its recovery phrase, and unlocking. */
import { T, TE, TH, TR } from "../i18n.js";
import { esc } from "../format.js";
import { $, actions, ask, takePass, toast, icon } from "../dom.js";
import { api } from "../api.js";
import { store, refresh, useWallet, invalidateWallet } from "../state.js";
import { surface, openInTab, desktopNote, go } from "../shell.js";

const G = { mode: "create", words: null, wordsFor: "", wordsId: "", check: null, adding: false };

const mark = () => `<div class="hero-mark"><img src="assets/genoryn-mark-dark.svg" alt="" class="mk-dark"><img src="assets/genoryn-mark-light.svg" alt="" class="mk-light"></div>`;
const meter = (id) => `<div class="pw-meter" data-for="${id}"><i><s></s></i><span></span></div>`;

export function isAdding() { return G.adding; }
export function startAdding() { G.adding = true; G.mode = "create"; }
function clearWords() {
  G.words = null; G.wordsFor = ""; G.wordsId = ""; G.check = null;
}
export function wordsPending() {
  // Another tab may have locked this wallet or selected a different one.
  // The owner can reveal the phrase again in Security using the wallet password.
  if (G.words && (!store.S.unlocked || store.S.active?.id !== G.wordsId)) clearWords();
  return !!G.words;
}

export function onboardingHtml() {
  const tab = surface() === "tab", first = !store.S.exists;
  const opt = (m, ic, head, sub) => `<button type="button" class="onb-opt${G.mode === m ? " on" : ""}" data-action="onb-mode" data-m="${m}" aria-pressed="${G.mode === m}"><span class="onb-ic">${icon(ic)}</span><span><b>${head}</b><em>${sub}</em></span></button>`;
  let form = "";
  if (G.mode === "create") {
    form = `<label for="newName">${TE("Wallet name")}</label><input id="newName" maxlength="40" value="${esc(first ? T("Main wallet") : T("Wallet {n}", { n: (store.S.wallet_count || 0) + 1 }))}" autocomplete="off">
      <label for="newPass">${TE("Choose a password for this wallet (12+ characters)")}</label><input id="newPass" type="password" autocomplete="new-password" data-input="pw-meter">${meter("newPass")}
      <label for="newPass2">${TE("Repeat the password")}</label><input id="newPass2" type="password" autocomplete="new-password" data-enter="onb-create">
      <button class="btn btn-primary wide" data-action="onb-create">${TE("Create new wallet")}</button>`;
  } else if (G.mode === "restore") {
    form = `<label for="newName">${TE("Wallet name")}</label><input id="newName" maxlength="40" value="${esc(first ? T("Main wallet") : T("Wallet {n}", { n: (store.S.wallet_count || 0) + 1 }))}" autocomplete="off">
      <label for="restoreWords">${TE("Recovery phrase: 24 words with their numbers (e.g. orbit-42). A phrase of 24 words without numbers (Genoryn Mainnet 1.0, other wallets) works too: type its words as they are. Positions you wrote next to the words (1, 2, 3 …) may stay.")}</label>
      <textarea id="restoreWords" spellcheck="false" autocomplete="off" autocapitalize="off"></textarea>
      <label for="newPass">${TE("Password")}</label><input id="newPass" type="password" autocomplete="new-password" data-input="pw-meter">${meter("newPass")}
      <label for="restoreBirthday">${TE("Scan from block (0 = full history)")}</label><input id="restoreBirthday" type="number" value="0" min="0">
      <button class="btn btn-primary wide" data-action="onb-restore">${TE("Restore")}</button>`;
  } else {
    form = tab ? `<p class="muted">${TE("A backup file made with the desktop wallet (Security, Backup file). It opens with the password it was saved with; here it gets a password of its own.")}</p>
      <label for="impFile">${TE("Backup file")}</label><input id="impFile" type="file" accept=".krypton,application/octet-stream">
      <label for="impPass">${TE("Password of the backup file")}</label><input id="impPass" type="password" autocomplete="off">
      <label for="newName">${TE("Wallet name")}</label><input id="newName" maxlength="40" value="${esc(first ? T("Main wallet") : T("Wallet {n}", { n: (store.S.wallet_count || 0) + 1 }))}" autocomplete="off">
      <label for="newPass">${TE("Password for this wallet (12+ characters)")}</label><input id="newPass" type="password" autocomplete="new-password" data-input="pw-meter">${meter("newPass")}
      <button class="btn btn-primary wide" data-action="onb-import">${TE("Import wallet")}</button>`
      : `<p class="muted">${TE("Choosing a file closes this small window in some browsers. Open the wallet in a tab to import a backup file.")}</p>
      <button class="btn btn-primary wide" data-action="open-tab" data-hash="#welcome/import">${icon("window")}${TE("Open in a tab")}</button>`;
  }
  return `<section class="gate">
    <div class="glass card gate-card">
      <div class="gate-head">${mark()}<div><h1>${first ? TE("Welcome") : TE("Add a wallet")}</h1><p class="muted">${TE("A quantum-resistant, private wallet. Your keys never leave this computer; balances are verified locally, no full node required.")}</p></div></div>
      <div class="onb-opts" role="group" aria-label="${TE("How to start")}">
        ${opt("create", "plus", TE("Create new wallet"), TE("New 24 words, made on this computer."))}
        ${opt("restore", "key", TE("Restore from recovery phrase"), TE("Your 24 words from any Genoryn wallet."))}
        ${opt("import", "download", TE("Import a backup file"), TE("A wallet file from the desktop wallet."))}
      </div>
      <div class="onb-form">${form}</div>
      ${first ? "" : `<button class="btn wide" data-action="onb-cancel">${TE("Cancel")}</button>`}
    </div>
    ${desktopNote()}
    <p class="gate-foot muted">${icon("lock")}${TE("Keys never leave this computer.")} ${TE("No account, no tracking: the extension talks only to the nodes and the Bitcoin server you choose.")}</p>
  </section>`;
}

export function wordsHtml() {
  const words = G.words.split(/\s+/);
  if (G.check) {
    return `<section class="gate"><div class="glass card gate-card">
      <h2>${icon("key")}${TE("Check your recovery phrase")}</h2>
      <p class="muted">${TE("Type these words from your paper, with their numbers, to be sure they are written down right.")}</p>
      ${G.check.map((i) => `<label for="ck${i}">${TE("Word {n}", { n: i + 1 })}</label><input id="ck${i}" class="mono" autocomplete="off" autocapitalize="off" spellcheck="false" data-enter="words-check">`).join("")}
      <div class="row-flex"><button class="btn btn-primary" data-action="words-check">${TE("Continue")}</button><button class="btn" data-action="words-back">${TE("Show the words again")}</button></div>
    </div></section>`;
  }
  return `<section class="gate"><div class="glass card gate-card">
    <h2>${icon("key")}${TE("Your recovery phrase")}<span class="muted"> · ${esc(G.wordsFor)}</span></h2>
    <p class="warn">${TH("Write these 24 words **with their numbers** on paper, in order, and keep them offline. Anyone with them controls your funds. They will not be shown again.")}</p>
    <div class="words" translate="no">${words.map((w, i) => `<div><span>${i + 1}</span>${esc(w)}</div>`).join("")}</div>
    <div class="never">${icon("security")}<p>${TH("**Never share these 24 words.** No one from Genoryn will ever ask for them: not support, not a website, not another extension. Whoever has them can take every coin.")}</p></div>
    <p class="hero-note">${TE("384 bits of entropy: a 192-bit margin even against quantum computers. A built-in checksum catches any wrong word or number when you restore.")}</p>
    <button class="btn btn-primary wide" data-action="words-done">${TE("I have written them down")}</button>
  </div></section>`;
}

export function unlockHtml() {
  const S = store.S, names = S.wallet_names || [], mins = lockNow();
  return `<section class="gate"><div class="glass card gate-card">
    <div class="gate-head">${mark()}<div><h1>${TE("Unlock {name}", { name: (S.active && S.active.name) || "" })}</h1><p class="muted">${TE("Genoryn Krypton Wallet")}</p></div></div>
    ${names.length > 1 ? `<label for="uSel">${TE("Wallet")}</label><select id="uSel" data-change="unlock-pick">${names.map((w) => `<option value="${esc(w.id)}"${w.id === (S.active || {}).id ? " selected" : ""}>${esc(w.name)}</option>`).join("")}</select>` : ""}
    <label for="unlockPass">${TE("Wallet password")}</label><input id="unlockPass" type="password" placeholder="${TE("Password of this wallet")}" autocomplete="current-password" data-enter="unlock">
    <button class="btn btn-primary wide" data-action="unlock" id="unlockBtn">${icon("unlock")}${TE("Unlock")}</button>
    <button class="btn wide" data-action="add-start">${TE("Add another wallet")}</button>
    <p class="hero-note">${TE("Every wallet has its own password. Once unlocked, a wallet stays open while you use it and locks itself after {time} without use. Closing the browser locks it too.", { time: lockLabel(mins) })}</p>
  </div>${surface() === "tab" ? desktopNote(true) : ""}</section>`;
}

export function lockLabel(m) {
  return m >= 60 ? (m === 60 ? T("1 hour") : T("{n} hours", { n: m / 60 })) : T("{n} minutes", { n: m });
}

/* Minutes without use after which unlocked wallets lock themselves, as the engine counts
   them (requests made on a timer do not count as use). */
export const LOCK_MINUTES = [5, 15, 60, 240];
export const lockNow = () => (LOCK_MINUTES.includes(Number(store.S.lock_minutes)) ? Number(store.S.lock_minutes) : 15);

let strengthT = null, strengthSeq = 0;
function paintMeter(id, r) {
  const m = document.querySelector(`.pw-meter[data-for="${id}"]`);
  if (!m) return;
  const pct = r ? Math.max(4, Math.min(100, (r.bits / 90) * 100)) : 0;
  m.querySelector("s").style.width = pct + "%";
  m.className = "pw-meter" + (r ? (r.ok ? (r.bits >= 80 ? " great" : " ok") : " weak") : "");
  m.querySelector("span").textContent = r ? TR(r.hint) || "" : "";
}
async function wordsCheckOrDone() {
  clearWords();
  await refresh();
  go("home");
}

/* Adding a wallet next to yours is confirmed with the open wallet's password: an added wallet
   could otherwise receive your payments. */
async function ownerPass() {
  if (!(store.S.wallet_count > 0)) return "";
  if (!(await ask({ pass: true, title: T("Add a wallet?"), icon: "wallet", ok: T("Continue"), body: `<p class="mtext">${TE("Confirm with the password of the wallet that is open now. A wallet added here can receive payments and mining rewards in place of yours, so only you may add one.")}</p>` }))) return null;
  return takePass();
}
async function afterAdd(r, name) {
  const switchNeeded = store.S.wallet_count > 0;
  G.adding = false;
  if (r.mnemonic) { G.words = r.mnemonic; G.wordsFor = name; G.wordsId = r.id; G.check = null; }
  else toast(T("Wallet “{name}” added", { name }));
  // Discard pre-creation state polls before checking which wallet may show the phrase.
  if (!switchNeeded) invalidateWallet();
  try { if (switchNeeded) await useWallet(r.id); }
  finally { await refresh(); go("home"); }
}
const busy = (b, on) => { if (b) { b.disabled = on; b.classList.toggle("busy", on); } };

actions({
  "onb-mode"(el) { G.mode = el.dataset.m; go(location.hash.slice(1) || "home", true); },
  "onb-cancel"() { G.adding = false; go("home"); },
  "add-start"() { G.adding = true; G.mode = "create"; go("welcome"); },
  "pw-meter"(el) {
    clearTimeout(strengthT);
    const v = el.value, id = el.id, my = ++strengthSeq;
    if (!v) return paintMeter(id, null);
    strengthT = setTimeout(async () => { try { const r = await api("/api/password/strength", { password: v }); if (my === strengthSeq) paintMeter(id, r); } catch (e) {} }, 180);
  },
  async "onb-create"(el) {
    const name = $("newName").value.trim() || T("Main wallet"), p = $("newPass").value;
    if (p.length < 12) return toast(T("Use at least 12 characters"), true);
    if (p !== $("newPass2").value) return toast(T("The two passwords do not match"), true);
    const owner_password = await ownerPass();
    if (owner_password == null) return;
    busy(el, true);
    try {
      const r = await api("/api/wallets/add", { name, password: p, owner_password });
      $("newPass").value = ""; $("newPass2").value = "";
      await afterAdd(r, name);
    } catch (e) { toast(e.message, true); } finally { busy(el, false); }
  },
  async "onb-restore"(el) {
    const name = $("newName").value.trim() || T("Main wallet"), words = $("restoreWords").value, p = $("newPass").value;
    if (!words.trim()) return toast(T("Enter your 24 words"), true);
    const owner_password = await ownerPass();
    if (owner_password == null) return;
    busy(el, true);
    try {
      const r = await api("/api/wallets/add", { name, password: p, mnemonic: words, birthday: Number($("restoreBirthday").value || 0), owner_password });
      $("restoreWords").value = ""; $("newPass").value = "";
      await afterAdd(r, name);
    } catch (e) { toast(e.message, true); } finally { busy(el, false); }
  },
  async "onb-import"(el) {
    const f = $("impFile").files && $("impFile").files[0], bp = $("impPass").value, name = $("newName").value.trim(), p = $("newPass").value;
    if (!f) return toast(T("Choose the backup file"), true);
    if (f.size > 64 * 1024 * 1024) return toast(T("This is not a Genoryn Krypton wallet file"), true);
    if (!bp) return toast(T("Enter the password of the backup file"), true);
    if (!name) return toast(T("Give the wallet a name"), true);
    if (p.length < 12) return toast(T("Use at least 12 characters"), true);
    const owner_password = await ownerPass();
    if (owner_password == null) return;
    busy(el, true);
    try {
      const r = await api("/api/wallets/import", { name, data: await f.text(), backup_password: bp, password: p, owner_password });
      $("impPass").value = ""; $("newPass").value = ""; $("impFile").value = "";
      await afterAdd(r, name);
    } catch (e) { toast(e.message, true); } finally { busy(el, false); }
  },
  "words-done"() {
    const n = G.words.split(/\s+/).length, pick = new Set();
    while (pick.size < 3) pick.add(Math.floor(Math.random() * n));
    G.check = [...pick].sort((a, b) => a - b);
    go("home", true);
    setTimeout(() => { const i = G.check && $("ck" + G.check[0]); if (i) i.focus(); }, 50);
  },
  "words-back"() { G.check = null; go("home", true); },
  async "words-check"() {
    if (!G.check || !G.words) return;
    const words = G.words.split(/\s+/);
    const norm = (s) => s.trim().toLowerCase().replace(/^\d+[.)]?\s+/, "");
    // The numeric suffix is part of each new recovery word.
    const bad = G.check.filter((i) => norm($("ck" + i).value) !== words[i].toLowerCase());
    if (bad.length) return toast(T("Word {n} does not match. Look at your paper again.", { n: bad[0] + 1 }), true);
    toast(T("Your recovery phrase is written down correctly."));
    await wordsCheckOrDone();
  },
  "unlock-pick"(el) { useWallet(el.value).then(() => go("home", true)).catch((e) => toast(e.message, true)); },
  async unlock() {
    const i = $("unlockPass"), b = $("unlockBtn");
    if (!i.value) return toast(T("Enter the password of this wallet"), true);
    busy(b, true);
    try {
      const r = await api("/api/unlock", { password: i.value });
      i.value = "";
      await refresh();
      go(location.hash.slice(1) || "home", true);
      if (r && r.weak_password) {
        ask({ title: T("Use a stronger password"), icon: "security", ok: T("Change it now"), cancel: T("Later"), body: `<p class="mtext">${TE("The password of {name} is easy to guess for a computer. Anyone who copies the wallet file could try passwords offline. A long passphrase of several random words makes that impossible.", { name: T("this wallet") })}</p>` }).then((g) => { if (g) go("security"); });
      }
    } catch (e) { toast(e.message, true); i.select(); } finally { busy(b, false); }
  },
  "open-tab"(el) { openInTab(el.dataset.hash); },
});

/* #welcome/import opens the import form directly (from the popup's "Open in a tab"). */
export function gateRoute(hash) {
  const m = /^welcome\/(create|restore|import)$/.exec(hash);
  if (m) { G.mode = m[1]; if (store.S.exists) G.adding = true; }
}
