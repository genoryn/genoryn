package io.genoryn.wallet

import java.util.UUID

/** Immutable review: changing any payment detail creates a new authorization target. */
data class PaymentReview(
    val walletId: String, val privacyEpoch: Int,
    val recipient: String, val short: String, val amount: String, val units: Long,
    val memo: String, val fee: Long, val totalFee: Long, val merges: Int,
    val reviewId: String = UUID.randomUUID().toString()
) {
    /** Reject changed or inconsistent fee plans before handing the reviewed amount to the engine. */
    fun matchesPlan(networkFees: Long, mergeCount: Int): Boolean {
        if (networkFees != totalFee || mergeCount != merges || fee <= 0 || merges < 0) return false
        val transactions = merges.toLong() + 1
        return fee <= Long.MAX_VALUE / transactions && fee * transactions == totalFee
    }
}

class PaymentAuthorization internal constructor(val review: PaymentReview, internal val issuedAt: Long)

/** This gate binds a successful CryptoObject operation; it never authenticates a user itself. */
class PaymentAuthorizationGate {
    private var pending: PaymentAuthorization? = null
    fun issue(review: PaymentReview, now: Long): PaymentAuthorization =
        PaymentAuthorization(review, now).also { pending = it }
    fun cancel(authorization: PaymentAuthorization? = null) {
        if (authorization == null || pending === authorization) pending = null
    }
    fun isCurrent(authorization: PaymentAuthorization, now: Long) =
        pending === authorization && now >= authorization.issuedAt && now - authorization.issuedAt <= 60_000
    fun consume(authorization: PaymentAuthorization, current: PaymentReview?, walletId: String,
                epoch: Int, foreground: Boolean, unlocked: Boolean, now: Long): PaymentReview? {
        if (pending !== authorization) return null
        val valid = isCurrent(authorization, now)
        pending = null
        val approved = authorization.review
        if (current !== approved || !valid) return null
        return approved.takeIf { matchesSession(it, walletId, epoch, foreground, unlocked) }
    }
    companion object {
        fun matchesSession(review: PaymentReview, walletId: String, epoch: Int, foreground: Boolean, unlocked: Boolean) =
            foreground && unlocked && review.walletId == walletId && review.privacyEpoch == epoch
    }
}
