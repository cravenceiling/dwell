package dev.cravenceiling.dwell

import android.app.Application
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

data class HiddenSitesState(
    val domains: List<String> = emptyList(),
    val busy: Boolean = false,
    val error: String? = null,
)

class HiddenSitesViewModel(app: Application) : AndroidViewModel(app) {
    private val dwell get() = getApplication<Application>().dwellApp.dwell
    private val _state = MutableStateFlow(HiddenSitesState())
    val state: StateFlow<HiddenSitesState> = _state

    fun refresh() = perform {}

    fun add(site: String, onSuccess: () -> Unit) = perform(onSuccess) { dwell.addSiteFilter(site) }
    fun remove(domain: String) = perform { dwell.removeSiteFilter(domain) }

    private fun perform(onSuccess: () -> Unit = {}, block: () -> Unit) {
        if (_state.value.busy) return
        _state.update { it.copy(busy = true, error = null) }
        viewModelScope.launch {
            val result = withContext(Dispatchers.IO) {
                runCatching {
                    block()
                    dwell.siteFilters()
                }
            }
            if (result.isSuccess) onSuccess()
            _state.update { state ->
                result.fold(
                    onSuccess = { state.copy(domains = it, busy = false) },
                    onFailure = { state.copy(busy = false, error = describe(it)) },
                )
            }
        }
    }
}
