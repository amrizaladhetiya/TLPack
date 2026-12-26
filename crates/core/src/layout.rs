use crate::geometry::BoundingBox;
use crate::translator::{SourceLanguage, is_cjk_letter};

/// A single recognized word/token from an OCR engine with its pixel bounding box.
#[derive(Debug, Clone, PartialEq)]
pub struct OcrWord {
    pub text: String,
    pub bounds: BoundingBox,
}

impl OcrWord {
    pub fn new(text: impl Into<String>, bounds: BoundingBox) -> Self {
        Self {
            text: text.into(),
            bounds,
        }
    }
}

/// A single visual line (or vertical CJK column) reconstructed from OCR words.
#[derive(Debug, Clone, PartialEq)]
pub struct TextLine {
    pub text: String,
    pub bounds: BoundingBox,
    pub words: Vec<OcrWord>,
}

/// A logical paragraph or dialogue balloon formed by merging nearby [`TextLine`]s.
#[derive(Debug, Clone, PartialEq)]
pub struct TextBlock {
    pub text: String,
    pub bounds: BoundingBox,
    pub lines: Vec<TextLine>,
}

/// Tunable geometric thresholds for grouping OCR words into lines and lines into dialogue blocks.
///
/// All ratios are scaled relative to text height so the same defaults work across 720p, 1080p,
/// 1440p, and 4K displays as well as small game subtitles and large manga/manhua speech bubbles.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MergeConfig {
    /// Minimum vertical overlap ratio (`0.0..=1.0`) for two words to be considered on the same line.
    pub min_word_vertical_overlap: f32,
    /// Maximum horizontal gap between adjacent words in the same line, as a multiple of average height.
    pub max_word_gap_ratio: f32,
    /// Maximum height ratio (`max_h / min_h`) between two words in the same line.
    pub max_word_height_ratio: f32,
    /// Maximum vertical gap between adjacent lines in the same block, as a multiple of average line height.
    pub max_line_gap_ratio: f32,
    /// Maximum height ratio (`max_h / min_h`) between two lines merged into the same block.
    pub max_line_height_ratio: f32,
    /// Maximum horizontal slack between two lines that don't directly overlap in X,
    /// as a multiple of average line height (helps centered oval speech bubbles with short tip lines).
    pub max_line_horizontal_slack_ratio: f32,
    /// Enables vertical CJK column detection and right-to-left column ordering (for manhua/manga).
    pub detect_vertical_cjk: bool,
}

impl Default for MergeConfig {
    fn default() -> Self {
        Self::for_language(SourceLanguage::English)
    }
}

impl MergeConfig {
    /// Returns tuned geometric grouping thresholds optimized for the active [`SourceLanguage`].
    pub const fn for_language(lang: SourceLanguage) -> Self {
        match lang {
            SourceLanguage::Auto | SourceLanguage::English => Self {
                min_word_vertical_overlap: 0.45,
                max_word_gap_ratio: 1.75,
                max_word_height_ratio: 2.2,
                max_line_gap_ratio: 0.95,
                max_line_height_ratio: 1.65,
                max_line_horizontal_slack_ratio: 0.70,
                detect_vertical_cjk: false,
            },
            SourceLanguage::ChineseSimplified | SourceLanguage::ChineseTraditional => Self {
                min_word_vertical_overlap: 0.45,
                // Balanced horizontal gap merges Hanzi fragments & fullwidth punctuation on the
                // same line while keeping distinct side-by-side Chinese UI buttons separate.
                max_word_gap_ratio: 1.35,
                max_word_height_ratio: 2.2,
                // Generous vertical line gap merges dense multi-line Chinese paragraphs cleanly
                // into one coherent sentence/paragraph (even across wrapped lines with numbers).
                max_line_gap_ratio: 1.30,
                max_line_height_ratio: 1.75,
                max_line_horizontal_slack_ratio: 0.90,
                detect_vertical_cjk: true,
            },
        }
    }
}

/// Spatially merges Dual-Pass OCR blocks (`en_blocks` from English OCR and `zh_blocks` from
/// Chinese OCR) captured from the same screen.
///
/// Strict collision-free rules:
/// 1. Only genuine CJK/Hanzi blocks from the Chinese OCR pass are kept: pure-Latin/numeric blocks,
///    English lines where `zh-Hans` hallucinated a few Hanzi inside mostly-Latin text (e.g.
///    `"@ 厶 uton 记 t"` for `"@ Automations"`), and tiny `<=13px` single-glyph UI icon artifacts
///    are discarded so `en-US` handles English/Indonesian cleanly.
/// 2. Any `en-US` block overlapping a genuine Hanzi block (partial overlap >= 20%, IoU >= 15%,
///    center inside the Hanzi region, or sharing a line band with a Hanzi line) is discarded so
///    garbled Latin fragments never bleed over Chinese text.
pub fn merge_dual_pass_blocks(
    en_blocks: Vec<TextBlock>,
    zh_blocks: Vec<TextBlock>,
) -> Vec<TextBlock> {
    // Filter Chinese pass down to genuine CJK blocks, and discard isolated 1–2 char Hanzi false
    // positives that sit inside a coherent multi-word Latin/Indonesian/English sentence (such as
    // `zh-Hans` hallucinating "柴" over italic "Baris" or "一" over a dash).
    let zh_cjk_blocks: Vec<TextBlock> = zh_blocks
        .into_iter()
        .filter(|block| {
            if !is_genuine_cjk_block(block) {
                return false;
            }
            let cjk_count = block.text.chars().filter(|&c| is_cjk_letter(c)).count();
            if cjk_count <= 2 {
                let shadowed_by_clean_latin = en_blocks.iter().any(|en| {
                    is_coherent_latin_sentence(&en.text)
                        && en.bounds.width >= block.bounds.width * 2.5
                        && en_block_collides_with_hanzi(&block.bounds, en)
                });
                if shadowed_by_clean_latin {
                    return false;
                }
            }
            true
        })
        .collect();

    let mut merged = Vec::with_capacity(zh_cjk_blocks.len() + en_blocks.len());
    merged.extend(zh_cjk_blocks);

    let cjk_count = merged.len();
    for en_block in en_blocks {
        let collides_with_cjk = merged[..cjk_count]
            .iter()
            .any(|zh| en_block_collides_with_hanzi(&en_block.bounds, zh));
        if !collides_with_cjk {
            merged.push(en_block);
        }
    }

    merged.sort_by(|a, b| {
        a.bounds
            .y
            .total_cmp(&b.bounds.y)
            .then_with(|| a.bounds.x.total_cmp(&b.bounds.x))
    });

    merged
}

/// Distinguishes genuine Chinese/CJK text blocks from English paragraphs where Windows `zh-Hans`
/// OCR hallucinated 1–4 Hanzi glyphs among mostly Latin characters, as well as tiny `<=13px`
/// single-character toolbar icon or thin-line false positives.
fn is_genuine_cjk_block(block: &TextBlock) -> bool {
    let mut cjk_chars = 0usize;
    let mut latin_chars = 0usize;

    for ch in block.text.chars() {
        if is_cjk_letter(ch) {
            cjk_chars += 1;
        } else if ch.is_ascii_alphabetic() {
            latin_chars += 1;
        }
    }

    if cjk_chars == 0 {
        return false;
    }

    // Reject tiny single-character toolbar icon or thin-dash hallucinations (e.g. 11x11 "令" or
    // 18x4 horizontal line misread as "一").
    if cjk_chars == 1
        && latin_chars == 0
        && (block.bounds.width <= 13.0 || block.bounds.height <= 13.0)
    {
        return false;
    }

    // Reject mostly-Latin blocks where zh-Hans hallucinated stray Hanzi (e.g. "@ 厶 uton 记 t").
    if latin_chars > 0 {
        if cjk_chars <= 2 && cjk_chars < latin_chars {
            return false;
        }
        if cjk_chars * 2 < latin_chars {
            return false;
        }
    }

    true
}

/// Returns `true` for a clean multi-word English/Indonesian Latin sentence (never garbled OCR
/// over Chinese text like `"Hf+Z/IVE 7/@E"`).
fn is_coherent_latin_sentence(text: &str) -> bool {
    let mut clean_words = 0usize;
    let mut latin_letters = 0usize;
    let mut symbol_noise = 0usize;

    for token in text.split_whitespace() {
        let stripped = token.trim_matches(|c: char| {
            matches!(
                c,
                ',' | '.' | '!' | '?' | ':' | ';' | '(' | ')' | '"' | '\'' | '-' | '—'
            )
        });
        if stripped.len() >= 2 && stripped.chars().all(|c| c.is_ascii_alphabetic()) {
            clean_words += 1;
            latin_letters += stripped.len();
        } else if stripped
            .chars()
            .any(|c| matches!(c, '/' | '\\' | '+' | '=' | '#' | '@' | '|' | '^' | '~'))
        {
            symbol_noise += 1;
        }
    }

    clean_words >= 3 && latin_letters >= 14 && symbol_noise == 0
}

/// Returns `true` when an `en-US` OCR block overlaps, sits inside, or shares a line band with
/// a verified Hanzi [`TextBlock`] (catching partial garbled Latin fragments and inline ASCII
/// numbers like `180%` or `5` inside Chinese sentences).
fn en_block_collides_with_hanzi(en: &BoundingBox, zh: &TextBlock) -> bool {
    if boxes_partially_overlap(en, &zh.bounds) || center_inside_region(en, &zh.bounds) {
        return true;
    }

    for zh_line in &zh.lines {
        if boxes_partially_overlap(en, &zh_line.bounds)
            || center_inside_region(en, &zh_line.bounds)
        {
            return true;
        }
        // Same horizontal text line band with overlapping X span (or tight horizontal proximity
        // for inline numbers like "180%" or "5" inside a Chinese sentence).
        if en.vertical_overlap_ratio(&zh_line.bounds) >= 0.40
            && (en.horizontal_overlap(&zh_line.bounds) > 0.0
                || en.horizontal_gap(&zh_line.bounds) <= zh_line.bounds.height * 0.6)
        {
            return true;
        }
    }

    false
}

/// Returns `true` when two boxes intersect by at least 20% of the smaller box or IoU >= 15%.
fn boxes_partially_overlap(a: &BoundingBox, b: &BoundingBox) -> bool {
    let inter_w = a.horizontal_overlap(b);
    let inter_h = a.vertical_overlap(b);
    let inter_area = inter_w * inter_h;
    if inter_area <= 0.0 {
        return false;
    }

    let area_a = a.area();
    let area_b = b.area();
    let min_area = area_a.min(area_b);
    if min_area <= 0.0 {
        return false;
    }

    if (inter_area / min_area) >= 0.20 {
        return true;
    }

    let union_area = area_a + area_b - inter_area;
    union_area > 0.0 && (inter_area / union_area) >= 0.15
}

fn center_inside_region(inner: &BoundingBox, outer: &BoundingBox) -> bool {
    let cx = inner.center_x();
    let cy = inner.center_y();
    let pad_y = (outer.height * 0.12).min(6.0);
    let pad_x = (outer.height * 0.12).min(6.0);
    cx >= outer.x - pad_x
        && cx <= outer.right() + pad_x
        && cy >= outer.y - pad_y
        && cy <= outer.bottom() + pad_y
}

/// Groups raw OCR words into lines and merges adjacent lines into [`TextBlock`]s using the
/// tuned configuration for `lang`.
pub fn merge_words_into_blocks_for_language(
    words: &[OcrWord],
    lang: SourceLanguage,
) -> Vec<TextBlock> {
    let config = MergeConfig::for_language(lang);
    merge_words_into_blocks(words, &config)
}

/// Groups raw OCR words into [`TextLine`]s and merges adjacent lines into [`TextBlock`]s
/// representing paragraphs, subtitles, or manga/manhua speech bubbles.
///
/// When `config.detect_vertical_cjk` is enabled, tall vertical CJK strips or isolated stacked
/// vertical CJK character columns are grouped into vertical columns and merged right-to-left.
pub fn merge_words_into_blocks(words: &[OcrWord], config: &MergeConfig) -> Vec<TextBlock> {
    let valid_words: Vec<OcrWord> = words
        .iter()
        .filter(|w| !w.text.trim().is_empty() && w.bounds.is_valid())
        .cloned()
        .collect();

    if valid_words.is_empty() {
        return Vec::new();
    }

    if !config.detect_vertical_cjk {
        let lines = group_words_into_lines(&valid_words, config);
        return merge_lines_into_blocks(lines, config);
    }

    let (vertical_words, horizontal_words) = partition_vertical_cjk_words(&valid_words);
    let mut blocks = Vec::new();

    if !horizontal_words.is_empty() {
        let lines = group_words_into_lines(&horizontal_words, config);
        blocks.extend(merge_lines_into_blocks(lines, config));
    }

    if !vertical_words.is_empty() {
        blocks.extend(merge_vertical_cjk_words(&vertical_words, config));
    }

    blocks.sort_by(|a, b| {
        a.bounds
            .y
            .total_cmp(&b.bounds.y)
            .then_with(|| a.bounds.x.total_cmp(&b.bounds.x))
    });

    blocks
}

/// Groups raw OCR words into visual horizontal [`TextLine`]s using vertical alignment and
/// horizontal proximity.
pub fn group_words_into_lines(words: &[OcrWord], config: &MergeConfig) -> Vec<TextLine> {
    let mut valid_words: Vec<OcrWord> = words
        .iter()
        .filter(|w| !w.text.trim().is_empty() && w.bounds.is_valid())
        .cloned()
        .collect();

    if valid_words.is_empty() {
        return Vec::new();
    }

    // Sort roughly top-to-bottom, then left-to-right so we scan words in natural reading order.
    valid_words.sort_by(|a, b| {
        a.bounds
            .center_y()
            .total_cmp(&b.bounds.center_y())
            .then_with(|| a.bounds.x.total_cmp(&b.bounds.x))
    });

    // Cluster words that sit on the same horizontal row and are close enough along X.
    let n = valid_words.len();
    let max_global_h = valid_words
        .iter()
        .map(|w| w.bounds.height)
        .fold(0.0_f32, f32::max);
    let mut dsu = DisjointSet::new(n);

    for i in 0..n {
        let word_a = &valid_words[i];
        let a = &word_a.bounds;
        // Punctuation tokens (e.g. 4px commas/quotes) can attach to much taller adjacent words,
        // so use the global max height bound for them; otherwise use the exact height-ratio bound.
        let max_center_dy = if is_punctuation_token(&word_a.text) {
            max_global_h
        } else {
            a.height * (1.0 + config.max_word_height_ratio) * 0.5
        };
        for (j, word_b) in valid_words.iter().enumerate().skip(i + 1) {
            let b = &word_b.bounds;

            if b.center_y() - a.center_y() > max_center_dy {
                break;
            }

            if words_belong_to_same_line(word_a, word_b, config) {
                dsu.union(i, j);
            }
        }
    }

    // Collect clusters, sort words left-to-right inside each cluster, and split any bridge
    // where two distant segments on the same Y band accidentally got chained.
    let clusters = dsu.into_groups();
    let mut lines = Vec::with_capacity(clusters.len());

    for group_indices in clusters {
        let mut group_words: Vec<OcrWord> = group_indices
            .into_iter()
            .map(|idx| valid_words[idx].clone())
            .collect();

        group_words.sort_by(|a, b| {
            a.bounds
                .x
                .total_cmp(&b.bounds.x)
                .then_with(|| a.bounds.y.total_cmp(&b.bounds.y))
        });

        // Split into contiguous X-segments if consecutive sorted words exceed max_word_gap_ratio
        // (allowing extra horizontal slack for fullwidth CJK punctuation like ，。！？： and
        // inline numeric/symbol tokens like 180%, 5 inside Chinese sentences).
        let mut current: Vec<OcrWord> = Vec::new();
        for word in group_words {
            if let Some(prev) = current.last() {
                let is_punct =
                    is_punctuation_token(&prev.text) || is_punctuation_token(&word.text);
                let is_cjk_inline_num = config.detect_vertical_cjk
                    && (is_inline_numeric_token(&prev.text) || is_inline_numeric_token(&word.text));
                let ref_h = if is_punct || is_cjk_inline_num {
                    prev.bounds.height.max(word.bounds.height)
                } else {
                    (prev.bounds.height + word.bounds.height) * 0.5
                };
                let max_gap_ratio = if is_cjk_inline_num {
                    config.max_word_gap_ratio.max(1.85)
                } else if is_punct {
                    config.max_word_gap_ratio.max(1.65)
                } else {
                    config.max_word_gap_ratio
                };
                let gap = prev.bounds.horizontal_gap(&word.bounds);
                if gap > ref_h * max_gap_ratio {
                    lines.push(build_text_line(std::mem::take(&mut current)));
                }
            }
            current.push(word);
        }
        if !current.is_empty() {
            lines.push(build_text_line(current));
        }
    }

    lines.sort_by(|a, b| {
        a.bounds
            .y
            .total_cmp(&b.bounds.y)
            .then_with(|| a.bounds.x.total_cmp(&b.bounds.x))
    });

    lines
}

/// Merges adjacent horizontal [`TextLine`]s into logical [`TextBlock`]s (paragraphs or dialogue
/// balloons) using connected components (Disjoint Set Union) so oval speech bubbles merge cleanly.
pub fn merge_lines_into_blocks(mut lines: Vec<TextLine>, config: &MergeConfig) -> Vec<TextBlock> {
    if lines.is_empty() {
        return Vec::new();
    }

    lines.sort_by(|a, b| {
        a.bounds
            .y
            .total_cmp(&b.bounds.y)
            .then_with(|| a.bounds.x.total_cmp(&b.bounds.x))
    });

    let n = lines.len();
    let mut dsu = DisjointSet::new(n);

    for i in 0..n {
        for j in (i + 1)..n {
            if lines_belong_to_same_block(&lines[i].bounds, &lines[j].bounds, config) {
                dsu.union(i, j);
            }
        }
    }

    let mut line_slots: Vec<Option<TextLine>> = lines.into_iter().map(Some).collect();
    let groups = dsu.into_groups();
    let mut blocks = Vec::with_capacity(groups.len());

    for group_indices in groups {
        let mut block_lines: Vec<TextLine> = group_indices
            .into_iter()
            .filter_map(|idx| line_slots[idx].take())
            .collect();

        if block_lines.is_empty() {
            continue;
        }

        // Order lines top-to-bottom (breaking ties left-to-right).
        block_lines.sort_by(|a, b| {
            let avg_h = (a.bounds.height + b.bounds.height) * 0.5;
            if (a.bounds.center_y() - b.bounds.center_y()).abs() <= avg_h * 0.4 {
                a.bounds.x.total_cmp(&b.bounds.x)
            } else {
                a.bounds.center_y().total_cmp(&b.bounds.center_y())
            }
        });

        let bounds = block_lines
            .iter()
            .map(|l| l.bounds)
            .reduce(|acc, b| acc.union(&b))
            .expect("block_lines is non-empty");

        let text = join_segments(block_lines.iter().map(|l| l.text.as_str()), true);

        blocks.push(TextBlock {
            text,
            bounds,
            lines: block_lines,
        });
    }

    // Sort blocks in predictable reading order: top-to-bottom, left-to-right.
    blocks.sort_by(|a, b| {
        a.bounds
            .y
            .total_cmp(&b.bounds.y)
            .then_with(|| a.bounds.x.total_cmp(&b.bounds.x))
    });

    blocks
}

/// Separates clearly vertical CJK strips or isolated vertically-stacked CJK character columns
/// from standard horizontal text.
fn partition_vertical_cjk_words(words: &[OcrWord]) -> (Vec<OcrWord>, Vec<OcrWord>) {
    let n = words.len();
    let mut is_vertical = vec![false; n];

    for (i, w) in words.iter().enumerate() {
        if !contains_cjk_or_cjk_punct(&w.text) {
            continue;
        }

        let b = &w.bounds;
        let char_count = w.text.trim().chars().count();
        let is_punct = is_punctuation_token(&w.text);

        // Tall multi-character vertical OCR strip (e.g. a whole vertical column returned as one
        // token). Never treat a single narrow punctuation mark like `！`, `？`, or `：` as a
        // standalone vertical strip on its own.
        if !is_punct && char_count >= 2 && b.height > b.width * 1.65 {
            is_vertical[i] = true;
            continue;
        }

        // Roughly square/narrow single-character CJK token stacked vertically with no tight horizontal neighbor.
        if char_count <= 2 && b.width <= b.height * 1.35 {
            let mut has_tight_horizontal_neighbor = false;
            let mut has_vertical_column_neighbor = false;

            for (j, other) in words.iter().enumerate() {
                if i == j || !contains_cjk_or_cjk_punct(&other.text) {
                    continue;
                }
                let ob = &other.bounds;
                let avg_h = (b.height + ob.height) * 0.5;
                let min_h = b.height.min(ob.height);
                let max_h = b.height.max(ob.height);
                if min_h <= 0.0 || (!is_punct && max_h / min_h > 1.8) {
                    continue;
                }

                if b.vertical_overlap_ratio(ob) >= 0.45 && b.horizontal_gap(ob) <= avg_h * 0.65 {
                    has_tight_horizontal_neighbor = true;
                    break;
                }

                if b.horizontal_overlap_ratio(ob) >= 0.55 && b.vertical_gap(ob) <= avg_h * 0.65 {
                    has_vertical_column_neighbor = true;
                }
            }

            if !has_tight_horizontal_neighbor && has_vertical_column_neighbor {
                is_vertical[i] = true;
            }
        }
    }

    let mut vertical = Vec::new();
    let mut horizontal = Vec::new();
    for (w, vert) in words.iter().zip(is_vertical) {
        if vert {
            vertical.push(w.clone());
        } else {
            horizontal.push(w.clone());
        }
    }

    (vertical, horizontal)
}

/// Groups vertical CJK tokens into top-to-bottom columns, then merges adjacent columns into
/// speech bubbles read right-to-left (traditional Chinese/manhua reading order).
fn merge_vertical_cjk_words(words: &[OcrWord], config: &MergeConfig) -> Vec<TextBlock> {
    let n = words.len();
    let mut col_dsu = DisjointSet::new(n);

    for i in 0..n {
        let a = &words[i].bounds;
        for (j, word_b) in words.iter().enumerate().skip(i + 1) {
            let b = &word_b.bounds;
            let min_w = a.width.min(b.width);
            let max_w = a.width.max(b.width);
            if min_w <= 0.0 || max_w / min_w > config.max_word_height_ratio {
                continue;
            }
            let avg_w = (a.width + b.width) * 0.5;
            if a.horizontal_overlap_ratio(b) >= 0.45 && a.vertical_gap(b) <= avg_w * 0.85 {
                col_dsu.union(i, j);
            }
        }
    }

    let mut columns: Vec<TextLine> = col_dsu
        .into_groups()
        .into_iter()
        .map(|indices| {
            let mut col_words: Vec<OcrWord> =
                indices.into_iter().map(|idx| words[idx].clone()).collect();
            col_words.sort_by(|a, b| a.bounds.y.total_cmp(&b.bounds.y));
            let bounds = col_words
                .iter()
                .map(|w| w.bounds)
                .reduce(|acc, b| acc.union(&b))
                .expect("column is non-empty");
            let text = join_segments(col_words.iter().map(|w| w.text.as_str()), false);
            TextLine {
                text,
                bounds,
                words: col_words,
            }
        })
        .collect();

    if columns.is_empty() {
        return Vec::new();
    }

    // Merge nearby vertical columns into right-to-left dialogue blocks.
    let m = columns.len();
    let mut blk_dsu = DisjointSet::new(m);

    for i in 0..m {
        let a = &columns[i].bounds;
        for (j, col_b) in columns.iter().enumerate().skip(i + 1) {
            let b = &col_b.bounds;
            let min_w = a.width.min(b.width);
            let max_w = a.width.max(b.width);
            if min_w <= 0.0 || max_w / min_w > config.max_line_height_ratio {
                continue;
            }
            let avg_w = (a.width + b.width) * 0.5;
            if a.vertical_overlap_ratio(b) >= 0.35 && a.horizontal_gap(b) <= avg_w * 1.25 {
                blk_dsu.union(i, j);
            }
        }
    }

    let mut col_slots: Vec<Option<TextLine>> = columns.drain(..).map(Some).collect();
    let mut blocks = Vec::new();

    for group in blk_dsu.into_groups() {
        let mut block_cols: Vec<TextLine> = group
            .into_iter()
            .filter_map(|idx| col_slots[idx].take())
            .collect();
        if block_cols.is_empty() {
            continue;
        }

        // Traditional vertical CJK columns are read right-to-left.
        block_cols.sort_by(|a, b| {
            b.bounds
                .center_x()
                .total_cmp(&a.bounds.center_x())
                .then_with(|| a.bounds.y.total_cmp(&b.bounds.y))
        });

        let bounds = block_cols
            .iter()
            .map(|c| c.bounds)
            .reduce(|acc, b| acc.union(&b))
            .expect("block_cols is non-empty");

        let text = join_segments(block_cols.iter().map(|c| c.text.as_str()), false);

        blocks.push(TextBlock {
            text,
            bounds,
            lines: block_cols,
        });
    }

    blocks
}

fn words_belong_to_same_line(wa: &OcrWord, wb: &OcrWord, config: &MergeConfig) -> bool {
    let a = &wa.bounds;
    let b = &wb.bounds;
    let min_h = a.height.min(b.height);
    let max_h = a.height.max(b.height);
    if min_h <= 0.0 {
        return false;
    }

    // Small OCR punctuation marks (e.g. 4px commas, periods, quotes, CJK ，。！？) have smaller
    // bounding boxes or wider em-square padding; attach them cleanly to adjacent text on the line.
    if is_punctuation_token(&wa.text) || is_punctuation_token(&wb.text) {
        let (taller, shorter) = if a.height >= b.height { (a, b) } else { (b, a) };
        let margin = taller.height * 0.40;
        let inside_vertical_band =
            shorter.y >= taller.y - margin && shorter.bottom() <= taller.bottom() + margin;
        if inside_vertical_band && a.horizontal_gap(b) <= max_h * 1.65 {
            return true;
        }
    }

    // Inline numbers/percentages (e.g. `180%`, `5`) inside a Chinese sentence often have spaces
    // around them and shorter glyph heights than surrounding Hanzi; glue them to the same line.
    if config.detect_vertical_cjk
        && (is_inline_numeric_token(&wa.text) || is_inline_numeric_token(&wb.text))
    {
        let (taller, shorter) = if a.height >= b.height { (a, b) } else { (b, a) };
        let margin = taller.height * 0.40;
        let inside_vertical_band =
            shorter.y >= taller.y - margin && shorter.bottom() <= taller.bottom() + margin;
        if inside_vertical_band && a.horizontal_gap(b) <= max_h * 1.85 {
            return true;
        }
    }

    if (max_h / min_h) > config.max_word_height_ratio {
        return false;
    }

    let avg_h = (a.height + b.height) * 0.5;
    let vertical_aligned = a.vertical_overlap_ratio(b) >= config.min_word_vertical_overlap
        || (a.center_y() - b.center_y()).abs() <= min_h * 0.45;

    if !vertical_aligned {
        return false;
    }

    a.horizontal_gap(b) <= avg_h * config.max_word_gap_ratio
}

#[inline]
fn is_inline_numeric_token(text: &str) -> bool {
    let trimmed = text.trim();
    !trimmed.is_empty()
        && trimmed.chars().any(|c| c.is_ascii_digit())
        && trimmed.chars().all(|c| {
            c.is_ascii_digit() || matches!(c, '%' | '％' | '.' | ',' | '+' | '-' | '/' | '~')
        })
}

#[inline]
fn is_punctuation_token(text: &str) -> bool {
    let trimmed = text.trim();
    !trimmed.is_empty()
        && trimmed.chars().all(|c| {
            c.is_ascii_punctuation()
                || matches!(
                    c,
                    '—' | '–'
                        | '…'
                        | '“'
                        | '”'
                        | '‘'
                        | '’'
                        | '、'
                        | '。'
                        | '，'
                        | '！'
                        | '？'
                        | '；'
                        | '：'
                        | '（'
                        | '）'
                        | '「'
                        | '」'
                        | '『'
                        | '』'
                        | '【'
                        | '】'
                        | '《'
                        | '》'
                )
        })
}

#[inline]
fn contains_cjk_or_cjk_punct(text: &str) -> bool {
    text.chars().any(is_cjk_char)
}

fn lines_belong_to_same_block(a: &BoundingBox, b: &BoundingBox, config: &MergeConfig) -> bool {
    let min_h = a.height.min(b.height);
    let max_h = a.height.max(b.height);
    if min_h <= 0.0 || (max_h / min_h) > config.max_line_height_ratio {
        return false;
    }

    let avg_h = (a.height + b.height) * 0.5;
    let v_gap = a.vertical_gap(b);

    // Must be vertically close enough to belong to the same paragraph/balloon.
    if v_gap > avg_h * config.max_line_gap_ratio {
        return false;
    }

    // If two lines are practically on the same horizontal row (side-by-side columns),
    // only merge if they are very close horizontally (not separate speech bubbles or UI buttons).
    if a.vertical_overlap_ratio(b) >= 0.5 {
        return a.horizontal_gap(b) <= avg_h * config.max_line_horizontal_slack_ratio;
    }

    // Stacked lines: either horizontally overlapping or within tight horizontal slack.
    let h_overlap = a.horizontal_overlap(b);
    if h_overlap > 0.0 {
        return true;
    }

    a.horizontal_gap(b) <= avg_h * config.max_line_horizontal_slack_ratio
}

fn build_text_line(words: Vec<OcrWord>) -> TextLine {
    let bounds = words
        .iter()
        .map(|w| w.bounds)
        .reduce(|acc, b| acc.union(&b))
        .expect("words must be non-empty");

    let text = join_segments(words.iter().map(|w| w.text.as_str()), false);

    TextLine {
        text,
        bounds,
        words,
    }
}

/// Joins word or line text segments without introducing spurious spaces between CJK characters,
/// while preserving clean English punctuation spacing and de-hyphenating cross-line wraps.
fn join_segments<'a>(
    segments: impl IntoIterator<Item = &'a str>,
    merge_line_break_hyphens: bool,
) -> String {
    let mut result = String::new();

    for raw in segments {
        let seg = raw.trim();
        if seg.is_empty() {
            continue;
        }

        if result.is_empty() {
            result.push_str(seg);
            continue;
        }

        let prev_char = result.chars().last();
        let next_char = seg.chars().next();

        // Check if previous line ended with a word-wrap soft hyphen (e.g. "adven-" + "ture" -> "adventure").
        let should_dehyphenate = merge_line_break_hyphens
            && matches!(prev_char, Some('-' | '\u{00AD}'))
            && next_char.is_some_and(|c| c.is_lowercase() && !is_cjk_char(c))
            && result
                .chars()
                .rev()
                .nth(1)
                .is_some_and(|c| c.is_alphabetic() && !is_cjk_char(c));

        if should_dehyphenate {
            result.pop();
            result.push_str(seg);
            continue;
        }

        match (prev_char, next_char) {
            // Avoid inserting spaces between adjacent CJK characters/punctuation.
            (Some(prev), Some(next)) if is_cjk_char(prev) && is_cjk_char(next) => {
                result.push_str(seg);
            }
            // Also avoid artificial space when CJK touches Chinese/fullwidth punctuation or digits cleanly.
            (Some(prev), Some(next))
                if (is_cjk_char(prev) && is_opening_or_closing_punct(next))
                    || (is_opening_punct(prev) && is_cjk_char(next)) =>
            {
                result.push_str(seg);
            }
            // Never insert space right after opening brackets/quotes.
            (Some(prev), _) if is_opening_punct(prev) => {
                result.push_str(seg);
            }
            // Never insert space right before closing punctuation.
            (_, Some(next)) if is_closing_punct(next) => {
                result.push_str(seg);
            }
            _ => {
                result.push(' ');
                result.push_str(seg);
            }
        }
    }

    result
}

#[inline]
fn is_opening_punct(c: char) -> bool {
    matches!(c, '(' | '[' | '{' | '“' | '‘' | '「' | '『' | '【' | '《' | '（')
}

#[inline]
fn is_closing_punct(c: char) -> bool {
    matches!(
        c,
        ',' | '.'
            | '!'
            | '?'
            | ';'
            | ':'
            | '%'
            | '％'
            | ')'
            | ']'
            | '}'
            | '”'
            | '’'
            | '、'
            | '。'
            | '，'
            | '！'
            | '？'
            | '；'
            | '：'
            | '）'
            | '」'
            | '』'
            | '】'
            | '》'
    )
}

#[inline]
fn is_opening_or_closing_punct(c: char) -> bool {
    is_opening_punct(c) || is_closing_punct(c)
}

#[inline]
fn is_cjk_char(c: char) -> bool {
    matches!(
        c as u32,
        0x3000..=0x303F // CJK Symbols and Punctuation
        | 0x3040..=0x309F // Hiragana
        | 0x30A0..=0x30FF // Katakana
        | 0x31F0..=0x31FF // Katakana Phonetic Extensions
        | 0x3400..=0x4DBF // CJK Unified Ideographs Extension A
        | 0x4E00..=0x9FFF // CJK Unified Ideographs
        | 0xAC00..=0xD7AF // Hangul Syllables
        | 0xF900..=0xFAFF // CJK Compatibility Ideographs
        | 0xFF00..=0xFFEF // Halfwidth and Fullwidth Forms
    )
}

struct DisjointSet {
    parent: Vec<usize>,
    rank: Vec<u8>,
}

impl DisjointSet {
    fn new(size: usize) -> Self {
        Self {
            parent: (0..size).collect(),
            rank: vec![0; size],
        }
    }

    fn find(&mut self, mut x: usize) -> usize {
        while self.parent[x] != x {
            self.parent[x] = self.parent[self.parent[x]];
            x = self.parent[x];
        }
        x
    }

    fn union(&mut self, a: usize, b: usize) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra == rb {
            return;
        }
        match self.rank[ra].cmp(&self.rank[rb]) {
            std::cmp::Ordering::Less => self.parent[ra] = rb,
            std::cmp::Ordering::Greater => self.parent[rb] = ra,
            std::cmp::Ordering::Equal => {
                self.parent[rb] = ra;
                self.rank[ra] = self.rank[ra].saturating_add(1);
            }
        }
    }

    fn into_groups(mut self) -> Vec<Vec<usize>> {
        let mut root_to_group = vec![usize::MAX; self.parent.len()];
        let mut groups: Vec<Vec<usize>> = Vec::new();

        for i in 0..self.parent.len() {
            let root = self.find(i);
            let group_idx = if root_to_group[root] == usize::MAX {
                let idx = groups.len();
                root_to_group[root] = idx;
                groups.push(Vec::new());
                idx
            } else {
                root_to_group[root]
            };
            groups[group_idx].push(i);
        }

        groups
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, x: f32, y: f32, w: f32, h: f32) -> OcrWord {
        OcrWord::new(text, BoundingBox::new(x, y, w, h))
    }

    #[test]
    fn merges_centered_manga_speech_bubble_into_one_block() {
        let words = vec![
            word("Wait...", 140.0, 100.0, 60.0, 20.0),
            word("What", 100.0, 126.0, 48.0, 20.0),
            word("did", 154.0, 126.0, 30.0, 20.0),
            word("you", 190.0, 126.0, 34.0, 20.0),
            word("just", 230.0, 126.0, 34.0, 20.0),
            word("say?!", 145.0, 152.0, 52.0, 20.0),
        ];

        let blocks = merge_words_into_blocks(&words, &MergeConfig::default());
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].text, "Wait... What did you just say?!");
        assert_eq!(blocks[0].lines.len(), 3);
        assert_eq!(blocks[0].bounds, BoundingBox::new(100.0, 100.0, 164.0, 72.0));
    }

    #[test]
    fn merges_english_multiline_sentence_with_hyphenation_and_punctuation() {
        let words = vec![
            word("Checkpoints", 100.0, 200.0, 110.0, 20.0),
            word("replen-", 218.0, 200.0, 68.0, 20.0),
            word("ish", 100.0, 228.0, 28.0, 20.0),
            word("your", 136.0, 228.0, 42.0, 20.0),
            word("life", 186.0, 228.0, 30.0, 20.0),
            word(",", 218.0, 241.0, 4.0, 4.0),
            word("mana", 228.0, 228.0, 48.0, 20.0),
            word("(", 282.0, 228.0, 6.0, 20.0),
            word("MP", 290.0, 228.0, 26.0, 20.0),
            word(")", 318.0, 228.0, 6.0, 20.0),
            word(".", 326.0, 242.0, 4.0, 4.0),
        ];

        let blocks = merge_words_into_blocks_for_language(&words, SourceLanguage::English);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].text, "Checkpoints replenish your life, mana (MP).");
    }

    #[test]
    fn merges_horizontal_chinese_dialogue_without_spaces_and_separates_ui_buttons() {
        let words = vec![
            // Two-line Chinese dialogue block
            word("请", 100.0, 200.0, 22.0, 22.0),
            word("按下", 123.0, 200.0, 44.0, 22.0),
            word("确认键", 168.0, 200.0, 66.0, 22.0),
            word("开启", 100.0, 228.0, 44.0, 22.0),
            word("宝箱", 145.0, 228.0, 44.0, 22.0),
            word("。", 190.0, 240.0, 8.0, 8.0),
            // Two side-by-side compact Chinese UI buttons below (gap = 46px > 1.15 * 22 = 25.3px)
            word("确定", 100.0, 320.0, 44.0, 22.0),
            word("返回", 190.0, 320.0, 44.0, 22.0),
        ];

        let blocks =
            merge_words_into_blocks_for_language(&words, SourceLanguage::ChineseSimplified);
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[0].text, "请按下确认键开启宝箱。");
        assert_eq!(blocks[1].text, "确定");
        assert_eq!(blocks[2].text, "返回");
    }

    #[test]
    fn merges_vertical_chinese_columns_right_to_left() {
        // Traditional vertical manhua bubble: right column ("你终于") read before left column ("来了！").
        let words = vec![
            // Left column (x = 180)
            word("来", 180.0, 100.0, 24.0, 24.0),
            word("了", 180.0, 128.0, 24.0, 24.0),
            word("！", 180.0, 156.0, 24.0, 24.0),
            // Right column (x = 220, gap = 16px <= 1.25 * 24 = 30px)
            word("你", 220.0, 100.0, 24.0, 24.0),
            word("终", 220.0, 128.0, 24.0, 24.0),
            word("于", 220.0, 156.0, 24.0, 24.0),
        ];

        let blocks =
            merge_words_into_blocks_for_language(&words, SourceLanguage::ChineseTraditional);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].text, "你终于来了！");
        assert_eq!(blocks[0].lines.len(), 2);
    }

    #[test]
    fn keeps_side_by_side_bubbles_separate() {
        let words = vec![
            word("Over", 50.0, 100.0, 45.0, 20.0),
            word("here!", 102.0, 100.0, 48.0, 20.0),
            word("Hurry", 60.0, 126.0, 50.0, 20.0),
            word("up!", 116.0, 126.0, 30.0, 20.0),
            word("Got", 420.0, 100.0, 34.0, 20.0),
            word("it!", 460.0, 100.0, 22.0, 20.0),
            word("Coming!", 425.0, 126.0, 72.0, 20.0),
        ];

        let blocks = merge_words_into_blocks(&words, &MergeConfig::default());
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].text, "Over here! Hurry up!");
        assert_eq!(blocks[1].text, "Got it! Coming!");
    }

    #[test]
    fn separates_distant_hud_from_game_subtitle() {
        let words = vec![
            word("HP", 1700.0, 30.0, 28.0, 18.0),
            word("100/100", 1736.0, 30.0, 74.0, 18.0),
            word("Press", 760.0, 940.0, 56.0, 24.0),
            word("E", 824.0, 940.0, 16.0, 24.0),
            word("to", 848.0, 940.0, 22.0, 24.0),
            word("interact", 878.0, 940.0, 82.0, 24.0),
        ];

        let blocks = merge_words_into_blocks(&words, &MergeConfig::default());
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].text, "HP 100/100");
        assert_eq!(blocks[1].text, "Press E to interact");
    }

    #[test]
    fn joins_cjk_words_without_artificial_spaces() {
        let words = vec![
            word("こん", 100.0, 200.0, 36.0, 22.0),
            word("にちは", 138.0, 200.0, 54.0, 22.0),
            word("世界！", 110.0, 228.0, 60.0, 22.0),
        ];

        let blocks = merge_words_into_blocks(&words, &MergeConfig::default());
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].text, "こんにちは世界！");
    }

    #[test]
    fn attaches_small_punctuation_tokens_to_line() {
        let words = vec![
            word("Hello", 100.0, 100.0, 50.0, 18.0),
            word(",", 152.0, 113.0, 4.0, 4.0),
            word("world", 162.0, 100.0, 48.0, 18.0),
            word(".", 211.0, 114.0, 3.0, 3.0),
        ];

        let blocks = merge_words_into_blocks(&words, &MergeConfig::default());
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].text, "Hello, world.");
    }

    #[test]
    fn dual_pass_merge_prefers_hanzi_over_latin_gibberish_at_same_region() {
        let en_blocks = merge_words_into_blocks_for_language(
            &[
                // English OCR hallucinated garbage over Chinese text at (100, 100)
                word("Hf+Z/IVE", 102.0, 100.0, 118.0, 24.0),
                // Clean English sentence elsewhere at (100, 240)
                word("Press", 100.0, 240.0, 52.0, 20.0),
                word("E", 160.0, 240.0, 16.0, 20.0),
                word("to", 184.0, 240.0, 22.0, 20.0),
                word("open", 214.0, 240.0, 46.0, 20.0),
            ],
            SourceLanguage::English,
        );

        let zh_blocks = merge_words_into_blocks_for_language(
            &[
                // Chinese OCR accurately read Hanzi at (100, 100)
                word("请按下确认键", 100.0, 99.0, 126.0, 25.0),
                // Chinese OCR read the English line without proper spaces at (100, 240)
                word("PressEtoopen", 100.0, 240.0, 160.0, 20.0),
            ],
            SourceLanguage::ChineseSimplified,
        );

        let merged = merge_dual_pass_blocks(en_blocks, zh_blocks);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].text, "请按下确认键");
        assert_eq!(merged[1].text, "Press E to open");
    }

    #[test]
    fn dual_pass_merge_drops_latin_from_zh_pass_and_removes_partial_garbled_en_fragments() {
        let en_blocks = merge_words_into_blocks_for_language(
            &[
                // Two small garbled English OCR fragments overlapping a single Chinese sentence
                word("Hf+Z", 108.0, 102.0, 42.0, 20.0),
                word("7/@E", 210.0, 101.0, 38.0, 21.0),
                // Clean English UI elsewhere
                word("Settings", 100.0, 260.0, 74.0, 20.0),
            ],
            SourceLanguage::English,
        );

        let zh_blocks = merge_words_into_blocks_for_language(
            &[
                // Clean Hanzi sentence spanning x=100..280
                word("欢迎来到异世界，请选择角色！", 100.0, 100.0, 180.0, 24.0),
                // Pure-Latin/number block detected ONLY by Chinese OCR pass (must be dropped!)
                word("Settings2026", 400.0, 260.0, 110.0, 20.0),
            ],
            SourceLanguage::ChineseSimplified,
        );

        let merged = merge_dual_pass_blocks(en_blocks, zh_blocks);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].text, "欢迎来到异世界，请选择角色！");
        assert_eq!(merged[1].text, "Settings");
    }

    #[test]
    fn dual_pass_merge_rejects_zh_hallucinations_on_english_lines_and_tiny_icons() {
        let en_blocks = merge_words_into_blocks_for_language(
            &[
                word("@", 17.0, 83.0, 12.0, 12.0),
                word("Automations", 32.0, 83.0, 74.0, 12.0),
            ],
            SourceLanguage::English,
        );

        let zh_blocks = merge_words_into_blocks_for_language(
            &[
                // zh-Hans misreading "@ Automations" with 2 hallucinated Hanzi among 5 Latin letters
                word("@ 厶 uton 记 t", 17.0, 83.0, 88.0, 12.0),
                // Tiny 11x11 UI icon hallucinated as single Hanzi "令"
                word("令", 90.0, 18.0, 11.0, 11.0),
                // Real mixed RPG Chinese + Latin block (must be kept!)
                word("HP恢复50点", 200.0, 200.0, 96.0, 22.0),
            ],
            SourceLanguage::ChineseSimplified,
        );

        let merged = merge_dual_pass_blocks(en_blocks, zh_blocks);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].text, "@ Automations");
        assert_eq!(merged[1].text, "HP恢复50点");
    }

    #[test]
    fn merges_chinese_multiline_paragraph_with_fullwidth_punctuation() {
        let words = vec![
            // Line 1 with CJK comma + wider fullwidth em-square gap (28px on 22px font = 1.27x)
            word("前方", 100.0, 100.0, 44.0, 22.0),
            word("危险", 146.0, 100.0, 44.0, 22.0),
            word("，", 192.0, 112.0, 8.0, 10.0),
            word("请小心", 224.0, 100.0, 66.0, 22.0),
            word("！", 292.0, 102.0, 8.0, 18.0),
            // Line 2 directly below (vertical gap = 20px = 0.91 * 22px <= 1.05 * 22px)
            word("是否", 100.0, 142.0, 44.0, 22.0),
            word("继续", 146.0, 142.0, 44.0, 22.0),
            word("前进", 192.0, 142.0, 44.0, 22.0),
            word("？", 238.0, 142.0, 10.0, 22.0),
        ];

        let blocks =
            merge_words_into_blocks_for_language(&words, SourceLanguage::ChineseSimplified);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].text, "前方危险，请小心！是否继续前进？");
        assert_eq!(blocks[0].lines.len(), 2);
    }

    #[test]
    fn merges_chinese_sentence_with_inline_numbers_and_quotes_into_one_paragraph() {
        let words = vec![
            word("向前方挥出火焰剑气", 32.0, 114.0, 144.0, 16.0),
            word("，", 177.0, 122.0, 6.0, 8.0),
            word("对路径上的敌人造成", 186.0, 114.0, 144.0, 16.0),
            // Inline ASCII number + fullwidth percent with space padding around it
            word("180", 348.0, 116.0, 26.0, 13.0),
            word("％", 376.0, 116.0, 12.0, 13.0),
            word("攻击力的火属性伤害", 404.0, 114.0, 144.0, 16.0),
            word("，", 550.0, 122.0, 6.0, 8.0),
            // Second wrapped line containing inline "5"
            word("并附加灼烧效果", 32.0, 146.0, 112.0, 16.0),
            word("，", 146.0, 154.0, 6.0, 8.0),
            word("持续", 156.0, 146.0, 32.0, 16.0),
            word("5", 204.0, 148.0, 9.0, 13.0),
            word("秒", 226.0, 146.0, 16.0, 16.0),
            word("。", 244.0, 154.0, 6.0, 8.0),
        ];

        let blocks =
            merge_words_into_blocks_for_language(&words, SourceLanguage::ChineseSimplified);
        assert_eq!(blocks.len(), 1);
        assert!(blocks[0].text.contains("180％"));
        assert!(blocks[0].text.contains("持续 5 秒。"));
        assert!(blocks[0].text.contains("向前方挥出火焰剑气，对路径上的敌人造成"));
    }

    #[test]
    fn dual_pass_drops_single_hanzi_false_positive_inside_clean_indonesian_sentence() {
        let en_blocks = merge_words_into_blocks_for_language(
            &[
                word("Baris", 380.0, 260.0, 40.0, 16.0),
                word("ini", 426.0, 260.0, 20.0, 16.0),
                word("sudah", 452.0, 260.0, 44.0, 16.0),
                word("Bahasa", 502.0, 260.0, 52.0, 16.0),
                word("Indonesia,", 560.0, 260.0, 74.0, 16.0),
                word("dilewati.", 640.0, 260.0, 62.0, 16.0),
            ],
            SourceLanguage::English,
        );
        let zh_blocks = merge_words_into_blocks_for_language(
            &[
                // zh-Hans misreading italic "Baris" as "柴" inside the clean Indonesian sentence
                word("柴", 382.0, 260.0, 24.0, 16.0),
                // Thin horizontal dash misread as "一"
                word("一", 520.0, 120.0, 18.0, 4.0),
            ],
            SourceLanguage::ChineseSimplified,
        );

        let merged = merge_dual_pass_blocks(en_blocks, zh_blocks);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].text, "Baris ini sudah Bahasa Indonesia, dilewati.");
    }

    #[test]
    fn handles_empty_and_invalid_words() {
        let words = vec![
            word("   ", 10.0, 10.0, 20.0, 20.0),
            word("zero", 10.0, 10.0, 0.0, 20.0),
        ];
        assert!(merge_words_into_blocks(&words, &MergeConfig::default()).is_empty());
        assert!(merge_words_into_blocks(&[], &MergeConfig::default()).is_empty());
    }
}
