#!/usr/bin/env python3
"""Verify the public release with the fixed original verifier, without credentials.

The original runs in-process with a harmless placeholder argv value. A restricted
urllib adapter strips its Authorization header, validates HTTPS destinations and
bounds downloads. No GitHub token is read, passed to an OS process, or logged.
"""
import argparse
from contextlib import redirect_stdout
import hashlib
import io
import json
from pathlib import Path
import re
import subprocess
import sys
import urllib.error
import urllib.parse
import urllib.request
from package_wallet import ROOT, digest, manifest_entries

ORIGINAL = Path("C:/Users/maxki/Downloads/genoryn-ref/work-1058/verify_release.py")
ORIGINAL_SHA256 = "023248c5edf066fd85dba3a41f20fd77b41201e4ec1f4c5eb39e331fcb20debe"
VERIFIER = ROOT / "target/release" / ("krypton-release.exe" if sys.platform == "win32" else "krypton-release")
MAC_KEY = ROOT / "docs/macos-release-key.pub"
MAC_KEY_FINGERPRINT = "dbc5517c68c5307a5c36a8b44a0da75df998968a38c4b5ab6b231707fc148cd6"
MAC_METADATA = {"macos-release-key.pub", "SHA256SUMS-macOS", "SHA256SUMS-macOS.sig"}
API = "https://api.github.com/repos/genoryn/genoryn"
DOWNLOADS = "https://github.com/genoryn/genoryn/releases/download/"
MANIFEST_FILES = {"SHA256SUMS", "SHA256SUMS.sig"}
MAX_ASSET = 512 * 1024**2


def expected_payloads(version):
    return {f"GenorynKrypton-{version}-Windows-x64-Setup.exe", f"genoryn-krypton-{version}-windows-x64-portable.zip",
            f"genoryn-extension-{version}.zip", f"genoryn-krypton-{version}-linux-x64.tar.gz",
            f"genoryn-krypton_{version}_amd64.deb", f"genoryn-krypton-{version}-android.apk",
            "genoryn-krypton-android.apk", f"genoryn-krypton-{version}-play.aab",
            f"genoryn-krypton-{version}-source.tar.gz", "release-key.pub"}


def mac_payloads(version):
    return {f"GenorynKrypton-{version}-macOS-Universal.{suffix}" for suffix in ("dmg", "zip")}


def verify_macos(directory, version):
    # Only the pinned checkout key may authenticate this independent manifest.
    key = MAC_KEY.read_bytes()
    if hashlib.sha256(bytes.fromhex(key.decode("ascii"))).hexdigest() != MAC_KEY_FINGERPRINT:
        raise ValueError("Unexpected macOS release key fingerprint")
    if (directory / MAC_KEY.name).read_bytes() != key:
        raise ValueError("Published macOS release key differs from the trusted key")
    manifest = directory / "SHA256SUMS-macOS"
    result = subprocess.run([str(VERIFIER), "verify", str(MAC_KEY), str(manifest), str(directory / "SHA256SUMS-macOS.sig")],
                            capture_output=True, text=True, timeout=60)
    if result.returncode or result.stdout.strip() != "OK: valid ML-DSA-87 + SLH-DSA-SHAKE-256s signature":
        raise ValueError("Invalid macOS release signature")
    entries = manifest_entries(manifest.read_bytes().decode("ascii"))
    if set(entries) != mac_payloads(version):
        raise ValueError("Unexpected macOS manifest payloads")
    for name, checksum in entries.items():
        if digest(directory / name) != checksum:
            raise ValueError(f"Published macOS checksum mismatch for {name}")


def safe_url(url, *, redirect=False):
    parsed = urllib.parse.urlsplit(url)
    if parsed.scheme != "https" or parsed.username or parsed.password or parsed.port not in (None, 443):
        raise ValueError("Only credential-free HTTPS release URLs are allowed")
    host = parsed.hostname
    if host == "api.github.com" and parsed.path.startswith("/repos/genoryn/genoryn/"):
        return
    if host == "github.com" and parsed.path.startswith("/genoryn/genoryn/releases/download/"):
        return
    if redirect and host in ("release-assets.githubusercontent.com", "objects.githubusercontent.com"):
        return
    raise ValueError("Unexpected public release download destination")


class ReleaseRedirects(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        safe_url(newurl, redirect=True)
        # Rebuild rather than forward any header from the original verifier.
        return urllib.request.Request(newurl, headers={"User-Agent": "genoryn-public-release-verifier",
                                                       "Accept": req.get_header("Accept", "application/octet-stream")})


class LimitedResponse:
    def __init__(self, response, limit):
        self.response, self.remaining = response, limit

    def read(self, size=-1):
        request_size = self.remaining + 1 if size < 0 else min(size, self.remaining + 1)
        data = self.response.read(request_size)
        self.remaining -= len(data)
        if self.remaining < 0:
            raise ValueError("Public release response exceeds its permitted size")
        return data

    def __enter__(self):
        return self

    def __exit__(self, *args):
        self.response.close()


class PublicDownloads:
    def __init__(self):
        self.opener = urllib.request.build_opener(ReleaseRedirects)
        self.limits = {}
        self.snapshot = {}

    def open(self, requested, data=None, timeout=600, **kwargs):
        if data is not None or kwargs:
            raise ValueError("Unexpected arguments to public release downloader")
        request = requested if isinstance(requested, urllib.request.Request) else urllib.request.Request(requested)
        safe_url(request.full_url)
        if request.get_method() != "GET" or request.data is not None:
            raise ValueError("Public verification only permits GET requests")
        if request.full_url in self.snapshot:
            return io.BytesIO(self.snapshot[request.full_url])
        # The original script's Authorization: token PLACEHOLDER is discarded here.
        clean = urllib.request.Request(request.full_url, headers={
            "User-Agent": "genoryn-public-release-verifier",
            "Accept": request.get_header("Accept", "application/vnd.github+json")})
        limit = self.limits.get(request.full_url, 4 * 1024**2)
        response = self.opener.open(clean, timeout=min(timeout, 600))
        try:
            advertised = response.headers.get("Content-Length")
            if advertised is not None and int(advertised) > limit:
                raise ValueError("Public release response advertises an excessive size")
        except Exception:
            response.close()
            raise
        return LimitedResponse(response, limit)

    def get(self, url, accept="application/vnd.github+json"):
        with self.open(urllib.request.Request(url, headers={"Accept": accept})) as response:
            return response.read()

    def json(self, route):
        return json.loads(self.get(API + route))


def validate_release(release, latest, version, commit):
    if release.get("tag_name") != "v" + version or release.get("target_commitish") != commit:
        raise ValueError("Release tag or explicit target commit differs from the reviewed release")
    if release.get("draft") or release.get("prerelease") or not release.get("published_at"):
        raise ValueError("Release must be published and stable")
    if latest.get("id") != release.get("id") or latest.get("tag_name") != "v" + version:
        raise ValueError("The verified release is not the latest release")
    assets, names, ids = {}, set(), set()
    for asset in release.get("assets", []):
        name, asset_id, size = asset.get("name"), asset.get("id"), asset.get("size")
        if not isinstance(name, str) or not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]*", name) or name.casefold() in names:
            raise ValueError("Unsafe or duplicate published asset filename")
        if type(asset_id) is not int or asset_id <= 0 or asset_id in ids or type(size) is not int or not 0 < size <= MAX_ASSET:
            raise ValueError("Invalid asset identity or size")
        if asset.get("url") != f"{API}/releases/assets/{asset_id}" or asset.get("browser_download_url") != f"{DOWNLOADS}v{version}/{name}":
            raise ValueError("Published asset URL is outside the reviewed release")
        names.add(name.casefold())
        ids.add(asset_id)
        assets[name] = asset
    primary = expected_payloads(version) | MANIFEST_FILES
    if set(assets) not in (primary, primary | mac_payloads(version) | MAC_METADATA):
        raise ValueError("Published release has missing or extra assets")
    if any(assets[name]["size"] > limit for name, limit in (
            ("SHA256SUMS-macOS", 4096), ("SHA256SUMS-macOS.sig", 128 * 1024),
            ("macos-release-key.pub", 8192)) if name in assets):
        raise ValueError("Oversized macOS release metadata")
    notes = release.get("body") or ""
    if not all(name in notes for name in expected_payloads(version)):
        raise ValueError("Release notes do not mention every signed payload")
    return assets


def tag_commit(downloads, version):
    current = downloads.json("/git/ref/tags/v" + version)["object"]
    for _ in range(5):
        value = current.get("sha", "")
        if not re.fullmatch(r"[0-9a-f]{40}", value):
            raise ValueError("Invalid tag object identity")
        if current.get("type") == "commit":
            return value
        if current.get("type") != "tag":
            raise ValueError("Release tag does not reference a commit")
        current = downloads.json("/git/tags/" + value)["object"]
    raise ValueError("Release tag indirection exceeds the verification limit")


def verify(version, commit, *, require_macos=False):
    source = ORIGINAL.read_bytes()
    if hashlib.sha256(source).hexdigest() != ORIGINAL_SHA256:
        raise ValueError("The fixed original verifier changed; review it before updating the pin")
    downloads = PublicDownloads()
    release = downloads.json("/releases/tags/v" + version)
    latest = downloads.json("/releases/latest")
    assets = validate_release(release, latest, version, commit)
    has_macos = "SHA256SUMS-macOS" in assets
    if require_macos and not has_macos:
        raise ValueError("The separate macOS release was required but is absent")
    if tag_commit(downloads, version) != commit:
        raise ValueError("Actual Git tag does not resolve to the reviewed source commit")
    downloads.limits.update({asset["url"]: asset["size"] for asset in assets.values()})
    manifest = downloads.get(assets["SHA256SUMS"]["url"], "application/octet-stream")
    entries = manifest_entries(manifest.decode("ascii"))
    if set(entries) != expected_payloads(version):
        raise ValueError("Signed manifest has missing, unsafe, duplicate or extra payloads")
    assembly_path = ROOT / "target" / f"release-{version}" / "final/assembly.json"
    if assembly_path.exists():
        assembly = json.loads(assembly_path.read_text(encoding="utf-8-sig"))
        if assembly.get("source_commit") != commit or assembly.get("assets") != entries or assembly.get("manifest_sha256") != hashlib.sha256(manifest).hexdigest():
            raise ValueError("Published manifest differs from the locally reviewed final assembly")
    previous_argv, previous_open = sys.argv, urllib.request.urlopen
    output, namespace = io.StringIO(), {"__name__": "__main__", "__file__": str(ORIGINAL)}
    # Freeze the already-validated metadata and manifest while the original runs.
    # Its file-writing loop must never see a name/path changed after preflight.
    downloads.snapshot = {API + "/releases/tags/v" + version: json.dumps(release).encode(),
                          API + "/releases/latest": json.dumps(latest).encode(),
                          assets["SHA256SUMS"]["url"]: manifest}
    try:
        sys.argv = [str(ORIGINAL), "PUBLIC_NO_TOKEN", version]
        urllib.request.urlopen = downloads.open
        try:
            with redirect_stdout(output):
                exec(compile(source, str(ORIGINAL), "exec"), namespace)
        except SystemExit as result:
            if result.code not in (None, 0):
                raise ValueError("Original published-release verifier failed") from None
    finally:
        sys.argv, urllib.request.urlopen = previous_argv, previous_open
        downloads.snapshot.clear()
    if "RELEASE VERIFIED" not in output.getvalue():
        raise ValueError("Original verifier did not report success")
    temporary = namespace["tmp"]
    if (temporary / "SHA256SUMS").read_bytes() != manifest or {p.name for p in temporary.iterdir()} != set(assets):
        raise ValueError("Downloaded asset set changed during verification")
    if (temporary / "genoryn-krypton-android.apk").read_bytes() != (temporary / f"genoryn-krypton-{version}-android.apk").read_bytes():
        raise ValueError("Published Android stable alias differs from the versioned APK")
    if has_macos:
        # The original checks all download sizes. Its signed manifest must still
        # name exactly the ten primary payloads. Verify the five extra files here
        # before emitting any of the original verifier's success messages.
        verify_macos(temporary, version)
    final_release, final_latest = downloads.json("/releases/tags/v" + version), downloads.json("/releases/latest")
    final_assets = validate_release(final_release, final_latest, version, commit)
    if {name: (asset["id"], asset["size"]) for name, asset in final_assets.items()} != {name: (asset["id"], asset["size"]) for name, asset in assets.items()} or tag_commit(downloads, version) != commit:
        raise ValueError("Published release changed while its assets were being verified")
    print(output.getvalue().rstrip())
    print("Strict checks: latest stable tag, exact source commit, twelve primary assets, complete signed manifest, identical Android aliases.")
    if has_macos:
        print("Five separate macOS assets verified with pinned key, hybrid signature and exact DMG and ZIP checksums.")
    print("RELEASE VERIFIED")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", required=True)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--require-macos", action="store_true", help="Fail if the five separately signed macOS assets are absent")
    args = parser.parse_args()
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", args.version) or not re.fullmatch(r"[0-9a-f]{40}", args.commit):
        parser.error("Use a plain x.y.z version and full lowercase source commit SHA")
    try:
        verify(args.version, args.commit, require_macos=args.require_macos)
    except Exception as error:
        if isinstance(error, urllib.error.HTTPError):
            message = f"public GitHub HTTP {error.code}; retry after rate limiting if applicable"
        else:
            message = str(error) if type(error) is ValueError else type(error).__name__
        print("VERIFY FAILED: " + message)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
