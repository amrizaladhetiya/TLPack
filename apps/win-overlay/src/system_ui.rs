use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

use windows::Win32::Foundation::HGLOBAL;
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{PCWSTR, w};

/// Win32 clipboard format `CF_UNICODETEXT` (UTF-16LE null-terminated string).
const CF_UNICODETEXT: u32 = 13;

/// Opens an HTTPS URL (e.g. Groq Console or Google AI Studio) in the user's default browser.
pub fn open_url_in_browser(url: &str) -> Result<(), String> {
    let wide = to_wide(url);
    // SAFETY: Standard Win32 ShellExecuteW with static verb and owned null-terminated UTF-16 URL.
    let res = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    if (res.0 as isize) <= 32 {
        return Err(format!(
            "gagal membuka browser untuk '{url}' (code={})",
            res.0 as isize
        ));
    }
    Ok(())
}

/// Reads plain Unicode text from the Windows Clipboard (`GetClipboardData(CF_UNICODETEXT)`),
/// stripping surrounding whitespace, quotes, and newlines so pasted API keys are clean.
pub fn read_cleaned_clipboard_api_key() -> Result<String, String> {
    let raw = read_clipboard_unicode_text()?;
    let cleaned: String = raw
        .trim()
        .trim_matches(|c| c == '"' || c == '\'')
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();

    if cleaned.len() < 12 {
        return Err(
            "Clipboard tidak berisi API key yang valid (salin key dari browser lalu klik Tempel lagi)."
                .to_string(),
        );
    }

    Ok(cleaned)
}

fn read_clipboard_unicode_text() -> Result<String, String> {
    // SAFETY: Standard Win32 clipboard lock sequence with deterministic GlobalUnlock & CloseClipboard.
    unsafe {
        OpenClipboard(None).map_err(|e| format!("gagal membuka clipboard Windows: {e}"))?;
        let _clip_guard = ClipboardGuard;

        let handle = GetClipboardData(CF_UNICODETEXT)
            .map_err(|_| "Clipboard kosong atau bukan teks.".to_string())?;
        if handle.is_invalid() {
            return Err("Clipboard tidak berisi teks.".to_string());
        }

        let hglobal = HGLOBAL(handle.0);
        let ptr = GlobalLock(hglobal) as *const u16;
        if ptr.is_null() {
            return Err("Gagal membaca memori clipboard.".to_string());
        }

        // Scan up to 4096 UTF-16 code units for NUL terminator.
        let mut len = 0usize;
        while len < 4096 && *ptr.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(ptr, len);
        let text = String::from_utf16_lossy(slice);
        let _ = GlobalUnlock(hglobal);
        Ok(text)
    }
}

struct ClipboardGuard;

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}
