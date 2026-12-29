package com.briqt.moke.terminal

import android.app.Activity
import android.app.UiModeManager
import android.content.res.Configuration
import android.graphics.Bitmap
import android.graphics.Canvas
import android.os.Looper
import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.booleanPreferencesKey
import androidx.datastore.preferences.core.preferencesOf
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.test.core.app.ApplicationProvider
import com.briqt.moke.MokeApplication
import com.briqt.moke.core.uniffi.Admission
import com.briqt.moke.core.uniffi.Kernel
import com.briqt.moke.core.uniffi.OperationId
import com.briqt.moke.data.SettingsStore
import com.briqt.moke.data.ThemeMode
import com.briqt.moke.sync.PrefValue
import com.briqt.moke.ui.finishTerminalApplication
import com.termux.view.TerminalView
import java.io.IOException
import java.time.Duration
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.emitAll
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.coroutines.yield
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.util.ReflectionHelpers

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], application = MokeApplication::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class TerminalColorsTest {
    private val app = ApplicationProvider.getApplicationContext<MokeApplication>()
    private val settings get() = app.settingsStore

    @Before fun startOver() = runBlocking { settings.importSyncable(emptyMap()) }
    @After fun finishApplication() = finishTerminalApplication()

    private suspend fun until(label: String, condition: () -> Boolean) {
        val limit = System.nanoTime() + 20_000_000_000L
        while (!condition()) {
            check(System.nanoTime() < limit) { "$label: ${app.terminalColors.schemeId.value} ${TerminalPalette.look.highContrast}" }
            shadowOf(Looper.getMainLooper()).idle()
            yield()
        }
    }
    private suspend fun shows(id: String, highContrast: Boolean = false) {
        val look = TerminalPalette.Look(TerminalPalette.build(TerminalThemes.byId(id)), highContrast)
        until("$id $highContrast") { app.terminalColors.schemeId.value.substringBefore(':') == id && TerminalPalette.look == look }
    }
    private fun system(night: Boolean) {
        val mode = if (night) Configuration.UI_MODE_NIGHT_YES else Configuration.UI_MODE_NIGHT_NO
        app.onConfigurationChanged(Configuration(app.resources.configuration).apply { uiMode = uiMode and Configuration.UI_MODE_NIGHT_MASK.inv() or mode })
    }

    @Test fun aPairFollowsTheThemeAndOneWithADarkSideKeepsTheOther() {
        val choice = TerminalColorChoice(dark = "nord", light = "github_light")
        assertEquals("nord", choice.shown(systemDark = true))
        assertEquals("github_light", choice.shown(systemDark = false))
        assertEquals("nord", choice.copy(theme = ThemeMode.DARK).shown(systemDark = false))
        assertEquals("github_light", choice.copy(theme = ThemeMode.LIGHT).shown(systemDark = true))
        // Whoever once chose one scheme for both themes keeps it.
        assertEquals("nord", choice.copy(followsTheme = false).shown(systemDark = false))
    }

    @Test(timeout = 60_000) fun aChoiceOfAnEarlierVersionStaysUntilAPairIsChosen(): Unit = runBlocking {
        settings.importSyncable(mapOf("color_scheme_id" to PrefValue.S("dracula"), "color_scheme_id_light" to PrefValue.S("one_dark"),
            "scheme_follows_theme" to PrefValue.B(false)))
        system(night = false)
        shows("dracula")
        settings.setTerminalScheme("nord")
        shows("nord")
        assertFalse(settings.terminalColors.first().followsTheme)
        settings.setTerminalScheme("github_dark")
        shows("github_light")
        settings.setTerminalScheme("nord")
        settings.setHighContrast(true)
        shows("github_light", highContrast = true)
        assertEquals(mapOf("color_scheme_id" to PrefValue.S("nord"), "color_scheme_id_light" to PrefValue.S("github_light"),
            "scheme_follows_theme" to PrefValue.B(true), "high_contrast" to PrefValue.B(true)), settings.exportSyncable())
        settings.resetAppearanceDefaults()
        shows("default_light")
    }

    /** The grounds of the first three cells as they are drawn first, after all the output is there. */
    private suspend fun firstFrame(activity: Activity, controller: TerminalController, session: HostTerminalSession,
                                   image: Bitmap = Bitmap.createBitmap(800, 600, Bitmap.Config.ARGB_8888)): List<Int> {
        until("written") { session.emulator?.contentVersion?.let { it > 0 } == true }
        val view = TerminalView(activity, null)
        controller.view = view
        view.setTerminalViewClient(controller)
        view.setTextSize(16)
        view.layout(0, 0, 800, 600)
        view.attachSession(session)
        val screen = session.emulator as KernelScreen
        until("drawn") { view.draw(Canvas(image)); screen.drawn != null }
        return backgrounds(screen.drawn!!, 0, 3)
    }

    /** The colors of a program reach the whole screen, and reset gives the usual ones back. */
    @Test(timeout = 60_000) fun aBackgroundSetByAProgramIsDrawn(): Unit = runBlocking {
        shows("default_light")
        val activity = Robolectric.buildActivity(Activity::class.java).setup().get()
        val usual = TerminalPalette.look.colors[TerminalPalette.BACKGROUND_INDEX]
        for ((sample, ground) in listOf("" to usual, "\u001b]11;#203050\u0007" to 0xFF203050.toInt(), "\u001b]11;#203050\u0007\u001bc" to usual)) {
            val controller = TerminalController(activity)
            val session = HostTerminalSession(PreviewTransport(activity, "$sample.".toByteArray()), controller)
            try {
                val image = Bitmap.createBitmap(800, 600, Bitmap.Config.ARGB_8888)
                session.updateSize(80, 24, 8, 16)
                firstFrame(activity, controller, session, image)
                assertEquals(listOf(ground, ground), listOf(image.getPixel(799, 0), image.getPixel(400, 599)))
                // The margins of the page take it from here.
                assertEquals(ground, controller.ground.value)
            } finally {
                session.dispose()
            }
            assertNull(controller.ground.value)
        }
    }

    /** As before the settings are read for the first time. */
    private suspend fun forgetColors() {
        until("read once") { app.terminalColors.schemeId.value == "default_light:ink" }
        ReflectionHelpers.getField<MutableStateFlow<TerminalPalette.Look?>>(TerminalPalette, "state").value = null
    }

    @Test(timeout = 60_000) fun aSessionWaitsForTheRealColors(): Unit = runBlocking {
        forgetColors()
        val activity = Robolectric.buildActivity(Activity::class.java).setup().get()
        val controller = TerminalController(activity)
        val session = HostTerminalSession(PreviewTransport(activity, "\u001b[41m \u001b[42m \u001b[0m ".toByteArray()), controller)
        try {
            session.updateSize(80, 24, 8, 16)
            repeat(200) { shadowOf(Looper.getMainLooper()).idle(); yield() }
            TerminalPalette.show(TerminalPalette.Look(TerminalPalette.build(TerminalThemes.byId("nord"))))
            // They change once more while the main thread is busy. The session ends up with these.
            Thread.sleep(200)
            val colors = TerminalPalette.build(TerminalThemes.byId("github_light"))
            TerminalPalette.show(TerminalPalette.Look(colors))
            assertEquals(listOf(colors[1], colors[2], colors[TerminalPalette.BACKGROUND_INDEX]), firstFrame(activity, controller, session))
        } finally {
            session.dispose()
        }
    }

    @Test(timeout = 60_000) fun aSessionClosedWhileItWaitsIsNeverOpened(): Unit = runBlocking {
        val activity = Robolectric.buildActivity(Activity::class.java).setup().get()
        for (known in listOf(true, false)) {
            forgetColors()
            var opened = 0
            val released = AtomicInteger()
            val terminal = object : PreviewTransport(activity) {
                override suspend fun open(kernel: Kernel, op: OperationId, seed: KernelSeed): Admission {
                    opened++
                    return super.open(kernel, op, seed)
                }
                override fun released() { released.incrementAndGet() }
            }
            val session = HostTerminalSession(terminal, TerminalController(activity))
            session.updateSize(80, 24, 8, 16)
            repeat(200) { shadowOf(Looper.getMainLooper()).idle(); yield() }
            if (known) {
                terminal.close()
                TerminalPalette.show(TerminalPalette.Look(TerminalPalette.build(TerminalThemes.byId("nord"))))
            }
            // Without its screen it does not go on waiting for colors that may never come.
            else session.dispose()
            // Once on closing, and once more when what was started is over.
            until("over") { released.get() == 2 }
            assertEquals(0, opened)
            session.dispose()
        }
    }

    /** The settings can be read again after they could not be once, and are followed from then on. */
    @Test(timeout = 60_000) fun settingsThatCannotBeReadAreReadAgain(): Unit = runBlocking {
        fun chosen(id: String) = preferencesOf(stringPreferencesKey("color_scheme_id") to id, booleanPreferencesKey("scheme_follows_theme") to false)
        for (failure in listOf(IOException("full"), IllegalStateException("broken"))) {
            val stored = MutableStateFlow(chosen("nord"))
            var fails = true
            val store = object : DataStore<Preferences> {
                override val data = flow { if (fails) throw failure; emitAll(stored) }
                override suspend fun updateData(transform: suspend (t: Preferences) -> Preferences) = throw failure
            }
            val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
            try {
                forgetColors()
                system(night = false)
                val colors = TerminalColors(app, SettingsStore(app.cacheDir, store), scope)
                // Sessions can start meanwhile.
                until("stand-in") { colors.schemeId.value == "default_light:ink" }
                assertEquals(TerminalPalette.build(TerminalThemes.byId("default_light")), withTimeout(1_000) { TerminalPalette.looks.first() }.colors)
                fails = false
                shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMinutes(1))
                until("read again") { colors.schemeId.value == "nord" }
                stored.value = chosen("dracula")
                until("followed") { colors.schemeId.value == "dracula" }
            } finally {
                scope.cancel()
            }
        }
    }

    /** No page is open and none of the sessions has a view. */
    @Test(timeout = 60_000) fun sessionsOutOfSightChangeWithTheSystem(): Unit = runBlocking {
        system(night = true)
        shows("default")
        val activity = Robolectric.buildActivity(Activity::class.java).setup().get()
        val sample = "\u001b]4;2;#123456\u0007\u001b[41m \u001b[42m \u001b[0m ".toByteArray()
        val shown = List(2) {
            val controller = TerminalController(activity)
            val terminal = PreviewTransport(activity, sample)
            Triple(controller, terminal, HostTerminalSession(terminal, controller).apply { updateSize(80, 24, 8, 16) })
        }
        try {
            until("both ready") { shown.all { (_, _, session) -> session.emulator?.contentVersion?.let { it > 0 } == true } }
            system(night = false)
            app.getSystemService(UiModeManager::class.java).let { shadowOf(it).setContrast(1f) }
            shows("default_light", highContrast = true)
            val colors = TerminalPalette.look.colors
            shadowOf(Looper.getMainLooper()).idle()
            for ((controller, terminal, session) in shown) {
                // The change is on its way by now, and what is queued behind it comes when the engine has it.
                val taken = checkNotNull(terminal.barrier())
                until("taken") { taken.isCompleted }
                assertTrue(taken.await())
                // So the first frame has them, and what the program set for itself.
                assertEquals(listOf(colors[1], 0xFF123456.toInt(), colors[TerminalPalette.BACKGROUND_INDEX]), firstFrame(activity, controller, session))
            }
        } finally {
            shown.forEach { (_, _, session) -> session.dispose() }
            app.getSystemService(UiModeManager::class.java).let { shadowOf(it).setContrast(0f) }
        }
    }
}
