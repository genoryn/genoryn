"""Offline regression tests, also run in the Android and Linux packaging jobs."""
import hashlib
import unittest
from unittest.mock import patch

import verify_hiveos as hive


class HiveLinksTest(unittest.TestCase):
    def test_guides_are_independent_of_wallet_version(self):
        with patch.object(hive.seo, "VERSION", "1.0.999"):
            base, name = hive.check_links()
        self.assertIn(f"/v{hive.build.HIVEOS_VERSION}/", base)
        self.assertEqual(name, f"genoryn-{hive.build.HIVEOS_VERSION}.tar.gz")

    def test_reject_latest_alias(self):
        with patch.object(hive.build, "HIVEOS_PACKAGE", "https://github.com/genoryn/genoryn/releases/latest/download/genoryn-1.0.71.tar.gz"):
            with self.assertRaisesRegex(ValueError, "versioned"):
                hive.check_links()

    def test_tampered_or_missing_archive_fails(self):
        name = "genoryn-1.0.71.tar.gz"
        digest = hashlib.sha256(b"expected").hexdigest()
        downloads = hive.PublicDownloads()
        with patch.object(hive, "check_links", return_value=("https://example.invalid/", name)), \
                patch("package_wallet.subprocess.run") as verify, \
                patch.object(downloads, "get") as fetch:
            for file in (name, "other.tar.gz"):
                fetch.side_effect = [f"{digest}  {file}\n".encode(), b"test-signature", b"unexpected"]
                with self.assertRaisesRegex(ValueError, "missing or has an invalid checksum"):
                    hive.check_package(downloads, "test-verifier")
            self.assertEqual(verify.call_count, 2)
