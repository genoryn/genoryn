package io.genoryn.wallet

import org.junit.Assert.*
import org.junit.Test

class PaymentFormTest {
    private val form = PaymentForm()
    private val txid = "ab".repeat(32)
    private val approved = PaymentReview(
        "wallet", 4, "SyntheticAddress01", "short", "2", 200_000_000, "reference", 100, 100, 0
    )

    private fun enter() {
        form.edit { copy(recipient = approved.recipient, amount = approved.amount, memo = approved.memo,
            choice = FeeChoice.CUSTOM, custom = "0.000001") }
    }

    private fun start(review: PaymentReview = approved) {
        form.showReview(form.fields, review)
        assertTrue(form.begin(review))
        assertNull(form.review)
    }

    @Test fun acceptedManualPaymentClearsEveryFieldAndCannotBeRepeated() {
        enter()
        val submitted = form.fields
        start()
        assertSame(submitted, form.fields)
        assertTrue(form.accepted(approved, txid, null, true))
        assertEquals(PaymentForm.Fields(), form.fields)
        assertFalse(form.accepted(approved, txid, null, true))
        assertFalse(form.begin(approved))
        assertFalse(form.applyScan(submitted, approved.recipient))
    }

    @Test fun scannedRecipientAndMaxAreClearedWithoutReplayingCameraCallbacks() {
        val scan = form.fields
        assertTrue(form.applyScan(scan, approved.recipient))
        assertFalse(form.applyScan(scan, "DuplicateCallback"))
        form.edit { copy(maxMode = true, memo = approved.memo) }
        assertEquals(approved.recipient, form.fields.recipient)
        start()
        assertTrue(form.accepted(approved, txid, null, true))
        assertEquals(PaymentForm.Fields(), form.fields)
        assertFalse(form.applyScan(scan, "LateCameraResult"))
        assertEquals("", form.fields.recipient)
    }

    @Test fun badScanCancelledReviewAndFailedSubmissionKeepExactInputForCorrection() {
        enter()
        val fields = form.fields
        assertFalse(form.applyScan(fields, "invalid://command"))
        form.showReview(fields, approved)
        form.cancelReview()
        assertSame(fields, form.fields)
        assertFalse(form.begin(approved))
        val retry = approved.copy()
        start(retry)
        form.failed(retry)
        assertFalse(form.accepted(retry, txid, null, true))
        assertSame(fields, form.fields)
        assertFalse(form.begin(retry))
    }

    @Test fun delayedReviewCannotAuthorizeReplacementEvenWhenTextIsIdentical() {
        enter()
        val fields = form.fields
        enter()
        assertNotSame(fields, form.fields)
        form.showReview(fields, approved)
        assertNull(form.review)
        assertFalse(form.begin(approved))
    }

    @Test fun delayedSuccessOrFailureCannotEraseNewInputsOrNewSubmission() {
        enter()
        start()
        form.edit { copy(recipient = "SyntheticAddress02") }
        assertFalse(form.accepted(approved, txid, null, true))
        assertEquals("SyntheticAddress02", form.fields.recipient)
        enter()
        val replacement = approved.copy()
        start(replacement)
        form.failed(approved)
        assertFalse(form.accepted(approved, txid, null, true))
        assertTrue(form.submitting(replacement))
        assertTrue(form.accepted(replacement, txid, null, true))
    }

    @Test fun freshScreenHasNoSavedRecipientAndHistoryOrSavedSourceIsNeverMutated() {
        val saved = approved.recipient
        form.edit { copy(recipient = saved, amount = approved.amount, memo = approved.memo) }
        start()
        val reopened = PaymentForm()
        assertEquals(PaymentForm.Fields(), reopened.fields)
        assertFalse(reopened.accepted(approved, txid, null, true))
        assertTrue(form.accepted(approved, txid, null, true))
        assertEquals(PaymentForm.Fields(), form.fields)
        assertEquals("SyntheticAddress01", saved)
        assertEquals(saved, approved.recipient)
        assertEquals("reference", approved.memo)
    }

    @Test fun editedFormInvalidatesPendingBiometricAuthorization() {
        val gate = PaymentAuthorizationGate()
        enter()
        form.showReview(form.fields, approved)
        val ticket = gate.issue(approved, 10)
        form.edit { copy(memo = "changed") }
        assertNull(gate.consume(ticket, form.review, "wallet", 4, true, true, 11))
        assertFalse(form.begin(approved))
        assertEquals("changed", form.fields.memo)
    }

    @Test fun validPendingReceiptAlsoConsumesTheSubmittedFormExactlyOnce() {
        enter()
        start()
        assertTrue(form.accepted(approved, txid, "waiting for acknowledgement", true))
        assertEquals(PaymentForm.Fields(), form.fields)
        assertFalse(form.accepted(approved, txid, null, true))
    }

    @Test fun malformedSuccessCannotEraseFieldsOrAuthorizeAutomaticRetry() {
        val invalid = listOf(
            Triple(null, null, true), Triple("", null, true), Triple(42, null, true),
            Triple(" ", null, true), Triple("ab", null, true), Triple("x".repeat(64), null, true),
            Triple(txid, null, false), Triple(txid, false, true), Triple(txid, " ", true)
        )
        for ((id, pending, hasStatus) in invalid) {
            enter()
            val original = form.fields
            start()
            try {
                form.accepted(approved, id, pending, hasStatus)
                fail("Malformed success accepted")
            } catch (error: IllegalStateException) {
                assertEquals(PaymentForm.CHECK_HISTORY, error.message)
            } finally {
                form.failed(approved)
            }
            assertSame(original, form.fields)
            assertFalse(form.begin(approved))
            assertFalse(form.submitting(approved))
        }
    }
}
