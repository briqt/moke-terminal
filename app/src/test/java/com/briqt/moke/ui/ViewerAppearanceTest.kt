package com.briqt.moke.ui

import androidx.compose.ui.graphics.Color
import com.briqt.moke.terminal.FontCatalog
import com.briqt.moke.terminal.TerminalThemes
import com.briqt.moke.terminal.isSafeFontId
import java.io.File
import kotlin.math.abs
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ViewerAppearanceTest {

    private val hexColorRegex = Regex("^#[0-9A-F]{6}$")

    private fun rgbDistance(hexA: String, hexB: String): Int {
        val a = parseArgbHex(hexA)
        val b = parseArgbHex(hexB)
        val dr = abs(((a ushr 16) and 0xFF) - ((b ushr 16) and 0xFF))
        val dg = abs(((a ushr 8) and 0xFF) - ((b ushr 8) and 0xFF))
        val db = abs((a and 0xFF) - (b and 0xFF))
        return dr + dg + db
    }

    @Test
    fun `both defaults and the monochrome owl scheme fall back to the built-in viewer palette`() {
        assertNull(resolveViewerCodePalette(null))
        assertNull(resolveViewerCodePalette(""))
        assertNull(resolveViewerCodePalette(TerminalThemes.DEFAULT_ID))
        assertNull(resolveViewerCodePalette(TerminalThemes.inTone(TerminalThemes.DEFAULT_LIGHT_ID, "paper")))
        assertNull(resolveViewerCodePalette("owl"))
        assertNull(resolveViewerCodePalette("nonexistent_scheme"))
    }

    @Test
    fun `all curated terminal color schemes produce distinct legible syntax and gutter colors`() {
        val curated = TerminalThemes.all.filter { it.id != TerminalThemes.DEFAULT_ID && it.id != TerminalThemes.DEFAULT_LIGHT_ID && it.id != "owl" }
        assertEquals(22, curated.size)

        for (scheme in curated) {
            val palette = resolveViewerCodePalette(scheme.id)
            assertNotNull("Expected palette for ${scheme.id}", palette)
            palette!!
            assertEquals(scheme.id, palette.schemeId)
            assertEquals(scheme.isDark, palette.isDark)

            val hexFields = listOf(
                palette.bg,
                palette.preBg,
                palette.fg,
                palette.gutter,
                palette.comment,
                palette.lifted,
                palette.hairline,
                palette.outline,
                palette.keyword,
                palette.string,
                palette.number,
                palette.type,
                palette.func,
                palette.inserted,
                palette.deleted,
            )
            for (color in hexFields) {
                assertTrue("Invalid hex $color in ${scheme.id}", hexColorRegex.matches(color))
            }

            // Guard against Solarized ansi[8] == bg pitfall: gutter & comments must always stand out from bg.
            assertNotEquals("Gutter equals bg in ${scheme.id}", palette.bg, palette.gutter)
            assertNotEquals("Comment equals bg in ${scheme.id}", palette.bg, palette.comment)
            assertTrue(
                "Gutter contrast too low in ${scheme.id}: ${palette.gutter} vs ${palette.bg}",
                rgbDistance(palette.bg, palette.gutter) >= 80,
            )
            assertTrue(
                "Comment contrast too low in ${scheme.id}: ${palette.comment} vs ${palette.bg}",
                rgbDistance(palette.bg, palette.comment) >= 110,
            )
        }
    }

    private fun contrast(a: String, b: String): Float = contrast(Color(parseArgbHex(a)), Color(parseArgbHex(b)))
    private val grounds = listOf(
        ViewerGround(true, mapOf("bg" to "#0D0D0D", "surface" to "#171717", "ink" to "#EAEAEA", "muted" to "#A0A0A0", "outline" to "#838383")),
        ViewerGround(false, mapOf("bg" to "#F2F2F2", "surface" to "#FBFBFB", "ink" to "#1A1A1A", "muted" to "#535353", "outline" to "#737373")),
    )

    @Test
    fun `high contrast reaches the same levels as in a terminal on every ground`() {
        // Colours are whole numbers, which can fall short of a level by a trace.
        fun check(what: String, ink: String, paper: String, level: Float) {
            val most = maxOf(contrast("#000000", paper), contrast("#FFFFFF", paper))
            assertTrue("$what $ink on $paper is ${contrast(ink, paper)}", contrast(ink, paper) >= minOf(level, most) - .02f)
        }
        val syntax = listOf("keyword", "string", "number", "type", "func", "inserted", "deleted")
        for (ground in grounds) for (scheme in TerminalThemes.all) {
            val json = buildAppearanceJson(ground, "", "", scheme.id, highContrast = true)
            val page = json.getJSONObject("ground")
            val code = json.getJSONObject("palette")
            for (paper in listOf(page.getString("bg"), page.getString("surface"))) {
                check("ink", page.getString("ink"), paper, 18f)
                check("muted", page.getString("muted"), paper, 7f)
                check("outline", page.getString("outline"), paper, 7f)
                // Without a palette code lies on the page, and on blocks of its own in a document.
                if (resolveViewerCodePalette(scheme.id) == null) for (name in syntax) check("${scheme.id} $name", code.getString(name), paper, 7f)
            }
            if (resolveViewerCodePalette(scheme.id) == null) {
                assertEquals(syntax.toSet(), code.keys().asSequence().toSet())
            } else {
                assertEquals(scheme.bg, code.getString("bg"))
                check("${scheme.id} text", code.getString("fg"), scheme.bg, 18f)
                for (name in syntax + "gutter" + "comment") check("${scheme.id} $name", code.getString(name), scheme.bg, 7f)
            }
        }
        // What is readable already stays as it is.
        val dark = buildAppearanceJson(grounds[0], "", "", TerminalThemes.DEFAULT_ID, highContrast = true).getJSONObject("palette")
        assertEquals(viewerSyntaxColors(true).getValue("keyword"), dark.getString("keyword"))
    }

    @Test
    fun `the colours of the page are the ones its style sheet has`() {
        val css = File("src/main/assets/viewer/viewer.css").readText()
        val names = mapOf("inserted" to "ok", "deleted" to "danger")
        val found = Regex("--moke-(default-syn-[a-z]+|ok|danger):\\s*(#[0-9A-Fa-f]{6})").findAll(css).map { it.groupValues[1] to it.groupValues[2].uppercase() }.toList()
        for ((dark, part) in listOf(true to found.take(7), false to found.drop(7)))
            assertEquals(viewerSyntaxColors(dark).mapKeys { (name, _) -> names[name] ?: "default-syn-$name" }, part.toMap())
    }

    @Test
    fun `buildAppearanceJson serializes font ids and null or curated palette`() {
        val defaultJson = buildAppearanceJson(
            ground = ViewerGround(true, mapOf("bg" to "#0D0D0D")),
            primaryFontId = "",
            fallbackFontId = "",
            schemeId = TerminalThemes.DEFAULT_ID,
            highContrast = false,
        )
        assertEquals("dark", defaultJson.getString("theme"))
        assertEquals(FontCatalog.DEFAULT_ID, defaultJson.getString("primaryFontId"))
        assertEquals("", defaultJson.getString("fallbackFontId"))
        assertTrue(defaultJson.isNull("palette"))

        val tokyoJson = buildAppearanceJson(
            ground = ViewerGround(false, mapOf("bg" to "#F2F2F2")),
            primaryFontId = "fira_code",
            fallbackFontId = "maple_mono",
            schemeId = "tokyo_night",
            highContrast = false,
        )
        assertEquals("light", tokyoJson.getString("theme"))
        assertEquals("fira_code", tokyoJson.getString("primaryFontId"))
        assertEquals("maple_mono", tokyoJson.getString("fallbackFontId"))
        val p = tokyoJson.getJSONObject("palette")
        assertEquals("tokyo_night", p.getString("schemeId"))
        assertEquals("#1A1B26", p.getString("bg"))
        assertEquals("#BB9AF7", p.getString("keyword"))
        assertEquals("#9ECE6A", p.getString("string"))
        assertNotEquals(JSONObject.NULL, p)
    }

    @Test
    fun `isSafeFontId accepts catalog and user font IDs and rejects path traversal`() {
        for (spec in FontCatalog.all) {
            assertTrue("Catalog font ${spec.id} must be accepted", isSafeFontId(spec.id))
        }
        assertTrue(isSafeFontId("user_a1b2c3d4"))
        assertTrue(isSafeFontId("custom-font_01"))

        for (bad in listOf("", "   ", ".", "..", "../secret", "a/b", "a\\b", "bad\u0000id", "bad\nid")) {
            assertFalse("Expected unsafe font ID for '$bad'", isSafeFontId(bad))
        }
    }
}
