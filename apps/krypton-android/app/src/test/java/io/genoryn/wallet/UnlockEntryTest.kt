package io.genoryn.wallet

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class UnlockEntryTest {
    @Test fun promptIsConsumedBeforeTheCallbackAndStaysOffAfterCancellation() {
        val entry = UnlockEntry()
        assertTrue(entry.take())
        assertFalse(entry.take())
        entry.onStop(false, false, false)
        assertFalse(entry.take())
    }

    @Test fun onlyARealReturnFromAnUnlockedSessionRearmsThePrompt() {
        val entry = UnlockEntry()
        entry.onStop(true, true, false)
        assertFalse(entry.take())
        entry.onStop(true, false, true)
        assertFalse(entry.take())
        entry.onStop(true, false, false)
        assertTrue(entry.take())
        assertFalse(entry.take())
    }
}
