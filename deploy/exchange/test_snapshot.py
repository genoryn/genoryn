import hashlib
import unittest
from unittest.mock import patch

import snapshot


class CacheTest(unittest.TestCase):
    def setUp(self):
        self.row = dict(id="1" * 32, side="sell_gnr", gnr=100, sats=20, expires=1350,
                        network="mainnet", btc_network="main", listed=100, backed=True,
                        online=True, key="not exported", nonce=211)

    def get(self, **change):
        return snapshot.book(dict(offers=[dict(self.row, **change)], now=1100), 1100)["offers"]

    def test_before_expiry(self):
        self.assertEqual(len(self.get()), 1)
        self.assertFalse(self.get(expires=1100))
        self.assertFalse(self.get(network="devnet"))
        self.assertFalse(self.get(btc_network="regtest"))
        self.assertFalse(self.get(listed=2112))

    def test_backing(self):
        self.assertFalse(self.get(backed=None))
        self.assertFalse(self.get(side="buy_gnr"))
        self.assertFalse(self.get(side="buy_gnr", deposited=1))
        self.assertTrue(self.get(side="buy_gnr", deposited=True))
        self.assertFalse(self.get(online=None)[0]["online"])

    def test_numeric_bounds(self):
        for n in (False, -1, 0, 2**53, 1.5, "100"):
            self.assertFalse(self.get(sats=n))
        self.assertFalse(self.get(id="0"*31+"!"))
        self.assertNotIn("min", self.get(auto=dict(min=100))[0])

    def test_minimisation(self):
        self.assertEqual(set(self.get()[0]), set("id side gnr sats listed expires online".split()))

    def test_stale_or_repeated(self):
        for when in (1100, 890):
            with self.assertRaises(ValueError):
                snapshot.book(dict(offers=[self.row] * (2 if when==1100 else 1), now=when), 1100)

    def test_history(self):
        h = hashlib.sha256(bytes(32)).hexdigest()
        item = dict(at=900, gnr=100, sats=20, paid_sats=12, confirmed=True, confirmations=1,
                    verified=True, hash=h, claim=dict(txid="e"*64, secret="0"*64))
        def run(*items):
            page = dict(offset=0, more=False, swaps=list(items), now=1000)
            with patch.object(snapshot, "read", return_value=page):
                return snapshot.history(1000)
        for change in [dict(hash="c"*64), dict(verified=False), dict(paid_sats=0),
                       dict(confirmations=0), dict(at=1100)]:
            self.assertFalse(run(dict(item, **change)))
        self.assertEqual(run(item, item), [dict(at=900, gnr=100, sats=20, tx="e"*64)])


if __name__ == "__main__":
    unittest.main()
