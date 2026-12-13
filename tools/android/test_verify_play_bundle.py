import struct
import tempfile
from pathlib import Path
import unittest
import zipfile
from verify_play_bundle import ANDROID, check_bundle, check_manifest, fields


def integer(number):
    output = bytearray()
    while number >= 128:
        output.append((number & 127) | 128)
        number >>= 7
    return bytes(output + bytes([number]))


def field(number, value):
    if isinstance(value, int):
        return integer(number << 3) + integer(value)
    if isinstance(value, str):
        value = value.encode()
    return integer((number << 3) | 2) + integer(len(value)) + value


def attribute(name, value, namespace=ANDROID):
    raw = field(1, namespace) + field(2, name)
    if isinstance(value, bool):
        return raw + field(6, field(7, field(8, int(value))))
    if isinstance(value, int):
        return raw + field(6, field(7, field(6, value)))
    return raw + field(3, value)


def element(name, attrs=(), children=()):
    return field(1, field(3, name) + b"".join(field(4, attr) for attr in attrs)
                 + b"".join(field(5, child) for child in children))


def manifest(debug=False, permission=False):
    children = [element("uses-sdk", [attribute("minSdkVersion", 28), attribute("targetSdkVersion", 36)]),
                element("application", [attribute("debuggable", debug), attribute("allowBackup", False), attribute("usesCleartextTraffic", False)])]
    if permission:
        children.append(element("uses-permission", [attribute("name", "android.permission.REQUEST_INSTALL_PACKAGES")]))
    return element("manifest", [attribute("package", "io.genoryn.wallet", ""), attribute("versionName", "1.0.72"), attribute("versionCode", 1000072)], children)


def library(machine):
    data = bytearray(120)
    data[:6] = b"\x7fELF\x02\x01"
    struct.pack_into("<H", data, 18, machine)
    struct.pack_into("<Q", data, 32, 64)
    struct.pack_into("<HH", data, 54, 56, 1)
    struct.pack_into("<I", data, 64, 1)
    struct.pack_into("<Q", data, 112, 16384)
    return bytes(data)


class PlayBundleTests(unittest.TestCase):
    def test_binary_manifest_enforces_identity_and_no_sideload_permission(self):
        check_manifest(manifest(), "1.0.72", 1000072)
        for data, version, code in ((manifest(True), "1.0.72", 1000072),
                                    (manifest(permission=True), "1.0.72", 1000072),
                                    (manifest(), "1.0.73", 1000073)):
            with self.assertRaises(ValueError):
                check_manifest(data, version, code)

    def test_truncated_protobuf_is_rejected(self):
        for data in (b"\x0a\x7fabc", b"\x80" * 10, b"\0"):
            with self.assertRaises(ValueError):
                fields(data)

    def test_play_archive_rejects_embedded_direct_update_code(self):
        with tempfile.TemporaryDirectory() as temp:
            for direct in (False, True):
                path = Path(temp) / f"play-{direct}.aab"
                with zipfile.ZipFile(path, "w") as archive:
                    archive.writestr("base/manifest/AndroidManifest.xml", manifest())
                    archive.writestr("base/dex/classes.dex", b"classes" + (b"application/vnd.android.package-archive" if direct else b""))
                    for abi, machine in (("arm64-v8a", 183), ("x86_64", 62)):
                        archive.writestr(f"base/lib/{abi}/libkrypton_android.so", library(machine))
                if direct:
                    with self.assertRaises(ValueError):
                        check_bundle(path, "1.0.72", 1000072)
                else:
                    check_bundle(path, "1.0.72", 1000072)


if __name__ == "__main__":
    unittest.main()
