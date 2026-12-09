# AetherCut Studio

**100% KI-Agent-Native SOTA GPU Videoeditor- & Compositing-Plattform + DaVinci-Resolve-Style Web-Inspector**

Alle **4 Must-Have-Phasen (M0–M14 + Gates 1–4)** sowie das interaktive **DaVinci Resolve Studio Pro-NLE Web-UI v5.3 + Admin Center** (Projekt-Manager mit persistenter *Letzte-3+*-Historie, Pin/Duplizieren/Umbenennen/Backup-Archiv & integriertem **Studio Datei-Explorer** direkt in Firefox inkl. Laufwerken, Schnellzugriff, Ordner-Erstellung & Desktop-Guard, frei skalierbare Panels & Spurhöhen, **Visueller Keyframe-Kurven-Editor** mit Bezier-/Spring-Splines, dediziertes **Fairlight Audio-Editor-Popup** mit Stereo-Wellenform, Fade-Handles, Volume-Automation-Envelope, 3-Band EQ + HPF, Kompressor/Gate/De-Esser, Stille-Schnitt, Normalisierung & Sidechain-Auto-Ducking, Fairlight 5-Bus-Audio-Mixer + Live-EBU-R128-LUFS-Meter & 1-Klick-Mastering, Live-KI-Regie-Assistent, synchronisierte 48-kHz-WebAudio-Wiedergabe, **Live-GPU 3-Wege Color Wheels**, visueller **Fusion FX Node-Graph**, **Deliver-Page** mit asynchronem MP4-Export & Download sowie vollständiges **Admin- & KI-Konfigurations-Center**) sind vollständig implementiert, als optimierter **Release-Build** gebaut, auf lokaler NVIDIA-Hardware (GTX 1660 Ti) & live in Mozilla Firefox verifiziert (**51/51 Workspace-Tests grün, 0 Compiler-Warnings**) und strikt **LGPL- & kommerziell lizenzsauber**.

---

## Dokumentation & Übergabe
- **Session-Übergabe (Kontext für neue KI-Sessions):** [`HANDOFF.md`](HANDOFF.md)
- **Architektur & Spezifikation (v2.1, Critic-geprüft):** [`docs/AetherCut_Spezifikation.md`](docs/AetherCut_Spezifikation.md)
- **Must-Have-Phasenplan (Phasen 1–4):** [`docs/AetherCut_MustHave_Phasenplan.md`](docs/AetherCut_MustHave_Phasenplan.md)
- **Operativer Implementierungsplan (M0–M14):** [`docs/AetherCut_Implementierungsplan.md`](docs/AetherCut_Implementierungsplan.md)

---

## Workspace-Architektur (12 Rust-Crates + Web-Inspector)

| Crate / Verzeichnis | Aufgabe |
|---|---|
| `crates/aethercut-ir` | Rationale Zeitbasis (`7_056_000_000` Ticks/s, `i128`), Animatable/Spring/Bezier, DAG-Zyklenprüfung, atomare Timeline-Ops (`MoveClip`, `TrimClip`, `SplitClip`, `SetTrackMuted`, `SetClipBlendMode`, `SetClipAudio`, `SetAudioBus` u. a.), OCC + Undo-Tree/Branching, atomare Persistenz, i18n (`@i18n.*`), SRT/WebVTT/Kapitel, `aethercut.lock` Archiver & Hash-Relinking |
| `crates/aethercut-io` | LGPL FFmpeg 9.1 Probing, verpflichtender SQLite-WAL VFR-PTS-Index, LRU `DecoderPool` (max. 4 Video-Decoder mit EOF-Reset + Pure-Rust `png` Still-Image-Cache für 64 Bilder), Hardware-MP4-Exporter (`h264_mf` + `aac_mf`, Rec.709 `1-1-1` TV-Range) |
| `crates/aethercut-gpu` | `wgpu 31.0` Linear Rec.709 `Rgba16Float` Premultiplied Compositor inkl. Live-Compute-Pass für `color_grade.wgsl`, `VramArbiter` (3,4 GB Budget), Live-FX-Hook, `.cube` 3D-LUT (tetraedrisch), JSON Color Scopes, Shot-Color-Match, Pure-Rust KLT 2D-Tracker, QOI/PNG & 4×3 Kontaktbogen |
| `crates/aethercut-keyer` | 8-Pass WGSL GPU Chroma Keyer (`shaders/keyer/01..07_*.wgsl`), entkoppelter Key-Denoise, FG-isoliertes IBK, Dual-Matte + Highlight-Soft-Knee, Core-Only-Choke, Linear Despill, Inner-Edge Light Wrap, Soft-Shadow, deterministische `u32`-Metriken, Auto-Pre-Scan & Presenter-Auto-Placement |
| `crates/aethercut-audio` | 48 kHz/32f Bus-Mixer, `rubato 5.1` Sinc-Resampling & Drift-Kompensation, J-/L-Cuts, 5 ms Equal-Power-Crossfades, Broadcast-Voice-Chain (HPF 80 Hz, CPU-Denoise, 4-Band-EQ, Kompressor, De-Esser), Sidechain Auto-Ducking, 2-Pass ITU-R BS.1770-4 / EBU R128 (`-16 LUFS` / `≤ -1.0 dBTP`), Beat-Grid |
| `crates/aethercut-inference` | `ModelManager` (`--strict-commercial-licenses` default ON), Zero-VRAM Adaptive VAD, DE/EN Filler-Tagger, VRAM-sequenziertes STT (`--features whisper` optional) |
| `crates/aethercut-ingest` | VAD + regularisiertes Coarse-to-Fine GCC-PHAT + RANSAC Drift-Sync, Retake-Detektor + 108-%-Micro-Punch-In, Pure-Rust PDF-Slide-Ingest (`hayro 0.9`), Smart-Zoom & Pan ROI-Keyframes, Change-Triggered PII-Scanner (API-Keys/E-Mails/JWTs/IBANs), SQLite-WAL `IngestDb` |
| `crates/aethercut-linter` | Deterministischer Broadcast-QC-Linter (fehlende Assets, Gaps, Pacing, Orphaned Anchors, Chroma-QA, Presenter↔Overlay-Kollisionen, Audio-Clipping, verpflichtendes PII-Human-Signoff-Gate) |
| `crates/aethercut-gfx-native` | Native SIMD `vello_cpu 0.3` + `skrifa 0.49` Motion-Graphics-Engine (9 Erklär-Templates, Safe-Zone Auto-Wrap/Auto-Fit, Font-Bundler mit SHA-256-Lock, State-Hash-Cache) |
| `crates/aethercut-gfx-web` | Offline-isolierte deterministische HTML/SVG/Canvas-Bridge (`NetworkGuard`, gehärtete Chromium-Sandbox-Policy, SHA-256 State-Hash-Cache, Offline-Templates `katex_formula`, `code_diff`, `chart_bars`, `data_table`) |
| `crates/aethercut-mcp` | `AetherEngine` + MCP JSON-RPC 2.0 STDIO-Server mit **38 produktiven MCP-Tools** & Gate 1/3/4 E2E-Tests |
| `crates/aethercut-daemon` | CLI (`info`, `schema`, `mcp`, `serve`, `export`, `demo`), Origin-/Token-geschützter Loopback-Server (`127.0.0.1:7842`) mit Latest-Seek-Coalescing-WebSocket, Projekt-Manager & persistenter Verlauf (`recent_projects.rs`, `/api/project/*`), integriertem Studio Datei-Explorer (`/api/fs/list`, `/api/fs/mkdir`) inkl. Win32-Desktop-Erkennung, Fairlight EBU-R128 Audio-Mixer, Clip-DSP & 1-Klick-Mastering (`/api/audio/*`), Clip-Keyframes/-Eigenschaften (`/api/clip/*`), Live-KI-Regie-Assistent (`ai_director.rs`, `/api/ai/*`), Thumbnail-/Waveform-/Audio-Mix-Cache, Medien-Upload, Color-Preview, FX-DAG-APIs, asynchronem MP4-Export (`/api/export/*`) & persistentem Admin-Backend (`admin_config.rs`, gitignored `aethercut.admin.json` inkl. Secret-Masking & Live-Provider-Test) |
| `web-inspector/` | DaVinci-Resolve-Studio-Style Pro-NLE Web-UI v5.3 + Admin Center (TypeScript + Vite, Pure-TS QOI-Decoder für 100 % Mozilla-Firefox-Stabilität, Projekt-Manager v5.2 + integrierter **Studio Datei-Explorer**, frei skalierbare Panels & Spurhöhen, **Visueller Keyframe-Kurven-Editor**, dediziertes **Audio-Editor-Popup** inkl. Stereo-Wellenform, EQ-Graph, Dynamics & Inline-Volumenkurven, Fairlight 5-Bus-Audio-Mixer + Live-LUFS-Meter & 1-Klick-Mastering, Live-KI-Regie-Chat, Media Pool mit Upload & Drag&Drop, Multi-Track-Timeline mit Filmstrips, Wellenformen & Editing-Tools, Fusion FX Node-Graph, 3D Keyer, 3-Wege Color Wheels + Live Scopes, Deliver MP4-Export, Review-Pins, QC-Linter & Vollbild-Admin-Center) |

---

## Schnellstart (Windows 11 PowerShell 5.1)

> **Wichtig:** Da Cargo 1.100 Test-/Build-Binaries unter `target\debug\build\...` ausführt, muss `third_party\ffmpeg-lgpl\current\bin` im `PATH` liegen.

```powershell
# 1. Umgebung für diese PowerShell-Session setzen
$env:PATH = "D:\A_AI_Experi\antigravity\Aethercut\third_party\ffmpeg-lgpl\current\bin;$env:USERPROFILE\.cargo\bin;C:\Program Files\LLVM\bin;C:\Program Files\CMake\bin;" + $env:PATH
cd D:\A_AI_Experi\antigravity\Aethercut

# 2. LGPL-Audit prüfen (erwartet: PASS)
powershell -ExecutionPolicy Bypass -File .\scripts\audit-lgpl.ps1

# 3. Alle 51 Workspace-Tests inkl. GPU/Keyer/Audio/Admin/Studio-v5.3/E2E ausführen
cargo test --workspace -- --nocapture

# 4. Release-Binary bauen (empfohlen für ~70 ms Live-Scrubbing)
cargo build --release -p aethercut-daemon

# 5. Komplettes 10s 1080p30 Beispiel-Erklärvideo rendern (demo_output/)
.\target\release\aethercut.exe demo --out-dir demo_output

# 6. DaVinci Resolve Studio Web-Inspector starten (und in Mozilla Firefox öffnen)
.\target\release\aethercut.exe serve --project demo_output/demo_project.json --port 7842 --web-dir web-inspector/dist
Start-Process "C:\Program Files\Mozilla Firefox\firefox.exe" "http://127.0.0.1:7842/"

# 7. Headless MCP JSON-RPC 2.0 Server für KI-Agenten starten
.\target\release\aethercut.exe mcp
```

### Web-Inspector neu bauen (nach Änderungen in `web-inspector/`)
```powershell
cd D:\A_AI_Experi\antigravity\Aethercut\web-inspector
npm run build
```
