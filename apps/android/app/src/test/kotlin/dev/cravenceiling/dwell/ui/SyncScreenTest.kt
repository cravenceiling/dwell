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
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.text.AnnotatedString
import dev.cravenceiling.dwell.SyncState
import dev.cravenceiling.dwell.SyncHistory
import dev.cravenceiling.dwell.SyncResult
import dev.cravenceiling.dwell.VALID_CODE
import dev.cravenceiling.dwell.checkCode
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
        compose.setContent { SyncScreen(SyncState(), SyncActions({}, {}, {}, {}, {}, checkCode = ::checkCode)) }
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
        compose.setContent { SyncScreen(SyncState(), SyncActions({}, { created = true }, {}, {}, {}, checkCode = ::checkCode)) }
        compose.onNodeWithText("Server address").assertDoesNotExist()
        compose.onNodeWithText("Relay address").assertDoesNotExist()
        compose.onNodeWithText("Create sync code").assertIsEnabled().performClick()
        assertEquals(true, created)
    }

    @Test
    fun pastedJoinLinkRequiresConfirmationWithoutAUrl() {
        var joined: String? = null
        compose.setContent { SyncScreen(SyncState(), SyncActions({}, {}, { joined = it }, {}, {}, checkCode = ::checkCode)) }
        compose.onNode(hasSetTextAction() and hasText("Sync code"))
            .performTextInput("dwell://join?v=1&code=$VALID_CODE")
        compose.onNodeWithText("Join", substring = false).performScrollTo().performClick()
        assertNull(joined)
        compose.onNodeWithText("Join these devices?").assertIsDisplayed()
        compose.onNodeWithText("Confirm join").performClick()
        assertEquals(VALID_CODE, joined)
    }

    @Test
    fun scannedJoinCanBeCancelledThenConfirmed() {
        var joined: String? = null
        compose.setContent {
            SyncScreen(SyncState(), SyncActions({}, {}, { joined = it }, {}, {}, checkCode = ::checkCode, scanCode = { onCode, _ ->
                onCode("dwell://join?v=1&code=$VALID_CODE")
            }))
        }
        compose.onNodeWithText("Scan QR code").performScrollTo().performClick()
        assertNull(joined)
        compose.onNodeWithText("Cancel").performClick()
        assertNull(joined)
        compose.onNodeWithText("Scan QR code").performScrollTo().performClick()
        compose.onNodeWithText("Confirm join").performClick()
        assertEquals(VALID_CODE, joined)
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
        compose.setContent { SyncScreen(state, SyncActions({}, {}, {}, {}, {}, relay = { saved = it }, checkCode = ::checkCode)) }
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
        compose.setContent { SyncScreen(SyncState(config = SyncConfig(null, "test-code")), SyncActions({}, {}, {}, {}, {}, checkCode = ::checkCode)) }
        compose.onNodeWithText("No nearby devices").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("Keep Dwell open", substring = true).performScrollTo().assertIsDisplayed()
    }

    @Test
    fun lanSuccessAndRelayFailureShowAsACompletedSync() {
        val context = RuntimeEnvironment.getApplication()
        SyncLog.record(
            context,
            Result.success(SyncReport(2uL, 3uL, System.currentTimeMillis(), 0uL, 1uL, listOf("network: connection refused"), uniffi.dwell_core.DwellException.Network("connection refused"))),
            relayConfigured = true,
        )
        compose.setContent {
            SyncScreen(
                SyncState(config = SyncConfig("https://sync.example.com", "test-code"), history = SyncLog.history(context)),
                SyncActions({}, {}, {}, {}, {}, checkCode = ::checkCode),
            )
        }
        compose.onNodeWithContentDescription("Succeeded").performScrollTo().assertIsDisplayed()
        compose.onNodeWithContentDescription("Failed").assertDoesNotExist()
        compose.onNodeWithText("LAN: Synced with 1 nearby device").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("Relay: Couldn't reach the server. Check the address and your connection.").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("Nearby device: Couldn't finish syncing with a nearby device. Dwell will try again.").performScrollTo().assertIsDisplayed()
    }

    @Test
    fun unrelatedQrDoesNotOfferJoinConfirmation() {
        var joined: String? = null
        compose.setContent {
            SyncScreen(SyncState(), SyncActions({}, {}, { joined = it }, {}, {}, checkCode = ::checkCode,
                scanCode = { onCode, _ -> onCode("WIFI:T:WPA;S:Network;P:password;;") }))
        }
        compose.onNodeWithText("Scan QR code").performScrollTo().performClick()
        compose.onNodeWithText("Join these devices?").assertDoesNotExist()
        compose.onNodeWithText("Confirm join").assertDoesNotExist()
        compose.onNodeWithText("That isn't a valid sync code.").performScrollTo().assertIsDisplayed()
        assertNull(joined)
    }

    @Test
    fun clearingTheRelaySavesNullInTheCore() {
        uniffi.dwell_core.Dwell.open(":memory:", "Test", Platform.ANDROID).use { dwell ->
            dwell.setSyncConfig(SyncConfig("https://sync.example.com", VALID_CODE))
            compose.setContent {
                SyncScreen(SyncState(config = dwell.syncConfig()), SyncActions({}, {}, {}, {}, {},
                    relay = { dwell.setRelayUrl(it.trim().takeIf(String::isNotEmpty)) }, checkCode = ::checkCode))
            }
            compose.onNodeWithText("Relay server (optional)").performScrollTo().performClick()
            compose.onNode(hasSetTextAction() and hasText("Relay address")).performTextReplacement("")
            compose.onNodeWithText("Save relay").performScrollTo().performClick()
            assertNull(dwell.syncConfig()?.serverUrl)
            assertEquals(VALID_CODE, dwell.syncConfig()?.syncCode)
        }
    }

    @Test
    fun coreErrorIsShownPlainly() {
        compose.setContent { SyncScreen(SyncState(error = "That isn't a valid sync code."), SyncActions({}, {}, {}, {}, {}, checkCode = ::checkCode)) }
        compose.onNodeWithText("That isn't a valid sync code.").performScrollTo().assertIsDisplayed()
    }
}
