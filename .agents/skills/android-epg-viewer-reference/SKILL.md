---
name: android-epg-viewer-reference
description: >-
  Reference guide pointing to proven Android UI, mobile UX, and Tauri v2 Android
  native plugin/backend implementations in the epg-viewer repository. Use
  whenever designing, implementing, or debugging Android mobile layouts, touch
  controls, swipe/pinch gestures, Android Back button navigation,
  safe-area/system bars, bottom sheets, Tabler SVG icons, Storage Access
  Framework (SAF), WakeLock, or in-app APK updates in any project.
---

# Android Development Reference (`epg-viewer`)

Whenever designing, implementing, or debugging Android UI, mobile UX, or Android native backend/plugin features in any project, consult the **`epg-viewer`** repository first as a primary reference for proven patterns, conventions, and already-solved Android WebView / Tauri v2 solutions, then adapt the relevant parts cleanly to the target project's stack.

> **Path Note:** All paths below are repository-relative to the `epg-viewer` root:
> - In the **multi-repo Antigravity cloud workspace**, they live under `epg-viewer/` (e.g., `epg-viewer/public/javascript/mobile/mobile-shell.js`).
> - On the **local Windows desktop**, the repository root is `c:\norti\IPTV\github\epg-viewer`.

## Reference Map (`epg-viewer`)

### Android UI & Mobile UX
- **Mobile shell, sticky safe-area top bar & bottom navigation:**
  - `public/javascript/mobile/mobile-shell.js`
  - `public/styles/mobile.css`
- **Android Back button stack & double-back-to-exit toast:**
  - `public/javascript/mobile/mobile-back-stack.js`
- **Touch gestures (pinch-to-zoom, pan, swipe):**
  - `public/javascript/mobile/mobile-lightbox.js`
  - `public/javascript/mobile/mobile-epg.js`
- **Mobile bottom sheets:**
  - `public/javascript/mobile/mobile-channel-sheet.js`
- **Tabler Icons inline SVG registry & source SVG library:**
  - `public/javascript/utils/icons.js`
  - `TODO/tabler-icons` *(desktop-only / gitignored — not present in the GitHub cloud clone)*

### Android Native Backend & Tauri v2 Plugin
- **Edge-to-edge Activity setup:**
  - `src-tauri/gen/android/app/src/main/java/hu/nrt/epgviewer/MainActivity.kt`
- **Unified `@TauriPlugin` Kotlin bridge:**
  - `src-tauri/plugins/epg-android-bridge/android/src/main/java/hu/nrt/epgviewer/bridge/EpgAndroidBridgePlugin.kt`
- **System bars, `OnBackPressedCallback` (`moveTaskToBack`) & WakeLock:**
  - `src-tauri/plugins/epg-android-bridge/android/src/main/java/hu/nrt/epgviewer/bridge/SystemUiHelper.kt`
- **Storage Access Framework (SAF) file I/O & Share:**
  - `src-tauri/plugins/epg-android-bridge/android/src/main/java/hu/nrt/epgviewer/bridge/SafFileHandler.kt`
- **In-app APK updater & install permission handling:**
  - `src-tauri/plugins/epg-android-bridge/android/src/main/java/hu/nrt/epgviewer/bridge/ApkInstaller.kt`
- **Android Keystore encryption & OAuth Custom Tabs:**
  - `src-tauri/plugins/epg-android-bridge/android/src/main/java/hu/nrt/epgviewer/bridge/KeystoreCipher.kt`
  - `src-tauri/plugins/epg-android-bridge/android/src/main/java/hu/nrt/epgviewer/bridge/OAuthCustomTabs.kt`
- **Release / Android build scripts & UTF-8 rules:**
  - `AGENTS.md`
  - `scripts/release.ps1` *(desktop-only / gitignored — not present in the GitHub cloud clone)*

## Workflow
1. Before writing new Android UI layouts, touch controls, back-navigation stacks, safe-area/system-bar logic, SAF helpers, or native Tauri v2 Android plugin commands, inspect the matching `epg-viewer` file above first.
2. Reuse the proven WebView/Kotlin/Android architecture (e.g., `enableEdgeToEdge`, `OnBackPressedCallback` + `moveTaskToBack(true)`, 44px+ touch targets, Tabler SVG paths, unified `@TauriPlugin` delegating to focused helper classes) while adapting cleanly to the target project's frontend/backend stack.
3. Keep desktop UI unchanged unless explicitly requested; scope mobile/touch adaptations cleanly (mobile layout / `pointer: coarse` / Android runtime).
