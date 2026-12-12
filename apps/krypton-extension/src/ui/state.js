/* What the pages know: the engine's /api/state (S), the list of wallets (W), the board and
   the Bitcoin balance once asked for, and this profile's page settings (prefs). */
import { api, savePrefs } from "./api.js";
import { usd } from "./format.js";

export const store = { S: {}, W: null, BD: null, BTC: null, prefs: {}, mock: false, version: "" };
const subs = new Set();
export const onState = (f) => { subs.add(f); return () => subs.delete(f); };

/* `poll`: asked by a timer, not by a person (see api.js). */
let refreshing = null;
export function refresh(poll) {
  if (!refreshing) {
    refreshing = api("/api/state", null, { poll: !!poll })
      .then((s) => { store.S = s || {}; subs.forEach((f) => { try { f(store.S); } catch (e) { console.error(e); } }); return store.S; })
      .finally(() => { refreshing = null; });
  }
  return refreshing;
}

export async function loadWallets() {
  try { store.W = await api("/api/wallets"); } catch (e) {}
  return store.W;
}

export function setPref(k, v) {
  store.prefs[k] = v;
  savePrefs(store.prefs);
}

/* The bitcoin price the board reports (for dollar values), and GNR's market price from it. */
export function btcUsd() {
  const m = (store.BD && store.BD.market) || store.S.market;
  return Number(m && m.btc_usd) || 0;
}
/* The board's market (the engine's /api/state has none; /api/board brings it). */
export function market() {
  const mk = (store.BD && store.BD.market) || store.S.market;
  return (mk && mk.market) || null;
}
export function perGnr() {
  const m = market(), u = btcUsd();
  return m && m.price && u > 0 ? (m.price * u) / 1e8 : null;
}

/* A value in the currency chosen under Settings: dollars at the market price, bitcoin, or
   nothing. `krypton` for GNR; `sats` for bitcoin amounts. */
export function valueOf({ krypton, sats }) {
  const cur = store.prefs.currency || "usd", u = btcUsd(), m = market();
  if (cur === "none") return "";
  if (krypton != null) {
    if (!(m && m.price)) return "";
    const s = (Number(krypton) / 1e8) * m.price;
    return cur === "btc" ? "≈ " + (s / 1e8).toFixed(8).replace(/0+$/, "").replace(/\.$/, "") + " BTC" : u ? "≈ " + usd((s / 1e8) * u) : "";
  }
  if (sats != null && cur === "usd" && u) return "≈ " + usd((Number(sats) / 1e8) * u);
  return "";
}
