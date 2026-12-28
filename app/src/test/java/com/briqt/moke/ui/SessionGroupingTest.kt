package com.briqt.moke.ui

import androidx.datastore.core.handlers.ReplaceFileCorruptionHandler
import androidx.datastore.preferences.core.PreferenceDataStoreFactory
import androidx.datastore.preferences.core.emptyPreferences
import com.briqt.moke.core.uniffi.SessionListRow
import com.briqt.moke.core.uniffi.mergeGroupDrag
import com.briqt.moke.data.GroupBy
import com.briqt.moke.data.Host
import com.briqt.moke.data.HostSummary
import com.briqt.moke.data.SettingsStore
import com.briqt.moke.data.SortBy
import com.briqt.moke.data.summary
import java.io.File
import java.nio.file.Files
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SessionGroupingTest {
    private fun sessionGroupLabel(
        groupBy: GroupBy,
        host: HostSummary,
        targetKey: String,
        directoryPath: String? = null,
        directoryTargetKey: String? = null,
        directoryTargetLabel: String? = null,
    ) = com.briqt.moke.core.uniffi.sessionList(
        listOf(com.briqt.moke.core.uniffi.ListedSession(host.id, SessionListRow(host.displayName, host.group, targetKey, directoryPath,
            directoryTargetKey, directoryTargetLabel, 0, 0), 0, false, com.briqt.moke.core.uniffi.Destination.Shell, null)),
        com.briqt.moke.core.uniffi.SessionGrouping.valueOf(groupBy.name), com.briqt.moke.core.uniffi.SessionSort.MANUAL, emptyList(), emptyList(),
    ).list.sections.single()

    private fun mergeSessionOrder(current: List<String>, requested: List<String>) =
        mergeGroupDrag(current, current, requested)

    private val host = Host(id = "one", label = "Work", host = "host.example", username = "user", group = "Manual")

    @Test fun `missing directory has only the host label and not the manual group`() {
        val result = sessionGroupLabel(GroupBy.PROJECT, host.summary(), "target")
        assertEquals("Work", result.label)
        assertNotEquals(sessionGroupLabel(GroupBy.CONNECTION, host.summary(), "target").key, result.key)
    }

    @Test fun `project uses the complete directory and target scope`() {
        val first = sessionGroupLabel(GroupBy.PROJECT, host.summary(), "target", "/one/project")
        assertEquals("Work /one/project", first.label)
        assertNotEquals(first.key, sessionGroupLabel(GroupBy.PROJECT, host.summary(), "target", "/two/project").key)
        assertNotEquals(first.key, sessionGroupLabel(GroupBy.PROJECT, host.summary(), "other-account", "/one/project").key)
        assertEquals(first.key, sessionGroupLabel(GroupBy.PROJECT, host.copy(label = "Renamed").summary(), "target", "/one/project").key)
    }

    @Test fun `reported context does not borrow the outer host label or target`() {
        val report = sessionGroupLabel(GroupBy.PROJECT, host.summary(), "outer", "/work", "report-inner", "inner.example")
        assertEquals("inner.example /work", report.label)
        assertNotEquals(report.key, sessionGroupLabel(GroupBy.PROJECT, host.summary(), "outer", "/work").key)
    }

    @Test fun `directory keys cannot collide through punctuation or separators`() {
        assertNotEquals(
            sessionGroupLabel(GroupBy.PROJECT, host.summary(), "one|two", "/path").key,
            sessionGroupLabel(GroupBy.PROJECT, host.summary(), "one", "/two|path").key,
        )
    }

    @Test fun `saved project selection now means directory and manual grouping remains available`() {
        assertEquals(GroupBy.PROJECT, GroupBy.fromName("PROJECT", GroupBy.NONE))
        assertEquals("Manual", sessionGroupLabel(GroupBy.CONNECTION, host.summary(), "target").label)
        assertEquals(GroupBy.HOST, GroupBy.fromName("HOST", GroupBy.PROJECT))
        assertEquals(GroupBy.NONE, GroupBy.fromName("NONE", GroupBy.PROJECT))
    }

    @Test fun `drag snapshot excludes deleted IDs and preserves newly added items`() {
        assertEquals(listOf("c", "new", "a", "other"),
            mergeSessionOrder(listOf("a", "new", "c", "other"), listOf("c", "deleted", "a", "c")))
    }

    @Test fun `empty or unrelated drag snapshot leaves live order unchanged`() {
        assertEquals(listOf("a", "b"), mergeSessionOrder(listOf("a", "b"), listOf("deleted")))
        assertEquals(listOf("a", "b"), mergeSessionOrder(listOf("a", "b"), emptyList()))
    }

    @Test fun `default session grouping is host while saved selections remain intact`() = runBlocking {
        val tempDir = Files.createTempDirectory("moke-group-default").toFile()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        try {
            val dataStore = PreferenceDataStoreFactory.create(
                corruptionHandler = ReplaceFileCorruptionHandler { emptyPreferences() },
                scope = scope,
                produceFile = { File(tempDir, "settings.preferences_pb") },
            )
            val store = SettingsStore(tempDir, dataStore)
            assertEquals(GroupBy.HOST, SettingsStore.DEFAULT_SESSION_GROUP_BY)
            assertEquals(GroupBy.HOST, store.sessionGroupBy.first())

            store.setSessionGroupBy(GroupBy.PROJECT)
            assertEquals(GroupBy.PROJECT, store.sessionGroupBy.first())

            store.setSessionGroupBy(GroupBy.NONE)
            assertEquals(GroupBy.NONE, store.sessionGroupBy.first())
        } finally {
            scope.cancel()
            tempDir.deleteRecursively()
        }
    }
}
