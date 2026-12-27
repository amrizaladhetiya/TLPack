package com.amrizaladhetiya.tlpack.translate

import com.amrizaladhetiya.tlpack.core.DetectedBlockLanguage
import com.amrizaladhetiya.tlpack.core.TextBlock
import com.amrizaladhetiya.tlpack.core.TranslatedBlock
import com.amrizaladhetiya.tlpack.core.TranslationCache
import com.amrizaladhetiya.tlpack.core.TranslationCacheKey
import com.amrizaladhetiya.tlpack.core.detectBlockLanguage
import com.amrizaladhetiya.tlpack.core.isEffectivelyUnchanged
import com.amrizaladhetiya.tlpack.core.normalizeCacheText
import com.amrizaladhetiya.tlpack.model.AiProviderPreset
import com.amrizaladhetiya.tlpack.model.TranslationTone

data class ScreenTranslationResult(
    val blocks: List<TranslatedBlock>,
    val skippedIndonesian: Int,
    val skippedUnchanged: Int,
    val cacheHits: Int,
    val cacheMisses: Int,
    val fellBackToInstant: Boolean,
    val fallbackNote: String? = null,
)

/**
 * Shared process-wide translation coordinator combining bounded LRU caching,
 * Indonesian auto-skip, Instant Google Fast mode, and Groq/Gemini AI modes with seamless fallback.
 */
object TranslationEngine {
    private val cache = TranslationCache(maxCapacity = 2_000)
    private val fastTranslator = GoogleFastTranslator()
    private val smartTranslator = LlmSmartTranslator()

    fun cacheSize(): Int = cache.size()

    fun clearCache(): Int = cache.clear()

    fun testProviderKey(
        provider: AiProviderPreset,
        apiKey: String,
        tone: TranslationTone,
    ): Result<String> {
        if (!provider.isAi) {
            return Result.failure(IllegalArgumentException("Mode Instan tidak memerlukan API key."))
        }
        if (apiKey.trim().isEmpty()) {
            return Result.failure(
                IllegalArgumentException("API key ${provider.label} masih kosong. Tempel API key dulu."),
            )
        }
        return runCatching {
            val out = smartTranslator.translateBatch(
                texts = listOf(LlmSmartTranslator.SLANG_TEST_SENTENCE),
                provider = provider,
                apiKey = apiKey,
                tone = tone,
                targetLang = "id",
            )
            out.firstOrNull()?.takeIf { it.isNotBlank() }
                ?: throw IllegalStateException("AI mengembalikan hasil kosong.")
        }
    }

    fun translateBlocks(
        blocks: List<TextBlock>,
        provider: AiProviderPreset,
        apiKey: String,
        tone: TranslationTone,
        targetLang: String = "id",
    ): ScreenTranslationResult {
        if (blocks.isEmpty()) {
            return ScreenTranslationResult(
                blocks = emptyList(),
                skippedIndonesian = 0,
                skippedUnchanged = 0,
                cacheHits = 0,
                cacheMisses = 0,
                fellBackToInstant = false,
            )
        }

        val targetIsIndonesian = targetLang.equals("id", ignoreCase = true)
        var skippedIndonesian = 0
        val routedIndices = mutableListOf<Int>()
        val routedSourceHints = mutableListOf<String>()

        for (idx in blocks.indices) {
            val detected = detectBlockLanguage(blocks[idx].text)
            if (targetIsIndonesian && detected == DetectedBlockLanguage.INDONESIAN) {
                skippedIndonesian++
                continue
            }
            routedIndices.add(idx)
            routedSourceHints.add(
                if (detected == DetectedBlockLanguage.AMBIGUOUS_LATIN) "auto" else "en",
            )
        }

        if (routedIndices.isEmpty()) {
            return ScreenTranslationResult(
                blocks = emptyList(),
                skippedIndonesian = skippedIndonesian,
                skippedUnchanged = 0,
                cacheHits = 0,
                cacheMisses = 0,
                fellBackToInstant = false,
            )
        }

        val useAiInitially = provider.isAi && apiKey.trim().isNotEmpty()
        var fellBackToInstant = provider.isAi && !useAiInitially
        var fallbackNote: String? = if (fellBackToInstant) {
            "API key ${provider.label} kosong; memakai Mode Instan."
        } else {
            null
        }
        val activeProvider = if (useAiInitially) provider else AiProviderPreset.INSTANT

        val resolved = arrayOfNulls<String>(blocks.size)
        var cacheHits = 0
        var cacheMisses = 0

        val missOrigIndices = mutableListOf<Int>()
        val missKeys = mutableListOf<TranslationCacheKey>()
        val missTexts = mutableListOf<String>()
        val missHints = mutableListOf<String>()
        val missDedup = HashMap<TranslationCacheKey, Int>()
        val missTargets = mutableListOf<Pair<Int, Int>>() // (blockIdx, uniqueMissIdx)

        for (i in routedIndices.indices) {
            val blockIdx = routedIndices[i]
            val rawText = blocks[blockIdx].text
            val sourceHint = if (useAiInitially) "en" else routedSourceHints[i]
            val key = TranslationCacheKey(
                provider = activeProvider,
                tone = tone,
                sourceHint = sourceHint,
                targetLang = targetLang,
                normalizedText = normalizeCacheText(rawText),
            )
            val cached = cache.get(key)
            if (cached != null) {
                resolved[blockIdx] = cached
                cacheHits++
            } else {
                cacheMisses++
                val uniqueIdx = missDedup.getOrPut(key) {
                    val next = missTexts.size
                    missKeys.add(key)
                    missTexts.add(rawText)
                    missHints.add(sourceHint)
                    missOrigIndices.add(blockIdx)
                    next
                }
                missTargets.add(blockIdx to uniqueIdx)
            }
        }

        if (missTexts.isNotEmpty()) {
            val outcomes: List<Result<String>> = if (useAiInitially) {
                val aiAttempt = runCatching {
                    smartTranslator.translateBatch(missTexts, provider, apiKey, tone, targetLang)
                }
                if (aiAttempt.isSuccess) {
                    aiAttempt.getOrThrow().map { Result.success(it) }
                } else {
                    fellBackToInstant = true
                    fallbackNote = "${provider.label} gagal (${aiAttempt.exceptionOrNull()?.message}); fallback ke Instan."
                    translateMissesViaFast(missTexts, missHints, targetLang, tone)
                }
            } else {
                translateMissesViaFast(missTexts, missHints, targetLang, tone)
            }

            val finalMissValues = Array(missTexts.size) { "" }
            for (uIdx in missTexts.indices) {
                val outcome = outcomes.getOrNull(uIdx)
                if (outcome != null && outcome.isSuccess) {
                    val translated = outcome.getOrThrow()
                    finalMissValues[uIdx] = translated
                    val cacheKey = if (fellBackToInstant && useAiInitially) {
                        missKeys[uIdx].copy(provider = AiProviderPreset.INSTANT)
                    } else {
                        missKeys[uIdx]
                    }
                    cache.put(cacheKey, translated)
                } else {
                    finalMissValues[uIdx] = "[!] ${missTexts[uIdx]}"
                }
            }

            for ((blockIdx, uIdx) in missTargets) {
                resolved[blockIdx] = finalMissValues[uIdx]
            }
        }

        val rendered = mutableListOf<TranslatedBlock>()
        var skippedUnchanged = 0

        for (idx in blocks.indices) {
            val text = resolved[idx]?.trim() ?: continue
            if (text.isEmpty()) {
                skippedUnchanged++
                continue
            }
            if (!text.startsWith("[!]") && isEffectivelyUnchanged(blocks[idx].text, text)) {
                skippedUnchanged++
                continue
            }
            rendered.add(TranslatedBlock(original = blocks[idx], translatedText = text))
        }

        return ScreenTranslationResult(
            blocks = rendered,
            skippedIndonesian = skippedIndonesian,
            skippedUnchanged = skippedUnchanged,
            cacheHits = cacheHits,
            cacheMisses = cacheMisses,
            fellBackToInstant = fellBackToInstant,
            fallbackNote = fallbackNote,
        )
    }

    private fun translateMissesViaFast(
        missTexts: List<String>,
        missHints: List<String>,
        targetLang: String,
        tone: TranslationTone,
    ): List<Result<String>> {
        val out = MutableList<Result<String>>(missTexts.size) { Result.success("") }
        for (sl in listOf("en", "auto")) {
            val bucketIndices = missHints.indices.filter { missHints[it] == sl }
            if (bucketIndices.isEmpty()) continue
            val bucketTexts = bucketIndices.map { missTexts[it] }
            val bucketResults = fastTranslator.translateBatchBestEffort(
                texts = bucketTexts,
                sourceLang = sl,
                targetLang = targetLang,
                tone = tone,
            )
            bucketIndices.forEachIndexed { localIdx, globalIdx ->
                out[globalIdx] = bucketResults.getOrElse(localIdx) {
                    Result.failure(IllegalStateException("empty result"))
                }
            }
        }
        return out
    }
}
