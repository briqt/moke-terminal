package com.briqt.moke.terminal

import android.content.Context
import com.briqt.moke.core.uniffi.Destination
import com.briqt.moke.core.uniffi.ListedSession
import com.briqt.moke.core.uniffi.Landing
import com.briqt.moke.core.uniffi.SessionListRow
import com.briqt.moke.core.uniffi.landing
import com.briqt.moke.core.uniffi.tmuxListingKey
import kotlinx.coroutines.async
import android.os.SystemClock
import com.briqt.moke.MokeApplication
import com.briqt.moke.R
import com.briqt.moke.core.uniffi.HostKeys
import com.briqt.moke.core.uniffi.OperationId
import com.briqt.moke.core.uniffi.ProgramStatus
import com.briqt.moke.core.uniffi.StoreEdit
import com.briqt.moke.core.uniffi.ReorderList
import com.briqt.moke.core.uniffi.SessionRowRequest
import com.briqt.moke.core.uniffi.SessionRowText
import com.briqt.moke.core.uniffi.TmuxView
import com.briqt.moke.core.uniffi.SessionTmuxPresence
import com.briqt.moke.core.uniffi.commitListOrder
import com.briqt.moke.core.uniffi.EffectiveTarget
import com.briqt.moke.core.uniffi.sameConnectionTarget
import com.briqt.moke.data.ConnectionAccess
import com.briqt.moke.data.HostSummary
import com.briqt.moke.data.HostStore
import com.briqt.moke.data.KeyStore
import com.briqt.moke.data.NetworkSummary
import com.briqt.moke.data.NetworkStore
import com.briqt.moke.data.Route
import com.briqt.moke.data.SettingsStore
import com.briqt.moke.data.TelnetBackspace
import com.briqt.moke.data.TelnetCharset
import com.briqt.moke.data.TmuxTargetStamp
import com.briqt.moke.data.kernel.StoredRoute
import com.briqt.moke.data.kernel.routeOf
import com.briqt.moke.data.routeSpec
import com.briqt.moke.localized
import com.briqt.moke.net.NetworkRecovery
import com.briqt.moke.net.RecoveryKind
import com.briqt.moke.terminal.attach.AttachmentInputTracker
import com.briqt.moke.terminal.attach.AttachmentStatus
import com.briqt.moke.terminal.attach.AttachmentUploads
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicLong
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.distinctUntilChangedBy
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.launchIn
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.onEach
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.withContext

/** Text for a session. [returned] is set when it was sent and did not get through, until it is shown again. */
data class Draft(val text: String = "", val returned: Boolean = false)

/** A program asked for the user while nobody was looking: in its own [words], or null when it only rang the bell. */
data class Attention(val words: String?)

internal fun TmuxSessionRef.listKey() = tmuxListingKey(server.core(), id, created)

internal data class SessionHost(val name: String, val folder: String, val order: Long)

/** The connection and scrollback outlive their currently attached Android view. */
class TermSession internal constructor(
    val id: String,
    val host: HostSummary,
    internal val group: SessionHost = SessionHost(host.displayName, host.group, 0),
    initial: Destination = Destination.Shell,
    internal val missing: Boolean = false,
    val controller: TerminalController,
    internal val session: HostTerminalSession,
    internal val transport: KernelTerminal,
    val jumpHost: HostSummary?,
    val network: NetworkSummary?,
    val scopeKey: TmuxScope,
    val tmuxIntent: TmuxIntent,
    /** A refused connection never joins the hub. Keep only its destination, never a takeover. */
    internal val refusedTarget: TmuxSessionRef? = null,
    val title: StateFlow<String>,
    val customTitle: MutableStateFlow<String?>,
    val alive: StateFlow<Boolean>,
    val startedAt: Long,
    bindTmux: (TermSession) -> RustTmuxSession,
    internal val opened: ULong = 0u,
    internal val titles: SessionTitles = SessionTitles(),
    val customPrefix: MutableStateFlow<String?> = MutableStateFlow(null),
    val keepAliveEligible: Boolean = true,
    internal val fileBinding: OperationId? = null,
    /** The host is set to mosh, but this session was opened over SSH because the server has no mosh-server. */
    val sshInsteadOfMosh: Boolean = false,
    private val startsCommand: Boolean = false,
) {
    val destination = MutableStateFlow(initial)
    // Only a picker host has a shell choice. An explicit command or a
    // saved startup command on another host can attach after the first read.
    internal val plainShell get() = host.tmuxEnabled && !startsCommand && destination.value == Destination.Shell
    val undecided get() = destination.value == Destination.Undecided
    internal var published = false
    internal val connectionId get() = scopeKey.connectionId
    internal var previousCatalog: TmuxUiState? = null
    // The last disconnected terminal is still readable while a replacement
    // signs in. Only one screen is retained, even across failed retries.
    internal var priorTerminal: TermSession? = null
    internal fun takePriorTerminal() = priorTerminal.also { priorTerminal = null }
    internal var lastDirectory: SessionDirectory? = null
    private var retainingTitle = false

    internal fun listing(directory: SessionDirectory?, where: Destination = destination.value) = ListedSession(
        host.id, SessionListRow(group.name, group.folder, scopeKey.targetStamp, directory?.path, directory?.targetKey,
            directory?.targetLabel, startedAt, lastActivityAt), scopeKey.networkEpoch, tmuxState.value.targetChanged, where, null,
    )

    /** Latest batch of files pasted or shared into this session; null when nothing to show. */
    val attachments = MutableStateFlow<AttachmentStatus?>(null)
    /** What is written in the text box and not sent yet. It outlives the page. */
    val draft = MutableStateFlow(Draft())
    internal val attachmentInputTracker = AttachmentInputTracker(tmuxIntent != TmuxIntent.None) { revision ->
        transport.paneChanged(revision)
    }
    private val userInputs = AtomicLong()
    /** Counts the user's own keyboard, extra-key, composer and paste input, never protocol replies. */
    val userInputCount: Long get() = userInputs.get()
    fun noteUserInput() {
        userInputs.incrementAndGet()
        session.emulator?.inputChanged()
    }

    /** Whether this session's transport is mosh; [host] keeps the saved settings that bind authentication. */
    val usesMosh: Boolean get() = host.useMosh && !sshInsteadOfMosh
    /** Protocol label for this session, which may differ from the saved host after an SSH fallback. */
    val protocol: String get() = if (sshInsteadOfMosh) "SSH" else host.protocol

    /** Where this session was opened to. The paths it shows belong there, whatever its host says now. */
    internal val target = EffectiveTarget(host.routeSpec(), jumpHost?.routeSpec(), network?.routeSpec())

    private val metadata = SessionMetadata(scopeKey, SessionDirectoryTarget(scopeKey, host.host, host.displayName))
    val directory: StateFlow<SessionDirectory?> = metadata.directory
    internal val rowDirectory = metadata.rowDirectory
    val oscFileHint: StateFlow<String?> = metadata.oscFileHint
    init {
        controller.directoryReportFromTarget = metadata::fromTarget
    }
    // A remote home path is not known from login alone. Shell reports can still identify "~".
    private val automatic = MutableStateFlow(SessionRowRequest(
        label = group.name.coreText(), address = host.host.coreText(), user = host.username.coreText(),
        custom = "", customPrefix = "", remoteSession = "", programTitle = "", directory = "", home = "",
        // Keep the optional host part available when a page changes its grouping.
        mosh = usesMosh, telnet = host.isTelnet, ungrouped = true,
    ))
    internal val automaticRow = automatic.asStateFlow()
    private var resolvedPrefix = customPrefix.value
    private var resolvedTitle = customTitle.value
    private var prefixSource: TmuxUiState? = null
    internal var unnumbered: SessionRowText = SessionTitlePolicy.row(automatic.value, resolvedPrefix, resolvedTitle)
        private set
    private val visible = MutableStateFlow(unnumbered)
    internal val row = visible.asStateFlow()
    private val displayTitleState = MutableStateFlow(unnumbered.title)
    val displayTitle = displayTitleState.asStateFlow()
    @Volatile var lastActivityAt: Long = startedAt
    val dataReady = MutableStateFlow(false)
    @Volatile internal var dataReadyAtElapsedMs: Long = -1L
    val connectFailed = MutableStateFlow(false)
    // A failed retry belongs to the end bar, never to the old terminal's scrollback.
    internal val reconnectNotice = MutableStateFlow<String?>(null)
    /** The connection was lost after it had come up, unlike when the remote shell exits. */
    val disconnected = MutableStateFlow(false)
    /** Whether or not notifications are on. [SessionManager.seen] and the end of the session clear it. */
    val attention = MutableStateFlow<Attention?>(null)
    /** It asked for the user once when the system let no notification through. */
    val unheard = MutableStateFlow(false)
    val endedInBackground = MutableStateFlow(false)
    /** It ended in the background after the system had kept this app from its network. */
    val endedByRestraint = MutableStateFlow(false)
    private val closedByUser = CompletableDeferred<Unit>()
    internal val isClosedByUser: Boolean get() = closedByUser.isCompleted
    internal val onUserClose get() = closedByUser.onAwait
    internal fun markUserClosed(): Boolean = closedByUser.complete(Unit)
    val recovery = MutableStateFlow<NetworkRecovery?>(null)
    val loginNetwork = MutableStateFlow<NetworkSummary?>(null)
    private val telnetCharsetState = MutableStateFlow(host.telnetCharset)
    private val telnetBackspaceState = MutableStateFlow(host.telnetBackspace)
    val telnetCharset: StateFlow<TelnetCharset> = telnetCharsetState.asStateFlow()
    val telnetBackspace: StateFlow<TelnetBackspace> = telnetBackspaceState.asStateFlow()
    val forwards: PortForwards? get() = forwarding.takeUnless { undecided }
    private val forwarding = (transport as? KernelForwardSource)?.let { PortForwards(KernelForwardBackend(it)) }
    internal val tmux = bindTmux(this)
    val tmuxState: StateFlow<TmuxUiState> = tmux.state
    val tmuxShown: StateFlow<TmuxUiState> = tmux.shown

    /** Tells the terminal which pane directory, if any, a just published tmux state can vouch for. */
    internal fun notePaneSample(view: TmuxView) {
        val observed = view.pane?.sample()?.takeIf { it.binding.scope == scopeKey }
        val managed = tmuxIntent != TmuxIntent.None || view.lastBinding != null || view.presence is SessionTmuxPresence.Attached
        attachmentInputTracker.observe(observed, managed, view.targetChanged)
        controller.notePanePublished(TerminalDirectory.usablePaneKey(observed), observed?.generation ?: 0L)
    }

    fun setCustomTitle(title: String?) { customTitle.value = SessionTitlePolicy.userValue(title) }
    fun setCustomPrefix(prefix: String?) { customPrefix.value = SessionTitlePolicy.userValue(prefix) }
    fun setTitleOverrides(prefix: String?, title: String?) {
        setCustomPrefix(prefix)
        setCustomTitle(title)
    }

    fun setTelnetCharset(charset: TelnetCharset) {
        telnetCharsetState.value = charset
        (transport as? TelnetControls)?.setCharset(charset)
    }

    fun setTelnetBackspace(backspace: TelnetBackspace) {
        telnetBackspaceState.value = backspace
        (transport as? TelnetControls)?.setBackspace(backspace)
    }

    internal fun onDirectory(rawUri: String) {
        metadata.update(tmuxState.value, alive.value)
        metadata.onDirectory(rawUri)
    }
    /**
     * Whether this session needs the application kept alive. Until its page first opens it has no connection, only a
     * place in the list, which is worth a service while the user is here to open it and not after they left.
     */
    internal fun needsKeepAlive(appVisible: Boolean): Boolean =
        keepAliveEligible && alive.value && (session.started.value || appVisible)
    internal fun endMetadata() {
        lastDirectory = directory.value ?: lastDirectory
        metadata.end()
    }
    /** Keep the last witnessed name across reconnect, without feeding a numbered name back to the core. */
    internal fun retainTitle(old: TermSession, remote: String?) {
        val previous = old.automaticRow.value
        retainingTitle = true
        resolve(if (remote != null) automatic.value.copy(remoteSession = remote.coreText()) else automatic.value.copy(
            remoteSession = previous.remoteSession, programTitle = previous.programTitle, directory = previous.directory,
        ))
    }

    /** Only a changed name needs a pass over the other sessions. */
    private fun resolve(input: SessionRowRequest): Boolean {
        val prefix = customPrefix.value
        val title = customTitle.value
        if (automatic.value == input && resolvedPrefix == prefix && resolvedTitle == title) return false
        val old = unnumbered
        automatic.value = input
        resolvedPrefix = prefix
        resolvedTitle = title
        unnumbered = SessionTitlePolicy.row(input, prefix, title)
        if (undecided) {
            updateDisplayTitle(unnumbered.title)
            return false
        }
        if (old.title != unnumbered.title) return true
        if (old != unnumbered) updateDisplayTitle(displayTitleState.value)
        return false
    }

    internal fun refreshAutomaticTitle(settled: Boolean = false): Boolean {
        if (settled) retainingTitle = false
        val tmux = tmuxState.value
        metadata.update(tmux, alive.value)
        if (!alive.value) {
            // Keep the last automatic values, but the user can still rename this row.
            return resolve(automatic.value)
        }
        // Only a verified read of the same target tells something new.
        val bound = tmux.currentBinding
        val verified = tmux.snapshot?.verified == true
        if (destination.value is Destination.Remote) {
            if (bound == null) {
                // A failed one does not prove a return to the shell.
                if (tmux.presence !is TmuxPresence.Shell || !verified || tmux.targetChanged) return resolve(automatic.value)
                destination.value = Destination.Shell
                lastDirectory = null
                retainingTitle = false
            } else if (!verified && !tmux.targetChanged && destination.value == Destination.Remote(bound.session.listKey())) {
                // The list is out of date once a session was created over this connection, which is still in the same one.
                return resolve(automatic.value.copy(remoteSession = bound.session.name.coreText()))
            }
        }
        val remote = when {
            bound == null -> ""
            prefixSource === tmux -> automatic.value.remoteSession
            else -> SessionTitlePolicy.automaticPrefix(scopeKey, tmux, true)
        }
        prefixSource = tmux.takeIf { bound != null }
        if (!undecided) bound?.session?.let { destination.value = Destination.Remote(it.listKey()) }
        directory.value?.let { lastDirectory = it }
        val program = if (bound != null) {
            tmux.currentPane?.takeIf { remote.isNotEmpty() && it.binding == bound }?.pane?.title
        } else {
            transport.program.value?.title?.takeIf { it.isNotBlank() } ?: title.value
        }
        val path = directory.value?.path ?: rowDirectory.value
        if (bound != null || !program.isNullOrBlank() || path != null) retainingTitle = false
        return resolve(if (retainingTitle) automatic.value else automatic.value.copy(
            remoteSession = remote,
            programTitle = program?.takeIf(::wellFormedUtf16).orEmpty(),
            directory = path.orEmpty(),
        ))
    }

    internal fun updateDisplayTitle(title: String) {
        visible.value = unnumbered.copy(title = title)
        displayTitleState.value = title
    }
}

/** Application-owned terminal connections, with no name/ID based guesses about their tmux client. */
class SessionManager internal constructor(
    context: Context,
    private val hostStore: HostStore,
    private val networkStore: NetworkStore,
    private val keyStore: KeyStore,
    settingsStore: SettingsStore,
    storeMutex: Mutex,
) {
    private val appContext = context.applicationContext
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val hostSequence = AtomicLong()
    private val openingSequence = AtomicLong()
    private val titles = SessionTitles()
    private val sessionJobs = ConcurrentHashMap<String, Job>()
    private var epochRoot: OperationId? = null
    private val networkEpochs = mutableMapOf<String, Long>()
    internal val connectionAccess = ConnectionAccess(::networkEpoch) { names ->
        (appContext as MokeApplication).kernelStores.view(*names, wait = true)
    }
    val attachmentUploads = AttachmentUploads(appContext, scope) { get(it.id) === it }
    private val _sessions = MutableStateFlow<List<TermSession>>(emptyList())
    val sessions: StateFlow<List<TermSession>> = _sessions.asStateFlow()
    internal val tmux = KernelTmuxBackend(this, appContext, hostStore, networkStore, keyStore, settingsStore, storeMutex)
    @OptIn(ExperimentalCoroutinesApi::class)
    private val restraint = BackgroundRestraint(appContext, scope, _sessions.flatMapLatest { list ->
        combine(list.filter { it.keepAliveEligible }.map { it.alive } + flowOf(false)) { alive -> alive.any { it } }
    })

    fun open(
        host: HostSummary,
        jumpHost: HostSummary? = null,
        network: NetworkSummary? = null,
        networkEpoch: Long,
        refusal: String? = null,
        carryFrom: TermSession? = null,
        startupCommand: String? = null,
        tmuxIntent: TmuxIntent = TmuxIntent.None,
        rememberEpoch: Long = 0L,
        observeTmux: Boolean = false,
        ephemeral: Boolean = false,
        suppressLogin: Boolean = false,
        sshInsteadOfMosh: Boolean = false,
        temporaryObserver: Boolean = false,
        /** Where the terminal that asked for this one is. This one connects there or not at all. */
        server: HostKeys? = null,
        inPlaceOf: TermSession? = null,
        undecided: Boolean = false,
        missing: Boolean = false,
        staged: Boolean = false,
    ): TermSession {
        if (temporaryObserver) require(ephemeral && observeTmux && host.forwardPorts.isBlank() && suppressLogin)
        val fallbackToSsh = sshInsteadOfMosh && host.useMosh && !host.isTelnet
        val mosh = host.useMosh && !fallbackToSsh
        val connection = UUID.randomUUID().toString()
        val id = inPlaceOf?.id ?: connection
        val nonce = connection.replace("-", "")
        val actualIntent = if (refusal == null) tmuxIntent else TmuxIntent.None
        val command = if (refusal != null) null else startupCommand ?: when (actualIntent) {
            is TmuxIntent.Open -> TmuxRemote.open(actualIntent.target, actualIntent.takeOver, clipboardOverride = mosh)
            is TmuxIntent.Restore -> TmuxRemote.restore(actualIntent.name, socketPath = actualIntent.socketPath, clipboardOverride = mosh)
            TmuxIntent.None -> null
        }
        val scopeKey = TmuxScope(TmuxTargetStamp.of(host, jumpHost, network), connection, networkEpoch)
        val sameTarget = SessionTitlePolicy.sameTarget(carryFrom?.scopeKey, scopeKey,
            sourceTargetChanged = carryFrom?.tmuxState?.value?.targetChanged == true)
        val overrides = SessionTitlePolicy.inherit(carryFrom?.let {
            SessionTitleOverrides(it.customPrefix.value, it.customTitle.value)
        }, sameTarget)
        // New connections inherit user values only, never another terminal's OSC, directory or pane.
        val title = MutableStateFlow("")
        val custom = MutableStateFlow(overrides.title)
        val prefix = MutableStateFlow(overrides.prefix)
        val alive = MutableStateFlow(true)
        val keepAliveEligible = refusal == null && !ephemeral
        var created: TermSession? = null
        val controller = TerminalController(
            context = appContext,
            onFinished = { exitCode ->
                val session = created
                if (session != null && exitCode < 0 && !session.controller.engineFailed.value) {
                    session.connectFailed.value = true
                    if (session.recovery.value == null) session.recovery.value = NetworkRecovery(RecoveryKind.EDIT_HOST)
                } else if (exitCode != 0) session?.disconnected?.value = true
                if (session != null && BackgroundKeepalive.shouldMarkEndedInBackground(
                        dataReady = session.dataReady.value,
                        closedByUser = session.isClosedByUser,
                        exitCode = exitCode,
                        appVisible = TerminalAlerts.appVisible,
                        dataReadyAtElapsedMs = session.dataReadyAtElapsedMs,
                        lastBackgroundedAtElapsedMs = TerminalAlerts.lastBackgroundedAtElapsedMs,
                        lastResumedAtElapsedMs = TerminalAlerts.lastResumedAtElapsedMs,
                        nowElapsedMs = SystemClock.elapsedRealtime(),
                    )
                ) {
                    session.endedInBackground.value = true
                    restraint.ended { session.endedByRestraint.value = true }
                }
                alive.value = false
                session?.attention?.value = null
                session?.endMetadata()
                session?.tmux?.dataEnded()
                if (session != null) restoreTerminal(session)
            },
            // An empty OSC clears the dynamic title; it must not freeze an obsolete fallback name.
            onTitle = { if (alive.value) title.value = it.orEmpty() },
            onDirectory = { created?.onDirectory(it) },
        )
        val onRecovery: (NetworkRecovery) -> Unit = { recovery ->
            created?.let {
                it.recovery.value = recovery
                it.loginNetwork.value = recovery.network.takeIf { recovery.kind == RecoveryKind.LOGIN_NETWORK }
            }
        }
        val observer = nonce.takeIf { !host.isTelnet && (mosh || actualIntent != TmuxIntent.None || observeTmux) }
        val autoPorts = if (host.isTelnet || undecided) emptyList() else PortForwards.parsePorts(host.forwardPorts).ports
        val transport: KernelTerminal = when {
            refusal != null -> RefusedTransport(appContext, refusal)
            host.isTelnet -> telnetTransport(host, jumpHost, network, scopeKey.networkEpoch, suppressLogin, onRecovery)
            mosh -> moshTransport(host, jumpHost, network, scopeKey.networkEpoch, suppressLogin, onRecovery, command, observer, autoPorts, server)
            else -> sshTransport(host, jumpHost, network, scopeKey.networkEpoch, suppressLogin, onRecovery, command, observer, observeTmux, autoPorts, server)
        }
        controller.engineId = connection
        val session = HostTerminalSession(transport, controller)
        val ts = TermSession(
            group = _sessions.value.firstOrNull { it.host.id == host.id }?.group
                ?: SessionHost(host.displayName, host.group, hostSequence.incrementAndGet()),
            initial = when {
                undecided -> Destination.Undecided
                tmuxIntent is TmuxIntent.Open -> Destination.Remote(tmuxIntent.target.listKey())
                else -> Destination.Shell
            },
            missing = missing, startsCommand = command != null,
            id = id, host = host, controller = controller, session = session, transport = transport,
            jumpHost = jumpHost, network = network,
            scopeKey = scopeKey, sshInsteadOfMosh = fallbackToSsh,
            tmuxIntent = actualIntent, title = title.asStateFlow(),
            refusedTarget = if (refusal != null) (tmuxIntent as? TmuxIntent.Open)?.target else null,
            customTitle = custom, alive = alive.asStateFlow(),
            startedAt = inPlaceOf?.startedAt ?: System.currentTimeMillis(),
            bindTmux = { tmux.bind(it, rememberEpoch) },
            opened = inPlaceOf?.opened ?: openingSequence.incrementAndGet().toULong(), titles = titles,
            customPrefix = prefix, keepAliveEligible = keepAliveEligible, fileBinding = fileBinding(),
        )
        created = ts
        transport.awaitingChoice = { ts.undecided }
        if (inPlaceOf != null) {
            ts.setTitleOverrides(inPlaceOf.customPrefix.value, inPlaceOf.customTitle.value)
            ts.draft.value = inPlaceOf.draft.value
            ts.lastActivityAt = inPlaceOf.lastActivityAt
            ts.lastDirectory = inPlaceOf.directory.value ?: inPlaceOf.lastDirectory
            ts.retainTitle(inPlaceOf, (tmuxIntent as? TmuxIntent.Open)?.target?.name?.takeIf { inPlaceOf.undecided })
            if (inPlaceOf.alive.value) ts.previousCatalog = inPlaceOf.tmuxShown.value.takeIf { it.snapshot?.verified == true }
        }
        val onUp: () -> Unit = {
            ts.takePriorTerminal()?.let { dispose(it, true) }
            ts.dataReadyAtElapsedMs = SystemClock.elapsedRealtime()
            ts.dataReady.value = true
            tmux.ready(ts)
        }
        transport.onEstablished = onUp
        controller.isForegroundVisible = { TerminalAlerts.appVisible && TerminalAlerts.visibleSessionId == ts.id }
        controller.onAlert = { title, body ->
            // A program that reports its state says there when it wants the user.
            if (get(ts.id) === ts && ts.transport.program.value == null && !controller.isForegroundVisible()) {
                ts.attention.value = Attention(listOf(body, title).firstOrNull { !it.isNullOrBlank() })
                if (TerminalAlerts.lacksPermission(appContext)) ts.unheard.value = true
                TerminalAlerts.post(appContext, ts.id, notificationTitle(ts), title, body)
            }
        }
        controller.canUploadAttachments = { attachmentUploads.canUpload(ts) }
        controller.onAttachments = { uris, announced -> attachmentUploads.offer(ts, uris, announced) }
        controller.onActivity = { ts.lastActivityAt = System.currentTimeMillis() }
        // An observation-only connection is handed off separately before its first measurement.
        if (temporaryObserver) return ts
        session.onStart = { MokeSessionService.ensureRunning(appContext) }
        tmux.beforePublish(ts)
        inPlaceOf?.session?.emulator?.size?.let { session.updateSize(it.columns, it.rows, it.width, it.height) }
        if (!staged) publish(ts, inPlaceOf)
        return ts
    }

    private fun publish(ts: TermSession, old: TermSession?, consume: TermSession? = null) {
        ts.published = true
        _sessions.update { list ->
            val kept = list.filterNot { it === consume && it !== old }
            if (old == null) kept + ts else kept.map { if (it === old) ts else it }
        }
        tmux.registered(ts)
        tmux.orderChanged(_sessions.value.map { it.connectionId })
        if (old != null) {
            if (!old.alive.value && old.dataReady.value && !ts.dataReady.value) {
                ts.priorTerminal = old
                old.published = false
                attachmentUploads.forget(old.id)
                TerminalAlerts.cancel(appContext, old.id)
            } else {
                if (!ts.dataReady.value) ts.priorTerminal = old.takePriorTerminal()
                dispose(old, true)
            }
        }
        consume?.takeUnless { it === old }?.let { dispose(it, true) }
        if (ts.keepAliveEligible) MokeSessionService.ensureRunning(appContext)
        val titleChanges = combine(ts.title, ts.customTitle, ts.customPrefix, ts.tmuxShown, ts.alive, ts.directory,
            ts.rowDirectory, ts.transport.program.map { it?.title }.distinctUntilChanged()) { Unit }
            .onEach { if (ts.refreshAutomaticTitle()) refreshDisplayTitles() }
        val reports = ts.transport.program.distinctUntilChangedBy { it?.copy(app = "", title = "") }.onEach { reported(ts, it) }
        sessionJobs[ts.connectionId] = scope.launch { titleChanges.launchIn(this); reports.launchIn(this) }
        refreshDisplayTitles()
        // Measuring the terminal can fail synchronously, even before publication.
        if (!ts.alive.value) restoreTerminal(ts)
    }

    internal fun settle(ts: TermSession, current: TmuxSessionRef? = null, owner: Handoff? = null): Boolean {
        if (get(ts.id) !== ts || !ts.alive.value || !ts.dataReady.value || occupied(ts, owner)) return false
        val binding = ts.tmuxState.value.currentBinding?.session
        if (current != binding) return false
        val choice = current?.let { Destination.Remote(it.listKey()) } ?: Destination.Shell
        if (!ts.destination.compareAndSet(Destination.Undecided, choice)) return false
        if (current == null) ts.transport.control(ScreenCommand.LOGIN) { it.chooseShell() }
        ts.refreshAutomaticTitle(settled = true)
        refreshDisplayTitles()
        scope.launch { for (port in PortForwards.parsePorts(ts.host.forwardPorts).ports) ts.forwards?.start(port) }
        return true
    }

    internal class Handoff(val source: TermSession, val old: TermSession?, val answer: TermSession?) {
        val expected = old?.destination?.value
        // A live row is only a candidate for reuse. A failed observation must not turn
        // that request into a new connection in place of a different running terminal.
        val mayOpen = old == null || old.undecided || !old.alive.value
        var staged: TermSession? = null
        fun valid(manager: SessionManager, requireOld: Boolean = true) =
            manager.get(source.id) === source && !source.tmuxState.value.targetChanged &&
            (!requireOld || old == null || manager.get(old.id) === old && old.destination.value == expected && !old.tmuxState.value.targetChanged) &&
            (answer == null || manager.get(answer.id) === answer && answer.undecided && !answer.tmuxState.value.targetChanged)
    }

    // The hub permits a single opening per source. An observer may lend its list to a different row.
    internal val openings = mutableMapOf<TmuxScope, Handoff>()
    private val claims = mutableSetOf<Pair<String, String>>()

    private fun occupied(row: TermSession?, owner: Handoff? = null) =
        row != null && openings.values.any { it !== owner && (it.old === row || it.answer === row) }

    internal suspend fun choose(source: TermSession, target: TmuxSelection?, name: String?, front: String?,
                                answering: Boolean, takeOver: Boolean): SessionResult<String> = scope.async {
        val rows = sessions.value
        val from = rows.indexOf(source)
        if (from < 0 || source.scopeKey in openings || source.tmuxState.value.targetChanged) return@async SessionResult.Failure()
        if (answering && !source.undecided) return@async SessionResult.Failure()
        val key = target?.session?.listKey()
        val claim = source.host.id to (key ?: "create:$name")
        val landing = landing(rows.map { it.listing(null) }, from.toUInt(), key,
            rows.indexOfFirst { it.id == front }.takeIf { it >= 0 }?.toUInt())
        val old = when (landing) {
            // Taking over detaches the other clients on the server. A local terminal
            // can have gone elsewhere or returned to its own shell in the meantime.
            is Landing.Row -> rows[landing.index.toInt()].takeUnless { takeOver && it.alive.value }
            is Landing.Undecided -> rows[landing.index.toInt()]
            Landing.New -> null
        }
        val answer = source.takeIf { answering }
        if (occupied(old) || occupied(answer) || !claims.add(claim)) return@async SessionResult.Failure()
        val plan = Handoff(source, old, answer)
        openings[source.scopeKey] = plan
        try {
            // Before input is accepted the same pending attempt can be shown again.
            // Once ready, even the first observation may have preceded attachment.
            if (old != null && old.alive.value && !old.dataReady.value && !old.transport.usable &&
                !takeOver && target != null && (old.tmuxIntent as? TmuxIntent.Open)?.target?.sameInstance(target.session) == true) {
                if (answer != null && answer !== old) close(answer)
                return@async SessionResult.Success(old.id)
            }
            val id = when (val result = tmux.submitChoice(source, target, name, takeOver)) {
                is SessionResult.Failure -> return@async result
                is SessionResult.Success -> result.value
            }
            val next = plan.staged
            if (next != null && next.connectionId == id) {
                if (!plan.mayOpen || !plan.valid(this@SessionManager)) return@async SessionResult.Failure()
                publish(next, old, answer)
                plan.staged = null
                SessionResult.Success(next.id)
            } else {
                val found = sessions.value.firstOrNull { it.connectionId == id } ?: return@async SessionResult.Failure()
                // The first candidate can have moved. Reusing a different one leaves it alone.
                if (!plan.valid(this@SessionManager, requireOld = found === old)) return@async SessionResult.Failure()
                val state = found.tmuxState.value
                val binding = state.currentBinding ?: return@async SessionResult.Failure()
                if (!found.alive.value || state.targetChanged || state.snapshot?.verified != true ||
                    target == null || !binding.session.sameInstance(target.session)) return@async SessionResult.Failure()
                if (found.undecided) {
                    if (!settle(found, binding.session, plan)) return@async SessionResult.Failure()
                }
                if (answer != null && answer !== found) close(answer)
                SessionResult.Success(found.id)
            }
        } finally {
            openings.remove(source.scopeKey)
            claims.remove(claim)
            plan.staged?.let { dispose(it, true) }
        }
    }.await()

    /** Tells of a program that wants the user, is done or has failed while nobody looks, until it says something else. */
    private fun reported(ts: TermSession, program: ProgramStatus?) {
        if (get(ts.id) !== ts) return
        if (program != null) ts.attention.value = null
        val news = sessionNews(program, null, null)
        when (news.mark) {
            null, SessionMark.WORKING -> TerminalAlerts.withdraw(appContext, ts.id)
            else -> if (!ts.controller.isForegroundVisible()) {
                if (news.mark == SessionMark.WANTED && TerminalAlerts.lacksPermission(appContext)) ts.unheard.value = true
                TerminalAlerts.post(appContext, ts.id, notificationTitle(ts), program?.title, news.words ?: news.label?.let { appContext.localized(it) })
            }
        }
    }

    private fun telnetTransport(
        host: HostSummary, jumpHost: HostSummary?, network: NetworkSummary?, epoch: Long, suppressLogin: Boolean,
        onRecovery: (NetworkRecovery) -> Unit,
    ): KernelTransport = KernelTelnetTransport(
        host = host, context = appContext, jumpHost = jumpHost, network = network,
        expectedEpoch = epoch, access = connectionAccess, suppressLogin = suppressLogin, onRecovery = onRecovery,
    )

    private fun moshTransport(
        host: HostSummary, jumpHost: HostSummary?, network: NetworkSummary?, epoch: Long, suppressLogin: Boolean,
        onRecovery: (NetworkRecovery) -> Unit, command: String?, observer: String?, autoForward: List<Int>,
        server: HostKeys?,
    ): KernelTransport = KernelMoshTransport(
        host = host, context = appContext, jumpHost = jumpHost, network = network, onRecovery = onRecovery,
        startupCommand = command, observerNonce = observer, suppressLogin = suppressLogin,
        access = connectionAccess, expectedEpoch = epoch, autoForward = autoForward, server = server,
    )

    private fun sshTransport(
        host: HostSummary, jumpHost: HostSummary?, network: NetworkSummary?, epoch: Long, suppressLogin: Boolean,
        onRecovery: (NetworkRecovery) -> Unit, command: String?, observer: String?, observeTmux: Boolean,
        autoForward: List<Int>, server: HostKeys?,
    ): KernelTransport = KernelSshTransport(
        host = host, context = appContext, jumpHost = jumpHost, network = network,
        expectedEpoch = epoch, access = connectionAccess, suppressLogin = suppressLogin, onRecovery = onRecovery, startupCommand = command,
        observerNonce = observer, observeDefaultShell = observeTmux, autoForward = autoForward, server = server,
    )

    internal fun routeMatches(ts: TermSession, saved: StoredRoute): Boolean =
        TmuxLaunchPolicy.matches(ts.scopeKey, saved.route, saved.epoch)

    internal fun keepsSshFallback(ts: TermSession, saved: StoredRoute): Boolean =
        TmuxLaunchPolicy.keepsSshFallback(ts.sshInsteadOfMosh, ts.scopeKey, saved.route, saved.epoch)

    internal fun previewRoute(
        ts: TermSession, route: Route, epoch: Long = networkEpoch((route as? Route.Ok)?.network?.id),
    ): Route.Ok? = (route as? Route.Ok)?.takeIf {
        get(ts.id) === ts && !ts.host.isTelnet && ts.transport !is RefusedTransport &&
            TmuxLaunchPolicy.matches(ts.scopeKey, it, epoch) &&
            sameConnectionTarget(ts.target, EffectiveTarget(it.host.routeSpec(), it.jump?.routeSpec(), it.network?.routeSpec()))
    }

    internal suspend fun storedRouteOf(hostId: String, wait: Boolean = false): StoredRoute =
        (appContext as MokeApplication).kernelStores.routeOf(hostId, wait)

    suspend fun nextTmuxChoice(hostId: String): Long = tmux.issue(hostId)

    internal fun bindEpochs(root: OperationId?) = synchronized(networkEpochs) {
        epochRoot = root
        networkEpochs.clear()
    }

    internal fun fileBinding(): OperationId? = synchronized(networkEpochs) { epochRoot }

    fun networkEpoch(id: String?): Long = synchronized(networkEpochs) { networkEpochs[id] ?: 0L }

    internal fun applyNetworkEpoch(
        root: OperationId, id: String, epoch: Long,
        invalidate: (OperationId, String, Long) -> Unit = tmux::invalidateNetwork,
    ): Boolean {
        synchronized(networkEpochs) {
            if (root != epochRoot) return false
            if (epoch <= (networkEpochs[id] ?: 0L)) return true
            networkEpochs[id] = epoch
        }
        invalidate(root, id, epoch)
        return true
    }

    suspend fun invalidateTmuxNetwork(id: String): Boolean = withContext(NonCancellable) {
        val stores = (appContext as MokeApplication).kernelStores
        stores.submit(StoreEdit.EpochAdvance(id)).epoch != null
    }

    private fun refreshDisplayTitles() = titles.publish(_sessions.value)

    // The terminal can change its title and ring in the same frame, before the flow collector runs.
    private fun notificationTitle(ts: TermSession): String {
        if (ts.refreshAutomaticTitle()) refreshDisplayTitles()
        return ts.displayTitle.value
    }

    fun get(id: String): TermSession? = _sessions.value.firstOrNull { it.id == id }

    fun reorder(orderedIds: List<String>) {
        _sessions.update { list ->
            commitListOrder(ReorderList.SESSIONS, list.map { it.id }, orderedIds).map { list[it.toInt()] }
        }
        tmux.orderChanged(_sessions.value.map { it.connectionId })
    }

    /** The user is looking at session [id]: neither its row nor a notification asks for them any more. */
    fun seen(id: String) {
        get(id)?.attention?.value = null
        TerminalAlerts.cancel(appContext, id)
    }

    /** Cancel only the login still shown for this attempt. Return true
     * when the old, disconnected session was put back in its list slot. */
    internal fun cancelLogin(attempt: TermSession): Boolean {
        if (get(attempt.id) !== attempt || !attempt.transport.asking.value || attempt.dataReady.value) return false
        if (restoreTerminal(attempt, cancelled = true)) return true
        close(attempt)
        return false
    }

    /** Keep the original session and its trackers until a replacement really connects. */
    private fun restoreTerminal(attempt: TermSession, cancelled: Boolean = false): Boolean {
        if (get(attempt.id) !== attempt) return false
        val prior = attempt.takePriorTerminal() ?: return false
        prior.draft.value = attempt.draft.value
        prior.setTitleOverrides(attempt.customPrefix.value, attempt.customTitle.value)
        prior.recovery.value = attempt.recovery.value.takeUnless { cancelled }
        prior.loginNetwork.value = attempt.loginNetwork.value.takeUnless { cancelled }
        prior.reconnectNotice.value = when {
            cancelled -> appContext.localized(R.string.session_reconnect_cancelled)
            attempt.controller.engineFailed.value -> appContext.localized(R.string.terminal_engine_error)
            else -> attempt.transport.failureReason ?: appContext.localized(R.string.session_connect_failed)
        }
        prior.published = true
        _sessions.update { list -> list.map { if (it === attempt) prior else it } }
        dispose(attempt, true)
        tmux.orderChanged(_sessions.value.map { it.connectionId })
        refreshDisplayTitles()
        return true
    }

    fun close(id: String) {
        val session = get(id) ?: return
        dispose(session, notifyBackend = true)
    }

    /** A delayed user confirmation must not follow a row across a reconnect. */
    fun close(session: TermSession) {
        if (get(session.id) === session) dispose(session, notifyBackend = true)
    }

    internal fun dispose(session: TermSession, notifyBackend: Boolean = false) {
        if (!session.markUserClosed()) return
        session.takePriorTerminal()?.let { dispose(it, true) }
        val id = session.id
        session.endMetadata()
        if (notifyBackend) tmux.close(session)
        sessionJobs.remove(session.connectionId)?.cancel()
        session.forwards?.let { scope.launch(Dispatchers.IO) { it.stopAll() } }
        session.controller.onAlert = null
        session.controller.isForegroundVisible = { false }
        session.controller.onAttachments = null
        if (session.published) {
            attachmentUploads.forget(id)
            TerminalAlerts.cancel(appContext, id)
        }
        runCatching { session.session.dispose() }
        if (get(id) === session) {
            _sessions.update { list -> list.filterNot { it === session } }
            tmux.orderChanged(_sessions.value.map { it.connectionId })
            refreshDisplayTitles()
        }
    }
}
