# Changelog

## v1.5.0 (2026-12-29)

### Magyar
- Android fekvő és tablet nézet, valamint mobil UI fejlesztések: többoszlopos (1–5 oszlop) és vízszintes/függőleges EPG-rács telefonon fekvő módban és tableten, görgetéskor automatikusan elrejtődő felső/alsó navigációs sávok, pontosított „MOST” görgetés, egycsatornás visszalépő fejléc és finomított mobil elrendezés
- Helyben történő forrás hozzáadás és szerkesztés: az EPG források mostantól közvetlenül a forráslistában, felugró ablak nélkül adhatók hozzá és módosíthatók, időeltolás jelvénnyel és gyors űrlapváltással (Windows és Android)
- Tömörített ZIP biztonsági mentések és Google Drive szinkronizáció: a csatornaadat- és alkalmazásmentések, valamint a Google Drive szinkronfájl tömörített ZIP formátumra váltott (a korábbi JSON/CSV mentések visszafelé kompatibilis importjával és natív Android SAF bináris támogatással)
- Beépített diagnosztikai hibalog és frissítési/biztonsági szigorítások: helyi rotált hibalog érzékeny adatok automatikus maszkolásával (megtekintés, másolás, ZIP export), Minisign digitális aláírás-ellenőrzés és host-szűrés az Android APK frissítőben, valamint szigorított SSRF-védelem a képletöltéseknél
- Teljesítmény- és felületi finomítások: nagy kedvenc- és adáslisták darabolt/lusta betöltése, rendszer-nyelv alapú alapértelmezett nyelv (magyar / angol) zászlóikonokkal, összecsukható aktuális változásnapló a Névjegyben, valamint adatbázis-karbantartási javítások

### English
- Android landscape & tablet multi-view and mobile UI improvements: multi-column (1–5 columns) and horizontal/vertical EPG grid support on landscape phones and tablets, auto-hiding top/bottom bars while scrolling, refined "NOW" positioning, single-channel back header badge, and mobile layout fixes
- In-place EPG source adding and editing: add and edit EPG sources directly inline within the Sources list with time-offset badges and quick form toggling (Windows and Android)
- Compressed ZIP backups and Google Drive sync: channel data exports, full settings backups, and Google Drive cloud sync now use compressed ZIP archives (with backward-compatible import for legacy JSON/CSV files and native Android SAF binary file support)
- Built-in diagnostic error log and updater/security hardening: local rotated diagnostic log with automatic secret/token masking (in-app viewer, copy, ZIP export), Minisign signature verification and redirect allowlisting for Android APK updates, and stricter SSRF protection for image downloads
- Performance and UX polish: lazy/chunked rendering for large Favorites and airing lists, locale-based default language detection (Hungarian / English) with flag icons, collapsible current-version changelog in About, and database maintenance improvements

## v1.4.0 (2026-12-14)

### Magyar
- Átfogó kód- és teljesítményoptimalizálás (Windows és Android): gyorsabb és reszponzívabb EPG-betöltés, csatornalogó- és képkezelés, valamint párhuzamos adatbázis-elérés az alkalmazás teljes felületén
- Stabilitás és adatintegritás: megbízhatóbb EPG XML feldolgozás, biztonságosabb adatbázis-műveletek, pontosított nyári/téli időszámítás (DST) megjelenítés, valamint Android- és EPG-rács görgetési és indítási hibajavítások
- Biztonság és integrációk finomhangolása: opcionális forrás-URL elrejtés és kihagyás exportáláskor, Google Drive felülírási figyelmeztetés újabb felhős mentés esetén, pontosabb Trakt/TMDB egyeztetés és biztonságosabb hitelesítés-kezelés
- Felületi és használhatósági csiszolások: egységesebb hibaüzenetek, javított billentyűzetes és képernyőolvasó-támogatás, valamint elrendezési finomítások asztali és mobil nézetben

### English
- Comprehensive code and performance optimization (Windows and Android): faster, more responsive EPG loading, channel logo and image handling, and concurrent database access across the app
- Stability and data integrity: more reliable EPG XML parsing, safer database operations, accurate daylight saving time (DST) timeline positioning, plus Android and EPG grid scrolling and startup fixes
- Security and integration refinements: optional source URL masking and omission during export, Google Drive conflict warnings before overwriting newer cloud backups, improved Trakt/TMDB matching, and hardened authentication handling
- UI and accessibility polish: clearer error messages, improved keyboard navigation and screen reader support, and layout refinements on both desktop and mobile

## v1.3.5 (2026-12-08)

### Magyar
- Névjegy (About) teljes változásnapló: az aktuális verzió változásai fixen látszanak, alatta az összes korábbi verzió változásnaplója egyenként összecsukható/kinyitható listában jelenik meg (Mind kinyitása / Mind becsukása gombbal), Windows és Android felületen egyaránt
- Trakt – EPG integráció bővítése („Műsorújságban” nézet): a helyi EPG forrásokban mostantól nem csak a Watchlist, hanem a személyes Trakt naptár (Ma / Holnap / További premierek, Saját naptár) és a Folytatás (Continue Watching) műsorai is megjelennek; új „Program neve” rendezési opció, valamint áttekinthetőbb Trakt értékelés jelvény a műsor részletező ablakban
- Csatornalogó-keresés, automatizálás és gyorsítótárazás fejlesztése (Windows és Android): szabályozott letöltési ütemezés (rate-limit pacing), finomhangolt találati rangsorolás (Jaro–Winkler, ország-fallback, Wikimedia szóhatár-illesztés), sikertelen logó-URL-ek automatikus alternatív forrásos újrapróbálása és hibalista 1-kattintásos egyéni/tömeges URL törléssel, valamint a GitHub blob/raw logó hivatkozások automatikus normalizálása (v18 migráció)
- Szelektív biztonsági mentés visszaállítása és forrástörlés visszajelzés: kategóriánként választható visszaállítási ablak (Források, Csatornák adatai, Logó URL-ek, Kedvenc csatornák, Kedvenc műsorok, Alkalmazás beállításai) helyi fájlokhoz és Google Drive mentésekhez, továbbá egyértelmű állapotjelzés forrás törlésekor és adatbázis-tisztításkor
- EPG nézet és Android kiadási javítások: a függőleges egycsatornás / összes műsor nézet összecsukódásának és görgetési pozíciójának javítása Windows-on, javított Android logó-gyorsítótárazás, valamint stabilizált Android kiadási APK build és névadás

### English
- Full About changelog history: the About tab now displays the current version's changelog fixed at the top with all previous versions listed underneath as individually collapsible sections (with an Expand all / Collapse all toggle) on both Windows and Android
- Expanded Trakt–EPG integration ("In TV Guide" view): EPG matching now tracks shows from your personal Trakt calendar (Today / Tomorrow / Further premieres, My Calendar) and Continue Watching in addition to your Watchlist; added a new "Program Name" sort option and refined the Trakt rating badge placement in the programme detail modal
- Channel logo search, automation, and caching improvements (Windows and Android): paced logo downloads with Wikimedia rate-limit handling, refined logo matching and ranking (Jaro-Winkler scoring, secondary country fallbacks, word-boundary Wikimedia matching), automatic fallback retries for failed logo URLs with a failed-URL list and one-click individual or bulk removal, plus automatic normalization of GitHub blob/raw logo URLs (v18 migration)
- Selective backup restore and source deletion feedback: choose which categories to restore (Sources, Channel data, Logo URLs, Favorite channels, Favorite programmes, App settings) from both local files and Google Drive backups, with clearer progress indicators when deleting sources and cleaning up the database
- EPG display and Android build fixes: fixed vertical single-channel / all-programme view collapsing and scroll preservation on Windows, improved Android logo caching, and refined Android release APK building and naming

## v1.3.0 (2026-12-06)

### Magyar
- Android alkalmazás (első kiadás — arm64-v8a és Universal APK): telefonra optimalizált felület rögzített alsó navigációs sávval, 1-oszlopos csatorna-idővonallal, animált csatornalapozással, teljes képernyős csatornaválasztóval, valamint kompakt mobil Kedvencek, Trakt, TMDB részletek és Beállítások nézetekkel
- Natív Android integráció (epg-android-bridge): hardveres Android Keystore AES-256-GCM titkosítás, Google OAuth 2.0 bejelentkezés Chrome Custom Tabs-szal (PKCE), Google Drive biztonsági mentés és Google Naptár emlékeztetők, Android SAF fájl-export/import és megosztás, ébrentartás (WakeLock) szinkronizálás közben, valamint beépített SHA-256 ellenőrzött APK frissítő (architektúra-alapú arm64-v8a / Universal választással)
- Nagy méretű EPG XML/GZ források kezelésének és a csatornalogó-gyorsítótárazásnak a javítása és optimalizálása (Windows és Android): beállítások/mentés visszaállításakor automatikus logó-cache ellenőrzés és hiányzó logók újratöltése, így a megadott URL-ű csatornalogók nem tűnnek el
- Beállítások → Csatorna logók átrendezése (Windows és Android): a Hiányzó logók automatikus keresése gomb kiemelt elhelyezése, áttekinthetőbb alsó műveleti gombok, valamint a Logo URL-ek törlése gomb áthelyezése a számlálók alá
- Frissített alkalmazás- és adaptív Android ikonok, Windows és Android platformra kibővített Adatvédelmi irányelvek és Felhasználási feltételek, valamint általános stabilitási és teljesítmény-optimalizálások

### English
- Android application (initial release — arm64-v8a and Universal APK): mobile-first interface with a persistent bottom navigation bar, single-channel EPG timeline with animated swipe channel switching, full-screen channel selector, and compact mobile Favorites, Trakt, TMDB detail modal, and Settings views
- Native Android integration (epg-android-bridge): hardware-backed Android Keystore AES-256-GCM secret storage, Google OAuth 2.0 sign-in via Chrome Custom Tabs (PKCE), full Google Drive backup and Google Calendar reminders parity, Android Storage Access Framework (SAF) export/import and Share Sheet, sync WakeLock, and built-in SHA-256 verified APK updater with automatic arm64-v8a / Universal selection
- Large EPG XML/GZ source handling and channel logo caching fixes and optimizations (Windows and Android): restoring settings or cloud backups now verifies cached channel logos and automatically re-downloads missing logos so configured channel icons stay visible
- Settings → Channel Logos layout improvements (Windows and Android): refined action button placement for Auto-search missing logos and logo tools, and moved the Clear logo URLs button underneath the logo counters
- Updated app and adaptive Android launcher icons, expanded Privacy Policy and Terms of Service for Windows and Android, plus general stability and performance optimizations

## v1.2.1 (2026-12-04)

### Magyar
- TMDB keresési fallback írásjeleket tartalmazó címekhez: ha a szó szerinti keresés nem ad találatot (pl. kettőspont, kötőjel vagy pont eltérése miatt), az automatikus lekérés és a TMDB Fix kereső is újrapróbálja a keresést normalizált címmel
- Nyelvhez igazított TMDB poszterválasztás: a címváltozat-nyelvválasztó használatakor a rendszer a kiválasztott nyelvhez tartozó legjobb TMDB posztert és háttérképet tölti be a más nyelvből örökölt poszter helyett
- Kattintható műsorcím a részletező modálban: a program eredeti EPG címére kattintva (vagy Enter/Szóköz gombbal) bármikor visszaállítható a forrás alapértelmezett nyelvű leírása és posztere
- Automatikus TMDB gyorsítótár-tisztítás (v15–v16 migrációk): a korábbi örökölt poszterű és írásjel miatt sikertelen automatikus TMDB cache-sorok megújítása a kézi javítások megőrzésével
- Tauri v2.13.0 függőségfrissítés, valamint Adatvédelmi irányelvek és Felhasználási feltételek dokumentumok hozzáadása

### English
- Punctuation-normalized TMDB search fallback: when a literal query returns no hits (e.g. colon, dash, or dot mismatches), both automatic lookups and the TMDB Fix search retry with punctuation normalized to spaces
- Language-aware TMDB poster selection: switching title languages in the programme modal now fetches the highest-voted localized poster and backdrop for the target language instead of reusing another language's poster
- Clickable programme title in the detail modal: click the original EPG title (or press Enter/Space) to restore the source's default language overview and poster at any time
- Automatic TMDB cache cleanup (v15–v16 migrations): refreshes previously derived cross-language poster entries and punctuation-affected automatic negative cache entries while preserving all manual fixes
- Updated Tauri runtime dependencies to v2.13.0 and added Privacy Policy and Terms of Service documents

## v1.2.0 (2026-11-27)

### Magyar
- Google OAuth 2.0 bejelentkezés (PKCE + helyi loopback) DPAPI titkosított tokenkezeléssel és új Google Fiók beállítások füllel
- Google Drive szinkronizáció: beállítások, források, csatornaadatok, rendezési sablonok és kedvencek mentése/visszaállítása a rejtett appDataFolder mappába (előnézettel és ütközésvédett indításkori ellenőrzéssel)
- Google Naptár integráció: célnaptár választó színes jelöléssel (csak írható saját naptárak), 1-kattintásos hozzáadás és eltávolítás a műsor részletező modálból dinamikus napi Google Naptár ikonnal
- Inkrementális Google Naptár szinkronizáció (syncToken) a helyi adatbázissal és naptár jelvény a hozzáadott műsorokon az EPG műsorújságban
- Régi naptárbejegyzések tömeges törlése a Beállításokban (X napnál régebbi vagy összes, kizárólag az EPG Viewer által létrehozott esemény törlése helyben és a Google Naptárból is)

### English
- Google OAuth 2.0 sign-in (PKCE + local loopback) with DPAPI-encrypted token storage and a new Google Account tab in Settings
- Google Drive synchronization: back up and restore settings, sources, channel data, sort presets, and favorites in the hidden appDataFolder (with restore preview and conflict-safe startup check)
- Google Calendar integration: target calendar selector with calendar color indicators (writable calendars only), one-click add and remove in the programme detail modal with a dynamic daily Google Calendar icon
- Incremental Google Calendar sync (syncToken) with local database tracking and a calendar badge on added programmes in the EPG grid
- Bulk cleanup of old calendar events in Settings (delete events older than X days or all events created exclusively by EPG Viewer, both locally and in Google Calendar)

## v1.1.0 (2026-11-26)

### Magyar
- Önálló Kedvenc műsorok modal ablak (kikerült a Beállításokból), összes EPG forrás lekérdezésével, forrásszűrővel, múltbeli adások kapcsolóval, ugrás gombbal és TMDB információs ablakkal a program nevére klikkelve
- Új Trakt 'Watchlist az EPG-n' nézet az összes EPG forrásban szereplő Watchlist műsorhoz (alapértelmezett A-Z rendezés, forrás/csatorna/dátum/nap/idő badge-ek, ugrás, kedvenc csillag, azonnali Watchlist törlés és TMDB információs ablakkal a program nevére klikkelve)
- Max. 3 szintű rendezés (Dátum, A-Z, Csatorna, Forrás) és az 1. szint szerint összecsukható/kibontható szakaszok Mind becsukása / Mind kinyitása gombbal
- Konzisztens EPG / Trakt módváltó gomb a fejléc jobb oldalán azonos mérettel, valamint egységes élő keresőmezők belső X gombbal és ESC törléssel az egész alkalmazásban
- Finomított modal-kezelés (a Beállítások és a Csatorna szerkesztése modal nem záródik be ESC-re vagy mellékattintásra) és egységesített kedvenc csillag / dátum badge stílusok

### English
- Standalone Favorite Programmes modal (moved out of Settings), querying all EPG sources with source filter, past airings toggle, jump-to-EPG button, and TMDB modal support
- New Trakt 'Watchlist on EPG' view, listing all Watchlist programmes across local EPG sources (default A-Z sort, source/channel/date/day/time badges, jump to EPG, favorite toggle, instant Watchlist removal, and TMDB modal)
- Up to 3 level sorting (Date, A-Z, Channel, Source) with collapsible sections by primary sort level and a Collapse all / Expand all toggle button
- Consistent EPG / Trakt mode toggle button on the right side of the header with matching dimensions, plus unified live search inputs with inline X clear button and ESC clearing across the app
- Refined modal behavior (Settings and Edit Channel modals no longer close on ESC or backdrop click) and unified favorite star / date badge styling

## v1.0.0 (2026-11-25)

### Magyar
- Első stabil kiadás: XML/GZ EPG műsorújság megjelenítő függőleges és vízszintes nézettel
- TMDB és Trakt.tv integráció (poszterek, leírások, Watchlist, naptár, megtekintési előzmények)
- Automatikus csatornalogó-keresés és duplikátum-kezelés helyi SQLite gyorsítótárral
- Magyar és angol nyelvű felület, beállítások és csatornaadatok exportálása/importálása

### English
- Initial stable release: XML/GZ EPG TV guide viewer with vertical and horizontal layouts
- TMDB and Trakt.tv integration (posters, descriptions, Watchlist, calendar, watch history)
- Automatic channel logo matching and deduplication with local SQLite image cache
- Hungarian and English UI with settings and channel data export/import
