/* The extension's service worker: it runs the wallet engine, answers the pages of this
   extension (and nothing else), and lets the engine do its background work (sync, swaps,
   vaults) every 30 seconds, every few seconds while a page of the wallet is open.
   Unlocked wallets live only in this worker's memory: when Chrome stops the worker, they
   lock. Nothing that opens a wallet is ever written down here. */
import { createEngine, engineStats, MOCK, NETWORK } from "./engine.js";
import { host, activity } from "./host.js";

const ID = chrome.runtime.id;
const ORIGIN = `chrome-extension://${ID}`;
const PATH = /^\/api\/[a-z0-9][a-z0-9/-]{0,80}(\?[\x21-\x7e]{0,4000})?$/i;
const TICK_OPEN_MS = 5000;
/* When this worker started: a page can tell that Chrome stopped and restarted it. */
const STARTED = Date.now();

let enginePromise = null;
function engine() {
  if (!enginePromise) enginePromise = createEngine(host).catch((e) => { enginePromise = null; throw e; });
  return enginePromise;
}

const text = (e) => (typeof e === "string" ? e : e && e.message ? e.message : String(e));

/* One round of background work at a time; a round asked for meanwhile joins the running one. */
let ticking = null, tickAt = 0;
function tick() {
  if (!ticking) {
    tickAt = Date.now();
    ticking = engine()
      .then((e) => e.tick())
      .catch((e) => { console.warn("tick:", text(e)); keep(tickErrors, { at: Date.now(), error: text(e).slice(0, 300) }, 10); })
      .finally(() => { ticking = null; });
  }
  return ticking;
}

function ensureAlarm() {
  chrome.alarms.get("tick", (a) => { if (!a) chrome.alarms.create("tick", { periodInMinutes: 0.5, delayInMinutes: 0.5 }); });
}
chrome.runtime.onInstalled.addListener(ensureAlarm);
chrome.runtime.onStartup.addListener(ensureAlarm);
chrome.alarms.onAlarm.addListener((a) => { if (a.name === "tick") tick(); });
ensureAlarm();

/* Only this extension's own pages: no web page, no other extension (there is no
   externally_connectable, and no onMessageExternal listener either). */
function ownPage(sender) {
  return !!sender && sender.id === ID && typeof sender.url === "string" && sender.url.startsWith(ORIGIN + "/")
    && (sender.origin == null || sender.origin === ORIGIN);
}

/* What the engine is doing, for this extension's own pages: requests still running with
   their age, the last ones done, the last background errors. Paths only (no query, no
   body), so nothing a person typed is kept. */
const pending = new Map();
const recent = [];
const tickErrors = [];
let seq = 0;
const keep = (list, item, n) => { list.push(item); if (list.length > n) list.shift(); };

async function api(msg) {
  const { method, path, body } = msg;
  if (method !== "GET" && method !== "POST") return { ok: false, error: "bad request" };
  if (typeof path !== "string" || !PATH.test(path)) return { ok: false, error: "bad request" };
  if (body != null && (typeof body !== "object" || Array.isArray(body))) return { ok: false, error: "bad request" };
  const t = performance.now(), id = ++seq, p = path.split("?")[0];
  pending.set(id, { m: method, p, at: Date.now() });
  try {
    const out = await (await engine()).handle(method, path, body == null ? "" : JSON.stringify(body));
    return { ok: true, data: JSON.parse(out), ms: Math.round(performance.now() - t) };
  } catch (e) {
    return { ok: false, error: text(e), ms: Math.round(performance.now() - t) };
  } finally {
    pending.delete(id);
    keep(recent, { m: method, p, ms: Math.round(performance.now() - t) }, 40);
  }
}

/* Uncaught errors of this worker (a panic of the engine surfaces as one). */
const uncaught = [];
self.addEventListener("error", (e) => keep(uncaught, { at: Date.now(), error: String(e.message || e.error || e).slice(0, 400) }, 10));
self.addEventListener("unhandledrejection", (e) => keep(uncaught, { at: Date.now(), error: text(e.reason).slice(0, 400) }, 10));
const consoleError = console.error.bind(console);
console.error = (...a) => { keep(uncaught, { at: Date.now(), error: a.map(text).join(" ").slice(0, 600) }, 10); consoleError(...a); };

function diag() {
  const now = Date.now();
  return { pending: [...pending.values()].map((x) => ({ m: x.m, p: x.p, age_ms: now - x.at })), recent, tick_errors: tickErrors, tick_age_ms: ticking ? now - tickAt : null, uncaught,
    host: { running: [...activity.running.values()].map((x) => ({ what: x.what, age_ms: now - x.at })), last_http: activity.http.slice(-12), sleeps: activity.sleeps, slept_ms: activity.slept_ms } };
}

chrome.runtime.onMessage.addListener((msg, sender, reply) => {
  if (!ownPage(sender) || !msg || typeof msg !== "object") return false;
  if (msg.type === "hello") {
    reply({ ok: true, mock: MOCK, network: NETWORK, version: chrome.runtime.getManifest().version, started: STARTED, stats: engineStats() });
    return false;
  }
  if (msg.type === "diag") {
    reply(diag());
    return false;
  }
  if (msg.type !== "api") return false;
  api(msg).then(reply);
  return true;
});

/* A page of the wallet keeps a port open and pings it: that keeps this worker running while
   the page is open, and background work runs often meanwhile. */
const ports = new Set();
let fast = null;
chrome.runtime.onConnect.addListener((port) => {
  if (port.name !== "ui" || !ownPage(port.sender)) { port.disconnect(); return; }
  ports.add(port);
  port.onMessage.addListener((m) => { if (m && m.type === "ping") port.postMessage({ type: "pong" }); });
  port.onDisconnect.addListener(() => {
    ports.delete(port);
    if (!ports.size && fast) { clearInterval(fast); fast = null; }
  });
  if (!fast) fast = setInterval(tick, TICK_OPEN_MS);
  tick();
});
