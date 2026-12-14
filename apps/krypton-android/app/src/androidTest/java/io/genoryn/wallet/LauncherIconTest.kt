package io.genoryn.wallet

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Rect
import android.graphics.drawable.AdaptiveIconDrawable
import android.graphics.drawable.Drawable
import android.os.Build
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/** Render the installed launcher resource through Android's mask, independent of the splash screen. */
@RunWith(AndroidJUnit4::class)
class LauncherIconTest {
    private fun markBounds(drawable: Drawable, zoom: Float = 1f): Rect {
        val image = Bitmap.createBitmap(360, 360, Bitmap.Config.ARGB_8888)
        val ink = Rect()
        try {
            drawable.setBounds(0, 0, image.width, image.height)
            val canvas = Canvas(image)
            canvas.scale(zoom, zoom, image.width / 2f, image.height / 2f)
            drawable.draw(canvas)
            for (y in 0 until image.height) for (x in 0 until image.width) {
                val pixel = image.getPixel(x, y)
                if (Color.alpha(pixel) >= 128 && Color.red(pixel) >= 128) {
                    ink.union(x, y, x + 1, y + 1)
                }
            }
        } finally {
            image.recycle()
        }
        return ink
    }

    @Test fun standardAndThemedLauncherMarksAreCenteredWithRoomForBothTips() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val launcher = context.getDrawable(context.applicationInfo.icon) as AdaptiveIconDrawable
        val bounds = markBounds(launcher)
        // 360 pixels represent the 72 dp mask. The 44 dp mark leaves 70 pixels at each end.
        assertTrue("Both vertical tips must fit inside the mask", bounds.height() in 217..223)
        assertTrue("The mark must retain its original aspect ratio", bounds.width() in 162..169)
        assertTrue("The mark must stay centered", bounds.centerX() in 178..182 && bounds.centerY() in 178..182)
        val enlarged = markBounds(launcher, 1.25f)
        assertTrue("The enlarged mark must keep both tips", enlarged.height() in 271..279)
        assertTrue("Leave at least 8 dp above and below at 125% zoom", enlarged.top >= 40 && enlarged.bottom <= 320)
        if (Build.VERSION.SDK_INT >= 33) {
            val themed = AdaptiveIconDrawable(launcher.background, checkNotNull(launcher.monochrome))
            assertEquals("Themed icons must use the same margins", bounds, markBounds(themed))
            assertEquals("Themed icons must also tolerate zoom", enlarged, markBounds(themed, 1.25f))
        }
    }
}
