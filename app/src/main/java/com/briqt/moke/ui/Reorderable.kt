package com.briqt.moke.ui

import androidx.compose.foundation.gestures.detectDragGesturesAfterLongPress
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.itemsIndexed
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.toOffset
import androidx.compose.ui.unit.toSize
import androidx.compose.ui.zIndex

/** A group with a stable key, ordered items, and the label of its header. */
data class ReorderGroup<T>(
    val key: String,
    val items: List<T>,
    val label: String = key,
)

/** The least width of a row, at the usual size of type: what is wider than two of them has two columns. */
private const val COLUMN = 340

/**
 * Collapsible, long-press reorderable grouped list that adapts to multiple columns when wide enough.
 *
 *  - Long-press and drag a group [header] to reorder groups ([onReorderGroups]).
 *  - Long-press and drag an item inside a headered or ungrouped list to reorder within its group ([onReorderItems]),
 *    or release in place for [onItemHold].
 */
@Composable
fun <T> ReorderableGroups(
    groups: List<ReorderGroup<T>>,
    itemKey: (T) -> String,
    onReorderItems: (group: String, items: List<T>) -> Unit,
    onItemHold: (T) -> Unit,
    contentPadding: PaddingValues,
    modifier: Modifier = Modifier,
    collapsed: Set<String> = emptySet(),
    onReorderGroups: (List<String>) -> Unit = {},
    header: (@Composable (group: ReorderGroup<T>, dragging: Boolean, handle: Modifier) -> Unit)? = null,
    footers: Set<String> = emptySet(),
    /** Told whether the rows stand apart, in more than one column. */
    footer: @Composable (group: String, apart: Boolean) -> Unit = { _, _ -> },
    /** The item that is in sight from the start. */
    startAt: String? = null,
    afterGroups: (@Composable () -> Unit)? = null,
    itemContent: @Composable (item: T, dragging: Boolean, handle: Modifier) -> Unit,
) {
    val grid = rememberLazyGridState(remember {
        if (startAt == null) 0 else groups.indexInGrid(startAt, itemKey, collapsed, headed = header != null, footers)
    })
    var working by remember { mutableStateOf(groups) }
    var dragged by remember { mutableStateOf<String?>(null) }
    var offset by remember { mutableStateOf(Offset.Zero) }
    // The gesture outlives recompositions.
    val reorderGroups by rememberUpdatedState(onReorderGroups)
    val reorderItems by rememberUpdatedState(onReorderItems)
    val hold by rememberUpdatedState(onItemHold)
    val currentItemKey by rememberUpdatedState(itemKey)

    // A replacement and its footer must be rendered from the same projection.
    val shownGroups = if (dragged == null) groups else working
    val currentGroups by rememberUpdatedState(groups)

    /** [places] are the keys that [key] may swap with in [of]. */
    fun handle(
        key: String,
        of: String,
        groupDrag: Boolean,
        fullWidth: Boolean,
        places: () -> List<String>,
        move: (fromKey: String, toKey: String) -> Unit,
        drop: (moved: Boolean, startOrder: List<String>) -> Unit,
    ) = Modifier.pointerInput(key, of, groupDrag, fullWidth) {
        var travel = 0f
        var startOrder = emptyList<String>()
        fun end() { dragged = null; offset = Offset.Zero }
        detectDragGesturesAfterLongPress(
            onDragStart = {
                working = currentGroups
                dragged = key
                offset = Offset.Zero
                travel = 0f
                startOrder = working.map { it.key }
            },
            onDragEnd = { drop(travel >= viewConfiguration.touchSlop, startOrder); end() },
            onDragCancel = { end() },
            onDrag = { change, amount ->
                change.consume()
                travel += amount.getDistance()
                val shown = grid.layoutInfo
                val moveX = shown.maxSpan > 1 && !fullWidth
                // Full-width rows and single-column rows only move vertically.
                offset += if (moveX) amount else Offset(0f, amount.y)
                val own = shown.visibleItemsInfo.firstOrNull { it.key == key } ?: return@detectDragGesturesAfterLongPress
                val middle = Rect(own.offset.toOffset() + offset, own.size.toSize()).center
                val order = places()
                val target = shown.visibleItemsInfo.firstOrNull { info ->
                    if (info.key == key || info.key !in order) return@firstOrNull false
                    val rect = Rect(info.offset.toOffset(), info.size.toSize())
                    if (fullWidth) middle.y >= rect.top && middle.y < rect.bottom else rect.contains(middle)
                } ?: return@detectDragGesturesAfterLongPress
                move(key, target.key as String)
                // Re-anchor under the finger after swapping slots.
                offset += if (moveX) (own.offset - target.offset).toOffset()
                    else Offset(0f, (own.offset.y - target.offset.y).toFloat())
            },
        )
    }

    val aside by remember { derivedStateOf { grid.layoutInfo.maxSpan > 1 } }
    // What takes the whole width lines up with the rows of several columns.
    val beside = if (aside) Modifier.padding(start = 4.dp, end = 4.dp, bottom = 8.dp) else Modifier
    val lifted = { key: String ->
        if (key == dragged) Modifier.zIndex(1f).graphicsLayer { translationX = offset.x; translationY = offset.y } else Modifier
    }
    LazyVerticalGrid(
        columns = GridCells.Adaptive((COLUMN * LocalDensity.current.fontScale).dp),
        state = grid,
        modifier = modifier,
        contentPadding = contentPadding,
    ) {
        shownGroups.forEach { group ->
            if (header != null) {
                val key = headerKeyOf(group.key)
                item(key = key, span = { GridItemSpan(maxLineSpan) }) {
                    Box(lifted(key)) {
                        header(group, key == dragged, handle(
                            key = key,
                            of = group.key,
                            groupDrag = true,
                            fullWidth = true,
                            places = { working.map { headerKeyOf(it.key) } },
                            move = { fromKey, toKey ->
                                val anchors = working.map { headerKeyOf(it.key) }
                                working = working.moved(anchors.indexOf(fromKey), anchors.indexOf(toKey))
                            },
                            drop = { moved, startOrder ->
                                val next = working.map { it.key }
                                if (moved && next != startOrder) reorderGroups(next)
                            },
                        ))
                    }
                }
            }
            if (header == null || group.key !in collapsed) {
                itemsIndexed(group.items, key = { _, item -> itemKey(item) }) { index, item ->
                    val key = itemKey(item)
                    fun siblings() = working.first { it.key == group.key }.items
                    val dragHandle = handle(
                        key = key,
                        of = group.key,
                        groupDrag = false,
                        fullWidth = false,
                        places = { siblings().map(currentItemKey) },
                        move = { fromKey, toKey ->
                            working = working.map { g ->
                                if (g.key != group.key) g else {
                                    val from = g.items.indexOfFirst { currentItemKey(it) == fromKey }
                                    val to = g.items.indexOfFirst { currentItemKey(it) == toKey }
                                    if (from >= 0 && to >= 0 && from != to) g.copy(items = g.items.moved(from, to)) else g
                                }
                            }
                        },
                        drop = { moved, _ -> if (moved) reorderItems(group.key, siblings()) else hold(item) },
                    )
                    Box(beside.then(lifted(key))) {
                        SegmentSlot(first = aside || index == 0, last = aside || index == group.items.lastIndex && group.key !in footers) {
                            itemContent(item, key == dragged, dragHandle)
                        }
                    }
                }
                if (group.key in footers) item(key = "\u0000footer:" + group.key, span = { GridItemSpan(maxLineSpan) }) {
                    Box(beside) { footer(group.key, aside) }
                }
            }
        }
        if (afterGroups != null) item(span = { GridItemSpan(maxLineSpan) }) {
            Box(beside.padding(top = 8.dp)) { afterGroups() }
        }
    }
}

/** Where [item] comes in the one column of a sheet, less one, so that it is seen that there is more before it. */
internal fun <T> List<ReorderGroup<T>>.indexInGrid(
    item: String, itemKey: (T) -> String, collapsed: Set<String>, headed: Boolean, footers: Set<String> = emptySet(),
): Int {
    var before = 0
    forEach { group ->
        if (headed) before++
        if (!headed || group.key !in collapsed) {
            val at = group.items.indexOfFirst { itemKey(it) == item }
            if (at >= 0) return (before + at - 1).coerceAtLeast(0)
            before += group.items.size + if (group.key in footers) 1 else 0
        }
    }
    return 0
}

private fun <T> List<T>.moved(from: Int, to: Int): List<T> = toMutableList().apply { add(to, removeAt(from)) }

// Control-prefixed grid keys never collide with UUID item keys and remain Bundle-safe.
private const val GROUP_HEADER_PREFIX = "\u0000moke-hdr\u0000"
internal fun headerKeyOf(group: String): String = GROUP_HEADER_PREFIX + group
