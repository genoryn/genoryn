/* The host the wallet engine runs on (crates/krypton-web/src/host.rs): HTTP to nodes and the
   Bitcoin server, a key-value store over chrome.storage.local, and the clock. The engine
   encrypts what it stores; this file only moves bytes. A failure rejects with a plain string,
   which is what the engine shows. */

/* Reached without asking: the project's node and the default Bitcoin servers (the engine
   falls back from mempool.space to blockstream.info). Anything else needs a host
   permission the user granted for it under Settings. */
export const DEFAULT_ORIGINS = ["https://genoryn.io", "https://mempool.space", "https://blockstream.info"];
const MAX_TIMEOUT = 180000;
const MAX_ANSWER = 64 << 20;
const MAX_BODY = 16 << 20;
const PREFIX = "e:";

/* An address the engine may ask: https to a named host, or plain http to this computer. */
export function checkUrl(raw) {
  let u;
  try { u = new URL(String(raw)); } catch (e) { throw "not a valid URL"; }
  if (u.username || u.password) throw "a URL with a user name or password is not allowed";
  const local = u.protocol === "http:" && (u.hostname === "127.0.0.1" || u.hostname === "localhost");
  if (u.protocol !== "https:" && !local) throw "only https:// addresses, or http:// on this computer, are allowed";
  return u;
}

/* The match pattern a permission for this address is asked and granted with. */
export function originPattern(u) {
  return `${u.protocol}//${u.hostname}/*`;
}

async function allowed(u) {
  if (DEFAULT_ORIGINS.includes(u.origin)) return true;
  try { return await chrome.permissions.contains({ origins: [originPattern(u)] }); } catch (e) { return false; }
}

function clamp(v, lo, hi, dflt) {
  const n = Number(v);
  return Number.isFinite(n) && n > 0 ? Math.min(hi, Math.max(lo, n)) : dflt;
}

export function toB64(bytes) {
  let s = "";
  for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode.apply(null, bytes.subarray(i, i + 0x8000));
  return btoa(s);
}

export function fromB64(s) {
  const bin = atob(s), out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

function storeKey(key) {
  if (typeof key !== "string" || !key || key.length > 256) throw "invalid storage key";
  return PREFIX + key;
}

function text(e) {
  return typeof e === "string" ? e : e && e.message ? e.message : String(e);
}

/* The host's recent work, for the diagnostics of this extension's own pages: requests by
   host and path (long segments shortened, no query), running or done, and sleeps. */
export const activity = { http: [], running: new Map(), sleeps: 0, slept_ms: 0 };
let httpSeq = 0;
const label = (u) => `${u.method || "GET"} ${u.host}${u.pathname.split("/").map((s) => (s.length > 16 ? s.slice(0, 8) + "…" : s)).join("/")}`;

async function http(req) {
  const u0 = checkUrl(req && req.url), id = ++httpSeq, t0 = Date.now(), what = label({ method: req && req.method, host: u0.host, pathname: u0.pathname });
  activity.running.set(id, { what, at: t0 });
  try {
    const r = await httpOnce(req);
    activity.http.push({ what, ms: Date.now() - t0, status: r.status });
    return r;
  } catch (e) {
    activity.http.push({ what, ms: Date.now() - t0, error: String(e).slice(0, 120) });
    throw e;
  } finally {
    activity.running.delete(id);
    if (activity.http.length > 60) activity.http.splice(0, activity.http.length - 60);
  }
}

async function httpOnce(req) {
  const u = checkUrl(req && req.url);
  if (!(await allowed(u))) throw `this extension may not reach ${u.host}: allow it under Settings`;
  const method = String(req.method || "GET").toUpperCase();
  if (method !== "GET" && method !== "POST") throw `method ${method} is not allowed`;
  const timeout = clamp(req.timeout, 1000, MAX_TIMEOUT, 30000);
  const max = clamp(req.maxBytes, 1, MAX_ANSWER, 4 << 20);
  const headers = new Headers();
  for (const pair of Array.isArray(req.headers) ? req.headers : []) {
    if (Array.isArray(pair) && pair.length === 2) headers.append(String(pair[0]), String(pair[1]));
  }
  let body;
  if (req.body != null) {
    body = req.body instanceof Uint8Array ? req.body : new Uint8Array(req.body);
    if (body.length > MAX_BODY) throw "the request is too large";
  }
  const ctl = new AbortController();
  let why = "";
  const timer = setTimeout(() => { why = `no answer from ${u.host} within ${Math.round(timeout / 1000)} s`; ctl.abort(); }, timeout);
  try {
    const r = await fetch(u.href, {
      method, headers, body, signal: ctl.signal,
      credentials: "omit", referrerPolicy: "no-referrer", redirect: "error", cache: "no-store", mode: "cors",
    });
    const declared = Number(r.headers.get("content-length"));
    if (declared > max) { why = `the answer of ${u.host} is too large`; ctl.abort(); throw why; }
    const parts = [];
    let total = 0;
    if (r.body) {
      const reader = r.body.getReader();
      for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        total += value.length;
        if (total > max) { why = `the answer of ${u.host} is too large`; ctl.abort(); throw why; }
        parts.push(value);
      }
    }
    const out = new Uint8Array(total);
    let at = 0;
    for (const p of parts) { out.set(p, at); at += p.length; }
    return { status: r.status, body: out };
  } catch (e) {
    throw why || `${u.host}: ${text(e)}`;
  } finally {
    clearTimeout(timer);
  }
}

async function get(key) {
  const k = storeKey(key);
  const o = await chrome.storage.local.get(k);
  return typeof o[k] === "string" ? fromB64(o[k]) : null;
}

async function set(key, value) {
  const k = storeKey(key);
  const bytes = value instanceof Uint8Array ? value : new Uint8Array(value);
  try {
    await chrome.storage.local.set({ [k]: toB64(bytes) });
  } catch (e) {
    throw `could not save in the browser's storage: ${text(e)}`;
  }
}

async function del(key) {
  await chrome.storage.local.remove(storeKey(key));
}

/* Every method rejects with a string: the engine turns a rejection into its error message. */
const guard = (f) => (...a) => f(...a).catch((e) => Promise.reject(text(e)));
/* Storage calls still running, for the diagnostics (their key only). */
const tracked = (kind, f) => async (key, ...rest) => {
  const id = ++httpSeq;
  activity.running.set(id, { what: `${kind} ${String(key).slice(0, 40)}`, at: Date.now() });
  try { return await f(key, ...rest); } finally { activity.running.delete(id); }
};

export const host = {
  http: guard(http),
  get: guard(tracked("get", get)),
  set: guard(tracked("set", set)),
  delete: guard(tracked("delete", del)),
  now: () => Date.now(),
  sleep: (ms) => {
    const d = Math.max(0, Math.min(Number(ms) || 0, 60000));
    activity.sleeps++;
    activity.slept_ms += d;
    return new Promise((r) => setTimeout(r, d));
  },
};
