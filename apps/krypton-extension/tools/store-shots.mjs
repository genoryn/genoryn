/* Render only the payment UI. No browser profile, real wallet, network or system clipboard. */
import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import { fileURLToPath } from "node:url";

const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT_DIR || "playwright");
const here = fileURLToPath(new URL("../", import.meta.url));
const ext = path.join(here, "dist-mock", "extension");
const read = file => fs.readFileSync(path.join(ext, file), "utf8");
assert.match(read("distribution.js"), /PAYMENTS_ONLY = true/, "Build with --mock --payments");
assert.match(read("engine.js"), /export const MOCK = true/);
const { version } = JSON.parse(read("manifest.json"));
const { createEngine } = await import("../dist-mock/extension/engine.js");
const memory = new Map();
const engine = await createEngine({ get: async k => memory.get(k), set: async (k, v) => memory.set(k, v) });
await engine.handle("POST", "/api/wallets/add", JSON.stringify({
  name: "Demo wallet", password: crypto.randomBytes(24).toString("hex") + "!A",
}));
const wallet = engine.s.wallets[0];
Object.assign(wallet, { immature: 0, vaults: [], offers: [], swaps: [], quick: [] });
wallet.history = [0, 1, 3].map(i => wallet.history[i]);
Object.assign(wallet.history[1], { to: "gnrs1…demo", to_full: null });
wallet.history[2].amount = 14550000000 + wallet.history[1].fee;
wallet.history[2].memo = "Project deposit";
wallet.spendable = wallet.history.reduce((sum, tx) => sum + tx.amount - tx.fee, 0);

// Use the released surface with a clearly labelled demo wallet and fictitious history.
const api = async msg => {
  if (msg.type === "hello") return { ok: true, mock: false, version };
  assert.equal(msg.method, "GET");
  const data = JSON.parse(await engine.handle("GET", msg.path, ""));
  if (msg.path.split("?")[0] === "/api/state") {
    Object.assign(data, { network: "mainnet", version, tip: { ...data.tip, network: "mainnet", version } });
  }
  return { ok: true, data };
};

const popupFrame = `<!doctype html><html lang="en"><style>
  @font-face {font-family:Grotesk;src:url(/assets/fonts/space-grotesk-700.woff2)}
  @font-face {font-family:Inter;src:url(/assets/fonts/inter-400.woff2)}
  body {margin:0;width:1280px;height:800px;display:flex;align-items:center;justify-content:center;gap:116px;
        background:radial-gradient(ellipse at 77% 30%,#303034,#101012 60%,#090909);color:white}
  h1 {font:66px/1.06 Grotesk;letter-spacing:-3px;margin:35px 0 22px}
  p {font:24px/1.5 Inter;color:#ceced2;margin:0}
  iframe {width:360px;height:600px;border:1px solid #414145;border-radius:20px;box-shadow:0 24px 90px #000a}
</style><main><img width="70" src="/assets/genoryn-mark-dark.svg" alt="">
  <h1>Genoryn Krypton<br>Wallet</h1><p>Send and receive GNR.<br>Check your history and payment proofs.</p>
</main><iframe src="/popup.html" title="Wallet popup"></iframe></html>`;

const origin = "http://127.0.0.1:31582";
const browser = await chromium.launch({ headless: true, executablePath: chromium.executablePath() });
try {
  const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 }, timezoneId: "UTC", reducedMotion: "reduce", serviceWorkers: "block" });
  await ctx.route("**/*", route => {
    const url = new URL(route.request().url()), file = path.resolve(ext, url.pathname.slice(1));
    if (url.origin !== origin || !file.startsWith(ext + path.sep)) return route.abort();
    if (url.pathname === "/preview.html") return route.fulfill({ contentType: "text/html", body: popupFrame });
    return fs.existsSync(file) && fs.statSync(file).isFile() ? route.fulfill({ path: file }) : route.abort();
  });
  const page = await ctx.newPage();
  const errors = [];
  page.on("pageerror", e => errors.push(e.message));
  await page.exposeFunction("demoRead", api);
  await page.addInitScript(version => {
    Object.defineProperty(navigator, "clipboard", { value: {} });
    localStorage.setItem("gk-theme", "dark");
    const prefs = { "ui:prefs": { lang: "en", noteHidden: true, currency: "none" } };
    window.chrome = {
      runtime: {
        getURL: p => location.origin + "/" + p, getManifest: () => ({ version }),
        sendMessage: msg => window.demoRead(msg), connect: () => ({ onDisconnect: { addListener() {} }, postMessage() {} }),
      },
      storage: { local: { get: async k => ({ [k]: prefs[k] }), set: async values => Object.assign(prefs, values) } },
      tabs: { create() {} },
    };
  }, version);
  const capture = async (name, surface = page) => {
    await page.mouse.move(1, 1);
    await surface.evaluate(() => document.fonts.ready);
    await page.waitForTimeout(350);
    assert.equal(await surface.locator("#btcMini,[data-to=quick],[data-to=exchange],[data-to=publish],[data-to=trades],[data-to=swaps],[data-to=vaults],.words > div").count(), 0);
    assert.deepEqual(errors, []);
    const png = await page.screenshot({ animations: "disabled", path: path.join(here, "store", "store-" + name + ".png") });
    assert.equal(png.readUInt32BE(16), 1280);
    assert.equal(png.readUInt32BE(20), 800);
    assert.equal(png[25], 2, "opaque RGB PNG");
    console.log(name, "1280x800 RGB");
  };
  await page.goto(origin + "/preview.html");
  const popup = page.frames().find(frame => frame.url().endsWith("/popup.html"));
  await popup.waitForSelector("#bal");
  await capture("1-popup", popup);
  await page.goto(origin + "/app.html");
  await page.waitForSelector("#bal");
  await capture("2-tab-home");
  await page.click(".rail[data-to=send]");
  await page.waitForSelector("#amount");
  await page.click('[data-action="theme"]');
  await capture("3-tab-send");
  await page.click('[data-action="theme"]');
  await page.click(".rail[data-to=history]");
  await page.waitForSelector("#hist .rc.out .rc-proof");
  await capture("4-tab-history");
  await page.click("#hist .rc.out");
  await page.waitForSelector('[data-action="copy-proof"]');
  assert.match(await page.innerText("#mBody"), /recipient and memo/);
  await capture("5-tab-proof");

  // Language-neutral artwork for both Chrome Web Store promotional slots.
  const promo = await ctx.newPage();
  await promo.goto(origin + "/assets/tokens.css");
  await promo.setContent(`<!doctype html><style>
    body {margin:0;overflow:hidden;display:grid;grid-template:100vh / 100vw;place-items:center;background:
      radial-gradient(ellipse at 52% 45%,#414145 0%,#171719 39%,#070708 79%)}
    i,img,div {grid-area:1/1}
    i {width:120vw;height:43vh;border-radius:100%;border:1px solid #ffffff30;transform:rotate(-18deg)}
    i:nth-child(2){height:66vh;transform:rotate(-13deg)}
    i:nth-child(3){height:96vh;transform:rotate(-8deg)}
    i:nth-child(4){height:132vh;transform:rotate(-5deg)}
    img{width:45vh;position:relative;filter:drop-shadow(0 6vh 6vh #000b)}
    div {width:19vh;height:19vh;border-radius:100%;display:grid;place-items:center;background:#1c1c1e;
      border:1px solid #59595b;box-shadow:0 3vh 4vh #0006;position:relative}
    div:first-of-type{right:32vw;top:16vh} div:last-of-type{left:32vw;bottom:16vh}
    svg {width:10vh;fill:none;stroke:#eee;stroke-width:1.6;stroke-linejoin:round;stroke-linecap:round}
  </style><i></i><i></i><i></i><i></i><img src="/assets/genoryn-mark-dark.svg">
    <div><svg viewBox="0 0 24 24"><path d="M12 3v13M6 10l6 6 6-6M4 20h16"/></svg></div>
    <div><svg viewBox="0 0 24 24"><path d="M3 10 21 3l-7 18-3-8-8-3Zm8 3L21 3"/></svg></div>`);
  await promo.evaluate(() => document.querySelector("img").decode());
  for (const [slot, width, height] of [["small", 440, 280], ["marquee", 1400, 560]]) {
    await promo.setViewportSize({ width, height });
    const png = await promo.screenshot({ path: path.join(here, "store", "promo-" + slot + ".png") });
    assert.deepEqual([png.readUInt32BE(16), png.readUInt32BE(20), png[25]], [width, height, 2]);
    console.log(slot, width + "x" + height, "RGB");
  }
} finally {
  await browser.close();
}
