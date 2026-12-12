/* Amounts, prices and times, as the desktop wallet writes them. */
import { T, Tn, num, getLang } from "./i18n.js";

export const esc = (s) => String(s == null ? "" : s).replace(/[&<>"'`]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;", "`": "&#96;" }[c]));
export const gnr = (v) => num(Number(v || 0) / 1e8, { minimumFractionDigits: 2, maximumFractionDigits: 8 });
export const gnrShort = (v) => num(Number(v || 0) / 1e8, { maximumFractionDigits: 8 });
export const fmtN = (v, d = 0) => num(Number(v || 0), { maximumFractionDigits: d });
export const btcFmt = (v) => (!isFinite(v) ? "-" : v === 0 ? "0" : v < 1e-8 ? "< 0.00000001" : v >= 1 ? num(v, { maximumFractionDigits: 4 }) : v.toFixed(8).replace(/0+$/, "").replace(/\.$/, ""));
export const fmtPx = (p) => (p == null ? "-" : btcFmt(p / 1e8) + " BTC");
export const btcIn = (v) => Number(v).toFixed(8).replace(/0+$/, "").replace(/\.$/, "");

export function usd(v) {
  if (v == null || !isFinite(v)) return "";
  const o = { style: "currency", currency: "USD", currencyDisplay: "narrowSymbol", maximumFractionDigits: v < 1 ? 4 : 2 };
  try { return new Intl.NumberFormat(getLang(), o).format(v); } catch (e) { return "$" + Number(v).toFixed(2); }
}

export function midAddr(a, head = 12, tail = 8) {
  a = String(a || "");
  return a.length > head + tail + 1 ? a.slice(0, head) + "…" + a.slice(-tail) : a;
}

export function fmtTime(t) {
  if (!t) return "";
  try { return new Date(t * 1000).toLocaleString(getLang(), { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" }); } catch (e) { return new Date(t * 1000).toLocaleString(); }
}

export function fmtDate(secsFromNow) {
  const d = new Date(Date.now() + Number(secsFromNow || 0) * 1000);
  try { return d.toLocaleDateString(getLang(), { year: "numeric", month: "long", day: "numeric" }); } catch (e) { return d.toDateString(); }
}

export function dur(s) {
  if (s == null) return "";
  const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60);
  return h ? T("{h} h {m} min", { h, m }) : m ? T("{m} min", { m }) : T("less than a minute");
}

export function ago(t) {
  const s = Math.max(0, Math.round(Date.now() / 1000 - t));
  return s < 60 ? T("{n} s ago", { n: s }) : s < 3600 ? T("{n} min ago", { n: Math.floor(s / 60) }) : s < 172800 ? T("{n} h ago", { n: Math.floor(s / 3600) }) : Tn(Math.floor(s / 86400), "{n} days", "{n} days");
}

export function left(s) {
  s = Number(s) || 0;
  if (s >= 2 * 86400) return Tn(Math.round(s / 86400), "about {n} day", "about {n} days");
  if (s >= 2 * 3600) return Tn(Math.round(s / 3600), "about {n} hour", "about {n} hours");
  return Tn(Math.max(1, Math.round(s / 60)), "about {n} minute", "about {n} minutes");
}

/* An amount in krypton as the engine reads GNR: plain digits, every decimal, no grouping. */
export function gnrText(v) {
  const n = Math.round(Number(v) || 0);
  return Math.floor(n / 1e8) + "." + String(n % 1e8).padStart(8, "0");
}

/* Text that is, or could be, an address (full or short, any network): never a contact's name. */
export const addrLike = (t) => /^[a-z]*s?1[a-z2-7]{20,}$/i.test(String(t || "").replace(/\s+/g, ""));

/* An engine message cut to one line: no request (GET /v1/...?...), a server named by its
   host only, no empty causes, at most `max` characters. */
export function shortReason(s, max = 90) {
  const t = String(s || "")
    .replace(/\b(GET|POST)\s+\/\S*/g, "")
    .replace(/https?:\/\/[^\s"'<>]+/g, (u) => { try { return new URL(u).host; } catch (e) { return ""; } })
    .replace(/\s*:(\s*:)+/g, ":").replace(/^[\s:]+|[\s:]+$/g, "").replace(/\s{2,}/g, " ");
  return t.length > max ? t.slice(0, max - 1).replace(/[\s,:;]+\S*$/, "") + "…" : t;
}

/* A server address with its password hidden (user:****@host). */
export const URL_MASK = "****";
export const maskUrl = (s) => String(s || "").replace(/^((?:[a-z]+:)?[a-z][a-z0-9+.-]*:\/\/[^/@\s:]*:)[^@/\s]+@/i, `$1${URL_MASK}@`);

/* A GNR amount typed by a person, in krypton (null if it is not one). */
export function parseGnr(s) {
  s = String(s == null ? "" : s).trim().replace(",", ".");
  if (!/^\d*(\.\d{0,8})?$/.test(s) || s === "" || s === ".") return null;
  const [i, f = ""] = s.split(".");
  return Number(i || 0) * 1e8 + Number((f + "00000000").slice(0, 8));
}
