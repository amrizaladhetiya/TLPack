package com.amrizaladhetiya.tlpack.core

/**
 * Detected language classification for an individual [TextBlock] (`crates/core/src/translator.rs`).
 */
enum class DetectedBlockLanguage {
    INDONESIAN,
    ENGLISH,
    AMBIGUOUS_LATIN,
}

/**
 * Collapses internal whitespace runs and trims edges for cache normalization and cleaning.
 */
fun normalizeCacheText(text: String): String {
    val sb = StringBuilder(text.length)
    var prevWs = true
    for (ch in text) {
        if (ch.isWhitespace()) {
            if (!prevWs) {
                sb.append(' ')
                prevWs = true
            }
        } else {
            sb.append(ch)
            prevWs = false
        }
    }
    if (sb.isNotEmpty() && sb[sb.length - 1] == ' ') {
        sb.setLength(sb.length - 1)
    }
    return sb.toString()
}

private val TELEMETRY_LABELS = setOf(
    "gpu", "cpu", "mem", "ram", "vram", "fps", "lat", "latency", "ping", "ms",
    "drive", "disk", "shader", "shaders", "frametime", "temp", "fan", "pwr", "clk",
    "d3d11", "d3d12", "dx11", "dx12", "vulkan", "ogl", "wifi", "wi-fi", "volte",
    "lte", "5g", "4g", "4g+", "3g", "bat", "batt",
)

private val TELEMETRY_UNITS = setOf(
    "ms", "fps", "hz", "khz", "mhz", "ghz", "kb", "mb", "gb", "tb", "mib", "gib",
    "b/s", "kb/s", "mb/s", "gb/s", "kbps", "mbps", "gbps", "rpm", "w", "mw", "mv",
    "°c", "°f",
)

private val TELEMETRY_OCR_NOISE = setOf(
    "nia", "n/a", "na", "nla", "m/a", "iow", "omhz", "oghz", "oms", "ov", "ow", "oc",
    "flat", "ma", "nm", "am", "pm",
)

private val COMPOSITE_SUFFIXES = listOf(
    "ms", "fps", "mhz", "ghz", "khz", "hz", "mb/s", "kb/s", "gb/s", "kbps", "mbps",
    "mb", "gb", "kb", "tb", "gib", "mib", "%l", "°c", "°f", "oc", "c", "w", "rpm",
)

private val CLOCK_REGEX = Regex("""^\d{1,2}:\d{2}(:\d{2})?(\s*(am|pm))?$""", RegexOption.IGNORE_CASE)
private val BATTERY_OR_PERCENT_REGEX = Regex("""^\d{1,3}%$""")
private val MOBILE_NET_REGEX = Regex("""^(5g|4g\+?|3g|lte|h\+?|volte|vo\s*wifi|wi-?fi)$""", RegexOption.IGNORE_CASE)

/**
 * Returns `true` for gaming hardware HUD metrics (`FPS`, `MS`, `PING`, `GPU`, `CPU`, `MEM`, `MHz`,
 * `W`, `°C`, NVIDIA `FLAT MA NM`) as well as mobile status-bar clocks, battery %, and signal tags.
 */
fun isHardwareOrStatusHud(
    text: String,
    bounds: BoundingBox? = null,
    screenHeight: Float = 0f,
): Boolean {
    val trimmed = text.trim()
    if (trimmed.isEmpty() || trimmed.length > 120) return false

    if (CLOCK_REGEX.matches(trimmed) || BATTERY_OR_PERCENT_REGEX.matches(trimmed)) {
        return true
    }
    if (MOBILE_NET_REGEX.matches(trimmed)) {
        return true
    }

    // Top 4.5% of phone screen is the Android status bar: discard short status-bar artifacts
    // like clock/battery/carrier chips without touching real article titles lower down.
    if (bounds != null && screenHeight > 0f && bounds.bottom <= screenHeight * 0.045f) {
        if (trimmed.length <= 16) return true
    }

    if (trimmed.any { it.isLetter() && it.code > 127 }) {
        return false
    }

    val rawTokens = trimmed
        .split(' ', '\t', '\n', '\r', ':', ',', ';', '(', ')', '[', ']', '|', '"', '\'', '•', '·')
        .map { it.trim('.', '-', '+', '~', '°', '¯') }
        .filter { it.isNotEmpty() }

    if (rawTokens.isEmpty()) return false

    var hasTelemetrySignal = false
    var prevWasNumber = false
    var prevWasLabel = false

    for (idx in rawTokens.indices) {
        val lower = rawTokens[idx].lowercase()
        val nextLower = rawTokens.getOrNull(idx + 1)?.lowercase()

        if (lower in TELEMETRY_LABELS) {
            hasTelemetrySignal = true
            prevWasNumber = false
            prevWasLabel = true
            continue
        }

        if (lower in TELEMETRY_UNITS && (lower.length >= 2 || prevWasNumber)) {
            hasTelemetrySignal = true
            prevWasNumber = false
            prevWasLabel = false
            continue
        }

        if (prevWasNumber && lower in setOf("oc", "c", "f", "gi", "g")) {
            hasTelemetrySignal = true
            prevWasNumber = false
            prevWasLabel = false
            continue
        }

        if ((lower == "hem" || lower == "em") && nextLower != null && isNumericOrOcrZero(nextLower)) {
            hasTelemetrySignal = true
            prevWasNumber = false
            prevWasLabel = true
            continue
        }

        if (isCompositeTelemetryToken(lower)) {
            hasTelemetrySignal = true
            prevWasNumber = false
            prevWasLabel = false
            continue
        }

        if (isPureNumberToken(lower) ||
            (lower == "o" && (prevWasLabel || (nextLower != null && nextLower in TELEMETRY_UNITS)))
        ) {
            prevWasNumber = true
            prevWasLabel = false
            continue
        }

        if (lower.any { it.isDigit() }) {
            prevWasNumber = true
            prevWasLabel = false
            continue
        }

        if (lower in TELEMETRY_OCR_NOISE) {
            prevWasNumber = false
            prevWasLabel = false
            continue
        }

        if (lower.length == 1 && lower[0] in 'a'..'z') {
            prevWasNumber = false
            prevWasLabel = false
            continue
        }

        return false
    }

    return hasTelemetrySignal
}

private fun isPureNumberToken(token: String): Boolean {
    val cleaned = token.trimEnd('%')
    return cleaned.isNotEmpty() &&
        cleaned.all { it.isDigit() || it in ".,/-:" } &&
        cleaned.any { it.isDigit() }
}

private fun isNumericOrOcrZero(token: String): Boolean =
    isPureNumberToken(token) || token == "o"

private fun isCompositeTelemetryToken(token: String): Boolean {
    if (!token.any { it.isDigit() }) return false
    for (suffix in COMPOSITE_SUFFIXES) {
        if (token.endsWith(suffix) && token.length > suffix.length) {
            val prefix = token.dropLast(suffix.length)
            if (prefix.any { it.isDigit() } &&
                (prefix.all { it.isDigit() || it in ".,%" } ||
                    prefix.startsWith("gpu") ||
                    prefix.startsWith("cpu") ||
                    prefix.startsWith("mem"))
            ) {
                return true
            }
        }
    }
    return token.startsWith("gpu") || token.startsWith("cpu") || token.startsWith("mem")
}

/**
 * Returns `true` when an OCR block contains meaningful translatable text (not HUD telemetry,
 * mobile status bar clock/battery, pure numbers, or isolated single ASCII characters).
 */
fun shouldTranslateText(
    text: String,
    bounds: BoundingBox? = null,
    screenHeight: Float = 0f,
): Boolean {
    val trimmed = text.trim()
    if (trimmed.isEmpty() || isHardwareOrStatusHud(trimmed, bounds, screenHeight)) {
        return false
    }

    var totalLetters = 0
    var hasNonAsciiLetter = false
    var hasMultiLetterWord = false
    var currentRun = 0

    for (ch in trimmed) {
        if (ch.isLetter()) {
            totalLetters++
            currentRun++
            if (currentRun >= 2) hasMultiLetterWord = true
            if (ch.code > 127) hasNonAsciiLetter = true
        } else {
            currentRun = 0
        }
    }

    if (totalLetters == 0) return false
    if (!hasNonAsciiLetter && !hasMultiLetterWord) return false
    return true
}

private val STRONG_INDONESIAN_WORDS = setOf(
    "yang", "dan", "tidak", "bisa", "dapat", "untuk", "dengan", "ini", "itu", "adalah",
    "harus", "kamu", "aku", "saya", "kita", "kami", "mereka", "kalau", "jika", "bukan",
    "atau", "pada", "dari", "dalam", "seperti", "sudah", "udah", "belum", "akan", "sedang",
    "lagi", "saja", "hanya", "juga", "tapi", "tetapi", "namun", "karena", "agar", "supaya",
    "ketika", "saat", "semua", "setiap", "banyak", "sedikit", "lebih", "sangat", "sekali",
    "paling", "banget", "gak", "nggak", "enggak", "tolong", "silakan", "terima", "kasih",
    "kembali", "masuk", "keluar", "buka", "tutup", "simpan", "hapus", "batal", "lanjut",
    "mulai", "selesai", "berhasil", "gagal", "tekan", "pilih", "bahasa", "layar", "teks",
    "terjemahan", "hasil", "otomatis", "terpasang", "jadi", "beneran", "ukuran", "aplikasi",
    "aplikasinya", "sekarang", "nanti", "dulu", "siapa", "kapan", "kenapa", "mengapa",
    "bagaimana", "gimana", "berapa", "punya", "tanpa", "oleh", "kepada", "tentang", "melalui",
    "menjadi", "membuat", "menggunakan", "memakai", "pakai", "muncul", "hilang", "tetap",
    "masih", "baru", "besar", "kecil", "cepat", "ringan", "tersebut", "seluruh", "langsung",
    "cukup", "lewat", "perlu", "bawah", "atas", "kanan", "kiri",
)

private val STRONG_ENGLISH_WORDS = setOf(
    "the", "and", "for", "with", "your", "you", "that", "this", "have", "has", "from",
    "are", "was", "were", "will", "would", "should", "could", "can", "not", "but", "they",
    "their", "them", "what", "when", "where", "who", "why", "how", "which", "into", "about",
    "after", "before", "between", "through", "however", "please", "there", "here", "been",
    "does", "did", "don", "just", "only", "very", "also", "more", "most", "some", "every",
    "never", "always",
)

private val ENGLISH_RPG_UI_WORDS = setOf(
    "press", "open", "close", "save", "load", "exit", "quit", "start", "continue", "options",
    "settings", "checkpoint", "checkpoints", "respawn", "attack", "defense", "damage", "health",
    "life", "flask", "flasks", "skill", "skills", "level", "quest", "inventory", "equipped",
    "active", "passive", "point", "points", "search", "find", "safety", "monsters", "gained",
    "replenish", "beware", "click", "select", "window", "screen", "file", "edit", "view",
    "help", "new", "conversation", "boss", "healing", "tap", "back", "next", "skip",
)

/**
 * Classifies a Latin text block as `INDONESIAN` (auto-skip), `ENGLISH`, or `AMBIGUOUS_LATIN`.
 * Faithfully ported from `crates/core/src/translator.rs::detect_block_language`.
 */
fun detectBlockLanguage(text: String): DetectedBlockLanguage {
    val trimmed = text.trim()
    if (trimmed.isEmpty()) return DetectedBlockLanguage.AMBIGUOUS_LATIN

    val words = Regex("""[^\p{L}]+""")
        .split(trimmed)
        .filter { it.isNotEmpty() }
        .map { it.lowercase() }

    if (words.isEmpty()) return DetectedBlockLanguage.AMBIGUOUS_LATIN

    var idScore = 0
    var enScore = 0

    for (idx in words.indices) {
        val w = words[idx]
        when {
            w in STRONG_INDONESIAN_WORDS -> idScore += 2
            w == "mana" && idx > 0 && words[idx - 1] in setOf("di", "ke", "dari") -> idScore += 2
            isIndonesianMorphologicalWord(w) -> idScore += 1
        }

        when {
            w in STRONG_ENGLISH_WORDS -> enScore += 2
            w in ENGLISH_RPG_UI_WORDS -> enScore += 1
        }
    }

    if (idScore >= 3 && idScore > enScore) return DetectedBlockLanguage.INDONESIAN
    if (idScore >= 2 && enScore == 0 && words.size <= 6) return DetectedBlockLanguage.INDONESIAN
    if (enScore >= 2 && enScore >= idScore) return DetectedBlockLanguage.ENGLISH
    if (enScore >= 1 && idScore == 0) return DetectedBlockLanguage.ENGLISH
    return DetectedBlockLanguage.AMBIGUOUS_LATIN
}

private fun isIndonesianMorphologicalWord(w: String): Boolean {
    if (w.length < 6 || w in STRONG_ENGLISH_WORDS || w in ENGLISH_RPG_UI_WORDS) return false
    return w.endsWith("nya") ||
        w.endsWith("kan") ||
        w.endsWith("lah") ||
        w.startsWith("meng") ||
        w.startsWith("meny") ||
        (w.startsWith("peng") && w.endsWith("an")) ||
        (w.startsWith("ber") && w.endsWith("an")) ||
        (w.startsWith("ter") && w.length >= 7 && !w.startsWith("termo"))
}

/**
 * Returns `true` when `translated` is blank or effectively identical to `original`
 * (ignoring case, whitespace, and punctuation) so redundant boxes are skipped.
 */
fun isEffectivelyUnchanged(original: String, translated: String): Boolean {
    val t = translated.trim()
    if (t.isEmpty()) return true
    val sigA = original.filter { it.isLetterOrDigit() }.lowercase()
    val sigB = t.filter { it.isLetterOrDigit() }.lowercase()
    if (sigA.isEmpty() || sigB.isEmpty()) return true
    return sigA == sigB
}

/**
 * Cleans common OCR artifacts before sending English text to a translator.
 */
fun preprocessOcrTextForTranslation(text: String): String {
    var s = normalizeCacheText(text).replace('％', '%')
    s = rejoinSpacedHyphens(s)
    s = replaceWordExactBoundary(s, "Ifyou", "If you")
    s = replaceWordExactBoundary(s, "ifyou", "if you")
    s = replaceWordExactBoundary(s, "tothe", "to the")
    s = replaceWordExactBoundary(s, "ofthe", "of the")
    return cleanupPunctuationSpacing(s)
}

private fun rejoinSpacedHyphens(input: String): String {
    val out = StringBuilder(input.length)
    var i = 0
    while (i < input.length) {
        if (input[i] == '-' &&
            i > 0 &&
            i + 2 < input.length &&
            input[i - 1].isLetter() &&
            input[i + 1] == ' ' &&
            input[i + 2].isLowerCase()
        ) {
            i += 2
            continue
        }
        out.append(input[i])
        i++
    }
    return out.toString()
}

private fun replaceWordExactBoundary(input: String, needle: String, replacement: String): String {
    if (!input.contains(needle)) return input
    val sb = StringBuilder(input.length + 8)
    var cursor = 0
    while (cursor < input.length) {
        val pos = input.indexOf(needle, cursor)
        if (pos < 0) {
            sb.append(input, cursor, input.length)
            break
        }
        val end = pos + needle.length
        val beforeOk = pos == 0 || !input[pos - 1].isLetter()
        val afterOk = end == input.length || !input[end].isLetter()
        sb.append(input, cursor, pos)
        sb.append(if (beforeOk && afterOk) replacement else needle)
        cursor = end
    }
    return sb.toString()
}

/**
 * Cleans stray spaces around punctuation and quotation marks.
 */
fun cleanupPunctuationSpacing(input: String): String {
    val out = StringBuilder(input.length)
    for (i in input.indices) {
        val ch = input[i]
        if (ch == ' ') {
            val prev = if (out.isNotEmpty()) out[out.length - 1] else null
            val next = input.getOrNull(i + 1)
            if ((next != null && next in ",.!?;:)]}") || (prev != null && prev in "([{\"“「【")) {
                continue
            }
        }
        out.append(ch)
    }

    val stripped = out.toString().replace("\" ", "\"").replace(" \"", "\"")
    val fixed = StringBuilder(stripped.length)
    var insideQuote = false
    for (i in stripped.indices) {
        val ch = stripped[i]
        if (ch == '"') {
            if (!insideQuote) {
                if (i > 0 && stripped[i - 1] != ' ' && stripped[i - 1] !in "([{") {
                    fixed.append(' ')
                }
                fixed.append('"')
                insideQuote = true
            } else {
                fixed.append('"')
                if (i + 1 < stripped.length && stripped[i + 1].isLetterOrDigit()) {
                    fixed.append(' ')
                }
                insideQuote = false
            }
        } else {
            fixed.append(ch)
        }
    }
    return normalizeCacheText(fixed.toString())
}
