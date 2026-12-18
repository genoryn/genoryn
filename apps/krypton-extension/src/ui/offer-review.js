/* An offer link selects one public record. No site messages, signing requests,
   address, cookies or preferences go to the board. Fetch the entire public
   snapshot on consent so the request does not disclose the selected order. */
import { host } from "../host.js";

const LINK = /^https:\/\/(?:genoryn\.io\/exchange|genoryn\.(?:trade|exchange)\/)#offer=([a-f0-9]{32})$/;
const ID = /^[0-9a-f]{32}$/;
const bounded = (value, low, high) => Number.isSafeInteger(value) && value >= low && value <= high;

export function offerId(raw) {
  return typeof raw === "string" && raw.length <= 96 ? LINK.exec(raw)?.[1] || null : null;
}

export function publicOffer(board, id, now) {
  if (typeof id !== "string" || !ID.test(id) || !Number.isSafeInteger(now) ||
      !bounded(board?.now, now - 90, now + 30) ||
      !Array.isArray(board.offers) || board.offers.length > 2048) return null;
  const rows = board.offers.filter(r => typeof r?.id === "string" && r.id.toLowerCase() === id);
  const o = rows[0];
  if (rows.length !== 1 || o.id !== id || o.network !== "mainnet" || o.btc_network !== "main" ||
      o.online !== true || !bounded(o.seen, board.now - 180, board.now + 30) ||
      !bounded(o.expires, Math.max(now, board.now) + 901, board.now + 366 * 86400 + 60) ||
      !bounded(o.gnr, 1, 21000000 * 1e8) || !bounded(o.sats, 10000, 1000 * 1e8)) return null;
  const buy = o.side === "sell_gnr";
  if (buy ? o.backed !== true : o.side !== "buy_gnr" || o.deposited !== true) return null;
  return { id, buy, gnr: o.gnr, sats: o.sats, expires: o.expires, at: board.now };
}

export function offerAmounts({gnr, sats}) {
  // Exact amounts. The approximate price alone is rounded to eight decimals.
  function units(amount) {
    const s = String(amount).padStart(9, "0");
    return (s.slice(0, -8) + "." + s.slice(-8)).replace(/\.?0+$/, "");
  }
  const price = (BigInt(sats) * 10000000000000000n + BigInt(gnr) / 2n) / BigInt(gnr);
  return { gnr: units(gnr), btc: units(sats), price: units(price) };
}

export async function readOffer(id) {
  if (typeof id !== "string" || !ID.test(id)) return null;
  try {
    const answer = await host.http({
      url: "https://genoryn.io/v1/swap/offers", timeout: 6500, maxBytes: 2 << 20
    });
    if (answer.status !== 200) return null;
    const data = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(answer.body));
    return publicOffer(data, id, Math.floor(Date.now() / 1000));
  } catch { return null; }
}
