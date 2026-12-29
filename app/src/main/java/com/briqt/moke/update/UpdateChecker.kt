package com.briqt.moke.update

import android.content.Context
import com.briqt.moke.R
import com.briqt.moke.core.uniffi.ReleaseContents
import com.briqt.moke.core.uniffi.ReleaseNotes
import com.briqt.moke.core.uniffi.ReleaseSource
import com.briqt.moke.core.uniffi.UpdateCheck
import com.briqt.moke.core.uniffi.checkReleases
import com.briqt.moke.core.uniffi.isVersionNewer
import com.briqt.moke.core.uniffi.releaseContents
import com.briqt.moke.core.uniffi.releaseFiles
import com.briqt.moke.core.uniffi.releaseNotes
import com.briqt.moke.localized
import com.briqt.moke.net.requestFailure
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import okhttp3.Call
import okhttp3.Callback
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import java.io.IOException
import java.net.Proxy
import java.net.ProxySelector
import java.util.concurrent.TimeUnit
import kotlin.coroutines.resumeWithException

/** 检查更新的结果状态。 */
sealed interface UpdateStatus {
    data object Idle : UpdateStatus
    data object Checking : UpdateStatus
    data class UpToDate(val current: String) : UpdateStatus
    data class Available(val latest: String, val url: String) : UpdateStatus
    data class Failed(val message: String) : UpdateStatus
}

/** 静默检查发现的新版：tag + 该发布自己的页面地址（rc 与正式版各不相同，须一起记住）。 */
data class UpdateInfo(val tag: String, val url: String)

/** Asks GitHub about releases. What the answers mean is up to the core, `moke-domain::update`. */
object UpdateChecker {
    const val REPO_URL = "https://github.com/briqt/moke-terminal"
    private const val LATEST_API = "https://api.github.com/repos/briqt/moke-terminal/releases/latest"
    // 含预发布时必须用列表接口：/releases/latest 按 GitHub 定义只返回正式版。
    private const val LIST_API = "https://api.github.com/repos/briqt/moke-terminal/releases?per_page=20"

    private const val TAG_API = "https://api.github.com/repos/briqt/moke-terminal/releases/tags"

    /** The longest answer about releases that is read, the same as in the core. */
    private const val RELEASES_LIMIT = 4 * 1024 * 1024L

    private val http by lazy {
        OkHttpClient.Builder()
            .connectTimeout(8, TimeUnit.SECONDS)
            .readTimeout(8, TimeUnit.SECONDS)
            .build()
    }

    internal suspend fun check(
        current: String,
        context: Context,
        includePrerelease: Boolean = false,
        client: OkHttpClient = http,
    ): UpdateStatus = withContext(Dispatchers.IO) {
        var limited: UpdateStatus.Failed? = null
        withTimeoutOrNull(12_000) {
            try {
                val (code, body) = client.get(if (includePrerelease) LIST_API else LATEST_API) {
                    it.code to if (it.isSuccessful) it.text(RELEASES_LIMIT).orEmpty() else ""
                }
                val found = when (code) {
                    in 200..299 -> checkReleases(ReleaseSource.API, body, current, includePrerelease)
                    403, 429 -> {
                        limited = UpdateStatus.Failed(context.localized(R.string.sync_err_server, code))
                        client.checkWebsite(current, includePrerelease)
                    }
                    404 -> return@withTimeoutOrNull UpdateStatus.Failed(context.localized(R.string.update_none))
                    else -> return@withTimeoutOrNull UpdateStatus.Failed(context.localized(R.string.sync_err_server, code))
                }
                when (found) {
                    is UpdateCheck.Newer -> UpdateStatus.Available(found.release.tag, found.release.page)
                    UpdateCheck.Current -> UpdateStatus.UpToDate(current)
                    UpdateCheck.Unreadable -> limited ?: UpdateStatus.Failed(context.localized(R.string.update_parse_failed))
                }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (e: Throwable) {
                limited ?: UpdateStatus.Failed(context.localized(e.requestFailure() ?: R.string.update_parse_failed))
            }
        } ?: limited ?: UpdateStatus.Failed(context.localized(R.string.update_timeout))
    }

    /** Reads what the panel can do without. */
    private suspend fun <T> panelFile(
        client: OkHttpClient, url: String, api: Boolean, limit: Long, parse: (String) -> T?,
    ): T? = withContext(Dispatchers.IO) {
        withTimeoutOrNull(12_000) {
            try {
                client.get(url, api = api) {
                    if (it.isSuccessful) it.text(limit)?.let(parse) else null
                }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Throwable) {
                null
            }
        }
    }

    /** The body, or null when it is longer than [limit] or not UTF-8. */
    private fun Response.text(limit: Long): String? {
        if (body.contentLength() > limit) return null
        // Also bound chunked and transparently decompressed responses.
        val source = body.source()
        if (source.request(limit + 1)) return null
        val bytes = source.readByteArray()
        return runCatching { bytes.decodeToString(throwOnInvalidSequence = true) }.getOrNull()
    }

    internal suspend fun contents(tag: String, client: OkHttpClient = http): ReleaseContents? {
        // Only a version makes an address.
        if (releaseFiles(tag) == null) return null
        return panelFile(client, "$TAG_API/$tag", api = true, limit = RELEASES_LIMIT) { releaseContents(it, tag) }
    }

    internal suspend fun notes(
        tag: String, contents: ReleaseContents?, language: String, client: OkHttpClient = http,
    ): ReleaseNotes? {
        // A rate-limited API can leave the public attachment accessible.
        if (contents?.hasNotes == false) return null
        val url = releaseFiles(tag)?.notesUrl ?: return null
        return panelFile(client, url, api = false, limit = 128 * 1024L) { releaseNotes(it, tag, language) }
    }

    // Cancel the call even if it is still waiting for headers or reading the body.
    private suspend fun <T> OkHttpClient.get(
        url: String, api: Boolean = true, followRedirects: Boolean = true, read: (Response) -> T,
    ): T =
        suspendCancellableCoroutine { waiting ->
            val request = Request.Builder().url(url).header("User-Agent", "moke-terminal")
            if (api) request.header("Accept", "application/vnd.github+json")
            // A change of network may replace the system proxy selector.
            val selector = ProxySelector.getDefault()
            val client = newBuilder().followSslRedirects(false).followRedirects(followRedirects)
            if (selector != null) client.proxySelector(selector) else client.proxy(Proxy.NO_PROXY)
            val call = client.build().newCall(request.build())
            waiting.invokeOnCancellation { call.cancel() }
            call.enqueue(object : Callback {
                override fun onFailure(call: Call, e: IOException) = waiting.resumeWithException(e)
                override fun onResponse(call: Call, response: Response) {
                    waiting.resumeWith(runCatching { response.use(read) })
                }
            })
        }

    private suspend fun OkHttpClient.checkWebsite(current: String, previews: Boolean): UpdateCheck {
        if (previews) return get("$REPO_URL/releases.atom", api = false) {
            val feed = if (it.isSuccessful) it.text(RELEASES_LIMIT) else null
            checkReleases(ReleaseSource.FEED, feed.orEmpty(), current, true)
        }
        // The redirect itself identifies the latest stable release.
        return get("$REPO_URL/releases/latest", api = false, followRedirects = false) { response ->
            val location = if (response.isRedirect) response.header("Location")?.let(response.request.url::resolve) else null
            checkReleases(ReleaseSource.REDIRECT, location?.toString().orEmpty(), current, false)
        }
    }

    /** SemVer 优先级比较：a > b 返回 true；正式版高于相同核心版本的预发布版。任一为空或格式无效一律返回 false。 */
    fun isNewer(a: String?, b: String?): Boolean {
        if (a.isNullOrBlank() || b.isNullOrBlank()) return false
        return runCatching { isVersionNewer(a, b) }.getOrDefault(false)
    }
}
