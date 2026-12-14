/* Requests to the wallet engine in the service worker. The same paths and the same JSON as the
   desktop wallet's local server: api('/api/state'), api('/api/send', {...}). */
import { T, TR } from "./i18n.js";

/* A request the page makes by itself on a timer carries `_poll=1`: the engine counts only
   what a person did as use, so an open but unused page still lets the wallet lock itself. */
export const pollPath = (path) => path + (path.includes("?") ? "&" : "?") + "_poll=1";

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let walletReader = () => null, walletResync = () => {}, resyncingWallet = null;
export function bindWalletReader(reader, resync = () => {}) { walletReader = reader; walletResync = resync; }
const walletChanged = () => {
  const error = new Error(T("The active wallet changed. Review this action again."));
  error.walletChanged = true;
  return error;
};
function resyncWallet() {
  if (!resyncingWallet) resyncingWallet = Promise.resolve().then(walletResync).catch(() => {}).finally(() => { resyncingWallet = null; });
}
/* The worker was not there to take the message (stopped, or still starting): it never saw it. */
const NOT_THERE = /Receiving end does not exist|Could not establish connection/i;
/* The worker stopped after taking it (Chrome stopped it, or the extension was updated). */
const CUT = /message (port|channel) closed|response was received|Extension context invalidated/i;
const engineGone = (cut) => {
  const e = new Error(cut ? T("the wallet engine stopped while it was answering; try again in a moment") : TR("the wallet engine did not answer; try again in a moment"));
  e.engine = true;
  return e;
};
/* An action the engine may have carried out before it stopped (a payment may be on its way). */
const maybeDone = () => {
  const e = new Error(T("This may already have gone through. Check History or Your swaps before you try again."));
  e.engine = true;
  e.maybeDone = true;
  return e;
};

async function send(msg) {
  try { return await chrome.runtime.sendMessage(msg); } catch (e) { const m = String(e && e.message || e); return { transport: NOT_THERE.test(m) ? "not-there" : CUT.test(m) ? "cut" : "other", error: m }; }
}

/* A question (GET) is asked again when the worker was not there or stopped while answering
   (Chrome wakes it with the next message); an action (POST) only when the worker never got
   it, since one that started may have been done. Actions run as jobs (see background.js). */
export async function api(path, body, opts) {
  const context = walletReader();
  if (opts && opts.poll) path = pollPath(path);
  const post = !!body;
  const scopedRead = !post && !/^\/api\/(state|wallets)(\?|$)/.test(path);
  const msg = { type: "api", method: post ? "POST" : "GET", path, body: body || null, job: post };
  if (post || scopedRead) {
    const walletId = opts && opts.walletId != null ? opts.walletId : context && context.id;
    if (walletId) msg.walletId = walletId;
  }
  let r;
  for (let i = 0; ; i++) {
    r = await send(msg);
    // An action is sent again only when the worker surely never got it ("not there").
    const retry = post ? !!r && r.transport === "not-there" : r == null || !!r.transport;
    if (!retry || i >= 4) break;
    await sleep(120 * 2 ** i);
  }
  if (post && (r == null || (r.transport && r.transport !== "not-there"))) throw maybeDone();
  if (r == null || r.transport) throw engineGone(r && r.transport === "cut");
  if (post && r.ok && r.job) r = await jobDone(r.job);
  if (!r.ok) {
    if (r.error === "The active wallet changed. Review this action again.") { resyncWallet(); throw walletChanged(); }
    const e = new Error(TR(r.error) || r.error || "error");
    e.raw = r.error || "";
    throw e;
  }
  const scoped = scopedRead
    || post && /^\/api\/(proof|verify-proof|reveal|wallets\/(reveal|export))(\?|$)/.test(path);
  if (scoped && context && context.generation !== (walletReader() || {}).generation) throw walletChanged();
  return r.data;
}

/* Waits for a job's result: asked often at first, then every half second. */
async function jobDone(id) {
  for (let i = 0; ; i++) {
    await sleep(i < 10 ? 60 : i < 40 ? 200 : 500);
    const r = await send({ type: "job", id });
    if (r == null || r.transport) {
      if (r && r.transport === "not-there" && i < 3) continue;
      throw maybeDone();
    }
    // The worker restarted (its jobs are gone) or the wallet was locked meanwhile: never sent again.
    if (r.lost) throw maybeDone();
    if (r.done) return r.out || { ok: false, error: "error" };
  }
}

export async function hello() {
  for (let i = 0; i < 3; i++) {
    const r = await send({ type: "hello" });
    if (r && !r.transport) return r;
    await sleep(150 * 2 ** i);
  }
  return null;
}

/* An open port keeps the service worker (and the engine's wallets) running while this page is
   open; a ping every 20 s keeps it from being stopped as idle. */
let port = null, pinger = null;
export function keepAlive() {
  const connect = () => {
    try {
      port = chrome.runtime.connect({ name: "ui" });
      // The worker stopped (Chrome, or an update): read the reason so it is not logged as an error, then connect again.
      port.onDisconnect.addListener(() => { void chrome.runtime.lastError; port = null; setTimeout(connect, 1000); });
    } catch (e) { setTimeout(connect, 2000); }
  };
  connect();
  clearInterval(pinger);
  pinger = setInterval(() => { try { if (port) port.postMessage({ type: "ping" }); } catch (e) {} }, 20000);
}

/* Settings of this browser profile's pages (language, theme, sounds, value): not the
   wallet's, which the engine keeps. */
const PREFS = "ui:prefs";
export async function loadPrefs() {
  try { return (await chrome.storage.local.get(PREFS))[PREFS] || {}; } catch (e) { return {}; }
}
export async function savePrefs(p) {
  try { await chrome.storage.local.set({ [PREFS]: p }); } catch (e) {}
}
