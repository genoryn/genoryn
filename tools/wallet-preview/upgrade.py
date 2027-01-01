"""Offline Windows 1.0.86 -> 1.0.87 profile and pending-payment rehearsal.

Requires Python 3.11+, psutil, an authenticated 1.0.86 portable distribution and
the newly built Windows desktop executable. Creates disposable Devnet profiles.
No online release discovery, installer, registry edits, shortcuts or signing.
"""

import argparse
from contextlib import ExitStack, contextmanager, suppress
from hashlib import sha256
from ipaddress import ip_address
import json
import os
from pathlib import Path
import socket
import sys
import tempfile
from threading import Event, Thread
from zipfile import ZipFile

import psutil

from devnet_receipts import FEE, STATE, STATUS, check, locked, log, pay, synced, verify, wait_for
from fixtures import HOST, Lab, Wallet

ROOT = Path(__file__).resolve().parents[2]
OUT = ROOT / "target" / "upgrade-lab"
sys.path.insert(0, str(ROOT / "tools" / "release"))
from package_wallet import verified_assets

OLD = "1.0.86"
NEW = "1.0.87"
OLD_ZIP = f"genoryn-krypton-{OLD}-windows-x64-portable.zip"
OLD_SHA = "f634e68f6d5d35f5e41903b61df326fb2ffa0c077d710369cbf6379166cb92ed"
EXE = "krypton-wallet.exe"
ENGINES = ("kryptond.exe", "krypton-miner.exe")
AMOUNT = 1_000_007


def digest(file):
    return sha256(file.read_bytes()).hexdigest()


def baseline(folder, verifier, stage):
    hashes = verified_assets(folder, verifier, [OLD_ZIP])
    check(hashes[OLD_ZIP] == OLD_SHA, "unexpected legacy portable hash")
    with ZipFile(folder / OLD_ZIP) as archive:
        for name in (EXE, *ENGINES):
            path = f"genoryn-krypton-{OLD}/{name}"
            check(archive.namelist().count(path) == 1, "unexpected legacy archive layout")
            (stage / name).write_bytes(archive.read(path))
    log("PASS old release signature and pinned portable SHA256")


@contextmanager
def observe(directory, report):
    """Inspect only this test's temporary descendants. Never write socket addresses."""
    parent = psutil.Process()
    done = Event()
    errors = []
    report.update(tcp_snapshots=0, loopback_entries=0, off_host_entries=0)

    def watch():
        try:
            while not done.wait(.15):
                report["tcp_snapshots"] += 1
                for child in parent.children():
                    with suppress(psutil.NoSuchProcess):
                        if Path(child.exe()).parent != directory:
                            continue
                        read = getattr(child, "net_connections", None) or child.connections
                        for conn in read(kind="tcp"):
                            if not conn.raddr and conn.status != psutil.CONN_LISTEN:
                                continue
                            if not all(not a or ip_address(a.ip).is_loopback
                                       for a in (conn.laddr, conn.raddr)):
                                report["off_host_entries"] += 1
                                child.terminate()
                                raise RuntimeError("non-loopback connection")
                            report["loopback_entries"] += 1
        except Exception as exc:
            errors.append(exc)

    thread = Thread(target=watch, daemon=True)
    thread.start()
    try:
        yield
    finally:
        done.set()
        thread.join()
        if errors:
            raise errors[0]
        check(report["loopback_entries"] > 0, "TCP observation unavailable")


def temporary_wallet(stack, lab, name, node, proxy):
    # The previous release can check FX and updates even in Devnet. Reserve
    # a non-listening loopback port as its rejecting SOCKS upstream from startup.
    folder = lab.root / name
    w = Wallet(lab, folder, node)
    stack.callback(w.stop)
    config = folder / "GenorynKrypton" / "devnet" / "wallet-settings.json"
    settings = json.loads(config.read_text(encoding="utf-8"))
    settings.update(proxy=proxy, auto_update=True, auto_update_chosen=True)
    config.write_text(json.dumps(settings), encoding="utf-8")
    return w


def start(w, version):
    w.start()
    state = w.get(STATE)
    check(state["version"] == version and state["network"] == "devnet"
          and state["proxy_active"] and state["settings"]["auto_update"]
          and not state["unlocked"], "unexpected startup state")
    return state


def unlock(w):
    w.post("/api/unlock", {"password": w.password})


def history(state):
    # The 1.0.87 UI adds a per-process notification label. No such label is
    # saved to the wallet, and its value is deliberately fresh after restart.
    return [{k: v for k, v in row.items() if k != "notice"} for row in state["history"]]


def exercise(stage, candidate, report):
    with ExitStack() as stack:
        blocker = stack.enter_context(socket.socket())
        blocker.setsockopt(socket.SOL_SOCKET, socket.SO_EXCLUSIVEADDRUSE, 1)
        blocker.bind((HOST, 0))
        proxy = f"socks5h://{HOST}:{blocker.getsockname()[1]}"
        lab = stack.enter_context(Lab(stage))
        stack.enter_context(observe(lab.bin_dir, report))
        payer = temporary_wallet(stack, lab, "payer", 0, proxy)
        receiver = temporary_wallet(stack, lab, "receiver", 1, proxy)
        payout = temporary_wallet(stack, lab, "mining", 0, proxy)
        wallets = (payer, receiver, payout)
        addresses = []
        for w in wallets:
            check(not start(w, OLD)["exists"], "expected fresh profile")
            addresses.append(w.create()["address"])
            w.stop()
        check(len(set(addresses)) == len(wallets), "profiles must be independent")
        source, destination, miner = addresses
        log("PASS independent legacy wallet creation under private Devnet profiles")
        lab.mine(source, 4)
        height = lab.mine(miner, 3)
        start(payer, OLD)
        unlock(payer)
        before = synced(payer, height)
        check(before["address"] == source and before["balance"]["spendable"] > AMOUNT + FEE,
              "legacy funding mismatch")
        sent = payer.post("/api/send", pay(payer, destination, AMOUNT, before["active"]["id"]))
        tx = sent["txid"]
        check(not sent["unconfirmed"], "legacy transfer not acknowledged")
        pending = wait_for(payer, lambda s: (s.get("balance") or {}).get("sending") == AMOUNT + FEE,
                           "legacy pending debit", STATE)
        proof = payer.post("/api/proof", {"txid": tx, "wallet": before["short"]})["proof"]
        verify(lab, 0, proof, destination, tx, AMOUNT, True)
        token = payer._token
        payer.stop()
        log("PASS pending payment persisted before offline upgrade")

        # Substitute just the copied program. All wallet files live in separate
        # temporary profiles, and no candidate installer or installed app is run.
        protected = [lab.bin_dir / name for name in ENGINES]
        for w in wallets:
            data = w._folder / "GenorynKrypton" / "devnet"
            protected.extend((data / "wallet.krypton", data / "wallet-settings.json"))
        original = [digest(path) for path in protected]
        target = lab.bin_dir / EXE
        report["old_wallet_sha256"] = digest(target)
        new = target.with_suffix(".new")
        new.write_bytes(candidate)
        new.replace(target)
        check(digest(target) == report["candidate_sha256"], "candidate copy changed")
        check([digest(path) for path in protected] == original, "profile or engine changed")
        current = start(payer, NEW)
        check(current["exists"] and current["address"] is None
              and current["balance"] is None and token != payer._token, "session not reset")
        locked(payer)
        check(payer.request("GET", STATUS, auth=False)[0] == 401, "unauthorized status")
        unlock(payer)
        restored = synced(payer, height)
        check(restored["active"]["id"] == before["active"]["id"]
              and restored["address"] == source, "legacy wallet identity changed")
        check(restored["balance"] == pending["balance"], "legacy wallet balance changed")
        check(history(restored) == history(pending), "legacy wallet history changed")
        check(restored["settings"]["nodes"] == before["settings"]["nodes"]
              and restored["settings"]["mode"] == before["settings"]["mode"],
              "connection settings changed")
        check(payer.post("/api/proof", {"txid": tx, "wallet": before["short"]})["proof"] == proof,
              "payment proof changed after upgrade")
        log("PASS new version starts locked, old password, identity, balance, history and proof")
        start(receiver, NEW)
        locked(receiver)
        unlock(receiver)
        seen = wait_for(receiver, lambda s: s.get("incoming"), "pending payment rediscovery", STATE)
        check(seen["address"] == destination and seen["balance"]["spendable"] == 0
              and [(i["txid"], i["value"]) for i in seen["incoming"]] == [(tx, AMOUNT)],
              "wrong or duplicate pending receipt")
        for _ in range(3):
            height = lab.mine(miner, 1)
            if lab.rpc(0, "/v1/tx/" + tx)["status"] == "confirmed":
                break
        verify(lab, 1, proof, destination, tx, AMOUNT, False)
        paid = synced(receiver, height)
        after = synced(payer, height)
        check(paid["balance"]["spendable"] == AMOUNT and not paid["incoming"]
              and after["balance"]["total"] == before["balance"]["total"] - AMOUNT - FEE
              and not after["balance"]["sending"], "incorrect settlement after upgrade")
        check(sum(h["txid"] == tx for h in after["history"]) == 1
              and sum(h["amount"] == AMOUNT for h in paid["history"]) == 1,
              "duplicate payment after upgrade")
        payer.stop()
        start(payer, NEW)
        locked(payer)
        unlock(payer)
        final = synced(payer, height)
        check(final["balance"] == after["balance"] and history(final) == history(after)
              and final["address"] == source, "second restart changed settled state")
        report.update(height=height, payment_units=AMOUNT, fee_units=FEE,
                      preserved_programs=list(ENGINES))
        log("PASS exact settlement, one fee and second restart")
    check(not lab.root.exists(), "disposable profiles not cleaned")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--old-dir", required=True, type=Path)
    parser.add_argument("--verifier", required=True, type=Path)
    parser.add_argument("--new-wallet", required=True, type=Path)
    args = parser.parse_args()
    check(os.name == "nt", "Windows test only")
    check(args.new_wallet.name == EXE, "select a desktop executable, never a setup program")
    candidate = args.new_wallet.read_bytes()
    report = dict(previous=OLD, candidate=NEW, portable_sha256=OLD_SHA,
                  candidate_sha256=sha256(candidate).hexdigest(),
                  scope="offline desktop profile migration on isolated Devnet",
                  online_update=False, installer_started=False)
    OUT.mkdir(parents=True, exist_ok=True)
    tempfile.tempdir = str(OUT)
    with tempfile.TemporaryDirectory(prefix="legacy-") as temp:
        stage = Path(temp)
        baseline(args.old_dir.resolve(), args.verifier.resolve(), stage)
        exercise(stage, candidate, report)
    report["result"] = "pass"
    path = OUT / "upgrade.json"
    path.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    log("PASS temporary data removed. TCP snapshots", report["tcp_snapshots"],
        "off host", report["off_host_entries"])


if __name__ == "__main__":
    main()
