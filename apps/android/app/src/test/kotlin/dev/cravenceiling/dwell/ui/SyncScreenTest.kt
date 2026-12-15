package dev.cravenceiling.dwell.ui

import android.app.Application
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.text.AnnotatedString
import dev.cravenceiling.dwell.SyncState
import dev.cravenceiling.dwell.SyncHistory
import dev.cravenceiling.dwell.SyncResult
import dev.cravenceiling.dwell.SyncLog
import uniffi.dwell_core.PeerInfo
import uniffi.dwell_core.Platform
import uniffi.dwell_core.SyncConfig
import uniffi.dwell_core.SyncReport
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(application = Application::class)
class SyncScreenTest {
    @get:Rule val compose = createComposeRule()

    private val isPassword = SemanticsMatcher.keyIsDefined(SemanticsProperties.Password)
    private fun shows(text: String) = SemanticsMatcher.expectValue(SemanticsProperties.EditableText, AnnotatedString(text))

    @Test
    fun aTypedSyncCodeIsMaskedForAccessibilityUntilRevealed() {
        compose.setContent { SyncScreen(SyncState(), SyncActions({}, {}, {}, {}, {})) }
        val field = compose.onNode(hasSetTextAction() and hasText("Sync code"))
        field.performTextInput("abcd-efgh")

        field.assert(isPassword and shows("•••••••••"))

        compose.onNodeWithContentDescription("Show sync code").performClick()
        field.assert(shows("abcd-efgh"))

        compose.onNodeWithContentDescription("Hide sync code").performClick()
        field.assert(isPassword and shows("•••••••••"))
    }

    @Test
    fun setupCreatesWithoutAUrl() {
        var created = false
        compose.setContent { SyncScreen(SyncState(), SyncActions({}, { created = true }, {}, {}, {})) }
        compose.onNodeWithText("Server address").assertDoesNotExist()
        compose.onNodeWithText("Relay address").assertDoesNotExist()
        compose.onNodeWithText("Create sync code").assertIsEnabled().performClick()
        assertEquals(true, created)
    }

    @Test
    fun pastedJoinLinkRequiresConfirmationWithoutAUrl() {
        var joined: String? = null
        compose.setContent { SyncScreen(SyncState(), SyncActions({}, {}, { joined = it }, {}, {})) }
        compose.onNode(hasSetTextAction() and hasText("Sync code"))
            .performTextInput("dwell://join?v=1&code=abcd-efgh")
        compose.onNodeWithText("Join", substring = false).performScrollTo().performClick()
        assertNull(joined)
        compose.onNodeWithText("Join these devices?").assertIsDisplayed()
        compose.onNodeWithText("Confirm join").performClick()
        assertEquals("abcd-efgh", joined)
    }

    @Test
    fun scannedJoinCanBeCancelledThenConfirmed() {
        var joined: String? = null
        compose.setContent {
            SyncScreen(SyncState(), SyncActions({}, {}, { joined = it }, {}, {}, scanCode = { onCode, _ ->
                onCode("dwell://join?v=1&code=qr-test-code")
            }))
        }
        compose.onNodeWithText("Scan QR code").performScrollTo().performClick()
        assertNull(joined)
        compose.onNodeWithText("Cancel").performClick()
        assertNull(joined)
        compose.onNodeWithText("Scan QR code").performScrollTo().performClick()
        compose.onNodeWithText("Confirm join").performClick()
        assertEquals("qr-test-code", joined)
    }

    @Test
    fun configuredLayoutKeepsLanRelayAndPeerFailuresSeparate() {
        var saved: String? = null
        val now = System.currentTimeMillis()
        val state = SyncState(
            config = SyncConfig(null, "test-code"),
            peers = listOf(PeerInfo("mac", "Desktop", Platform.MACOS, now, now - 120_000, true)),
            history = SyncHistory(lastGood = SyncResult(now, "Sent 2, received 3", "Synced with 1 nearby device", "Not configured", listOf("Peer is offline"))),
        )
        compose.setContent { SyncScreen(state, SyncActions({}, {}, {}, {}, {}, relay = { saved = it })) }
        compose.onNodeWithContentDescription("Copy sync code").assertIsDisplayed()
        compose.onNodeWithText("Desktop").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("Nearby, synced 2 min ago").assertIsDisplayed()
        compose.onNodeWithText("LAN: Synced with 1 nearby device").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("Relay: Not configured").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("Nearby device: Peer is offline").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("Relay address").assertDoesNotExist()
        compose.onNodeWithText("Relay server (optional)").performScrollTo().performClick()
        compose.onNodeWithText("Save relay").performScrollTo().performClick()
        assertEquals("", saved)
    }

    @Test
    fun noNearbyDevicesIsAWaitingState() {
        compose.setContent { SyncScreen(SyncState(config = SyncConfig(null, "test-code")), SyncActions({}, {}, {}, {}, {})) }
        compose.onNodeWithText("No nearby devices").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("Keep Dwell open", substring = true).performScrollTo().assertIsDisplayed()
    }

    @Test
    fun lanSuccessAndRelayFailureShowAsACompletedSync() {
        val context = RuntimeEnvironment.getApplication()
        SyncLog.record(
            context,
            Result.success(SyncReport(2uL, 3uL, System.currentTimeMillis(), 0uL, 1uL, listOf("Peer is offline"), "network: connection refused")),
            relayConfigured = true,
        )
        compose.setContent {
            SyncScreen(
                SyncState(config = SyncConfig("https://sync.example.com", "test-code"), history = SyncLog.history(context)),
                SyncActions({}, {}, {}, {}, {}),
            )
        }
        compose.onNodeWithContentDescription("Succeeded").performScrollTo().assertIsDisplayed()
        compose.onNodeWithContentDescription("Failed").assertDoesNotExist()
        compose.onNodeWithText("LAN: Synced with 1 nearby device").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("Relay: Couldn't sync. Check the relay URL and server.").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("Nearby device: Peer is offline").performScrollTo().assertIsDisplayed()
    }

    @Test
    fun coreErrorIsShownPlainly() {
        compose.setContent { SyncScreen(SyncState(error = "That isn't a valid sync code."), SyncActions({}, {}, {}, {}, {})) }
        compose.onNodeWithText("That isn't a valid sync code.").performScrollTo().assertIsDisplayed()
    }
}
