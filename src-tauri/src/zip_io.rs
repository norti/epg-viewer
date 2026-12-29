use std::io::{Cursor, Read, Write};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

pub(crate) const MAX_BACKUP_UNCOMPRESSED_BYTES: u64 = 32 * 1024 * 1024;
const MAX_ZIP_ENTRIES: usize = 16;

pub(crate) fn is_zip_magic(bytes: &[u8]) -> bool {
    bytes.len() >= 4 && bytes[0..4] == [0x50, 0x4B, 0x03, 0x04]
}

pub(crate) fn is_safe_zip_entry_name(name: &str) -> bool {
    let trimmed = name.trim();
    !trimmed.is_empty()
        && !trimmed.contains('/')
        && !trimmed.contains('\\')
        && !trimmed.contains("..")
        && !trimmed.contains(':')
        && !trimmed.bytes().any(|b| b == 0)
}

pub(crate) fn write_single_file_zip(entry_name: &str, data: &[u8]) -> Result<Vec<u8>, String> {
    write_multi_file_zip(&[(entry_name, data)])
}

pub(crate) fn write_multi_file_zip(entries: &[(&str, &[u8])]) -> Result<Vec<u8>, String> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, data) in entries {
            if !is_safe_zip_entry_name(name) {
                return Err(format!("Érvénytelen ZIP fájlnév: {name}"));
            }
            writer
                .start_file(*name, options)
                .map_err(|e| format!("ZIP bejegyzés létrehozási hiba: {e}"))?;
            writer
                .write_all(data)
                .map_err(|e| format!("ZIP írási hiba: {e}"))?;
        }
        writer
            .finish()
            .map_err(|e| format!("ZIP lezárási hiba: {e}"))?;
    }
    Ok(cursor.into_inner())
}

pub(crate) fn read_single_file_zip(
    bytes: &[u8],
    expected_names: &[&str],
    max_uncompressed_bytes: u64,
) -> Result<Vec<u8>, String> {
    if !is_zip_magic(bytes) {
        if bytes.len() as u64 > max_uncompressed_bytes {
            return Err(format!(
                "A fájl túl nagy (max {} MB).",
                max_uncompressed_bytes / (1024 * 1024)
            ));
        }
        return Ok(bytes.to_vec());
    }

    let cursor = Cursor::new(bytes);
    let mut archive =
        ZipArchive::new(cursor).map_err(|e| format!("Érvénytelen vagy sérült ZIP fájl: {e}"))?;
    let entry_count = archive.len();
    if entry_count == 0 {
        return Err("A ZIP fájl üres.".to_string());
    }
    if entry_count > MAX_ZIP_ENTRIES {
        return Err("A ZIP fájl túl sok elemet tartalmaz.".to_string());
    }

    let mut target_index: Option<usize> = None;
    for i in 0..entry_count {
        let entry = archive
            .by_index(i)
            .map_err(|e| format!("ZIP elem olvasási hiba: {e}"))?;
        let name = entry
            .name()
            .map_err(|e| format!("Érvénytelen ZIP bejegyzésnév: {e}"))?
            .into_owned();
        if entry.is_dir() {
            continue;
        }
        if !is_safe_zip_entry_name(&name) {
            return Err(format!("Nem biztonságos útvonal a ZIP fájlban: {name}"));
        }
        if expected_names.is_empty() {
            if target_index.is_some() {
                return Err("A ZIP fájl több váratlan elemet tartalmaz.".to_string());
            }
            target_index = Some(i);
        } else if expected_names
            .iter()
            .any(|expected| expected.eq_ignore_ascii_case(&name))
        {
            target_index = Some(i);
            break;
        }
    }

    let idx = target_index.ok_or_else(|| {
        "A ZIP fájl nem tartalmazza a várt mentési állományt.".to_string()
    })?;
    let entry = archive
        .by_index(idx)
        .map_err(|e| format!("ZIP elem megnyitási hiba: {e}"))?;
    let mut out = Vec::new();
    entry
        .take(max_uncompressed_bytes.saturating_add(1))
        .read_to_end(&mut out)
        .map_err(|e| format!("ZIP kicsomagolási hiba: {e}"))?;
    if out.len() as u64 > max_uncompressed_bytes {
        return Err(format!(
            "A kicsomagolt ZIP tartalom meghaladja a megengedett korlátot (max {} MB).",
            max_uncompressed_bytes / (1024 * 1024)
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_zip_round_trip_and_magic() {
        let payload = br#"{"hello":"vil\xc3\xa1g","ok":true}"#;
        let zipped = write_single_file_zip("settings.json", payload).unwrap();
        assert!(is_zip_magic(&zipped));
        let unpacked =
            read_single_file_zip(&zipped, &["settings.json"], MAX_BACKUP_UNCOMPRESSED_BYTES)
                .unwrap();
        assert_eq!(unpacked, payload);
    }

    #[test]
    fn test_zip_legacy_plain_fallback() {
        let raw_json = br#"{"legacy":true}"#;
        assert!(!is_zip_magic(raw_json));
        let out = read_single_file_zip(raw_json, &["settings.json"], 1024).unwrap();
        assert_eq!(out, raw_json);
    }

    #[test]
    fn test_zip_bomb_limit_rejected() {
        let big = vec![b'A'; 4096];
        let zipped = write_single_file_zip("data.json", &big).unwrap();
        let err = read_single_file_zip(&zipped, &["data.json"], 1024).unwrap_err();
        assert!(err.contains("korlátot"));
    }

    #[test]
    fn test_zip_path_traversal_rejected() {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut writer = ZipWriter::new(&mut cursor);
            let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            writer.start_file("../evil.json", options).unwrap();
            writer.write_all(b"{}").unwrap();
            writer.finish().unwrap();
        }
        let err = read_single_file_zip(&cursor.into_inner(), &["evil.json"], 1024).unwrap_err();
        assert!(err.contains("biztonságos"));
    }
}
