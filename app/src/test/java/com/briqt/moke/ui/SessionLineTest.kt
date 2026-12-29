package com.briqt.moke.ui

import com.briqt.moke.core.uniffi.SessionRowRequest
import com.briqt.moke.core.uniffi.sessionRow
import java.util.Locale
import com.briqt.moke.data.GroupBy
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.coroutines.yield
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], application = android.app.Application::class)
class SessionLineTest {
    @Test fun allGroupsKeepTheDetailAndTransportAroundLocalizedStatus() {
        val input = SessionRowRequest("web-01", "box", "dev", "", "", "", "/srv/api", "", true, false, true, "")
        fun line(mode: GroupBy, status: String? = null) = sessionLine(sessionRow(input), mode, status)
        assertEquals("web-01 · /srv/api · mosh", line(GroupBy.NONE))
        assertEquals("web-01 · Bell · mosh", line(GroupBy.CONNECTION, "Bell"))
        assertEquals("/srv/api · mosh", line(GroupBy.HOST))
        assertEquals("/srv/api · mosh", line(GroupBy.PROJECT))
        val shell = input.copy(mosh = false, directory = "")
        assertEquals("dev@box", sessionLine(sessionRow(shell), GroupBy.HOST, " "))
        val telnet = sessionRow(shell.copy(label = "box", telnet = true, user = ""))
        for (mode in GroupBy.entries) assertEquals("box · Telnet", sessionLine(telnet, mode, null))
        assertEquals("Bell · Telnet", sessionLine(telnet, GroupBy.PROJECT, "Bell"))
        assertEquals("box · Bell · Telnet", sessionLine(telnet, GroupBy.CONNECTION, "Bell"))
        val named = sessionRow(input.copy(label = "box", directory = ""))
        assertEquals("dev@box · mosh", sessionLine(named, GroupBy.NONE, null))
    }

    @Test fun `a title that keeps changing is drawn once in a while and ends as it is`() = runBlocking {
        val titles = MutableStateFlow("0")
        val pauses = Channel<Unit>()
        val drawn = mutableListOf<String>()
        val list = launch { titles.paced { pauses.receive() }.collect { drawn += it } }
        yield()
        for (i in 1..9) { titles.value = "$i"; yield() }
        assertEquals("at first at once, then not before the pause is over", listOf("0"), drawn)
        withTimeout(10_000) { pauses.send(Unit); while (drawn.size < 2) yield() }
        assertEquals(listOf("0", "9"), drawn)
        list.cancel()
    }

    @Test fun `how long ago is told from the first minute on`() {
        assertEquals(null, ago(0, Locale.ENGLISH))
        assertEquals("2 minutes ago", ago(2, Locale.ENGLISH))
        assertEquals("1 hour ago", ago(119, Locale.ENGLISH))
        assertEquals("2 days ago", ago(3000, Locale.ENGLISH))
    }
}
