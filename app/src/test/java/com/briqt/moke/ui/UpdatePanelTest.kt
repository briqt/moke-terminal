package com.briqt.moke.ui

import android.app.Application
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Canvas
import android.os.Looper
import android.view.inspector.WindowInspector
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.node.RootForTest
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.core.view.allViews
import androidx.test.core.app.ApplicationProvider
import com.briqt.moke.R
import com.briqt.moke.core.uniffi.ReleaseChanges
import com.briqt.moke.core.uniffi.ReleaseContents
import com.briqt.moke.core.uniffi.ReleaseNotes
import com.briqt.moke.ui.theme.MokeTheme
import com.briqt.moke.update.UpdateInstaller
import com.briqt.moke.update.UpdateRelease
import com.briqt.moke.update.WorkInUse
import java.time.Duration
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.job
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], application = Application::class, qualifiers = "w411dp-h891dp")
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class UpdatePanelTest {
    private val app = ApplicationProvider.getApplicationContext<Application>()
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val release = UpdateRelease("v0.3.0", "https://example.invalid/releases/tag/v0.3.0")

    @After fun finish() = runBlocking { withTimeout(10_000) { scope.coroutineContext.job.cancelAndJoin() } }

    private fun text(id: Int, vararg parts: Any) = app.getString(id, *parts)

    private val packaged = ReleaseContents(packageBytes = 28_000_000, hasNotes = true)

    /** Runs for a second. The window of a sheet is laid out only when it is drawn, so every frame draws it. */
    private fun settle() {
        val canvas = Canvas(Bitmap.createBitmap(1, 1, Bitmap.Config.ARGB_8888))
        repeat(60) {
            Snapshot.sendApplyNotifications()
            shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(17))
            WindowInspector.getGlobalWindowViews().forEach { it.draw(canvas) }
        }
    }

    private fun List<SemanticsNode>.saying(label: String) =
        single { it.config.getOrNull(SemanticsProperties.Text)?.singleOrNull()?.text == label }

    private fun List<SemanticsNode>.press(label: String) {
        val button = generateSequence(saying(label)) { it.parent }.first { SemanticsActions.OnClick in it.config }
        assertTrue(button.config[SemanticsActions.OnClick].action!!.invoke())
        settle()
    }

    /** The texts of the panel in [state], where [contents] and [notes] are what was read of the release. */
    private fun panel(
        work: WorkInUse, contents: ReleaseContents?, state: UpdateInstaller.State = UpdateInstaller.State.Idle,
        notes: ReleaseNotes? = null, loading: Boolean = false,
        installer: UpdateInstaller = UpdateInstaller(app, scope, interrupts = { false }, otherInstalled = { false }),
        inspect: (() -> List<SemanticsNode>) -> Unit = {},
    ): List<String> {
        val window = Robolectric.buildActivity(ComponentActivity::class.java).setup()
        try {
            window.get().setContent { MokeTheme { UpdateSheet(installer, release, state, { work }, contents, notes, loading) } }
            settle()
            fun all(node: SemanticsNode): List<SemanticsNode> = listOf(node) + node.children.flatMap(::all)
            fun nodes() = WindowInspector.getGlobalWindowViews().flatMap { it.allViews.filterIsInstance<RootForTest>() }
                .flatMap { all(it.semanticsOwner.unmergedRootSemanticsNode) }
            inspect(::nodes)
            val shown = nodes().flatMap { node -> node.config.getOrNull(SemanticsProperties.Text).orEmpty().map { it.text } }
            assertTrue("the panel is not there: $shown", when (state) {
                is UpdateInstaller.State.Downloading -> text(R.string.update_downloading_title, release.version) in shown
                is UpdateInstaller.State.Failed -> true
                UpdateInstaller.State.NeedsPermission -> text(R.string.update_permission_title) in shown
                else -> text(R.string.new_version, release.version) in shown
            })
            return shown
        } finally {
            window.pause().stop().destroy()
            shadowOf(Looper.getMainLooper()).idle()
        }
    }

    @Test fun longNotesScrollWithoutMovingTheHeadingOrTheAction() {
        val items = List(36) { "Change $it" }
        val notes = ReleaseNotes(listOf("Summary"), listOf(ReleaseChanges("Group", items)))
        val changelog = { text(R.string.about_changelog) }
        val idle = UpdateInstaller.State.Idle
        val ready = UpdateInstaller.State.Ready(replacesThisApp = true)
        for ((size, state) in listOf(
            "zh-rTW-w360dp-h800dp-port" to idle, "de-w320dp-h720dp-port" to idle, "de-w800dp-h360dp-land" to ready,
        )) {
            RuntimeEnvironment.setQualifiers(size)
            RuntimeEnvironment.setFontScale(2f)
            val title = text(R.string.new_version, release.version)
            val action = text(if (state == idle) R.string.update_download_install else R.string.update_install)
            panel(WorkInUse(0, 0), packaged, state, notes) { nodes ->
                fun visible(label: String) = nodes().saying(label).boundsInRoot.also { assertFalse("$size $label", it.isEmpty) }
                fun scrollTo(index: Int) {
                    val scroll = nodes().single { SemanticsActions.ScrollToIndex in it.config }
                    assertTrue(scroll.config[SemanticsActions.ScrollToIndex].action!!.invoke(index))
                    settle()
                }
                settle()
                visible("Summary")
                scrollTo(1)
                nodes().press(changelog())
                val top = visible(title)
                val bottom = visible(action)
                val browser = text(R.string.update_browser)
                if (state == idle) assertTrue(visible(browser).top > bottom.bottom)
                scrollTo(items.size + 2)
                visible(items.last())
                assertEquals(top, visible(title))
                assertEquals(bottom, visible(action))
                if (state == idle) assertTrue(visible(browser).top > bottom.bottom)
            }
        }
    }

    @Test fun theChangelogOpensInPlaceBelowTheSummary() {
        val notes = ReleaseNotes(listOf("First", "Second"),
            listOf(ReleaseChanges("Added", listOf("Something")), ReleaseChanges("Fixed", listOf("Another"))))
        val changelog = text(R.string.about_changelog)
        val changes = listOf("Added", "Something", "Fixed", "Another")
        panel(WorkInUse(0, 0), packaged, notes = notes) { nodes ->
            fun shown() = nodes().flatMap { it.config.getOrNull(SemanticsProperties.Text).orEmpty() }.map { it.text }
                .filter { it in notes.summary || it == changelog || it in changes }
            settle()
            assertEquals(notes.summary + changelog, shown())
            nodes().press(changelog)
            assertEquals(notes.summary + changelog + changes, shown())
            nodes().press(changelog)
            assertEquals(notes.summary + changelog, shown())
        }
        assertFalse(changelog in panel(WorkInUse(0, 0), packaged, notes = ReleaseNotes(listOf("Only"), emptyList())))
    }

    /** With the row at the lower edge, nothing would seem to happen. */
    @Test fun aChangelogOpenedAtTheLowerEdgeComesIntoView() {
        RuntimeEnvironment.setQualifiers("de-w320dp-h640dp-port")
        RuntimeEnvironment.setFontScale(1.5f)
        val summary = List(3) { "A line of the summary that is long enough to take up three lines or more, number $it" }
        val notes = ReleaseNotes(summary, listOf(ReleaseChanges("Added", List(9) { "Change $it" })))
        panel(WorkInUse(0, 0), packaged, notes = notes) { nodes ->
            settle()
            val list = nodes().single { SemanticsActions.ScrollToIndex in it.config }
            assertTrue(list.config[SemanticsActions.ScrollBy].action!!.invoke(0f, 10_000f))
            settle()
            nodes().press(text(R.string.about_changelog))
            assertFalse(nodes().saying("Change 0").boundsInRoot.isEmpty)
        }
    }

    @Test fun withoutNotesTheReleasePageTakesThePlaceOfTheSummary() {
        val link = text(R.string.update_notes)
        val install = text(R.string.update_download_install)
        for (contents in listOf(null, packaged, ReleaseContents(28_000_000, hasNotes = false))) {
            assertFalse(link in panel(WorkInUse(0, 0), contents, loading = true))
            val shown = panel(WorkInUse(0, 0), contents) { nodes ->
                nodes().press(link)
                assertEquals(release.pageUrl, shadowOf(app).nextStartedActivity.dataString)
            }
            assertTrue(shown.toString(), shown.indexOf(link) in 1 until shown.indexOf(install))
        }
        assertFalse(link in panel(WorkInUse(0, 0), packaged, notes = ReleaseNotes(listOf("Summary"), emptyList())))
    }

    @Test fun dividerOnlyShowsWhenMoreNotesRemainBelow() {
        for (count in listOf(1, 60)) {
            val notes = ReleaseNotes(listOf("Summary"), listOf(ReleaseChanges("Fixed", List(count) { "Item $it" })))
            panel(WorkInUse(0, 0), packaged, notes = notes) { nodes ->
                fun divider() = nodes().any { it.config.getOrNull(SemanticsProperties.TestTag) == "update_notes_divider" }
                settle()
                assertFalse(divider())
                nodes().press(text(R.string.about_changelog))
                assertEquals(count > 1, divider())
                if (count > 1) {
                    val list = nodes().single { SemanticsActions.ScrollToIndex in it.config }
                    assertTrue(list.config[SemanticsActions.ScrollToIndex].action!!.invoke(count + 2))
                    settle()
                    assertFalse(divider())
                }
            }
        }
    }

    @Test fun whatWouldBeCutIsSaidOnlyOnceThePackageIsKnownToReplaceThisApp() {
        val notes = ReleaseNotes(listOf("A highlight"), emptyList())
        val two = app.resources.getQuantityString(R.plurals.update_interrupts_sessions, 2, 2)
        val transfers = text(R.string.update_interrupts_transfers)
        fun said(state: UpdateInstaller.State, work: WorkInUse = WorkInUse(2, 1)) = panel(work, packaged, state, notes)
        val ready = said(UpdateInstaller.State.Ready(replacesThisApp = true))
        assertTrue(ready.toString(), two in ready && "A highlight" in ready)
        assertTrue(transfers in said(UpdateInstaller.State.Ready(replacesThisApp = true), WorkInUse(0, 1)))
        for (unknown in listOf(
            UpdateInstaller.State.Idle, UpdateInstaller.State.Failed(UpdateInstaller.Failure.NETWORK),
            UpdateInstaller.State.Ready(replacesThisApp = false),
        )) {
            val shown = said(unknown)
            assertFalse(shown.toString(), two in shown || transfers in shown)
        }
    }

    @Test(timeout = 40_000) fun githubOpensTheOfferedReleaseFromTheDownloadAndRetryPanels() {
        val details = ReleaseContents(1_000_000, hasNotes = false)
        val browser = text(R.string.update_browser)
        val work = WorkInUse(0, 0)
        val resume = CountDownLatch(1)
        val installer = UpdateInstaller(app, scope, interrupts = { false }, otherInstalled = { false },
            canInstallPackages = { true }, downloadUrl = {
                check(resume.await(15, TimeUnit.SECONDS))
                throw java.io.IOException("Download held for the panel test")
            })
        try {
            installer.openPanel(release)
            installer.start(release)
            val downloading = installer.state.value
            assertTrue(downloading is UpdateInstaller.State.Downloading)
            // Use determinate progress for the view so the animation clock can idle. The real
            // request stays at the URL provider until after the click and return to the foreground.
            for (state in listOf(UpdateInstaller.State.Idle, UpdateInstaller.State.Downloading(2100, 1_000_000),
                UpdateInstaller.State.Failed(UpdateInstaller.Failure.NETWORK))) {
                val shown = panel(work, details, state, installer = installer) { nodes ->
                    settle()
                    nodes().press(browser)
                    val intent = shadowOf(app).nextStartedActivity
                    assertEquals(Intent.ACTION_VIEW, intent.action)
                    assertEquals(release.pageUrl, intent.dataString)
                    if (state is UpdateInstaller.State.Downloading) {
                        assertEquals(downloading, installer.state.value)
                        installer.onForeground()
                        assertEquals(downloading, installer.state.value)
                        assertEquals(release, installer.panel.value)
                    }
                }
                assertEquals(1, shown.count { it == browser })
                if (state is UpdateInstaller.State.Downloading) {
                    assertTrue(text(R.string.action_cancel) in shown && text(R.string.update_hide) in shown)
                }
                if (state is UpdateInstaller.State.Failed) {
                    assertTrue(text(R.string.action_retry) in shown && text(R.string.action_close) in shown)
                }
            }
        } finally {
            installer.cancel()
            resume.countDown()
        }
        val missing = panel(work, null, UpdateInstaller.State.Failed(UpdateInstaller.Failure.MISSING))
        assertTrue(browser in missing && text(R.string.action_retry) !in missing)
        assertTrue(browser in panel(work, details, UpdateInstaller.State.NeedsPermission))
    }

    @Test fun aReleaseWithoutThePackageLeadsToTheBrowser() {
        val none = panel(WorkInUse(0, 0), ReleaseContents(null, hasNotes = false))
        assertTrue(none.toString(), text(R.string.update_browser) in none && text(R.string.update_no_package) in none)
        assertFalse(text(R.string.update_download_install) in none)
        // Where the release could not be read, the download is still offered and says for itself what it finds.
        assertTrue(text(R.string.update_download_install) in panel(WorkInUse(0, 0), null))
    }
}
