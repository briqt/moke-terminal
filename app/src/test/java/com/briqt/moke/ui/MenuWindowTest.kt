package com.briqt.moke.ui

import android.app.Application
import android.graphics.Rect
import android.os.Looper
import android.view.View
import android.view.ViewGroup
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInWindow
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.dp
import java.time.Duration
import kotlin.math.roundToInt
import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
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
@Config(sdk = [36], application = Application::class, qualifiers = "w400dp-h800dp-mdpi")
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class MenuWindowTest {
    @Test fun aMenuGrowsWhenTheKeyboardLeavesItsWindow() = checkMenu(10, 48)
    @Test fun aShortMenuMovesEvenWhenItsSizeDoesNotChange() = checkMenu(3, 200)
    @Test fun aRemoteRowMenuAlsoFollowsTheVisibleWindow() = checkMenu(3, 200, remote = true)

    private fun checkMenu(items: Int, top: Int, remote: Boolean = false) {
        val frame = Rect(0, 24, 400, 370)
        val paused = ShadowChoreographer.isPaused()
        val delay = ShadowChoreographer.getFrameDelay()
        ShadowChoreographer.setPaused(true)
        ShadowChoreographer.setFrameDelay(Duration.ofMillis(16))
        val activity = Robolectric.buildActivity(ComponentActivity::class.java).setup()
        try {
            val host = object : View(activity.get()) {
                override fun getWindowVisibleDisplayFrame(out: Rect) = out.set(frame)
            }
            lateinit var popup: View
            var anchorBottom = 0
            activity.get().setContent {
                Box(Modifier.offset(y = top.dp).size(48.dp).onGloballyPositioned {
                    anchorBottom = it.positionInWindow().y.roundToInt() + it.size.height
                }) {
                    CompositionLocalProvider(LocalView provides host) {
                        val content: @Composable ColumnScope.() -> Unit = {
                            popup = LocalView.current
                            repeat(items) { MenuItem(text = { Text("Item") }, onClick = {}) }
                        }
                        if (remote) TmuxRowDropdownMenu(true, {}, content)
                        else MokeDropdownMenu(true, {}, content = content)
                    }
                }
            }
            fun render() {
                repeat(24) {
                    Snapshot.sendApplyNotifications()
                    shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(16))
                }
            }
            activity.get().addContentView(host, ViewGroup.LayoutParams(1, 1))
            render()
            val root = popup.rootView
            fun params() = root.layoutParams as WindowManager.LayoutParams
            val firstHeight = params().height
            assertTrue("initial height $firstHeight", firstHeight in 1..frame.height())
            assertTrue("initial position ${params().y}, anchor $anchorBottom", params().y < anchorBottom)
            frame.bottom = 760
            host.viewTreeObserver.dispatchOnGlobalLayout()
            render()
            assertSame(root, popup.rootView)
            assertEquals(items * 48 + 16, params().height)
            assertEquals(anchorBottom, params().y)
        } finally {
            try {
                activity.pause().stop().destroy()
                shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(50))
            } finally {
                ShadowChoreographer.setFrameDelay(delay)
                ShadowChoreographer.setPaused(paused)
            }
        }
    }
}
