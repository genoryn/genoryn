import fs from "node:fs";
import path from "node:path";

// Chrome uses regional locale directories for Portuguese and Simplified Chinese.
const aliases = { pt: ["pt_BR", "pt_PT"], "zh-cn": ["zh_CN"] };

export function writeStoreMetadata(out, manifest, langs) {
  const listings = JSON.parse(fs.readFileSync(new URL("../store/listings.json", import.meta.url), "utf8"));
  for (const lang of langs) {
    const { title, summary } = listings[lang] || {};
    for (const [field, value, max] of [["title", title, 75], ["summary", summary, 132]]) {
      if (typeof value !== "string" || !value.trim() || value.length > max || /[\r\n$]/.test(value)) {
        throw new Error(`Invalid Chrome ${field} for ${lang}`);
      }
    }
    const translations = { walletName: { message: title }, walletSummary: { message: summary } };
    for (const locale of aliases[lang] || [lang]) {
      const dir = path.join(out, "_locales", locale);
      fs.mkdirSync(dir, { recursive: true });
      fs.writeFileSync(path.join(dir, "messages.json"), JSON.stringify(translations, null, 2) + "\n");
    }
  }
  manifest.default_locale = "en";
  manifest.name = manifest.action.default_title = "__MSG_walletName__";
  manifest.description = "__MSG_walletSummary__";
}
