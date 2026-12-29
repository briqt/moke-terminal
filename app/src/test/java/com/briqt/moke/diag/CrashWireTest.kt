package com.briqt.moke.diag

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Test

class CrashWireTest {
    @Test
    fun sharedV1ReportKeepsEveryWireField() {
        val raw = checkNotNull(javaClass.getResourceAsStream("/diag/crash-v1.json"))
            .bufferedReader().use { it.readText() }
        val example = JSONObject(raw)
        val report = checkNotNull(CrashReport.fromDiskJson(raw))
        assertEquals(CrashReport.SCHEMA_VERSION, report.schemaVersion)
        assertEquals(CrashKind.NATIVE_CRASH, report.kind)
        val wire = JSONObject(report.toWireJson())
        for (key in example.keys()) {
            assertEquals(key, example.get(key).toString(), wire.get(key).toString())
        }
    }
}
