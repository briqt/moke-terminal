package com.briqt.moke.ui

import com.briqt.moke.core.uniffi.SessionRowRequest
import com.briqt.moke.terminal.SessionTitlePolicy

/** Only user values belong in a draft; automatic values are resolved for display each time. */
internal data class SessionTitleDraft(val prefix: String, val title: String) {
    fun preview(input: SessionRowRequest): String = SessionTitlePolicy.row(input, prefix, title).title
}
