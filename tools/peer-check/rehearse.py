"""Loopback Devnet rehearsal only. python -B rehearse.py
No input URLs, wallet, real state directories, DNS, port forwarding or peer parameters.
Run on Windows with Python 3.11+, psutil and the installed offline Cargo toolchain.
"""
import contextlib
import hashlib
import http.client
import json
import os
from pathlib import Path
import re
import shutil
import socket
import subprocess
import tempfile
import time
import tomllib
import psutil

BASE = Path(__file__).resolve().parent
REPO = BASE.parents[1]
HOST = "127.0.0.1"
TARGET = REPO / "target/peer-lab"
VERSION = tomllib.loads((REPO / "Cargo.toml").read_text("utf-8"))["workspace"]["package"]["version"]
RUNNING = []
RESULT = {"network": "devnet", "version": VERSION, "built_in_seeds": 0,
          "wallet": False, "mining": False, "loopback_checks": 0}


def check(condition, problem):
    if not condition:
        raise RuntimeError(problem)


def verify_source():
    check(os.name == "nt" and BASE == REPO / "tools/peer-check", "unexpected platform or worktree")
    params = (REPO / "crates/krypton-core/src/params.rs").read_text("utf-8")
    m = re.search(r'Self::Devnet\s*=>\s*ChainParams\s*\{([^{}]+)\}', params)
    check(m and re.search(r'\bseeds\s*:\s*&\[\s*\]\s*,', m[1])
          and 'chain_id: "genoryn-krypton-devnet-1"' in m[1], "Devnet must have no default peers")
    main = (REPO / "apps/kryptond/src/main.rs").read_text("utf8")
    check('seeds.extend(p.seeds.iter()' in main and 'let mut seeds: Vec<String> = a.peers.clone()' in main,
          "review changed seed initialization before running")


def build():
    verify_source()
    TARGET.mkdir(parents=True,exist_ok=True)
    env = dict(os.environ, CARGO_NET_OFFLINE="true", CARGO_BUILD_JOBS="5")
    build_dir = Path(os.environ.get("CARGO_TARGET_DIR", TARGET)).resolve()
    subprocess.run(["cargo", "build", "--locked", "--offline", "--target-dir", str(build_dir),
                    "-p", "kryptond"], cwd=REPO, env=env, check=True)
    verify_source()
    return build_dir / "debug/kryptond.exe"


def reserve(host=HOST):
    s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    s.setsockopt(socket.SOL_SOCKET, socket.SO_EXCLUSIVEADDRUSE, 1)
    s.bind((host, 0))
    return s


def endpoint(s):
    address, port = s.getsockname()
    check(address in (HOST,"127.0.0.2") and port > 1023, "not a loopback test port")
    return f"{address}:{port}"


def isolated(root):
    env = {k:os.environ[k] for k in ("SYSTEMROOT", "WINDIR", "SYSTEMDRIVE") if k in os.environ}
    env["PATH"] = str(Path(env["SYSTEMROOT"]) / "System32")
    env.update({k:str(root) for k in ("HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP")})
    env.update(KRYPTON_NETWORK="devnet", NO_PROXY="*", RUST_LOG="off",
               RAYON_NUM_THREADS="2", TOKIO_WORKER_THREADS="2")
    return env


def observe():
    for n in RUNNING:
        check(n.proc.poll() is None, "isolated node stopped unexpectedly")
        sockets = psutil.Process(n.proc.pid).net_connections(kind="inet")
        for c in sockets:
            check((not c.laddr or c.laddr.ip in (HOST, "127.0.0.2")) and (not c.raddr or c.raddr.ip in (HOST, "127.0.0.2")),
                  "unexpected non-loopback socket")
        n.bound = {c.laddr.port for c in sockets if c.status == psutil.CONN_LISTEN}
        RESULT["loopback_checks"] += 1


def wait_for(predicate, seconds=19):
    start = time.monotonic()
    while time.monotonic() - start < seconds:
        observe()
        if predicate():
            return True
        time.sleep(0.35)
    return False


class Node:
    def __init__(self, root, name, *, node_port=None, book=None, primary=None, disabled=False, server=False):
        data = root / name
        data.mkdir(exist_ok=True)
        book_file = data / "peers.txt"
        if book is not None:
            check(not book_file.exists(), "fixture book already exists")
            book_file.write_text(endpoint(book) + "\n", "ascii")
        if book_file.exists():
            check(re.fullmatch(r'127\.0\.0\.1:[0-9]{4,5}\s*', book_file.read_text("ascii")), "unexpected peer file")
        with reserve() as rpc, node_port or reserve() as p2p:
            self.rpc = rpc.getsockname()[1]
            self.p2p = p2p.getsockname()[1]
            args = [root / "kryptond.exe", "--network", "devnet", "--listen", endpoint(p2p),
                    "--rpc", endpoint(rpc), "--data-dir", data, "--api-extension", "none",
                    "--max-inbound", "6" if server else "0",
                    "--max-outbound", "0" if server else ("1" if name == "saved" else "4")]
            if disabled or server:
                args += ["--no-seeds"]
            if primary is not None:
                args += ["--peer", endpoint(primary)]
        self.proc = subprocess.Popen(args, cwd=root, env=isolated(root), stdin=subprocess.DEVNULL,
                                     stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                     creationflags=subprocess.CREATE_NO_WINDOW)
        RUNNING.append(self)
        check(wait_for(lambda: self.bound == {self.p2p, self.rpc}), "test ports not bound")
        self.info()

    def get(self, path):
        check(path in ("info", "peers") and self.proc.poll() is None, "unexpected local RPC")
        c = http.client.HTTPConnection(HOST, self.rpc, timeout=3)
        try:
            c.request("GET", "/v1/" + path)
            response = c.getresponse()
            check(response.status == 200, "Devnet API status " + str(response.status))
            return json.loads(response.read(1 << 18))
        finally:
            c.close()

    def info(self):
        v = self.get("info")
        check(v["network"] == "devnet" and v["chain_id"] == "genoryn-krypton-devnet-1"
              and v["version"] == "kryptond/" + VERSION, "unexpected node identity")
        check(v["height"] == 0 and v["tip"] == v["genesis"] == RESULT.setdefault("genesis", v["genesis"])
              and v["mempool"] == 0, "isolated Devnet chain changed")
        return v["peers"]

    def stop(self):
        if self.proc.poll() is None:
            self.proc.terminate()
            self.proc.wait(timeout=10)
        RUNNING.remove(self)


def rehearsal(root):
    # A bound, non-listening socket is our offline seed. A second one is an
    # initially unavailable fallback. Neither is a DNS name or existing service.
    RESULT["cached_client_outbound_limit"] = 1
    with reserve("127.0.0.2") as primary, reserve() as fallback:
        saved = Node(root, "saved", primary=primary, book=fallback)
        explicit = Node(root, "direct", primary=fallback, disabled=True)
        disabled = Node(root, "disabled", primary=primary, book=fallback, disabled=True)
        cold = Node(root, "empty", primary=primary)
        check(not wait_for(lambda: any(n.info() for n in RUNNING), 12), "connection before fallback launch")
        RESULT["offline_before_fallback"] = True
        server = Node(root, "listener", node_port=fallback, server=True)
        check(wait_for(lambda: explicit.info() == 1), "explicit fallback never connected")
        RESULT["manual_retry"] = True
        RESULT["cached_retry_after_initial_failure"] = wait_for(lambda: saved.info() == 1, 60)
        check(disabled.info() == cold.info() == 0, "negative control unexpectedly connected")
        RESULT["empty_book_isolated"] = RESULT["no_seeds_ignores_cache"] = True
        check(all(p["inbound"] for p in server.get("peers")), "unexpected outbound server connection")
        check([p["inbound"] for p in explicit.get("peers")] == [False], "wrong direct peer direction")
        saved.stop()
        saved = Node(root, "saved", primary=primary)
        check(wait_for(lambda: saved.info() == 1 and server.info() == 2), "cached peer not recovered on restart")
        check([p["inbound"] for p in saved.get("peers")] == [False], "wrong cached peer direction")
        RESULT["cached_restart_primary_unavailable"] = True
        check(disabled.info() == cold.info() == 0, "isolation control changed")
        observe()
        for node in RUNNING:
            node.info()


if __name__ == "__main__":
    exe = build()
    with tempfile.TemporaryDirectory(prefix="run-", dir=TARGET) as name:
        root = Path(name)
        staged = root / "kryptond.exe"
        shutil.copyfile(exe, staged)
        with staged.open("rb") as fh:
            RESULT["sha256"] = hashlib.file_digest(fh, "sha256").hexdigest()
        try:
            rehearsal(root)
        finally:
            for node in reversed(RUNNING.copy()):
                node.stop()
    RESULT["stopped"] = not RUNNING
    out = json.dumps(RESULT, indent=2)
    (TARGET / "result.json").write_text(out + "\n", encoding="utf8")
    print(out)
    check(RESULT["cached_retry_after_initial_failure"], "cached peer never retried")
