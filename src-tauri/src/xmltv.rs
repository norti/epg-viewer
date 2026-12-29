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
pub(crate) fn extract_xml_encoding_label(raw: &[u8]) -> Option<String> {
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

pub(crate) struct TempFileGuard {
    pub(crate) path: std::path::PathBuf,
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

pub(crate) enum DecodeMode {
    Utf8Passthrough,
    Transcode(encoding_rs::Decoder),
}

pub(crate) struct EncodingDecodeReader<R: std::io::Read> {
    pub(crate) inner: R,
    pub(crate) raw_buf: Vec<u8>,
    pub(crate) raw_pos: usize,
    pub(crate) raw_eof: bool,
    pub(crate) flushed: bool,
    pub(crate) out_buf: Vec<u8>,
    pub(crate) out_pos: usize,
    pub(crate) out_len: usize,
    pub(crate) mode: DecodeMode,
}

impl<R: std::io::Read> EncodingDecodeReader<R> {
    pub(crate) fn new(mut inner: R) -> Result<Self, String> {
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
pub(crate) fn decode_xmltv_bytes(bytes: &[u8]) -> Result<String, String> {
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

pub(crate) fn emit_epg_import_progress(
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

pub(crate) async fn update_source_epg_with_app(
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
        checkpoint_wal_truncate(&conn);
        Ok(())
    })?;
    Ok(())
}

#[tauri::command]
pub async fn update_source_epg(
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

pub(crate) struct ParsedProgramme {
    pub(crate) channel_id: std::sync::Arc<str>,
    pub(crate) start: Box<str>,
    pub(crate) stop: Box<str>,
    pub(crate) title: Box<str>,
    pub(crate) desc: Box<str>,
    pub(crate) title_norm: Box<str>,
    pub(crate) start_ts: Option<i64>,
    pub(crate) stop_ts: Option<i64>,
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

pub(crate) enum DedupBucket {
    One(usize),
    Many(Vec<usize>),
}

pub(crate) fn compute_prog_dedup_hash(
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

pub(crate) type ParsedXmltvResult = (Vec<(String, String, String)>, Vec<ParsedProgramme>);

#[cfg(test)]
pub(crate) fn parse_xmltv_str(xml_string: &str) -> Result<ParsedXmltvResult, String> {
    parse_xmltv_reader(std::io::Cursor::new(xml_string.as_bytes()), None)
}

pub(crate) fn parse_xmltv_reader<R: std::io::BufRead>(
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

pub(crate) fn lenient_unescape(raw: &str) -> String {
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

pub(crate) fn write_parsed_xmltv_into_tx(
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
pub(crate) fn import_xmltv_into_tx(
    tx: &rusqlite::Transaction<'_>,
    source_id: &str,
    xml_string: &str,
) -> Result<(), String> {
    let (parsed_channels, programmes) = parse_xmltv_str(xml_string)?;
    write_parsed_xmltv_into_tx(tx, source_id, parsed_channels, programmes)
}

