# EPG Viewer – Build és Release útmutató

> **Előfeltétel:** A gyökérkönyvtárban lévő `.env.local` tartalmazza a szükséges aláíró kulcsok útvonalait, OAuth kliens azonosítókat, valamint publikáláshoz a Cloudflare R2 és GitHub tokeneket.

---

## 1. Fejlesztői (Dev) build

Élő fejlesztői indítás Windows-on:

```powershell
cargo tauri dev
```

---

## 2. Helyi Windows buildek

### Csak `.exe` fordítás (telepítő és aláírás nélkül)

Gyors helyi release bináris teszteléshez, NSIS telepítő és updater `.sig` nélkül:

```powershell
cargo tauri build --no-bundle
```

- **Kimenet:** `src-tauri\target\release\epg-viewer.exe`

*(Ha telepítőt is szeretnél aláírás nélkül: `cargo tauri build --config '{\"bundle\":{\"createUpdaterArtifacts\":false}}'`)*

### Helyi aláírt Windows telepítő build (`release.ps1`)

Az updater aláíró kulcsot a `.env.local`-ból tölti be, elkészíti a telepítőt és a `.sig` fájlt, de **nem tölt fel R2-be, nem commitol és nem készít GitHub Release-t**:

```powershell
.\scripts\release.ps1 -Bump none -UseExistingChangelog -SkipAndroid -SkipUpload -SkipGit -AllowDirty
```

Gyorsabb futtatás az ellenőrző kapuk (`verify.ps1`) kihagyásával:

```powershell
.\scripts\release.ps1 -Bump none -UseExistingChangelog -SkipAndroid -SkipUpload -SkipGit -SkipVerify -AllowDirty
```

- **Kimenetek:**
  - `src-tauri\target\release\bundle\nsis\epg-viewer_<verzió>_x64-setup.exe`
  - `src-tauri\target\release\bundle\nsis\epg-viewer_<verzió>_x64-setup.exe.sig`

---

## 3. Android buildek

### Helyi Android APK fordítás (csak `arm64-v8a`)

Gyors helyi release APK fordítás modern telefonokra (a `build.gradle.kts` automatikusan beolvassa az `ANDROID_KEYSTORE_*` és `GOOGLE_ANDROID_CLIENT_ID` értékeket a `.env.local`-ból):

```powershell
cargo tauri android build --apk --target aarch64 --split-per-abi
```

- **Kimenetek:**
  - `src-tauri\gen\android\app\build\outputs\apk\arm64\release\app-arm64-release.apk`
  - `src-tauri\gen\android\app\build\outputs\apk\arm64\release\epg-viewer-<verzió>-arm64-release.apk`

*(Ha a `java` nincs a `PATH`-on, előtte futtasd: `$env:PATH = "$env:JAVA_HOME\bin;$env:PATH"`.)*

### Android build fordítás (`release.ps1`)

A `release.ps1` mindkét aláírt APK-t elkészíti (**Universal** és **arm64-v8a**), ellenőrzi őket `apksigner`-rel (kizárva a debug aláírást), és kiszámolja a SHA-256 hash-eket.

**Csak helyi aláírt Android APK-k (Windows build, R2 feltöltés és Git nélkül):**

```powershell
.\scripts\release.ps1 -Bump none -UseExistingChangelog -SkipWindows -SkipUpload -SkipGit -AllowDirty
```

**Csak Android APK-k feltöltése R2-be (Windows build kihagyásával, `latest.json` érintése nélkül):**

```powershell
.\scripts\release.ps1 -Bump none -UseExistingChangelog -SkipWindows -SkipGit -AllowDirty
```

- **Kimenetek:**
  - `src-tauri\gen\android\app\build\outputs\apk\arm64\release\app-arm64-release.apk`
  - `src-tauri\gen\android\app\build\outputs\apk\universal\release\app-universal-release.apk`

---

## 4. Changelog, Verzióugrás (Version Jump), R2 feltöltés és GitHub Release

### Teljes kiadás (Windows + Android + Changelog + R2 + Git tag/push + GitHub Release)

```powershell
# Patch verzióugrás (pl. 1.4.0 -> 1.4.1), interaktív HU/EN changelog bekéréssel:
.\scripts\release.ps1 -Bump patch

# Minor verzióugrás (pl. 1.4.0 -> 1.5.0):
.\scripts\release.ps1 -Bump minor

# Major verzióugrás (pl. 1.4.0 -> 2.0.0):
.\scripts\release.ps1 -Bump major
```

### Changelog pontok megadása közvetlenül parancssorból

```powershell
.\scripts\release.ps1 -Bump patch `
  -HuNotes "Első magyar változás", "Második magyar változás" `
  -EnNotes "First English change", "Second English change"
```

### Csak verzióugrás + Changelog + helyi aláírt build (R2 és Git nélkül)

```powershell
.\scripts\release.ps1 -Bump patch -SkipUpload -SkipGit
```

### Csak Windows publikálás (Android kihagyásával, R2 + Git + GitHub Release)

```powershell
.\scripts\release.ps1 -Bump patch -SkipAndroid
```

### R2 feltöltés + Git commit/tag/push, GitHub Release nélkül

```powershell
.\scripts\release.ps1 -Bump patch -SkipGitHubRelease
```

---

## 5. `scripts/release.ps1` kapcsolók összefoglalása

| Kapcsoló | Kötelező | Leírás |
| --- | :---: | --- |
| `-Bump <none\|patch\|minor\|major>` | Igen | Verzióugrás a `src-tauri/Cargo.toml` és `Cargo.lock` fájlokban (`none` esetén marad a jelenlegi verzió). |
| `-HuNotes <string[]>` | Nem | Magyar changelog pontok tömbje. Ha nincs megadva (és nincs `-UseExistingChangelog`), interaktívan kérdezi be. |
| `-EnNotes <string[]>` | Nem | Angol changelog pontok tömbje. Ha nincs megadva (és nincs `-UseExistingChangelog`), interaktívan kérdezi be. |
| `-UseExistingChangelog` | Nem | `-Bump none` esetén rákérdezés nélkül újrahasználja a `CHANGELOG.json` meglévő bejegyzését az aktuális verzióhoz. |
| `-SkipWindows` | Nem | Kihagyja a Windows Tauri buildet, aláírást, a telepítő és a `latest.json` R2 feltöltését. |
| `-SkipAndroid` | Nem | Kihagyja az Android Universal és `arm64-v8a` APK buildeket, `apksigner` ellenőrzést és APK R2 feltöltést. |
| `-SkipUpload` | Nem | Kihagyja a Cloudflare R2 feltöltést (telepítő, APK-k, `changelog.json`, `latest.json`). Helyi aláírt buildekhez használd. |
| `-SkipGit` | Nem | Kihagyja a git clean ellenőrzést, commitot, `vX.Y.Z` tag-et, push-t és a GitHub Release létrehozását. |
| `-SkipGitHubRelease` | Nem | A git commit/tag/push lefut, de nem hoz létre GitHub Release-t (a GitHub Release-hez `.env.local`-ban kell a `GITHUB_TOKEN`). |
| `-SkipVerify` | Nem | Kihagyja a build előtti `scripts/verify.ps1` ellenőrző kapukat (UTF-8 BOM, `cargo test`, `clippy`, Android `cargo check`, Node tesztek, ESLint). |
| `-AllowDirty` | Nem | Engedélyezi a futtatást akkor is, ha van nem commitolt változás a git munkakönyvtárban. |

---

## 6. Megjegyzések

- **Előzetes ellenőrzés önállóan:** `.\scripts\verify.ps1` (vagy Android nélkül: `.\scripts\verify.ps1 -SkipAndroid`).
- **Kódolás:** A `CHANGELOG.md`, `CHANGELOG.json` és `latest.json` mindig **UTF-8 (BOM nélkül)** formátumban készül és `application/json; charset=utf-8` fejléccel kerül feltöltésre R2-be.
- **Publikálás utáni ellenőrzés:**
  - `https://epg.norti.workers.dev/latest.json`
  - `https://epg.norti.workers.dev/changelog.json`
  - GitHub Releases oldal (magyar ékezetek és SHA-256 hash-ek ellenőrzése)
