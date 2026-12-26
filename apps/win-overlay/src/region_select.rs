use std::ffi::c_void;
use std::sync::mpsc;

use windows::Win32::Foundation::{
    ERROR_CLASS_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetWindowLongPtrW, IDC_CROSS,
    LoadCursorW, RegisterClassExW, SW_HIDE, SW_SHOW, SetCursor, SetForegroundWindow,
    SetWindowLongPtrW, ShowWindow, WM_CAPTURECHANGED, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_SETCURSOR, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use crate::capture::MonitorGeometry;
use crate::overlay::{LoopWaker, present_bgra_layered};

const REGION_CLASS_NAME: PCWSTR = w!("TLPackRegionSelector");
const MIN_REGION_WIDTH: u32 = 16;
const MIN_REGION_HEIGHT: u32 = 12;

/// Monitor-relative rectangle chosen by the user via Region Select (`Alt + R`).
#[derive(Debug, Clone, Copy)]
pub struct SelectedRegion {
    pub monitor: MonitorGeometry,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Outcome emitted by [`RegionSelectorWindow`] to the main application event loop.
pub enum RegionSelectResult {
    Selected(SelectedRegion),
    Cancelled,
}

/// Interactive fullscreen crosshair selector built purely with Win32 + CPU `UpdateLayeredWindow`
/// (0 MB VRAM). Destroys its window and frees its pixel buffer immediately once closed.
pub struct RegionSelectorWindow {
    hinstance: HINSTANCE,
    hwnd: Option<HWND>,
    inner: Option<Box<SelectorState>>,
}

struct SelectorState {
    monitor: MonitorGeometry,
    width: u32,
    height: u32,
    dragging: bool,
    start_x: i32,
    start_y: i32,
    curr_x: i32,
    curr_y: i32,
    finished: bool,
    /// Reusable premultiplied BGRA8 buffer kept only while the selector is open.
    bgra: Vec<u8>,
    on_result: mpsc::Sender<RegionSelectResult>,
    waker: LoopWaker,
}

impl RegionSelectorWindow {
    pub fn new() -> Result<Self, String> {
        let hmodule = unsafe { GetModuleHandleW(None) }
            .map_err(|e| format!("GetModuleHandleW failed: {e}"))?;
        let hinstance: HINSTANCE = hmodule.into();

        let cursor = unsafe { LoadCursorW(None, IDC_CROSS) }.ok();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(region_wnd_proc),
            hInstance: hinstance,
            hCursor: cursor.unwrap_or_default(),
            lpszClassName: REGION_CLASS_NAME,
            ..Default::default()
        };

        let atom = unsafe { RegisterClassExW(&wc) };
        if atom == 0 {
            let err = unsafe { GetLastError() };
            if err != ERROR_CLASS_ALREADY_EXISTS {
                return Err(format!("RegisterClassExW(region) failed: {err:?}"));
            }
        }

        Ok(Self {
            hinstance,
            hwnd: None,
            inner: None,
        })
    }

    pub fn is_active(&self) -> bool {
        self.hwnd.is_some()
    }

    /// Opens the semi-transparent crosshair selector over `monitor`.
    pub fn start(
        &mut self,
        monitor: MonitorGeometry,
        result_tx: mpsc::Sender<RegionSelectResult>,
        waker: LoopWaker,
    ) -> Result<(), String> {
        self.close();

        if monitor.width == 0 || monitor.height == 0 {
            return Err("cannot open region selector on zero-sized monitor".to_string());
        }

        let buf_len = (monitor.width as usize)
            .checked_mul(monitor.height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| "region selector buffer overflow".to_string())?;

        let mut state = Box::new(SelectorState {
            monitor,
            width: monitor.width,
            height: monitor.height,
            dragging: false,
            start_x: 0,
            start_y: 0,
            curr_x: 0,
            curr_y: 0,
            finished: false,
            bgra: vec![0u8; buf_len],
            on_result: result_tx,
            waker,
        });

        let state_ptr = &mut *state as *mut SelectorState as isize;

        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                REGION_CLASS_NAME,
                w!("TLPack Region Select"),
                WS_POPUP,
                monitor.x,
                monitor.y,
                monitor.width as i32,
                monitor.height as i32,
                None,
                None,
                Some(self.hinstance),
                None,
            )
        }
        .map_err(|e| format!("failed to create region selector window: {e}"))?;

        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr);
        }

        state.render_frame(hwnd);

        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
        }

        self.hwnd = Some(hwnd);
        self.inner = Some(state);
        Ok(())
    }

    /// Closes the selector window immediately and frees its full-monitor pixel buffer.
    pub fn close(&mut self) {
        if let Some(hwnd) = self.hwnd.take() {
            unsafe {
                let _ = ReleaseCapture();
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let _ = ShowWindow(hwnd, SW_HIDE);
                let _ = DestroyWindow(hwnd);
            }
        }
        // Drops `SelectorState` including its `bgra` buffer immediately.
        self.inner = None;
    }
}

impl Drop for RegionSelectorWindow {
    fn drop(&mut self) {
        self.close();
    }
}

impl SelectorState {
    fn selection_rect(&self) -> Option<(u32, u32, u32, u32)> {
        if !self.dragging {
            return None;
        }
        let max_x = self.width.saturating_sub(1) as i32;
        let max_y = self.height.saturating_sub(1) as i32;
        let x0 = self.start_x.min(self.curr_x).clamp(0, max_x) as u32;
        let y0 = self.start_y.min(self.curr_y).clamp(0, max_y) as u32;
        let x1 = self.start_x.max(self.curr_x).clamp(0, max_x) as u32;
        let y1 = self.start_y.max(self.curr_y).clamp(0, max_y) as u32;
        let w = x1.saturating_sub(x0);
        let h = y1.saturating_sub(y0);
        if w >= 2 && h >= 2 {
            Some((x0, y0, w, h))
        } else {
            None
        }
    }

    fn render_frame(&mut self, hwnd: HWND) {
        // Premultiplied BGRA8 dark dim veil (alpha=104, color RGB=(8, 12, 20)).
        // premul: B = (20 * 104)/255 = 8, G = (12 * 104)/255 = 5, R = (8 * 104)/255 = 3, A = 104.
        const DIM_PIXEL: [u8; 4] = [8, 5, 3, 104];
        for px in self.bgra.as_chunks_mut::<4>().0 {
            *px = DIM_PIXEL;
        }

        let w = self.width as usize;
        let h = self.height as usize;

        if let Some((rx, ry, rw, rh)) = self.selection_rect() {
            let x0 = rx as usize;
            let y0 = ry as usize;
            let x1 = (rx + rw).min(self.width) as usize;
            let y1 = (ry + rh).min(self.height) as usize;

            // Keep inside cutout nearly transparent (alpha=16) so pointer hit-testing remains solid
            // while game text inside the dragged box is crystal clear!
            const CUTOUT_PIXEL: [u8; 4] = [14, 10, 4, 16];
            for y in y0..y1 {
                let row_start = y * w;
                for x in x0..x1 {
                    let idx = (row_start + x) * 4;
                    self.bgra[idx..idx + 4].copy_from_slice(&CUTOUT_PIXEL);
                }
            }

            // Crisp 2px bright cyan border (#38BDF8 -> BGRA [248, 189, 56, 255]).
            const BORDER_PIXEL: [u8; 4] = [248, 189, 56, 255];
            let border = ((2.0 * self.monitor.scale_factor).round() as usize).clamp(2, 4);

            for y in y0..y1 {
                let on_h_edge = y < y0 + border || y + border >= y1;
                let row_start = y * w;
                if on_h_edge {
                    for x in x0..x1 {
                        let idx = (row_start + x) * 4;
                        self.bgra[idx..idx + 4].copy_from_slice(&BORDER_PIXEL);
                    }
                } else {
                    for x in x0..(x0 + border).min(x1) {
                        let idx = (row_start + x) * 4;
                        self.bgra[idx..idx + 4].copy_from_slice(&BORDER_PIXEL);
                    }
                    for x in x1.saturating_sub(border).max(x0)..x1 {
                        let idx = (row_start + x) * 4;
                        self.bgra[idx..idx + 4].copy_from_slice(&BORDER_PIXEL);
                    }
                }
            }
        } else {
            // Subtle top-center cyan accent bar hinting that drag-selection is active.
            let bar_w = ((320.0 * self.monitor.scale_factor).round() as usize).min(w);
            let bar_h = ((4.0 * self.monitor.scale_factor).round() as usize).clamp(3, 6);
            let bx0 = (w.saturating_sub(bar_w)) / 2;
            let by0 = ((12.0 * self.monitor.scale_factor).round() as usize).min(h.saturating_sub(bar_h));
            const HINT_PIXEL: [u8; 4] = [248, 189, 56, 230];
            for y in by0..(by0 + bar_h).min(h) {
                let row = y * w;
                for x in bx0..(bx0 + bar_w).min(w) {
                    let idx = (row + x) * 4;
                    self.bgra[idx..idx + 4].copy_from_slice(&HINT_PIXEL);
                }
            }
        }

        let _ = present_bgra_layered(
            hwnd,
            self.monitor.x,
            self.monitor.y,
            self.width as i32,
            self.height as i32,
            &self.bgra,
        );
    }

    fn emit_result(&mut self, result: RegionSelectResult) {
        if self.finished {
            return;
        }
        self.finished = true;
        let _ = self.on_result.send(result);
        self.waker.wake();
    }
}

#[inline]
fn signed_loword(lp: LPARAM) -> i32 {
    (lp.0 as i16) as i32
}

#[inline]
fn signed_hiword(lp: LPARAM) -> i32 {
    ((lp.0 >> 16) as i16) as i32
}

unsafe extern "system" fn region_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut c_void as *mut SelectorState;
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    // SAFETY: `ptr` points to the heap-allocated `Box<SelectorState>` owned by `RegionSelectorWindow`
    // on the same UI thread and is zeroed before destruction.
    let state = unsafe { &mut *ptr };

    match msg {
        WM_SETCURSOR => {
            if let Ok(cross) = unsafe { LoadCursorW(None, IDC_CROSS) } {
                unsafe {
                    SetCursor(Some(cross));
                }
            }
            LRESULT(1)
        }
        WM_LBUTTONDOWN => {
            state.dragging = true;
            state.start_x = signed_loword(lparam);
            state.start_y = signed_hiword(lparam);
            state.curr_x = state.start_x;
            state.curr_y = state.start_y;
            unsafe {
                let _ = SetCapture(hwnd);
            }
            state.render_frame(hwnd);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if state.dragging {
                state.curr_x = signed_loword(lparam);
                state.curr_y = signed_hiword(lparam);
                state.render_frame(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if state.dragging {
                state.curr_x = signed_loword(lparam);
                state.curr_y = signed_hiword(lparam);
                let rect = state.selection_rect();
                state.dragging = false;
                unsafe {
                    let _ = ReleaseCapture();
                }

                if let Some((x, y, width, height)) = rect
                    && width >= MIN_REGION_WIDTH
                    && height >= MIN_REGION_HEIGHT
                {
                    state.emit_result(RegionSelectResult::Selected(SelectedRegion {
                        monitor: state.monitor,
                        x,
                        y,
                        width,
                        height,
                    }));
                } else {
                    state.emit_result(RegionSelectResult::Cancelled);
                }
            }
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            state.dragging = false;
            unsafe {
                let _ = ReleaseCapture();
            }
            state.emit_result(RegionSelectResult::Cancelled);
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 as u16 == VK_ESCAPE.0 {
                state.dragging = false;
                unsafe {
                    let _ = ReleaseCapture();
                }
                state.emit_result(RegionSelectResult::Cancelled);
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_CAPTURECHANGED => {
            if state.dragging && !state.finished {
                state.dragging = false;
                state.emit_result(RegionSelectResult::Cancelled);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
