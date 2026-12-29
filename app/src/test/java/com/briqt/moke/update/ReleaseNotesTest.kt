package com.briqt.moke.update

import android.app.Application
import java.io.IOException
import kotlinx.coroutines.runBlocking
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody.Companion.asResponseBody
import okio.Buffer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], application = Application::class)
class ReleaseNotesTest {
    private val tag = "v1.2.0-rc.2"
    private val notes = """
        {"version":"1.2.0-rc.2","platforms":{
          "windows":{"en":{"highlights":["Desktop"],"sections":[]}},
          "android":{
            "en":{"highlights":["**Literal**"],"sections":[{"title":"Fixed","items":["A","B","C","D"]}]},
            "zh":{"highlights":["重点"],"sections":[]}
          }
        }}
    """.trimIndent()
    private val release = """
        {"body":"- Old","assets":[{"name":"release-notes.json","browser_download_url":"https://example.invalid/other"}]}
    """.trimIndent()

    @Test fun theAttachmentBelongsToOneReleaseAndOnlyAndroid() = runBlocking {
        val calls = mutableListOf<String>()
        val metadata = "https://api.github.com/repos/briqt/moke-terminal/releases/tags/$tag"
        val client = OkHttpClient.Builder().addInterceptor { chain ->
            val url = chain.request().url.toString()
            calls += url
            val body = if (url == metadata) release else notes
            Response.Builder().request(chain.request()).protocol(Protocol.HTTP_2).code(200).message("")
                .body(Buffer().writeUtf8(body).asResponseBody()).build()
        }.build()
        val old = parseReleaseDetails("""{"body":"- Old","assets":[]}""", tag)
        assertTrue(UpdateChecker.notes(tag, old, client).isEmpty())
        val page = UpdateChecker.details(tag, client)
        assertEquals(listOf("Old"), page?.highlights)
        val result = UpdateChecker.notes(tag, page, client)
        assertEquals(listOf(metadata, "${UpdateChecker.REPO_URL}/releases/download/$tag/release-notes.json"), calls)
        assertEquals(ReleaseNotes(listOf("重点"), emptyList()), result["zh"])
        val fixed = ReleaseNotes.Section("Fixed", listOf("A", "B", "C", "D"))
        assertEquals(ReleaseNotes(listOf("**Literal**"), listOf(fixed)), result["en"])
    }

    @Test fun brokenOrOversizedNotesLeaveThePageSummaryAvailable() = runBlocking {
        val page = parseReleaseDetails(release, tag)
        for (data in listOf(null, "{}", notes + "not json", notes.replace("1.2.0", "1.1.0"), notes + " ".repeat(128 * 1024))) {
            val client = OkHttpClient.Builder().addInterceptor { chain ->
                if (data == null) throw IOException()
                // No Content-Length: a size check on headers alone would accept this.
                Response.Builder().request(chain.request()).protocol(Protocol.HTTP_2).code(200).message("")
                    .body(Buffer().writeUtf8(data).asResponseBody()).build()
            }.build()
            assertTrue(UpdateChecker.notes(tag, page, client).isEmpty())
            assertEquals(listOf("Old"), page.highlights)
        }
        val partial = parseReleaseNotes(notes.replace("\"D\"", "null"), tag)
        assertEquals(setOf("zh"), partial.keys)
    }
}
