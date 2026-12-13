import importlib.util
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("github_session", Path(__file__).with_name("github_session.py"))
session = importlib.util.module_from_spec(spec)
spec.loader.exec_module(session)


class GithubSessionSafetyTests(unittest.TestCase):
    def test_external_and_traversal_api_routes_are_rejected(self):
        for path in ("https://example.org/x", "//example.org/x", "/repos/other/repo", "../repo", "git/%2e%2e/refs", "x\r\nY: z"):
            with self.subTest(path=path), self.assertRaises(ValueError):
                session.route(path)

    def test_ref_mutations_cannot_bypass_main_push_gate(self):
        with patch.object(session, "request") as request:
            with self.assertRaises(ValueError):
                session.execute("test-only-placeholder", {"action": "api", "method": "PATCH", "path": "git/refs/heads/main", "body": {"force": True, "sha": "a" * 40}})
            request.assert_not_called()

    def test_files_stay_in_target_and_secret_paths_are_rejected(self):
        with tempfile.TemporaryDirectory() as directory, patch.object(session, "ROOT", Path(directory)):
            for path in ("target/../outside.zip", "outside.zip", "target/.local/x.zip", "target/password.dpapi"):
                with self.subTest(path=path), self.assertRaises(ValueError):
                    session.target_path(path, exists=False)
            self.assertEqual(session.target_path("target/ci/artifact.zip", exists=False), Path(directory) / "target/ci/artifact.zip")

    def test_authentication_is_environment_only_and_git_errors_not_echoed(self):
        with patch.object(session.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, stdout="ok")) as run:
            self.assertEqual(session.git("test-only-placeholder", "ls-remote", session.GIT_URL), "ok")
            args, kwargs = run.call_args
            self.assertNotIn("test-only-placeholder", " ".join(args[0]))
            self.assertNotIn("--force", args[0])
            self.assertEqual(kwargs["env"]["GIT_CONFIG_KEY_0"], "http.https://github.com/.extraheader")
            self.assertEqual(kwargs["env"]["GIT_CONFIG_VALUE_1"], "")
        with patch.object(session.subprocess, "run", return_value=subprocess.CompletedProcess([], 1, stdout="", stderr="do-not-echo")):
            with self.assertRaisesRegex(ValueError, "exit code 1") as error:
                session.git("test-only-placeholder", "ls-remote", session.GIT_URL)
            self.assertNotIn("do-not-echo", str(error.exception))

    def test_main_push_refuses_unexpected_old_sha_before_any_push(self):
        commit = "a" * 40
        with patch.object(session, "git", return_value=commit) as git, patch.object(session, "request", return_value={"object": {"sha": "b" * 40}}):
            with self.assertRaisesRegex(ValueError, "expected_old_sha"):
                session.execute("test-only-placeholder", {"action": "push_main", "sha": commit, "expected_old_sha": "c" * 40})
            self.assertEqual(git.call_count, 1)

    def test_green_gate_rejects_checks_from_another_commit(self):
        checks = {"total_count": 1, "check_runs": [{"head_sha": "b" * 40, "status": "completed", "conclusion": "success"}]}
        with patch.object(session, "request", return_value=checks), self.assertRaisesRegex(ValueError, "exact-SHA"):
            session.green("test-only-placeholder", "a" * 40)


if __name__ == "__main__":
    unittest.main()
