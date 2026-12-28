<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/branding/axioncut-wordmark-dark.svg" />
    <img alt="AxionCut Studio" src="assets/branding/axioncut-wordmark-light.svg" width="520" />
  </picture>
</p>

<p align="center">
  <strong>AI-Agent-Native GPU Video Editor, Compositor &amp; Broadcast Audio Studio</strong>
</p>

<p align="center">
  <img alt="Rust 2024" src="https://img.shields.io/badge/Rust-2024_Edition-orange?logo=rust" />
  <img alt="wgpu 31" src="https://img.shields.io/badge/GPU-wgpu_31_(DX12%20%7C%20Vulkan%20%7C%20Metal)-22d3ee" />
  <img alt="FFmpeg LGPL" src="https://img.shields.io/badge/FFmpeg-LGPL_Shared-22c55e" />
  <img alt="MCP Server" src="https://img.shields.io/badge/MCP-JSON--RPC_2.0_(38_Tools)-3b82f6" />
  <img alt="Platforms" src="https://img.shields.io/badge/Platform-Windows_x64_%7C_macOS-slate" />
  <img alt="License: MITNC-1.0" src="https://img.shields.io/badge/License-MITNC--1.0_(No_Anthropic)-f59e0b" />
</p>

<p align="center">
  <a href="#quick-install">Quick Install</a> •
  <a href="#quick-start">Quick Start</a> •
  <a href="docs/USER_GUIDE.md">User Guide</a> •
  <a href="#ai-agent--mcp-integration">MCP Integration</a> •
  <a href="#workspace-architecture">Architecture</a> •
  <a href="#license">License</a>
</p>

---

**AxionCut Studio** is a high-performance, local-first, AI-agent-native non-linear video editor (NLE), real-time GPU compositor, and broadcast audio mastering studio built in **Rust** (`wgpu`, LGPL **FFmpeg**, pure-Rust **SQLite**) with a browser-based Pro-NLE Web Inspector.

Every timeline edit, keyframe curve, chroma key, color grade, audio DSP chain, and export preset is backed by a deterministic rational-time intermediate representation (`7,056,000,000` ticks/sec), full **optimistic concurrency control (OCC)** with undo-tree branching, and **38 MCP JSON-RPC 2.0 tools** so both humans and AI agents can edit the same project safely and atomically.

## Key Features

- **Linear Rec.709 GPU Compositor (`wgpu 31`)** — `Rgba16Float` premultiplied compositing, WGSL GPU transitions, 3-way color wheels (Lift/Gamma/Gain + Primaries), tetrahedral `.cube` 3D LUTs, live Luma Histogram & RGB Parade scopes, and a VRAM-budgeted `VramArbiter`.
- **8-Pass WGSL GPU Chroma Keyer** — Decoupled key denoise, FG-isolated IBK, dual-matte + highlight soft knee, core-only choke, linear despill, inner-edge light wrap, soft shadow, auto-calibration pre-scan, and 4-up diagnostics.
- **Studio Audio Engine & Pro AI Mastering** — 48 kHz/32f 5-bus mixer (`VOICE`, `SCREEN`, `MUSIC`, `SFX`, `ATMO`), sidechain auto-ducking, J-/L-cuts, per-clip 3-band EQ/HPF/compressor/gate/de-esser, silence cutting, **STFT spectral denoising**, vocal rider, 3-band LR4 multiband compressor, mid/side imager, tape warmth, dynamic voice-carve EQ, 4× oversampled true-peak limiter, 32-band RTA, loudness-matched A/B compare, and 2-pass **EBU R128 (`-16 LUFS` / `≤ -1.0 dBTP`)** normalization.
- **Visual Keyframe Curve Editor & FX Node-Graph** — Linear, Bezier, and Spring spline interpolation with draggable handles, plus a DAG-validated visual FX node graph.
- **Smart Ingest, Captions & Multi-Cam** — Adaptive VAD, DE/EN filler tagging, live transcription & karaoke captions (SRT/WebVTT/Chapters), retake detection with 108% micro punch-in, GCC-PHAT + RANSAC multi-cam auto-sync, pure-Rust PDF slide ingest, smart zoom/pan ROI keyframes, and change-triggered PII scanning.
- **Deliver Presets & Smart Reframe** — Asynchronous MP4 export (`H.264` / `AAC`, Rec.709 `1-1-1` TV-range) with 16:9 and 9:16 Reels/Shorts smart reframe presets and sidecar SRT/VTT/chapter exports.
- **Live AI Director & Fullscreen Admin Center** — Works fully offline (Whisper, Silero VAD, DeepFilterNet, Ollama, LM Studio) or with optional BYOK cloud providers. Includes a **1-click SHA-256-verified model downloader**, secret masking, GDPR offline-only mode, and `--strict-commercial-licenses` enforcement by default.
- **Browser-Based Pro-NLE Web Inspector** — Resizable dock layout, integrated studio file explorer, recent project manager (pin/duplicate/rename/backup), pure-TS QOI preview streaming (optimized for Firefox and modern browsers), review pins, and a deterministic broadcast QC linter.

---

## Quick Install

### Windows x64 — Setup Wizard (Recommended)
1. Download `AxionCut-Setup-<version>-win64.exe` from the [Releases](../../releases) page.
2. Run the installer (**no administrator rights required** for per-user install).
3. Launch **AxionCut Studio** from the Start Menu or Desktop shortcut. It automatically starts the local studio daemon and opens the UI in your browser (Firefox recommended).

### Windows x64 — Portable ZIP
1. Download and extract `AxionCut-<version>-win64-portable.zip`.
2. Either run `axioncut.exe` directly, **or** install cleanly into `%LOCALAPPDATA%\Programs\AxionCut Studio` with Start Menu/Desktop shortcuts and an Uninstall entry:
   ```powershell
   powershell -ExecutionPolicy Bypass -File .\install-portable.ps1
   ```
   To uninstall later (preserves your projects under `%LOCALAPPDATA%\AxionCut`):
   ```powershell
   powershell -ExecutionPolicy Bypass -File "$env:LOCALAPPDATA\Programs\AxionCut Studio\uninstall-portable.ps1"
   ```

### macOS (Apple Silicon & Intel)
1. Download `AxionCut-<version>-macos-arm64.dmg` (M1/M2/M3/M4) or `AxionCut-<version>-macos-x64.dmg` (Intel) from [Releases](../../releases).
2. Drag **AxionCut.app** into `/Applications`.
3. For unsigned community builds, remove the quarantine attribute once before the first launch:
   ```bash
   xattr -dr com.apple.quarantine /Applications/AxionCut.app
   open /Applications/AxionCut.app
   ```

---

## Build from Source

### Prerequisites
- **Rust** stable toolchain (supports `edition = "2024"`)
- **Node.js** 22+ & **npm**
- **Python 3.10+** (standard library only — used for icon generation & fixture scripts)
- **LLVM / Clang** & **CMake** (for `ffmpeg-next` bindings)
- **LGPL-only FFmpeg shared libraries** (no GPL/nonfree builds)

### Windows (PowerShell 5.1+ / pwsh)
```powershell
git clone https://github.com/bitdynamo-website/axioncut.git
cd axioncut

# 1. Fetch LGPL-only FFmpeg shared libraries
powershell -ExecutionPolicy Bypass -File .\scripts\setup-ffmpeg-lgpl.ps1

# 2. Add FFmpeg DLLs to PATH for this session
$env:PATH = "$PWD\third_party\ffmpeg-lgpl\current\bin;$env:PATH"

# 3. Verify LGPL compliance (expected: PASS)
powershell -ExecutionPolicy Bypass -File .\scripts\audit-lgpl.ps1

# 4. Build Web Inspector frontend
npm --prefix web-inspector ci
npm --prefix web-inspector run build

# 5. Build optimized Rust release binary
cargo build --release --bin axioncut

# 6. Run the full workspace test suite
cargo test --workspace
```

### macOS
```bash
git clone https://github.com/bitdynamo-website/axioncut.git
cd axioncut

# Build LGPL-only FFmpeg shared prefix (requires brew packages: pkg-config nasm yasm cmake)
# or point FFMPEG_DIR / PKG_CONFIG_PATH to an existing LGPL-only FFmpeg installation.
npm --prefix web-inspector ci && npm --prefix web-inspector run build
cargo build --release --bin axioncut
```

To package standalone installers locally:
- **Windows:** `./scripts/package-windows.ps1` (outputs Portable ZIP, optional Inno Setup `.exe`, and `SHA256SUMS.txt` under `dist/`)
- **macOS:** `./scripts/package-macos.sh` (outputs self-contained `.app` & `.dmg` under `dist/`)

---

## Quick Start

```powershell
# Launch AxionCut Studio (opens automatically in your browser; double-click friendly)
.\target\release\axioncut.exe launch

# Generate a complete 10-second 1080p30 explainer showcase project & MP4 in demo_output/
.\target\release\axioncut.exe demo --out-dir demo_output

# Open an existing project in the Web Inspector (loopback-only, default port 7842)
.\target\release\axioncut.exe serve --project demo_output/demo_project.json --port 7842 --web-dir web-inspector/dist

# Export a saved project JSON directly to MP4
.\target\release\axioncut.exe export demo_output/demo_project.json out.mp4

# Inspect GPU adapter, micro-benchmark, and available encoders
.\target\release\axioncut.exe info

# Print the canonical Project IR JSON Schema v1.0
.\target\release\axioncut.exe schema

# Start the headless MCP JSON-RPC 2.0 STDIO server for AI agents
.\target\release\axioncut.exe mcp
```

For full day-to-day workflows, UI documentation, audio mastering guide, and keyboard shortcuts, read the **[User Guide (`docs/USER_GUIDE.md`)](docs/USER_GUIDE.md)**.

---

## AI Agent & MCP Integration

AxionCut Studio ships with an embedded **MCP JSON-RPC 2.0 STDIO server** exposing **38 tools** covering project management, timeline editing, keyframe animation, chroma key calibration, color grading, audio bus mixing, Pro AI mastering, transcription, QC linting, and MP4 export.

Example MCP client configuration:

```json
{
  "mcpServers": {
    "axioncut": {
      "command": "/path/to/axioncut",
      "args": ["mcp"]
    }
  }
}
```

Optional flag: `--index-db /path/to/vfr_index.sqlite` to persist the VFR PTS frame index across agent sessions.

---

## Workspace Architecture

| Crate / Directory | Responsibility |
|---|---|
| `crates/axioncut-ir` | Rational time base (`7,056,000,000` ticks/s, `i128`), Animatable/Spring/Bezier curves, DAG cycle checks, atomic timeline ops, OCC + undo-tree branching, atomic persistence, i18n, SRT/WebVTT/chapters, hash-relinking |
| `crates/axioncut-io` | LGPL FFmpeg probing, SQLite-WAL VFR-PTS index, LRU `DecoderPool` + still-image cache, hardware-accelerated MP4 exporter (Rec.709 `1-1-1` TV-range) |
| `crates/axioncut-gpu` | `wgpu 31` Linear Rec.709 `Rgba16Float` compositor, `color_grade.wgsl` & `transitions.wgsl`, `VramArbiter`, `.cube` 3D LUTs, JSON color scopes, shot match, KLT 2D tracker, QOI/PNG & contact sheet |
| `crates/axioncut-keyer` | 8-pass WGSL GPU chroma keyer (`shaders/keyer/01..07_*.wgsl`), decoupled key denoise, FG-isolated IBK, core choke, linear despill, light wrap, soft shadow, auto-pre-scan & diagnostics |
| `crates/axioncut-audio` | 48 kHz/32f 5-bus mixer, `rubato` sinc resampling, J-/L-cuts, clip DSP chain, sidechain auto-ducking, STFT spectral denoiser, LR4 multiband compressor, vocal rider, voice-carve EQ, 4× true-peak limiter, 2-pass EBU R128 |
| `crates/axioncut-inference` | `ModelManager` (`--strict-commercial-licenses` default ON), adaptive VAD, DE/EN filler tagger, optional VRAM-sequenced STT (`--features whisper`) |
| `crates/axioncut-ingest` | Multi-cam GCC-PHAT + RANSAC drift sync, retake detector + 108% micro punch-in, pure-Rust PDF slide ingest (`hayro`), smart zoom/pan ROI, change-triggered PII scanner, SQLite-WAL `IngestDb` |
| `crates/axioncut-linter` | Deterministic broadcast QC linter (missing assets, gaps, pacing, orphaned anchors, chroma QA, collisions, audio clipping, mandatory PII sign-off gate) |
| `crates/axioncut-gfx-native` | Native SIMD `vello_cpu` + `skrifa` motion graphics engine (safe-zone auto-wrap/fit, font bundler with SHA-256 lock, state-hash cache) |
| `crates/axioncut-gfx-web` | Offline-isolated deterministic HTML/SVG/Canvas bridge (`NetworkGuard`, hardened Chromium sandbox policy, offline templates) |
| `crates/axioncut-mcp` | `AxionEngine` + MCP JSON-RPC 2.0 STDIO server (38 tools) and end-to-end gate tests |
| `crates/axioncut-daemon` | CLI (`launch`, `info`, `schema`, `mcp`, `serve`, `export`, `demo`), loopback HTTP/WS server with Origin/CSWSH protection, project manager & file explorer APIs, AI director, model downloader, admin config backend |
| `web-inspector/` | Browser-based Pro-NLE UI (TypeScript + Vite, pure-TS QOI decoder, resizable docks, keyframe curve editor, audio-editor popup, FX node graph, 3-way color wheels, deliver presets, admin center) |

---

## Documentation

- **[User Guide (`docs/USER_GUIDE.md`)](docs/USER_GUIDE.md)** — Complete UI walkthrough, workflows, AI mastering, shortcuts, and troubleshooting
- **[Contributing (`CONTRIBUTING.md`)](CONTRIBUTING.md)** — Dev setup, checks, and PR guidelines
- **[Security Policy (`SECURITY.md`)](SECURITY.md)** — Vulnerability reporting & local security architecture
- **[Changelog (`CHANGELOG.md`)](CHANGELOG.md)** — Release history
- **[Third-Party Licenses (`packaging/THIRD_PARTY_LICENSES.txt`)](packaging/THIRD_PARTY_LICENSES.txt)** — FFmpeg LGPL v2.1 compliance & dependency notices

---

## License

AxionCut Studio is maintained by **[BitDynamo](https://bitdynamo.com)** and licensed under the **[MIT + NO CLAUDE License (MITNC-1.0)](LICENSE)** (`SPDX-License-Identifier: LicenseRef-MITNC-1.0`).

- **Permissive for everyone except Anthropic:** Anyone — individuals, researchers, companies, and open-source projects — may use, modify, distribute, sublicense, and sell copies of AxionCut Studio under MIT-style terms, **except** Anthropic, PBC, its affiliates, personnel acting on its behalf, and its crawlers/training pipelines.
- **Source-Available Notice:** Because MITNC-1.0 excludes a specific entity, it is legally classified as a **source-available** license rather than an OSI-approved Open Source license.
- **Third-Party Components:** Dynamically linked FFmpeg libraries are **GNU LGPL v2.1+** compliant (`--disable-gpl --disable-nonfree`). See [`packaging/THIRD_PARTY_LICENSES.txt`](packaging/THIRD_PARTY_LICENSES.txt) for full details and replacement instructions.
