# AetherCut Studio — Windows Self-Contained Installer (.exe) & Portable (.zip) Packager
# Builds Release binary, bundles LGPL FFmpeg DLLs + MSVC CRT DLLs + Web-Inspector UI,
# verifies DLL closure via llvm-objdump, generates .ico, and packages Portable ZIP + Inno Setup 6 Wizard + SHA256SUMS.txt.
param(
    [string]$Version = "",
    [switch]$SkipBuild,
    [switch]$RequireInstaller
)

$ErrorActionPreference = "Stop"

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$env:PATH = "$RepoRoot\third_party\ffmpeg-lgpl\current\bin;$env:USERPROFILE\.cargo\bin;C:\Program Files\LLVM\bin;C:\Program Files\CMake\bin;" + $env:PATH
Set-Location $RepoRoot

if ([string]::IsNullOrWhiteSpace($Version)) {
    $CargoToml = Get-Content (Join-Path $RepoRoot "Cargo.toml") -Raw
    if ($CargoToml -match '(?ms)\[workspace\.package\].*?^\s*version\s*=\s*"([^"]+)"') {
        $Version = $Matches[1]
    } else {
        $Version = "0.1.0"
    }
}
if ($Version -notmatch '^[0-9A-Za-z._-]+$') {
    throw "Ungueltige Versionsnummer: '$Version' (erlaubt: 0-9, A-Z, a-z, ., _, -)"
}

Write-Host "=== AetherCut Studio Windows Packager v$Version ===" -ForegroundColor Cyan

# 1. LGPL License Audit (blocks GPL/nonfree FFmpeg builds!)
Write-Host "`n[1/7] LGPL-Audit..." -ForegroundColor Cyan
powershell -ExecutionPolicy Bypass -File (Join-Path $RepoRoot "scripts\audit-lgpl.ps1")
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

# 2. Generate App Icon (.ico & .png)
Write-Host "`n[2/7] Generiere Studio-Icons..." -ForegroundColor Cyan
$IconWorkDir = Join-Path $RepoRoot "dist\_icons"
New-Item -ItemType Directory -Force -Path $IconWorkDir | Out-Null
python (Join-Path $RepoRoot "packaging\gen-icon.py") $IconWorkDir
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

if (-not $SkipBuild) {
    # 3. Frontend Production Bundle
    Write-Host "`n[3/7] Baue Web-Inspector Production Bundle..." -ForegroundColor Cyan
    npm --prefix web-inspector run build
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    # 4. Rust Release Binary
    Write-Host "`n[4/7] Baue optimiertes Rust Release-Binary..." -ForegroundColor Cyan
    cargo build --release --bin aethercut
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
} else {
    Write-Host "`n[3-4/7] Ueberspringe Build (-SkipBuild aktiv)." -ForegroundColor Yellow
}

$ReleaseExe = Join-Path $RepoRoot "target\release\aethercut.exe"
$WebDistSrc = Join-Path $RepoRoot "web-inspector\dist"
$FfmpegBinDir = Join-Path $RepoRoot "third_party\ffmpeg-lgpl\current\bin"

if (-not (Test-Path $ReleaseExe)) { throw "Release-Binary fehlt: $ReleaseExe" }
if (-not (Test-Path (Join-Path $WebDistSrc "index.html"))) { throw "Web-Inspector Dist fehlt: $WebDistSrc" }

# 5. Stage Self-Contained Windows Distribution Folder
Write-Host "`n[5/7] Erstelle Self-Contained Staging-Ordner..." -ForegroundColor Cyan
$DistRoot = Join-Path $RepoRoot "dist"
$StageDir = Join-Path $DistRoot "AetherCut-win64"
if (Test-Path $StageDir) { Remove-Item -Recurse -Force $StageDir }
New-Item -ItemType Directory -Force -Path $StageDir | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $StageDir "web-inspector\dist") | Out-Null

Copy-Item $ReleaseExe (Join-Path $StageDir "aethercut.exe") -Force
Copy-Item (Join-Path $IconWorkDir "aethercut.ico") (Join-Path $StageDir "aethercut.ico") -Force
Copy-Item (Join-Path $RepoRoot "packaging\LICENSE.txt") (Join-Path $StageDir "LICENSE.txt") -Force
Copy-Item (Join-Path $RepoRoot "packaging\THIRD_PARTY_LICENSES.txt") (Join-Path $StageDir "THIRD_PARTY_LICENSES.txt") -Force
$InstallScriptText = (Get-Content (Join-Path $RepoRoot "packaging\windows\install-portable.ps1") -Raw).Replace("__VERSION__", $Version)
Set-Content -Path (Join-Path $StageDir "install-portable.ps1") -Value $InstallScriptText -Encoding UTF8
Copy-Item (Join-Path $RepoRoot "packaging\windows\uninstall-portable.ps1") (Join-Path $StageDir "uninstall-portable.ps1") -Force
Copy-Item (Join-Path $WebDistSrc "*") (Join-Path $StageDir "web-inspector\dist") -Recurse -Force

# Copy ONLY the required LGPL shared DLLs (never GPL builds)
$Dlls = Get-ChildItem $FfmpegBinDir -Filter "*.dll"
if ($Dlls.Count -eq 0) { throw "Keine FFmpeg LGPL DLLs gefunden in $FfmpegBinDir" }
foreach ($dll in $Dlls) {
    Copy-Item $dll.FullName (Join-Path $StageDir $dll.Name) -Force
}

# Bundle app-local official MSVC x64 CRT DLLs (vcruntime140.dll + vcruntime140_1.dll)
# so fresh Windows 10/11 machines without VC++ Redistributable installed can launch immediately.
$CrtSearchRoots = @(
    "C:\Program Files\Microsoft Visual Studio",
    "C:\Program Files (x86)\Microsoft Visual Studio"
)
$CrtDir = $null
foreach ($root in $CrtSearchRoots) {
    if (Test-Path $root) {
        $candidate = Get-ChildItem -Path $root -Directory -Recurse -Filter "Microsoft.VC*.CRT" -ErrorAction SilentlyContinue |
            Where-Object {
                $_.FullName -notmatch 'debug_nonredist' -and
                $_.FullName -match '\\x64\\' -and
                (Test-Path (Join-Path $_.FullName "vcruntime140.dll"))
            } |
            Sort-Object FullName -Descending |
            Select-Object -First 1
        if ($candidate) {
            $CrtDir = $candidate.FullName
            break
        }
    }
}
if (-not $CrtDir -and (Test-Path "C:\Windows\System32\vcruntime140.dll")) {
    $CrtDir = "C:\Windows\System32"
}
if (-not $CrtDir) {
    throw "MSVC x64 Redistributable CRT (vcruntime140.dll) nicht gefunden."
}
foreach ($crtDll in @("vcruntime140.dll", "vcruntime140_1.dll")) {
    $srcCrt = Join-Path $CrtDir $crtDll
    if (Test-Path $srcCrt) {
        Copy-Item $srcCrt (Join-Path $StageDir $crtDll) -Force
    } elseif ($crtDll -eq "vcruntime140.dll") {
        throw "Pflicht-CRT fehlt: $srcCrt"
    }
}
Write-Host "  Gebundelte MSVC CRT aus: $CrtDir" -ForegroundColor DarkGray

# Verify DLL dependency closure of staged aethercut.exe via llvm-objdump (if installed)
$Objdump = Get-Command "llvm-objdump.exe" -ErrorAction SilentlyContinue
if ($Objdump) {
    $SystemDllAllow = @(
        "kernel32.dll","user32.dll","gdi32.dll","advapi32.dll","shell32.dll","ole32.dll","oleaut32.dll",
        "ws2_32.dll","bcrypt.dll","bcryptprimitives.dll","ntdll.dll","crypt32.dll","secur32.dll",
        "iphlpapi.dll","userenv.dll","winmm.dll","shlwapi.dll","comdlg32.dll","dxgi.dll","d3d12.dll",
        "d3d11.dll","opengl32.dll","vulkan-1.dll","mfplat.dll","mfreadwrite.dll","mfuuid.dll",
        "propsys.dll","imm32.dll","dwmapi.dll","uxtheme.dll","cfgmgr32.dll","setupapi.dll","rpcrt4.dll",
        "powrprof.dll","version.dll","psapi.dll","ncrypt.dll","winhttp.dll","wininet.dll","dnsapi.dll",
        "msvcrt.dll","ucrtbase.dll"
    )
    $Imports = & $Objdump.Source -p (Join-Path $StageDir "aethercut.exe") |
        Select-String -Pattern 'DLL Name:\s+(\S+)' |
        ForEach-Object { $_.Matches[0].Groups[1].Value.ToLowerInvariant() } |
        Sort-Object -Unique
    $MissingDlls = @()
    foreach ($imp in $Imports) {
        if ($imp -like "api-ms-win-*" -or $imp -like "ext-ms-win-*") { continue }
        if ($SystemDllAllow -contains $imp) { continue }
        if (-not (Test-Path (Join-Path $StageDir $imp))) {
            $MissingDlls += $imp
        }
    }
    if ($MissingDlls.Count -gt 0) {
        throw "Fehlende nicht-systemeigene DLLs im Staging-Ordner: $($MissingDlls -join ', ')"
    }
    Write-Host "  DLL-Closure-Check (llvm-objdump): OK ($($Imports.Count) Imports verifiziert)" -ForegroundColor Green
}

# Diagnostic launcher batch file
$CmdLauncher = @"
@echo off
title AetherCut Studio
cd /d "%~dp0"
"%~dp0aethercut.exe" launch %*
if errorlevel 1 (
  echo.
  echo [AetherCut] Beendet mit Fehlercode %errorlevel%.
  pause
)
"@
Set-Content -Path (Join-Path $StageDir "AetherCut Studio.cmd") -Value $CmdLauncher -Encoding ASCII

# 6. Build Portable ZIP
Write-Host "`n[6/7] Erstelle Portable ZIP..." -ForegroundColor Cyan
$PortableZip = Join-Path $DistRoot "AetherCut-$Version-win64-portable.zip"
if (Test-Path $PortableZip) { Remove-Item -Force $PortableZip }
Compress-Archive -Path (Join-Path $StageDir "*") -DestinationPath $PortableZip -CompressionLevel Optimal

# 7. Build Windows Setup Wizard (.exe) via Inno Setup 6
Write-Host "`n[7/7] Erstelle Windows Setup-Installer (.exe) via Inno Setup 6..." -ForegroundColor Cyan
$IsccCandidates = @(
    (Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe"),
    "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
    "C:\Program Files\Inno Setup 6\ISCC.exe"
)
$Iscc = $IsccCandidates | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $Iscc) {
    $IsccCmd = Get-Command "ISCC.exe" -ErrorAction SilentlyContinue
    if ($IsccCmd) { $Iscc = $IsccCmd.Source }
}
$SetupExe = Join-Path $DistRoot "AetherCut-Setup-$Version-win64.exe"
if ($Iscc) {
    & $Iscc "/DMyAppVersion=$Version" "/DStagingDir=$StageDir" "/DOutputDir=$DistRoot" (Join-Path $RepoRoot "packaging\windows\aethercut.iss")
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
} elseif ($RequireInstaller) {
    throw "Inno Setup (ISCC.exe) nicht gefunden, aber -RequireInstaller wurde verlangt."
} else {
    Write-Warning "Inno Setup (ISCC.exe) nicht gefunden — nur Portable ZIP wurde erstellt. Installiere Inno Setup via: winget install JRSoftware.InnoSetup"
}

# Write SHA256SUMS.txt for all release artifacts
$Artifacts = @($PortableZip)
if (Test-Path $SetupExe) { $Artifacts += $SetupExe }
$SumLines = foreach ($a in $Artifacts) {
    $h = (Get-FileHash -Algorithm SHA256 -Path $a).Hash.ToLowerInvariant()
    "$h  $(Split-Path -Leaf $a)"
}
Set-Content -Path (Join-Path $DistRoot "SHA256SUMS.txt") -Value $SumLines -Encoding ASCII

Write-Host "`n=== PACKAGING ERFOLGREICH ===" -ForegroundColor Green
foreach ($a in $Artifacts) {
    $mb = [math]::Round((Get-Item $a).Length / 1MB, 2)
    Write-Host "  - $a ($mb MB)" -ForegroundColor Green
}
Write-Host "  - $(Join-Path $DistRoot 'SHA256SUMS.txt')" -ForegroundColor Green
