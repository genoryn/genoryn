package io.genoryn.wallet

import android.graphics.Bitmap
import androidx.lifecycle.ViewModelProvider
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.util.UUID

/** Compiled only into the test APK. Uses an actual empty devnet wallet, never a fake balance. */
@RunWith(AndroidJUnit4::class)
class VisualWalletTest {
    private fun response(raw: String): JSONObject {
        val value=JSONObject(raw)
        assertTrue("Native visual fixture operation failed",value.optBoolean("ok"))
        return value.optJSONObject("data")?:JSONObject()
    }
    private fun api(path:String,body:JSONObject?=null)=response(NativeBridge.request(if(body==null)"GET" else "POST",path,body?.toString()?:"null"))
    private fun json(vararg values:Pair<String,Any>)=JSONObject().apply{values.forEach{(key,value)->put(key,value)}}

    private fun await(scenario:ActivityScenario<MainActivity>,condition:(WalletModel)->Boolean) {
        val deadline=System.currentTimeMillis()+60_000
        while(System.currentTimeMillis()<deadline) {
            var ready=false
            scenario.onActivity{ready=condition(ViewModelProvider(it)[WalletModel::class.java])}
            if(ready)return
            Thread.sleep(100)
        }
        fail("Visual wallet did not reach the expected state")
    }

    @Test fun realWalletScreensInBothThemesAndAllTenLanguages() {
        assertTrue("Visual QA requires an explicit debug screenshot build",BuildConfig.DEBUG&&BuildConfig.QA_SCREENSHOTS&&BuildConfig.WALLET_NETWORK=="devnet")
        val instrumentation=InstrumentationRegistry.getInstrumentation()
        val context=instrumentation.targetContext
        val preferences=context.getSharedPreferences("appearance",0)
        val oldLanguage=preferences.getString("language",null)
        val oldTheme=preferences.getString("theme",null)
        val password="Visual QA "+UUID.randomUUID().toString()
        val output=File(requireNotNull(context.getExternalFilesDir(null)),"qa-shots")
        check(output.isDirectory||output.mkdirs())
        var scenario:ActivityScenario<MainActivity>?=null
        var fixtureId:String?=null
        try {
            response(NativeBridge.initialize(context.noBackupFilesDir.absolutePath,"devnet"))
            assertEquals("Visual QA refuses to alter an existing wallet",0,api("/api/wallets?_poll=1").getJSONArray("wallets").length())
            val fixture=api("/api/wallets/add",json("name" to "Visual QA","password" to password))
            fixtureId=fixture.getString("id")
            // The generated phrase never goes to a screen, log, file or assertion message.
            fixture.remove("mnemonic")
            response(NativeBridge.close())
            val launched=ActivityScenario.launch(MainActivity::class.java)
            scenario=launched
            await(launched){!it.booting&&it.exists&&!it.busy}
            launched.onActivity{ViewModelProvider(it)[WalletModel::class.java].unlock(password)}
            await(launched){it.unlocked&&it.stateReady&&!it.busy&&it.wallet.optString("address").length>20}
            val screens=listOf("home","send","receive","history","security","settings")
            var captures=0
            for(language in Translations.languages.keys) {
                for(theme in listOf("dark","light")) {
                    launched.onActivity{activity->ViewModelProvider(activity)[WalletModel::class.java].apply{chooseLanguage(language);chooseTheme(theme)}}
                    for(screen in screens) {
                        launched.onActivity{activity->ViewModelProvider(activity)[WalletModel::class.java].navigate(screen)}
                        await(launched){it.unlocked&&it.route==screen&&it.language==language&&it.theme==theme&&it.mnemonic==null}
                        instrumentation.waitForIdleSync()
                        Thread.sleep(if(screen=="receive")1_200 else 450)
                        val image=instrumentation.uiAutomation.takeScreenshot()
                        assertNotNull("A QA screenshot must be available",image)
                        File(output,"android-$language-$theme-$screen.png").outputStream().use{stream->assertTrue(image!!.compress(Bitmap.CompressFormat.PNG,100,stream))}
                        image!!.recycle()
                        captures++
                    }
                }
            }
            assertEquals(120,captures)
        } finally {
            val id=fixtureId
            if(id!=null) {
                // Delete only the fixture created by this test through the engine's authenticated API.
                runCatching{api("/api/wallets/remove",json("id" to id,"password" to password,"permanent" to true))}
                preferences.edit().remove("recovery_$id").apply()
            }
            scenario?.close()
            runCatching{NativeBridge.close()}
            preferences.edit().apply{if(oldLanguage==null)remove("language") else putString("language",oldLanguage);if(oldTheme==null)remove("theme") else putString("theme",oldTheme)}.commit()
        }
    }
}
