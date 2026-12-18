"""Public, fixed-path exchange cache. No key, no request input and no order submission."""
import hashlib
import json
import os
from pathlib import Path
import re
import tempfile
import time
from urllib.request import HTTPRedirectHandler, ProxyHandler, build_opener

OUT = Path("/var/lib/genoryn-board")
FX = Path("/var/lib/genoryn-public-rates/rates.json")
MAX = 2**53 - 1


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


HTTP = build_opener(ProxyHandler({}), NoRedirect())


def read(path):
    with HTTP.open("http://127.0.0.1:30334/v1/swap/" + path, timeout=4) as r:
        data = r.read(8_388_609)
        if r.status != 200 or len(data) > 8_388_608:
            raise ValueError("invalid response")
        return json.loads(data)


def amount(n):
    return type(n) is int and 0 < n <= MAX


def valid_id(x, size=32):
    return isinstance(x, str) and len(x) == size and bool(re.fullmatch("[0-9a-f]+", x))


def fresh(at, now, age=45):
    return amount(at) and now-age <= at <= now+10


def select(row, keys):
    return {k: row[k] for k in keys.split()}


def book(source, now):
    if not fresh(source["now"], now):
        raise ValueError("stale board")
    offers, seen = [], set()
    for o in source["offers"]:
        if not (valid_id(o.get("id")) and amount(o.get("gnr")) and amount(o.get("sats"))
                and o.get("network") == "mainnet" and o.get("btc_network") == "main"
                and amount(o.get("expires")) and o["expires"] > now and amount(o.get("listed"))
                and o["listed"] <= now + 10 and o.get("side") in ("buy_gnr", "sell_gnr")
                and o.get("backed" if o["side"] == "sell_gnr" else "deposited") is True):
            continue
        if o["id"] in seen:
            raise ValueError("duplicate order")
        seen.add(o["id"])
        item = select(o, "id side gnr sats listed expires")
        item["online"] = o.get("online") is True
        rule = o.get("auto")
        if isinstance(rule, dict) and amount(rule.get("min")) and 7680 <= rule["min"] <= o["gnr"]:
            item["min"] = rule["min"]
        offers.append(item)
    pending = [select(x, "id side gnr sats since") for x in source.get("in_progress", [])
               if valid_id(x.get("id")) and x.get("side") in ("buy_gnr", "sell_gnr") and all(amount(x.get(k)) for k in ("gnr","sats","since"))]
    return {"offers": offers, "pending": pending, "issued": source.get("issued") if amount(source.get("issued")) else None}


def history(now):
    rows, seen = [], set()
    for offset in range(0, 2000, 200):
        d = read("history?verified=true&limit=200&offset=" + str(offset))
        if not fresh(d["now"], now, 120) or d["offset"] != offset:
            raise ValueError("history time or cursor")
        for s in d["swaps"]:
            tx = (s.get("claim") or {}).get("txid")
            secret = (s.get("claim") or {}).get("secret")
            if (s.get("verified") is not True or not valid_id(tx, 64) or tx in seen
                    or not valid_id(secret, 64) or not amount(s.get("confirmations"))
                    or hashlib.sha256(bytes.fromhex(secret)).hexdigest() != s.get("hash")
                    or not all(amount(s.get(k)) for k in ("at","gnr","sats","paid_sats"))
                    or s["at"] > now + 10):
                continue
            seen.add(tx)
            rows.append(dict(select(s,"at gnr sats"), tx=tx))
        if not d["more"]:
            break
    return sorted(rows, key=lambda x:(x["at"], x["tx"]))


def snapshot(previous=None):
    b, m = read("offers"), read("market")
    now = int(time.time())
    if not fresh(m["now"], now) or not fresh(m["price_at"], now, 180):
        raise ValueError("stale market")
    data = book(b, now)
    keys = "algorithm status market_status price reference_price priced freshness_secs change_24h depth confidence_score"
    data.update(now=now, market=select(m["market"], keys), price_scaled=m["price_scaled"], price_at=m["price_at"])
    recent = next((s.get("hash") for s in m["recent"] if s.get("verified") is True), None)
    if previous and previous[0] == recent and fresh(previous[1], now, 60):
        cached = previous
    else:
        cached = (recent, now, history(now))
    data["trades"] = cached[2]
    try:
        fx = json.loads(FX.read_bytes())["current"]
        if fresh(fx["time"],now,1800) and type(fx["USD"]) in (float, int) and 0 < fx["USD"] < 1e9:
            data["fx"] = select(fx, "time USD")
    except (ValueError, OSError, KeyError, TypeError):
        pass
    return data, cached


def save(data):
    payload = json.dumps(data, separators=(",", ":"), allow_nan=False).encode()
    with tempfile.NamedTemporaryFile(dir=OUT, delete=False) as f:
        f.write(payload)
        f.flush()
        os.fchmod(f.fileno(), 0o644)
    os.replace(f.name, OUT / "exchange-snapshot.json")


if __name__ == "__main__":
    cache = None
    while True:
        try:
            current, cache = snapshot(cache)
            save(current)
        except Exception as error:
            print("No update", type(error).__name__, flush=True)
        time.sleep(4)
