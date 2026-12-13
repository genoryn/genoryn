package io.genoryn.wallet

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.core.content.FileProvider
import android.content.pm.PackageManager
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.util.UUID

/** Disposable devnet wallets only. Neither assertion messages nor logs contain secrets. */
@RunWith(AndroidJUnit4::class)
class NativeWalletTest {
    private fun result(raw: String): JSONObject {
        val reply = JSONObject(raw)
        assertTrue("Native operation failed", reply.optBoolean("ok"))
        return reply.optJSONObject("data") ?: JSONObject()
    }
    private fun api(path: String, body: JSONObject? = null) = result(NativeBridge.request(if(body==null)"GET" else "POST",path,body?.toString()?:"null"))
    private fun json(vararg pairs:Pair<String,Any>)=JSONObject().apply{pairs.forEach{(k,v)->put(k,v)}}
    private fun initialize(directory: File) {
        assertTrue("Test directory could not be created", directory.isDirectory || directory.mkdirs())
        result(NativeBridge.initialize(directory.absolutePath, "devnet"))
    }
    @Test fun everyLanguageFormatsEngineErrorsOnAndroidIcu() {
        val context=InstrumentationRegistry.getInstrumentation().targetContext
        for(language in Translations.languages.keys) {
            val translations=Translations(context,language)
            assertTrue(translations.error("wrong password").isNotBlank())
            assertTrue(translations.error("use https:// for remote nodes: http://invalid.example").isNotBlank())
            assertTrue(translations.error("an unmatched engine message: child message").isNotBlank())
            assertEquals("7",translations.t("{n}","n" to 7))
        }
    }

    @Test fun updateInstallerProviderExposesOnlyItsCacheDirectory() {
        val context=InstrumentationRegistry.getInstrumentation().targetContext
        val authority=context.packageName+".files"
        val provider=context.packageManager.resolveContentProvider(authority,0)
        val packageInfo=context.packageManager.getPackageInfo(context.packageName,PackageManager.GET_PERMISSIONS)
        if(BuildConfig.DISTRIBUTION=="play") {
            assertNull("Play must not expose an APK installation provider",provider)
            assertFalse("Play must not request APK installation permission",packageInfo.requestedPermissions?.contains("android.permission.REQUEST_INSTALL_PACKAGES")==true)
            return
        }
        assertNotNull("Update provider must exist",provider)
        assertFalse("Update provider must not be exported",provider!!.exported)
        assertTrue("Installer access must be granted per URI",provider.grantUriPermissions)
        assertTrue("Explicit package installation permission must be declared",packageInfo.requestedPermissions?.contains("android.permission.REQUEST_INSTALL_PACKAGES") == true)
        val directory=File(context.cacheDir,"updates").apply{mkdirs()}
        val allowed=File(directory,"qa-${UUID.randomUUID()}.apk")
        try {
            allowed.writeText("not an APK; URI policy test only")
            val uri=FileProvider.getUriForFile(context,authority,allowed)
            assertEquals("content",uri.scheme)
            assertEquals(authority,uri.authority)
            val outside=File(context.noBackupFilesDir,"private-wallet-test")
            try {
                FileProvider.getUriForFile(context,authority,outside)
                fail("Wallet data must never be shareable by the update provider")
            } catch (_: IllegalArgumentException) { /* Expected: outside the single updates/ root. */ }
        } finally { allowed.delete() }
    }

    @Test fun encryptedBackupAndRecoveryRemainCompatibleAcrossNativeSessions() {
        check(BuildConfig.DEBUG && BuildConfig.WALLET_NETWORK=="devnet")
        val context=InstrumentationRegistry.getInstrumentation().targetContext
        val root=File(context.noBackupFilesDir,"qa-${UUID.randomUUID()}")
        val password="Genoryn QA "+UUID.randomUUID().toString()
        val backupPassword="Genoryn backup QA "+UUID.randomUUID().toString()
        val replacement="Genoryn import QA "+UUID.randomUUID().toString()
        try {
            initialize(File(root,"first"))
            val created=api("/api/wallets/add",json("name" to "Disposable QA", "password" to password))
            val id=created.getString("id")
            val phrase=created.getString("mnemonic")
            assertEquals(24,phrase.trim().split(Regex("\\s+")).size)
            val listed=api("/api/wallets?_poll=1").getJSONArray("wallets")
            assertEquals(1,listed.length())
            assertTrue(listed.getJSONObject(0).getBoolean("unlocked"))
            api("/api/lock",JSONObject())
            val rejected=JSONObject(NativeBridge.request("POST","/api/unlock",json("password" to "not the wallet password").toString()))
            assertFalse("Wrong password must fail",rejected.optBoolean("ok"))
            api("/api/unlock",json("password" to password))
            val exported=api("/api/wallets/export",json("id" to id,"password" to password,"backup_password" to backupPassword)).getString("data")
            assertFalse("Backup must not contain the recovery phrase",exported.contains(phrase))
            assertFalse("Backup must not contain the password",exported.contains(password))
            result(NativeBridge.close())

            initialize(File(root,"imported"))
            val imported=api("/api/wallets/import",json("name" to "Imported QA","data" to exported,"password" to replacement,"backup_password" to backupPassword))
            val recovered=api("/api/wallets/reveal",json("id" to imported.getString("id"),"password" to replacement)).getString("mnemonic")
            assertTrue("Encrypted backup must preserve the recovery phrase",phrase==recovered)
            api("/api/wallets/lock-all",JSONObject())
            assertFalse(api("/api/wallets?_poll=1").getJSONArray("wallets").getJSONObject(0).getBoolean("unlocked"))
            result(NativeBridge.close())

            initialize(File(root,"restored"))
            val restored=api("/api/wallets/add",json("name" to "Restored QA","password" to replacement,"mnemonic" to phrase,"birthday" to 0))
            val restoredPhrase=api("/api/wallets/reveal",json("id" to restored.getString("id"),"password" to replacement)).getString("mnemonic")
            assertTrue("Recovery phrase must restore unchanged",phrase==restoredPhrase)
        } finally {
            runCatching { NativeBridge.close() }
            val base=context.noBackupFilesDir.canonicalFile
            val target=root.canonicalFile
            check(target.parentFile==base && target.name.startsWith("qa-"))
            target.deleteRecursively()
        }
    }
}
