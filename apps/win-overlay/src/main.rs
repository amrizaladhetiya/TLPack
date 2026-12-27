#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[macro_use]
mod logger;
mod branding;
mod capture;
mod config;
mod dashboard;
mod http;
mod ocr;
mod overlay;
mod region_select;
mod renderer;
mod startup;
mod system_ui;
mod translator;
mod tray;
mod updater;

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use tlpack_core::{
    AiProviderPreset, AutoMangaWatch, BatchCacheStats, BoundingBox, DEFAULT_THUMB_WIDTH,
    MangaAction, OcrWord, ReleaseInfo, SourceLanguage, TextBlock, TextLine, ThumbRegion,
    TranslationTone, crop_rgba_region, downsample_rgba_to_grayscale, map_boxes_to_thumb_regions,
    mask_api_key, merge_words_into_blocks_for_language,
};
use tray_icon::menu::MenuEvent;
use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Console::SetConsoleCtrlHandler;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, MSG, PostThreadMessageW, TranslateMessage, WM_QUIT, WM_TIMER,
};
use windows::core::BOOL;

use crate::capture::{CapturedScreen, MonitorGeometry};
use crate::config::AppConfig;
use crate::dashboard::{
    AiStatusMessage, DashboardAction, DashboardRenderer, DashboardSnapshot, DashboardWindow,
    UpdateBannerState,
};
use crate::ocr::OcrInitError;
use crate::overlay::{
    LoopWaker, MessageHostWindow, MouseClickDismissHook, OverlayWindow, TIMER_FOREGROUND_WATCH,
    TIMER_TOAST_HIDE, WM_APP_MOUSE_CLICK, WM_APP_SHOW_DASHBOARD,
};
use crate::region_select::{RegionSelectResult, RegionSelectorWindow, SelectedRegion};
use crate::renderer::{OverlayRenderer, RenderedOverlay, ToastTone};
use crate::translator::{SLANG_TEST_SENTENCE, TranslatedBlockPair, TranslationService};

static MAIN_THREAD_ID: AtomicU32 = AtomicU32::new(0);

const STATUS_TOAST_DURATION_MS: u32 = 1500;
const WARNING_TOAST_DURATION_MS: u32 = 3000;
const ERROR_TOAST_DURATION_MS: u32 = 2800;
const TRAY_MENU_DISMISS_DELAY_MS: u64 = 180;
const AUTO_MANGA_POLL_MS: u64 = 250;
const FOREGROUND_WATCH_INTERVAL_MS: u32 = 250;

enum AppEvent {
    OpenDashboard,
    ToggleHotkey,
    ToggleAutoMangaHotkey,
    StartRegionSelectHotkey,
    TrayScanClicked,
    TrayRegionScanClicked,
    TrayToggleAutoManga,
    TrayToggleMaster,
    TrayToneSelected(TranslationTone),
    TrayProviderSelected(AiProviderPreset),
    TrayClearCache,
    TrayCheckForUpdates,
    TrayStartupToggled,
    EscapeHotkey,
    MangaHideOverlay,
    UpdateCheckFinished {
        manual: bool,
        result: Result<Option<ReleaseInfo>, String>,
    },
    UpdateDownloadProgress {
        version: String,
        percent: u8,
    },
    UpdateInstallResult {
        version: String,
        result: Result<(), String>,
    },
    ApiKeyTestFinished {
        provider: AiProviderPreset,
        result: Result<String, String>,
    },
    CacheCountUpdated(usize),
    ShowToast {
        rendered: RenderedOverlay,
        auto_hide_ms: Option<u32>,
    },
    OverlayReady {
        rendered: RenderedOverlay,
        summary: CaptureSummary,
        cache_entries: usize,
        from_manga: bool,
        source_hwnd: isize,
    },
    NoTextDetected {
        toast: Option<RenderedOverlay>,
        summary: CaptureSummary,
        cache_entries: usize,
        from_manga: bool,
    },
    WorkerError {
        message: String,
        toast: Option<RenderedOverlay>,
        duration_ms: u32,
        from_manga: bool,
    },
    Exit,
}

enum WorkerCommand {
    CaptureAndRender {
        delay_ms: u64,
        hint_source_hwnd: isize,
    },
    ProcessMangaFrame {
        captured: CapturedScreen,
    },
    CaptureRegionAndRender {
        region: SelectedRegion,
        hint_source_hwnd: isize,
    },
    SetProvider(AiProviderPreset),
    SetTone(TranslationTone),
    UpdateApiKey {
        provider: AiProviderPreset,
        key: String,
    },
    TestApiKey {
        provider: AiProviderPreset,
    },
    ClearCache,
    RenderToast {
        message: String,
        tone: ToastTone,
        auto_hide_ms: u32,
    },
    ReleaseCaches,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OverlayMode {
    Hidden,
    Toast,
    Capturing,
    Visible,
}

struct CaptureSummary {
    monitor_name: String,
    geometry: MonitorGeometry,
    ocr_tag: String,
    target_lang: String,
    tone: TranslationTone,
    word_count: usize,
    filtered_hud_blocks: usize,
    skipped_indonesian_blocks: usize,
    skipped_unchanged_blocks: usize,
    blocks: Vec<TranslatedBlockPair>,
    effective_provider: AiProviderPreset,
    fell_back_to_instant: bool,
    fallback_reason: Option<String>,
    cache_stats: BatchCacheStats,
    translate_error: Option<String>,
    capture_ms: f64,
    ocr_ms: f64,
    merge_ms: f64,
    translate_ms: f64,
    render_ms: f64,
    total_ms: f64,
}

struct AutoMangaShared {
    enabled: bool,
    paused: bool,
    scan_in_flight: bool,
    shutdown: bool,
    watch: AutoMangaWatch,
}

#[derive(Clone)]
struct AutoMangaController {
    inner: Arc<(Mutex<AutoMangaShared>, Condvar)>,
}

impl AutoMangaController {
    fn new() -> Self {
        Self {
            inner: Arc::new((
                Mutex::new(AutoMangaShared {
                    enabled: false,
                    paused: false,
                    scan_in_flight: false,
                    shutdown: false,
                    watch: AutoMangaWatch::new(),
                }),
                Condvar::new(),
            )),
        }
    }

    fn set_enabled(&self, enabled: bool) {
        let (lock, cv) = &*self.inner;
        if let Ok(mut shared) = lock.lock() {
            shared.enabled = enabled;
            shared.scan_in_flight = false;
            shared.watch.reset();
            cv.notify_all();
        }
    }

    fn set_paused(&self, paused: bool) {
        let (lock, cv) = &*self.inner;
        if let Ok(mut shared) = lock.lock() {
            shared.paused = paused;
            if paused {
                shared.watch.reset();
            }
            cv.notify_all();
        }
    }

    fn finish_scan(&self, overlay_visible: bool, translated_regions: Vec<ThumbRegion>) {
        let (lock, cv) = &*self.inner;
        if let Ok(mut shared) = lock.lock() {
            shared.scan_in_flight = false;
            shared.watch.mark_overlay_visible(overlay_visible);
            if overlay_visible {
                shared.watch.set_translated_regions(translated_regions);
            }
            cv.notify_all();
        }
    }

    fn shutdown(&self) {
        let (lock, cv) = &*self.inner;
        if let Ok(mut shared) = lock.lock() {
            shared.shutdown = true;
            shared.enabled = false;
            cv.notify_all();
        }
    }
}

fn spawn_auto_manga_watcher(
    controller: AutoMangaController,
    worker_tx: mpsc::Sender<WorkerCommand>,
    event_tx: mpsc::Sender<AppEvent>,
    waker: LoopWaker,
) -> thread::JoinHandle<()> {
    thread::Builder::new()
        .name("tlpack-manga-watcher".to_string())
        .spawn(move || {
            let epoch = Instant::now();
            let (lock, cv) = &*controller.inner;
            let mut last_external_fg: isize = 0;
            let mut screenshot_cooldown_until: Option<Instant> = None;

            loop {
                {
                    let mut shared = match lock.lock() {
                        Ok(g) => g,
                        Err(_) => break,
                    };

                    // Sleep indefinitely (0% CPU) whenever Auto Manga Mode is OFF or paused.
                    while !shared.shutdown
                        && (!shared.enabled || shared.paused || shared.scan_in_flight)
                    {
                        if !shared.enabled || shared.paused {
                            last_external_fg = 0;
                            screenshot_cooldown_until = None;
                        }
                        shared = match cv.wait(shared) {
                            Ok(g) => g,
                            Err(_) => return,
                        };
                    }
                    if shared.shutdown {
                        break;
                    }

                    // Wait ~250 ms between lightweight polls; wakes immediately on stop/shutdown.
                    let wait_res =
                        cv.wait_timeout(shared, Duration::from_millis(AUTO_MANGA_POLL_MS));
                    let shared = match wait_res {
                        Ok((g, _)) => g,
                        Err(_) => break,
                    };
                    if shared.shutdown {
                        break;
                    }
                    if !shared.enabled || shared.paused || shared.scan_in_flight {
                        if !shared.enabled || shared.paused {
                            last_external_fg = 0;
                            screenshot_cooldown_until = None;
                        }
                        continue;
                    }
                }

                // Skip scanning while the user is interacting with the TLPack Dashboard window.
                if capture::is_own_process_foreground() {
                    continue;
                }

                // Pause completely while any screenshot/snipping tool (Win+Shift+S, PrintScreen,
                // Snipping Tool, ShareX, Lightshot, Game Bar, etc.) is active so the overlay stays
                // 100% visible in screenshots and is never hidden or replaced by Snipping Tool UI.
                if capture::is_screenshot_or_system_overlay_foreground() {
                    screenshot_cooldown_until =
                        Some(Instant::now() + Duration::from_millis(900));
                    if let Ok(mut shared) = lock.lock() {
                        shared.watch.cancel_pending_hide();
                    }
                    continue;
                }
                if screenshot_cooldown_until.is_some_and(|until| Instant::now() < until) {
                    continue;
                }

                // If the user switched to a different foreground app (Alt+Tab), immediately hide
                // any stale overlay and start settling on the newly focused window.
                let current_fg = capture::current_foreground_hwnd_raw();
                if current_fg != 0 && last_external_fg != 0 && current_fg != last_external_fg {
                    last_external_fg = current_fg;
                    let hide_action = {
                        let mut shared = match lock.lock() {
                            Ok(g) => g,
                            Err(_) => break,
                        };
                        if shared.shutdown || !shared.enabled || shared.paused {
                            MangaAction::None
                        } else {
                            shared.watch.on_foreground_changed()
                        }
                    };
                    if hide_action == MangaAction::HideOverlay {
                        log_info!(
                            "Auto Manga Mode: foreground window changed (0x{:X}) -> hiding stale overlay.",
                            current_fg
                        );
                        let _ = event_tx.send(AppEvent::MangaHideOverlay);
                        waker.wake();
                    }
                    continue;
                }
                if current_fg != 0 {
                    last_external_fg = current_fg;
                }

                let captured = match capture::capture_active_monitor() {
                    Ok(frame) => frame,
                    Err(err) => {
                        log_warn!("Auto Manga capture tick failed: {err}");
                        continue;
                    }
                };

                // Re-check right after capture so a screenshot tool that opened mid-capture never
                // feeds its dimmed freeze-frame into AutoMangaWatch.
                if capture::is_screenshot_or_system_overlay_foreground() {
                    screenshot_cooldown_until =
                        Some(Instant::now() + Duration::from_millis(900));
                    if let Ok(mut shared) = lock.lock() {
                        shared.watch.cancel_pending_hide();
                    }
                    continue;
                }

                let Some(thumb) = downsample_rgba_to_grayscale(
                    &captured.rgba,
                    captured.width,
                    captured.height,
                    DEFAULT_THUMB_WIDTH,
                ) else {
                    continue;
                };

                let now_ms = epoch.elapsed().as_millis() as u64;
                let (action, diff_metrics, diff_bbox) = {
                    let mut shared = match lock.lock() {
                        Ok(g) => g,
                        Err(_) => break,
                    };
                    if shared.shutdown || !shared.enabled || shared.paused || shared.scan_in_flight
                    {
                        (MangaAction::None, None, None)
                    } else {
                        let (act, m, bbox) = shared.watch.on_frame_detailed(thumb, now_ms);
                        if act == MangaAction::TriggerScan {
                            shared.scan_in_flight = true;
                        }
                        (act, m, bbox)
                    }
                };

                match action {
                    MangaAction::None => {}
                    MangaAction::HideOverlay => {
                        if let Some(m) = diff_metrics {
                            log_info!(
                                "Auto Manga diff -> HideOverlay (mon={}, {}x{}, mean={:.4}, changed={:.4}, thumb_bbox={:?}).",
                                captured.monitor_name,
                                captured.width,
                                captured.height,
                                m.mean_abs_diff,
                                m.changed_pixel_ratio,
                                diff_bbox
                            );
                        }
                        let _ = event_tx.send(AppEvent::MangaHideOverlay);
                        waker.wake();
                    }
                    MangaAction::TriggerScan => {
                        log_info!("Auto Manga Mode: screen settled on new frame -> auto-scanning.");
                        if worker_tx
                            .send(WorkerCommand::ProcessMangaFrame { captured })
                            .is_err()
                        {
                            break;
                        }
                    }
                }
            }
        })
        .expect("failed to spawn tlpack-manga-watcher thread")
}

fn main() {
    let log_path = logger::init();
    enable_per_monitor_dpi_awareness();

    let args: Vec<String> = std::env::args().collect();

    if args.iter().any(|arg| arg == "--self-test") {
        log_info!(
            "=== TLPack v1.0 --self-test started (log: {}) ===",
            log_path.display()
        );
        match run_self_test() {
            Ok(()) => {
                log_info!("=== TLPack v1.0 --self-test PASSED ===");
                std::process::exit(0);
            }
            Err(err) => {
                log_error!("=== TLPack v1.0 --self-test FAILED: {err} ===");
                std::process::exit(1);
            }
        }
    }

    let start_in_background = args.iter().any(|arg| arg == "--background");

    log_info!(
        "=== TLPack v1.0 (EN->ID) starting (exe: {:?}, background={}, log: {}) ===",
        std::env::current_exe().ok(),
        start_in_background,
        log_path.display()
    );

    if let Err(err) = run(start_in_background) {
        log_error!("Fatal error: {err}");
        std::process::exit(1);
    }
}

fn run(start_in_background: bool) -> Result<(), String> {
    let _single_instance = match startup::SingleInstanceGuard::acquire() {
        Ok(guard) => guard,
        Err(err) => {
            log_warn!("Startup detected existing instance: {err}");
            if !start_in_background && overlay::notify_existing_instance_to_show_dashboard() {
                log_info!("Notified existing TLPack instance to open Dashboard.");
                return Ok(());
            }
            if !start_in_background {
                startup::show_already_running_notice();
            }
            return Ok(());
        }
    };

    let app_config = AppConfig::load();
    log_info!(
        "Config loaded (file_found={}, path={}, provider={}, tone={}, target_lang={}, cache_cap={}, groq_key={}, gemini_key={}).",
        app_config.loaded_from_file,
        app_config.config_path.display(),
        app_config.translate.provider.as_str(),
        app_config.translate.tone.as_str(),
        app_config.translate.target_lang,
        app_config.translate.cache_capacity,
        !app_config.groq.api_key.is_empty(),
        !app_config.gemini.api_key.is_empty()
    );

    // SAFETY: GetCurrentThreadId has no preconditions and always returns the calling thread ID.
    let main_thread_id = unsafe { GetCurrentThreadId() };
    MAIN_THREAD_ID.store(main_thread_id, Ordering::SeqCst);
    install_console_ctrl_handler();

    let message_host = MessageHostWindow::new()?;
    let waker = message_host.waker();
    let overlay_window = OverlayWindow::new()?;
    let region_selector = RegionSelectorWindow::new()?;

    let (event_tx, event_rx) = mpsc::channel::<AppEvent>();
    let (dashboard_tx, dashboard_rx) = mpsc::channel::<DashboardAction>();
    let (region_tx, region_rx) = mpsc::channel::<RegionSelectResult>();
    let (worker_tx, worker_rx) = mpsc::channel::<WorkerCommand>();

    let dashboard_window = DashboardWindow::new(dashboard_tx, waker.clone())?;

    let initial_master = true;
    let initial_auto_manga = false;
    let initial_startup = startup::is_startup_enabled();
    let initial_tone = app_config.translate.tone;
    let initial_provider = app_config.translate.provider;

    let hotkey_manager = GlobalHotKeyManager::new()
        .map_err(|e| format!("failed to initialize GlobalHotKeyManager: {e}"))?;
    let toggle_hotkey = HotKey::new(Some(Modifiers::ALT), Code::KeyT);
    let manga_hotkey = HotKey::new(Some(Modifiers::ALT), Code::KeyM);
    let region_candidates: [(&'static str, HotKey); 3] = [
        ("Alt+R", HotKey::new(Some(Modifiers::ALT), Code::KeyR)),
        ("Alt+Q", HotKey::new(Some(Modifiers::ALT), Code::KeyQ)),
        (
            "Ctrl+Alt+R",
            HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyR),
        ),
    ];
    let esc_hotkey = HotKey::new(None, Code::Escape);

    let toggle_hotkey_id = toggle_hotkey.id();
    let manga_hotkey_id = manga_hotkey.id();
    let region_candidate_ids: [u32; 3] = region_candidates.map(|(_, hk)| hk.id());
    let esc_hotkey_id = esc_hotkey.id();

    let mut toggle_registered = false;
    match hotkey_manager.register(toggle_hotkey) {
        Ok(()) => toggle_registered = true,
        Err(err) => log_warn!("Could not register Alt+T ({err})."),
    }
    let mut manga_registered = false;
    match hotkey_manager.register(manga_hotkey) {
        Ok(()) => manga_registered = true,
        Err(err) => log_warn!("Could not register Alt+M ({err})."),
    }
    let mut active_region_hotkey = None;
    for (label, hk) in region_candidates {
        match hotkey_manager.register(hk) {
            Ok(()) => {
                if label != "Alt+R" {
                    log_info!("Region Select fallback hotkey registered: {label}.");
                }
                active_region_hotkey = Some((label, hk));
                break;
            }
            Err(err) => {
                log_warn!(
                    "Region Select hotkey '{label}' already claimed by another app ({err}); trying next fallback."
                );
            }
        }
    }

    let region_label = active_region_hotkey
        .map(|(label, _)| label)
        .unwrap_or("Alt+R");

    let tray_handle = tray::create_tray(
        initial_master,
        initial_auto_manga,
        initial_startup,
        initial_tone,
        initial_provider,
        region_label,
    )?;

    let open_dashboard_id = tray_handle.open_dashboard_id.clone();
    let scan_menu_id = tray_handle.scan_menu_id.clone();
    let scan_region_id = tray_handle.scan_region_id.clone();
    let auto_manga_id = tray_handle.auto_manga_id.clone();
    let master_enabled_id = tray_handle.master_enabled_id.clone();
    let tone_casual_id = tray_handle.tone_casual_id.clone();
    let tone_polished_id = tray_handle.tone_polished_id.clone();
    let provider_instant_id = tray_handle.provider_instant_id.clone();
    let provider_groq_id = tray_handle.provider_groq_id.clone();
    let provider_gemini_id = tray_handle.provider_gemini_id.clone();
    let clear_cache_id = tray_handle.clear_cache_id.clone();
    let check_update_id = tray_handle.check_update_id.clone();
    let startup_menu_id = tray_handle.startup_menu_id.clone();
    let exit_menu_id = tray_handle.exit_menu_id.clone();

    let manga_controller = AutoMangaController::new();
    let worker_handle = spawn_pipeline_worker(
        app_config.clone(),
        worker_rx,
        event_tx.clone(),
        waker.clone(),
        manga_controller.clone(),
    );
    let manga_handle = spawn_auto_manga_watcher(
        manga_controller.clone(),
        worker_tx.clone(),
        event_tx.clone(),
        waker.clone(),
    );

    // Left-click on System Tray icon opens the Dark Mode Dashboard immediately.
    {
        let event_tx = event_tx.clone();
        let waker = waker.clone();
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let _ = event_tx.send(AppEvent::OpenDashboard);
                waker.wake();
            }
        }));
    }

    {
        let event_tx = event_tx.clone();
        let waker = waker.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            if event.id == open_dashboard_id {
                let _ = event_tx.send(AppEvent::OpenDashboard);
                waker.wake();
            } else if event.id == scan_menu_id {
                log_info!("Tray menu clicked: Scan Layar Sekarang (Alt+T)");
                let _ = event_tx.send(AppEvent::TrayScanClicked);
                waker.wake();
            } else if event.id == scan_region_id {
                log_info!("Tray menu clicked: Scan Area Game");
                let _ = event_tx.send(AppEvent::TrayRegionScanClicked);
                waker.wake();
            } else if event.id == auto_manga_id {
                log_info!("Tray menu clicked: Auto Manga Mode (Alt+M)");
                let _ = event_tx.send(AppEvent::TrayToggleAutoManga);
                waker.wake();
            } else if event.id == master_enabled_id {
                log_info!("Tray menu clicked: Aktifkan Translator");
                let _ = event_tx.send(AppEvent::TrayToggleMaster);
                waker.wake();
            } else if event.id == tone_casual_id {
                log_info!("Tray menu clicked: Gaya: Santai (Manga & Game)");
                let _ = event_tx.send(AppEvent::TrayToneSelected(TranslationTone::Casual));
                waker.wake();
            } else if event.id == tone_polished_id {
                log_info!("Tray menu clicked: Gaya: Rapi (Artikel)");
                let _ = event_tx.send(AppEvent::TrayToneSelected(TranslationTone::Polished));
                waker.wake();
            } else if event.id == provider_instant_id {
                log_info!("Tray menu clicked: Mesin: Instan (Gratis)");
                let _ = event_tx.send(AppEvent::TrayProviderSelected(AiProviderPreset::Instant));
                waker.wake();
            } else if event.id == provider_groq_id {
                log_info!("Tray menu clicked: Mesin: AI Groq (Gratis)");
                let _ = event_tx.send(AppEvent::TrayProviderSelected(AiProviderPreset::Groq));
                waker.wake();
            } else if event.id == provider_gemini_id {
                log_info!("Tray menu clicked: Mesin: AI Gemini (Gratis)");
                let _ = event_tx.send(AppEvent::TrayProviderSelected(AiProviderPreset::Gemini));
                waker.wake();
            } else if event.id == clear_cache_id {
                log_info!("Tray menu clicked: Hapus Cache Terjemahan");
                let _ = event_tx.send(AppEvent::TrayClearCache);
                waker.wake();
            } else if event.id == check_update_id {
                log_info!("Tray menu clicked: Cek Update");
                let _ = event_tx.send(AppEvent::TrayCheckForUpdates);
                waker.wake();
            } else if event.id == startup_menu_id {
                log_info!("Tray menu clicked: Run at Windows Startup");
                let _ = event_tx.send(AppEvent::TrayStartupToggled);
                waker.wake();
            } else if event.id == exit_menu_id {
                log_info!("Tray menu clicked: Exit");
                let _ = event_tx.send(AppEvent::Exit);
                waker.wake();
                post_quit(main_thread_id);
            }
        })));
    }

    {
        let event_tx = event_tx.clone();
        let waker = waker.clone();
        GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
            if event.state != HotKeyState::Pressed {
                return;
            }
            if event.id == toggle_hotkey_id {
                log_info!("Global hotkey pressed: Alt+T");
                let _ = event_tx.send(AppEvent::ToggleHotkey);
                waker.wake();
            } else if event.id == manga_hotkey_id {
                log_info!("Global hotkey pressed: Alt+M");
                let _ = event_tx.send(AppEvent::ToggleAutoMangaHotkey);
                waker.wake();
            } else if region_candidate_ids.contains(&event.id) {
                log_info!("Global hotkey pressed: Region Select");
                let _ = event_tx.send(AppEvent::StartRegionSelectHotkey);
                waker.wake();
            } else if event.id == esc_hotkey_id {
                log_info!("Global hotkey pressed: Esc");
                let _ = event_tx.send(AppEvent::EscapeHotkey);
                waker.wake();
            }
        }));
    }

    let mut state = AppState {
        mode: OverlayMode::Hidden,
        master_enabled: initial_master,
        auto_manga_enabled: initial_auto_manga,
        app_config,
        ai_status: AiStatusMessage::None,
        update_state: UpdateBannerState::Idle,
        available_update: None,
        cache_entries: 0,
        startup_enabled: initial_startup,
        overlay_source_hwnd: 0,
        pending_region_source_hwnd: 0,
        overlay_from_manga: false,
        overlay_shown_at: None,
        overlay_screen_boxes: Vec::new(),
        mouse_click_hook: MouseClickDismissHook::new(),
        overlay: overlay_window,
        dashboard: dashboard_window,
        region_selector,
        message_host,
        tray_handle,
        hotkey_manager,
        toggle_hotkey,
        manga_hotkey,
        region_candidates,
        active_region_hotkey,
        esc_hotkey,
        toggle_registered,
        manga_registered,
        esc_registered: false,
        worker_tx,
        event_tx: event_tx.clone(),
        region_tx,
        waker,
        manga_controller: manga_controller.clone(),
        main_thread_id,
    };

    log_info!(
        "TLPack v{} ready (EN->ID | provider={}, tone={}, startup={}, background={}, hotkeys=[T:{}, M:{}, Region:{}], ocr_packs={:?}).",
        env!("CARGO_PKG_VERSION"),
        state.app_config.translate.provider.as_str(),
        state.app_config.translate.tone.as_str(),
        initial_startup,
        start_in_background,
        state.toggle_registered,
        state.manga_registered,
        state.region_hotkey_label(),
        ocr::available_language_tags()
    );

    if !start_in_background {
        state.open_dashboard();
    }

    // Perform a lightweight silent background update check (~2 KB JSON) shortly after startup.
    state.spawn_update_check(false);

    // Zero-polling native Win32 message loop (0% CPU at idle).
    let mut msg = MSG::default();
    let mut should_exit = false;
    while !should_exit {
        // SAFETY: Standard Win32 thread message loop for dashboard, tray, hotkeys, timers, overlay.
        let status = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if status.0 <= 0 {
            break;
        }

        if msg.hwnd == state.message_host.hwnd() {
            if msg.message == WM_TIMER {
                if msg.wParam.0 == TIMER_TOAST_HIDE {
                    state.on_toast_timer();
                } else if msg.wParam.0 == TIMER_FOREGROUND_WATCH {
                    state.on_foreground_watch_timer();
                }
            } else if msg.message == WM_APP_SHOW_DASHBOARD {
                state.open_dashboard();
            } else if msg.message == WM_APP_MOUSE_CLICK {
                let click_x = msg.wParam.0 as i32;
                let click_y = msg.lParam.0 as i32;
                state.on_global_mouse_click(click_x, click_y);
            }
        }

        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        while let Ok(action) = dashboard_rx.try_recv() {
            state.handle_dashboard_action(action);
        }

        while let Ok(res) = region_rx.try_recv() {
            state.handle_region_select_result(res);
        }

        while let Ok(event) = event_rx.try_recv() {
            if state.handle_event(event) {
                should_exit = true;
                break;
            }
        }
    }

    // Tear down all windows, hotkeys, watcher, and worker cleanly.
    MenuEvent::set_event_handler(None);
    manga_controller.shutdown();
    state.hide_overlay_and_release();
    state.region_selector.close();
    state.dashboard.hide();
    state.unregister_primary_hotkeys();

    drop(state);
    drop(event_tx);

    if let Err(err) = manga_handle.join() {
        log_error!("Auto Manga watcher thread panicked: {err:?}");
    }
    if let Err(err) = worker_handle.join() {
        log_error!("Pipeline worker thread panicked: {err:?}");
    }

    log_info!("TLPack shutdown complete.");
    Ok(())
}

struct AppState {
    mode: OverlayMode,
    master_enabled: bool,
    auto_manga_enabled: bool,
    app_config: AppConfig,
    ai_status: AiStatusMessage,
    update_state: UpdateBannerState,
    available_update: Option<ReleaseInfo>,
    cache_entries: usize,
    startup_enabled: bool,
    overlay_source_hwnd: isize,
    pending_region_source_hwnd: isize,
    overlay_from_manga: bool,
    overlay_shown_at: Option<Instant>,
    overlay_screen_boxes: Vec<(f32, f32, f32, f32)>,
    mouse_click_hook: MouseClickDismissHook,
    overlay: OverlayWindow,
    dashboard: DashboardWindow,
    region_selector: RegionSelectorWindow,
    message_host: MessageHostWindow,
    tray_handle: tray::TrayHandle,
    hotkey_manager: GlobalHotKeyManager,
    toggle_hotkey: HotKey,
    manga_hotkey: HotKey,
    region_candidates: [(&'static str, HotKey); 3],
    active_region_hotkey: Option<(&'static str, HotKey)>,
    esc_hotkey: HotKey,
    toggle_registered: bool,
    manga_registered: bool,
    esc_registered: bool,
    worker_tx: mpsc::Sender<WorkerCommand>,
    event_tx: mpsc::Sender<AppEvent>,
    region_tx: mpsc::Sender<RegionSelectResult>,
    waker: LoopWaker,
    manga_controller: AutoMangaController,
    main_thread_id: u32,
}

impl AppState {
    fn region_hotkey_label(&self) -> &'static str {
        self.active_region_hotkey
            .map(|(label, _)| label)
            .unwrap_or("Alt+R")
    }

    fn snapshot(&self) -> DashboardSnapshot {
        let provider = self.app_config.translate.provider;
        DashboardSnapshot {
            master_enabled: self.master_enabled,
            auto_manga_enabled: self.auto_manga_enabled,
            tone: self.app_config.translate.tone,
            provider,
            active_api_key: self.app_config.api_key_for(provider).to_string(),
            active_model: self.app_config.model_for(provider).to_string(),
            ai_status: self.ai_status.clone(),
            update_state: self.update_state.clone(),
            cache_entries: self.cache_entries,
            startup_enabled: self.startup_enabled,
            region_hotkey_label: self.region_hotkey_label(),
        }
    }

    fn refresh_dashboard(&mut self) {
        if self.dashboard.is_visible() {
            let snap = self.snapshot();
            self.dashboard.update(snap);
        }
    }

    fn open_dashboard(&mut self) {
        self.startup_enabled = startup::is_startup_enabled();
        self.tray_handle.set_startup_checked(self.startup_enabled);
        let geom = capture::active_monitor_geometry().unwrap_or(MonitorGeometry {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            scale_factor: 1.0,
        });
        let snap = self.snapshot();
        if let Err(err) = self.dashboard.show(snap, geom) {
            log_error!("Failed to open Dashboard window: {err}");
        } else {
            log_info!("Dashboard window opened.");
        }
    }

    fn register_primary_hotkeys(&mut self) {
        if !self.toggle_registered {
            match self.hotkey_manager.register(self.toggle_hotkey) {
                Ok(()) => self.toggle_registered = true,
                Err(err) => log_warn!("Could not register Alt+T ({err})."),
            }
        }
        if !self.manga_registered {
            match self.hotkey_manager.register(self.manga_hotkey) {
                Ok(()) => self.manga_registered = true,
                Err(err) => log_warn!("Could not register Alt+M ({err})."),
            }
        }
        if self.active_region_hotkey.is_none() {
            for (label, hk) in self.region_candidates {
                match self.hotkey_manager.register(hk) {
                    Ok(()) => {
                        if label != "Alt+R" {
                            log_info!("Region Select fallback hotkey registered: {label}.");
                        }
                        self.active_region_hotkey = Some((label, hk));
                        break;
                    }
                    Err(err) => {
                        log_warn!(
                            "Region Select hotkey '{label}' already claimed by another app ({err}); trying next fallback."
                        );
                    }
                }
            }
        }
    }

    fn unregister_primary_hotkeys(&mut self) {
        if self.toggle_registered {
            let _ = self.hotkey_manager.unregister(self.toggle_hotkey);
            self.toggle_registered = false;
        }
        if self.manga_registered {
            let _ = self.hotkey_manager.unregister(self.manga_hotkey);
            self.manga_registered = false;
        }
        if let Some((_, hk)) = self.active_region_hotkey.take() {
            let _ = self.hotkey_manager.unregister(hk);
        }
    }

    fn on_toast_timer(&mut self) {
        self.message_host.cancel_toast_timer();
        if self.mode == OverlayMode::Toast {
            self.hide_overlay_and_release();
        }
    }

    /// Click-outside-to-dismiss for manual overlays (`Alt+T` / `Alt+Q` / Tray Scan): left-clicking
    /// or right-clicking anywhere outside the translated boxes immediately hides the overlay while
    /// letting the click pass straight through to the underlying app/game.
    fn on_global_mouse_click(&mut self, click_x: i32, click_y: i32) {
        if self.mode != OverlayMode::Visible || self.overlay_from_manga {
            return;
        }
        // Brief grace period right after showing so a trailing click never dismisses immediately.
        if self
            .overlay_shown_at
            .is_some_and(|t| t.elapsed() < Duration::from_millis(180))
        {
            return;
        }
        // Keep overlay intact while clicking/dragging in Snipping Tool or TLPack's Dashboard.
        if capture::is_own_process_foreground()
            || capture::is_screenshot_or_system_overlay_foreground()
            || capture::is_point_over_screenshot_or_own_window(click_x, click_y)
        {
            return;
        }
        if !overlay::is_point_inside_any_screen_box(click_x, click_y, &self.overlay_screen_boxes) {
            log_info!(
                "Manual overlay dismissed via mouse click outside boxes at ({click_x}, {click_y})."
            );
            self.hide_overlay_and_release();
        }
    }

    /// Anti-Ghost Overlay check: fires every ~250 ms ONLY while a manual overlay is visible.
    /// Automatically hides the overlay when the user switches to a different foreground app
    /// (exempting TLPack's own windows and screenshot/snipping tools).
    fn on_foreground_watch_timer(&mut self) {
        if self.mode != OverlayMode::Visible || self.auto_manga_enabled {
            self.message_host.cancel_foreground_watch_timer();
            return;
        }

        if capture::is_own_process_foreground()
            || capture::is_screenshot_or_system_overlay_foreground()
        {
            return;
        }

        let current_fg = capture::current_foreground_hwnd_raw();
        if current_fg == 0 {
            return;
        }

        if self.overlay_source_hwnd == 0 {
            // Adopt the first external foreground window if the scan originated from Dashboard/Tray.
            self.overlay_source_hwnd = current_fg;
            return;
        }

        if current_fg != self.overlay_source_hwnd {
            log_info!(
                "Foreground window changed (0x{:X} -> 0x{:X}) -> auto-hid manual overlay (anti-ghost).",
                self.overlay_source_hwnd,
                current_fg
            );
            self.hide_overlay_and_release();
        }
    }

    fn persist_config(&self) {
        if let Err(err) = self.app_config.save() {
            log_warn!("Could not save config.json: {err}");
        }
    }

    fn set_master_enabled(&mut self, enabled: bool) {
        if self.master_enabled == enabled {
            return;
        }
        self.master_enabled = enabled;
        self.tray_handle.set_master_enabled(enabled);

        if enabled {
            self.register_primary_hotkeys();
            if self.auto_manga_enabled {
                self.manga_controller.set_enabled(true);
            }
            log_info!("Master Translator switch: ON.");
            self.send_toast_if_idle("Translator Aktif", ToastTone::Info, STATUS_TOAST_DURATION_MS);
        } else {
            self.unregister_primary_hotkeys();
            self.manga_controller.set_enabled(false);
            self.region_selector.close();
            self.hide_overlay_and_release();
            log_info!("Master Translator switch: OFF (hotkeys paused, Auto Manga halted).");
            self.send_toast_if_idle(
                "Translator Dijeda (OFF)",
                ToastTone::Warning,
                STATUS_TOAST_DURATION_MS,
            );
        }
        self.refresh_dashboard();
    }

    fn set_auto_manga_enabled(&mut self, enabled: bool) {
        if enabled && !self.master_enabled {
            self.send_toast_if_idle(
                "Nyalakan Translator terlebih dahulu",
                ToastTone::Warning,
                STATUS_TOAST_DURATION_MS,
            );
            return;
        }
        if self.auto_manga_enabled == enabled {
            return;
        }
        self.auto_manga_enabled = enabled;
        self.tray_handle.set_auto_manga_enabled(enabled);
        self.manga_controller.set_enabled(enabled);

        if enabled {
            self.message_host.cancel_foreground_watch_timer();
            log_info!(
                "Auto Manga Mode: ON (polling 250 ms, debounce 480 ms, display_affinity=WDA_NONE [screenshot-friendly])."
            );
            self.send_toast_if_idle(
                "Auto Manga Mode: AKTIF (Alt+M)",
                ToastTone::Info,
                STATUS_TOAST_DURATION_MS,
            );
        } else {
            log_info!("Auto Manga Mode: OFF (0% CPU, display_affinity=WDA_NONE).");
            self.hide_overlay_and_release();
            self.send_toast_if_idle(
                "Auto Manga Mode: NONAKTIF",
                ToastTone::Info,
                STATUS_TOAST_DURATION_MS,
            );
        }
        self.refresh_dashboard();
    }

    fn select_tone(&mut self, tone: TranslationTone) {
        if self.app_config.translate.tone == tone {
            return;
        }
        self.app_config.translate.tone = tone;
        self.tray_handle.set_tone(tone);
        self.persist_config();
        let _ = self.worker_tx.send(WorkerCommand::SetTone(tone));
        log_info!("Translation tone switched to: {} ({})", tone.display_name(), tone.as_str());
        self.refresh_dashboard();

        if !self.dashboard.is_visible() {
            self.send_toast_if_idle(
                &format!("Gaya: {}", tone.display_name()),
                ToastTone::Info,
                STATUS_TOAST_DURATION_MS,
            );
        }
    }

    fn select_provider(&mut self, provider: AiProviderPreset) {
        if self.app_config.translate.provider == provider {
            return;
        }
        self.app_config.translate.provider = provider;
        self.app_config.translate.mode = provider.translate_mode();
        self.ai_status = AiStatusMessage::None;
        self.tray_handle.set_provider(provider);
        self.persist_config();
        let _ = self.worker_tx.send(WorkerCommand::SetProvider(provider));
        log_info!(
            "Translation engine switched to: {} (key_configured={})",
            provider.display_name(),
            !self.app_config.api_key_for(provider).is_empty()
        );
        self.refresh_dashboard();

        if !self.dashboard.is_visible() {
            let has_key = !self.app_config.api_key_for(provider).is_empty();
            let (msg, tone) = match provider {
                AiProviderPreset::Instant => ("Mesin: Instan (Gratis)".to_string(), ToastTone::Info),
                _ if has_key => (format!("Mesin: {}", provider.display_name()), ToastTone::Info),
                _ => (
                    format!(
                        "{}: Key belum ditempel (fallback Instan)",
                        provider.display_name()
                    ),
                    ToastTone::Warning,
                ),
            };
            self.send_toast_if_idle(&msg, tone, STATUS_TOAST_DURATION_MS);
        }
    }

    fn open_free_api_key_console(&mut self) {
        let provider = self.app_config.translate.provider;
        let Some(url) = provider.console_url() else {
            return;
        };
        match system_ui::open_url_in_browser(url) {
            Ok(()) => {
                log_info!("Opened {} free API key console in browser: {url}", provider.as_str());
                self.ai_status = AiStatusMessage::Success(
                    "Browser dibuka — salin API key lalu klik 'Tempel API Key'.".to_string(),
                );
            }
            Err(err) => {
                log_error!("Failed to open API key console '{url}': {err}");
                self.ai_status = AiStatusMessage::Error(err);
            }
        }
        self.refresh_dashboard();
    }

    fn paste_api_key_from_clipboard(&mut self) {
        let provider = self.app_config.translate.provider;
        if !provider.is_ai() {
            return;
        }
        match system_ui::read_cleaned_clipboard_api_key() {
            Ok(key) => {
                let masked = mask_api_key(&key);
                self.app_config.set_api_key(provider, key.clone());
                self.persist_config();
                let _ = self.worker_tx.send(WorkerCommand::UpdateApiKey {
                    provider,
                    key,
                });
                log_info!(
                    "Saved {} API key from clipboard ({masked}).",
                    provider.display_name()
                );
                self.ai_status = AiStatusMessage::Success(format!(
                    "Key {masked} tersimpan! Klik 'Tes Key' untuk mencoba."
                ));
            }
            Err(err) => {
                log_warn!("Clipboard API key paste rejected: {err}");
                self.ai_status = AiStatusMessage::Error(err);
            }
        }
        self.refresh_dashboard();
    }

    fn start_api_key_test(&mut self) {
        let provider = self.app_config.translate.provider;
        if !provider.is_ai() {
            return;
        }
        if self.app_config.api_key_for(provider).is_empty() {
            self.ai_status = AiStatusMessage::Error(
                "API key belum ditempel. Klik 'Ambil Key Gratis' lalu 'Tempel API Key'."
                    .to_string(),
            );
            self.refresh_dashboard();
            return;
        }
        self.ai_status = AiStatusMessage::Testing;
        self.refresh_dashboard();
        let _ = self.worker_tx.send(WorkerCommand::TestApiKey { provider });
    }

    fn start_region_select(&mut self, hide_dashboard_first: bool) {
        if !self.master_enabled {
            return;
        }
        if self.region_selector.is_active() {
            return;
        }

        if hide_dashboard_first && self.dashboard.is_visible() {
            self.dashboard.hide();
        }
        self.hide_overlay_and_release();
        self.manga_controller.set_paused(true);

        // Snapshot foreground app HWND before opening the Region Select overlay.
        self.pending_region_source_hwnd = if capture::is_own_process_foreground() {
            0
        } else {
            capture::current_foreground_hwnd_raw()
        };

        let geom = match capture::active_monitor_geometry() {
            Ok(g) => g,
            Err(err) => {
                log_error!("Could not query monitor for Region Select: {err}");
                self.pending_region_source_hwnd = 0;
                self.manga_controller.set_paused(false);
                return;
            }
        };

        if let Err(err) = self
            .region_selector
            .start(geom, self.region_tx.clone(), self.waker.clone())
        {
            log_error!("Failed to open Region Select window: {err}");
            self.pending_region_source_hwnd = 0;
            self.manga_controller.set_paused(false);
        } else {
            log_info!(
                "Region Select started on monitor {}x{} at ({},{}) [source_hwnd=0x{:X}].",
                geom.width,
                geom.height,
                geom.x,
                geom.y,
                self.pending_region_source_hwnd
            );
        }
    }

    fn handle_region_select_result(&mut self, result: RegionSelectResult) {
        // Close immediately so the dim overlay disappears before screen capture.
        self.region_selector.close();
        self.manga_controller.set_paused(false);
        let hint_source_hwnd = self.pending_region_source_hwnd;
        self.pending_region_source_hwnd = 0;

        match result {
            RegionSelectResult::Cancelled => {
                log_info!("Region Select cancelled.");
            }
            RegionSelectResult::Selected(region) => {
                log_info!(
                    "Region Selected: ({}, {}) {}x{} on monitor ({}, {}).",
                    region.x,
                    region.y,
                    region.width,
                    region.height,
                    region.monitor.x,
                    region.monitor.y
                );
                self.mode = OverlayMode::Capturing;
                let _ = self.worker_tx.send(WorkerCommand::CaptureRegionAndRender {
                    region,
                    hint_source_hwnd,
                });
            }
        }
    }

    fn toggle_startup(&mut self) {
        let desired = !startup::is_startup_enabled();
        match startup::set_startup_enabled(desired) {
            Ok(actual) => {
                self.startup_enabled = actual;
                self.tray_handle.set_startup_checked(actual);
                self.refresh_dashboard();
                log_info!("Run at Windows Startup updated: enabled={actual} (--background)");
                if !self.dashboard.is_visible() {
                    let msg = if actual {
                        "Startup Windows: Aktif"
                    } else {
                        "Startup Windows: Nonaktif"
                    };
                    self.send_toast_if_idle(msg, ToastTone::Info, STATUS_TOAST_DURATION_MS);
                }
            }
            Err(err) => {
                log_error!("Failed to toggle Run at Windows Startup: {err}");
                self.startup_enabled = startup::is_startup_enabled();
                self.tray_handle.set_startup_checked(self.startup_enabled);
                self.refresh_dashboard();
                self.send_toast_if_idle(
                    &format!("Gagal ubah Startup: {err}"),
                    ToastTone::Error,
                    ERROR_TOAST_DURATION_MS,
                );
            }
        }
    }

    fn send_toast_if_idle(&self, message: &str, tone: ToastTone, duration_ms: u32) {
        if self.mode == OverlayMode::Hidden || self.mode == OverlayMode::Toast {
            let _ = self.worker_tx.send(WorkerCommand::RenderToast {
                message: message.to_string(),
                tone,
                auto_hide_ms: duration_ms,
            });
        }
    }

    fn handle_dashboard_action(&mut self, action: DashboardAction) {
        match action {
            DashboardAction::ToggleMaster => self.set_master_enabled(!self.master_enabled),
            DashboardAction::ToggleAutoManga => {
                self.set_auto_manga_enabled(!self.auto_manga_enabled)
            }
            DashboardAction::ScanScreen => {
                // Hide Dashboard briefly so the user translates the window behind it, not TLPack itself.
                self.dashboard.hide();
                self.handle_scan_toggle(TRAY_MENU_DISMISS_DELAY_MS, "Dashboard");
            }
            DashboardAction::ScanRegion => {
                self.start_region_select(true);
            }
            DashboardAction::SelectTone(tone) => self.select_tone(tone),
            DashboardAction::SelectProvider(provider) => self.select_provider(provider),
            DashboardAction::GetFreeApiKey => self.open_free_api_key_console(),
            DashboardAction::PasteApiKeyFromClipboard => self.paste_api_key_from_clipboard(),
            DashboardAction::TestApiKey => self.start_api_key_test(),
            DashboardAction::ClearCache => {
                let _ = self.worker_tx.send(WorkerCommand::ClearCache);
            }
            DashboardAction::ToggleStartup => self.toggle_startup(),
            DashboardAction::CheckForUpdates => self.spawn_update_check(true),
            DashboardAction::InstallUpdate => self.start_install_update(),
            DashboardAction::ClosedToTray => {
                self.dashboard.hide();
                log_info!("Dashboard hidden to System Tray (UI buffers freed).");
            }
        }
    }

    /// Returns `true` when the application should exit.
    fn handle_event(&mut self, event: AppEvent) -> bool {
        match event {
            AppEvent::OpenDashboard => self.open_dashboard(),
            AppEvent::ToggleHotkey => {
                if self.master_enabled {
                    self.handle_scan_toggle(0, "Alt+T");
                }
            }
            AppEvent::ToggleAutoMangaHotkey => {
                if self.master_enabled {
                    self.set_auto_manga_enabled(!self.auto_manga_enabled);
                }
            }
            AppEvent::StartRegionSelectHotkey => {
                if self.master_enabled {
                    self.start_region_select(false);
                }
            }
            AppEvent::TrayScanClicked => {
                if self.master_enabled {
                    self.handle_scan_toggle(TRAY_MENU_DISMISS_DELAY_MS, "Tray Menu");
                }
            }
            AppEvent::TrayRegionScanClicked => {
                if self.master_enabled {
                    self.start_region_select(false);
                }
            }
            AppEvent::TrayToggleAutoManga => {
                self.set_auto_manga_enabled(!self.auto_manga_enabled);
            }
            AppEvent::TrayToggleMaster => {
                self.set_master_enabled(!self.master_enabled);
            }
            AppEvent::TrayToneSelected(tone) => self.select_tone(tone),
            AppEvent::TrayProviderSelected(provider) => self.select_provider(provider),
            AppEvent::TrayClearCache => {
                let _ = self.worker_tx.send(WorkerCommand::ClearCache);
            }
            AppEvent::TrayCheckForUpdates => {
                self.open_dashboard();
                self.spawn_update_check(true);
            }
            AppEvent::TrayStartupToggled => self.toggle_startup(),
            AppEvent::UpdateCheckFinished { manual, result } => match result {
                Ok(Some(info)) => {
                    log_info!(
                        "Update available: {} -> {} ({}, {})",
                        env!("CARGO_PKG_VERSION"),
                        info.tag_name,
                        info.asset_name,
                        info.size_mb_label()
                    );
                    self.available_update = Some(info.clone());
                    self.update_state = UpdateBannerState::Available(info.clone());
                    self.refresh_dashboard();
                    if !self.dashboard.is_visible() {
                        self.send_toast_if_idle(
                            &format!(
                                "Update TLPack v{} tersedia — klik tray untuk pasang",
                                info.version.display_string()
                            ),
                            ToastTone::Info,
                            WARNING_TOAST_DURATION_MS,
                        );
                    }
                }
                Ok(None) => {
                    log_info!(
                        "Update check complete: TLPack v{} is up to date.",
                        env!("CARGO_PKG_VERSION")
                    );
                    self.available_update = None;
                    if manual {
                        self.update_state = UpdateBannerState::UpToDate;
                        self.refresh_dashboard();
                    }
                }
                Err(err) => {
                    log_warn!("Update check failed (manual={manual}): {err}");
                    if manual {
                        self.update_state = UpdateBannerState::Error(truncate_toast_error(&err));
                        self.refresh_dashboard();
                    }
                }
            },
            AppEvent::UpdateDownloadProgress { version, percent } => {
                self.update_state = if percent >= 100 {
                    UpdateBannerState::Installing { version }
                } else {
                    UpdateBannerState::Downloading { version, percent }
                };
                self.refresh_dashboard();
            }
            AppEvent::UpdateInstallResult { version, result } => match result {
                Ok(()) => {
                    log_info!("Update v{version} launched cleanly — exiting current TLPack instance.");
                    self.hide_overlay_and_release();
                    self.dashboard.hide();
                    post_quit(self.main_thread_id);
                    return true;
                }
                Err(err) => {
                    log_error!("Update v{version} install failed: {err}");
                    self.update_state = UpdateBannerState::Error(truncate_toast_error(&err));
                    self.refresh_dashboard();
                }
            },
            AppEvent::EscapeHotkey => {
                if self.mode == OverlayMode::Visible {
                    self.hide_overlay_and_release();
                    log_info!("Overlay hidden via Esc (buffers freed, Esc released).");
                }
            }
            AppEvent::MangaHideOverlay => {
                if self.mode == OverlayMode::Visible {
                    self.hide_overlay_and_release();
                    log_info!("Auto Manga Mode: screen scrolled -> hid stale overlay.");
                }
            }
            AppEvent::ApiKeyTestFinished { provider, result } => {
                if provider == self.app_config.translate.provider {
                    match result {
                        Ok(sample_out) => {
                            log_info!(
                                "{} API key test succeeded: \"{}\"",
                                provider.display_name(),
                                sample_out
                            );
                            self.ai_status = AiStatusMessage::Success(format!(
                                "Aktif! Hasil: \"{sample_out}\""
                            ));
                        }
                        Err(err) => {
                            log_warn!("{} API key test failed: {err}", provider.display_name());
                            self.ai_status =
                                AiStatusMessage::Error(format!("Tes gagal: {err}"));
                        }
                    }
                    self.refresh_dashboard();
                }
            }
            AppEvent::CacheCountUpdated(count) => {
                self.cache_entries = count;
                self.refresh_dashboard();
            }
            AppEvent::ShowToast {
                rendered,
                auto_hide_ms,
            } => {
                if self.mode == OverlayMode::Visible {
                    drop(rendered);
                    return false;
                }
                self.message_host.cancel_toast_timer();
                if let Err(err) = self.overlay.show(&rendered) {
                    log_error!("Failed to display status toast: {err}");
                    self.overlay.hide();
                    if self.mode == OverlayMode::Toast {
                        self.mode = OverlayMode::Hidden;
                    }
                } else if let Some(ms) = auto_hide_ms {
                    self.mode = OverlayMode::Toast;
                    self.message_host.set_toast_timer(ms);
                }
                drop(rendered);
            }
            AppEvent::OverlayReady {
                mut rendered,
                summary,
                cache_entries,
                from_manga,
                source_hwnd,
            } => {
                if self.cache_entries != cache_entries {
                    self.cache_entries = cache_entries;
                    self.refresh_dashboard();
                }
                log_capture_summary(&summary);

                if !from_manga && self.mode != OverlayMode::Capturing {
                    drop(rendered);
                    let _ = self.worker_tx.send(WorkerCommand::ReleaseCaches);
                    return false;
                }
                if from_manga && (!self.auto_manga_enabled || !self.master_enabled) {
                    drop(rendered);
                    self.manga_controller.finish_scan(false, Vec::new());
                    return false;
                }

                // If the user already switched to a different window while manual translation was
                // in flight (excluding TLPack itself and screenshot tools), skip presenting a
                // ghost overlay altogether!
                if !from_manga
                    && source_hwnd != 0
                    && !capture::is_own_process_foreground()
                    && !capture::is_screenshot_or_system_overlay_foreground()
                {
                    let now_fg = capture::current_foreground_hwnd_raw();
                    if now_fg != 0 && now_fg != source_hwnd {
                        log_info!(
                            "User switched windows during translation (0x{:X} -> 0x{:X}) -> skipped stale overlay (anti-ghost).",
                            source_hwnd,
                            now_fg
                        );
                        drop(rendered);
                        self.hide_overlay_and_release();
                        return false;
                    }
                }

                self.message_host.cancel_toast_timer();
                let present_start = Instant::now();
                let show_result = self.overlay.show(&rendered);
                let present_ms = present_start.elapsed().as_secs_f64() * 1000.0;

                let block_count = rendered.block_count;
                let width = rendered.width;
                let height = rendered.height;
                let x = rendered.geometry.x;
                let y = rendered.geometry.y;
                let rendered_boxes = std::mem::take(&mut rendered.rendered_boxes);
                drop(rendered);

                match show_result {
                    Ok(()) => {
                        self.mode = OverlayMode::Visible;
                        self.register_esc_hotkey();
                        if from_manga {
                            self.overlay_from_manga = true;
                            self.overlay_shown_at = None;
                            self.overlay_screen_boxes.clear();
                            self.mouse_click_hook.uninstall();
                            self.overlay_source_hwnd = 0;
                            self.message_host.cancel_foreground_watch_timer();
                            let thumb_w = DEFAULT_THUMB_WIDTH.min(width).max(1);
                            let thumb_h = (((u64::from(height) * u64::from(thumb_w))
                                + (u64::from(width) / 2))
                                / u64::from(width))
                            .max(1) as u32;
                            let screen_boxes: Vec<(f32, f32, f32, f32)> =
                                if !rendered_boxes.is_empty() {
                                    rendered_boxes
                                } else {
                                    summary
                                        .blocks
                                        .iter()
                                        .map(|pair| {
                                            let b = &pair.original.bounds;
                                            (b.x, b.y, b.width, b.height)
                                        })
                                        .collect()
                                };
                            let thumb_regions = map_boxes_to_thumb_regions(
                                &screen_boxes,
                                width,
                                height,
                                thumb_w,
                                thumb_h,
                            );
                            self.manga_controller.finish_scan(true, thumb_regions);
                        } else {
                            self.overlay_from_manga = false;
                            self.overlay_shown_at = Some(Instant::now());
                            let local_boxes: Vec<(f32, f32, f32, f32)> =
                                if !rendered_boxes.is_empty() {
                                    rendered_boxes
                                } else {
                                    summary
                                        .blocks
                                        .iter()
                                        .map(|pair| {
                                            let b = &pair.original.bounds;
                                            (b.x, b.y, b.width, b.height)
                                        })
                                        .collect()
                                };
                            self.overlay_screen_boxes =
                                overlay::local_boxes_to_screen_boxes(x, y, &local_boxes);
                            if let Err(err) = self
                                .mouse_click_hook
                                .install(self.message_host.hwnd())
                            {
                                log_warn!("Could not install click-outside dismiss hook: {err}");
                            }
                            self.overlay_source_hwnd = if source_hwnd != 0 {
                                source_hwnd
                            } else if !capture::is_own_process_foreground() {
                                capture::current_foreground_hwnd_raw()
                            } else {
                                0
                            };
                            if !self.auto_manga_enabled {
                                self.message_host
                                    .set_foreground_watch_timer(FOREGROUND_WATCH_INTERVAL_MS);
                            }
                        }
                        log_info!(
                            "Overlay shown ({block_count} blocks, from_manga={from_manga}, source_hwnd=0x{:X}, {width}x{height} at {x},{y}, ULW={present_ms:.2} ms, WDA_EXCLUDE={}).",
                            self.overlay_source_hwnd,
                            self.overlay.is_excluded_from_capture()
                        );
                    }
                    Err(err) => {
                        self.mode = OverlayMode::Hidden;
                        self.overlay.hide();
                        self.overlay_source_hwnd = 0;
                        self.message_host.cancel_foreground_watch_timer();
                        if from_manga {
                            self.manga_controller.finish_scan(false, Vec::new());
                        }
                        let _ = self.worker_tx.send(WorkerCommand::ReleaseCaches);
                        log_error!("Failed to show overlay window: {err}");
                    }
                }
            }
            AppEvent::NoTextDetected {
                toast,
                summary,
                cache_entries,
                from_manga,
            } => {
                if self.cache_entries != cache_entries {
                    self.cache_entries = cache_entries;
                    self.refresh_dashboard();
                }
                log_capture_summary(&summary);
                self.message_host.cancel_toast_timer();
                self.message_host.cancel_foreground_watch_timer();
                self.overlay_source_hwnd = 0;
                self.unregister_esc_hotkey();
                if from_manga {
                    self.manga_controller.finish_scan(false, Vec::new());
                    self.hide_overlay_and_release();
                    drop(toast);
                    return false;
                }

                if let Some(toast_frame) = toast {
                    if let Err(err) = self.overlay.show(&toast_frame) {
                        log_error!("Failed to display 'no text' toast: {err}");
                        self.hide_overlay_and_release();
                    } else {
                        self.mode = OverlayMode::Toast;
                        self.message_host.set_toast_timer(STATUS_TOAST_DURATION_MS);
                    }
                    drop(toast_frame);
                } else {
                    self.hide_overlay_and_release();
                }
            }
            AppEvent::WorkerError {
                message,
                toast,
                duration_ms,
                from_manga,
            } => {
                log_error!("Pipeline error: {message}");
                self.message_host.cancel_toast_timer();
                self.message_host.cancel_foreground_watch_timer();
                self.overlay_source_hwnd = 0;
                self.unregister_esc_hotkey();
                if from_manga {
                    self.manga_controller.finish_scan(false, Vec::new());
                }

                if let Some(toast_frame) = toast {
                    if let Err(err) = self.overlay.show(&toast_frame) {
                        log_error!("Failed to display error toast: {err}");
                        self.hide_overlay_and_release();
                    } else {
                        self.mode = OverlayMode::Toast;
                        self.message_host.set_toast_timer(duration_ms);
                    }
                    drop(toast_frame);
                } else {
                    self.hide_overlay_and_release();
                }
            }
            AppEvent::Exit => {
                self.hide_overlay_and_release();
                post_quit(self.main_thread_id);
                return true;
            }
        }
        false
    }

    fn handle_scan_toggle(&mut self, delay_ms: u64, source: &str) {
        match self.mode {
            OverlayMode::Hidden | OverlayMode::Toast => {
                self.message_host.cancel_toast_timer();
                self.message_host.cancel_foreground_watch_timer();
                self.overlay_source_hwnd = 0;
                if self.overlay.is_visible() {
                    self.overlay.hide();
                }
                let hint_source_hwnd = if delay_ms == 0 && !capture::is_own_process_foreground() {
                    capture::current_foreground_hwnd_raw()
                } else {
                    0
                };
                self.mode = OverlayMode::Capturing;
                log_info!(
                    "Starting EN->ID capture+OCR+translate+overlay pipeline (source={source}, provider={}, tone={}, delay={delay_ms}ms, hint_hwnd=0x{:X}).",
                    self.app_config.translate.provider.as_str(),
                    self.app_config.translate.tone.as_str(),
                    hint_source_hwnd
                );
                let _ = self.worker_tx.send(WorkerCommand::CaptureAndRender {
                    delay_ms,
                    hint_source_hwnd,
                });
            }
            OverlayMode::Visible => {
                self.hide_overlay_and_release();
                log_info!("Overlay hidden via {source} (buffers freed, Esc released).");
            }
            OverlayMode::Capturing => {
                log_info!("Pipeline already in progress; ignoring duplicate {source} trigger.");
            }
        }
    }

    fn spawn_update_check(&mut self, manual: bool) {
        if matches!(
            self.update_state,
            UpdateBannerState::Checking
                | UpdateBannerState::Downloading { .. }
                | UpdateBannerState::Installing { .. }
        ) {
            return;
        }
        if manual {
            self.update_state = UpdateBannerState::Checking;
            self.refresh_dashboard();
        }
        let tx = self.event_tx.clone();
        let waker = self.waker.clone();
        let _ = thread::Builder::new()
            .name("tlpack-update-check".to_string())
            .spawn(move || {
                if !manual {
                    thread::sleep(Duration::from_secs(3));
                }
                let result = updater::check_for_update();
                let _ = tx.send(AppEvent::UpdateCheckFinished { manual, result });
                waker.wake();
            });
    }

    fn start_install_update(&mut self) {
        let Some(info) = self.available_update.clone() else {
            return;
        };
        if matches!(
            self.update_state,
            UpdateBannerState::Downloading { .. } | UpdateBannerState::Installing { .. }
        ) {
            return;
        }
        let version = info.version.display_string();
        self.update_state = UpdateBannerState::Downloading {
            version: version.clone(),
            percent: 0,
        };
        self.refresh_dashboard();

        let tx = self.event_tx.clone();
        let waker = self.waker.clone();
        let _ = thread::Builder::new()
            .name("tlpack-update-download".to_string())
            .spawn(move || {
                let v_prog = version.clone();
                let tx_prog = tx.clone();
                let waker_prog = waker.clone();
                let res = updater::download_and_launch_update(&info, move |percent| {
                    let _ = tx_prog.send(AppEvent::UpdateDownloadProgress {
                        version: v_prog.clone(),
                        percent,
                    });
                    waker_prog.wake();
                });
                let _ = tx.send(AppEvent::UpdateInstallResult {
                    version,
                    result: res,
                });
                waker.wake();
            });
    }

    fn hide_overlay_and_release(&mut self) {
        self.message_host.cancel_toast_timer();
        self.message_host.cancel_foreground_watch_timer();
        self.mouse_click_hook.uninstall();
        self.overlay_from_manga = false;
        self.overlay_shown_at = None;
        self.overlay_screen_boxes.clear();
        self.overlay_source_hwnd = 0;
        self.unregister_esc_hotkey();
        if self.overlay.is_visible() {
            self.overlay.hide();
        }
        self.mode = OverlayMode::Hidden;
        let _ = self.worker_tx.send(WorkerCommand::ReleaseCaches);
    }

    fn register_esc_hotkey(&mut self) {
        if self.esc_registered {
            return;
        }
        if self.hotkey_manager.register(self.esc_hotkey).is_ok() {
            self.esc_registered = true;
        }
    }

    fn unregister_esc_hotkey(&mut self) {
        if self.esc_registered {
            let _ = self.hotkey_manager.unregister(self.esc_hotkey);
            self.esc_registered = false;
        }
    }
}

fn spawn_pipeline_worker(
    mut worker_config: AppConfig,
    worker_rx: mpsc::Receiver<WorkerCommand>,
    event_tx: mpsc::Sender<AppEvent>,
    waker: LoopWaker,
    manga_controller: AutoMangaController,
) -> thread::JoinHandle<()> {
    thread::Builder::new()
        .name("tlpack-pipeline-worker".to_string())
        .spawn(move || {
            let _com_guard = ComMtaGuard::new();
            let mut ocr_engine: Option<ocr::WinOcrEngine> = None;
            let mut renderer: Option<OverlayRenderer> = None;
            let mut translator: Option<TranslationService> = None;

            while let Ok(cmd) = worker_rx.recv() {
                match cmd {
                    WorkerCommand::CaptureAndRender {
                        delay_ms,
                        hint_source_hwnd,
                    } => {
                        if delay_ms > 0 {
                            thread::sleep(Duration::from_millis(delay_ms));
                        }
                        let source_hwnd = if hint_source_hwnd != 0 {
                            hint_source_hwnd
                        } else if !capture::is_own_process_foreground() {
                            capture::current_foreground_hwnd_raw()
                        } else {
                            0
                        };
                        let capture_start = Instant::now();
                        match capture::capture_active_monitor() {
                            Ok(captured) => {
                                let capture_ms = capture_start.elapsed().as_secs_f64() * 1000.0;
                                let event = process_captured_frame(
                                    &worker_config,
                                    captured,
                                    capture_ms,
                                    None,
                                    false,
                                    source_hwnd,
                                    &mut ocr_engine,
                                    &mut translator,
                                    &mut renderer,
                                    &event_tx,
                                    &waker,
                                );
                                let _ = event_tx.send(event);
                                waker.wake();
                            }
                            Err(err) => {
                                let toast = render_fallback_toast(
                                    &mut renderer,
                                    &format!("Error capture: {err}"),
                                    ToastTone::Error,
                                    None,
                                );
                                let _ = event_tx.send(AppEvent::WorkerError {
                                    message: format!("capture failed: {err}"),
                                    toast,
                                    duration_ms: ERROR_TOAST_DURATION_MS,
                                    from_manga: false,
                                });
                                waker.wake();
                            }
                        }
                    }
                    WorkerCommand::ProcessMangaFrame { captured } => {
                        let event = process_captured_frame(
                            &worker_config,
                            captured,
                            0.0,
                            None,
                            true,
                            0,
                            &mut ocr_engine,
                            &mut translator,
                            &mut renderer,
                            &event_tx,
                            &waker,
                        );
                        if matches!(event, AppEvent::WorkerError { .. }) {
                            manga_controller.finish_scan(false, Vec::new());
                        }
                        let _ = event_tx.send(event);
                        waker.wake();
                    }
                    WorkerCommand::CaptureRegionAndRender {
                        region,
                        hint_source_hwnd,
                    } => {
                        // Brief pause ensures DWM has finished clearing the selection veil.
                        thread::sleep(Duration::from_millis(40));
                        let post_fg = if capture::is_own_process_foreground() {
                            0
                        } else {
                            capture::current_foreground_hwnd_raw()
                        };
                        let source_hwnd = if post_fg != 0 {
                            post_fg
                        } else {
                            hint_source_hwnd
                        };
                        let capture_start = Instant::now();
                        match capture::capture_monitor_for_geometry(region.monitor) {
                            Ok(captured) => {
                                let capture_ms = capture_start.elapsed().as_secs_f64() * 1000.0;
                                let event = process_captured_frame(
                                    &worker_config,
                                    captured,
                                    capture_ms,
                                    Some(region),
                                    false,
                                    source_hwnd,
                                    &mut ocr_engine,
                                    &mut translator,
                                    &mut renderer,
                                    &event_tx,
                                    &waker,
                                );
                                let _ = event_tx.send(event);
                                waker.wake();
                            }
                            Err(err) => {
                                let toast = render_fallback_toast(
                                    &mut renderer,
                                    &format!("Error capture area: {err}"),
                                    ToastTone::Error,
                                    Some(region.monitor),
                                );
                                let _ = event_tx.send(AppEvent::WorkerError {
                                    message: format!("region capture failed: {err}"),
                                    toast,
                                    duration_ms: ERROR_TOAST_DURATION_MS,
                                    from_manga: false,
                                });
                                waker.wake();
                            }
                        }
                    }
                    WorkerCommand::SetProvider(provider) => {
                        worker_config.translate.provider = provider;
                        worker_config.translate.mode = provider.translate_mode();
                        if let Some(svc) = translator.as_mut() {
                            svc.set_provider(provider);
                        }
                    }
                    WorkerCommand::SetTone(tone) => {
                        worker_config.translate.tone = tone;
                        if let Some(svc) = translator.as_mut() {
                            svc.set_tone(tone);
                        }
                    }
                    WorkerCommand::UpdateApiKey { provider, key } => {
                        worker_config.set_api_key(provider, key.clone());
                        if let Some(svc) = translator.as_mut() {
                            svc.set_api_key(provider, key);
                        }
                    }
                    WorkerCommand::TestApiKey { provider } => {
                        let result = ensure_translator(&worker_config, &mut translator)
                            .and_then(|svc| svc.test_provider_key(provider));
                        let _ = event_tx.send(AppEvent::ApiKeyTestFinished { provider, result });
                        waker.wake();
                    }
                    WorkerCommand::ClearCache => {
                        let cleared = translator
                            .as_ref()
                            .map(TranslationService::clear_cache)
                            .unwrap_or(0);
                        log_info!("Translation cache cleared ({cleared} entries removed).");
                        let _ = event_tx.send(AppEvent::CacheCountUpdated(0));
                        if let Ok(geom) = capture::active_monitor_geometry() {
                            let r = renderer.get_or_insert_with(OverlayRenderer::new);
                            let msg = format!("Cache dibersihkan ({cleared} entri)");
                            if let Ok(frame) = r.render_status_toast(&msg, ToastTone::Info, geom) {
                                let _ = event_tx.send(AppEvent::ShowToast {
                                    rendered: frame,
                                    auto_hide_ms: Some(STATUS_TOAST_DURATION_MS),
                                });
                            }
                        }
                        waker.wake();
                    }
                    WorkerCommand::RenderToast {
                        message,
                        tone,
                        auto_hide_ms,
                    } => {
                        if let Ok(geom) = capture::active_monitor_geometry() {
                            let r = renderer.get_or_insert_with(OverlayRenderer::new);
                            if let Ok(frame) = r.render_status_toast(&message, tone, geom) {
                                let _ = event_tx.send(AppEvent::ShowToast {
                                    rendered: frame,
                                    auto_hide_ms: Some(auto_hide_ms),
                                });
                                waker.wake();
                            }
                        }
                    }
                    WorkerCommand::ReleaseCaches => {
                        if let Some(r) = renderer.as_mut() {
                            r.clear_caches();
                        }
                    }
                }
            }
        })
        .expect("failed to spawn tlpack-pipeline-worker thread")
}

fn ensure_translator<'a>(
    cfg: &AppConfig,
    slot: &'a mut Option<TranslationService>,
) -> Result<&'a mut TranslationService, String> {
    if slot.is_none() {
        let svc = TranslationService::new(cfg)?;
        log_info!(
            "Initialized TranslationService (provider={}, tone={}, target_lang={}).",
            cfg.translate.provider.as_str(),
            cfg.translate.tone.as_str(),
            cfg.translate.target_lang
        );
        *slot = Some(svc);
    }
    Ok(slot.as_mut().expect("TranslationService initialized"))
}

#[allow(clippy::too_many_arguments)]
fn process_captured_frame(
    app_config: &AppConfig,
    mut captured: CapturedScreen,
    capture_ms: f64,
    region: Option<SelectedRegion>,
    from_manga: bool,
    source_hwnd: isize,
    ocr_engine: &mut Option<ocr::WinOcrEngine>,
    translator_slot: &mut Option<TranslationService>,
    renderer: &mut Option<OverlayRenderer>,
    event_tx: &mpsc::Sender<AppEvent>,
    waker: &LoopWaker,
) -> AppEvent {
    let total_start = Instant::now();
    let geometry = captured.geometry;

    // Ensure single-pass English WinRT OCR engine is ready (~150-250 ms per frame).
    if ocr_engine.is_none() {
        match ocr::WinOcrEngine::new_english() {
            Ok(engine) => {
                log_info!(
                    "Initialized streamlined English Windows OCR engine (tag={}, available={:?}).",
                    engine.language_tag(),
                    ocr::available_language_tags()
                );
                *ocr_engine = Some(engine);
            }
            Err(init_err) => {
                let (tone, duration_ms) = match &init_err {
                    OcrInitError::LanguagePackMissing { .. } => {
                        (ToastTone::Warning, WARNING_TOAST_DURATION_MS)
                    }
                    OcrInitError::System(_) => (ToastTone::Error, ERROR_TOAST_DURATION_MS),
                };
                let toast = if from_manga {
                    None
                } else {
                    render_fallback_toast(
                        renderer,
                        &init_err.user_toast_message(),
                        tone,
                        Some(geometry),
                    )
                };
                return AppEvent::WorkerError {
                    message: format!("OCR initialization failed: {init_err}"),
                    toast,
                    duration_ms,
                    from_manga,
                };
            }
        }
    }

    // Show brief "Menerjemahkan..." feedback on manual/region scans (silent in Auto Manga Mode).
    if !from_manga {
        let r = renderer.get_or_insert_with(OverlayRenderer::new);
        if let Ok(toast_frame) =
            r.render_status_toast("Menerjemahkan...", ToastTone::Info, geometry)
        {
            let _ = event_tx.send(AppEvent::ShowToast {
                rendered: toast_frame,
                auto_hide_ms: None,
            });
            waker.wake();
        }
    }

    let monitor_name = captured.monitor_name.clone();
    let full_w = captured.width;
    let full_h = captured.height;

    let (mut ocr_rgba, ocr_w, ocr_h, render_geom, block_offset) = if let Some(sel) = region {
        let rx = sel.x.min(full_w.saturating_sub(1));
        let ry = sel.y.min(full_h.saturating_sub(1));
        let rw = sel.width.min(full_w.saturating_sub(rx)).max(1);
        let rh = sel.height.min(full_h.saturating_sub(ry)).max(1);

        let Some(cropped) = crop_rgba_region(&captured.rgba, full_w, full_h, rx, ry, rw, rh) else {
            return AppEvent::WorkerError {
                message: format!(
                    "invalid crop region ({rx},{ry},{rw}x{rh}) on {full_w}x{full_h}"
                ),
                toast: render_fallback_toast(
                    renderer,
                    "Area pilihan tidak valid",
                    ToastTone::Warning,
                    Some(geometry),
                ),
                duration_ms: STATUS_TOAST_DURATION_MS,
                from_manga,
            };
        };

        let pad = (48.0 * geometry.scale_factor).round() as u32;
        let sub_x = rx.saturating_sub(pad);
        let sub_y = ry.saturating_sub(pad);
        let sub_w = (rx + rw + pad).min(full_w).saturating_sub(sub_x).max(1);
        let sub_h = (ry + rh + pad).min(full_h).saturating_sub(sub_y).max(1);

        let sub_geom = MonitorGeometry {
            x: geometry.x + sub_x as i32,
            y: geometry.y + sub_y as i32,
            width: sub_w,
            height: sub_h,
            scale_factor: geometry.scale_factor,
        };
        let offset = ((rx - sub_x) as f32, (ry - sub_y) as f32);
        drop(captured);
        (cropped, rw, rh, sub_geom, offset)
    } else {
        let rgba = std::mem::take(&mut captured.rgba);
        drop(captured);
        (rgba, full_w, full_h, geometry, (0.0, 0.0))
    };

    let engine = ocr_engine.as_ref().expect("ocr_engine verified above");
    let ocr_start = Instant::now();
    let ocr_result = engine.recognize_rgba(&mut ocr_rgba, ocr_w, ocr_h);
    let ocr_ms = ocr_start.elapsed().as_secs_f64() * 1000.0;
    drop(ocr_rgba);

    let ocr_output = match ocr_result {
        Ok(out) => out,
        Err(err) => {
            let short = truncate_toast_error(&err);
            let toast = if from_manga {
                None
            } else {
                render_fallback_toast(
                    renderer,
                    &format!("OCR Error: {short}"),
                    ToastTone::Error,
                    Some(geometry),
                )
            };
            return AppEvent::WorkerError {
                message: format!("OCR recognition failed: {err}"),
                toast,
                duration_ms: ERROR_TOAST_DURATION_MS,
                from_manga,
            };
        }
    };

    let merge_start = Instant::now();
    let total_words = ocr_output.words.len();
    let mut raw_ocr_blocks =
        merge_words_into_blocks_for_language(&ocr_output.words, SourceLanguage::English);
    if block_offset.0 != 0.0 || block_offset.1 != 0.0 {
        for block in &mut raw_ocr_blocks {
            block.bounds.x += block_offset.0;
            block.bounds.y += block_offset.1;
            for line in &mut block.lines {
                line.bounds.x += block_offset.0;
                line.bounds.y += block_offset.1;
            }
        }
    }
    let raw_count = raw_ocr_blocks.len();
    let ocr_blocks: Vec<TextBlock> = raw_ocr_blocks
        .into_iter()
        .filter(|b| tlpack_core::should_translate_text(&b.text))
        .collect();
    let filtered_hud_blocks = raw_count.saturating_sub(ocr_blocks.len());
    let merge_ms = merge_start.elapsed().as_secs_f64() * 1000.0;

    let current_cache_entries = translator_slot
        .as_ref()
        .map(TranslationService::cache_len)
        .unwrap_or(0);

    if ocr_blocks.is_empty() {
        let total_ms = capture_ms + total_start.elapsed().as_secs_f64() * 1000.0;
        let toast = if from_manga {
            None
        } else {
            render_fallback_toast(
                renderer,
                "Tidak ada teks Inggris terdeteksi",
                ToastTone::Warning,
                Some(geometry),
            )
        };
        return AppEvent::NoTextDetected {
            toast,
            cache_entries: current_cache_entries,
            from_manga,
            summary: CaptureSummary {
                monitor_name,
                geometry: render_geom,
                ocr_tag: ocr_output.language_tag,
                target_lang: app_config.translate.target_lang.clone(),
                tone: app_config.translate.tone,
                word_count: total_words,
                filtered_hud_blocks,
                skipped_indonesian_blocks: 0,
                skipped_unchanged_blocks: 0,
                blocks: Vec::new(),
                effective_provider: app_config.translate.provider,
                fell_back_to_instant: false,
                fallback_reason: None,
                cache_stats: BatchCacheStats::default(),
                translate_error: None,
                capture_ms,
                ocr_ms,
                merge_ms,
                translate_ms: 0.0,
                render_ms: 0.0,
                total_ms,
            },
        };
    }

    let translate_start = Instant::now();
    let (
        translated_blocks,
        block_pairs,
        cache_stats,
        skipped_indonesian_blocks,
        skipped_unchanged_blocks,
        effective_provider,
        fell_back_to_instant,
        fallback_reason,
        translate_error,
        cache_entries,
    ) = match ensure_translator(app_config, translator_slot) {
        Ok(svc) => {
            let out = svc.translate_blocks(&ocr_blocks);
            (
                out.blocks,
                out.pairs,
                out.stats,
                out.skipped_indonesian,
                out.skipped_unchanged,
                out.effective_provider,
                out.fell_back_to_instant,
                out.fallback_reason,
                out.error_message,
                svc.cache_len(),
            )
        }
        Err(err) => {
            log_error!("Failed to initialize TranslationService: {err}");
            let mut fallback_blocks = Vec::with_capacity(ocr_blocks.len());
            let mut fallback_pairs = Vec::with_capacity(ocr_blocks.len());
            for orig in &ocr_blocks {
                let rendered = TextBlock {
                    text: format!("[!] {}", orig.text),
                    bounds: orig.bounds,
                    lines: orig.lines.clone(),
                };
                fallback_pairs.push(TranslatedBlockPair {
                    original: orig.clone(),
                    rendered: rendered.clone(),
                });
                fallback_blocks.push(rendered);
            }
            (
                fallback_blocks,
                fallback_pairs,
                BatchCacheStats::default(),
                0,
                0,
                app_config.translate.provider,
                false,
                None,
                Some(err),
                0,
            )
        }
    };
    let translate_ms = translate_start.elapsed().as_secs_f64() * 1000.0;

    if translated_blocks.is_empty() {
        let total_ms = capture_ms + total_start.elapsed().as_secs_f64() * 1000.0;
        let toast = if from_manga {
            None
        } else {
            let (msg, tone) = if skipped_indonesian_blocks > 0 {
                ("Teks sudah Bahasa Indonesia (dilewati)", ToastTone::Info)
            } else {
                ("Tidak ada teks Inggris yang perlu diterjemahkan", ToastTone::Warning)
            };
            render_fallback_toast(renderer, msg, tone, Some(geometry))
        };
        return AppEvent::NoTextDetected {
            toast,
            cache_entries,
            from_manga,
            summary: CaptureSummary {
                monitor_name,
                geometry: render_geom,
                ocr_tag: ocr_output.language_tag,
                target_lang: app_config.translate.target_lang.clone(),
                tone: app_config.translate.tone,
                word_count: total_words,
                filtered_hud_blocks,
                skipped_indonesian_blocks,
                skipped_unchanged_blocks,
                blocks: Vec::new(),
                effective_provider,
                fell_back_to_instant,
                fallback_reason,
                cache_stats,
                translate_error,
                capture_ms,
                ocr_ms,
                merge_ms,
                translate_ms,
                render_ms: 0.0,
                total_ms,
            },
        };
    }

    let render_start = Instant::now();
    let overlay_renderer = renderer.get_or_insert_with(OverlayRenderer::new);
    let rendered = match overlay_renderer.render_blocks(
        &translated_blocks,
        render_geom,
        render_geom.width,
        render_geom.height,
    ) {
        Ok(frame) => frame,
        Err(err) => {
            let short = truncate_toast_error(&err);
            let toast = if from_manga {
                None
            } else {
                render_fallback_toast(
                    renderer,
                    &format!("Render Error: {short}"),
                    ToastTone::Error,
                    Some(geometry),
                )
            };
            return AppEvent::WorkerError {
                message: format!("overlay render failed: {err}"),
                toast,
                duration_ms: ERROR_TOAST_DURATION_MS,
                from_manga,
            };
        }
    };
    let render_ms = render_start.elapsed().as_secs_f64() * 1000.0;
    let total_ms = capture_ms + total_start.elapsed().as_secs_f64() * 1000.0;

    AppEvent::OverlayReady {
        rendered,
        cache_entries,
        from_manga,
        source_hwnd,
        summary: CaptureSummary {
            monitor_name,
            geometry: render_geom,
            ocr_tag: ocr_output.language_tag,
            target_lang: app_config.translate.target_lang.clone(),
            tone: app_config.translate.tone,
            word_count: total_words,
            filtered_hud_blocks,
            skipped_indonesian_blocks,
            skipped_unchanged_blocks,
            blocks: block_pairs,
            effective_provider,
            fell_back_to_instant,
            fallback_reason,
            cache_stats,
            translate_error,
            capture_ms,
            ocr_ms,
            merge_ms,
            translate_ms,
            render_ms,
            total_ms,
        },
    }
}

fn render_fallback_toast(
    renderer: &mut Option<OverlayRenderer>,
    message: &str,
    tone: ToastTone,
    geometry_opt: Option<MonitorGeometry>,
) -> Option<RenderedOverlay> {
    let geometry = geometry_opt.or_else(|| capture::active_monitor_geometry().ok())?;
    let r = renderer.get_or_insert_with(OverlayRenderer::new);
    r.render_status_toast(message, tone, geometry).ok()
}

fn truncate_toast_error(err: &str) -> String {
    const MAX_CHARS: usize = 84;
    let trimmed = err.trim();
    if trimmed.chars().count() <= MAX_CHARS {
        trimmed.to_string()
    } else {
        let mut out: String = trimmed.chars().take(MAX_CHARS).collect();
        out.push_str("...");
        out
    }
}

fn log_capture_summary(s: &CaptureSummary) {
    let engine_label = if s.fell_back_to_instant {
        "instant (auto-fallback from AI)"
    } else {
        s.effective_provider.as_str()
    };
    log_info!(
        "Monitor: {} ({}x{} at {},{} | DPI {:.0}%) | OCR: {} -> Target: {} (tone={}) | Words: {} -> Rendered: {} (filtered {} HUD, skipped {} ID, skipped {} unchanged)",
        s.monitor_name,
        s.geometry.width,
        s.geometry.height,
        s.geometry.x,
        s.geometry.y,
        s.geometry.scale_factor * 100.0,
        s.ocr_tag,
        s.target_lang,
        s.tone.as_str(),
        s.word_count,
        s.blocks.len(),
        s.filtered_hud_blocks,
        s.skipped_indonesian_blocks,
        s.skipped_unchanged_blocks
    );
    log_info!(
        "Timing : total={:.2} ms (capture={:.2} ms, ocr={:.2} ms, merge={:.2} ms, translate={:.2} ms [engine={engine_label}, hit={}, miss={}, fail={}, skip={}], render={:.2} ms)",
        s.total_ms,
        s.capture_ms,
        s.ocr_ms,
        s.merge_ms,
        s.translate_ms,
        s.cache_stats.cache_hits,
        s.cache_stats.cache_misses,
        s.cache_stats.failed,
        s.cache_stats.skipped,
        s.render_ms
    );

    if let Some(reason) = &s.fallback_reason {
        log_warn!("AI fallback note: {reason}");
    }
    if let Some(err) = &s.translate_error {
        log_warn!("Translate fallback active ([!] prefix): {err}");
    }

    if s.blocks.is_empty() {
        log_info!("  (no English text blocks rendered)");
    } else {
        for (idx, pair) in s.blocks.iter().enumerate() {
            let b = &pair.original.bounds;
            log_info!(
                "  [Block #{:02}] bbox=(x={:.0}, y={:.0}, w={:.0}, h={:.0}): \"{}\" => \"{}\"",
                idx + 1,
                b.x,
                b.y,
                b.width,
                b.height,
                pair.original.text,
                pair.rendered.text
            );
        }
    }
}

/// Live end-to-end verification triggered with `--self-test`.
/// Verifies Hotkeys, streamlined single-pass English OCR, Dark Mode Dashboard (Instant + AI panels),
/// live EN->ID slang/manga & RPG translations in both `Santai` and `Rapi` tones, Indonesian auto-skip,
/// Auto Manga pixel-diff + debounce, dynamic display affinity (`WDA_NONE` / `WDA_EXCLUDEFROMCAPTURE`),
/// anti-ghost foreground timer, and Region Select.
fn run_self_test() -> Result<(), String> {
    let _com_guard = ComMtaGuard::new();
    let app_config = AppConfig::load();

    // 1. Verify GlobalHotKeys Alt+T, Alt+M, Esc, and Region Select (Alt+R -> Alt+Q -> Ctrl+Alt+R).
    let hotkey_manager = GlobalHotKeyManager::new()
        .map_err(|e| format!("GlobalHotKeyManager::new failed: {e}"))?;
    let hk_t = HotKey::new(Some(Modifiers::ALT), Code::KeyT);
    let hk_m = HotKey::new(Some(Modifiers::ALT), Code::KeyM);
    let hk_esc = HotKey::new(None, Code::Escape);
    let region_candidates: [(&'static str, HotKey); 3] = [
        ("Alt+R", HotKey::new(Some(Modifiers::ALT), Code::KeyR)),
        ("Alt+Q", HotKey::new(Some(Modifiers::ALT), Code::KeyQ)),
        (
            "Ctrl+Alt+R",
            HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyR),
        ),
    ];

    hotkey_manager
        .register(hk_t)
        .map_err(|e| format!("register Alt+T failed: {e}"))?;
    hotkey_manager
        .register(hk_m)
        .map_err(|e| format!("register Alt+M failed: {e}"))?;
    hotkey_manager
        .register(hk_esc)
        .map_err(|e| format!("register Esc failed: {e}"))?;

    let mut region_hk_label = "Alt+R";
    let mut registered_region_hk = None;
    for (label, hk) in region_candidates {
        match hotkey_manager.register(hk) {
            Ok(()) => {
                region_hk_label = label;
                registered_region_hk = Some(hk);
                break;
            }
            Err(err) => {
                log_warn!(
                    "[SelfTest] Region hotkey '{label}' already claimed by another app ({err}); trying next fallback."
                );
            }
        }
    }

    if let Some(hk) = registered_region_hk {
        let _ = hotkey_manager.unregister(hk);
    }
    let _ = hotkey_manager.unregister(hk_esc);
    let _ = hotkey_manager.unregister(hk_m);
    let _ = hotkey_manager.unregister(hk_t);
    log_info!(
        "[SelfTest] 1/10 GlobalHotKeys Alt+T, Alt+M, {region_hk_label} (registered={}) & Esc OK.",
        registered_region_hk.is_some()
    );

    // 2. Verify streamlined English-only Windows OCR engine initialization.
    let ocr_engine = ocr::WinOcrEngine::new_english()
        .map_err(|e| format!("WinOcrEngine::new_english failed: {e}"))?;
    log_info!(
        "[SelfTest] 2/10 Streamlined English OCR Ready (active={}, installed={:?}).",
        ocr_engine.language_tag(),
        ocr::available_language_tags()
    );

    // 3. Verify Dark Mode Dashboard pure-CPU render (0 MB VRAM) for both Instant and AI presets.
    let dash_start = Instant::now();
    let mut dash_renderer = DashboardRenderer::new();
    let snap_instant = DashboardSnapshot {
        master_enabled: true,
        auto_manga_enabled: false,
        tone: app_config.translate.tone,
        provider: AiProviderPreset::Instant,
        active_api_key: String::new(),
        active_model: "google-gtx".to_string(),
        ai_status: AiStatusMessage::None,
        update_state: UpdateBannerState::Idle,
        cache_entries: 0,
        startup_enabled: startup::is_startup_enabled(),
        region_hotkey_label: region_hk_label,
    };
    let frame_instant = dash_renderer.render(&snap_instant, 1.0, None)?;

    let snap_groq = DashboardSnapshot {
        provider: AiProviderPreset::Groq,
        active_api_key: "gsk_selfTest1234567890".to_string(),
        active_model: app_config.groq.model.clone(),
        ai_status: AiStatusMessage::Success("Key aktif & siap digunakan.".to_string()),
        ..snap_instant
    };
    let frame_groq = dash_renderer.render(&snap_groq, 1.0, None)?;
    let dash_ms = dash_start.elapsed().as_secs_f64() * 1000.0;
    log_info!(
        "[SelfTest] 3/10 Dark Mode Dashboard CPU Render OK (Instant={}x{} [{} ctrls], AI Groq={}x{} [{} ctrls], {:.2} ms, 0 MB VRAM).",
        frame_instant.width,
        frame_instant.height,
        frame_instant.hit_regions.len(),
        frame_groq.width,
        frame_groq.height,
        frame_groq.hit_regions.len(),
        dash_ms
    );
    drop(frame_instant);
    drop(frame_groq);
    drop(dash_renderer);

    // 4. Live WinHTTP POST Instant Mode: Manga Slang Dialogue #1 in `Santai` vs `Rapi` tones.
    let translation_service = TranslationService::new(&app_config)?;
    let slang_1_start = Instant::now();
    let slang_1_santai = translation_service
        .test_instant_sample(SLANG_TEST_SENTENCE, TranslationTone::Casual)
        .map_err(|e| format!("slang #1 (santai) failed: {e}"))?;
    let slang_1_rapi = translation_service
        .test_instant_sample(SLANG_TEST_SENTENCE, TranslationTone::Polished)
        .map_err(|e| format!("slang #1 (rapi) failed: {e}"))?;
    let slang_1_ms = slang_1_start.elapsed().as_secs_f64() * 1000.0;
    log_info!(
        "[SelfTest] 4/10 Manga Slang #1 OK ({slang_1_ms:.2} ms):\n  EN    : \"{SLANG_TEST_SENTENCE}\"\n  Santai: \"{slang_1_santai}\"\n  Rapi  : \"{slang_1_rapi}\""
    );

    // 5. Live WinHTTP POST Instant Mode: Manga Slang #2 + RPG Skill Description.
    let slang_2 = "My bad, bro, I messed up the timing. We're cooked.";
    let rpg_desc = "Checkpoints replenish your life, mana, and flasks. Reduces skill cooldown by 20% and guarantees a critical strike.";
    let slang_2_start = Instant::now();
    let slang_2_id = translation_service
        .test_instant_sample(slang_2, TranslationTone::Casual)
        .map_err(|e| format!("slang #2 failed: {e}"))?;
    let rpg_id = translation_service
        .test_instant_sample(rpg_desc, TranslationTone::Casual)
        .map_err(|e| format!("rpg desc failed: {e}"))?;
    let slang_2_ms = slang_2_start.elapsed().as_secs_f64() * 1000.0;
    log_info!(
        "[SelfTest] 5/10 Slang #2 & RPG Skill OK ({slang_2_ms:.2} ms):\n  Slang EN: \"{slang_2}\"\n  Slang ID: \"{slang_2_id}\"\n  RPG   EN: \"{rpg_desc}\"\n  RPG   ID: \"{rpg_id}\""
    );

    // 6. Verify Auto-Skip Indonesian blocks & 0 ms repeat cache hit.
    let id_block = make_sample_block(
        "Ini adalah teks bahasa Indonesia yang tidak boleh diterjemahkan ulang.",
        10.0,
        10.0,
    );
    let en_block = make_sample_block("Press any key to continue.", 10.0, 60.0);
    let auto_check = translation_service.translate_blocks(&[id_block, en_block.clone()]);
    if auto_check.skipped_indonesian != 1 || auto_check.blocks.len() != 1 {
        return Err(format!(
            "Indonesian auto-skip check failed: skipped_indonesian={}, rendered_blocks={}",
            auto_check.skipped_indonesian,
            auto_check.blocks.len()
        ));
    }
    let cache_start = Instant::now();
    let cached_check = translation_service.translate_blocks(&[en_block]);
    let cache_ms = cache_start.elapsed().as_secs_f64() * 1000.0;
    if cached_check.stats.cache_hits != 1 {
        return Err(format!(
            "expected 1 cache hit on repeat block, got {}",
            cached_check.stats.cache_hits
        ));
    }
    log_info!(
        "[SelfTest] 6/10 Auto-Skip Indonesian & 0ms Cache OK (skipped_id={}, rendered=\"{}\", cache_hit={cache_ms:.3} ms).",
        auto_check.skipped_indonesian,
        auto_check.blocks[0].text
    );

    // 7. Capture active monitor and verify Auto Manga grayscale pixel-diff + debounce.
    let total_start = Instant::now();
    let capture_start = Instant::now();
    let mut captured = capture::capture_active_monitor()?;
    let capture_ms = capture_start.elapsed().as_secs_f64() * 1000.0;

    let thumb_start = Instant::now();
    let thumb_a = downsample_rgba_to_grayscale(
        &captured.rgba,
        captured.width,
        captured.height,
        DEFAULT_THUMB_WIDTH,
    )
    .ok_or_else(|| "downsample_rgba_to_grayscale failed on live capture".to_string())?;
    let thumb_ms = thumb_start.elapsed().as_secs_f64() * 1000.0;
    let mut thumb_shifted = thumb_a.clone();
    for px in &mut thumb_shifted.pixels {
        *px = px.wrapping_add(120);
    }
    let mut watch = AutoMangaWatch::new();
    let a0 = watch.on_frame(thumb_a.clone(), 0);
    let a1 = watch.on_frame(thumb_a.clone(), 500);
    watch.mark_overlay_visible(true);
    let a2 = watch.on_frame(thumb_shifted.clone(), 750);
    let a3 = watch.on_frame(thumb_shifted, 1250);
    if a0 != MangaAction::None
        || a1 != MangaAction::TriggerScan
        || a2 != MangaAction::HideOverlay
        || a3 != MangaAction::TriggerScan
    {
        return Err(format!(
            "AutoMangaWatch state transition mismatch: {a0:?}, {a1:?}, {a2:?}, {a3:?}"
        ));
    }
    log_info!(
        "[SelfTest] 7/10 Capture + Auto Manga Pixel-Diff OK ({} {}x{}, capture={capture_ms:.2} ms, thumb={}x{} in {thumb_ms:.2} ms, debounce=OK).",
        captured.monitor_name,
        captured.width,
        captured.height,
        thumb_a.width,
        thumb_a.height
    );

    // 8. Run fast single-pass English OCR + grouping + translate + high-opacity CPU render.
    let ocr_start = Instant::now();
    let ocr_output =
        ocr_engine.recognize_rgba(&mut captured.rgba, captured.width, captured.height)?;
    let ocr_ms = ocr_start.elapsed().as_secs_f64() * 1000.0;
    let geometry = captured.geometry;
    let capture_w = captured.width;
    let capture_h = captured.height;
    let monitor_name = captured.monitor_name.clone();
    drop(captured);

    let merge_start = Instant::now();
    let total_words = ocr_output.words.len();
    let raw_ocr_blocks =
        merge_words_into_blocks_for_language(&ocr_output.words, SourceLanguage::English);
    let raw_count = raw_ocr_blocks.len();
    let ocr_blocks: Vec<TextBlock> = raw_ocr_blocks
        .into_iter()
        .filter(|b| tlpack_core::should_translate_text(&b.text))
        .collect();
    let filtered_hud_blocks = raw_count.saturating_sub(ocr_blocks.len());
    let merge_ms = merge_start.elapsed().as_secs_f64() * 1000.0;

    let sample_screen_blocks: Vec<TextBlock> = ocr_blocks.iter().take(10).cloned().collect();
    let tr_start = Instant::now();
    let tr_out = translation_service.translate_blocks(&sample_screen_blocks);
    let tr_ms = tr_start.elapsed().as_secs_f64() * 1000.0;

    let mut renderer = OverlayRenderer::new();
    let toast = renderer.render_status_toast("Menerjemahkan...", ToastTone::Info, geometry)?;
    let render_start = Instant::now();
    let rendered = renderer.render_blocks(&tr_out.blocks, geometry, capture_w, capture_h)?;
    let render_ms = render_start.elapsed().as_secs_f64() * 1000.0;
    let total_ms = total_start.elapsed().as_secs_f64() * 1000.0;

    log_capture_summary(&CaptureSummary {
        monitor_name,
        geometry,
        ocr_tag: ocr_output.language_tag,
        target_lang: app_config.translate.target_lang.clone(),
        tone: app_config.translate.tone,
        word_count: total_words,
        filtered_hud_blocks,
        skipped_indonesian_blocks: tr_out.skipped_indonesian,
        skipped_unchanged_blocks: tr_out.skipped_unchanged,
        blocks: tr_out.pairs,
        effective_provider: tr_out.effective_provider,
        fell_back_to_instant: tr_out.fell_back_to_instant,
        fallback_reason: tr_out.fallback_reason,
        cache_stats: tr_out.stats,
        translate_error: tr_out.error_message,
        capture_ms,
        ocr_ms,
        merge_ms,
        translate_ms: tr_ms,
        render_ms,
        total_ms,
    });
    log_info!(
        "[SelfTest] 8/10 Fast Single-Pass English OCR + Translate + CPU Render OK (ocr={ocr_ms:.2} ms, translate={tr_ms:.2} ms, render={render_ms:.2} ms)."
    );

    // 9. Present via Win32 Layered Window + verify screenshot-friendly WDA_NONE +
    // click-outside dismiss hook + anti-ghost foreground watch timer setup/teardown.
    let msg_host = MessageHostWindow::new()?;
    msg_host.set_foreground_watch_timer(FOREGROUND_WATCH_INTERVAL_MS);
    msg_host.cancel_foreground_watch_timer();
    let mut click_hook = MouseClickDismissHook::new();
    click_hook.install(msg_host.hwnd())?;
    let hook_installed = click_hook.is_active();
    click_hook.uninstall();
    if !hook_installed || click_hook.is_active() {
        return Err("MouseClickDismissHook install/uninstall lifecycle check failed".to_string());
    }
    let fg_hwnd = capture::current_foreground_hwnd_raw();
    let screenshot_fg = capture::is_screenshot_or_system_overlay_foreground();

    let mut overlay = OverlayWindow::new()?;
    overlay.show(&toast)?;
    if !overlay.is_os_visible() {
        return Err("toast layered window reported IsWindowVisible == false".to_string());
    }
    let ulw_start = Instant::now();
    overlay.show(&rendered)?;
    let ulw_ms = ulw_start.elapsed().as_secs_f64() * 1000.0;
    if !overlay.is_os_visible() {
        return Err("overlay layered window reported IsWindowVisible == false".to_string());
    }
    if overlay.is_excluded_from_capture() {
        return Err(
            "overlay must stay WDA_NONE so screenshots always capture it in both Manual and Auto Manga modes"
                .to_string(),
        );
    }
    log_info!(
        "[SelfTest] 9/10 UpdateLayeredWindow + WDA_NONE + Click-Outside Hook + Anti-Ghost OK (WDA_EXCLUDE=false, click_hook=OK, fg_hwnd=0x{fg_hwnd:X}, screenshot_fg={screenshot_fg}, upload={ulw_ms:.2} ms)."
    );

    // 10. Verify RegionSelectorWindow class registration cleanly.
    let _region_selector = RegionSelectorWindow::new()?;
    log_info!(
        "[SelfTest] 10/10 RegionSelectorWindow init OK (startup_reg={}).",
        startup::is_startup_enabled()
    );

    overlay.hide();
    renderer.clear_caches();
    Ok(())
}

fn make_sample_block(text: &str, x: f32, y: f32) -> TextBlock {
    let bounds = BoundingBox::new(x, y, 260.0, 24.0);
    let word = OcrWord::new(text, bounds);
    let line = TextLine {
        text: text.to_string(),
        bounds,
        words: vec![word],
    };
    TextBlock {
        text: text.to_string(),
        bounds,
        lines: vec![line],
    }
}

fn enable_per_monitor_dpi_awareness() {
    // SAFETY: Process-wide DPI awareness call prior to window/capture initialization.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

fn post_quit(thread_id: u32) {
    if thread_id != 0 {
        // SAFETY: Posting WM_QUIT to our own main thread ID cleanly breaks GetMessageW.
        unsafe {
            let _ = PostThreadMessageW(thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}

fn install_console_ctrl_handler() {
    unsafe extern "system" fn ctrl_handler(_ctrl_type: u32) -> BOOL {
        let tid = MAIN_THREAD_ID.load(Ordering::SeqCst);
        post_quit(tid);
        BOOL(1)
    }

    // SAFETY: `ctrl_handler` is a valid extern "system" callback that only reads an atomic and posts WM_QUIT.
    unsafe {
        let _ = SetConsoleCtrlHandler(Some(ctrl_handler), true);
    }
}

struct ComMtaGuard {
    initialized: bool,
}

impl ComMtaGuard {
    fn new() -> Self {
        // SAFETY: Initializes COM MTA on the worker thread for WinRT OcrEngine calls.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Self {
            initialized: hr.is_ok(),
        }
    }
}

impl Drop for ComMtaGuard {
    fn drop(&mut self) {
        if self.initialized {
            // SAFETY: Paired with successful CoInitializeEx on the same thread.
            unsafe {
                CoUninitialize();
            }
        }
    }
}
