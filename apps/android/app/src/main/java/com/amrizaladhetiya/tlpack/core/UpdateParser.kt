package com.amrizaladhetiya.tlpack.core

import org.json.JSONArray
import java.util.Locale

/**
 * Semantic Version (`major.minor.patch`) supporting tags like `android-v1.1.0`, `v1.1.0`,
 * or `1.0.2-stage2`.
 */
data class SemVer(
    val major: Int,
    val minor: Int,
    val patch: Int,
) : Comparable<SemVer> {
    override fun compareTo(other: SemVer): Int {
        if (major != other.major) return major.compareTo(other.major)
        if (minor != other.minor) return minor.compareTo(other.minor)
        return patch.compareTo(other.patch)
    }

    fun displayString(): String = "$major.$minor.$patch"

    companion object {
        fun parse(raw: String?): SemVer? {
            if (raw.isNullOrBlank()) return null
            val trimmed = raw.trim()
            val stripped = when {
                trimmed.startsWith("android-v", ignoreCase = true) -> trimmed.substring(9)
                trimmed.startsWith("android-", ignoreCase = true) -> trimmed.substring(8)
                trimmed.startsWith("v", ignoreCase = true) -> trimmed.substring(1)
                else -> trimmed
            }
            val core = stripped.substringBefore('-').substringBefore('+').trim()
            val parts = core.split('.')
            if (parts.size < 2 || parts.size > 3) return null
            val major = parts[0].toIntOrNull() ?: return null
            val minor = parts[1].toIntOrNull() ?: return null
            val patch = if (parts.size == 3) parts[2].toIntOrNull() ?: return null else 0
            if (major < 0 || minor < 0 || patch < 0) return null
            return SemVer(major, minor, patch)
        }
    }
}

/**
 * Metadata for a newer TLPack Android release parsed from GitHub Releases API.
 */
data class AndroidReleaseInfo(
    val tagName: String,
    val version: SemVer,
    val htmlUrl: String,
    val notesSummary: String,
    val assetName: String,
    val downloadUrl: String,
    val assetSizeBytes: Long,
    val checksumsUrl: String?,
) {
    fun sizeMbLabel(): String {
        if (assetSizeBytes <= 0L) return ""
        val mb = assetSizeBytes.toDouble() / (1024.0 * 1024.0)
        return String.format(Locale.US, "%.1f MB", mb)
    }
}

/**
 * Pure-Kotlin parser for GitHub Releases JSON and `SHA256SUMS-Android.txt` verification.
 */
object UpdateParser {
    /**
     * Finds the newest stable Android release (`android-vX.Y.Z`) strictly newer than
     * [currentVersion], ignoring drafts, pre-releases, and Windows-only `vX.Y.Z` tags.
     */
    fun parseLatestAndroidRelease(
        releasesJson: String,
        currentVersion: String,
        preferArm64: Boolean,
    ): AndroidReleaseInfo? {
        val current = SemVer.parse(currentVersion) ?: return null
        val arr = JSONArray(releasesJson)
        var best: AndroidReleaseInfo? = null

        for (i in 0 until arr.length()) {
            val rel = arr.optJSONObject(i) ?: continue
            if (rel.optBoolean("draft", false)) continue
            if (rel.optBoolean("prerelease", false)) continue

            val tag = rel.optString("tag_name", "").trim()
            if (!tag.startsWith("android-v", ignoreCase = true)) continue
            val ver = SemVer.parse(tag) ?: continue
            if (ver <= current) continue

            val assets = rel.optJSONArray("assets") ?: continue
            val chosen = selectAndroidApkAsset(assets, preferArm64) ?: continue

            var checksumsUrl: String? = null
            for (j in 0 until assets.length()) {
                val a = assets.optJSONObject(j) ?: continue
                val name = a.optString("name", "")
                if (name.equals("SHA256SUMS-Android.txt", ignoreCase = true)) {
                    val u = a.optString("browser_download_url", "")
                    if (u.startsWith("https://")) {
                        checksumsUrl = u
                        break
                    }
                }
            }

            val htmlUrl = rel.optString("html_url", "")
            val summary = summarizeReleaseBody(rel.optString("body", ""))

            val candidate = AndroidReleaseInfo(
                tagName = tag,
                version = ver,
                htmlUrl = htmlUrl,
                notesSummary = summary,
                assetName = chosen.name,
                downloadUrl = chosen.url,
                assetSizeBytes = chosen.sizeBytes,
                checksumsUrl = checksumsUrl,
            )

            if (best == null || candidate.version > best.version) {
                best = candidate
            }
        }

        return best
    }

    private data class AssetChoice(val name: String, val url: String, val sizeBytes: Long)

    private fun selectAndroidApkAsset(assets: JSONArray, preferArm64: Boolean): AssetChoice? {
        val order = if (preferArm64) listOf("arm64", "universal", "any") else listOf("universal", "any")
        for (mode in order) {
            for (i in 0 until assets.length()) {
                val a = assets.optJSONObject(i) ?: continue
                val name = a.optString("name", "").trim()
                val lower = name.lowercase(Locale.US)
                if (!lower.endsWith(".apk")) continue
                val matches = when (mode) {
                    "arm64" -> lower.contains("arm64")
                    "universal" -> lower.contains("universal")
                    else -> true
                }
                if (!matches) continue
                val url = a.optString("browser_download_url", "").trim()
                if (!url.startsWith("https://")) continue
                val size = a.optLong("size", 0L)
                return AssetChoice(name, url, size)
            }
        }
        return null
    }

    private fun summarizeReleaseBody(body: String): String {
        for (rawLine in body.lines()) {
            val trimmed = rawLine.trim()
            if (trimmed.isEmpty() ||
                trimmed.startsWith("#") ||
                trimmed.startsWith(">") ||
                trimmed.startsWith("```")
            ) {
                continue
            }
            val cleaned = trimmed
                .trimStart('-', '*', '•', ' ')
                .replace("**", "")
                .replace("`", "")
                .replace(Regex("\\s+"), " ")
                .trim()
            if (cleaned.length >= 8) {
                return if (cleaned.length > 120) cleaned.take(117) + "..." else cleaned
            }
        }
        return "Pembaruan & perbaikan terbaru TLPack Android tersedia."
    }

    /**
     * Parses a 64-char lowercase SHA-256 hex digest for [assetName] from `SHA256SUMS-Android.txt`.
     */
    fun parseSha256ForAsset(sumsText: String, assetName: String): String? {
        val target = assetName.trim().lowercase(Locale.US)
        for (line in sumsText.lines()) {
            val parts = line.trim().split(Regex("\\s+"))
            if (parts.size < 2) continue
            val hash = parts[0].trim()
            val file = parts[1].trimStart('*').lowercase(Locale.US)
            if (file == target && hash.length == 64 && hash.all { it.isHexDigit() }) {
                return hash.lowercase(Locale.US)
            }
        }
        return null
    }

    private fun Char.isHexDigit(): Boolean =
        this in '0'..'9' || this in 'a'..'f' || this in 'A'..'F'
}
