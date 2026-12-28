# Changelog

All notable changes to **AxionCut Studio** will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.0] - 2026-12-28

### Added
- **Branding & Identity** — Rebranded to **AxionCut Studio** with the new **A-Blade** geometric logo suite (SVG icon, dark/light wordmarks, 1280×640 banners, favicon, multi-size Windows `.ico`, and 512/1024 px PNG masters) and removed third-party NLE trademark references across UI, code, and documentation.
- **Licensing** — Adopted **MIT + NO CLAUDE License (MITNC-1.0)** (`LicenseRef-MITNC-1.0`) alongside strict LGPL v2.1+ FFmpeg compliance notices.
- **Core GPU Video Engine** — Rational time-base IR (`7,056,000,000` ticks/s, `i128`) with OCC and undo-tree branching, SQLite-WAL VFR-PTS indexing, LRU decoder pool, and `wgpu 31` Linear Rec.709 `Rgba16Float` compositor with WGSL transitions.
- **8-Pass WGSL GPU Chroma Keyer** — Decoupled key denoise, FG-isolated IBK, dual-matte, highlight soft knee, core choke, linear despill, light wrap, soft shadow, auto-pre-scan, and 4-up diagnostics.
- **Color Grading & Live Scopes** — Interactive 3-way color wheels (Lift/Gamma/Gain), primary controls, tetrahedral `.cube` 3D LUT support, Luma Histogram, and RGB Parade.
- **Studio Audio Engine & Pro AI Mastering** — 5-bus 48 kHz/32f mixer, sidechain auto-ducking, clip DSP Audio-Editor popup, silence cutting, STFT Wiener denoiser, vocal rider, 3-band LR4 multiband compressor, mid/side imager, tape warmth, dynamic voice-carve EQ, 4× oversampled true-peak limiter, 32-band RTA, loudness-matched A/B compare, and 2-pass EBU R128 normalization.
- **Smart Ingest, Captions & Multi-Cam** — Adaptive VAD, DE/EN filler tagger, live transcription & karaoke captions (SRT/WebVTT/chapters), retake auto-cut with 108% punch-in, GCC-PHAT + RANSAC multi-cam sync, PDF slide ingest, smart zoom/pan ROI, and PII scanning with sign-off gate.
- **Deliver & Packaging** — Hardware-accelerated MP4 export (16:9 and 9:16 smart reframe presets), self-contained Windows Setup Wizard (`.exe`) & Portable ZIP, macOS `.app` / `.dmg` packager, and multi-OS GitHub Actions release workflow.
- **AI-Agent Integration & Admin Center** — 38 MCP JSON-RPC 2.0 tools, Live AI Director (offline + optional BYOK), fullscreen Admin Center, 1-click SHA-256-verified model downloader, offline privacy mode, and `--strict-commercial-licenses` enforcement.
- **Documentation & Community Metadata** — Complete English `README.md`, `docs/USER_GUIDE.md`, `CONTRIBUTING.md`, `SECURITY.md`, `CODE_OF_CONDUCT.md`, issue templates, and PR template.
