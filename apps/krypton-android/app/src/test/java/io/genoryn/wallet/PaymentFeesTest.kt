package io.genoryn.wallet

import java.util.Locale
import kotlinx.coroutines.runBlocking
import org.junit.Assert.*
import org.junit.Test

class PaymentFeesTest {
    private val fees = PaymentFees(2560, 10_000_000, 2560, 5120, 10_240)
    private fun custom(text: String, locale: Locale = Locale.US) =
        fees.selected(FeeChoice.CUSTOM, text, locale)

    @Test fun presetsAndCustomFeesUseExactBaseUnitsAndNativeBounds() {
        assertEquals(2560L, fees.selected(FeeChoice.ECONOMY, "", Locale.US))
        assertEquals(5120L, fees.selected(FeeChoice.NORMAL, "", Locale.US))
        assertEquals(10_240L, fees.selected(FeeChoice.FAST, "", Locale.US))
        assertNull(fees.copy(fast = fees.max + 1).selected(FeeChoice.FAST, "", Locale.US))
        assertEquals(2560L, custom("0.00002560"))
        assertEquals(2561L, custom("0,00002561", Locale.FRANCE))
        assertEquals(10_000_000L, custom("0.1"))
        for (bad in listOf("", "0", "-0.1", "0.00002559", "0.10000001", "0.000025605", "2e-4", "0,1.0")) {
            assertNull(custom(bad, Locale.FRANCE))
        }
    }

    @Test fun maxUsesNativeNoteCeilingAndNeverDeductsTheFeeTwice() = runBlocking {
        val available = 100_000_000L
        for (fee in listOf(fees.economy, fees.normal, fees.fast, 5121L)) {
            val single = available - fee
            assertEquals(single, PaymentLimits.maximum(single, available, fee) { fee })
            val merged = available - 3 * fee
            assertEquals(merged, PaymentLimits.maximum(merged, available, fee) { 3 * fee })
            assertEquals(merged - 1, PaymentLimits.maximum(merged - 1, available, fee) { 3 * fee })
        }
    }

    @Test fun maxWithReservationsFindsTheLastAffordableMergeStep() = runBlocking {
        val available = PaymentLimits.available(1_000, 500)
        // An amount above 470 requires two merges. Simply subtracting 60 would yield 440.
        assertEquals(470L, PaymentLimits.maximum(940, available, 20) { if (it > 470) 60 else 20 })
        assertEquals(440L, PaymentLimits.maximum(940, available, 20) { 60 })
        assertEquals(0L, PaymentLimits.maximum(940, 20, 20) { error("no plan needed") })
        assertEquals(0L, PaymentLimits.maximum(0, 500, 20) { error("no plan needed") })
        assertEquals(1L, PaymentLimits.maximum(940, 21, 20) { 20 })
    }

    @Test fun availableAndTotalsFailClosedWhenBalanceChangesOrArithmeticWouldOverflow() {
        assertTrue(PaymentLimits.covers(1_000, 980, 20))
        assertFalse(PaymentLimits.covers(999, 980, 20))
        assertFalse(PaymentLimits.covers(1_000, 980, 21))
        assertFalse(PaymentLimits.covers(Long.MAX_VALUE, Long.MAX_VALUE, 1))
        assertFalse(PaymentLimits.covers(990, 990, 0))
        assertEquals(0L, PaymentLimits.available(200, 201))
        assertEquals(0L, PaymentLimits.available(Long.MAX_VALUE, -1))
        assertEquals(0L, PaymentLimits.available(Long.MIN_VALUE, 1))
    }

    @Test fun memoLimitUsesUtf8BytesAndRejectsTruncationOrMalformedReferences() {
        assertTrue(PaymentLimits.validMemo(""))
        assertTrue(PaymentLimits.validMemo("GX000000123456"))
        assertTrue(PaymentLimits.validMemo("0".repeat(128)))
        assertTrue(PaymentLimits.validMemo("🔐".repeat(32)))
        assertFalse(PaymentLimits.validMemo("🔐".repeat(32) + "1"))
        assertFalse(PaymentLimits.validMemo("ABC\u0000123"))
        assertFalse(PaymentLimits.validMemo("ABC\n123"))
        assertFalse(PaymentLimits.validMemo("ABC\uD800"))
    }
}
