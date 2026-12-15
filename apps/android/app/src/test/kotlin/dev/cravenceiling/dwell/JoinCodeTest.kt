package dev.cravenceiling.dwell

import android.app.Application
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import uniffi.dwell_core.Dwell
import uniffi.dwell_core.DwellException
import uniffi.dwell_core.Platform
import uniffi.dwell_core.SyncConfig

@RunWith(RobolectricTestRunner::class)
@Config(application = Application::class)
class JoinCodeTest {
    @Test
    fun pastingACodeOrALinkJoinsWithoutARelay() {
        Dwell.open(":memory:", "Test phone", Platform.ANDROID).use { dwell ->
            val code = dwell.newSyncCode()
            for (input in listOf(" $code ", "dwell://join?v=1&code=$code")) {
                dwell.setSyncConfig(SyncConfig(null, joinCode(input)))
                assertEquals(code, dwell.syncConfig()?.syncCode)
                assertNull(dwell.syncConfig()?.serverUrl)
            }
        }
    }

    @Test
    fun theCoreValidatesPastedCodeContents() {
        Dwell.open(":memory:", "Test phone", Platform.ANDROID).use { dwell ->
            val error = assertThrows(DwellException.InvalidSyncCode::class.java) {
                dwell.setSyncConfig(SyncConfig(null, joinCode("dwell://join?v=1&code=not-a-code")))
            }
            assertEquals("That isn't a valid sync code.", describe(error))
            assertNull(dwell.syncConfig())
        }
    }

    @Test
    fun unrelatedAndUnsupportedLinksAreRejected() {
        for (link in listOf("https://example.com/?code=foo", "dwell://join?v=2&code=foo", "dwell://join?v=1", "dwell://join?v=1&v=1&code=foo", "dwell://join?v=1&code=a&code=b", "dwell://join/?v=1&code=foo", "dwell://join/other?v=1&code=foo", "dwell://join?v=1&code=foo#fragment", "dwell://join?code=foo")) {
            assertThrows(IllegalArgumentException::class.java) { joinCode(link) }
        }
    }
}
