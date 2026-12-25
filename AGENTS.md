# EPG Viewer – Release, Changelog & Encoding Rules

## UTF-8 (No BOM) Requirement for Releases, Changelogs, GitHub & Cloudflare R2

Hungarian accented characters (`á, é, í, ó, ö, ő, ú, ü, ű` and uppercase variants) **must never** be corrupted by Windows PowerShell 5.1 default ANSI/Windows-1250 or UTF-8-with-BOM encoding when publishing releases or updating changelogs.

### 1. Repository & Generated Files (`CHANGELOG.md`, `CHANGELOG.json`, `latest.json`, release notes)
- Always write `CHANGELOG.md`, `CHANGELOG.json`, `latest.json`, and temporary release notes `.md` files as **UTF-8 without BOM**.
- Prefer the `write_file` / `edit_file` tools, Node.js (`fs.writeFileSync(path, text, "utf8")`), or .NET `[System.IO.File]::WriteAllText($path, $text, [System.Text.UTF8Encoding]::new($false))`.
- **Never** use Windows PowerShell 5.1 `>`, `Out-File`, or `Set-Content` to write files containing non-ASCII text (they default to Windows-1250, UTF-16LE, or UTF-8 with BOM).

### 2. GitHub Releases (`gh release create` / `gh release edit`)
- **Never** pass release notes inline via `--notes "..."` in Windows PowerShell 5.1.
- Always write the release notes to a **UTF-8 without BOM** file (e.g. `release-notes-vX.Y.Z.md` in scratch/temp) and pass `--notes-file <path>`.
- Before invoking `gh` in Windows PowerShell, explicitly force UTF-8 console/pipe encoding:
  ```powershell
  $OutputEncoding = [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
  gh release create vX.Y.Z --title "vX.Y.Z" --notes-file release-notes-vX.Y.Z.md
  # or when editing an existing release:
  gh release edit vX.Y.Z --notes-file release-notes-vX.Y.Z.md
  ```
- Delete any temporary release notes file from the working tree after uploading (or place it in the scratch directory so the repo stays clean).

### 3. Cloudflare R2 (`changelog.json`, `latest.json`)
- Before uploading `changelog.json` or `latest.json` to Cloudflare R2 (`wrangler r2 object put`), verify:
  1. The file is valid JSON (`JSON.parse` succeeds).
  2. The file has **no UTF-8 BOM** (first 3 bytes are not `EF BB BF`).
  3. Hungarian accented characters are intact (no mojibake such as `Ã¡`, `Å‘`, ``).
- Always pass `--content-type "application/json; charset=utf-8"` on `wrangler r2 object put` for `changelog.json` and `latest.json` (and ensure `cloudflare-worker/worker.js` continues serving `Content-Type: application/json; charset=utf-8`).

### 4. Mandatory Post-Publish Verification
- After publishing a release, verify both targets actually return clean UTF-8 Hungarian text:
  - **GitHub Release:** check `gh release view vX.Y.Z --json body` (with UTF-8 console encoding) or inspect the rendered release page.
  - **Cloudflare R2:** fetch `https://epg.norti.workers.dev/changelog.json` and `https://epg.norti.workers.dev/latest.json` and confirm `Content-Type` includes `charset=utf-8` and accented characters display cleanly.
