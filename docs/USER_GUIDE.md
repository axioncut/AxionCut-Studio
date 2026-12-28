# AxionCut Studio — User Guide

Welcome to **AxionCut Studio**, a local-first, GPU-accelerated video editor, compositor, and broadcast audio mastering studio with integrated AI agent support.

---

## Table of Contents

1. [Getting Started & First Launch](#1-getting-started--first-launch)
2. [Interface Overview](#2-interface-overview)
3. [Project Manager & Integrated File Explorer](#3-project-manager--integrated-file-explorer)
4. [Timeline Editing Workflow](#4-timeline-editing-workflow)
5. [Visual Keyframe Curve Editor](#5-visual-keyframe-curve-editor)
6. [FX Node-Graph & 8-Pass GPU Chroma Keyer](#6-fx-node-graph--8-pass-gpu-chroma-keyer)
7. [Color Grading & Live Scopes](#7-color-grading--live-scopes)
8. [Studio Audio Mixer, Audio-Editor & Pro AI Mastering](#8-studio-audio-mixer-audio-editor--pro-ai-mastering)
9. [Subtitles, Transcription, Retake Cut & Multi-Cam Sync](#9-subtitles-transcription-retake-cut--multi-cam-sync)
10. [Live AI Director & Admin Center](#10-live-ai-director--admin-center)
11. [Deliver, Export & Quality Control](#11-deliver-export--quality-control)
12. [Keyboard Shortcuts](#12-keyboard-shortcuts)
13. [Data Locations & Environment Variables](#13-data-locations--environment-variables)
14. [Troubleshooting](#14-troubleshooting)

---

## 1. Getting Started & First Launch

### Launching the App
- **Installed / Portable build:** Double-click the **AxionCut Studio** shortcut or run `axioncut launch`.
- **From source:** Run:
  ```powershell
  ./target/release/axioncut launch
  ```
- AxionCut starts an Origin-protected loopback server on `http://127.0.0.1:7842` (or picks the next free port if `7842` is busy) and automatically opens the UI in your browser (**Mozilla Firefox** is recommended).
- If another instance is already running, `axioncut launch` reuses it and opens a browser tab. Pass `--no-browser` for headless use or `--project <file>` to open a dedicated project immediately.

### Hardware Info & Demo Project
To verify GPU acceleration and generate a 10-second 1080p30 sample project:
```powershell
axioncut info
axioncut demo --out-dir demo_output
axioncut serve --project demo_output/demo_project.json --port 7842
```

---

## 2. Interface Overview

The studio UI is organized into five resizable zones (drag any splitter border to resize; double-click a splitter to reset):

1. **Top Bar** — AxionCut Studio logo, **Project** manager button, **Audio-Editor** popup button, project title/spec chip (`1920×1080 · 30.00 fps · Rec.709`), Undo/Redo, Branch selector (for undo-tree branches), revision counter, frame latency badge, and WebSocket connection LED.
2. **Left Dock (Media Pool & Chapters)** — Import/upload media, inspect asset tags (e.g. `VFR`), drag clips directly onto timeline tracks, and manage chapter markers.
3. **Center Stage (Cinema Viewer & Transport)** — Low-latency GPU-composited QOI preview frame stream, jog scrubber, Play/Pause, frame stepping, master volume/mute, and live VU meter.
4. **Right Dock (Inspector Panels)** — Switch between:
   - `Video` — Clip metadata, transform, blend mode, transitions, opacity, and audio gain/fade controls
   - `Keyframes` — Visual spline curve editor
   - `FX / Keyer` — DAG FX Node-Graph and 8-pass GPU chroma keyer controls
   - `Color` — 3-way color wheels, primary sliders, `.cube` 3D LUTs, and live scopes
   - `Audio` — Studio 5-bus mixer, live EBU R128 LUFS meter, RTA spectrum, and Pro AI Mastering
   - `Untertitel` / Captions — Transcription, karaoke subtitle styles, silence & retake auto-cutting
   - `Sync` — Multi-cam GCC-PHAT + RANSAC drift synchronization
   - `KI-Regie` / AI Director — Conversational editing assistant connected to local or BYOK LLMs
   - `Deliver` — Export presets, 9:16 smart reframe, sidecar SRT/VTT/chapters, and MP4 render queue
   - `Review` — Frame-accurate review pins and notes
   - `QC` — Deterministic broadcast quality-control linter
5. **Bottom Studio Page Switcher** — One-click workspace presets: **Media**, **Edit**, **FX / Keyer**, **Color & Scopes**, **Audio**, **AI Director**, **QC & Review**, **Deliver**, and **Admin**.

---

## 3. Project Manager & Integrated File Explorer

Click **Project** in the top bar to open the Project Manager:
- **Recent Projects** — Persistent history with one-click reopen, **Pin**, **Duplicate**, **Rename**, **Remove from list**, and **Backup Archive**.
- **New Project** — Creates a new `.axioncut.json` document using your Admin Center broadcast defaults (resolution, frame rate, color space, target LUFS).
- **Open / Save As** — Uses the built-in **Studio File Explorer** directly inside the browser (drives, quick-access shortcuts, folder creation, and Desktop protection) — no native OS file-picker quirks required.

All saves are atomic and backed by optimistic concurrency control (`revision_id`).

---

## 4. Timeline Editing Workflow

- **Add Tracks** — Use `+ Video` / `+ Audio` buttons in the timeline header; delete unused tracks safely.
- **Import Media** — Upload files from the Media Pool or drag an existing asset straight onto any track.
- **Tools** — Switch between **Select (`A`)** and **Blade (`B`)**, and toggle **Snapping (`N`)**.
- **Editing Actions** — Move clips across tracks, trim edges by dragging, split at the playhead with Blade, adjust inline transition/fade handles directly on clips, toggle **Mute (`M`)** / **Solo (`S`)** per track, and delete clips with `Delete` / `Backspace`.
- **Undo Tree & Branching** — Press `Ctrl+Z` / `Ctrl+Y` (`Ctrl+Shift+Z`) or switch branches in the Top Bar to explore alternate cuts without losing earlier revisions.

---

## 5. Visual Keyframe Curve Editor

Open the **Keyframes** tab in the right dock after selecting a clip:
- Choose any animatable property (Position, Scale, Rotation, Opacity, Volume, etc.).
- Add or move keyframes along the clip timeline; playhead position stays synchronized with the viewer.
- Select interpolation curves per segment: **Linear**, **Hold**, **Bezier** (with draggable tangent handles), or **Spring** (physics-based overshoot/settling).

---

## 6. FX Node-Graph & 8-Pass GPU Chroma Keyer

Switch to the **FX / Keyer** page:
- **FX Node-Graph (DAG)** — Add `+ Keyer` or `+ Color` nodes, toggle nodes on/off to compare effects, or remove nodes. The IR enforces acyclic graph ordering automatically.
- **8-Pass GPU Chroma Keyer**:
  - Click **Auto-Calibrate** to sample uneven green/blue screen lighting automatically.
  - Tune key denoise, FG-isolated IBK, dual-matte thresholds, highlight soft knee (preserves glasses glare and white reflections), core-only choke, linear despill, inner-edge light wrap, and soft shadow.
  - Use viewer diagnostic modes (Composite / Matte / Despill / 4-Up diagnostic sheet) for accurate edge inspection.

---

## 7. Color Grading & Live Scopes

Switch to the **Color & Scopes** page:
- **3-Way Color Wheels** — Drag inside **Lift** (shadows), **Gamma** (midtones), and **Gain** (highlights) wheels or fine-tune luminance sliders below each wheel.
- **Primary Sliders** — Exposure, Contrast, Saturation, Temperature, and Tint rendered live via `color_grade.wgsl` on the GPU.
- **3D LUTs** — Load `.cube` LUTs with tetrahedral interpolation.
- **Live Scopes** — Inspect real-time **Luma Histogram** and **RGB Parade** directly beneath the wheels to keep highlights and blacks within Rec.709 broadcast limits.

---

## 8. Studio Audio Mixer, Audio-Editor & Pro AI Mastering

### Studio 5-Bus Mixer (`Audio` page)
- Five dedicated 48 kHz / 32-bit float buses: **`VOICE`**, **`SCREEN`**, **`MUSIC`**, **`SFX`**, **`ATMO`**.
- Adjust per-bus gain (dB), Mute, and live **Sidechain Auto-Ducking** (e.g., automatically dip `MUSIC` while `VOICE` is speaking).
- Measure live **EBU R128** loudness (**Integrated LUFS**, **True Peak dBTP**, **Loudness Range LRA**, and **Phase Correlation**).

### Audio-Editor Popup (`Shift+A` or top-bar button)
- High-resolution stereo waveform editor with draggable fade-in/out handles and inline volume automation envelopes.
- Per-clip DSP chain: **HPF**, **3-Band EQ**, **Compressor**, **Noise Gate**, **De-Esser**, **Constant-Power Pan**, **Normalize**, and **Auto Silence Removal**.

### 1-Click Pro AI Mastering
- Choose a mastering profile (e.g., Podcast, Explainer, YouTube, Broadcast).
- Runs an STFT spectral/SNR/50-60 Hz hum analysis and configures:
  - Zero-VRAM STFT **Wiener Denoiser**
  - **Vocal Rider** / auto-leveler
  - Reference EQ matching
  - Phase-coherent **3-Band LR4 Multiband Soft-Knee Compressor**
  - Split-band **De-Esser**
  - **Mid/Side Imager** with bass mono sum
  - Analog **Tape Warmth**
  - Dynamic **Voice-Carve Sidechain EQ**
  - 2-pass **EBU R128** gain + 4× oversampled lookahead **True-Peak Limiter**
- Inspect the live **32-Band RTA**, diagnostic findings, and toggle **loudness-matched A/B bypass** — preview playback and MP4 export share the exact same DSP graph (WYSIWYG).

---

## 9. Subtitles, Transcription, Retake Cut & Multi-Cam Sync

- **Captions & Transcription (`Untertitel` tab)** — Generate word-level transcripts (when Whisper or a configured STT provider is enabled), style **Clean-Edu** or **Karaoke** subtitles, run DE/EN filler-word tagging, and export SRT / WebVTT sidecars.
- **Auto Retake & Silence Cut** — Detects repeated takes and long pauses, keeping the cleanest take with an optional 108% micro punch-in to hide jump cuts.
- **Multi-Cam Auto-Sync (`Sync` tab)** — Aligns camera and external recorder tracks to sub-millisecond accuracy using regularized coarse-to-fine **GCC-PHAT + RANSAC** drift compensation.

---

## 10. Live AI Director & Admin Center

### Live AI Director
- Give natural-language editing instructions (e.g., adding chapter markers, adjusting audio buses, running mastering, organizing tracks).
- Uses your configured LLM provider from the Admin Center — or falls back seamlessly to the built-in **offline deterministic director engine**.

### Admin & AI Configuration Center (Bottom-right **Admin** button)
- **Providers** — Configure local engines (Whisper, Silero VAD, DeepFilterNet, Ollama, LM Studio, GGUF/ONNX) and optional BYOK cloud providers. API keys are masked in responses and stored only in the gitignored `axioncut.admin.json`.
- **1-Click Model Downloader** — Downloads approved local AI models with mandatory **SHA-256 verification** and policy enforcement.
- **Task Routing** — Assign specific providers per workflow role (Transcription, Director, Translation, Script, TTS, Denoise).
- **Privacy & License Guard** — Enable **Offline Mode (Local AI Only)** and keep **`--strict-commercial-licenses`** ON (blocks non-commercial/GPL model downloads by default).
- **Broadcast & Hardware Defaults** — Set default Rec.709 canvas, FPS, target LUFS, auto-ducking thresholds, VRAM budget, and preview resolution.

---

## 11. Deliver, Export & Quality Control

### QC Linter (`QC` tab)
Run deterministic checks before exporting:
- Missing or offline assets
- Timeline gaps and pacing issues
- Orphaned overlay anchors & presenter/overlay collisions
- Chroma key edge QA warnings
- Audio clipping & loudness violations
- **PII Scan Sign-Off Gate** (flags potential API keys, emails, JWTs, or IBANs captured in screen recordings)

### Deliver Page (`Deliver` tab)
- Choose presets including **YouTube 1080p/4K (16:9)** and **Reels/Shorts/TikTok (9:16 Smart Reframe)**.
- Optionally export sidecar **`.srt`**, **`.vtt`**, and **chapter files** (`.chapters.json` / `.chapters.txt`).
- Start an asynchronous hardware-accelerated MP4 render (`H.264` + `AAC`, Rec.709 `1-1-1` TV-range), monitor progress or cancel, and download the finished file right from the UI.

---

## 12. Keyboard Shortcuts

| Shortcut | Action |
|---|---|
| `Space` / `K` | Play / Pause |
| `Left Arrow` / `J` | Step backward 1 frame |
| `Right Arrow` / `L` | Step forward 1 frame |
| `Home` | Jump to timeline start |
| `End` | Jump to timeline end |
| `A` | Select tool |
| `B` | Blade / Split tool |
| `N` | Toggle timeline snapping |
| `Shift + M` | Toggle master audio mute |
| `Shift + A` | Open / focus Audio-Editor popup |
| `Ctrl + Z` (`Cmd + Z`) | Undo |
| `Ctrl + Y` / `Ctrl + Shift + Z` | Redo |
| `Delete` / `Backspace` | Delete selected clip |
| `Esc` | Close active modal / Admin Center / Audio-Editor |

*(Shortcuts are ignored automatically while typing inside text inputs, textareas, or dropdowns.)*

---

## 13. Data Locations & Environment Variables

| Platform | Default writable user data directory |
|---|---|
| Windows (installed / portable) | `%LOCALAPPDATA%\AxionCut` |
| macOS (`.app` bundle) | `~/Library/Application Support/AxionCut` |
| Linux | `$XDG_DATA_HOME/axioncut` or `~/.local/share/axioncut` |
| Running inside source repo | `./` (current repository directory) |

**Environment Variables:**
- `AXIONCUT_DATA_DIR` — Override the writable directory for projects, recent history, and `axioncut.admin.json`.
- `FFMPEG_DIR` — Point build scripts to a custom LGPL-only FFmpeg shared prefix.

---

## 14. Troubleshooting

- **FFmpeg DLLs not found (Windows dev builds):** Add `third_party\ffmpeg-lgpl\current\bin` to your `PATH` before running `cargo test` or the binary.
- **Port `7842` already in use:** `axioncut launch` detects a running AxionCut instance or automatically binds to the next free port. For `axioncut serve`, pass `--port <free-port>`.
- **macOS says the app cannot be opened (Gatekeeper):** For unsigned community builds, run `xattr -dr com.apple.quarantine /Applications/AxionCut.app`.
- **Browser preview lags or shows blank frames:** Make sure you are running a `--release` build (for ~70 ms scrubbing) and that your GPU supports Vulkan, DirectX 12, or Metal. Check `axioncut info` to inspect the active GPU adapter.
- **Offline / privacy guarantee:** Enable **Offline Mode (Local AI Only)** in the Admin Center to block all outbound provider requests.
