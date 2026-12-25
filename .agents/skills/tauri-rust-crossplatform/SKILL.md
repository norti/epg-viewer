---
name: tauri-rust-crossplatform
description: >-
  Cross-platform Tauri v2 + Rust engineering checklist for Windows and Android
  apps (epg-viewer, nrtPDF). Use whenever editing Rust backend crates, Tauri
  plugins, capabilities/CSP, conditional Windows/Android compilation, SQLite or
  TLS/HTTP dependencies, native library bundling, or release/updater flows.
---

# Tauri v2 + Rust Cross-Platform Checklist (`epg-viewer`, `nrtPDF`)

## 1. Platform Separation
- Guard Windows-only APIs and crates with `#[cfg(windows)]` / `[target.'cfg(windows)'.dependencies]`.
- Guard Android-only code and certs with `#[cfg(target_os = "android")]` / `[target.'cfg(target_os = "android")'.dependencies]`.
- Guard desktop-only Tauri plugins (such as `tauri-plugin-updater` and `tauri-plugin-single-instance`) with:
  ```toml
  [target.'cfg(not(any(target_os = "android", target_os = "ios")))'.dependencies]
  ```
  and matching `#[cfg(not(any(target_os = "android", target_os = "ios")))]` in Rust code.

## 2. Tauri v2 Capabilities & Security
- Scope permissions strictly across `src-tauri/capabilities/default.json`, `desktop.json`, and `mobile.json` so mobile/desktop plugins are only granted where supported.
- Keep CSP tight (`object-src 'none'`, `base-uri 'none'`, explicit custom protocol and `ipc:` allowances).
- Avoid broad `fs` or `shell` wildcards; expose focused Tauri commands with explicit input validation.

## 3. Rust Crate & Runtime Hygiene
- Prefer `rustls` with `ring` (`default-features = false`) and add `webpki-root-certs` on Android targets for consistent TLS verification without OpenSSL.
- Use `rusqlite` with `bundled` feature so Windows and Android builds stay self-contained.
- Keep heavy CPU work and blocking file/PDF/XML/SQLite I/O off the Tokio async executor (`tokio::task::spawn_blocking` or dedicated worker threads).
- Keep `cargo clippy --all-targets` clean (note: `nrtPDF` enforces `-D warnings` in `scripts/verify.ps1`).

## 4. Android Native & 16 KB Page Alignment
- Verify Android Rust compilation with `cargo check --manifest-path src-tauri/Cargo.toml --target aarch64-linux-android` using the NDK `clang` / `llvm-ar` toolchain on desktop.
- For any bundled native `.so` library (e.g., `libpdfium.so`), verify 16 KB ELF LOAD segment alignment when updating binaries.

## 5. UTF-8 (No BOM), Releases & Desktop-Only Secrets
- Write all source files, `CHANGELOG.md`, `CHANGELOG.json`, `latest.json`, and temporary release notes files in **UTF-8 without BOM** (never use Windows PowerShell 5.1 `>`, `Out-File`, or `Set-Content` for non-ASCII text).
- Pass GitHub release notes via `--notes-file` and upload Cloudflare R2 JSON manifests with `Content-Type: application/json; charset=utf-8`.
- Never commit `.env.local`, `.keystore`, `.jks`, `.sig`, `.key`, or Cloudflare credentials; keep signing and publishing strictly on desktop.
