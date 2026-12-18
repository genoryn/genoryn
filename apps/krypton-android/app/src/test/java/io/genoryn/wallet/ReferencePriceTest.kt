package io.genoryn.wallet

import org.junit.Assert.*
import org.junit.Test
import java.util.Locale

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

    @Test fun valuesUseAtomicUnitsAndRoundOnlyAfterMultiplication() {
        val price = quote()!!
        fun label(units: Long) = ReferencePrice.totalLabel(price, units, now, Locale.US, false)
        assertEquals("$0.00", label(0))
        assertEquals("< $0.01", label(1))
        assertEquals("≈ $0.14", label(100_000_000))
        assertEquals("≈ $1,363.66", label(1_000_000_000_000))
        assertEquals("≈ $2,863,677.71", label(2_100_000_000_000_000))
        assertEquals("954.559235230963656050328",
            price.totalUsd(700_000_000_001L, now)!!.stripTrailingZeros().toPlainString())
        assertEquals("≈ $1.363,66",
            ReferencePrice.totalLabel(price, 1_000_000_000_000L, now, Locale.GERMANY, false))
        assertEquals("—", label(-1))
        assertEquals("—", label(Long.MAX_VALUE))
    }

    @Test fun neverExposeAHiddenBalanceOrEvaluateStaleDollarQuotes() {
        val units = 120_000_000L
        val price = quote()!!
        fun show(p: ReferencePrice?, at: Long = now) = ReferencePrice.totalLabel(p, units, at, Locale.US, false)
        assertEquals("••••", ReferencePrice.totalLabel(price, units, now, Locale.US, true))
        assertEquals("—", ReferencePrice.totalLabel(price, null, now, Locale.US, false))
        assertEquals("—", show(null))
        assertEquals("—", show(quote(fxAt = now - 1801)))
        assertEquals("—", show(quote(fxAt = now - 1799), now + 2))
        assertEquals("—", show(quote(at = now - 179), now + 2))
        assertEquals("—", show(price, now - 61))
        assertEquals("—", show(quote(verified = false)))
        assertEquals("—", show(quote(rate = 0.0)))
    }

    @Test fun bothLabelsFollowOnlyTheCurrentVisibleBalance() {
        val price = quote()!!
        fun visible(amount: Any?, height: Long? = 123L, active: Boolean = true, hidden: Boolean = false) =
            WalletFormat.visibleTotal(amount, height, active, hidden)
        assertNull(visible(1, active = false))
        assertNull(visible(1, hidden = true))
        assertNull(visible(1, height = null))
        assertNull(visible(1, height = -1))
        assertNull(visible(0.1))
        assertNull(visible("1"))
        assertNull(visible(Long.MAX_VALUE))
        assertEquals("≈ $0.14", ReferencePrice.totalLabel(price, visible(100_000_000), now, Locale.US, false))
        assertEquals("—", ReferencePrice.totalLabel(price, visible(null), now, Locale.US, false))
        assertEquals("≈ $2.73", ReferencePrice.totalLabel(price, visible(2_000_000_000L), now, Locale.US, false))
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
