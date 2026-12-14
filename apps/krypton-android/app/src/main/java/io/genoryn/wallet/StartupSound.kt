package io.genoryn.wallet

import android.app.NotificationManager
import android.content.Context
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioTrack
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.ensureActive
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.math.PI
import kotlin.math.sin

object StartupSoundPolicy {
    fun allowed(enabled: Boolean, normalRinger: Boolean, dndAllowsAll: Boolean, volume: Int, muted: Boolean) =
        enabled && normalRinger && dndAllowsAll && volume > 0 && !muted
}

/** One short app-owned sound per process. Never changes a stream volume, mute state or audio focus. */
object StartupSound {
    private val attempted = AtomicBoolean(false)
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private var playback: Job? = null
    fun playOnce(context: Context, enabled: Boolean) {
        if (!attempted.compareAndSet(false, true)) return
        val app = context.applicationContext
        playback = scope.launch {
            var track: AudioTrack? = null
            try {
                val audio = app.getSystemService(AudioManager::class.java) ?: return@launch
                val notifications = app.getSystemService(NotificationManager::class.java) ?: return@launch
                fun allowed() = StartupSoundPolicy.allowed(enabled,
                    audio.ringerMode == AudioManager.RINGER_MODE_NORMAL,
                    notifications.currentInterruptionFilter == NotificationManager.INTERRUPTION_FILTER_ALL,
                    audio.getStreamVolume(AudioManager.STREAM_SYSTEM), audio.isStreamMute(AudioManager.STREAM_SYSTEM))
                if (!allowed()) return@launch
                val rate = 44_100
                val samples = ShortArray(rate * 220 / 1000) { i ->
                    val t = i.toDouble() / rate
                    val envelope = sin(PI * i / (rate * .220)).coerceAtLeast(0.0)
                    ((sin(2 * PI * 523.25 * t) + .35 * sin(2 * PI * 783.99 * t)) * envelope * 1500).toInt().toShort()
                }
                track = AudioTrack.Builder()
                    .setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_ASSISTANCE_SONIFICATION).setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION).build())
                    .setAudioFormat(AudioFormat.Builder().setSampleRate(rate).setEncoding(AudioFormat.ENCODING_PCM_16BIT).setChannelMask(AudioFormat.CHANNEL_OUT_MONO).build())
                    .setTransferMode(AudioTrack.MODE_STATIC).setBufferSizeInBytes(samples.size * 2).build()
                // MODE_STATIC reaches INITIALIZED only after the first successful write.
                if (track.state == AudioTrack.STATE_UNINITIALIZED || !allowed()) return@launch
                if (track.write(samples, 0, samples.size) != samples.size) return@launch
                if (track.state != AudioTrack.STATE_INITIALIZED || !allowed()) return@launch
                kotlinx.coroutines.currentCoroutineContext().ensureActive()
                track.play()
                delay(260)
            } catch (_: Exception) { /* Sound is optional and cannot prevent opening a wallet. */ }
            finally { runCatching { track?.stop() }; track?.release() }
        }
    }
    fun stop() { playback?.cancel(); playback = null }
}
