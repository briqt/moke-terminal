package com.briqt.moke.ui

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class HtmlSandboxRequestTest {
    @Test
    fun `only the current main document bypasses local image checks`() {
        val host = "sandbox.moke.invalid"
        val document = "/current/index.html"
        fun classify(path: String, main: Boolean) = classifyUntrustedHtmlRequest("https", host, path, document, main)
        assertEquals(SandboxRequestKind.DOCUMENT, classify(document, true))
        assertEquals(SandboxRequestKind.LOCAL, classify(document, false))
        for (path in listOf("/old/index.html", "/current/a.png", "/style.css", "/.env")) {
            assertEquals(SandboxRequestKind.FORBIDDEN, classify(path, true))
            assertEquals(SandboxRequestKind.LOCAL, classify(path, false))
        }
        assertEquals(SandboxRequestKind.FORBIDDEN, classifyUntrustedHtmlRequest("http", host, document))
        assertEquals(SandboxRequestKind.FORBIDDEN, classifyUntrustedHtmlRequest("https", "$host.", document))
        assertEquals(SandboxRequestKind.FORBIDDEN, classifyUntrustedHtmlRequest("https", "viewer.moke.invalid", "/doc"))
    }

    @Test
    fun `external http and https resources load like a browser, other schemes do not`() {
        assertEquals(SandboxRequestKind.NETWORK, classifyUntrustedHtmlRequest("https", "cdn.jsdelivr.net", "/npm/x.js"))
        assertEquals(SandboxRequestKind.NETWORK, classifyUntrustedHtmlRequest("http", "10.20.30.40", "/"))
        assertEquals(SandboxRequestKind.FORBIDDEN, classifyUntrustedHtmlRequest("file", "", "/sdcard/a"))
        assertEquals(SandboxRequestKind.FORBIDDEN, classifyUntrustedHtmlRequest("content", "media", "/x"))
        assertEquals(SandboxRequestKind.FORBIDDEN, classifyUntrustedHtmlRequest(null, null, null))
    }

    @Test
    fun `loopback and unspecified targets are refused`() {
        for (host in listOf("localhost", "LOCALHOST.", "api.localhost", "127.0.0.1", "127.8.9.10", "0.0.0.0",
            "[::1]", "::1", "::", "::ffff:127.0.0.1", "[::ffff:7f00:1]")) {
            assertTrue(host, isLoopbackHost(host))
            assertEquals(host, SandboxRequestKind.FORBIDDEN, classifyUntrustedHtmlRequest("http", host, "/"))
        }
        for (host in listOf("example.com", "10.0.0.1", "172.16.5.4", "128.0.0.1", "[2001:db8::1]", "1270.0.0.1")) {
            assertFalse(host, isLoopbackHost(host))
        }
    }

    @Test
    fun `a page may connect to anything but a plain web socket`() {
        val schemes = SANDBOX_POLICY.removePrefix("connect-src ").split(' ')
        assertTrue("https:" in schemes && "wss:" in schemes)
        assertFalse(schemes.any { it == "ws:" || it.startsWith("*") || it.startsWith("'") })
    }

    @Test
    fun `the untrusted preview never gets a bridge or local file access`() {
        val source = listOf(
            File("src/main/java/com/briqt/moke/ui/FileViewerWebViews.kt"),
            File("app/src/main/java/com/briqt/moke/ui/FileViewerWebViews.kt"),
        ).first { it.isFile }.readText()
        val untrusted = source.substringAfter("internal fun UntrustedHtmlPreviewWebView(")
            .substringBefore("private fun PageScriptDialog(")
        assertFalse(untrusted.contains("addJavascriptInterface"))
        assertFalse(untrusted.contains("registerViewerBridge"))
        assertTrue(untrusted.contains("allowFileAccess = false"))
        assertTrue(untrusted.contains("allowContentAccess = false"))
        assertTrue(untrusted.contains("override fun onRenderProcessGone"))
        assertTrue(untrusted.contains("clearSandboxWebState()"))
    }
}
