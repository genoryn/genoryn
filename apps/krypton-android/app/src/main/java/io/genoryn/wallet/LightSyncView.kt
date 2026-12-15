package io.genoryn.wallet

internal enum class NodeSignal { Offline, Checking, Verified }

/** Bytes received and transport activity never count as authenticated wallet history. */
data class LightSyncView(val verified: Long?, val tip: Long?, val problem: String, val phase: String) {
    val complete get() = problem.isBlank() && verified != null && tip != null && tip >= 0 && verified == tip
    // A cached tip can briefly lag the verified chain. Wait for a fresh match before sending.
    val readyToSpend get() = complete
    val throttled get() = SyncBackoff.limited(problem)
    internal val signal get() = when {
        complete -> NodeSignal.Verified
        problem.isNotBlank() && !throttled -> NodeSignal.Offline
        else -> NodeSignal.Checking
    }
    val status get() = when {
        throttled -> "Network busy. Retrying shortly…"
        problem.isNotBlank() -> "offline"
        complete -> "In sync"
        phase == "verifying" -> "Verifying payments…"
        tip == null || phase == "connecting" -> "connecting…"
        else -> "Checking payments…"
    }
    val fraction: Float? get() = if (verified == null || tip == null || tip <= 0 || verified !in 0..tip) null
        else (verified.toDouble() / tip).toFloat()
}

/** Only controls read-only catch-up polling. The node asks clients to wait at least ten seconds. */
internal class SyncBackoff {
    private var waitMs = 0L
    private var nextAttempt = 0L
    fun allowed(now: Long) = now >= nextAttempt
    // Include time spent fetching and verifying. Never accelerate because a peer is unusually fast.
    fun paceCatchUp(startedAt: Long, now: Long): Long {
        nextAttempt = maxOf(nextAttempt, startedAt + 5_200L, now + 300L)
        return nextAttempt - now
    }
    fun observe(problem: String, now: Long) {
        waitMs = if (limited(problem)) (waitMs * 2).coerceIn(12_000L, 48_000L) else 0L
        nextAttempt = now + waitMs
    }
    companion object {
        fun limited(problem: String) = problem.contains("HTTP 429", ignoreCase = true)
    }
}
