use std::ffi::c_void;
use std::sync::mpsc;

use cosmic_text::{
    Align, Attrs, Buffer, Family, FontSystem, Metrics, Shaping, SwashCache, SwashContent, Weight,
    Wrap, fontdb,
};
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Transform};
use tlpack_core::{AiProviderPreset, ReleaseInfo, TranslationTone, mask_api_key};
use windows::Win32::Foundation::{
    ERROR_CLASS_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM,
};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, DIB_RGB_COLORS, EndPaint, InvalidateRect,
    PAINTSTRUCT, SetDIBitsToDevice,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetSystemMetrics,
    GetWindowLongPtrW, HICON, IDC_ARROW, IDC_HAND, IMAGE_ICON, LR_DEFAULTSIZE, LR_SHARED,
    LoadCursorW, LoadImageW, RegisterClassExW, SM_CXSMICON, SM_CYSMICON, SW_HIDE, SW_RESTORE,
    SW_SHOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SetCursor, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, WM_CLOSE, WM_DPICHANGED, WM_ERASEBKGND,
    WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_PAINT, WM_SETCURSOR, WNDCLASSEXW, WS_CAPTION, WS_EX_APPWINDOW,
    WS_MINIMIZEBOX, WS_SYSMENU,
};
use windows::core::{BOOL, PCWSTR, w};

use crate::capture::MonitorGeometry;
use crate::overlay::LoopWaker;
use crate::renderer::{
    blend_premul_rgba, build_rounded_rect_path, draw_styled_rounded_rect,
    load_windows_preferred_fonts,
};

const DASHBOARD_CLASS_NAME: PCWSTR = w!("TLPackDashboardWindow");
const WM_MOUSELEAVE: u32 = 0x02A3;
const LOGICAL_WIDTH: f32 = 500.0;
const LOGICAL_HEIGHT_INSTANT: f32 = 556.0;
const LOGICAL_HEIGHT_AI: f32 = 648.0;
const UPDATE_BANNER_EXTRA_H: f32 = 68.0;

/// Interactive UI actions emitted by the streamlined EN -> ID Dark Mode Dashboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DashboardAction {
    ToggleMaster,
    ToggleAutoManga,
    ScanScreen,
    ScanRegion,
    SelectTone(TranslationTone),
    SelectProvider(AiProviderPreset),
    GetFreeApiKey,
    PasteApiKeyFromClipboard,
    TestApiKey,
    ClearCache,
    ToggleStartup,
    CheckForUpdates,
    InstallUpdate,
    ClosedToTray,
}

/// Live status for the built-in GitHub Releases auto-updater banner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateBannerState {
    Idle,
    Checking,
    UpToDate,
    Available(ReleaseInfo),
    Downloading { version: String, percent: u8 },
    Installing { version: String },
    Error(String),
}

impl UpdateBannerState {
    pub fn shows_banner(&self) -> bool {
        !matches!(self, Self::Idle)
    }
}

/// Visual status tone for inline feedback inside the AI key panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AiStatusMessage {
    None,
    Testing,
    Success(String),
    Error(String),
}

/// Complete immutable snapshot rendered by the Dashboard window.
#[derive(Debug, Clone)]
pub struct DashboardSnapshot {
    pub master_enabled: bool,
    pub auto_manga_enabled: bool,
    pub tone: TranslationTone,
    pub provider: AiProviderPreset,
    pub active_api_key: String,
    pub active_model: String,
    pub ai_status: AiStatusMessage,
    pub update_state: UpdateBannerState,
    pub cache_entries: usize,
    pub startup_enabled: bool,
    pub region_hotkey_label: &'static str,
}

impl DashboardSnapshot {
    pub fn shows_ai_panel(&self) -> bool {
        self.provider.is_ai()
    }

    pub fn logical_height(&self) -> f32 {
        let base = if self.shows_ai_panel() {
            LOGICAL_HEIGHT_AI
        } else {
            LOGICAL_HEIGHT_INSTANT
        };
        if self.update_state.shows_banner() {
            base + UPDATE_BANNER_EXTRA_H
        } else {
            base
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct HitRegion {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub action: DashboardAction,
    pub enabled: bool,
}

impl HitRegion {
    fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

/// CPU-rendered Dark Mode Dashboard surface in BGRA8 format (0 MB VRAM).
pub struct RenderedDashboard {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
    pub hit_regions: Vec<HitRegion>,
}

/// Pure-Rust CPU UI renderer for the Dark Mode Dashboard (`tiny-skia` + `cosmic-text`).
/// Allocated ONLY while the Dashboard window is open and dropped when hidden to tray.
pub struct DashboardRenderer {
    font_system: FontSystem,
    swash_cache: SwashCache,
}

impl DashboardRenderer {
    pub fn new() -> Self {
        let mut db = fontdb::Database::new();
        if load_windows_preferred_fonts(&mut db) == 0 {
            db.load_system_fonts();
        }
        db.set_sans_serif_family("Segoe UI");
        let font_system = FontSystem::new_with_locale_and_db("en-US".to_string(), db);
        let swash_cache = SwashCache::new();
        Self {
            font_system,
            swash_cache,
        }
    }

    pub fn render(
        &mut self,
        state: &DashboardSnapshot,
        dpi_scale: f32,
        hovered: Option<DashboardAction>,
    ) -> Result<RenderedDashboard, String> {
        let s = dpi_scale.clamp(0.75, 3.0);
        let logical_h = state.logical_height();
        let width = (LOGICAL_WIDTH * s).round().max(320.0) as u32;
        let height = (logical_h * s).round().max(320.0) as u32;

        let mut pixmap = Pixmap::new(width, height)
            .ok_or_else(|| format!("failed to allocate {width}x{height} dashboard pixmap"))?;

        // Rich dark slate canvas (#0B101B).
        pixmap.fill(Color::from_rgba8(11, 16, 27, 255));

        let mut hits = Vec::with_capacity(14);
        let pad = 16.0 * s;
        let content_w = (width as f32) - pad * 2.0;
        let mut y = 14.0 * s;

        // ---------------------------------------------------------------------
        // 1. Header Bar (Concept A Logo + Title + Live Master Status Pill)
        // ---------------------------------------------------------------------
        let badge_sz = 38.0 * s;
        crate::branding::draw_tlpack_logo(&mut pixmap, pad, y - 2.0 * s, badge_sz);

        let title_x = pad + badge_sz + 10.0 * s;
        self.draw_text(
            &mut pixmap,
            concat!("TLPack v", env!("CARGO_PKG_VERSION")),
            title_x,
            y - 1.0 * s,
            content_w * 0.55,
            16.5 * s,
            Weight::BOLD,
            [248, 250, 252],
        );
        self.draw_text(
            &mut pixmap,
            "Inggris → Indonesia  •  Pure Rust  •  0 MB VRAM",
            title_x,
            y + 18.5 * s,
            content_w * 0.72,
            11.0 * s,
            Weight::NORMAL,
            [148, 163, 184],
        );

        let pill_w = 82.0 * s;
        let pill_h = 24.0 * s;
        let pill_x = pad + content_w - pill_w;
        let pill_y = y + 5.0 * s;

        // Compact "Cek Update" button tucked cleanly to the left of the status pill.
        let upd_btn_w = 82.0 * s;
        let upd_btn_x = pill_x - upd_btn_w - 6.0 * s;
        let upd_busy = matches!(
            state.update_state,
            UpdateBannerState::Checking
                | UpdateBannerState::Downloading { .. }
                | UpdateBannerState::Installing { .. }
        );
        let upd_hover = hovered == Some(DashboardAction::CheckForUpdates) && !upd_busy;
        draw_styled_rounded_rect(
            &mut pixmap,
            upd_btn_x,
            pill_y,
            upd_btn_w,
            pill_h,
            pill_h * 0.5,
            if upd_hover {
                Color::from_rgba8(30, 41, 59, 255)
            } else {
                Color::from_rgba8(17, 24, 39, 255)
            },
            if upd_hover {
                Color::from_rgba8(56, 189, 248, 220)
            } else {
                Color::from_rgba8(51, 65, 85, 220)
            },
            1.0 * s,
        );
        self.draw_text_centered(
            &mut pixmap,
            if matches!(state.update_state, UpdateBannerState::Checking) {
                "Mengecek..."
            } else {
                "Cek Update"
            },
            upd_btn_x,
            pill_y,
            upd_btn_w,
            pill_h,
            10.2 * s,
            Weight::SEMIBOLD,
            if upd_busy {
                [100, 116, 139]
            } else {
                [125, 211, 252]
            },
        );
        hits.push(HitRegion {
            x: upd_btn_x,
            y: pill_y,
            w: upd_btn_w,
            h: pill_h,
            action: DashboardAction::CheckForUpdates,
            enabled: !upd_busy,
        });

        let (pill_bg, pill_border, dot_color, pill_label, pill_txt) = if state.master_enabled {
            (
                Color::from_rgba8(6, 78, 59, 170),
                Color::from_rgba8(16, 185, 129, 190),
                Color::from_rgba8(52, 211, 153, 255),
                "AKTIF",
                [167, 243, 208],
            )
        } else {
            (
                Color::from_rgba8(51, 65, 85, 180),
                Color::from_rgba8(100, 116, 139, 180),
                Color::from_rgba8(148, 163, 184, 255),
                "DIJEDA",
                [203, 213, 225],
            )
        };
        draw_styled_rounded_rect(
            &mut pixmap,
            pill_x,
            pill_y,
            pill_w,
            pill_h,
            pill_h * 0.5,
            pill_bg,
            pill_border,
            1.0 * s,
        );
        draw_filled_circle(
            &mut pixmap,
            pill_x + 15.0 * s,
            pill_y + pill_h * 0.5,
            3.8 * s,
            dot_color,
        );
        self.draw_text(
            &mut pixmap,
            pill_label,
            pill_x + 25.0 * s,
            pill_y + 4.5 * s,
            pill_w - 28.0 * s,
            11.0 * s,
            Weight::BOLD,
            pill_txt,
        );

        y += badge_sz + 12.0 * s;

        // ---------------------------------------------------------------------
        // 1b. Optional In-App Auto-Updater Banner
        // ---------------------------------------------------------------------
        if state.update_state.shows_banner() {
            let banner_h = 58.0 * s;
            let (bg, border, title, sub, btn_spec) = match &state.update_state {
                UpdateBannerState::Idle => unreachable!(),
                UpdateBannerState::Checking => (
                    Color::from_rgba8(14, 42, 62, 255),
                    Color::from_rgba8(56, 189, 248, 200),
                    "Mengecek pembaruan TLPack...".to_string(),
                    "Menghubungi GitHub Releases (~2 KB)...".to_string(),
                    None,
                ),
                UpdateBannerState::UpToDate => (
                    Color::from_rgba8(6, 62, 49, 255),
                    Color::from_rgba8(16, 185, 129, 200),
                    format!("TLPack v{} sudah versi terbaru!", env!("CARGO_PKG_VERSION")),
                    "Semua fitur & perbaikan terbaru sudah terpasang.".to_string(),
                    None,
                ),
                UpdateBannerState::Available(info) => {
                    let size_lbl = info.size_mb_label();
                    let title = if size_lbl.is_empty() {
                        format!("Update Tersedia: v{}", info.version.display_string())
                    } else {
                        format!(
                            "Update Tersedia: v{} ({size_lbl})",
                            info.version.display_string()
                        )
                    };
                    (
                        Color::from_rgba8(12, 54, 78, 255),
                        Color::from_rgba8(56, 189, 248, 240),
                        title,
                        info.notes_summary.clone(),
                        Some(("Unduh & Pasang", DashboardAction::InstallUpdate, true)),
                    )
                }
                UpdateBannerState::Downloading { version, percent } => (
                    Color::from_rgba8(12, 54, 78, 255),
                    Color::from_rgba8(56, 189, 248, 240),
                    format!("Mengunduh TLPack v{version}... {percent}%"),
                    "Mohon tunggu — verifikasi SHA-256 otomatis setelah selesai.".to_string(),
                    None,
                ),
                UpdateBannerState::Installing { version } => (
                    Color::from_rgba8(6, 78, 59, 255),
                    Color::from_rgba8(52, 211, 153, 240),
                    format!("Memasang TLPack v{version}..."),
                    "TLPack akan tertutup sejenak lalu terbuka ulang otomatis.".to_string(),
                    None,
                ),
                UpdateBannerState::Error(err) => (
                    Color::from_rgba8(69, 20, 26, 255),
                    Color::from_rgba8(248, 113, 113, 220),
                    "Gagal cek / pasang pembaruan".to_string(),
                    err.clone(),
                    Some(("Coba Lagi", DashboardAction::CheckForUpdates, false)),
                ),
            };

            draw_styled_rounded_rect(
                &mut pixmap,
                pad,
                y,
                content_w,
                banner_h,
                11.0 * s,
                bg,
                border,
                1.0 * s,
            );

            let btn_w = if btn_spec.is_some() { 116.0 * s } else { 0.0 };
            let text_w = content_w - 28.0 * s - if btn_spec.is_some() { btn_w + 10.0 * s } else { 0.0 };
            self.draw_text(
                &mut pixmap,
                &title,
                pad + 14.0 * s,
                y + 10.0 * s,
                text_w,
                12.5 * s,
                Weight::BOLD,
                [248, 250, 252],
            );
            self.draw_text(
                &mut pixmap,
                &sub,
                pad + 14.0 * s,
                y + 29.0 * s,
                text_w,
                10.3 * s,
                Weight::NORMAL,
                [203, 213, 225],
            );

            if let UpdateBannerState::Downloading { percent, .. } = &state.update_state {
                let bar_x = pad + 14.0 * s;
                let bar_y = y + banner_h - 9.0 * s;
                let bar_w = content_w - 28.0 * s;
                let bar_h = 4.0 * s;
                draw_styled_rounded_rect(
                    &mut pixmap,
                    bar_x,
                    bar_y,
                    bar_w,
                    bar_h,
                    2.0 * s,
                    Color::from_rgba8(15, 23, 42, 220),
                    Color::from_rgba8(0, 0, 0, 0),
                    0.0,
                );
                let fill_w = (bar_w * (f32::from(*percent) / 100.0)).max(4.0 * s);
                draw_styled_rounded_rect(
                    &mut pixmap,
                    bar_x,
                    bar_y,
                    fill_w,
                    bar_h,
                    2.0 * s,
                    Color::from_rgba8(56, 189, 248, 255),
                    Color::from_rgba8(0, 0, 0, 0),
                    0.0,
                );
            }

            if let Some((btn_label, btn_action, primary)) = btn_spec {
                let bx = pad + content_w - 14.0 * s - btn_w;
                let by = y + (banner_h - 30.0 * s) * 0.5;
                self.draw_button(
                    &mut pixmap,
                    &mut hits,
                    bx,
                    by,
                    btn_w,
                    30.0 * s,
                    btn_label,
                    btn_action,
                    primary,
                    true,
                    hovered,
                    s,
                );
            }

            y += banner_h + 10.0 * s;
        }

        // ---------------------------------------------------------------------
        // 2. Card 1: Kontrol Utama (Master + Auto Manga + Scan Layar / Area)
        // ---------------------------------------------------------------------
        let card1_h = 152.0 * s;
        draw_card(&mut pixmap, pad, y, content_w, card1_h, s);

        let master_sub = format!(
            "Menyalakan atau menjeda semua hotkey (Alt+T, Alt+M, {})",
            state.region_hotkey_label
        );
        self.draw_toggle_row(
            &mut pixmap,
            &mut hits,
            pad + 14.0 * s,
            y + 11.0 * s,
            content_w - 28.0 * s,
            "Aktifkan Translator",
            &master_sub,
            state.master_enabled,
            true,
            Color::from_rgba8(16, 185, 129, 255),
            DashboardAction::ToggleMaster,
            hovered,
            s,
        );

        draw_divider(
            &mut pixmap,
            pad + 14.0 * s,
            y + 53.0 * s,
            content_w - 28.0 * s,
            s,
        );

        self.draw_toggle_row(
            &mut pixmap,
            &mut hits,
            pad + 14.0 * s,
            y + 60.0 * s,
            content_w - 28.0 * s,
            "Auto Manga Mode (Alt+M)",
            "Otomatis terjemah saat halaman berhenti digulir (~400 ms)",
            state.auto_manga_enabled,
            state.master_enabled,
            Color::from_rgba8(6, 182, 212, 255),
            DashboardAction::ToggleAutoManga,
            hovered,
            s,
        );

        let act_y = y + 108.0 * s;
        let act_h = 33.0 * s;
        let act_gap = 10.0 * s;
        let act_w = (content_w - 28.0 * s - act_gap) * 0.5;
        self.draw_button(
            &mut pixmap,
            &mut hits,
            pad + 14.0 * s,
            act_y,
            act_w,
            act_h,
            "Scan Layar (Alt+T)",
            DashboardAction::ScanScreen,
            true,
            state.master_enabled,
            hovered,
            s,
        );
        let region_btn_label = format!("Scan Area ({})", state.region_hotkey_label);
        self.draw_button(
            &mut pixmap,
            &mut hits,
            pad + 14.0 * s + act_w + act_gap,
            act_y,
            act_w,
            act_h,
            &region_btn_label,
            DashboardAction::ScanRegion,
            false,
            state.master_enabled,
            hovered,
            s,
        );

        y += card1_h + 10.0 * s;

        // ---------------------------------------------------------------------
        // 3. Card 2: Gaya Terjemahan (Santai vs Rapi)
        // ---------------------------------------------------------------------
        let card2_h = 94.0 * s;
        draw_card(&mut pixmap, pad, y, content_w, card2_h, s);

        self.draw_text(
            &mut pixmap,
            "Gaya Terjemahan",
            pad + 14.0 * s,
            y + 11.0 * s,
            content_w - 28.0 * s,
            13.0 * s,
            Weight::SEMIBOLD,
            [241, 245, 249],
        );

        let tone_y = y + 36.0 * s;
        let tone_h = 46.0 * s;
        let tone_gap = 10.0 * s;
        let tone_w = (content_w - 28.0 * s - tone_gap) * 0.5;

        let tone_cards: [(&str, &str, TranslationTone); 2] = [
            (
                "Santai (Manga & Game)",
                "Luwes, natural, paham bahasa gaul",
                TranslationTone::Casual,
            ),
            (
                "Rapi (Artikel)",
                "Mengalir rapi untuk berita & bacaan",
                TranslationTone::Polished,
            ),
        ];

        for (idx, (title, sub, tone)) in tone_cards.iter().enumerate() {
            let tx = pad + 14.0 * s + (idx as f32) * (tone_w + tone_gap);
            let active = state.tone == *tone;
            let action = DashboardAction::SelectTone(*tone);
            let is_hover = hovered == Some(action);

            let (fill, border, title_col, sub_col) = if active {
                (
                    Color::from_rgba8(14, 72, 96, 255),
                    Color::from_rgba8(56, 189, 248, 255),
                    [248, 250, 252],
                    [186, 230, 253],
                )
            } else if is_hover {
                (
                    Color::from_rgba8(30, 41, 59, 255),
                    Color::from_rgba8(71, 85, 105, 255),
                    [241, 245, 249],
                    [148, 163, 184],
                )
            } else {
                (
                    Color::from_rgba8(18, 25, 39, 255),
                    Color::from_rgba8(45, 58, 78, 255),
                    [203, 213, 225],
                    [100, 116, 139],
                )
            };

            draw_styled_rounded_rect(
                &mut pixmap,
                tx,
                tone_y,
                tone_w,
                tone_h,
                8.0 * s,
                fill,
                border,
                1.0 * s,
            );
            self.draw_text(
                &mut pixmap,
                title,
                tx + 11.0 * s,
                tone_y + 7.0 * s,
                tone_w - 20.0 * s,
                12.2 * s,
                Weight::SEMIBOLD,
                title_col,
            );
            self.draw_text(
                &mut pixmap,
                sub,
                tx + 11.0 * s,
                tone_y + 24.5 * s,
                tone_w - 20.0 * s,
                10.0 * s,
                Weight::NORMAL,
                sub_col,
            );

            hits.push(HitRegion {
                x: tx,
                y: tone_y,
                w: tone_w,
                h: tone_h,
                action,
                enabled: true,
            });
        }

        y += card2_h + 10.0 * s;

        // ---------------------------------------------------------------------
        // 4. Card 3: Mesin Terjemahan (100% Gratis: Instan | AI Groq | AI Gemini)
        // ---------------------------------------------------------------------
        let card3_h = if state.shows_ai_panel() {
            218.0 * s
        } else {
            126.0 * s
        };
        draw_card(&mut pixmap, pad, y, content_w, card3_h, s);

        self.draw_text(
            &mut pixmap,
            "Mesin Terjemahan (100% Gratis)",
            pad + 14.0 * s,
            y + 11.0 * s,
            content_w - 28.0 * s,
            13.0 * s,
            Weight::SEMIBOLD,
            [241, 245, 249],
        );

        let prov_y = y + 36.0 * s;
        let prov_h = 38.0 * s;
        let prov_gap = 7.0 * s;
        let prov_w = (content_w - 28.0 * s - prov_gap * 2.0) / 3.0;

        let providers: [(&str, AiProviderPreset); 3] = [
            ("Instan (Tanpa Key)", AiProviderPreset::Instant),
            ("AI Groq (Gratis)", AiProviderPreset::Groq),
            ("AI Gemini (Gratis)", AiProviderPreset::Gemini),
        ];

        for (idx, (label, preset)) in providers.iter().enumerate() {
            let px = pad + 14.0 * s + (idx as f32) * (prov_w + prov_gap);
            let active = state.provider == *preset;
            let action = DashboardAction::SelectProvider(*preset);
            let is_hover = hovered == Some(action);

            let (fill, border, txt_col) = if active {
                (
                    Color::from_rgba8(14, 116, 144, 255),
                    Color::from_rgba8(56, 189, 248, 255),
                    [248, 250, 252],
                )
            } else if is_hover {
                (
                    Color::from_rgba8(30, 41, 59, 255),
                    Color::from_rgba8(71, 85, 105, 255),
                    [241, 245, 249],
                )
            } else {
                (
                    Color::from_rgba8(18, 25, 39, 255),
                    Color::from_rgba8(45, 58, 78, 255),
                    [148, 163, 184],
                )
            };

            draw_styled_rounded_rect(
                &mut pixmap,
                px,
                prov_y,
                prov_w,
                prov_h,
                8.0 * s,
                fill,
                border,
                1.0 * s,
            );
            self.draw_text_centered(
                &mut pixmap,
                label,
                px,
                prov_y,
                prov_w,
                prov_h,
                11.3 * s,
                if active { Weight::SEMIBOLD } else { Weight::MEDIUM },
                txt_col,
            );

            hits.push(HitRegion {
                x: px,
                y: prov_y,
                w: prov_w,
                h: prov_h,
                action,
                enabled: true,
            });
        }

        let mut next_inner_y = prov_y + prov_h + 10.0 * s;

        if state.shows_ai_panel() {
            let box_x = pad + 14.0 * s;
            let box_w = content_w - 28.0 * s;
            let panel_h = 84.0 * s;
            draw_styled_rounded_rect(
                &mut pixmap,
                box_x,
                next_inner_y,
                box_w,
                panel_h,
                9.0 * s,
                Color::from_rgba8(13, 21, 36, 255),
                Color::from_rgba8(45, 62, 88, 255),
                1.0 * s,
            );

            let has_key = !state.active_api_key.trim().is_empty();
            let (key_line, key_col) = if has_key {
                (
                    format!(
                        "Key aktif: {}  •  {}",
                        mask_api_key(&state.active_api_key),
                        state.active_model
                    ),
                    [110, 231, 183],
                )
            } else {
                (
                    format!(
                        "Key {} kosong (otomatis pakai Instan sampai key ditempel)",
                        state.provider.display_name()
                    ),
                    [253, 230, 138],
                )
            };

            self.draw_text(
                &mut pixmap,
                &key_line,
                box_x + 10.0 * s,
                next_inner_y + 8.0 * s,
                box_w - 20.0 * s,
                10.8 * s,
                Weight::SEMIBOLD,
                key_col,
            );

            // 3 Beginner-Friendly Buttons: Ambil Key Gratis | Tempel API Key | Tes Key
            let kb_y = next_inner_y + 28.0 * s;
            let kb_h = 28.0 * s;
            let kb_gap = 6.0 * s;
            let kb_inner_w = box_w - 20.0 * s;
            let w1 = (kb_inner_w - kb_gap * 2.0) * 0.37;
            let w2 = (kb_inner_w - kb_gap * 2.0) * 0.38;
            let w3 = kb_inner_w - kb_gap * 2.0 - w1 - w2;
            let is_testing = matches!(state.ai_status, AiStatusMessage::Testing);

            self.draw_button(
                &mut pixmap,
                &mut hits,
                box_x + 10.0 * s,
                kb_y,
                w1,
                kb_h,
                "Ambil Key Gratis",
                DashboardAction::GetFreeApiKey,
                false,
                true,
                hovered,
                s,
            );
            self.draw_button(
                &mut pixmap,
                &mut hits,
                box_x + 10.0 * s + w1 + kb_gap,
                kb_y,
                w2,
                kb_h,
                "Tempel API Key",
                DashboardAction::PasteApiKeyFromClipboard,
                !has_key,
                true,
                hovered,
                s,
            );
            self.draw_button(
                &mut pixmap,
                &mut hits,
                box_x + 10.0 * s + w1 + kb_gap + w2 + kb_gap,
                kb_y,
                w3,
                kb_h,
                if is_testing { "Menguji..." } else { "Tes Key" },
                DashboardAction::TestApiKey,
                has_key && !is_testing,
                has_key && !is_testing,
                hovered,
                s,
            );

            // Inline status line for Paste / Test Key feedback
            let (status_text, status_col) = match &state.ai_status {
                AiStatusMessage::None => (
                    "Tip: Salin API key di browser, lalu klik 'Tempel API Key' (tanpa edit JSON)."
                        .to_string(),
                    [148, 163, 184],
                ),
                AiStatusMessage::Testing => (
                    format!("Menguji koneksi {} dengan kalimat slang...", state.provider.display_name()),
                    [125, 211, 252],
                ),
                AiStatusMessage::Success(msg) => (msg.clone(), [110, 231, 183]),
                AiStatusMessage::Error(msg) => (msg.clone(), [252, 165, 165]),
            };
            self.draw_text(
                &mut pixmap,
                &status_text,
                box_x + 10.0 * s,
                next_inner_y + 62.0 * s,
                box_w - 20.0 * s,
                10.2 * s,
                Weight::NORMAL,
                status_col,
            );

            next_inner_y += panel_h + 9.0 * s;
        }

        // Clear Cache button
        let cache_label = format!("Hapus Cache Terjemahan ({} entri)", state.cache_entries);
        self.draw_button(
            &mut pixmap,
            &mut hits,
            pad + 14.0 * s,
            next_inner_y,
            content_w - 28.0 * s,
            30.0 * s,
            &cache_label,
            DashboardAction::ClearCache,
            false,
            true,
            hovered,
            s,
        );

        y += card3_h + 10.0 * s;

        // ---------------------------------------------------------------------
        // 5. Card 4: Windows Startup Toggle
        // ---------------------------------------------------------------------
        let card4_h = 56.0 * s;
        draw_card(&mut pixmap, pad, y, content_w, card4_h, s);
        self.draw_toggle_row(
            &mut pixmap,
            &mut hits,
            pad + 14.0 * s,
            y + 9.0 * s,
            content_w - 28.0 * s,
            "Jalankan Otomatis saat Laptop Nyala",
            "Masuk senyap ke System Tray saat Windows startup (--background)",
            state.startup_enabled,
            true,
            Color::from_rgba8(16, 185, 129, 255),
            DashboardAction::ToggleStartup,
            hovered,
            s,
        );

        y += card4_h + 8.0 * s;

        // ---------------------------------------------------------------------
        // 6. Footer Hint
        // ---------------------------------------------------------------------
        self.draw_text_centered(
            &mut pixmap,
            "Tutup (X) untuk sembunyi ke System Tray  •  Klik ikon tray untuk membuka lagi",
            pad,
            y,
            content_w,
            18.0 * s,
            10.5 * s,
            Weight::NORMAL,
            [100, 116, 139],
        );

        let mut bgra = pixmap.take();
        for px in bgra.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
        }

        Ok(RenderedDashboard {
            width,
            height,
            bgra,
            hit_regions: hits,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_toggle_row(
        &mut self,
        pixmap: &mut Pixmap,
        hits: &mut Vec<HitRegion>,
        x: f32,
        y: f32,
        w: f32,
        title: &str,
        subtitle: &str,
        checked: bool,
        enabled: bool,
        active_color: Color,
        action: DashboardAction,
        hovered: Option<DashboardAction>,
        s: f32,
    ) {
        let row_h = 38.0 * s;
        let sw_w = 46.0 * s;
        let sw_h = 24.0 * s;
        let sw_x = x + w - sw_w;
        let sw_y = y + (row_h - sw_h) * 0.5;
        let is_hover = hovered == Some(action) && enabled;

        let title_col = if enabled {
            [241, 245, 249]
        } else {
            [100, 116, 139]
        };
        let sub_col = if enabled {
            [148, 163, 184]
        } else {
            [71, 85, 105]
        };

        self.draw_text(
            pixmap,
            title,
            x,
            y + 1.0 * s,
            w - sw_w - 14.0 * s,
            13.0 * s,
            Weight::SEMIBOLD,
            title_col,
        );
        self.draw_text(
            pixmap,
            subtitle,
            x,
            y + 19.0 * s,
            w - sw_w - 14.0 * s,
            10.5 * s,
            Weight::NORMAL,
            sub_col,
        );

        let track_color = if !enabled {
            Color::from_rgba8(30, 41, 59, 255)
        } else if checked {
            active_color
        } else if is_hover {
            Color::from_rgba8(71, 85, 105, 255)
        } else {
            Color::from_rgba8(51, 65, 85, 255)
        };
        let border_color = if is_hover {
            Color::from_rgba8(148, 163, 184, 220)
        } else {
            Color::from_rgba8(255, 255, 255, 36)
        };

        draw_styled_rounded_rect(
            pixmap,
            sw_x,
            sw_y,
            sw_w,
            sw_h,
            sw_h * 0.5,
            track_color,
            border_color,
            1.0 * s,
        );

        let knob_r = (sw_h * 0.5) - 3.2 * s;
        let knob_cx = if checked {
            sw_x + sw_w - sw_h * 0.5
        } else {
            sw_x + sw_h * 0.5
        };
        let knob_cy = sw_y + sw_h * 0.5;
        let knob_col = if enabled {
            Color::from_rgba8(248, 250, 252, 255)
        } else {
            Color::from_rgba8(148, 163, 184, 200)
        };
        draw_filled_circle(pixmap, knob_cx, knob_cy, knob_r, knob_col);

        hits.push(HitRegion {
            x,
            y,
            w,
            h: row_h,
            action,
            enabled,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_button(
        &mut self,
        pixmap: &mut Pixmap,
        hits: &mut Vec<HitRegion>,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        label: &str,
        action: DashboardAction,
        primary: bool,
        enabled: bool,
        hovered: Option<DashboardAction>,
        s: f32,
    ) {
        let is_hover = hovered == Some(action) && enabled;
        let (fill, border, txt_col) = if !enabled {
            (
                Color::from_rgba8(24, 33, 49, 255),
                Color::from_rgba8(51, 65, 85, 160),
                [100, 116, 139],
            )
        } else if primary {
            if is_hover {
                (
                    Color::from_rgba8(8, 145, 178, 255),
                    Color::from_rgba8(125, 211, 252, 255),
                    [255, 255, 255],
                )
            } else {
                (
                    Color::from_rgba8(14, 116, 144, 255),
                    Color::from_rgba8(56, 189, 248, 220),
                    [248, 250, 252],
                )
            }
        } else if is_hover {
            (
                Color::from_rgba8(36, 49, 71, 255),
                Color::from_rgba8(100, 116, 139, 230),
                [248, 250, 252],
            )
        } else {
            (
                Color::from_rgba8(22, 31, 48, 255),
                Color::from_rgba8(51, 65, 85, 220),
                [226, 232, 240],
            )
        };

        draw_styled_rounded_rect(pixmap, x, y, w, h, 8.0 * s, fill, border, 1.0 * s);
        self.draw_text_centered(
            pixmap,
            label,
            x + 6.0 * s,
            y,
            (w - 12.0 * s).max(16.0),
            h,
            11.3 * s,
            Weight::SEMIBOLD,
            txt_col,
        );

        hits.push(HitRegion {
            x,
            y,
            w,
            h,
            action,
            enabled,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text(
        &mut self,
        pixmap: &mut Pixmap,
        text: &str,
        x: f32,
        y: f32,
        max_w: f32,
        font_size: f32,
        weight: Weight,
        rgb: [u8; 3],
    ) {
        let attrs = Attrs::new().family(Family::SansSerif).weight(weight);
        let mut buffer = Buffer::new_empty(Metrics::new(font_size, font_size * 1.25));
        buffer.set_wrap(Wrap::None);
        buffer.set_size(Some(max_w.max(16.0)), None);
        buffer.set_text(text, &attrs, Shaping::Advanced, Some(Align::Left));
        buffer.shape_until_scroll(&mut self.font_system, false);
        self.rasterize_colored(pixmap, &buffer, x, y, rgb);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text_centered(
        &mut self,
        pixmap: &mut Pixmap,
        text: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        font_size: f32,
        weight: Weight,
        rgb: [u8; 3],
    ) {
        let attrs = Attrs::new().family(Family::SansSerif).weight(weight);
        let mut buffer = Buffer::new_empty(Metrics::new(font_size, font_size * 1.22));
        buffer.set_wrap(Wrap::None);
        buffer.set_size(Some(w.max(12.0)), None);
        buffer.set_text(text, &attrs, Shaping::Advanced, Some(Align::Center));
        buffer.shape_until_scroll(&mut self.font_system, false);

        let mut total_h: f32 = 0.0;
        for run in buffer.layout_runs() {
            total_h = total_h.max(run.line_top + run.line_height);
        }
        let oy = y + ((h - total_h) * 0.5).max(0.0);
        self.rasterize_colored(pixmap, &buffer, x, oy, rgb);
    }

    fn rasterize_colored(
        &mut self,
        pixmap: &mut Pixmap,
        buffer: &Buffer,
        origin_x: f32,
        origin_y: f32,
        rgb: [u8; 3],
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

                if let SwashContent::Mask = image.content {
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
                            blend_premul_rgba(pixels, idx, rgb[0], rgb[1], rgb[2], alpha);
                        }
                    }
                }
            }
        }
    }
}

fn draw_card(pixmap: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, s: f32) {
    draw_styled_rounded_rect(
        pixmap,
        x,
        y,
        w,
        h,
        12.0 * s,
        Color::from_rgba8(17, 24, 39, 255),
        Color::from_rgba8(36, 48, 70, 255),
        1.0 * s,
    );
}

fn draw_divider(pixmap: &mut Pixmap, x: f32, y: f32, w: f32, s: f32) {
    let Some(path) = build_rounded_rect_path(x, y, w, (1.0 * s).max(1.0), 0.0) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(30, 41, 59, 255));
    pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
}

fn draw_filled_circle(pixmap: &mut Pixmap, cx: f32, cy: f32, radius: f32, color: Color) {
    let Some(path) = PathBuilder::from_circle(cx, cy, radius) else {
        return;
    };
    let mut paint = Paint {
        anti_alias: true,
        ..Default::default()
    };
    paint.set_color(color);
    pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
}

/// Native Win32 Dark Mode Dashboard window (0 MB VRAM CPU-blitted).
pub struct DashboardWindow {
    hinstance: HINSTANCE,
    hwnd: Option<HWND>,
    inner: Option<Box<DashboardWinState>>,
    action_tx: mpsc::Sender<DashboardAction>,
    waker: LoopWaker,
}

struct DashboardWinState {
    snapshot: DashboardSnapshot,
    dpi_scale: f32,
    renderer: DashboardRenderer,
    rendered: Option<RenderedDashboard>,
    hovered: Option<DashboardAction>,
    tracking_mouse_leave: bool,
    action_tx: mpsc::Sender<DashboardAction>,
    waker: LoopWaker,
}

impl DashboardWindow {
    pub fn new(
        action_tx: mpsc::Sender<DashboardAction>,
        waker: LoopWaker,
    ) -> Result<Self, String> {
        let hmodule = unsafe { GetModuleHandleW(None) }
            .map_err(|e| format!("GetModuleHandleW failed: {e}"))?;
        let hinstance: HINSTANCE = hmodule.into();

        let cursor = unsafe { LoadCursorW(None, IDC_ARROW) }.ok();
        let app_icon = load_embedded_app_icon(hinstance, false);
        let app_icon_sm = load_embedded_app_icon(hinstance, true);
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(dashboard_wnd_proc),
            hInstance: hinstance,
            hIcon: app_icon,
            hIconSm: app_icon_sm,
            hCursor: cursor.unwrap_or_default(),
            lpszClassName: DASHBOARD_CLASS_NAME,
            ..Default::default()
        };

        let atom = unsafe { RegisterClassExW(&wc) };
        if atom == 0 {
            let err = unsafe { GetLastError() };
            if err != ERROR_CLASS_ALREADY_EXISTS {
                return Err(format!("RegisterClassExW(dashboard) failed: {err:?}"));
            }
        }

        Ok(Self {
            hinstance,
            hwnd: None,
            inner: None,
            action_tx,
            waker,
        })
    }

    pub fn is_visible(&self) -> bool {
        self.hwnd.is_some()
    }

    pub fn show(&mut self, snapshot: DashboardSnapshot, monitor: MonitorGeometry) -> Result<(), String> {
        if let Some(hwnd) = self.hwnd {
            self.update(snapshot);
            unsafe {
                let _ = ShowWindow(hwnd, SW_RESTORE);
                let _ = SetForegroundWindow(hwnd);
            }
            return Ok(());
        }

        let initial_scale = monitor.scale_factor.clamp(0.75, 3.0);
        let dpi_u32 = (96.0 * initial_scale).round() as u32;
        let client_w = (LOGICAL_WIDTH * initial_scale).round() as i32;
        let client_h = (snapshot.logical_height() * initial_scale).round() as i32;

        let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let ex_style = WS_EX_APPWINDOW;
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: client_w,
            bottom: client_h,
        };
        unsafe {
            let _ = AdjustWindowRectExForDpi(&mut rect, style, false, ex_style, dpi_u32);
        }
        let win_w = rect.right - rect.left;
        let win_h = rect.bottom - rect.top;
        let pos_x = monitor.x + ((monitor.width as i32 - win_w) / 2).max(0);
        let pos_y = monitor.y + ((monitor.height as i32 - win_h) / 2).max(0);

        let mut win_state = Box::new(DashboardWinState {
            snapshot,
            dpi_scale: initial_scale,
            renderer: DashboardRenderer::new(),
            rendered: None,
            hovered: None,
            tracking_mouse_leave: false,
            action_tx: self.action_tx.clone(),
            waker: self.waker.clone(),
        });
        let state_ptr = &mut *win_state as *mut DashboardWinState as isize;

        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                DASHBOARD_CLASS_NAME,
                w!("TLPack — Inggris → Indonesia Screen Translator"),
                style,
                pos_x,
                pos_y,
                win_w,
                win_h,
                None,
                None,
                Some(self.hinstance),
                None,
            )
        }
        .map_err(|e| format!("failed to create Dashboard window: {e}"))?;

        let use_dark = BOOL(1);
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &use_dark as *const BOOL as *const c_void,
                size_of::<BOOL>() as u32,
            );
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr);
        }

        let actual_dpi = unsafe { GetDpiForWindow(hwnd) };
        if actual_dpi >= 72 {
            win_state.dpi_scale = (actual_dpi as f32 / 96.0).clamp(0.75, 3.0);
        }
        win_state.resize_for_snapshot(hwnd);
        win_state.rerender(hwnd);

        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
        }

        self.hwnd = Some(hwnd);
        self.inner = Some(win_state);
        Ok(())
    }

    pub fn update(&mut self, snapshot: DashboardSnapshot) {
        let Some(hwnd) = self.hwnd else {
            return;
        };
        let Some(state) = self.inner.as_mut() else {
            return;
        };

        let height_changed =
            (state.snapshot.logical_height() - snapshot.logical_height()).abs() > 1.0;
        state.snapshot = snapshot;
        if height_changed {
            state.resize_for_snapshot(hwnd);
        }
        state.rerender(hwnd);
    }

    pub fn hide(&mut self) {
        if let Some(hwnd) = self.hwnd.take() {
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let _ = ShowWindow(hwnd, SW_HIDE);
                let _ = DestroyWindow(hwnd);
            }
        }
        self.inner = None;
    }
}

impl Drop for DashboardWindow {
    fn drop(&mut self) {
        self.hide();
    }
}

impl DashboardWinState {
    fn resize_for_snapshot(&self, hwnd: HWND) {
        let dpi_u32 = (96.0 * self.dpi_scale).round() as u32;
        let client_w = (LOGICAL_WIDTH * self.dpi_scale).round() as i32;
        let client_h = (self.snapshot.logical_height() * self.dpi_scale).round() as i32;

        let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let ex_style = WS_EX_APPWINDOW;
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: client_w,
            bottom: client_h,
        };
        unsafe {
            let _ = AdjustWindowRectExForDpi(&mut rect, style, false, ex_style, dpi_u32);
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    fn rerender(&mut self, hwnd: HWND) {
        match self
            .renderer
            .render(&self.snapshot, self.dpi_scale, self.hovered)
        {
            Ok(frame) => {
                self.rendered = Some(frame);
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            Err(err) => {
                log_error!("Dashboard render failed: {err}");
            }
        }
    }

    fn hit_test(&self, px: f32, py: f32) -> Option<HitRegion> {
        self.rendered
            .as_ref()?
            .hit_regions
            .iter()
            .copied()
            .find(|r| r.contains(px, py))
    }

    fn emit(&self, action: DashboardAction) {
        let _ = self.action_tx.send(action);
        self.waker.wake();
    }
}

#[inline]
fn signed_loword(lp: LPARAM) -> f32 {
    ((lp.0 as i16) as i32) as f32
}

#[inline]
fn signed_hiword(lp: LPARAM) -> f32 {
    (((lp.0 >> 16) as i16) as i32) as f32
}

unsafe extern "system" fn dashboard_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr =
        unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut c_void as *mut DashboardWinState;
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &mut *ptr };

    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            if let Some(frame) = &state.rendered {
                let bmi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: frame.width as i32,
                        biHeight: -(frame.height as i32),
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                unsafe {
                    let _ = SetDIBitsToDevice(
                        hdc,
                        0,
                        0,
                        frame.width,
                        frame.height,
                        0,
                        0,
                        0,
                        frame.height,
                        frame.bgra.as_ptr() as *const c_void,
                        &bmi,
                        DIB_RGB_COLORS,
                    );
                }
            }
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if !state.tracking_mouse_leave {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                if unsafe { TrackMouseEvent(&mut tme) }.is_ok() {
                    state.tracking_mouse_leave = true;
                }
            }

            let px = signed_loword(lparam);
            let py = signed_hiword(lparam);
            let next_hover = state
                .hit_test(px, py)
                .filter(|r| r.enabled)
                .map(|r| r.action);
            if next_hover != state.hovered {
                state.hovered = next_hover;
                state.rerender(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            state.tracking_mouse_leave = false;
            if state.hovered.is_some() {
                state.hovered = None;
                state.rerender(hwnd);
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) as u32 == 1 {
                let cursor_id = if state.hovered.is_some() {
                    IDC_HAND
                } else {
                    IDC_ARROW
                };
                if let Ok(cursor) = unsafe { LoadCursorW(None, cursor_id) } {
                    unsafe {
                        SetCursor(Some(cursor));
                    }
                    return LRESULT(1);
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_LBUTTONDOWN => {
            let px = signed_loword(lparam);
            let py = signed_hiword(lparam);
            if let Some(hit) = state.hit_test(px, py)
                && hit.enabled
            {
                state.emit(hit.action);
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam.0 & 0xFFFF) as u32;
            if new_dpi >= 72 {
                state.dpi_scale = (new_dpi as f32 / 96.0).clamp(0.75, 3.0);
                state.resize_for_snapshot(hwnd);
                state.rerender(hwnd);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            state.emit(DashboardAction::ClosedToTray);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Loads the Concept A application icon embedded at Win32 resource ID `1` by `build.rs`.
fn load_embedded_app_icon(hinstance: HINSTANCE, small: bool) -> HICON {
    // SAFETY: Standard Win32 LoadImageW loading integer resource ID 1 (`MAKEINTRESOURCEW(1)`).
    unsafe {
        let (cx, cy, flags) = if small {
            (
                GetSystemMetrics(SM_CXSMICON),
                GetSystemMetrics(SM_CYSMICON),
                LR_SHARED,
            )
        } else {
            (0, 0, LR_DEFAULTSIZE | LR_SHARED)
        };
        LoadImageW(
            Some(hinstance),
            PCWSTR(std::ptr::without_provenance::<u16>(1)),
            IMAGE_ICON,
            cx,
            cy,
            flags,
        )
        .map(|handle| HICON(handle.0))
        .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_streamlined_en_to_id_dashboard_for_instant_and_ai_presets() {
        let mut renderer = DashboardRenderer::new();

        let instant_snap = DashboardSnapshot {
            master_enabled: true,
            auto_manga_enabled: false,
            tone: TranslationTone::Casual,
            provider: AiProviderPreset::Instant,
            active_api_key: String::new(),
            active_model: "google-gtx".to_string(),
            ai_status: AiStatusMessage::None,
            update_state: UpdateBannerState::Idle,
            cache_entries: 12,
            startup_enabled: false,
            region_hotkey_label: "Alt+Q",
        };
        let frame_instant = renderer
            .render(&instant_snap, 1.0, None)
            .expect("instant dashboard render should succeed");
        assert_eq!(frame_instant.width, 500);
        assert_eq!(frame_instant.height, LOGICAL_HEIGHT_INSTANT as u32);
        assert!(
            !frame_instant
                .hit_regions
                .iter()
                .any(|h| h.action == DashboardAction::PasteApiKeyFromClipboard)
        );
        assert!(
            frame_instant
                .hit_regions
                .iter()
                .any(|h| h.action == DashboardAction::SelectTone(TranslationTone::Casual))
        );

        let groq_snap = DashboardSnapshot {
            provider: AiProviderPreset::Groq,
            active_api_key: "gsk_sample_1234567890".to_string(),
            active_model: "llama-3.3-70b-versatile".to_string(),
            ai_status: AiStatusMessage::Success("✓ Key valid!".to_string()),
            ..instant_snap.clone()
        };
        let frame_groq = renderer
            .render(&groq_snap, 1.0, Some(DashboardAction::TestApiKey))
            .expect("groq dashboard render should succeed");
        assert_eq!(frame_groq.height, LOGICAL_HEIGHT_AI as u32);
        assert!(
            frame_groq
                .hit_regions
                .iter()
                .any(|h| h.action == DashboardAction::GetFreeApiKey && h.enabled)
        );
        assert!(
            frame_groq
                .hit_regions
                .iter()
                .any(|h| h.action == DashboardAction::PasteApiKeyFromClipboard && h.enabled)
        );
        assert!(
            frame_groq
                .hit_regions
                .iter()
                .any(|h| h.action == DashboardAction::TestApiKey && h.enabled)
        );

        if let Ok(raw_out) = std::env::var("TLPACK_EXPORT_DASHBOARD_RAW")
            && !raw_out.trim().is_empty()
        {
            let hi = renderer
                .render(&instant_snap, 1.5, None)
                .expect("HiDPI preview render should succeed");
            let mut blob = Vec::with_capacity(8 + hi.bgra.len());
            blob.extend_from_slice(&hi.width.to_le_bytes());
            blob.extend_from_slice(&hi.height.to_le_bytes());
            blob.extend_from_slice(&hi.bgra);
            std::fs::write(raw_out, blob).expect("write dashboard preview raw BGRA");
        }
    }
}
