package io.genoryn.wallet

import android.os.SystemClock
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.math.BigDecimal
import java.net.URL
import javax.net.ssl.HttpsURLConnection

/** Display only. Never put quote data into the wallet engine, balance or payment review. */
internal data class ReferencePrice(
    val btc: BigDecimal, val usd: BigDecimal?, val lowConfidence: Boolean, val expires: Long
) {
    companion object {
        fun eligible(network: String, nodes: List<String>) =
            network == "mainnet" && nodes.size == 1 && nodes.first().trimEnd('/') == "https://genoryn.io"

        // Same acceptance windows and fixed-point cross-check as the public market.
        fun validated(
            now: Long, snapshotAt: Long, priceAt: Long, verified: Boolean, quality: String,
            priced: Long, age: Long, scaled: String, price: Double, reference: Double,
            fxAt: Long, rate: Double
        ): ReferencePrice? {
            if (snapshotAt !in now - 180..now + 60 || priceAt !in now - 180..now + 60 ||
                !verified || priced <= 0 || age !in 0..259200 ||
                quality !in setOf("reliable", "moderate", "low_confidence", "low_liquidity") ||
                !scaled.matches(Regex("[1-9][0-9]{0,38}")) ||
                scaled.toDouble() / 1e6 != price || price != reference) return null

            val btc = BigDecimal(scaled).movePointLeft(14)
            val fx = fxAt in now - 1800..now + 60 && rate.isFinite() && rate >= 0.0000005 &&
                rate * 1e6 <= 9007199254740991.0
            return ReferencePrice(
                btc, if (fx) btc.multiply(BigDecimal.valueOf(rate)) else null,
                quality.startsWith("low_"),
                minOf(minOf(snapshotAt, priceAt) + 180, if (fx) fxAt + 1800 else Long.MAX_VALUE)
            )
        }
    }
}

/** Fixed public GETs, only on the default mainnet node. No account, address or amount
 * is sent. The in-memory throttle is shared by all wallets in this process. */
internal class PriceReader {
    private val gate = Mutex()
    private var next = 0L
    private var cached: ReferencePrice? = null

    suspend fun read(network: String, nodes: List<String>): ReferencePrice? {
        if (!ReferencePrice.eligible(network, nodes)) return null
        return gate.withLock {
            if (SystemClock.elapsedRealtime() >= next) {
                next = SystemClock.elapsedRealtime() + 60_000
                cached = withContext(Dispatchers.IO) { refresh() }
            }
            cached?.takeIf { System.currentTimeMillis() / 1000 <= it.expires }
        }
    }

    private fun refresh(): ReferencePrice? {
        val book = get("swap/market") ?: return null
        val m = book.optJSONObject("market") ?: return null
        val fx = get("btc-price")
        fun JSONObject.integer(key: String) = when (val n = opt(key)) {
            is Int -> n.toLong()
            is Long -> n
            else -> -1L
        }
        fun JSONObject.number(key: String) = (opt(key) as? Number)?.toDouble() ?: Double.NaN
        return ReferencePrice.validated(
            System.currentTimeMillis() / 1000, book.integer("now"), book.integer("price_at"),
            m.opt("status") == "verified", m.optString("market_status"), m.integer("priced"),
            m.integer("freshness_secs"), book.opt("price_scaled") as? String ?: return null,
            m.number("price"), m.number("reference_price"),
            fx?.integer("time") ?: -1L, fx?.number("USD") ?: Double.NaN
        )
    }

    private fun get(path: String): JSONObject? = try {
        val connection = URL("https://genoryn.io/v1/$path").openConnection() as HttpsURLConnection
        try {
            connection.instanceFollowRedirects = false
            connection.useCaches = false
            connection.connectTimeout = 5000
            connection.readTimeout = 5000
            connection.setRequestProperty("Accept", "application/json")
            connection.setRequestProperty("User-Agent", "Genoryn-Android/" + BuildConfig.VERSION_NAME)
            check(connection.responseCode == 200 && connection.contentLengthLong <= 65536)
            connection.inputStream.use { input ->
                val bytes = ByteArray(65537)
                var n = 0
                while (n < bytes.size) {
                    val read = input.read(bytes, n, bytes.size - n)
                    if (read < 0) break
                    n += read
                }
                check(n < bytes.size)
                JSONObject(String(bytes, 0, n, Charsets.UTF_8))
            }
        } finally { connection.disconnect() }
    } catch (_: Exception) { null }
}
