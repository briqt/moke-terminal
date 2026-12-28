package com.briqt.moke.ui

import com.briqt.moke.core.uniffi.*
import org.junit.Assert.assertEquals
import org.junit.Test

class ListProjectionTest {
    @Test fun groupedDragUsesCurrentMembersAndDisplayedOrder() {
        val ids = listOf("a", "b", "c", "d")
        val rows = listOf("x", "y", "x", "y").mapIndexed { index, label ->
            ListedSession(label, SessionListRow(label, "", "", null, null, null, 0, index.toLong()), 0, false, Destination.Shell, null)
        }
        val sorted = sessionList(rows, SessionGrouping.HOST, SessionSort.UPDATED, emptyList(), emptyList()).list
        val x = sorted.groups(ids).first()
        assertEquals(listOf("c", "a"), x.items)
        val drag = listOf("d", "a", "gone", "c")
        assertEquals(listOf("a", "c", "d", "b"), sorted.dragOrder(ids, x.key, drag))
        val manual = sessionList(rows, SessionGrouping.HOST, SessionSort.MANUAL, emptyList(), emptyList()).list
        assertEquals(ids, manual.dragOrder(ids, x.key, drag))
        assertEquals(ids, manual.dragOrder(ids, "gone", drag))
    }
}
