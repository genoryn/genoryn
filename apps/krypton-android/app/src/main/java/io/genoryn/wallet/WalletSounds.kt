package io.genoryn.wallet

import android.app.KeyguardManager
import android.app.NotificationManager
import android.content.Context
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioTrack
import android.os.PowerManager
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlin.math.PI
import kotlin.math.sin

internal const val SAMPLE_RATE = 44_100

/** Soft attack and decay on each overlapping note, with headroom for the overtones. */
internal enum class WalletTone(val lengthMs: Int, private vararg val notes: Double) {
    OPEN(340, 523.25, 783.99, 1046.50),
    CLOSE(270, 783.99, 523.25),
    UNLOCK(185, 659.25, 987.77),
    LOCK(155, 523.25, 392.00),
    SENT(365, 987.77, 739.99, 587.33),
    RECEIVED(400, 523.25, 659.25, 783.99, 1046.50);

    val payment get() = this == SENT || this == RECEIVED

    fun samples(): ShortArray {
        val count = SAMPLE_RATE * lengthMs / 1000
        val step = count / (notes.size + 2)
        val duration = count - (notes.size - 1) * step
        val pcm = DoubleArray(count)
        notes.forEachIndexed { index, frequency ->
            for (i in 0 until duration) {
                val phase = 2 * PI * frequency * i / SAMPLE_RATE
                val fraction = i.toDouble() / (duration - 1)
                val envelope = minOf(1.0, fraction * 16) * (1 - fraction) * (1 - fraction)
                val timbre = if (payment) sin(phase) + .19 * sin(phase * 2) + .06 * sin(phase * 3)
                    else sin(phase) + .13 * sin(2 * phase)
                pcm[index * step + i] += timbre * envelope
            }
        }
        return ShortArray(count) { (pcm[it] * if (payment) 8900 else 7400).toInt().toShort() }
    }
}

/** Retained by the activity's view model across rotation and temporary system screens. */
internal class WalletSoundSession {
    private var quietReturn = false

    fun opened(): WalletTone? {
        val tone = if (quietReturn) null else WalletTone.OPEN
        quietReturn = false
        return tone
    }

    fun closed(changingConfiguration: Boolean, externalActivity: Boolean): WalletTone? {
        quietReturn = changingConfiguration || externalActivity
        return if (quietReturn) null else WalletTone.CLOSE
    }
}

internal object WalletSounds {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private var playback: Job? = null

    fun allowed(enabled: Boolean, normalRinger: Boolean, dndAllowsAll: Boolean, volume: Int, muted: Boolean) =
        enabled && normalRinger && dndAllowsAll && volume > 0 && !muted

    // Only one short cue at a time. No service, audio focus, volume or ringer changes.
    fun play(context: Context, tone: WalletTone?, enabled: Boolean) {
        stop()
        if (tone == null || !enabled) return
        val app = context.applicationContext
        playback = scope.launch {
            try {
                val audio = app.getSystemService(AudioManager::class.java) ?: return@launch
                val notifications = app.getSystemService(NotificationManager::class.java) ?: return@launch
                val power = app.getSystemService(PowerManager::class.java) ?: return@launch
                val keyguard = app.getSystemService(KeyguardManager::class.java) ?: return@launch
                val stream = if (tone.payment) AudioManager.STREAM_NOTIFICATION else AudioManager.STREAM_SYSTEM
                fun audible() = power.isInteractive && !keyguard.isKeyguardLocked &&
                    audio.mode == AudioManager.MODE_NORMAL && allowed(enabled,
                        audio.ringerMode == AudioManager.RINGER_MODE_NORMAL,
                        notifications.currentInterruptionFilter == NotificationManager.INTERRUPTION_FILTER_ALL,
                        audio.getStreamVolume(stream), audio.isStreamMute(stream))
                if (!audible()) return@launch
                val track = prepare(tone)
                try {
                    currentCoroutineContext().ensureActive()
                    if (!audible()) return@launch
                    track.play()
                    delay(tone.lengthMs + 85L)
                } finally {
                    runCatching { track.stop() }
                    track.release()
                }
            } catch (_: Exception) { /* Sound is optional. Wallet operations never await playback. */ }
        }
    }

    fun prepare(tone: WalletTone): AudioTrack {
        val pcm = tone.samples()
        val track = AudioTrack.Builder()
            .setAudioAttributes(AudioAttributes.Builder()
                .setUsage(if (tone.payment) AudioAttributes.USAGE_NOTIFICATION_EVENT
                    else AudioAttributes.USAGE_ASSISTANCE_SONIFICATION)
                .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION).build())
            .setAudioFormat(AudioFormat.Builder().setSampleRate(SAMPLE_RATE)
                .setEncoding(AudioFormat.ENCODING_PCM_16BIT).setChannelMask(AudioFormat.CHANNEL_OUT_MONO).build())
            .setTransferMode(AudioTrack.MODE_STATIC).setBufferSizeInBytes(pcm.size * 2).build()
        try {
            // A static track is initialized by its first successful write.
            check(track.state != AudioTrack.STATE_UNINITIALIZED)
            check(track.write(pcm, 0, pcm.size) == pcm.size)
            check(track.state == AudioTrack.STATE_INITIALIZED)
            return track
        } catch (e: Exception) {
            track.release()
            throw e
        }
    }

    fun stop() { playback?.cancel(); playback = null }
}
