use crate::trakt::{iso_utc_to_epoch, now_epoch_secs};
use crate::{clean_title, normalise_for_match, AppState};
use rusqlite::{params, Connection};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;

#[derive(Debug, Clone)]
pub struct TrackedItem {
    pub trakt_id: i64,
    pub media_type: String,
    pub title: String,
    pub title_hu: Option<String>,
    pub aliases: Vec<String>,
    pub year: Option<i64>,
    pub tmdb_id: Option<i64>,
    pub on_watchlist: bool,
}

#[derive(Debug, Clone)]
pub struct WatchlistRef {
    pub trakt_id: i64,
    pub tmdb_id: Option<i64>,
    pub media_type: String,
    pub year: Option<i64>,
    pub on_watchlist: bool,
}

/// Loads all Trakt items tracked for EPG matching:
/// 1. Watchlist items (`trakt_watchlist_cache`, `on_watchlist = true`)
/// 2. Shows in the user's personal calendar (`trakt_calendar_cache WHERE scope = 'my'`,
///    covering Today / Tomorrow / Further premieres and My Calendar)
/// 3. Continue Watching shows (`trakt_show_progress` with an aired, unwatched next episode,
///    appearing in Today's premieres)
pub fn load_tracked_items(conn: &Connection, now_secs: i64) -> rusqlite::Result<Vec<TrackedItem>> {
    let mut items: Vec<TrackedItem> = Vec::new();
    let mut seen: HashSet<(String, i64)> = HashSet::new();

    // 1. Watchlist items (shows & movies)
    {
        let mut stmt = conn.prepare(
            "WITH tmdb_titles AS (
                SELECT tmdb_id, media_type, MAX(NULLIF(hu_title, '')) AS hu_title
                FROM tmdb_cache
                WHERE tmdb_id IS NOT NULL AND media_type != 'none'
                GROUP BY tmdb_id, media_type
             )
             SELECT w.trakt_id,
                    w.media_type,
                    w.title,
                    COALESCE(NULLIF(w.title_hu, ''), tm.hu_title) AS title_hu,
                    w.aliases_json,
                    w.year,
                    w.tmdb_id
             FROM trakt_watchlist_cache w
             LEFT JOIN tmdb_titles tm
               ON tm.tmdb_id = w.tmdb_id
              AND tm.media_type = CASE WHEN w.media_type = 'movie' THEN 'movie' ELSE 'tv' END",
        )?;
        let rows = stmt.query_map([], |r| {
            let trakt_id: i64 = r.get(0)?;
            let media_type: String = r.get(1)?;
            let title: String = r.get(2)?;
            let title_hu: Option<String> = r.get(3)?;
            let aliases_str: Option<String> = r.get(4)?;
            let aliases: Vec<String> = aliases_str
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default();
            let year: Option<i64> = r.get(5)?;
            let tmdb_id: Option<i64> = r.get(6)?;
            Ok(TrackedItem {
                trakt_id,
                media_type,
                title,
                title_hu,
                aliases,
                year,
                tmdb_id,
                on_watchlist: true,
            })
        })?;
        for item in rows.flatten() {
            if seen.insert((item.media_type.clone(), item.trakt_id)) {
                items.push(item);
            }
        }
    }

    // 2. My Calendar shows (Today / Tomorrow / Further premieres & 30-day My Calendar)
    {
        let mut stmt = conn.prepare(
            "SELECT DISTINCT
                c.show_trakt_id,
                COALESCE(NULLIF(tc.title, ''), NULLIF(c.show_title, ''), '') AS title,
                tm.hu_title,
                tc.year,
                COALESCE(c.show_tmdb_id, tc.tmdb_id) AS tmdb_id
             FROM trakt_calendar_cache c
             LEFT JOIN trakt_cache tc ON tc.media_type = 'show' AND tc.trakt_id = c.show_trakt_id
             LEFT JOIN v_tmdb_tv tm ON tm.tmdb_id = COALESCE(c.show_tmdb_id, tc.tmdb_id)
             WHERE c.scope = 'my'",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(TrackedItem {
                trakt_id: r.get(0)?,
                media_type: "show".to_string(),
                title: r.get(1)?,
                title_hu: r.get(2)?,
                aliases: Vec::new(),
                year: r.get(3)?,
                tmdb_id: r.get(4)?,
                on_watchlist: false,
            })
        })?;
        for item in rows.flatten() {
            if item.title.is_empty() && item.tmdb_id.is_none() {
                continue;
            }
            if seen.insert((item.media_type.clone(), item.trakt_id)) {
                items.push(item);
            }
        }
    }

    // 3. Continue Watching shows (aired, unwatched next episode appearing in Today's premieres)
    {
        let mut stmt = conn.prepare(
            "SELECT p.show_trakt_id,
                    COALESCE(NULLIF(tc.title, ''), '') AS title,
                    tm.hu_title,
                    tc.year,
                    tc.tmdb_id,
                    COALESCE(
                        p.next_episode_first_aired,
                        (SELECT c.first_aired FROM trakt_calendar_cache c WHERE c.episode_trakt_id = p.next_episode_trakt_id LIMIT 1)
                    ) AS first_aired
             FROM trakt_show_progress p
             LEFT JOIN trakt_cache tc ON tc.media_type = 'show' AND tc.trakt_id = p.show_trakt_id
             LEFT JOIN v_tmdb_tv tm ON tm.tmdb_id = tc.tmdb_id
             LEFT JOIN trakt_episodes e
               ON e.show_trakt_id = p.show_trakt_id
              AND e.season = p.next_season
              AND e.episode = p.next_episode
             WHERE p.hidden_from_progress = 0
               AND COALESCE(p.completed, 0) > 0
               AND p.next_episode_trakt_id IS NOT NULL
               AND p.next_season IS NOT NULL
               AND p.next_episode IS NOT NULL
               AND e.watched_at IS NULL",
        )?;
        let rows = stmt.query_map([], |r| {
            let first_aired: Option<String> = r.get(5)?;
            Ok((
                TrackedItem {
                    trakt_id: r.get(0)?,
                    media_type: "show".to_string(),
                    title: r.get(1)?,
                    title_hu: r.get(2)?,
                    aliases: Vec::new(),
                    year: r.get(3)?,
                    tmdb_id: r.get(4)?,
                    on_watchlist: false,
                },
                first_aired,
            ))
        })?;
        for (item, first_aired) in rows.flatten() {
            let aired_ok = first_aired
                .as_deref()
                .and_then(iso_utc_to_epoch)
                .is_some_and(|ts| ts <= now_secs);
            if !aired_ok {
                continue;
            }
            if item.title.is_empty() && item.tmdb_id.is_none() {
                continue;
            }
            if seen.insert((item.media_type.clone(), item.trakt_id)) {
                items.push(item);
            }
        }
    }

    Ok(items)
}

#[derive(Debug, Clone)]
pub struct TrackedTitleMeta {
    pub title: String,
    pub title_hu: Option<String>,
    pub aliases: Vec<String>,
    pub tmdb_id: Option<i64>,
    pub year: Option<i64>,
    pub on_watchlist: bool,
}

#[derive(Debug, Default)]
pub struct TitleIndex {
    index: HashMap<String, Vec<WatchlistRef>>,
    meta: HashMap<(String, i64), TrackedTitleMeta>,
    pub content_fingerprint: u64,
    initialized: bool,
}

fn fnv1a_update_bytes(hash: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *hash ^= b as u64;
        *hash = hash.wrapping_mul(0x100000001b3);
    }
    *hash ^= 0xff;
    *hash = hash.wrapping_mul(0x100000001b3);
}

impl TitleIndex {
    pub fn build_from_db(conn: &Connection) -> rusqlite::Result<Self> {
        Self::build_from_db_at(conn, now_epoch_secs())
    }

    pub fn build_from_db_at(conn: &Connection, now_secs: i64) -> rusqlite::Result<Self> {
        let mut index: HashMap<String, Vec<WatchlistRef>> = HashMap::new();
        let mut meta: HashMap<(String, i64), TrackedTitleMeta> = HashMap::new();
        let tracked = load_tracked_items(conn, now_secs)?;

        let mut tmdb_stmt = conn.prepare(
            "SELECT title, hu_title, en_title, original_title
             FROM tmdb_cache
             WHERE tmdb_id = ?1 AND media_type != 'none'",
        )?;

        for item in tracked {
            let wl_ref = WatchlistRef {
                trakt_id: item.trakt_id,
                tmdb_id: item.tmdb_id,
                media_type: item.media_type.clone(),
                year: item.year,
                on_watchlist: item.on_watchlist,
            };

            meta.insert(
                (item.media_type, item.trakt_id),
                TrackedTitleMeta {
                    title: item.title.clone(),
                    title_hu: item.title_hu.clone(),
                    aliases: item.aliases.clone(),
                    tmdb_id: item.tmdb_id,
                    year: item.year,
                    on_watchlist: item.on_watchlist,
                },
            );

            let mut variants: Vec<String> = Vec::new();
            if !item.title.is_empty() {
                variants.push(item.title);
            }
            if let Some(hu) = item.title_hu {
                variants.push(hu);
            }
            variants.extend(item.aliases);

            if let Some(tid) = item.tmdb_id {
                if let Ok(mapped) = tmdb_stmt.query_map(params![tid], |r| {
                    Ok((
                        r.get::<_, Option<String>>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, Option<String>>(3)?,
                    ))
                }) {
                    for (t, hu, en, orig) in mapped.flatten() {
                        if let Some(s) = t {
                            variants.push(s);
                        }
                        if let Some(s) = hu {
                            variants.push(s);
                        }
                        if let Some(s) = en {
                            variants.push(s);
                        }
                        if let Some(s) = orig {
                            variants.push(s);
                        }
                    }
                }
            }

            let mut seen_norms = HashSet::new();
            for v in variants {
                let cleaned = clean_title(&v);
                let norm = normalise_for_match(&cleaned);
                if !norm.is_empty() && seen_norms.insert(norm.clone()) {
                    let entry = index.entry(norm).or_default();
                    if !entry
                        .iter()
                        .any(|r| r.trakt_id == wl_ref.trakt_id && r.media_type == wl_ref.media_type)
                    {
                        entry.push(wl_ref.clone());
                    }
                }
                let raw_norm = normalise_for_match(&v);
                if !raw_norm.is_empty() && seen_norms.insert(raw_norm.clone()) {
                    let entry = index.entry(raw_norm).or_default();
                    if !entry
                        .iter()
                        .any(|r| r.trakt_id == wl_ref.trakt_id && r.media_type == wl_ref.media_type)
                    {
                        entry.push(wl_ref.clone());
                    }
                }
            }
        }

        // Compute deterministic 64-bit content fingerprint over sorted keys + tracked metadata
        let mut content_fingerprint: u64 = 0xcbf29ce484222325;
        let mut sorted_keys: Vec<&String> = index.keys().collect();
        sorted_keys.sort();
        for k in sorted_keys {
            fnv1a_update_bytes(&mut content_fingerprint, k.as_bytes());
            if let Some(refs) = index.get(k) {
                type FingerprintRef<'a> = (&'a str, i64, Option<i64>, Option<i64>, bool);
                let mut sorted_refs: Vec<FingerprintRef<'_>> = refs
                    .iter()
                    .map(|r| {
                        (
                            r.media_type.as_str(),
                            r.trakt_id,
                            r.tmdb_id,
                            r.year,
                            r.on_watchlist,
                        )
                    })
                    .collect();
                sorted_refs.sort_unstable();
                for (mt, tid, tmdb, yr, owl) in sorted_refs {
                    fnv1a_update_bytes(&mut content_fingerprint, mt.as_bytes());
                    fnv1a_update_bytes(&mut content_fingerprint, &tid.to_le_bytes());
                    fnv1a_update_bytes(
                        &mut content_fingerprint,
                        &tmdb.unwrap_or(-1).to_le_bytes(),
                    );
                    fnv1a_update_bytes(&mut content_fingerprint, &yr.unwrap_or(-1).to_le_bytes());
                    fnv1a_update_bytes(&mut content_fingerprint, &[owl as u8]);
                }
            }
        }
        let mut meta_keys: Vec<&(String, i64)> = meta.keys().collect();
        meta_keys.sort();
        for mk in meta_keys {
            fnv1a_update_bytes(&mut content_fingerprint, mk.0.as_bytes());
            fnv1a_update_bytes(&mut content_fingerprint, &mk.1.to_le_bytes());
            if let Some(m) = meta.get(mk) {
                fnv1a_update_bytes(&mut content_fingerprint, m.title.as_bytes());
                fnv1a_update_bytes(
                    &mut content_fingerprint,
                    m.title_hu.as_deref().unwrap_or("").as_bytes(),
                );
            }
        }

        Ok(Self {
            index,
            meta,
            content_fingerprint,
            initialized: true,
        })
    }

    pub fn lookup(&self, norm_title: &str) -> Option<&Vec<WatchlistRef>> {
        self.index.get(norm_title)
    }

    pub fn meta_for(&self, media_type: &str, trakt_id: i64) -> Option<&TrackedTitleMeta> {
        self.meta.get(&(media_type.to_string(), trakt_id))
    }

    pub fn norm_keys(&self) -> Vec<String> {
        self.index.keys().cloned().collect()
    }

    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }
}

pub async fn rebuild_title_index_checked(state: &AppState) -> (u64, bool) {
    let build_res = state
        .run_ro(|conn| TitleIndex::build_from_db(conn).map_err(|e| e.to_string()))
        .await;
    let new_index = match build_res {
        Ok(idx) => idx,
        Err(err) => {
            eprintln!("[Trakt] TitleIndex építési hiba (előző index megtartva): {}", err);
            let cur_ver = state.trakt.watchlist_version.load(Ordering::SeqCst);
            return (cur_ver, false);
        }
    };
    let changed = {
        let mut idx_guard = state.trakt.title_index.write().await;
        let unchanged =
            idx_guard.initialized && idx_guard.content_fingerprint == new_index.content_fingerprint;
        *idx_guard = std::sync::Arc::new(new_index);
        !unchanged
    };
    if !changed {
        let cur_ver = state.trakt.watchlist_version.load(Ordering::SeqCst);
        return (cur_ver, false);
    }
    let new_ver = state.trakt.watchlist_version.fetch_add(1, Ordering::SeqCst) + 1;
    {
        let conn = state.db.lock().await;
        let _ = conn.execute(
            "INSERT INTO trakt_sync_state (key, value) VALUES ('watchlist_version', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![new_ver.to_string()],
        );
    }
    {
        let mut mc = state.trakt.match_cache.write().await;
        mc.0 = new_ver;
        mc.1.clear();
    }
    (new_ver, true)
}

pub async fn rebuild_title_index(state: &AppState) -> u64 {
    rebuild_title_index_checked(state).await.0
}

pub async fn invalidate_match_cache(state: &AppState) {
    let new_ver = state.trakt.watchlist_version.fetch_add(1, Ordering::SeqCst) + 1;
    let mut mc = state.trakt.match_cache.write().await;
    mc.0 = new_ver;
    mc.1.clear();
}

pub fn find_matching_watchlist_ref(
    conn: &Connection,
    index: &TitleIndex,
    raw_title: &str,
) -> Option<WatchlistRef> {
    if index.is_empty() {
        return None;
    }
    let (clean, year_hint, cache_key) = crate::tmdb_cache_query_key(raw_title);
    let norm = normalise_for_match(&clean);
    if norm.is_empty() {
        return None;
    }

    let refs = index.lookup(&norm)?;

    // Check tmdb_cache for manual Fix overrides or non-expired 'none' negative markers
    let tmdb_row: Option<(Option<i64>, Option<String>)> = conn
        .query_row(
            "SELECT tmdb_id, media_type FROM tmdb_cache
             WHERE query_title IN (?1, ?2)
               AND NOT (media_type = 'none' AND is_manual = 0 AND updated_at < datetime('now', 'localtime', '-7 days'))
             ORDER BY CASE WHEN query_title = ?1 THEN 0 ELSE 1 END,
                      is_manual DESC,
                      CASE WHEN lang = 'hu-HU' THEN 0 ELSE 1 END,
                      updated_at DESC
             LIMIT 1",
            params![cache_key, clean],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok();

    if let Some((tmdb_id_opt, media_type_opt)) = tmdb_row {
        if media_type_opt.as_deref() == Some("none") || tmdb_id_opt.is_none() {
            return None;
        }
        if let Some(cache_tmdb_id) = tmdb_id_opt {
            return refs
                .iter()
                .find(|r| r.tmdb_id == Some(cache_tmdb_id))
                .cloned();
        }
    }

    // No tmdb_cache row: accept unless year hint clearly conflicts with watchlist item year
    refs.iter()
        .find(|r| match (year_hint, r.year) {
            (Some(yh), Some(wy)) => (yh as i64 - wy).abs() <= 1,
            _ => true,
        })
        .cloned()
}

pub fn check_title_against_index(
    conn: &Connection,
    index: &TitleIndex,
    raw_title: &str,
) -> bool {
    find_matching_watchlist_ref(conn, index, raw_title).is_some()
}

/// Evaluates a pre-filtered list of `(raw_title, clean, year_hint, cache_key, norm)` candidates
/// that already matched `index.lookup(&norm)` using a single batched `tmdb_cache` SQL query.
/// Produces identical boolean results to calling `check_title_against_index` per title.
pub(crate) fn evaluate_indexed_candidates_batch(
    conn: &Connection,
    index: &TitleIndex,
    candidates: &[(String, String, Option<u32>, String, String)],
) -> Vec<(String, bool)> {
    if candidates.is_empty() {
        return Vec::new();
    }

    let mut query_keys_set: HashSet<&str> = HashSet::with_capacity(candidates.len() * 2);
    for (_, clean, _, cache_key, _) in candidates {
        query_keys_set.insert(cache_key.as_str());
        query_keys_set.insert(clean.as_str());
    }
    let query_keys: Vec<&str> = query_keys_set.into_iter().collect();

    // Best tmdb_cache row per `query_title`: (is_manual, is_hu, updated_at, tmdb_id, media_type)
    type BestRow = (i64, u8, String, Option<i64>, Option<String>);
    let mut best_by_query: HashMap<String, BestRow> = HashMap::new();

    if let Ok(json_keys) = serde_json::to_string(&query_keys) {
        if let Ok(mut stmt) = conn.prepare_cached(
            "SELECT query_title, tmdb_id, media_type, COALESCE(is_manual, 0), COALESCE(lang, ''), COALESCE(updated_at, '')
             FROM tmdb_cache
             WHERE query_title IN (SELECT DISTINCT value FROM json_each(?1))
               AND NOT (media_type = 'none' AND is_manual = 0 AND updated_at < datetime('now', 'localtime', '-7 days'))",
        ) {
            if let Ok(rows) = stmt.query_map(params![json_keys], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<i64>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                ))
            }) {
                for (qt, tmdb_id, media_type, is_manual, lang, updated_at) in rows.flatten() {
                    let is_hu: u8 = if lang == "hu-HU" { 1 } else { 0 };
                    let replace = match best_by_query.get(&qt) {
                        None => true,
                        Some(prev) => {
                            (is_manual, is_hu, updated_at.as_str())
                                > (prev.0, prev.1, prev.2.as_str())
                        }
                    };
                    if replace {
                        best_by_query.insert(qt, (is_manual, is_hu, updated_at, tmdb_id, media_type));
                    }
                }
            }
        }
    }

    let mut out = Vec::with_capacity(candidates.len());
    for (raw_title, clean, year_hint, cache_key, norm) in candidates {
        let Some(refs) = index.lookup(norm) else {
            out.push((raw_title.clone(), false));
            continue;
        };
        let tmdb_row = best_by_query
            .get(cache_key)
            .or_else(|| best_by_query.get(clean));
        let is_match = if let Some((_, _, _, tmdb_id_opt, media_type_opt)) = tmdb_row {
            if media_type_opt.as_deref() == Some("none") || tmdb_id_opt.is_none() {
                false
            } else if let Some(cache_tmdb_id) = tmdb_id_opt {
                refs.iter().any(|r| r.tmdb_id == Some(*cache_tmdb_id))
            } else {
                false
            }
        } else {
            refs.iter().any(|r| match (*year_hint, r.year) {
                (Some(yh), Some(wy)) => (yh as i64 - wy).abs() <= 1,
                _ => true,
            })
        };
        out.push((raw_title.clone(), is_match));
    }
    out
}

pub async fn match_titles_for_state(
    state: &AppState,
    raw_titles: &[String],
) -> HashSet<String> {
    if raw_titles.is_empty() {
        return HashSet::new();
    }

    let idx_arc = {
        let idx = state.trakt.title_index.read().await;
        if idx.is_empty() {
            return HashSet::new();
        }
        std::sync::Arc::clone(&*idx)
    };

    // Use in-memory cached Trakt config (invalidated on settings change) to avoid a SQLite RO hop on every scroll batch.
    let (enabled, _) = crate::trakt::client::resolve_trakt_config(state).await;
    if !enabled {
        return HashSet::new();
    }

    let current_ver = state.trakt.watchlist_version.load(Ordering::SeqCst);
    let mut uncached: Vec<String> = Vec::new();
    let mut matched: HashSet<String> = HashSet::new();

    {
        let mc = state.trakt.match_cache.read().await;
        if mc.0 == current_ver {
            for t in raw_titles {
                match mc.1.get(t) {
                    Some(true) => {
                        matched.insert(t.clone());
                    }
                    Some(false) => {}
                    None => uncached.push(t.clone()),
                }
            }
        } else {
            uncached = raw_titles.to_vec();
        }
    }

    if uncached.is_empty() {
        return matched;
    }

    // Fast in-memory pre-filter against TitleIndex: titles not in the index never need a SQLite tmdb_cache query.
    let mut computed: Vec<(String, bool)> = Vec::with_capacity(uncached.len());
    let mut db_candidates: Vec<(String, String, Option<u32>, String, String)> = Vec::new();
    for t in uncached {
        let (clean, year_hint, cache_key) = crate::tmdb_cache_query_key(&t);
        let norm = normalise_for_match(&clean);
        if norm.is_empty() || idx_arc.lookup(&norm).is_none() {
            computed.push((t, false));
        } else {
            db_candidates.push((t, clean, year_hint, cache_key, norm));
        }
    }

    if !db_candidates.is_empty() {
        let idx_for_db = std::sync::Arc::clone(&idx_arc);
        let db_results: Vec<(String, bool)> = state
            .run_ro(move |conn| {
                Ok(evaluate_indexed_candidates_batch(conn, &idx_for_db, &db_candidates))
            })
            .await
            .unwrap_or_default();
        for (t, is_match) in db_results {
            if is_match {
                matched.insert(t.clone());
            }
            computed.push((t, is_match));
        }
    }

    {
        let mut mc = state.trakt.match_cache.write().await;
        if mc.0 != current_ver || mc.1.len() >= 32_768 {
            mc.0 = current_ver;
            mc.1.clear();
        }
        for (t, is_match) in computed {
            mc.1.insert(t, is_match);
        }
    }

    matched
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup_test_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::migrations::run_migrations(&conn, None).unwrap();
        conn
    }

    #[test]
    fn test_matcher_cleans_epg_titles_and_matches_variants() {
        let conn = setup_test_db();
        conn.execute(
            "INSERT INTO trakt_watchlist_cache (trakt_id, media_type, title, title_hu, aliases_json, year, tmdb_id, poster_path, listed_at, updated_at)
             VALUES (104439, 'show', 'Stranger Things', 'Stranger Things', '[\"Különös dolgok\"]', 2016, 66732, '/poster.jpg', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            [],
        ).unwrap();
        conn.execute(
            "INSERT INTO trakt_watchlist_cache (trakt_id, media_type, title, title_hu, aliases_json, year, tmdb_id, poster_path, listed_at, updated_at)
             VALUES (999, 'show', 'A mi kis falunk', 'A mi kis falunk', NULL, 2017, 70000, NULL, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            [],
        ).unwrap();

        let idx = TitleIndex::build_from_db(&conn).unwrap();
        assert!(check_title_against_index(&conn, &idx, "Stranger Things S03E04"));
        assert!(check_title_against_index(&conn, &idx, "Különös dolgok (16) (HD)"));
        assert!(check_title_against_index(&conn, &idx, "A mi kis falunk 6. évad 1. rész"));
        assert!(!check_title_against_index(&conn, &idx, "Híradó"));
    }

    #[test]
    fn test_matcher_respects_tmdb_cache_fix_and_none() {
        let conn = setup_test_db();
        conn.execute(
            "INSERT INTO trakt_watchlist_cache (trakt_id, media_type, title, title_hu, aliases_json, year, tmdb_id, poster_path, listed_at, updated_at)
             VALUES (100, 'movie', 'Dune', 'Dűne', NULL, 2021, 438631, NULL, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            [],
        ).unwrap();

        let idx = TitleIndex::build_from_db(&conn).unwrap();

        // Year hint mismatch (1984 vs 2021) without tmdb_cache should reject
        assert!(!check_title_against_index(&conn, &idx, "Dűne (1984)"));
        assert!(check_title_against_index(&conn, &idx, "Dűne (2021)"));

        // Expired automatic negative ('none', is_manual=0) is ignored -> falls back to title match
        conn.execute(
            "INSERT INTO tmdb_cache (query_title, lang, media_type, is_manual, updated_at) VALUES ('Dűne', 'hu-HU', 'none', 0, '2020-01-01 00:00:00')",
            [],
        ).unwrap();
        assert!(check_title_against_index(&conn, &idx, "Dűne"));

        // User cleared match via Fix ('none', is_manual=1) -> must NOT match regardless of age
        conn.execute(
            "INSERT OR REPLACE INTO tmdb_cache (query_title, lang, media_type, is_manual, updated_at) VALUES ('Dűne', 'hu-HU', 'none', 1, '2020-01-01 00:00:00')",
            [],
        ).unwrap();
        assert!(!check_title_against_index(&conn, &idx, "Dűne"));

        // User fixed match to a different tmdb_id -> must NOT match
        conn.execute(
            "INSERT OR REPLACE INTO tmdb_cache (query_title, lang, tmdb_id, media_type, is_manual, updated_at) VALUES ('Dűne', 'hu-HU', 841, 'movie', 1, '2026-01-01')",
            [],
        ).unwrap();
        assert!(!check_title_against_index(&conn, &idx, "Dűne"));

        // User fixed match to the matching tmdb_id -> strong match
        conn.execute(
            "INSERT OR REPLACE INTO tmdb_cache (query_title, lang, tmdb_id, media_type, is_manual, updated_at) VALUES ('Dűne', 'hu-HU', 438631, 'movie', 1, '2026-01-01')",
            [],
        ).unwrap();
        assert!(check_title_against_index(&conn, &idx, "Dűne"));

        // Manual en-US fix takes precedence over automatic hu-HU wrong match
        conn.execute("DELETE FROM tmdb_cache WHERE query_title = 'Dűne'", []).unwrap();
        conn.execute(
            "INSERT INTO tmdb_cache (query_title, lang, tmdb_id, media_type, is_manual, updated_at) VALUES
             ('Dűne', 'hu-HU', 841, 'movie', 0, '2026-11-25 10:00:00'),
             ('Dűne', 'en-US', 438631, 'movie', 1, '2026-11-25 09:00:00')",
            [],
        ).unwrap();
        assert!(check_title_against_index(&conn, &idx, "Dűne"));
    }

    #[test]
    fn test_evaluate_indexed_candidates_batch_parity_with_single() {
        let conn = setup_test_db();
        conn.execute(
            "INSERT INTO trakt_watchlist_cache (trakt_id, media_type, title, title_hu, aliases_json, year, tmdb_id, poster_path, listed_at, updated_at)
             VALUES
               (100, 'movie', 'Dune', 'Dűne', '[]', 2021, 438631, NULL, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'),
               (101, 'show', 'Dark', 'Sötétség', '[]', 2017, 70523, NULL, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO tmdb_cache (query_title, lang, tmdb_id, media_type, is_manual, updated_at) VALUES
               ('Dűne', 'hu-HU', 841, 'movie', 0, '2026-11-25 10:00:00'),
               ('Dűne', 'en-US', 438631, 'movie', 1, '2026-11-25 09:00:00'),
               ('Dűne (1984)', 'hu-HU', 841, 'movie', 0, '2026-11-25 10:00:00'),
               ('Sötétség', 'hu-HU', NULL, 'none', 1, '2020-01-01 00:00:00')",
            [],
        )
        .unwrap();

        let idx = TitleIndex::build_from_db(&conn).unwrap();
        let raw_titles = vec![
            "Dűne".to_string(),
            "Dűne (1984)".to_string(),
            "Dűne (2021)".to_string(),
            "Sötétség".to_string(),
            "Dark (2017)".to_string(),
            "Dark (1999)".to_string(),
        ];

        let candidates: Vec<(String, String, Option<u32>, String, String)> = raw_titles
            .iter()
            .map(|t| {
                let (clean, year_hint, cache_key) = crate::tmdb_cache_query_key(t);
                let norm = normalise_for_match(&clean);
                (t.clone(), clean, year_hint, cache_key, norm)
            })
            .collect();

        let batch_res = evaluate_indexed_candidates_batch(&conn, &idx, &candidates);
        assert_eq!(batch_res.len(), raw_titles.len());
        for (title, batch_hit) in batch_res {
            let single_hit = check_title_against_index(&conn, &idx, &title);
            assert_eq!(
                batch_hit, single_hit,
                "Batch/single parity mismatch for title: {}",
                title
            );
        }
    }
}
