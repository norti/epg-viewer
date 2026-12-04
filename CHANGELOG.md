# Changelog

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
