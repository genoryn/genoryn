// Offline tests of the rendered node health card. No live wallet or daemon is needed.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { runInNewContext } from "node:vm";

const ui = readFileSync(new URL("../src/ui.html", import.meta.url), "utf8");
const start = ui.indexOf("function verOf(");
const end = ui.indexOf("\nsetInterval(", start);
assert(start >= 0 && end > start);
const render = ui.slice(start, end);
const current = readFileSync(new URL("../bundled-node.txt", import.meta.url), "ascii").split(/\r?\n/)[0];
const translate = (text, args) => text.replace(/\{(\w+)\}/g, (_, key) => args[key]);

function health(own, peers, nodeRelease, walletRelease = "1.0.78") {
  const elements = {ndhSum: {}, ndhList: {}};
  const status = {
    mode: "full", state: "synced", synced: true, running: true, listening: true,
    height: 50000, network: 50000, outbound: peers.length,
    release: walletRelease, node_release: nodeRelease, agent: own,
  };
  runInNewContext(render + "\nndHealth(status, peers)", {
    status, peers: peers.map(agent => ({agent})),
    $: id => elements[id], GKI18N: {num: String}, T: translate, TE: translate, esc: String,
    Tn: (n, one, many, args) => translate(n === 1 ? one : many, args),
  });
  return elements.ndhList.innerHTML;
}

test("wallet-only updates do not make the bundled node or matching peers outdated", () => {
  for (const version of ["1.0.71", current]) {
    const result = health("kryptond/" + version, ["kryptond/" + version], version);
    assert(!result.includes("older version"));
    assert(!result.includes("restart the wallet"));
    assert(result.includes("Every connected node runs " + version + " or newer"));
  }
});

test("genuinely older nodes and peers are compared against the packaged node", () => {
  const result = health("kryptond/1.0.70", ["kryptond/1.0.71", "kryptond/1.0.9"], "1.0.71");
  assert(result.includes("Your node runs an older version (1.0.70)"));
  assert(result.includes("This wallet is 1.0.78 (kryptond 1.0.71)."));
  assert(result.includes("1 of 2 connected nodes runs an older version"));
  assert(health("kryptond/1.0.71", [], "1.1.0", "1.2.0").includes("Your node runs an older version"));
  assert(!health("kryptond/1.0.100", [], "1.0.71").includes("older version"));
});

test("unrecognized agents or absent engine metadata do not manufacture version claims", () => {
  for (const result of [
    health("kryptond/1.0.70", ["kryptond/1.0.70"], undefined),
    health("other/1.0.70", ["kryptond/1.0.71", "other"], "1.0.71"),
    health("kryptond/1.0.70", ["kryptond/1.0.70"], "invalid"),
  ]) {
    assert(!result.includes("older version"));
    assert(!result.includes("Every connected node runs"));
  }
});
