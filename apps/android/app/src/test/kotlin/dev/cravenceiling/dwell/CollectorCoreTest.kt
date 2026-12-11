package dev.cravenceiling.dwell

import dev.cravenceiling.dwell.UsageEventKind.Other
import dev.cravenceiling.dwell.UsageEventKind.Resumed
import dev.cravenceiling.dwell.UsageEventKind.Startup
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import uniffi.dwell_core.Dwell
import uniffi.dwell_core.Platform
import uniffi.dwell_core.SummaryQuery

/** Collector passes recorded into a real core database. */
class CollectorCoreTest {
    @get:Rule val dir = TemporaryFolder()

    private fun ev(kind: UsageEventKind, pkg: String, at: Long) = UsageEvent(kind, pkg, at)

    private fun withCore(block: Dwell.() -> Unit) =
        Dwell.open(dir.newFolder().resolve("dwell.db").path, "test", Platform.ANDROID).use(block)

    private fun Dwell.pass(untilMs: Long, vararg events: UsageEvent) =
        UsageCollector.record(this, foregroundIntervals(events.toList(), untilMs).intervals) { it }

    private fun Dwell.totalMs(app: String): Long =
        summary(SummaryQuery(0, 10_000_000, 10_000_000, null)).apps.filter { app in it.appIds }.sumOf { it.totalMs }

    @Test
    fun aRebootRightAfterAResumeRetractsTheIntervalRecordedUpToNow() = withCore {
        pass(30_000, ev(Resumed, "a", 1_000))
        assertEquals(29_000, totalMs("a"))

        pass(200_000, ev(Resumed, "a", 1_000), ev(Startup, "android", 100_000))
        assertEquals(0, totalMs("a"))
    }

    @Test
    fun aRebootShortensTheIntervalRecordedUpToNowToTheLastSignOfLife() = withCore {
        pass(30_000, ev(Resumed, "a", 1_000), ev(Other, "x", 5_000))
        assertEquals(29_000, totalMs("a"))

        pass(200_000, ev(Resumed, "a", 1_000), ev(Other, "x", 5_000), ev(Startup, "android", 100_000))
        assertEquals(4_000, totalMs("a"))
    }
}
