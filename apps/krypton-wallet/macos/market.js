// Display the same cross-page totals as the public book. An order summary is
// never a payment authorization. Buy all / Sell all requests a fresh quote.
function macBookTotals(offers, loaded, usdRate) {
  const ids = new Map();
  for (const o of offers) ids.set(o.id, (ids.get(o.id) || 0) + 1);
  function units(n) {
    const part = String(n % 100000000n).padStart(8, "0").replace(/0+$/, "");
    return String(n / 100000000n) + (part ? "." + part : "");
  }
  for (const selling of [true, false]) {
    const rows = $(selling ? "bdAskRows" : "bdBidRows");
    const table = rows.closest("table");
    let summary = table.previousElementSibling;
    if (!summary.classList.contains("mac-total")) {
      summary = document.createElement("div");
      summary.className = "mac-total";
      table.before(summary);
    }
    if (!loaded) { summary.textContent = T("Order book unavailable"); continue; }
    let gnr = 0n, btc = 0n, count = 0;
    for (const o of offers) {
      if (o.side !== (selling ? "sell_gnr" : "buy_gnr") || !o.id || ids.get(o.id) !== 1 ||
          !o.online || !(selling ? o.backed : o.deposited) || !(o.expires_in > 900) ||
          !Number.isSafeInteger(o.gnr) || !Number.isSafeInteger(o.sats) || o.gnr <= 0 || o.sats < 10000) continue;
      gnr += BigInt(o.gnr);
      btc += BigInt(o.sats);
      count++;
    }
    const fiat = Number.isFinite(usdRate) && usdRate > 0 && btc <= BigInt(Number.MAX_SAFE_INTEGER)
      ? " · ≈ " + GKValue.usd(Number(btc) / 1e8 * usdRate) : "";
    const sum = document.createElement("b"), label = document.createElement("small");
    const legs = [units(btc) + " BTC", units(gnr) + " GNR"];
    sum.textContent = (selling ? legs : legs.reverse()).join(" → ") + fiat;
    label.textContent = T("Before fees") + " · " + Tn(count, "{n} offer", "{n} offers", {n:count}) + " · " + T("Online") + " · > 15 min · " + T("All offers");
    summary.replaceChildren(sum, label);
  }
}

// Display the wallet's verified state independently of the background node.
function macWalletStatus(state) {
  const label = $("sync");
  const source = state.wallet_source === "local" ? T("Local") : T("Light");
  const at = state.synced_height, tip = state.tip?.height;
  const status = state.wallet_ready ? T("Ready") : tip == null ? T("Offline") :
    at == null || at !== tip ? T("Syncing") : T("Verifying");
  label.className = "badge " + (state.wallet_ready ? "ok" : "warn");
  label.textContent = T("Wallet") + " · " + status + " · " + source;
  label.title = T("Verified height") + " " + (at ?? "–") + " / " + (tip ?? "–");
  if (!state.wallet_ready && tip != null && at !== tip)
    label.textContent += " " + (at ?? 0) + "/" + tip;
}

// Only an opaque random ID survives an uncertain WebView response. A new
// attempt from the unchanged form must reuse the confirmation the wallet saw.
function macIntent() {
  const previous = sessionStorage.getItem('pendingPayment');
  if (previous) return previous;
  const id = Array.from(crypto.getRandomValues(new Uint8Array(16)), x => x.toString(16).padStart(2, '0')).join('');
  sessionStorage.setItem('pendingPayment', id);
  return id;
}
function macClearIntent() {
  sessionStorage.removeItem('pendingPayment');
}
function macPaymentError(error) {
  toast(error.message + ' · ' + T("Check History before trying again."), true);
  if (error.message.includes("payment already requested")) {
    $('amount').value = '';
    $('memo').value = '';
    SEND_MAX = false;
    goTab('history');
    macClearIntent();
  }
}
