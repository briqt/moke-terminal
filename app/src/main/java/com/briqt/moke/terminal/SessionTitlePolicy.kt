package com.briqt.moke.terminal

import com.briqt.moke.core.uniffi.SessionRowName
import com.briqt.moke.core.uniffi.SessionRowNumbers
import com.briqt.moke.core.uniffi.SessionRowRequest
import com.briqt.moke.core.uniffi.SessionRowText
import com.briqt.moke.core.uniffi.sessionAutomaticPrefix
import com.briqt.moke.core.uniffi.sessionInheritTitles
import com.briqt.moke.core.uniffi.sessionRow
import com.briqt.moke.core.uniffi.sessionSameTarget
import com.briqt.moke.core.uniffi.sessionTitlePreview
import com.briqt.moke.core.uniffi.sessionUserValue
import com.briqt.moke.core.uniffi.SessionTitleOverrides as CoreOverrides
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow

internal data class SessionTitleOverrides(val prefix: String?, val title: String?)

internal object SessionTitlePolicy {
    fun userValue(value: String?): String? = sessionUserValue(value?.coreText())

    fun sameTarget(source: TmuxScope?, target: TmuxScope, sourceTargetChanged: Boolean = false): Boolean =
        sessionSameTarget(source?.core(), target.core(), sourceTargetChanged)

    fun inherit(source: SessionTitleOverrides?, sameTarget: Boolean): SessionTitleOverrides =
        sessionInheritTitles(source?.let { CoreOverrides(it.prefix?.coreText(), it.title?.coreText()) }, sameTarget)
            .let { SessionTitleOverrides(it.prefix, it.title) }

    fun automaticPrefix(scope: TmuxScope, state: TmuxUiState, alive: Boolean): String =
        sessionAutomaticPrefix(scope.core(), state.core(), alive)

    /** A custom title replaces the automatic name. Keep a prefix the user explicitly supplied with it. */
    fun row(input: SessionRowRequest, prefix: String? = null, title: String? = null): SessionRowText {
        val name = userValue(title)
        val manual = userValue(prefix)
        return sessionRow(input.copy(
            remoteSession = manual ?: input.remoteSession,
            custom = if (name == null) "" else sessionTitlePreview(manual.orEmpty(), name, "", ""),
        ))
    }
}

/** One numbering history for the whole list, independent of sorting and collapsed groups. */
internal class SessionTitles {
    private val numbers = SessionRowNumbers()
    private val current = MutableStateFlow<List<SessionRowName>>(emptyList())
    val names = current.asStateFlow()

    fun publish(sessions: List<TermSession>) {
        val rows = sessions.map { SessionRowName(it.opened, it.scopeKey.targetStamp.coreText(), it.unnumbered.title) }
        val titles = numbers.titles(rows)
        current.value = rows
        sessions.forEachIndexed { index, session -> session.updateDisplayTitle(titles[index]) }
    }

    fun preview(rows: List<SessionRowName>, opened: ULong, title: String): String {
        val index = rows.indexOfFirst { it.opened == opened }
        if (index < 0) return title
        val draft = rows.toMutableList()
        draft[index] = draft[index].copy(title = title)
        return numbers.preview(draft)[index]
    }
}
