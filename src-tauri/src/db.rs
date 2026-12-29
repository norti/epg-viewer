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
pub async fn get_request_stats(state: tauri::State<'_, AppState>) -> Result<RequestStatsSnapshot, String> {
    Ok(state.stats.snapshot())
}

#[tauri::command]
pub async fn reset_request_stats(state: tauri::State<'_, AppState>) -> Result<(), String> {
    state.stats.reset();
    Ok(())
}

#[derive(Default)]
pub struct RoDbPool {
    pub slots: Vec<std::sync::Arc<std::sync::Mutex<Option<Connection>>>>,
    pub(crate) next_idx: std::sync::atomic::AtomicUsize,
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
    pub http_image: reqwest::Client,
    pub http_epg: reqwest::Client,
    pub trakt: trakt::TraktState,
    pub tmdb: TmdbRuntime,
    pub stats: RequestStats,
    /// Coalesces concurrent image/logo downloads sharing the same URL.
    pub image_inflight: trakt::client::SharedInflightMap<Result<String, String>>,
    pub updater: updater::UpdaterState,
    pub google: google::GoogleState,
}

pub(crate) fn main_mmap_size_bytes() -> i64 {
    #[cfg(target_os = "android")]
    {
        67_108_864
    }
    #[cfg(not(target_os = "android"))]
    {
        268_435_456
    }
}

pub(crate) fn open_images_ro_connection(data_dir: &std::path::Path) -> Option<Connection> {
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

pub(crate) fn open_epg_ro_connection(data_dir: &std::path::Path) -> Option<Connection> {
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

pub(crate) fn ro_pool_size() -> usize {
    #[cfg(target_os = "android")]
    {
        2
    }
    #[cfg(not(target_os = "android"))]
    {
        3
    }
}

pub(crate) fn open_epg_ro_pool(data_dir: &std::path::Path) -> RoDbPool {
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
pub(crate) struct RoDbPauseGuard<'a> {
    pub(crate) state: &'a AppState,
    pub(crate) conn: &'a Connection,
    pub(crate) epg_guards: Vec<std::sync::MutexGuard<'a, Option<Connection>>>,
    pub(crate) images_guard: Option<std::sync::MutexGuard<'a, Option<Connection>>>,
}

impl<'a> RoDbPauseGuard<'a> {
    pub(crate) fn acquire(state: &'a AppState, conn: &'a Connection) -> Self {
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
    pub(crate) const MAX_CONCURRENT: usize = 4;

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

pub(crate) fn get_embedded_language(lang: &str) -> Option<&'static str> {
    match lang.to_lowercase().as_str() {
        "english" | "en" => Some(EMBEDDED_ENGLISH_LNG),
        "hungarian" | "hu" => Some(EMBEDDED_HUNGARIAN_LNG),
        _ => None,
    }
}
pub(crate) fn resolve_app_data_dir(app: &tauri::App) -> Result<PathBuf, String> {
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

pub(crate) fn open_and_init_db(data_dir: &std::path::Path) -> Result<Connection, String> {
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

pub(crate) fn is_images_db_attached(conn: &Connection) -> bool {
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

pub(crate) fn checkpoint_wal_truncate(conn: &Connection) {
    let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    if is_images_db_attached(conn) {
        let _ = conn.execute_batch("PRAGMA images_db.wal_checkpoint(TRUNCATE);");
    }
}

#[allow(dead_code)]
pub(crate) fn checkpoint_wal_passive(conn: &Connection) {
    let _ = conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE);");
    if is_images_db_attached(conn) {
        let _ = conn.execute_batch("PRAGMA images_db.wal_checkpoint(PASSIVE);");
    }
}

pub(crate) fn sqlite_db_bytes(conn: &Connection, schema: &str, file_path: Option<&std::path::Path>) -> u64 {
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

pub(crate) fn sqlite_freelist_bytes(conn: &Connection, schema: &str) -> u64 {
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

pub(crate) fn available_disk_bytes(path: &std::path::Path) -> Option<u64> {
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

pub(crate) fn cleanup_obsolete_migration_backups(data_dir: &std::path::Path) -> usize {
    let db_path = data_dir.join("epg.db");
    let current_ver: i64 = Connection::open_with_flags(
        &db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .and_then(|c| c.query_row("PRAGMA user_version", [], |r| r.get(0)))
    .unwrap_or(0);
    if current_ver < crate::migrations::latest_schema_version() as i64 {
        return 0;
    }
    let mut removed = 0usize;
    for suffix in ["epg.db.bak-v1", "epg.db.bak-v4"] {
        let candidate = data_dir.join(suffix);
        if candidate.is_file() && fs::remove_file(&candidate).is_ok() {
            removed += 1;
        }
    }
    removed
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
        let removed = conn
            .execute(
                "DELETE FROM images_db.images
             WHERE id NOT IN (SELECT DISTINCT image_id FROM images_db.image_urls)",
                [],
            )
            .unwrap_or(0);
        if removed > 0 {
            epgimg_mem_clear();
        }
        removed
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

    if let Some(epg_file) = epg_path {
        if let Some(dir) = epg_file.parent() {
            let _ = cleanup_obsolete_migration_backups(dir);
        }
    }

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
pub async fn get_database_stats(state: tauri::State<'_, AppState>) -> Result<DatabaseStats, String> {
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
pub async fn maintain_database(state: tauri::State<'_, AppState>) -> Result<MaintenanceResult, String> {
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

