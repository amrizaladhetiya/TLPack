use std::collections::HashMap;
use std::error::Error;
use std::fmt;
use std::sync::Mutex;

/// Style/register of Indonesian translation selectable from the Dashboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TranslationTone {
    /// Luwes, natural, bahasa percakapan sehari-hari (Manga & Game — default).
    #[default]
    Casual,
    /// Mengalir dan lebih rapi untuk berita, dokumentasi, & artikel.
    Polished,
}

impl TranslationTone {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Casual => "santai",
            Self::Polished => "rapi",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Casual => "Santai (Manga & Game)",
            Self::Polished => "Rapi (Artikel)",
        }
    }

    pub fn parse_lossy(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "santai" | "casual" | "manga" | "game" | "informal" => Some(Self::Casual),
            "rapi" | "polished" | "formal" | "artikel" | "article" => Some(Self::Polished),
            _ => None,
        }
    }
}

/// 100% free translation engine presets selectable in one click from the Dashboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AiProviderPreset {
    /// Google Translate Fast + Slang/Idiom/Game Naturalizer (gratis, tanpa API key).
    #[default]
    Instant,
    /// Groq Cloud Free Tier (OpenAI-compatible, `llama-3.3-70b-versatile`).
    Groq,
    /// Google Gemini Free Tier (OpenAI-compatible, `gemini-2.5-flash`).
    Gemini,
}

impl AiProviderPreset {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Instant => "instant",
            Self::Groq => "groq",
            Self::Gemini => "gemini",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Instant => "Instan (Tanpa Key)",
            Self::Groq => "AI Groq (Gratis)",
            Self::Gemini => "AI Gemini (Gratis)",
        }
    }

    pub const fn endpoint_url(self) -> Option<&'static str> {
        match self {
            Self::Instant => None,
            Self::Groq => Some("https://api.groq.com/openai/v1/chat/completions"),
            Self::Gemini => {
                Some("https://generativelanguage.googleapis.com/v1beta/openai/chat/completions")
            }
        }
    }

    pub const fn default_model(self) -> Option<&'static str> {
        match self {
            Self::Instant => None,
            Self::Groq => Some("llama-3.3-70b-versatile"),
            Self::Gemini => Some("gemini-2.5-flash"),
        }
    }

    pub const fn console_url(self) -> Option<&'static str> {
        match self {
            Self::Instant => None,
            Self::Groq => Some("https://console.groq.com/keys"),
            Self::Gemini => Some("https://aistudio.google.com/apikey"),
        }
    }

    pub const fn is_ai(self) -> bool {
        !matches!(self, Self::Instant)
    }

    pub const fn translate_mode(self) -> TranslateMode {
        match self {
            Self::Instant => TranslateMode::Fast,
            Self::Groq | Self::Gemini => TranslateMode::Smart,
        }
    }

    pub fn parse_lossy(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "instant" | "instan" | "fast" | "google" => Some(Self::Instant),
            "groq" | "ai-groq" => Some(Self::Groq),
            "gemini" | "ai-gemini" => Some(Self::Gemini),
            _ => None,
        }
    }
}

/// Masks an API key safely for UI display & logs (e.g. `"gsk_abcd1234wxyz"` -> `"gsk_••••wxyz"`).
pub fn mask_api_key(key: &str) -> String {
    let trimmed = key.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.is_empty() {
        return String::new();
    }
    if chars.len() <= 8 {
        return "••••••••".to_string();
    }
    let prefix: String = chars.iter().take(4).collect();
    let suffix: String = chars[chars.len() - 4..].iter().collect();
    format!("{prefix}••••{suffix}")
}

/// Supported OCR & translation source language modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SourceLanguage {
    /// Automatic Dual-Pass OCR (English + available Chinese) with per-block language detection.
    #[default]
    Auto,
    /// Manual English only (`en-US` OCR, `sl=en`).
    English,
    /// Manual Simplified Chinese only (`zh-Hans-CN` OCR, `sl=zh-CN`).
    ChineseSimplified,
    /// Manual Traditional Chinese only (`zh-Hant-TW` OCR, `sl=zh-TW`).
    ChineseTraditional,
}

impl SourceLanguage {
    /// Canonical Windows OCR BCP-47 tag (or `"auto"` for Dual-Pass Auto mode).
    pub const fn ocr_tag(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::English => "en-US",
            Self::ChineseSimplified => "zh-Hans-CN",
            Self::ChineseTraditional => "zh-Hant-TW",
        }
    }

    /// Windows Optional Feature capability name for installing the OCR language pack.
    pub const fn windows_ocr_capability(self) -> Option<&'static str> {
        match self {
            Self::Auto => None,
            Self::English => Some("Language.OCR~~~en-US~0.0.1.0"),
            Self::ChineseSimplified => Some("Language.OCR~~~zh-CN~0.0.1.0"),
            Self::ChineseTraditional => Some("Language.OCR~~~zh-TW~0.0.1.0"),
        }
    }

    /// Lowercase BCP-47 prefixes matched against installed Windows OCR recognizer languages.
    pub const fn ocr_match_prefixes(self) -> &'static [&'static str] {
        match self {
            Self::Auto => &[],
            Self::English => &["en-us", "en-gb", "en-"],
            Self::ChineseSimplified => &["zh-hans-cn", "zh-hans", "zh-cn", "zh-sg"],
            Self::ChineseTraditional => &["zh-hant-tw", "zh-hant-hk", "zh-hant", "zh-tw", "zh-hk"],
        }
    }

    /// Query parameter `sl` for Google Translate.
    pub const fn google_sl(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::English => "en",
            Self::ChineseSimplified => "zh-CN",
            Self::ChineseTraditional => "zh-TW",
        }
    }

    /// Stable string key written to `config.json`.
    pub const fn config_key(self) -> &'static str {
        self.ocr_tag()
    }

    /// Human-readable Indonesian label for tray menus and toasts.
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Auto => "Auto (EN + ZH) -> ID",
            Self::English => "Inggris -> ID",
            Self::ChineseSimplified => "Mandarin Sederhana -> ID",
            Self::ChineseTraditional => "Mandarin Tradisional -> ID",
        }
    }

    /// Returns `true` for manual CJK source modes.
    pub const fn is_cjk(self) -> bool {
        matches!(self, Self::ChineseSimplified | Self::ChineseTraditional)
    }

    /// User-facing warning message when the corresponding Windows OCR pack is missing.
    pub const fn missing_ocr_pack_message(self) -> &'static str {
        match self {
            Self::Auto => {
                "Tidak ada paket bahasa OCR terpasang di Windows Settings -> Time & Language"
            }
            Self::English => {
                "Paket bahasa Inggris belum terpasang di Windows Settings -> Time & Language"
            }
            Self::ChineseSimplified => {
                "Paket bahasa Mandarin (Sederhana) belum terpasang di Windows Settings -> Time & Language"
            }
            Self::ChineseTraditional => {
                "Paket bahasa Mandarin (Tradisional) belum terpasang di Windows Settings -> Time & Language"
            }
        }
    }

    /// Parses config or env var strings such as `auto`, `en-US`, `zh-Hans-CN`, `zh-Hant-TW`.
    pub fn parse_lossy(value: &str) -> Option<Self> {
        let lower = value.trim().to_ascii_lowercase().replace('_', "-");
        match lower.as_str() {
            "auto" | "dual" | "en+zh" | "auto-en-zh" => Some(Self::Auto),
            "en" | "en-us" | "en-gb" | "english" | "inggris" => Some(Self::English),
            "zh" | "zh-cn" | "zh-sg" | "zh-hans" | "zh-hans-cn" | "zh-hans-sg"
            | "chinese-simplified" | "mandarin-simplified" => Some(Self::ChineseSimplified),
            "zh-tw" | "zh-hk" | "zh-mo" | "zh-hant" | "zh-hant-tw" | "zh-hant-hk"
            | "chinese-traditional" | "mandarin-traditional" => Some(Self::ChineseTraditional),
            _ if lower.starts_with("en-") => Some(Self::English),
            _ if lower.starts_with("zh-hans") => Some(Self::ChineseSimplified),
            _ if lower.starts_with("zh-hant") => Some(Self::ChineseTraditional),
            _ => None,
        }
    }
}

/// Detected language classification for an individual [`crate::TextBlock`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DetectedBlockLanguage {
    /// Already Indonesian — skip translation and omit from overlay.
    Indonesian,
    /// Confident English — translate with explicit `sl=en`.
    English,
    /// Latin script with ambiguous origin (no strong EN or ID markers) — allow translator auto-detect.
    AmbiguousLatin,
    /// Simplified Chinese Hanzi — translate with explicit `sl=zh-CN`.
    ChineseSimplified,
    /// Traditional Chinese Hanzi — translate with explicit `sl=zh-TW`.
    ChineseTraditional,
}

impl DetectedBlockLanguage {
    pub const fn to_source_language(self) -> Option<SourceLanguage> {
        match self {
            Self::Indonesian => None,
            Self::English => Some(SourceLanguage::English),
            Self::AmbiguousLatin => Some(SourceLanguage::Auto),
            Self::ChineseSimplified => Some(SourceLanguage::ChineseSimplified),
            Self::ChineseTraditional => Some(SourceLanguage::ChineseTraditional),
        }
    }
}

/// Detects the language of a single text block (`Indonesian`, `English`, `AmbiguousLatin`,
/// `ChineseSimplified`, or `ChineseTraditional`).
///
/// Used in `Auto` mode to route Hanzi blocks to explicit Chinese translation, English blocks to
/// explicit English translation, and skip blocks that are already written in Indonesian.
pub fn detect_block_language(text: &str) -> DetectedBlockLanguage {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return DetectedBlockLanguage::AmbiguousLatin;
    }

    // 1. Check for CJK ideographs (Hanzi) first.
    let mut cjk_count = 0usize;
    let mut trad_hits = 0usize;
    let mut simp_hits = 0usize;

    for ch in trimmed.chars() {
        if is_cjk_letter(ch) {
            cjk_count += 1;
            if is_traditional_only_hanzi(ch) {
                trad_hits += 1;
            } else if is_simplified_only_hanzi(ch) {
                simp_hits += 1;
            }
        }
    }

    if cjk_count > 0 {
        return if trad_hits > simp_hits {
            DetectedBlockLanguage::ChineseTraditional
        } else {
            DetectedBlockLanguage::ChineseSimplified
        };
    }

    // 2. Pure Latin text: score Indonesian vs English indicators cleanly.
    let words: Vec<String> = trimmed
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_ascii_lowercase())
        .collect();

    if words.is_empty() {
        return DetectedBlockLanguage::AmbiguousLatin;
    }

    let mut id_score: usize = 0;
    let mut en_score: usize = 0;

    for (idx, word) in words.iter().enumerate() {
        let w = word.as_str();
        if is_strong_indonesian_word(w) {
            id_score += 2;
        } else if w == "mana" && idx > 0 && matches!(words[idx - 1].as_str(), "di" | "ke" | "dari")
        {
            // Disambiguate Indonesian "di mana" from English RPG "life, mana, and flasks".
            id_score += 2;
        } else if is_indonesian_morphological_word(w) {
            id_score += 1;
        }

        if is_strong_english_word(w) {
            en_score += 2;
        } else if is_english_rpg_or_ui_word(w) {
            en_score += 1;
        }
    }

    if id_score >= 3 && id_score > en_score {
        return DetectedBlockLanguage::Indonesian;
    }
    if id_score >= 2 && en_score == 0 && words.len() <= 6 {
        return DetectedBlockLanguage::Indonesian;
    }
    if en_score >= 2 && en_score >= id_score {
        return DetectedBlockLanguage::English;
    }
    if en_score >= 1 && id_score == 0 {
        return DetectedBlockLanguage::English;
    }

    DetectedBlockLanguage::AmbiguousLatin
}

#[inline]
fn is_traditional_only_hanzi(ch: char) -> bool {
    matches!(
        ch,
        '這' | '為'
            | '個'
            | '們'
            | '說'
            | '時'
            | '會'
            | '來'
            | '國'
            | '學'
            | '對'
            | '開'
            | '關'
            | '進'
            | '還'
            | '過'
            | '點'
            | '發'
            | '經'
            | '現'
            | '後'
            | '裡'
            | '無'
            | '從'
            | '與'
            | '讓'
            | '給'
            | '請'
            | '確'
            | '認'
            | '擊'
            | '裝'
            | '備'
            | '強'
            | '體'
            | '氣'
            | '劍'
            | '靈'
            | '寶'
            | '隱'
            | '網'
            | '頁'
            | '選'
            | '擇'
            | '設'
            | '語'
            | '話'
            | '問'
            | '題'
            | '圖'
            | '書'
            | '門'
            | '萬'
            | '兩'
            | '東'
            | '車'
            | '長'
            | '見'
            | '貝'
            | '風'
            | '飛'
            | '馬'
            | '魚'
            | '鳥'
            | '龍'
            | '鍵'
            | '啟'
            | '繁'
    )
}

#[inline]
fn is_simplified_only_hanzi(ch: char) -> bool {
    matches!(
        ch,
        '这' | '为'
            | '个'
            | '们'
            | '说'
            | '时'
            | '会'
            | '来'
            | '国'
            | '学'
            | '对'
            | '开'
            | '关'
            | '进'
            | '还'
            | '过'
            | '点'
            | '发'
            | '经'
            | '现'
            | '后'
            | '里'
            | '无'
            | '从'
            | '与'
            | '让'
            | '给'
            | '请'
            | '确'
            | '认'
            | '击'
            | '装'
            | '备'
            | '强'
            | '体'
            | '气'
            | '剑'
            | '灵'
            | '宝'
            | '隐'
            | '网'
            | '页'
            | '选'
            | '择'
            | '设'
            | '语'
            | '话'
            | '问'
            | '题'
            | '图'
            | '书'
            | '门'
            | '万'
            | '两'
            | '东'
            | '车'
            | '长'
            | '见'
            | '贝'
            | '风'
            | '飞'
            | '马'
            | '鱼'
            | '鸟'
            | '龙'
            | '键'
            | '启'
            | '简'
    )
}

fn is_strong_indonesian_word(w: &str) -> bool {
    matches!(
        w,
        "yang"
            | "dan"
            | "tidak"
            | "bisa"
            | "dapat"
            | "untuk"
            | "dengan"
            | "ini"
            | "itu"
            | "adalah"
            | "harus"
            | "kamu"
            | "aku"
            | "saya"
            | "kita"
            | "kami"
            | "mereka"
            | "kalau"
            | "jika"
            | "bukan"
            | "atau"
            | "pada"
            | "dari"
            | "dalam"
            | "seperti"
            | "sudah"
            | "udah"
            | "belum"
            | "akan"
            | "sedang"
            | "lagi"
            | "saja"
            | "hanya"
            | "juga"
            | "tapi"
            | "tetapi"
            | "namun"
            | "karena"
            | "agar"
            | "supaya"
            | "ketika"
            | "saat"
            | "semua"
            | "setiap"
            | "banyak"
            | "sedikit"
            | "lebih"
            | "sangat"
            | "sekali"
            | "paling"
            | "banget"
            | "gak"
            | "nggak"
            | "enggak"
            | "tolong"
            | "silakan"
            | "terima"
            | "kasih"
            | "kembali"
            | "masuk"
            | "keluar"
            | "buka"
            | "tutup"
            | "simpan"
            | "hapus"
            | "batal"
            | "lanjut"
            | "mulai"
            | "selesai"
            | "berhasil"
            | "gagal"
            | "tekan"
            | "pilih"
            | "bahasa"
            | "layar"
            | "teks"
            | "terjemahan"
            | "hasil"
            | "otomatis"
            | "terpasang"
            | "jadi"
            | "beneran"
            | "ukuran"
            | "aplikasi"
            | "aplikasinya"
            | "sekarang"
            | "nanti"
            | "dulu"
            | "siapa"
            | "kapan"
            | "kenapa"
            | "mengapa"
            | "bagaimana"
            | "gimana"
            | "berapa"
            | "punya"
            | "tanpa"
            | "oleh"
            | "kepada"
            | "tentang"
            | "melalui"
            | "menjadi"
            | "membuat"
            | "menggunakan"
            | "memakai"
            | "pakai"
            | "muncul"
            | "hilang"
            | "tetap"
            | "masih"
            | "baru"
            | "besar"
            | "kecil"
            | "cepat"
            | "ringan"
            | "tersebut"
            | "seluruh"
            | "langsung"
            | "cukup"
            | "lewat"
            | "perlu"
            | "bawah"
            | "atas"
            | "kanan"
            | "kiri"
    )
}

fn is_indonesian_morphological_word(w: &str) -> bool {
    if w.len() < 6 || is_strong_english_word(w) || is_english_rpg_or_ui_word(w) {
        return false;
    }
    w.ends_with("nya")
        || w.ends_with("kan")
        || w.ends_with("lah")
        || w.starts_with("meng")
        || w.starts_with("meny")
        || (w.starts_with("peng") && w.ends_with("an"))
        || (w.starts_with("ber") && w.ends_with("an"))
        || (w.starts_with("ter") && w.len() >= 7 && !w.starts_with("termo"))
}

fn is_strong_english_word(w: &str) -> bool {
    matches!(
        w,
        "the"
            | "and"
            | "for"
            | "with"
            | "your"
            | "you"
            | "that"
            | "this"
            | "have"
            | "has"
            | "from"
            | "are"
            | "was"
            | "were"
            | "will"
            | "would"
            | "should"
            | "could"
            | "can"
            | "not"
            | "but"
            | "they"
            | "their"
            | "them"
            | "what"
            | "when"
            | "where"
            | "who"
            | "why"
            | "how"
            | "which"
            | "into"
            | "about"
            | "after"
            | "before"
            | "between"
            | "through"
            | "however"
            | "please"
            | "there"
            | "here"
            | "been"
            | "does"
            | "did"
            | "don"
            | "just"
            | "only"
            | "very"
            | "also"
            | "more"
            | "most"
            | "some"
            | "every"
            | "never"
            | "always"
    )
}

fn is_english_rpg_or_ui_word(w: &str) -> bool {
    matches!(
        w,
        "press"
            | "open"
            | "close"
            | "save"
            | "load"
            | "exit"
            | "quit"
            | "start"
            | "continue"
            | "options"
            | "settings"
            | "checkpoint"
            | "checkpoints"
            | "respawn"
            | "attack"
            | "defense"
            | "damage"
            | "health"
            | "life"
            | "flask"
            | "flasks"
            | "skill"
            | "skills"
            | "level"
            | "quest"
            | "inventory"
            | "equipped"
            | "active"
            | "passive"
            | "point"
            | "points"
            | "search"
            | "find"
            | "safety"
            | "monsters"
            | "gained"
            | "replenish"
            | "beware"
            | "click"
            | "select"
            | "window"
            | "screen"
            | "file"
            | "edit"
            | "view"
            | "help"
            | "new"
            | "conversation"
    )
}

/// Cleans OCR artifacts before sending text to a translation backend.
pub fn preprocess_ocr_text_for_translation(text: &str, lang: SourceLanguage) -> String {
    let mut s = normalize_cache_text(text).replace('％', "%");

    // Join stray soft-hyphenated words that survived OCR like "replen- ish" -> "replenish".
    s = rejoin_spaced_hyphens(&s);

    // Fix unmistakable English OCR merged-word artifacts without touching normal words.
    if !lang.is_cjk() {
        s = replace_word_case_preserving(&s, "Ifyou", "If you");
        s = replace_word_case_preserving(&s, "ifyou", "if you");
        s = replace_word_case_preserving(&s, "tothe", "to the");
        s = replace_word_case_preserving(&s, "ofthe", "of the");
    }

    // Remove stray spaces between adjacent CJK characters.
    let chars: Vec<char> = s.chars().collect();
    let mut cleaned = String::with_capacity(s.len());
    for (i, &ch) in chars.iter().enumerate() {
        if ch == ' '
            && i > 0
            && i + 1 < chars.len()
            && is_cjk_letter(chars[i - 1])
            && is_cjk_letter(chars[i + 1])
        {
            continue;
        }
        cleaned.push(ch);
    }

    cleanup_punctuation_spacing(&cleaned)
}

/// Lightweight Indonesian post-processor and game/manga glossary applied to Fast Mode output
/// using the default Casual tone.
pub fn naturalize_indonesian_translation(text: &str) -> String {
    crate::slang::naturalize_indonesian_with_tone(text, TranslationTone::Casual)
}

/// Returns `true` when `translated` is empty or effectively identical to `original` (after
/// ignoring case, whitespace, and surrounding punctuation), so no redundant overlay box is drawn.
pub fn is_effectively_unchanged(original: &str, translated: &str) -> bool {
    let t_trimmed = translated.trim();
    if t_trimmed.is_empty() {
        return true;
    }

    let norm_a = alnum_signature(original);
    let norm_b = alnum_signature(t_trimmed);
    if norm_a.is_empty() || norm_b.is_empty() {
        return true;
    }

    norm_a == norm_b
}

fn alnum_signature(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn rejoin_spaced_hyphens(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;

    while i < chars.len() {
        if chars[i] == '-'
            && i > 0
            && i + 2 < chars.len()
            && chars[i - 1].is_ascii_alphabetic()
            && chars[i + 1] == ' '
            && chars[i + 2].is_ascii_lowercase()
        {
            // Skip '-' and ' ' to rejoin "replen- ish" -> "replenish".
            i += 2;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }

    out
}

fn replace_word_case_preserving(input: &str, needle: &str, replacement: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;

    while let Some(pos) = rest.find(needle) {
        let before_ok = pos == 0
            || !rest[..pos]
                .chars()
                .next_back()
                .is_some_and(char::is_alphabetic);
        let after_idx = pos + needle.len();
        let after_ok = after_idx == rest.len()
            || !rest[after_idx..]
                .chars()
                .next()
                .is_some_and(char::is_alphabetic);

        out.push_str(&rest[..pos]);
        if before_ok && after_ok {
            out.push_str(replacement);
        } else {
            out.push_str(needle);
        }
        rest = &rest[after_idx..];
    }
    out.push_str(rest);
    out
}

pub(crate) fn replace_phrase_case_insensitive(
    input: &str,
    needle: &str,
    replacement: &str,
) -> String {
    if needle.is_empty() || !input.is_ascii() && !needle.is_ascii() {
        return input.replace(needle, replacement);
    }

    // Operate safely on char boundaries by mapping lowercase ASCII spans.
    let needle_lower = needle.to_ascii_lowercase();
    let input_lower = input.to_ascii_lowercase();
    if input_lower.len() != input.len() {
        return input.replace(needle, replacement);
    }

    let mut out = String::with_capacity(input.len());
    let mut cursor = 0;

    while let Some(rel) = input_lower[cursor..].find(&needle_lower) {
        let start = cursor + rel;
        let end = start + needle_lower.len();

        let before_ok = start == 0
            || !input[..start]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric);
        let after_ok = end == input.len()
            || !input[end..]
                .chars()
                .next()
                .is_some_and(char::is_alphanumeric);

        out.push_str(&input[cursor..start]);
        if before_ok && after_ok {
            let matched = &input[start..end];
            if matched.chars().all(|c| !c.is_alphabetic() || c.is_uppercase())
                && matched.chars().any(char::is_alphabetic)
            {
                out.push_str(&replacement.to_uppercase());
            } else if matched.chars().next().is_some_and(char::is_uppercase)
                && replacement.chars().next().is_some_and(char::is_lowercase)
            {
                let mut rep_chars = replacement.chars();
                if let Some(first) = rep_chars.next() {
                    for uc in first.to_uppercase() {
                        out.push(uc);
                    }
                    out.push_str(rep_chars.as_str());
                }
            } else {
                out.push_str(replacement);
            }
        } else {
            out.push_str(&input[start..end]);
        }
        cursor = end;
    }

    out.push_str(&input[cursor..]);
    out
}

pub(crate) fn cleanup_punctuation_spacing(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();

    for (i, &ch) in chars.iter().enumerate() {
        if ch == ' ' {
            let prev = out.chars().last();
            let next = chars.get(i + 1).copied();
            // Drop spaces directly before closing punctuation or right after opening brackets.
            if next.is_some_and(|n| matches!(n, ',' | '.' | '!' | '?' | ';' | ':' | ')' | ']' | '}'))
                || prev.is_some_and(|p| matches!(p, '(' | '[' | '{' | '“' | '「' | '【'))
            {
                continue;
            }
        }
        out.push(ch);
    }

    // Trim stray spaces right inside straight dialogue quotes like `" Halo "` -> `"Halo"`.
    out = out.replace("\" ", "\"").replace(" \"", "\"");
    // Restore space before an opening quote preceded by a word or colon/comma.
    let mut fixed = String::with_capacity(out.len());
    let out_chars: Vec<char> = out.chars().collect();
    let mut inside_quote = false;
    for (i, &ch) in out_chars.iter().enumerate() {
        if ch == '"' {
            if !inside_quote {
                if i > 0
                    && out_chars[i - 1] != ' '
                    && !matches!(out_chars[i - 1], '(' | '[' | '{')
                {
                    fixed.push(' ');
                }
                fixed.push('"');
                inside_quote = true;
            } else {
                fixed.push('"');
                if i + 1 < out_chars.len()
                    && out_chars[i + 1].is_alphanumeric()
                {
                    fixed.push(' ');
                }
                inside_quote = false;
            }
        } else {
            fixed.push(ch);
        }
    }

    normalize_cache_text(&fixed)
}

/// Translation engine strategy selectable at runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TranslateMode {
    /// Fast, free Google Translate endpoint (default).
    #[default]
    Fast,
    /// Context-aware OpenAI-compatible LLM batch translation for manga and games.
    Smart,
}

impl TranslateMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fast => "fast",
            Self::Smart => "smart",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Fast => "Fast (Google)",
            Self::Smart => "Smart (LLM)",
        }
    }

    pub fn parse_lossy(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "fast" | "google" => Some(Self::Fast),
            "smart" | "llm" => Some(Self::Smart),
            _ => None,
        }
    }
}

/// Platform-agnostic translation configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslateConfig {
    pub mode: TranslateMode,
    /// Selected 100% free provider preset (`Instant`, `Groq`, `Gemini`).
    pub provider: AiProviderPreset,
    /// Output Indonesian style (`Santai` for manga/game, `Rapi` for articles).
    pub tone: TranslationTone,
    /// Active source language mode (v1.0 defaults to `SourceLanguage::English`).
    pub source_lang: SourceLanguage,
    /// BCP-47 target language tag (default: `"id"` for Indonesian).
    pub target_lang: String,
    /// Maximum number of entries retained in the in-memory translation cache.
    pub cache_capacity: usize,
}

impl Default for TranslateConfig {
    fn default() -> Self {
        Self {
            mode: TranslateMode::Fast,
            provider: AiProviderPreset::Instant,
            tone: TranslationTone::Casual,
            source_lang: SourceLanguage::English,
            target_lang: "id".to_string(),
            cache_capacity: 2_000,
        }
    }
}

/// Error returned by a [`Translator`] backend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TranslationError {
    /// Requested language pair is not supported by this backend.
    UnsupportedLanguage(String),
    /// Network or external API failure.
    Network(String),
    /// Rate limit or quota exceeded.
    RateLimited(String),
    /// Generic backend-specific error.
    Backend(String),
}

impl fmt::Display for TranslationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedLanguage(msg) => write!(f, "unsupported language: {msg}"),
            Self::Network(msg) => write!(f, "translation network error: {msg}"),
            Self::RateLimited(msg) => write!(f, "translation rate limited: {msg}"),
            Self::Backend(msg) => write!(f, "translation backend error: {msg}"),
        }
    }
}

impl Error for TranslationError {}

/// Platform-agnostic interface for translation providers (offline models, REST APIs, local LLMs).
pub trait Translator: Send + Sync {
    /// Human-readable identifier of the translation engine (e.g., `"google-fast"`, `"llm-smart"`).
    fn name(&self) -> &str;

    /// Translates a single text block into `target_lang` (BCP-47 tag such as `"id"` or `"en"`).
    fn translate(
        &self,
        text: &str,
        source_lang: Option<&str>,
        target_lang: &str,
    ) -> Result<String, TranslationError>;

    /// Translates multiple text blocks in one logical batch.
    fn translate_batch(
        &self,
        texts: &[&str],
        source_lang: Option<&str>,
        target_lang: &str,
    ) -> Result<Vec<String>, TranslationError> {
        texts
            .iter()
            .map(|text| self.translate(text, source_lang, target_lang))
            .collect()
    }
}

/// Normalizes text for cache lookups by trimming edges and collapsing internal whitespace runs.
pub fn normalize_cache_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev_ws = true;

    for ch in text.chars() {
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }

    if out.ends_with(' ') {
        out.pop();
    }
    out
}

/// Returns `true` for CJK ideographs (Hanzi/Kanji) and kana/hangul letters.
#[inline]
pub fn is_cjk_letter(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3040..=0x309F // Hiragana
        | 0x30A0..=0x30FF // Katakana
        | 0x3400..=0x4DBF // CJK Unified Ideographs Extension A
        | 0x4E00..=0x9FFF // CJK Unified Ideographs
        | 0xAC00..=0xD7AF // Hangul Syllables
        | 0xF900..=0xFAFF // CJK Compatibility Ideographs
        | 0x20000..=0x2A6DF // CJK Unified Ideographs Extension B
    )
}

/// Returns `true` when an OCR block is a short hardware/performance monitoring HUD readout
/// (MSI Afterburner, RivaTuner, NVIDIA overlay, in-game F1 telemetry graphs).
pub fn is_hardware_hud_metric(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 120 {
        return false;
    }

    if trimmed
        .chars()
        .any(|c| is_cjk_letter(c) || (c.is_alphabetic() && !c.is_ascii()))
    {
        return false;
    }

    let raw_tokens: Vec<&str> = trimmed
        .split(|c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    ':' | ',' | ';' | '(' | ')' | '[' | ']' | '|' | '"' | '\'' | '•' | '·'
                )
        })
        .map(|t| t.trim_matches(|c: char| matches!(c, '.' | '-' | '+' | '~' | '°' | '¯')))
        .filter(|t| !t.is_empty())
        .collect();

    if raw_tokens.is_empty() {
        return false;
    }

    let mut has_telemetry_signal = false;
    let mut prev_was_number = false;
    let mut prev_was_label = false;

    for (idx, token) in raw_tokens.iter().enumerate() {
        let lower = token.to_ascii_lowercase();
        let next_lower = raw_tokens.get(idx + 1).map(|s| s.to_ascii_lowercase());

        if is_exact_telemetry_label(&lower) {
            has_telemetry_signal = true;
            prev_was_number = false;
            prev_was_label = true;
            continue;
        }

        if is_telemetry_unit(&lower) && (lower.len() >= 2 || prev_was_number) {
            has_telemetry_signal = true;
            prev_was_number = false;
            prev_was_label = false;
            continue;
        }

        if prev_was_number && matches!(lower.as_str(), "oc" | "c" | "f" | "gi" | "g") {
            has_telemetry_signal = true;
            prev_was_number = false;
            prev_was_label = false;
            continue;
        }

        if matches!(lower.as_str(), "hem" | "em")
            && next_lower
                .as_deref()
                .is_some_and(is_numeric_or_ocr_zero_token)
        {
            has_telemetry_signal = true;
            prev_was_number = false;
            prev_was_label = true;
            continue;
        }

        if is_composite_telemetry_token(&lower) {
            has_telemetry_signal = true;
            prev_was_number = false;
            prev_was_label = false;
            continue;
        }

        if is_pure_number_token(&lower)
            || (lower == "o"
                && (prev_was_label || next_lower.as_deref().is_some_and(is_telemetry_unit)))
        {
            prev_was_number = true;
            prev_was_label = false;
            continue;
        }

        if lower.chars().any(|c| c.is_ascii_digit()) {
            prev_was_number = true;
            prev_was_label = false;
            continue;
        }

        if matches!(
            lower.as_str(),
            "nia"
                | "n/a"
                | "na"
                | "nla"
                | "m/a"
                | "iow"
                | "omhz"
                | "oghz"
                | "oms"
                | "ov"
                | "ow"
                | "oc"
                | "flat"
                | "ma"
                | "nm"
        ) {
            prev_was_number = false;
            prev_was_label = false;
            continue;
        }

        if lower.len() == 1 && lower.chars().all(|c| c.is_ascii_alphabetic()) {
            prev_was_number = false;
            prev_was_label = false;
            continue;
        }

        return false;
    }

    has_telemetry_signal
}

/// Returns `true` when an OCR block contains meaningful translatable text rather than pure HUD
/// numbers, hardware telemetry metrics, punctuation, or tiny ASCII OCR artifacts.
pub fn should_translate_text(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() || is_hardware_hud_metric(trimmed) {
        return false;
    }

    if trimmed.chars().any(is_cjk_letter) {
        return true;
    }

    let mut total_letters = 0usize;
    let mut has_non_ascii_letter = false;
    let mut has_multi_letter_word = false;
    let mut current_run = 0usize;

    for ch in trimmed.chars() {
        if ch.is_alphabetic() {
            total_letters += 1;
            current_run += 1;
            if current_run >= 2 {
                has_multi_letter_word = true;
            }
            if !ch.is_ascii() {
                has_non_ascii_letter = true;
            }
        } else {
            current_run = 0;
        }
    }

    if total_letters == 0 {
        return false;
    }

    if !has_non_ascii_letter && !has_multi_letter_word {
        return false;
    }

    true
}

fn is_exact_telemetry_label(token: &str) -> bool {
    matches!(
        token,
        "gpu"
            | "cpu"
            | "mem"
            | "ram"
            | "vram"
            | "fps"
            | "lat"
            | "latency"
            | "ping"
            | "drive"
            | "disk"
            | "shader"
            | "shaders"
            | "frametime"
            | "temp"
            | "fan"
            | "pwr"
            | "clk"
            | "d3d11"
            | "d3d12"
            | "dx11"
            | "dx12"
            | "vulkan"
            | "ogl"
    )
}

fn is_telemetry_unit(token: &str) -> bool {
    matches!(
        token,
        "ms" | "fps"
            | "hz"
            | "khz"
            | "mhz"
            | "ghz"
            | "kb"
            | "mb"
            | "gb"
            | "tb"
            | "mib"
            | "gib"
            | "b/s"
            | "kb/s"
            | "mb/s"
            | "gb/s"
            | "kbps"
            | "mbps"
            | "gbps"
            | "rpm"
            | "w"
            | "mw"
            | "mv"
            | "°c"
            | "°f"
    )
}

fn is_pure_number_token(token: &str) -> bool {
    let cleaned = token.trim_end_matches('%');
    !cleaned.is_empty()
        && cleaned
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '/' | '-'))
        && cleaned.chars().any(|c| c.is_ascii_digit())
}

fn is_numeric_or_ocr_zero_token(token: &str) -> bool {
    is_pure_number_token(token) || token == "o"
}

fn is_composite_telemetry_token(token: &str) -> bool {
    if !token.chars().any(|c| c.is_ascii_digit()) {
        return false;
    }
    const SUFFIXES: &[&str] = &[
        "ms", "fps", "mhz", "ghz", "khz", "hz", "mb/s", "kb/s", "gb/s", "mb", "gb", "kb", "tb",
        "gib", "mib", "%l", "°c", "°f", "oc", "c", "w", "rpm",
    ];
    if SUFFIXES.iter().any(|suffix| {
        token.strip_suffix(suffix).is_some_and(|prefix| {
            !prefix.is_empty()
                && prefix.chars().any(|c| c.is_ascii_digit())
                && (prefix
                    .chars()
                    .all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '%'))
                    || prefix.starts_with("gpu")
                    || prefix.starts_with("cpu")
                    || prefix.starts_with("mem"))
        })
    }) {
        return true;
    }
    token.starts_with("gpu") || token.starts_with("cpu") || token.starts_with("mem")
}

/// Statistics produced by a cached batch translation call.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BatchCacheStats {
    pub cache_hits: usize,
    pub cache_misses: usize,
    pub skipped: usize,
    pub failed: usize,
}

/// Result of a strict cached batch translation pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedBatchOutput {
    pub translations: Vec<String>,
    pub stats: BatchCacheStats,
}

/// Result of a resilient cached batch translation pass where cache hits and successful blocks
/// are always preserved even if some individual blocks fail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResilientBatchOutput {
    pub translations: Vec<String>,
    pub stats: BatchCacheStats,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CacheKey {
    mode: TranslateMode,
    provider: AiProviderPreset,
    tone: TranslationTone,
    source_lang: SourceLanguage,
    target_lang: String,
    normalized_text: String,
}

struct CacheEntry {
    translated: String,
    last_used_tick: u64,
}

struct LruCacheState {
    capacity: usize,
    tick: u64,
    entries: HashMap<CacheKey, CacheEntry>,
}

impl LruCacheState {
    fn new(capacity: usize) -> Self {
        Self {
            capacity,
            tick: 0,
            entries: HashMap::with_capacity(capacity.min(256)),
        }
    }

    fn next_tick(&mut self) -> u64 {
        self.tick = self.tick.wrapping_add(1);
        self.tick
    }

    fn get(&mut self, key: &CacheKey) -> Option<String> {
        let tick = self.next_tick();
        let entry = self.entries.get_mut(key)?;
        entry.last_used_tick = tick;
        Some(entry.translated.clone())
    }

    fn insert(&mut self, key: CacheKey, translated: String) {
        if self.capacity == 0 {
            return;
        }
        let tick = self.next_tick();
        if let Some(existing) = self.entries.get_mut(&key) {
            existing.translated = translated;
            existing.last_used_tick = tick;
            return;
        }

        if self.entries.len() >= self.capacity
            && let Some(oldest_key) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used_tick)
                .map(|(k, _)| k.clone())
        {
            self.entries.remove(&oldest_key);
        }

        self.entries.insert(
            key,
            CacheEntry {
                translated,
                last_used_tick: tick,
            },
        );
    }

    fn clear(&mut self) -> usize {
        let count = self.entries.len();
        self.entries.clear();
        self.entries.shrink_to_fit();
        count
    }
}

/// Bounded in-memory LRU translation cache keyed by
/// `(mode, provider, tone, source_lang, target_lang, normalized_text)`.
pub struct CachedTranslator<T> {
    inner: T,
    mode: TranslateMode,
    provider: AiProviderPreset,
    tone: TranslationTone,
    source_lang: SourceLanguage,
    cache: Mutex<LruCacheState>,
}

impl<T> CachedTranslator<T> {
    pub fn new(
        inner: T,
        mode: TranslateMode,
        source_lang: SourceLanguage,
        capacity: usize,
    ) -> Self {
        Self {
            inner,
            mode,
            provider: match mode {
                TranslateMode::Fast => AiProviderPreset::Instant,
                TranslateMode::Smart => AiProviderPreset::Groq,
            },
            tone: TranslationTone::Casual,
            source_lang,
            cache: Mutex::new(LruCacheState::new(capacity)),
        }
    }

    pub fn inner(&self) -> &T {
        &self.inner
    }

    pub fn inner_mut(&mut self) -> &mut T {
        &mut self.inner
    }

    pub fn mode(&self) -> TranslateMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: TranslateMode) {
        self.mode = mode;
    }

    pub fn provider(&self) -> AiProviderPreset {
        self.provider
    }

    pub fn set_provider(&mut self, provider: AiProviderPreset) {
        self.provider = provider;
        self.mode = provider.translate_mode();
    }

    pub fn tone(&self) -> TranslationTone {
        self.tone
    }

    pub fn set_tone(&mut self, tone: TranslationTone) {
        self.tone = tone;
    }

    pub fn source_lang(&self) -> SourceLanguage {
        self.source_lang
    }

    pub fn set_source_lang(&mut self, source_lang: SourceLanguage) {
        self.source_lang = source_lang;
    }

    pub fn clear_cache(&self) -> usize {
        self.cache
            .lock()
            .map(|mut state| state.clear())
            .unwrap_or(0)
    }

    pub fn cache_len(&self) -> usize {
        self.cache
            .lock()
            .map(|state| state.entries.len())
            .unwrap_or(0)
    }

    pub fn cache_capacity(&self) -> usize {
        self.cache.lock().map(|state| state.capacity).unwrap_or(0)
    }

    pub fn translate_batch_with(
        &self,
        cache_mode: TranslateMode,
        source_lang: SourceLanguage,
        translator: &dyn Translator,
        texts: &[&str],
        target_lang: &str,
    ) -> Result<CachedBatchOutput, TranslationError> {
        let mut results: Vec<Option<String>> = vec![None; texts.len()];
        let mut stats = BatchCacheStats::default();
        let target_norm = target_lang.trim().to_ascii_lowercase();

        let mut miss_texts: Vec<String> = Vec::new();
        let mut miss_keys: Vec<CacheKey> = Vec::new();
        let mut miss_lookup: HashMap<CacheKey, usize> = HashMap::new();
        let mut miss_targets: Vec<(usize, usize)> = Vec::new();

        {
            let mut state = self
                .cache
                .lock()
                .map_err(|_| TranslationError::Backend("translation cache lock poisoned".into()))?;

            for (idx, raw) in texts.iter().enumerate() {
                if !should_translate_text(raw) {
                    results[idx] = Some((*raw).to_string());
                    stats.skipped += 1;
                    continue;
                }

                let normalized = normalize_cache_text(raw);
                let key = CacheKey {
                    mode: cache_mode,
                    provider: self.provider,
                    tone: self.tone,
                    source_lang,
                    target_lang: target_norm.clone(),
                    normalized_text: normalized,
                };

                if let Some(hit) = state.get(&key) {
                    results[idx] = Some(hit);
                    stats.cache_hits += 1;
                    continue;
                }

                stats.cache_misses += 1;
                let miss_idx = if let Some(&existing) = miss_lookup.get(&key) {
                    existing
                } else {
                    let next_idx = miss_texts.len();
                    miss_lookup.insert(key.clone(), next_idx);
                    miss_keys.push(key);
                    miss_texts.push((*raw).to_string());
                    next_idx
                };
                miss_targets.push((idx, miss_idx));
            }
        }

        if !miss_texts.is_empty() {
            let refs: Vec<&str> = miss_texts.iter().map(String::as_str).collect();
            let translated =
                translator.translate_batch(&refs, Some(source_lang.google_sl()), target_lang)?;
            if translated.len() != miss_texts.len() {
                return Err(TranslationError::Backend(format!(
                    "translator '{}' returned {} items for {} inputs",
                    translator.name(),
                    translated.len(),
                    miss_texts.len()
                )));
            }

            if let Ok(mut state) = self.cache.lock() {
                for (key, value) in miss_keys.into_iter().zip(translated.iter()) {
                    state.insert(key, value.clone());
                }
            }

            for (result_idx, miss_idx) in miss_targets {
                results[result_idx] = Some(translated[miss_idx].clone());
            }
        }

        let translations = results
            .into_iter()
            .zip(texts.iter())
            .map(|(opt, orig)| opt.unwrap_or_else(|| (*orig).to_string()))
            .collect();

        Ok(CachedBatchOutput {
            translations,
            stats,
        })
    }

    /// Best-effort batch translation that NEVER discards cache hits or successful blocks when
    /// another block fails. An empty `Ok("")` indicates an intentionally skipped block (e.g.
    /// detected as already Indonesian) and IS cached so it stays skipped in 0 ms on re-scan.
    pub fn translate_batch_best_effort<F>(
        &self,
        cache_mode: TranslateMode,
        source_lang: SourceLanguage,
        texts: &[&str],
        target_lang: &str,
        mut translate_misses: F,
    ) -> ResilientBatchOutput
    where
        F: FnMut(&[&str]) -> Vec<Result<String, TranslationError>>,
    {
        let mut results: Vec<Option<String>> = vec![None; texts.len()];
        let mut stats = BatchCacheStats::default();
        let mut errors = Vec::new();
        let target_norm = target_lang.trim().to_ascii_lowercase();

        let mut miss_texts: Vec<String> = Vec::new();
        let mut miss_keys: Vec<CacheKey> = Vec::new();
        let mut miss_lookup: HashMap<CacheKey, usize> = HashMap::new();
        let mut miss_targets: Vec<(usize, usize)> = Vec::new();

        if let Ok(mut state) = self.cache.lock() {
            for (idx, raw) in texts.iter().enumerate() {
                if !should_translate_text(raw) {
                    results[idx] = Some(String::new());
                    stats.skipped += 1;
                    continue;
                }

                let normalized = normalize_cache_text(raw);
                let key = CacheKey {
                    mode: cache_mode,
                    provider: self.provider,
                    tone: self.tone,
                    source_lang,
                    target_lang: target_norm.clone(),
                    normalized_text: normalized,
                };

                if let Some(hit) = state.get(&key) {
                    results[idx] = Some(hit);
                    stats.cache_hits += 1;
                    continue;
                }

                stats.cache_misses += 1;
                let miss_idx = if let Some(&existing) = miss_lookup.get(&key) {
                    existing
                } else {
                    let next_idx = miss_texts.len();
                    miss_lookup.insert(key.clone(), next_idx);
                    miss_keys.push(key);
                    miss_texts.push((*raw).to_string());
                    next_idx
                };
                miss_targets.push((idx, miss_idx));
            }
        }

        if !miss_texts.is_empty() {
            let refs: Vec<&str> = miss_texts.iter().map(String::as_str).collect();
            let outcomes = translate_misses(&refs);

            let mut resolved_misses: Vec<Result<String, String>> =
                Vec::with_capacity(miss_texts.len());

            for (miss_idx, key) in miss_keys.into_iter().enumerate() {
                match outcomes.get(miss_idx) {
                    Some(Ok(translated)) => {
                        if let Ok(mut state) = self.cache.lock() {
                            state.insert(key, translated.clone());
                        }
                        resolved_misses.push(Ok(translated.clone()));
                    }
                    Some(Err(err)) => {
                        let msg = err.to_string();
                        if !errors.contains(&msg) {
                            errors.push(msg.clone());
                        }
                        resolved_misses.push(Err(msg));
                    }
                    None => {
                        let msg = "translator returned fewer results than inputs".to_string();
                        if !errors.contains(&msg) {
                            errors.push(msg.clone());
                        }
                        resolved_misses.push(Err(msg));
                    }
                }
            }

            for (result_idx, miss_idx) in miss_targets {
                match &resolved_misses[miss_idx] {
                    Ok(translated) => results[result_idx] = Some(translated.clone()),
                    Err(_) => {
                        stats.failed += 1;
                        results[result_idx] = Some(format!("[!] {}", texts[result_idx]));
                    }
                }
            }
        }

        let translations = results
            .into_iter()
            .zip(texts.iter())
            .map(|(opt, orig)| opt.unwrap_or_else(|| (*orig).to_string()))
            .collect();

        ResilientBatchOutput {
            translations,
            stats,
            errors,
        }
    }
}

impl<T: Translator> CachedTranslator<T> {
    pub fn translate_batch_cached(
        &self,
        texts: &[&str],
        source_lang: SourceLanguage,
        target_lang: &str,
    ) -> Result<CachedBatchOutput, TranslationError> {
        self.translate_batch_with(self.mode, source_lang, &self.inner, texts, target_lang)
    }
}

impl<T: Translator> Translator for CachedTranslator<T> {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn translate(
        &self,
        text: &str,
        source_lang: Option<&str>,
        target_lang: &str,
    ) -> Result<String, TranslationError> {
        let lang = source_lang
            .and_then(SourceLanguage::parse_lossy)
            .unwrap_or(self.source_lang);
        let mut out = self.translate_batch_cached(&[text], lang, target_lang)?;
        Ok(out.translations.pop().unwrap_or_else(|| text.to_string()))
    }

    fn translate_batch(
        &self,
        texts: &[&str],
        source_lang: Option<&str>,
        target_lang: &str,
    ) -> Result<Vec<String>, TranslationError> {
        let lang = source_lang
            .and_then(SourceLanguage::parse_lossy)
            .unwrap_or(self.source_lang);
        Ok(self
            .translate_batch_cached(texts, lang, target_lang)?
            .translations)
    }
}

/// Unique token used between blocks in a single batched Google Translate request.
pub const BATCH_DELIMITER_TOKEN: &str = "⟦987654⟧";

/// Packs multiple text blocks into sub-batches whose raw UTF-8 length stays within `max_chars`
/// and item count stays within `max_items`.
pub fn pack_delimited_batches(
    texts: &[&str],
    max_chars: usize,
    max_items: usize,
) -> Vec<(usize, usize, String)> {
    if texts.is_empty() {
        return Vec::new();
    }

    let separator = format!("\n{BATCH_DELIMITER_TOKEN}\n");
    let char_limit = max_chars.max(128);
    let item_limit = max_items.max(1);
    let mut batches = Vec::new();
    let mut start = 0;

    while start < texts.len() {
        let mut end = start;
        let mut payload = String::new();

        while end < texts.len() && (end - start) < item_limit {
            let piece = texts[end];
            let extra = if end == start {
                piece.len()
            } else {
                separator.len() + piece.len()
            };

            if end > start && payload.len() + extra > char_limit {
                break;
            }

            if end > start {
                payload.push_str(&separator);
            }
            payload.push_str(piece);
            end += 1;
        }

        batches.push((start, end, payload));
        start = end;
    }

    batches
}

/// Splits a batched translation response back into `expected_count` blocks.
pub fn split_delimited_batch(translated: &str, expected_count: usize) -> Option<Vec<String>> {
    if expected_count == 0 {
        return Some(Vec::new());
    }
    if expected_count == 1 {
        return Some(vec![translated.trim().to_string()]);
    }

    let raw_parts: Vec<&str> = if translated.contains(BATCH_DELIMITER_TOKEN) {
        translated.split(BATCH_DELIMITER_TOKEN).collect()
    } else {
        let normalized = translated
            .replace("⟦ 987654 ⟧", BATCH_DELIMITER_TOKEN)
            .replace("⟦987654 ⟧", BATCH_DELIMITER_TOKEN)
            .replace("⟦ 987654⟧", BATCH_DELIMITER_TOKEN);
        if !normalized.contains(BATCH_DELIMITER_TOKEN) {
            return None;
        }
        let owned: Vec<String> = normalized
            .split(BATCH_DELIMITER_TOKEN)
            .map(|s| s.trim().to_string())
            .collect();
        return if owned.len() == expected_count {
            Some(owned)
        } else {
            None
        };
    };

    if raw_parts.len() != expected_count {
        return None;
    }

    Some(raw_parts.into_iter().map(|s| s.trim().to_string()).collect())
}

/// Extracts the JSON array slice `[...]` from an LLM completion, stripping optional Markdown
/// code fences (`` ```json ... ``` ``) or brief surrounding prose.
pub fn extract_json_array_slice(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    let unfenced = if let Some(rest) = trimmed.strip_prefix("```") {
        let after_lang = rest
            .find('\n')
            .map(|idx| &rest[idx + 1..])
            .unwrap_or(rest);
        after_lang
            .rfind("```")
            .map(|end| after_lang[..end].trim())
            .unwrap_or(after_lang.trim())
    } else {
        trimmed
    };

    let start = unfenced.find('[')?;
    let end = unfenced.rfind(']')?;
    if end <= start {
        return None;
    }
    Some(&unfenced[start..=end])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct CountingTranslator {
        calls: AtomicUsize,
        items_translated: AtomicUsize,
        prefix: String,
    }

    impl CountingTranslator {
        fn new(prefix: &str) -> Self {
            Self {
                calls: AtomicUsize::new(0),
                items_translated: AtomicUsize::new(0),
                prefix: prefix.to_string(),
            }
        }

        fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }

        fn items_translated(&self) -> usize {
            self.items_translated.load(Ordering::SeqCst)
        }
    }

    impl Translator for CountingTranslator {
        fn name(&self) -> &str {
            "counting-mock"
        }

        fn translate(
            &self,
            text: &str,
            source_lang: Option<&str>,
            target_lang: &str,
        ) -> Result<String, TranslationError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.items_translated.fetch_add(1, Ordering::SeqCst);
            let sl = source_lang.unwrap_or("auto");
            Ok(format!("[{}:{sl}->{target_lang}] {text}", self.prefix))
        }

        fn translate_batch(
            &self,
            texts: &[&str],
            source_lang: Option<&str>,
            target_lang: &str,
        ) -> Result<Vec<String>, TranslationError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.items_translated
                .fetch_add(texts.len(), Ordering::SeqCst);
            let sl = source_lang.unwrap_or("auto");
            Ok(texts
                .iter()
                .map(|t| format!("[{}:{sl}->{target_lang}] {t}", self.prefix))
                .collect())
        }
    }

    #[test]
    fn translate_config_and_ai_presets_have_expected_defaults() {
        let cfg = TranslateConfig::default();
        assert_eq!(cfg.source_lang, SourceLanguage::English);
        assert_eq!(cfg.provider, AiProviderPreset::Instant);
        assert_eq!(cfg.tone, TranslationTone::Casual);
        assert_eq!(cfg.target_lang, "id");

        assert_eq!(
            AiProviderPreset::Groq.endpoint_url(),
            Some("https://api.groq.com/openai/v1/chat/completions")
        );
        assert_eq!(
            AiProviderPreset::Groq.default_model(),
            Some("llama-3.3-70b-versatile")
        );
        assert_eq!(
            AiProviderPreset::Groq.console_url(),
            Some("https://console.groq.com/keys")
        );

        assert_eq!(
            AiProviderPreset::Gemini.endpoint_url(),
            Some("https://generativelanguage.googleapis.com/v1beta/openai/chat/completions")
        );
        assert_eq!(
            AiProviderPreset::Gemini.default_model(),
            Some("gemini-2.5-flash")
        );
        assert_eq!(
            AiProviderPreset::Gemini.console_url(),
            Some("https://aistudio.google.com/apikey")
        );

        assert_eq!(
            AiProviderPreset::parse_lossy("groq"),
            Some(AiProviderPreset::Groq)
        );
        assert_eq!(
            AiProviderPreset::parse_lossy("gemini"),
            Some(AiProviderPreset::Gemini)
        );
        assert_eq!(
            TranslationTone::parse_lossy("santai"),
            Some(TranslationTone::Casual)
        );
        assert_eq!(
            TranslationTone::parse_lossy("rapi"),
            Some(TranslationTone::Polished)
        );
        assert_eq!(mask_api_key("gsk_abcdef1234567890"), "gsk_••••7890");
    }

    #[test]
    fn detects_hanzi_english_and_auto_skips_indonesian_blocks() {
        // Hanzi Simplified & Traditional
        assert_eq!(
            detect_block_language("请按下确认键开启隐藏的宝箱。"),
            DetectedBlockLanguage::ChineseSimplified
        );
        assert_eq!(
            detect_block_language("確定"),
            DetectedBlockLanguage::ChineseTraditional
        );
        assert_eq!(
            detect_block_language("确定"),
            DetectedBlockLanguage::ChineseSimplified
        );
        assert_eq!(
            detect_block_language("這是一個繁體中文測試，請按下確認鍵。"),
            DetectedBlockLanguage::ChineseTraditional
        );

        // Indonesian text -> must be detected as Indonesian (auto-skip)
        assert_eq!(
            detect_block_language("Ini adalah teks bahasa Indonesia yang tidak boleh diterjemahkan ulang."),
            DetectedBlockLanguage::Indonesian
        );
        assert_eq!(
            detect_block_language("Tanpa file tersebut, aplikasi langsung siap dipakai dengan cepat."),
            DetectedBlockLanguage::Indonesian
        );
        assert_eq!(
            detect_block_language("Gila, ini beneran sudah jadi aplikasinya!"),
            DetectedBlockLanguage::Indonesian
        );
        assert_eq!(
            detect_block_language("Di mana kamu harus pergi sekarang?"),
            DetectedBlockLanguage::Indonesian
        );

        // English game text (including "mana"!) -> must remain English, NEVER Indonesian!
        assert_eq!(
            detect_block_language("Checkpoints replenish your life, mana, and flasks."),
            DetectedBlockLanguage::English
        );
        assert_eq!(
            detect_block_language("If you die, you can respawn at the last active checkpoint."),
            DetectedBlockLanguage::English
        );
        assert_eq!(
            detect_block_language("YOU HAVE GAINED A PASSIVE POINT!"),
            DetectedBlockLanguage::English
        );
    }

    #[test]
    fn naturalizes_stiff_indonesian_game_translations() {
        let raw = "Pos pemeriksaan mengisi kembali nyawa, mana, dan termos Anda .";
        assert_eq!(
            naturalize_indonesian_translation(raw),
            "Checkpoint memulihkan HP, mana, dan flask kamu."
        );
        assert_eq!(
            crate::slang::naturalize_indonesian_with_tone(raw, TranslationTone::Polished),
            "Checkpoint memulihkan HP, mana, dan flask Anda."
        );

        let raw2 = "Mengurangi waktu pendinginan keterampilan dan meningkatkan kerusakan fisik serta serangan kritis.";
        assert_eq!(
            naturalize_indonesian_translation(raw2),
            "Mengurangi cooldown skill dan meningkatkan damage fisik serta crit."
        );

        assert_eq!(
            preprocess_ocr_text_for_translation(
                "Ifyou replen- ish your life , mana .",
                SourceLanguage::English
            ),
            "If you replenish your life, mana."
        );
    }

    #[test]
    fn detects_effectively_unchanged_text() {
        assert!(is_effectively_unchanged("CHECKPOINT", "checkpoint"));
        assert!(is_effectively_unchanged("Hello!", ""));
        assert!(is_effectively_unchanged("Ini sudah bahasa Indonesia.", "Ini sudah bahasa Indonesia."));
        assert!(!is_effectively_unchanged("Press E to interact", "Tekan E untuk berinteraksi"));
    }

    #[test]
    fn cached_translator_hits_on_repeated_and_whitespace_normalized_text() {
        let cached = CachedTranslator::new(
            CountingTranslator::new("id"),
            TranslateMode::Fast,
            SourceLanguage::English,
            100,
        );

        let first = cached
            .translate_batch_cached(
                &["Press E", "100/100", "Press   E", "Inventory"],
                SourceLanguage::English,
                "id",
            )
            .unwrap();
        assert_eq!(first.stats.cache_hits, 0);
        assert_eq!(first.stats.cache_misses, 3);
        assert_eq!(first.stats.skipped, 1);
        assert_eq!(first.translations[1], "100/100");
        assert_eq!(first.translations[0], "[id:en->id] Press E");
        assert_eq!(first.translations[2], "[id:en->id] Press E");
        assert_eq!(cached.inner().calls(), 1);
        assert_eq!(cached.inner().items_translated(), 2);
        assert_eq!(cached.cache_len(), 2);

        let second = cached
            .translate_batch_cached(
                &["  Press E ", "Inventory", "12:34"],
                SourceLanguage::English,
                "id",
            )
            .unwrap();
        assert_eq!(second.stats.cache_hits, 2);
        assert_eq!(second.stats.cache_misses, 0);
        assert_eq!(second.stats.skipped, 1);
        assert_eq!(cached.inner().calls(), 1);

        assert_eq!(cached.clear_cache(), 2);
        assert_eq!(cached.cache_len(), 0);
    }

    #[test]
    fn cached_translator_evicts_least_recently_used_entry() {
        let cached = CachedTranslator::new(
            CountingTranslator::new("t"),
            TranslateMode::Fast,
            SourceLanguage::English,
            2,
        );

        cached.translate("Alpha", None, "id").unwrap();
        cached.translate("Beta", None, "id").unwrap();
        cached.translate("Alpha", None, "id").unwrap();
        cached.translate("Gamma", None, "id").unwrap();
        assert_eq!(cached.cache_len(), 2);
        assert_eq!(cached.inner().calls(), 3);

        cached.translate("Alpha", None, "id").unwrap();
        assert_eq!(cached.inner().calls(), 3);

        cached.translate("Beta", None, "id").unwrap();
        assert_eq!(cached.inner().calls(), 4);
    }

    #[test]
    fn best_effort_preserves_cache_hits_and_partial_successes() {
        let cached = CachedTranslator::new(
            CountingTranslator::new("ok"),
            TranslateMode::Fast,
            SourceLanguage::English,
            10,
        );
        cached.translate("Reaching Clearfell", None, "id").unwrap();

        let out = cached.translate_batch_best_effort(
            TranslateMode::Fast,
            SourceLanguage::English,
            &[
                "Reaching Clearfell",
                "Checkpoints replenish your life, mana, and flasks.",
                "Broken block",
            ],
            "id",
            |misses| {
                assert_eq!(misses.len(), 2);
                vec![
                    Ok("Checkpoint memulihkan HP, mana, dan flask.".into()),
                    Err(TranslationError::RateLimited("HTTP 429".into())),
                ]
            },
        );

        assert_eq!(out.stats.cache_hits, 1);
        assert_eq!(out.stats.cache_misses, 2);
        assert_eq!(out.stats.failed, 1);
        assert_eq!(out.translations[0], "[ok:en->id] Reaching Clearfell");
        assert_eq!(
            out.translations[1],
            "Checkpoint memulihkan HP, mana, dan flask."
        );
        assert_eq!(out.translations[2], "[!] Broken block");
        assert_eq!(cached.cache_len(), 2);
    }

    #[test]
    fn cache_isolates_source_languages_and_modes() {
        let cached = CachedTranslator::new(
            CountingTranslator::new("fast"),
            TranslateMode::Fast,
            SourceLanguage::English,
            16,
        );
        let smart_mock = CountingTranslator::new("smart");

        let en = cached
            .translate_batch_with(
                TranslateMode::Fast,
                SourceLanguage::English,
                cached.inner(),
                &["确定"],
                "id",
            )
            .unwrap();
        let zh_cn = cached
            .translate_batch_with(
                TranslateMode::Fast,
                SourceLanguage::ChineseSimplified,
                cached.inner(),
                &["确定"],
                "id",
            )
            .unwrap();
        let zh_tw = cached
            .translate_batch_with(
                TranslateMode::Fast,
                SourceLanguage::ChineseTraditional,
                cached.inner(),
                &["确定"],
                "id",
            )
            .unwrap();
        let zh_cn_smart = cached
            .translate_batch_with(
                TranslateMode::Smart,
                SourceLanguage::ChineseSimplified,
                &smart_mock,
                &["确定"],
                "id",
            )
            .unwrap();

        assert_eq!(en.translations[0], "[fast:en->id] 确定");
        assert_eq!(zh_cn.translations[0], "[fast:zh-CN->id] 确定");
        assert_eq!(zh_tw.translations[0], "[fast:zh-TW->id] 确定");
        assert_eq!(zh_cn_smart.translations[0], "[smart:zh-CN->id] 确定");
        assert_eq!(cached.cache_len(), 4);
    }

    #[test]
    fn filters_hardware_hud_telemetry_while_preserving_short_chinese_ui_labels() {
        let hud_samples = [
            "16 MS",
            "16 MS 64 FPS",
            "•16 MS 62 FPS",
            "MEM: 726 MB",
            "HEM: 928 MB",
            "•EM: 1.4 GB",
            "GPU",
            "GPU: 1",
            "DRIVE: O MB/S SHADER: O",
            "100% 88 oc 3109 MHz 27.3 W",
            "66•C 3111 MHz IOW ¯LAT I",
            "NIA I GPU 0% O•C OMHz OV OW NIA OMHz I CPU",
            "61 •C 2788MHz 16.8W FLAT",
            "FPS NIA NIA I GPU 0% 0 •C OMHz OV OW N/A O MHz I CPU 10% 56 •C 2545MHz 16.9W I FLAT MA NM",
        ];

        for sample in hud_samples {
            assert!(is_hardware_hud_metric(sample), "HUD missed: {sample:?}");
            assert!(!should_translate_text(sample), "HUD not skipped: {sample:?}");
        }

        for real in [
            "确定",
            "攻击",
            "返回",
            "是",
            "否",
            "Press E to interact",
            "A flat tire on the road",
            "flat",
        ] {
            assert!(!is_hardware_hud_metric(real), "false HUD: {real:?}");
            assert!(should_translate_text(real), "real text skipped: {real:?}");
        }
    }

    #[test]
    fn packs_and_splits_game_multi_block_batches_with_punctuation_and_newlines() {
        let inputs = [
            "Checkpoints replenish your life, mana, and flasks.",
            "Quest: Reaching Clearfell\nSearch for the Miller & find safety!",
            "CHECKPOINT",
        ];
        let batches = pack_delimited_batches(&inputs, 900, 10);
        assert_eq!(batches.len(), 1);
        let simulated = format!(
            "A\n{BATCH_DELIMITER_TOKEN}\nB\nC\n{BATCH_DELIMITER_TOKEN}\nD"
        );
        assert_eq!(
            split_delimited_batch(&simulated, 3),
            Some(vec!["A".into(), "B\nC".into(), "D".into()])
        );
    }

    #[test]
    fn extracts_llm_json_array_from_fenced_and_raw_responses() {
        let fenced = "Here is the translation:\n```json\n[\"Halo\", \"\"]\n```\n";
        assert_eq!(extract_json_array_slice(fenced), Some("[\"Halo\", \"\"]"));
    }
}
