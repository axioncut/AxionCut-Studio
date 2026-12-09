# AetherCut Studio — Unified Quality, Security, LGPL & Linting Gate (Windows PowerShell 5.1)
$ErrorActionPreference = "Stop"

$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..")
$env:PATH = "$RepoRoot\third_party\ffmpeg-lgpl\current\bin;$env:USERPROFILE\.cargo\bin;C:\Program Files\LLVM\bin;C:\Program Files\CMake\bin;" + $env:PATH

Set-Location $RepoRoot

Write-Host "`n[1/6] LGPL License Audit..." -ForegroundColor Cyan
powershell -ExecutionPolicy Bypass -File .\scripts\audit-lgpl.ps1
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "`n[2/6] Rust Clippy (--workspace --all-targets -D warnings)..." -ForegroundColor Cyan
cargo clippy --workspace --all-targets -- -D warnings
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "`n[3/6] Rust Workspace Tests..." -ForegroundColor Cyan
cargo test --workspace
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "`n[4/6] Frontend TypeScript Strict Typecheck..." -ForegroundColor Cyan
npm --prefix web-inspector run typecheck
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "`n[5/6] Frontend Biome Lint (TS + CSS)..." -ForegroundColor Cyan
npm --prefix web-inspector run lint
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "`n[6/6] Frontend Production Bundle..." -ForegroundColor Cyan
npm --prefix web-inspector run build
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "`nALL CHECKS PASSED (LGPL + Clippy 0 Warnings + Tests + TS Strict + Biome + Vite Build)." -ForegroundColor Green
