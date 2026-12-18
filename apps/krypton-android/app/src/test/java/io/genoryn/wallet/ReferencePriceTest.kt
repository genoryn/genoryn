package io.genoryn.wallet

import org.junit.Assert.*
import org.junit.Test

class ReferencePriceTest {
    private val now = 1_800_000_000L
    private fun quote(at: Long = now, fxAt: Long = now, age: Long = 11872,
                      quality: String = "low_confidence", verified: Boolean = true,
                      scaled: String = "305642830", reference: Double = 305.64283,
                      rate: Double = 44616.0) =
        ReferencePrice.validated(now, now, at, verified, quality, 11, age, scaled, 305.64283,
            reference, fxAt, rate)

    @Test fun onlyDefaultMainnetContactsThePublicMarket() {
        val node = listOf("https://genoryn.io")
        assertTrue(ReferencePrice.eligible("mainnet", node))
        assertFalse(ReferencePrice.eligible("devnet", node))
        assertFalse(ReferencePrice.eligible("mainnet", emptyList()))
        assertFalse(ReferencePrice.eligible("mainnet", node + "https://private.invalid"))
        assertFalse(ReferencePrice.eligible("mainnet", listOf("https://genoryn.io.invalid")))
    }

    @Test fun fixedPointConversionAndIndependentFxExpiry() {
        val quote = quote()!!
        assertEquals("0.00000305642830", quote.btc.toPlainString())
        assertEquals(0.0000030564283 * 44616, quote.usd!!.toDouble(), 1e-12)
        assertTrue(quote.lowConfidence)
        assertNull(quote(fxAt = now - 1801)!!.usd)
        assertNull(quote(rate = Double.POSITIVE_INFINITY)!!.usd)
        assertEquals(now + 5, quote(fxAt = now - 1795)!!.expires)
    }

    @Test fun neverSubstituteUnverifiedOrStalePrices() {
        assertNull(quote(at = now + 61))
        assertNull(quote(at = now - 181))
        assertNull(quote(age = 259201))
        assertNull(quote(verified = false))
        assertNull(quote(quality = "forming"))
        assertNull(quote(scaled = "305642831"))
        assertNull(quote(reference = 200.0))
    }
}
