"""Mixed-version Windows Devnet test. No RPC, keys or wallet paths are taken as input.

Run from the repository root with Python 3.11+ and psutil installed. The old
engine is pinned to the signed 1.0.81 portable archive. See tools/compat/README.md
for the offline build and commands.
"""
import hashlib
import http.client
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import socket
import statistics
import subprocess
import sys
import tempfile
import time
import tomllib
import zipfile
from contextlib import contextmanager
from decimal import Decimal

import psutil

BASE = Path(__file__).resolve().parents[2]
OUT = BASE / "target/qa82/devnet"
BUILD = BASE / "target/qa82/compat-build/release"
PORTABLE = BASE / "target/release-1.0.81/final/out/genoryn-krypton-1.0.81-windows-x64-portable.zip"
PIN = "1775c973ff1afc2414414f7c615a12932fb18a142186eb98876111df7dd6ec37"
CURRENT = tomllib.loads((BASE / "Cargo.toml").read_text("utf-8"))["workspace"]["package"]["version"]
VERSIONS = {"old": "1.0.71", "candidate": CURRENT}
NODE, MINER, CLI = "kryptond.exe", "krypton-miner.exe", "krypton-wallet-cli.exe"
HOST = "127.0.0.1"
UNIT = 100_000_000
FEE = 10_000


def require(condition, detail):
    if not condition:
        raise RuntimeError(detail)


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def compile_restore():
    # Use the exact libraries in the candidate CLI build. No package resolution.
    libs = {}
    for line in (OUT / "build.jsonl").read_text("utf-8-sig").splitlines():
        item = json.loads(line)
        crate = item.get("target", {}).get("name")
        if crate in ("krypton_wallet_core", "krypton_core", "krypton_crypto"):
            for f in item["filenames"]:
                path = Path(f).resolve(strict=True)
                if path.suffix == ".rlib":
                    require(path.parent == BUILD / "deps", "unexpected library directory")
                    require(crate not in libs, "ambiguous candidate library")
                    libs[crate] = path
    require(len(libs) == 3, "candidate build.jsonl incomplete")
    rust = ["rustc", "--edition=2024", "-Clto=thin", "-Ccodegen-units=1", "-Copt-level=2",
            "-Cstrip=symbols", "-L", f"dependency={BUILD / 'deps'}"]
    for crate, path in sorted(libs.items()):
        rust += ["--extern", f"{crate}={path}"]
    subprocess.run([*rust, "-o", OUT / "restore.exe", Path(__file__).with_name("recover.rs")],
                   check=True, timeout=120)


def environment(root):
    # Do not inherit proxy settings, external service URLs or real wallet settings.
    env = {k: os.environ[k] for k in ("SYSTEMROOT", "WINDIR", "SYSTEMDRIVE") if k in os.environ}
    env["PATH"] = str(Path(env["SYSTEMROOT"]) / "System32")
    env.update({k: str(root) for k in ("HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "TMP", "TEMP")})
    env.update(KRYPTON_NETWORK="devnet", NO_PROXY="*", RUST_LOG="off", RAYON_NUM_THREADS="2",
               TOKIO_WORKER_THREADS="2")
    return env


def run(command, env, root, *, discard=False, data=b"", timeout=150):
    # Never print raw wallet responses, credentials or commands on failure.
    try:
        p = subprocess.run(command, input=data, env=env, cwd=root, timeout=timeout,
                           stdout=subprocess.DEVNULL if discard else subprocess.PIPE,
                           stderr=subprocess.DEVNULL, creationflags=subprocess.CREATE_NO_WINDOW)
    except subprocess.TimeoutExpired:
        raise RuntimeError(f"{Path(command[0]).name} timed out") from None
    require(p.returncode == 0, f"{Path(command[0]).name} exited {p.returncode}")
    return p.stdout


def stage(root):
    sums = PORTABLE.with_name("SHA256SUMS")
    verified = run([BUILD / "krypton-release.exe", "verify", BASE / "docs/release-key.pub",
                    sums, sums.with_suffix(".sig")], environment(root), root)
    require(verified.strip() == b"OK: valid ML-DSA-87 + SLH-DSA-SHAKE-256s signature",
            "baseline release signature check failed")
    checksums = sums.read_text("utf-8").splitlines()
    require(checksums.count(f"{PIN}  {PORTABLE.name}") == 1, "missing signed baseline checksum")
    require(digest(PORTABLE) == PIN, "baseline archive differs from reviewed release")
    metrics = {}
    for kind, version in VERSIONS.items():
        folder = root / kind
        folder.mkdir()
        metrics[kind] = {}
        for name in (NODE, CLI, MINER):
            path = folder / name
            if kind == "old":
                with zipfile.ZipFile(PORTABLE) as z:
                    blob = z.read("genoryn-krypton-1.0.81/" + name)
            else:
                blob = (BUILD / name).read_bytes()
            path.write_bytes(blob)
            actual = run([path, "--version"], environment(root), root).decode().strip().split()
            require(actual[-1] == version, f"wrong {kind} {name} version")
            metrics[kind][name] = {"bytes": len(blob), "sha256": digest(path)}
    return metrics


def reserve():
    sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    sock.setsockopt(socket.SOL_SOCKET, socket.SO_EXCLUSIVEADDRUSE, 1)
    sock.bind((HOST, 0))
    return sock


def wait_for(test, message, timeout=70, poll=.08):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if test():
            return
        time.sleep(poll)
    raise RuntimeError(f"timeout: {message}")


def stop(p):
    if p.poll() is None:
        p.terminate()
        p.wait(timeout=10)


class Node:
    def __init__(self, root, folder, kind, proc, rpc, p2p):
        self.root, self.folder, self.kind, self.proc = root, folder, kind, proc
        self.rpc, self.p2p = rpc, p2p
        self.url = f"http://{HOST}:{rpc}"

    def raw(self, path):
        require(self.proc.poll() is None, "test node exited")
        c = http.client.HTTPConnection(HOST, self.rpc, timeout=5)
        try:
            c.request("GET", "/v1/" + path)
            response = c.getresponse()
            require(response.status == 200, f"Devnet RPC status {response.status}")
            return response.read(8 << 20)
        finally:
            c.close()

    def get(self, path):
        return json.loads(self.raw(path))

    def info(self):
        state = self.get("info")
        require(state["network"] == "devnet" and state["chain_id"] == "genoryn-krypton-devnet-1"
                and state["version"] == "kryptond/" + VERSIONS[self.kind], "unexpected node identity")
        return state

    def sample(self):
        p = psutil.Process(self.proc.pid)
        with p.oneshot():
            cpu = p.cpu_times()
            mem = p.memory_info()
            return {"cpu_seconds": round(cpu.system + cpu.user, 3),
                    "peak_working_set": mem.peak_wset, "db_bytes": (self.folder / "chain.redb").stat().st_size,
                    "height": self.info()["height"]}

    def tip(self):
        state = self.info()
        return {k: state[k] for k in ("genesis", "height", "tip", "difficulty", "cumulative_work",
                                       "supply", "reward_pool", "note_count", "note_root")}


@contextmanager
def node(root, folder, kind, report, peer=None):
    data_dir = root / folder
    with reserve() as rpc_sock, reserve() as p2p_sock:
        rpc, p2p = rpc_sock.getsockname()[1], p2p_sock.getsockname()[1]
        args = [root / kind / NODE, "--network", "devnet", "--no-seeds", "--data-dir", data_dir,
                "--rpc", f"{HOST}:{rpc}", "--listen", f"{HOST}:{p2p}", "--api-extension", "none",
                "--max-outbound", "1" if peer else "0"]
        if peer:
            peer.info()
            args += ["--peer", f"{HOST}:{peer.p2p}"]
    started = time.perf_counter()
    p = subprocess.Popen(args, env=environment(root), cwd=root, stdin=subprocess.DEVNULL,
                         stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                         creationflags=subprocess.CREATE_NO_WINDOW)
    n = Node(root, data_dir, kind, p, rpc, p2p)
    try:
        def owned():
            require(p.poll() is None, "Devnet startup failed")
            listening = {a.laddr for a in psutil.Process(p.pid).net_connections(kind="tcp")
                         if a.status == psutil.CONN_LISTEN}
            return listening == {(HOST, rpc), (HOST, p2p)}
        wait_for(owned, "own loopback listeners", 30, poll=.01)
        height = n.info()["height"]
        metrics = {"version": kind, "initial_height": height,
                   "ready_ms": round(1000 * (time.perf_counter() - started), 2)}
        if peer:
            wait_for(lambda: n.info()["peers"] == peer.info()["peers"] == 1, "two Devnet peers")
            wait_for(lambda: n.tip() == peer.tip(), "peer sync")
            metrics["startup_and_sync_ms"] = round(1000 * (time.perf_counter() - started), 2)
        yield n
        metrics.update(n.sample())
        report["nodes"].append(metrics)
    finally:
        stop(p)


def mine(n, address, blocks):
    require(address.startswith("dgnr1"), "non-Devnet miner destination")
    goal = n.info()["height"] + blocks
    cmd = [n.root / n.kind / MINER, "--node", n.url, "--address", address, "--backend", "cpu",
           "--threads", "1", "--stdin-control", "--json"]
    p = subprocess.Popen(cmd, env=environment(n.root), cwd=n.root, stdin=subprocess.PIPE,
                         stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                         creationflags=subprocess.CREATE_NO_WINDOW)
    try:
        def ready():
            require(p.poll() is None, "Devnet miner ended early")
            return n.info()["height"] >= goal
        # The production miner waits between submissions. Real proof of work is
        # stochastic even at Devnet difficulty, especially for the first payout.
        wait_for(ready, "Devnet blocks", 600)
        p.stdin.write(b"stop\n")
        p.stdin.close()
        require(p.wait(timeout=20) == 0, "miner did not shut down cleanly")
    finally:
        stop(p)


class Fixture:
    def __init__(self, n, label):
        self.path = n.root / (label + ".wallet")
        self.env = dict(environment(n.root), KRYPTON_FAST_KDF="1",
                        KRYPTON_WALLET_PASSWORD="disposable-devnet-" + secrets.token_urlsafe(24))
        self.cli(n, "new")
        self.address = self.cli(n, "address").strip().splitlines()[-1]
        require(self.address.startswith("dgnr1"), "wrong fixture network")

    def cli(self, n, op, *args):
        n.info()
        cmd = [n.root / n.kind / CLI, "--network", "devnet", "--wallet", self.path,
               "--node", n.url, op, *args]
        # 'new' normally prints the seed. Discard everything at the OS boundary.
        result = run(cmd, self.env, n.root, discard=(op == "new"))
        return result.decode() if result else ""

    def balance(self, n):
        output = self.cli(n, "balance")
        values = {key: int(Decimal(amount) * UNIT) for key, amount in
                  re.findall(r"(?m)^(spendable|pending|immature|total)\s+(\d+\.\d+) GNR", output)}
        require(len(values) == 4, "incomplete balance")
        return values

    def send(self, n, recipient, amount, memo):
        def coins(value):
            return f"{value // UNIT}.{value % UNIT:08}"
        output = self.cli(n, "send", recipient.address, coins(amount), "--fee", coins(FEE), "--memo", memo)
        txid = re.fullmatch(r"sent: ([0-9a-f]{64})", output.strip())
        require(txid, "transaction not created")
        return txid.group(1)

    def restore(self, n, memo):
        expected = self.balance(n)
        source = self.path
        encrypted = run([OUT / "restore.exe"], self.env, n.root, data=source.read_bytes())
        self.path = source.with_suffix(".restored")
        try:
            with self.path.open("xb") as saved:
                saved.write(encrypted)
            require(self.cli(n, "address").strip().splitlines()[-1] == self.address,
                    "recovered address changed")
            require(not self.cli(n, "history").strip(), "recovery retained a preloaded history")
            require(self.balance(n) == expected, "rescan balance differs")
            require(memo in self.cli(n, "history"), "incoming memo not reconstructed")
        finally:
            self.path = source


def compare(a, b, alice, bob, sends):
    wait_for(lambda: a.tip() == b.tip(), "shared tip")
    expected = a.tip()
    height = expected["height"]
    blocks = [a.get(f"block/{h}") for h in range(1, height + 1)]
    raw = [a.raw(f"rawblock/{h}") for h in range(height + 1)]
    require(all(b.raw(f"rawblock/{h}") == block for h, block in enumerate(raw)),
            "raw history differs across versions")
    require(blocks == [b.get(f"block/{h}") for h in range(1, height + 1)],
            "reconstructed payouts or transaction history differ")
    require(all(block["subsidy"] == UNIT * 5 for block in blocks), "subsidy")
    require(expected["supply"] == UNIT * 5 * height, "issuance")
    paid = sum(p["value"] for block in blocks for p in block["payouts"])
    unpaid = a.get("miner/" + blocks[0]["miner"])["unpaid"]
    txs = [t for block in blocks for t in block["txs"]]
    require([(t["txid"], t["fee"]) for t in txs] == [(h, FEE) for h, _ in sends], "transaction IDs/fees")
    require(all(t["proof_bytes"] > 0 for t in txs), "missing spend proof")
    require(paid + expected["reward_pool"] + unpaid == expected["supply"] + len(sends) * FEE,
            "credited, paid and pooled rewards do not account for all issuance and fees")
    balances = [alice.balance(a), bob.balance(b)]
    require(balances == [alice.balance(b), bob.balance(a)], "wallet format compatibility")
    require(sum(v["total"] for v in balances) + expected["reward_pool"] + unpaid == expected["supply"],
            "fund conservation")
    require(balances[1]["total"] == sum(v for _, v in sends), "recipient delta")
    for wallet in (alice, bob):
        require(wallet.cli(a, "history") == wallet.cli(b, "history"), "encrypted history compatibility")
        require(wallet.cli(a, "address") == wallet.cli(b, "address"), "address compatibility")
    return {"height": height, "raw_history_bytes": sum(map(len, raw)), "paid_atoms": paid,
            "unpaid_atoms": unpaid, "pool_atoms": expected["reward_pool"], "issued_atoms": expected["supply"],
            "wallet_totals_atoms": [x["total"] for x in balances], "payments": len(txs)}


def measure(root, report, wallet, tip):
    # Both builds get the same closed database and a wallet with no checkpoints.
    # Alternate the order to limit bias from file cache and background tasks.
    master = root / "left" / "chain.redb"
    fresh = run([OUT / "restore.exe"], wallet.env, root, data=wallet.path.read_bytes())
    original = wallet.path
    sample = {"old": [], "candidate": []}
    for index, kind in enumerate(["old", "candidate", "candidate", "old"] * 2):
        label = f"sample-{index}"
        folder = root / label
        folder.mkdir()
        shutil.copyfile(master, folder / "chain.redb")
        wallet.path = folder / "scratch.wallet"
        wallet.path.write_bytes(fresh)
        trial = {"nodes": []}
        with node(root, label, kind, trial) as n:
            require(n.tip() == tip, "benchmark DB changed")
            start = time.perf_counter()
            total = wallet.balance(n)["total"]
            elapsed = round((time.perf_counter() - start) * 1000, 2)
            require(total == report["steps"][-1]["wallet_totals_atoms"][0], "benchmark rescan")
        row = trial["nodes"][0]
        row["wallet_rescan_ms"] = elapsed
        sample[kind].append(row)
    wallet.path = original
    report["samples"] = sample
    fields = ("ready_ms", "peak_working_set", "cpu_seconds", "wallet_rescan_ms", "db_bytes")
    report["median"] = {
        kind: {key: statistics.median(row[key] for row in rows) for key in fields}
        for kind, rows in sample.items()
    }


def fork_and_rejoin(root, report, alice, bob, sends, shared):
    # Extend the same closed database independently, then allow only the
    # isolated peers to meet. Check the old node rolls back its own shorter
    # branch, keeping the two payments from their common prefix.
    for name in ("fork-old", "fork-candidate"):
        (root / name).mkdir()
        shutil.copyfile(root / "left/chain.redb", root / name / "chain.redb")
    fork_block = f"rawblock/{shared['height'] + 1}"
    with node(root, "fork-old", "old", report) as old:
        require(old.tip() == shared, "old fork base")
        mine(old, alice.address, 1)
        losing = old.tip()
        first = old.raw(fork_block)
        alice.balance(old)
    with node(root, "fork-candidate", "candidate", report) as current:
        require(current.tip() == shared, "candidate fork base")
        mine(current, alice.address, losing["height"] - shared["height"] + 1)
        require(current.raw(fork_block) != first, "test did not produce distinct branches")
        for _ in range(4):
            if int(current.tip()["cumulative_work"]) > int(losing["cumulative_work"]):
                break
            mine(current, alice.address, 1)
        winner = current.tip()
        require(int(winner["cumulative_work"]) > int(losing["cumulative_work"]), "fork work")
        with node(root, "fork-old", "old", report, current) as old:
            require(old.tip() == winner, "old peer did not choose the higher-work chain")
            report["reorg"] = {"fork_height": shared["height"], "old_height": losing["height"],
                               "winner": compare(old, current, alice, bob, sends)}


def exercise(root):
    report = {"engines": stage(root), "version": VERSIONS, "nodes": [], "steps": []}
    with node(root, "left", "old", report) as old:
        require(old.info()["height"] == 0, "old node must start empty")
        alice = Fixture(old, "alpha")
        mine(old, alice.address, 8)
        # A very small initial share count can leave the first payout short.
        if alice.balance(old)["spendable"] < 25_000_000 + FEE:
            mine(old, alice.address, 5)
        with node(root, "right", "candidate", report, old) as current:
            bob = Fixture(current, "beta")
            sends = []
            report["steps"].append(compare(old, current, alice, bob, sends))
            for sender, target, src, dst, amount, memo in [
                (alice, bob, old, current, 25_000_000, "fixture-forward"),
                (bob, alice, current, old, 10_000_000, "fixture-return"),
            ]:
                require(sender.balance(src)["spendable"] >= amount + FEE, "fixture not spendable")
                txid = sender.send(src, target, amount, memo)
                wait_for(lambda: dst.info()["mempool"] == 1, "transaction relay across versions")
                mine(dst, alice.address, 2)
                sends.append((txid, amount if sender is alice else -amount - FEE))
                report["steps"].append(compare(old, current, alice, bob, sends))
                require(memo in target.cli(dst, "history"), "recipient history")
            alice.restore(current, "fixture-return")
            bob.restore(current, "fixture-forward")
            expected = old.tip()
            prior = [w.cli(old, "history") for w in (alice, bob)]
    # Simulate an abrupt stop, upgrade the older DB in place, then switch back.
    # Both DBs and both encrypted test wallets remain in the temporary directory.
    for kinds in [("candidate", "old"), ("old", "candidate")]:
        with node(root, "left", kinds[0], report) as left, node(root, "right", kinds[1], report) as right:
            require(left.tip() == right.tip() == expected, "database failed to reopen at the original tip")
            require(compare(left, right, alice, bob, sends) == report["steps"][-1], "state changed on restart")
            require([w.cli(right, "history") for w in (alice, bob)] == prior, "on-disk history changed")
    measure(root, report, alice, expected)
    fork_and_rejoin(root, report, alice, bob, sends, expected)
    return report


if __name__ == "__main__":
    require(sys.platform == "win32", "Windows portable compatibility test")
    compile_restore()
    with tempfile.TemporaryDirectory(prefix="pair-", dir=OUT) as temporary:
        result = exercise(Path(temporary))
    print(json.dumps(result, indent=2))
