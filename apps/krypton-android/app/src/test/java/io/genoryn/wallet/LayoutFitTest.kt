package io.genoryn.wallet

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class LayoutFitTest {
    @Test fun longTranslationsAndLargeFontUseTwoRowsWithoutChangingTabOrder() {
        val tabs = listOf("home", "history", "security", "settings")
        for (width in listOf(304, 344, 374, 464, 768)) {
            for (label in listOf(46, 65, 87, 104, 140, 184)) {
                val columns = LayoutFit.navigationColumns(width, label, 10)
                assertEquals(if ((label + 10) * 4 <= width) 4 else 2, columns)
                assertEquals(tabs, tabs.chunked(columns).flatten())
            }
        }
    }

    @Test fun sideBySideFitsOnlyWhenBothActionsAndGapFit() {
        assertTrue(LayoutFit.sideBySide(276, 12, 132, 132))
        assertFalse(LayoutFit.sideBySide(275, 12, 132, 132))
        assertFalse(LayoutFit.sideBySide(236, 12, 152, 84))
        assertFalse(LayoutFit.sideBySide(236, 10, 120, 120))
        assertTrue(LayoutFit.sideBySide(304, 10, 120, 120))
    }
}
