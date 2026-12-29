package com.briqt.moke.terminal

import com.briqt.moke.core.uniffi.terminalColorTable
import com.briqt.moke.core.uniffi.terminalPalette
import com.briqt.moke.core.uniffi.terminalSchemes
import com.briqt.moke.ui.theme.Tone
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.filterNotNull

/** What every terminal is drawn with, and what its programs are told when they ask. [TerminalColors] decides it. */
object TerminalPalette {
    const val SIZE = 259
    const val FOREGROUND_INDEX = 256
    const val BACKGROUND_INDEX = 257
    const val CURSOR_INDEX = 258

    /** [colors] is the whole table, with the color cube, the grays and the cursor. High contrast is applied on drawing only, and programs are not told of it. */
    data class Look(val colors: List<Int>, val highContrast: Boolean = false)

    private val state = MutableStateFlow<Look?>(null)
    /** Starts with the first one that is known, not with a stand-in. */
    val looks: Flow<Look> = state.filterNotNull()
    val look: Look get() = state.value ?: Look(build(TerminalThemes.byId(TerminalThemes.DEFAULT_ID)))

    fun show(look: Look) {
        require(look.colors.size == SIZE)
        state.value = look
    }

    fun build(scheme: TermColorScheme): List<Int> = terminalColorTable(scheme.id, scheme.tone)
}

/** A scheme for swatches and the file viewer. The kernel supplies the actual drawing table. */
data class TermColorScheme(
    val id: String,
    val name: String,
    val isDark: Boolean,
    val bg: String,
    val fg: String,
    val accent: String,
    val ansi: List<String>,
    val tone: String = "",
)

object TerminalThemes {
    const val DEFAULT_ID = "default"
    const val DEFAULT_LIGHT_ID = "default_light"

    val schemes = terminalSchemes()

    private fun hex(rgb: UInt) = "#" + rgb.toString(16).padStart(6, '0').uppercase()

    private fun scheme(id: String, name: String, dark: Boolean, tone: String = ""): TermColorScheme {
        val p = terminalPalette(id, tone)
        return TermColorScheme(id, name, dark, hex(p.bg), hex(p.fg), hex(p.ansi[6]), p.ansi.map(::hex), tone)
    }

    val all: List<TermColorScheme> = buildList {
        for (pair in schemes.pairs) {
            add(scheme(pair.dark, pair.name, true))
            add(scheme(pair.light, pair.name, false))
        }
        for (extra in schemes.more) add(scheme(extra.id, extra.name, true))
    }

    fun inTone(id: String, tone: String): String =
        if (id == DEFAULT_ID || id == DEFAULT_LIGHT_ID) "$id:${Tone.of(tone).id}" else id

    fun byId(id: String?): TermColorScheme {
        val base = id?.substringBefore(':')
        val found = all.firstOrNull { it.id == base } ?: all.first()
        val tone = id?.substringAfter(':', "").orEmpty()
        return if (tone.isEmpty() || (found.id != DEFAULT_ID && found.id != DEFAULT_LIGHT_ID)) found
        else scheme(found.id, found.name, found.isDark, tone)
    }
}
