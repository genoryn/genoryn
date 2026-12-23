"""Builds the static genoryn.io site into website/dist (no npm, no bundler).

Inserts the shared head script, SEO metadata, navbar and footer into every page,
copies the shared design assets and writes sitemap.xml, robots.txt and the manifest.
Run: python website/build.py
"""
import hashlib
import json
import os
import pathlib
import re
import shutil
import subprocess
import tempfile
import urllib.request
import zipfile

import i18n
import seo
import updates

ROOT = pathlib.Path(__file__).resolve().parent
DESIGN = ROOT.parent / "design"
DIST = ROOT / "dist"
JS_FILES = [ROOT / "site.js", ROOT / "explorer.js", ROOT / "market.js", ROOT / "trades.js", ROOT / "miner-check.js", ROOT / "network-map.js",
            DESIGN / "assets" / "value.js", DESIGN / "assets" / "charts.js", ROOT / "assets" / "news.js"]
JS_FILES += [ROOT / "assets" / f"{k}.js" for k in ("community", "apps", "live", "live-insights", "hub", "seed") if (ROOT / "assets" / f"{k}.js").exists()]
_TR = {}
RELEASE = "https://github.com/genoryn/genoryn/releases/download/v{v}/{f}"
# macOS is published separately. Prefer the same-version signed manifest as
# soon as it is imported. Never construct a URL for a missing Mac package.
_MAC_DIR = ROOT.parent / "release" / "macos"
MAC_VERSION = max((d.name for d in _MAC_DIR.iterdir()
                   if re.fullmatch(r"\d+\.\d+\.\d+", d.name)
                   and tuple(map(int, d.name.split("."))) <= tuple(map(int, seo.VERSION.split(".")))
                   and (d / "SHA256SUMS-macOS").is_file()
                   and (d / "SHA256SUMS-macOS.sig").is_file()),
                  key=lambda v: tuple(map(int, v.split("."))))
MAC_RELEASE = RELEASE.format(v=MAC_VERSION, f="")
MAC_KEY = ROOT.parent / "docs" / "macos-release-key.pub"
MAC_DOWNLOADS = {f"mac-{ext}": f"GenorynKrypton-{MAC_VERSION}-macOS-Universal.{ext}" for ext in ("dmg", "zip")}
# Hive OS ships independently. Only advance this pin when that signed release contains the package.
HIVEOS_VERSION = "1.0.71"
HIVEOS_PACKAGE = RELEASE.format(v=HIVEOS_VERSION, f=f"genoryn-{HIVEOS_VERSION}.tar.gz")
# The files the download page offers, by placeholder (<!--SUM:win-setup--> and so on).
DOWNLOADS = {
    "win-setup": "GenorynKrypton-{v}-Windows-x64-Setup.exe",
    "win-zip": "genoryn-krypton-{v}-windows-x64-portable.zip",
    "deb": "genoryn-krypton_{v}_amd64.deb",
    "tgz": "genoryn-krypton-{v}-linux-x64.tar.gz",
    "ext": "genoryn-extension-{v}.zip",
    "android": "genoryn-krypton-{v}-android.apk",
}
# Omit artifacts that did not exist in older releases.
SINCE = {"ext": seo.EXTENSION_SINCE, "android": seo.ANDROID_SINCE}
KEY = ROOT.parent / "docs" / "release-key.pub"
_SUMS = {}
# Pages that moved: the old address keeps working. The server answers it with a permanent
# redirect (deploy/caddy/genoryn.io.caddy); this page is there for any host that does not.
MOVED = {"/market": "/exchange"}
MOVED_PAGE = """<!doctype html>
<html lang="{lang}" data-theme="dark">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Genoryn Krypton</title>
<meta name="robots" content="noindex, follow">
<link rel="canonical" href="https://genoryn.io{to}">
<meta http-equiv="refresh" content="0; url={to}">
<script src="/assets/moved.js" data-to="{to}"></script>
</head>
<body><p><a href="{to}">genoryn.io{to}</a></p></body>
</html>
"""


def out_name(path):
    """The file a page is written to: its address, so /exchange is exchange.html whatever its source is called."""
    return "index.html" if path == "/" else path.lstrip("/") + ".html"


def key_fingerprint():
    """SHA-256 of the release key (the first 16 digits are the short fingerprint)."""
    return hashlib.sha256(bytes.fromhex(KEY.read_text(encoding="utf-8").strip().lstrip("\ufeff"))).hexdigest()


def release_sums():
    """SHA-256 of each file of the current release, from its SHA256SUMS, taken only when
    SHA256SUMS.sig checks out against docs/release-key.pub. They come from GK_RELEASE_DIR
    when set (a release about to be published), otherwise from the GitHub release of
    seo.VERSION. Without them, or without the krypton-release checker, the page shows no
    hashes; a list whose signature fails stops the build."""
    tool = next((t for t in (ROOT.parent / "target" / "release" / n for n in ("krypton-release.exe", "krypton-release")) if t.is_file()), None)
    if tool is None:
        print("note: no krypton-release checker built; the download page shows no hashes")
        return {}

    def fetch(name):
        d = os.environ.get("GK_RELEASE_DIR")
        if d:
            return (pathlib.Path(d) / name).read_bytes()
        with urllib.request.urlopen(RELEASE.format(v=seo.VERSION, f=name), timeout=20) as r:
            return r.read(1 << 20)

    try:
        sums, sig = fetch("SHA256SUMS"), fetch("SHA256SUMS.sig")
    except Exception as e:
        print(f"note: no checksums for {seo.VERSION} yet ({e}); the download page shows no hashes")
        return {}
    with tempfile.TemporaryDirectory() as t:
        (pathlib.Path(t) / "SHA256SUMS").write_bytes(sums)
        (pathlib.Path(t) / "SHA256SUMS.sig").write_bytes(sig)
        r = subprocess.run([str(tool), "verify", str(KEY), str(pathlib.Path(t) / "SHA256SUMS"), str(pathlib.Path(t) / "SHA256SUMS.sig")],
                           capture_output=True, text=True)
    if r.returncode != 0:
        raise SystemExit(f"SHA256SUMS of {seo.VERSION} does not verify against docs/release-key.pub: {r.stderr.strip() or r.stdout.strip()}")
    out = {}
    for line in sums.decode("utf-8").splitlines():
        m = re.fullmatch(r"([0-9a-f]{64})  (\S+)", line.strip())
        if m:
            out[m.group(2)] = m.group(1)
    want = [f.format(v=seo.VERSION) for k, f in DOWNLOADS.items() if seo.released(SINCE.get(k, (0,)))]
    if not all(f in out for f in want):
        raise SystemExit(f"SHA256SUMS of {seo.VERSION} does not list every download: {', '.join(f for f in want if f not in out)}")
    print(f"download hashes: {len(want)} files of {seo.VERSION}, signature checked")
    return out


def mac_sums():
    """Check the Mac manifest separately. Platform signing keys are not interchangeable."""
    tool = ROOT.parent / "target" / "release" / ("krypton-release.exe" if os.name == "nt" else "krypton-release")
    if not tool.is_file():
        return {}
    manifest = _MAC_DIR / MAC_VERSION / "SHA256SUMS-macOS"
    subprocess.run([str(tool), "verify", str(MAC_KEY), str(manifest), str(manifest) + ".sig"], check=True)
    rows = manifest.read_text(encoding="ascii").splitlines()
    out = {}
    for row in rows:
        pair = re.fullmatch(r"([0-9a-f]{64})  (\S+)", row)
        if not pair or pair[2] in out:
            raise SystemExit("Unexpected macOS checksum line")
        out[pair[2]] = pair[1]
    if set(out) != set(MAC_DOWNLOADS.values()):
        raise SystemExit("Unexpected files in macOS manifest")
    return out


def sums_html(html):
    """The verified SHA-256 under each download button (code, never translated)."""
    for k, f in {**DOWNLOADS, **MAC_DOWNLOADS}.items():
        name = f.format(v=seo.VERSION)
        h = _SUMS.get(name)
        html = html.replace(f"<!--SUM:{k}-->", f'<p class="dl-sum"><code>{name}</code><code>SHA-256 {h}</code></p>' if h else "")
    return html


def built_langs():
    """English, and every language with a catalog."""
    return ["en"] + [c for c in i18n.OTHER if (i18n.LOCALES / c).is_dir() and any((i18n.LOCALES / c).glob("*.json"))]


def translations(lang):
    if lang not in _TR:
        _TR[lang] = i18n.load(lang)
    return _TR[lang]


def lang_menu(key, lang, langs, drawer=False):
    """Links to this page in every language, each named in its own language."""
    path = seo.metadata(key)["path"] if key else "/"

    def destination(code):
        if key in seo.TRADING or key == "swap":
            return seo.local_url(path, code)
        return i18n.local_path(code, path)

    def flag(code):
        return f'<img class="locale-flag" src="/assets/flags/{code}.svg" alt="" width="20" height="15" aria-hidden="true">'

    links = "".join(
        f'<a href="{destination(c)}" hreflang="{i18n.INFO[c]["lang"]}" lang="{i18n.INFO[c]["lang"]}" data-lang="{c}"'
        + (' aria-current="true" class="on"' if c == lang else "") + f'>{flag(c)}{i18n.INFO[c]["name"]}</a>' for c in langs)
    if drawer:
        return f'<span class="drawer-h">Language</span><div class="drawer-langs" translate="no">{links}</div>'
    code = "中" if lang == "zh-cn" else lang.upper()
    return ('<div class="nav-dd nav-lang">'
            '<button type="button" class="btn icon-btn nav-dd-btn nav-lang-btn" aria-expanded="false" aria-haspopup="true" '
            f'aria-controls="menu-lang" aria-label="Language" title="Language">{flag(lang)}<span translate="no">{code}</span></button>'
            f'<div class="nav-menu nav-lang-menu" id="menu-lang" translate="no">{links}</div></div>')


def i18n_note(lang):
    if lang == "en":
        return ""
    return f'<p class="i18n-note">{i18n.NOTE} <a href="/contribute#translations">{i18n.NOTE_LINK}</a>.</p>'


def seed_guide():
    """Keep genoryn.net setup instructions in sync with the reviewed full-node guide."""
    source = (ROOT / "full-node.html").read_text(encoding="utf-8")
    sections = dict(re.findall(r'<section class="pg-sec" id="([\w-]+)">(.*?)</section>', source, re.S))
    icons = {
        "requirements": "n-gauge", "what": "n-node", "why": "n-check", "costs": "n-eye",
        "linux": "n-term", "windows": "n-window", "macos": "n-window", "first": "pulse",
        "use": "n-wallet", "network": "n-globe", "tuning": "n-mining", "trouble": "n-help",
    }
    blocks = []
    for key, icon in icons.items():
        _, heading, body = re.split(r"<h2>([^<]+)</h2>", sections[key], maxsplit=1)
        expanded = " open" if key == "requirements" else ""
        blocks.append(
            f'<details class="seed-step" id="{key}"{expanded}>'
            f'<summary><svg aria-hidden="true"><use href="#{icon}"/></svg><span>{heading}</span></summary>'
            f'<div class="seed-content">{body}</div></details>'
        )
    return "\n".join(blocks)


# Keep the wallet captures pinned until the next set has been checked in.
WALLET_SHOTS = {
    "terminal": "web-terminal-dec19.png",
    "wallet": "wallet-v1.0.86.png", "mining": "mining-v1.0.86.png",
    "android": "android-home-v1.0.86.png", "browser": "extension-tab-v1.0.86.png",
    "extension": "extension-proof-v1.0.86.png",
}


# Each destination links to full-size first-party captures. Desktop and browser
# builds are labelled separately from public network data and market history.
PREVIEWS = {
    "home": ("terminal", "quick", "activity"),
    "hub": ("groups", "quick", "activity"),
    "live": ("activity", "node", "depth"),
    "seed": ("live", "activity", "mining"),
    "community": ("groups", "activity", "quick"),
    "exchange": ("wallet", "funds", "quick"),
    "apps": ("wallet", "android", "browser"),
    "download": ("wallet", "android", "browser"),
    "interface": ("funds", "android", "browser"),
    "mining": ("node", "activity", "wallet"),
    "audits": ("terminal", "funds", "extension"),
}
PREVIEW_LABELS = {
    "terminal": "Exchange", "wallet": "Desktop wallet", "depth": "Market depth",
    "mining": "Mining", "extension": "Browser extension", "live": "Genoryn Live", "node": "Full node",
    "groups": "Genoryn Talks", "activity": "Transactions", "quick": "Quick Swap",
    "android": "Android wallet", "browser": "Browser extension", "funds": "Show the balance",
}


def preview_strip(key):
    shots = PREVIEWS[key]
    tiles = []
    for name in shots:
        path = "/assets/shots/" + WALLET_SHOTS.get(name, f"preview-{name}.png")
        tiles.append(
            f'<a class="capture-tile" href="{path}" target="_blank" rel="noopener">'
            f'<span><img src="{path}" loading="lazy" decoding="async" alt=""></span>'
            f'<strong>{PREVIEW_LABELS[name]}</strong></a>'
        )
    note = ""
    if WALLET_SHOTS.keys() & set(shots) or "groups" in shots or "funds" in shots:
        note = '<p class="capture-note">Interface previews with sample data.</p>'
    strip = (ROOT / "_preview_strip.html").read_text(encoding="utf-8")
    return strip.replace("<!--PREVIEW_TILES-->", "\n    ".join(tiles)).replace("<!--PREVIEW_NOTE-->", note)


def assemble(page, key, lang, langs, head, nav, foot):
    """The English page with its shared parts, its head written for `lang`."""
    html = page.read_text(encoding="utf-8")
    if key == seo.QUICK:
        # Share the terminal's exact markup and scripts. Reuse the guide's
        # translated title and summary without adding another string catalog.
        guide = (ROOT / "swap.html").read_text(encoding="utf-8")
        summary = guide[guide.index("<title>"):guide.index("<!--SEO:swap-->")]
        html = html[:html.index("<title>")] + summary + html[html.index("<!--SEO:exchange-->"):]
        html = html.replace("<!--SEO:exchange-->", seo.head(key, lang, langs))
        html = html.replace('<body data-page="exchange">', '<body data-page="exchange" class="tx-instant">', 1)
    if "<!--OFFICIAL_MARKETS-->" in html:
        html = html.replace("<!--OFFICIAL_MARKETS-->", (ROOT / "_official_markets.html").read_text(encoding="utf-8"))
        html = html.replace("</head>", '<link rel="stylesheet" href="/assets/official-markets.css">\n</head>')
    if "<!--DESKTOP_GALLERY-->" in html:
        html = html.replace("<!--DESKTOP_GALLERY-->", (ROOT / "_desktop_gallery.html").read_text(encoding="utf-8"))
    if "<!--APP_INSTALLERS-->" in html:
        html = html.replace("<!--APP_INSTALLERS-->", (ROOT / "_app_installers.html").read_text(encoding="utf-8"))
    if key == "live" and "<!--LIVE_INSIGHTS-->" in html:
        html = html.replace("<!--LIVE_INSIGHTS-->", (ROOT / "_live_insights.html").read_text(encoding="utf-8"))
        html = html.replace("</head>", '<link rel="stylesheet" href="/assets/live-insights.css">\n</head>')
        player = '<script src="/assets/live.js" defer></script>'
        html = html.replace(player, '<script src="/assets/live-insights.js" defer></script>\n' + player)
    if key == "seed":
        html = html.replace("<!--SEED_GUIDE-->", seed_guide())
        origin = "https://genoryn.io" + ("" if lang == "en" else "/" + lang)
        html = re.sub(r'(<a [^>]*?href=")(?:https://genoryn\.io)?(/(?!/|talks/))', lambda match: match[1] + origin + "/", html)
    if "<!--PREVIEW_STRIP-->" in html:
        # Insert after rewriting the seed guide. Image and report paths stay on this host.
        html = html.replace("<!--PREVIEW_STRIP-->", preview_strip("exchange" if key == seo.QUICK else key))
        html = html.replace("</head>", '<link rel="stylesheet" href="/assets/preview-strip.css">\n</head>')
    if key == "evolution":
        filename = "README.md" if lang == "en" else f"{lang}.md"
        html = html.replace("<!--EVOLUTION_GITHUB-->", f"https://github.com/genoryn/genoryn/blob/main/docs/protocol-evolution/{filename}")
    if "<!--NAV-->" in html:
        # Start the common header styles and interaction script in parallel.
        hints = ['<link rel="preload" as="style" href="/site.css">',
                 '<link rel="preload" as="style" href="/assets/tokens.css">',
                 '<link rel="preload" as="script" href="/site.js">']
        html = html.replace("<!--FX_HEAD-->", "\n".join(hints) + "\n<!--FX_HEAD-->")
    scripts = "" if lang == "en" else f'\n<script src="/assets/i18n/{lang}.js"></script>'
    html = html.replace("<!--FX_HEAD-->", head + scripts).replace("<!--NAV-->", nav).replace("<!--FOOTER-->", foot)
    # The seed portal uses its own origin and localized /<lang>/seed routes.
    html = html.replace('href="https://genoryn.net/#', 'href="' + seo.local_url("/seed", lang) + '#')
    html = html.replace('href="https://genoryn.net/"', 'href="' + seo.local_url("/seed", lang) + '"')
    html = html.replace("<!--LANG-->", lang_menu(key, lang, langs)).replace("<!--LANG_DRAWER-->", lang_menu(key, lang, langs, True))
    html = html.replace("<!--I18N_NOTE-->", i18n_note(lang))
    if lang != "en":
        html = html.replace("<html ", f'<html data-path-prefix="/{lang}" ', 1)
    for k in seo.PAGES:
        html = html.replace(f"<!--SEO:{k}-->", seo.head(k, lang, langs))
    # Questions and answers come from seo.py, so the page and its JSON-LD never differ.
    html = html.replace("<!--FAQ:all-->", seo.faq_page_html())
    html = html.replace("<!--FAQ:quantum-->", seo.faq_html(seo.QUANTUM_FAQ))
    for k, pairs in seo.PAGE_FAQ.items():
        html = html.replace(f"<!--FAQ:{k}-->", seo.faq_html(pairs))
    html = html.replace("<!--ARTICLES-->", seo.articles_html())
    # Every update since the launch comes from updates.py: the page, the home page's
    # line about the latest one, the feed and the repository's CHANGELOG.md.
    html = html.replace("<!--UPDATES-->", updates.page_html())
    html = html.replace("<!--LATEST_UPDATE-->", updates.latest_html())
    if not seo.released(seo.EXTENSION_SINCE):
        html = re.sub(r"<!--EXT-->.*?<!--/EXT-->", "", html, flags=re.S)
    if not seo.released(seo.ANDROID_SINCE):
        html = re.sub(r"<!--ANDROID-->.*?<!--/ANDROID-->", "", html, flags=re.S)
    html = html.replace("<!--MAC_VERSION-->", MAC_VERSION).replace("<!--MAC_RELEASE-->", MAC_RELEASE)
    html = sums_html(html).replace("<!--KEYFP-->", key_fingerprint())
    # Resolve the pinned miner links independently of the current wallet release.
    html = html.replace("<!--HIVEOS_VERSION-->", HIVEOS_VERSION).replace("<!--HIVEOS_PACKAGE-->", HIVEOS_PACKAGE)
    return html.replace("<!--VERSION-->", seo.VERSION)


def extract():
    """locales/en/*.json from the English pages as built (python website/i18n.py extract)."""
    head = (DESIGN / "fx-head.html").read_text(encoding="utf-8")
    nav = (ROOT / "_nav.html").read_text(encoding="utf-8")
    foot = (ROOT / "_footer.html").read_text(encoding="utf-8")
    langs = ["en"] + i18n.OTHER
    tmp = ROOT / "dist-extract"
    shutil.rmtree(tmp, ignore_errors=True)
    tmp.mkdir()
    for k, p in seo.PAGES.items():
        (tmp / p["file"]).write_text(assemble(ROOT / p["file"], k, "en", langs, head, nav, foot), encoding="utf-8")
    snippets = [nav.replace("<!--LANG-->", lang_menu("home", "de", langs)).replace("<!--LANG_DRAWER-->", lang_menu("home", "de", langs, True)),
                foot.replace("<!--I18N_NOTE-->", i18n_note("de"))]
    files = i18n.extract(tmp, seo.PAGES, snippets, i18n.js_strings(JS_FILES))
    shutil.rmtree(tmp)
    words = {n: sum(len(re.sub(r"<[^>]+>", " ", v if isinstance(v, str) else " ".join(v.values())).split()) for v in c.values()) for n, c in files.items()}
    for n in sorted(words, key=words.get, reverse=True):
        print(f"{n:14} {len(files[n]):5} texts {words[n]:7} words")
    print(f"{'total':14} {sum(len(c) for c in files.values()):5} texts {sum(words.values()):7} words")


def llms_full():
    """README.md as plain Markdown for language models: no HTML, absolute links."""
    text = (ROOT.parent / "README.md").read_text(encoding="utf-8")
    text = text[text.index("## Why this exists"):]
    repo = "https://github.com/genoryn/genoryn/blob/main/"
    text = re.sub(r"\]\((?!https?:|#)([^)]+)\)", lambda m: f"]({repo}{m.group(1)})", text)
    text = re.sub(r"</?(details|summary|b)>", "", text)
    head = (ROOT / "llms.txt").read_text(encoding="utf-8").split("\n## ", 1)[0].rstrip()
    return head + "\n\n" + text


LOGOS = [DESIGN / "assets" / n for n in ("genoryn-mark-dark.svg", "genoryn-mark-light.svg", "genoryn-sign-black.svg", "genoryn-sign-white.svg")] + \
        [ROOT / "assets" / n for n in ("icon-192.png", "icon-512.png")]


def logos_zip():
    """The official logo files in one download (genoryn.io/integrate#logo), the same bytes for the same files."""
    with zipfile.ZipFile(DIST / "assets" / "genoryn-logos.zip", "w", zipfile.ZIP_DEFLATED) as z:
        for f in LOGOS:
            z.writestr(zipfile.ZipInfo("genoryn-logos/" + f.name, (2026, 11, 3, 0, 0, 0)), f.read_bytes(), zipfile.ZIP_DEFLATED)


def main():
    _SUMS.update(release_sums())
    _SUMS.update(mac_sums())
    if DIST.exists():
        shutil.rmtree(DIST)
    DIST.mkdir()
    shutil.copytree(DESIGN / "assets", DIST / "assets")
    shutil.copy(ROOT.parent / "apps/krypton-extension/src/ui/qr.js", DIST / "assets/gk-order-qr.js")
    if (ROOT / "assets").exists():
        shutil.copytree(ROOT / "assets", DIST / "assets", dirs_exist_ok=True)
    logos_zip()
    # Serve the same report and public totals as the GitHub audit, including offline builds.
    review = ROOT.parent / "docs" / "audit" / "2026-12-17-protocol-evolution"
    shutil.copy(review.with_suffix(".md"), DIST / "assets" / "protocol-evolution-review.md")
    shutil.copy(review.with_suffix(".json"), DIST / "assets" / "protocol-evolution-results.json")
    head = (DESIGN / "fx-head.html").read_text(encoding="utf-8")
    nav = (ROOT / "_nav.html").read_text(encoding="utf-8")
    foot = (ROOT / "_footer.html").read_text(encoding="utf-8")
    # Content version for cache busting (Cloudflare and browsers keep /assets for days).
    h = hashlib.sha256()
    for f in sorted(list(DESIGN.rglob("*")) + list(ROOT.glob("*.*")) + list((ROOT / "assets").rglob("*"))):
        if f.is_file() and "dist" not in f.parts:
            h.update(f.read_bytes())
    h.update((DIST / "assets/gk-order-qr.js").read_bytes())
    ver = h.hexdigest()[:10]
    # Stamp local imports too. Mixed cached revisions must not interpret a new quote format.
    terminal = DIST / "assets/terminal.js"
    if terminal.exists():
        source = terminal.read_text(encoding="utf-8")
        source = re.sub(r'(from "\./[a-z0-9-]+\.js)"', rf'\1?v={ver}"', source)
        terminal.write_text(source, encoding="utf-8")
    asset_ref = re.compile(r'((?:href|src)="|srcset="|, )(/(?:assets/[^"\s,?]+|site\.css|site\.js|explorer\.js|market\.js|trades\.js|miner-check\.js|network-map\.js))')
    langs = built_langs()
    by_file = {p["file"]: k for k, p in seo.PAGES.items()}
    en_js = i18n.js_strings(JS_FILES)
    report = []
    pages = [(page, by_file.get(page.name)) for page in sorted(ROOT.glob("*.html")) if not page.name.startswith("_")]
    pages.append((ROOT / "market.html", seo.QUICK))
    for page, key in pages:
        for lang in langs if key else ["en"]:
            html = assemble(page, key, lang, langs, head, nav, foot)
            if lang != "en":
                html = i18n.localize(html, lang, translations(lang), report, key, seo.PAGES)
            html = asset_ref.sub(lambda m: f"{m.group(1)}{m.group(2)}?v={ver}", html)
            html = html.replace('data-base="/assets/"', f'data-base="/assets/" data-v="{ver}"')
            name = out_name(seo.PAGES[key]["path"]) if key in seo.PAGES else page.name
            if key == seo.QUICK:
                name = seo.QUICK + ".html"
            out = DIST / (name if lang == "en" else f"{lang}/{name}")
            out.parent.mkdir(parents=True, exist_ok=True)
            out.write_text(html, encoding="utf-8")
    for old, new in MOVED.items():
        for lang in langs:
            out = DIST / (old.lstrip("/") + ".html" if lang == "en" else f"{lang}/{old.lstrip('/')}.html")
            out.parent.mkdir(exist_ok=True)
            out.write_text(MOVED_PAGE.format(lang=i18n.INFO[lang]["lang"], to=i18n.local_path(lang, new)), encoding="utf-8")
    (DIST / "assets" / "i18n").mkdir(exist_ok=True)
    for lang in langs[1:]:
        cat = json.dumps(i18n.js_catalog(lang, en_js), ensure_ascii=False, separators=(",", ":"))
        (DIST / "assets" / "i18n" / f"{lang}.js").write_text(f"GKI18N.add({cat});\n", encoding="utf-8")
    if report:
        missing = sum(1 for r in report if r[3] == "missing")
        print(f"translations: {missing} missing, {len(report) - missing} refused (English shown); details: python website/i18n_check.py")
    for f in ["site.css", "site.js", "explorer.js", "market.js", "trades.js", "miner-check.js", "network-map.js"]:
        shutil.copy(ROOT / f, DIST / f)
    # The project's signed list of verified Krypton coins (wallets check the signature).
    for f in ["verified-assets.json", "verified-assets.json.sig"]:
        shutil.copy(ROOT.parent / "docs" / f, DIST / f)
    # The release key, so the download page can be checked without GitHub.
    shutil.copy(KEY, DIST / "release-key.pub")
    shutil.copy(MAC_KEY, DIST / "macos-release-key.pub")
    (DIST / "sitemap.xml").write_text(seo.sitemap(langs), encoding="utf-8")
    for host in ("exchange", "trade"):
        (DIST / f"sitemap-{host}.xml").write_text(seo.sitemap(langs, host), encoding="utf-8")
    (DIST / "robots.txt").write_text(seo.ROBOTS, encoding="utf-8")
    (DIST / "site.webmanifest").write_text(seo.MANIFEST, encoding="utf-8")
    # For language models: the summary, and the full README with absolute links.
    shutil.copy(ROOT / "llms.txt", DIST / "llms.txt")
    (DIST / "llms-full.txt").write_text(llms_full(), encoding="utf-8")
    (DIST / "updates.xml").write_text(updates.atom(), encoding="utf-8")
    for f in ["updates.xsl", "updates.css"]:
        shutil.copy(ROOT / f, DIST / f)
    changelog = ROOT.parent / "CHANGELOG.md"
    text = updates.markdown().encode("utf-8")
    if not changelog.exists() or changelog.read_bytes() != text:
        changelog.write_bytes(text)
    if not updates.has(seo.VERSION):
        print(f"WARNING: website/updates.py has no entry for {seo.VERSION}")
    (DIST / ".well-known").mkdir()
    (DIST / ".well-known" / "security.txt").write_text(seo.SECURITY_TXT, encoding="utf-8")
    (DIST / f"{seo.INDEXNOW_KEY}.txt").write_text(seo.INDEXNOW_KEY, encoding="utf-8")
    if (ROOT / "assets" / "favicon.ico").exists():
        shutil.copy(ROOT / "assets" / "favicon.ico", DIST / "favicon.ico")
    print("built", DIST)


if __name__ == "__main__":
    main()
