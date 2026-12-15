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
            SyncResult(6_000, "Sent 4, received 5", "Synced with 1 nearby device", "Synced", listOf("Device did not respond")),
            SyncLog.history(context).lastGood,
        )
    }

    @Test
    fun aRelayFailureKeepsTheCompletedLanResultAndPeerErrors() {
        SyncLog.record(context, unreachable, nowMs = 6_000, relayConfigured = true)
        SyncLog.record(
            context,
            Result.success(SyncReport(4uL, 5uL, 7_000, 0uL, 1uL, listOf("Device did not respond"), "network: connection refused")),
            relayConfigured = true,
        )
        val history = SyncLog.history(context)
        assertEquals(
            SyncResult(7_000, "Sent 4, received 5", "Synced with 1 nearby device", "Couldn't sync. Check the relay URL and server.", listOf("Device did not respond")),
            history.lastGood,
        )
        assertNull(history.failure)
    }
}
