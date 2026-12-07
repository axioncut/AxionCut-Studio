param(
    [string]$FfmpegRoot = "$PSScriptRoot\..\third_party\ffmpeg-lgpl\current"
)

$ErrorActionPreference = "Stop"
$FfmpegRoot = [System.IO.Path]::GetFullPath($FfmpegRoot)
$FfmpegExe = Join-Path $FfmpegRoot "bin\ffmpeg.exe"

if (-not (Test-Path $FfmpegExe)) {
    throw "LGPL FFmpeg not found at $FfmpegExe. Run scripts/setup-ffmpeg-lgpl.ps1 first."
}

Write-Host "[Audit] Checking FFmpeg build configuration at $FfmpegExe ..." -ForegroundColor Cyan
$buildconf = (& $FfmpegExe -hide_banner -buildconf 2>&1) -join "`n"

$forbiddenFlags = @(
    "--enable-gpl",
    "--enable-nonfree",
    "--enable-libx264",
    "--enable-libx265",
    "--enable-libxvid",
    "--enable-libfdk-aac"
)

$violations = @()
foreach ($flag in $forbiddenFlags) {
    if ($buildconf -match [regex]::Escape($flag)) {
        $violations += "Forbidden build flag detected: $flag"
    }
}

# Check DLL directory for GPL libs
$dlls = Get-ChildItem -Path (Join-Path $FfmpegRoot "bin") -Filter "*.dll" | Select-Object -ExpandProperty Name
foreach ($dll in $dlls) {
    if ($dll -match "(x264|x265|xvid|fdk)") {
        $violations += "Forbidden GPL/nonfree DLL present: $dll"
    }
}

if ($violations.Count -gt 0) {
    foreach ($v in $violations) { Write-Error $v }
    exit 1
}

Write-Host "[Audit] Checking required LGPL DLLs & import libs..." -ForegroundColor Cyan
foreach ($req in @("avcodec.lib", "avformat.lib", "avutil.lib", "swresample.lib", "swscale.lib")) {
    if (-not (Test-Path (Join-Path $FfmpegRoot "lib\$req"))) {
        throw "Missing import library: $req"
    }
}

Write-Host "[Audit] PASS: FFmpeg bundle is strictly LGPL-clean (no GPL/nonfree flags or DLLs)." -ForegroundColor Green
exit 0
