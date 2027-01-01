"""Ephemeral two-node Devnet for local wallet tests. No saved profiles or seeds.

Treat Wallet.password and wallet API responses as secrets. Never
print them. Only ports bound to numeric loopback are used by this fixture.
"""

import http.client
import json
import os
from contextlib import ExitStack, suppress
from pathlib import Path
import re
import secrets
import shutil
import socket
import subprocess
import tempfile
import time


BIN = Path(__file__).resolve().parents[2] / "target" / "debug"
HOST = "127.0.0.1"


def _wait(check, label, timeout=45):
    until = time.monotonic() + timeout
    while time.monotonic() < until:
        try:
            if check():
                return
        except (OSError, http.client.HTTPException):
            pass  # listener or session file still starting
        time.sleep(.075)
    raise TimeoutError(f"Timed out waiting for {label}")


def _http(port, method, path, data=None, token=None, timeout=180, binary=False):
    if not path.startswith("/") or path.startswith("//"):
        raise ValueError("Expected a local absolute path")
    headers = {"Content-Type": "application/json"}
    if token:
        headers["X-Token"] = token
    conn = http.client.HTTPConnection(HOST, port, timeout=timeout)
    try:
        conn.request(method, path, None if data is None else json.dumps(data), headers)
        response = conn.getresponse()
        raw = response.read()
        if binary:
            return response.status, raw
        if path == "/api/incoming-status" and response.status == 200:
            if "no-store" not in response.getheader("Cache-Control", ""):
                raise RuntimeError("Receipt status must not be cached")
        try:
            body = json.loads(raw) if raw else None
        except ValueError:
            body = raw.decode("utf-8", errors="replace")
        return response.status, body
    finally:
        conn.close()


def _stop(proc):
    if proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=10)
    if proc.stdin is not None:
        proc.stdin.close()


def _running(proc):
    if proc is None or proc.poll() is not None:
        raise RuntimeError("Devnet child process is not running")


class Lab:
    def __init__(self, bin_dir=BIN):
        self._source = Path(bin_dir).resolve()
        self._stack = ExitStack()
        self._nodes = []
        self._wallets = set()
        self.root = None
        self._active = False

    def _spawn(self, folder, binary, *args, control=False):
        if not self._active:
            raise RuntimeError("Lab is closed")
        folder.mkdir(mode=0o700, exist_ok=True)
        env = {k: os.environ[k] for k in ("SYSTEMROOT", "SYSTEMDRIVE", "WINDIR")
               if k in os.environ}
        env.update(dict.fromkeys(("HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA",
                                  "TMP", "TEMP", "TMPDIR"), str(folder)))
        env.update(KRYPTON_DATA_DIR=str(folder / "local"), KRYPTON_NETWORK="devnet",
                   NO_PROXY="*", RAYON_NUM_THREADS="2",
                   TOKIO_WORKER_THREADS="2", RUST_LOG="off")
        if os.name == "nt":
            env["PATH"] = str(Path(env["SYSTEMROOT"]) / "System32")
            binary += ".exe"
        return subprocess.Popen(
            [self.bin_dir / binary, *args], cwd=folder, env=env,
            stdin=subprocess.PIPE if control else subprocess.DEVNULL,
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))

    def _node(self, reconnect=False):
        index = 1 if reconnect else len(self._nodes)
        folder = self.root / f"node{index}"
        if reconnect:
            _, api, peer = self._nodes[1]
        else:
            with socket.socket() as rpc, socket.socket() as p2p:
                for sock in (rpc, p2p):
                    if hasattr(socket, "SO_EXCLUSIVEADDRUSE"):
                        sock.setsockopt(socket.SOL_SOCKET, socket.SO_EXCLUSIVEADDRUSE, 1)
                    sock.bind((HOST, 0))
                api = rpc.getsockname()[1]
                peer = p2p.getsockname()[1]
        args = ["--network", "devnet", "--no-seeds", "--data-dir", folder / "chain",
                "--rpc", f"{HOST}:{api}", "--listen", f"{HOST}:{peer}",
                "--api-extension", "none", "--max-outbound", str(index)]
        if index:
            args.extend(["--peer", f"{HOST}:{self._nodes[0][2]}"])
        proc = self._spawn(folder, "kryptond", *args)
        self._stack.callback(_stop, proc)
        self._nodes[index:index+1] = [(proc, api, peer)]
        _wait(lambda: self.info(index), "local Devnet node")

    def disconnect_peer(self):
        _stop(self._nodes[1][0])
        _wait(lambda: self.info()["peers"] == 0, "peer disconnect")

    def reconnect_peer(self):
        if self._nodes[1][0].poll() is None:
            raise RuntimeError("Second node still running")
        self._node(reconnect=True)
        _wait(self._synced, "reconnected Devnet peers")

    def rpc(self, node, path, data=None, binary=False):
        self.info(node)
        status, body = _http(self._nodes[node][1], "GET" if data is None else "POST",
                             path, data, binary=binary)
        if status != 200:
            raise RuntimeError(f"Local node request returned HTTP {status}")
        return body

    def __enter__(self):
        if self.root is not None:
            raise RuntimeError("Use a fresh Lab per run")
        self.root = Path(self._stack.enter_context(tempfile.TemporaryDirectory(prefix="gnr-receipts-")))
        self._active = True
        try:
            self.bin_dir = self.root / "bin"
            self.bin_dir.mkdir(mode=0o700)
            for name in ("kryptond", "krypton-wallet", "krypton-miner"):
                exe = name + (".exe" if os.name == "nt" else "")
                shutil.copy(self._source / exe, self.bin_dir / exe)
            self._node()
            self._node()
            _wait(self._synced, "isolated Devnet peers")
            return self
        except BaseException:
            self.__exit__(None, None, None)
            raise

    def __exit__(self, *exc):
        try:
            self._stack.close()
        finally:
            self._active = False

    def info(self, node=0):
        if node not in (0, 1) or not self._active:
            raise ValueError("Expected a running local node")
        proc, port, _ = self._nodes[node]
        _running(proc)
        status, info = _http(port, "GET", "/v1/info", timeout=3)
        if (status != 200 or not isinstance(info, dict) or info.get("network") != "devnet"
                or info.get("chain_id") != "genoryn-krypton-devnet-1"):
            raise RuntimeError("Unexpected node identity")
        return info

    def _synced(self):
        a, b = self.info(), self.info(1)
        keys = ("genesis", "height", "tip", "note_root", "supply")
        return a["peers"] == b["peers"] == 1 and all(a[k] == b[k] for k in keys)

    def _rpc(self, node):
        return f"http://{HOST}:{self._nodes[node][1]}"

    def wallet(self, name, node=0):
        if name in self._wallets:
            raise ValueError("Repeated wallet label. Use Wallet.start() for restart")
        self.info(node)
        wallet = Wallet(self, self.root / f"wallet{len(self._wallets)}", node)
        self._wallets.add(name)
        self._stack.callback(wallet.stop)
        return wallet.start()

    def mine(self, address, blocks=8):
        if not re.fullmatch(r"dgnr1[a-z2-7]{2640}", address):
            raise ValueError("Expected a Devnet payout address")
        if type(blocks) is not int or blocks < 1:
            raise ValueError("Expected a positive block count")
        _wait(self._synced, "Devnet peers before mining")
        goal = self.info()["height"] + blocks
        proc = self._spawn(self.root / "miner", "krypton-miner",
                           "--node", self._rpc(0), "--address", address,
                           "--backend", "cpu", "--threads", "1", "--stdin-control",
                           "--json", control=True)
        try:
            def reached():
                _running(proc)
                return self.info()["height"] >= goal

            _wait(reached, "Devnet mining", timeout=600)
            proc.stdin.write(b"stop\n")
            proc.stdin.close()
            if proc.wait(timeout=20) != 0:
                raise RuntimeError("Devnet miner did not stop cleanly")
        finally:
            _stop(proc)
        _wait(self._synced, "mined Devnet blocks to propagate", timeout=90)
        return self.info()["height"]


class Wallet:
    def __init__(self, lab, folder, node):
        self._lab, self._folder, self._node = lab, folder, node
        self._proc = self._port = self._token = None
        self.password = secrets.token_urlsafe(32)
        data = folder / "GenorynKrypton" / "devnet"
        data.mkdir(parents=True, mode=0o700)
        self._instance = data / "wallet-instance.url"
        settings = dict(nodes=[lab._rpc(node)], mode="light", full_default_applied=True,
                        accept_peers=False, portmap=False, auto_update=False, auto_update_chosen=True)
        (data / "wallet-settings.json").write_text(json.dumps(settings), encoding="utf-8")

    def start(self):
        if self._proc is not None:
            raise RuntimeError("Stop wallet before restarting")
        self._lab.info(self._node)
        self._instance.unlink(missing_ok=True)
        args = ["--network", "devnet", "--no-browser"]
        self._proc = self._lab._spawn(self._folder, "krypton-wallet", *args)

        def ready():
            _running(self._proc)
            url = self._instance.read_text(encoding="ascii").strip()
            match = re.fullmatch(r"(http://127\.0\.0\.1:(\d{1,5}))/#([a-f0-9]{48})", url)
            if not match:
                return False
            self._port, self._token = int(match[2]), match[3]
            state = self.get("/api/state")
            if (state["network"] != "devnet" or state["settings"]["mode"] != "light"
                    or state["settings"]["nodes"] != [self._lab._rpc(self._node)]):
                raise RuntimeError("Unexpected Devnet wallet configuration")
            return True

        try:
            _wait(ready, "local wallet")
        except BaseException:
            self.stop()
            raise
        return self

    def stop(self):
        if self._proc is None:
            return
        if self._token and self._proc.poll() is None:
            with suppress(OSError, http.client.HTTPException, subprocess.TimeoutExpired):
                _http(self._port, "POST", "/api/quit", {}, self._token, timeout=3)
                self._proc.wait(timeout=5)
        _stop(self._proc)
        self._proc = self._port = self._token = None

    def request(self, method, path, data=None, auth=True):
        _running(self._proc)
        return _http(self._port, method, path, data, self._token if auth else None)

    def _json(self, method, path, data=None):
        status, value = self.request(method, path, data)
        if not 200 <= status < 300:
            raise RuntimeError(f"Devnet wallet request returned HTTP {status}")
        return value

    def get(self, path):
        return self._json("GET", path)

    def post(self, path, data):
        return self._json("POST", path, data)

    def create(self):
        self.post("/api/create", {"password": self.password})
        return self.get("/api/state")
