use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use windows::Win32::System::SystemInformation::GetLocalTime;

const MAX_LOG_BYTES: u64 = 1024 * 1024; // Rotate tlpack.log -> tlpack.log.1 at 1 MiB.

struct FileLogger {
    path: PathBuf,
    file: Option<File>,
    writes_since_check: u32,
}

static LOGGER: OnceLock<Mutex<FileLogger>> = OnceLock::new();

/// Initializes automatic file logging (`D:\tlpack\tlpack.log` or next to the executable)
/// and installs a panic hook so crashes in GUI-subsystem release builds are always recorded.
pub fn init() -> PathBuf {
    let path = resolve_log_path();

    let logger = LOGGER.get_or_init(|| {
        let file = open_log_file(&path);
        Mutex::new(FileLogger {
            path: path.clone(),
            file,
            writes_since_check: 0,
        })
    });

    // Install panic hook once so any unexpected panic is captured in tlpack.log.
    std::panic::set_hook(Box::new(|panic_info| {
        let location = panic_info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown".to_string());
        let payload = if let Some(s) = panic_info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = panic_info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "non-string panic payload".to_string()
        };
        write_line("PANIC", &format!("at {location}: {payload}"));
    }));

    logger
        .lock()
        .map(|guard| guard.path.clone())
        .unwrap_or(path)
}

pub fn write_line(level: &str, message: &str) {
    let timestamp = local_timestamp();
    let formatted = format!("[{timestamp}] [{level}] {message}");

    #[cfg(debug_assertions)]
    {
        if level == "ERROR" || level == "PANIC" {
            eprintln!("{formatted}");
        } else {
            println!("{formatted}");
        }
    }

    let Some(lock) = LOGGER.get() else {
        return;
    };

    if let Ok(mut guard) = lock.lock() {
        let state = &mut *guard;
        state.writes_since_check = state.writes_since_check.wrapping_add(1);
        if state.writes_since_check.is_multiple_of(32) {
            rotate_if_needed(&state.path, &mut state.file);
        }

        if state.file.is_none() {
            state.file = open_log_file(&state.path);
        }

        if let Some(file) = state.file.as_mut() {
            let _ = writeln!(file, "{formatted}");
            let _ = file.flush();
        }
    }
}

fn resolve_log_path() -> PathBuf {
    if let Ok(override_path) = std::env::var("TLPACK_LOG_PATH") {
        let trimmed = override_path.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }

    crate::config::resolve_app_data_dir().join("tlpack.log")
}

fn open_log_file(path: &Path) -> Option<File> {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }

    if let Ok(meta) = fs::metadata(path)
        && meta.len() >= MAX_LOG_BYTES
    {
        let backup = backup_log_path(path);
        let _ = fs::remove_file(&backup);
        let _ = fs::rename(path, &backup);
    }

    OpenOptions::new().create(true).append(true).open(path).ok()
}

fn rotate_if_needed(path: &Path, file_slot: &mut Option<File>) {
    if let Ok(meta) = fs::metadata(path)
        && meta.len() >= MAX_LOG_BYTES
    {
        // Close handle before renaming on Windows.
        *file_slot = None;
        let backup = backup_log_path(path);
        let _ = fs::remove_file(&backup);
        let _ = fs::rename(path, &backup);
        *file_slot = open_log_file(path);
    }
}

fn backup_log_path(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".1");
    PathBuf::from(os)
}

fn local_timestamp() -> String {
    // SAFETY: Win32 GetLocalTime writes a POD SYSTEMTIME struct on the stack.
    let st = unsafe { GetLocalTime() };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond, st.wMilliseconds
    )
}

#[macro_export]
macro_rules! log_info {
    ($($arg:tt)*) => {
        $crate::logger::write_line("INFO", &format!($($arg)*))
    };
}

#[macro_export]
macro_rules! log_warn {
    ($($arg:tt)*) => {
        $crate::logger::write_line("WARN", &format!($($arg)*))
    };
}

#[macro_export]
macro_rules! log_error {
    ($($arg:tt)*) => {
        $crate::logger::write_line("ERROR", &format!($($arg)*))
    };
}
