use std::fmt;

use tlpack_core::{BoundingBox, OcrWord, SourceLanguage};
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Security::Cryptography::CryptographicBuffer;
use windows::core::HSTRING;

/// Result of running streamlined single-pass Windows Native English OCR on a captured frame.
pub struct OcrOutput {
    pub language_tag: String,
    pub words: Vec<OcrWord>,
}

/// Error returned when creating the Windows Native English OCR engine.
#[derive(Debug, Clone)]
pub enum OcrInitError {
    LanguagePackMissing { installed: Vec<String> },
    System(String),
}

impl OcrInitError {
    pub fn user_toast_message(&self) -> String {
        match self {
            Self::LanguagePackMissing { .. } => {
                "Paket OCR Inggris belum terpasang di Windows Settings -> Time & Language"
                    .to_string()
            }
            Self::System(msg) => format!("OCR Error: {msg}"),
        }
    }
}

impl fmt::Display for OcrInitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LanguagePackMissing { installed } => write!(
                f,
                "English Windows OCR pack not found (installed: {installed:?})"
            ),
            Self::System(msg) => write!(f, "{msg}"),
        }
    }
}

/// Streamlined pure-WinRT English (`en-US`) OCR engine (~150–250 ms per 1080p frame, 0 MB VRAM).
pub struct WinOcrEngine {
    engine: OcrEngine,
    language_tag: String,
}

impl WinOcrEngine {
    /// Initializes Windows Native OCR focused on English (`en-US` / best installed `en-*` pack).
    pub fn new_english() -> Result<Self, OcrInitError> {
        let installed = available_language_tags();

        if let Ok(env_override) = std::env::var("TLPACK_OCR_LANG")
            && !env_override.trim().is_empty()
        {
            return create_engine_for_tag(env_override.trim());
        }

        let target_tag = find_best_english_tag(&installed)
            .or_else(|| installed.first().cloned())
            .ok_or_else(|| OcrInitError::LanguagePackMissing {
                installed: installed.clone(),
            })?;

        create_engine_for_tag(&target_tag)
    }

    pub fn language_tag(&self) -> &str {
        &self.language_tag
    }

    /// Runs single-pass English OCR directly on an in-memory RGBA8 buffer (converted to BGRA8
    /// in-place to avoid allocating a second full-frame image buffer).
    pub fn recognize_rgba(
        &self,
        rgba: &mut [u8],
        width: u32,
        height: u32,
    ) -> Result<OcrOutput, String> {
        if width == 0 || height == 0 {
            return Err("captured frame has zero dimensions".to_string());
        }

        let expected_len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| "image dimensions overflow byte buffer length".to_string())?;

        if rgba.len() != expected_len {
            return Err(format!(
                "unexpected RGBA buffer length: got {}, expected {expected_len}",
                rgba.len()
            ));
        }

        let max_dim = OcrEngine::MaxImageDimension()
            .map_err(|e| format!("failed to query OcrEngine::MaxImageDimension: {e}"))?;
        if width > max_dim || height > max_dim {
            return Err(format!(
                "image dimensions {width}x{height} exceed Windows OCR limit ({max_dim}px)"
            ));
        }

        // Convert RGBA8 -> BGRA8 in-place so WinRT SoftwareBitmap consumes pixels directly.
        for px in rgba.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
        }

        let buffer = CryptographicBuffer::CreateFromByteArray(rgba)
            .map_err(|e| format!("failed to create WinRT IBuffer from pixel data: {e}"))?;

        let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
            &buffer,
            BitmapPixelFormat::Bgra8,
            width as i32,
            height as i32,
            BitmapAlphaMode::Premultiplied,
        )
        .map_err(|e| format!("failed to build SoftwareBitmap: {e}"))?;

        let result = recognize_bitmap(&self.engine, &bitmap);

        // Deterministically release WinRT bitmap memory right after recognition completes.
        let _ = bitmap.Close();
        drop(bitmap);
        drop(buffer);

        let words = result?;
        Ok(OcrOutput {
            language_tag: self.language_tag.clone(),
            words,
        })
    }
}

fn find_best_english_tag(installed: &[String]) -> Option<String> {
    for prefix in SourceLanguage::English.ocr_match_prefixes() {
        if let Some(found) = installed.iter().find(|tag| {
            let lower = tag.to_ascii_lowercase();
            if prefix.ends_with('-') {
                lower.starts_with(prefix)
            } else {
                lower == *prefix || lower.starts_with(&format!("{prefix}-"))
            }
        }) {
            return Some(found.clone());
        }
    }
    None
}

fn create_engine_for_tag(target_tag: &str) -> Result<WinOcrEngine, OcrInitError> {
    let win_lang = Language::CreateLanguage(&HSTRING::from(target_tag))
        .map_err(|e| OcrInitError::System(format!("invalid OCR tag '{target_tag}': {e}")))?;

    let engine = OcrEngine::TryCreateFromLanguage(&win_lang).map_err(|e| {
        OcrInitError::System(format!(
            "OcrEngine::TryCreateFromLanguage('{target_tag}') failed: {e}"
        ))
    })?;

    let language_tag = engine
        .RecognizerLanguage()
        .and_then(|l| l.LanguageTag())
        .map(|s| s.to_string_lossy())
        .unwrap_or_else(|_| target_tag.to_string());

    Ok(WinOcrEngine {
        engine,
        language_tag,
    })
}

fn recognize_bitmap(engine: &OcrEngine, bitmap: &SoftwareBitmap) -> Result<Vec<OcrWord>, String> {
    let ocr_result = engine
        .RecognizeAsync(bitmap)
        .map_err(|e| format!("failed to start OcrEngine::RecognizeAsync: {e}"))?
        .join()
        .map_err(|e| format!("OcrEngine::RecognizeAsync failed: {e}"))?;

    let lines = ocr_result
        .Lines()
        .map_err(|e| format!("failed to read OcrResult::Lines: {e}"))?;

    let mut words = Vec::new();
    for line in lines {
        let line_words = line
            .Words()
            .map_err(|e| format!("failed to read OcrLine::Words: {e}"))?;

        for word in line_words {
            let text = word
                .Text()
                .map_err(|e| format!("failed to read OcrWord::Text: {e}"))?
                .to_string_lossy();
            let rect = word
                .BoundingRect()
                .map_err(|e| format!("failed to read OcrWord::BoundingRect: {e}"))?;

            words.push(OcrWord::new(
                text,
                BoundingBox::new(rect.X, rect.Y, rect.Width, rect.Height),
            ));
        }
    }

    Ok(words)
}

pub fn available_language_tags() -> Vec<String> {
    OcrEngine::AvailableRecognizerLanguages()
        .map(|langs| {
            langs
                .into_iter()
                .filter_map(|lang| lang.LanguageTag().ok().map(|s| s.to_string_lossy()))
                .collect()
        })
        .unwrap_or_default()
}
