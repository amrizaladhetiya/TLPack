pub mod geometry;
pub mod layout;
pub mod manga;
pub mod slang;
pub mod translator;
pub mod updater;

pub use geometry::BoundingBox;
pub use layout::{
    MergeConfig, OcrWord, TextBlock, TextLine, group_words_into_lines, merge_dual_pass_blocks,
    merge_lines_into_blocks, merge_words_into_blocks, merge_words_into_blocks_for_language,
};
pub use manga::{
    AutoMangaConfig, AutoMangaWatch, DEFAULT_THUMB_WIDTH, FrameDiffMetrics, GrayscaleThumbnail,
    MangaAction, ThumbRegion, crop_rgba_region, downsample_rgba_to_grayscale,
    map_boxes_to_thumb_regions,
};
pub use slang::{naturalize_indonesian_with_tone, preprocess_english_slang_and_idioms};
pub use translator::{
    AiProviderPreset, BATCH_DELIMITER_TOKEN, BatchCacheStats, CachedBatchOutput, CachedTranslator,
    DetectedBlockLanguage, ResilientBatchOutput, SourceLanguage, TranslateConfig, TranslateMode,
    TranslationError, TranslationTone, Translator, detect_block_language, extract_json_array_slice,
    is_cjk_letter, is_effectively_unchanged, is_hardware_hud_metric, mask_api_key,
    naturalize_indonesian_translation, normalize_cache_text, pack_delimited_batches,
    preprocess_ocr_text_for_translation, should_translate_text, split_delimited_batch,
};
pub use updater::{
    ReleaseInfo, SemVer, WindowsDistKind, parse_latest_windows_release, parse_sha256_for_asset,
    sha256_hex,
};
