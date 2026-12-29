package com.briqt.moke.terminal

import com.briqt.moke.core.uniffi.terminalColorTable
import com.briqt.moke.core.uniffi.terminalPalette
import com.briqt.moke.core.uniffi.terminalSchemes
import com.briqt.moke.ui.theme.Tone

/** The active terminal table, including the color cube, gray ramp and cursor. */
object TerminalPalette {
    const val SIZE = 259
    const val FOREGROUND_INDEX = 256
    const val BACKGROUND_INDEX = 257
    const val CURSOR_INDEX = 258

    private val defaultTable = terminalColorTable(TerminalThemes.DEFAULT_ID, "").toIntArray()

    @Volatile
    private var active: IntArray = defaultTable

    @Volatile
    var highContrast: Boolean = false

    @JvmStatic
    fun defaultColors(): IntArray = defaultTable.copyOf()

    @JvmStatic
    fun current(): IntArray = active.copyOf()

    fun snapshot(): List<Int> = active.toList()

    fun build(scheme: TermColorScheme): IntArray = terminalColorTable(scheme.id, scheme.tone).toIntArray()

    fun apply(scheme: TermColorScheme) {
        active = build(scheme)
    }

    internal fun replaceForTest(colors: IntArray) {
        require(colors.size == SIZE)
        active = colors.copyOf()
    }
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
) {
    fun applyToTerminal() {
        TerminalPalette.apply(this)
    }
}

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
