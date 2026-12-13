#!/usr/bin/env python3
"""Inspect the built Play AAB: manifest identity, excluded sideloader and native ABIs.

The small protobuf reader follows AOSP tools/aapt2/Resources.proto XmlNode fields.
It does not sign, extract to disk, or access any credentials.
"""
import argparse
from pathlib import Path
import tomllib
import zipfile
from verify_apk import ABI_MACHINES, check_elf

ANDROID = "http://schemas.android.com/apk/res/android"
FORBIDDEN = (b"android.permission.REQUEST_INSTALL_PACKAGES", b"android.settings.MANAGE_UNKNOWN_APP_SOURCES",
             b"application/vnd.android.package-archive", b"https://api.github.com/repos/genoryn/genoryn/releases/latest")


def fields(data):
    result, offset = {}, 0

    def number():
        nonlocal offset
        value = 0
        for shift in range(0, 70, 7):
            if offset >= len(data):
                raise ValueError("Truncated manifest protobuf")
            byte = data[offset]
            offset += 1
            value |= (byte & 127) << shift
            if byte < 128:
                return value
        raise ValueError("Invalid manifest protobuf integer")

    while offset < len(data):
        tag = number()
        key, wire = tag >> 3, tag & 7
        if not key:
            raise ValueError("Invalid manifest protobuf field")
        if wire == 0:
            value = number()
        elif wire in (1, 2, 5):
            size = number() if wire == 2 else {1: 8, 5: 4}[wire]
            if size > len(data) - offset:
                raise ValueError("Truncated manifest protobuf bytes")
            value = data[offset:offset + size]
            offset += size
        else:
            raise ValueError("Unsupported manifest protobuf wire type")
        result.setdefault(key, []).append(value)
    return result


def one(message, number, default=None):
    values = message.get(number, [])
    if len(values) > 1:
        raise ValueError("Duplicate singular manifest field")
    return values[0] if values else default


def attribute(data):
    item = fields(data)
    key = (one(item, 1, b"").decode(), one(item, 2, b"").decode())
    raw = one(item, 3)
    if raw is not None:
        return key, raw.decode()
    compiled = fields(one(item, 6, b""))
    if 7 in compiled:
        primitive = fields(one(compiled, 7))
        if 8 in primitive:
            return key, "true" if one(primitive, 8) else "false"
        for kind in (6, 7):
            if kind in primitive:
                return key, str(one(primitive, kind))
    for kind in (2, 3):
        if kind in compiled:
            return key, one(fields(one(compiled, kind)), 1, b"").decode()
    return key, ""


def element(data, depth=0):
    if depth > 40:
        raise ValueError("Manifest nesting too deep")
    node = fields(data)
    if 1 not in node:
        return None
    value = fields(one(node, 1))
    attributes = [attribute(raw) for raw in value.get(4, [])]
    if len({key for key, _ in attributes}) != len(attributes):
        raise ValueError("Duplicate manifest attribute")
    return (one(value, 3, b"").decode(), dict(attributes),
            [child for raw in value.get(5, []) if (child := element(raw, depth + 1))])


def check_manifest(data, version, code):
    manifest = element(data)
    if not manifest or manifest[0] != "manifest":
        raise ValueError("Missing bundle manifest root")
    attrs = manifest[1]
    if (attrs.get(("", "package")), attrs.get((ANDROID, "versionName")), attrs.get((ANDROID, "versionCode"))) != ("io.genoryn.wallet", version, str(code)):
        raise ValueError("Play bundle identity/version does not match the workspace")
    children = manifest[2]
    sdk = [attrs for name, attrs, _ in children if name == "uses-sdk"]
    if len(sdk) != 1 or sdk[0].get((ANDROID, "minSdkVersion")) != "28" or sdk[0].get((ANDROID, "targetSdkVersion")) != "36":
        raise ValueError("Unexpected Play bundle Android SDK range")
    apps = [(attrs, descendants) for name, attrs, descendants in children if name == "application"]
    if len(apps) != 1 or apps[0][0].get((ANDROID, "debuggable"), "false") != "false":
        raise ValueError("Play bundle must not be debuggable")
    if apps[0][0].get((ANDROID, "allowBackup")) != "false" or apps[0][0].get((ANDROID, "usesCleartextTraffic")) != "false":
        raise ValueError("Play wallet backup/network manifest protection missing")
    if b"androidx.core.content.FileProvider" in data or any(marker in data for marker in FORBIDDEN):
        raise ValueError("Direct-distribution installer leaked into Play manifest")


def check_bundle(bundle, version, code):
    with zipfile.ZipFile(bundle) as archive:
        names = archive.namelist()
        if len(names) != len(set(names)):
            raise ValueError("Duplicate bundle entries")
        manifests = [name for name in names if name.endswith("/manifest/AndroidManifest.xml")]
        if manifests != ["base/manifest/AndroidManifest.xml"]:
            raise ValueError("Expected exactly one base module")
        check_manifest(archive.read(manifests[0]), version, code)
        if any(name.endswith("/file_paths.xml") for name in names):
            raise ValueError("Direct-distribution provider paths leaked into Play resources")
        dex = [name for name in names if name.startswith("base/dex/") and name.endswith(".dex")]
        if not dex:
            raise ValueError("Play bundle contains no application bytecode")
        for name in dex:
            if any(marker in archive.read(name) for marker in FORBIDDEN):
                raise ValueError("Direct-distribution downloader/installer leaked into Play bytecode")
        native = [name for name in names if name.startswith("base/lib/") and name.endswith(".so")]
        if {name.split("/")[2] for name in native} != set(ABI_MACHINES):
            raise ValueError("Play bundle must contain both supported native ABIs")
        for abi in ABI_MACHINES:
            if f"base/lib/{abi}/libkrypton_android.so" not in native:
                raise ValueError("Play bundle is missing the real native wallet bridge")
        for name in native:
            check_elf(archive.read(name), ABI_MACHINES[name.split("/")[2]])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path)
    args = parser.parse_args()
    root = Path(__file__).resolve().parents[2]
    version = tomllib.loads((root / "Cargo.toml").read_text())["workspace"]["package"]["version"]
    major, minor, patch = map(int, version.split("."))
    check_bundle(args.bundle, version, major * 1000000 + minor * 1000 + patch)
    print("Play bundle verified: identity, release manifest, both 16 KiB native ABIs, no direct updater.")
