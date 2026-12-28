package com.briqt.moke.ui

import android.graphics.Rect
import android.view.View
import android.view.ViewTreeObserver
import androidx.compose.material3.DropdownMenuPopupPositionProvider
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.window.PopupPositionProvider

@Composable
internal fun rememberMenuWindow(position: PopupPositionProvider): MenuWindow {
    val host = LocalView.current
    return remember(host, position) { MenuWindow(host, position) }
}

/**
 * Taking focus can dismiss the keyboard without moving the anchor. The popup then needs
 * both a fresh measure against the host's visible frame and a new position, even when
 * a short menu still measures exactly the same.
 */
internal class MenuWindow(
    private val host: View,
    private val position: PopupPositionProvider,
) : DropdownMenuPopupPositionProvider {
    private var visible by mutableStateOf<IntRect?>(null)

    override val transformOrigin: TransformOrigin
        get() = (position as? DropdownMenuPopupPositionProvider)?.transformOrigin ?: TransformOrigin.Center

    @Composable
    fun Observe() {
        val popup = LocalView.current
        DisposableEffect(this, popup) {
            val observer = host.viewTreeObserver
            val frame = Rect()
            val screen = IntArray(2)
            val window = IntArray(2)
            val listener = ViewTreeObserver.OnGlobalLayoutListener {
                host.getWindowVisibleDisplayFrame(frame)
                if (frame.isEmpty) return@OnGlobalLayoutListener
                host.getLocationOnScreen(screen)
                host.getLocationInWindow(window)
                frame.offset(window[0] - screen[0], window[1] - screen[1])
                val next = IntRect(frame.left, frame.top, frame.right, frame.bottom)
                if (next != visible) {
                    visible = next
                    popup.rootView.requestLayout()
                }
            }
            observer.addOnGlobalLayoutListener(listener)
            listener.onGlobalLayout()
            onDispose {
                if (observer.isAlive) observer.removeOnGlobalLayoutListener(listener)
                visible = null
            }
        }
    }

    override fun calculatePosition(
        anchorBounds: IntRect,
        windowSize: IntSize,
        layoutDirection: LayoutDirection,
        popupContentSize: IntSize,
    ): IntOffset {
        // Popup observes state read here. The anchor uses window coordinates but the
        // position provider expects an available rectangle starting at the origin.
        val bounds = visible ?: return position.calculatePosition(anchorBounds, windowSize, layoutDirection, popupContentSize)
        return bounds.topLeft + position.calculatePosition(
            anchorBounds.translate(-bounds.topLeft), bounds.size, layoutDirection, popupContentSize,
        )
    }
}
