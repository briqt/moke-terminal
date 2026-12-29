package com.briqt.moke.update

import android.content.Context
import com.briqt.moke.R
import com.briqt.moke.core.uniffi.FfiReleaseCandidate
import com.briqt.moke.core.uniffi.semverIsNewer
import com.briqt.moke.core.uniffi.semverPickLatest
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
import org.json.JSONArray
import org.json.JSONObject
import org.w3c.dom.Element
import org.xml.sax.InputSource
import java.io.IOException
import java.net.Proxy
import java.net.ProxySelector
import java.util.concurrent.TimeUnit
import javax.xml.parsers.DocumentBuilderFactory
import kotlin.coroutines.resumeWithException

/** 检查更新的结果状态。 */
sealed interface UpdateStatus {
    data object Idle : UpdateStatus
    data object Checking : UpdateStatus
    data class UpToDate(val current: String) : UpdateStatus
    data class Available(val latest: String, val url: String) : UpdateStatus
    data class Failed(val message: String) : UpdateStatus
}

/** GitHub Releases 里的一条发布（只取判定所需字段）。 */
data class ReleaseEntry(
    val tag: String,
    val url: String,
    val prerelease: Boolean,
    val draft: Boolean,
)

/** 静默检查发现的新版：tag + 该发布自己的页面地址（rc 与正式版各不相同，须一起记住）。 */
data class UpdateInfo(val tag: String, val url: String)

/** 从 GitHub Releases 查最新版并与当前版本比对（SemVer 比较与筛选由 Rust `moke-sync` 实现）。 */
object UpdateChecker {
    const val REPO_URL = "https://github.com/briqt/moke-terminal"
    private const val LATEST_API = "https://api.github.com/repos/briqt/moke-terminal/releases/latest"
    // 含预发布时必须用列表接口：/releases/latest 按 GitHub 定义只返回正式版。
    private const val LIST_API = "https://api.github.com/repos/briqt/moke-terminal/releases?per_page=20"

    private const val TAG_API = "https://api.github.com/repos/briqt/moke-terminal/releases/tags"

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
                    it.code to if (it.isSuccessful) it.body.string() else ""
                }
                val entries = when (code) {
                    in 200..299 -> if (includePrerelease) parseList(body) else listOf(parseOne(JSONObject(body)))
                    403, 429 -> {
                        limited = UpdateStatus.Failed(context.localized(R.string.sync_err_server, code))
                        client.webReleases(includePrerelease)
                    }
                    404 -> return@withTimeoutOrNull UpdateStatus.Failed(context.localized(R.string.update_none))
                    else -> return@withTimeoutOrNull UpdateStatus.Failed(context.localized(R.string.sync_err_server, code))
                }
                val picked = pickLatest(entries, includePrerelease)
                    ?: return@withTimeoutOrNull limited ?: UpdateStatus.Failed(context.localized(R.string.update_parse_failed))
                val latest = picked.tag.removePrefix("v").removePrefix("V")
                if (isNewer(latest, current)) UpdateStatus.Available(picked.tag, picked.url)
                else UpdateStatus.UpToDate(current)
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (e: Throwable) {
                limited ?: UpdateStatus.Failed(context.localized(e.requestFailure() ?: R.string.update_parse_failed))
            }
        } ?: limited ?: UpdateStatus.Failed(context.localized(R.string.update_timeout))
    }

    /** Read optional panel data only from the repository, never a URL supplied in the JSON. */
    private suspend fun <T> panelFile(
        client: OkHttpClient, url: String, api: Boolean, limit: Long, parse: (String) -> T,
    ): T? = withContext(Dispatchers.IO) {
        withTimeoutOrNull(12_000) {
            try {
                client.get(url, api = api) {
                    if (!it.isSuccessful || it.body.contentLength() > limit) return@get null
                    // Also bound chunked and transparently decompressed responses.
                    val source = it.body.source()
                    if (source.request(limit + 1)) return@get null
                    parse(source.readByteArray().decodeToString(throwOnInvalidSequence = true))
                }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Throwable) {
                null
            }
        }
    }

    suspend fun details(tag: String, client: OkHttpClient = http): ReleaseDetails? =
        panelFile(client, "$TAG_API/$tag", api = true, limit = 1024 * 1024L) { parseReleaseDetails(it, tag) }

    internal suspend fun notes(
        tag: String, page: ReleaseDetails?, client: OkHttpClient = http,
    ): Map<String, ReleaseNotes> {
        // A rate-limited API can leave the public attachment accessible.
        if (page?.hasNotes == false || !releaseTag.matches(tag)) return emptyMap()
        return panelFile(client, "$REPO_URL/releases/download/$tag/$NOTES_FILE", api = false, limit = 128 * 1024L) {
            parseReleaseNotes(it, tag)
        }.orEmpty()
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

    private suspend fun OkHttpClient.webReleases(previews: Boolean): List<ReleaseEntry> {
        if (previews) return get("$REPO_URL/releases.atom", api = false) {
            if (it.isSuccessful) parseFeed(it.body.string()) else emptyList()
        }
        // The redirect itself identifies the latest stable release.
        return get("$REPO_URL/releases/latest", api = false, followRedirects = false) { response ->
            if (!response.isRedirect) return@get emptyList()
            val location = response.header("Location")?.let(response.request.url::resolve)
            listOfNotNull(webRelease(location?.toString()))
        }
    }

    private val releaseTag = Regex("""v[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z]+(?:\.[0-9A-Za-z]+)*)?""")

    private fun webRelease(url: String?): ReleaseEntry? {
        val prefix = "$REPO_URL/releases/tag/"
        if (url == null || !url.startsWith(prefix)) return null
        val tag = url.removePrefix(prefix)
        if (!releaseTag.matches(tag)) return null
        return ReleaseEntry(tag, url, prerelease = '-' in tag, draft = false)
    }

    private const val ATOM = "http://www.w3.org/2005/Atom"

    private fun parseFeed(xml: String): List<ReleaseEntry> {
        require("<!DOCTYPE" !in xml)
        val parser = DocumentBuilderFactory.newInstance().apply { isNamespaceAware = true }.newDocumentBuilder()
        val feed = parser.parse(InputSource(xml.reader())).documentElement
        if (feed.namespaceURI != ATOM || feed.localName != "feed") return emptyList()

        fun Element.children(name: String) = (0 until childNodes.length).mapNotNull { childNodes.item(it) as? Element }
            .filter { it.namespaceURI == ATOM && it.localName == name }

        return feed.children("entry").mapNotNull { entry ->
            val link = entry.children("link").firstOrNull { it.getAttribute("rel") == "alternate" }
            val release = webRelease(link?.getAttribute("href")) ?: return@mapNotNull null
            // Bare tags also have release links, but their title is just the tag.
            val title = entry.children("title").firstOrNull()?.textContent?.trim().orEmpty()
            release.takeIf { title.isNotEmpty() && title != it.tag }
        }
    }

    private fun parseOne(o: JSONObject) = ReleaseEntry(
        tag = o.optString("tag_name").ifBlank { o.optString("name") },
        url = o.optString("html_url").ifBlank { "$REPO_URL/releases" },
        prerelease = o.optBoolean("prerelease", false),
        draft = o.optBoolean("draft", false),
    )

    private fun parseList(body: String): List<ReleaseEntry> {
        val arr = JSONArray(body)
        return (0 until arr.length()).mapNotNull { i ->
            runCatching { parseOne(arr.getJSONObject(i)) }.getOrNull()
        }
    }

    /**
     * 从若干发布里挑该提示哪一个。
     *
     * 不信任 GitHub 的返回顺序（按创建时间排，补发旧版本就会错位），一律按 SemVer 取最大者；
     * draft 永不参与；[includePrerelease] 为假时排除预发布。
     */
    fun pickLatest(entries: List<ReleaseEntry>, includePrerelease: Boolean): ReleaseEntry? {
        val picked = runCatching {
            semverPickLatest(
                entries.map { FfiReleaseCandidate(it.tag, it.url, it.prerelease, it.draft) },
                includePrerelease,
            )
        }.getOrNull() ?: return null
        return ReleaseEntry(
            tag = picked.tag,
            url = picked.url,
            prerelease = picked.prerelease,
            draft = picked.draft,
        )
    }

    /** SemVer 优先级比较：a > b 返回 true；正式版高于相同核心版本的预发布版。任一为空或格式无效一律返回 false。 */
    fun isNewer(a: String?, b: String?): Boolean {
        if (a.isNullOrBlank() || b.isNullOrBlank()) return false
        return runCatching { semverIsNewer(a, b) }.getOrDefault(false)
    }
}
