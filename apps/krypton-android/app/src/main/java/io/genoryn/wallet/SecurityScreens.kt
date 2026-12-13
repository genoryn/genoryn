package io.genoryn.wallet

import android.content.Intent
import android.net.Uri

import androidx.compose.foundation.Image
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
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.platform.LocalContext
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
    Image(painterResource(R.drawable.brand_mark), null, Modifier.size(64.dp))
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
                if(mode=="import")vm.importWallet(name,pass,backupPass,ownerPass)
                else vm.create(name,pass,if(mode=="restore")phrase else "",birthday.toLongOrNull()?:0,ownerPass)
            }
        }
    }
    StatusNote(vm.t("**Never share your 24 words.** No one from Genoryn will ever ask for them: not support, not a website, not another extension. Whoever has them can take every coin."))
    LanguageChooser(vm)
    PublicPrivacyLink(vm)
}

@Composable fun UnlockScreen(vm: WalletModel) {
    var password by remember { mutableStateOf("") }
    Image(painterResource(R.drawable.brand_mark),null,Modifier.size(64.dp))
    Headline(vm.t("Unlock {name}","name" to vm.wallet.optJSONObject("active")?.optString("name").orEmpty()),vm.t("Genoryn Krypton Wallet"))
    Panel {
        WalletField(vm.t("Wallet password"),password,{password=it},secret=true,enabled=!vm.busy)
        ActionButton(vm.t("Unlock"),Modifier.fillMaxWidth(),enabled=password.isNotBlank()&&!vm.busy,icon="lock") { val pass=password;password="";vm.unlock(pass) }
        BiometricUnlock(vm)
    }
    val wallets=vm.wallet.objects("wallet_names")
    if(wallets.size>1) Panel {
        SectionTitle(vm.t("Switch wallet"))
        wallets.forEach { row -> TextButton(onClick={vm.switchWallet(row.optString("id"))},enabled=!vm.busy&&row.optString("id")!=vm.activeId) {Text(row.optString("name"))} }
    }
    LanguageChooser(vm)
    PublicPrivacyLink(vm)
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
            words.chunked(2).forEachIndexed { row, pair -> Row(Modifier.fillMaxWidth(),horizontalArrangement=Arrangement.spacedBy(10.dp)) {
                pair.forEachIndexed { col,word -> Column(Modifier.weight(1f).clip(RoundedCornerShape(12.dp)).background(MaterialTheme.colorScheme.surfaceVariant).padding(12.dp),verticalArrangement=Arrangement.spacedBy(5.dp)) {
                    Text((row*2+col+1).toString(),style=MaterialTheme.typography.labelSmall,color=MaterialTheme.colorScheme.onSurfaceVariant)
                    Text(word,fontFamily=FontFamily.Monospace,fontSize=14.sp)
                } }
            } }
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

@Composable private fun BiometricUnlock(vm: WalletModel) {
    val activity = LocalContext.current as? MainActivity ?: return
    val vault = remember { BiometricVault(activity.applicationContext) }
    if (vault.enabled(vm.activeId) && vault.available()) ActionButton(vm.t("Use biometrics"), Modifier.fillMaxWidth(), primary = false, enabled = !vm.busy, icon = "shield") {
        val id = vm.activeId; val epoch = vm.privacyEpoch
        vault.unlock(activity, id, vm.translations, { secret -> vm.unlockBiometric(id, epoch, secret) }) {
            if(vm.biometricContextMatches(id, epoch)) vm.error = "Biometric unlock is unavailable. Use your wallet password."
        }
    }
}

@Composable private fun BiometricSettings(vm: WalletModel) {
    val activity = LocalContext.current as? MainActivity ?: return
    val vault = remember { BiometricVault(activity.applicationContext) }
    var enabled by remember(vm.activeId) { mutableStateOf(vault.enabled(vm.activeId)) }
    var dialog by remember { mutableStateOf(false) }
    var password by remember { mutableStateOf("") }
    SectionTitle(vm.t("Biometric unlock"))
    Text(vm.t("Biometric unlock is optional. Your password and recovery phrase still work."), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
    ActionButton(vm.t(if(enabled) "Disable biometric unlock" else "Enable biometric unlock"), primary = false, enabled = !vm.busy && (enabled || vault.available())) {
        if(enabled) { vault.remove(vm.activeId); enabled = false } else dialog = true
    }
    if(!vault.available()) Text(vm.t("Biometric unlock is unavailable. Use your wallet password."), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
    if(dialog) AlertDialog(onDismissRequest = { password = ""; dialog = false }, title = { Text(vm.t("Enable biometric unlock")) },
        text = { WalletField(vm.t("Wallet password"), password, { password = it }, secret = true) },
        confirmButton = { TextButton(enabled = password.isNotBlank(), onClick = {
            val secret = password; val id = vm.activeId; val epoch = vm.privacyEpoch; password = ""; dialog = false
            vm.confirmBiometric(id, epoch, secret) {
                vault.enroll(activity, id, secret, vm.translations) { success ->
                    if(vm.biometricContextMatches(id, epoch)) {
                        enabled = success
                        if(!success) vm.error = "Biometric unlock is unavailable. Use your wallet password."
                    } else vault.remove(id)
                }
            }
        }) { Text(vm.t("Continue")) } },
        dismissButton = { TextButton(onClick = { password = ""; dialog = false }) { Text(vm.t("Cancel")) } })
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
    Panel {
        SectionTitle(vm.t("Theme"))
        FlowRow(horizontalArrangement=Arrangement.spacedBy(8.dp)) {listOf("dark" to "Dark","light" to "Light","system" to "System").forEach{(key,label)->FilterChip(selected=vm.theme==key,onClick={vm.chooseTheme(key)},label={Text(vm.t(label))})}}
        LanguageChooser(vm)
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
