package io.genoryn.wallet

/** Actual text widths include the selected language, typeface and system font scaling. */
internal object LayoutFit {
    fun navigationColumns(width: Int, widestLabel: Int, gutter: Int): Int =
        if (width / 4 >= widestLabel + gutter) 4 else 2

    fun sideBySide(width: Int, gap: Int, left: Int, right: Int): Boolean =
        width - gap >= left + right
}
