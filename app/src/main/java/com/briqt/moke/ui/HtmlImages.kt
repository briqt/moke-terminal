package com.briqt.moke.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.briqt.moke.R
import com.briqt.moke.core.uniffi.PageImage
import java.net.URLDecoder
import java.util.UUID
import java.util.concurrent.Semaphore
import kotlin.time.Duration.Companion.seconds
import kotlin.time.TimeSource
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withTimeoutOrNull

/** Decode path components exactly once. A plus is literal outside the query string. */
internal fun relativeImagePath(prefix: String, encodedPath: String): String? {
    if (!encodedPath.startsWith(prefix) || encodedPath.length > 6144) return null
    val parts = encodedPath.removePrefix(prefix).split('/', limit = 17)
    if (parts.size > 16) return null
    return parts.map { raw ->
        val part = try {
            URLDecoder.decode(raw.replace("+", "%2B"), "UTF-8")
        } catch (_: IllegalArgumentException) {
            return null
        }
        if (part.isEmpty() || part == "." || part == ".." ||
            part.any { it.isISOControl() || it in "/\\:%\uFFFD" }) return null
        part
    }.joinToString("/")
}

/** WebView may intercept before fetch metadata is added. Accept is a hint a script can forge. */
internal fun imageRequest(method: String, headers: Map<String, String>): Boolean {
    if (method != "GET") return false
    fun header(name: String) = headers.entries.firstOrNull { it.key.equals(name, ignoreCase = true) }?.value
    val dest = header("Sec-Fetch-Dest")
    if (dest != null && !dest.equals("image", true)) return false
    return header("Accept")?.trimStart()?.startsWith("image/", true) ?: (dest != null)
}

internal data class MissingImages(val count: Int = 0, val names: Map<String, Int> = emptyMap())

/** One budget per document revision, including script-initiated reloads. */
internal class HtmlImages(
    private val viewer: UUID = UUID.randomUUID(),
    private val clock: TimeSource = TimeSource.Monotonic,
    private val read: suspend (String, UInt) -> PageImage,
) {
    val prefix = "/$viewer-${UUID.randomUUID()}/"
    val document = "${prefix}index.html"
    val url = UNTRUSTED_SANDBOX_ORIGIN + document
    val failures = MutableStateFlow(MissingImages())
    private val lifetime = SupervisorJob()
    private val slots = Semaphore(64)
    private val serial = Mutex()
    private var remaining = 20_000_000u
    private var time = 60.seconds
    private var attempts = 128

    fun close() = lifetime.cancel()

    // The synchronous WebView callback must not wait for a queue slot.
    fun intercept(path: String, allowed: Boolean, image: Boolean) = try {
        runBlocking(lifetime) { load(path, allowed, image) }
    } catch (_: CancellationException) { null }

    private suspend fun fetch(path: String): PageImage = serial.withLock {
        if (remaining == 0u || attempts == 0 || time <= 0.seconds) return PageImage.Unavailable(0u)
        val start = clock.markNow()
        val answer = try {
            withTimeoutOrNull(minOf(time, 20.seconds)) { read(path, remaining) }
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            null
        }
        // The kernel returns ordinary file refusals as values. Stop on a lost connection or a timeout.
        if (answer == null) {
            attempts = 0
            return PageImage.Unavailable(0u)
        }
        time -= start.elapsedNow()
        attempts--
        remaining -= when (answer) {
            is PageImage.Ready -> answer.bytes.size.toUInt()
            is PageImage.Unavailable -> answer.spent
            else -> 0u
        }
        answer
    }

    suspend fun load(encoded: String, allowed: Boolean, image: Boolean): PageImage.Ready? {
        if (!lifetime.isActive || encoded == "/favicon.ico") return null
        if (encoded.startsWith("/$viewer-") && !encoded.startsWith(prefix)) return null
        val path = if (allowed) relativeImagePath(prefix, encoded) else null
        val result = when {
            path == null -> PageImage.Blocked
            !image -> PageImage.Unsupported
            !slots.tryAcquire() -> PageImage.Unavailable(0u)
            else -> try { fetch(path) } finally { slots.release() }
        }
        if (!lifetime.isActive) return null
        val reason = when (result) {
            is PageImage.Ready -> null
            is PageImage.Unavailable -> R.string.viewer_local_unavailable
            PageImage.Blocked -> R.string.viewer_local_path
            PageImage.Limit -> R.string.viewer_local_limit
            PageImage.Unsupported -> R.string.viewer_local_unsupported
        }
        val name = (path ?: encoded.removePrefix(prefix).takeLast(2048)).filterNot {
            it.isISOControl() || it.category == CharCategory.FORMAT || it in "\u2028\u2029"
        }.ifEmpty { "/" }
        failures.update { old ->
            val (count, names) = old
            when {
                reason == null -> if (name in names) MissingImages(count - 1, names - name) else old
                name in names -> old.copy(names = names + (name to reason))
                names.size == 100 -> old.copy(count = count + 1)
                else -> MissingImages(count + 1, names + (name to reason))
            }
        }
        return result as? PageImage.Ready
    }
}

@Composable
internal fun HtmlImageNotice(images: HtmlImages) {
    val failures by images.failures.collectAsState()
    if (failures.count == 0) return
    var expanded by remember { mutableStateOf(false) }
    val title = pluralStringResource(R.plurals.viewer_local_missing, failures.count, failures.count)
    TextButton(onClick = { expanded = true }, modifier = Modifier.fillMaxWidth()) { Text(title) }
    if (expanded) MokeDialog(
        onDismissRequest = { expanded = false },
        title = { Text(title) },
        text = {
            LazyColumn(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                items(failures.names.entries.toList()) { (name, reason) ->
                    Column {
                        Text(name, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
                        Text(stringResource(reason), style = MaterialTheme.typography.bodySmall, maxLines = 1)
                    }
                }
            }
        },
        confirmButton = { TextButton(onClick = { expanded = false }) { Text(stringResource(R.string.action_ok)) } },
    )
}
