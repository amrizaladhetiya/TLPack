package com.amrizaladhetiya.tlpack.translate

import com.amrizaladhetiya.tlpack.core.SlangNaturalizer
import com.amrizaladhetiya.tlpack.core.isEffectivelyUnchanged
import com.amrizaladhetiya.tlpack.core.packDelimitedBatches
import com.amrizaladhetiya.tlpack.core.preprocessOcrTextForTranslation
import com.amrizaladhetiya.tlpack.core.splitDelimitedBatch
import com.amrizaladhetiya.tlpack.model.TranslationTone
import org.json.JSONArray
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import java.net.URLEncoder
import java.nio.charset.StandardCharsets

data class GoogleTranslateOutput(
    val text: String,
    val detectedLang: String?,
)

/**
 * Instant Free Mode translator (no API key required):
 * - 3-endpoint Google Translate POST failover with 60s per-endpoint HTTP 429 cooldown.
 * - English slang/idiom preprocessing + Indonesian tone-aware naturalizer & RPG glossary.
 * - Auto-skips Indonesian blocks when `response[2]` reports `"id"` / `"in"`.
 */
class GoogleFastTranslator {
    private enum class Endpoint(val label: String) {
        GOOGLEAPIS_GTX("translate.googleapis.com(gtx)"),
        GOOGLE_CHROME_EX("translate.google.com(dict-chrome-ex)"),
        CLIENTS5_CHROME_EX("clients5.google.com(dict-chrome-ex)"),
        ;

        fun buildUrl(sl: String, tl: String): String {
            val slEnc = urlEncode(sl)
            val tlEnc = urlEncode(tl)
            return when (this) {
                GOOGLEAPIS_GTX ->
                    "https://translate.googleapis.com/translate_a/single?client=gtx&sl=$slEnc&tl=$tlEnc&dt=t"
                GOOGLE_CHROME_EX ->
                    "https://translate.google.com/translate_a/single?client=dict-chrome-ex&sl=$slEnc&tl=$tlEnc&dt=t"
                CLIENTS5_CHROME_EX ->
                    "https://clients5.google.com/translate_a/t?client=dict-chrome-ex&sl=$slEnc&tl=$tlEnc"
            }
        }

        fun parse(body: String): GoogleTranslateOutput =
            when (this) {
                GOOGLEAPIS_GTX, GOOGLE_CHROME_EX -> parseGoogleSingleResponse(body)
                CLIENTS5_CHROME_EX -> parseGoogleClients5Response(body)
            }
    }

    private val cooldownUntilMs = LongArray(Endpoint.entries.size)

    fun translateBatchBestEffort(
        texts: List<String>,
        sourceLang: String,
        targetLang: String,
        tone: TranslationTone,
    ): List<Result<String>> {
        if (texts.isEmpty()) return emptyList()

        val preprocessed = texts.map { raw ->
            val ocrClean = preprocessOcrTextForTranslation(raw)
            SlangNaturalizer.preprocessEnglishSlangAndIdioms(ocrClean, tone)
        }

        if (texts.size == 1) {
            return listOf(
                translateSinglePolished(texts[0], preprocessed[0], sourceLang, targetLang, tone),
            )
        }

        val subBatches = packDelimitedBatches(preprocessed, MAX_BATCH_CHARS, MAX_BATCH_ITEMS)
        val results = ArrayList<Result<String>>(texts.size)

        for (batch in subBatches) {
            val origSlice = texts.subList(batch.startIndex, batch.endIndexExclusive)
            val prepSlice = preprocessed.subList(batch.startIndex, batch.endIndexExclusive)

            if (origSlice.size == 1) {
                results.add(
                    translateSinglePolished(origSlice[0], prepSlice[0], sourceLang, targetLang, tone),
                )
                continue
            }

            val rawRes = runCatching { translateRaw(batch.payload, sourceLang, targetLang) }
            if (rawRes.isSuccess) {
                val output = rawRes.getOrThrow()
                if (isDetectedTargetLanguage(output.detectedLang, targetLang)) {
                    repeat(origSlice.size) { results.add(Result.success("")) }
                } else {
                    val parts = splitDelimitedBatch(output.text, origSlice.size)
                    if (parts != null) {
                        for (i in origSlice.indices) {
                            results.add(
                                Result.success(
                                    polishFastTranslation(origSlice[i], parts[i], targetLang, tone),
                                ),
                            )
                        }
                    } else {
                        for (i in origSlice.indices) {
                            results.add(
                                translateSinglePolished(
                                    origSlice[i],
                                    prepSlice[i],
                                    sourceLang,
                                    targetLang,
                                    tone,
                                ),
                            )
                        }
                    }
                }
            } else {
                for (i in origSlice.indices) {
                    results.add(
                        translateSinglePolished(
                            origSlice[i],
                            prepSlice[i],
                            sourceLang,
                            targetLang,
                            tone,
                        ),
                    )
                }
            }
        }

        return results
    }

    private fun translateSinglePolished(
        original: String,
        preprocessed: String,
        sourceLang: String,
        targetLang: String,
        tone: TranslationTone,
    ): Result<String> = runCatching {
        val output = translateRaw(preprocessed, sourceLang, targetLang)
        if (isDetectedTargetLanguage(output.detectedLang, targetLang)) {
            ""
        } else {
            polishFastTranslation(original, output.text, targetLang, tone)
        }
    }

    private fun orderedEndpoints(): List<Pair<Int, Endpoint>> {
        val now = System.currentTimeMillis()
        val healthy = mutableListOf<Pair<Int, Endpoint>>()
        val cooled = mutableListOf<Pair<Int, Endpoint>>()
        synchronized(cooldownUntilMs) {
            Endpoint.entries.forEachIndexed { idx, ep ->
                if (now < cooldownUntilMs[idx]) {
                    cooled.add(idx to ep)
                } else {
                    healthy.add(idx to ep)
                }
            }
        }
        healthy.addAll(cooled)
        return healthy
    }

    private fun markRateLimited(idx: Int) {
        synchronized(cooldownUntilMs) {
            cooldownUntilMs[idx] = System.currentTimeMillis() + RATE_LIMIT_COOLDOWN_MS
        }
    }

    private fun translateRaw(
        text: String,
        sourceLang: String,
        targetLang: String,
    ): GoogleTranslateOutput {
        val formBody = "q=${urlEncode(text)}".toByteArray(StandardCharsets.UTF_8)
        var lastErr: Exception? = null

        for ((idx, endpoint) in orderedEndpoints()) {
            val conn = (URL(endpoint.buildUrl(sourceLang, targetLang)).openConnection() as HttpURLConnection)
            try {
                conn.requestMethod = "POST"
                conn.connectTimeout = TIMEOUT_MS
                conn.readTimeout = TIMEOUT_MS
                conn.doOutput = true
                conn.setRequestProperty("Content-Type", "application/x-www-form-urlencoded; charset=UTF-8")
                conn.setRequestProperty("Accept", "application/json, text/plain, */*")
                conn.setRequestProperty("Accept-Language", "en-US,en;q=0.9,id;q=0.8")
                conn.setRequestProperty("User-Agent", USER_AGENT)

                conn.outputStream.use { it.write(formBody) }
                val status = conn.responseCode
                val body = readResponseBody(conn, status in 200..299)

                if (status == 429) {
                    markRateLimited(idx)
                    lastErr = IOException("${endpoint.label} HTTP 429")
                    continue
                }
                if (status !in 200..299) {
                    lastErr = IOException("${endpoint.label} HTTP $status")
                    continue
                }

                return endpoint.parse(body)
            } catch (e: Exception) {
                lastErr = e
            } finally {
                conn.disconnect()
            }
        }

        throw lastErr ?: IOException("Semua endpoint Google Translate gagal.")
    }

    companion object {
        private const val TIMEOUT_MS = 10_000
        private const val RATE_LIMIT_COOLDOWN_MS = 60_000L
        private const val MAX_BATCH_CHARS = 900
        private const val MAX_BATCH_ITEMS = 10
        private const val USER_AGENT =
            "Mozilla/5.0 (Linux; Android 14; Mobile) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36"

        fun polishFastTranslation(
            original: String,
            translated: String,
            targetLang: String,
            tone: TranslationTone,
        ): String {
            val polished = if (targetLang.equals("id", ignoreCase = true)) {
                SlangNaturalizer.naturalizeIndonesianWithTone(translated, tone)
            } else {
                translated.trim()
            }
            return if (isEffectivelyUnchanged(original, polished)) "" else polished
        }

        fun isDetectedTargetLanguage(detectedLang: String?, targetLang: String): Boolean {
            val detBase = detectedLang?.trim()?.lowercase()?.split('-', '_')?.firstOrNull().orEmpty()
            val targetBase = targetLang.trim().lowercase().split('-', '_').firstOrNull().orEmpty()
            if (detBase.isEmpty() || targetBase.isEmpty()) return false
            return if (targetBase == "id") {
                detBase == "id" || detBase == "in"
            } else {
                detBase == targetBase
            }
        }

        fun parseGoogleSingleResponse(body: String): GoogleTranslateOutput {
            val root = JSONArray(body)
            val segments = root.optJSONArray(0)
                ?: throw IOException("Google Translate response missing segments array")

            val combined = StringBuilder()
            for (i in 0 until segments.length()) {
                val seg = segments.optJSONArray(i) ?: continue
                val piece = seg.optString(0, "")
                if (piece.isNotEmpty() && !seg.isNull(0)) {
                    combined.append(piece)
                }
            }
            if (combined.isEmpty() && segments.length() > 0) {
                throw IOException("Google Translate returned empty translated segments")
            }

            val detected = if (root.length() > 2 && !root.isNull(2)) {
                root.optString(2, "").trim().takeIf { it.isNotEmpty() }
            } else {
                null
            }
            return GoogleTranslateOutput(combined.toString(), detected)
        }

        fun parseGoogleClients5Response(body: String): GoogleTranslateOutput {
            val arr = JSONArray(body)
            val combined = StringBuilder()
            var detected: String? = null

            for (i in 0 until arr.length()) {
                val item = arr.opt(i)
                when (item) {
                    is String -> combined.append(item)
                    is JSONArray -> {
                        if (item.length() > 0 && !item.isNull(0)) {
                            combined.append(item.optString(0, ""))
                        }
                        if (detected == null && item.length() > 1 && !item.isNull(1)) {
                            detected = item.optString(1, "").trim().takeIf { it.isNotEmpty() }
                        }
                    }
                }
            }

            if (combined.isEmpty()) {
                throw IOException("clients5 Google response contained no translated text")
            }
            return GoogleTranslateOutput(combined.toString(), detected)
        }

        private fun urlEncode(value: String): String =
            URLEncoder.encode(value, StandardCharsets.UTF_8.name()).replace("+", "%20")

        private fun readResponseBody(conn: HttpURLConnection, isSuccess: Boolean): String {
            val stream = (if (isSuccess) conn.inputStream else conn.errorStream) ?: return ""
            return stream.bufferedReader(StandardCharsets.UTF_8).use { it.readText() }
        }
    }
}
