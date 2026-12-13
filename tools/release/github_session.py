#!/usr/bin/env python3
"""Local authenticated GitHub session. Token: first stdin line, or environment.

Subsequent stdin lines are JSON commands; one concise JSON result per command.
No arbitrary shell, secret logging, forced pushes, asset overwrites or key access.
"""
from __future__ import annotations

import base64
import getpass
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
from urllib.error import HTTPError
from urllib.parse import quote, urlsplit
from urllib.request import Request, HTTPRedirectHandler, build_opener

ROOT = Path(__file__).resolve().parents[2]
REPOSITORY = "genoryn/genoryn"
API = f"https://api.github.com/repos/{REPOSITORY}/"
UPLOADS = f"https://uploads.github.com/repos/{REPOSITORY}/"
GIT_URL = f"https://github.com/{REPOSITORY}.git"
REQUIRED_WORKFLOWS = {"ci", "android", "wallet-package"}
MAX_DOWNLOAD = 2 * 1024**3


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


OPENER = build_opener(NoRedirect)


def sha(value):
    if not isinstance(value, str) or not re.fullmatch(r"[0-9a-f]{40}", value):
        raise ValueError("Expected a full lowercase commit SHA")
    return value


def target_path(value, *, exists=True):
    if not isinstance(value, str):
        raise ValueError("Expected a workspace target path")
    candidate = Path(value)
    if not candidate.is_absolute():
        candidate = ROOT / candidate
    candidate = candidate.absolute()
    target = ROOT / "target"
    if not candidate.is_relative_to(target) or not candidate.resolve().is_relative_to(target.resolve()):
        raise ValueError("Files must stay under this checkout's target directory")
    # Reject symlink/junction ancestors, including ones that currently point inside.
    for path in (candidate, *candidate.parents):
        if path == ROOT:
            break
        if path.is_symlink() or (hasattr(path, "is_junction") and path.is_junction()):
            raise ValueError("Links and junctions are not permitted")
    if exists and (not candidate.is_file() or candidate.stat().st_size == 0):
        raise ValueError("Expected an existing nonempty target file")
    if any(part.startswith(".") for part in candidate.relative_to(target).parts):
        raise ValueError("Hidden target paths are not permitted")
    if any(word in candidate.name.lower() for word in ("secret", "recovery-phrase", ".jks", ".keystore", ".dpapi")):
        raise ValueError("Secret material is not a supported input")
    return candidate


def route(value):
    if not isinstance(value, str) or not value or any(c in value for c in "\r\n\\#"):
        raise ValueError("Invalid repository API route")
    parsed = urlsplit(value)
    if parsed.scheme or parsed.netloc or value.startswith("/") or "%" in parsed.path or any(p in (".", "..") for p in parsed.path.split("/")):
        raise ValueError("Use a relative route inside genoryn/genoryn")
    return value


def request(token, method, relative, data=None, *, upload=False, content_type="application/json", length=None):
    url = (UPLOADS if upload else API) + route(relative)
    headers = {"Authorization": "Bearer " + token, "Accept": "application/vnd.github+json",
               "X-GitHub-Api-Version": "2022-11-28", "User-Agent": "genoryn-local-release"}
    if data is not None:
        headers["Content-Type"] = content_type
    if length is not None:
        headers["Content-Length"] = str(length)
    req = Request(url, data=data, headers=headers, method=method)
    with OPENER.open(req, timeout=180) as response:
        raw = response.read(8 * 1024**2 + 1)
        if len(raw) > 8 * 1024**2:
            raise ValueError("API response exceeded the bounded response size")
        return json.loads(raw) if raw else {"status": response.status}


def concise(value):
    keys = {"id", "number", "name", "full_name", "url", "html_url", "browser_download_url", "ref", "sha",
            "head_sha", "head_branch", "status", "state", "conclusion", "draft", "prerelease", "tag_name",
            "target_commitish", "size", "expired", "total_count", "workflow_id", "run_attempt", "event",
            "title", "mergeable", "merged", "merge_commit_sha", "context", "check_runs", "statuses",
            "workflow_runs", "artifacts", "assets", "jobs", "steps", "head", "base", "object", "commit",
            "workflow_run", "permissions", "push", "pull", "admin", "checks_url", "message"}
    if isinstance(value, dict):
        return {key: concise(item) for key, item in value.items() if key in keys}
    if isinstance(value, list):
        return [concise(item) for item in value[:100]]
    if isinstance(value, str):
        return value[:1200]
    return value


def git(token, *args):
    env = os.environ.copy()
    for key in list(env):
        if key.startswith(("GIT_TRACE", "GIT_CONFIG_KEY_", "GIT_CONFIG_VALUE_")) or key in ("GIT_CURL_VERBOSE", "GIT_CONFIG_PARAMETERS", "GIT_ASKPASS", "SSH_ASKPASS", "GENORYN_GITHUB_TOKEN", "GITHUB_TOKEN", "GH_TOKEN"):
            env.pop(key, None)
    auth = base64.b64encode(("x-access-token:" + token).encode()).decode()
    env.update({"GIT_TERMINAL_PROMPT": "0", "GCM_INTERACTIVE": "Never", "GIT_CONFIG_COUNT": "3",
                "GIT_CONFIG_KEY_0": "http.https://github.com/.extraheader", "GIT_CONFIG_VALUE_0": "AUTHORIZATION: basic " + auth,
                "GIT_CONFIG_KEY_1": "credential.helper", "GIT_CONFIG_VALUE_1": "",
                "GIT_CONFIG_KEY_2": "http.followRedirects", "GIT_CONFIG_VALUE_2": "false"})
    result = subprocess.run(["git", "-C", str(ROOT), *args], env=env, capture_output=True,
                            text=True, encoding="utf-8", errors="replace", timeout=240)
    if result.returncode:
        # Never echo Git's stderr: external credential helpers/hooks may print secrets.
        raise ValueError(f"Git operation failed with exit code {result.returncode}")
    return result.stdout.strip()


def green(token, commit):
    checks = request(token, "GET", f"commits/{commit}/check-runs?filter=latest&per_page=100")
    runs = checks.get("check_runs", [])
    if not runs or checks.get("total_count", 0) > 100:
        raise ValueError("No complete bounded set of exact-SHA checks")
    if any(run.get("head_sha") != commit or run.get("status") != "completed" or run.get("conclusion") != "success" for run in runs):
        raise ValueError("Every exact-SHA check must complete successfully before main advances")
    statuses = request(token, "GET", f"commits/{commit}/status?per_page=100")
    if statuses.get("total_count", 0) > 100 or (statuses.get("statuses") and statuses.get("state") != "success"):
        raise ValueError("Commit statuses are incomplete or not successful")
    workflows = request(token, "GET", f"actions/runs?head_sha={commit}&per_page=100")
    if workflows.get("total_count", 0) > 100:
        raise ValueError("Too many workflow runs for bounded release verification")
    latest = {}
    for run in workflows.get("workflow_runs", []):
        if run.get("head_sha") == commit and run.get("name") not in latest:
            latest[run["name"]] = run
    for name in REQUIRED_WORKFLOWS:
        run = latest.get(name, {})
        if run.get("status") != "completed" or run.get("conclusion") != "success":
            raise ValueError(f"Required exact-SHA workflow is not green: {name}")
    return {"sha": commit, "successful_checks": len(runs), "workflows": sorted(REQUIRED_WORKFLOWS)}


def artifact_download(token, command):
    artifact_id = int(command["artifact_id"])
    if artifact_id <= 0:
        raise ValueError("Invalid artifact ID")
    metadata = request(token, "GET", f"actions/artifacts/{artifact_id}")
    if metadata.get("expired"):
        raise ValueError("Artifact has expired")
    if command.get("expected_sha") and metadata.get("workflow_run", {}).get("head_sha") != sha(command["expected_sha"]):
        raise ValueError("Artifact was not produced for the expected commit")
    destination = target_path(command["destination"], exists=False)
    if destination.suffix.lower() != ".zip" or destination.exists():
        raise ValueError("Use a fresh target ZIP filename")
    # Obtain only the redirect with repository authentication; never forward that
    # Authorization header to GitHub's signed storage URL.
    try:
        request(token, "GET", f"actions/artifacts/{artifact_id}/zip")
    except HTTPError as error:
        if error.code != 302:
            raise
        location = error.headers.get("Location", "")
    else:
        raise ValueError("Expected an artifact storage redirect")
    for _ in range(5):
        parsed = urlsplit(location)
        host = parsed.hostname or ""
        if parsed.scheme != "https" or parsed.username or parsed.password or parsed.port not in (None, 443) or not (host.endswith(".blob.core.windows.net") or host.endswith(".actions.githubusercontent.com") or host == "objects.githubusercontent.com"):
            raise ValueError("Unexpected artifact storage host")
        try:
            response = OPENER.open(Request(location, headers={"User-Agent": "genoryn-local-release"}), timeout=180)
            break
        except HTTPError as error:
            if error.code not in (301, 302, 303, 307, 308):
                raise
            location = error.headers.get("Location", "")
    else:
        raise ValueError("Too many artifact storage redirects")
    destination.parent.mkdir(parents=True, exist_ok=True)
    total, checksum = 0, hashlib.sha256()
    with response, destination.open("xb") as output:
        while block := response.read(1024**2):
            total += len(block)
            if total > MAX_DOWNLOAD:
                raise ValueError("Artifact exceeds the download size limit")
            output.write(block)
            checksum.update(block)
    return {"artifact_id": artifact_id, "path": str(destination), "bytes": total, "sha256": checksum.hexdigest()}


def execute(token, command):
    action = command.get("action")
    if action == "api":
        method = command.get("method", "GET").upper()
        relative = route(command["path"])
        path = urlsplit(relative).path
        if method not in ("GET", "POST", "PATCH"):
            raise ValueError("Only GET, POST and PATCH are supported")
        body = None
        if "body_file" in command:
            body_path = target_path(command["body_file"])
            if body_path.stat().st_size > 1024**2:
                raise ValueError("API body file too large")
            body = json.loads(body_path.read_text(encoding="utf-8-sig"))
        elif "body" in command:
            body = command["body"]
            if isinstance(body, dict) and "body" in body:
                raise ValueError("Put PR/release prose in a JSON body_file to preserve exact newlines")
        if method != "GET":
            allowed = re.fullmatch(r"(?:pulls(?:/[0-9]+)?|releases(?:/[0-9]+)?|actions/workflows/[A-Za-z0-9_.-]+/dispatches|actions/runs/[0-9]+/rerun(?:-failed-jobs)?)", path)
            if not allowed:
                raise ValueError("API mutations are limited to PRs, releases and workflow dispatch/rerun")
            if not isinstance(body, dict):
                raise ValueError("Mutations require a JSON object body")
        elif body is not None:
            raise ValueError("GET commands cannot have a body")
        return concise(request(token, method, relative, None if body is None else json.dumps(body).encode()))
    if action == "check_green":
        return green(token, sha(command["sha"]))
    if action in ("push_feature", "push_main"):
        commit = sha(command["sha"])
        if git(token, "rev-parse", "--verify", commit + "^{commit}") != commit:
            raise ValueError("Requested commit is not present locally")
        if action == "push_feature":
            branch = command["branch"]
            if not isinstance(branch, str) or not re.fullmatch(r"codex/[A-Za-z0-9][A-Za-z0-9._/-]{0,150}", branch):
                raise ValueError("Feature pushes require a codex/ branch")
            git(token, "check-ref-format", "--branch", branch)
        else:
            branch = "main"
            expected = sha(command["expected_old_sha"])
            current = request(token, "GET", "git/ref/heads/main")["object"]["sha"]
            if current != expected:
                raise ValueError("Remote main no longer matches expected_old_sha")
            git(token, "merge-base", "--is-ancestor", expected, commit)
            green(token, commit)
            # Recheck immediately before push; ordinary Git push can only fast-forward.
            remote = git(token, "ls-remote", GIT_URL, "refs/heads/main").split()
            if not remote or remote[0] != expected:
                raise ValueError("Remote main changed during verification")
        git(token, "push", "--porcelain", GIT_URL, f"{commit}:refs/heads/{branch}")
        current = request(token, "GET", "git/ref/heads/" + quote(branch, safe="/"))["object"]["sha"]
        if current != commit:
            raise ValueError("Remote branch does not match the requested commit after push")
        return {"branch": branch, "sha": current, "forced": False}
    if action == "download_artifact":
        return artifact_download(token, command)
    if action == "upload_release_asset":
        release_id = int(command["release_id"])
        release = request(token, "GET", f"releases/{release_id}")
        if not release.get("draft"):
            raise ValueError("Upload assets to a draft release before publication")
        path = target_path(command["file"])
        if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]*", path.name):
            raise ValueError("Invalid release asset filename")
        with path.open("rb") as stream:
            uploaded = request(token, "POST", f"releases/{release_id}/assets?name={quote(path.name)}", stream,
                               upload=True, content_type="application/octet-stream", length=path.stat().st_size)
        return concise(uploaded)
    raise ValueError("Unsupported action")


def main():
    token = os.environ.pop("GENORYN_GITHUB_TOKEN", None) or (getpass.getpass("GitHub token (hidden): ") if sys.stdin.isatty() else sys.stdin.readline().strip())
    if not token or any(character.isspace() for character in token):
        print(json.dumps({"ok": False, "error": "Missing valid token input"}), flush=True)
        return 1
    print(json.dumps({"ok": True, "ready": True, "repository": REPOSITORY}), flush=True)
    for line in sys.stdin:
        if not line.strip():
            continue
        try:
            command = json.loads(line)
            if not isinstance(command, dict):
                raise ValueError("Command must be a JSON object")
            if command.get("action") == "exit":
                print(json.dumps({"ok": True, "closed": True}), flush=True)
                return 0
            result = {"ok": True, "result": execute(token, command)}
        except HTTPError as error:
            result = {"ok": False, "error": f"GitHub HTTP {error.code}; request details withheld"}
        except Exception as error:
            # Fixed validation messages are useful; OS/subprocess errors may contain
            # signed URLs, environment values or headers, so never echo those.
            message = str(error) if type(error) is ValueError else type(error).__name__
            result = {"ok": False, "error": message[:400]}
        encoded = json.dumps(result, ensure_ascii=False)
        encoded = encoded.replace(token, "[redacted]").replace(base64.b64encode(("x-access-token:" + token).encode()).decode(), "[redacted]")
        print(encoded, flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
