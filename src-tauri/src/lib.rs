mod google;
mod migrations;
mod search;
mod trakt;
mod updater;
#[cfg(test)]
mod tmdb_tests;

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, RwLock};
use tokio::sync::Mutex;
use std::fs;
#[cfg(test)]
use std::io::Read;
use std::path::PathBuf;
use flate2::read::GzDecoder;
use regex::Regex;

#[derive(Default)]
pub struct RequestStats {
    pub trakt_net: AtomicU64,
    pub trakt_304: AtomicU64,
    pub trakt_cache_hit: AtomicU64,
    pub trakt_post: AtomicU64,
    pub trakt_429: AtomicU64,
    pub tmdb_net: AtomicU64,
    pub tmdb_429: AtomicU64,
    pub tmdb_cache_hit: AtomicU64,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RequestStatsSnapshot {
    pub trakt_net: u64,
    pub trakt_304: u64,
    pub trakt_cache_hit: u64,
    pub trakt_post: u64,
    pub trakt_429: u64,
    pub tmdb_net: u64,
    pub tmdb_429: u64,
    pub tmdb_cache_hit: u64,
}

impl RequestStats {
    pub fn snapshot(&self) -> RequestStatsSnapshot {
        RequestStatsSnapshot {
            trakt_net: self.trakt_net.load(Ordering::Relaxed),
            trakt_304: self.trakt_304.load(Ordering::Relaxed),
            trakt_cache_hit: self.trakt_cache_hit.load(Ordering::Relaxed),
            trakt_post: self.trakt_post.load(Ordering::Relaxed),
            trakt_429: self.trakt_429.load(Ordering::Relaxed),
            tmdb_net: self.tmdb_net.load(Ordering::Relaxed),
            tmdb_429: self.tmdb_429.load(Ordering::Relaxed),
            tmdb_cache_hit: self.tmdb_cache_hit.load(Ordering::Relaxed),
        }
    }

    pub fn reset(&self) {
        self.trakt_net.store(0, Ordering::Relaxed);
        self.trakt_304.store(0, Ordering::Relaxed);
        self.trakt_cache_hit.store(0, Ordering::Relaxed);
        self.trakt_post.store(0, Ordering::Relaxed);
        self.trakt_429.store(0, Ordering::Relaxed);
        self.tmdb_net.store(0, Ordering::Relaxed);
        self.tmdb_429.store(0, Ordering::Relaxed);
        self.tmdb_cache_hit.store(0, Ordering::Relaxed);
    }
}

impl RequestStatsSnapshot {
    pub fn diff(&self, before: &Self) -> Self {
        Self {
            trakt_net: self.trakt_net.saturating_sub(before.trakt_net),
            trakt_304: self.trakt_304.saturating_sub(before.trakt_304),
            trakt_cache_hit: self.trakt_cache_hit.saturating_sub(before.trakt_cache_hit),
            trakt_post: self.trakt_post.saturating_sub(before.trakt_post),
            trakt_429: self.trakt_429.saturating_sub(before.trakt_429),
            tmdb_net: self.tmdb_net.saturating_sub(before.tmdb_net),
            tmdb_429: self.tmdb_429.saturating_sub(before.tmdb_429),
            tmdb_cache_hit: self.tmdb_cache_hit.saturating_sub(before.tmdb_cache_hit),
        }
    }
}

#[tauri::command]
async fn get_request_stats(state: tauri::State<'_, AppState>) -> Result<RequestStatsSnapshot, String> {
    Ok(state.stats.snapshot())
}

#[tauri::command]
async fn reset_request_stats(state: tauri::State<'_, AppState>) -> Result<(), String> {
    state.stats.reset();
    Ok(())
}

#[derive(Default)]
pub struct RoDbPool {
    pub slots: Vec<std::sync::Arc<std::sync::Mutex<Option<Connection>>>>,
    next_idx: std::sync::atomic::AtomicUsize,
}

impl RoDbPool {
    pub fn from_connections(conns: Vec<Connection>) -> Self {
        let slots = conns
            .into_iter()
            .map(|c| std::sync::Arc::new(std::sync::Mutex::new(Some(c))))
            .collect();
        Self {
            slots,
            next_idx: std::sync::atomic::AtomicUsize::new(0),
        }
    }
}

pub fn run_blocking_in_place<F, R>(f: F) -> R
where
    F: FnOnce() -> R,
{
    if tokio::runtime::Handle::try_current()
        .is_ok_and(|h| h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread)
    {
        tokio::task::block_in_place(f)
    } else {
        f()
    }
}

pub struct AppState {
    pub data_dir: PathBuf,
    pub db: Mutex<Connection>,
    pub epg_ro_db: RoDbPool,
    pub images_ro_db: Option<std::sync::Arc<std::sync::Mutex<Option<Connection>>>>,
    pub http: reqwest::Client,
    pub http_epg: reqwest::Client,
    pub trakt: trakt::TraktState,
    pub tmdb: TmdbRuntime,
    pub stats: RequestStats,
    /// Coalesces concurrent image/logo downloads sharing the same URL.
    pub image_inflight: trakt::client::SharedInflightMap<Result<String, String>>,
    pub updater: updater::UpdaterState,
    pub google: google::GoogleState,
}

fn main_mmap_size_bytes() -> i64 {
    #[cfg(target_os = "android")]
    {
        67_108_864
    }
    #[cfg(not(target_os = "android"))]
    {
        268_435_456
    }
}

fn open_images_ro_connection(data_dir: &std::path::Path) -> Option<Connection> {
    let c = rusqlite::Connection::open_with_flags(
        data_dir.join("images.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
            | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    #[cfg(target_os = "android")]
    let ro_pragma = "PRAGMA query_only = ON; PRAGMA busy_timeout = 5000; PRAGMA cache_size = -8000; PRAGMA mmap_size = 0;";
    #[cfg(not(target_os = "android"))]
    let ro_pragma = "PRAGMA query_only = ON; PRAGMA busy_timeout = 5000; PRAGMA cache_size = -16000; PRAGMA mmap_size = 0;";
    let _ = c.execute_batch(ro_pragma);
    Some(c)
}

fn open_epg_ro_connection(data_dir: &std::path::Path) -> Option<Connection> {
    match rusqlite::Connection::open_with_flags(
        data_dir.join("epg.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
            | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX
            | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    ) {
        Ok(c) => {
            let img_uri = format!(
                "file:{}?mode=ro",
                data_dir
                    .join("images.db")
                    .to_string_lossy()
                    .replace('\\', "/")
                    .replace('%', "%25")
                    .replace('?', "%3F")
                    .replace('#', "%23")
            );
            if let Err(e) = c.execute("ATTACH DATABASE ?1 AS images_db", params![img_uri]) {
                eprintln!("RO DB images.db csatolási hiba: {}", e);
                None
            } else {
                #[cfg(target_os = "android")]
                let ro_pragma = "PRAGMA query_only = ON; PRAGMA busy_timeout = 5000; PRAGMA cache_size = -8000; PRAGMA temp_store = MEMORY; PRAGMA main.mmap_size = 67108864; PRAGMA images_db.mmap_size = 0;";
                #[cfg(not(target_os = "android"))]
                let ro_pragma = "PRAGMA query_only = ON; PRAGMA busy_timeout = 5000; PRAGMA cache_size = -32000; PRAGMA temp_store = MEMORY; PRAGMA main.mmap_size = 268435456; PRAGMA images_db.mmap_size = 0;";
                let _ = c.execute_batch(ro_pragma);
                Some(c)
            }
        }
        Err(e) => {
            eprintln!("RO DB megnyitási hiba: {}", e);
            None
        }
    }
}

fn ro_pool_size() -> usize {
    #[cfg(target_os = "android")]
    {
        2
    }
    #[cfg(not(target_os = "android"))]
    {
        3
    }
}

fn open_epg_ro_pool(data_dir: &std::path::Path) -> RoDbPool {
    let size = ro_pool_size();
    let mut conns = Vec::with_capacity(size);
    for _ in 0..size {
        if let Some(c) = open_epg_ro_connection(data_dir) {
            conns.push(c);
        }
    }
    RoDbPool::from_connections(conns)
}

/// Temporarily closes read-only DB connections and disables SQLite mmap so WAL truncation and
/// `VACUUM` can shrink `epg.db` / `images.db` on Windows, then reopens them on drop.
/// Locks all RO pool slots in strictly ascending `0..N` order AFTER `state.db.lock().await`.
struct RoDbPauseGuard<'a> {
    state: &'a AppState,
    conn: &'a Connection,
    epg_guards: Vec<std::sync::MutexGuard<'a, Option<Connection>>>,
    images_guard: Option<std::sync::MutexGuard<'a, Option<Connection>>>,
}

impl<'a> RoDbPauseGuard<'a> {
    fn acquire(state: &'a AppState, conn: &'a Connection) -> Self {
        let mut epg_guards = Vec::with_capacity(state.epg_ro_db.slots.len());
        for slot in &state.epg_ro_db.slots {
            if let Ok(mut g) = slot.lock() {
                let _ = g.take();
                epg_guards.push(g);
            }
        }
        let mut images_guard = state.images_ro_db.as_ref().and_then(|arc| arc.lock().ok());
        if let Some(ref mut g) = images_guard {
            let _ = g.take();
        }
        let _ = conn.execute_batch("PRAGMA main.mmap_size = 0; PRAGMA images_db.mmap_size = 0;");
        Self {
            state,
            conn,
            epg_guards,
            images_guard,
        }
    }
}

impl Drop for RoDbPauseGuard<'_> {
    fn drop(&mut self) {
        let pragma = format!(
            "PRAGMA main.mmap_size = {}; PRAGMA images_db.mmap_size = 0;",
            main_mmap_size_bytes()
        );
        let _ = self.conn.execute_batch(&pragma);
        for g in &mut self.epg_guards {
            **g = open_epg_ro_connection(&self.state.data_dir);
        }
        if let Some(ref mut g) = self.images_guard {
            **g = open_images_ro_connection(&self.state.data_dir);
        }
    }
}

impl AppState {
    pub async fn run_ro<T, F>(&self, f: F) -> Result<T, String>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> Result<T, String> + Send + 'static,
    {
        if !self.epg_ro_db.slots.is_empty() {
            let slots: Vec<std::sync::Arc<std::sync::Mutex<Option<Connection>>>> =
                self.epg_ro_db.slots.iter().map(std::sync::Arc::clone).collect();
            let start_idx = self
                .epg_ro_db
                .next_idx
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let ro_res = tokio::task::spawn_blocking(
                move || -> std::result::Result<Result<T, String>, Option<F>> {
                    let len = slots.len();
                    for offset in 0..len {
                        let slot = &slots[(start_idx + offset) % len];
                        if let Ok(guard) = slot.try_lock() {
                            if let Some(conn) = guard.as_ref() {
                                return Ok(f(conn));
                            }
                            return Err(Some(f));
                        }
                    }
                    let fallback_slot = &slots[start_idx % len];
                    match fallback_slot.lock() {
                        Ok(guard) => {
                            if let Some(conn) = guard.as_ref() {
                                Ok(f(conn))
                            } else {
                                Err(Some(f))
                            }
                        }
                        Err(_) => Err(None),
                    }
                },
            )
            .await
            .map_err(|e| format!("RO task hiba: {}", e))?;

            match ro_res {
                Ok(res) => res,
                Err(Some(f_fallback)) => {
                    let conn = self.db.lock().await;
                    run_blocking_in_place(|| f_fallback(&conn))
                }
                Err(None) => Err("RO DB lock hiba".to_string()),
            }
        } else {
            let conn = self.db.lock().await;
            run_blocking_in_place(|| f(&conn))
        }
    }
}

/// Runtime settings of the TMDB layer. The base URL is injectable so tests can point it at a mock server.
pub struct TmdbRuntime {
    pub base: String,
    /// Limits concurrent TMDB requests (sync enrichment + UI lookups share it).
    pub sem: tokio::sync::Semaphore,
    /// Pause before retrying a 5xx / network error.
    pub retry_delay: std::time::Duration,
    /// Serializes concurrent cache-backed TMDB lookups (`search:{lang}:{query}`, `id:{type}:{id}:{lang}`).
    pub cache_inflight: trakt::client::InflightMap,
    /// Coalesces concurrent raw HTTP TMDB calls sharing the same flight key.
    pub(crate) http_inflight: trakt::client::SharedInflightMap<Result<String, TmdbError>>,
    /// In-memory cache of the decrypted TMDB API key (`None` = unloaded, `Some(None)` = unset).
    pub(crate) api_key_cache: tokio::sync::RwLock<Option<Option<zeroize::Zeroizing<String>>>>,
}

impl TmdbRuntime {
    pub const DEFAULT_BASE: &'static str = "https://api.themoviedb.org/3";
    const MAX_CONCURRENT: usize = 4;

    pub fn new() -> Self {
        Self::with_base(Self::DEFAULT_BASE, std::time::Duration::from_millis(500))
    }

    pub fn with_base(base: impl Into<String>, retry_delay: std::time::Duration) -> Self {
        TmdbRuntime {
            base: base.into(),
            sem: tokio::sync::Semaphore::new(Self::MAX_CONCURRENT),
            retry_delay,
            cache_inflight: std::sync::Mutex::new(HashMap::new()),
            http_inflight: std::sync::Mutex::new(HashMap::new()),
            api_key_cache: tokio::sync::RwLock::new(None),
        }
    }
}

impl Default for TmdbRuntime {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
struct Channel {
    id: String,
    name: String,
    original_name: Option<String>,
    custom_name: Option<String>,
    icon: String,
    custom_icon: Option<String>,
    cached_icon: Option<String>,
    #[serde(default)]
    icon_failed: bool,
    is_favorite: bool,
    is_hidden: bool,
    #[serde(default)]
    source_id: Option<String>,
    #[serde(default)]
    source_name: Option<String>,
    #[serde(default)]
    country_code: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
struct Programme {
    #[serde(default)]
    id: Option<i64>,
    channel: String,
    start: String,
    stop: String,
    #[serde(default)]
    start_ts: Option<i64>,
    #[serde(default)]
    stop_ts: Option<i64>,
    title: String,
    desc: String,
    #[serde(default)]
    desc_truncated: bool,
    #[serde(default)]
    source_id: Option<String>,
    #[serde(default)]
    time_offset: Option<i32>,
    #[serde(default)]
    is_trakt_watchlist: Option<bool>,
    #[serde(default)]
    fav_key: Option<String>,
}

#[derive(Serialize, Deserialize, Debug)]
struct EpgResponse {
    channels: Vec<Channel>,
    programmes: Vec<Programme>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
struct ChannelWithNow {
    #[serde(flatten)]
    channel: Channel,
    now_title: Option<String>,
    now_start: Option<String>,
    now_stop: Option<String>,
    now_start_ts: Option<i64>,
    now_stop_ts: Option<i64>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
struct EpgSearchHit {
    channel_id: String,
    channel_name: String,
    channel_icon: Option<String>,
    source_id: String,
    source_name: String,
    time_offset: i32,
    start: String,
    stop: String,
    start_ts: i64,
    stop_ts: i64,
    title: String,
    desc: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
struct SourceEpgMetaResponse {
    channels: Vec<Channel>,
    dates: Vec<String>,
    active_channel_ids: Vec<String>,
    earliest_actual_start_ts: Option<i64>,
    time_offset: i32,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
struct DayActiveChannelsResponse {
    active_channel_ids: Vec<String>,
    earliest_actual_start_ts: Option<i64>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
struct WindowProgramme {
    id: i64,
    source_id: String,
    channel_id: String,
    start_ts: i64,
    stop_ts: i64,
    title: String,
    desc: String,
    desc_truncated: bool,
    is_trakt_watchlist: bool,
    fav_key: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
struct FavoriteItem {
    title: String,
    fav_key: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
struct ToggleFavoriteResult {
    is_favorite: bool,
    title: String,
    fav_key: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
struct EpgGridFirstHit {
    channel_id: String,
    start_ts: i64,
    title: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
struct EpgGridSearchResult {
    matched_channel_ids: Vec<String>,
    matched_titles: Vec<String>,
    first_hit: Option<EpgGridFirstHit>,
}

use crate::migrations::{EMBEDDED_ENGLISH_LNG, EMBEDDED_HUNGARIAN_LNG};

fn get_embedded_language(lang: &str) -> Option<&'static str> {
    match lang.to_lowercase().as_str() {
        "english" | "en" => Some(EMBEDDED_ENGLISH_LNG),
        "hungarian" | "hu" => Some(EMBEDDED_HUNGARIAN_LNG),
        _ => None,
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Source {
    id: String,
    name: String,
    url: String,
    last_downloaded: Option<String>,
    country_code: Option<String>,
    time_offset: Option<i32>,
    #[serde(default)]
    sort_position: Option<i64>,
    #[serde(default)]
    channel_count: Option<i64>,
    #[serde(default)]
    favorite_count: Option<i64>,
    #[serde(default)]
    hidden_count: Option<i64>,
}

fn resolve_app_data_dir(app: &tauri::App) -> Result<PathBuf, String> {
    #[cfg(target_os = "android")]
    let dir = {
        use tauri::Manager;
        app.path()
            .app_data_dir()
            .map_err(|e| format!("app_data_dir hiba: {e}"))?
    };
    #[cfg(not(target_os = "android"))]
    let dir = {
        let _ = app;
        let mut p = dirs::data_dir().ok_or_else(|| {
            "Nem sikerült lekérdezni a rendszer alkalmazás-adatkönyvtárát.".to_string()
        })?;
        p.push("epg-viewer");
        p
    };
    fs::create_dir_all(&dir).map_err(|e| format!("Adatkönyvtár létrehozási hiba: {e}"))?;
    Ok(dir)
}

fn open_and_init_db(data_dir: &std::path::Path) -> Result<Connection, String> {
    let db_path = data_dir.join("epg.db");
    let mut conn = Connection::open(&db_path)
        .map_err(|e| format!("DB megnyitási hiba: {}", e))?;

    let _ = conn.execute("PRAGMA foreign_keys = ON;", []);

    // images.db csatolása külön adatbázisként
    let images_db_path = data_dir.join("images.db");
    let attach_sql = format!(
        "ATTACH DATABASE '{}' AS images_db",
        images_db_path.to_string_lossy().replace('\'', "''")
    );
    conn.execute(&attach_sql, [])
        .map_err(|e| format!("images.db csatolási hiba: {}", e))?;

    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS images_db.images (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            sha256 TEXT NOT NULL UNIQUE,
            mime_type TEXT NOT NULL,
            byte_size INTEGER NOT NULL,
            data TEXT NOT NULL,
            created_at TEXT NOT NULL
        );
        CREATE UNIQUE INDEX IF NOT EXISTS images_db.idx_images_sha256 ON images (sha256);

        CREATE TABLE IF NOT EXISTS images_db.image_urls (
            url TEXT PRIMARY KEY,
            image_id INTEGER NOT NULL,
            image_type TEXT NOT NULL,
            created_at TEXT NOT NULL,
            FOREIGN KEY (image_id) REFERENCES images(id) ON DELETE CASCADE
        );
        CREATE INDEX IF NOT EXISTS images_db.idx_image_urls_image_id ON image_urls (image_id);

        CREATE TABLE IF NOT EXISTS images_db.failed_logo_cache (
            url TEXT PRIMARY KEY,
            status_code INTEGER,
            error TEXT NOT NULL,
            failed_at INTEGER NOT NULL,
            expires_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS images_db.idx_failed_logo_expires ON failed_logo_cache (expires_at);",
    )
    .map_err(|e| format!("images_db táblák inicializálási hiba: {}", e))?;

    // Ellenőrizzük, hogy létezik-e még korábbi valódi táblaként a main.logo_cache
    let is_old_table: bool = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'logo_cache'",
        [],
        |r| r.get::<_, i64>(0),
    ).unwrap_or(0) > 0;

    if is_old_table {
        if let Ok(mut stmt) = conn.prepare("SELECT url, data, created_at FROM main.logo_cache") {
            let rows = stmt.query_map([], |row| {
                let url: String = row.get(0)?;
                let data: String = row.get(1)?;
                let cr: String = row.get(2).unwrap_or_default();
                Ok((url, data, cr))
            });

            if let Ok(iter) = rows {
                use sha2::{Digest, Sha256};
                for item in iter.flatten() {
                    let (url, data, created_at) = item;
                    if data.trim().is_empty() { continue; }

                    let mut hasher = Sha256::new();
                    hasher.update(data.as_bytes());
                    let hash_hex = format!("{:x}", hasher.finalize());

                    let mime = if data.contains("image/svg+xml") || url.ends_with(".svg") {
                        "image/svg+xml"
                    } else if data.contains("image/jpeg") {
                        "image/jpeg"
                    } else if data.contains("image/webp") {
                        "image/webp"
                    } else {
                        "image/png"
                    };
                    let byte_size = data.len() as i64;
                    let img_type = if url.contains("image.tmdb.org") { "poster" } else { "logo" };

                    let _ = conn.execute(
                        "INSERT OR IGNORE INTO images_db.images (sha256, mime_type, byte_size, data, created_at)
                         VALUES (?1, ?2, ?3, ?4, COALESCE(NULLIF(?5, ''), datetime('now')))",
                        params![hash_hex, mime, byte_size, data, created_at],
                    );

                    let img_id: Option<i64> = conn.query_row(
                        "SELECT id FROM images_db.images WHERE sha256 = ?1",
                        params![hash_hex],
                        |r| r.get(0),
                    ).ok();

                    if let Some(id) = img_id {
                        let _ = conn.execute(
                            "INSERT OR REPLACE INTO images_db.image_urls (url, image_id, image_type, created_at)
                             VALUES (?1, ?2, ?3, COALESCE(NULLIF(?4, ''), datetime('now')))",
                            params![url, id, img_type, created_at],
                        );
                    }
                }
            }
        }
        let _ = conn.execute("DROP TABLE main.logo_cache", []);
        let _ = conn.execute("VACUUM", []);
    }

    // Régi kompatibilitási nézetek eltávolítása a lassú materializáció elkerülésére
    let _ = conn.execute("DROP VIEW IF EXISTS images_db.logo_cache", []);
    let _ = conn.execute("DROP VIEW IF EXISTS main.logo_cache", []);

    // 1. WAL naplózási mód bekapcsolása mindkét adatbázison a párhuzamos read-only lekérdezésekhez
    let _ = conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA images_db.journal_mode = WAL;
         PRAGMA wal_autocheckpoint = 1000;
         PRAGMA images_db.wal_autocheckpoint = 1000;",
    );

    // 2. Teljesítmény-optimalizáló PRAGMA beállítások (gyors memóriagyorsítótár + mmap + busy timeout)
    #[cfg(target_os = "android")]
    let pragma_sql = "PRAGMA busy_timeout = 5000;
         PRAGMA synchronous = NORMAL;
         PRAGMA cache_size = -16000;
         PRAGMA temp_store = MEMORY;
         PRAGMA main.mmap_size = 67108864;
         PRAGMA images_db.mmap_size = 0;
         PRAGMA images_db.busy_timeout = 5000;
         PRAGMA images_db.synchronous = NORMAL;
         PRAGMA images_db.cache_size = -8000;";
    #[cfg(not(target_os = "android"))]
    let pragma_sql = "PRAGMA busy_timeout = 5000;
         PRAGMA synchronous = NORMAL;
         PRAGMA cache_size = -64000;
         PRAGMA temp_store = MEMORY;
         PRAGMA main.mmap_size = 268435456;
         PRAGMA images_db.mmap_size = 0;
         PRAGMA images_db.busy_timeout = 5000;
         PRAGMA images_db.synchronous = NORMAL;
         PRAGMA images_db.cache_size = -32000;";
    let _ = conn.execute_batch(pragma_sql);

    migrations::run_migrations(&conn, Some(&db_path))?;

    let secret_store = trakt::secret::default_secret_store();
    if let Err(err) = migrate_plaintext_tmdb_api_key(&mut conn, secret_store.as_ref()) {
        eprintln!("[TMDB] API kulcs DPAPI migráció sikertelen: {}", err);
    }

    Ok(conn)
}

fn query_all_favorites_channels(conn: &Connection) -> Result<Vec<Channel>, String> {
    let mut stmt = conn.prepare(
        "SELECT c.id,
                c.source_id,
                COALESCE(s.name, '') AS source_name,
                COALESCE(NULLIF(cus.custom_name, ''), c.name) AS display_name,
                c.name AS original_name,
                cus.custom_name,
                c.icon,
                cus.custom_icon,
                img.sha256 AS cached_sha,
                COALESCE(cus.is_favorite, 0),
                COALESCE(cus.is_hidden, 0),
                COALESCE(s.country_code, 'HU') AS country_code
         FROM channels c
         JOIN sources s ON s.id = c.source_id
         JOIN channel_user_settings cus ON cus.source_id = c.source_id AND cus.channel_id = c.id
         LEFT JOIN channel_orders co ON co.source_id = c.source_id AND co.channel_id = c.id
         LEFT JOIN channel_orders co_fav ON co_fav.source_id = '__ALL_FAVORITES__' AND co_fav.channel_id = (c.source_id || '::' || c.id)
         LEFT JOIN images_db.image_urls iu ON iu.url = COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), ''))
         LEFT JOIN images_db.images img ON img.id = iu.image_id
         WHERE cus.is_favorite = 1 AND COALESCE(cus.is_hidden, 0) = 0
         ORDER BY
            CASE WHEN co_fav.position IS NOT NULL THEN 0 ELSE 1 END,
            co_fav.position ASC,
            COALESCE(s.sort_position, s.rowid) ASC,
            CASE WHEN co.position IS NOT NULL THEN 0 ELSE 1 END,
            co.position ASC,
            display_name ASC"
    ).map_err(|e| e.to_string())?;

    let channel_iter = stmt.query_map([], |row| {
        let raw_id: String = row.get(0)?;
        let src_id: String = row.get(1)?;
        let src_name: String = row.get(2)?;
        let composite_id = format!("{}::{}", src_id, raw_id);
        let cached_sha: Option<String> = row.get(8)?;
        let is_fav: i32 = row.get(9)?;
        let is_hid: i32 = row.get(10)?;
        let country_code: String = row.get(11)?;
        let cached_icon = cached_sha
            .filter(|s| !s.trim().is_empty())
            .map(|sha| image_protocol_url(&sha));
        Ok(Channel {
            id: composite_id,
            name: row.get(3)?,
            original_name: row.get(4)?,
            custom_name: row.get(5)?,
            icon: row.get(6)?,
            custom_icon: row.get(7)?,
            cached_icon,
            icon_failed: false,
            is_favorite: is_fav == 1,
            is_hidden: is_hid == 1,
            source_id: Some(src_id),
            source_name: Some(src_name),
            country_code: Some(country_code),
        })
    }).map_err(|e| e.to_string())?;

    Ok(channel_iter.flatten().collect())
}

fn query_source_channels(conn: &Connection, source_id: &str) -> Result<Vec<Channel>, String> {
    let mut stmt = conn.prepare(
        "SELECT c.id,
                COALESCE(NULLIF(cus.custom_name, ''), c.name) AS display_name,
                c.name AS original_name,
                cus.custom_name,
                c.icon,
                cus.custom_icon,
                img.sha256 AS cached_sha,
                COALESCE(cus.is_favorite, 0),
                COALESCE(cus.is_hidden, 0),
                COALESCE(s.country_code, 'HU') AS country_code,
                COALESCE(s.name, '') AS source_name
         FROM channels c
         JOIN sources s ON s.id = c.source_id
         LEFT JOIN channel_user_settings cus ON cus.source_id = c.source_id AND cus.channel_id = c.id
         LEFT JOIN channel_orders co ON co.source_id = c.source_id AND co.channel_id = c.id
         LEFT JOIN images_db.image_urls iu ON iu.url = COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), ''))
         LEFT JOIN images_db.images img ON img.id = iu.image_id
         WHERE c.source_id = ?1
         ORDER BY
            COALESCE(cus.is_favorite, 0) DESC,
            CASE WHEN co.position IS NOT NULL THEN 0 ELSE 1 END,
            co.position ASC,
            display_name ASC"
    ).map_err(|e| e.to_string())?;

    let channel_iter = stmt.query_map(params![source_id], |row| {
        let cached_sha: Option<String> = row.get(6)?;
        let is_fav: i32 = row.get(7)?;
        let is_hid: i32 = row.get(8)?;
        let country_code: String = row.get(9)?;
        let src_name: String = row.get(10)?;
        let cached_icon = cached_sha
            .filter(|s| !s.trim().is_empty())
            .map(|sha| image_protocol_url(&sha));
        Ok(Channel {
            id: row.get(0)?,
            name: row.get(1)?,
            original_name: row.get(2)?,
            custom_name: row.get(3)?,
            icon: row.get(4)?,
            custom_icon: row.get(5)?,
            cached_icon,
            icon_failed: false,
            is_favorite: is_fav == 1,
            is_hidden: is_hid == 1,
            source_id: Some(source_id.to_string()),
            source_name: Some(src_name),
            country_code: Some(country_code),
        })
    }).map_err(|e| e.to_string())?;

    Ok(channel_iter.flatten().collect())
}

#[tauri::command]
async fn get_source_channels(state: tauri::State<'_, AppState>, source_id: String) -> Result<Vec<Channel>, String> {
    if source_id.trim().is_empty() {
        return Ok(Vec::new());
    }
    state
        .run_ro(move |conn| {
            if source_id == "__ALL_FAVORITES__" {
                query_all_favorites_channels(conn)
            } else {
                query_source_channels(conn, &source_id)
            }
        })
        .await
}

async fn get_all_favorites_epg_data(state: &AppState) -> Result<EpgResponse, String> {
    let conn = state.db.lock().await;
    let channels = query_all_favorites_channels(&conn)?;

    let mut stmt = conn.prepare(
        "SELECT p.channel_id, p.source_id, p.start, p.stop, p.title, p.desc, COALESCE(s.time_offset, 0)
         FROM channel_user_settings cus
         JOIN sources s ON s.id = cus.source_id
         JOIN programmes p ON p.source_id = cus.source_id AND p.channel_id = cus.channel_id
         WHERE cus.is_favorite = 1 AND COALESCE(cus.is_hidden, 0) = 0"
    ).map_err(|e| e.to_string())?;

    let prog_iter = stmt.query_map([], |row| {
        let raw_ch_id: String = row.get(0)?;
        let src_id: String = row.get(1)?;
        let composite_id = format!("{}::{}", src_id, raw_ch_id);
        let offset: i32 = row.get(6)?;
        Ok(Programme {
            id: None,
            channel: composite_id,
            start: row.get(2)?,
            stop: row.get(3)?,
            start_ts: None,
            stop_ts: None,
            title: row.get(4)?,
            desc: row.get(5)?,
            desc_truncated: false,
            source_id: Some(src_id),
            time_offset: Some(offset),
            is_trakt_watchlist: None,
            fav_key: None,
        })
    }).map_err(|e| e.to_string())?;

    let mut programmes = Vec::new();
    for p in prog_iter.flatten() { programmes.push(p); }

    Ok(EpgResponse { channels, programmes })
}

#[tauri::command]
async fn get_epg_data(state: tauri::State<'_, AppState>, source_id: String) -> Result<EpgResponse, String> {
    if source_id.trim().is_empty() {
        return Ok(EpgResponse { channels: Vec::new(), programmes: Vec::new() });
    }

    if source_id == "__ALL_FAVORITES__" {
        return get_all_favorites_epg_data(state.inner()).await;
    }

    let conn = state.db.lock().await;
    let channels = query_source_channels(&conn, &source_id)?;

    let mut stmt = conn.prepare("SELECT channel_id, start, stop, title, desc FROM programmes WHERE source_id = ?1").map_err(|e| e.to_string())?;
    let prog_iter = stmt.query_map(params![source_id], |row| {
        Ok(Programme {
            id: None,
            channel: row.get(0)?,
            start: row.get(1)?,
            stop: row.get(2)?,
            start_ts: None,
            stop_ts: None,
            title: row.get(3)?,
            desc: row.get(4)?,
            desc_truncated: false,
            source_id: Some(source_id.clone()),
            time_offset: None,
            is_trakt_watchlist: None,
            fav_key: None,
        })
    }).map_err(|e| e.to_string())?;

    let mut programmes = Vec::new();
    for p in prog_iter.flatten() { programmes.push(p); }

    Ok(EpgResponse { channels, programmes })
}

fn civil_days_from_ymd(year: i64, month: i64, day: i64) -> i64 {
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn ymd_from_civil_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    (y + if m <= 2 { 1 } else { 0 }, m, d)
}

pub(crate) fn date_str_ymd_window(date_str: &str) -> Option<(String, String)> {
    let digits: String = date_str.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() < 8 {
        return None;
    }
    let year: i64 = digits[0..4].parse().ok()?;
    let month: i64 = digits[4..6].parse().ok()?;
    let day: i64 = digits[6..8].parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let days = civil_days_from_ymd(year, month, day);
    let (py, pm, pd) = ymd_from_civil_days(days - 1);
    let (ny, nm, nd) = ymd_from_civil_days(days + 1);
    Some((
        format!("{py:04}{pm:02}{pd:02}"),
        format!("{ny:04}{nm:02}{nd:02}"),
    ))
}

fn date_str_epoch_window(date_str: &str) -> Option<(i64, i64)> {
    let digits: String = date_str.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() < 8 {
        return None;
    }
    let year: i64 = digits[0..4].parse().ok()?;
    let month: i64 = digits[4..6].parse().ok()?;
    let day: i64 = digits[6..8].parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let days = civil_days_from_ymd(year, month, day);
    // ±24h margin around local midnight so any time_offset still hits idx_prog_src_ts without string prefix scans
    Some(((days - 1) * 86400, (days + 2) * 86400))
}

fn query_channel_programmes_inner(
    conn: &Connection,
    source_id: &str,
    channel_id: &str,
    date_str: Option<&str>,
) -> Result<Vec<Programme>, String> {
    if source_id.trim().is_empty() || channel_id.trim().is_empty() {
        return Ok(Vec::new());
    }

    let (real_src, real_ch, out_ch, include_offset) = if source_id == "__ALL_FAVORITES__" {
        if let Some((s, c)) = channel_id.split_once("::") {
            (s.to_string(), c.to_string(), channel_id.to_string(), true)
        } else {
            return Ok(Vec::new());
        }
    } else {
        (
            source_id.to_string(),
            channel_id.to_string(),
            channel_id.to_string(),
            false,
        )
    };

    let window = date_str.and_then(date_str_ymd_window);
    let mut sql = String::from(
        "SELECT p.id, p.start, p.stop, p.start_ts, p.stop_ts, p.title,
                substr(COALESCE(p.desc, ''), 1, 240) AS short_desc,
                length(COALESCE(p.desc, '')) > 240 AS truncated,
                COALESCE(s.time_offset, 0)
         FROM programmes p
         LEFT JOIN sources s ON s.id = p.source_id
         WHERE p.source_id = ?1 AND p.channel_id = ?2",
    );
    if window.is_some() {
        sql.push_str(" AND substr(p.start, 1, 8) BETWEEN ?3 AND ?4");
    }
    sql.push_str(" ORDER BY COALESCE(p.start_ts, 0) ASC, p.start ASC");

    let mut fav_key_cache: HashMap<String, String> = HashMap::new();
    let mut resolve_fav_key = |title: &str| -> String {
        if let Some(k) = fav_key_cache.get(title) {
            return k.clone();
        }
        let (_, fk, _) = compute_fav_key(title);
        fav_key_cache.insert(title.to_string(), fk.clone());
        fk
    };

    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let mut rows_vec = Vec::new();
    if let Some((prev_ymd, next_ymd)) = window {
        let iter = stmt
            .query_map(params![real_src, real_ch, prev_ymd, next_ymd], |row| {
                let offset: i32 = row.get(8)?;
                let title: String = row.get(5)?;
                Ok(Programme {
                    id: row.get(0)?,
                    channel: out_ch.clone(),
                    start: row.get(1)?,
                    stop: row.get(2)?,
                    start_ts: row.get(3)?,
                    stop_ts: row.get(4)?,
                    title,
                    desc: row.get(6)?,
                    desc_truncated: row.get::<_, i64>(7).unwrap_or(0) != 0,
                    source_id: Some(real_src.clone()),
                    time_offset: if include_offset { Some(offset) } else { None },
                    is_trakt_watchlist: None,
                    fav_key: None,
                })
            })
            .map_err(|e| e.to_string())?;
        for mut item in iter.flatten() {
            let fk = resolve_fav_key(&item.title);
            item.fav_key = if fk.is_empty() { None } else { Some(fk) };
            rows_vec.push(item);
        }
    } else {
        let iter = stmt
            .query_map(params![real_src, real_ch], |row| {
                let offset: i32 = row.get(8)?;
                let title: String = row.get(5)?;
                Ok(Programme {
                    id: row.get(0)?,
                    channel: out_ch.clone(),
                    start: row.get(1)?,
                    stop: row.get(2)?,
                    start_ts: row.get(3)?,
                    stop_ts: row.get(4)?,
                    title,
                    desc: row.get(6)?,
                    desc_truncated: row.get::<_, i64>(7).unwrap_or(0) != 0,
                    source_id: Some(real_src.clone()),
                    time_offset: if include_offset { Some(offset) } else { None },
                    is_trakt_watchlist: None,
                    fav_key: None,
                })
            })
            .map_err(|e| e.to_string())?;
        for mut item in iter.flatten() {
            let fk = resolve_fav_key(&item.title);
            item.fav_key = if fk.is_empty() { None } else { Some(fk) };
            rows_vec.push(item);
        }
    }

    Ok(rows_vec)
}

#[tauri::command]
async fn get_channel_programmes(
    state: tauri::State<'_, AppState>,
    source_id: String,
    channel_id: String,
    date_str: Option<String>,
) -> Result<Vec<Programme>, String> {
    let mut programmes = state
        .run_ro(move |conn| {
            query_channel_programmes_inner(conn, &source_id, &channel_id, date_str.as_deref())
        })
        .await?;
    if !programmes.is_empty() {
        let mut seen = std::collections::HashSet::with_capacity(programmes.len());
        let mut unique_titles = Vec::with_capacity(programmes.len());
        for p in &programmes {
            if seen.insert(p.title.as_str()) {
                unique_titles.push(p.title.clone());
            }
        }
        let matched = trakt::matcher::match_titles_for_state(state.inner(), &unique_titles).await;
        for p in &mut programmes {
            p.is_trakt_watchlist = Some(matched.contains(&p.title));
        }
    }
    Ok(programmes)
}

fn query_source_channels_with_now_inner(
    conn: &Connection,
    source_id: &str,
    now_ts: i64,
) -> Result<Vec<ChannelWithNow>, String> {
    if source_id.trim().is_empty() {
        return Ok(Vec::new());
    }

    let is_all_fav = source_id == "__ALL_FAVORITES__";
    let channels = if is_all_fav {
        query_all_favorites_channels(conn)?
    } else {
        query_source_channels(conn, source_id)?
    };

    struct NowInfo {
        title: String,
        start: String,
        stop: String,
        start_ts: i64,
        stop_ts: i64,
    }

    let mut now_map: HashMap<String, NowInfo> = HashMap::new();
    if is_all_fav {
        let mut stmt = conn
            .prepare(
                "SELECT p.source_id || '::' || p.channel_id AS key_id,
                        p.title, p.start, p.stop, p.start_ts, COALESCE(p.stop_ts, p.start_ts + 1800)
                 FROM channel_user_settings cus
                 JOIN programmes p ON p.source_id = cus.source_id AND p.channel_id = cus.channel_id
                 WHERE cus.is_favorite = 1 AND COALESCE(cus.is_hidden, 0) = 0
                   AND p.start_ts >= (?1 - 86400)
                   AND p.start_ts <= ?1
                   AND COALESCE(p.stop_ts, p.start_ts + 1800) > ?1
                 ORDER BY p.start_ts DESC",
            )
            .map_err(|e| e.to_string())?;
        let iter = stmt
            .query_map(params![now_ts], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    NowInfo {
                        title: row.get(1)?,
                        start: row.get(2)?,
                        stop: row.get(3)?,
                        start_ts: row.get(4)?,
                        stop_ts: row.get(5)?,
                    },
                ))
            })
            .map_err(|e| e.to_string())?;
        for (k, info) in iter.flatten() {
            now_map.entry(k).or_insert(info);
        }
    } else {
        let mut stmt = conn
            .prepare(
                "SELECT p.channel_id, p.title, p.start, p.stop, p.start_ts, COALESCE(p.stop_ts, p.start_ts + 1800)
                 FROM programmes p
                 WHERE p.source_id = ?1
                   AND p.start_ts >= (?2 - 86400)
                   AND p.start_ts <= ?2
                   AND COALESCE(p.stop_ts, p.start_ts + 1800) > ?2
                 ORDER BY p.start_ts DESC",
            )
            .map_err(|e| e.to_string())?;
        let iter = stmt
            .query_map(params![source_id, now_ts], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    NowInfo {
                        title: row.get(1)?,
                        start: row.get(2)?,
                        stop: row.get(3)?,
                        start_ts: row.get(4)?,
                        stop_ts: row.get(5)?,
                    },
                ))
            })
            .map_err(|e| e.to_string())?;
        for (k, info) in iter.flatten() {
            now_map.entry(k).or_insert(info);
        }
    }

    Ok(channels
        .into_iter()
        .map(|channel| {
            let now = now_map.remove(&channel.id);
            ChannelWithNow {
                channel,
                now_title: now.as_ref().map(|n| n.title.clone()),
                now_start: now.as_ref().map(|n| n.start.clone()),
                now_stop: now.as_ref().map(|n| n.stop.clone()),
                now_start_ts: now.as_ref().map(|n| n.start_ts),
                now_stop_ts: now.as_ref().map(|n| n.stop_ts),
            }
        })
        .collect())
}

#[tauri::command]
async fn get_source_channels_with_now(
    state: tauri::State<'_, AppState>,
    source_id: String,
    now_ts: Option<i64>,
) -> Result<Vec<ChannelWithNow>, String> {
    let ts = now_ts.unwrap_or_else(trakt::now_epoch_secs);
    state
        .run_ro(move |conn| query_source_channels_with_now_inner(conn, &source_id, ts))
        .await
}

fn search_epg_programmes_inner(
    conn: &Connection,
    source_id: &str,
    query: &str,
    date_str: Option<&str>,
    limit: usize,
) -> Result<Vec<EpgSearchHit>, String> {
    if source_id.trim().is_empty() || limit == 0 {
        return Ok(Vec::new());
    }
    let prepared = crate::search::PreparedQuery::new(query, crate::search::SearchOptions::default());
    if prepared.is_empty || prepared.tokens.is_empty() {
        return Ok(Vec::new());
    }

    let is_all_fav = source_id == "__ALL_FAVORITES__";
    let epoch_window = date_str.and_then(date_str_epoch_window);

    let mut sql = String::from(
        "SELECT p.id,
                p.channel_id,
                p.source_id,
                COALESCE(s.name, '') AS source_name,
                COALESCE(NULLIF(cus.custom_name, ''), c.name) AS channel_name,
                COALESCE(NULLIF(cus.custom_icon, ''), c.icon) AS raw_icon,
                COALESCE(s.time_offset, 0) AS time_offset,
                p.start,
                p.stop,
                COALESCE(p.start_ts, 0) AS start_ts,
                COALESCE(p.stop_ts, p.start_ts + 1800, 0) AS stop_ts,
                p.title,
                p.desc
         FROM programmes p
         JOIN channels c ON c.source_id = p.source_id AND c.id = p.channel_id
         JOIN sources s ON s.id = p.source_id
         LEFT JOIN channel_user_settings cus ON cus.source_id = p.source_id AND cus.channel_id = p.channel_id
         WHERE COALESCE(cus.is_hidden, 0) = 0",
    );

    if is_all_fav {
        sql.push_str(" AND COALESCE(cus.is_favorite, 0) = 1");
        if epoch_window.is_some() {
            sql.push_str(" AND p.start_ts < ?2 AND COALESCE(p.stop_ts, p.start_ts + 1800) > ?1");
        }
    } else {
        sql.push_str(" AND p.source_id = ?1");
        if epoch_window.is_some() {
            sql.push_str(" AND p.start_ts < ?3 AND COALESCE(p.stop_ts, p.start_ts + 1800) > ?2");
        }
    }

    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let mut matches: Vec<(u8, i64, EpgSearchHit)> = Vec::new();
    let mut title_cache: HashMap<String, bool> = HashMap::new();

    let mut process_row = |row: &rusqlite::Row<'_>| -> rusqlite::Result<()> {
        let title: String = row.get(11)?;
        let title_matched = *title_cache
            .entry(title.clone())
            .or_insert_with(|| prepared.matches(&title));
        let desc_for_hit = if title_matched {
            // Defer reading/allocating `desc` for title hits until top-K truncation (`PERF-03`).
            String::new()
        } else {
            let desc: String = row.get(12)?;
            if !prepared.matches(&desc) {
                return Ok(());
            }
            desc
        };

        let prog_id: i64 = row.get(0)?;
        let raw_ch_id: String = row.get(1)?;
        let src_id: String = row.get(2)?;
        let raw_icon: String = row.get(5)?;
        let trimmed_icon = raw_icon.trim();
        let raw_icon_opt = if trimmed_icon.is_empty() {
            None
        } else {
            Some(trimmed_icon.to_string())
        };

        let out_ch_id = if is_all_fav {
            format!("{}::{}", src_id, raw_ch_id)
        } else {
            raw_ch_id
        };

        let hit = EpgSearchHit {
            channel_id: out_ch_id,
            channel_name: row.get(4)?,
            channel_icon: raw_icon_opt,
            source_id: src_id,
            source_name: row.get(3)?,
            time_offset: row.get(6)?,
            start: row.get(7)?,
            stop: row.get(8)?,
            start_ts: row.get(9)?,
            stop_ts: row.get(10)?,
            title,
            desc: desc_for_hit,
        };
        matches.push((if title_matched { 0 } else { 1 }, prog_id, hit));
        Ok(())
    };

    if is_all_fav {
        if let Some((w_start, w_end)) = epoch_window {
            let mut rows = stmt
                .query(params![w_start, w_end])
                .map_err(|e| e.to_string())?;
            while let Some(r) = rows.next().map_err(|e| e.to_string())? {
                let _ = process_row(r);
            }
        } else {
            let mut rows = stmt.query([]).map_err(|e| e.to_string())?;
            while let Some(r) = rows.next().map_err(|e| e.to_string())? {
                let _ = process_row(r);
            }
        }
    } else if let Some((w_start, w_end)) = epoch_window {
        let mut rows = stmt
            .query(params![source_id, w_start, w_end])
            .map_err(|e| e.to_string())?;
        while let Some(r) = rows.next().map_err(|e| e.to_string())? {
            let _ = process_row(r);
        }
    } else {
        let mut rows = stmt.query(params![source_id]).map_err(|e| e.to_string())?;
        while let Some(r) = rows.next().map_err(|e| e.to_string())? {
            let _ = process_row(r);
        }
    }

    matches.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.2.start_ts.cmp(&b.2.start_ts)));
    matches.truncate(limit);

    // Stage 2: Load `desc` ONLY for the final truncated title hits that skipped reading `p.desc`
    if let Ok(mut desc_stmt) = conn.prepare_cached("SELECT COALESCE(desc, '') FROM programmes WHERE id = ?1") {
        for (rank, prog_id, hit) in &mut matches {
            if *rank == 0 {
                if let Ok(d) = desc_stmt.query_row(params![*prog_id], |r| r.get::<_, String>(0)) {
                    hit.desc = d;
                }
            }
        }
    }

    let mut result: Vec<EpgSearchHit> = matches.into_iter().map(|(_, _, h)| h).collect();
    if let Ok(mut logo_stmt) = conn.prepare(
        "SELECT img.sha256
         FROM images_db.image_urls iu
         JOIN images_db.images img ON img.id = iu.image_id
         WHERE iu.url = ?1",
    ) {
        for hit in &mut result {
            if let Some(raw_url) = hit.channel_icon.as_deref() {
                if let Ok(sha) = logo_stmt.query_row(params![raw_url], |r| r.get::<_, String>(0)) {
                    if !sha.trim().is_empty() {
                        hit.channel_icon = Some(image_protocol_url(&sha));
                    }
                }
            }
        }
    }
    Ok(result)
}

#[tauri::command]
async fn search_epg_programmes(
    state: tauri::State<'_, AppState>,
    source_id: String,
    query: String,
    date_str: Option<String>,
    limit: Option<usize>,
) -> Result<Vec<EpgSearchHit>, String> {
    let capped_limit = limit.unwrap_or(150).clamp(1, 500);
    state
        .run_ro(move |conn| {
            search_epg_programmes_inner(conn, &source_id, &query, date_str.as_deref(), capped_limit)
        })
        .await
}

fn get_source_time_offset(conn: &Connection, source_id: &str) -> i32 {
    conn.query_row(
        "SELECT COALESCE(time_offset, 0) FROM sources WHERE id = ?1",
        params![source_id],
        |r| r.get::<_, i32>(0),
    )
    .unwrap_or(0)
}

fn source_has_programmes_in_range(
    conn: &Connection,
    source_id: &str,
    raw_start: i64,
    raw_end: i64,
) -> bool {
    conn.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM channels c
            WHERE c.source_id = ?1
              AND EXISTS (
                  SELECT 1 FROM programmes p
                  WHERE p.source_id = c.source_id
                    AND p.channel_id = c.id
                    AND p.start_ts >= (?2 - 86400)
                    AND p.start_ts < ?3
                    AND COALESCE(p.stop_ts, p.start_ts + 1800) > ?2
                  LIMIT 1
              )
            LIMIT 1
        )",
        params![source_id, raw_start, raw_end],
        |r| r.get::<_, bool>(0),
    )
    .unwrap_or(false)
}

fn query_source_epg_dates_inner(
    conn: &Connection,
    source_id: &str,
    tz_offset_secs: i64,
) -> Result<Vec<String>, String> {
    use std::collections::{BTreeSet, HashMap};

    if source_id == "__ALL_FAVORITES__" {
        let mut fav_stmt = conn
            .prepare(
                "SELECT c.source_id, c.id, COALESCE(s.time_offset, 0)
                 FROM channels c
                 JOIN sources s ON s.id = c.source_id
                 JOIN channel_user_settings cus ON cus.source_id = c.source_id AND cus.channel_id = c.id
                 WHERE cus.is_favorite = 1 AND COALESCE(cus.is_hidden, 0) = 0",
            )
            .map_err(|e| e.to_string())?;
        let fav_channels: Vec<(String, String, i64)> = fav_stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i32>(2)? as i64 * 3600,
                ))
            })
            .map_err(|e| e.to_string())?
            .flatten()
            .collect();

        if fav_channels.is_empty() {
            return Ok(Vec::new());
        }

        let mut source_offsets: HashMap<String, i64> = HashMap::new();
        for (src, _, off) in &fav_channels {
            source_offsets.insert(src.clone(), *off);
        }

        let mut candidate_days: BTreeSet<i64> = BTreeSet::new();
        for (src, off) in &source_offsets {
            let (min_raw, max_raw): (Option<i64>, Option<i64>) = conn
                .query_row(
                    "SELECT MIN(start_ts), MAX(start_ts) FROM programmes WHERE source_id = ?1 AND start_ts IS NOT NULL",
                    params![src],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap_or((None, None));
            if let (Some(min_r), Some(max_r)) = (min_raw, max_raw) {
                let d_min = (min_r + *off + tz_offset_secs).div_euclid(86400);
                let d_max = (max_r + *off + tz_offset_secs).div_euclid(86400) + 1;
                if d_max - d_min <= 90 {
                    for d in d_min..=d_max {
                        candidate_days.insert(d);
                    }
                } else {
                    for d in (d_max - 90).max(d_min)..=d_max {
                        candidate_days.insert(d);
                    }
                }
            }
        }

        let mut exists_stmt = conn
            .prepare_cached(
                "SELECT EXISTS(
                    SELECT 1 FROM programmes p
                    WHERE p.source_id = ?1
                      AND p.channel_id = ?2
                      AND p.start_ts >= (?3 - 86400)
                      AND p.start_ts < ?4
                      AND COALESCE(p.stop_ts, p.start_ts + 1800) > ?3
                    LIMIT 1
                )",
            )
            .map_err(|e| e.to_string())?;

        let mut dates = Vec::new();
        for day in candidate_days {
            let d_start = day * 86400 - tz_offset_secs;
            let d_end = d_start + 86400;
            let any_hit = fav_channels.iter().any(|(src, ch, off)| {
                exists_stmt
                    .query_row(params![src, ch, d_start - *off, d_end - *off], |r| {
                        r.get::<_, bool>(0)
                    })
                    .unwrap_or(false)
            });
            if any_hit {
                let (y, m, d) = ymd_from_civil_days(day);
                dates.push(format!("{:04}-{:02}-{:02}", y, m, d));
            }
        }
        return Ok(dates);
    }

    let offset_secs = get_source_time_offset(conn, source_id) as i64 * 3600;
    let (min_raw, max_raw): (Option<i64>, Option<i64>) = conn
        .query_row(
            "SELECT MIN(start_ts), MAX(start_ts) FROM programmes WHERE source_id = ?1 AND start_ts IS NOT NULL",
            params![source_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap_or((None, None));

    let (Some(min_r), Some(max_r)) = (min_raw, max_raw) else {
        return Ok(Vec::new());
    };

    let min_day = (min_r + offset_secs + tz_offset_secs).div_euclid(86400);
    let max_day = (max_r + offset_secs + tz_offset_secs).div_euclid(86400) + 1;

    let mut dates = Vec::new();
    if max_day - min_day <= 90 {
        for day in min_day..=max_day {
            let d_start = day * 86400 - tz_offset_secs;
            let d_end = d_start + 86400;
            if source_has_programmes_in_range(conn, source_id, d_start - offset_secs, d_end - offset_secs) {
                let (y, m, d) = ymd_from_civil_days(day);
                dates.push(format!("{:04}-{:02}-{:02}", y, m, d));
            }
        }
    } else {
        let mut bucket_stmt = conn
            .prepare(
                "SELECT DISTINCT
                    CASE WHEN (start_ts + ?2) >= 0 THEN (start_ts + ?2) / 86400
                         ELSE ((start_ts + ?2) - 86399) / 86400 END AS d
                 FROM programmes
                 WHERE source_id = ?1 AND start_ts IS NOT NULL
                 ORDER BY d ASC",
            )
            .map_err(|e| e.to_string())?;
        let shift = offset_secs + tz_offset_secs;
        let days: Vec<i64> = bucket_stmt
            .query_map(params![source_id, shift], |r| r.get::<_, i64>(0))
            .map_err(|e| e.to_string())?
            .flatten()
            .collect();
        for day in days {
            let (y, m, d) = ymd_from_civil_days(day);
            dates.push(format!("{:04}-{:02}-{:02}", y, m, d));
        }
    }
    Ok(dates)
}

fn query_day_active_channels_inner(
    conn: &Connection,
    source_id: &str,
    day_start_ts: i64,
    day_end_ts: i64,
) -> Result<DayActiveChannelsResponse, String> {
    if source_id.trim().is_empty() || day_end_ts <= day_start_ts {
        return Ok(DayActiveChannelsResponse {
            active_channel_ids: Vec::new(),
            earliest_actual_start_ts: None,
        });
    }

    if source_id == "__ALL_FAVORITES__" {
        let mut stmt = conn
            .prepare(
                "SELECT c.source_id, c.id, COALESCE(s.time_offset, 0)
                 FROM channels c
                 JOIN sources s ON s.id = c.source_id
                 JOIN channel_user_settings cus ON cus.source_id = c.source_id AND cus.channel_id = c.id
                 WHERE cus.is_favorite = 1 AND COALESCE(cus.is_hidden, 0) = 0",
            )
            .map_err(|e| e.to_string())?;
        let fav_channels: Vec<(String, String, i64)> = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i32>(2)? as i64 * 3600,
                ))
            })
            .map_err(|e| e.to_string())?
            .flatten()
            .collect();

        let mut check_stmt = conn
            .prepare_cached(
                "SELECT MIN(p.start_ts)
                 FROM programmes p
                 WHERE p.source_id = ?1
                   AND p.channel_id = ?2
                   AND p.start_ts >= (?3 - 86400)
                   AND p.start_ts < ?4
                   AND COALESCE(p.stop_ts, p.start_ts + 1800) > ?3",
            )
            .map_err(|e| e.to_string())?;

        let mut active_channel_ids = Vec::new();
        let mut earliest_actual_start_ts: Option<i64> = None;

        for (src, ch, offset_secs) in fav_channels {
            let raw_start = day_start_ts - offset_secs;
            let raw_end = day_end_ts - offset_secs;
            let min_raw: Option<i64> = check_stmt
                .query_row(params![src, ch, raw_start, raw_end], |r| r.get(0))
                .unwrap_or(None);
            if let Some(raw_min) = min_raw {
                active_channel_ids.push(format!("{}::{}", src, ch));
                let eff_min = raw_min + offset_secs;
                earliest_actual_start_ts = Some(match earliest_actual_start_ts {
                    Some(prev) => prev.min(eff_min),
                    None => eff_min,
                });
            }
        }

        return Ok(DayActiveChannelsResponse {
            active_channel_ids,
            earliest_actual_start_ts,
        });
    }

    let offset_secs = get_source_time_offset(conn, source_id) as i64 * 3600;
    let raw_start = day_start_ts - offset_secs;
    let raw_end = day_end_ts - offset_secs;

    let mut active_stmt = conn
        .prepare(
            "SELECT c.id
             FROM channels c
             WHERE c.source_id = ?1
               AND EXISTS (
                   SELECT 1 FROM programmes p
                   WHERE p.source_id = c.source_id
                     AND p.channel_id = c.id
                     AND p.start_ts >= (?2 - 86400)
                     AND p.start_ts < ?3
                     AND COALESCE(p.stop_ts, p.start_ts + 1800) > ?2
               )",
        )
        .map_err(|e| e.to_string())?;
    let active_channel_ids: Vec<String> = active_stmt
        .query_map(params![source_id, raw_start, raw_end], |r| r.get::<_, String>(0))
        .map_err(|e| e.to_string())?
        .flatten()
        .collect();

    let min_raw: Option<i64> = if active_channel_ids.is_empty() {
        None
    } else {
        conn.query_row(
            "SELECT MIN(p.start_ts)
             FROM programmes p
             WHERE p.source_id = ?1
               AND p.start_ts >= (?2 - 86400)
               AND p.start_ts < ?3
               AND COALESCE(p.stop_ts, p.start_ts + 1800) > ?2",
            params![source_id, raw_start, raw_end],
            |r| r.get(0),
        )
        .unwrap_or(None)
    };

    Ok(DayActiveChannelsResponse {
        active_channel_ids,
        earliest_actual_start_ts: min_raw.map(|v| v + offset_secs),
    })
}

fn query_source_epg_meta_inner(
    conn: &Connection,
    source_id: &str,
    day_start_ts: i64,
    day_end_ts: i64,
    tz_offset_secs: i64,
) -> Result<SourceEpgMetaResponse, String> {
    if source_id.trim().is_empty() {
        return Ok(SourceEpgMetaResponse {
            channels: Vec::new(),
            dates: Vec::new(),
            active_channel_ids: Vec::new(),
            earliest_actual_start_ts: None,
            time_offset: 0,
        });
    }

    let is_all_fav = source_id == "__ALL_FAVORITES__";
    let channels = if is_all_fav {
        query_all_favorites_channels(conn)?
    } else {
        query_source_channels(conn, source_id)?
    };
    let time_offset = if is_all_fav {
        0
    } else {
        get_source_time_offset(conn, source_id)
    };
    let dates = query_source_epg_dates_inner(conn, source_id, tz_offset_secs)?;
    let day_active = query_day_active_channels_inner(conn, source_id, day_start_ts, day_end_ts)?;

    Ok(SourceEpgMetaResponse {
        channels,
        dates,
        active_channel_ids: day_active.active_channel_ids,
        earliest_actual_start_ts: day_active.earliest_actual_start_ts,
        time_offset,
    })
}

#[tauri::command]
async fn get_source_epg_meta(
    state: tauri::State<'_, AppState>,
    source_id: String,
    day_start_ts: i64,
    day_end_ts: i64,
    tz_offset_secs: i64,
) -> Result<SourceEpgMetaResponse, String> {
    state
        .run_ro(move |conn| {
            query_source_epg_meta_inner(conn, &source_id, day_start_ts, day_end_ts, tz_offset_secs)
        })
        .await
}

#[tauri::command]
async fn get_day_active_channels(
    state: tauri::State<'_, AppState>,
    source_id: String,
    day_start_ts: i64,
    day_end_ts: i64,
) -> Result<DayActiveChannelsResponse, String> {
    state
        .run_ro(move |conn| {
            query_day_active_channels_inner(conn, &source_id, day_start_ts, day_end_ts)
        })
        .await
}

fn query_epg_window_inner(
    conn: &Connection,
    source_id: &str,
    channel_ids: &[String],
    window_start_ts: i64,
    window_end_ts: i64,
) -> Result<Vec<WindowProgramme>, String> {
    if source_id.trim().is_empty() || channel_ids.is_empty() || window_end_ts <= window_start_ts {
        return Ok(Vec::new());
    }

    let mut items: Vec<WindowProgramme> = Vec::new();
    let mut fav_key_cache: HashMap<String, String> = HashMap::new();
    let mut resolve_fav_key = |title: &str| -> Option<String> {
        if let Some(k) = fav_key_cache.get(title) {
            return if k.is_empty() { None } else { Some(k.clone()) };
        }
        let (_, fk, _) = compute_fav_key(title);
        fav_key_cache.insert(title.to_string(), fk.clone());
        if fk.is_empty() { None } else { Some(fk) }
    };

    if source_id == "__ALL_FAVORITES__" {
        let mut by_src: HashMap<String, Vec<String>> = HashMap::new();
        for cid in channel_ids {
            if let Some((src, ch)) = cid.split_once("::") {
                by_src.entry(src.to_string()).or_default().push(ch.to_string());
            }
        }
        let mut stmt = conn
            .prepare_cached(
                "SELECT p.id, p.channel_id, p.start_ts, COALESCE(p.stop_ts, p.start_ts + 1800) AS eff_stop, p.title,
                        substr(COALESCE(p.desc, ''), 1, 240) AS short_desc,
                        length(COALESCE(p.desc, '')) > 240 AS truncated
                 FROM json_each(?2) j
                 JOIN programmes p
                   ON p.source_id = ?1
                  AND p.channel_id = j.value
                  AND p.start_ts >= (?3 - 86400)
                  AND p.start_ts < ?4
                  AND COALESCE(p.stop_ts, p.start_ts + 1800) > ?3
                 ORDER BY p.channel_id ASC, p.start_ts ASC",
            )
            .map_err(|e| e.to_string())?;

        for (src, ch_list) in by_src {
            let offset_secs = get_source_time_offset(conn, &src) as i64 * 3600;
            let raw_start = window_start_ts - offset_secs;
            let raw_end = window_end_ts - offset_secs;
            let json_ids = serde_json::to_string(&ch_list).map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![src, json_ids, raw_start, raw_end], |r| {
                    let raw_ch: String = r.get(1)?;
                    let s_ts: i64 = r.get(2)?;
                    let e_ts: i64 = r.get(3)?;
                    Ok(WindowProgramme {
                        id: r.get(0)?,
                        source_id: src.clone(),
                        channel_id: format!("{}::{}", src, raw_ch),
                        start_ts: s_ts + offset_secs,
                        stop_ts: e_ts + offset_secs,
                        title: r.get(4)?,
                        desc: r.get(5)?,
                        desc_truncated: r.get::<_, i64>(6).unwrap_or(0) != 0,
                        is_trakt_watchlist: false,
                        fav_key: None,
                    })
                })
                .map_err(|e| e.to_string())?;
            for mut item in rows.flatten() {
                item.fav_key = resolve_fav_key(&item.title);
                items.push(item);
            }
        }
        return Ok(items);
    }

    let offset_secs = get_source_time_offset(conn, source_id) as i64 * 3600;
    let raw_start = window_start_ts - offset_secs;
    let raw_end = window_end_ts - offset_secs;
    let json_ids = serde_json::to_string(channel_ids).map_err(|e| e.to_string())?;

    let mut stmt = conn
        .prepare_cached(
            "SELECT p.id, p.channel_id, p.start_ts, COALESCE(p.stop_ts, p.start_ts + 1800) AS eff_stop, p.title,
                    substr(COALESCE(p.desc, ''), 1, 240) AS short_desc,
                    length(COALESCE(p.desc, '')) > 240 AS truncated
             FROM json_each(?2) j
             JOIN programmes p
               ON p.source_id = ?1
              AND p.channel_id = j.value
              AND p.start_ts >= (?3 - 86400)
              AND p.start_ts < ?4
              AND COALESCE(p.stop_ts, p.start_ts + 1800) > ?3
             ORDER BY p.channel_id ASC, p.start_ts ASC",
        )
        .map_err(|e| e.to_string())?;

    let rows = stmt
        .query_map(params![source_id, json_ids, raw_start, raw_end], |r| {
            let s_ts: i64 = r.get(2)?;
            let e_ts: i64 = r.get(3)?;
            Ok(WindowProgramme {
                id: r.get(0)?,
                source_id: source_id.to_string(),
                channel_id: r.get(1)?,
                start_ts: s_ts + offset_secs,
                stop_ts: e_ts + offset_secs,
                title: r.get(4)?,
                desc: r.get(5)?,
                desc_truncated: r.get::<_, i64>(6).unwrap_or(0) != 0,
                is_trakt_watchlist: false,
                fav_key: None,
            })
        })
        .map_err(|e| e.to_string())?;

    for mut item in rows.flatten() {
        item.fav_key = resolve_fav_key(&item.title);
        items.push(item);
    }
    Ok(items)
}

fn query_programme_desc_inner(
    conn: &Connection,
    id: Option<i64>,
    source_id: &str,
    channel_id: &str,
    start_ts: Option<i64>,
    title: &str,
) -> Result<String, String> {
    if let Some(pid) = id {
        if let Ok(desc) = conn.query_row(
            "SELECT COALESCE(desc, '') FROM programmes WHERE id = ?1 AND title = ?2",
            params![pid, title],
            |r| r.get::<_, String>(0),
        ) {
            return Ok(desc);
        }
    }

    let (real_src, real_ch) = if source_id == "__ALL_FAVORITES__" {
        channel_id.split_once("::").unwrap_or((source_id, channel_id))
    } else {
        (source_id, channel_id)
    };

    let res = conn
        .query_row(
            "SELECT COALESCE(desc, '')
             FROM programmes
             WHERE source_id = ?1 AND channel_id = ?2 AND title = ?3
             ORDER BY ABS(COALESCE(start_ts, 0) - COALESCE(?4, 0)) ASC
             LIMIT 1",
            params![real_src, real_ch, title, start_ts],
            |r| r.get::<_, String>(0),
        )
        .unwrap_or_default();
    Ok(res)
}

#[tauri::command]
async fn get_programme_desc(
    state: tauri::State<'_, AppState>,
    id: Option<i64>,
    source_id: String,
    channel_id: String,
    start_ts: Option<i64>,
    title: String,
) -> Result<String, String> {
    state
        .run_ro(move |conn| {
            query_programme_desc_inner(conn, id, &source_id, &channel_id, start_ts, &title)
        })
        .await
}

#[tauri::command]
async fn get_epg_window(
    state: tauri::State<'_, AppState>,
    source_id: String,
    channel_ids: Vec<String>,
    window_start_ts: i64,
    window_end_ts: i64,
) -> Result<Vec<WindowProgramme>, String> {
    let mut items = state
        .run_ro(move |conn| {
            query_epg_window_inner(conn, &source_id, &channel_ids, window_start_ts, window_end_ts)
        })
        .await?;

    if !items.is_empty() {
        let mut seen = std::collections::HashSet::with_capacity(items.len());
        let mut unique_titles = Vec::with_capacity(items.len());
        for w in &items {
            if seen.insert(w.title.as_str()) {
                unique_titles.push(w.title.clone());
            }
        }
        let matched = trakt::matcher::match_titles_for_state(state.inner(), &unique_titles).await;
        if !matched.is_empty() {
            for w in &mut items {
                w.is_trakt_watchlist = matched.contains(&w.title);
            }
        }
    }
    Ok(items)
}

fn search_epg_grid_inner(
    conn: &Connection,
    source_id: &str,
    query: &str,
    day_start_ts: i64,
    day_end_ts: i64,
    include_desc: bool,
) -> Result<EpgGridSearchResult, String> {
    use std::collections::{HashMap, HashSet};

    if source_id.trim().is_empty() || day_end_ts <= day_start_ts {
        return Ok(EpgGridSearchResult {
            matched_channel_ids: Vec::new(),
            matched_titles: Vec::new(),
            first_hit: None,
        });
    }

    let prepared = crate::search::PreparedQuery::new(query, crate::search::SearchOptions::default());
    if prepared.is_empty || prepared.tokens.is_empty() {
        return Ok(EpgGridSearchResult {
            matched_channel_ids: Vec::new(),
            matched_titles: Vec::new(),
            first_hit: None,
        });
    }

    let mut matched_ch_set: HashSet<String> = HashSet::new();
    let mut matched_channel_ids: Vec<String> = Vec::new();
    let mut matched_title_set: HashSet<String> = HashSet::new();
    let mut matched_titles: Vec<String> = Vec::new();
    let mut first_title_hit: Option<EpgGridFirstHit> = None;
    let mut first_any_hit: Option<EpgGridFirstHit> = None;
    let mut title_cache: HashMap<String, bool> = HashMap::new();

    if source_id == "__ALL_FAVORITES__" {
        let mut fav_stmt = conn
            .prepare(
                "SELECT c.source_id, c.id, COALESCE(s.time_offset, 0)
                 FROM channels c
                 JOIN sources s ON s.id = c.source_id
                 JOIN channel_user_settings cus ON cus.source_id = c.source_id AND cus.channel_id = c.id
                 WHERE cus.is_favorite = 1 AND COALESCE(cus.is_hidden, 0) = 0",
            )
            .map_err(|e| e.to_string())?;
        let mut by_src: HashMap<String, (i64, HashSet<String>)> = HashMap::new();
        for row in fav_stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i32>(2)? as i64 * 3600,
                ))
            })
            .map_err(|e| e.to_string())?
            .flatten()
        {
            by_src
                .entry(row.0)
                .or_insert_with(|| (row.2, HashSet::new()))
                .1
                .insert(row.1);
        }

        let mut scan_stmt = conn
            .prepare_cached(
                "SELECT p.channel_id, p.start_ts, p.title, p.desc
                 FROM programmes p
                 WHERE p.source_id = ?1
                   AND p.start_ts >= (?2 - 86400)
                   AND p.start_ts < ?3
                   AND COALESCE(p.stop_ts, p.start_ts + 1800) > ?2
                 ORDER BY p.start_ts ASC",
            )
            .map_err(|e| e.to_string())?;

        for (src, (offset_secs, allowed_chs)) in by_src {
            let raw_start = day_start_ts - offset_secs;
            let raw_end = day_end_ts - offset_secs;
            let mut rows = scan_stmt
                .query(params![src, raw_start, raw_end])
                .map_err(|e| e.to_string())?;
            while let Some(r) = rows.next().map_err(|e| e.to_string())? {
                let raw_ch: String = r.get(0).map_err(|e| e.to_string())?;
                if !allowed_chs.contains(&raw_ch) {
                    continue;
                }
                let start_ts: i64 = r.get(1).map_err(|e| e.to_string())?;
                let title: String = r.get(2).map_err(|e| e.to_string())?;
                let title_matched = *title_cache
                    .entry(title.clone())
                    .or_insert_with(|| prepared.matches(&title));
                let desc_matched = if !title_matched && include_desc {
                    let desc: String = r.get(3).map_err(|e| e.to_string())?;
                    prepared.matches(&desc)
                } else {
                    false
                };
                if !title_matched && !desc_matched {
                    continue;
                }

                let comp_ch = format!("{}::{}", src, raw_ch);
                let adj_ts = start_ts + offset_secs;
                if matched_ch_set.insert(comp_ch.clone()) {
                    matched_channel_ids.push(comp_ch.clone());
                }
                if matched_title_set.insert(title.clone()) {
                    matched_titles.push(title.clone());
                }
                if title_matched
                    && first_title_hit
                        .as_ref()
                        .is_none_or(|h| adj_ts < h.start_ts)
                {
                    first_title_hit = Some(EpgGridFirstHit {
                        channel_id: comp_ch.clone(),
                        start_ts: adj_ts,
                        title: title.clone(),
                    });
                }
                if first_any_hit
                    .as_ref()
                    .is_none_or(|h| adj_ts < h.start_ts)
                {
                    first_any_hit = Some(EpgGridFirstHit {
                        channel_id: comp_ch,
                        start_ts: adj_ts,
                        title,
                    });
                }
            }
        }

        return Ok(EpgGridSearchResult {
            matched_channel_ids,
            matched_titles,
            first_hit: first_title_hit.or(first_any_hit),
        });
    }

    let mut hidden_stmt = conn
        .prepare("SELECT channel_id FROM channel_user_settings WHERE source_id = ?1 AND is_hidden = 1")
        .map_err(|e| e.to_string())?;
    let hidden_channels: HashSet<String> = hidden_stmt
        .query_map(params![source_id], |r| r.get::<_, String>(0))
        .map_err(|e| e.to_string())?
        .flatten()
        .collect();

    let offset_secs = get_source_time_offset(conn, source_id) as i64 * 3600;
    let raw_start = day_start_ts - offset_secs;
    let raw_end = day_end_ts - offset_secs;

    let mut scan_stmt = conn
        .prepare(
            "SELECT p.channel_id, p.start_ts, p.title, p.desc
             FROM programmes p
             WHERE p.source_id = ?1
               AND p.start_ts >= (?2 - 86400)
               AND p.start_ts < ?3
               AND COALESCE(p.stop_ts, p.start_ts + 1800) > ?2
             ORDER BY p.start_ts ASC",
        )
        .map_err(|e| e.to_string())?;

    let mut rows = scan_stmt
        .query(params![source_id, raw_start, raw_end])
        .map_err(|e| e.to_string())?;
    while let Some(r) = rows.next().map_err(|e| e.to_string())? {
        let ch_id: String = r.get(0).map_err(|e| e.to_string())?;
        if hidden_channels.contains(&ch_id) {
            continue;
        }
        let start_ts: i64 = r.get(1).map_err(|e| e.to_string())?;
        let title: String = r.get(2).map_err(|e| e.to_string())?;
        let title_matched = *title_cache
            .entry(title.clone())
            .or_insert_with(|| prepared.matches(&title));
        let desc_matched = if !title_matched && include_desc {
            let desc: String = r.get(3).map_err(|e| e.to_string())?;
            prepared.matches(&desc)
        } else {
            false
        };
        if !title_matched && !desc_matched {
            continue;
        }

        let adj_ts = start_ts + offset_secs;
        if matched_ch_set.insert(ch_id.clone()) {
            matched_channel_ids.push(ch_id.clone());
        }
        if matched_title_set.insert(title.clone()) {
            matched_titles.push(title.clone());
        }
        if title_matched && first_title_hit.is_none() {
            first_title_hit = Some(EpgGridFirstHit {
                channel_id: ch_id.clone(),
                start_ts: adj_ts,
                title: title.clone(),
            });
        }
        if first_any_hit.is_none() {
            first_any_hit = Some(EpgGridFirstHit {
                channel_id: ch_id,
                start_ts: adj_ts,
                title,
            });
        }
    }

    Ok(EpgGridSearchResult {
        matched_channel_ids,
        matched_titles,
        first_hit: first_title_hit.or(first_any_hit),
    })
}

#[tauri::command]
async fn search_epg_grid(
    state: tauri::State<'_, AppState>,
    source_id: String,
    query: String,
    day_start_ts: i64,
    day_end_ts: i64,
    include_desc: Option<bool>,
) -> Result<EpgGridSearchResult, String> {
    let inc_desc = include_desc.unwrap_or(true);
    state
        .run_ro(move |conn| {
            search_epg_grid_inner(conn, &source_id, &query, day_start_ts, day_end_ts, inc_desc)
        })
        .await
}

#[tauri::command]
async fn get_sources(state: tauri::State<'_, AppState>) -> Result<Vec<Source>, String> {
    state
        .run_ro(|conn| {
            let mut stmt = conn.prepare(
                "SELECT s.id, s.name, s.url, s.last_downloaded, s.country_code, s.time_offset, s.sort_position,
                        COALESCE(ch.cnt, 0) AS ch_count,
                        COALESCE(cus_agg.fav_cnt, 0) AS fav_count,
                        COALESCE(cus_agg.hid_cnt, 0) AS hid_count
                 FROM sources s
                 LEFT JOIN (
                     SELECT source_id, COUNT(*) AS cnt
                     FROM channels
                     GROUP BY source_id
                 ) ch ON ch.source_id = s.id
                 LEFT JOIN (
                     SELECT source_id,
                            SUM(CASE WHEN is_favorite = 1 THEN 1 ELSE 0 END) AS fav_cnt,
                            SUM(CASE WHEN is_hidden = 1 THEN 1 ELSE 0 END) AS hid_cnt
                     FROM channel_user_settings
                     GROUP BY source_id
                 ) cus_agg ON cus_agg.source_id = s.id
                 ORDER BY COALESCE(s.sort_position, s.rowid) ASC"
            ).map_err(|e| e.to_string())?;

            let rows = stmt.query_map([], |row| {
                Ok(Source {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    url: row.get(2)?,
                    last_downloaded: row.get(3)?,
                    country_code: row.get(4)?,
                    time_offset: row.get(5)?,
                    sort_position: row.get(6)?,
                    channel_count: Some(row.get(7)?),
                    favorite_count: Some(row.get(8)?),
                    hidden_count: Some(row.get(9)?),
                })
            }).map_err(|e| e.to_string())?;

            Ok(rows.flatten().collect())
        })
        .await
}

#[tauri::command]
async fn save_source(state: tauri::State<'_, AppState>, source: Source) -> Result<(), String> {
    validate_http_url(&source.url)?;
    let conn = state.db.lock().await;
    conn.execute(
        "INSERT INTO sources (id, name, url, last_downloaded, country_code, time_offset, sort_position) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(id) DO UPDATE SET 
            name = excluded.name, 
            url = excluded.url, 
            last_downloaded = COALESCE(excluded.last_downloaded, sources.last_downloaded),
            country_code = excluded.country_code,
            time_offset = excluded.time_offset,
            sort_position = COALESCE(excluded.sort_position, sources.sort_position),
            etag = CASE WHEN sources.url != excluded.url THEN NULL ELSE sources.etag END,
            last_modified = CASE WHEN sources.url != excluded.url THEN NULL ELSE sources.last_modified END,
            content_sha256 = CASE WHEN sources.url != excluded.url THEN NULL ELSE sources.content_sha256 END",
        params![source.id, source.name, source.url, source.last_downloaded, source.country_code, source.time_offset, source.sort_position],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

fn delete_source_in_conn(conn: &mut Connection, source_id: &str) -> Result<(), String> {
    let tx = conn.transaction().map_err(|e| format!("DB tranzakció hiba: {}", e))?;

    tx.execute("DELETE FROM sources WHERE id = ?1", params![source_id])
        .map_err(|e| format!("Forrás törlési hiba: {}", e))?;
    tx.execute("DELETE FROM channels WHERE source_id = ?1", params![source_id])
        .map_err(|e| format!("Csatornák törlési hiba: {}", e))?;
    tx.execute("DELETE FROM programmes WHERE source_id = ?1", params![source_id])
        .map_err(|e| format!("Műsorok törlési hiba: {}", e))?;
    tx.execute("DELETE FROM channel_orders WHERE source_id = ?1", params![source_id])
        .map_err(|e| format!("Csatornasorrend törlési hiba: {}", e))?;
    tx.execute(
        "DELETE FROM channel_orders WHERE source_id = '__ALL_FAVORITES__' AND substr(channel_id, 1, length(?1) + 2) = (?1 || '::')",
        params![source_id],
    )
    .map_err(|e| format!("Kedvenc csatornasorrend törlési hiba: {}", e))?;
    tx.execute("DELETE FROM channel_sort_presets WHERE source_id = ?1", params![source_id])
        .map_err(|e| format!("Rendezési sablon törlési hiba: {}", e))?;
    tx.execute("DELETE FROM channel_user_settings WHERE source_id = ?1", params![source_id])
        .map_err(|e| format!("Csatorna beállítások törlési hiba: {}", e))?;

    tx.commit().map_err(|e| format!("Törlési mentési hiba: {}", e))?;
    checkpoint_wal_truncate(conn);
    Ok(())
}

#[tauri::command]
async fn delete_source(state: tauri::State<'_, AppState>, source_id: String) -> Result<(), String> {
    let mut conn = state.db.lock().await;
    delete_source_in_conn(&mut conn, &source_id)
}


#[tauri::command]
async fn save_source_order(state: tauri::State<'_, AppState>, order: Vec<String>) -> Result<(), String> {
    let mut conn = state.db.lock().await;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    for (pos, src_id) in order.iter().enumerate() {
        tx.execute(
            "UPDATE sources SET sort_position = ?1 WHERE id = ?2",
            params![pos as i64, src_id],
        )
        .map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
async fn clear_entire_database(state: tauri::State<'_, AppState>) -> Result<(), String> {
    let mut conn = state.db.lock().await;
    {
        let tx = conn.transaction().map_err(|e| format!("DB tranzakció hiba: {}", e))?;

        tx.execute("DELETE FROM channels", [])
            .map_err(|e| format!("Csatornák törlési hiba: {}", e))?;
        tx.execute("DELETE FROM programmes", [])
            .map_err(|e| format!("Műsorok törlési hiba: {}", e))?;
        tx.execute("DELETE FROM tmdb_cache WHERE is_manual = 0", [])
            .map_err(|e| format!("TMDB gyorsítótár törlési hiba: {}", e))?;
        tx.execute("UPDATE sources SET last_downloaded = NULL, etag = NULL, last_modified = NULL, content_sha256 = NULL", [])
            .map_err(|e| format!("Források frissítési hiba: {}", e))?;

        tx.commit().map_err(|e| format!("Törlési mentési hiba: {}", e))?;
    }
    let _ro_pause = RoDbPauseGuard::acquire(state.inner(), &conn);
    checkpoint_wal_truncate(&conn);
    Ok(())
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FavoriteAiring {
    pub channel_id: String,
    pub channel_name: String,
    pub source_id: String,
    pub source_name: String,
    pub country_code: String,
    pub source_sort_pos: i64,
    pub start: String,
    pub stop: String,
    pub start_ts: i64,
    pub stop_ts: i64,
    pub time_offset: i32,
    pub title: String,
    pub desc: String,
    #[serde(default)]
    pub fav_key: String,
    #[serde(default)]
    pub matched_fav_title: String,
}

pub(crate) fn query_favorite_programmes_airings(
    conn: &Connection,
    source_id: Option<&str>,
    include_past: bool,
    now_ts: i64,
) -> Result<Vec<FavoriteAiring>, String> {
    let fav_rows: Vec<(String, Option<String>, Option<String>)> = {
        let mut f_stmt = conn
            .prepare("SELECT title, fav_key, title_norm FROM favorites ORDER BY rowid ASC")
            .map_err(|e| e.to_string())?;
        let mapped = f_stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(|e| e.to_string())?;
        mapped.flatten().collect()
    };

    if fav_rows.is_empty() {
        return Ok(Vec::new());
    }

    let mut fav_keys_map: HashMap<String, String> = HashMap::with_capacity(fav_rows.len());
    let mut norm_set: std::collections::HashSet<String> =
        std::collections::HashSet::with_capacity(fav_rows.len());
    for (title, fk_opt, tn_opt) in fav_rows {
        let (computed_fk, computed_tn) = match (fk_opt, tn_opt) {
            (Some(fk), Some(tn)) if !fk.is_empty() && !tn.is_empty() => (fk, tn),
            _ => {
                let (_, fk, tn) = compute_fav_key(&title);
                (fk, tn)
            }
        };
        let effective_fk = if computed_fk.is_empty() {
            title.trim().to_lowercase()
        } else {
            computed_fk
        };
        fav_keys_map.entry(effective_fk).or_insert(title);
        if !computed_tn.is_empty() {
            norm_set.insert(computed_tn);
        }
    }

    if norm_set.is_empty() {
        return Ok(Vec::new());
    }

    let norm_vec: Vec<String> = norm_set.into_iter().collect();
    let norm_json = serde_json::to_string(&norm_vec).map_err(|e| e.to_string())?;

    let mut where_clauses = vec![
        "COALESCE(cus.is_hidden, 0) = 0".to_string(),
        "p.title_norm IN (SELECT DISTINCT value FROM json_each(?))".to_string(),
    ];
    let mut param_values: Vec<rusqlite::types::Value> =
        vec![rusqlite::types::Value::Text(norm_json)];

    match source_id.map(str::trim).filter(|s| !s.is_empty()) {
        Some("__ALL_FAVORITES__") => {
            where_clauses.push("COALESCE(cus.is_favorite, 0) = 1".to_string());
        }
        Some(sid) if sid != "__ALL_SOURCES__" => {
            where_clauses.push("p.source_id = ?".to_string());
            param_values.push(rusqlite::types::Value::Text(sid.to_string()));
        }
        _ => {}
    }

    if !include_past {
        where_clauses.push(
            "(COALESCE(p.stop_ts, p.start_ts, 0) + COALESCE(s.time_offset, 0) * 3600) >= ?"
                .to_string(),
        );
        param_values.push(rusqlite::types::Value::Integer(now_ts));
    }

    let sql = format!(
        "WITH ranked AS (
            SELECT p.channel_id,
                   COALESCE(NULLIF(cus.custom_name, ''), c.name, p.channel_id) AS channel_name,
                   p.source_id,
                   COALESCE(s.name, p.source_id) AS source_name,
                   COALESCE(s.country_code, 'HU') AS country_code,
                   COALESCE(s.sort_position, s.rowid) AS source_sort_pos,
                   p.start,
                   p.stop,
                   COALESCE(p.start_ts, 0) AS start_ts,
                   COALESCE(p.stop_ts, p.start_ts, 0) AS stop_ts,
                   COALESCE(s.time_offset, 0) AS time_offset,
                   p.title,
                   substr(COALESCE(p.desc, ''), 1, 240) AS desc,
                   ROW_NUMBER() OVER (
                       PARTITION BY p.source_id, p.channel_id, COALESCE(CAST(p.start_ts AS TEXT), p.start), p.title
                       ORDER BY
                           CASE WHEN p.stop_ts IS NOT NULL AND p.start_ts IS NOT NULL AND p.stop_ts > p.start_ts THEN 0 ELSE 1 END,
                           LENGTH(COALESCE(p.desc, '')) DESC,
                           p.id ASC
                   ) AS rn
            FROM programmes p
            JOIN sources s ON s.id = p.source_id
            LEFT JOIN channels c ON c.id = p.channel_id AND c.source_id = p.source_id
            LEFT JOIN channel_user_settings cus ON cus.source_id = p.source_id AND cus.channel_id = p.channel_id
            WHERE {}
        )
        SELECT channel_id, channel_name, source_id, source_name, country_code, source_sort_pos,
               start, stop, start_ts, stop_ts, time_offset, title, desc
        FROM ranked
        WHERE rn = 1
        ORDER BY (start_ts + time_offset * 3600) ASC, title ASC",
        where_clauses.join(" AND ")
    );

    let mut prog_fav_cache: HashMap<String, String> = HashMap::new();
    let mut results: Vec<FavoriteAiring> = Vec::new();
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(param_values), |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, i64>(8)?,
                r.get::<_, i64>(9)?,
                r.get::<_, i32>(10)?,
                r.get::<_, String>(11)?,
                r.get::<_, String>(12)?,
            ))
        })
        .map_err(|e| e.to_string())?;

    for row in rows.flatten() {
        let prog_fk = if let Some(cached) = prog_fav_cache.get(&row.11) {
            cached.clone()
        } else {
            let (_, fk, _) = compute_fav_key(&row.11);
            let effective = if fk.is_empty() {
                row.11.trim().to_lowercase()
            } else {
                fk
            };
            prog_fav_cache.insert(row.11.clone(), effective.clone());
            effective
        };
        let Some(matched_title) = fav_keys_map.get(&prog_fk) else {
            continue;
        };
        results.push(FavoriteAiring {
            channel_id: row.0,
            channel_name: row.1,
            source_id: row.2,
            source_name: row.3,
            country_code: row.4,
            source_sort_pos: row.5,
            start: row.6,
            stop: row.7,
            start_ts: row.8,
            stop_ts: row.9,
            time_offset: row.10,
            title: row.11,
            desc: row.12,
            fav_key: prog_fk,
            matched_fav_title: matched_title.clone(),
        });
        if results.len() >= 2500 {
            break;
        }
    }

    Ok(results)
}

#[tauri::command]
async fn get_favorite_programmes_airings(
    state: tauri::State<'_, AppState>,
    source_id: Option<String>,
    include_past: Option<bool>,
) -> Result<Vec<FavoriteAiring>, String> {
    let inc_past = include_past.unwrap_or(false);
    let now_ts = trakt::now_epoch_secs();
    state
        .run_ro(move |conn| {
            query_favorite_programmes_airings(conn, source_id.as_deref(), inc_past, now_ts)
        })
        .await
}

#[tauri::command]
async fn get_favorites(state: tauri::State<'_, AppState>) -> Result<Vec<FavoriteItem>, String> {
    state
        .run_ro(|conn| {
            let mut stmt = conn
                .prepare("SELECT title, fav_key FROM favorites ORDER BY rowid ASC")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |row| {
                    let title: String = row.get(0)?;
                    let fk_opt: Option<String> = row.get(1)?;
                    let fav_key = fk_opt
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| compute_fav_key(&title).1);
                    Ok(FavoriteItem { title, fav_key })
                })
                .map_err(|e| e.to_string())?;
            Ok(rows.flatten().collect())
        })
        .await
}

#[tauri::command]
async fn toggle_favorite(
    state: tauri::State<'_, AppState>,
    title: String,
) -> Result<ToggleFavoriteResult, String> {
    let (display_title, fk, title_norm) = compute_fav_key(&title);
    let effective_key = if fk.is_empty() {
        display_title.to_lowercase()
    } else {
        fk
    };
    let conn = state.db.lock().await;
    let exists: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM favorites WHERE fav_key = ?1 OR title = ?2)",
            params![effective_key, display_title],
            |row| row.get(0),
        )
        .unwrap_or(false);

    if exists {
        conn.execute(
            "DELETE FROM favorites WHERE fav_key = ?1 OR title = ?2",
            params![effective_key, display_title],
        )
        .map_err(|e| e.to_string())?;
        Ok(ToggleFavoriteResult {
            is_favorite: false,
            title: display_title,
            fav_key: effective_key,
        })
    } else {
        conn.execute(
            "INSERT INTO favorites (title, fav_key, title_norm)
             VALUES (?1, ?2, NULLIF(?3, ''))
             ON CONFLICT(fav_key) DO UPDATE SET title = excluded.title, title_norm = excluded.title_norm",
            params![display_title, effective_key, title_norm],
        )
        .map_err(|e| e.to_string())?;
        Ok(ToggleFavoriteResult {
            is_favorite: true,
            title: display_title,
            fav_key: effective_key,
        })
    }
}

#[tauri::command]
async fn save_channel_order(state: tauri::State<'_, AppState>, source_id: String, order: Vec<String>) -> Result<(), String> {
    let mut seen = std::collections::HashSet::with_capacity(order.len());
    let dedup_order: Vec<String> = order
        .into_iter()
        .filter(|ch_id| seen.insert(ch_id.clone()))
        .collect();
    let mut conn = state.db.lock().await;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    tx.execute("DELETE FROM channel_orders WHERE source_id = ?1", params![source_id])
        .map_err(|e| e.to_string())?;
    {
        let mut stmt = tx
            .prepare_cached("INSERT INTO channel_orders (source_id, channel_id, position) VALUES (?1, ?2, ?3)")
            .map_err(|e| e.to_string())?;
        for (pos, ch_id) in dedup_order.iter().enumerate() {
            stmt.execute(params![source_id, ch_id, pos as i64])
                .map_err(|e| e.to_string())?;
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SortPreset {
    pub id: i64,
    pub name: String,
    pub source_id: String,
    pub channel_order: Vec<String>,
    pub created_at: Option<String>,
}

#[tauri::command]
async fn get_sort_presets(state: tauri::State<'_, AppState>, source_id: String) -> Result<Vec<SortPreset>, String> {
    let conn = state.db.lock().await;
    let mut stmt = conn.prepare(
        "SELECT id, name, source_id, channel_order, created_at FROM channel_sort_presets WHERE source_id = ?1 ORDER BY id ASC"
    ).map_err(|e| e.to_string())?;
    let rows = stmt.query_map(params![source_id], |row| {
        let order_str: String = row.get(3)?;
        let channel_order: Vec<String> = serde_json::from_str(&order_str).unwrap_or_default();
        Ok(SortPreset {
            id: row.get(0)?,
            name: row.get(1)?,
            source_id: row.get(2)?,
            channel_order,
            created_at: row.get(4)?,
        })
    }).map_err(|e| e.to_string())?;
    let mut presets = Vec::new();
    for item in rows.flatten() { presets.push(item); }
    Ok(presets)
}

#[tauri::command]
async fn save_sort_preset(state: tauri::State<'_, AppState>, source_id: String, name: String, order: Vec<String>) -> Result<SortPreset, String> {
    let conn = state.db.lock().await;
    let order_json = serde_json::to_string(&order).map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO channel_sort_presets (name, source_id, channel_order, created_at) VALUES (?1, ?2, ?3, datetime('now', 'localtime'))",
        params![name, source_id, order_json],
    ).map_err(|e| e.to_string())?;
    let id = conn.last_insert_rowid();
    let created_at: Option<String> = conn.query_row("SELECT created_at FROM channel_sort_presets WHERE id = ?1", params![id], |r| r.get(0)).ok();
    Ok(SortPreset {
        id,
        name,
        source_id,
        channel_order: order,
        created_at,
    })
}

#[tauri::command]
async fn rename_sort_preset(state: tauri::State<'_, AppState>, preset_id: i64, new_name: String) -> Result<(), String> {
    let conn = state.db.lock().await;
    conn.execute(
        "UPDATE channel_sort_presets SET name = ?1 WHERE id = ?2",
        params![new_name, preset_id],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
async fn delete_sort_preset(state: tauri::State<'_, AppState>, preset_id: i64) -> Result<(), String> {
    let conn = state.db.lock().await;
    conn.execute("DELETE FROM channel_sort_presets WHERE id = ?1", params![preset_id]).map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
async fn toggle_channel_favorite(state: tauri::State<'_, AppState>, source_id: String, channel_id: String) -> Result<bool, String> {
    let conn = state.db.lock().await;
    let current_fav: bool = conn.query_row(
        "SELECT COALESCE(is_favorite, 0) = 1 FROM channel_user_settings WHERE source_id = ?1 AND channel_id = ?2",
        params![source_id, channel_id],
        |row| row.get(0),
    ).unwrap_or(false);

    let new_fav = !current_fav;
    let val = if new_fav { 1 } else { 0 };
    conn.execute(
        "INSERT INTO channel_user_settings (source_id, channel_id, is_favorite) VALUES (?1, ?2, ?3)
         ON CONFLICT(source_id, channel_id) DO UPDATE SET is_favorite = excluded.is_favorite",
        params![source_id, channel_id, val],
    ).map_err(|e| e.to_string())?;
    Ok(new_fav)
}

#[tauri::command]
async fn toggle_channel_hidden(state: tauri::State<'_, AppState>, source_id: String, channel_id: String) -> Result<bool, String> {
    let conn = state.db.lock().await;
    let current_hidden: bool = conn.query_row(
        "SELECT COALESCE(is_hidden, 0) = 1 FROM channel_user_settings WHERE source_id = ?1 AND channel_id = ?2",
        params![source_id, channel_id],
        |row| row.get(0),
    ).unwrap_or(false);

    let new_hidden = !current_hidden;
    let val = if new_hidden { 1 } else { 0 };
    conn.execute(
        "INSERT INTO channel_user_settings (source_id, channel_id, is_hidden) VALUES (?1, ?2, ?3)
         ON CONFLICT(source_id, channel_id) DO UPDATE SET is_hidden = excluded.is_hidden",
        params![source_id, channel_id, val],
    ).map_err(|e| e.to_string())?;
    Ok(new_hidden)
}

/// Converts GitHub web `blob`/`raw` URLs (e.g.
/// `https://github.com/tv-logo/tv-logos/blob/main/countries/hungary/mozi-plus-hu.png?raw=true`)
/// and legacy `raw.github.com` / `refs/heads/` variants into canonical
/// `https://raw.githubusercontent.com/<owner>/<repo>/<ref>/<path>` URLs.
pub(crate) fn normalize_logo_url(url: &str) -> String {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let Ok(parsed) = reqwest::Url::parse(trimmed) else {
        return trimmed.to_string();
    };
    let scheme = parsed.scheme();
    if scheme != "http" && scheme != "https" {
        return trimmed.to_string();
    }
    let Some(host) = parsed.host_str() else {
        return trimmed.to_string();
    };
    let host_lower = host.to_ascii_lowercase();
    let path = parsed.path().trim_start_matches('/');
    fn strip_refs_heads(rest: &str) -> &str {
        rest.strip_prefix("refs/heads/").unwrap_or(rest)
    }

    if matches!(host_lower.as_str(), "github.com" | "www.github.com") {
        let parts: Vec<&str> = path.splitn(4, '/').collect();
        if parts.len() == 4
            && !parts[0].is_empty()
            && !parts[1].is_empty()
            && matches!(parts[2], "blob" | "raw")
            && !parts[3].is_empty()
        {
            let rest = strip_refs_heads(parts[3]);
            return format!(
                "https://raw.githubusercontent.com/{}/{}/{}",
                parts[0], parts[1], rest
            );
        }
    } else if host_lower == "raw.github.com" {
        let parts: Vec<&str> = path.splitn(3, '/').collect();
        if parts.len() == 3
            && !parts[0].is_empty()
            && !parts[1].is_empty()
            && !parts[2].is_empty()
        {
            let rest = strip_refs_heads(parts[2]);
            return format!(
                "https://raw.githubusercontent.com/{}/{}/{}",
                parts[0], parts[1], rest
            );
        }
    } else if host_lower == "raw.githubusercontent.com" {
        let parts: Vec<&str> = path.splitn(3, '/').collect();
        if parts.len() == 3
            && !parts[0].is_empty()
            && !parts[1].is_empty()
            && !parts[2].is_empty()
        {
            let has_refs_heads = parts[2].starts_with("refs/heads/");
            let has_raw_query = parsed.query().is_some_and(|q| {
                let ql = q.to_ascii_lowercase();
                ql == "raw=true" || ql == "raw=1"
            });
            if scheme == "http" || has_refs_heads || has_raw_query || parsed.fragment().is_some() {
                let rest = strip_refs_heads(parts[2]);
                return format!(
                    "https://raw.githubusercontent.com/{}/{}/{}",
                    parts[0], parts[1], rest
                );
            }
        }
    }

    trimmed.to_string()
}

#[tauri::command]
async fn set_channel_logo(
    state: tauri::State<'_, AppState>,
    source_id: String,
    channel_id: String,
    logo_url: String,
) -> Result<String, String> {
    let conn = state.db.lock().await;
    let clean_url = normalize_logo_url(&logo_url);
    let custom_icon = if clean_url.is_empty() {
        None
    } else {
        Some(clean_url.clone())
    };
    conn.execute(
        "INSERT INTO channel_user_settings (source_id, channel_id, custom_icon) VALUES (?1, ?2, ?3)
         ON CONFLICT(source_id, channel_id) DO UPDATE SET custom_icon = excluded.custom_icon",
        params![source_id, channel_id, custom_icon],
    )
    .map_err(|e| e.to_string())?;
    if !clean_url.is_empty() && is_images_db_attached(&conn) {
        clear_negative_logo_cache_entry(&conn, &clean_url);
    }
    Ok(clean_url)
}

#[tauri::command]
async fn rename_channel(state: tauri::State<'_, AppState>, source_id: String, channel_id: String, name: String) -> Result<(), String> {
    let conn = state.db.lock().await;
    let clean_name = name.trim();
    let custom_name = if clean_name.is_empty() { None } else { Some(clean_name.to_string()) };
    conn.execute(
        "INSERT INTO channel_user_settings (source_id, channel_id, custom_name) VALUES (?1, ?2, ?3)
         ON CONFLICT(source_id, channel_id) DO UPDATE SET custom_name = excluded.custom_name",
        params![source_id, channel_id, custom_name],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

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
async fn get_cached_logo(state: tauri::State<'_, AppState>, url: String) -> Result<Option<String>, String> {
    let clean_url = normalize_logo_url(&url);
    if clean_url.is_empty() {
        return Ok(None);
    }
    state
        .run_ro(move |conn| Ok(read_cached_image_url(conn, &clean_url)))
        .await
}

const MAX_CACHED_IMAGE_BYTES: usize = 15 * 1024 * 1024;

fn looks_like_svg(bytes: &[u8]) -> bool {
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

fn looks_like_html(bytes: &[u8]) -> bool {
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

const FAILED_LOGO_PERMANENT_TTL_SECS: i64 = 14 * 86_400;
const FAILED_LOGO_TRANSIENT_TTL_SECS: i64 = 5 * 60;

/// Wikimedia requires a descriptive app User-Agent (without browser `Mozilla/5.0` spoofing)
/// to avoid aggressive HTTP 429 rate-limiting on `upload.wikimedia.org` and `commons.wikimedia.org`.
const WIKIMEDIA_USER_AGENT: &str = concat!(
    "EPGViewer/",
    env!("CARGO_PKG_VERSION"),
    " (https://github.com/norti/epg-viewer)"
);
const WIKIMEDIA_IMAGE_MIN_INTERVAL: std::time::Duration = std::time::Duration::from_millis(1200);
const WIKIMEDIA_API_MIN_INTERVAL: std::time::Duration = std::time::Duration::from_millis(500);
const ADAPTIVE_RATE_LIMIT_INTERVAL: std::time::Duration = std::time::Duration::from_millis(1200);
const ADAPTIVE_RATE_LIMIT_STEP: std::time::Duration = std::time::Duration::from_millis(400);
const MAX_ADAPTIVE_INTERVAL: std::time::Duration = std::time::Duration::from_millis(3000);
const MAX_LOGO_RETRY_AFTER_SECS: u64 = 15;
const LOGO_MAX_ATTEMPTS: usize = 4;

fn is_wikimedia_host(host: &str) -> bool {
    let h = host.trim().to_ascii_lowercase();
    h == "wikimedia.org"
        || h.ends_with(".wikimedia.org")
        || h == "wikipedia.org"
        || h.ends_with(".wikipedia.org")
}

fn logo_host_key(url: &str) -> (String, bool) {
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

fn compute_rate_limit_wait(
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

struct HostPaceState {
    next_allowed_at: std::time::Instant,
    min_interval: std::time::Duration,
    base_interval: std::time::Duration,
    consecutive_ok: u32,
}

struct LogoHostPacer {
    hosts: std::sync::Mutex<HashMap<String, std::sync::Arc<tokio::sync::Mutex<HostPaceState>>>>,
}

impl LogoHostPacer {
    fn new() -> Self {
        Self {
            hosts: std::sync::Mutex::new(HashMap::new()),
        }
    }

    fn host_state(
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

    async fn wait_turn(&self, host_key: &str, base_interval: std::time::Duration) {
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

    async fn record_rate_limit(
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

    async fn record_success(&self, host_key: &str, base_interval: std::time::Duration) {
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

static LOGO_HOST_PACER: std::sync::LazyLock<LogoHostPacer> =
    std::sync::LazyLock::new(LogoHostPacer::new);

fn read_negative_logo_cache(conn: &Connection, url: &str) -> Option<String> {
    let now_ts = trakt::now_epoch_secs();
    conn.query_row(
        "SELECT error FROM images_db.failed_logo_cache WHERE url = ?1 AND expires_at > ?2",
        params![url, now_ts],
        |r| r.get::<_, String>(0),
    )
    .ok()
}

fn write_negative_logo_cache(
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

fn clear_negative_logo_cache_entry(conn: &Connection, url: &str) {
    let _ = conn.execute(
        "DELETE FROM images_db.failed_logo_cache WHERE url = ?1",
        params![url],
    );
}

pub(crate) async fn cache_logo_inner(state: &AppState, url: String) -> Result<String, String> {
    cache_logo_with_type_inner(state, url, None, false).await
}

fn is_blocked_image_url_strict(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return true;
    };
    let Some(host) = parsed.host_str() else {
        return true;
    };
    let lower = host.trim_matches(['[', ']']).to_ascii_lowercase();
    if lower == "localhost" || lower.ends_with(".localhost") {
        return true;
    }
    if let Ok(ip) = lower.parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(v4) => {
                v4.is_loopback() || v4.is_link_local() || v4.is_unspecified()
            }
            std::net::IpAddr::V6(v6) => {
                v6.is_loopback()
                    || v6.is_unspecified()
                    || (v6.segments()[0] & 0xffc0) == 0xfe80
            }
        };
    }
    false
}

fn is_blocked_image_url(url: &str) -> bool {
    #[cfg(test)]
    {
        if let Ok(parsed) = reqwest::Url::parse(url) {
            if parsed.host_str() == Some("127.0.0.1") {
                return false;
            }
        }
    }
    is_blocked_image_url_strict(url)
}

fn is_tmdb_image_host(url: &str) -> bool {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.eq_ignore_ascii_case("image.tmdb.org")))
        .unwrap_or(false)
}

async fn cache_logo_with_type_inner(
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

            let mut req = state.http.get(&clean_url);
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
struct DuplicateLogoGroup {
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
struct DuplicateReport {
    pub total_unique_images: usize,
    pub total_urls: usize,
    pub duplicate_groups: Vec<DuplicateLogoGroup>,
    pub redundant_count: usize,
    pub potential_saved_bytes: i64,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
struct DeduplicationResult {
    pub cleaned_groups: usize,
    pub removed_urls: usize,
    pub removed_images: usize,
    pub freed_bytes: i64,
}

fn load_active_protected_image_urls(conn: &Connection) -> std::collections::HashSet<String> {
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

fn find_duplicate_logos_inner(conn: &Connection) -> Result<DuplicateReport, String> {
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

fn deduplicate_logos_inner(conn: &Connection) -> Result<DeduplicationResult, String> {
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

    let _ = conn.execute("VACUUM images_db", []);

    Ok(DeduplicationResult {
        cleaned_groups,
        removed_urls,
        removed_images,
        freed_bytes: freed_url_bytes + freed_image_bytes,
    })
}

#[tauri::command]
async fn find_duplicate_logos(state: tauri::State<'_, AppState>) -> Result<DuplicateReport, String> {
    let conn = state.db.lock().await;
    find_duplicate_logos_inner(&conn)
}

#[tauri::command]
async fn deduplicate_logos(state: tauri::State<'_, AppState>) -> Result<DeduplicationResult, String> {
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

fn get_image_cache_stats_from_conn(conn: &Connection) -> CacheStats {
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
async fn get_image_cache_stats(state: tauri::State<'_, AppState>) -> Result<CacheStats, String> {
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
    checkpoint_wal_truncate(conn);
    conn.execute("VACUUM images_db", [])
        .map_err(|e| format!("images.db VACUUM hiba: {}", e))?;
    checkpoint_wal_truncate(conn);
    Ok(())
}

#[tauri::command]
async fn clear_logo_cache(state: tauri::State<'_, AppState>) -> Result<usize, String> {
    let conn = state.db.lock().await;
    let _ro_pause = RoDbPauseGuard::acquire(state.inner(), &conn);
    clear_logo_cache_in_conn(&conn)
}

#[tauri::command]
async fn clear_poster_cache(state: tauri::State<'_, AppState>) -> Result<usize, String> {
    let conn = state.db.lock().await;
    let _ro_pause = RoDbPauseGuard::acquire(state.inner(), &conn);
    clear_poster_cache_in_conn(&conn)
}

#[tauri::command]
async fn clear_all_image_cache(state: tauri::State<'_, AppState>) -> Result<(), String> {
    let conn = state.db.lock().await;
    let _ro_pause = RoDbPauseGuard::acquire(state.inner(), &conn);
    clear_all_image_cache_in_conn(&conn)
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseStats {
    pub epg_db_bytes: u64,
    pub images_db_bytes: u64,
    pub total_db_bytes: u64,
    pub freelist_bytes: u64,
    pub expired_http_cache_rows: usize,
    pub expired_tmdb_negative_rows: usize,
    pub orphaned_image_rows: usize,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct MaintenanceResult {
    pub pruned_http_cache: usize,
    pub pruned_tmdb_negatives: usize,
    pub pruned_orphan_images: usize,
    pub converted_blob_images: usize,
    pub before_bytes: u64,
    pub after_bytes: u64,
    pub freed_bytes: u64,
}

fn is_images_db_attached(conn: &Connection) -> bool {
    let Ok(mut stmt) = conn.prepare("PRAGMA database_list") else {
        return false;
    };
    let Ok(mut rows) = stmt.query([]) else {
        return false;
    };
    while let Ok(Some(row)) = rows.next() {
        if row.get::<_, String>(1).ok().as_deref() == Some("images_db") {
            return true;
        }
    }
    false
}

fn checkpoint_wal_truncate(conn: &Connection) {
    let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    if is_images_db_attached(conn) {
        let _ = conn.execute_batch("PRAGMA images_db.wal_checkpoint(TRUNCATE);");
    }
}

fn checkpoint_wal_passive(conn: &Connection) {
    let _ = conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE);");
    if is_images_db_attached(conn) {
        let _ = conn.execute_batch("PRAGMA images_db.wal_checkpoint(PASSIVE);");
    }
}

fn sqlite_db_bytes(conn: &Connection, schema: &str, file_path: Option<&std::path::Path>) -> u64 {
    if let Some(p) = file_path {
        if let Ok(meta) = fs::metadata(p) {
            let mut total = meta.len();
            let mut wal_name = p.as_os_str().to_os_string();
            wal_name.push("-wal");
            if let Ok(wal_meta) = fs::metadata(std::path::PathBuf::from(wal_name)) {
                total = total.saturating_add(wal_meta.len());
            }
            return total;
        }
    }
    let page_count: u64 = conn
        .query_row(&format!("PRAGMA {}.page_count", schema), [], |r| r.get(0))
        .unwrap_or(0);
    let page_size: u64 = conn
        .query_row(&format!("PRAGMA {}.page_size", schema), [], |r| r.get(0))
        .unwrap_or(0);
    page_count.saturating_mul(page_size)
}

fn sqlite_freelist_bytes(conn: &Connection, schema: &str) -> u64 {
    let freelist: u64 = conn
        .query_row(&format!("PRAGMA {}.freelist_count", schema), [], |r| r.get(0))
        .unwrap_or(0);
    let page_size: u64 = conn
        .query_row(&format!("PRAGMA {}.page_size", schema), [], |r| r.get(0))
        .unwrap_or(0);
    freelist.saturating_mul(page_size)
}

pub(crate) fn get_database_stats_inner(
    conn: &Connection,
    epg_path: Option<&std::path::Path>,
    images_path: Option<&std::path::Path>,
) -> DatabaseStats {
    let has_images = is_images_db_attached(conn);
    let epg_db_bytes = sqlite_db_bytes(conn, "main", epg_path);
    let images_db_bytes = if has_images {
        sqlite_db_bytes(conn, "images_db", images_path)
    } else {
        0
    };
    let freelist_bytes = sqlite_freelist_bytes(conn, "main")
        .saturating_add(if has_images {
            sqlite_freelist_bytes(conn, "images_db")
        } else {
            0
        });

    let expired_http_cache_rows: usize = conn
        .query_row(
            "SELECT COUNT(*) FROM trakt_http_cache
             WHERE CAST(strftime('%s', fetched_at) AS INTEGER) + ttl_seconds + ?1
                   < CAST(strftime('%s', 'now') AS INTEGER)",
            params![trakt::client::HTTP_CACHE_PRUNE_GRACE_SECS],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0)
        .max(0) as usize;

    let expired_tmdb_negative_rows: usize = conn
        .query_row(
            "SELECT COUNT(*) FROM tmdb_cache
             WHERE media_type = 'none' AND is_manual = 0
               AND updated_at < datetime('now', 'localtime', ?1)",
            params![format!("-{} days", TMDB_NEGATIVE_TTL_DAYS)],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0)
        .max(0) as usize;

    let orphaned_image_rows: usize = if has_images {
        conn.query_row(
            "SELECT COUNT(*) FROM images_db.images
             WHERE id NOT IN (SELECT DISTINCT image_id FROM images_db.image_urls)",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0)
        .max(0) as usize
    } else {
        0
    };

    DatabaseStats {
        epg_db_bytes,
        images_db_bytes,
        total_db_bytes: epg_db_bytes.saturating_add(images_db_bytes),
        freelist_bytes,
        expired_http_cache_rows,
        expired_tmdb_negative_rows,
        orphaned_image_rows,
    }
}

fn available_disk_bytes(path: &std::path::Path) -> Option<u64> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let dir = if path.is_file() { path.parent()? } else { path };
        let mut wide: Vec<u16> = dir.as_os_str().encode_wide().collect();
        wide.push(0);
        let mut free_bytes: u64 = 0;
        let ok = unsafe {
            windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
                wide.as_ptr(),
                &mut free_bytes,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if ok != 0 {
            Some(free_bytes)
        } else {
            None
        }
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        None
    }
}

pub(crate) fn maintain_database_inner(
    conn: &Connection,
    epg_path: Option<&std::path::Path>,
    images_path: Option<&std::path::Path>,
) -> Result<MaintenanceResult, String> {
    let has_images = is_images_db_attached(conn);
    let epg_bytes = sqlite_db_bytes(conn, "main", epg_path);
    let img_bytes = if has_images {
        sqlite_db_bytes(conn, "images_db", images_path)
    } else {
        0
    };
    let before_bytes = epg_bytes.saturating_add(img_bytes);

    if let Some(target_path) = epg_path.or(images_path) {
        if let Some(avail) = available_disk_bytes(target_path) {
            let max_db_needed = epg_bytes.max(img_bytes);
            let required = max_db_needed.saturating_add(max_db_needed / 10);
            if required > 0 && avail < required {
                return Err(format!(
                    "Nincs elég szabad tárhely az adatbázis tömörítéséhez (szükséges ~{} MB, elérhető {} MB).",
                    required.div_ceil(1024 * 1024),
                    avail / (1024 * 1024)
                ));
            }
        }
    }

    let pruned_http_cache =
        trakt::client::prune_http_cache(conn) + google::prune_http_cache(conn);
    let pruned_tmdb_negatives = conn
        .execute(
            "DELETE FROM tmdb_cache
             WHERE media_type = 'none' AND is_manual = 0
               AND updated_at < datetime('now', 'localtime', ?1)",
            params![format!("-{} days", TMDB_NEGATIVE_TTL_DAYS)],
        )
        .unwrap_or(0);

    let pruned_orphan_images = if has_images {
        let _ = conn.execute(
            "DELETE FROM images_db.failed_logo_cache WHERE expires_at <= ?1",
            params![trakt::now_epoch_secs()],
        );
        conn.execute(
            "DELETE FROM images_db.images
             WHERE id NOT IN (SELECT DISTINCT image_id FROM images_db.image_urls)",
            [],
        )
        .unwrap_or(0)
    } else {
        0
    };

    let converted_blob_images = if has_images {
        convert_legacy_text_images_to_blobs(conn)
    } else {
        0
    };

    checkpoint_wal_truncate(conn);
    conn.execute("VACUUM", [])
        .map_err(|e| format!("epg.db VACUUM hiba: {}", e))?;
    if has_images {
        conn.execute("VACUUM images_db", [])
            .map_err(|e| format!("images.db VACUUM hiba: {}", e))?;
    }
    checkpoint_wal_truncate(conn);
    let _ = conn.execute("PRAGMA optimize", []);

    let after_bytes = sqlite_db_bytes(conn, "main", epg_path).saturating_add(if has_images {
        sqlite_db_bytes(conn, "images_db", images_path)
    } else {
        0
    });

    Ok(MaintenanceResult {
        pruned_http_cache,
        pruned_tmdb_negatives,
        pruned_orphan_images,
        converted_blob_images,
        before_bytes,
        after_bytes,
        freed_bytes: before_bytes.saturating_sub(after_bytes),
    })
}

#[tauri::command]
async fn get_database_stats(state: tauri::State<'_, AppState>) -> Result<DatabaseStats, String> {
    let epg_path = state.data_dir.join("epg.db");
    let images_path = state.data_dir.join("images.db");
    state
        .run_ro(move |conn| {
            Ok(get_database_stats_inner(
                conn,
                Some(epg_path.as_path()),
                Some(images_path.as_path()),
            ))
        })
        .await
}

#[tauri::command]
async fn maintain_database(state: tauri::State<'_, AppState>) -> Result<MaintenanceResult, String> {
    let _sync_guard = state
        .trakt
        .sync_lock
        .try_lock()
        .map_err(|_| "TRAKT_SYNC_ACTIVE: Trakt szinkronizálás közben az adatbázis karbantartás nem futtatható.".to_string())?;
    let epg_path = state.data_dir.join("epg.db");
    let images_path = state.data_dir.join("images.db");
    let conn = state.db.lock().await;
    let _ro_pause = RoDbPauseGuard::acquire(state.inner(), &conn);
    run_blocking_in_place(|| {
        maintain_database_inner(&conn, Some(epg_path.as_path()), Some(images_path.as_path()))
    })
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
struct LogoSearchResult {
    url: String,
    thumb_url: String,
    source_name: String,
    format: String,
    title: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
struct MatchedChannelItem {
    source_id: String,
    channel_id: String,
    channel_name: String,
    logo_url: String,
    cached_data: Option<String>,
    source_name: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
struct ChannelLogoStats {
    total_channels: usize,
    with_logo_count: usize,
    missing_logo_count: usize,
    uncached_logo_count: usize,
    retryable_uncached_count: usize,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
struct UncachedLogoChannel {
    id: String,
    source_id: String,
    name: String,
    logo_url: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FailedLogoChannelRef {
    pub id: String,
    pub source_id: String,
    pub name: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FailedLogoUrlGroup {
    pub url: String,
    pub reason: String,
    pub status_code: Option<i64>,
    pub channels: Vec<FailedLogoChannelRef>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
struct MissingChannelInfo {
    id: String,
    source_id: String,
    name: String,
    custom_name: Option<String>,
    country_code: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct IptvOrgLogoItem {
    channel: String,
    url: String,
    #[serde(default)]
    format: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TvLogoTreeItem {
    path: String,
}

#[derive(Debug, Deserialize)]
struct TvLogoGitTreeResponse {
    tree: Option<Vec<TvLogoTreeItem>>,
    #[serde(default)]
    truncated: bool,
}

struct TvLogoEntry {
    path: String,
    country_dir: String,
    fname_lower: String,
    name_no_ext: String,
    base_name_lower: String,
    is_int: bool,
}

struct TvLogoIndex {
    entries: Vec<TvLogoEntry>,
    by_country_exact: HashMap<(String, String), usize>,
    by_global_base: HashMap<String, usize>,
    by_country: HashMap<String, Vec<usize>>,
}

impl TvLogoIndex {
    fn from_paths(paths: Vec<String>) -> Self {
        let mut entries = Vec::with_capacity(paths.len());
        let mut by_country_exact = HashMap::with_capacity(paths.len());
        let mut by_global_base = HashMap::with_capacity(paths.len());
        let mut by_country: HashMap<String, Vec<usize>> = HashMap::new();

        for path in paths {
            let Some(after_countries) = path.strip_prefix("countries/") else {
                continue;
            };
            let Some((country_dir_str, rel)) = after_countries.split_once('/') else {
                continue;
            };
            let country_dir = country_dir_str.to_ascii_lowercase();
            let fname = rel.rsplit('/').next().unwrap_or(rel);
            let fname_lower = fname.to_ascii_lowercase();
            let name_no_ext = fname.trim_end_matches(".png").to_string();
            let base_name_lower = name_no_ext
                .rsplit_once('-')
                .map(|(b, _)| b)
                .unwrap_or(&name_no_ext)
                .to_ascii_lowercase();
            let is_int = country_dir == "international";

            let idx = entries.len();
            by_country_exact
                .entry((country_dir.clone(), fname_lower.clone()))
                .or_insert(idx);
            by_global_base
                .entry(base_name_lower.clone())
                .or_insert(idx);
            by_country
                .entry(country_dir.clone())
                .or_default()
                .push(idx);

            entries.push(TvLogoEntry {
                path,
                country_dir,
                fname_lower,
                name_no_ext,
                base_name_lower,
                is_int,
            });
        }

        Self {
            entries,
            by_country_exact,
            by_global_base,
            by_country,
        }
    }

    fn entry_url(&self, idx: usize) -> String {
        format!(
            "https://raw.githubusercontent.com/tv-logo/tv-logos/main/{}",
            self.entries[idx].path
        )
    }

    fn is_excluded(&self, idx: usize, excluded: &std::collections::HashSet<String>) -> bool {
        !excluded.is_empty() && excluded.contains(&self.entry_url(idx))
    }

    fn make_result(&self, idx: usize, source_name: &str) -> LogoSearchResult {
        let e = &self.entries[idx];
        let url = self.entry_url(idx);
        LogoSearchResult {
            url: url.clone(),
            thumb_url: url,
            source_name: source_name.to_string(),
            format: "PNG".to_string(),
            title: e.name_no_ext.clone(),
        }
    }

    fn match_exact_in_country(
        &self,
        country_dir: &str,
        country_code: &str,
        slug: &str,
        source_name: &str,
        excluded: &std::collections::HashSet<String>,
    ) -> Option<LogoSearchResult> {
        let slug_lower = slug.to_ascii_lowercase();
        let dir_lower = country_dir.to_ascii_lowercase();
        let target_exact = format!("{}-{}.png", slug_lower, country_code.to_ascii_lowercase());
        let target_simple = format!("{}.png", slug_lower);

        if !country_code.is_empty() {
            if let Some(&idx) = self.by_country_exact.get(&(dir_lower.clone(), target_exact.clone())) {
                if !self.is_excluded(idx, excluded) {
                    return Some(self.make_result(idx, source_name));
                }
            }
            if !excluded.is_empty() {
                if let Some(indices) = self.by_country.get(&dir_lower) {
                    for &idx in indices {
                        if self.entries[idx].fname_lower == target_exact && !self.is_excluded(idx, excluded) {
                            return Some(self.make_result(idx, source_name));
                        }
                    }
                }
            }
        }

        if let Some(&idx) = self.by_country_exact.get(&(dir_lower.clone(), target_simple.clone())) {
            if !self.is_excluded(idx, excluded) {
                return Some(self.make_result(idx, source_name));
            }
        }
        if !excluded.is_empty() {
            if let Some(indices) = self.by_country.get(&dir_lower) {
                for &idx in indices {
                    if self.entries[idx].fname_lower == target_simple && !self.is_excluded(idx, excluded) {
                        return Some(self.make_result(idx, source_name));
                    }
                }
            }
        }
        None
    }

    fn match_exact_int(
        &self,
        slug: &str,
        excluded: &std::collections::HashSet<String>,
    ) -> Option<LogoSearchResult> {
        self.match_exact_in_country("international", "int", slug, "tv-logo (int)", excluded)
    }

    fn match_fuzzy_in_country(
        &self,
        country_dir: &str,
        slug: &str,
        source_name: &str,
        threshold: f64,
        excluded: &std::collections::HashSet<String>,
    ) -> Option<LogoSearchResult> {
        let slug_lower = slug.to_ascii_lowercase();
        let dir_lower = country_dir.to_ascii_lowercase();
        let indices = self.by_country.get(&dir_lower)?;
        let mut best: Option<(f64, usize)> = None;
        for &idx in indices {
            if self.is_excluded(idx, excluded) {
                continue;
            }
            let score = strsim::jaro_winkler(&slug_lower, &self.entries[idx].base_name_lower);
            if score >= threshold && best.is_none_or(|(b, _)| score > b) {
                best = Some((score, idx));
            }
        }
        best.map(|(_, idx)| self.make_result(idx, source_name))
    }

    fn match_global_exact(
        &self,
        slug: &str,
        excluded: &std::collections::HashSet<String>,
    ) -> Option<LogoSearchResult> {
        let slug_lower = slug.to_ascii_lowercase();
        if let Some(&idx) = self.by_global_base.get(&slug_lower) {
            if !self.is_excluded(idx, excluded) {
                let src = if self.entries[idx].is_int {
                    "tv-logo (int)"
                } else {
                    "tv-logo (global)"
                };
                return Some(self.make_result(idx, src));
            }
        }
        if !excluded.is_empty() {
            for (idx, e) in self.entries.iter().enumerate() {
                if e.base_name_lower == slug_lower && !self.is_excluded(idx, excluded) {
                    let src = if e.is_int {
                        "tv-logo (int)"
                    } else {
                        "tv-logo (global)"
                    };
                    return Some(self.make_result(idx, src));
                }
            }
        }
        None
    }

    fn match_global_fuzzy(
        &self,
        slug: &str,
        excluded: &std::collections::HashSet<String>,
    ) -> Option<LogoSearchResult> {
        let slug_lower = slug.to_ascii_lowercase();
        let slug_len = slug_lower.chars().count();
        if slug_len == 0 {
            return None;
        }
        let mut best_global: Option<(f64, usize)> = None;
        for (idx, e) in self.entries.iter().enumerate() {
            if self.is_excluded(idx, excluded) {
                continue;
            }
            let cand_len = e.base_name_lower.chars().count();
            let max_len = slug_len.max(cand_len);
            let min_len = slug_len.min(cand_len);
            if max_len > 0 && min_len * 100 < max_len * 65 {
                continue;
            }
            let score = strsim::jaro_winkler(&slug_lower, &e.base_name_lower);
            if score >= 0.88 && best_global.is_none_or(|(best, _)| score > best) {
                best_global = Some((score, idx));
            }
        }
        best_global.map(|(_, idx)| {
            let src = if self.entries[idx].is_int {
                "tv-logo (int)"
            } else {
                "tv-logo (global)"
            };
            self.make_result(idx, src)
        })
    }

    #[cfg(test)]
    fn match_logo(
        &self,
        country_dir: Option<&str>,
        country_code: &str,
        slug: &str,
    ) -> Option<LogoSearchResult> {
        let empty = std::collections::HashSet::new();
        if let Some(dir) = country_dir {
            let lbl = if dir.eq_ignore_ascii_case("international") {
                "tv-logo (int)"
            } else {
                "tv-logo"
            };
            if let Some(res) = self.match_exact_in_country(dir, country_code, slug, lbl, &empty) {
                return Some(res);
            }
        }
        if let Some(res) = self.match_exact_int(slug, &empty) {
            return Some(res);
        }
        if let Some(res) = self.match_global_exact(slug, &empty) {
            return Some(res);
        }
        if let Some(dir) = country_dir {
            let lbl = if dir.eq_ignore_ascii_case("international") {
                "tv-logo (int)"
            } else {
                "tv-logo"
            };
            if let Some(res) = self.match_fuzzy_in_country(dir, slug, lbl, 0.85, &empty) {
                return Some(res);
            }
        }
        self.match_global_fuzzy(slug, &empty)
    }

    /// Searches `tv-logo` and partitions results into strict priority buckets:
    /// `(local, international, secondary_locales, global)`.
    fn search_logos_tiered(
        &self,
        country_dir: Option<&str>,
        country_code: &str,
        secondary_locales: &[(&str, &str)],
        slug: &str,
        clean_name: &str,
        seen_urls: &mut std::collections::HashSet<String>,
    ) -> (
        Vec<LogoSearchResult>,
        Vec<LogoSearchResult>,
        Vec<LogoSearchResult>,
        Vec<LogoSearchResult>,
    ) {
        let mut local = Vec::new();
        let mut int_res = Vec::new();
        let mut secondary = Vec::new();
        let mut global = Vec::new();

        let slug_lower = slug.to_ascii_lowercase();
        let clean_lower = clean_name.to_lowercase();
        let empty_excl = std::collections::HashSet::new();

        let matches_entry = |e: &TvLogoEntry| -> bool {
            (slug_lower.len() >= 3 && e.fname_lower.contains(&slug_lower))
                || (!clean_lower.is_empty() && e.fname_lower.contains(&clean_lower))
                || strsim::jaro_winkler(&slug_lower, &e.base_name_lower) >= 0.82
        };

        let target_dir_lower = country_dir.map(|d| d.to_ascii_lowercase());
        let target_is_int = target_dir_lower.as_deref() == Some("international");

        // 1. Target country (unless target IS international, which goes into bucket 2)
        if let Some(ref dir) = target_dir_lower {
            if !target_is_int {
                if let Some(exact) = self.match_exact_in_country(dir, country_code, slug, "tv-logo", &empty_excl) {
                    if seen_urls.insert(exact.url.clone()) {
                        local.push(exact);
                    }
                }
                if let Some(indices) = self.by_country.get(dir) {
                    for &idx in indices {
                        if matches_entry(&self.entries[idx]) {
                            let r = self.make_result(idx, "tv-logo");
                            if seen_urls.insert(r.url.clone()) {
                                local.push(r);
                            }
                        }
                    }
                }
            }
        }

        // 2. International
        if let Some(exact) = self.match_exact_int(slug, &empty_excl) {
            if seen_urls.insert(exact.url.clone()) {
                int_res.push(exact);
            }
        }
        if let Some(indices) = self.by_country.get("international") {
            for &idx in indices {
                if matches_entry(&self.entries[idx]) {
                    let r = self.make_result(idx, "tv-logo (int)");
                    if seen_urls.insert(r.url.clone()) {
                        int_res.push(r);
                    }
                }
            }
        }

        // 3. Secondary locales (e.g. UK/US for EN)
        let mut secondary_dirs: std::collections::HashSet<String> = std::collections::HashSet::new();
        for &(sec_dir, sec_cc) in secondary_locales {
            let sec_dir_lower = sec_dir.to_ascii_lowercase();
            secondary_dirs.insert(sec_dir_lower.clone());
            if let Some(exact) = self.match_exact_in_country(&sec_dir_lower, sec_cc, slug, "tv-logo", &empty_excl) {
                if seen_urls.insert(exact.url.clone()) {
                    secondary.push(exact);
                }
            }
            if let Some(indices) = self.by_country.get(&sec_dir_lower) {
                for &idx in indices {
                    if matches_entry(&self.entries[idx]) {
                        let r = self.make_result(idx, "tv-logo");
                        if seen_urls.insert(r.url.clone()) {
                            secondary.push(r);
                        }
                    }
                }
            }
        }

        // 4. Global (other countries)
        if let Some(exact) = self.match_global_exact(slug, &empty_excl) {
            if seen_urls.insert(exact.url.clone()) {
                global.push(exact);
            }
        }
        if slug_lower.len() >= 3 || !clean_lower.is_empty() {
            for (idx, e) in self.entries.iter().enumerate() {
                if e.is_int
                    || target_dir_lower.as_deref() == Some(e.country_dir.as_str())
                    || secondary_dirs.contains(&e.country_dir)
                {
                    continue;
                }
                if (slug_lower.len() >= 3 && e.fname_lower.contains(&slug_lower))
                    || (!clean_lower.is_empty() && e.fname_lower.contains(&clean_lower))
                {
                    let r = self.make_result(idx, "tv-logo (global)");
                    if seen_urls.insert(r.url.clone()) {
                        global.push(r);
                        if global.len() >= 40 {
                            break;
                        }
                    }
                }
            }
        }

        (local, int_res, secondary, global)
    }
}

struct IptvOrgEntry {
    channel: String,
    url: String,
    fmt: &'static str,
    base: String,
    base_alnum: String,
    global_base: String,
    global_alnum: String,
    country: Option<String>,
}

struct IptvOrgLogoIndex {
    entries: Vec<IptvOrgEntry>,
    by_country_exact: HashMap<(String, String), usize>,
    by_country_alnum: HashMap<(String, String), usize>,
    by_global_exact: HashMap<String, usize>,
    by_global_alnum: HashMap<String, usize>,
    by_country: HashMap<String, Vec<usize>>,
}

impl IptvOrgLogoIndex {
    fn from_items(items: Vec<IptvOrgLogoItem>) -> Self {
        let mut entries = Vec::with_capacity(items.len());
        let mut by_country_exact = HashMap::with_capacity(items.len());
        let mut by_country_alnum = HashMap::with_capacity(items.len());
        let mut by_global_exact = HashMap::with_capacity(items.len());
        let mut by_global_alnum = HashMap::with_capacity(items.len());
        let mut by_country: HashMap<String, Vec<usize>> = HashMap::new();

        for item in items {
            let norm_url = normalize_logo_url(&item.url);
            if norm_url.is_empty() {
                continue;
            }
            let ch_lower = item.channel.to_lowercase();
            let (base_str, country_opt) = match ch_lower.rsplit_once('.') {
                Some((b, c)) => (b, Some(c)),
                None => (ch_lower.as_str(), None),
            };
            let global_base_str = ch_lower.split('.').next().unwrap_or(&ch_lower);
            let base = base_str.to_string();
            let base_alnum: String = base.chars().filter(|c| c.is_alphanumeric()).collect();
            let global_base = global_base_str.to_string();
            let global_alnum: String = global_base.chars().filter(|c| c.is_alphanumeric()).collect();
            let fmt = if norm_url.to_ascii_lowercase().ends_with(".svg") {
                "SVG"
            } else {
                "PNG"
            };

            let idx = entries.len();
            let country = country_opt.map(|c| c.to_string());
            if let Some(ref cc_s) = country {
                by_country_exact
                    .entry((cc_s.clone(), base.clone()))
                    .or_insert(idx);
                if !base_alnum.is_empty() {
                    by_country_alnum
                        .entry((cc_s.clone(), base_alnum.clone()))
                        .or_insert(idx);
                }
                by_country.entry(cc_s.clone()).or_default().push(idx);
            }
            by_global_exact.entry(global_base.clone()).or_insert(idx);
            if !global_alnum.is_empty() {
                by_global_alnum.entry(global_alnum.clone()).or_insert(idx);
            }

            entries.push(IptvOrgEntry {
                channel: item.channel,
                url: norm_url,
                fmt,
                base,
                base_alnum,
                global_base,
                global_alnum,
                country,
            });
        }

        Self {
            entries,
            by_country_exact,
            by_country_alnum,
            by_global_exact,
            by_global_alnum,
            by_country,
        }
    }

    fn make_result(&self, idx: usize, source_name: &str) -> LogoSearchResult {
        let e = &self.entries[idx];
        LogoSearchResult {
            url: e.url.clone(),
            thumb_url: e.url.clone(),
            source_name: source_name.to_string(),
            format: e.fmt.to_string(),
            title: e.channel.clone(),
        }
    }

    fn is_excluded(&self, idx: usize, excluded: &std::collections::HashSet<String>) -> bool {
        !excluded.is_empty() && excluded.contains(&self.entries[idx].url)
    }

    fn match_country_exact(
        &self,
        slug: &str,
        country_code: &str,
        source_name: &str,
        excluded: &std::collections::HashSet<String>,
    ) -> Option<LogoSearchResult> {
        let cc = country_code.to_lowercase();
        let slug_lower = slug.to_lowercase();
        let slug_alnum: String = slug_lower.chars().filter(|c| c.is_alphanumeric()).collect();

        if let Some(&idx) = self.by_country_exact.get(&(cc.clone(), slug_lower.clone())) {
            if !self.is_excluded(idx, excluded) {
                return Some(self.make_result(idx, source_name));
            }
        }
        if !slug_alnum.is_empty() {
            if let Some(&idx) = self.by_country_alnum.get(&(cc.clone(), slug_alnum.clone())) {
                if !self.is_excluded(idx, excluded) {
                    return Some(self.make_result(idx, source_name));
                }
            }
        }
        if !excluded.is_empty() {
            if let Some(indices) = self.by_country.get(&cc) {
                for &idx in indices {
                    if self.is_excluded(idx, excluded) {
                        continue;
                    }
                    let e = &self.entries[idx];
                    if e.base == slug_lower || (!slug_alnum.is_empty() && e.base_alnum == slug_alnum) {
                        return Some(self.make_result(idx, source_name));
                    }
                }
            }
        }
        None
    }

    fn match_country_fuzzy(
        &self,
        slug: &str,
        country_code: &str,
        source_name: &str,
        excluded: &std::collections::HashSet<String>,
    ) -> Option<LogoSearchResult> {
        let cc = country_code.to_lowercase();
        let slug_alnum: String = slug
            .to_lowercase()
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect();
        if slug_alnum.is_empty() {
            return None;
        }
        let indices = self.by_country.get(&cc)?;
        let mut best: Option<(f64, usize)> = None;
        for &idx in indices {
            if self.is_excluded(idx, excluded) {
                continue;
            }
            let score = strsim::jaro_winkler(&slug_alnum, &self.entries[idx].base_alnum);
            if score >= 0.88 && best.is_none_or(|(b, _)| score > b) {
                best = Some((score, idx));
            }
        }
        best.map(|(_, idx)| self.make_result(idx, source_name))
    }

    fn match_global_exact(
        &self,
        slug: &str,
        excluded: &std::collections::HashSet<String>,
    ) -> Option<LogoSearchResult> {
        let slug_lower = slug.to_lowercase();
        let slug_alnum: String = slug_lower.chars().filter(|c| c.is_alphanumeric()).collect();
        if slug_alnum.is_empty() {
            return None;
        }
        if let Some(&idx) = self.by_global_exact.get(&slug_lower) {
            if !self.is_excluded(idx, excluded) {
                return Some(self.make_result(idx, "iptv-org (global)"));
            }
        }
        if let Some(&idx) = self.by_global_alnum.get(&slug_alnum) {
            if !self.is_excluded(idx, excluded) {
                return Some(self.make_result(idx, "iptv-org (global)"));
            }
        }
        if !excluded.is_empty() {
            for (idx, e) in self.entries.iter().enumerate() {
                if self.is_excluded(idx, excluded) {
                    continue;
                }
                if e.global_base == slug_lower || e.global_alnum == slug_alnum {
                    return Some(self.make_result(idx, "iptv-org (global)"));
                }
            }
        }
        None
    }

    fn match_global_fuzzy(
        &self,
        slug: &str,
        excluded: &std::collections::HashSet<String>,
    ) -> Option<LogoSearchResult> {
        let slug_alnum: String = slug
            .to_lowercase()
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect();
        let slug_len = slug_alnum.chars().count();
        if slug_len == 0 {
            return None;
        }
        let mut best: Option<(f64, usize)> = None;
        for (idx, e) in self.entries.iter().enumerate() {
            if self.is_excluded(idx, excluded) {
                continue;
            }
            let cand_len = e.base_alnum.chars().count();
            let max_len = slug_len.max(cand_len);
            let min_len = slug_len.min(cand_len);
            if max_len > 0 && min_len * 100 < max_len * 65 {
                continue;
            }
            let score = strsim::jaro_winkler(&slug_alnum, &e.base_alnum);
            if score >= 0.90 && best.is_none_or(|(b, _)| score > b) {
                best = Some((score, idx));
            }
        }
        best.map(|(_, idx)| self.make_result(idx, "iptv-org (global)"))
    }

    #[cfg(test)]
    fn match_country(&self, slug: &str, country_code: &str) -> Option<LogoSearchResult> {
        let empty = std::collections::HashSet::new();
        self.match_country_exact(slug, country_code, "iptv-org", &empty)
            .or_else(|| self.match_country_fuzzy(slug, country_code, "iptv-org (fuzzy)", &empty))
    }

    #[cfg(test)]
    fn match_any(&self, slug: &str) -> Option<LogoSearchResult> {
        let empty = std::collections::HashSet::new();
        self.match_global_exact(slug, &empty)
            .or_else(|| self.match_global_fuzzy(slug, &empty))
    }

    /// Searches `iptv-org` and partitions results into strict priority buckets:
    /// `(local, international, secondary_locales, global)`.
    fn search_tiered(
        &self,
        slug: &str,
        clean_lower: &str,
        country_code: &str,
        secondary_locales: &[(&str, &str)],
        seen_urls: &mut std::collections::HashSet<String>,
    ) -> (
        Vec<LogoSearchResult>,
        Vec<LogoSearchResult>,
        Vec<LogoSearchResult>,
        Vec<LogoSearchResult>,
    ) {
        let mut local = Vec::new();
        let mut int_res = Vec::new();
        let mut secondary = Vec::new();
        let mut global = Vec::new();

        let cc = country_code.to_lowercase();
        let slug_lower = slug.to_lowercase();
        let slug_alnum: String = slug_lower.chars().filter(|c| c.is_alphanumeric()).collect();
        let clean_alnum: String = clean_lower.chars().filter(|c| c.is_alphanumeric()).collect();

        let matches_entry = |e: &IptvOrgEntry| -> bool {
            (slug_lower.len() >= 3 && e.base.contains(&slug_lower))
                || (!clean_lower.is_empty() && e.base.contains(clean_lower))
                || (slug_alnum.len() >= 3 && e.base_alnum.contains(&slug_alnum))
                || (!clean_alnum.is_empty() && e.base_alnum.contains(&clean_alnum))
                || (!slug_alnum.is_empty() && e.base_alnum == slug_alnum)
        };

        // 1. Target country (unless cc == "int", which goes into bucket 2)
        if !cc.is_empty() && cc != "int" {
            if let Some(indices) = self.by_country.get(&cc) {
                for &idx in indices {
                    let e = &self.entries[idx];
                    if matches_entry(e) && seen_urls.insert(e.url.clone()) {
                        local.push(self.make_result(idx, "iptv-org"));
                    }
                }
            }
        }

        // 2. International (.int)
        if let Some(indices) = self.by_country.get("int") {
            for &idx in indices {
                let e = &self.entries[idx];
                if matches_entry(e) && seen_urls.insert(e.url.clone()) {
                    int_res.push(self.make_result(idx, "iptv-org (int)"));
                }
            }
        }

        // 3. Secondary locales (e.g. UK/US for EN)
        let mut secondary_ccs: std::collections::HashSet<String> = std::collections::HashSet::new();
        for &(_, sec_cc) in secondary_locales {
            let sec_cc_lower = sec_cc.to_ascii_lowercase();
            secondary_ccs.insert(sec_cc_lower.clone());
            if let Some(indices) = self.by_country.get(&sec_cc_lower) {
                for &idx in indices {
                    let e = &self.entries[idx];
                    if matches_entry(e) && seen_urls.insert(e.url.clone()) {
                        secondary.push(self.make_result(idx, "iptv-org"));
                    }
                }
            }
        }

        // 4. Global (all remaining countries)
        for (idx, e) in self.entries.iter().enumerate() {
            if let Some(ref e_cc) = e.country {
                if e_cc == "int" || (!cc.is_empty() && e_cc == &cc) || secondary_ccs.contains(e_cc) {
                    continue;
                }
            }
            if matches_entry(e) && seen_urls.insert(e.url.clone()) {
                global.push(self.make_result(idx, "iptv-org (global)"));
                if global.len() >= 60 {
                    break;
                }
            }
        }

        (local, int_res, secondary, global)
    }
}

const LOGO_INDEX_MEM_TTL: std::time::Duration = std::time::Duration::from_secs(7 * 86_400);
const WIKIMEDIA_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(6 * 3600);
const WIKIMEDIA_CACHE_MAX_ENTRIES: usize = 256;

type WikimediaCacheMap = HashMap<String, (std::time::Instant, Vec<LogoSearchResult>)>;

static TV_LOGO_INDEX_CACHE: RwLock<Option<(std::time::Instant, TvLogoIndex)>> = RwLock::new(None);
static IPTV_LOGOS_INDEX_CACHE: RwLock<Option<(std::time::Instant, IptvOrgLogoIndex)>> = RwLock::new(None);
static TV_LOGO_FETCH_LOCK: LazyLock<tokio::sync::Mutex<()>> = LazyLock::new(|| tokio::sync::Mutex::new(()));
static IPTV_ORG_FETCH_LOCK: LazyLock<tokio::sync::Mutex<()>> = LazyLock::new(|| tokio::sync::Mutex::new(()));
static WIKIMEDIA_SEARCH_CACHE: LazyLock<RwLock<WikimediaCacheMap>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

#[derive(Debug, Deserialize)]
struct MwQueryResponse {
    query: Option<MwQuery>,
}

#[derive(Debug, Deserialize)]
struct MwQuery {
    pages: Option<HashMap<String, MwPage>>,
}

#[derive(Debug, Deserialize)]
struct MwPage {
    title: String,
    #[serde(default)]
    index: Option<i64>,
    imageinfo: Option<Vec<MwImageInfo>>,
}

#[derive(Debug, Deserialize)]
struct MwImageInfo {
    url: Option<String>,
    thumburl: Option<String>,
    mime: Option<String>,
}

static RE_CHANNEL_AT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"@[A-Za-z0-9]+").unwrap());
static RE_CHANNEL_PREFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(HU|HUN|RO|DE|AT|SK|CZ|UK|US|PT|PL):\s*").unwrap());
static RE_CHANNEL_LANG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*[\(\[]\s*(HU|HUN|RO|DE|AT|SK|CZ|UK|US|PT|PL|ENG|HUN/ENG)\s*[\)\]]").unwrap());
static RE_CHANNEL_PROVIDER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*[\(\[]\s*(Telekom|Vodafone|Digi|Yettel|Direct\s*One|UPC|backup|test|\d+)\s*[\)\]]").unwrap());
static RE_CHANNEL_QUALITY_BRACKET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*[\(\[]\s*(HD|FHD|4K|UHD|SD|HEVC|H\.?265|1080[pi]|720[pi]|50fps|60fps|100fps)\s*[\)\]]").unwrap());
static RE_CHANNEL_QUALITY_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(HD|FHD|4K|UHD|SD|HEVC|H\.?265|1080[pi]|720[pi]|50fps|60fps|100fps)\b").unwrap());
static RE_CHANNEL_REGION_BRACKET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*[\(\[]\s*(pacific|east|west)\s*[\)\]]").unwrap());
static RE_CHANNEL_REGION_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(pacific|east|west)\b").unwrap());
static RE_CHANNEL_DOMAINS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.(hu|pt|us|uk|de|at|ro|sk|cz|pl|fr|it|es|nl|com|net|org|tv|ca|ch|se|no|dk|fi|eu|int)\b").unwrap());
static RE_SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

fn clean_channel_name(raw_name: &str) -> String {
    let mut name = RE_CHANNEL_AT.replace_all(raw_name, "").to_string();
    name = RE_CHANNEL_PREFIX.replace(&name, "").to_string();
    name = RE_CHANNEL_LANG.replace_all(&name, "").to_string();
    name = RE_CHANNEL_PROVIDER.replace_all(&name, "").to_string();
    name = RE_CHANNEL_QUALITY_BRACKET.replace_all(&name, "").to_string();
    name = RE_CHANNEL_QUALITY_WORD.replace_all(&name, "").to_string();
    name = RE_CHANNEL_REGION_BRACKET.replace_all(&name, "").to_string();
    name = RE_CHANNEL_REGION_WORD.replace_all(&name, "").to_string();
    name = RE_CHANNEL_DOMAINS.replace_all(&name, "").to_string();
    name = RE_SPACES.replace_all(&name, " ").to_string();
    name = name.trim().trim_matches(|c: char| c == '-' || c == '_' || c == ':' || c == '.' || c == '/' || c == '(' || c == ')').trim().to_string();

    if name.is_empty() {
        raw_name.trim().to_string()
    } else {
        name
    }
}

fn slugify_channel_name(clean_name: &str) -> String {
    let mut s = clean_name.to_lowercase();
    s = s.replace('+', " plus ");
    s = s.replace('&', " and ");

    let mut normalized = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'ă' | 'ą' => normalized.push('a'),
            'é' | 'è' | 'ê' | 'ë' | 'ě' | 'ę' => normalized.push('e'),
            'í' | 'ì' | 'î' | 'ï' | 'į' | 'ı' => normalized.push('i'),
            'ó' | 'ò' | 'ô' | 'ö' | 'ő' | 'õ' | 'ø' => normalized.push('o'),
            'ú' | 'ù' | 'û' | 'ü' | 'ű' | 'ů' | 'ų' => normalized.push('u'),
            'ç' | 'č' | 'ć' => normalized.push('c'),
            'ñ' | 'ň' | 'ń' => normalized.push('n'),
            'š' | 'ś' | 'ş' | 'ș' => normalized.push('s'),
            'ž' | 'ź' | 'ż' => normalized.push('z'),
            'ł' => normalized.push('l'),
            'ř' | 'ŕ' => normalized.push('r'),
            'đ' | 'ď' => normalized.push('d'),
            'ţ' | 'ț' | 'ť' => normalized.push('t'),
            'ý' | 'ÿ' => normalized.push('y'),
            'ğ' => normalized.push('g'),
            'ß' => normalized.push_str("ss"),
            'æ' => normalized.push_str("ae"),
            'œ' => normalized.push_str("oe"),
            _ => normalized.push(c),
        }
    }

    let mut slug = String::new();
    let mut last_was_hyphen = true;
    for c in normalized.chars() {
        if c.is_alphanumeric() {
            slug.push(c);
            last_was_hyphen = false;
        } else if !last_was_hyphen {
            slug.push('-');
            last_was_hyphen = true;
        }
    }

    slug.trim_matches('-').to_string()
}

fn map_country_code(country_code: &str) -> (Option<&'static str>, String) {
    let trimmed = country_code.trim();
    match trimmed.to_uppercase().as_str() {
        "AL" => (Some("albania"), "al".to_string()),
        "AR" => (Some("argentina"), "ar".to_string()),
        "AU" => (Some("australia"), "au".to_string()),
        "AT" => (Some("austria"), "at".to_string()),
        "AZ" => (Some("azerbaijan"), "az".to_string()),
        "BE" => (Some("belgium"), "be".to_string()),
        "BR" => (Some("brazil"), "br".to_string()),
        "BG" => (Some("bulgaria"), "bg".to_string()),
        "CA" => (Some("canada"), "ca".to_string()),
        "CL" => (Some("chile"), "cl".to_string()),
        "CR" => (Some("costa-rica"), "cr".to_string()),
        "HR" => (Some("croatia"), "hr".to_string()),
        "CZ" => (Some("czech-republic"), "cz".to_string()),
        "FR" => (Some("france"), "fr".to_string()),
        "DE" => (Some("germany"), "de".to_string()),
        "GR" => (Some("greece"), "gr".to_string()),
        "HK" => (Some("hong-kong"), "hk".to_string()),
        "HU" => (Some("hungary"), "hu".to_string()),
        "IN" => (Some("india"), "in".to_string()),
        "ID" => (Some("indonesia"), "id".to_string()),
        "INT" | "EN" => (Some("international"), "int".to_string()),
        "IE" => (Some("ireland"), "ie".to_string()),
        "IL" => (Some("israel"), "il".to_string()),
        "IT" => (Some("italy"), "it".to_string()),
        "LB" => (Some("lebanon"), "lb".to_string()),
        "LT" => (Some("lithuania"), "lt".to_string()),
        "LU" => (Some("luxembourg"), "lu".to_string()),
        "MY" => (Some("malaysia"), "my".to_string()),
        "MT" => (Some("malta"), "mt".to_string()),
        "MX" => (Some("mexico"), "mx".to_string()),
        "NL" => (Some("netherlands"), "nl".to_string()),
        "NZ" => (Some("new-zealand"), "nz".to_string()),
        "SE" => (Some("nordic"), "se".to_string()),
        "NO" => (Some("nordic"), "no".to_string()),
        "DK" => (Some("nordic"), "dk".to_string()),
        "FI" => (Some("nordic"), "fi".to_string()),
        "IS" => (Some("nordic"), "is".to_string()),
        "PH" => (Some("philippines"), "ph".to_string()),
        "PL" => (Some("poland"), "pl".to_string()),
        "PT" => (Some("portugal"), "pt".to_string()),
        "RO" => (Some("romania"), "ro".to_string()),
        "RU" => (Some("russia"), "ru".to_string()),
        "RS" => (Some("serbia"), "rs".to_string()),
        "SG" => (Some("singapore"), "sg".to_string()),
        "SK" => (Some("slovakia"), "sk".to_string()),
        "SI" => (Some("slovenia"), "si".to_string()),
        "ZA" => (Some("south-africa"), "za".to_string()),
        "ES" => (Some("spain"), "es".to_string()),
        "CH" => (Some("switzerland"), "ch".to_string()),
        "TR" => (Some("turkey"), "tr".to_string()),
        "UA" => (Some("ukraine"), "ua".to_string()),
        "AE" => (Some("united-arab-emirates"), "ae".to_string()),
        "GB" | "UK" => (Some("united-kingdom"), "uk".to_string()),
        "US" => (Some("united-states"), "us".to_string()),
        other => (None, other.to_lowercase()),
    }
}

/// Secondary English-speaking country fallbacks for the generic `EN` ("English International")
/// source code, tried after `international`/`int` and before global fallbacks.
fn secondary_country_fallbacks(country_code: &str) -> &'static [(&'static str, &'static str)] {
    if country_code.trim().eq_ignore_ascii_case("EN") {
        &[("united-kingdom", "uk"), ("united-states", "us")]
    } else {
        &[]
    }
}

/// Returns a clean, human-readable English country keyword for Wikimedia Commons search queries
/// (spaces instead of hyphens, actual Nordic country names instead of `"nordic"`, and `None`
/// for `EN`/`INT` so `"international"` is not unnecessarily appended to the query).
fn wikimedia_country_keyword(country_code: &str) -> Option<&'static str> {
    match country_code.trim().to_uppercase().as_str() {
        "EN" | "INT" => None,
        "SE" => Some("sweden"),
        "NO" => Some("norway"),
        "DK" => Some("denmark"),
        "FI" => Some("finland"),
        "IS" => Some("iceland"),
        "GB" | "UK" => Some("united kingdom"),
        "US" => Some("united states"),
        "CZ" => Some("czech republic"),
        "CR" => Some("costa rica"),
        "HK" => Some("hong kong"),
        "NZ" => Some("new zealand"),
        "ZA" => Some("south africa"),
        "AE" => Some("united arab emirates"),
        _ => map_country_code(country_code).0,
    }
}

fn has_word_boundary_match(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let mut start = 0;
    while let Some(pos) = haystack[start..].find(needle) {
        let abs_start = start + pos;
        let abs_end = abs_start + needle.len();
        let before_ok = haystack[..abs_start]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric());
        let after_ok = haystack[abs_end..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_alphanumeric());
        if before_ok && after_ok {
            return true;
        }
        if let Some(ch) = haystack[abs_start..].chars().next() {
            start = abs_start + ch.len_utf8();
        } else {
            break;
        }
    }
    false
}

/// Validates whether a Wikimedia Commons file title matches the channel name.
/// For short channel names (<= 3 chars, e.g. `M1`, `TV2`, `RTL`), enforces word/token
/// boundaries to avoid false positives inside unrelated words (e.g. `TM10`, `Startlist`).
fn wikimedia_title_matches(title: &str, clean: &str, slug: &str) -> bool {
    let title_lower = title.to_lowercase();
    let clean_lower = clean.to_lowercase();
    let slug_lower = slug.to_ascii_lowercase();
    let title_slug = slugify_channel_name(title);

    let is_short = slug_lower.len() <= 3 || clean_lower.chars().count() <= 3;
    if is_short {
        has_word_boundary_match(&title_slug, &slug_lower)
            || has_word_boundary_match(&title_lower, &clean_lower)
    } else {
        (!slug_lower.is_empty()
            && (title_lower.contains(&slug_lower) || title_slug.contains(&slug_lower)))
            || (!clean_lower.is_empty() && title_lower.contains(&clean_lower))
    }
}

async fn fetch_tv_logo_full_tree(state: &AppState) -> Result<Vec<String>, String> {
    let cache_key = "tv_logo_full_tree_paths";

    let cached: Option<String> = {
        let conn = state.db.lock().await;
        conn.query_row(
            "SELECT content FROM external_logo_cache WHERE source_key = ?1 AND updated_at > datetime('now', '-7 days')",
            params![cache_key],
            |row| row.get(0),
        ).ok()
    };

    if let Some(json_str) = cached {
        if let Ok(paths) = serde_json::from_str::<Vec<String>>(&json_str) {
            if !paths.is_empty() {
                return Ok(paths);
            }
        }
    }

    let url = "https://api.github.com/repos/tv-logo/tv-logos/git/trees/main?recursive=1";
    let resp = state.http.get(url).send().await;
    match resp {
        Ok(r) if r.status().is_success() => {
            if let Ok(text) = r.text().await {
                if let Ok(tree_resp) = serde_json::from_str::<TvLogoGitTreeResponse>(&text) {
                    if let Some(tree) = tree_resp.tree {
                        let paths: Vec<String> = tree.into_iter()
                            .map(|item| item.path)
                            .filter(|p| p.starts_with("countries/") && p.ends_with(".png"))
                            .collect();

                        if tree_resp.truncated {
                            eprintln!("[Logos] Figyelem: a tv-logos GitHub fa csonkolt (truncated=true, {} elem); 7 napos teljes cache kihagyva.", paths.len());
                        } else if let Ok(ser) = serde_json::to_string(&paths) {
                            let conn = state.db.lock().await;
                            let _ = conn.execute(
                                "INSERT INTO external_logo_cache (source_key, content, updated_at) VALUES (?1, ?2, datetime('now'))
                                 ON CONFLICT(source_key) DO UPDATE SET content = excluded.content, updated_at = excluded.updated_at",
                                params![cache_key, ser],
                            );
                        }
                        if !paths.is_empty() {
                            return Ok(paths);
                        }
                    }
                }
            }
        }
        _ => {}
    }

    let fallback: Option<String> = {
        let conn = state.db.lock().await;
        conn.query_row(
            "SELECT content FROM external_logo_cache WHERE source_key = ?1",
            params![cache_key],
            |row| row.get(0),
        ).ok()
    };
    if let Some(json_str) = fallback {
        if let Ok(paths) = serde_json::from_str::<Vec<String>>(&json_str) {
            if !paths.is_empty() {
                return Ok(paths);
            }
        }
    }

    Ok(Vec::new())
}

#[cfg(test)]
fn match_tv_logo_from_tree(
    paths: &[String],
    country_dir: Option<&str>,
    country_code: &str,
    slug: &str,
) -> Option<LogoSearchResult> {
    TvLogoIndex::from_paths(paths.to_vec()).match_logo(country_dir, country_code, slug)
}


async fn fetch_iptv_org_logos(state: &AppState) -> Result<Vec<IptvOrgLogoItem>, String> {
    let cache_key = "iptv_org_logos";
    let etag_key = "iptv_org_logos_etag";

    let (cached, saved_etag): (Option<String>, Option<String>) = {
        let conn = state.db.lock().await;
        let fresh = conn
            .query_row(
                "SELECT content FROM external_logo_cache WHERE source_key = ?1 AND updated_at > datetime('now', '-7 days')",
                params![cache_key],
                |row| row.get(0),
            )
            .ok();
        let etag = conn
            .query_row(
                "SELECT content FROM external_logo_cache WHERE source_key = ?1",
                params![etag_key],
                |row| row.get(0),
            )
            .ok();
        (fresh, etag)
    };

    if let Some(json_str) = cached {
        if let Ok(logos) = serde_json::from_str::<Vec<IptvOrgLogoItem>>(&json_str) {
            if !logos.is_empty() {
                return Ok(logos);
            }
        }
    }

    let mut req = state.http.get("https://iptv-org.github.io/api/logos.json");
    if let Some(ref etag) = saved_etag {
        if !etag.trim().is_empty() {
            req = req.header(reqwest::header::IF_NONE_MATCH, etag.trim());
        }
    }

    let resp = req.send().await;
    match resp {
        Ok(r) if r.status() == reqwest::StatusCode::NOT_MODIFIED => {
            let cached_stale: Option<String> = {
                let conn = state.db.lock().await;
                let _ = conn.execute(
                    "UPDATE external_logo_cache SET updated_at = datetime('now') WHERE source_key = ?1",
                    params![cache_key],
                );
                conn.query_row(
                    "SELECT content FROM external_logo_cache WHERE source_key = ?1",
                    params![cache_key],
                    |row| row.get(0),
                )
                .ok()
            };
            if let Some(json_str) = cached_stale {
                if let Ok(logos) = serde_json::from_str::<Vec<IptvOrgLogoItem>>(&json_str) {
                    if !logos.is_empty() {
                        return Ok(logos);
                    }
                }
            }
        }
        Ok(r) if r.status().is_success() => {
            let new_etag = r
                .headers()
                .get(reqwest::header::ETAG)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            if let Ok(text) = r.text().await {
                if let Ok(logos) = serde_json::from_str::<Vec<IptvOrgLogoItem>>(&text) {
                    {
                        let conn = state.db.lock().await;
                        let _ = conn.execute(
                            "INSERT INTO external_logo_cache (source_key, content, updated_at) VALUES (?1, ?2, datetime('now'))
                             ON CONFLICT(source_key) DO UPDATE SET content = excluded.content, updated_at = excluded.updated_at",
                            params![cache_key, text],
                        );
                        if let Some(et) = new_etag {
                            let _ = conn.execute(
                                "INSERT INTO external_logo_cache (source_key, content, updated_at) VALUES (?1, ?2, datetime('now'))
                                 ON CONFLICT(source_key) DO UPDATE SET content = excluded.content, updated_at = excluded.updated_at",
                                params![etag_key, et],
                            );
                        }
                    }
                    return Ok(logos);
                }
            }
        }
        _ => {}
    }

    let fallback: Option<String> = {
        let conn = state.db.lock().await;
        conn.query_row(
            "SELECT content FROM external_logo_cache WHERE source_key = ?1",
            params![cache_key],
            |row| row.get(0),
        ).ok()
    };
    if let Some(json_str) = fallback {
        if let Ok(logos) = serde_json::from_str::<Vec<IptvOrgLogoItem>>(&json_str) {
            if !logos.is_empty() {
                return Ok(logos);
            }
        }
    }

    Ok(Vec::new())
}

#[cfg(test)]
fn match_iptv_org_logos(
    logos: &[IptvOrgLogoItem],
    slug: &str,
    country_code: &str,
) -> Option<LogoSearchResult> {
    IptvOrgLogoIndex::from_items(logos.to_vec()).match_country(slug, country_code)
}

#[cfg(test)]
fn match_iptv_org_logos_any(
    logos: &[IptvOrgLogoItem],
    slug: &str,
) -> Option<LogoSearchResult> {
    IptvOrgLogoIndex::from_items(logos.to_vec()).match_any(slug)
}

async fn search_wikimedia_commons(state: &AppState, clean_name: &str, country_name: &str) -> Vec<LogoSearchResult> {
    let query = if country_name.trim().is_empty() {
        format!("{} logo", clean_name.trim())
    } else {
        format!("{} {} logo", clean_name.trim(), country_name.trim())
    };
    let cache_key = query.to_lowercase();

    {
        let r = WIKIMEDIA_SEARCH_CACHE.read().unwrap_or_else(|e| e.into_inner());
        if let Some((fetched_at, cached)) = r.get(&cache_key) {
            if fetched_at.elapsed() < WIKIMEDIA_CACHE_TTL {
                return cached.clone();
            }
        }
    }

    let client = &state.http;

    let mut resp = None;
    for attempt in 0..3 {
        LOGO_HOST_PACER
            .wait_turn("commons.wikimedia.org", WIKIMEDIA_API_MIN_INTERVAL)
            .await;
        match client
            .get("https://commons.wikimedia.org/w/api.php")
            .header(reqwest::header::USER_AGENT, WIKIMEDIA_USER_AGENT)
            .query(&[
                ("action", "query"),
                ("generator", "search"),
                ("gsrsearch", query.as_str()),
                ("gsrnamespace", "6"),
                ("prop", "imageinfo"),
                ("iiprop", "url|mime"),
                ("iiurlwidth", "200"),
                ("format", "json"),
            ])
            .send()
            .await
        {
            Ok(r) => {
                let status_code = r.status().as_u16();
                if matches!(status_code, 429 | 503) {
                    let wait_dur = compute_rate_limit_wait(
                        r.headers().get(reqwest::header::RETRY_AFTER),
                        attempt,
                        true,
                    );
                    LOGO_HOST_PACER
                        .record_rate_limit(
                            "commons.wikimedia.org",
                            WIKIMEDIA_API_MIN_INTERVAL,
                            wait_dur,
                        )
                        .await;
                    if attempt < 2 {
                        continue;
                    }
                } else if r.status().is_success() {
                    LOGO_HOST_PACER
                        .record_success("commons.wikimedia.org", WIKIMEDIA_API_MIN_INTERVAL)
                        .await;
                }
                resp = Some(r);
                break;
            }
            Err(_) => break,
        }
    }

    let mut results = Vec::new();
    let mut got_valid_response = false;
    if let Some(r) = resp {
        if r.status().is_success() {
            if let Ok(text) = r.text().await {
                if let Ok(data) = serde_json::from_str::<MwQueryResponse>(&text) {
                    got_valid_response = true;
                    if let Some(q) = data.query {
                        if let Some(pages) = q.pages {
                            let mut sorted_pages: Vec<MwPage> = pages.into_values().collect();
                            sorted_pages.sort_by_key(|p| p.index.unwrap_or(9999));

                            for p in sorted_pages {
                                if let Some(info_list) = p.imageinfo {
                                    if let Some(info) = info_list.into_iter().next() {
                                        if let Some(url) = info.url {
                                            let thumb = info.thumburl.unwrap_or_else(|| url.clone());
                                            let mime = info.mime.unwrap_or_default().to_lowercase();
                                            if mime.contains("svg")
                                                || mime.contains("png")
                                                || mime.contains("jpeg")
                                                || mime.contains("jpg")
                                                || mime.contains("webp")
                                            {
                                                let fmt = if mime.contains("svg") || url.ends_with(".svg") {
                                                    "SVG"
                                                } else {
                                                    "PNG"
                                                };
                                                let title = p
                                                    .title
                                                    .trim_start_matches("File:")
                                                    .trim_start_matches("file:")
                                                    .to_string();
                                                results.push(LogoSearchResult {
                                                    url,
                                                    thumb_url: thumb,
                                                    source_name: "Wikimedia Commons".to_string(),
                                                    format: fmt.to_string(),
                                                    title,
                                                });
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if got_valid_response {
        let mut w = WIKIMEDIA_SEARCH_CACHE.write().unwrap_or_else(|e| e.into_inner());
        if w.len() >= WIKIMEDIA_CACHE_MAX_ENTRIES {
            w.retain(|_, (ts, _)| ts.elapsed() < WIKIMEDIA_CACHE_TTL);
            if w.len() >= WIKIMEDIA_CACHE_MAX_ENTRIES {
                if let Some(oldest_key) = w
                    .iter()
                    .min_by_key(|(_, (ts, _))| *ts)
                    .map(|(k, _)| k.clone())
                {
                    w.remove(&oldest_key);
                }
            }
        }
        w.insert(cache_key, (std::time::Instant::now(), results.clone()));
    }

    results
}


#[tauri::command]
async fn clean_and_slugify_channel(name: String) -> Result<(String, String), String> {
    let clean = clean_channel_name(&name);
    let slug = slugify_channel_name(&clean);
    Ok((clean, slug))
}

async fn get_missing_logo_channels_inner(state: &AppState, source_id: Option<String>) -> Result<Vec<MissingChannelInfo>, String> {
    state
        .run_ro(move |conn| {
            let filter_source = match source_id.as_deref() {
                Some(s) if !s.is_empty() && s != "__ALL_SOURCES__" => Some(s.to_string()),
                _ => None,
            };

            let missing = if let Some(ref sid) = filter_source {
                let mut stmt = conn.prepare(
                    "SELECT c.id, c.source_id, c.name, NULLIF(TRIM(cus.custom_name), '') as custom_name, COALESCE(s.country_code, 'HU') as country_code
                     FROM channels c
                     JOIN sources s ON s.id = c.source_id
                     LEFT JOIN channel_user_settings cus ON cus.source_id = c.source_id AND cus.channel_id = c.id
                     WHERE c.source_id = ?1
                       AND COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), '')) IS NULL
                     ORDER BY c.name ASC",
                ).map_err(|e| e.to_string())?;

                let iter = stmt.query_map(params![sid], |row| {
                    Ok(MissingChannelInfo {
                        id: row.get(0)?,
                        source_id: row.get(1)?,
                        name: row.get(2)?,
                        custom_name: row.get(3)?,
                        country_code: row.get(4)?,
                    })
                }).map_err(|e| e.to_string())?;

                iter.filter_map(|r| r.ok()).collect()
            } else {
                let mut stmt = conn.prepare(
                    "SELECT c.id, c.source_id, c.name, NULLIF(TRIM(cus.custom_name), '') as custom_name, COALESCE(s.country_code, 'HU') as country_code
                     FROM channels c
                     JOIN sources s ON s.id = c.source_id
                     LEFT JOIN channel_user_settings cus ON cus.source_id = c.source_id AND cus.channel_id = c.id
                     WHERE COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), '')) IS NULL
                     ORDER BY c.name ASC",
                ).map_err(|e| e.to_string())?;

                let iter = stmt.query_map([], |row| {
                    Ok(MissingChannelInfo {
                        id: row.get(0)?,
                        source_id: row.get(1)?,
                        name: row.get(2)?,
                        custom_name: row.get(3)?,
                        country_code: row.get(4)?,
                    })
                }).map_err(|e| e.to_string())?;

                iter.filter_map(|r| r.ok()).collect()
            };

            Ok(missing)
        })
        .await
}

async fn ensure_tv_logo_tree_loaded(state: &AppState) -> Result<(), String> {
    let already_fresh = {
        let r = TV_LOGO_INDEX_CACHE.read().unwrap_or_else(|e| e.into_inner());
        r.as_ref().is_some_and(|(ts, _)| ts.elapsed() < LOGO_INDEX_MEM_TTL)
    };
    if already_fresh {
        return Ok(());
    }
    let _guard = TV_LOGO_FETCH_LOCK.lock().await;
    let fresh_now = {
        let r = TV_LOGO_INDEX_CACHE.read().unwrap_or_else(|e| e.into_inner());
        r.as_ref().is_some_and(|(ts, _)| ts.elapsed() < LOGO_INDEX_MEM_TTL)
    };
    if !fresh_now {
        if let Ok(paths) = fetch_tv_logo_full_tree(state).await {
            let index = TvLogoIndex::from_paths(paths);
            let mut w = TV_LOGO_INDEX_CACHE.write().unwrap_or_else(|e| e.into_inner());
            *w = Some((std::time::Instant::now(), index));
        }
    }
    Ok(())
}

async fn ensure_iptv_logos_loaded(state: &AppState) -> Result<(), String> {
    let already_fresh = {
        let r = IPTV_LOGOS_INDEX_CACHE.read().unwrap_or_else(|e| e.into_inner());
        r.as_ref().is_some_and(|(ts, _)| ts.elapsed() < LOGO_INDEX_MEM_TTL)
    };
    if already_fresh {
        return Ok(());
    }
    let _guard = IPTV_ORG_FETCH_LOCK.lock().await;
    let fresh_now = {
        let r = IPTV_LOGOS_INDEX_CACHE.read().unwrap_or_else(|e| e.into_inner());
        r.as_ref().is_some_and(|(ts, _)| ts.elapsed() < LOGO_INDEX_MEM_TTL)
    };
    if !fresh_now {
        if let Ok(logos) = fetch_iptv_org_logos(state).await {
            let index = IptvOrgLogoIndex::from_items(logos);
            let mut w = IPTV_LOGOS_INDEX_CACHE.write().unwrap_or_else(|e| e.into_inner());
            *w = Some((std::time::Instant::now(), index));
        }
    }
    Ok(())
}

#[tauri::command]
async fn preload_logo_sources(state: tauri::State<'_, AppState>) -> Result<(), String> {
    let _ = tokio::join!(
        ensure_tv_logo_tree_loaded(state.inner()),
        ensure_iptv_logos_loaded(state.inner()),
    );
    Ok(())
}

/// Builds deduplicated `(clean_name, slug)` search candidates: original XMLTV channel name first,
/// followed by user-customized `custom_name` as a fallback when it cleans to a distinct query.
fn build_channel_name_candidates(
    channel_name: &str,
    custom_name: Option<&str>,
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let primary_clean = clean_channel_name(channel_name);
    let primary_slug = slugify_channel_name(&primary_clean);
    if !primary_clean.is_empty() {
        out.push((primary_clean.clone(), primary_slug.clone()));
    }
    if let Some(cn) = custom_name.map(str::trim).filter(|s| !s.is_empty()) {
        let fb_clean = clean_channel_name(cn);
        let fb_slug = slugify_channel_name(&fb_clean);
        let is_distinct = !fb_clean.is_empty()
            && (fb_slug != primary_slug || fb_clean.to_lowercase() != primary_clean.to_lowercase());
        if is_distinct {
            out.push((fb_clean, fb_slug));
        }
    }
    out
}

/// Exact-first cross-source matching over `tv-logo` and `iptv-org`:
/// 1. Exact local & international (plus EN secondary UK/US): `tv-logo` → `iptv-org`
/// 2. Fuzzy local & international (plus EN secondary UK/US): `tv-logo` (>= 0.85) → `iptv-org` (>= 0.88)
/// 3. Global exact: `tv-logo` → `iptv-org`
/// 4. Global fuzzy: `tv-logo` (>= 0.88) → `iptv-org` (>= 0.90)
fn match_github_indexes_for_slug(
    tv_idx: Option<&TvLogoIndex>,
    iptv_idx: Option<&IptvOrgLogoIndex>,
    slug: &str,
    country_code: &str,
    excluded: &std::collections::HashSet<String>,
) -> Option<LogoSearchResult> {
    if slug.is_empty() {
        return None;
    }
    let (country_dir, c_code) = map_country_code(country_code);
    let secondary = secondary_country_fallbacks(country_code);
    let target_is_int = country_dir == Some("international");
    let tv_local_label = if target_is_int {
        "tv-logo (int)"
    } else {
        "tv-logo"
    };
    let iptv_local_label = if c_code == "int" {
        "iptv-org (int)"
    } else {
        "iptv-org"
    };

    // Tier 1: Exact local + international (+ EN UK/US secondary) across both sources
    if let Some(tv) = tv_idx {
        if let Some(dir) = country_dir {
            if let Some(res) = tv.match_exact_in_country(dir, &c_code, slug, tv_local_label, excluded) {
                return Some(res);
            }
        }
        if !target_is_int {
            if let Some(res) = tv.match_exact_int(slug, excluded) {
                return Some(res);
            }
        }
        for &(sec_dir, sec_cc) in secondary {
            if let Some(res) = tv.match_exact_in_country(sec_dir, sec_cc, slug, "tv-logo", excluded) {
                return Some(res);
            }
        }
    }
    if let Some(iptv) = iptv_idx {
        if !c_code.is_empty() {
            if let Some(res) = iptv.match_country_exact(slug, &c_code, iptv_local_label, excluded) {
                return Some(res);
            }
        }
        if c_code != "int" {
            if let Some(res) = iptv.match_country_exact(slug, "int", "iptv-org (int)", excluded) {
                return Some(res);
            }
        }
        for &(_, sec_cc) in secondary {
            if let Some(res) = iptv.match_country_exact(slug, sec_cc, "iptv-org", excluded) {
                return Some(res);
            }
        }
    }

    // Tier 2: Fuzzy local + international (+ EN UK/US secondary) across both sources
    if let Some(tv) = tv_idx {
        if let Some(dir) = country_dir {
            if let Some(res) = tv.match_fuzzy_in_country(dir, slug, tv_local_label, 0.85, excluded) {
                return Some(res);
            }
        }
        if !target_is_int {
            if let Some(res) = tv.match_fuzzy_in_country("international", slug, "tv-logo (int)", 0.85, excluded) {
                return Some(res);
            }
        }
        for &(sec_dir, _) in secondary {
            if let Some(res) = tv.match_fuzzy_in_country(sec_dir, slug, "tv-logo", 0.85, excluded) {
                return Some(res);
            }
        }
    }
    if let Some(iptv) = iptv_idx {
        if !c_code.is_empty() {
            if let Some(res) = iptv.match_country_fuzzy(slug, &c_code, iptv_local_label, excluded) {
                return Some(res);
            }
        }
        if c_code != "int" {
            if let Some(res) = iptv.match_country_fuzzy(slug, "int", "iptv-org (int)", excluded) {
                return Some(res);
            }
        }
        for &(_, sec_cc) in secondary {
            if let Some(res) = iptv.match_country_fuzzy(slug, sec_cc, "iptv-org", excluded) {
                return Some(res);
            }
        }
    }

    // Tier 3: Global exact across both sources
    if let Some(tv) = tv_idx {
        if let Some(res) = tv.match_global_exact(slug, excluded) {
            return Some(res);
        }
    }
    if let Some(iptv) = iptv_idx {
        if let Some(res) = iptv.match_global_exact(slug, excluded) {
            return Some(res);
        }
    }

    // Tier 4: Global fuzzy across both sources
    if let Some(tv) = tv_idx {
        if let Some(res) = tv.match_global_fuzzy(slug, excluded) {
            return Some(res);
        }
    }
    if let Some(iptv) = iptv_idx {
        if let Some(res) = iptv.match_global_fuzzy(slug, excluded) {
            return Some(res);
        }
    }

    None
}

async fn find_channel_logo_github_inner(
    state: &AppState,
    source_id: String,
    channel_id: String,
    channel_name: String,
    custom_name: Option<String>,
    country_code: String,
    excluded_urls: Vec<String>,
) -> Result<Option<MatchedChannelItem>, String> {
    let excluded: std::collections::HashSet<String> = excluded_urls
        .into_iter()
        .map(|u| normalize_logo_url(&u))
        .filter(|u| !u.is_empty())
        .collect();
    let name_candidates = build_channel_name_candidates(&channel_name, custom_name.as_deref());

    let _ = tokio::join!(
        ensure_tv_logo_tree_loaded(state),
        ensure_iptv_logos_loaded(state),
    );

    let cc_for_match = country_code.clone();
    let candidate = tokio::task::spawn_blocking(move || {
        let tv_guard = TV_LOGO_INDEX_CACHE.read().unwrap_or_else(|e| e.into_inner());
        let iptv_guard = IPTV_LOGOS_INDEX_CACHE.read().unwrap_or_else(|e| e.into_inner());
        let tv_idx = tv_guard.as_ref().map(|(_, idx)| idx);
        let iptv_idx = iptv_guard.as_ref().map(|(_, idx)| idx);

        for (_, slug) in &name_candidates {
            if let Some(res) =
                match_github_indexes_for_slug(tv_idx, iptv_idx, slug, &cc_for_match, &excluded)
            {
                return Some((res.url, res.source_name));
            }
        }
        None
    })
    .await
    .map_err(|e| format!("Háttérszál hiba: {e}"))?;

    if let Some((raw_url, src_name)) = candidate {
        let logo_url = normalize_logo_url(&raw_url);
        let conn = state.db.lock().await;
        let _ = conn.execute(
            "INSERT INTO channel_user_settings (source_id, channel_id, custom_icon) VALUES (?1, ?2, ?3)
             ON CONFLICT(source_id, channel_id) DO UPDATE SET custom_icon = excluded.custom_icon",
            params![source_id, channel_id, logo_url],
        );
        let cached_data = if is_images_db_attached(&conn) {
            let existing = read_cached_image_url(&conn, &logo_url);
            if existing.is_none() {
                clear_negative_logo_cache_entry(&conn, &logo_url);
            }
            existing
        } else {
            None
        };

        return Ok(Some(MatchedChannelItem {
            source_id,
            channel_id,
            channel_name,
            logo_url,
            cached_data,
            source_name: src_name,
        }));
    }

    Ok(None)
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
struct BatchLogoMatchInput {
    source_id: String,
    channel_id: String,
    channel_name: String,
    custom_name: Option<String>,
    country_code: String,
    #[serde(default)]
    excluded_urls: Vec<String>,
}

#[tauri::command]
async fn find_channel_logos_github_batch(
    state: tauri::State<'_, AppState>,
    items: Vec<BatchLogoMatchInput>,
) -> Result<Vec<Option<MatchedChannelItem>>, String> {
    if items.is_empty() {
        return Ok(Vec::new());
    }
    let _ = tokio::join!(
        ensure_tv_logo_tree_loaded(state.inner()),
        ensure_iptv_logos_loaded(state.inner()),
    );

    let matches: Vec<Option<(String, String)>> = tokio::task::spawn_blocking(move || {
        let tv_guard = TV_LOGO_INDEX_CACHE.read().unwrap_or_else(|e| e.into_inner());
        let iptv_guard = IPTV_LOGOS_INDEX_CACHE.read().unwrap_or_else(|e| e.into_inner());
        let tv_idx = tv_guard.as_ref().map(|(_, idx)| idx);
        let iptv_idx = iptv_guard.as_ref().map(|(_, idx)| idx);

        items
            .into_iter()
            .map(|item| {
                let excluded: std::collections::HashSet<String> = item
                    .excluded_urls
                    .into_iter()
                    .map(|u| normalize_logo_url(&u))
                    .filter(|u| !u.is_empty())
                    .collect();
                let name_candidates =
                    build_channel_name_candidates(&item.channel_name, item.custom_name.as_deref());
                let mut found = None;
                for (_, slug) in &name_candidates {
                    if let Some(res) = match_github_indexes_for_slug(
                        tv_idx,
                        iptv_idx,
                        slug,
                        &item.country_code,
                        &excluded,
                    ) {
                        found = Some((res.url, res.source_name));
                        break;
                    }
                }
                found.map(|(raw_url, src_name)| (item.source_id, item.channel_id, item.channel_name, raw_url, src_name))
            })
            .collect::<Vec<_>>()
    })
    .await
    .map_err(|e| format!("Háttérszál hiba: {e}"))?
    .into_iter()
    .map(|opt| opt.map(|(sid, cid, cname, raw_url, src)| (format!("{sid}\0{cid}\0{cname}\0{raw_url}"), src)))
    .collect();

    // Parse back clean tuple & persist in a single transaction
    let mut out: Vec<Option<MatchedChannelItem>> = Vec::with_capacity(matches.len());
    let mut conn = state.db.lock().await;
    let images_ok = is_images_db_attached(&conn);
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    {
        let mut upd_stmt = tx
            .prepare_cached(
                "INSERT INTO channel_user_settings (source_id, channel_id, custom_icon) VALUES (?1, ?2, ?3)
                 ON CONFLICT(source_id, channel_id) DO UPDATE SET custom_icon = excluded.custom_icon",
            )
            .map_err(|e| e.to_string())?;

        for entry in matches {
            if let Some((packed, src_name)) = entry {
                let mut parts = packed.splitn(4, '\0');
                let source_id = parts.next().unwrap_or_default().to_string();
                let channel_id = parts.next().unwrap_or_default().to_string();
                let channel_name = parts.next().unwrap_or_default().to_string();
                let raw_url = parts.next().unwrap_or_default();
                let logo_url = normalize_logo_url(raw_url);
                upd_stmt
                    .execute(params![source_id, channel_id, logo_url])
                    .map_err(|e| e.to_string())?;
                let cached_data = if images_ok {
                    let existing = read_cached_image_url(&tx, &logo_url);
                    if existing.is_none() {
                        clear_negative_logo_cache_entry(&tx, &logo_url);
                    }
                    existing
                } else {
                    None
                };
                out.push(Some(MatchedChannelItem {
                    source_id,
                    channel_id,
                    channel_name,
                    logo_url,
                    cached_data,
                    source_name: src_name,
                }));
            } else {
                out.push(None);
            }
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(out)
}

async fn find_channel_logo_wikimedia_inner(
    state: &AppState,
    source_id: String,
    channel_id: String,
    channel_name: String,
    custom_name: Option<String>,
    country_code: String,
    excluded_urls: Vec<String>,
) -> Result<Option<MatchedChannelItem>, String> {
    let excluded: std::collections::HashSet<String> = excluded_urls
        .into_iter()
        .map(|u| normalize_logo_url(&u))
        .filter(|u| !u.is_empty())
        .collect();
    let name_candidates = build_channel_name_candidates(&channel_name, custom_name.as_deref());
    let wiki_country = wikimedia_country_keyword(&country_code);

    let mut candidate: Option<(String, String)> = None;

    for (clean, slug) in &name_candidates {
        // 3a. Wikimedia Commons (Country)
        if let Some(country_kw) = wiki_country {
            let wiki_results = search_wikimedia_commons(state, clean, country_kw).await;
            for w in &wiki_results {
                let norm_url = normalize_logo_url(&w.url);
                if excluded.contains(&norm_url) {
                    continue;
                }
                if wikimedia_title_matches(&w.title, clean, slug) {
                    candidate = Some((norm_url, "Wikimedia Commons".to_string()));
                    break;
                }
            }
        }

        // 3b. Wikimedia Commons (Fallback: Without Country / Global)
        if candidate.is_none() {
            let wiki_global = search_wikimedia_commons(state, clean, "").await;
            for w in &wiki_global {
                let norm_url = normalize_logo_url(&w.url);
                if excluded.contains(&norm_url) {
                    continue;
                }
                if wikimedia_title_matches(&w.title, clean, slug) {
                    candidate = Some((norm_url, "Wikimedia Commons (global)".to_string()));
                    break;
                }
            }
        }

        if candidate.is_some() {
            break;
        }
    }

    if let Some((raw_url, src_name)) = candidate {
        let logo_url = normalize_logo_url(&raw_url);
        let conn = state.db.lock().await;
        let _ = conn.execute(
            "INSERT INTO channel_user_settings (source_id, channel_id, custom_icon) VALUES (?1, ?2, ?3)
             ON CONFLICT(source_id, channel_id) DO UPDATE SET custom_icon = excluded.custom_icon",
            params![source_id, channel_id, logo_url],
        );
        let cached_data = if is_images_db_attached(&conn) {
            let existing = read_cached_image_url(&conn, &logo_url);
            if existing.is_none() {
                clear_negative_logo_cache_entry(&conn, &logo_url);
            }
            existing
        } else {
            None
        };

        return Ok(Some(MatchedChannelItem {
            source_id,
            channel_id,
            channel_name,
            logo_url,
            cached_data,
            source_name: src_name,
        }));
    }

    Ok(None)
}

#[tauri::command]
async fn cache_logo(
    state: tauri::State<'_, AppState>,
    url: String,
    image_type: Option<String>,
    force_retry: Option<bool>,
) -> Result<String, String> {
    cache_logo_with_type_inner(
        state.inner(),
        url,
        image_type.as_deref(),
        force_retry.unwrap_or(false),
    )
    .await
}

#[tauri::command]
async fn get_missing_logo_channels(state: tauri::State<'_, AppState>, source_id: Option<String>) -> Result<Vec<MissingChannelInfo>, String> {
    get_missing_logo_channels_inner(state.inner(), source_id).await
}

#[tauri::command]
async fn find_channel_logo_github(
    state: tauri::State<'_, AppState>,
    source_id: String,
    channel_id: String,
    channel_name: String,
    custom_name: Option<String>,
    country_code: String,
    excluded_urls: Option<Vec<String>>,
) -> Result<Option<MatchedChannelItem>, String> {
    find_channel_logo_github_inner(
        state.inner(),
        source_id,
        channel_id,
        channel_name,
        custom_name,
        country_code,
        excluded_urls.unwrap_or_default(),
    )
    .await
}

#[tauri::command]
async fn find_channel_logo_wikimedia(
    state: tauri::State<'_, AppState>,
    source_id: String,
    channel_id: String,
    channel_name: String,
    custom_name: Option<String>,
    country_code: String,
    excluded_urls: Option<Vec<String>>,
) -> Result<Option<MatchedChannelItem>, String> {
    find_channel_logo_wikimedia_inner(
        state.inner(),
        source_id,
        channel_id,
        channel_name,
        custom_name,
        country_code,
        excluded_urls.unwrap_or_default(),
    )
    .await
}

pub(crate) fn get_channel_logo_stats_inner(
    conn: &Connection,
    source_id: Option<&str>,
) -> Result<ChannelLogoStats, String> {
    let filter_source = source_id.filter(|s| !s.is_empty() && *s != "__ALL_SOURCES__");
    let now_ts = trakt::now_epoch_secs();
    let where_clause = if filter_source.is_some() {
        "WHERE c.source_id = ?2"
    } else {
        ""
    };
    let sql = format!(
        "SELECT
                COUNT(*) as total,
                SUM(CASE WHEN COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), '')) IS NOT NULL
                          AND (img.id IS NOT NULL
                               OR (COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), '')) NOT LIKE 'http://%'
                                   AND COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), '')) NOT LIKE 'https://%'))
                         THEN 1 ELSE 0 END) as with_logo,
                SUM(CASE WHEN COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), '')) IS NULL
                         THEN 1 ELSE 0 END) as missing,
                SUM(CASE WHEN COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), '')) IS NOT NULL
                          AND (COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), '')) LIKE 'http://%'
                               OR COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), '')) LIKE 'https://%')
                          AND img.id IS NULL
                         THEN 1 ELSE 0 END) as uncached,
                SUM(CASE WHEN COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), '')) IS NOT NULL
                          AND (COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), '')) LIKE 'http://%'
                               OR COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), '')) LIKE 'https://%')
                          AND img.id IS NULL
                          AND flc.url IS NULL
                         THEN 1 ELSE 0 END) as retryable_uncached
             FROM channels c
             LEFT JOIN channel_user_settings cus ON cus.source_id = c.source_id AND cus.channel_id = c.id
             LEFT JOIN images_db.image_urls iu ON iu.url = COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), ''))
             LEFT JOIN images_db.images img ON img.id = iu.image_id
             LEFT JOIN images_db.failed_logo_cache flc ON flc.url = COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), '')) AND flc.expires_at > ?1
             {where_clause}"
    );

    let map_row = |r: &rusqlite::Row| {
        Ok((
            r.get::<_, i64>(0).unwrap_or(0),
            r.get::<_, i64>(1).unwrap_or(0),
            r.get::<_, i64>(2).unwrap_or(0),
            r.get::<_, i64>(3).unwrap_or(0),
            r.get::<_, i64>(4).unwrap_or(0),
        ))
    };

    let (total, with_logo, missing, uncached, retryable_uncached) = if let Some(sid) = filter_source {
        conn.query_row(&sql, params![now_ts, sid], map_row)
            .unwrap_or((0, 0, 0, 0, 0))
    } else {
        conn.query_row(&sql, params![now_ts], map_row)
            .unwrap_or((0, 0, 0, 0, 0))
    };

    Ok(ChannelLogoStats {
        total_channels: total.max(0) as usize,
        with_logo_count: with_logo.max(0) as usize,
        missing_logo_count: missing.max(0) as usize,
        uncached_logo_count: uncached.max(0) as usize,
        retryable_uncached_count: retryable_uncached.max(0) as usize,
    })
}

#[tauri::command]
async fn get_channel_logo_stats(state: tauri::State<'_, AppState>, source_id: Option<String>) -> Result<ChannelLogoStats, String> {
    state
        .run_ro(move |conn| get_channel_logo_stats_inner(conn, source_id.as_deref()))
        .await
}

pub(crate) fn get_uncached_logo_channels_inner(
    conn: &Connection,
    source_id: Option<&str>,
    include_failed: bool,
) -> Result<Vec<UncachedLogoChannel>, String> {
    let filter_source = source_id.filter(|s| !s.is_empty() && *s != "__ALL_SOURCES__");
    let now_ts = trakt::now_epoch_secs();
    let source_filter = if filter_source.is_some() {
        "c.source_id = ?2 AND "
    } else {
        ""
    };
    let failed_filter = if include_failed {
        ""
    } else {
        " AND flc.url IS NULL"
    };
    let sql = format!(
        "SELECT c.id,
                c.source_id,
                COALESCE(NULLIF(cus.custom_name, ''), c.name) AS display_name,
                COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), '')) AS effective_url
         FROM channels c
         LEFT JOIN channel_user_settings cus ON cus.source_id = c.source_id AND cus.channel_id = c.id
         LEFT JOIN images_db.image_urls iu ON iu.url = COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), ''))
         LEFT JOIN images_db.images img ON img.id = iu.image_id
         LEFT JOIN images_db.failed_logo_cache flc ON flc.url = COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), '')) AND flc.expires_at > ?1
         WHERE {source_filter}COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), '')) IS NOT NULL
           AND (COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), '')) LIKE 'http://%'
                OR COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), '')) LIKE 'https://%')
           AND img.id IS NULL{failed_filter}
         ORDER BY display_name ASC"
    );

    let mut items = Vec::new();
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let map_row = |r: &rusqlite::Row| {
        Ok(UncachedLogoChannel {
            id: r.get(0)?,
            source_id: r.get(1)?,
            name: r.get(2)?,
            logo_url: r.get(3)?,
        })
    };
    if let Some(sid) = filter_source {
        let rows = stmt.query_map(params![now_ts, sid], map_row).map_err(|e| e.to_string())?;
        for item in rows.flatten() {
            items.push(item);
        }
    } else {
        let rows = stmt.query_map(params![now_ts], map_row).map_err(|e| e.to_string())?;
        for item in rows.flatten() {
            items.push(item);
        }
    }
    Ok(items)
}

#[tauri::command]
async fn get_uncached_logo_channels(
    state: tauri::State<'_, AppState>,
    source_id: Option<String>,
    include_failed: Option<bool>,
) -> Result<Vec<UncachedLogoChannel>, String> {
    let include = include_failed.unwrap_or(false);
    state
        .run_ro(move |conn| get_uncached_logo_channels_inner(conn, source_id.as_deref(), include))
        .await
}

pub(crate) fn get_restored_uncached_logo_urls_inner(conn: &Connection) -> Result<Vec<String>, String> {
    let sql = "
        SELECT DISTINCT candidate.url FROM (
            SELECT TRIM(cus.custom_icon) AS url
            FROM channel_user_settings cus
            WHERE cus.custom_icon IS NOT NULL
              AND (TRIM(cus.custom_icon) LIKE 'http://%' OR TRIM(cus.custom_icon) LIKE 'https://%')
            UNION
            SELECT COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), '')) AS url
            FROM channels c
            LEFT JOIN channel_user_settings cus ON cus.source_id = c.source_id AND cus.channel_id = c.id
            WHERE COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), '')) IS NOT NULL
              AND (COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), '')) LIKE 'http://%'
                   OR COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), '')) LIKE 'https://%')
        ) candidate
        LEFT JOIN images_db.image_urls iu ON iu.url = candidate.url
        LEFT JOIN images_db.images img ON img.id = iu.image_id
        WHERE img.id IS NULL
        ORDER BY candidate.url ASC
    ";
    let mut stmt = conn.prepare(sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(|e| e.to_string())?;
    Ok(rows.flatten().filter(|u| !u.is_empty()).collect())
}

#[tauri::command]
async fn get_restored_uncached_logo_urls(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<String>, String> {
    state
        .run_ro(get_restored_uncached_logo_urls_inner)
        .await
}

pub(crate) fn clear_channel_logo_urls_in_conn(
    conn: &mut Connection,
    source_id: Option<&str>,
) -> Result<usize, String> {
    let filter_source = source_id.filter(|s| !s.is_empty() && *s != "__ALL_SOURCES__");
    let tx = conn.transaction().map_err(|e| format!("DB tranzakció hiba: {}", e))?;

    let count: i64 = if let Some(sid) = filter_source {
        tx.query_row(
            "SELECT COUNT(*)
             FROM channels c
             LEFT JOIN channel_user_settings cus ON cus.source_id = c.source_id AND cus.channel_id = c.id
             WHERE c.source_id = ?1
               AND COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), '')) IS NOT NULL",
            params![sid],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?
    } else {
        tx.query_row(
            "SELECT COUNT(*)
             FROM channels c
             LEFT JOIN channel_user_settings cus ON cus.source_id = c.source_id AND cus.channel_id = c.id
             WHERE COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), '')) IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?
    };

    if let Some(sid) = filter_source {
        tx.execute(
            "UPDATE channel_user_settings SET custom_icon = NULL WHERE source_id = ?1 AND custom_icon IS NOT NULL AND TRIM(custom_icon) != ''",
            params![sid],
        )
        .map_err(|e| e.to_string())?;
        tx.execute(
            "UPDATE channels SET icon = '' WHERE source_id = ?1 AND icon IS NOT NULL AND TRIM(icon) != ''",
            params![sid],
        )
        .map_err(|e| e.to_string())?;
    } else {
        tx.execute(
            "UPDATE channel_user_settings SET custom_icon = NULL WHERE custom_icon IS NOT NULL AND TRIM(custom_icon) != ''",
            [],
        )
        .map_err(|e| e.to_string())?;
        tx.execute(
            "UPDATE channels SET icon = '' WHERE icon IS NOT NULL AND TRIM(icon) != ''",
            [],
        )
        .map_err(|e| e.to_string())?;
    }

    tx.commit().map_err(|e| format!("Mentési hiba: {}", e))?;
    Ok(count.max(0) as usize)
}

#[tauri::command]
async fn clear_channel_logo_urls(
    state: tauri::State<'_, AppState>,
    source_id: Option<String>,
) -> Result<usize, String> {
    let mut conn = state.db.lock().await;
    clear_channel_logo_urls_in_conn(&mut conn, source_id.as_deref())
}

pub(crate) fn get_failed_logo_channels_inner(
    conn: &Connection,
    source_id: Option<&str>,
) -> Result<Vec<FailedLogoUrlGroup>, String> {
    if !is_images_db_attached(conn) {
        return Ok(Vec::new());
    }
    let filter_source = source_id.filter(|s| !s.is_empty() && *s != "__ALL_SOURCES__");
    let now_ts = trakt::now_epoch_secs();
    let source_filter = if filter_source.is_some() {
        "c.source_id = ?2 AND "
    } else {
        ""
    };
    let sql = format!(
        "SELECT c.id,
                c.source_id,
                COALESCE(NULLIF(cus.custom_name, ''), c.name) AS display_name,
                COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), '')) AS effective_url,
                flc.error,
                flc.status_code
         FROM channels c
         LEFT JOIN channel_user_settings cus ON cus.source_id = c.source_id AND cus.channel_id = c.id
         LEFT JOIN images_db.image_urls iu ON iu.url = COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), ''))
         LEFT JOIN images_db.images img ON img.id = iu.image_id
         INNER JOIN images_db.failed_logo_cache flc
            ON flc.url = COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), ''))
           AND flc.expires_at > ?1
         WHERE {source_filter}COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), '')) IS NOT NULL
           AND (COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), '')) LIKE 'http://%'
                OR COALESCE(NULLIF(TRIM(cus.custom_icon), ''), NULLIF(TRIM(c.icon), '')) LIKE 'https://%')
           AND img.id IS NULL
         ORDER BY display_name ASC, effective_url ASC"
    );

    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let mut groups: Vec<FailedLogoUrlGroup> = Vec::new();
    let mut url_to_idx: std::collections::HashMap<String, usize> = std::collections::HashMap::new();

    let mut push_row = |id: String,
                        sid: String,
                        name: String,
                        url: String,
                        reason: String,
                        status_code: Option<i64>| {
        if let Some(&idx) = url_to_idx.get(&url) {
            groups[idx].channels.push(FailedLogoChannelRef {
                id,
                source_id: sid,
                name,
            });
        } else {
            let idx = groups.len();
            url_to_idx.insert(url.clone(), idx);
            groups.push(FailedLogoUrlGroup {
                url,
                reason,
                status_code,
                channels: vec![FailedLogoChannelRef {
                    id,
                    source_id: sid,
                    name,
                }],
            });
        }
    };

    let map_row = |r: &rusqlite::Row| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, Option<i64>>(5)?,
        ))
    };

    if let Some(sid) = filter_source {
        let rows = stmt
            .query_map(params![now_ts, sid], map_row)
            .map_err(|e| e.to_string())?;
        for row in rows.flatten() {
            push_row(row.0, row.1, row.2, row.3, row.4, row.5);
        }
    } else {
        let rows = stmt
            .query_map(params![now_ts], map_row)
            .map_err(|e| e.to_string())?;
        for row in rows.flatten() {
            push_row(row.0, row.1, row.2, row.3, row.4, row.5);
        }
    }

    Ok(groups)
}

#[tauri::command]
async fn get_failed_logo_channels(
    state: tauri::State<'_, AppState>,
    source_id: Option<String>,
) -> Result<Vec<FailedLogoUrlGroup>, String> {
    state
        .run_ro(move |conn| get_failed_logo_channels_inner(conn, source_id.as_deref()))
        .await
}

pub(crate) fn clear_specific_channel_logo_urls_in_conn(
    conn: &mut Connection,
    urls: &[String],
    source_id: Option<&str>,
) -> Result<usize, String> {
    let mut unique_urls: Vec<String> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for raw in urls {
        let clean = raw.trim();
        if !clean.is_empty() && seen.insert(clean.to_string()) {
            unique_urls.push(clean.to_string());
        }
    }
    if unique_urls.is_empty() {
        return Ok(0);
    }

    let filter_source = source_id.filter(|s| !s.is_empty() && *s != "__ALL_SOURCES__");
    let images_attached = is_images_db_attached(conn);

    let tx = conn.transaction().map_err(|e| format!("DB tranzakció hiba: {}", e))?;
    tx.execute_batch(
        "CREATE TEMP TABLE IF NOT EXISTS temp_clear_urls (url TEXT PRIMARY KEY);
         DELETE FROM temp_clear_urls;",
    )
    .map_err(|e| e.to_string())?;

    {
        let mut ins = tx
            .prepare_cached("INSERT OR IGNORE INTO temp_clear_urls (url) VALUES (?1)")
            .map_err(|e| e.to_string())?;
        for url in &unique_urls {
            ins.execute(params![url]).map_err(|e| e.to_string())?;
        }
    }

    let affected_count: i64 = if let Some(sid) = filter_source {
        tx.query_row(
            "SELECT COUNT(*) FROM (
                SELECT source_id, channel_id FROM channel_user_settings
                WHERE source_id = ?1 AND custom_icon IS NOT NULL AND TRIM(custom_icon) IN (SELECT url FROM temp_clear_urls)
                UNION
                SELECT source_id, id FROM channels
                WHERE source_id = ?1 AND icon IS NOT NULL AND TRIM(icon) IN (SELECT url FROM temp_clear_urls)
            )",
            params![sid],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?
    } else {
        tx.query_row(
            "SELECT COUNT(*) FROM (
                SELECT source_id, channel_id FROM channel_user_settings
                WHERE custom_icon IS NOT NULL AND TRIM(custom_icon) IN (SELECT url FROM temp_clear_urls)
                UNION
                SELECT source_id, id FROM channels
                WHERE icon IS NOT NULL AND TRIM(icon) IN (SELECT url FROM temp_clear_urls)
            )",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?
    };

    if let Some(sid) = filter_source {
        tx.execute(
            "UPDATE channel_user_settings SET custom_icon = NULL
             WHERE source_id = ?1 AND custom_icon IS NOT NULL AND TRIM(custom_icon) IN (SELECT url FROM temp_clear_urls)",
            params![sid],
        )
        .map_err(|e| e.to_string())?;
        tx.execute(
            "UPDATE channels SET icon = ''
             WHERE source_id = ?1 AND icon IS NOT NULL AND TRIM(icon) IN (SELECT url FROM temp_clear_urls)",
            params![sid],
        )
        .map_err(|e| e.to_string())?;
    } else {
        tx.execute(
            "UPDATE channel_user_settings SET custom_icon = NULL
             WHERE custom_icon IS NOT NULL AND TRIM(custom_icon) IN (SELECT url FROM temp_clear_urls)",
            [],
        )
        .map_err(|e| e.to_string())?;
        tx.execute(
            "UPDATE channels SET icon = ''
             WHERE icon IS NOT NULL AND TRIM(icon) IN (SELECT url FROM temp_clear_urls)",
            [],
        )
        .map_err(|e| e.to_string())?;
    }

    if images_attached {
        tx.execute(
            "DELETE FROM images_db.failed_logo_cache
             WHERE url IN (SELECT url FROM temp_clear_urls)
               AND NOT EXISTS (
                   SELECT 1 FROM channels c
                   LEFT JOIN channel_user_settings cus ON cus.source_id = c.source_id AND cus.channel_id = c.id
                   WHERE TRIM(COALESCE(cus.custom_icon, '')) = images_db.failed_logo_cache.url
                      OR TRIM(COALESCE(c.icon, '')) = images_db.failed_logo_cache.url
               )
               AND NOT EXISTS (
                   SELECT 1 FROM channel_user_settings cus
                   WHERE cus.custom_icon IS NOT NULL AND TRIM(cus.custom_icon) = images_db.failed_logo_cache.url
               )",
            [],
        )
        .map_err(|e| e.to_string())?;
    }

    tx.execute("DROP TABLE IF EXISTS temp_clear_urls", [])
        .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| format!("Mentési hiba: {}", e))?;

    Ok(affected_count.max(0) as usize)
}

#[tauri::command]
async fn clear_specific_channel_logo_urls(
    state: tauri::State<'_, AppState>,
    urls: Vec<String>,
    source_id: Option<String>,
) -> Result<usize, String> {
    let mut conn = state.db.lock().await;
    clear_specific_channel_logo_urls_in_conn(&mut conn, &urls, source_id.as_deref())
}

fn sort_bucket_by_jaro_winkler(bucket: &mut Vec<LogoSearchResult>, slug: &str) {
    if bucket.len() <= 1 {
        return;
    }
    let slug_lower = slug.to_ascii_lowercase();
    let slug_alnum: String = slug_lower.chars().filter(|c| c.is_alphanumeric()).collect();
    let mut scored: Vec<(f64, usize, LogoSearchResult)> = bucket
        .drain(..)
        .enumerate()
        .map(|(orig_idx, item)| {
            let item_slug = slugify_channel_name(&clean_channel_name(&item.title));
            let item_alnum: String = item_slug.chars().filter(|c| c.is_alphanumeric()).collect();
            let score =
                if item_slug == slug_lower || (!slug_alnum.is_empty() && item_alnum == slug_alnum) {
                    1.0
                } else {
                    strsim::jaro_winkler(&slug_lower, &item_slug)
                        .max(strsim::jaro_winkler(&slug_alnum, &item_alnum))
                };
            (score, orig_idx, item)
        })
        .collect();
    scored.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.1.cmp(&b.1))
    });
    bucket.extend(scored.into_iter().map(|(_, _, item)| item));
}

/// Assembles manual logo search results in strict priority bucket order:
/// 1. `tv-logo` local → `tv-logo` int → `tv-logo` secondary (EN: UK/US)
/// 2. `iptv-org` local → `iptv-org` int → `iptv-org` secondary (EN: UK/US)
/// 3. `tv-logo` global
/// 4. `iptv-org` global
/// 5. `Wikimedia Commons` country (MediaWiki relevance order preserved)
/// 6. `Wikimedia Commons` global (MediaWiki relevance order preserved)
///
/// Within each `tv-logo` and `iptv-org` bucket, items are ranked by Jaro-Winkler descending.
fn assemble_manual_logo_search_results(
    tv_idx: Option<&TvLogoIndex>,
    iptv_idx: Option<&IptvOrgLogoIndex>,
    wiki_country: Vec<LogoSearchResult>,
    wiki_global: Vec<LogoSearchResult>,
    clean: &str,
    slug: &str,
    country_code: &str,
) -> Vec<LogoSearchResult> {
    let (country_dir, c_code) = map_country_code(country_code);
    let secondary = secondary_country_fallbacks(country_code);
    let clean_lower = clean.to_lowercase();
    let mut tv_seen = std::collections::HashSet::new();
    let (mut tv_local, mut tv_int, mut tv_secondary, mut tv_global) = match tv_idx {
        Some(idx) => idx.search_logos_tiered(
            country_dir,
            &c_code,
            secondary,
            slug,
            clean,
            &mut tv_seen,
        ),
        None => (Vec::new(), Vec::new(), Vec::new(), Vec::new()),
    };

    let mut iptv_seen = std::collections::HashSet::new();
    let (mut iptv_local, mut iptv_int, mut iptv_secondary, mut iptv_global) = match iptv_idx {
        Some(idx) => idx.search_tiered(slug, &clean_lower, &c_code, secondary, &mut iptv_seen),
        None => (Vec::new(), Vec::new(), Vec::new(), Vec::new()),
    };

    sort_bucket_by_jaro_winkler(&mut tv_local, slug);
    sort_bucket_by_jaro_winkler(&mut tv_int, slug);
    sort_bucket_by_jaro_winkler(&mut tv_secondary, slug);
    sort_bucket_by_jaro_winkler(&mut iptv_local, slug);
    sort_bucket_by_jaro_winkler(&mut iptv_int, slug);
    sort_bucket_by_jaro_winkler(&mut iptv_secondary, slug);
    sort_bucket_by_jaro_winkler(&mut tv_global, slug);
    sort_bucket_by_jaro_winkler(&mut iptv_global, slug);

    // Deduplicate across all buckets strictly in final priority order so a shared URL
    // always lands in its highest-priority bucket (e.g. iptv-org local beats tv-logo global).
    let mut seen_urls = std::collections::HashSet::new();
    let mut all_results = Vec::new();
    let push_bucket = |bucket: Vec<LogoSearchResult>,
                       seen: &mut std::collections::HashSet<String>,
                       out: &mut Vec<LogoSearchResult>| {
        for item in bucket {
            if seen.insert(item.url.clone()) {
                out.push(item);
            }
        }
    };

    push_bucket(tv_local, &mut seen_urls, &mut all_results);
    push_bucket(tv_int, &mut seen_urls, &mut all_results);
    push_bucket(tv_secondary, &mut seen_urls, &mut all_results);
    push_bucket(iptv_local, &mut seen_urls, &mut all_results);
    push_bucket(iptv_int, &mut seen_urls, &mut all_results);
    push_bucket(iptv_secondary, &mut seen_urls, &mut all_results);
    push_bucket(tv_global, &mut seen_urls, &mut all_results);
    push_bucket(iptv_global, &mut seen_urls, &mut all_results);

    for mut m in wiki_country {
        m.url = normalize_logo_url(&m.url);
        m.source_name = "Wikimedia Commons".to_string();
        if seen_urls.insert(m.url.clone()) {
            all_results.push(m);
        }
    }
    for mut m in wiki_global {
        m.url = normalize_logo_url(&m.url);
        m.source_name = "Wikimedia Commons (global)".to_string();
        if seen_urls.insert(m.url.clone()) {
            all_results.push(m);
        }
    }

    all_results
}

#[tauri::command]
async fn search_channel_logos(
    state: tauri::State<'_, AppState>,
    query: String,
    country_code: String,
) -> Result<Vec<LogoSearchResult>, String> {
    let clean = clean_channel_name(&query);
    let slug = slugify_channel_name(&clean);
    let wiki_country_kw = wikimedia_country_keyword(&country_code);

    // Load both indexes and run Wikimedia searches concurrently
    let (_, _, wiki_country, wiki_global) = tokio::join!(
        ensure_tv_logo_tree_loaded(state.inner()),
        ensure_iptv_logos_loaded(state.inner()),
        async {
            if let Some(kw) = wiki_country_kw {
                search_wikimedia_commons(state.inner(), &clean, kw).await
            } else {
                Vec::new()
            }
        },
        search_wikimedia_commons(state.inner(), &clean, ""),
    );

    let tv_guard = TV_LOGO_INDEX_CACHE.read().unwrap_or_else(|e| e.into_inner());
    let iptv_guard = IPTV_LOGOS_INDEX_CACHE.read().unwrap_or_else(|e| e.into_inner());
    let tv_idx = tv_guard.as_ref().map(|(_, idx)| idx);
    let iptv_idx = iptv_guard.as_ref().map(|(_, idx)| idx);

    Ok(assemble_manual_logo_search_results(
        tv_idx,
        iptv_idx,
        wiki_country,
        wiki_global,
        &clean,
        &slug,
        &country_code,
    ))
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChannelUserSettingExport {
    source_id: String,
    channel_id: String,
    is_favorite: bool,
    is_hidden: bool,
    custom_icon: Option<String>,
    custom_name: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChannelOrderExport {
    source_id: String,
    channel_id: String,
    position: i64,
}

fn default_true() -> bool {
    true
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct RestoreOptions {
    #[serde(default = "default_true")]
    pub sources: bool,
    #[serde(default = "default_true")]
    pub channel_data: bool,
    #[serde(default = "default_true")]
    pub logo_urls: bool,
    #[serde(default = "default_true")]
    pub favorite_channels: bool,
    #[serde(default = "default_true")]
    pub favorite_programmes: bool,
    #[serde(default = "default_true")]
    pub app_settings: bool,
}

impl Default for RestoreOptions {
    fn default() -> Self {
        Self {
            sources: true,
            channel_data: true,
            logo_urls: true,
            favorite_channels: true,
            favorite_programmes: true,
            app_settings: true,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BackupSummaryCounts {
    pub sources_count: usize,
    pub channel_data_count: usize,
    pub logo_urls_count: usize,
    pub favorite_channels_count: usize,
    pub favorite_programmes_count: usize,
    pub app_settings_count: usize,
    pub presets_count: usize,
}

pub(crate) fn summarize_backup_data(backup: &BackupData) -> BackupSummaryCounts {
    let mut channel_data_keys: std::collections::HashSet<(String, String)> =
        std::collections::HashSet::new();
    let mut logo_urls_count = 0usize;
    let mut favorite_channels_count = 0usize;

    for cus in &backup.channel_user_settings {
        let has_custom_name = cus
            .custom_name
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        if cus.is_hidden || has_custom_name {
            channel_data_keys.insert((cus.source_id.clone(), cus.channel_id.clone()));
        }
        if cus
            .custom_icon
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
        {
            logo_urls_count += 1;
        }
        if cus.is_favorite {
            favorite_channels_count += 1;
        }
    }

    for co in &backup.channel_orders {
        if co.source_id != "__ALL_FAVORITES__" {
            channel_data_keys.insert((co.source_id.clone(), co.channel_id.clone()));
        }
    }

    let app_settings_count = backup
        .settings
        .keys()
        .filter(|k| !is_internal_or_protected_setting_key(k))
        .count();

    BackupSummaryCounts {
        sources_count: backup.sources.len(),
        channel_data_count: channel_data_keys.len() + backup.channel_sort_presets.len(),
        logo_urls_count,
        favorite_channels_count,
        favorite_programmes_count: backup.favorites.len(),
        app_settings_count,
        presets_count: backup.channel_sort_presets.len(),
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BackupData {
    pub version: u32,
    pub exported_at: String,
    pub sources: Vec<Source>,
    pub favorites: Vec<String>,
    pub channel_user_settings: Vec<ChannelUserSettingExport>,
    pub channel_orders: Vec<ChannelOrderExport>,
    #[serde(default)]
    pub channel_sort_presets: Vec<SortPreset>,
    pub settings: HashMap<String, String>,
}

// ── Channel-data export/import ───────────────────────────────────────────────

fn deserialize_bool_or_i32<'de, D>(deserializer: D) -> Result<i32, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct BoolOrIntVisitor;
    impl<'de> serde::de::Visitor<'de> for BoolOrIntVisitor {
        type Value = i32;

        fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
            formatter.write_str("a boolean or integer (0/1)")
        }

        fn visit_bool<E>(self, v: bool) -> Result<i32, E> {
            Ok(if v { 1 } else { 0 })
        }

        fn visit_i64<E>(self, v: i64) -> Result<i32, E> {
            Ok(if v != 0 { 1 } else { 0 })
        }

        fn visit_u64<E>(self, v: u64) -> Result<i32, E> {
            Ok(if v != 0 { 1 } else { 0 })
        }
    }

    deserializer.deserialize_any(BoolOrIntVisitor)
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
struct ChannelExportRow {
    source_id: String,
    source_name: String,
    source_url: String,
    channel_id: String,
    channel_name: String,
    #[serde(deserialize_with = "deserialize_bool_or_i32")]
    is_favorite: i32,
    #[serde(deserialize_with = "deserialize_bool_or_i32")]
    is_hidden: i32,
    position: Option<i64>,
    custom_icon: Option<String>,
    custom_name: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
struct ChannelDataExport {
    version: u32,
    exported_at: String,
    channels: Vec<ChannelExportRow>,
}

#[tauri::command]
async fn export_channel_data(state: tauri::State<'_, AppState>) -> Result<ChannelDataExport, String> {
    let conn = state.db.lock().await;

    let mut stmt = conn.prepare(
        "SELECT
            c.source_id,
            COALESCE(s.name, '') AS source_name,
            COALESCE(s.url, '')  AS source_url,
            c.id                 AS channel_id,
            c.name               AS channel_name,
            COALESCE(cu.is_favorite, 0) AS is_favorite,
            COALESCE(cu.is_hidden,   0) AS is_hidden,
            co.position,
            cu.custom_icon,
            cu.custom_name
         FROM channels c
         LEFT JOIN sources s ON c.source_id = s.id
         LEFT JOIN channel_user_settings cu
               ON  cu.source_id  = c.source_id
               AND cu.channel_id = c.id
         LEFT JOIN channel_orders co
               ON  co.source_id  = c.source_id
               AND co.channel_id = c.id
         ORDER BY s.name, co.position, c.id",
    ).map_err(|e| e.to_string())?;

    let rows = stmt.query_map([], |row| {
        Ok(ChannelExportRow {
            source_id:    row.get(0)?,
            source_name:  row.get(1)?,
            source_url:   row.get(2)?,
            channel_id:   row.get(3)?,
            channel_name: row.get(4)?,
            is_favorite:  row.get(5)?,
            is_hidden:    row.get(6)?,
            position:     row.get(7)?,
            custom_icon:  row.get(8)?,
            custom_name:  row.get(9)?,
        })
    }).map_err(|e| e.to_string())?;

    let mut channels: Vec<ChannelExportRow> = Vec::new();
    for row in rows.flatten() { channels.push(row); }

    let exported_at: String = conn
        .query_row("SELECT datetime('now', 'localtime')", [], |r| r.get(0))
        .unwrap_or_default();

    Ok(ChannelDataExport {
        version: 1,
        exported_at,
        channels,
    })
}

fn apply_channel_user_setting_selective(
    tx: &rusqlite::Transaction<'_>,
    source_id: &str,
    channel_id: &str,
    is_fav: i32,
    is_hid: i32,
    trimmed_icon: Option<&str>,
    custom_name: Option<&str>,
    options: &RestoreOptions,
) -> Result<(), rusqlite::Error> {
    let fav_flag = if options.favorite_channels { 1 } else { 0 };
    let data_flag = if options.channel_data { 1 } else { 0 };
    let logo_flag = if options.logo_urls { 1 } else { 0 };

    if fav_flag == 0 && data_flag == 0 && logo_flag == 0 {
        return Ok(());
    }

    let ins_fav = if options.favorite_channels { is_fav } else { 0 };
    let ins_hid = if options.channel_data { is_hid } else { 0 };
    let ins_icon = if options.logo_urls { trimmed_icon } else { None };
    let ins_name = if options.channel_data { custom_name } else { None };

    if ins_fav == 0 && ins_hid == 0 && ins_icon.is_none() && ins_name.is_none() {
        tx.execute(
            "UPDATE channel_user_settings
             SET is_favorite = CASE WHEN ?3 = 1 THEN 0 ELSE is_favorite END,
                 is_hidden   = CASE WHEN ?4 = 1 THEN 0 ELSE is_hidden END,
                 custom_icon = CASE WHEN ?5 = 1 THEN NULL ELSE custom_icon END,
                 custom_name = CASE WHEN ?4 = 1 THEN NULL ELSE custom_name END
             WHERE source_id = ?1 AND channel_id = ?2",
            params![source_id, channel_id, fav_flag, data_flag, logo_flag],
        )?;
    } else {
        tx.execute(
            "INSERT INTO channel_user_settings
                (source_id, channel_id, is_favorite, is_hidden, custom_icon, custom_name)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(source_id, channel_id) DO UPDATE SET
                is_favorite = CASE WHEN ?7 = 1 THEN excluded.is_favorite ELSE channel_user_settings.is_favorite END,
                is_hidden   = CASE WHEN ?8 = 1 THEN excluded.is_hidden ELSE channel_user_settings.is_hidden END,
                custom_icon = CASE WHEN ?9 = 1 THEN excluded.custom_icon ELSE channel_user_settings.custom_icon END,
                custom_name = CASE WHEN ?8 = 1 THEN excluded.custom_name ELSE channel_user_settings.custom_name END",
            params![
                source_id,
                channel_id,
                ins_fav,
                ins_hid,
                ins_icon,
                ins_name,
                fav_flag,
                data_flag,
                logo_flag,
            ],
        )?;
    }
    Ok(())
}

pub(crate) fn import_channel_data_into_conn_with_options(
    conn: &mut Connection,
    data: ChannelDataExport,
    options: &RestoreOptions,
) -> Result<(), String> {
    let tx = conn.transaction().map_err(|e| format!("DB tranzakció hiba: {}", e))?;

    let mut imported_icon_urls: Vec<String> = Vec::new();
    for row in data.channels {
        let trimmed_icon = row
            .custom_icon
            .as_deref()
            .map(normalize_logo_url)
            .filter(|s| !s.is_empty());
        if options.logo_urls {
            if let Some(ref url) = trimmed_icon {
                imported_icon_urls.push(url.clone());
            }
        }
        let _ = apply_channel_user_setting_selective(
            &tx,
            &row.source_id,
            &row.channel_id,
            row.is_favorite,
            row.is_hidden,
            trimmed_icon.as_deref(),
            row.custom_name.as_deref(),
            options,
        );

        // Upsert channel_orders (only if position is specified and channel_data is selected)
        if options.channel_data {
            if let Some(pos) = row.position {
                tx.execute(
                    "INSERT INTO channel_orders (source_id, channel_id, position)
                     VALUES (?1, ?2, ?3)
                     ON CONFLICT(source_id, channel_id) DO UPDATE SET
                        position = excluded.position",
                    params![row.source_id, row.channel_id, pos],
                ).ok();
            }
        }
    }

    tx.commit().map_err(|e| format!("Import mentési hiba: {}", e))?;
    if !imported_icon_urls.is_empty() && is_images_db_attached(conn) {
        for url in imported_icon_urls {
            clear_negative_logo_cache_entry(conn, &url);
        }
    }
    Ok(())
}

#[tauri::command]
async fn import_channel_data(
    state: tauri::State<'_, AppState>,
    data: ChannelDataExport,
    options: Option<RestoreOptions>,
) -> Result<(), String> {
    let opts = options.unwrap_or_default();
    let mut conn = state.db.lock().await;
    import_channel_data_into_conn_with_options(&mut conn, data, &opts)
}

// ─────────────────────────────────────────────────────────────────────────────

const TMDB_SECURE_KEY: &str = "tmdb_secure_key";
const LEGACY_TMDB_API_KEY: &str = "tmdb_api_key";

/// Keys that hold secrets or internal bookkeeping and must never be exposed via `get_settings` /
/// `export_settings` or written via `set_setting` / `import_settings`.
pub(crate) fn is_internal_or_protected_setting_key(key: &str) -> bool {
    key == LEGACY_TMDB_API_KEY
        || key.starts_with("trakt_secure_")
        || key.starts_with("tmdb_secure_")
        || key.starts_with("google_secure_")
        || key.starts_with("lng_hash_")
        || key.starts_with("migration_")
        || key.starts_with("update_")
}

pub(crate) fn export_settings_from_conn(conn: &Connection) -> Result<BackupData, String> {
    // Sources
    let mut stmt = conn.prepare(
        "SELECT s.id, s.name, s.url, s.last_downloaded, s.country_code, s.time_offset, s.sort_position,
                (SELECT COUNT(*) FROM channels c WHERE c.source_id = s.id) AS ch_count,
                (SELECT COUNT(*) FROM channel_user_settings cus WHERE cus.source_id = s.id AND cus.is_favorite = 1) AS fav_count,
                (SELECT COUNT(*) FROM channel_user_settings cus WHERE cus.source_id = s.id AND cus.is_hidden = 1) AS hid_count
         FROM sources s
         ORDER BY COALESCE(s.sort_position, s.rowid) ASC"
    ).map_err(|e| e.to_string())?;
    let sources_iter = stmt.query_map([], |row| {
        Ok(Source {
            id: row.get(0)?,
            name: row.get(1)?,
            url: row.get(2)?,
            last_downloaded: row.get(3)?,
            country_code: row.get(4)?,
            time_offset: row.get(5)?,
            sort_position: row.get(6)?,
            channel_count: Some(row.get(7)?),
            favorite_count: Some(row.get(8)?),
            hidden_count: Some(row.get(9)?),
        })
    }).map_err(|e| e.to_string())?;
    let sources: Vec<Source> = sources_iter.flatten().collect();

    // Favorites
    let mut stmt = conn.prepare("SELECT title FROM favorites ORDER BY rowid ASC").map_err(|e| e.to_string())?;
    let fav_iter = stmt.query_map([], |row| row.get::<_, String>(0)).map_err(|e| e.to_string())?;
    let mut favorites = Vec::new();
    for title in fav_iter.flatten() { favorites.push(title); }

    // Channel user settings
    let mut stmt = conn.prepare("SELECT source_id, channel_id, is_favorite, is_hidden, custom_icon, custom_name FROM channel_user_settings").map_err(|e| e.to_string())?;
    let cus_iter = stmt.query_map([], |row| {
        let is_fav: i32 = row.get(2)?;
        let is_hid: i32 = row.get(3)?;
        Ok(ChannelUserSettingExport {
            source_id: row.get(0)?,
            channel_id: row.get(1)?,
            is_favorite: is_fav == 1,
            is_hidden: is_hid == 1,
            custom_icon: row.get(4)?,
            custom_name: row.get(5)?,
        })
    }).map_err(|e| e.to_string())?;
    let mut channel_user_settings = Vec::new();
    for c in cus_iter.flatten() { channel_user_settings.push(c); }

    // Channel orders
    let mut stmt = conn.prepare("SELECT source_id, channel_id, position FROM channel_orders").map_err(|e| e.to_string())?;
    let co_iter = stmt.query_map([], |row| {
        Ok(ChannelOrderExport {
            source_id: row.get(0)?,
            channel_id: row.get(1)?,
            position: row.get(2)?,
        })
    }).map_err(|e| e.to_string())?;
    let mut channel_orders = Vec::new();
    for c in co_iter.flatten() { channel_orders.push(c); }

    // Channel sort presets
    let mut stmt = conn.prepare("SELECT id, name, source_id, channel_order, created_at FROM channel_sort_presets").map_err(|e| e.to_string())?;
    let csp_iter = stmt.query_map([], |row| {
        let order_str: String = row.get(3)?;
        let channel_order: Vec<String> = serde_json::from_str(&order_str).unwrap_or_default();
        Ok(SortPreset {
            id: row.get(0)?,
            name: row.get(1)?,
            source_id: row.get(2)?,
            channel_order,
            created_at: row.get(4)?,
        })
    }).map_err(|e| e.to_string())?;
    let mut channel_sort_presets = Vec::new();
    for p in csp_iter.flatten() { channel_sort_presets.push(p); }

    // Settings (excluding sensitive and internal keys)
    let mut stmt = conn.prepare("SELECT key, value FROM settings").map_err(|e| e.to_string())?;
    let s_iter = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    }).map_err(|e| e.to_string())?;
    let mut settings = HashMap::new();
    for (k, v) in s_iter.flatten() {
        if !is_internal_or_protected_setting_key(&k) {
            settings.insert(k, v);
        }
    }

    let exported_at: String = conn.query_row("SELECT datetime('now', 'localtime')", [], |r| r.get(0)).unwrap_or_default();

    Ok(BackupData {
        version: 1,
        exported_at,
        sources,
        favorites,
        channel_user_settings,
        channel_orders,
        channel_sort_presets,
        settings,
    })
}

#[tauri::command]
async fn export_settings(
    state: tauri::State<'_, AppState>,
    omit_source_urls: Option<bool>,
) -> Result<BackupData, String> {
    let conn = state.db.lock().await;
    let mut backup = export_settings_from_conn(&conn)?;
    if omit_source_urls.unwrap_or(false) {
        backup.sources.clear();
    }
    Ok(backup)
}

#[cfg(test)]
pub(crate) fn import_settings_into_conn(conn: &mut Connection, backup: BackupData) -> Result<(), String> {
    import_settings_into_conn_with_options(conn, backup, &RestoreOptions::default())
}

pub(crate) fn import_settings_into_conn_with_options(
    conn: &mut Connection,
    backup: BackupData,
    options: &RestoreOptions,
) -> Result<(), String> {
    let tx = conn.transaction().map_err(|e| format!("DB tranzakció hiba: {}", e))?;

    // Sources (never copy remote last_downloaded onto a fresh local source with no downloaded channels)
    if options.sources {
        for (idx, s) in backup.sources.into_iter().enumerate() {
            validate_http_url(&s.url)?;
            let sort_pos = s.sort_position.unwrap_or(idx as i64);
            tx.execute(
                "INSERT INTO sources (id, name, url, last_downloaded, country_code, time_offset, sort_position) VALUES (?1, ?2, ?3, NULL, ?4, ?5, ?6)
                 ON CONFLICT(id) DO UPDATE SET
                    name = excluded.name,
                    url = excluded.url,
                    last_downloaded = sources.last_downloaded,
                    country_code = excluded.country_code,
                    time_offset = excluded.time_offset,
                    sort_position = excluded.sort_position,
                    etag = CASE WHEN sources.url != excluded.url THEN NULL ELSE sources.etag END,
                    last_modified = CASE WHEN sources.url != excluded.url THEN NULL ELSE sources.last_modified END",
                params![s.id, s.name, s.url, s.country_code, s.time_offset, sort_pos],
            ).map_err(|e| format!("Forrás importálási hiba: {}", e))?;
        }
    }

    // Favorite programmes
    if options.favorite_programmes {
        tx.execute("DELETE FROM favorites", [])
            .map_err(|e| format!("Kedvencek törlési hiba: {}", e))?;
        let mut fav_stmt = tx
            .prepare_cached(
                "INSERT INTO favorites (title, fav_key, title_norm)
                 VALUES (?1, ?2, NULLIF(?3, ''))
                 ON CONFLICT(fav_key) DO UPDATE SET title = excluded.title, title_norm = excluded.title_norm",
            )
            .map_err(|e| format!("Kedvenc importálási előkészítési hiba: {}", e))?;
        for fav in backup.favorites {
            let (display_title, fk, tn) = compute_fav_key(&fav);
            let effective_key = if fk.is_empty() {
                display_title.to_lowercase()
            } else {
                fk
            };
            fav_stmt
                .execute(params![display_title, effective_key, tn])
                .map_err(|e| format!("Kedvenc importálási hiba: {}", e))?;
        }
    }

    // Channel user settings (column-level selective upsert)
    let mut imported_icon_urls: Vec<String> = Vec::new();
    if options.channel_data || options.logo_urls || options.favorite_channels {
        for cus in backup.channel_user_settings {
            let is_fav = if cus.is_favorite { 1 } else { 0 };
            let is_hid = if cus.is_hidden { 1 } else { 0 };
            let trimmed_icon = cus
                .custom_icon
                .as_deref()
                .map(normalize_logo_url)
                .filter(|s| !s.is_empty());
            if options.logo_urls {
                if let Some(ref url) = trimmed_icon {
                    imported_icon_urls.push(url.clone());
                }
            }
            apply_channel_user_setting_selective(
                &tx,
                &cus.source_id,
                &cus.channel_id,
                is_fav,
                is_hid,
                trimmed_icon.as_deref(),
                cus.custom_name.as_deref(),
                options,
            )
            .map_err(|e| format!("Csatorna beállítás importálási hiba: {}", e))?;
        }
    }

    // Channel orders
    if options.channel_data || options.favorite_channels {
        for co in backup.channel_orders {
            let is_all_fav = co.source_id == "__ALL_FAVORITES__";
            if (is_all_fav && (options.channel_data || options.favorite_channels))
                || (!is_all_fav && options.channel_data)
            {
                tx.execute(
                    "INSERT INTO channel_orders (source_id, channel_id, position)
                     VALUES (?1, ?2, ?3)
                     ON CONFLICT(source_id, channel_id) DO UPDATE SET
                        position = excluded.position",
                    params![co.source_id, co.channel_id, co.position],
                ).map_err(|e| format!("Csatornasorrend importálási hiba: {}", e))?;
            }
        }
    }

    // Channel sort presets
    if options.channel_data && !backup.channel_sort_presets.is_empty() {
        tx.execute("DELETE FROM channel_sort_presets", [])
            .map_err(|e| format!("Rendezési preset törlési hiba: {}", e))?;
        for csp in backup.channel_sort_presets {
            let order_json = serde_json::to_string(&csp.channel_order).unwrap_or_else(|_| "[]".to_string());
            tx.execute(
                "INSERT INTO channel_sort_presets (id, name, source_id, channel_order, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![csp.id, csp.name, csp.source_id, order_json, csp.created_at],
            ).map_err(|e| format!("Rendezési preset importálási hiba: {}", e))?;
        }
    }

    // App settings
    if options.app_settings {
        for (k, v) in backup.settings {
            if is_internal_or_protected_setting_key(&k) {
                continue;
            }
            #[cfg(target_os = "android")]
            if k == "view_layout" {
                continue;
            }
            tx.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![k, v],
            ).map_err(|e| format!("Beállítás importálási hiba: {}", e))?;
        }
    }

    tx.commit().map_err(|e| format!("Import mentési hiba: {}", e))?;
    if !imported_icon_urls.is_empty() && is_images_db_attached(conn) {
        for url in imported_icon_urls {
            clear_negative_logo_cache_entry(conn, &url);
        }
    }
    Ok(())
}

#[tauri::command]
async fn import_settings(
    state: tauri::State<'_, AppState>,
    backup: BackupData,
    options: Option<RestoreOptions>,
) -> Result<(), String> {
    let opts = options.unwrap_or_default();
    let res = {
        let mut conn = state.db.lock().await;
        import_settings_into_conn_with_options(&mut conn, backup, &opts)
    };
    if res.is_ok() {
        state.trakt.invalidate_config_cache();
    }
    res
}

pub(crate) fn get_settings_from_conn(conn: &Connection) -> Result<HashMap<String, String>, String> {
    let mut stmt = conn.prepare("SELECT key, value FROM settings").map_err(|e| e.to_string())?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    }).map_err(|e| e.to_string())?;

    let mut map = HashMap::new();
    for (k, v) in rows.flatten() {
        if !is_internal_or_protected_setting_key(&k) {
            map.insert(k, v);
        }
    }
    Ok(map)
}

#[tauri::command]
async fn get_settings(state: tauri::State<'_, AppState>) -> Result<HashMap<String, String>, String> {
    let conn = state.db.lock().await;
    get_settings_from_conn(&conn)
}

pub(crate) fn set_setting_in_conn(conn: &Connection, key: &str, value: &str) -> Result<(), String> {
    if is_internal_or_protected_setting_key(key) {
        return Err("Tiltott beállítási kulcs".to_string());
    }
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
async fn set_setting(state: tauri::State<'_, AppState>, key: String, value: String) -> Result<(), String> {
    let res = {
        let conn = state.db.lock().await;
        set_setting_in_conn(&conn, &key, &value)
    };
    if res.is_ok() && (key == "trakt_enabled" || key.starts_with("trakt_")) {
        state.trakt.invalidate_config_cache();
    }
    res
}

fn load_language_content_from_conn(conn: &Connection, lang: &str) -> Result<String, String> {
    let normalized = lang.to_lowercase();
    let mut stmt = conn
        .prepare("SELECT content FROM app_languages WHERE lang = ?1")
        .map_err(|e| e.to_string())?;
    let mut rows = stmt
        .query(params![normalized])
        .map_err(|e| e.to_string())?;

    if let Some(row) = rows.next().map_err(|e| e.to_string())? {
        let content: String = row.get(0).map_err(|e| e.to_string())?;
        if !content.trim().is_empty() {
            return Ok(content);
        }
    }

    if let Some(embedded) = get_embedded_language(&normalized) {
        return Ok(embedded.to_string());
    }

    Ok(EMBEDDED_ENGLISH_LNG.to_string())
}

fn extract_app_title(lang_json: &str) -> Option<String> {
    let parsed: serde_json::Value = serde_json::from_str(lang_json).ok()?;
    let title = parsed.get("app_title")?.as_str()?.trim();
    if title.is_empty() {
        None
    } else {
        Some(title.to_string())
    }
}

fn resolve_initial_window_title(conn: &Connection) -> String {
    let lang = conn
        .query_row("SELECT value FROM settings WHERE key = 'language'", [], |r| {
            r.get::<_, String>(0)
        })
        .ok()
        .map(|v| v.trim().to_lowercase())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "hungarian".to_string());

    if let Ok(content) = load_language_content_from_conn(conn, &lang) {
        if let Some(title) = extract_app_title(&content) {
            return title;
        }
    }

    get_embedded_language(&lang)
        .and_then(extract_app_title)
        .or_else(|| extract_app_title(EMBEDDED_ENGLISH_LNG))
        .unwrap_or_else(|| "EPG Viewer".to_string())
}

#[tauri::command]
async fn get_language_content(state: tauri::State<'_, AppState>, lang: String) -> Result<String, String> {
    let conn = state.db.lock().await;
    load_language_content_from_conn(&conn, &lang)
}

#[tauri::command]
async fn save_language_content(state: tauri::State<'_, AppState>, lang: String, content: String) -> Result<(), String> {
    let conn = state.db.lock().await;
    let normalized = lang.to_lowercase();
    conn.execute(
        "INSERT INTO app_languages (lang, content, updated_at) VALUES (?1, ?2, datetime('now', 'localtime'))
         ON CONFLICT(lang) DO UPDATE SET content = excluded.content, updated_at = excluded.updated_at",
        params![normalized, content],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

fn validate_language_json_schema(text: &str) -> Result<(), String> {
    let parsed: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("Érvénytelen JSON: {e}"))?;
    let Some(obj) = parsed.as_object() else {
        return Err("A nyelvi fájlnak JSON objektumnak kell lennie".to_string());
    };
    let known: serde_json::Value = serde_json::from_str(EMBEDDED_ENGLISH_LNG)
        .map_err(|e| format!("Beágyazott szótár hiba: {e}"))?;
    let Some(known_obj) = known.as_object() else {
        return Err("Beágyazott szótár formátumhiba".to_string());
    };
    for (k, v) in obj {
        if !known_obj.contains_key(k) {
            return Err(format!("Ismeretlen szótárkulcs: {k}"));
        }
        let valid_val = match v {
            serde_json::Value::String(_) => true,
            serde_json::Value::Array(arr) => arr.iter().all(|el| el.is_string()),
            _ => false,
        };
        if !valid_val {
            return Err(format!("Érvénytelen értéktípus a(z) {k} kulcsnál"));
        }
    }
    Ok(())
}

#[tauri::command]
async fn download_languages_from_github(state: tauri::State<'_, AppState>) -> Result<HashMap<String, String>, String> {
    const MAX_LANGUAGE_BYTES: usize = 512 * 1024;
    let langs = ["english", "hungarian"];
    let mut downloaded: Vec<(&str, String)> = Vec::with_capacity(langs.len());

    for lang in &langs {
        let url = format!(
            "https://raw.githubusercontent.com/norti/epg-viewer/main/public/languages/{}.lng",
            lang
        );
        let mut resp = state
            .http
            .get(&url)
            .send()
            .await
            .map_err(|e| format!("Letöltési hiba ({url}): {}", e.without_url()))?;
        if !resp.status().is_success() {
            return Err(format!("GitHub letöltés sikertelen ({url}): HTTP {}", resp.status()));
        }
        let mut raw_bytes: Vec<u8> = Vec::new();
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| format!("Válasz olvasási hiba ({url}): {}", e.without_url()))?
        {
            if raw_bytes.len().saturating_add(chunk.len()) > MAX_LANGUAGE_BYTES {
                return Err(format!("A nyelvi fájl túl nagy ({lang}.lng, max 512 KB)"));
            }
            raw_bytes.extend_from_slice(&chunk);
        }
        let text = String::from_utf8(raw_bytes)
            .map_err(|e| format!("Érvénytelen UTF-8 ({lang}.lng): {e}"))?;
        validate_language_json_schema(&text)
            .map_err(|e| format!("Nyelvi fájl sémaellenőrzés sikertelen ({lang}.lng): {e}"))?;
        downloaded.push((lang, text));
    }

    {
        let conn = state.db.lock().await;
        for (lang, text) in &downloaded {
            conn.execute(
                "INSERT INTO app_languages (lang, content, updated_at) VALUES (?1, ?2, datetime('now', 'localtime'))
                 ON CONFLICT(lang) DO UPDATE SET content = excluded.content, updated_at = excluded.updated_at",
                params![lang, text],
            ).map_err(|e| e.to_string())?;
        }
    }

    let mut result = HashMap::new();
    for (lang, text) in downloaded {
        result.insert(lang.to_string(), text);
    }

    Ok(result)
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct TmdbDetails {
    pub tmdb_id: i64,
    pub title: String,
    pub hu_title: Option<String>,
    pub en_title: Option<String>,
    pub original_title: Option<String>,
    pub original_language: Option<String>,
    pub media_type: Option<String>,
    pub poster_path: Option<String>,
    pub backdrop_path: Option<String>,
    pub overview: Option<String>,
    pub vote_average: Option<f64>,
    pub release_date: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct TmdbSearchResultItem {
    pub id: i64,
    pub media_type: String,
    pub title: String,
    pub original_title: Option<String>,
    pub poster_path: Option<String>,
    pub backdrop_path: Option<String>,
    pub overview: Option<String>,
    pub vote_average: Option<f64>,
    pub release_date: Option<String>,
}

#[derive(Deserialize, Debug)]
struct TmdbSearchResponse {
    results: Option<Vec<TmdbRawItem>>,
}

#[derive(Deserialize, Debug)]
struct TmdbRawItem {
    id: i64,
    media_type: Option<String>,
    title: Option<String>,
    name: Option<String>,
    original_title: Option<String>,
    original_name: Option<String>,
    original_language: Option<String>,
    overview: Option<String>,
    poster_path: Option<String>,
    backdrop_path: Option<String>,
    vote_average: Option<f64>,
    release_date: Option<String>,
    first_air_date: Option<String>,
    #[serde(default)]
    translations: Option<TmdbTranslationsResponse>,
    #[serde(default)]
    images: Option<TmdbImagesResponse>,
}

#[derive(Deserialize, Debug)]
struct TmdbImagesResponse {
    posters: Option<Vec<TmdbImageItem>>,
}

#[derive(Deserialize, Debug)]
struct TmdbImageItem {
    file_path: String,
    iso_639_1: Option<String>,
    #[serde(default)]
    vote_average: Option<f64>,
    #[serde(default)]
    vote_count: Option<i64>,
}

#[derive(Deserialize, Debug)]
struct TmdbTranslationsResponse {
    translations: Option<Vec<TmdbTranslationItem>>,
}

#[derive(Deserialize, Debug)]
struct TmdbTranslationItem {
    iso_639_1: String,
    data: Option<TmdbTranslationData>,
}

#[derive(Deserialize, Debug)]
struct TmdbTranslationData {
    title: Option<String>,
    name: Option<String>,
    overview: Option<String>,
}

static RE_TITLE_YEAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*[\(\[\{]\s*(?:19|20)\d{2}\s*[\)\]\}]").unwrap());
static RE_TITLE_TAGS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*[\(\[\{]\s*(?:12|16|18|BA|KN|HD|UHD|FHD|4K|3D|élő|live|ism\.?|premier|új|uj|feliratos|szinkronizált|magyarul beszélő[^)\]\}]*)\s*[\)\]\}]").unwrap());
static RE_TITLE_HU_SEASON: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*[-–—:]?\s*(?:első|második|harmadik|negyedik|ötödik|hatodik|hetedik|nyolcadik|kilencedik|tizedik)\s+évad.*$").unwrap());
static RE_TITLE_EP1: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*[-–—:]\s*(?:s\d+(?:e\d+)?|\d+[\.:]?\s*(?:rész|évad|epizód)|season\s*\d+|episode\s*\d+|ep\.\s*\d+).*$").unwrap());
static RE_TITLE_EP2: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s+(?:s\d+e\d+|\d+[\.:]?\s*(?:rész|évad|epizód)|season\s*\d+|episode\s*\d+|ep\.\s*\d+).*$").unwrap());
static RE_TITLE_ROMAN_PART: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*(?:[-–—:]\s*)?\b(?:[IVXLCDM]+)\.?\s*(?:rész|évad|epizód).*$").unwrap());
static RE_TITLE_SLASH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*(?:[-–—:]\s*)?\b(?:[IVXLCDM]+|\d+)\.?\s*/\s*\d+[\.:]?(?:\s*(?:rész|évad|epizód))?.*$").unwrap());
static RE_TITLE_TAIL_PAREN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*[\(\[\{][^\(\)\[\]\{\}]*[\)\]\}]\s*$").unwrap());
static RE_YEAR_HINT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\(\[]\s*((?:19|20)\d{2})\s*[\)\]]").unwrap());

pub(crate) fn clean_title(title: &str) -> String {
    use std::borrow::Cow;
    let normalized_nbsp;
    let trimmed_base: &str = if title.contains('\u{a0}') {
        normalized_nbsp = title.replace('\u{a0}', " ");
        normalized_nbsp.trim()
    } else {
        title.trim()
    };

    let mut s: Cow<'_, str> = Cow::Borrowed(trimmed_base);

    // 1. Remove year in parentheses / brackets e.g. (1999), [2021]
    if let Cow::Owned(next) = RE_TITLE_YEAR.replace_all(&s, "") {
        s = Cow::Owned(next);
    }

    // 2. Remove rating and tech tags e.g. (12), (16), (18), (HD), (élő), (ism.), etc.
    if let Cow::Owned(next) = RE_TITLE_TAGS.replace_all(&s, "") {
        s = Cow::Owned(next);
    }

    // 3. Remove written-out Hungarian season names e.g. " - Második évad"
    if let Cow::Owned(next) = RE_TITLE_HU_SEASON.replace(&s, "") {
        if next.trim().len() >= 2 {
            s = Cow::Owned(next);
        }
    }

    // 4. Remove episode / season patterns with delimiter or explicit keyword
    if let Cow::Owned(next) = RE_TITLE_EP1.replace(&s, "") {
        if next.trim().len() >= 2 {
            s = Cow::Owned(next);
        }
    }
    if let Cow::Owned(next) = RE_TITLE_EP2.replace(&s, "") {
        if next.trim().len() >= 2 {
            s = Cow::Owned(next);
        }
    }

    // 5. Roman numeral season/part WITH explicit keyword only
    if let Cow::Owned(next) = RE_TITLE_ROMAN_PART.replace(&s, "") {
        if next.trim().len() >= 2 {
            s = Cow::Owned(next);
        }
    }

    // 6. Season / episode slash numbering
    if let Cow::Owned(next) = RE_TITLE_SLASH.replace(&s, "") {
        if next.trim().len() >= 2 {
            s = Cow::Owned(next);
        }
    }

    // 7. Remove trailing generic parenthesis/bracket tag if it still exists at the end
    if let Cow::Owned(next) = RE_TITLE_TAIL_PAREN.replace(&s, "") {
        if next.trim().len() >= 2 {
            s = Cow::Owned(next);
        }
    }

    // 8. Remove trailing punctuation: dashes, colons, dots, slashes, commas
    let end_trimmed = s.trim_end_matches(|c: char| {
        c.is_whitespace() || matches!(c, '-' | '–' | '—' | ':' | ',' | '.' | '/' | '\\')
    });
    if end_trimmed.len() != s.len() {
        s = Cow::Owned(end_trimmed.to_string());
    }

    // 9. Collapse multiple spaces
    if let Cow::Owned(next) = RE_SPACES.replace_all(&s, " ") {
        s = Cow::Owned(next);
    }

    let final_trimmed = s.trim();
    if final_trimmed.len() < 2 {
        title.trim().to_string()
    } else if final_trimmed.len() == s.len() {
        s.into_owned()
    } else {
        final_trimmed.to_string()
    }
}

// Extract a 4-digit year from parentheses/brackets in a raw EPG title, e.g. "Film (2018)" → Some(2018).
// Called BEFORE clean_title() so the year is not yet stripped.
pub(crate) fn extract_year_hint(raw_title: &str) -> Option<u32> {
    RE_YEAR_HINT
        .captures(raw_title)?
        .get(1)?
        .as_str()
        .parse::<u32>()
        .ok()
}

/// D-06 Option C: Canonical favorite key preserving Hungarian diacritics & 4-digit year hints,
/// while stripping rating/tech tags and season/episode suffixes.
/// Guarantee: equal `fav_key` implies equal `title_norm` (`normalise_for_match(&clean_title(...))`).
pub(crate) fn compute_fav_key(raw_title: &str) -> (String, String, String) {
    let display_title = raw_title.replace('\u{a0}', " ").trim().to_string();
    let cleaned = clean_title(&display_title);
    let title_norm = normalise_for_match(&cleaned);
    let year = extract_year_hint(&display_title);
    let base_lc = RE_SPACES.replace_all(&cleaned, " ").trim().to_lowercase();
    let fav_key = match year {
        Some(y) if !base_lc.is_empty() => format!("{base_lc} ({y})"),
        _ => base_lc,
    };
    (display_title, fav_key, title_norm)
}

/// Normalizes punctuation delimiters (`:`, `-`, `–`, `—`, `.`, `/`, `;`, `,`) into spaces for
/// a fallback TMDB search when the literal query returns no hits (e.g. EPG uses `3: ` while
/// TMDB indexes `3. - `, or `:` interferes with TMDB's search tokenizer).
/// Returns `None` if the normalized string is empty or identical to the trimmed input.
pub(crate) fn tmdb_punctuation_fallback_query(query: &str) -> Option<String> {
    let replaced: String = query
        .chars()
        .map(|c| match c {
            ':' | '-' | '–' | '—' | '.' | '/' | ';' | ',' => ' ',
            _ => c,
        })
        .collect();
    let collapsed = RE_SPACES.replace_all(replaced.trim(), " ").to_string();
    if collapsed.is_empty() || collapsed == query.trim() {
        None
    } else {
        Some(collapsed)
    }
}

/// Picks the best localized poster for `target_lang` when `images.posters` is present on `raw_item`.
/// If TMDB's root `poster_path` is already tagged with the requested primary language, it is kept;
/// otherwise, if posters explicitly tagged for `target_lang` exist, the highest-voted one is chosen.
/// Falls back to `raw_item.poster_path` when no matching localized poster exists.
fn pick_localized_poster(raw_item: &TmdbRawItem, target_lang: &str) -> Option<String> {
    let target_iso = target_lang
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();

    if !target_iso.is_empty() {
        if let Some(posters) = raw_item.images.as_ref().and_then(|imgs| imgs.posters.as_ref()) {
            let matching: Vec<&TmdbImageItem> = posters
                .iter()
                .filter(|p| {
                    p.iso_639_1
                        .as_deref()
                        .is_some_and(|code| code.eq_ignore_ascii_case(&target_iso))
                        && !p.file_path.trim().is_empty()
                })
                .collect();

            if !matching.is_empty() {
                if let Some(ref root_poster) = raw_item.poster_path {
                    if matching.iter().any(|p| &p.file_path == root_poster) {
                        return Some(root_poster.clone());
                    }
                }
                if let Some(best) = matching.into_iter().max_by(|a, b| {
                    a.vote_count
                        .unwrap_or(0)
                        .cmp(&b.vote_count.unwrap_or(0))
                        .then_with(|| {
                            a.vote_average
                                .unwrap_or(0.0)
                                .partial_cmp(&b.vote_average.unwrap_or(0.0))
                                .unwrap_or(std::cmp::Ordering::Equal)
                        })
                }) {
                    return Some(best.file_path.clone());
                }
            }
        }
    }

    raw_item.poster_path.clone()
}

fn fold_diacritic(c: char) -> &'static str {
    match c {
        'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'Á' | 'À' | 'Â' | 'Ä' | 'Ã' | 'Å' => "a",
        'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' | 'Ë' => "e",
        'í' | 'ì' | 'î' | 'ï' | 'Í' | 'Ì' | 'Î' | 'Ï' => "i",
        'ó' | 'ò' | 'ô' | 'ö' | 'ő' | 'õ' | 'ø' | 'Ó' | 'Ò' | 'Ô' | 'Ö' | 'Ő' | 'Õ' | 'Ø' => "o",
        'ú' | 'ù' | 'û' | 'ü' | 'ű' | 'Ú' | 'Ù' | 'Û' | 'Ü' | 'Ű' => "u",
        'ç' | 'č' | 'ć' | 'Ç' | 'Č' | 'Ć' => "c",
        'ñ' | 'ň' | 'ń' | 'Ñ' | 'Ň' | 'Ń' => "n",
        'ý' | 'ÿ' | 'Ý' | 'Ÿ' => "y",
        'ž' | 'ź' | 'ż' | 'Ž' | 'Ź' | 'Ż' => "z",
        'š' | 'ś' | 'ş' | 'Š' | 'Ś' | 'Ş' => "s",
        'ř' | 'ŕ' | 'Ř' | 'Ŕ' => "r",
        'ď' | 'đ' | 'Ď' | 'Đ' => "d",
        'ť' | 'ţ' | 'Ť' | 'Ţ' => "t",
        'ł' | 'ľ' | 'ĺ' | 'Ł' | 'Ľ' | 'Ĺ' => "l",
        'ß' => "ss",
        _ => "",
    }
}

// Lowercase + fold diacritics + keep only alphanumeric chars and spaces, then collapse whitespace.
pub fn normalise_for_match(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = true;
    for c in s.chars() {
        let folded = fold_diacritic(c);
        if !folded.is_empty() {
            out.push_str(folded);
            prev_space = false;
        } else if c.is_alphanumeric() {
            for lc in c.to_lowercase() {
                out.push(lc);
            }
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim().to_string()
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            let is_leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
            if is_leap { 29 } else { 28 }
        }
        _ => 0,
    }
}

pub fn xmltv_to_epoch(ts: &str) -> Option<i64> {
    let trimmed = ts.trim();
    if trimmed.len() < 12 {
        return None;
    }
    let digits_end = trimmed
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(trimmed.len());
    let dt_part = &trimmed[..digits_end];
    if dt_part.len() < 12 {
        return None;
    }

    let y: i64 = dt_part.get(0..4)?.parse().ok()?;
    let m: i64 = dt_part.get(4..6)?.parse().ok()?;
    let d: i64 = dt_part.get(6..8)?.parse().ok()?;
    let h: i64 = dt_part.get(8..10)?.parse().ok()?;
    let min: i64 = dt_part.get(10..12)?.parse().ok()?;
    let sec: i64 = if dt_part.len() >= 14 {
        dt_part.get(12..14)?.parse().ok()?
    } else {
        0
    };

    let max_d = days_in_month(y, m);
    if max_d == 0 || !(1..=max_d).contains(&d) || h > 23 || min > 59 || sec > 60 {
        return None;
    }

    let mut tz_offset_secs: i64 = 0;
    let rest = trimmed[digits_end..].trim();
    if !rest.is_empty() && !rest.eq_ignore_ascii_case("Z") {
        let sign = if rest.starts_with('-') {
            -1
        } else if rest.starts_with('+') {
            1
        } else {
            0
        };
        if sign != 0 {
            let tz_digits: String = rest[1..].chars().filter(|c| c.is_ascii_digit()).collect();
            if tz_digits.len() >= 4 {
                let tz_h: i64 = tz_digits[0..2].parse().ok()?;
                let tz_m: i64 = tz_digits[2..4].parse().ok()?;
                if tz_h > 23 || tz_m > 59 {
                    return None;
                }
                tz_offset_secs = sign * (tz_h * 3600 + tz_m * 60);
            } else if tz_digits.len() >= 2 {
                let tz_h: i64 = tz_digits[0..2].parse().ok()?;
                if tz_h > 23 {
                    return None;
                }
                tz_offset_secs = sign * (tz_h * 3600);
            }
        }
    }

    let days = days_from_civil(y, m, d);
    Some(days * 86400 + h * 3600 + min * 60 + sec - tz_offset_secs)
}

// Score how well a TMDB candidate title matches the cleaned query.
// Returns a value in roughly [0.0, 1.5]; higher is better.
fn tmdb_title_score_norm(
    nq: &str,
    cand_title: &str,
    cand_orig: Option<&str>,
    year_hint: Option<u32>,
    cand_year: Option<u32>,
) -> f64 {
    let nc = normalise_for_match(cand_title);
    let no = cand_orig.map(normalise_for_match);

    let jaccard = |a: &str, b: &str| -> f64 {
        if a.is_empty() && b.is_empty() { return 1.0; }
        if a.is_empty() || b.is_empty() { return 0.0; }
        let ta: std::collections::HashSet<&str> = a.split_whitespace().collect();
        let tb: std::collections::HashSet<&str> = b.split_whitespace().collect();
        let inter = ta.intersection(&tb).count() as f64;
        let denom = ta.len().max(tb.len()) as f64;
        inter / denom
    };

    let mut score = jaccard(nq, &nc);
    let jaro = strsim::jaro_winkler(nq, &nc);
    score = score.max(jaro * 0.9);

    if let Some(ref no_str) = no {
        score = score.max(jaccard(nq, no_str));
        let jaro_orig = strsim::jaro_winkler(nq, no_str);
        score = score.max(jaro_orig * 0.9);
    }

    // Bonus: exact substring match (query inside title or vice versa)
    if !nq.is_empty() && !nc.is_empty() && (nc.contains(nq) || nq.contains(nc.as_str())) {
        score += 0.2;
    } else if let Some(ref no_str) = no {
        if !nq.is_empty() && !no_str.is_empty() && (no_str.contains(nq) || nq.contains(no_str.as_str())) {
            score += 0.2;
        }
    }

    // Year hint bonus/penalty for franchise disambiguation
    if let Some(hint) = year_hint {
        if let Some(cy) = cand_year {
            if cy == hint {
                score += 0.5;
            } else {
                score -= 0.3;
            }
        }
        // No penalty when candidate has no year (don't penalise old uncatalogued entries)
    }

    score
}

// Compute similarity score between normalized query title and a TMDB candidate.
// Returns a value in roughly [0.0, 1.5]; higher is better.
pub(crate) fn tmdb_title_score(
    query: &str,
    cand_title: &str,
    cand_orig: Option<&str>,
    year_hint: Option<u32>,
    cand_year: Option<u32>,
) -> f64 {
    let nq = normalise_for_match(query);
    tmdb_title_score_norm(&nq, cand_title, cand_orig, year_hint, cand_year)
}

// Pick the best movie/tv candidate from a list by title similarity.
// Tie-breaks by original TMDB relevance order (position).
fn best_tmdb_match(
    candidates: Vec<TmdbRawItem>,
    clean_query: &str,
    year_hint: Option<u32>,
) -> Option<TmdbRawItem> {
    let nq = normalise_for_match(clean_query);
    let scored: Vec<(usize, f64, TmdbRawItem)> = candidates
        .into_iter()
        .enumerate()
        .filter(|(_, item)| matches!(item.media_type.as_deref(), Some("movie") | Some("tv")))
        .map(|(pos, item)| {
            let cand_title = item.title.as_deref()
                .or(item.name.as_deref())
                .unwrap_or("");
            let cand_orig = item.original_title.as_deref()
                .or(item.original_name.as_deref());
            let cand_year: Option<u32> = item.release_date.as_deref()
                .or(item.first_air_date.as_deref())
                .and_then(|d| d.get(..4))
                .and_then(|y| y.parse().ok());
            let s = tmdb_title_score_norm(&nq, cand_title, cand_orig, year_hint, cand_year);
            (pos, s, item)
        })
        .collect();

    // Best score wins; tie-break by lowest position (TMDB relevance order)
    scored.into_iter().max_by(|a, b| {
        a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal)
            .then(b.0.cmp(&a.0)) // lower position wins on tie
    }).map(|(_, _, item)| item)
}

fn is_tmdb_v4_key(key: &str) -> bool {
    key.starts_with("eyJ") || key.len() > 40
}

pub(crate) fn apply_tmdb_auth(req: reqwest::RequestBuilder, api_key: &str) -> reqwest::RequestBuilder {
    if is_tmdb_v4_key(api_key) {
        req.header("Authorization", format!("Bearer {}", api_key))
    } else {
        req.query(&[("api_key", api_key)])
    }
}

fn build_tmdb_search_req(
    state: &AppState,
    api_key: &str,
    query: &str,
    lang: &str,
) -> reqwest::RequestBuilder {
    let req = state.http.get(format!("{}/search/multi", state.tmdb.base))
        .header("Accept", "application/json")
        .query(&[("query", query), ("language", lang), ("include_adult", "false")]);
    apply_tmdb_auth(req, api_key)
}

/// Why a TMDB request failed. Only a successful (2xx) answer may ever be turned into cache rows;
/// every `TmdbError` must leave the cache untouched (a transient 429/5xx must not become a permanent "not found").
#[derive(Debug, Clone)]
pub(crate) enum TmdbError {
    Unauthorized,
    NotFound,
    RateLimited,
    Transient(String),
}

impl TmdbError {
    fn into_user_message(self, context: &str) -> String {
        match self {
            TmdbError::Unauthorized => "ERR_TMDB_INVALID_KEY: Érvénytelen TMDB API kulcs / Invalid TMDB API key".to_string(),
            TmdbError::NotFound => format!("{}: nem található (404)", context),
            TmdbError::RateLimited => format!("{}: TMDB sebességkorlát (429), próbáld később", context),
            TmdbError::Transient(m) => format!("{}: {}", context, m),
        }
    }
}

const TMDB_MAX_RATE_LIMIT_RETRIES: u32 = 2;
const TMDB_MAX_SERVER_RETRIES: u32 = 1;
const TMDB_MAX_RETRY_AFTER_SECS: u64 = 10;
/// Automatic "no match" rows are searched again after this many days. Manual rows never expire.
const TMDB_NEGATIVE_TTL_DAYS: i64 = 7;

static RE_API_KEY_PARAM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)([?&]api_key=)[^&\s]+").unwrap());

fn redact_tmdb_error(raw: &str) -> String {
    RE_API_KEY_PARAM.replace_all(raw, "${1}***").into_owned()
}

/// Sends a TMDB GET (rebuilt via `make_req` for every attempt) and returns the body of a 2xx answer.
///  * 401 -> `Unauthorized`, 404 -> `NotFound` (no retry)
///  * 429 -> waits `Retry-After` (capped), at most `TMDB_MAX_RATE_LIMIT_RETRIES` retries, then `RateLimited`
///  * 5xx / network error -> one retry after `state.tmdb.retry_delay`, then `Transient`
///
/// The concurrency permit is held for the whole call (including waits) but never together with the DB lock.
pub(crate) async fn tmdb_get_text<F>(
    state: &AppState,
    flight_key: &str,
    make_req: F,
) -> Result<String, TmdbError>
where
    F: Fn() -> reqwest::RequestBuilder,
{
    trakt::client::single_flight_shared(&state.tmdb.http_inflight, flight_key, || async {
        let _permit = state
            .tmdb
            .sem
            .acquire()
            .await
            .map_err(|_| TmdbError::Transient("TMDB limiter closed".to_string()))?;

        let mut attempt: u32 = 0;
        loop {
            state.stats.tmdb_net.fetch_add(1, Ordering::Relaxed);
            match make_req().send().await {
                Ok(resp) => {
                    let status = resp.status();
                    if status.is_success() {
                        return resp
                            .text()
                            .await
                            .map_err(|e| TmdbError::Transient(redact_tmdb_error(&e.without_url().to_string())));
                    }
                    match status.as_u16() {
                        401 => return Err(TmdbError::Unauthorized),
                        404 => return Err(TmdbError::NotFound),
                        429 => {
                            state.stats.tmdb_429.fetch_add(1, Ordering::Relaxed);
                            if attempt >= TMDB_MAX_RATE_LIMIT_RETRIES {
                                return Err(TmdbError::RateLimited);
                            }
                            let wait_secs = resp
                                .headers()
                                .get(reqwest::header::RETRY_AFTER)
                                .and_then(|v| v.to_str().ok())
                                .and_then(|s| s.trim().parse::<u64>().ok())
                                .unwrap_or(1)
                                .min(TMDB_MAX_RETRY_AFTER_SECS);
                            tokio::time::sleep(std::time::Duration::from_secs(wait_secs)).await;
                        }
                        s if s >= 500 => {
                            if attempt >= TMDB_MAX_SERVER_RETRIES {
                                return Err(TmdbError::Transient(format!("HTTP {}", s)));
                            }
                            tokio::time::sleep(state.tmdb.retry_delay).await;
                        }
                        s => return Err(TmdbError::Transient(format!("HTTP {}", s))),
                    }
                }
                Err(e) => {
                    if attempt >= TMDB_MAX_SERVER_RETRIES {
                        return Err(TmdbError::Transient(redact_tmdb_error(&e.without_url().to_string())));
                    }
                    tokio::time::sleep(state.tmdb.retry_delay).await;
                }
            }
            attempt += 1;
        }
    })
    .await
}

/// `search/multi` -> raw candidates. Any failure (HTTP or unparsable 2xx body) is an `Err`, never an empty list.
async fn tmdb_search_items(
    state: &AppState,
    api_key: &str,
    query: &str,
    lang: &str,
) -> Result<Vec<TmdbRawItem>, String> {
    let flight_key = format!("search:{}:{}", lang, query);
    let text = tmdb_get_text(state, &flight_key, || build_tmdb_search_req(state, api_key, query, lang))
        .await
        .map_err(|e| e.into_user_message("TMDB keresési hiba"))?;
    let parsed: TmdbSearchResponse =
        serde_json::from_str(&text).map_err(|e| format!("TMDB JSON hiba: {}", e))?;
    Ok(parsed.results.unwrap_or_default())
}

/// The user's own "this title is NOT that item" marker (clear_tmdb_match). Never expires.
fn store_manual_none(conn: &Connection, cache_key: &str, lang: &str) -> rusqlite::Result<usize> {
    conn.execute(
        "INSERT OR REPLACE INTO tmdb_cache (query_title, lang, media_type, is_manual, updated_at) VALUES (?1, ?2, 'none', 1, datetime('now', 'localtime'))",
        params![cache_key, lang],
    )
}

/// "Clear TMDB cache": manual matches and the user's "not this title" markers survive.
pub(crate) fn clear_automatic_tmdb_cache(conn: &Connection) -> rusqlite::Result<usize> {
    conn.execute("DELETE FROM tmdb_cache WHERE is_manual = 0", [])
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn save_tmdb_api_key_with_store(
    conn: &Connection,
    store: &dyn trakt::secret::SecretStore,
    api_key: &str,
) -> Result<(), String> {
    let clean_key = api_key.trim();
    if clean_key.is_empty() {
        conn.execute(
            "DELETE FROM settings WHERE key IN (?1, ?2)",
            params![TMDB_SECURE_KEY, LEGACY_TMDB_API_KEY],
        )
        .map_err(|e| e.to_string())?;
    } else {
        let blob = trakt::secret::protect_str(store, clean_key)?;
        conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![TMDB_SECURE_KEY, blob],
        )
        .map_err(|e| e.to_string())?;
        conn.execute(
            "DELETE FROM settings WHERE key = ?1",
            params![LEGACY_TMDB_API_KEY],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn load_tmdb_api_key_with_store(
    conn: &Connection,
    store: &dyn trakt::secret::SecretStore,
) -> Option<String> {
    let blob: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            params![TMDB_SECURE_KEY],
            |row| row.get(0),
        )
        .ok();
    blob.and_then(|b| {
        if b.trim().is_empty() {
            return None;
        }
        trakt::secret::unprotect_str(store, &b)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    })
}

/// Migrates any legacy plaintext `tmdb_api_key` in `settings` to DPAPI-encrypted `tmdb_secure_key`
/// and deletes the plaintext row.
pub(crate) fn migrate_plaintext_tmdb_api_key(
    conn: &mut Connection,
    store: &dyn trakt::secret::SecretStore,
) -> Result<(), String> {
    let legacy: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            params![LEGACY_TMDB_API_KEY],
            |r| r.get(0),
        )
        .ok();
    let Some(raw_key) = legacy else {
        return Ok(());
    };

    let has_secure: bool = conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            params![TMDB_SECURE_KEY],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .map(|v| !v.trim().is_empty())
        .unwrap_or(false);

    let clean = raw_key.trim();
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    if !has_secure && !clean.is_empty() {
        let blob = trakt::secret::protect_str(store, clean)?;
        tx.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![TMDB_SECURE_KEY, blob],
        )
        .map_err(|e| e.to_string())?;
    }
    tx.execute(
        "DELETE FROM settings WHERE key = ?1",
        params![LEGACY_TMDB_API_KEY],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}

pub(crate) async fn get_tmdb_api_key_from_state(state: &AppState) -> Option<String> {
    {
        let r = state.tmdb.api_key_cache.read().await;
        if let Some(ref cached) = *r {
            return cached.as_ref().map(|z| z.as_str().to_string());
        }
    }

    // Read encrypted blob on RO pool without holding state.db, then decrypt off async workers.
    let blob: Option<String> = state
        .run_ro(|conn| {
            Ok(conn
                .query_row(
                    "SELECT value FROM settings WHERE key = ?1",
                    params![TMDB_SECURE_KEY],
                    |row| row.get::<_, String>(0),
                )
                .ok()
                .filter(|b| !b.trim().is_empty()))
        })
        .await
        .ok()
        .flatten();

    let loaded = match blob {
        Some(b) => tokio::task::spawn_blocking(move || {
            let store = trakt::secret::default_secret_store();
            trakt::secret::unprotect_str(store.as_ref(), &b)
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .await
        .ok()
        .flatten(),
        None => None,
    };

    let mut w = state.tmdb.api_key_cache.write().await;
    *w = Some(loaded.clone().map(zeroize::Zeroizing::new));
    loaded
}

#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
struct TmdbApiKeyStatus {
    configured: bool,
    masked: String,
}

fn mask_api_key(key: &str) -> String {
    let trimmed = key.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 4 {
        "••••••••".to_string()
    } else {
        let tail: String = chars[chars.len() - 4..].iter().collect();
        format!("••••••••{}", tail)
    }
}

#[tauri::command]
async fn get_tmdb_api_key_status(state: tauri::State<'_, AppState>) -> Result<TmdbApiKeyStatus, String> {
    let key_opt = get_tmdb_api_key_from_state(state.inner()).await;
    match key_opt {
        Some(k) if !k.trim().is_empty() => Ok(TmdbApiKeyStatus {
            configured: true,
            masked: mask_api_key(&k),
        }),
        _ => Ok(TmdbApiKeyStatus {
            configured: false,
            masked: String::new(),
        }),
    }
}

#[tauri::command]
async fn get_tmdb_api_key(state: tauri::State<'_, AppState>) -> Result<Option<String>, String> {
    Ok(get_tmdb_api_key_from_state(state.inner()).await)
}

#[tauri::command]
async fn set_tmdb_api_key(state: tauri::State<'_, AppState>, api_key: String) -> Result<(), String> {
    let clean = api_key.trim().to_string();
    let encrypted_blob: Option<String> = if clean.is_empty() {
        None
    } else {
        let key_to_protect = clean.clone();
        let blob = tokio::task::spawn_blocking(move || {
            let store = trakt::secret::default_secret_store();
            trakt::secret::protect_str(store.as_ref(), &key_to_protect)
        })
        .await
        .map_err(|e| format!("Titkosítási szálhiba: {}", e))??;
        Some(blob)
    };
    {
        let conn = state.db.lock().await;
        match encrypted_blob {
            None => {
                conn.execute(
                    "DELETE FROM settings WHERE key IN (?1, ?2)",
                    params![TMDB_SECURE_KEY, LEGACY_TMDB_API_KEY],
                )
                .map_err(|e| e.to_string())?;
            }
            Some(ref blob) => {
                conn.execute(
                    "INSERT INTO settings (key, value) VALUES (?1, ?2)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    params![TMDB_SECURE_KEY, blob],
                )
                .map_err(|e| e.to_string())?;
                conn.execute(
                    "DELETE FROM settings WHERE key = ?1",
                    params![LEGACY_TMDB_API_KEY],
                )
                .map_err(|e| e.to_string())?;
            }
        }
    }
    let mut w = state.tmdb.api_key_cache.write().await;
    *w = Some(if clean.is_empty() {
        None
    } else {
        Some(zeroize::Zeroizing::new(clean))
    });
    Ok(())
}

#[tauri::command]
async fn clear_tmdb_cache(state: tauri::State<'_, AppState>) -> Result<(), String> {
    let conn = state.db.lock().await;
    clear_automatic_tmdb_cache(&conn).map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
async fn test_tmdb_api_key(state: tauri::State<'_, AppState>, api_key: String) -> Result<bool, String> {
    let input_key = api_key.trim();
    let resolved_key: String = if input_key.is_empty() {
        return Ok(false);
    } else if input_key.starts_with("••••••••") {
        match get_tmdb_api_key_from_state(state.inner()).await {
            Some(k) if !k.trim().is_empty() => k,
            _ => return Ok(false),
        }
    } else {
        input_key.to_string()
    };
    let req = apply_tmdb_auth(
        state.http.get(format!("{}/authentication", state.tmdb.base))
            .header("Accept", "application/json"),
        &resolved_key,
    );

    match req.send().await {
        Ok(resp) => {
            let status = resp.status();
            if status.is_success() {
                Ok(true)
            } else if matches!(status.as_u16(), 401 | 403) {
                Ok(false)
            } else {
                Err(format!("TMDB szerverhiba (HTTP {})", status.as_u16()))
            }
        }
        Err(e) => Err(format!("Hálózati hiba: {}", redact_tmdb_error(&e.without_url().to_string()))),
    }
}

#[tauri::command]
async fn get_tmdb_details(state: tauri::State<'_, AppState>, title: String, lang: Option<String>) -> Result<Option<TmdbDetails>, String> {
    get_tmdb_details_inner(state.inner(), title, lang).await
}

pub(crate) fn tmdb_cache_query_key(raw_title: &str) -> (String, Option<u32>, String) {
    let year_hint = extract_year_hint(raw_title);
    let clean = clean_title(raw_title);
    let cache_key = if clean.is_empty() {
        raw_title.trim().to_string()
    } else if let Some(y) = year_hint {
        format!("{clean} ({y})")
    } else {
        clean.clone()
    };
    (clean, year_hint, cache_key)
}

pub(crate) async fn get_tmdb_details_inner(
    state: &AppState,
    title: String,
    lang: Option<String>,
) -> Result<Option<TmdbDetails>, String> {
    // Extract year hint from raw title BEFORE cleaning strips it (used for scoring & cache key)
    let (clean, year_hint, cache_key) = tmdb_cache_query_key(&title);
    if clean.is_empty() {
        return Ok(None);
    }

    let target_lang = lang.unwrap_or_else(|| "hu-HU".to_string());
    let flight_key = format!("search:{}:{}", target_lang, cache_key);

    trakt::client::single_flight(&state.tmdb.cache_inflight, &flight_key, |_waited| async move {
        // 1. Check local cache on RO pool (CONC-07)
        let ro_cache_key = cache_key.clone();
        let ro_target_lang = target_lang.clone();
        let cached = state
            .run_ro(move |conn| {
                let row = conn.query_row(
                    "SELECT tmdb_id, media_type, title, hu_title, en_title, original_title, original_language, poster_path, backdrop_path, overview, vote_average, release_date,
                            (media_type = 'none' AND is_manual = 0 AND updated_at < datetime('now', 'localtime', ?3)) AS stale_negative
                     FROM tmdb_cache WHERE query_title = ?1 AND lang = ?2",
                    params![ro_cache_key, ro_target_lang, format!("-{} days", TMDB_NEGATIVE_TTL_DAYS)],
                    |row| {
                        let tmdb_id: Option<i64> = row.get(0)?;
                        let media_type: Option<String> = row.get(1)?;
                        let title: Option<String> = row.get(2)?;
                        let hu_title: Option<String> = row.get(3)?;
                        let en_title: Option<String> = row.get(4)?;
                        let original_title: Option<String> = row.get(5)?;
                        let original_language: Option<String> = row.get(6)?;
                        let poster_path: Option<String> = row.get(7)?;
                        let backdrop_path: Option<String> = row.get(8)?;
                        let overview: Option<String> = row.get(9)?;
                        let vote_average: Option<f64> = row.get(10)?;
                        let release_date: Option<String> = row.get(11)?;
                        let stale_negative: Option<i64> = row.get(12)?;
                        Ok((tmdb_id, media_type, title, hu_title, en_title, original_title, original_language, poster_path, backdrop_path, overview, vote_average, release_date, stale_negative))
                    }
                ).ok();
                Ok(row)
            })
            .await
            .ok()
            .flatten();

        if let Some((tmdb_id, media_type, title, hu_title, en_title, original_title, original_language, poster_path, backdrop_path, overview, vote_average, release_date, stale_negative)) = cached {
            let is_negative = media_type.as_deref() == Some("none") || tmdb_id.is_none();
            // An automatic negative older than TMDB_NEGATIVE_TTL_DAYS is searched again.
            // Manual rows (the user's "not this title" marker included) never expire.
            let expired_negative = is_negative && stale_negative.unwrap_or(0) == 1;
            if !expired_negative {
                state.stats.tmdb_cache_hit.fetch_add(1, Ordering::Relaxed);
                if is_negative {
                    return Ok(None);
                }
                return Ok(Some(TmdbDetails {
                    tmdb_id: tmdb_id.unwrap_or(0),
                    title: title.unwrap_or_else(|| clean.clone()),
                    hu_title,
                    en_title,
                    original_title,
                    original_language,
                    media_type,
                    poster_path,
                    backdrop_path,
                    overview,
                    vote_average,
                    release_date,
                }));
            }
        }

        // 1b. Sibling-language lookup on RO pool (CONC-07)
        let sib_cache_key = cache_key.clone();
        let sib_target_lang = target_lang.clone();
        let sibling: Option<(Option<i64>, Option<String>, i64)> = state
            .run_ro(move |conn| {
                let row = conn
                    .query_row(
                        "SELECT tmdb_id, media_type, is_manual
                         FROM tmdb_cache
                         WHERE query_title = ?1 AND lang != ?2
                           AND ((media_type = 'none' AND is_manual = 1)
                                OR (tmdb_id IS NOT NULL AND media_type IN ('movie', 'tv')))
                         ORDER BY is_manual DESC, updated_at DESC
                         LIMIT 1",
                        params![sib_cache_key, sib_target_lang],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .ok();
                Ok(row)
            })
            .await
            .ok()
            .flatten();

        let positive_sibling: Option<(i64, String, bool)> = match sibling {
            Some((_, Some(ref mt), sib_manual)) if mt == "none" && sib_manual != 0 => {
                state.stats.tmdb_cache_hit.fetch_add(1, Ordering::Relaxed);
                return Ok(None);
            }
            Some((Some(tid), Some(mt), sib_manual)) => Some((tid, mt, sib_manual != 0)),
            _ => None,
        };

        if let Some((tid, mt, is_manual)) = positive_sibling {
            match get_tmdb_by_id_inner(state, tid, &mt, &target_lang, Some(&cache_key), false, is_manual).await {
                Ok(details) => return Ok(Some(details)),
                Err(_) if get_tmdb_api_key_from_state(state).await.is_none() => return Ok(None),
                Err(err) => return Err(err),
            }
        }

        // 2. Retrieve TMDB API key from settings
        let api_key = match get_tmdb_api_key_from_state(state).await {
            Some(k) => k,
            _ => return Ok(None),
        };

        // 3. Search. A failed request is an Err and is NEVER cached; only a successful answer with no
        //    acceptable candidate becomes an (expiring) negative row.
        let search_res = tmdb_search_items(state, &api_key, &clean, &target_lang).await?;

        // Pick best-matching movie/tv candidate instead of blindly taking the first result
        let mut matched_item = best_tmdb_match(search_res, &clean, year_hint);

        // Retry with punctuation delimiters (':', '-', '.', etc.) replaced by spaces when literal search fails
        let punct_fallback = tmdb_punctuation_fallback_query(&clean);
        if matched_item.is_none() {
            if let Some(ref norm_q) = punct_fallback {
                let norm_res = tmdb_search_items(state, &api_key, norm_q, &target_lang).await?;
                matched_item = best_tmdb_match(norm_res, &clean, year_hint);
            }
        }

        if matched_item.is_none() && target_lang != "en-US" {
            let fallback = tmdb_search_items(state, &api_key, &clean, "en-US").await?;
            matched_item = best_tmdb_match(fallback, &clean, year_hint);
            if matched_item.is_none() {
                if let Some(ref norm_q) = punct_fallback {
                    let norm_fallback = tmdb_search_items(state, &api_key, norm_q, "en-US").await?;
                    matched_item = best_tmdb_match(norm_fallback, &clean, year_hint);
                }
            }
        }

        let item = match matched_item {
            Some(it) => it,
            None => {
                let conn = state.db.lock().await;
                conn.execute(
                    "INSERT INTO tmdb_cache (query_title, lang, media_type, is_manual, updated_at)
                     VALUES (?1, ?2, 'none', 0, datetime('now', 'localtime'))
                     ON CONFLICT(query_title, lang) DO UPDATE SET
                        tmdb_id = NULL,
                        media_type = 'none',
                        is_manual = 0,
                        updated_at = excluded.updated_at
                     WHERE tmdb_cache.is_manual = 0",
                    params![cache_key, target_lang],
                ).ok();
                return Ok(None);
            }
        };

        let details = fetch_tmdb_item_details(
            state,
            item,
            &cache_key,
            &clean,
            &target_lang,
            &api_key,
            false,
        ).await?;

        Ok(Some(details))
    })
    .await
}

/// Builds `TmdbDetails` from a raw TMDB item (+ translations) and stores it under `cache_key`.
///  * `fallback_title` is only used when TMDB returns no title; it is deliberately separate from the cache key.
///  * `is_manual` marks a row written by the user's own match (set_tmdb_match).
///  * If the translations request failed, the partial details are still returned (the UI can show them)
///    but nothing is cached, so the next lookup tries again instead of keeping incomplete data forever.
async fn fetch_tmdb_item_details(
    state: &AppState,
    mut item: TmdbRawItem,
    cache_key: &str,
    fallback_title: &str,
    target_lang: &str,
    api_key: &str,
    is_manual: bool,
) -> Result<TmdbDetails, String> {
    let tmdb_id = item.id;
    let media_type = item.media_type.take().unwrap_or_else(|| "movie".to_string());
    let display_title = item.title.clone().or_else(|| item.name.clone()).unwrap_or_else(|| fallback_title.to_string());
    let orig_title = item.original_title.clone().or_else(|| item.original_name.clone());
    let rel_date = item.release_date.clone().or_else(|| item.first_air_date.clone());

    let mut hu_title: Option<String> = None;
    let mut en_title: Option<String> = None;
    let mut hu_overview: Option<String> = None;
    let mut en_overview: Option<String> = None;
    let mut translations_complete = true;

    // An English-original item searched in Hungarian already carries everything /translations would add:
    // the Hungarian title/overview come from the hu-HU search hit, the English title is the original one.
    // (Other combinations still need the translations: e.g. a hu title for an en-US search.)
    let translations_redundant = item.translations.is_none()
        && item.original_language.as_deref() == Some("en")
        && target_lang.starts_with("hu");

    let trans_data_opt = if let Some(embedded) = item.translations.take() {
        Some(embedded)
    } else if translations_redundant {
        None
    } else {
        let trans_url = format!("{}/{}/{}/translations", state.tmdb.base, media_type, tmdb_id);
        let trans_key = format!("translations:{}:{}", media_type, tmdb_id);
        match tmdb_get_text(state, &trans_key, || {
            apply_tmdb_auth(
                state.http.get(&trans_url).header("Accept", "application/json"),
                api_key,
            )
        })
        .await
        {
            Ok(text) => match serde_json::from_str::<TmdbTranslationsResponse>(&text) {
                Ok(parsed) => Some(parsed),
                Err(_) => {
                    translations_complete = false;
                    None
                }
            },
            Err(TmdbError::Unauthorized) => {
                return Err(TmdbError::Unauthorized.into_user_message("TMDB"));
            }
            Err(_) => {
                translations_complete = false;
                None
            }
        }
    };

    if let Some(trans_data) = trans_data_opt {
        if let Some(translations) = trans_data.translations {
            for t in translations {
                if t.iso_639_1 == "hu" {
                    if let Some(d) = t.data {
                        let t_title = d.title.or(d.name).filter(|s| !s.trim().is_empty());
                        if t_title.is_some() {
                            hu_title = t_title;
                        }
                        let t_over = d.overview.filter(|s| !s.trim().is_empty());
                        if t_over.is_some() {
                            hu_overview = t_over;
                        }
                    }
                } else if t.iso_639_1 == "en" {
                    if let Some(d) = t.data {
                        let t_title = d.title.or(d.name).filter(|s| !s.trim().is_empty());
                        if t_title.is_some() {
                            en_title = t_title;
                        }
                        let t_over = d.overview.filter(|s| !s.trim().is_empty());
                        if t_over.is_some() {
                            en_overview = t_over;
                        }
                    }
                }
            }
        }
    }

    if hu_title.is_none() && target_lang.starts_with("hu") {
        hu_title = Some(display_title.clone());
    }
    if en_title.is_none() {
        if target_lang.starts_with("en") {
            en_title = Some(display_title.clone());
        } else {
            en_title = orig_title.clone();
        }
    }

    // Both language overviews go into the row, so a UI language switch needs no request.
    // The search hit's overview is in the *target* language; use it where the translations did not provide one.
    let search_overview = item.overview.clone().filter(|s| !s.trim().is_empty());
    let hu_overview_col = hu_overview
        .clone()
        .or_else(|| search_overview.clone().filter(|_| target_lang.starts_with("hu")));
    let en_overview_col = en_overview
        .clone()
        .or_else(|| search_overview.clone().filter(|_| target_lang.starts_with("en")));

    let final_overview = if target_lang.starts_with("hu") {
        hu_overview.or(search_overview)
    } else if target_lang.starts_with("en") {
        search_overview.or(en_overview)
    } else {
        search_overview
    };

    let details = TmdbDetails {
        tmdb_id,
        title: display_title,
        hu_title,
        en_title,
        original_title: orig_title,
        original_language: item.original_language,
        media_type: Some(media_type),
        poster_path: item.poster_path,
        backdrop_path: item.backdrop_path,
        overview: final_overview,
        vote_average: item.vote_average,
        release_date: rel_date,
    };

    if !translations_complete {
        return Ok(details);
    }

    let conn = state.db.lock().await;
    write_tmdb_row(&conn, cache_key, target_lang, &details, &hu_overview_col, &en_overview_col, is_manual)
        .map_err(|e| e.to_string())?;

    Ok(details)
}

fn write_tmdb_row(
    conn: &Connection,
    cache_key: &str,
    lang: &str,
    details: &TmdbDetails,
    hu_overview: &Option<String>,
    en_overview: &Option<String>,
    is_manual: bool,
) -> rusqlite::Result<usize> {
    conn.execute(
        "INSERT INTO tmdb_cache (
            query_title, lang, tmdb_id, media_type, title, hu_title, en_title, original_title,
            original_language, poster_path, backdrop_path, overview, vote_average, release_date, is_manual,
            hu_overview, en_overview, updated_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, datetime('now', 'localtime'))
        ON CONFLICT(query_title, lang) DO UPDATE SET
            tmdb_id = excluded.tmdb_id,
            media_type = excluded.media_type,
            title = excluded.title,
            hu_title = excluded.hu_title,
            en_title = excluded.en_title,
            original_title = excluded.original_title,
            original_language = excluded.original_language,
            poster_path = excluded.poster_path,
            backdrop_path = excluded.backdrop_path,
            overview = excluded.overview,
            vote_average = excluded.vote_average,
            release_date = excluded.release_date,
            is_manual = excluded.is_manual,
            hu_overview = excluded.hu_overview,
            en_overview = excluded.en_overview,
            updated_at = excluded.updated_at
        WHERE tmdb_cache.is_manual = 0 OR excluded.is_manual = 1",
        params![
            cache_key,
            lang,
            details.tmdb_id,
            details.media_type,
            details.title,
            details.hu_title,
            details.en_title,
            details.original_title,
            details.original_language,
            details.poster_path,
            details.backdrop_path,
            details.overview,
            details.vote_average,
            details.release_date,
            is_manual as i64,
            hu_overview,
            en_overview,
        ],
    )
}

/// Lazy refresh of old automatic id rows (rating, poster, overview change over time). Runs after a sync,
/// outside the read path, and touches at most `limit` rows per call. Manual rows and title mappings
/// (`query_title` without the `~id:` prefix) are never refreshed automatically.
pub(crate) async fn refresh_stale_tmdb(state: &AppState, limit: usize) -> usize {
    if get_tmdb_api_key_from_state(state).await.is_none() {
        return 0;
    }
    let stale: Vec<(i64, String, String)> = {
        let conn = state.db.lock().await;
        let Ok(mut stmt) = conn.prepare(
            "SELECT tmdb_id, media_type, lang FROM tmdb_cache
             WHERE is_manual = 0 AND query_title LIKE '~id:%' AND tmdb_id IS NOT NULL
               AND media_type IN ('tv', 'movie')
               AND updated_at < datetime('now', 'localtime', CASE media_type WHEN 'movie' THEN '-90 days' ELSE '-30 days' END)
             ORDER BY updated_at ASC
             LIMIT ?1",
        ) else {
            return 0;
        };
        let Ok(mapped) = stmt.query_map(params![limit as i64], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))) else {
            return 0;
        };
        mapped.flatten().collect()
    };

    let mut refreshed = 0;
    for (tmdb_id, media_type, lang) in stale {
        if get_tmdb_by_id(state, tmdb_id, &media_type, &lang, None, true).await.is_ok() {
            refreshed += 1;
        }
    }
    refreshed
}

pub async fn get_tmdb_by_id(
    state: &AppState,
    tmdb_id: i64,
    media_type: &str,
    lang: &str,
    cache_key_override: Option<&str>,
    force_refresh: bool,
) -> Result<TmdbDetails, String> {
    get_tmdb_by_id_inner(state, tmdb_id, media_type, lang, cache_key_override, force_refresh, false).await
}

/// `cache_key_override`: the title key of a title -> item mapping (set_tmdb_match / language switch).
/// Without it the row is stored under an id-only key (`~id:<type>:<id>`): title-keyed rows are
/// *mappings* the matcher reads, and two items sharing a title (a film and a series, a remake)
/// would otherwise collide on the (query_title, lang) primary key and never be cached.
/// `mark_manual`: the row is the user's own choice and is protected from cache clearing / expiry.
async fn get_tmdb_by_id_inner(
    state: &AppState,
    tmdb_id: i64,
    media_type: &str,
    lang: &str,
    cache_key_override: Option<&str>,
    force_refresh: bool,
    mark_manual: bool,
) -> Result<TmdbDetails, String> {
    let flight_key = format!("id:{}:{}:{}", media_type, tmdb_id, lang);
    trakt::client::single_flight(&state.tmdb.cache_inflight, &flight_key, |waited| async move {
        let effective_force = if waited && !mark_manual {
            false
        } else {
            force_refresh
        };
        if !effective_force {
            let key_opt = cache_key_override.map(str::to_string);
            let mt_owned = media_type.to_string();
            let lang_owned = lang.to_string();
            let ro_lookup: Option<(TmdbDetails, Option<String>, Option<String>, bool)> = state
                .run_ro(move |conn| {
                    let cached = if let Some(ref key) = key_opt {
                        conn.query_row(
                            "SELECT tmdb_id, media_type, title, hu_title, en_title, original_title, original_language, poster_path, backdrop_path, overview, vote_average, release_date
                             FROM tmdb_cache WHERE query_title = ?1 AND lang = ?2",
                            params![key, lang_owned],
                            |row| {
                                Ok((
                                    row.get::<_, Option<i64>>(0)?,
                                    row.get::<_, Option<String>>(1)?,
                                    row.get::<_, Option<String>>(2)?,
                                    row.get::<_, Option<String>>(3)?,
                                    row.get::<_, Option<String>>(4)?,
                                    row.get::<_, Option<String>>(5)?,
                                    row.get::<_, Option<String>>(6)?,
                                    row.get::<_, Option<String>>(7)?,
                                    row.get::<_, Option<String>>(8)?,
                                    row.get::<_, Option<String>>(9)?,
                                    row.get::<_, Option<f64>>(10)?,
                                    row.get::<_, Option<String>>(11)?,
                                ))
                            },
                        )
                        .ok()
                    } else {
                        None
                    };

                    if let Some((Some(cached_id), media, title, hu_title, en_title, original_title, original_language, poster_path, backdrop_path, overview, vote_average, release_date)) = cached {
                        if media.as_deref() == Some(mt_owned.as_str()) && cached_id == tmdb_id {
                            return Ok(Some((
                                TmdbDetails {
                                    tmdb_id: cached_id,
                                    title: title.unwrap_or_default(),
                                    hu_title,
                                    en_title,
                                    original_title,
                                    original_language,
                                    media_type: media,
                                    poster_path,
                                    backdrop_path,
                                    overview,
                                    vote_average,
                                    release_date,
                                },
                                None,
                                None,
                                false,
                            )));
                        }
                    }

                    let same_lang_row = conn
                        .query_row(
                            "SELECT tmdb_id, media_type, title, hu_title, en_title, original_title, original_language, poster_path, backdrop_path, overview, vote_average, release_date, hu_overview, en_overview
                             FROM tmdb_cache
                             WHERE tmdb_id = ?1 AND media_type = ?2 AND lang = ?3
                             ORDER BY updated_at DESC
                             LIMIT 1",
                            params![tmdb_id, mt_owned, lang_owned],
                            |row| {
                                Ok((
                                    row.get::<_, Option<i64>>(0)?,
                                    row.get::<_, Option<String>>(1)?,
                                    row.get::<_, Option<String>>(2)?,
                                    row.get::<_, Option<String>>(3)?,
                                    row.get::<_, Option<String>>(4)?,
                                    row.get::<_, Option<String>>(5)?,
                                    row.get::<_, Option<String>>(6)?,
                                    row.get::<_, Option<String>>(7)?,
                                    row.get::<_, Option<String>>(8)?,
                                    row.get::<_, Option<String>>(9)?,
                                    row.get::<_, Option<f64>>(10)?,
                                    row.get::<_, Option<String>>(11)?,
                                    row.get::<_, Option<String>>(12)?,
                                    row.get::<_, Option<String>>(13)?,
                                ))
                            },
                        )
                        .ok();

                    if let Some((Some(cached_id), media, title, hu_title, en_title, original_title, original_language, poster_path, backdrop_path, overview, vote_average, release_date, hu_over, en_over)) = same_lang_row {
                        if media.as_deref() == Some(mt_owned.as_str()) && cached_id == tmdb_id {
                            return Ok(Some((
                                TmdbDetails {
                                    tmdb_id: cached_id,
                                    title: title.unwrap_or_default(),
                                    hu_title,
                                    en_title,
                                    original_title,
                                    original_language,
                                    media_type: media,
                                    poster_path,
                                    backdrop_path,
                                    overview,
                                    vote_average,
                                    release_date,
                                },
                                hu_over,
                                en_over,
                                true,
                            )));
                        }
                    }

                    Ok(None)
                })
                .await
                .ok()
                .flatten();

            if let Some((details, hu_over, en_over, needs_alias_write)) = ro_lookup {
                if needs_alias_write {
                    if let Some(key) = cache_key_override {
                        let conn = state.db.lock().await;
                        let _ = write_tmdb_row(&conn, key, lang, &details, &hu_over, &en_over, mark_manual);
                    }
                }
                state.stats.tmdb_cache_hit.fetch_add(1, Ordering::Relaxed);
                return Ok(details);
            }
        }

        let api_key = match get_tmdb_api_key_from_state(state).await {
            Some(k) => k,
            _ => return Err("ERR_TMDB_KEY_MISSING: TMDB API kulcs nincs beállítva / TMDB API key is not configured".to_string()),
        };

        let details_url = format!("{}/{}/{}", state.tmdb.base, media_type, tmdb_id);
        let http_key = format!("id:{}:{}:{}", media_type, tmdb_id, lang);
        let lang_iso = lang
            .split(['-', '_'])
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let include_image_lang = if lang_iso.is_empty() {
            "null".to_string()
        } else {
            format!("{},null", lang_iso)
        };
        let text = tmdb_get_text(state, &http_key, || {
            apply_tmdb_auth(
                state.http.get(&details_url)
                    .header("Accept", "application/json")
                    .query(&[
                        ("language", lang),
                        ("append_to_response", "translations,images"),
                        ("include_image_language", include_image_lang.as_str()),
                    ]),
                &api_key,
            )
        })
        .await
        .map_err(|e| e.into_user_message("TMDB lekérési hiba"))?;

        let mut raw_item: TmdbRawItem = serde_json::from_str(&text).map_err(|e| format!("JSON hiba: {}", e))?;
        raw_item.media_type = Some(media_type.to_string());
        raw_item.poster_path = pick_localized_poster(&raw_item, lang);

        let fallback_title = raw_item
            .title
            .clone()
            .or_else(|| raw_item.name.clone())
            .unwrap_or_default();
        let cache_key = match cache_key_override {
            Some(k) => k.to_string(),
            None => format!("~id:{}:{}", media_type, tmdb_id),
        };

        fetch_tmdb_item_details(
            state,
            raw_item,
            &cache_key,
            &fallback_title,
            lang,
            &api_key,
            mark_manual,
        )
        .await
    })
    .await
}

#[tauri::command]
async fn get_tmdb_details_for_lang(state: tauri::State<'_, AppState>, 
    tmdb_id: i64,
    media_type: String,
    lang: String,
    query_title: String,
) -> Result<TmdbDetails, String> {
    let (_, _, cache_key) = tmdb_cache_query_key(&query_title);
    let key_opt = if cache_key.is_empty() { None } else { Some(cache_key.as_str()) };

    get_tmdb_by_id(state.inner(), tmdb_id, &media_type, &lang, key_opt, false).await
}

pub(crate) async fn search_tmdb_inner(
    state: &AppState,
    query: String,
    lang: Option<String>,
) -> Result<Vec<TmdbSearchResultItem>, String> {
    let q = query.trim().to_string();
    if q.is_empty() {
        return Ok(Vec::new());
    }

    let target_lang = lang.unwrap_or_else(|| "hu-HU".to_string());

    let api_key = match get_tmdb_api_key_from_state(state).await {
        Some(k) => k,
        _ => return Err("ERR_TMDB_KEY_MISSING: TMDB API kulcs nincs beállítva / TMDB API key is not configured".to_string()),
    };

    let mut results = tmdb_search_items(state, &api_key, &q, &target_lang).await?;

    // If no results and clean_title(q) differs from q, try searching with clean_title
    let cleaned = clean_title(&q);
    if results.is_empty() && !cleaned.is_empty() && cleaned != q {
        results = tmdb_search_items(state, &api_key, &cleaned, &target_lang).await?;
    }

    // Retry with punctuation delimiters (':', '-', '.', etc.) replaced by spaces when literal search fails
    let query_term = if !cleaned.is_empty() { &cleaned } else { &q };
    let punct_fallback = tmdb_punctuation_fallback_query(query_term);
    if results.is_empty() {
        if let Some(ref norm_q) = punct_fallback {
            results = tmdb_search_items(state, &api_key, norm_q, &target_lang).await?;
        }
    }

    // Fallback to en-US if still empty and language was not en-US
    if results.is_empty() && target_lang != "en-US" {
        results = tmdb_search_items(state, &api_key, query_term, "en-US").await?;
        if results.is_empty() {
            if let Some(ref norm_q) = punct_fallback {
                results = tmdb_search_items(state, &api_key, norm_q, "en-US").await?;
            }
        }
    }

    let mut items = Vec::new();
    for it in results {
        let mtype = match it.media_type.as_deref() {
            Some("movie") => "movie".to_string(),
            Some("tv") => "tv".to_string(),
            _ => continue,
        };

        let title = it.title.clone().or_else(|| it.name.clone()).unwrap_or_default();
        let orig_title = it.original_title.clone().or_else(|| it.original_name.clone());
        let rel_date = it.release_date.clone().or_else(|| it.first_air_date.clone());

        items.push(TmdbSearchResultItem {
            id: it.id,
            media_type: mtype,
            title,
            original_title: orig_title,
            poster_path: it.poster_path,
            backdrop_path: it.backdrop_path,
            overview: it.overview,
            vote_average: it.vote_average,
            release_date: rel_date,
        });
    }

    Ok(items)
}

#[tauri::command]
async fn search_tmdb(state: tauri::State<'_, AppState>, query: String, lang: Option<String>) -> Result<Vec<TmdbSearchResultItem>, String> {
    search_tmdb_inner(state.inner(), query, lang).await
}

#[tauri::command]
async fn set_tmdb_match(state: tauri::State<'_, AppState>, 
    app: tauri::AppHandle,
    query_title: String,
    tmdb_id: i64,
    media_type: String,
    lang: Option<String>,
) -> Result<TmdbDetails, String> {
    let (_, _, cache_key) = tmdb_cache_query_key(&query_title);
    if cache_key.is_empty() {
        return Err("A megadott cím érvénytelen / Invalid title".to_string());
    }

    let target_lang = lang.unwrap_or_else(|| "hu-HU".to_string());
    let details = get_tmdb_by_id_inner(state.inner(), tmdb_id, &media_type, &target_lang, Some(&cache_key), true, true).await?;
    {
        let conn = state.db.lock().await;
        // Drop any old automatic rows for other languages on this title, and any other-language
        // automatic rows for the same TMDB item that still carry an identical (potentially copied)
        // poster_path, so switching language immediately after Fix fetches the true localized poster.
        conn.execute(
            "DELETE FROM tmdb_cache WHERE query_title = ?1 AND lang != ?2 AND is_manual = 0",
            params![cache_key, target_lang],
        ).ok();
        if let Some(ref poster) = details.poster_path {
            conn.execute(
                "DELETE FROM tmdb_cache
                 WHERE tmdb_id = ?1 AND media_type = ?2 AND lang != ?3
                   AND is_manual = 0 AND poster_path = ?4",
                params![tmdb_id, media_type, target_lang, poster],
            ).ok();
        }
    }
    trakt::matcher::invalidate_match_cache(state.inner()).await;
    {
        use tauri::Emitter;
        let ver = state.trakt.watchlist_version.load(std::sync::atomic::Ordering::SeqCst);
        let _ = app.emit("trakt-watchlist-changed", ver);
    }
    Ok(details)
}

#[tauri::command]
async fn clear_tmdb_match(state: tauri::State<'_, AppState>, app: tauri::AppHandle, query_title: String, lang: Option<String>) -> Result<(), String> {
    let (_, _, cache_key) = tmdb_cache_query_key(&query_title);
    if cache_key.is_empty() {
        return Ok(());
    }
    let target_lang = lang.unwrap_or_else(|| "hu-HU".to_string());
    {
        let conn = state.db.lock().await;
        store_manual_none(&conn, &cache_key, &target_lang).map_err(|e| e.to_string())?;
    }
    trakt::matcher::invalidate_match_cache(state.inner()).await;
    {
        use tauri::Emitter;
        let ver = state.trakt.watchlist_version.load(std::sync::atomic::Ordering::SeqCst);
        let _ = app.emit("trakt-watchlist-changed", ver);
    }
    Ok(())
}

fn extract_xml_encoding_label(raw: &[u8]) -> Option<String> {
    let head_len = raw.len().min(512);
    let head = String::from_utf8_lossy(&raw[..head_len]);
    let decl_start = head.find("<?xml")?;
    let rest = &head[decl_start..];
    let decl_end = rest.find("?>")?;
    let decl = &rest[..decl_end];
    let lower = decl.to_ascii_lowercase();
    let enc_idx = lower.find("encoding")?;
    let after_enc = decl[enc_idx + "encoding".len()..].trim_start();
    let after_eq = after_enc.strip_prefix('=')?.trim_start();
    let quote = after_eq.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let val_rest = &after_eq[1..];
    let end_quote = val_rest.find(quote)?;
    let label = val_rest[..end_quote].trim();
    if label.is_empty() {
        None
    } else {
        Some(label.to_string())
    }
}

struct TempFileGuard {
    path: std::path::PathBuf,
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

enum DecodeMode {
    Utf8Passthrough,
    Transcode(encoding_rs::Decoder),
}

struct EncodingDecodeReader<R: std::io::Read> {
    inner: R,
    raw_buf: Vec<u8>,
    raw_pos: usize,
    raw_eof: bool,
    flushed: bool,
    out_buf: Vec<u8>,
    out_pos: usize,
    out_len: usize,
    mode: DecodeMode,
}

impl<R: std::io::Read> EncodingDecodeReader<R> {
    fn new(mut inner: R) -> Result<Self, String> {
        let mut init = vec![0u8; 8192];
        let mut total = 0usize;
        while total < 4096 {
            let n = inner
                .read(&mut init[total..])
                .map_err(|e| format!("EPG adatfolyam olvasási hiba: {}", e))?;
            if n == 0 {
                break;
            }
            total += n;
        }
        let raw_eof = total < 4096;
        init.truncate(total);

        let (skip, mode) = if let Some((enc, bom_len)) = encoding_rs::Encoding::for_bom(&init) {
            if enc == encoding_rs::UTF_8 {
                (bom_len, DecodeMode::Utf8Passthrough)
            } else {
                (bom_len, DecodeMode::Transcode(enc.new_decoder()))
            }
        } else if std::str::from_utf8(&init)
            .err()
            .is_none_or(|e| e.error_len().is_none())
        {
            if let Some(label) = extract_xml_encoding_label(&init) {
                if let Some(enc) = encoding_rs::Encoding::for_label(label.as_bytes()) {
                    if enc == encoding_rs::UTF_8 {
                        (0, DecodeMode::Utf8Passthrough)
                    } else {
                        (0, DecodeMode::Transcode(enc.new_decoder()))
                    }
                } else {
                    return Err(format!("Nem támogatott XML karakterkódolás: {}", label));
                }
            } else {
                (0, DecodeMode::Utf8Passthrough)
            }
        } else if let Some(label) = extract_xml_encoding_label(&init) {
            if let Some(enc) = encoding_rs::Encoding::for_label(label.as_bytes()) {
                if enc == encoding_rs::UTF_8 {
                    (0, DecodeMode::Utf8Passthrough)
                } else {
                    (0, DecodeMode::Transcode(enc.new_decoder()))
                }
            } else {
                return Err(format!("Nem támogatott XML karakterkódolás: {}", label));
            }
        } else {
            return Err(
                "UTF8 konverziós hiba: a fájl nem érvényes UTF-8 és nincs felismerhető XML encoding fejléc"
                    .to_string(),
            );
        };

        Ok(Self {
            inner,
            raw_buf: init,
            raw_pos: skip,
            raw_eof,
            flushed: false,
            out_buf: Vec::new(),
            out_pos: 0,
            out_len: 0,
            mode,
        })
    }
}

impl<R: std::io::Read> std::io::Read for EncodingDecodeReader<R> {
    fn read(&mut self, dst: &mut [u8]) -> std::io::Result<usize> {
        if dst.is_empty() {
            return Ok(0);
        }

        match &mut self.mode {
            DecodeMode::Utf8Passthrough => {
                if self.raw_pos < self.raw_buf.len() {
                    let avail = self.raw_buf.len() - self.raw_pos;
                    let n = avail.min(dst.len());
                    dst[..n].copy_from_slice(&self.raw_buf[self.raw_pos..self.raw_pos + n]);
                    self.raw_pos += n;
                    return Ok(n);
                }
                if self.raw_eof {
                    return Ok(0);
                }
                let n = self.inner.read(dst)?;
                if n == 0 {
                    self.raw_eof = true;
                }
                Ok(n)
            }
            DecodeMode::Transcode(decoder) => loop {
                if self.out_pos < self.out_len {
                    let avail = self.out_len - self.out_pos;
                    let n = avail.min(dst.len());
                    dst[..n].copy_from_slice(&self.out_buf[self.out_pos..self.out_pos + n]);
                    self.out_pos += n;
                    return Ok(n);
                }

                if self.flushed {
                    return Ok(0);
                }

                if self.raw_pos >= self.raw_buf.len() {
                    if self.raw_eof {
                        if self.out_buf.len() < 32 {
                            self.out_buf.resize(32, 0);
                        }
                        let (res, _read, written, _err) =
                            decoder.decode_to_utf8(b"", &mut self.out_buf, true);
                        if res == encoding_rs::CoderResult::InputEmpty {
                            self.flushed = true;
                        }
                        self.out_pos = 0;
                        self.out_len = written;
                        if written > 0 {
                            continue;
                        }
                        if self.flushed {
                            return Ok(0);
                        }
                        continue;
                    }
                    if self.raw_buf.len() < 16384 {
                        self.raw_buf.resize(16384, 0);
                    }
                    let n = self.inner.read(&mut self.raw_buf)?;
                    if n == 0 {
                        self.raw_eof = true;
                    }
                    self.raw_pos = 0;
                    self.raw_buf.truncate(n);
                    continue;
                }

                let rem = self.raw_buf.len() - self.raw_pos;
                let needed = rem * 4 + 32;
                if self.out_buf.len() < needed {
                    self.out_buf.resize(needed, 0);
                }
                let (result, read_bytes, written_bytes, _had_errors) = decoder.decode_to_utf8(
                    &self.raw_buf[self.raw_pos..],
                    &mut self.out_buf,
                    self.raw_eof,
                );
                if read_bytes == 0 && written_bytes == 0 && !self.raw_eof {
                    self.raw_buf.copy_within(self.raw_pos.., 0);
                    let target_len = 16384.max(rem + 4096);
                    self.raw_buf.resize(target_len, 0);
                    let n = self.inner.read(&mut self.raw_buf[rem..])?;
                    if n == 0 {
                        self.raw_eof = true;
                    }
                    self.raw_pos = 0;
                    self.raw_buf.truncate(rem + n);
                    continue;
                }
                self.raw_pos += read_bytes;
                if self.raw_eof && result == encoding_rs::CoderResult::InputEmpty {
                    self.flushed = true;
                }
                self.out_pos = 0;
                self.out_len = written_bytes;
                if self.out_len > 0 || self.flushed {
                    continue;
                }
            },
        }
    }
}

#[cfg(test)]
fn decode_xmltv_bytes(bytes: &[u8]) -> Result<String, String> {
    let owned_raw: Vec<u8>;
    let raw: &[u8] = if bytes.len() >= 2 && bytes[0] == 0x1f && bytes[1] == 0x8b {
        let mut decoder = GzDecoder::new(bytes);
        let mut buf = Vec::new();
        decoder
            .read_to_end(&mut buf)
            .map_err(|e| format!("Kitömörítési hiba: {}", e))?;
        owned_raw = buf;
        &owned_raw
    } else {
        bytes
    };

    if let Some((enc, bom_len)) = encoding_rs::Encoding::for_bom(raw) {
        if enc == encoding_rs::UTF_8 {
            if let Ok(s) = std::str::from_utf8(&raw[bom_len..]) {
                return Ok(s.to_string());
            }
        } else {
            let (decoded, _, _) = enc.decode(&raw[bom_len..]);
            return Ok(decoded.into_owned());
        }
    }

    if let Ok(s) = std::str::from_utf8(raw) {
        return Ok(s.to_string());
    }

    if let Some(label) = extract_xml_encoding_label(raw) {
        if let Some(enc) = encoding_rs::Encoding::for_label(label.as_bytes()) {
            let (decoded, _, _) = enc.decode(raw);
            return Ok(decoded.into_owned());
        }
        return Err(format!("Nem támogatott XML karakterkódolás: {}", label));
    }

    Err("UTF8 konverziós hiba: a fájl nem érvényes UTF-8 és nincs felismerhető XML encoding fejléc".to_string())
}

#[cfg(test)]
pub(crate) async fn update_source_epg_inner(
    state: &AppState,
    source_id: &str,
    url: &str,
) -> Result<(), String> {
    update_source_epg_with_app(state, None, source_id, url).await
}

fn emit_epg_import_progress(
    app: Option<&tauri::AppHandle>,
    source_id: &str,
    phase: &str,
    bytes_downloaded: u64,
    bytes_total: Option<u64>,
    programmes_parsed: usize,
) {
    if let Some(handle) = app {
        use tauri::Emitter;
        let _ = handle.emit(
            "epg-import-progress",
            serde_json::json!({
                "sourceId": source_id,
                "phase": phase,
                "bytesDownloaded": bytes_downloaded,
                "bytesTotal": bytes_total,
                "programmesParsed": programmes_parsed,
            }),
        );
    }
}

async fn update_source_epg_with_app(
    state: &AppState,
    app: Option<&tauri::AppHandle>,
    source_id: &str,
    url: &str,
) -> Result<(), String> {
    if url.trim().is_empty() {
        return Err("Az EPG URL címe üres!".to_string());
    }

    // Rewrite github.com raw view URLs to raw.githubusercontent.com to avoid 504 errors.
    let url = {
        let trimmed = url.trim();
        if let Some(rest) = trimmed.strip_prefix("https://github.com/") {
            let parts: Vec<&str> = rest.splitn(4, '/').collect();
            if parts.len() == 4 && parts[2] == "raw" {
                format!("https://raw.githubusercontent.com/{}/{}/{}", parts[0], parts[1], parts[3])
            } else {
                trimmed.to_string()
            }
        } else {
            trimmed.to_string()
        }
    };

    // Read cached HTTP validators + content SHA-256 only if both channels and programmes exist for this source
    let (cached_etag, cached_last_modified, cached_sha256) = {
        let conn = state.db.lock().await;
        let has_data: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM channels WHERE source_id = ?1)
                    AND EXISTS(SELECT 1 FROM programmes WHERE source_id = ?1)",
                params![source_id],
                |r| r.get(0),
            )
            .unwrap_or(false);
        if has_data {
            conn.query_row(
                "SELECT etag, last_modified, content_sha256 FROM sources WHERE id = ?1",
                params![source_id],
                |r| {
                    Ok((
                        r.get::<_, Option<String>>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, Option<String>>(2)?,
                    ))
                },
            )
            .unwrap_or((None, None, None))
        } else {
            (None, None, None)
        }
    };

    let mut req = state.http_epg.get(&url);
    if let Some(ref etag) = cached_etag {
        if !etag.trim().is_empty() {
            req = req.header(reqwest::header::IF_NONE_MATCH, etag.trim());
        }
    }
    if let Some(ref lm) = cached_last_modified {
        if !lm.trim().is_empty() {
            req = req.header(reqwest::header::IF_MODIFIED_SINCE, lm.trim());
        }
    }

    let mut response = req
        .send()
        .await
        .map_err(|e| format!("Hálózati hiba: {}", e))?;

    if response.status() == reqwest::StatusCode::NOT_MODIFIED {
        let conn = state.db.lock().await;
        conn.execute(
            "UPDATE sources SET last_downloaded = datetime('now', 'localtime') WHERE id = ?1",
            params![source_id],
        )
        .ok();
        return Ok(());
    }

    if !response.status().is_success() {
        return Err(format!("A szerver hibakódot adott vissza: {}", response.status()));
    }

    let new_etag = response
        .headers()
        .get(reqwest::header::ETAG)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let new_last_modified = response
        .headers()
        .get(reqwest::header::LAST_MODIFIED)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let bytes_total = response.content_length();

    const MAX_XMLTV_DOWNLOAD_BYTES: u64 = 256 * 1024 * 1024;
    const MAX_XMLTV_DECOMPRESSED_BYTES: u64 = 1536 * 1024 * 1024;
    static TMP_FILE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    struct LimitedReader<R> {
        inner: R,
        remaining: u64,
    }
    impl<R: std::io::Read> std::io::Read for LimitedReader<R> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.remaining == 0 {
                let mut probe = [0u8; 1];
                if self.inner.read(&mut probe)? > 0 {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "XMLTV kicsomagolt méretkorlát túllépve (max 1.5 GB)",
                    ));
                }
                return Ok(0);
            }
            let max_read = (buf.len() as u64).min(self.remaining) as usize;
            let n = self.inner.read(&mut buf[..max_read])?;
            self.remaining -= n as u64;
            Ok(n)
        }
    }

    // Stream response chunks into a temp file on disk (bounded RAM usage for large EPG feeds)
    let tmp_dir = if state.data_dir.as_os_str().is_empty() {
        std::env::temp_dir()
    } else {
        state.data_dir.clone()
    };
    let tmp_seq = TMP_FILE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp_path = tmp_dir.join(format!(
        "epg_import_{}_{}_{}_{}.tmp",
        std::process::id(),
        source_id.chars().filter(|c| c.is_ascii_alphanumeric()).take(16).collect::<String>(),
        trakt::now_epoch_secs(),
        tmp_seq
    ));
    let _tmp_guard = TempFileGuard {
        path: tmp_path.clone(),
    };

    let mut is_gzip = false;
    let mut bytes_downloaded: u64 = 0;
    let downloaded_sha256 = {
        use sha2::{Digest, Sha256};
        use std::io::Write;
        let file = std::fs::File::create(&tmp_path)
            .map_err(|e| format!("Átmeneti fájl létrehozási hiba: {}", e))?;
        let mut writer = std::io::BufWriter::with_capacity(64 * 1024, file);
        let mut hasher = Sha256::new();
        let mut magic = [0u8; 2];
        let mut magic_filled = 0usize;
        let mut last_emit = std::time::Instant::now() - std::time::Duration::from_secs(1);

        loop {
            let chunk_res = tokio::time::timeout(
                std::time::Duration::from_secs(45),
                response.chunk(),
            )
            .await
            .map_err(|_| "Adatfolyam időtúllépés letöltés közben (45s)".to_string())?;

            let Some(chunk) = chunk_res.map_err(|e| format!("Adatolvasási hiba: {}", e))? else {
                break;
            };

            if bytes_downloaded.saturating_add(chunk.len() as u64) > MAX_XMLTV_DOWNLOAD_BYTES {
                return Err("Az EPG fájl meghaladja a maximális méretkorlátot (256 MB)".to_string());
            }

            if magic_filled < 2 {
                let take = (2 - magic_filled).min(chunk.len());
                magic[magic_filled..magic_filled + take].copy_from_slice(&chunk[..take]);
                magic_filled += take;
                if magic_filled == 2 {
                    is_gzip = magic == [0x1f, 0x8b];
                }
            }

            hasher.update(&chunk);
            writer
                .write_all(&chunk)
                .map_err(|e| format!("Átmeneti fájl írási hiba: {}", e))?;
            bytes_downloaded += chunk.len() as u64;

            if last_emit.elapsed() >= std::time::Duration::from_millis(150) {
                emit_epg_import_progress(
                    app,
                    source_id,
                    "downloading",
                    bytes_downloaded,
                    bytes_total,
                    0,
                );
                last_emit = std::time::Instant::now();
            }
        }
        writer
            .flush()
            .map_err(|e| format!("Átmeneti fájl mentési hiba: {}", e))?;
        format!("{:x}", hasher.finalize())
    };

    if cached_sha256.as_deref() == Some(downloaded_sha256.as_str()) {
        drop(_tmp_guard);
        let conn = state.db.lock().await;
        conn.execute(
            "UPDATE sources SET last_downloaded = datetime('now', 'localtime'), etag = ?2, last_modified = ?3 WHERE id = ?1",
            params![source_id, new_etag, new_last_modified],
        )
        .ok();
        return Ok(());
    }

    emit_epg_import_progress(app, source_id, "parsing", bytes_downloaded, bytes_total, 0);

    let parse_path = tmp_path.clone();
    let app_for_parse = app.cloned();
    let source_id_owned = source_id.to_string();
    let (parsed_channels, programmes) = tokio::task::spawn_blocking(move || {
        let file = std::fs::File::open(&parse_path)
            .map_err(|e| format!("Átmeneti fájl megnyitási hiba: {}", e))?;
        let buf_file = std::io::BufReader::with_capacity(64 * 1024, file);
        let mut progress_cb = |count: usize| {
            emit_epg_import_progress(
                app_for_parse.as_ref(),
                &source_id_owned,
                "parsing",
                bytes_downloaded,
                bytes_total,
                count,
            );
        };
        if is_gzip {
            let gz = GzDecoder::new(buf_file);
            let limited = LimitedReader {
                inner: gz,
                remaining: MAX_XMLTV_DECOMPRESSED_BYTES,
            };
            let dec = EncodingDecodeReader::new(limited)?;
            let buf_reader = std::io::BufReader::with_capacity(64 * 1024, dec);
            parse_xmltv_reader(buf_reader, Some(&mut progress_cb))
        } else {
            let limited = LimitedReader {
                inner: buf_file,
                remaining: MAX_XMLTV_DECOMPRESSED_BYTES,
            };
            let dec = EncodingDecodeReader::new(limited)?;
            let buf_reader = std::io::BufReader::with_capacity(64 * 1024, dec);
            parse_xmltv_reader(buf_reader, Some(&mut progress_cb))
        }
    })
    .await
    .map_err(|e| format!("Háttérszál hiba: {}", e))??;

    // Temp file no longer needed once parsing finishes
    drop(_tmp_guard);

    emit_epg_import_progress(
        app,
        source_id,
        "saving",
        bytes_downloaded,
        bytes_total,
        programmes.len(),
    );

    let mut conn = state.db.lock().await;
    run_blocking_in_place(|| -> Result<(), String> {
        let tx = conn.transaction().map_err(|e| format!("DB tranzakció hiba: {}", e))?;

        write_parsed_xmltv_into_tx(&tx, source_id, parsed_channels, programmes)?;

        tx.execute(
            "UPDATE sources SET last_downloaded = datetime('now', 'localtime'), etag = ?2, last_modified = ?3, content_sha256 = ?4 WHERE id = ?1",
            params![source_id, new_etag, new_last_modified, downloaded_sha256],
        )
        .map_err(|e| format!("Forrás frissítési hiba: {}", e))?;

        tx.commit().map_err(|e| format!("Mentési hiba: {}", e))?;
        checkpoint_wal_passive(&conn);
        Ok(())
    })?;
    Ok(())
}

#[tauri::command]
async fn update_source_epg(
    state: tauri::State<'_, AppState>,
    app: tauri::AppHandle,
    source_id: String,
    url: String,
) -> Result<(), String> {
    update_source_epg_with_app(state.inner(), Some(&app), &source_id, &url).await
}

pub(crate) const DUMMY_STOP_SECS: i64 = 1800;
pub(crate) const MAX_REPAIR_SPAN_SECS: i64 = 12 * 3600;

pub(crate) trait RepairableProgramme {
    fn channel_id(&self) -> &str;
    fn start_str(&self) -> &str;
    fn start_ts(&self) -> Option<i64>;
    fn stop_ts(&self) -> Option<i64>;
    fn set_stop(&mut self, stop: String, stop_ts: i64);
}

/// Repairs missing/zero-duration `stop` times and 30-minute scraper placeholder `stop` times
/// within a single source by aligning them to the next programme's `start` on the same channel.
pub(crate) fn repair_source_programmes<T: RepairableProgramme>(programmes: &mut [T]) {
    if programmes.is_empty() {
        return;
    }

    programmes.sort_by(|a, b| {
        a.channel_id()
            .cmp(b.channel_id())
            .then_with(|| a.start_ts().is_none().cmp(&b.start_ts().is_none()))
            .then_with(|| a.start_ts().cmp(&b.start_ts()))
    });

    type ChannelPlan = (usize, usize, usize, usize, Vec<Option<usize>>);
    let mut channel_plans: Vec<ChannelPlan> = Vec::new();
    let mut src_30m: usize = 0;
    let mut src_other: usize = 0;

    let mut start_idx = 0;
    while start_idx < programmes.len() {
        let ch_id = programmes[start_idx].channel_id().to_string();
        let mut end_idx = start_idx + 1;
        while end_idx < programmes.len() && programmes[end_idx].channel_id() == ch_id {
            end_idx += 1;
        }

        let ch_progs = &programmes[start_idx..end_idx];
        let n = ch_progs.len();
        let mut next_idx: Vec<Option<usize>> = vec![None; n];
        let mut next_distinct: Option<usize> = None;
        for i in (0..n).rev() {
            let Some(s) = ch_progs[i].start_ts() else {
                continue;
            };
            if let Some(nd) = next_distinct {
                if ch_progs[nd].start_ts() > Some(s) {
                    next_idx[i] = Some(nd);
                } else {
                    next_idx[i] = next_idx[nd];
                }
            }
            if next_distinct.is_none_or(|nd| ch_progs[nd].start_ts() != Some(s)) {
                next_distinct = Some(i);
            }
        }

        let mut ch_30m: usize = 0;
        let mut ch_other: usize = 0;
        for i in 0..n {
            let (Some(s), Some(e), Some(j)) = (
                ch_progs[i].start_ts(),
                ch_progs[i].stop_ts(),
                next_idx[i],
            ) else {
                continue;
            };
            let Some(ns) = ch_progs[j].start_ts() else {
                continue;
            };
            let dur = e - s;
            if dur <= 0 {
                continue;
            }
            if (ns > e && ns - s <= MAX_REPAIR_SPAN_SECS) || ns < e {
                if dur == DUMMY_STOP_SECS {
                    ch_30m += 1;
                } else {
                    ch_other += 1;
                }
            }
        }

        src_30m += ch_30m;
        src_other += ch_other;
        channel_plans.push((start_idx, end_idx, ch_30m, ch_other, next_idx));
        start_idx = end_idx;
    }

    for (start_idx, end_idx, ch_30m, ch_other, next_idx) in channel_plans {
        let source_is_30m_dummy = src_30m >= 10 && src_30m > src_other.saturating_mul(3);
        let fix_30m_dummy = (ch_30m > ch_other) || (source_is_30m_dummy && ch_30m > 0);
        let ch_progs = &mut programmes[start_idx..end_idx];
        for i in 0..ch_progs.len() {
            let Some(s) = ch_progs[i].start_ts() else {
                continue;
            };
            let Some(j) = next_idx[i] else {
                continue;
            };
            let Some(ns) = ch_progs[j].start_ts() else {
                continue;
            };
            let e_opt = ch_progs[i].stop_ts();
            let should_repair = if e_opt.is_none_or(|e| e <= s) {
                ns - s <= MAX_REPAIR_SPAN_SECS
            } else if fix_30m_dummy && e_opt == Some(s + DUMMY_STOP_SECS) {
                (ns > s + DUMMY_STOP_SECS && ns - s <= MAX_REPAIR_SPAN_SECS)
                    || ns < s + DUMMY_STOP_SECS
            } else {
                false
            };
            if should_repair {
                let next_start_str = ch_progs[j].start_str().to_string();
                ch_progs[i].set_stop(next_start_str, ns);
            }
        }
    }
}

struct ParsedProgramme {
    channel_id: std::sync::Arc<str>,
    start: Box<str>,
    stop: Box<str>,
    title: Box<str>,
    desc: Box<str>,
    title_norm: Box<str>,
    start_ts: Option<i64>,
    stop_ts: Option<i64>,
}

impl RepairableProgramme for ParsedProgramme {
    fn channel_id(&self) -> &str {
        &self.channel_id
    }
    fn start_str(&self) -> &str {
        &self.start
    }
    fn start_ts(&self) -> Option<i64> {
        self.start_ts
    }
    fn stop_ts(&self) -> Option<i64> {
        self.stop_ts
    }
    fn set_stop(&mut self, stop: String, stop_ts: i64) {
        self.stop = stop.into_boxed_str();
        self.stop_ts = Some(stop_ts);
    }
}

enum DedupBucket {
    One(usize),
    Many(Vec<usize>),
}

fn compute_prog_dedup_hash(
    channel_id: &str,
    start_ts: Option<i64>,
    start_str: &str,
    title_key: &str,
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    channel_id.hash(&mut hasher);
    if let Some(ts) = start_ts {
        1u8.hash(&mut hasher);
        ts.hash(&mut hasher);
    } else {
        0u8.hash(&mut hasher);
        start_str.hash(&mut hasher);
    }
    title_key.hash(&mut hasher);
    hasher.finish()
}

type ParsedXmltvResult = (Vec<(String, String, String)>, Vec<ParsedProgramme>);

#[cfg(test)]
fn parse_xmltv_str(xml_string: &str) -> Result<ParsedXmltvResult, String> {
    parse_xmltv_reader(std::io::Cursor::new(xml_string.as_bytes()), None)
}

fn parse_xmltv_reader<R: std::io::BufRead>(
    buf_read: R,
    mut progress_cb: Option<&mut dyn FnMut(usize)>,
) -> Result<ParsedXmltvResult, String> {
    use quick_xml::events::Event;
    use quick_xml::reader::Reader;

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum XmlTag {
        None,
        Channel,
        DisplayName,
        Icon,
        Programme,
        Title,
        Desc,
        Other,
    }
    impl XmlTag {
        #[inline]
        fn from_bytes(bytes: &[u8]) -> Self {
            match bytes {
                b"channel" => Self::Channel,
                b"display-name" => Self::DisplayName,
                b"icon" => Self::Icon,
                b"programme" => Self::Programme,
                b"title" => Self::Title,
                b"desc" => Self::Desc,
                _ => Self::Other,
            }
        }
    }

    let mut reader = Reader::from_reader(buf_read);
    reader.trim_text(true);

    let mut buf = Vec::with_capacity(4096);
    let mut current_tag = XmlTag::None;
    let mut tag_buf = String::new();
    let mut in_channel = false;
    let mut in_programme = false;
    let mut curr_ch_id = String::new();
    let mut curr_ch_name = String::new();
    let mut curr_ch_icon = String::new();

    let mut curr_prog_ch = String::new();
    let mut curr_prog_start = String::new();
    let mut curr_prog_stop = String::new();
    let mut curr_prog_title = String::new();
    let mut curr_prog_desc = String::new();

    let mut parsed_channels: Vec<(String, String, String)> = Vec::new();
    let mut ch_interner: HashMap<String, std::sync::Arc<str>> = HashMap::new();
    let mut norm_title_cache: HashMap<String, Box<str>> = HashMap::with_capacity(8192);
    let mut programmes: Vec<ParsedProgramme> = Vec::new();
    let mut dedup_buckets: HashMap<u64, DedupBucket> = HashMap::new();
    let mut last_progress_report = std::time::Instant::now();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                current_tag = XmlTag::from_bytes(e.name().as_ref());
                tag_buf.clear();

                if current_tag == XmlTag::Channel {
                    in_channel = true;
                    curr_ch_id.clear();
                    curr_ch_name.clear();
                    curr_ch_icon.clear();
                    for attr in e.attributes().flatten() {
                        if attr.key.as_ref() == b"id" {
                            curr_ch_id = String::from_utf8_lossy(&attr.value).to_string();
                        }
                    }
                } else if current_tag == XmlTag::Programme {
                    in_programme = true;
                    curr_prog_ch.clear();
                    curr_prog_start.clear();
                    curr_prog_stop.clear();
                    curr_prog_title.clear();
                    curr_prog_desc.clear();
                    for attr in e.attributes().flatten() {
                        if attr.key.as_ref() == b"channel" {
                            curr_prog_ch = String::from_utf8_lossy(&attr.value).to_string();
                        } else if attr.key.as_ref() == b"start" {
                            curr_prog_start = String::from_utf8_lossy(&attr.value).to_string();
                        } else if attr.key.as_ref() == b"stop" {
                            curr_prog_stop = String::from_utf8_lossy(&attr.value).to_string();
                        }
                    }
                } else if current_tag == XmlTag::Icon && in_channel {
                    for attr in e.attributes().flatten() {
                        if attr.key.as_ref() == b"src" {
                            curr_ch_icon = attr
                                .unescape_value()
                                .map(|v| v.into_owned())
                                .unwrap_or_else(|_| String::from_utf8_lossy(&attr.value).to_string());
                        }
                    }
                }
            }
            Ok(Event::Empty(e)) => {
                if in_channel && e.name().as_ref() == b"icon" {
                    for attr in e.attributes().flatten() {
                        if attr.key.as_ref() == b"src" {
                            curr_ch_icon = attr
                                .unescape_value()
                                .map(|v| v.into_owned())
                                .unwrap_or_else(|_| String::from_utf8_lossy(&attr.value).to_string());
                        }
                    }
                }
            }
            Ok(Event::Text(e)) => {
                if matches!(current_tag, XmlTag::DisplayName | XmlTag::Title | XmlTag::Desc) {
                    let raw = String::from_utf8_lossy(e.as_ref());
                    let text = lenient_unescape(&raw);
                    tag_buf.push_str(&text);
                }
            }
            Ok(Event::CData(e)) => {
                if matches!(current_tag, XmlTag::DisplayName | XmlTag::Title | XmlTag::Desc) {
                    let text = String::from_utf8_lossy(e.as_ref());
                    tag_buf.push_str(&text);
                }
            }
            Ok(Event::End(e)) => {
                let end_tag = XmlTag::from_bytes(e.name().as_ref());
                if end_tag == XmlTag::DisplayName && in_channel {
                    let val = tag_buf.trim();
                    if curr_ch_name.is_empty() && !val.is_empty() {
                        curr_ch_name = val.to_string();
                    }
                } else if end_tag == XmlTag::Title && in_programme {
                    let val = tag_buf.trim();
                    if curr_prog_title.is_empty() && !val.is_empty() {
                        curr_prog_title = val.to_string();
                    }
                } else if end_tag == XmlTag::Desc && in_programme {
                    let val = tag_buf.trim();
                    if curr_prog_desc.is_empty() && !val.is_empty() {
                        curr_prog_desc = val.to_string();
                    }
                } else if end_tag == XmlTag::Channel {
                    in_channel = false;
                    parsed_channels.push((
                        std::mem::take(&mut curr_ch_id),
                        std::mem::take(&mut curr_ch_name),
                        normalize_logo_url(&curr_ch_icon),
                    ));
                } else if end_tag == XmlTag::Programme {
                    in_programme = false;
                    if curr_prog_ch.trim().is_empty()
                        || curr_prog_start.trim().is_empty()
                        || curr_prog_title.trim().is_empty()
                    {
                        current_tag = XmlTag::None;
                        tag_buf.clear();
                        buf.clear();
                        continue;
                    }
                    let title_norm_box: Box<str> = if let Some(cached) = norm_title_cache.get(&curr_prog_title) {
                        cached.clone()
                    } else {
                        let norm = normalise_for_match(&clean_title(&curr_prog_title)).into_boxed_str();
                        norm_title_cache.insert(curr_prog_title.clone(), norm.clone());
                        norm
                    };
                    let start_ts = xmltv_to_epoch(&curr_prog_start);
                    let stop_ts = xmltv_to_epoch(&curr_prog_stop);
                    let ch_arc = if let Some(existing_arc) = ch_interner.get(&curr_prog_ch) {
                        std::sync::Arc::clone(existing_arc)
                    } else {
                        let arc: std::sync::Arc<str> = std::sync::Arc::from(curr_prog_ch.as_str());
                        ch_interner.insert(curr_prog_ch.clone(), std::sync::Arc::clone(&arc));
                        arc
                    };

                    let dedup_hash = {
                        let fallback_title_key;
                        let title_key: &str = if !title_norm_box.is_empty() {
                            &title_norm_box
                        } else {
                            fallback_title_key = curr_prog_title.trim().to_lowercase();
                            &fallback_title_key
                        };
                        compute_prog_dedup_hash(&ch_arc, start_ts, &curr_prog_start, title_key)
                    };

                    let mut cand = ParsedProgramme {
                        channel_id: std::sync::Arc::clone(&ch_arc),
                        start: std::mem::take(&mut curr_prog_start).into_boxed_str(),
                        stop: std::mem::take(&mut curr_prog_stop).into_boxed_str(),
                        title: std::mem::take(&mut curr_prog_title).into_boxed_str(),
                        desc: std::mem::take(&mut curr_prog_desc).into_boxed_str(),
                        title_norm: title_norm_box,
                        start_ts,
                        stop_ts,
                    };

                    let matched_idx = {
                        let cand_key_fallback;
                        let cand_title_key: &str = if !cand.title_norm.is_empty() {
                            &cand.title_norm
                        } else {
                            cand_key_fallback = cand.title.trim().to_lowercase();
                            &cand_key_fallback
                        };
                        dedup_buckets.get(&dedup_hash).and_then(|bucket| {
                            let is_same = |&idx: &usize| -> bool {
                                let p = &programmes[idx];
                                if !std::sync::Arc::ptr_eq(&p.channel_id, &cand.channel_id) {
                                    return false;
                                }
                                let start_eq = match (p.start_ts, cand.start_ts) {
                                    (Some(a), Some(b)) => a == b,
                                    (None, None) => p.start == cand.start,
                                    _ => false,
                                };
                                if !start_eq {
                                    return false;
                                }
                                let p_title_key;
                                let p_key: &str = if !p.title_norm.is_empty() {
                                    &p.title_norm
                                } else {
                                    p_title_key = p.title.trim().to_lowercase();
                                    &p_title_key
                                };
                                p_key == cand_title_key
                            };
                            match bucket {
                                DedupBucket::One(idx) => {
                                    if is_same(idx) {
                                        Some(*idx)
                                    } else {
                                        None
                                    }
                                }
                                DedupBucket::Many(vec) => vec.iter().copied().find(|i| is_same(i)),
                            }
                        })
                    };

                    if let Some(idx) = matched_idx {
                        let existing = &mut programmes[idx];
                        let existing_valid = existing
                            .stop_ts
                            .zip(existing.start_ts)
                            .is_some_and(|(e, s)| e > s);
                        let cand_valid = cand
                            .stop_ts
                            .zip(cand.start_ts)
                            .is_some_and(|(e, s)| e > s);

                        if !existing_valid && cand_valid {
                            if cand.desc.is_empty() && !existing.desc.is_empty() {
                                cand.desc = std::mem::replace(&mut existing.desc, Box::from(""));
                            }
                            *existing = cand;
                        } else if existing_valid && !cand_valid {
                            if existing.desc.is_empty() && !cand.desc.is_empty() {
                                existing.desc = cand.desc;
                            }
                        } else if existing_valid == cand_valid {
                            let existing_is_dummy_30m = existing_valid
                                && existing
                                    .stop_ts
                                    .zip(existing.start_ts)
                                    .is_some_and(|(e, s)| e - s == DUMMY_STOP_SECS);
                            let cand_is_dummy_30m = cand_valid
                                && cand
                                    .stop_ts
                                    .zip(cand.start_ts)
                                    .is_some_and(|(e, s)| e - s == DUMMY_STOP_SECS);

                            if cand.desc.len() > existing.desc.len() {
                                if existing_valid && !existing_is_dummy_30m && cand_is_dummy_30m {
                                    existing.desc = cand.desc;
                                } else {
                                    *existing = cand;
                                }
                            } else if cand.desc.len() == existing.desc.len()
                                && existing_is_dummy_30m
                                && !cand_is_dummy_30m
                            {
                                *existing = cand;
                            }
                        }
                    } else {
                        let idx = programmes.len();
                        programmes.push(cand);
                        match dedup_buckets.entry(dedup_hash) {
                            std::collections::hash_map::Entry::Vacant(e) => {
                                e.insert(DedupBucket::One(idx));
                            }
                            std::collections::hash_map::Entry::Occupied(mut e) => match e.get_mut()
                            {
                                DedupBucket::One(first_idx) => {
                                    let old = *first_idx;
                                    *e.get_mut() = DedupBucket::Many(vec![old, idx]);
                                }
                                DedupBucket::Many(vec) => {
                                    vec.push(idx);
                                }
                            },
                        }
                        if programmes.len().is_multiple_of(10000) {
                            if let Some(ref mut cb) = progress_cb {
                                if last_progress_report.elapsed()
                                    >= std::time::Duration::from_millis(150)
                                {
                                    cb(programmes.len());
                                    last_progress_report = std::time::Instant::now();
                                }
                            }
                        }
                    }
                }
                current_tag = XmlTag::Other;
                tag_buf.clear();
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("XML feldolgozási hiba: {}", e)),
            _ => (),
        }
        buf.clear();
    }

    drop(dedup_buckets);
    drop(ch_interner);
    repair_source_programmes(&mut programmes);
    Ok((parsed_channels, programmes))
}

fn lenient_unescape(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp_idx) = rest.find('&') {
        out.push_str(&rest[..amp_idx]);
        let after_amp = &rest[amp_idx + 1..];
        let mut replaced = false;
        if let Some(semi_idx) = after_amp.find(';') {
            if semi_idx > 0 && semi_idx <= 16 {
                let entity = &after_amp[..semi_idx];
                let ch_opt: Option<char> = if let Some(hex) =
                    entity.strip_prefix("#x").or_else(|| entity.strip_prefix("#X"))
                {
                    u32::from_str_radix(hex, 16)
                        .ok()
                        .filter(|&cp| cp != 0)
                        .and_then(char::from_u32)
                } else if let Some(dec) = entity.strip_prefix('#') {
                    dec.parse::<u32>()
                        .ok()
                        .filter(|&cp| cp != 0)
                        .and_then(char::from_u32)
                } else {
                    match entity {
                        "amp" => Some('&'),
                        "lt" => Some('<'),
                        "gt" => Some('>'),
                        "quot" => Some('"'),
                        "apos" => Some('\''),
                        "nbsp" => Some(' '),
                        "ndash" => Some('–'),
                        "mdash" => Some('—'),
                        "hellip" => Some('…'),
                        "lsquo" => Some('‘'),
                        "rsquo" => Some('’'),
                        "ldquo" => Some('“'),
                        "rdquo" => Some('”'),
                        "bdquo" => Some('„'),
                        "laquo" => Some('«'),
                        "raquo" => Some('»'),
                        "copy" => Some('©'),
                        "reg" => Some('®'),
                        "euro" => Some('€'),
                        _ => None,
                    }
                };
                if let Some(ch) = ch_opt {
                    out.push(ch);
                    rest = &after_amp[semi_idx + 1..];
                    replaced = true;
                }
            }
        }
        if !replaced {
            out.push('&');
            rest = after_amp;
        }
    }
    out.push_str(rest);
    out
}

fn write_parsed_xmltv_into_tx(
    tx: &rusqlite::Transaction<'_>,
    source_id: &str,
    parsed_channels: Vec<(String, String, String)>,
    programmes: Vec<ParsedProgramme>,
) -> Result<(), String> {
    tx.execute("DELETE FROM channels WHERE source_id = ?1", params![source_id])
        .map_err(|e| format!("Csatornák törlési hiba: {}", e))?;
    tx.execute("DELETE FROM programmes WHERE source_id = ?1", params![source_id])
        .map_err(|e| format!("Műsorok törlési hiba: {}", e))?;

    {
        let mut ch_stmt = tx
            .prepare_cached("INSERT OR REPLACE INTO channels (id, source_id, name, icon) VALUES (?1, ?2, ?3, ?4)")
            .map_err(|e| format!("DB előkészítési hiba: {}", e))?;

        for (ch_id, ch_name, ch_icon) in parsed_channels {
            ch_stmt
                .execute(params![ch_id, source_id, ch_name, ch_icon])
                .map_err(|e| format!("Csatorna írási hiba: {}", e))?;
        }
    }

    {
        let mut prog_stmt = tx
            .prepare_cached(
                "INSERT INTO programmes (channel_id, source_id, start, stop, title, desc, title_norm, start_ts, stop_ts) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )
            .map_err(|e| format!("DB előkészítési hiba: {}", e))?;

        for p in programmes {
            prog_stmt
                .execute(params![
                    p.channel_id.as_ref(),
                    source_id,
                    p.start.as_ref(),
                    p.stop.as_ref(),
                    p.title.as_ref(),
                    p.desc.as_ref(),
                    p.title_norm.as_ref(),
                    p.start_ts,
                    p.stop_ts,
                ])
                .map_err(|e| format!("Műsor írási hiba: {}", e))?;
        }
    }

    Ok(())
}

#[cfg(test)]
fn import_xmltv_into_tx(
    tx: &rusqlite::Transaction<'_>,
    source_id: &str,
    xml_string: &str,
) -> Result<(), String> {
    let (parsed_channels, programmes) = parse_xmltv_str(xml_string)?;
    write_parsed_xmltv_into_tx(tx, source_id, parsed_channels, programmes)
}

#[cfg(target_os = "windows")]
fn apply_windows_dark_titlebar(hwnd: isize) {
    use std::ffi::c_void;
    type DwmSetWindowAttributeFn = unsafe extern "system" fn(
        hwnd: isize,
        dw_attribute: u32,
        pv_attribute: *const c_void,
        cb_attribute: u32,
    ) -> i32;

    extern "system" {
        fn LoadLibraryA(lp_lib_file_name: *const u8) -> *mut c_void;
        fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const u8) -> *mut c_void;
    }

    unsafe {
        let dwmapi = LoadLibraryA(c"dwmapi.dll".as_ptr().cast::<u8>());
        if !dwmapi.is_null() {
            let func = GetProcAddress(dwmapi, c"DwmSetWindowAttribute".as_ptr().cast::<u8>());
            if let Some(set_attr) =
                std::mem::transmute::<*mut c_void, Option<DwmSetWindowAttributeFn>>(func)
            {
                let dark_mode: i32 = 1;
                set_attr(hwnd, 20, &dark_mode as *const _ as *const c_void, 4);

                let caption_color: u32 = 0x001F1F1F;
                set_attr(hwnd, 35, &caption_color as *const _ as *const c_void, 4);

                let text_color: u32 = 0x00FFFFFF;
                set_attr(hwnd, 36, &text_color as *const _ as *const c_void, 4);
            }
        }
    }
}

fn validate_http_url(url: &str) -> Result<&str, String> {
    let u = url.trim();
    let lower = u.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return Err("Csak http(s) URL nyitható meg.".to_string());
    }
    Ok(u)
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
struct PlatformInfo {
    os: &'static str,
    is_android: bool,
    is_mobile: bool,
    app_version: &'static str,
}

#[tauri::command]
fn get_platform_info() -> PlatformInfo {
    PlatformInfo {
        os: std::env::consts::OS,
        is_android: cfg!(target_os = "android"),
        is_mobile: cfg!(any(target_os = "android", target_os = "ios")),
        app_version: env!("CARGO_PKG_VERSION"),
    }
}

#[tauri::command]
async fn open_url(app: tauri::AppHandle, url: String) -> Result<(), String> {
    let u = validate_http_url(&url)?.to_string();
    tauri_plugin_opener::OpenerExt::opener(&app)
        .open_url(u, None::<&str>)
        .map_err(|e| e.to_string())
}

fn spawn_programmes_backfill(app_handle: tauri::AppHandle) {
    use tauri::Manager;
    tauri::async_runtime::spawn(async move {
        let mut consecutive_errors: u8 = 0;
        loop {
            let state = app_handle.state::<AppState>();
            let step_res: Result<usize, String> = {
                let mut conn = state.db.lock().await;
                let rows_res: Result<Vec<(i64, String, String, String)>, String> = (|| {
                    let mut stmt = conn
                        .prepare("SELECT id, title, start, stop FROM programmes WHERE title_norm IS NULL LIMIT 5000")
                        .map_err(|e| e.to_string())?;
                    let mapped = stmt
                        .query_map([], |r| {
                            Ok((
                                r.get::<_, i64>(0)?,
                                r.get::<_, String>(1).unwrap_or_default(),
                                r.get::<_, String>(2).unwrap_or_default(),
                                r.get::<_, String>(3).unwrap_or_default(),
                            ))
                        })
                        .map_err(|e| e.to_string())?;
                    Ok(mapped.flatten().collect())
                })();

                match rows_res {
                    Err(e) => Err(e),
                    Ok(rows) if rows.is_empty() => Ok(0),
                    Ok(rows) => {
                        let count = rows.len();
                        let tx_res: Result<(), String> = (|| {
                            let tx = conn.transaction().map_err(|e| e.to_string())?;
                            {
                                let mut upd = tx
                                    .prepare("UPDATE programmes SET title_norm = ?1, start_ts = ?2, stop_ts = ?3 WHERE id = ?4")
                                    .map_err(|e| e.to_string())?;
                                for (id, title, start, stop) in rows {
                                    let norm = normalise_for_match(&clean_title(&title));
                                    let s_ts = xmltv_to_epoch(&start);
                                    let e_ts = xmltv_to_epoch(&stop);
                                    upd.execute(params![norm, s_ts, e_ts, id])
                                        .map_err(|e| e.to_string())?;
                                }
                            }
                            tx.commit().map_err(|e| e.to_string())?;
                            Ok(())
                        })();
                        tx_res.map(|()| count)
                    }
                }
            };

            match step_res {
                Ok(0) => break,
                Ok(_) => {
                    consecutive_errors = 0;
                }
                Err(e) => {
                    consecutive_errors = consecutive_errors.saturating_add(1);
                    eprintln!("[Backfill] programmes backfill hiba ({}/3): {}", consecutive_errors, e);
                    if consecutive_errors >= 3 {
                        break;
                    }
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    });
}

const DEFAULT_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/159.0.0.0 Safari/537.36 EPGViewer/1.0";

fn base_http_builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .user_agent(DEFAULT_USER_AGENT)
        .redirect(reqwest::redirect::Policy::limited(10))
        .pool_idle_timeout(std::time::Duration::from_secs(90))
        .pool_max_idle_per_host(10)
}

#[cfg(target_os = "android")]
struct AndroidKeystoreStore {
    app: tauri::AppHandle,
}

#[cfg(target_os = "android")]
impl trakt::secret::SecretStore for AndroidKeystoreStore {
    fn protect(&self, plain: &[u8]) -> Result<Vec<u8>, String> {
        use base64::Engine;
        use tauri_plugin_epg_android_bridge::{
            models::KeystoreEncryptRequest, EpgAndroidBridgeExt,
        };
        let plain_b64 = base64::engine::general_purpose::STANDARD.encode(plain);
        let resp = self
            .app
            .epg_android_bridge()
            .keystore_encrypt(KeystoreEncryptRequest { plain_b64 })?;
        base64::engine::general_purpose::STANDARD
            .decode(resp.blob_b64.trim())
            .map_err(|e| format!("Keystore Base64 dekódolási hiba: {e}"))
    }

    fn unprotect(&self, blob: &[u8]) -> Result<zeroize::Zeroizing<Vec<u8>>, String> {
        use base64::Engine;
        use tauri_plugin_epg_android_bridge::{
            models::KeystoreDecryptRequest, EpgAndroidBridgeExt,
        };
        let blob_b64 = base64::engine::general_purpose::STANDARD.encode(blob);
        let resp = self
            .app
            .epg_android_bridge()
            .keystore_decrypt(KeystoreDecryptRequest { blob_b64 })?;
        let plain = base64::engine::general_purpose::STANDARD
            .decode(resp.plain_b64.trim())
            .map_err(|e| format!("Keystore Base64 dekódolási hiba: {e}"))?;
        Ok(zeroize::Zeroizing::new(plain))
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let http_client = base_http_builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .expect("HTTP kliens létrehozási hiba");

    // Dedicated client for EPG downloads: shares base settings (user agent, redirects, pool limits)
    // with gzip transport compression enabled for plain .xml feeds (while decode_xmltv_bytes still
    // transparently handles .xml.gz files via magic bytes) and a 60s timeout for large XML/GZ downloads.
    let http_epg_client = base_http_builder()
        .connect_timeout(std::time::Duration::from_secs(30))
        .timeout(std::time::Duration::from_secs(300))
        .build()
        .expect("EPG HTTP kliens létrehozási hiba");

    let images_ro_slot: std::sync::Arc<
        std::sync::OnceLock<std::sync::Arc<std::sync::Mutex<Option<Connection>>>>,
    > = std::sync::Arc::new(std::sync::OnceLock::new());
    let images_ro_for_proto = std::sync::Arc::clone(&images_ro_slot);
    let images_ro_for_setup = std::sync::Arc::clone(&images_ro_slot);

    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_epg_android_bridge::init());

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let builder = builder.plugin(tauri_plugin_updater::Builder::new().build());

    builder
        .register_asynchronous_uri_scheme_protocol("epgimg", move |_ctx, request, responder| {
            let sha = request.uri().path().trim_start_matches('/').to_string();
            let conn_opt = images_ro_for_proto.get().cloned();
            tauri::async_runtime::spawn_blocking(move || {
                let not_found = || {
                    tauri::http::Response::builder()
                        .status(404)
                        .header("Content-Type", "text/plain")
                        .header("Cache-Control", "no-store")
                        .header("Access-Control-Allow-Origin", "*")
                        .body(Vec::new())
                        .unwrap()
                };

                if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
                    responder.respond(not_found());
                    return;
                }

                let found = conn_opt.and_then(|arc| {
                    let guard = arc.lock().ok()?;
                    let conn = guard.as_ref()?;
                    read_image_bytes_by_sha256(conn, &sha)
                });

                match found {
                    Some((mime, bytes)) => {
                        let mut builder = tauri::http::Response::builder()
                            .status(200)
                            .header("Content-Type", mime.as_str())
                            .header("X-Content-Type-Options", "nosniff")
                            .header("Cache-Control", "public, max-age=31536000, immutable")
                            .header("Access-Control-Allow-Origin", "*");
                        if mime.eq_ignore_ascii_case("image/svg+xml") {
                            builder = builder.header(
                                "Content-Security-Policy",
                                "default-src 'none'; style-src 'unsafe-inline'; sandbox",
                            );
                        }
                        let resp = builder.body(bytes).unwrap();
                        responder.respond(resp);
                    }
                    None => responder.respond(not_found()),
                }
            });
        })
        .setup(move |app| {
            use tauri::Manager;

            #[cfg(target_os = "android")]
            trakt::secret::init_android_secret_store(std::sync::Arc::new(AndroidKeystoreStore {
                app: app.handle().clone(),
            }));

            #[cfg(any(target_os = "android", target_os = "ios"))]
            updater::cleanup_android_update_cache(app.handle());

            let data_dir = resolve_app_data_dir(app).map_err(std::io::Error::other)?;
            let db_conn = open_and_init_db(&data_dir).map_err(std::io::Error::other)?;
            let initial_window_title = resolve_initial_window_title(&db_conn);

            // Drop expired Trakt & Google HTTP cache rows on startup.
            let _ = trakt::client::prune_http_cache(&db_conn);
            let _ = google::prune_http_cache(&db_conn);
            let trakt_state = trakt::TraktState::new(&db_conn);
            let google_state = google::GoogleState::new();

            // Dedicated read-only connection to images.db for serving cached logos/posters via epgimg://
            // without ever blocking behind epg.db write transactions.
            let images_ro_arc = if let Some(c) = open_images_ro_connection(&data_dir) {
                let arc = std::sync::Arc::new(std::sync::Mutex::new(Some(c)));
                let _ = images_ro_for_setup.set(std::sync::Arc::clone(&arc));
                Some(arc)
            } else {
                None
            };

            // Dedicated read-only connection pool to epg.db (with read-only images.db attached) for
            // non-blocking EPG grid windowing, channel listing, and search queries.
            let epg_ro_pool = open_epg_ro_pool(&data_dir);

            app.manage(AppState {
                data_dir,
                db: Mutex::new(db_conn),
                epg_ro_db: epg_ro_pool,
                images_ro_db: images_ro_arc,
                http: http_client,
                http_epg: http_epg_client,
                trakt: trakt_state,
                tmdb: TmdbRuntime::new(),
                stats: RequestStats::default(),
                image_inflight: std::sync::Mutex::new(HashMap::new()),
                updater: updater::UpdaterState::default(),
                google: google_state,
            });

            #[cfg(desktop)]
            {
                for window in app.webview_windows().values() {
                    let _ = window.set_title(&initial_window_title);
                    #[cfg(target_os = "windows")]
                    if let Ok(hwnd) = window.hwnd() {
                        apply_windows_dark_titlebar(hwnd.0 as isize);
                    }
                }
            }
            #[cfg(not(desktop))]
            let _ = initial_window_title;
            spawn_programmes_backfill(app.handle().clone());
            let startup_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                use tauri::Manager;
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                let st = startup_handle.state::<AppState>();
                let should_sync = {
                    let conn = st.db.lock().await;
                    trakt::is_trakt_enabled(&conn)
                        && conn
                            .query_row(
                                "SELECT EXISTS(SELECT 1 FROM trakt_auth WHERE id = 1 AND access_blob != '')",
                                [],
                                |r| r.get::<_, bool>(0),
                            )
                            .unwrap_or(false)
                };
                if should_sync {
                    let _ = trakt::sync::run_sync(st.inner(), Some(&startup_handle), false).await;
                }
            });
            let google_startup_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                use tauri::{Emitter, Manager};
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                let st = google_startup_handle.state::<AppState>();
                let (has_auth, auto_enabled, last_remote_modified) = {
                    let conn = st.db.lock().await;
                    let auto_enabled = conn
                        .query_row(
                            "SELECT value FROM settings WHERE key = 'google_auto_sync_enabled'",
                            [],
                            |r| r.get::<_, String>(0),
                        )
                        .ok()
                        .is_some_and(|v| matches!(v.as_str(), "1" | "true"));
                    let has_auth = conn
                        .query_row(
                            "SELECT EXISTS(SELECT 1 FROM google_auth WHERE id = 1 AND access_blob != '')",
                            [],
                            |r| r.get::<_, bool>(0),
                        )
                        .unwrap_or(false);
                    let last_remote: Option<String> = conn
                        .query_row(
                            "SELECT value FROM google_sync_state WHERE key = 'last_remote_modified_at'",
                            [],
                            |r| r.get(0),
                        )
                        .ok();
                    (has_auth, auto_enabled, last_remote)
                };
                if !has_auth {
                    return;
                }
                // Incremental sync of EPG Viewer calendar events (minimal server sync via syncToken)
                if let Ok(cal_res) = google::calendar::sync_calendar_events(st.inner(), false).await {
                    if cal_res.added_or_updated > 0 || cal_res.removed > 0 {
                        let _ = google_startup_handle.emit(
                            "google-calendar-events-updated",
                            serde_json::json!({
                                "addedOrUpdated": cal_res.added_or_updated,
                                "removed": cal_res.removed,
                                "totalTracked": cal_res.total_tracked,
                            }),
                        );
                    }
                }
                if !auto_enabled {
                    return;
                }
                match google::drive::fetch_remote_file_meta(st.inner()).await {
                    Ok(Some(remote)) => {
                        let remote_is_newer = match (
                            remote.modified_time.as_deref(),
                            last_remote_modified.as_deref(),
                        ) {
                            (Some(r), Some(l)) => r > l,
                            (Some(_), None) => true,
                            _ => false,
                        };
                        if remote_is_newer {
                            let _ = google_startup_handle.emit(
                                "google-sync-state",
                                serde_json::json!({
                                    "status": "newerRemoteAvailable",
                                    "modifiedTime": remote.modified_time,
                                }),
                            );
                        }
                    }
                    Ok(None) => {
                        let _ = google::drive::save_to_drive(st.inner()).await;
                    }
                    Err(e) => {
                        eprintln!("Google Drive startup ellenőrzés hiba: {e}");
                    }
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_epg_data,
            get_source_epg_meta,
            get_day_active_channels,
            get_epg_window,
            get_programme_desc,
            search_epg_grid,
            get_source_channels,
            get_channel_programmes,
            get_source_channels_with_now,
            search_epg_programmes,
            get_sources,
            save_source,
            delete_source,
            save_source_order,
            clear_entire_database,
            update_source_epg,
            get_favorites,
            get_favorite_programmes_airings,
            toggle_favorite,
            save_channel_order,
            get_sort_presets,
            save_sort_preset,
            rename_sort_preset,
            delete_sort_preset,
            toggle_channel_favorite,
            toggle_channel_hidden,
            set_channel_logo,
            rename_channel,
            cache_logo,
            get_cached_logo,
            find_duplicate_logos,
            deduplicate_logos,
            get_image_cache_stats,
            clear_logo_cache,
            clear_poster_cache,
            clear_all_image_cache,
            get_database_stats,
            maintain_database,
            get_channel_logo_stats,
            get_uncached_logo_channels,
            get_failed_logo_channels,
            get_restored_uncached_logo_urls,
            clear_channel_logo_urls,
            clear_specific_channel_logo_urls,
            get_missing_logo_channels,
            preload_logo_sources,
            find_channel_logo_github,
            find_channel_logos_github_batch,
            find_channel_logo_wikimedia,
            search_channel_logos,
            clean_and_slugify_channel,
            export_settings,
            import_settings,
            export_channel_data,
            import_channel_data,
            get_settings,
            set_setting,
            get_language_content,
            save_language_content,
            download_languages_from_github,
            get_tmdb_details,
            get_tmdb_details_for_lang,
            get_tmdb_api_key_status,
            get_tmdb_api_key,
            set_tmdb_api_key,
            clear_tmdb_cache,
            test_tmdb_api_key,
            search_tmdb,
            set_tmdb_match,
            clear_tmdb_match,
            get_request_stats,
            reset_request_stats,
            get_platform_info,
            open_url,
            updater::get_app_about_info,
            updater::check_for_updates,
            updater::install_available_update,
            trakt::commands::trakt_get_auth_status,
            trakt::commands::trakt_start_login,
            trakt::commands::trakt_cancel_login,
            trakt::commands::trakt_logout,
            trakt::commands::trakt_set_enabled,
            trakt::commands::trakt_set_custom_keys,
            trakt::commands::trakt_sync,
            trakt::commands::trakt_cancel_sync,
            trakt::commands::trakt_get_sync_status,
            trakt::commands::trakt_get_dashboard_data,
            trakt::commands::trakt_mark_watched,
            trakt::commands::trakt_watchlist_add,
            trakt::commands::trakt_watchlist_remove,
            trakt::commands::trakt_get_watchlist,
            trakt::commands::trakt_get_show_seasons_progress,
            trakt::commands::trakt_get_calendar_my,
            trakt::commands::trakt_get_calendar_global,
            trakt::commands::trakt_get_global_calendar_filters,
            trakt::commands::trakt_set_global_calendar_filters,
            trakt::commands::trakt_find_epg_airings,
            trakt::commands::trakt_get_watchlist_epg_airings,
            trakt::commands::trakt_get_stats,
            trakt::commands::trakt_clear_cache,
            trakt::commands::trakt_resolve_for_title,
            trakt::commands::trakt_resolve_tmdb_poster,
            trakt::commands::get_tmdb_details_by_id,
            trakt::commands::trakt_on_window_focus,
            google::commands::google_start_auth,
            google::commands::google_cancel_auth,
            google::commands::google_logout,
            google::commands::google_get_auth_status,
            google::commands::google_save_to_drive,
            google::commands::google_load_from_drive,
            google::commands::google_apply_drive_data,
            google::commands::google_discard_staged_drive_data,
            google::commands::google_set_auto_sync,
            google::commands::google_add_calendar_event,
            google::commands::google_remove_calendar_event,
            google::commands::google_get_calendar_event,
            google::commands::google_get_calendar_event_keys,
            google::commands::google_get_calendar_events_count,
            google::commands::google_sync_calendar_events,
            google::commands::google_cleanup_calendar_events,
            google::commands::google_list_calendars,
            google::commands::google_set_target_calendar,
            google::commands::google_get_sync_state
        ])
        .build(tauri::generate_context!())
        .expect("Hiba a Tauri indításakor")
        .run(|app_handle, event| {
            if let tauri::RunEvent::Exit = event {
                use tauri::Manager;
                if let Some(st) = app_handle.try_state::<AppState>() {
                    if let Ok(conn) = st.db.try_lock() {
                        checkpoint_wal_truncate(&conn);
                    }
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_clean_title_preserves_subtitles() {
        assert_eq!(
            clean_title("Jurassic World: Das gefallene Königreich"),
            "Jurassic World: Das gefallene Königreich"
        );
        assert_eq!(
            clean_title("G.I. Joe - Megtorlás"),
            "G.I. Joe - Megtorlás"
        );
        assert_eq!(
            clean_title("G.I. Joe - Geheimauftrag Cobra"),
            "G.I. Joe - Geheimauftrag Cobra"
        );
        assert_eq!(
            clean_title("CSI: Miami helyszínelők"),
            "CSI: Miami helyszínelők"
        );
        assert_eq!(
            clean_title("Mission: Impossible - Utóhatás"),
            "Mission: Impossible - Utóhatás"
        );
        assert_eq!(
            clean_title("Next Game: Calgary Wranglers @ Abbotsford Canucks on 2026-10-24 at 08:00PM EDT"),
            "Next Game: Calgary Wranglers @ Abbotsford Canucks on 2026-10-24 at 08:00PM EDT"
        );
    }

    #[test]
    fn test_clean_title_preserves_movie_sequels_and_roman_numerals() {
        assert_eq!(
            clean_title("Jurassic Park 2. - Az elveszett világ"),
            "Jurassic Park 2. - Az elveszett világ"
        );
        assert_eq!(
            clean_title("Jurassic Park 3."),
            "Jurassic Park 3"
        );
        assert_eq!(
            clean_title("Jurassic Park III."),
            "Jurassic Park III"
        );
        assert_eq!(
            clean_title("Rocky IV"),
            "Rocky IV"
        );
        assert_eq!(
            clean_title("A szállító 2."),
            "A szállító 2"
        );
    }

    #[test]
    fn test_clean_title_removes_series_season_and_episode() {
        assert_eq!(
            clean_title("A mi kis falunk 6. évad 1. rész"),
            "A mi kis falunk"
        );
        assert_eq!(
            clean_title("Gyurma srácok - Második évad"),
            "Gyurma srácok"
        );
        assert_eq!(
            clean_title("Baby Einstein: Új klasszikusok 1. évad"),
            "Baby Einstein: Új klasszikusok"
        );
        assert_eq!(
            clean_title("Linda - 3. évad 7."),
            "Linda"
        );
        assert_eq!(
            clean_title("Merész hétvége I./1."),
            "Merész hétvége"
        );
        assert_eq!(
            clean_title("Vissza Sherwoodba 8.rész"),
            "Vissza Sherwoodba"
        );
        assert_eq!(
            clean_title("Star Wars: A klónok háborúja 2. évad 5. rész - A hősök"),
            "Star Wars: A klónok háborúja"
        );
        assert_eq!(
            clean_title("Szökőár 1. rész"),
            "Szökőár"
        );
        assert_eq!(
            clean_title("The Big Bang Theory S03E14"),
            "The Big Bang Theory"
        );
        assert_eq!(
            clean_title("Trónok harca 8. évad"),
            "Trónok harca"
        );
    }

    #[test]
    fn test_clean_title_removes_tech_tags_and_years() {
        assert_eq!(
            clean_title("Matrix (1999) (16) (HD)"),
            "Matrix"
        );
        assert_eq!(
            clean_title("Híradó (élő)"),
            "Híradó"
        );
        assert_eq!(
            clean_title("Dr. Csont (Bones)"),
            "Dr. Csont"
        );
    }

    #[test]
    fn test_clean_channel_name_and_slugify() {
        assert_eq!(clean_channel_name("RTL Klub HD"), "RTL Klub");
        assert_eq!(slugify_channel_name(&clean_channel_name("RTL Klub HD")), "rtl-klub");

        assert_eq!(clean_channel_name("Cool TV (HD)"), "Cool TV");
        assert_eq!(slugify_channel_name(&clean_channel_name("Cool TV (HD)")), "cool-tv");

        assert_eq!(clean_channel_name("HU: Mozi+ [HUN]"), "Mozi+");
        assert_eq!(slugify_channel_name(&clean_channel_name("HU: Mozi+ [HUN]")), "mozi-plus");

        assert_eq!(clean_channel_name("Arena4 HD"), "Arena4");
        assert_eq!(slugify_channel_name(&clean_channel_name("Arena4 HD")), "arena4");

        assert_eq!(clean_channel_name("Duna World / M4 Sport+ (HD) (Telekom)"), "Duna World / M4 Sport+");
        assert_eq!(slugify_channel_name(&clean_channel_name("Duna World / M4 Sport+ (HD) (Telekom)")), "duna-world-m4-sport-plus");

        assert_eq!(clean_channel_name("TV2 Séf"), "TV2 Séf");
        assert_eq!(slugify_channel_name(&clean_channel_name("TV2 Séf")), "tv2-sef");

        assert_eq!(clean_channel_name("UniMas HD (Pacific)"), "UniMas");
        assert_eq!(clean_channel_name("The Discovery Channel HD (Pacific)"), "The Discovery Channel");
        assert_eq!(clean_channel_name("HBO East"), "HBO");
        assert_eq!(clean_channel_name("Showtime West (HD)"), "Showtime");
        assert_eq!(clean_channel_name("Starz (East)"), "Starz");
        assert_eq!(slugify_channel_name(&clean_channel_name("Animal Planet HD (Pacific)")), "animal-planet");

        assert_eq!(clean_channel_name("BBC One East.uk"), "BBC One");
        assert_eq!(clean_channel_name("Starz Encore Westerns.us"), "Starz Encore Westerns");
        assert_eq!(clean_channel_name("Cool TV.hu"), "Cool TV");
        assert_eq!(clean_channel_name("TotalDanceTV.hu@SD"), "TotalDanceTV");
        assert_eq!(clean_channel_name("Euronews.de HD"), "Euronews");
    }

    #[test]
    fn test_map_country_code() {
        assert_eq!(map_country_code("HU"), (Some("hungary"), "hu".to_string()));
        assert_eq!(map_country_code("de"), (Some("germany"), "de".to_string()));
        assert_eq!(map_country_code("at"), (Some("austria"), "at".to_string()));
        assert_eq!(map_country_code("US"), (Some("united-states"), "us".to_string()));
        assert_eq!(map_country_code("UK"), (Some("united-kingdom"), "uk".to_string()));
        assert_eq!(map_country_code("CA"), (Some("canada"), "ca".to_string()));
        assert_eq!(map_country_code("CH"), (Some("switzerland"), "ch".to_string()));
        assert_eq!(map_country_code("SE"), (Some("nordic"), "se".to_string()));
        assert_eq!(map_country_code("NO"), (Some("nordic"), "no".to_string()));
        assert_eq!(map_country_code("DK"), (Some("nordic"), "dk".to_string()));
        assert_eq!(map_country_code("FI"), (Some("nordic"), "fi".to_string()));
        // Unknown country code must NOT fall back to Hungary
        assert_eq!(map_country_code("ZZ"), (None, "zz".to_string()));
    }

    #[test]
    fn test_match_iptv_org_logos_with_fallback() {
        let logos = vec![
            IptvOrgLogoItem {
                channel: "AnimalPlanet.hu".to_string(),
                url: "https://example.com/animal-hu.svg".to_string(),
                format: Some("SVG".to_string()),
            },
            IptvOrgLogoItem {
                channel: "CartoonNetwork.int".to_string(),
                url: "https://example.com/cn-int.png".to_string(),
                format: Some("PNG".to_string()),
            },
            IptvOrgLogoItem {
                channel: "Eurosport1.fr".to_string(),
                url: "https://example.com/eurosport-fr.png".to_string(),
                format: Some("PNG".to_string()),
            },
        ];

        // 1. Exact country match
        let res_hu = match_iptv_org_logos(&logos, "animal-planet", "HU");
        assert!(res_hu.is_some());
        assert_eq!(res_hu.unwrap().url, "https://example.com/animal-hu.svg");

        // 2. International .int fallback
        let res_int = match_iptv_org_logos(&logos, "cartoon-network", "int");
        assert!(res_int.is_some());
        assert_eq!(res_int.unwrap().url, "https://example.com/cn-int.png");

        // 3. Global / without language fallback
        let res_global = match_iptv_org_logos_any(&logos, "eurosport1");
        assert!(res_global.is_some());
        assert_eq!(res_global.unwrap().url, "https://example.com/eurosport-fr.png");
    }

    #[test]
    fn test_match_tv_logo_from_tree() {
        let paths = vec![
            "countries/hungary/cool-tv-hu.png".to_string(),
            "countries/international/animal-planet-int.png".to_string(),
            "countries/france/eurosport-1-fr.png".to_string(),
            "countries/nordic/sweden/svt-1-se.png".to_string(),
        ];

        // 1. Country match
        let res1 = match_tv_logo_from_tree(&paths, Some("hungary"), "hu", "cool-tv");
        assert!(res1.is_some());
        assert_eq!(res1.unwrap().source_name, "tv-logo");

        // 2. International fallback
        let res2 = match_tv_logo_from_tree(&paths, Some("hungary"), "hu", "animal-planet");
        assert!(res2.is_some());
        assert_eq!(res2.unwrap().source_name, "tv-logo (int)");

        // 3. Global in any country fallback
        let res3 = match_tv_logo_from_tree(&paths, Some("hungary"), "hu", "eurosport-1");
        assert!(res3.is_some());
        assert_eq!(res3.unwrap().source_name, "tv-logo (global)");

        // 4. Fuzzy matching test
        let res_fuzzy = match_tv_logo_from_tree(&paths, Some("hungary"), "hu", "cool-tv-hd");
        assert!(res_fuzzy.is_some());
        assert_eq!(res_fuzzy.unwrap().source_name, "tv-logo");

        // 5. Nested Nordic directory match
        let res_nordic = match_tv_logo_from_tree(&paths, Some("nordic"), "se", "svt-1");
        assert!(res_nordic.is_some());
        assert_eq!(res_nordic.unwrap().source_name, "tv-logo");

        // 6. Unknown country (None) skips target country and still finds international/global
        let res_unknown = match_tv_logo_from_tree(&paths, None, "zz", "animal-planet");
        assert!(res_unknown.is_some());
        assert_eq!(res_unknown.unwrap().source_name, "tv-logo (int)");
    }

    #[test]
    fn test_fuzzy_match_iptv_org_logos() {
        let logos = vec![
            IptvOrgLogoItem {
                channel: "DiscoveryScience.hu".to_string(),
                url: "https://example.com/disc-sci.png".to_string(),
                format: Some("PNG".to_string()),
            },
        ];

        // Slugs with slight variations (e.g. extra character, typo)
        let res = match_iptv_org_logos(&logos, "discoverysciencee", "HU");
        assert!(res.is_some());
        assert_eq!(res.unwrap().url, "https://example.com/disc-sci.png");
    }

    #[test]
    fn test_normalize_logo_url_github_variants() {
        let expected =
            "https://raw.githubusercontent.com/tv-logo/tv-logos/main/countries/hungary/mozi-plus-hu.png";
        assert_eq!(
            normalize_logo_url("https://github.com/tv-logo/tv-logos/blob/main/countries/hungary/mozi-plus-hu.png?raw=true"),
            expected
        );
        assert_eq!(
            normalize_logo_url("https://github.com/tv-logo/tv-logos/blob/main/countries/hungary/mozi-plus-hu.png"),
            expected
        );
        assert_eq!(
            normalize_logo_url("http://www.github.com/tv-logo/tv-logos/raw/refs/heads/main/countries/hungary/mozi-plus-hu.png?raw=1#top"),
            expected
        );
        assert_eq!(
            normalize_logo_url("https://raw.github.com/tv-logo/tv-logos/main/countries/hungary/mozi-plus-hu.png?raw=true"),
            expected
        );
        assert_eq!(
            normalize_logo_url("https://raw.githubusercontent.com/tv-logo/tv-logos/refs/heads/main/countries/hungary/mozi-plus-hu.png?raw=true"),
            expected
        );
        assert_eq!(normalize_logo_url(expected), expected);
        // Non-file GitHub repo links and unrelated URLs must stay untouched
        assert_eq!(
            normalize_logo_url("https://github.com/norti/epg-viewer"),
            "https://github.com/norti/epg-viewer"
        );
        assert_eq!(
            normalize_logo_url("https://upload.wikimedia.org/wikipedia/commons/a/ab/RTL_logo.svg"),
            "https://upload.wikimedia.org/wikipedia/commons/a/ab/RTL_logo.svg"
        );
    }

    #[test]
    fn test_exact_first_cross_source_priority_and_excluded_urls() {
        let tv_idx = TvLogoIndex::from_paths(vec![
            "countries/hungary/sport-2-hu.png".to_string(),
            "countries/france/eurosport-1-fr.png".to_string(),
            "countries/hungary/cool-tv-hu.png".to_string(),
        ]);
        let iptv_idx = IptvOrgLogoIndex::from_items(vec![
            IptvOrgLogoItem {
                channel: "Sport1.hu".to_string(),
                url: "https://cdn.example.com/sport1-hu.png".to_string(),
                format: Some("PNG".to_string()),
            },
            IptvOrgLogoItem {
                channel: "Eurosport1.hu".to_string(),
                url: "https://cdn.example.com/eurosport1-hu.png".to_string(),
                format: Some("PNG".to_string()),
            },
            IptvOrgLogoItem {
                channel: "CoolTV.hu".to_string(),
                url: "https://github.com/tv-logo/tv-logos/blob/main/countries/hungary/cool-tv-hu.png?raw=true".to_string(),
                format: Some("PNG".to_string()),
            },
            IptvOrgLogoItem {
                channel: "CoolTV.hu".to_string(),
                url: "https://cdn.example.com/cool-tv-hu-alt.png".to_string(),
                format: Some("PNG".to_string()),
            },
        ]);
        let empty = std::collections::HashSet::new();

        // 1. iptv-org exact local (.hu) MUST beat tv-logo local fuzzy (sport-2-hu.png)
        let sport1 = match_github_indexes_for_slug(Some(&tv_idx), Some(&iptv_idx), "sport-1", "HU", &empty).unwrap();
        assert_eq!(sport1.url, "https://cdn.example.com/sport1-hu.png");
        assert_eq!(sport1.source_name, "iptv-org");

        // 2. iptv-org exact local (.hu) MUST beat tv-logo global exact (eurosport-1-fr.png)
        let euro = match_github_indexes_for_slug(Some(&tv_idx), Some(&iptv_idx), "eurosport-1", "HU", &empty).unwrap();
        assert_eq!(euro.url, "https://cdn.example.com/eurosport1-hu.png");
        assert_eq!(euro.source_name, "iptv-org");

        // 3. tv-logo exact local beats iptv-org exact local when both exist
        let cool = match_github_indexes_for_slug(Some(&tv_idx), Some(&iptv_idx), "cool-tv", "HU", &empty).unwrap();
        assert_eq!(
            cool.url,
            "https://raw.githubusercontent.com/tv-logo/tv-logos/main/countries/hungary/cool-tv-hu.png"
        );
        assert_eq!(cool.source_name, "tv-logo");

        // 4. Excluding a dead URL falls back to the next working entry (skipping normalized duplicate too)
        let mut excluded = std::collections::HashSet::new();
        excluded.insert(cool.url.clone());
        let cool_alt = match_github_indexes_for_slug(Some(&tv_idx), Some(&iptv_idx), "cool-tv", "HU", &excluded).unwrap();
        assert_eq!(cool_alt.url, "https://cdn.example.com/cool-tv-hu-alt.png");
        assert_eq!(cool_alt.source_name, "iptv-org");
    }

    #[test]
    fn test_en_international_first_with_uk_us_secondary_fallback() {
        assert_eq!(map_country_code("EN"), (Some("international"), "int".to_string()));
        assert_eq!(
            secondary_country_fallbacks("EN"),
            &[("united-kingdom", "uk"), ("united-states", "us")]
        );
        assert!(secondary_country_fallbacks("HU").is_empty());

        let tv_idx = TvLogoIndex::from_paths(vec![
            "countries/international/bbc-world-int.png".to_string(),
            "countries/united-kingdom/bbc-world-uk.png".to_string(),
            "countries/united-states/espn-us.png".to_string(),
            "countries/france/espn-fr.png".to_string(),
        ]);
        let empty = std::collections::HashSet::new();

        // International wins over UK for EN
        let bbc = match_github_indexes_for_slug(Some(&tv_idx), None, "bbc-world", "EN", &empty).unwrap();
        assert_eq!(bbc.source_name, "tv-logo (int)");
        assert!(bbc.url.ends_with("bbc-world-int.png"));

        // Secondary US wins over unrelated global France for EN
        let espn = match_github_indexes_for_slug(Some(&tv_idx), None, "espn", "EN", &empty).unwrap();
        assert_eq!(espn.source_name, "tv-logo");
        assert!(espn.url.ends_with("espn-us.png"));
    }

    #[test]
    fn test_wikimedia_country_keyword_and_short_title_matching() {
        assert_eq!(wikimedia_country_keyword("HU"), Some("hungary"));
        assert_eq!(wikimedia_country_keyword("SE"), Some("sweden"));
        assert_eq!(wikimedia_country_keyword("NO"), Some("norway"));
        assert_eq!(wikimedia_country_keyword("GB"), Some("united kingdom"));
        assert_eq!(wikimedia_country_keyword("US"), Some("united states"));
        assert_eq!(wikimedia_country_keyword("CZ"), Some("czech republic"));
        assert_eq!(wikimedia_country_keyword("EN"), None);
        assert_eq!(wikimedia_country_keyword("INT"), None);

        // Short channel names require word boundaries
        assert!(wikimedia_title_matches("M1_logo_2015.svg", "M1", "m1"));
        assert!(wikimedia_title_matches("TV2_(Hungary)_logo.svg", "TV2", "tv2"));
        assert!(wikimedia_title_matches("RTL_Klub_2017.svg", "RTL", "rtl"));
        assert!(!wikimedia_title_matches("Formula_TM10_logo.svg", "M1", "m1"));
        assert!(!wikimedia_title_matches("RAM123_logo.png", "M1", "m1"));
        assert!(!wikimedia_title_matches("Startlist_2024.svg", "RTL", "rtl"));

        // Longer channel names match substring & diacritic-folded slug
        assert!(wikimedia_title_matches("TV2_Sef_logo.svg", "TV2 Séf", "tv2-sef"));
    }

    #[test]
    fn test_build_channel_name_candidates_custom_name_fallback() {
        let cands = build_channel_name_candidates("CH 9941 HD", Some("Duna World HD"));
        assert_eq!(cands.len(), 2);
        assert_eq!(cands[0], ("CH 9941".to_string(), "ch-9941".to_string()));
        assert_eq!(cands[1], ("Duna World".to_string(), "duna-world".to_string()));

        // Identical cleaned custom_name should not duplicate work
        let dedup = build_channel_name_candidates("Cool TV HD", Some("Cool TV (HD)"));
        assert_eq!(dedup.len(), 1);
    }

    #[test]
    fn test_manual_logo_search_strict_priority_order_and_dedup() {
        let tv_idx = TvLogoIndex::from_paths(vec![
            "countries/hungary/rtl-gold-hu.png".to_string(),
            "countries/hungary/rtl-hu.png".to_string(),
            "countries/international/rtl-int.png".to_string(),
            "countries/germany/rtl-de.png".to_string(),
        ]);
        let iptv_idx = IptvOrgLogoIndex::from_items(vec![
            // Duplicate of tv-logo hungary via github.com blob URL -> must normalize & dedup!
            IptvOrgLogoItem {
                channel: "RTL.hu".to_string(),
                url: "https://github.com/tv-logo/tv-logos/blob/main/countries/hungary/rtl-hu.png?raw=true".to_string(),
                format: Some("PNG".to_string()),
            },
            IptvOrgLogoItem {
                channel: "RTL.hu".to_string(),
                url: "https://cdn.example.com/rtl-hu-iptv.png".to_string(),
                format: Some("PNG".to_string()),
            },
            IptvOrgLogoItem {
                channel: "RTL.int".to_string(),
                url: "https://cdn.example.com/rtl-int-iptv.png".to_string(),
                format: Some("PNG".to_string()),
            },
            IptvOrgLogoItem {
                channel: "RTL.fr".to_string(),
                url: "https://cdn.example.com/rtl-fr-iptv.png".to_string(),
                format: Some("PNG".to_string()),
            },
        ]);
        let wiki_country = vec![
            LogoSearchResult {
                url: "https://upload.wikimedia.org/rtl-hu-1.svg".to_string(),
                thumb_url: "https://upload.wikimedia.org/rtl-hu-1.svg".to_string(),
                source_name: "Wikimedia Commons".to_string(),
                format: "SVG".to_string(),
                title: "RTL_Hungary_Official_2022.svg".to_string(),
            },
            LogoSearchResult {
                url: "https://upload.wikimedia.org/rtl-hu-2.svg".to_string(),
                thumb_url: "https://upload.wikimedia.org/rtl-hu-2.svg".to_string(),
                source_name: "Wikimedia Commons".to_string(),
                format: "SVG".to_string(),
                title: "RTL.svg".to_string(),
            },
        ];
        let wiki_global = vec![LogoSearchResult {
            url: "https://upload.wikimedia.org/rtl-global.svg".to_string(),
            thumb_url: "https://upload.wikimedia.org/rtl-global.svg".to_string(),
            source_name: "Wikimedia Commons".to_string(),
            format: "SVG".to_string(),
            title: "RTL_Group.svg".to_string(),
        }];

        let results = assemble_manual_logo_search_results(
            Some(&tv_idx),
            Some(&iptv_idx),
            wiki_country,
            wiki_global,
            "RTL",
            "rtl",
            "HU",
        );

        let urls: Vec<&str> = results.iter().map(|r| r.url.as_str()).collect();
        assert_eq!(
            urls,
            vec![
                // Bucket 1: tv-logo local (JW sorted: exact rtl-hu before rtl-gold-hu)
                "https://raw.githubusercontent.com/tv-logo/tv-logos/main/countries/hungary/rtl-hu.png",
                "https://raw.githubusercontent.com/tv-logo/tv-logos/main/countries/hungary/rtl-gold-hu.png",
                // Bucket 2: tv-logo int
                "https://raw.githubusercontent.com/tv-logo/tv-logos/main/countries/international/rtl-int.png",
                // Bucket 3: iptv-org local (github blob duplicate of rtl-hu.png was deduplicated!)
                "https://cdn.example.com/rtl-hu-iptv.png",
                // Bucket 4: iptv-org int
                "https://cdn.example.com/rtl-int-iptv.png",
                // Bucket 5: tv-logo global
                "https://raw.githubusercontent.com/tv-logo/tv-logos/main/countries/germany/rtl-de.png",
                // Bucket 6: iptv-org global
                "https://cdn.example.com/rtl-fr-iptv.png",
                // Bucket 7: Wikimedia country (MediaWiki relevance order preserved: rtl-hu-1 stays before rtl-hu-2!)
                "https://upload.wikimedia.org/rtl-hu-1.svg",
                "https://upload.wikimedia.org/rtl-hu-2.svg",
                // Bucket 8: Wikimedia global
                "https://upload.wikimedia.org/rtl-global.svg",
            ]
        );
        assert_eq!(results[3].source_name, "iptv-org");
        assert_eq!(results[4].source_name, "iptv-org (int)");
        assert_eq!(results[6].source_name, "iptv-org (global)");
        assert_eq!(results[7].source_name, "Wikimedia Commons");
        assert_eq!(results[9].source_name, "Wikimedia Commons (global)");
    }

    #[test]
    fn test_images_db_direct_join() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute("ATTACH DATABASE ':memory:' AS images_db", []).unwrap();
        conn.execute_batch(
            "CREATE TABLE images_db.images (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                sha256 TEXT NOT NULL UNIQUE,
                mime_type TEXT NOT NULL,
                byte_size INTEGER NOT NULL,
                data TEXT NOT NULL,
                created_at TEXT NOT NULL
            );
            CREATE TABLE images_db.image_urls (
                url TEXT PRIMARY KEY,
                image_id INTEGER NOT NULL,
                image_type TEXT NOT NULL,
                created_at TEXT NOT NULL
            );",
        ).unwrap();

        conn.execute(
            "INSERT INTO images_db.images (sha256, mime_type, byte_size, data, created_at)
             VALUES ('hash123', 'image/png', 100, 'data:image/png;base64,sample', '2026-11-14')",
            [],
        ).unwrap();
        let img_id = conn.last_insert_rowid();

        conn.execute(
            "INSERT INTO images_db.image_urls (url, image_id, image_type, created_at)
             VALUES ('https://example.com/logo.png', ?1, 'logo', '2026-11-14')",
            params![img_id],
        ).unwrap();

        conn.execute(
            "CREATE TABLE channels (id TEXT, source_id TEXT, name TEXT, icon TEXT);",
            [],
        ).unwrap();
        conn.execute(
            "INSERT INTO channels VALUES ('ch1', 's1', 'Channel 1', 'https://example.com/logo.png');",
            [],
        ).unwrap();

        let data: String = conn.query_row(
            "SELECT img.data FROM channels c
             LEFT JOIN images_db.image_urls iu ON iu.url = c.icon
             LEFT JOIN images_db.images img ON img.id = iu.image_id
             WHERE c.id = 'ch1'",
            [],
            |r| r.get(0),
        ).unwrap();

        assert_eq!(data, "data:image/png;base64,sample");
    }

    #[test]
    fn test_wal_cleanup_to_delete_mode() {
        let temp_dir = std::env::temp_dir();
        let db_path = temp_dir.join("epg_test_wal_cleanup.db");
        let wal_path = temp_dir.join("epg_test_wal_cleanup.db-wal");
        let shm_path = temp_dir.join("epg_test_wal_cleanup.db-shm");

        let _ = std::fs::remove_file(&db_path);
        let _ = std::fs::remove_file(&wal_path);
        let _ = std::fs::remove_file(&shm_path);

        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch("PRAGMA journal_mode = WAL; CREATE TABLE t (x TEXT); INSERT INTO t VALUES ('hello');").unwrap();

        // Checkpoint and switch back to DELETE
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA journal_mode = DELETE;").unwrap();
        drop(conn);

        // WAL and SHM files should be gone or 0-byte, and DB has the data
        let conn2 = Connection::open(&db_path).unwrap();
        let val: String = conn2.query_row("SELECT x FROM t", [], |r| r.get(0)).unwrap();
        assert_eq!(val, "hello");
        drop(conn2);

        assert!(!wal_path.exists() || std::fs::metadata(&wal_path).map(|m| m.len()).unwrap_or(1) == 0);
        let _ = std::fs::remove_file(&db_path);
        let _ = std::fs::remove_file(&wal_path);
        let _ = std::fs::remove_file(&shm_path);
    }

    #[test]
    fn test_xmltv_to_epoch() {
        assert_eq!(xmltv_to_epoch("19700101000000 +0000"), Some(0));
        assert_eq!(xmltv_to_epoch("20261118200000 +0100"), xmltv_to_epoch("20261118190000 +0000"));
        assert_eq!(xmltv_to_epoch("20261118200000 -0500"), xmltv_to_epoch("20261119010000 +0000"));
        assert_eq!(xmltv_to_epoch("202611182000"), xmltv_to_epoch("20261118200000 +0000"));
        assert_eq!(xmltv_to_epoch("20240229120000Z"), xmltv_to_epoch("20240229120000 +0000"));
        assert_eq!(xmltv_to_epoch("invalid"), None);
    }

    #[test]
    fn test_normalise_for_match_diacritics() {
        assert_eq!(normalise_for_match("A mi kis falunk"), "a mi kis falunk");
        assert_eq!(normalise_for_match("Őrült szerelem: 2. rész!"), "orult szerelem 2 resz");
        assert_eq!(normalise_for_match("  Dr. Csont (Bones)  "), "dr csont bones");
    }

    #[test]
    fn test_validate_http_url() {
        assert!(validate_http_url("https://trakt.tv/activate").is_ok());
        assert!(validate_http_url("http://localhost:8080").is_ok());
        assert!(validate_http_url("file:///C:/Windows/System32/calc.exe").is_err());
        assert!(validate_http_url("javascript:alert(1)").is_err());
        assert!(validate_http_url("cmd.exe").is_err());
    }

    #[test]
    fn test_get_cached_logo_query_without_view() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute("ATTACH DATABASE ':memory:' AS images_db", []).unwrap();
        conn.execute_batch(
            "CREATE TABLE images_db.images (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                sha256 TEXT NOT NULL UNIQUE,
                mime_type TEXT NOT NULL,
                byte_size INTEGER NOT NULL,
                data TEXT NOT NULL,
                created_at TEXT NOT NULL
            );
            CREATE TABLE images_db.image_urls (
                url TEXT PRIMARY KEY,
                image_id INTEGER NOT NULL,
                image_type TEXT NOT NULL,
                created_at TEXT NOT NULL
            );",
        ).unwrap();
        conn.execute(
            "INSERT INTO images_db.images (sha256, mime_type, byte_size, data, created_at)
             VALUES ('abc', 'image/jpeg', 10, 'data:image/jpeg;base64,xyz', '2026-11-18')",
            [],
        ).unwrap();
        let img_id = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO images_db.image_urls (url, image_id, image_type, created_at)
             VALUES ('https://image.tmdb.org/t/p/original/test.jpg', ?1, 'poster', '2026-11-18')",
            params![img_id],
        ).unwrap();

        let res: Option<String> = conn.query_row(
            "SELECT img.data FROM images_db.image_urls iu
             JOIN images_db.images img ON img.id = iu.image_id
             WHERE iu.url = ?1",
            params!["https://image.tmdb.org/t/p/original/test.jpg"],
            |row| row.get(0),
        ).ok();
        assert_eq!(res.as_deref(), Some("data:image/jpeg;base64,xyz"));
    }

    #[test]
    fn test_import_xmltv_deduplicates_programmes_and_keeps_best() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrations::run_migrations(&conn, None).unwrap();

        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<tv>
  <channel id="398"><display-name>SkyShowtime 1</display-name></channel>
  <channel id="399"><display-name>SkyShowtime 2</display-name></channel>
  <programme start="20261124200000 +0000" stop="20261124205000 +0000" channel="398">
    <title lang="hu">Tulsa királya</title>
    <desc lang="hu">IV / 5. rész</desc>
  </programme>
  <programme start="20261125232000 +0000" stop="20261126001000 +0000" channel="398">
    <title lang="hu">Tulsa királya</title>
    <desc lang="hu">IV / 5. rész</desc>
  </programme>
  <programme start="20261125232000 +0000" stop="20261126001000 +0000" channel="398">
    <title lang="hu">Tulsa királya</title>
    <desc lang="hu">IV / 5. rész</desc>
  </programme>
  <programme start="20261128234500 +0000" stop="20261128234500 +0000" channel="398">
    <title lang="hu">Tulsa királya</title>
    <desc lang="hu">Rövid</desc>
  </programme>
  <programme start="20261129004500 +0100" stop="20261129013500 +0100" channel="398">
    <title lang="hu">Tulsa királya</title>
    <desc lang="hu"></desc>
  </programme>
  <programme start="20261125232000 +0000" stop="20261126001000 +0000" channel="399">
    <title lang="hu">Tulsa királya</title>
    <desc lang="hu">Másik csatorna</desc>
  </programme>
</tv>"#;

        let tx = conn.transaction().unwrap();
        import_xmltv_into_tx(&tx, "porthu", xml).unwrap();
        tx.commit().unwrap();

        let ch398_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM programmes WHERE source_id = 'porthu' AND channel_id = '398'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(ch398_count, 3, "5 XML entries on channel 398 must deduplicate to 3 distinct airings");

        // Nov 29 entry had a zero-duration entry with desc "Rövid" followed by a valid-duration entry with empty desc:
        // valid duration must win while preserving the non-empty description.
        let (stop_ts, desc): (i64, String) = conn
            .query_row(
                "SELECT stop_ts, desc FROM programmes WHERE source_id = 'porthu' AND channel_id = '398' AND start_ts = ?1",
                params![xmltv_to_epoch("20261128234500 +0000").unwrap()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(stop_ts, xmltv_to_epoch("20261129013500 +0100").unwrap());
        assert_eq!(desc, "Rövid");

        let ch399_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM programmes WHERE source_id = 'porthu' AND channel_id = '399'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(ch399_count, 1);
    }

    #[test]
    fn test_import_xmltv_repairs_30m_dummy_stops_duplicates_and_zero_durations() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrations::run_migrations(&conn, None).unwrap();

        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<tv>
  <channel id="5-star-max"><display-name>5-Star MAX</display-name></channel>
  <channel id="bbc-news"><display-name>BBC News</display-name></channel>
  <channel id="amc"><display-name>AMC</display-name></channel>
  <channel id="auto"><display-name>Auto Motor</display-name></channel>
  <channel id="m4plus"><display-name>M4 Sport+</display-name></channel>
  <channel id="dazn1"><display-name>DAZN 1</display-name></channel>

  <!-- 30m dummy stop leaving a gap across midnight/day boundary -->
  <programme start="20261126030800 +0000" stop="20261126033800 +0000" channel="5-star-max">
    <title>The Hangover Part II</title>
  </programme>
  <programme start="20261126045000 +0000" stop="20261126064700 +0000" channel="5-star-max">
    <title>Time Bandits</title>
  </programme>

  <!-- 30m dummy stop overlapping next day's first show -->
  <programme start="20261126034500 +0000" stop="20261126041500 +0000" channel="bbc-news">
    <title>BBC Sport</title>
  </programme>
  <programme start="20261126040000 +0000" stop="20261126043000 +0000" channel="bbc-news">
    <title>BBC News</title>
  </programme>

  <!-- Midnight-spanning show truncated to 30m (23:00 -> 23:30 instead of 00:55 next day) -->
  <programme start="20261125220000 +0000" stop="20261125223000 +0000" channel="amc">
    <title>Az árnyékember</title>
  </programme>
  <programme start="20261125235500 +0000" stop="20261126015000 +0000" channel="amc">
    <title>Cliffhanger</title>
  </programme>

  <!-- Duplicate start where first entry has 30m dummy stop and second has real 15m stop -->
  <programme start="20261125044500 +0000" stop="20261125051500 +0000" channel="auto">
    <title>Vorfahrt</title>
    <desc>Same desc</desc>
  </programme>
  <programme start="20261125044500 +0000" stop="20261125050000 +0000" channel="auto">
    <title>Vorfahrt</title>
    <desc>Same desc</desc>
  </programme>
  <programme start="20261125050000 +0000" stop="20261125051500 +0000" channel="auto">
    <title>Die 7</title>
  </programme>

  <!-- Multi-day off-air gap (>12h) must NOT be stretched -->
  <programme start="20261129190000 +0000" stop="20261129193000 +0000" channel="m4plus">
    <title>Skating</title>
  </programme>
  <programme start="20261205130000 +0000" stop="20261205140000 +0000" channel="m4plus">
    <title>F2</title>
  </programme>

  <!-- Zero-duration programme with simultaneous start tie followed by next show -->
  <programme start="20261127192500 +0000" stop="20261127192500 +0000" channel="dazn1">
    <title>NCAA</title>
  </programme>
  <programme start="20261127192500 +0000" stop="20261127192500 +0000" channel="dazn1">
    <title>Ligue 1</title>
  </programme>
  <programme start="20261127203000 +0000" stop="20261127220000 +0000" channel="dazn1">
    <title>NHL</title>
  </programme>

  <!-- Empty title must be skipped -->
  <programme start="20261124073548 +0000" stop="20261124073548 +0000" channel="dazn1">
    <title></title>
  </programme>
</tv>"#;

        let tx = conn.transaction().unwrap();
        import_xmltv_into_tx(&tx, "test_src", xml).unwrap();
        tx.commit().unwrap();

        let get_stop = |ch: &str, title: &str| -> (String, i64) {
            conn.query_row(
                "SELECT stop, stop_ts FROM programmes WHERE source_id = 'test_src' AND channel_id = ?1 AND title = ?2",
                params![ch, title],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
        };

        let (s, ts) = get_stop("5-star-max", "The Hangover Part II");
        assert_eq!(s, "20261126045000 +0000");
        assert_eq!(ts, xmltv_to_epoch("20261126045000 +0000").unwrap());

        let (s, ts) = get_stop("bbc-news", "BBC Sport");
        assert_eq!(s, "20261126040000 +0000");
        assert_eq!(ts, xmltv_to_epoch("20261126040000 +0000").unwrap());

        let (s, ts) = get_stop("amc", "Az árnyékember");
        assert_eq!(s, "20261125235500 +0000");
        assert_eq!(ts, xmltv_to_epoch("20261125235500 +0000").unwrap());

        let (s, ts) = get_stop("auto", "Vorfahrt");
        assert_eq!(s, "20261125050000 +0000");
        assert_eq!(ts, xmltv_to_epoch("20261125050000 +0000").unwrap());

        let (s, _) = get_stop("m4plus", "Skating");
        assert_eq!(s, "20261129193000 +0000", "multi-day off-air gap must not be stretched");

        let (s, _) = get_stop("dazn1", "NCAA");
        assert_eq!(s, "20261127203000 +0000");
        let (s, _) = get_stop("dazn1", "Ligue 1");
        assert_eq!(s, "20261127203000 +0000");

        let empty_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM programmes WHERE source_id = 'test_src' AND TRIM(title) = ''",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(empty_count, 0);
    }

    #[test]
    fn test_import_xmltv_extracts_self_closing_channel_icons() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrations::run_migrations(&conn, None).unwrap();

        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<tv>
  <channel id="ch1">
    <display-name>M1 HD</display-name>
    <icon src="https://example.com/m1.png?a=1&amp;b=2" />
  </channel>
  <channel id="ch2">
    <icon src="https://example.com/rtl.png"></icon>
    <display-name>RTL</display-name>
  </channel>
  <programme start="20261125100000 +0000" stop="20261125110000 +0000" channel="ch1">
    <title>Híradó</title>
    <icon src="https://example.com/prog-icon.png" />
    <desc>Esti hírek</desc>
  </programme>
</tv>"#;

        let tx = conn.transaction().unwrap();
        import_xmltv_into_tx(&tx, "src1", xml).unwrap();
        tx.commit().unwrap();

        let (name1, icon1): (String, String) = conn
            .query_row(
                "SELECT name, icon FROM channels WHERE source_id = 'src1' AND id = 'ch1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(name1, "M1 HD");
        assert_eq!(icon1, "https://example.com/m1.png?a=1&b=2");

        let (name2, icon2): (String, String) = conn
            .query_row(
                "SELECT name, icon FROM channels WHERE source_id = 'src1' AND id = 'ch2'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(name2, "RTL");
        assert_eq!(icon2, "https://example.com/rtl.png");

        let (prog_title, prog_desc): (String, String) = conn
            .query_row(
                "SELECT title, desc FROM programmes WHERE source_id = 'src1' AND channel_id = 'ch1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(prog_title, "Híradó");
        assert_eq!(prog_desc, "Esti hírek");
    }

    #[test]
    fn test_decode_xmltv_bytes_non_utf8_plain_and_gzip() {
        use flate2::write::GzEncoder;
        use flate2::Compression;
        use std::io::Write;

        let sample = "<?xml version=\"1.0\" encoding=\"ISO-8859-2\"?><tv><channel id=\"1\"><display-name>Árvíztűrő tükörfúrógép</display-name></channel></tv>";
        let (iso_bytes, _, had_errors) = encoding_rs::ISO_8859_2.encode(sample);
        assert!(!had_errors);

        // Plain ISO-8859-2
        let decoded_plain = decode_xmltv_bytes(&iso_bytes).unwrap();
        assert!(decoded_plain.contains("Árvíztűrő tükörfúrógép"));

        // Gzipped ISO-8859-2
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(&iso_bytes).unwrap();
        let gz_bytes = gz.finish().unwrap();
        let decoded_gz = decode_xmltv_bytes(&gz_bytes).unwrap();
        assert!(decoded_gz.contains("Árvíztűrő tükörfúrógép"));

        // Windows-1250
        let win_sample = "<?xml version='1.0' encoding='windows-1250'?><tv><title>Műsorfüzet ŐŰ</title></tv>";
        let (win_bytes, _, had_errors2) = encoding_rs::WINDOWS_1250.encode(win_sample);
        assert!(!had_errors2);
        let decoded_win = decode_xmltv_bytes(&win_bytes).unwrap();
        assert!(decoded_win.contains("Műsorfüzet ŐŰ"));

        // Invalid UTF-8 without encoding header must fail cleanly
        assert!(decode_xmltv_bytes(&[0x3c, 0x74, 0x76, 0x3e, 0xff, 0xfe]).is_err());
    }

    #[test]
    fn test_source_sort_position_serde_and_all_favorites_ordering() {
        // Legacy backup JSON without sortPosition must deserialize cleanly
        let legacy_json = r#"{"id":"s1","name":"Src 1","url":"https://a.test/epg.xml","lastDownloaded":null,"countryCode":"HU","timeOffset":0}"#;
        let parsed: Source = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(parsed.sort_position, None);

        // New JSON with sortPosition preserves it
        let new_json = r#"{"id":"s2","name":"Src 2","url":"https://b.test/epg.xml","lastDownloaded":null,"countryCode":"HU","timeOffset":0,"sortPosition":2}"#;
        let parsed2: Source = serde_json::from_str(new_json).unwrap();
        assert_eq!(parsed2.sort_position, Some(2));

        // Verify COALESCE(s.sort_position, s.rowid) ordering
        let conn = Connection::open_in_memory().unwrap();
        migrations::run_migrations(&conn, None).unwrap();
        conn.execute(
            "INSERT INTO sources (id, name, url, sort_position) VALUES ('s_first_inserted', 'First', 'https://a', 10)",
            [],
        ).unwrap();
        conn.execute(
            "INSERT INTO sources (id, name, url, sort_position) VALUES ('s_second_inserted', 'Second', 'https://b', 1)",
            [],
        ).unwrap();
        conn.execute("INSERT INTO channels (id, source_id, name, icon) VALUES ('c1', 's_first_inserted', 'Ch1', '')", []).unwrap();
        conn.execute("INSERT INTO channels (id, source_id, name, icon) VALUES ('c2', 's_second_inserted', 'Ch2', '')", []).unwrap();
        conn.execute("INSERT INTO channel_user_settings (source_id, channel_id, is_favorite) VALUES ('s_first_inserted', 'c1', 1)", []).unwrap();
        conn.execute("INSERT INTO channel_user_settings (source_id, channel_id, is_favorite) VALUES ('s_second_inserted', 'c2', 1)", []).unwrap();

        let mut stmt = conn.prepare(
            "SELECT c.source_id
             FROM channels c
             JOIN sources s ON s.id = c.source_id
             JOIN channel_user_settings cus ON cus.source_id = c.source_id AND cus.channel_id = c.id
             WHERE cus.is_favorite = 1 AND COALESCE(cus.is_hidden, 0) = 0
             ORDER BY COALESCE(s.sort_position, s.rowid) ASC"
        ).unwrap();
        let ordered: Vec<String> = stmt.query_map([], |r| r.get(0)).unwrap().flatten().collect();
        assert_eq!(ordered, vec!["s_second_inserted", "s_first_inserted"]);
    }

    #[test]
    fn test_deduplicate_logos_protects_channel_icons_and_cleans_orphans() {
        let conn = Connection::open_in_memory().unwrap();
        migrations::run_migrations(&conn, None).unwrap();
        conn.execute("ATTACH DATABASE ':memory:' AS images_db", []).unwrap();
        conn.execute_batch(
            "CREATE TABLE images_db.images (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                sha256 TEXT NOT NULL UNIQUE,
                mime_type TEXT NOT NULL,
                byte_size INTEGER NOT NULL,
                data TEXT NOT NULL,
                created_at TEXT NOT NULL
            );
            CREATE TABLE images_db.image_urls (
                url TEXT PRIMARY KEY,
                image_id INTEGER NOT NULL,
                image_type TEXT NOT NULL,
                created_at TEXT NOT NULL,
                FOREIGN KEY (image_id) REFERENCES images(id) ON DELETE CASCADE
            );"
        ).unwrap();

        // Image 1: shared by active channels.icon (url_ch1) and custom_icon (url_custom1)
        conn.execute("INSERT INTO images_db.images (id, sha256, mime_type, byte_size, data, created_at) VALUES (1, 'h1', 'image/png', 5000, 'data:image/png;base64,A', datetime('now'))", []).unwrap();
        conn.execute("INSERT INTO images_db.image_urls (url, image_id, image_type, created_at) VALUES ('https://xmltv.test/ch1-very-long-url.png', 1, 'logo', datetime('now'))", []).unwrap();
        conn.execute("INSERT INTO images_db.image_urls (url, image_id, image_type, created_at) VALUES ('https://c.test/1.png', 1, 'logo', datetime('now'))", []).unwrap();
        conn.execute("INSERT INTO channels (id, source_id, name, icon) VALUES ('c1', 's1', 'Ch1', 'https://xmltv.test/ch1-very-long-url.png')", []).unwrap();
        conn.execute("INSERT INTO channel_user_settings (source_id, channel_id, custom_icon) VALUES ('s1', 'c2', 'https://c.test/1.png')", []).unwrap();

        // Image 2: two active channels.icon URLs -> BOTH must be protected!
        conn.execute("INSERT INTO images_db.images (id, sha256, mime_type, byte_size, data, created_at) VALUES (2, 'h2', 'image/png', 4000, 'data:image/png;base64,B', datetime('now'))", []).unwrap();
        conn.execute("INSERT INTO images_db.image_urls (url, image_id, image_type, created_at) VALUES ('https://a.test/2.png', 2, 'logo', datetime('now'))", []).unwrap();
        conn.execute("INSERT INTO images_db.image_urls (url, image_id, image_type, created_at) VALUES ('https://b.test/2.png', 2, 'logo', datetime('now'))", []).unwrap();
        conn.execute("INSERT INTO channels (id, source_id, name, icon) VALUES ('c3', 's1', 'Ch3', 'https://a.test/2.png')", []).unwrap();
        conn.execute("INSERT INTO channels (id, source_id, name, icon) VALUES ('c4', 's2', 'Ch4', 'https://b.test/2.png')", []).unwrap();

        // Image 3: completely orphaned logo (no channel or custom_icon references it)
        conn.execute("INSERT INTO images_db.images (id, sha256, mime_type, byte_size, data, created_at) VALUES (3, 'h3', 'image/png', 3000, 'data:image/png;base64,C', datetime('now'))", []).unwrap();
        conn.execute("INSERT INTO images_db.image_urls (url, image_id, image_type, created_at) VALUES ('https://orphan.test/3.png', 3, 'logo', datetime('now'))", []).unwrap();

        // Image 4: poster -> must never be touched
        conn.execute("INSERT INTO images_db.images (id, sha256, mime_type, byte_size, data, created_at) VALUES (4, 'h4', 'image/jpeg', 9000, 'data:image/jpeg;base64,P', datetime('now'))", []).unwrap();
        conn.execute("INSERT INTO images_db.image_urls (url, image_id, image_type, created_at) VALUES ('https://image.tmdb.org/p4.jpg', 4, 'poster', datetime('now'))", []).unwrap();

        let report = find_duplicate_logos_inner(&conn).unwrap();
        let expected_saved = "https://c.test/1.png".len() as i64
            + "https://orphan.test/3.png".len() as i64
            + 3000;
        assert_eq!(report.redundant_count, 2);
        assert_eq!(report.potential_saved_bytes, expected_saved);

        let res = deduplicate_logos_inner(&conn).unwrap();
        assert_eq!(res.removed_urls, 2);
        assert_eq!(res.removed_images, 1);
        assert_eq!(res.freed_bytes, expected_saved);

        // Active channels.icon URL for image 1 MUST still exist, and custom_icon was repointed to it
        let ch1_exists: i64 = conn.query_row(
            "SELECT COUNT(*) FROM images_db.image_urls WHERE url = 'https://xmltv.test/ch1-very-long-url.png'",
            [],
            |r| r.get(0),
        ).unwrap();
        assert_eq!(ch1_exists, 1);

        let updated_custom: String = conn.query_row(
            "SELECT custom_icon FROM channel_user_settings WHERE source_id = 's1' AND channel_id = 'c2'",
            [],
            |r| r.get(0),
        ).unwrap();
        assert_eq!(updated_custom, "https://xmltv.test/ch1-very-long-url.png");

        // Both active channels.icon URLs for image 2 MUST still exist
        let img2_urls: i64 = conn.query_row(
            "SELECT COUNT(*) FROM images_db.image_urls WHERE image_id = 2",
            [],
            |r| r.get(0),
        ).unwrap();
        assert_eq!(img2_urls, 2);

        // Orphaned image 3 is gone, poster image 4 is intact
        let img3_exists: i64 = conn.query_row("SELECT COUNT(*) FROM images_db.images WHERE id = 3", [], |r| r.get(0)).unwrap();
        let img4_exists: i64 = conn.query_row("SELECT COUNT(*) FROM images_db.images WHERE id = 4", [], |r| r.get(0)).unwrap();
        assert_eq!(img3_exists, 0);
        assert_eq!(img4_exists, 1);
    }

    #[cfg(windows)]
    #[test]
    fn test_tmdb_key_dpapi_migration_and_export_exclusion() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrations::run_migrations(&conn, None).unwrap();
        let store = trakt::secret::default_secret_store();

        let secret = "tmdb_secret_bearer_token_987654";
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('tmdb_api_key', ?1)",
            params![secret],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('language', 'hungarian')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('trakt_secure_foo', 'trakt_blob')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('google_secure_bar', 'google_blob')",
            [],
        )
        .unwrap();

        migrate_plaintext_tmdb_api_key(&mut conn, store.as_ref()).unwrap();

        // Plaintext row must be gone; encrypted blob must differ from plaintext and decrypt cleanly
        let legacy_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM settings WHERE key = 'tmdb_api_key'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(legacy_count, 0);

        let raw_blob: String = conn
            .query_row("SELECT value FROM settings WHERE key = 'tmdb_secure_key'", [], |r| r.get(0))
            .unwrap();
        assert_ne!(raw_blob, secret);
        assert_eq!(
            load_tmdb_api_key_with_store(&conn, store.as_ref()).as_deref(),
            Some(secret)
        );

        // Export JSON must never contain the TMDB key or any protected/internal setting keys
        let backup = export_settings_from_conn(&conn).unwrap();
        let json = serde_json::to_string(&backup).unwrap();
        assert!(!json.contains(secret), "Export JSON leaked plaintext TMDB key");
        assert!(!json.contains(&raw_blob), "Export JSON leaked encrypted TMDB blob");
        assert!(!backup.settings.contains_key("tmdb_api_key"));
        assert!(!backup.settings.contains_key("tmdb_secure_key"));
        assert!(!backup.settings.contains_key("trakt_secure_foo"));
        assert!(!backup.settings.contains_key("google_secure_bar"));
        assert_eq!(backup.settings.get("language").map(String::as_str), Some("hungarian"));

        // get_settings must also hide protected/internal keys
        let visible = get_settings_from_conn(&conn).unwrap();
        assert!(!visible.contains_key("tmdb_api_key"));
        assert!(!visible.contains_key("tmdb_secure_key"));
        assert!(!visible.contains_key("trakt_secure_foo"));
        assert!(!visible.contains_key("google_secure_bar"));
        assert_eq!(visible.get("language").map(String::as_str), Some("hungarian"));

        // set_setting must block all sensitive keys
        assert!(set_setting_in_conn(&conn, "tmdb_api_key", "x").is_err());
        assert!(set_setting_in_conn(&conn, "tmdb_secure_key", "x").is_err());
        assert!(set_setting_in_conn(&conn, "trakt_secure_tok", "x").is_err());
        assert!(set_setting_in_conn(&conn, "google_secure_tok", "x").is_err());
        assert!(set_setting_in_conn(&conn, "theme", "dark").is_ok());
    }

    #[test]
    fn test_import_settings_filters_sensitive_keys_and_rolls_back_on_error() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrations::run_migrations(&conn, None).unwrap();

        conn.execute("INSERT INTO favorites (title) VALUES ('Existing Fav')", []).unwrap();
        conn.execute("INSERT INTO settings (key, value) VALUES ('theme', 'dark')", []).unwrap();

        // 1. Valid import ignores all sensitive/internal keys
        let mut incoming_settings = HashMap::new();
        incoming_settings.insert("language".to_string(), "english".to_string());
        incoming_settings.insert("tmdb_api_key".to_string(), "leaked".to_string());
        incoming_settings.insert("tmdb_secure_key".to_string(), "blob1".to_string());
        incoming_settings.insert("trakt_secure_tok".to_string(), "blob2".to_string());
        incoming_settings.insert("google_secure_tok".to_string(), "blob3".to_string());
        incoming_settings.insert("lng_hash_english".to_string(), "fakehash".to_string());

        let valid_backup = BackupData {
            version: 1,
            exported_at: "2026-11-25".to_string(),
            sources: vec![],
            favorites: vec!["New Fav".to_string()],
            channel_user_settings: vec![],
            channel_orders: vec![],
            channel_sort_presets: vec![],
            settings: incoming_settings,
        };
        import_settings_into_conn(&mut conn, valid_backup).unwrap();

        let lang: String = conn
            .query_row("SELECT value FROM settings WHERE key = 'language'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(lang, "english");
        for blocked in ["tmdb_api_key", "tmdb_secure_key", "trakt_secure_tok", "google_secure_tok"] {
            let cnt: i64 = conn
                .query_row("SELECT COUNT(*) FROM settings WHERE key = ?1", params![blocked], |r| r.get(0))
                .unwrap();
            assert_eq!(cnt, 0, "Blocked key {} must not be imported", blocked);
        }

        // 2. Failing SQL inside import_settings (duplicate preset id) must return Err and roll back favorites & settings
        let bad_backup = BackupData {
            version: 1,
            exported_at: "2026-11-25".to_string(),
            sources: vec![],
            favorites: vec!["Should Rollback".to_string()],
            channel_user_settings: vec![],
            channel_orders: vec![],
            channel_sort_presets: vec![
                SortPreset {
                    id: 1,
                    name: "P1".to_string(),
                    source_id: "s1".to_string(),
                    channel_order: vec!["c1".to_string()],
                    created_at: Some("2026-11-25".to_string()),
                },
                SortPreset {
                    id: 1, // Duplicate PRIMARY KEY triggers SQLite constraint error
                    name: "P2".to_string(),
                    source_id: "s1".to_string(),
                    channel_order: vec!["c2".to_string()],
                    created_at: Some("2026-11-25".to_string()),
                },
            ],
            settings: HashMap::from([("language".to_string(), "should_rollback".to_string())]),
        };
        assert!(import_settings_into_conn(&mut conn, bad_backup).is_err());

        // Favorites and settings must still reflect the previous committed state
        let fav: String = conn
            .query_row("SELECT title FROM favorites LIMIT 1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(fav, "New Fav");
        let lang_after: String = conn
            .query_row("SELECT value FROM settings WHERE key = 'language'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(lang_after, "english");
    }

    #[test]
    fn test_maintain_database_prunes_and_vacuums_preserving_manual_rows() {
        let temp_dir = std::env::temp_dir();
        let db_path = temp_dir.join("epg_test_maintain_epg.db");
        let img_path = temp_dir.join("epg_test_maintain_images.db");
        let _ = fs::remove_file(&db_path);
        let _ = fs::remove_file(&img_path);

        let conn = Connection::open(&db_path).unwrap();
        migrations::run_migrations(&conn, None).unwrap();
        conn.execute(
            &format!("ATTACH DATABASE '{}' AS images_db", img_path.to_string_lossy().replace('\'', "''")),
            [],
        )
        .unwrap();
        conn.execute_batch(
            "CREATE TABLE images_db.images (id INTEGER PRIMARY KEY AUTOINCREMENT, sha256 TEXT NOT NULL UNIQUE, mime_type TEXT NOT NULL, byte_size INTEGER NOT NULL, data TEXT NOT NULL, created_at TEXT NOT NULL);
             CREATE TABLE images_db.image_urls (url TEXT PRIMARY KEY, image_id INTEGER NOT NULL, image_type TEXT NOT NULL, created_at TEXT NOT NULL);",
        )
        .unwrap();

        // Populate large expired trakt_http_cache row so VACUUM visibly shrinks the file
        let big_body = "x".repeat(250_000);
        conn.execute(
            "INSERT INTO trakt_http_cache (key, etag, body, fetched_at, ttl_seconds, page_count)
             VALUES ('/calendars/my/shows/2020-01-01/32', NULL, ?1, '2020-01-01T00:00:00Z', 60, 0)",
            params![big_body],
        )
        .unwrap();
        // Expired automatic negative vs permanent manual negative
        conn.execute(
            "INSERT INTO tmdb_cache (query_title, lang, media_type, is_manual, updated_at)
             VALUES ('auto_expired', 'hu-HU', 'none', 0, '2020-01-01 00:00:00'),
                    ('manual_keep', 'hu-HU', 'none', 1, '2020-01-01 00:00:00')",
            [],
        )
        .unwrap();
        // One orphan image + one referenced image
        conn.execute(
            "INSERT INTO images_db.images (id, sha256, mime_type, byte_size, data, created_at)
             VALUES (1, 'keep_h', 'image/png', 10, 'data:image/png;base64,AAAA', datetime('now')),
                    (2, 'orphan_h', 'image/png', 100000, ?1, datetime('now'))",
            params![format!("data:image/png;base64,{}", "A".repeat(100_000))],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO images_db.image_urls (url, image_id, image_type, created_at)
             VALUES ('https://example.com/a.png', 1, 'logo', datetime('now'))",
            [],
        )
        .unwrap();

        let stats_before = get_database_stats_inner(&conn, Some(&db_path), Some(&img_path));
        assert_eq!(stats_before.expired_http_cache_rows, 1);
        assert_eq!(stats_before.expired_tmdb_negative_rows, 1);
        assert_eq!(stats_before.orphaned_image_rows, 1);

        let res = maintain_database_inner(&conn, Some(&db_path), Some(&img_path)).unwrap();
        assert_eq!(res.pruned_http_cache, 1);
        assert_eq!(res.pruned_tmdb_negatives, 1);
        assert_eq!(res.pruned_orphan_images, 1);
        assert_eq!(res.converted_blob_images, 1);
        assert!(res.after_bytes < res.before_bytes, "VACUUM must shrink disk size");
        assert!(res.freed_bytes > 100_000);

        let manual_still_exists: i64 = conn
            .query_row("SELECT COUNT(*) FROM tmdb_cache WHERE query_title = 'manual_keep'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(manual_still_exists, 1, "Manual negative marker must survive maintenance");

        drop(conn);
        let _ = fs::remove_file(&db_path);
        let _ = fs::remove_file(&img_path);
    }

    #[test]
    fn test_images_db_blob_storage_and_legacy_text_conversion() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute("ATTACH DATABASE ':memory:' AS images_db", []).unwrap();
        conn.execute_batch(
            "CREATE TABLE images_db.images (id INTEGER PRIMARY KEY AUTOINCREMENT, sha256 TEXT NOT NULL UNIQUE, mime_type TEXT NOT NULL, byte_size INTEGER NOT NULL, data BLOB NOT NULL, created_at TEXT NOT NULL);
             CREATE TABLE images_db.image_urls (url TEXT PRIMARY KEY, image_id INTEGER NOT NULL, image_type TEXT NOT NULL, created_at TEXT NOT NULL);",
        )
        .unwrap();

        let raw_png: &[u8] = b"\x89PNG\r\n\x1a\nhello";
        use base64::Engine;
        let expected_uri = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(raw_png)
        );

        // 1. Native BLOB row
        conn.execute(
            "INSERT INTO images_db.images (id, sha256, mime_type, byte_size, data, created_at)
             VALUES (1, 'blob_h', 'image/png', ?1, ?2, datetime('now'))",
            params![raw_png.len() as i64, raw_png],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO images_db.image_urls (url, image_id, image_type, created_at)
             VALUES ('https://example.com/blob.png', 1, 'logo', datetime('now'))",
            [],
        )
        .unwrap();

        // 2. Legacy base64 TEXT row
        conn.execute(
            "INSERT INTO images_db.images (id, sha256, mime_type, byte_size, data, created_at)
             VALUES (2, 'text_h', 'image/png', 999, ?1, datetime('now'))",
            params![expected_uri],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO images_db.image_urls (url, image_id, image_type, created_at)
             VALUES ('https://example.com/text.png', 2, 'poster', datetime('now'))",
            [],
        )
        .unwrap();

        // Both read identically as data URIs
        assert_eq!(
            read_cached_image_data_uri(&conn, "https://example.com/blob.png").as_deref(),
            Some(expected_uri.as_str())
        );
        assert_eq!(
            read_cached_image_data_uri(&conn, "https://example.com/text.png").as_deref(),
            Some(expected_uri.as_str())
        );

        // Converting legacy TEXT rows turns id=2 into raw BLOB and fixes byte_size
        let converted = convert_legacy_text_images_to_blobs(&conn);
        assert_eq!(converted, 1);
        let (kind, size): (String, i64) = conn
            .query_row(
                "SELECT typeof(data), byte_size FROM images_db.images WHERE id = 2",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(kind, "blob");
        assert_eq!(size, raw_png.len() as i64);
        assert_eq!(
            read_cached_image_data_uri(&conn, "https://example.com/text.png").as_deref(),
            Some(expected_uri.as_str())
        );
        // Second conversion pass is a no-op
        assert_eq!(convert_legacy_text_images_to_blobs(&conn), 0);
    }

    #[test]
    fn test_channel_export_row_deserializes_bool_and_int() {
        let json_bool = r#"{
            "sourceId": "s1", "sourceName": "Src", "sourceUrl": "https://a.test",
            "channelId": "c1", "channelName": "Ch1",
            "isFavorite": true, "isHidden": false,
            "position": 0, "customIcon": null, "customName": null
        }"#;
        let row_bool: ChannelExportRow = serde_json::from_str(json_bool).unwrap();
        assert_eq!(row_bool.is_favorite, 1);
        assert_eq!(row_bool.is_hidden, 0);

        let json_int = r#"{
            "sourceId": "s1", "sourceName": "Src", "sourceUrl": "https://a.test",
            "channelId": "c1", "channelName": "Ch1",
            "isFavorite": 1, "isHidden": 1,
            "position": 2, "customIcon": null, "customName": null
        }"#;
        let row_int: ChannelExportRow = serde_json::from_str(json_int).unwrap();
        assert_eq!(row_int.is_favorite, 1);
        assert_eq!(row_int.is_hidden, 1);
    }

    #[test]
    fn test_import_xmltv_handles_cdata_and_rolls_back_on_malformed_xml() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrations::run_migrations(&conn, None).unwrap();

        let valid_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <tv>
          <channel id="ch1">
            <display-name><![CDATA[RTL Klub & HD]]></display-name>
            <display-name>101</display-name>
          </channel>
          <programme start="20261125200000 +0100" stop="20261125210000 +0100" channel="ch1">
            <title><![CDATA[Film & Barátai]]></title>
            <title lang="en">Movie &amp; Friends</title>
            <desc><![CDATA[Izgalmas <akció> leírás]]></desc>
          </programme>
        </tv>"#;

        {
            let tx = conn.transaction().unwrap();
            import_xmltv_into_tx(&tx, "src1", valid_xml).unwrap();
            tx.commit().unwrap();
        }

        let ch_name: String = conn
            .query_row("SELECT name FROM channels WHERE id = 'ch1' AND source_id = 'src1'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ch_name, "RTL Klub & HD");

        let (title, desc): (String, String) = conn
            .query_row("SELECT title, desc FROM programmes WHERE source_id = 'src1'", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!(title, "Film & Barátai");
        assert_eq!(desc, "Izgalmas <akció> leírás");

        // Malformed XML must return Err and preserve existing channels/programmes
        let broken_xml = r#"<?xml version="1.0"?><tv><channel id="ch2"><display-name>Broken</channel></tv>"#;
        {
            let tx = conn.transaction().unwrap();
            assert!(import_xmltv_into_tx(&tx, "src1", broken_xml).is_err());
        }
        let preserved_cnt: i64 = conn
            .query_row("SELECT COUNT(*) FROM programmes WHERE source_id = 'src1'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(preserved_cnt, 1, "Failed XML import must not wipe existing EPG data");
    }

    #[test]
    fn test_detect_and_validate_image_mime() {
        assert_eq!(
            detect_and_validate_image_mime(Some("application/octet-stream"), b"\x89PNG\r\n\x1a\n1234").unwrap(),
            "image/png"
        );
        assert_eq!(
            detect_and_validate_image_mime(Some("text/plain"), b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>").unwrap(),
            "image/svg+xml"
        );
        assert!(detect_and_validate_image_mime(Some("text/html; charset=utf-8"), b"<!DOCTYPE html><html>404</html>").is_err());
        assert!(detect_and_validate_image_mime(Some("image/png"), b"<html>not an image</html>").is_err());
        assert!(detect_and_validate_image_mime(Some("application/json"), b"{\"error\":\"not found\"}").is_err());
        assert!(detect_and_validate_image_mime(Some("image/png"), &[]).is_err());
    }

    #[test]
    fn test_get_image_cache_stats_does_not_double_count_deduped_images() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute("ATTACH DATABASE ':memory:' AS images_db", []).unwrap();
        conn.execute_batch(
            "CREATE TABLE images_db.images (id INTEGER PRIMARY KEY AUTOINCREMENT, sha256 TEXT NOT NULL UNIQUE, mime_type TEXT NOT NULL, byte_size INTEGER NOT NULL, data BLOB NOT NULL, created_at TEXT NOT NULL);
             CREATE TABLE images_db.image_urls (url TEXT PRIMARY KEY, image_id INTEGER NOT NULL, image_type TEXT NOT NULL, created_at TEXT NOT NULL);
             INSERT INTO images_db.images (id, sha256, mime_type, byte_size, data, created_at) VALUES (1, 'h1', 'image/png', 1000, X'89504E47', datetime('now'));
             INSERT INTO images_db.image_urls (url, image_id, image_type, created_at) VALUES
                ('https://a.test/1.png', 1, 'logo', datetime('now')),
                ('https://b.test/1.png', 1, 'logo', datetime('now'));",
        )
        .unwrap();

        let stats = get_image_cache_stats_from_conn(&conn);
        assert_eq!(stats.logo_count, 2);
        assert_eq!(stats.logo_bytes, 1000, "Shared deduplicated image must only be counted once");
        assert_eq!(stats.total_bytes, 1000);
    }

    #[test]
    fn test_delete_source_cleans_all_favorites_orders_without_wildcard_collision() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrations::run_migrations(&conn, None).unwrap();
        conn.execute_batch(
            "INSERT INTO sources (id, name, url) VALUES ('src_1', 'S1', 'https://a'), ('srcX1', 'SX', 'https://b');
             INSERT INTO channel_orders (source_id, channel_id, position) VALUES
                ('src_1', 'c1', 0),
                ('__ALL_FAVORITES__', 'src_1::c1', 0),
                ('__ALL_FAVORITES__', 'srcX1::c1', 1);",
        )
        .unwrap();

        delete_source_in_conn(&mut conn, "src_1").unwrap();

        let remaining: Vec<String> = conn
            .prepare("SELECT channel_id FROM channel_orders WHERE source_id = '__ALL_FAVORITES__'")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(remaining, vec!["srcX1::c1".to_string()]);
    }

    #[test]
    fn test_epgimg_protocol_url_and_raw_bytes_lookup() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE images (id INTEGER PRIMARY KEY AUTOINCREMENT, sha256 TEXT NOT NULL UNIQUE, mime_type TEXT NOT NULL, byte_size INTEGER NOT NULL, data BLOB NOT NULL, created_at TEXT NOT NULL);",
        )
        .unwrap();

        let raw_png: &[u8] = b"\x89PNG\r\n\x1a\nraw";
        let sha_blob = "a".repeat(64);
        let sha_text = "b".repeat(64);
        use base64::Engine;
        let legacy_uri = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(raw_png)
        );
        conn.execute(
            "INSERT INTO images (sha256, mime_type, byte_size, data, created_at) VALUES (?1, 'image/png', ?2, ?3, datetime('now'))",
            params![sha_blob, raw_png.len() as i64, raw_png],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO images (sha256, mime_type, byte_size, data, created_at) VALUES (?1, 'image/png', ?2, ?3, datetime('now'))",
            params![sha_text, legacy_uri.len() as i64, legacy_uri],
        )
        .unwrap();

        assert_eq!(read_image_bytes_by_sha256(&conn, &sha_blob), Some(("image/png".to_string(), raw_png.to_vec())));
        assert_eq!(read_image_bytes_by_sha256(&conn, &sha_text), Some(("image/png".to_string(), raw_png.to_vec())));
        assert_eq!(read_image_bytes_by_sha256(&conn, &"c".repeat(64)), None);
        assert!(image_protocol_url(&sha_blob).ends_with(&sha_blob));
    }

    #[test]
    fn test_deduplicate_logos_protects_trakt_profile_avatar() {
        let conn = Connection::open_in_memory().unwrap();
        migrations::run_migrations(&conn, None).unwrap();
        conn.execute("ATTACH DATABASE ':memory:' AS images_db", []).unwrap();
        conn.execute_batch(
            "CREATE TABLE images_db.images (id INTEGER PRIMARY KEY AUTOINCREMENT, sha256 TEXT NOT NULL UNIQUE, mime_type TEXT NOT NULL, byte_size INTEGER NOT NULL, data BLOB NOT NULL, created_at TEXT NOT NULL);
             CREATE TABLE images_db.image_urls (url TEXT PRIMARY KEY, image_id INTEGER NOT NULL, image_type TEXT NOT NULL, created_at TEXT NOT NULL);",
        )
        .unwrap();

        let avatar_url = "https://secure.gravatar.com/avatar/d9c5857db48d3484721af9a3c802b294?s=256&r=pg";
        let profile = trakt::auth::TraktProfile {
            username: "tester".to_string(),
            slug: Some("tester".to_string()),
            name: Some("Tester".to_string()),
            vip: false,
            vip_ep: false,
            joined_at: None,
            avatar_url: Some(avatar_url.to_string()),
            watchlist_limit: None,
        };
        trakt::auth::save_cached_profile(&conn, &profile).unwrap();

        // Simulate legacy avatar cached with image_type = 'logo'
        conn.execute(
            "INSERT INTO images_db.images (id, sha256, mime_type, byte_size, data, created_at)
             VALUES (1, 'b2ac208e1ab0920a69485ecfae1f85cbc2d207855c6cc3aae453e488d8c7cd98', 'image/png', 40500, X'89504E47', datetime('now'))",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO images_db.image_urls (url, image_id, image_type, created_at)
             VALUES (?1, 1, 'logo', datetime('now'))",
            params![avatar_url],
        )
        .unwrap();

        let report = find_duplicate_logos_inner(&conn).unwrap();
        assert_eq!(report.duplicate_groups.len(), 0, "Trakt avatar must not be reported as duplicate/orphan");
        assert_eq!(report.redundant_count, 0);

        let res = deduplicate_logos_inner(&conn).unwrap();
        assert_eq!(res.removed_urls, 0);
        assert_eq!(res.removed_images, 0);

        let new_type: String = conn
            .query_row(
                "SELECT image_type FROM images_db.image_urls WHERE url = ?1",
                params![avatar_url],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(new_type, "avatar", "Legacy avatar row should be reclassified as 'avatar'");
    }

    #[tokio::test]
    async fn test_update_source_epg_etag_304_skips_redownload_and_reparse() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let hits = std::sync::Arc::new(AtomicUsize::new(0));
        let hits_srv = hits.clone();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else { break };
                let h = hits_srv.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).to_lowercase();
                    h.fetch_add(1, Ordering::SeqCst);
                    if req.contains("if-none-match: \"epg-v1\"") {
                        let resp = "HTTP/1.1 304 Not Modified\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                        let _ = socket.write_all(resp.as_bytes()).await;
                    } else {
                        let xml = r#"<?xml version="1.0"?><tv><channel id="c1"><display-name>Ch 1</display-name></channel><programme start="20261125200000 +0100" stop="20261125210000 +0100" channel="c1"><title>Show</title></programme></tv>"#;
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nETag: \"epg-v1\"\r\nLast-Modified: Wed, 25 Nov 2026 12:00:00 GMT\r\nContent-Type: application/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            xml.len(),
                            xml
                        );
                        let _ = socket.write_all(resp.as_bytes()).await;
                    }
                });
            }
        });

        let state = trakt::tests::make_test_state("http://127.0.0.1:1".into(), "http://127.0.0.1:1".into());
        let url = format!("http://{}/epg.xml", addr);
        {
            let conn = state.db.lock().await;
            conn.execute(
                "INSERT INTO sources (id, name, url) VALUES ('s1', 'Test', ?1)",
                params![url],
            )
            .unwrap();
        }

        // First download: 200 OK -> imports channel and stores ETag
        update_source_epg_inner(&state, "s1", &url).await.unwrap();
        {
            let conn = state.db.lock().await;
            let (etag, lm): (Option<String>, Option<String>) = conn
                .query_row("SELECT etag, last_modified FROM sources WHERE id = 's1'", [], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .unwrap();
            assert_eq!(etag.as_deref(), Some("\"epg-v1\""));
            assert_eq!(lm.as_deref(), Some("Wed, 25 Nov 2026 12:00:00 GMT"));
        }

        // Second download: sends If-None-Match -> receives 304 Not Modified and preserves data
        update_source_epg_inner(&state, "s1", &url).await.unwrap();
        assert_eq!(hits.load(Ordering::SeqCst), 2);
        {
            let conn = state.db.lock().await;
            let ch_cnt: i64 = conn
                .query_row("SELECT COUNT(*) FROM channels WHERE source_id = 's1'", [], |r| r.get(0))
                .unwrap();
            assert_eq!(ch_cnt, 1, "304 Not Modified must keep existing imported channels intact");
        }
    }

    #[tokio::test]
    async fn test_cache_logo_single_flight_and_negative_cache() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let ok_hits = std::sync::Arc::new(AtomicUsize::new(0));
        let err_hits = std::sync::Arc::new(AtomicUsize::new(0));
        let ok_srv = ok_hits.clone();
        let err_srv = err_hits.clone();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else { break };
                let ok_h = ok_srv.clone();
                let err_h = err_srv.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 2048];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let path = req.lines().next().unwrap_or("").split_whitespace().nth(1).unwrap_or("");
                    if path == "/ok.png" {
                        ok_h.fetch_add(1, Ordering::SeqCst);
                        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
                        let body: &[u8] = b"\x89PNG\r\n\x1a\n123456";
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = socket.write_all(hdr.as_bytes()).await;
                        let _ = socket.write_all(body).await;
                    } else {
                        err_h.fetch_add(1, Ordering::SeqCst);
                        let resp = "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                        let _ = socket.write_all(resp.as_bytes()).await;
                    }
                });
            }
        });

        let state = trakt::tests::make_test_state("http://127.0.0.1:1".into(), "http://127.0.0.1:1".into());
        {
            let conn = state.db.lock().await;
            conn.execute("ATTACH DATABASE ':memory:' AS images_db", []).unwrap();
            conn.execute_batch(
                "CREATE TABLE images_db.images (id INTEGER PRIMARY KEY AUTOINCREMENT, sha256 TEXT NOT NULL UNIQUE, mime_type TEXT NOT NULL, byte_size INTEGER NOT NULL, data BLOB NOT NULL, created_at TEXT NOT NULL);
                 CREATE TABLE images_db.image_urls (url TEXT PRIMARY KEY, image_id INTEGER NOT NULL, image_type TEXT NOT NULL, created_at TEXT NOT NULL);
                 CREATE TABLE images_db.failed_logo_cache (url TEXT PRIMARY KEY, status_code INTEGER, error TEXT NOT NULL, failed_at INTEGER NOT NULL, expires_at INTEGER NOT NULL);",
            )
            .unwrap();
        }

        // 3 concurrent calls for the same valid URL -> only 1 HTTP request via single_flight_shared
        let ok_url = format!("http://{}/ok.png", addr);
        let (r1, r2, r3) = tokio::join!(
            cache_logo_inner(&state, ok_url.clone()),
            cache_logo_inner(&state, ok_url.clone()),
            cache_logo_inner(&state, ok_url.clone()),
        );
        assert!(r1.is_ok() && r2.is_ok() && r3.is_ok());
        assert_eq!(ok_hits.load(Ordering::SeqCst), 1, "Concurrent identical logo downloads must coalesce");

        // 403 error is stored in negative cache -> second passive call skips HTTP completely
        let bad_url = format!("http://{}/missing.png", addr);
        assert!(cache_logo_inner(&state, bad_url.clone()).await.is_err());
        assert!(cache_logo_inner(&state, bad_url.clone()).await.is_err());
        assert_eq!(err_hits.load(Ordering::SeqCst), 1, "403 logo must be served from negative cache on passive retry");

        // Explicit force_retry bypasses negative cache and hits HTTP again
        assert!(cache_logo_with_type_inner(&state, bad_url.clone(), None, true).await.is_err());
        assert_eq!(err_hits.load(Ordering::SeqCst), 2, "force_retry must bypass negative cache");
    }

    #[test]
    fn test_wikimedia_host_detection_and_retry_after_backoff() {
        assert!(is_wikimedia_host("upload.wikimedia.org"));
        assert!(is_wikimedia_host("commons.wikimedia.org"));
        assert!(is_wikimedia_host("en.wikipedia.org"));
        assert!(!is_wikimedia_host("raw.githubusercontent.com"));
        assert!(!is_wikimedia_host("notwikimedia.org"));
        assert!(WIKIMEDIA_USER_AGENT.starts_with("EPGViewer/"));
        assert!(!WIKIMEDIA_USER_AGENT.contains("Mozilla/5.0"));

        let hdr_2 = reqwest::header::HeaderValue::from_static("2");
        assert_eq!(
            compute_rate_limit_wait(Some(&hdr_2), 0, true),
            std::time::Duration::from_secs(2)
        );
        let hdr_huge = reqwest::header::HeaderValue::from_static("120");
        assert_eq!(
            compute_rate_limit_wait(Some(&hdr_huge), 0, true),
            std::time::Duration::from_secs(MAX_LOGO_RETRY_AFTER_SECS)
        );
        assert_eq!(
            compute_rate_limit_wait(None, 0, true),
            std::time::Duration::from_millis(3000)
        );
        assert_eq!(
            compute_rate_limit_wait(None, 1, true),
            std::time::Duration::from_millis(6000)
        );
        assert_eq!(
            compute_rate_limit_wait(None, 0, false),
            std::time::Duration::from_millis(2000)
        );
    }

    #[tokio::test]
    async fn test_cache_logo_retries_429_with_retry_after_and_succeeds() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let hits = std::sync::Arc::new(AtomicUsize::new(0));
        let hits_srv = hits.clone();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else { break };
                let h = hits_srv.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 2048];
                    let _ = socket.read(&mut buf).await;
                    let n = h.fetch_add(1, Ordering::SeqCst);
                    if n == 0 {
                        let resp = "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                        let _ = socket.write_all(resp.as_bytes()).await;
                    } else {
                        let body: &[u8] = b"\x89PNG\r\n\x1a\nretryok";
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = socket.write_all(hdr.as_bytes()).await;
                        let _ = socket.write_all(body).await;
                    }
                });
            }
        });

        let state = trakt::tests::make_test_state("http://127.0.0.1:1".into(), "http://127.0.0.1:1".into());
        {
            let conn = state.db.lock().await;
            conn.execute("ATTACH DATABASE ':memory:' AS images_db", []).unwrap();
            conn.execute_batch(
                "CREATE TABLE images_db.images (id INTEGER PRIMARY KEY AUTOINCREMENT, sha256 TEXT NOT NULL UNIQUE, mime_type TEXT NOT NULL, byte_size INTEGER NOT NULL, data BLOB NOT NULL, created_at TEXT NOT NULL);
                 CREATE TABLE images_db.image_urls (url TEXT PRIMARY KEY, image_id INTEGER NOT NULL, image_type TEXT NOT NULL, created_at TEXT NOT NULL);
                 CREATE TABLE images_db.failed_logo_cache (url TEXT PRIMARY KEY, status_code INTEGER, error TEXT NOT NULL, failed_at INTEGER NOT NULL, expires_at INTEGER NOT NULL);",
            )
            .unwrap();
        }

        let url = format!("http://{}/rate-limited.png", addr);
        let res = cache_logo_with_type_inner(&state, url, None, true).await;
        assert!(res.is_ok(), "Expected 429 retry to succeed, got {:?}", res);
        assert_eq!(hits.load(Ordering::SeqCst), 2, "Should hit 429 once then succeed on retry");
    }

    #[test]
    fn test_update_setting_key_is_protected() {
        assert!(is_internal_or_protected_setting_key(updater::SETTING_LAST_CHECKED_AT));
        assert!(!is_internal_or_protected_setting_key("language"));
    }

    #[test]
    fn test_resolve_initial_window_title_follows_saved_language_and_falls_back() {
        let conn = Connection::open_in_memory().unwrap();
        migrations::run_migrations(&conn, None).unwrap();

        // No saved language -> defaults to Hungarian
        assert_eq!(
            resolve_initial_window_title(&conn),
            extract_app_title(EMBEDDED_HUNGARIAN_LNG).unwrap()
        );

        // Saved English language -> English title
        set_setting_in_conn(&conn, "language", "english").unwrap();
        assert_eq!(
            resolve_initial_window_title(&conn),
            extract_app_title(EMBEDDED_ENGLISH_LNG).unwrap()
        );

        // Custom app_title in DB is respected
        conn.execute(
            "UPDATE app_languages SET content = ?1 WHERE lang = 'english'",
            params![r#"{"app_title": "Custom Guide Title"}"#],
        )
        .unwrap();
        assert_eq!(resolve_initial_window_title(&conn), "Custom Guide Title");

        // Corrupted JSON in DB falls back to embedded language title
        conn.execute(
            "UPDATE app_languages SET content = 'not-json' WHERE lang = 'english'",
            [],
        )
        .unwrap();
        assert_eq!(
            resolve_initial_window_title(&conn),
            extract_app_title(EMBEDDED_ENGLISH_LNG).unwrap()
        );
    }

    #[test]
    fn test_query_favorite_programmes_airings_filters_sources_hidden_and_past() {
        let conn = Connection::open_in_memory().unwrap();
        migrations::run_migrations(&conn, None).unwrap();

        conn.execute_batch(
            "INSERT INTO sources (id, name, url, country_code, time_offset, sort_position) VALUES
                ('s1', 'Forrás 1', 'https://a', 'HU', 0, 0),
                ('s2', 'Forrás 2', 'https://b', 'EN', 1, 1);
             INSERT INTO channels (id, source_id, name, icon) VALUES
                ('c1', 's1', 'M1', ''),
                ('c2', 's1', 'Rejtett', ''),
                ('c3', 's2', 'HBO', '');
             INSERT INTO channel_user_settings (source_id, channel_id, is_favorite, is_hidden, custom_name) VALUES
                ('s1', 'c1', 1, 0, 'M1 HD'),
                ('s1', 'c2', 0, 1, NULL),
                ('s2', 'c3', 0, 0, NULL);
             INSERT INTO favorites (title) VALUES ('Kedvenc Film'), ('Másik Műsor');
             INSERT INTO programmes (channel_id, source_id, start, stop, title, desc, title_norm, start_ts, stop_ts) VALUES
                ('c1', 's1', '20261125100000 +0000', '20261125110000 +0000', 'Kedvenc Film', 'Múltbeli', 'kedvenc film', 1000, 1100),
                ('c1', 's1', '20261126200000 +0000', '20261126210000 +0000', 'Kedvenc Film', 'Jövőbeli 1', 'kedvenc film', 2000, 2100),
                ('c1', 's1', '20261126200000 +0000', '20261126210000 +0000', 'Kedvenc Film', 'Duplikátum', 'kedvenc film', 2000, 2100),
                ('c2', 's1', '20261126200000 +0000', '20261126210000 +0000', 'Kedvenc Film', 'Rejtett csatorna', 'kedvenc film', 2000, 2100),
                ('c3', 's2', '20261126220000 +0000', '20261126230000 +0000', 'Másik Műsor', 'S2 adás', 'masik musor', 2200, 2300),
                ('c1', 's1', '20261126230000 +0000', '20261126233000 +0000', 'Nem Kedvenc', 'Egyéb', 'nem kedvenc', 2400, 2500);",
        )
        .unwrap();

        let now_ts = 1500;

        // Upcoming across all sources: excludes past (1100 < 1500), hidden (c2), non-favorite, and deduplicates c1/2000
        let all_upcoming = query_favorite_programmes_airings(&conn, None, false, now_ts).unwrap();
        assert_eq!(all_upcoming.len(), 2);
        assert_eq!(all_upcoming[0].channel_name, "M1 HD");
        assert_eq!(all_upcoming[0].source_name, "Forrás 1");
        assert_eq!(all_upcoming[1].source_id, "s2");
        assert_eq!(all_upcoming[1].time_offset, 1);

        // Include past: adds the 1000..1100 airing
        let all_with_past = query_favorite_programmes_airings(&conn, Some("__ALL_SOURCES__"), true, now_ts).unwrap();
        assert_eq!(all_with_past.len(), 3);

        // Filter by specific source s2
        let s2_only = query_favorite_programmes_airings(&conn, Some("s2"), false, now_ts).unwrap();
        assert_eq!(s2_only.len(), 1);
        assert_eq!(s2_only[0].title, "Másik Műsor");

        // Filter by favorite channels only (__ALL_FAVORITES__)
        let fav_ch_only = query_favorite_programmes_airings(&conn, Some("__ALL_FAVORITES__"), false, now_ts).unwrap();
        assert_eq!(fav_ch_only.len(), 1);
        assert_eq!(fav_ch_only[0].channel_id, "c1");
    }

    #[test]
    fn test_mobile_epg_ipc_queries_channel_now_and_search() {
        let conn = Connection::open_in_memory().unwrap();
        migrations::run_migrations(&conn, None).unwrap();
        conn.execute("ATTACH DATABASE ':memory:' AS images_db", []).unwrap();
        conn.execute_batch(
            "CREATE TABLE images_db.images (id INTEGER PRIMARY KEY AUTOINCREMENT, sha256 TEXT NOT NULL UNIQUE, mime_type TEXT NOT NULL, byte_size INTEGER NOT NULL, data BLOB NOT NULL, created_at TEXT NOT NULL);
             CREATE TABLE images_db.image_urls (url TEXT PRIMARY KEY, image_id INTEGER NOT NULL, image_type TEXT NOT NULL, created_at TEXT NOT NULL);
             CREATE TABLE images_db.failed_logo_cache (url TEXT PRIMARY KEY, status_code INTEGER, error TEXT NOT NULL, failed_at INTEGER NOT NULL, expires_at INTEGER NOT NULL);",
        )
        .unwrap();

        conn.execute_batch(
            "INSERT INTO sources (id, name, url, country_code, time_offset, sort_position) VALUES
                ('s1', 'Forrás 1', 'https://a', 'HU', 1, 0);
             INSERT INTO channels (id, source_id, name, icon) VALUES
                ('c1', 's1', 'M1', 'https://img/m1.png'),
                ('c2', 's1', 'Rejtett', '');
             INSERT INTO channel_user_settings (source_id, channel_id, is_favorite, is_hidden, custom_name) VALUES
                ('s1', 'c1', 1, 0, 'M1 HD'),
                ('s1', 'c2', 0, 1, NULL);
             INSERT INTO programmes (channel_id, source_id, start, stop, title, desc, title_norm, start_ts, stop_ts) VALUES
                ('c1', 's1', '20261205230000 +0100', '20261206010000 +0100', 'Éjféli Film', 'Izgalmas thriller', 'ejfeli film', 1796508000, 1796515200),
                ('c1', 's1', '20261206193000 +0100', '20261206200000 +0100', 'Híradó', 'Esti hírek és időjárás', 'hirado', 1796581800, 1796583600),
                ('c1', 's1', '20261210200000 +0100', '20261210210000 +0100', 'Későbbi Műsor', 'Jövő heti adás', 'kesobbi musor', 1796929200, 1796932800),
                ('c2', 's1', '20261206193000 +0100', '20261206200000 +0100', 'Híradó', 'Rejtett csatornán', 'hirado', 1796581800, 1796583600);",
        )
        .unwrap();

        // 1. Single-day query returns nearby programmes and excludes distant days (2026-12-10)
        let day_progs = query_channel_programmes_inner(&conn, "s1", "c1", Some("2026-12-06")).unwrap();
        assert_eq!(day_progs.len(), 2);
        assert_eq!(day_progs[0].title, "Éjféli Film");
        assert_eq!(day_progs[1].title, "Híradó");

        // 2. Multi-day query (None) returns all days for that channel
        let all_progs = query_channel_programmes_inner(&conn, "s1", "c1", None).unwrap();
        assert_eq!(all_progs.len(), 3);

        // 3. __ALL_FAVORITES__ composite channel ID support
        let fav_progs = query_channel_programmes_inner(&conn, "__ALL_FAVORITES__", "s1::c1", Some("2026-12-06")).unwrap();
        assert_eq!(fav_progs.len(), 2);
        assert_eq!(fav_progs[0].channel, "s1::c1");
        assert_eq!(fav_progs[0].time_offset, Some(1));

        // 4. get_source_channels_with_now merges currently airing programme
        let with_now = query_source_channels_with_now_inner(&conn, "s1", 1796582400).unwrap();
        assert_eq!(with_now.len(), 2);
        let c1_now = with_now.iter().find(|c| c.channel.id == "c1").unwrap();
        assert_eq!(c1_now.now_title.as_deref(), Some("Híradó"));
        assert_eq!(c1_now.now_start_ts, Some(1796581800));

        // 5. search_epg_programmes is accent-insensitive, excludes hidden channels, and respects limit
        let hits = search_epg_programmes_inner(&conn, "s1", "hirado", Some("2026-12-06"), 50).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].channel_id, "c1");
        assert_eq!(hits[0].channel_name, "M1 HD");

        // Description fallback match + __ALL_FAVORITES__ composite channel_id
        let desc_hits = search_epg_programmes_inner(&conn, "__ALL_FAVORITES__", "thriller", None, 1).unwrap();
        assert_eq!(desc_hits.len(), 1);
        assert_eq!(desc_hits[0].channel_id, "s1::c1");
    }

    #[test]
    fn test_wal_mode_concurrent_ro_and_checkpoint() {
        let dir = std::env::temp_dir().join(format!(
            "epg_test_wal_{}_{}",
            std::process::id(),
            trakt::now_epoch_secs()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut rw = open_and_init_db(&dir).unwrap();
        let mode: String = rw
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mode.to_lowercase(), "wal");

        let ro = rusqlite::Connection::open_with_flags(
            dir.join("epg.db"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
                | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX
                | rusqlite::OpenFlags::SQLITE_OPEN_URI,
        )
        .unwrap();
        let img_uri = format!(
            "file:{}?mode=ro",
            dir.join("images.db")
                .to_string_lossy()
                .replace('\\', "/")
                .replace('%', "%25")
                .replace('?', "%3F")
                .replace('#', "%23")
        );
        ro.execute("ATTACH DATABASE ?1 AS images_db", params![img_uri])
            .unwrap();
        ro.execute_batch("PRAGMA query_only = ON; PRAGMA busy_timeout = 5000;")
            .unwrap();

        // Concurrent RO read succeeds even while RW holds an active write transaction
        {
            let tx = rw.transaction().unwrap();
            tx.execute(
                "INSERT INTO sources (id, name, url, country_code, time_offset) VALUES ('s1', 'Src', 'https://x', 'HU', 0)",
                [],
            )
            .unwrap();
            let ro_count_during_tx: i64 = ro
                .query_row("SELECT COUNT(*) FROM sources", [], |r| r.get(0))
                .unwrap();
            assert_eq!(ro_count_during_tx, 0);
            tx.commit().unwrap();
        }

        let ro_count_after: i64 = ro
            .query_row("SELECT COUNT(*) FROM sources", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ro_count_after, 1);

        checkpoint_wal_truncate(&rw);
        drop(ro);
        drop(rw);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn test_epg_window_meta_active_channels_and_search_grid() {
        let state = trakt::tests::make_test_state(
            "http://127.0.0.1:1".into(),
            "http://127.0.0.1:1".into(),
        );
        {
            let conn = state.db.lock().await;
            conn.execute("ATTACH DATABASE ':memory:' AS images_db", []).unwrap();
            conn.execute_batch(
                "CREATE TABLE images_db.images (id INTEGER PRIMARY KEY AUTOINCREMENT, sha256 TEXT NOT NULL UNIQUE, mime_type TEXT NOT NULL, byte_size INTEGER NOT NULL, data BLOB NOT NULL, created_at TEXT NOT NULL);
                 CREATE TABLE images_db.image_urls (url TEXT PRIMARY KEY, image_id INTEGER NOT NULL, image_type TEXT NOT NULL, created_at TEXT NOT NULL);
                 CREATE TABLE images_db.failed_logo_cache (url TEXT PRIMARY KEY, status_code INTEGER, error TEXT NOT NULL, failed_at INTEGER NOT NULL, expires_at INTEGER NOT NULL);",
            )
            .unwrap();

            // 2026-12-06 00:00:00 UTC = 1796515200
            // 2026-12-07 00:00:00 UTC = 1796601600
            conn.execute_batch(
                "INSERT INTO sources (id, name, url, country_code, time_offset, sort_position) VALUES
                    ('s1', 'US Source', 'https://a', 'US', -2, 0),
                    ('s2', 'HU Source', 'https://b', 'HU', 1, 1);
                 INSERT INTO channels (id, source_id, name, icon) VALUES
                    ('c1', 's1', 'HBO', ''),
                    ('c2', 's1', 'Hidden Ch', ''),
                    ('c3', 's1', 'Inactive Ch', ''),
                    ('c4', 's2', 'M1', '');
                 INSERT INTO channel_user_settings (source_id, channel_id, is_favorite, is_hidden) VALUES
                    ('s1', 'c1', 1, 0),
                    ('s1', 'c2', 0, 1);
                 INSERT INTO programmes (channel_id, source_id, start, stop, title, desc, start_ts, stop_ts) VALUES
                    ('c1', 's1', '20261206120000 +0000', '20261206130000 +0000', 'Stranger Things S01E01', 'Sci-fi', 1796558400, 1796562000),
                    ('c1', 's1', '20261206200000 +0000', '', 'Esti Híradó', 'Hírek', 1796587200, NULL),
                    ('c2', 's1', '20261206150000 +0000', '20261206160000 +0000', 'Hidden Show', 'Desc', 1796569200, 1796572800),
                    ('c4', 's2', '20261206180000 +0000', '20261206190000 +0000', 'Sport Híradó', 'Meccs', 1796580000, 1796583600);
                 INSERT OR REPLACE INTO settings (key, value) VALUES ('trakt_enabled', 'true');
                 INSERT INTO trakt_watchlist_cache (trakt_id, media_type, title, title_hu, aliases_json, year, tmdb_id, poster_path, listed_at, updated_at)
                 VALUES (104439, 'show', 'Stranger Things', 'Stranger Things', NULL, 2016, 66732, NULL, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');",
            )
            .unwrap();
        }
        let _ = trakt::matcher::rebuild_title_index(&state).await;

        let day_start = 1796515200i64;
        let day_end = 1796601600i64;

        let meta = {
            let conn = state.db.lock().await;
            query_source_epg_meta_inner(&conn, "s1", day_start, day_end, 0).unwrap()
        };
        assert_eq!(meta.time_offset, -2);
        assert_eq!(meta.dates, vec!["2026-12-06"]);
        assert_eq!(meta.active_channel_ids.len(), 2); // c1 and c2
        assert!(!meta.active_channel_ids.contains(&"c3".to_string()));
        // 1796558400 + (-2 * 3600) = 1796551200
        assert_eq!(meta.earliest_actual_start_ts, Some(1796558400 - 7200));

        // Window query with stop_ts NULL fallback (+1800) and time_offset (-7200)
        let mut win = {
            let conn = state.db.lock().await;
            query_epg_window_inner(&conn, "s1", &["c1".to_string()], day_start, day_end).unwrap()
        };
        let unique_titles: Vec<String> = win.iter().map(|w| w.title.clone()).collect();
        let matched = trakt::matcher::match_titles_for_state(&state, &unique_titles).await;
        for w in &mut win {
            w.is_trakt_watchlist = matched.contains(&w.title);
        }
        assert_eq!(win.len(), 2);
        assert_eq!(win[0].start_ts, 1796558400 - 7200);
        assert!(win[0].is_trakt_watchlist);
        assert_eq!(win[1].start_ts, 1796587200 - 7200);
        assert_eq!(win[1].stop_ts, (1796587200 + 1800) - 7200);
        assert!(!win[1].is_trakt_watchlist);

        // Search grid accent-insensitive + fuzzy + excludes hidden c2
        {
            let conn = state.db.lock().await;
            let res_accent = search_epg_grid_inner(&conn, "s1", "hirado", day_start, day_end, true).unwrap();
            assert_eq!(res_accent.matched_channel_ids, vec!["c1"]);
            assert_eq!(res_accent.first_hit.as_ref().unwrap().title, "Esti Híradó");

            let res_hidden = search_epg_grid_inner(&conn, "s1", "Hidden Show", day_start, day_end, true).unwrap();
            assert!(res_hidden.matched_channel_ids.is_empty());

            // __ALL_FAVORITES__ composite channel IDs
            let fav_win = query_epg_window_inner(&conn, "__ALL_FAVORITES__", &["s1::c1".to_string()], day_start, day_end).unwrap();
            assert_eq!(fav_win.len(), 2);
            assert_eq!(fav_win[0].channel_id, "s1::c1");

            let fav_active = query_day_active_channels_inner(&conn, "__ALL_FAVORITES__", day_start, day_end).unwrap();
            assert_eq!(fav_active.active_channel_ids, vec!["s1::c1"]);
        }
    }

    #[test]
    fn test_streaming_encoding_decode_reader_and_parse_xmltv_reader() {
        struct TinyChunkReader<'a> {
            data: &'a [u8],
            pos: usize,
            max_chunk: usize,
        }
        impl std::io::Read for TinyChunkReader<'_> {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                if self.pos >= self.data.len() {
                    return Ok(0);
                }
                let n = (self.data.len() - self.pos).min(self.max_chunk).min(buf.len());
                buf[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
                self.pos += n;
                Ok(n)
            }
        }

        // Windows-1250 XMLTV read in 7-byte chunks -> tests streaming encoding conversion + parsing
        let header = b"<?xml version=\"1.0\" encoding=\"windows-1250\"?><tv><channel id=\"ch1\"><display-name>M1</display-name></channel><programme channel=\"ch1\" start=\"20261206100000 +0100\" stop=\"20261206110000 +0100\"><title>H\xedrad\xf3 \xe9s \xfaj</title><desc>\xd5sz</desc></programme></tv>";
        let tiny = TinyChunkReader {
            data: header,
            pos: 0,
            max_chunk: 7,
        };
        let dec = EncodingDecodeReader::new(tiny).unwrap();
        let (chs, progs) = parse_xmltv_reader(std::io::BufReader::new(dec), None).unwrap();
        assert_eq!(chs.len(), 1);
        assert_eq!(progs.len(), 1);
        assert_eq!(progs[0].title.as_ref(), "Híradó és új");
        assert_eq!(progs[0].desc.as_ref(), "Ősz");

        // Gzip + UTF-8 with BOM
        use flate2::write::GzEncoder;
        use std::io::Write;
        let mut gz_buf = Vec::new();
        {
            let mut enc = GzEncoder::new(&mut gz_buf, flate2::Compression::default());
            enc.write_all(b"\xEF\xBB\xBF<?xml version=\"1.0\" encoding=\"UTF-8\"?><tv><channel id=\"c2\"><display-name>RTL</display-name></channel><programme channel=\"c2\" start=\"20261206120000 +0100\" stop=\"20261206123000 +0100\"><title>F\xc3\xb3kusz</title></programme></tv>").unwrap();
            enc.finish().unwrap();
        }
        let gz_dec = GzDecoder::new(std::io::Cursor::new(&gz_buf));
        let dec2 = EncodingDecodeReader::new(gz_dec).unwrap();
        let (chs2, progs2) = parse_xmltv_reader(std::io::BufReader::new(dec2), None).unwrap();
        assert_eq!(chs2[0].0, "c2");
        assert_eq!(progs2[0].title.as_ref(), "Fókusz");
    }

    #[tokio::test]
    async fn test_clear_image_caches_shrink_wal_db_with_active_ro_connections() {
        let dir = std::env::temp_dir().join(format!(
            "epg_test_clear_imgs_{}_{}",
            std::process::id(),
            trakt::now_epoch_secs()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let rw = open_and_init_db(&dir).unwrap();
        let img_mmap: i64 = rw
            .query_row("PRAGMA images_db.mmap_size", [], |r| r.get(0))
            .unwrap();
        assert_eq!(img_mmap, 0, "images_db mmap_size must stay disabled");

        let trakt = trakt::TraktState::with_bases(&rw, "http://127.0.0.1:1".into(), "http://127.0.0.1:1".into());
        let state = AppState {
            data_dir: dir.clone(),
            db: Mutex::new(rw),
            epg_ro_db: open_epg_ro_pool(&dir),
            images_ro_db: open_images_ro_connection(&dir)
                .map(|c| std::sync::Arc::new(std::sync::Mutex::new(Some(c)))),
            http: reqwest::Client::new(),
            http_epg: reqwest::Client::new(),
            trakt,
            tmdb: TmdbRuntime::new(),
            stats: RequestStats::default(),
            image_inflight: std::sync::Mutex::new(HashMap::new()),
            updater: updater::UpdaterState::default(),
            google: google::GoogleState::new(),
        };

        let big_logo = vec![0xABu8; 250_000];
        let big_poster = vec![0xCDu8; 250_000];
        {
            let conn = state.db.lock().await;
            conn.execute(
                "INSERT INTO images_db.images (sha256, mime_type, byte_size, data, created_at)
                 VALUES ('aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 'image/png', ?1, ?2, datetime('now')),
                        ('bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb', 'image/jpeg', ?3, ?4, datetime('now'))",
                params![big_logo.len() as i64, big_logo, big_poster.len() as i64, big_poster],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO images_db.image_urls (url, image_id, image_type, created_at)
                 VALUES ('https://cdn.example.com/logo.png', 1, 'logo', datetime('now')),
                        ('https://image.tmdb.org/t/p/w342/poster.jpg', 2, 'poster', datetime('now'))",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO images_db.failed_logo_cache (url, status_code, error, failed_at, expires_at)
                 VALUES ('https://cdn.example.com/bad.png', 404, 'Not Found', 100, 9999999999)",
                [],
            )
            .unwrap();
            checkpoint_wal_truncate(&conn);
        }

        // Exercise both RO connections so WAL readers/shm handles are active before clearing
        {
            let ro_img = state.images_ro_db.as_ref().unwrap().lock().unwrap();
            let got = read_image_bytes_by_sha256(
                ro_img.as_ref().unwrap(),
                "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            );
            assert!(got.is_some());
        }
        let ro_count_before: i64 = state
            .run_ro(|c| {
                c.query_row("SELECT COUNT(*) FROM images_db.images", [], |r| r.get(0))
                    .map_err(|e| e.to_string())
            })
            .await
            .unwrap();
        assert_eq!(ro_count_before, 2);

        let img_path = dir.join("images.db");
        let size_before = {
            let conn = state.db.lock().await;
            sqlite_db_bytes(&conn, "images_db", Some(&img_path))
        };
        assert!(size_before > 450_000);

        // 1. Clear logos -> VACUUM shrinks images.db while poster remains
        {
            let conn = state.db.lock().await;
            let _ro_pause = RoDbPauseGuard::acquire(&state, &conn);
            let cleared = clear_logo_cache_in_conn(&conn).unwrap();
            assert_eq!(cleared, 1);
        }
        let size_after_logos = {
            let conn = state.db.lock().await;
            let stats = get_image_cache_stats_from_conn(&conn);
            assert_eq!(stats.logo_count, 0);
            assert_eq!(stats.poster_count, 1);
            assert_eq!(sqlite_freelist_bytes(&conn, "images_db"), 0);
            sqlite_db_bytes(&conn, "images_db", Some(&img_path))
        };
        assert!(
            size_after_logos < size_before - 150_000,
            "images.db must shrink after clearing logos: before={size_before}, after={size_after_logos}"
        );

        // Reopened RO connections immediately reflect cleared logos
        {
            let ro_img = state.images_ro_db.as_ref().unwrap().lock().unwrap();
            assert!(read_image_bytes_by_sha256(
                ro_img.as_ref().unwrap(),
                "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            )
            .is_none());
        }

        // 2. Clear posters -> VACUUM shrinks images.db down to empty schema size
        {
            let conn = state.db.lock().await;
            let _ro_pause = RoDbPauseGuard::acquire(&state, &conn);
            let cleared = clear_poster_cache_in_conn(&conn).unwrap();
            assert_eq!(cleared, 1);
        }
        let size_after_posters = {
            let conn = state.db.lock().await;
            let stats = get_image_cache_stats_from_conn(&conn);
            assert_eq!(stats.poster_count, 0);
            assert_eq!(stats.total_bytes, 0);
            assert_eq!(sqlite_freelist_bytes(&conn, "images_db"), 0);
            sqlite_db_bytes(&conn, "images_db", Some(&img_path))
        };
        assert!(
            size_after_posters < size_after_logos - 150_000,
            "images.db must shrink after clearing posters: before={size_after_logos}, after={size_after_posters}"
        );

        // 3. Clear all image cache shrinks re-populated images.db as well
        {
            let conn = state.db.lock().await;
            let blob = vec![0xEFu8; 250_000];
            conn.execute(
                "INSERT INTO images_db.images (sha256, mime_type, byte_size, data, created_at)
                 VALUES ('cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc', 'image/png', ?1, ?2, datetime('now'))",
                params![blob.len() as i64, blob],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO images_db.image_urls (url, image_id, image_type, created_at)
                 VALUES ('https://cdn.example.com/l2.png', last_insert_rowid(), 'logo', datetime('now'))",
                [],
            )
            .unwrap();
            let _ro_pause = RoDbPauseGuard::acquire(&state, &conn);
            clear_all_image_cache_in_conn(&conn).unwrap();
            assert_eq!(sqlite_freelist_bytes(&conn, "images_db"), 0);
            let final_size = sqlite_db_bytes(&conn, "images_db", Some(&img_path));
            assert!(final_size < 100_000, "images.db should be compacted after clear_all: {final_size}");
        }

        drop(state);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn test_channel_logo_stats_reflects_cached_vs_uncached_vs_missing() {
        let state = trakt::tests::make_test_state(
            "http://127.0.0.1:1".into(),
            "http://127.0.0.1:1".into(),
        );
        let conn = state.db.lock().await;
        conn.execute("ATTACH DATABASE ':memory:' AS images_db", [])
            .unwrap();
        conn.execute_batch(
            "CREATE TABLE images_db.images (id INTEGER PRIMARY KEY AUTOINCREMENT, sha256 TEXT NOT NULL UNIQUE, mime_type TEXT NOT NULL, byte_size INTEGER NOT NULL, data BLOB NOT NULL, created_at TEXT NOT NULL);
             CREATE TABLE images_db.image_urls (url TEXT PRIMARY KEY, image_id INTEGER NOT NULL, image_type TEXT NOT NULL, created_at TEXT NOT NULL);
             CREATE TABLE images_db.failed_logo_cache (url TEXT PRIMARY KEY, status_code INTEGER, error TEXT NOT NULL, failed_at INTEGER NOT NULL, expires_at INTEGER NOT NULL);

             INSERT INTO sources (id, name, url, country_code, time_offset) VALUES ('s1', 'Src 1', 'https://s1', 'HU', 0);
             INSERT INTO channels (id, source_id, name, icon) VALUES
                ('c1', 's1', 'Cached Ch', 'https://cdn.example.com/c1.png'),
                ('c2', 's1', 'Uncached Ch', 'https://cdn.example.com/c2.png'),
                ('c3', 's1', 'Failed Ch', 'https://cdn.example.com/c3.png'),
                ('c4', 's1', 'Data URI Ch', 'data:image/png;base64,AAAA'),
                ('c5', 's1', 'Missing Ch', '');
             INSERT INTO images_db.images (id, sha256, mime_type, byte_size, data, created_at)
                VALUES (1, '1111111111111111111111111111111111111111111111111111111111111111', 'image/png', 16, X'89504E47', datetime('now'));
             INSERT INTO images_db.image_urls (url, image_id, image_type, created_at)
                VALUES ('https://cdn.example.com/c1.png', 1, 'logo', datetime('now'));",
        )
        .unwrap();
        let future_ts = trakt::now_epoch_secs() + 3600;
        conn.execute(
            "INSERT INTO images_db.failed_logo_cache (url, status_code, error, failed_at, expires_at)
             VALUES ('https://cdn.example.com/c3.png', 404, 'Not Found', 100, ?1)",
            params![future_ts],
        )
        .unwrap();

        let stats_before = get_channel_logo_stats_inner(&conn, Some("s1")).unwrap();
        assert_eq!(stats_before.total_channels, 5);
        assert_eq!(stats_before.with_logo_count, 2); // c1 (cached) + c4 (data URI)
        assert_eq!(stats_before.missing_logo_count, 1); // c5 (no URL)
        assert_eq!(stats_before.uncached_logo_count, 2); // c2 + c3 (all uncached, invariant: 2 + 2 + 1 == 5)
        assert_eq!(stats_before.retryable_uncached_count, 1); // c2 only (excludes failed c3 for passive prompts)
        assert_eq!(
            stats_before.with_logo_count + stats_before.uncached_logo_count + stats_before.missing_logo_count,
            stats_before.total_channels
        );

        let passive_uncached = get_uncached_logo_channels_inner(&conn, Some("s1"), false).unwrap();
        assert_eq!(passive_uncached.len(), 1);
        assert_eq!(passive_uncached[0].id, "c2");

        let all_uncached = get_uncached_logo_channels_inner(&conn, Some("s1"), true).unwrap();
        assert_eq!(all_uncached.len(), 2);

        clear_logo_cache_in_conn(&conn).unwrap();

        let stats_after = get_channel_logo_stats_inner(&conn, Some("s1")).unwrap();
        assert_eq!(stats_after.total_channels, 5);
        assert_eq!(stats_after.with_logo_count, 1); // only c4 (data URI) remains available
        assert_eq!(stats_after.missing_logo_count, 1); // c5 still missing URL
        assert_eq!(stats_after.uncached_logo_count, 3); // c1 + c2 + c3 now all uncached
        assert_eq!(stats_after.retryable_uncached_count, 3);
        assert_eq!(
            stats_after.with_logo_count + stats_after.uncached_logo_count + stats_after.missing_logo_count,
            stats_after.total_channels
        );
    }

    #[tokio::test]
    async fn test_get_restored_uncached_logo_urls_includes_custom_icons_before_epg_download() {
        let state = trakt::tests::make_test_state(
            "http://127.0.0.1:1".into(),
            "http://127.0.0.1:1".into(),
        );
        let conn = state.db.lock().await;
        conn.execute("ATTACH DATABASE ':memory:' AS images_db", [])
            .unwrap();
        conn.execute_batch(
            "CREATE TABLE images_db.images (id INTEGER PRIMARY KEY AUTOINCREMENT, sha256 TEXT NOT NULL UNIQUE, mime_type TEXT NOT NULL, byte_size INTEGER NOT NULL, data BLOB NOT NULL, created_at TEXT NOT NULL);
             CREATE TABLE images_db.image_urls (url TEXT PRIMARY KEY, image_id INTEGER NOT NULL, image_type TEXT NOT NULL, created_at TEXT NOT NULL);
             CREATE TABLE images_db.failed_logo_cache (url TEXT PRIMARY KEY, status_code INTEGER, error TEXT NOT NULL, failed_at INTEGER NOT NULL, expires_at INTEGER NOT NULL);

             -- Fresh restore: channels table is completely empty, only channel_user_settings has restored custom_icon URLs
             INSERT INTO channel_user_settings (source_id, channel_id, is_favorite, is_hidden, custom_icon) VALUES
                ('s1', 'c1', 1, 0, 'https://cdn.example.com/restored_uncached.png'),
                ('s1', 'c2', 0, 0, '  https://cdn.example.com/restored_cached.png  '),
                ('s1', 'c3', 0, 0, 'data:image/png;base64,AAAA');
             INSERT INTO images_db.images (id, sha256, mime_type, byte_size, data, created_at)
                VALUES (1, '3333333333333333333333333333333333333333333333333333333333333333', 'image/png', 16, X'89504E47', datetime('now'));
             INSERT INTO images_db.image_urls (url, image_id, image_type, created_at)
                VALUES ('https://cdn.example.com/restored_cached.png', 1, 'logo', datetime('now'));",
        )
        .unwrap();

        let urls = get_restored_uncached_logo_urls_inner(&conn).unwrap();
        assert_eq!(urls, vec!["https://cdn.example.com/restored_uncached.png".to_string()]);
    }

    #[tokio::test]
    async fn test_clear_channel_logo_urls_single_source_and_all() {
        let state = trakt::tests::make_test_state(
            "http://127.0.0.1:1".into(),
            "http://127.0.0.1:1".into(),
        );
        let mut conn = state.db.lock().await;
        conn.execute("ATTACH DATABASE ':memory:' AS images_db", [])
            .unwrap();
        conn.execute_batch(
            "CREATE TABLE images_db.images (id INTEGER PRIMARY KEY AUTOINCREMENT, sha256 TEXT NOT NULL UNIQUE, mime_type TEXT NOT NULL, byte_size INTEGER NOT NULL, data BLOB NOT NULL, created_at TEXT NOT NULL);
             CREATE TABLE images_db.image_urls (url TEXT PRIMARY KEY, image_id INTEGER NOT NULL, image_type TEXT NOT NULL, created_at TEXT NOT NULL);
             CREATE TABLE images_db.failed_logo_cache (url TEXT PRIMARY KEY, status_code INTEGER, error TEXT NOT NULL, failed_at INTEGER NOT NULL, expires_at INTEGER NOT NULL);

             INSERT INTO sources (id, name, url, country_code, time_offset) VALUES
                ('s1', 'Src 1', 'https://s1', 'HU', 0),
                ('s2', 'Src 2', 'https://s2', 'HU', 0);
             INSERT INTO channels (id, source_id, name, icon) VALUES
                ('c1', 's1', 'XML Only Ch', 'https://cdn.example.com/s1_c1.png'),
                ('c2', 's1', 'Both Icons Ch', 'https://cdn.example.com/s1_c2_xml.png'),
                ('c3', 's1', 'Custom Only Ch', ''),
                ('c4', 's1', 'No Logo Ch', ''),
                ('c5', 's2', 'S2 XML Ch', 'https://cdn.example.com/s2_c5.png'),
                ('c6', 's2', 'S2 Custom Ch', '');
             INSERT INTO channel_user_settings (source_id, channel_id, is_favorite, is_hidden, custom_icon, custom_name) VALUES
                ('s1', 'c2', 1, 1, 'https://cdn.example.com/s1_c2_custom.png', 'My Ch'),
                ('s1', 'c3', 0, 0, 'https://cdn.example.com/s1_c3_custom.png', NULL),
                ('s2', 'c6', 1, 0, 'https://cdn.example.com/s2_c6_custom.png', 'S2 My Ch');
             INSERT INTO images_db.images (id, sha256, mime_type, byte_size, data, created_at)
                VALUES (1, '2222222222222222222222222222222222222222222222222222222222222222', 'image/png', 16, X'89504E47', datetime('now'));
             INSERT INTO images_db.image_urls (url, image_id, image_type, created_at) VALUES
                ('https://cdn.example.com/s1_c1.png', 1, 'logo', datetime('now')),
                ('https://cdn.example.com/s2_c5.png', 1, 'logo', datetime('now'));",
        )
        .unwrap();

        let cleared_s1 = clear_channel_logo_urls_in_conn(&mut conn, Some("s1")).unwrap();
        assert_eq!(cleared_s1, 3); // c1, c2 (counted once), c3

        let stats_s1 = get_channel_logo_stats_inner(&conn, Some("s1")).unwrap();
        assert_eq!(stats_s1.total_channels, 4);
        assert_eq!(stats_s1.missing_logo_count, 4);
        assert_eq!(stats_s1.with_logo_count, 0);
        assert_eq!(stats_s1.uncached_logo_count, 0);

        let (is_fav, is_hid, custom_icon, custom_name): (i64, i64, Option<String>, Option<String>) = conn
            .query_row(
                "SELECT is_favorite, is_hidden, custom_icon, custom_name FROM channel_user_settings WHERE source_id = 's1' AND channel_id = 'c2'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(is_fav, 1);
        assert_eq!(is_hid, 1);
        assert_eq!(custom_icon, None);
        assert_eq!(custom_name.as_deref(), Some("My Ch"));

        // s2 and image cache remain untouched
        let stats_s2 = get_channel_logo_stats_inner(&conn, Some("s2")).unwrap();
        assert_eq!(stats_s2.missing_logo_count, 0);
        let cached_urls: i64 = conn
            .query_row("SELECT COUNT(*) FROM images_db.image_urls", [], |r| r.get(0))
            .unwrap();
        assert_eq!(cached_urls, 2);

        // Clearing "__ALL_SOURCES__" clears remaining sources (s2)
        let cleared_all = clear_channel_logo_urls_in_conn(&mut conn, Some("__ALL_SOURCES__")).unwrap();
        assert_eq!(cleared_all, 2);

        let stats_all = get_channel_logo_stats_inner(&conn, None).unwrap();
        assert_eq!(stats_all.total_channels, 6);
        assert_eq!(stats_all.missing_logo_count, 6);
        assert_eq!(stats_all.with_logo_count, 0);
        assert_eq!(stats_all.uncached_logo_count, 0);

        let cached_imgs: i64 = conn
            .query_row("SELECT COUNT(*) FROM images_db.images", [], |r| r.get(0))
            .unwrap();
        assert_eq!(cached_imgs, 1);
    }

    #[tokio::test]
    async fn test_get_failed_logo_channels_and_clear_specific_urls() {
        let state = trakt::tests::make_test_state(
            "http://127.0.0.1:1".into(),
            "http://127.0.0.1:1".into(),
        );
        let mut conn = state.db.lock().await;
        conn.execute("ATTACH DATABASE ':memory:' AS images_db", [])
            .unwrap();
        let now_ts = trakt::now_epoch_secs();
        conn.execute_batch(&format!(
            "CREATE TABLE images_db.images (id INTEGER PRIMARY KEY AUTOINCREMENT, sha256 TEXT NOT NULL UNIQUE, mime_type TEXT NOT NULL, byte_size INTEGER NOT NULL, data BLOB NOT NULL, created_at TEXT NOT NULL);
             CREATE TABLE images_db.image_urls (url TEXT PRIMARY KEY, image_id INTEGER NOT NULL, image_type TEXT NOT NULL, created_at TEXT NOT NULL);
             CREATE TABLE images_db.failed_logo_cache (url TEXT PRIMARY KEY, status_code INTEGER, error TEXT NOT NULL, failed_at INTEGER NOT NULL, expires_at INTEGER NOT NULL);

             INSERT INTO sources (id, name, url, country_code, time_offset) VALUES
                ('s1', 'Src 1', 'https://s1', 'HU', 0),
                ('s2', 'Src 2', 'https://s2', 'HU', 0);
             INSERT INTO channels (id, source_id, name, icon) VALUES
                ('c1', 's1', 'Alpha TV', 'https://broken.example.com/404.png'),
                ('c2', 's1', 'Beta TV', ''),
                ('c3', 's1', 'Gamma TV', 'https://ok.example.com/good.png'),
                ('c4', 's1', 'Delta TV', 'https://expired.example.com/old.png'),
                ('c5', 's2', 'Epsilon TV', 'https://broken.example.com/404.png');
             INSERT INTO channel_user_settings (source_id, channel_id, is_favorite, is_hidden, custom_icon, custom_name) VALUES
                ('s1', 'c2', 1, 0, ' https://broken.example.com/invalid.png ', 'Beta Custom');
             INSERT INTO images_db.images (id, sha256, mime_type, byte_size, data, created_at)
                VALUES (1, '3333333333333333333333333333333333333333333333333333333333333333', 'image/png', 16, X'89504E47', datetime('now'));
             INSERT INTO images_db.image_urls (url, image_id, image_type, created_at) VALUES
                ('https://ok.example.com/good.png', 1, 'logo', datetime('now'));
             INSERT INTO images_db.failed_logo_cache (url, status_code, error, failed_at, expires_at) VALUES
                ('https://broken.example.com/404.png', 404, 'HTTP hiba: 404 Not Found', {now_ts}, {future}),
                ('https://broken.example.com/invalid.png', 200, 'A válasz nem érvényes képformátum', {now_ts}, {future}),
                ('https://expired.example.com/old.png', 500, 'HTTP hiba: 500', {past}, {past});",
            now_ts = now_ts,
            future = now_ts + 3600,
            past = now_ts - 60,
        ))
        .unwrap();

        // Single source query returns only active failed URLs in s1
        let failed_s1 = get_failed_logo_channels_inner(&conn, Some("s1")).unwrap();
        assert_eq!(failed_s1.len(), 2);
        assert_eq!(failed_s1[0].url, "https://broken.example.com/404.png");
        assert_eq!(failed_s1[0].reason, "HTTP hiba: 404 Not Found");
        assert_eq!(failed_s1[0].status_code, Some(404));
        assert_eq!(failed_s1[0].channels.len(), 1);
        assert_eq!(failed_s1[0].channels[0].name, "Alpha TV");

        assert_eq!(failed_s1[1].url, "https://broken.example.com/invalid.png");
        assert_eq!(failed_s1[1].channels[0].name, "Beta Custom");

        // All sources query groups c1 (s1) and c5 (s2) under the same broken URL
        let failed_all = get_failed_logo_channels_inner(&conn, None).unwrap();
        assert_eq!(failed_all.len(), 2);
        assert_eq!(failed_all[0].url, "https://broken.example.com/404.png");
        assert_eq!(failed_all[0].channels.len(), 2);

        // Delete only 404.png in s1: clears c1, keeps c5 in s2 and keeps failed_logo_cache entry for s2
        let cleared_s1 = clear_specific_channel_logo_urls_in_conn(
            &mut conn,
            &["https://broken.example.com/404.png".to_string()],
            Some("s1"),
        )
        .unwrap();
        assert_eq!(cleared_s1, 1);

        let failed_s1_after = get_failed_logo_channels_inner(&conn, Some("s1")).unwrap();
        assert_eq!(failed_s1_after.len(), 1);
        assert_eq!(failed_s1_after[0].url, "https://broken.example.com/invalid.png");

        let failed_s2_after = get_failed_logo_channels_inner(&conn, Some("s2")).unwrap();
        assert_eq!(failed_s2_after.len(), 1);
        assert_eq!(failed_s2_after[0].url, "https://broken.example.com/404.png");

        // Working logo URL on c3 is completely untouched
        let c3_icon: String = conn
            .query_row(
                "SELECT icon FROM channels WHERE source_id = 's1' AND id = 'c3'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(c3_icon, "https://ok.example.com/good.png");

        // Delete remaining broken URLs across all sources (including whitespace trimming on custom_icon)
        let cleared_rest = clear_specific_channel_logo_urls_in_conn(
            &mut conn,
            &[
                "https://broken.example.com/invalid.png".to_string(),
                "https://broken.example.com/404.png".to_string(),
            ],
            Some("__ALL_SOURCES__"),
        )
        .unwrap();
        assert_eq!(cleared_rest, 2); // c2 (s1) and c5 (s2)

        // Custom name and favorite flag on c2 are preserved
        let (is_fav, custom_icon, custom_name): (i64, Option<String>, Option<String>) = conn
            .query_row(
                "SELECT is_favorite, custom_icon, custom_name FROM channel_user_settings WHERE source_id = 's1' AND channel_id = 'c2'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(is_fav, 1);
        assert_eq!(custom_icon, None);
        assert_eq!(custom_name.as_deref(), Some("Beta Custom"));

        // Both deleted URLs are also pruned from failed_logo_cache since no channel references them
        let remaining_neg: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM images_db.failed_logo_cache WHERE url IN ('https://broken.example.com/404.png', 'https://broken.example.com/invalid.png')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(remaining_neg, 0);
    }

    #[test]
    fn test_import_settings_trims_logo_urls_and_clears_negative_cache() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "ATTACH DATABASE ':memory:' AS images_db;
             CREATE TABLE sources (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                url TEXT NOT NULL,
                last_downloaded TEXT,
                etag TEXT,
                last_modified TEXT,
                country_code TEXT DEFAULT 'HU',
                time_offset INTEGER DEFAULT 0,
                sort_position INTEGER
             );
             CREATE TABLE channels (
                id TEXT NOT NULL,
                source_id TEXT NOT NULL,
                name TEXT NOT NULL,
                icon TEXT,
                PRIMARY KEY (source_id, id)
             );
             CREATE TABLE favorites (title TEXT PRIMARY KEY, fav_key TEXT, title_norm TEXT);
             CREATE UNIQUE INDEX idx_favorites_fav_key ON favorites(fav_key);
             CREATE TABLE channel_user_settings (
                source_id TEXT NOT NULL,
                channel_id TEXT NOT NULL,
                is_favorite INTEGER DEFAULT 0,
                is_hidden INTEGER DEFAULT 0,
                custom_icon TEXT,
                custom_name TEXT,
                PRIMARY KEY (source_id, channel_id)
             );
             CREATE TABLE channel_orders (
                source_id TEXT NOT NULL,
                channel_id TEXT NOT NULL,
                position INTEGER NOT NULL,
                PRIMARY KEY (source_id, channel_id)
             );
             CREATE TABLE channel_sort_presets (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL,
                source_id TEXT NOT NULL,
                channel_order TEXT NOT NULL,
                created_at TEXT
             );
             CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT);
             CREATE TABLE images_db.images (id INTEGER PRIMARY KEY AUTOINCREMENT, sha256 TEXT NOT NULL UNIQUE, mime_type TEXT NOT NULL, byte_size INTEGER NOT NULL, data BLOB NOT NULL, created_at TEXT NOT NULL);
             CREATE TABLE images_db.image_urls (url TEXT PRIMARY KEY, image_id INTEGER NOT NULL, image_type TEXT NOT NULL, created_at TEXT NOT NULL);
             CREATE TABLE images_db.failed_logo_cache (url TEXT PRIMARY KEY, status_code INTEGER, error TEXT NOT NULL, failed_at INTEGER NOT NULL, expires_at INTEGER NOT NULL);

             INSERT INTO sources (id, name, url, country_code, time_offset) VALUES ('s1', 'Src 1', 'https://s1', 'HU', 0);
             INSERT INTO channels (id, source_id, name, icon) VALUES ('c1', 's1', 'M1', NULL);
             INSERT INTO images_db.failed_logo_cache (url, status_code, error, failed_at, expires_at)
                VALUES ('https://cdn.example.com/m1.png', 503, 'Temporary error', 100, 9999999999);",
        )
        .unwrap();

        let backup = BackupData {
            version: 1,
            exported_at: "2026-12-06".to_string(),
            sources: vec![],
            favorites: vec![],
            channel_user_settings: vec![ChannelUserSettingExport {
                source_id: "s1".to_string(),
                channel_id: "c1".to_string(),
                is_favorite: true,
                is_hidden: false,
                custom_icon: Some("  https://cdn.example.com/m1.png  ".to_string()),
                custom_name: None,
            }],
            channel_orders: vec![],
            channel_sort_presets: vec![],
            settings: HashMap::new(),
        };

        import_settings_into_conn(&mut conn, backup).unwrap();

        // Trimmed URL stored
        let stored_url: Option<String> = conn
            .query_row(
                "SELECT custom_icon FROM channel_user_settings WHERE source_id = 's1' AND channel_id = 'c1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(stored_url.as_deref(), Some("https://cdn.example.com/m1.png"));

        // Negative cache entry cleared so uncached stats report it ready to cache
        let stats = get_channel_logo_stats_inner(&conn, Some("s1")).unwrap();
        assert_eq!(stats.uncached_logo_count, 1);
        assert_eq!(stats.with_logo_count, 0);
        assert_eq!(stats.missing_logo_count, 0);
    }

    #[test]
    fn test_selective_restore_options_preserve_unselected_categories() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "ATTACH DATABASE ':memory:' AS images_db;
             CREATE TABLE sources (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                url TEXT NOT NULL,
                last_downloaded TEXT,
                etag TEXT,
                last_modified TEXT,
                country_code TEXT DEFAULT 'HU',
                time_offset INTEGER DEFAULT 0,
                sort_position INTEGER
             );
             CREATE TABLE favorites (title TEXT PRIMARY KEY, fav_key TEXT, title_norm TEXT);
             CREATE UNIQUE INDEX idx_favorites_fav_key ON favorites(fav_key);
             CREATE TABLE channel_user_settings (
                source_id TEXT NOT NULL,
                channel_id TEXT NOT NULL,
                is_favorite INTEGER DEFAULT 0,
                is_hidden INTEGER DEFAULT 0,
                custom_icon TEXT,
                custom_name TEXT,
                PRIMARY KEY (source_id, channel_id)
             );
             CREATE TABLE channel_orders (
                source_id TEXT NOT NULL,
                channel_id TEXT NOT NULL,
                position INTEGER NOT NULL,
                PRIMARY KEY (source_id, channel_id)
             );
             CREATE TABLE channel_sort_presets (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL,
                source_id TEXT NOT NULL,
                channel_order TEXT NOT NULL,
                created_at TEXT
             );
             CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT);
             CREATE TABLE images_db.images (id INTEGER PRIMARY KEY AUTOINCREMENT, sha256 TEXT NOT NULL UNIQUE, mime_type TEXT NOT NULL, byte_size INTEGER NOT NULL, data BLOB NOT NULL, created_at TEXT NOT NULL);
             CREATE TABLE images_db.image_urls (url TEXT PRIMARY KEY, image_id INTEGER NOT NULL, image_type TEXT NOT NULL, created_at TEXT NOT NULL);
             CREATE TABLE images_db.failed_logo_cache (url TEXT PRIMARY KEY, status_code INTEGER, error TEXT NOT NULL, failed_at INTEGER NOT NULL, expires_at INTEGER NOT NULL);

             INSERT INTO sources (id, name, url, last_downloaded, country_code, time_offset, sort_position)
                VALUES ('s1', 'Local Src', 'https://local', '2026-01-01 10:00:00', 'HU', 0, 0);
             INSERT INTO favorites (title) VALUES ('Local Fav Show');
             INSERT INTO channel_user_settings (source_id, channel_id, is_favorite, is_hidden, custom_icon, custom_name)
                VALUES ('s1', 'c1', 1, 1, 'https://local.example/old.png', 'Local Name');
             INSERT INTO channel_orders (source_id, channel_id, position) VALUES ('s1', 'c1', 5);
             INSERT INTO settings (key, value) VALUES ('language', 'hungarian');",
        )
        .unwrap();

        let mut backup_settings = HashMap::new();
        backup_settings.insert("language".to_string(), "english".to_string());
        backup_settings.insert("tmdb_secure_key".to_string(), "secret".to_string());

        let backup = BackupData {
            version: 1,
            exported_at: "2026-12-08".to_string(),
            sources: vec![
                Source {
                    id: "s1".to_string(),
                    name: "Backup Src 1".to_string(),
                    url: "https://backup1".to_string(),
                    last_downloaded: Some("2026-12-07 12:00:00".to_string()),
                    country_code: Some("HU".to_string()),
                    time_offset: Some(1),
                    sort_position: Some(0),
                    channel_count: None,
                    favorite_count: None,
                    hidden_count: None,
                },
                Source {
                    id: "s2".to_string(),
                    name: "Backup Src 2".to_string(),
                    url: "https://backup2".to_string(),
                    last_downloaded: Some("2026-12-07 12:00:00".to_string()),
                    country_code: Some("DE".to_string()),
                    time_offset: Some(0),
                    sort_position: Some(1),
                    channel_count: None,
                    favorite_count: None,
                    hidden_count: None,
                },
            ],
            favorites: vec!["Backup Show".to_string()],
            channel_user_settings: vec![ChannelUserSettingExport {
                source_id: "s1".to_string(),
                channel_id: "c1".to_string(),
                is_favorite: false,
                is_hidden: false,
                custom_icon: Some("https://backup.example/new.png".to_string()),
                custom_name: Some("Backup Name".to_string()),
            }],
            channel_orders: vec![
                ChannelOrderExport {
                    source_id: "s1".to_string(),
                    channel_id: "c1".to_string(),
                    position: 1,
                },
                ChannelOrderExport {
                    source_id: "__ALL_FAVORITES__".to_string(),
                    channel_id: "s1::c1".to_string(),
                    position: 0,
                },
            ],
            channel_sort_presets: vec![SortPreset {
                id: 1,
                name: "Preset 1".to_string(),
                source_id: "s1".to_string(),
                channel_order: vec!["c1".to_string()],
                created_at: None,
            }],
            settings: backup_settings,
        };

        let summary = summarize_backup_data(&backup);
        assert_eq!(summary.sources_count, 2);
        assert_eq!(summary.channel_data_count, 2); // 1 unique channel (s1, c1) + 1 preset
        assert_eq!(summary.logo_urls_count, 1);
        assert_eq!(summary.favorite_channels_count, 0);
        assert_eq!(summary.favorite_programmes_count, 1);
        assert_eq!(summary.app_settings_count, 1); // excludes protected tmdb_secure_key

        // 1) Restore ONLY logo_urls -> only custom_icon changes; everything else stays local
        let only_logos = RestoreOptions {
            sources: false,
            channel_data: false,
            logo_urls: true,
            favorite_channels: false,
            favorite_programmes: false,
            app_settings: false,
        };
        import_settings_into_conn_with_options(&mut conn, backup.clone(), &only_logos).unwrap();

        let (fav, hid, icon, name): (i32, i32, Option<String>, Option<String>) = conn
            .query_row(
                "SELECT is_favorite, is_hidden, custom_icon, custom_name FROM channel_user_settings WHERE source_id = 's1' AND channel_id = 'c1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(fav, 1);
        assert_eq!(hid, 1);
        assert_eq!(icon.as_deref(), Some("https://backup.example/new.png"));
        assert_eq!(name.as_deref(), Some("Local Name"));

        let src_count: i64 = conn.query_row("SELECT COUNT(*) FROM sources", [], |r| r.get(0)).unwrap();
        assert_eq!(src_count, 1);
        let fav_prog: String = conn.query_row("SELECT title FROM favorites", [], |r| r.get(0)).unwrap();
        assert_eq!(fav_prog, "Local Fav Show");
        let lang: String = conn.query_row("SELECT value FROM settings WHERE key = 'language'", [], |r| r.get(0)).unwrap();
        assert_eq!(lang, "hungarian");

        // 2) Restore ONLY sources -> preserves local s1.last_downloaded, inserts s2 with NULL last_downloaded
        let only_sources = RestoreOptions {
            sources: true,
            channel_data: false,
            logo_urls: false,
            favorite_channels: false,
            favorite_programmes: false,
            app_settings: false,
        };
        import_settings_into_conn_with_options(&mut conn, backup.clone(), &only_sources).unwrap();

        let s1_dl: Option<String> = conn
            .query_row("SELECT last_downloaded FROM sources WHERE id = 's1'", [], |r| r.get(0))
            .unwrap();
        let s2_dl: Option<String> = conn
            .query_row("SELECT last_downloaded FROM sources WHERE id = 's2'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(s1_dl.as_deref(), Some("2026-01-01 10:00:00"));
        assert_eq!(s2_dl, None);

        // 3) Selective CSV/channel import: only favorite_channels -> updates is_favorite without overwriting custom_icon/custom_name
        let csv_data = ChannelDataExport {
            version: 1,
            exported_at: "2026-12-08".to_string(),
            channels: vec![ChannelExportRow {
                source_id: "s1".to_string(),
                source_name: "Src".to_string(),
                source_url: "https://backup1".to_string(),
                channel_id: "c1".to_string(),
                channel_name: "Ch 1".to_string(),
                is_favorite: 0,
                is_hidden: 0,
                position: Some(99),
                custom_icon: Some("https://csv.example/should_not_apply.png".to_string()),
                custom_name: Some("CSV Should Not Apply".to_string()),
            }],
        };
        let only_fav_ch = RestoreOptions {
            sources: false,
            channel_data: false,
            logo_urls: false,
            favorite_channels: true,
            favorite_programmes: false,
            app_settings: false,
        };
        import_channel_data_into_conn_with_options(&mut conn, csv_data, &only_fav_ch).unwrap();

        let (fav2, hid2, icon2, name2): (i32, i32, Option<String>, Option<String>) = conn
            .query_row(
                "SELECT is_favorite, is_hidden, custom_icon, custom_name FROM channel_user_settings WHERE source_id = 's1' AND channel_id = 'c1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(fav2, 0);
        assert_eq!(hid2, 1);
        assert_eq!(icon2.as_deref(), Some("https://backup.example/new.png"));
        assert_eq!(name2.as_deref(), Some("Local Name"));
        let pos: i64 = conn
            .query_row(
                "SELECT position FROM channel_orders WHERE source_id = 's1' AND channel_id = 'c1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(pos, 5);
    }

    #[test]
    fn test_open_and_init_db_does_not_overwrite_with_bak_v1() {
        let unique = format!(
            "epg_bak_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let temp_dir = std::env::temp_dir().join(unique);
        fs::create_dir_all(&temp_dir).unwrap();

        let db_path = temp_dir.join("epg.db");
        let bak_path = temp_dir.join("epg.db.bak-v1");

        // Create a valid DB with a conflicting programmes_new table at user_version = 5
        // so migration v6 fails cleanly via rollback.
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE sentinel (val TEXT NOT NULL);
                 INSERT INTO sentinel (val) VALUES ('KEEP_CURRENT_DATA');
                 CREATE TABLE programmes (
                     id INTEGER PRIMARY KEY,
                     channel_id TEXT,
                     source_id TEXT,
                     start TEXT,
                     stop TEXT,
                     title TEXT,
                     desc TEXT
                 );
                 CREATE TABLE programmes_new (invalid_col INTEGER NOT NULL);
                 PRAGMA user_version = 5;",
            )
            .unwrap();
        }
        // Plant an ancient epg.db.bak-v1 sentinel file that must NEVER overwrite epg.db.
        fs::write(&bak_path, b"ANCIENT_V1_BACKUP_SENTINEL").unwrap();

        let res = open_and_init_db(&temp_dir);
        assert!(res.is_err(), "migration error expected when programmes_new already exists");

        // Verify epg.db still has KEEP_CURRENT_DATA and was NOT overwritten by bak-v1.
        let check_conn = Connection::open(&db_path).unwrap();
        let val: String = check_conn
            .query_row("SELECT val FROM sentinel", [], |r| r.get(0))
            .unwrap();
        assert_eq!(val, "KEEP_CURRENT_DATA");

        drop(check_conn);
        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_xmltv_lenient_unescape_preserves_unrecognized_and_html_entities() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<tv>
  <channel id="ch&amp;1"><display-name>TV &amp; Radio</display-name></channel>
  <programme start="20261214100000 +0100" stop="20261214110000 +0100" channel="ch&amp;1">
    <title>Tom & Jerry</title>
    <desc>Film&nbsp;cím &ndash; 1. rész &#233;s &#xE9; &ismeretlen;</desc>
  </programme>
</tv>"#;
        let (channels, progs) = parse_xmltv_str(xml).unwrap();
        assert_eq!(channels.len(), 1);
        assert_eq!(channels[0].1, "TV & Radio");
        assert_eq!(progs.len(), 1);
        assert_eq!(progs[0].title.as_ref(), "Tom & Jerry");
        assert_eq!(progs[0].desc.as_ref(), "Film cím – 1. rész és é &ismeretlen;");
    }

    #[test]
    fn test_xmltv_import_rollback_preserves_old_data_on_insert_error() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrations::run_migrations(&conn, None).unwrap();
        conn.execute(
            "INSERT INTO sources (id, name, url, etag) VALUES ('s1', 'Src', 'https://s1', '\"v1\"')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO channels (id, source_id, name, icon) VALUES ('c1', 's1', 'Old Ch', '')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO programmes (channel_id, source_id, start, stop, title, desc, title_norm, start_ts, stop_ts)
             VALUES ('c1', 's1', '20261214090000 +0100', '20261214100000 +0100', 'Old Show', '', 'old show', 1, 2)",
            [],
        )
        .unwrap();

        // Trigger fails on inserting the new programme row
        conn.execute_batch(
            "CREATE TRIGGER fail_new_prog BEFORE INSERT ON programmes
             WHEN NEW.title = 'TriggerFail'
             BEGIN
               SELECT RAISE(ABORT, 'simulated disk full');
             END;",
        )
        .unwrap();

        let new_xml = r#"<tv>
  <channel id="c2"><display-name>New Ch</display-name></channel>
  <programme start="20261214100000 +0100" stop="20261214110000 +0100" channel="c2">
    <title>TriggerFail</title>
  </programme>
</tv>"#;

        let tx = conn.transaction().unwrap();
        let res = import_xmltv_into_tx(&tx, "s1", new_xml);
        assert!(res.is_err());
        tx.rollback().unwrap();

        let old_title: String = conn
            .query_row("SELECT title FROM programmes WHERE source_id = 's1'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(old_title, "Old Show");
        let old_etag: Option<String> = conn
            .query_row("SELECT etag FROM sources WHERE id = 's1'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(old_etag.as_deref(), Some("\"v1\""));
    }

    #[test]
    fn test_xmltv_to_epoch_two_digit_tz_and_invalid_calendar_dates() {
        assert_eq!(xmltv_to_epoch("20260615143000 +02"), Some(1781526600));
        assert_eq!(xmltv_to_epoch("20260615143000 +02:00"), Some(1781526600));
        assert_eq!(xmltv_to_epoch("20260615143000 -05"), Some(1781551800));
        assert_eq!(xmltv_to_epoch("20260615123000 Z"), Some(1781526600));
        assert_eq!(xmltv_to_epoch("20260230120000 +0100"), None);
        assert!(xmltv_to_epoch("20240229120000 +0000").is_some());
        assert_eq!(xmltv_to_epoch("20250229120000 +0000"), None);
    }

    #[test]
    fn test_validate_http_url_case_insensitive_and_rejects_bad_schemes() {
        assert!(validate_http_url("HTTPS://example.com/epg.xml").is_ok());
        assert!(validate_http_url("  http://example.com/epg.xml ").is_ok());
        assert!(validate_http_url("javascript:alert(1)").is_err());
        assert!(validate_http_url("file:///C:/secret").is_err());
    }

    #[test]
    fn test_phase2_ssrf_and_language_schema_and_titles_and_logos() {
        // SEC-02: strict SSRF checks (block loopback / link-local / localhost, allow LAN IPTV/Tvheadend)
        assert!(is_blocked_image_url_strict("http://127.0.0.1:8080/logo.png"));
        assert!(is_blocked_image_url_strict("http://169.254.169.254/latest/meta-data"));
        assert!(is_blocked_image_url_strict("http://[::1]/logo.png"));
        assert!(is_blocked_image_url_strict("http://localhost/logo.png"));
        assert!(!is_blocked_image_url_strict("http://192.168.1.50:9981/imagecache/1"));
        assert!(!is_blocked_image_url_strict("https://image.tmdb.org/t/p/w500/abc.jpg"));

        // SEC-04: language JSON schema validator
        assert!(validate_language_json_schema(r#"{"app_title":"EPG Viewer"}"#).is_ok());
        assert!(validate_language_json_schema(r#"{"nested":{"bad":1}}"#).is_err());
        assert!(validate_language_json_schema(r#"[1,2,3]"#).is_err());

        // DATA-07: Dune 1984 vs Dune 2021 distinct keys
        let (clean_84, yr_84, key_84) = tmdb_cache_query_key("Dűne (1984)");
        let (clean_21, yr_21, key_21) = tmdb_cache_query_key("Dűne (2021)");
        assert_eq!(clean_84, clean_21);
        assert_eq!(yr_84, Some(1984));
        assert_eq!(yr_21, Some(2021));
        assert_ne!(key_84, key_21);
        assert_eq!(key_84, "Dűne (1984)");

        // DATA-09: [magyarul beszélő] tag stripping
        assert_eq!(clean_title("Mátrix [magyarul beszélő 5.1]"), "Mátrix");

        // INT-07: European channel name diacritic folding
        assert_eq!(slugify_channel_name("ČT1"), "ct1");
        assert_eq!(slugify_channel_name("Łódź TV"), "lodz-tv");
        assert_eq!(slugify_channel_name("Šport 1"), "sport-1");
        assert_eq!(slugify_channel_name("România ășț"), "romania-ast");
    }

    #[test]
    fn test_phase2_tmdb_auto_write_preserves_manual_override() {
        let conn = Connection::open_in_memory().unwrap();
        crate::migrations::run_migrations(&conn, None).unwrap();

        let manual = TmdbDetails {
            tmdb_id: 42,
            media_type: Some("movie".to_string()),
            title: "Manual Title".to_string(),
            hu_title: None,
            en_title: None,
            original_title: None,
            original_language: None,
            poster_path: Some("/manual.jpg".to_string()),
            backdrop_path: None,
            overview: None,
            vote_average: None,
            release_date: Some("2021-01-01".to_string()),
        };
        write_tmdb_row(&conn, "dune", "hu-HU", &manual, &None, &None, true).unwrap();

        let auto = TmdbDetails {
            tmdb_id: 999,
            media_type: Some("movie".to_string()),
            title: "Auto Overwrite Attempt".to_string(),
            hu_title: None,
            en_title: None,
            original_title: None,
            original_language: None,
            poster_path: Some("/auto.jpg".to_string()),
            backdrop_path: None,
            overview: None,
            vote_average: None,
            release_date: Some("1984-01-01".to_string()),
        };
        write_tmdb_row(&conn, "dune", "hu-HU", &auto, &None, &None, false).unwrap();

        let (stored_id, stored_manual): (i64, i64) = conn
            .query_row(
                "SELECT tmdb_id, is_manual FROM tmdb_cache WHERE query_title = 'dune' AND lang = 'hu-HU'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(stored_id, 42);
        assert_eq!(stored_manual, 1);
    }

    #[test]
    fn test_compute_fav_key_d06_invariant() {
        let (_, fk1, tn1) = compute_fav_key("A mi kis falunk - 3. rész");
        let (_, fk2, tn2) = compute_fav_key("A mi kis falunk - 4. rész");
        assert_eq!(fk1, fk2);
        assert_eq!(tn1, tn2);

        let (_, fk3, tn3) = compute_fav_key("A remény rabjai (16)");
        let (_, fk4, tn4) = compute_fav_key("A remény rabjai [HD]");
        assert_eq!(fk3, fk4);
        assert_eq!(tn3, tn4);

        let (_, fk_84, tn_84) = compute_fav_key("Dűne (1984)");
        let (_, fk_21, tn_21) = compute_fav_key("Dűne (2021)");
        assert_ne!(fk_84, fk_21);
        assert_eq!(tn_84, tn_21);

        let (_, fk_orok1, tn_orok1) = compute_fav_key("Őrök");
        let (_, fk_orok2, tn_orok2) = compute_fav_key("Örök");
        assert_ne!(fk_orok1, fk_orok2);
        assert_eq!(tn_orok1, tn_orok2);
    }

    #[test]
    fn test_query_favorite_programmes_d06_year_diacritics_and_episode_matching() {
        let conn = Connection::open_in_memory().unwrap();
        migrations::run_migrations(&conn, None).unwrap();

        conn.execute_batch(
            "INSERT INTO sources (id, name, url, country_code, time_offset, sort_position) VALUES
                ('s1', 'Forrás 1', 'https://a', 'HU', 0, 0);
             INSERT INTO channels (id, source_id, name, icon) VALUES
                ('c1', 's1', 'M1', '');
             INSERT INTO favorites (title, fav_key, title_norm) VALUES
                ('A mi kis falunk - 3. rész', 'a mi kis falunk', 'a mi kis falunk'),
                ('Dűne (1984)', 'dűne (1984)', 'dune'),
                ('Őrök', 'őrök', 'orok');
             INSERT INTO programmes (channel_id, source_id, start, stop, title, desc, title_norm, start_ts, stop_ts) VALUES
                ('c1', 's1', '20261126180000 +0000', '20261126190000 +0000', 'A mi kis falunk - 4. rész', 'Epizód', 'a mi kis falunk', 2000, 2100),
                ('c1', 's1', '20261126190000 +0000', '20261126210000 +0000', 'Dűne (1984)', 'Klasszikus', 'dune', 2200, 2400),
                ('c1', 's1', '20261126210000 +0000', '20261126230000 +0000', 'Dűne (2021)', 'Új film', 'dune', 2500, 2700),
                ('c1', 's1', '20261126230000 +0000', '20261126233000 +0000', 'Őrök', 'Helyes', 'orok', 2800, 2900),
                ('c1', 's1', '20261126233000 +0000', '20261126235900 +0000', 'Örök', 'Más szó', 'orok', 3000, 3100);",
        )
        .unwrap();

        let hits = query_favorite_programmes_airings(&conn, None, false, 1500).unwrap();
        let titles: Vec<&str> = hits.iter().map(|h| h.title.as_str()).collect();
        assert_eq!(titles, vec!["A mi kis falunk - 4. rész", "Dűne (1984)", "Őrök"]);
    }

    #[test]
    fn test_get_programme_desc_lazy_truncation_and_reimport_fallback() {
        let conn = Connection::open_in_memory().unwrap();
        migrations::run_migrations(&conn, None).unwrap();

        let long_desc = "A".repeat(320);
        conn.execute(
            "INSERT INTO sources (id, name, url, country_code, time_offset, sort_position) VALUES ('s1', 'S1', 'https://a', 'HU', 1, 0)",
            [],
        ).unwrap();
        conn.execute(
            "INSERT INTO programmes (id, channel_id, source_id, start, stop, title, desc, title_norm, start_ts, stop_ts)
             VALUES (10, 'c1', 's1', '20261214200000 +0100', '20261214210000 +0100', 'Long Show', ?1, 'long show', 5000, 5600)",
            params![long_desc],
        ).unwrap();

        let progs = query_channel_programmes_inner(&conn, "s1", "c1", None).unwrap();
        assert_eq!(progs.len(), 1);
        assert!(progs[0].desc_truncated);
        assert_eq!(progs[0].desc.chars().count(), 240);

        // Direct ID hit
        let full1 = query_programme_desc_inner(&conn, Some(10), "s1", "c1", Some(5000), "Long Show").unwrap();
        assert_eq!(full1.len(), 320);

        // Stale ID (e.g., after EPG reimport re-numbered PK to 999) falls back cleanly to (source_id, channel_id, title, start_ts)
        conn.execute("UPDATE programmes SET id = 999 WHERE id = 10", []).unwrap();
        let full2 = query_programme_desc_inner(&conn, Some(10), "s1", "c1", Some(5000), "Long Show").unwrap();
        assert_eq!(full2.len(), 320);
    }
}

