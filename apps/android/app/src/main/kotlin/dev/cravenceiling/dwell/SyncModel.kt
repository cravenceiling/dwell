package dev.cravenceiling.dwell

import android.app.Application
import androidx.core.net.toUri
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.dwell_core.PeerInfo
import uniffi.dwell_core.SyncConfig

data class SyncState(
    val config: SyncConfig? = null,
    val history: SyncHistory = SyncHistory(),
    val busy: Boolean = false,
    val error: String? = null,
    val peers: List<PeerInfo> = emptyList(),
)

class SyncViewModel(app: Application) : AndroidViewModel(app) {
    private val dwell get() = getApplication<Application>().dwellApp.dwell
    private val _state = MutableStateFlow(SyncState(history = SyncLog.history(app)))
    val state: StateFlow<SyncState> = _state

    init {
        perform { dwell.syncConfig() }
    }

    fun create() = perform {
        dwell.setSyncConfig(SyncConfig(null, dwell.newSyncCode()))
        syncNow()
    }

    fun join(code: String) = perform {
        dwell.setSyncConfig(SyncConfig(null, joinCode(code)))
        syncNow()
    }

    fun sync() = perform { syncNow() }

    fun turnOff() = perform { dwell.setSyncConfig(null) }

    fun relay(serverUrl: String) = perform {
        val config = dwell.syncConfig() ?: return@perform
        dwell.setSyncConfig(config.copy(serverUrl = serverUrl.trim().takeIf { it.isNotEmpty() }))
    }

    suspend fun refreshPeers() {
        val peers = withContext(Dispatchers.IO) { runCatching { dwell.nearbyDevices() }.getOrNull() }
        if (peers != null) _state.update { it.copy(peers = peers, history = SyncLog.history(getApplication())) }
    }

    private fun syncNow() {
        val app = getApplication<Application>()
        UsageCollector.collect(app, dwell)
        multicastLock(app).use { SyncLog.syncIfConfigured(app, dwell) }
    }

    /** Runs [block] off the main thread, then re-reads the config and last result. */
    private fun perform(block: () -> Unit) {
        _state.update { it.copy(busy = true, error = null) }
        viewModelScope.launch {
            val app = getApplication<Application>()
            val outcome = withContext(Dispatchers.IO) {
                runCatching {
                    block()
                    dwell.syncConfig() to dwell.nearbyDevices()
                }
            }
            _state.update { state ->
                outcome.fold(
                    onSuccess = { state.copy(config = it.first, peers = it.second, history = SyncLog.history(app), busy = false) },
                    onFailure = { state.copy(busy = false, error = describe(it)) },
                )
            }
        }
    }
}

fun joinCode(input: String): String {
    val value = input.trim()
    if (!value.contains("://")) return value
    val uri = value.toUri()
    require(uri.scheme == "dwell" && uri.host == "join" && uri.getQueryParameter("v") == "1") {
        "That isn't a Dwell join link."
    }
    return requireNotNull(uri.getQueryParameter("code")?.takeIf { it.isNotBlank() }) {
        "The join link has no sync code."
    }
}
