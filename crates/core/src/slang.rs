use crate::translator::{
    TranslationTone, cleanup_punctuation_spacing, normalize_cache_text,
    replace_phrase_case_insensitive,
};

/// Rewrites common English slang, manga/internet expressions, and idioms into clear,
/// translator-friendly phrasing BEFORE sending to Google Translate Fast Mode so the machine
/// translator captures the true conversational meaning instead of stiff literal wording.
pub fn preprocess_english_slang_and_idioms(text: &str, tone: TranslationTone) -> String {
    let mut s = normalize_cache_text(text);

    // Stage 1: Longest multi-word idioms & manga/game expressions first.
    const IDIOM_PRE_RULES: &[(&str, &str)] = &[
        ("you have got to be kidding me", "are you seriously joking with me"),
        ("you gotta be kidding me", "are you seriously joking with me"),
        ("are you kidding me", "are you joking with me"),
        ("are you out of your mind", "have you lost your mind"),
        ("out of your mind", "completely crazy"),
        ("out of my mind", "completely crazy"),
        ("out of his mind", "completely crazy"),
        ("out of her mind", "completely crazy"),
        ("out of their mind", "completely crazy"),
        ("ain't no way", "there is absolutely no chance"),
        ("no way we're", "there is no chance we are"),
        ("no way we are", "there is no chance we are"),
        ("no way you're", "there is no chance you are"),
        ("no way you are", "there is no chance you are"),
        ("no way i'm", "there is no chance I am"),
        ("no way", "impossible"),
        ("what the hell", "what on earth"),
        ("what the heck", "what on earth"),
        ("give me a break", "oh come on, stop joking"),
        ("piece of cake", "very easy"),
        ("hang in there", "stay strong and don't give up"),
        ("cut it out", "stop doing that"),
        ("knock it off", "stop doing that"),
        ("you're cooked", "you are doomed"),
        ("you are cooked", "you are doomed"),
        ("we're cooked", "we are doomed"),
        ("we are cooked", "we are doomed"),
        ("i'm cooked", "I am doomed"),
        ("i am cooked", "I am doomed"),
        ("he's cooked", "he is doomed"),
        ("she's cooked", "she is doomed"),
        ("they're cooked", "they are doomed"),
        ("my bad", "sorry, my fault"),
        ("for real", "seriously"),
        ("no cap", "honestly, not lying"),
        ("screw this", "forget this"),
        ("screw that", "forget that"),
        ("screw it", "forget it"),
        ("damn it", "curse it"),
        ("dammit", "curse it"),
        ("hold on", "wait a moment"),
        ("watch out", "be careful"),
        ("freaking out", "panicking"),
        ("freaked out", "panicked"),
        ("freak out", "panic"),
        ("messed up the timing", "missed the timing"),
        ("mess up the timing", "miss the timing"),
        ("messing up", "ruining"),
        ("messed up", "ruined"),
        ("mess up", "ruin"),
        ("get lost", "go away"),
        ("fair enough", "that makes sense"),
        ("makes sense", "is logical"),
        ("make sense", "be logical"),
        ("to be honest", "honestly"),
        ("not gonna lie", "honestly"),
        ("not going to lie", "honestly"),
    ];

    for &(from, to) in IDIOM_PRE_RULES {
        s = replace_phrase_case_insensitive(&s, from, to);
    }

    // Stage 2: Common internet/chat abbreviations (preserving gamer terms like GG & AFK!).
    const ABBREV_RULES: &[(&str, &str)] = &[
        ("wtf", "what on earth"),
        ("nvm", "never mind"),
        ("tbh", "honestly"),
        ("ngl", "honestly"),
        ("idk", "I don't know"),
        ("imo", "in my opinion"),
        ("imho", "in my opinion"),
        ("brb", "I will be right back"),
        ("fr", "seriously"),
    ];

    for &(from, to) in ABBREV_RULES {
        s = replace_abbrev_sentence_aware(&s, from, to);
    }

    // Casual tone gives extra expressive flair to informal exclamations.
    if tone == TranslationTone::Casual {
        s = replace_phrase_case_insensitive(&s, "oh come on, stop joking", "come on, seriously");
    }

    cleanup_punctuation_spacing(&s)
}

/// Applies Indonesian slang/idiom post-fixing, Indonesian RPG/gamer glossary normalization,
/// and tone styling (`Santai` for manga/game dialogue vs `Rapi` for articles & reading).
pub fn naturalize_indonesian_with_tone(text: &str, tone: TranslationTone) -> String {
    let mut s = normalize_cache_text(text);

    // 1. Repair literal machine translations of idioms (safety net even if text skipped stage 1).
    let idiom_post_rules: &[(&str, &str)] = match tone {
        TranslationTone::Casual => &[
            ("kehilangan akal sehatmu", "sudah gila"),
            ("kehilangan akal sehat Anda", "sudah gila"),
            ("kehilangan akal sehat", "sudah gila"),
            ("keluar dari pikiranmu", "sudah gila"),
            ("keluar dari pikiran Anda", "sudah gila"),
            ("sepotong kue", "gampang banget"),
            ("sangat mudah", "gampang banget"),
            ("kita dimasak", "kita tamat"),
            ("kami dimasak", "kita tamat"),
            ("kita sudah hancur", "kita tamat"),
            ("kami sudah hancur", "kita tamat"),
            ("kita hancur", "kita tamat"),
            ("kami hancur", "kita tamat"),
            ("kami ditakdirkan", "kita tamat"),
            ("kita ditakdirkan", "kita tamat"),
            ("Anda ditakdirkan", "kamu tamat"),
            ("kamu ditakdirkan", "kamu tamat"),
            ("saya ditakdirkan", "aku tamat"),
            ("aku ditakdirkan", "aku tamat"),
            ("Anda dimasak", "kamu tamat"),
            ("kamu dimasak", "kamu tamat"),
            ("beri aku istirahat", "yang benar saja"),
            ("beri saya istirahat", "yang benar saja"),
            ("tanpa topi", "serius, nggak bohong"),
            ("jujur saja, tidak berbohong", "serius, nggak bohong"),
            ("merusak waktunya", "salah timing"),
            ("melewatkan waktunya", "salah timing"),
            ("ketinggalan waktunya", "salah timing"),
            ("gagal mengatur waktu", "salah timing"),
            ("salahku gan", "salahku, bro"),
            ("kesalahan saya gan", "salahku, bro"),
            ("kesalahan saya, gan", "salahku, bro"),
            ("maaf, kesalahan saya", "maaf, salahku"),
            ("maaf kesalahan saya", "maaf, salahku"),
            ("kesalahan saya", "salahku"),
            ("kutuk itu", "sialan"),
            ("terkutuklah", "sialan"),
            ("sialan itu", "sialan"),
            ("lupakan ini", "masa bodoh lah"),
            ("berhenti melakukan itu", "udah hentikan"),
            ("tetap kuat dan jangan menyerah", "bertahanlah, jangan menyerah"),
            ("itu logis", "masuk akal"),
            ("adalah logis", "masuk akal"),
            ("apa di bumi", "apa-apaan sih"),
            ("apa sih di bumi", "apa-apaan sih"),
        ],
        TranslationTone::Polished => &[
            ("apakah kamu sudah gila", "apakah Anda kehilangan akal sehat"),
            ("keluar dari pikiran Anda", "kehilangan akal sehat"),
            ("keluar dari pikiranmu", "kehilangan akal sehat"),
            ("melewatkan waktunya", "meleset dari waktunya"),
            ("merusak waktunya", "mengacaukan waktunya"),
            ("sepotong kue", "sangat mudah"),
            ("kita dimasak", "kita dalam bahaya besar"),
            ("kami dimasak", "kita dalam bahaya besar"),
            ("kami ditakdirkan", "kita dalam bahaya besar"),
            ("kita ditakdirkan", "kita dalam bahaya besar"),
            ("Anda ditakdirkan", "Anda dalam kesulitan besar"),
            ("saya ditakdirkan", "saya dalam kesulitan besar"),
            ("Anda dimasak", "Anda dalam kesulitan besar"),
            ("beri saya istirahat", "sudahlah, jangan bercanda"),
            ("beri aku istirahat", "sudahlah, jangan bercanda"),
            ("tanpa topi", "jujur saja"),
            ("kutuk itu", "sial sekali"),
            ("itu logis", "itu masuk akal"),
            ("adalah logis", "masuk akal"),
            ("apa di bumi", "apa sebenarnya"),
        ],
    };

    for &(from, to) in idiom_post_rules {
        s = replace_phrase_case_insensitive(&s, from, to);
    }

    // 2. Preserve natural Indonesian RPG / gaming terminology across both tones.
    const GAME_GLOSSARY: &[(&str, &str)] = &[
        ("mengisi kembali nyawa", "memulihkan HP"),
        ("mengisi ulang nyawa", "memulihkan HP"),
        ("waktu pendinginan keterampilan", "cooldown skill"),
        ("pendinginan keterampilan", "cooldown skill"),
        ("masa pendinginan keterampilan", "cooldown skill"),
        ("waktu pendinginan skill", "cooldown skill"),
        ("masa pendinginan skill", "cooldown skill"),
        ("waktu pendinginan", "cooldown"),
        ("masa pendinginan", "cooldown"),
        ("poin keterampilan pasif", "poin skill pasif"),
        ("keterampilan pasif", "skill pasif"),
        ("keterampilan pamungkas", "skill ultimate"),
        ("kemampuan pamungkas", "skill ultimate"),
        ("pohon keterampilan", "skill tree"),
        ("poin keterampilan", "poin skill"),
        ("poin kesehatan", "HP"),
        ("bilah kesehatan", "bar HP"),
        ("labu penyembuhan", "flask penyembuh"),
        ("labu penyembuh", "flask penyembuh"),
        ("botol penyembuh", "flask penyembuh"),
        ("botol penyembuhan", "flask penyembuh"),
        ("labu kehidupan", "flask HP"),
        ("labu mana", "flask mana"),
        ("ramuan penyembuh", "potion penyembuh"),
        ("termos Anda", "flask Anda"),
        ("termos kamu", "flask kamu"),
        ("dan termos", "dan flask"),
        ("pos pemeriksaan", "checkpoint"),
        ("titik pemeriksaan", "checkpoint"),
        ("kerusakan fisik", "damage fisik"),
        ("kerusakan sihir", "damage sihir"),
        ("kerusakan magis", "damage sihir"),
        ("kerusakan api", "damage api"),
        ("kerusakan es", "damage es"),
        ("kerusakan petir", "damage petir"),
        ("kerusakan racun", "damage racun"),
        ("kerusakan kritis", "damage crit"),
        ("serangan kritis", "crit"),
        ("peluang kritis", "peluang crit"),
        ("tingkat kritis", "crit rate"),
        ("pengaturan waktunya", "timing-nya"),
        ("pengaturan waktu", "timing"),
        ("bos ini", "boss ini"),
        ("melawan bos", "melawan boss"),
        ("mengalahkan bos", "mengalahkan boss"),
        ("pertarungan bos", "pertarungan boss"),
        ("efek pingsan", "efek stun"),
        ("terkena pingsan", "terkena stun"),
        ("barang jarahan", "loot"),
        ("hasil jarahan", "loot"),
        ("hidup kembali di", "respawn di"),
        ("muncul kembali di", "respawn di"),
        ("keterampilan", "skill"),
    ];

    for &(from, to) in GAME_GLOSSARY {
        s = replace_phrase_case_insensitive(&s, from, to);
    }

    // 3. Tone-specific conversational polish for `Santai` (Manga & Game).
    if tone == TranslationTone::Casual {
        const CASUAL_PHRASES: &[(&str, &str)] = &[
            ("apakah anda", "apa kamu"),
            ("apakah kamu", "apa kamu"),
            ("milik anda", "punyamu"),
            ("diri anda sendiri", "dirimu sendiri"),
            ("diri anda", "dirimu"),
            ("tidak ada peluang kita", "mana mungkin kita"),
            ("tidak ada peluang kami", "mana mungkin kita"),
            ("tidak mungkin kita", "mana mungkin kita"),
            ("tidak mungkin aku", "mana mungkin aku"),
            ("tidak mungkin kamu", "mana mungkin kamu"),
            ("sama sekali tidak ada peluang", "mustahil banget"),
            ("tunggu sebentar", "tunggu dulu"),
            ("apakah kamu serius bercanda dengan aku", "kamu serius bercanda sama aku"),
            ("apakah kamu bercanda dengan aku", "kamu bercanda sama aku"),
            ("dengan aku", "sama aku"),
            ("dengan kamu", "sama kamu"),
        ];

        for &(from, to) in CASUAL_PHRASES {
            s = replace_phrase_case_insensitive(&s, from, to);
        }

        // Indonesian always capitalizes "Anda" even mid-sentence; replace sentence-aware so
        // mid-sentence "flask Anda" becomes "flask kamu" while sentence-start "Anda" -> "Kamu".
        s = replace_pronoun_sentence_aware(&s, "anda", "kamu", "Kamu");
        s = replace_pronoun_sentence_aware(&s, "saya", "aku", "Aku");
    }

    cleanup_punctuation_spacing(&s)
}

/// Replaces a standalone word case-insensitively, capitalizing `cap_to` ONLY at sentence start
/// (beginning of string or immediately after `.`, `!`, `?`, `\n`, `:`, `—`, or opening quote).
fn replace_pronoun_sentence_aware(
    text: &str,
    from_lower: &str,
    lower_to: &str,
    cap_to: &str,
) -> String {
    let lower_text = text.to_lowercase();
    if !lower_text.contains(from_lower) {
        return text.to_string();
    }

    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;

    while let Some(rel) = lower_text[cursor..].find(from_lower) {
        let start = cursor + rel;
        let end = start + from_lower.len();

        let prev_char = text[..start].chars().next_back();
        let next_char = text[end..].chars().next();
        let boundary_before = prev_char.is_none_or(|c| !c.is_alphanumeric());
        let boundary_after = next_char.is_none_or(|c| !c.is_alphanumeric());

        if boundary_before && boundary_after {
            out.push_str(&text[cursor..start]);
            let at_sentence_start = is_sentence_start(&text[..start]);
            out.push_str(if at_sentence_start { cap_to } else { lower_to });
            cursor = end;
        } else {
            out.push_str(&text[cursor..end]);
            cursor = end;
        }
    }

    out.push_str(&text[cursor..]);
    out
}

fn is_sentence_start(prefix: &str) -> bool {
    let trimmed = prefix.trim_end();
    if trimmed.is_empty() {
        return true;
    }
    let trimmed = trimmed.trim_end_matches(['"', '\'', '“', '‘', '(', '[']);
    if trimmed.is_empty() {
        return true;
    }
    matches!(trimmed.chars().next_back(), Some('.' | '!' | '?' | '\n' | '—' | ':'))
}

/// Replaces internet abbreviations (e.g. `TBH`, `WTF`, `idk`) without turning the expanded
/// phrase into ALL-CAPS shouting, capitalizing the first letter only at sentence start.
fn replace_abbrev_sentence_aware(text: &str, from_lower: &str, replacement: &str) -> String {
    let lower_text = text.to_lowercase();
    if !lower_text.contains(from_lower) {
        return text.to_string();
    }

    let mut out = String::with_capacity(text.len() + 16);
    let mut cursor = 0usize;

    while let Some(rel) = lower_text[cursor..].find(from_lower) {
        let start = cursor + rel;
        let end = start + from_lower.len();

        let prev_char = text[..start].chars().next_back();
        let next_char = text[end..].chars().next();
        let boundary_before = prev_char.is_none_or(|c| !c.is_alphanumeric());
        let boundary_after = next_char.is_none_or(|c| !c.is_alphanumeric());

        if boundary_before && boundary_after {
            out.push_str(&text[cursor..start]);
            if is_sentence_start(&text[..start]) {
                let mut chars = replacement.chars();
                if let Some(first) = chars.next() {
                    for up in first.to_uppercase() {
                        out.push(up);
                    }
                    out.push_str(chars.as_str());
                }
            } else {
                out.push_str(replacement);
            }
            cursor = end;
        } else {
            out.push_str(&text[cursor..end]);
            cursor = end;
        }
    }

    out.push_str(&text[cursor..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_english_slang_and_idioms_for_natural_translation() {
        let s1 = preprocess_english_slang_and_idioms(
            "Wait, are you out of your mind?! No way we're beating this boss without healing flasks.",
            TranslationTone::Casual,
        );
        assert!(s1.contains("lost your mind"));
        assert!(s1.contains("no chance we are"));
        assert!(s1.contains("boss"));
        assert!(s1.contains("healing flasks"));

        let s2 = preprocess_english_slang_and_idioms(
            "My bad, bro, I messed up the timing. We're cooked.",
            TranslationTone::Casual,
        );
        assert!(s2.contains("Sorry, my fault"));
        assert!(s2.contains("missed the timing"));
        assert!(s2.contains("We are doomed"));

        let s3 = preprocess_english_slang_and_idioms(
            "TBH, idk why they're freaking out, it's a piece of cake. GG!",
            TranslationTone::Casual,
        );
        assert!(s3.contains("Honestly"));
        assert!(s3.contains("I don't know"));
        assert!(s3.contains("panicking"));
        assert!(s3.contains("very easy"));
        assert!(s3.contains("GG!"));
    }

    #[test]
    fn differentiates_casual_vs_polished_indonesian_tone_and_preserves_game_terms() {
        let raw_literal = "Tunggu, apakah Anda kehilangan akal sehat?! Kami ditakdirkan jika melawan bos ini tanpa labu penyembuh. Saya mengacaukan pengaturan waktu.";

        let casual = naturalize_indonesian_with_tone(raw_literal, TranslationTone::Casual);
        assert!(casual.contains("apa kamu"));
        assert!(casual.contains("sudah gila"));
        assert!(casual.contains("Kita tamat"));
        assert!(casual.contains("boss ini"));
        assert!(casual.contains("flask penyembuh"));
        assert!(casual.contains("Aku"));
        assert!(casual.contains("timing"));

        let polished = naturalize_indonesian_with_tone(raw_literal, TranslationTone::Polished);
        assert!(polished.contains("Anda"));
        assert!(polished.contains("Saya"));
        assert!(polished.contains("Kita dalam bahaya besar"));
        assert!(polished.contains("boss ini"));
        assert!(polished.contains("flask penyembuh"));
        assert!(!polished.contains("gampang banget"));
    }
}
