package com.amrizaladhetiya.tlpack.model

/**
 * Indonesian translation tone preset shared with the Windows TLPack Dashboard.
 */
enum class TranslationTone(
    val key: String,
    val label: String,
) {
    CASUAL("santai", "Santai (Manga & Game)"),
    POLISHED("rapi", "Rapi (Artikel)"),
    ;

    companion object {
        fun fromKey(raw: String?): TranslationTone =
            when (raw?.trim()?.lowercase()) {
                "rapi", "polished", "formal", "artikel" -> POLISHED
                else -> CASUAL
            }
    }
}

/**
 * 100% free translation engine presets matching TLPack Windows v1.0.
 */
enum class AiProviderPreset(
    val key: String,
    val label: String,
    val consoleUrl: String?,
    val defaultModel: String?,
) {
    INSTANT("instant", "Instan (Tanpa Key)", null, null),
    GROQ(
        "groq",
        "AI Groq (Gratis)",
        "https://console.groq.com/keys",
        "llama-3.3-70b-versatile",
    ),
    GEMINI(
        "gemini",
        "AI Gemini (Gratis)",
        "https://aistudio.google.com/apikey",
        "gemini-2.5-flash",
    ),
    ;

    val isAi: Boolean
        get() = this != INSTANT

    companion object {
        fun fromKey(raw: String?): AiProviderPreset =
            when (raw?.trim()?.lowercase()) {
                "groq", "ai-groq" -> GROQ
                "gemini", "ai-gemini" -> GEMINI
                else -> INSTANT
            }
    }
}

/**
 * Masks an API key safely for UI display (matches Rust `mask_api_key`).
 */
fun maskApiKey(key: String): String {
    val trimmed = key.trim()
    if (trimmed.isEmpty()) return ""
    if (trimmed.length <= 8) return "••••••••"
    return "${trimmed.take(4)}••••${trimmed.takeLast(4)}"
}

/**
 * Cleans pasted clipboard text into a valid API key, or returns `null` if invalid.
 */
fun sanitizeClipboardApiKey(raw: String?): String? {
    val cleaned = raw?.trim()?.replace("\r", "")?.replace("\n", "")?.trim() ?: return null
    if (cleaned.length < 12) return null
    if (cleaned.any { it.isWhitespace() }) return null
    return cleaned
}

/**
 * Computes the horizontal snap target (`left` or `right` edge) for the floating bubble
 * based on whether the bubble center lies on the left or right half of the screen.
 */
fun computeSnapEdgeX(
    currentX: Int,
    bubbleWidth: Int,
    screenWidth: Int,
    edgeMarginPx: Int,
): Int {
    val safeRight = (screenWidth - bubbleWidth - edgeMarginPx).coerceAtLeast(edgeMarginPx)
    val bubbleCenterX = currentX + (bubbleWidth / 2)
    return if (bubbleCenterX < screenWidth / 2) edgeMarginPx else safeRight
}
