use tlpack_core::{AiProviderPreset, TranslationTone};
use tray_icon::menu::{CheckMenuItem, Menu, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

/// Owns the Windows system tray icon and exposes menu item IDs and mutable check items.
///
/// Keep this struct alive for the lifetime of the application; dropping it removes the tray icon.
pub struct TrayHandle {
    _tray_icon: TrayIcon,
    pub open_dashboard_id: MenuId,
    pub scan_menu_id: MenuId,
    pub scan_region_id: MenuId,
    pub auto_manga_id: MenuId,
    pub master_enabled_id: MenuId,
    pub tone_casual_id: MenuId,
    pub tone_polished_id: MenuId,
    pub provider_instant_id: MenuId,
    pub provider_groq_id: MenuId,
    pub provider_gemini_id: MenuId,
    pub clear_cache_id: MenuId,
    pub check_update_id: MenuId,
    pub startup_menu_id: MenuId,
    pub exit_menu_id: MenuId,
    auto_manga_item: CheckMenuItem,
    master_enabled_item: CheckMenuItem,
    tone_casual_item: CheckMenuItem,
    tone_polished_item: CheckMenuItem,
    provider_instant_item: CheckMenuItem,
    provider_groq_item: CheckMenuItem,
    provider_gemini_item: CheckMenuItem,
    startup_item: CheckMenuItem,
}

impl TrayHandle {
    pub fn set_master_enabled(&self, enabled: bool) {
        self.master_enabled_item.set_checked(enabled);
    }

    pub fn set_auto_manga_enabled(&self, enabled: bool) {
        self.auto_manga_item.set_checked(enabled);
    }

    pub fn set_startup_checked(&self, checked: bool) {
        self.startup_item.set_checked(checked);
    }

    pub fn set_tone(&self, tone: TranslationTone) {
        self.tone_casual_item
            .set_checked(tone == TranslationTone::Casual);
        self.tone_polished_item
            .set_checked(tone == TranslationTone::Polished);
    }

    pub fn set_provider(&self, provider: AiProviderPreset) {
        self.provider_instant_item
            .set_checked(provider == AiProviderPreset::Instant);
        self.provider_groq_item
            .set_checked(provider == AiProviderPreset::Groq);
        self.provider_gemini_item
            .set_checked(provider == AiProviderPreset::Gemini);
    }
}

pub fn create_tray(
    master_enabled: bool,
    auto_manga_enabled: bool,
    startup_enabled: bool,
    initial_tone: TranslationTone,
    initial_provider: AiProviderPreset,
    region_hotkey_label: &str,
) -> Result<TrayHandle, String> {
    let menu = Menu::new();

    let open_dashboard_item = MenuItem::new("Buka Dashboard", true, None);
    let open_dashboard_id = open_dashboard_item.id().clone();

    let sep0 = PredefinedMenuItem::separator();

    let scan_item = MenuItem::new("Scan Layar Sekarang (Alt+T)", true, None);
    let scan_menu_id = scan_item.id().clone();

    let scan_region_item = MenuItem::new(
        format!("Scan Area Game ({region_hotkey_label})"),
        true,
        None,
    );
    let scan_region_id = scan_region_item.id().clone();

    let auto_manga_item =
        CheckMenuItem::new("Auto Manga Mode (Alt+M)", true, auto_manga_enabled, None);
    let auto_manga_id = auto_manga_item.id().clone();

    let master_enabled_item = CheckMenuItem::new("Aktifkan Translator", true, master_enabled, None);
    let master_enabled_id = master_enabled_item.id().clone();

    let sep1 = PredefinedMenuItem::separator();

    let tone_casual_item = CheckMenuItem::new(
        "Gaya: Santai (Manga & Game)",
        true,
        initial_tone == TranslationTone::Casual,
        None,
    );
    let tone_casual_id = tone_casual_item.id().clone();

    let tone_polished_item = CheckMenuItem::new(
        "Gaya: Rapi (Artikel)",
        true,
        initial_tone == TranslationTone::Polished,
        None,
    );
    let tone_polished_id = tone_polished_item.id().clone();

    let sep2 = PredefinedMenuItem::separator();

    let provider_instant_item = CheckMenuItem::new(
        "Mesin: Instan (Gratis — Tanpa Key)",
        true,
        initial_provider == AiProviderPreset::Instant,
        None,
    );
    let provider_instant_id = provider_instant_item.id().clone();

    let provider_groq_item = CheckMenuItem::new(
        "Mesin: AI Groq (Gratis)",
        true,
        initial_provider == AiProviderPreset::Groq,
        None,
    );
    let provider_groq_id = provider_groq_item.id().clone();

    let provider_gemini_item = CheckMenuItem::new(
        "Mesin: AI Gemini (Gratis)",
        true,
        initial_provider == AiProviderPreset::Gemini,
        None,
    );
    let provider_gemini_id = provider_gemini_item.id().clone();

    let clear_cache_item = MenuItem::new("Hapus Cache Terjemahan", true, None);
    let clear_cache_id = clear_cache_item.id().clone();

    let sep3 = PredefinedMenuItem::separator();

    let startup_item = CheckMenuItem::new("Run at Windows Startup", true, startup_enabled, None);
    let startup_menu_id = startup_item.id().clone();

    let check_update_item = MenuItem::new(
        concat!("Cek Update (v", env!("CARGO_PKG_VERSION"), ")"),
        true,
        None,
    );
    let check_update_id = check_update_item.id().clone();

    let sep4 = PredefinedMenuItem::separator();

    let exit_item = MenuItem::new("Exit", true, None);
    let exit_menu_id = exit_item.id().clone();

    menu.append(&open_dashboard_item)
        .map_err(|e| format!("failed to append tray Dashboard item: {e}"))?;
    menu.append(&sep0)
        .map_err(|e| format!("failed to append tray separator: {e}"))?;
    menu.append(&scan_item)
        .map_err(|e| format!("failed to append tray scan item: {e}"))?;
    menu.append(&scan_region_item)
        .map_err(|e| format!("failed to append tray region scan item: {e}"))?;
    menu.append(&auto_manga_item)
        .map_err(|e| format!("failed to append tray Auto Manga item: {e}"))?;
    menu.append(&master_enabled_item)
        .map_err(|e| format!("failed to append tray Master switch item: {e}"))?;
    menu.append(&sep1)
        .map_err(|e| format!("failed to append tray separator: {e}"))?;
    menu.append(&tone_casual_item)
        .map_err(|e| format!("failed to append tray Casual tone item: {e}"))?;
    menu.append(&tone_polished_item)
        .map_err(|e| format!("failed to append tray Polished tone item: {e}"))?;
    menu.append(&sep2)
        .map_err(|e| format!("failed to append tray separator: {e}"))?;
    menu.append(&provider_instant_item)
        .map_err(|e| format!("failed to append tray Instant provider item: {e}"))?;
    menu.append(&provider_groq_item)
        .map_err(|e| format!("failed to append tray Groq provider item: {e}"))?;
    menu.append(&provider_gemini_item)
        .map_err(|e| format!("failed to append tray Gemini provider item: {e}"))?;
    menu.append(&clear_cache_item)
        .map_err(|e| format!("failed to append tray Clear Cache item: {e}"))?;
    menu.append(&sep3)
        .map_err(|e| format!("failed to append tray separator: {e}"))?;
    menu.append(&startup_item)
        .map_err(|e| format!("failed to append tray startup item: {e}"))?;
    menu.append(&check_update_item)
        .map_err(|e| format!("failed to append tray check update item: {e}"))?;
    menu.append(&sep4)
        .map_err(|e| format!("failed to append tray separator: {e}"))?;
    menu.append(&exit_item)
        .map_err(|e| format!("failed to append tray Exit item: {e}"))?;

    let icon = build_tray_icon()?;

    let tray_icon = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip(format!(
            "TLPack EN->ID Translator (Klik kiri: Dashboard | Alt+T / Alt+M / {region_hotkey_label})"
        ))
        .with_icon(icon)
        .build()
        .map_err(|e| format!("failed to create system tray icon: {e}"))?;

    Ok(TrayHandle {
        _tray_icon: tray_icon,
        open_dashboard_id,
        scan_menu_id,
        scan_region_id,
        auto_manga_id,
        master_enabled_id,
        tone_casual_id,
        tone_polished_id,
        provider_instant_id,
        provider_groq_id,
        provider_gemini_id,
        clear_cache_id,
        check_update_id,
        startup_menu_id,
        exit_menu_id,
        auto_manga_item,
        master_enabled_item,
        tone_casual_item,
        tone_polished_item,
        provider_instant_item,
        provider_groq_item,
        provider_gemini_item,
        startup_item,
    })
}

/// Renders the official TLPack Concept A logo (32x32 RGBA) in memory via `tiny-skia`.
fn build_tray_icon() -> Result<Icon, String> {
    const SIZE: u32 = 32;
    let rgba = crate::branding::render_tray_logo_rgba(SIZE)?;
    Icon::from_rgba(rgba, SIZE, SIZE)
        .map_err(|e| format!("failed to build tray icon RGBA bitmap: {e}"))
}
