package io.genoryn.wallet

import android.media.AudioAttributes
import android.media.AudioTrack
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class WalletSoundsDeviceTest {
    @Test fun androidAcceptsEveryCueAsACompleteStaticTrack() {
        for (tone in WalletTone.entries) {
            val track = WalletSounds.prepare(tone)
            try {
                assertEquals(AudioTrack.STATE_INITIALIZED, track.state)
                assertEquals(AudioAttributes.USAGE_ASSISTANCE_SONIFICATION, track.audioAttributes.usage)
                assertEquals(SAMPLE_RATE, track.sampleRate)
                assertEquals(tone.samples().size, track.bufferSizeInFrames)
            } finally {
                track.release()
            }
        }
    }
}
