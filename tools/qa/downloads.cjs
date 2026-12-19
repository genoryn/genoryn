// Run after website/build.py, with Playwright installed. No external requests,
// installers or user profiles are opened. Native binaries are verified separately.
const {chromium, webkit} = require("playwright");
const assert = require("node:assert/strict");
const path = require("node:path");
const fs = require("node:fs");
const root = path.resolve(__dirname, "../../website/dist");
const locales = ["en", "de", "es", "fr", "ja", "ko", "pt", "ru", "tr", "zh-cn"];
const release = "https://github.com/genoryn/genoryn/releases/download/v";

async function inspect(browser, locale, width, apps, interactions) {
  const ctx = await browser.newContext({viewport: {width, height: width < 600 ? 840 : 940},
    serviceWorkers: "block", reducedMotion: "reduce", colorScheme: apps ? "dark" : "light"});
  try {
    const page = await ctx.newPage(), errors = [];
    page.setDefaultTimeout(4500);
    page.on("pageerror", e => errors.push(e.message));
    const host = apps ? "genoryn.app" : "genoryn.io";
    await ctx.route("**/*", async route => {
      const u = new URL(route.request().url());
      if (u.hostname !== host) return route.abort();
      if (u.pathname.startsWith("/v1/")) return route.fulfill({json: {}});
      const file = u.pathname === "/" ? "/apps" : u.pathname;
      const local = path.resolve(root, "." + file + (path.extname(file) ? "" : ".html"));
      if (!local.startsWith(root + path.sep) || !fs.existsSync(local)) {
        if (route.request().resourceType() === "image") errors.push(file);
        return route.fulfill({status:404, body:""});
      }
      return route.fulfill({path:local});
    });
    const prefix = locale === "en" ? "" : "/" + locale;
    const url = "https://" + host + prefix + (apps ? (prefix ? "/apps" : "/") : "/download") + "#macos";
    await page.goto(url);
    await page.evaluate(() => document.fonts.ready);
    const mac = page.locator('#macos');
    assert(await mac.isVisible(), url);
    const links = await mac.locator(".installer-actions a").evaluateAll(a => a.map(el => el.href));
    const version = (await mac.locator(".installer-meta span").first().innerText()).trim().replace(/^v/,"");
    const archive = "GenorynKrypton-" + version + "-macOS-Universal.";
    const macDir = path.resolve(__dirname, "../../release/macos", version);
    const sums = fs.readFileSync(path.join(macDir, "SHA256SUMS-macOS"), "utf8");
    assert(fs.existsSync(path.join(macDir, "SHA256SUMS-macOS.sig")));
    for (const ext of ["dmg","zip"]) {
      const name = archive + ext;
      assert(links.includes(release + version + "/" + name));
      const hash = sums.split(/\r?\n/).find(l => l.endsWith("  " + name)).slice(0,64);
      if (await mac.locator(".installer-check").getByText(/SHA-256 /).count())
        assert((await mac.textContent()).includes(hash));
    }
    const all = await page.locator('main img[src*="/assets/shots"], .desktop-gallery nav a').evaluateAll(
      list => list.map(el => el.src || el.href));
    assert(all.length > 14, "expected installer and gallery images");
    for (const src of all) {
      const u = new URL(src);
      assert(u.hostname === host && u.pathname.startsWith("/assets/shots/"));
      assert(fs.existsSync(path.join(root, u.pathname)), u.pathname);
    }
    const modal = page.locator("#shot-viewer");
    async function open(target, multi = false) {
      const start = page.url();
      await target.click();
      await modal.waitFor({state:"visible"});
      await page.waitForFunction(() => document.querySelector("#shot-viewer img").naturalWidth > 0);
      assert.equal(page.url(), start);
      assert.equal(ctx.pages().length, 1);
      if (multi) {
        const src = await modal.locator("img").getAttribute("src");
        await page.keyboard.press("ArrowRight");
        assert.notEqual(await modal.locator("img").getAttribute("src"), src);
        await page.keyboard.press("ArrowLeft");
        assert.equal(await modal.locator("img").getAttribute("src"), src);
      }
      await modal.locator(".shot-zoom").click();
      assert(await modal.evaluate(d => d.classList.contains("shot-enlarged")));
      await page.keyboard.press("Escape");
      await modal.waitFor({state:"hidden"});
      assert.equal(page.url(), start);
      assert(await target.evaluate(el => el === document.activeElement));
    }
    await open(mac.locator(".installer-media a").first());
    if (interactions) {
      for (const key of ["windows","linux","android","extension"]) {
        await page.locator('[data-choose="'+key+'"]').click();
        const panel=page.locator("#"+key);
        assert(await panel.isVisible(), key);
        await open(panel.locator(".installer-media a").first(), key==="android");
      }
      if (apps) {
        for (const id of ["extension-gallery","android-gallery","desktop-gallery"]) {
          await page.locator('.apps-platforms a[href="#'+id+'"]').click();
          await open(page.locator('#'+id+(id==="desktop-gallery"?" .gallery-shot":" a")).first(),true);
        }
        await open(page.locator(".capture-tile").first(),true);
      }
      await page.locator(".desktop-gallery nav a").nth(1).click();
      assert.equal(await page.locator(".gallery-index").textContent(),"02 / 11");
    }
    assert(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth+1));
    assert.deepEqual(errors,[]);
  } finally {
    await ctx.close();
  }
}
(async()=>{
  for (const engine of [chromium,webkit]) {
    const browser=await engine.launch({headless:true});
    try {
      for (const lang of locales) {
        await Promise.all([inspect(browser,lang,engine===chromium?1440:375,true,lang==="en"),
          inspect(browser,lang,engine===chromium?390:1280,false,lang==="en")]);
      }
      console.log(engine.name(),locales.length*2,"download pages passed");
    } finally { await browser.close(); }
  }
})().catch(e=>{console.error(e);process.exitCode=1});
