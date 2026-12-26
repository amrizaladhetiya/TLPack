use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, POINT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GetAncestor, GetClassNameW, GetCursorPos, GetForegroundWindow, GetWindowTextW,
    GetWindowThreadProcessId, WindowFromPoint,
};
use windows::core::PWSTR;
use xcap::Monitor;

/// Physical pixel geometry and DPI scale factor of the captured monitor on the virtual desktop.
///
/// Under `DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2`, `(x, y)` and `(width, height)` match
/// Win32 `UpdateLayeredWindow` destination coordinates 1:1 across multi-monitor and mixed-DPI setups.
#[derive(Debug, Clone, Copy)]
pub struct MonitorGeometry {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale_factor: f32,
}

/// Raw RGBA8 screenshot captured from the active monitor.
pub struct CapturedScreen {
    pub monitor_name: String,
    pub geometry: MonitorGeometry,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Queries the active monitor's physical geometry without capturing pixels (used for status toasts).
pub fn active_monitor_geometry() -> Result<MonitorGeometry, String> {
    let monitor = resolve_active_monitor()?;
    monitor_geometry(&monitor)
}

/// Returns the raw HWND of the currently focused foreground window (`0` if none).
pub fn current_foreground_hwnd_raw() -> isize {
    // SAFETY: Standard Win32 read-only foreground window query.
    unsafe { GetForegroundWindow().0 as isize }
}

/// Returns `true` when the currently focused foreground window belongs to this TLPack process
/// (e.g., the Dashboard window), so Auto Manga Mode pauses automatically while the user edits settings.
pub fn is_own_process_foreground() -> bool {
    // SAFETY: Standard read-only Win32 queries for foreground window PID and current PID.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return false;
        }
        let mut fg_pid: u32 = 0;
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut fg_pid));
        fg_pid != 0 && fg_pid == GetCurrentProcessId()
    }
}

/// Returns `true` when the currently focused foreground window is a Windows screenshot/snipping
/// tool (e.g. `Win+Shift+S`, `PrintScreen`, Snipping Tool, ShareX, Lightshot, Game Bar, NVIDIA
/// Overlay) or transient system tray/notification shell window.
///
/// Exempting these windows ensures taking a screenshot NEVER triggers Auto Manga foreground-hide
/// or Manual Anti-Ghost hide.
pub fn is_screenshot_or_system_overlay_foreground() -> bool {
    // SAFETY: Read-only Win32 queries on the current foreground HWND.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return false;
        }

        let mut fg_pid: u32 = 0;
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut fg_pid));
        let exe_name = (fg_pid != 0)
            .then(|| query_process_exe_basename(fg_pid))
            .flatten();

        if let Some(ref exe) = exe_name
            && is_screenshot_process_name(exe)
        {
            return true;
        }

        let class_name = query_window_class(hwnd);
        let title = query_window_title(hwnd);
        is_screenshot_window_class_or_title(&class_name, &title, exe_name.as_deref())
    }
}

/// Returns `true` when the actual window underneath screen point `(x, y)` belongs to TLPack itself
/// or to an active screenshot/snipping tool (so dragging in Snipping Tool or clicking Dashboard
/// never inadvertently triggers click-outside dismiss).
pub fn is_point_over_screenshot_or_own_window(x: i32, y: i32) -> bool {
    // SAFETY: Standard read-only Win32 hit-test & process/window inspection.
    unsafe {
        let mut hwnd = WindowFromPoint(POINT { x, y });
        if hwnd.0.is_null() {
            return false;
        }
        let root = GetAncestor(hwnd, GA_ROOT);
        if !root.0.is_null() {
            hwnd = root;
        }

        let mut pid: u32 = 0;
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid != 0 && pid == GetCurrentProcessId() {
            return true;
        }

        let exe_name = (pid != 0)
            .then(|| query_process_exe_basename(pid))
            .flatten();
        if let Some(ref exe) = exe_name
            && is_screenshot_process_name(exe)
            && !exe.eq_ignore_ascii_case("shellexperiencehost.exe")
        {
            return true;
        }

        let class_name = query_window_class(hwnd);
        let class_lower = class_name.trim().to_ascii_lowercase();
        if class_lower.starts_with("microsoft-windows-snipper") {
            return true;
        }

        let is_uwp_or_unknown = match exe_name.as_deref() {
            None => true,
            Some(exe) => exe.eq_ignore_ascii_case("applicationframehost.exe"),
        };
        if is_uwp_or_unknown || class_lower == "windows.ui.core.corewindow" {
            let title_lower = query_window_title(hwnd).trim().to_ascii_lowercase();
            if title_lower.contains("snipping tool")
                || title_lower.contains("screen snipping")
                || title_lower.contains("screen clipping")
                || title_lower.contains("snip & sketch")
            {
                return true;
            }
        }

        false
    }
}

fn query_process_exe_basename(pid: u32) -> Option<String> {
    struct HandleGuard(HANDLE);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    // SAFETY: Opens target process with minimal read-only query rights and releases handle via RAII.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let _guard = HandleGuard(handle);

        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .ok()?;
        let full_path = String::from_utf16_lossy(&buf[..len as usize]);
        full_path
            .rsplit(['\\', '/'])
            .next()
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
    }
}

fn query_window_class(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: Valid stack buffer passed to GetClassNameW.
    let len = unsafe { GetClassNameW(hwnd, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..len.min(buf.len())])
}

fn query_window_title(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: Valid stack buffer passed to GetWindowTextW.
    let len = unsafe { GetWindowTextW(hwnd, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..len.min(buf.len())])
}

pub(crate) fn is_screenshot_process_name(exe_name: &str) -> bool {
    matches!(
        exe_name.trim().to_ascii_lowercase().as_str(),
        "screenclippinghost.exe"
            | "snippingtool.exe"
            | "screensketch.exe"
            | "sharex.exe"
            | "lightshot.exe"
            | "greenshot.exe"
            | "flameshot.exe"
            | "picpick.exe"
            | "gyazo.exe"
            | "gyazowin.exe"
            | "snagit32.exe"
            | "snagit64.exe"
            | "snagitcapture.exe"
            | "snagiteditor.exe"
            | "fscapture.exe"
            | "gamebar.exe"
            | "gamebarftserver.exe"
            | "nvidia overlay.exe"
            | "nvidia share.exe"
            | "radeonsoftware.exe"
            | "shellexperiencehost.exe"
    )
}

pub(crate) fn is_screenshot_window_class_or_title(
    class_name: &str,
    title: &str,
    exe_name: Option<&str>,
) -> bool {
    let class_lower = class_name.trim().to_ascii_lowercase();
    if matches!(
        class_lower.as_str(),
        "shell_traywnd"
            | "shell_secondarytraywnd"
            | "notifyiconoverflowwindow"
            | "toplevelwindowforoverflowxamlisland"
            | "xaml_windowedpopupclass"
    ) || class_lower.starts_with("microsoft-windows-snipper")
    {
        return true;
    }

    let is_uwp_or_unknown_host = match exe_name {
        None => true,
        Some(exe) => matches!(
            exe.trim().to_ascii_lowercase().as_str(),
            "applicationframehost.exe" | "explorer.exe"
        ),
    };

    if is_uwp_or_unknown_host || class_lower == "windows.ui.core.corewindow" {
        let title_lower = title.trim().to_ascii_lowercase();
        if title_lower.contains("snipping tool")
            || title_lower.contains("screen snipping")
            || title_lower.contains("screen clipping")
            || title_lower.contains("snip & sketch")
        {
            return true;
        }
    }

    false
}

/// Captures the specific monitor matching `geometry` (used by Region Select so multi-monitor
/// selections always capture the exact monitor where the user dragged).
pub fn capture_monitor_for_geometry(geometry: MonitorGeometry) -> Result<CapturedScreen, String> {
    let center_x = geometry.x + (geometry.width as i32 / 2);
    let center_y = geometry.y + (geometry.height as i32 / 2);
    let monitor = Monitor::from_point(center_x, center_y)
        .or_else(|_| resolve_active_monitor().map_err(|e| e.to_string()))?;
    capture_monitor(&monitor)
}

/// Captures the currently active monitor into an RGBA8 pixel buffer along with its exact
/// virtual-desktop physical coordinates and DPI scale factor.
///
/// Monitor selection order:
/// 1. Monitor hosting the current foreground window (best for games and manga readers).
/// 2. Monitor under the mouse cursor.
/// 3. Primary monitor (or first available monitor).
pub fn capture_active_monitor() -> Result<CapturedScreen, String> {
    let monitor = resolve_active_monitor()?;
    capture_monitor(&monitor)
}

fn capture_monitor(monitor: &Monitor) -> Result<CapturedScreen, String> {
    let monitor_name = monitor
        .name()
        .unwrap_or_else(|_| "Unknown Monitor".to_string());

    let mut geometry = monitor_geometry(monitor)?;

    let image = monitor
        .capture_image()
        .map_err(|e| format!("failed to capture monitor '{monitor_name}': {e}"))?;

    let width = image.width();
    let height = image.height();
    if geometry.width == 0 {
        geometry.width = width;
    }
    if geometry.height == 0 {
        geometry.height = height;
    }
    let rgba = image.into_raw();

    Ok(CapturedScreen {
        monitor_name,
        geometry,
        width,
        height,
        rgba,
    })
}

fn monitor_geometry(monitor: &Monitor) -> Result<MonitorGeometry, String> {
    let x = monitor
        .x()
        .map_err(|e| format!("failed to query monitor X origin: {e}"))?;
    let y = monitor
        .y()
        .map_err(|e| format!("failed to query monitor Y origin: {e}"))?;
    let width = monitor.width().unwrap_or(0);
    let height = monitor.height().unwrap_or(0);
    let scale_factor = monitor.scale_factor().unwrap_or(1.0).clamp(0.5, 4.0);

    Ok(MonitorGeometry {
        x,
        y,
        width,
        height,
        scale_factor,
    })
}

fn resolve_active_monitor() -> Result<Monitor, String> {
    if let Some((cx, cy)) = foreground_monitor_center()
        && let Ok(monitor) = Monitor::from_point(cx, cy)
    {
        return Ok(monitor);
    }

    if let Some((x, y)) = cursor_position()
        && let Ok(monitor) = Monitor::from_point(x, y)
    {
        return Ok(monitor);
    }

    let monitors = Monitor::all().map_err(|e| format!("failed to enumerate monitors: {e}"))?;
    if let Some(primary) = monitors
        .iter()
        .find(|m| m.is_primary().unwrap_or(false))
        .cloned()
    {
        return Ok(primary);
    }

    monitors
        .into_iter()
        .next()
        .ok_or_else(|| "no display monitors found".to_string())
}

fn foreground_monitor_center() -> Option<(i32, i32)> {
    // SAFETY: Standard Win32 user32/gdi32 read-only queries with zeroed POD struct.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return None;
        }

        let hmonitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if hmonitor.0.is_null() {
            return None;
        }

        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };

        if !GetMonitorInfoW(hmonitor, &mut info).as_bool() {
            return None;
        }

        let rect = info.rcMonitor;
        let cx = rect.left + (rect.right - rect.left) / 2;
        let cy = rect.top + (rect.bottom - rect.top) / 2;
        Some((cx, cy))
    }
}

fn cursor_position() -> Option<(i32, i32)> {
    let mut pt = POINT::default();
    // SAFETY: `pt` is a valid mutable stack struct passed to GetCursorPos.
    if unsafe { GetCursorPos(&mut pt) }.is_ok() {
        Some((pt.x, pt.y))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_windows_and_third_party_screenshot_tools() {
        for exe in [
            "ScreenClippingHost.exe",
            "SnippingTool.exe",
            "ScreenSketch.exe",
            "ShareX.exe",
            "Lightshot.exe",
            "Greenshot.exe",
            "Flameshot.exe",
            "GameBar.exe",
            "NVIDIA Overlay.exe",
            "ShellExperienceHost.exe",
        ] {
            assert!(
                is_screenshot_process_name(exe),
                "expected {exe} to be recognized as screenshot/system overlay"
            );
        }

        for normal in ["chrome.exe", "msedge.exe", "firefox.exe", "notepad.exe", "Code.exe"] {
            assert!(
                !is_screenshot_process_name(normal),
                "normal app {normal} must NOT be exempt from foreground switch"
            );
        }
    }

    #[test]
    fn recognizes_uwp_snipping_host_and_taskbar_without_false_positives_on_browsers() {
        assert!(is_screenshot_window_class_or_title(
            "ApplicationFrameWindow",
            "Snipping Tool",
            Some("ApplicationFrameHost.exe"),
        ));
        assert!(is_screenshot_window_class_or_title(
            "Windows.UI.Core.CoreWindow",
            "Screen Snipping",
            None,
        ));
        assert!(is_screenshot_window_class_or_title(
            "Shell_TrayWnd",
            "",
            Some("explorer.exe"),
        ));
        assert!(is_screenshot_window_class_or_title(
            "Microsoft-Windows-SnipperToolbar",
            "Snipping Tool",
            None,
        ));

        // Reading a webpage about Snipping Tool inside Chrome must NOT be falsely exempted.
        assert!(!is_screenshot_window_class_or_title(
            "Chrome_WidgetWin_1",
            "Snipping Tool - Wikipedia - Google Chrome",
            Some("chrome.exe"),
        ));
    }
}
