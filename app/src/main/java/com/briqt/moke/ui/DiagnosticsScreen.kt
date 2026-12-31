package com.briqt.moke.ui

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.widget.Toast
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.briqt.moke.R
import com.briqt.moke.diag.CrashKind
import com.briqt.moke.diag.CrashReport
import com.briqt.moke.ui.theme.MokeDimens
import com.briqt.moke.ui.theme.MokeIcons
import com.briqt.moke.ui.theme.MokeMono

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun DiagnosticsScreen(
    reports: List<CrashReport>,
    initialReportId: String? = null,
    onRefresh: () -> Unit,
    onClearAll: () -> Unit,
    onBack: () -> Unit,
) {
    val context = LocalContext.current
    var selectedId by remember(initialReportId) { mutableStateOf(initialReportId) }
    var directEntry by remember(initialReportId) { mutableStateOf(initialReportId != null) }
    var confirmClear by remember { mutableStateOf(false) }

    LaunchedEffect(Unit) { onRefresh() }

    val selected = reports.firstOrNull { it.reportId == selectedId }
    LaunchedEffect(selected?.reportId) {
        if (selected == null && directEntry) {
            directEntry = false
        }
    }
    BackHandler(enabled = selected != null && !directEntry) {
        selectedId = null
    }
    val handleBack = {
        if (selected != null && !directEntry) {
            selectedId = null
        } else {
            onBack()
        }
    }

    Scaffold(
        topBar = {
            TopAppBar(
                title = { TopBarTitle(stringResource(if (selected == null) R.string.diag_title else R.string.diag_detail_title)) },
                navigationIcon = {
                    IconButton(onClick = handleBack) {
                        Icon(
                            MokeIcons.ArrowBack,
                            contentDescription = stringResource(R.string.action_back),
                        )
                    }
                },
                actions = {
                    if (selected == null && reports.isNotEmpty()) {
                        IconButton(onClick = { confirmClear = true }) {
                            Icon(
                                MokeIcons.Delete,
                                contentDescription = stringResource(R.string.diag_clear_all),
                            )
                        }
                    }
                },
                expandedHeight = MokeDimens.topBarHeight,
                colors = mokeTopBarColors(),
            )
        },
    ) { padding ->
        CenteredScrollColumn(
            contentPadding = padding,
            verticalArrangement = if (selected != null) Arrangement.spacedBy(12.dp) else Arrangement.Top,
        ) {
            if (selected != null) {
                val prettyJson = remember(selected.reportId, selected.timestampMs) {
                    selected.toJson(pretty = true)
                }
                Text(
                    stringResource(R.string.diag_privacy_note),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(horizontal = RowPad),
                )

                FlowRow(
                    itemVerticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    modifier = Modifier.padding(horizontal = RowPad),
                ) {
                    MokeBadge(
                        text = crashKindLabel(selected.kind),
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Text(
                        selected.createdAt,
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }

                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 6.dp),
                ) {
                    val share = if (largeText()) Modifier.fillMaxWidth() else Modifier.weight(1f)
                    MokeButton(tonal = true, onClick = {
                            try {
                                val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
                                cm.setPrimaryClip(ClipData.newPlainText("moke-crash-report", prettyJson))
                                Toast.makeText(context, R.string.diag_copied, Toast.LENGTH_SHORT).show()
                            } catch (_: Throwable) {
                            }
                        },
                        modifier = share,
                    ) {
                        Icon(MokeIcons.ContentCopy, contentDescription = null, modifier = Modifier.size(ButtonDefaults.IconSize))
                        Spacer(Modifier.width(ButtonDefaults.IconSpacing))
                        Text(stringResource(R.string.diag_copy), maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                    MokeButton(tonal = true, onClick = {
                            try {
                                val url = selected.toGitHubIssueUrl()
                                context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
                            } catch (_: Throwable) {
                            }
                        },
                        modifier = share,
                    ) {
                        Icon(MokeIcons.OpenInNew, contentDescription = null, modifier = Modifier.size(ButtonDefaults.IconSize))
                        Spacer(Modifier.width(ButtonDefaults.IconSpacing))
                        Text(stringResource(R.string.diag_github_issue), maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                }

                Surface(
                    shape = RoundedCornerShape(16.dp),
                    color = MaterialTheme.colorScheme.surface,
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 6.dp),
                ) {
                    SelectionContainer {
                        Text(
                            text = prettyJson,
                            style = MaterialTheme.typography.bodySmall.copy(fontFamily = MokeMono),
                            color = MaterialTheme.colorScheme.onSurface,
                            modifier = Modifier
                                .horizontalScroll(rememberScrollState())
                                .padding(horizontal = 16.dp, vertical = 14.dp),
                        )
                    }
                }
            } else if (reports.isEmpty()) {
                Column(
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                    modifier = Modifier.fillMaxWidth().padding(horizontal = RowPad, vertical = 12.dp),
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        RowGlyph(MokeIcons.BugReport)
                        Text(
                            stringResource(R.string.diag_empty_title),
                            style = MaterialTheme.typography.titleMedium,
                            fontWeight = FontWeight.Medium,
                        )
                    }
                    Text(
                        stringResource(R.string.diag_empty_body),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            } else {
                SettingsGroup {
                    reports.forEach { report ->
                        ListRow(
                            mark = { RowGlyph(MokeIcons.BugReport) },
                            title = crashKindLabel(report.kind),
                            subtitle = "${report.createdAt} · ${report.appVersion}",
                            onClick = { selectedId = report.reportId },
                        )
                    }
                }
                RowsNote(
                    stringResource(R.string.diag_privacy_note),
                    Modifier.padding(top = 8.dp),
                )
            }
        }
    }

    if (confirmClear) {
        MokeDialog(
            onDismissRequest = { confirmClear = false },
            title = { Text(stringResource(R.string.diag_clear_confirm_title)) },
            text = { Text(stringResource(R.string.diag_clear_confirm_body)) },
            confirmButton = {
                TextButton(
                    onClick = {
                        confirmClear = false
                        selectedId = null
                        onClearAll()
                    },
                    colors = ButtonDefaults.textButtonColors(contentColor = MaterialTheme.colorScheme.error),
                ) {
                    Text(stringResource(R.string.diag_clear_all))
                }
            },
            dismissButton = {
                TextButton(onClick = { confirmClear = false }) {
                    Text(stringResource(R.string.action_cancel))
                }
            },
        )
    }
}

@Composable
private fun crashKindLabel(kind: CrashKind): String = when (kind) {
    CrashKind.UNCAUGHT -> stringResource(R.string.diag_kind_uncaught)
    CrashKind.OOM -> stringResource(R.string.diag_kind_oom)
    CrashKind.NATIVE_CRASH -> stringResource(R.string.diag_kind_native)
    CrashKind.ANR -> stringResource(R.string.diag_kind_anr)
    CrashKind.LMK -> stringResource(R.string.diag_kind_lmk)
}
