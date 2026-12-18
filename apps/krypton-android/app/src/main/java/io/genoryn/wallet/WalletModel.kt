package io.genoryn.wallet

import android.app.Application
import android.app.KeyguardManager
import android.net.Uri
import android.os.SystemClock
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.edit
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.net.URLEncoder
import java.nio.charset.StandardCharsets
import java.io.File
import java.util.concurrent.Executors

data class BackupDocument(val name: String, val data: String)

class WalletModel(app: Application) : AndroidViewModel(app) {
    private val prefs = app.getSharedPreferences("appearance", 0)
    var language by mutableStateOf(prefs.getString("language", null) ?: Translations.deviceLanguage()); private set
    var theme by mutableStateOf(prefs.getString("theme", "dark") ?: "dark"); private set
    // Keep the user's existing startup sound opt-out when upgrading.
    var soundsEnabled by mutableStateOf(prefs.getBoolean("startup_sound", true)); private set
    var paymentAlerts by mutableStateOf(prefs.getBoolean("payment_alerts", false)); private set
    var alertsAvailable by mutableStateOf(PaymentAlerts.available(app)); private set
    private val soundSession = WalletSoundSession()
    var translations by mutableStateOf(Translations(app, language)); private set
    var wallet by mutableStateOf(JSONObject()); private set
    var history by mutableStateOf(JSONObject()); private set
    var syncStatus by mutableStateOf(JSONObject()); private set
    var route by mutableStateOf("home")
    var booting by mutableStateOf(true); private set
    var bootError by mutableStateOf(""); private set
    var operation by mutableStateOf(""); private set
    var error by mutableStateOf("")
    var notice by mutableStateOf("")
    var mnemonic by mutableStateOf<String?>(null); private set
    var mnemonicNew by mutableStateOf(false); private set
    var privacyEpoch by mutableIntStateOf(0); private set
    var masked by mutableStateOf(false); private set
    var balanceHidden by mutableStateOf(prefs.getBoolean("hide_balance", false)); private set
    var recoveryPending by mutableStateOf(false); private set
    internal var biometricReminder by mutableStateOf<BiometricReminder?>(null); private set
    internal var paymentForm by mutableStateOf(PaymentForm()); private set
    internal var scan by mutableStateOf<AddressScan?>(null); private set
    internal var offerId by mutableStateOf<String?>(null); private set
    internal var balancePreview by mutableStateOf<BalancePreview?>(null); private set
    private var verifiedAtMs = -1L
    val review get() = paymentForm.review
    var transaction by mutableStateOf<JSONObject?>(null)
    var backup by mutableStateOf<BackupDocument?>(null)
    var importData by mutableStateOf<String?>(null)
    var automaticUpdates by mutableStateOf(prefs.getBoolean("automatic_updates", true)); private set
    var availableUpdate by mutableStateOf<UpdateInfo?>(null); private set
    var downloadedUpdate by mutableStateOf<File?>(null); private set
    var updateBusy by mutableStateOf(false); private set
    var updateStatus by mutableStateOf(""); private set
    private val updater by lazy { UpdateManager(getApplication()) }
    var historyKind by mutableStateOf("all"); private set
    var historyOffset by mutableIntStateOf(0); private set
    var historyQuery by mutableStateOf(""); private set
    var externalActivity = false
    private var started = false
    private var foreground = false
    private val unlockEntry = UnlockEntry()
    internal val prices = PriceReader()
    private var stateSequence = 0
    private var transportProblem by mutableStateOf("")
    private var ticking = false
    private val syncBackoff = SyncBackoff()
    private var deferredLock = false
    private var initializing = false
    private var historySequence = 0
    private val paymentAuthorizations = PaymentAuthorizationGate()
    var stateReady by mutableStateOf(false); private set
    val busy get() = operation.isNotEmpty()
    val activeId get() = wallet.optJSONObject("active")?.optString("id").orEmpty()
    val unlocked get() = wallet.optBoolean("unlocked") && !masked
    val exists get() = wallet.optBoolean("exists")
    val syncView get() = LightSyncView(
        if (!unlocked || wallet.isNull("synced_height")) null else wallet.optLong("synced_height"),
        wallet.optJSONObject("tip")?.takeUnless { it.isNull("height") }?.optLong("height"),
        transportProblem.ifBlank { wallet.optString("error").takeUnless { it == "null" }.orEmpty() },
        syncStatus.optString("phase")
    )

    init {
        start()
        viewModelScope.launch {
            while (true) {
                delay(4000)
                // Check idle locks locally even during a long network request or 429 cooldown.
                if (started && foreground && unlocked && (!busy || operation == "Sending your payment")) checkSession()
            }
        }
        viewModelScope.launch {
            try {
                val cached = withContext(Dispatchers.IO) { updater.cachedUpdate() }
                if (cached != null) { availableUpdate = cached.first; downloadedUpdate = cached.second; updateStatus = "Update ready to install" }
            } catch (_: Exception) { /* Unverified cached packages never become installable. */ }
        }
        viewModelScope.launch {
            delay(20_000)
            while (true) {
                if (automaticUpdates && started && foreground && updater.shouldCheck() && System.currentTimeMillis() - prefs.getLong("auto_update_attempt", 0) >= 6 * 60 * 60 * 1000L) checkUpdates(quiet = true)
                delay(60_000)
            }
        }
        viewModelScope.launch {
            while (true) {
                // The native proof cache is valid for four seconds.
                delay(4_200)
                if (started && foreground && !masked) sync()
            }
        }
        viewModelScope.launch {
            while (true) {
                delay(1000)
                if (started && foreground && unlocked && ticking && (route == "home" || route == "history")) {
                    val epoch = privacyEpoch
                    try {
                        val status = api("/api/sync-status?_poll=1")
                        if (epoch == privacyEpoch && foreground && unlocked) syncStatus = status
                    } catch (_: Exception) { /* State still carries the last verified height and error. */ }
                }
            }
        }
    }

    fun t(s: String, vararg args: Pair<String, Any>) = translations.t(s, *args)
    fun start() {
        if (initializing) return
        initializing = true; booting = true; bootError = ""
        viewModelScope.launch {
            try {
                withContext(Dispatchers.IO) { unwrap(NativeBridge.initialize(getApplication<Application>().noBackupFilesDir.absolutePath, BuildConfig.WALLET_NETWORK)) }
                started = true
                readLocalState()
                booting = false
                sync()
            } catch (e: Exception) { bootError = e.message ?: "The wallet did not open"; booting = false }
            catch (_: LinkageError) { bootError = "The wallet engine did not start"; booting = false }
            finally { initializing = false }
        }
    }

    /** Each JNI call may wait for network I/O; IO dispatch permits polling alongside a send. */
    private suspend fun api(path: String, body: JSONObject? = null): JSONObject = withContext(Dispatchers.IO) {
        unwrap(NativeBridge.request(if (body == null) "GET" else "POST", path, body?.toString() ?: "null")) as? JSONObject ?: JSONObject()
    }
    private fun unwrap(raw: String): Any? {
        val response = JSONObject(raw)
        if (!response.optBoolean("ok")) throw IllegalStateException(response.optString("error", "internal error"))
        return response.opt("data")
    }

    private suspend fun readState() {
        val generation = privacyEpoch
        val requestedId = activeId
        val sequence = ++stateSequence
        val state = api("/api/state?_poll=1")
        if (sequence == stateSequence) acceptState(state, generation, requestedId)
    }
    private suspend fun acceptState(state: JSONObject, generation: Int, requestedId: String, afterSync: Boolean = false) {
        if (generation != privacyEpoch || !foreground || masked || requestedId != activeId ||
            state.optJSONObject("active")?.optString("id").orEmpty() != activeId) return
        val wasOpen = wallet.optBoolean("unlocked")
        if (afterSync) transportProblem = ""
        wallet = state
        state.optJSONObject("android_sync")?.let { syncStatus = it }
        stateReady = state.optBoolean("unlocked") && !state.isNull("balance") && !state.isNull("address")
        recoveryPending = prefs.getBoolean("recovery_${activeId}", false)
        if (wasOpen && !state.optBoolean("unlocked")) clearSensitive()
        verifiedAtMs = if (afterSync && stateReady && syncView.complete && state.optString("busy").isBlank())
            SystemClock.elapsedRealtime() else -1L
        if (afterSync && stateReady && state.optString("busy").isBlank()) {
            val key = "checked_height_${BuildConfig.WALLET_NETWORK}_$requestedId"
            val receipt = if (state.isNull("receipt_height")) null else state.optLong("receipt_height")
            ReceiptCheck.next(prefs.getLong(key, -1L), syncView, receipt)?.let { check ->
                prefs.edit { putLong(key, check.height) }
                if (check.received) {
                    if (notice.isBlank()) notice = "Payment received"
                    paymentFeedback(received = true)
                }
            }
        }
        if (state.optBoolean("unlocked") && route == "history") readHistory()
    }
    /** Storage-only first paint: an unreachable node must not hide create/unlock controls. */
    private suspend fun readLocalState() {
        val local = api("/api/wallets?snapshot=1&_poll=1")
        val rows = local.objects("wallets")
        if (prefs.getBoolean("creation_pending", false)) {
            val before = prefs.getStringSet("creation_before", emptySet()).orEmpty()
            val editor = prefs.edit().remove("creation_pending").remove("creation_before")
            rows.map { it.optString("id") }.filter { it.isNotBlank() && it !in before }
                .forEach { editor.putBoolean("recovery_$it", true) }
            // A failed create with no new wallet clears the sentinel without changing any existing wallet.
            check(editor.commit()) { "could not save recovery confirmation" }
        }
        val selected = rows.firstOrNull { it.optString("id") == local.optString("active") }
        // Rebuild from local data. Do not inherit a tip or spend authorization
        // across a lock or wallet switch. The cached balance is display-only.
        val state = JSONObject()
        transportProblem = ""
        stateReady = false
        if (selected?.optBoolean("unlocked") == true && !selected.optBoolean("balance_is_last_known")) {
            state.put("balance", selected.optJSONObject("balance"))
                .put("synced_height", selected.opt("synced"))
                .put("short", selected.opt("short"))
                .put("address", local.opt("address"))
                .put("settings", local.optJSONObject("settings"))
        }
        state.put("exists", rows.isNotEmpty()).put("wallet_count", rows.size)
            .put("wallet_names", JSONArray(rows)).put("active", selected ?: JSONObject())
            .put("unlocked", selected?.optBoolean("unlocked") ?: false)
            .put("lock_minutes", local.optInt("lock_minutes", 15)).put("network", BuildConfig.WALLET_NETWORK)
        wallet = state
        recoveryPending = prefs.getBoolean("recovery_$activeId", false)
    }
    private suspend fun checkSession() {
        val epoch = privacyEpoch
        val id = activeId
        try {
            val local = api("/api/wallets?_poll=1")
            if (!biometricContextMatches(id, epoch) || masked) return
            if (local.optString("active") != id || local.objects("wallets").none {
                    it.optString("id") == id && it.optBoolean("unlocked")
                }) {
                clearSensitive()
                stateReady = false
                wallet = JSONObject().put("exists", true).put("wallet_names", local.optJSONArray("wallets"))
                    .put("active", local.objects("wallets").firstOrNull { it.optString("id") == local.optString("active") })
                route = "home"
            } else if (operation == "Sending your payment") {
                val status = api("/api/send-progress?_poll=1")
                if (biometricContextMatches(id, epoch) && unlocked && operation == "Sending your payment")
                    wallet = JSONObject(wallet.toString()).put("progress", status.opt("progress"))
            }
        } catch (_: Exception) {
            if (biometricContextMatches(id, epoch) && unlocked) lockAll(false)
        }
    }
    fun sync() {
        if (!started || ticking || !foreground || !unlocked || !syncBackoff.allowed(SystemClock.elapsedRealtime())) return
        ticking = true
        viewModelScope.launch {
            val epoch = privacyEpoch
            val id = activeId
            val startedAt = SystemClock.elapsedRealtime()
            var more = false
            try {
                val outcome = withContext(Dispatchers.IO) { unwrap(NativeBridge.tick()) as? JSONObject }
                if (!biometricContextMatches(id, epoch) || !unlocked) return@launch
                val state = outcome?.optJSONObject("state")
                if (state == null) {
                    checkSession()
                    return@launch
                }
                stateSequence++
                acceptState(state, epoch, id, afterSync = true)
                syncBackoff.observe(syncView.problem, SystemClock.elapsedRealtime())
                more = outcome.optBoolean("catch_up")
            } catch (e: Exception) {
                val problem = e.message ?: "offline"
                syncBackoff.observe(problem, SystemClock.elapsedRealtime())
                if (biometricContextMatches(id, epoch) && unlocked) {
                    transportProblem = problem
                    stateReady = false
                }
            } finally { ticking = false }
            if (more) {
                delay(syncBackoff.paceCatchUp(startedAt, SystemClock.elapsedRealtime()))
                if (epoch == privacyEpoch && !busy && foreground && unlocked) sync()
            }
        }
    }

    private fun work(label: String, lockAfter: Boolean = true, block: suspend () -> Unit) {
        if (busy) return
        operation = label; error = ""; notice = ""
        viewModelScope.launch {
            try { block() } catch (e: Exception) { error = e.message ?: "internal error" }
            finally {
                operation = ""
                if (!foreground && lockAfter) { masked = true; clearSensitive(); deferredLock = true }
                if (deferredLock && lockAfter) { deferredLock = false; lockAll(false) }
            }
        }
    }

    fun foreground() {
        foreground = true
        externalActivity = false
        if (started) sync()
        WalletSounds.play(getApplication(), soundSession.opened(), soundsEnabled)
    }
    fun background(changingConfiguration: Boolean = false) {
        unlockEntry.onStop(unlocked, changingConfiguration, externalActivity)
        val tone = soundSession.closed(changingConfiguration, externalActivity)
        maskAndLock()
        WalletSounds.play(getApplication(), tone, soundsEnabled)
    }
    private fun maskAndLock() {
        foreground = false
        masked = true
        clearSensitive()
        if (busy) { deferredLock = true; return }
        if (!exists) { masked = false; return }
        lockAll(false)
    }
    private fun closePaymentForm() {
        paymentAuthorizations.cancel()
        scan = null
        paymentForm = PaymentForm()
    }
    private fun clearSensitive() {
        balancePreview = null
        verifiedAtMs = -1L
        biometricReminder = null
        closePaymentForm()
        offerId = null
        syncStatus = JSONObject()
        mnemonic = null; transaction = null; error = ""; notice = ""; privacyEpoch++
        historySequence++; history = JSONObject(); historyKind = "all"; historyOffset = 0; historyQuery = ""
    }
    /** Never display a prior wallet's balance, history, review or recovery phrase after selection. */
    private suspend fun selectWallet(id: String) {
        clearSensitive(); stateReady = false
        api("/api/wallets/use", json("id" to id))
        readLocalState(); masked = !foreground; route = "home"
    }
    fun dismissWords() { mnemonic = null; mnemonicNew = false }
    fun lock() = lockAll(true)
    private fun lockAll(manual: Boolean) {
        if (manual || foreground && unlocked) unlockEntry.take()
        val playLock = manual && foreground && unlocked
        masked = true; clearSensitive()
        val epoch = privacyEpoch
        if (!started) return
        if (busy) { deferredLock = true; return }
        work("Locking…", lockAfter = false) {
            api("/api/wallets/lock-all", JSONObject())
            readLocalState()
            masked = false
            route = "home"
            if (playLock && foreground && epoch == privacyEpoch && !unlocked) playSound(WalletTone.LOCK)
        }
    }
    fun unlock(password: String) = work("Unlocking…") {
        val id = activeId
        val epoch = privacyEpoch
        api("/api/unlock", json("password" to password))
        readLocalState(); masked = false; sync()
        if (biometricContextMatches(id, epoch) && unlocked) {
            playSound(WalletTone.UNLOCK)
            suggestBiometrics(id, epoch)
        }
    }
    private fun suggestBiometrics(id: String, epoch: Int) {
        if (route != "home" || recoveryPending || review != null || scan != null || mnemonic != null) return
        val now = System.currentTimeMillis()
        val key = "biometric_reminder_$id"
        if (!BiometricReminder.due(id, now, prefs.getLong(key, 0L), prefs.getLong("biometric_last_card", 0L))) return
        val app = getApplication<Application>()
        val vault = BiometricVault(app)
        val secure = runCatching { app.getSystemService(KeyguardManager::class.java)?.isDeviceSecure == true }.getOrDefault(false)
        if (!BiometricReminder.eligible(secure, vault.available(), vault.enabled(id))) return
        prefs.edit { putLong(key, now); putLong("biometric_last_card", now) }
        biometricReminder = BiometricReminder(id, epoch)
    }
    internal fun answerReminder(card: BiometricReminder, choice: BiometricReminder.Choice) {
        if (biometricReminder !== card || !biometricContextMatches(card.walletId, card.epoch) ||
            !unlocked || busy || route != "home" || recoveryPending || scan != null || review != null) return
        biometricReminder = null
        when (choice) {
            BiometricReminder.Choice.SET_UP -> navigate("biometric")
            BiometricReminder.Choice.LATER -> Unit
            BiometricReminder.Choice.NEVER -> disableBiometricReminders()
        }
    }
    internal fun disableBiometricReminders() {
        biometricReminder = null
        prefs.edit { putLong("biometric_reminder_$activeId", BiometricReminder.NEVER) }
    }
    fun biometricContextMatches(id: String, epoch: Int) = foreground && activeId == id && privacyEpoch == epoch
    fun takeUnlockEntry(id: String, epoch: Int): Boolean =
        id.isNotBlank() && !masked && !busy && !unlocked && biometricContextMatches(id, epoch) && unlockEntry.take()

    fun unlockBiometric(id: String, epoch: Int, password: String) {
        if (!biometricContextMatches(id, epoch)) return
        work("Unlocking…") {
            try {
                api("/api/wallets/unlock", json("id" to id, "password" to password))
                if (!biometricContextMatches(id, epoch)) return@work
                readLocalState()
                if (!biometricContextMatches(id, epoch)) return@work
                masked = false
                sync()
                if (unlocked) playSound(WalletTone.UNLOCK)
            } catch (e: Exception) {
                BiometricVault(getApplication()).remove(id)
                throw e
            }
        }
    }
    fun confirmBiometric(id: String, epoch: Int, password: String, confirmed: () -> Unit) {
        if (!biometricContextMatches(id, epoch)) return
        work("Checking…") {
            api("/api/wallets/unlock", json("id" to id, "password" to password))
            if (biometricContextMatches(id, epoch)) confirmed()
        }
    }
    fun create(name: String, password: String, words: String = "", birthday: Long = 0, owner: String = "", setupBiometrics: Boolean = false) = work(if (words.isBlank()) "Creating wallet…" else "Restoring…") {
        if (words.isBlank()) {
            // Save before the native mutation: process death must not skip the recovery reminder.
            check(prefs.edit().putBoolean("creation_pending", true)
                .putStringSet("creation_before", wallet.objects("wallet_names").map { it.optString("id") }.toSet()).commit()) { "could not save recovery confirmation" }
        }
        val result = try {
            api("/api/wallets/add", json("name" to name, "password" to password, "mnemonic" to words, "birthday" to birthday, "owner_password" to owner))
        } catch (e: Exception) {
            // A reply may be lost after persistence. Reconcile by wallet id; never retry creation.
            try { readLocalState() } catch (_: Exception) { /* Keep the sentinel for the next startup. */ }
            throw e
        }
        val id = result.getString("id")
        check(prefs.edit().putBoolean("recovery_$id", words.isBlank()).putBoolean("biometric_setup_$id", setupBiometrics)
            .putLong("biometric_reminder_$id", System.currentTimeMillis())
            .remove("creation_pending").remove("creation_before").commit()) { "could not save recovery confirmation" }
        selectWallet(id)
        if (result.has("mnemonic")) { mnemonic = result.getString("mnemonic"); mnemonicNew = true }
        else if (setupBiometrics) route = "biometric"
        sync()
    }
    fun importWallet(name: String, password: String, backupPassword: String, owner: String = "", setupBiometrics: Boolean = false) {
        val encrypted = importData ?: return
        work("Importing…") {
            val result = api("/api/wallets/import", json("name" to name, "password" to password, "backup_password" to backupPassword, "owner_password" to owner, "data" to encrypted))
            val id = result.getString("id")
            prefs.edit().putBoolean("biometric_setup_$id", setupBiometrics)
                .putLong("biometric_reminder_$id", System.currentTimeMillis()).apply()
            importData = null; selectWallet(id); if (setupBiometrics) route = "biometric"; sync()
        }
    }
    fun verifyWords() {
        prefs.edit().putBoolean("recovery_$activeId", false).apply()
        recoveryPending = false; dismissWords()
        notice = "Your recovery phrase is written down correctly."
        if (prefs.getBoolean("biometric_setup_$activeId", false)) route = "biometric"
    }
    fun finishBiometricSetup() {
        val key = "biometric_reminder_$activeId"
        prefs.edit {
            remove("biometric_setup_$activeId")
            if (prefs.getLong(key, 0L) != BiometricReminder.NEVER) putLong(key, System.currentTimeMillis())
        }
        route = "home"
    }
    fun reveal(password: String) = work("Opening the wallet…") {
        val result = api("/api/wallets/reveal", json("id" to activeId, "password" to password))
        mnemonic = result.getString("mnemonic"); mnemonicNew = recoveryPending
        viewModelScope.launch { delay(60_000); dismissWords() }
    }
    fun export(password: String, newPassword: String) = work("Re-encrypting…") {
        val result = api("/api/wallets/export", json("id" to activeId, "password" to password, "backup_password" to newPassword))
        backup = BackupDocument(result.getString("name"), result.getString("data"))
    }
    fun changePassword(old: String, new: String) = work("Re-encrypting…") {
        api("/api/wallets/password", json("id" to activeId, "old" to old, "new" to new))
        BiometricVault(getApplication()).remove(activeId)
        notice = "Password changed"; privacyEpoch++
    }
    fun setAutoLock(minutes: Int, password: String) = work("Saving…") {
        api("/api/auto-lock", json("minutes" to minutes, "password" to password)); readState()
    }
    fun switchWallet(id: String) = work("Opening the wallet…") {
        selectWallet(id); sync()
    }
    fun rename(name: String) = work("Saving…") {
        api("/api/wallets/rename", json("id" to activeId, "name" to name)); readState()
    }
    fun setNodes(nodes: List<String>, password: String) = work("Saving…") {
        api("/api/settings", json("mode" to "light", "nodes" to JSONArray(nodes), "password" to password))
        readState(); sync()
    }
    fun publish() = work("Publishing…") {
        api("/api/publish", JSONObject()); notice = "Published"; readState()
    }
    fun goBack() {
        if (busy) return
        if (scan != null) { scan = null; return }
        if (review != null) { cancelReview(); return }
        balancePreview = null
        if (route == "offer") offerId = null
        if (route == "send") closePaymentForm()
        when (route) {
            "biometric" -> finishBiometricSetup()
            "reveal", "backup", "password", "autolock" -> route = "security"
            "verify-proof" -> navigate("history")
            "guide" -> route = "settings"
            else -> route = "home"
        }
    }
    fun navigate(screen: String) {
        if (busy) return
        balancePreview = null
        if (screen != "home") biometricReminder = null
        if (route == "offer" || screen == "offer") offerId = null
        if (route == "send" || screen == "send") closePaymentForm()
        route = screen
        if (screen == "history") loadHistory()
    }
    internal fun startScan() {
        if (!foreground || !unlocked || busy || route != "send" || review != null || scan != null) return
        scan = AddressScan(activeId, privacyEpoch, paymentForm.fields)
    }
    private fun canReadOffer() = foreground && unlocked && !busy && route == "offer" &&
        review == null && scan == null && mayReviewOffer()
    internal fun startOfferScan() {
        if (!canReadOffer()) return
        offerId = null
        scan = AddressScan(activeId, privacyEpoch, paymentForm.fields, ScanTarget.OFFER)
    }
    internal fun selectOffer(raw: String) {
        if (!canReadOffer()) return
        offerId = OfferReview.id(raw)
        if (offerId == null) error = "Invalid offer link"
    }
    /** A scan belongs to a single screen and unlocked session. Never parse a link as a payment. */
    internal fun finishScan(request: AddressScan, raw: String? = null, unavailable: Boolean = false) {
        if (scan !== request) return
        scan = null
        if (request.target == ScanTarget.BALANCE) {
            if (route != request.target.route || !biometricContextMatches(request.walletId, request.epoch)) return
            if (unavailable) error = "Camera unavailable. Paste the request."
            else if (raw != null) reviewBalanceRequest(raw)
            return
        }
        if (request.target == ScanTarget.OFFER) {
            if (!canReadOffer() || activeId != request.walletId || privacyEpoch != request.epoch) return
            if (unavailable) error = "Camera unavailable. Paste the offer link."
            else if (raw != null) selectOffer(raw)
            return
        }
        if (!foreground || !unlocked || busy || route != "send" || review != null ||
            activeId != request.walletId || privacyEpoch != request.epoch || paymentForm.fields !== request.source) return
        if (unavailable) error = "Camera unavailable. Check camera permission or paste the address."
        else if (raw != null && !paymentForm.applyScan(request.source, raw)) error = "Not a valid address"
    }
    internal fun canPreviewBalance(): Boolean = BuildConfig.WALLET_NETWORK == "mainnet" &&
        wallet.optString("network") == "mainnet" && activeId.isNotBlank() && unlocked &&
        !recoveryPending && !balanceHidden && review == null && mnemonic == null

    private fun balanceForPreview(): Long? {
        if (!foreground || !canPreviewBalance() || route != "balance-view" || scan != null || verifiedAtMs < 0) return null
        return BalancePreview.available(BuildConfig.WALLET_NETWORK, stateReady && syncView.complete,
            balanceHidden, SystemClock.elapsedRealtime() - verifiedAtMs,
            wallet.optJSONObject("balance")?.opt("spendable"), wallet.opt("reserved"))
    }
    internal fun startBalanceScan() {
        if (!foreground || !canPreviewBalance() || busy || scan != null || route != "balance-view") return
        balancePreview = null
        scan = AddressScan(activeId, privacyEpoch, paymentForm.fields, ScanTarget.BALANCE)
    }
    internal fun reviewBalanceRequest(raw: String) {
        if (busy || !foreground || !canPreviewBalance() || route != "balance-view" || scan != null) return
        balancePreview = null
        val request = BalanceRequest.parse(raw, System.currentTimeMillis() / 1000)
        val atoms = balanceForPreview()
        when {
            request == null -> error = "Invalid or expired balance request."
            atoms == null -> error = "Wait for a verified balance and try again."
            else -> balancePreview = BalancePreview(request, activeId, privacyEpoch, atoms)
        }
    }
    internal fun previewCurrent(card: BalancePreview): Boolean =
        balancePreview === card && card.matches(activeId, privacyEpoch, balanceForPreview(), System.currentTimeMillis() / 1000)

    internal fun dismissPreview(card: BalancePreview) {
        if (balancePreview === card) balancePreview = null
    }
    internal fun approveBalance(card: BalancePreview, matched: Boolean) {
        if (!matched || busy || balancePreview !== card) return
        work("Checking…") {
            try {
                check(previewCurrent(card))
                val reply = withContext(Dispatchers.Default) {
                    card.request.encrypt(card.atoms, System.currentTimeMillis() / 1000)
                }
                if (balancePreview !== card) return@work
                // Local registry only. No refresh, network submission, idle extension or clipboard reads.
                val local = api("/api/wallets?_poll=1")
                val row = local.objects("wallets").singleOrNull { it.optString("id") == card.owner }
                check(row != null && local.optString("active") == card.owner && row.optBoolean("unlocked") &&
                    row.optLong("locks_in") > 0 && !row.optBoolean("balance_is_last_known", true) &&
                    row.optLong("synced", -1L) == syncView.verified &&
                    row.optJSONObject("balance")?.opt("spendable") == wallet.optJSONObject("balance")?.opt("spendable") &&
                    previewCurrent(card))
                val clipboard = getApplication<Application>().getSystemService(android.content.ClipboardManager::class.java)
                checkNotNull(clipboard).setPrimaryClip(proofClip("GNRB1", reply))
                notice = "Encrypted reply copied. Paste it only into the same tab."
            } catch (e: kotlinx.coroutines.CancellationException) {
                throw e
            } catch (_: Exception) {
                if (balancePreview === card) error = "No reply copied. Check the balance and scan a new request."
            } finally { dismissPreview(card) }
        }
    }
    private suspend fun readHistory() {
        val sequence = ++historySequence
        val generation = privacyEpoch
        val requestedId = activeId
        try {
            val result = api("/api/history?offset=$historyOffset&limit=20&kind=$historyKind&q=${encode(historyQuery)}&_poll=1")
            if (sequence == historySequence && generation == privacyEpoch && requestedId == activeId && unlocked) history = result
        } catch (e: Exception) {
            if (sequence == historySequence && generation == privacyEpoch && requestedId == activeId) throw e
        }
    }
    fun loadHistory(kind: String = historyKind, offset: Int = historyOffset, query: String = historyQuery) {
        historyKind = kind; historyOffset = offset.coerceAtLeast(0); historyQuery = query
        viewModelScope.launch { try { readHistory() } catch (e: Exception) { error = e.message ?: "internal error" } }
    }
    /** Keep proof text in its requesting screen only. A device lock, wallet change or
     * cancelled dialog must discard a delayed response before any system sharing. */
    suspend fun paymentProof(item: JSONObject): String {
        val owner = activeId
        val epoch = privacyEpoch
        check(unlocked && foreground && transaction === item && item.hasPaymentProof()) { "wallet locked" }
        val response = api("/api/proof", json("expected_wallet_id" to owner, "txid" to item.getString("txid")))
        check(biometricContextMatches(owner, epoch) && unlocked && transaction === item) { "wallet locked" }
        return response.getString("proof").also { require(it.isNotBlank() && it.length <= 4000) }
    }

    suspend fun verifyProof(code: String): JSONObject {
        val owner = activeId
        val epoch = privacyEpoch
        check(unlocked && foreground && route == "verify-proof") { "wallet locked" }
        require(code.isNotBlank() && code.toByteArray().size <= 4000) { "this is not a payment proof" }
        val report = api("/api/verify-proof", json("expected_wallet_id" to owner, "proof" to code))
        check(biometricContextMatches(owner, epoch) && unlocked && route == "verify-proof") { "wallet locked" }
        return report
    }
    internal suspend fun sendFees(): PaymentFees {
        val fees = api("/api/fees")
        return PaymentFees(fees.getLong("min"), fees.getLong("max"), fees.getLong("economy"),
            fees.getLong("normal"), fees.getLong("fast"))
    }
    private fun availableForPayment() = PaymentLimits.available(
        wallet.getJSONObject("balance").getLong("spendable"), wallet.getLong("reserved")
    )
    private suspend fun currentSender(owner: String, epoch: Int): Boolean {
        val local = api("/api/wallets?_poll=1")
        return local.optString("active") == owner && biometricContextMatches(owner, epoch) &&
            route == "send" && unlocked && stateReady && !recoveryPending
    }
    internal suspend fun maximumPayment(fee: Long): String {
        val owner = activeId
        val generation = privacyEpoch
        check(currentSender(owner, generation)) { "wallet locked" }
        check(syncView.readyToSpend) { "Balance and history may be incomplete until verification finishes." }
        val nativeMax = api("/api/send-plan?max=1&fee=$fee").getLong("max")
        val available = availableForPayment()
        val units = PaymentLimits.maximum(nativeMax, available, fee) { candidate ->
            val plan = api("/api/send-plan?amount=${WalletFormat.amount(candidate)}&fee=$fee")
            val merges = plan.getInt("merges")
            val total = plan.getLong("total_fee")
            check(merges >= 0 && total == Math.multiplyExact(fee, merges.toLong() + 1)) { "invalid fee" }
            total
        }
        check(currentSender(owner, generation)) { "wallet locked" }
        check(syncView.readyToSpend && available == availableForPayment()) { "Network fees changed. Review the payment again." }
        check(units > 0) { "Nothing to send: what is spendable does not cover the network fee" }
        return WalletFormat.amount(units)
    }
    internal fun reviewPayment(fields: PaymentForm.Fields, maximum: String?, fee: Long) {
        if (!foreground || !unlocked || !stateReady || recoveryPending || busy || route != "send" ||
            review != null || scan != null || paymentForm.fields !== fields) return
        val to = fields.recipient
        val amount = if (fields.maxMode) maximum.orEmpty() else fields.amount
        val memo = fields.memo
        if (!syncView.readyToSpend) { error = "Balance and history may be incomplete until verification finishes."; sync(); return }
        val owner = activeId; val generation = privacyEpoch
        val canonical = WalletFormat.canonicalAmount(amount, translations.locale)
        val units = canonical?.let(WalletFormat::parseAmount)
        if (canonical == null || units == null) { error = "Enter the amount to send"; return }
        if (to.isBlank()) { error = "Enter the recipient's address"; return }
        if (fee <= 0 || !PaymentLimits.validMemo(memo)) return
        work("Checking…") {
            val address = to.trim()
            val recipient = api("/api/resolve?to=${encode(address)}")
            val flat = address.replace(Regex("\\s+"), "").lowercase()
            val short = recipient.getString("short")
            if (flat.contains("s1") && flat.length < 120 && !flat.equals(short, true)) error("This is not the address you typed. Do not send: check the recipient's address again.")
            val plan = api("/api/send-plan?amount=${encode(canonical)}&fee=$fee")
            val totalFee = plan.getLong("total_fee")
            if (!currentSender(owner, generation)) return@work
            if (!PaymentLimits.covers(availableForPayment(), units, totalFee)) error("insufficient funds")
            val candidate = PaymentReview(owner, generation, address, short, canonical, units, memo, fee, totalFee, plan.getInt("merges"))
            if (!candidate.matchesPlan(totalFee, candidate.merges)) error("invalid fee")
            paymentAuthorizations.cancel()
            paymentForm.showReview(fields, candidate)
        }
    }
    fun cancelReview() { paymentAuthorizations.cancel(); paymentForm.cancelReview() }
    private fun paymentContextMatches(approved: PaymentReview) =
        PaymentAuthorizationGate.matchesSession(approved, activeId, privacyEpoch, foreground, unlocked) && !recoveryPending
    fun beginBiometricPayment(approved: PaymentReview): PaymentAuthorization? {
        if (busy || review !== approved || !paymentContextMatches(approved)) return null
        return paymentAuthorizations.issue(approved, SystemClock.elapsedRealtime())
    }
    fun cancelBiometricPayment(authorization: PaymentAuthorization) { paymentAuthorizations.cancel(authorization) }
    fun biometricPaymentValid(authorization: PaymentAuthorization) =
        !busy && review === authorization.review && paymentContextMatches(authorization.review) &&
            paymentAuthorizations.isCurrent(authorization, SystemClock.elapsedRealtime())
    fun sendBiometric(authorization: PaymentAuthorization, password: String) {
        if (busy) { paymentAuthorizations.cancel(authorization); return }
        val approved = paymentAuthorizations.consume(authorization, review, activeId, privacyEpoch, foreground, unlocked, SystemClock.elapsedRealtime()) ?: return
        if (!paymentContextMatches(approved)) return
        submitPayment(approved, password)
    }
    fun send(approved: PaymentReview, password: String) {
        if (busy || review !== approved || !paymentContextMatches(approved)) return
        paymentAuthorizations.cancel()
        submitPayment(approved, password)
    }
    private fun submitPayment(approved: PaymentReview, password: String) {
        if (!paymentForm.begin(approved)) return
        work("Sending your payment") {
            try { finishPayment(approved, password) }
            finally { paymentForm.failed(approved) }
        }
    }
    private suspend fun finishPayment(approved: PaymentReview, password: String) {
        fun current() = paymentContextMatches(approved) && paymentForm.submitting(approved) && route == "send"
        if (!current()) return
        // The wallet can receive funds or consume notes while the user reviews the payment.
        val plan = api("/api/send-plan?amount=${encode(approved.amount)}&fee=${approved.fee}")
        if (!current()) return
        if (!approved.matchesPlan(plan.getLong("total_fee"), plan.getInt("merges"))) {
            error("Network fees changed. Review the payment again.")
        }
        if (!syncView.readyToSpend) error("Balance and history may be incomplete until verification finishes.")
        val local = api("/api/wallets?_poll=1")
        if (!current() || local.optString("active") != approved.walletId) return
        if (!stateReady || !PaymentLimits.covers(availableForPayment(), approved.units, approved.totalFee)) error("insufficient funds")
        // No retry: an error can arrive after the network accepted a transaction.
        val result = try {
            api("/api/send", json("expected_wallet_id" to approved.walletId, "to" to approved.recipient,
                "amount" to approved.amount, "memo" to approved.memo, "fee" to WalletFormat.amount(approved.fee),
                "max_fee" to approved.fee.toString(), "password" to password))
        } catch (_: org.json.JSONException) {
            error(PaymentForm.CHECK_HISTORY)
        }
        // An accepted but still pending payment also belongs in history. Never offer to send it again.
        if (!current()) return
        val pending = if (result.isNull("unconfirmed")) null else result.opt("unconfirmed")
        if (!paymentForm.accepted(approved, result.opt("txid"), pending, result.has("unconfirmed"))) return
        closePaymentForm()
        privacyEpoch++
        route = "history"
        notice = if (pending is String) t("Payment pending") + ": " + translations.error(pending) else "Payment sent"
        // Optional feedback or a failed refresh must never make an accepted payment look failed.
        if (pending == null) runCatching { paymentFeedback(received = false) }
        stateReady = false
        try { readState() } catch (_: Exception) { sync() }
    }
    fun chooseLanguage(code: String) {
        if (code !in Translations.languages) return
        language = code; translations = Translations(getApplication(), code)
        prefs.edit().putString("language", code).apply()
    }
    fun chooseTheme(value: String) { theme = value; prefs.edit().putString("theme", value).apply() }
    private fun playSound(tone: WalletTone) {
        if (foreground) WalletSounds.play(getApplication(), tone, soundsEnabled)
    }
    fun previewSound() = playSound(WalletTone.RECEIVED)
    private fun paymentFeedback(received: Boolean) {
        if (unlocked) playSound(if (received) WalletTone.RECEIVED else WalletTone.SENT)
        if (paymentAlerts) PaymentAlerts.post(getApplication(), received, t("Payment notifications"),
            t(if (received) "Payment received" else "Payment sent"))
    }
    fun updateAlertAvailability() { alertsAvailable = PaymentAlerts.available(getApplication()) }
    fun changePaymentAlerts(enabled: Boolean) {
        paymentAlerts = enabled
        prefs.edit { putBoolean("payment_alerts", enabled) }
        updateAlertAvailability()
        if (!enabled) PaymentAlerts.clear(getApplication())
    }
    fun changeSounds(enabled: Boolean) {
        soundsEnabled = enabled
        prefs.edit().putBoolean("startup_sound", enabled).apply()
        if (enabled) previewSound() else WalletSounds.stop()
    }
    fun toggleBalance() { balanceHidden = !balanceHidden; prefs.edit().putBoolean("hide_balance", balanceHidden).apply() }

    fun changeAutomaticUpdates(enabled: Boolean) { automaticUpdates = enabled; prefs.edit().putBoolean("automatic_updates", enabled).apply() }
    fun checkUpdates(quiet: Boolean = false) {
        if (updateBusy || quiet && !automaticUpdates) return
        updateBusy = true; updateStatus = "Checking…"
        if (quiet) prefs.edit().putLong("auto_update_attempt", System.currentTimeMillis()).apply()
        viewModelScope.launch {
            try {
                val update = withContext(Dispatchers.IO) { updater.check() }
                availableUpdate = update
                if (update == null) updateStatus = "No update available"
                else if (automaticUpdates) {
                    updateStatus = "Downloading update…"
                    downloadedUpdate = withContext(Dispatchers.IO) { updater.download(update) }
                    updateStatus = "Update ready to install"
                    if (foreground && !masked) notice = "Update ready to install"
                } else updateStatus = t("Genoryn Krypton {version} is available", "version" to update.version)
            } catch (e: Exception) {
                updateStatus = e.message ?: "internal error"
                if (!quiet) error = updateStatus
            } finally { updateBusy = false }
        }
    }
    fun downloadUpdate() {
        val update = availableUpdate ?: return
        if (updateBusy) return
        updateBusy = true; updateStatus = "Downloading update…"
        viewModelScope.launch {
            try {
                downloadedUpdate = withContext(Dispatchers.IO) { updater.download(update) }
                updateStatus = "Update ready to install"
                if (foreground && !masked) notice = "Update ready to install"
            } catch (e: Exception) { updateStatus = e.message ?: "internal error"; error = updateStatus }
            finally { updateBusy = false }
        }
    }
    fun installUpdate(activity: MainActivity) {
        val file = downloadedUpdate ?: return
        work("Install update") { updater.install(activity, file) }
    }

    fun readImport(uri: Uri) = work("Importing…") {
        val data = withContext(Dispatchers.IO) {
            getApplication<Application>().contentResolver.openInputStream(uri)?.use { stream ->
                val buffer = ByteArray(8192)
                val output = java.io.ByteArrayOutputStream()
                while (true) { val n = stream.read(buffer); if (n == -1) break; if (output.size() + n > 64 * 1024 * 1024) error("This is not a Genoryn Krypton wallet file"); output.write(buffer, 0, n) }
                output.toString(StandardCharsets.UTF_8.name())
            } ?: error("Choose the backup file")
        }
        importData = data
    }
    fun writeBackup(uri: Uri, document: BackupDocument) = work("Saving…") {
        withContext(Dispatchers.IO) {
            getApplication<Application>().contentResolver.openOutputStream(uri, "wt")?.use { it.write(document.data.toByteArray(StandardCharsets.UTF_8)) }
                ?: error("could not save backup")
        }
        notice = t("Backup saved: {file}", "file" to document.name)
        backup = null
    }

    companion object {
        private val shutdown = Executors.newSingleThreadExecutor { task -> Thread(task, "genoryn-shutdown").apply { isDaemon = true } }
        fun json(vararg values: Pair<String, Any>): JSONObject = JSONObject().apply { values.forEach { (key, value) -> put(key, value) } }
        fun encode(value: String): String = URLEncoder.encode(value, StandardCharsets.UTF_8.name())
    }
    override fun onCleared() {
        clearSensitive()
        if (started) shutdown.execute { try { NativeBridge.close() } catch (_: Exception) {} catch (_: LinkageError) {} }
        super.onCleared()
    }
}

fun JSONObject.objects(name: String): List<JSONObject> = optJSONArray(name)?.let { rows -> (0 until rows.length()).mapNotNull(rows::optJSONObject) } ?: emptyList()
