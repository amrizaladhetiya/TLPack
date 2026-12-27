use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use tlpack_core::{
    ReleaseInfo, WindowsDistKind, parse_latest_windows_release, parse_sha256_for_asset, sha256_hex,
};

use crate::http::WinHttpClient;

const RELEASES_API_URL: &str =
    "https://api.github.com/repos/amrizaladhetiya/TLPack/releases?per_page=15";
const CHECK_TIMEOUT_MS: u32 = 10_000;
const DOWNLOAD_TIMEOUT_MS: u32 = 60_000;
const MAX_UPDATE_DOWNLOAD_BYTES: u64 = 64 * 1024 * 1024;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Detects whether this TLPack Windows binary is running as an Inno Setup installation or a
/// standalone/portable folder (`portable.flag` or workspace build).
pub fn detect_distribution_kind() -> WindowsDistKind {
    if let Ok(exe_path) = std::env::current_exe()
        && let Some(exe_dir) = exe_path.parent()
    {
        if exe_dir.join("portable.flag").is_file() || exe_dir.join("Cargo.toml").is_file() {
            return WindowsDistKind::Portable;
        }
        // Cargo target builds -> treat as portable when testing updates locally.
        for ancestor in exe_dir.ancestors().take(4) {
            if ancestor
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("target"))
            {
                return WindowsDistKind::Portable;
            }
        }
        // Inno Setup always writes `unins000.exe` next to installed `TLPack.exe`.
        if exe_dir.join("unins000.exe").is_file() {
            return WindowsDistKind::Installer;
        }
    }
    WindowsDistKind::Portable
}

/// Checks GitHub Releases API (~2–4 KB JSON) for a stable Windows release newer than the running
/// binary (`env!("CARGO_PKG_VERSION")`).
pub fn check_for_update() -> Result<Option<ReleaseInfo>, String> {
    let dist_kind = detect_distribution_kind();
    let client = WinHttpClient::new(CHECK_TIMEOUT_MS)?;
    let resp = client.get(
        RELEASES_API_URL,
        &[
            ("Accept", "application/vnd.github+json"),
            ("X-GitHub-Api-Version", "2022-11-28"),
        ],
    )?;

    if !(200..300).contains(&resp.status) {
        return Err(format!("GitHub API HTTP {}", resp.status));
    }

    let body = resp.text_lossy();
    parse_latest_windows_release(&body, env!("CARGO_PKG_VERSION"), dist_kind)
}

/// Downloads the release asset into `%TEMP%\TLPack-Update`, verifies its SHA-256 against
/// `SHA256SUMS.txt` when available, and spawns the silent installer or portable swapper.
///
/// After returning `Ok(())`, the caller should exit TLPack cleanly so the file swap succeeds.
pub fn download_and_launch_update<F>(info: &ReleaseInfo, mut on_progress: F) -> Result<(), String>
where
    F: FnMut(u8),
{
    let update_dir = std::env::temp_dir().join("TLPack-Update");
    let _ = fs::remove_dir_all(&update_dir);
    fs::create_dir_all(&update_dir)
        .map_err(|e| format!("gagal membuat folder sementara update: {e}"))?;

    let dest_path = update_dir.join(&info.asset_name);
    let client = WinHttpClient::new(DOWNLOAD_TIMEOUT_MS)?;

    let mut last_pct: u8 = 0;
    on_progress(0);
    let expected_size = if info.asset_size_bytes > 0 {
        Some(info.asset_size_bytes)
    } else {
        None
    };

    client.download_to_file(
        &info.download_url,
        &[("Accept", "application/octet-stream")],
        &dest_path,
        MAX_UPDATE_DOWNLOAD_BYTES,
        |downloaded, header_total| {
            let total = header_total.or(expected_size).unwrap_or(0);
            if let Some(raw_pct) = downloaded.saturating_mul(100).checked_div(total) {
                let pct = raw_pct.min(100) as u8;
                if pct != last_pct {
                    last_pct = pct;
                    on_progress(pct);
                }
            }
        },
    )?;
    on_progress(100);

    // Cryptographic SHA-256 integrity verification against SHA256SUMS.txt (if published).
    if let Some(sums_url) = info.checksums_url.as_deref() {
        let sums_client = WinHttpClient::new(CHECK_TIMEOUT_MS)?;
        if let Ok(sums_resp) = sums_client.get(sums_url, &[("Accept", "text/plain")])
            && (200..300).contains(&sums_resp.status)
            && let Some(expected_hash) =
                parse_sha256_for_asset(&sums_resp.text_lossy(), &info.asset_name)
        {
            let file_bytes = fs::read(&dest_path)
                .map_err(|e| format!("gagal membaca file update untuk verifikasi SHA-256: {e}"))?;
            let actual_hash = sha256_hex(&file_bytes);
            if actual_hash != expected_hash {
                let _ = fs::remove_file(&dest_path);
                return Err("Verifikasi SHA-256 gagal — file unduhan rusak, dibatalkan.".to_string());
            }
            log_info!(
                "Update SHA-256 verified OK for {} ({actual_hash}).",
                info.asset_name
            );
        }
    }

    if info.asset_name.to_ascii_lowercase().ends_with(".exe") {
        launch_silent_installer(&dest_path)
    } else if info.asset_name.to_ascii_lowercase().ends_with(".zip") {
        launch_portable_zip_swap(&dest_path, &update_dir)
    } else {
        Err(format!("format paket update tidak dikenali: {}", info.asset_name))
    }
}

fn launch_silent_installer(installer_exe: &Path) -> Result<(), String> {
    log_info!(
        "Launching silent Inno Setup update: {}",
        installer_exe.display()
    );
    Command::new(installer_exe)
        .args([
            "/SILENT",
            "/SP-",
            "/CLOSEAPPLICATIONS",
            "/RESTARTAPPLICATIONS",
        ])
        .spawn()
        .map_err(|e| format!("gagal menjalankan installer update: {e}"))?;
    Ok(())
}

fn launch_portable_zip_swap(zip_path: &Path, update_dir: &Path) -> Result<(), String> {
    let current_exe = std::env::current_exe()
        .map_err(|e| format!("gagal menentukan lokasi TLPack.exe saat ini: {e}"))?;
    let extract_dir = update_dir.join("extracted");
    let _ = fs::remove_dir_all(&extract_dir);
    fs::create_dir_all(&extract_dir)
        .map_err(|e| format!("gagal membuat folder ekstrak portable: {e}"))?;

    // Extract zip using built-in Windows PowerShell Expand-Archive (zero external zip crates).
    let ps_cmd = format!(
        "Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force",
        escape_ps_single(&zip_path.to_string_lossy()),
        escape_ps_single(&extract_dir.to_string_lossy()),
    );
    let status = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &ps_cmd])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| format!("gagal mengekstrak paket portable: {e}"))?;
    if !status.success() {
        return Err(format!("ekstrak paket portable gagal (exit={status})"));
    }

    let new_exe = find_exe_in_dir(&extract_dir)
        .ok_or_else(|| "TLPack.exe tidak ditemukan di dalam arsip portable.".to_string())?;

    let script_path = update_dir.join("apply_portable_update.cmd");
    let script = format!(
        "@echo off\r\n\
         ping 127.0.0.1 -n 3 > nul\r\n\
         copy /Y \"{}\" \"{}\" > nul\r\n\
         start \"\" \"{}\"\r\n",
        new_exe.display(),
        current_exe.display(),
        current_exe.display()
    );
    fs::write(&script_path, script)
        .map_err(|e| format!("gagal menulis skrip swap portable: {e}"))?;

    log_info!(
        "Launching portable TLPack.exe self-swap: {} -> {}",
        new_exe.display(),
        current_exe.display()
    );
    Command::new("cmd.exe")
        .args(["/C", &script_path.to_string_lossy()])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("gagal menjalankan swap portable: {e}"))?;
    Ok(())
}

fn find_exe_in_dir(dir: &Path) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file()
            && path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("TLPack.exe"))
        {
            return Some(path);
        }
        if path.is_dir()
            && let Some(found) = find_exe_in_dir(&path)
        {
            return Some(found);
        }
    }
    None
}

fn escape_ps_single(input: &str) -> String {
    input.replace('\'', "''")
}
