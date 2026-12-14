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
pub(crate) struct TmdbSearchResponse {
    pub(crate) results: Option<Vec<TmdbRawItem>>,
}

#[derive(Deserialize, Debug)]
pub(crate) struct TmdbRawItem {
    pub(crate) id: i64,
    pub(crate) media_type: Option<String>,
    pub(crate) title: Option<String>,
    pub(crate) name: Option<String>,
    pub(crate) original_title: Option<String>,
    pub(crate) original_name: Option<String>,
    pub(crate) original_language: Option<String>,
    pub(crate) overview: Option<String>,
    pub(crate) poster_path: Option<String>,
    pub(crate) backdrop_path: Option<String>,
    pub(crate) vote_average: Option<f64>,
    pub(crate) release_date: Option<String>,
    pub(crate) first_air_date: Option<String>,
    #[serde(default)]
    pub(crate) translations: Option<TmdbTranslationsResponse>,
    #[serde(default)]
    pub(crate) images: Option<TmdbImagesResponse>,
}

#[derive(Deserialize, Debug)]
pub(crate) struct TmdbImagesResponse {
    pub(crate) posters: Option<Vec<TmdbImageItem>>,
}

#[derive(Deserialize, Debug)]
pub(crate) struct TmdbImageItem {
    pub(crate) file_path: String,
    pub(crate) iso_639_1: Option<String>,
    #[serde(default)]
    pub(crate) vote_average: Option<f64>,
    #[serde(default)]
    pub(crate) vote_count: Option<i64>,
}

#[derive(Deserialize, Debug)]
pub(crate) struct TmdbTranslationsResponse {
    pub(crate) translations: Option<Vec<TmdbTranslationItem>>,
}

#[derive(Deserialize, Debug)]
pub(crate) struct TmdbTranslationItem {
    pub(crate) iso_639_1: String,
    pub(crate) data: Option<TmdbTranslationData>,
}

#[derive(Deserialize, Debug)]
pub(crate) struct TmdbTranslationData {
    pub(crate) title: Option<String>,
    pub(crate) name: Option<String>,
    pub(crate) overview: Option<String>,
}

pub(crate) static RE_TITLE_YEAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*[\(\[\{]\s*(?:19|20)\d{2}\s*[\)\]\}]").unwrap());
pub(crate) static RE_TITLE_TAGS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*[\(\[\{]\s*(?:12|16|18|BA|KN|HD|UHD|FHD|4K|3D|élő|live|ism\.?|premier|új|uj|feliratos|szinkronizált|magyarul beszélő[^)\]\}]*)\s*[\)\]\}]").unwrap());
pub(crate) static RE_TITLE_HU_SEASON: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*[-–—:]?\s*(?:első|második|harmadik|negyedik|ötödik|hatodik|hetedik|nyolcadik|kilencedik|tizedik)\s+évad.*$").unwrap());
pub(crate) static RE_TITLE_EP1: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*[-–—:]\s*(?:s\d+(?:e\d+)?|\d+[\.:]?\s*(?:rész|évad|epizód)|season\s*\d+|episode\s*\d+|ep\.\s*\d+).*$").unwrap());
pub(crate) static RE_TITLE_EP2: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s+(?:s\d+e\d+|\d+[\.:]?\s*(?:rész|évad|epizód)|season\s*\d+|episode\s*\d+|ep\.\s*\d+).*$").unwrap());
pub(crate) static RE_TITLE_ROMAN_PART: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*(?:[-–—:]\s*)?\b(?:[IVXLCDM]+)\.?\s*(?:rész|évad|epizód).*$").unwrap());
pub(crate) static RE_TITLE_SLASH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*(?:[-–—:]\s*)?\b(?:[IVXLCDM]+|\d+)\.?\s*/\s*\d+[\.:]?(?:\s*(?:rész|évad|epizód))?.*$").unwrap());
pub(crate) static RE_TITLE_TAIL_PAREN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*[\(\[\{][^\(\)\[\]\{\}]*[\)\]\}]\s*$").unwrap());
pub(crate) static RE_YEAR_HINT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\(\[]\s*((?:19|20)\d{2})\s*[\)\]]").unwrap());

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

#[cfg(target_os = "android")]
const MAX_FAV_KEY_CACHE_ENTRIES: usize = 4_096;
#[cfg(not(target_os = "android"))]
const MAX_FAV_KEY_CACHE_ENTRIES: usize = 16_384;

static FAV_KEY_CACHE: LazyLock<RwLock<HashMap<String, String>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

/// Process-wide bounded cache for `title -> fav_key` so repeated `get_epg_window` /
/// `get_channel_programmes` scroll batches avoid re-running the regex `compute_fav_key` pipeline.
pub(crate) fn resolve_fav_key_cached(raw_title: &str) -> String {
    if let Ok(guard) = FAV_KEY_CACHE.read() {
        if let Some(cached) = guard.get(raw_title) {
            return cached.clone();
        }
    }
    let (_, fk, _) = compute_fav_key(raw_title);
    if let Ok(mut guard) = FAV_KEY_CACHE.write() {
        if guard.len() >= MAX_FAV_KEY_CACHE_ENTRIES {
            guard.clear();
        }
        guard.insert(raw_title.to_string(), fk.clone());
    }
    fk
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
pub(crate) fn pick_localized_poster(raw_item: &TmdbRawItem, target_lang: &str) -> Option<String> {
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

pub(crate) fn fold_diacritic(c: char) -> &'static str {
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

pub(crate) fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

pub(crate) fn days_in_month(y: i64, m: i64) -> i64 {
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
pub(crate) fn tmdb_title_score_norm(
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
pub(crate) fn best_tmdb_match(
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

pub(crate) fn is_tmdb_v4_key(key: &str) -> bool {
    key.starts_with("eyJ") || key.len() > 40
}

pub(crate) fn apply_tmdb_auth(req: reqwest::RequestBuilder, api_key: &str) -> reqwest::RequestBuilder {
    if is_tmdb_v4_key(api_key) {
        req.header("Authorization", format!("Bearer {}", api_key))
    } else {
        req.query(&[("api_key", api_key)])
    }
}

pub(crate) fn build_tmdb_search_req(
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
    pub(crate) fn into_user_message(self, context: &str) -> String {
        match self {
            TmdbError::Unauthorized => "ERR_TMDB_INVALID_KEY: Érvénytelen TMDB API kulcs / Invalid TMDB API key".to_string(),
            TmdbError::NotFound => format!("{}: nem található (404)", context),
            TmdbError::RateLimited => format!("{}: TMDB sebességkorlát (429), próbáld később", context),
            TmdbError::Transient(m) => format!("{}: {}", context, m),
        }
    }
}

pub(crate) const TMDB_MAX_RATE_LIMIT_RETRIES: u32 = 2;
pub(crate) const TMDB_MAX_SERVER_RETRIES: u32 = 1;
pub(crate) const TMDB_MAX_RETRY_AFTER_SECS: u64 = 10;
/// Automatic "no match" rows are searched again after this many days. Manual rows never expire.
pub(crate) const TMDB_NEGATIVE_TTL_DAYS: i64 = 7;

pub(crate) static RE_API_KEY_PARAM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)([?&]api_key=)[^&\s]+").unwrap());

pub(crate) fn redact_tmdb_error(raw: &str) -> String {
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
pub(crate) async fn tmdb_search_items(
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
pub(crate) fn store_manual_none(conn: &Connection, cache_key: &str, lang: &str) -> rusqlite::Result<usize> {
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
pub(crate) struct TmdbApiKeyStatus {
    pub(crate) configured: bool,
    pub(crate) masked: String,
}

pub(crate) fn mask_api_key(key: &str) -> String {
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
pub async fn get_tmdb_api_key_status(state: tauri::State<'_, AppState>) -> Result<TmdbApiKeyStatus, String> {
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
pub async fn get_tmdb_api_key(state: tauri::State<'_, AppState>) -> Result<Option<String>, String> {
    Ok(get_tmdb_api_key_from_state(state.inner()).await)
}

#[tauri::command]
pub async fn set_tmdb_api_key(state: tauri::State<'_, AppState>, api_key: String) -> Result<(), String> {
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
pub async fn clear_tmdb_cache(state: tauri::State<'_, AppState>) -> Result<(), String> {
    let conn = state.db.lock().await;
    clear_automatic_tmdb_cache(&conn).map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn test_tmdb_api_key(state: tauri::State<'_, AppState>, api_key: String) -> Result<bool, String> {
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
pub async fn get_tmdb_details(state: tauri::State<'_, AppState>, title: String, lang: Option<String>) -> Result<Option<TmdbDetails>, String> {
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
pub(crate) async fn fetch_tmdb_item_details(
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

pub(crate) fn write_tmdb_row(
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
pub(crate) async fn get_tmdb_by_id_inner(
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
pub async fn get_tmdb_details_for_lang(state: tauri::State<'_, AppState>, 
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
pub async fn search_tmdb(state: tauri::State<'_, AppState>, query: String, lang: Option<String>) -> Result<Vec<TmdbSearchResultItem>, String> {
    search_tmdb_inner(state.inner(), query, lang).await
}

#[tauri::command]
pub async fn set_tmdb_match(state: tauri::State<'_, AppState>, 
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
pub async fn clear_tmdb_match(state: tauri::State<'_, AppState>, app: tauri::AppHandle, query_title: String, lang: Option<String>) -> Result<(), String> {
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

