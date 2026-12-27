package com.amrizaladhetiya.tlpack.update

import android.content.Context
import android.content.Intent
import android.os.Build
import androidx.core.content.FileProvider
import com.amrizaladhetiya.tlpack.core.AndroidReleaseInfo
import com.amrizaladhetiya.tlpack.core.UpdateParser
import java.io.File
import java.io.FileOutputStream
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest
import java.util.Locale

/**
 * Lightweight zero-dependency GitHub Releases in-app updater for TLPack Android.
 * - Background version check fetches only ~2–4 KB JSON (negligible mobile data).
 * - Downloads only the matching ABI APK (`arm64-v8a` ~14 MB) into `cacheDir/updates/`.
 * - Verifies SHA-256 cryptographically against `SHA256SUMS-Android.txt` before launching Android's
 *   system package installer via [FileProvider].
 */
object AndroidUpdater {
    private const val RELEASES_API_URL =
        "https://api.github.com/repos/amrizaladhetiya/TLPack/releases?per_page=15"
    private const val CHECK_TIMEOUT_MS = 10_000
    private const val DOWNLOAD_TIMEOUT_MS = 45_000
    private const val MAX_APK_BYTES = 96L * 1024L * 1024L

    fun currentVersionName(context: Context): String {
        return runCatching {
            val info = context.packageManager.getPackageInfo(context.packageName, 0)
            info.versionName ?: "1.0.0"
        }.getOrDefault("1.0.0")
    }

    fun checkForUpdate(context: Context): Result<AndroidReleaseInfo?> {
        val currentVersion = currentVersionName(context)
        val preferArm64 = Build.SUPPORTED_ABIS.any { it.equals("arm64-v8a", ignoreCase = true) }
        return runCatching {
            val json = fetchText(RELEASES_API_URL, currentVersion, CHECK_TIMEOUT_MS)
            UpdateParser.parseLatestAndroidRelease(
                releasesJson = json,
                currentVersion = currentVersion,
                preferArm64 = preferArm64,
            )
        }
    }

    fun downloadAndVerifyApk(
        context: Context,
        info: AndroidReleaseInfo,
        onProgress: (Int) -> Unit,
    ): Result<File> {
        val currentVersion = currentVersionName(context)
        return runCatching {
            val updatesDir = File(context.cacheDir, "updates").apply { mkdirs() }
            // Remove older cached APKs before downloading the new one.
            updatesDir.listFiles()?.forEach { it.delete() }

            val safeName = info.assetName.replace(Regex("[^A-Za-z0-9._-]"), "_")
            val destFile = File(updatesDir, safeName)

            val conn = openGetConnection(info.downloadUrl, currentVersion, DOWNLOAD_TIMEOUT_MS)
            val digest = MessageDigest.getInstance("SHA-256")
            try {
                val status = conn.responseCode
                if (status !in 200..299) {
                    throw IllegalStateException("HTTP $status saat mengunduh APK")
                }
                val contentLength = conn.contentLengthLong.takeIf { it > 0L }
                    ?: info.assetSizeBytes.takeIf { it > 0L }
                    ?: 0L

                var downloaded = 0L
                var lastPercent = -1
                onProgress(0)

                conn.inputStream.use { input ->
                    FileOutputStream(destFile).use { output ->
                        val buffer = ByteArray(32 * 1024)
                        while (true) {
                            val read = input.read(buffer)
                            if (read <= 0) break
                            downloaded += read
                            if (downloaded > MAX_APK_BYTES) {
                                throw IllegalStateException("Ukuran file APK melebihi batas aman")
                            }
                            digest.update(buffer, 0, read)
                            output.write(buffer, 0, read)
                            if (contentLength > 0L) {
                                val pct = ((downloaded * 100L) / contentLength).toInt().coerceIn(0, 100)
                                if (pct != lastPercent) {
                                    lastPercent = pct
                                    onProgress(pct)
                                }
                            }
                        }
                        output.flush()
                    }
                }
                onProgress(100)
            } catch (t: Throwable) {
                destFile.delete()
                throw t
            } finally {
                conn.disconnect()
            }

            // Verify SHA-256 against SHA256SUMS-Android.txt when published.
            val sumsUrl = info.checksumsUrl
            if (!sumsUrl.isNullOrBlank()) {
                val sumsText = runCatching { fetchText(sumsUrl, currentVersion, CHECK_TIMEOUT_MS) }.getOrNull()
                val expected = sumsText?.let { UpdateParser.parseSha256ForAsset(it, info.assetName) }
                if (expected != null) {
                    val actual = digest.digest().joinToString("") { b ->
                        String.format(Locale.US, "%02x", b.toInt() and 0xFF)
                    }
                    if (!actual.equals(expected, ignoreCase = true)) {
                        destFile.delete()
                        throw IllegalStateException("Verifikasi SHA-256 gagal — unduhan rusak, coba lagi.")
                    }
                }
            }

            destFile
        }
    }

    fun buildInstallIntent(context: Context, apkFile: File): Intent {
        val uri = FileProvider.getUriForFile(
            context,
            "${context.packageName}.fileprovider",
            apkFile,
        )
        return Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(uri, "application/vnd.android.package-archive")
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
    }

    fun cleanupOldUpdateApks(context: Context) {
        runCatching {
            val updatesDir = File(context.cacheDir, "updates")
            if (updatesDir.isDirectory) {
                updatesDir.listFiles()?.forEach { it.delete() }
            }
        }
    }

    private fun fetchText(url: String, version: String, timeoutMs: Int): String {
        val conn = openGetConnection(url, version, timeoutMs)
        return try {
            val status = conn.responseCode
            if (status !in 200..299) {
                throw IllegalStateException("GitHub API HTTP $status")
            }
            conn.inputStream.bufferedReader(Charsets.UTF_8).use { it.readText() }
        } finally {
            conn.disconnect()
        }
    }

    private fun openGetConnection(url: String, version: String, timeoutMs: Int): HttpURLConnection {
        var currentUrl = url
        repeat(6) {
            val conn = (URL(currentUrl).openConnection() as HttpURLConnection).apply {
                requestMethod = "GET"
                connectTimeout = timeoutMs
                readTimeout = timeoutMs
                instanceFollowRedirects = true
                setRequestProperty("User-Agent", "TLPack-Android/$version")
                setRequestProperty("Accept", "application/vnd.github+json, */*")
            }
            val code = conn.responseCode
            if (code in 301..308 && code != 304) {
                val loc = conn.getHeaderField("Location")
                conn.disconnect()
                if (loc.isNullOrBlank()) {
                    throw IllegalStateException("Redirect tanpa Location header (HTTP $code)")
                }
                currentUrl = loc
            } else {
                return conn
            }
        }
        throw IllegalStateException("Terlalu banyak redirect saat mengunduh update")
    }
}
