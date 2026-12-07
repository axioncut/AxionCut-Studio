param(
    [string]$OutDir = "$PSScriptRoot\..\tests\fixtures"
)

$ErrorActionPreference = "Stop"
$OutDir = [System.IO.Path]::GetFullPath($OutDir)
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

$LocalFfmpeg = [System.IO.Path]::GetFullPath("$PSScriptRoot\..\third_party\ffmpeg-lgpl\current\bin\ffmpeg.exe")
if (Test-Path $LocalFfmpeg) {
    $FFMPEG = $LocalFfmpeg
} else {
    $FFMPEG = (Get-Command ffmpeg -ErrorAction Stop).Source
}
Write-Host "[Fixtures] Using FFmpeg: $FFMPEG" -ForegroundColor Cyan

# Runtime 1-frame encoder probe (handles driver API mismatches gracefully!)
function Select-WorkingEncoder {
    $candidates = @(
        @{ Name = "h264_nvenc"; Args = @("-c:v", "h264_nvenc", "-preset", "p4", "-cq", "20") },
        @{ Name = "h264_mf";    Args = @("-c:v", "h264_mf", "-b:v", "8M") },
        @{ Name = "libopenh264";Args = @("-c:v", "libopenh264", "-b:v", "8M") },
        @{ Name = "mpeg4";      Args = @("-c:v", "mpeg4", "-q:v", "3") }
    )
    foreach ($c in $candidates) {
        $probeArgs = @("-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "color=c=black:s=256x256:r=30:d=0.1", "-frames:v", "2", "-pix_fmt", "yuv420p") + $c.Args + @("-f", "null", "-")
        $prevEap = $ErrorActionPreference
        $ErrorActionPreference = "Continue"
        & $FFMPEG @probeArgs 2>$null | Out-Null
        $code = $LASTEXITCODE
        $ErrorActionPreference = $prevEap
        if ($code -eq 0) {
            return $c
        }
    }
    throw "No working H.264/MPEG4 encoder found in $FFMPEG"
}

$enc = Select-WorkingEncoder
$VENC = $enc.Args
Write-Host "[Fixtures] Selected working encoder: $($enc.Name) ($($VENC -join ' '))" -ForegroundColor Green

# Probe working AAC encoder (prefer aac_mf on Windows to avoid FFmpeg 9.1 native aac twoloop stall on digital silence)
function Select-WorkingAudioEncoder {
    $candidates = @(
        @{ Name = "aac_mf";   Args = @("-ac", "2", "-c:a", "aac_mf", "-b:a", "192k") },
        @{ Name = "aac_fast"; Args = @("-ac", "2", "-c:a", "aac", "-aac_coder", "fast", "-b:a", "192k") }
    )
    foreach ($c in $candidates) {
        $probeArgs = @("-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "anullsrc=r=48000:cl=mono:d=0.2") + $c.Args + @("-f", "null", "-")
        $prevEap = $ErrorActionPreference
        $ErrorActionPreference = "Continue"
        & $FFMPEG @probeArgs 2>$null | Out-Null
        $code = $LASTEXITCODE
        $ErrorActionPreference = $prevEap
        if ($code -eq 0) { return $c }
    }
    throw "No working AAC encoder found in $FFMPEG"
}
$aenc = Select-WorkingAudioEncoder
$AENC = $aenc.Args
Write-Host "[Fixtures] Selected audio encoder: $($aenc.Name) ($($AENC -join ' '))" -ForegroundColor Green

function Invoke-FfmpegChecked {
    param([string[]]$FfmpegArgs)
    $prevEap = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    & $FFMPEG @FfmpegArgs
    $code = $LASTEXITCODE
    $ErrorActionPreference = $prevEap
    if ($code -ne 0) {
        throw "FFmpeg failed with exit code $code"
    }
}

# 1) VFR Screencast Simulation (MKV with variable PTS gaps: 30fps -> 12fps -> 40fps)
$VfrOut = Join-Path $OutDir "vfr_screencast.mkv"
Write-Host "[Fixtures] 1/4 Generating $VfrOut ..." -ForegroundColor Cyan
$vfrFilter = "testsrc2=size=1920x1080:rate=30:duration=8,setpts='if(lt(N,60),N/(30*TB),if(lt(N,120),(60+(N-60)*2.5)/(30*TB),(210+(N-120)*0.75)/(30*TB)))',format=yuv420p"
Invoke-FfmpegChecked (@(
    "-y", "-hide_banner", "-loglevel", "warning",
    "-f", "lavfi", "-i", $vfrFilter,
    "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=10",
    "-fps_mode", "vfr"
) + $VENC + @(
    "-color_primaries", "bt709", "-color_trc", "bt709", "-colorspace", "bt709", "-color_range", "tv"
) + $AENC + @("-shortest", $VfrOut))

# 2) Synthetic Greenscreen Clip (1 frame computed via geq + looped to 5s @ 30fps -> instant!)
$GsOut = Join-Path $OutDir "greenscreen_synthetic.mp4"
Write-Host "[Fixtures] 2/4 Generating $GsOut ..." -ForegroundColor Cyan
$gsFilter = "color=c=0x20c030:s=1920x1080:r=30:d=0.04,format=rgb24," +
    "geq=" +
    "r='if(lt(pow((X-960)/220,2)+pow((Y-420)/260,2),1), if(lt(pow((X-910)/45,2)+pow((Y-380)/25,2),1), 248, 215), if(lt(pow((X-960)/360,2)+pow((Y-960)/360,2),1), 55, 25+20*X/W))':" +
    "g='if(lt(pow((X-960)/220,2)+pow((Y-420)/260,2),1), if(lt(pow((X-910)/45,2)+pow((Y-380)/25,2),1), 252, 168), if(lt(pow((X-960)/360,2)+pow((Y-960)/360,2),1), 70, 175+40*Y/H))':" +
    "b='if(lt(pow((X-960)/220,2)+pow((Y-420)/260,2),1), if(lt(pow((X-910)/45,2)+pow((Y-380)/25,2),1), 248, 138), if(lt(pow((X-960)/360,2)+pow((Y-960)/360,2),1), 115, 30+20*X/W))'," +
    "loop=loop=149:size=1:start=0,setpts=N/(30*TB),format=yuv420p"
Invoke-FfmpegChecked (@(
    "-y", "-hide_banner", "-loglevel", "warning",
    "-f", "lavfi", "-i", $gsFilter,
    "-f", "lavfi", "-i", "sine=frequency=523.25:sample_rate=48000:duration=5"
) + $VENC + @(
    "-color_primaries", "bt709", "-color_trc", "bt709", "-colorspace", "bt709", "-color_range", "tv"
) + $AENC + @("-movflags", "+faststart", $GsOut))

# 3) Multi-Stream Sync Pair (Camera MP4 + External Mic WAV shifted +1.37s and drifted +50 ppm)
$SyncCam = Join-Path $OutDir "sync_cam.mp4"
$SyncMic = Join-Path $OutDir "sync_ext_mic.wav"
$SyncTmp = Join-Path $OutDir "_sync_cam_tmp.wav"
Write-Host "[Fixtures] 3/4 Generating $SyncCam & $SyncMic ..." -ForegroundColor Cyan
python "$PSScriptRoot\gen_sync_audio.py" $OutDir
if ($LASTEXITCODE -ne 0) { throw "Sync WAV generation failed" }
Invoke-FfmpegChecked (@(
    "-y", "-hide_banner", "-loglevel", "warning",
    "-f", "lavfi", "-i", "color=c=0x1e293b:s=1280x720:r=30:d=15,format=yuv420p",
    "-i", $SyncTmp
) + $VENC + @(
    "-color_primaries", "bt709", "-color_trc", "bt709", "-colorspace", "bt709", "-color_range", "tv"
) + $AENC + @("-shortest", "-movflags", "+faststart", $SyncCam))
if (Test-Path $SyncTmp) { Remove-Item -Force $SyncTmp }

# 4) Minimal Vector PDF Slide Fixture
$PdfOut = Join-Path $OutDir "demo_slides.pdf"
Write-Host "[Fixtures] 4/4 Generating $PdfOut ..." -ForegroundColor Cyan
python "$PSScriptRoot\gen_demo_pdf.py" $PdfOut
if ($LASTEXITCODE -ne 0) { throw "PDF fixture generation failed" }

Write-Host "[Fixtures] All 4 test fixtures created successfully in $OutDir" -ForegroundColor Green
Get-ChildItem $OutDir | Where-Object { $_.Name -ne ".gitkeep" } | Select-Object Name, @{N='SizeKB';E={[math]::Round($_.Length/1KB,1)}} | Format-Table -AutoSize
