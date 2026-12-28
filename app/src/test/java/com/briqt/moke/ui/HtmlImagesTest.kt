package com.briqt.moke.ui

import com.briqt.moke.R
import com.briqt.moke.core.uniffi.PageImage
import com.briqt.moke.terminal.sftp.FileEvidence
import com.briqt.moke.terminal.sftp.RemoteFileSnapshot
import com.briqt.moke.terminal.sftp.imageFolder
import java.io.Closeable
import java.net.SocketTimeoutException
import java.util.UUID
import kotlin.time.Duration.Companion.seconds
import kotlin.time.TestTimeSource
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineStart.UNDISPATCHED
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class HtmlImagesTest {
    private val png = PageImage.Ready("image/png", byteArrayOf(1, 2))
    private suspend fun HtmlImages.get(name: String) = load(prefix + name, true, true)

    @Test fun onlyTheRealParentCanSupplyImages() {
        val evidence = FileEvidence("/home/latest.html", null, "../report/a.html", "/report/a.html", null, "/home")
        val link = RemoteFileSnapshot(evidence.path, "latest.html", 0, 0, false, true, null, "", evidence)
        assertEquals("/report", link.imageFolder())
        for (target in listOf(null, "/a.html", "relative/a.html")) {
            assertNull(link.copy(evidence = evidence.copy(resolvedLink = target)).imageFolder())
        }
        assertNull(link.copy(isSymlink = false, evidence = evidence.copy(folder = "/")).imageFolder())
    }

    @Test fun pathsStayBelowTheCurrentDocumentAfterOneDecode() {
        val base = "/doc/"
        for ((raw, name) in listOf(
            "d/a+b.png" to "d/a+b.png", "d/a%20b.png" to "d/a b.png",
            "%E5%9B%BE.jpg" to "\u56fe.jpg", "a%23b.gif" to "a#b.gif",
        )) assertEquals(name, relativeImagePath(base, base + raw))
        for (raw in listOf(
            "", ".", "..", "../a.png", "d/../a.png", "d/%2E./a.png", "%2e%2e/a.png", ".%2e/a.png",
            "d//a.png", "./a.png", "/a.png", "a%2fb.png", "a%2Fb.png", "%252e%252e/a.png", "%252Fa.png",
            "d%5c..%5Ca.png", "d\\a.png", "a%00.png", "a%0A.png", "a%.png", "a%zz.png", "a%C0%AF.png",
            "a%E0%80%AE.png", "file%3A/a.png", "C:/a.png", "d/".repeat(17) + "a.png", "x".repeat(6144) + ".png",
        )) assertNull(raw, relativeImagePath(base, base + raw))
        for (path in listOf("/a.png", "/doc2/a.png", "/old/a.png", "//doc/a.png", "a.png")) {
            assertNull(path, relativeImagePath(base, path))
        }
    }

    @Test fun navigationAndFetchAreNotImages() {
        val accept = mapOf("aCCePT" to "image/avif,image/webp,image/*,*/*;q=0.8")
        for (dest in listOf("document", "empty", "iframe", "script", "style", "font", "video")) {
            assertFalse(imageRequest("GET", accept + ("sec-fetch-dest" to dest)))
        }
        assertTrue(imageRequest("GET", mapOf("Sec-Fetch-Dest" to "image")))
        assertTrue(imageRequest("GET", accept))
        assertFalse(imageRequest("GET", emptyMap()))
        assertFalse(imageRequest("GET", mapOf("Accept" to "text/html,image/avif,image/*")))
        assertFalse(imageRequest("POST", accept))
    }

    @Test fun onlyThisPagesFailuresAppearOnceWithSafeNames() = runBlocking {
        val viewer = UUID.randomUUID()
        val page = HtmlImages(viewer) { _, _ -> error("Unexpected read") }
        val old = HtmlImages(viewer) { _, _ -> png }
        old.close()
        page.load(old.prefix + "old.png", true, true)
        page.load("/favicon.ico", true, true)
        repeat(2) { page.load(page.prefix + "style.css", true, false) }
        page.load("/a\u0000\u2028\u2029\u202e.png", false, true)
        assertEquals(MissingImages(2, mapOf("style.css" to R.string.viewer_local_unsupported,
            "/a.png" to R.string.viewer_local_path)), page.failures.value)
    }

    @Test fun foregroundWorkPreemptsAnImageWithoutChargingIt() = runBlocking {
        val work = FilesWork<Closeable>()
        val listed = work.attach(Closeable {})
        val page = HtmlImages { _, bytes ->
            assertEquals(20_000_000u, bytes)
            work.image { awaitCancellation() }
        }
        withTimeout(5000) {
            for (ticket in listOf(listed, checkNotNull(work.begin(true)))) {
                val image = async(start = UNDISPATCHED) { page.get("slow.png") }
                work.execute(ticket) { }
                image.join()
                assertTrue(image.isCancelled)
            }
        }
        assertEquals(0, page.failures.value.count)
    }

    @Test fun sixtyImagesFitAndExcessRequestsNeverQueue() = runBlocking {
        val gate = CompletableDeferred<Unit>()
        val page = HtmlImages { _, _ -> gate.await(); png }
        withTimeout(5000) {
            val accepted = List(64) { async(start = UNDISPATCHED) { page.get("$it.png") } }
            try {
                repeat(400) { assertNull(page.get("extra$it.png")) }
                assertEquals(400, page.failures.value.count)
                assertEquals(100, page.failures.value.names.size)
            } finally { gate.complete(Unit) }
            accepted.forEach { assertEquals(png, it.await()) }
        }
    }

    @Test fun timeAndTransferLimitsStopFurtherReads() = runBlocking {
        val clock = TestTimeSource()
        for ((kind, expected) in mapOf("timeout" to 1, "seconds" to 4, "bytes" to 5, "attempts" to 128)) {
            var calls = 0
            val page = HtmlImages(clock = clock) { _, _ ->
                calls++
                when (kind) {
                    "timeout" -> throw SocketTimeoutException()
                    "seconds" -> clock += 15.seconds
                    "bytes" -> return@HtmlImages PageImage.Unavailable(4_000_000u)
                }
                png
            }
            repeat(129) { page.get("$it.png") }
            assertEquals(kind, expected, calls)
        }
    }

    @Test fun cancellationDoesNotConsumeAttemptsOrBytes() {
        val page = HtmlImages { name, bytes ->
            assertEquals(20_000_000u, bytes)
            if (name == "slow.png") throw CancellationException()
            png
        }
        repeat(130) { assertNull(page.intercept(page.prefix + "slow.png", true, true)) }
        assertEquals(0, page.failures.value.count)
        assertEquals(png, page.intercept(page.prefix + "ok.png", true, true))
        page.close()
        assertNull(page.intercept(page.prefix + "late.png", true, true))
    }
}
