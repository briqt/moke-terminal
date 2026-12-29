package com.briqt.moke.update

import org.json.JSONArray
import org.json.JSONObject
import org.json.JSONTokener

/** What the update panel shows about one release. */
data class ReleaseDetails(val highlights: List<String>, val packageBytes: Long?, val hasNotes: Boolean = false) {
    /** Whether the release carries the file that can be installed from the app. */
    val hasPackage: Boolean get() = packageBytes != null
}

/** The one file of a release that is installed from within the app. */
internal fun releasePackageName(tag: String): String = "moke-terminal-$tag.apk"

internal fun releasePackageUrl(tag: String): String =
    "${UpdateChecker.REPO_URL}/releases/download/$tag/${releasePackageName(tag)}"

internal fun parseReleaseDetails(json: String, tag: String): ReleaseDetails {
    val release = JSONObject(json)
    val assets = release.optJSONArray("assets") ?: JSONArray()
    fun asset(name: String) = (0 until assets.length()).asSequence().mapNotNull { assets.optJSONObject(it) }
        .firstOrNull { it.optString("name") == name }
    return ReleaseDetails(
        highlights = releaseHighlights(if (release.isNull("body")) "" else release.optString("body")),
        packageBytes = asset(releasePackageName(tag))?.optLong("size"),
        hasNotes = asset(NOTES_FILE) != null,
    )
}

private val BULLET = Regex("""^[-*+]\s+(.+)$""")
private val MARKDOWN_LINK = Regex("""\[([^\]]*)]\([^)]*\)""")
private const val MAX_HIGHLIGHTS = 3

/** The list items a release's notes start with: those before the first heading, table or folded part. */
internal fun releaseHighlights(body: String): List<String> = body.lineSequence()
    .takeWhile { line -> line.trimStart().let { !it.startsWith('#') && !it.startsWith('|') && !it.startsWith("<details") } }
    .mapNotNull { BULLET.matchEntire(it.trimEnd())?.groupValues?.get(1) }
    .map { it.replace(MARKDOWN_LINK, "$1").replace("**", "").replace("`", "").trim() }
    .filter { it.isNotEmpty() }
    .take(MAX_HIGHLIGHTS)
    .toList()

internal const val NOTES_FILE = "release-notes.json"

internal data class ReleaseNotes(val highlights: List<String>, val sections: List<Section>) {
    data class Section(val title: String, val items: List<String>)
}

private fun JSONArray.lines(): List<String> = List(length()) { index ->
    (get(index) as String).also { require(it.isNotBlank()) }
}.also { require(it.isNotEmpty()) }

/** Keep each translation intact. An incomplete one falls back to the release page. */
internal fun parseReleaseNotes(json: String, tag: String): Map<String, ReleaseNotes> {
    val input = JSONTokener(json)
    val root = input.nextValue() as JSONObject
    require(input.nextClean() == '\u0000' && root.get("version") == tag.removePrefix("v"))
    val android = root.getJSONObject("platforms").getJSONObject("android")
    return buildMap {
        for (language in listOf("zh", "en")) {
            val part = android.optJSONObject(language) ?: continue
            val notes = runCatching {
                val highlights = part.getJSONArray("highlights").lines()
                require(highlights.size <= MAX_HIGHLIGHTS)
                val sections = part.getJSONArray("sections")
                ReleaseNotes(highlights, List(sections.length()) { index ->
                    val group = sections.getJSONObject(index)
                    val title = group.get("title") as String
                    require(title.isNotBlank())
                    ReleaseNotes.Section(title, group.getJSONArray("items").lines())
                })
            }.getOrNull() ?: continue
            put(language, notes)
        }
    }
}
