/* Page helpers. The extension's pages run no inline script and no inline handlers (the CSP
   forbids both): every button names an action in data-action, and one listener per event
   kind on the document finds it. */
import { T, TE } from "./i18n.js";
import { esc } from "./format.js";
import { sound } from "./sounds.js";

export const $ = (id) => document.getElementById(id);
export const show = (el, on = true) => { if (typeof el === "string") el = $(el); if (el) el.classList.toggle("hidden", !on); };

const ACTIONS = Object.create(null);
/* actions({name(el, event) {...}}): buttons with data-action="name" run it on click; fields with
   data-input / data-change / data-enter run theirs on input / change / the Enter key. */
export function actions(map) { Object.assign(ACTIONS, map); }

function run(name, el, e) {
  const f = ACTIONS[name];
  if (!f) { console.warn("no action", name); return; }
  Promise.resolve().then(() => f(el, e)).catch((err) => toast(err && err.message ? err.message : String(err), true));
}

document.addEventListener("click", (e) => {
  const el = e.target.closest("[data-action]");
  if (!el || el.disabled || el.getAttribute("aria-disabled") === "true") return;
  if (el.tagName === "A" && !el.dataset.href) e.preventDefault();
  run(el.dataset.action, el, e);
});
document.addEventListener("input", (e) => { const el = e.target.closest("[data-input]"); if (el) run(el.dataset.input, el, e); });
document.addEventListener("change", (e) => { const el = e.target.closest("[data-change]"); if (el) run(el.dataset.change, el, e); });
document.addEventListener("keydown", (e) => {
  if (e.key !== "Enter" || e.isComposing) return;
  const el = e.target.closest("[data-enter]");
  if (el && el.tagName !== "TEXTAREA") { e.preventDefault(); run(el.dataset.enter, el, e); }
});

let toastT = null;
export function toast(m, bad) {
  const t = $("toast");
  if (!t) return;
  t.textContent = m;
  t.className = "toast float" + (bad ? " bad" : "");
  t.setAttribute("role", bad ? "alert" : "status");
  clearTimeout(toastT);
  toastT = setTimeout(() => t.classList.add("hidden"), bad ? 8000 : 5000);
  if (bad) sound("error");
}

/* The in-page dialog (no confirm/prompt). Resolves to the input's value (or true) on OK, null
   on cancel. `body` is trusted HTML built by the caller with escaped values. */
let modalDone = null, modalBack = null;
export function ask({ title, body = "", ok = T("OK"), cancel = T("Cancel"), icon = null, input = null, danger = false, hideCancel = false, pass = false, wide = false }) {
  if (modalDone) modalDone(null);
  const m = $("modal");
  $("mTitle").innerHTML = (icon ? `<svg class="ic" aria-hidden="true"><use href="#i-${icon}"/></svg>` : "") + esc(title);
  $("mBody").innerHTML = body
    + (input ? `<input id="mInput" maxlength="${input.max || 80}" value="${esc(input.value || "")}" placeholder="${esc(input.placeholder || "")}" aria-label="${esc(title)}" autocomplete="off" spellcheck="false">` : "")
    + (pass ? `<label for="mPass" class="mpass-l">${TE("Confirm with this wallet's password")}</label><input id="mPass" type="password" autocomplete="current-password" placeholder="${TE("Wallet password")}">` : "");
  $("mOk").textContent = ok;
  $("mOk").className = "btn " + (danger ? "btn-danger" : "btn-primary");
  $("mCancel").textContent = cancel;
  show("mCancel", !hideCancel);
  $("mCard").classList.toggle("wide", !!wide);
  modalBack = document.activeElement;
  show(m, true);
  setTimeout(() => { const i = $("mInput") || $("mPass"); if (i) { i.focus(); if (i.select) i.select(); } else $("mOk").focus(); }, 30);
  return new Promise((res) => {
    modalDone = (v) => {
      modalDone = null;
      show(m, false);
      if (v == null) { const p = $("mPass"); if (p) p.value = ""; }
      if (modalBack && modalBack.focus) modalBack.focus({ preventScroll: true });
      res(v);
    };
  });
}
/* The password typed into the last dialog, read once and then cleared. */
export function takePass() { const p = $("mPass"); const v = p ? p.value : ""; if (p) p.value = ""; return v; }
export const modalOpen = () => !!modalDone;
export function cancelModal() {
  if (modalDone) modalDone(null);
  const body = $("mBody");
  if (body) body.innerHTML = "";
}

actions({
  "modal-ok"() { const i = $("mInput"); if (modalDone) modalDone(i ? i.value : true); },
  "modal-cancel"() { if (modalDone) modalDone(null); },
});
document.addEventListener("keydown", (e) => {
  if (!modalDone) return;
  if (e.key === "Escape") { e.preventDefault(); modalDone(null); }
  else if (e.key === "Enter" && e.target.tagName !== "TEXTAREA" && e.target.closest("#modal") && !e.target.closest("button")) { e.preventDefault(); $("mOk").click(); }
});
document.addEventListener("mousedown", (e) => { if (modalDone && e.target.id === "modal") modalDone(null); });

/* Copies text and says whether the clipboard holds exactly it, where the browser lets the
   page read it back without asking (true / false), null when it cannot tell, undefined when
   the copy itself failed. */
export async function clipHolds(text) {
  try { await navigator.clipboard.writeText(text); } catch (e) { return undefined; }
  try {
    const st = (await navigator.permissions.query({ name: "clipboard-read" })).state;
    if (st !== "granted") return null;
    return (await navigator.clipboard.readText()) === text;
  } catch (e) { return null; }
}

export async function copyText(text, what) {
  const held = await clipHolds(text);
  if (held === undefined) return toast(T("Could not copy: select the text and copy it by hand"), true);
  if (held === false) return toast(T("The clipboard holds something else than this address. Another program may have changed it: do not paste it. Copy again and compare the first and the last characters."), true);
  toast(what || T("Copied"));
}

export function download(name, data, type) {
  const a = document.createElement("a");
  a.href = URL.createObjectURL(new Blob([data], { type: type || "application/octet-stream" }));
  a.download = name;
  document.body.appendChild(a);
  a.click();
  setTimeout(() => { URL.revokeObjectURL(a.href); a.remove(); }, 5000);
}

export const icon = (name, cls = "ic") => `<svg class="${cls}" aria-hidden="true"><use href="#i-${name}"/></svg>`;
export const coin = (k, c) => `<svg class="coin coin-${k}${c ? " " + c : ""}" aria-hidden="true"><use href="#c-${k}"/></svg>`;

/* Fills a container only when its HTML changed, so focus and selection inside it stay. */
export function put(el, html) {
  if (typeof el === "string") el = $(el);
  if (el && el._h !== html) { el._h = html; el.innerHTML = html; }
}
