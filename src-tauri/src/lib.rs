mod db;
mod epg_queries;
mod google;
mod images;
mod logger;
mod logos;
mod migrations;
mod search;
mod settings_io;
mod tmdb;
mod trakt;
mod updater;
mod xmltv;
mod zip_io;
#[cfg(test)]
mod tmdb_tests;

#[allow(unused_imports)]
pub(crate) use db::*;
#[allow(unused_imports)]
pub(crate) use epg_queries::*;
#[allow(unused_imports)]
pub(crate) use images::*;
#[allow(unused_imports)]
pub(crate) use logos::*;
#[allow(unused_imports)]
pub(crate) use settings_io::*;
#[allow(unused_imports)]
pub(crate) use tmdb::*;
#[allow(unused_imports)]
pub(crate) use xmltv::*;

#[cfg(test)]
use flate2::read::GzDecoder;
#[cfg(test)]
use crate::migrations::EMBEDDED_ENGLISH_LNG;
#[cfg(test)]
use std::fs;
use rusqlite::{params, Connection};
use serde::Serialize;
use std::collections::HashMap;
#[cfg(test)]
use std::io::Read;
use tokio::sync::Mutex;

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
                    logger::log_error("backfill", &format!("programmes backfill hiba ({}/3): {}", consecutive_errors, e));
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

pub(crate) fn ensure_rustls_crypto_provider() {
    // Matches tauri & tauri-plugin-updater's ring provider (avoids duplicate aws-lc-rs/cmake builds).
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
}

#[cfg(target_os = "android")]
fn android_webpki_root_certs() -> &'static [reqwest::Certificate] {
    static CERTS: std::sync::OnceLock<Vec<reqwest::Certificate>> = std::sync::OnceLock::new();
    CERTS.get_or_init(|| {
        let certs: Vec<reqwest::Certificate> = webpki_root_certs::TLS_SERVER_ROOT_CERTS
            .iter()
            .filter_map(|cert| reqwest::Certificate::from_der(cert.as_ref()).ok())
            .collect();
        assert!(
            !certs.is_empty(),
            "webpki-root-certs must provide at least one root certificate"
        );
        certs
    })
}

pub(crate) fn new_http_client_builder() -> reqwest::ClientBuilder {
    ensure_rustls_crypto_provider();
    let builder = reqwest::Client::builder();
    #[cfg(target_os = "android")]
    let builder = builder.tls_certs_only(android_webpki_root_certs().iter().cloned());
    builder
}

fn base_http_builder() -> reqwest::ClientBuilder {
    new_http_client_builder()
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
        .unwrap_or_else(|e| {
            eprintln!("HTTP kliens létrehozási hiba: {e}");
            reqwest::Client::new()
        });

    let http_image_client = build_image_http_client().unwrap_or_else(|e| {
        eprintln!("Kép HTTP kliens létrehozási hiba: {e}");
        reqwest::Client::new()
    });

    // Dedicated client for EPG downloads: shares base settings (user agent, redirects, pool limits)
    // with gzip transport compression enabled for plain .xml feeds (while decode_xmltv_bytes still
    // transparently handles .xml.gz files via magic bytes) and a 300s timeout for large XML/GZ downloads.
    let http_epg_client = base_http_builder()
        .connect_timeout(std::time::Duration::from_secs(30))
        .timeout(std::time::Duration::from_secs(300))
        .build()
        .unwrap_or_else(|e| {
            eprintln!("EPG HTTP kliens létrehozási hiba: {e}");
            reqwest::Client::new()
        });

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
            let allowed_origin: &'static str = match request
                .headers()
                .get("origin")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
            {
                "https://tauri.localhost" => "https://tauri.localhost",
                "tauri://localhost" => "tauri://localhost",
                _ => "http://tauri.localhost",
            };

            let build_ok = move |mime: &str, bytes: Vec<u8>| {
                let mut builder = tauri::http::Response::builder()
                    .status(200)
                    .header("Content-Type", mime)
                    .header("X-Content-Type-Options", "nosniff")
                    .header("Cache-Control", "public, max-age=31536000, immutable")
                    .header("Access-Control-Allow-Origin", allowed_origin)
                    .header("Vary", "Origin");
                if mime.eq_ignore_ascii_case("image/svg+xml") {
                    builder = builder.header(
                        "Content-Security-Policy",
                        "default-src 'none'; style-src 'unsafe-inline'; sandbox",
                    );
                }
                builder.body(bytes).unwrap_or_else(|_| {
                    tauri::http::Response::builder()
                        .status(500)
                        .body(Vec::new())
                        .unwrap_or_else(|_| tauri::http::Response::new(Vec::new()))
                })
            };

            let build_not_found = move || {
                tauri::http::Response::builder()
                    .status(404)
                    .header("Content-Type", "text/plain")
                    .header("Cache-Control", "no-store")
                    .header("Access-Control-Allow-Origin", allowed_origin)
                    .header("Vary", "Origin")
                    .body(Vec::new())
                    .unwrap_or_else(|_| tauri::http::Response::new(Vec::new()))
            };

            if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
                responder.respond(build_not_found());
                return;
            }

            // Fast path: serve cached logos/posters directly from bounded in-memory LRU without SQLite mutex or spawn_blocking.
            if let Some(cached) = epgimg_mem_get(&sha) {
                responder.respond(build_ok(&cached.0, cached.1.clone()));
                return;
            }

            let conn_opt = images_ro_for_proto.get().cloned();
            tauri::async_runtime::spawn_blocking(move || {
                let found = conn_opt.and_then(|arc| {
                    let guard = arc.lock().ok()?;
                    let conn = guard.as_ref()?;
                    read_image_bytes_by_sha256(conn, &sha)
                });

                match found {
                    Some((mime, bytes)) => {
                        let cached = epgimg_mem_insert(sha, mime, bytes);
                        responder.respond(build_ok(&cached.0, cached.1.clone()));
                    }
                    None => responder.respond(build_not_found()),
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
            logger::init_logger(&data_dir);
            logger::log_info(
                "startup",
                &format!("EPG Viewer v{} ({})", env!("CARGO_PKG_VERSION"), std::env::consts::OS),
            );
            let db_conn = open_and_init_db(&data_dir).map_err(|e| {
                logger::log_error("db", &e);
                std::io::Error::other(e)
            })?;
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
                http_image: http_image_client,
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
            let maint_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                use tauri::Manager;
                tokio::time::sleep(std::time::Duration::from_secs(8)).await;
                let st = maint_handle.state::<AppState>();
                let data_dir = st.data_dir.clone();
                let wal_threshold: u64 = 8 * 1024 * 1024;
                let epg_wal_len = std::fs::metadata(data_dir.join("epg.db-wal"))
                    .map(|m| m.len())
                    .unwrap_or(0);
                let img_wal_len = std::fs::metadata(data_dir.join("images.db-wal"))
                    .map(|m| m.len())
                    .unwrap_or(0);
                if epg_wal_len > wal_threshold || img_wal_len > wal_threshold {
                    if let Ok(conn) = st.db.try_lock() {
                        checkpoint_wal_truncate(&conn);
                        logger::log_info(
                            "db",
                            &format!(
                                "Induláskori WAL checkpoint lefutott (epg={} MB, img={} MB)",
                                epg_wal_len / (1024 * 1024),
                                img_wal_len / (1024 * 1024)
                            ),
                        );
                    }
                }
                let removed = cleanup_obsolete_migration_backups(&data_dir);
                if removed > 0 {
                    logger::log_info(
                        "db",
                        &format!("Elavult migrációs mentések törölve: {removed} db"),
                    );
                }
            });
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
                        logger::log_error("google_drive", &format!("Google Drive startup ellenőrzés hiba: {e}"));
                    }
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            epg_queries::get_epg_data,
            epg_queries::get_source_epg_meta,
            epg_queries::get_day_active_channels,
            epg_queries::get_epg_window,
            epg_queries::get_programme_desc,
            epg_queries::search_epg_grid,
            epg_queries::get_source_channels,
            epg_queries::get_channel_programmes,
            epg_queries::get_source_channels_with_now,
            epg_queries::search_epg_programmes,
            epg_queries::get_sources,
            epg_queries::save_source,
            epg_queries::delete_source,
            epg_queries::save_source_order,
            epg_queries::clear_entire_database,
            xmltv::update_source_epg,
            epg_queries::get_favorites,
            epg_queries::get_favorite_programmes_airings,
            epg_queries::toggle_favorite,
            epg_queries::save_channel_order,
            epg_queries::get_sort_presets,
            epg_queries::save_sort_preset,
            epg_queries::rename_sort_preset,
            epg_queries::delete_sort_preset,
            epg_queries::toggle_channel_favorite,
            epg_queries::toggle_channel_hidden,
            epg_queries::set_channel_logo,
            epg_queries::rename_channel,
            logos::cache_logo,
            images::get_cached_logo,
            images::find_duplicate_logos,
            images::deduplicate_logos,
            images::get_image_cache_stats,
            images::clear_logo_cache,
            images::clear_poster_cache,
            images::clear_all_image_cache,
            db::get_database_stats,
            db::maintain_database,
            logos::get_channel_logo_stats,
            logos::get_uncached_logo_channels,
            logos::get_failed_logo_channels,
            logos::get_restored_uncached_logo_urls,
            logos::clear_channel_logo_urls,
            logos::clear_specific_channel_logo_urls,
            logos::get_missing_logo_channels,
            logos::preload_logo_sources,
            logos::find_channel_logo_github,
            logos::find_channel_logos_github_batch,
            logos::find_channel_logo_wikimedia,
            logos::search_channel_logos,
            logos::clean_and_slugify_channel,
            settings_io::export_settings,
            settings_io::import_settings,
            settings_io::export_channel_data,
            settings_io::import_channel_data,
            settings_io::pack_text_to_zip_base64,
            settings_io::unpack_text_from_base64_or_zip,
            logger::log_frontend_event,
            logger::get_diagnostic_log_info,
            logger::read_diagnostic_log,
            logger::export_diagnostic_log_zip,
            logger::clear_diagnostic_log,
            settings_io::get_settings,
            settings_io::set_setting,
            settings_io::get_language_content,
            settings_io::save_language_content,
            settings_io::download_languages_from_github,
            tmdb::get_tmdb_details,
            tmdb::get_tmdb_details_for_lang,
            tmdb::get_tmdb_api_key_status,
            tmdb::get_tmdb_api_key,
            tmdb::set_tmdb_api_key,
            tmdb::clear_tmdb_cache,
            tmdb::test_tmdb_api_key,
            tmdb::search_tmdb,
            tmdb::set_tmdb_match,
            tmdb::clear_tmdb_match,
            db::get_request_stats,
            db::reset_request_stats,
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

        // No saved language -> defaults to English
        assert_eq!(
            resolve_initial_window_title(&conn),
            extract_app_title(EMBEDDED_ENGLISH_LNG).unwrap()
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
            http: new_http_client_builder().build().unwrap(),
            http_image: build_image_http_client().unwrap(),
            http_epg: new_http_client_builder().build().unwrap(),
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
        // SEC-02: strict SSRF checks (block loopback / link-local / private RFC1918 / localhost)
        assert!(is_blocked_image_url_strict("http://127.0.0.1:8080/logo.png"));
        assert!(is_blocked_image_url_strict("http://169.254.169.254/latest/meta-data"));
        assert!(is_blocked_image_url_strict("http://[::1]/logo.png"));
        assert!(is_blocked_image_url_strict("http://localhost/logo.png"));
        assert!(is_blocked_image_url_strict("http://192.168.1.50:9981/imagecache/1"));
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

    #[test]
    fn test_v18_to_v19_file_upgrade_vacuum_and_epgimg() {
        let temp_dir = std::env::temp_dir().join(format!(
            "epg_v18_v19_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&temp_dir).unwrap();
        let epg_path = temp_dir.join("epg.db");
        let images_path = temp_dir.join("images.db");

        let sha = "e".repeat(64);
        let raw_png: &[u8] = b"\x89PNG\r\n\x1a\nV18";

        {
            let epg_v18 = Connection::open(&epg_path).unwrap();
            let img_sql_path = images_path.to_string_lossy().replace('\'', "''");
            epg_v18
                .execute_batch(&format!(
                    "ATTACH DATABASE '{}' AS images_db;
                     CREATE TABLE IF NOT EXISTS images_db.images (id INTEGER PRIMARY KEY AUTOINCREMENT, sha256 TEXT NOT NULL UNIQUE, mime_type TEXT NOT NULL, byte_size INTEGER NOT NULL, data BLOB NOT NULL, created_at TEXT NOT NULL);
                     CREATE TABLE IF NOT EXISTS images_db.image_urls (url TEXT PRIMARY KEY, image_id INTEGER NOT NULL, image_type TEXT NOT NULL, created_at TEXT NOT NULL);",
                    img_sql_path
                ))
                .unwrap();
            for (i, mig) in migrations::MIGRATIONS[..18].iter().enumerate() {
                let v = (i + 1) as i64;
                mig(&epg_v18).unwrap();
                epg_v18.pragma_update(None, "user_version", v).unwrap();
            }
            epg_v18
                .execute(
                    "INSERT INTO favorites (title) VALUES ('Őrök'), ('Örök'), ('Híradó - 1. rész')",
                    [],
                )
                .unwrap();
            epg_v18
                .execute(
                    "INSERT INTO images_db.images (sha256, mime_type, byte_size, data, created_at)
                     VALUES (?1, 'image/png', ?2, ?3, datetime('now'))",
                    params![sha, raw_png.len() as i64, raw_png],
                )
                .unwrap();
            epg_v18
                .execute(
                    "INSERT INTO images_db.image_urls (url, image_id, image_type, created_at)
                     VALUES ('https://example.com/logo.png', 1, 'logo', datetime('now'))",
                    [],
                )
                .unwrap();
        }

        // Upgrade via real app initialization path
        let conn = open_and_init_db(&temp_dir).unwrap();
        let ver: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(ver, migrations::MIGRATIONS.len() as i64);

        let fav_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM favorites", [], |r| r.get(0))
            .unwrap();
        assert_eq!(fav_count, 3);

        // Verify RO pool & epgimg: lookup work alongside Vacuum via RoDbPauseGuard
        let ro_pool = open_epg_ro_pool(&temp_dir);
        let img_ro = open_images_ro_connection(&temp_dir).unwrap();
        assert_eq!(
            read_image_bytes_by_sha256(&img_ro, &sha),
            Some(("image/png".to_string(), raw_png.to_vec()))
        );
        drop(img_ro);

        let img_ro_arc = std::sync::Arc::new(std::sync::Mutex::new(open_images_ro_connection(
            &temp_dir,
        )));
        let st = AppState {
            data_dir: temp_dir.clone(),
            db: Mutex::new(conn),
            epg_ro_db: ro_pool,
            images_ro_db: Some(std::sync::Arc::clone(&img_ro_arc)),
            http: new_http_client_builder().build().unwrap(),
            http_image: build_image_http_client().unwrap(),
            http_epg: new_http_client_builder().build().unwrap(),
            trakt: trakt::TraktState::new(&Connection::open_in_memory().unwrap()),
            tmdb: TmdbRuntime::new(),
            stats: RequestStats::default(),
            image_inflight: std::sync::Mutex::new(HashMap::new()),
            updater: updater::UpdaterState::default(),
            google: google::GoogleState::new(),
        };

        {
            let db_guard = st.db.blocking_lock();
            let ro_pause = RoDbPauseGuard::acquire(&st, &db_guard);
            let res = maintain_database_inner(
                &db_guard,
                Some(epg_path.as_path()),
                Some(images_path.as_path()),
            )
            .unwrap();
            assert!(res.before_bytes > 0);
            assert!(res.after_bytes > 0);
            drop(ro_pause);
        }

        // Re-verify epgimg: RO connection is restored after VACUUM
        let guard = img_ro_arc.lock().unwrap();
        let reopened_img = guard.as_ref().expect("images_ro_db must reopen after RoDbPauseGuard drop");
        assert_eq!(
            read_image_bytes_by_sha256(reopened_img, &sha),
            Some(("image/png".to_string(), raw_png.to_vec()))
        );
        drop(guard);
        drop(st);

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_split_truncated_desc_utf8_boundaries() {
        let short = "Rövid magyar leírás: áéíóöőúüű".to_string();
        let (d0, t0) = split_truncated_desc(short.clone());
        assert_eq!(d0, short);
        assert!(!t0);

        let exact_240: String = "ő".repeat(240);
        let (d1, t1) = split_truncated_desc(exact_240.clone());
        assert_eq!(d1.chars().count(), 240);
        assert_eq!(d1, exact_240);
        assert!(!t1);

        let over_241: String = format!("{}ű", "ő".repeat(240));
        let (d2, t2) = split_truncated_desc(over_241);
        assert_eq!(d2.chars().count(), 240);
        assert_eq!(d2, exact_240);
        assert!(t2);
    }

    #[test]
    fn test_resolve_fav_key_cached_parity() {
        let samples = [
            "Dűne (2021) [HD]",
            "Híradó - 3. évad 4. rész (12)",
            "Az ördög ügyvédje",
        ];
        for s in samples {
            let (_, expected, _) = compute_fav_key(s);
            assert_eq!(resolve_fav_key_cached(s), expected);
            // Second call hits the process-wide cache
            assert_eq!(resolve_fav_key_cached(s), expected);
        }
    }

    #[test]
    fn test_epgimg_mem_cache_hit_and_clear() {
        let sha = "f".repeat(64);
        epgimg_mem_clear();
        assert!(epgimg_mem_get(&sha).is_none());

        let inserted = epgimg_mem_insert(sha.clone(), "image/png".to_string(), b"\x89PNGtest".to_vec());
        assert_eq!(inserted.0, "image/png");
        assert_eq!(inserted.1, b"\x89PNGtest");

        let hit = epgimg_mem_get(&sha).expect("expected in-memory cache hit");
        assert_eq!(hit.0, "image/png");
        assert_eq!(hit.1, b"\x89PNGtest");

        // Oversized items (> MAX_EPGIMG_ITEM_BYTES) are returned but not retained in cache
        let big_sha = "e".repeat(64);
        let _ = epgimg_mem_insert(big_sha.clone(), "image/jpeg".to_string(), vec![7u8; 600 * 1024]);
        assert!(epgimg_mem_get(&big_sha).is_none());

        epgimg_mem_clear();
        assert!(epgimg_mem_get(&sha).is_none());
    }
}

