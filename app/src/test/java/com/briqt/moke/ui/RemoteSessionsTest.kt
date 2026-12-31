package com.briqt.moke.ui

import androidx.compose.runtime.mutableStateOf
import com.briqt.moke.core.uniffi.Destination
import com.briqt.moke.terminal.*
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.cancel
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Test

class RemoteSessionsTest {
    private val server = TmuxServerId(101, 1234, "/private/socket", "boot-a", 456, 7, 8)
    private val rows = listOf("api", "agent", "build").mapIndexed { i, name -> TmuxSession("\$$i", name, 1, if (i == 0) 3 else 1, 100L + i) }

    private fun viewer(
        id: String, inside: TmuxSession? = null, host: String = "host", target: String = "target", epoch: Long = 1, alive: Boolean = true,
        readAt: Long = 0, list: List<TmuxSession> = rows, wanted: TmuxSession? = null, change: TmuxUiState.() -> TmuxUiState = { this },
    ): RemoteViewer {
        val scope = TmuxScope(target, id, epoch)
        val owner = TmuxOwnerProof("nonce", 55, 1000, 44, "/dev/pts/4")
        val presence = when {
            inside != null -> TmuxPresence.Attached(TmuxBinding(scope, owner, TmuxClientId(201, 1200, owner.tty), inside.ref(server)))
            wanted != null -> TmuxPresence.Pending
            else -> TmuxPresence.Shell(owner)
        }
        // One that is on its way was not looked at yet.
        val snapshot = TmuxSnapshot(scope, 1, TmuxObservation(TmuxProbeKind.READY, owner, server, list), verified = true).takeIf { inside != null || wanted == null }
        val destination = (inside ?: wanted)?.let { Destination.Remote(it.ref(server).listKey()) } ?: Destination.Shell
        return RemoteViewer(id, host, scope, alive, TmuxUiState(TmuxPhase.READY, list, snapshot = snapshot, presence = presence, lastBinding = (presence as? TmuxPresence.Attached)?.binding).change(), readAt, wanted?.let { TmuxIntent.Open(it.ref(server)) } ?: TmuxIntent.None, telnet = false, ready = true, destination = destination)
    }
    @Test fun repeatedFailuresAreDistinctAndCancellationReleasesTheSheet() {
        val source = viewer("a", rows[0])
        val target = rows[1].ref(server)
        val held = mutableStateOf(false)
        val scope = CoroutineScope(Dispatchers.Unconfined)
        var suspendRequest = false
        val opener = RemoteOpener(scope, held, { true }) { _, _ ->
            if (suspendRequest) awaitCancellation()
            SessionResult.Failure()
        }
        try {
            opener.open(source, target)
            val first = checkNotNull(opener.failed)
            opener.open(source, target)
            assertNotEquals(first, checkNotNull(opener.failed))
            suspendRequest = true
            opener.open(source, target)
            assertEquals(target, opener.opening)
            assertEquals(true, held.value)
        } finally {
            scope.cancel()
        }
        assertNull(opener.failed)
        assertNull(opener.opening)
        assertEquals(false, held.value)
    }

    @Test fun aListThatComesUpLooksWhereTheOthersAre() {
        val list = viewer("b").state.snapshot
        fun late(host: String = "host", alive: Boolean = true, change: TmuxUiState.() -> TmuxUiState = { this }) =
            viewer("b", wanted = rows[1], host = host, alive = alive) { copy(snapshot = list).change() }
        fun looked(other: RemoteViewer) = listOf(viewer("a", rows[0]), other).toLookAt("a").map { it.id }
        assertEquals("its list may be older than its terminal", listOf("b"), looked(late()))
        for ((case, other) in mapOf(
            "still connecting" to viewer("b", wanted = rows[1]),
            "seen in there" to viewer("b", rows[1], wanted = rows[1]),
            "opened for none" to viewer("b"),
            "ended" to late(alive = false),
            "the same server by another entry" to late(host = "copy"),
            "its host leads elsewhere by now" to late { copy(targetChanged = true) },
        )) assertEquals(case, emptyList<String>(), looked(other))
    }

    @Test fun aRowTellsWhereItIsOpen() {
        val shared = rows[0].copy(clients = 4)
        val viewers = listOf(viewer("a", rows[0], list = listOf(shared) + rows.drop(1)), viewer("b", rows[0]), viewer("c", wanted = rows[1]))
        fun place(row: TmuxSession, front: String?) = viewers.places("a", front)[row]
        assertEquals(RemotePlace(here = true, front = true, elsewhere = 2), place(shared, "a"))
        assertEquals(RemotePlace(here = true, front = false, elsewhere = 2), place(shared, null))
        assertEquals(RemotePlace(here = true, front = false, elsewhere = 1), place(rows[1], "a"))
        assertEquals(RemotePlace(elsewhere = 1), place(rows[2], "a"))
    }
}
