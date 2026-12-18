package io.genoryn.wallet

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.view.WindowManager
import androidx.fragment.app.FragmentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.core.view.WindowCompat
import androidx.lifecycle.ViewModelProvider

class MainActivity : FragmentActivity() {
    private val model by lazy { ViewModelProvider(this)[WalletModel::class.java] }
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (!BuildConfig.QA_SCREENSHOTS) window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        window.decorView.filterTouchesWhenObscured = true
        WindowCompat.setDecorFitsSystemWindows(window, false)
        setContent {
            val dark = model.theme == "dark" || model.theme == "system" && isSystemInDarkTheme()
            SideEffect {
                WindowCompat.getInsetsController(window, window.decorView).apply {
                    isAppearanceLightStatusBars = !dark
                    isAppearanceLightNavigationBars = !dark
                }
            }
            GenorynTheme(dark) { WalletApp(model, this) }
        }
    }
    override fun onStart() {
        super.onStart()
        model.foreground()
    }
    override fun onResume() {
        super.onResume()
        model.updateAlertAvailability()
    }
    override fun onStop() {
        model.background(isChangingConfigurations)
        super.onStop()
    }
}

@Composable private fun WalletApp(vm: WalletModel, activity: MainActivity) {
    val readFile = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        vm.externalActivity = false
        if (uri != null) vm.readImport(uri)
    }
    val writeFile = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/octet-stream")) { uri ->
        vm.externalActivity = false
        val document = vm.backup
        if (uri != null && document != null) vm.writeBackup(uri, document) else vm.backup = null
    }
    LaunchedEffect(vm.backup) {
        vm.backup?.let { vm.externalActivity = true; writeFile.launch(it.name) }
    }
    val openBackup = { vm.externalActivity = true; readFile.launch(arrayOf("application/octet-stream", "application/json", "text/plain", "*/*")) }
    val contentScroll = key(vm.route, vm.privacyEpoch) { rememberScrollState() }
    BackHandler(enabled = vm.route != "home" && !vm.busy) { vm.goBack() }

    Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
        Scaffold(containerColor = MaterialTheme.colorScheme.background,
            topBar = { if (!vm.booting && vm.bootError.isEmpty()) TopBar(vm) },
            bottomBar = { if (vm.unlocked && vm.route in setOf("home", "history", "security", "settings")) BottomBar(vm) }, contentWindowInsets = WindowInsets.safeDrawing) { inset ->
            Box(Modifier.fillMaxSize().padding(inset), contentAlignment = Alignment.TopCenter) {
                if (vm.booting || vm.bootError.isNotEmpty()) {
                    BootScreen(vm)
                } else {
                    Column(Modifier.widthIn(max = 640.dp).fillMaxSize().verticalScroll(contentScroll).imePadding().padding(horizontal = 22.dp, vertical = 18.dp), verticalArrangement = Arrangement.spacedBy(20.dp)) {
                        if (vm.notice.isNotBlank()) Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                            Text(vm.translations.error(vm.notice), Modifier.weight(1f).semantics { liveRegion = LiveRegionMode.Polite }, color = MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodyMedium)
                            IconAction(vm.t("Close"), "close") { vm.notice = "" }
                        }
                        if (vm.busy) BusyPanel(vm)
                        if (BuildConfig.WALLET_NETWORK == "devnet") StatusNote("DEVNET · " + vm.t("Test build"), "info", true)
                        key(vm.privacyEpoch) {
                            when {
                                vm.mnemonic != null && !vm.masked -> RecoveryScreen(vm)
                                vm.masked && vm.busy -> StatusNote(vm.t("Locked"), "lock")
                                !vm.exists -> OnboardingScreen(vm, openBackup)
                                !vm.unlocked -> UnlockScreen(vm)
                                else -> when (vm.route) {
                                    "send" -> SendScreen(vm, vm::startScan)
                                    "offer" -> OfferScreen(vm)
                                    "balance-view" -> BalanceScreen(vm)
                                    "receive" -> ReceiveScreen(vm, activity)
                                    "history" -> HistoryScreen(vm)
                                    "verify-proof" -> VerifyProofScreen(vm)
                                    "security" -> SecurityScreen(vm)
                                    "settings" -> SettingsScreen(vm, activity)
                                    "reveal", "backup", "password", "autolock" -> SecurityForm(vm)
                                    "add" -> OnboardingScreen(vm, openBackup)
                                    "nodes" -> NodeSettingsScreen(vm)
                                    "guide" -> WalletGuide(vm, activity)
                                    "biometric" -> BiometricSetupScreen(vm)
                                    else -> HomeScreen(vm)
                                }
                            }
                        }
                        Spacer(Modifier.height(12.dp))
                    }
                }
            }
        }
    }
    if (vm.error.isNotBlank()) AlertDialog(onDismissRequest = { vm.error = "" },
        title = { Text(vm.t("Genoryn Krypton Wallet")) }, text = { Text(vm.translations.error(vm.error), Modifier.verticalScroll(rememberScrollState())) },
        confirmButton = { TextButton(onClick = { vm.error = "" }) { Text(vm.t("OK")) } })
    vm.scan?.let { request ->
        if (vm.unlocked && vm.route == request.target.route) key(request) { AddressScanner(vm, request, activity) }
    }
    vm.review?.let { PaymentDialog(vm, it) }
    vm.transaction?.let { item -> key(vm.privacyEpoch, item) { TransactionDialog(vm, item) } }
}

@Composable private fun TopBar(vm: WalletModel) {
    Row(Modifier.fillMaxWidth().statusBarsPadding().windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal))
        .padding(horizontal = 12.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
        if (vm.unlocked && vm.route !in setOf("home", "history", "security", "settings")) {
            IconAction(vm.t("Back"), "back") { if (!vm.busy) vm.goBack() }
        } else Image(painterResource(R.drawable.brand_mark), null, Modifier.padding(9.dp).size(29.dp))
        Column(Modifier.weight(1f).padding(start = 6.dp)) {
            Text("Genoryn", style = MaterialTheme.typography.labelLarge, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(vm.wallet.optJSONObject("active")?.optString("name")?.takeIf { it.isNotBlank() && it != "null" } ?: "Krypton Wallet",
                style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        if (vm.unlocked) {
            NodeIndicator(vm, vm.syncView)
            IconAction(vm.t("Lock"), "lock") { vm.lock() }
        }
        val dark = vm.theme == "dark" || vm.theme == "system" && isSystemInDarkTheme()
        IconAction(vm.t(if (dark) "Switch to light theme" else "Switch to dark theme"), if (dark) "sun" else "moon") {
            vm.chooseTheme(if (dark) "light" else "dark")
        }
    }
}
@Composable private fun BottomBar(vm: WalletModel) {
    Surface(modifier = Modifier.semantics { contentDescription = vm.t("Menu") }, color = MaterialTheme.colorScheme.background, shadowElevation = 0.dp) {
        Column {
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            val items = listOf(Triple("home", vm.t("Wallet"), "wallet"), Triple("history", vm.t("History"), "history"),
                Triple("security", vm.t("Security"), "shield"), Triple("settings", vm.t("Settings"), "settings"))
            val style = MaterialTheme.typography.labelMedium
            val measure = rememberTextMeasurer()
            val widest = items.maxOf { measure.measure(it.second, style, softWrap = false).size.width }
            BoxWithConstraints(Modifier.fillMaxWidth().navigationBarsPadding()
                .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal))
                .padding(horizontal = 8.dp, vertical = 4.dp)) {
                val columns = LayoutFit.navigationColumns(constraints.maxWidth, widest, with(LocalDensity.current) { 10.dp.roundToPx() })
                Column(Modifier.selectableGroup(), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    items.chunked(columns).forEach { row ->
                        Row(Modifier.fillMaxWidth().height(IntrinsicSize.Max)) {
                            row.forEach { (route, label, icon) ->
                                val selected = vm.route == route
                                val colors = MaterialTheme.colorScheme
                                val tint = if (selected) colors.onSurface else colors.onSurfaceVariant
                                Column(Modifier.weight(1f).fillMaxHeight().heightIn(min = 52.dp)
                                    .clip(RoundedCornerShape(16.dp))
                                    .background(if (selected) colors.surfaceVariant else colors.background)
                                    .selectable(selected, role = Role.Tab) { vm.navigate(route) }
                                    .padding(horizontal = 4.dp, vertical = 6.dp),
                                    horizontalAlignment = Alignment.CenterHorizontally,
                                    verticalArrangement = Arrangement.spacedBy(3.dp, Alignment.CenterVertically)) {
                                    Symbol(icon, color = tint)
                                    Text(label, style = style, color = tint, textAlign = TextAlign.Center)
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
@Composable private fun BootScreen(vm: WalletModel) {
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(32.dp), verticalArrangement = Arrangement.Center, horizontalAlignment = Alignment.CenterHorizontally) {
        Image(painterResource(R.drawable.brand_mark), "Genoryn", Modifier.size(56.dp))
        Spacer(Modifier.height(24.dp)); Text("Genoryn Krypton", style = MaterialTheme.typography.titleLarge)
        Spacer(Modifier.height(12.dp)); Text(vm.t("Private payments: amounts, sender and recipient stay hidden on chain."), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Spacer(Modifier.height(32.dp))
        if (vm.bootError.isNotBlank()) {
            Surface(color = Color(0xFF141414), shape = RoundedCornerShape(12.dp)) { Text(vm.translations.error(vm.bootError), Modifier.padding(14.dp), color = Danger) }
            Spacer(Modifier.height(20.dp)); ActionButton(vm.t("Try again"), onClick = vm::start)
        } else {
            LinearProgressIndicator(Modifier.width(120.dp).semantics { contentDescription = vm.t("Opening the wallet…") }, color = MaterialTheme.colorScheme.onSurface, trackColor = MaterialTheme.colorScheme.outlineVariant)
            Spacer(Modifier.height(16.dp)); Text(vm.t("Opening the wallet…"), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}
@Composable private fun BusyPanel(vm: WalletModel) {
    Panel {
        val progress = vm.wallet.optJSONObject("progress")
        val label = when (progress?.optString("stage")) { "merging" -> "Merging your coins"; "waiting" -> "Waiting for the next block"; "sending" -> "Sending your payment"; else -> vm.operation }
        Text(vm.t(label), style = MaterialTheme.typography.titleMedium, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite })
        LinearProgressIndicator(Modifier.fillMaxWidth(), color = MaterialTheme.colorScheme.onSurface, trackColor = MaterialTheme.colorScheme.outlineVariant)
        if (progress != null && progress.optInt("total") > 0) Text("${progress.optInt("done")} / ${progress.optInt("total")}", style = MaterialTheme.typography.bodyMedium)
        if (vm.operation == "Sending your payment") Text(vm.t("Your coins are in many small notes, and one payment can spend two. The wallet merges them first and then sends the payment by itself. Keep the wallet open."), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

fun copyAddress(context: Context, text: String) {
    (context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager).setPrimaryClip(ClipData.newPlainText("GNR address", text))
}
fun shareAddress(activity: MainActivity, text: String) {
    val intent = Intent(Intent.ACTION_SEND).apply { type = "text/plain"; putExtra(Intent.EXTRA_TEXT, text) }
    activity.startActivity(Intent.createChooser(intent, null))
}
