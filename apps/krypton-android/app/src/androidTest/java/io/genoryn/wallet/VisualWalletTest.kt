package io.genoryn.wallet

import android.content.ContentValues
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Rect
import android.provider.MediaStore
import android.view.WindowManager
import android.view.accessibility.AccessibilityNodeInfo
import android.view.inspector.WindowInspector
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.material3.Text
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.core.view.WindowCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.ViewModelProvider
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.filters.SdkSuppress
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.util.UUID
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/** Test APK only: a real empty wallet, with no funding, payment or recovery-phrase captures. */
@RunWith(AndroidJUnit4::class)
@SdkSuppress(minSdkVersion = 29)
class VisualWalletTest {
    private fun response(raw: String): JSONObject {
        val value=JSONObject(raw)
        assertTrue("Native visual fixture operation failed",value.optBoolean("ok"))
        return value.optJSONObject("data")?:JSONObject()
    }
    private fun api(path:String,body:JSONObject?=null)=response(NativeBridge.request(if(body==null)"GET" else "POST",path,body?.toString()?:"null"))
    private fun json(vararg values:Pair<String,Any>)=JSONObject().apply{values.forEach{(key,value)->put(key,value)}}

    private fun exportScreenshot(context:Context,image:Bitmap,name:String,runId:String) {
        // Shared QA images survive AGP uninstalling the disposable test application.
        // This exporter is compiled only into the instrumentation APK.
        val resolver=context.contentResolver
        val values=ContentValues().apply {
            put(MediaStore.Images.Media.DISPLAY_NAME,name)
            put(MediaStore.Images.Media.MIME_TYPE,"image/png")
            put(MediaStore.Images.Media.RELATIVE_PATH,"Pictures/GenorynQA/${BuildConfig.BUILD_TYPE}/$runId")
            put(MediaStore.Images.Media.IS_PENDING,1)
        }
        val uri=requireNotNull(resolver.insert(MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY),values))
        try {
            requireNotNull(resolver.openOutputStream(uri)).use{stream->check(image.compress(Bitmap.CompressFormat.PNG,100,stream))}
            check(resolver.update(uri,ContentValues().apply{put(MediaStore.Images.Media.IS_PENDING,0)},null,null)==1)
        } catch(error:Throwable) {
            resolver.delete(uri,null,null)
            throw error
        }
    }

    @Suppress("DEPRECATION")
    private fun navigationVisible(node:AccessibilityNodeInfo,label:String):Boolean {
        if(node.isVisibleToUser&&node.contentDescription?.toString()==label)return true
        for(index in 0 until node.childCount) {
            val child=node.getChild(index)?:continue
            try { if(navigationVisible(child,label))return true } finally { child.recycle() }
        }
        return false
    }

    @Suppress("DEPRECATION")
    private fun awaitChrome(scenario:ActivityScenario<MainActivity>,label:String,expectedNavigation:Boolean,light:Boolean) {
        val instrumentation=InstrumentationRegistry.getInstrumentation()
        val deadline=System.currentTimeMillis()+5_000
        while(System.currentTimeMillis()<deadline) {
            var appearanceReady=false
            scenario.onActivity {
                val insets=WindowCompat.getInsetsController(it.window,it.window.decorView)
                appearanceReady=insets.isAppearanceLightStatusBars==light&&insets.isAppearanceLightNavigationBars==light
            }
            val root=instrumentation.uiAutomation.rootInActiveWindow
            val navigationReady=if(root==null)false else try {
                root.packageName?.toString()==BuildConfig.APPLICATION_ID&&navigationVisible(root,label)==expectedNavigation
            } finally { root.recycle() }
            if(appearanceReady&&navigationReady) {
                // Wait for committed frames after semantics and system-bar appearance change.
                val frames=CountDownLatch(1)
                scenario.onActivity { activity->activity.window.decorView.postOnAnimation { activity.window.decorView.postOnAnimation { frames.countDown() } } }
                assertTrue("The settled screen must draw before capture",frames.await(3,TimeUnit.SECONDS))
                return
            }
            Thread.sleep(100)
        }
        fail("Navigation visibility or system-bar appearance did not match the route and theme")
    }

    private fun await(scenario:ActivityScenario<MainActivity>,timeoutMs:Long=60_000L,condition:(WalletModel)->Boolean) {
        val deadline=android.os.SystemClock.elapsedRealtime()+timeoutMs
        while(android.os.SystemClock.elapsedRealtime()<deadline) {
            var ready=false
            scenario.onActivity{ready=condition(ViewModelProvider(it)[WalletModel::class.java])}
            if(ready)return
            Thread.sleep(100)
        }
        fail("Visual wallet did not reach the expected state")
    }

    private fun awaitControl(label: String, state: String? = null): AccessibilityNodeInfo {
        fun find(node: AccessibilityNodeInfo): AccessibilityNodeInfo? {
            if (node.isVisibleToUser && (node.text?.toString() == label || node.contentDescription?.toString() == label) &&
                (state == null || android.os.Build.VERSION.SDK_INT >= 30 && node.stateDescription?.toString() == state)) return node
            for (i in 0 until node.childCount) node.getChild(i)?.let { find(it) }?.let { return it }
            return null
        }
        val ui = InstrumentationRegistry.getInstrumentation().uiAutomation
        val deadline = android.os.SystemClock.elapsedRealtime() + 10_000
        while (android.os.SystemClock.elapsedRealtime() < deadline) {
            ui.rootInActiveWindow?.let { find(it) }?.let { return it }
            Thread.sleep(100)
        }
        error("Missing QA control: $label")
    }

    // Opt in on a disposable devnet emulator with CAMERA permission. Use the actual
    // camera surface and inject only the decoded text, never a payment or an address.
    private fun scannerLifecycle(scenario: ActivityScenario<MainActivity>) {
        fun withVm(action: WalletModel.() -> Unit) {
            scenario.onActivity { action(ViewModelProvider(it)[WalletModel::class.java]) }
        }
        withVm { chooseLanguage("en") }
        val badge = awaitControl("Node connection")
        val bounds = Rect().also { badge.getBoundsInScreen(it) }
        val density = InstrumentationRegistry.getInstrumentation().targetContext.resources.displayMetrics.density
        assertTrue(bounds.width() >= 48 * density - 1 && bounds.height() >= 48 * density - 1)
        assertTrue(badge.performAction(AccessibilityNodeInfo.ACTION_CLICK))
        awaitControl("Verified height")
        InstrumentationRegistry.getInstrumentation().uiAutomation.performGlobalAction(
            android.accessibilityservice.AccessibilityService.GLOBAL_ACTION_BACK)
        awaitControl("Node connection")

        lateinit var first: AddressScan
        withVm { navigate("send"); startScan(); first = checkNotNull(scan) }
        awaitControl("Close")
        scenario.onActivity {
            assertTrue(it.lifecycle.currentState == Lifecycle.State.RESUMED)
            assertTrue(WindowInspector.getGlobalWindowViews().any { view ->
                val flags = (view.layoutParams as? WindowManager.LayoutParams)?.flags ?: 0
                flags and WindowManager.LayoutParams.FLAG_SECURE != 0 && view.filterTouchesWhenObscured
            })
        }
        val fixture = "SyntheticScanFixture1234"
        withVm {
            check(unlocked && scan === first)
            finishScan(first, fixture)
            finishScan(first, "DuplicateCallback")
            check(paymentForm.fields.recipient == fixture && scan == null && review == null && privacyEpoch == first.epoch)
        }
        awaitControl(fixture)
        withVm {
            check(paymentForm.fields.recipient == fixture && unlocked && route == "send")
            startScan()
            val cancelled = checkNotNull(scan)
            goBack()
            finishScan(cancelled, "CancelledScan")
            check(paymentForm.fields.recipient == fixture && unlocked && scan == null)
            startScan()
            finishScan(checkNotNull(scan), "invalid://payment")
            check(error == "Not a valid address" && paymentForm.fields.recipient == fixture)
            error = ""
            startScan()
            finishScan(checkNotNull(scan), fixture)
            navigate("home")
            navigate("send")
            check(paymentForm.fields == PaymentForm.Fields() && scan == null)
            startScan()
            first = checkNotNull(scan)
        }
        awaitControl("Close")
        scenario.moveToState(Lifecycle.State.CREATED)
        scenario.moveToState(Lifecycle.State.RESUMED)
        await(scenario) { !it.busy && !it.unlocked && it.route == "home" }
        withVm {
            finishScan(first, "ExpiredScan")
            check(privacyEpoch != first.epoch && scan == null && paymentForm.fields == PaymentForm.Fields() && review == null && !unlocked)
        }
        if (android.os.Build.VERSION.SDK_INT >= 30) verifyNodeGeometry(scenario)
    }

    private fun verifyNodeGeometry(scenario: ActivityScenario<MainActivity>) {
        // No wallet data. Exercise every state on the same Compose surface and compare
        // both the button bounds and the position of the content that follows it.
        val verified = LightSyncView(42, 42, "", "idle")
        val state = mutableStateOf(verified)
        scenario.onActivity { activity ->
            val vm = ViewModelProvider(activity)[WalletModel::class.java]
            check(!vm.unlocked)
            activity.setContent {
                GenorynTheme(dark = true) {
                    Column(Modifier.systemBarsPadding()) {
                        NodeIndicator(vm, state.value)
                        Text("Layout marker")
                    }
                }
            }
        }
        val geometry = listOf(verified, verified.copy(problem = "offline"), verified.copy(tip = null),
            verified.copy(verified = 40, phase = "verifying"), verified.copy(problem = "HTTP 429")).map { next ->
            scenario.onActivity { state.value = next }
            val badge = awaitControl("Node connection", next.status)
            val marker = awaitControl("Layout marker")
            Rect().also(badge::getBoundsInScreen) to Rect().also(marker::getBoundsInScreen)
        }
        assertEquals(1, geometry.distinct().size)
    }

    @Test fun realWalletScreensInBothThemesAndAllTenLanguages() {
        val preview=BuildConfig.BUILD_TYPE=="preview"&&BuildConfig.APPLICATION_ID=="io.genoryn.wallet.preview"&&BuildConfig.DISTRIBUTION=="play"&&BuildConfig.WALLET_NETWORK=="mainnet"
        val debug=BuildConfig.BUILD_TYPE=="debug"&&BuildConfig.APPLICATION_ID=="io.genoryn.wallet.debug"&&BuildConfig.WALLET_NETWORK=="devnet"
        assertTrue("Visual QA requires an explicitly isolated screenshot build",BuildConfig.DEBUG&&BuildConfig.QA_SCREENSHOTS&&(debug||preview))
        val network=BuildConfig.WALLET_NETWORK
        val fixtureName=if(preview)"Main wallet" else "Visual QA"
        val instrumentation=InstrumentationRegistry.getInstrumentation()
        val context=instrumentation.targetContext
        val runId=InstrumentationRegistry.getArguments().getString("qaRunId")?:System.currentTimeMillis().toString()
        check(Regex("[0-9]{13,17}").matches(runId))
        val preferences=context.getSharedPreferences("appearance",0)
        val oldLanguage=preferences.getString("language",null)
        val oldTheme=preferences.getString("theme",null)
        val password="Visual QA "+UUID.randomUUID().toString()
        val marker=File(context.cacheDir,"genoryn-visual-fixture.json")
        var scenario:ActivityScenario<MainActivity>?=null
        var fixtureId:String?=null
        try {
            response(NativeBridge.initialize(context.noBackupFilesDir.absolutePath,network))
            if(marker.isFile) {
                // Recover only a prior test fixture, never an unmarked or additional wallet.
                check(marker.length() in 1..4096)
                val previous=JSONObject(marker.readText())
                val previousId=previous.optString("id")
                check(previous.optString("network")==network&&previous.optString("package")==context.packageName&&previous.optString("data")==context.noBackupFilesDir.canonicalPath)
                check(Regex("[a-f0-9]{16}").matches(previousId))
                val previousWallets=api("/api/wallets?_poll=1").getJSONArray("wallets")
                if(previousWallets.length()>0) {
                    assertEquals("Crash recovery refuses additional wallets",1,previousWallets.length())
                    assertTrue("Crash recovery requires the exact prior fixture",previousWallets.getJSONObject(0).optString("id")==previousId&&previousWallets.getJSONObject(0).optString("name")==fixtureName)
                    response(NativeBridge.close())
                    val base=context.noBackupFilesDir.canonicalFile
                    val target=File(base,"engine-v1").canonicalFile
                    check(target.parentFile==base&&target.name=="engine-v1")
                    assertTrue("Crashed disposable fixture must be removed",!target.exists()||target.deleteRecursively())
                    response(NativeBridge.initialize(context.noBackupFilesDir.absolutePath,network))
                }
                preferences.edit().remove("recovery_$previousId").apply()
                check(marker.delete())
            }
            assertEquals("Visual QA refuses to alter an existing wallet",0,api("/api/wallets?_poll=1").getJSONArray("wallets").length())
            val fixture=api("/api/wallets/add",json("name" to fixtureName,"password" to password))
            fixtureId=fixture.getString("id")
            marker.writeText(json("id" to fixtureId,"network" to network,"package" to context.packageName,"data" to context.noBackupFilesDir.canonicalPath).toString())
            // The generated phrase never goes to a screen, log, file or assertion message.
            fixture.remove("mnemonic")
            response(NativeBridge.close())
            val launched=ActivityScenario.launch(MainActivity::class.java)
            scenario=launched
            await(launched){!it.booting&&it.exists&&!it.busy}
            // Optional captures occur before any password has been supplied to the activity.
            if (preview && InstrumentationRegistry.getArguments().getString("qaUnlock") == "true") {
                val label = Translations(context, "en").t("Menu")
                for (theme in listOf("dark", "light")) {
                    launched.onActivity { activity ->
                        ViewModelProvider(activity)[WalletModel::class.java].apply { chooseLanguage("en"); chooseTheme(theme) }
                    }
                    await(launched) { !it.unlocked && it.activeId == fixtureId && it.language == "en" && it.theme == theme }
                    instrumentation.waitForIdleSync()
                    awaitChrome(launched, label, false, theme == "light")
                    Thread.sleep(450)
                    launched.onActivity {
                        val vm = ViewModelProvider(it)[WalletModel::class.java]
                        check(!vm.unlocked && vm.mnemonic == null && vm.activeId == fixtureId && !vm.busy)
                    }
                    val image = requireNotNull(instrumentation.uiAutomation.takeScreenshot())
                    try { exportScreenshot(context, image, "android-en-$theme-unlock.png", runId) }
                    finally { image.recycle() }
                }
            }
            launched.onActivity{ViewModelProvider(it)[WalletModel::class.java].unlock(password)}
            await(launched){it.unlocked&&it.stateReady&&!it.busy&&it.wallet.optString("address").length>20}
            if (debug && InstrumentationRegistry.getArguments().getString("qaScanner") == "true") {
                scannerLifecycle(launched)
                return
            }
            // Give the fresh fixture time to verify its first tip. If peers are unavailable the
            // screenshot must reflect the genuine pending/offline state, never a staged balance.
            val verificationBudget = if (preview) 240_000L else 5_000L
            val firstTipDeadline = android.os.SystemClock.elapsedRealtime() + verificationBudget
            await(launched, timeoutMs = verificationBudget + 5_000L) {
                it.syncView.complete || android.os.SystemClock.elapsedRealtime() >= firstTipDeadline
            }
            val sendOnly = preview && InstrumentationRegistry.getArguments().getString("qaSendOnly") == "true"
            val screens = if (sendOnly) listOf("send") else listOf("home","send","receive","history","security","settings")
            val languages = if (sendOnly) setOf("en") else Translations.languages.keys
            var captures=0
            for(language in languages) {
                val navigationLabel=Translations(context,language).t("Menu")
                for(theme in listOf("dark","light")) {
                    launched.onActivity{activity->ViewModelProvider(activity)[WalletModel::class.java].apply{chooseLanguage(language);chooseTheme(theme)}}
                    for(screen in screens) {
                        launched.onActivity{activity->ViewModelProvider(activity)[WalletModel::class.java].navigate(screen)}
                        await(launched){it.unlocked&&it.route==screen&&it.language==language&&it.theme==theme&&it.mnemonic==null}
                        instrumentation.waitForIdleSync()
                        awaitChrome(launched,navigationLabel,screen in setOf("home","history","security","settings"),theme=="light")
                        Thread.sleep(if(screen=="receive")1_200 else 450)
                        val image=instrumentation.uiAutomation.takeScreenshot()
                        assertNotNull("A QA screenshot must be available",image)
                        try { exportScreenshot(context,image!!,"android-$language-$theme-$screen.png",runId) }
                        finally { image!!.recycle() }
                        captures++
                    }
                }
            }
            assertEquals(if (sendOnly) 2 else 120, captures)
        } finally {
            val id=fixtureId
            var removeFixture=false
            if(id!=null) {
                // The production bridge intentionally exposes no wallet-deletion route.
                // Before closing, prove this remains the sole wallet created by this test.
                val remaining=api("/api/wallets?_poll=1").getJSONArray("wallets")
                assertEquals("Visual fixture must still be the sole wallet",1,remaining.length())
                assertTrue("Visual fixture identity must match before cleanup",remaining.getJSONObject(0).optString("id")==id)
                removeFixture=true
            }
            scenario?.close()
            val deadline=System.currentTimeMillis()+60_000
            var closed=false
            while(!closed&&System.currentTimeMillis()<deadline) {
                // onCleared also requests close; allow its in-progress drain to finish.
                val reply=JSONObject(NativeBridge.close())
                closed=reply.optBoolean("ok")
                if(!closed)Thread.sleep(100)
            }
            assertTrue("Native engine must finish closing before fixture cleanup",closed)
            if(removeFixture) {
                val base=context.noBackupFilesDir.canonicalFile
                val target=File(base,"engine-v1").canonicalFile
                check(BuildConfig.DEBUG&&BuildConfig.QA_SCREENSHOTS&&target.parentFile==base&&target.name=="engine-v1")
                assertTrue("Disposable visual fixture must be removed",!target.exists()||target.deleteRecursively())
                preferences.edit().remove("recovery_$id").apply()
                marker.delete()
            }
            preferences.edit().apply{if(oldLanguage==null)remove("language") else putString("language",oldLanguage);if(oldTheme==null)remove("theme") else putString("theme",oldTheme)}.commit()
        }
    }
}
