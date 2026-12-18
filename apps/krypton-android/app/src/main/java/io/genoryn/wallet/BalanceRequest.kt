package io.genoryn.wallet

import java.math.BigInteger
import java.security.KeyFactory
import java.security.MessageDigest
import java.security.interfaces.RSAPublicKey
import java.security.spec.MGF1ParameterSpec
import java.security.spec.RSAPublicKeySpec
import java.security.spec.X509EncodedKeySpec
import java.util.Base64
import javax.crypto.Cipher
import javax.crypto.spec.OAEPParameterSpec
import javax.crypto.spec.PSource

/** An untrusted request is just a short-lived encryption key. It does not prove its origin. */
internal class BalanceRequest private constructor(
    private val tag: String, val expires: Long, private val nonce: String,
    private val key: RSAPublicKey, val code: String
) {
    val domain = if (tag == "e") "genoryn.exchange" else "genoryn.trade"
    fun valid(now: Long) = now > 0 && expires - now in 1L..195L

    fun encrypt(atoms: Long, now: Long): String {
        require(valid(now) && atoms in 0L..2_100_000_000_000_000L)
        val cipher = Cipher.getInstance("RSA/ECB/OAEPWithSHA-256AndMGF1Padding")
        // Android providers may otherwise default MGF1 to SHA-1, unlike Web Crypto.
        cipher.init(Cipher.ENCRYPT_MODE, key, OAEPParameterSpec(
            "SHA-256", "MGF1", MGF1ParameterSpec.SHA256, PSource.PSpecified.DEFAULT
        ))
        val plain = "GNRB1:$tag:$expires:$nonce:android:$now:$atoms:-".toByteArray(Charsets.UTF_8)
        return try {
            val encrypted = cipher.doFinal(plain)
            check(encrypted.size == 384)
            "GNRB1:" + encoder.encodeToString(encrypted)
        } finally { plain.fill(0) }
    }

    companion object {
        // RSA-3072 with e=65537 in canonical DER SubjectPublicKeyInfo is 422 bytes.
        const val LENGTH = 615
        private val grammar = Regex("GNRV1:([et]):([1-9][0-9]{9}):([0-9a-f]{32}):([a-zA-Z0-9_-]{563})")
        private val encoder = Base64.getUrlEncoder().withoutPadding()
        private const val HEX = "0123456789ABCDEF"

        fun parse(raw: String, now: Long): BalanceRequest? {
            if (raw.length != LENGTH || now <= 0) return null
            val (tag, end, nonce, encoded) = grammar.matchEntire(raw)?.destructured ?: return null
            val expires = end.toLong()
            if (expires - now !in 1L..195L) return null
            return try {
                val der = Base64.getUrlDecoder().decode(encoded)
                val factory = KeyFactory.getInstance("RSA")
                val key = factory.generatePublic(X509EncodedKeySpec(der)) as RSAPublicKey
                if (key.modulus.bitLength() != 3072 || key.modulus.signum() <= 0 || !key.modulus.testBit(0) ||
                    key.publicExponent != BigInteger.valueOf(65537L)) return null
                val canonical = factory.generatePublic(RSAPublicKeySpec(key.modulus, key.publicExponent))
                if (encoder.encodeToString(canonical.encoded) != encoded) return null
                val hash = MessageDigest.getInstance("SHA-256").digest(raw.toByteArray(Charsets.US_ASCII))
                val code = buildString {
                    for (i in 0..4) {
                        val byte = hash[i].toInt() and 255
                        append(HEX[byte ushr 4])
                        if (i == 2) append('-')
                        append(HEX[byte and 15])
                    }
                }
                BalanceRequest(tag, expires, nonce, key, code)
            } catch (_: Exception) { null }
        }
    }
}

/** Single in-memory review. Neither the account ID nor the session goes into the reply. */
internal class BalancePreview(
    val request: BalanceRequest, val owner: String, val epoch: Int, val atoms: Long
) {
    fun matches(active: String, session: Int, current: Long?, now: Long): Boolean =
        owner.isNotBlank() && owner == active && epoch == session && current == atoms && request.valid(now)

    companion object {
        fun available(network: String, verified: Boolean, hidden: Boolean, ageMs: Long, spendable: Any?, reserved: Any?): Long? {
            if (network != "mainnet" || !verified || hidden || ageMs !in 0L..15_000L) return null
            val balance = WalletFormat.visibleTotal(spendable, 0, active = true, hidden = false) ?: return null
            val held = WalletFormat.visibleTotal(reserved, 0, active = true, hidden = false) ?: return null
            if (held > balance) return null
            return PaymentLimits.available(balance, held)
        }
    }
}
