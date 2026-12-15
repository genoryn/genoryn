/* No network or wallet required. Checks both store catalogs and release manifest localization. */
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { writeStoreMetadata } from "../tools/store-metadata.mjs";

const read = file => JSON.parse(fs.readFileSync(new URL(file, import.meta.url), "utf8"));
const chrome = read("../store/listings.json");
const play = read("../../krypton-android/play/listings.json");
const langs = ["de", "en", "es", "fr", "ja", "ko", "pt", "ru", "tr", "zh-cn"];
assert.deepEqual(Object.keys(chrome).sort(), langs);
assert.deepEqual(Object.keys(play).sort(), langs);
const root = fs.mkdtempSync(path.join(os.tmpdir(), "gnr-store-"));
try {
  const manifest = read("../src/manifest.json");
  const original = structuredClone(manifest);
  writeStoreMetadata(root, manifest, langs);
  assert.deepEqual(manifest, {
    ...original, default_locale: "en", name: "__MSG_walletName__", description: "__MSG_walletSummary__",
    action: { ...original.action, default_title: "__MSG_walletName__" },
  });
  for (const lang of langs) {
    const listing = play[lang];
    for (const [key, max] of [["title", 30], ["short_description", 80], ["full_description", 4000]]) {
      // Play counts full-width glyphs twice.
      const width = Array.from(listing[key], c => /[\u3000-\u9fff\uac00-\ud7af\uff01-\uff60]/u.test(c) ? 2 : 1).reduce((a, b) => a + b, 0);
      assert.ok(listing[key].trim() && width <= max, lang + " Play " + key);
    }
    const { title, summary, description } = chrome[lang];
    assert.ok(description.trim() && description.length <= 16000);
    assert.ok(summary.includes("GNR") && listing.short_description.includes("GNR"));
    for (const locale of lang === "pt" ? ["pt_BR", "pt_PT"] : lang === "zh-cn" ? ["zh_CN"] : [lang]) {
      const messages = JSON.parse(fs.readFileSync(path.join(root, "_locales", locale, "messages.json"), "utf8"));
      assert.deepEqual(messages, { walletName: { message: title }, walletSummary: { message: summary } });
    }
  }
  assert.throws(() => writeStoreMetadata(root, manifest, ["missing"]), /Invalid Chrome title/);
  console.log("PASS: 10 Play and Chrome listings, 11 Chrome locale directories, unchanged manifest permissions");
} finally {
  fs.rmSync(root, { recursive: true, force: true });
}
