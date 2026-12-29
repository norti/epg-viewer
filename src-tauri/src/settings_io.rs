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
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChannelUserSettingExport {
    pub(crate) source_id: String,
    pub(crate) channel_id: String,
    pub(crate) is_favorite: bool,
    pub(crate) is_hidden: bool,
    pub(crate) custom_icon: Option<String>,
    pub(crate) custom_name: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChannelOrderExport {
    pub(crate) source_id: String,
    pub(crate) channel_id: String,
    pub(crate) position: i64,
}

pub(crate) fn default_true() -> bool {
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

pub(crate) fn deserialize_bool_or_i32<'de, D>(deserializer: D) -> Result<i32, D::Error>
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
pub(crate) struct ChannelExportRow {
    pub(crate) source_id: String,
    pub(crate) source_name: String,
    pub(crate) source_url: String,
    pub(crate) channel_id: String,
    pub(crate) channel_name: String,
    #[serde(deserialize_with = "deserialize_bool_or_i32")]
    pub(crate) is_favorite: i32,
    #[serde(deserialize_with = "deserialize_bool_or_i32")]
    pub(crate) is_hidden: i32,
    pub(crate) position: Option<i64>,
    pub(crate) custom_icon: Option<String>,
    pub(crate) custom_name: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChannelDataExport {
    pub(crate) version: u32,
    pub(crate) exported_at: String,
    pub(crate) channels: Vec<ChannelExportRow>,
}

#[tauri::command]
pub async fn export_channel_data(state: tauri::State<'_, AppState>) -> Result<ChannelDataExport, String> {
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

pub(crate) fn apply_channel_user_setting_selective(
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
pub async fn import_channel_data(
    state: tauri::State<'_, AppState>,
    data: ChannelDataExport,
    options: Option<RestoreOptions>,
) -> Result<(), String> {
    let opts = options.unwrap_or_default();
    let mut conn = state.db.lock().await;
    import_channel_data_into_conn_with_options(&mut conn, data, &opts)
}

// ─────────────────────────────────────────────────────────────────────────────

pub(crate) const TMDB_SECURE_KEY: &str = "tmdb_secure_key";
pub(crate) const LEGACY_TMDB_API_KEY: &str = "tmdb_api_key";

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
pub async fn export_settings(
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
pub async fn import_settings(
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
pub async fn get_settings(state: tauri::State<'_, AppState>) -> Result<HashMap<String, String>, String> {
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
pub async fn set_setting(state: tauri::State<'_, AppState>, key: String, value: String) -> Result<(), String> {
    let res = {
        let conn = state.db.lock().await;
        set_setting_in_conn(&conn, &key, &value)
    };
    if res.is_ok() && (key == "trakt_enabled" || key.starts_with("trakt_")) {
        state.trakt.invalidate_config_cache();
    }
    res
}

pub(crate) fn load_language_content_from_conn(conn: &Connection, lang: &str) -> Result<String, String> {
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

pub(crate) fn extract_app_title(lang_json: &str) -> Option<String> {
    let parsed: serde_json::Value = serde_json::from_str(lang_json).ok()?;
    let title = parsed.get("app_title")?.as_str()?.trim();
    if title.is_empty() {
        None
    } else {
        Some(title.to_string())
    }
}

pub(crate) fn resolve_initial_window_title(conn: &Connection) -> String {
    let lang = conn
        .query_row("SELECT value FROM settings WHERE key = 'language'", [], |r| {
            r.get::<_, String>(0)
        })
        .ok()
        .map(|v| v.trim().to_lowercase())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "english".to_string());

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
pub async fn get_language_content(state: tauri::State<'_, AppState>, lang: String) -> Result<String, String> {
    let conn = state.db.lock().await;
    load_language_content_from_conn(&conn, &lang)
}

#[tauri::command]
pub async fn save_language_content(state: tauri::State<'_, AppState>, lang: String, content: String) -> Result<(), String> {
    let conn = state.db.lock().await;
    let normalized = lang.to_lowercase();
    conn.execute(
        "INSERT INTO app_languages (lang, content, updated_at) VALUES (?1, ?2, datetime('now', 'localtime'))
         ON CONFLICT(lang) DO UPDATE SET content = excluded.content, updated_at = excluded.updated_at",
        params![normalized, content],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

pub(crate) fn validate_language_json_schema(text: &str) -> Result<(), String> {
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
pub async fn download_languages_from_github(state: tauri::State<'_, AppState>) -> Result<HashMap<String, String>, String> {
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

#[tauri::command]
pub async fn pack_text_to_zip_base64(
    entry_name: String,
    content: String,
) -> Result<String, String> {
    use base64::Engine;
    let zip_bytes = crate::zip_io::write_single_file_zip(&entry_name, content.as_bytes())?;
    Ok(base64::engine::general_purpose::STANDARD.encode(zip_bytes))
}

#[tauri::command]
pub async fn unpack_text_from_base64_or_zip(
    data_b64: String,
    expected_names: Vec<String>,
) -> Result<String, String> {
    use base64::Engine;
    let raw_bytes = base64::engine::general_purpose::STANDARD
        .decode(data_b64.trim())
        .map_err(|e| format!("Base64 dekódolási hiba: {e}"))?;
    let expected_refs: Vec<&str> = expected_names.iter().map(String::as_str).collect();
    let unpacked = crate::zip_io::read_single_file_zip(
        &raw_bytes,
        &expected_refs,
        crate::zip_io::MAX_BACKUP_UNCOMPRESSED_BYTES,
    )?;
    String::from_utf8(unpacked).map_err(|e| format!("Érvénytelen UTF-8 tartalom: {e}"))
}

