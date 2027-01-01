$ErrorActionPreference = "Stop"

$ProjectRoot = Split-Path -Parent $PSScriptRoot
$DistRoot    = Join-Path $ProjectRoot "dist"
$BundleDir   = Join-Path $DistRoot "9Router-Portable"
$RuntimeDir  = Join-Path $BundleDir "runtime"
$ZipPath     = Join-Path $DistRoot "9Router-Portable.zip"
$IssPath     = Join-Path $ProjectRoot "installer\9Router-Setup.iss"

# Stop running instances so target exe & 9router node_modules files are unlocked
Stop-Process -Name "9router-desktop" -Force -ErrorAction SilentlyContinue
Get-CimInstance Win32_Process -Filter "Name='node.exe'" -ErrorAction SilentlyContinue |
    Where-Object { $_.CommandLine -like "*9router*" } |
    ForEach-Object { taskkill /PID $_.ProcessId /T /F 2>$null | Out-Null }
Start-Sleep -Milliseconds 700

Write-Host "==> 1. Updating 9router to latest version (npm i -g 9router@latest --prefer-online)..."
npm i -g 9router@latest --prefer-online
if ($LASTEXITCODE -ne 0) {
    throw "Gagal update 9router via npm (exit code $LASTEXITCODE)"
}
$NineRouterVersion = (node -p "require((require('child_process').execSync('npm root -g').toString().trim()) + '/9router/package.json').version").Trim()
Write-Host "    Bundling 9router v$NineRouterVersion"

Write-Host "==> 2. Building optimized release binary (with embedded logo)..."
Push-Location $ProjectRoot
try {
    cargo build --release
} finally {
    Pop-Location
}

$ExeSrc = Join-Path $ProjectRoot "target\release\9router-desktop.exe"
if (-not (Test-Path $ExeSrc)) {
    throw "Release binary tidak ditemukan: $ExeSrc"
}

Write-Host "==> 3. Preparing clean bundle folder: $BundleDir"
if (Test-Path $BundleDir) { Remove-Item $BundleDir -Recurse -Force }
if (Test-Path $ZipPath)   { Remove-Item $ZipPath -Force }
New-Item -ItemType Directory -Path $RuntimeDir -Force | Out-Null

# Copy standalone Rust executable (now with embedded Windows icon resource!)
Copy-Item $ExeSrc -Destination (Join-Path $BundleDir "9router-desktop.exe") -Force

# Locate local Node.js binary
$NodeSrc = (Get-Command node -ErrorAction Stop).Source
Write-Host "==> 4. Bundling Node.js runtime: $NodeSrc"
Copy-Item $NodeSrc -Destination (Join-Path $RuntimeDir "node.exe") -Force

# Locate global 9router package (freshly updated to latest!)
$NpmRoot = (npm root -g).Trim()
$NineRouterSrc = Join-Path $NpmRoot "9router"
if (-not (Test-Path (Join-Path $NineRouterSrc "cli.js"))) {
    throw "Paket global 9router tidak ditemukan di: $NineRouterSrc"
}

Write-Host "==> 5. Bundling 9router v$NineRouterVersion module (termasuk node_modules)..."
$NineRouterDst = Join-Path $RuntimeDir "9router"
Copy-Item $NineRouterSrc -Destination $NineRouterDst -Recurse -Force

# Bundle clean SQLite runtime dependencies (WITHOUT personal auth/db/logs/tunnel!)
$SqliteNmSrc = Join-Path $env:APPDATA "9router\runtime\node_modules"
if (Test-Path $SqliteNmSrc) {
    Write-Host "==> 6. Bundling offline SQLite runtime dependencies..."
    $SqliteNmDst = Join-Path $RuntimeDir "sqlite\node_modules"
    New-Item -ItemType Directory -Path (Split-Path -Parent $SqliteNmDst) -Force | Out-Null
    Copy-Item $SqliteNmSrc -Destination $SqliteNmDst -Recurse -Force
}

@"
9Router Portable v$NineRouterVersion (Standalone - Tinggal Klik)
=================================================================

Cara pakai:
1. Double-click `9router-desktop.exe`.
2. Tidak perlu install Node.js, npm, atau mengetik perintah terminal apa pun.
3. Untuk pengguna baru: silakan login / hubungkan provider sekali di dashboard.
4. Sesi (cookies, localStorage, IndexedDB, dan konfigurasi provider) tersimpan otomatis secara lokal:
   - Profil WebView & vault terenkripsi: %LOCALAPPDATA%\9router-desktop\
   - Data & konfigurasi server 9router: %APPDATA%\9router\
5. Endpoint API lokal (OpenAI-compatible) untuk Cursor / Cline / Claude Code / Codex:
   http://127.0.0.1:20128/v1
   (Bisa disalin langsung dari ikon system tray.)

Catatan:
- Folder `runtime\` wajib tetap berada di sebelah `9router-desktop.exe`.
- Jika ingin keluar sepenuhnya dan menghentikan server lokal, klik kanan ikon tray -> Keluar.
"@ | Set-Content -Path (Join-Path $BundleDir "CARA-PAKAI.txt") -Encoding UTF8

Write-Host "==> 7. Compressing portable ZIP: $ZipPath"
Compress-Archive -Path "$BundleDir\*" -DestinationPath $ZipPath -CompressionLevel Optimal -Force

# Locate Inno Setup 6 compiler (ISCC.exe) and compile Windows installer
$IsccCandidates = @(
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe",
    "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
    "C:\Program Files\Inno Setup 6\ISCC.exe"
)
$IsccPath = $IsccCandidates | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $IsccPath) {
    $cmd = Get-Command ISCC.exe -ErrorAction SilentlyContinue
    if ($cmd) { $IsccPath = $cmd.Source }
}

if ($IsccPath -and (Test-Path $IssPath)) {
    Write-Host "==> 8. Building Windows Installer with Inno Setup: $IsccPath"
    & $IsccPath "/DMyAppVersion=$NineRouterVersion" $IssPath
    if ($LASTEXITCODE -ne 0) {
        throw "Inno Setup compiler failed with exit code $LASTEXITCODE"
    }
} else {
    Write-Warning "ISCC.exe tidak ditemukan; melewati pembuatan installer."
}

$FolderSize = (Get-ChildItem $BundleDir -Recurse -File | Measure-Object Length -Sum).Sum / 1MB
$ZipSize    = (Get-Item $ZipPath).Length / 1MB
Write-Host ""
Write-Host ("DONE! 9router version: v{0}" -f $NineRouterVersion)
Write-Host ("DONE! Portable folder: {0} ({1:N2} MB)" -f $BundleDir, $FolderSize)
Write-Host ("DONE! Portable ZIP:    {0} ({1:N2} MB)" -f $ZipPath, $ZipSize)

$SetupExe = Join-Path $DistRoot "9Router-Setup.exe"
if (Test-Path $SetupExe) {
    $SetupSize = (Get-Item $SetupExe).Length / 1MB
    Write-Host ("DONE! Installer EXE:   {0} ({1:N2} MB)" -f $SetupExe, $SetupSize)
}
