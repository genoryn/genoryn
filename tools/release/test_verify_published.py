"""Offline checks for the primary release and independently signed Mac packages."""
import hashlib
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import verify_published as verify


VERSION = "1.0.81"
COMMIT = "1" * 40
PRIMARY = verify.expected_payloads(VERSION) | verify.MANIFEST_FILES
MAC = verify.mac_payloads(VERSION) | verify.MAC_METADATA


def metadata(names):
    return {
        "id": 1, "tag_name": "v" + VERSION, "target_commitish": COMMIT,
        "published_at": "2026-12-17T00:00:00Z", "body": "\n".join(sorted(PRIMARY)),
        "assets": [
            {"id": i, "name": name, "size": 42,
             "url": f"{verify.API}/releases/assets/{i}",
             "browser_download_url": f"{verify.DOWNLOADS}v{VERSION}/{name}"}
            for i, name in enumerate(sorted(names), 1)
        ],
    }


class PublishedAssetsTest(unittest.TestCase):
    def test_primary_unchanged_or_complete_mac_set(self):
        for names, size in ((PRIMARY, 12), (PRIMARY | MAC, 17)):
            release = metadata(names)
            assets = verify.validate_release(release, release, VERSION, COMMIT)
            self.assertEqual(len(assets), size)
            self.assertEqual(set(assets), names)

    def test_incomplete_unknown_or_duplicate_files(self):
        all_names = PRIMARY | MAC
        invalid = [all_names - {name} for name in all_names]
        invalid.extend([MAC, all_names | {"other.zip"}, PRIMARY | verify.mac_payloads("1.0.79"),
                        [*all_names, "SHA256SUMS-macOS"], [*all_names, "MACOS-RELEASE-KEY.PUB"]])
        for names in invalid:
            with self.subTest(names=names), self.assertRaises(ValueError):
                release = metadata(names)
                verify.validate_release(release, release, VERSION, COMMIT)

    def test_duplicate_id_oversize_and_missing_primary_notes(self):
        for change in ("id", "size", "body"):
            release = metadata(PRIMARY | MAC)
            asset = next(a for a in release["assets"] if a["name"] == "SHA256SUMS-macOS")
            if change == "body":
                release["body"] = ""
            else:
                asset[change] = 1 if change == "id" else 4097
            with self.subTest(change=change), self.assertRaises(ValueError):
                verify.validate_release(release, release, VERSION, COMMIT)


class MacChecksTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.key = self.root / verify.MAC_KEY.name
        self.key.write_bytes(verify.MAC_KEY.read_bytes())
        self.manifest = self.root / "SHA256SUMS-macOS"
        self.sig = self.root / "SHA256SUMS-macOS.sig"
        self.sig.write_bytes(b"mock")
        self.files = sorted(verify.mac_payloads(VERSION))
        lines = []
        for name in self.files:
            data = name.encode()
            (self.root / name).write_bytes(data)
            lines.append(f"{hashlib.sha256(data).hexdigest()}  {name}\n")
        self.manifest.write_bytes("".join(lines).encode())
        mock = patch.object(verify.subprocess, "run")
        self.run_verifier = mock.start()
        self.addCleanup(mock.stop)
        self.run_verifier.return_value.returncode = 0
        self.run_verifier.return_value.stdout = "OK: valid ML-DSA-87 + SLH-DSA-SHAKE-256s signature\n"

    def test_use_pinned_key_and_both_payloads(self):
        verify.verify_macos(self.root, VERSION)
        self.run_verifier.assert_called_once_with(
            [str(verify.VERIFIER), "verify", str(verify.MAC_KEY), str(self.manifest), str(self.sig)],
            capture_output=True, text=True, timeout=60)
        for name in self.files:
            file = self.root / name
            original = file.read_bytes()
            file.write_bytes(b"modified")
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, "checksum mismatch"):
                verify.verify_macos(self.root, VERSION)
            file.write_bytes(original)

    def test_key_bytes_and_decoded_fingerprint_are_both_required(self):
        self.key.write_bytes(self.key.read_bytes() + b"\n")
        with self.assertRaisesRegex(ValueError, "trusted key"):
            verify.verify_macos(self.root, VERSION)
        self.key.write_bytes(b"aa\n")
        with patch.object(verify, "MAC_KEY", self.key), self.assertRaisesRegex(ValueError, "fingerprint"):
            verify.verify_macos(self.root, VERSION)
        self.run_verifier.assert_not_called()

    def test_invalid_signature_stops_before_parsing(self):
        self.manifest.write_bytes(b"not a manifest")
        self.run_verifier.return_value.returncode = 1
        with self.assertRaisesRegex(ValueError, "signature"):
            verify.verify_macos(self.root, VERSION)

    def test_manifest_must_name_exact_mac_pair(self):
        a, b = self.manifest.read_bytes().splitlines(keepends=True)
        for invalid in (a, a + b + b, a + b + a.replace(self.files[0].encode(), b"other.zip"),
                        a + b.replace(VERSION.encode(), b"1.0.79")):
            self.manifest.write_bytes(invalid)
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                verify.verify_macos(self.root, VERSION)
