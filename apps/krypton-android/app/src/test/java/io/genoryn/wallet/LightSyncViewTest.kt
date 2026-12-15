package io.genoryn.wallet

import org.junit.Assert.*
import org.junit.Test

class LightSyncViewTest {
    @Test fun greenRequiresAnAuthenticatedTipWithoutAnError() {
        val view = LightSyncView(42, 42, "", "idle")
        assertEquals(NodeSignal.Verified, view.signal)
        assertEquals(NodeSignal.Checking, view.copy(verified = null, tip = null, phase = "connecting").signal)
        assertEquals(NodeSignal.Checking, view.copy(verified = 41, phase = "verifying").signal)
        assertEquals(NodeSignal.Checking, view.copy(tip = 41).signal)
        assertEquals(NodeSignal.Checking, view.copy(problem = "HTTP 429").signal)
        assertEquals(NodeSignal.Offline, view.copy(problem = "transport failed").signal)
        assertEquals(NodeSignal.Offline, view.copy(verified = null, tip = null, problem = "offline").signal)
    }

    @Test fun networkActivityAloneCannotDeclareHistoryVerified() {
        for (phase in listOf("connecting", "downloading", "verifying", "idle")) {
            val sync = LightSyncView(null, 2500, "", phase)
            assertFalse(sync.complete)
            assertFalse(sync.readyToSpend)
            assertNull(sync.fraction)
            assertNotEquals("In sync", sync.status)
        }
    }

    @Test fun verifiedGenesisIsDistinctFromUnknownAndPartialHeights() {
        val genesis = LightSyncView(0, 0, "", "idle")
        assertTrue(genesis.complete)
        assertTrue(genesis.readyToSpend)
        assertFalse(genesis.copy(tip = null).complete)
        assertFalse(genesis.copy(verified = null).complete)
        val partial = LightSyncView(10, 40, "", "verifying")
        assertEquals(.25f, partial.fraction!!, 0f)
        assertFalse(partial.readyToSpend)
        assertEquals("Verifying payments…", partial.status)
        assertEquals("Checking payments…", partial.copy(phase = "downloading").status)
    }

    @Test fun staleTipAndErrorsBlockSpending() {
        val sync = LightSyncView(40, 40, "", "idle")
        assertTrue(sync.readyToSpend)
        assertFalse(sync.copy(tip = 39).complete)
        assertNotEquals("In sync", sync.copy(tip = 39).status)
        assertFalse(sync.copy(tip = 39).readyToSpend)
        assertFalse(sync.copy(tip = 41).readyToSpend)
        assertFalse(sync.copy(problem = "offline").complete)
        assertFalse(sync.copy(problem = "offline").readyToSpend)
    }

    @Test fun serverCooldownSurvivesPollsAndResetsAfterSuccess() {
        val retry = SyncBackoff()
        val problem = "busy (HTTP 429, /v1/info)"
        val state = LightSyncView(10, 10, problem, "idle")
        assertFalse(state.readyToSpend)
        assertEquals("Network busy. Retrying shortly…", state.status)
        var now = 1000L
        for (wait in listOf(12_000L, 24_000L, 48_000L, 48_000L)) {
            retry.observe(problem, now)
            assertFalse(retry.allowed(now + 5_000L))
            assertFalse(retry.allowed(now + wait - 1))
            now += wait
            assertTrue(retry.allowed(now))
        }
        retry.observe("", now)
        assertTrue(retry.allowed(now))
        retry.observe(problem, now)
        assertTrue(retry.allowed(now + 12_000L))
    }

    @Test fun catchUpIncludesVerificationTimeAndCannotSkipCooldown() {
        val retry = SyncBackoff()
        assertEquals(3_200L, retry.paceCatchUp(0L, 2_000L))
        assertFalse(retry.allowed(5_000L))
        assertTrue(retry.allowed(5_200L))
        assertEquals(300L, retry.paceCatchUp(5_200L, 11_000L))
        retry.observe("HTTP 429", 11_100L)
        assertEquals(12_000L, retry.paceCatchUp(10_000L, 11_100L))
    }
}
