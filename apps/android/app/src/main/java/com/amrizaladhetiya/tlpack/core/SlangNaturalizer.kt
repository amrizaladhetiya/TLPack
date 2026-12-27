package com.amrizaladhetiya.tlpack.core

import com.amrizaladhetiya.tlpack.model.TranslationTone

/**
 * Faithful Kotlin port of `crates/core/src/slang.rs`:
 * - Rewrites English manga/game slang & idioms before Fast Mode translation.
 * - Repairs stiff literal Indonesian phrases, preserves RPG gamer terminology,
 *   and adapts pronoun register (`Santai` vs `Rapi`) sentence-aware.
 */
object SlangNaturalizer {
    private val IDIOM_PRE_RULES: List<Pair<String, String>> = listOf(
        "you have got to be kidding me" to "are you seriously joking with me",
        "you gotta be kidding me" to "are you seriously joking with me",
        "are you kidding me" to "are you joking with me",
        "are you out of your mind" to "have you lost your mind",
        "out of your mind" to "completely crazy",
        "out of my mind" to "completely crazy",
        "out of his mind" to "completely crazy",
        "out of her mind" to "completely crazy",
        "out of their mind" to "completely crazy",
        "ain't no way" to "there is absolutely no chance",
        "no way we're" to "there is no chance we are",
        "no way we are" to "there is no chance we are",
        "no way you're" to "there is no chance you are",
        "no way you are" to "there is no chance you are",
        "no way i'm" to "there is no chance I am",
        "no way" to "impossible",
        "what the hell" to "what on earth",
        "what the heck" to "what on earth",
        "give me a break" to "oh come on, stop joking",
        "piece of cake" to "very easy",
        "hang in there" to "stay strong and don't give up",
        "cut it out" to "stop doing that",
        "knock it off" to "stop doing that",
        "you're cooked" to "you are doomed",
        "you are cooked" to "you are doomed",
        "we're cooked" to "we are doomed",
        "we are cooked" to "we are doomed",
        "i'm cooked" to "I am doomed",
        "i am cooked" to "I am doomed",
        "he's cooked" to "he is doomed",
        "she's cooked" to "she is doomed",
        "they're cooked" to "they are doomed",
        "my bad" to "sorry, my fault",
        "for real" to "seriously",
        "no cap" to "honestly, not lying",
        "screw this" to "forget this",
        "screw that" to "forget that",
        "screw it" to "forget it",
        "damn it" to "curse it",
        "dammit" to "curse it",
        "hold on" to "wait a moment",
        "watch out" to "be careful",
        "freaking out" to "panicking",
        "freaked out" to "panicked",
        "freak out" to "panic",
        "messed up the timing" to "missed the timing",
        "mess up the timing" to "miss the timing",
        "messing up" to "ruining",
        "messed up" to "ruined",
        "mess up" to "ruin",
        "get lost" to "go away",
        "fair enough" to "that makes sense",
        "makes sense" to "is logical",
        "make sense" to "be logical",
        "to be honest" to "honestly",
        "not gonna lie" to "honestly",
        "not going to lie" to "honestly",
    )

    private val ABBREV_RULES: List<Pair<String, String>> = listOf(
        "wtf" to "what on earth",
        "nvm" to "never mind",
        "tbh" to "honestly",
        "ngl" to "honestly",
        "idk" to "I don't know",
        "imo" to "in my opinion",
        "imho" to "in my opinion",
        "brb" to "I will be right back",
        "fr" to "seriously",
    )

    private val CASUAL_IDIOM_POST_RULES: List<Pair<String, String>> = listOf(
        "kehilangan akal sehatmu" to "sudah gila",
        "kehilangan akal sehat Anda" to "sudah gila",
        "kehilangan akal sehat" to "sudah gila",
        "keluar dari pikiranmu" to "sudah gila",
        "keluar dari pikiran Anda" to "sudah gila",
        "sepotong kue" to "gampang banget",
        "sangat mudah" to "gampang banget",
        "kita dimasak" to "kita tamat",
        "kami dimasak" to "kita tamat",
        "kita sudah hancur" to "kita tamat",
        "kami sudah hancur" to "kita tamat",
        "kita hancur" to "kita tamat",
        "kami hancur" to "kita tamat",
        "kami ditakdirkan" to "kita tamat",
        "kita ditakdirkan" to "kita tamat",
        "Anda ditakdirkan" to "kamu tamat",
        "kamu ditakdirkan" to "kamu tamat",
        "saya ditakdirkan" to "aku tamat",
        "aku ditakdirkan" to "aku tamat",
        "Anda dimasak" to "kamu tamat",
        "kamu dimasak" to "kamu tamat",
        "beri aku istirahat" to "yang benar saja",
        "beri saya istirahat" to "yang benar saja",
        "tanpa topi" to "serius, nggak bohong",
        "jujur saja, tidak berbohong" to "serius, nggak bohong",
        "merusak waktunya" to "salah timing",
        "melewatkan waktunya" to "salah timing",
        "ketinggalan waktunya" to "salah timing",
        "gagal mengatur waktu" to "salah timing",
        "salahku gan" to "salahku, bro",
        "kesalahan saya gan" to "salahku, bro",
        "kesalahan saya, gan" to "salahku, bro",
        "maaf, kesalahan saya" to "maaf, salahku",
        "maaf kesalahan saya" to "maaf, salahku",
        "kesalahan saya" to "salahku",
        "kutuk itu" to "sialan",
        "terkutuklah" to "sialan",
        "sialan itu" to "sialan",
        "lupakan ini" to "masa bodoh lah",
        "berhenti melakukan itu" to "udah hentikan",
        "tetap kuat dan jangan menyerah" to "bertahanlah, jangan menyerah",
        "itu logis" to "masuk akal",
        "adalah logis" to "masuk akal",
        "apa di bumi" to "apa-apaan sih",
        "apa sih di bumi" to "apa-apaan sih",
    )

    private val POLISHED_IDIOM_POST_RULES: List<Pair<String, String>> = listOf(
        "apakah kamu sudah gila" to "apakah Anda kehilangan akal sehat",
        "keluar dari pikiran Anda" to "kehilangan akal sehat",
        "keluar dari pikiranmu" to "kehilangan akal sehat",
        "melewatkan waktunya" to "meleset dari waktunya",
        "merusak waktunya" to "mengacaukan waktunya",
        "sepotong kue" to "sangat mudah",
        "kita dimasak" to "kita dalam bahaya besar",
        "kami dimasak" to "kita dalam bahaya besar",
        "kami ditakdirkan" to "kita dalam bahaya besar",
        "kita ditakdirkan" to "kita dalam bahaya besar",
        "Anda ditakdirkan" to "Anda dalam kesulitan besar",
        "saya ditakdirkan" to "saya dalam kesulitan besar",
        "Anda dimasak" to "Anda dalam kesulitan besar",
        "beri saya istirahat" to "sudahlah, jangan bercanda",
        "beri aku istirahat" to "sudahlah, jangan bercanda",
        "tanpa topi" to "jujur saja",
        "kutuk itu" to "sial sekali",
        "itu logis" to "itu masuk akal",
        "adalah logis" to "masuk akal",
        "apa di bumi" to "apa sebenarnya",
    )

    private val GAME_GLOSSARY: List<Pair<String, String>> = listOf(
        "mengisi kembali nyawa" to "memulihkan HP",
        "mengisi ulang nyawa" to "memulihkan HP",
        "waktu pendinginan keterampilan" to "cooldown skill",
        "pendinginan keterampilan" to "cooldown skill",
        "masa pendinginan keterampilan" to "cooldown skill",
        "waktu pendinginan skill" to "cooldown skill",
        "masa pendinginan skill" to "cooldown skill",
        "waktu pendinginan" to "cooldown",
        "masa pendinginan" to "cooldown",
        "poin keterampilan pasif" to "poin skill pasif",
        "keterampilan pasif" to "skill pasif",
        "keterampilan pamungkas" to "skill ultimate",
        "kemampuan pamungkas" to "skill ultimate",
        "pohon keterampilan" to "skill tree",
        "poin keterampilan" to "poin skill",
        "poin kesehatan" to "HP",
        "bilah kesehatan" to "bar HP",
        "labu penyembuhan" to "flask penyembuh",
        "labu penyembuh" to "flask penyembuh",
        "botol penyembuh" to "flask penyembuh",
        "botol penyembuhan" to "flask penyembuh",
        "labu kehidupan" to "flask HP",
        "labu mana" to "flask mana",
        "ramuan penyembuh" to "potion penyembuh",
        "termos Anda" to "flask Anda",
        "termos kamu" to "flask kamu",
        "dan termos" to "dan flask",
        "pos pemeriksaan" to "checkpoint",
        "titik pemeriksaan" to "checkpoint",
        "kerusakan fisik" to "damage fisik",
        "kerusakan sihir" to "damage sihir",
        "kerusakan magis" to "damage sihir",
        "kerusakan api" to "damage api",
        "kerusakan es" to "damage es",
        "kerusakan petir" to "damage petir",
        "kerusakan racun" to "damage racun",
        "kerusakan kritis" to "damage crit",
        "serangan kritis" to "crit",
        "peluang kritis" to "peluang crit",
        "tingkat kritis" to "crit rate",
        "pengaturan waktunya" to "timing-nya",
        "pengaturan waktu" to "timing",
        "bos ini" to "boss ini",
        "melawan bos" to "melawan boss",
        "mengalahkan bos" to "mengalahkan boss",
        "pertarungan bos" to "pertarungan boss",
        "efek pingsan" to "efek stun",
        "terkena pingsan" to "terkena stun",
        "barang jarahan" to "loot",
        "hasil jarahan" to "loot",
        "hidup kembali di" to "respawn di",
        "muncul kembali di" to "respawn di",
        "keterampilan" to "skill",
    )

    private val CASUAL_PHRASES: List<Pair<String, String>> = listOf(
        "apakah anda" to "apa kamu",
        "apakah kamu" to "apa kamu",
        "milik anda" to "punyamu",
        "diri anda sendiri" to "dirimu sendiri",
        "diri anda" to "dirimu",
        "tidak ada peluang kita" to "mana mungkin kita",
        "tidak ada peluang kami" to "mana mungkin kita",
        "tidak mungkin kita" to "mana mungkin kita",
        "tidak mungkin aku" to "mana mungkin aku",
        "tidak mungkin kamu" to "mana mungkin kamu",
        "sama sekali tidak ada peluang" to "mustahil banget",
        "tunggu sebentar" to "tunggu dulu",
        "apakah kamu serius bercanda dengan aku" to "kamu serius bercanda sama aku",
        "apakah kamu bercanda dengan aku" to "kamu bercanda sama aku",
        "dengan aku" to "sama aku",
        "dengan kamu" to "sama kamu",
    )

    fun preprocessEnglishSlangAndIdioms(text: String, tone: TranslationTone): String {
        var s = normalizeCacheText(text)
        for ((from, to) in IDIOM_PRE_RULES) {
            s = replacePhraseCaseInsensitive(s, from, to)
        }
        for ((from, to) in ABBREV_RULES) {
            s = replaceAbbrevSentenceAware(s, from, to)
        }
        if (tone == TranslationTone.CASUAL) {
            s = replacePhraseCaseInsensitive(s, "oh come on, stop joking", "come on, seriously")
        }
        return cleanupPunctuationSpacing(s)
    }

    fun naturalizeIndonesianWithTone(text: String, tone: TranslationTone): String {
        var s = normalizeCacheText(text)
        val postRules = when (tone) {
            TranslationTone.CASUAL -> CASUAL_IDIOM_POST_RULES
            TranslationTone.POLISHED -> POLISHED_IDIOM_POST_RULES
        }
        for ((from, to) in postRules) {
            s = replacePhraseCaseInsensitive(s, from, to)
        }
        for ((from, to) in GAME_GLOSSARY) {
            s = replacePhraseCaseInsensitive(s, from, to)
        }
        if (tone == TranslationTone.CASUAL) {
            for ((from, to) in CASUAL_PHRASES) {
                s = replacePhraseCaseInsensitive(s, from, to)
            }
            s = replacePronounSentenceAware(s, "anda", "kamu", "Kamu")
            s = replacePronounSentenceAware(s, "saya", "aku", "Aku")
        }
        return cleanupPunctuationSpacing(s)
    }

    private fun replacePhraseCaseInsensitive(
        input: String,
        needle: String,
        replacement: String,
    ): String {
        if (needle.isEmpty()) return input
        val needleLower = needle.lowercase()
        val inputLower = input.lowercase()
        if (inputLower.length != input.length) {
            return input.replace(needle, replacement, ignoreCase = true)
        }

        val out = StringBuilder(input.length + 16)
        var cursor = 0
        while (cursor < input.length) {
            val pos = inputLower.indexOf(needleLower, cursor)
            if (pos < 0) {
                out.append(input, cursor, input.length)
                break
            }
            val end = pos + needleLower.length
            val beforeOk = pos == 0 || !input[pos - 1].isLetterOrDigit()
            val afterOk = end == input.length || !input[end].isLetterOrDigit()
            out.append(input, cursor, pos)
            if (beforeOk && afterOk) {
                val matched = input.substring(pos, end)
                val hasLetters = matched.any { it.isLetter() }
                val allUpper = hasLetters && matched.all { !it.isLetter() || it.isUpperCase() }
                when {
                    allUpper -> out.append(replacement.uppercase())
                    matched.firstOrNull()?.isUpperCase() == true &&
                        replacement.firstOrNull()?.isLowerCase() == true -> {
                        out.append(replacement.replaceFirstChar { it.uppercase() })
                    }
                    else -> out.append(replacement)
                }
            } else {
                out.append(input, pos, end)
            }
            cursor = end
        }
        return out.toString()
    }

    private fun replacePronounSentenceAware(
        text: String,
        fromLower: String,
        lowerTo: String,
        capTo: String,
    ): String {
        val lowerText = text.lowercase()
        if (!lowerText.contains(fromLower)) return text

        val out = StringBuilder(text.length)
        var cursor = 0
        while (cursor < text.length) {
            val pos = lowerText.indexOf(fromLower, cursor)
            if (pos < 0) {
                out.append(text, cursor, text.length)
                break
            }
            val end = pos + fromLower.length
            val beforeOk = pos == 0 || !text[pos - 1].isLetterOrDigit()
            val afterOk = end == text.length || !text[end].isLetterOrDigit()
            if (beforeOk && afterOk) {
                out.append(text, cursor, pos)
                val atSentenceStart = isSentenceStart(text.substring(0, pos))
                out.append(if (atSentenceStart) capTo else lowerTo)
            } else {
                out.append(text, cursor, end)
            }
            cursor = end
        }
        return out.toString()
    }

    private fun replaceAbbrevSentenceAware(
        text: String,
        fromLower: String,
        replacement: String,
    ): String {
        val lowerText = text.lowercase()
        if (!lowerText.contains(fromLower)) return text

        val out = StringBuilder(text.length + 16)
        var cursor = 0
        while (cursor < text.length) {
            val pos = lowerText.indexOf(fromLower, cursor)
            if (pos < 0) {
                out.append(text, cursor, text.length)
                break
            }
            val end = pos + fromLower.length
            val beforeOk = pos == 0 || !text[pos - 1].isLetterOrDigit()
            val afterOk = end == text.length || !text[end].isLetterOrDigit()
            if (beforeOk && afterOk) {
                out.append(text, cursor, pos)
                if (isSentenceStart(text.substring(0, pos))) {
                    out.append(replacement.replaceFirstChar { it.uppercase() })
                } else {
                    out.append(replacement)
                }
            } else {
                out.append(text, cursor, end)
            }
            cursor = end
        }
        return out.toString()
    }

    private fun isSentenceStart(prefix: String): Boolean {
        val trimmed = prefix.trimEnd()
        if (trimmed.isEmpty()) return true
        val cleaned = trimmed.trimEnd('"', '\'', '“', '‘', '(', '[')
        if (cleaned.isEmpty()) return true
        return cleaned.last() in ".!?\n—:"
    }
}
