use base64::Engine;
use regex::Regex;
use serde::Serialize;
use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub(crate) const MAX_LOG_FILE_BYTES: u64 = 1_048_576; // 1 MB
const DEFAULT_TAIL_BYTES: usize = 128 * 1024;
const FRONTEND_MAX_MSG_BYTES: usize = 2048;
const FRONTEND_RATE_LIMIT_COUNT: usize = 30;
const FRONTEND_RATE_LIMIT_WINDOW: Duration = Duration::from_secs(10);

static LOG_DIR: OnceLock<PathBuf> = OnceLock::new();
static LOG_WRITE_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));
static FRONTEND_RATE_TIMES: LazyLock<Mutex<VecDeque<Instant>>> =
    LazyLock::new(|| Mutex::new(VecDeque::new()));

static RE_BEARER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(bearer)\s+[A-Za-z0-9\-._~+/]+=*").unwrap());
static RE_SECRET_KV: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(api_key|access_token|refresh_token|client_secret|password|token|secret)=([^&\s"']+)"#).unwrap()
});
static RE_URL_AUTH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(https?://)([^/\s:@]+:[^/\s@]+@)").unwrap());
static RE_URL_QUERY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(https?://[^\s?#"']+)\?[^\s#"']*"#).unwrap());

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticLogInfo {
    pub size_bytes: u64,
    pub rotated_size_bytes: u64,
    pub total_bytes: u64,
    pub line_count: usize,
    pub log_path: String,
}

fn log_paths(dir: &Path) -> (PathBuf, PathBuf) {
    (dir.join("epg-viewer.log"), dir.join("epg-viewer.log.1"))
}

pub(crate) fn init_logger(data_dir: &Path) {
    let dir = data_dir.join("logs");
    let _ = fs::create_dir_all(&dir);
    let _ = LOG_DIR.set(dir);
}

pub(crate) fn mask_sensitive_text(input: &str) -> String {
    let s1 = RE_URL_AUTH.replace_all(input, "${1}•••:•••@");
    let s2 = RE_URL_QUERY.replace_all(&s1, "${1}?•••");
    let s3 = RE_BEARER.replace_all(&s2, "${1} •••");
    let s4 = RE_SECRET_KV.replace_all(&s3, "${1}=•••");
    s4.into_owned()
}

fn rotate_if_needed(dir: &Path, incoming_len: u64) {
    let (active, rotated) = log_paths(dir);
    let current_len = fs::metadata(&active).map(|m| m.len()).unwrap_or(0);
    if current_len > 0 && current_len.saturating_add(incoming_len) > MAX_LOG_FILE_BYTES {
        let _ = fs::remove_file(&rotated);
        let _ = fs::rename(&active, &rotated);
    }
}

pub(crate) fn write_log_to_dir(dir: &Path, level: &str, source: &str, message: &str) {
    let _guard = match LOG_WRITE_LOCK.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    let _ = fs::create_dir_all(dir);
    let ts = crate::trakt::now_iso_utc();
    let clean_src = source.replace(['\r', '\n'], " ");
    let masked = mask_sensitive_text(message).replace(['\r', '\n'], " ");
    let line = format!("[{ts}] [{level}] [{clean_src}] {masked}\n");
    rotate_if_needed(dir, line.len() as u64);
    let (active, _) = log_paths(dir);
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&active) {
        let _ = f.write_all(line.as_bytes());
    }
}

fn write_log(level: &str, source: &str, message: &str) {
    if matches!(level, "WARN" | "ERROR") {
        eprintln!("[{level}] [{source}] {}", mask_sensitive_text(message));
    }
    if let Some(dir) = LOG_DIR.get() {
        write_log_to_dir(dir, level, source, message);
    }
}

pub(crate) fn log_info(source: &str, message: &str) {
    write_log("INFO", source, message);
}

#[allow(dead_code)]
pub(crate) fn log_warn(source: &str, message: &str) {
    write_log("WARN", source, message);
}

pub(crate) fn log_error(source: &str, message: &str) {
    write_log("ERROR", source, message);
}

fn allow_frontend_log() -> bool {
    let mut queue = match FRONTEND_RATE_TIMES.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    let now = Instant::now();
    while queue
        .front()
        .is_some_and(|t| now.duration_since(*t) > FRONTEND_RATE_LIMIT_WINDOW)
    {
        queue.pop_front();
    }
    if queue.len() >= FRONTEND_RATE_LIMIT_COUNT {
        return false;
    }
    queue.push_back(now);
    true
}

fn resolve_log_dir_from_data_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("logs")
}

pub(crate) fn get_diagnostic_log_info_in_dir(dir: &Path) -> DiagnosticLogInfo {
    let (active, rotated) = log_paths(dir);
    let size_bytes = fs::metadata(&active).map(|m| m.len()).unwrap_or(0);
    let rotated_size_bytes = fs::metadata(&rotated).map(|m| m.len()).unwrap_or(0);
    let line_count = fs::read(&active)
        .map(|bytes| bytes.iter().filter(|&&b| b == b'\n').count())
        .unwrap_or(0);
    DiagnosticLogInfo {
        size_bytes,
        rotated_size_bytes,
        total_bytes: size_bytes.saturating_add(rotated_size_bytes),
        line_count,
        log_path: active.to_string_lossy().into_owned(),
    }
}

pub(crate) fn read_diagnostic_log_tail_in_dir(dir: &Path, max_bytes: usize) -> String {
    let (active, _) = log_paths(dir);
    let Ok(bytes) = fs::read(&active) else {
        return String::new();
    };
    let cap = max_bytes.clamp(1024, MAX_LOG_FILE_BYTES as usize);
    let slice = if bytes.len() > cap {
        let mut start = bytes.len() - cap;
        while start < bytes.len() && (bytes[start] & 0b1100_0000) == 0b1000_0000 {
            start += 1;
        }
        &bytes[start..]
    } else {
        &bytes[..]
    };
    String::from_utf8_lossy(slice).into_owned()
}

pub(crate) fn export_diagnostic_log_zip_in_dir(dir: &Path) -> Result<String, String> {
    let (active, rotated) = log_paths(dir);
    let active_bytes = fs::read(&active).unwrap_or_default();
    let rotated_bytes = fs::read(&rotated).unwrap_or_default();
    let mut entries: Vec<(&str, &[u8])> = Vec::new();
    if !rotated_bytes.is_empty() {
        entries.push(("epg-viewer.log.1", &rotated_bytes));
    }
    if active_bytes.is_empty() && entries.is_empty() {
        entries.push(("epg-viewer.log", b"(empty log)\n"));
    } else {
        entries.push(("epg-viewer.log", &active_bytes));
    }
    let zip_bytes = crate::zip_io::write_multi_file_zip(&entries)?;
    Ok(base64::engine::general_purpose::STANDARD.encode(zip_bytes))
}

pub(crate) fn clear_diagnostic_log_in_dir(dir: &Path) -> Result<(), String> {
    let _guard = LOG_WRITE_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let (active, rotated) = log_paths(dir);
    if active.exists() {
        fs::remove_file(&active).map_err(|e| format!("Naplófájl törlési hiba: {e}"))?;
    }
    if rotated.exists() {
        fs::remove_file(&rotated).map_err(|e| format!("Rotált naplófájl törlési hiba: {e}"))?;
    }
    Ok(())
}

#[tauri::command]
pub async fn log_frontend_event(level: String, source: String, message: String) {
    if !allow_frontend_log() {
        return;
    }
    let normalized_level = match level.trim().to_ascii_uppercase().as_str() {
        "ERROR" => "ERROR",
        "WARN" | "WARNING" => "WARN",
        _ => "INFO",
    };
    let mut msg = message;
    if msg.len() > FRONTEND_MAX_MSG_BYTES {
        let mut end = FRONTEND_MAX_MSG_BYTES;
        while end > 0 && !msg.is_char_boundary(end) {
            end -= 1;
        }
        msg.truncate(end);
        msg.push_str("...");
    }
    let src = if source.trim().is_empty() {
        "frontend".to_string()
    } else {
        let trimmed = source.trim();
        trimmed.chars().take(64).collect()
    };
    write_log(normalized_level, &src, &msg);
}

#[tauri::command]
pub async fn get_diagnostic_log_info(
    state: tauri::State<'_, crate::AppState>,
) -> Result<DiagnosticLogInfo, String> {
    let dir = resolve_log_dir_from_data_dir(&state.data_dir);
    Ok(get_diagnostic_log_info_in_dir(&dir))
}

#[tauri::command]
pub async fn read_diagnostic_log(
    state: tauri::State<'_, crate::AppState>,
    max_bytes: Option<usize>,
) -> Result<String, String> {
    let dir = resolve_log_dir_from_data_dir(&state.data_dir);
    Ok(read_diagnostic_log_tail_in_dir(
        &dir,
        max_bytes.unwrap_or(DEFAULT_TAIL_BYTES),
    ))
}

#[tauri::command]
pub async fn export_diagnostic_log_zip(
    state: tauri::State<'_, crate::AppState>,
) -> Result<String, String> {
    let dir = resolve_log_dir_from_data_dir(&state.data_dir);
    export_diagnostic_log_zip_in_dir(&dir)
}

#[tauri::command]
pub async fn clear_diagnostic_log(
    state: tauri::State<'_, crate::AppState>,
) -> Result<(), String> {
    let dir = resolve_log_dir_from_data_dir(&state.data_dir);
    clear_diagnostic_log_in_dir(&dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mask_sensitive_text() {
        let input = "Failed GET https://user:pass@example.com/epg.xml?token=abc123&k=v Bearer eyJhbGciOiJIUzI1NiJ9 api_key=xyz987";
        let masked = mask_sensitive_text(input);
        assert!(!masked.contains("user:pass"));
        assert!(!masked.contains("abc123"));
        assert!(!masked.contains("eyJhbGciOiJIUzI1NiJ9"));
        assert!(!masked.contains("xyz987"));
        assert!(masked.contains("https://•••:•••@example.com/epg.xml?•••"));
    }

    #[test]
    fn test_log_rotation_tail_zip_and_clear() {
        let dir = std::env::temp_dir().join(format!(
            "epg_viewer_logger_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let big = "x".repeat(600_000);
        write_log_to_dir(&dir, "ERROR", "test", &big);
        write_log_to_dir(&dir, "ERROR", "test", &big);
        let info = get_diagnostic_log_info_in_dir(&dir);
        assert!(info.rotated_size_bytes > 0, "expected rotated .1 file");
        assert!(info.size_bytes > 0);
        assert!(info.line_count >= 1);

        let tail = read_diagnostic_log_tail_in_dir(&dir, 4096);
        assert!(tail.len() <= 4096);

        let zip_b64 = export_diagnostic_log_zip_in_dir(&dir).unwrap();
        let zip_bytes = base64::engine::general_purpose::STANDARD
            .decode(zip_b64)
            .unwrap();
        assert!(crate::zip_io::is_zip_magic(&zip_bytes));

        clear_diagnostic_log_in_dir(&dir).unwrap();
        let info_after = get_diagnostic_log_info_in_dir(&dir);
        assert_eq!(info_after.total_bytes, 0);
        let _ = fs::remove_dir_all(&dir);
    }
}
