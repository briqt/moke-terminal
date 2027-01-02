package com.briqt.moke.ui

import androidx.activity.ComponentActivity
import androidx.test.core.app.ApplicationProvider
import com.briqt.moke.MokeApplication
import com.briqt.moke.R
import com.briqt.moke.core.uniffi.Block
import com.briqt.moke.core.uniffi.StoreCall
import com.briqt.moke.core.uniffi.StoreReply
import com.briqt.moke.core.uniffi.Destination
import com.briqt.moke.core.uniffi.Kernel
import com.briqt.moke.core.uniffi.SessionRowText
import com.briqt.moke.core.uniffi.SessionTmuxPresence
import com.briqt.moke.core.uniffi.TmuxAction
import com.briqt.moke.core.uniffi.TmuxAnswer
import com.briqt.moke.core.uniffi.TmuxClaim
import com.briqt.moke.core.uniffi.TmuxEffect
import com.briqt.moke.core.uniffi.TmuxInput
import com.briqt.moke.core.uniffi.TmuxOutcome
import com.briqt.moke.core.uniffi.TmuxReady
import com.briqt.moke.core.uniffi.TmuxScope
import com.briqt.moke.core.uniffi.TmuxTask
import com.briqt.moke.core.uniffi.TmuxView
import com.briqt.moke.data.GroupBy
import com.briqt.moke.data.Host
import com.briqt.moke.data.RemoteCloseAction
import com.briqt.moke.terminal.SessionResult
import com.briqt.moke.terminal.selectionFor
import com.briqt.moke.data.HostProtocol
import com.briqt.moke.data.SessionPersistence
import com.briqt.moke.data.StoreResult.Saved
import com.briqt.moke.data.TmuxTargetStamp
import com.briqt.moke.data.summary
import com.briqt.moke.localized
import com.briqt.moke.terminal.KernelTmuxBackend
import com.briqt.moke.terminal.KernelHost
import com.briqt.moke.terminal.RefusedTransport
import com.briqt.moke.terminal.TerminalAlerts
import com.briqt.moke.terminal.TermSession
import com.briqt.moke.terminal.TmuxIntent
import com.briqt.moke.terminal.TmuxPresence
import com.briqt.moke.terminal.attachedFrame
import com.briqt.moke.terminal.core
import com.briqt.moke.terminal.ref
import java.util.concurrent.ConcurrentHashMap
import kotlin.coroutines.Continuation
import kotlin.coroutines.intrinsics.startCoroutineUninterceptedOrReturn
import kotlinx.coroutines.async
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements
import org.robolectric.annotation.RealObject
import org.robolectric.shadow.api.Shadow
import org.robolectric.shadows.ShadowToast
import org.robolectric.util.ReflectionHelpers.ClassParameter

/** Let the real backend handle route checks and reuse. Only reads of the server are simulated.
 * A resumed call comes back through the shadow with just its continuation. */
internal fun observeSession(
    real: KernelTmuxBackend, kernel: Kernel?, task: TmuxTask?, next: Continuation<Unit>,
    gate: CompletableDeferred<Unit>? = null, response: (TmuxEffect.Observe) -> String?,
): Any? {
    val look = task?.effect as? TmuxEffect.Observe
    if (kernel == null || look == null) return Shadow.directlyOn<Any?, KernelTmuxBackend>(real, KernelTmuxBackend::class.java, "execute",
        ClassParameter.from(Kernel::class.java, kernel), ClassParameter.from(TmuxTask::class.java, task), ClassParameter.from(Continuation::class.java, next))
    val answering: suspend () -> Unit = {
        gate?.await()
        val claimed = kernel.tmuxClaim(task.id, null) as? TmuxClaim.Claimed
        val output = claimed?.let { response(look) }
        kernel.tmuxAnswer(task.id, claimed?.execution, if (output == null) TmuxAnswer.Failed else TmuxAnswer.Output(output))
    }
    return answering.startCoroutineUninterceptedOrReturn(next)
}

/**
 * A server with some sessions. Which of them a connection is in is up to the test. The kernel opens a connection only to
 * a server that another one has proven to be at, which none is here, so that this is made up as well. All else is real.
 */
@Implements(KernelTmuxBackend::class, isInAndroidSdk = false)
internal class ServerWithSessions {
    companion object {
        @Volatile var names = listOf<String>()
        /** By connection. One that is not here is in a plain shell. */
        val inside = ConcurrentHashMap<String, String>()
        /** Connections that are gone. Nothing can be learned over them, not even that the user left the session. */
        val lost: MutableSet<String> = ConcurrentHashMap.newKeySet()
        val windows = ConcurrentHashMap<String, Int>()
        /** Holds back the answer that a session was opened, which is there by then. */
        @Volatile var reject = false
        @Volatile var gate: CompletableDeferred<Unit>? = null
        /** The names that new ones were asked for with. */
        val asked = mutableListOf<String>()
        /** Holds back what a look finds. */
        @Volatile var looking: CompletableDeferred<Unit>? = null
        @Volatile var failReads = false
        /** What a program calls itself there. */
        val titles = ConcurrentHashMap<String, String>()
        fun answer(request: String, connection: String): String {
            val (before, after) = attachedFrame(request).trimEnd().lines().partition { "|CLIENT_PANE|" !in it && "|KIND|" !in it && "|END|" !in it }
            val sessions = names.mapIndexed { i, name -> "__MOKE_TMUX_V1__|SESSION|\$$i|${1000 + i}|${windows[name] ?: 1}|${inside.values.count { it == name }}|$name" }
            val doing = names.withIndex().filter { titles.containsKey(it.value) }.map { (i, name) -> "__MOKE_TMUX_V1__|SESSION_PANE|\$$i|${1000 + i}|${titles[name]}|/work|node" }
            val at = names.indexOf(inside[connection])
            val rest = after.filter { at >= 0 || "|CLIENT_PANE|" !in it }.map { it.replace("|\$0|1000|", "|\$$at|${1000 + at}|") }
            return (before.filter { "|SESSION|" !in it } + sessions + doing + rest).joinToString("\n", postfix = "\n")
        }
    }
    @RealObject private lateinit var real: KernelTmuxBackend
    @Implementation
    fun request(source: TmuxScope, action: TmuxAction, waiterOnly: Boolean, next: Continuation<TmuxOutcome>): Any? {
        val target = (action as? TmuxAction.Select)?.selection?.session
        val new = (action as? TmuxAction.Create)?.name?.also { asked += it }
        // A takeover always opens a connection, even when another client is still attached. One that is gone is not opened.
        if (new == null && (target == null || target.name !in names || !action.takeOver && target.name in inside.values)) return Shadow.directlyOn<Any?, KernelTmuxBackend>(real, KernelTmuxBackend::class.java, "request",
            ClassParameter.from(TmuxScope::class.java, source), ClassParameter.from(TmuxAction::class.java, action),
            ClassParameter.from(Boolean::class.javaPrimitiveType, waiterOnly), ClassParameter.from(Continuation::class.java, next))
        val sessions = ApplicationProvider.getApplicationContext<MokeApplication>().sessions
        val from = checkNotNull(sessions.sessions.value.find { it.connectionId == source.connectionId })
        val intent = if (action is TmuxAction.Select) TmuxIntent.Open(action.selection.session.ref(), action.takeOver) else TmuxIntent.None
        val plan = sessions.openings[from.scopeKey]
        val destination = sessions.open(from.host, networkEpoch = 0, tmuxIntent = intent, inPlaceOf = plan?.old, staged = plan != null)
        plan?.staged = destination
        val opened = TmuxOutcome.Session(destination.connectionId)
        val telling: suspend () -> TmuxOutcome = { gate?.await(); if (reject) TmuxOutcome.Rejected else opened }
        return telling.startCoroutineUninterceptedOrReturn(next)
    }

    @Implementation
    fun execute(kernel: Kernel?, task: TmuxTask?, next: Continuation<Unit>): Any? =
        observeSession(real, kernel, task, next, looking) { look ->
            val connection = look.step.scope.connectionId
            // Asked last: the connection may go while the answer is put together.
            answer(look.plan.requestId, connection).takeUnless { failReads || connection in lost }
        }
}

/** The ways to what goes on at a host, and what each of them does. The terminals themselves never start. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], application = MokeApplication::class, shadows = [PreviewTestStorage::class, PreviewTestShell::class, ServerWithSessions::class], qualifiers = "w411dp-h891dp")
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class RemoteListTest {
    private val app = ApplicationProvider.getApplicationContext<MokeApplication>()
    private val host = Host(label = "web", host = "server.example", username = "u", persistence = SessionPersistence.TMUX)
    private val plain = Host(label = "plain", host = "plain.example", username = "u")
    private val sessions get() = app.sessions.sessions.value

    @Before fun prepare(): Unit = runBlocking {
        ServerWithSessions.names = listOf("api", "agent", "build")
        ServerWithSessions.inside.clear()
        ServerWithSessions.lost.clear()
        ServerWithSessions.windows.clear()
        ServerWithSessions.reject = false
        ServerWithSessions.gate = null
        ServerWithSessions.looking = null
        ServerWithSessions.failReads = false
        ServerWithSessions.titles.clear()
        ServerWithSessions.asked.clear()
        app.maintenance?.join()
        // A test that failed leaves its own behind, which have the same names.
        app.hostStore.hosts.first().forEach { app.kernelStores.removeHost(it.id) }
        for (it in listOf(host, plain)) assertTrue(app.kernelStores.putHost(it, false) is Saved)
        app.settingsStore.setTmuxScrollSetup(false)
        app.settingsStore.setSessionGroupBy(GroupBy.HOST)
    }
    @After fun finish() = finishTerminalApplication(timeoutMs = 20_000L)

    private inner class Page(activity: ComponentActivity, vm: MokeViewModel) : ShownApplication(activity, vm) {
        fun text(id: Int, vararg args: Any) = app.localized(id, *args)
        val heading get() = text(R.string.remote_others)
        fun count(n: Int) = n.toString() in row(heading)
        /** The server let it in, and it is in [name] from the start. */
        suspend fun connect(ts: TermSession, name: String?) {
            if (name != null) ServerWithSessions.inside[ts.connectionId] = name
            meanwhile { app.sessions.tmux.fact(TmuxInput.Ready(ts.scopeKey.core(), TmuxReady("a".repeat(32), true, null))) }
            ts.dataReady.value = true
            look(ts)
            assertEquals(name, ts.tmuxState.value.currentBinding?.session?.name)
            // A picker must not carry a synthetic user override into the session it opens.
            if (name == null) {
                val shell = "shell on ${ts.host.label}"
                if (ts.undecided) ts.controller.onTitleChanged(shell) else ts.setCustomTitle(shell)
            }
            // A session may be called like its host, which is the title until more is known.
            until { ts.displayTitle.value.let { it.startsWith(name ?: "shell") && it != ts.host.label } }
        }
        suspend fun look(ts: TermSession) {
            val asked = vm.refreshTmux(ts)
            // Its read must be over too, or it may answer with what the test makes up next.
            until { asked.isCompleted }
            until { ts.tmuxState.value.snapshot?.verified == true && ts.tmuxState.value.sessions.map { it.name } == ServerWithSessions.names }
        }
        suspend fun open(host: Host, name: String?) = app.sessions.open(host.summary(), networkEpoch = 0, observeTmux = true).also { connect(it, name) }
        suspend fun lose(ts: TermSession) {
            ServerWithSessions.lost += ts.connectionId
            ServerWithSessions.inside -= ts.connectionId
            meanwhile { app.sessions.tmux.fact(TmuxInput.Eof(ts.scopeKey.core())) }
            ts.controller.onSessionFinished(255)
            until { !ts.alive.value }
        }
        /** The one that was opened since. */
        suspend fun opened(before: List<TermSession>): TermSession {
            until { (sessions - before.toSet()).isNotEmpty() }
            return (sessions - before.toSet()).single()
        }
        suspend fun inFront(ts: TermSession) = until { TerminalAlerts.visibleSessionId == ts.id }
        suspend fun toSessions() {
            if (TerminalAlerts.visibleSessionId != null) back()
            tap(text(R.string.nav_sessions))
            settle()
        }
        suspend fun toSession(ts: TermSession) { toSessions(); tap(ts.displayTitle.value); inFront(ts) }
        suspend fun switcher() = tap(text(R.string.session_switch))
        /** The page of all sessions at the host of [ts], from its row in the list. */
        suspend fun manage(ts: TermSession) {
            tap(text(R.string.action_more_of, ts.displayTitle.value))
            tap(text(R.string.tmux_open))
            until { shows(text(R.string.tmux_title, ts.host.label)) }
        }
    }
    private fun onPage(work: suspend Page.() -> Unit) = onApplication(::Page) {
        work()
        // They outlast the application, and the next test has its own.
        for (it in listOf(host, plain)) meanwhile { app.kernelStores.removeHost(it.id) }
    }

    @Test(timeout = 90_000)
    fun leavingDoesNotAnswerOrCancelTheChoice() = onPage {
        tap(text(R.string.nav_connections))
        tap(host.label)
        val probe = opened(emptyList())
        inFront(probe)
        back()
        see(text(R.string.add_host))
        tap(host.label)
        inFront(probe)
        assertEquals(listOf(probe), sessions)
        connect(probe, null)
        see(text(R.string.tmux_select_session))
        back()
        see(text(R.string.add_host))
        tap(host.label)
        see(text(R.string.tmux_select_session))
        val gate = CompletableDeferred<Unit>().also { ServerWithSessions.gate = it }
        try {
            tap("agent")
            until { app.sessions.openings[probe.scopeKey]?.staged != null }
            back()
            until { TerminalAlerts.visibleSessionId == null }
        } finally { gate.complete(Unit) }
        val replacement = opened(listOf(probe))
        assertEquals(probe.id, replacement.id)
        assertEquals(listOf(replacement), sessions)
        assertNull(TerminalAlerts.visibleSessionId)
    }

    @Test(timeout = 90_000)
    fun onlyAnExplicitAnswerCanConsumeThePendingRow() = onPage {
        val active = open(host, "agent")
        tap(text(R.string.nav_connections))
        tap(host.label)
        val pending = opened(listOf(active))
        inFront(pending)
        connect(pending, null)
        val view = active.tmuxState.value
        val current = checkNotNull(view.selectionFor(view.sessions.first { it.name == "agent" }))
        assertEquals(SessionResult.Success(active.id), meanwhile { vm.openTmuxSession(active, current) })
        assertEquals(listOf(active, pending), sessions)
        tap("agent")
        until { sessions == listOf(active) }
        inFront(active)
    }

    @Test(timeout = 90_000)
    fun closingAnUnansweredRowNeverEndsAnAttachedSession() = onPage {
        vm.setRemoteCloseAction(RemoteCloseAction.END)
        until { vm.remoteCloseAction.value == RemoteCloseAction.END }
        tap(text(R.string.nav_connections))
        tap(host.label)
        val pending = opened(emptyList())
        inFront(pending)
        connect(pending, "agent")
        assertNull(pending.forwards)
        toSessions()
        until { count(2) }
        tap(text(R.string.action_more_of, text(R.string.tmux_select_session)))
        tap(text(R.string.close_session))
        until { sessions.isEmpty() }
        assertEquals("agent", ServerWithSessions.inside[pending.connectionId])
    }

    @Test(timeout = 90_000)
    fun simultaneousChoicesCannotDuplicateOrReviveAClosedRow() = onPage {
        val one = open(host, "api")
        val two = open(host, "agent")
        val gate = CompletableDeferred<Unit>().also { ServerWithSessions.gate = it }
        suspend fun choose(row: TermSession): SessionResult<String> {
            val state = row.tmuxState.value
            return vm.openTmuxSession(row, checkNotNull(state.selectionFor(state.sessions.first { it.name == "build" })))
        }
        kotlinx.coroutines.coroutineScope {
            val first = async { choose(one) }
            try {
                until { app.sessions.openings[one.scopeKey]?.staged != null }
                assertTrue(choose(two) is SessionResult.Failure)
                app.sessions.close(one.id)
            } finally { gate.complete(Unit) }
            assertTrue(first.await() is SessionResult.Failure)
        }
        assertEquals(listOf(two), sessions)
    }

    @Test(timeout = 90_000)
    fun manualDetachReturnsTheRowToItsShell() = onPage {
        val shell = open(host, "agent")
        until { shell.destination.value is Destination.Remote }
        ServerWithSessions.inside.remove(shell.connectionId)
        look(shell)
        assertTrue(shell.tmuxState.value.presence is TmuxPresence.Shell)
        assertEquals(Destination.Shell, shell.destination.value)
        assertEquals("", shell.automaticRow.value.remoteSession)
        toSessions()
        until { count(3) }
        tap(heading)
        tap("agent")
        val fresh = opened(listOf(shell))
        inFront(fresh)
        assertEquals(listOf(shell, fresh), sessions)
    }

    @Test(timeout = 90_000)
    fun aChoiceFromAnotherRowAnswersAnAttachedLogin() = onPage {
        val other = open(host, "api")
        val pending = app.sessions.open(host.summary(), networkEpoch = 0, observeTmux = true, undecided = true)
        connect(pending, "agent")
        val state = other.tmuxState.value
        val selected = checkNotNull(state.selectionFor(state.sessions.first { it.name == "agent" }))
        assertEquals(SessionResult.Success(pending.id), meanwhile { vm.openTmuxSession(other, selected) })
        assertFalse(pending.undecided)
        assertEquals(listOf(other, pending), sessions)
    }

    @Test(timeout = 90_000)
    fun theCurrentLoginMergesWithAnExistingRow() = onPage {
        val active = open(host, "agent")
        tap(text(R.string.nav_connections))
        tap(host.label)
        val pending = opened(listOf(active))
        inFront(pending)
        connect(pending, "agent")
        see(text(R.string.tmux_current))
        tap("agent")
        until { sessions == listOf(active) }
        inFront(active)
    }

    @Test(timeout = 90_000)
    fun oneSessionCanChangeItsGrouping() = onPage {
        open(host, null)
        toSessions()
        see(heading)
        tap(text(R.string.action_more))
        see(text(R.string.group_host))
    }

    // What stays as it was.

    @Test(timeout = 90_000)
    fun aHostIsAlwaysAskedForTheSessionToOpen() = onPage {
        repeat(2) { round ->
            tap(text(R.string.nav_connections))
            val before = sessions
            tap(host.label)
            val first = opened(before)
            inFront(first)
            connect(first, null)
            until { shows(text(R.string.tmux_select_session)) }
            // The second time it is known which one was opened last. It is still for the user to say.
            assertEquals(TmuxIntent.None, first.tmuxIntent)
            until { ServerWithSessions.names.all(::shows) }
            val name = ServerWithSessions.names[round]
            tap(name)
            val chosen = opened(before + first)
            inFront(chosen)
            assertEquals(name, (chosen.tmuxIntent as TmuxIntent.Open).target.name)
            until { !shows(text(R.string.tmux_select_session)) }
            until { first !in sessions }
            connect(chosen, name)
            back()
        }
    }

    @Test(timeout = 90_000)
    fun theNewOneStaysInPlaceWhenTheSessionsArrive() = onPage {
        suspend fun settle() { var frames = 0; until { ++frames > 60 } }
        tap(text(R.string.nav_connections))
        tap(host.label)
        val first = opened(emptyList())
        inFront(first)
        val look = CompletableDeferred<Unit>().also { ServerWithSessions.looking = it }
        meanwhile { app.sessions.tmux.fact(TmuxInput.Ready(first.scopeKey.core(), TmuxReady("a".repeat(32), true, null))) }
        first.dataReady.value = true
        see(text(R.string.tmux_select_session))
        settle()
        assertTrue(open(text(R.string.tmux_plain_shell)))
        assertFalse(shows("build"))
        val before = top(text(R.string.tmux_new))
        look.complete(Unit)
        until { shows("build") }
        settle()
        assertEquals(before, top(text(R.string.tmux_new)), 0f)
    }

    @Test(timeout = 90_000)
    fun aSessionThatLeadsElsewhereByNowOffersTheChoice() = onPage {
        val ts = open(host, "api")
        toSession(ts)
        assertTrue(meanwhile { app.kernelStores.putHost(host.copy(host = "elsewhere.example"), true) } is Saved)
        vm.refreshTmux(ts)
        until { ts.tmuxState.value.targetChanged }
        lose(ts)
        until { shows(text(R.string.tmux_target_changed)) }
        tap(text(R.string.tmux_select_session))
        until { shows(text(R.string.tmux_title, "web")) }
        assertEquals(listOf(ts), sessions)
    }

    @Test(timeout = 90_000)
    fun connectingAgainReturnsToWhereItWasAndAsksNothing() = onPage {
        val ts = open(host, "agent")
        val binding = checkNotNull(ts.tmuxState.value.currentBinding).session
        toSession(ts)
        lose(ts)
        tap(text(R.string.reconnect))
        val again = opened(listOf(ts))
        inFront(again)
        assertEquals(ts.id, again.id)
        assertTrue(ts.connectionId != again.connectionId)
        assertEquals(TmuxIntent.Open(binding), again.tmuxIntent)
        connect(again, "agent")
        assertFalse(again.undecided)
        assertFalse(shows(text(R.string.tmux_select_session)))
        assertEquals(listOf(again), sessions)
    }

    @Test(timeout = 90_000)
    fun aRefusedReconnectKeepsTheOriginalSession() = onPage {
        val ts = open(host, "agent")
        val target = checkNotNull(ts.tmuxState.value.currentBinding).session
        toSession(ts)
        lose(ts)
        app.kernelHost.storeRequests = object : KernelHost.StoreRequests {
            override suspend fun answer(request: StoreCall, authorize: () -> Boolean): StoreReply {
                if (request is StoreCall.Read && request.name == Block.HOSTS) return StoreReply.Unreadable
                return app.legacyBlobs.answer(request, authorize)
            }
        }
        try {
            tap(text(R.string.reconnect))
            opened(listOf(ts)).also {
                assertTrue(it.transport is RefusedTransport)
                assertEquals(TmuxIntent.None, it.tmuxIntent)
                assertEquals(ts.id, it.id)
                assertTrue(it.destination.value is Destination.Remote)
                assertEquals(ts.destination.value, it.destination.value)
                it.controller.onSessionFinished(-1)
                assertTrue(sessions.single() === ts)
                see(text(R.string.session_disconnected))
                see(text(R.string.hosts_unreadable_title))
            }
        } finally {
            app.kernelHost.storeRequests = null
        }
        tap(text(R.string.reconnect))
        val again = opened(listOf(ts))
        assertEquals(ts.id, again.id)
        assertEquals(TmuxIntent.Open(target), again.tmuxIntent)
        connect(again, "agent")
        assertEquals(listOf(again), sessions)
    }

    @Test(timeout = 90_000)
    fun aPendingCloseCannotDisconnectTheReplacement() = onPage {
        val ts = open(host, "agent")
        toSession(ts)
        lose(ts)
        tap(text(R.string.reconnect))
        val attaching = opened(listOf(ts))
        inFront(attaching)
        ServerWithSessions.names = listOf("api")
        val read = CompletableDeferred<Unit>().also { ServerWithSessions.looking = it }
        try {
            meanwhile { app.sessions.tmux.fact(TmuxInput.Ready(attaching.scopeKey.core(), TmuxReady("a".repeat(32), true, null))) }
            attaching.dataReady.value = true
            toSessions()
            tap(text(R.string.action_more_of, attaching.displayTitle.value))
            tap(text(R.string.close_session))
            see(text(R.string.tmux_close_unknown))
        } finally {
            read.complete(Unit)
        }
        val replacement = opened(listOf(attaching))
        assertEquals(ts.id, replacement.id)
        assertTrue(replacement.undecided)
        see(text(R.string.tmux_select_session))
        until { !shows(text(R.string.tmux_close_unknown)) }
        // A delayed confirmation can also reach the model after the dialog is gone.
        vm.closeSession(attaching)
        assertEquals(listOf(replacement), sessions)
    }

    @Test(timeout = 90_000)
    fun aChangedClientMustNotBeReusedAsItsOldTarget() = onPage {
        tap(text(R.string.nav_connections))
        val active = open(host, "agent")
        ServerWithSessions.inside[active.connectionId] = "api"
        ServerWithSessions.inside["other"] = "agent"
        tap(host.label)
        val pending = opened(listOf(active))
        inFront(pending)
        connect(pending, null)
        tap("agent")
        until { pending !in sessions || shows(pending.tmuxState.value.message ?: text(R.string.tmux_action_failed)) }
        assertEquals(listOf(active, pending), sessions)
        assertEquals("api", active.tmuxState.value.currentBinding?.session?.name)
        assertEquals(pending.id, TerminalAlerts.visibleSessionId)
        assertTrue(pending.undecided)
    }

    @Test(timeout = 90_000)
    fun aDifferentConnectionMayBeConfirmedWhenTheOldOneHasMoved() = onPage {
        tap(text(R.string.nav_connections))
        val old = open(host, "agent")
        tap(host.label)
        val pending = opened(listOf(old))
        inFront(pending)
        connect(pending, "agent")
        see(text(R.string.tmux_current))
        ServerWithSessions.inside[old.connectionId] = "api"
        tap("agent")
        until { !pending.undecided || shows(pending.tmuxState.value.message ?: text(R.string.tmux_action_failed)) }
        assertEquals("api", old.tmuxState.value.currentBinding?.session?.name)
        assertEquals(listOf(old, pending), sessions)
        assertFalse(pending.undecided)
        assertEquals("agent", pending.tmuxState.value.currentBinding?.session?.name)
        assertEquals(pending.id, TerminalAlerts.visibleSessionId)
    }

    @Test(timeout = 90_000)
    fun aConfirmedReturnToTheShellFreesTheRemoteDestination() = onPage {
        val source = open(host, "api")
        toSession(source)
        switcher()
        tap("agent")
        val shell = opened(listOf(source))
        inFront(shell)
        connect(shell, "agent")
        assertTrue(shell.tmuxIntent is TmuxIntent.Open)
        ServerWithSessions.inside.remove(shell.connectionId)
        ServerWithSessions.failReads = true
        try {
            val read = vm.refreshTmux(shell)
            until { read.isCompleted }
            assertFalse(shell.tmuxState.value.snapshot?.verified == true)
            assertTrue(shell.destination.value is Destination.Remote)
        } finally {
            ServerWithSessions.failReads = false
        }
        look(shell)
        assertTrue(shell.tmuxState.value.presence is TmuxPresence.Shell)
        toSessions()
        tap(heading)
        see("agent")
        assertEquals(listOf("agent"), row("agent"))
        assertEquals(Destination.Shell, shell.destination.value)
        tap("agent")
        val fresh = opened(listOf(source, shell))
        inFront(fresh)
        assertTrue(shell.alive.value && !shell.isClosedByUser)
        assertEquals(listOf(source, shell, fresh), sessions)
    }

    @Test(timeout = 90_000)
    fun takingOverMustNotReplaceALiveShell() = onPage {
        tap(text(R.string.nav_connections))
        val active = open(host, "agent")
        ServerWithSessions.inside.remove(active.connectionId)
        ServerWithSessions.inside["other"] = "agent"
        val source = open(host, "api")
        val state = source.tmuxState.value
        val target = checkNotNull(state.selectionFor(state.sessions.single { it.name == "agent" }))
        val result = meanwhile { vm.openTmuxSession(source, target, detachOthers = true) }
        check(result is SessionResult.Success)
        val opened = checkNotNull(sessions.singleOrNull { it.id == result.value })
        assertEquals(TmuxIntent.Open(target.session, takeOver = true), opened.tmuxIntent)
        assertTrue(active in sessions)
        assertFalse(active.isClosedByUser)
    }

    // What is new.

    @Test(timeout = 90_000)
    fun theTitleListsAFewAndOneTapOpensThem() = onPage {
        val ts = open(host, "api")
        toSession(ts)
        switcher()
        until { shows("agent") && shows("build") }
        assertTrue(shows(heading))
        tap("agent")
        val opened = opened(listOf(ts))
        inFront(opened)
        assertEquals("agent", (opened.tmuxIntent as TmuxIntent.Open).target.name)
        until { !shows("build") }
        // It is open from now on, while it is still on its way as well.
        toSessions()
        until { count(1) }
        manage(ts)
        until { row("agent") == listOf("agent", text(R.string.tmux_opened)) }
    }

    @Test(timeout = 90_000)
    fun oneThatWasLeftBeforeItWasSeenInThereIsTurnedTo() = onPage {
        val ts = open(host, "api")
        toSession(ts)
        switcher()
        tap("agent")
        val late = opened(listOf(ts))
        inFront(late)
        toSessions()
        // The list it got first is older than its terminal, and nobody looks on this page.
        connect(late, null)
        ServerWithSessions.inside[late.connectionId] = "agent"
        manage(ts)
        until { row("agent") == listOf("agent", text(R.string.tmux_opened)) }
        tap("agent")
        inFront(late)
        assertEquals(listOf(ts, late), sessions)
    }

    @Test(timeout = 90_000)
    fun theLastRowOpensAlsoIfItIsGoneBeforeTheAnswer() = onPage {
        ServerWithSessions.names = listOf("api", "build")
        val ts = open(host, "api")
        toSession(ts)
        switcher()
        until { shows("build") }
        val gate = CompletableDeferred<Unit>().also { ServerWithSessions.gate = it }
        tap("build")
        try {
            until { app.sessions.openings[ts.scopeKey]?.staged != null }
            assertEquals(listOf(ts), sessions)
            assertEquals(ts.id, TerminalAlerts.visibleSessionId)
        } finally { gate.complete(Unit) }
        val opened = opened(listOf(ts))
        inFront(opened)
        assertEquals(listOf(ts, opened), sessions)
    }

    @Test(timeout = 90_000)
    fun aFirstReadBeforeAttachmentKeepsTheDestination() = onPage {
        val ts = open(host, "api")
        toSession(ts)
        switcher()
        tap("agent")
        val astray = opened(listOf(ts))
        inFront(astray)
        // While the terminal is still starting, it can only lead back to that same attempt.
        toSessions()
        manage(ts)
        tap("agent")
        inFront(astray)
        assertEquals(listOf(ts, astray), sessions)
        // Once it can accept input it might be in a shell, not in the requested session.
        connect(astray, null)
        assertEquals(TmuxPresence.Pending, astray.tmuxState.value.presence)
        toSessions()
        manage(ts)
        until { row("agent") == listOf("agent", text(R.string.tmux_opened)) }
        tap("agent")
        see(text(R.string.tmux_action_failed))
        assertNull(TerminalAlerts.visibleSessionId)
        assertTrue(astray.destination.value is Destination.Remote)
        assertEquals(listOf(ts, astray), sessions)
        ServerWithSessions.inside[astray.connectionId] = "agent"
        tap("agent")
        inFront(astray)
        assertEquals("agent", astray.tmuxState.value.currentBinding?.session?.name)
        assertEquals(listOf(ts, astray), sessions)
    }

    @Test(timeout = 90_000)
    fun theTitleMakesANewOneAlsoWhenNoneIsLeftToOpen() = onPage {
        ServerWithSessions.names = listOf("web")
        val ts = open(host, "web")
        toSession(ts)
        switcher()
        tap(text(R.string.tmux_new))
        // Cancelled, it is back at the panel.
        tap(text(R.string.action_cancel))
        tap(text(R.string.tmux_new))
        tap(text(R.string.tmux_create_open))
        val new = opened(listOf(ts))
        inFront(new)
        assertEquals(listOf("web-2"), ServerWithSessions.asked)
        until { !shows(text(R.string.nav_connections)) && !shows(text(R.string.tmux_create_open)) }
    }

    @Test(timeout = 90_000)
    fun aNewOneIsOfferedWhereTheOthersAreListed() = onPage {
        val api = open(host, "api")
        val other = open(plain, null)
        val telnet = host.copy(id = "telnet", label = "old", hostProtocol = HostProtocol.TELNET)
        assertTrue(meanwhile { app.kernelStores.putHost(telnet, false) } is Saved)
        val old = app.sessions.open(telnet.summary(), networkEpoch = 0, observeTmux = true)
        old.dataReady.value = true
        toSessions()
        until { count(2) }
        assertFalse(shows(text(R.string.tmux_new)))
        tap(heading)
        until { shows("agent") && shows("build") && open(text(R.string.tmux_new)) }
        tap(heading)
        until { !shows("agent") && !shows(text(R.string.tmux_new)) }
        for (without in listOf(other, old)) {
            toSession(without)
            switcher()
            see(text(R.string.nav_connections))
            assertTrue(shows(heading))
            assertFalse(shows(text(R.string.tmux_new)))
            tap(without.displayTitle.value)
        }
        toSession(api)
        switcher()
        see(text(R.string.tmux_new))
        app.settingsStore.setSessionGroupBy(GroupBy.PROJECT)
        until { vm.sessionGroupBy.value == GroupBy.PROJECT && row(heading) == listOf(heading, "web", "2") && shows("build") }
        assertTrue(open(text(R.string.tmux_new)))
        meanwhile { app.kernelStores.removeHost(telnet.id) }
    }

    @Test(timeout = 90_000)
    fun theHeadingFoldsItsRowsAndUnfoldsThemAsTheyAreByThen() = onPage {
        ServerWithSessions.names = listOf("api", "agent", "build", "docs")
        val ts = open(host, "api")
        toSession(ts)
        switcher()
        until { shows("docs") }
        ServerWithSessions.names += "logs"
        look(ts)
        assertFalse(shows("logs"))
        tap(heading)
        until { !shows("docs") }
        assertFalse(shows(text(R.string.tmux_title, "web")))
        tap(heading)
        until { shows("docs") && shows("logs") }
        manage(ts)
        until { row("api") == listOf("api", text(R.string.tmux_current)) }
        assertEquals(listOf("docs"), row("docs"))
        // Back is where it was opened from, and the row in front leads to the terminal.
        tap(text(R.string.action_back))
        until { shows(heading) && shows("logs") }
        manage(ts)
        tap("api")
        until { !shows("docs") }
        assertEquals(listOf(ts), sessions)
    }

    @Test(timeout = 90_000)
    fun enablingTmuxWithAShellStillOpenShowsTheOtherSessions() = onPage {
        val shell = open(plain, null)
        val edited = plain.copy(persistence = SessionPersistence.TMUX)
        assertTrue(meanwhile { app.kernelStores.putHost(edited, true) } is Saved)
        val api = open(edited, "api")
        toSessions()
        see(shell.displayTitle.value)
        see(api.displayTitle.value)
        assertTrue(shows(heading))
        until { count(2) }
        toSession(api)
        switcher()
        see(heading)
        see("build")
    }

    @Test(timeout = 90_000)
    fun theListOfSessionsLeadsToThoseOfAnyHost() = onPage {
        val api = open(host, "api")
        val agent = open(host, "agent")
        val other = open(plain, null)
        toSessions()
        until { count(1) }
        assertFalse(shows("build"))
        manage(api)
        // None of them is in front.
        until { row("api") == listOf("api", text(R.string.tmux_opened)) && row("agent") == listOf("agent", text(R.string.tmux_opened)) }
        assertFalse(shows(text(R.string.tmux_current)))
        tap("agent")
        inFront(agent)
        assertEquals(listOf(api, agent, other), sessions)
        until { !shows("build") }

        toSessions()
        tap(heading)
        tap("build")
        val build = opened(listOf(api, agent, other))
        inFront(build)
        assertEquals("build", (build.tmuxIntent as TmuxIntent.Open).target.name)
        connect(build, "build")
        toSessions()
        until { count(0) }
    }

    @Test(timeout = 90_000)
    fun aRowTellsWhatGoesOnInThere() = onPage {
        ServerWithSessions.titles["agent"] = "⚠ needs you"
        ServerWithSessions.windows["agent"] = 2
        val api = open(host, "api")
        toSession(api)
        val told = listOf("agent", "⚠ needs you", app.resources.getQuantityString(R.plurals.tmux_windows, 2, 2))
        switcher()
        until { row("agent") == told }
        tap(text(R.string.nav_connections))
        // The sheet has the name of the host as well.
        until { !shows("agent") }
        tap(host.label)
        val asking = opened(listOf(api))
        connect(asking, null)
        until { row("agent") == told }
    }

    @Test(timeout = 90_000)
    fun theOneThatTellsMayBeOpenedToo() = onPage {
        val api = open(host, "api")
        toSessions()
        manage(api)
        until { row("api") == listOf("api", text(R.string.tmux_opened)) }
        tap("api")
        inFront(api)
        assertEquals(listOf(api), sessions)
    }

    @Test(timeout = 90_000)
    fun aDisconnectedRowStillOwnsItsRemoteSession() = onPage {
        val api = open(host, "api")
        val agent = open(host, "agent")
        toSessions()
        until { count(1) }
        val title = api.displayTitle.value
        lose(api)
        until { count(1) }
        assertEquals(title, api.displayTitle.value)
        lose(agent)
        until { shows(heading) && shows(text(R.string.remote_offline)) }
    }

    @Test(timeout = 90_000)
    fun aListThatWentOutOfDateLeavesTheRowAsItWas() = onPage {
        val api = open(host, "api")
        until { api.row.value.title == "api · title" }
        val known = api.unnumbered
        // Nothing else reports on this connection from here on.
        meanwhile { api.tmux.tracker?.cancelAndJoin() }
        val view = checkNotNull(meanwhile { app.sessions.tmux.snapshot(api.scopeKey.core()) })
        fun after(state: TmuxView): SessionRowText {
            api.tmux.publish(state)
            api.refreshAutomaticTitle()
            return api.unnumbered
        }
        // This is what is left once a session was created over this connection, until it is read again.
        val old = view.copy(snapshot = checkNotNull(view.snapshot).copy(verified = false), pane = null)
        assertEquals(known, after(old))
        // Another connection may rename it in the meantime.
        val binding = (view.presence as SessionTmuxPresence.Attached).binding
        val renamed = binding.copy(session = binding.session.copy(name = "backend"))
        assertEquals("backend · title", after(old.copy(presence = SessionTmuxPresence.Attached(renamed), lastBinding = renamed)).title)
        assertEquals(known, after(view))
        // A target that is another one by now has no name from here.
        assertEquals("", after(old.copy(targetChanged = true)).automaticPrefix)
    }

    @Test(timeout = 90_000)
    fun aFailureBehindACollapsedHostIsStillReported() = onPage {
        val source = open(host, "api")
        open(plain, null)
        toSessions()
        tap(heading)
        val gate = CompletableDeferred<Unit>().also { ServerWithSessions.gate = it }
        try {
            tap("build")
            until { app.sessions.openings[source.scopeKey]?.staged != null }
            tap(host.label)
            until { !shows(heading) && !shows("build") }
            ServerWithSessions.reject = true
        } finally { gate.complete(Unit) }
        until { ShadowToast.getTextOfLatestToast() == text(R.string.tmux_action_failed) }
    }

    @Test(timeout = 90_000)
    fun closingTheSourceDismissesAnOpeningWithoutAnError() = leavingSource { app.sessions.close(it.id) }

    @Test(timeout = 90_000)
    fun replacingTheConnectionDiscardsItsLateFailure() = leavingSource { source ->
        val next = app.sessions.open(host.summary(), networkEpoch = 0, observeTmux = true, inPlaceOf = source)
        assertEquals(source.id, next.id)
        assertFalse(source.scopeKey == next.scopeKey)
    }

    private fun leavingSource(leave: (TermSession) -> Unit) = onPage {
        val source = open(host, "api")
        open(plain, null)
        toSessions()
        tap(heading)
        val gate = CompletableDeferred<Unit>().also { ServerWithSessions.gate = it }
        val before = ShadowToast.shownToastCount()
        try {
            tap("build")
            until { app.sessions.openings[source.scopeKey]?.staged != null }
            leave(source)
            if (app.sessions.get(source.id) != null) tap(host.label)
            until { !shows(heading) }
        } finally { gate.complete(Unit) }
        until { source.scopeKey !in app.sessions.openings }
        settle()
        assertEquals(before, ShadowToast.shownToastCount())
    }

    @Test(timeout = 90_000)
    fun oneThatIsGoneByNowIsSaidToHaveEnded() = onPage {
        val api = open(host, "api")
        toSessions()
        tap(heading)
        until { shows("build") }
        val look = CompletableDeferred<Unit>().also { ServerWithSessions.looking = it }
        try {
            ServerWithSessions.names -= "build"
            tap("build")
        } finally { look.complete(Unit) }
        until(text(R.string.tmux_remote_ended)) { ShadowToast.getTextOfLatestToast() == text(R.string.tmux_remote_ended) }
        until { count(1) && !shows("build") }
        assertTrue(open("agent"))
        assertEquals(listOf(api), sessions)
    }

    @Test(timeout = 90_000)
    fun theMenuLeadsThereWhereTmuxIsUsed() = onPage {
        val api = open(host, "api")
        val other = open(plain, null)
        toSession(other)
        tap(text(R.string.action_more))
        until { shows(text(R.string.session_set_title)) }
        assertFalse(shows(text(R.string.tmux_open)))
        tap(text(R.string.session_set_title))
        tap(text(R.string.action_cancel))

        switcher()
        see(text(R.string.nav_connections))
        see(heading)
        tap(api.displayTitle.value)
        inFront(api)
        tap(text(R.string.action_more))
        tap(text(R.string.tmux_open))
        until { shows(text(R.string.tmux_title, "web")) && row("api") == listOf("api", text(R.string.tmux_current)) }
        // Nothing to go back to but the terminal.
        tap(text(R.string.action_back))
        until { !shows(text(R.string.tmux_title, "web")) }
        assertFalse(shows(text(R.string.nav_sessions)))
    }

    @Test(timeout = 90_000)
    @Config(qualifiers = "w891dp-h411dp-land")
    fun aPhoneOnItsSideHasTheSameList() = onPage {
        val api = open(host, "api")
        toSession(api)
        tap(text(R.string.action_more))
        tap(text(R.string.tmux_open))
        until { shows(text(R.string.tmux_title, "web")) }
        tap("build")
        inFront(opened(listOf(api)))
    }

    @Test(timeout = 90_000)
    @Config(qualifiers = "w1280dp-h800dp-land")
    fun aTabletHasItInTheMenuAndNotBesideTheTerminal() = onPage {
        val api = open(host, "api")
        toSession(api)
        tap(text(R.string.menu_port_forward))
        until { shows(text(R.string.files_title)) && shows(text(R.string.panel_forwards)) }
        assertFalse(shows("tmux"))
        // The list of sessions beside the terminal leads there as well.
        assertTrue(shows(heading) && !shows("build") && !shows(text(R.string.tmux_new)))
        tap(text(R.string.action_more))
        tap(text(R.string.tmux_open))
        until { shows(text(R.string.tmux_title, "web")) }
        tap("build")
        inFront(opened(listOf(api)))
    }

    @Test(timeout = 90_000)
    fun aPlainShellOpensAnotherConnectionFromTheTitle() = onPage {
        val ts = open(host, null)
        toSession(ts)
        switcher()
        tap("build")
        val second = opened(listOf(ts))
        inFront(second)
        assertEquals(listOf(ts, second), sessions)
        assertEquals("build", (second.tmuxIntent as TmuxIntent.Open).target.name)
    }

    @Test(timeout = 90_000)
    fun aCollapsedHostTakesItsRemoteSectionWithIt() = onPage {
        val api = open(host, "api")
        open(host, "agent")
        toSession(api)
        switcher()
        see("build")
        tap(host.label)
        until { !shows("build") && !shows(heading) }
        assertFalse(shows(text(R.string.tmux_new)))
    }

    @Test(timeout = 90_000)
    fun failedReadDisablesTheFrozenItems() = onPage {
        val ts = open(host, null)
        toSession(ts)
        switcher()
        until { shows("build") }
        ServerWithSessions.failReads = true
        vm.refreshTmux(ts)
        until { shows(text(R.string.remote_check_failed)) && shows("build") }
        assertFalse(open("build"))
    }

    @Test(timeout = 90_000)
    fun aListThatFailedBeforeLeadsToTheReason() = onPage {
        val ts = open(host, "api")
        ServerWithSessions.failReads = true
        val asked = vm.refreshTmux(ts)
        until { asked.isCompleted }
        toSession(ts)
        switcher()
        until { shows(text(R.string.remote_check_failed)) }
        assertFalse(shows("build"))
        tap(heading)
        until { shows(text(R.string.tmux_title, "web")) }
    }

    @Test(timeout = 90_000)
    fun aListThatWentWithItsConnectionStaysFolded() = onPage {
        val ts = open(host, "api")
        open(plain, null)
        toSessions()
        tap(heading)
        until { shows("build") }
        lose(ts)
        until { shows(text(R.string.remote_offline)) && !shows("build") }
        tap(text(R.string.action_more_of, ts.displayTitle.value))
        until { shows(text(R.string.tmux_open)) }
        assertFalse(open(text(R.string.tmux_open)))
        tap(text(R.string.session_set_title)); tap(text(R.string.action_cancel))
        val again = open(host, "agent")
        until { count(1) || count(2) }
        settle()
        assertFalse(shows("build"))
        app.sessions.close(again.id)
    }

    @Test(timeout = 90_000)
    fun aKnownListFitsItsContentsWhenTheSwitcherOpens() = onPage {
        ServerWithSessions.names = listOf("api", "agent")
        val ts = open(host, "api")
        toSession(ts)
        switcher()
        see("agent")
        val create = text(R.string.tmux_new)
        var frames = 0
        until { ++frames > 60 }
        val short = top(create)
        ServerWithSessions.names += listOf("build", "logs", "docs")
        look(ts)
        assertFalse(shows("docs"))
        frames = 0
        until { ++frames > 60 }
        assertEquals(short, top(create), 0f)
    }

    @Test(timeout = 90_000)
    fun aListThatComesLateWaitsForATap() = onPage {
        val ts = app.sessions.open(host.summary(), networkEpoch = 0, observeTmux = true)
        ts.setTitleOverrides(null, "shell")
        until { ts.displayTitle.value == "shell" }
        toSession(ts)
        val gate = CompletableDeferred<Unit>().also { ServerWithSessions.looking = it }
        try {
            meanwhile { app.sessions.tmux.fact(TmuxInput.Ready(ts.scopeKey.core(), TmuxReady("a".repeat(32), true, null))) }
            ts.dataReady.value = true
            switcher()
            see(heading)
            var frames = 0
            until { ++frames > 60 }
            gate.complete(Unit)
            until { count(3) }
            frames = 0
            until { ++frames > 60 }
            assertFalse(shows("build"))
            tap(heading)
            until { shows("build") && open(text(R.string.tmux_new)) }
        } finally {
            gate.complete(Unit)
        }
    }

    @Test(timeout = 90_000)
    fun theListAndWhatIsTypedInItOutlastTheConnection() = onPage {
        val api = open(host, "api")
        toSession(api)
        tap(text(R.string.action_more))
        tap(text(R.string.tmux_open))
        until { shows(text(R.string.tmux_title, "web")) }
        tap(text(R.string.tmux_more_for, "build"))
        tap(text(R.string.tmux_rename))
        until { shows(text(R.string.tmux_rename_title)) }
        lose(api)
        repeat(10) { until { true } }
        assertTrue(shows(text(R.string.tmux_rename_title)))
        assertTrue(shows(text(R.string.tmux_title, "web")))
        // Closed, it takes the list with it.
        app.sessions.close(api.id)
        until { !shows(text(R.string.tmux_title, "web")) }
    }

    @Test(timeout = 90_000)
    fun connectingToAHostShowsTheLastOpenedSessionFirstInThePickerOnly() = onPage {
        val stamp = TmuxTargetStamp.of(host.summary(), null, null)
        meanwhile { app.kernelStores.removeHost(host.id) }
        assertTrue(meanwhile { app.kernelStores.putHost(host.copy(tmuxSessionName = "build", tmuxTargetStamp = stamp), false) } is Saved)

        // 1. Connecting from Hosts shows "build" with "Last opened"; "Remote sessions on this host" does not.
        tap(text(R.string.nav_connections))
        val before = sessions
        tap(host.label)
        val probe = opened(before)
        inFront(probe)
        connect(probe, null)
        until { shows(text(R.string.tmux_select_session)) && row("build") == listOf("build", text(R.string.tmux_last_opened)) }
        assertEquals(listOf("api"), row("api"))
        tap("api")
        val api = opened(before + probe)
        inFront(api)
        connect(api, "api")
        until { !shows(text(R.string.tmux_select_session)) }

        // "Remote sessions on this host" keeps tmux's order and shows no "Last opened" label.
        tap(text(R.string.action_more))
        tap(text(R.string.tmux_open))
        until { shows(text(R.string.tmux_title, "web")) && row("api") == listOf("api", text(R.string.tmux_current)) }
        assertEquals(listOf("build"), row("build"))
        assertFalse(shows(text(R.string.tmux_last_opened)))
        tap(text(R.string.action_back))
        until { !shows(text(R.string.tmux_title, "web")) }

        // 2. When the remembered session is already open on this device, the picker marks it Open instead.
        val openBuild = open(host, "build")
        back()
        tap(text(R.string.nav_connections))
        val beforeSecond = sessions
        tap(host.label)
        val secondProbe = opened(beforeSecond)
        inFront(secondProbe)
        connect(secondProbe, null)
        until { shows(text(R.string.tmux_select_session)) && row("build") == listOf("build", text(R.string.tmux_opened)) }
        assertFalse(shows(text(R.string.tmux_last_opened)))
        app.sessions.close(secondProbe.id)
        app.sessions.close(openBuild.id)
        app.sessions.close(api.id)
    }
}
