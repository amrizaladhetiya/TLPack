use std::path::PathBuf;

use cosmic_text::{
    Align, Attrs, Buffer, Family, FontSystem, Metrics, Shaping, SwashCache, SwashContent, Weight,
    Wrap, fontdb,
};
use tiny_skia::{Color, FillRule, Paint, Path, PathBuilder, Pixmap, Stroke, Transform};
use tlpack_core::{TextBlock, is_cjk_letter};

use crate::capture::MonitorGeometry;

/// Visual accent tone for brief top-corner HUD status toasts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastTone {
    Info,
    Warning,
    Error,
}

/// CPU-rendered overlay frame in premultiplied BGRA8 format ready for `UpdateLayeredWindow`.
pub struct RenderedOverlay {
    pub geometry: MonitorGeometry,
    pub width: u32,
    pub height: u32,
    pub bgra_premul: Vec<u8>,
    pub block_count: usize,
    /// Exact monitor-local `(x, y, w, h)` pixel boxes painted onto the overlay canvas.
    pub rendered_boxes: Vec<(f32, f32, f32, f32)>,
}

/// Pure-Rust CPU renderer combining `tiny-skia` (rounded dark backdrops) and `cosmic-text`
/// (crisp anti-aliased word-wrapped white typography with auto-fit font sizing).
pub struct OverlayRenderer {
    font_system: FontSystem,
    swash_cache: SwashCache,
}

impl OverlayRenderer {
    /// Initializes a lightweight `FontSystem` loading targeted Windows UI and CJK fonts via
    /// memory-mapped `fontdb::Source::File` (avoiding expensive scans of all system fonts).
    pub fn new() -> Self {
        let mut db = fontdb::Database::new();
        let loaded = load_windows_preferred_fonts(&mut db);

        if loaded == 0 {
            db.load_system_fonts();
        }

        // Prefer Segoe UI for crisp Latin legibility while PlatformFallback resolves CJK glyphs.
        db.set_sans_serif_family("Segoe UI");

        let locale = sys_locale_or_default();
        let font_system = FontSystem::new_with_locale_and_db(locale, db);
        let swash_cache = SwashCache::new();

        Self {
            font_system,
            swash_cache,
        }
    }

    /// Frees cached rasterized glyph bitmaps when the overlay is hidden to keep idle RAM minimal.
    pub fn clear_caches(&mut self) {
        self.swash_cache.image_cache.clear();
        self.swash_cache.image_cache.shrink_to_fit();
        self.swash_cache.outline_command_cache.clear();
        self.swash_cache.outline_command_cache.shrink_to_fit();
    }

    /// Renders a compact click-through status badge near the top of the active monitor.
    ///
    /// Uses only a small pill-sized surface (~40–100 KB) rather than a full-screen buffer so
    /// status feedback ("Scanning...", "Tidak ada teks terdeteksi", errors) renders in < 1 ms.
    pub fn render_status_toast(
        &mut self,
        message: &str,
        tone: ToastTone,
        monitor: MonitorGeometry,
    ) -> Result<RenderedOverlay, String> {
        let dpi = monitor.scale_factor.clamp(0.75, 4.0);
        let font_size = (15.0 * dpi).round();
        let line_height = (font_size * 1.3).round();
        let pad_x = (16.0 * dpi).round();
        let pad_y = (10.0 * dpi).round();
        let max_text_w = ((monitor.width as f32 * 0.6).max(260.0 * dpi)).min(640.0 * dpi);

        let attrs = Attrs::new()
            .family(Family::SansSerif)
            .weight(Weight::SEMIBOLD);

        let mut buffer = Buffer::new_empty(Metrics::new(font_size, line_height));
        buffer.set_wrap(Wrap::WordOrGlyph);
        buffer.set_size(Some(max_text_w), None);
        buffer.set_text(message, &attrs, Shaping::Advanced, Some(Align::Center));

        let (text_w, text_h) = measure_buffer(&mut buffer, &mut self.font_system);
        let pill_w = ((text_w.ceil() + pad_x * 2.0) as u32)
            .max((170.0 * dpi).round() as u32)
            .min(monitor.width.max(200));
        let pill_h = ((text_h.ceil() + pad_y * 2.0) as u32)
            .max((38.0 * dpi).round() as u32)
            .min(monitor.height.max(40));

        // Re-center text against the final inner width of the pill.
        let inner_w = (pill_w as f32 - pad_x * 2.0).max(32.0);
        buffer.set_size(Some(inner_w), None);
        let (_, final_h) = measure_buffer(&mut buffer, &mut self.font_system);

        let mut pixmap = Pixmap::new(pill_w, pill_h)
            .ok_or_else(|| format!("failed to allocate {pill_w}x{pill_h} toast pixmap"))?;

        let (fill_color, border_color) = match tone {
            ToastTone::Info => (
                Color::from_rgba8(14, 20, 30, 228),
                Color::from_rgba8(56, 189, 248, 220),
            ),
            ToastTone::Warning => (
                Color::from_rgba8(24, 20, 14, 228),
                Color::from_rgba8(251, 191, 36, 220),
            ),
            ToastTone::Error => (
                Color::from_rgba8(34, 14, 18, 234),
                Color::from_rgba8(248, 113, 113, 230),
            ),
        };

        let inset = (1.5 * dpi).max(1.0);
        let radius = (10.0 * dpi)
            .min((pill_w as f32 - inset * 2.0) * 0.45)
            .min((pill_h as f32 - inset * 2.0) * 0.45);
        draw_styled_rounded_rect(
            &mut pixmap,
            inset,
            inset,
            (pill_w as f32 - inset * 2.0).max(1.0),
            (pill_h as f32 - inset * 2.0).max(1.0),
            radius,
            fill_color,
            border_color,
            (1.5 * dpi).clamp(1.25, 2.5),
        );

        let origin_x = pad_x;
        let origin_y = ((pill_h as f32 - final_h) * 0.5).max(pad_y * 0.5);
        self.rasterize_buffer_onto_pixmap(&mut pixmap, &buffer, origin_x, origin_y);

        let mut bgra_premul = pixmap.take();
        for px in bgra_premul.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
        }

        let top_margin = (22.0 * dpi).round() as i32;
        let dst_x = monitor.x + ((monitor.width as i32 - pill_w as i32) / 2).max(0);
        let dst_y = monitor.y + top_margin;

        Ok(RenderedOverlay {
            geometry: MonitorGeometry {
                x: dst_x,
                y: dst_y,
                width: pill_w,
                height: pill_h,
                scale_factor: monitor.scale_factor,
            },
            width: pill_w,
            height: pill_h,
            bgra_premul,
            block_count: 0,
            rendered_boxes: Vec::new(),
        })
    }

    /// Renders all [`TextBlock`]s onto a transparent full-monitor canvas and converts the result
    /// in-place to premultiplied BGRA8 for Win32 `UpdateLayeredWindow`.
    pub fn render_blocks(
        &mut self,
        blocks: &[TextBlock],
        geometry: MonitorGeometry,
        capture_width: u32,
        capture_height: u32,
    ) -> Result<RenderedOverlay, String> {
        let canvas_w = if geometry.width > 0 {
            geometry.width
        } else {
            capture_width
        };
        let canvas_h = if geometry.height > 0 {
            geometry.height
        } else {
            capture_height
        };

        if canvas_w == 0 || canvas_h == 0 || capture_width == 0 || capture_height == 0 {
            return Err("cannot render overlay with zero canvas or capture dimensions".to_string());
        }

        let mut pixmap = Pixmap::new(canvas_w, canvas_h)
            .ok_or_else(|| format!("failed to allocate {canvas_w}x{canvas_h} overlay pixmap"))?;

        let scale_x = canvas_w as f32 / capture_width as f32;
        let scale_y = canvas_h as f32 / capture_height as f32;
        let dpi = geometry.scale_factor.clamp(0.75, 4.0);
        let canvas_wf = canvas_w as f32;
        let canvas_hf = canvas_h as f32;

        // Pass 1: Compute auto-fitted layouts (with proportional width expansion for narrow/CJK boxes).
        let mut layouts: Vec<PreparedBlockLayout> = Vec::with_capacity(blocks.len());
        for block in blocks {
            if block.text.trim().is_empty() {
                continue;
            }
            layouts.push(self.prepare_block_layout(
                block, canvas_wf, canvas_hf, scale_x, scale_y, dpi,
            ));
        }

        // Pass 2: Sort top-to-bottom and resolve minor vertical overlaps with a strict maximum
        // shift cap (~7 px) so a shifted box NEVER causes a domino cascade over unrelated lines.
        layouts.sort_by(|a, b| {
            a.rect
                .y
                .total_cmp(&b.rect.y)
                .then_with(|| a.rect.x.total_cmp(&b.rect.x))
        });
        let mut rects: Vec<LayoutRect> = layouts.iter().map(|l| l.rect).collect();
        let min_gap = (4.0 * dpi).round();
        let max_shift = (7.0 * dpi).round();
        resolve_vertical_collisions(&mut rects, canvas_hf, min_gap, max_shift);
        for (layout, resolved) in layouts.iter_mut().zip(rects) {
            layout.rect = resolved;
        }

        // Pass 3: Draw high-opacity backdrops (~93.3%) and crisp white typography.
        let mut rendered_boxes = Vec::with_capacity(layouts.len());
        for layout in &layouts {
            rendered_boxes.push((layout.rect.x, layout.rect.y, layout.rect.w, layout.rect.h));
            self.paint_prepared_block(&mut pixmap, layout, dpi);
        }

        // Convert premultiplied RGBA8 (tiny-skia) -> premultiplied BGRA8 (Win32 DIB) in-place.
        let mut bgra_premul = pixmap.take();
        for px in bgra_premul.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
        }

        Ok(RenderedOverlay {
            geometry: MonitorGeometry {
                width: canvas_w,
                height: canvas_h,
                ..geometry
            },
            width: canvas_w,
            height: canvas_h,
            bgra_premul,
            block_count: layouts.len(),
            rendered_boxes,
        })
    }

    fn prepare_block_layout(
        &mut self,
        block: &TextBlock,
        canvas_w: f32,
        canvas_h: f32,
        scale_x: f32,
        scale_y: f32,
        dpi: f32,
    ) -> PreparedBlockLayout {
        let bx = block.bounds.x * scale_x;
        let by = block.bounds.y * scale_y;
        let bw = block.bounds.width * scale_x;
        let bh = block.bounds.height * scale_y;

        let pad_x = (7.0 * dpi).round();
        let pad_y = (4.0 * dpi).round();

        let orig_left = bx.clamp(0.0, canvas_w);
        let orig_top = by.clamp(0.0, canvas_h);
        let orig_right = (bx + bw).clamp(0.0, canvas_w);
        let orig_bottom = (by + bh).clamp(0.0, canvas_h);
        let orig_w = (orig_right - orig_left).max(0.0);
        let orig_h = (orig_bottom - orig_top).max(0.0);

        let min_box_w = (44.0 * dpi).max(orig_w).min(canvas_w);
        let min_box_h = (22.0 * dpi).max(orig_h).min(canvas_h);

        let mut box_w = (bw + pad_x * 2.0).max(min_box_w).min(canvas_w);
        let mut box_h = (bh + pad_y * 2.0).max(min_box_h).min(canvas_h);
        let mut box_x = (bx - pad_x).clamp(0.0, (canvas_w - box_w).max(0.0));
        let mut box_y = (by - pad_y).clamp(0.0, (canvas_h - box_h).max(0.0));

        // Guarantee 100% coverage of the original OCR bounding box even near screen edges.
        ensure_covers_original(
            &mut box_x,
            &mut box_y,
            &mut box_w,
            &mut box_h,
            orig_left,
            orig_top,
            orig_right,
            orig_bottom,
            canvas_w,
            canvas_h,
        );

        let mut inner_w = (box_w - pad_x * 2.0).max(16.0);
        let inner_h = (box_h - pad_y * 2.0).max(12.0);

        // Detect whether this block originated from compact CJK/Hanzi glyphs.
        let from_cjk = block
            .lines
            .iter()
            .any(|l| l.text.chars().any(is_cjk_letter));

        let avg_ocr_line_h = if block.lines.is_empty() {
            bh
        } else {
            let sum: f32 = block.lines.iter().map(|l| l.bounds.height * scale_y).sum();
            sum / block.lines.len() as f32
        };

        // Prefer shrinking font gently to fit inside the original paragraph bounds rather than
        // aggressively inflating box height and colliding with neighboring lines.
        let min_font = (9.5 * dpi).max(9.0);
        let max_font = (avg_ocr_line_h * 0.90)
            .clamp(min_font, 46.0 * dpi)
            .min(inner_h.max(min_font));
        let comfortable_font = (max_font * 0.74).clamp((10.5 * dpi).min(max_font), max_font);

        // Center short bubbles/buttons; left-align wide multi-line paragraphs.
        let align = if block.lines.len() >= 2 && bw > bh * 2.2 {
            Align::Left
        } else {
            Align::Center
        };

        let attrs = Attrs::new()
            .family(Family::SansSerif)
            .weight(Weight::MEDIUM);

        let (mut buffer, mut laid_out_w, mut laid_out_h, chosen_font) = self.fit_text_buffer(
            &block.text,
            &attrs,
            align,
            inner_w,
            inner_h,
            min_font,
            max_font,
        );

        // Gently widen narrow single-line / compact CJK boxes (or overflowing boxes) using
        // conservative horizontal headroom before allowing vertical growth so boxes stay
        // anchored cleanly to their original line without encroaching on rows below.
        let is_compact_single_line = block.lines.len() <= 1 && bw < 220.0 * dpi;
        let max_expanded_w = if from_cjk && is_compact_single_line {
            (bw * 2.2)
                .max(180.0 * dpi)
                .min(canvas_w * 0.45)
                .min((canvas_w - 8.0 * dpi).max(box_w))
        } else if from_cjk {
            (bw * 1.45)
                .max(240.0 * dpi)
                .min(canvas_w * 0.56)
                .min((canvas_w - 8.0 * dpi).max(box_w))
        } else {
            (bw * 1.50)
                .max(120.0 * dpi)
                .min(canvas_w * 0.46)
                .min((canvas_w - 8.0 * dpi).max(box_w))
        };

        if (laid_out_h > inner_h + 0.5
            || (is_compact_single_line && chosen_font < comfortable_font - 0.5))
            && max_expanded_w > box_w + 4.0
        {
            let probe_inner_w = (max_expanded_w - pad_x * 2.0).max(inner_w);
            let (probe_w, _) = self.measure_text_at_font(
                &block.text,
                &attrs,
                align,
                probe_inner_w,
                comfortable_font,
            );
            let target_box_w = (probe_w.ceil() + pad_x * 2.0 + 2.0 * dpi)
                .max(box_w)
                .min(max_expanded_w);

            if target_box_w > box_w + 2.0 {
                let orig_center_x = (orig_left + orig_right) * 0.5;
                box_w = target_box_w;
                box_x = (orig_center_x - box_w * 0.5).clamp(0.0, (canvas_w - box_w).max(0.0));
                ensure_covers_original(
                    &mut box_x,
                    &mut box_y,
                    &mut box_w,
                    &mut box_h,
                    orig_left,
                    orig_top,
                    orig_right,
                    orig_bottom,
                    canvas_w,
                    canvas_h,
                );
                inner_w = (box_w - pad_x * 2.0).max(16.0);
                let (exp_buf, exp_w, exp_h, _) = self.fit_text_buffer(
                    &block.text,
                    &attrs,
                    align,
                    inner_w,
                    inner_h,
                    min_font,
                    max_font,
                );
                buffer = exp_buf;
                laid_out_w = exp_w;
                laid_out_h = exp_h;
            }
        }

        // Only expand vertically when text genuinely overflows at `min_font`, keeping the box top
        // closely anchored to `orig_top` so it stays aligned with its original text line.
        if laid_out_h > inner_h {
            let needed_h = (laid_out_h + pad_y * 2.0).min(canvas_h);
            if needed_h > box_h {
                box_h = needed_h;
                box_y = box_y.clamp(0.0, (canvas_h - box_h).max(0.0));
            }
        }
        if laid_out_w > inner_w {
            let needed_w = (laid_out_w + pad_x * 2.0).min(canvas_w);
            if needed_w > box_w {
                let extra = needed_w - box_w;
                box_w = needed_w;
                box_x = (box_x - extra * 0.5).clamp(0.0, (canvas_w - box_w).max(0.0));
            }
        }

        ensure_covers_original(
            &mut box_x,
            &mut box_y,
            &mut box_w,
            &mut box_h,
            orig_left,
            orig_top,
            orig_right,
            orig_bottom,
            canvas_w,
            canvas_h,
        );

        PreparedBlockLayout {
            rect: LayoutRect {
                x: box_x,
                y: box_y,
                w: box_w,
                h: box_h,
                orig_y: box_y,
            },
            pad_x,
            pad_y,
            inner_w,
            laid_out_w,
            laid_out_h,
            buffer,
        }
    }

    fn paint_prepared_block(
        &mut self,
        pixmap: &mut Pixmap,
        layout: &PreparedBlockLayout,
        dpi: f32,
    ) {
        let r = layout.rect;
        let radius = (6.0 * dpi).min(r.w * 0.22).min(r.h * 0.22);
        draw_styled_rounded_rect(
            pixmap,
            r.x,
            r.y,
            r.w,
            r.h,
            radius,
            Color::from_rgba8(10, 12, 16, 238),
            Color::from_rgba8(255, 255, 255, 56),
            (1.0 * dpi).clamp(1.0, 2.0),
        );

        let text_origin_x = if layout.laid_out_w > layout.inner_w {
            r.x + layout.pad_x
        } else {
            r.x + ((r.w - layout.inner_w) * 0.5).max(layout.pad_x)
        };
        let text_origin_y = r.y + ((r.h - layout.laid_out_h) * 0.5).max(layout.pad_y);

        self.rasterize_buffer_onto_pixmap(pixmap, &layout.buffer, text_origin_x, text_origin_y);
    }

    fn measure_text_at_font(
        &mut self,
        text: &str,
        attrs: &Attrs<'_>,
        align: Align,
        max_w: f32,
        font_size: f32,
    ) -> (f32, f32) {
        const LINE_HEIGHT_RATIO: f32 = 1.22;
        let mut buffer = Buffer::new_empty(Metrics::relative(font_size, LINE_HEIGHT_RATIO));
        buffer.set_wrap(Wrap::WordOrGlyph);
        buffer.set_size(Some(max_w), None);
        buffer.set_text(text, attrs, Shaping::Advanced, Some(align));
        measure_buffer(&mut buffer, &mut self.font_system)
    }

    #[allow(clippy::too_many_arguments)]
    fn fit_text_buffer(
        &mut self,
        text: &str,
        attrs: &Attrs<'_>,
        align: Align,
        max_w: f32,
        max_h: f32,
        min_font: f32,
        max_font: f32,
    ) -> (Buffer, f32, f32, f32) {
        const LINE_HEIGHT_RATIO: f32 = 1.22;

        let mut buffer = Buffer::new_empty(Metrics::relative(max_font, LINE_HEIGHT_RATIO));
        buffer.set_wrap(Wrap::WordOrGlyph);
        buffer.set_size(Some(max_w), None);
        buffer.set_text(text, attrs, Shaping::Advanced, Some(align));

        let (w_max, h_max) = measure_buffer(&mut buffer, &mut self.font_system);
        if h_max <= max_h + 0.5 && w_max <= max_w + 1.0 {
            return (buffer, w_max, h_max, max_font);
        }

        // Binary search for the largest font size that fits cleanly inside `(max_w, max_h)`.
        let mut lo = min_font;
        let mut hi = max_font;
        let mut best_size = min_font;

        for _ in 0..6 {
            let mid = (lo + hi) * 0.5;
            buffer.set_metrics(Metrics::relative(mid, LINE_HEIGHT_RATIO));
            let (w, h) = measure_buffer(&mut buffer, &mut self.font_system);
            if h <= max_h + 0.5 && w <= max_w + 1.0 {
                best_size = mid;
                lo = mid;
            } else {
                hi = mid;
            }
        }

        buffer.set_metrics(Metrics::relative(best_size, LINE_HEIGHT_RATIO));
        let (final_w, final_h) = measure_buffer(&mut buffer, &mut self.font_system);
        (buffer, final_w, final_h, best_size)
    }

    fn rasterize_buffer_onto_pixmap(
        &mut self,
        pixmap: &mut Pixmap,
        buffer: &Buffer,
        origin_x: f32,
        origin_y: f32,
    ) {
        let canvas_w = pixmap.width() as i32;
        let canvas_h = pixmap.height() as i32;
        let pixels = pixmap.data_mut();

        for run in buffer.layout_runs() {
            for glyph in run.glyphs {
                let physical = glyph.physical((origin_x, origin_y + run.line_y), 1.0);
                let Some(image) = self
                    .swash_cache
                    .get_image(&mut self.font_system, physical.cache_key)
                else {
                    continue;
                };

                let gw = image.placement.width as i32;
                let gh = image.placement.height as i32;
                if gw <= 0 || gh <= 0 {
                    continue;
                }

                let dst_x0 = physical.x + image.placement.left;
                let dst_y0 = physical.y - image.placement.top;

                match image.content {
                    SwashContent::Mask => {
                        for row in 0..gh {
                            let py = dst_y0 + row;
                            if py < 0 || py >= canvas_h {
                                continue;
                            }
                            let src_row = (row * gw) as usize;
                            let dst_row = (py * canvas_w) as usize;

                            for col in 0..gw {
                                let px = dst_x0 + col;
                                if px < 0 || px >= canvas_w {
                                    continue;
                                }
                                let alpha = image.data[src_row + col as usize];
                                if alpha == 0 {
                                    continue;
                                }
                                let idx = (dst_row + px as usize) * 4;
                                blend_premul_rgba(pixels, idx, 255, 255, 255, alpha);
                            }
                        }
                    }
                    SwashContent::Color => {
                        for row in 0..gh {
                            let py = dst_y0 + row;
                            if py < 0 || py >= canvas_h {
                                continue;
                            }
                            let src_row = (row * gw) as usize;
                            let dst_row = (py * canvas_w) as usize;

                            for col in 0..gw {
                                let px = dst_x0 + col;
                                if px < 0 || px >= canvas_w {
                                    continue;
                                }
                                let sidx = (src_row + col as usize) * 4;
                                let alpha = image.data[sidx + 3];
                                if alpha == 0 {
                                    continue;
                                }
                                let idx = (dst_row + px as usize) * 4;
                                blend_premul_rgba(
                                    pixels,
                                    idx,
                                    image.data[sidx],
                                    image.data[sidx + 1],
                                    image.data[sidx + 2],
                                    alpha,
                                );
                            }
                        }
                    }
                    SwashContent::SubpixelMask => {}
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct LayoutRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Original unshifted top coordinate used to cap maximum collision drift strictly.
    pub orig_y: f32,
}

impl LayoutRect {
    #[inline]
    fn right(&self) -> f32 {
        self.x + self.w
    }

    #[inline]
    fn bottom(&self) -> f32 {
        self.y + self.h
    }
}

struct PreparedBlockLayout {
    rect: LayoutRect,
    pad_x: f32,
    pad_y: f32,
    inner_w: f32,
    laid_out_w: f32,
    laid_out_h: f32,
    buffer: Buffer,
}

#[allow(clippy::too_many_arguments)]
fn ensure_covers_original(
    box_x: &mut f32,
    box_y: &mut f32,
    box_w: &mut f32,
    box_h: &mut f32,
    orig_left: f32,
    orig_top: f32,
    orig_right: f32,
    orig_bottom: f32,
    canvas_w: f32,
    canvas_h: f32,
) {
    if *box_x > orig_left {
        *box_x = orig_left;
    }
    if *box_x + *box_w < orig_right {
        *box_w = (orig_right - *box_x).min(canvas_w - *box_x);
    }
    if *box_y > orig_top {
        *box_y = orig_top;
    }
    if *box_y + *box_h < orig_bottom {
        *box_h = (orig_bottom - *box_y).min(canvas_h - *box_y);
    }
}

/// Nudges slightly colliding boxes downward by AT MOST `max_shift` pixels (e.g. 7 px) from
/// their original `orig_y` anchor, preventing domino cascades that would push boxes over
/// unrelated text lines below.
pub(crate) fn resolve_vertical_collisions(
    rects: &mut [LayoutRect],
    canvas_h: f32,
    min_gap: f32,
    max_shift: f32,
) {
    for i in 1..rects.len() {
        let max_y = (rects[i].orig_y + max_shift).min((canvas_h - rects[i].h).max(0.0));
        let mut target_y = rects[i].y;

        for earlier in &rects[..i] {
            let h_overlap = rects[i].right().min(earlier.right()) - rects[i].x.max(earlier.x);
            if h_overlap <= 2.0 {
                continue;
            }
            let required_y = earlier.bottom() + min_gap;
            if target_y < required_y && (target_y + rects[i].h) > earlier.y {
                let candidate = required_y.min(max_y);
                if candidate > target_y {
                    target_y = candidate;
                }
            }
        }

        // Also ensure nudging box `i` down never pushes it onto an unrelated box directly below.
        for later in &rects[(i + 1)..] {
            let h_overlap = rects[i].right().min(later.right()) - rects[i].x.max(later.x);
            if h_overlap <= 2.0 {
                continue;
            }
            let max_before_later = (later.orig_y - rects[i].h - 2.0).max(rects[i].orig_y);
            if target_y > max_before_later {
                target_y = max_before_later;
            }
        }

        rects[i].y = target_y.min(max_y);
    }
}

fn measure_buffer(buffer: &mut Buffer, font_system: &mut FontSystem) -> (f32, f32) {
    buffer.shape_until_scroll(font_system, false);

    let mut max_w: f32 = 0.0;
    let mut total_h: f32 = 0.0;

    for run in buffer.layout_runs() {
        max_w = max_w.max(run.line_w);
        total_h = total_h.max(run.line_top + run.line_height);
    }

    (max_w, total_h)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_styled_rounded_rect(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    fill_color: Color,
    border_color: Color,
    stroke_width: f32,
) {
    let Some(path) = build_rounded_rect_path(x, y, w, h, radius) else {
        return;
    };

    let mut fill_paint = Paint {
        anti_alias: true,
        ..Default::default()
    };
    fill_paint.set_color(fill_color);
    pixmap.fill_path(
        &path,
        &fill_paint,
        FillRule::Winding,
        Transform::identity(),
        None,
    );

    let mut stroke_paint = Paint {
        anti_alias: true,
        ..Default::default()
    };
    stroke_paint.set_color(border_color);
    let stroke = Stroke {
        width: stroke_width,
        ..Default::default()
    };
    pixmap.stroke_path(&path, &stroke_paint, &stroke, Transform::identity(), None);
}

pub(crate) fn build_rounded_rect_path(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Option<Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }

    let r = radius.clamp(0.0, (w * 0.5).min(h * 0.5));
    let x1 = x + w;
    let y1 = y + h;

    let mut pb = PathBuilder::new();
    if r <= 0.5 {
        pb.move_to(x, y);
        pb.line_to(x1, y);
        pb.line_to(x1, y1);
        pb.line_to(x, y1);
        pb.close();
        return pb.finish();
    }

    pb.move_to(x + r, y);
    pb.line_to(x1 - r, y);
    pb.quad_to(x1, y, x1, y + r);
    pb.line_to(x1, y1 - r);
    pb.quad_to(x1, y1, x1 - r, y1);
    pb.line_to(x + r, y1);
    pb.quad_to(x, y1, x, y1 - r);
    pb.line_to(x, y + r);
    pb.quad_to(x, y, x + r, y);
    pb.close();
    pb.finish()
}

/// Source-Over composites straight RGBA `(sr, sg, sb, sa)` onto a premultiplied RGBA8 destination.
#[inline]
pub(crate) fn blend_premul_rgba(dst: &mut [u8], idx: usize, sr: u8, sg: u8, sb: u8, sa: u8) {
    let sa_u32 = u32::from(sa);
    let inv_a = 255 - sa_u32;

    let src_r = (u32::from(sr) * sa_u32 + 127) / 255;
    let src_g = (u32::from(sg) * sa_u32 + 127) / 255;
    let src_b = (u32::from(sb) * sa_u32 + 127) / 255;

    let out_a = (sa_u32 + (u32::from(dst[idx + 3]) * inv_a + 127) / 255).min(255);
    let out_r = (src_r + (u32::from(dst[idx]) * inv_a + 127) / 255).min(out_a);
    let out_g = (src_g + (u32::from(dst[idx + 1]) * inv_a + 127) / 255).min(out_a);
    let out_b = (src_b + (u32::from(dst[idx + 2]) * inv_a + 127) / 255).min(out_a);

    dst[idx] = out_r as u8;
    dst[idx + 1] = out_g as u8;
    dst[idx + 2] = out_b as u8;
    dst[idx + 3] = out_a as u8;
}

pub(crate) fn load_windows_preferred_fonts(db: &mut fontdb::Database) -> usize {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".to_string());
    let fonts_dir = PathBuf::from(windir).join("Fonts");

    // Compact targeted list covering Latin, Japanese (manga), Chinese, and Korean cleanly.
    const CANDIDATES: &[&str] = &[
        "seguisb.ttf",  // Segoe UI Semibold
        "segoeui.ttf",  // Segoe UI Regular
        "segoeuib.ttf", // Segoe UI Bold
        "arial.ttf",    // Arial fallback
        "YuGothM.ttc",  // Yu Gothic Medium (Japanese)
        "meiryo.ttc",   // Meiryo (Japanese fallback)
        "msgothic.ttc", // MS Gothic (Japanese fallback)
        "msyh.ttc",     // Microsoft YaHei (Chinese)
        "malgun.ttf",   // Malgun Gothic (Korean)
    ];

    let mut count = 0;
    for filename in CANDIDATES {
        let path = fonts_dir.join(filename);
        if path.is_file() {
            db.load_font_source(fontdb::Source::File(path));
            count += 1;
        }
    }
    count
}

fn sys_locale_or_default() -> String {
    // Kept lightweight without extra OS queries; fontdb/PlatformFallback handles script fallbacks.
    "en-US".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tlpack_core::{BoundingBox, OcrWord, TextLine};

    #[test]
    fn renders_premultiplied_bgra_backdrop_and_white_text() {
        let mut renderer = OverlayRenderer::new();
        let word = OcrWord::new("Hello World", BoundingBox::new(40.0, 40.0, 180.0, 32.0));
        let line = TextLine {
            text: "Hello World".to_string(),
            bounds: word.bounds,
            words: vec![word],
        };
        let block = TextBlock {
            text: "Hello World".to_string(),
            bounds: line.bounds,
            lines: vec![line],
        };

        let geom = MonitorGeometry {
            x: 0,
            y: 0,
            width: 320,
            height: 160,
            scale_factor: 1.0,
        };

        let rendered = renderer
            .render_blocks(&[block], geom, 320, 160)
            .expect("render_blocks should succeed");

        assert_eq!(rendered.width, 320);
        assert_eq!(rendered.height, 160);
        assert_eq!(rendered.bgra_premul.len(), 320 * 160 * 4);

        // Corner outside the text box must remain 100% transparent.
        assert_eq!(&rendered.bgra_premul[0..4], &[0, 0, 0, 0]);

        // Verify premultiplied alpha invariant (B, G, R <= A) across the entire surface and
        // confirm both dark backdrop pixels and bright text pixels exist inside the block.
        let mut has_backdrop = false;
        let mut has_bright_text = false;
        for px in rendered.bgra_premul.as_chunks::<4>().0 {
            let [b, g, r, a] = *px;
            assert!(
                b <= a && g <= a && r <= a,
                "invalid premultiplied pixel: {px:?}"
            );
            if a >= 232 && r < 40 && g < 40 && b < 40 {
                has_backdrop = true;
            }
            if a >= 232 && r > 180 && g > 180 && b > 180 {
                has_bright_text = true;
            }
        }

        assert!(
            has_backdrop,
            "expected high-opacity (~93%) dark backdrop pixels"
        );
        assert!(has_bright_text, "expected anti-aliased white text pixels");

        // Confirm all four corners of the original BoundingBox (40..220, 40..72) are 100% covered.
        for &(px, py) in &[(40usize, 40usize), (219, 40), (40, 71), (219, 71)] {
            let idx = (py * 320 + px) * 4;
            let alpha = rendered.bgra_premul[idx + 3];
            assert!(
                alpha >= 232,
                "original text corner ({px},{py}) was not solidly occluded (alpha={alpha})"
            );
        }

        renderer.clear_caches();
    }

    #[test]
    fn renders_compact_status_toast_pill() {
        let mut renderer = OverlayRenderer::new();
        let monitor = MonitorGeometry {
            x: 100,
            y: 50,
            width: 1920,
            height: 1080,
            scale_factor: 1.25,
        };

        let toast = renderer
            .render_status_toast("Scanning...", ToastTone::Info, monitor)
            .expect("toast rendering should succeed");

        assert!(toast.width >= 150 && toast.width < 1000);
        assert!(toast.height >= 36 && toast.height < 200);
        assert!(toast.geometry.x > monitor.x);
        assert!(toast.geometry.y > monitor.y);

        let mut has_text = false;
        for px in toast.bgra_premul.as_chunks::<4>().0 {
            let [b, g, r, a] = *px;
            assert!(b <= a && g <= a && r <= a);
            if a >= 200 && r > 180 && g > 180 && b > 180 {
                has_text = true;
            }
        }
        assert!(has_text, "expected bright white text inside status toast");
    }

    #[test]
    fn resolves_vertical_collisions_with_strict_max_shift_preventing_domino_cascade() {
        let mut rects = vec![
            LayoutRect {
                x: 100.0,
                y: 100.0,
                w: 220.0,
                h: 40.0,
                orig_y: 100.0,
            },
            // Mildly overlaps box 0 by 2px (starts at y=138 < 140) -> nudged cleanly by 6px (<= 7px cap)
            LayoutRect {
                x: 110.0,
                y: 138.0,
                w: 240.0,
                h: 30.0,
                orig_y: 138.0,
            },
            // Unrelated text row below (y=190) -> must NEVER be covered or cascaded into
            LayoutRect {
                x: 100.0,
                y: 190.0,
                w: 220.0,
                h: 28.0,
                orig_y: 190.0,
            },
            // Separate side column box at x=500 must NOT be shifted
            LayoutRect {
                x: 500.0,
                y: 120.0,
                w: 180.0,
                h: 34.0,
                orig_y: 120.0,
            },
        ];

        resolve_vertical_collisions(&mut rects, 1080.0, 4.0, 7.0);

        assert_eq!(rects[0].y, 100.0);
        assert_eq!(
            rects[1].y, 144.0,
            "box 1 should nudge cleanly by 6px to clear box 0 with 4px gap"
        );
        assert!(
            rects[1].y - rects[1].orig_y <= 7.0,
            "shift must stay strictly within 7px cap"
        );
        assert_eq!(rects[2].y, 190.0, "unrelated row below must remain untouched");
        assert_eq!(
            rects[3].y, 120.0,
            "non-overlapping side column box should stay at original y"
        );

        // Even with a huge 35px overlap, box 1 is strictly capped at +7px so no domino cascade occurs.
        let mut heavy = vec![
            LayoutRect {
                x: 100.0,
                y: 100.0,
                w: 200.0,
                h: 60.0,
                orig_y: 100.0,
            },
            LayoutRect {
                x: 100.0,
                y: 125.0,
                w: 200.0,
                h: 30.0,
                orig_y: 125.0,
            },
        ];
        resolve_vertical_collisions(&mut heavy, 1080.0, 4.0, 7.0);
        assert_eq!(heavy[1].y, 132.0);
    }

    #[test]
    fn expands_narrow_cjk_box_width_for_longer_indonesian_translation() {
        let mut renderer = OverlayRenderer::new();
        // Compact 4-char Chinese OCR box (92x24) translated to a much longer Indonesian sentence.
        let orig_bounds = BoundingBox::new(200.0, 100.0, 92.0, 24.0);
        let cjk_line = TextLine {
            text: "请按下确认键".to_string(),
            bounds: orig_bounds,
            words: vec![OcrWord::new("请按下确认键", orig_bounds)],
        };
        let block = TextBlock {
            text: "Silakan tekan tombol konfirmasi".to_string(),
            bounds: orig_bounds,
            lines: vec![cjk_line],
        };

        let layout = renderer.prepare_block_layout(&block, 1920.0, 1080.0, 1.0, 1.0, 1.0);
        assert!(
            layout.rect.w > orig_bounds.width + 40.0,
            "expected narrow CJK box to widen proportionally for Indonesian text, got w={}",
            layout.rect.w
        );
        assert!(
            layout.rect.x <= orig_bounds.x && layout.rect.right() >= orig_bounds.right(),
            "expanded box must still cover 100% of original CJK bounds"
        );
    }
}
