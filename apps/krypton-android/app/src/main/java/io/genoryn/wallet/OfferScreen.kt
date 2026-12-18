package io.genoryn.wallet

import android.content.ClipData
import android.content.ClipboardManager
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.*
import androidx.compose.ui.Modifier
import androidx.compose.runtime.*
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import kotlinx.coroutines.delay
import java.util.Locale

// Follow the same network and privacy choices as the home quote.
internal fun WalletModel.mayReviewOffer(): Boolean {
    val settings = wallet.optJSONObject("settings") ?: return false
    val nodes = settings.optJSONArray("nodes") ?: return false
    return unlocked && !recoveryPending && settings.isNull("proxy") &&
        settings.opt("share_prices") != false && nodes.length() == 1 &&
        ReferencePrice.eligible(BuildConfig.WALLET_NETWORK, listOf(nodes.optString(0)))
}

@Composable
internal fun OfferScreen(vm: WalletModel) {
    val problem = vm.t("Cannot confirm a live, funded offer with at least 15 minutes left.")
    if (!vm.mayReviewOffer()) {
        StatusNote(problem, "info", true)
        return
    }
    val clipboard = LocalContext.current.getSystemService(ClipboardManager::class.java)
    val source = vm.offerId
    Headline(vm.t("Review offer"), vm.t("Read only. Check the public order book on genoryn.io. No balance or keys are shared."))
    Panel {
        ActionButton(vm.t("Scan QR code"), icon = "qr", enabled = !vm.busy, onClick = vm::startOfferScan)
        ActionButton(vm.t("Paste offer link"), primary = false, icon = "copy", enabled = !vm.busy) {
            // Only plain text, only on a direct tap. Never follow a content URI or intent.
            val raw = runCatching {
                val clip = clipboard?.primaryClip?.takeIf { it.itemCount == 1 }
                clip?.getItemAt(0)?.text?.takeIf { it.length <= 96 }?.toString()
            }.getOrNull()
            vm.selectOffer(raw.orEmpty())
        }
    }
    if (source == null) return
    key(source, vm.activeId, vm.privacyEpoch) {
        var item by remember { mutableStateOf<OfferReview?>(null) }
        var loading by remember { mutableStateOf(false) }
        var checked by remember { mutableStateOf(false) }
        var reload by remember { mutableIntStateOf(0) }
        LaunchedEffect(reload) {
            if (reload == 0 || !vm.mayReviewOffer()) return@LaunchedEffect
            loading = true
            item = null
            val row = vm.prices.review(source)
            checked = true
            loading = false
            if (row == null || !vm.mayReviewOffer()) return@LaunchedEffect
            item = row
            while (row.fresh(System.currentTimeMillis() / 1000)) delay(1000)
            item = null
        }
        Panel {
            Text(source, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodyMedium)
            val offer = item
            if (offer != null) {
                SectionTitle(vm.t(if (offer.buy) "Buy GNR" else "Sell GNR"))
                val amount = WalletFormat.amount(offer.gnr)
                Text("$amount GNR", modifier = Modifier.horizontalScroll(rememberScrollState()),
                    style = if (amount.length > 12) MaterialTheme.typography.titleMedium else MaterialTheme.typography.headlineSmall)
                Text("↔ " + WalletFormat.amount(offer.sats) + " BTC", modifier = Modifier.horizontalScroll(rememberScrollState()),
                    style = MaterialTheme.typography.titleLarge)
                HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                Text(vm.t("Price per GNR"), style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant)
                Text("≈ " + offer.price + " sat", modifier = Modifier.horizontalScroll(rememberScrollState()))
                Text(vm.t("Expires") + " · " + WalletFormat.time(offer.expires, Locale.forLanguageTag(vm.language)))
                Text(vm.t("Paste the ID in the desktop Exchange. Check the amounts and fees there before confirming."),
                    color = MaterialTheme.colorScheme.onSurfaceVariant)
                ActionButton(vm.t("Copy offer ID"), icon = "copy") {
                    if (source == vm.offerId && vm.mayReviewOffer() && offer.fresh(System.currentTimeMillis() / 1000)) {
                        clipboard?.setPrimaryClip(ClipData.newPlainText("GNR offer ID", offer.id))
                    }
                }
            } else if (checked && !loading) StatusNote(problem, "info", true)
            ActionButton(vm.t(if (loading) "Checking…" else if (checked) "Refresh" else "Check offer"),
                primary = !checked, enabled = !loading && !vm.busy, icon = "refresh") { reload++ }
        }
    }
}
