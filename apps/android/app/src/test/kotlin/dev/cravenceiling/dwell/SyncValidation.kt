package dev.cravenceiling.dwell

import uniffi.dwell_core.Dwell
import uniffi.dwell_core.Platform

const val VALID_CODE = "0W3G-E1R7-0W3G-E1R7-0W3G-E1R7-0W3G-E1R7-0W3G-E1R7-0W3G-E1R7-0W3M-QC3F"

fun checkCode(code: String): String = Dwell.open(":memory:", "Test", Platform.ANDROID).use { it.checkSyncCode(code) }
