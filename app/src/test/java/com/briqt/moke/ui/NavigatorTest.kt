package com.briqt.moke.ui

import com.briqt.moke.data.NetworkKind
import com.briqt.moke.sync.RemoteBackup
import com.briqt.moke.sync.RemoteFile
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.async
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class NavigatorTest {
    private val nav = Navigator()
    private val asked = mutableListOf<String>()
    private val answers = mutableMapOf<String, (Boolean) -> Unit>()
    private fun draft(name: String) = nav.guard { asked += name; answers[name] = it }

    @Test
    fun choosingAnotherLanguageUsesTheEditorsLeaveDecision() {
        val wide = WorkspaceRoom.of(1280, 800, 552f)
        nav.resize(wide)
        nav.change { select(HomeTab.Settings, wide).go(Screen.SyncSetup) }
        draft("setup")
        var writes = 0
        fun pick(tag: String) = nav.selectLanguage("", tag) { writes++; it(tag) }
        pick("")
        assertTrue(asked.isEmpty())
        pick("en")
        assertEquals(listOf("setup"), asked)
        answers.getValue("setup")(false)
        assertEquals(0, writes)
        assertEquals(Screen.SyncSetup, nav.screen)
        pick("en")
        nav.go(Screen.Sync)
        answers.getValue("setup")(true)
        assertEquals(1, writes)
    }

    @Test
    fun aLateLanguageChangeCannotRecreateOverAnotherDraft() {
        val wide = WorkspaceRoom.of(1280, 800, 552f)
        nav.resize(wide)
        nav.change { select(HomeTab.Settings, wide).go(Screen.SyncSetup) }
        var busy = false
        val leave = nav.guard(blocksReload = { busy }) { it(true) }
        val original = nav.visit
        nav.selectLanguage("", "en") { it("en") }
        assertTrue(nav.canReloadLanguage)
        busy = true
        assertFalse(nav.consumeLanguageChange(original))
        busy = false
        assertTrue(nav.consumeLanguageChange(original))
        assertEquals(Screen.SyncSetup, nav.screen)
        assertFalse(nav.consumeLanguageChange(original))
        leave()

        nav.go(Screen.SyncBackup(RemoteBackup(RemoteFile("backup", 1, null), null)))
        nav.languageRestored()
        assertFalse(nav.consumeLanguageChange(nav.visit))
        nav.go(Screen.NetworkEdit(NetworkKind.PROXY, null, Screen.Networks))
        val done = draft("network")
        assertFalse(nav.canReloadLanguage)
        assertFalse(nav.consumeLanguageChange(nav.visit))
        done()
        nav.go(Screen.Networks)
        assertFalse(nav.consumeLanguageChange(original))
        assertTrue(nav.consumeLanguageChange(nav.visit))
    }

    @Test
    fun anExplicitChoiceAppliesOnTheRestoreResultPage() {
        val wide = WorkspaceRoom.of(1280, 800, 552f)
        val backup = Screen.SyncBackup(RemoteBackup(RemoteFile("backup", 1, null), null))
        nav.resize(wide)
        nav.change { select(HomeTab.Settings, wide).go(backup) }
        nav.languageRestored()
        assertFalse(nav.canReloadLanguage)
        nav.go(Screen.NetworkEdit(NetworkKind.TAILSCALE, "key", backup))
        val leave = draft("login")
        nav.selectLanguage("zh", "en") { it("en") }
        nav.go(backup)
        answers.getValue("login")(true)
        leave()
        nav.languageRestored()
        assertTrue(nav.consumeLanguageChange(nav.visit))

        val password = nav.guard { it(true) }
        nav.selectLanguage("en", "zh") { it("zh") }
        assertFalse(nav.consumeLanguageChange(nav.visit))
        password()
        assertTrue(nav.consumeLanguageChange(nav.visit))
    }

    @Test
    fun reselectingTheVisibleLanguageCancelsPendingChangesWithoutDiscardingInput() {
        val wide = WorkspaceRoom.of(1280, 800, 552f)
        nav.resize(wide)
        nav.change { select(HomeTab.Settings, wide).go(Screen.SyncSetup) }
        lateinit var first: (String) -> Unit
        nav.selectLanguage("zh", "en") { first = it }
        val end = draft("new input")
        lateinit var last: (String) -> Unit
        nav.selectLanguage("zh", "zh", stored = "en") { last = it }
        assertTrue(asked.isEmpty())
        nav.languageRestored()
        end()
        assertFalse(nav.canReloadLanguage)
        last("zh")
        first("en")
        assertFalse(nav.canReloadLanguage)

        nav.languageRestored()
        val other = draft("another input")
        nav.selectLanguage("zh", "en", stored = "en") { it("en") }
        assertEquals(listOf("another input"), asked)
        answers.getValue("another input")(false)
        nav.selectLanguage("zh", "zh", stored = "en") { it("zh") }
        other()
        assertFalse(nav.canReloadLanguage)
    }

    @Test
    fun everyDraftIsAskedForFromTheTopDown() {
        draft("host")
        val over = draft("network over it")
        var went = 0
        var kept = 0
        nav.ask(kept = { kept++ }) { went++ }
        assertEquals(listOf("network over it"), asked)
        answers.getValue("network over it")(true)
        assertEquals(listOf("network over it", "host"), asked)
        assertEquals(0, went)
        answers.getValue("host")(false)
        assertEquals(0 to 1, went to kept)
        over()
        asked.clear()
        nav.ask { went++ }
        answers.getValue("host")(true)
        assertEquals(1, went)
    }

    @Test
    fun oneQuestionIsOpenAtATimeAndEveryOneIsAnsweredOnce() {
        val said = mutableListOf<String>()
        val end = draft("document")
        nav.ask(kept = { said += "first kept" }) { said += "first" }
        nav.ask(kept = { said += "second kept" }) { said += "second" }
        assertEquals(listOf("document"), asked)
        assertEquals(listOf("second kept"), said)
        val answer = answers.getValue("document")
        end()
        assertEquals("gone before it was answered", listOf("second kept", "first kept"), said)
        answer(true)
        assertEquals(2, said.size)
        nav.ask { said += "third" }
        assertEquals("third", said.last())
    }

    @Test
    fun whatIsUnderWayEndsWhenTheDraftIsKept() = runBlocking {
        nav.clear()
        draft("host")
        val first = async(start = CoroutineStart.UNDISPATCHED) { nav.clear() }
        assertFalse(first.isCompleted)
        answers.getValue("host")(false)
        first.join()
        assertTrue(first.isCancelled)
        val second = async(start = CoroutineStart.UNDISPATCHED) { nav.clear() }
        answers.getValue("host")(true)
        second.join()
        assertFalse(second.isCancelled)
    }

    @Test
    fun onlyAStepThatTakesThePageAwayAsks() {
        nav.go(Screen.Edit(null, Screen.Home))
        draft("host")
        nav.leave { dismissList() }
        assertEquals(emptyList<String>(), asked)
        nav.leave { go(Screen.Home) }
        assertEquals(listOf("host"), asked)
        assertTrue(nav.screen is Screen.Edit)
        answers.getValue("host")(true)
        assertEquals(Screen.Home, nav.screen)
    }

    @Test
    fun onceAnotherAppHasTakenOverNoWayLeadsToAChange() {
        val wide = WorkspaceRoom.of(1280, 800, 80 * 6.9f)
        val terminal = Screen.Terminal("a")
        fun forms(back: Screen) = listOf(Screen.Edit("h", back), Screen.NetworkEdit(NetworkKind.PROXY, null, back), Screen.KeyEdit(null, KeyCreateMode.GENERATE, back),
            Screen.SshImport(back))
        for (back in listOf(terminal, Screen.Home)) for (form in forms(back)) {
            nav.moved = false
            nav.change { Workspace() }
            nav.go(form)
            assertEquals(form, nav.screen)
            nav.moved = true
            assertEquals("one that is open is left", back, nav.screen)
            nav.go(form)
            assertEquals("and does not open again", back, nav.screen)
        }
        nav.moved = false
        nav.change { Workspace() }
        nav.go(terminal)
        nav.go(Screen.SshImport(Screen.Edit(null, terminal)))
        nav.moved = true
        assertEquals(terminal, nav.screen)
        // The keys that imported hosts still need are asked for on a page that leads back to no other.
        nav.moved = false
        nav.change { Workspace() }
        nav.go(Screen.SshImportKeys(1, emptyList()))
        nav.moved = true
        assertEquals(Screen.Home, nav.screen)
        // A wide window fills the middle with a page of the settings by itself.
        nav.resize(wide)
        nav.change { select(HomeTab.Settings, wide) }
        assertEquals(HomeTab.Settings to Screen.Home, nav.workspace.tab to nav.screen)
        for (page in listOf(Screen.Networks, Screen.Keys, Screen.Sync, Screen.SyncSetup, Screen.Appearance, Screen.Fonts, Screen.TerminalSettings)) {
            nav.go(page)
            assertEquals(Screen.Home, nav.screen)
        }
        // What was open goes on.
        val document = Screen.FileViewer.FromPanel("h", terminal)
        nav.go(terminal)
        nav.go(document)
        assertEquals(document, nav.screen)
        nav.moved = false
        nav.go(forms(terminal).first())
        assertEquals(forms(terminal).first(), nav.screen)
    }
}
