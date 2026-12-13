import io
import importlib.util
import json
from pathlib import Path
import tarfile
import tempfile
import unittest
import zipfile

spec = importlib.util.spec_from_file_location("verify_final_inputs", Path(__file__).with_name("verify_final_inputs.py"))
verify = importlib.util.module_from_spec(spec)
spec.loader.exec_module(verify)


class FinalInputTests(unittest.TestCase):
    def test_portable_archives_compare_actual_binary_bytes(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            zip_path, tar_path = root / "windows.zip", root / "linux.tar.gz"
            with zipfile.ZipFile(zip_path, "w") as archive:
                archive.writestr("genoryn-krypton-1.0.72/kryptond", b"unchanged node")
            with tarfile.open(tar_path, "w:gz") as archive:
                member = tarfile.TarInfo("genoryn-krypton-1.0.72/kryptond")
                member.size = len(b"unchanged node")
                archive.addfile(member, io.BytesIO(b"unchanged node"))
            self.assertEqual(verify.archive_hashes(zip_path, "1.0.72"), verify.archive_hashes(tar_path, "1.0.72"))
            with self.assertRaises(ValueError):
                verify.archive_hashes(zip_path, "1.0.73")

    def test_typed_tar_link_cannot_be_used_as_preserved_binary(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "invalid.tar.gz"
            with tarfile.open(path, "w:gz") as archive:
                member = tarfile.TarInfo("genoryn-krypton-1.0.72/kryptond")
                member.type = tarfile.SYMTYPE
                member.linkname = "other-node"
                archive.addfile(member)
            with self.assertRaises(ValueError):
                verify.archive_hashes(path, "1.0.72")

    def test_report_from_another_release_is_rejected(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "signing-report.json").write_text(json.dumps({"version": "1.0.71"}))
            with self.assertRaises(ValueError):
                verify.read_report(root / "out", "signing-report.json", "1.0.72")


if __name__ == "__main__":
    unittest.main()
