#!/usr/bin/env python3
"""Prepare or explicitly deploy only the static website or Talks emoji assets."""
from __future__ import annotations
import argparse
import ctypes
from datetime import datetime, timezone
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import subprocess
import sys
import tarfile
import time
import uuid

ROOT = Path(__file__).resolve().parents[2]
HOST = "root@2.24.162.163"
KEY = "C:/Users/maxki/.ssh/genoryn_vps"
NODE = Path("/opt/krypton/bin/kryptond")
SITE = Path("/var/www/genoryn-krypton")
TALKS = Path("/opt/genoryn-talks/bin/genoryn-talks")
REFERENCE = Path("/root/genoryn-talks")
BASE = "6e7598c"
NODE_PID = 2047323
NODE_SHA = "c2e68518529331d7f6dc5af5c2414e80a966e277e0e6cb4e14207460dec249e0"
EMOJI = {"static/talks.js", "static/talks.css"}
# Only these reviewed transitions may differ from the pinned Talks sources on the host.
# The archive and manifest still bind every byte of the replacement.
TALKS_REACTIONS = {
    "src/chat.rs": ("55e26640baadad52db719db879bf0a513b214e32992e8ca56dc402faf48644d0",
                    "e2fe60efe7aab1194fa62632dad304113cb5b0941306c973ed1d4f27742ac09b"),
    "src/main.rs": ("811a479d1ec2525a08df14882f63448b7593d3261d93371ac21d1fd62ef9045a",
                    "cecc42b18ca8fab48e65f823134fbcee452f53afec4c60f13266a6a7c5be3fc7"),
    "src/db.rs": ("7447e815167df3882cc371c06199548b56dca58cbffacbbceed01b723fa648bc",
                  "38731b84e3d16fba8d6ea80b32083a06913d500cebabb08ce91687360af0e101"),
}


# Reviewed SQLite/JSON dependency refresh and bounded markup rendering.
TALKS_MAINTENANCE = {
    "Cargo.toml": ("4465f2c5d10817dbfe08ef465596ae82df09d45270e6e51c5a003cf1212f5e22",
                   "97bbb2d6fd3ee9b8632f5972cd60dcbd5fb74d394be006ed0b953b8d07c42921"),
    "Cargo.lock": ("bf7ca592f753b6cccc09587d6b91a718d45568c5422dc714744548692eec43a3",
                   "7cc30e6ec9e572f3d0c01788b659c3b6c85409c95562e2e96e7e0c4ee6fadd3d"),
    "src/markup.rs": ("cdc56a6eaff1a27cc4828bca6465e0393dadfb49654a295301c7c2587a6722e0",
                      "ba75ef308029df64d30222c09637774787619396e434b4ff970f359617686cbe"),
}


def reference_hashes(files):
    reference = dict(files)
    for label, group in (("reactions", TALKS_REACTIONS), ("maintenance", TALKS_MAINTENANCE)):
        if any(files.get(n) == new for n, (_, new) in group.items()):
            if not all(files.get(n) == new for n, (_, new) in group.items()):
                raise RuntimeError(f"Incomplete Talks {label} update")
            reference.update({n: old for n, (old, _) in group.items()})
    return reference


HTTP_FILES = {
    "site": {"/": "index.html", "/site.css": "site.css", "/assets/fx.css": "assets/fx.css"},
    "talks": {"/talks/static/talks.js": "static/talks.js", "/talks/static/talks.css": "static/talks.css"},
}
PROTECTED = ["crates/" + n for n in (
    "krypton-core", "krypton-crypto", "krypton-zk", "krypton-pow", "krypton-store",
    "krypton-p2p", "krypton-light", "krypton-wallet-core", "krypton-web",
    "krypton-swap", "krypton-assets", "krypton-sdk")]
PROTECTED += ["apps/kryptond", "apps/krypton-miner", "apps/krypton-wallet-cli"]


def run(args, capture=True, **kwargs):
    return subprocess.run([str(x) for x in args], check=True,
        stdout=subprocess.PIPE if capture else None, **kwargs).stdout


def sha(path):
    with Path(path).open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def digest(data):
    return hashlib.sha256(data).hexdigest()


def git(repo, *args):
    return run(["git", "-c", f"safe.directory={Path(repo).as_posix()}", "-C", repo, *args]).decode()


def preflight(base=BASE):
    ref = git(ROOT, "rev-parse", "--verify", base + "^{commit}").strip()
    changed = git(ROOT, "diff", "--name-only", ref, "--", *PROTECTED).splitlines()
    extra = git(ROOT, "ls-files", "--others", "--exclude-standard", "--", *PROTECTED).splitlines()
    if changed or extra:
        raise RuntimeError("Protected protocol/node/engine paths changed: " + ", ".join(changed + extra))
    return ref


def safe_name(name):
    return (isinstance(name, str) and bool(name) and not PurePosixPath(name).is_absolute()
        and "\\" not in name and all(ord(c) >= 32 for c in name)
        and all(p not in ("", ".", "..") for p in name.split("/")))


def is_link(path):
    return path.is_symlink() or (hasattr(path, "is_junction") and path.is_junction())


def regular(path):
    path = Path(path)
    if is_link(path) or not path.is_file():
        raise RuntimeError("Expected regular file: " + str(path))
    return path


def prepare(kind, talks, base, pid, node_sha):
    baseline = preflight(base)
    if pid <= 1 or not re.fullmatch(r"[0-9a-f]{64}", node_sha):
        raise ValueError("Invalid expected node identity")
    files, immutable = {}, {}
    if kind == "site":
        source = ROOT / "website/dist"
        if is_link(source) or not source.is_dir():
            raise RuntimeError("Build website/dist first")
        paths = sorted(source.rglob("*"))
    else:
        source = Path(talks).resolve()
        changes = set(git(source, "diff", "--name-only", "HEAD").splitlines())
        extra = git(source, "ls-files", "--others", "--exclude-standard", "--", "src", "static", "Cargo.toml", "Cargo.lock").splitlines()
        if changes - EMOJI or extra:
            raise RuntimeError("Talks may differ only in static/talks.js and static/talks.css")
        names = git(source, "ls-files", "-z", "--", "Cargo.toml", "Cargo.lock", "src", "static").split("\0")
        paths = [source / n for n in names if n]
    for path in paths:
        if is_link(path):
            raise RuntimeError("Deployment links are forbidden")
        if path.is_dir():
            continue
        name = path.relative_to(source).as_posix()
        if not safe_name(name):
            raise ValueError("Unsafe deployment path")
        if "recovery-phrase" in name.lower() or path.name.startswith(".env") or path.suffix.lower() in (".key", ".secret", ".wallet", ".krypton", ".jks", ".keystore"):
            raise RuntimeError("Private files must not be bundled")
        data = regular(path).read_bytes()
        if kind == "talks":
            data = data.replace(b"\r\n", b"\n")
        if len(data) > 64 * 1024**2:
            raise RuntimeError("Unexpectedly large deployment input")
        files[name] = data
        if kind == "talks" and name not in EMOJI:
            immutable[name] = digest(data)
    if not files or len(files) > 30000 or sum(map(len, files.values())) > 512 * 1024**2:
        raise RuntimeError("Unexpected deployment size")
    if kind == "talks":
        for name in ("Cargo.toml", "Cargo.lock", "src/main.rs", "static/pow.js", *EMOJI):
            if name not in files:
                raise RuntimeError("Missing Talks source: " + name)
        if any(b"gk-emoji-toggle" not in files[name] for name in EMOJI):
            raise RuntimeError("Emoji markers missing")
    identity = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ") + "-" + uuid.uuid4().hex[:10]
    manifest = {"schema": 1, "kind": kind, "id": identity, "baseline": baseline,
        "expected_node": {"pid": pid, "sha256": node_sha},
        "files": {n: digest(d) for n, d in files.items()}, "immutable": immutable,
        "http": {url: digest(files[name]) for url, name in HTTP_FILES[kind].items()}}
    validate_manifest(manifest)
    output = ROOT / "target/deploy" / identity
    output.mkdir(parents=True, exist_ok=False)
    archive = output / "bundle.tar.gz"
    with tarfile.open(archive, "w:gz") as tar:
        entries = {"deployment.json": json.dumps(manifest, sort_keys=True).encode(),
            **{"payload/" + n: d for n, d in files.items()}}
        for name, data in sorted(entries.items()):
            entry = tarfile.TarInfo(name)
            entry.size, entry.mode, entry.mtime = len(data), 0o644, 0
            tar.addfile(entry, io.BytesIO(data))
    shutil.copyfile(Path(__file__), output / "targeted.py")
    report = {"id": identity, "kind": kind, "baseline": baseline,
        "archive_sha256": sha(archive), "script_sha256": sha(output / "targeted.py")}
    (output / "bundle.json").write_text(json.dumps(report, indent=2), encoding="utf-8")
    print(json.dumps({**report, "directory": str(output)}))


def validate_manifest(manifest):
    if not isinstance(manifest, dict) or manifest.get("schema") != 1 or manifest.get("kind") not in HTTP_FILES:
        raise RuntimeError("Unknown deployment format")
    if not re.fullmatch(r"[0-9]{8}T[0-9]{6}Z-[0-9a-f]{10}", manifest.get("id", "")):
        raise RuntimeError("Invalid deployment identity")
    if not re.fullmatch(r"[0-9a-f]{40}", manifest.get("baseline", "")):
        raise RuntimeError("Invalid baseline commit")
    expected = manifest.get("expected_node", {})
    if not isinstance(expected, dict) or type(expected.get("pid")) is not int or expected["pid"] <= 1 or not re.fullmatch(r"[0-9a-f]{64}", expected.get("sha256", "")):
        raise RuntimeError("Invalid node identity")
    files = manifest.get("files", {})
    if not isinstance(files, dict) or not files or any(not safe_name(n) or not isinstance(h, str) or not re.fullmatch(r"[0-9a-f]{64}", h) for n, h in files.items()):
        raise RuntimeError("Invalid file manifest")
    kind = manifest["kind"]
    expected_http = HTTP_FILES[kind]
    if not all(name in files for name in expected_http.values()) or manifest.get("http") != {url: files[name] for url, name in expected_http.items()}:
        raise RuntimeError("Health checks must match the fixed endpoints and payload bytes")
    immutable = manifest.get("immutable")
    if kind == "talks":
        if any(n not in ("Cargo.toml", "Cargo.lock") and not n.startswith(("src/", "static/")) for n in files):
            raise RuntimeError("Unexpected Talks source path")
        if not {"Cargo.toml", "Cargo.lock", "src/main.rs", "static/pow.js", *EMOJI}.issubset(files):
            raise RuntimeError("Incomplete Talks source")
        if immutable != {n: h for n, h in files.items() if n not in EMOJI}:
            raise RuntimeError("Every unchanged Talks source must be bound into the manifest")
        reference_hashes(immutable)
    elif immutable != {}:
        raise RuntimeError("Static website cannot declare Talks source")
    return manifest


def read_manifest(archive):
    with tarfile.open(archive, "r:gz") as tar:
        entries = tar.getmembers()
        names = [e.name for e in entries]
        if len(names) != len(set(names)) or len(names) > 30001:
            raise RuntimeError("Duplicate or excessive archive entries")
        if any(not e.isfile() or not safe_name(e.name) or e.size > 64 * 1024**2 for e in entries):
            raise RuntimeError("Unsafe archive entry")
        if sum(e.size for e in entries) > 512 * 1024**2:
            raise RuntimeError("Archive is too large")
        entry = tar.getmember("deployment.json")
        if entry.size > 4 * 1024**2:
            raise RuntimeError("Manifest is too large")
        manifest = validate_manifest(json.load(tar.extractfile(entry)))
    if set(names) != {"deployment.json", *("payload/" + n for n in manifest["files"])}:
        raise RuntimeError("Archive and manifest disagree")
    return manifest


def extract(archive, destination, manifest):
    destination.mkdir(parents=True, exist_ok=False)
    with tarfile.open(archive, "r:gz") as tar:
        for name, expected in manifest["files"].items():
            target = destination / name
            target.parent.mkdir(parents=True, exist_ok=True)
            hasher = hashlib.sha256()
            with tar.extractfile("payload/" + name) as source, target.open("xb") as output:
                while block := source.read(1024 * 1024):
                    output.write(block)
                    hasher.update(block)
                output.flush()
                os.fsync(output.fileno())
            if hasher.hexdigest() != expected:
                raise RuntimeError("Payload checksum mismatch: " + name)
            target.chmod(0o644)
    for directory in [destination, *(p for p in destination.rglob("*") if p.is_dir())]:
        directory.chmod(0o755)


def node_state(expected=None):
    text = run(["systemctl", "show", "kryptond", "-p", "MainPID", "-p", "ActiveState", "-p", "ExecMainStartTimestamp"]).decode()
    value = dict(line.split("=", 1) for line in text.splitlines() if "=" in line)
    if value.get("ActiveState") != "active" or int(value.get("MainPID", "0")) <= 1:
        raise RuntimeError("Node is not active; deployment refused")
    value["sha256"] = sha(NODE)
    value["running_sha256"] = sha(Path("/proc") / value["MainPID"] / "exe")
    if expected and (int(value["MainPID"]) != expected["pid"] or value["sha256"] != expected["sha256"] or value["running_sha256"] != expected["sha256"]):
        raise RuntimeError("Node identity differs from reviewed baseline")
    return value


def node_unchanged(before):
    if node_state() != before:
        raise RuntimeError("Node PID/start/binary changed during deployment")


def http(path, talks):
    if path not in HTTP_FILES["talks" if talks else "site"] and not (talks and path == "/talks"):
        raise ValueError("Unexpected health-check endpoint")
    args = ["curl", "--silent", "--show-error", "--fail", "--noproxy", "*", "--max-time", "10", "--max-filesize", "1048576"]
    if talks:
        url = "http://127.0.0.1:30400" + path
    else:
        # Origin CA is private. TLS bypass is confined to loopback; exact bytes are checked.
        args += ["--insecure", "--resolve", "genoryn.io:443:127.0.0.1"]
        url = "https://genoryn.io" + path
    result = run([*args, "--write-out", "\n%{http_code}", url], timeout=15)
    body, status = result.rsplit(b"\n", 1)
    if status != b"200":
        raise RuntimeError("Health endpoint did not return 200: " + path)
    return body


def healthy(checks, talks, emoji=False):
    if talks:
        run(["systemctl", "is-active", "--quiet", "genoryn-talks"])
        http("/talks", True)
    for path, expected in checks.items():
        body = http(path, talks)
        if digest(body) != expected or (emoji and b"gk-emoji-toggle" not in body):
            raise RuntimeError("Served content mismatch: " + path)


def exchange(left, right):
    libc = ctypes.CDLL(None, use_errno=True)
    rename = getattr(libc, "renameat2", None)
    if rename is None:
        raise RuntimeError("Atomic directory exchange is unavailable")
    rename.argtypes = [ctypes.c_int, ctypes.c_char_p, ctypes.c_int, ctypes.c_char_p, ctypes.c_uint]
    rename.restype = ctypes.c_int
    if rename(-100, os.fsencode(left), -100, os.fsencode(right), 2) != 0:
        raise OSError(ctypes.get_errno(), "Atomic exchange failed")


def apply_site(archive, manifest, before):
    if SITE.is_symlink() or not SITE.is_dir():
        raise RuntimeError("Expected existing real site directory")
    identity = manifest["id"]
    stage = SITE.with_name(SITE.name + ".stage-" + identity)
    backup = SITE.with_name(SITE.name + ".backup-" + identity)
    if stage.exists() or backup.exists():
        raise RuntimeError("Deployment path already exists")
    old_hashes = {url: digest(http(url, False)) for url in manifest["http"]}
    extract(archive, stage, manifest)
    node_unchanged(before)
    swapped, old = False, stage
    try:
        exchange(SITE, stage)
        swapped = True
        os.rename(stage, backup)
        old = backup
        healthy(manifest["http"], False)
        node_unchanged(before)
    except BaseException:
        if swapped:
            exchange(SITE, old)
            os.rename(old, SITE.with_name(SITE.name + ".failed-" + identity))
            healthy(old_hashes, False)
        node_unchanged(before)
        raise
    return str(backup)


def apply_talks(archive, manifest, before):
    regular(TALKS)
    run(["systemctl", "is-active", "--quiet", "genoryn-talks"])
    for name, expected in reference_hashes(manifest["immutable"]).items():
        if digest(regular(REFERENCE / name).read_bytes().replace(b"\r\n", b"\n")) != expected:
            raise RuntimeError("Talks backend/reference source differs: " + name)
    identity = manifest["id"]
    stage = Path("/opt/genoryn-talks/releases") / identity
    source = stage / "source"
    extract(archive, source, manifest)
    cargo = Path("/root/.cargo/bin/cargo")
    regular(cargo.resolve())
    # A direct checked build cannot hide failures behind a pipe. No downloads or services.
    run(["nice", "-n", "10", cargo, "build", "--release", "--locked", "--offline", "-j", "2", "--manifest-path", source / "Cargo.toml", "--target-dir", stage / "target"], capture=False)
    built = regular(stage / "target/release/genoryn-talks")
    with built.open("rb") as stream:
        if stream.read(4) != b"\x7fELF":
            raise RuntimeError("Build did not produce a Linux executable")
    old_hashes = {url: digest(http(url, True)) for url in manifest["http"]}
    http("/talks", True)
    backup = TALKS.with_name(TALKS.name + ".backup-" + identity)
    candidate = TALKS.with_name(TALKS.name + ".new-" + identity)
    if backup.exists() or candidate.exists():
        raise RuntimeError("Talks backup/stage already exists")
    shutil.copy2(TALKS, backup)
    shutil.copyfile(built, candidate)
    candidate.chmod(0o755)
    with candidate.open("rb") as stream:
        os.fsync(stream.fileno())
    if sha(candidate) != sha(built):
        raise RuntimeError("Talks candidate checksum mismatch")
    node_unchanged(before)
    replaced = False
    try:
        os.replace(candidate, TALKS)
        replaced = True
        run(["systemctl", "restart", "genoryn-talks"], capture=False)
        for attempt in range(30):
            try:
                healthy(manifest["http"], True, emoji=True)
                break
            except Exception:
                if attempt == 29:
                    raise
                time.sleep(1)
        node_unchanged(before)
    except BaseException:
        if replaced:
            failed = TALKS.with_name(TALKS.name + ".failed-" + identity)
            shutil.copy2(TALKS, failed)
            shutil.copy2(backup, candidate)
            os.replace(candidate, TALKS)
            run(["systemctl", "restart", "genoryn-talks"], capture=False)
            for attempt in range(30):
                try:
                    healthy(old_hashes, True)
                    break
                except Exception:
                    if attempt == 29:
                        raise
                    time.sleep(1)
        node_unchanged(before)
        raise
    return str(backup)


def apply(archive, expected):
    if sys.platform != "linux" or os.geteuid() != 0:
        raise RuntimeError("Apply runs only as root on the intended Linux server")
    if not re.fullmatch(r"[0-9a-f]{64}", expected) or sha(regular(archive)) != expected:
        raise RuntimeError("Uploaded archive checksum mismatch")
    manifest = read_manifest(archive)
    import fcntl
    # Both deployment kinds share one exclusive lock; refuse concurrency instead of waiting.
    descriptor = os.open("/run/lock/genoryn-ui-deploy.lock", os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW, 0o600)
    with os.fdopen(descriptor, "r+") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        before = node_state(manifest["expected_node"])
        backup = (apply_site if manifest["kind"] == "site" else apply_talks)(archive, manifest, before)
        print(json.dumps({"deployed": manifest["kind"], "id": manifest["id"], "backup": backup, "node_unchanged": True}))


def execute(directory):
    directory = Path(directory).resolve()
    if not directory.is_relative_to((ROOT / "target/deploy").resolve()):
        raise RuntimeError("Execute accepts only this checkout's prepared deployment directories")
    report = json.loads(regular(directory / "bundle.json").read_text(encoding="utf-8"))
    preflight(report["baseline"])
    identity = report["id"]
    if not re.fullmatch(r"[0-9]{8}T[0-9]{6}Z-[0-9a-f]{10}", identity):
        raise ValueError("Invalid bundle identity")
    archive, script = regular(directory / "bundle.tar.gz"), regular(directory / "targeted.py")
    if sha(archive) != report["archive_sha256"] or sha(script) != report["script_sha256"]:
        raise RuntimeError("Prepared bundle changed")
    manifest = read_manifest(archive)
    if manifest["id"] != identity or manifest["kind"] != report["kind"] or manifest["baseline"] != report["baseline"]:
        raise RuntimeError("Bundle identity mismatch")
    options = ["-i", KEY, "-o", "IdentitiesOnly=yes", "-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=yes", "-o", "ConnectTimeout=20", "-o", "ServerAliveInterval=30"]
    remote = "/var/tmp/genoryn-deploy-" + identity
    run(["ssh", *options, HOST, "mkdir -m 700 " + remote], capture=False)
    run(["scp", *options, archive, script, HOST + ":" + remote + "/"], capture=False)
    remote_hash = run(["ssh", *options, HOST, "sha256sum " + remote + "/targeted.py"]).decode().split()[0]
    if remote_hash != report["script_sha256"]:
        raise RuntimeError("Uploaded helper checksum mismatch")
    command = "python3 " + remote + "/targeted.py apply " + remote + "/bundle.tar.gz " + report["archive_sha256"]
    run(["ssh", *options, HOST, command], capture=False)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    p = commands.add_parser("prepare")
    p.add_argument("kind", choices=("site", "talks"))
    p.add_argument("--talks", type=Path, default=ROOT.parent / "genoryn-talks")
    p.add_argument("--baseline", default=BASE)
    p.add_argument("--expected-node-pid", type=int, default=NODE_PID)
    p.add_argument("--expected-node-sha256", default=NODE_SHA)
    p = commands.add_parser("preflight")
    p.add_argument("--baseline", default=BASE)
    p = commands.add_parser("execute")
    p.add_argument("directory", type=Path)
    p = commands.add_parser("apply")
    p.add_argument("archive", type=Path)
    p.add_argument("sha256")
    args = parser.parse_args()
    if args.command == "prepare":
        prepare(args.kind, args.talks, args.baseline, args.expected_node_pid, args.expected_node_sha256)
    elif args.command == "preflight":
        print(json.dumps({"ok": True, "baseline": preflight(args.baseline)}))
    elif args.command == "execute":
        execute(args.directory)
    else:
        apply(args.archive, args.sha256)


if __name__ == "__main__":
    main()
