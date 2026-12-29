#[allow(unused_imports)]
use crate::*;
#[allow(unused_imports)]
use crate::migrations::{EMBEDDED_ENGLISH_LNG, EMBEDDED_HUNGARIAN_LNG};
#[allow(unused_imports)]
use flate2::read::GzDecoder;
#[allow(unused_imports)]
use regex::Regex;
#[allow(unused_imports)]
use rusqlite::{params, Connection};
#[allow(unused_imports)]
use serde::{Deserialize, Serialize};
#[allow(unused_imports)]
use std::collections::HashMap;
#[allow(unused_imports)]
use std::fs;
#[allow(unused_imports)]
use std::path::PathBuf;
#[allow(unused_imports)]
use std::sync::atomic::{AtomicU64, Ordering};
#[allow(unused_imports)]
use std::sync::{LazyLock, RwLock};
#[allow(unused_imports)]
use tokio::sync::Mutex;

/// Converts an `images_db.images.data` value (legacy base64 `TEXT` data URI or raw `BLOB`) into a
/// `data:<mime>;base64,...` URI for the frontend.
#[cfg(test)]
pub(crate) fn image_row_to_data_uri(
    mime: Option<&str>,
    val: rusqlite::types::ValueRef<'_>,
) -> Option<String> {
    match val {
        rusqlite::types::ValueRef::Text(bytes) => {
            let s = std::str::from_utf8(bytes).ok()?;
            if s.is_empty() {
                None
            } else {
                Some(s.to_string())
            }
        }
        rusqlite::types::ValueRef::Blob(bytes) => {
            if bytes.is_empty() {
                return None;
            }
            use base64::Engine;
            let m = mime.filter(|s| !s.trim().is_empty()).unwrap_or("image/png");
            let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
            Some(format!("data:{};base64,{}", m, b64))
        }
        _ => None,
    }
}

#[cfg(test)]
pub(crate) fn read_cached_image_data_uri(conn: &Connection, url: &str) -> Option<String> {
    conn.query_row(
        "SELECT img.mime_type, img.data FROM images_db.image_urls iu
         JOIN images_db.images img ON img.id = iu.image_id
         WHERE iu.url = ?1",
        params![url],
        |row| {
            let mime: Option<String> = row.get(0)?;
            let data = row
                .get_ref(1)
                .ok()
                .and_then(|v| image_row_to_data_uri(mime.as_deref(), v));
            Ok(data)
        },
    )
    .ok()
    .flatten()
}

/// Converts legacy base64 `TEXT` rows in `images_db.images` to raw `BLOB` storage (~25% smaller).
/// Safe to run repeatedly; rows already stored as `BLOB` are untouched.
pub(crate) fn convert_legacy_text_images_to_blobs(conn: &Connection) -> usize {
    let rows: Vec<(i64, String)> = {
        let Ok(mut stmt) = conn.prepare(
            "SELECT id, data FROM images_db.images
             WHERE typeof(data) = 'text' AND data LIKE 'data:%base64,%'",
        ) else {
            return 0;
        };
        let Ok(mapped) = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))) else {
            return 0;
        };
        mapped.flatten().collect()
    };

    if rows.is_empty() {
        return 0;
    }

    use base64::Engine;
    let Ok(mut upd) = conn.prepare(
        "UPDATE images_db.images SET data = ?1, byte_size = ?2 WHERE id = ?3",
    ) else {
        return 0;
    };

    let mut converted = 0usize;
    for (id, data_uri) in rows {
        let Some((_, b64_part)) = data_uri.split_once("base64,") else {
            continue;
        };
        let cleaned: String = b64_part.chars().filter(|c| !c.is_whitespace()).collect();
        if let Ok(raw) = base64::engine::general_purpose::STANDARD.decode(&cleaned) {
            if !raw.is_empty()
                && upd
                    .execute(params![raw.as_slice(), raw.len() as i64, id])
                    .is_ok()
            {
                converted += 1;
            }
        }
    }
    converted
}

pub(crate) fn image_protocol_url(sha256: &str) -> String {
    #[cfg(any(target_os = "windows", target_os = "android"))]
    {
        format!("http://epgimg.localhost/{}", sha256)
    }
    #[cfg(not(any(target_os = "windows", target_os = "android")))]
    {
        format!("epgimg://localhost/{}", sha256)
    }
}

pub(crate) fn read_cached_image_url(conn: &Connection, url: &str) -> Option<String> {
    conn.query_row(
        "SELECT img.sha256 FROM images_db.image_urls iu
         JOIN images_db.images img ON img.id = iu.image_id
         WHERE iu.url = ?1",
        params![url],
        |row| row.get::<_, String>(0),
    )
    .ok()
    .filter(|s| !s.trim().is_empty())
    .map(|sha| image_protocol_url(&sha))
}

#[cfg(target_os = "android")]
const MAX_EPGIMG_MEM_ENTRIES: usize = 64;
#[cfg(not(target_os = "android"))]
const MAX_EPGIMG_MEM_ENTRIES: usize = 512;

#[cfg(target_os = "android")]
const MAX_EPGIMG_MEM_BYTES: usize = 2 * 1024 * 1024;
#[cfg(not(target_os = "android"))]
const MAX_EPGIMG_MEM_BYTES: usize = 12 * 1024 * 1024;

#[cfg(target_os = "android")]
const MAX_EPGIMG_ITEM_BYTES: usize = 256 * 1024;
#[cfg(not(target_os = "android"))]
const MAX_EPGIMG_ITEM_BYTES: usize = 512 * 1024;

struct EpgImgMemCache {
    entries: HashMap<String, (u64, std::sync::Arc<(String, Vec<u8>)>)>,
    total_bytes: usize,
    tick: u64,
}

impl EpgImgMemCache {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
            total_bytes: 0,
            tick: 0,
        }
    }

    fn get(&mut self, sha256: &str) -> Option<std::sync::Arc<(String, Vec<u8>)>> {
        let next_tick = self.tick.wrapping_add(1);
        if let Some((last_used, val)) = self.entries.get_mut(sha256) {
            self.tick = next_tick;
            *last_used = next_tick;
            return Some(std::sync::Arc::clone(val));
        }
        None
    }

    fn insert(&mut self, sha256: String, mime: String, bytes: Vec<u8>) -> std::sync::Arc<(String, Vec<u8>)> {
        let item_bytes = bytes.len();
        let val = std::sync::Arc::new((mime, bytes));
        if item_bytes > MAX_EPGIMG_ITEM_BYTES {
            return val;
        }
        if let Some((_, prev)) = self.entries.remove(&sha256) {
            self.total_bytes = self.total_bytes.saturating_sub(prev.1.len());
        }
        while !self.entries.is_empty()
            && (self.entries.len() >= MAX_EPGIMG_MEM_ENTRIES
                || self.total_bytes.saturating_add(item_bytes) > MAX_EPGIMG_MEM_BYTES)
        {
            if let Some(oldest_key) = self
                .entries
                .iter()
                .min_by_key(|(_, (t, _))| *t)
                .map(|(k, _)| k.clone())
            {
                if let Some((_, evicted)) = self.entries.remove(&oldest_key) {
                    self.total_bytes = self.total_bytes.saturating_sub(evicted.1.len());
                }
            } else {
                break;
            }
        }
        self.tick = self.tick.wrapping_add(1);
        self.total_bytes = self.total_bytes.saturating_add(item_bytes);
        self.entries.insert(sha256, (self.tick, std::sync::Arc::clone(&val)));
        val
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.total_bytes = 0;
    }
}

static EPGIMG_MEM_CACHE: LazyLock<std::sync::Mutex<EpgImgMemCache>> =
    LazyLock::new(|| std::sync::Mutex::new(EpgImgMemCache::new()));

pub(crate) fn epgimg_mem_get(sha256: &str) -> Option<std::sync::Arc<(String, Vec<u8>)>> {
    EPGIMG_MEM_CACHE
        .lock()
        .ok()
        .and_then(|mut c| c.get(sha256))
}

pub(crate) fn epgimg_mem_insert(
    sha256: String,
    mime: String,
    bytes: Vec<u8>,
) -> std::sync::Arc<(String, Vec<u8>)> {
    if let Ok(mut c) = EPGIMG_MEM_CACHE.lock() {
        c.insert(sha256, mime, bytes)
    } else {
        std::sync::Arc::new((mime, bytes))
    }
}

pub(crate) fn epgimg_mem_clear() {
    if let Ok(mut c) = EPGIMG_MEM_CACHE.lock() {
        c.clear();
    }
}

pub(crate) fn read_image_bytes_by_sha256(conn: &Connection, sha256: &str) -> Option<(String, Vec<u8>)> {
    conn.query_row(
        "SELECT mime_type, data FROM images WHERE sha256 = ?1",
        params![sha256],
        |row| {
            let mime: String = row
                .get::<_, Option<String>>(0)?
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "image/png".to_string());
            let bytes = match row.get_ref(1)? {
                rusqlite::types::ValueRef::Blob(b) => Some(b.to_vec()),
                rusqlite::types::ValueRef::Text(t) => {
                    let s = std::str::from_utf8(t).ok();
                    s.and_then(|uri| uri.split_once("base64,"))
                        .and_then(|(_, b64)| {
                            use base64::Engine;
                            let cleaned: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
                            base64::engine::general_purpose::STANDARD.decode(&cleaned).ok()
                        })
                }
                _ => None,
            };
            Ok(bytes.map(|b| (mime, b)))
        },
    )
    .ok()
    .flatten()
}

#[tauri::command]
pub async fn get_cached_logo(state: tauri::State<'_, AppState>, url: String) -> Result<Option<String>, String> {
    let clean_url = normalize_logo_url(&url);
    if clean_url.is_empty() {
        return Ok(None);
    }
    state
        .run_ro(move |conn| Ok(read_cached_image_url(conn, &clean_url)))
        .await
}

pub(crate) const MAX_CACHED_IMAGE_BYTES: usize = 15 * 1024 * 1024;

pub(crate) fn looks_like_svg(bytes: &[u8]) -> bool {
    let sample = &bytes[..bytes.len().min(1024)];
    let Ok(text) = std::str::from_utf8(sample) else {
        return false;
    };
    let trimmed = text.trim_start_matches('\u{feff}').trim_start();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("<svg") {
        return true;
    }
    if (lower.starts_with("<?xml") || lower.starts_with("<!--") || lower.starts_with("<!doctype svg"))
        && lower.contains("<svg")
    {
        return true;
    }
    false
}

pub(crate) fn looks_like_html(bytes: &[u8]) -> bool {
    let sample = &bytes[..bytes.len().min(512)];
    let Ok(text) = std::str::from_utf8(sample) else {
        return false;
    };
    let trimmed = text.trim_start_matches('\u{feff}').trim_start().to_ascii_lowercase();
    trimmed.starts_with("<!doctype html") || trimmed.starts_with("<html") || trimmed.starts_with("<head") || trimmed.starts_with("<body")
}

pub(crate) fn detect_and_validate_image_mime(
    content_type: Option<&str>,
    bytes: &[u8],
) -> Result<String, String> {
    if bytes.is_empty() {
        return Err("Üres válasz az ikonkérésre".to_string());
    }
    if bytes.len() > MAX_CACHED_IMAGE_BYTES {
        return Err(format!(
            "A kép túl nagy ({} bájt, max {} bájt)",
            bytes.len(),
            MAX_CACHED_IMAGE_BYTES
        ));
    }

    // 1. Magic-byte / SVG detection takes priority (also handles CDNs sending application/octet-stream)
    if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47]) {
        return Ok("image/png".to_string());
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Ok("image/jpeg".to_string());
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Ok("image/gif".to_string());
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Ok("image/webp".to_string());
    }
    if bytes.starts_with(&[0x00, 0x00, 0x01, 0x00]) {
        return Ok("image/x-icon".to_string());
    }
    if bytes.starts_with(b"BM") {
        return Ok("image/bmp".to_string());
    }
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        let brand = &bytes[8..12];
        if brand == b"avif" || brand == b"avis" {
            return Ok("image/avif".to_string());
        }
    }
    if looks_like_svg(bytes) {
        return Ok("image/svg+xml".to_string());
    }

    // 2. Fallback to Content-Type only when it explicitly declares an image/* MIME and isn't HTML
    if let Some(ct) = content_type {
        let mime_part = ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
        if mime_part.starts_with("image/") && !looks_like_html(bytes) {
            if mime_part.contains("svg") {
                return Ok("image/svg+xml".to_string());
            }
            return Ok(mime_part);
        }
    }

    Err("A válasz nem érvényes képformátum".to_string())
}

pub(crate) const FAILED_LOGO_PERMANENT_TTL_SECS: i64 = 14 * 86_400;
pub(crate) const FAILED_LOGO_TRANSIENT_TTL_SECS: i64 = 5 * 60;

/// Wikimedia requires a descriptive app User-Agent (without browser `Mozilla/5.0` spoofing)
/// to avoid aggressive HTTP 429 rate-limiting on `upload.wikimedia.org` and `commons.wikimedia.org`.
pub(crate) const WIKIMEDIA_USER_AGENT: &str = concat!(
    "EPGViewer/",
    env!("CARGO_PKG_VERSION"),
    " (https://github.com/norti/epg-viewer)"
);
pub(crate) const WIKIMEDIA_IMAGE_MIN_INTERVAL: std::time::Duration = std::time::Duration::from_millis(1200);
pub(crate) const WIKIMEDIA_API_MIN_INTERVAL: std::time::Duration = std::time::Duration::from_millis(500);
pub(crate) const ADAPTIVE_RATE_LIMIT_INTERVAL: std::time::Duration = std::time::Duration::from_millis(1200);
pub(crate) const ADAPTIVE_RATE_LIMIT_STEP: std::time::Duration = std::time::Duration::from_millis(400);
pub(crate) const MAX_ADAPTIVE_INTERVAL: std::time::Duration = std::time::Duration::from_millis(3000);
pub(crate) const MAX_LOGO_RETRY_AFTER_SECS: u64 = 15;
pub(crate) const LOGO_MAX_ATTEMPTS: usize = 4;

pub(crate) fn is_wikimedia_host(host: &str) -> bool {
    let h = host.trim().to_ascii_lowercase();
    h == "wikimedia.org"
        || h.ends_with(".wikimedia.org")
        || h == "wikipedia.org"
        || h.ends_with(".wikipedia.org")
}

pub(crate) fn logo_host_key(url: &str) -> (String, bool) {
    if let Ok(parsed) = reqwest::Url::parse(url) {
        if let Some(host) = parsed.host_str() {
            let lower = host.to_ascii_lowercase();
            let wikimedia = is_wikimedia_host(&lower);
            // Isolate local mock servers by port so parallel unit tests never interfere.
            let key = if matches!(lower.as_str(), "127.0.0.1" | "localhost" | "::1") {
                if let Some(port) = parsed.port() {
                    format!("{lower}:{port}")
                } else {
                    lower
                }
            } else {
                lower
            };
            return (key, wikimedia);
        }
    }
    ("unknown".to_string(), false)
}

pub(crate) fn compute_rate_limit_wait(
    retry_after: Option<&reqwest::header::HeaderValue>,
    attempt: usize,
    is_wikimedia: bool,
) -> std::time::Duration {
    if let Some(secs) = retry_after
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
    {
        return std::time::Duration::from_secs(secs.clamp(1, MAX_LOGO_RETRY_AFTER_SECS));
    }
    let base_ms: u64 = if is_wikimedia { 3000 } else { 2000 };
    let shift = (attempt as u32).min(3);
    let backoff_ms = base_ms.saturating_mul(1u64 << shift);
    std::time::Duration::from_millis(backoff_ms.min(MAX_LOGO_RETRY_AFTER_SECS * 1000))
}

pub(crate) struct HostPaceState {
    pub(crate) next_allowed_at: std::time::Instant,
    pub(crate) min_interval: std::time::Duration,
    pub(crate) base_interval: std::time::Duration,
    pub(crate) consecutive_ok: u32,
}

pub(crate) struct LogoHostPacer {
    pub(crate) hosts: std::sync::Mutex<HashMap<String, std::sync::Arc<tokio::sync::Mutex<HostPaceState>>>>,
}

impl LogoHostPacer {
    pub(crate) fn new() -> Self {
        Self {
            hosts: std::sync::Mutex::new(HashMap::new()),
        }
    }

    pub(crate) fn host_state(
        &self,
        host_key: &str,
        base_interval: std::time::Duration,
    ) -> std::sync::Arc<tokio::sync::Mutex<HostPaceState>> {
        let mut map = self.hosts.lock().unwrap_or_else(|e| e.into_inner());
        map.entry(host_key.to_string())
            .or_insert_with(|| {
                std::sync::Arc::new(tokio::sync::Mutex::new(HostPaceState {
                    next_allowed_at: std::time::Instant::now(),
                    min_interval: base_interval,
                    base_interval,
                    consecutive_ok: 0,
                }))
            })
            .clone()
    }

    pub(crate) async fn wait_turn(&self, host_key: &str, base_interval: std::time::Duration) {
        let state = self.host_state(host_key, base_interval);
        loop {
            let wait_dur = {
                let mut st = state.lock().await;
                let now = std::time::Instant::now();
                if now >= st.next_allowed_at {
                    st.next_allowed_at = now + st.min_interval;
                    return;
                }
                st.next_allowed_at.saturating_duration_since(now)
            };
            tokio::time::sleep(wait_dur).await;
        }
    }

    pub(crate) async fn record_rate_limit(
        &self,
        host_key: &str,
        base_interval: std::time::Duration,
        cooldown: std::time::Duration,
    ) {
        let state = self.host_state(host_key, base_interval);
        let mut st = state.lock().await;
        let now = std::time::Instant::now();
        let target = now + cooldown;
        if target > st.next_allowed_at {
            st.next_allowed_at = target;
        }
        st.consecutive_ok = 0;
        let bumped = st
            .min_interval
            .saturating_add(ADAPTIVE_RATE_LIMIT_STEP)
            .max(ADAPTIVE_RATE_LIMIT_INTERVAL)
            .min(MAX_ADAPTIVE_INTERVAL);
        st.min_interval = bumped;
    }

    pub(crate) async fn record_success(&self, host_key: &str, base_interval: std::time::Duration) {
        let state = self.host_state(host_key, base_interval);
        let mut st = state.lock().await;
        if st.min_interval > st.base_interval {
            st.consecutive_ok = st.consecutive_ok.saturating_add(1);
            if st.consecutive_ok >= 3 {
                st.consecutive_ok = 0;
                st.min_interval = st
                    .min_interval
                    .saturating_sub(ADAPTIVE_RATE_LIMIT_STEP)
                    .max(st.base_interval);
            }
        }
    }
}

pub(crate) static LOGO_HOST_PACER: std::sync::LazyLock<LogoHostPacer> =
    std::sync::LazyLock::new(LogoHostPacer::new);

pub(crate) fn read_negative_logo_cache(conn: &Connection, url: &str) -> Option<String> {
    let now_ts = trakt::now_epoch_secs();
    conn.query_row(
        "SELECT error FROM images_db.failed_logo_cache WHERE url = ?1 AND expires_at > ?2",
        params![url, now_ts],
        |r| r.get::<_, String>(0),
    )
    .ok()
}

pub(crate) fn write_negative_logo_cache(
    conn: &Connection,
    url: &str,
    status_code: Option<i64>,
    error: &str,
    ttl_secs: i64,
) {
    let now_ts = trakt::now_epoch_secs();
    let expires_at = now_ts + ttl_secs;
    let _ = conn.execute(
        "INSERT INTO images_db.failed_logo_cache (url, status_code, error, failed_at, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(url) DO UPDATE SET
            status_code = excluded.status_code,
            error = excluded.error,
            failed_at = excluded.failed_at,
            expires_at = excluded.expires_at",
        params![url, status_code, error, now_ts, expires_at],
    );
}

pub(crate) fn clear_negative_logo_cache_entry(conn: &Connection, url: &str) {
    let _ = conn.execute(
        "DELETE FROM images_db.failed_logo_cache WHERE url = ?1",
        params![url],
    );
}

pub(crate) async fn cache_logo_inner(state: &AppState, url: String) -> Result<String, String> {
    cache_logo_with_type_inner(state, url, None, false).await
}

pub(crate) fn is_blocked_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            let octets = v4.octets();
            let is_cgnat = octets[0] == 100 && (octets[1] & 0xc0) == 64;
            let is_benchmarking = octets[0] == 198 && (octets[1] & 0xfe) == 18;
            let is_zero_net = octets[0] == 0;
            let is_reserved = octets[0] >= 240;
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_multicast()
                || is_cgnat
                || is_benchmarking
                || is_zero_net
                || is_reserved
        }
        std::net::IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_blocked_ip(std::net::IpAddr::V4(v4));
            }
            if let Some(v4) = v6.to_ipv4() {
                if !v6.is_loopback() && !v6.is_unspecified() {
                    return is_blocked_ip(std::net::IpAddr::V4(v4));
                }
            }
            let segs = v6.segments();
            let is_link_local = (segs[0] & 0xffc0) == 0xfe80;
            let is_unique_local = (segs[0] & 0xfe00) == 0xfc00;
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || is_link_local
                || is_unique_local
        }
    }
}

pub(crate) fn is_blocked_image_url_strict(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return true;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return true;
    }
    let Some(host) = parsed.host_str() else {
        return true;
    };
    let lower = host
        .trim_matches(['[', ']'])
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if lower.is_empty()
        || lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
        || lower.ends_with(".internal")
    {
        return true;
    }
    if let Ok(ip) = lower.parse::<std::net::IpAddr>() {
        return is_blocked_ip(ip);
    }
    false
}

pub(crate) fn is_blocked_image_url(url: &str) -> bool {
    #[cfg(test)]
    {
        if let Ok(parsed) = reqwest::Url::parse(url) {
            if matches!(parsed.scheme(), "http" | "https") && parsed.host_str() == Some("127.0.0.1") {
                return false;
            }
        }
    }
    is_blocked_image_url_strict(url)
}

pub(crate) struct SafeImageDnsResolver;

impl reqwest::dns::Resolve for SafeImageDnsResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_string();
        Box::pin(async move {
            let addrs: Vec<std::net::SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
                .await
                .map_err(|e| Box::new(e) as Box<dyn std::error::Error + Send + Sync>)?
                .collect();
            if addrs.is_empty() {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::AddrNotAvailable,
                    "Nem sikerült feloldani a kép host IP-címét",
                )) as Box<dyn std::error::Error + Send + Sync>);
            }
            for addr in &addrs {
                let ip = addr.ip();
                #[cfg(test)]
                if ip == std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST) {
                    continue;
                }
                if is_blocked_ip(ip) {
                    return Err(Box::new(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        "Helyi vagy belső IP-címre mutató DNS válasz tiltva",
                    )) as Box<dyn std::error::Error + Send + Sync>);
                }
            }
            Ok(Box::new(addrs.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

pub(crate) fn image_redirect_policy() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 10 {
            return attempt.error("Túl sok átirányítás a képletöltés során");
        }
        let target = attempt.url().as_str();
        if !matches!(attempt.url().scheme(), "http" | "https") || is_blocked_image_url(target) {
            return attempt.error("Átirányítás tiltott belső vagy nem támogatott címre");
        }
        attempt.follow()
    })
}

pub(crate) fn build_image_http_client() -> Result<reqwest::Client, reqwest::Error> {
    new_http_client_builder()
        .user_agent(DEFAULT_USER_AGENT)
        .timeout(std::time::Duration::from_secs(30))
        .pool_idle_timeout(std::time::Duration::from_secs(90))
        .pool_max_idle_per_host(10)
        .dns_resolver(std::sync::Arc::new(SafeImageDnsResolver))
        .redirect(image_redirect_policy())
        .build()
}

pub(crate) fn is_tmdb_image_host(url: &str) -> bool {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.eq_ignore_ascii_case("image.tmdb.org")))
        .unwrap_or(false)
}

pub(crate) async fn cache_logo_with_type_inner(
    state: &AppState,
    url: String,
    image_type_override: Option<&str>,
    force_retry: bool,
) -> Result<String, String> {
    let clean_url = normalize_logo_url(&url);
    if clean_url.is_empty() {
        return Err("Üres URL".to_string());
    }
    if clean_url.starts_with("data:")
        || clean_url.starts_with("http://epgimg.localhost/")
        || clean_url.starts_with("epgimg://")
    {
        return Ok(clean_url);
    }

    let resolved_override: Option<&'static str> =
        match image_type_override.map(str::trim).filter(|s| !s.is_empty()) {
            Some("avatar") => Some("avatar"),
            Some("poster") => Some("poster"),
            Some("logo") => Some("logo"),
            _ => None,
        };

    // 1. Előzetes gyorsítótár + negatív cache ellenőrzés (a zár azonnal feloldódik)
    {
        let conn = state.db.lock().await;
        if let Some(proto_url) = read_cached_image_url(&conn, &clean_url) {
            if let Some(target_type) = resolved_override {
                let _ = conn.execute(
                    "UPDATE images_db.image_urls SET image_type = ?1 WHERE url = ?2 AND image_type != ?1",
                    params![target_type, clean_url],
                );
            }
            return Ok(proto_url);
        }
        if force_retry {
            clear_negative_logo_cache_entry(&conn, &clean_url);
        } else if let Some(cached_err) = read_negative_logo_cache(&conn, &clean_url) {
            return Err(cached_err);
        }
    }

    let lower_scheme = clean_url.to_ascii_lowercase();
    if !lower_scheme.starts_with("http://") && !lower_scheme.starts_with("https://") {
        return Err("Nem támogatott URL protokoll".to_string());
    }
    if is_blocked_image_url(&clean_url) {
        return Err("Helyi vagy hálózati belső cím nem tölthető le".to_string());
    }

    // 2. Single-flight deduplikáció: párhuzamos azonos URL kérések egyetlen HTTP letöltésen osztoznak
    let flight_url = clean_url.clone();
    trakt::client::single_flight_shared(&state.image_inflight, &flight_url, || async move {
        // Újraellenőrzés a hálózati hívás előtt (hátha épp most került cache-be)
        {
            let conn = state.db.lock().await;
            if let Some(proto_url) = read_cached_image_url(&conn, &clean_url) {
                return Ok(proto_url);
            }
            if !force_retry {
                if let Some(cached_err) = read_negative_logo_cache(&conn, &clean_url) {
                    return Err(cached_err);
                }
            }
        }

        let (host_key, is_wikimedia) = logo_host_key(&clean_url);
        let base_interval = if is_wikimedia {
            WIKIMEDIA_IMAGE_MIN_INTERVAL
        } else {
            std::time::Duration::ZERO
        };

        let mut resp = None;
        let mut network_retries = 0usize;
        for attempt in 0..LOGO_MAX_ATTEMPTS {
            LOGO_HOST_PACER.wait_turn(&host_key, base_interval).await;

            let mut req = state.http_image.get(&clean_url);
            if is_wikimedia {
                req = req.header(reqwest::header::USER_AGENT, WIKIMEDIA_USER_AGENT);
            }

            match req.send().await {
                Ok(r) => {
                    let status_code = r.status().as_u16();
                    if matches!(status_code, 429 | 503) {
                        let wait_dur = compute_rate_limit_wait(
                            r.headers().get(reqwest::header::RETRY_AFTER),
                            attempt,
                            is_wikimedia,
                        );
                        LOGO_HOST_PACER
                            .record_rate_limit(&host_key, base_interval, wait_dur)
                            .await;
                        if attempt + 1 < LOGO_MAX_ATTEMPTS {
                            continue;
                        }
                    } else if r.status().is_success() {
                        LOGO_HOST_PACER.record_success(&host_key, base_interval).await;
                    }
                    resp = Some(r);
                    break;
                }
                Err(e) => {
                    if network_retries == 0 {
                        network_retries += 1;
                        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
                        continue;
                    }
                    let err_msg = e.to_string();
                    let conn = state.db.lock().await;
                    write_negative_logo_cache(&conn, &clean_url, None, &err_msg, FAILED_LOGO_TRANSIENT_TTL_SECS);
                    return Err(err_msg);
                }
            }
        }

        let resp = match resp {
            Some(r) => r,
            None => {
                let err_msg = "HTTP letöltési hiba".to_string();
                let conn = state.db.lock().await;
                write_negative_logo_cache(&conn, &clean_url, None, &err_msg, FAILED_LOGO_TRANSIENT_TTL_SECS);
                return Err(err_msg);
            }
        };

        if !resp.status().is_success() {
            let code = resp.status().as_u16() as i64;
            let err_msg = format!("HTTP hiba: {}", resp.status());
            let ttl = if matches!(code, 403 | 404 | 410 | 451) {
                FAILED_LOGO_PERMANENT_TTL_SECS
            } else {
                FAILED_LOGO_TRANSIENT_TTL_SECS
            };
            let conn = state.db.lock().await;
            write_negative_logo_cache(&conn, &clean_url, Some(code), &err_msg, ttl);
            return Err(err_msg);
        }

        if let Some(len) = resp.content_length() {
            if len > MAX_CACHED_IMAGE_BYTES as u64 {
                let err_msg = format!(
                    "A kép túl nagy ({} bájt, max {} bájt)",
                    len, MAX_CACHED_IMAGE_BYTES
                );
                let conn = state.db.lock().await;
                write_negative_logo_cache(&conn, &clean_url, Some(200), &err_msg, FAILED_LOGO_PERMANENT_TTL_SECS);
                return Err(err_msg);
            }
        }

        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string());

        let mut resp = resp;
        let pre_alloc = resp
            .content_length()
            .map(|l| (l as usize).min(MAX_CACHED_IMAGE_BYTES))
            .unwrap_or(0);
        let mut bytes: Vec<u8> = Vec::with_capacity(pre_alloc);
        loop {
            match resp.chunk().await {
                Ok(Some(chunk)) => {
                    if bytes.len().saturating_add(chunk.len()) > MAX_CACHED_IMAGE_BYTES {
                        let err_msg = format!(
                            "A kép túl nagy (> {} bájt)",
                            MAX_CACHED_IMAGE_BYTES
                        );
                        let conn = state.db.lock().await;
                        write_negative_logo_cache(&conn, &clean_url, Some(200), &err_msg, FAILED_LOGO_PERMANENT_TTL_SECS);
                        return Err(err_msg);
                    }
                    bytes.extend_from_slice(&chunk);
                }
                Ok(None) => break,
                Err(e) => {
                    let err_msg = e.without_url().to_string();
                    let conn = state.db.lock().await;
                    write_negative_logo_cache(&conn, &clean_url, None, &err_msg, FAILED_LOGO_TRANSIENT_TTL_SECS);
                    return Err(err_msg);
                }
            }
        }

        let mime = match detect_and_validate_image_mime(content_type.as_deref(), &bytes) {
            Ok(m) => m,
            Err(err_msg) => {
                let conn = state.db.lock().await;
                write_negative_logo_cache(&conn, &clean_url, Some(200), &err_msg, FAILED_LOGO_PERMANENT_TTL_SECS);
                return Err(err_msg);
            }
        };

        // 3. Tartalom-alapú SHA-256 hash generálás a nyers bájtokból
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        let hash_hex = format!("{:x}", hasher.finalize());

        let byte_size = bytes.len() as i64;
        let img_type = match resolved_override {
            Some(t) => t,
            None if is_tmdb_image_host(&clean_url) => "poster",
            None => "logo",
        };

        let conn = state.db.lock().await;

        // 4. Deduplikáció: ha a hash már szerepel az images.db-ben, újrahasznosítjuk az ID-t
        let existing_id: Option<i64> = conn.query_row(
            "SELECT id FROM images_db.images WHERE sha256 = ?1",
            params![hash_hex],
            |row| row.get(0),
        ).ok();

        let image_id = match existing_id {
            Some(id) => id,
            None => {
                conn.execute(
                    "INSERT INTO images_db.images (sha256, mime_type, byte_size, data, created_at)
                     VALUES (?1, ?2, ?3, ?4, datetime('now'))",
                    params![hash_hex, mime, byte_size, bytes.as_slice()],
                ).map_err(|e| e.to_string())?;
                conn.last_insert_rowid()
            }
        };

        conn.execute(
            "INSERT INTO images_db.image_urls (url, image_id, image_type, created_at)
             VALUES (?1, ?2, ?3, datetime('now'))
             ON CONFLICT(url) DO UPDATE SET image_id = excluded.image_id, image_type = excluded.image_type, created_at = excluded.created_at",
            params![clean_url, image_id, img_type],
        ).map_err(|e| e.to_string())?;

        clear_negative_logo_cache_entry(&conn, &clean_url);

        Ok(image_protocol_url(&hash_hex))
    })
    .await
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DuplicateLogoGroup {
    pub image_id: i64,
    pub sha256: String,
    pub sample_data: String,
    pub mime_type: String,
    pub byte_size: i64,
    pub urls: Vec<String>,
    pub channels: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DuplicateReport {
    pub total_unique_images: usize,
    pub total_urls: usize,
    pub duplicate_groups: Vec<DuplicateLogoGroup>,
    pub redundant_count: usize,
    pub potential_saved_bytes: i64,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DeduplicationResult {
    pub cleaned_groups: usize,
    pub removed_urls: usize,
    pub removed_images: usize,
    pub freed_bytes: i64,
}

pub(crate) fn load_active_protected_image_urls(conn: &Connection) -> std::collections::HashSet<String> {
    let mut protected = std::collections::HashSet::new();
    if let Some(profile) = trakt::auth::load_cached_profile(conn) {
        if let Some(avatar) = profile.avatar_url {
            let trimmed = avatar.trim();
            if !trimmed.is_empty() {
                protected.insert(trimmed.to_string());
            }
        }
    }
    protected
}

pub(crate) fn find_duplicate_logos_inner(conn: &Connection) -> Result<DuplicateReport, String> {
    let protected_urls = load_active_protected_image_urls(conn);

    let total_unique_images: usize = conn.query_row(
        "SELECT COUNT(*) FROM images_db.images WHERE id IN (SELECT DISTINCT image_id FROM images_db.image_urls WHERE image_type = 'logo')",
        [],
        |r| r.get(0),
    ).unwrap_or(0);

    let total_urls: usize = conn.query_row(
        "SELECT COUNT(*) FROM images_db.image_urls WHERE image_type = 'logo'",
        [],
        |r| r.get(0),
    ).unwrap_or(0);

    let mut active_channel_icons: std::collections::HashSet<String> = std::collections::HashSet::new();
    {
        let mut stmt = conn
            .prepare("SELECT DISTINCT icon FROM channels WHERE icon IS NOT NULL AND icon != ''")
            .map_err(|e| e.to_string())?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0)).map_err(|e| e.to_string())?;
        for u in rows.flatten() {
            active_channel_icons.insert(u);
        }
    }

    let mut active_custom_icons: std::collections::HashSet<String> = std::collections::HashSet::new();
    {
        let mut stmt = conn
            .prepare("SELECT DISTINCT custom_icon FROM channel_user_settings WHERE custom_icon IS NOT NULL AND custom_icon != ''")
            .map_err(|e| e.to_string())?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0)).map_err(|e| e.to_string())?;
        for u in rows.flatten() {
            active_custom_icons.insert(u);
        }
    }

    let mut poster_image_ids: std::collections::HashSet<i64> = std::collections::HashSet::new();
    {
        let mut stmt = conn
            .prepare("SELECT DISTINCT image_id FROM images_db.image_urls WHERE image_type != 'logo'")
            .map_err(|e| e.to_string())?;
        let rows = stmt.query_map([], |r| r.get::<_, i64>(0)).map_err(|e| e.to_string())?;
        for id in rows.flatten() {
            poster_image_ids.insert(id);
        }
    }

    let mut stmt = conn.prepare(
        "SELECT DISTINCT img.id, img.sha256, img.mime_type, img.byte_size
         FROM images_db.image_urls iu
         JOIN images_db.images img ON img.id = iu.image_id
         WHERE iu.image_type = 'logo'
         ORDER BY img.byte_size DESC, img.id ASC"
    ).map_err(|e| e.to_string())?;

    let group_rows: Vec<(i64, String, String, i64, String)> = {
        let mapped = stmt.query_map([], |row| {
            let sha256: String = row.get(1)?;
            let mime: String = row.get(2)?;
            let sample_url = image_protocol_url(&sha256);
            Ok((row.get(0)?, sha256, mime, row.get(3)?, sample_url))
        }).map_err(|e| e.to_string())?;
        mapped.flatten().collect()
    };
    drop(stmt);

    let mut duplicate_groups = Vec::new();
    let mut redundant_count = 0usize;
    let mut potential_saved_bytes = 0i64;

    let mut url_stmt = conn.prepare(
        "SELECT url FROM images_db.image_urls WHERE image_id = ?1 AND image_type = 'logo' ORDER BY length(url) ASC, url ASC"
    ).map_err(|e| e.to_string())?;

    let mut channel_names_by_icon: HashMap<String, Vec<String>> = HashMap::new();
    {
        let mut ch_stmt = conn.prepare(
            "SELECT DISTINCT COALESCE(NULLIF(cus.custom_icon, ''), c.icon) AS icon_url,
                             COALESCE(NULLIF(cus.custom_name, ''), c.name) AS ch_name
             FROM channels c
             LEFT JOIN channel_user_settings cus ON cus.source_id = c.source_id AND cus.channel_id = c.id
             WHERE COALESCE(NULLIF(cus.custom_icon, ''), c.icon) IS NOT NULL
               AND COALESCE(NULLIF(cus.custom_icon, ''), c.icon) != ''"
        ).map_err(|e| e.to_string())?;
        let rows = ch_stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| e.to_string())?;
        for (icon_url, ch_name) in rows.flatten() {
            channel_names_by_icon.entry(icon_url).or_default().push(ch_name);
        }
    }

    for (image_id, sha256, mime_type, byte_size, data) in group_rows {
        let urls: Vec<String> = url_stmt.query_map(params![image_id], |r| r.get(0))
            .map_err(|e| e.to_string())?
            .flatten()
            .collect();

        if urls.is_empty() {
            continue;
        }

        let any_referenced = urls.iter().any(|u| {
            active_channel_icons.contains(u)
                || active_custom_icons.contains(u)
                || protected_urls.contains(u)
        });

        let (removable_urls, image_will_be_deleted): (Vec<&String>, bool) = if !any_referenced {
            (urls.iter().collect(), !poster_image_ids.contains(&image_id))
        } else if urls.len() > 1 {
            // Prefer an active channels.icon or protected avatar URL as canonical so it is never deleted
            let canonical = urls
                .iter()
                .find(|u| active_channel_icons.contains(*u) || protected_urls.contains(*u))
                .unwrap_or(&urls[0]);
            let rem: Vec<&String> = urls
                .iter()
                .filter(|u| {
                    *u != canonical
                        && !active_channel_icons.contains(*u)
                        && !protected_urls.contains(*u)
                })
                .collect();
            (rem, false)
        } else {
            (Vec::new(), false)
        };

        if removable_urls.is_empty() {
            continue;
        }

        let mut ch_names = Vec::new();
        for u in &urls {
            if let Some(names) = channel_names_by_icon.get(u) {
                ch_names.extend(names.iter().cloned());
            }
        }
        ch_names.sort();
        ch_names.dedup();

        redundant_count += removable_urls.len();
        let url_bytes: i64 = removable_urls.iter().map(|u| u.len() as i64).sum();
        potential_saved_bytes += url_bytes + if image_will_be_deleted { byte_size } else { 0 };

        duplicate_groups.push(DuplicateLogoGroup {
            image_id,
            sha256,
            sample_data: data,
            mime_type,
            byte_size,
            urls,
            channels: ch_names,
        });
    }

    Ok(DuplicateReport {
        total_unique_images,
        total_urls,
        duplicate_groups,
        redundant_count,
        potential_saved_bytes,
    })
}

pub(crate) fn deduplicate_logos_inner(conn: &Connection) -> Result<DeduplicationResult, String> {
    let protected_urls = load_active_protected_image_urls(conn);

    // Reclassify any legacy Trakt avatar rows stored as 'logo' to 'avatar'
    for avatar_url in &protected_urls {
        let _ = conn.execute(
            "UPDATE images_db.image_urls SET image_type = 'avatar' WHERE url = ?1 AND image_type = 'logo'",
            params![avatar_url],
        );
    }

    let mut active_channel_icons: std::collections::HashSet<String> = std::collections::HashSet::new();
    {
        let mut stmt = conn
            .prepare("SELECT DISTINCT icon FROM channels WHERE icon IS NOT NULL AND icon != ''")
            .map_err(|e| e.to_string())?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0)).map_err(|e| e.to_string())?;
        for u in rows.flatten() {
            active_channel_icons.insert(u);
        }
    }

    let mut active_custom_icons: std::collections::HashSet<String> = std::collections::HashSet::new();
    {
        let mut stmt = conn
            .prepare("SELECT DISTINCT custom_icon FROM channel_user_settings WHERE custom_icon IS NOT NULL AND custom_icon != ''")
            .map_err(|e| e.to_string())?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0)).map_err(|e| e.to_string())?;
        for u in rows.flatten() {
            active_custom_icons.insert(u);
        }
    }

    let image_ids: Vec<i64> = {
        let mut stmt = conn
            .prepare("SELECT DISTINCT image_id FROM images_db.image_urls WHERE image_type = 'logo'")
            .map_err(|e| e.to_string())?;
        let mapped = stmt.query_map([], |row| row.get(0)).map_err(|e| e.to_string())?;
        mapped.flatten().collect()
    };

    let mut cleaned_groups = 0usize;
    let mut removed_urls = 0usize;
    let mut freed_url_bytes = 0i64;

    if !image_ids.is_empty() {
        conn.execute_batch("BEGIN TRANSACTION;").map_err(|e| e.to_string())?;

        let res: Result<(), String> = (|| {
            let mut url_stmt = conn.prepare(
                "SELECT url FROM images_db.image_urls WHERE image_id = ?1 AND image_type = 'logo' ORDER BY length(url) ASC, url ASC"
            ).map_err(|e| e.to_string())?;

            let mut update_settings_stmt = conn.prepare(
                "UPDATE channel_user_settings SET custom_icon = ?1 WHERE custom_icon = ?2"
            ).map_err(|e| e.to_string())?;

            let mut delete_url_stmt = conn.prepare(
                "DELETE FROM images_db.image_urls WHERE url = ?1 AND image_type = 'logo'"
            ).map_err(|e| e.to_string())?;

            for image_id in image_ids {
                let urls: Vec<String> = url_stmt.query_map(params![image_id], |r| r.get(0))
                    .map_err(|e| e.to_string())?
                    .flatten()
                    .collect();

                if urls.is_empty() {
                    continue;
                }

                let any_referenced = urls.iter().any(|u| {
                    active_channel_icons.contains(u)
                        || active_custom_icons.contains(u)
                        || protected_urls.contains(u)
                });

                if !any_referenced {
                    // Orphaned logo image_urls: none referenced by channels.icon or custom_icon
                    for orphan_url in &urls {
                        let deleted = delete_url_stmt.execute(params![orphan_url]).map_err(|e| e.to_string())?;
                        if deleted > 0 {
                            removed_urls += deleted;
                            freed_url_bytes += orphan_url.len() as i64;
                        }
                    }
                    cleaned_groups += 1;
                    continue;
                }

                if urls.len() <= 1 {
                    continue;
                }

                // Prefer an active channels.icon or protected avatar URL as canonical so it is never broken
                let canonical_url = urls
                    .iter()
                    .find(|u| active_channel_icons.contains(*u) || protected_urls.contains(*u))
                    .unwrap_or(&urls[0]);

                let mut group_changed = false;
                for red_url in &urls {
                    if red_url == canonical_url || protected_urls.contains(red_url) {
                        continue;
                    }
                    if active_custom_icons.contains(red_url) {
                        update_settings_stmt
                            .execute(params![canonical_url, red_url])
                            .map_err(|e| e.to_string())?;
                        group_changed = true;
                    }
                    // Never delete URLs actively referenced by channels.icon
                    if !active_channel_icons.contains(red_url) {
                        let deleted = delete_url_stmt.execute(params![red_url]).map_err(|e| e.to_string())?;
                        if deleted > 0 {
                            removed_urls += deleted;
                            freed_url_bytes += red_url.len() as i64;
                            group_changed = true;
                        }
                    }
                }
                if group_changed {
                    cleaned_groups += 1;
                }
            }

            drop(url_stmt);
            drop(update_settings_stmt);
            drop(delete_url_stmt);

            conn.execute_batch("COMMIT;").map_err(|e| e.to_string())?;
            Ok(())
        })();

        if let Err(e) = res {
            let _ = conn.execute_batch("ROLLBACK;");
            return Err(e);
        }
    }

    let freed_image_bytes: i64 = conn.query_row(
        "SELECT COALESCE(SUM(byte_size), 0) FROM images_db.images WHERE id NOT IN (SELECT DISTINCT image_id FROM images_db.image_urls)",
        [],
        |r| r.get(0),
    ).unwrap_or(0);

    let removed_images = conn.execute(
        "DELETE FROM images_db.images WHERE id NOT IN (SELECT DISTINCT image_id FROM images_db.image_urls)",
        [],
    ).unwrap_or(0);
    if removed_images > 0 {
        epgimg_mem_clear();
    }

    let _ = conn.execute("VACUUM images_db", []);

    Ok(DeduplicationResult {
        cleaned_groups,
        removed_urls,
        removed_images,
        freed_bytes: freed_url_bytes + freed_image_bytes,
    })
}

#[tauri::command]
pub async fn find_duplicate_logos(state: tauri::State<'_, AppState>) -> Result<DuplicateReport, String> {
    let conn = state.db.lock().await;
    find_duplicate_logos_inner(&conn)
}

#[tauri::command]
pub async fn deduplicate_logos(state: tauri::State<'_, AppState>) -> Result<DeduplicationResult, String> {
    let conn = state.db.lock().await;
    let _ro_pause = RoDbPauseGuard::acquire(state.inner(), &conn);
    checkpoint_wal_truncate(&conn);
    let res = deduplicate_logos_inner(&conn);
    checkpoint_wal_truncate(&conn);
    res
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct CacheStats {
    pub logo_count: usize,
    pub logo_bytes: i64,
    pub poster_count: usize,
    pub poster_bytes: i64,
    pub total_bytes: i64,
}

pub(crate) fn get_image_cache_stats_from_conn(conn: &Connection) -> CacheStats {
    let logo_count: usize = conn.query_row(
        "SELECT COUNT(DISTINCT url)
         FROM images_db.image_urls
         WHERE image_type = 'logo' AND url NOT LIKE '%image.tmdb.org%'",
        [],
        |r| r.get(0),
    ).unwrap_or(0);

    let logo_bytes: i64 = conn.query_row(
        "SELECT COALESCE(SUM(byte_size), 0)
         FROM images_db.images
         WHERE id IN (
             SELECT DISTINCT image_id FROM images_db.image_urls
             WHERE image_type = 'logo' AND url NOT LIKE '%image.tmdb.org%'
         )",
        [],
        |r| r.get(0),
    ).unwrap_or(0);

    let poster_count: usize = conn.query_row(
        "SELECT COUNT(DISTINCT url)
         FROM images_db.image_urls
         WHERE image_type = 'poster' OR url LIKE '%image.tmdb.org%'",
        [],
        |r| r.get(0),
    ).unwrap_or(0);

    let poster_bytes: i64 = conn.query_row(
        "SELECT COALESCE(SUM(byte_size), 0)
         FROM images_db.images
         WHERE id IN (
             SELECT DISTINCT image_id FROM images_db.image_urls
             WHERE image_type = 'poster' OR url LIKE '%image.tmdb.org%'
         )",
        [],
        |r| r.get(0),
    ).unwrap_or(0);

    let total_bytes: i64 = conn.query_row(
        "SELECT COALESCE(SUM(byte_size), 0) FROM images_db.images",
        [],
        |r| r.get(0),
    ).unwrap_or(0);

    CacheStats {
        logo_count,
        logo_bytes,
        poster_count,
        poster_bytes,
        total_bytes,
    }
}

#[tauri::command]
pub async fn get_image_cache_stats(state: tauri::State<'_, AppState>) -> Result<CacheStats, String> {
    state
        .run_ro(|conn| Ok(get_image_cache_stats_from_conn(conn)))
        .await
}

pub(crate) fn clear_logo_cache_in_conn(conn: &Connection) -> Result<usize, String> {
    let count = conn
        .execute(
            "DELETE FROM images_db.image_urls WHERE image_type = 'logo' AND url NOT LIKE '%image.tmdb.org%'",
            [],
        )
        .map_err(|e| e.to_string())?;

    conn.execute(
        "DELETE FROM images_db.failed_logo_cache WHERE url NOT LIKE '%image.tmdb.org%'",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "DELETE FROM images_db.images WHERE NOT EXISTS (SELECT 1 FROM images_db.image_urls iu WHERE iu.image_id = images_db.images.id)",
        [],
    )
    .map_err(|e| e.to_string())?;
    epgimg_mem_clear();
    checkpoint_wal_truncate(conn);
    conn.execute("VACUUM images_db", [])
        .map_err(|e| format!("images.db VACUUM hiba: {}", e))?;
    checkpoint_wal_truncate(conn);
    Ok(count)
}

pub(crate) fn clear_poster_cache_in_conn(conn: &Connection) -> Result<usize, String> {
    let count = conn
        .execute(
            "DELETE FROM images_db.image_urls WHERE image_type = 'poster' OR url LIKE '%image.tmdb.org%'",
            [],
        )
        .map_err(|e| e.to_string())?;

    conn.execute(
        "DELETE FROM images_db.failed_logo_cache WHERE url LIKE '%image.tmdb.org%'",
        [],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "DELETE FROM images_db.images WHERE NOT EXISTS (SELECT 1 FROM images_db.image_urls iu WHERE iu.image_id = images_db.images.id)",
        [],
    )
    .map_err(|e| e.to_string())?;
    epgimg_mem_clear();
    checkpoint_wal_truncate(conn);
    conn.execute("VACUUM images_db", [])
        .map_err(|e| format!("images.db VACUUM hiba: {}", e))?;
    checkpoint_wal_truncate(conn);
    Ok(count)
}

pub(crate) fn clear_all_image_cache_in_conn(conn: &Connection) -> Result<(), String> {
    conn.execute("DELETE FROM images_db.image_urls", [])
        .map_err(|e| e.to_string())?;
    conn.execute("DELETE FROM images_db.images", [])
        .map_err(|e| e.to_string())?;
    conn.execute("DELETE FROM images_db.failed_logo_cache", [])
        .map_err(|e| e.to_string())?;
    epgimg_mem_clear();
    checkpoint_wal_truncate(conn);
    conn.execute("VACUUM images_db", [])
        .map_err(|e| format!("images.db VACUUM hiba: {}", e))?;
    checkpoint_wal_truncate(conn);
    Ok(())
}

#[tauri::command]
pub async fn clear_logo_cache(state: tauri::State<'_, AppState>) -> Result<usize, String> {
    let conn = state.db.lock().await;
    let _ro_pause = RoDbPauseGuard::acquire(state.inner(), &conn);
    clear_logo_cache_in_conn(&conn)
}

#[tauri::command]
pub async fn clear_poster_cache(state: tauri::State<'_, AppState>) -> Result<usize, String> {
    let conn = state.db.lock().await;
    let _ro_pause = RoDbPauseGuard::acquire(state.inner(), &conn);
    clear_poster_cache_in_conn(&conn)
}

#[tauri::command]
pub async fn clear_all_image_cache(state: tauri::State<'_, AppState>) -> Result<(), String> {
    let conn = state.db.lock().await;
    let _ro_pause = RoDbPauseGuard::acquire(state.inner(), &conn);
    clear_all_image_cache_in_conn(&conn)
}

#[cfg(test)]
mod ssrf_tests {
    use super::*;

    #[test]
    fn test_ssrf_blocks_private_cgnat_ula_and_mapped_ips() {
        let blocked = [
            "http://10.0.0.1/logo.png",
            "http://172.16.0.1/logo.png",
            "http://172.31.255.254/logo.png",
            "http://192.168.1.10/logo.png",
            "http://100.64.0.1/logo.png",
            "http://100.127.255.254/logo.png",
            "http://169.254.169.254/latest/meta-data/",
            "http://127.0.0.1/logo.png",
            "http://0.0.0.0/logo.png",
            "http://198.18.0.1/logo.png",
            "http://[::1]/logo.png",
            "http://[::ffff:127.0.0.1]/logo.png",
            "http://[::ffff:10.0.0.1]/logo.png",
            "http://[fc00::1]/logo.png",
            "http://[fd12:3456:789a::1]/logo.png",
            "http://[fe80::1]/logo.png",
            "http://localhost/logo.png",
            "http://sub.localhost/logo.png",
            "http://printer.local/logo.png",
            "http://metadata.internal/logo.png",
            "file:///etc/passwd",
        ];
        for url in blocked {
            assert!(is_blocked_image_url_strict(url), "expected blocked: {url}");
        }
        assert!(!is_blocked_image_url_strict("https://image.tmdb.org/t/p/w500/abc.jpg"));
        assert!(!is_blocked_image_url_strict("https://8.8.8.8/logo.png"));
    }

    #[tokio::test]
    async fn test_image_redirect_blocks_private_target() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf).await;
                let resp = "HTTP/1.1 302 Found\r\nLocation: http://10.0.0.1/secret.png\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });

        let client = build_image_http_client().unwrap();
        let res = client.get(format!("http://{addr}/start.png")).send().await;
        assert!(res.is_err(), "redirect to 10.0.0.1 must be rejected");
    }
}

