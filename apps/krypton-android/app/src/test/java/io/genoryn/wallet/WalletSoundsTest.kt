package io.genoryn.wallet

import org.junit.Assert.*
import org.junit.Test

class WalletSoundsTest {
    @Test fun onlyPlayIfBothUserAndDeviceAllowSound() {
        assertTrue(WalletSounds.allowed(true, true, true, 1, false))
        assertFalse(WalletSounds.allowed(false, true, true, 1, false))
        assertFalse(WalletSounds.allowed(true, false, true, 1, false))
        assertFalse(WalletSounds.allowed(true, true, false, 1, false))
        assertFalse(WalletSounds.allowed(true, true, true, 0, false))
        assertFalse(WalletSounds.allowed(true, true, true, 1, true))
    }

    @Test fun shortDistinctCuesWithSmoothEdgesAndHeadroom() {
        val hashes = mutableSetOf<Int>()
        WalletTone.entries.forEach { tone ->
            val pcm = tone.samples()
            assertEquals(SAMPLE_RATE * tone.lengthMs / 1000, pcm.size)
            assertTrue(tone.lengthMs in 100..400)
            assertEquals(0, pcm.first().toInt())
            assertEquals(0, pcm.last().toInt())
            assertTrue(pcm.maxOf { kotlin.math.abs(it.toInt()) } in 5000..15000)
            assertTrue(hashes.add(pcm.contentHashCode()))
        }
    }

    @Test fun returningToTheAppPlaysAgainButRotationAndPickersAreQuiet() {
        val session = WalletSoundSession()
        assertEquals(WalletTone.OPEN, session.opened())
        assertNull(session.closed(true, false))
        assertNull(session.opened())
        assertNull(session.closed(false, true))
        assertNull(session.opened())
        repeat(2) {
            assertEquals(WalletTone.CLOSE, session.closed(false, false))
            assertEquals(WalletTone.OPEN, session.opened())
        }
    }
}
