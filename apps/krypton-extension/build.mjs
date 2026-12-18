/* Builds the Genoryn Krypton browser extension. Node 18+, no npm packages.

     node apps/krypton-extension/build.mjs                 release: wasm engine, dist/extension + dist/genoryn-extension-<version>.zip
     node apps/krypton-extension/build.mjs --mock          test build with the stand-in engine, unpacked in dist-mock/extension
     options: --target-dir <dir>  cargo target folder (default: <repo>/target)
              --skip-cargo        reuse the wasm already built in the target folder (refused when any source
                                  of it is newer; --allow-stale lets a devnet/testnet build go on, with a warning)
              --zip               with --mock: also zip it, as genoryn-extension-<version>-TEST-BUILD.zip
              --network <net>     devnet or testnet: a test build of the real engine for that network,
                                  in dist-<net>/ (named so in the manifest); a release is always mainnet

   The release build compiles crates/krypton-web for wasm32-unknown-unknown (clang from
   C:\Program Files\LLVM\bin is put first on PATH for secp256k1), binds it with wasm-bindgen
   --target web (paths of this computer remapped, and the result checked for the user's name),
   copies the pages and the design assets with LF line ends, writes the manifest's version from
   the workspace Cargo.toml, merges the translation catalogs, draws the icons from the brand
   mark, refuses inline scripts and handlers, and zips the result deterministically (sorted
   entries, fixed timestamps) and prints its SHA-256. */
import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import zlib from "node:zlib";
import { writeStoreMetadata } from "./tools/store-metadata.mjs";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(HERE, "..", "..");
const SRC = path.join(HERE, "src");
const ASSETS = path.join(ROOT, "design", "assets");
const LANGS = ["de", "fr", "es", "pt", "ru", "tr", "zh-cn", "ja", "ko"];

const args = process.argv.slice(2);
const flag = (f) => args.includes(f);
const opt = (f, d) => { const i = args.indexOf(f); return i >= 0 && args[i + 1] ? args[i + 1] : d; };
const MOCK = flag("--mock");
const TARGET = path.resolve(opt("--target-dir", path.join(ROOT, "target")));
const NET = opt("--network", "mainnet");
if (!["mainnet", "testnet", "devnet"].includes(NET)) { console.error("build: --network mainnet, testnet or devnet"); process.exit(1); }

function die(m) { console.error("build: " + m); process.exit(1); }
function log(m) { console.log("  " + m); }

function version() {
  const t = fs.readFileSync(path.join(ROOT, "Cargo.toml"), "utf8");
  const sec = t.split(/^\[workspace\.package\]\s*$/m)[1];
  const m = sec && /^version\s*=\s*"([0-9]+\.[0-9]+\.[0-9]+)"/m.exec(sec);
  if (!m) die("no [workspace.package] version in Cargo.toml");
  return m[1];
}

function rmrf(p) {
  if (!p.startsWith(HERE + path.sep)) die("refusing to delete outside the extension folder: " + p);
  try {
    fs.rmSync(p, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 });
  } catch (e) {
    // A folder another program watches cannot always be removed on Windows: its files can.
    if (e.code !== "EBUSY" && e.code !== "EPERM") throw e;
    for (const f of walk(p)) fs.rmSync(path.join(p, f), { force: true });
  }
}
/* Text files are copied with LF line ends whatever the checkout has, so the zip is the same
   on every computer; anything else byte for byte. */
const TEXT = /\.(js|mjs|css|html|json|svg|txt|md)$|(^|[\\/])LICENSE[^\\/]*$/i;
function copy(from, to) {
  fs.mkdirSync(path.dirname(to), { recursive: true });
  if (TEXT.test(from)) fs.writeFileSync(to, fs.readFileSync(from, "utf8").replace(/\r\n/g, "\n"));
  else fs.copyFileSync(from, to);
}
function walk(dir, base = dir) {
  return fs.readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
    const p = path.join(dir, e.name);
    return e.isDirectory() ? walk(p, base) : [path.relative(base, p).split(path.sep).join("/")];
  }).sort();
}

/* ---- CRC-32, PNG and ZIP ---- */
const CRC = new Uint32Array(256).map((_, n) => { let c = n; for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1; return c >>> 0; });
function crc32(buf) { let c = 0xffffffff; for (let i = 0; i < buf.length; i++) c = CRC[(c ^ buf[i]) & 0xff] ^ (c >>> 8); return (c ^ 0xffffffff) >>> 0; }

function png(w, h, rgba) {
  const chunk = (type, data) => {
    const t = Buffer.from(type, "ascii"), len = Buffer.alloc(4), crc = Buffer.alloc(4);
    len.writeUInt32BE(data.length);
    crc.writeUInt32BE(crc32(Buffer.concat([t, data])));
    return Buffer.concat([len, t, data, crc]);
  };
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(w, 0); ihdr.writeUInt32BE(h, 4); ihdr[8] = 8; ihdr[9] = 6;
  const raw = Buffer.alloc((w * 4 + 1) * h);
  for (let y = 0; y < h; y++) rgba.copy(raw, y * (w * 4 + 1) + 1, y * w * 4, (y + 1) * w * 4);
  return Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk("IHDR", ihdr), chunk("IDAT", zlib.deflateSync(raw, { level: 9 })), chunk("IEND", Buffer.alloc(0))]);
}

/* The GENORYN mark (design/assets/genoryn-mark-dark.svg) drawn into pixels, 8 x 8 samples each. */
function icon(size) {
  const rr = (x, y, x0, y0, w, h, r) => {
    if (x < x0 || y < y0 || x > x0 + w || y > y0 + h) return false;
    const cx = Math.min(Math.max(x, x0 + r), x0 + w - r), cy = Math.min(Math.max(y, y0 + r), y0 + h - r);
    return (x - cx) ** 2 + (y - cy) ** 2 <= r * r;
  };
  const END = (Math.atan2(89.19 - 128, 171.1 - 128) * 180) / Math.PI + 360;
  const ink = (x, y) => {
    const d = Math.hypot(x - 128, y - 128);
    let a = (Math.atan2(y - 128, x - 128) * 180) / Math.PI;
    if (a < 0) a += 360;
    if (Math.abs(d - 58) <= 15 && a <= END) return true;
    if (x >= 134 && x <= 201 && y >= 113 && y <= 143) return true;
    return [[106, 31], [106, 171], [136, 31], [136, 171]].some(([x0, y0]) => rr(x, y, x0, y0, 14, 54, 2));
  };
  const S = 8, out = Buffer.alloc(size * size * 4), k = 256 / size;
  for (let py = 0; py < size; py++) for (let px = 0; px < size; px++) {
    let r = 0, g = 0, b = 0, a = 0;
    for (let sy = 0; sy < S; sy++) for (let sx = 0; sx < S; sx++) {
      const x = (px + (sx + 0.5) / S) * k, y = (py + (sy + 0.5) / S) * k;
      if (!rr(x, y, 0, 0, 256, 256, 56)) continue;
      const c = ink(x, y) ? 0xf2 : rr(x, y, 4, 4, 248, 248, 52) ? 0x0b : 0x2a;
      r += c; g += c; b += c; a += 255;
    }
    const n = S * S, i = (py * size + px) * 4, al = a / n;
    out[i + 3] = Math.round(al);
    const f = a ? 255 / a : 0;
    out[i] = Math.round(r * f); out[i + 1] = Math.round(g * f); out[i + 2] = Math.round(b * f);
  }
  return png(size, size, out);
}

function zip(dir, files) {
  const locals = [], centrals = [];
  let off = 0;
  for (const name of files) {
    const data = fs.readFileSync(path.join(dir, name)), comp = zlib.deflateRawSync(data, { level: 9 }), crc = crc32(data), nm = Buffer.from(name, "utf8");
    const h = Buffer.alloc(30);
    h.writeUInt32LE(0x04034b50, 0); h.writeUInt16LE(20, 4); h.writeUInt16LE(0x0800, 6); h.writeUInt16LE(8, 8);
    h.writeUInt16LE(0, 10); h.writeUInt16LE(0x21, 12); h.writeUInt32LE(crc, 14); h.writeUInt32LE(comp.length, 18); h.writeUInt32LE(data.length, 22);
    h.writeUInt16LE(nm.length, 26); h.writeUInt16LE(0, 28);
    const c = Buffer.alloc(46);
    c.writeUInt32LE(0x02014b50, 0); c.writeUInt16LE(20, 4); c.writeUInt16LE(20, 6); c.writeUInt16LE(0x0800, 8); c.writeUInt16LE(8, 10);
    c.writeUInt16LE(0, 12); c.writeUInt16LE(0x21, 14); c.writeUInt32LE(crc, 16); c.writeUInt32LE(comp.length, 20); c.writeUInt32LE(data.length, 24);
    c.writeUInt16LE(nm.length, 28); c.writeUInt32LE(off, 42);
    locals.push(h, nm, comp);
    centrals.push(c, nm);
    off += 30 + nm.length + comp.length;
  }
  const cd = Buffer.concat(centrals), end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0); end.writeUInt16LE(files.length, 8); end.writeUInt16LE(files.length, 10);
  end.writeUInt32LE(cd.length, 12); end.writeUInt32LE(off, 16);
  return Buffer.concat([...locals, cd, end]);
}

/* ---- Translations: the desktop wallet's catalogs and the extension's own texts ---- */
const key = (s) => createHash("sha256").update(s, "utf8").digest("hex").slice(0, 10);
function readJson(p) { return fs.existsSync(p) ? JSON.parse(fs.readFileSync(p, "utf8").replace(/^\uFEFF/, "")) : null; }
function catalogs(out) {
  const en = readJson(path.join(HERE, "locales", "en", "ext.json")) || {};
  const eng = readJson(path.join(HERE, "locales", "en", "engine.json")) || {};
  const total = new Set([...Object.keys(en), ...Object.keys(eng)]).size;
  for (const lang of LANGS) {
    const desk = readJson(path.join(ROOT, "apps", "krypton-wallet", "locales", "build", lang + ".json")) || { dom: {}, js: {}, rust: [] };
    const own = readJson(path.join(HERE, "locales", lang, "ext.json")) || {};
    const js = Object.assign({}, desk.js), deskN = Object.keys(desk.js || {}).length + Object.keys(desk.dom || {}).length + (desk.rust || []).length;
    const done = new Set();
    for (const [k, src] of Object.entries(en)) {
      const t = own[k];
      if (t == null) continue;
      if (typeof src === "string" && typeof t === "string" && t.trim()) { js[src] = t; done.add(k); }
      else if (typeof src === "object" && t && typeof t === "object" && t.other) { js[src.one + "|" + src.other] = t; done.add(k); }
    }
    // The engine's own messages, as templates next to the desktop's (longest first, as TR tries them).
    const known = new Set((desk.rust || []).map((p) => p[0])), rust = (desk.rust || []).slice();
    for (const [k, src] of Object.entries(eng)) {
      const t = own[k];
      if (typeof t !== "string" || !t.trim() || known.has(src)) continue;
      rust.push([src, t]); done.add(k);
    }
    rust.sort((a, b) => b[0].length - a[0].length);
    const data = { lang: desk.lang || lang, dom: desk.dom || {}, js, rust };
    fs.mkdirSync(path.join(out, "locales"), { recursive: true });
    fs.writeFileSync(path.join(out, "locales", lang + ".json"), JSON.stringify(data));
    log(`${lang}: ${deskN} desktop texts, ${done.size} of ${total} extension texts`);
  }
}

/* No inline script, no inline handler, no eval anywhere in what is shipped. */
function audit(out) {
  const bad = [];
  for (const f of walk(out)) {
    if (f.startsWith("wasm/")) continue;
    const t = f.endsWith(".html") || f.endsWith(".js") ? fs.readFileSync(path.join(out, f), "utf8") : "";
    if (f.endsWith(".html")) {
      for (const m of t.matchAll(/<script\b([^>]*)>([\s\S]*?)<\/script>/gi)) if (!/\bsrc=/.test(m[1]) || m[2].trim()) bad.push(f + ": inline script");
      if (/\son[a-z]+\s*=/i.test(t)) bad.push(f + ": inline event handler");
      if (/javascript:/i.test(t)) bad.push(f + ": javascript: URL");
    }
    if (f.endsWith(".js")) {
      if (/\beval\s*\(|new\s+Function\s*\(|setTimeout\s*\(\s*["'`]|setInterval\s*\(\s*["'`]/.test(t)) bad.push(f + ": eval or code in a string");
      if (/\son(click|input|change|keydown|mousedown|load|error)\s*=\s*\\?["']/i.test(t)) bad.push(f + ": inline event handler in markup");
      if (/https?:\/\/[^"'`\s]+\.js\b/.test(t)) bad.push(f + ": remote script URL");
    }
  }
  if (bad.length) die("not allowed in the extension:\n    " + bad.join("\n    "));
}

/* The folders whose paths rustc would otherwise write into the wasm (panic locations, debug
   names): this computer's user name must not ship. Each is mapped to a fixed name. */
function remaps() {
  const home = process.env.USERPROFILE || process.env.HOME || "";
  const cargo = process.env.CARGO_HOME || (home && path.join(home, ".cargo"));
  const rustup = process.env.RUSTUP_HOME || (home && path.join(home, ".rustup"));
  const m = [[ROOT, "/src"]];
  if (cargo) m.push([cargo, "/cargo"]);
  if (rustup) m.push([rustup, "/rustup"]);
  if (home) m.push([home, "/home"]);
  // rustc applies the last matching prefix: the most specific folder goes last.
  return m.sort((a, b) => a[0].length - b[0].length).map(([from, to]) => `--remap-path-prefix=${from}=${to}`);
}

/* The newest source the wasm is built from: krypton-web and every crate of this repository it
   depends on, the lock file and the workspace manifest. */
function newestSource() {
  const seen = new Set(), files = [path.join(ROOT, "Cargo.toml"), path.join(ROOT, "Cargo.lock")];
  const visit = (name) => {
    const dir = path.join(ROOT, "crates", name);
    if (seen.has(name) || !fs.existsSync(path.join(dir, "Cargo.toml"))) return;
    seen.add(name);
    const toml = fs.readFileSync(path.join(dir, "Cargo.toml"), "utf8");
    files.push(path.join(dir, "Cargo.toml"));
    for (const f of ["src", "build.rs"]) if (fs.existsSync(path.join(dir, f))) files.push(...(fs.statSync(path.join(dir, f)).isDirectory() ? walk(path.join(dir, f)).map((x) => path.join(dir, f, x)) : [path.join(dir, f)]));
    for (const m of toml.matchAll(/^\s*(krypton-[a-z0-9-]+)\s*[.=]/gm)) visit(m[1]);
  };
  visit("krypton-web");
  let best = { t: 0, f: "" };
  for (const f of files) { const t = fs.existsSync(f) ? fs.statSync(f).mtimeMs : 0; if (t > best.t) best = { t, f }; }
  return best;
}

/* Bytes of the user's home folder or name in a file (as text, either slash, any case). */
function userTraces(file) {
  const b = fs.readFileSync(file).toString("latin1").toLowerCase(), home = (process.env.USERPROFILE || process.env.HOME || "").toLowerCase();
  const user = (process.env.USERNAME || process.env.USER || path.basename(home)).toLowerCase();
  const needles = [...new Set([home, home.replace(/\\/g, "/"), user.length >= 3 ? user : ""].filter(Boolean))];
  return needles.map((n) => ({ n, c: b.split(n).length - 1 })).filter((x) => x.c > 0);
}

/* --skip-cargo reuses a wasm only if no source of it is newer (checked before anything is deleted). */
function staleCheck() {
  const lib = path.join(TARGET, "wasm32-unknown-unknown", "release", "krypton_web.wasm");
  if (!fs.existsSync(lib)) die("no " + lib + ": build crates/krypton-web for wasm32 first");
  const src = newestSource(), at = fs.statSync(lib).mtimeMs;
  if (src.t <= at) return;
  const msg = `the wasm in ${lib} is older than ${path.relative(ROOT, src.f)}: it is not built from these sources`;
  if (NET === "mainnet" || !flag("--allow-stale")) die(msg + ". Build without --skip-cargo" + (NET === "mainnet" ? " (a release is never made from an old wasm)." : ", or add --allow-stale for a test build."));
  console.warn("\n  !!!!!!!! WARNING: " + msg + " !!!!!!!!\n  !!!!!!!! test build only: never hand this zip out !!!!!!!!\n");
}

function wasm(out) {
  const env = { ...process.env };
  const pathKey = Object.keys(env).find((k) => k.toUpperCase() === "PATH") || "PATH";
  if (process.platform === "win32") env[pathKey] = "C:\\Program Files\\LLVM\\bin;" + (env[pathKey] || "");
  env.RUSTFLAGS = [env.RUSTFLAGS || "", ...remaps()].filter(Boolean).join(" ");
  const lib = path.join(TARGET, "wasm32-unknown-unknown", "release", "krypton_web.wasm");
  if (!flag("--skip-cargo")) {
    log("cargo build -p krypton-web --release --target wasm32-unknown-unknown (paths remapped)");
    execFileSync("cargo", ["build", "-p", "krypton-web", "--release", "--target", "wasm32-unknown-unknown", "--target-dir", TARGET, "--locked"], { cwd: ROOT, env, stdio: "inherit" });
  }
  if (!fs.existsSync(lib)) die("no " + lib + ": build crates/krypton-web for wasm32 first");
  log("wasm-bindgen --target web");
  execFileSync("wasm-bindgen", ["--target", "web", "--no-typescript", "--out-dir", path.join(out, "wasm"), lib], { cwd: ROOT, env, stdio: "inherit" });
  for (const f of ["krypton_web.js", "krypton_web_bg.wasm"]) if (!fs.existsSync(path.join(out, "wasm", f))) die("wasm-bindgen wrote no " + f);
  const traces = ["krypton_web_bg.wasm", "krypton_web.js"].flatMap((f) => userTraces(path.join(out, "wasm", f)));
  if (traces.length) {
    const msg = "the wasm contains this computer's user folder or name: " + traces.map((x) => `${x.c} x "${x.n}"`).join(", ");
    if (NET === "mainnet") die(msg + ". Rebuild without --skip-cargo (paths are remapped).");
    console.warn("\n  !!!!!!!! WARNING: " + msg + " !!!!!!!!\n");
  } else log("wasm and its glue: no user folder or name in them");
}

function main() {
  const v = version();
  const base = path.join(HERE, MOCK ? "dist-mock" : NET === "mainnet" ? "dist" : "dist-" + NET);
  const out = path.join(base, "extension");
  console.log(`Genoryn Krypton extension ${v}${MOCK ? " (test build, stand-in engine)" : NET !== "mainnet" ? ` (${NET} test build)` : ""}`);
  if (!MOCK && flag("--skip-cargo")) staleCheck();
  rmrf(base);
  fs.mkdirSync(out, { recursive: true });

  for (const f of walk(SRC)) {
    if (f === "engine-wasm.js" || f === "engine-mock.js" || f === "manifest.json") continue;
    copy(path.join(SRC, f), path.join(out, f));
  }
  if ((MOCK && !flag("--payments")) || NET !== "mainnet") {
    const policy = path.join(out, "distribution.js");
    fs.writeFileSync(policy, fs.readFileSync(policy, "utf8").replace("PAYMENTS_ONLY = true", "PAYMENTS_ONLY = false"));
  }
  copy(path.join(SRC, MOCK ? "engine-mock.js" : "engine-wasm.js"), path.join(out, "engine.js"));
  if (!MOCK) {
    const e = fs.readFileSync(path.join(out, "engine.js"), "utf8"), line = 'export const NETWORK = "mainnet";';
    if (!e.includes(line)) die("engine-wasm.js has no NETWORK line");
    fs.writeFileSync(path.join(out, "engine.js"), e.replace(line, `export const NETWORK = "${NET}";`));
  }
  const page = fs.readFileSync(path.join(SRC, "popup.html"), "utf8");
  if (!page.includes('data-surface="popup"')) die("popup.html has no data-surface");
  fs.writeFileSync(path.join(out, "app.html"), page.replace('data-surface="popup"', 'data-surface="tab"'));

  const man = JSON.parse(fs.readFileSync(path.join(SRC, "manifest.json"), "utf8"));
  man.version = v;
  if (MOCK) { man.name += " (TEST BUILD, stand-in engine)"; man.description = "Test build with made-up data. Not a wallet."; }
  else if (NET !== "mainnet") {
    man.name += ` (${NET})`;
    man.description = `Test build for ${NET}: test coins only.`;
    // A test network's nodes run on this computer by default.
    man.host_permissions = man.host_permissions.concat(["http://127.0.0.1/*", "http://localhost/*"]);
    man.optional_host_permissions = man.optional_host_permissions.filter((p) => !man.host_permissions.includes(p));
  } else {
    // Localize release metadata only. Test labels must survive in every browser language.
    writeStoreMetadata(out, man, ["en", ...LANGS]);
  }
  fs.writeFileSync(path.join(out, "manifest.json"), JSON.stringify(man, null, 2) + "\n");

  for (const f of ["tokens.css", "fx.css", "fx.js", "theme-init.js", "balance-view.js", "noise.webp", "genoryn-mark-dark.svg", "genoryn-mark-light.svg"]) copy(path.join(ASSETS, f), path.join(out, "assets", f));
  for (const f of fs.readdirSync(path.join(ASSETS, "fonts")).sort()) if (/\.(woff2|txt)$/.test(f)) copy(path.join(ASSETS, "fonts", f), path.join(out, "assets", "fonts", f));
  for (const s of [16, 32, 48, 128]) { fs.mkdirSync(path.join(out, "icons"), { recursive: true }); fs.writeFileSync(path.join(out, "icons", `icon-${s}.png`), icon(s)); }
  for (const f of ["LICENSE-APACHE", "LICENSE-MIT"]) copy(path.join(ROOT, f), path.join(out, f));
  catalogs(out);
  audit(out);
  if (MOCK && !flag("--zip")) { console.log(`unpacked: ${out}`); return; }

  if (!MOCK) wasm(out);
  const files = walk(out);
  const name = `genoryn-extension-${v}${MOCK ? "-TEST-BUILD" : NET !== "mainnet" ? "-" + NET : ""}.zip`, z = zip(out, files);
  fs.writeFileSync(path.join(base, name), z);
  const sha = createHash("sha256").update(z).digest("hex");
  fs.writeFileSync(path.join(base, name + ".sha256"), `${sha}  ${name}\n`);
  console.log(`unpacked: ${out}`);
  console.log(`${name}: ${files.length} files, ${z.length} bytes`);
  console.log(`SHA-256 ${sha}`);
}

main();
