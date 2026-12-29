param(
    [Parameter(Mandatory = $true)]
    [ValidateSet("none", "patch", "minor", "major")]
    [string]$Bump,

    [string[]]$HuNotes,
    [string[]]$EnNotes,
    [switch]$UseExistingChangelog,
    [switch]$SkipWindows,
    [switch]$SkipAndroid,
    [switch]$SkipUpload,
    [switch]$SkipGit,
    [switch]$SkipGitHubRelease,
    [switch]$SkipVerify,
    [switch]$AllowDirty,
    [switch]$AllowOverwrite
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$RepoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $RepoRoot

function Load-EnvLocal {
    param([string]$Path)
    if (-not (Test-Path $Path)) {
        throw "Hianyzik a .env.local fajl: $Path"
    }
    foreach ($rawLine in Get-Content -Path $Path -Encoding UTF8) {
        $line = $rawLine.Trim()
        if (-not $line -or $line.StartsWith("#")) { continue }
        $eqIdx = $line.IndexOf("=")
        if ($eqIdx -le 0) { continue }
        $key = $line.Substring(0, $eqIdx).Trim()
        $val = $line.Substring($eqIdx + 1).Trim()
        if ($val.Length -ge 2 -and (($val.StartsWith('"') -and $val.EndsWith('"')) -or ($val.StartsWith("'") -and $val.EndsWith("'")))) {
            $val = $val.Substring(1, $val.Length - 2)
        }
        if (-not [Environment]::GetEnvironmentVariable($key, "Process")) {
            [Environment]::SetEnvironmentVariable($key, $val, "Process")
        }
    }
}

function Read-NotesInteractive {
    param([string]$PromptTitle)
    Write-Host ""
    Write-Host $PromptTitle -ForegroundColor Cyan
    Write-Host "(Irj be egy-egy pontot soronkent, majd nyomj ures Entert a befejezeshez)" -ForegroundColor DarkGray
    $items = @()
    while ($true) {
        $line = Read-Host "  -"
        if ([string]::IsNullOrWhiteSpace($line)) {
            if ($items.Count -gt 0) { break }
            Write-Host "Legalabb egy pont megadasa kotelezo." -ForegroundColor Yellow
            continue
        }
        $items += $line.Trim()
    }
    return $items
}

function Write-Utf8NoBom {
    param([string]$Path, [string]$Content)
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($Path, $Content, $utf8NoBom)
}

function Render-ChangelogMarkdown {
    param($Doc)
    $sb = New-Object System.Text.StringBuilder
    [void]$sb.AppendLine("# Changelog")
    [void]$sb.AppendLine("")
    foreach ($rel in $Doc.releases) {
        $datePart = ""
        if ($rel.pubDate -is [DateTime]) {
            $datePart = $rel.pubDate.ToUniversalTime().ToString("yyyy-MM-dd")
        } elseif ($rel.pubDate) {
            $pubStr = [string]$rel.pubDate
            if ($pubStr.Length -ge 10) {
                $datePart = $pubStr.Substring(0, 10)
            }
        }
        if ($datePart) {
            [void]$sb.AppendLine("## v$($rel.version) ($datePart)")
        } else {
            [void]$sb.AppendLine("## v$($rel.version)")
        }
        [void]$sb.AppendLine("")
        $huItems = @($rel.changelog.hu | Where-Object { $_ })
        if ($huItems.Count -gt 0) {
            [void]$sb.AppendLine("### Magyar")
            foreach ($item in $huItems) {
                [void]$sb.AppendLine("- $item")
            }
            [void]$sb.AppendLine("")
        }
        $enItems = @($rel.changelog.en | Where-Object { $_ })
        if ($enItems.Count -gt 0) {
            [void]$sb.AppendLine("### English")
            foreach ($item in $enItems) {
                [void]$sb.AppendLine("- $item")
            }
            [void]$sb.AppendLine("")
        }
    }
    return $sb.ToString().TrimEnd() + "`n"
}

Load-EnvLocal (Join-Path $RepoRoot ".env.local")

$requiredVars = @()
if (-not $SkipUpload) {
    $requiredVars += @("R2_BUCKET_NAME", "R2_ACCESS_KEY_ID", "R2_SECRET_ACCESS_KEY", "UPDATE_BASE_URL")
}
if (-not $SkipWindows) {
    $requiredVars += @("TAURI_SIGNING_PRIVATE_KEY_PATH", "GOOGLE_CLIENT_ID", "GOOGLE_CLIENT_SECRET")
}
if (-not $SkipAndroid) {
    $requiredVars += @("GOOGLE_ANDROID_CLIENT_ID", "ANDROID_KEYSTORE_PATH", "ANDROID_KEYSTORE_PASSWORD", "ANDROID_KEY_ALIAS", "ANDROID_KEY_PASSWORD")
}
foreach ($v in $requiredVars) {
    if ([string]::IsNullOrWhiteSpace([Environment]::GetEnvironmentVariable($v, "Process"))) {
        throw "Hianyzo kornyezeti valtozo a .env.local fajlban: $v"
    }
}
if (-not $SkipUpload -and [string]::IsNullOrWhiteSpace($env:R2_ENDPOINT) -and [string]::IsNullOrWhiteSpace($env:R2_ACCOUNT_ID)) {
    throw "Add meg az R2_ENDPOINT vagy az R2_ACCOUNT_ID erteket a .env.local fajlban."
}

$keyPath = $env:TAURI_SIGNING_PRIVATE_KEY_PATH
if (-not $SkipWindows -and -not (Test-Path $keyPath)) {
    throw "Nem talalhato a Tauri alairo privat kulcs: $keyPath"
}

if (-not $SkipAndroid) {
    if (-not (Test-Path $env:ANDROID_KEYSTORE_PATH)) {
        throw "Nem talalhato az Android alairo keystore: $($env:ANDROID_KEYSTORE_PATH)"
    }
    if (-not [string]::IsNullOrWhiteSpace($env:JAVA_HOME) -and (Test-Path (Join-Path $env:JAVA_HOME "bin\java.exe"))) {
        $javaBin = Join-Path $env:JAVA_HOME "bin"
        if (-not ($env:PATH.Split(";") -contains $javaBin)) {
            $env:PATH = "$javaBin;$env:PATH"
        }
    }
}

if (-not $SkipGit -and -not $AllowDirty) {
    $dirty = git status --porcelain
    if ($dirty) {
        throw "A git munkakonyvtar nem tiszta. Commitolj vagy hasznald a -AllowDirty kapcsolot."
    }
}

if (-not $SkipVerify) {
    $verifyScript = Join-Path $PSScriptRoot "verify.ps1"
    if (Test-Path $verifyScript) {
        Write-Host "Pre-release ellenorzes futtatasa (verify.ps1)..." -ForegroundColor Cyan
        & $verifyScript -SkipAndroid:$SkipAndroid
        if ($LASTEXITCODE -ne 0) {
            throw "Pre-release ellenorzes (verify.ps1) sikertelen."
        }
    }
}

$cargoTomlPath = Join-Path $RepoRoot "src-tauri\Cargo.toml"
$cargoToml = Get-Content -Path $cargoTomlPath -Raw -Encoding UTF8
$verMatch = [regex]::Match($cargoToml, '(?m)^version\s*=\s*"(\d+)\.(\d+)\.(\d+)"')
if (-not $verMatch.Success) {
    throw "Nem sikerult kiolvasni a verzioszamot a src-tauri/Cargo.toml fajlbol."
}

$maj = [int]$verMatch.Groups[1].Value
$min = [int]$verMatch.Groups[2].Value
$pat = [int]$verMatch.Groups[3].Value
$oldVersion = "$maj.$min.$pat"

switch ($Bump) {
    "none"  { $newVersion = $oldVersion }
    "patch" { $newVersion = "$maj.$min.$($pat + 1)" }
    "minor" { $newVersion = "$maj.$($min + 1).0" }
    "major" { $newVersion = "$($maj + 1).0.0" }
}

Write-Host "Kiadasi verzio: v$oldVersion -> v$newVersion (Bump: $Bump)" -ForegroundColor Green

$changelogJsonPath = Join-Path $RepoRoot "CHANGELOG.json"
$changelogMdPath = Join-Path $RepoRoot "CHANGELOG.md"
$changelogDoc = Get-Content -Path $changelogJsonPath -Raw -Encoding UTF8 | ConvertFrom-Json

$existingEntry = $changelogDoc.releases | Where-Object { $_.version -eq $newVersion } | Select-Object -First 1
$useExistingEntry = $false
if ($Bump -eq "none" -and $existingEntry -and (-not $HuNotes) -and (-not $EnNotes)) {
    if ($UseExistingChangelog) {
        $useExistingEntry = $true
    } else {
        $ans = Read-Host "A CHANGELOG.json mar tartalmaz bejegyzest a v$newVersion verziohoz. Hasznaljuk ezt? (I/n)"
        if ([string]::IsNullOrWhiteSpace($ans) -or $ans -match '^(i|igen|y|yes)$') {
            $useExistingEntry = $true
        }
    }
}

if (-not $useExistingEntry) {
    if (-not $HuNotes -or $HuNotes.Count -eq 0) {
        $HuNotes = Read-NotesInteractive "Magyar changelog pontok (v$newVersion):"
    }
    if (-not $EnNotes -or $EnNotes.Count -eq 0) {
        $EnNotes = Read-NotesInteractive "Angol changelog pontok (v$newVersion):"
    }
}

$pubDate = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")
$installerFile = "epg-viewer_${newVersion}_x64-setup.exe"

if ($Bump -ne "none") {
    $verRegex = [regex]::new('(?m)^version\s*=\s*"\d+\.\d+\.\d+"')
    $updatedCargoToml = $verRegex.Replace($cargoToml, "version = `"$newVersion`"", 1)
    Write-Utf8NoBom -Path $cargoTomlPath -Content $updatedCargoToml
    cargo update -p epg-viewer --manifest-path (Join-Path $RepoRoot "src-tauri\Cargo.toml") --offline
    if ($LASTEXITCODE -ne 0) {
        throw "Cargo.lock frissites sikertelen."
    }
}

if (-not $useExistingEntry) {
    $newEntry = [PSCustomObject]@{
        version       = $newVersion
        pubDate       = $pubDate
        installerFile = $installerFile
        sizeBytes     = 0
        sha256        = ""
        changelog     = [PSCustomObject]@{
            hu = [string[]]@($HuNotes)
            en = [string[]]@($EnNotes)
        }
    }
    $filtered = @($changelogDoc.releases | Where-Object { $_.version -ne $newVersion })
    $changelogDoc.latestVersion = $newVersion
    $changelogDoc.releases = @($newEntry) + $filtered
} else {
    $existingEntry.pubDate = $pubDate
    $existingEntry.installerFile = $installerFile
    $changelogDoc.latestVersion = $newVersion
}

Write-Utf8NoBom -Path $changelogJsonPath -Content (($changelogDoc | ConvertTo-Json -Depth 10) + "`n")
Write-Utf8NoBom -Path $changelogMdPath -Content (Render-ChangelogMarkdown $changelogDoc)

$bundleDir = Join-Path $RepoRoot "src-tauri\target\release\bundle\nsis"
$exePath = Join-Path $bundleDir $installerFile
$sigPath = "$exePath.sig"
$sizeBytes = 0
$sha256 = ""
$signature = ""

if (-not $SkipWindows) {
    Write-Host "Alairt Tauri build inditasa..." -ForegroundColor Cyan
    $env:TAURI_SIGNING_PRIVATE_KEY = [System.IO.File]::ReadAllText($keyPath)
    try {
        cargo tauri build
        if ($LASTEXITCODE -ne 0) {
            throw "cargo tauri build sikertelen."
        }
    } finally {
        Remove-Item Env:TAURI_SIGNING_PRIVATE_KEY -ErrorAction SilentlyContinue
    }

    if (-not (Test-Path $exePath)) {
        $productExePath = Join-Path $bundleDir "EPG Viewer_${newVersion}_x64-setup.exe"
        $productSigPath = "$productExePath.sig"
        if (Test-Path $productExePath) {
            Write-Host "NSIS telepito atnevezese kanonikus nevre: $installerFile" -ForegroundColor Cyan
            Move-Item -Path $productExePath -Destination $exePath -Force
            if (Test-Path $productSigPath) {
                Move-Item -Path $productSigPath -Destination $sigPath -Force
            }
        }
    }

    if (-not (Test-Path $exePath)) {
        throw "Nem talalhato a leforditott telepito: $exePath"
    }
    if (-not (Test-Path $sigPath)) {
        throw "Nem talalhato az alairas fajl: $sigPath"
    }

    $sizeBytes = (Get-Item $exePath).Length
    $sha256 = (Get-FileHash -Path $exePath -Algorithm SHA256).Hash.ToLowerInvariant()
    $signature = (Get-Content -Path $sigPath -Raw -Encoding UTF8).Trim()
}

function Verify-SignedReleaseApk {
    param(
        [Parameter(Mandatory = $true)]
        [string]$ApkPath,
        [string]$Label = "APK"
    )
    if (-not (Test-Path $ApkPath)) {
        throw "Nem talalhato a leforditott es alairt Android $Label`: $ApkPath"
    }
    if (-not [string]::IsNullOrWhiteSpace($env:ANDROID_HOME) -and (Test-Path (Join-Path $env:ANDROID_HOME "build-tools"))) {
        $apksignerObj = Get-ChildItem (Join-Path $env:ANDROID_HOME "build-tools") -Recurse -Filter "apksigner.bat" -ErrorAction SilentlyContinue |
            Sort-Object FullName -Descending |
            Select-Object -First 1
        if ($apksignerObj) {
            Write-Host "Android $Label alairas ellenorzese..." -ForegroundColor Cyan
            $prevEap = $ErrorActionPreference
            $ErrorActionPreference = "Continue"
            try {
                $verifyOut = (& $apksignerObj.FullName verify --print-certs $ApkPath 2>&1) | Out-String
                $verifyExit = $LASTEXITCODE
            } finally {
                $ErrorActionPreference = $prevEap
            }
            if ($verifyExit -ne 0) {
                throw "Az Android $Label alairas-ellenorzese sikertelen:`n$verifyOut"
            }
            if ($verifyOut -match 'CN=Android Debug') {
                throw "A keszult $Label debug kulccsal lett alairva! Ellenorizd az ANDROID_KEYSTORE_* beallitasokat."
            }
        }
    }
}

$targetEntry = $changelogDoc.releases | Where-Object { $_.version -eq $newVersion } | Select-Object -First 1
if (-not $SkipWindows) {
    $targetEntry.sizeBytes = $sizeBytes
    $targetEntry.sha256 = $sha256
}

function Sign-ApkWithMinisign {
    param(
        [Parameter(Mandatory = $true)]
        [string]$ApkPath,
        [Parameter(Mandatory = $true)]
        [string]$KeyPath
    )
    if (-not (Test-Path $KeyPath)) {
        return ""
    }
    $sigPath = "$ApkPath.sig"
    $legacySigPath = "$ApkPath.minisig"
    if (Test-Path $sigPath) { Remove-Item $sigPath -Force }
    if (Test-Path $legacySigPath) { Remove-Item $legacySigPath -Force }
    Remove-Item Env:TAURI_SIGNING_PRIVATE_KEY -ErrorAction SilentlyContinue
    try {
        cargo tauri signer sign -f $KeyPath $ApkPath | Out-Null
        $actualSigPath = if (Test-Path $sigPath) { $sigPath } elseif (Test-Path $legacySigPath) { $legacySigPath } else { $null }
        if ($LASTEXITCODE -ne 0 -or -not $actualSigPath) {
            throw "Minisign alairas sikertelen az APK-ra: $ApkPath"
        }
        $sigContent = (Get-Content -Path $actualSigPath -Raw -Encoding UTF8).Trim()
        Remove-Item $actualSigPath -Force -ErrorAction SilentlyContinue
        if ([string]::IsNullOrWhiteSpace($sigContent)) {
            throw "Ures Minisign alairas az APK-ra: $ApkPath"
        }
        return $sigContent
    } finally {
        Remove-Item Env:TAURI_SIGNING_PRIVATE_KEY -ErrorAction SilentlyContinue
    }
}

$universalApkPath = $null
$universalApkFile = $null
$universalApkSizeBytes = 0
$universalApkSha256 = ""
$universalApkSignature = ""

$arm64ApkPath = $null
$arm64ApkFile = $null
$arm64ApkSizeBytes = 0
$arm64ApkSha256 = ""
$arm64ApkSignature = ""

if (-not $SkipAndroid) {
    $universalApkFile = "epg-viewer-${newVersion}-universal-release.apk"
    $arm64ApkFile = "epg-viewer-${newVersion}-arm64-release.apk"

    $universalApkPath = Join-Path $RepoRoot "src-tauri\gen\android\app\build\outputs\apk\universal\release\app-universal-release.apk"
    $arm64ApkPath = Join-Path $RepoRoot "src-tauri\gen\android\app\build\outputs\apk\arm64\release\app-arm64-release.apk"

    if (Test-Path $universalApkPath) { Remove-Item $universalApkPath -Force }
    if (Test-Path $arm64ApkPath) { Remove-Item $arm64ApkPath -Force }

    Write-Host "Alairt Android Universal APK build inditasa (arm64-v8a, armeabi-v7a, x86, x86_64)..." -ForegroundColor Cyan
    cargo tauri android build --apk
    if ($LASTEXITCODE -ne 0) {
        throw "cargo tauri android build (universal) sikertelen."
    }
    Verify-SignedReleaseApk -ApkPath $universalApkPath -Label "Universal APK"
    $universalApkSizeBytes = (Get-Item $universalApkPath).Length
    $universalApkSha256 = (Get-FileHash -Path $universalApkPath -Algorithm SHA256).Hash.ToLowerInvariant()
    if (-not [string]::IsNullOrWhiteSpace($keyPath) -and (Test-Path $keyPath)) {
        $universalApkSignature = Sign-ApkWithMinisign -ApkPath $universalApkPath -KeyPath $keyPath
    }

    Write-Host "Alairt Android arm64-v8a APK build inditasa..." -ForegroundColor Cyan
    cargo tauri android build --apk --target aarch64 --split-per-abi
    if ($LASTEXITCODE -ne 0) {
        throw "cargo tauri android build (arm64-v8a) sikertelen."
    }
    Verify-SignedReleaseApk -ApkPath $arm64ApkPath -Label "arm64-v8a APK"
    $arm64ApkSizeBytes = (Get-Item $arm64ApkPath).Length
    $arm64ApkSha256 = (Get-FileHash -Path $arm64ApkPath -Algorithm SHA256).Hash.ToLowerInvariant()
    if (-not [string]::IsNullOrWhiteSpace($keyPath) -and (Test-Path $keyPath)) {
        $arm64ApkSignature = Sign-ApkWithMinisign -ApkPath $arm64ApkPath -KeyPath $keyPath
    }

    $androidAsset = [PSCustomObject]@{
        apkFile   = $universalApkFile
        sizeBytes = $universalApkSizeBytes
        sha256    = $universalApkSha256
        signature = $universalApkSignature
        arm64     = [PSCustomObject]@{
            apkFile   = $arm64ApkFile
            sizeBytes = $arm64ApkSizeBytes
            sha256    = $arm64ApkSha256
            signature = $arm64ApkSignature
        }
    }
    if ($targetEntry.PSObject.Properties["android"]) {
        $targetEntry.android = $androidAsset
    } else {
        $targetEntry | Add-Member -NotePropertyName "android" -NotePropertyValue $androidAsset
    }
}

Write-Utf8NoBom -Path $changelogJsonPath -Content (($changelogDoc | ConvertTo-Json -Depth 10) + "`n")

$baseUrl = if ([string]::IsNullOrWhiteSpace($env:UPDATE_BASE_URL)) { "" } else { $env:UPDATE_BASE_URL.TrimEnd("/") }

if (-not $SkipUpload) {
    $notesSummary = ($targetEntry.changelog.hu | ForEach-Object { "- $_" }) -join "`n"
    $tempLatestPath = $null
    if (-not $SkipWindows) {
        $latestManifest = [PSCustomObject]@{
            version   = $newVersion
            notes     = $notesSummary
            pub_date  = $pubDate
            platforms = [PSCustomObject]@{
                "windows-x86_64" = [PSCustomObject]@{
                    signature = $signature
                    url       = "$baseUrl/releases/$installerFile"
                }
            }
        }

        $tempLatestPath = Join-Path $env:TEMP "epg-viewer-latest-$newVersion.json"
        Write-Utf8NoBom -Path $tempLatestPath -Content (($latestManifest | ConvertTo-Json -Depth 10) + "`n")
    }

    try {
        Write-Host "Feltoltes Cloudflare R2-be..." -ForegroundColor Cyan
        $overwriteArgs = if ($AllowOverwrite) { @("--allow-overwrite") } else { @("--no-overwrite") }
        if (-not $SkipWindows) {
            node (Join-Path $RepoRoot "scripts\r2-upload.mjs") `
                --file $exePath `
                --key "releases/$installerFile" `
                --content-type "application/vnd.microsoft.portable-executable" `
                --cache-control "public, max-age=31536000, immutable" `
                @overwriteArgs
            if ($LASTEXITCODE -ne 0) { throw "Telepito feltoltese sikertelen." }
        }

        if (-not $SkipAndroid) {
            node (Join-Path $RepoRoot "scripts\r2-upload.mjs") `
                --file $arm64ApkPath `
                --key "releases/$arm64ApkFile" `
                --content-type "application/vnd.android.package-archive" `
                --cache-control "public, max-age=31536000, immutable" `
                @overwriteArgs
            if ($LASTEXITCODE -ne 0) { throw "Android arm64-v8a APK feltoltese sikertelen." }

            node (Join-Path $RepoRoot "scripts\r2-upload.mjs") `
                --file $universalApkPath `
                --key "releases/$universalApkFile" `
                --content-type "application/vnd.android.package-archive" `
                --cache-control "public, max-age=31536000, immutable" `
                @overwriteArgs
            if ($LASTEXITCODE -ne 0) { throw "Android Universal APK feltoltese sikertelen." }
        }

        node (Join-Path $RepoRoot "scripts\r2-upload.mjs") `
            --file $changelogJsonPath `
            --key "changelog.json" `
            --content-type "application/json; charset=utf-8" `
            --cache-control "public, max-age=300"
        if ($LASTEXITCODE -ne 0) { throw "changelog.json feltoltese sikertelen." }

        if ($tempLatestPath) {
            node (Join-Path $RepoRoot "scripts\r2-upload.mjs") `
                --file $tempLatestPath `
                --key "latest.json" `
                --content-type "application/json; charset=utf-8" `
                --cache-control "public, max-age=300"
            if ($LASTEXITCODE -ne 0) { throw "latest.json feltoltese sikertelen." }
        }
    } finally {
        if ($tempLatestPath) {
            Remove-Item $tempLatestPath -ErrorAction SilentlyContinue
        }
    }
} else {
    Write-Host "Cloudflare R2 feltoltes kihagyva (-SkipUpload)." -ForegroundColor Yellow
}

if (-not $SkipGit) {
    Write-Host "Git commit, tag es push..." -ForegroundColor Cyan
    git add src-tauri/Cargo.toml src-tauri/Cargo.lock CHANGELOG.json CHANGELOG.md
    $staged = git diff --cached --name-only
    if ($staged) {
        git commit -m "Release v$newVersion"
        if ($LASTEXITCODE -ne 0) { throw "Git commit sikertelen." }
    }

    $tagName = "v$newVersion"
    $existingTag = git tag -l $tagName
    if (-not $existingTag) {
        git tag $tagName
        if ($LASTEXITCODE -ne 0) { throw "Git tag letrehozasa sikertelen." }
    }

    $branch = (git rev-parse --abbrev-ref HEAD).Trim()
    git push origin $branch --tags
    if ($LASTEXITCODE -ne 0) { throw "Git push sikertelen." }

    if (-not $SkipGitHubRelease -and -not [string]::IsNullOrWhiteSpace($env:GITHUB_TOKEN)) {
        Write-Host "Szoveges GitHub Release letrehozasa..." -ForegroundColor Cyan
        $huList = ($targetEntry.changelog.hu | ForEach-Object { "- $_" }) -join "`n"
        $enList = ($targetEntry.changelog.en | ForEach-Object { "- $_" }) -join "`n"
        $sections = @()
        if (-not $SkipWindows) {
            $downloadUrl = "$baseUrl/releases/$installerFile"
            $sizeMb = [Math]::Round($sizeBytes / 1MB, 2)
            $sections += @"
### Windows (x64)
- **Telep$([char]0x00ED)t$([char]0x0151) / Installer:** [$installerFile]($downloadUrl) ($sizeMb MB)
- **SHA-256:** ``$sha256``
"@
        }
        if (-not $SkipAndroid) {
            $arm64DownloadUrl = "$baseUrl/releases/$arm64ApkFile"
            $arm64SizeMb = [Math]::Round($arm64ApkSizeBytes / 1MB, 2)
            $universalDownloadUrl = "$baseUrl/releases/$universalApkFile"
            $universalSizeMb = [Math]::Round($universalApkSizeBytes / 1MB, 2)
            $sections += @"
### Android
- **APK (arm64-v8a $([char]0x2014) aj$([char]0x00E1)nlott / recommended):** [$arm64ApkFile]($arm64DownloadUrl) ($arm64SizeMb MB)
  - **SHA-256:** ``$arm64ApkSha256``
- **APK (Universal):** [$universalApkFile]($universalDownloadUrl) ($universalSizeMb MB)
  - **SHA-256:** ``$universalApkSha256``
"@
        }
        $downloadSection = "## Let$([char]0x00F6)lt$([char]0x00E9)s / Download`n`n" + ($sections -join "`n`n")

        $releaseBody = @"
$downloadSection

---

### V$([char]0x00E1)ltoz$([char]0x00E1)sok (Magyar)
$huList

### Changes (English)
$enList
"@

        $payload = @{
            tag_name   = $tagName
            name       = "EPG Viewer $tagName"
            body       = $releaseBody
            draft      = $false
            prerelease = $false
        } | ConvertTo-Json -Depth 5

        $headers = @{
            Authorization          = "Bearer $($env:GITHUB_TOKEN)"
            Accept                 = "application/vnd.github+json"
            "X-GitHub-Api-Version" = "2022-11-28"
            "User-Agent"           = "epg-viewer-release-script"
        }

        $ghResp = Invoke-RestMethod `
            -Method Post `
            -Uri "https://api.github.com/repos/norti/epg-viewer/releases" `
            -Headers $headers `
            -ContentType "application/json; charset=utf-8" `
            -Body ([System.Text.Encoding]::UTF8.GetBytes($payload))

        Write-Host "GitHub Release letrehozva: $($ghResp.html_url)" -ForegroundColor Green
    }
}

Write-Host ""
if ($SkipUpload) {
    Write-Host "Kesz! Helyi build v$newVersion elkeszult (R2 feltoltes kihagyva)." -ForegroundColor Green
    if (-not $SkipWindows) {
        Write-Host "  Windows telepito: $exePath"
        Write-Host "  Windows alairas:  $sigPath"
        Write-Host "  Windows SHA-256:  $sha256"
    }
    if (-not $SkipAndroid) {
        Write-Host "  Android arm64 APK:     $arm64ApkPath"
        Write-Host "  Android arm64 SHA-256: $arm64ApkSha256"
        Write-Host "  Android univ. APK:     $universalApkPath"
        Write-Host "  Android univ. SHA-256: $universalApkSha256"
    }
} else {
    Write-Host "Kesz! Kiadas v$newVersion sikeresen publikalva." -ForegroundColor Green
    if (-not $SkipWindows) {
        Write-Host "  Windows telepito URL: $baseUrl/releases/$installerFile"
        Write-Host "  Windows allando link: $baseUrl/download/latest"
        Write-Host "  Windows SHA-256:      $sha256"
    }
    if (-not $SkipAndroid) {
        Write-Host "  Android arm64 URL:        $baseUrl/releases/$arm64ApkFile"
        Write-Host "  Android arm64 allando:    $baseUrl/download/latest/android/arm64"
        Write-Host "  Android arm64 SHA-256:    $arm64ApkSha256"
        Write-Host "  Android universal URL:    $baseUrl/releases/$universalApkFile"
        Write-Host "  Android universal allando:$baseUrl/download/latest/android"
        Write-Host "  Android universal SHA-256:$universalApkSha256"
    }
}
