package dev.cravenceiling.dwell.ui

import android.app.Application
import androidx.core.view.WindowInsetsControllerCompat
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import androidx.compose.runtime.mutableStateOf
import android.graphics.Bitmap
import android.graphics.Canvas
import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollTo
import dev.cravenceiling.dwell.checkCode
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
    fun darkSyncScreenUsesLightSystemBarIconsAndRestoresThemOnClose() {
        val visible = mutableStateOf(true)
        val controller = WindowInsetsControllerCompat(compose.activity.window, compose.activity.window.decorView)
        compose.runOnUiThread {
            controller.isAppearanceLightStatusBars = true
            controller.isAppearanceLightNavigationBars = true
        }
        compose.setContent {
            if (visible.value) SyncScreen(demoSyncState(), SyncActions({}, {}, {}, {}, {}, checkCode = ::checkCode))
        }
        compose.runOnIdle {
            assertFalse(controller.isAppearanceLightStatusBars)
            assertFalse(controller.isAppearanceLightNavigationBars)
            visible.value = false
        }
        compose.runOnIdle {
            assertTrue(controller.isAppearanceLightStatusBars)
            assertTrue(controller.isAppearanceLightNavigationBars)
        }
    }

    @Test
    fun demoShowsNearbyDevicesAndSeparateOutcomes() {
        compose.setContent {
            DwellTheme { SyncScreen(demoSyncState(), SyncActions({}, {}, {}, {}, {}, checkCode = ::checkCode)) }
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
            Result.success(SyncReport(12uL, 37uL, System.currentTimeMillis(), 0uL, 1uL, emptyList(), uniffi.dwell_core.DwellException.Network("connection refused"))),
            relayConfigured = true,
        )
        compose.setContent {
            DwellTheme { SyncScreen(demoSyncState().copy(history = SyncLog.history(context)), SyncActions({}, {}, {}, {}, {}, checkCode = ::checkCode)) }
        }
        compose.onNodeWithText("Relay: Couldn't reach the server. Check the address and your connection.").performScrollTo().assertIsDisplayed()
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
