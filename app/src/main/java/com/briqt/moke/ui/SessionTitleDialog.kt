package com.briqt.moke.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import com.briqt.moke.R
import com.briqt.moke.terminal.SessionTitlePolicy
import com.briqt.moke.terminal.TermSession

/** Shared title editor. Automatic updates never enter the draft or change the input selection. */
@Composable
internal fun SessionTitleDialog(session: TermSession, onDismiss: () -> Unit) {
    val input by session.automaticRow.collectAsState()
    val names by session.titles.names.collectAsState()
    var draft by remember(session) {
        mutableStateOf(SessionTitleDraft(session.customPrefix.value.orEmpty(), session.customTitle.value.orEmpty()))
    }
    val automatic = remember(input) { SessionTitlePolicy.row(input) }
    val preview = remember(session, names, input, draft) {
        session.titles.preview(names, session.opened, draft.preview(input))
    }
    val parent = LocalView.current
    val keepKeyboard = remember { parent.rootWindowInsets?.isVisible(android.view.WindowInsets.Type.ime()) == true }
    var finishInput by remember { mutableStateOf<() -> Unit>({}) }
    val dismiss = { finishInput(); onDismiss() }
    MokeDialog(
        onDismissRequest = dismiss,
        title = { Text(stringResource(R.string.session_set_title)) },
        text = {
            val focus = remember { FocusRequester() }
            val focusManager = LocalFocusManager.current
            val view = LocalView.current
            // The dialog owns a separate window. Hide its keyboard before that window goes
            // away, unless the terminal underneath was already using it.
            LaunchedEffect(view, focusManager) {
                finishInput = {
                    if (!keepKeyboard) {
                        view.windowInsetsController?.hide(android.view.WindowInsets.Type.ime())
                        focusManager.clearFocus()
                    }
                }
                focus.requestFocus()
            }
            Column(
                Modifier.fillMaxWidth().verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                SessionTitleField(
                    value = draft.prefix,
                    onValueChange = { draft = draft.copy(prefix = it) },
                    label = stringResource(R.string.session_title_prefix),
                    automaticValue = automatic.automaticPrefix.ifBlank { stringResource(R.string.session_title_no_prefix) },
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Next),
                )
                SessionTitleField(
                    value = draft.title,
                    onValueChange = { draft = draft.copy(title = it) },
                    label = stringResource(R.string.session_title_hint),
                    automaticValue = automatic.automaticTitle.ifBlank { stringResource(R.string.fallback_none) },
                    modifier = Modifier.focusRequester(focus),
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                    keyboardActions = KeyboardActions(onDone = { focusManager.clearFocus() }),
                )
                Text(
                    stringResource(R.string.session_title_preview, preview),
                    style = MaterialTheme.typography.bodyMedium,
                )
                Text(
                    stringResource(R.string.session_title_fields_hint),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        },
        confirmButton = {
            TextButton(onClick = {
                finishInput()
                session.setTitleOverrides(draft.prefix, draft.title)
                onDismiss()
            }, modifier = Modifier.sizeIn(minWidth = 48.dp, minHeight = 48.dp)) {
                Text(stringResource(R.string.action_save))
            }
        },
        dismissButton = {
            TextButton(onClick = dismiss, modifier = Modifier.sizeIn(minWidth = 48.dp, minHeight = 48.dp)) {
                Text(stringResource(R.string.action_cancel))
            }
        },
    )
}

@Composable
private fun SessionTitleField(
    value: String,
    onValueChange: (String) -> Unit,
    label: String,
    automaticValue: String,
    keyboardOptions: KeyboardOptions,
    modifier: Modifier = Modifier,
    keyboardActions: KeyboardActions = KeyboardActions.Default,
) {
    Column {
        MokeTextField(
            value = value,
            onValueChange = onValueChange,
            singleLine = true,
            label = { Text(label) },
                supportingText = {
                Text(stringResource(
                    if (value.isBlank()) R.string.session_title_automatic else R.string.session_title_custom_automatic,
                    automaticValue,
                ))
            },
            keyboardOptions = keyboardOptions,
            keyboardActions = keyboardActions,
            modifier = modifier.fillMaxWidth().sizeIn(minHeight = 48.dp),
        )
        if (value.isNotBlank()) {
            TextButton(onClick = { onValueChange("") }, modifier = Modifier.sizeIn(minWidth = 48.dp, minHeight = 48.dp)) {
                Text(stringResource(R.string.session_title_use_automatic))
            }
        }
    }
}
