package io.genoryn.wallet

import android.Manifest
import android.content.Intent
import android.os.Build
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import android.net.Uri

import androidx.biometric.BiometricPrompt
import androidx.lifecycle.Lifecycle
import androidx.compose.foundation.clickable
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.semantics.*
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.security.SecureRandom

@OptIn(ExperimentalLayoutApi::class)
@Composable fun OnboardingScreen(vm: WalletModel, openBackup: () -> Unit) {
    var mode by remember { mutableStateOf(if(vm.importData == null) "create" else "import") }
    var name by remember { mutableStateOf(vm.t(if(vm.exists) "Wallet" else "Main wallet")) }
    var password by remember { mutableStateOf("") }
    var repeat by remember { mutableStateOf("") }
    var owner by remember { mutableStateOf("") }
    var words by remember { mutableStateOf("") }
    var birthday by remember { mutableStateOf("0") }
    var backupPassword by remember { mutableStateOf("") }
    val context = LocalContext.current
    val canEnroll = remember(context) { BiometricVault(context.applicationContext).available() }
    var setupBiometrics by remember { mutableStateOf(false) }
    Headline(vm.t(if(vm.exists) "Add a wallet" else "Welcome"), vm.t("Private payments: amounts, sender and recipient stay hidden on chain."))
    FlowRow(horizontalArrangement=Arrangement.spacedBy(8.dp)) {
        listOf("create" to "Create new wallet", "restore" to "Restore", "import" to "Backup file").forEach { (key, title) ->
            FilterChip(selected=mode==key, onClick={if(!vm.busy)mode=key}, label={Text(vm.t(title))})
        }
    }
    Panel {
        WalletField(vm.t("Wallet name"), name, {if(it.length<=40)name=it}, enabled=!vm.busy)
        if(mode=="restore") {
            Text(vm.t("Recovery phrase: 24 words with their numbers (e.g. orbit-42). A phrase of 24 words without numbers (Genoryn Mainnet 1.0, other wallets) works too: type its words as they are. Positions you wrote next to the words (1, 2, 3 …) may stay."), style=MaterialTheme.typography.bodyMedium,color=MaterialTheme.colorScheme.onSurfaceVariant)
            WalletField(vm.t("Recovery phrase"), words, {words=it}, multiline=true,keyboard=KeyboardType.Password,enabled=!vm.busy)
            WalletField(vm.t("Scan from block (0 = full history)"),birthday,{if(it.all(Char::isDigit))birthday=it},keyboard=KeyboardType.Number,enabled=!vm.busy)
        }
        if(mode=="import") {
            ActionButton(vm.t(if(vm.importData==null)"Choose the backup file" else "Backup file"),primary=false,icon=if(vm.importData==null)"plus" else "check",enabled=!vm.busy,onClick=openBackup)
            WalletField(vm.t("Password of the backup file"),backupPassword,{backupPassword=it},secret=true,enabled=!vm.busy)
        }
        WalletField(vm.t("Choose a password for this wallet (12+ characters)"),password,{password=it},secret=true,enabled=!vm.busy)
        WalletField(vm.t("Repeat the password"),repeat,{repeat=it},secret=true,enabled=!vm.busy)
        if(vm.exists) WalletField(vm.t("Confirm with this wallet's password"),owner,{owner=it},secret=true,enabled=!vm.busy)
        if (canEnroll) Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Text(vm.t("Use biometrics for this wallet"), Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium)
            Switch(checked = setupBiometrics, enabled = !vm.busy, onCheckedChange = { setupBiometrics = it },
                modifier = Modifier.semantics { contentDescription = vm.t("Use biometrics for this wallet") })
        }
    }
    ActionButton(vm.t(when(mode){"restore"->"Restore";"import"->"Import wallet";else->"Create new wallet"}),Modifier.fillMaxWidth(),enabled=!vm.busy) {
        when {
            name.isBlank() -> vm.error="Give the wallet a name"
            password.length<12 -> vm.error="Use at least 12 characters"
            password!=repeat -> vm.error="The two passwords do not match"
            mode=="restore" && words.isBlank() -> vm.error="Enter your 24 words"
            mode=="restore" && birthday.toLongOrNull()==null -> vm.error="invalid block height"
            mode=="import" && vm.importData==null -> vm.error="Choose the backup file"
            else -> {
                val pass=password; val ownerPass=owner; val backupPass=backupPassword; val phrase=words
                password="";repeat="";owner="";backupPassword="";words=""
                if(mode=="import")vm.importWallet(name,pass,backupPass,ownerPass,setupBiometrics)
                else vm.create(name,pass,if(mode=="restore")phrase else "",birthday.toLongOrNull()?:0,ownerPass,setupBiometrics)
            }
        }
    }
    StatusNote(vm.t("**Never share your 24 words.** No one from Genoryn will ever ask for them: not support, not a website, not another extension. Whoever has them can take every coin."))
    LanguageChooser(vm)
    PublicPrivacyLink(vm)
}

@OptIn(ExperimentalLayoutApi::class)
@Composable fun UnlockScreen(vm: WalletModel) {
    val activity = LocalContext.current as MainActivity
    val id = vm.activeId
    val epoch = vm.privacyEpoch
    val vault = remember(activity) { BiometricVault(activity.applicationContext) }
    var useBiometrics by remember(id, epoch) { mutableStateOf(vault.enabled(id) && vault.available()) }
    var password by remember(id, epoch) { mutableStateOf("") }
    var prompt by remember(id, epoch) { mutableStateOf<BiometricPrompt?>(null) }
    var picking by remember(id, epoch) { mutableStateOf(false) }
    val wallets = vm.wallet.objects("wallet_names")
    val currentName = vm.wallet.optJSONObject("active")?.optString("name").orEmpty()
    val idle = !vm.busy && prompt == null
    val visible = remember(id, epoch) { mutableStateOf(true) }
    DisposableEffect(id, epoch) {
        onDispose { visible.value = false; prompt?.cancelAuthentication() }
    }
    val lifecycle by activity.lifecycle.currentStateFlow.collectAsState()
    fun beginUnlock() {
        if (!idle || !useBiometrics || lifecycle != Lifecycle.State.RESUMED ||
            activity.isFinishing || activity.supportFragmentManager.isStateSaved) return
        val valid = { visible.value && !vm.masked && !vm.unlocked && vm.biometricContextMatches(id, epoch) }
        prompt = vault.unlock(activity, id, vm.translations, validContext = valid,
            success = { secret -> prompt = null; vm.unlockBiometric(id, epoch, secret) },
            failure = { cancelled ->
                prompt = null
                if (valid() && !cancelled) {
                    useBiometrics = false
                    vm.error = "Biometric unlock is unavailable. Use your wallet password."
                }
            }, subtitle = currentName, negative = vm.t("Wallet password"))
    }
    // Consume the entry even if this wallet has no biometric enrollment. A later
    // wallet switch, recomposition or cancellation must never start another prompt.
    LaunchedEffect(id, epoch, lifecycle, idle, vm.masked) {
        if (lifecycle == Lifecycle.State.RESUMED && idle && !vm.masked &&
            vm.takeUnlockEntry(id, epoch) && !picking && password.isEmpty() && vm.error.isBlank()) {
            beginUnlock()
        }
    }
    Column(Modifier.fillMaxWidth().padding(top = 24.dp, bottom = 6.dp),
        horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Box(Modifier.size(54.dp).clip(RoundedCornerShape(18.dp)).background(MaterialTheme.colorScheme.surfaceVariant),
            contentAlignment = Alignment.Center) { Symbol("lock", Modifier.size(26.dp)) }
        Text(vm.t("Unlock"), style = MaterialTheme.typography.headlineMedium, modifier = Modifier.semantics { heading() })
        Text(vm.t("Unlock your wallet to continue."), style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant, textAlign = TextAlign.Center)
    }
    Panel {
        Box {
            Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp))
                .clickable(enabled = wallets.size > 1 && idle, onClickLabel = vm.t("Switch wallet")) { picking = true }
                .padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Symbol("wallet")
                Text(currentName, Modifier.weight(1f), style = MaterialTheme.typography.titleMedium,
                    maxLines = 2, overflow = TextOverflow.Ellipsis)
                if (wallets.size > 1) Symbol("next", color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            DropdownMenu(expanded = picking, onDismissRequest = { picking = false }) {
                wallets.forEach { row ->
                    val next = row.optString("id")
                    DropdownMenuItem(text = { Text(row.optString("name")) }, enabled = idle && next != id,
                        onClick = { picking = false; password = ""; vm.switchWallet(next) })
                }
            }
        }
        if (useBiometrics) {
            ActionButton(vm.t("Use biometrics"), Modifier.fillMaxWidth(), enabled = idle, icon = "shield") {
                beginUnlock()
            }
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
        }
        WalletField(vm.t("Wallet password"), password, { password = it }, secret = true, enabled = idle)
        ActionButton(vm.t("Unlock"), Modifier.fillMaxWidth(), primary = !useBiometrics,
            enabled = password.isNotBlank() && idle, icon = "lock") {
            val pass = password
            password = ""
            vm.unlock(pass)
        }
    }
    FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
        LanguageChooser(vm)
        PublicPrivacyLink(vm)
    }
}

@Composable private fun PublicPrivacyLink(vm: WalletModel) {
    val activity=LocalContext.current as? MainActivity?:return
    val prefix=if(vm.language=="en")"" else vm.language+"/"
    TextButton(onClick={
        try { activity.startActivity(Intent(Intent.ACTION_VIEW,Uri.parse("https://genoryn.io/${prefix}privacy#android"))) }
        catch(e:Exception) { vm.error=e.message?:"Could not open browser" }
    }) { Text(vm.t("Privacy policy")) }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable fun RecoveryScreen(vm:WalletModel) {
    val phrase=vm.mnemonic?:return
    val words=remember(phrase){phrase.trim().split(Regex("\\s+"))}
    var checking by remember(phrase){mutableStateOf(false)}
    val picks=remember(phrase){val random=SecureRandom();val indices=mutableSetOf<Int>();while(indices.size<minOf(3,words.size))indices+=random.nextInt(words.size);indices.sorted()}
    val entered=remember(phrase){mutableStateListOf("","","")}
    Headline(vm.t(if(checking)"Check your recovery phrase" else "Your recovery phrase"))
    StatusNote(vm.t("Write all 24 words with their numbers on paper, in order, and keep them offline. Anyone with them controls your funds."),warning=true)
    if(!checking) {
        Panel {
            // Use only the longest word length for sizing. Never cache phrase text in the measurer.
            val style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace)
            val width = rememberTextMeasurer().measure("0".repeat(words.maxOf { it.length }), style, softWrap = false).size.width
            BoxWithConstraints(Modifier.fillMaxWidth()) {
                val columns = with(LocalDensity.current) {
                    val cell = width + 26.dp.roundToPx()
                    if (LayoutFit.sideBySide(constraints.maxWidth, 10.dp.roundToPx(), cell, cell)) 2 else 1
                }
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    words.chunked(columns).forEachIndexed { row, pair ->
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                            pair.forEachIndexed { col, word ->
                                Column(Modifier.weight(1f).clip(RoundedCornerShape(12.dp)).background(MaterialTheme.colorScheme.surfaceVariant).padding(12.dp),
                                    verticalArrangement = Arrangement.spacedBy(5.dp)) {
                                    Text((row * columns + col + 1).toString(), style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                    Text(word, style = style)
                                }
                            }
                        }
                    }
                }
            }
        }
        ActionButton(vm.t("I have written them down"),Modifier.fillMaxWidth()){checking=true}
        if(!vm.mnemonicNew)TextButton(onClick=vm::dismissWords){Text(vm.t("Close"))}
    } else {
        Panel {
            Text(vm.t("Type these words from your paper, with their numbers, to be sure they are written down right."),style=MaterialTheme.typography.bodyMedium)
            picks.forEachIndexed { index,word -> WalletField(vm.t("Word {n}","n" to word+1),entered[index],{entered[index]=it},keyboard=KeyboardType.Password) }
        }
        ActionButton(vm.t("Continue"),Modifier.fillMaxWidth()) {
            val bad=picks.indices.firstOrNull { entered[it].trim().lowercase()!=words[picks[it]].lowercase() }
            if(bad!=null)vm.error=vm.t("Word {n} does not match. Look at your paper again.","n" to picks[bad]+1)
            else {entered.indices.forEach{entered[it]=""};vm.verifyWords()}
        }
        TextButton(onClick={checking=false}){Text(vm.t("Show the words again"))}
    }
}

@Composable fun SecurityScreen(vm:WalletModel) {
    Headline(vm.t("Security"),vm.t("Your recovery phrase"))
    Panel {
        MenuItem(vm.t("Recovery phrase"),icon="shield"){vm.navigate("reveal")}
        HorizontalDivider(color=MaterialTheme.colorScheme.outlineVariant)
        MenuItem(vm.t("Backup file"),icon="copy"){vm.navigate("backup")}
        HorizontalDivider(color=MaterialTheme.colorScheme.outlineVariant)
        MenuItem(vm.t("Change password"),icon="lock"){vm.navigate("password")}
        HorizontalDivider(color=MaterialTheme.colorScheme.outlineVariant)
        MenuItem(vm.t("Automatic lock"),vm.t("{n} minutes","n" to vm.wallet.optInt("lock_minutes",15)),"history"){vm.navigate("autolock")}
        HorizontalDivider(color=MaterialTheme.colorScheme.outlineVariant)
        BiometricSettings(vm)
    }
    StatusNote(vm.t("**Never share your 24 words.** No one from Genoryn will ever ask for them: not support, not a website, not another extension. Whoever has them can take every coin."))
    ActionButton(vm.t("Lock"),Modifier.fillMaxWidth(),primary=false,icon="lock",enabled=!vm.busy,onClick=vm::lock)
}

@Composable private fun BiometricSettings(vm: WalletModel) {
    val context = LocalContext.current
    val vault = remember(context) { BiometricVault(context.applicationContext) }
    var enabled by remember(vm.activeId) { mutableStateOf(vault.enabled(vm.activeId)) }
    val available = remember(context) { vault.available() }
    SectionTitle(vm.t("Biometric unlock"))
    Text(vm.t("Unlock and confirm reviewed payments with your fingerprint or face. You can always use your wallet password."),
        style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
    ActionButton(vm.t(if (enabled) "Disable biometric unlock" else "Set up biometrics"),
        primary = false, enabled = !vm.busy && (enabled || available)) {
        if (enabled) {
            vm.disableBiometricReminders()
            vault.remove(vm.activeId)
            enabled = vault.enabled(vm.activeId)
        } else vm.navigate("biometric")
    }
    if (!available) Text(vm.t("Biometric unlock is unavailable. Use your wallet password."),
        style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

@Composable fun BiometricSetupScreen(vm: WalletModel) {
    val activity = LocalContext.current as MainActivity
    val id = vm.activeId
    val epoch = vm.privacyEpoch
    val vault = remember(activity) { BiometricVault(activity.applicationContext) }
    var password by remember(id, epoch) { mutableStateOf("") }
    var prompt by remember(id, epoch) { mutableStateOf<BiometricPrompt?>(null) }
    val visible = remember(id, epoch) { mutableStateOf(true) }
    val valid = { visible.value && vm.unlocked && vm.route == "biometric" && vm.biometricContextMatches(id, epoch) }
    DisposableEffect(id, epoch) {
        onDispose { visible.value = false; prompt?.cancelAuthentication() }
    }
    Headline(vm.t("Set up biometrics"), vm.t("Unlock and confirm reviewed payments with your fingerprint or face. You can always use your wallet password."))
    Panel {
        SectionTitle(vm.wallet.optJSONObject("active")?.optString("name").orEmpty())
        WalletField(vm.t("Wallet password"), password, { password = it }, secret = true, enabled = !vm.busy && prompt == null)
        ActionButton(vm.t("Use biometrics for this wallet"), Modifier.fillMaxWidth(), icon = "shield",
            enabled = !vm.busy && prompt == null && password.isNotBlank()) {
            val secret = password
            password = ""
            vm.confirmBiometric(id, epoch, secret) {
                if (valid()) prompt = vault.enroll(activity, id, secret, vm.translations, valid) { result ->
                    prompt = null
                    if (valid()) when (result) {
                        BiometricOutcome.SUCCESS -> { vm.finishBiometricSetup(); vm.notice = "Biometrics enabled for this wallet" }
                        BiometricOutcome.CANCELLED -> Unit
                        BiometricOutcome.UNAVAILABLE -> vm.error = "Biometric unlock is unavailable. Use your wallet password."
                    }
                }
            }
        }
        TextButton(onClick = vm::finishBiometricSetup, enabled = !vm.busy && prompt == null) { Text(vm.t("Not now")) }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable fun SecurityForm(vm:WalletModel) {
    var password by remember {mutableStateOf("")}
    var newPassword by remember {mutableStateOf("")}
    var repeated by remember {mutableStateOf("")}
    var minutes by remember {mutableIntStateOf(vm.wallet.optInt("lock_minutes",15))}
    val title=when(vm.route){"backup"->"Backup file";"password"->"Change password";"autolock"->"Automatic lock";else->"Your recovery phrase"}
    Headline(vm.t(title))
    Panel {
        if(vm.route=="autolock") {
            FlowRow(horizontalArrangement=Arrangement.spacedBy(8.dp)) { listOf(5,15,60,240).forEach {n->FilterChip(selected=minutes==n,onClick={minutes=n},label={Text(vm.t("{n} minutes","n" to n))})} }
        }
        WalletField(vm.t("Wallet password"),password,{password=it},secret=true,enabled=!vm.busy)
        if(vm.route=="backup"||vm.route=="password") {
            WalletField(vm.t(if(vm.route=="backup")"Password of the backup file (12+ characters)" else "New password"),newPassword,{newPassword=it},secret=true,enabled=!vm.busy)
            WalletField(vm.t("Repeat the password"),repeated,{repeated=it},secret=true,enabled=!vm.busy)
        }
    }
    ActionButton(vm.t(when(vm.route){"backup"->"Save backup";"password"->"Change password";"autolock"->"Save";else->"Show recovery phrase"}),Modifier.fillMaxWidth(),enabled=!vm.busy&&password.isNotBlank()) {
        if(vm.route in setOf("backup","password") && (newPassword.length<12||newPassword!=repeated)) {
            vm.error=if(newPassword.length<12)"Use at least 12 characters" else "The new passwords do not match"
        } else {
            val pass=password;val new=newPassword;password="";newPassword="";repeated=""
            when(vm.route){"backup"->vm.export(pass,new);"password"->vm.changePassword(pass,new);"autolock"->vm.setAutoLock(minutes,pass);else->vm.reveal(pass)}
        }
    }
    if(vm.route=="backup")StatusNote(vm.t("Choose a separate password for this encrypted backup. Your wallet password stays the same."),"lock")
}

@OptIn(ExperimentalLayoutApi::class)
@Composable fun SettingsScreen(vm:WalletModel,activity:MainActivity) {
    Headline(vm.t("Settings"))
    Panel { MenuItem(vm.t("Wallet guide"), vm.t("Send and receive") + " · Genoryn", "book") { vm.navigate("guide") } }
    Panel {
        SectionTitle(vm.t("Theme"))
        FlowRow(horizontalArrangement=Arrangement.spacedBy(8.dp)) {listOf("dark" to "Dark","light" to "Light","system" to "System").forEach{(key,label)->FilterChip(selected=vm.theme==key,onClick={vm.chooseTheme(key)},label={Text(vm.t(label))})}}
        LanguageChooser(vm)
        HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Text(vm.t("Wallet sounds"), Modifier.weight(1f), style = MaterialTheme.typography.titleMedium)
            Switch(checked = vm.soundsEnabled, onCheckedChange = vm::changeSounds,
                modifier = Modifier.semantics { contentDescription = vm.t("Wallet sounds") })
        }
        Text(vm.t("Short tones for opening, closing, locking, unlocking and payments. Silent mode and Do Not Disturb are respected."),
            style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        if (vm.soundsEnabled) TextButton(onClick = vm::previewSound) { Text(vm.t("Preview sound")) }
        HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
        PaymentNotificationSetting(vm, activity)
    }
    val offerTools = vm.mayReviewOffer()
    val balanceTools = vm.canPreviewBalance()
    if (offerTools || balanceTools) Panel {
        SectionTitle("GNR / BTC")
        if (offerTools) MenuItem(vm.t("Review offer"), vm.t("Paste offer link"), "pulse") {
            if (!vm.busy && vm.mayReviewOffer()) vm.navigate("offer")
        }
        if (offerTools && balanceTools) HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
        if (balanceTools) MenuItem(vm.t("Balance preview"), vm.t("Only spendable GNR is shared. No address, keys or payment permission."), "shield") {
            if (!vm.busy && vm.canPreviewBalance()) vm.navigate("balance-view")
        }
    }
    Panel {
        SectionTitle(vm.t("Wallets"))
        vm.wallet.objects("wallet_names").forEach {wallet->MenuItem(wallet.optString("name"),if(wallet.optString("id")==vm.activeId)vm.t("active") else "","wallet"){if(!vm.busy)vm.switchWallet(wallet.optString("id"))}}
        ActionButton(vm.t("Add a wallet"),primary=false,enabled=!vm.busy,icon="plus"){vm.navigate("add")}
    }
    Panel {
        MenuItem(vm.t("Nodes"),"GNR · " + BuildConfig.WALLET_NETWORK,"settings"){vm.navigate("nodes")}
        UpdateSettings(vm,activity)
    }
    Panel {
        val prefix=if(vm.language=="en")"" else vm.language+"/"
        MenuItem(vm.t("Privacy policy"),icon="shield") {
            try { activity.startActivity(Intent(Intent.ACTION_VIEW,Uri.parse("https://genoryn.io/${prefix}privacy#android"))) }
            catch(e:Exception) { vm.error=e.message?:"Could not open browser" }
        }
        HorizontalDivider(color=MaterialTheme.colorScheme.outlineVariant)
        MenuItem(vm.t("Support"),icon="info") {
            try { activity.startActivity(Intent(Intent.ACTION_VIEW,Uri.parse("https://genoryn.io/${prefix}docs"))) }
            catch(e:Exception) { vm.error=e.message?:"Could not open browser" }
        }
    }
    Text("Genoryn Krypton ${BuildConfig.VERSION_NAME}",style=MaterialTheme.typography.bodyMedium,color=MaterialTheme.colorScheme.onSurfaceVariant)
}

@Composable internal fun WalletGuide(vm: WalletModel, activity: MainActivity) {
    Headline(vm.t("Wallet guide"))
    if (vm.canPreviewBalance()) Panel {
        MenuItem(vm.t("Balance preview"), vm.t("Only spendable GNR is shared. No address, keys or payment permission."), "shield") {
            vm.navigate("balance-view")
        }
        Text(vm.t("Scan only your own exchange tab. Reject requests from other people."), style = MaterialTheme.typography.bodyMedium)
    }
    Panel {
        listOf(
            Triple("receive", vm.t("Receive"), vm.t("Share only your GNR address or QR code. Keep your 24 words offline.")),
            Triple("send", vm.t("Send"), vm.t("Check the full address, network, amount and fee before confirming.")),
            Triple("history", vm.t("History"), vm.t("Open a payment to check confirmations and available proofs.")),
            Triple("shield", vm.t("Security"), vm.t("Never send money or files in chat. Never share your password or recovery phrase."))
        ).forEach { (icon, title, text) ->
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Symbol(icon)
                Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Text(title, style = MaterialTheme.typography.titleMedium)
                    Text(text, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
        }
    }
    Panel {
        SectionTitle("Genoryn")
        Column {
            listOf(
                Triple("Genoryn Hub", "genoryn.org", "share"),
                Triple("Genoryn Apps", "genoryn.app", "receive"),
                Triple("Genoryn Community", "genoryn.community", "community"),
                Triple("Genoryn Chat", "genoryn.chat", "chat"),
                Triple("Genoryn Live", "genoryn.live", "pulse")
            ).forEach { (name, domain, icon) ->
                MenuItem(name, domain, icon) {
                    try { activity.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse("https://$domain/"))) }
                    catch (e: Exception) { vm.error = e.message ?: "Could not open browser" }
                }
            }
        }
    }
}

@Composable internal fun PaymentNotificationSetting(vm: WalletModel, activity: MainActivity) {
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        vm.updateAlertAvailability()
    }
    val title = vm.t("Payment notifications")
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Text(title, Modifier.weight(1f), style = MaterialTheme.typography.titleMedium)
        Switch(checked = vm.paymentAlerts, onCheckedChange = { on ->
            vm.changePaymentAlerts(on)
            if (on && Build.VERSION.SDK_INT >= 33 && PaymentAlerts.needsPermission(activity))
                ask.launch(Manifest.permission.POST_NOTIFICATIONS)
        }, modifier = Modifier.semantics { contentDescription = title })
    }
    Text(vm.t("Get alerts for sent payments and confirmed receipts. Incoming payments are checked when this wallet is open and unlocked. Amounts and addresses stay hidden."),
        style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
    if (vm.paymentAlerts && !vm.alertsAvailable) {
        TextButton(onClick = {
            val intent = Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS)
                .putExtra(Settings.EXTRA_APP_PACKAGE, activity.packageName)
            runCatching { activity.startActivity(intent) }.onFailure { vm.error = "Android notification settings" }
        }) { Text(vm.t("Android notification settings")) }
    }
}

@Composable fun LanguageChooser(vm:WalletModel) {
    var open by remember {mutableStateOf(false)}
    Column {
        Text(vm.t("Language"),style=MaterialTheme.typography.bodyMedium,color=MaterialTheme.colorScheme.onSurfaceVariant)
        TextButton(onClick={open=true}){Text(Translations.languages[vm.language]?:"English")}
        DropdownMenu(expanded=open,onDismissRequest={open=false}) {
            Translations.languages.forEach{(code,name)->DropdownMenuItem(text={Text(name)},onClick={vm.chooseLanguage(code);open=false})}
        }
    }
}

@Composable fun NodeSettingsScreen(vm:WalletModel) {
    val current=vm.wallet.optJSONObject("settings")?.optJSONArray("nodes")
    var nodes by remember {mutableStateOf(if(current==null)"https://genoryn.io" else (0 until current.length()).joinToString("\n"){current.optString(it)})}
    var password by remember {mutableStateOf("")}
    Headline(vm.t("Nodes"))
    Panel {
        WalletField(vm.t("Nodes"),nodes,{nodes=it},multiline=true,enabled=!vm.busy)
        WalletField(vm.t("Wallet password"),password,{password=it},secret=true,enabled=!vm.busy)
        ActionButton(vm.t("Save"),enabled=!vm.busy&&password.isNotBlank()) {
            val values=nodes.lines().map(String::trim).filter(String::isNotEmpty)
            if(values.isEmpty()||values.size>8||values.any{!it.startsWith("https://")})vm.error="configure between 1 and 8 https:// nodes"
            else {val pass=password;password="";vm.setNodes(values,pass)}
        }
    }
}

@Composable private fun UpdateSettings(vm:WalletModel,activity:MainActivity) {
    SectionTitle(vm.t("Updates"))
    if(BuildConfig.DISTRIBUTION=="play") {
        Text(vm.t("Updates are managed by Google Play."),style=MaterialTheme.typography.bodyMedium,color=MaterialTheme.colorScheme.onSurfaceVariant)
        ActionButton(vm.t("Open Google Play"),primary=false,enabled=!vm.busy) {
            try { PlayStoreListing.open(activity) } catch(e:Exception) { vm.error=e.message?:"Could not open browser" }
        }
        return
    }
    Row(Modifier.fillMaxWidth(),verticalAlignment=Alignment.CenterVertically){Text(vm.t("Automatic updates"),Modifier.weight(1f));Switch(checked=vm.automaticUpdates,onCheckedChange=vm::changeAutomaticUpdates)}
    Text(vm.t("Updates are verified with the project’s release key and Android app signature before installation."),style=MaterialTheme.typography.bodyMedium,color=MaterialTheme.colorScheme.onSurfaceVariant)
    vm.availableUpdate?.let{update->Text(vm.t("Genoryn Krypton {version} is available","version" to update.version),style=MaterialTheme.typography.titleMedium)}
    if(vm.updateStatus.isNotBlank()) Text(vm.translations.error(vm.updateStatus),style=MaterialTheme.typography.bodyMedium,color=MaterialTheme.colorScheme.onSurfaceVariant)
    if(vm.updateBusy) LinearProgressIndicator(Modifier.fillMaxWidth(),color=MaterialTheme.colorScheme.onSurface,trackColor=MaterialTheme.colorScheme.outlineVariant)
    ActionButton(vm.t(if(vm.downloadedUpdate!=null)"Install update" else if(vm.availableUpdate!=null)"Download" else "Check for updates"),primary=false,enabled=!vm.busy&&!vm.updateBusy) {
        when {vm.downloadedUpdate!=null->vm.installUpdate(activity);vm.availableUpdate!=null->vm.downloadUpdate();else->vm.checkUpdates()}
    }
}
