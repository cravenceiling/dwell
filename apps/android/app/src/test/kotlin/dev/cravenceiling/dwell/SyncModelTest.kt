package dev.cravenceiling.dwell

import android.os.Looper
import java.time.Duration
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements
import org.robolectric.shadows.ShadowApplication
import uniffi.dwell_core.SyncConfig

@RunWith(RobolectricTestRunner::class)
@Config(application = DwellApp::class, shadows = [SyncModelTest.AppShadow::class])
class SyncModelTest {
    @Implements(value = DwellApp::class, isInAndroidSdk = false)
    class AppShadow : ShadowApplication() {
        // The model test does not run scheduled collection or process lifecycle callbacks.
        @Implementation fun onCreate() {}
    }

    private fun awaitIdle(model: SyncViewModel) {
        val deadline = System.nanoTime() + Duration.ofSeconds(5).toNanos()
        while (model.state.value.busy) {
            shadowOf(Looper.getMainLooper()).idle()
            check(System.nanoTime() < deadline) { "sync model stayed busy" }
            Thread.sleep(5)
        }
    }

    @Test
    fun relayClearSucceedsEvenWhenReadingPeersFails() {
        val app = RuntimeEnvironment.getApplication() as DwellApp
        app.dwell.setSyncConfig(SyncConfig("https://sync.example.com", VALID_CODE))
        val model = SyncViewModel(app) { error("device list unavailable") }
        awaitIdle(model)
        assertNull(model.state.value.error)
        model.relay("")
        awaitIdle(model)
        assertNull(model.state.value.error)
        assertNull(model.state.value.config?.serverUrl)
        assertNull(app.dwell.syncConfig()?.serverUrl)
        assertEquals(VALID_CODE, model.state.value.config?.syncCode)
    }
}
