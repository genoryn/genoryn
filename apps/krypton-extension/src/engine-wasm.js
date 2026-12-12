/* The real engine: crates/krypton-web built for wasm32 and bound by wasm-bindgen
   (--target web). build.mjs copies this file to engine.js and sets NETWORK (mainnet in a
   release; devnet or testnet only in a build made with --network for tests). */
import init, { WebEngine } from "./wasm/krypton_web.js";

export const MOCK = false;
export const NETWORK = "mainnet";

let memory = null, initMs = 0;

export async function createEngine(host) {
  const t = performance.now();
  const out = await init({ module_or_path: chrome.runtime.getURL("wasm/krypton_web_bg.wasm") });
  initMs = Math.round(performance.now() - t);
  memory = out && out.memory;
  return NETWORK === "mainnet" ? new WebEngine(host) : WebEngine.forNetwork(host, NETWORK);
}

/* What the engine costs: its linear memory (it never shrinks, so this is the most it has
   needed so far, the 256 MiB of a key derivation included) and how long loading took. */
export function engineStats() {
  return { wasm_bytes: memory ? memory.buffer.byteLength : 0, init_ms: initMs };
}
