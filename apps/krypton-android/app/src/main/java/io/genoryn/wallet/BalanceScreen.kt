package io.genoryn.wallet

import android.content.ClipboardManager
import android.content.ClipDescription
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay

@Composable internal fun BalanceScreen(vm: WalletModel) {
    val clipboard = LocalContext.current.getSystemService(ClipboardManager::class.java)
    Headline(vm.t("Balance preview"), vm.t("Only spendable GNR is shared. No address, keys or payment permission."))
    StatusNote(vm.t("Scan only your own exchange tab. Reject requests from other people."), warning = true)
    if (!vm.canPreviewBalance() || !vm.stateReady || !vm.syncView.complete) {
        vm.balancePreview?.let { old -> LaunchedEffect(old) { vm.dismissPreview(old) } }
        StatusNote(vm.t("Wait for a verified balance and try again."), "info")
        return
    }
    val card = vm.balancePreview
    if (card == null) {
        Panel {
            Text("genoryn.exchange · genoryn.trade", style = MaterialTheme.typography.labelLarge)
            ActionButton(vm.t("Scan QR code"), Modifier.fillMaxWidth(), icon = "qr", enabled = !vm.busy, onClick = vm::startBalanceScan)
            ActionButton(vm.t("Paste request"), Modifier.fillMaxWidth(), primary = false, icon = "copy", enabled = !vm.busy) {
                // Read a single plain-text item only on a direct tap. Never dereference a content URI.
                val text = runCatching {
                    val clip = clipboard?.primaryClip?.takeIf {
                        it.itemCount == 1 && it.description.hasMimeType(ClipDescription.MIMETYPE_TEXT_PLAIN)
                    }
                    clip?.getItemAt(0)?.takeIf { it.uri == null && it.intent == null }?.text
                        ?.takeIf { it.length == BalanceRequest.LENGTH }?.toString()
                }.getOrNull()
                vm.reviewBalanceRequest(text.orEmpty())
            }
        }
        return
    }
    key(card) {
        var matched by remember { mutableStateOf(false) }
        var remaining by remember { mutableLongStateOf(card.request.expires - System.currentTimeMillis() / 1000) }
        LaunchedEffect(card) {
            while (vm.previewCurrent(card)) {
                remaining = card.request.expires - System.currentTimeMillis() / 1000
                delay(500)
            }
            if (vm.balancePreview === card) {
                vm.dismissPreview(card)
                vm.error = "No reply copied. Check the balance and scan a new request."
            }
        }
        Panel {
            Text(card.request.domain, style = MaterialTheme.typography.titleLarge)
            DetailRow(vm.t("Wallet"), vm.wallet.optJSONObject("active")?.optString("name").orEmpty())
            Text(vm.t("Spendable"), style = MaterialTheme.typography.bodyMedium)
            Text(WalletFormat.amount(card.atoms) + " GNR", Modifier.horizontalScroll(rememberScrollState()),
                style = MaterialTheme.typography.titleLarge, softWrap = false)
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            SectionTitle(vm.t("Verification code"))
            Text(card.request.code, style = MaterialTheme.typography.titleLarge, fontFamily = FontFamily.Monospace)
            Text(vm.t("Expires in {n} seconds", "n" to remaining.coerceIn(0L, 195L)), style = MaterialTheme.typography.bodyMedium)
            Row(Modifier.fillMaxWidth().toggleable(matched, enabled = !vm.busy, role = Role.Checkbox) { matched = it },
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Checkbox(matched, onCheckedChange = null, enabled = !vm.busy)
                Text(vm.t("I opened this tab myself. The exact domain and code match."), Modifier.weight(1f))
            }
            ActionButton(vm.t("Approve and copy reply"), Modifier.fillMaxWidth(), icon = "copy",
                enabled = !vm.busy && matched && remaining > 0 && vm.previewCurrent(card)) {
                vm.approveBalance(card, matched)
            }
            TextButton(onClick = { vm.dismissPreview(card) }, enabled = !vm.busy) { Text(vm.t("Cancel")) }
        }
    }
}
