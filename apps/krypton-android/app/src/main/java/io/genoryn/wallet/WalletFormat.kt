package io.genoryn.wallet

import java.math.BigDecimal
import java.math.RoundingMode
import java.text.DateFormat
import java.text.DecimalFormatSymbols
import java.util.Date
import java.util.Locale

/** Never pass currency through a floating-point number. The engine uses 10^8 base units. */
object WalletFormat {
    /** Both amounts on Home must come from one visible, verified wallet snapshot. */
    internal fun visibleTotal(raw: Any?, verified: Long?, active: Boolean, hidden: Boolean): Long? {
        if (!active || hidden || verified == null || verified < 0) return null
        val units = when (raw) {
            is Int -> raw.toLong()
            is Long -> raw
            else -> return null
        }
        return units.takeIf { it in 0L..2_100_000_000_000_000L }
    }

    fun amount(units: Long): String = BigDecimal.valueOf(units, 8).stripTrailingZeros().toPlainString()

    /** Display all eight places, including the last zero in e.g. 0.00002560 GNR. */
    fun fee(units: Long): String = BigDecimal.valueOf(units, 8).toPlainString() + " GNR"

    /** Merges already carry a summed fee. Returned sends carry an uncharged quote.
     * Ordinary incoming notes have a zero placeholder, but a claim can carry a real fee. */
    fun historyFee(kind: String, raw: String?): Long? {
        if (kind != "out" && kind != "merge" && kind != "in") return null
        return raw?.toLongOrNull()?.takeIf { it > 0 }
    }

    fun parseAmount(text: String): Long? = try {
        val input = text.trim()
        if (!Regex("(?:0|[1-9][0-9]{0,8})(?:\\.[0-9]{1,8})?").matches(input)) null
        else BigDecimal(input).movePointRight(8).setScale(0, RoundingMode.UNNECESSARY).longValueExact().takeIf { it > 0 }
    } catch (_: ArithmeticException) { null }
    /** Accept the selected language's decimal key, never grouping or mixed separators. */
    fun canonicalAmount(text: String, locale: Locale): String? {
        val input = text.trim()
        val separator = DecimalFormatSymbols.getInstance(locale).decimalSeparator
        if (input.contains('.') && separator != '.' && input.contains(separator)) return null
        val normalized = if (separator != '.') input.replace(separator, '.') else input
        return normalized.takeIf { parseAmount(it) != null }
    }
    fun shortAddress(value: String): String = if (value.length > 34) value.take(18) + "…" + value.takeLast(10) else value
    fun time(seconds: Long, locale: Locale): String = if (seconds <= 0) "—" else
        DateFormat.getDateTimeInstance(DateFormat.MEDIUM, DateFormat.SHORT, locale).format(Date(seconds * 1000))
    /** A scan is an address, not a command or a URL to open. Validate it again in Rust. */
    fun scannedAddress(raw: String): String? {
        val text = raw.trim()
        if (text.length !in 8..8192 || text.any { it.isISOControl() }) return null
        return text.takeIf { !it.contains(":") && !it.contains("?") && !it.contains("#") && !it.contains("/") && !it.any(Char::isWhitespace) }
    }
}
