/* Read-only mainnet reference. Never enters the engine, payment state or storage.
   Use the existing bounded host transport and only the user's default public node. */
import { host } from "../host.js";

export function mayReadReference(state, prefs) {
  const settings = state?.settings, nodes = settings?.nodes;
  return state?.network === "mainnet" && state.unlocked === true && prefs?.currency !== "none" &&
    !settings?.proxy && settings?.share_prices !== false && Array.isArray(nodes) && nodes.length === 1 &&
    ["https://genoryn.io", "https://genoryn.io/"].includes(nodes[0]);
}

const fresh = (at, now, ttl) => Number.isSafeInteger(at) && at >= now - ttl && at <= now + 60;

// Match the website's time windows, fixed-point price and confidence labels.
export function referencePrice(snapshot, fx, now) {
  const m = snapshot?.market;
  if (!fresh(snapshot?.now, now, 180) || !fresh(snapshot?.price_at, now, 180) ||
      !m || m.status !== "verified" || !Number.isSafeInteger(m.priced) || m.priced < 1 ||
      !["reliable", "moderate", "low_liquidity", "low_confidence"].includes(m.market_status) ||
      !Number.isSafeInteger(m.freshness_secs) || m.freshness_secs < 0 || m.freshness_secs > 259200 ||
      typeof snapshot.price_scaled !== "string" || !/^[1-9][0-9]{0,38}$/.test(snapshot.price_scaled) ||
      Number(snapshot.price_scaled) / 1e6 !== m.price || m.reference_price !== m.price) return null;
  const btc = m.price / 1e8;
  const rate = fresh(fx?.time, now, 1800) && Number.isFinite(fx.USD) &&
    Number.isSafeInteger(Math.round(fx.USD * 1e6)) && Math.round(fx.USD * 1e6) > 0 ? fx.USD : 0;
  return { btc, usd: rate ? btc * rate : null, low: m.market_status.startsWith("low_") };
}

export function priceAmounts(price, lang, currency) {
  if (!price) return ["—"];
  const btc = new Intl.NumberFormat(lang, { maximumFractionDigits: 14 }).format(price.btc) + " BTC";
  const usd = price.usd && new Intl.NumberFormat(lang, {
    style: "currency", currency: "USD", currencyDisplay: "narrowSymbol",
    minimumFractionDigits: 2, maximumFractionDigits: price.usd < 1 ? 6 : 4,
  }).format(Math.max(price.usd, 1e-6));
  return currency === "btc" || !usd ? [btc] : [(price.usd < 1e-6 ? "< " : "") + usd, btc];
}

async function read(path) {
  try {
    const result = await host.http({ url: "https://genoryn.io/v1/" + path, timeout: 5000, maxBytes: 65536 });
    return result.status === 200 ? JSON.parse(new TextDecoder().decode(result.body)) : null;
  } catch { return null; }
}

// A single flight across UI refreshes. Only the public snapshots are cached.
let next = 0, pending;
export async function readReference(state, prefs) {
  if (!mayReadReference(state, prefs)) return null;
  if (!pending || performance.now() >= next) {
    next = performance.now() + 60000;
    pending = Promise.all([read("swap/market"), read("btc-price")]);
  }
  const [snapshot, fx] = await pending;
  return referencePrice(snapshot, fx, Math.floor(Date.now() / 1000));
}
