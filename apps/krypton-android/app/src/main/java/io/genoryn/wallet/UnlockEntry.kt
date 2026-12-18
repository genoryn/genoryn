package io.genoryn.wallet

/** A cold launch or a return from a previously open session can offer one
 * biometric prompt. This state lives in the model, outside the lock screen. */
internal class UnlockEntry {
    private var pending = true

    fun take(): Boolean {
        if (!pending) return false
        pending = false
        return true
    }

    fun onStop(unlocked: Boolean, changingConfiguration: Boolean, externalActivity: Boolean) {
        pending = unlocked && !changingConfiguration && !externalActivity
    }
}
