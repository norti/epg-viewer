use rusqlite::params;
use serde::{Deserialize, Serialize};
#[cfg(any(target_os = "android", target_os = "ios", test))]
use sha2::{Digest, Sha256};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
#[cfg(any(target_os = "android", target_os = "ios"))]
use tauri::Manager;
use tauri::{AppHandle, Emitter};
#[cfg(any(target_os = "android", target_os = "ios"))]
use tauri_plugin_epg_android_bridge::{models::InstallApkRequest, EpgAndroidBridgeExt};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use tauri_plugin_updater::{Update, UpdaterExt};
use tokio::sync::Mutex;

use crate::AppState;

pub const CHANGELOG_URL: &str = "https://epg.norti.workers.dev/changelog.json";
#[cfg(any(target_os = "android", target_os = "ios", test))]
pub const UPDATE_RELEASES_BASE_URL: &str = "https://epg.norti.workers.dev/releases";
#[cfg(any(target_os = "android", target_os = "ios"))]
pub const ANDROID_PERMISSION_REQUIRED_CODE: &str = "ANDROID_INSTALL_PERMISSION_REQUIRED";
pub const REPO_URL: &str = "https://github.com/norti/epg-viewer";
pub const APP_AUTHOR: &str = "norti";
pub const EMBEDDED_CHANGELOG_JSON: &str = include_str!("../../CHANGELOG.json");
pub const STARTUP_CHECK_INTERVAL_SECS: i64 = 86_400;
pub const SETTING_LAST_CHECKED_AT: &str = "update_last_checked_at";

#[cfg(any(target_os = "android", target_os = "ios", test))]
pub const ANDROID_APK_MINISIGN_PUBKEY_B64: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IEMwOERGMjkwMTI3MzIxOUIKUldTYklYTVNrUEtOd01XZUdjaGpueENpYWdZREl5a1M5MFpPKzhaWGlWV2o2aDNOR1kyL285R1oK";

#[cfg(any(target_os = "android", target_os = "ios"))]
#[derive(Debug, Clone)]
pub struct PendingAndroidUpdate {
    pub version: String,
    pub apk_file: String,
    pub download_url: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub signature: Option<String>,
    pub downloaded_apk_path: Option<std::path::PathBuf>,
}

#[derive(Default)]
pub struct UpdaterState {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    pub pending_update: Mutex<Option<Update>>,
    #[cfg(any(target_os = "android", target_os = "ios"))]
    pub pending_android_update: Mutex<Option<PendingAndroidUpdate>>,
    pub check_lock: Mutex<()>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct ChangelogLangMap {
    #[serde(default)]
    pub hu: Vec<String>,
    #[serde(default)]
    pub en: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChangelogAndroidAsset {
    pub apk_file: String,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub signature: Option<String>,
    #[serde(default)]
    pub download_url: Option<String>,
    #[serde(default)]
    pub arm64: Option<Box<ChangelogAndroidAsset>>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ChangelogReleaseEntry {
    pub version: String,
    #[serde(default)]
    pub pub_date: String,
    #[serde(default)]
    pub installer_file: String,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub changelog: ChangelogLangMap,
    #[serde(default)]
    pub android: Option<ChangelogAndroidAsset>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct ChangelogDocument {
    #[serde(default)]
    pub latest_version: String,
    #[serde(default)]
    pub releases: Vec<ChangelogReleaseEntry>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LocalizedReleaseInfo {
    pub version: String,
    pub pub_date: String,
    pub size_bytes: u64,
    pub items: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AppAboutInfo {
    pub version: String,
    pub author: String,
    pub repo_url: String,
    pub latest_release: Option<LocalizedReleaseInfo>,
    pub all_releases: Vec<LocalizedReleaseInfo>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckResult {
    pub checked: bool,
    pub update_available: bool,
    pub current_version: String,
    pub latest_version: Option<String>,
    pub pub_date: Option<String>,
    pub size_bytes: Option<u64>,
    pub releases: Vec<LocalizedReleaseInfo>,
    pub latest_release: Option<LocalizedReleaseInfo>,
    pub all_releases: Vec<LocalizedReleaseInfo>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct UpdateDownloadProgress {
    pub downloaded: u64,
    pub total: Option<u64>,
}

pub fn normalize_lang_code(lang: &str) -> &'static str {
    let lower = lang.trim().to_ascii_lowercase();
    if lower == "english" || lower == "en" || lower.starts_with("en-") || lower.starts_with("en_") {
        "en"
    } else {
        "hu"
    }
}

pub fn parse_semver(raw: &str) -> Option<semver::Version> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    semver::Version::parse(trimmed).ok()
}

#[cfg(test)]
pub fn is_newer_semver(current: &str, candidate: &str) -> bool {
    match (parse_semver(current), parse_semver(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

#[cfg(any(target_os = "android", target_os = "ios", test))]
pub fn is_valid_sha256_hex(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
pub fn sha256_hex_of_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

#[cfg(any(target_os = "android", target_os = "ios", test))]
pub fn verify_sha256_digest(expected_hex: &str, actual_hex: &str) -> Result<(), String> {
    if !is_valid_sha256_hex(expected_hex) {
        return Err("Érvénytelen SHA-256 ellenőrzőösszeg a kiadási jegyzékben.".to_string());
    }
    if !is_valid_sha256_hex(actual_hex) {
        return Err("Érvénytelen számított SHA-256 ellenőrzőösszeg.".to_string());
    }
    if expected_hex.trim().eq_ignore_ascii_case(actual_hex.trim()) {
        Ok(())
    } else {
        Err("A letöltött APK SHA-256 ellenőrzése sikertelen (sérült vagy eltérő fájl).".to_string())
    }
}

#[cfg(any(target_os = "android", target_os = "ios", test))]
pub fn is_safe_apk_filename(name: &str) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || !trimmed.ends_with(".apk")
    {
        return false;
    }
    trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

#[cfg(any(target_os = "android", target_os = "ios", test))]
pub fn is_allowed_android_apk_url(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url.trim()) else {
        return false;
    };
    if parsed.scheme() != "https" {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    host.eq_ignore_ascii_case("epg.norti.workers.dev")
        || host.eq_ignore_ascii_case("github.com")
        || host.eq_ignore_ascii_case("objects.githubusercontent.com")
}

#[cfg(any(target_os = "android", target_os = "ios", test))]
pub fn android_apk_redirect_policy() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 10 {
            return attempt.error("Túl sok átirányítás az APK letöltés során.");
        }
        if !is_allowed_android_apk_url(attempt.url().as_str()) {
            return attempt.error("Átirányítás nem engedélyezett APK hostra vagy protokollra.");
        }
        attempt.follow()
    })
}

#[cfg(any(target_os = "android", target_os = "ios", test))]
pub fn build_android_apk_http_client() -> Result<reqwest::Client, String> {
    crate::new_http_client_builder()
        .timeout(Duration::from_secs(300))
        .redirect(android_apk_redirect_policy())
        .build()
        .map_err(|e| format!("APK HTTP kliens létrehozási hiba: {e}"))
}

#[cfg(any(target_os = "android", target_os = "ios", test))]
pub fn verify_apk_minisign_signature(
    apk_bytes: &[u8],
    signature_raw: &str,
    pubkey_b64: &str,
) -> Result<(), String> {
    use base64::Engine;
    let pk_raw_bytes = base64::engine::general_purpose::STANDARD
        .decode(pubkey_b64.trim())
        .map_err(|e| format!("Érvénytelen minisign publikus kulcs (Base64): {e}"))?;
    let pk_text = String::from_utf8(pk_raw_bytes)
        .map_err(|e| format!("Érvénytelen minisign publikus kulcs (UTF-8): {e}"))?;
    let pk = minisign_verify::PublicKey::decode(&pk_text)
        .map_err(|e| format!("Érvénytelen minisign publikus kulcs: {e}"))?;

    let sig_trimmed = signature_raw.trim();
    let sig_text = if sig_trimmed.starts_with("untrusted comment:") {
        sig_trimmed.to_string()
    } else {
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(sig_trimmed)
            .map_err(|e| format!("Érvénytelen APK minisign aláírás (Base64): {e}"))?;
        String::from_utf8(decoded)
            .map_err(|e| format!("Érvénytelen APK minisign aláírás (UTF-8): {e}"))?
    };

    let sig = minisign_verify::Signature::decode(&sig_text)
        .map_err(|e| format!("Érvénytelen APK minisign aláírás: {e}"))?;
    pk.verify(apk_bytes, &sig, false)
        .map_err(|_| "Az APK digitális aláírásának ellenőrzése sikertelen.".to_string())
}

#[cfg(any(target_os = "android", target_os = "ios", test))]
pub fn resolve_android_apk_url(asset: &ChangelogAndroidAsset) -> Result<String, String> {
    if let Some(ref custom_url) = asset.download_url {
        let trimmed = custom_url.trim();
        if !trimmed.is_empty() {
            if !is_allowed_android_apk_url(trimmed) {
                return Err("Csak engedélyezett HTTPS APK letöltési URL engedélyezett.".to_string());
            }
            return Ok(trimmed.to_string());
        }
    }
    let file_name = asset.apk_file.trim();
    if !is_safe_apk_filename(file_name) {
        return Err("Érvénytelen Android APK fájlnév a kiadási jegyzékben.".to_string());
    }
    Ok(format!("{}/{}", UPDATE_RELEASES_BASE_URL, file_name))
}

#[cfg(any(target_os = "android", target_os = "ios", test))]
pub fn select_android_asset_for_arch<'a>(
    asset: &'a ChangelogAndroidAsset,
    target_arch: &str,
) -> Option<&'a ChangelogAndroidAsset> {
    if target_arch == "aarch64" {
        if let Some(arm64) = asset.arm64.as_deref() {
            if is_safe_apk_filename(&arm64.apk_file) && is_valid_sha256_hex(&arm64.sha256) {
                return Some(arm64);
            }
        }
    }
    if is_safe_apk_filename(&asset.apk_file) && is_valid_sha256_hex(&asset.sha256) {
        return Some(asset);
    }
    None
}

#[cfg(any(target_os = "android", target_os = "ios", test))]
pub fn find_newer_android_release_for_arch<'a>(
    doc: &'a ChangelogDocument,
    current_version: &str,
    target_arch: &str,
) -> Option<(&'a ChangelogReleaseEntry, &'a ChangelogAndroidAsset)> {
    let cur = parse_semver(current_version)?;
    doc.releases
        .iter()
        .filter_map(|entry| {
            let ver = parse_semver(&entry.version)?;
            if ver <= cur {
                return None;
            }
            let asset = entry.android.as_ref()?;
            let selected = select_android_asset_for_arch(asset, target_arch)?;
            Some((ver, entry, selected))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, entry, asset)| (entry, asset))
}

#[cfg(any(target_os = "android", target_os = "ios", test))]
pub fn find_newer_android_release<'a>(
    doc: &'a ChangelogDocument,
    current_version: &str,
) -> Option<(&'a ChangelogReleaseEntry, &'a ChangelogAndroidAsset)> {
    find_newer_android_release_for_arch(doc, current_version, std::env::consts::ARCH)
}

pub fn parse_changelog_doc(json_str: &str) -> Result<ChangelogDocument, String> {
    serde_json::from_str::<ChangelogDocument>(json_str)
        .map_err(|e| format!("Changelog JSON feldolgozási hiba: {}", e))
}

pub fn pick_localized_items(entry: &ChangelogReleaseEntry, lang: &str) -> Vec<String> {
    let code = normalize_lang_code(lang);
    let primary = if code == "en" {
        &entry.changelog.en
    } else {
        &entry.changelog.hu
    };
    if !primary.is_empty() {
        return primary.clone();
    }
    let fallback = if code == "en" {
        &entry.changelog.hu
    } else {
        &entry.changelog.en
    };
    fallback.clone()
}

pub fn to_localized_release(entry: &ChangelogReleaseEntry, lang: &str) -> LocalizedReleaseInfo {
    LocalizedReleaseInfo {
        version: entry.version.trim_start_matches(['v', 'V']).to_string(),
        pub_date: entry.pub_date.clone(),
        size_bytes: entry.size_bytes,
        items: pick_localized_items(entry, lang),
    }
}

pub fn latest_release_from_doc(doc: &ChangelogDocument, lang: &str) -> Option<LocalizedReleaseInfo> {
    if !doc.latest_version.trim().is_empty() {
        if let Some(target) = parse_semver(&doc.latest_version) {
            if let Some(found) = doc
                .releases
                .iter()
                .find(|r| parse_semver(&r.version).as_ref() == Some(&target))
            {
                return Some(to_localized_release(found, lang));
            }
        }
    }

    doc.releases
        .iter()
        .max_by(|a, b| parse_semver(&a.version).cmp(&parse_semver(&b.version)))
        .map(|r| to_localized_release(r, lang))
}

pub fn all_releases_from_doc(doc: &ChangelogDocument, lang: &str) -> Vec<LocalizedReleaseInfo> {
    let mut seen = std::collections::HashSet::new();
    let mut entries: Vec<(Option<semver::Version>, usize, LocalizedReleaseInfo)> = doc
        .releases
        .iter()
        .enumerate()
        .filter_map(|(idx, entry)| {
            let localized = to_localized_release(entry, lang);
            let key = localized.version.trim().to_ascii_lowercase();
            if key.is_empty() || !seen.insert(key) {
                return None;
            }
            Some((parse_semver(&localized.version), idx, localized))
        })
        .collect();

    entries.sort_by(|a, b| match (&b.0, &a.0) {
        (Some(bv), Some(av)) => bv.cmp(av).then_with(|| a.1.cmp(&b.1)),
        (Some(_), None) => std::cmp::Ordering::Greater,
        (None, Some(_)) => std::cmp::Ordering::Less,
        (None, None) => a.1.cmp(&b.1),
    });

    entries.into_iter().map(|(_, _, info)| info).collect()
}

pub fn collect_releases_between(
    doc: &ChangelogDocument,
    current_ver: &str,
    target_ver: &str,
    lang: &str,
) -> Vec<LocalizedReleaseInfo> {
    let Some(cur) = parse_semver(current_ver) else {
        return Vec::new();
    };
    let Some(target) = parse_semver(target_ver) else {
        return Vec::new();
    };

    let mut matched: Vec<(semver::Version, LocalizedReleaseInfo)> = doc
        .releases
        .iter()
        .filter_map(|entry| {
            let ver = parse_semver(&entry.version)?;
            if ver > cur && ver <= target {
                Some((ver, to_localized_release(entry, lang)))
            } else {
                None
            }
        })
        .collect();

    matched.sort_by(|a, b| b.0.cmp(&a.0));
    matched.into_iter().map(|(_, info)| info).collect()
}

pub fn should_run_startup_check(
    last_checked_epoch: Option<i64>,
    now_epoch: i64,
    interval_secs: i64,
) -> bool {
    match last_checked_epoch {
        None => true,
        Some(last) => {
            if last > now_epoch + 3600 {
                true
            } else {
                now_epoch.saturating_sub(last) >= interval_secs
            }
        }
    }
}

fn now_epoch_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn embedded_latest_release(lang: &str) -> Option<LocalizedReleaseInfo> {
    parse_changelog_doc(EMBEDDED_CHANGELOG_JSON)
        .ok()
        .and_then(|doc| latest_release_from_doc(&doc, lang))
}

fn embedded_all_releases(lang: &str) -> Vec<LocalizedReleaseInfo> {
    parse_changelog_doc(EMBEDDED_CHANGELOG_JSON)
        .ok()
        .map(|doc| all_releases_from_doc(&doc, lang))
        .unwrap_or_default()
}

async fn fetch_remote_changelog_result(client: &reqwest::Client) -> Result<ChangelogDocument, String> {
    let resp = client
        .get(CHANGELOG_URL)
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .map_err(|e| format!("Hálózati hiba a frissítési jegyzék lekérésekor: {}", e))?;
    if !resp.status().is_success() {
        return Err(format!(
            "A frissítési szerver HTTP {} hibát adott.",
            resp.status().as_u16()
        ));
    }
    let text = resp
        .text()
        .await
        .map_err(|e| format!("Nem sikerült kiolvasni a frissítési jegyzéket: {}", e))?;
    parse_changelog_doc(&text)
}

#[cfg_attr(target_os = "android", allow(dead_code))]
async fn fetch_remote_changelog(client: &reqwest::Client) -> Option<ChangelogDocument> {
    fetch_remote_changelog_result(client).await.ok()
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn fallback_items_from_notes(notes: Option<&str>) -> Vec<String> {
    notes
        .unwrap_or_default()
        .lines()
        .map(|l| l.trim().trim_start_matches(['-', '*', '•']).trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

#[tauri::command]
pub async fn get_app_about_info(lang: Option<String>) -> Result<AppAboutInfo, String> {
    let lang_str = lang.unwrap_or_else(|| "english".to_string());
    let all_releases = embedded_all_releases(&lang_str);
    let latest_release = embedded_latest_release(&lang_str).or_else(|| all_releases.first().cloned());
    Ok(AppAboutInfo {
        version: env!("CARGO_PKG_VERSION").to_string(),
        author: APP_AUTHOR.to_string(),
        repo_url: REPO_URL.to_string(),
        latest_release,
        all_releases,
    })
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
#[tauri::command]
pub async fn check_for_updates(
    state: tauri::State<'_, AppState>,
    app: AppHandle,
    force: Option<bool>,
    lang: Option<String>,
) -> Result<UpdateCheckResult, String> {
    let _guard = state.updater.check_lock.lock().await;
    let force_check = force.unwrap_or(true);
    let lang_str = lang.unwrap_or_else(|| "english".to_string());
    let current_version = env!("CARGO_PKG_VERSION").to_string();
    let now = now_epoch_secs();

    if !force_check {
        let last_checked: Option<i64> = {
            let conn = state.db.lock().await;
            conn.query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![SETTING_LAST_CHECKED_AT],
                |r| r.get::<_, String>(0),
            )
            .ok()
            .and_then(|s| s.trim().parse::<i64>().ok())
        };

        if !should_run_startup_check(last_checked, now, STARTUP_CHECK_INTERVAL_SECS) {
            return Ok(UpdateCheckResult {
                checked: false,
                update_available: false,
                current_version,
                latest_version: None,
                pub_date: None,
                size_bytes: None,
                releases: Vec::new(),
                latest_release: embedded_latest_release(&lang_str),
                all_releases: embedded_all_releases(&lang_str),
            });
        }
    }

    let updater = app
        .updater()
        .map_err(|e| format!("Frissítő inicializálási hiba: {}", e))?;

    let update_opt = updater
        .check()
        .await
        .map_err(|e| format!("Frissítés-ellenőrzési hiba: {}", e))?;

    let remote_doc = fetch_remote_changelog(&state.http).await;

    {
        let conn = state.db.lock().await;
        let _ = conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![SETTING_LAST_CHECKED_AT, now.to_string()],
        );
    }

    if let Some(update) = update_opt {
        let latest_ver = update.version.trim_start_matches(['v', 'V']).to_string();
        let raw_pub_date = update
            .raw_json
            .get("pub_date")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());

        let mut releases = remote_doc
            .as_ref()
            .map(|doc| collect_releases_between(doc, &current_version, &latest_ver, &lang_str))
            .unwrap_or_default();

        let size_bytes = remote_doc
            .as_ref()
            .and_then(|doc| {
                let target = parse_semver(&latest_ver)?;
                doc.releases
                    .iter()
                    .find(|r| parse_semver(&r.version).as_ref() == Some(&target))
                    .map(|r| r.size_bytes)
            })
            .filter(|&s| s > 0);

        let pub_date = releases
            .first()
            .map(|r| r.pub_date.clone())
            .filter(|s| !s.is_empty())
            .or(raw_pub_date);

        if releases.is_empty() {
            let items = fallback_items_from_notes(update.body.as_deref());
            releases.push(LocalizedReleaseInfo {
                version: latest_ver.clone(),
                pub_date: pub_date.clone().unwrap_or_default(),
                size_bytes: size_bytes.unwrap_or(0),
                items,
            });
        }

        let latest_release = releases.first().cloned();

        {
            let mut pending = state.updater.pending_update.lock().await;
            *pending = Some(update);
        }

        let all_releases = remote_doc
            .as_ref()
            .map(|doc| all_releases_from_doc(doc, &lang_str))
            .filter(|list| !list.is_empty())
            .unwrap_or_else(|| embedded_all_releases(&lang_str));

        Ok(UpdateCheckResult {
            checked: true,
            update_available: true,
            current_version,
            latest_version: Some(latest_ver),
            pub_date,
            size_bytes,
            releases,
            latest_release,
            all_releases,
        })
    } else {
        {
            let mut pending = state.updater.pending_update.lock().await;
            *pending = None;
        }

        let latest_release = remote_doc
            .as_ref()
            .and_then(|doc| latest_release_from_doc(doc, &lang_str))
            .or_else(|| embedded_latest_release(&lang_str));
        let all_releases = remote_doc
            .as_ref()
            .map(|doc| all_releases_from_doc(doc, &lang_str))
            .filter(|list| !list.is_empty())
            .unwrap_or_else(|| embedded_all_releases(&lang_str));

        Ok(UpdateCheckResult {
            checked: true,
            update_available: false,
            current_version: current_version.clone(),
            latest_version: Some(current_version),
            pub_date: latest_release.as_ref().map(|r| r.pub_date.clone()),
            size_bytes: None,
            releases: Vec::new(),
            latest_release,
            all_releases,
        })
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
#[tauri::command]
pub async fn install_available_update(
    state: tauri::State<'_, AppState>,
    app: AppHandle,
) -> Result<(), String> {
    let update = {
        let mut pending = state.updater.pending_update.lock().await;
        pending.take()
    };

    let update = match update {
        Some(u) => u,
        None => {
            let updater = app
                .updater()
                .map_err(|e| format!("Frissítő inicializálási hiba: {}", e))?;
            updater
                .check()
                .await
                .map_err(|e| format!("Frissítés-ellenőrzési hiba: {}", e))?
                .ok_or_else(|| "Nincs elérhető frissítés.".to_string())?
        }
    };

    let downloaded = Arc::new(AtomicU64::new(0));
    let downloaded_cb = Arc::clone(&downloaded);
    let app_progress = app.clone();
    let app_finish = app.clone();

    let res = update
        .clone()
        .download_and_install(
            move |chunk_len, content_len| {
                let total_downloaded =
                    downloaded_cb.fetch_add(chunk_len as u64, Ordering::Relaxed) + chunk_len as u64;
                let _ = app_progress.emit(
                    "update-download-progress",
                    UpdateDownloadProgress {
                        downloaded: total_downloaded,
                        total: content_len,
                    },
                );
            },
            move || {
                let _ = app_finish.emit("update-download-finished", ());
            },
        )
        .await;

    if let Err(e) = res {
        let mut pending = state.updater.pending_update.lock().await;
        *pending = Some(update);
        return Err(format!("Frissítés letöltési/telepítési hiba: {}", e));
    }

    Ok(())
}

#[cfg(any(target_os = "android", target_os = "ios"))]
fn clean_stale_apk_files(updates_dir: &std::path::Path, keep_file_name: &str) {
    let Ok(entries) = std::fs::read_dir(updates_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name != keep_file_name && (name.ends_with(".apk") || name.ends_with(".apk.part")) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

#[cfg(any(target_os = "android", target_os = "ios"))]
fn compute_file_sha256_hex(path: &std::path::Path) -> Result<String, String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)
        .map_err(|e| format!("Nem sikerült megnyitni a letöltött APK fájlt: {}", e))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65_536];
    loop {
        let read_n = file
            .read(&mut buf)
            .map_err(|e| format!("Olvasási hiba az APK ellenőrzésekor: {}", e))?;
        if read_n == 0 {
            break;
        }
        hasher.update(&buf[..read_n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

#[cfg(any(target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn check_for_updates(
    state: tauri::State<'_, AppState>,
    _app: AppHandle,
    force: Option<bool>,
    lang: Option<String>,
) -> Result<UpdateCheckResult, String> {
    let _guard = state.updater.check_lock.lock().await;
    let force_check = force.unwrap_or(true);
    let lang_str = lang.unwrap_or_else(|| "english".to_string());
    let current_version = env!("CARGO_PKG_VERSION").to_string();
    let now = now_epoch_secs();

    if !force_check {
        let last_checked: Option<i64> = {
            let conn = state.db.lock().await;
            conn.query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![SETTING_LAST_CHECKED_AT],
                |r| r.get::<_, String>(0),
            )
            .ok()
            .and_then(|s| s.trim().parse::<i64>().ok())
        };

        if !should_run_startup_check(last_checked, now, STARTUP_CHECK_INTERVAL_SECS) {
            return Ok(UpdateCheckResult {
                checked: false,
                update_available: false,
                current_version,
                latest_version: None,
                pub_date: None,
                size_bytes: None,
                releases: Vec::new(),
                latest_release: embedded_latest_release(&lang_str),
                all_releases: embedded_all_releases(&lang_str),
            });
        }
    }

    let remote_doc = match fetch_remote_changelog_result(&state.http).await {
        Ok(doc) => Some(doc),
        Err(err) => {
            if force_check {
                return Err(err);
            }
            None
        }
    };

    {
        let conn = state.db.lock().await;
        let _ = conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![SETTING_LAST_CHECKED_AT, now.to_string()],
        );
    }

    if let Some(doc) = remote_doc.as_ref() {
        if let Some((entry, asset)) = find_newer_android_release(doc, &current_version) {
            let latest_ver = entry.version.trim_start_matches(['v', 'V']).to_string();
            let download_url = resolve_android_apk_url(asset)?;
            let mut releases = collect_releases_between(doc, &current_version, &latest_ver, &lang_str);
            if let Some(first) = releases.first_mut() {
                if asset.size_bytes > 0 {
                    first.size_bytes = asset.size_bytes;
                }
            }
            let latest_release = releases.first().cloned();
            let pub_date = if !entry.pub_date.is_empty() {
                Some(entry.pub_date.clone())
            } else {
                latest_release.as_ref().map(|r| r.pub_date.clone())
            };
            let size_bytes = if asset.size_bytes > 0 {
                Some(asset.size_bytes)
            } else {
                None
            };

            {
                let mut pending = state.updater.pending_android_update.lock().await;
                let existing_cached_path = pending.as_ref().and_then(|prev| {
                    if prev.version == latest_ver
                        && prev.sha256.eq_ignore_ascii_case(asset.sha256.trim())
                    {
                        prev.downloaded_apk_path.clone()
                    } else {
                        None
                    }
                });
                *pending = Some(PendingAndroidUpdate {
                    version: latest_ver.clone(),
                    apk_file: asset.apk_file.trim().to_string(),
                    download_url,
                    size_bytes: asset.size_bytes,
                    sha256: asset.sha256.trim().to_string(),
                    signature: asset
                        .signature
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                    downloaded_apk_path: existing_cached_path,
                });
            }

            let all_releases = all_releases_from_doc(doc, &lang_str);

            return Ok(UpdateCheckResult {
                checked: true,
                update_available: true,
                current_version,
                latest_version: Some(latest_ver),
                pub_date,
                size_bytes,
                releases,
                latest_release,
                all_releases: if all_releases.is_empty() {
                    embedded_all_releases(&lang_str)
                } else {
                    all_releases
                },
            });
        }
    }

    {
        let mut pending = state.updater.pending_android_update.lock().await;
        *pending = None;
    }

    let latest_release = remote_doc
        .as_ref()
        .and_then(|doc| latest_release_from_doc(doc, &lang_str))
        .or_else(|| embedded_latest_release(&lang_str));
    let all_releases = remote_doc
        .as_ref()
        .map(|doc| all_releases_from_doc(doc, &lang_str))
        .filter(|list| !list.is_empty())
        .unwrap_or_else(|| embedded_all_releases(&lang_str));

    Ok(UpdateCheckResult {
        checked: true,
        update_available: false,
        current_version: current_version.clone(),
        latest_version: Some(current_version),
        pub_date: latest_release.as_ref().map(|r| r.pub_date.clone()),
        size_bytes: None,
        releases: Vec::new(),
        latest_release,
        all_releases,
    })
}

#[cfg(any(target_os = "android", target_os = "ios"))]
pub fn cleanup_android_update_cache(app: &AppHandle) {
    if let Ok(cache_root) = app.path().app_cache_dir() {
        let updates_dir = cache_root.join("updates");
        if updates_dir.is_dir() {
            clean_stale_apk_files(&updates_dir, "");
        }
    }
}

#[cfg(any(target_os = "android", target_os = "ios"))]
struct PendingAndroidUpdateGuard<'a> {
    slot: &'a Mutex<Option<PendingAndroidUpdate>>,
    value: Option<PendingAndroidUpdate>,
}

#[cfg(any(target_os = "android", target_os = "ios"))]
impl Drop for PendingAndroidUpdateGuard<'_> {
    fn drop(&mut self) {
        if let Some(val) = self.value.take() {
            if let Ok(mut lock) = self.slot.try_lock() {
                *lock = Some(val);
            }
        }
    }
}

#[cfg(any(target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn install_available_update(
    state: tauri::State<'_, AppState>,
    app: AppHandle,
) -> Result<(), String> {
    use tokio::io::AsyncWriteExt;

    let mut pending = {
        let mut lock = state.updater.pending_android_update.lock().await;
        lock.take()
    };

    if pending.is_none() {
        let current_version = env!("CARGO_PKG_VERSION");
        let doc = fetch_remote_changelog_result(&state.http).await?;
        let (entry, asset) = find_newer_android_release(&doc, current_version)
            .ok_or_else(|| "Nincs elérhető Android frissítés.".to_string())?;
        let download_url = resolve_android_apk_url(asset)?;
        pending = Some(PendingAndroidUpdate {
            version: entry.version.trim_start_matches(['v', 'V']).to_string(),
            apk_file: asset.apk_file.trim().to_string(),
            download_url,
            size_bytes: asset.size_bytes,
            sha256: asset.sha256.trim().to_string(),
            signature: asset
                .signature
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            downloaded_apk_path: None,
        });
    }

    let pending_val = pending.ok_or_else(|| "Nincs elérhető Android frissítés.".to_string())?;
    if !is_allowed_android_apk_url(&pending_val.download_url) {
        return Err("Csak engedélyezett HTTPS APK letöltési URL engedélyezett.".to_string());
    }
    let mut guard = PendingAndroidUpdateGuard {
        slot: &state.updater.pending_android_update,
        value: Some(pending_val),
    };

    let already_verified = {
        let p_ref = guard
            .value
            .as_ref()
            .ok_or_else(|| "Belső frissítési állapot hiba.".to_string())?;
        p_ref
            .downloaded_apk_path
            .as_ref()
            .filter(|p| p.is_file())
            .and_then(|p| {
                compute_file_sha256_hex(p)
                    .ok()
                    .filter(|digest| verify_sha256_digest(&p_ref.sha256, digest).is_ok())
                    .map(|_| p.clone())
            })
    };

    let final_apk_path = if let Some(cached_path) = already_verified {
        let size_hint = guard
            .value
            .as_ref()
            .ok_or_else(|| "Belső frissítési állapot hiba.".to_string())?
            .size_bytes;
        let total = std::fs::metadata(&cached_path)
            .map(|m| m.len())
            .ok()
            .or((size_hint > 0).then_some(size_hint));
        let _ = app.emit(
            "update-download-progress",
            UpdateDownloadProgress {
                downloaded: total.unwrap_or(0),
                total,
            },
        );
        let _ = app.emit("update-download-finished", ());
        cached_path
    } else {
        let cache_root = app
            .path()
            .app_cache_dir()
            .map_err(|e| format!("Gyorsítótár mappa elérési hiba: {}", e))?;
        let updates_dir = cache_root.join("updates");
        tokio::fs::create_dir_all(&updates_dir)
            .await
            .map_err(|e| format!("Nem sikerült létrehozni a frissítési mappát: {}", e))?;

        let (apk_file, download_url, size_bytes, expected_sha256, expected_signature) = {
            let p_ref = guard
                .value
                .as_ref()
                .ok_or_else(|| "Belső frissítési állapot hiba.".to_string())?;
            (
                p_ref.apk_file.clone(),
                p_ref.download_url.clone(),
                p_ref.size_bytes,
                p_ref.sha256.clone(),
                p_ref.signature.clone(),
            )
        };

        clean_stale_apk_files(&updates_dir, &apk_file);

        let final_path = updates_dir.join(&apk_file);
        let part_path = updates_dir.join(format!("{}.part", apk_file));
        let _ = tokio::fs::remove_file(&part_path).await;

        let apk_http = build_android_apk_http_client()?;
        let mut resp = apk_http
            .get(&download_url)
            .send()
            .await
            .map_err(|e| {
                let msg = format!("APK letöltési hiba: {}", e);
                crate::logger::log_error("updater", &msg);
                msg
            })?;

        if !resp.status().is_success() {
            return Err(format!(
                "Az APK letöltése HTTP {} hibát adott.",
                resp.status().as_u16()
            ));
        }

        let content_len = resp
            .content_length()
            .or((size_bytes > 0).then_some(size_bytes));

        let file = tokio::fs::File::create(&part_path)
            .await
            .map_err(|e| format!("Nem sikerült létrehozni az APK fájlt: {}", e))?;
        let mut writer = tokio::io::BufWriter::with_capacity(64 * 1024, file);

        let mut hasher = Sha256::new();
        let mut downloaded: u64 = 0;
        let mut last_emitted: u64 = 0;

        loop {
            let chunk_res = tokio::time::timeout(Duration::from_secs(45), resp.chunk())
                .await
                .map_err(|_| {
                    let _ = std::fs::remove_file(&part_path);
                    "APK letöltési időtúllépés (45s válasz nélkül)".to_string()
                })?;
            let chunk = match chunk_res {
                Ok(Some(c)) => c,
                Ok(None) => break,
                Err(e) => {
                    drop(writer);
                    let _ = tokio::fs::remove_file(&part_path).await;
                    return Err(format!("APK adatfolyam olvasási hiba: {}", e));
                }
            };

            if let Err(e) = writer.write_all(&chunk).await {
                drop(writer);
                let _ = tokio::fs::remove_file(&part_path).await;
                return Err(format!("APK írási hiba: {}", e));
            }
            hasher.update(&chunk);
            downloaded = downloaded.saturating_add(chunk.len() as u64);

            if downloaded.saturating_sub(last_emitted) >= 131_072 || Some(downloaded) == content_len {
                last_emitted = downloaded;
                let _ = app.emit(
                    "update-download-progress",
                    UpdateDownloadProgress {
                        downloaded,
                        total: content_len,
                    },
                );
            }
        }

        if let Err(e) = writer.flush().await {
            drop(writer);
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err(format!("APK fájl lezárási hiba: {}", e));
        }
        drop(writer);

        let actual_sha256 = format!("{:x}", hasher.finalize());
        if let Err(err) = verify_sha256_digest(&expected_sha256, &actual_sha256) {
            let _ = tokio::fs::remove_file(&part_path).await;
            crate::logger::log_error("updater", &err);
            return Err(err);
        }

        if let Some(ref sig_raw) = expected_signature {
            let apk_bytes = tokio::fs::read(&part_path)
                .await
                .map_err(|e| format!("APK aláírás-olvasási hiba: {}", e))?;
            if let Err(err) = verify_apk_minisign_signature(
                &apk_bytes,
                sig_raw,
                ANDROID_APK_MINISIGN_PUBKEY_B64,
            ) {
                let _ = tokio::fs::remove_file(&part_path).await;
                crate::logger::log_error("updater", &err);
                return Err(err);
            }
        }

        if let Err(e) = tokio::fs::rename(&part_path, &final_path).await {
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err(format!("Nem sikerült véglegesíteni az APK fájlt: {}", e));
        }

        let _ = app.emit("update-download-finished", ());
        if let Some(ref mut p_mut) = guard.value {
            p_mut.downloaded_apk_path = Some(final_path.clone());
        }
        final_path
    };

    let can_install = app
        .epg_android_bridge()
        .can_request_package_installs()
        .map_err(|e| format!("Telepítési jogosultság ellenőrzési hiba: {}", e))?
        .can_install;

    if !can_install {
        let _ = app.epg_android_bridge().open_unknown_sources_settings();
        return Err(ANDROID_PERMISSION_REQUIRED_CODE.to_string());
    }

    let apk_path_str = final_apk_path.to_string_lossy().into_owned();
    let app_for_install = app.clone();
    let install_res = tokio::task::spawn_blocking(move || {
        app_for_install.epg_android_bridge().install_apk(InstallApkRequest {
            file_path: apk_path_str,
        })
    })
    .await
    .map_err(|e| format!("APK telepítő szálhiba: {}", e))?;

    if install_res.is_ok() {
        // Keep pending_android_update stored in state in case user returns to retry; guard restores it automatically on drop!
    }
    install_res.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_apk_minisign_rejects_invalid_signature() {
        let res = verify_apk_minisign_signature(
            b"fake apk payload",
            "not-a-valid-signature",
            ANDROID_APK_MINISIGN_PUBKEY_B64,
        );
        assert!(res.is_err());
    }

    #[tokio::test]
    async fn test_apk_redirect_blocks_disallowed_host() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf).await;
                let resp = "HTTP/1.1 302 Found\r\nLocation: https://evil.example.com/app.apk\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });

        let client = build_android_apk_http_client().unwrap();
        let res = client.get(format!("http://{addr}/app.apk")).send().await;
        assert!(res.is_err(), "redirect to disallowed host must be rejected");
    }

    #[test]
    fn test_semver_comparison_handles_multi_digit_segments() {
        assert!(is_newer_semver("1.0.0", "1.0.1"));
        assert!(is_newer_semver("1.2.0", "1.10.0"));
        assert!(is_newer_semver("1.0.2", "1.0.10"));
        assert!(is_newer_semver("v1.0.0", "v2.0.0"));
        assert!(!is_newer_semver("1.1.0", "1.1.0"));
        assert!(!is_newer_semver("1.2.0", "1.1.9"));
    }

    #[test]
    fn test_embedded_changelog_parses_cleanly() {
        let doc = parse_changelog_doc(EMBEDDED_CHANGELOG_JSON).expect("embedded CHANGELOG.json must parse");
        assert_eq!(doc.latest_version, env!("CARGO_PKG_VERSION"));
        let hu = latest_release_from_doc(&doc, "hungarian").expect("hu release");
        let en = latest_release_from_doc(&doc, "english").expect("en release");
        assert_eq!(hu.version, env!("CARGO_PKG_VERSION"));
        assert!(!hu.items.is_empty());
        assert!(!en.items.is_empty());
        assert_ne!(hu.items, en.items);

        let all_hu = all_releases_from_doc(&doc, "hungarian");
        assert!(all_hu.len() >= 2);
        assert_eq!(all_hu[0].version, env!("CARGO_PKG_VERSION"));
        for pair in all_hu.windows(2) {
            let newer = parse_semver(&pair[0].version).expect("semver newer");
            let older = parse_semver(&pair[1].version).expect("semver older");
            assert!(newer > older, "all_releases must be sorted newest-first");
        }
    }

    #[test]
    fn test_all_releases_from_doc_sorts_and_deduplicates() {
        let sample = r#"{
          "latestVersion": "1.3.0",
          "releases": [
            {
              "version": "1.1.0",
              "pubDate": "2026-11-26T09:50:51Z",
              "changelog": { "hu": ["Második"], "en": ["Second"] }
            },
            {
              "version": "v1.3.0",
              "pubDate": "2026-12-06T19:18:42Z",
              "changelog": { "hu": ["Legújabb"], "en": ["Latest"] }
            },
            {
              "version": "1.3.0",
              "pubDate": "2026-12-06T19:18:42Z",
              "changelog": { "hu": ["Duplikált"], "en": ["Duplicate"] }
            },
            {
              "version": "1.0.0",
              "pubDate": "2026-11-25T20:02:40Z",
              "changelog": { "hu": ["Első"], "en": ["First"] }
            }
          ]
        }"#;

        let doc = parse_changelog_doc(sample).unwrap();
        let all = all_releases_from_doc(&doc, "english");
        let versions: Vec<&str> = all.iter().map(|r| r.version.as_str()).collect();
        assert_eq!(versions, vec!["1.3.0", "1.1.0", "1.0.0"]);
        assert_eq!(all[0].items, vec!["Latest"]);
    }

    #[test]
    fn test_collect_releases_between_aggregates_intermediate_versions() {
        let sample = r#"{
          "latestVersion": "1.2.0",
          "releases": [
            {
              "version": "1.2.0",
              "pubDate": "2026-12-20T10:00:00Z",
              "installerFile": "epg-viewer_1.2.0_x64-setup.exe",
              "sizeBytes": 5500000,
              "sha256": "abc",
              "changelog": { "hu": ["Új funkció"], "en": ["New feature"] }
            },
            {
              "version": "1.0.1",
              "pubDate": "2026-12-01T10:00:00Z",
              "installerFile": "epg-viewer_1.0.1_x64-setup.exe",
              "sizeBytes": 5100000,
              "sha256": "def",
              "changelog": { "hu": ["Hibajavítás"], "en": ["Bug fix"] }
            },
            {
              "version": "1.0.0",
              "pubDate": "2026-11-25T00:00:00Z",
              "installerFile": "epg-viewer_1.0.0_x64-setup.exe",
              "sizeBytes": 5000000,
              "sha256": "ghi",
              "changelog": { "hu": ["Kezdeti"], "en": ["Initial"] }
            }
          ]
        }"#;

        let doc = parse_changelog_doc(sample).unwrap();
        let between = collect_releases_between(&doc, "1.0.0", "1.2.0", "english");
        assert_eq!(between.len(), 2);
        assert_eq!(between[0].version, "1.2.0");
        assert_eq!(between[0].items, vec!["New feature"]);
        assert_eq!(between[1].version, "1.0.1");
        assert_eq!(between[1].items, vec!["Bug fix"]);
    }

    #[test]
    fn test_startup_check_throttle_respects_24h_interval() {
        let now = 1_700_100_000;
        assert!(should_run_startup_check(None, now, STARTUP_CHECK_INTERVAL_SECS));
        assert!(!should_run_startup_check(
            Some(now - 3600),
            now,
            STARTUP_CHECK_INTERVAL_SECS
        ));
        assert!(should_run_startup_check(
            Some(now - STARTUP_CHECK_INTERVAL_SECS),
            now,
            STARTUP_CHECK_INTERVAL_SECS
        ));
        assert!(should_run_startup_check(
            Some(now + 7200),
            now,
            STARTUP_CHECK_INTERVAL_SECS
        ));
    }

    #[test]
    fn test_changelog_parses_with_and_without_android_asset() {
        let sample = r#"{
          "latestVersion": "1.3.0",
          "releases": [
            {
              "version": "1.3.0",
              "pubDate": "2026-12-10T12:00:00Z",
              "installerFile": "epg-viewer_1.3.0_x64-setup.exe",
              "sizeBytes": 6400000,
              "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
              "changelog": { "hu": ["Android frissítés"], "en": ["Android update"] },
              "android": {
                "apkFile": "epg-viewer_1.3.0_android-arm64.apk",
                "sizeBytes": 14200000,
                "sha256": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
              }
            },
            {
              "version": "1.2.1",
              "pubDate": "2026-12-04T19:50:58Z",
              "installerFile": "epg-viewer_1.2.1_x64-setup.exe",
              "sizeBytes": 6372466,
              "sha256": "233ace59708492179a48fa9de71c94776d4069d2f582b65c8933d39b38f49610",
              "changelog": { "hu": ["Régi"], "en": ["Legacy"] }
            }
          ]
        }"#;

        let doc = parse_changelog_doc(sample).unwrap();
        assert!(doc.releases[0].android.is_some());
        assert!(doc.releases[1].android.is_none());

        let (entry, asset) = find_newer_android_release(&doc, "1.2.1").expect("newer android release");
        assert_eq!(entry.version, "1.3.0");
        assert_eq!(asset.apk_file, "epg-viewer_1.3.0_android-arm64.apk");
        assert_eq!(asset.size_bytes, 14_200_000);
        assert!(find_newer_android_release(&doc, "1.3.0").is_none());
    }

    #[test]
    fn test_find_newer_android_release_ignores_invalid_sha_or_filename() {
        let sample = r#"{
          "latestVersion": "1.4.0",
          "releases": [
            {
              "version": "1.4.0",
              "changelog": { "hu": ["Bad sha"], "en": ["Bad sha"] },
              "android": {
                "apkFile": "epg-viewer_1.4.0_android.apk",
                "sizeBytes": 100,
                "sha256": "not-a-sha"
              }
            },
            {
              "version": "1.3.5",
              "changelog": { "hu": ["Bad path"], "en": ["Bad path"] },
              "android": {
                "apkFile": "../evil.apk",
                "sizeBytes": 100,
                "sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
              }
            },
            {
              "version": "1.3.0",
              "changelog": { "hu": ["Good"], "en": ["Good"] },
              "android": {
                "apkFile": "epg-viewer_1.3.0_android.apk",
                "sizeBytes": 200,
                "sha256": "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"
              }
            }
          ]
        }"#;

        let doc = parse_changelog_doc(sample).unwrap();
        let (entry, _) = find_newer_android_release(&doc, "1.2.1").expect("fallback to 1.3.0");
        assert_eq!(entry.version, "1.3.0");
    }

    #[test]
    fn test_find_newer_android_release_prefers_arm64_on_aarch64_and_universal_otherwise() {
        let sample = r#"{
          "latestVersion": "1.3.0",
          "releases": [
            {
              "version": "1.3.0",
              "changelog": { "hu": ["Dual APK"], "en": ["Dual APK"] },
              "android": {
                "apkFile": "epg-viewer-1.3.0-universal-release.apk",
                "sizeBytes": 31000000,
                "sha256": "1111111111111111111111111111111111111111111111111111111111111111",
                "arm64": {
                  "apkFile": "epg-viewer-1.3.0-arm64-release.apk",
                  "sizeBytes": 15200000,
                  "sha256": "2222222222222222222222222222222222222222222222222222222222222222"
                }
              }
            }
          ]
        }"#;

        let doc = parse_changelog_doc(sample).unwrap();

        let (_, arm64_asset) =
            find_newer_android_release_for_arch(&doc, "1.2.1", "aarch64").expect("arm64 release");
        assert_eq!(arm64_asset.apk_file, "epg-viewer-1.3.0-arm64-release.apk");
        assert_eq!(arm64_asset.size_bytes, 15_200_000);

        let (_, armv7_asset) =
            find_newer_android_release_for_arch(&doc, "1.2.1", "arm").expect("universal fallback");
        assert_eq!(armv7_asset.apk_file, "epg-viewer-1.3.0-universal-release.apk");
        assert_eq!(armv7_asset.size_bytes, 31_000_000);

        let (_, x86_asset) =
            find_newer_android_release_for_arch(&doc, "1.2.1", "x86_64").expect("universal fallback");
        assert_eq!(x86_asset.apk_file, "epg-viewer-1.3.0-universal-release.apk");
    }

    #[test]
    fn test_resolve_android_apk_url_and_sha256_verification() {
        let asset = ChangelogAndroidAsset {
            apk_file: "epg-viewer_1.3.0_android-arm64.apk".to_string(),
            size_bytes: 1234,
            sha256: "ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789".to_string(),
            signature: None,
            download_url: None,
            arm64: None,
        };
        assert_eq!(
            resolve_android_apk_url(&asset).unwrap(),
            "https://epg.norti.workers.dev/releases/epg-viewer_1.3.0_android-arm64.apk"
        );

        let custom = ChangelogAndroidAsset {
            download_url: Some(
                "https://github.com/norti/epg-viewer/releases/download/v1.3.0/app.apk".to_string(),
            ),
            ..asset.clone()
        };
        assert_eq!(
            resolve_android_apk_url(&custom).unwrap(),
            "https://github.com/norti/epg-viewer/releases/download/v1.3.0/app.apk"
        );

        let untrusted = ChangelogAndroidAsset {
            download_url: Some("https://cdn.example.com/app.apk".to_string()),
            ..asset.clone()
        };
        assert!(resolve_android_apk_url(&untrusted).is_err());

        let insecure = ChangelogAndroidAsset {
            download_url: Some("http://cdn.example.com/app.apk".to_string()),
            ..asset.clone()
        };
        assert!(resolve_android_apk_url(&insecure).is_err());

        let unsafe_name = ChangelogAndroidAsset {
            apk_file: "../../foo.apk".to_string(),
            ..asset
        };
        assert!(resolve_android_apk_url(&unsafe_name).is_err());

        let digest = sha256_hex_of_bytes(b"epg-viewer-apk");
        assert!(verify_sha256_digest(&digest.to_ascii_uppercase(), &digest).is_ok());
        assert!(verify_sha256_digest(
            "0000000000000000000000000000000000000000000000000000000000000000",
            &digest
        )
        .is_err());
        assert!(verify_sha256_digest("short", &digest).is_err());
    }

    #[test]
    fn test_is_allowed_android_apk_url_whitelist() {
        assert!(is_allowed_android_apk_url(
            "https://epg.norti.workers.dev/releases/epg-viewer.apk"
        ));
        assert!(is_allowed_android_apk_url(
            "https://github.com/norti/epg-viewer/releases/download/v1.3.5/app.apk"
        ));
        assert!(is_allowed_android_apk_url(
            "https://objects.githubusercontent.com/github-production-release-asset/app.apk"
        ));
        assert!(!is_allowed_android_apk_url(
            "http://epg.norti.workers.dev/releases/epg-viewer.apk"
        ));
        assert!(!is_allowed_android_apk_url(
            "https://github.com.evil.example/app.apk"
        ));
    }
}
