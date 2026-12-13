"""Rebuild Android catalogs from the existing wallet + extension translations; no network."""
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
OUT = Path(__file__).resolve().parents[1] / "app/src/main/assets/locales"
LANGS = ("en", "de", "fr", "es", "pt", "ru", "tr", "zh-cn", "ja", "ko")

def read(path):
    return json.loads(path.read_text(encoding="utf-8-sig"))

def main():
    OUT.mkdir(parents=True, exist_ok=True)
    ext_en = read(ROOT / "apps/krypton-extension/locales/en/ext.json")
    mobile = read(Path(__file__).with_name("mobile_messages.json"))
    for lang in LANGS:
        text, rust = {}, []
        if lang != "en":
            wallet = read(ROOT / f"apps/krypton-wallet/locales/build/{lang}.json")
            for group in ("dom", "js"):
                text.update({k: v for k, v in wallet.get(group, {}).items() if isinstance(v, str) and "<0" not in k})
            rust = wallet.get("rust", [])
            translated = read(ROOT / f"apps/krypton-extension/locales/{lang}/ext.json")
            for key, english in ext_en.items():
                value = translated.get(key)
                if isinstance(english, str) and isinstance(value, str):
                    text[english] = value
            for english, translations in mobile.items():
                value = translations.get(lang)
                if not isinstance(value, str) or not value.strip():
                    raise ValueError(f"Missing Android translation: {lang}: {english}")
                text[english] = value
        result = {"lang": lang, "text": text, "rust": rust}
        (OUT / f"{lang}.json").write_bytes((json.dumps(result, ensure_ascii=False, separators=(",", ":")) + "\n").encode("utf-8"))
    print(f"Built {len(LANGS)} Android catalogs from existing translations.")

if __name__ == "__main__":
    main()
