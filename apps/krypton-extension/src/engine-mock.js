/* A stand-in for the wallet engine while crates/krypton-web is being built: it answers the
   same /api/... requests with JSON of the same shape as the desktop wallet's handlers, from
   made-up devnet data. It holds no keys and proves nothing. build.mjs --mock copies this file
   to engine.js; a release build never contains it. */

export const MOCK = true;
export const NETWORK = "devnet";

export async function createEngine(host) {
  const e = new MockEngine(host);
  await e.load();
  return e;
}

export function engineStats() {
  return { wasm_bytes: 0, init_ms: 0 };
}

const COIN = 1e8;
const MIN_FEE = 1280;
const MAX_FEE = 10000000;
const B32 = "abcdefghijklmnopqrstuvwxyz234567";
const addrLike = (t) => /^[a-z]*s?1[a-z2-7]{20,}$/i.test(String(t || "").replace(/\s+/g, ""));
const WORDS = ["orbit", "lumen", "cedar", "quartz", "harbor", "falcon", "ember", "willow", "summit", "copper", "meadow", "glacier", "violet", "anchor", "comet", "prism", "raven", "tundra", "velvet", "marble", "canyon", "zephyr", "beacon", "timber", "nectar", "argon", "pepper", "saffron", "lagoon", "basalt", "fjord", "cobalt"];
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function rng(seed) {
  let x = (seed >>> 0) || 1;
  return () => { x ^= x << 13; x >>>= 0; x ^= x >>> 17; x ^= x << 5; x >>>= 0; return x / 4294967296; };
}
function hashStr(s) {
  let h = 2166136261;
  for (let i = 0; i < s.length; i++) { h ^= s.charCodeAt(i); h = Math.imul(h, 16777619) >>> 0; }
  return h;
}
function b32(seed, n) { const r = rng(seed); let s = ""; for (let i = 0; i < n; i++) s += B32[Math.floor(r() * 32)]; return s; }
function hex(seed, n = 64) { const r = rng(seed); let s = ""; for (let i = 0; i < n; i++) s += "0123456789abcdef"[Math.floor(r() * 16)]; return s; }
const fullAddr = (seed) => "dgnr1" + b32(seed, 2645);
const shortAddr = (seed) => "dgnrs1" + b32(seed ^ 0x9e3779b9, 52);
const fmt = (k) => `${Math.floor(Math.abs(k) / COIN)}.${String(Math.abs(k) % COIN).padStart(8, "0")}`;
const btcText = (s) => (s / 1e8).toFixed(8).replace(/0+$/, "").replace(/\.$/, "");
function parseAmount(s) {
  s = String(s == null ? "" : s).trim().replace(",", ".");
  if (!/^\d*(\.\d{0,8})?$/.test(s) || s === "" || s === ".") return null;
  const [i, f = ""] = s.split(".");
  return Number(i || 0) * COIN + Number((f + "00000000").slice(0, 8));
}
function now() { return Math.floor(Date.now() / 1000); }
function fail(msg) { throw new Error(msg); }

function strength(pw) {
  const n = [...pw].length;
  if (!n) return { bits: 0, ok: false, hint: "Choose a password." };
  let pool = 0;
  if (/[a-z]/.test(pw)) pool += 26;
  if (/[A-Z]/.test(pw)) pool += 26;
  if (/\d/.test(pw)) pool += 10;
  if (/[!-/:-@[-`{-~]/.test(pw)) pool += 33;
  if (/ /.test(pw)) pool += 1;
  if (/[^\x00-\x7f]/.test(pw)) pool += 60;
  let bits = n * Math.log2(Math.max(1, pool));
  const lower = pw.toLowerCase();
  let hint = "";
  if (/password|qwerty|123456|bitcoin|wallet|genoryn|krypton/.test(lower)) { bits -= 24; hint = "avoid common words like \"password\" or \"bitcoin\""; }
  if (new Set(pw).size < 5) { bits *= 0.5; hint = hint || "avoid repeating the same characters"; }
  const words = lower.split(/[^a-z0-9]+/).filter((w) => w.length >= 3);
  if (words.length >= 4) bits = Math.max(bits, new Set(words).size * 11);
  bits = Math.max(0, Math.round(bits * 10) / 10);
  const ok = bits >= 60 && n >= 12;
  return { bits, ok, hint: ok ? "" : n < 12 ? "Use at least 12 characters, or four or more unrelated words." : hint ? `Too easy to guess: ${hint}.` : "Too easy to guess: make it longer, or mix in digits and symbols." };
}

function mnemonicFor(seed) {
  const r = rng(seed);
  return Array.from({ length: 24 }, () => WORDS[Math.floor(r() * WORDS.length)] + "-" + Math.floor(r() * 90 + 10)).join(" ");
}

/* What a wallet made here holds: enough history, contacts and vaults to see every screen. */
function demoWallet(id, name, password, seed, tip, empty) {
  const t = now();
  const w = {
    id, name, password, seed, created: t, mnemonic: mnemonicFor(seed),
    address: fullAddr(seed), short: shortAddr(seed),
    spendable: 0, immature: 0, history: [], contacts: [], vaults: [], offers: [], swaps: [], quick: [], published: false,
    btc: { address: "bcrt1q" + b32(seed ^ 77, 38), confirmed: 0, pending: 0 },
  };
  if (empty) return w;
  const h = (i, kind, amount, memo, extra) => ({
    txid: hex(seed + i * 31), height: tip - i * 37 - 3, amount, fee: kind === "out" ? 2560 : 0, memo, to: null,
    to_full: null, time: t - i * 5400 - 300, provable: kind === "out", kind, ...extra,
  });
  const friend = 0x51ab;
  w.history = [
    h(0, "in", 12500000000, "Invoice 2026-118"),
    h(1, "out", -2500000000, "Coffee beans", { to: shortAddr(friend), to_full: fullAddr(friend) }),
    h(2, "mining", 125000000, ""),
    h(3, "in", 50000000000, "Salary December"),
    h(4, "out", -870000000, "Rent share", { to: shortAddr(0x77a1), to_full: fullAddr(0x77a1) }),
    h(5, "in", 4200000000, ""),
    h(6, "mining", 125000000, ""),
    h(7, "out", -10000000000, "Savings vault", { to: shortAddr(seed), to_full: fullAddr(seed) }),
    h(8, "in", 33300000000, "Swap: bought GNR"),
    h(9, "mining", 125000000, ""),
    h(10, "in", 1000000000, "Thanks!"),
    h(11, "out", -150000000, "Domain renewal", { to: shortAddr(0x3c3c), to_full: fullAddr(0x3c3c) }),
  ];
  w.spendable = w.history.reduce((a, x) => a + x.amount - x.fee, 0) - 125000000;
  w.immature = 125000000;
  w.contacts = [
    { id: "c1", name: "Ana Kowalski", address: fullAddr(friend), short: shortAddr(friend), full: true, note: "Coffee co-op" },
    { id: "c2", name: "Rent: Studio 4B", address: shortAddr(0x77a1), short: shortAddr(0x77a1), full: false, note: "" },
    // Saved before names like an address were refused: it names another address than its own.
    { id: "c3", name: shortAddr(0x3c3c), address: shortAddr(0x9999), short: shortAddr(0x9999), full: false, note: "Old contact" },
  ];
  w.vaults = [
    vault(seed, "v1", "time", tip, 2000, 525960, { label: "Savings 2027", value: 10000000000 }),
    vault(seed, "v2", "inheritance", tip, 40000, 262980, { label: "For Mia", value: 25000000000, recipient: shortAddr(0x4242) }),
    vault(seed, "v3", "transfer", tip, 1300, 1440, { label: "Rent January", value: 870000000, recipient: shortAddr(0x77a1) }),
  ];
  w.btc = { address: "bcrt1q" + b32(seed ^ 77, 38), confirmed: 1250000, pending: 0 };
  w.swaps = [swap(seed, "s1", "btc_seller", "done", 10000000000, 970000), swap(seed, "s2", "gnr_seller", "locked", 2500000000, 245000)];
  return w;
}

function vault(seed, id, kind, tip, ago, span, o) {
  const height = tip - ago, refund = height + span;
  return {
    id, kind, role: "owner", open: true, confirmed: true, pending: false, renew: false, word: kind !== "transfer", word_held: false,
    due: refund <= tip, needs_address: false, height, refund_height: refund, early: false,
    recipient: o.recipient || null, label: o.label || "", value: o.value, value_text: fmt(o.value), receive_text: fmt(o.value - 2560),
    secs_left: Math.max(0, (refund - tip) * 60), watched: kind !== "time", can_cancel: kind !== "time", can_renew: kind === "inheritance",
    can_refund: refund <= tip, can_code: kind !== "time", can_forget: false, path: null, seed,
  };
}

function swap(seed, id, role, stage, gnr, sats) {
  const t = now() - (stage === "done" ? 86400 * 2 : 900);
  return {
    id: id + hex(seed, 6), role, stage, gnr_first: true, finished: stage === "done", gnr_text: fmt(gnr), btc_text: btcText(sats), sats,
    receive_text: role === "btc_seller" ? fmt(gnr) + " GNR" : btcText(sats) + " BTC", status: stage === "done" ? "Swap complete: both sides were paid." : "The GNR is locked on chain. Waiting for the buyer's bitcoin payment.",
    btc_address: "bcrt1q" + b32(seed ^ 91, 38), htlc_address: "bcrt1q" + b32(seed ^ 92, 58), hash: hex(seed ^ 93),
    gnr_refund_height: 483400, btc_refund_height: 214000, created: t, log: [[t, "Swap requested."], [t + 120, stage === "done" ? "Swap complete: both sides were paid." : "GNR locked in block 482090."]],
    cancellable: false, auto_pay: true,
  };
}

const OFFERS = (() => {
  const r = rng(42), out = [], t = now();
  for (let i = 0; i < 14; i++) {
    const sell = i % 2 === 0, gnr = Math.round((5 + r() * 400) * COIN / 1e6) * 1e6;
    const price = Math.round(9700 * (sell ? 1.005 + r() * 0.08 : 0.995 - r() * 0.08));
    const sats = Math.round(gnr / COIN * price);
    out.push({ id: "o" + hex(1000 + i, 12), side: sell ? "sell_gnr" : "buy_gnr", gnr, sats, price, gnr_text: fmt(gnr), btc_text: btcText(sats), online: i !== 5, auto: i % 3 === 0, backed: sell, deposited: !sell, expires_in: 3600 * (2 + i * 5), created: t - i * 900 });
  }
  return out;
})();

class MockEngine {
  constructor(host) {
    this.host = host;
    this.s = null;
    this.open = new Map();
    this.busy = "";
    this.progress = null;
    this.lastError = null;
  }

  async load() {
    const b = await this.host.get("mock-state");
    if (b) { try { this.s = JSON.parse(new TextDecoder().decode(b)); } catch (e) { this.s = null; } }
    if (!this.s || this.s.v !== 3) this.s = { v: 3, wallets: [], active: "", lock_minutes: 15, nodes: ["http://127.0.0.1:32334"], btc_backend: null, tip: 482113, at: now() };
  }

  async save() { await this.host.set("mock-state", new TextEncoder().encode(JSON.stringify(this.s))); }

  tipNow() { return this.s.tip + Math.floor((now() - this.s.at) / 60); }
  wallet(id) { return this.s.wallets.find((w) => w.id === (id || this.s.active)); }
  /* As the engine: a wallet locks after lock_minutes without use; every request but those
     marked `_poll=1` is use. this.open maps a wallet to its last use (ms). */
  isOpen(id) {
    const t = this.open.get(id);
    if (t == null) return false;
    if (Date.now() - t >= this.s.lock_minutes * 60000) { this.open.delete(id); return false; }
    return true;
  }
  locksIn(id) {
    if (!this.open.has(id)) return null;
    return Math.max(0, Math.floor((this.s.lock_minutes * 60000 - (Date.now() - this.open.get(id))) / 1000));
  }
  touch() { for (const id of this.open.keys()) if (this.isOpen(id)) this.open.set(id, Date.now()); }
  btcBackend() { return this.s.btc_backend || "rpc:http://gk:gk@127.0.0.1:18443"; }
  /* As the engine shows it: a node's password never leaves it. */
  btcShown(b) { return b == null ? null : String(b).replace(/^(rpc:[a-z]+:\/\/[^/@\s:]*:)[^@/\s]+@/i, "$1****@"); }
  need() {
    const w = this.wallet();
    if (!w) fail("create a wallet first");
    if (!this.isOpen(w.id)) fail("unlock the wallet first");
    return w;
  }
  confirm(w, pw) {
    if (!pw) fail("confirm with this wallet's password");
    if (pw !== w.password) fail("wrong password");
  }
  balance(w) {
    const pending = w.history.filter((x) => x.height == null && x.amount < 0).reduce((a, x) => a + x.fee, 0);
    return { spendable: w.spendable, pending, immature: w.immature, total: w.spendable + pending + w.immature };
  }
  view(w) {
    const rows = this.rows(w);
    return {
      address: w.address, short: w.short, owner: hex(w.seed, 64), incoming: [], balance: this.balance(w),
      swaps_open: w.swaps.filter((s) => !s.finished).length, swap_locked: 0, reserved: 0, cooling: [],
      synced_height: this.tipNow(), history: rows.slice(0, 100), recent: rows.slice(0, 5),
    };
  }
  rows(w) {
    return w.history.slice().sort((a, b) => (b.height == null ? 1e12 : b.height) - (a.height == null ? 1e12 : a.height) || b.time - a.time);
  }
  market() {
    const asks = OFFERS.filter((o) => o.side === "sell_gnr"), bids = OFFERS.filter((o) => o.side === "buy_gnr");
    return {
      market: { price: 9700, priced: 37, verified: 31, source: "verified swaps", asks: asks.length, bids: bids.length, best_ask: Math.min(...asks.map((o) => o.price)), best_bid: Math.max(...bids.map((o) => o.price)), last_price: 9740, trades: 12, pending: 2, change_24h: 2.4, confidence: 0.72, market_status: "moderate", confidence_score: 72, reference_price: 9700 },
      btc_usd: 98250, recent: [{ price: 9740, gnr: 1000000000, sats: 97400, at: now() - 1200 }],
      quick: { gnr: 152300000000, sats: 14800000 },
    };
  }

  async handle(method, path, bodyText) {
    const body = bodyText ? JSON.parse(bodyText) : {};
    const [p, qs] = path.split("?");
    const q = Object.fromEntries(new URLSearchParams(qs || ""));
    const poll = q._poll === "1";
    delete q._poll;
    for (const id of [...this.open.keys()]) this.isOpen(id);
    if (!poll) this.touch();
    this.lastPoll = poll;
    const route = this.routes()[method + " " + p];
    if (!route) throw `${p} is not available in the extension`;
    await sleep(40 + Math.random() * 60);
    // Test knobs (kept across a restart of the worker): the next state slow, or failing.
    const k = this.s.knobs;
    if (k && !poll && method === "GET" && p === "/api/state" && (k.fail > 0 || k.slow_ms > 0)) {
      const slow = k.slow_ms;
      if (k.fail > 0) k.fail--; else k.slow_ms = 0;
      await this.save();
      if (slow > 0) await sleep(slow);
      else throw "the engine could not read its storage";
    }
    try {
      const out = await route.call(this, body, q);
      return JSON.stringify(out == null ? { ok: true } : out);
    } catch (e) {
      throw e && e.message ? e.message : String(e);
    }
  }

  async tick() {
    for (const w of this.s.wallets) {
      for (const x of w.history) if (x.height == null && now() - x.time > 45) x.height = this.tipNow();
    }
  }

  routes() {
    return {
      "GET /api/state": this.state,
      "POST /api/create": (b) => this.add({ ...b, name: this.s.wallets.length ? `Wallet ${this.s.wallets.length + 1}` : "Main wallet" }),
      "POST /api/unlock": (b) => this.unlock({ id: this.s.active, password: b.password }),
      "POST /api/lock": () => { this.open.delete(this.s.active); },
      "GET /api/wallets": this.walletList,
      "POST /api/wallets/add": this.add,
      "POST /api/wallets/unlock": this.unlock,
      "POST /api/wallets/lock": (b) => { this.open.delete(b.id); },
      "POST /api/wallets/lock-all": () => { this.open.clear(); },
      "POST /api/wallets/use": async (b) => { if (!this.wallet(b.id)) fail("no such wallet"); this.s.active = b.id; await this.save(); },
      "POST /api/wallets/rename": async (b) => { const w = this.wallet(b.id) || fail("no such wallet"); const n = String(b.name || "").trim(); if (!n || n.length > 40) fail("give the wallet a name of up to 40 characters"); w.name = n; await this.save(); },
      "POST /api/wallets/remove": this.remove,
      "POST /api/wallets/password": this.changePassword,
      "POST /api/wallets/reveal": (b) => { const w = this.wallet(b.id) || fail("no such wallet"); if (b.password !== w.password) fail("the password is wrong"); return { mnemonic: w.mnemonic }; },
      "POST /api/wallets/export": this.exportWallet,
      "POST /api/wallets/import": this.importWallet,
      "POST /api/password/strength": (b) => strength(String(b.password || "")),
      "POST /api/auto-lock": this.autoLock,
      "POST /api/settings": this.settings,
      "GET /api/fees": () => ({ economy: MIN_FEE, normal: 2560, fast: 5120, live: true, min: MIN_FEE, max: MAX_FEE }),
      "GET /api/send-plan": this.sendPlan,
      "GET /api/resolve": this.resolve,
      "POST /api/address/check": (b) => this.check(String(b.text || ""), !!b.lookup),
      "POST /api/send": this.send,
      "GET /api/send-progress": () => ({ busy: this.busy, progress: this.progress }),
      "POST /api/proof": (b) => { const w = this.need(); const x = w.history.find((h) => h.txid === b.txid && h.provable) || fail("no payment proof for this transaction"); return { proof: "gnrpay1" + b32(hashStr(x.txid), 180) }; },
      "POST /api/verify-proof": (b) => {
        const t = String(b.proof || "").trim();
        if (!/^d?gnrpay1[a-z2-7]{40,}$/.test(t)) fail("this is not a payment proof");
        const r = { recipient: shortAddr(0x51ab), recipient_verified: true, recipient_confirmed: false, height: this.tipNow() - 40, confirmations: 41, value: 2500000000, memo: "Coffee beans", pending: false };
        // A proof whose text starts "dgnrpay1coin" stands for a payment in a Krypton coin.
        if (t.startsWith("dgnrpay1coin")) Object.assign(r, { coin: "00000000000000a1" + "00000000000000b2" + "00", value: 1200, memo: "" });
        return r;
      },
      "POST /api/board/recover-btc": (b) => {
        const w = this.need();
        this.confirm(w, b.password);
        if (!/^(bc1|tb1|bcrt1)[a-z0-9]{20,80}$/.test(String(b.address || "").trim())) fail("this is not a Bitcoin address of this network");
        const rf = this.refunds();
        return { sent: [], checked: b.other_program ? 6 : 3, contracts: [], errors: [], where: { rows: rf.rows.filter((r) => r.state !== "sent"), balance: rf.balance, explorer: rf.explorer } };
      },
      "GET /api/published": () => { const w = this.need(); return { nodes: [{ node: "genoryn.io", ok: w.published, error: w.published ? null : "not published here yet" }] }; },
      "POST /api/publish": async () => { const w = this.need(); w.published = true; await this.save(); return { published: 1, nodes: [{ node: "genoryn.io", ok: true }] }; },
      "GET /api/history": this.history,
      "GET /api/contacts": () => ({ contacts: this.need().contacts, max: 1000 }),
      "POST /api/contacts/save": this.contactSave,
      "POST /api/contacts/delete": async (b) => { const w = this.need(); this.confirm(w, b.password); w.contacts = w.contacts.filter((c) => c.id !== b.id); await this.save(); },
      "POST /api/contacts/import": this.contactImport,
      "POST /api/contacts/export": (b) => { const w = this.need(); this.confirm(w, b.password); if (!w.contacts.length) fail("there are no contacts to export yet"); return { name: "genoryn-contacts-devnet.json", data: JSON.stringify({ format: "genoryn-contacts", version: 1, network: "devnet", contacts: w.contacts.map(({ name, address, note }) => ({ name, note, address })) }, null, 1), count: w.contacts.length }; },
      "GET /api/vaults": this.vaults,
      "POST /api/vaults/create": this.vaultCreate,
      "POST /api/vaults/cancel": (b) => this.vaultEnd(b, "claim"),
      "POST /api/vaults/refund": (b) => this.vaultEnd(b, "refund"),
      "POST /api/vaults/renew": async (b) => { const w = this.need(); this.confirm(w, b.password); const v = w.vaults.find((x) => x.id === b.id) || fail("no such vault"); v.refund_height = this.tipNow() + (v.refund_height - v.height); v.height = this.tipNow(); v.secs_left = (v.refund_height - v.height) * 60; await this.save(); },
      "POST /api/vaults/forget": async (b) => { const w = this.need(); this.confirm(w, b.password); w.vaults = w.vaults.filter((x) => x.id !== b.id); await this.save(); },
      "POST /api/vaults/code": (b) => { const w = this.need(); this.confirm(w, b.password); return { code: "gnrvault1" + b32(hashStr(b.id), 240) }; },
      "POST /api/vaults/word/suggest": () => ({ word: Array.from({ length: 6 }, (_, i) => WORDS[(Date.now() + i * 7) % WORDS.length]).join(" ") }),
      "POST /api/vaults/word/check": (b) => { const w = String(b.word || ""); return w.split(/\s+/).filter(Boolean).length >= 4 || w.length >= 16 ? { ok: true } : { ok: false, problem: "Too short: use six words, or at least 16 characters." }; },
      "GET /api/board": this.board,
      "POST /api/board/publish": this.boardPublish,
      "POST /api/board/take": this.boardTake,
      "POST /api/board/cancel": async (b) => { const w = this.need(); const o = w.offers.find((x) => x.id === b.id) || fail("no such offer"); o.cancelled = true; await this.save(); },
      "POST /api/quick/quote": this.quote,
      "POST /api/quick/start": this.quickStart,
      "GET /api/swaps": () => { const w = this.need(); return { elsewhere: [], mirrored: [], active: true, reason: null, btc_network: "regtest", btc_backend: this.btcShown(this.btcBackend()), timing: "Regtest", swaps: w.swaps }; },
      "POST /api/trades/export": (b) => { const w = this.need(); this.confirm(w, b.password); const l = w.swaps.filter((s) => s.stage === "done"); if (!l.length) fail("no completed swaps to export yet"); return { name: "genoryn-trades-2026-12-12-08-00-00.csv", csv: "time_utc,side,gnr,btc,price_btc_per_gnr,swap_hash\n" + l.map((s) => `2026-12-10 08:00:00,${s.role === "btc_seller" ? "buy" : "sell"},${s.gnr_text},${s.btc_text},,${s.hash}`).join("\n") + "\n" }; },
      "POST /api/swap/cancel": async (b) => { const w = this.need(); const s = w.swaps.find((x) => x.id === b.id) || fail("no such swap"); if (!s.cancellable) fail("this swap cannot be cancelled any more"); s.stage = "failed"; s.finished = true; await this.save(); },
      "POST /api/swap/settings": async (b) => {
        let u = String(b.backend || "").trim();
        if (/:\*\*\*\*@/.test(u)) { if (u !== this.btcShown(this.s.btc_backend)) fail("enter the node's password again"); u = this.s.btc_backend; }
        if (u && !/^esplora:(https:\/\/[^\s/]+|http:\/\/(127\.0\.0\.1|localhost)[:/])|^rpc:http:\/\/[^\s]*@?(127\.0\.0\.1|localhost):\d+/.test(u)) fail("use esplora:https://… or a node on this computer (rpc:http://user:pass@127.0.0.1:8332)");
        if ((u || null) !== this.s.btc_backend) { const w = this.need(); this.confirm(w, b.password); }
        this.s.btc_backend = u || null;
        await this.save();
        return { ok: true, btc_backend: this.btcShown(this.btcBackend()), btc_network: "regtest" };
      },
      /* Test only: an error of the background round, and the next state slow or failing. */
      "POST /api/mock/knobs": async (b) => { this.s.knobs = { error: String(b.error || ""), slow_ms: Number(b.slow_ms) || 0, fail: Number(b.fail) || 0 }; await this.save(); },
      /* Test only: bitcoin arrives in the balance (a "max" payment would now be larger). */
      "POST /api/mock/btc-arrive": async (b) => { const w = this.need(); w.btc.confirmed += Number(b.sats) || 10000; await this.save(); return { confirmed: w.btc.confirmed }; },
      /* Test only: the board's copy of an offer gets new terms (its maker changed it). */
      "POST /api/mock/move-offer": (b) => { const o = OFFERS.find((x) => x.id === b.id) || fail("no such offer"); o.sats += 1000; o.price = Math.round(o.sats / (o.gnr / COIN)); o.btc_text = btcText(o.sats); return { sats: o.sats }; },
      /* Test only: a Quick Swap offer far from the market price (half again above it). */
      "POST /api/mock/far-offer": () => { const gnr = 40 * COIN, price = Math.round(9700 * 1.5), sats = Math.round(gnr / COIN * price), id = "o" + hex(2000, 12); if (!OFFERS.some((o) => o.id === id)) OFFERS.push({ id, side: "sell_gnr", gnr, sats, price, gnr_text: fmt(gnr), btc_text: btcText(sats), online: true, auto: true, backed: true, deposited: false, expires_in: 7200, created: now() }); return { id, gnr, sats, price }; },
      "GET /api/trades/summary": this.tradeSummary,
      "GET /api/trades": this.trades,
      "GET /api/trades/mine": () => { const w = this.need(); return { trades: w.swaps.filter((s) => s.stage === "done").map((s) => ({ at: s.created, side: s.role === "btc_seller" ? "buy" : "sell", price: Math.round(s.sats / (parseAmount(s.gnr_text) / COIN)), gnr: parseAmount(s.gnr_text), sats: s.sats, hash: s.hash })) }; },
      "GET /api/refunds": this.refunds,
      "POST /api/refunds/check": this.refundCheck,
      "GET /api/btc": this.btc,
      "POST /api/btc/send": this.btcSend,
    };
  }

  state() {
    const s = this.s, w = this.wallet(), open = !!w && this.isOpen(w.id), v = open ? this.view(w) : {};
    return {
      network: "devnet", exists: s.wallets.length > 0, unlocked: open,
      active: { id: s.active, name: w ? w.name : null, locks_in: w ? this.locksIn(w.id) : null, held: false },
      lock_minutes: s.lock_minutes, wallet_count: s.wallets.length,
      wallet_names: s.wallets.map((x) => ({ id: x.id, name: x.name, unlocked: this.isOpen(x.id), work: false })),
      address: open ? v.address : null, short: v.short, owner: v.owner, incoming: v.incoming, balance: v.balance,
      swaps_open: v.swaps_open, swap_locked: v.swap_locked, reserved: v.reserved, cooling: v.cooling,
      market: null, synced_height: v.synced_height, history: v.history, recent: v.recent,
      settings: { mode: "light", nodes: s.nodes, auto_update: false, auto_update_chosen: true, btc_backend: this.btcShown(s.btc_backend), btc_network: null, currency: null },
      proxy_active: false,
      tip: { height: this.tipNow(), network: "devnet", version: "1.0.69" },
      node_running: false, payout_interval: 4,
      busy: this.busy, progress: this.progress, error: this.lastError || (s.knobs && s.knobs.error) || "", maturity: 2, min_fee: MIN_FEE, version: "1.0.69",
      update: null, update_status: "", extension: true,
    };
  }

  walletList() {
    const s = this.s, total = { spendable: 0, pending: 0, immature: 0, total: 0 };
    const wallets = s.wallets.map((w) => {
      const b = this.balance(w);
      for (const k in total) total[k] += b[k];
      const open = this.isOpen(w.id);
      return { id: w.id, name: w.name, active: w.id === s.active, unlocked: open, locks_in: this.locksIn(w.id), held: false, balance: b, balance_is_last_known: !open, short: w.short, synced: this.tipNow(), incoming: 0 };
    });
    return { active: s.active, wallets, total, counted: wallets.length, unknown: 0, lock_minutes: s.lock_minutes };
  }

  async add(b) {
    const s = this.s;
    if (s.wallets.length) {
      const cur = this.wallet();
      if (!cur || !this.isOpen(cur.id)) fail("unlock your wallet first: adding a wallet is confirmed with its password");
      this.confirm(cur, b.owner_password);
    }
    const name = String(b.name || "").trim();
    if (!name) fail("give the wallet a name");
    if (name.length > 40) fail("use at most 40 characters for the name");
    const st = strength(String(b.password || ""));
    if (!st.ok) fail(st.hint);
    const restoring = !!String(b.mnemonic || "").trim();
    if (restoring && String(b.mnemonic).trim().split(/\s+/).length !== 24) fail("a recovery phrase has 24 words");
    const first = !s.wallets.length, id = first ? "main" : hex(Date.now() & 0xffffff, 8);
    const seed = restoring ? hashStr(String(b.mnemonic).trim()) : (Date.now() ^ (Math.random() * 1e9)) >>> 0;
    if (s.wallets.some((w) => w.seed === seed)) fail("this recovery phrase is already open as another wallet");
    const w = demoWallet(id, name, b.password, seed, this.tipNow(), !first && !restoring);
    if (restoring) w.mnemonic = String(b.mnemonic).trim();
    s.wallets.push(w);
    if (first) s.active = id;
    this.open.set(id, Date.now());
    await this.save();
    return restoring ? { id, legacy: false } : { id, mnemonic: w.mnemonic };
  }

  async unlock(b) {
    const w = this.wallet(b.id) || fail("no such wallet");
    await sleep(600);
    if (b.password !== w.password) fail("wrong password");
    this.open.set(w.id, Date.now());
    return { ok: true, weak_password: !strength(b.password).ok };
  }

  async remove(b) {
    const w = this.wallet(b.id) || fail("no such wallet");
    if (b.password !== w.password) fail("the password is wrong");
    if (w.swaps.some((s) => !s.finished) || w.offers.some((o) => !o.cancelled && !o.taken)) fail("this wallet has a swap in progress or an offer on the board: finish or cancel them first, and wait for any refund. Only this wallet can take its coins back from them");
    if (!b.permanent) (this.s.removed = this.s.removed || []).push({ id: w.id, name: w.name, at: now() });
    this.s.wallets = this.s.wallets.filter((x) => x.id !== w.id);
    this.open.delete(w.id);
    if (this.s.active === w.id) this.s.active = this.s.wallets[0] ? this.s.wallets[0].id : "";
    await this.save();
    return { ok: true };
  }

  async changePassword(b) {
    const w = this.wallet(b.id) || fail("no such wallet");
    const st = strength(String(b.new || ""));
    if (!st.ok) fail(st.hint);
    if (b.new === b.old) fail("the new password is the same as the old one");
    if (b.old !== w.password) fail("the current password is wrong");
    w.password = b.new;
    await this.save();
  }

  exportWallet(b) {
    const w = this.wallet(b.id) || fail("no such wallet");
    if (b.password !== w.password) fail("the password is wrong");
    const st = strength(String(b.backup_password || ""));
    if (!st.ok) fail(st.hint);
    const name = `genoryn-devnet-${w.name.replace(/[^a-z0-9]+/gi, "-").toLowerCase()}-${w.id}-${now()}.krypton`;
    return { name, file: name, data: JSON.stringify({ mock_backup: true, seed: w.seed, name: w.name, password: b.backup_password }) };
  }

  async importWallet(b) {
    let d;
    try { d = JSON.parse(String(b.data || "")); } catch (e) { fail("this is not a Genoryn Krypton wallet file, or it is damaged"); }
    if (!d || !d.mock_backup) fail("this is not a Genoryn Krypton wallet file, or it is damaged");
    if (d.password !== b.backup_password) fail("the password of the backup is wrong");
    if (this.s.wallets.some((w) => w.seed === d.seed)) fail("this wallet is already on this computer");
    const r = await this.add({ name: b.name, password: b.password, mnemonic: mnemonicFor(d.seed), owner_password: b.owner_password });
    return { id: r.id };
  }

  /* As the engine: minutes without use, 5, 15, 60 or 240; a longer time than now takes the
     password. */
  async autoLock(b) {
    const m = Number(b.minutes) || 0;
    if (![5, 15, 60, 240].includes(m)) fail("choose 5 minutes, 15 minutes, 1 hour or 4 hours");
    if (m > this.s.lock_minutes) { const w = this.need(); this.confirm(w, b.password); }
    this.s.lock_minutes = m;
    await this.save();
    return { ok: true, minutes: m };
  }

  async settings(b) {
    if (b.mode && b.mode !== "light") fail("the extension reads the network from nodes (light mode); a node of your own runs with the desktop wallet");
    if (!Array.isArray(b.nodes)) fail("configure between 1 and 8 nodes");
    const nodes = b.nodes.map(String).map((x) => x.trim().replace(/\/+$/, ""));
    if (!nodes.length || nodes.length > 8) fail("configure between 1 and 8 nodes");
    for (const n of nodes) if (!/^https:\/\/[^\s/]+|^http:\/\/(127\.0\.0\.1|localhost)(:\d+)?$/.test(n)) fail(`use https:// for remote nodes: ${n}`);
    if (String(b.proxy || "").trim()) fail("the extension cannot use a proxy itself; set one in the browser");
    if (nodes.join("\n") !== this.s.nodes.join("\n") && this.s.wallets.length) { const w = this.need(); this.confirm(w, b.password); }
    this.s.nodes = nodes;
    await this.save();
    return { ok: true, restart: false };
  }

  sendPlan(b, q) {
    const w = this.need(), fee = Number(q.fee) || 2560;
    if (q.max) {
      if (fee < MIN_FEE || fee > MAX_FEE) fail("choose a network fee first");
      const max = Math.max(0, w.spendable - fee);
      return { max, max_text: fmt(max), merge: max > 50000000000 };
    }
    const a = parseAmount(q.amount), merge = a != null && a > 50000000000, merges = merge ? 2 : 0;
    return { merge, merges, total_fee: fee * (merges + 1) };
  }

  resolve(b, q) {
    const r = this.check(String(q.to || ""), true);
    if (!r.valid) fail(r.why === "network" ? "this address is for " + r.network : "this is not a valid devnet address: address checksum");
    if (r.kind === "short" && !r.found) fail("no node knows the full address for this short address yet. Ask the recipient to press \"Publish short form\" in their wallet, or paste their full address instead");
    return { short: r.short, own: r.own || null };
  }

  check(text, lookup) {
    const t = text.replace(/\s+/g, "").toLowerCase();
    if (!t) return { empty: true, valid: false };
    const own = (a) => { const w = this.s.wallets.find((x) => x.address === a || x.short === a); return w ? w.name : null; };
    if (t.includes("s1") && t.length < 120) {
      const m = /^(dgnr|tgnr|gnr)s1([a-z2-7]{52})$/.exec(t);
      if (!m) return { valid: false, kind: "short", why: "form" };
      if (m[1] !== "dgnr") return { valid: false, kind: "short", why: "network", network: m[1] === "gnr" ? "mainnet" : "testnet" };
      const mine = own(t);
      return { valid: true, kind: "short", network: "devnet", short: t, own: mine, found: mine ? true : lookup ? true : null };
    }
    const m = /^(dgnr|tgnr|gnr)1([a-z2-7]+)$/.exec(t);
    if (!m || m[2].length < 2600) return { valid: false, kind: "full", why: "form", error: "address checksum" };
    if (m[1] !== "dgnr") return { valid: false, kind: "full", why: "network", network: m[1] === "gnr" ? "mainnet" : "testnet" };
    return { valid: true, kind: "full", network: "devnet", short: "dgnrs1" + b32(hashStr(t), 52), own: own(t), chars: t.length };
  }

  async send(b) {
    const w = this.need();
    this.confirm(w, b.password);
    const to = String(b.to || "").replace(/\s+/g, "").toLowerCase();
    if (!to) fail("enter the recipient's address");
    const who = this.resolve(null, { to });
    const amount = parseAmount(b.amount);
    if (amount == null || amount <= 0) fail("invalid amount");
    // With only a speed, the fee is the node's at this moment: here a little above the last
    // estimate, as when the backlog grew while the user looked at the confirm screen.
    const fee = b.fee ? parseAmount(b.fee) : ({ economy: MIN_FEE, fast: 5120 }[b.speed] || 2560) + 7;
    if (fee == null || fee < MIN_FEE || fee > MAX_FEE) fail("invalid fee");
    if (b.max_fee != null && b.max_fee !== "" && fee > Number(b.max_fee)) fail("Network fee went up, review again");
    const merge = amount > 50000000000, total = fee * (merge ? 3 : 1);
    if (amount + total > w.spendable) fail(`insufficient funds: ${fmt(w.spendable)} GNR spendable, ${fmt(amount + total)} GNR needed`);
    try {
      if (merge) {
        for (const [stage, round, sent, done] of [["merging", 1, 0, 0], ["merging", 1, 1, 0], ["merging", 1, 2, 0], ["waiting", 1, 2, 1], ["sending", 1, 2, 2]]) {
          this.progress = { stage, round, rounds: 1, total: 2, done, round_txs: 2, round_sent: sent, round_done: done };
          this.busy = "Preparing the payment.";
          await sleep(900);
        }
        this.progress = null;
      }
      this.busy = "Proving a zero-knowledge transfer...";
      await sleep(2200);
    } finally {
      this.busy = "";
      this.progress = null;
    }
    const txid = hex((Date.now() ^ amount) >>> 0);
    w.spendable -= amount + total;
    const full = to.length > 120 ? to : null;
    w.history.unshift({ txid, height: null, amount: -amount, fee, memo: String(b.memo || ""), to: who.short, to_full: full, time: now(), provable: true, kind: "out" });
    await this.save();
    return { txid, unconfirmed: null };
  }

  history(b, q) {
    const w = this.need(), kind = q.kind || "all", needle = String(q.q || "").trim().toLowerCase();
    const all = this.rows(w);
    const items = all.filter((e) => kind === "all" || (kind === "in" && e.kind === "in") || (kind === "out" && e.kind === "out") || (kind === "mining" && e.kind === "mining") || (kind === "pending" && e.height == null))
      .filter((e) => !needle || e.memo.toLowerCase().includes(needle) || e.txid.includes(needle) || (e.to || "").includes(needle) || String(e.height) === needle);
    const limit = Math.min(100, Math.max(1, Number(q.limit) || 15)), off = Number(q.offset) || 0;
    const sum = (f) => w.history.filter(f).reduce((a, e) => a + e.amount, 0);
    return { total: items.length, items: items.slice(off, off + limit), all: all.length, sums: { received: sum((e) => e.kind === "in"), sent: sum((e) => e.kind === "out"), mining: sum((e) => e.kind === "mining"), fees: w.history.filter((e) => e.kind === "out").reduce((a, e) => a + e.fee, 0) } };
  }

  async contactSave(b) {
    const w = this.need(), name = String(b.name || "").trim(), addr = String(b.address || "").replace(/\s+/g, "").toLowerCase();
    if (!name) fail("give the contact a name");
    if (name.length > 60) fail("a name is at most 60 characters");
    if (addrLike(name)) fail("a contact's name cannot look like an address");
    const r = this.check(addr, false);
    if (!r.valid) fail("this is not a valid devnet address");
    const same = w.contacts.find((c) => c.id !== b.id && c.short === r.short);
    if (same) fail(`this address is saved already, as “${same.name}”`);
    const named = w.contacts.find((c) => c.id !== b.id && c.name.toLowerCase() === name.toLowerCase());
    if (named) fail(`there is a contact named “${named.name}” already: give this one another name`);
    let c = w.contacts.find((x) => x.id === b.id);
    if (b.id && !c) fail("this contact is gone: it may have been deleted");
    if (c && c.address !== addr) this.confirm(w, b.password);
    if (!c) { c = { id: hex(Date.now() & 0xffffff, 16), added: now() }; w.contacts.push(c); }
    Object.assign(c, { name, address: addr, short: r.short, full: r.kind === "full", note: String(b.note || "").slice(0, 300), updated: now() });
    await this.save();
    return { contact: c };
  }

  async contactImport(b) {
    const w = this.need();
    this.confirm(w, b.password);
    let d;
    try { d = JSON.parse(String(b.data || "")); } catch (e) { fail("this is not a contacts file"); }
    const list = Array.isArray(d && d.contacts) ? d.contacts : fail("this is not a contacts file");
    let added = 0, known = 0, invalid = 0, names = 0, address_names = 0;
    for (const x of list) {
      const r = this.check(String(x.address || ""), false);
      if (!r.valid || !x.name) { invalid++; continue; }
      if (addrLike(x.name)) { address_names++; continue; }
      if (w.contacts.some((c) => c.address === x.address)) { known++; continue; }
      if (w.contacts.some((c) => c.name === x.name)) { names++; continue; }
      w.contacts.push({ id: "c" + hex(hashStr(x.address), 6), name: String(x.name).slice(0, 60), address: x.address, short: r.short, full: r.kind === "full", note: String(x.note || "").slice(0, 300) });
      added++;
    }
    await this.save();
    return { added, known, names, invalid, address_names, full: 0 };
  }

  vaults() {
    const w = this.need(), tip = this.tipNow();
    const vaults = w.vaults.map((v) => {
      const due = v.open && v.refund_height <= tip;
      const left = Math.max(0, v.refund_height - (tip + 1));
      return { ...v, due, can_refund: due && v.open, blocks_left: left, secs_left: left * 60, fee_text: "0.00002560", keep_private: false, imported: false, dormant: false, next: null, spent_height: null, error: null, renew_error: null };
    });
    const locked = vaults.filter((v) => v.open).reduce((a, v) => a + v.value, 0);
    return { active: true, reason: null, tip, network: "devnet", block_secs: 60, min_blocks: 10, max_blocks: 5259600, spend_fee_text: "0.00002560", min_value_text: "0.00100000", locked, locked_text: fmt(locked), vaults, removed: [], vault_wallets: [] };
  }

  async vaultCreate(b) {
    const w = this.need();
    this.confirm(w, b.password);
    const amount = parseAmount(b.amount);
    if (!amount) fail("invalid amount");
    const blocks = Number(b.blocks);
    if (!(blocks >= 10)) fail("A vault lasts at least 10 blocks");
    if (b.kind !== "time" && !this.check(String(b.recipient || ""), false).valid) fail("this is not a valid devnet address");
    if (amount + 5120 > w.spendable) fail(`insufficient funds: ${fmt(w.spendable)} GNR spendable`);
    await sleep(1500);
    w.spendable -= amount + 2560;
    const v = vault(w.seed, "v" + hex(Date.now() & 0xffffff, 6), b.kind, this.tipNow(), 0, blocks, { label: b.label, value: amount, recipient: b.recipient ? String(b.recipient).slice(0, 80) : null });
    v.confirmed = false;
    v.word = !!b.word;
    w.vaults.unshift(v);
    await this.save();
    setTimeout(() => { v.confirmed = true; this.save(); }, 8000);
    return { txid: hex(Date.now() >>> 0), vault: v };
  }

  async vaultEnd(b, path) {
    const w = this.need();
    if (path === "claim") this.confirm(w, b.password);
    const v = w.vaults.find((x) => x.id === b.id) || fail("no such vault");
    v.open = false;
    v.path = path;
    v.can_cancel = v.can_renew = v.can_refund = v.can_code = false;
    w.spendable += v.value - 2560;
    await this.save();
  }

  board() {
    const w = this.need();
    const mine = w.offers.filter((o) => !o.cancelled);
    return {
      board: "https://genoryn.io", market: this.market(), offers: OFFERS.concat(mine.map((o) => ({ ...o, mine: true }))),
      my_offers: w.offers, my_takes: [], in_progress: [{ id: "p1", side: "sell_gnr", gnr: 3000000000, sats: 291000, price: 9700, gnr_text: fmt(3000000000), btc_text: btcText(291000), funded: true, age: 600 }],
      quick: w.quick, for_sale_gnr: OFFERS.filter((o) => o.side === "sell_gnr").reduce((a, o) => a + o.gnr, 0), wanted_sats: OFFERS.filter((o) => o.side === "buy_gnr").reduce((a, o) => a + o.sats, 0), issued: 2410000 * COIN, hold_secs: 604800,
    };
  }

  async boardPublish(b) {
    const w = this.need();
    this.confirm(w, b.password);
    const gnr = parseAmount(b.gnr), btc = parseAmount(b.btc);
    if (!gnr || !btc) fail("Enter both amounts");
    if (b.side === "sell_gnr" && gnr + 7680 > w.spendable) fail(`insufficient funds: ${fmt(w.spendable)} GNR spendable`);
    if (b.side === "buy_gnr" && btc + 1000 > w.btc.confirmed) fail(`Add bitcoin to your balance first: it has ${btcText(w.btc.confirmed)} BTC free, the offer needs ${btcText(btc + 1000)} BTC.`);
    if (btc < 10000) fail("offer at least 10,000 sat");
    const price = Math.round(btc / (gnr / COIN)), hours = Math.min(720, Math.max(1, Number(b.hours) || 24));
    const lots = b.auto ? 3 : 1, ids = [];
    for (let i = 0; i < lots; i++) {
      const id = hex((Date.now() + i) & 0xffffff, 32);
      ids.push(id);
      w.offers.unshift({ id, side: b.side, gnr: Math.floor(gnr / lots), sats: Math.floor(btc / lots), price, gnr_text: fmt(Math.floor(gnr / lots)), btc_text: btcText(Math.floor(btc / lots)), online: true, auto: b.auto ? { min: b.min || null } : null, expires_in: hours * 3600, created: now(), preparing: !!b.auto, taken: false, expired: false, cancelled: false });
    }
    await this.save();
    return b.auto ? { id: ids[0], ids, lots, listed: false, fund: null, auto: true } : { id: ids[0], listed: true, fund: null };
  }

  async boardTake(b) {
    const w = this.need();
    this.confirm(w, b.password);
    const o = OFFERS.find((x) => x.id === b.id) || fail("this offer is no longer on the board");
    if (String(b.gnr ?? "") !== String(o.gnr) || String(b.sats ?? "") !== String(o.sats) || b.side !== o.side) fail("The offer changed. Check the new terms.");
    if (o.online === false) fail("the maker's wallet is not online right now");
    const buy = o.side === "sell_gnr";
    if (buy && o.sats + 1000 > w.btc.confirmed) fail(`Add bitcoin to your balance first: it has ${btcText(w.btc.confirmed)} BTC free, this offer needs ${btcText(o.sats + 1000)} BTC.`);
    const s = swap(w.seed ^ hashStr(o.id), "t", buy ? "btc_seller" : "gnr_seller", "requested", o.gnr, o.sats);
    s.status = "Asking the maker's wallet.";
    s.cancellable = true;
    w.swaps.unshift(s);
    await this.save();
    return { ok: true, id: s.id };
  }

  quote(b) {
    const buy = b.side !== "sell", unit = b.unit || (buy ? "btc" : "gnr"), m = this.market();
    const amt = Number(String(b.amount || "").replace(/,/g, ""));
    if (!(amt > 0)) fail("enter an amount");
    const usd = m.btc_usd, list = OFFERS.filter((o) => o.side === (buy ? "sell_gnr" : "buy_gnr") && o.online !== false && Math.abs(o.price / 9700 - 1) <= 0.1)
      .sort((x, y) => (buy ? x.price - y.price : y.price - x.price));
    let wantSats = unit === "btc" ? amt * 1e8 : unit === "usd" ? amt / usd * 1e8 : null, wantGnr = unit === "gnr" ? amt * COIN : null;
    const parts = [];
    let gnr = 0, sats = 0;
    for (const o of list) {
      if (parts.length >= 3) break;
      const leftG = wantGnr != null ? wantGnr - gnr : (wantSats - sats) / o.price * COIN;
      if (leftG <= 0) break;
      const g = Math.min(o.gnr, Math.floor(leftG)), s = Math.round(g / COIN * o.price);
      parts.push({ gnr_text: fmt(g), btc_text: btcText(s), price: o.price, id: o.id });
      gnr += g; sats += s;
    }
    const price = gnr ? Math.round(sats / (gnr / COIN)) : 0;
    const enough = wantGnr != null ? gnr >= wantGnr - 1 : sats >= wantSats - 1;
    /* Every offer on this side, whatever its distance from the market price, one part each. */
    const options = OFFERS.filter((o) => o.side === (buy ? "sell_gnr" : "buy_gnr") && o.online !== false).map((o) => {
      const g = Math.min(o.gnr, Math.floor(wantGnr != null ? wantGnr : wantSats / o.price * COIN)), s = Math.round(g / COIN * o.price);
      return { id: o.id, gnr: g, sats: s, gnr_text: fmt(g), btc_text: btcText(s), price: o.price, vs_market: (o.price / 9700 - 1) * 100, far: Math.abs(o.price / 9700 - 1) > 0.1, fee: 2200, short: wantGnr != null ? g < wantGnr - 1 : s < wantSats - 1 };
    }).filter((o) => o.gnr > 0).sort((x, y) => (buy ? x.price - y.price : y.price - x.price) || y.gnr - x.gnr).slice(0, 20);
    return {
      buying: buy, gnr, sats, price, fee: 2200, parts, options, can: parts.length > 0, why: parts.length || options.length ? "" : "Nothing to swap with right now.",
      short: !enough && parts.length > 0, big: false, guard: { pct: 10 }, minutes: 15, limit: Math.round(price * (buy ? 1.02 : 0.98)),
      vs_market: price ? (price / 9700 - 1) * 100 : null, btc_usd: usd,
    };
  }

  async quickStart(b) {
    const w = this.need();
    this.confirm(w, b.password);
    const q = this.quote(b);
    let parts = q.parts, gnr = q.gnr, sats = q.sats;
    if (b.offer) {
      const p = q.options.find((o) => o.id === b.offer) || fail("this offer is no longer on the board");
      if (Number(b.gnr) !== p.gnr || Number(b.sats) !== p.sats) fail("prices moved since you looked: look at the new quote and swap again");
      parts = [{ gnr_text: p.gnr_text, btc_text: p.btc_text, price: p.price, id: p.id }]; gnr = p.gnr; sats = p.sats;
    } else if (!q.can) fail(q.why);
    if (q.buying && sats + 3000 > w.btc.confirmed) fail(`Add bitcoin to your balance first: it has ${btcText(w.btc.confirmed)} BTC free, this needs ${btcText(sats + 3000)} BTC.`);
    w.quick.unshift({ id: "q" + hex(Date.now() >>> 0, 8), buying: q.buying, created: now(), done: false, status: "Contacting the makers.", want: q.buying ? { gnr } : { sats }, parts: parts.map((p) => ({ ...p, state: "running", stage: "requested", status: "Waiting for the maker's wallet." })) });
    await this.save();
    return { parts: parts.length };
  }

  tradeSummary() {
    const t = now(), days = [];
    for (let i = 29; i >= 0; i--) { const d = t - (t % 86400) - i * 86400; const p = 9000 + Math.round(Math.sin(i / 4) * 400 + (29 - i) * 25); days.push({ day: d, swaps: 3 + (i % 5), gnr: (20 + i) * COIN * 10, sats: (20 + i) * 10 * p, low: p - 150, high: p + 180, median: p, vwap: p + 10, verified: 2 + (i % 4) }); }
    const fig = { swaps: 412, verified: 377, gnr: 51234 * COIN, sats: 497000000, low: 7100, high: 10400, median: 9650, vwap: 9700, first: t - 86400 * 60, last: t - 1200 };
    return { all: { ...fig, verified_figures: { ...fig } }, day: { swaps: 12, verified: 11, gnr: 1210 * COIN, sats: 11800000, low: 9500, high: 9900, median: 9720, vwap: 9740 }, days };
  }

  trades(b, q) {
    const r = rng(7), t = now(), all = [];
    for (let i = 0; i < 120; i++) { const g = Math.round((1 + r() * 300) * COIN / 1e6) * 1e6, p = Math.round(9700 * (0.94 + r() * 0.1)); all.push({ hash: hex(5000 + i), at: t - i * 3100 - 600, price: p, gnr: g, sats: Math.round(g / COIN * p), verified: i % 7 !== 3 }); }
    const off = Number(q.offset) || 0, lim = Math.min(200, Number(q.limit) || 50);
    return { swaps: all.slice(off, off + lim), total: all.length, more: off + lim < all.length };
  }

  refunds() {
    const w = this.need(), t = now();
    return {
      balance: w.btc.address, backend: this.btcBackend().replace(/^(esplora|rpc):/, "").replace(/^https?:\/\/([^@/]*@)?/, ""), explorer: "https://mempool.space", away: null,
      in_balance: w.btc.confirmed, waiting: 120000, at_deposits: 0,
      rows: [
        { kind: "swap-refund", state: "balance", sats: 450000, address: w.btc.address, txid: hex(w.seed ^ 600), time: t - 86400, proof: "gnrbtcproof1" + b32(w.seed ^ 601, 120) },
        { kind: "contract-waiting", state: "waiting", sats: 120000, address: "bcrt1q" + b32(w.seed ^ 602, 58), refund_after: 214020, secs_left: 5400, blocks_left: 9, running: false, proof: "gnrbtcproof1" + b32(w.seed ^ 603, 120) },
        { kind: "offer-open", state: "open", sats: 401380, address: "bcrt1q" + b32(w.seed ^ 606, 38), proof: "gnrbtcproof1" + b32(w.seed ^ 607, 120) },
        { kind: "contract-waiting", state: "waiting", sats: 190000, address: "bcrt1q" + b32(w.seed ^ 608, 58), refund_after: 214060, secs_left: 9000, blocks_left: 15, running: true, proof: "gnrbtcproof1" + b32(w.seed ^ 609, 120) },
        { kind: "sale-paid", state: "sent", sats: 800000, address: w.btc.address, spent: { txid: hex(w.seed ^ 604), sats: 790000, to: "bcrt1q" + b32(0x99, 38) }, proof: "gnrbtcproof1" + b32(w.seed ^ 605, 120) },
      ],
    };
  }

  refundCheck(b) {
    const t = String(b.text || "").trim();
    if (!t) fail("Paste a proof, a Bitcoin transaction id or a Bitcoin address");
    if (/^gnrbtcproof1/.test(t)) {
      return { kind: "proof", proof: { kind: "swap-refund", sats: 450000, to: "bcrt1qexample" }, report: { verdict: "matches", checks: [
        { code: "tx_found", level: "ok", vals: { txid: hex(11) } },
        { code: "output", level: "ok", vals: { vout: 0, sats: 450000, address: "bcrt1q" + b32(12, 38) } },
        { code: "block", level: "ok", vals: { block: 213990, time: now() - 86400 } },
        { code: "unspent", level: "info", vals: { address: "bcrt1q" + b32(12, 38) } },
      ] } };
    }
    if (/^[0-9a-f]{64}$/i.test(t)) return { kind: "tx", txid: t, tx: { txid: t, block: 213990, time: now() - 7200, inputs: [{ address: "bcrt1q" + b32(13, 38) }], outputs: [{ address: "bcrt1q" + b32(14, 38), sats: 450000 }] } };
    fail("this is neither a proof, a Bitcoin transaction id nor a Bitcoin address");
  }

  btc() {
    const w = this.need(), b = w.btc, committed = w.swaps.some((s) => !s.finished && s.role === "btc_seller") ? 245000 : 0;
    return { network: "regtest", address: b.address, total: b.confirmed + b.pending, confirmed: b.confirmed, pending: b.pending, change: 0, committed, free: Math.max(0, b.confirmed - committed), pay_fee: 1000, offer_reserve: 1000, btc_usd: 98250, deposits: [], now: now(), pending_since: null, waiting: null };
  }

  async btcSend(b) {
    const w = this.need(), addr = String(b.address || "").trim();
    if (!/^(bc1|tb1|bcrt1)[a-z0-9]{20,80}$/.test(addr)) fail("this is not a Bitcoin address of this network");
    const free = w.btc.confirmed, fee = 700;
    const amount = String(b.amount || "max").trim().toLowerCase() === "max" ? free - fee : Math.round(Number(b.amount) * 1e8);
    if (!(amount > 546)) fail("the amount is too small to send");
    if (amount + fee > free) fail(`there is ${btcText(free)} BTC in the balance; this needs ${btcText(amount + fee)} BTC`);
    const pv = { network: "regtest", address: addr, amount, fee, total: amount + fee, left: free - amount - fee };
    if (b.preview) return pv;
    this.confirm(w, b.password);
    if (String(b.sats ?? "") !== String(amount)) fail("The amount or the fee changed since you looked. Check it again.");
    w.btc.confirmed -= amount + fee;
    await this.save();
    return { txid: hex(Date.now() >>> 0), ...pv };
  }
}
