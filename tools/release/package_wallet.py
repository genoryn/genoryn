#!/usr/bin/env python3
"""Stage an application-only release from authenticated, unchanged engine binaries.

No signing, publishing, installation, service operations, or private-key access.
All output is new, under target/release-VERSION/PLATFORM; existing output is refused.
"""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path, PurePosixPath
import re
import shutil
import stat
import subprocess
import tarfile
import tomllib
import zipfile

ROOT = Path(__file__).resolve().parents[2]
ENGINES = ("kryptond", "krypton-miner", "krypton-wallet-cli")


def version_tuple(value: str) -> tuple[int, ...]:
    if not re.fullmatch(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)", value):
        raise ValueError("Expected a plain x.y.z release version")
    return tuple(map(int, value.split(".")))


def digest(path: Path) -> str:
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def manifest_entries(data: str) -> dict[str, str]:
    entries = {}
    for line in data.splitlines():
        match = re.fullmatch(r"([0-9a-f]{64})  ([A-Za-z0-9][A-Za-z0-9._-]*)", line)
        if not match or match[2] in entries:
            raise ValueError("Invalid or duplicate checksum manifest entry")
        entries[match[2]] = match[1]
    if not entries:
        raise ValueError("Empty checksum manifest")
    return entries


def bundled_node_version(filename: str, checksum: str) -> str:
    """Check the node contents, since a newer baseline archive can reuse an older node."""
    manifest = ROOT / "apps/krypton-wallet/bundled-node.txt"
    version, _, hashes = manifest.read_text(encoding="ascii").partition("\n")
    version_tuple(version)
    expected = manifest_entries(hashes)
    if set(expected) != {"kryptond", "kryptond.exe"} or expected.get(filename) != checksum:
        raise ValueError("The authenticated node does not match the wallet's bundled-node.txt")
    return version


def verified_assets(baseline: Path, verifier: Path, names: list[str]) -> dict[str, str]:
    # Verify exact manifest bytes BEFORE trusting its asset hashes. Never use a key
    # from the download: trust only the key in this reviewed source checkout.
    subprocess.run([str(verifier), "verify", str(ROOT / "docs/release-key.pub"),
                    str(baseline / "SHA256SUMS"), str(baseline / "SHA256SUMS.sig")], check=True)
    entries = manifest_entries((baseline / "SHA256SUMS").read_text(encoding="ascii"))
    verified = {}
    for name in names:
        if name not in entries or digest(baseline / name) != entries[name]:
            raise ValueError(f"Baseline asset is missing or has an invalid checksum: {name}")
        verified[name] = entries[name]
    return verified


def safe_name(name: str) -> PurePosixPath:
    if "\\" in name or "\x00" in name or ":" in name:
        raise ValueError(f"Unsafe archive name: {name!r}")
    path = PurePosixPath(name)
    if path.is_absolute() or any(part == ".." for part in path.parts) or not path.parts:
        raise ValueError(f"Unsafe archive name: {name!r}")
    return path


def extract_zip(archive: Path, destination: Path) -> None:
    seen = set()
    with zipfile.ZipFile(archive) as source:
        for member in source.infolist():
            relative = safe_name(member.filename)
            key = relative.as_posix().casefold()
            if key in seen:
                raise ValueError("Duplicate archive entry")
            seen.add(key)
            mode = member.external_attr >> 16
            if stat.S_ISLNK(mode):
                raise ValueError("Archive links are not permitted")
            target = destination / relative
            if member.is_dir():
                target.mkdir(parents=True, exist_ok=True)
            else:
                target.parent.mkdir(parents=True, exist_ok=True)
                with source.open(member) as reader, target.open("xb") as writer:
                    shutil.copyfileobj(reader, writer)


def extract_tar(archive: Path, destination: Path) -> None:
    seen = set()
    with tarfile.open(archive) as source:
        for member in source:
            # Debian archives conventionally contain a harmless root ./ entry.
            if member.isdir() and member.name in (".", "./"):
                continue
            relative = safe_name(member.name)
            key = relative.as_posix()
            if key in seen or not (member.isdir() or member.isfile()):
                raise ValueError("Duplicate entry, link, or special file in archive")
            seen.add(key)
            target = destination / relative
            if member.isdir():
                target.mkdir(parents=True, exist_ok=True)
            else:
                target.parent.mkdir(parents=True, exist_ok=True)
                with source.extractfile(member) as reader, target.open("xb") as writer:
                    shutil.copyfileobj(reader, writer)
                target.chmod(member.mode & 0o777)


def inventory(directory: Path) -> dict[str, str]:
    return {path.relative_to(directory).as_posix(): digest(path)
            for path in sorted(directory.rglob("*")) if path.is_file()}


def unchanged(before: dict[str, str], after: dict[str, str], allowed: set[str]) -> dict[str, str]:
    preserved = {name: value for name, value in before.items() if name not in allowed}
    actual = {name: value for name, value in after.items() if name not in allowed}
    if preserved != actual:
        raise ValueError("An application-only package changed a protected baseline file")
    return preserved


def write_zip(directory: Path, output: Path, prefix: str = "") -> None:
    with zipfile.ZipFile(output, "x", zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
        for path in sorted(directory.rglob("*")):
            if path.is_file():
                archive.write(path, prefix + path.relative_to(directory).as_posix())


def command_tar(command: list[str], output: Path) -> None:
    with output.open("xb") as stream:
        subprocess.run(command, stdout=stream, check=True)


def package(platform: str, baseline: Path, verifier: Path, previous: str, version: str,
            wallet: Path | None = None) -> Path:
    if version_tuple(version) <= version_tuple(previous):
        raise ValueError("New version must be newer than the authenticated baseline")
    workspace_version = tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]["package"]["version"]
    if workspace_version != version:
        raise ValueError("Release version must equal the workspace version")
    suffix = ".exe" if platform == "windows" else ""
    wallet = wallet or ROOT / "target/release" / ("krypton-wallet" + suffix)
    if wallet.name != "krypton-wallet" + suffix:
        raise ValueError("Expected the platform's current release wallet binary")
    if not wallet.is_file() or wallet.stat().st_size == 0:
        raise ValueError("Build the current release wallet before packaging")
    archive_name = (f"genoryn-krypton-{previous}-windows-x64-portable.zip" if platform == "windows"
                    else f"genoryn-krypton-{previous}-linux-x64.tar.gz")
    names = [archive_name]
    if platform == "linux":
        names.append(f"genoryn-krypton_{previous}_amd64.deb")
    verified = verified_assets(baseline, verifier, names)
    destination = ROOT / "target" / f"release-{version}" / platform
    # No recursive deletes, replacements, or resumptions of partial release stages.
    destination.mkdir(parents=True, exist_ok=False)
    output = destination / "out"
    output.mkdir()
    extracted = destination / "baseline"
    extracted.mkdir()
    if platform == "windows":
        extract_zip(baseline / archive_name, extracted)
    else:
        extract_tar(baseline / archive_name, extracted)
    payload = extracted / f"genoryn-krypton-{previous}"
    if sorted(p.name for p in extracted.iterdir()) != [payload.name]:
        raise ValueError("Unexpected baseline archive root")
    before = inventory(payload)
    for engine in ENGINES:
        if engine + suffix not in before:
            raise ValueError(f"Baseline engine is missing: {engine}")
    node_version = bundled_node_version("kryptond" + suffix, before["kryptond" + suffix])
    shutil.copy2(wallet, payload / wallet.name)
    readme = "README.txt" if platform == "windows" else "README.md"
    if platform == "windows":
        text = (payload / readme).read_text(encoding="utf-8-sig")
        text = text.replace(f"Genoryn Krypton {previous}", f"Genoryn Krypton {version}", 1)
        text += f"\nApplication update: node, miner, CLI and Tor are unchanged from signed v{previous}.\n"
        (payload / readme).write_text(text, encoding="utf-8")
    else:
        shutil.copy2(ROOT / "README.md", payload / readme)
    preserved = unchanged(before, inventory(payload), {wallet.name, readme})
    report = {"version": version, "baseline_version": previous, "platform": platform,
              "bundled_node_version": node_version,
              "verified_assets": verified, "wallet_sha256": digest(wallet),
              "preserved_archive_files": preserved}
    if platform == "windows":
        write_zip(payload, destination / "payload.zip")
        write_zip(payload, output / f"genoryn-krypton-{version}-windows-x64-portable.zip",
                  f"genoryn-krypton-{version}/")
    else:
        with tarfile.open(output / f"genoryn-krypton-{version}-linux-x64.tar.gz", "x:gz") as archive:
            archive.add(payload, arcname=f"genoryn-krypton-{version}")
        deb = baseline / names[1]
        command_tar(["dpkg-deb", "--fsys-tarfile", str(deb)], destination / "deb-data.tar")
        command_tar(["dpkg-deb", "--ctrl-tarfile", str(deb)], destination / "deb-control.tar")
        deb_root = destination / "deb"
        deb_root.mkdir()
        extract_tar(destination / "deb-data.tar", deb_root)
        (deb_root / "DEBIAN").mkdir()
        extract_tar(destination / "deb-control.tar", deb_root / "DEBIAN")
        deb_before = inventory(deb_root)
        for engine in ENGINES:
            path = f"usr/bin/{engine}"
            if deb_before.get(path) != before[engine]:
                raise ValueError(f"Debian and portable baseline engines differ: {engine}")
        shutil.copy2(wallet, deb_root / "usr/bin/krypton-wallet")
        control = deb_root / "DEBIAN/control"
        control_text = control.read_text()
        control_version = re.search(r"(?m)^Version: (.+)$", control_text)
        if not control_version or control_version.group(1) != previous:
            raise ValueError("Unexpected baseline Debian version")
        control.write_text(re.sub(r"(?m)^Version: .+$", f"Version: {version}", control_text))
        report["preserved_debian_files"] = unchanged(deb_before, inventory(deb_root),
                                                    {"usr/bin/krypton-wallet", "DEBIAN/control"})
        subprocess.run(["dpkg-deb", "--build", "--root-owner-group", str(deb_root),
                        str(output / f"genoryn-krypton_{version}_amd64.deb")], check=True)
    # Evidence stays separate from public assets; the offline signer handles final sums.
    (destination / "preserved-binaries.json").write_text(json.dumps(report, indent=2) + "\n")
    print(f"Prepared application-only artifacts: {output}")
    print(f"Verified {len(preserved)} unchanged baseline files; no installed application or service was touched.")
    return destination


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--platform", choices=["windows", "linux"], required=True)
    parser.add_argument("--baseline-dir", type=Path, required=True)
    parser.add_argument("--verifier", type=Path, required=True)
    parser.add_argument("--wallet", type=Path, help="Current wallet from an isolated Cargo target directory")
    parser.add_argument("--baseline-version", default="1.0.71")
    parser.add_argument("--version", required=True)
    args = parser.parse_args()
    package(args.platform, args.baseline_dir.resolve(), args.verifier.resolve(),
            args.baseline_version, args.version, args.wallet.resolve() if args.wallet else None)


if __name__ == "__main__":
    main()
