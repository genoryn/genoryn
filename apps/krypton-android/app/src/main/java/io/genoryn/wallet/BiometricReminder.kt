package io.genoryn.wallet

/** An invitation to open Security. It never authorizes enrollment, unlock or a payment. */
internal data class BiometricReminder(val walletId: String, val epoch: Int) {
    fun matches(id: String, session: Int): Boolean = walletId == id && epoch == session

    enum class Choice { SET_UP, LATER, NEVER }

    companion object {
        const val NEVER = -1L
        private const val DAY = 86_400_000L
        private val wallet = Regex("[a-f0-9]{16}")

        // The global interval prevents repeated cards when switching wallets on one phone.
        fun due(id: String, now: Long, lastWallet: Long, lastDevice: Long): Boolean {
            fun elapsed(last: Long, interval: Long) = last == 0L || last > 0 && now - last >= interval
            return wallet.matches(id) && now > 0 && elapsed(lastWallet, 30 * DAY) && elapsed(lastDevice, DAY)
        }

        fun eligible(secure: Boolean, strong: Boolean, enabled: Boolean) = secure && strong && !enabled
    }
}
