package io.genoryn.wallet

import android.content.ContentValues
import android.graphics.Bitmap
import android.graphics.Rect
import android.os.Build
import android.os.SystemClock
import android.provider.MediaStore
import android.view.View
import android.view.ViewGroup
import android.view.Window
import android.view.accessibility.AccessibilityNodeInfo
import android.view.inspector.WindowInspector
import androidx.activity.compose.setContent
import androidx.annotation.RequiresApi
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Surface
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.DialogWindowProvider
import androidx.lifecycle.ViewModelProvider
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.filters.SdkSuppress
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

/** Render production composables using one synthetic record. Never create or unlock a wallet. */
@RunWith(AndroidJUnit4::class)
@SdkSuppress(minSdkVersion = 29)
class TransactionFeeTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()

    @Test fun exactFeeInHistoryAndTransactionDetails() {
        val context = instrumentation.targetContext
        assumeTrue(BuildConfig.DEBUG && BuildConfig.QA_SCREENSHOTS && BuildConfig.BUILD_TYPE == "debug" &&
            BuildConfig.WALLET_NETWORK == "devnet" && context.packageName == "io.genoryn.wallet.debug")
        val storage = File(context.noBackupFilesDir, "engine-v1")
        assertTrue("Use a clean QA installation", !storage.exists() || storage.list()?.all { it == "engine.lock" } == true)
        val preferences = context.getSharedPreferences("appearance", 0)
        val original = if (preferences.contains("hide_balance")) preferences.getBoolean("hide_balance", false) else null
        val item = JSONObject().put("kind", "out").put("txid", "DEMO").put("height", 42)
            .put("amount", -125_002_560L).put("fee", 2_560L).put("time", 1_700_000_000L)

        try {
            ActivityScenario.launch(MainActivity::class.java).use { scenario ->
                scenario.onActivity { activity ->
                    val vm = ViewModelProvider(activity)[WalletModel::class.java]
                    check(!vm.exists && !vm.unlocked && vm.mnemonic == null)
                    if (vm.balanceHidden) vm.toggleBalance()
                    activity.setContent {
                        GenorynTheme(dark = true) {
                            Surface(Modifier.fillMaxSize()) {
                                Column(Modifier.systemBarsPadding().padding(22.dp)) { TransactionRow(vm, item) }
                            }
                            vm.transaction?.let { TransactionDialog(vm, it) }
                        }
                    }
                }
                awaitVisible { "−1.2500256 GNR" in it && "0.00002560 GNR" in it }
                scenario.onActivity { ViewModelProvider(it)[WalletModel::class.java].toggleBalance() }
                awaitVisible { "•••• GNR" in it && "1.2500256" !in it && "0.00002560" !in it }
                scenario.onActivity {
                    val vm = ViewModelProvider(it)[WalletModel::class.java]
                    vm.toggleBalance()
                    vm.transaction = item
                }
                // The signed total in the engine record already includes the fee.
                awaitVisible { "-1.2500256 GNR" in it && "0.00002560 GNR" in it && "2560 krypton" in it }
                val args = InstrumentationRegistry.getArguments()
                if (args.getString("qaFeeScreenshot") == "true") {
                    check(Build.VERSION.SDK_INT >= 34) { "Dialog-only capture requires API 34+" }
                    awaitVisible { "DEMO" in it && "2560 krypton" in it }
                    captureDemo(scenario, args.getString("qaRunId") ?: System.currentTimeMillis().toString())
                }
            }
        } finally {
            val editor = preferences.edit()
            if (original == null) editor.remove("hide_balance") else editor.putBoolean("hide_balance", original)
            check(editor.commit())
        }
    }

    @Test fun proofRequiresRetainedOutgoingDisclosure() {
        val item = JSONObject().put("kind", "out").put("txid", DEMO_TX)
        assertTrue(!item.hasPaymentProof())
        item.put("provable", true)
        assertTrue(item.hasPaymentProof())
        for (kind in listOf("returned", "merge", "in", "mining")) {
            assertTrue(!item.put("kind", kind).hasPaymentProof())
        }
        assertTrue(!item.put("kind", "out").put("txid", "bad").hasPaymentProof())
        val clip = proofClip("Payment proof", "demo")
        assertTrue(clip.description.extras?.getBoolean("android.content.extra.IS_SENSITIVE") == true)
    }

    @Test fun proofIsVisibleInHistoryAndExplainedBeforeExport() {
        val context = instrumentation.targetContext
        assumeTrue(BuildConfig.DEBUG && BuildConfig.QA_SCREENSHOTS && BuildConfig.BUILD_TYPE == "debug" &&
            BuildConfig.WALLET_NETWORK == "devnet" && context.packageName == "io.genoryn.wallet.debug")
        val storage = File(context.noBackupFilesDir, "engine-v1")
        assertTrue("Use a clean QA installation", !storage.exists() || storage.list()?.all { it == "engine.lock" } == true)
        val item = JSONObject().put("kind", "out").put("txid", DEMO_TX).put("height", 42)
            .put("provable", true).put("amount", -125_002_560L).put("fee", 2_560L).put("time", 1_797_282_000L)
        val received = JSONObject().put("kind", "in").put("txid", "cd".repeat(32))
            .put("height", 25).put("amount", 325_000_000L).put("time", 1_797_280_200L)
        val history = JSONObject().put("total", 2).put("items", JSONArray().put(item).put(received))
        val args = InstrumentationRegistry.getArguments()
        val capture = args.getString("qaProofScreenshot") == "true"
        val runId = args.getString("qaRunId") ?: System.currentTimeMillis().toString()
        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            scenario.onActivity { activity ->
                val vm = ViewModelProvider(activity)[WalletModel::class.java]
                check(!vm.exists && !vm.unlocked && vm.mnemonic == null)
                activity.setContent {
                    GenorynTheme(dark = true) {
                        Surface(Modifier.fillMaxSize()) {
                            Column(Modifier.systemBarsPadding().verticalScroll(rememberScrollState())
                                .padding(horizontal = 22.dp, vertical = 18.dp), verticalArrangement = Arrangement.spacedBy(20.dp)) {
                                HistoryScreen(vm, history, verified = true)
                            }
                        }
                        vm.transaction?.let { TransactionDialog(vm, it) }
                    }
                }
            }
            awaitVisible { "Check a payment proof" in it && "Payment proof" in it && "Received" in it }
            if (capture && Build.VERSION.SDK_INT >= 34) captureDemo(scenario, runId, "history")
            scenario.onActivity { ViewModelProvider(it)[WalletModel::class.java].transaction = item }
            awaitVisible { "recipient and memo" in it && "Copy proof" in it && "Share" in it }
            if (capture && Build.VERSION.SDK_INT >= 34) captureDemo(scenario, runId, "payment-proof")
        }
    }

    private companion object { val DEMO_TX = "ab".repeat(32) }

    @Suppress("DEPRECATION")
    private fun visibleText(node: AccessibilityNodeInfo, result: StringBuilder) {
        val bounds = Rect()
        node.getBoundsInScreen(bounds)
        if (node.isVisibleToUser && !bounds.isEmpty) node.text?.let { result.appendLine(it) }
        for (index in 0 until node.childCount) {
            val child = node.getChild(index) ?: continue
            try { visibleText(child, result) } finally { child.recycle() }
        }
    }

    @Suppress("DEPRECATION")
    private fun awaitVisible(matches: (String) -> Boolean) {
        val deadline = SystemClock.elapsedRealtime() + 8_000
        while (SystemClock.elapsedRealtime() < deadline) {
            val root = instrumentation.uiAutomation.rootInActiveWindow
            if (root != null) try {
                if (root.packageName?.toString() == BuildConfig.APPLICATION_ID &&
                    matches(buildString { visibleText(root, this) })) return
            } finally { root.recycle() }
            SystemClock.sleep(100)
        }
        error("Expected transaction detail or privacy state was not visible")
    }

    private fun dialogWindow(view: View): Window? {
        if (view is DialogWindowProvider) return view.window
        if (view is ViewGroup) for (index in 0 until view.childCount) {
            dialogWindow(view.getChildAt(index))?.let { return it }
        }
        return null
    }

    /** Opt in to a synthetic app window, never capture the device screen or another app. */
    @RequiresApi(34)
    private fun captureDemo(scenario: ActivityScenario<MainActivity>, runId: String, shot: String = "fee") {
        check(Regex("[0-9]{13,17}").matches(runId))
        instrumentation.waitForIdleSync()
        SystemClock.sleep(350)
        lateinit var window: Window
        scenario.onActivity {
            val vm = ViewModelProvider(it)[WalletModel::class.java]
            check(!vm.exists && !vm.unlocked && vm.mnemonic == null)
            if (shot == "history") {
                check(vm.transaction == null)
                window = it.window
                return@onActivity
            }
            check(vm.transaction?.optString("txid") == if (shot == "payment-proof") DEMO_TX else "DEMO")
            window = WindowInspector.getGlobalWindowViews().mapNotNull(::dialogWindow).single { it.decorView.hasWindowFocus() }
        }
        val image = requireNotNull(instrumentation.uiAutomation.takeScreenshot(window))
        val resolver = instrumentation.targetContext.contentResolver
        val values = ContentValues().apply {
            put(MediaStore.Images.Media.DISPLAY_NAME, "android-demo-$shot.png")
            put(MediaStore.Images.Media.MIME_TYPE, "image/png")
            put(MediaStore.Images.Media.RELATIVE_PATH, "Pictures/GenorynQA/debug/$runId")
            put(MediaStore.Images.Media.IS_PENDING, 1)
        }
        val collection = MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
        try {
            val uri = requireNotNull(resolver.insert(collection, values))
            try {
                requireNotNull(resolver.openOutputStream(uri)).use { check(image.compress(Bitmap.CompressFormat.PNG, 100, it)) }
                values.clear()
                values.put(MediaStore.Images.Media.IS_PENDING, 0)
                check(resolver.update(uri, values, null, null) == 1)
            } catch (error: Throwable) {
                resolver.delete(uri, null, null)
                throw error
            }
        } finally { image.recycle() }
    }
}
