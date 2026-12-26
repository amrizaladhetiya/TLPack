param(
    [string]$Version = "1.0.0",
    [string]$BinaryPath = ""
)

$ErrorActionPreference = "Stop"

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
if ([string]::IsNullOrWhiteSpace($BinaryPath)) {
    $BinaryPath = Join-Path $RepoRoot "target\release\win-overlay.exe"
}
if (-not (Test-Path $BinaryPath)) {
    throw "Release binary not found at: $BinaryPath. Run 'cargo build --release --workspace' first."
}

$DistDir = Join-Path $RepoRoot "dist"
$PortableStage = Join-Path $DistDir "portable_stage"
$PortableZip = Join-Path $DistDir ("TLPack-v{0}-portable.zip" -f $Version)
$SetupExe = Join-Path $DistDir ("TLPack-Setup-v{0}.exe" -f $Version)

New-Item -ItemType Directory -Force -Path $DistDir | Out-Null
if (Test-Path $PortableStage) {
    Remove-Item -Recurse -Force $PortableStage
}
New-Item -ItemType Directory -Force -Path $PortableStage | Out-Null

# 1. Stage & compress Portable ZIP (contains portable.flag so config.json & tlpack.log stay beside TLPack.exe)
Copy-Item -Path $BinaryPath -Destination (Join-Path $PortableStage "TLPack.exe") -Force
Copy-Item -Path (Join-Path $RepoRoot "LICENSE") -Destination (Join-Path $PortableStage "LICENSE") -Force
Copy-Item -Path (Join-Path $RepoRoot "config.example.json") -Destination (Join-Path $PortableStage "config.example.json") -Force
Set-Content -Path (Join-Path $PortableStage "portable.flag") -Value "Portable mode enabled: TLPack stores config.json and tlpack.log in this folder." -Encoding UTF8

$PortableReadme = @"
TLPack v$Version (Portable Windows Edition)
===========================================

Cara Pakai (30 Detik):
1. Klik ganda TLPack.exe untuk membuka Dashboard Dark Mode.
2. Tekan Alt + T untuk scan & terjemahkan layar secara instan (Inggris -> Indonesia).
   - Untuk menutup terjemahan: klik kiri/kanan di area kosong luar kotak, tekan Esc, atau tekan Alt + T lagi.
3. Tekan Alt + M untuk menyalakan Auto Manga Mode (otomatis terjemah tiap berhenti scroll).
4. Tekan Alt + R (atau Alt + Q jika Alt + R dipakai NVIDIA Overlay) untuk pilih area tertentu.
5. Untuk terjemahan paling luwes/gaul (gratis): pilih AI Groq atau AI Gemini di Dashboard -> klik Ambil Key Gratis -> Tempel API Key.

Catatan Mode Portable:
- File 'portable.flag' di folder ini membuat config.json dan tlpack.log disimpan langsung di folder ini.
- Untuk game, gunakan mode Borderless Windowed agar overlay tampil di atas game.
- Jika muncul peringatan biru Windows SmartScreen: klik "More info" -> "Run anyway".
"@
Set-Content -Path (Join-Path $PortableStage "README-PORTABLE.txt") -Value $PortableReadme -Encoding UTF8

if (Test-Path $PortableZip) {
    Remove-Item -Force $PortableZip
}
Compress-Archive -Path (Join-Path $PortableStage "*") -DestinationPath $PortableZip -CompressionLevel Optimal
Remove-Item -Recurse -Force $PortableStage
Write-Host ("Created Portable ZIP: {0} ({1:N2} MB)" -f $PortableZip, ((Get-Item $PortableZip).Length / 1MB))

# 2. Build Inno Setup Installer if ISCC.exe is installed
$IsccCandidates = @(
    (Get-Command iscc -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source -ErrorAction SilentlyContinue),
    "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
    "C:\Program Files\Inno Setup 6\ISCC.exe",
    (Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe")
) | Where-Object { $_ -and (Test-Path $_) }

$IsccPath = $IsccCandidates | Select-Object -First 1
if ($IsccPath) {
    Write-Host "Building Inno Setup Installer via: $IsccPath"
    $IssFile = Join-Path $PSScriptRoot "tlpack.iss"
    & $IsccPath "/DAppVersion=$Version" "/DBinaryPath=$BinaryPath" $IssFile
    if ($LASTEXITCODE -ne 0) {
        throw "ISCC.exe failed with exit code $LASTEXITCODE"
    }
    if (Test-Path $SetupExe) {
        Write-Host ("Created Installer EXE: {0} ({1:N2} MB)" -f $SetupExe, ((Get-Item $SetupExe).Length / 1MB))
    }
} else {
    Write-Warning "Inno Setup 6 (ISCC.exe) not found locally. Install via 'winget install JRSoftware.InnoSetup' or let GitHub Actions build TLPack-Setup-v$Version.exe automatically."
}

# 3. Generate SHA256SUMS.txt for release transparency
$Artifacts = @()
if (Test-Path $SetupExe) { $Artifacts += $SetupExe }
if (Test-Path $PortableZip) { $Artifacts += $PortableZip }

$SumLines = @()
foreach ($Art in $Artifacts) {
    $Hash = (Get-FileHash -Path $Art -Algorithm SHA256).Hash.ToLowerInvariant()
    $Name = Split-Path -Leaf $Art
    $SumLines += "$Hash  $Name"
}
$SumsPath = Join-Path $DistDir "SHA256SUMS.txt"
Set-Content -Path $SumsPath -Value $SumLines -Encoding UTF8
Write-Host "Wrote checksums: $SumsPath"
Get-Content $SumsPath
