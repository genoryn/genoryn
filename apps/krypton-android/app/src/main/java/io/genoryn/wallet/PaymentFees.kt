package io.genoryn.wallet

import java.util.Locale

internal enum class FeeChoice(val label: String) {
    ECONOMY("Economy"), NORMAL("Normal"), FAST("Fast"), CUSTOM("Custom")
}

/** The engine quotes base units per transaction. A merge is a separate transaction. */
internal data class PaymentFees(
    val min: Long, val max: Long, val economy: Long, val normal: Long, val fast: Long
) {
    init { require(min > 0 && max >= min) { "invalid fee" } }

    fun selected(choice: FeeChoice, custom: String, locale: Locale): Long? = when (choice) {
        FeeChoice.ECONOMY -> economy
        FeeChoice.NORMAL -> normal
        FeeChoice.FAST -> fast
        FeeChoice.CUSTOM -> WalletFormat.canonicalAmount(custom, locale)?.let(WalletFormat::parseAmount)
    }?.takeIf { it in min..max }
}

internal object PaymentLimits {
    // Rust memos are fixed-width byte arrays. Never silently truncate an exchange reference.
    fun validMemo(text: String): Boolean =
        text.length <= 128 && text.none { it.isISOControl() } &&
            Charsets.UTF_8.newEncoder().canEncode(text) && text.toByteArray().size <= 128

    fun available(spendable: Long, reserved: Long): Long =
        if (reserved in 0L..spendable) spendable - reserved else 0

    fun covers(available: Long, amount: Long, fees: Long): Boolean =
        amount > 0 && fees in 1L..available && amount <= available - fees

    /** Start with the native Max (note selection, merge fees, held notes and dust).
     * Other reservations can lower the ceiling. The number of required merges
     * increases in steps, so subtracting the first plan's fees can undershoot. */
    suspend fun maximum(nativeMax: Long, available: Long, fee: Long, feesAt: suspend (Long) -> Long): Long {
        if (nativeMax <= 0 || fee <= 0 || available <= fee) return 0
        var high = minOf(nativeMax, available - fee)
        if (covers(available, high, feesAt(high))) return high
        var low = 0L
        while (high - low > 1) {
            val mid = low + (high - low) / 2
            if (covers(available, mid, feesAt(mid))) low = mid else high = mid
        }
        return low
    }
}
