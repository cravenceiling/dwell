package dev.cravenceiling.dwell

import android.app.Application
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import uniffi.dwell_core.DwellException
import uniffi.dwell_core.SyncReport

@RunWith(RobolectricTestRunner::class)
@Config(application = Application::class)
class SyncLogTest {
    private val context = RuntimeEnvironment.getApplication()

    private fun ok(finishedAtMs: Long) = Result.success(SyncReport(1uL, 2uL, finishedAtMs, 0uL))
    private val unreachable = Result.failure<SyncReport>(DwellException.Network("down"))

    @Test
    fun typedRelayFailuresKeepTheirSpecificMessages() {
        val failures = listOf(
            DwellException.Server(401u, "untrusted") to "The server didn't accept the sync code.",
            DwellException.Server(503u, "untrusted") to "The server had a problem. Try again later.",
            DwellException.Server(302u, "untrusted") to "The server sent Dwell to another address. Enter the relay server's address directly.",
            DwellException.Storage("disk full") to "Couldn't read the local database: disk full",
        )
        failures.forEachIndexed { index, (failure, expected) ->
            SyncLog.record(context, Result.success(SyncReport(1uL, 2uL, 10_000L + index, 0uL, 1uL, emptyList(), failure)), relayConfigured = true)
            assertEquals(expected, SyncLog.history(context).lastGood?.relay)
            assertEquals("Synced with 1 nearby device", SyncLog.history(context).lastGood?.lan)
        }
        assertEquals("Dwell couldn't save nearby device data. Try again.", peerMessage("storage: disk full"))
        assertEquals("A nearby device uses a different sync code.", peerMessage("peer refused the sync code"))
    }

    @Test
    fun aSyncThatFinishesLateDoesNotReplaceANewerResult() {
        SyncLog.record(context, ok(2_000), nowMs = 2_000)
        SyncLog.record(context, ok(1_000), nowMs = 2_100)
        SyncLog.record(context, unreachable, nowMs = 1_500)
        assertEquals(SyncHistory(lastGood = SyncResult(2_000, "Sent 1, received 2", "No nearby devices synced", "Not configured")), SyncLog.history(context))
    }

    @Test
    fun aNewerFailureShowsBesideTheLastGoodSync() {
        SyncLog.record(context, ok(2_000), nowMs = 2_000)
        SyncLog.record(context, unreachable, nowMs = 3_000)
        SyncLog.record(context, ok(2_500), nowMs = 3_100)
        assertEquals(
            SyncHistory(
                lastGood = SyncResult(2_500, "Sent 1, received 2", "No nearby devices synced", "Not configured"),
                failure = SyncResult(3_000, "Couldn't reach the server. Check the address and your connection.", lan = "Result unavailable", relay = "Not configured"),
            ),
            SyncLog.history(context),
        )
        SyncLog.record(context, ok(4_000), nowMs = 4_000)
        assertEquals(SyncHistory(lastGood = SyncResult(4_000, "Sent 1, received 2", "No nearby devices synced", "Not configured")), SyncLog.history(context))
    }

    @Test
    fun peerErrorsAndRelaySuccessAreStoredSeparately() {
        SyncLog.record(context, Result.success(SyncReport(4uL, 5uL, 6_000, 0uL, 1uL, listOf("Device did not respond"))), relayConfigured = true)
        assertEquals(
            SyncResult(6_000, "Sent 4, received 5", "Synced with 1 nearby device", "Synced", listOf("Couldn't finish syncing with a nearby device. Dwell will try again.")),
            SyncLog.history(context).lastGood,
        )
    }

    @Test
    fun aRelayFailureKeepsTheCompletedLanResultAndPeerErrors() {
        SyncLog.record(context, unreachable, nowMs = 6_000, relayConfigured = true)
        SyncLog.record(
            context,
            Result.success(SyncReport(4uL, 5uL, 7_000, 0uL, 1uL, listOf("Device did not respond"), uniffi.dwell_core.DwellException.Network("connection refused"))),
            relayConfigured = true,
        )
        val history = SyncLog.history(context)
        assertEquals(
            SyncResult(7_000, "Sent 4, received 5", "Synced with 1 nearby device", "Couldn't reach the server. Check the address and your connection.", listOf("Couldn't finish syncing with a nearby device. Dwell will try again.")),
            history.lastGood,
        )
        assertNull(history.failure)
    }
}
