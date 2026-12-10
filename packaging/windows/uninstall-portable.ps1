# AetherCut Studio — Clean Per-User Uninstaller (keeps user projects/data in %LOCALAPPDATA%\AetherCut)
# Safely derives InstallDir from its own location and removes only known AetherCut artifacts.

$ErrorActionPreference = "Stop"
$InstallDir = (Resolve-Path (Split-Path -Parent $MyInvocation.MyCommand.Path)).Path
$ExePath = Join-Path $InstallDir "aethercut.exe"

Write-Host "Deinstalliere AetherCut Studio aus: $InstallDir" -ForegroundColor Cyan

# Ensure no running aethercut.exe from this directory locks binaries
$Running = Get-Process -Name "aethercut" -ErrorAction SilentlyContinue | Where-Object {
    try { $_.Path -ieq $ExePath } catch { $false }
}
if ($Running) {
    Write-Host "Beende laufende AetherCut-Instanz..." -ForegroundColor Yellow
    $Running | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 600
    $StillRunning = Get-Process -Name "aethercut" -ErrorAction SilentlyContinue | Where-Object {
        try { $_.Path -ieq $ExePath } catch { $false }
    }
    if ($StillRunning) {
        Write-Error "aethercut.exe laeuft noch und konnte nicht beendet werden. Bitte zuerst schliessen und erneut versuchen."
        exit 1
    }
}

# Remove Start Menu & Desktop shortcuts
$StartMenuDir = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\AetherCut Studio"
if (Test-Path $StartMenuDir) { Remove-Item -Recurse -Force $StartMenuDir -ErrorAction SilentlyContinue }

$DesktopLink = Join-Path ([Environment]::GetFolderPath("Desktop")) "AetherCut Studio.lnk"
if (Test-Path $DesktopLink) { Remove-Item -Force $DesktopLink -ErrorAction SilentlyContinue }

# Remove ONLY known AetherCut files/subdirectories (never blindly wipe unrelated user files!)
$KnownFiles = @(
    "aethercut.exe",
    "aethercut.ico",
    "AetherCut Studio.cmd",
    "LICENSE.txt",
    "THIRD_PARTY_LICENSES.txt",
    "install-portable.ps1"
)
foreach ($f in $KnownFiles) {
    $p = Join-Path $InstallDir $f
    if (Test-Path $p) { Remove-Item -Force $p }
}

foreach ($pattern in @("avcodec-*.dll", "avdevice-*.dll", "avfilter-*.dll", "avformat-*.dll", "avutil-*.dll", "swresample-*.dll", "swscale-*.dll", "vcruntime140*.dll")) {
    Get-ChildItem -Path $InstallDir -Filter $pattern -File -ErrorAction SilentlyContinue | ForEach-Object {
        Remove-Item -Force $_.FullName
    }
}

$WebDir = Join-Path $InstallDir "web-inspector"
if (Test-Path $WebDir) { Remove-Item -Recurse -Force $WebDir }

# Remove self (uninstall-portable.ps1) and directory ONLY if completely empty
$SelfScript = Join-Path $InstallDir "uninstall-portable.ps1"
if (Test-Path $SelfScript) { Remove-Item -Force $SelfScript -ErrorAction SilentlyContinue }

$Remaining = Get-ChildItem -Path $InstallDir -Force -ErrorAction SilentlyContinue
if (-not $Remaining -or $Remaining.Count -eq 0) {
    Remove-Item -Force $InstallDir -ErrorAction SilentlyContinue
}

# Remove Uninstall registry key only after app binaries are cleanly removed
$RegPath = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\AetherCutStudio"
if (Test-Path $RegPath) { Remove-Item -Recurse -Force $RegPath -ErrorAction SilentlyContinue }

Write-Host "AetherCut Studio wurde deinstalliert. Deine Projekte unter $env:LOCALAPPDATA\AetherCut bleiben erhalten." -ForegroundColor Green
