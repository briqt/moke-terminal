package com.briqt.moke.ui

import androidx.datastore.core.handlers.ReplaceFileCorruptionHandler
import androidx.datastore.preferences.core.PreferenceDataStoreFactory
import androidx.datastore.preferences.core.emptyPreferences
import com.briqt.moke.data.SettingsStore
import com.briqt.moke.update.UpdateInfo
import java.io.File
import java.nio.file.Files
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class MokeViewModelInitOrderTest {
    @Test
    fun `observeUpdateInfo emits synchronously on pre-warmed DataStore without throwing`() = runBlocking {
        val tempDir = Files.createTempDirectory("moke-vm-update-test").toFile()
        val dsScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        val vmScope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)
        try {
            val dataStore = PreferenceDataStoreFactory.create(
                corruptionHandler = ReplaceFileCorruptionHandler { emptyPreferences() },
                scope = dsScope,
                produceFile = { File(tempDir, "moke_settings.preferences_pb") },
            )
            val settings = SettingsStore(tempDir, dataStore)
            settings.recordUpdateCheck(
                1_700_000_000_000L,
                "v0.2.6-rc.4",
                "https://github.com/briqt/moke-terminal/releases/tag/v0.2.6-rc.4",
            )
            // Pre-warm DataStore cache just like MokeApplication.mirrorHostKeyPolicy() does before MokeViewModel.<init>().
            assertEquals("v0.2.6-rc.4", settings.latestSeenTag.first())

            val flowOlder = observeUpdateInfo(
                settings,
                vmScope,
                currentVersion = "0.2.6-rc.3",
                computeDispatcher = Dispatchers.Unconfined,
            )
            assertEquals(
                UpdateInfo("v0.2.6-rc.4", "https://github.com/briqt/moke-terminal/releases/tag/v0.2.6-rc.4"),
                flowOlder.value,
            )

            val flowCurrent = observeUpdateInfo(
                settings,
                vmScope,
                currentVersion = "0.2.6-rc.4",
                computeDispatcher = Dispatchers.Unconfined,
            )
            assertNull(flowCurrent.value)

            // Nobody chose, so a preview is offered to those who run one, and no longer to those who
            // have installed a stable version since.
            val stable = observeUpdateInfo(settings, vmScope, "0.2.5", Dispatchers.Unconfined)
            assertNull(stable.value)
            assertEquals(listOf(true, false), listOf("0.2.6-rc.3", "0.2.5").map { observePreviews(settings, it).first() })

            // A stable version can be published after a preview of the next patch.
            val page = "${com.briqt.moke.update.UpdateChecker.REPO_URL}/releases/tag/v0.3.1"
            settings.recordUpdateCheck(1_700_000_000_001L, "v0.3.1", page)
            assertEquals("v0.3.1", settings.latestSeenTag.first())
            fun offer(version: String) = observeUpdateInfo(settings, vmScope, version, Dispatchers.Unconfined).value
            assertEquals(UpdateInfo("v0.3.1", page), offer("0.3.1-rc.8"))
            assertNull(offer("0.3.2-rc.1"))
            assertNull(offer("0.0.0-dev"))

            // A choice counts, whatever is installed. It takes back what was found before.
            for (chosen in listOf(true, false)) {
                settings.setIncludePrerelease(chosen)
                assertEquals("", settings.latestSeenTag.first())
                for (version in listOf("0.2.6-rc.3", "0.2.5")) assertEquals(chosen, observePreviews(settings, version).first())
            }
        } finally {
            vmScope.cancel()
            dsScope.cancel()
            tempDir.deleteRecursively()
        }
    }
}
