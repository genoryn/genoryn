package io.genoryn.wallet

import java.math.BigDecimal
import java.math.RoundingMode

/** Public, display-only terms. This type has no path to the payment form or native bridge. */
internal class OfferReview private constructor(
    val id: String, val buy: Boolean, val gnr: Long, val sats: Long, val expires: Long, val at: Long
) {
    val price: String get() = BigDecimal.valueOf(sats).movePointRight(8)
        .divide(BigDecimal.valueOf(gnr), 8, RoundingMode.HALF_UP).stripTrailingZeros().toPlainString()
    fun fresh(now: Long) = at in now - 90..now + 30 && expires > now + 900

    companion object {
        private val link = Regex("""https://(?:genoryn\.io/exchange|genoryn\.(?:trade|exchange)/)#offer=([a-f0-9]{32})""")
        private val fullId = Regex("[a-f0-9]{32}")

        // No URI normalization, userinfo, ports, search parameters or shortened IDs.
        fun id(raw: String): String? =
            if (raw.length > 96) null else link.matchEntire(raw)?.groupValues?.get(1)

        fun checked(
            now: Long, at: Long, selected: String, id: String, network: String, btcNetwork: String,
            online: Boolean, seen: Long, expires: Long, gnr: Long, sats: Long, side: String,
            backed: Boolean, deposited: Boolean
        ): OfferReview? {
            if (!fullId.matches(selected) || id != selected || at !in now - 90..now + 30 ||
                network != "mainnet" || btcNetwork != "main" || !online || seen !in at - 180..at + 30 ||
                expires !in maxOf(now, at) + 901..at + 366 * 86400 + 60 ||
                gnr !in 1L..2_100_000_000_000_000L || sats !in 10_000L..100_000_000_000L) return null
            val buy = side == "sell_gnr"
            if (if (buy) !backed else side != "buy_gnr" || !deposited) return null
            return OfferReview(id, buy, gnr, sats, expires, at)
        }
    }
}
