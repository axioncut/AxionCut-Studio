# AetherCut Studio — Zero-Dependency Per-User Windows Installer (for Portable ZIP)
# Copies AetherCut Studio to %LOCALAPPDATA%\Programs\AetherCut Studio,
# creates Start Menu & Desktop shortcuts, and registers a clean Windows Uninstall entry.
param(
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA "Programs\AetherCut Studio"),
    [switch]$NoDesktopShortcut
)

$ErrorActionPreference = "Stop"
$AppVersion = "__VERSION__"
$SrcDir = (Resolve-Path (Split-Path -Parent $MyInvocation.MyCommand.Path)).Path

if (-not (Test-Path (Join-Path $SrcDir "aethercut.exe"))) {
    Write-Error "aethercut.exe nicht gefunden in: $SrcDir"
    exit 1
}

New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
$ResolvedInstallDir = (Resolve-Path $InstallDir).Path

if ($SrcDir.TrimEnd('\') -ieq $ResolvedInstallDir.TrimEnd('\')) {
    Write-Host "AetherCut Studio befindet sich bereits in: $ResolvedInstallDir (ueberspringe Kopieren)" -ForegroundColor Cyan
} else {
    Write-Host "Installiere AetherCut Studio v$AppVersion nach: $ResolvedInstallDir" -ForegroundColor Cyan
    Copy-Item -Path (Join-Path $SrcDir "*") -Destination $ResolvedInstallDir -Recurse -Force
}

$ExePath = Join-Path $ResolvedInstallDir "aethercut.exe"
$IconPath = Join-Path $ResolvedInstallDir "aethercut.ico"
$UninstPath = Join-Path $ResolvedInstallDir "uninstall-portable.ps1"

$WshShell = New-Object -ComObject WScript.Shell

# Start Menu shortcut
$StartMenuDir = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\AetherCut Studio"
New-Item -ItemType Directory -Force -Path $StartMenuDir | Out-Null
$SmLink = $WshShell.CreateShortcut((Join-Path $StartMenuDir "AetherCut Studio.lnk"))
$SmLink.TargetPath = $ExePath
$SmLink.Arguments = "launch"
$SmLink.WorkingDirectory = $ResolvedInstallDir
if (Test-Path $IconPath) { $SmLink.IconLocation = "$IconPath,0" }
$SmLink.Description = "AetherCut Studio Pro GPU Video Editor"
$SmLink.Save()

# Desktop shortcut
if (-not $NoDesktopShortcut) {
    $DesktopDir = [Environment]::GetFolderPath("Desktop")
    $DtLink = $WshShell.CreateShortcut((Join-Path $DesktopDir "AetherCut Studio.lnk"))
    $DtLink.TargetPath = $ExePath
    $DtLink.Arguments = "launch"
    $DtLink.WorkingDirectory = $ResolvedInstallDir
    if (Test-Path $IconPath) { $DtLink.IconLocation = "$IconPath,0" }
    $DtLink.Description = "AetherCut Studio Pro GPU Video Editor"
    $DtLink.Save()
}

# Windows Apps & Features Uninstall Registry Entry (HKCU — no admin required)
$RegPath = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\AetherCutStudio"
New-Item -Path $RegPath -Force | Out-Null
Set-ItemProperty -Path $RegPath -Name "DisplayName" -Value "AetherCut Studio"
Set-ItemProperty -Path $RegPath -Name "Publisher" -Value "AetherCut Studio"
Set-ItemProperty -Path $RegPath -Name "DisplayVersion" -Value $AppVersion
Set-ItemProperty -Path $RegPath -Name "InstallLocation" -Value $ResolvedInstallDir
if (Test-Path $IconPath) { Set-ItemProperty -Path $RegPath -Name "DisplayIcon" -Value $IconPath }
Set-ItemProperty -Path $RegPath -Name "UninstallString" -Value "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$UninstPath`""
Set-ItemProperty -Path $RegPath -Name "NoModify" -Value 1 -Type DWord
Set-ItemProperty -Path $RegPath -Name "NoRepair" -Value 1 -Type DWord

Write-Host "Installation abgeschlossen! Starte ueber Startmenue oder Desktop-Icon 'AetherCut Studio'." -ForegroundColor Green
