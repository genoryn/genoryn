"""Local safety checks; never contacts or modifies the deployment server."""
import copy
import io
import json
from pathlib import Path
import tarfile
import tempfile
import unittest
from unittest.mock import patch
import targeted as deploy


class DeploymentSafety(unittest.TestCase):
    def manifest(self, kind="talks"):
        names = {"Cargo.toml", "Cargo.lock", "src/main.rs", "static/pow.js", *deploy.EMOJI} if kind == "talks" else set(deploy.HTTP_FILES["site"].values())
        files = {name: deploy.digest(name.encode()) for name in names}
        return {"schema": 1, "kind": kind, "id": "20261214T000000Z-1234567890", "baseline": "a" * 40,
                "expected_node": {"pid": 100, "sha256": "b" * 64}, "files": files,
                "immutable": {n: h for n, h in files.items() if n not in deploy.EMOJI} if kind == "talks" else {},
                "http": {url: files[name] for url, name in deploy.HTTP_FILES[kind].items()}}

    def archive(self, path, manifest, override=None, extra=None):
        entries = {"deployment.json": json.dumps(manifest).encode(), **{"payload/" + n: n.encode() for n in manifest["files"]}}
        entries.update(override or {})
        with tarfile.open(path, "w:gz") as tar:
            for name, data in entries.items():
                item = tarfile.TarInfo(name)
                item.size = len(data)
                tar.addfile(item, io.BytesIO(data))
            if extra:
                tar.addfile(extra)

    def test_only_exact_reactions_transition_is_allowed(self):
        files = {"Cargo.toml": "pinned", **{n: new for n, (_, new) in deploy.TALKS_REACTIONS.items()}}
        reference = deploy.reference_hashes(files)
        self.assertEqual(reference["Cargo.toml"], "pinned")
        for name, (old, new) in deploy.TALKS_REACTIONS.items():
            self.assertEqual(reference[name], old)
            self.assertEqual(files[name], new)
            with self.assertRaises(RuntimeError):
                deploy.reference_hashes({**files, name: "changed"})
        self.assertEqual(deploy.reference_hashes({"src/chat.rs": "different"}), {"src/chat.rs": "different"})

    def test_reviewed_maintenance_is_atomic_and_preserves_all_other_pins(self):
        pins = {**deploy.TALKS_REACTIONS, **deploy.TALKS_MAINTENANCE}
        files = {"static/pow.js": "same", **{n: new for n, (_, new) in pins.items()}}
        expected = {"static/pow.js": "same", **{n: old for n, (old, _) in pins.items()}}
        self.assertEqual(deploy.reference_hashes(files), expected)
        for name in pins:
            with self.assertRaises(RuntimeError):
                deploy.reference_hashes({**files, name: "different"})

    def test_every_unchanged_talks_file_is_required(self):
        manifest = self.manifest()
        deploy.validate_manifest(manifest)
        del manifest["immutable"]["src/main.rs"]
        with self.assertRaises(RuntimeError):
            deploy.validate_manifest(manifest)

    def test_health_paths_and_hashes_are_fixed(self):
        for kind in ("site", "talks"):
            manifest = self.manifest(kind)
            manifest["http"]["/v1/info"] = "0" * 64
            with self.assertRaises(RuntimeError):
                deploy.validate_manifest(manifest)
            manifest = self.manifest(kind)
            manifest["http"][next(iter(manifest["http"]))] = "0" * 64
            with self.assertRaises(RuntimeError):
                deploy.validate_manifest(manifest)

    def test_archive_traversal_and_links_are_rejected(self):
        with tempfile.TemporaryDirectory() as temp:
            archive = Path(temp) / "bundle.tar.gz"
            for name, kind in (("../escaped", tarfile.REGTYPE), ("payload/linked", tarfile.SYMTYPE)):
                extra = tarfile.TarInfo(name)
                extra.type = kind
                extra.linkname = "/etc/passwd"
                self.archive(archive, self.manifest(), extra=extra)
                with self.assertRaises(RuntimeError):
                    deploy.read_manifest(archive)

    def test_tampered_payload_cannot_pass_extraction(self):
        with tempfile.TemporaryDirectory() as temp:
            archive = Path(temp) / "bundle.tar.gz"
            manifest = self.manifest()
            self.archive(archive, manifest, {"payload/static/talks.js": b"different bytes"})
            parsed = deploy.read_manifest(archive)
            with self.assertRaises(RuntimeError):
                deploy.extract(archive, Path(temp) / "staged", parsed)

    def test_extraction_refuses_existing_destination(self):
        with tempfile.TemporaryDirectory() as temp:
            archive = Path(temp) / "bundle.tar.gz"
            manifest = self.manifest()
            self.archive(archive, manifest)
            stage = Path(temp) / "existing"
            stage.mkdir()
            sentinel = stage / "keep"
            sentinel.write_text("untouched")
            with self.assertRaises(FileExistsError):
                deploy.extract(archive, stage, manifest)
            self.assertEqual(sentinel.read_text(), "untouched")

    def test_website_failed_health_restores_original_directory(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            site = root / "website"
            site.mkdir()
            (site / "index.html").write_text("old website")
            archive = root / "bundle.tar.gz"
            manifest = self.manifest("site")
            self.archive(archive, manifest)
            def exchange(left, right):
                hold = root / "exchange-hold"
                left.rename(hold)
                right.rename(left)
                hold.rename(right)
            with patch.object(deploy, "SITE", site), patch.object(deploy, "exchange", exchange), patch.object(deploy, "node_unchanged"), patch.object(deploy, "http", return_value=b"old website"), patch.object(deploy, "healthy", side_effect=[RuntimeError("failed new health"), None]):
                with self.assertRaisesRegex(RuntimeError, "failed new health"):
                    deploy.apply_site(archive, manifest, {})
            self.assertEqual((site / "index.html").read_text(), "old website")
            self.assertTrue((root / ("website.failed-" + manifest["id"]) / "index.html").is_file())


if __name__ == "__main__":
    unittest.main()
