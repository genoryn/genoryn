/* Offline DOM regression tests. No wallet, account, node or live chat is opened. */
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_DIR || "playwright");
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const desktop = fs.readFileSync(path.join(root, "apps/krypton-wallet/src/ui.html"), "utf8");
const talksPath = process.env.TALKS_JS || path.join(root, "../genoryn-talks/static/talks.js");
const talks = fs.readFileSync(talksPath, "utf8");
function picker(source) {
  const start = source.indexOf("  function installEmojiPicker(");
  assert(start >= 0, "Emoji initializer is present");
  const end = source.indexOf("\n  }", start);
  assert(end > start, "Emoji initializer is complete");
  return source.slice(start, end + 4);
}
assert(!desktop.includes("installEmojiPicker("), "The desktop wallet does not embed the chat composer");
assert(!/data-tab=["']talks["']|\/api\/talks\//.test(desktop), "No desktop Talks tab or requests");
assert(desktop.includes("openLink('community')"), "Community opens externally");

const browser = await chromium.launch({ headless: true, channel: "chrome" });
let passed = 0;
try {
  const page = await browser.newPage();
  let requests = 0;
  await page.route("**/*", (route) => { requests++; return route.abort(); });
  await page.setContent('<form><div id="row"><textarea id="message" maxlength="4000"></textarea><button type="submit">Send</button></div></form><button id="outside">Outside</button>');
  await page.addScriptTag({ content: picker(talks) + `
    window.submits = 0; window.inputs = 0;
    document.querySelector("form").addEventListener("submit", (e) => { e.preventDefault(); window.submits++; });
    document.querySelector("textarea").addEventListener("input", () => window.inputs++);
    installEmojiPicker(document.querySelector("textarea"), document.querySelector("#row"), "Emoji");
  ` });
  const ta = page.locator("textarea"), toggle = page.locator(".gk-emoji-toggle"), panel = page.locator(".gk-emoji");
  const first = page.locator(".gk-emoji-grid button").first();

  await ta.fill("hello world");
  await ta.evaluate((e) => e.setSelectionRange(6, 11));
  const inputs = await page.evaluate(() => window.inputs);
  await toggle.click();
  assert.equal(await toggle.getAttribute("aria-expanded"), "true");
  await first.click();
  assert.equal(await ta.inputValue(), "hello 😀");
  assert.equal(await ta.evaluate((e) => e.selectionStart), 8);
  assert.equal(await ta.evaluate((e) => e.selectionEnd), 8);
  assert.equal(await ta.evaluate((e) => e === document.activeElement), true);
  assert.equal(await page.evaluate(() => window.inputs), inputs + 1);
  assert.equal(await panel.isVisible(), false);
  passed++;

  await ta.fill("draft");
  await ta.evaluate((e) => e.setSelectionRange(2, 4));
  await toggle.click();
  await page.keyboard.press("Escape");
  assert.equal(await ta.inputValue(), "draft");
  assert.deepEqual(await ta.evaluate((e) => [e.selectionStart, e.selectionEnd]), [2, 4]);
  assert.equal(await ta.evaluate((e) => e === document.activeElement), true);
  assert.equal(await toggle.getAttribute("aria-expanded"), "false");
  passed++;

  await ta.evaluate((e) => e.setSelectionRange(2, 2));
  await toggle.click();
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("Enter");
  assert.equal(await ta.inputValue(), "dr😄aft");
  assert.equal(await page.evaluate(() => window.submits), 0, "Choosing emoji never submits a message");
  passed++;

  await ta.fill("x".repeat(4000));
  await toggle.click();
  assert.equal(await page.locator(".gk-emoji-grid button:disabled").count(), 40);
  await page.locator("#outside").click();
  assert.equal(await panel.isVisible(), false);
  assert.equal((await ta.inputValue()).length, 4000);
  passed++;

  await ta.evaluate((e) => e.setSelectionRange(3998, 4000));
  await toggle.click();
  await first.click();
  assert.equal((await ta.inputValue()).length, 4000);
  assert((await ta.inputValue()).endsWith("😀"));
  passed++;

  await ta.fill("unchanged");
  await toggle.click();
  await page.keyboard.press("End");
  assert.equal(await page.evaluate(() => document.activeElement.textContent), "🫡");
  await page.keyboard.press("Home");
  assert.equal(await page.evaluate(() => document.activeElement.textContent), "😀");
  await page.keyboard.press("End");
  await page.keyboard.press("Tab");
  await page.waitForFunction(() => document.querySelector(".gk-emoji").hidden);
  assert.equal(await ta.inputValue(), "unchanged");
  passed++;

  await ta.evaluate((e) => e.setSelectionRange(0, 0));
  await toggle.click();
  await ta.evaluate((e) => { e.value = "new draft"; });
  await first.click();
  assert.equal(await ta.inputValue(), "new draft", "Do not overwrite a draft changed while picker was open");
  passed++;

  await page.evaluate(() => installEmojiPicker(document.querySelector("textarea"), document.querySelector("#row"), "Emoji"));
  assert.equal(await toggle.count(), 1);
  assert.equal(requests, 0, "Emoji insertion makes no network request");
  assert.equal(await page.evaluate(() => window.submits), 0);
  passed++;
  console.log(`PASS ${passed} emoji regression scenarios in the browser and desktop Community link checks.`);
} finally {
  await browser.close();
}
