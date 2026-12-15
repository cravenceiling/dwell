package dev.cravenceiling.dwell

import android.content.Context
import android.os.Build
import androidx.core.content.edit
import org.json.JSONArray
import uniffi.dwell_core.Dwell
import uniffi.dwell_core.DwellException
import uniffi.dwell_core.SyncReport

data class SyncResult(
    val atMs: Long,
    val message: String,
    val lan: String? = null,
    val relay: String? = null,
    val peerErrors: List<String> = emptyList(),
)

/**
 * The last sync that worked, and the last failure when it came after that. A failed run never
 * replaces the last good one, so the screen can say both "synced at 9:00" and "failed at 9:15".
 */
data class SyncHistory(val lastGood: SyncResult? = null, val failure: SyncResult? = null)

object SyncLog {
    private const val PREFS = "sync"

    fun history(context: Context): SyncHistory {
        val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        fun read(key: String) = if (prefs.contains("${key}_at")) {
            val errors = JSONArray(prefs.getString("${key}_peers", "[]"))
            SyncResult(
                prefs.getLong("${key}_at", 0), prefs.getString("${key}_message", "").orEmpty(),
                prefs.getString("${key}_lan", null), prefs.getString("${key}_relay", null),
                List(errors.length()) { errors.getString(it) },
            )
        } else {
            null
        }
        return SyncHistory(read("good"), read("failed"))
    }

    /** Runs a sync if one is configured and records the outcome. */
    fun syncIfConfigured(context: Context, dwell: Dwell) {
        val config = dwell.syncConfig() ?: return
        val outcome = try {
            Result.success(dwell.syncNow())
        } catch (e: Exception) {
            Result.failure(e)
        }
        record(context, outcome, relayConfigured = config.serverUrl != null)
    }

    /**
     * Keeps [outcome] only if it is newer than what is stored. The worker and the sync screen can
     * sync at once, and the one that started first may finish last.
     */
    @Synchronized
    fun record(
        context: Context,
        outcome: Result<SyncReport>,
        nowMs: Long = System.currentTimeMillis(),
        relayConfigured: Boolean = false,
    ) {
        val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val goodAt = prefs.getLong("good_at", Long.MIN_VALUE)
        val failedAt = prefs.getLong("failed_at", Long.MIN_VALUE)
        outcome.fold(
            onSuccess = { report ->
                if (report.finishedAtMs <= goodAt) return
                prefs.edit {
                    putLong("good_at", report.finishedAtMs)
                    putString("good_message", describe(report))
                    putString("good_lan", if (report.peers == 0uL) "No nearby devices synced" else "Synced with ${report.peers} nearby ${if (report.peers == 1uL) "device" else "devices"}")
                    putString("good_relay", when {
                        report.relayError != null -> describe(report.relayError!!)
                        relayConfigured -> "Synced"
                        else -> "Not configured"
                    })
                    putString("good_peers", JSONArray(report.peerErrors.map { peerMessage(it) }).toString())
                    if (failedAt <= report.finishedAtMs) {
                        remove("failed_at")
                        remove("failed_message")
                        remove("failed_lan")
                        remove("failed_relay")
                        remove("failed_peers")
                    }
                }
            },
            onFailure = { e ->
                if (nowMs <= goodAt || nowMs <= failedAt) return
                prefs.edit {
                    putLong("failed_at", nowMs)
                    putString("failed_message", describe(e))
                    putString("failed_lan", "Result unavailable")
                    putString("failed_relay", if (relayConfigured) "Result unavailable" else "Not configured")
                    remove("failed_peers")
                }
            },
        )
    }
}

fun describe(report: SyncReport): String {
    val counts = "Sent ${report.pushedSpans}, received ${report.pulledSpans}"
    return when (val skipped = report.skippedBatches) {
        0uL -> counts
        1uL -> "$counts. Skipped 1 batch from the server that couldn't be read."
        else -> "$counts. Skipped $skipped batches from the server that couldn't be read."
    }
}

/** The core couldn't open the database. [cause] says why. */
class CantOpenData(override val cause: DwellException) : Exception(cause.message, cause) {
    /** Only a database from an early build is safe to tell the user to delete. A full disk is not. */
    val oldDatabase: Boolean get() = cause is DwellException.OldDatabase
}

/**
 * What the dashboard says when it can't load. Only there does a database that won't open get the
 * full story, because only there is the App info button that leads to Clear storage.
 */
fun describeLoadFailure(e: Throwable, sdk: Int = Build.VERSION.SDK_INT): String = when {
    e is CantOpenData && e.oldDatabase -> {
        val storage = if (sdk >= Build.VERSION_CODES.S) "Storage & cache" else "Storage"
        "This data was made by an early test build of Dwell and can't be opened. " +
            "To start over, tap App info, then $storage, then Clear storage. " +
            "That deletes the screen time and sync settings on this phone."
    }
    e is CantOpenData -> "The local data didn't open (${detail(e.cause)}). Pull down to try again. " +
        "If it keeps failing, the data on this phone may be damaged or from a newer version of Dwell."
    else -> describe(e)
}

/** Text the core made on this phone. A server's answer never gets here, because opening the data doesn't sync. */
private fun detail(e: DwellException): String = when (e) {
    is DwellException.Storage -> e.v1
    is DwellException.InvalidArgument -> e.v1
    is DwellException.Network -> e.v1
    is DwellException.OldDatabase -> e.path
    is DwellException.Server -> "HTTP ${e.status}"
    is DwellException.PeerRefused,
    is DwellException.Decrypt,
    is DwellException.InvalidSyncCode,
    is DwellException.SyncNotConfigured,
    -> e.javaClass.simpleName
}

fun describe(e: Throwable): String = when (e) {
    is CantOpenData -> "Can't open the local data. See the main screen."
    is DwellException -> describeCore(e)
    else -> e.message ?: e.javaClass.simpleName
}

private fun describeCore(e: DwellException): String = when (e) {
    is DwellException.Network -> "Couldn't reach the server. Check the address and your connection."
    is DwellException.Server -> when (e.status.toInt()) {
        in 300..399 -> "The server sent Dwell to another address. Enter the relay server's address directly."
        401, 403 -> "The server didn't accept the sync code."
        in 400..499 -> "The server turned down the request."
        in 500..599 -> "The server had a problem. Try again later."
        else -> "The server sent an answer Dwell doesn't understand."
    }
    is DwellException.PeerRefused -> "A nearby device refused the sync code."
    is DwellException.Decrypt -> "Data on the server can't be read with this code. Is it the right code?"
    is DwellException.InvalidSyncCode -> "That isn't a valid sync code."
    is DwellException.SyncNotConfigured -> "Sync isn't set up yet."
    is DwellException.Storage -> "Couldn't read the local database: ${e.v1}"
    is DwellException.InvalidArgument -> "Dwell couldn't use that value. ${e.v1}"
    is DwellException.OldDatabase -> "Can't open the local data. See the main screen."
}

fun peerMessage(error: String): String = when {
    error.startsWith("storage:") -> "Dwell couldn't save nearby device data. Try again."
    error == "peer refused the sync code" -> "A nearby device uses a different sync code."
    else -> "Couldn't finish syncing with a nearby device. Dwell will try again."
}
