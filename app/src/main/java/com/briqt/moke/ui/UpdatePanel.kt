package com.briqt.moke.ui

import com.briqt.moke.move.openOtherApp
import android.content.Context
import android.content.Intent
import androidx.core.net.toUri
import android.os.Build
import android.provider.Settings
import android.text.format.Formatter
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.SubcomposeLayout
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.briqt.moke.R
import com.briqt.moke.core.uniffi.ReleaseContents
import com.briqt.moke.core.uniffi.ReleaseNotes
import com.briqt.moke.update.UpdateChecker
import com.briqt.moke.update.UpdateInstaller
import com.briqt.moke.update.UpdateRelease
import com.briqt.moke.update.WorkInUse
import java.text.NumberFormat
import kotlinx.coroutines.launch

/**
 * Notices the app coming back to the front, then starts the system installer if there is something for it. In
 * that order, so that one which was just started is not taken for one the user has come back from.
 */
@Composable
internal fun AtTheFront(installer: UpdateInstaller, state: UpdateInstaller.State, panelOpen: Boolean) {
    val context = LocalContext.current
    val lifecycle = LocalLifecycleOwner.current
    var resumed by remember { mutableStateOf(false) }

    DisposableEffect(lifecycle, installer) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_RESUME) installer.onForeground()
            resumed = lifecycle.lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)
        }
        lifecycle.lifecycle.addObserver(observer)
        onDispose { lifecycle.lifecycle.removeObserver(observer) }
    }
    val confirm = (state as? UpdateInstaller.State.Installing)?.confirmIntent
    LaunchedEffect(confirm, resumed, panelOpen) {
        if (confirm == null || !resumed) return@LaunchedEffect
        if (!panelOpen) return@LaunchedEffect installer.declined()
        installer.consumeConfirmIntent(confirm)
        runCatching { context.startActivity(confirm) }.onFailure { installer.declined() }
    }
}

/**
 * The panel of an update, and what has to happen at the front whether it is open or not: the system installer
 * is started from here, and coming back from system settings is noticed.
 */
@Composable
internal fun AppUpdate(installer: UpdateInstaller, work: () -> WorkInUse) {
    val state by installer.state.collectAsState()
    val release by installer.panel.collectAsState()

    AtTheFront(installer, state, panelOpen = release != null)
    release?.let { update ->
        val language = LocalConfiguration.current.locales[0]?.toLanguageTag().orEmpty()
        var contents by remember(update.tag) { mutableStateOf<ReleaseContents?>(null) }
        var notes by remember(update.tag) { mutableStateOf<ReleaseNotes?>(null) }
        var loading by remember(update.tag) { mutableStateOf(true) }
        LaunchedEffect(update.tag, language) {
            contents = UpdateChecker.contents(update.tag)
            notes = UpdateChecker.notes(update.tag, contents, language)
            loading = false
        }
        UpdateSheet(installer, update, state, work, contents, notes, loading)
    }
}

/** What the version row of About says about an update that is on its way while its panel is closed. */
@Composable
internal fun updateStep(installer: UpdateInstaller): (String) -> String? {
    // Read here, whatever the release is by now: a row that never read the state would not be drawn again.
    val now = installer.state.collectAsState().value
    val install = stringResource(R.string.update_install)
    return { tag ->
        if (installer.release?.tag != tag) null else when (now) {
            is UpdateInstaller.State.Downloading -> now.totalBytes.takeIf { it > 0 }
                ?.let { NumberFormat.getPercentInstance().format(now.downloadedBytes.toDouble() / it) }
            is UpdateInstaller.State.Ready -> install
            else -> null
        }
    }
}

/** The panel as [state] and what could be read of the release make it. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun UpdateSheet(
    installer: UpdateInstaller,
    release: UpdateRelease,
    state: UpdateInstaller.State,
    work: () -> WorkInUse,
    contents: ReleaseContents?,
    notes: ReleaseNotes?,
    loading: Boolean,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val current = remember {
        runCatching { context.packageManager.getPackageInfo(context.packageName, 0).versionName }.getOrNull().orEmpty()
    }
    val inBrowser = { openWebUrl(context, release.pageUrl) }
    var changelog by rememberSaveable(release.tag) { mutableStateOf(false) }
    val body: @Composable ColumnScope.(String?) -> Unit = { notice ->
        Notes(notes, loading, notice, changelog, { changelog = !changelog }, inBrowser)
    }
    val noPackage = contents != null && contents.packageBytes == null
    val size = contents?.packageBytes?.takeIf { it > 0 }?.let { Formatter.formatShortFileSize(context, it) }
    val versions = listOfNotNull("$current → ${release.version}", size).joinToString(" · ")

    if (state == UpdateInstaller.State.NeedsPermission) {
        MokeDialog(
            onDismissRequest = installer::closePanel,
            title = { Text(stringResource(R.string.update_permission_title)) },
            text = {
                val restarts = Build.VERSION.SDK_INT == Build.VERSION_CODES.R && work().any
                Text(
                    stringResource(R.string.update_permission_text) +
                        if (restarts) "\n\n" + stringResource(R.string.update_permission_restart) else "",
                )
            },
            confirmButton = {
                TextButton(onClick = {
                    scope.launch {
                        installer.markOpeningPermissionSettings()
                        openInstallSettings(context)
                    }
                }) { Text(stringResource(R.string.update_open_settings), color = MaterialTheme.colorScheme.onSurface) }
            },
            dismissButton = {
                TextButton(onClick = {
                    installer.closePanel()
                    inBrowser()
                }) { Text(stringResource(R.string.update_browser)) }
                TextButton(onClick = installer::closePanel) { Text(stringResource(R.string.action_cancel)) }
            },
        )
        return
    }

    MokeSheet(onDismissRequest = installer::closePanel) {
        val reading = state == UpdateInstaller.State.Idle || state is UpdateInstaller.State.Ready
        Column(
            Modifier.heightIn(max = LocalWindowInfo.current.containerDpSize.height * 0.85f)
                .then(if (reading) Modifier else Modifier.verticalScroll(rememberScrollState()))
                .navigationBarsPadding()
                .padding(start = 20.dp, end = 20.dp, bottom = 16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            val title = when (state) {
                UpdateInstaller.State.Installed -> R.string.update_other_installed_title
                is UpdateInstaller.State.Downloading -> R.string.update_downloading_title
                is UpdateInstaller.State.Failed ->
                    if (state.installing) R.string.update_install_failed_title else R.string.update_download_failed_title
                else -> R.string.new_version
            }
            val detail = when (state) {
                is UpdateInstaller.State.Downloading -> downloaded(context, state)
                UpdateInstaller.State.Installed -> release.version
                else -> versions
            }
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(stringResource(title, release.version), style = MaterialTheme.typography.titleMedium, modifier = Modifier.semantics { heading() })
                Text(detail, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            when (state) {
                UpdateInstaller.State.NeedsPermission -> Unit
                UpdateInstaller.State.Idle -> {
                    body(if (noPackage) stringResource(R.string.update_no_package) else null)
                    if (noPackage) PanelButton(R.string.update_browser, inBrowser)
                    else DownloadActions(R.string.update_download_install, { installer.start(release) }, inBrowser)
                }
                is UpdateInstaller.State.Downloading -> {
                    MokeProgressBar(fraction = progressFraction(state.downloadedBytes, state.totalBytes))
                    Note(R.string.update_background_note)
                    ActionPair(10.dp) {
                        PanelButton(R.string.action_cancel, installer::cancel, tonal = true)
                        PanelButton(R.string.update_hide, installer::closePanel)
                    }
                    PanelButton(R.string.update_browser, inBrowser, tonal = true)
                }
                UpdateInstaller.State.Verifying -> {
                    MokeProgressBar()
                    Note(R.string.update_verifying)
                }
                is UpdateInstaller.State.Ready -> {
                    body(if (state.replacesThisApp) interruption(work()) else null)
                    PanelButton(R.string.update_install, installer::install)
                }
                is UpdateInstaller.State.Installing -> {
                    Note(R.string.update_confirming)
                    Quiet(R.string.action_cancel, installer::declined)
                }
                UpdateInstaller.State.Installed -> {
                    Note(R.string.update_other_installed_text)
                    PanelButton(R.string.update_open_other, { context.openOtherApp() })
                    Quiet(R.string.action_close, installer::closePanel)
                }
                is UpdateInstaller.State.Failed -> {
                    val why = failureText(state)
                    val kept = if (state.reason.keepsDownload) "\n" + stringResource(R.string.update_kept) else ""
                    InfoNote(why + kept, error = true)
                    if (state.reason == UpdateInstaller.Failure.MISSING || noPackage) {
                        PanelButton(R.string.update_browser, inBrowser)
                    } else {
                        DownloadActions(R.string.action_retry, { installer.start(release) }, inBrowser)
                        Quiet(R.string.action_close, installer::closePanel)
                    }
                }
            }
        }
    }
}

/** Said before installing: it ends the process, and with it what is in use. */
@Composable
private fun interruption(work: WorkInUse): String? = when {
    work.sessions > 0 -> pluralStringResource(R.plurals.update_interrupts_sessions, work.sessions, work.sessions)
    work.any -> stringResource(R.string.update_interrupts_transfers)
    else -> null
}

private const val CHANGELOG = "changelog"

/** The summary, then the whole changelog once it is opened. All of it scrolls, the buttons below stay. */
@Composable
private fun ColumnScope.Notes(
    notes: ReleaseNotes?, loading: Boolean, notice: String?, changelog: Boolean, onChangelog: () -> Unit, onPage: () -> Unit,
) {
    val scroll = rememberLazyListState()
    val list: @Composable (String?) -> Unit = { inlineNotice ->
        LazyColumn(Modifier.fillMaxWidth(), state = scroll, verticalArrangement = Arrangement.spacedBy(6.dp)) {
            if (inlineNotice != null) item { InfoNote(inlineNotice) }
            if (notes != null) releaseItems(notes, changelog, onChangelog)
            // Moved so that its text lines up with the heading.
            else if (!loading) item { RowsNote(stringResource(R.string.update_notes), Modifier.offset(x = -RowPad), onPage) }
        }
    }
    LaunchedEffect(changelog) {
        if (!changelog) return@LaunchedEffect
        withFrameNanos {}
        // Opened from the lower edge, the changes would only show up below it.
        val row = scroll.layoutInfo.visibleItemsInfo.find { it.key == CHANGELOG } ?: return@LaunchedEffect
        if (row.offset + 2 * row.size > scroll.layoutInfo.viewportEndOffset) scroll.animateScrollToItem(row.index)
    }
    Box(Modifier.weight(1f, fill = false).fillMaxWidth()) {
        if (notice == null) list(null) else NotesWithNotice(notice, list)
        // Draw in the existing gap so the divider never changes the scroll range.
        if (scroll.canScrollForward) {
            HorizontalDivider(Modifier.align(Alignment.BottomCenter).offset(y = 6.dp).testTag("update_notes_divider"))
        }
    }
}

@Composable
private fun NotesWithNotice(notice: String, list: @Composable (String?) -> Unit) {
    val line = MaterialTheme.typography.bodyMedium.lineHeight
    SubcomposeLayout(Modifier.fillMaxWidth()) { constraints ->
        // Keep the warning next to the action unless it would leave less than two lines to read.
        val natural = Constraints.fixedWidth(constraints.maxWidth)
        val warning = subcompose("notice") { InfoNote(notice) }.single().measure(natural)
        val gap = 12.dp.roundToPx()
        val pinned = warning.height + gap + 2 * line.roundToPx() <= constraints.maxHeight
        val below = if (pinned) warning.height + gap else 0
        val notes = subcompose("notes") { list(if (pinned) null else notice) }
            .single().measure(natural.copy(maxHeight = constraints.maxHeight - below))
        val height = notes.height + if (pinned && notes.height == 0) warning.height else below
        layout(constraints.maxWidth, height) {
            notes.placeRelative(0, 0)
            if (pinned) warning.placeRelative(0, height - warning.height)
        }
    }
}

private fun LazyListScope.releaseItems(notes: ReleaseNotes, open: Boolean, onOpen: () -> Unit) {
    items(notes.summary) { NoteItem(it, highlight = true) }
    if (notes.changes.isEmpty()) return
    item(CHANGELOG) {
        HorizontalDivider(Modifier.padding(top = 6.dp))
        ExpandRow(stringResource(R.string.about_changelog), open, inset = 0.dp, onClick = onOpen)
    }
    if (open) notes.changes.forEachIndexed { index, group ->
        item {
            Text(
                group.title,
                modifier = Modifier.padding(top = if (index == 0) 0.dp else 8.dp).semantics { heading() },
                style = MaterialTheme.typography.titleSmall,
            )
        }
        items(group.items) { NoteItem(it, highlight = false) }
    }
}

@Composable
private fun NoteItem(text: String, highlight: Boolean) {
    val color = if (highlight) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.onSurfaceVariant
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Text("•", style = MaterialTheme.typography.bodyMedium, color = color)
        Text(text, style = MaterialTheme.typography.bodyMedium, color = color)
    }
}

@Composable
private fun Note(text: Int) =
    Text(stringResource(text), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)

@Composable
private fun PanelButton(label: Int, onClick: () -> Unit, modifier: Modifier = Modifier, tonal: Boolean = false) {
    MokeButton(onClick = onClick, tonal = tonal, modifier = modifier.fillMaxWidth().heightIn(min = 44.dp)) {
        Text(stringResource(label), textAlign = TextAlign.Center)
    }
}

/** The longer label sets the height of both buttons when text wraps. */
@Composable
private fun DownloadActions(primary: Int, start: () -> Unit, inBrowser: () -> Unit) {
    Column(Modifier.fillMaxWidth().height(IntrinsicSize.Min), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        PanelButton(primary, start, Modifier.weight(1f))
        PanelButton(R.string.update_browser, inBrowser, Modifier.weight(1f), tonal = true)
    }
}

@Composable
private fun Quiet(label: Int, onClick: () -> Unit) {
    Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally) {
        TextButton(onClick = onClick) { Text(stringResource(label), color = MaterialTheme.colorScheme.onSurface) }
    }
}

@Composable
internal fun downloaded(context: Context, state: UpdateInstaller.State.Downloading): String {
    val done = Formatter.formatShortFileSize(context, state.downloadedBytes)
    if (state.totalBytes <= 0) return stringResource(R.string.update_downloaded_unknown, done)
    val total = Formatter.formatShortFileSize(context, state.totalBytes)
    return stringResource(R.string.update_downloaded, done, total, (state.downloadedBytes * 100 / state.totalBytes).toInt())
}

/** Failures after which what was downloaded stays for the next try. */
private val UpdateInstaller.Failure.keepsDownload: Boolean
    get() = this == UpdateInstaller.Failure.NETWORK || this == UpdateInstaller.Failure.TIMEOUT

@Composable
internal fun failureText(state: UpdateInstaller.State.Failed): String = when (state.reason) {
    UpdateInstaller.Failure.NETWORK -> stringResource(R.string.sync_err_network)
    UpdateInstaller.Failure.TIMEOUT -> stringResource(R.string.update_timeout)
    UpdateInstaller.Failure.CERTIFICATE -> stringResource(R.string.sync_err_certificate)
    UpdateInstaller.Failure.HTTP ->
        if (state.code > 0) stringResource(R.string.sync_err_server, state.code) else stringResource(R.string.update_err_server)
    UpdateInstaller.Failure.MISSING -> stringResource(R.string.update_err_missing)
    UpdateInstaller.Failure.VERIFY -> stringResource(R.string.update_err_verify)
    UpdateInstaller.Failure.NO_SPACE -> stringResource(R.string.update_err_space)
    UpdateInstaller.Failure.OTHER -> stringResource(R.string.error_unexpected)
}

internal fun openInstallSettings(context: Context) {
    val own = Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, "package:${context.packageName}".toUri())
    runCatching { context.startActivity(own) }
        .onFailure { runCatching { context.startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES)) } }
}
