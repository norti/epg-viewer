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
pub(crate) struct Channel {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) original_name: Option<String>,
    pub(crate) custom_name: Option<String>,
    pub(crate) icon: String,
    pub(crate) custom_icon: Option<String>,
    pub(crate) cached_icon: Option<String>,
    #[serde(default)]
    pub(crate) icon_failed: bool,
    pub(crate) is_favorite: bool,
    pub(crate) is_hidden: bool,
    #[serde(default)]
    pub(crate) source_id: Option<String>,
    #[serde(default)]
    pub(crate) source_name: Option<String>,
    #[serde(default)]
    pub(crate) country_code: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Programme {
    #[serde(default)]
    pub(crate) id: Option<i64>,
    pub(crate) channel: String,
    pub(crate) start: String,
    pub(crate) stop: String,
    #[serde(default)]
    pub(crate) start_ts: Option<i64>,
    #[serde(default)]
    pub(crate) stop_ts: Option<i64>,
    pub(crate) title: String,
    pub(crate) desc: String,
    #[serde(default)]
    pub(crate) desc_truncated: bool,
    #[serde(default)]
    pub(crate) source_id: Option<String>,
    #[serde(default)]
    pub(crate) time_offset: Option<i32>,
    #[serde(default)]
    pub(crate) is_trakt_watchlist: Option<bool>,
    #[serde(default)]
    pub(crate) fav_key: Option<String>,
}

#[derive(Serialize, Deserialize, Debug)]
pub(crate) struct EpgResponse {
    pub(crate) channels: Vec<Channel>,
    pub(crate) programmes: Vec<Programme>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChannelWithNow {
    #[serde(flatten)]
    pub(crate) channel: Channel,
    pub(crate) now_title: Option<String>,
    pub(crate) now_start: Option<String>,
    pub(crate) now_stop: Option<String>,
    pub(crate) now_start_ts: Option<i64>,
    pub(crate) now_stop_ts: Option<i64>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct EpgSearchHit {
    pub(crate) channel_id: String,
    pub(crate) channel_name: String,
    pub(crate) channel_icon: Option<String>,
    pub(crate) source_id: String,
    pub(crate) source_name: String,
    pub(crate) time_offset: i32,
    pub(crate) start: String,
    pub(crate) stop: String,
    pub(crate) start_ts: i64,
    pub(crate) stop_ts: i64,
    pub(crate) title: String,
    pub(crate) desc: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SourceEpgMetaResponse {
    pub(crate) channels: Vec<Channel>,
    pub(crate) dates: Vec<String>,
    pub(crate) active_channel_ids: Vec<String>,
    pub(crate) earliest_actual_start_ts: Option<i64>,
    pub(crate) time_offset: i32,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DayActiveChannelsResponse {
    pub(crate) active_channel_ids: Vec<String>,
    pub(crate) earliest_actual_start_ts: Option<i64>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WindowProgramme {
    pub(crate) id: i64,
    pub(crate) source_id: String,
    pub(crate) channel_id: String,
    pub(crate) start_ts: i64,
    pub(crate) stop_ts: i64,
    pub(crate) title: String,
    pub(crate) desc: String,
    pub(crate) desc_truncated: bool,
    pub(crate) is_trakt_watchlist: bool,
    pub(crate) fav_key: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FavoriteItem {
    pub(crate) title: String,
    pub(crate) fav_key: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ToggleFavoriteResult {
    pub(crate) is_favorite: bool,
    pub(crate) title: String,
    pub(crate) fav_key: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct EpgGridFirstHit {
    pub(crate) channel_id: String,
    pub(crate) start_ts: i64,
    pub(crate) title: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct EpgGridSearchResult {
    pub(crate) matched_channel_ids: Vec<String>,
    pub(crate) matched_titles: Vec<String>,
    pub(crate) first_hit: Option<EpgGridFirstHit>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Source {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) url: String,
    pub(crate) last_downloaded: Option<String>,
    pub(crate) country_code: Option<String>,
    pub(crate) time_offset: Option<i32>,
    #[serde(default)]
    pub(crate) sort_position: Option<i64>,
    #[serde(default)]
    pub(crate) channel_count: Option<i64>,
    #[serde(default)]
    pub(crate) favorite_count: Option<i64>,
    #[serde(default)]
    pub(crate) hidden_count: Option<i64>,
}

pub(crate) fn query_all_favorites_channels(conn: &Connection) -> Result<Vec<Channel>, String> {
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

pub(crate) fn query_source_channels(conn: &Connection, source_id: &str) -> Result<Vec<Channel>, String> {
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
pub async fn get_source_channels(state: tauri::State<'_, AppState>, source_id: String) -> Result<Vec<Channel>, String> {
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

pub(crate) async fn get_all_favorites_epg_data(state: &AppState) -> Result<EpgResponse, String> {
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
pub async fn get_epg_data(state: tauri::State<'_, AppState>, source_id: String) -> Result<EpgResponse, String> {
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

pub(crate) fn civil_days_from_ymd(year: i64, month: i64, day: i64) -> i64 {
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

pub(crate) fn ymd_from_civil_days(z: i64) -> (i64, i64, i64) {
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

pub(crate) fn date_str_epoch_window(date_str: &str) -> Option<(i64, i64)> {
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

pub(crate) fn query_channel_programmes_inner(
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
pub async fn get_channel_programmes(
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

pub(crate) fn query_source_channels_with_now_inner(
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
pub async fn get_source_channels_with_now(
    state: tauri::State<'_, AppState>,
    source_id: String,
    now_ts: Option<i64>,
) -> Result<Vec<ChannelWithNow>, String> {
    let ts = now_ts.unwrap_or_else(trakt::now_epoch_secs);
    state
        .run_ro(move |conn| query_source_channels_with_now_inner(conn, &source_id, ts))
        .await
}

pub(crate) fn search_epg_programmes_inner(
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
pub async fn search_epg_programmes(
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

pub(crate) fn get_source_time_offset(conn: &Connection, source_id: &str) -> i32 {
    conn.query_row(
        "SELECT COALESCE(time_offset, 0) FROM sources WHERE id = ?1",
        params![source_id],
        |r| r.get::<_, i32>(0),
    )
    .unwrap_or(0)
}

pub(crate) fn source_has_programmes_in_range(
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

pub(crate) fn query_source_epg_dates_inner(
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

pub(crate) fn query_day_active_channels_inner(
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

pub(crate) fn query_source_epg_meta_inner(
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
pub async fn get_source_epg_meta(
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
pub async fn get_day_active_channels(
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

pub(crate) fn query_epg_window_inner(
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

pub(crate) fn query_programme_desc_inner(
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
pub async fn get_programme_desc(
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
pub async fn get_epg_window(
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

pub(crate) fn search_epg_grid_inner(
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
pub async fn search_epg_grid(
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
pub async fn get_sources(state: tauri::State<'_, AppState>) -> Result<Vec<Source>, String> {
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
pub async fn save_source(state: tauri::State<'_, AppState>, source: Source) -> Result<(), String> {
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

pub(crate) fn delete_source_in_conn(conn: &mut Connection, source_id: &str) -> Result<(), String> {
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
pub async fn delete_source(state: tauri::State<'_, AppState>, source_id: String) -> Result<(), String> {
    let mut conn = state.db.lock().await;
    delete_source_in_conn(&mut conn, &source_id)
}


#[tauri::command]
pub async fn save_source_order(state: tauri::State<'_, AppState>, order: Vec<String>) -> Result<(), String> {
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
pub async fn clear_entire_database(state: tauri::State<'_, AppState>) -> Result<(), String> {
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
pub async fn get_favorite_programmes_airings(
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
pub async fn get_favorites(state: tauri::State<'_, AppState>) -> Result<Vec<FavoriteItem>, String> {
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
pub async fn toggle_favorite(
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
pub async fn save_channel_order(state: tauri::State<'_, AppState>, source_id: String, order: Vec<String>) -> Result<(), String> {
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
pub async fn get_sort_presets(state: tauri::State<'_, AppState>, source_id: String) -> Result<Vec<SortPreset>, String> {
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
pub async fn save_sort_preset(state: tauri::State<'_, AppState>, source_id: String, name: String, order: Vec<String>) -> Result<SortPreset, String> {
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
pub async fn rename_sort_preset(state: tauri::State<'_, AppState>, preset_id: i64, new_name: String) -> Result<(), String> {
    let conn = state.db.lock().await;
    conn.execute(
        "UPDATE channel_sort_presets SET name = ?1 WHERE id = ?2",
        params![new_name, preset_id],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn delete_sort_preset(state: tauri::State<'_, AppState>, preset_id: i64) -> Result<(), String> {
    let conn = state.db.lock().await;
    conn.execute("DELETE FROM channel_sort_presets WHERE id = ?1", params![preset_id]).map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn toggle_channel_favorite(state: tauri::State<'_, AppState>, source_id: String, channel_id: String) -> Result<bool, String> {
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
pub async fn toggle_channel_hidden(state: tauri::State<'_, AppState>, source_id: String, channel_id: String) -> Result<bool, String> {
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
pub async fn set_channel_logo(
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
pub async fn rename_channel(state: tauri::State<'_, AppState>, source_id: String, channel_id: String, name: String) -> Result<(), String> {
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
