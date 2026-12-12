/* Translations, as in the desktop wallet (design/assets/i18n.js): English is the source text
   and the fallback; T("Block {h} found", {h: 12}), Tn(n, "{n} share", "{n} shares"), TE/TH
   escaped for HTML, TR for the engine's messages by template. The catalog is the desktop
   wallet's (locales/build/<lang>.json) merged with the extension's own texts by build.mjs:
   "js" maps English to a translation, "dom" the desktop page's own blocks (used for texts
   without inline markup), "rust" the engine's message templates. */

export const LANGS = ["en", "de", "fr", "es", "pt", "ru", "tr", "zh-cn", "ja", "ko"];
export const LANG_NAMES = { en: "English", de: "Deutsch", fr: "Français", es: "Español", pt: "Português", ru: "Русский", tr: "Türkçe", "zh-cn": "简体中文", ja: "日本語", ko: "한국어" };

let lang = "en", cat = {}, dom = {}, rust = [], rules = null, tpl = null;

export function firstLanguage() {
  for (const w of (navigator.languages || [navigator.language || ""]).map((x) => String(x).toLowerCase())) {
    const c = w.startsWith("zh") ? (/tw|hk|mo|hant/.test(w) ? "" : "zh-cn") : w.split("-")[0];
    if (c && LANGS.includes(c)) return c;
  }
  return "en";
}

export async function loadLanguage(code) {
  lang = LANGS.includes(code) ? code : "en";
  cat = {}; dom = {}; rust = []; tpl = null;
  document.documentElement.lang = lang === "zh-cn" ? "zh-CN" : lang;
  try { rules = new Intl.PluralRules(lang); } catch (e) { rules = null; }
  if (lang === "en") return;
  try {
    const r = await fetch(chrome.runtime.getURL(`locales/${lang}.json`));
    const d = await r.json();
    cat = d.js || {};
    dom = d.dom || {};
    rust = Array.isArray(d.rust) ? d.rust : [];
  } catch (e) {
    console.warn("no catalog for", lang);
  }
}

export const getLang = () => lang;

function fill(s, v) {
  return v ? String(s).replace(/\{(\w+)\}/g, (m, k) => (Object.prototype.hasOwnProperty.call(v, k) ? (v[k] == null ? "" : v[k]) : m)) : String(s);
}
const escH = (x) => String(x).replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));

export function num(v, opts) {
  const n = Number(v);
  try { return n.toLocaleString(lang, opts); } catch (e) { return n.toLocaleString("en-US", opts); }
}

export function T(s, v) {
  const x = cat[s];
  if (typeof x === "string" && x) return fill(x, v);
  const d = dom[s];
  if (typeof d === "string" && d && !/<\d+\/?>/.test(d)) return fill(d, v);
  return fill(s, v);
}
export const TE = (s, v) => escH(T(s, v));
export const TH = (s, v) => escH(T(s, v)).replace(/\*\*([^*]+)\*\*/g, "<b>$1</b>");
export function Tn(n, one, other, v) {
  v = v || {};
  if (v.n == null) v.n = num(n);
  const x = cat[one + "|" + other];
  if (x && typeof x === "object") {
    const s = x[rules ? rules.select(Number(n)) : "other"] || x.other;
    if (s) return fill(s, v);
  }
  return fill(Number(n) === 1 ? one : other, v);
}

function templates() {
  if (tpl) return tpl;
  tpl = rust.map((p) => {
    const parts = p[0].split(/\{\d+\}/), names = p[0].match(/\{\d+\}/g) || [];
    const re = "^" + parts.map((x) => x.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join("([\\s\\S]+?)") + "$";
    return { re: new RegExp(re), names, to: p[1], plain: !names.length, en: p[0] };
  });
  return tpl;
}
function tr(m, depth) {
  if (!rust.length || typeof m !== "string" || !m) return m;
  for (const t of templates()) {
    if (t.plain ? t.en === m : t.re.test(m)) {
      if (t.plain) return t.to;
      const g = m.match(t.re);
      let out = t.to;
      t.names.forEach((name, j) => { out = out.split(name).join(depth < 2 ? tr(g[j + 1], depth + 1) : g[j + 1]); });
      return out;
    }
  }
  const c = m.indexOf(": ");
  if (c > 0 && depth < 3) return tr(m.slice(0, c), depth + 1) + ": " + tr(m.slice(c + 2), depth + 1);
  return m;
}
export const TR = (m) => tr(m, 0);
