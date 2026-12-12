"""Translation catalog of the browser extension's own texts (apps/krypton-extension).

    python apps/krypton-extension/tools/i18n_ext.py extract           locales/en/ext.json and locales/en/engine.json
    python apps/krypton-extension/tools/i18n_ext.py carry             copy what the desktop wallet and the site translated already
    python apps/krypton-extension/tools/i18n_ext.py flat <dir>        <dir>/flat/<lang>.json: what is still missing, {key: English}
    python apps/krypton-extension/tools/i18n_ext.py merge <dir>       <dir>/flat-done/<lang>.json into locales/<lang>/ext.json
    python apps/krypton-extension/tools/i18n_ext.py validate [<lang>] every catalog (or one) complete and well formed
    python apps/krypton-extension/tools/i18n_ext.py status            per language: translated / missing

The extension reuses the desktop wallet's catalogs (apps/krypton-wallet/locales): every
T("...") / TE / TH / Tn(n, "one", "other") text of src/ is keyed as website/i18n.py keys the
site and the wallet (the first 10 hex digits of its SHA-256). A text the desktop wallet
already has (its js.json or ui.json) is translated there; only the others go into
locales/en/ext.json. The engine of the extension (crates/krypton-web) has messages of its own
besides those it shares with the desktop wallet (its rust.json): they go into
locales/en/engine.json as templates ("{1} GNR"), matched like the desktop's. Translations of
both go into locales/<lang>/ext.json under the same keys; build.mjs merges them into the
catalog the extension loads ("js" and "rust").
"""
import json
import pathlib
import re
import sys

HERE = pathlib.Path(__file__).resolve().parent.parent
ROOT = HERE.parent.parent
sys.path.insert(0, str(ROOT / "website"))
import i18n  # noqa: E402
import i18n_wallet  # noqa: E402

SRC = HERE / "src"
ENGINE = ROOT / "crates" / "krypton-web" / "src"
DESKTOP = ROOT / "apps" / "krypton-wallet" / "locales" / "en"
LOCALES = HERE / "locales"
OUT = LOCALES / "en" / "ext.json"
OUT_ENGINE = LOCALES / "en" / "engine.json"
LANGS = ["de", "fr", "es", "pt", "ru", "tr", "zh-cn", "ja", "ko"]
# The plural forms a translation must give (Intl.PluralRules of the language picks among them).
FORMS = {"de": ["one", "other"], "tr": ["one", "other"], "fr": ["one", "many", "other"], "es": ["one", "many", "other"],
         "pt": ["one", "many", "other"], "ru": ["one", "few", "many", "other"], "zh-cn": ["other"], "ja": ["other"], "ko": ["other"]}
KEEP = ("GNR", "BTC")


def read(p):
    return json.loads(p.read_text(encoding="utf-8-sig")) if p.exists() else {}


def write(p, d):
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(json.dumps(d, ensure_ascii=False, indent=1, sort_keys=True) + "\n", encoding="utf-8", newline="\n")


def engine_strings():
    """The messages of crates/krypton-web, found as the desktop's are found in its Rust code."""
    out = {}
    for f in sorted(ENGINE.rglob("*.rs")):
        if "tests" in f.parts or f.name.endswith("_test.rs"):
            continue
        text = re.sub(r"#\[cfg\(test\)\]\s*mod tests\s*\{.*", "", f.read_text(encoding="utf-8"), flags=re.S)
        found = [(m.group(1), 2) for m in i18n_wallet.RUST_SITES.finditer(text)]
        found += [(m.group(1) or m.group(2), 4) for m in i18n_wallet.RUST_MORE.finditer(text)]
        found += [(m.group(1), 6) for m in i18n_wallet.RUST_CONST.finditer(text)]
        for lit, least in found:
            # A `\` at a line's end continues the string without the next line's indentation.
            t = i18n_wallet.rust_template(re.sub(r"\\\r?\n\s*", "", lit)).strip()
            if len(re.findall(r"[A-Za-z]{2,}", t)) < least or len(t) > 600 or re.search(r"::|https?:|/v1/|\.rs\b|^\{\d\}$|[=<>]{2}|_[a-z]+_|charset=", t):
                continue
            out.setdefault(i18n.key(t), t)
    return out


def extract():
    files = sorted(p for p in SRC.rglob("*.js") if p.name != "engine-mock.js")
    found = i18n.js_strings(files)
    known = set()
    for name in ("js", "ui"):
        known |= set(read(DESKTOP / f"{name}.json"))
    own = {k: v for k, v in sorted(found.items()) if k not in known}
    write(OUT, own)
    words = sum(len((v if isinstance(v, str) else " ".join(v.values())).split()) for v in own.values())
    print(f"{len(found)} texts in the extension, {len(found) - len(own)} already in the desktop catalogs, "
          f"{len(own)} new ({words} words) -> {OUT.relative_to(ROOT)}")
    desk_rust = set(read(DESKTOP / "rust.json"))
    eng = engine_strings()
    # Also those the page writes too: the engine's copy is matched as a message (TR), the page's as a text (T).
    mine = {k: v for k, v in sorted(eng.items()) if k not in desk_rust}
    write(OUT_ENGINE, mine)
    words = sum(len(v.split()) for v in mine.values())
    print(f"{len(eng)} engine messages, {len(eng) - len(mine)} shared with the desktop wallet, "
          f"{len(mine)} of its own ({words} words) -> {OUT_ENGINE.relative_to(ROOT)}")


def sources():
    """Every text the extension's catalogs translate: key -> English (string or plural object)."""
    return {**read(OUT_ENGINE), **read(OUT)}


def problem(lang, src, t):
    """None if `t` may be used as the translation of `src` in `lang`, else why not."""
    why = i18n.check_js(src, t)
    if why:
        return why
    if isinstance(src, dict):
        missing = [f for f in FORMS[lang] if not isinstance(t.get(f), str) or not t[f].strip()]
        if missing:
            return "plural forms missing: " + ", ".join(missing)
        texts, eng = list(t.values()), src["one"] + " " + src["other"]
    else:
        texts, eng = [t], src
    for s in texts:
        if eng.count("**") and s.count("**") != (src["other"] if isinstance(src, dict) else src).count("**"):
            return "**bold** markup differs"
        for w in KEEP:
            if w in eng and w not in s:
                return f"{w} not kept"
    plain = [src["one"], src["other"]] if isinstance(src, dict) else [src]
    if any(s.strip() in plain for s in texts) and len(re.findall(r"[A-Za-z]{3,}", plain[-1])) >= 2:
        return "left in English"
    return None


def catalog(lang):
    return read(LOCALES / lang / "ext.json")


def carry():
    src = sources()
    for lang in LANGS:
        have = catalog(lang)
        known = i18n_wallet.load(lang)
        added = 0
        for k, s in src.items():
            if k in have and not problem(lang, s, have[k]):
                continue
            t = known.get(k)
            if t is not None and not problem(lang, s, t):
                have[k] = t
                added += 1
        write(LOCALES / lang / "ext.json", have)
        done = sum(1 for k, s in src.items() if k in have and not problem(lang, s, have[k]))
        print(f"{lang:6} carried {added:4} from the desktop wallet and the site; {done}/{len(src)} translated")


def missing(lang):
    have = catalog(lang)
    return {k: s for k, s in sorted(sources().items()) if k not in have or problem(lang, s, have[k])}


def flat(d):
    d = pathlib.Path(d)
    for lang in LANGS:
        m = missing(lang)
        write(d / "flat" / f"{lang}.json", m)
        print(f"{lang:6} {len(m):4} texts to translate -> {d / 'flat' / (lang + '.json')}")


def merge(d):
    d = pathlib.Path(d)
    src = sources()
    for lang in LANGS:
        f = d / "flat-done" / f"{lang}.json"
        if not f.exists():
            print(f"{lang:6} no {f}")
            continue
        done, have, ok, bad = read(f), catalog(lang), 0, []
        for k, t in done.items():
            if k.startswith("_"):
                continue
            if k not in src:
                bad.append((k, "not a text of the extension"))
            elif (why := problem(lang, src[k], t)):
                bad.append((k, why))
            else:
                have[k] = t
                ok += 1
        write(LOCALES / lang / "ext.json", have)
        print(f"{lang:6} merged {ok}, refused {len(bad)}, still missing {len(missing(lang))}")
        for k, why in bad[:20]:
            print(f"         {k}: {why}")


def validate(only=None):
    src, bad_total = sources(), 0
    for lang in [only] if only else LANGS:
        have = catalog(lang)
        miss = [k for k in src if k not in have]
        bad = [(k, problem(lang, src[k], have[k])) for k in src if k in have and problem(lang, src[k], have[k])]
        bad_total += len(miss) + len(bad)
        print(f"{lang:6} {len(src) - len(miss) - len(bad)}/{len(src)} good, {len(miss)} missing, {len(bad)} refused")
        for k, why in bad[:20]:
            print(f"         {k}: {why}")
    return bad_total


def status():
    src = sources()
    for lang in LANGS:
        print(f"{lang:6} {len(src) - len(missing(lang))}/{len(src)} translated")


if __name__ == "__main__":
    cmd, rest = (sys.argv[1] if len(sys.argv) > 1 else ""), sys.argv[2:]
    if cmd == "extract":
        extract()
    elif cmd == "carry":
        carry()
    elif cmd == "flat" and rest:
        flat(rest[0])
    elif cmd == "merge" and rest:
        merge(rest[0])
    elif cmd == "validate":
        sys.exit(1 if validate(rest[0] if rest else None) else 0)
    elif cmd == "status":
        status()
    else:
        print(__doc__)
