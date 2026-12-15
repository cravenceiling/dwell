package dev.cravenceiling.dwell.ui

import android.app.Application
import android.graphics.Bitmap
import android.graphics.Canvas
import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollTo
import dev.cravenceiling.dwell.SyncLog
import dev.cravenceiling.dwell.demoSyncState
import java.io.File
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import uniffi.dwell_core.SyncReport

@RunWith(RobolectricTestRunner::class)
@Config(application = Application::class, qualifiers = "w360dp-h800dp-xxhdpi")
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class SyncScreenshotTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun demoShowsNearbyDevicesAndSeparateOutcomes() {
        compose.setContent {
            DwellTheme { SyncScreen(demoSyncState(), SyncActions({}, {}, {}, {}, {})) }
        }
        compose.onNodeWithText("MacBook Pro").assertIsDisplayed()
        compose.onNodeWithText("LAN: Synced with 1 nearby device").assertIsDisplayed()
        saveScreenshot("DWELL_SYNC_SCREENSHOT")
    }

    @Test
    fun lanSyncSurvivesAnUnreachableRelay() {
        val context = RuntimeEnvironment.getApplication()
        SyncLog.record(
            context,
            Result.success(SyncReport(12uL, 37uL, System.currentTimeMillis(), 0uL, 1uL, emptyList(), "network: connection refused")),
            relayConfigured = true,
        )
        compose.setContent {
            DwellTheme { SyncScreen(demoSyncState().copy(history = SyncLog.history(context)), SyncActions({}, {}, {}, {}, {})) }
        }
        compose.onNodeWithText("Relay: Couldn't sync. Check the relay URL and server.").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("LAN: Synced with 1 nearby device").assertIsDisplayed()
        saveScreenshot("DWELL_SYNC_RELAY_SCREENSHOT")
    }

    private fun saveScreenshot(variable: String) {
        System.getenv(variable)?.let { path ->
            compose.runOnUiThread {
                val view = compose.activity.window.decorView
                val bitmap = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
                view.draw(Canvas(bitmap))
                File(path).outputStream().use { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
            }
        }
    }
}
