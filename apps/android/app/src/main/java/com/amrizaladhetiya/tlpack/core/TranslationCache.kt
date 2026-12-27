package com.amrizaladhetiya.tlpack.core

import com.amrizaladhetiya.tlpack.model.AiProviderPreset
import com.amrizaladhetiya.tlpack.model.TranslationTone

/**
 * Unique delimiter token used between blocks in batched Google Translate POST requests.
 */
const val BATCH_DELIMITER_TOKEN: String = "⟦987654⟧"

data class TranslationCacheKey(
    val provider: AiProviderPreset,
    val tone: TranslationTone,
    val sourceHint: String,
    val targetLang: String,
    val normalizedText: String,
)

/**
 * Thread-safe bounded in-memory LRU cache (`maxCapacity = 2_000`) preventing repeat network calls
 * for identical dialogue boxes, RPG tooltips, or re-scanned pages.
 */
class TranslationCache(private val maxCapacity: Int = 2_000) {
    private val map = object : LinkedHashMap<TranslationCacheKey, String>(64, 0.75f, true) {
        override fun removeEldestEntry(
            eldest: MutableMap.MutableEntry<TranslationCacheKey, String>?,
        ): Boolean = size > maxCapacity
    }

    @Synchronized
    fun get(key: TranslationCacheKey): String? = map[key]

    @Synchronized
    fun put(key: TranslationCacheKey, value: String) {
        if (maxCapacity <= 0) return
        map[key] = value
    }

    @Synchronized
    fun clear(): Int {
        val count = map.size
        map.clear()
        return count
    }

    @Synchronized
    fun size(): Int = map.size
}

data class DelimitedBatch(
    val startIndex: Int,
    val endIndexExclusive: Int,
    val payload: String,
)

/**
 * Packs text blocks into sub-batches constrained by character length and item count.
 */
fun packDelimitedBatches(
    texts: List<String>,
    maxChars: Int = 900,
    maxItems: Int = 10,
): List<DelimitedBatch> {
    if (texts.isEmpty()) return emptyList()

    val separator = "\n$BATCH_DELIMITER_TOKEN\n"
    val charLimit = maxChars.coerceAtLeast(128)
    val itemLimit = maxItems.coerceAtLeast(1)
    val batches = mutableListOf<DelimitedBatch>()
    var start = 0

    while (start < texts.size) {
        var end = start
        val payload = StringBuilder()

        while (end < texts.size && (end - start) < itemLimit) {
            val piece = texts[end]
            val extra = if (end == start) piece.length else separator.length + piece.length
            if (end > start && payload.length + extra > charLimit) break
            if (end > start) payload.append(separator)
            payload.append(piece)
            end++
        }

        batches.add(DelimitedBatch(start, end, payload.toString()))
        start = end
    }

    return batches
}

/**
 * Splits a batched Google Translate response back into `expectedCount` blocks.
 */
fun splitDelimitedBatch(translated: String, expectedCount: Int): List<String>? {
    if (expectedCount == 0) return emptyList()
    if (expectedCount == 1) return listOf(translated.trim())

    val normalized = translated
        .replace("⟦ 987654 ⟧", BATCH_DELIMITER_TOKEN)
        .replace("⟦987654 ⟧", BATCH_DELIMITER_TOKEN)
        .replace("⟦ 987654⟧", BATCH_DELIMITER_TOKEN)

    if (!normalized.contains(BATCH_DELIMITER_TOKEN)) return null
    val parts = normalized.split(BATCH_DELIMITER_TOKEN).map { it.trim() }
    return if (parts.size == expectedCount) parts else null
}

/**
 * Extracts a JSON array substring `[...]` from an LLM completion (stripping optional markdown fences).
 */
fun extractJsonArraySlice(raw: String): String? {
    val trimmed = raw.trim()
    val unfenced = if (trimmed.startsWith("```")) {
        val afterFirstLine = trimmed.indexOf('\n').let { idx ->
            if (idx >= 0) trimmed.substring(idx + 1) else trimmed.removePrefix("```")
        }
        val endFence = afterFirstLine.lastIndexOf("```")
        if (endFence >= 0) afterFirstLine.substring(0, endFence).trim() else afterFirstLine.trim()
    } else {
        trimmed
    }

    val start = unfenced.indexOf('[')
    val end = unfenced.lastIndexOf(']')
    if (start < 0 || end <= start) return null
    return unfenced.substring(start, end + 1)
}
