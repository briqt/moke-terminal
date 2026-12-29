package com.briqt.moke.ui

import android.widget.Toast
import androidx.compose.material3.LocalContentColor
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.progressSemantics
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.SubcomposeLayout
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import com.briqt.moke.R
import com.briqt.moke.core.uniffi.RemoteStatus
import com.briqt.moke.core.uniffi.TmuxPhase as CorePhase
import com.briqt.moke.core.uniffi.remoteListStatus
import com.briqt.moke.terminal.SessionResult
import com.briqt.moke.terminal.TmuxPhase
import com.briqt.moke.terminal.TmuxPresence
import com.briqt.moke.terminal.TmuxSelection
import com.briqt.moke.terminal.TmuxSession
import com.briqt.moke.terminal.TmuxUiState
import com.briqt.moke.terminal.ref
import com.briqt.moke.terminal.sameInstance
import com.briqt.moke.terminal.selectionFor
import kotlinx.coroutines.launch
import com.briqt.moke.ui.theme.MokeIcons
import com.briqt.moke.ui.theme.extra

private fun TmuxUiState.listStatus() = remoteListStatus(
    CorePhase.valueOf(phase.name), sessions.isEmpty().takeIf { snapshot != null || phase == TmuxPhase.READY },
)

@androidx.annotation.StringRes
private fun RemoteStatus.label(): Int? = when (this) {
    RemoteStatus.CHECKING -> R.string.tmux_checking
    RemoteStatus.EMPTY -> R.string.tmux_empty
    RemoteStatus.FAILED -> R.string.tmux_control_unavailable
    RemoteStatus.NOT_INSTALLED -> R.string.tmux_not_installed
    RemoteStatus.LIST -> null
}

/** A specific diagnosis, when present, is already displayed above the status line. */
internal fun tmuxPanelFallback(state: TmuxUiState, status: RemoteStatus = state.listStatus()): Int? =
    status.label().takeUnless { state.message != null && (status == RemoteStatus.FAILED || status == RemoteStatus.NOT_INSTALLED) }

internal data class TmuxManagement(
    val takeOver: suspend (TmuxSelection) -> SessionResult<Unit>,
    val rename: suspend (TmuxSelection, String) -> SessionResult<Unit>,
    val detach: suspend (TmuxSelection) -> SessionResult<Unit>,
    val kill: suspend (TmuxSelection) -> SessionResult<Unit>,
)

private enum class TmuxConfirmAction { TAKE_OVER, DETACH, END }
private data class TmuxConfirmation(val action: TmuxConfirmAction, val target: TmuxRowTarget)
private data class OpenFailure(val selection: TmuxSelection, val message: String)

private fun TmuxUiState.rowFor(selection: TmuxSelection): TmuxSession? {
    if (targetChanged || snapshot?.scope != selection.scope || !snapshot.verified) return null
    val server = snapshot.observation.server ?: return null
    return sessions.firstOrNull { it.ref(server).sameInstance(selection.session) }
}

/** The list in either sheet: rows, safety gates and the create-and-open editor are the same.
 * [state]'s refreshing flag is projected by the caller to this sheet's explicit request only.
 */
@Composable
internal fun TmuxSessionList(
    state: TmuxUiState,
    title: String,
    targetLabel: String,
    defaultName: String,
    /** Set while the sheet around it has to stay. */
    held: MutableState<Boolean>,
    onBack: (() -> Unit)? = null,
    onOpen: suspend (TmuxSelection) -> SessionResult<Unit>,
    onOpened: () -> Unit,
    onNew: suspend (String) -> SessionResult<Unit>,
    onRefresh: (() -> Unit)? = null,
    onPlainShell: (() -> Unit)? = null,
    /** Its row is there either way, so that what is above it does not move under the finger. */
    plainShellEnabled: Boolean = true,
    management: TmuxManagement? = null,
    place: (TmuxSession) -> RemotePlace = { RemotePlace(elsewhere = it.clients) },
    lastOpened: LastOpenedRemote? = null,
) {
    var creating by remember { mutableStateOf(false) }
    var renameTarget by remember { mutableStateOf<TmuxRowTarget?>(null) }
    var confirmation by remember { mutableStateOf<TmuxConfirmation?>(null) }
    // Replace an existing icon on the selected row so that the other rows stay in place.
    var openingKey by remember { mutableStateOf<String?>(null) }
    val opening = openingKey != null
    var failure by remember { mutableStateOf<OpenFailure?>(null) }
    val latest by rememberUpdatedState(state)
    val genericFailure by rememberUpdatedState(stringResource(R.string.tmux_action_failed))
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    SideEffect { held.value = opening || state.busy }
    DisposableEffect(held) { onDispose { held.value = false } }
    val refreshAction: @Composable () -> Unit = {
                // 不属于某一行的操作（新建、改名、结束等对话框之后的收尾）在标题栏右侧固定位置转圈，同样不改面板高度。
                val sheetBusy = state.busy && !opening
                val workingDescription = stringResource(R.string.action_working)
                if (onRefresh != null && canRefreshTmuxObservation(state)) {
                    val refreshDescription = stringResource(R.string.tmux_refresh)
                    val refreshStatus = if (state.refreshing) stringResource(R.string.tmux_checking)
                        else if (sheetBusy) workingDescription else ""
                    IconButton(
                        onClick = onRefresh,
                        enabled = !state.busy && !opening && !state.refreshing,
                        modifier = Modifier.sizeIn(minWidth = 48.dp, minHeight = 48.dp).semantics {
                            contentDescription = refreshDescription
                            stateDescription = refreshStatus
                        },
                    ) {
                        if (state.refreshing || sheetBusy) {
                            CircularProgressIndicator(modifier = Modifier.size(24.dp).clearAndSetSemantics {}, strokeWidth = 2.dp)
                        } else {
                            Icon(MokeIcons.Refresh, contentDescription = null, tint = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = LocalContentColor.current.alpha))
                        }
                    }
                } else if (sheetBusy) {
                    Box(Modifier.size(48.dp).semantics { contentDescription = workingDescription }, contentAlignment = Alignment.Center) {
                        CircularProgressIndicator(modifier = Modifier.size(24.dp).clearAndSetSemantics {}, strokeWidth = 2.dp)
                    }
                }
    }
    val status = state.listStatus()
    fun showFailure(selected: TmuxSelection, reason: String?) {
        val live = latest
        if (live.targetChanged || live.snapshot?.let { it.scope != selected.scope } == true) return
        val message = reason ?: genericFailure
        if (live.rowFor(selected) != null && live.listStatus() == RemoteStatus.LIST) {
            failure = OpenFailure(selected, message)
        } else {
            // The original object is gone. Do not attach its error to a replacement or move the list.
            Toast.makeText(context, message, Toast.LENGTH_LONG).show()
        }
    }
    val failedRow = failure?.takeIf { status == RemoteStatus.LIST }?.let { state.rowFor(it.selection) }
    if (failure != null && failedRow == null) SideEffect { failure = null }
    val targetDescription = stringResource(R.string.tmux_target, targetLabel)
    SessionListLayout(
        picker = onPlainShell != null, hasRows = status == RemoteStatus.LIST,
        heading = {
            SheetTitle(title, targetLabel, targetDescription, onBack?.let { back -> { if (!opening && !state.busy) back() } }) { refreshAction() }
        },
        actions = {
            PanelFoot {
                val canCreate = canCreateTmuxFromEndNotice(state) && !opening
                if (onPlainShell == null) {
                    PanelAction(MokeIcons.Add, stringResource(R.string.tmux_new), enabled = canCreate) { creating = true }
                } else {
                    PickerActions(
                        onPlainShell, plainShellEnabled && !opening && !state.busy,
                        onCreate = { creating = true }, canCreate = canCreate,
                    )
                }
            }
        },
    ) {
        if (state.message != null && (failedRow == null || state.message != failure?.message)) {
            item("message") {
                InfoNote(state.message, error = true,
                    modifier = Modifier.padding(horizontal = NotePad, vertical = 8.dp))
            }
        }
        if (status != RemoteStatus.LIST) {
            item("status") {
                val retry = onRefresh?.takeIf { status == RemoteStatus.FAILED && canRefreshTmuxObservation(state) }
                RemoteStatusLine(
                    status, retry, retryEnabled = !state.busy && !opening && !state.refreshing,
                    showLabel = tmuxPanelFallback(state, status) != null,
                )
            }
        }
        if (status == RemoteStatus.LIST || status == RemoteStatus.EMPTY) {
            if (state.presence is TmuxPresence.Unknown && state.lastBinding != null && state.message == null) item("unknown") {
                TmuxStatusText(stringResource(R.string.tmux_current_unknown))
            }
            val ordered = if (lastOpened != null) {
                orderPickerRemoteSessions(
                    sessions = state.sessions,
                    savedName = lastOpened.sessionName,
                    savedTargetStamp = lastOpened.targetStamp,
                    currentTargetStamp = lastOpened.currentTargetStamp,
                    targetChanged = state.targetChanged,
                    place = place,
                )
            } else {
                state.sessions.map { PickerRemoteRow(it, place(it), lastOpened = false) }
            }
            items(ordered, key = { it.session.key }) { item ->
                val row = item.session
                val rowKey = row.key
                val selected = state.selectionFor(row)
                val attached = isCurrentTmuxRow(state, row)
                val current = attached && (onPlainShell != null || item.place.front)
                val enabled = !opening && state.canManage && selected != null
                TmuxSessionRow(
                    session = row,
                    place = item.place,
                    lastOpened = item.lastOpened,
                    current = current,
                    attached = attached,
                    // For the moment that something is under way the rows look as they did.
                    enabled = enabled || opening || state.busy,
                    loading = openingKey == rowKey,
                    error = if (row == failedRow) failure?.message else null,
                    showManagement = management != null,
                    managementEnabled = enabled,
                    onOpen = {
                        if (enabled) {
                            openingKey = rowKey
                            failure = null
                            scope.launch {
                                try {
                                    completeTmuxUiAction({ onOpen(selected) }, onOpened) { showFailure(selected, it) }
                                } finally { openingKey = null }
                            }
                        }
                    },
                    // Freeze both the identity and the impact shown in each confirmation.
                    target = selected?.let { TmuxRowTarget(it, row.clients, targetLabel) },
                    onRename = { renameTarget = it },
                    onConfirm = { action, target -> confirmation = TmuxConfirmation(action, target) },
                )
            }
        }
    }
    if (creating) {
        TmuxNameDialog(
            initial = defaultName,
            state = state,
            onDismiss = { creating = false },
            onSubmit = onNew,
            onSuccess = { creating = false; onOpened() },
        )
    }
    renameTarget?.let { target ->
        TmuxNameDialog(
            initial = target.selection.session.name,
            originalName = target.selection.session.name,
            state = state,
            onDismiss = { renameTarget = null },
            onSubmit = { management?.rename?.invoke(target.selection, it) ?: SessionResult.Failure() },
            onSuccess = { renameTarget = null },
        )
    }
    confirmation?.let { pending ->
        val target = pending.target
        val name = target.selection.session.name
        val action = pending.action
        AsyncTmuxConfirmDialog(
            title = stringResource(when (action) {
                TmuxConfirmAction.TAKE_OVER -> R.string.tmux_take_over_confirm_title
                TmuxConfirmAction.DETACH -> R.string.tmux_detach_confirm_title
                TmuxConfirmAction.END -> R.string.tmux_kill_confirm_title
            }),
            message = stringResource(R.string.tmux_target, target.targetLabel) + "\n\n" + when (action) {
                TmuxConfirmAction.TAKE_OVER -> pluralStringResource(R.plurals.tmux_take_over_confirm_message, target.clients, target.clients, name)
                TmuxConfirmAction.DETACH -> pluralStringResource(R.plurals.tmux_detach_confirm_message, target.clients, target.clients, name)
                TmuxConfirmAction.END -> stringResource(R.string.tmux_kill_confirm_message, name) +
                    if (target.clients > 0) "\n" + pluralStringResource(R.plurals.tmux_end_clients, target.clients, target.clients) else ""
            },
            confirmLabel = stringResource(when (action) {
                TmuxConfirmAction.TAKE_OVER -> R.string.tmux_take_over
                TmuxConfirmAction.DETACH -> R.string.tmux_detach
                TmuxConfirmAction.END -> R.string.tmux_kill
            }),
            state = state,
            destructive = action == TmuxConfirmAction.END,
            onDismiss = { confirmation = null },
            onConfirm = {
                when (action) {
                    TmuxConfirmAction.TAKE_OVER -> management?.takeOver?.invoke(target.selection)
                    TmuxConfirmAction.DETACH -> management?.detach?.invoke(target.selection)
                    TmuxConfirmAction.END -> management?.kill?.invoke(target.selection)
                } ?: SessionResult.Failure()
            },
            onSuccess = { confirmation = null; if (action == TmuxConfirmAction.TAKE_OVER) onOpened() },
        )
    }
}

/** Keep a usable list even if the two controls together are taller than the window. */
@Composable
private fun SessionListLayout(
    picker: Boolean,
    hasRows: Boolean,
    heading: @Composable () -> Unit,
    actions: @Composable () -> Unit,
    rows: LazyListScope.() -> Unit,
) {
    val titleHeight = MaterialTheme.typography.bodyLarge.lineHeight
    val detailHeight = MaterialTheme.typography.bodyMedium.lineHeight
    val ground = if (picker && hasRows) Modifier.background(MaterialTheme.extra.row) else Modifier
    SubcomposeLayout(Modifier.fillMaxWidth()) { constraints ->
        // Measure the real controls at their natural height, including wrapped text and system insets.
        val natural = Constraints.fixedWidth(constraints.maxWidth)
        val head = subcompose("heading", heading).single().measure(natural)
        val foot = subcompose("actions", actions).single().measure(natural)
        val top = if (picker) 12.dp.roundToPx() else 0
        val row = maxOf(RowTwoLines.roundToPx(), titleHeight.roundToPx() + detailHeight.roundToPx() + 8.dp.roundToPx())
        val needed = row + 6.dp.roundToPx() + 4.dp.roundToPx()
        val fixFoot = foot.height + needed <= constraints.maxHeight
        val fixHead = top + head.height + foot.height + needed <= constraints.maxHeight
        val above = if (fixHead) top + head.height else 0
        val below = if (fixFoot) foot.height else 0
        val list = subcompose("list") {
            LazyColumn(
                modifier = Modifier.fillMaxWidth().sessionListViewport(top = 6.dp, bottom = 4.dp).then(ground),
                verticalArrangement = Arrangement.spacedBy(SegmentGap),
            ) {
                if (!fixHead) item("heading") { heading() }
                // Keep the actions before changing content so a new row cannot take a button's place.
                if (!fixFoot) item("actions") { actions() }
                rows()
            }
        }.single().measure(natural.copy(maxHeight = constraints.maxHeight - above - below))
        val height = if (picker) constraints.maxHeight else maxOf(constraints.minHeight, above + list.height + below)
        layout(constraints.maxWidth, height) {
            if (fixHead) head.placeRelative(0, top)
            list.placeRelative(0, above)
            if (fixFoot) foot.placeRelative(0, height - below)
        }
    }
}

/** Use each complete button's single-line width, including its padding and icon. */
@Composable
private fun PickerActions(onShell: () -> Unit, canUseShell: Boolean, onCreate: () -> Unit, canCreate: Boolean) {
    Layout(modifier = Modifier.fillMaxWidth(), content = {
        val target = Modifier.heightIn(min = 48.dp)
        MokeButton(onShell, target, enabled = canUseShell, tonal = true) {
            Text(stringResource(R.string.tmux_plain_shell), textAlign = TextAlign.Center)
        }
        MokeButton(onCreate, target, enabled = canCreate) {
            Icon(MokeIcons.Add, contentDescription = null, modifier = Modifier.size(ButtonDefaults.IconSize))
            Spacer(Modifier.width(ButtonDefaults.IconSpacing))
            Text(stringResource(R.string.tmux_new), textAlign = TextAlign.Center)
        }
    }) { (shell, create), constraints ->
        val width = constraints.maxWidth
        val gap = 8.dp.roundToPx()
        val available = width - gap
        val first = shell.maxIntrinsicWidth(Constraints.Infinity)
        val second = create.maxIntrinsicWidth(Constraints.Infinity)
        if (first + second <= available) {
            val split = (available / 2).coerceIn(first, available - second)
            val left = shell.measure(Constraints.fixedWidth(split))
            val right = create.measure(Constraints.fixedWidth(available - split))
            val height = maxOf(left.height, right.height)
            layout(width, height) {
                left.placeRelative(0, (height - left.height) / 2)
                right.placeRelative(split + gap, (height - right.height) / 2)
            }
        } else {
            val top = shell.measure(Constraints.fixedWidth(width))
            val bottom = create.measure(Constraints.fixedWidth(width))
            layout(width, top.height + gap + bottom.height) {
                top.placeRelative(0, 0)
                bottom.placeRelative(0, top.height + gap)
            }
        }
    }
}

@Composable
internal fun RemoteStatusLine(
    status: RemoteStatus, retry: (() -> Unit)? = null, retryEnabled: Boolean = true, showLabel: Boolean = true,
) {
    val label = status.label()?.takeIf { showLabel }
    if (label != null || retry != null) {
        TmuxStatusText(label?.let { stringResource(it) }, status == RemoteStatus.CHECKING, retry, retryEnabled)
    }
}

@Composable
private fun TmuxStatusText(
    text: String?, loading: Boolean = false, retry: (() -> Unit)? = null,
    retryEnabled: Boolean = true,
) {
    val action: @Composable () -> Unit = {
        if (retry != null) TextButton(onClick = retry, enabled = retryEnabled) { Text(stringResource(R.string.tmux_retry)) }
    }
    val below = retry != null && text != null && largeText()
    Column(Modifier.fillMaxWidth().padding(horizontal = if (largeText()) 0.dp else NotePad)) {
        Row(
            Modifier.fillMaxWidth().heightIn(min = 48.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
        ) {
            if (loading) CircularProgressIndicator(Modifier.size(20.dp).clearAndSetSemantics {}, strokeWidth = 2.dp)
            if (text != null) Text(
                text, Modifier.weight(1f).padding(vertical = 8.dp).then(if (loading) Modifier.progressSemantics() else Modifier),
                style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            if (!below) action()
        }
        if (below) Box(Modifier.align(Alignment.End)) { action() }
    }
}

/** Only a count reduced by the active clients of this app describes other clients. */
@Composable
internal fun remoteDetail(session: TmuxSession, clients: Int = session.clients): List<String> = listOfNotNull(
    if (session.windows > 1) pluralStringResource(R.plurals.tmux_windows, session.windows, session.windows) else null,
    if (clients > 0) pluralStringResource(
        if (clients < session.clients) R.plurals.tmux_other_clients else R.plurals.tmux_clients, clients, clients,
    ) else null,
)

@Composable
internal fun RemoteOpeningIndicator() {
    CircularProgressIndicator(Modifier.size(RowIcon).clearAndSetSemantics {}, strokeWidth = 2.dp)
}

@Composable
private fun TmuxSessionRow(
    session: TmuxSession,
    place: RemotePlace,
    lastOpened: Boolean = false,
    current: Boolean,
    /** The connection that the list comes from is in it, even if another session is in front. */
    attached: Boolean,
    enabled: Boolean,
    loading: Boolean,
    error: String?,
    showManagement: Boolean,
    managementEnabled: Boolean,
    onOpen: () -> Unit,
    target: TmuxRowTarget?,
    onRename: (TmuxRowTarget) -> Unit,
    onConfirm: (TmuxConfirmAction, TmuxRowTarget) -> Unit,
) {
    var menuExpanded by remember { mutableStateOf(false) }
    var menuTarget by remember { mutableStateOf<TmuxRowTarget?>(null) }
    val workingDescription = stringResource(R.string.action_working)
    val here = current || place.here
    val status = when {
        current -> R.string.tmux_current
        place.here -> R.string.tmux_opened
        lastOpened -> R.string.tmux_last_opened
        else -> null
    }
    ListRow(
        mark = { if (loading && !showManagement) RemoteOpeningIndicator() else StateDot(here) },
        title = session.name,
        titleStatus = status?.let { stringResource(it) },
        subtitle = if (error == null) session.doing.orEmpty() else AnnotatedString(error, SpanStyle(MaterialTheme.colorScheme.error)),
        kept = remoteDetail(session, place.elsewhere),
        strong = true,
        current = current,
        enabled = enabled,
        cut = TextOverflow.MiddleEllipsis,
        onClickLabel = stringResource(if (current) R.string.tmux_return else R.string.tmux_attach),
        onClick = onOpen,
        modifier = Modifier.semantics {
            if (loading) stateDescription = workingDescription
            if (error != null) liveRegion = LiveRegionMode.Polite
        },
    ) {
        if (!showManagement) Spacer(Modifier.size(8.dp))
        else if (loading) Box(Modifier.size(48.dp), contentAlignment = Alignment.Center) {
            RemoteOpeningIndicator()
        } else Box {
            IconButton(onClick = {
                if (target != null) {
                    menuTarget = target
                    menuExpanded = true
                }
            }, enabled = managementEnabled,
                modifier = Modifier.sizeIn(minWidth = 48.dp, minHeight = 48.dp)) {
                Icon(MokeIcons.MoreVert, contentDescription = stringResource(R.string.tmux_more_for, session.name), tint = MaterialTheme.colorScheme.outline)
            }
            // Keep the captured content through the row menu's fade-only exit transition.
            TmuxRowDropdownMenu(expanded = menuExpanded, onDismissRequest = { menuExpanded = false }) {
                menuTarget?.let { frozen ->
                    val menu = tmuxRowMenuState(frozen, target, managementEnabled, attached)
                    fun choose(action: (TmuxRowTarget) -> Unit) {
                        menu.target?.let {
                            menuExpanded = false
                            action(it)
                        }
                    }
                    Text(frozen.selection.session.name, style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp))
                    MenuItem(
                        text = { Text(stringResource(R.string.tmux_rename)) },
                        leadingIcon = { Icon(MokeIcons.Edit, contentDescription = null) },
                        enabled = menu.canManage,
                        onClick = { choose(onRename) },
                    )
                    MenuItem(
                        text = { Text(stringResource(R.string.tmux_take_over)) },
                        leadingIcon = { Icon(MokeIcons.Login, contentDescription = null) },
                        enabled = menu.canTakeOver,
                        onClick = { choose { onConfirm(TmuxConfirmAction.TAKE_OVER, it) } },
                    )
                    MenuItem(
                        text = { Text(stringResource(R.string.tmux_detach)) },
                        leadingIcon = { Icon(MokeIcons.LinkOff, contentDescription = null) },
                        enabled = menu.canDetach,
                        onClick = { choose { onConfirm(TmuxConfirmAction.DETACH, it) } },
                    )
                    MenuLine()
                    MenuItem(
                        text = { Text(stringResource(R.string.tmux_kill), color = MaterialTheme.colorScheme.error) },
                        leadingIcon = { Icon(MokeIcons.Close, contentDescription = null, tint = MaterialTheme.colorScheme.error) },
                        enabled = menu.canManage,
                        onClick = { choose { onConfirm(TmuxConfirmAction.END, it) } },
                    )
                }
            }
        }
    }
}

/** A small, IME-resized editor; a failed request never discards the user's draft. */
@Composable
internal fun TmuxNameDialog(
    initial: String,
    state: TmuxUiState,
    onDismiss: () -> Unit,
    onSubmit: suspend (String) -> SessionResult<Unit>,
    onSuccess: () -> Unit,
    originalName: String? = null,
    fromEndNotice: Boolean = false,
) {
    val draft = remember { TmuxNameDraft(initial, selectAll = originalName == null) }
    var submitted by remember { mutableStateOf(false) }
    var submitting by remember { mutableStateOf(false) }
    // The reply belongs to this draft. The next list observation has its own status.
    var failure by remember { mutableStateOf<String?>(null) }
    val fallback = stringResource(R.string.form_action_failed)
    val scope = rememberCoroutineScope()
    val target = remember { EditorTarget() }
    LaunchedEffect(Unit) { target.reveal() }
    val validName = FormValidation.tmuxName(draft.value.text)
    val allowed = when {
        originalName != null -> state.canManage
        fromEndNotice -> canCreateTmuxFromEndNotice(state)
        else -> canCreateTmuxFromEndNotice(state)
    }
    fun submit() {
        if (submitting || !allowed) return
        submitted = true
        if (!validName) { scope.launch { target.reveal() }; return }
        submitting = true
        failure = null
        scope.launch {
            try {
                completeTmuxUiAction({ onSubmit(draft.value.text.trim()) }, onSuccess) {
                    failure = it ?: fallback
                }
            } finally { submitting = false }
        }
    }
    MokeDialog(
        onDismissRequest = { if (!submitting) onDismiss() },
        title = { Text(stringResource(if (originalName == null) R.string.tmux_new else R.string.tmux_rename_title), style = MaterialTheme.typography.titleMedium) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                if (originalName != null) Text(originalName, style = MaterialTheme.typography.bodyMedium)
                FormTextField(
                    value = draft.value, onValueChange = {
                        if (it.text != draft.value.text) failure = null
                        draft.update(it)
                    }, label = stringResource(R.string.tmux_name_hint),
                    error = if (!validName) stringResource(R.string.tmux_name_invalid) else null, submitted = submitted,
                    enabled = !submitting && !state.busy,
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                    keyboardActions = KeyboardActions(onDone = { submit() }), modifier = Modifier.editorTarget(target),
                )
                (failure ?: state.message?.takeUnless { submitted })?.let { InfoNote(it, error = true) }
            }
        },
        confirmButton = {
            TextButton(enabled = !submitting && allowed, onClick = { submit() }, modifier = Modifier.heightIn(min = 48.dp)) {
                Text(stringResource(if (submitting) R.string.action_working else if (originalName == null) R.string.tmux_create_open else R.string.action_rename))
            }
        },
        dismissButton = {
            TextButton(enabled = !submitting, onClick = onDismiss, modifier = Modifier.heightIn(min = 48.dp)) { Text(stringResource(R.string.action_cancel)) }
        },
    )
}

@Composable
private fun AsyncTmuxConfirmDialog(
    title: String,
    message: String,
    confirmLabel: String,
    state: TmuxUiState,
    destructive: Boolean,
    onDismiss: () -> Unit,
    onConfirm: suspend () -> SessionResult<Unit>,
    onSuccess: () -> Unit,
) {
    var submitting by remember { mutableStateOf(false) }
    var failure by remember { mutableStateOf<String?>(null) }
    val fallback = stringResource(R.string.tmux_action_failed)
    val scope = rememberCoroutineScope()
    MokeDialog(
        onDismissRequest = { if (!submitting) onDismiss() },
        title = { Text(title, style = MaterialTheme.typography.titleMedium) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(message)
                if (!submitting) (failure ?: state.message)?.let { InfoNote(it, error = true) }
            }
        },
        confirmButton = {
            TextButton(enabled = !submitting && state.canManage, modifier = Modifier.heightIn(min = 48.dp), onClick = {
                if (!submitting) {
                    submitting = true
                    failure = null
                    scope.launch {
                        try {
                            completeTmuxUiAction(onConfirm, onSuccess) { failure = it ?: fallback }
                        } finally { submitting = false }
                    }
                }
            }) {
                Text(if (submitting) stringResource(R.string.action_working) else confirmLabel,
                    color = if (destructive) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurface)
            }
        },
        dismissButton = {
            TextButton(enabled = !submitting, onClick = onDismiss, modifier = Modifier.heightIn(min = 48.dp)) { Text(stringResource(R.string.action_cancel)) }
        },
    )
}
