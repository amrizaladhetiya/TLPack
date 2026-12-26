use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, GetLastError, HANDLE,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegDeleteValueW,
    RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONINFORMATION, MB_OK, MessageBoxW};
use windows::core::{PCWSTR, w};

const RUN_SUBKEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const RUN_VALUE_NAME: PCWSTR = w!("TLPack");
const SINGLE_INSTANCE_MUTEX: PCWSTR = w!("Local\\TLPack_WinOverlay_SingleInstance");

/// Process-wide named mutex preventing duplicate instances from fighting over `Alt + T`.
pub struct SingleInstanceGuard {
    handle: HANDLE,
}

impl SingleInstanceGuard {
    pub fn acquire() -> Result<Self, String> {
        // SAFETY: Standard Win32 CreateMutexW with a static wide string literal.
        let handle = unsafe { CreateMutexW(None, false, SINGLE_INSTANCE_MUTEX) }
            .map_err(|e| format!("CreateMutexW failed: {e}"))?;

        let last_err = unsafe { GetLastError() };
        if last_err == ERROR_ALREADY_EXISTS {
            unsafe {
                let _ = CloseHandle(handle);
            }
            return Err("another instance of TLPack is already running".to_string());
        }

        Ok(Self { handle })
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.handle.is_invalid() {
            // SAFETY: Releases our owned mutex handle cleanly on exit.
            unsafe {
                let _ = CloseHandle(self.handle);
            }
        }
    }
}

/// Shows a lightweight native Windows info dialog when a second instance is launched.
pub fn show_already_running_notice() {
    // SAFETY: Static UTF-16 literals passed to standard Win32 MessageBoxW.
    unsafe {
        MessageBoxW(
            None,
            w!("TLPack sudah berjalan di background (System Tray).\n\nTekan Alt + T atau klik kanan ikon TLPack di pojok kanan bawah taskbar."),
            w!("TLPack Screen Translator"),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

/// Returns `true` if `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\TLPack` exists.
pub fn is_startup_enabled() -> bool {
    let mut hkey = HKEY::default();
    // SAFETY: Read-only query on current user's Run registry key.
    let status = unsafe {
        RegOpenKeyExW(HKEY_CURRENT_USER, RUN_SUBKEY, Some(0), KEY_READ, &mut hkey)
    };
    if status.is_err() {
        return false;
    }
    let _guard = RegKeyGuard(hkey);

    let mut data_len: u32 = 0;
    let query = unsafe {
        RegQueryValueExW(hkey, RUN_VALUE_NAME, None, None, None, Some(&mut data_len))
    };
    query.is_ok() && data_len > 2
}

/// Adds or removes the current executable from `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
pub fn set_startup_enabled(enable: bool) -> Result<bool, String> {
    let mut hkey = HKEY::default();
    // SAFETY: Opens current user's Run registry key with write access.
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            RUN_SUBKEY,
            Some(0),
            KEY_SET_VALUE,
            &mut hkey,
        )
    };
    if status.is_err() {
        return Err(format!("failed to open HKCU Run registry key: {status:?}"));
    }
    let _guard = RegKeyGuard(hkey);

    if enable {
        let exe_path = std::env::current_exe()
            .map_err(|e| format!("failed to resolve current executable path: {e}"))?;
        let quoted = format!("\"{}\" --background", exe_path.display());
        let wide: Vec<u16> = OsStr::new(&quoted)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: `wide` is a valid NUL-terminated UTF-16 slice viewed as raw bytes for REG_SZ.
        let bytes = unsafe {
            std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * size_of::<u16>())
        };

        let set_status =
            unsafe { RegSetValueExW(hkey, RUN_VALUE_NAME, Some(0), REG_SZ, Some(bytes)) };
        if set_status.is_err() {
            return Err(format!(
                "failed to write startup registry value: {set_status:?}"
            ));
        }
    } else {
        let del_status = unsafe { RegDeleteValueW(hkey, RUN_VALUE_NAME) };
        if del_status.is_err() && del_status != ERROR_FILE_NOT_FOUND {
            return Err(format!(
                "failed to remove startup registry value: {del_status:?}"
            ));
        }
    }

    Ok(is_startup_enabled())
}

struct RegKeyGuard(HKEY);

impl Drop for RegKeyGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}
