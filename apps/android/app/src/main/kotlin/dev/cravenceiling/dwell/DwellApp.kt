package dev.cravenceiling.dwell

import android.app.Application
import android.os.Build
import android.provider.Settings
import android.util.Log
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.ProcessLifecycleOwner
import java.io.File
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import uniffi.dwell_core.Dwell
import uniffi.dwell_core.DwellException
import uniffi.dwell_core.Platform

class DwellApp : Application() {
    private val peersScope = CoroutineScope(SupervisorJob() + Dispatchers.IO.limitedParallelism(1))
    private val hosting = PeerHosting({ multicastLock(this) }, { dwell.startPeers(true) }, { dwell.stopPeers() }, { dwell.syncConfig() != null })
    private var foreground = false
    /** Opened on first use, off the main thread. A failed open throws [CantOpenData] and is retried on the next access. */
    val dwell: Dwell by lazy {
        try {
            Dwell.open(File(filesDir, "dwell.db").path, deviceName(), Platform.ANDROID)
        } catch (e: DwellException) {
            throw CantOpenData(e)
        }
    }

    override fun onCreate() {
        super.onCreate()
        CollectWorker.schedule(this)
        SyncWorker.schedule(this)
        ProcessLifecycleOwner.get().lifecycle.addObserver(object : DefaultLifecycleObserver {
            override fun onStart(owner: LifecycleOwner) = updateHosting(true)
            override fun onStop(owner: LifecycleOwner) = updateHosting(false)
        })
    }

    fun updateHosting(open: Boolean? = null) {
        peersScope.launch {
            if (open != null) foreground = open
            runCatching { if (foreground) hosting.start() else hosting.stop() }
                .onFailure { Log.w("Dwell", "Peer hosting: ${describe(it)}") }
        }
    }

    private fun deviceName(): String =
        Settings.Global.getString(contentResolver, Settings.Global.DEVICE_NAME)?.takeIf { it.isNotBlank() }
            ?: Build.MODEL
}

val android.content.Context.dwellApp: DwellApp get() = applicationContext as DwellApp
