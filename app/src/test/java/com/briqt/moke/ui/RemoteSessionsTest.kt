package com.briqt.moke.ui

import com.briqt.moke.core.uniffi.RemoteStatus
import com.briqt.moke.terminal.*
import org.junit.Assert.assertEquals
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
        return RemoteViewer(id, host, scope, alive, TmuxUiState(TmuxPhase.READY, list, snapshot = snapshot, presence = presence, lastBinding = (presence as? TmuxPresence.Attached)?.binding).change(), readAt, wanted?.let { TmuxIntent.Open(it.ref(server)) } ?: TmuxIntent.None, persistent = true, telnet = false, ready = true)
    }
    private fun told(vararg viewers: RemoteViewer, front: String? = "a") =
        remoteSessions(viewers.toList(), front).map { it.source?.id to it.unopened.map(TmuxSession::name) }

    @Test fun whatIsNotOpenIsLeftOver() {
        assertEquals(listOf("a" to listOf("agent", "build")), told(viewer("a", rows[0])))
        assertEquals(listOf("a" to listOf("build")), told(viewer("a", rows[0]), viewer("b", rows[1])))
        assertEquals(listOf("a" to emptyList<String>()), told(viewer("a", rows[0]), viewer("b", rows[1]), viewer("c", rows[2])))
        // The connection to it was lost, so it is there to be opened again.
        assertEquals(listOf("a" to listOf("agent", "build")), told(viewer("a", rows[0]), viewer("b", rows[1], alive = false)))
    }

    @Test fun aNameSaysNothingAboutWhichOneIsOpen() {
        val renamed = rows.map { if (it == rows[0]) it.copy(name = "renamed") else it }
        assertEquals(listOf("a" to listOf("agent", "build")), told(viewer("a", rows[0], list = renamed)))
        val again = rows.map { if (it == rows[0]) it.copy(created = 999) else it }
        assertEquals(listOf("a" to listOf("api", "agent", "build")), told(viewer("a", rows[0], list = again)))
    }

    @Test fun oneThatIsOnItsWayIsNotOfferedAgain() {
        assertEquals(listOf("a" to listOf("build")), told(viewer("a", rows[0]), viewer("b", wanted = rows[1])))
        // Its page was left before anybody looked, or the look failed.
        val unseen = viewer("b", wanted = rows[1]) { copy(presence = TmuxPresence.Unknown()) }
        assertEquals(listOf("a" to listOf("build")), told(viewer("a", rows[0]), unseen))
        // Once there was a list it is in what the list says. The kernel goes on expecting it if it never got there.
        val list = viewer("b").state.snapshot
        for (presence in listOf(TmuxPresence.Pending, TmuxPresence.Unknown(), viewer("b").state.presence)) {
            val astray = viewer("b", wanted = rows[1]) { copy(presence = presence, snapshot = list?.copy(verified = presence == TmuxPresence.Pending)) }
            assertEquals("$presence", listOf("a" to listOf("agent", "build")), told(viewer("a", rows[0]), astray))
        }
    }

    @Test fun restoreAndOpenReserveTheSameRowBeforeTheFirstRead() {
        val pending = viewer("b", wanted = rows[1])
        val restore = pending.copy(intent = TmuxIntent.Restore(rows[1].name, server.socketPath))
        val source = viewer("a", rows[0])
        assertEquals(told(source, pending), told(source, restore))
        assertEquals(listOf("a" to listOf("agent", "build")), told(source, restore.copy(state = viewer("b").state)))
    }

    @Test fun onlyRecoverableFailuresOfferRetry() {
        for ((reason, status) in listOf(
            TmuxUnknownReason.UNSUPPORTED to RemoteStatus.UNSUPPORTED,
            TmuxUnknownReason.RECONNECT_REQUIRED to RemoteStatus.RECONNECT_REQUIRED,
            TmuxUnknownReason.UNAVAILABLE to RemoteStatus.FAILED,
        )) {
            val failed = viewer("a") { copy(phase = TmuxPhase.ERROR, presence = TmuxPresence.Unknown(reason)) }
            val result = remoteSessions(listOf(failed), "a").single()
            assertEquals(status, result.section.status)
            assertEquals(status == RemoteStatus.FAILED, result.section.canRetry)
            assertEquals(rows, result.unopened)
        }
    }

    @Test fun aHostThatLeadsElsewhereByNowTurnsToNothing() {
        fun TmuxUiState.moved() = copy(targetChanged = true)
        val here = viewer("a", rows[0])
        for (there in listOf(viewer("b", rows[1]) { moved() }, viewer("b", wanted = rows[1]) { moved() })) {
            assertEquals(listOf("a" to listOf("agent", "build")), told(here, there))
        }
        // What it lists can still be managed, and it knows where it is itself.
        val moved = viewer("a", rows[0]) { moved() }
        val coming = viewer("b", wanted = rows[1])
        assertEquals(RemotePlace(here = true, elsewhere = 2), listOf(moved, coming).places(moved.id, null)[rows[0]])
        assertEquals(RemotePlace(elsewhere = 1), listOf(moved, coming).places(moved.id, null)[rows[1]])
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

    @Test fun theSessionInFrontTellsAndOtherwiseTheLastThatAsked() {
        val old = viewer("a", rows[0], readAt = 1)
        val new = viewer("b", rows[1], readAt = 2, list = rows + TmuxSession("\$9", "new", 1, 1, 900))
        assertEquals(listOf("b" to listOf("build", "new")), told(old, new, front = null))
        assertEquals(listOf("a" to listOf("build")), told(old, new, front = "a"))
        assertEquals(listOf("c" to listOf("api", "build")), told(viewer("c", readAt = 3), new, front = "c"))
    }

    @Test fun aLongHostKeepsBothEndsAndTheTranslatedText() {
        for (pattern in listOf("%1\$s suffix", "prefix %1\$s")) {
            val label = fitRemoteTitle("😀abcdefghij😀", pattern) { it.length <= 12 }
            assertEquals(pattern.replace("%1\$s", "😀…😀"), label)
        }
    }

    @Test fun onlyWhatCanBeTurnedToCountsAsOpen() {
        // A choice connects anew from another entry, another target or another network, so it cannot hide an unopened row.
        val here = viewer("a", rows[0])
        for (other in listOf(viewer("b", rows[1], host = "copy"), viewer("b", rows[1], target = "other"), viewer("b", rows[1], epoch = 2)))
            assertEquals(listOf("a" to listOf("agent", "build")), told(here, other, front = "a"))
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
