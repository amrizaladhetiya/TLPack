use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tlpack_core::{
    AiProviderPreset, BatchCacheStats, CachedTranslator, DetectedBlockLanguage, SourceLanguage,
    TextBlock, TranslateMode, TranslationError, TranslationTone, Translator, detect_block_language,
    extract_json_array_slice, is_effectively_unchanged, naturalize_indonesian_with_tone,
    pack_delimited_batches, preprocess_english_slang_and_idioms,
    preprocess_ocr_text_for_translation, split_delimited_batch,
};

use crate::config::{AppConfig, LlmConfig};
use crate::http::{WinHttpClient, url_encode};

const GOOGLE_TIMEOUT_MS: u32 = 10_000;
const GOOGLE_429_COOLDOWN_SECS: u64 = 60;
const GOOGLE_MAX_RAW_BATCH_CHARS: usize = 900;
const GOOGLE_MAX_BATCH_ITEMS: usize = 10;

/// Sample English slang + RPG sentence used by Dashboard "Tes Key" and `--self-test`.
pub const SLANG_TEST_SENTENCE: &str =
    "Wait, are you out of your mind?! No way we're beating this boss without healing flasks.";

/// Parsed result from Google Translate endpoints including detected source language (`response[2]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoogleTranslateOutput {
    pub text: String,
    pub detected_lang: Option<String>,
}

#[derive(Clone, Copy)]
enum GoogleEndpoint {
    GoogleApisGtx,
    GoogleComChromeEx,
    Clients5ChromeEx,
}

impl GoogleEndpoint {
    const ALL: [Self; 3] = [
        Self::GoogleApisGtx,
        Self::GoogleComChromeEx,
        Self::Clients5ChromeEx,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::GoogleApisGtx => "translate.googleapis.com(gtx)",
            Self::GoogleComChromeEx => "translate.google.com(dict-chrome-ex)",
            Self::Clients5ChromeEx => "clients5.google.com(dict-chrome-ex)",
        }
    }

    fn url(self, sl: &str, tl: &str) -> String {
        let sl_enc = url_encode(sl);
        let tl_enc = url_encode(tl);
        match self {
            Self::GoogleApisGtx => format!(
                "https://translate.googleapis.com/translate_a/single?client=gtx&sl={sl_enc}&tl={tl_enc}&dt=t"
            ),
            Self::GoogleComChromeEx => format!(
                "https://translate.google.com/translate_a/single?client=dict-chrome-ex&sl={sl_enc}&tl={tl_enc}&dt=t"
            ),
            Self::Clients5ChromeEx => format!(
                "https://clients5.google.com/translate_a/t?client=dict-chrome-ex&sl={sl_enc}&tl={tl_enc}"
            ),
        }
    }

    fn parse_response(self, body: &str) -> Result<GoogleTranslateOutput, TranslationError> {
        match self {
            Self::GoogleApisGtx | Self::GoogleComChromeEx => parse_google_single_response(body),
            Self::Clients5ChromeEx => parse_google_clients5_response(body),
        }
    }
}

/// Instant Free Mode translator using WinHTTP POST + 3-endpoint Google failover (with 60s HTTP 429
/// cooldown per endpoint) + English slang/idiom pre-processing + Indonesian tone naturalizer +
/// `response[2] == "id"` auto-skip.
pub struct GoogleFastTranslator {
    http: WinHttpClient,
    cooldown_until: Mutex<[Option<Instant>; 3]>,
}

impl GoogleFastTranslator {
    pub fn new() -> Result<Self, TranslationError> {
        let http = WinHttpClient::new(GOOGLE_TIMEOUT_MS).map_err(TranslationError::Network)?;
        Ok(Self {
            http,
            cooldown_until: Mutex::new([None; 3]),
        })
    }

    fn ordered_endpoints(&self) -> Vec<(usize, GoogleEndpoint)> {
        let now = Instant::now();
        let cooldowns = self
            .cooldown_until
            .lock()
            .map(|g| *g)
            .unwrap_or([None; 3]);

        let mut healthy = Vec::with_capacity(3);
        let mut cooled = Vec::with_capacity(3);
        for (idx, ep) in GoogleEndpoint::ALL.into_iter().enumerate() {
            if cooldowns[idx].is_some_and(|until| now < until) {
                cooled.push((idx, ep));
            } else {
                healthy.push((idx, ep));
            }
        }
        // Try healthy endpoints first; only fall back to rate-limited ones if all 3 are on cooldown.
        healthy.extend(cooled);
        healthy
    }

    fn mark_rate_limited(&self, idx: usize) {
        if let Ok(mut guard) = self.cooldown_until.lock()
            && idx < guard.len()
        {
            guard[idx] = Some(Instant::now() + Duration::from_secs(GOOGLE_429_COOLDOWN_SECS));
        }
    }

    fn translate_raw(
        &self,
        text: &str,
        source_lang: SourceLanguage,
        target_lang: &str,
    ) -> Result<GoogleTranslateOutput, TranslationError> {
        let sl = source_lang.google_sl();
        let tl = target_lang.trim();
        let form_body = format!("q={}", url_encode(text));

        let mut last_err: Option<TranslationError> = None;

        for (ep_idx, endpoint) in self.ordered_endpoints() {
            let url = endpoint.url(sl, tl);
            let resp = match self.http.post_form(
                &url,
                &[
                    ("Accept", "application/json, text/plain, */*"),
                    ("Accept-Language", "en-US,en;q=0.9,id;q=0.8"),
                ],
                form_body.as_bytes(),
            ) {
                Ok(resp) => resp,
                Err(err) => {
                    log_warn!("{} network error: {err}", endpoint.name());
                    last_err = Some(TranslationError::Network(format!(
                        "{}: {err}",
                        endpoint.name()
                    )));
                    continue;
                }
            };

            if resp.status == 429 {
                self.mark_rate_limited(ep_idx);
                let snippet = resp.body_snippet(180);
                log_warn!(
                    "{} returned HTTP 429 (cooldown {}s); trying next endpoint. body={snippet:?}",
                    endpoint.name(),
                    GOOGLE_429_COOLDOWN_SECS
                );
                last_err = Some(TranslationError::RateLimited(format!(
                    "{} HTTP 429: {snippet}",
                    endpoint.name()
                )));
                continue;
            }

            if !(200..300).contains(&resp.status) {
                let snippet = resp.body_snippet(180);
                log_warn!(
                    "{} returned HTTP {}; trying next endpoint. body={snippet:?}",
                    endpoint.name(),
                    resp.status
                );
                last_err = Some(TranslationError::Network(format!(
                    "{} HTTP {}: {snippet}",
                    endpoint.name(),
                    resp.status
                )));
                continue;
            }

            let body_text = resp.text_lossy();
            match endpoint.parse_response(&body_text) {
                Ok(output) => return Ok(output),
                Err(err) => {
                    let snippet = resp.body_snippet(180);
                    log_warn!(
                        "{} parse error ({err}); trying next endpoint. body={snippet:?}",
                        endpoint.name()
                    );
                    last_err = Some(err);
                }
            }
        }

        Err(last_err.unwrap_or_else(|| {
            TranslationError::Network("all Google Translate endpoints failed".to_string())
        }))
    }

    fn translate_single_polished(
        &self,
        original: &str,
        preprocessed: &str,
        source_lang: SourceLanguage,
        target_lang: &str,
        tone: TranslationTone,
    ) -> Result<String, TranslationError> {
        let output = self.translate_raw(preprocessed, source_lang, target_lang)?;
        if is_detected_target_language(output.detected_lang.as_deref(), target_lang) {
            return Ok(String::new());
        }
        Ok(polish_fast_translation(
            original,
            &output.text,
            target_lang,
            tone,
        ))
    }

    /// Best-effort batch translation with English slang/idiom preprocessing and tone-aware
    /// Indonesian post-processing.
    pub fn translate_batch_best_effort(
        &self,
        texts: &[&str],
        source_lang: SourceLanguage,
        target_lang: &str,
        tone: TranslationTone,
    ) -> Vec<Result<String, TranslationError>> {
        if texts.is_empty() {
            return Vec::new();
        }

        let preprocessed_owned: Vec<String> = texts
            .iter()
            .map(|t| {
                let ocr_clean = preprocess_ocr_text_for_translation(t, SourceLanguage::English);
                preprocess_english_slang_and_idioms(&ocr_clean, tone)
            })
            .collect();
        let preprocessed_refs: Vec<&str> = preprocessed_owned.iter().map(String::as_str).collect();

        if texts.len() == 1 {
            return vec![self.translate_single_polished(
                texts[0],
                preprocessed_refs[0],
                source_lang,
                target_lang,
                tone,
            )];
        }

        let sub_batches = pack_delimited_batches(
            &preprocessed_refs,
            GOOGLE_MAX_RAW_BATCH_CHARS,
            GOOGLE_MAX_BATCH_ITEMS,
        );
        let mut results = Vec::with_capacity(texts.len());

        for (start, end, payload) in sub_batches {
            let orig_slice = &texts[start..end];
            let prep_slice = &preprocessed_refs[start..end];

            if orig_slice.len() == 1 {
                results.push(self.translate_single_polished(
                    orig_slice[0],
                    prep_slice[0],
                    source_lang,
                    target_lang,
                    tone,
                ));
                continue;
            }

            match self.translate_raw(&payload, source_lang, target_lang) {
                Ok(output) => {
                    if is_detected_target_language(output.detected_lang.as_deref(), target_lang) {
                        for _ in orig_slice {
                            results.push(Ok(String::new()));
                        }
                    } else if let Some(parts) =
                        split_delimited_batch(&output.text, orig_slice.len())
                    {
                        for (orig, translated) in orig_slice.iter().zip(parts) {
                            results.push(Ok(polish_fast_translation(
                                orig,
                                &translated,
                                target_lang,
                                tone,
                            )));
                        }
                    } else {
                        log_warn!(
                            "Google Fast batch delimiter mismatch for {} blocks; falling back per-block.",
                            orig_slice.len()
                        );
                        for (&orig, &prep) in orig_slice.iter().zip(prep_slice.iter()) {
                            results.push(self.translate_single_polished(
                                orig,
                                prep,
                                source_lang,
                                target_lang,
                                tone,
                            ));
                        }
                    }
                }
                Err(batch_err) => {
                    log_warn!(
                        "Google Fast sub-batch ({} blocks) failed ({batch_err}); retrying per-block.",
                        orig_slice.len()
                    );
                    for (&orig, &prep) in orig_slice.iter().zip(prep_slice.iter()) {
                        results.push(self.translate_single_polished(
                            orig,
                            prep,
                            source_lang,
                            target_lang,
                            tone,
                        ));
                    }
                }
            }
        }

        results
    }
}

fn polish_fast_translation(
    original: &str,
    translated: &str,
    target_lang: &str,
    tone: TranslationTone,
) -> String {
    let polished = if target_lang.eq_ignore_ascii_case("id") {
        naturalize_indonesian_with_tone(translated, tone)
    } else {
        translated.trim().to_string()
    };

    if is_effectively_unchanged(original, &polished) {
        String::new()
    } else {
        polished
    }
}

/// Returns `true` when Google Translate's detected source language (`response[2]`) matches the
/// target language (handling `"id"` and legacy `"in"` for Indonesian).
pub fn is_detected_target_language(detected_lang: Option<&str>, target_lang: &str) -> bool {
    let Some(det) = detected_lang else {
        return false;
    };
    let det_base = det
        .trim()
        .to_ascii_lowercase()
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .to_string();
    let target_base = target_lang
        .trim()
        .to_ascii_lowercase()
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .to_string();

    if det_base.is_empty() || target_base.is_empty() {
        return false;
    }

    if target_base == "id" {
        det_base == "id" || det_base == "in"
    } else {
        det_base == target_base
    }
}

impl Translator for GoogleFastTranslator {
    fn name(&self) -> &str {
        "google-fast"
    }

    fn translate(
        &self,
        text: &str,
        source_lang: Option<&str>,
        target_lang: &str,
    ) -> Result<String, TranslationError> {
        let lang = source_lang
            .and_then(SourceLanguage::parse_lossy)
            .unwrap_or(SourceLanguage::English);
        let ocr_clean = preprocess_ocr_text_for_translation(text, SourceLanguage::English);
        let prep = preprocess_english_slang_and_idioms(&ocr_clean, TranslationTone::Casual);
        self.translate_single_polished(text, &prep, lang, target_lang, TranslationTone::Casual)
    }

    fn translate_batch(
        &self,
        texts: &[&str],
        source_lang: Option<&str>,
        target_lang: &str,
    ) -> Result<Vec<String>, TranslationError> {
        let lang = source_lang
            .and_then(SourceLanguage::parse_lossy)
            .unwrap_or(SourceLanguage::English);
        self.translate_batch_best_effort(texts, lang, target_lang, TranslationTone::Casual)
            .into_iter()
            .collect()
    }
}

/// Free OpenAI-compatible AI translator client supporting Groq (`llama-3.3-70b-versatile`) and
/// Google Gemini (`gemini-2.5-flash`) with tone-aware EN -> ID localization prompts.
pub struct LlmSmartClient {
    http: WinHttpClient,
}

#[derive(Serialize)]
struct ChatCompletionRequest<'a> {
    model: &'a str,
    temperature: f32,
    messages: [ChatMessage<'a>; 2],
}

#[derive(Serialize)]
struct ChatMessage<'a> {
    role: &'a str,
    content: &'a str,
}

#[derive(Deserialize)]
struct ChatCompletionResponse {
    choices: Vec<ChatChoice>,
}

#[derive(Deserialize)]
struct ChatChoice {
    message: ChatChoiceMessage,
}

#[derive(Deserialize)]
struct ChatChoiceMessage {
    content: String,
}

impl LlmSmartClient {
    pub fn new(timeout_ms: u32) -> Result<Self, TranslationError> {
        let http = WinHttpClient::new(timeout_ms).map_err(TranslationError::Network)?;
        Ok(Self { http })
    }

    pub fn translate_batch_with_config(
        &self,
        texts: &[&str],
        cfg: &LlmConfig,
        tone: TranslationTone,
        target_lang: &str,
    ) -> Result<Vec<String>, TranslationError> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        if !cfg.is_configured() {
            return Err(TranslationError::Backend(format!(
                "API key {} belum diisi",
                cfg.provider.display_name()
            )));
        }

        let preprocessed: Vec<String> = texts
            .iter()
            .map(|t| preprocess_ocr_text_for_translation(t, SourceLanguage::English))
            .collect();
        let system_prompt = build_en_to_id_llm_prompt(tone, target_lang);

        let user_json = serde_json::to_string(&preprocessed)
            .map_err(|e| TranslationError::Backend(format!("failed to serialize batch: {e}")))?;

        let temperature = match tone {
            TranslationTone::Casual => 0.3,
            TranslationTone::Polished => 0.15,
        };

        let payload = ChatCompletionRequest {
            model: &cfg.model,
            temperature,
            messages: [
                ChatMessage {
                    role: "system",
                    content: &system_prompt,
                },
                ChatMessage {
                    role: "user",
                    content: &user_json,
                },
            ],
        };

        let body = serde_json::to_vec(&payload).map_err(|e| {
            TranslationError::Backend(format!("failed to serialize LLM request JSON: {e}"))
        })?;

        let auth_header = format!("Bearer {}", cfg.api_key);
        let resp = self
            .http
            .post_json(
                &cfg.base_url,
                &[
                    ("Content-Type", "application/json"),
                    ("Authorization", &auth_header),
                    ("Accept", "application/json"),
                ],
                &body,
            )
            .map_err(TranslationError::Network)?;

        if resp.status == 401 || resp.status == 403 {
            return Err(TranslationError::Backend(format!(
                "{} menolak API key (HTTP {}). Periksa kembali key yang ditempel.",
                cfg.provider.display_name(),
                resp.status
            )));
        }
        if resp.status == 429 {
            return Err(TranslationError::RateLimited(format!(
                "{} mencapai batas gratis sementara (HTTP 429)",
                cfg.provider.display_name()
            )));
        }
        if !(200..300).contains(&resp.status) {
            return Err(TranslationError::Network(format!(
                "{} HTTP {}: {}",
                cfg.provider.display_name(),
                resp.status,
                resp.body_snippet(160)
            )));
        }

        let parsed: ChatCompletionResponse = serde_json::from_slice(&resp.body).map_err(|e| {
            TranslationError::Backend(format!(
                "gagal membaca JSON respons {} ({e})",
                cfg.provider.display_name()
            ))
        })?;

        let content = parsed
            .choices
            .first()
            .map(|c| c.message.content.as_str())
            .ok_or_else(|| TranslationError::Backend("AI mengembalikan respons kosong".to_string()))?;

        let array_slice = extract_json_array_slice(content).ok_or_else(|| {
            TranslationError::Backend("respons AI tidak berisi array JSON".to_string())
        })?;

        let translated: Vec<String> = serde_json::from_str(array_slice).map_err(|e| {
            TranslationError::Backend(format!("gagal decode array JSON AI: {e}"))
        })?;

        if translated.len() != texts.len() {
            return Err(TranslationError::Backend(format!(
                "AI mengembalikan {} item, diharapkan {}",
                translated.len(),
                texts.len()
            )));
        }

        Ok(translated
            .into_iter()
            .zip(texts.iter())
            .map(|(item, &orig)| {
                let trimmed = item.trim();
                if trimmed.is_empty() || is_effectively_unchanged(orig, trimmed) {
                    String::new()
                } else {
                    trimmed.to_string()
                }
            })
            .collect())
    }
}

/// Builds the specialized English -> Indonesian localization system prompt tailored to `tone`.
pub fn build_en_to_id_llm_prompt(tone: TranslationTone, target_lang: &str) -> String {
    if !target_lang.eq_ignore_ascii_case("id") {
        return format!(
            "You are an expert game and manga localizer translating English into natural {target_lang}. \
Translate meaning and slang naturally (never word-for-word). If an element is already in {target_lang}, return \"\". \
Return ONLY a valid JSON array of strings with the exact same length and order as input."
        );
    }

    match tone {
        TranslationTone::Casual => "\
Anda adalah lokalisator profesional fansub manga & game RPG dari Bahasa Inggris ke Bahasa Indonesia yang santai, luwes, ekspresif, dan manusiawi.\n\
Input berupa array JSON blok teks dari satu layar.\n\
Aturan wajib:\n\
1. Terjemahkan MAKNA, NUANSA, SARKASME, dan EMOSI secara natural (JANGAN terjemahkan kata per kata seperti mesin!).\n\
2. Pahami bahasa gaul/slang modern, idiom manga, dan istilah internet (mis. 'out of your mind' -> 'sudah gila', 'no way' -> 'mustahil/nggak mungkin', 'we're cooked' -> 'kita tamat', 'my bad' -> 'maaf salahku', 'piece of cake' -> 'gampang banget', 'for real/no cap' -> 'seriusan/nggak bohong', 'give me a break' -> 'yang bener aja', 'wtf', 'nvm', 'tbh', 'idk') menjadi bahasa percakapan Indonesia yang enak dibaca.\n\
3. Gunakan gaya percakapan akrab (aku/kamu) untuk dialog manga/game, dan perbaiki salah spasi/tanda hubung ringan dari OCR bila maknanya jelas.\n\
4. Pertahankan istilah game umum yang lazim dipakai gamer Indonesia (HP, MP, Mana, Cooldown, Crit, Buff, Debuff, Stun, Damage, Skill, Passive, Ultimate, Boss, Respawn, Checkpoint, Flask, Potion, Quest, Loot, Build, Nerf, Aggro, DPS, Tank, Healer, NPC, GG, AFK).\n\
5. PENTING: Jika suatu elemen SUDAH berbahasa Indonesia (atau hanya nama/simbol yang tidak perlu diterjemahkan), kembalikan string kosong \"\" untuk elemen itu.\n\
6. Kembalikan HANYA array JSON string yang valid dengan panjang dan urutan PERSIS SAMA dengan input. Tanpa penjelasan atau markdown."
            .to_string(),
        TranslationTone::Polished => "\
Anda adalah penerjemah profesional artikel, berita, dokumentasi, dan bacaan dari Bahasa Inggris ke Bahasa Indonesia yang jernih, mengalir, akurat, dan rapi.\n\
Input berupa array JSON blok teks dari satu layar.\n\
Aturan wajib:\n\
1. Terjemahkan makna dan idiom secara kontekstual dan enak dibaca dalam Bahasa Indonesia baku-komunikatif (tidak kaku/literal dan tidak memakai singkatan gaul berlebihan).\n\
2. Pertahankan istilah teknis & game yang lazim dikenal dalam bahasa aslinya (HP, MP, Mana, Cooldown, Crit, Buff, Debuff, Skill, Boss, Checkpoint, Flask, Quest, Loot, Build, DPS, NPC, API, GPU, dll.).\n\
3. Perbaiki salah spasi/tanda hubung ringan akibat OCR bila maknanya jelas.\n\
4. PENTING: Jika suatu elemen SUDAH berbahasa Indonesia, kembalikan string kosong \"\" untuk elemen itu.\n\
5. Kembalikan HANYA array JSON string yang valid dengan panjang dan urutan PERSIS SAMA dengan input. Tanpa penjelasan atau markdown."
            .to_string(),
    }
}

/// Pair of original OCR block and its final translated overlay block.
pub struct TranslatedBlockPair {
    pub original: TextBlock,
    pub rendered: TextBlock,
}

/// Output of translating all OCR [`TextBlock`]s on a screen.
pub struct TranslatedScreenBlocks {
    pub blocks: Vec<TextBlock>,
    pub pairs: Vec<TranslatedBlockPair>,
    pub stats: BatchCacheStats,
    pub skipped_indonesian: usize,
    pub skipped_unchanged: usize,
    pub effective_provider: AiProviderPreset,
    pub fell_back_to_instant: bool,
    pub fallback_reason: Option<String>,
    pub error_message: Option<String>,
}

/// Coordinates Instant (Google + Slang Naturalizer) and Free AI presets (Groq / Gemini),
/// Indonesian auto-skip, tone-isolated LRU caching, and seamless AI -> Instant fallback.
pub struct TranslationService {
    app_config: AppConfig,
    fast_cached: CachedTranslator<GoogleFastTranslator>,
    smart_client: Option<LlmSmartClient>,
}

impl TranslationService {
    pub fn new(app_config: &AppConfig) -> Result<Self, String> {
        let fast = GoogleFastTranslator::new()
            .map_err(|e| format!("failed to initialize GoogleFastTranslator: {e}"))?;
        let smart_client = match LlmSmartClient::new(app_config.llm_timeout_ms) {
            Ok(client) => Some(client),
            Err(err) => {
                log_warn!(
                    "Failed to initialize AI HTTP client ({err}); AI modes will fall back to Instant."
                );
                None
            }
        };

        let mut fast_cached = CachedTranslator::new(
            fast,
            app_config.translate.provider.translate_mode(),
            SourceLanguage::English,
            app_config.translate.cache_capacity,
        );
        fast_cached.set_provider(app_config.translate.provider);
        fast_cached.set_tone(app_config.translate.tone);

        Ok(Self {
            app_config: app_config.clone(),
            fast_cached,
            smart_client,
        })
    }

    pub fn set_provider(&mut self, provider: AiProviderPreset) {
        self.app_config.translate.provider = provider;
        self.app_config.translate.mode = provider.translate_mode();
        self.fast_cached.set_provider(provider);
    }

    pub fn set_tone(&mut self, tone: TranslationTone) {
        self.app_config.translate.tone = tone;
        self.fast_cached.set_tone(tone);
    }

    pub fn set_api_key(&mut self, provider: AiProviderPreset, key: String) {
        self.app_config.set_api_key(provider, key);
    }

    pub fn clear_cache(&self) -> usize {
        self.fast_cached.clear_cache()
    }

    pub fn cache_len(&self) -> usize {
        self.fast_cached.cache_len()
    }

    /// Translates a single sample English sentence in Instant Mode using `tone` (`--self-test`).
    pub fn test_instant_sample(
        &self,
        text: &str,
        tone: TranslationTone,
    ) -> Result<String, TranslationError> {
        self.fast_cached
            .inner()
            .translate_batch_best_effort(
                &[text],
                SourceLanguage::English,
                &self.app_config.translate.target_lang,
                tone,
            )
            .into_iter()
            .next()
            .unwrap_or_else(|| Err(TranslationError::Backend("empty translation output".into())))
    }

    /// Live-tests the stored Groq or Gemini API key using a slang + RPG benchmark sentence.
    pub fn test_provider_key(&self, provider: AiProviderPreset) -> Result<String, String> {
        let Some(cfg) = self.app_config.llm_config_for(provider) else {
            return Err("Mode Instan tidak memerlukan API key.".to_string());
        };
        if !cfg.is_configured() {
            return Err(format!(
                "API key {} masih kosong. Klik 'Ambil Key Gratis' lalu 'Tempel API Key'.",
                provider.display_name()
            ));
        }
        let Some(client) = self.smart_client.as_ref() else {
            return Err("HTTP client AI tidak tersedia.".to_string());
        };
        let tone = self.app_config.translate.tone;
        let out = client
            .translate_batch_with_config(
                &[SLANG_TEST_SENTENCE],
                &cfg,
                tone,
                &self.app_config.translate.target_lang,
            )
            .map_err(|e| e.to_string())?;
        Ok(out.into_iter().next().unwrap_or_default())
    }

    /// Translates all English blocks on screen with Indonesian auto-skip, tone-aware slang
    /// naturalization, and automatic seamless fallback from Groq/Gemini to Instant on any limit
    /// or network issue.
    pub fn translate_blocks(&self, blocks: &[TextBlock]) -> TranslatedScreenBlocks {
        let requested_provider = self.app_config.translate.provider;
        let tone = self.app_config.translate.tone;

        if blocks.is_empty() {
            return TranslatedScreenBlocks {
                blocks: Vec::new(),
                pairs: Vec::new(),
                stats: BatchCacheStats::default(),
                skipped_indonesian: 0,
                skipped_unchanged: 0,
                effective_provider: requested_provider,
                fell_back_to_instant: false,
                fallback_reason: None,
                error_message: None,
            };
        }

        let target_lang = self.app_config.translate.target_lang.as_str();
        let target_is_indonesian = target_lang.eq_ignore_ascii_case("id");

        let mut skipped_indonesian = 0usize;
        let mut routed: Vec<(usize, SourceLanguage)> = Vec::with_capacity(blocks.len());

        for (idx, block) in blocks.iter().enumerate() {
            let detected = detect_block_language(&block.text);
            if target_is_indonesian && detected == DetectedBlockLanguage::Indonesian {
                skipped_indonesian += 1;
                continue;
            }
            // Confident English -> explicit `sl=en`; ambiguous short Latin -> `sl=auto` so
            // Google's `response[2] == "id"` can also catch subtle Indonesian lines.
            let sl = match detected {
                DetectedBlockLanguage::AmbiguousLatin => SourceLanguage::Auto,
                _ => SourceLanguage::English,
            };
            routed.push((idx, sl));
        }

        let mut resolved: Vec<Option<String>> = vec![None; blocks.len()];
        let mut total_stats = BatchCacheStats::default();
        let mut all_errors: Vec<String> = Vec::new();
        let mut effective_provider = requested_provider;
        let mut fell_back_to_instant = false;
        let mut fallback_reason: Option<String> = None;

        if !routed.is_empty() {
            let llm_cfg_opt = self
                .app_config
                .llm_config_for(requested_provider)
                .filter(LlmConfig::is_configured);

            let use_ai = requested_provider.is_ai()
                && llm_cfg_opt.is_some()
                && self.smart_client.is_some();

            if requested_provider.is_ai() && !use_ai {
                let reason = format!(
                    "API key {} belum ditempel; otomatis fallback ke Instan (Gratis).",
                    requested_provider.display_name()
                );
                log_warn!("{reason}");
                effective_provider = AiProviderPreset::Instant;
                fell_back_to_instant = true;
                fallback_reason = Some(reason);
            }

            if use_ai
                && let (Some(llm_cfg), Some(smart_client)) = (llm_cfg_opt, self.smart_client.as_ref())
            {
                let batch_texts: Vec<&str> = routed
                    .iter()
                    .map(|&(idx, _)| blocks[idx].text.as_str())
                    .collect();

                let mut ai_fell_back = false;
                let mut ai_fb_msg: Option<String> = None;

                let resilient = self.fast_cached.translate_batch_best_effort(
                    TranslateMode::Smart,
                    SourceLanguage::English,
                    &batch_texts,
                    target_lang,
                    |misses| {
                        match smart_client.translate_batch_with_config(
                            misses,
                            &llm_cfg,
                            tone,
                            target_lang,
                        ) {
                            Ok(translated) => translated.into_iter().map(Ok).collect(),
                            Err(err) => {
                                let msg = format!(
                                    "{} gagal ({err}); otomatis fallback mulus ke Instan (Google).",
                                    requested_provider.display_name()
                                );
                                log_warn!("{msg}");
                                ai_fell_back = true;
                                ai_fb_msg = Some(msg);
                                // Seamless fallback to Instant Free Mode so user still gets translations!
                                self.fast_cached.inner().translate_batch_best_effort(
                                    misses,
                                    SourceLanguage::English,
                                    target_lang,
                                    tone,
                                )
                            }
                        }
                    },
                );

                if ai_fell_back {
                    effective_provider = AiProviderPreset::Instant;
                    fell_back_to_instant = true;
                    fallback_reason = ai_fb_msg;
                }

                accumulate_stats(&mut total_stats, resilient.stats);
                merge_unique_errors(&mut all_errors, resilient.errors);

                for ((orig_idx, _), text) in routed.iter().zip(resilient.translations) {
                    resolved[*orig_idx] = Some(text);
                }
            } else {
                // Instant Mode (Google Fast + Slang/Idiom/Game Naturalizer)
                for bucket_lang in [SourceLanguage::English, SourceLanguage::Auto] {
                    let bucket_indices: Vec<usize> = routed
                        .iter()
                        .filter_map(|&(idx, lang)| (lang == bucket_lang).then_some(idx))
                        .collect();
                    if bucket_indices.is_empty() {
                        continue;
                    }
                    let bucket_texts: Vec<&str> = bucket_indices
                        .iter()
                        .map(|&idx| blocks[idx].text.as_str())
                        .collect();

                    let resilient = self.fast_cached.translate_batch_best_effort(
                        TranslateMode::Fast,
                        bucket_lang,
                        &bucket_texts,
                        target_lang,
                        |misses| {
                            self.fast_cached.inner().translate_batch_best_effort(
                                misses,
                                bucket_lang,
                                target_lang,
                                tone,
                            )
                        },
                    );

                    accumulate_stats(&mut total_stats, resilient.stats);
                    merge_unique_errors(&mut all_errors, resilient.errors);

                    for (orig_idx, text) in bucket_indices.into_iter().zip(resilient.translations) {
                        resolved[orig_idx] = Some(text);
                    }
                }
            }
        }

        let error_message = if all_errors.is_empty() {
            None
        } else {
            let joined = all_errors.join(" | ");
            log_error!("Translation failure ({effective_provider:?}): {joined}");
            Some(joined)
        };

        let mut rendered_blocks = Vec::with_capacity(routed.len());
        let mut pairs = Vec::with_capacity(routed.len());
        let mut skipped_unchanged = 0usize;

        for (orig, maybe_text) in blocks.iter().zip(resolved) {
            let Some(text) = maybe_text else {
                continue;
            };
            let trimmed = text.trim();
            if trimmed.is_empty() {
                skipped_unchanged += 1;
                continue;
            }
            if !trimmed.starts_with("[!]") && is_effectively_unchanged(&orig.text, trimmed) {
                skipped_unchanged += 1;
                continue;
            }

            let rendered = TextBlock {
                text: trimmed.to_string(),
                bounds: orig.bounds,
                lines: orig.lines.clone(),
            };
            pairs.push(TranslatedBlockPair {
                original: orig.clone(),
                rendered: rendered.clone(),
            });
            rendered_blocks.push(rendered);
        }

        TranslatedScreenBlocks {
            blocks: rendered_blocks,
            pairs,
            stats: total_stats,
            skipped_indonesian,
            skipped_unchanged,
            effective_provider,
            fell_back_to_instant,
            fallback_reason,
            error_message,
        }
    }
}

fn accumulate_stats(total: &mut BatchCacheStats, part: BatchCacheStats) {
    total.cache_hits += part.cache_hits;
    total.cache_misses += part.cache_misses;
    total.skipped += part.skipped;
    total.failed += part.failed;
}

fn merge_unique_errors(all: &mut Vec<String>, incoming: Vec<String>) {
    for err in incoming {
        if !all.contains(&err) {
            all.push(err);
        }
    }
}

/// Parses Google Translate `translate_a/single?client=gtx&dt=t` JSON array response.
pub fn parse_google_single_response(body: &str) -> Result<GoogleTranslateOutput, TranslationError> {
    let root: Value = serde_json::from_str(body).map_err(|e| {
        TranslationError::Backend(format!("invalid Google Translate JSON response: {e}"))
    })?;

    let segments = root
        .get(0)
        .and_then(Value::as_array)
        .ok_or_else(|| {
            TranslationError::Backend("Google Translate response missing segments array".into())
        })?;

    let mut combined = String::new();
    for seg in segments {
        if let Some(piece) = seg.get(0).and_then(Value::as_str) {
            combined.push_str(piece);
        }
    }

    if combined.is_empty() && !segments.is_empty() {
        return Err(TranslationError::Backend(
            "Google Translate returned empty translated segments".into(),
        ));
    }

    let detected_lang = root
        .get(2)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    Ok(GoogleTranslateOutput {
        text: combined,
        detected_lang,
    })
}

/// Parses `clients5.google.com/translate_a/t?client=dict-chrome-ex` response.
pub fn parse_google_clients5_response(
    body: &str,
) -> Result<GoogleTranslateOutput, TranslationError> {
    let root: Value = serde_json::from_str(body).map_err(|e| {
        TranslationError::Backend(format!("invalid clients5 Google JSON response: {e}"))
    })?;

    let arr = root
        .as_array()
        .ok_or_else(|| {
            TranslationError::Backend("clients5 response was not a JSON array".into())
        })?;

    let mut combined = String::new();
    let mut detected_lang: Option<String> = None;

    for item in arr {
        if let Some(s) = item.as_str() {
            combined.push_str(s);
        } else if let Some(inner) = item.as_array() {
            if let Some(s) = inner.first().and_then(Value::as_str) {
                combined.push_str(s);
            }
            if detected_lang.is_none()
                && let Some(lang) = inner
                    .get(1)
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            {
                detected_lang = Some(lang.to_string());
            }
        }
    }

    if combined.is_empty() {
        return Err(TranslationError::Backend(
            "clients5 Google response contained no translated text".into(),
        ));
    }

    Ok(GoogleTranslateOutput {
        text: combined,
        detected_lang,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_google_translate_gtx_nested_array_and_detected_language() {
        let sample = r#"[[["Halo dunia! ","Hello world! ",null,null,10],["Apa kabar?","How are you?",null,null,10]],null,"en",null,null,null,1]"#;
        let parsed = parse_google_single_response(sample).unwrap();
        assert_eq!(parsed.text, "Halo dunia! Apa kabar?");
        assert_eq!(parsed.detected_lang.as_deref(), Some("en"));

        let id_sample = r#"[[["Teks ini sudah bahasa Indonesia.","Teks ini sudah bahasa Indonesia.",null,null,1]],null,"id"]"#;
        let id_parsed = parse_google_single_response(id_sample).unwrap();
        assert!(is_detected_target_language(
            id_parsed.detected_lang.as_deref(),
            "id"
        ));
    }

    #[test]
    fn parses_google_clients5_response_formats_and_detected_lang() {
        let nested =
            r#"[["Pos pemeriksaan mengisi kembali nyawa, mana, dan termos Anda.","en"]]"#;
        let parsed = parse_google_clients5_response(nested).unwrap();
        assert_eq!(parsed.detected_lang.as_deref(), Some("en"));
        assert!(parsed.text.contains("Pos pemeriksaan"));
    }

    #[test]
    fn builds_distinct_casual_and_polished_en_to_id_prompts() {
        let casual = build_en_to_id_llm_prompt(TranslationTone::Casual, "id");
        let polished = build_en_to_id_llm_prompt(TranslationTone::Polished, "id");

        assert!(casual.contains("fansub manga"));
        assert!(casual.contains("out of your mind"));
        assert!(casual.contains("we're cooked"));
        assert!(casual.contains("string kosong \"\""));
        assert!(casual.contains("Cooldown"));

        assert!(polished.contains("artikel"));
        assert!(polished.contains("baku-komunikatif"));
        assert!(polished.contains("string kosong \"\""));
    }
}
