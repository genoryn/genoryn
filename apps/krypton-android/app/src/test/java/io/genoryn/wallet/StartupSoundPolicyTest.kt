package io.genoryn.wallet

import org.junit.Assert.*
import org.junit.Test

class StartupSoundPolicyTest {
    @Test fun onlyPlayIfBothUserAndDeviceAllowSound() {
        assertTrue(StartupSoundPolicy.allowed(true, true, true, 1, false))
        assertFalse(StartupSoundPolicy.allowed(false, true, true, 1, false))
        assertFalse(StartupSoundPolicy.allowed(true, false, true, 1, false))
        assertFalse(StartupSoundPolicy.allowed(true, true, false, 1, false))
        assertFalse(StartupSoundPolicy.allowed(true, true, true, 0, false))
        assertFalse(StartupSoundPolicy.allowed(true, true, true, 1, true))
    }
}
