package io.genoryn.wallet

import org.junit.Assert.*
import org.junit.Test

class PaymentAuthorizationTest {
    private val gate = PaymentAuthorizationGate()
    private val review = PaymentReview("A", 7, "address", "short", "1", 100000000, "memo", 120, 240, 1)
    private fun consume(auth: PaymentAuthorization, current: PaymentReview? = review, wallet: String = "A",
                        epoch: Int = 7, foreground: Boolean = true, unlocked: Boolean = true, now: Long = 20) =
        gate.consume(auth, current, wallet, epoch, foreground, unlocked, now)

    @Test fun changedTotalsMergesOrOverflowCannotMatchTheReviewedFeePlan() {
        assertTrue(review.matchesPlan(240, 1))
        assertTrue(review.copy(merges = 0, totalFee = 120).matchesPlan(120, 0))
        assertFalse(review.matchesPlan(241, 1))
        assertFalse(review.matchesPlan(240, 0))
        assertFalse(review.copy(fee = 121).matchesPlan(240, 1))
        assertFalse(review.copy(fee = Long.MAX_VALUE, totalFee = -2).matchesPlan(-2, 1))
    }

    @Test fun successfulPaymentIsBoundToOneExactReviewAndOneCallback() {
        val auth = gate.issue(review, 10)
        assertSame(review, consume(auth))
        assertNull(consume(auth))
        assertFalse(gate.isCurrent(auth, 20))
    }

    @Test fun changedPaymentOrRecreatedReviewRequiresFreshApproval() {
        val variants = listOf(null, review.copy(), review.copy(recipient = "other"), review.copy(short = "other"),
            review.copy(amount = "2"), review.copy(units = 1), review.copy(memo = "other"), review.copy(fee = 1),
            review.copy(totalFee = 1), review.copy(merges = 0))
        for (current in variants) {
            val auth = gate.issue(review, 10)
            assertNull(consume(auth, current))
            assertNull(consume(auth))
        }
    }

    @Test fun walletSwitchRoundTripLockOrBackgroundCannotReuseApproval() {
        assertNull(consume(gate.issue(review, 10), wallet = "B"))
        assertNull(consume(gate.issue(review, 10), epoch = 9))
        assertNull(consume(gate.issue(review, 10), foreground = false))
        assertNull(consume(gate.issue(review, 10), unlocked = false))
        val auth = gate.issue(review, 10)
        gate.cancel()
        assertNull(consume(auth))
    }

    @Test fun cancelledExpiredOrSupersededPromptsCannotSubmitOrCancelNewPrompt() {
        assertNull(consume(gate.issue(review, 10), now = 60_011))
        assertNull(consume(gate.issue(review, 10), now = 9))
        val old = gate.issue(review, 10)
        val fresh = gate.issue(review, 11)
        assertNull(consume(old))
        gate.cancel(old)
        assertSame(review, consume(fresh))
    }
}
