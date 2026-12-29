package com.briqt.moke.terminal

import android.app.Application
import android.app.UiModeManager
import android.content.ComponentCallbacks
import android.content.res.Configuration
import android.os.Build
import com.briqt.moke.data.SettingsStore
import com.briqt.moke.data.ThemeMode
import com.briqt.moke.ui.theme.Tone
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.callbackFlow
import kotlinx.coroutines.flow.catch
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.emitAll
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch

/** What the settings say of the colors of terminals, all read at once so that no mixture of two choices takes effect. */
data class TerminalColorChoice(
    val dark: String = TerminalThemes.DEFAULT_ID,
    val light: String = TerminalThemes.DEFAULT_LIGHT_ID,
    /** Off for those who once chose [dark] for both themes. The settings only turn it on now. */
    val followsTheme: Boolean = true,
    val highContrast: Boolean = false,
    val theme: ThemeMode = ThemeMode.SYSTEM,
    val tone: String = Tone.INK.id,
) {
    fun scheme(inDark: Boolean): String = if (inDark || !followsTheme) dark else light

    internal fun shown(systemDark: Boolean): String {
        val inDark = when (theme) {
            ThemeMode.SYSTEM -> systemDark
            ThemeMode.LIGHT -> false
            ThemeMode.DARK -> true
        }
        return TerminalThemes.inTone(scheme(inDark), tone)
    }
}

/**
 * Decides what [TerminalPalette] has, from the settings and the system. Sessions go on after their page is gone and
 * their programs still ask for colors, so this belongs to the application.
 */
internal class TerminalColors(app: Application, settings: SettingsStore, scope: CoroutineScope) {
    /** Whether the system asks for high contrast by itself. */
    val systemHighContrast: StateFlow<Boolean> = systemHighContrast(app).stateIn(scope, SharingStarted.Eagerly, false)

    private val scheme = MutableStateFlow(TerminalThemes.DEFAULT_ID)
    val schemeId: StateFlow<String> = scheme.asStateFlow()
    private val raised = MutableStateFlow(false)
    val highContrast: StateFlow<Boolean> = raised.asStateFlow()

    init {
        scope.launch {
            combine(lasting(settings.terminalColors), systemDark(app), systemHighContrast) { choice, dark, high ->
                choice.shown(dark) to (choice.highContrast || high)
            }.distinctUntilChanged().collect { (id, high) ->
                TerminalPalette.show(TerminalPalette.Look(TerminalPalette.build(TerminalThemes.byId(id)), high))
                scheme.value = id
                raised.value = high
            }
        }
    }
}

/** Reading the settings ends when it fails. The defaults stand in until it works again. */
private fun lasting(choices: Flow<TerminalColorChoice>): Flow<TerminalColorChoice> = flow {
    while (true) {
        emitAll(choices.catch { emit(TerminalColorChoice()) })
        delay(10_000)
    }
}

private fun systemDark(app: Application): Flow<Boolean> = callbackFlow {
    fun Configuration.dark() = uiMode and Configuration.UI_MODE_NIGHT_MASK == Configuration.UI_MODE_NIGHT_YES
    val changes = object : ComponentCallbacks {
        override fun onConfigurationChanged(newConfig: Configuration) { trySend(newConfig.dark()) }
        @Suppress("OVERRIDE_DEPRECATION")
        override fun onLowMemory() = Unit
    }
    app.registerComponentCallbacks(changes)
    trySend(app.resources.configuration.dark())
    awaitClose { app.unregisterComponentCallbacks(changes) }
}

/** The system settings offer three steps, of which the last is 1. The one between is no high contrast yet. */
private fun systemHighContrast(app: Application): Flow<Boolean> {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.UPSIDE_DOWN_CAKE) return flowOf(false)
    return callbackFlow {
        val modes = app.getSystemService(UiModeManager::class.java)
        val changes = UiModeManager.ContrastChangeListener { trySend(it > 0.5f) }
        modes.addContrastChangeListener(Runnable::run, changes)
        trySend(modes.contrast > 0.5f)
        awaitClose { modes.removeContrastChangeListener(changes) }
    }
}
