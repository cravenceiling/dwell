package dev.cravenceiling.dwell

import android.app.Application
import android.os.Build
import android.provider.Settings
import java.io.File
import uniffi.dwell_core.Dwell
import uniffi.dwell_core.DwellException
import uniffi.dwell_core.Platform

class DwellApp : Application() {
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
    }

    private fun deviceName(): String =
        Settings.Global.getString(contentResolver, Settings.Global.DEVICE_NAME)?.takeIf { it.isNotBlank() }
            ?: Build.MODEL
}

val android.content.Context.dwellApp: DwellApp get() = applicationContext as DwellApp
