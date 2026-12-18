package io.genoryn.wallet

import android.Manifest
import android.content.pm.PackageManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.DialogWindowProvider
import androidx.compose.ui.window.SecureFlagPolicy
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import com.google.zxing.BarcodeFormat
import com.journeyapps.barcodescanner.BarcodeView
import com.journeyapps.barcodescanner.CameraPreview
import com.journeyapps.barcodescanner.DefaultDecoderFactory

internal enum class ScanTarget(val route: String) { ADDRESS("send"), OFFER("offer"), BALANCE("balance-view") }
internal class AddressScan(val walletId: String, val epoch: Int, val source: PaymentForm.Fields, val target: ScanTarget = ScanTarget.ADDRESS)

// Keep the existing payment form in the same activity. A real onStop always
// locks the wallet, including while a camera or permission dialog is visible.
@Composable
internal fun AddressScanner(vm: WalletModel, request: AddressScan, activity: MainActivity) {
    fun canUseCamera() = activity.checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED
    var permitted by remember(request) { mutableStateOf(canUseCamera()) }
    val permission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted && canUseCamera()) permitted = true
        else vm.finishScan(request, unavailable = true)
    }
    if (!permitted) {
        LaunchedEffect(request) { permission.launch(Manifest.permission.CAMERA) }
        return
    }
    Dialog(onDismissRequest = { vm.finishScan(request) }, properties = DialogProperties(
        usePlatformDefaultWidth = false, securePolicy = SecureFlagPolicy.SecureOn
    )) {
        // A Compose dialog has its own window, independent of the activity's decor view.
        val window = (LocalView.current.parent as? DialogWindowProvider)?.window
        SideEffect { window?.decorView?.filterTouchesWhenObscured = true }
        Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
            BoxWithConstraints(Modifier.safeDrawingPadding().padding(18.dp), contentAlignment = Alignment.Center) {
                val side = minOf(maxWidth, maxHeight * 0.68f, 520.dp)
                Column(Modifier.widthIn(max = 520.dp).verticalScroll(rememberScrollState()),
                    horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(16.dp)) {
                    SectionTitle(vm.t("Scan QR code")) {
                        IconAction(vm.t("Close"), "close") { vm.finishScan(request) }
                    }
                    val camera = remember(request) {
                        BarcodeView(activity).apply {
                            setUseTextureView(true)
                            setMarginFraction(0.04)
                            decoderFactory = DefaultDecoderFactory(listOf(BarcodeFormat.QR_CODE))
                            addStateListener(object : CameraPreview.StateListener {
                                override fun previewSized() = Unit
                                override fun previewStarted() = Unit
                                override fun previewStopped() = Unit
                                override fun cameraClosed() = Unit
                                override fun cameraError(error: Exception) { vm.finishScan(request, unavailable = true) }
                            })
                        }
                    }
                    AndroidView(factory = { camera }, modifier = Modifier.size(side)
                        .clip(RoundedCornerShape(20.dp)).background(Color.Black))
                    DisposableEffect(camera, activity) {
                        val lifecycle = activity.lifecycle
                        fun stop() { camera.stopDecoding(); camera.pause() }
                        val observer = LifecycleEventObserver { _, event ->
                            when (event) {
                                Lifecycle.Event.ON_RESUME -> {
                                    if (vm.scan !== request) return@LifecycleEventObserver
                                    if (!canUseCamera()) {
                                        vm.finishScan(request, unavailable = true)
                                        return@LifecycleEventObserver
                                    }
                                    try {
                                        camera.decodeSingle { result ->
                                            if (lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED) &&
                                                result.barcodeFormat == BarcodeFormat.QR_CODE) {
                                                vm.finishScan(request, result.text)
                                            }
                                        }
                                        camera.resume()
                                    } catch (_: RuntimeException) {
                                        vm.finishScan(request, unavailable = true)
                                    }
                                }
                                Lifecycle.Event.ON_PAUSE -> stop()
                                else -> Unit
                            }
                        }
                        lifecycle.addObserver(observer)
                        onDispose { lifecycle.removeObserver(observer); stop() }
                    }
                    Text(vm.t(when (request.target) {
                        ScanTarget.OFFER -> "Offer link"
                        ScanTarget.BALANCE -> "Scan only your own exchange tab. Reject requests from other people."
                        ScanTarget.ADDRESS -> "A full address is long, so its code is fine. Let the code fill the camera's picture and hold still. If it does not scan, copy the address instead."
                    }),
                        style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
        }
    }
}
