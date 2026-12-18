package io.genoryn.wallet

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.referentialEqualityPolicy
import androidx.compose.runtime.setValue

/** One transient Send visit. No address, memo or amount goes in saved state or preferences. */
internal class PaymentForm {
    data class Fields(
        val recipient: String = "", val amount: String = "", val memo: String = "",
        val choice: FeeChoice = FeeChoice.NORMAL, val custom: String = "", val maxMode: Boolean = false
    ) {
        override fun toString() = "Payment fields (private)"
    }

    // Re-entering identical text is still a new edit. Old scans and reviews must not apply to it.
    var fields by mutableStateOf(Fields(), referentialEqualityPolicy())
        private set
    var review by mutableStateOf<PaymentReview?>(null)
        private set
    private var submitted: PaymentReview? = null

    fun edit(change: Fields.() -> Fields) {
        fields = fields.change()
        review = null
        submitted = null
    }

    fun applyScan(source: Fields, raw: String): Boolean {
        if (source !== fields || review != null || submitted != null) return false
        val address = WalletFormat.scannedAddress(raw) ?: return false
        edit { copy(recipient = address) }
        return true
    }

    fun showReview(source: Fields, candidate: PaymentReview) {
        if (fields === source && submitted == null) review = candidate
    }

    fun cancelReview() { review = null }

    /** Called only after the existing password or biometric authorization checks. */
    fun begin(approved: PaymentReview): Boolean {
        if (review !== approved) return false
        review = null
        submitted = approved
        return true
    }

    fun submitting(approved: PaymentReview) = submitted === approved

    fun failed(approved: PaymentReview) {
        if (submitting(approved)) submitted = null
    }

    // The shared engine always returns a Hash32 in hex and a nullable node rejection reason.
    // An unusable response cannot prove success or failure. Never retry the payment for the user.
    fun accepted(approved: PaymentReview, txid: Any?, unconfirmed: Any?, hasStatus: Boolean): Boolean {
        if (!submitting(approved)) return false
        check(txid is String && transactionId.matches(txid) && hasStatus &&
            (unconfirmed == null || unconfirmed is String && unconfirmed.isNotBlank())) { CHECK_HISTORY }
        edit { Fields() }
        return true
    }

    companion object {
        const val CHECK_HISTORY = "Check History before trying again. This payment may already have been sent."
        private val transactionId = Regex("[0-9a-fA-F]{64}")
    }
}
