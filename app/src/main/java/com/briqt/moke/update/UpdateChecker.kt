package com.briqt.moke.update

import android.content.Context
import com.briqt.moke.R
import com.briqt.moke.core.uniffi.CheckFailure
import com.briqt.moke.core.uniffi.CheckOutcome
import com.briqt.moke.core.uniffi.CheckStep
import com.briqt.moke.core.uniffi.NoAnswer
import com.briqt.moke.core.uniffi.ReleaseContents
import com.briqt.moke.core.uniffi.ReleaseNotes
import com.briqt.moke.core.uniffi.UpdateReply
import com.briqt.moke.core.uniffi.UpdateRequest
import com.briqt.moke.core.uniffi.checkStep
import com.briqt.moke.core.uniffi.contentsRequest
import com.briqt.moke.core.uniffi.isVersionNewer
import com.briqt.moke.core.uniffi.notesRequest
import com.briqt.moke.core.uniffi.releaseContents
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

/** Makes the requests about releases. What to ask, and what the answers mean, is up to the core, `moke-domain::update`. */
object UpdateChecker {
    const val REPO_URL = "https://github.com/briqt/moke-terminal"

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
        val replies = mutableListOf<UpdateReply>()
        fun step() = checkStep(current, includePrerelease, replies)
        val outcome = withTimeoutOrNull(12_000) {
            var next = step()
            while (next is CheckStep.Ask) {
                replies += client.reply(next.request)
                next = step()
            }
            (next as CheckStep.Done).outcome
        } ?: run {
            replies += UpdateReply.Missing(NoAnswer.TIMEOUT)
            (step() as CheckStep.Done).outcome
        }
        when (outcome) {
            CheckOutcome.Current -> UpdateStatus.UpToDate(current)
            is CheckOutcome.Newer -> UpdateStatus.Available(outcome.release.tag, outcome.release.page)
            is CheckOutcome.Failed -> UpdateStatus.Failed(
                when (val reason = outcome.reason) {
                    CheckFailure.NoReleases -> context.localized(R.string.update_none)
                    is CheckFailure.Server -> context.localized(R.string.sync_err_server, reason.status.toInt())
                    CheckFailure.Unreadable -> context.localized(R.string.update_parse_failed)
                    CheckFailure.Timeout -> context.localized(R.string.update_timeout)
                    CheckFailure.Certificate -> context.localized(R.string.sync_err_certificate)
                    CheckFailure.Network -> context.localized(R.string.sync_err_network)
                },
            )
        }
    }

    internal suspend fun contents(tag: String, client: OkHttpClient = http): ReleaseContents? =
        contentsRequest(tag)?.let { client.panelFile(it) }?.let { releaseContents(it, tag) }

    internal suspend fun notes(
        tag: String, contents: ReleaseContents?, language: String, client: OkHttpClient = http,
    ): ReleaseNotes? = notesRequest(tag, contents)?.let { client.panelFile(it) }?.let { releaseNotes(it, tag, language) }

    /** Reads what the panel can do without. */
    private suspend fun OkHttpClient.panelFile(request: UpdateRequest): String? = withContext(Dispatchers.IO) {
        (withTimeoutOrNull(12_000) { reply(request) } as? UpdateReply.Answer)?.takeIf { it.status.toInt() in 200..299 }?.text
    }

    private suspend fun OkHttpClient.reply(request: UpdateRequest): UpdateReply = try {
        get(request) {
            UpdateReply.Answer(
                it.code.toUShort(),
                when {
                    !request.follow -> if (it.isRedirect) it.header("Location")?.let(it.request.url::resolve)?.toString() else null
                    it.isSuccessful -> it.text(request.limit.toLong())
                    else -> null
                }.orEmpty(),
            )
        }
    } catch (cancelled: CancellationException) {
        throw cancelled
    } catch (e: Throwable) {
        UpdateReply.Missing(
            when (e.requestFailure()) {
                R.string.update_timeout -> NoAnswer.TIMEOUT
                R.string.sync_err_certificate -> NoAnswer.CERTIFICATE
                null -> NoAnswer.OTHER
                else -> NoAnswer.NETWORK
            },
        )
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

    // Cancel the call even if it is still waiting for headers or reading the body.
    private suspend fun <T> OkHttpClient.get(asked: UpdateRequest, read: (Response) -> T): T =
        suspendCancellableCoroutine { waiting ->
            val request = Request.Builder().url(asked.url).header("User-Agent", asked.userAgent)
            asked.accept?.let { request.header("Accept", it) }
            // A change of network may replace the system proxy selector.
            val selector = ProxySelector.getDefault()
            val client = newBuilder().followSslRedirects(false).followRedirects(asked.follow)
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

    /** SemVer 优先级比较：a > b 返回 true；正式版高于相同核心版本的预发布版。任一为空或格式无效一律返回 false。 */
    fun isNewer(a: String?, b: String?): Boolean {
        if (a.isNullOrBlank() || b.isNullOrBlank()) return false
        return runCatching { isVersionNewer(a, b) }.getOrDefault(false)
    }
}
