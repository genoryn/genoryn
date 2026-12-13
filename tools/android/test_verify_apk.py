import importlib.util
from pathlib import Path
import struct
import subprocess
import tempfile
import unittest
from unittest.mock import patch
import zipfile

spec = importlib.util.spec_from_file_location("verify_apk", Path(__file__).with_name("verify_apk.py"))
verify = importlib.util.module_from_spec(spec)
spec.loader.exec_module(verify)
BADGING = "package: name='io.genoryn.wallet' versionCode='1000072' versionName='1.0.72'\nsdkVersion:'28'\n"


def elf(machine, alignment=16384):
    data = bytearray(120)
    data[:6] = b"\x7fELF\x02\x01"
    struct.pack_into("<H", data, 18, machine)
    struct.pack_into("<Q", data, 32, 64)
    struct.pack_into("<HH", data, 54, 56, 1)
    struct.pack_into("<I", data, 64, 1)
    struct.pack_into("<Q", data, 64 + 48, alignment)
    return bytes(data)


class ApkSafetyTests(unittest.TestCase):
    def test_reject_debug_and_wrong_identity_before_native_validation(self):
        for badging in (BADGING + "application-debuggable\n",
                        BADGING.replace("io.genoryn.wallet", "io.genoryn.wallet.debug"),
                        BADGING.replace("versionName='1.0.72'", "versionName='1.0.71'"),
                        BADGING.replace("versionCode='1000072'", "versionCode='1000071'")):
            result = subprocess.CompletedProcess([], 0, stdout=badging)
            with patch.object(verify.subprocess, "run", return_value=result), self.assertRaises(ValueError):
                verify.check_apk(Path("not-opened.apk"), Path("aapt"), "1.0.72", 1000072)

    def test_reject_wrong_machine_and_4k_native_alignment(self):
        for data in (elf(62), elf(183, 4096)):
            with self.assertRaises(ValueError):
                verify.check_elf(data, 183)
        verify.check_elf(elf(183), 183)

    def test_release_requires_both_real_uncompressed_abis(self):
        result = subprocess.CompletedProcess([], 0, stdout=BADGING)
        with tempfile.TemporaryDirectory() as temp:
            for index, (abis, compression, valid) in enumerate([
                (verify.ABI_MACHINES, zipfile.ZIP_STORED, True),
                ({"arm64-v8a": 183}, zipfile.ZIP_STORED, False),
                (verify.ABI_MACHINES, zipfile.ZIP_DEFLATED, False),
            ]):
                apk = Path(temp) / f"test-{index}.apk"
                with zipfile.ZipFile(apk, "w", compression=compression) as archive:
                    for abi, machine in abis.items():
                        archive.writestr(f"lib/{abi}/libkrypton_android.so", elf(machine))
                with patch.object(verify.subprocess, "run", return_value=result):
                    if valid:
                        verify.check_apk(apk, Path("aapt"), "1.0.72", 1000072)
                    else:
                        with self.assertRaises(ValueError):
                            verify.check_apk(apk, Path("aapt"), "1.0.72", 1000072)


if __name__ == "__main__":
    unittest.main()
