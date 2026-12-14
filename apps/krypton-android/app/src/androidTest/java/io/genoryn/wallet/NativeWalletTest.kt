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
    private fun passwordRejected(password:String) {
        val reply=JSONObject(NativeBridge.request("POST","/api/unlock",json("password" to password).toString()))
        assertFalse("Another wallet's password must not unlock the selected wallet",reply.optBoolean("ok"))
    }

    @Test fun multipleWalletsKeepPasswordsAndSelectionIndependent() {
        check(BuildConfig.DEBUG&&BuildConfig.WALLET_NETWORK=="devnet")
        val context=InstrumentationRegistry.getInstrumentation().targetContext
        val root=File(context.noBackupFilesDir,"qa-${UUID.randomUUID()}")
        val firstPassword="First wallet QA "+UUID.randomUUID()
        val secondPassword="Second wallet QA "+UUID.randomUUID()
        val changedPassword="Changed wallet QA "+UUID.randomUUID()
        try {
            initialize(root)
            val activity = api("/api/sync-status?_poll=1")
            assertEquals("light", activity.getString("mode"))
            assertFalse(activity.getBoolean("round_active"))
            assertEquals(0L, activity.getLong("session_bytes"))
            assertFalse(activity.has("synced_height"))
            val first=api("/api/wallets/add",json("name" to "First QA","password" to firstPassword)).getString("id")
            val firstAddress=api("/api/state?_poll=1").getString("address")
            val requests = api("/api/sync-status?_poll=1").getLong("session_requests")
            val snapshot = api("/api/wallets?snapshot=1&_poll=1")
            assertTrue(firstAddress == snapshot.optString("address"))
            assertEquals(requests, api("/api/sync-status?_poll=1").getLong("session_requests"))
            val denied=JSONObject(NativeBridge.request("POST","/api/wallets/add",json("name" to "Unconfirmed QA","password" to secondPassword,"owner_password" to secondPassword).toString()))
            assertFalse("Adding a wallet requires the active owner's password",denied.optBoolean("ok"))
            assertEquals(1,api("/api/wallets?_poll=1").getJSONArray("wallets").length())
            val second=api("/api/wallets/add",json("name" to "Second QA","password" to secondPassword,"owner_password" to firstPassword)).getString("id")
            assertTrue("Wallet IDs must be distinct",first!=second)
            assertEquals(2,api("/api/wallets?_poll=1").getJSONArray("wallets").length())
            assertEquals(first,api("/api/wallets?_poll=1").getString("active"))
            api("/api/wallets/use",json("id" to second))
            val secondState = api("/api/state?_poll=1")
            val secondAddress = secondState.getString("address")
            assertEquals("light", secondState.getJSONObject("android_sync").getString("mode"))
            assertFalse(secondState.getBoolean("node_running"))
            assertTrue("Wallet addresses must be distinct",firstAddress!=secondAddress)
            // Stale approvals cannot submit to a different active wallet, even while it is open.
            assertTrue(api("/api/state?_poll=1").getBoolean("unlocked"))
            for (request in listOf(json("expected_wallet_id" to first), JSONObject())) {
                val rejection = JSONObject(NativeBridge.request("POST", "/api/send", request.toString()))
                assertFalse("Sending requires the reviewed wallet", rejection.optBoolean("ok"))
                assertTrue("Sender must be checked before payment processing", rejection.optString("error") == "wallet locked")
            }
            api("/api/wallets/lock-all",JSONObject())
            assertFalse(api("/api/wallets?snapshot=1&_poll=1").has("address"))

            for((id,password,otherPassword,address) in listOf(
                listOf(first,firstPassword,secondPassword,firstAddress),
                listOf(second,secondPassword,firstPassword,secondAddress)
            )) {
                api("/api/wallets/use",json("id" to id))
                assertEquals(id,api("/api/wallets?_poll=1").getString("active"))
                passwordRejected(otherPassword)
                api("/api/unlock",json("password" to password))
                val state=api("/api/state?_poll=1")
                assertEquals(id,state.getJSONObject("active").getString("id"))
                assertTrue("Selection must expose the selected wallet's address",state.getString("address")==address)
                assertEquals(0L,state.getJSONObject("balance").getLong("total"))
                assertEquals(0,api("/api/history?_poll=1").getJSONArray("items").length())
                val rows=api("/api/wallets?_poll=1").getJSONArray("wallets")
                for(index in 0 until rows.length()) {
                    val row=rows.getJSONObject(index)
                    assertEquals("Unlocking one wallet must not unlock another",row.getString("id")==id,row.getBoolean("unlocked"))
                }
                api("/api/wallets/lock-all",JSONObject())
            }
            api("/api/unlock",json("password" to secondPassword))
            api("/api/wallets/password",json("id" to second,"old" to secondPassword,"new" to changedPassword))
            api("/api/wallets/lock-all",JSONObject())
            passwordRejected(secondPassword)
            api("/api/unlock",json("password" to changedPassword))
            result(NativeBridge.close())

            initialize(root)
            val reopened=api("/api/wallets?_poll=1")
            assertEquals(second,reopened.getString("active"))
            assertEquals(2,reopened.getJSONArray("wallets").length())
            for(index in 0 until reopened.getJSONArray("wallets").length())assertFalse(reopened.getJSONArray("wallets").getJSONObject(index).getBoolean("unlocked"))
            api("/api/unlock",json("password" to changedPassword))
            assertTrue("Changed password must reopen only its original wallet",api("/api/state?_poll=1").getString("address")==secondAddress)
            api("/api/wallets/use",json("id" to first))
            passwordRejected(changedPassword)
            api("/api/unlock",json("password" to firstPassword))
            assertTrue("The other wallet's password must remain unchanged",api("/api/state?_poll=1").getString("address")==firstAddress)
        } finally {
            result(NativeBridge.close())
            val base=context.noBackupFilesDir.canonicalFile
            val target=root.canonicalFile
            check(target.parentFile==base&&target.name.startsWith("qa-"))
            assertTrue("Disposable multiwallet fixture must be removed",!target.exists()||target.deleteRecursively())
        }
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
        val existingPassword="Existing wallet QA "+UUID.randomUUID().toString()
        try {
            initialize(File(root,"first"))
            val created=api("/api/wallets/add",json("name" to "Disposable QA", "password" to password))
            val id=created.getString("id")
            val phrase=created.getString("mnemonic")
            val address=api("/api/state?_poll=1").getString("address")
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
            val existingImported=api("/api/wallets/add",json("name" to "Existing QA","password" to existingPassword)).getString("id")
            val imported=api("/api/wallets/import",json("name" to "Imported QA","data" to exported,"password" to replacement,"backup_password" to backupPassword,"owner_password" to existingPassword))
            assertEquals(2,api("/api/wallets?_poll=1").getJSONArray("wallets").length())
            assertEquals(existingImported,api("/api/wallets?_poll=1").getString("active"))
            api("/api/wallets/use",json("id" to imported.getString("id")))
            assertTrue("Importing beside an existing wallet must select the imported address",api("/api/state?_poll=1").getString("address")==address)
            val recovered=api("/api/wallets/reveal",json("id" to imported.getString("id"),"password" to replacement)).getString("mnemonic")
            assertTrue("Encrypted backup must preserve the recovery phrase",phrase==recovered)
            api("/api/wallets/lock-all",JSONObject())
            assertFalse(api("/api/wallets?_poll=1").getJSONArray("wallets").getJSONObject(0).getBoolean("unlocked"))
            result(NativeBridge.close())

            initialize(File(root,"restored"))
            api("/api/wallets/add",json("name" to "Existing QA","password" to existingPassword))
            val restored=api("/api/wallets/add",json("name" to "Restored QA","password" to replacement,"mnemonic" to phrase,"birthday" to 0,"owner_password" to existingPassword))
            assertEquals(2,api("/api/wallets?_poll=1").getJSONArray("wallets").length())
            api("/api/wallets/use",json("id" to restored.getString("id")))
            assertTrue("Restoring beside an existing wallet must preserve its address",api("/api/state?_poll=1").getString("address")==address)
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
