package dev.cravenceiling.dwell

import android.app.Application
import android.content.Context
import android.net.wifi.WifiManager
import java.io.Closeable
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(application = Application::class)
class PeerHostingTest {
    @Test
    fun syncOffDoesNotAcquireAndEnablingWhileOpenStartsHosting() {
        val events = mutableListOf<String>()
        var configured = false
        val hosting = PeerHosting(
            { events += "acquire"; Closeable { events += "release" } },
            { events += "start" }, { events += "stop" }, { configured },
        )
        hosting.start()
        assertEquals(listOf("stop"), events)
        configured = true
        hosting.start()
        assertEquals(listOf("stop", "acquire", "start"), events)
        configured = false
        hosting.start()
        assertEquals(listOf("stop", "acquire", "start", "stop", "release"), events)
    }

    @Test
    fun hostsUnconditionallyAndReleasesAfterStop() {
        val events = mutableListOf<String>()
        val hosting = PeerHosting(
            { events += "acquire"; Closeable { events += "release" } },
            { events += "start" }, { events += "stop" }, { true },
        )
        hosting.start()
        hosting.start()
        assertEquals(listOf("acquire", "start"), events)
        hosting.stop()
        assertEquals(listOf("acquire", "start", "stop", "release"), events)
        hosting.start()
        hosting.stop()
        assertEquals(listOf("acquire", "start", "stop", "release", "acquire", "start", "stop", "release"), events)
    }

    @Test
    fun failedStartupStopsPeersAndReleasesTheLock() {
        val events = mutableListOf<String>()
        val hosting = PeerHosting(
            { Closeable { events += "release" } },
            { error("start failed") }, { events += "stop" }, { true },
        )
        assertThrows(IllegalStateException::class.java) { hosting.start() }
        assertEquals(listOf("stop", "release"), events)
    }

    @Test
    fun failedStopStillReleasesTheLock() {
        var released = false
        val hosting = PeerHosting({ Closeable { released = true } }, {}, { error("stop failed") }, { true })
        hosting.start()
        assertThrows(IllegalStateException::class.java) { hosting.stop() }
        assertEquals(true, released)
    }

    @Test
    fun browseRunReleasesOnException() {
        val context = RuntimeEnvironment.getApplication()
        val wifi = context.getSystemService(Context.WIFI_SERVICE) as WifiManager
        assertThrows(IllegalStateException::class.java) {
            multicastLock(context).use {
                assertEquals(1, shadowOf(wifi).activeLockCount)
                error("sync failed")
            }
        }
        assertEquals(0, shadowOf(wifi).activeLockCount)
    }
}
