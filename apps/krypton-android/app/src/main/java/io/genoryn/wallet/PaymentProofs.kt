package io.genoryn.wallet

import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.PersistableBundle
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import org.json.JSONObject

private val transactionId = Regex("[0-9a-fA-F]{64}")

// The sender's retained output disclosure is required. A transaction ID alone is insufficient.
internal fun JSONObject.hasPaymentProof() = optString("kind") == "out" &&
    optBoolean("provable") && transactionId.matches(optString("txid"))

internal fun proofClip(label: String, code: String): ClipData = ClipData.newPlainText(label, code).apply {
    description.extras = PersistableBundle().apply {
        val sensitive = if (Build.VERSION.SDK_INT >= 33) ClipDescription.EXTRA_IS_SENSITIVE
            else "android.content.extra.IS_SENSITIVE"
        putBoolean(sensitive, true)
    }
}

@Composable internal fun PaymentProofActions(vm: WalletModel, item: JSONObject) {
    val scope = rememberCoroutineScope()
    val context = androidx.compose.ui.platform.LocalContext.current
    var working by remember(item) { mutableStateOf(false) }
    var result by remember(item) { mutableStateOf("") }
    fun export(share: Boolean) {
        if (working || vm.busy || vm.transaction !== item) return
        working = true
        result = ""
        scope.launch {
            try {
                val code = vm.paymentProof(item)
                if (share) {
                    val intent = Intent(Intent.ACTION_SEND).apply {
                        type = "text/plain"
                        putExtra(Intent.EXTRA_TEXT, code)
                    }
                    context.startActivity(Intent.createChooser(intent, vm.t("Payment proof")))
                } else {
                    val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
                    clipboard.setPrimaryClip(proofClip(vm.t("Payment proof"), code))
                    result = vm.t("Payment proof copied")
                }
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                result = vm.t(if (share) "This proof cannot be shared from this wallet." else "Could not copy the proof")
            } finally { working = false }
        }
    }
    DisableSelection {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(vm.t("Payment proof"), style = MaterialTheme.typography.titleMedium)
            Text(vm.t("Anyone with this proof can see the payment amount, recipient and memo. Share it only with someone you trust."),
                style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            ActionButton(vm.t("Copy proof"), Modifier.fillMaxWidth(), icon = "copy", enabled = !working && !vm.busy) { export(false) }
            ActionButton(vm.t("Share"), Modifier.fillMaxWidth(), primary = false, icon = "share", enabled = !working && !vm.busy) { export(true) }
            if (result.isNotEmpty()) StatusNote(result, "info")
        }
    }
}

@Composable internal fun VerifyProofScreen(vm: WalletModel) {
    // Never put a disclosure into saved instance state, preferences or navigation arguments.
    val scope = rememberCoroutineScope()
    var input by remember { mutableStateOf("") }
    var report by remember { mutableStateOf<JSONObject?>(null) }
    var checking by remember { mutableStateOf(false) }
    var failure by remember { mutableStateOf("") }
    fun edit(new: String) {
        report = null
        input = if (new.length <= 4000) new else ""
        failure = if (new.length > 4000) vm.translations.error("this is not a payment proof") else ""
    }
    Headline(vm.t("Check a payment proof"))
    Panel {
        OutlinedTextField(
            value = input, onValueChange = ::edit, modifier = Modifier.fillMaxWidth(),
            label = { Text(vm.t("Paste a payment proof")) }, minLines = 3, maxLines = 6,
            textStyle = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, autoCorrectEnabled = false),
            enabled = !checking
        )
        val verifyLabel = vm.t(if (checking) "Checking…" else "Verify")
        ActionPair(verifyLabel, vm.t("Clear")) { verify, clear ->
            ActionButton(verifyLabel, verify,
                enabled = !checking && input.isNotBlank() && !vm.busy) {
                if (!checking) {
                    checking = true
                    failure = ""
                    report = null
                    val code = input.trim()
                    scope.launch {
                        try { report = vm.verifyProof(code) }
                        catch (e: CancellationException) { throw e }
                        catch (e: Exception) { failure = vm.translations.error(e.message ?: "internal error") }
                        finally { checking = false }
                    }
                }
            }
            TextButton(onClick = { edit("") }, modifier = clear, enabled = !checking) { Text(vm.t("Clear")) }
        }
        if (failure.isNotBlank()) StatusNote(failure, "info", warning = true)
    }
    report?.let { ProofReport(vm, it) }
}

@Composable internal fun ProofReport(vm: WalletModel, report: JSONObject) {
    val pending = report.optBoolean("pending")
    val here = report.optBoolean("recipient_confirmed")
    val trusted = here || report.optBoolean("recipient_verified")
    val coin = !report.isNull("coin")
    val value = report.optString("value")
    val amount = if (coin) vm.t("{amount} units of the coin, not GNR", "amount" to value)
        else value.toLongOrNull()?.let { WalletFormat.amount(it) + " GNR" } ?: "—"
    Panel {
        if (coin) StatusNote(vm.t("Not a GNR payment: this proof is for a Krypton coin {coin}",
            "coin" to report.optString("coin")), "info", warning = true)
        if (pending) StatusNote(vm.t("Payment pending"), "history", warning = true)
        if (!trusted) StatusNote(vm.t("unverified recipient: ask them to confirm in their wallet"), "info", warning = true)
        if (!coin && !pending && trusted) StatusNote(vm.t("Valid payment proof"))
        SelectionContainer {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                DetailRow(vm.t("Amount"), amount)
                DetailRow(vm.t("Recipient"), report.optString("recipient"), true)
                if (here) DetailRow(vm.t("Paid to"), vm.t("this wallet"))
                if (!pending) DetailRow(vm.t("Block"), report.optString("height"))
                DetailRow(vm.t("Transaction ID"), report.optString("txid"), true)
                if (report.optString("memo").isNotBlank()) DetailRow(vm.t("Private memo"), report.optString("memo"))
            }
        }
    }
}
