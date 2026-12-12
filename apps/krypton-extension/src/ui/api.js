/* Requests to the wallet engine in the service worker. The same paths and the same JSON as the
   desktop wallet's local server: api('/api/state'), api('/api/send', {...}). */
import { TR } from "./i18n.js";

/* A request the page makes by itself on a timer carries `_poll=1`: the engine counts only
   what a person did as use, so an open but unused page still lets the wallet lock itself. */
export const pollPath = (path) => path + (path.includes("?") ? "&" : "?") + "_poll=1";

export async function api(path, body, opts) {
  if (opts && opts.poll) path = pollPath(path);
  let r;
  try {
    r = await chrome.runtime.sendMessage({ type: "api", method: body ? "POST" : "GET", path, body: body || null });
  } catch (e) {
    throw new Error(TR("the wallet engine did not answer; try again in a moment"));
  }
  if (!r) throw new Error(TR("the wallet engine did not answer; try again in a moment"));
  if (!r.ok) {
    const e = new Error(TR(r.error) || r.error || "error");
    e.raw = r.error || "";
    throw e;
  }
  return r.data;
}

export async function hello() {
  try { return await chrome.runtime.sendMessage({ type: "hello" }); } catch (e) { return null; }
}

/* An open port keeps the service worker (and the engine's wallets) running while this page is
   open; a ping every 20 s keeps it from being stopped as idle. */
let port = null, pinger = null;
export function keepAlive() {
  const connect = () => {
    try {
      port = chrome.runtime.connect({ name: "ui" });
      port.onDisconnect.addListener(() => { port = null; setTimeout(connect, 1000); });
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
