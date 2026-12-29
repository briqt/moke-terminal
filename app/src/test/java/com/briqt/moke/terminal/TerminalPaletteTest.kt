package com.briqt.moke.terminal

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Test

class TerminalPaletteTest {
    private fun loadGolden(): Map<String, IntArray> {
        val stream = checkNotNull(javaClass.getResourceAsStream("palette-golden.txt")) {
            "Missing palette-golden.txt test resource"
        }
        return stream.bufferedReader(Charsets.UTF_8).useLines { lines ->
            lines.filter { it.isNotBlank() }.associate { line ->
                val parts = line.trim().split(' ')
                val id = parts.first()
                val colors = IntArray(parts.size - 1) { idx ->
                    parts[idx + 1].toLong(16).toInt()
                }
                assertEquals("Golden palette size for $id", TerminalPalette.SIZE, colors.size)
                id to colors
            }
        }
    }

    @Test
    fun defaultAndBuiltInThemesMatchFrozen259ColorTables() {
        val golden = loadGolden()
        assertEquals(
            setOf("initial") + TerminalThemes.all.map { it.id },
            golden.keys,
        )

        val defaultColors = TerminalPalette.build(TerminalThemes.byId(TerminalThemes.DEFAULT_ID)).toIntArray()
        assertArrayEquals("initial default palette", golden.getValue("initial"), defaultColors)
        assertEquals(0xFF73AEF8.toInt(), defaultColors[4])
        assertEquals(0xFFFFFFFF.toInt(), defaultColors[TerminalPalette.CURSOR_INDEX])

        for (scheme in TerminalThemes.all) {
            val expected = assertNotNull("Missing golden entry for ${scheme.id}", golden[scheme.id])
                .let { golden.getValue(scheme.id) }
            assertEquals("build(${scheme.id})", expected.toList(), TerminalPalette.build(scheme))
        }
    }

    @Test
    fun bothDefaultSidesFollowTheToneAndUseNeutralCursors() {
        fun cursor(id: String) = TerminalPalette.build(TerminalThemes.byId(id))[TerminalPalette.CURSOR_INDEX]
        assertEquals(0xFF000000.toInt(), cursor(TerminalThemes.DEFAULT_LIGHT_ID))
        assertEquals(0xFFFFFFFF.toInt(), cursor(TerminalThemes.DEFAULT_ID))

        val dark = TerminalThemes.byId(TerminalThemes.inTone("default", "paper"))
        val light = TerminalThemes.byId(TerminalThemes.inTone("default_light", "paper"))
        assertEquals("#0E0D0B", dark.bg)
        assertEquals("#FEFDFB", light.bg)
        assertEquals(0xFF0E0D0B.toInt(), TerminalPalette.build(dark)[TerminalPalette.BACKGROUND_INDEX])
        assertEquals(0xFFFEFDFB.toInt(), TerminalPalette.build(light)[TerminalPalette.BACKGROUND_INDEX])
        assertEquals("xterm", TerminalThemes.inTone("xterm", "paper"))
        assertEquals("default", TerminalThemes.byId("missing").id)
    }
}
