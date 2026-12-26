use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Map, Value, json};
use tlpack_core::{
    AiProviderPreset, SourceLanguage, TranslateConfig, TranslateMode, TranslationTone,
};

const DEFAULT_LLM_TIMEOUT_MS: u32 = 12_000;

/// Active OpenAI-compatible LLM request target resolved for Groq or Gemini.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmConfig {
    pub provider: AiProviderPreset,
    pub api_key: String,
    pub base_url: String,
    pub model: String,
    pub timeout_ms: u32,
}

impl LlmConfig {
    pub fn is_configured(&self) -> bool {
        !self.api_key.trim().is_empty() && !self.base_url.trim().is_empty()
    }
}

/// Stored per-provider free AI preset settings persisted in `D:\tlpack\config.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderCredential {
    pub api_key: String,
    pub model: String,
    pub base_url: String,
}

impl ProviderCredential {
    pub fn for_preset(preset: AiProviderPreset) -> Self {
        Self {
            api_key: String::new(),
            model: preset.default_model().unwrap_or("").to_string(),
            base_url: preset.endpoint_url().unwrap_or("").to_string(),
        }
    }
}

/// Complete runtime configuration loaded from `D:\tlpack\config.json` and env overrides.
#[derive(Debug, Clone)]
pub struct AppConfig {
    pub translate: TranslateConfig,
    pub groq: ProviderCredential,
    pub gemini: ProviderCredential,
    pub llm_timeout_ms: u32,
    pub config_path: PathBuf,
    pub loaded_from_file: bool,
}

#[derive(Debug, Deserialize, Default)]
struct RawConfigFile {
    provider: Option<String>,
    mode: Option<String>,
    tone: Option<String>,
    target_lang: Option<String>,
    cache_capacity: Option<usize>,
    groq: Option<RawProviderBlock>,
    gemini: Option<RawProviderBlock>,
    // Legacy compatibility fields
    llm: Option<RawProviderBlock>,
    llm_api_key: Option<String>,
    llm_base_url: Option<String>,
    llm_model: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
struct RawProviderBlock {
    api_key: Option<String>,
    base_url: Option<String>,
    model: Option<String>,
    timeout_ms: Option<u32>,
}

impl AppConfig {
    /// Loads configuration with priority: environment variables > `config.json` > defaults.
    pub fn load() -> Self {
        let config_path = resolve_config_path();
        Self::load_from_path(config_path)
    }

    pub fn load_from_path(config_path: PathBuf) -> Self {
        let mut translate = TranslateConfig::default();
        let mut groq = ProviderCredential::for_preset(AiProviderPreset::Groq);
        let mut gemini = ProviderCredential::for_preset(AiProviderPreset::Gemini);
        let mut llm_timeout_ms = DEFAULT_LLM_TIMEOUT_MS;
        let mut loaded_from_file = false;

        if config_path.is_file() {
            match fs::read_to_string(&config_path) {
                Ok(raw_text) => match serde_json::from_str::<RawConfigFile>(&raw_text) {
                    Ok(raw) => {
                        loaded_from_file = true;
                        apply_raw_config(
                            &mut translate,
                            &mut groq,
                            &mut gemini,
                            &mut llm_timeout_ms,
                            raw,
                        );
                    }
                    Err(err) => {
                        log_warn!(
                            "Invalid JSON in {} ({err}); using default translation settings.",
                            config_path.display()
                        );
                    }
                },
                Err(err) => {
                    log_warn!(
                        "Could not read {} ({err}); using default translation settings.",
                        config_path.display()
                    );
                }
            }
        }

        // Environment variable overrides (optional power-user overrides).
        if let Ok(val) = std::env::var("TLPACK_PROVIDER")
            && let Some(parsed) = AiProviderPreset::parse_lossy(&val)
        {
            translate.provider = parsed;
            translate.mode = parsed.translate_mode();
        }
        if let Ok(val) = std::env::var("TLPACK_TRANSLATE_TONE")
            && let Some(parsed) = TranslationTone::parse_lossy(&val)
        {
            translate.tone = parsed;
        }
        if let Ok(val) = std::env::var("TLPACK_GROQ_API_KEY")
            && !val.trim().is_empty()
        {
            groq.api_key = val.trim().to_string();
        }
        if let Ok(val) = std::env::var("TLPACK_GEMINI_API_KEY")
            && !val.trim().is_empty()
        {
            gemini.api_key = val.trim().to_string();
        }
        if let Ok(val) = std::env::var("TLPACK_LLM_API_KEY")
            && !val.trim().is_empty()
        {
            let trimmed = val.trim().to_string();
            if trimmed.starts_with("gsk_") {
                groq.api_key = trimmed;
            } else if trimmed.starts_with("AIza") || translate.provider == AiProviderPreset::Gemini
            {
                gemini.api_key = trimmed;
            } else {
                groq.api_key = trimmed;
            }
        }

        // Enforce v1.0 English -> Indonesian focus.
        translate.source_lang = SourceLanguage::English;
        translate.mode = translate.provider.translate_mode();

        Self {
            translate,
            groq,
            gemini,
            llm_timeout_ms,
            config_path,
            loaded_from_file,
        }
    }

    /// Returns the stored API key for `provider` (empty string for `Instant`).
    pub fn api_key_for(&self, provider: AiProviderPreset) -> &str {
        match provider {
            AiProviderPreset::Instant => "",
            AiProviderPreset::Groq => self.groq.api_key.as_str(),
            AiProviderPreset::Gemini => self.gemini.api_key.as_str(),
        }
    }

    pub fn set_api_key(&mut self, provider: AiProviderPreset, key: String) {
        let cleaned = key.trim().to_string();
        match provider {
            AiProviderPreset::Instant => {}
            AiProviderPreset::Groq => self.groq.api_key = cleaned,
            AiProviderPreset::Gemini => self.gemini.api_key = cleaned,
        }
    }

    pub fn model_for(&self, provider: AiProviderPreset) -> &str {
        match provider {
            AiProviderPreset::Instant => "google-gtx",
            AiProviderPreset::Groq => self.groq.model.as_str(),
            AiProviderPreset::Gemini => self.gemini.model.as_str(),
        }
    }

    /// Resolves the ready-to-use [`LlmConfig`] for `provider` (`None` for `Instant`).
    pub fn llm_config_for(&self, provider: AiProviderPreset) -> Option<LlmConfig> {
        let cred = match provider {
            AiProviderPreset::Instant => return None,
            AiProviderPreset::Groq => &self.groq,
            AiProviderPreset::Gemini => &self.gemini,
        };
        Some(LlmConfig {
            provider,
            api_key: cred.api_key.clone(),
            base_url: cred.base_url.clone(),
            model: cred.model.clone(),
            timeout_ms: self.llm_timeout_ms,
        })
    }

    /// Atomically persists current provider, tone, and per-provider API keys to `config.json`.
    pub fn save(&self) -> Result<(), String> {
        save_app_config(self)
    }
}

/// Writes `AppConfig` cleanly to disk via a temporary sibling file so `config.json` is never
/// half-written on crash.
pub fn save_app_config(cfg: &AppConfig) -> Result<(), String> {
    let config_path: &Path = &cfg.config_path;
    let mut root_map = if config_path.is_file() {
        fs::read_to_string(config_path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default()
    } else {
        Map::new()
    };

    root_map.insert(
        "provider".to_string(),
        Value::String(cfg.translate.provider.as_str().to_string()),
    );
    root_map.insert(
        "mode".to_string(),
        Value::String(cfg.translate.provider.translate_mode().as_str().to_string()),
    );
    root_map.insert(
        "tone".to_string(),
        Value::String(cfg.translate.tone.as_str().to_string()),
    );
    root_map.insert(
        "target_lang".to_string(),
        Value::String(cfg.translate.target_lang.clone()),
    );
    root_map.insert(
        "cache_capacity".to_string(),
        Value::from(cfg.translate.cache_capacity),
    );
    root_map.insert(
        "groq".to_string(),
        json!({
            "api_key": cfg.groq.api_key,
            "base_url": cfg.groq.base_url,
            "model": cfg.groq.model,
        }),
    );
    root_map.insert(
        "gemini".to_string(),
        json!({
            "api_key": cfg.gemini.api_key,
            "base_url": cfg.gemini.base_url,
            "model": cfg.gemini.model,
        }),
    );

    if let Some(parent) = config_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create config directory {}: {e}", parent.display()))?;
    }

    let serialized = serde_json::to_string_pretty(&Value::Object(root_map))
        .map_err(|e| format!("failed to serialize config JSON: {e}"))?;

    let tmp_path = config_path.with_extension("json.tmp");
    fs::write(&tmp_path, format!("{serialized}\n"))
        .map_err(|e| format!("failed to write temp config {}: {e}", tmp_path.display()))?;

    if config_path.exists() {
        let _ = fs::remove_file(config_path);
    }
    fs::rename(&tmp_path, config_path).map_err(|e| {
        let _ = fs::remove_file(&tmp_path);
        format!("failed to replace {}: {e}", config_path.display())
    })
}

fn apply_raw_config(
    translate: &mut TranslateConfig,
    groq: &mut ProviderCredential,
    gemini: &mut ProviderCredential,
    llm_timeout_ms: &mut u32,
    raw: RawConfigFile,
) {
    if let Some(provider_str) = raw.provider
        && let Some(preset) = AiProviderPreset::parse_lossy(&provider_str)
    {
        translate.provider = preset;
        translate.mode = preset.translate_mode();
    } else if let Some(mode_str) = raw.mode
        && let Some(mode) = TranslateMode::parse_lossy(&mode_str)
    {
        translate.mode = mode;
        translate.provider = match mode {
            TranslateMode::Fast => AiProviderPreset::Instant,
            TranslateMode::Smart => AiProviderPreset::Groq,
        };
    }

    if let Some(tone_str) = raw.tone
        && let Some(tone) = TranslationTone::parse_lossy(&tone_str)
    {
        translate.tone = tone;
    }

    if let Some(target) = raw.target_lang
        && !target.trim().is_empty()
    {
        translate.target_lang = target.trim().to_string();
    }

    if let Some(cap) = raw.cache_capacity
        && cap > 0
    {
        translate.cache_capacity = cap;
    }

    if let Some(raw_groq) = raw.groq {
        apply_provider_block(groq, llm_timeout_ms, raw_groq);
    }
    if let Some(raw_gemini) = raw.gemini {
        apply_provider_block(gemini, llm_timeout_ms, raw_gemini);
    }

    // Legacy `llm` block migration support.
    if let Some(legacy_llm) = raw.llm {
        let is_gemini = legacy_llm
            .base_url
            .as_deref()
            .is_some_and(|u| u.to_ascii_lowercase().contains("generativelanguage"))
            || legacy_llm
                .api_key
                .as_deref()
                .is_some_and(|k| k.trim().starts_with("AIza"));
        let target_cred = if is_gemini { &mut *gemini } else { &mut *groq };
        if target_cred.api_key.is_empty() {
            apply_provider_block(target_cred, llm_timeout_ms, legacy_llm);
        }
    }

    if let Some(key) = raw.llm_api_key
        && !key.trim().is_empty()
    {
        let trimmed = key.trim().to_string();
        if trimmed.starts_with("AIza") && gemini.api_key.is_empty() {
            gemini.api_key = trimmed;
        } else if groq.api_key.is_empty() {
            groq.api_key = trimmed;
        }
    }
    if let Some(url) = raw.llm_base_url
        && !url.trim().is_empty()
        && url.to_ascii_lowercase().contains("groq")
    {
        groq.base_url = normalize_chat_completions_url(&url);
    }
    if let Some(model) = raw.llm_model
        && !model.trim().is_empty()
        && groq.api_key.is_empty()
    {
        groq.model = model.trim().to_string();
    }
}

fn apply_provider_block(
    target: &mut ProviderCredential,
    timeout_ms: &mut u32,
    raw: RawProviderBlock,
) {
    if let Some(key) = raw.api_key
        && !key.trim().is_empty()
    {
        target.api_key = key.trim().to_string();
    }
    if let Some(url) = raw.base_url
        && !url.trim().is_empty()
    {
        target.base_url = normalize_chat_completions_url(&url);
    }
    if let Some(model) = raw.model
        && !model.trim().is_empty()
    {
        target.model = model.trim().to_string();
    }
    if let Some(ms) = raw.timeout_ms
        && ms >= 1_000
    {
        *timeout_ms = ms;
    }
}

fn normalize_chat_completions_url(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.ends_with("/chat/completions") {
        trimmed.to_string()
    } else if trimmed.ends_with("/v1") || trimmed.ends_with("/openai") {
        format!("{trimmed}/chat/completions")
    } else {
        trimmed.to_string()
    }
}

/// Resolves the active data directory for `config.json` and `tlpack.log`:
/// 1. Cargo dev/release workspace builds (`<workspace>/target/...`) -> `<workspace>`.
/// 2. Portable builds (`portable.flag` next to `TLPack.exe`) -> `exe_dir`.
/// 3. Existing local workspace/portable folder (`Cargo.toml` or `config.json` next to exe) -> `exe_dir`.
/// 4. Installed software mode (`%LocalAppData%\Programs\TLPack`) -> `%AppData%\TLPack` so future
///    installer upgrades never erase user API keys or settings.
pub fn resolve_app_data_dir() -> PathBuf {
    let appdata = std::env::var_os("APPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    if let Ok(exe_path) = std::env::current_exe()
        && let Some(exe_dir) = exe_path.parent()
    {
        return resolve_app_data_dir_from(exe_dir, appdata.as_deref());
    }
    appdata
        .map(|base| base.join("TLPack"))
        .unwrap_or_else(|| PathBuf::from(r"D:\tlpack"))
}

pub(crate) fn resolve_app_data_dir_from(exe_dir: &Path, appdata_dir: Option<&Path>) -> PathBuf {
    // 1. Cargo target directories: `<workspace>/target/{debug,release}` or `<workspace>/target/<triple>/{debug,release}`.
    for ancestor in exe_dir.ancestors().take(4) {
        if ancestor
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("target"))
            && let Some(workspace_root) = ancestor.parent()
            && workspace_root.join("Cargo.toml").is_file()
        {
            return workspace_root.to_path_buf();
        }
    }

    // 2. Explicit portable distribution flag (`TLPack-v1.0.0-portable.zip`).
    if exe_dir.join("portable.flag").is_file() {
        return exe_dir.to_path_buf();
    }

    // 3. Developer root or existing sibling config.json outside installed Programs directory.
    if exe_dir.join("Cargo.toml").is_file() || exe_dir.join("config.json").is_file() {
        return exe_dir.to_path_buf();
    }

    // 4. Installed software mode: persist settings & logs safely in `%AppData%\TLPack`.
    if let Some(appdata) = appdata_dir {
        return appdata.join("TLPack");
    }

    exe_dir.to_path_buf()
}

fn resolve_config_path() -> PathBuf {
    if let Ok(override_path) = std::env::var("TLPACK_CONFIG_PATH") {
        let trimmed = override_path.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }

    resolve_app_data_dir().join("config.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_and_loads_groq_gemini_presets_and_tone() {
        let tmp_dir = std::env::temp_dir().join("tlpack_v1_config_test");
        let _ = fs::create_dir_all(&tmp_dir);
        let cfg_path = tmp_dir.join("config_presets_test.json");
        let _ = fs::remove_file(&cfg_path);

        let mut cfg = AppConfig::load_from_path(cfg_path.clone());
        assert_eq!(cfg.translate.provider, AiProviderPreset::Instant);
        assert_eq!(cfg.translate.tone, TranslationTone::Casual);
        assert_eq!(
            cfg.groq.base_url,
            "https://api.groq.com/openai/v1/chat/completions"
        );
        assert_eq!(cfg.groq.model, "llama-3.3-70b-versatile");
        assert_eq!(
            cfg.gemini.base_url,
            "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions"
        );
        assert_eq!(cfg.gemini.model, "gemini-2.5-flash");

        cfg.translate.provider = AiProviderPreset::Groq;
        cfg.translate.tone = TranslationTone::Polished;
        cfg.set_api_key(AiProviderPreset::Groq, "gsk_test_1234567890".to_string());
        cfg.set_api_key(
            AiProviderPreset::Gemini,
            "AIzaSyTestKey_987654321".to_string(),
        );
        cfg.save().expect("save should succeed");

        let reloaded = AppConfig::load_from_path(cfg_path.clone());
        assert_eq!(reloaded.translate.provider, AiProviderPreset::Groq);
        assert_eq!(reloaded.translate.tone, TranslationTone::Polished);
        assert_eq!(reloaded.api_key_for(AiProviderPreset::Groq), "gsk_test_1234567890");
        assert_eq!(
            reloaded.api_key_for(AiProviderPreset::Gemini),
            "AIzaSyTestKey_987654321"
        );

        let groq_llm = reloaded.llm_config_for(AiProviderPreset::Groq).unwrap();
        assert!(groq_llm.is_configured());
        assert_eq!(groq_llm.model, "llama-3.3-70b-versatile");

        let gemini_llm = reloaded.llm_config_for(AiProviderPreset::Gemini).unwrap();
        assert!(gemini_llm.is_configured());
        assert_eq!(gemini_llm.model, "gemini-2.5-flash");

        let _ = fs::remove_file(&cfg_path);
        let _ = fs::remove_dir(&tmp_dir);
    }

    #[test]
    fn resolves_portable_vs_installed_appdata_directories_cleanly() {
        let root = std::env::temp_dir().join("tlpack_data_dir_mode_test");
        let _ = fs::remove_dir_all(&root);
        let portable_dir = root.join("portable");
        let installed_dir = root.join("installed");
        let fake_appdata = root.join("AppDataRoaming");
        fs::create_dir_all(&portable_dir).unwrap();
        fs::create_dir_all(&installed_dir).unwrap();
        fs::create_dir_all(&fake_appdata).unwrap();

        // Portable flag present -> stores config & logs beside TLPack.exe.
        fs::write(portable_dir.join("portable.flag"), b"").unwrap();
        assert_eq!(
            resolve_app_data_dir_from(&portable_dir, Some(&fake_appdata)),
            portable_dir
        );

        // Installed app without portable.flag -> stores config & logs in %AppData%\TLPack.
        assert_eq!(
            resolve_app_data_dir_from(&installed_dir, Some(&fake_appdata)),
            fake_appdata.join("TLPack")
        );

        let _ = fs::remove_dir_all(&root);
    }
}
