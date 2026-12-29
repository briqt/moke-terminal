package com.briqt.moke.ui

import android.content.Intent
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import com.briqt.moke.R
import com.briqt.moke.sync.BACKUP_MIME
import com.briqt.moke.sync.BackupDocument
import com.briqt.moke.sync.BackupShares
import com.briqt.moke.sync.EncryptedBackup
import com.briqt.moke.sync.SaveBackup
import com.briqt.moke.sync.SyncError
import com.briqt.moke.sync.SyncOutcome
import com.briqt.moke.sync.saveBackup
import com.briqt.moke.ui.theme.MokeIcons
import java.util.UUID
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Only the encrypted snapshot survives a configuration change, in memory for this visit. */
internal class BackupPick(val visit: Any?, val file: EncryptedBackup) {
    val token = UUID.randomUUID().toString()
    var launched = false
}

@Composable
internal fun FileBackups(
    configured: Boolean,
    canReuse: Boolean,
    enabled: Boolean,
    pending: MutableStateFlow<BackupPick?>,
    onExport: suspend (String?) -> SyncOutcome<EncryptedBackup>,
    onOpen: suspend (BackupDocument) -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var prompt by remember { mutableStateOf(false) }
    var retryPassword by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    val nav = LocalNavigator.current
    val visit = nav?.visit
    val active by pending.collectAsState()
    var saved by remember { mutableStateOf<EncryptedBackup?>(null) }
    var error by remember { mutableStateOf<Int?>(null) }
    var failure by remember { mutableStateOf<SyncError?>(null) }

    val open = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) scope.launch { onOpen(BackupDocument(uri)) }
    }
    DisposableEffect(visit) {
        onDispose {
            val current = pending.value
            if (current != null && current.visit === visit && nav?.visit !== visit) pending.compareAndSet(current, null)
        }
    }
    // A new registry key per request prevents a late URI from taking another export.
    val request = active
    if (request != null) key(request.token) {
        val save = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument(BACKUP_MIME)) { uri ->
            if (!pending.compareAndSet(request, null) || uri == null || nav?.visit !== request.visit) {
                return@rememberLauncherForActivityResult
            }
            busy = true
            scope.launch {
                when (saveBackup(context, uri, request.file)) {
                    SaveBackup.SAVED -> saved = request.file
                    SaveBackup.FULL -> error = R.string.update_err_space
                    SaveBackup.FAILED -> error = R.string.sync_file_save_error
                }
                busy = false
            }
        }
        LaunchedEffect(request) {
            if (nav?.visit !== request.visit) {
                pending.compareAndSet(request, null)
            } else if (!request.launched && pending.value === request) {
                try {
                    request.launched = true
                    save.launch(request.file.name)
                } catch (_: RuntimeException) {
                    if (pending.compareAndSet(request, null)) error = R.string.attach_picker_failed
                }
            }
        }
    }
    fun export(password: String?) {
        if (busy || pending.value != null || !enabled) return
        prompt = false
        saved = null
        error = null
        failure = null
        busy = true
        scope.launch {
            when (val result = onExport(password)) {
                is SyncOutcome.Ok -> if (nav?.visit === visit) {
                    pending.compareAndSet(null, BackupPick(visit, result.value))
                }
                is SyncOutcome.Failed -> when {
                    password == null && (result.error == SyncError.NotConfigured || result.error == SyncError.LocalUnreadable) -> {
                        retryPassword = true
                        prompt = true
                    }
                    result.error == SyncError.Storage -> error = R.string.sync_file_save_error
                    else -> failure = result.error
                }
            }
            busy = false
        }
    }
    val available = enabled && !busy && request == null
    SectionHeader(stringResource(R.string.sync_files))
    SettingsGroup {
        BackupActionRow(
            mark = { RowGlyph(MokeIcons.Download) },
            title = stringResource(R.string.sync_file_export),
            subtitle = if (configured) null else stringResource(R.string.sync_file_export_hint),
            enabled = available,
            onClick = { retryPassword = false; prompt = true },
        )
        BackupActionRow(
            mark = { RowGlyph(MokeIcons.FolderOpen) },
            title = stringResource(R.string.sync_file_restore),
            subtitle = if (configured) null else stringResource(R.string.sync_file_restore_hint),
            enabled = available,
            onClick = {
                error = null
                failure = null
                try {
                    open.launch(arrayOf("*/*"))
                } catch (_: Exception) {
                    error = R.string.attach_picker_failed
                }
            },
        )
    }
    val margin = Modifier.padding(horizontal = RowPad, vertical = 6.dp)
    if (busy) CircularProgressIndicator(modifier = margin)
    error?.let { InfoNote(stringResource(it), margin, error = true) }
    failure?.let { InfoNote(syncErrorText(it), margin, error = true) }
    saved?.let { backup ->
        Row(modifier = Modifier.padding(horizontal = RowPad), verticalAlignment = Alignment.CenterVertically) {
            Text(stringResource(R.string.sync_file_saved), Modifier.weight(1f))
            TextButton(enabled = available, onClick = {
                busy = true
                error = null
                scope.launch {
                    try {
                        val send = withContext(Dispatchers.IO) { BackupShares.send(context, backup) }
                        context.startActivity(Intent.createChooser(send, null))
                    } catch (e: CancellationException) {
                        throw e
                    } catch (_: Exception) {
                        error = R.string.sync_file_share_error
                    } finally {
                        busy = false
                    }
                }
            }) { Text(stringResource(R.string.about_share)) }
        }
    }
    if (prompt) ExportPassword(canReuse && !retryPassword, onDismiss = { prompt = false }, onSubmit = ::export)
}

@Composable
private fun ExportPassword(canReuse: Boolean, onDismiss: () -> Unit, onSubmit: (String?) -> Unit) {
    var current by remember(canReuse) { mutableStateOf(canReuse) }
    var password by remember { mutableStateOf("") }
    var confirm by remember { mutableStateOf("") }
    var shown by remember { mutableStateOf(false) }
    var submitted by remember { mutableStateOf(false) }
    val short = !current && password.codePointCount(0, password.length) < 8
    val mismatch = !current && !short && password != confirm
    MokeDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.sync_file_export)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(stringResource(R.string.sync_file_excluded))
                if (canReuse) MokeSegmentedChoices(
                    listOf(stringResource(R.string.sync_file_reuse), stringResource(R.string.sync_file_other)),
                    selectedIndex = if (current) 0 else 1,
                    onSelect = { current = it == 0; submitted = false },
                )
                if (current) Text(stringResource(R.string.sync_file_reuse_hint))
                else {
                    val visual = if (shown) VisualTransformation.None else PasswordVisualTransformation()
                    FormTextField(password, { password = it }, stringResource(R.string.sync_password),
                        error = if (short) stringResource(R.string.sync_password_short) else null, submitted = submitted,
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                        visualTransformation = visual, trailingIcon = { RevealToggle(shown) { shown = !shown } },
                        modifier = Modifier.fillMaxWidth())
                    FormTextField(confirm, { confirm = it }, stringResource(R.string.sync_password_confirm),
                        error = if (mismatch) stringResource(R.string.sync_password_mismatch) else null, submitted = submitted,
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                        visualTransformation = visual, modifier = Modifier.fillMaxWidth())
                    Text(stringResource(R.string.sync_file_password_hint))
                }
            }
        },
        confirmButton = {
            TextButton(onClick = {
                submitted = true
                if (!short && !mismatch) onSubmit(if (current) null else password)
            }) { Text(stringResource(R.string.sync_file_encrypt)) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.action_cancel)) } },
    )
}
