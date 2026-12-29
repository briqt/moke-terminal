package com.briqt.moke.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.calculateEndPadding
import androidx.compose.foundation.layout.calculateStartPadding
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.briqt.moke.R
import com.briqt.moke.data.StoreFailure
import com.briqt.moke.ui.theme.MokeDimens
import com.briqt.moke.ui.theme.MokeIcons
import kotlinx.coroutines.launch

/** Another way to save, which goes on to something. */
internal class SaveAction(val label: String, val onClick: () -> Unit)

/** Only pages that end in saving something use this shell; immediate settings and read-only panels do not. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun EditorScaffold(
    title: String,
    /** Read when it matters, since what was typed last may not have been drawn yet. */
    dirty: () -> Boolean,
    submitting: Boolean,
    onLeave: () -> Unit,
    onSave: (() -> Unit)? = null,
    saveLabel: String = stringResource(R.string.action_save),
    canSave: Boolean = true,
    /** Beside [onSave], which goes into a menu where there is no room for both. */
    also: SaveAction? = null,
    submittingLabel: Int = R.string.action_saving,
    /**
     * Asks the submission under way to stop and tells whether nothing came of it, so that the page may be left.
     * Without it the page cannot be left until the submission has ended.
     */
    onStop: (suspend () -> Boolean)? = null,
    /** Set once a submission may have taken effect without an answer. Leaving discards nothing then, and this says so. */
    unconfirmed: String? = null,
    /** It is saved, and the page only there until the next one is drawn. Whatever comes next need not wait for it. */
    saved: () -> Boolean = { false },
    content: @Composable (PaddingValues) -> Unit,
) {
    var confirmLeave by remember { mutableStateOf(false) }
    var stopping by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val held = submitting && (onStop == null || stopping)
    /** What waits for the draft to be given up, when something beside the page was chosen. */
    var elsewhere by remember { mutableStateOf<((Boolean) -> Unit)?>(null) }
    /** The draft was given up, and the page is on its way out. */
    var left by remember { mutableStateOf(false) }
    fun leave(to: ((Boolean) -> Unit)?) {
        if (left || saved()) { to?.invoke(true); return }
        // A second Back must not replace the action waiting for a save to stop.
        if (stopping || confirmLeave) { to?.invoke(false); return }
        elsewhere = to
        fun answer(givenUp: Boolean) { elsewhere = null; to?.invoke(givenUp) }
        fun ask() {
            if (dirty() || unconfirmed != null) confirmLeave = true
            else if (to == null) onLeave() else answer(true)
        }
        when {
            !submitting -> ask()
            onStop == null -> answer(false)
            else -> {
                stopping = true
                scope.launch {
                    try { if (onStop()) ask() else answer(false) } finally { stopping = false }
                }
            }
        }
    }
    BackHandler { leave(null) }
    LeaveGuard(blocksReload = {
        !left && !saved() && (submitting || stopping || confirmLeave || unconfirmed != null || dirty())
    }) { leave(it) }
    Scaffold(
        topBar = {
            BoxWithConstraints {
                val compact = if (onSave != null && also != null && !submitting) compactSave(maxWidth, saveLabel, also.label) else null
                TopAppBar(
                    title = {
                        if (also != null && compact?.ownLine == true) {
                            Column(Modifier.fillMaxWidth()) {
                                TopBarTitle(title)
                                BarButton(also.label, canSave, Modifier.align(Alignment.End), onClick = also.onClick)
                            }
                        } else TopBarTitle(title)
                    },
                    navigationIcon = {
                        IconButton(onClick = { leave(null) }, enabled = !held) {
                            Icon(MokeIcons.ArrowBack, contentDescription = stringResource(R.string.action_back))
                        }
                    },
                    actions = {
                        when {
                            onSave == null -> Unit
                            submitting -> BarButton(stringResource(submittingLabel), enabled = false) {}
                            compact == null || also == null -> {
                                BarButton(saveLabel, canSave, onClick = onSave)
                                if (also != null) BarButton(also.label, canSave, onClick = also.onClick)
                            }
                            else -> {
                                if (!compact.ownLine) CompositionLocalProvider(LocalDensity provides compact.density) {
                                    BarButton(
                                        also.label, canSave, Modifier.widthIn(max = compact.width),
                                        PaddingValues(horizontal = CompactPadding), also.onClick,
                                    )
                                }
                                SaveMenu(saveLabel, canSave, onSave)
                            }
                        }
                    },
                    expandedHeight = MokeDimens.topBarHeight,
                    colors = mokeTopBarColors(),
                )
            }
        },
        content = content,
    )
    if (confirmLeave) {
        ConfirmDialog(
            title = stringResource(if (unconfirmed == null) R.string.editor_discard_title else R.string.editor_unconfirmed_title),
            message = unconfirmed ?: stringResource(R.string.editor_discard_message),
            confirmLabel = stringResource(if (unconfirmed == null) R.string.action_discard_changes else R.string.action_leave_page),
            dismissLabel = stringResource(R.string.action_keep_editing),
            destructive = true,
            onConfirm = {
                confirmLeave = false
                left = elsewhere != null
                // The page goes with its draft, so that nothing can be added to it until what was chosen is there.
                onLeave()
                elsewhere.let { elsewhere = null; it?.invoke(true) }
            },
            onDismiss = { confirmLeave = false; elsewhere.let { elsewhere = null; it?.invoke(false) } },
        )
    }
}

@Composable
private fun barLabelStyle() = MaterialTheme.typography.labelLarge.let { it.copy(lineHeight = it.fontSize * 1.2f) }

@Composable
private fun BarButton(
    label: String, enabled: Boolean, modifier: Modifier = Modifier, padding: PaddingValues = ButtonDefaults.TextButtonContentPadding, onClick: () -> Unit,
) = TextButton(onClick, modifier.sizeIn(minWidth = 48.dp, minHeight = 48.dp), enabled, contentPadding = padding) {
    Text(label, textAlign = TextAlign.Center, style = barLabelStyle())
}

/** What a title needs to be read, and what the bar takes besides it: the button that leads back and the space around. */
private val TitleRoom = 96.dp
private val BarEnds = 64.dp

private val CompactPadding = 4.dp
private class CompactSave(val width: Dp, val density: Density, val ownLine: Boolean)

/** When both actions do not fit, move Save into the menu. The other action may need a line below the title. */
@Composable
private fun compactSave(bar: Dp, save: String, also: String): CompactSave? {
    val measurer = rememberTextMeasurer()
    val style = barLabelStyle()
    val density = LocalDensity.current
    val direction = LocalLayoutDirection.current
    val sides = ButtonDefaults.TextButtonContentPadding.let { it.calculateStartPadding(direction) + it.calculateEndPadding(direction) }
    fun width(text: String) = with(density) { measurer.measure(text, style).size.width.toDp() } + sides
    val room = bar - BarEnds - TitleRoom
    val other = width(also)
    if (maxOf(width(save), 48.dp) + maxOf(other, 48.dp) <= room) return null

    val left = room - 48.dp
    val compact = if (other <= left) density else Density(density.density, density.fontScale.coerceAtMost(1.3f))
    val available = with(compact) { left.roundToPx() - 2 * CompactPadding.roundToPx() }
    // The bar grows with its title but can clip a taller action.
    val label = measurer.measure(also, style, density = compact, constraints = Constraints(maxWidth = available.coerceAtLeast(0)))
    return CompactSave(left, compact, label.size.height > with(density) { MokeDimens.topBarHeight.roundToPx() })
}

@Composable
private fun SaveMenu(label: String, enabled: Boolean, onSave: () -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box {
        IconButton({ open = true }, enabled = enabled) { Icon(MokeIcons.MoreVert, contentDescription = stringResource(R.string.action_more)) }
        MokeDropdownMenu(open, onDismissRequest = { open = false }) {
            MenuItem(text = { Text(label) }, onClick = { open = false; onSave() })
        }
    }
}

internal class EditorTarget {
    val focus = FocusRequester()
    val bring = BringIntoViewRequester()
    suspend fun reveal(focusInput: Boolean = true) {
        androidx.compose.runtime.withFrameNanos { }
        bring.bringIntoView()
        if (focusInput) focus.requestFocus()
    }
}

internal fun Modifier.editorTarget(target: EditorTarget): Modifier =
    bringIntoViewRequester(target.bring).focusRequester(target.focus)

fun storeFailureMessage(reason: StoreFailure): Int = com.briqt.moke.data.storeFailureMessage(reason)
