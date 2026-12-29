package com.briqt.moke.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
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
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.briqt.moke.R
import com.briqt.moke.core.uniffi.RemoteConnection
import com.briqt.moke.core.uniffi.RemoteRow
import com.briqt.moke.core.uniffi.ListingState
import com.briqt.moke.core.uniffi.SessionGrouping
import com.briqt.moke.core.uniffi.SessionSort
import com.briqt.moke.core.uniffi.sessionList
import com.briqt.moke.core.uniffi.tmuxCatalog
import com.briqt.moke.data.GroupBy
import com.briqt.moke.data.SortBy
import com.briqt.moke.terminal.SessionResult
import com.briqt.moke.terminal.sameInstance
import com.briqt.moke.terminal.listKey
import com.briqt.moke.core.uniffi.Destination
import com.briqt.moke.core.uniffi.TmuxPhase
import com.briqt.moke.core.uniffi.defaultSessionName
import com.briqt.moke.core.uniffi.remotePeersToRefresh
import com.briqt.moke.core.uniffi.remotePlaces
import com.briqt.moke.terminal.TermSession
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
    val telnet: Boolean,
    val ready: Boolean,
    val destination: Destination,
) {
    fun connection() = RemoteConnection(
        scope.core(), host, telnet, alive, ready, readAt,
        TmuxPhase.valueOf(state.phase.name), state.targetChanged, state.presence is TmuxPresence.Ended,
        (state.currentBinding ?: state.lastBinding?.takeIf { !alive && destination is Destination.Remote })?.session?.core(),
        (if (destination is Destination.Remote) intent else TmuxIntent.None).core(), state.snapshot?.verified == true,
        state.lastBinding != null,
        state.snapshot?.observation?.server?.core(),
        state.snapshot?.let { state.sessions.map { RemoteRow(it.id, it.name, it.created, it.clients) } },
    )
}

/** Recheck connections whose first observation may predate the requested attachment. */
internal fun List<RemoteViewer>.toLookAt(id: String): List<RemoteViewer> {
    val from = firstOrNull { it.id == id } ?: return emptyList()
    val peers = remotePeersToRefresh(map { it.connection() }, from.scope.connectionId).toSet()
    return filter { it.scope.connectionId in peers }
}

/** The line and its items always use indices from the same snapshot. */
internal class HostLine(val host: String, val label: String, val section: String?, val state: ListingState,
                        val source: RemoteViewer?, val others: List<TmuxSession>, val targets: List<TmuxSessionRef>)

@Composable
internal fun sessionLayout(sessions: List<TermSession>, grouping: GroupBy, sort: SortBy, order: Map<GroupBy,List<String>>) =
    remoteViewers(sessions).let { viewers ->
        val rows = sessions.mapIndexed { i, ts -> key(ts) {
            val directory by ts.directory.collectAsState()
            val viewer = viewers[i]
            val cached = ts.previousCatalog?.takeIf { viewer.alive && viewer.state.snapshot == null &&
                viewer.state.phase in listOf(com.briqt.moke.terminal.TmuxPhase.IDLE, com.briqt.moke.terminal.TmuxPhase.CHECKING) }
            val catalog = remember(viewer, cached) { if (ts.host.tmuxEnabled) tmuxCatalog(
                (cached?.let { viewer.copy(state = it, ready = true, readAt = 0) } ?: viewer).connection()
            ) else null }
            // A login script can already have attached this terminal while the
            // user still has a choice. Count the client without deciding for them.
            val occupied = viewer.state.currentBinding?.session?.let { Destination.Remote(it.listKey()) }
            ts.listing(directory ?: ts.lastDirectory, occupied ?: viewer.destination).copy(catalog = catalog)
        } }
        val hosts = sessions.sortedBy { it.group.order }.map { it.host.id }.distinct()
        val ordered = (order[GroupBy.HOST].orEmpty().filter { it in hosts } + hosts).distinct()
        val result = remember(rows, grouping, sort, order, ordered) {
            sessionList(rows, SessionGrouping.valueOf(grouping.name), SessionSort.valueOf(sort.name), order[grouping].orEmpty(), ordered)
        }
        result.list to result.remotes.map { line ->
            val anchor = sessions[line.anchor.toInt()]
            val source = line.source?.let { viewers[it.toInt()] }
            val state = source?.state?.takeIf { it.snapshot != null } ?: line.source?.let { sessions[it.toInt()].previousCatalog }
            val others = line.others.mapNotNull { state?.sessions?.getOrNull(it.toInt()) }
            val targets = state?.snapshot?.observation?.server?.let { server -> others.map { it.ref(server) } }.orEmpty()
            HostLine(anchor.host.id, anchor.group.name, line.section?.let { result.list.sections[it.toInt()].key },
                line.state, source, others, targets)
        }
    }

/** A switcher and the management page opened over it share one visit. */
internal class Switcher {
    var frozen: HostLine? = null
    var initialized = false
    var collapsed by mutableStateOf(emptySet<String>())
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
    val current = firstOrNull { it.id == source } ?: return emptyMap()
    val rows = current.state.sessions
    val places = remotePlaces(map { it.connection() }, current.scope.connectionId, firstOrNull { it.id == front }?.scope?.connectionId)
    return rows.zip(places).associate { (row, p) -> row to RemotePlace(p.here, p.front, p.elsewhere) }
}

@Composable
internal fun remoteViewers(sessions: List<TermSession>): List<RemoteViewer> = sessions.map { ts ->
    key(ts) {
        val alive by ts.alive.collectAsState()
        val state by ts.tmuxShown.collectAsState()
        ts.viewer(alive, state, ts.dataReady.collectAsState().value, ts.destination.collectAsState().value)
    }
}

/** The same at this moment. */
internal fun List<TermSession>.viewers() = map { it.viewer(it.alive.value, it.tmuxShown.value, it.dataReady.value, it.destination.value) }

private fun TermSession.viewer(alive: Boolean, state: TmuxUiState, ready: Boolean, destination: Destination) =
    RemoteViewer(id, host.id, scopeKey, alive, state, tmux.readAt, tmuxIntent,
        host.isTelnet, ready, destination)

internal class RemoteActions(
    val onList: (String) -> Unit,
    val refresh: (String) -> Unit,
    val opener: RemoteOpener,
    val add: (String) -> Unit,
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
    var creating by remember(page) { mutableStateOf<TermSession?>(null) }
    val source = creating?.takeIf { it in sessions }
    val state = source?.tmuxState?.collectAsState()?.value
    SideEffect { held.value = opener.opening != null || state?.busy == true }
    DisposableEffect(held) { onDispose { held.value = false } }
    if (source != null && state != null) {
        TmuxVisibility(source, panel = true)
        TmuxNameDialog(
            initial = defaultSessionName(source.host.displayName, state.sessions.map { it.name }),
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
    )
}

/**
 * Opens what the rows offer. It outlasts them, because a row goes as soon as there is a session for it, which is before
 * that one is shown.
 */
@Stable
internal class RemoteOpener(private val scope: CoroutineScope, private val held: MutableState<Boolean>, private val request: suspend (id: String, session: TmuxSessionRef) -> SessionResult<Unit>) {
    var opening by mutableStateOf<TmuxSessionRef?>(null)
        private set
    data class Failure(val target: TmuxSessionRef, val message: String?)
    var failed by mutableStateOf<Failure?>(null)
        private set

    /** Opens [session] through the connection of [id], unless something is being opened already. */
    fun open(id: String, session: TmuxSessionRef) {
        if (opening != null) return
        opening = session
        failed = null
        held.value = true
        scope.launch {
            try {
                completeTmuxUiAction({ request(id, session) }, {}, { failed = Failure(session, it) })
            } finally {
                opening = null
                held.value = false
            }
        }
    }
}

internal val TmuxSession.key get() = "$id:$created"

@Composable
internal fun RefreshRemotes(lines: List<HostLine>, actions: RemoteActions) {
    for (line in lines) key(line.host) {
        val ready = line.source?.takeIf { it.ready }
        LaunchedEffect(ready != null) { ready?.let { actions.refresh(it.id) } }
    }
}

@Composable
internal fun RemoteLines(lines: List<HostLine>, named: Boolean, front: String?, frozen: HostLine?, actions: RemoteActions) {
    // Only the switcher shows a create button beside one host. Keep every host's count next to its label.
    val inlineCount = front != null && !named
    val createLabel = if (largeText()) null else stringResource(R.string.action_create)
    val createWidth = if (inlineCount) {
        val pad = ButtonDefaults.TextButtonContentPadding
        val direction = LocalLayoutDirection.current
        val labelWidth = createLabel?.let {
            rememberTextMeasurer().measure(it, MaterialTheme.typography.labelLarge, softWrap = false).size.width
        } ?: 0
        with(LocalDensity.current) {
            // Match the independent rounding of the icon and both insets, without constraining the button.
            val sides = pad.calculateLeftPadding(direction).roundToPx() + pad.calculateRightPadding(direction).roundToPx()
            maxOf(48.dp, ButtonDefaults.MinWidth, (RowIcon.roundToPx() + labelWidth + sides).toDp())
        }
    } else 0.dp
    for ((index, line) in lines.withIndex()) key(line.host) {
        val source = line.source
        val active = source?.takeIf { it.ready }
        val canOpen = active != null && actions.opener.opening == null
        val expanded = line.host == front
        val label = stringResource(R.string.remote_others)
        SegmentSlot(first = line.section == null && index == 0, last = index == lines.lastIndex) {
            Row(Modifier.fillMaxWidth().segment(), verticalAlignment = Alignment.CenterVertically) {
                Row(Modifier.weight(1f).clickable(enabled = canOpen) {
                    active?.let { actions.onList(it.id) }
                }.heightIn(min = 48.dp).padding(
                    start = if (named || largeText()) RowPad else 48.dp,
                    // Keep the spare space inside the tap target when this host has no create button.
                    end = if (!expanded && line.state == ListingState.KNOWN) 8.dp + createWidth else 8.dp,
                ),
                    verticalAlignment = Alignment.CenterVertically) {
                    Text(if (named) "${line.label} · $label" else label,
                        Modifier.weight(1f, fill = !inlineCount).padding(end = if (inlineCount) 8.dp else 4.dp),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    when (line.state) {
                        ListingState.KNOWN -> Text(line.others.size.toString(), style = MaterialTheme.typography.bodyMedium)
                        ListingState.CONNECTING, ListingState.CHECKING -> CircularProgressIndicator(
                            Modifier.size(16.dp).semantics { stateDescription = label }, strokeWidth = 2.dp)
                        else -> Text(stringResource(when (line.state) {
                            ListingState.OFFLINE -> R.string.remote_offline
                            ListingState.NOT_INSTALLED -> R.string.remote_not_installed
                            else -> R.string.remote_check_failed
                        }), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                    if (canOpen) Icon(MokeIcons.KeyboardArrowRight, contentDescription = null,
                        tint = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.size(RowIcon))
                    else Spacer(Modifier.size(RowIcon))
                }
                if (expanded) {
                    val create = stringResource(R.string.tmux_new)
                    val enabled = active?.state?.let(::canCreateTmuxFromEndNotice) == true && actions.opener.opening == null
                    androidx.compose.material3.TextButton(onClick = { active?.let { actions.add(it.id) } }, enabled = enabled,
                        modifier = Modifier.semantics { contentDescription = create }) {
                        Icon(MokeIcons.Add, contentDescription = null, modifier = Modifier.size(RowIcon))
                        if (createLabel != null) Text(createLabel, Modifier.clearAndSetSemantics {}, maxLines = 1, softWrap = false)
                    }
                }
            }
        }
        if (expanded && frozen != null && frozen.host == line.host) {
            frozen.targets.forEachIndexed { i, target ->
                val now = line.targets.indexOfFirst { it.sameInstance(target) }
                val row = line.others.getOrNull(now) ?: frozen.others[i]
                RemoteOne(active?.takeIf { now >= 0 && line.state == ListingState.KNOWN }, row, target, actions.opener)
            }
        }
    }
}

@Composable
private fun RemoteOne(source: RemoteViewer?, session: TmuxSession, target: TmuxSessionRef, opener: RemoteOpener) {
    val working = stringResource(R.string.action_working)
    val opening = opener.opening == target
    val failure = opener.failed?.takeIf { it.target == target }
    ListRow(
        mark = { if (opening) RemoteOpeningIndicator() else StateDot(false) },
        title = session.name,
        subtitle = if (failure != null) AnnotatedString(failure.message ?: stringResource(R.string.tmux_action_failed), SpanStyle(MaterialTheme.colorScheme.error)) else session.doing.orEmpty(),
        kept = if (failure != null) emptyList() else remoteDetail(session),
        cut = TextOverflow.MiddleEllipsis,
        enabled = source != null && (source.state.canManage || opening),
        faded = source == null,
        modifier = Modifier.semantics { if (opening) stateDescription = working },
        onClick = { source?.let { opener.open(it.id, target) } },
    ) {
        Spacer(Modifier.size(8.dp))
    }
}
