package com.briqt.moke.update

import android.app.Application
import com.briqt.moke.core.uniffi.ReleaseChanges
import com.briqt.moke.core.uniffi.ReleaseContents
import com.briqt.moke.core.uniffi.ReleaseNotes
import com.briqt.moke.core.uniffi.contentsRequest
import java.io.IOException
import kotlinx.coroutines.runBlocking
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody.Companion.asResponseBody
import okio.Buffer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotSame
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], application = Application::class)
class ReleaseNotesTest {
    private val tag = "v1.2.0-rc.2"
    private val notes = """
        {"version":"1.2.0-rc.2","date":"2027-01-10","platforms":{
          "windows":{"files":[],"en":{"summary":["Desktop"],"changes":[]}},
          "android":{
            "files":[{"arch":"arm64","kind":"apk","name":"moke-terminal-v1.2.0-rc.2.apk"}],
            "en":{"summary":["**Literal**"],"changes":[{"type":"fixed","items":["A","B"]},{"type":"later","items":["C"]}]},
            "zh":{"summary":["重点"],"changes":[{"type":"fixed","items":["甲"]}]}
          }
        }}
    """.trimIndent()

    private fun release(vararg assets: String) = assets.joinToString(",", """{"body":"- Old","assets":[""", "]}") {
        """{"name":"$it","size":28000000,"browser_download_url":"https://example.invalid/other"}"""
    }

    private fun client(calls: MutableList<String> = mutableListOf(), answer: (String) -> String?) =
        OkHttpClient.Builder().addInterceptor { chain ->
            val url = chain.request().url.toString()
            calls += url
            // No Content-Length: a size check on headers alone would accept anything.
            val body = Buffer().writeUtf8(answer(url) ?: throw IOException()).asResponseBody()
            Response.Builder().request(chain.request()).protocol(Protocol.HTTP_2).code(200).message("").body(body).build()
        }.build()

    @Test fun theAttachmentBelongsToOneReleaseAndOnlyAndroid() = runBlocking {
        val calls = mutableListOf<String>()
        val metadata = "${UpdateChecker.REPO_URL.replace("github.com/", "api.github.com/repos/")}/releases/tags/$tag"
        val attachment = "${UpdateChecker.REPO_URL}/releases/download/$tag/release-notes.json"
        var assets = arrayOf("moke-terminal-$tag.apk")
        val client = client(calls) { if (it == metadata) release(*assets) else notes }
        val old = UpdateChecker.contents(tag, client)
        assertEquals(ReleaseContents(28_000_000, false), old)
        assertNull(UpdateChecker.notes(tag, old, "en", client))
        assertEquals(listOf(metadata), calls)

        assets = arrayOf("moke-terminal-$tag-windows-x64-setup.exe", "release-notes.json")
        val contents = UpdateChecker.contents(tag, client)
        assertEquals(ReleaseContents(null, true), contents)
        assertEquals(ReleaseNotes(listOf("重点"), listOf(ReleaseChanges("修复", listOf("甲")))),
            UpdateChecker.notes(tag, contents, "zh-Hant-TW", client))
        // The release could not be read, but its file may be there.
        val english = ReleaseNotes(listOf("**Literal**"), listOf(ReleaseChanges("Fixed", listOf("A", "B"))))
        assertEquals(english, UpdateChecker.notes(tag, null, "de-DE", client))
        assertEquals(listOf(metadata, metadata, attachment, attachment), calls)
    }

    /** The list of files can have megabytes, and the panel asks from the main thread. */
    @Test fun aTextIsNotParsedOnTheThreadThatAsks() = runBlocking {
        val request = checkNotNull(contentsRequest(tag))
        var parsing: Thread? = null
        val read = with(UpdateChecker) { client { "text" }.read(request) { parsing = Thread.currentThread(); it } }
        assertEquals("text", read)
        assertNotSame(Thread.currentThread(), checkNotNull(parsing))
        assertNull(with(UpdateChecker) { client { "text" }.read<String>(request) { error("Unreadable") } })
    }

    @Test fun brokenOrOversizedNotesAreLeftOut() = runBlocking {
        val contents = ReleaseContents(28_000_000, true)
        val old = """{"version":"1.2.0-rc.2","platforms":{"android":{"en":{"highlights":["A"],"sections":[]}}}}"""
        for (data in listOf(null, "{}", old, notes + "not json", notes.replace("1.2.0", "1.1.0"),
            notes.replace("\"B\"", "null"), notes + " ".repeat(128 * 1024))) {
            assertNull(UpdateChecker.notes(tag, contents, "en", client { data }))
        }
        assertNull(UpdateChecker.contents(tag, client { release(tag) + " ".repeat(4 * 1024 * 1024) }))
        assertNull(UpdateChecker.contents(tag, client { "<html/>" }))
        for (other in listOf("nightly", "v1.2.0/../v1.1.0")) {
            val calls = mutableListOf<String>()
            val client = client(calls) { release() }
            assertNull(UpdateChecker.contents(other, client))
            assertNull(UpdateChecker.notes(other, null, "en", client))
            assertEquals(emptyList<String>(), calls)
        }
    }
}
