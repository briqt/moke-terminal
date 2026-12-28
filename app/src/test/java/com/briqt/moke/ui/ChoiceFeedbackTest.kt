package com.briqt.moke.ui

import android.app.Application
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.os.Looper
import android.provider.Settings
import android.view.View
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.Modifier
import androidx.compose.ui.node.RootForTest
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import com.briqt.moke.ui.theme.MokeTheme
import java.time.Duration
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowChoreographer

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], application = Application::class, qualifiers = "w360dp-h640dp-mdpi")
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class ChoiceFeedbackTest {
    @Test fun selectionIsImmediateAndFillsStayBetweenTheirEndpoints() = checkFills(1f)
    @Test fun zeroDurationUsesTheFinalFillOnTheFirstFrame() = checkFills(0f)

    private fun checkFills(scale: Float) {
        ShadowChoreographer.setPaused(true)
        ShadowChoreographer.setFrameDelay(Duration.ofMillis(16))
        val window = Robolectric.buildActivity(ComponentActivity::class.java).setup()
        val resolver = window.get().contentResolver
        val setting = Settings.Global.ANIMATOR_DURATION_SCALE
        val original = Settings.Global.getString(resolver, setting)
        fun frame() {
            Snapshot.sendApplyNotifications()
            shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(16))
        }
        try {
            Settings.Global.putFloat(resolver, setting, scale)
            lateinit var root: RootForTest
            var selected by mutableIntStateOf(0)
            var tab by mutableIntStateOf(0)
            var options by mutableStateOf(listOf("Key", "Combo"))
            window.get().setContent {
                root = LocalView.current as RootForTest
                MokeTheme(darkTheme = true) {
                    Column(Modifier.background(MaterialTheme.colorScheme.background)) {
                        MokeSegmentedChoices(options, selected, { selected = it })
                        PanelTabs(listOf(Triple(0, "Files", 0), Triple(1, "Forwards", 2)), tab, { tab = it })
                    }
                }
            }
            repeat(2) { frame() }
            fun all(node: SemanticsNode): List<SemanticsNode> = listOf(node) + node.children.flatMap(::all)
            fun choices(): List<SemanticsNode> {
                root.measureAndLayoutForTest()
                root.updateSemanticsForTest()
                return all(root.semanticsOwner.unmergedRootSemanticsNode).filter { SemanticsProperties.Selected in it.config }
            }
            val view = root as View
            val image = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
            // Sample clear of the labels and corners. Use semantic clicks to isolate the fill from the ripple.
            fun fills(nodes: List<SemanticsNode>): List<Int> {
                view.draw(Canvas(image))
                return nodes.map { node ->
                    val bounds = node.boundsInRoot
                    Color.red(image.getPixel(bounds.left.toInt() + 16, bounds.center.y.toInt()))
                }
            }
            val initial = choices()
            val start = fills(initial)
            val end = start.chunked(2).flatMap { it.reversed() }
            assertTrue(initial[1].config[SemanticsActions.OnClick].action!!.invoke())
            assertTrue(initial[3].config[SemanticsActions.OnClick].action!!.invoke())
            assertEquals(1, selected)
            assertEquals(1, tab)
            val samples = List(16) {
                frame()
                val current = choices()
                assertEquals(listOf(false, true, false, true), current.map { it.config[SemanticsProperties.Selected] })
                fills(current)
            }
            assertEquals(end, samples.last())
            for (i in start.indices) {
                val values = samples.map { it[i] }
                if (scale == 0f) assertTrue(values.all { it == end[i] })
                else {
                    val range = minOf(start[i], end[i])..maxOf(start[i], end[i])
                    assertTrue("$values", values.all { it in range } && values.any { it != start[i] && it != end[i] })
                }
            }

            // The slot editor inserts an option before the previous two when switching to swipe actions.
            options = listOf("None", "Key", "Combo")
            selected = 2
            frame()
            assertEquals(listOf(start[1], start[1], start[0]), fills(choices()).take(3))
        } finally {
            window.pause().stop().destroy()
            Settings.Global.putString(resolver, setting, original)
            frame()
        }
    }
}
