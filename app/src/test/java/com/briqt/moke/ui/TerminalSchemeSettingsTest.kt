package com.briqt.moke.ui

import android.app.UiModeManager
import androidx.test.core.app.ApplicationProvider
import com.briqt.moke.MokeApplication
import com.briqt.moke.sync.PrefValue
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], application = MokeApplication::class, qualifiers = "w411dp-h2400dp")
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class TerminalSchemeSettingsTest {
    private val app = ApplicationProvider.getApplicationContext<MokeApplication>()
    private val modes get() = shadowOf(app.getSystemService(UiModeManager::class.java))

    /** What an earlier version could have: one dark scheme for both themes. */
    @Before fun earlier() = runBlocking {
        app.settingsStore.importSyncable(mapOf("color_scheme_id" to PrefValue.S("dracula"), "scheme_follows_theme" to PrefValue.B(false)))
    }
    @After fun finish() {
        modes.setContrast(0f)
        runBlocking { app.settingsStore.importSyncable(emptyMap()) }
        finishTerminalApplication()
    }

    @Test(timeout = 90_000) fun oneRowNamesBothSidesAndTheSwitchTellsOfTheSystem() = onApplication {
        vm.navigator.go(Screen.Appearance)
        until("the choice of the earlier version") { row(TITLE) == listOf(TITLE, "The light theme uses Dracula (Dark).", "Dracula") }

        tap(TITLE)
        see("More (dark only)")
        tap("GitHub")
        until("a pair") { row(TITLE) == listOf(TITLE, "GitHub") }
        assertEquals("github_dark" to "github_light", app.settingsStore.terminalColors.first().let { it.dark to it.light })
        tap(TITLE)
        tap("Nord")
        until("a dark side") { row(TITLE) == listOf(TITLE, "The light theme uses GitHub.", "Nord") }

        modes.setContrast(1f)
        until("the system") { NOTE in row("High contrast") }
        until("raised by the system") { vm.highContrast.value }
        assertFalse(vm.terminalColors.value.highContrast)
        tap("High contrast")
        until("switched on") { vm.terminalColors.value.highContrast && NOTE !in row("High contrast") }
        modes.setContrast(0f)
        until("the system no longer asks") { !vm.systemHighContrast.value }
        assertTrue(vm.highContrast.value)
        tap("High contrast")
        until("switched off") { !vm.highContrast.value }
        assertFalse(shows(NOTE))
    }

    private companion object {
        const val TITLE = "Color scheme"
        const val NOTE = "High contrast is on in the system settings."
    }
}
