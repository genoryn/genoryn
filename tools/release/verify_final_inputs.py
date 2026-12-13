#!/usr/bin/env python3
"""Verify public package/signing evidence before final assembly; never reads keys."""
import argparse
import hashlib
import json
from pathlib import Path
import tarfile
import zipfile
from package_wallet import ENGINES, ROOT, digest, verified_assets


def read_report(directory, name, version):
    report = json.loads((directory.parent / name).read_text(encoding="utf-8-sig"))
    if report.get("version") != version:
        raise ValueError("Input report has the wrong release version")
    return report


def archive_hashes(path, version):
    prefix = f"genoryn-krypton-{version}/"
    hashes = {}
    if path.suffix == ".zip":
        with zipfile.ZipFile(path) as archive:
            for entry in archive.infolist():
                if entry.is_dir():
                    continue
                if not entry.filename.startswith(prefix):
                    raise ValueError("Unexpected portable ZIP entry")
                name = entry.filename[len(prefix):]
                if name in hashes or ".." in Path(name).parts:
                    raise ValueError("Duplicate or unsafe portable ZIP entry")
                with archive.open(entry) as stream:
                    hashes[name] = hashlib.file_digest(stream, "sha256").hexdigest()
    else:
        with tarfile.open(path) as archive:
            for entry in archive:
                if entry.isdir():
                    continue
                if not entry.isfile() or not entry.name.startswith(prefix):
                    raise ValueError("Unexpected portable TAR entry")
                name = entry.name[len(prefix):]
                if name in hashes or ".." in Path(name).parts:
                    raise ValueError("Duplicate or unsafe portable TAR entry")
                with archive.extractfile(entry) as stream:
                    hashes[name] = hashlib.file_digest(stream, "sha256").hexdigest()
    return hashes


def check_inputs(version, windows, linux, android, play):
    baseline_version = "1.0.71"
    baseline = Path("C:/Users/maxki/Downloads/genoryn-ref/release/out")
    old_windows = f"genoryn-krypton-{baseline_version}-windows-x64-portable.zip"
    old_linux = f"genoryn-krypton-{baseline_version}-linux-x64.tar.gz"
    old_deb = f"genoryn-krypton_{baseline_version}_amd64.deb"
    authenticated = verified_assets(baseline, ROOT / "target/release/krypton-release.exe", [old_windows, old_linux, old_deb])
    for platform, directory, previous, ending, wallet, readme in (
        ("windows", windows, old_windows, "windows-x64-portable.zip", "krypton-wallet.exe", "README.txt"),
        ("linux", linux, old_linux, "linux-x64.tar.gz", "krypton-wallet", "README.md"),
    ):
        report = read_report(directory, "preserved-binaries.json", version)
        if report.get("baseline_version") != baseline_version or report.get("platform") != platform:
            raise ValueError("Incorrect baseline/platform evidence")
        for name, checksum in report["verified_assets"].items():
            if authenticated.get(name) != checksum:
                raise ValueError("Package baseline evidence is not authenticated")
        before = archive_hashes(baseline / previous, baseline_version)
        after = archive_hashes(directory / f"genoryn-krypton-{version}-{ending}", version)
        protected = {name: value for name, value in before.items() if name not in (wallet, readme)}
        retained = {name: value for name, value in after.items() if name not in (wallet, readme)}
        if not protected or protected != retained or protected != report["preserved_archive_files"]:
            raise ValueError("A protected baseline portable file was changed")
        if after.get(wallet) != report["wallet_sha256"]:
            raise ValueError("Packaged wallet differs from build evidence")
        if platform == "linux":
            for engine in ENGINES:
                if report["preserved_debian_files"].get(f"usr/bin/{engine}") != before[engine]:
                    raise ValueError("Debian CI evidence does not retain the baseline engine")
            with (directory / f"genoryn-krypton_{version}_amd64.deb").open("rb") as stream:
                if stream.read(8) != b"!<arch>\n":
                    raise ValueError("Invalid Debian artifact container")
    fingerprint = (ROOT / "docs/android-signing-certificate.sha256").read_text().strip()
    android_report = read_report(android, "signing-report.json", version)
    play_report = read_report(play, "signing-report.json", version)
    major, minor, patch = map(int, version.split("."))
    code = major * 1000000 + minor * 1000 + patch
    for report in (android_report, play_report):
        if report.get("certificate_sha256") != fingerprint or report.get("package") != "io.genoryn.wallet" or report.get("version_code") != code:
            raise ValueError("Android signing identity evidence does not match")
    apk_hash = digest(android / f"genoryn-krypton-{version}-android.apk")
    if apk_hash != android_report["apk_sha256"] or apk_hash != digest(android / "genoryn-krypton-android.apk"):
        raise ValueError("Android APK or stable alias differs from verified signing evidence")
    if digest(play / f"genoryn-krypton-{version}-play.aab") != play_report["bundle_sha256"]:
        raise ValueError("Play AAB differs from verified signing evidence")
    print("Public baseline signatures, portable engine preservation and Android signing evidence verified.")
    print("Linux DEB uses the exact-commit CI packaging evidence; retain the authenticated Actions artifact provenance.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", required=True)
    for platform in ("windows", "linux", "android", "play"):
        parser.add_argument(f"--{platform}-out", type=Path, required=True)
    args = parser.parse_args()
    check_inputs(args.version, args.windows_out, args.linux_out, args.android_out, args.play_out)
