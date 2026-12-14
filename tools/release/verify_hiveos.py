"""Check the distinct Hive OS install target without extracting or running it."""
from pathlib import Path
import re
import sys
import tempfile

from package_wallet import ROOT, verified_assets, version_tuple
from verify_published import DOWNLOADS, PublicDownloads

sys.path.insert(0, str(ROOT / "website"))
import build
import i18n
import seo


def check_links():
    """Check all guides, even when only the wallet version has changed."""
    version = build.HIVEOS_VERSION
    version_tuple(version)
    base = f"{DOWNLOADS}v{version}/"
    name = f"genoryn-{version}.tar.gz"
    package = base + name
    links = (package, base + "SHA256SUMS", base + "SHA256SUMS.sig")
    if build.HIVEOS_PACKAGE != package:
        raise ValueError("Hive OS must use its own versioned GitHub release URL")
    for guide in ("README.md", "docs/hiveos/README.md", "integrations/hiveos/README.md"):
        text = (ROOT / guide).read_text(encoding="utf-8")
        if any(link + ")" not in text for link in links):
            raise ValueError(f"{guide} must link to the current Hive OS package, checksums and signature")
    langs = build.built_langs()
    if "en" not in langs or len(langs) < 10:
        raise ValueError("The Hive OS guides must be available in all supported languages")
    for key in ("mining", "art-mining"):
        page = build.ROOT / seo.PAGES[key]["file"]
        for lang in langs:
            html = build.assemble(page, key, lang, langs, "", "", "")
            if lang != "en":
                html = i18n.localize(html, lang, build.translations(lang), [], key, seo.PAGES)
            if (any(f'href="{url}"' not in html for url in links)
                    or f">{package}</a>" not in html or "<!--HIVEOS_" in html
                    or re.search(r"releases/latest/download/genoryn-\d", html)):
                raise ValueError(f"Incorrect Hive OS installation links on {key} ({lang})")
    return base, name


def check_package(downloads, verifier):
    base, name = check_links()
    with tempfile.TemporaryDirectory() as tmp:
        directory = Path(tmp)
        for file in ("SHA256SUMS", "SHA256SUMS.sig", name):
            url = base + file
            downloads.limits[url] = 64 * 1024**2 if file == name else 1024**2
            (directory / file).write_bytes(downloads.get(url, "application/octet-stream"))
        return verified_assets(directory, verifier, [name])[name]


if __name__ == "__main__":
    tool = ROOT / "target/release" / ("krypton-release.exe" if sys.platform == "win32" else "krypton-release")
    checksum = check_package(PublicDownloads(), tool)
    print(f"Hive OS {build.HIVEOS_VERSION} links, signature and archive verified. SHA-256 {checksum}")
