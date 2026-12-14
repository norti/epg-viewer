# EPG Viewer

[English](README.md) | **Magyar**

Ez egy EPG XML fájlokat megjelenítő alkalmazás. Képes .xml vagy .gz EPG fájlokból (URL forrás) TV-műsorújságokat megjeleníteni.
A csatornákhoz automatikusan hozzárendeltethetsz csatorna logókat.
A műsorokhoz és filmekhez TMDB információkat kérhetsz le (API kulcsra szükség van).
Összekapcsolhatod a Trakt-fiókoddal, megjelenítheted a Watchlistedet és a naptárat, műsorokat/filmeket adhatsz a Watchlisthez, és megkeresheted őket az EPG-ben.
Opcionálisan bejelentkezhetsz Google fiókoddal a beállítások Google Drive-ra (`appDataFolder`) történő mentéséhez/visszaállításához és műsor-emlékeztetők Google Naptárba rögzítéséhez.

Ez **NEM** lejátszó/stream alkalmazás, csak egy funkciókban gazdag műsorújság-megjelenítő.

## Letöltés

- **[Legfrissebb telepítő letöltése (Windows x64)](https://epg.norti.workers.dev/download/latest)** _(Cloudflare R2)_
- **[Legfrissebb APK letöltése (Android arm64-v8a — ajánlott)](https://epg.norti.workers.dev/download/latest/android/arm64)** _(Cloudflare R2)_
- **[Legfrissebb APK letöltése (Android Universal)](https://epg.norti.workers.dev/download/latest/android)** _(Cloudflare R2)_
- **[Változásnapló](CHANGELOG.md)** · **[Kiadások](https://github.com/norti/epg-viewer/releases)** · **[Adatvédelmi irányelvek (EN)](PRIVACY_POLICY.md)** · **[Felhasználási feltételek (EN)](TERMS_OF_SERVICE.md)**

## Fejlesztés és tesztelés (Windows és Android)

- **Előfeltételek:** Rust toolchain (`rustup`, Androidhoz `aarch64-linux-android` target), Tauri CLI (`cargo-tauri`), Node.js (`eslint` csomaggal), valamint Android SDK/NDK (APK buildhez NDK r28+ és JDK 17+).
- **Teljes ellenőrző kapu futtatása (Windows + Android check + Node tesztek + ESLint):**
  ```powershell
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\verify.ps1
  ```
- **Csak Rust egységtesztek:** `cargo test --manifest-path src-tauri/Cargo.toml`
- **Android debug APK build:** `cargo tauri android build --debug --apk --target aarch64`

![](screenshots/epg-viewer_01.png)
![](screenshots/epg-viewer_02.png)
![](screenshots/epg-viewer_03.png)
![](screenshots/epg-viewer_04.png)
![](screenshots/epg-viewer_05.png)
![](screenshots/epg-viewer_06.png)
![](screenshots/epg-viewer_07.png)
![](screenshots/epg-viewer_08.png)
![](screenshots/epg-viewer_09.png)
![](screenshots/epg-viewer_10.png)
![](screenshots/epg-viewer_11.jpg)
![](screenshots/epg-viewer_12.png)
![](screenshots/epg-viewer_13.png)
![](screenshots/epg-viewer_14.png)

---

## Licenc és jogi nyilatkozatok

A szoftver forráskódja az [MIT Licenc](LICENSE) hatálya alá tartozik.

### Harmadik felek védjegyei és csatornalogók

A megjelenített televíziós csatornanevek, logók és márkajelzések a megfelelő műsorszolgáltatók és védjegytulajdonosok tulajdonát képezik. A logók megjelenítése az elektronikus műsorújságban (EPG) kizárólag azonosítási és tájékoztatási célokat szolgál (_nominative fair use_).

A szoftver forráskódja és telepítőcsomagja nem tartalmaz előre becsomagolt csatornalogókat. A logók futásidőben, a felhasználó kérésére kerülnek lekérésre nyilvános külső forrásokból, és kizárólag a felhasználó saját eszközén (helyi SQLite adatbázisban) kerülnek gyorsítótárazásra.

### Felhasznált külső források

- **tv-logo/tv-logos:** Sötét hátterekre optimalizált TV-csatorna logók (https://github.com/tv-logo/tv-logos)
- **iptv-org/database:** Nyílt IPTV adatbázis és csatornajegyzék (https://github.com/iptv-org/database, CC0 1.0 Universal)
- **Wikimedia Commons:** Szabad médiafájlok és vektoros SVG logók (https://commons.wikimedia.org)
- **Trakt.tv API:** Műsorkövetés, Watchlist, naptár és értékelések (https://trakt.tv). _EPG Viewer uses Trakt but is not endorsed or certified by Trakt._
- **TMDB (The Movie Database):** Film- és sorozatmetaadatok, poszterek és magyar leírások (https://www.themoviedb.org). _This product uses the TMDB API but is not endorsed or certified by TMDB._
- **Google API-k (Google Drive és Google Naptár):** Opcionális beállítás-mentés/visszaállítás a rejtett `appDataFolder` mappába és műsor-emlékeztetők a Google Naptárba (https://developers.google.com). Lásd az [Adatvédelmi irányelveket](PRIVACY_POLICY.md) és a [Felhasználási feltételeket](TERMS_OF_SERVICE.md).

### UI ikonok

A felhasználói felületen alkalmazott vektoros ikonok a **Tabler Icons** gyűjteményből származnak (https://tabler.io/icons), melyek az MIT Licenc feltételei szerint használhatók.
