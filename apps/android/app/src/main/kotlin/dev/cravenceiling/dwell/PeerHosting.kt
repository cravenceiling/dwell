package dev.cravenceiling.dwell

import android.content.Context
import android.net.wifi.WifiManager
import java.io.Closeable

fun multicastLock(context: Context): Closeable {
    val wifi = context.applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
    val lock = wifi.createMulticastLock("dwell-sync")
    lock.acquire()
    return Closeable { if (lock.isHeld) lock.release() }
}

/** Lifecycle callbacks run in order on one dispatcher because starting the core can block. */
class PeerHosting(
    private val acquire: () -> Closeable,
    private val startPeers: () -> Unit,
    private val stopPeers: () -> Unit,
    private val configured: () -> Boolean,
) {
    private var lock: Closeable? = null

    fun start() {
        if (!configured()) {
            stop()
            return
        }
        if (lock != null) return
        val acquired = acquire()
        try {
            startPeers()
            lock = acquired
        } catch (e: Throwable) {
            try {
                stopPeers()
            } finally {
                acquired.close()
            }
            throw e
        }
    }

    fun stop() {
        try {
            stopPeers()
        } finally {
            lock?.close()
            lock = null
        }
    }
}
