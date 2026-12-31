package com.briqt.moke.diag

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Test

class CrashReportFormatTest {
    @Test
    fun sharedV1ReportKeepsEveryField() {
        val raw = checkNotNull(javaClass.getResourceAsStream("/diag/crash-v1.json"))
            .bufferedReader().use { it.readText() }
        val example = JSONObject(raw)
        val report = checkNotNull(CrashReport.fromDiskJson(raw))
        assertEquals(CrashReport.SCHEMA_VERSION, report.schemaVersion)
        assertEquals(CrashKind.NATIVE_CRASH, report.kind)
        val written = JSONObject(report.toJson())
        for (key in example.keys()) {
            assertEquals(key, example.get(key).toString(), written.get(key).toString())
        }
    }
}
