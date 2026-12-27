package com.briqt.moke.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyGridScope
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import com.briqt.moke.R
import com.briqt.moke.core.uniffi.RemoteConnection
import com.briqt.moke.core.uniffi.RemoteRow
import com.briqt.moke.core.uniffi.RemoteSection
import com.briqt.moke.core.uniffi.RemoteStatus
import com.briqt.moke.core.uniffi.TmuxPhase
import com.briqt.moke.core.uniffi.TmuxUnknownReason as CoreReason
import com.briqt.moke.core.uniffi.remotePeersToRefresh
import com.briqt.moke.core.uniffi.remotePlaces
import com.briqt.moke.core.uniffi.remoteSections
import com.briqt.moke.data.SessionPersistence
import com.briqt.moke.terminal.TermSession
import com.briqt.moke.terminal.Tmux
import com.briqt.moke.terminal.TmuxIntent
import com.briqt.moke.terminal.TmuxPresence
import com.briqt.moke.terminal.TmuxScope
import com.briqt.moke.terminal.TmuxSession
import com.briqt.moke.terminal.TmuxSessionRef
import com.briqt.moke.terminal.TmuxUiState
import com.briqt.moke.terminal.core
import com.briqt.moke.terminal.ref
import com.briqt.moke.ui.theme.MokeIcons
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

/** A session that is open here, as far as the sessions that go on at its host are concerned. */
internal data class RemoteViewer(
    val id: String,
    val host: String,
    val scope: TmuxScope,
    val alive: Boolean,
    val state: TmuxUiState,
    /** When [state] was last read. */
    val readAt: Long,
    /** The one it was opened for. */
    val intent: TmuxIntent,
    val persistent: Boolean,
    val telnet: Boolean,
    val ready: Boolean,
) {
    fun connection() = RemoteConnection(
        scope.copy(connectionId = id).core(), host, persistent, telnet, alive, ready, readAt,
        TmuxPhase.valueOf(state.phase.name), state.targetChanged, state.presence is TmuxPresence.Ended,
        state.currentBinding?.session?.core(), intent.core(), state.snapshot?.verified == true,
        (state.presence as? TmuxPresence.Unknown)?.reason?.let { reason ->
            CoreReason.entries.firstOrNull { it.name == reason.name }
        },
        state.lastBinding != null,
        state.snapshot?.observation?.server?.core(),
        state.snapshot?.let { state.sessions.map { RemoteRow(it.id, it.name, it.created, it.clients) } },
        canCreateTmuxFromEndNotice(state), canRefreshTmuxObservation(state) && !state.busy,
    )
}

/** Recheck connections whose first observation may predate the requested attachment. */
internal fun List<RemoteViewer>.toLookAt(id: String): List<RemoteViewer> {
    val peers = remotePeersToRefresh(map { it.connection() }, id).toSet()
    return filter { it.id in peers }
}

/** Keep row indices tied to the exact snapshot that was projected. */
internal data class RemoteSessions(
    val section: RemoteSection,
    val source: RemoteViewer?,
    val unopened: List<TmuxSession>,
)

internal fun remoteSessions(viewers: List<RemoteViewer>, front: String?): List<RemoteSessions> =
    remoteSections(viewers.map { it.connection() }, front).map { section ->
        val source = viewers.firstOrNull { it.id == section.source }
        RemoteSessions(section, source, section.unopened.orEmpty().map { checkNotNull(source).state.sessions[it.toInt()] })
    }

@Composable
internal fun rememberRemotes(sessions: List<TermSession>, front: String?): List<RemoteSessions> {
    val viewers = remoteViewers(sessions)
    return remember(viewers, front) { remoteSessions(viewers, front) }
}

/** Where a row of the list is open already. */
internal data class RemotePlace(
    val here: Boolean = false,
    /** In front of the user, where choosing it only closes the list. */
    val front: Boolean = false,
    /** How many others are in it. */
    val elsewhere: Int = 0,
)

internal fun List<RemoteViewer>.places(source: String, front: String?): Map<TmuxSession, RemotePlace> {
    val rows = firstOrNull { it.id == source }?.state?.sessions.orEmpty()
    val places = remotePlaces(map { it.connection() }, source, front)
    return rows.zip(places).associate { (row, p) -> row to RemotePlace(p.here, p.front, p.elsewhere) }
}

@Composable
internal fun remoteViewers(sessions: List<TermSession>): List<RemoteViewer> = sessions.map { ts ->
    key(ts.id) {
        val alive by ts.alive.collectAsState()
        val state by ts.tmuxShown.collectAsState()
        ts.viewer(alive, state, ts.dataReady.collectAsState().value)
    }
}

/** The same at this moment. */
internal fun List<TermSession>.viewers() = map { it.viewer(it.alive.value, it.tmuxShown.value, it.dataReady.value) }

private fun TermSession.viewer(alive: Boolean, state: TmuxUiState, ready: Boolean) =
    RemoteViewer(id, host.id, scopeKey, alive, state, tmux.readAt, tmuxIntent,
        host.persistence == SessionPersistence.TMUX, host.isTelnet, ready)

internal class RemoteActions(
    val onList: (String) -> Unit,
    val refresh: (String) -> Unit,
    val opener: RemoteOpener,
    val add: (String) -> Unit,
    val retry: (String) -> Unit,
    val retrying: String?,
)

/** Held above the lazy rows, including while the source loses its connection. */
@Composable
internal fun rememberRemoteActions(
    app: AppPages,
    sessions: List<TermSession>,
    sheetHeld: MutableState<Boolean>? = null,
    onDismiss: () -> Unit = {},
): RemoteActions {
    val vm = app.vm
    val page = app.nav.screen
    val held = sheetHeld ?: remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val opener = remember(page, held) { RemoteOpener(scope, held) { id, session -> app.openRemote(id, session, page) } }
    // Like the full list, only animate an explicit retry. Scrolling the row away
    // must not dispose the waiter or allow another tap while it is in flight.
    val feedback = remember(page) { TmuxRefreshFeedback(scope) }
    DisposableEffect(feedback) { onDispose { feedback.dispose() } }
    val refreshing by feedback.refreshing.collectAsState()
    var retrySource by remember(page) { mutableStateOf<String?>(null) }
    var creating by remember(page) { mutableStateOf<TermSession?>(null) }
    val source = creating?.takeIf { it in sessions }
    val state = source?.tmuxState?.collectAsState()?.value
    SideEffect { held.value = opener.opening != null || state?.busy == true }
    DisposableEffect(held) { onDispose { held.value = false } }
    if (source != null && state != null) {
        TmuxVisibility(source, panel = true)
        TmuxNameDialog(
            initial = Tmux.defaultSessionName(source.host.displayName, state.sessions.map { it.name }),
            state = state,
            onDismiss = { creating = null },
            onSubmit = { name -> app.requestSession("session:${source.id}", page) { vm.tmuxNew(source, name) } },
            onSuccess = { creating = null; onDismiss() },
        )
    }
    return RemoteActions(
        onList = { id -> vm.sessions.get(id)?.let { app.openRemote(it, over = sheetHeld != null) } },
        refresh = { id -> vm.sessions.get(id)?.let { vm.refreshTmux(it); vm.lookBeside(it) } },
        opener = opener,
        add = { creating = vm.sessions.get(it) },
        retry = { id ->
            vm.sessions.get(id)?.let { ts ->
                feedback.refresh {
                    retrySource = id
                    vm.refreshTmux(ts)
                }
            }
        },
        retrying = retrySource.takeIf { refreshing },
    )
}

/**
 * Opens what the rows offer. It outlasts them, because a row goes as soon as there is a session for it, which is before
 * that one is shown.
 */
@Stable
internal class RemoteOpener(private val scope: CoroutineScope, private val held: MutableState<Boolean>, private val request: suspend (id: String, session: TmuxSessionRef) -> Boolean) {
    var opening by mutableStateOf<TmuxSessionRef?>(null)
        private set
    var failed by mutableStateOf<TmuxSessionRef?>(null)
        private set

    /** Opens [session] through the connection of [id], unless something is being opened already. */
    fun open(id: String, session: TmuxSessionRef) {
        if (opening != null) return
        opening = session
        failed = null
        held.value = true
        scope.launch {
            try {
                completeTmuxUiAction({ request(id, session) }, {}, { failed = session })
            } finally {
                opening = null
                held.value = false
            }
        }
    }
}

internal val TmuxSession.key get() = "$id:$created"

/** Refresh once on entry. A newer read from another connection must not start a chain of reads. */
@Composable
internal fun RefreshRemotes(remotes: List<RemoteSessions>, front: String?, actions: RemoteActions) {
    remotes.forEach { remote ->
        val source = remote.source ?: return@forEach
        key(source.host) {
            LaunchedEffect(front, source.id == front) { actions.refresh(source.id) }
        }
    }
}

internal fun LazyGridScope.remoteRows(
    remotes: List<RemoteSessions>,
    sessions: List<TermSession>,
    expanded: Boolean,
    actions: RemoteActions,
) {
    remotes.forEachIndexed { index, remote ->
        val section = remote.section
        val host = sessions.first { it.id == section.anchor }.host
        val prefix = "\u0000remote:${host.id}:"
        item(key = prefix + "heading", span = { GridItemSpan(maxLineSpan) }) {
            Column {
                if (index == 0) HorizontalDivider(
                    Modifier.padding(horizontal = RowPad, vertical = 8.dp),
                    color = MaterialTheme.colorScheme.onSurface.copy(alpha = 0.12f),
                )
                if (expanded) RemoteHeading(host.displayName, section, actions)
                else Segment(index, remotes.size) {
                    Column(Modifier.fillMaxWidth().segment()) {
                        RemoteLink(host.displayName, section, actions, Modifier.fillMaxWidth(), section.unopened?.size)
                        if (section.status == RemoteStatus.TARGET_CHANGED) RemoteStatusLine(section.status)
                    }
                }
            }
        }
        if (expanded) {
            item(key = prefix + "status", span = { GridItemSpan(maxLineSpan) }) {
                val retrying = actions.retrying != null && actions.retrying == section.source
                RemoteStatusLine(
                    section.status,
                    retry = section.source?.takeIf { section.canRetry || retrying }?.let { id -> { actions.retry(id) } },
                    retrying = retrying,
                )
            }
            items(remote.unopened.size, key = { prefix + remote.unopened[it].key }, span = { GridItemSpan(maxLineSpan) }) { i ->
                Segment(i, remote.unopened.size) {
                    RemoteOne(checkNotNull(remote.source), remote.unopened[i], actions.opener)
                }
            }
        }
    }
}

@Composable
private fun RemoteHeading(host: String, section: RemoteSection, actions: RemoteActions) {
    val create = stringResource(R.string.tmux_new)
    val label = stringResource(R.string.action_create)
    val pattern = stringResource(R.string.tmux_others_on)
    val measurer = rememberTextMeasurer()
    val titleStyle = MaterialTheme.typography.bodyMedium.copy(fontWeight = FontWeight.SemiBold)
    val buttonStyle = MaterialTheme.typography.labelLarge
    val enabled = section.canCreate && actions.opener.opening == null
    val add: () -> Unit = { section.source?.let(actions.add) }
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        // Allow for the button padding and icon, and the link's inset and chevron.
        val available = with(LocalDensity.current) {
            val buttonWidth = measurer.measure(label, buttonStyle, maxLines = 1).size.width + (32.dp + RowIcon + 4.dp).roundToPx()
            constraints.maxWidth - buttonWidth - (RowPad + RowIcon + 4.dp).roundToPx()
        }
        val compact = available <= 0 || measurer.measure(
            pattern.replace("%1\$s", shortenedHost(host, 2)), titleStyle, maxLines = 2, constraints = Constraints(maxWidth = available),
        ).hasVisualOverflow
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            RemoteLink(host, section, actions, Modifier.weight(1f).semantics { heading() })
            val button = Modifier.semantics { contentDescription = create }
            if (compact) IconButton(onClick = add, enabled = enabled, modifier = button) {
                Icon(MokeIcons.Add, contentDescription = null, modifier = Modifier.size(RowIcon))
            } else MokeButton(onClick = add, enabled = enabled, tonal = true, modifier = button) {
                Icon(MokeIcons.Add, contentDescription = null, modifier = Modifier.size(RowIcon))
                Text(label, Modifier.padding(start = 4.dp).clearAndSetSemantics {}, style = buttonStyle, maxLines = 1)
            }
        }
    }
}

@Composable
private fun RemoteLink(host: String, section: RemoteSection, actions: RemoteActions, modifier: Modifier, count: Int? = null) {
    val title = stringResource(R.string.tmux_others_on, host)
    val inset = if (largeText()) 0.dp else RowPad
    Row(
        modifier.clickable(enabled = section.source != null && actions.opener.opening == null) { section.source?.let(actions.onList) }
            .heightIn(min = 48.dp).padding(start = inset),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        BoxWithConstraints(Modifier.weight(1f, fill = count != null)) {
            val style = MaterialTheme.typography.bodyMedium.copy(fontWeight = FontWeight.SemiBold)
            val measurer = rememberTextMeasurer()
            val pattern = stringResource(R.string.tmux_others_on)
            val width = constraints.maxWidth
            val label = remember(host, pattern, style, measurer, width) {
                fitRemoteTitle(host, pattern) { candidate ->
                    !measurer.measure(candidate, style, maxLines = 2, constraints = Constraints(maxWidth = width)).hasVisualOverflow
                }
            }
            Text(label, Modifier.clearAndSetSemantics { contentDescription = title }, style = style)
        }
        if (count != null) Text(count.toString(), Modifier.padding(start = 8.dp), style = MaterialTheme.typography.bodyMedium)
        Icon(MokeIcons.KeyboardArrowRight, contentDescription = null, tint = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.size(RowIcon))
    }
}

private fun shortenedHost(host: String, keep: Int): String {
    if (host.codePointCount(0, host.length) <= keep + 1) return host
    val left = host.offsetByCodePoints(0, (keep + 1) / 2)
    val right = host.offsetByCodePoints(host.length, -(keep / 2))
    return host.take(left) + "…" + host.substring(right)
}

/** Keep the translated sentence intact, shortening only the host, on code point boundaries. */
internal fun fitRemoteTitle(host: String, pattern: String, fits: (String) -> Boolean): String {
    fun title(name: String) = pattern.replace("%1\$s", name)
    val full = title(host)
    if (fits(full)) return full
    var high = host.codePointCount(0, host.length)
    if (high <= 3) return full
    var low = 2
    fun shorter(n: Int) = title(shortenedHost(host, n))
    while (low + 1 < high) {
        val mid = (low + high) / 2
        if (fits(shorter(mid))) low = mid else high = mid
    }
    return shorter(low)
}

@Composable
private fun RemoteOne(source: RemoteViewer, session: TmuxSession, opener: RemoteOpener) {
    val working = stringResource(R.string.action_working)
    val target = source.state.snapshot?.observation?.server?.let(session::ref)
    val opening = target != null && opener.opening == target
    val failed = target != null && opener.failed == target
    ListRow(
        mark = { StateDot(false) },
        title = session.name,
        subtitle = if (failed) AnnotatedString(source.state.message ?: stringResource(R.string.tmux_action_failed), SpanStyle(MaterialTheme.colorScheme.error)) else session.doing,
        kept = remoteDetail(session, session.clients).takeUnless { failed },
        cut = TextOverflow.MiddleEllipsis,
        enabled = target != null && (source.state.canManage || opening),
        modifier = Modifier.semantics { if (opening) stateDescription = working },
        onClick = { target?.let { opener.open(source.id, it) } },
    ) {
        if (opening) Box(Modifier.size(48.dp), contentAlignment = Alignment.Center) {
            CircularProgressIndicator(Modifier.size(20.dp).clearAndSetSemantics {}, strokeWidth = 2.dp)
        }
    }
}
