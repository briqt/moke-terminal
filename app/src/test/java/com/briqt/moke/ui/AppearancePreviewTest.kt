package com.briqt.moke.ui

import android.app.Activity
import android.graphics.Bitmap
import android.graphics.Canvas
import android.os.Looper
import androidx.test.core.app.ApplicationProvider
import com.briqt.moke.MokeApplication
import com.briqt.moke.terminal.HostTerminalSession
import com.briqt.moke.terminal.KernelScreen
import com.briqt.moke.terminal.PreviewTransport
import com.briqt.moke.terminal.TerminalController
import com.briqt.moke.terminal.TerminalPalette
import com.briqt.moke.terminal.TerminalThemes
import com.briqt.moke.terminal.backgrounds
import com.briqt.moke.terminal.inks
import com.termux.view.DrawSource
import com.termux.view.TerminalView
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.yield
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], application = MokeApplication::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class AppearancePreviewTest {

    @After fun finishApplication() = finishTerminalApplication()

    private var detail: () -> String = { "" }
    private suspend fun until(label: String, condition: () -> Boolean) {
        val limit = System.nanoTime() + 20_000_000_000L
        while (!condition()) {
            check(System.nanoTime() < limit) { label + ": " + detail() }
            shadowOf(Looper.getMainLooper()).idle()
            yield()
        }
    }

    /** Sixteen colors that differ from each other and from the default background. */
    private fun palette(base: Int) {
        val colors = TerminalPalette.look.colors.toMutableList()
        for (i in 0..15) colors[i] = 0xFF000000.toInt() or (base + i * 0x0A0B0C)
        colors[TerminalPalette.BACKGROUND_INDEX] = 0xFF010203.toInt()
        colors[TerminalPalette.FOREGROUND_INDEX] = 0xFFFEFDFC.toInt()
        TerminalPalette.show(TerminalPalette.Look(colors))
    }

    /** The drawn frame shows the sample's text and both bands in the current palette, in its own width. */
    private fun shown(screen: KernelScreen): Boolean {
        val frame = screen.drawn ?: return false
        if (frame.columns() != screen.columns || frame.firstRow() != 0) return false
        val lines = screen.visibleText(0).lines()
        if (lines.take(5) != listOf("user@host:~/app\$ ls", "src  README.md  deploy.sh  笔记.md",
                "if x >= 0 && x != n { }  你好 0O1lI", "", "")) return false
        val colors = TerminalPalette.look.colors
        val background = colors[TerminalPalette.BACKGROUND_INDEX]
        fun band(first: Int) = listOf(background) + (first until first + 8).flatMap { listOf(colors[it], colors[it]) }
        return backgrounds(frame, 3, 17) == band(0) && backgrounds(frame, 4, 17) == band(8)
    }

    @Test(timeout = 60_000)
    fun previewRedrawsInEveryWidthAndFollowsPaletteAndCursor(): Unit = runBlocking {
        val activity = Robolectric.buildActivity(Activity::class.java).setup().get()
        val controller = TerminalController(activity)
        val view = TerminalView(activity, null)
        val preview = PreviewTransport(activity)
        val session = HostTerminalSession(preview, controller)
        val image = Bitmap.createBitmap(2400, 600, Bitmap.Config.ARGB_8888)
        fun draw() = view.draw(Canvas(image))
        // Those of the settings are not to come later than the ones of the test.
        val app = ApplicationProvider.getApplicationContext<MokeApplication>()
        until("the colors of the settings") { TerminalPalette.look == TerminalPalette.Look(TerminalPalette.build(TerminalThemes.byId(app.terminalColors.schemeId.value))) }
        palette(0x102030)
        try {
            controller.view = view
            view.setTerminalViewClient(controller)
            view.setTextSize(16)
            view.layout(0, 0, 2400, 600)
            view.attachSession(session)
            val screen = session.emulator as KernelScreen
            detail = {
                val frame = screen.drawn
                "columns ${screen.columns}, drawn ${frame?.columns()} from ${frame?.firstRow()}: ${screen.visibleText(0).lines().take(5)}"
            }
            until("sample drawn") { draw(); shown(screen) }
            assertEquals(DrawSource.BLOCK, screen.drawn!!.cursorShape())
            assertEquals(4 to 17, screen.drawn!!.cursorRow() to screen.drawn!!.cursorColumn())

            val columns = screen.columns
            view.setTextSize(24)
            until("sample drawn in the new width") { draw(); screen.columns != columns && shown(screen) }
            assertNotEquals(columns, screen.columns)

            palette(0x405060)
            until("sample drawn in the new palette") { draw(); shown(screen) }

            // The file names are in the usual color.
            fun ink() = screen.drawn?.let { inks(it, 1, 6)[5] }
            val gray = TerminalPalette.look.colors.toMutableList().also { it[TerminalPalette.FOREGROUND_INDEX] = 0xFF808080.toInt() }
            TerminalPalette.show(TerminalPalette.Look(gray))
            until("gray text") { draw(); ink() == gray[TerminalPalette.FOREGROUND_INDEX] }
            TerminalPalette.show(TerminalPalette.Look(gray, highContrast = true))
            until("the same text with high contrast") { draw(); ink()!! and 0xFF > 0xE0 }

            controller.cursorStyle = DrawSource.UNDERLINE
            screen.setCursorStyle()
            until("new cursor shape drawn") { draw(); screen.drawn?.cursorShape() == DrawSource.UNDERLINE }
        } finally {
            session.dispose()
        }
    }
}
