package com.briqt.moke.ui

import android.app.Application
import android.os.Looper
import android.view.View
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.wrapContentSize
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.BroadcastFrameClock
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Recomposer
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.Modifier
import androidx.compose.ui.Alignment
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.node.RootForTest
import androidx.compose.ui.platform.ComposeView
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import androidx.core.view.allViews
import androidx.core.view.drawToBitmap
import com.briqt.moke.R
import com.briqt.moke.core.uniffi.Destination
import com.briqt.moke.core.uniffi.ListingState
import com.briqt.moke.sync.SyncOutcome
import com.briqt.moke.sync.SyncSettings
import com.briqt.moke.sync.WebDavConfig
import com.briqt.moke.terminal.*
import com.briqt.moke.terminal.SessionResult
import com.briqt.moke.ui.theme.LocalRaised
import com.briqt.moke.ui.theme.MokeTheme
import java.time.Duration
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeout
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
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [36], application = Application::class, qualifiers = "en-w411dp-h914dp")
class ListRowSubtitleTest {

    // Horizontal chrome around ListRow's text Column when trailing is empty:
    // RowPad (14dp) + RowIcon (20dp) + RowIconTextGap (14dp) + Column end (4dp) + Row end (2dp) = 54dp.
    private val rowChrome = 54.dp

    private fun render(
        fontScale: Float = 1f,
        before: ((List<SemanticsNode>) -> Unit)? = null,
        afterScroll: ((List<SemanticsNode>) -> Unit)? = null,
        content: @Composable () -> Unit,
        check: (List<SemanticsNode>) -> Unit,
    ) {
        val controller = Robolectric.buildActivity(ComponentActivity::class.java).setup()
        val activity = controller.get()
        val frameClock = BroadcastFrameClock()
        val recomposerScope = CoroutineScope(Dispatchers.Main.immediate + frameClock)
        val recomposer = Recomposer(recomposerScope.coroutineContext)
        var frameNanos = 1_000_000L
        try {
            recomposerScope.launch { recomposer.runRecomposeAndApplyChanges() }
            val composeView = ComposeView(activity).apply {
                setParentCompositionContext(recomposer)
                setContent {
                    val base = LocalDensity.current
                    CompositionLocalProvider(LocalDensity provides Density(base.density, fontScale = fontScale)) {
                        MokeTheme { content() }
                    }
                }
            }
            activity.setContentView(composeView)
            fun frame() {
                Snapshot.sendApplyNotifications()
                frameNanos += 16_000_000L
                frameClock.sendFrame(frameNanos)
                shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(16))
                activity.window.decorView.allViews.filterIsInstance<RootForTest>().singleOrNull()?.measureAndLayoutForTest()
            }
            fun nodes(): List<SemanticsNode> {
                repeat(6) { frame() }
                val root = activity.window.decorView.allViews.filterIsInstance<RootForTest>().single()
                root.measureAndLayoutForTest()
                root.updateSemanticsForTest()
                fun collect(node: SemanticsNode): List<SemanticsNode> = listOf(node) + node.children.flatMap(::collect)
                return collect(root.semanticsOwner.unmergedRootSemanticsNode)
            }
            before?.invoke(nodes())
            afterScroll?.invoke(nodes())
            check(nodes())
        } finally {
            recomposer.cancel()
            recomposerScope.cancel()
            controller.pause().stop().destroy()
            shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(100))
        }
    }

    private fun textNodes(nodes: List<SemanticsNode>): List<Pair<String, SemanticsNode>> =
        nodes.flatMap { node ->
            node.config.getOrNull(SemanticsProperties.Text).orEmpty().map { it.text to node }
        }

    private fun layoutOf(node: SemanticsNode): TextLayoutResult {
        val results = mutableListOf<TextLayoutResult>()
        val ok = node.config.getOrNull(SemanticsActions.GetTextLayoutResult)?.action?.invoke(results)
        assertEquals("expected text layout result", true, ok)
        return results.single()
    }

    @Composable
    private fun RowWithColumnPx(columnPx: Int, subtitle: String?, kept: List<String>) {
        val colDp = with(LocalDensity.current) { columnPx.toDp() }
        Box(Modifier.fillMaxSize()) {
            Box(Modifier.width(rowChrome + colDp)) {
                ListRow(
                    title = "work",
                    subtitle = subtitle,
                    kept = kept,
                    mark = {},
                    onClick = {},
                )
            }
        }
    }

    @Test fun aSelectionSurroundedByTransparentRowsHasFourOuterCorners() {
        lateinit var view: View
        render(content = {
            view = LocalView.current
            CompositionLocalProvider(LocalRaised provides true) {
                Segment(0, 2) {
                    ListRow(mark = {}, title = "work", subtitle = "main", current = true, onClick = {})
                }
            }
        }) { nodes ->
            val row = nodes.single { SemanticsProperties.Selected in it.config }.boundsInRoot
            val image = view.drawToBitmap()
            // At 2 dp from each edge the small inner corner is filled and the outer corner is clear.
            val inset = (2 * view.resources.displayMetrics.density).toInt()
            val x = row.left.toInt() + inset
            val top = row.top.toInt() + inset
            val bottom = row.bottom.toInt() - inset - 1
            assertTrue(image.getPixel(x, top) != image.getPixel(x, row.center.y.toInt()))
            assertEquals(image.getPixel(x, top), image.getPixel(x, bottom))
        }
    }

    @Test fun thePickerRoundsTheViewportAboveItsFixedActions() {
        lateinit var view: View
        render(content = {
            view = LocalView.current
            Box(Modifier.wrapContentSize(Alignment.TopStart).width(320.dp).height(280.dp)) {
                TmuxSessionList(
                    state = TmuxUiState(phase = TmuxPhase.READY, sessions = List(20) {
                        TmuxSession("$it", "work-$it", 1, 0, 1, "/work")
                    }),
                    title = "Choose", targetLabel = "Target", defaultName = "New",
                    held = remember { mutableStateOf(false) },
                    onOpen = { SessionResult.Failure() }, onOpened = {}, onNew = { SessionResult.Failure() }, onPlainShell = {},
                )
            }
        }) { nodes ->
            val list = nodes.single { SemanticsProperties.VerticalScrollAxisRange in it.config }
            assertTrue(list.config[SemanticsProperties.VerticalScrollAxisRange].maxValue() > 0)
            val bounds = list.boundsInRoot
            val image = view.drawToBitmap()
            val x = bounds.left.toInt() + 1
            val y = bounds.bottom.toInt() - 2
            assertTrue(image.getPixel(bounds.center.x.toInt(), y) != image.getPixel(x, y))
            assertEquals(image.getPixel(0, y), image.getPixel(x, y))
            // The space between two rows belongs to the same fill, even near the scroll boundary.
            val rows = nodes.filter { SemanticsActions.OnClick in it.config && bounds.contains(it.boundsInRoot.center) }
            val gap = (rows[0].boundsInRoot.bottom + rows[1].boundsInRoot.top) / 2
            assertEquals(image.getPixel(bounds.center.x.toInt(), y), image.getPixel(x, gap.toInt()))
        }
    }

    private fun buttonFor(node: SemanticsNode): SemanticsNode =
        generateSequence(node) { it.parent }.first { SemanticsActions.OnClick in it.config }

    private fun scrollList(nodes: List<SemanticsNode>) =
        nodes.single { SemanticsProperties.VerticalScrollAxisRange in it.config }

    @Test @Config(qualifiers = "zh-rCN-w411dp-h914dp-mdpi")
    fun largeTextLeavesRoomForSessionsAndActions() = checkShortPicker(200)

    @Test @Config(qualifiers = "en-w411dp-h914dp-mdpi")
    fun longActionsLeaveRoomForSessions() = checkShortPicker(240)

    private fun checkShortPicker(height: Int) {
        val rows = List(30) { TmuxSession("$it", "work-$it", 1, 0, 1, "/work") }
        var shell = ""
        var create = ""
        var refresh = ""
        render(fontScale = 1.8f, before = { nodes ->
            val list = scrollList(nodes)
            assertTrue("Collapsed viewport: ${list.boundsInRoot}", list.boundsInRoot.height >= 48)
            val action = nodes.single { it.layoutInfo.isPlaced &&
                it.config.getOrNull(SemanticsProperties.ContentDescription)?.contains(refresh) == true }
            assertTrue(action.boundsInRoot.height >= 48)
            assertTrue(list.config[SemanticsActions.ScrollToIndex].action!!.invoke(rows.lastIndex))
        }, afterScroll = { nodes ->
            assertTrue(textNodes(nodes).any { (text, node) -> text.startsWith("work-") && node.boundsInRoot.height > 0 })
            // If both actions must scroll, they follow the heading and precede the changing list.
            assertTrue(scrollList(nodes).config[SemanticsActions.ScrollToIndex].action!!.invoke(1))
        }, content = {
            shell = stringResource(R.string.tmux_plain_shell)
            create = stringResource(R.string.tmux_new)
            refresh = stringResource(R.string.tmux_refresh)
            Box(Modifier.wrapContentSize(Alignment.TopStart).width(320.dp).height(height.dp)) {
                TmuxSessionList(
                    TmuxUiState(TmuxPhase.READY, rows), stringResource(R.string.tmux_select_session), "Target", "New",
                    remember { mutableStateOf(false) }, onOpen = { SessionResult.Failure() }, onOpened = {}, onNew = { SessionResult.Failure() },
                    onPlainShell = {}, onRefresh = {},
                )
            }
        }) { nodes ->
            val texts = textNodes(nodes.filter { it.layoutInfo.isPlaced }).toMap()
            for (label in listOf(shell, create)) assertTrue(buttonFor(texts.getValue(label)).boundsInRoot.height >= 48)
        }
    }

    @Test fun failedOpenAtEndIsVisibleOnTheSameRowAndCanBeRetried() {
        val rows = List(31) { TmuxSession("$it", "work-$it", 2, 1, 1, "/work") }
        val server = TmuxServerId(101, 1234, "/socket", "boot", 456, 7, 8)
        val snapshot = TmuxSnapshot(TmuxScope("target", "source"), 1,
            TmuxObservation(TmuxProbeKind.READY, server = server, sessions = rows), verified = true)
        var selected: TmuxSessionRef? = null
        render(before = { nodes ->
            assertTrue(scrollList(nodes).config[SemanticsActions.ScrollToIndex].action!!.invoke(rows.lastIndex))
        }, afterScroll = { nodes ->
            val row = buttonFor(textNodes(nodes).toMap().getValue(rows.last().name))
            assertTrue(row.config[SemanticsActions.OnClick].action!!.invoke())
        }, content = {
            Box(Modifier.wrapContentSize(Alignment.TopStart).width(411.dp).height(480.dp)) {
                TmuxSessionList(
                    TmuxUiState(TmuxPhase.READY, rows, snapshot = snapshot, canManage = true), "Choose", "Target", "New",
                    remember { mutableStateOf(false) }, onOpen = { selected = it.session; SessionResult.Failure() },
                    onOpened = {}, onNew = { SessionResult.Failure() }, onPlainShell = {},
                )
            }
        }) { nodes ->
            assertEquals(rows.last().ref(server), selected)
            val visible = textNodes(nodes).filter { !it.second.boundsInRoot.isEmpty }.toMap()
            val last = buttonFor(visible.getValue(rows.last().name))
            assertTrue("No failure at the last row", "The tmux action failed." in visible)
            assertEquals(last.id, buttonFor(visible.getValue("The tmux action failed.")).id)
            assertEquals(last.id, buttonFor(visible.getValue("2 windows · 1 connection")).id)
            assertFalse(SemanticsProperties.Disabled in last.config)
            selected = null
            assertTrue(last.config[SemanticsActions.OnClick].action!!.invoke())
            assertEquals(rows.last().ref(server), selected)
        }
    }

    @Test fun aFailureDoesNotFollowTheSameRowOnAReplacementServer() {
        val row = TmuxSession("1", "work", 1, 0, 1, "/work")
        val server = mutableStateOf(TmuxServerId(101, 1234, "/socket", "boot", 456, 7, 8))
        render(before = { nodes ->
            val button = buttonFor(textNodes(nodes).toMap().getValue(row.name))
            assertTrue(button.config[SemanticsActions.OnClick].action!!.invoke())
        }, afterScroll = { nodes ->
            assertTrue("The tmux action failed." in textNodes(nodes).toMap())
            server.value = server.value.copy(pid = 102)
        }, content = {
            val snapshot = TmuxSnapshot(TmuxScope("target", "source"), 1,
                TmuxObservation(TmuxProbeKind.READY, server = server.value, sessions = listOf(row)), verified = true)
            TmuxSessionList(
                TmuxUiState(TmuxPhase.READY, listOf(row), snapshot = snapshot, canManage = true), "Choose", "Target", "New",
                remember { mutableStateOf(false) }, onOpen = { SessionResult.Failure() }, onOpened = {}, onNew = { SessionResult.Failure() },
            )
        }) { nodes ->
            val texts = textNodes(nodes).toMap()
            assertTrue("/work" in texts)
            assertFalse("The tmux action failed." in texts)
        }
    }

    private fun assertTextFits(node: SemanticsNode) {
        val result = layoutOf(node)
        val box = node.boundsInRoot
        val info = "${result.layoutInput.text}: $box, ${result.size}, ${result.layoutInput.constraints}"
        for (line in 0 until result.lineCount) {
            assertFalse(info, result.isLineEllipsized(line))
            val width = result.getLineRight(line) - result.getLineLeft(line)
            assertTrue("$info line $line: $width", width <= box.width + 1f)
        }
        assertTrue(info, result.size.height <= box.height + 1f)
    }

    @Test @Config(qualifiers = "de-w320dp-h720dp-mdpi")
    fun backupActionsAndTheirHintsFitAtLargeFontSizes() {
        val settings = SyncSettings(WebDavConfig("https://example.org", "demo", ""), "")
        for (server in listOf(null, settings)) {
            var labels = emptyList<String>()
            render(fontScale = 1.5f, content = {
                labels = if (server == null) listOf(
                    stringResource(R.string.sync_file_export), stringResource(R.string.sync_file_export_hint),
                    stringResource(R.string.sync_file_restore), stringResource(R.string.sync_file_restore_hint),
                ) else listOf(stringResource(R.string.menu_sync))
                SyncScreen(
                    MokeViewModel.SyncSettingsState.Ready(server), false, { SyncOutcome.Ok(emptyList()) },
                    { error("No upload") }, {}, {}, {}, remember { MutableStateFlow(null) }, { error("No export") }, {},
                )
            }) { nodes ->
                val texts = textNodes(nodes).toMap()
                for (label in labels) assertTextFits(texts.getValue(label))
            }
        }
    }

    @Test @Config(qualifiers = "ru-w320dp-h720dp-mdpi")
    fun theEditorBarFitsTheWholeActionAtLargeFontSizes() {
        lateinit var label: String
        render(fontScale = 1.5f, content = {
            label = stringResource(R.string.action_save_and_connect)
            EditorScaffold(
                stringResource(R.string.host_edit_title), { false }, false, {}, {}, also = SaveAction(label) {},
            ) {}
        }) { nodes ->
            val action = textNodes(nodes).toMap().getValue(label)
            assertFalse(layoutOf(action).multiParagraph.didExceedMaxLines)
            assertTextFits(action)
        }
    }

    @Test fun pickerActionsFitTheirLabelsAndStayInPlaceWhenTheListArrives() {
        for ((width, scale) in listOf(411 to 1f, 320 to 1.8f)) {
            val state = mutableStateOf(TmuxUiState(phase = TmuxPhase.CHECKING))
            var initial = emptyList<Rect>()
            var minimum = 0f
            fun positions(nodes: List<SemanticsNode>): List<Rect> {
                val texts = textNodes(nodes).toMap()
                val buttons = listOf("Use a plain shell", "New remote session").map {
                    val label = texts.getValue(it)
                    assertTextFits(label)
                    buttonFor(label).boundsInRoot.also { rect -> assertTrue(rect.height >= minimum) }
                }
                val refresh = nodes.single { it.config.getOrNull(SemanticsProperties.ContentDescription)?.contains("Refresh remote sessions") == true }
                return buttons + refresh.boundsInRoot
            }
            render(fontScale = scale, before = { nodes ->
                initial = positions(nodes)
                state.value = TmuxUiState(TmuxPhase.READY, List(24) { TmuxSession("$it", "work-$it", 1, 0, 1) })
            }, content = {
                minimum = with(LocalDensity.current) { 48.dp.roundToPx().toFloat() }
                Box(Modifier.wrapContentSize(Alignment.TopStart).width(width.dp)) {
                    TmuxSessionList(
                        state.value, "Choose", "Target", "New", remember { mutableStateOf(false) },
                        onOpen = { SessionResult.Failure() }, onOpened = {}, onNew = { SessionResult.Failure() }, onPlainShell = {}, onRefresh = {},
                    )
                }
            }) { nodes ->
                assertEquals(initial, positions(nodes))
                val (shell, create) = initial
                if (scale == 1f) {
                    assertTrue(shell.right < create.left)
                    assertEquals(shell.center.y, create.center.y, 1f)
                } else {
                    assertTrue(shell.bottom < create.top)
                    assertEquals(shell.width, create.width, 1f)
                }
            }
        }
    }

    @Config(qualifiers = "en-w411dp-h914dp-420dpi")
    @Test fun remoteLinesKeepTheirCountsInOneColumnFoldedOrNot() {
        val lines = listOf("first", "second").mapIndexed { i, host ->
            val source = RemoteViewer(host, host, TmuxScope("target", host), true, TmuxUiState(canCreate = true),
                1, TmuxIntent.None, false, true, Destination.Shell)
            HostLine(host, host, host, ListingState.KNOWN, source, List(i) { TmuxSession("1", "work", 1, 0, 1) }, emptyList())
        }
        render(content = {
            val opener = RemoteOpener(rememberCoroutineScope(), remember { mutableStateOf(false) }, { true }) { _, _ -> SessionResult.Failure() }
            val folds = remember { RemoteFolds(still = true).apply { toggle(lines.first()) } }
            Column(Modifier.wrapContentSize(Alignment.TopStart).width(320.dp).sessionListViewport(4.dp, 12.dp)) {
                RemoteLines(lines, false, folds, RemoteActions({}, {}, opener, {}))
            }
        }) { nodes ->
            val texts = textNodes(nodes).toMap()
            val zero = texts.getValue("0")
            val one = texts.getValue("1")
            assertEquals(zero.boundsInRoot.right, one.boundsInRoot.right, 1f)
            assertEquals(buttonFor(zero).boundsInRoot.height, buttonFor(one).boundsInRoot.height, 1f)
            assertEquals(1, textNodes(nodes).count { it.first == "New remote session" })
        }
    }

    @Test fun aRemoteLineKeepsItsNameBesideTheReason() {
        val source = RemoteViewer("a", "a", TmuxScope("target", "a"), true, TmuxUiState(), 1, TmuxIntent.None, false, true, Destination.Shell)
        val line = HostLine("a", "a", "a", ListingState.UNREADABLE, source, emptyList(), emptyList())
        for (scale in listOf(1f, 1.8f)) render(fontScale = scale, content = {
            val opener = RemoteOpener(rememberCoroutineScope(), remember { mutableStateOf(false) }, { true }) { _, _ -> SessionResult.Failure() }
            Column(Modifier.wrapContentSize(Alignment.TopStart).width(280.dp).sessionListViewport(4.dp, 12.dp)) {
                RemoteLines(listOf(line), false, remember { RemoteFolds(still = true) }, RemoteActions({}, {}, opener, {}))
            }
        }) { nodes ->
            val texts = textNodes(nodes).toMap()
            val name = texts.getValue("Other remote sessions").boundsInRoot
            val reason = texts.getValue("Check failed").boundsInRoot
            assertTrue("$name $reason", name.width >= reason.width && reason.width > 0)
            assertTrue("$name $reason", name.right <= reason.left || name.bottom <= reason.top)
        }
    }

    /** Beside a session there is little room for the lines. What the app calls this one is not a name to be cut. */
    @Test fun aRemoteLineIsNamedInFullInEveryLanguage() {
        val source = RemoteViewer("a", "a", TmuxScope("target", "a"), true, TmuxUiState(), 1, TmuxIntent.None, false, true, Destination.Shell)
        val states = listOf(ListingState.KNOWN to 2, ListingState.KNOWN to 12, ListingState.OFFLINE to 0, ListingState.NOT_INSTALLED to 0, ListingState.UNREADABLE to 0)
        for (language in listOf("en", "zh-rCN", "b+zh+Hant", "ja", "ko", "in", "de", "tr", "es", "pt", "fr", "it", "ru", "pl")) {
            RuntimeEnvironment.setQualifiers("$language-w1280dp-h800dp-land-mdpi")
            for (scale in listOf(1f, 2f)) for ((state, count) in states) {
                val line = HostLine("a", "web-01", null, state, source, List(count) { TmuxSession("$it", "work", 1, 0, 1) }, emptyList())
                var label = ""
                render(fontScale = scale, content = {
                    label = stringResource(R.string.remote_others)
                    val opener = RemoteOpener(rememberCoroutineScope(), remember { mutableStateOf(false) }, { true }) { _, _ -> SessionResult.Failure() }
                    Column(Modifier.wrapContentSize(Alignment.TopStart).width(280.dp).sessionListViewport(4.dp, 12.dp)) {
                        RemoteLines(listOf(line), true, remember { RemoteFolds(still = true) }, RemoteActions({}, {}, opener, {}))
                    }
                }) { nodes ->
                    val texts = textNodes(nodes).toMap()
                    val title = layoutOf(texts.getValue(label))
                    val lines = (0 until title.lineCount).map { label.substring(title.getLineStart(it), title.getLineEnd(it, visibleEnd = true)) }
                    val info = "$language $scale $state $count: $lines"
                    for (whole in listOf(title, layoutOf(texts.getValue("web-01")))) assertFalse(info, whole.isLineEllipsized(whole.lineCount - 1))
                    if (scale == 1f) {
                        assertTrue(info, lines.size <= 2)
                        if (' ' in label) assertEquals(info, label, lines.joinToString(" "))
                    }
                    if (state == ListingState.KNOWN) texts.getValue("$count").let {
                        assertEquals(info, buttonFor(it).boundsInRoot.center.y, it.boundsInRoot.center.y, 1f)
                    }
                }
            }
        }
    }

    @Test @Config(qualifiers = "zh-rCN-w411dp-h914dp-mdpi")
    fun aRemoteLineNamesItsHostBelowAndKeepsWhatIsBesideInTheMiddle() {
        val source = RemoteViewer("a", "a", TmuxScope("target", "a"), true, TmuxUiState(), 1, TmuxIntent.None, false, true, Destination.Shell)
        val sessions = List(2) { TmuxSession("$it", "work", 1, 0, 1) }
        for (host in listOf("web-01", "production-database-replica-eu-west-1")) for (state in listOf(ListingState.KNOWN, ListingState.UNREADABLE)) {
            val line = HostLine("a", host, null, state, source, if (state == ListingState.KNOWN) sessions else emptyList(), emptyList())
            for (scale in listOf(1f, 2f)) render(fontScale = scale, content = {
                val opener = RemoteOpener(rememberCoroutineScope(), remember { mutableStateOf(false) }, { true }) { _, _ -> SessionResult.Failure() }
                Column(Modifier.wrapContentSize(Alignment.TopStart).width(280.dp).sessionListViewport(4.dp, 12.dp)) {
                    RemoteLines(listOf(line), true, remember { RemoteFolds(still = true) }, RemoteActions({}, {}, opener, {}))
                }
            }) { nodes ->
                val texts = textNodes(nodes).toMap()
                val title = texts.getValue("其他远端会话")
                val name = texts.getValue(host).boundsInRoot
                val beside = texts.getValue(if (state == ListingState.KNOWN) "2" else "无法检查")
                val info = "$host $state $scale: ${title.boundsInRoot} $name ${beside.boundsInRoot}"
                for (whole in listOf(title, beside)) layoutOf(whole).let { assertFalse(info, it.isLineEllipsized(it.lineCount - 1)) }
                assertTrue(info, name.top >= title.boundsInRoot.bottom)
                if (scale == 1f) assertEquals(info, 1, layoutOf(texts.getValue(host)).lineCount)
                // With large type the reason goes below the title, which has no room for it.
                if (state == ListingState.UNREADABLE && scale > 1f) assertTrue(info, beside.boundsInRoot.top >= title.boundsInRoot.bottom)
                else assertEquals(info, buttonFor(title).boundsInRoot.center.y, beside.boundsInRoot.center.y, 1f)
            }
        }
    }

    @Test fun lastOpenedSharesTheNameBaselineAndOpeningKeepsCountsAndRowsInPlace() {
        val row = TmuxSession("1", "project-with-a-long-name", 2, 3, 1, "/work/" + "project/".repeat(12))
        val rows = listOf(row, TmuxSession("2", "next", 1, 0, 2))
        val server = TmuxServerId(101, 1234, "/socket", "boot", 456, 7, 8)
        val snapshot = TmuxSnapshot(TmuxScope("target", "source"), 1,
            TmuxObservation(TmuxProbeKind.READY, server = server, sessions = rows), verified = true)
        for (scale in listOf(1f, 1.8f)) {
            val pending = CompletableDeferred<SessionResult<Unit>>()
            var original = emptyList<Rect>()
            fun positions(nodes: List<SemanticsNode>) = textNodes(nodes).filter { (text, _) ->
                text == row.name || text == "next" || "windows" in text || text == row.doing
            }.map { it.second.boundsInRoot }
            render(fontScale = scale, before = { nodes ->
                original = positions(nodes)
                val button = buttonFor(textNodes(nodes).toMap().getValue(row.name))
                assertTrue(button.config[SemanticsActions.OnClick].action!!.invoke())
            }, content = {
                Box(Modifier.wrapContentSize(Alignment.TopStart).width(320.dp)) {
                    TmuxSessionList(
                        state = TmuxUiState(TmuxPhase.READY, rows, snapshot = snapshot, canManage = true),
                        title = "Choose", targetLabel = "Target", defaultName = "New",
                        held = remember { mutableStateOf(false) },
                        onOpen = { withTimeout(5_000) { pending.await() } }, onOpened = {}, onNew = { SessionResult.Failure() }, onPlainShell = {},
                        place = { RemotePlace(elsewhere = it.clients) },
                        lastOpened = LastOpenedRemote(row.name, "target", "target"),
                    )
                }
            }) { nodes ->
                val texts = textNodes(nodes).toMap()
                val name = texts.getValue(row.name)
                val label = texts.getValue("Last opened")
                assertEquals("Working…", buttonFor(name).config[SemanticsProperties.StateDescription])
                assertEquals(original, positions(nodes))
                fun baseline(node: SemanticsNode) = node.boundsInRoot.top + layoutOf(node).firstBaseline
                assertEquals("name and status at $scale", baseline(name), baseline(label), 1f)
                assertTrue(name.boundsInRoot.width > 0 && name.boundsInRoot.right <= label.boundsInRoot.left)
                val counts = texts.entries.single { "2 windows" in it.key }.value
                assertEquals(label.boundsInRoot.right, counts.boundsInRoot.right, 1f)
                assertTrue(texts.keys.any { "3 connections" in it })
                assertTrue(counts.boundsInRoot.top >= name.boundsInRoot.bottom)
                val next = texts.getValue("next")
                assertFalse("" in texts)
                if (scale == 1f) assertEquals(buttonFor(name).boundsInRoot.height, buttonFor(next).boundsInRoot.height, 1f)
                assertTextFits(counts)
            }
            pending.cancel()
        }
    }

    @Test fun countsOnlySayOtherAfterSubtractingAnAttachedClient() {
        val row = TmuxSession("1", "build", 1, 2, 1)
        var details = emptyList<List<String>>()
        render(content = {
            details = listOf(
                remoteDetail(row.copy(clients = 1), 1), remoteDetail(row, 2),
                remoteDetail(row, 1), remoteDetail(row, 0),
                remoteDetail(row.copy(windows = 2, clients = 3), 2),
            )
        }) {
            assertEquals(listOf(listOf("1 connection"), listOf("2 connections"), listOf("1 other connection"), emptyList(),
                listOf("2 windows", "2 other connections")), details)
        }
    }

    @Test fun countsStayInlineWhenTheyFitAndWrapWithoutALeadingSeparatorWhenNarrow() {
        var fullSubW = 0
        var fullSufW = 0
        render(content = {
            val measurer = rememberTextMeasurer()
            val style = MaterialTheme.typography.bodyMedium
            fullSubW = measurer.measure("/home/dev/project", style, maxLines = 1, softWrap = false).size.width
            fullSufW = measurer.measure("2 windows", style, maxLines = 1, softWrap = false).size.width
            RowWithColumnPx(fullSubW + fullSufW + 40, subtitle = "/home/dev/project", kept = listOf("2 windows"))
        }) { nodes ->
            val texts = textNodes(nodes)
            val sub = texts.single { it.first == "/home/dev/project" }.second
            val kept = texts.single { it.first == "2 windows" }.second
            assertTrue(sub.boundsInRoot.right < kept.boundsInRoot.left)
            assertTrue("subtitle fits whole at normal width", sub.boundsInRoot.width >= fullSubW.toFloat())
            assertTrue("kept suffix fits whole at normal width", kept.boundsInRoot.width >= fullSufW.toFloat())
            assertFalse(layoutOf(sub).isLineEllipsized(0))
            assertFalse(layoutOf(kept).isLineEllipsized(0))
        }

        val longKept = listOf("3 окна", "ещё 2 клиента")
        var fullLongSufW = 0
        render(fontScale = 1.3f, content = {
            val measurer = rememberTextMeasurer()
            val style = MaterialTheme.typography.bodyMedium
            fullLongSufW = measurer.measure(longKept.joinToString(" · "), style, maxLines = 1, softWrap = false).size.width
            RowWithColumnPx((fullLongSufW - 6).coerceAtLeast(4), subtitle = "/home/dev", kept = longKept)
        }) { nodes ->
            val keptNode = textNodes(nodes).single { it.first == longKept.joinToString("\n") }.second
            val keptLayout = layoutOf(keptNode)
            assertTrue(keptLayout.lineCount > 1)
            assertTextFits(keptNode)
        }
    }
}
