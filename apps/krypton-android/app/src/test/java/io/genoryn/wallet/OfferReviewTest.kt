package io.genoryn.wallet

import org.junit.Assert.*
import org.junit.Test

class OfferReviewTest {
    private val id = "0123456789abcdef0123456789abcdef"
    private val now = 1800000000L
    private fun offer(
        at: Long = now, selected: String = id, network: String = "mainnet", btc: String = "main",
        online: Boolean = true, seen: Long = now, expires: Long = now + 3600, gnr: Long = 50000000000,
        sats: Long = 160000, side: String = "sell_gnr", backed: Boolean = true, deposited: Boolean = false
    ) = OfferReview.checked(now, at, selected, id, network, btc, online, seen, expires, gnr,
        sats, side, backed, deposited)

    @Test fun canonicalOffersAreNotPaymentAddresses() {
        for (base in listOf("https://genoryn.io/exchange", "https://genoryn.exchange/", "https://genoryn.trade/")) {
            val raw = "$base#offer=$id"
            assertEquals(id, OfferReview.id(raw))
            assertNull(WalletFormat.scannedAddress(raw))
            for (bad in listOf(raw + "&pay=1", raw + "\n", raw.dropLast(1), raw + "f",
                raw.replace(id, id.uppercase()), raw.replace("https:", "http:"),
                raw.replace("#", "?a=1#"), raw.replace("#", "%23"), raw.replace("genoryn.", "genoryn.io@"),
                raw.replace("genoryn.", "genoryn.evil."))) assertNull(bad, OfferReview.id(bad))
        }
        assertNull(OfferReview.id(id))
    }

    @Test fun onlyLiveFundedMainnetOffersPass() {
        assertTrue(offer()!!.buy)
        assertFalse(offer(side = "buy_gnr", backed = false, deposited = true)!!.buy)
        for (bad in listOf(offer(at = now - 91), offer(at = now + 31), offer(selected = id.take(12)),
            offer(network = "devnet"), offer(btc = "test"), offer(online = false), offer(seen = now - 181),
            offer(expires = now + 900), offer(expires = now + 366L * 86400 + 61), offer(gnr = 0),
            offer(gnr = 2100000000000001), offer(sats = 9999), offer(sats = 100000000001),
            offer(side = "buy_gnr"), offer(backed = false), offer(side = "invalid", deposited = true)))
            assertNull(bad)
        assertFalse(offer()!!.fresh(now + 91))
        assertFalse(offer(expires = now + 950)!!.fresh(now + 52))
    }

    @Test fun exactAmountsAndPriceRounding() {
        assertEquals("320", offer()!!.price)
        assertEquals("10000000000000000000", offer(gnr = 1, sats = 100000000000)!!.price)
        assertEquals("0.00047619", offer(gnr = 2100000000000000, sats = 10000)!!.price)
    }
}
