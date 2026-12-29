package com.briqt.moke.ui

import android.app.Application
import android.content.Intent
import android.os.Looper
import android.view.inspector.WindowInspector
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.ui.node.RootForTest
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.core.view.allViews
import androidx.test.core.app.ApplicationProvider
import com.briqt.moke.R
import com.briqt.moke.ui.theme.MokeTheme
import com.briqt.moke.update.ReleaseDetails
import com.briqt.moke.update.ReleaseNotes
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

    /** The texts of the panel in [state], where [details] is what was read of the release. */
    private fun panel(
        work: WorkInUse, details: ReleaseDetails?, state: UpdateInstaller.State = UpdateInstaller.State.Idle,
        notes: Map<String, ReleaseNotes> = emptyMap(),
        installer: UpdateInstaller = UpdateInstaller(app, scope, interrupts = { false }, otherInstalled = { false }),
        inspect: (() -> List<SemanticsNode>) -> Unit = {},
    ): List<String> {
        val window = Robolectric.buildActivity(ComponentActivity::class.java).setup()
        try {
            window.get().setContent { MokeTheme { UpdateSheet(installer, release, state, { work }, details, notes) } }
            shadowOf(Looper.getMainLooper()).idle()
            fun all(node: SemanticsNode): List<SemanticsNode> = listOf(node) + node.children.flatMap(::all)
            fun nodes() = WindowInspector.getGlobalWindowViews().flatMap { it.allViews.filterIsInstance<RootForTest>() }
                .flatMap { all(it.semanticsOwner.unmergedRootSemanticsNode) }
            inspect(::nodes)
            val shown = nodes().flatMap { node -> node.config.getOrNull(SemanticsProperties.Text).orEmpty().map { it.text } }
            assertTrue("the panel is not there: $shown", when (state) {
                is UpdateInstaller.State.Downloading -> text(R.string.update_downloading_title, release.tag) in shown
                is UpdateInstaller.State.Failed -> true
                UpdateInstaller.State.NeedsPermission -> text(R.string.update_permission_title) in shown
                else -> text(R.string.new_version, release.tag) in shown
            })
            return shown
        } finally {
            window.pause().stop().destroy()
            shadowOf(Looper.getMainLooper()).idle()
        }
    }

    @Test fun longNotesScrollWithoutMovingTheHeadingOrTheAction() {
        val items = List(36) { "Change $it" }
        val group = ReleaseNotes.Section("Group", items)
        val notes = mapOf(
            "zh" to ReleaseNotes(listOf("Chinese"), listOf(group)),
            "en" to ReleaseNotes(listOf("English"), listOf(group)),
        )
        val idle = UpdateInstaller.State.Idle
        val ready = UpdateInstaller.State.Ready(replacesThisApp = true)
        for ((size, state, highlight) in listOf(
            Triple("zh-rTW-w360dp-h800dp-port", idle, "Chinese"),
            Triple("de-w320dp-h720dp-port", idle, "English"),
            Triple("de-w800dp-h360dp-land", ready, "English"),
        )) {
            RuntimeEnvironment.setQualifiers(size)
            RuntimeEnvironment.setFontScale(2f)
            val title = text(R.string.new_version, release.tag)
            val action = text(if (state == idle) R.string.update_download_install else R.string.update_install)
            panel(WorkInUse(0, 0), ReleaseDetails(listOf("Legacy"), 28_000_000), state, notes) { nodes ->
                fun visible(label: String) = nodes().single {
                    it.config.getOrNull(SemanticsProperties.Text)?.singleOrNull()?.text == label
                }.boundsInRoot.also { assertFalse("$size $label", it.isEmpty) }
                fun settle() = shadowOf(Looper.getMainLooper()).idleFor(Duration.ofSeconds(1))
                settle()
                visible(highlight)
                val top = visible(title)
                val bottom = visible(action)
                val browser = text(R.string.update_browser)
                if (state == idle) {
                    val link = visible(browser)
                    assertTrue(link.top > bottom.bottom)
                    assertTrue(link.height > 0)
                }
                val scroll = nodes().single { SemanticsActions.ScrollToIndex in it.config }
                assertTrue(scroll.config[SemanticsActions.ScrollToIndex].action!!.invoke(items.size + 1))
                settle()
                visible(items.last())
                assertEquals(top, visible(title))
                assertEquals(bottom, visible(action))
                if (state == idle) assertTrue(visible(browser).top > bottom.bottom)
            }
        }
    }

    @Test fun dividerOnlyShowsWhenMoreNotesRemainBelow() {
        fun settle() = shadowOf(Looper.getMainLooper()).idleFor(Duration.ofSeconds(1))
        for (count in listOf(1, 60)) {
            val group = ReleaseNotes.Section("Fixed", List(count) { "Item $it" })
            val notes = mapOf("en" to ReleaseNotes(listOf("Summary"), listOf(group)))
            panel(WorkInUse(0, 0), ReleaseDetails(emptyList(), 123), notes = notes) { nodes ->
                fun divider() = nodes().any { it.config.getOrNull(SemanticsProperties.TestTag) == "update_notes_divider" }
                settle()
                assertEquals(count > 1, divider())
                if (count > 1) {
                    val list = nodes().single { SemanticsActions.ScrollToIndex in it.config }
                    assertTrue(list.config[SemanticsActions.ScrollToIndex].action!!.invoke(count + 1))
                    settle()
                    assertFalse(divider())
                }
            }
        }
    }

    @Test fun whatWouldBeCutIsSaidOnlyOnceThePackageIsKnownToReplaceThisApp() {
        val details = ReleaseDetails(listOf("A highlight"), 28_000_000)
        val two = app.resources.getQuantityString(R.plurals.update_interrupts_sessions, 2, 2)
        val transfers = text(R.string.update_interrupts_transfers)
        fun said(state: UpdateInstaller.State, work: WorkInUse = WorkInUse(2, 1)) = panel(work, details, state)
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
        val details = ReleaseDetails(emptyList(), 1_000_000)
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
                    shadowOf(Looper.getMainLooper()).idleFor(Duration.ofSeconds(1))
                    val label = nodes().single { node ->
                        node.config.getOrNull(SemanticsProperties.Text)?.singleOrNull()?.text == browser
                    }
                    val button = generateSequence(label) { it.parent }.first { SemanticsActions.OnClick in it.config }
                    assertTrue(button.config[SemanticsActions.OnClick].action!!.invoke())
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
        val none = panel(WorkInUse(0, 0), ReleaseDetails(emptyList(), null))
        assertTrue(none.toString(), text(R.string.update_browser) in none && text(R.string.update_no_package) in none)
        assertFalse(text(R.string.update_download_install) in none)
        // Where the release could not be read, the download is still offered and says for itself what it finds.
        assertTrue(text(R.string.update_download_install) in panel(WorkInUse(0, 0), null))
    }
}
