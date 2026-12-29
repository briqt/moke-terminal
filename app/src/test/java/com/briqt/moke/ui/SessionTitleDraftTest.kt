package com.briqt.moke.ui

import com.briqt.moke.core.uniffi.SessionRowRequest
import org.junit.Assert.*
import org.junit.Test

class SessionTitleDraftTest {
    private val input = SessionRowRequest("Work", "host", "dev", "", "api", "build", "/srv/api", "", false, false, true, "")

    @Test fun editingTheDraftKeepsAutomaticValuesLiveAndHonorsExplicitFields() {
        val draft = SessionTitleDraft("", "")
        assertEquals("api · build", draft.preview(input))
        assertEquals("api", draft.preview(input.copy(programTitle = "")))
        assertEquals("api · tests", draft.copy(title = " tests ").preview(input))
        assertEquals("new · tests", draft.copy(title = "tests").preview(input.copy(remoteSession = "new")))
        assertEquals("jobs", draft.copy(prefix = "jobs").preview(input.copy(programTitle = "")))
        assertEquals("jobs · build", draft.copy(prefix = "jobs").preview(input))
        assertEquals("jobs · tests", SessionTitleDraft(" jobs ", " tests ").preview(input))
        assertEquals("api · build", draft.copy(title = "   ").preview(input))
        assertEquals("src", draft.preview(input.copy(remoteSession = "", programTitle = "dev@host: ~/src", directory = "")))
        assertEquals(SessionTitleDraft("", ""), draft)
    }
}
