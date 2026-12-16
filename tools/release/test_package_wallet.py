"""Security boundaries for application-only packaging (no private keys needed)."""
import importlib.util
from contextlib import redirect_stdout
import hashlib
import io
import json
from pathlib import Path
import stat
import subprocess
import tarfile
import tempfile
import unittest
from unittest.mock import patch
import zipfile

spec = importlib.util.spec_from_file_location("package_wallet", Path(__file__).with_name("package_wallet.py"))
pack = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pack)


class PackageSafetyTests(unittest.TestCase):
    def test_isolated_build_uses_selected_wallet_and_preserves_existing_stage(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "Cargo.toml").write_text('[workspace.package]\nversion = "1.0.72"\n')
            manifest = root / "apps/krypton-wallet/bundled-node.txt"
            manifest.parent.mkdir(parents=True)
            node_hash = hashlib.sha256(b"kryptond").hexdigest()
            manifest.write_text(f"1.0.70\n{node_hash}  kryptond.exe\n{'a' * 64}  kryptond\n")
            baseline = root / "previous"
            baseline.mkdir()
            name = "genoryn-krypton-1.0.71-windows-x64-portable.zip"
            with zipfile.ZipFile(baseline / name, "x") as archive:
                for engine in pack.ENGINES:
                    archive.writestr(f"genoryn-krypton-1.0.71/{engine}.exe", engine.encode())
                archive.writestr("genoryn-krypton-1.0.71/krypton-wallet.exe", b"old wallet")
                archive.writestr("genoryn-krypton-1.0.71/README.txt", "Genoryn Krypton 1.0.71")
            wallet = root / "target/cargo-wallet-package/release/krypton-wallet.exe"
            wallet.parent.mkdir(parents=True)
            wallet.write_bytes(b"selected current wallet")
            default_wallet = root / "target/release/krypton-wallet.exe"
            default_wallet.parent.mkdir(parents=True)
            default_wallet.write_bytes(b"unrelated old build")
            with patch.object(pack, "ROOT", root), patch.object(pack, "verified_assets", return_value={}), \
                    redirect_stdout(io.StringIO()):
                stage = pack.package("windows", baseline, Path("verifier"), "1.0.71", "1.0.72", wallet)
                report = json.loads((stage / "preserved-binaries.json").read_text())
                self.assertEqual(report["baseline_version"], "1.0.71")
                self.assertEqual(report["bundled_node_version"], "1.0.70")
                with zipfile.ZipFile(stage / "payload.zip") as archive:
                    self.assertEqual(archive.read("krypton-wallet.exe"), wallet.read_bytes())
                    self.assertEqual(archive.read("kryptond.exe"), b"kryptond")
                first = pack.inventory(stage)
                with self.assertRaises(FileExistsError):
                    pack.package("windows", baseline, Path("verifier"), "1.0.71", "1.0.72", wallet)
                self.assertEqual(pack.inventory(stage), first)

    def test_node_version_is_bound_to_the_release_binary_for_each_platform(self):
        with tempfile.TemporaryDirectory() as temp, patch.object(pack, "ROOT", Path(temp)):
            manifest = pack.ROOT / "apps/krypton-wallet/bundled-node.txt"
            manifest.parent.mkdir(parents=True)
            manifest.write_text(f"1.2.3\n{'a' * 64}  kryptond\n{'b' * 64}  kryptond.exe\n")
            self.assertEqual(pack.bundled_node_version("kryptond", "a" * 64), "1.2.3")
            self.assertEqual(pack.bundled_node_version("kryptond.exe", "b" * 64), "1.2.3")
            with self.assertRaisesRegex(ValueError, "bundled-node"):
                pack.bundled_node_version("kryptond.exe", "a" * 64)
            manifest.write_text(f"1.2.3\n{'a' * 64}  kryptond\n")
            with self.assertRaisesRegex(ValueError, "bundled-node"):
                pack.bundled_node_version("kryptond", "a" * 64)

    def test_traversal_and_absolute_archive_paths_are_rejected(self):
        for name in ("../escape", "/tmp/escape", "C:/escape", "a/../../escape", "a\\..\\escape"):
            with self.subTest(name=name), self.assertRaises(ValueError):
                pack.safe_name(name)

    def test_archive_links_cannot_write_outside_stage(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            tar = root / "unsafe.tar"
            with tarfile.open(tar, "w") as archive:
                member = tarfile.TarInfo("outside")
                member.type = tarfile.SYMTYPE
                member.linkname = "../outside"
                archive.addfile(member)
            with self.assertRaises(ValueError):
                pack.extract_tar(tar, root / "tar-stage")
            zip_path = root / "unsafe.zip"
            with zipfile.ZipFile(zip_path, "w") as archive:
                member = zipfile.ZipInfo("outside")
                member.create_system = 3
                member.external_attr = (stat.S_IFLNK | 0o777) << 16
                archive.writestr(member, "../outside")
            with self.assertRaises(ValueError):
                pack.extract_zip(zip_path, root / "zip-stage")

    def test_changed_added_and_removed_engine_files_fail(self):
        before = {"kryptond": "node-hash", "krypton-wallet": "old-wallet"}
        self.assertEqual(pack.unchanged(before, {**before, "krypton-wallet": "new-wallet"},
                                        {"krypton-wallet"}), {"kryptond": "node-hash"})
        for after in ({**before, "kryptond": "other"}, {"krypton-wallet": "old-wallet"},
                      {**before, "extra-engine": "other"}):
            with self.assertRaises(ValueError):
                pack.unchanged(before, after, {"krypton-wallet"})

    def test_duplicate_or_path_manifest_entries_fail(self):
        valid = "a" * 64 + "  app.zip\n"
        self.assertEqual(pack.manifest_entries(valid)["app.zip"], "a" * 64)
        for data in (valid + valid, "a" * 64 + "  ../app.zip\n", "a" * 64 + " app.zip\n", ""):
            with self.assertRaises(ValueError):
                pack.manifest_entries(data)

    def test_invalid_signature_fails_before_manifest_is_read(self):
        with tempfile.TemporaryDirectory() as temp:
            with patch.object(pack.subprocess, "run", side_effect=subprocess.CalledProcessError(1, "verify")):
                with self.assertRaises(subprocess.CalledProcessError):
                    pack.verified_assets(Path(temp), Path("verifier"), ["app.zip"])

    def test_authenticated_manifest_does_not_allow_modified_asset(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "app.zip").write_bytes(b"modified asset")
            (root / "SHA256SUMS").write_text("0" * 64 + "  app.zip\n")
            with patch.object(pack.subprocess, "run"):
                with self.assertRaises(ValueError):
                    pack.verified_assets(root, Path("verifier"), ["app.zip"])

    def test_tar_roundtrip_preserves_binary_and_executable_permission(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            data = b"\x00node bytes\xff"
            archive_path = root / "baseline.tar"
            with tarfile.open(archive_path, "w") as archive:
                member = tarfile.TarInfo("payload/kryptond")
                member.size = len(data)
                member.mode = 0o755
                archive.addfile(member, io.BytesIO(data))
            pack.extract_tar(archive_path, root / "stage")
            self.assertEqual((root / "stage/payload/kryptond").read_bytes(), data)


if __name__ == "__main__":
    unittest.main()
