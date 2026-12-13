package io.genoryn.wallet

import java.math.BigDecimal
import java.math.RoundingMode
import java.text.DateFormat
import java.util.Date
import java.util.Locale

/** Never pass currency through a floating-point number. The engine uses 10^8 base units. */
object WalletFormat {
    fun amount(units: Long): String = BigDecimal.valueOf(units, 8).stripTrailingZeros().toPlainString()
    fun parseAmount(text: String): Long? = try {
        val input = text.trim()
        if (!Regex("(?:0|[1-9][0-9]{0,8})(?:\\.[0-9]{1,8})?").matches(input)) null
        else BigDecimal(input).movePointRight(8).setScale(0, RoundingMode.UNNECESSARY).longValueExact().takeIf { it > 0 }
    } catch (_: ArithmeticException) { null }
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
