/* The host object of src/host.js under Node, with a stand-in for chrome.* and a local HTTP
   server on a port the system picks.   node apps/krypton-extension/tests/host.test.mjs */
import assert from "node:assert/strict";
import http from "node:http";

const store = new Map();
let granted = ["http://127.0.0.1/*"];
globalThis.chrome = {
  permissions: { contains: async ({ origins }) => origins.every((o) => granted.includes(o)) },
  storage: { local: {
    get: async (k) => (store.has(k) ? { [k]: store.get(k) } : {}),
    set: async (o) => { for (const [k, v] of Object.entries(o)) store.set(k, v); },
    remove: async (k) => { store.delete(k); },
  } },
};
const { host, checkUrl } = await import("../src/host.js");

const server = http.createServer((req, res) => {
  if (req.url === "/small") { res.end("hello"); return; }
  if (req.url === "/echo") { const c = []; req.on("data", (d) => c.push(d)); req.on("end", () => res.end(JSON.stringify({ m: req.method, ct: req.headers["content-type"], cookie: req.headers.cookie || null, ref: req.headers.referer || null, body: Buffer.concat(c).toString() }))); return; }
  if (req.url === "/big") { res.writeHead(200); let n = 0; const t = setInterval(() => { res.write(Buffer.alloc(64 * 1024, 1)); if (++n >= 40) { clearInterval(t); res.end(); } }, 1); return; }
  if (req.url === "/declared") { res.writeHead(200, { "content-length": String(10 << 20) }); res.end(); return; }
  if (req.url === "/slow") { setTimeout(() => res.end("late"), 3000); return; }
  if (req.url === "/redirect") { res.writeHead(302, { location: "http://example.com/" }); res.end(); return; }
  res.writeHead(404); res.end("no");
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const base = `http://127.0.0.1:${server.address().port}`;
const results = [];
async function t(name, f) { try { await f(); results.push(["PASS", name]); } catch (e) { results.push(["FAIL", name, e && e.message ? e.message : String(e)]); } }
const rejects = async (p, re) => { let err = null; try { await p; } catch (e) { err = e; } assert.ok(err !== null, "expected a rejection"); assert.equal(typeof err, "string", "rejects with a plain string"); if (re) assert.match(err, re); };

await t("plain http to another host is refused", () => rejects(host.http({ url: "http://example.com/", method: "GET" }), /only https/));
await t("a URL with credentials is refused", () => rejects(host.http({ url: "https://u:p@genoryn.io/", method: "GET" }), /user name or password/));
await t("an https host without permission is refused", () => rejects(host.http({ url: "https://node.example.org/v1/info", method: "GET" }), /may not reach node\.example\.org/));
await t("a method other than GET and POST is refused", () => rejects(host.http({ url: base + "/small", method: "DELETE" }), /not allowed/));
await t("not a URL", () => rejects(host.http({ url: "::::", method: "GET" }), /not a valid URL/));
await t("checkUrl accepts https and loopback http", () => { checkUrl("https://genoryn.io/v1/info"); checkUrl("http://localhost:9000/"); checkUrl("http://127.0.0.1:1/"); });
await t("GET to this computer with permission", async () => {
  const r = await host.http({ url: base + "/small", method: "GET", headers: [], timeout: 5000, maxBytes: 1000 });
  assert.equal(r.status, 200);
  assert.ok(r.body instanceof Uint8Array);
  assert.equal(Buffer.from(r.body).toString(), "hello");
});
await t("POST with headers and a body; no cookie, no referrer", async () => {
  const r = await host.http({ url: base + "/echo", method: "POST", headers: [["content-type", "application/json"]], body: new TextEncoder().encode('{"a":1}'), timeout: 5000, maxBytes: 10000 });
  const j = JSON.parse(Buffer.from(r.body).toString());
  assert.deepEqual(j, { m: "POST", ct: "application/json", cookie: null, ref: null, body: '{"a":1}' });
});
await t("an answer longer than maxBytes is cut while streaming", () => rejects(host.http({ url: base + "/big", method: "GET", timeout: 10000, maxBytes: 100000 }), /too large/));
await t("an answer that declares more than maxBytes is refused at once", () => rejects(host.http({ url: base + "/declared", method: "GET", timeout: 10000, maxBytes: 1000 }), /too large/));
await t("the timeout gives up", () => rejects(host.http({ url: base + "/slow", method: "GET", timeout: 1000, maxBytes: 1000 }), /no answer .* within 1 s/));
await t("redirects are not followed", () => rejects(host.http({ url: base + "/redirect", method: "GET", timeout: 5000, maxBytes: 1000 })));
await t("a 404 is an answer, not an error", async () => { const r = await host.http({ url: base + "/nothing", method: "GET", timeout: 5000, maxBytes: 1000 }); assert.equal(r.status, 404); });
await t("storage round trip of every byte value", async () => {
  const bytes = new Uint8Array(70000).map((_, i) => i % 256);
  await host.set("wallet/main", bytes);
  assert.equal(typeof store.get("e:wallet/main"), "string");
  const back = await host.get("wallet/main");
  assert.deepEqual(Buffer.from(back), Buffer.from(bytes));
  await host.delete("wallet/main");
  assert.equal(await host.get("wallet/main"), null);
});
await t("an invalid storage key is refused", () => rejects(host.get(""), /invalid storage key/));
await t("now() is the clock in ms", () => { const n = host.now(); assert.ok(Math.abs(n - Date.now()) < 1000); });

server.close();
for (const r of results) console.log(r.join("  "));
const failed = results.filter((r) => r[0] === "FAIL").length;
console.log(`${results.length - failed} passed, ${failed} failed`);
process.exit(failed ? 1 : 0);
