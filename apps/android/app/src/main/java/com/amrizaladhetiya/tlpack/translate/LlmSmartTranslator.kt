package com.amrizaladhetiya.tlpack.translate

import com.amrizaladhetiya.tlpack.core.extractJsonArraySlice
import com.amrizaladhetiya.tlpack.core.isEffectivelyUnchanged
import com.amrizaladhetiya.tlpack.core.preprocessOcrTextForTranslation
import com.amrizaladhetiya.tlpack.model.AiProviderPreset
import com.amrizaladhetiya.tlpack.model.TranslationTone
import org.json.JSONArray
import org.json.JSONObject
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import java.nio.charset.StandardCharsets

/**
 * Free OpenAI-compatible AI translator supporting Groq (`llama-3.3-70b-versatile`) and
 * Google Gemini (`gemini-2.5-flash`) with tone-aware EN -> ID manga/game/article prompts.
 */
class LlmSmartTranslator {
    fun translateBatch(
        texts: List<String>,
        provider: AiProviderPreset,
        apiKey: String,
        tone: TranslationTone,
        targetLang: String = "id",
    ): List<String> {
        if (texts.isEmpty()) return emptyList()
        val endpoint = endpointUrlFor(provider)
            ?: throw IllegalStateException("Mode Instan tidak menggunakan endpoint LLM.")
        val model = provider.defaultModel
            ?: throw IllegalStateException("Model default tidak tersedia untuk ${provider.label}.")
        val cleanedKey = apiKey.trim()
        if (cleanedKey.isEmpty()) {
            throw IllegalStateException("API key ${provider.label} masih kosong.")
        }

        val preprocessed = JSONArray()
        for (raw in texts) {
            preprocessed.put(preprocessOcrTextForTranslation(raw))
        }

        val systemPrompt = buildEnToIdSystemPrompt(tone, targetLang)
        val temperature = if (tone == TranslationTone.CASUAL) 0.3 else 0.15

        val messages = JSONArray()
            .put(JSONObject().put("role", "system").put("content", systemPrompt))
            .put(JSONObject().put("role", "user").put("content", preprocessed.toString()))

        val payload = JSONObject()
            .put("model", model)
            .put("temperature", temperature)
            .put("messages", messages)
            .toString()
            .toByteArray(StandardCharsets.UTF_8)

        val conn = (URL(endpoint).openConnection() as HttpURLConnection)
        try {
            conn.requestMethod = "POST"
            conn.connectTimeout = TIMEOUT_MS
            conn.readTimeout = TIMEOUT_MS
            conn.doOutput = true
            conn.setRequestProperty("Content-Type", "application/json; charset=UTF-8")
            conn.setRequestProperty("Accept", "application/json")
            conn.setRequestProperty("Authorization", "Bearer $cleanedKey")

            conn.outputStream.use { it.write(payload) }
            val status = conn.responseCode
            val stream = (if (status in 200..299) conn.inputStream else conn.errorStream)
            val body = stream?.bufferedReader(StandardCharsets.UTF_8)?.use { it.readText() }.orEmpty()

            if (status == 401 || status == 403) {
                throw IOException("${provider.label} menolak API key (HTTP $status). Periksa kembali key.")
            }
            if (status == 429) {
                throw IOException("${provider.label} mencapai batas gratis sementara (HTTP 429).")
            }
            if (status !in 200..299) {
                val snippet = body.take(140).replace('\n', ' ')
                throw IOException("${provider.label} HTTP $status: $snippet")
            }

            val parsed = parseCompletionArray(body, texts.size)
            return parsed.mapIndexed { idx, translated ->
                val trimmed = translated.trim()
                if (trimmed.isEmpty() || isEffectivelyUnchanged(texts[idx], trimmed)) {
                    ""
                } else {
                    trimmed
                }
            }
        } finally {
            conn.disconnect()
        }
    }

    companion object {
        private const val TIMEOUT_MS = 14_000

        const val SLANG_TEST_SENTENCE: String =
            "Wait, are you out of your mind?! No way we're beating this boss without healing flasks."

        fun endpointUrlFor(provider: AiProviderPreset): String? =
            when (provider) {
                AiProviderPreset.INSTANT -> null
                AiProviderPreset.GROQ -> "https://api.groq.com/openai/v1/chat/completions"
                AiProviderPreset.GEMINI ->
                    "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions"
            }

        fun buildEnToIdSystemPrompt(tone: TranslationTone, targetLang: String = "id"): String {
            if (!targetLang.equals("id", ignoreCase = true)) {
                return "You are an expert game and manga localizer translating English into natural $targetLang. " +
                    "Translate meaning and slang naturally. If an element is already in $targetLang, return \"\". " +
                    "Return ONLY a valid JSON array of strings with the exact same length and order as input."
            }

            return when (tone) {
                TranslationTone.CASUAL ->
                    "Anda adalah lokalisator profesional fansub manga & game RPG dari Bahasa Inggris ke Bahasa Indonesia yang santai, luwes, ekspresif, dan manusiawi.\n" +
                        "Input berupa array JSON blok teks dari satu layar.\n" +
                        "Aturan wajib:\n" +
                        "1. Terjemahkan MAKNA, NUANSA, SARKASME, dan EMOSI secara natural (JANGAN terjemahkan kata per kata seperti mesin!).\n" +
                        "2. Pahami bahasa gaul/slang modern, idiom manga, dan istilah internet (mis. 'out of your mind' -> 'sudah gila', 'no way' -> 'mustahil/nggak mungkin', 'we're cooked' -> 'kita tamat', 'my bad' -> 'maaf salahku', 'piece of cake' -> 'gampang banget', 'for real/no cap' -> 'seriusan/nggak bohong', 'give me a break' -> 'yang bener aja', 'wtf', 'nvm', 'tbh', 'idk') menjadi bahasa percakapan Indonesia yang enak dibaca.\n" +
                        "3. Gunakan gaya percakapan akrab (aku/kamu) untuk dialog manga/game, dan perbaiki salah spasi/tanda hubung ringan dari OCR bila maknanya jelas.\n" +
                        "4. Pertahankan istilah game umum yang lazim dipakai gamer Indonesia (HP, MP, Mana, Cooldown, Crit, Buff, Debuff, Stun, Damage, Skill, Passive, Ultimate, Boss, Respawn, Checkpoint, Flask, Potion, Quest, Loot, Build, Nerf, Aggro, DPS, Tank, Healer, NPC, GG, AFK).\n" +
                        "5. PENTING: Jika suatu elemen SUDAH berbahasa Indonesia (atau hanya nama/simbol yang tidak perlu diterjemahkan), kembalikan string kosong \"\" untuk elemen itu.\n" +
                        "6. Kembalikan HANYA array JSON string yang valid dengan panjang dan urutan PERSIS SAMA dengan input. Tanpa penjelasan atau markdown."

                TranslationTone.POLISHED ->
                    "Anda adalah penerjemah profesional artikel, berita, dokumentasi, dan bacaan dari Bahasa Inggris ke Bahasa Indonesia yang jernih, mengalir, akurat, dan rapi.\n" +
                        "Input berupa array JSON blok teks dari satu layar.\n" +
                        "Aturan wajib:\n" +
                        "1. Terjemahkan makna dan idiom secara kontekstual dan enak dibaca dalam Bahasa Indonesia baku-komunikatif (tidak kaku/literal dan tidak memakai singkatan gaul berlebihan).\n" +
                        "2. Pertahankan istilah teknis & game yang lazim dikenal dalam bahasa aslinya (HP, MP, Mana, Cooldown, Crit, Buff, Debuff, Skill, Boss, Checkpoint, Flask, Quest, Loot, Build, DPS, NPC, API, GPU, dll.).\n" +
                        "3. Perbaiki salah spasi/tanda hubung ringan akibat OCR bila maknanya jelas.\n" +
                        "4. PENTING: Jika suatu elemen SUDAH berbahasa Indonesia, kembalikan string kosong \"\" untuk elemen itu.\n" +
                        "5. Kembalikan HANYA array JSON string yang valid dengan panjang dan urutan PERSIS SAMA dengan input. Tanpa penjelasan atau markdown."
            }
        }

        fun parseCompletionArray(body: String, expectedCount: Int): List<String> {
            val root = JSONObject(body)
            val choices = root.optJSONArray("choices")
                ?: throw IOException("Respons AI tidak memiliki field choices.")
            val firstChoice = choices.optJSONObject(0)
                ?: throw IOException("AI mengembalikan respons kosong.")
            val message = firstChoice.optJSONObject("message")
                ?: throw IOException("AI tidak menyertakan message.")
            val content = message.optString("content", "")
            val slice = extractJsonArraySlice(content)
                ?: throw IOException("Respons AI tidak berisi array JSON yang valid.")

            val arr = JSONArray(slice)
            if (arr.length() != expectedCount) {
                throw IOException("AI mengembalikan ${arr.length()} item, diharapkan $expectedCount.")
            }

            return List(arr.length()) { idx ->
                if (arr.isNull(idx)) "" else arr.optString(idx, "")
            }
        }
    }
}
