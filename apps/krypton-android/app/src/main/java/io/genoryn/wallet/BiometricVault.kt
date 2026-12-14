package io.genoryn.wallet

import android.content.Context
import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.AtomicFile
import android.util.Base64
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricPrompt
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity
import org.json.JSONObject
import java.io.File
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

enum class BiometricOutcome { SUCCESS, CANCELLED, UNAVAILABLE }

/** Optional per-wallet convenience. Only authenticated, device-bound ciphertext is stored. */
class BiometricVault(private val context: Context) {
    private val store get() = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
    private fun valid(id: String): String { require(Regex("[a-f0-9]{16}").matches(id)); return id }
    private fun alias(id: String) = "genoryn-${BuildConfig.WALLET_NETWORK}-${valid(id)}"
    private fun file(id: String) = File(context.noBackupFilesDir, "biometric-v1/${valid(id)}.json")
    fun available(): Boolean = runCatching { BiometricManager.from(context).canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG) == BiometricManager.BIOMETRIC_SUCCESS }.getOrDefault(false)
    fun enabled(id: String): Boolean = runCatching { file(id).isFile && store.containsAlias(alias(id)) }.getOrDefault(false)
    fun remove(id: String) {
        runCatching { file(id).delete(); if (store.containsAlias(alias(id))) store.deleteEntry(alias(id)) }
    }

    fun enroll(activity: FragmentActivity, id: String, password: String, t: Translations,
               validContext: () -> Boolean, result: (BiometricOutcome) -> Unit): BiometricPrompt? {
        var secret: ByteArray? = null
        try {
            if(!available() || !validContext()) { result(BiometricOutcome.UNAVAILABLE); return null }
            remove(id)
            val builder = KeyGenParameterSpec.Builder(alias(id), KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256).setUserAuthenticationRequired(true).setInvalidatedByBiometricEnrollment(true)
            if(Build.VERSION.SDK_INT >= 30) builder.setUserAuthenticationParameters(0, KeyProperties.AUTH_BIOMETRIC_STRONG)
            else builder.setUserAuthenticationValidityDurationSeconds(-1)
            val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
            generator.init(builder.build())
            val cipher = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.ENCRYPT_MODE, generator.generateKey()) }
            secret = password.toByteArray(Charsets.UTF_8)
            return prompt(activity, cipher, t.t("Set up biometrics"), "Genoryn Krypton", null, t.t("Cancel"), success = { authenticated ->
                try {
                    if (!validContext()) { remove(id); result(BiometricOutcome.CANCELLED); return@prompt }
                    val encrypted = authenticated.doFinal(secret)
                    val destination = file(id)
                    check(destination.parentFile?.isDirectory == true || destination.parentFile?.mkdirs() == true)
                    val atomic = AtomicFile(destination)
                    val out = atomic.startWrite()
                    try {
                        val data = JSONObject().put("iv", Base64.encodeToString(authenticated.iv, Base64.NO_WRAP))
                            .put("data", Base64.encodeToString(encrypted, Base64.NO_WRAP)).toString().toByteArray(Charsets.UTF_8)
                        out.write(data); atomic.finishWrite(out)
                    } catch(e: Exception) { atomic.failWrite(out); throw e }
                    result(BiometricOutcome.SUCCESS)
                } catch (_: Exception) { remove(id); result(BiometricOutcome.UNAVAILABLE) }
                finally { secret?.fill(0); secret = null }
            }, failure = { cancelled -> secret?.fill(0); secret = null; remove(id); result(if(cancelled)BiometricOutcome.CANCELLED else BiometricOutcome.UNAVAILABLE) })
        } catch (_: Exception) { secret?.fill(0); remove(id); result(BiometricOutcome.UNAVAILABLE); return null }
    }

    fun unlock(activity: FragmentActivity, id: String, t: Translations,
               validContext: () -> Boolean, success: (String) -> Unit, failure: (Boolean) -> Unit,
               title: String = t.t("Biometric unlock"), subtitle: String = "Genoryn Krypton",
               description: String? = null, negative: String = t.t("Cancel")): BiometricPrompt? {
        try {
            if (!validContext()) { failure(true); return null }
            val path = file(id)
            check(path.length() in 1..65536)
            val record = JSONObject(path.readText(Charsets.UTF_8))
            val iv = Base64.decode(record.getString("iv"), Base64.NO_WRAP)
            val encrypted = Base64.decode(record.getString("data"), Base64.NO_WRAP)
            val key = store.getKey(alias(id), null) as SecretKey
            val cipher = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, iv)) }
            return prompt(activity, cipher, title, subtitle, description, negative, success = { authenticated ->
                if (!validContext()) { failure(true); return@prompt }
                val clear = try { authenticated.doFinal(encrypted) }
                catch (_: Exception) { remove(id); failure(false); return@prompt }
                try { if(validContext()) success(clear.toString(Charsets.UTF_8)) else failure(true) }
                finally { clear.fill(0) }
            }, failure = failure)
        } catch (_: Exception) { remove(id); failure(false); return null }
    }

    private fun prompt(activity: FragmentActivity, cipher: Cipher, title: String, subtitle: String,
                       description: String?, negative: String, success: (Cipher) -> Unit, failure: (Boolean) -> Unit): BiometricPrompt {
        var completed = false
        val prompt = BiometricPrompt(activity, ContextCompat.getMainExecutor(context), object : BiometricPrompt.AuthenticationCallback() {
            override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                if (completed) return
                completed = true
                val authenticated = result.cryptoObject?.cipher
                // A delayed callback from a previous prompt must never authorize this cipher.
                if (authenticated === cipher) success(cipher) else failure(false)
            }
            override fun onAuthenticationError(errorCode: Int, errString: CharSequence) {
                if (completed) return
                completed = true
                failure(errorCode in setOf(BiometricPrompt.ERROR_CANCELED, BiometricPrompt.ERROR_USER_CANCELED, BiometricPrompt.ERROR_NEGATIVE_BUTTON))
            }
        })
        val info = BiometricPrompt.PromptInfo.Builder().setTitle(title).setSubtitle(subtitle).setNegativeButtonText(negative)
            .setConfirmationRequired(true).setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_STRONG)
        if (!description.isNullOrBlank()) info.setDescription(description)
        prompt.authenticate(info.build(), BiometricPrompt.CryptoObject(cipher))
        return prompt
    }
}
