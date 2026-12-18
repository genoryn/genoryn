/* The extension's service worker: it runs the wallet engine, answers the pages of this
   extension (and nothing else), and lets the engine do its background work (sync, swaps,
   vaults) every 30 seconds, every few seconds while a page of the wallet is open.
   Unlocked wallets live only in this worker's memory: when Chrome stops the worker, they
   lock. Nothing that opens a wallet is ever written down here. */
import { createEngine, engineStats, MOCK, NETWORK } from "./engine.js";
import { allowedRoute } from "./distribution.js";
import { createRequestGuard } from "./request-guard.js";
import { host, activity, lastInfoAt } from "./host.js";

const ID = chrome.runtime.id;
const ORIGIN = `chrome-extension://${ID}`;
const PATH = /^\/api\/[a-z0-9][a-z0-9/-]{0,80}(\?[\x21-\x7e]{0,4000})?$/i;
const TICK_OPEN_MS = 5000;
const FIRST_TICK_MS = 1500;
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
    awake(true);
    ticking = engine()
      .then((e) => e.tick())
      .catch(() => keep(tickErrors, { at: Date.now(), error: "tick" }, 10))
      .finally(() => { ticking = null; awake(false); });
  }
  return ticking;
}

/* Chrome stops a worker that had no event for 30 seconds, even in the middle of a sync step or
   a payment that waits for blocks: while work runs, an extension call every 20 s counts as one. */
/* At most AWAKE_MAX_MS per stretch of work: a promise that never settles must not keep the
   worker (and an unlocked wallet) running for good. */
const AWAKE_MAX_MS = 15 * 60000;
let busy = 0, awakeTimer = null, awakeSince = 0;
function awake(on) {
  busy = Math.max(0, busy + (on ? 1 : -1));
  if (busy && !awakeTimer && !awakeSince) {
    awakeSince = Date.now();
    awakeTimer = setInterval(() => {
      if (Date.now() - awakeSince > AWAKE_MAX_MS) { clearInterval(awakeTimer); awakeTimer = null; return; }
      chrome.runtime.getPlatformInfo().catch(() => {});
    }, 20000);
  }
  if (!busy) { if (awakeTimer) clearInterval(awakeTimer); awakeTimer = null; awakeSince = 0; }
}

function ensureAlarm() {
  chrome.alarms.get("tick", (a) => { if (!a) chrome.alarms.create("tick", { periodInMinutes: 0.5, delayInMinutes: 0.5 }); });
}
chrome.runtime.onInstalled.addListener(ensureAlarm);
chrome.runtime.onStartup.addListener(ensureAlarm);
/* A round still running (a long sync step) would hold back the wallets' auto-lock, which runs
   at the start of a round or a request: a timer's request (`_poll=1`, not counted as use)
   lets the engine lock the wallets whose time is over. */
chrome.alarms.onAlarm.addListener((a) => {
  if (a.name !== "tick") return;
  if (ticking) engine().then((e) => e.handle("GET", "/api/state?_poll=1", "")).then(lockedNow, () => {});
  tick();
});
/* Once no wallet is unlocked, results of finished jobs are dropped (they may hold a wallet's data). */
function lockedNow(out) {
  // A job still running (an unlock in its key derivation) is kept: its page is waiting for it.
  try {
    const s = typeof out === "string" ? JSON.parse(out) : out;
    if (s && s.unlocked === false && !(s.wallet_names || []).some((w) => w.unlocked)) {
      for (const [k, j] of jobs) if (j.done) jobs.delete(k);
    }
  } catch (e) {}
}
ensureAlarm();

/* Only this extension's own pages: no web page, no other extension (there is no
   externally_connectable, and no onMessageExternal listener either). */
function ownPage(sender) {
  return !!sender && sender.id === ID && typeof sender.url === "string" && sender.url.startsWith(ORIGIN + "/")
    && (sender.origin == null || sender.origin === ORIGIN);
}

/* Diagnostics use only validated methods, fixed categories, counts and timing.
   A route or an exception can identify a wallet even without a query or body. */
const pending = new Map();
const recent = [];
const tickErrors = [];
let seq = 0;
const keep = (list, item, n) => { list.push(item); if (list.length > n) list.shift(); };

const guardedRequest = createRequestGuard();
async function api(msg) {
  const { method, path, body } = msg;
  if (method !== "GET" && method !== "POST") return { ok: false, error: "bad request" };
  if (typeof path !== "string" || !PATH.test(path) || !allowedRoute(path)) return { ok: false, error: "bad request" };
  if (body != null && (typeof body !== "object" || Array.isArray(body))) return { ok: false, error: "bad request" };
  const t = performance.now(), id = ++seq;
  pending.set(id, { m: method, at: Date.now() });
  awake(true);
  try {
    const generation = guardedRequest.generation(), started = Date.now();
    const data = JSON.parse(await guardedRequest(await engine(), msg));
    if (method === "GET" && /^\/api\/(state|wallets)(\?|$)/.test(path) && data &&
        generation === guardedRequest.generation()) {
      data.walletEpoch = STARTED + "-" + generation;
      data.readAt = started;
      data.infoAt = lastInfoAt;
    }
    return { ok: true, data, ms: Math.round(performance.now() - t) };
  } catch (e) {
    return { ok: false, error: text(e), ms: Math.round(performance.now() - t) };
  } finally {
    pending.delete(id);
    awake(false);
    keep(recent, { m: method, ms: Math.round(performance.now() - t) }, 40);
  }
}

/* A request that may take long (a payment that first merges notes waits for blocks) is a job:
   the page gets its number at once and asks for the result every moment. Chrome stops a worker
   whose single message stays unanswered for 5 minutes; short questions never come near that. */
const jobs = new Map();
let jobSeq = 0;
const JOB_KEEP_MS = 60000;
/* Answers that carry a wallet's secrets (its 24 words, a backup, an export, a vault's code,
   a payment disclosure or a new wallet's words) are never kept for later: always asked and answered directly. */
const NO_JOB = /^\/api\/(proof|verify-proof|reveal|create|wallets\/(reveal|export|add)|contacts\/export|trades\/export|vaults\/code)(\?|$)/;
/* Requests that lock wallets: every kept result goes with them. */
const LOCKS = /^\/api\/(lock|wallets\/lock|wallets\/lock-all)(\?|$)/;
function startJob(msg) {
  const id = `${STARTED}-${++jobSeq}`;
  const job = { done: false, out: null };
  jobs.set(id, job);
  api(msg).then((out) => {
    job.done = true; job.out = out;
    // A result nobody fetches (the page was closed) is dropped after a minute.
    setTimeout(() => { if (jobs.get(id) === job) jobs.delete(id); }, JOB_KEEP_MS);
  });
  return id;
}
function jobResult(id) {
  const j = jobs.get(id);
  if (!j) return { ok: true, lost: true };
  if (!j.done) return { ok: true, done: false };
  jobs.delete(id);
  return { ok: true, done: true, out: j.out };
}

/* Engine panics may reach console.error or the worker's default error reporter.
   Keep a fixed category without formatting or forwarding any exception data. */
const uncaught = [];
const consoleError = console.error.bind(console);
function reportFailure(category) {
  keep(uncaught, { at: Date.now(), error: category }, 10);
  consoleError("Wallet worker error", category);
}
for (const category of ["error", "unhandledrejection"]) {
  self.addEventListener(category, (event) => {
    if (event.cancelable) event.preventDefault();
    reportFailure(category);
  });
}
console.error = () => reportFailure("console");

/* Start the engine as soon as the worker loads, with error handling already in place. */
engine().catch(() => {});

function diag() {
  const now = Date.now();
  return { pending: [...pending.values()].map((x) => ({ m: x.m, age_ms: now - x.at })), recent, tick_errors: tickErrors, tick_age_ms: ticking ? now - tickAt : null, uncaught, jobs: jobs.size, awake_ms: awakeSince ? now - awakeSince : 0,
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
  if (msg.type === "job") {
    reply(jobResult(String(msg.id || "")));
    return false;
  }
  if (msg.type !== "api") return false;
  const p = typeof msg.path === "string" ? msg.path : "";
  if (msg.job && msg.method === "POST" && !NO_JOB.test(p) && !LOCKS.test(p)) {
    reply({ ok: true, job: startJob(msg) });
    return false;
  }
  api(msg).then((out) => {
    if (LOCKS.test(p)) jobs.clear();
    else if (p.startsWith("/api/state") && out.ok) lockedNow(out.data);
    reply(out);
  });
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
  // The page that just opened asks for its first view now: background work waits a moment,
  // so that view is never queued behind a sync step.
  setTimeout(tick, FIRST_TICK_MS);
});
