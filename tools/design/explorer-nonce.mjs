/* Offline regression for the public explorer's block route. Run with node tools/design/explorer-nonce.mjs. */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { setImmediate } from "node:timers/promises";
import { runInNewContext } from "node:vm";

const source = readFileSync(new URL("../../website/explorer.js", import.meta.url), "utf8");
async function render(rawNonce, ok = true) {
  const view = { innerHTML: "", scrollIntoView() {} };
  const raw = `{"txs":[],"other":{"nonce":123},"header":{"height":58808,"timestamp":1,
    "nonce" : ${rawNonce} , "difficulty":2},"subsidy":5,"fees":1}`;
  const requests = [];
  runInNewContext(source, {
    location: { hash: "#/block/58808", search: "" },
    document: { getElementById: id => id === "view" ? view : null },
    window: { addEventListener() {} },
    URLSearchParams,
    setInterval() {},
    T: text => text,
    GKI18N: { num: String },
    gk: { api: () => Promise.resolve({}), gnr: String, esc: String },
    fetch: async url => {
      requests.push(url);
      return { ok, status: ok ? 200 : 404, text: async () => raw };
    }
  });
  await setImmediate();
  assert.deepEqual(requests, ["/v1/block/58808"]);
  return view.innerHTML;
}

for (const n of ["0", "1", "9007199254740991", "9007199254740993",
  "3041869232043130988", "13063971367007561194", "18446744073709551615"]) {
  const html = await render(n);
  assert.ok(html.includes(`<div>Nonce</div><div>${n}</div>`), n);
  assert.ok(html.includes("<div>Reward to the pool</div><div>6 GNR</div>"));
}
for (const invalid of ["-1", "1.5", "2e4", "18446744073709551616", "100000000000000000000",
  "null", "{}", '"<b>123</b>"', '"01"']) {
  const html = await render(invalid);
  assert.ok(html.includes("<div>Nonce</div><div>—</div>"), invalid);
}
assert.match(await render("123", false), /Block not found/);
assert.match(await render("invalid"), /Block not found/);
console.log("Explorer nonce checks passed.");
