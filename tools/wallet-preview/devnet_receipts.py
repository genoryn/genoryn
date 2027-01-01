"""Windows desktop regression test with real wallets, proof, peer relay and CPU blocks.

After building kryptond, krypton-miner and krypton-wallet, run
    python -B tools/wallet-preview/devnet_receipts.py --bin target/debug
The three binaries are copied into a private temporary directory. The test only
reports durations, heights and counts. Devnet timings are not finality estimates.
"""

import argparse
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import secrets
from threading import Barrier
from time import perf_counter, sleep

from fixtures import BIN, Lab


STATUS = "/api/incoming-status"
STATE = "/api/state"
FEE = 2560


def check(test, label):
    if not test:
        raise RuntimeError(label)


def log(*values):
    print(*values, flush=True)


def wait_for(wallet, predicate, label, path=STATUS, timeout=60):
    deadline = perf_counter() + timeout
    while perf_counter() < deadline:
        status, data = wallet.request("GET", path)
        check(status in (200, 503), "unexpected response while waiting for " + label)
        if status == 200 and predicate(data):
            return data
        sleep(.1 if path == STATUS else .4)
    raise TimeoutError("waiting for " + label)


def synced(wallet, height):
    return wait_for(wallet, lambda s: s.get("unlocked") and not s.get("error")
                    and (s.get("synced_height") or 0) >= height, "wallet sync", STATE)


def receipt(wallet, active, txid, amount, before):
    def pending(data):
        check(data["network"] == "devnet" and data["active"]["id"] == active,
              "incorrect wallet context")
        if not data["ready"]:
            return False
        check(data["unlocked"] and data["balance"]["spendable"] == before
              and data["balance"]["total"] == before, "pending funds credited")
        rows = data["incoming"]
        if not rows:
            return False
        check(len(rows) == 1 and rows[0]["txid"] == txid and rows[0]["value"] == amount,
              "wrong or duplicate pending receipt")
        check(set(rows[0]) == {"txid", "value", "seen"} and rows[0]["seen"] > 0,
              "receipt exposed extra metadata")
        return True

    return wait_for(wallet, pending, "pending receipt")


def locked(wallet):
    s = wait_for(wallet, lambda _: True, "locked receipt status", timeout=5)
    check(not s["unlocked"] and not s["ready"] and not s["incoming"]
          and s["balance"] is None and s["synced_height"] is None, "status after lock")


def pay(wallet, address, amount, active):
    def gnr(n):
        return f"{n // 100_000_000}.{n % 100_000_000:08d}"
    return dict(to=address, amount=gnr(amount), fee=gnr(FEE),
                memo="Temporary receipt test", password=wallet.password, wallet_id=active)


def reject_changed_wallet(lab, payer, dest):
    before = payer.get(STATE)
    wrong = "deadbeef"
    check(before["active"]["id"] != wrong, "invalid switch test fixture")
    status, reply = payer.request("POST", "/api/send", pay(payer, dest, 100_000, wrong))
    check(status == 400 and "wallet changed, review the payment again" in reply["error"].lower(),
          "send approved for a different wallet was not rejected")
    after = payer.get(STATE)
    check(before["balance"] == after["balance"] and before["history"] == after["history"]
          and lab.info(0)["mempool"] == lab.info(1)["mempool"] == 0,
          "rejected send affected wallet or pool")
    log("PASS incorrect active wallet_id rejected before debit")


def verify(lab, node, proof, address, txid, amount, pending):
    report = lab.rpc(node, "/v1/verify-payment", dict(proof=proof, address=address))
    check(report["recipient_confirmed"] and report["recipient_verified"]
          and report["value"] == amount and report["txid"] == txid
          and report["pending"] is pending and (report["confirmations"] == 0) == pending,
          "peer could not verify exact recipient and value")


def first_commitment(lab, txid):
    # Transaction::encode_body writes version, transfer kind, anchor, two
    # nullifiers, then each output. The normal send pays its recipient first.
    raw = lab.rpc(0, "/v1/rawtx/" + txid, binary=True)
    check(raw == lab.rpc(1, "/v1/rawtx/" + txid, binary=True), "relay changed payment")
    start = 2 + 1 + 32 + 2 * 32
    check(raw[:3] == b"\x01\x00\x00" and len(raw) >= start + 32, "expected ordinary payment")
    return "note:" + raw[start:start+32].hex()


def lifecycle(lab, receiver, active, txid, amount, start):
    # A second wallet in the same process must never receive the first wallet's snapshot.
    other = receiver.post("/api/wallets/add", dict(
        name="Control", password=secrets.token_urlsafe(32), owner_password=receiver.password))["id"]
    receiver.post("/api/wallets/use", {"id": other})
    wait_for(receiver, lambda s: s.get("active", {}).get("id") == other, "wallet switch", STATE)
    control = wait_for(receiver, lambda s: s["ready"], "control wallet")
    check(control["active"]["id"] == other and not control["incoming"]
          and control["balance"]["total"] == 0, "cross-wallet receipt")
    receiver.post("/api/wallets/use", {"id": active})
    receipt(receiver, active, txid, amount, 0)
    receiver.post("/api/lock", {})
    locked(receiver)
    receiver.stop()
    receiver.start()
    locked(receiver)
    receiver.post("/api/unlock", {"password": receiver.password})
    receipt(receiver, active, txid, amount, 0)
    sleep(max(0, 20.25 - (perf_counter() - start)))
    receipt(receiver, active, txid, amount, 0)
    log("PASS wallet switch, lock, restart, pending only after 20 s")
    # A peer may forget its mempool on restart. Absence is never confirmation.
    lab.disconnect_peer()
    offline = wait_for(receiver, lambda s: s["stale"], "stale receipt expiry", timeout=75)
    check(not offline["ready"] and not offline["incoming"] and offline["balance"] is None
          and offline["synced_height"] is None, "stale preview while offline")
    lab.reconnect_peer()
    wait_for(receiver, lambda s: s["ready"] and s["balance"]["total"] == 0,
             "fresh status after reconnect")
    online = synced(receiver, lab.info()["height"])
    check(online["balance"]["total"] == 0 and len(online["incoming"]) <= 1,
          "credit or duplicate after peer reconnect")
    log("PASS receiver node offline and reconnected")


def transfer(lab, payer, receiver, node, miner, amount, first):
    height = lab.info()["height"]
    src = synced(payer, height)
    dest = synced(receiver, height)
    available = dest["balance"]["spendable"]
    check(available == dest["balance"]["total"], "unsettled test baseline")
    active = dest["active"]["id"]
    wait_for(receiver, lambda s: s["ready"] and s["active"]["id"] == active
             and s["synced_height"] == height and not s["incoming"]
             and s["balance"]["spendable"] == available, "fresh pre-payment status")
    start = perf_counter()
    result = payer.post("/api/send", pay(payer, dest["address"], amount, src["active"]["id"]))
    sent = perf_counter()
    txid = result["txid"]
    check(not result["unconfirmed"], "sender node did not accept payment")
    data = receipt(receiver, active, txid, amount, available)
    now = perf_counter()
    log(f"Submit {sent-start:.3f}s, detected {now-start:.3f}s from send, "
        f"{now-sent:.3f}s after submit, mode {data['mode']}")
    note = first_commitment(lab, txid)
    proof = payer.post("/api/proof", {"txid": txid, "wallet": src["short"]})["proof"]
    verify(lab, node, proof, dest["address"], txid, amount, True)
    for peer in (0, 1):
        row = lab.rpc(peer, "/v1/tx/" + txid)
        check(row["status"] == "pending" and row["fee"] == FEE, "unexpected pending payment")
    if first:
        status, error = receiver.request("POST", "/api/send",
                                         pay(receiver, src["address"], 100_000, active))
        check(status == 400 and "insufficient" in error["error"].lower(),
              "early spend not rejected for insufficient funds")
        check(lab.info(0)["mempool"] == lab.info(1)["mempool"] == 1, "extra payment submitted")
        lifecycle(lab, receiver, active, txid, amount, start)
    check(lab.info()["height"] == height, "unexpected mining while pending")

    for _ in range(3):
        height = lab.mine(miner, 1)
        if lab.rpc(0, "/v1/tx/" + txid)["status"] == "confirmed":
            break
    else:
        raise RuntimeError("payment still not included after three blocks")
    verify(lab, node, proof, dest["address"], txid, amount, False)
    before = src["balance"]["total"]
    after = synced(payer, height)
    paid = synced(receiver, height)
    out_rows = [h for h in after["history"] if h["txid"] == txid]
    in_rows = [h for h in paid["history"] if h["txid"] == note]
    check(len(out_rows) == len(in_rows) == 1 and out_rows[0]["height"] == in_rows[0]["height"]
          and out_rows[0]["amount"] == -amount-FEE and out_rows[0]["fee"] == FEE
          and in_rows[0]["amount"] == amount, "commitment, fee or duplicate history mismatch")
    check(after["balance"]["total"] == before-amount-FEE
          and paid["balance"]["total"] == paid["balance"]["spendable"] == available+amount,
          "balance conservation failed")
    wait_for(receiver, lambda s: s["ready"] and s["active"]["id"] == active
             and not s["incoming"] and s["balance"]["spendable"] == available+amount,
             "settled status")
    check(lab.info(0)["mempool"] == lab.info(1)["mempool"] == 0, "pool not empty")
    log(f"PASS confirmed at height {height}, exact output commitment, amount and fee")


def concurrent_receipts(lab, a, b, miner):
    """Two independent payers owe equal amounts. B has funds for only one send."""
    c = lab.wallet("concurrent recipient", 1)
    c.create()
    height = lab.info()["height"]
    sources = {w: synced(w, height) for w in (a, b)}
    # A performs the ordinary two-source preflight against the same isolated
    # peer pair. B and C retain independent single-source loopback settings.
    nodes = sources[a]["settings"]["nodes"] + sources[b]["settings"]["nodes"]
    check(len(set(nodes)) == 2 and all(n.startswith("http://127.0.0.1:") for n in nodes),
          "expected local test sources")
    a.post("/api/settings", dict(sources[a]["settings"], nodes=nodes, password=a.password))
    check(a.get(STATE)["settings"]["nodes"] == nodes, "two-source preflight configuration")
    dest = synced(c, height)
    amount = 400_003
    cost = amount + FEE
    check(cost <= sources[b]["balance"]["spendable"] < 2 * cost, "invalid race funding")
    check(len({s["address"] for s in (*sources.values(), dest)}) == 3,
          "expected independent wallets")
    wait_for(c, lambda s: s["ready"] and s["synced_height"] == height
             and s["balance"]["total"] == 0, "clean receiving wallet")
    gate = Barrier(3, timeout=10)

    def submit(w):
        body = pay(w, dest["address"], amount, sources[w]["active"]["id"])
        gate.wait()
        return w.request("POST", "/api/send", body)

    start = perf_counter()
    with ThreadPoolExecutor(max_workers=3) as pool:
        first, *others = pool.map(submit, [a, b, b])
    successes = [r for code, r in others if code == 200]
    refused = [r for code, r in others if code == 400]
    check(first[0] == 200 and len(successes) == len(refused) == 1
          and "insufficient" in refused[0]["error"].lower(), "incorrect simultaneous spend handling")
    check(not first[1]["unconfirmed"] and not successes[0]["unconfirmed"], "missing node acceptance")
    ids = {a: first[1]["txid"], b: successes[0]["txid"]}
    check(len(set(ids.values())) == 2, "two senders produced the same transfer")

    def both(s):
        if not s["ready"]:
            return False
        check(s["balance"]["total"] == s["balance"]["spendable"] == 0, "early credit")
        rows = s["incoming"]
        check(len(rows) <= 2 and all(r["value"] == amount for r in rows)
              and len({r["txid"] for r in rows}) == len(rows), "duplicate or wrong receipt")
        return {r["txid"] for r in rows} == set(ids.values())

    wait_for(c, both, "two distinct equal receipts")
    log(f"PASS two equal receipts and one insufficient-funds rejection in {perf_counter()-start:.3f}s")
    wait_for(c, lambda s: len(s.get("incoming") or []) == 2, "normal wallet receipts", STATE)
    notes = {first_commitment(lab, tx) for tx in ids.values()}
    check(len(notes) == 2 and lab.info(0)["mempool"] == lab.info(1)["mempool"] == 2,
          "wrong concurrent transaction count")
    for _ in range(3):
        height = lab.mine(miner, 1)
        if lab.info(0)["mempool"] == lab.info(1)["mempool"] == 0:
            break
    for wallet, tx in ids.items():
        after = synced(wallet, height)
        entries = [r for r in after["history"] if r["txid"] == tx and r["height"]]
        check(len(entries) == 1 and entries[0]["fee"] == FEE
              and after["balance"]["total"] == sources[wallet]["balance"]["total"] - cost,
              "unexpected concurrent debit")
    final = synced(c, height)
    incoming = [h for h in final["history"] if h["txid"] in notes and h["amount"] == amount]
    check(len(incoming) == 2 and {row["txid"] for row in incoming} == notes
          and final["balance"]["total"] == final["balance"]["spendable"] == 2 * amount,
          "two distinct confirmed outputs were not credited once each")
    wait_for(c, lambda s: s["ready"] and not s["incoming"]
             and s["balance"]["spendable"] == 2 * amount, "concurrent receipt settlement")
    log(f"PASS two-source send, two unique notes, two fees, exact balance at height {height}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", type=Path, default=BIN)
    args = parser.parse_args()
    with Lab(args.bin) as lab:
        sender, receiver = lab.wallet("sender"), lab.wallet("receiver", 1)
        destination = sender.create()["address"]
        recipient = receiver.create()["address"]
        check(receiver.request("GET", STATUS, auth=False)[0] == 401, "unauthenticated status")
        # Keep later rewards out of transfer accounting. No other wallet uses this address.
        payout = lab.wallet("payout")
        miner = payout.create()["address"]
        payout.stop()
        log("Two local Devnet nodes, two ordinary wallets. Mining initial payout.")
        lab.mine(destination, 4)
        # First reward at height 1 pays after four blocks, then matures after two.
        lab.mine(miner, 3)
        funded = synced(sender, lab.info()["height"])
        check(funded["balance"]["spendable"] > 1_000_007 + FEE, "missing mature payout")
        log("Mature funding at height", funded["synced_height"])
        reject_changed_wallet(lab, sender, recipient)
        transfer(lab, sender, receiver, 1, miner, 1_000_007, True)
        transfer(lab, receiver, sender, 0, miner, 400_003, False)
        concurrent_receipts(lab, sender, receiver, miner)
        check(lab.info()["tip"] == lab.info(1)["tip"], "divergent final tips")
    check(not lab.root.exists(), "temporary directory still present")
    log("PASS two-way native transfers, peer sync and cleanup")


if __name__ == "__main__":
    main()
