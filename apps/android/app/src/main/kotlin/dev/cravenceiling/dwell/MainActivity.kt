package dev.cravenceiling.dwell

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.provider.Settings
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import androidx.lifecycle.repeatOnLifecycle
import com.google.mlkit.vision.barcode.common.Barcode
import com.google.mlkit.vision.codescanner.GmsBarcodeScannerOptions
import com.google.mlkit.vision.codescanner.GmsBarcodeScanning
import dev.cravenceiling.dwell.ui.DashboardActions
import dev.cravenceiling.dwell.ui.DashboardScreen
import dev.cravenceiling.dwell.ui.HiddenSitesActions
import dev.cravenceiling.dwell.ui.HiddenSitesScreen
import dev.cravenceiling.dwell.ui.DwellTheme
import dev.cravenceiling.dwell.ui.SyncActions
import dev.cravenceiling.dwell.ui.SyncScreen
import kotlinx.coroutines.delay

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        // Demo mode shows made-up data for screenshots. Release builds ignore the extra.
        val demo = BuildConfig.DEBUG && intent.getBooleanExtra("demo", false)
        setContent {
            DwellTheme {
                var showSync by rememberSaveable { mutableStateOf(false) }
                var showHiddenSites by rememberSaveable { mutableStateOf(false) }
                if (showHiddenSites) {
                    BackHandler { showHiddenSites = false }
                    if (demo) {
                        HiddenSitesScreen(HiddenSitesState(), HiddenSitesActions({ showHiddenSites = false }, { _, _ -> }, {}))
                    } else {
                        val model: HiddenSitesViewModel = viewModel()
                        val state by model.state.collectAsStateWithLifecycle()
                        LifecycleResumeEffect(Unit) {
                            model.refresh()
                            onPauseOrDispose {}
                        }
                        HiddenSitesScreen(state, HiddenSitesActions({ showHiddenSites = false }, model::add, model::remove))
                    }
                } else if (showSync) {
                    BackHandler { showSync = false }
                    if (demo) DemoSync(back = { showSync = false }) else RealSync(back = { showSync = false })
                } else {
                    val model: DashboardViewModel = viewModel { DashboardViewModel(application, demo) }
                    val state by model.state.collectAsStateWithLifecycle()
                    LifecycleResumeEffect(Unit) {
                        model.refresh()
                        onPauseOrDispose {}
                    }
                    DashboardScreen(
                        state,
                        DashboardActions(
                            refresh = model::refresh,
                            selectRange = model::selectRange,
                            selectDevice = model::selectDevice,
                            openSync = { showSync = true },
                            openHiddenSites = { showHiddenSites = true },
                            grantUsageAccess = { openSettings(Intent(Settings.ACTION_USAGE_ACCESS_SETTINGS)) },
                            enableWebTracking = { openSettings(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS)) },
                            openAppInfo = { openSettings() },
                            dismissWebCard = model::dismissWebCard,
                        ),
                    )
                }
            }
        }
    }

    /** The real sync settings. They show the sync code, so screenshots and screen recordings are blocked. */
    @Composable
    private fun RealSync(back: () -> Unit) {
        DisposableEffect(Unit) {
            window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
            onDispose { window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE) }
        }
        val model: SyncViewModel = viewModel()
        val state by model.state.collectAsStateWithLifecycle()
        val lifecycle = LocalLifecycleOwner.current.lifecycle
        LaunchedEffect(lifecycle) {
            lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
                while (true) {
                    model.refreshPeers()
                    delay(3_000)
                }
            }
        }
        SyncScreen(
            state,
            SyncActions(
                back = back, create = model::create, join = model::join, syncNow = model::sync,
                turnOff = model::turnOff, relay = model::relay,
                checkCode = { application.dwellApp.dwell.checkSyncCode(it) },
                scanCode = { onCode, onError ->
                    val options = GmsBarcodeScannerOptions.Builder().setBarcodeFormats(Barcode.FORMAT_QR_CODE).build()
                    runCatching {
                        GmsBarcodeScanning.getClient(this, options).startScan()
                            .addOnSuccessListener { barcode ->
                                barcode.rawValue?.let(onCode) ?: onError("The QR code has no sync code.")
                            }
                            .addOnFailureListener { onError("Couldn't scan a code. Paste a sync code or try again.") }
                    }.onFailure { onError("Couldn't open the scanner. Paste a sync code or try again.") }
                },
            ),
        )
    }

    /** Made-up sync settings for screenshots. It never reads the real config, and its buttons do nothing. */
    @Composable
    private fun DemoSync(back: () -> Unit) {
        val state = remember { demoSyncState() }
        SyncScreen(state, SyncActions(back = back, create = {}, join = {}, syncNow = {}, turnOff = {}, checkCode = { it }))
    }

    /** Some devices ship without some settings screens, so this falls back to App info, then Settings. */
    private fun openSettings(vararg screens: Intent) {
        startFirst(
            *screens,
            Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", packageName, null)),
            Intent(Settings.ACTION_SETTINGS),
        )
    }
}

/** Opens the first of [intents] the device has a screen for. Returns false when it has none. */
fun Context.startFirst(vararg intents: Intent): Boolean = intents.any { intent ->
    try {
        startActivity(intent)
        true
    } catch (_: ActivityNotFoundException) {
        false
    }
}
