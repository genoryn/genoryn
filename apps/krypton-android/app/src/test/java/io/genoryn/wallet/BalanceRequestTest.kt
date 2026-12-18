package io.genoryn.wallet

import org.junit.Assert.*
import org.junit.Test
import java.math.BigInteger
import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.MessageDigest
import java.security.interfaces.RSAPublicKey
import java.security.spec.MGF1ParameterSpec
import java.security.spec.RSAPublicKeySpec
import java.util.Base64
import javax.crypto.Cipher
import javax.crypto.spec.OAEPParameterSpec
import javax.crypto.spec.PSource

class BalanceRequestTest {
    companion object {
        // Ephemeral test-only Web Crypto peer, unrelated to any wallet.
        private val pair by lazy {
            KeyPairGenerator.getInstance("RSA").apply { initialize(3072) }.generateKeyPair()
        }
        private const val now = 1_800_000_000L
        private const val nonce = "0123456789abcdef0123456789abcdef"
        private val encoder = Base64.getUrlEncoder().withoutPadding()
        private fun request(tag: String = "e", exp: Long = now + 180, der: ByteArray = pair.public.encoded) =
            "GNRV1:$tag:$exp:$nonce:" + encoder.encodeToString(der)
    }

    @Test fun exactWireFormatAndOnlySpendableAreRevealedToTheMatchingTab() {
        for (tag in listOf("e", "t")) {
            val raw = request(tag)
            assertEquals(BalanceRequest.LENGTH, raw.length)
            val r = requireNotNull(BalanceRequest.parse(raw, now))
            assertEquals(if (tag == "e") "genoryn.exchange" else "genoryn.trade", r.domain)
            val hash = MessageDigest.getInstance("SHA-256").digest(raw.toByteArray(Charsets.US_ASCII))
            val code = hash.take(5).joinToString("") { "%02X".format(it) }.chunked(5).joinToString("-")
            assertEquals(code, r.code)
            for (amount in listOf(0L, 1L, 123456789L, 2_100_000_000_000_000L)) {
                val out = r.encrypt(amount, now)
                assertTrue(out.matches(Regex("GNRB1:[a-zA-Z0-9_-]{512}")))
                assertNotEquals(out, r.encrypt(amount, now))
                val cipher = Cipher.getInstance("RSA/ECB/OAEPPadding")
                cipher.init(Cipher.DECRYPT_MODE, pair.private, OAEPParameterSpec(
                    "SHA-256", "MGF1", MGF1ParameterSpec.SHA256, PSource.PSpecified.DEFAULT
                ))
                val decoded = cipher.doFinal(Base64.getUrlDecoder().decode(out.substringAfter(':')))
                assertEquals("GNRB1:$tag:${now + 180}:$nonce:android:$now:$amount:-", String(decoded, Charsets.UTF_8))
            }
        }
    }

    @Test fun rejectForeignVersionsOriginsPaddingAndAmbiguousOrExpiredInput() {
        val valid = request()
        for (bad in listOf(
            " $valid", "$valid=", "$valid\n", "https://genoryn.exchange/?req=$valid",
            valid.replace("GNRV1", "GNRB1"), valid.replace("GNRV1", "GNRV2"),
            valid.replace(nonce, nonce.uppercase()), valid.replace(nonce, "０" + nonce.drop(1)),
            request("x"), request("E"), request("", now), request(exp = now), request(exp = now - 1),
            request(exp = now + 196), request(der = ByteArray(422)), request(der = pair.public.encoded + 0),
            valid.dropLast(1) + "F"
        )) assertNull(BalanceRequest.parse(bad, now))
        assertNotNull(BalanceRequest.parse(request(exp = now + 195), now))
        assertNotNull(BalanceRequest.parse(request(exp = now + 1), now))
    }

    @Test fun requireCanonicalRsa3072AndExponent65537() {
        val pub = pair.public as RSAPublicKey
        val different = KeyFactory.getInstance("RSA").generatePublic(
            RSAPublicKeySpec(pub.modulus, BigInteger.valueOf(65539L))
        )
        assertEquals(pair.public.encoded.size, different.encoded.size)
        assertNull(BalanceRequest.parse(request(der = different.encoded), now))
        val short = KeyFactory.getInstance("RSA").generatePublic(
            RSAPublicKeySpec(pub.modulus.shiftRight(1024).setBit(0), pub.publicExponent)
        )
        assertNull(BalanceRequest.parse(request(der = short.encoded), now))
    }

    @Test fun invalidateApprovalOnExpiryOrChangedWalletLockOrAmount() {
        val r = requireNotNull(BalanceRequest.parse(request(), now))
        val card = BalancePreview(r, "owner", 55, 42)
        assertTrue(card.matches("owner", 55, 42, now))
        assertFalse(card.matches("other", 55, 42, now))
        assertFalse(card.matches("owner", 56, 42, now))
        assertFalse(card.matches("owner", 55, null, now))
        assertFalse(card.matches("owner", 55, 43, now))
        assertFalse(card.matches("owner", 55, 42, now + 180))
        assertThrows(IllegalArgumentException::class.java) { r.encrypt(42, now + 180) }
        assertThrows(IllegalArgumentException::class.java) { r.encrypt(-1, now) }
        assertThrows(IllegalArgumentException::class.java) { r.encrypt(Long.MAX_VALUE, now) }
    }

    @Test fun verifiedRecentMainnetBalanceOnly() {
        fun available(network: String = "mainnet", synced: Boolean = true, hidden: Boolean = false,
                      age: Long = 0L, spendable: Any? = 1000, reserved: Any? = 250L) =
            BalancePreview.available(network, synced, hidden, age, spendable, reserved)
        assertEquals(750L, available(age = 15_000))
        assertNull(available(network = "devnet"))
        assertNull(available(synced = false))
        assertNull(available(hidden = true))
        assertNull(available(age = -1))
        assertNull(available(age = 15_001))
        assertNull(available(spendable = 999.5))
        assertNull(available(spendable = "1000"))
        assertNull(available(spendable = null))
        assertNull(available(reserved = null))
        assertNull(available(reserved = 1001))
        assertNull(available(reserved = -1))
    }
}
