package io.genoryn.wallet

import org.junit.Assert.*
import org.junit.Test
import java.util.Locale

class WalletFormatTest {
    @Test fun paymentAmountsKeepEveryBaseUnit() {
        assertEquals(1L, WalletFormat.parseAmount("0.00000001"))
        assertEquals(2_100_000_000_000_001L, WalletFormat.parseAmount("21000000.00000001"))
        assertEquals("21000000.00000001", WalletFormat.amount(2_100_000_000_000_001L))
        assertEquals("1.23", WalletFormat.amount(123_000_000L))
    }
    @Test fun networkFeesShowAllEightDigitsWithoutRounding() {
        assertEquals("0.00000001 GNR", WalletFormat.fee(1L))
        assertEquals("0.00002560 GNR", WalletFormat.fee(2_560L))
        assertEquals("0.00012800 GNR", WalletFormat.fee(12_800L))
        assertEquals("0.10000000 GNR", WalletFormat.fee(10_000_000L))
        assertEquals("12.34567891 GNR", WalletFormat.fee(1_234_567_891L))
        assertEquals("0.0000256", WalletFormat.amount(2_560L))
    }
    @Test fun historyUsesOnlyRecordedFeesAndNeverAddsThemAgain() {
        assertEquals(2_560L, WalletFormat.historyFee("out", "2560"))
        assertEquals(10_240L, WalletFormat.historyFee("merge", "10240"))
        assertEquals(2_560L, WalletFormat.historyFee("in", "2560"))
        assertNull(WalletFormat.historyFee("in", "0"))
        assertNull(WalletFormat.historyFee("mining", "0"))
        assertNull(WalletFormat.historyFee("returned", "2560"))
        listOf(null, "", "null", "0", "-1", "1.5", "1e3", "9223372036854775808").forEach {
            assertNull(WalletFormat.historyFee("out", it))
        }
    }
    @Test fun unrepresentableAndAmbiguousAmountsAreRejected() {
        listOf("0", "-1", "1e8", "1,000", "0.000000001", "01.0", "NaN", "Infinity", "999999999999999999999999").forEach {
            assertNull(it, WalletFormat.parseAmount(it))
        }
    }
    @Test fun qrNeverOpensAnExternalCommandOrUrl() {
        listOf("https://evil.example/", "javascript:alert(1)", "intent://wallet", "gnr1abc?amount=10", "gnr1abcdef\nmalicious").forEach {
            assertNull(it, WalletFormat.scannedAddress(it))
        }
        assertEquals("gnr1abcdefghij", WalletFormat.scannedAddress("gnr1abcdefghij"))
    }
    @Test fun localizedDecimalInputIsCanonicalAndNeverUsesGrouping() {
        assertEquals("1.25", WalletFormat.canonicalAmount("1,25", Locale.GERMAN))
        assertEquals("0.00000001", WalletFormat.canonicalAmount("0,00000001", Locale.FRENCH))
        assertEquals("1.25", WalletFormat.canonicalAmount("1.25", Locale.GERMAN))
        assertNull(WalletFormat.canonicalAmount("1,000", Locale.US))
        assertNull(WalletFormat.canonicalAmount("1.000,25", Locale.GERMAN))
        assertNull(WalletFormat.canonicalAmount("1,000.25", Locale.US))
        assertNull(WalletFormat.canonicalAmount("1 000,25", Locale.FRENCH))
        assertNull(WalletFormat.canonicalAmount("1,2,3", Locale.GERMAN))
    }
}
