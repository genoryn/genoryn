package io.genoryn.wallet

import android.app.Notification
import android.media.AudioAttributes
import android.media.AudioTrack
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class WalletSoundsDeviceTest {
    @Test fun alertsStayLocalAndDoNotShowDetailsOnTheLockScreen() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        for (title in listOf("Payment received", "Payment sent")) {
            val notice = PaymentAlerts.build(context, title)
            assertEquals(PaymentAlerts.CHANNEL, notice.channelId)
            assertEquals(Notification.VISIBILITY_SECRET, notice.visibility)
            assertEquals(Notification.FLAG_LOCAL_ONLY, notice.flags and Notification.FLAG_LOCAL_ONLY)
            assertEquals(title, notice.extras.getCharSequence(Notification.EXTRA_TITLE))
            assertNull(notice.extras.getCharSequence(Notification.EXTRA_TEXT))
            assertEquals(context.packageName, notice.contentIntent.creatorPackage)
        }
    }

    @Test fun androidAcceptsEveryCueAsACompleteStaticTrack() {
        for (tone in WalletTone.entries) {
            val track = WalletSounds.prepare(tone)
            try {
                assertEquals(AudioTrack.STATE_INITIALIZED, track.state)
                val usage = if (tone.payment) AudioAttributes.USAGE_NOTIFICATION_EVENT
                    else AudioAttributes.USAGE_ASSISTANCE_SONIFICATION
                assertEquals(usage, track.audioAttributes.usage)
                assertEquals(SAMPLE_RATE, track.sampleRate)
                assertEquals(tone.samples().size, track.bufferSizeInFrames)
            } finally {
                track.release()
            }
        }
    }
}
