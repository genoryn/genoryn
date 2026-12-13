#!/usr/bin/env python3
"""Validate a release APK without accessing keys or wallet data."""
import argparse
from pathlib import Path
import re
import struct
import subprocess
import zipfile

ABI_MACHINES = {"arm64-v8a": 183, "x86_64": 62}


def check_elf(data: bytes, machine: int) -> None:
    if len(data) < 64 or data[:6] != b"\x7fELF\x02\x01":
        raise ValueError("Expected a little-endian ELF64 Android library")
    if struct.unpack_from("<H", data, 18)[0] != machine:
        raise ValueError("Native library architecture does not match its ABI")
    phoff = struct.unpack_from("<Q", data, 32)[0]
    phsize, phcount = struct.unpack_from("<HH", data, 54)
    if phsize < 56 or phcount == 0 or phoff + phsize * phcount > len(data):
        raise ValueError("Invalid native ELF program header table")
    loads = 0
    for index in range(phcount):
        offset = phoff + index * phsize
        if struct.unpack_from("<I", data, offset)[0] == 1:
            loads += 1
            align = struct.unpack_from("<Q", data, offset + 48)[0]
            file_offset, virtual_address = struct.unpack_from("<QQ", data, offset + 8)
            if align < 16384 or align & (align - 1) or file_offset % 16384 != virtual_address % 16384:
                raise ValueError("Native ELF load segments are not compatible with 16 KiB pages")
    if not loads:
        raise ValueError("Native ELF library has no load segments")


def check_apk(apk: Path, aapt: Path, version: str, version_code: int) -> None:
    result = subprocess.run([str(aapt), "dump", "badging", str(apk)], check=True,
                            capture_output=True, text=True, encoding="utf-8")
    badging = result.stdout
    package = re.search(r"(?m)^package: name='([^']+)' versionCode='([^']+)' versionName='([^']+)'", badging)
    if not package or package.groups() != ("io.genoryn.wallet", str(version_code), version):
        raise ValueError("APK package identity or version does not match the workspace release")
    if re.search(r"(?m)^application-debuggable", badging):
        raise ValueError("Refusing to sign a debuggable APK")
    if not re.search(r"(?m)^sdkVersion:'28'$", badging):
        raise ValueError("Expected Android minimum SDK 28")
    with zipfile.ZipFile(apk) as archive:
        names = archive.namelist()
        if len(names) != len(set(names)):
            raise ValueError("Duplicate APK entries")
        native = [name for name in names if name.startswith("lib/") and name.endswith(".so")]
        abis = {name.split("/")[1] for name in native}
        if abis != set(ABI_MACHINES):
            raise ValueError("Release must contain exactly arm64-v8a and x86_64 native libraries")
        for abi in ABI_MACHINES:
            if f"lib/{abi}/libkrypton_android.so" not in native:
                raise ValueError(f"Missing real native wallet bridge: {abi}")
        for name in native:
            if archive.getinfo(name).compress_type != zipfile.ZIP_STORED:
                raise ValueError("Native libraries must be uncompressed for page-aligned loading")
            check_elf(archive.read(name), ABI_MACHINES[name.split("/")[1]])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("apk", type=Path)
    parser.add_argument("--aapt", type=Path, required=True)
    parser.add_argument("--version", required=True)
    parser.add_argument("--version-code", type=int, required=True)
    args = parser.parse_args()
    check_apk(args.apk, args.aapt, args.version, args.version_code)
    print("Release APK identity, non-debug manifest, both ABIs and 16 KiB ELF alignment verified.")
