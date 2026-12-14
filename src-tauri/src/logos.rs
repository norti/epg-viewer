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
pub(crate) struct LogoSearchResult {
    pub(crate) url: String,
    pub(crate) thumb_url: String,
    pub(crate) source_name: String,
    pub(crate) format: String,
    pub(crate) title: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MatchedChannelItem {
    pub(crate) source_id: String,
    pub(crate) channel_id: String,
    pub(crate) channel_name: String,
    pub(crate) logo_url: String,
    pub(crate) cached_data: Option<String>,
    pub(crate) source_name: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChannelLogoStats {
    pub(crate) total_channels: usize,
    pub(crate) with_logo_count: usize,
    pub(crate) missing_logo_count: usize,
    pub(crate) uncached_logo_count: usize,
    pub(crate) retryable_uncached_count: usize,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UncachedLogoChannel {
    pub(crate) id: String,
    pub(crate) source_id: String,
    pub(crate) name: String,
    pub(crate) logo_url: String,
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
pub(crate) struct MissingChannelInfo {
    pub(crate) id: String,
    pub(crate) source_id: String,
    pub(crate) name: String,
    pub(crate) custom_name: Option<String>,
    pub(crate) country_code: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct IptvOrgLogoItem {
    pub(crate) channel: String,
    pub(crate) url: String,
    #[serde(default)]
    pub(crate) format: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct TvLogoTreeItem {
    pub(crate) path: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct TvLogoGitTreeResponse {
    pub(crate) tree: Option<Vec<TvLogoTreeItem>>,
    #[serde(default)]
    pub(crate) truncated: bool,
}

pub(crate) struct TvLogoEntry {
    pub(crate) path: String,
    pub(crate) country_dir: String,
    pub(crate) fname_lower: String,
    pub(crate) name_no_ext: String,
    pub(crate) base_name_lower: String,
    pub(crate) is_int: bool,
}

pub(crate) struct TvLogoIndex {
    pub(crate) entries: Vec<TvLogoEntry>,
    pub(crate) by_country_exact: HashMap<(String, String), usize>,
    pub(crate) by_global_base: HashMap<String, usize>,
    pub(crate) by_country: HashMap<String, Vec<usize>>,
}

impl TvLogoIndex {
    pub(crate) fn from_paths(paths: Vec<String>) -> Self {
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

    pub(crate) fn entry_url(&self, idx: usize) -> String {
        format!(
            "https://raw.githubusercontent.com/tv-logo/tv-logos/main/{}",
            self.entries[idx].path
        )
    }

    pub(crate) fn is_excluded(&self, idx: usize, excluded: &std::collections::HashSet<String>) -> bool {
        !excluded.is_empty() && excluded.contains(&self.entry_url(idx))
    }

    pub(crate) fn make_result(&self, idx: usize, source_name: &str) -> LogoSearchResult {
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

    pub(crate) fn match_exact_in_country(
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

    pub(crate) fn match_exact_int(
        &self,
        slug: &str,
        excluded: &std::collections::HashSet<String>,
    ) -> Option<LogoSearchResult> {
        self.match_exact_in_country("international", "int", slug, "tv-logo (int)", excluded)
    }

    pub(crate) fn match_fuzzy_in_country(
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

    pub(crate) fn match_global_exact(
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

    pub(crate) fn match_global_fuzzy(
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
    pub(crate) fn match_logo(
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
    pub(crate) fn search_logos_tiered(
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

pub(crate) struct IptvOrgEntry {
    pub(crate) channel: String,
    pub(crate) url: String,
    pub(crate) fmt: &'static str,
    pub(crate) base: String,
    pub(crate) base_alnum: String,
    pub(crate) global_base: String,
    pub(crate) global_alnum: String,
    pub(crate) country: Option<String>,
}

pub(crate) struct IptvOrgLogoIndex {
    pub(crate) entries: Vec<IptvOrgEntry>,
    pub(crate) by_country_exact: HashMap<(String, String), usize>,
    pub(crate) by_country_alnum: HashMap<(String, String), usize>,
    pub(crate) by_global_exact: HashMap<String, usize>,
    pub(crate) by_global_alnum: HashMap<String, usize>,
    pub(crate) by_country: HashMap<String, Vec<usize>>,
}

impl IptvOrgLogoIndex {
    pub(crate) fn from_items(items: Vec<IptvOrgLogoItem>) -> Self {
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

    pub(crate) fn make_result(&self, idx: usize, source_name: &str) -> LogoSearchResult {
        let e = &self.entries[idx];
        LogoSearchResult {
            url: e.url.clone(),
            thumb_url: e.url.clone(),
            source_name: source_name.to_string(),
            format: e.fmt.to_string(),
            title: e.channel.clone(),
        }
    }

    pub(crate) fn is_excluded(&self, idx: usize, excluded: &std::collections::HashSet<String>) -> bool {
        !excluded.is_empty() && excluded.contains(&self.entries[idx].url)
    }

    pub(crate) fn match_country_exact(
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

    pub(crate) fn match_country_fuzzy(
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

    pub(crate) fn match_global_exact(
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

    pub(crate) fn match_global_fuzzy(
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
    pub(crate) fn match_country(&self, slug: &str, country_code: &str) -> Option<LogoSearchResult> {
        let empty = std::collections::HashSet::new();
        self.match_country_exact(slug, country_code, "iptv-org", &empty)
            .or_else(|| self.match_country_fuzzy(slug, country_code, "iptv-org (fuzzy)", &empty))
    }

    #[cfg(test)]
    pub(crate) fn match_any(&self, slug: &str) -> Option<LogoSearchResult> {
        let empty = std::collections::HashSet::new();
        self.match_global_exact(slug, &empty)
            .or_else(|| self.match_global_fuzzy(slug, &empty))
    }

    /// Searches `iptv-org` and partitions results into strict priority buckets:
    /// `(local, international, secondary_locales, global)`.
    pub(crate) fn search_tiered(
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

pub(crate) const LOGO_INDEX_MEM_TTL: std::time::Duration = std::time::Duration::from_secs(7 * 86_400);
pub(crate) const WIKIMEDIA_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(6 * 3600);
pub(crate) const WIKIMEDIA_CACHE_MAX_ENTRIES: usize = 256;

pub(crate) type WikimediaCacheMap = HashMap<String, (std::time::Instant, Vec<LogoSearchResult>)>;

pub(crate) static TV_LOGO_INDEX_CACHE: RwLock<Option<(std::time::Instant, TvLogoIndex)>> = RwLock::new(None);
pub(crate) static IPTV_LOGOS_INDEX_CACHE: RwLock<Option<(std::time::Instant, IptvOrgLogoIndex)>> = RwLock::new(None);
pub(crate) static TV_LOGO_FETCH_LOCK: LazyLock<tokio::sync::Mutex<()>> = LazyLock::new(|| tokio::sync::Mutex::new(()));
pub(crate) static IPTV_ORG_FETCH_LOCK: LazyLock<tokio::sync::Mutex<()>> = LazyLock::new(|| tokio::sync::Mutex::new(()));
pub(crate) static WIKIMEDIA_SEARCH_CACHE: LazyLock<RwLock<WikimediaCacheMap>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

#[derive(Debug, Deserialize)]
pub(crate) struct MwQueryResponse {
    pub(crate) query: Option<MwQuery>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct MwQuery {
    pub(crate) pages: Option<HashMap<String, MwPage>>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct MwPage {
    pub(crate) title: String,
    #[serde(default)]
    pub(crate) index: Option<i64>,
    pub(crate) imageinfo: Option<Vec<MwImageInfo>>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct MwImageInfo {
    pub(crate) url: Option<String>,
    pub(crate) thumburl: Option<String>,
    pub(crate) mime: Option<String>,
}

pub(crate) static RE_CHANNEL_AT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"@[A-Za-z0-9]+").unwrap());
pub(crate) static RE_CHANNEL_PREFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(HU|HUN|RO|DE|AT|SK|CZ|UK|US|PT|PL):\s*").unwrap());
pub(crate) static RE_CHANNEL_LANG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*[\(\[]\s*(HU|HUN|RO|DE|AT|SK|CZ|UK|US|PT|PL|ENG|HUN/ENG)\s*[\)\]]").unwrap());
pub(crate) static RE_CHANNEL_PROVIDER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*[\(\[]\s*(Telekom|Vodafone|Digi|Yettel|Direct\s*One|UPC|backup|test|\d+)\s*[\)\]]").unwrap());
pub(crate) static RE_CHANNEL_QUALITY_BRACKET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*[\(\[]\s*(HD|FHD|4K|UHD|SD|HEVC|H\.?265|1080[pi]|720[pi]|50fps|60fps|100fps)\s*[\)\]]").unwrap());
pub(crate) static RE_CHANNEL_QUALITY_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(HD|FHD|4K|UHD|SD|HEVC|H\.?265|1080[pi]|720[pi]|50fps|60fps|100fps)\b").unwrap());
pub(crate) static RE_CHANNEL_REGION_BRACKET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*[\(\[]\s*(pacific|east|west)\s*[\)\]]").unwrap());
pub(crate) static RE_CHANNEL_REGION_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(pacific|east|west)\b").unwrap());
pub(crate) static RE_CHANNEL_DOMAINS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.(hu|pt|us|uk|de|at|ro|sk|cz|pl|fr|it|es|nl|com|net|org|tv|ca|ch|se|no|dk|fi|eu|int)\b").unwrap());
pub(crate) static RE_SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

pub(crate) fn clean_channel_name(raw_name: &str) -> String {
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

pub(crate) fn slugify_channel_name(clean_name: &str) -> String {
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

pub(crate) fn map_country_code(country_code: &str) -> (Option<&'static str>, String) {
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
pub(crate) fn secondary_country_fallbacks(country_code: &str) -> &'static [(&'static str, &'static str)] {
    if country_code.trim().eq_ignore_ascii_case("EN") {
        &[("united-kingdom", "uk"), ("united-states", "us")]
    } else {
        &[]
    }
}

/// Returns a clean, human-readable English country keyword for Wikimedia Commons search queries
/// (spaces instead of hyphens, actual Nordic country names instead of `"nordic"`, and `None`
/// for `EN`/`INT` so `"international"` is not unnecessarily appended to the query).
pub(crate) fn wikimedia_country_keyword(country_code: &str) -> Option<&'static str> {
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

pub(crate) fn has_word_boundary_match(haystack: &str, needle: &str) -> bool {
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
pub(crate) fn wikimedia_title_matches(title: &str, clean: &str, slug: &str) -> bool {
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

pub(crate) async fn fetch_tv_logo_full_tree(state: &AppState) -> Result<Vec<String>, String> {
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
pub(crate) fn match_tv_logo_from_tree(
    paths: &[String],
    country_dir: Option<&str>,
    country_code: &str,
    slug: &str,
) -> Option<LogoSearchResult> {
    TvLogoIndex::from_paths(paths.to_vec()).match_logo(country_dir, country_code, slug)
}


pub(crate) async fn fetch_iptv_org_logos(state: &AppState) -> Result<Vec<IptvOrgLogoItem>, String> {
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
pub(crate) fn match_iptv_org_logos(
    logos: &[IptvOrgLogoItem],
    slug: &str,
    country_code: &str,
) -> Option<LogoSearchResult> {
    IptvOrgLogoIndex::from_items(logos.to_vec()).match_country(slug, country_code)
}

#[cfg(test)]
pub(crate) fn match_iptv_org_logos_any(
    logos: &[IptvOrgLogoItem],
    slug: &str,
) -> Option<LogoSearchResult> {
    IptvOrgLogoIndex::from_items(logos.to_vec()).match_any(slug)
}

pub(crate) async fn search_wikimedia_commons(state: &AppState, clean_name: &str, country_name: &str) -> Vec<LogoSearchResult> {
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
pub async fn clean_and_slugify_channel(name: String) -> Result<(String, String), String> {
    let clean = clean_channel_name(&name);
    let slug = slugify_channel_name(&clean);
    Ok((clean, slug))
}

pub(crate) async fn get_missing_logo_channels_inner(state: &AppState, source_id: Option<String>) -> Result<Vec<MissingChannelInfo>, String> {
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

pub(crate) async fn ensure_tv_logo_tree_loaded(state: &AppState) -> Result<(), String> {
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

pub(crate) async fn ensure_iptv_logos_loaded(state: &AppState) -> Result<(), String> {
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
pub async fn preload_logo_sources(state: tauri::State<'_, AppState>) -> Result<(), String> {
    let _ = tokio::join!(
        ensure_tv_logo_tree_loaded(state.inner()),
        ensure_iptv_logos_loaded(state.inner()),
    );
    Ok(())
}

/// Builds deduplicated `(clean_name, slug)` search candidates: original XMLTV channel name first,
/// followed by user-customized `custom_name` as a fallback when it cleans to a distinct query.
pub(crate) fn build_channel_name_candidates(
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
pub(crate) fn match_github_indexes_for_slug(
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

pub(crate) async fn find_channel_logo_github_inner(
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
pub(crate) struct BatchLogoMatchInput {
    pub(crate) source_id: String,
    pub(crate) channel_id: String,
    pub(crate) channel_name: String,
    pub(crate) custom_name: Option<String>,
    pub(crate) country_code: String,
    #[serde(default)]
    pub(crate) excluded_urls: Vec<String>,
}

#[tauri::command]
pub async fn find_channel_logos_github_batch(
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

pub(crate) async fn find_channel_logo_wikimedia_inner(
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
pub async fn cache_logo(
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
pub async fn get_missing_logo_channels(state: tauri::State<'_, AppState>, source_id: Option<String>) -> Result<Vec<MissingChannelInfo>, String> {
    get_missing_logo_channels_inner(state.inner(), source_id).await
}

#[tauri::command]
pub async fn find_channel_logo_github(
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
pub async fn find_channel_logo_wikimedia(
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
pub async fn get_channel_logo_stats(state: tauri::State<'_, AppState>, source_id: Option<String>) -> Result<ChannelLogoStats, String> {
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
pub async fn get_uncached_logo_channels(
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
pub async fn get_restored_uncached_logo_urls(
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
pub async fn clear_channel_logo_urls(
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
pub async fn get_failed_logo_channels(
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
pub async fn clear_specific_channel_logo_urls(
    state: tauri::State<'_, AppState>,
    urls: Vec<String>,
    source_id: Option<String>,
) -> Result<usize, String> {
    let mut conn = state.db.lock().await;
    clear_specific_channel_logo_urls_in_conn(&mut conn, &urls, source_id.as_deref())
}

pub(crate) fn sort_bucket_by_jaro_winkler(bucket: &mut Vec<LogoSearchResult>, slug: &str) {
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
pub(crate) fn assemble_manual_logo_search_results(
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
pub async fn search_channel_logos(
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

