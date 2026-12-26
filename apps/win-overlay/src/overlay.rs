use std::ffi::c_void;
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicIsize, Ordering};

use windows::Win32::Foundation::{
    COLORREF, ERROR_CLASS_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, POINT,
    SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HBITMAP,
    HDC, HGDIOBJ, ReleaseDC, SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowExW,
    GetWindowDisplayAffinity, HHOOK, HTTRANSPARENT, HWND_MESSAGE, HWND_TOPMOST, IsWindowVisible,
    KillTimer, MA_NOACTIVATE, MSLLHOOKSTRUCT, PostMessageW, RegisterClassExW, SW_HIDE,
    SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetTimer,
    SetWindowDisplayAffinity, SetWindowPos, SetWindowsHookExW, ShowWindow, ULW_ALPHA,
    UnhookWindowsHookEx, UpdateLayeredWindow, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WH_MOUSE_LL,
    WM_APP, WM_LBUTTONDOWN, WM_MOUSEACTIVATE, WM_NCHITTEST, WM_RBUTTONDOWN, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use crate::renderer::RenderedOverlay;

const OVERLAY_CLASS_NAME: PCWSTR = w!("TLPackOverlayWindow");
const MESSAGE_HOST_CLASS_NAME: PCWSTR = w!("TLPackMessageHost");

/// Custom Win32 message posted to the message-only host window to wake the main `GetMessageW` loop.
pub const WM_APP_WAKE: u32 = WM_APP + 1;

/// Custom Win32 message posted by a second launched instance to pop open the existing Dashboard.
pub const WM_APP_SHOW_DASHBOARD: u32 = WM_APP + 2;

/// Custom Win32 message posted by [`MouseClickDismissHook`] on global left/right mouse down while
/// a manual overlay is visible (`wParam = x as i32`, `lParam = y as i32` in physical desktop px).
pub const WM_APP_MOUSE_CLICK: u32 = WM_APP + 3;

static MOUSE_HOOK_TARGET_HWND: AtomicIsize = AtomicIsize::new(0);

/// Lightweight event-driven `WH_MOUSE_LL` hook installed ONLY while a manual overlay is visible.
///
/// Immediately uninstalled when the overlay hides (0% idle overhead) and never swallows clicks:
/// mouse-move events exit in a single compare and clicks post `WM_APP_MOUSE_CLICK` asynchronously
/// before forwarding straight to `CallNextHookEx`.
pub struct MouseClickDismissHook {
    hook: Option<HHOOK>,
}

impl MouseClickDismissHook {
    pub fn new() -> Self {
        Self { hook: None }
    }

    pub fn install(&mut self, target_hwnd: HWND) -> Result<(), String> {
        if self.hook.is_some() {
            MOUSE_HOOK_TARGET_HWND.store(target_hwnd.0 as isize, Ordering::Release);
            return Ok(());
        }
        MOUSE_HOOK_TARGET_HWND.store(target_hwnd.0 as isize, Ordering::Release);
        let hinstance = current_hinstance().ok();
        // SAFETY: Installed on the main thread running `GetMessageW`; uninstalled before exit.
        let hook = unsafe {
            SetWindowsHookExW(
                WH_MOUSE_LL,
                Some(low_level_mouse_proc),
                hinstance,
                0,
            )
        }
        .map_err(|e| {
            MOUSE_HOOK_TARGET_HWND.store(0, Ordering::Release);
            format!("SetWindowsHookExW(WH_MOUSE_LL) failed: {e}")
        })?;
        self.hook = Some(hook);
        Ok(())
    }

    pub fn uninstall(&mut self) {
        MOUSE_HOOK_TARGET_HWND.store(0, Ordering::Release);
        if let Some(hook) = self.hook.take() {
            // SAFETY: Valid hook handle owned by this struct on the creating thread.
            unsafe {
                let _ = UnhookWindowsHookEx(hook);
            }
        }
    }

    pub fn is_active(&self) -> bool {
        self.hook.is_some()
    }
}

impl Drop for MouseClickDismissHook {
    fn drop(&mut self) {
        self.uninstall();
    }
}

unsafe extern "system" fn low_level_mouse_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code >= 0 {
        let msg = wparam.0 as u32;
        if msg == WM_LBUTTONDOWN || msg == WM_RBUTTONDOWN {
            let target = MOUSE_HOOK_TARGET_HWND.load(Ordering::Acquire);
            if target != 0 && lparam.0 != 0 {
                // SAFETY: Windows guarantees `lparam` points to a valid `MSLLHOOKSTRUCT` when `code >= 0`.
                let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(target as *mut c_void)),
                        WM_APP_MOUSE_CLICK,
                        WPARAM(info.pt.x as isize as usize),
                        LPARAM(info.pt.y as isize),
                    );
                }
            }
        }
    }
    // Always forward immediately so every mouse event passes through cleanly to games/apps.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// Converts overlay-local box rectangles `(x, y, w, h)` into virtual-desktop physical screen
/// coordinates using the overlay window's `(origin_x, origin_y)` top-left corner.
pub fn local_boxes_to_screen_boxes(
    origin_x: i32,
    origin_y: i32,
    local_boxes: &[(f32, f32, f32, f32)],
) -> Vec<(f32, f32, f32, f32)> {
    let ox = origin_x as f32;
    let oy = origin_y as f32;
    local_boxes
        .iter()
        .map(|&(x, y, w, h)| (ox + x, oy + y, w, h))
        .collect()
}

/// Returns `true` if physical screen click `(px, py)` falls inside any translated overlay box.
pub fn is_point_inside_any_screen_box(
    px: i32,
    py: i32,
    screen_boxes: &[(f32, f32, f32, f32)],
) -> bool {
    let x = px as f32;
    let y = py as f32;
    screen_boxes
        .iter()
        .any(|&(bx, by, bw, bh)| bw > 0.0 && bh > 0.0 && x >= bx && x <= bx + bw && y >= by && y <= by + bh)
}

/// Win32 timer ID used to automatically hide temporary status toast badges.
pub const TIMER_TOAST_HIDE: usize = 1;

/// Win32 timer ID used ONLY while a manual overlay is visible to detect window switches (anti-ghost).
pub const TIMER_FOREGROUND_WATCH: usize = 2;

/// Attempts to notify an already-running TLPack instance to show its Dashboard window.
pub fn notify_existing_instance_to_show_dashboard() -> bool {
    // SAFETY: Searches message-only windows for our unique class name and posts a custom WM_APP message.
    unsafe {
        let Ok(existing) = FindWindowExW(
            Some(HWND_MESSAGE),
            None,
            MESSAGE_HOST_CLASS_NAME,
            w!("TLPackMessageHost"),
        ) else {
            return false;
        };
        if existing.0.is_null() {
            return false;
        }
        PostMessageW(
            Some(existing),
            WM_APP_SHOW_DASHBOARD,
            WPARAM(0),
            LPARAM(0),
        )
        .is_ok()
    }
}

/// Thread-safe handle used to wake the main Win32 message loop from callbacks or worker threads.
#[derive(Clone)]
pub struct LoopWaker {
    hwnd_raw: Arc<AtomicIsize>,
}

impl LoopWaker {
    pub fn wake(&self) {
        let raw = self.hwnd_raw.load(Ordering::Acquire);
        if raw != 0 {
            // SAFETY: `raw` is a live message-only HWND invalidated to 0 before destruction.
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(raw as *mut c_void)),
                    WM_APP_WAKE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }
}

/// Invisible zero-size `HWND_MESSAGE` window that reliably receives wake signals and timers
/// even when a system tray context menu modal loop is open.
pub struct MessageHostWindow {
    hwnd: HWND,
    hwnd_raw: Arc<AtomicIsize>,
}

impl MessageHostWindow {
    pub fn new() -> Result<Self, String> {
        let hinstance = current_hinstance()?;
        register_window_class(hinstance, MESSAGE_HOST_CLASS_NAME, message_host_wnd_proc)?;

        // SAFETY: Standard Win32 message-only window created on the message-loop thread.
        let hwnd = unsafe {
            CreateWindowExW(
                Default::default(),
                MESSAGE_HOST_CLASS_NAME,
                w!("TLPackMessageHost"),
                Default::default(),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(hinstance),
                None,
            )
        }
        .map_err(|e| format!("failed to create Win32 message host window: {e}"))?;

        let hwnd_raw = Arc::new(AtomicIsize::new(hwnd.0 as isize));
        Ok(Self { hwnd, hwnd_raw })
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn waker(&self) -> LoopWaker {
        LoopWaker {
            hwnd_raw: Arc::clone(&self.hwnd_raw),
        }
    }

    pub fn set_toast_timer(&self, duration_ms: u32) {
        // SAFETY: Sets a Win32 timer owned by this thread's message host window.
        unsafe {
            let _ = SetTimer(Some(self.hwnd), TIMER_TOAST_HIDE, duration_ms, None);
        }
    }

    pub fn cancel_toast_timer(&self) {
        // SAFETY: Kills any active toast timer owned by this thread's message host window.
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_TOAST_HIDE);
        }
    }

    pub fn set_foreground_watch_timer(&self, interval_ms: u32) {
        // SAFETY: Sets a lightweight Win32 timer active only while a manual overlay is visible.
        unsafe {
            let _ = SetTimer(Some(self.hwnd), TIMER_FOREGROUND_WATCH, interval_ms, None);
        }
    }

    pub fn cancel_foreground_watch_timer(&self) {
        // SAFETY: Kills the foreground-watch timer immediately when overlay hides (0% idle CPU).
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_FOREGROUND_WATCH);
        }
    }
}

impl Drop for MessageHostWindow {
    fn drop(&mut self) {
        self.cancel_toast_timer();
        self.cancel_foreground_watch_timer();
        self.hwnd_raw.store(0, Ordering::Release);
        // SAFETY: Destroyed on the same thread that created it.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

/// Pure-Win32 transparent click-through topmost layered overlay window (0 MB VRAM).
///
/// Always uses `WDA_NONE` so the overlay remains 100% visible in screenshots (Snipping Tool,
/// `Win+Shift+S`, `PrintScreen`, OBS, Discord) in both Manual Mode and Auto Manga Mode.
/// The underlying `HWND` is created on demand when shown and destroyed immediately when hidden
/// so DWM retains zero layered surface memory while idle.
pub struct OverlayWindow {
    hinstance: HINSTANCE,
    hwnd: Option<HWND>,
}

impl OverlayWindow {
    pub fn new() -> Result<Self, String> {
        let hinstance = current_hinstance()?;
        register_window_class(hinstance, OVERLAY_CLASS_NAME, overlay_wnd_proc)?;
        Ok(Self {
            hinstance,
            hwnd: None,
        })
    }

    pub fn is_visible(&self) -> bool {
        self.hwnd.is_some()
    }

    /// Queries the Win32 OS window state (`IsWindowVisible`) for verification and diagnostics.
    pub fn is_os_visible(&self) -> bool {
        self.hwnd
            .is_some_and(|hwnd| unsafe { IsWindowVisible(hwnd).as_bool() })
    }

    /// Queries the OS display affinity to verify `WDA_NONE` is active (never hidden from screenshots).
    pub fn is_excluded_from_capture(&self) -> bool {
        let Some(hwnd) = self.hwnd else {
            return false;
        };
        let mut affinity: u32 = 0;
        // SAFETY: Valid HWND owned by this thread; `affinity` receives current display affinity flags.
        unsafe {
            GetWindowDisplayAffinity(hwnd, &mut affinity).is_ok()
                && affinity == WDA_EXCLUDEFROMCAPTURE.0
        }
    }

    /// Creates (or updates) the layered overlay window at the exact monitor coordinates and
    /// uploads the CPU-rendered premultiplied BGRA8 buffer via `UpdateLayeredWindow`.
    pub fn show(&mut self, rendered: &RenderedOverlay) -> Result<(), String> {
        let width = i32::try_from(rendered.width)
            .map_err(|_| format!("overlay width overflows i32: {}", rendered.width))?;
        let height = i32::try_from(rendered.height)
            .map_err(|_| format!("overlay height overflows i32: {}", rendered.height))?;

        if width <= 0 || height <= 0 {
            return Err("cannot show overlay with zero dimensions".to_string());
        }

        let expected_bytes = (rendered.width as usize)
            .checked_mul(rendered.height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| "overlay buffer size overflow".to_string())?;
        if rendered.bgra_premul.len() != expected_bytes {
            return Err(format!(
                "overlay pixel buffer size mismatch: got {}, expected {expected_bytes}",
                rendered.bgra_premul.len()
            ));
        }

        let hwnd = match self.hwnd {
            Some(existing) => existing,
            None => {
                let created = create_layered_hwnd(
                    self.hinstance,
                    rendered.geometry.x,
                    rendered.geometry.y,
                    width,
                    height,
                )?;
                self.hwnd = Some(created);
                created
            }
        };

        if let Err(err) = present_bgra_layered(
            hwnd,
            rendered.geometry.x,
            rendered.geometry.y,
            width,
            height,
            &rendered.bgra_premul,
        ) {
            self.hide();
            return Err(err);
        }

        // SAFETY: Show and keep topmost without activating or stealing focus from foreground apps/games.
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }

        Ok(())
    }

    /// Hides and destroys the layered overlay window so Windows DWM releases its backing surface.
    pub fn hide(&mut self) {
        if let Some(hwnd) = self.hwnd.take() {
            // SAFETY: Owned by this thread; hiding and destroying releases all DWM surface memory.
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

impl Drop for OverlayWindow {
    fn drop(&mut self) {
        self.hide();
    }
}

fn current_hinstance() -> Result<HINSTANCE, String> {
    // SAFETY: `GetModuleHandleW(None)` returns the current executable's module handle.
    let hmodule = unsafe { GetModuleHandleW(None) }
        .map_err(|e| format!("GetModuleHandleW failed: {e}"))?;
    Ok(hmodule.into())
}

fn register_window_class(
    hinstance: HINSTANCE,
    class_name: PCWSTR,
    wnd_proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
) -> Result<(), String> {
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(wnd_proc),
        hInstance: hinstance,
        lpszClassName: class_name,
        ..Default::default()
    };

    // SAFETY: `class_name` is a static wide string literal and `wc.cbSize` is properly initialized.
    let atom = unsafe { RegisterClassExW(&wc) };
    if atom == 0 {
        let err = unsafe { GetLastError() };
        if err != ERROR_CLASS_ALREADY_EXISTS {
            return Err(format!("RegisterClassExW failed: {err:?}"));
        }
    }
    Ok(())
}

fn create_layered_hwnd(
    hinstance: HINSTANCE,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) -> Result<HWND, String> {
    let ex_style = WS_EX_LAYERED
        | WS_EX_TRANSPARENT
        | WS_EX_TOPMOST
        | WS_EX_TOOLWINDOW
        | WS_EX_NOACTIVATE;

    // SAFETY: All window styles, class name, and instance handle are valid on the UI thread.
    let hwnd = unsafe {
        CreateWindowExW(
            ex_style,
            OVERLAY_CLASS_NAME,
            w!("TLPack Overlay"),
            WS_POPUP,
            x,
            y,
            width,
            height,
            None,
            None,
            Some(hinstance),
            None,
        )
    }
    .map_err(|e| format!("failed to create layered overlay window: {e}"))?;

    // Explicitly keep WDA_NONE so overlays remain 100% visible in screenshots & recordings.
    // SAFETY: `hwnd` is a live window owned by the current process on this thread.
    if let Err(err) = unsafe { SetWindowDisplayAffinity(hwnd, WDA_NONE) } {
        log_warn!("SetWindowDisplayAffinity(WDA_NONE) failed: {err}");
    }

    Ok(hwnd)
}

pub(crate) fn present_bgra_layered(
    hwnd: HWND,
    dst_x: i32,
    dst_y: i32,
    width: i32,
    height: i32,
    bgra_premul: &[u8],
) -> Result<(), String> {
    // SAFETY: Creates a temporary CPU-backed 32-bit top-down DIB section, uploads it via
    // UpdateLayeredWindow, and deterministically frees all GDI handles before returning.
    unsafe {
        let screen_dc = GetDC(None);
        if screen_dc.is_invalid() {
            return Err("GetDC(None) failed".to_string());
        }
        let _screen_dc_guard = ScreenDcGuard(screen_dc);

        let mem_dc = CreateCompatibleDC(Some(screen_dc));
        if mem_dc.is_invalid() {
            return Err("CreateCompatibleDC failed".to_string());
        }
        let _dc_guard = DcGuard(mem_dc);

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // Negative height specifies a top-down DIB matching tiny-skia row order.
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits_ptr: *mut c_void = ptr::null_mut();
        let hbmp = CreateDIBSection(
            Some(mem_dc),
            &bmi,
            DIB_RGB_COLORS,
            &mut bits_ptr,
            None,
            0,
        )
        .map_err(|e| format!("CreateDIBSection failed: {e}"))?;

        if bits_ptr.is_null() {
            let _ = DeleteObject(hbmp.into());
            return Err("CreateDIBSection returned null pixel buffer".to_string());
        }

        let _bmp_guard = BitmapGuard {
            dc: mem_dc,
            hbmp,
            old_obj: SelectObject(mem_dc, hbmp.into()),
        };

        ptr::copy_nonoverlapping(bgra_premul.as_ptr(), bits_ptr as *mut u8, bgra_premul.len());

        let dst_pt = POINT { x: dst_x, y: dst_y };
        let size = SIZE {
            cx: width,
            cy: height,
        };
        let src_pt = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };

        UpdateLayeredWindow(
            hwnd,
            Some(screen_dc),
            Some(&dst_pt),
            Some(&size),
            Some(mem_dc),
            Some(&src_pt),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        )
        .map_err(|e| format!("UpdateLayeredWindow failed: {e}"))?;
    }

    Ok(())
}

unsafe extern "system" fn message_host_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        // Belt-and-suspenders click-through & no-activate guards alongside WS_EX_TRANSPARENT | WS_EX_NOACTIVATE.
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

struct ScreenDcGuard(HDC);

impl Drop for ScreenDcGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseDC(None, self.0);
        }
    }
}

struct DcGuard(HDC);

impl Drop for DcGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteDC(self.0);
        }
    }
}

struct BitmapGuard {
    dc: HDC,
    hbmp: HBITMAP,
    old_obj: HGDIOBJ,
}

impl Drop for BitmapGuard {
    fn drop(&mut self) {
        unsafe {
            if !self.old_obj.is_invalid() {
                let _ = SelectObject(self.dc, self.old_obj);
            }
            let _ = DeleteObject(self.hbmp.into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hit_tests_clicks_inside_and_outside_screen_boxes_including_negative_multi_monitor_coords() {
        // Simulate secondary monitor anchored at (1920, -96) with two translated boxes.
        let screen_boxes =
            local_boxes_to_screen_boxes(1920, -96, &[(100.0, 20.0, 300.0, 60.0), (50.0, 200.0, 180.0, 40.0)]);
        assert_eq!(screen_boxes[0], (2020.0, -76.0, 300.0, 60.0));
        assert_eq!(screen_boxes[1], (1970.0, 104.0, 180.0, 40.0));

        // Inside box #1 (negative Y coordinate) and box #2 -> must NOT dismiss.
        assert!(is_point_inside_any_screen_box(2100, -50, &screen_boxes));
        assert!(is_point_inside_any_screen_box(2020, -76, &screen_boxes));
        assert!(is_point_inside_any_screen_box(2050, 120, &screen_boxes));

        // Outside all boxes (empty space, margin, or primary monitor) -> MUST dismiss.
        assert!(!is_point_inside_any_screen_box(2019, -50, &screen_boxes));
        assert!(!is_point_inside_any_screen_box(2100, 40, &screen_boxes));
        assert!(!is_point_inside_any_screen_box(500, 500, &screen_boxes));

        // Verify signed i32 WPARAM/LPARAM round-trip preserves negative coordinates losslessly.
        let neg_x: i32 = -320;
        let neg_y: i32 = -96;
        let wp = WPARAM(neg_x as isize as usize);
        let lp = LPARAM(neg_y as isize);
        assert_eq!(wp.0 as i32, -320);
        assert_eq!(lp.0 as i32, -96);
    }
}
