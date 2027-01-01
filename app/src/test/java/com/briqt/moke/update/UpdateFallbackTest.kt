package com.briqt.moke.update

import android.app.Application
import androidx.test.core.app.ApplicationProvider
import com.briqt.moke.R
import com.briqt.moke.localized
import java.io.IOException
import java.net.ProxySelector
import java.net.SocketAddress
import java.net.SocketTimeoutException
import java.net.URI
import java.net.UnknownHostException
import java.security.cert.CertificateException
import javax.net.ssl.SSLHandshakeException
import kotlinx.coroutines.runBlocking
import okhttp3.Interceptor
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody
import okhttp3.ResponseBody.Companion.asResponseBody
import okhttp3.ResponseBody.Companion.toResponseBody
import okio.Buffer
import okio.Source
import okio.Timeout
import okio.buffer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], application = Application::class)
class UpdateFallbackTest {
    private val app = ApplicationProvider.getApplicationContext<Application>()
    private val releases = "${UpdateChecker.REPO_URL}/releases"

    private fun check(
        api: Int,
        previews: Boolean,
        json: String = "",
        web: Response.Builder.() -> Unit = { throw IOException("Unexpected fallback") },
    ): UpdateStatus = check(api, previews, json.toResponseBody(), web)

    private fun check(api: Int, previews: Boolean, answer: ResponseBody, web: Response.Builder.() -> Unit): UpdateStatus {
        val calls = mutableListOf<Interceptor.Chain>()
        val old = object : ProxySelector() {
            override fun select(uri: URI) = error("Stale proxy")
            override fun connectFailed(uri: URI, sa: SocketAddress, ioe: IOException) = error("Stale proxy")
        }
        val client = OkHttpClient.Builder().proxySelector(old).addInterceptor { chain ->
            val request = chain.request()
            calls += chain
            Response.Builder().request(request).protocol(Protocol.HTTP_2).message("").body("".toResponseBody())
                .apply { if (calls.size == 1) code(api).body(answer) else web() }.build()
        }.build()
        val result = runBlocking { UpdateChecker.check("1.0.0", app, previews, client) }
        val apiUrl = "${UpdateChecker.REPO_URL.replace("github.com/", "api.github.com/repos/")}/releases"
        val expected = mutableListOf(if (previews) "$apiUrl?per_page=20" else "$apiUrl/latest")
        if (api == 403 || api == 429) expected += if (previews) "$releases.atom" else "$releases/latest"
        assertEquals(expected, calls.map { it.request().url.toString() })
        calls.forEachIndexed { i, chain ->
            assertEquals(expected[i] != "$releases/latest", chain.followRedirects)
            assertFalse(chain.followSslRedirects)
            assertSame(ProxySelector.getDefault(), chain.proxySelector)
            assertEquals("moke-terminal", chain.request().header("User-Agent"))
            assertEquals("application/vnd.github+json".takeIf { i == 0 }, chain.request().header("Accept"))
        }
        return result
    }

    @Test fun otherResponsesDoNotTryTheWebsite() {
        val json = """{"tag_name":"v1.0.0","html_url":"$releases/tag/v1.0.0"}"""
        assertEquals(UpdateStatus.UpToDate("1.0.0"), check(200, false, json))
        assertEquals(UpdateStatus.Failed(app.localized(R.string.update_none)), check(404, false))
        assertEquals(UpdateStatus.Failed(app.localized(R.string.sync_err_server, 500)), check(500, true))
    }

    @Test fun aRequestWithoutAnAnswerSaysWhyAndIsNotRepeated() {
        for ((error, text) in listOf(
            SocketTimeoutException() to R.string.update_timeout,
            SSLHandshakeException("").initCause(CertificateException()) to R.string.sync_err_certificate,
            UnknownHostException() to R.string.sync_err_network,
        )) {
            var calls = 0
            val client = OkHttpClient.Builder().addInterceptor { calls++; throw error }.build()
            val result = runBlocking { UpdateChecker.check("1.0.0", app, false, client) }
            assertEquals(UpdateStatus.Failed(app.localized(text)), result)
            assertEquals(1, calls)
        }
    }

    @Test fun theListIsPickedByVersionNotByOrder() {
        fun entry(tag: String, preview: Boolean = false, draft: Boolean = false) =
            """{"tag_name":"$tag","html_url":"$releases/tag/$tag","prerelease":$preview,"draft":$draft}"""
        val list = listOf(entry("v2.0.0", draft = true), entry("v1.0.1"), entry("v1.2.0-rc.2", preview = true),
            entry("v1.2.0-rc.3", preview = true), entry("v1.1.0"), entry("nightly"))
        assertEquals(UpdateStatus.Available("v1.2.0-rc.3", "$releases/tag/v1.2.0-rc.3"), check(200, true, "$list"))
        val unreadable = UpdateStatus.Failed(app.localized(R.string.update_parse_failed))
        for (json in listOf("[]", "[${entry("nightly")}]", "<html/>")) assertEquals(json, unreadable, check(200, true, json))
    }

    @Test fun anEndlessAnswerIsNotReadToTheEnd() {
        var read = 0L
        fun endless() = object : Source {
            override fun read(sink: Buffer, byteCount: Long): Long {
                read += byteCount
                if (read > 8 * 1024 * 1024) throw IOException("Read on and on")
                sink.write(ByteArray(byteCount.toInt()) { ' '.code.toByte() })
                return byteCount
            }
            override fun timeout() = Timeout.NONE
            override fun close() = Unit
        }.buffer().asResponseBody()
        for ((api, error) in listOf(200 to app.localized(R.string.update_parse_failed), 403 to app.localized(R.string.sync_err_server, 403))) {
            read = 0
            assertEquals(UpdateStatus.Failed(error), check(api, true, if (api == 200) endless() else "".toResponseBody()) { code(200).body(endless()) })
            assertTrue("$read", read in 4 * 1024 * 1024 + 1..4 * 1024 * 1024 + 64 * 1024)
        }
    }

    @Test fun stableUsesTheRedirectAfterForbidden() {
        val url = "$releases/tag/v1.2.0"
        for (location in listOf(url, URI(url).path, "tag/v1.2.0")) {
            assertEquals(UpdateStatus.Available("v1.2.0", url), check(403, false) { code(302).header("Location", location) })
        }
    }

    @Test fun rateLimitedListPicksTheNewestReleaseIgnoringBareTags() {
        fun entry(tag: String, title: String) = """
            <entry><link rel="alternate" type="text/html" href="$releases/tag/$tag"/>
            <title>$title</title><content type="html">Notes</content></entry>
        """
        val feed = """
            <feed xmlns="http://www.w3.org/2005/Atom">
              ${entry("v1.1.0", "Moke Terminal v1.1.0")}
              ${entry("v1.2.0-rc.2", "Moke Terminal v1.2.0-rc.2")}
              ${entry("v1.2.0-rc.1", "Moke Terminal v1.2.0-rc.1")}
              ${entry("v2.0.0", "v2.0.0")}
            </feed>
        """
        val result = check(429, true) { code(200).body(feed.toResponseBody()) }
        assertEquals(UpdateStatus.Available("v1.2.0-rc.2", "$releases/tag/v1.2.0-rc.2"), result)
    }

    @Test fun webFailureKeepsTheApiError() {
        fun failed(code: Int) = UpdateStatus.Failed(app.localized(R.string.sync_err_server, code))
        assertEquals(failed(429), check(429, true) { throw IOException() })
        assertEquals(failed(403), check(403, false) { code(503) })
        assertEquals(failed(403), check(403, true) { code(200).body("<html/>".toResponseBody()) })
    }

    @Test fun stableRejectsUnrelatedOrInvalidRedirects() {
        val invalid = listOf(
            releases, "$releases/tag/nightly", "$releases/tag/v1.2.0/files",
            "$releases/tag/v1.2.0-rc.1", "https://example.invalid/releases/tag/v1.2.0",
            "//example.invalid/releases/tag/v1.2.0", "tag/v1.2.0?other", "../other/tag/v1.2.0",
        )
        for (url in invalid) {
            val result = check(403, false) { code(302).header("Location", url) }
            assertEquals(url, UpdateStatus.Failed(app.localized(R.string.sync_err_server, 403)), result)
        }
    }
}
