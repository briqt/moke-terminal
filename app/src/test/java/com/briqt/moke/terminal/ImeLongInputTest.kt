package com.briqt.moke.terminal

import android.app.Activity
import android.os.Looper
import android.view.KeyEvent
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.widget.FrameLayout
import androidx.test.core.app.ApplicationProvider
import com.briqt.moke.MokeApplication
import com.briqt.moke.R
import com.briqt.moke.core.uniffi.Admission
import com.briqt.moke.core.uniffi.InputResult
import com.briqt.moke.core.uniffi.Kernel
import com.briqt.moke.core.uniffi.KernelException
import com.briqt.moke.core.uniffi.NoHandle
import com.briqt.moke.core.uniffi.OperationId
import com.briqt.moke.core.uniffi.Stage
import com.briqt.moke.core.uniffi.TerminalContext
import com.briqt.moke.core.uniffi.TerminalHandle
import com.briqt.moke.core.uniffi.TerminalProjection
import com.briqt.moke.core.uniffi.TerminalText
import com.briqt.moke.core.uniffi.VtEngineUpdate
import com.briqt.moke.core.uniffi.VtException
import com.briqt.moke.core.uniffi.VtFrameRequest
import com.briqt.moke.core.uniffi.VtInput
import com.briqt.moke.core.uniffi.VtMutation
import com.briqt.moke.core.uniffi.VtScrollRoute
import com.briqt.moke.core.uniffi.VtSize
import com.briqt.moke.localized
import com.briqt.moke.ui.finishTerminalApplication
import com.termux.view.TerminalView
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.async
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.yield
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements
import org.robolectric.shadows.ShadowToast

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], application = MokeApplication::class, shadows = [ImeLongInputTest.KeyNames::class])
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class ImeLongInputTest {
    @Implements(KeyEvent::class)
    class KeyNames {
        companion object {
            @Implementation @JvmStatic fun keyCodeToString(keyCode: Int): String = when (keyCode) {
                KeyEvent.KEYCODE_DEL -> "KEYCODE_DEL"
                KeyEvent.KEYCODE_ENTER -> "KEYCODE_ENTER"
                else -> keyCode.toString()
            }
        }
    }

    @After fun finishApplication() = finishTerminalApplication()

    private val app get() = ApplicationProvider.getApplicationContext<MokeApplication>()

    private sealed interface Recorded {
        data class Input(val intent: VtInput, val count: UInt, val question: ULong) : Recorded
        data class Literal(val text: String, val enter: Boolean, val question: ULong) : Recorded
        data class Control(val mutation: VtMutation) : Recorded
    }

    private inner class FakeKernelTerminal : KernelTerminal(app) {
        private val stages = Channel<Pair<Stage, ULong>>(Channel.UNLIMITED)
        private val op = OperationId(ULong.MAX_VALUE, ULong.MAX_VALUE)
        private val stopped = CompletableDeferred<Unit>()
        val events = CopyOnWriteArrayList<Recorded>()
        var onLiteral: suspend () -> InputResult = { InputResult.ACCEPTED }
        var onPaste: suspend () -> InputResult = { InputResult.ACCEPTED }
        val contextChanges = CopyOnWriteArrayList<TerminalContext>()

        private val served = object : TerminalHandle(NoHandle) {
            override suspend fun next(after: ULong): TerminalProjection {
                val (stage, question) = stages.receiveCatching().getOrNull() ?: run {
                    stopped.await()
                    throw KernelException.Closed()
                }
                val update = VtEngineUpdate(
                    screen.id, after.toLong() + 1, 1, 1, 1, 1, 1, false, 1, 0, 0, 0, null,
                    emptyList(), false, false, 0u, 0u, false,
                )
                return TerminalProjection(
                    listOf(VtScrollRoute.LOCAL), stage == Stage.READY, after + 1u, false,
                    "${stage.name} $question", update, stage, null, 0, null, null, "", null, question,
                )
            }

            override suspend fun send(
                intent: VtInput,
                count: UInt,
                scroll: ULong?,
                mode: Long,
                attachment: TerminalContext?,
                question: ULong,
            ): InputResult {
                events += Recorded.Input(intent, count, question)
                return if (intent is VtInput.Paste) onPaste() else InputResult.ACCEPTED
            }

            override suspend fun literal(bytes: ByteArray, enter: Boolean, question: ULong): InputResult {
                events += Recorded.Literal(bytes.decodeToString(), enter, question)
                return onLiteral()
            }

            override suspend fun stop() { stopped.complete(Unit) }

            override suspend fun changeContext(context: TerminalContext, token: ULong) {
                contextChanges += context
            }

            override suspend fun control(m: VtMutation) {
                events += Recorded.Control(m)
            }

            override suspend fun detach(binding: Long) = Unit
            override suspend fun framePart(q: VtFrameRequest): ByteArray = throw VtException.Closed()
        }

        private val kernel = object : Kernel(NoHandle) {
            override suspend fun terminal(op: OperationId): TerminalHandle = served
        }

        override val owner = KernelOwner()
        override fun text() = TerminalText("", "", emptyMap(), "", "", "", "")
        override suspend fun <T> admit(block: suspend (Kernel, OperationId) -> T): T = block(kernel, op)
        override suspend fun open(kernel: Kernel, op: OperationId, seed: KernelSeed) = Admission.ACCEPTED

        suspend fun enter(stage: Stage, question: ULong = 0uL) {
            stages.send(stage to question)
            until("${stage.name} $question") { screen.title == "${stage.name} $question" }
        }

        fun end() { stages.close() }
    }

    private suspend fun until(label: String, condition: () -> Boolean) {
        val limit = System.nanoTime() + 20_000_000_000L
        while (!condition()) {
            check(System.nanoTime() < limit) { label }
            shadowOf(Looper.getMainLooper()).idle()
            yield()
        }
    }

    private fun withEditor(
        ready: Boolean = true,
        test: suspend (FakeKernelTerminal, HostTerminalSession, TerminalController, TerminalView, InputConnection) -> Unit,
    ) = runBlocking {
        ShadowToast.reset()
        val terminal = FakeKernelTerminal()
        val controller = TerminalController(app)
        val session = HostTerminalSession(terminal, controller)
        val activity = Robolectric.buildActivity(Activity::class.java).setup().windowFocusChanged(true).get()
        val view = TerminalView(activity, null)
        try {
            controller.view = view
            view.setTerminalViewClient(controller)
            view.setTextSize(16)
            activity.setContentView(view, FrameLayout.LayoutParams(600, 400))
            view.layout(0, 0, 600, 400)
            view.attachSession(session)
            view.isFocusableInTouchMode = true
            view.requestFocus()
            view.mokeOnUserInput = Runnable { session.emulator?.inputChanged() }
            shadowOf(Looper.getMainLooper()).idle()
            if (ready) terminal.enter(Stage.READY)
            val connection = checkNotNull(view.onCreateInputConnection(EditorInfo()))
            test(terminal, session, controller, view, connection)
        } finally {
            controller.view = null
            terminal.end()
            session.dispose()
        }
        until("released") { app.kernelHost.idle }
    }

    private suspend fun drain(terminal: FakeKernelTerminal) {
        var gate: Deferred<Boolean>? = null
        until("barrier queued") { terminal.barrier().also { gate = it } != null }
        val queued = checkNotNull(gate)
        until("pump drained") { queued.isCompleted }
        assertTrue(queued.await())
        shadowOf(Looper.getMainLooper()).idle()
    }

    @Test(timeout = 60_000)
    fun longCommitTextDeliversAllCharactersAndPreservesOrderWhenPumpBlocked() = withEditor { terminal, session, _, _, connection ->
        val entered = CompletableDeferred<Unit>()
        val release = CompletableDeferred<Unit>()
        assertTrue(terminal.dispatch { entered.complete(Unit); release.await() })
        val text = buildString {
            repeat(3000) { i ->
                when (i) {
                    10 -> append("\r\n")
                    20 -> append('\n')
                    30 -> append("🚀")
                    else -> when (i % 3) {
                        0 -> append(('一'.code + (i % 50)).toChar())
                        1 -> append(('a'.code + (i % 26)).toChar())
                        else -> append(('0'.code + (i % 10)).toChar())
                    }
                }
            }
        }
        try {
            until("pump suspended") { entered.isCompleted }
            assertTrue(connection.commitText(text, 1))
            assertTrue(connection.sendKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_ENTER)))
            session.updateSize(90, 24, 8, 16)
            assertTrue(connection.commitText("Z", 1))
        } finally {
            release.complete(Unit)
        }
        drain(terminal)
        assertNull(ShadowToast.getTextOfLatestToast())

        val normalized = text.replace("\r\n", "\r").replace('\n', '\r')
        assertEquals(
            listOf(
                Recorded.Literal(normalized, enter = false, question = 0uL),
                Recorded.Input(VtInput.Physical("ENTER", 0u), 1u, 0uL),
                Recorded.Control(VtMutation.Resize(VtSize(90, 24, 8, 16))),
                Recorded.Input(VtInput.Character('Z'.code.toUInt(), false, 0u), 1u, 0uL),
            ),
            terminal.events,
        )
    }

    @Test(timeout = 60_000)
    fun twentyThousandCharacterCommitArrivesInOneKernelWrite() = withEditor { terminal, _, _, _, connection ->
        val entered = CompletableDeferred<Unit>()
        val release = CompletableDeferred<Unit>()
        assertTrue(terminal.dispatch { entered.complete(Unit); release.await() })
        val text = buildString(20_000) {
            repeat(20_000) { i ->
                when {
                    i % 500 == 100 -> append('\n')
                    i % 2 == 0 -> append(('中'.code + (i % 64)).toChar())
                    else -> append(('a'.code + (i % 26)).toChar())
                }
            }
        }
        try {
            until("pump suspended") { entered.isCompleted }
            assertTrue(connection.commitText(text, 1))
        } finally {
            release.complete(Unit)
        }
        drain(terminal)
        assertNull(ShadowToast.getTextOfLatestToast())
        assertEquals(1, terminal.events.size)
        assertEquals(
            Recorded.Literal(text.replace('\n', '\r'), enter = false, question = 0uL),
            terminal.events.single(),
        )
    }

    @Test(timeout = 60_000)
    fun deletingByCodePointsSendsOneDeleteForEach() = withEditor { terminal, _, _, _, connection ->
        drain(terminal)
        assertTrue(connection.deleteSurroundingTextInCodePoints(2, 0))
        drain(terminal)
        assertEquals(List(2) { Recorded.Input(VtInput.Physical("DEL", 0u), 1u, 0uL) }, terminal.events)
    }

    @Test(timeout = 60_000)
    fun longDeleteSurroundingTextDeliversAllDeletesAndNotesUserInputOnce() = withEditor { terminal, _, _, _, connection ->
        drain(terminal)
        val contextBefore = terminal.contextChanges.size
        val entered = CompletableDeferred<Unit>()
        val release = CompletableDeferred<Unit>()
        assertTrue(terminal.dispatch { entered.complete(Unit); release.await() })
        try {
            until("pump suspended") { entered.isCompleted }
            assertTrue(connection.deleteSurroundingText(600, 0))
            assertTrue(connection.commitText("ok", 1))
        } finally {
            release.complete(Unit)
        }
        drain(terminal)
        assertNull(ShadowToast.getTextOfLatestToast())

        val expected = List(600) { Recorded.Input(VtInput.Physical("DEL", 0u), 1u, 0uL) } +
            listOf(
                Recorded.Input(VtInput.Character('o'.code.toUInt(), false, 0u), 1u, 0uL),
                Recorded.Input(VtInput.Character('k'.code.toUInt(), false, 0u), 1u, 0uL),
            )
        assertEquals(expected.size, terminal.events.size)
        assertEquals(expected, terminal.events)
        // One context update from the 600 deletes and one from the subsequent commitText("ok").
        assertEquals(contextBefore + 2, terminal.contextChanges.size)
    }

    @Test(timeout = 60_000)
    fun shortTextAndModifiedTextStayCharacterByCharacter() = withEditor { terminal, _, controller, _, connection ->
        // Short text (<= 100 UTF-8 bytes) stays character-by-character and consumes one-shot Ctrl on the first char.
        controller.ctrlActive = true
        controller.ctrlLocked = false
        val shortText = "a\n🚀" + "测".repeat(30) // 1 + 1 + 4 + 90 = 96 UTF-8 bytes
        assertTrue(connection.setComposingText(shortText, 1))
        assertTrue(connection.finishComposingText())
        assertFalse("one-shot Ctrl must be consumed by the first character", controller.ctrlActive)

        // Locked Alt keeps even >100-byte text on the character-by-character path so every char carries Alt.
        controller.altActive = true
        controller.altLocked = true
        assertTrue(connection.commitText("x".repeat(120), 1))
        assertTrue("locked Alt must remain active", controller.altActive)
        drain(terminal)
        assertNull(ShadowToast.getTextOfLatestToast())

        val expected = mutableListOf<Recorded>()
        expected += Recorded.Input(VtInput.Character('a'.code.toUInt(), false, 4u), 1u, 0uL)
        expected += Recorded.Input(VtInput.Character('m'.code.toUInt(), false, 4u), 1u, 0uL)
        expected += Recorded.Input(VtInput.Character(0x1F680u, false, 0u), 1u, 0uL)
        repeat(30) { expected += Recorded.Input(VtInput.Character('测'.code.toUInt(), false, 0u), 1u, 0uL) }
        repeat(120) { expected += Recorded.Input(VtInput.Character('x'.code.toUInt(), false, 8u), 1u, 0uL) }
        assertEquals(expected, terminal.events)
    }

    @Test(timeout = 60_000)
    fun longCommitTextDuringAskingCarriesQuestionNumber() = withEditor(ready = false) { terminal, _, _, _, connection ->
        terminal.enter(Stage.ASKING, 1uL)
        val answer = "p".repeat(150) + "\r\n"
        assertTrue(connection.commitText(answer, 1))
        drain(terminal)
        assertNull(ShadowToast.getTextOfLatestToast())
        assertEquals(
            listOf(Recorded.Literal("p".repeat(150) + "\r", enter = false, question = 1uL)),
            terminal.events,
        )
    }

    @Test(timeout = 60_000)
    fun queueFullRejectsDispatchBarrierAndWholeCommitWhileCoalescingPendingControl() = withEditor { terminal, session, _, _, connection ->
        drain(terminal)
        terminal.events.clear()
        val entered = CompletableDeferred<Unit>()
        val release = CompletableDeferred<Unit>()
        assertTrue(terminal.dispatch { entered.complete(Unit); release.await() })
        try {
            until("pump suspended") { entered.isCompleted }
            repeat(KernelTerminal.COMMAND_CAPACITY) { assertTrue(terminal.dispatch {}) }
            assertFalse(terminal.dispatch {})
            assertNull(terminal.barrier())

            // A long commit while full is rejected as one write and warns once.
            assertTrue(connection.commitText("字".repeat(200), 1))
            session.updateSize(90, 24, 8, 16)
            TerminalPalette.show(TerminalPalette.Look(TerminalPalette.look.colors.reversed()))
            shadowOf(Looper.getMainLooper()).idle()
            session.updateSize(92, 24, 8, 16)
        } finally {
            release.complete(Unit)
        }
        drain(terminal)
        assertEquals(app.localized(R.string.terminal_input_rejected), ShadowToast.getTextOfLatestToast())
        val controls = terminal.events.filterIsInstance<Recorded.Control>().map { it.mutation }
        assertEquals(2, controls.size)
        assertTrue(controls[0] is VtMutation.Palette)
        assertEquals(VtMutation.Resize(VtSize(92, 24, 8, 16)), controls[1])
        assertTrue(terminal.events.none { it is Recorded.Input || it is Recorded.Literal })
    }

    private val enter = VtInput.Physical("ENTER", 0u)

    private fun follow(terminal: FakeKernelTerminal) {
        terminal.send(enter)
        terminal.write("tail")
    }

    private fun FakeKernelTerminal.input() = events.filterNot { it is Recorded.Control }

    private val following = listOf(
        Recorded.Input(enter, 1u, 0uL),
        Recorded.Literal("tail", false, 0uL),
    )

    @Test(timeout = 60_000)
    fun pasteResultOnlyAffectsInputAlreadyWaitingBehindIt() = withEditor { terminal, session, _, _, connection ->
        val screen = session.emulator as KernelScreen
        for (result in InputResult.entries) {
            drain(terminal)
            terminal.events.clear()
            val entered = CompletableDeferred<Unit>()
            val answer = CompletableDeferred<InputResult>()
            val decided = CompletableDeferred<Unit>()
            val resume = CompletableDeferred<Unit>()
            var refused = 0
            terminal.onPaste = { entered.complete(Unit); answer.await() }
            try {
                screen.paste("item")
                until("paste in kernel") { entered.isCompleted }
                // Keep the older keys queued even after the result is known.
                assertTrue(terminal.dispatch { decided.complete(Unit); resume.await() })
                assertTrue(connection.sendKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_ENTER)))
                assertTrue(connection.commitText("x", 1))
                session.write("first")
                terminal.submit("command", true) { refused++ }
                answer.complete(result)
                until("paste decided") { decided.isCompleted }
                follow(terminal)
            } finally {
                answer.complete(InputResult.CLOSED)
                resume.complete(Unit)
            }
            drain(terminal)
            val sent = buildList {
                add(Recorded.Input(VtInput.Paste("item"), 1u, 0uL))
                if (result == InputResult.ACCEPTED) {
                    add(Recorded.Input(enter, 1u, 0uL))
                    add(Recorded.Input(VtInput.Character('x'.code.toUInt(), false, 0u), 1u, 0uL))
                    add(Recorded.Literal("first", false, 0uL))
                    add(Recorded.Literal("command", true, 0uL))
                }
                addAll(following)
            }
            assertEquals(result.name, sent, terminal.input())
            assertEquals(if (result == InputResult.ACCEPTED) 0 else 1, refused)
        }
        assertEquals(app.localized(R.string.terminal_input_rejected), ShadowToast.getTextOfLatestToast())
    }

    @Test(timeout = 60_000)
    fun leavingTheTerminalDuringARejectedPasteDoesNotAffectAnotherSession() = withEditor { terminal, session, controller, view, _ ->
        val other = FakeKernelTerminal()
        val another = TerminalController(app)
        val second = HostTerminalSession(other, another)
        val resumeOther = CompletableDeferred<Unit>()
        val entered = CompletableDeferred<Unit>()
        val answer = CompletableDeferred<InputResult>()
        terminal.onPaste = { entered.complete(Unit); answer.await() }
        try {
            (session.emulator as KernelScreen).paste("item")
            until("first paste in kernel") { entered.isCompleted }
            follow(terminal)
            controller.view = null
            another.view = view
            view.setTerminalViewClient(another)
            view.attachSession(second)
            other.enter(Stage.READY)
            assertTrue(other.dispatch { resumeOther.await() })
            follow(other)
            answer.complete(InputResult.BUSY)
            drain(terminal)
            resumeOther.complete(Unit)
            drain(other)
            assertEquals(following, other.input())
            assertEquals(listOf(Recorded.Input(VtInput.Paste("item"), 1u, 0uL)), terminal.input())
            another.view = null
            controller.view = view
            view.setTerminalViewClient(controller)
            view.attachSession(session)
            terminal.events.clear()
            follow(terminal)
            drain(terminal)
            assertEquals(following, terminal.input())
        } finally {
            answer.complete(InputResult.CLOSED)
            resumeOther.complete(Unit)
            another.view = null
            other.end()
            second.dispose()
        }
    }

    @Test(timeout = 60_000)
    fun aSecondPasteKeepsItsOwnInputAfterTheFirstFails() = withEditor { terminal, session, _, _, _ ->
        val screen = session.emulator as KernelScreen
        val mouse = VtInput.Mouse(1u, 2, 3, true)
        val first = CompletableDeferred<InputResult>()
        var count = 0
        terminal.onPaste = { if (++count == 1) first.await() else InputResult.ACCEPTED }
        try {
            screen.paste("one")
            follow(terminal)
            terminal.send(mouse)
            screen.paste("two")
            follow(terminal)
        } finally {
            first.complete(InputResult.TOO_LARGE)
        }
        drain(terminal)
        assertEquals(
            listOf(
                Recorded.Input(VtInput.Paste("one"), 1u, 0uL),
                Recorded.Input(mouse, 1u, 0uL),
                Recorded.Input(VtInput.Paste("two"), 1u, 0uL),
            ) + following,
            terminal.input(),
        )
    }

    @Test(timeout = 60_000)
    fun aMissingInputMethodCommitDoesNotSubmitAPartialLine() = checkTypedBlock(fromIme = true)

    @Test(timeout = 60_000)
    fun aMissingTextBlockDoesNotSubmitAPartialLine() = checkTypedBlock(fromIme = false)

    private fun checkTypedBlock(fromIme: Boolean) = withEditor { terminal, _, _, _, connection ->
        val text = "a".repeat(101)
        for (result in InputResult.entries + null) {
            drain(terminal)
            terminal.events.clear()
            val entered = CompletableDeferred<Unit>()
            val answer = CompletableDeferred<Unit>()
            val decided = CompletableDeferred<Unit>()
            val resume = CompletableDeferred<Unit>()
            var refused = 0
            terminal.onLiteral = {
                entered.complete(Unit)
                answer.await()
                result ?: error("write interrupted")
            }
            try {
                if (fromIme) assertTrue(connection.commitText(text, 1))
                else terminal.submit(text, false) { refused++ }
                until("writing text") { entered.isCompleted }
                assertTrue(terminal.dispatch { decided.complete(Unit); resume.await() })
                terminal.send(enter)
                terminal.write("old")
                answer.complete(Unit)
                until("write decided") { decided.isCompleted }
                terminal.onLiteral = { InputResult.ACCEPTED }
                follow(terminal)
            } finally {
                answer.complete(Unit)
                resume.complete(Unit)
            }
            drain(terminal)
            val sent = buildList {
                add(Recorded.Literal(text, false, 0uL))
                if (result != null && result != InputResult.BUSY && result != InputResult.TOO_LARGE) {
                    add(Recorded.Input(enter, 1u, 0uL))
                    add(Recorded.Literal("old", false, 0uL))
                }
                addAll(following)
            }
            assertEquals(result.toString(), sent, terminal.input())
            assertEquals(if (fromIme || result == InputResult.ACCEPTED) 0 else 1, refused)
        }
    }

    @Test(timeout = 60_000)
    fun rejectedAttachmentInsertionDoesNotOwnTheNextEnter() = withEditor { terminal, _, _, _, _ ->
        val entered = CompletableDeferred<Unit>()
        val answer = CompletableDeferred<InputResult>()
        terminal.onPaste = { entered.complete(Unit); answer.await() }
        coroutineScope {
            val inserted = async { terminal.insert("path", null) }
            val held = CompletableDeferred<Unit>()
            val resume = CompletableDeferred<Unit>()
            try {
                until("inserting attachment path") { entered.isCompleted }
                assertTrue(terminal.dispatch { held.complete(Unit); resume.await() })
                until("pump held behind insertion") { held.isCompleted }
                follow(terminal)
                answer.complete(InputResult.BUSY)
                until("insertion refused") { inserted.isCompleted }
                assertFalse(inserted.await())
            } finally {
                answer.complete(InputResult.CLOSED)
                resume.complete(Unit)
            }
        }
        drain(terminal)
        assertEquals(listOf(Recorded.Input(VtInput.Paste("path"), 1u, 0uL)) + following, terminal.input())
    }

    // These refusals happen at admission, before the pump sees a paste.
    // Earlier input and new keys after the refusal must both survive.
    @Test(timeout = 60_000)
    fun localPasteLimitsLeaveEarlierAndLaterInputAlone() = withEditor { terminal, session, _, _, _ ->
        val limit = 1 shl 20
        val screen = session.emulator as KernelScreen
        for (pending in listOf(false, true)) {
            drain(terminal)
            terminal.events.clear()
            val entered = CompletableDeferred<Unit>()
            val resume = CompletableDeferred<Unit>()
            val earlier = if (pending) "a".repeat(limit - 32) else "earlier"
            assertTrue(terminal.dispatch { entered.complete(Unit); resume.await() })
            try {
                until("pump held") { entered.isCompleted }
                session.write(earlier)
                screen.paste("x".repeat(if (pending) 33 else limit + 1))
                follow(terminal)
            } finally {
                resume.complete(Unit)
            }
            drain(terminal)
            assertTrue(terminal.input() == listOf(Recorded.Literal(earlier, false, 0uL)) + following)
        }
        assertEquals(app.localized(R.string.terminal_input_rejected), ShadowToast.getTextOfLatestToast())
    }

    @Test(timeout = 60_000)
    fun fullChannelRejectsOnlyThePasteOnceRoomReturns() = withEditor { terminal, session, _, _, _ ->
        drain(terminal)
        terminal.events.clear()
        val entered = CompletableDeferred<Unit>()
        val resume = CompletableDeferred<Unit>()
        val space = CompletableDeferred<Unit>()
        val finish = CompletableDeferred<Unit>()
        assertTrue(terminal.dispatch { entered.complete(Unit); resume.await() })
        try {
            until("pump held") { entered.isCompleted }
            repeat(2) { assertTrue(terminal.dispatch {}) }
            assertTrue(terminal.dispatch { space.complete(Unit); finish.await() })
            repeat(KernelTerminal.COMMAND_CAPACITY - 3) { assertTrue(terminal.dispatch {}) }
            assertFalse(terminal.dispatch {})
            (session.emulator as KernelScreen).paste("item")
            resume.complete(Unit)
            until("space available") { space.isCompleted }
            follow(terminal)
        } finally {
            resume.complete(Unit)
            finish.complete(Unit)
        }
        drain(terminal)
        assertEquals(following, terminal.input())
        assertEquals(app.localized(R.string.terminal_input_rejected), ShadowToast.getTextOfLatestToast())
    }
}
