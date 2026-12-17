/* Offline service-worker regression test. Use the actual worker and host with
   a synthetic engine, Chrome events and fetch. No wallet or node is opened. */
import assert from "node:assert/strict";
import { copyFile, mkdtemp, rmdir, unlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { test } from "node:test";

test("diagnostics and worker logs omit wallet data, including during failures", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "gnr-diag-"));
  const files = ["background.js", "distribution.js", "request-guard.js", "host.js"];
  t.after(async () => {
    for (const file of [...files, "engine.js", "package.json"]) await unlink(join(dir, file));
    await rmdir(dir);
  });
  for (const file of files) await copyFile(new URL("../src/" + file, import.meta.url), join(dir, file));
  await writeFile(join(dir, "package.json"), '{"type":"module"}');
  await writeFile(join(dir, "engine.js"), `
    export const MOCK = true, NETWORK = "devnet", engineStats = () => ({});
    export const createEngine = async () => {
      console.error("marker-initialization");
      return {
        async tick() { throw Error("marker-tick"); },
        async handle() { throw Error("marker-handler"); }
      };
    };
  `);

  const messages = [], events = {};
  const listener = (name) => ({ addListener(fn) { events[name] = fn; } });
  const id = "synthetic";
  const sender = { id, url: "chrome-extension://" + id + "/popup.html" };
  let finish;
  const wait = new Promise((resolve) => { finish = resolve; });
  const storage = async () => { await wait; return {}; };
  const globals = {
    chrome: {
      runtime: { id, onMessage: listener("message"), onConnect: listener("connect"),
        onStartup: listener("startup"), onInstalled: listener("installed") },
      alarms: { get: (_, cb) => cb({}), onAlarm: listener("alarm") },
      permissions: { contains: async () => true },
      storage: { local: { get: storage, set: storage, remove: storage } },
    },
    self: { addEventListener(name, fn) { events[name] = fn; } },
    fetch: async (url) => {
      await wait;
      if (url.endsWith("/ok")) return new Response("marker-response", { status: 201 });
      throw Error("marker-network");
    },
    console: { error: (...args) => messages.push(args), warn: (...args) => messages.push(args) },
  };
  for (const [key, value] of Object.entries(globals)) {
    const old = Object.getOwnPropertyDescriptor(globalThis, key);
    t.after(() => { if (old) Object.defineProperty(globalThis, key, old); else delete globalThis[key]; });
    globalThis[key] = value;
  }
  await import(pathToFileURL(join(dir, "background.js")));
  const { host, activity } = await import(pathToFileURL(join(dir, "host.js")));
  const ask = (msg) => new Promise((resolve) => events.message(msg, sender, resolve));
  const diag = () => ask({ type: "diag" });
  const clean = (data) => assert.doesNotMatch(JSON.stringify(data), /marker|\.invalid|\/api\//i);
  assert.equal(events.message({ type: "diag" }, { id, url: "https://other.invalid" }, assert.fail), false);

  const base = "https://marker-host.invalid";
  const network = host.http({ url: base + "/marker-path?marker-query" });
  const pending = [host.get("marker-key"), host.set("marker-key", [1]), host.delete("marker-key")];
  const reply = ask({ type: "api", method: "POST", path: "/api/marker-path?marker-query", body: { memo: "marker-body" } });
  const live = await diag();
  assert.deepEqual(live.pending.map((x) => x.m), ["POST"]);
  assert.deepEqual(live.host.running.map((x) => x.what), ["http", "get", "set", "delete"]);
  clean([live, [...activity.running]]);
  finish();
  await Promise.all(pending);
  await assert.rejects(network, (e) => e === "marker-host.invalid: marker-network");
  assert.equal((await reply).error, "marker-handler");
  assert.equal((await host.http({ url: base + "/ok" })).status, 201);
  await assert.rejects(host.http({ url: base, method: "marker-method" }), /not allowed/);

  events.alarm({ name: "tick" });
  await new Promise((resolve) => setImmediate(resolve));
  for (const name of ["error", "unhandledrejection"]) {
    const event = new Event(name, { cancelable: true });
    Object.assign(event, { reason: Error("marker-reason"), message: "marker-message" });
    events[name](event);
    assert.equal(event.defaultPrevented, true);
  }
  console.error("marker-log", { get message() { assert.fail("read console data"); } });
  const done = await diag();
  assert.equal(done.pending.length + done.host.running.length, 0);
  assert.deepEqual(done.recent.map((x) => x.m), ["POST"]);
  assert.deepEqual(done.tick_errors.map((x) => x.error), ["tick"]);
  assert.deepEqual(done.uncaught.map((x) => x.error), ["console", "error", "unhandledrejection", "console"]);
  assert.deepEqual(done.host.last_http.map((x) => x.status || x.error), ["request failed", 201, "request failed"]);
  clean([done, activity.http, messages]);
});
