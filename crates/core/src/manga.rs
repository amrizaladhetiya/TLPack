/// Default horizontal width (in pixels) for lightweight grayscale change-detection thumbnails.
pub const DEFAULT_THUMB_WIDTH: u32 = 160;

/// Compact 8-bit grayscale thumbnail (~14 KB for 16:9 screens) used by Auto Manga Mode to detect
/// scrolling and page turns with minimal CPU and memory overhead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrayscaleThumbnail {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// Difference statistics between two [`GrayscaleThumbnail`] frames.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameDiffMetrics {
    /// Mean absolute luminance difference across compared pixels normalized to `0.0..=1.0`.
    pub mean_abs_diff: f32,
    /// Fraction of compared pixels (`0.0..=1.0`) whose luminance changed by at least `pixel_delta_threshold`.
    pub changed_pixel_ratio: f32,
}

/// Inclusive thumbnail-space rectangle `(x0, y0, x1, y1)` corresponding to a translated text block.
pub type ThumbRegion = (u32, u32, u32, u32);

impl GrayscaleThumbnail {
    /// Computes normalized luminance difference across the entire frame against `other`.
    ///
    /// Returns maximum difference (`1.0`, `1.0`) if frame dimensions differ (e.g. monitor switched).
    pub fn diff(&self, other: &Self, pixel_delta_threshold: u8) -> FrameDiffMetrics {
        self.diff_viewport(other, pixel_delta_threshold, 0)
    }

    /// Computes normalized luminance difference while ignoring the top `edge_margin_rows` and
    /// bottom `edge_margin_rows` (e.g. OS taskbar clocks, browser tabs, NVIDIA FPS HUD).
    pub fn diff_viewport(
        &self,
        other: &Self,
        pixel_delta_threshold: u8,
        edge_margin_rows: u32,
    ) -> FrameDiffMetrics {
        if self.width != other.width
            || self.height != other.height
            || self.pixels.len() != other.pixels.len()
            || self.pixels.is_empty()
        {
            return FrameDiffMetrics {
                mean_abs_diff: 1.0,
                changed_pixel_ratio: 1.0,
            };
        }

        let margin = if self.height > edge_margin_rows.saturating_mul(2) {
            edge_margin_rows
        } else {
            0
        };
        let y_start = margin;
        let y_end = self.height - margin;

        let mut total_diff: u64 = 0;
        let mut changed_count: u64 = 0;
        let mut pixel_count: u64 = 0;

        for y in y_start..y_end {
            let row = (y * self.width) as usize;
            let row_end = row + self.width as usize;
            for (&a, &b) in self.pixels[row..row_end]
                .iter()
                .zip(other.pixels[row..row_end].iter())
            {
                let delta = a.abs_diff(b);
                total_diff += u64::from(delta);
                if delta >= pixel_delta_threshold {
                    changed_count += 1;
                }
                pixel_count += 1;
            }
        }

        if pixel_count == 0 {
            return FrameDiffMetrics {
                mean_abs_diff: 0.0,
                changed_pixel_ratio: 0.0,
            };
        }

        let count = pixel_count as f32;
        FrameDiffMetrics {
            mean_abs_diff: (total_diff as f32) / (count * 255.0),
            changed_pixel_ratio: (changed_count as f32) / count,
        }
    }

    /// Computes luminance difference strictly inside the union of `regions` (e.g., where translated
    /// speech bubbles/text blocks currently sit). Returns `None` if `regions` covers zero pixels.
    pub fn diff_in_regions(
        &self,
        other: &Self,
        regions: &[ThumbRegion],
        pixel_delta_threshold: u8,
    ) -> Option<FrameDiffMetrics> {
        if regions.is_empty()
            || self.width != other.width
            || self.height != other.height
            || self.pixels.len() != other.pixels.len()
        {
            return None;
        }

        let mut visited = vec![false; self.pixels.len()];
        let mut total_diff: u64 = 0;
        let mut changed_count: u64 = 0;
        let mut pixel_count: u64 = 0;

        for &(rx0, ry0, rx1, ry1) in regions {
            let x0 = rx0.min(self.width.saturating_sub(1));
            let y0 = ry0.min(self.height.saturating_sub(1));
            let x1 = rx1.min(self.width.saturating_sub(1));
            let y1 = ry1.min(self.height.saturating_sub(1));
            if x1 < x0 || y1 < y0 {
                continue;
            }
            for y in y0..=y1 {
                let row = (y * self.width) as usize;
                for x in x0..=x1 {
                    let idx = row + x as usize;
                    if visited[idx] {
                        continue;
                    }
                    visited[idx] = true;
                    let delta = self.pixels[idx].abs_diff(other.pixels[idx]);
                    total_diff += u64::from(delta);
                    if delta >= pixel_delta_threshold {
                        changed_count += 1;
                    }
                    pixel_count += 1;
                }
            }
        }

        if pixel_count == 0 {
            return None;
        }

        let count = pixel_count as f32;
        Some(FrameDiffMetrics {
            mean_abs_diff: (total_diff as f32) / (count * 255.0),
            changed_pixel_ratio: (changed_count as f32) / count,
        })
    }

    /// Computes luminance difference across the viewport *excluding* `excluded_regions` (e.g., our
    /// own opaque `WDA_NONE` overlay boxes) and top/bottom `edge_margin_rows`.
    ///
    /// Also returns the bounding box of changed uncovered pixels (if any) so callers can separate
    /// broad page scrolling from tiny localized animations/notifications.
    pub fn diff_outside_regions(
        &self,
        other: &Self,
        excluded_regions: &[ThumbRegion],
        pixel_delta_threshold: u8,
        edge_margin_rows: u32,
    ) -> Option<(FrameDiffMetrics, Option<ThumbRegion>)> {
        if self.width != other.width
            || self.height != other.height
            || self.pixels.len() != other.pixels.len()
            || self.pixels.is_empty()
        {
            return Some((
                FrameDiffMetrics {
                    mean_abs_diff: 1.0,
                    changed_pixel_ratio: 1.0,
                },
                Some((
                    0,
                    0,
                    self.width.saturating_sub(1),
                    self.height.saturating_sub(1),
                )),
            ));
        }

        let margin = if self.height > edge_margin_rows.saturating_mul(2) {
            edge_margin_rows
        } else {
            0
        };
        let y_start = margin;
        let y_end = self.height - margin;

        let mut excluded = vec![false; self.pixels.len()];
        for &(rx0, ry0, rx1, ry1) in excluded_regions {
            let x0 = rx0.min(self.width.saturating_sub(1));
            let y0 = ry0.min(self.height.saturating_sub(1));
            let x1 = rx1.min(self.width.saturating_sub(1));
            let y1 = ry1.min(self.height.saturating_sub(1));
            if x1 < x0 || y1 < y0 {
                continue;
            }
            for y in y0..=y1 {
                let row = (y * self.width) as usize;
                for x in x0..=x1 {
                    excluded[row + x as usize] = true;
                }
            }
        }

        let mut total_diff: u64 = 0;
        let mut changed_count: u64 = 0;
        let mut pixel_count: u64 = 0;
        let mut min_x = u32::MAX;
        let mut min_y = u32::MAX;
        let mut max_x = 0u32;
        let mut max_y = 0u32;

        for y in y_start..y_end {
            let row = (y * self.width) as usize;
            for x in 0..self.width {
                let idx = row + x as usize;
                if excluded[idx] {
                    continue;
                }
                let delta = self.pixels[idx].abs_diff(other.pixels[idx]);
                total_diff += u64::from(delta);
                if delta >= pixel_delta_threshold {
                    changed_count += 1;
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x);
                    max_y = max_y.max(y);
                }
                pixel_count += 1;
            }
        }

        if pixel_count == 0 {
            return None;
        }

        let count = pixel_count as f32;
        let metrics = FrameDiffMetrics {
            mean_abs_diff: (total_diff as f32) / (count * 255.0),
            changed_pixel_ratio: (changed_count as f32) / count,
        };
        let bounds = (changed_count > 0).then_some((min_x, min_y, max_x, max_y));
        Some((metrics, bounds))
    }

    /// Returns `true` when `other` looks like a uniform semi-transparent black screen dim applied
    /// over `self` (e.g., Windows `Win+PrintScreen` flash or Snipping Tool veil) rather than real
    /// page scrolling or scene transitions.
    pub fn is_uniform_darken(
        &self,
        other: &Self,
        pixel_delta_threshold: u8,
        edge_margin_rows: u32,
    ) -> bool {
        if self.width != other.width
            || self.height != other.height
            || self.pixels.len() != other.pixels.len()
            || self.pixels.is_empty()
        {
            return false;
        }

        let margin = if self.height > edge_margin_rows.saturating_mul(2) {
            edge_margin_rows
        } else {
            0
        };
        let y_start = margin;
        let y_end = self.height - margin;

        let mut darker_count: u64 = 0;
        let mut brighter_count: u64 = 0;
        let mut total_count: u64 = 0;
        let mut ref_min: u8 = u8::MAX;
        let mut ref_max: u8 = 0;
        let mut ratio_sum: u64 = 0;
        let mut lit_count: u64 = 0;

        for y in y_start..y_end {
            let row = (y * self.width) as usize;
            let row_end = row + self.width as usize;
            for (&a, &b) in self.pixels[row..row_end]
                .iter()
                .zip(other.pixels[row..row_end].iter())
            {
                total_count += 1;
                ref_min = ref_min.min(a);
                ref_max = ref_max.max(a);

                if a >= b.saturating_add(pixel_delta_threshold) {
                    darker_count += 1;
                } else if b >= a.saturating_add(pixel_delta_threshold) {
                    brighter_count += 1;
                }

                if a >= 64 {
                    ratio_sum += (u64::from(b) * 256) / u64::from(a);
                    lit_count += 1;
                }
            }
        }

        if total_count == 0 || lit_count == 0 {
            return false;
        }
        // Require real visual contrast in the reference screen so flat synthetic colors never
        // spoof a dim veil.
        if ref_max.saturating_sub(ref_min) < 40 {
            return false;
        }

        let darker_ratio = (darker_count as f32) / (total_count as f32);
        let brighter_ratio = (brighter_count as f32) / (total_count as f32);
        if darker_ratio < 0.25 || brighter_ratio > 0.025 {
            return false;
        }

        let mean_ratio = (ratio_sum / lit_count) as i32;
        if !(64..=215).contains(&mean_ratio) {
            return false;
        }

        let mut consistent_lit: u64 = 0;
        for y in y_start..y_end {
            let row = (y * self.width) as usize;
            let row_end = row + self.width as usize;
            for (&a, &b) in self.pixels[row..row_end]
                .iter()
                .zip(other.pixels[row..row_end].iter())
            {
                if a >= 64 {
                    let r = ((u32::from(b) * 256) / u32::from(a)) as i32;
                    if (r - mean_ratio).abs() <= 32 {
                        consistent_lit += 1;
                    }
                }
            }
        }

        (consistent_lit as f32) / (lit_count as f32) >= 0.80
    }

    /// Returns the thumbnail bounding box `(min_x, min_y, max_x, max_y)` of pixels differing by at
    /// least `pixel_delta_threshold` inside the content viewport, or `None` if no pixels differ.
    pub fn changed_bounds(
        &self,
        other: &Self,
        pixel_delta_threshold: u8,
        edge_margin_rows: u32,
    ) -> Option<ThumbRegion> {
        if self.width != other.width
            || self.height != other.height
            || self.pixels.len() != other.pixels.len()
        {
            return Some((
                0,
                0,
                self.width.saturating_sub(1),
                self.height.saturating_sub(1),
            ));
        }

        let margin = if self.height > edge_margin_rows.saturating_mul(2) {
            edge_margin_rows
        } else {
            0
        };
        let mut min_x = u32::MAX;
        let mut min_y = u32::MAX;
        let mut max_x = 0u32;
        let mut max_y = 0u32;
        let mut any = false;
        for ty in margin..(self.height - margin) {
            let row = (ty * self.width) as usize;
            for tx in 0..self.width {
                let idx = row + tx as usize;
                if self.pixels[idx].abs_diff(other.pixels[idx]) >= pixel_delta_threshold {
                    any = true;
                    min_x = min_x.min(tx);
                    min_y = min_y.min(ty);
                    max_x = max_x.max(tx);
                    max_y = max_y.max(ty);
                }
            }
        }
        any.then_some((min_x, min_y, max_x, max_y))
    }
}

/// Maps screen-space pixel bounding boxes `(x, y, width, height)` onto padded thumbnail-space
/// [`ThumbRegion`] rectangles for text-region motion checking.
pub fn map_boxes_to_thumb_regions(
    boxes: &[(f32, f32, f32, f32)],
    screen_width: u32,
    screen_height: u32,
    thumb_width: u32,
    thumb_height: u32,
) -> Vec<ThumbRegion> {
    if screen_width == 0 || screen_height == 0 || thumb_width == 0 || thumb_height == 0 {
        return Vec::new();
    }

    let sx = (thumb_width as f32) / (screen_width as f32);
    let sy = (thumb_height as f32) / (screen_height as f32);
    let max_x = thumb_width.saturating_sub(1);
    let max_y = thumb_height.saturating_sub(1);

    boxes
        .iter()
        .filter_map(|&(x, y, w, h)| {
            if w <= 0.0 || h <= 0.0 {
                return None;
            }
            let x0 = ((x * sx).floor() as i32 - 1).clamp(0, max_x as i32) as u32;
            let y0 = ((y * sy).floor() as i32 - 1).clamp(0, max_y as i32) as u32;
            let x1 = (((x + w) * sx).ceil() as i32 + 1).clamp(0, max_x as i32) as u32;
            let y1 = (((y + h) * sy).ceil() as i32 + 1).clamp(0, max_y as i32) as u32;
            Some((x0, y0, x1, y1))
        })
        .collect()
}

/// Downscales an RGBA8 screen capture into a compact grayscale thumbnail (~160px wide) using fast
/// fixed-point luminance (`0.299 R + 0.587 G + 0.114 B`).
pub fn downsample_rgba_to_grayscale(
    rgba: &[u8],
    width: u32,
    height: u32,
    target_width: u32,
) -> Option<GrayscaleThumbnail> {
    if width == 0 || height == 0 || target_width == 0 {
        return None;
    }

    let expected_len = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    if rgba.len() != expected_len {
        return None;
    }

    let dst_w = target_width.min(width).max(1);
    let dst_h = (((u64::from(height) * u64::from(dst_w)) + (u64::from(width) / 2))
        / u64::from(width))
    .max(1) as u32;

    let mut pixels = Vec::with_capacity((dst_w as usize) * (dst_h as usize));
    let src_w_usize = width as usize;

    for dy in 0..dst_h {
        let sy = ((u64::from(dy) * u64::from(height) + u64::from(dst_h / 2)) / u64::from(dst_h))
            .min(u64::from(height - 1)) as usize;
        let row_offset = sy * src_w_usize;

        for dx in 0..dst_w {
            let sx = ((u64::from(dx) * u64::from(width) + u64::from(dst_w / 2)) / u64::from(dst_w))
                .min(u64::from(width - 1)) as usize;
            let idx = (row_offset + sx) * 4;
            let r = u32::from(rgba[idx]);
            let g = u32::from(rgba[idx + 1]);
            let b = u32::from(rgba[idx + 2]);
            let luma = ((77 * r + 150 * g + 29 * b) >> 8) as u8;
            pixels.push(luma);
        }
    }

    Some(GrayscaleThumbnail {
        width: dst_w,
        height: dst_h,
        pixels,
    })
}

/// Crops an RGBA8 sub-rectangle `(rx, ry, rw, rh)` from a full-screen RGBA8 buffer.
pub fn crop_rgba_region(
    rgba: &[u8],
    width: u32,
    height: u32,
    rx: u32,
    ry: u32,
    rw: u32,
    rh: u32,
) -> Option<Vec<u8>> {
    if width == 0 || height == 0 || rw == 0 || rh == 0 {
        return None;
    }
    let x_end = rx.checked_add(rw)?;
    let y_end = ry.checked_add(rh)?;
    if x_end > width || y_end > height {
        return None;
    }
    let expected_len = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    if rgba.len() != expected_len {
        return None;
    }

    let row_bytes = (rw as usize) * 4;
    let src_stride = (width as usize) * 4;
    let mut out = Vec::with_capacity(row_bytes * (rh as usize));

    for row in 0..(rh as usize) {
        let src_start = ((ry as usize) + row) * src_stride + (rx as usize) * 4;
        out.extend_from_slice(&rgba[src_start..src_start + row_bytes]);
    }

    Some(out)
}

/// Tunable debounce and anti-flicker sensitivity thresholds for Auto Manga Mode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AutoMangaConfig {
    /// Duration (in ms) the screen must remain still after moving before triggering OCR+Translate.
    pub settle_ms: u64,
    /// Minimum normalized mean luminance change (`0.0..=1.0`) required alongside `motion_changed_ratio`.
    pub motion_mean_threshold: f32,
    /// Minimum fraction of viewport pixels (`0.0..=1.0`) that must change to count as scrolling.
    pub motion_changed_ratio: f32,
    /// Large full-page change threshold (`0.0..=1.0`) that immediately hides the overlay in 1 tick.
    pub strong_changed_ratio: f32,
    /// Minimum change fraction inside translated text-block regions that proves dialogue moved.
    pub text_region_changed_ratio: f32,
    /// Per-pixel grayscale delta (`0..=255`) needed to count a thumbnail pixel as changed.
    pub pixel_delta_threshold: u8,
    /// Top & bottom thumbnail rows excluded from diffing (OS taskbar, browser tabs, NVIDIA HUD).
    pub edge_margin_rows: u32,
}

impl Default for AutoMangaConfig {
    fn default() -> Self {
        Self {
            settle_ms: 480,
            motion_mean_threshold: 0.015,
            motion_changed_ratio: 0.055,
            strong_changed_ratio: 0.14,
            text_region_changed_ratio: 0.08,
            pixel_delta_threshold: 22,
            edge_margin_rows: 4,
        }
    }
}

/// Decision emitted by [`AutoMangaWatch::on_frame`] on each poll tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MangaAction {
    /// No overlay transition needed on this tick.
    None,
    /// Screen genuinely scrolled / flipped page; immediately hide the stale translation overlay.
    HideOverlay,
    /// Screen settled for `>= settle_ms` on a new frame; run OCR + Translate + show overlay.
    TriggerScan,
}

/// Anti-flicker smart-debounce state machine for Auto Manga Mode.
///
/// Works seamlessly with screenshot-visible (`WDA_NONE`) overlays:
/// 1. Excludes top/bottom OS & HUD edge strips (`edge_margin_rows`) so taskbar clocks, browser
///    tabs, and NVIDIA FPS overlays never trigger false scrolls.
/// 2. Requires BOTH meaningful pixel coverage (`>= 5.5%`) AND luminance delta (`>= 1.5%`) with a
///    robust per-pixel threshold (`22`), eliminating cursor/tooltip/shimmer jitter.
/// 3. Automatically adopts the first post-show composited frame (page + `WDA_NONE` overlay) as
///    its steady-state baseline — verifying via uncovered pixels outside `translated_regions`
///    that the user didn't scroll while OCR/translation was in flight — so showing the overlay
///    NEVER triggers a self-hide loop.
/// 4. While the overlay is visible, measures motion across the **uncovered** viewport (outside
///    opaque `WDA_NONE` boxes) so scrolling hides immediately even when translation boxes cover
///    half the screen, while localized sidebar ads/notifications stay ignored.
/// 5. Guards against transient OS uniform dim veils (`Win+PrintScreen` flash / Snipping Tool veil)
///    by requiring a confirmation tick before hiding on a uniform screen darken.
#[derive(Debug, Clone)]
pub struct AutoMangaWatch {
    config: AutoMangaConfig,
    last_seen: Option<GrayscaleThumbnail>,
    last_translated: Option<GrayscaleThumbnail>,
    translated_regions: Vec<ThumbRegion>,
    stable_since_ms: u64,
    overlay_visible: bool,
    awaiting_post_show_baseline: bool,
    pending_hide_ticks: u8,
}

impl Default for AutoMangaWatch {
    fn default() -> Self {
        Self::new()
    }
}

impl AutoMangaWatch {
    pub fn new() -> Self {
        Self::with_config(AutoMangaConfig::default())
    }

    pub fn with_config(config: AutoMangaConfig) -> Self {
        Self {
            config,
            last_seen: None,
            last_translated: None,
            translated_regions: Vec::new(),
            stable_since_ms: 0,
            overlay_visible: false,
            awaiting_post_show_baseline: false,
            pending_hide_ticks: 0,
        }
    }

    /// Clears all state when Auto Manga Mode is turned OFF or paused.
    pub fn reset(&mut self) {
        self.last_seen = None;
        self.last_translated = None;
        self.translated_regions.clear();
        self.stable_since_ms = 0;
        self.overlay_visible = false;
        self.awaiting_post_show_baseline = false;
        self.pending_hide_ticks = 0;
    }

    /// Informs the watcher whether the most recent scan resulted in a visible overlay.
    ///
    /// Because TLPack overlays use `WDA_NONE` (100% screenshot-friendly), setting `visible = true`
    /// arms a one-shot post-show baseline sync so the first frame containing our newly painted
    /// overlay boxes is adopted smoothly instead of triggering a self-hide.
    pub fn mark_overlay_visible(&mut self, visible: bool) {
        self.overlay_visible = visible;
        self.awaiting_post_show_baseline = visible;
        self.pending_hide_ticks = 0;
        if !visible {
            self.translated_regions.clear();
        }
    }

    /// Records the thumbnail-space bounding boxes of currently displayed translated overlay boxes
    /// so post-show baseline verification and uncovered-viewport scroll detection stay exact.
    pub fn set_translated_regions(&mut self, regions: Vec<ThumbRegion>) {
        self.translated_regions = regions;
    }

    /// Cancels any pending multi-tick hide confirmation (e.g., when a screenshot tool becomes
    /// foreground right after dimming the screen).
    pub fn cancel_pending_hide(&mut self) {
        self.pending_hide_ticks = 0;
    }

    /// Forces an immediate hide + fresh re-scan cycle when the user switches foreground windows.
    pub fn on_foreground_changed(&mut self) -> MangaAction {
        let was_visible = self.overlay_visible;
        self.overlay_visible = false;
        self.awaiting_post_show_baseline = false;
        self.last_translated = None;
        self.last_seen = None;
        self.translated_regions.clear();
        self.pending_hide_ticks = 0;
        if was_visible {
            MangaAction::HideOverlay
        } else {
            MangaAction::None
        }
    }

    /// Processes a newly captured grayscale thumbnail at monotonic timestamp `now_ms`.
    pub fn on_frame(&mut self, frame: GrayscaleThumbnail, now_ms: u64) -> MangaAction {
        self.on_frame_detailed(frame, now_ms).0
    }

    /// Like [`Self::on_frame`], also returning viewport diff metrics and changed pixel bounds
    /// for diagnostics.
    pub fn on_frame_detailed(
        &mut self,
        frame: GrayscaleThumbnail,
        now_ms: u64,
    ) -> (
        MangaAction,
        Option<FrameDiffMetrics>,
        Option<ThumbRegion>,
    ) {
        let Some(prev) = &self.last_seen else {
            self.last_seen = Some(frame);
            self.stable_since_ms = now_ms;
            return (MangaAction::None, None, None);
        };

        // While an overlay is visible, anchor motion detection directly to the translated page
        // (`last_translated`) so small frame-to-frame shimmer or post-scan HUD drift cannot cause
        // an endless show -> hide -> rescan flicker loop.
        if self.overlay_visible {
            let reference = self.last_translated.as_ref().unwrap_or(prev);

            // First poll tick after showing a WDA_NONE overlay: `frame` now includes our newly
            // drawn dark overlay boxes! Check whether the *uncovered* background outside our boxes
            // scrolled while the scan was in flight; if not, adopt `frame` as the new steady-state
            // baseline (`last_translated`).
            if self.awaiting_post_show_baseline {
                self.awaiting_post_show_baseline = false;
                let outside = reference.diff_outside_regions(
                    &frame,
                    &self.translated_regions,
                    self.config.pixel_delta_threshold,
                    self.config.edge_margin_rows,
                );
                let (check_metrics, check_bbox) = match outside {
                    Some((om, ob)) => (om, ob),
                    None => (
                        reference.diff_viewport(
                            &frame,
                            self.config.pixel_delta_threshold,
                            self.config.edge_margin_rows,
                        ),
                        None,
                    ),
                };

                let uniform_dim = reference.is_uniform_darken(
                    &frame,
                    self.config.pixel_delta_threshold,
                    self.config.edge_margin_rows,
                );
                let scrolled_during_scan = !uniform_dim
                    && check_metrics.changed_pixel_ratio >= self.config.strong_changed_ratio
                    && check_metrics.mean_abs_diff >= self.config.motion_mean_threshold;

                if scrolled_during_scan {
                    self.last_seen = Some(frame);
                    self.stable_since_ms = now_ms;
                    self.overlay_visible = false;
                    self.last_translated = None;
                    self.translated_regions.clear();
                    self.pending_hide_ticks = 0;
                    return (MangaAction::HideOverlay, Some(check_metrics), check_bbox);
                }

                // Still on the same page: adopt the composited (page + WDA_NONE overlay) frame!
                self.last_translated = Some(frame.clone());
                self.last_seen = Some(frame);
                self.pending_hide_ticks = 0;
                return (MangaAction::None, Some(check_metrics), None);
            }

            let full_metrics = reference.diff_viewport(
                &frame,
                self.config.pixel_delta_threshold,
                self.config.edge_margin_rows,
            );
            let outside = reference.diff_outside_regions(
                &frame,
                &self.translated_regions,
                self.config.pixel_delta_threshold,
                self.config.edge_margin_rows,
            );
            let (effective_metrics, effective_bbox) = match outside {
                Some((om, ob)) => (om, ob),
                None => (
                    full_metrics,
                    reference.changed_bounds(
                        &frame,
                        self.config.pixel_delta_threshold,
                        self.config.edge_margin_rows,
                    ),
                ),
            };

            let uniform_dim = reference.is_uniform_darken(
                &frame,
                self.config.pixel_delta_threshold,
                self.config.edge_margin_rows,
            );

            let strong_page_turn = effective_metrics.changed_pixel_ratio
                >= self.config.strong_changed_ratio
                && effective_metrics.mean_abs_diff >= self.config.motion_mean_threshold;

            let moderate_motion = self.is_meaningful_viewport_change(effective_metrics);

            // Check spatial span of uncovered changes to distinguish broad page scrolling
            // (even in a narrow centered article column) from a small localized sidebar ad or
            // Windows screenshot toast notification.
            let viewport_h = frame
                .height
                .saturating_sub(self.config.edge_margin_rows.saturating_mul(2))
                .max(1) as f32;
            let viewport_w = frame.width.max(1) as f32;
            let broad_scroll_span = effective_bbox.is_some_and(|(x0, y0, x1, y1)| {
                let span_h = (y1.saturating_sub(y0) + 1) as f32 / viewport_h;
                let span_w = (x1.saturating_sub(x0) + 1) as f32 / viewport_w;
                span_h >= 0.40 || span_w >= 0.55
            });

            let text_blocks_moved = if !self.translated_regions.is_empty() {
                reference
                    .diff_in_regions(
                        &frame,
                        &self.translated_regions,
                        self.config.pixel_delta_threshold,
                    )
                    .is_some_and(|rm| {
                        (moderate_motion
                            && rm.changed_pixel_ratio >= self.config.text_region_changed_ratio)
                            || (rm.changed_pixel_ratio >= 0.18 && rm.mean_abs_diff >= 0.030)
                    })
            } else {
                false
            };

            let should_hide_now = if uniform_dim {
                // Guard against 1-frame OS screenshot dim flashes (e.g. Win+PrintScreen): require
                // a confirmation tick before hiding on a uniform screen darken.
                self.pending_hide_ticks = self.pending_hide_ticks.saturating_add(1);
                self.pending_hide_ticks >= 2
            } else if strong_page_turn || text_blocks_moved || (moderate_motion && broad_scroll_span)
            {
                true
            } else if moderate_motion && self.translated_regions.is_empty() {
                self.pending_hide_ticks = self.pending_hide_ticks.saturating_add(1);
                self.pending_hide_ticks >= 2
            } else {
                self.pending_hide_ticks = 0;
                false
            };

            if should_hide_now {
                let bbox = effective_bbox.or_else(|| {
                    reference.changed_bounds(
                        &frame,
                        self.config.pixel_delta_threshold,
                        self.config.edge_margin_rows,
                    )
                });
                self.last_seen = Some(frame);
                self.stable_since_ms = now_ms;
                self.overlay_visible = false;
                self.awaiting_post_show_baseline = false;
                self.last_translated = None;
                self.translated_regions.clear();
                self.pending_hide_ticks = 0;
                return (MangaAction::HideOverlay, Some(effective_metrics), bbox);
            }

            // Still on the same page: keep overlay rock-solid and sync `last_seen`.
            self.last_seen = Some(frame);
            return (MangaAction::None, Some(effective_metrics), None);
        }

        // Overlay is currently hidden: wait for the viewport to stop scrolling, then scan once.
        let metrics = prev.diff_viewport(
            &frame,
            self.config.pixel_delta_threshold,
            self.config.edge_margin_rows,
        );

        if self.is_meaningful_viewport_change(metrics) {
            let bbox = prev.changed_bounds(
                &frame,
                self.config.pixel_delta_threshold,
                self.config.edge_margin_rows,
            );
            self.last_seen = Some(frame);
            self.stable_since_ms = now_ms;
            return (MangaAction::None, Some(metrics), bbox);
        }

        // Frame is stationary relative to `last_seen`.
        if now_ms.saturating_sub(self.stable_since_ms) < self.config.settle_ms {
            return (MangaAction::None, Some(metrics), None);
        }

        let differs_from_translated = match &self.last_translated {
            None => true,
            Some(prev_tr) => {
                let tr_metrics = prev_tr.diff_viewport(
                    &frame,
                    self.config.pixel_delta_threshold,
                    self.config.edge_margin_rows,
                );
                self.is_meaningful_viewport_change(tr_metrics)
            }
        };

        if differs_from_translated {
            self.last_seen = Some(frame.clone());
            self.last_translated = Some(frame);
            self.pending_hide_ticks = 0;
            (MangaAction::TriggerScan, Some(metrics), None)
        } else {
            (MangaAction::None, Some(metrics), None)
        }
    }

    fn is_meaningful_viewport_change(&self, m: FrameDiffMetrics) -> bool {
        (m.changed_pixel_ratio >= self.config.motion_changed_ratio
            && m.mean_abs_diff >= self.config.motion_mean_threshold)
            || m.changed_pixel_ratio >= self.config.strong_changed_ratio
            || m.mean_abs_diff >= (self.config.motion_mean_threshold * 2.5)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid_rgba(w: u32, h: u32, r: u8, g: u8, b: u8) -> Vec<u8> {
        let mut buf = Vec::with_capacity((w * h * 4) as usize);
        for _ in 0..(w * h) {
            buf.extend_from_slice(&[r, g, b, 255]);
        }
        buf
    }

    fn synthetic_thumb(w: u32, h: u32, base: u8) -> GrayscaleThumbnail {
        GrayscaleThumbnail {
            width: w,
            height: h,
            pixels: vec![base; (w * h) as usize],
        }
    }

    fn fill_thumb_rect(thumb: &mut GrayscaleThumbnail, x0: u32, y0: u32, x1: u32, y1: u32, val: u8) {
        for y in y0..=y1.min(thumb.height - 1) {
            for x in x0..=x1.min(thumb.width - 1) {
                thumb.pixels[(y * thumb.width + x) as usize] = val;
            }
        }
    }

    #[test]
    fn downsamples_rgba_to_expected_grayscale_dimensions_and_luma() {
        let rgba = solid_rgba(1920, 1080, 200, 100, 50);
        let thumb = downsample_rgba_to_grayscale(&rgba, 1920, 1080, DEFAULT_THUMB_WIDTH)
            .expect("downsample should succeed");

        assert_eq!(thumb.width, 160);
        assert_eq!(thumb.height, 90);
        assert_eq!(thumb.pixels.len(), 160 * 90);

        let expected = ((77 * 200 + 150 * 100 + 29 * 50) >> 8) as u8;
        assert!(thumb.pixels.iter().all(|&p| p == expected));
    }

    #[test]
    fn diff_ignores_tiny_cursor_noise_and_top_bottom_hud_bars() {
        let cfg = AutoMangaConfig::default();
        let frame_a = synthetic_thumb(160, 90, 240);

        // Simulate NVIDIA FPS overlay on top 4 rows + Windows taskbar clock on bottom 4 rows.
        let mut frame_hud = frame_a.clone();
        fill_thumb_rect(&mut frame_hud, 0, 0, 159, 3, 20);
        fill_thumb_rect(&mut frame_hud, 0, 86, 159, 89, 20);
        let hud_diff = frame_a.diff_viewport(&frame_hud, cfg.pixel_delta_threshold, cfg.edge_margin_rows);
        assert_eq!(hud_diff.mean_abs_diff, 0.0);
        assert_eq!(hud_diff.changed_pixel_ratio, 0.0);

        // Simulate scrolling a manga panel changing ~20% of the viewport.
        let mut frame_scrolled = frame_a.clone();
        fill_thumb_rect(&mut frame_scrolled, 10, 15, 140, 45, 30);
        let scroll_diff = frame_a.diff_viewport(&frame_scrolled, cfg.pixel_delta_threshold, cfg.edge_margin_rows);
        assert!(scroll_diff.mean_abs_diff >= cfg.motion_mean_threshold);
        assert!(scroll_diff.changed_pixel_ratio >= cfg.motion_changed_ratio);
    }

    #[test]
    fn auto_manga_debounce_hides_on_scroll_and_triggers_after_settle() {
        let mut watch = AutoMangaWatch::new();
        let page1 = synthetic_thumb(160, 90, 245);
        let page2_mid = synthetic_thumb(160, 90, 140);
        let page2_final = synthetic_thumb(160, 90, 60);

        // Initial page appears and settles for >= 480 ms -> triggers first scan.
        assert_eq!(watch.on_frame(page1.clone(), 0), MangaAction::None);
        assert_eq!(watch.on_frame(page1.clone(), 250), MangaAction::None);
        assert_eq!(watch.on_frame(page1.clone(), 500), MangaAction::TriggerScan);
        watch.mark_overlay_visible(true);

        // Staying still on page 1 does NOT re-trigger scan.
        assert_eq!(watch.on_frame(page1.clone(), 750), MangaAction::None);
        assert_eq!(watch.on_frame(page1.clone(), 1250), MangaAction::None);

        // User starts scrolling -> immediately hides old overlay!
        assert_eq!(
            watch.on_frame(page2_mid.clone(), 1500),
            MangaAction::HideOverlay
        );
        // Still scrolling -> remains hidden, no scan yet.
        assert_eq!(watch.on_frame(page2_final.clone(), 1750), MangaAction::None);
        // Stopped scrolling for only 250 ms (< 480 ms) -> wait.
        assert_eq!(watch.on_frame(page2_final.clone(), 2000), MangaAction::None);
        // Stopped scrolling for 500 ms (>= 480 ms) -> triggers scan for page 2!
        assert_eq!(
            watch.on_frame(page2_final.clone(), 2250),
            MangaAction::TriggerScan
        );
        watch.mark_overlay_visible(true);

        // Stationary on page 2 -> no duplicate scans.
        assert_eq!(watch.on_frame(page2_final, 2750), MangaAction::None);
    }

    #[test]
    fn auto_manga_ignores_localized_ad_or_video_outside_translated_text_blocks() {
        let mut watch = AutoMangaWatch::new();
        let page = synthetic_thumb(160, 90, 230);

        assert_eq!(watch.on_frame(page.clone(), 0), MangaAction::None);
        assert_eq!(watch.on_frame(page.clone(), 500), MangaAction::TriggerScan);
        watch.mark_overlay_visible(true);
        // Translated manga speech bubbles are on the left side (x=10..55, y=15..65).
        watch.set_translated_regions(vec![(10, 15, 55, 35), (10, 45, 55, 65)]);

        // First post-show tick includes our newly painted dark WDA_NONE overlay boxes!
        // Must adopt cleanly as steady-state baseline with ZERO self-hide.
        let mut page_with_overlay = page.clone();
        fill_thumb_rect(&mut page_with_overlay, 10, 15, 55, 35, 22);
        fill_thumb_rect(&mut page_with_overlay, 10, 45, 55, 65, 22);
        assert_eq!(
            watch.on_frame(page_with_overlay.clone(), 750),
            MangaAction::None
        );

        // An embedded video/animated ad plays on the right side (~9% of viewport, localized box,
        // NOT touching any translated speech bubble) -> MUST NOT hide or flicker the overlay!
        let mut ad_frame = page_with_overlay.clone();
        fill_thumb_rect(&mut ad_frame, 100, 35, 150, 58, 40);
        assert_eq!(watch.on_frame(ad_frame.clone(), 1000), MangaAction::None);
        assert_eq!(
            watch.on_frame(page_with_overlay.clone(), 1250),
            MangaAction::None
        );
        assert_eq!(watch.on_frame(ad_frame, 1500), MangaAction::None);

        // The moment the manga speech bubbles or broad page scroll -> hide IMMEDIATELY!
        let mut scrolled_page = page_with_overlay.clone();
        fill_thumb_rect(&mut scrolled_page, 65, 10, 150, 75, 50);
        assert_eq!(
            watch.on_frame(scrolled_page, 1750),
            MangaAction::HideOverlay
        );
    }

    #[test]
    fn auto_manga_detects_small_dialogue_box_change_on_static_scene() {
        let mut watch = AutoMangaWatch::new();
        let scene = synthetic_thumb(160, 90, 220);

        assert_eq!(watch.on_frame(scene.clone(), 0), MangaAction::None);
        assert_eq!(watch.on_frame(scene.clone(), 500), MangaAction::TriggerScan);
        watch.mark_overlay_visible(true);
        // Small visual-novel / manga speech bubble (~2% of screen area).
        watch.set_translated_regions(vec![(50, 68, 110, 74)]);

        // Post-show steady-state frame adopted cleanly.
        assert_eq!(watch.on_frame(scene.clone(), 750), MangaAction::None);

        // Dialogue region changes substantially while rest of screen stays static.
        let mut next_line = scene.clone();
        fill_thumb_rect(&mut next_line, 52, 69, 108, 73, 40);
        assert_eq!(watch.on_frame(next_line, 1000), MangaAction::HideOverlay);
    }

    #[test]
    fn auto_manga_wda_none_detects_article_scroll_even_when_half_screen_is_covered() {
        let mut watch = AutoMangaWatch::new();
        let page = synthetic_thumb(160, 90, 240);

        assert_eq!(watch.on_frame(page.clone(), 0), MangaAction::None);
        assert_eq!(watch.on_frame(page.clone(), 500), MangaAction::TriggerScan);
        watch.mark_overlay_visible(true);
        // Large opaque WDA_NONE overlay boxes covering ~50% of the article viewport.
        watch.set_translated_regions(vec![(20, 10, 140, 35), (20, 48, 140, 72)]);

        // Post-show capture contains those dark opaque boxes -> adopted with zero flicker.
        let mut with_overlay = page.clone();
        fill_thumb_rect(&mut with_overlay, 20, 10, 140, 35, 18);
        fill_thumb_rect(&mut with_overlay, 20, 48, 140, 72, 18);
        assert_eq!(watch.on_frame(with_overlay.clone(), 750), MangaAction::None);
        assert_eq!(
            watch.on_frame(with_overlay.clone(), 1000),
            MangaAction::None
        );

        // User scrolls the article: the opaque WDA_NONE boxes themselves stay stationary in xcap,
        // while the uncovered gaps/margins/headers change (~18% of uncovered pixels) -> HideOverlay!
        let mut scrolled = with_overlay.clone();
        fill_thumb_rect(&mut scrolled, 20, 38, 140, 45, 40);
        fill_thumb_rect(&mut scrolled, 20, 75, 140, 82, 40);
        assert_eq!(watch.on_frame(scrolled, 1250), MangaAction::HideOverlay);
    }

    #[test]
    fn auto_manga_hides_stale_overlay_if_user_scrolled_while_scan_was_in_flight() {
        let mut watch = AutoMangaWatch::new();
        let page1 = synthetic_thumb(160, 90, 240);

        assert_eq!(watch.on_frame(page1.clone(), 0), MangaAction::None);
        assert_eq!(watch.on_frame(page1.clone(), 500), MangaAction::TriggerScan);
        watch.mark_overlay_visible(true);
        watch.set_translated_regions(vec![(10, 10, 60, 30)]);

        // User scrolled to a completely different page BEFORE the overlay even finished rendering.
        let mut page2_with_old_overlay = synthetic_thumb(160, 90, 45);
        fill_thumb_rect(&mut page2_with_old_overlay, 10, 10, 60, 30, 18);
        assert_eq!(
            watch.on_frame(page2_with_old_overlay, 900),
            MangaAction::HideOverlay
        );
    }

    #[test]
    fn auto_manga_resists_transient_win_printscreen_uniform_dim_flash() {
        let mut watch = AutoMangaWatch::new();
        // Realistic high-contrast page (white paper + dark manga panel/text).
        let mut page = synthetic_thumb(160, 90, 235);
        fill_thumb_rect(&mut page, 15, 12, 145, 36, 30);
        fill_thumb_rect(&mut page, 20, 46, 130, 66, 95);

        assert_eq!(watch.on_frame(page.clone(), 0), MangaAction::None);
        assert_eq!(watch.on_frame(page.clone(), 500), MangaAction::TriggerScan);
        watch.mark_overlay_visible(true);
        watch.set_translated_regions(vec![(20, 46, 130, 66)]);

        let mut with_overlay = page.clone();
        fill_thumb_rect(&mut with_overlay, 20, 46, 130, 66, 20);
        assert_eq!(watch.on_frame(with_overlay.clone(), 750), MangaAction::None);

        // Simulate Win+PrintScreen 150ms 50%-black screen dim flash on a single poll tick.
        let mut dimmed = with_overlay.clone();
        for px in &mut dimmed.pixels {
            *px = (*px as u16 / 2) as u8;
        }
        assert!(with_overlay.is_uniform_darken(&dimmed, 22, 4));
        assert_eq!(watch.on_frame(dimmed, 1000), MangaAction::None);

        // Next tick flash has ended -> overlay stays 100% solid without blinking!
        assert_eq!(watch.on_frame(with_overlay, 1250), MangaAction::None);
    }

    #[test]
    fn auto_manga_does_not_rescan_stationary_page_even_when_empty() {
        let mut watch = AutoMangaWatch::new();
        let empty_page = synthetic_thumb(160, 90, 250);

        assert_eq!(watch.on_frame(empty_page.clone(), 0), MangaAction::None);
        assert_eq!(
            watch.on_frame(empty_page.clone(), 500),
            MangaAction::TriggerScan
        );
        // Page had 0 text blocks so overlay stayed hidden.
        watch.mark_overlay_visible(false);

        // Must NOT re-scan repeatedly while user stays on the empty page.
        assert_eq!(watch.on_frame(empty_page.clone(), 750), MangaAction::None);
        assert_eq!(watch.on_frame(empty_page, 1500), MangaAction::None);
    }

    #[test]
    fn crops_rgba_region_accurately() {
        // 4x4 grid where each pixel stores [x, y, 100, 255].
        let mut rgba = Vec::new();
        for y in 0u8..4 {
            for x in 0u8..4 {
                rgba.extend_from_slice(&[x, y, 100, 255]);
            }
        }

        let cropped = crop_rgba_region(&rgba, 4, 4, 1, 2, 2, 2).expect("crop should succeed");
        assert_eq!(cropped.len(), 2 * 2 * 4);
        assert_eq!(&cropped[0..4], &[1, 2, 100, 255]);
        assert_eq!(&cropped[4..8], &[2, 2, 100, 255]);
        assert_eq!(&cropped[8..12], &[1, 3, 100, 255]);
        assert_eq!(&cropped[12..16], &[2, 3, 100, 255]);

        // Out-of-bounds crop fails safely.
        assert!(crop_rgba_region(&rgba, 4, 4, 3, 3, 2, 2).is_none());
    }
}
