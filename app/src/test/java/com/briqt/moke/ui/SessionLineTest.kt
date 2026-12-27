package com.briqt.moke.ui

import com.briqt.moke.terminal.SessionDirectory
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
    private val api = SessionDirectory("/srv/api", "target", "web-01")

    @Test fun `the grouping alone determines whether the host is named`() {
        fun line(mode: GroupBy, status: String? = null) = sessionLine("web-01", "web-01", mode, api, status, "mosh")
        assertEquals("web-01 · /srv/api · mosh", line(GroupBy.NONE))
        assertEquals("web-01 · Bell · mosh", line(GroupBy.CONNECTION, "Bell"))
        assertEquals("/srv/api · mosh", line(GroupBy.HOST))
        assertEquals("mosh", line(GroupBy.PROJECT))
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
