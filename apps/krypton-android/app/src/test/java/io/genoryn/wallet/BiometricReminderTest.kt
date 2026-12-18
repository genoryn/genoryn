package io.genoryn.wallet

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class BiometricReminderTest {
    private val wallet = "1234567890abcdef"
    private val day = 86_400_000L
    private val now = 20_000 * day

    @Test fun cooldownSurvivesRelaunchAndLimitsWalletSwitching() {
        assertTrue(BiometricReminder.due(wallet, now, 0, 0))
        assertFalse(BiometricReminder.due(wallet, now + 30 * day - 1, now, now))
        assertTrue(BiometricReminder.due(wallet, now + 30 * day, now, now))
        assertFalse(BiometricReminder.due(wallet, now + day - 1, 0, now))
        assertTrue(BiometricReminder.due(wallet, now + day, 0, now))
    }

    @Test fun permanentDismissalInvalidTimeAndInvalidWalletNeverQualify() {
        assertFalse(BiometricReminder.due(wallet, now + 500 * day, BiometricReminder.NEVER, now))
        assertFalse(BiometricReminder.due(wallet, now, now + day, 0))
        assertFalse(BiometricReminder.due(wallet, 0, 0, 0))
        assertFalse(BiometricReminder.due("", now, 0, 0))
        assertFalse(BiometricReminder.due("abc123", now, 0, 0))
    }

    @Test fun requireDeviceLockAndStrongBiometricsAndNoExistingSetup() {
        assertTrue(BiometricReminder.eligible(secure = true, strong = true, enabled = false))
        assertFalse(BiometricReminder.eligible(secure = false, strong = true, enabled = false))
        assertFalse(BiometricReminder.eligible(secure = true, strong = false, enabled = false))
        assertFalse(BiometricReminder.eligible(secure = true, strong = true, enabled = true))
    }

    @Test fun invitationBelongsToOneWalletAndUnlockedSession() {
        val card = BiometricReminder(wallet, 4)
        assertTrue(card.matches(wallet, 4))
        assertFalse(card.matches(wallet, 5))
        assertFalse(card.matches("0000000000000000", 4))
    }
}
