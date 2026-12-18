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
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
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
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.delay
import java.text.NumberFormat
import java.util.Locale
import kotlinx.coroutines.withContext
import org.json.JSONObject
import kotlin.math.abs

@Composable private fun NodeSymbol(signal: NodeSignal) {
    val (icon, tint) = when (signal) {
        NodeSignal.Verified -> "check" to Success
        NodeSignal.Checking -> "history" to Warning
        NodeSignal.Offline -> "close" to Color(0xFFA3A3A3)
    }
    Box(Modifier.size(28.dp).background(Color(0xFF141414), CircleShape), contentAlignment = Alignment.Center) {
        Symbol(icon, Modifier.size(18.dp), tint)
    }
}

/** Only the icon changes while polling. Detailed, localized status belongs in a separate surface. */
@Composable internal fun NodeIndicator(vm: WalletModel, sync: LightSyncView) {
    var expanded by remember(vm.activeId, vm.privacyEpoch) { mutableStateOf(false) }
    val label = vm.t("Node connection")
    val status = vm.t(sync.status)
    IconButton(onClick = { expanded = true }, modifier = Modifier.size(48.dp).semantics {
        contentDescription = label
        stateDescription = status
    }) { NodeSymbol(sync.signal) }
    if (!expanded) return

    val bytes = vm.syncStatus.takeUnless { it.isNull("session_bytes") }?.optLong("session_bytes")
    AlertDialog(
        onDismissRequest = { expanded = false },
        title = { Text(label) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(16.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    NodeSymbol(sync.signal)
                    Text(status, style = MaterialTheme.typography.titleMedium,
                        modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite })
                }
                HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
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
                if (!sync.complete) Text(vm.t("Balance and history may be incomplete until verification finishes."),
                    style = MaterialTheme.typography.bodyMedium)
                if (sync.signal == NodeSignal.Offline) StatusNote(vm.translations.error(sync.problem), "info", true)
            }
        },
        dismissButton = {
            TextButton(onClick = { vm.sync() }, enabled = !vm.busy && !sync.throttled) {
                Symbol("refresh", Modifier.size(18.dp))
                Spacer(Modifier.width(8.dp))
                Text(vm.t("Refresh"))
            }
        },
        confirmButton = { TextButton(onClick = { expanded = false }) { Text(vm.t("Close")) } }
    )
}

/** Keep every digit and the unit together, even for fractional balances and large text settings. */
@Composable private fun BalanceAmount(amount: String) {
    val display = MaterialTheme.typography.displayLarge
    val secondary = MaterialTheme.colorScheme.onSurfaceVariant
    val measurer = rememberTextMeasurer()
    val lineHeight = with(LocalDensity.current) { display.lineHeight.toDp() }
    BoxWithConstraints(Modifier.fillMaxWidth().heightIn(min = lineHeight), contentAlignment = Alignment.CenterStart) {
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

@OptIn(ExperimentalLayoutApi::class)
@Composable private fun ReferencePriceRow(vm: WalletModel, total: Long?) {
    if (!vm.unlocked || vm.activeId.isBlank()) return
    val settings = vm.wallet.optJSONObject("settings") ?: return
    val list = settings.optJSONArray("nodes") ?: return
    val nodes = List(list.length()) { list.optString(it) }
    if (!ReferencePrice.eligible(BuildConfig.WALLET_NETWORK, nodes) ||
        !settings.isNull("proxy") || settings.opt("share_prices") == false) return

    val quote by key(vm.activeId, vm.privacyEpoch, nodes) {
        produceState<ReferencePrice?>(null) {
            // One public quote for both labels. Expire independently if refresh
            // is slow, without exposing a wallet ID or balance to PriceReader.
            var timeout: Job? = null
            while (true) {
                val price = vm.prices.read(BuildConfig.WALLET_NETWORK, nodes)
                timeout?.cancel()
                value = price
                if (price != null) timeout = launch {
                    delay(((price.expires + 1) * 1000 - System.currentTimeMillis()).coerceAtLeast(1))
                    value = null
                }
                delay(60_000L)
            }
        }
    }
    val now = System.currentTimeMillis() / 1000
    val price = quote?.takeIf { it.isCurrent(now) }
    val locale = Locale.forLanguageTag(vm.language)
    val usd = price?.usd?.let { value ->
        val fmt = NumberFormat.getNumberInstance(locale).apply {
            minimumFractionDigits = 2
            maximumFractionDigits = if (value.toDouble() < 1) 6 else 4
        }
        if (value.toDouble() < 0.000001) "< $" + fmt.format(0.000001) else "$" + fmt.format(value)
    }
    val btc = price?.btc?.let { NumberFormat.getNumberInstance(locale).apply {
        maximumFractionDigits = 14
    }.format(it) + " BTC" }
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(3.dp)) {
        FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Text(vm.t("Total value (USD)"), style = MaterialTheme.typography.labelLarge,
                modifier = Modifier.alignByBaseline(), color = MaterialTheme.colorScheme.onSurfaceVariant)
            Text(ReferencePrice.totalLabel(price, total, now, locale, vm.balanceHidden),
                modifier = Modifier.alignByBaseline().horizontalScroll(rememberScrollState()),
                style = MaterialTheme.typography.titleLarge)
        }
        Spacer(Modifier.height(3.dp))
        Text(vm.t("Reference price") + if (price?.lowConfidence == true) " · " + vm.t("low confidence") else "",
            style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Text("1 GNR ≈ " + (usd ?: btc ?: "—"), style = MaterialTheme.typography.titleSmall)
            if (usd != null && btc != null) Text(btc, style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

@Composable fun HomeScreen(vm: WalletModel) {
    val balance = vm.wallet.optJSONObject("balance") ?: JSONObject()
    val sync = vm.syncView
    val verified = sync.verified != null
    val total = WalletFormat.visibleTotal(balance.opt("total"), sync.verified,
        active = vm.unlocked && vm.activeId.isNotBlank(), hidden = vm.balanceHidden)
    val colors = MaterialTheme.colorScheme
    Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(24.dp))
        .background(Brush.linearGradient(listOf(colors.surfaceVariant, colors.surface)))
        .padding(start = 20.dp, end = 20.dp, top = 8.dp, bottom = 20.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Column {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(vm.t(if (verified && !sync.complete) "Last verified balance" else "Balance"),
                    style = MaterialTheme.typography.labelLarge, color = colors.onSurfaceVariant,
                    modifier = Modifier.weight(1f))
                IconAction(vm.t(if (vm.balanceHidden) "Show balance" else "Hide balance"), "eye") { vm.toggleBalance() }
            }
            BalanceAmount(if (vm.balanceHidden) "••••••" else total?.let { WalletFormat.amount(it) } ?: "—")
            ReferencePriceRow(vm, total)
        }
        HorizontalDivider(color = colors.outlineVariant)
        BalanceLine(vm.t("Spendable"), if(vm.balanceHidden) "••••" else if(!vm.stateReady || !sync.readyToSpend || balance.isNull("spendable")) "—" else WalletFormat.amount((balance.optLong("spendable") - vm.wallet.optLong("reserved")).coerceAtLeast(0)) + " GNR")
        if(vm.wallet.optLong("reserved") > 0) BalanceLine(vm.t("Reserved"), if(vm.balanceHidden) "••••" else WalletFormat.amount(vm.wallet.optLong("reserved")) + " GNR")
        if (balance.optLong("pending") > 0) BalanceLine(vm.t("Pending"), if(vm.balanceHidden) "••••" else WalletFormat.amount(balance.optLong("pending")) + " GNR")
        if (balance.optLong("immature") > 0) BalanceLine(vm.t("Maturing mining rewards"), if(vm.balanceHidden) "••••" else WalletFormat.amount(balance.optLong("immature")) + " GNR")
        val incoming = vm.wallet.objects("incoming").sumOf { it.optLong("value") }
        if (incoming > 0) BalanceLine(vm.t("Incoming, not confirmed yet"), if(vm.balanceHidden) "••••" else WalletFormat.amount(incoming) + " GNR")
    }
    ActionPair(vm.t("Send"), vm.t("Receive")) { send, receive ->
        ActionButton(vm.t("Send"), send, icon = "send", enabled = !vm.busy && !vm.recoveryPending && vm.stateReady) { vm.navigate("send") }
        ActionButton(vm.t("Receive"), receive, primary = false, icon = "receive",
            enabled = !vm.busy && !vm.wallet.isNull("address") && !vm.wallet.isNull("short")) { vm.navigate("receive") }
    }
    if (vm.mayReviewOffer()) ActionButton(vm.t("Review offer"), primary = false, icon = "pulse",
        enabled = !vm.busy) { vm.navigate("offer") }
    if (vm.canPreviewBalance()) ActionButton(vm.t("Balance preview"), primary = false, icon = "shield",
        enabled = !vm.busy) { vm.navigate("balance-view") }
    if (vm.recoveryPending) Panel {
        SectionTitle(vm.t("Your recovery phrase"))
        Text(vm.t("Write all 24 words with their numbers on paper, in order, and keep them offline. Anyone with them controls your funds."), style = MaterialTheme.typography.bodyMedium)
        ActionButton(vm.t("Show the words again"), enabled = !vm.busy) { vm.navigate("reveal") }
    }
    vm.biometricReminder?.takeIf {
        it.matches(vm.activeId, vm.privacyEpoch) && vm.unlocked && !vm.busy && !vm.recoveryPending
    }?.let { BiometricReminderCard(vm, it) }
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
        Symbol("shield", color = colors.onSurfaceVariant)
        Text(vm.t("Private payments: amounts, sender and recipient stay hidden on chain."),
            style = MaterialTheme.typography.bodyMedium, color = colors.onSurfaceVariant)
    }
    SectionTitle(vm.t("Latest transactions")) { TextButton(onClick = { vm.navigate("history") }) { Text(vm.t("All history")) } }
    val recent = vm.wallet.objects("recent")
    if (recent.isEmpty()) EmptyHistory(vm) else recent.forEach { TransactionRow(vm, it) }
}
@OptIn(ExperimentalLayoutApi::class)
@Composable private fun BiometricReminderCard(vm: WalletModel, card: BiometricReminder) {
    Panel {
        SectionTitle(vm.t("Biometric unlock"))
        Text(vm.t("Unlock and confirm reviewed payments with your fingerprint or face. You can always use your wallet password."),
            style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        ActionButton(vm.t("Set up biometrics"), Modifier.fillMaxWidth(), primary = false, icon = "shield") {
            vm.answerReminder(card, BiometricReminder.Choice.SET_UP)
        }
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            TextButton(onClick = { vm.answerReminder(card, BiometricReminder.Choice.LATER) }) { Text(vm.t("Not now")) }
            TextButton(onClick = { vm.answerReminder(card, BiometricReminder.Choice.NEVER) }) { Text(vm.t("Don’t ask again")) }
        }
    }
}
@OptIn(ExperimentalLayoutApi::class)
@Composable private fun BalanceLine(label: String, value: String) {
    FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
        Text(label, Modifier.padding(end = 10.dp), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Text(value, Modifier.horizontalScroll(rememberScrollState()), style = MaterialTheme.typography.labelLarge, softWrap = false)
    }
}
@Composable fun SendScreen(vm: WalletModel, scan: () -> Unit) = key(vm.activeId, vm.privacyEpoch, vm.paymentForm) {
    val form = vm.paymentForm
    val fields = form.fields
    val (recipient, amount, memo, choice, custom, maxMode) = fields
    var refresh by remember { mutableIntStateOf(0) }
    var fees by remember(refresh) { mutableStateOf<PaymentFees?>(null) }
    var failed by remember(refresh) { mutableStateOf(false) }
    val fee = fees?.selected(choice, custom, vm.translations.locale)
    val ready = vm.syncView.readyToSpend
    var maximum by remember(maxMode, fee, ready) { mutableStateOf<String?>(null) }
    val validMemo = remember(memo) { PaymentLimits.validMemo(memo) }
    val editable = !vm.busy && !vm.recoveryPending && vm.stateReady && vm.review == null && vm.scan == null
    LaunchedEffect(refresh) {
        try { fees = vm.sendFees() }
        catch (e: kotlinx.coroutines.CancellationException) { throw e }
        catch (_: Exception) { failed = true }
    }
    // Changing a fee immediately invalidates the old Max, including while typing a custom fee.
    LaunchedEffect(maxMode, fee, ready) {
        if (maxMode && fee != null && ready) {
            if (choice == FeeChoice.CUSTOM) kotlinx.coroutines.delay(250)
            try { maximum = vm.maximumPayment(fee) }
            catch (e: kotlinx.coroutines.CancellationException) { throw e }
            catch (e: Exception) { form.edit { copy(maxMode = false) }; vm.error = e.message ?: "internal error" }
        }
    }
    Headline(vm.t("Send"))
    Panel {
        Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            WalletField(vm.t("Recipient"), recipient, { form.edit { copy(recipient = it) } }, multiline = true, enabled = editable)
            ActionButton(vm.t("Scan QR code"), primary = false, icon = "qr", enabled = editable, onClick = scan)
            ActionPair(vm.t("Amount (GNR)"), vm.t("Max"), fieldFirst = true) { field, button ->
                WalletField(vm.t("Amount (GNR)"), if (maxMode) maximum.orEmpty() else amount,
                    { form.edit { copy(maxMode = false, amount = it) } }, field, keyboard = KeyboardType.Decimal, enabled = editable)
                ActionButton(vm.t("Max"), button, primary = maxMode, enabled = editable && fee != null && ready && !maxMode) {
                    form.edit { copy(amount = "", maxMode = true) }
                }
            }
            if (failed) {
                Text(vm.t("The network fee is not known yet; try again in a moment"))
                TextButton(onClick = { refresh++ }) { Text(vm.t("Refresh")) }
            } else {
                var expanded by remember { mutableStateOf(false) }
                Box {
                    Surface(onClick = { expanded = true }, enabled = editable && fees != null,
                        shape = RoundedCornerShape(14.dp), color = MaterialTheme.colorScheme.surfaceVariant) {
                        Row(Modifier.fillMaxWidth().padding(14.dp), verticalAlignment = Alignment.CenterVertically) {
                            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                                Text(vm.t("Network fee") + " · " + vm.t(choice.label), style = MaterialTheme.typography.labelLarge)
                                if (fee != null) Text(WalletFormat.fee(fee), fontFamily = FontFamily.Monospace)
                                else if (fees == null) LinearProgressIndicator(Modifier.fillMaxWidth())
                            }
                            Symbol("next", Modifier.rotate(90f))
                        }
                    }
                    DropdownMenu(expanded, { expanded = false }) {
                        FeeChoice.entries.forEach { option ->
                            val quote = fees?.selected(option, custom, vm.translations.locale)
                            DropdownMenuItem(text = {
                                Column {
                                    Text(vm.t(option.label))
                                    if (quote != null && option != FeeChoice.CUSTOM)
                                        Text(WalletFormat.fee(quote), fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall)
                                }
                            }, enabled = option == FeeChoice.CUSTOM || quote != null,
                                onClick = { form.edit { copy(choice = option) }; expanded = false })
                        }
                    }
                }
                if (choice == FeeChoice.CUSTOM) fees?.let { bounds ->
                    OutlinedTextField(custom, { form.edit { copy(custom = it) } }, Modifier.fillMaxWidth(), enabled = editable,
                        label = { Text(vm.t("Custom fee in GNR")) }, singleLine = true, shape = RoundedCornerShape(14.dp),
                        isError = custom.isNotEmpty() && fee == null,
                        supportingText = { Text("${WalletFormat.amount(bounds.min)} – ${WalletFormat.amount(bounds.max)} GNR") },
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal, autoCorrectEnabled = false))
                }
            }
            OutlinedTextField(memo, { form.edit { copy(memo = it) } }, Modifier.fillMaxWidth(), enabled = editable,
                label = { Text(vm.t("Private memo (only the recipient can read it)"), style = MaterialTheme.typography.bodyMedium) }, singleLine = true,
                isError = !validMemo, shape = RoundedCornerShape(14.dp), keyboardOptions = KeyboardOptions(autoCorrectEnabled = false),
                supportingText = { Text(vm.t(if (validMemo) "If an exchange requires a deposit reference, enter it exactly in the memo."
                    else "Use up to 128 bytes of plain text for the memo.")) })
        }
    }
    StatusNote(vm.t("Fees go to miners. Amounts, sender and recipient are hidden on chain by a zk-STARK proof."))
    ActionButton(vm.t("Continue"), Modifier.fillMaxWidth(),
        enabled = editable && fee != null && validMemo && (!maxMode || maximum != null), icon = "send") {
        if (fee != null) vm.reviewPayment(fields, maximum, fee)
    }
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
            if(review.memo.isNotEmpty()) DetailRow(vm.t("Private memo"), review.memo, true)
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
@OptIn(ExperimentalLayoutApi::class)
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
    FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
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
        ActionPair(vm.t("Copy"), vm.t("Share")) { copy, share ->
            ActionButton(vm.t("Copy"), copy, primary = false, icon = "copy") { copyAddress(activity, address); vm.notice = "Copied" }
            ActionButton(vm.t("Share"), share, primary = false, icon = "share") { shareAddress(activity, address) }
        }
    }
    if(!full) {
        StatusNote(vm.t("Your short address. Easier to pass on; the sender's wallet looks the full address up on a node."), "info")
        ActionButton(vm.t("Publish"), Modifier.fillMaxWidth(), enabled = !vm.busy, onClick = vm::publish)
    } else StatusNote(vm.t("A full address is long, so its code is fine. Let the code fill the camera's picture and hold still. If it does not scan, copy the address instead."), "qr")
    if (!vm.paymentAlerts || !vm.alertsAvailable) Panel { PaymentNotificationSetting(vm, activity) }
}
@OptIn(ExperimentalLayoutApi::class)
@Composable fun HistoryScreen(vm: WalletModel, history: JSONObject = vm.history, verified: Boolean = vm.syncView.complete) {
    var search by remember { mutableStateOf(vm.historyQuery) }
    Headline(vm.t("History"))
    ActionButton(vm.t("Check a payment proof"), Modifier.fillMaxWidth(), primary = false, icon = "shield", enabled = !vm.busy) { vm.navigate("verify-proof") }
    ActionPair(vm.t("Search"), vm.t("Search"), fieldFirst = true) { field, button ->
        WalletField(vm.t("Search"), search, { search = it }, field)
        ActionButton(vm.t("Search"), button, primary = false, enabled = !vm.busy) { vm.loadHistory(offset = 0, query = search) }
    }
    FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        listOf("all" to "All", "in" to "Received", "out" to "Sent").forEach { (key, label) ->
            FilterChip(selected = vm.historyKind == key, onClick = { vm.loadHistory(kind = key, offset = 0) }, label = { Text(vm.t(label)) })
        }
    }
    val items = history.objects("items")
    if (items.isNotEmpty() && !verified)
        StatusNote(vm.t("Balance and history may be incomplete until verification finishes."), "history")
    if (items.isEmpty()) EmptyHistory(vm) else Column { items.forEach { TransactionRow(vm, it) } }
    if (vm.historyOffset > 0 || history.optInt("total") > 20) FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
        TextButton(onClick = { vm.loadHistory(offset = vm.historyOffset - 20) }, enabled = vm.historyOffset > 0) { Text(vm.t("Previous page")) }
        TextButton(onClick = { vm.loadHistory(offset = vm.historyOffset + 20) }, enabled = vm.historyOffset + 20 < history.optInt("total")) { Text(vm.t("Next")) }
    }
}
@Composable private fun EmptyHistory(vm: WalletModel) {
    Panel {
        val secondary = MaterialTheme.colorScheme.onSurfaceVariant
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(14.dp)) {
            Box(Modifier.size(42.dp).background(MaterialTheme.colorScheme.surfaceVariant, CircleShape),
                contentAlignment = Alignment.Center) { Symbol("history", color = secondary) }
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                val complete = vm.syncView.complete
                Text(vm.t(if (complete) "No transactions yet" else "History"), style = MaterialTheme.typography.titleMedium)
                Text(vm.t(if (complete) "Send and receive" else "Balance and history may be incomplete until verification finishes."),
                    style = MaterialTheme.typography.bodyMedium, color = secondary)
            }
        }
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
            Text(if(vm.balanceHidden) "•••• GNR" else sign + WalletFormat.amount(abs(item.optLong("amount"))) + " GNR",
                Modifier.horizontalScroll(rememberScrollState()), softWrap = false, style = MaterialTheme.typography.bodyMedium)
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
