package com.briqt.moke.ui

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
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
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.collapse
import androidx.compose.ui.semantics.expand
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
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
            val cached = ts.previousCatalog?.takeIf { viewer.alive && viewer.destination != Destination.Shell &&
                viewer.state.snapshot == null &&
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

/** The hosts whose other remote sessions are listed. [still]: as they were when that began, however long it is open. */
@Stable
internal class RemoteFolds(private val still: Boolean) {
    private val open = mutableStateMapOf<String, HostLine>()

    fun toggle(line: HostLine) { if (open.remove(line.host) == null) open[line.host] = line }

    /** What is folded because its connection or its host went stays so when that is back. */
    fun forget(lines: List<HostLine>) {
        val listed = lines.filter { below(it) != null }.map { it.host }
        open.keys.retainAll { it in listed }
    }

    /** What is listed below [line], or null while it is folded. */
    fun below(line: HostLine): HostLine? = open[line.host]?.let { then ->
        if (still) then else line.takeIf { it.state == ListingState.KNOWN || it.targets.isNotEmpty() }
    }
}

/** A switcher and the management page opened over it share one visit. */
internal class Switcher {
    val folds = RemoteFolds(still = true)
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
    // On a wide screen the list stays while another session comes in front.
    val shown by rememberUpdatedState(page)
    val ended by rememberUpdatedState(stringResource(R.string.tmux_remote_ended))
    val opener = remember(held) { RemoteOpener(scope, held, { vm.sessions.get(it.id)?.scopeKey == it.scope }) { id, session ->
        val result = app.openRemote(id, session, shown)
        if (result is SessionResult.Failure && vm.sessions.get(id)?.tmuxState?.value?.knowsEnded(session) == true) SessionResult.Failure(ended)
        else result
    } }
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
internal class RemoteOpener(
    private val scope: CoroutineScope,
    private val held: MutableState<Boolean>,
    private val current: (RemoteViewer) -> Boolean,
    private val request: suspend (id: String, session: TmuxSessionRef) -> SessionResult<Unit>,
) {
    var opening by mutableStateOf<TmuxSessionRef?>(null)
        private set
    // Each failed attempt is a separate event, even with the same target and message.
    class Failure(val target: TmuxSessionRef, val message: String?)
    var failed by mutableStateOf<Failure?>(null)
        private set

    /** A connection can be closed or replaced while its choice is being checked. */
    fun open(source: RemoteViewer, session: TmuxSessionRef) {
        if (opening != null) return
        opening = session
        failed = null
        held.value = true
        scope.launch {
            try {
                if (!current(source)) return@launch
                completeTmuxUiAction({ request(source.id, session) }, {}) {
                    if (current(source)) failed = Failure(session, it)
                }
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

/** Below the open sessions of each host: a line that unfolds the others in place, and makes a new one. */
@Composable
internal fun RemoteLines(lines: List<HostLine>, named: Boolean, folds: RemoteFolds, actions: RemoteActions, apart: Boolean = false) {
    for ((index, line) in lines.withIndex()) key(line.host) {
        val active = line.source?.takeIf { it.ready }
        val below = folds.below(line)
        // Without rows of its host above it, each line starts a group of its own.
        val alone = line.section == null
        val last = alone || index == lines.lastIndex
        if (alone && index > 0) Spacer(Modifier.height(8.dp))
        SegmentSlot(first = alone || apart && index == 0, last = last && below == null) {
            RemoteHeading(line, named, below != null, onFold = { folds.toggle(line) },
                onList = active?.takeIf { actions.opener.opening == null }?.let { { actions.onList(it.id) } })
        }
        if (below != null) {
            // A touch stays with its session, should the list change under the finger.
            below.targets.forEachIndexed { i, target -> key(target.id, target.created) {
                val now = line.targets.indexOfFirst { it.sameInstance(target) }
                val row = line.others.getOrNull(now) ?: below.others[i]
                SegmentSlot(first = false, last = false) {
                    RemoteOne(active?.takeIf { now >= 0 && line.state == ListingState.KNOWN }, row, target, actions.opener)
                }
            } }
            SegmentSlot(first = false, last = last) {
                ListRow(
                    mark = { RowGlyph(MokeIcons.Add) },
                    title = stringResource(R.string.tmux_new),
                    subtitle = null,
                    enabled = active?.state?.let(::canCreateTmuxFromEndNotice) == true && actions.opener.opening == null,
                    onClick = { active?.let { actions.add(it.id) } },
                )
            }
        }
    }
}

/** Leads from [ts] to all sessions at its host, by its own connection or another one to the same target. */
@Composable
internal fun RemoteMenuItem(ts: TermSession, sessions: List<TermSession>, enabled: Boolean = true, onOpen: (TermSession) -> Unit) {
    val state by ts.tmuxShown.collectAsState()
    if (ts.host.isTelnet || !ts.host.tmuxEnabled && state.currentBinding == null) return
    val alive by ts.alive.collectAsState()
    val ready by ts.dataReady.collectAsState()
    val source = if (alive && ready) ts else {
        val peer = remoteViewers(sessions).firstOrNull {
            it.host == ts.host.id && it.scope.targetStamp == ts.scopeKey.targetStamp &&
                it.scope.networkEpoch == ts.scopeKey.networkEpoch && it.alive && it.ready && !it.state.targetChanged
        }
        sessions.firstOrNull { it.scopeKey == peer?.scope }
    }
    MenuItem(
        text = { Text(stringResource(R.string.tmux_open)) },
        leadingIcon = { Icon(MokeIcons.Dashboard, contentDescription = null, modifier = Modifier.size(20.dp)) },
        enabled = enabled && source != null,
        onClick = { source?.let(onOpen) },
    )
}

/** Its arrow tells what a tap does: it folds or unfolds the list, or leads to the page that tells why there is none. */
@Composable
private fun RemoteHeading(line: HostLine, named: Boolean, unfolded: Boolean, onFold: () -> Unit, onList: (() -> Unit)?) {
    val label = stringResource(R.string.remote_others)
    val progress = when (line.state) {
        ListingState.CONNECTING -> stringResource(R.string.session_connecting)
        ListingState.CHECKING -> stringResource(R.string.tmux_checking)
        else -> null
    }
    val reason = when (line.state) {
        ListingState.OFFLINE -> R.string.remote_offline
        ListingState.NOT_INSTALLED -> R.string.remote_not_installed
        ListingState.UNREADABLE -> R.string.remote_check_failed
        else -> null
    }?.let { stringResource(it) }
    val folds = unfolded || line.state == ListingState.KNOWN
    val leads = onList?.takeIf { !folds && progress == null }
    ListRow(
        mark = { RowGlyph(MokeIcons.Dashboard) },
        title = label,
        wholeTitle = true,
        // Where the host is not named above, it is in the second line, as in the rows of its sessions.
        subtitle = line.label.takeIf { named },
        status = if (line.state == ListingState.KNOWN) line.others.size.toString() else reason,
        statusYields = reason != null,
        maxLines = if (largeText()) 2 else 1,
        modifier = Modifier.semantics {
            if (progress != null) stateDescription = progress
            if (unfolded) collapse { onFold(); true } else if (folds) expand { onFold(); true }
        },
        onClickLabel = if (leads != null) stringResource(R.string.tmux_open) else null,
        onClick = if (folds) onFold else leads,
    ) {
        if (progress != null) CircularProgressIndicator(Modifier.size(16.dp).clearAndSetSemantics {}, strokeWidth = 2.dp)
        // Its place is kept, so that nothing beside it moves when the answer comes.
        Box(Modifier.padding(start = 4.dp, end = 15.dp).size(18.dp)) {
            val arrow = when {
                unfolded -> MokeIcons.KeyboardArrowUp
                folds -> MokeIcons.KeyboardArrowDown
                leads != null -> MokeIcons.KeyboardArrowRight
                else -> null
            }
            if (arrow != null) Icon(arrow, contentDescription = null, tint = MaterialTheme.colorScheme.outline)
        }
    }
}

@Composable
private fun RemoteOne(source: RemoteViewer?, session: TmuxSession, target: TmuxSessionRef, opener: RemoteOpener) {
    val working = stringResource(R.string.action_working)
    val opening = opener.opening?.sameInstance(target) == true
    val failure = opener.failed?.takeIf { it.target.sameInstance(target) }
    ListRow(
        mark = { if (opening) RemoteOpeningIndicator() else StateDot(false) },
        title = session.name,
        subtitle = if (failure != null) AnnotatedString(failure.message ?: stringResource(R.string.tmux_action_failed), SpanStyle(MaterialTheme.colorScheme.error)) else session.doing.orEmpty(),
        kept = if (failure != null) emptyList() else remoteDetail(session),
        cut = TextOverflow.MiddleEllipsis,
        enabled = source != null && (source.state.canManage || opening),
        faded = source == null,
        modifier = Modifier.semantics { if (opening) stateDescription = working },
        onClick = { source?.let { opener.open(it, target) } },
    ) {
        Spacer(Modifier.size(8.dp))
    }
}
