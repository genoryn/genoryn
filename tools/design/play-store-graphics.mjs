// Compose Play artwork from the existing brand and real Android preview captures.
// Phone screenshots are copied byte-for-byte, never retouched or populated with funds.
import fs from 'node:fs/promises';
import path from 'node:path';
import crypto from 'node:crypto';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_DIR || 'playwright');
const root = process.cwd();
const previews = path.join(root, 'target/design-qa/android-preview');
const output = path.join(root, 'apps/krypton-android/play/graphics');
const locales = ['en', 'de', 'fr', 'es', 'pt', 'ru', 'tr', 'zh-cn', 'ja', 'ko'];
const sha256 = bytes => crypto.createHash('sha256').update(bytes).digest('hex');
const pngInfo = (bytes, colorType = 2) => {
  if (!bytes.subarray(0, 8).equals(Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]))) throw new Error('Not a PNG');
  const info = { width: bytes.readUInt32BE(16), height: bytes.readUInt32BE(20), bitDepth: bytes[24], colorType: bytes[25] };
  if (info.bitDepth !== 8 || info.colorType !== colorType) throw new Error(`Unexpected PNG format: expected 8-bit color type ${colorType}`);
  return info;
};
const dataUrl = (mime, bytes) => `data:${mime};base64,${bytes.toString('base64')}`;
const brandPath = 'design/assets/genoryn-mark-dark.svg';
const fontPath = 'design/assets/fonts/space-grotesk-600.woff2';
const brand = await fs.readFile(path.join(root, brandPath));
const font = await fs.readFile(path.join(root, fontPath));
const home = await fs.readFile(path.join(previews, 'android-en-dark-home.png'));
pngInfo(home);
await fs.mkdir(output, { recursive: true });
const manifest = {
  purpose: 'Prepared Google Play graphics; no store submission or approval claimed.',
  screenshotProvenance: 'Unchanged Android screenshots of an isolated empty mainnet wallet using the release UI in a separate preview package. No fake funds, recovery words, or receive addresses.',
  sourceBrand: { path: brandPath, sha256: sha256(brand) },
  sourceFont: { path: fontPath, sha256: sha256(font) },
  files: [],
};
async function record(name, bytes, extra = {}) {
  const info = pngInfo(bytes, name === 'icon-512.png' ? 6 : 2);
  await fs.writeFile(path.join(output, name), bytes);
  manifest.files.push({ file: name.replaceAll('\\', '/'), ...info, sha256: sha256(bytes), ...extra });
}
const browser = await chromium.launch({ channel: 'chrome', headless: true });
try {
  const page = await browser.newPage({ viewport: { width: 512, height: 512 }, deviceScaleFactor: 1 });
  // Play supplies the outer mask and shadow. Reuse the original glyph on a full-square
  // background, omitting only the rounded container/border in this store composition.
  await page.setContent(`<!doctype html><html><body>${brand.toString('utf8')}</body></html>`);
  const iconPng = await page.evaluate(async () => {
    const svg = document.querySelector('svg');
    svg.setAttribute('width', '512');
    svg.setAttribute('height', '512');
    const [background, border] = svg.querySelectorAll(':scope > rect');
    background.removeAttribute('rx');
    border.remove();
    const source = new Image();
    source.src = 'data:image/svg+xml;charset=utf-8,' + encodeURIComponent(new XMLSerializer().serializeToString(svg));
    await source.decode();
    const canvas = document.createElement('canvas');
    canvas.width = canvas.height = 512;
    const ctx = canvas.getContext('2d');
    ctx.fillStyle = '#0b0b0b';
    ctx.fillRect(0, 0, 512, 512);
    ctx.drawImage(source, 0, 0, 512, 512);
    const pixels = ctx.getImageData(0, 0, 512, 512).data;
    for (let i = 3; i < pixels.length; i += 4) if (pixels[i] !== 255) throw new Error('Transparent icon pixel');
    return canvas.toDataURL('image/png').split(',')[1];
  });
  await record('icon-512.png', Buffer.from(iconPng, 'base64'), { opaque: true, fullSquare: true });
  await page.setViewportSize({ width: 1024, height: 500 });
  await page.setContent(`<!doctype html><html><head><style>
    @font-face{font-family:Space;src:url('${dataUrl('font/woff2', font)}') format('woff2');font-weight:600}
    *{box-sizing:border-box}html,body{margin:0;width:1024px;height:500px;overflow:hidden;background:#0b0b0b;color:#f2f2f2;font-family:Space,Arial,sans-serif}
    .canvas{position:relative;width:1024px;height:500px;background:radial-gradient(ellipse at 88% 55%,#1a1a1a 0%,#0b0b0b 62%)}
    .lines{position:absolute;inset:0;width:1024px;height:500px;opacity:.34}
    .brand{position:absolute;left:58px;top:52px;display:flex;align-items:center;gap:16px}
    .brand img{width:54px;height:54px}.brand span{font-size:22px;letter-spacing:-.5px}
    h1{position:absolute;left:58px;top:145px;margin:0;font-size:61px;line-height:1.1;letter-spacing:-2.8px;font-weight:600}
    .caption{position:absolute;left:60px;bottom:76px;margin:0;color:#a7a7a7;font-size:19px;letter-spacing:-.3px}
    .phone{position:absolute;right:89px;top:27px;height:446px;aspect-ratio:1080/2400;padding:4px;border:1px solid #393939;border-radius:23px;background:#000;box-shadow:0 20px 55px #0008}
    .screen{display:block;width:100%;height:100%;object-fit:contain;border-radius:18px}
  </style></head><body><main class="canvas">
    <svg class="lines" viewBox="0 0 1024 500" fill="none" aria-hidden="true"><circle cx="840" cy="250" r="275" stroke="#333"/><circle cx="840" cy="250" r="345" stroke="#282828"/><path d="M0 441H1024" stroke="#222"/></svg>
    <div class="brand"><img alt="Genoryn" src="${dataUrl('image/svg+xml', brand)}"><span>Genoryn Krypton</span></div>
    <h1>Store. Send.<br>Receive.</h1><p class="caption">Your GNR wallet for Android.</p>
    <div class="phone"><img class="screen" alt="Actual empty mainnet wallet" src="${dataUrl('image/png', home)}"></div>
  </main></body></html>`);
  await page.evaluate(async () => { await document.fonts.ready; await Promise.all([...document.images].map(img => img.decode())); });
  await record('feature-1024x500.png', await page.screenshot({ type: 'png', omitBackground: false }), { sourceScreenshot: 'android-en-dark-home.png', sourceScreenshotSha256: sha256(home) });
} finally {
  await browser.close();
}
for (const locale of locales) {
  await fs.mkdir(path.join(output, locale), { recursive: true });
  for (const [index, screen] of ['home', 'history'].entries()) {
    const source = `android-${locale}-dark-${screen}.png`;
    const bytes = await fs.readFile(path.join(previews, source));
    const { width, height } = pngInfo(bytes);
    if (Math.min(width, height) < 320 || Math.max(width, height) > 3840 || Math.max(width, height) / Math.min(width, height) > 2.3) throw new Error(`Invalid Play screenshot dimensions: ${source}`);
    await record(`${locale}/phone-${index + 1}-${screen}.png`, bytes, { sourceScreenshot: source, unchangedCopy: true });
  }
}
const lightHome = 'android-en-light-home.png';
await record('en/phone-3-home-light.png', await fs.readFile(path.join(previews, lightHome)), { sourceScreenshot: lightHome, unchangedCopy: true });
await fs.writeFile(path.join(output, 'manifest.json'), JSON.stringify(manifest, null, 2) + '\n');
console.log(JSON.stringify({ output: path.relative(root, output), graphics: manifest.files.length, locales: locales.length, screenshotsUnchanged: true, opaque: true, icon: '32-bit PNG', featureAndScreenshots: '24-bit PNG' }));
