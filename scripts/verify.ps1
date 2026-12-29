param(
    [switch]$SkipAndroid
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$RepoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $RepoRoot

Write-Host "=== 1. UTF-8 (No BOM) ellenorzes ===" -ForegroundColor Cyan
$checkExtensions = @(".rs", ".js", ".mjs", ".css", ".html", ".lng", ".json", ".md", ".kt", ".ps1")
$scanDirs = @("public", "src-tauri\src", "src-tauri\plugins", "scripts", "cloudflare-worker")
$bomErrors = @()

foreach ($dir in $scanDirs) {
    $fullDir = Join-Path $RepoRoot $dir
    if (-not (Test-Path $fullDir)) { continue }
    $files = Get-ChildItem -Path $fullDir -Recurse -File | Where-Object {
        $checkExtensions -contains $_.Extension.ToLowerInvariant() -and
        $_.FullName -notmatch '\\target\\' -and
        $_.FullName -notmatch '\\node_modules\\'
    }
    foreach ($f in $files) {
        $bytes = [System.IO.File]::ReadAllBytes($f.FullName)
        if ($bytes.Length -ge 3 -and $bytes[0] -eq 0xEF -and $bytes[1] -eq 0xBB -and $bytes[2] -eq 0xBF) {
            $bomErrors += $f.FullName
        }
    }
}
foreach ($rootDoc in @("README.md", "README.hu.md", "PRIVACY_POLICY.md", "CHANGELOG.md", "CHANGELOG.json", "eslint.config.mjs")) {
    $fullDoc = Join-Path $RepoRoot $rootDoc
    if (Test-Path $fullDoc) {
        $bytes = [System.IO.File]::ReadAllBytes($fullDoc)
        if ($bytes.Length -ge 3 -and $bytes[0] -eq 0xEF -and $bytes[1] -eq 0xBB -and $bytes[2] -eq 0xBF) {
            $bomErrors += $fullDoc
        }
    }
}
if ($bomErrors.Count -gt 0) {
    throw ("UTF-8 BOM talalhato a kovetkezo fajlokban:`n" + ($bomErrors -join "`n"))
}
Write-Host "UTF-8 (No BOM) rendben." -ForegroundColor Green

Write-Host "=== 2. Cargo test ===" -ForegroundColor Cyan
cargo test --manifest-path src-tauri\Cargo.toml
if ($LASTEXITCODE -ne 0) { throw "cargo test sikertelen." }

Write-Host "=== 3. Cargo clippy ===" -ForegroundColor Cyan
cargo clippy --manifest-path src-tauri\Cargo.toml --all-targets
if ($LASTEXITCODE -ne 0) { throw "cargo clippy sikertelen." }

if (-not $SkipAndroid) {
    Write-Host "=== 4. Android Rust target check (aarch64-linux-android) ===" -ForegroundColor Cyan
    $ndkRoot = $env:NDK_HOME
    if ([string]::IsNullOrWhiteSpace($ndkRoot) -and -not [string]::IsNullOrWhiteSpace($env:ANDROID_NDK_HOME)) {
        $ndkRoot = $env:ANDROID_NDK_HOME
    }
    if ([string]::IsNullOrWhiteSpace($ndkRoot)) {
        $ndkBase = Join-Path $env:LOCALAPPDATA "Android\Sdk\ndk"
        if (Test-Path $ndkBase) {
            $latestNdk = Get-ChildItem -Path $ndkBase -Directory | Sort-Object Name -Descending | Select-Object -First 1
            if ($latestNdk) { $ndkRoot = $latestNdk.FullName }
        }
    }
    if ([string]::IsNullOrWhiteSpace($ndkRoot) -or -not (Test-Path $ndkRoot)) {
        throw "Nem talalhato Android NDK (NDK_HOME). Futtasd -SkipAndroid kapcsoloval, ha csak asztali ellenorzest szeretnel."
    }
    $ndkBin = Join-Path $ndkRoot "toolchains\llvm\prebuilt\windows-x86_64\bin"
    $ccPath = Join-Path $ndkBin "aarch64-linux-android26-clang.cmd"
    $arPath = Join-Path $ndkBin "llvm-ar.exe"
    if (-not (Test-Path $ccPath)) {
        $fallbackClang = Get-ChildItem -Path $ndkBin -Filter "aarch64-linux-android*-clang.cmd" | Sort-Object Name | Select-Object -First 1
        if (-not $fallbackClang) { throw "Nem talalhato aarch64-linux-android clang az NDK mappaban: $ndkBin" }
        $ccPath = $fallbackClang.FullName
    }
    $prevCc = [Environment]::GetEnvironmentVariable("CC_aarch64_linux_android", "Process")
    $prevAr = [Environment]::GetEnvironmentVariable("AR_aarch64_linux_android", "Process")
    try {
        $env:CC_aarch64_linux_android = $ccPath
        if (Test-Path $arPath) { $env:AR_aarch64_linux_android = $arPath }
        cargo check --manifest-path src-tauri\Cargo.toml --target aarch64-linux-android
        if ($LASTEXITCODE -ne 0) { throw "Android cargo check sikertelen." }
    } finally {
        if ($null -eq $prevCc) { Remove-Item Env:CC_aarch64_linux_android -ErrorAction SilentlyContinue } else { $env:CC_aarch64_linux_android = $prevCc }
        if ($null -eq $prevAr) { Remove-Item Env:AR_aarch64_linux_android -ErrorAction SilentlyContinue } else { $env:AR_aarch64_linux_android = $prevAr }
    }
}

Write-Host "=== 5. Node.js tesztek (beleertve i18n paritas) ===" -ForegroundColor Cyan
$nodeTests = Get-ChildItem -Path public\javascript\tests\test-*.js | Sort-Object Name
foreach ($t in $nodeTests) {
    Write-Host "  -> $($t.Name)" -ForegroundColor DarkGray
    node $t.FullName
    if ($LASTEXITCODE -ne 0) { throw "Node.js teszt sikertelen: $($t.Name)" }
}

Write-Host "=== 6. ESLint ===" -ForegroundColor Cyan
eslint public/javascript
if ($LASTEXITCODE -ne 0) { throw "ESLint sikertelen." }

Write-Host ""
Write-Host "Minden ellenorzo kapu sikeresen lefutott!" -ForegroundColor Green
