# AetherCut — Projekt-Übergabe (Session Handoff)

**Stand:** 2026-12-11 · **Repository:** `D:\A_AI_Experi\antigravity\Aethercut` · **Branch:** `master`  
**Status:** Alle 4 Must-Have-Phasen (**M0–M14 + Gates 1–4**), das vollständige **DaVinci Resolve Studio Pro-NLE Web-UI v5.10 + Admin Center** inkl. **Pro KI-Audiomastering** (STFT-Spektral-/SNR-/50-60-Hz-Brumm-/LRA-Analyse, Wiener-Denoiser, Vocal Rider, Referenz-EQ-Matching, 3-Band LR4 Multiband-Kompressor, Mid/Side-Imager + Bass-Mono, Tape Warmth, Voice-Carve Sidechain-EQ, 4×-Oversampled True-Peak-Lookahead-Limiter, 32-Band-RTA & lautheits-gematchter A/B-Vergleich), **1-Klick-Modell-Downloader**, **Live-Transkription / Karaoke-Untertitel / Retake- & Stille-Auto-Schnitt**, **Deliver-Presets (inkl. 9:16 Reels/Shorts Smart-Reframe) & Sidecar-SRT/VTT/Kapitel-Export**, **Multi-Cam Auto-Sync UI**, **WGSL-GPU-Übergängen (`transitions.wgsl`)** sowie **Self-Contained Windows-Setup-Wizard (`.exe`) + Portable-ZIP + macOS `.app`/`.dmg`-Packager & GitHub Actions Multi-OS Release-CI** sind fertig, getestet (**64/64 Tests grün, 0 Clippy-Warnings, 0 Biome-Errors, LGPL PASS**) und produktionsbereit.

---

## 1. Verbindliche Projekt- & Benutzer-Constraints
1. **Sprache:** Antworten auf Deutsch, prägnant, mit klickbaren `file:///`-Links (Vorwärts-Slashes).
2. **Standard-Browser (Global User Rule):** Immer **Mozilla Firefox** verwenden (`C:\Program Files\Mozilla Firefox\firefox.exe`). Kein Chrome/Edge auf diesem System voraussetzen.
3. **Shell-Umgebung:** Windows 11 Home (`10.0.26300`), **Windows PowerShell 5.1** — **niemals** `&&` oder `||` verwenden; immer `;` und `$LASTEXITCODE` nutzen.
4. **Kommerzielle & LGPL-Hygiene:**
   - FFmpeg lokal unter `third_party/ffmpeg-lgpl/current` (**BtbN FFmpeg 9.1 LGPL-Shared**). `scripts/audit-lgpl.ps1` muss stets `PASS` liefern.
   - `--strict-commercial-licenses` bleibt standardmäßig aktiv (keine GPLv3- oder Non-Commercial-Modelle als Core-Default).

---

## 2. Lokale Hardware- & Toolchain-Realitäten (verifiziert)
- **CPU / RAM:** Intel i7-9750H (6C/12T), 15,8 GB RAM, >360 GB frei.
- **GPU:** **NVIDIA GeForce GTX 1660 Ti (6 GB VRAM, ~4,85 GB frei, Treiber 560.94)** — `wgpu 31.0` nutzt Vulkan (`PowerPreference::HighPerformance`); `VramArbiter`-Budget = `3,4 GB`.
- **Encoder-Hinweis (wichtig!):** Treiber `560.94` exponiert NVENC API `12.2`, während BtbN FFmpeg `9.1` NVENC `13.1` (Treiber ≥ 610) verlangt. Der Runtime-Probe in `aethercut-io` erkennt dies automatisch und nutzt Windows Media Foundation **`h264_mf` + `aac_mf`** (vermeidet zudem Hänger des nativen FFmpeg-9.1-AAC-Encoders bei Stille→Chirp-Übergängen).
- **Installierte Toolchain:** `rustup 1.29.3`, `rustc/cargo 1.100.1` (Edition 2024), `LLVM/clang 23.1.7`, `CMake 4.4.4`, MSVC VS Build Tools 2019 + Win10 SDK `10.0.19041.0`, Node.js/npm (für `web-inspector/`).
- **Pflicht-PATH-Präfix für alle Cargo-/Binary-Befehle in PowerShell:**
  ```powershell
  $env:PATH = "D:\A_AI_Experi\antigravity\Aethercut\third_party\ffmpeg-lgpl\current\bin;$env:USERPROFILE\.cargo\bin;C:\Program Files\LLVM\bin;C:\Program Files\CMake\bin;" + $env:PATH
  ```

---

## 3. Abgeschlossene Meilensteine & Git-Historie
| Commit | Meilenstein | Kern-Inhalt |
|---|---|---|
| `d806aa8` | **M0** | Cargo-Workspace, BtbN FFmpeg 9.1 LGPL-Shared, `.cargo/config.toml`, `audit-lgpl.ps1`, synthetische Test-Fixtures (`tests/fixtures/*`) |
| `1942967` | **Phase 1 (M1–M4 + Gate 1)** | `aethercut-ir`, `aethercut-io` (VFR-SQLite + Rec.709 MP4), `aethercut-gpu` (Linear Rec.709 `Rgba16Float` Compositor, ~50–65 fps @ 1080p), `aethercut-audio` (48 kHz Mixer + J/L-Cuts), `aethercut-mcp`, `aethercut-daemon` |
| `a4a4f66` | **Phase 2 (M5–M7 + Gate 2)** | `aethercut-inference` (ModelManager, VAD, Filler, VRAM-sequenziertes STT), `aethercut-ingest` (GCC-PHAT+RANSAC Sync `1.37024s`, Retakes, `hayro` PDF-Slides), CSWSH-geschützter Web-Inspector v1 (QOI over WS) |
| `607304c` | **Phase 3 (M8–M10 + Gate 3)** | `aethercut-keyer` (8-Pass WGSL GPU Chroma Keyer: `bg_noise=0.000%`, `fg_holes=0.018%`, `35–42 fps` @ 1080p Debug), Color Grading + `.cube` 3D-LUT + Scopes + KLT-Tracker, `aethercut-linter`, Chroma-Inspector v1.1 |
| `8c30495` | **Phase 4 (M11–M14 + Gate 4)** | `aethercut-gfx-native` (`vello_cpu 0.3` + `skrifa 0.49`, 9 Templates, Font-Bundler), `aethercut-gfx-web` (Offline-Isolation + State-Hash-Cache `3 Renders / 297 Hits`), EBU R128 Broadcast Audio (`-16.00 LUFS`, `-14.00 dB` Auto-Duck), Smart-Zoom, PII-Human-Signoff-Gate, i18n/SRT/WebVTT/Kapitel/`aethercut.lock` |
| `f0fd3d1` | **Live Keyer + Demo** | Live-8-Pass-GPU-Chroma-Keying (`DiagViewMode::KeyedRgba`) direkt in `render_timeline_frame_with_fx` + CLI `aethercut demo` (rendert 10s 1080p30 Beispielvideo in `demo_output/`) |
| `7b9dad2` | **Studio UI v1** | Komplettes **DaVinci Resolve Studio Pro-NLE Web-UI** (`web-inspector/`) + Live-API-Endpoints `/api/project` (Media Pool & Marker) und `/api/scopes` (Luma-Histogramm & RGB-Parade) |
| `d69023e` | **Session Handoff** | `README.md` aktualisiert und `HANDOFF.md` für nahtlose Session-Übergabe angelegt |
| `edb8aa4` | **Studio UI v2 + Release** | Interaktives Timeline-Editing (Drag&Drop-Move, Cross-Track, Left/Right-Trim, Blade-Split, Delete, Magnetic Snap, Track Mute/Solo, Transform-Editor, Undo/Redo), Filmstrip-Minibilder (`/api/thumbnail`) & Audio-Wellenformen (`/api/waveform`), synchronisierter Frame-Scrubber & Latest-Seek-Coalescing im WS-Server, FFmpeg-EOF-Decoder-Fix (`at_eof`), `IrOp::MoveClip` + `IrOp::SetTrackMuted` inkl. Unit-Test (**40/40 Tests grün**) & optimierter Release-Build (~`70 ms` Frame-Latenz) |
| `fc40988` | **Studio UI v3 (Audio, Tracks, Color Wheels, Node-Graph, Deliver)** | Synchronisierte 48-kHz-WebAudio-Wiedergabe (`/api/audio/mix` + Master-Mute/Volume/VU-Meter), `+ Video-Spur` / `+ Audio-Spur` & Spur-Löschung (`/api/track/add`, `/api/track/delete`), Medien-Upload & Drag&Drop auf Spuren (`/api/media/upload`, `/api/media/import_path`), Live-GPU-Color-Grading (`shaders/vfx/color_grade.wgsl` im `GpuCompositor`) mit interaktiven **3-Wege Color Wheels** (Lift/Gamma/Gain + Exposure/Contrast/Saturation/Temp/Tint, `/api/color/preview` & `/api/color/commit`), visueller **Fusion FX Node-Graph** (`/api/fx/toggle`, `/api/fx/remove`), **Deliver-Page** mit asynchronem MP4-Export, Live-Fortschrittsbalken, Abbrechen & Download (`/api/export/*`) (**42/42 Tests grün**) |
| `9d8982f` | **Admin & KI-Konfigurations-Center** | Vollbild-Adminbereich (`web-inspector/src/admin.ts` + `crates/aethercut-daemon/src/admin_config.rs`, gitignored `aethercut.admin.json`): Verwaltung lokaler (Whisper, Silero, DeepFilterNet, Ollama, LM Studio, GGUF/ONNX) & Cloud-KI-Provider (Gemini, OpenAI, Anthropic, OpenRouter, Deepgram, ElevenLabs, Custom) inkl. Secret-Masking, Env-Var-Prüfung & Live-Verbindungstest (`/api/admin/test_provider`), 6-Rollen-Aufgaben-Routing, Hardware/GPU/Vorschau-Tuning, Broadcast-Standards (Rec.709, LUFS, Auto-Duck, QC) sowie DSGVO-Offline-Modus („Nur lokale KI“) & `--strict-commercial-licenses` (**44/44 Tests grün**) |
| `ef1c57a` | **Studio UI v4 (Projekt-Manager, Fairlight, Übergänge & Live-KI-Regie)** | Neue atomare IR-Ops (`SetClipBlendMode`, `SetClipAudio`, `SetAudioBus`), **Projekt-Manager** Modal (*Neu/Öffnen/Speichern unter* inkl. Admin-Broadcast-Defaults, `/api/project/*`), **Fairlight 5-Bus Audio-Mixer** (`VOICE/SCREEN/MUSIC/SFX/ATMO` Fader + Mute + Live-EBU-R128-LUFS-Meter & 1-Klick-Mastering, `/api/audio/mixer`, `/api/audio/bus`, `/api/audio/master`), **Clip-Übergangs-, BlendMode- & Audio-Editor** (`/api/clip/properties` + Timeline-Fade-Indikatoren) sowie **Live-KI-Regie-Assistent** (`crates/aethercut-daemon/src/ai_director.rs` + `web-inspector/src/studio_v4.ts`, `/api/ai/*`, gekoppelt an Admin-LLM-Routing für Ollama/LM Studio/Gemini/OpenAI/Anthropic + Offline-Regie-Engine) (**47/47 Tests grün**) |
| `e3073c1` | **Studio UI v5 (Keyframe-Kurven & Fairlight Audio-Editor)** | IR `ClipAudioDsp` + `pan` + `IrOp::SetAudioBusDucking`; `aethercut-audio` `Biquad::low_shelf`, `process_clip_dsp`, `detect_silence_regions`, Constant-Power-Pan & Live-Bus-Sidechain-Ducking in `render_timeline_audio`; REST-APIs `/api/clip/keyframes`, `/api/clip/audio`, `/api/audio/bus_ducking`, `/api/audio/clip_analyze`, `/api/audio/clip_normalize`, `/api/audio/clip_remove_silences`; **Visueller Keyframe-Kurven-Editor** (`web-inspector/src/keyframes.ts`) & **Fairlight Clip Audio-Editor** (`web-inspector/src/audio_editor.ts`) (**49/49 Tests grün**) |
| `5d944c2` | **Studio UI v5.1 (Resizable Panels, Track Heights & Audio Popup)** | Ziehbaren Panel-Splitter (Media Pool, Inspector, Timeline, Spurköpfe), Spurhöhen-Steuerung, umbrochene Inspector-Tabs, Inline-Audio-Volumenkurven auf Timeline-Clips & verschieb-/skalierbares **Audio-Editor-Popup-Fenster** |
| `ad2c04f` | **Projekt-Manager v5.2 (Recent 3+, Pin, Duplizieren, Backup)** | Persistenter Verlauf (`aethercut.recent.json`, Letzte 3+ Projekte + Favoriten-Pin), Duplizieren, Umbenennen, Löschen, Explorer-Reveal & portables Backup-Archiv (`/api/project/duplicate`, `/rename`, `/pin`, `/remove_recent`, `/delete_file`, `/reveal`, `/archive`, `/browse_open`, `/browse_save`) (**50/50 Tests grün**) |
| `7441616` | **Studio Datei-Explorer v5.3 (Firefox-Explorer & Desktop-Guard)** | Integrierter **Studio Datei-Explorer** (`#fs-explorer-modal`, `GET /api/fs/list`, `POST /api/fs/mkdir`) mit Laufwerken (`C:\`/`D:\`), Schnellzugriff, Live-Projektmetadaten, Ordner-Erstellung & Pfad-Kopieren direkt in Firefox; Win32-Desktop-Erkennung (`is_interactive_desktop()`) + `NATIVE_DIALOG_BUSY`-Guard verhindert hängende unsichtbare WinForms-Dialoge auf isolierten Hintergrund-Desktops (`exebox-*`) und schaltet `/api/project/reveal` automatisch auf den Studio Datei-Explorer um (**51/51 Tests grün**) |
| `775c4c6` | **Studio UI v5.4 (Scroll-Erhalt & Draggable Transitionramps)** | `renderTimeline()` nutzt atomare `DocumentFragment`/`replaceChildren()`-Updates inkl. `scrollTop`/`scrollLeft`-Erhalt (0 px Sprung bei Volume-Keyframes); neue interaktive `attachClipTransitionRamps` direkt auf Video-/Grafik-Clips (Rampen- & Eck-Handle-Drag, Live-HUD, Rechtsklick-Entfernen, Doppelklick-Typwechsel) |
| `79df62d` | **Full-Stack Audit Hardening & Linting Suite v5.5 (Paket B #1–#27)** | XSS-Escaping in allen UI-Renderern, `curl --config -` Newline-/URL-Scheme-Härtung, eindeutige `RippleDelete`-IDs, Zero-Panic-Guards (`Animatable`, `FrameRate`, `CubeLut3D`, KLT, Prescan, PII) & 139× Mutex-Poisoning-Schutz, LGPL-Substring-Fix, echte BT.709 `sws_setColorspaceDetails`-Matrix, echte `Wipe`/`Slide`/`DipToColor`/`SoftLight`/`clip.speed`-Unterstützung, Audio-Fade-Out & J-Cut-Keyframe-Fix + A/V-Ripple-Sync, Export-`catch_unwind` + `ServeFile`-MP4-Streaming + Streaming-SHA256, `URL.revokeObjectURL` + Projektwechsel-Cache-Reset, adaptiver Timecode-Ruler (0 Überlappung), `try/catch` in Async-Handlern, Zero-Copy-Seek-Decoder + `LoadOp::Clear`, Modal-Shortcut-Guards, `pointercancel`-Cleanup, atomares `POST /api/track/solo` & `scale_xy`-Undo, Firefox-Scrollbars, **0 Clippy-Warnings (`-D warnings`)** inkl. `Box<Clip>` & `[workspace.lints]` + `rustfmt.toml`, striktes `tsconfig.json`, `@biomejs/biome` (TS+CSS) & `scripts/check-all.ps1` (**52/52 Tests grün**) |
| `020281b` | **Model Downloader & Live Captions v5.6** | 1-Klick-Modell-Downloader im Admin-Center (`model_downloader.rs`, Live-Fortschritt, Abbruch, Streaming-SHA-256, strikte Offline-/Loopback-/Lizenz- & Zip-Slip-Guards) + `Untertitel`-Tab (`captions.ts`, Live-Transkription, SRT/WebVTT, native Karaoke-Wort-Spur, Retake- & Stille-Auto-Schnitt); 11 unabhängige Review-Findings behoben (**55/55 Tests grün**) |
| `460854c` | **Deliver Presets, Sidecars & Multi-Cam Sync v5.7** | Deliver-Presets (YouTube 1080p/4K, **9:16 Reels/Shorts**, 1:1, 720p) mit uniformem Canvas-Reframing (`cover`/`fit`/`stretch` inkl. Untertitel-Schutz), direkter SRT/WebVTT/Kapitel-Sidecar-Export & `Sync`-Tab (`deliver_sync.ts`, VAD + GCC-PHAT + RANSAC inkl. `drift_ppm`); 8 unabhängige Review-Findings behoben (**56/56 Tests grün**) |
| `bb9e89d` | **WGSL GPU Transitions v5.8** | Dedizierter WGSL-Compute-Shader `shaders/vfx/transitions.wgsl` (`Zoom` Radial-Blur, `WhipPan` Directional-Blur, `LumaMatte`, `Wipe`, `Slide`, `DipToColor`) direkt in `GpuCompositor` (`Rgba16Float` Linear Rec.709), IR `TransitionKind`-Erweiterung, KI-Regie-Integration, Inspector- & Rampen-Zyklus; 6 unabhängige Review-Findings behoben (**56/56 Tests grün**) |
| `75c2ac2` | **Cross-Platform Installers & Runtime Portability v5.9** | Schreibbares Per-User-Datenverzeichnis (`app_paths.rs`: `%LOCALAPPDATA%\AetherCut` / `~/Library/Application Support/AetherCut`), exe-relatives `web-inspector/dist`, Single-Instance-Launcher (`aethercut launch`), macOS VideoToolbox/AudioToolbox HW-Encoding, Windows Setup-Wizard (`dist/AetherCut-Setup-0.1.0-win64.exe` via Inno Setup 6 inkl. LGPL-FFmpeg + App-Local MSVC CRT `vcruntime140*.dll` + `llvm-objdump`-Closure-Check), Portable-ZIP + `install-portable.ps1`/`uninstall-portable.ps1`, macOS `.app`/`.dmg`-Packager (`scripts/package-macos.sh`) & GitHub Actions Multi-OS CI (`.github/workflows/release.yml`); alle 15 Review-Findings behoben + Clean-PATH E2E-Installer-Test bestanden (**58/58 Tests grün**) |
| `HEAD` | **Pro KI-Audiomastering v5.10** | Abwärtskompatibles `MasterBusDsp` + `MasterEqBand` + `IrOp::SetMasterAudioDsp` (`enabled: false` Default); neue Engine `crates/aethercut-audio/src/mastering.rs` (STFT `rustfft` Spektral-/SNR-/Goertzel-50/60-Hz-Hum-/EBU-Tech-3342-LRA-/Phasen-Analyse, KI-Mastering-Planer + Referenz-EQ-Matching für 6 Profile, Zero-VRAM STFT Wiener-Denoiser, Vocal Rider / Auto-Leveler, phasen-kohärenter 3-Band LR4 Multiband Soft-Knee-RMS-Kompressor, Split-Band De-Esser, Mid/Side-Imager + Bass-Mono, Analog Tape Warmth, dynamischer Voice-Carve Sidechain-EQ, 2-Pass EBU R128 + `O(N)` 4×-Oversampled Lookahead True-Peak-Limiter); WYSIWYG-Integration in `render_timeline_audio` (Live-Preview & MP4-Export identisch), lautheits-gematchter A/B-Endpunkt (`/api/audio/mix?bypass_master=1`), `/api/audio/master/{analyze,auto,config}`, MCP-Tool `audio.ai_auto_master`, KI-Regie-Integration & Fairlight Pro-UI mit 32-Band-RTA, Phasenkorrelation, Diagnose-Liste & Master-Chain-Feintuning (**64/64 Tests grün**) |

---

## 4. Aktueller Projekt-Output & Laufende Dienste
- **Gerendertes 1080p30-Beispielvideo** (in `.gitignore`, lokal vorhanden):
  - `demo_output/aethercut_demo_1080p30.mp4` (1920×1080, 30 fps, Rec.709 `1-1-1`, 48 kHz AAC, `-16.00 LUFS`, 4,9 MB)
  - `demo_output/contact_sheet_4x3.png` & `demo_output/chroma_4up_diag.png`
  - `demo_output/aethercut_demo.srt`, `.vtt`, `.chapters.txt`, `demo_project.json`
- **Verifizierte Praxis-Produktion (Zwischentest `HÜ05`, externer Kursordner):**
  - `D:\A_FIRMEN\A_Bitdynamo\2026\Kunden\UNISalzburg\KI2_55Plus\WS2627\Aufgaben\HÜ05\aethercut_weihnachten\Weihnachten_im_Wandel_der_Zeit_AetherCut.mp4` (39,0 s, 720p24 Rec.709, 4 chronologische Epochen `e1–e4` 1850–2026, A/B-Linear-Light CrossDissolves, 4 Epochen-Bauchbinden + Intro/Outro, Schnee-/Gold-Bokeh-/Übergangs-Sternenstaub-FX, GPU-Grading, 48-kHz-Weihnachts-Soundtrack, 0 Clipping) + zugehöriges AetherCut-Projekt `weihnachten_zeitraffer.aethercut.json`
- **Web-Inspector-Endpunkte (`crates/aethercut-daemon/src/web_server.rs`, Port `7842`, Release-Binary `target/release/aethercut.exe`):**
  - `GET /api/bootstrap`, `GET /api/summary`, `GET /api/project`, `GET /api/scopes?tick=`, `GET /api/frame?tick=&max_w=`, `GET /api/lint`
  - `GET /api/thumbnail?asset_id=&tick=&w=&h=` (PNG-Cache mit dunklem Studio-Checkerboard für transparente Overlays), `GET /api/waveform?asset_id=&bins=` (gecachte Audio-Peaks) & `GET /api/audio/mix` (revisions-gecachter 48-kHz-Stereo-WAV-Mix)
  - `POST /api/timeline/move`, `POST /api/timeline/trim`, `POST /api/timeline/split`, `POST /api/timeline/delete`, `POST /api/timeline/place`
  - `POST /api/track/add`, `POST /api/track/delete`, `POST /api/track/mute`, `POST /api/media/upload`, `POST /api/media/import_path`
  - `POST /api/clip/transform`, `POST /api/clip/properties` (BlendMode, Transitions In/Out, Clip-Audio), `POST /api/clip/keyframes` (Bezier/Spring-Keyframes für Transform & Audio-Gain), `POST /api/clip/audio` (Pan, Fades, J-/L-Cut, 3-Band EQ/HPF/Comp/Gate/De-Esser), `POST /api/project/undo`, `POST /api/project/redo`
  - `GET /api/project/list`, `POST /api/project/new`, `POST /api/project/open`, `POST /api/project/save`, `POST /api/project/save_as`, `POST /api/project/duplicate`, `POST /api/project/rename`, `POST /api/project/pin`, `POST /api/project/remove_recent`, `POST /api/project/delete_file`, `POST /api/project/reveal`, `POST /api/project/archive`, `POST /api/project/browse_open`, `POST /api/project/browse_save`
  - `GET /api/fs/list?path=&filter=` & `POST /api/fs/mkdir` (Studio Datei-Explorer: Laufwerke, Schnellzugriff, Ordner-Navigation, Live-Projekt-Metadaten, Desktop-Erkennung & Ordner-Erstellung)
  - `GET /api/audio/mixer` (Live EBU R128 LUFS/TruePeak/LRA/SNR/Phase/RTA + Bus- & Master-DSP-Status), `POST /api/audio/bus`, `POST /api/audio/bus_ducking`, `POST /api/audio/master`, `GET /api/audio/master/analyze`, `POST /api/audio/master/auto`, `POST /api/audio/master/config`, `GET /api/audio/mix?bypass_master=1` (lautheits-gematchter A/B-Vergleich), `GET /api/audio/clip_analyze`, `POST /api/audio/clip_normalize`, `POST /api/audio/clip_remove_silences`
  - `GET /api/ai/status`, `POST /api/ai/chat` (Live-KI-Regie über Admin-Routing + Offline-Regie-Engine)
  - `POST /api/color/preview` (GPU QOI + `X-AetherCut-Scopes`), `POST /api/color/commit`, `POST /api/fx/toggle`, `POST /api/fx/remove`
  - `POST /api/export/start`, `GET /api/export/status/{id}`, `POST /api/export/cancel/{id}`, `GET /api/export/download/{id}`
  - `GET/POST /api/admin/config` (maskierte API-Keys + Live-Hardware-Telemetrie), `POST /api/admin/reset`, `POST /api/admin/test_provider` (Live-Ping / Modell-Discovery / Dateiprüfung)
  - `GET/POST /api/comments`, `POST /api/comments/{id}/resolve`, `POST /api/branch/checkout`
  - `POST /api/chroma/prescan`, `POST /api/chroma/preview` (QOI + `X-AetherCut-Chroma-Metrics`), `POST /api/chroma/commit` (1 atomarer OCC-Patch)
  - `WS /ws` (Origin-Check gegen CSWSH + Session-Token im 1. Frame + Latest-Seek-Coalescing via `tokio::select!` & `spawn_blocking` + 20-Byte Binary Header + lossless QOI inkl. optionalem 960px Scrub-Draft + 1080p Auto-Settle)
- **39 MCP-Tools (`crates/aethercut-mcp/src/server.rs`):** Vollständiger Katalog über `tool_catalog()` (Project/Undo/Branch, Media Import/Sync/Transcribe/Retakes/Slides/Greenscreen, Timeline Cuts/Silences, FX Chroma/Layout/Smart-Zoom, Native & Web Motion Graphics, Broadcast & Pro AI Audio Mastering, Scopes/Chroma-Diag/PII/Lint, Review-Pins, i18n/SRT/Archive, Video Export & Jobs).

---

## 5. Status des Backlogs
Alle 3 bisherigen Backlog-Punkte (1-Klick-Modell-Downloader & Live-Untertitel/Karaoke, Deliver-Presets/Sidecars/Multi-Cam-Sync-UI, WGSL-GPU-Übergänge `Zoom`/`WhipPan`/`LumaMatte`/`Wipe`/`Slide`/`DipToColor`) sind vollständig umgesetzt, unabhängig reviewt und getestet.

Nächste optionale Ausbaustufen (Phase 5 / Scale):
1. **Release-Binary neu bauen** (`cargo build --release --bin aethercut`) für produktive Praxis-Produktionen.
2. **Phase-5-Optionen:** OTIO-Import/Export, OpenColorIO v2 / ACES, oder neue reale Praxis-Videoproduktionen.

---

## 6. Kopierfertiger Start-Prompt für eine frische Chat-Session
```text
Lies zuerst D:\A_AI_Experi\antigravity\Aethercut\HANDOFF.md und README.md, um den vollständigen Projektstand von AetherCut zu übernehmen.
Wichtig:
- Repo-Pfad: D:\A_AI_Experi\antigravity\Aethercut
- Standard-Browser: immer Mozilla Firefox
- Windows PowerShell 5.1 (kein && / ||) und immer den FFmpeg-PATH-Präfix aus HANDOFF.md für Cargo-Befehle verwenden.

Nächste Aufgabe: <hier dein nächstes Ziel eintragen, z. B. "Baue den 1-Klick-Modell-Downloader + Live-Whisper/Auto-Untertitel-Workflow" oder "Baue den visuellen Keyframe-Kurven-Editor & WGSL-Wipe/Slide-Übergänge">.
```
