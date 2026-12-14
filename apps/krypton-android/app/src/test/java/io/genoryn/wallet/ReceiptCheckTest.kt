package io.genoryn.wallet

import org.junit.Assert.*
import org.junit.Test

class ReceiptCheckTest {
    private val ready = LightSyncView(230, 230, "", "idle")

    @Test fun firstScanAndRestoredHistoryNeverTriggerAlerts() {
        assertNull(ReceiptCheck.next(-1, ready.copy(verified = 50), 40))
        assertNull(ReceiptCheck.next(-1, ready.copy(verified = null), 40))
        assertEquals(ReceiptCheck(230, false), ReceiptCheck.next(-1, ready, 220))
        assertEquals(ReceiptCheck(0, false), ReceiptCheck.next(-1, ready.copy(verified = 0, tip = 0), null))
    }

    @Test fun onlyNewVerifiedReceiptsAdvanceTheAlert() {
        assertNull(ReceiptCheck.next(200, ready.copy(problem = "offline"), 220))
        assertNull(ReceiptCheck.next(200, ready.copy(verified = 190), 190))
        assertEquals(ReceiptCheck(230, false), ReceiptCheck.next(200, ready, null))
        assertEquals(ReceiptCheck(230, false), ReceiptCheck.next(200, ready, 200))
        assertEquals(ReceiptCheck(230, false), ReceiptCheck.next(200, ready, 240))
        assertEquals(ReceiptCheck(230, true), ReceiptCheck.next(200, ready, 220))
        assertNull(ReceiptCheck.next(230, ready, 220))
    }

    @Test fun returningFromLockUsesEachWalletsOwnPreviousHeight() {
        val catchingUp = ready.copy(tip = 250)
        assertEquals(ReceiptCheck(230, true), ReceiptCheck.next(200, catchingUp, 205))
        assertEquals(ReceiptCheck(230, false), ReceiptCheck.next(210, catchingUp, 205))
        assertNull(ReceiptCheck.next(-1, catchingUp, 205))
    }
}
