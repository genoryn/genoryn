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

/** Optional per-wallet convenience. Only authenticated, device-bound ciphertext is stored. */
class BiometricVault(private val context: Context) {
    private val store get() = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
    private fun valid(id: String): String { require(Regex("[a-f0-9]{16}").matches(id)); return id }
    private fun alias(id: String) = "genoryn-${BuildConfig.WALLET_NETWORK}-${valid(id)}"
    private fun file(id: String) = File(context.noBackupFilesDir, "biometric-v1/${valid(id)}.json")
    fun available(): Boolean = BiometricManager.from(context).canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG) == BiometricManager.BIOMETRIC_SUCCESS
    fun enabled(id: String): Boolean = runCatching { file(id).isFile && store.containsAlias(alias(id)) }.getOrDefault(false)
    fun remove(id: String) {
        runCatching { file(id).delete(); if (store.containsAlias(alias(id))) store.deleteEntry(alias(id)) }
    }

    fun enroll(activity: FragmentActivity, id: String, password: String, t: Translations, result: (Boolean) -> Unit) {
        try {
            if(!available()) { result(false); return }
            remove(id)
            val builder = KeyGenParameterSpec.Builder(alias(id), KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256).setUserAuthenticationRequired(true).setInvalidatedByBiometricEnrollment(true)
            if(Build.VERSION.SDK_INT >= 30) builder.setUserAuthenticationParameters(0, KeyProperties.AUTH_BIOMETRIC_STRONG)
            else builder.setUserAuthenticationValidityDurationSeconds(-1)
            val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
            generator.init(builder.build())
            val cipher = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.ENCRYPT_MODE, generator.generateKey()) }
            val secret = password.toByteArray(Charsets.UTF_8)
            prompt(activity, cipher, t, success = { authenticated ->
                try {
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
                    result(true)
                } catch (_: Exception) { remove(id); result(false) }
                finally { secret.fill(0) }
            }, failure = { secret.fill(0); remove(id); result(false) })
        } catch (_: Exception) { remove(id); result(false) }
    }

    fun unlock(activity: FragmentActivity, id: String, t: Translations, success: (String) -> Unit, failure: () -> Unit) {
        try {
            val path = file(id)
            check(path.length() in 1..65536)
            val record = JSONObject(path.readText(Charsets.UTF_8))
            val iv = Base64.decode(record.getString("iv"), Base64.NO_WRAP)
            val encrypted = Base64.decode(record.getString("data"), Base64.NO_WRAP)
            val key = store.getKey(alias(id), null) as SecretKey
            val cipher = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, iv)) }
            prompt(activity, cipher, t, success = { authenticated ->
                try {
                    val clear = authenticated.doFinal(encrypted)
                    try { success(clear.toString(Charsets.UTF_8)) } finally { clear.fill(0) }
                } catch (_: Exception) { remove(id); failure() }
            }, failure = failure)
        } catch (_: Exception) { remove(id); failure() }
    }

    private fun prompt(activity: FragmentActivity, cipher: Cipher, t: Translations, success: (Cipher) -> Unit, failure: () -> Unit) {
        val prompt = BiometricPrompt(activity, ContextCompat.getMainExecutor(context), object : BiometricPrompt.AuthenticationCallback() {
            override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                val authenticated = result.cryptoObject?.cipher
                if(authenticated != null) success(authenticated) else failure()
            }
            override fun onAuthenticationError(errorCode: Int, errString: CharSequence) { failure() }
        })
        prompt.authenticate(BiometricPrompt.PromptInfo.Builder().setTitle(t.t("Biometric unlock"))
            .setSubtitle("Genoryn Krypton").setNegativeButtonText(t.t("Cancel"))
            .setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_STRONG).build(), BiometricPrompt.CryptoObject(cipher))
    }
}
