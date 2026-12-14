package io.genoryn.wallet

import android.graphics.Bitmap
import androidx.biometric.BiometricPrompt
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.google.zxing.BarcodeFormat
import com.google.zxing.EncodeHintType
import com.google.zxing.qrcode.QRCodeWriter
import com.google.zxing.qrcode.decoder.ErrorCorrectionLevel
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject
import kotlin.math.abs

@Composable private fun LightWalletStatus(vm: WalletModel, sync: LightSyncView) {
    var expanded by remember(vm.activeId) { mutableStateOf(false) }
    val secondary = MaterialTheme.colorScheme.onSurfaceVariant
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Row(Modifier.weight(1f).clip(RoundedCornerShape(12.dp)).clickable { expanded = !expanded }
            .padding(vertical = 8.dp), horizontalArrangement = Arrangement.spacedBy(10.dp),
            verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(7.dp).clip(CircleShape).background(if (sync.complete) Success else secondary))
            Column(Modifier.weight(1f)) {
                Text(vm.t("Node connection"), style = MaterialTheme.typography.labelLarge)
                Text(vm.t(sync.status), style = MaterialTheme.typography.bodyMedium, color = secondary)
            }
            Symbol("next", Modifier.rotate(if (expanded) -90f else 90f), secondary)
        }
        IconAction(vm.t("Refresh"), "refresh") { vm.sync() }
    }
    if (expanded) {
        val bytes = vm.syncStatus.takeUnless { it.isNull("session_bytes") }?.optLong("session_bytes")
        Panel {
            val height = sync.verified?.toString() ?: "—"
            val tip = sync.tip?.takeIf { it >= (sync.verified ?: 0) }
            BalanceLine(vm.t("Verified height"), if (tip == null) height else "$height / $tip")
            sync.fraction?.let { progress ->
                if (!sync.complete && sync.problem.isBlank()) LinearProgressIndicator(
                    progress = { progress }, modifier = Modifier.fillMaxWidth(),
                    color = MaterialTheme.colorScheme.onSurface, trackColor = MaterialTheme.colorScheme.outlineVariant)
            }
            BalanceLine(vm.t("Data received this session"),
                if (bytes == null) "—" else android.text.format.Formatter.formatShortFileSize(LocalContext.current, bytes))
        }
    }
    if (!sync.complete) Text(vm.t("Balance and history may be incomplete until verification finishes."),
        style = MaterialTheme.typography.bodyMedium, color = secondary)
}

/** Keep every digit and the unit together, even for fractional balances and large text settings. */
@Composable private fun BalanceAmount(amount: String) {
    val display = MaterialTheme.typography.displayLarge
    val secondary = MaterialTheme.colorScheme.onSurfaceVariant
    val measurer = rememberTextMeasurer()
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val width = constraints.maxWidth
        val (text, style) = remember(amount, display, secondary, measurer, width) {
            (48 downTo 16 step 2).firstNotNullOf { size ->
                val value = buildAnnotatedString {
                    append(amount)
                    withStyle(SpanStyle(color = secondary, fontSize = (size * .48f).coerceAtLeast(13f).sp, letterSpacing = 0.sp)) {
                        append("\u00a0GNR")
                    }
                }
                val font = display.copy(fontSize = size.sp, lineHeight = (size + 6).sp, letterSpacing = (-size * .03f).sp)
                if (size == 16 || measurer.measure(value, font, softWrap = false, maxLines = 1).size.width <= width)
                    value to font else null
            }
        }
        Text(text, Modifier.horizontalScroll(rememberScrollState()), style = style, maxLines = 1, softWrap = false)
    }
}

@Composable fun HomeScreen(vm: WalletModel) {
    val balance = vm.wallet.optJSONObject("balance") ?: JSONObject()
    val sync = vm.syncView
    val verified = sync.verified != null
    LightWalletStatus(vm, sync)
    Column(Modifier.fillMaxWidth().padding(top = 10.dp, bottom = 8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(vm.t(if (verified && !sync.complete) "Last verified balance" else "Balance"), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.weight(1f))
            IconAction(vm.t(if(vm.balanceHidden) "Show balance" else "Hide balance"), "eye") { vm.toggleBalance() }
        }
        BalanceAmount(if (vm.balanceHidden) "••••••" else if (!verified || balance.isNull("total")) "—"
            else WalletFormat.amount(balance.getLong("total")))
    }
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        ActionButton(vm.t("Send"), Modifier.weight(1f), icon = "send", enabled = !vm.busy && !vm.recoveryPending && vm.stateReady) { vm.navigate("send") }
        ActionButton(vm.t("Receive"), Modifier.weight(1f), primary = false, icon = "receive",
            enabled = !vm.busy && !vm.wallet.isNull("address") && !vm.wallet.isNull("short")) { vm.navigate("receive") }
    }
    if (vm.recoveryPending) Panel {
        SectionTitle(vm.t("Your recovery phrase"))
        Text(vm.t("Write all 24 words with their numbers on paper, in order, and keep them offline. Anyone with them controls your funds."), style = MaterialTheme.typography.bodyMedium)
        ActionButton(vm.t("Show the words again"), enabled = !vm.busy) { vm.navigate("reveal") }
    }
    Panel {
        BalanceLine(vm.t("Spendable"), if(vm.balanceHidden) "••••" else if(!vm.stateReady || !sync.readyToSpend || balance.isNull("spendable")) "—" else WalletFormat.amount((balance.optLong("spendable") - vm.wallet.optLong("reserved")).coerceAtLeast(0)) + " GNR")
        if(vm.wallet.optLong("reserved") > 0) BalanceLine(vm.t("Reserved"), if(vm.balanceHidden) "••••" else WalletFormat.amount(vm.wallet.optLong("reserved")) + " GNR")
        if (balance.optLong("pending") > 0) BalanceLine(vm.t("Pending"), if(vm.balanceHidden) "••••" else WalletFormat.amount(balance.optLong("pending")) + " GNR")
        if (balance.optLong("immature") > 0) BalanceLine(vm.t("Maturing mining rewards"), if(vm.balanceHidden) "••••" else WalletFormat.amount(balance.optLong("immature")) + " GNR")
        val incoming = vm.wallet.objects("incoming").sumOf { it.optLong("value") }
        if (incoming > 0) BalanceLine(vm.t("Incoming, not confirmed yet"), if(vm.balanceHidden) "••••" else WalletFormat.amount(incoming) + " GNR")
        HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            Symbol("shield", color = MaterialTheme.colorScheme.onSurfaceVariant)
            Text(vm.t("Private payments: amounts, sender and recipient stay hidden on chain."), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
    SectionTitle(vm.t("Latest transactions")) { TextButton(onClick = { vm.navigate("history") }) { Text(vm.t("All history")) } }
    val recent = vm.wallet.objects("recent")
    if (recent.isEmpty()) EmptyHistory(vm) else recent.forEach { TransactionRow(vm, it) }
    if (sync.problem.isNotBlank() && !sync.throttled) StatusNote(vm.translations.error(sync.problem), "info", true)
}
@Composable private fun BalanceLine(label: String, value: String) {
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(label, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Text(value, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium)
    }
}
@Composable fun SendScreen(vm: WalletModel, scan: () -> Unit) {
    var recipient by remember { mutableStateOf("") }
    var amount by remember { mutableStateOf("") }
    var memo by remember { mutableStateOf("") }
    LaunchedEffect(vm.scanned) { if(vm.scanned.isNotBlank()) { recipient = vm.scanned; vm.scanned = "" } }
    Headline(vm.t("Send"), vm.t("Private payments: amounts, sender and recipient stay hidden on chain."))
    Panel {
        WalletField(vm.t("Recipient"), recipient, { recipient = it }, multiline = true, enabled = !vm.busy)
        ActionButton(vm.t("Scan QR code"), primary = false, icon = "qr", enabled = !vm.busy, onClick = scan)
        WalletField(vm.t("Amount (GNR)"), amount, { amount = it }, keyboard = KeyboardType.Decimal, enabled = !vm.busy)
        WalletField(vm.t("Private memo (only the recipient can read it)"), memo, { if(it.length <= 120) memo = it }, enabled = !vm.busy)
    }
    StatusNote(vm.t("Fees go to miners. Amounts, sender and recipient are hidden on chain by a zk-STARK proof."))
    ActionButton(vm.t("Continue"), Modifier.fillMaxWidth(), enabled = !vm.busy && !vm.recoveryPending, icon = "send") { vm.reviewPayment(recipient, amount, memo) }
}
@Composable private fun FeeDetail(label: String, units: Long) {
    val secondary = MaterialTheme.colorScheme.onSurfaceVariant
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(2.dp)) {
        Text(label, style = MaterialTheme.typography.bodyMedium, color = secondary)
        Text(WalletFormat.fee(units), style = MaterialTheme.typography.titleMedium,
            fontFamily = FontFamily.Monospace, color = MaterialTheme.colorScheme.onSurface)
        Text("$units krypton", style = MaterialTheme.typography.bodyMedium, color = secondary)
    }
}
@Composable fun PaymentDialog(vm: WalletModel, review: PaymentReview) {
    val activity = LocalContext.current as MainActivity
    val vault = remember(activity) { BiometricVault(activity.applicationContext) }
    val supportsBio = remember(review.reviewId) { vault.enabled(review.walletId) && vault.available() }
    var manual by remember(review.reviewId) { mutableStateOf(!supportsBio) }
    var password by remember(review.reviewId) { mutableStateOf("") }
    var ticket by remember(review.reviewId) { mutableStateOf<PaymentAuthorization?>(null) }
    var prompt by remember(review.reviewId) { mutableStateOf<BiometricPrompt?>(null) }
    val amount = WalletFormat.amount(review.units) + " GNR"
    val idle = ticket == null && !vm.busy
    DisposableEffect(review.reviewId) {
        onDispose {
            ticket?.let(vm::cancelBiometricPayment)
            ticket = null
            prompt?.cancelAuthentication()
        }
    }
    fun confirmBiometric() {
        if (ticket != null) return
        val authorization = vm.beginBiometricPayment(review) ?: return
        ticket = authorization
        prompt = vault.unlock(activity, review.walletId, vm.translations,
            validContext = { ticket === authorization && vm.biometricPaymentValid(authorization) },
            success = { secret ->
                ticket = null
                prompt = null
                vm.sendBiometric(authorization, secret)
            },
            failure = { cancelled ->
                vm.cancelBiometricPayment(authorization)
                if (ticket === authorization) {
                    ticket = null
                    prompt = null
                    manual = true
                    if (!cancelled && vm.review === review) vm.error = "Biometric unlock is unavailable. Use your wallet password."
                }
            },
            title = vm.t("Confirm payment"), subtitle = amount,
            description = vm.t("Recipient") + " · " + review.short,
            negative = vm.t("Use wallet password"))
    }
    AlertDialog(onDismissRequest = vm::cancelReview,
        title = { Text(vm.t("Confirm payment")) },
        text = { Column(Modifier.heightIn(max = 500.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(16.dp)) {
            Text(amount, style = MaterialTheme.typography.headlineMedium)
            DetailRow(vm.t("Wallet"), vm.wallet.optJSONObject("active")?.optString("name").orEmpty())
            DetailRow(vm.t("Recipient"), review.short, true)
            FeeDetail(vm.t(if (review.merges > 0) "Fee per transaction" else "Network fee"), review.fee)
            if(review.merges > 0) {
                FeeDetail(vm.t("Estimated network fees"), review.totalFee)
                StatusNote(vm.t("This payment takes a few minutes."), "history")
            }
            DetailRow(vm.t(if (review.merges > 0) "Estimated total" else "Total"), WalletFormat.amount(Math.addExact(review.units, review.totalFee)) + " GNR")
            if(review.memo.isNotBlank()) DetailRow(vm.t("Private memo"), review.memo)
            Text(vm.t("Transfers are final. Amount, sender and recipient stay hidden on chain; proving takes a few seconds."), style = MaterialTheme.typography.bodyMedium)
            if (manual) WalletField(vm.t("Wallet password"), password, { password = it }, secret = true, enabled = idle)
            if (supportsBio) TextButton(enabled = idle, onClick = { password = ""; manual = !manual }) {
                Text(vm.t(if (manual) "Use biometrics" else "Use wallet password"))
            }
        } },
        confirmButton = {
            if (manual) TextButton(enabled = password.isNotBlank() && idle, onClick = {
                val value = password
                password = ""
                vm.send(review, value)
            }) { Text(vm.t("Send now")) }
            else TextButton(enabled = idle, onClick = ::confirmBiometric) { Text(vm.t("Confirm with biometrics")) }
        },
        dismissButton = { TextButton(onClick = vm::cancelReview) { Text(vm.t("Cancel")) } })
}
@Composable fun ReceiveScreen(vm: WalletModel, activity: MainActivity) {
    var full by remember { mutableStateOf(true) }
    val address = vm.wallet.optString(if(full) "address" else "short")
    val bitmap by produceState<Bitmap?>(null, address) {
        value = withContext(Dispatchers.Default) {
            runCatching {
                val matrix = QRCodeWriter().encode(address, BarcodeFormat.QR_CODE, 960, 960, mapOf(EncodeHintType.ERROR_CORRECTION to if(address.length > 512) ErrorCorrectionLevel.L else ErrorCorrectionLevel.M, EncodeHintType.MARGIN to 4))
                val pixels = IntArray(matrix.width * matrix.height) { i -> if(matrix[i % matrix.width, i / matrix.width]) android.graphics.Color.BLACK else android.graphics.Color.WHITE }
                Bitmap.createBitmap(pixels, matrix.width, matrix.height, Bitmap.Config.ARGB_8888)
            }.getOrNull()
        }
    }
    Headline(vm.t("Receive"), vm.t("Scan it with a camera, or copy the address."))
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        FilterChip(selected = full, onClick = { full = true }, label = { Text(vm.t("Full address")) })
        FilterChip(selected = !full, onClick = { full = false }, label = { Text(vm.t("Short address")) })
    }
    Panel {
        Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
            Box(Modifier.widthIn(max=330.dp).fillMaxWidth().aspectRatio(1f).clip(RoundedCornerShape(18.dp)).background(Color.White), contentAlignment = Alignment.Center) {
                if(bitmap != null) Image(bitmap!!.asImageBitmap(), vm.t(if(full) "Your full address" else "Your short address"), Modifier.fillMaxSize().padding(8.dp))
                else CircularProgressIndicator(color = Color.Black)
            }
        }
        Text(vm.t(if(full) "Your full address" else "Your short address"), style = MaterialTheme.typography.titleMedium)
        SelectionContainer { Text(address, Modifier.heightIn(max = 160.dp).verticalScroll(rememberScrollState()), fontFamily = FontFamily.Monospace, fontSize = if(full) 11.sp else 13.sp, lineHeight = 18.sp) }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            ActionButton(vm.t("Copy"), Modifier.weight(1f), primary = false, icon = "copy") { copyAddress(activity, address); vm.notice = "Copied" }
            ActionButton(vm.t("Share"), Modifier.weight(1f), primary = false, icon = "share") { shareAddress(activity, address) }
        }
    }
    if(!full) {
        StatusNote(vm.t("Your short address. Easier to pass on; the sender's wallet looks the full address up on a node."), "info")
        ActionButton(vm.t("Publish"), Modifier.fillMaxWidth(), enabled = !vm.busy, onClick = vm::publish)
    } else StatusNote(vm.t("A full address is long, so its code is fine. Let the code fill the camera's picture and hold still. If it does not scan, copy the address instead."), "qr")
    if (!vm.paymentAlerts || !vm.alertsAvailable) Panel { PaymentNotificationSetting(vm, activity) }
}
@Composable fun HistoryScreen(vm: WalletModel, history: JSONObject = vm.history, verified: Boolean = vm.syncView.complete) {
    var search by remember { mutableStateOf(vm.historyQuery) }
    Headline(vm.t("History"))
    ActionButton(vm.t("Check a payment proof"), Modifier.fillMaxWidth(), primary = false, icon = "shield", enabled = !vm.busy) { vm.navigate("verify-proof") }
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.Bottom, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        WalletField(vm.t("Search"), search, { search = it }, Modifier.weight(1f))
        ActionButton(vm.t("Search"), primary = false, enabled = !vm.busy) { vm.loadHistory(offset = 0, query = search) }
    }
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        listOf("all" to "All", "in" to "Received", "out" to "Sent").forEach { (key, label) ->
            FilterChip(selected = vm.historyKind == key, onClick = { vm.loadHistory(kind = key, offset = 0) }, label = { Text(vm.t(label)) })
        }
    }
    val items = history.objects("items")
    if (items.isNotEmpty() && !verified)
        StatusNote(vm.t("Balance and history may be incomplete until verification finishes."), "history")
    if (items.isEmpty()) EmptyHistory(vm) else Column { items.forEach { TransactionRow(vm, it) } }
    if (vm.historyOffset > 0 || history.optInt("total") > 20) Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
        TextButton(onClick = { vm.loadHistory(offset = vm.historyOffset - 20) }, enabled = vm.historyOffset > 0) { Text(vm.t("Previous page")) }
        TextButton(onClick = { vm.loadHistory(offset = vm.historyOffset + 20) }, enabled = vm.historyOffset + 20 < history.optInt("total")) { Text(vm.t("Next")) }
    }
}
@Composable private fun EmptyHistory(vm: WalletModel) {
    Panel {
        Symbol("history", Modifier.size(32.dp), MaterialTheme.colorScheme.onSurfaceVariant)
        val sync = vm.syncView
        Text(vm.t(if (sync.complete) "No transactions yet" else sync.status), style = MaterialTheme.typography.titleMedium)
        if (sync.complete || vm.route == "history")
            Text(vm.t(if (sync.complete) "Send and receive" else "Balance and history may be incomplete until verification finishes."),
                style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}
@Composable fun TransactionRow(vm: WalletModel, item: JSONObject) {
    val kind = item.optString("kind")
    val incoming = item.optLong("amount") >= 0
    val sign = when { kind == "returned" -> ""; incoming -> "+"; else -> "−" }
    val pending = item.isNull("height") && kind != "returned"
    val label = when(kind) { "out" -> "Sent"; "mining" -> "Mining reward"; "merge" -> "Notes merged"; "returned" -> "Not sent"; else -> "Received" }
    Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(16.dp)).clickable { vm.transaction = item }.padding(vertical = 14.dp, horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Box(Modifier.size(42.dp).clip(CircleShape).background(MaterialTheme.colorScheme.surfaceVariant), contentAlignment = Alignment.Center) { Symbol(if(incoming) "receive" else "send") }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(vm.t(label), style = MaterialTheme.typography.titleMedium)
            if (item.hasPaymentProof()) Row(
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)
            ) {
                Symbol("shield", Modifier.size(13.dp), MaterialTheme.colorScheme.onSurfaceVariant)
                Text(vm.t("Payment proof"), style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            Text(if(pending) vm.t("Pending") else WalletFormat.time(item.optLong("time"), vm.translations.locale), style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            Text(if(vm.balanceHidden) "•••• GNR" else sign + WalletFormat.amount(abs(item.optLong("amount"))) + " GNR", style = MaterialTheme.typography.bodyMedium)
            if (!vm.balanceHidden) WalletFormat.historyFee(kind, item.optString("fee"))?.let { units ->
                Text(vm.t("Network fee") + "  " + WalletFormat.fee(units),
                    style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
        Symbol("next", color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
    HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
}
@Composable fun TransactionDialog(vm: WalletModel, item: JSONObject) {
    val context = LocalContext.current
    val kind = item.optString("kind")
    val fee = WalletFormat.historyFee(kind, item.optString("fee"))
    // The signed wallet movement already includes any fee for this entry.
    val debit = kind == "out" || kind == "merge"
    AlertDialog(onDismissRequest = { vm.transaction = null }, title = { Text(vm.t("Transaction")) }, text = {
        SelectionContainer { Column(Modifier.heightIn(max = 550.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            DetailRow(vm.t(if (debit) "Total" else "Amount"), WalletFormat.amount(item.optLong("amount")) + " GNR")
            if (fee != null) FeeDetail(vm.t("Network fee"), fee)
            else if (debit) DetailRow(vm.t("Network fee"), "—")
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Column(Modifier.weight(1f)) {
                    DetailRow(vm.t("Status"), vm.t(if(kind == "returned") "Not sent" else if(item.isNull("height")) "Pending" else "Confirmed"))
                }
                if (!item.isNull("height")) Column(Modifier.weight(1f)) {
                    DetailRow(vm.t("Block"), item.optLong("height").toString())
                }
            }
            if (item.hasPaymentProof()) PaymentProofActions(vm, item)
            DetailRow(vm.t("Transaction ID"), item.optString("txid"), true)
            if(!item.isNull("to")) DetailRow(vm.t("Recipient"), item.optString("to"), true)
            if(item.optString("memo").isNotBlank()) DetailRow(vm.t("Private memo"), item.optString("memo"))
        } }
    }, confirmButton = { TextButton(onClick = { vm.transaction = null }) { Text(vm.t("Done")) } }, dismissButton = { TextButton(onClick = { copyAddress(context, item.optString("txid")) }) { Text(vm.t("Copy ID")) } })
}
