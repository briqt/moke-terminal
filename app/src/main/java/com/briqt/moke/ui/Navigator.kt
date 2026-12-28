package com.briqt.moke.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import kotlin.coroutines.resume
import kotlinx.coroutines.suspendCancellableCoroutine

/**
 * Where the user is. A page moves on by itself with [change]; what is beside it uses [leave], which lets a page with a
 * draft ask first.
 */
@Stable
internal class Navigator {
    var workspace by mutableStateOf(Workspace())
        private set
    var room by mutableStateOf(WorkspaceRoom.ONE)
        private set
    /** Another object with every page that is opened, so that a late answer can tell whether it is still wanted. */
    var visit by mutableStateOf(Any())
        private set
    /** Those that lie over others come later. */
    private class Draft(val ask: Ask, val blocksReload: () -> Boolean)
    private val drafts = mutableStateListOf<Draft>()

    val screen: Screen get() = workspace.screen

    /** While set, whatever way leads to a page that changes something ends before it, and one that is open is left. */
    var moved = false
        set(value) {
            field = value
            change { this }
        }

    fun change(step: Workspace.() -> Workspace) {
        val before = workspace
        val next = before.step().let { if (moved) it.afterMoving() else it }
        if (next.screen !== before.screen || next.screen == Screen.Home && next.tab != before.tab) visit = Any()
        workspace = next
    }

    fun go(next: Screen) = change { go(next) }

    /** Asks the page for its draft if [step] would take it away. */
    fun leave(step: Workspace.() -> Workspace) {
        if (workspace.step().screen === workspace.screen) change(step) else ask { change(step) }
    }

    private class Question(val of: Draft, val kept: () -> Unit)
    private var open by mutableStateOf<Question?>(null)

    private enum class LanguageChange { SELECTED, RESTORED }
    private var languagePending by mutableStateOf<LanguageChange?>(null)
    private var languageWrite by mutableStateOf<Any?>(null)

    /** The displayed language stays selected until the activity actually changes. */
    fun selectLanguage(current: String, tag: String, stored: String = current, write: ((String) -> Unit) -> Unit) {
        if (moved || workspace.tab != HomeTab.Settings) return
        fun submit() {
            if (moved || workspace.tab != HomeTab.Settings) return
            val ticket = Any()
            languageWrite = ticket
            write { saved ->
                if (languageWrite === ticket) {
                    languageWrite = null
                    if (saved == current) languagePending = null
                    else if (saved == tag) languagePending = LanguageChange.SELECTED
                }
            }
        }
        if (current != tag) ask { submit() }
        // Cancelling a pending change does not require giving up a draft.
        else if (stored != current || languageWrite != null) submit()
    }

    fun languageRestored() {
        if (languagePending == null) languagePending = LanguageChange.RESTORED
    }

    val canReloadLanguage: Boolean get() = languagePending != null && languageWrite == null &&
        (languagePending == LanguageChange.SELECTED || screen !is Screen.SyncBackup) &&
        open == null && drafts.none { it.blocksReload() }

    fun consumeLanguageChange(expectedVisit: Any): Boolean {
        if (visit !== expectedVisit || !canReloadLanguage) return false
        languagePending = null
        return true
    }

    /**
     * Runs [then] once there is no draft left: at once, or when the user gave it up. [kept] if they did not, or are
     * being asked for something else already.
     */
    fun ask(kept: () -> Unit = {}, then: () -> Unit) { if (open == null) ask(drafts.toList(), kept, then) else kept() }

    private fun ask(left: List<Draft>, kept: () -> Unit, then: () -> Unit) {
        val top = left.lastOrNull() ?: return then()
        val question = Question(top, kept).also { open = it }
        top.ask { givenUp ->
            if (open === question) {
                open = null
                if (givenUp) ask(left.dropLast(1), kept, then) else kept()
            }
        }
    }

    /** The same for what is under way already, which ends here if the draft is kept. */
    suspend fun clear() = suspendCancellableCoroutine { waiting -> ask(kept = { waiting.cancel() }) { waiting.resume(Unit) } }

    fun resize(next: WorkspaceRoom) {
        val before = room
        room = next
        change { fit(next, before) }
    }

    /** The font changed, which decides only about what is opened from now on. */
    fun measure(next: WorkspaceRoom) { room = next }

    fun guard(blocksReload: () -> Boolean = { true }, asks: Ask): () -> Unit {
        val draft = Draft(asks, blocksReload)
        drafts += draft
        return {
            drafts -= draft
            // Gone with its page before the user answered.
            open?.takeIf { it.of === draft }?.let { open = null; it.kept() }
        }
    }
}

/** Answers whether the page has no draft any more, for which it may have to ask the user. */
internal typealias Ask = (answer: (givenUp: Boolean) -> Unit) -> Unit

internal val LocalNavigator = staticCompositionLocalOf<Navigator?> { null }

/** While this is shown, whatever leads away from the page goes through [asks]. */
@Composable
internal fun LeaveGuard(blocksReload: () -> Boolean = { true }, asks: Ask) {
    val current by rememberUpdatedState(asks)
    val blocked by rememberUpdatedState(blocksReload)
    val navigator = LocalNavigator.current ?: return
    DisposableEffect(navigator) {
        val end = navigator.guard({ blocked() }) { current(it) }
        onDispose { end() }
    }
}
