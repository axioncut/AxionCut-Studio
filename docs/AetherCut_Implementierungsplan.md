# AetherCut – Operativer Implementierungsplan (Must-Have Phasen 1–4)

**Ziel-Repository:** `D:\A_AI_Experi\antigravity\Aethercut`  
**Ziel-Entwicklungsrechner:** Windows 11, Intel i7-9750H (6C/12T), 16 GB RAM, NVIDIA GTX 1660 Ti (6 GB VRAM, Turing NVDEC/NVENC), Mozilla Firefox  
**Grundlagen:** [AetherCut_Spezifikation.md](file:///d:/A_FIRMEN/A_Bitdynamo/2026/Kunden/UNISalzburg/KI2_55Plus/WS2627/Aufgaben/AetherCut_Spezifikation.md) (v2.1) & [AetherCut_MustHave_Phasenplan.md](file:///d:/A_FIRMEN/A_Bitdynamo/2026/Kunden/UNISalzburg/KI2_55Plus/WS2627/Aufgaben/AetherCut_MustHave_Phasenplan.md)  
**Verbindliche Entscheidungen:** BtbN LGPL-Shared FFmpeg + `ffmpeg-next` | Pure-Rust STT (`whisper-rs` `large-v3-turbo-q5_0` + `ort`) | 100% Commercial-Safe Defaults | Firefox-stabiler Web-Inspector (WebCodecs + WebGL2/Canvas2D)

---

## 1. Kritischer Pfad & Meilenstein-Abhängigkeiten (M0 → M14)

```mermaid
flowchart LR
    M0["M0: Setup, LGPL-FFmpeg & Fixtures"] --> M1["M1: aethercut-ir (Ticks, OCC, Undo)"]
    M0 --> M2["M2: aethercut-io (VFR-Index, HW I/O)"]
    M1 --> M3["M3: gpu-core + audio-core"]
    M2 --> M3
    M3 --> M4["M4: MCP + Daemon (Gate 1)"]

    M4 --> M5["M5: inference (whisper-rs + ort)"]
    M5 --> M6["M6: ingest (VAD+GCC-PHAT, Retakes, PDF)"]
    M4 --> M7["M7: Firefox Web-Inspector v1"]
    M6 --> Gate2["Gate 2: Sync + Text-Schnitt + Review"]
    M7 --> Gate2

    Gate2 --> M8["M8: 8-Pass GPU Chroma Keyer"]
    M8 --> M9["M9: Color, Scopes, VFX & KLT-Tracker"]
    M8 --> M10["M10: Linter + Chroma-Inspector (Gate 3)"]
    M9 --> M10

    M10 --> M11["M11: vello_cpu + Parley + Taffy + Templates"]
    M10 --> M12["M12: chrome-headless-shell Bridge"]
    M10 --> M13["M13: DeepFilterNet 3, 2-Pass LUFS, Smart-Zoom, PII-OCR"]
    M11 --> M14["M14: i18n, Archive & E2E-Abnahme (Gate 4)"]
    M12 --> M14
    M13 --> M14
```

---

## 2. Ziel-Repository-Struktur (`D:\A_AI_Experi\antigravity\Aethercut`)

```text
D:\A_AI_Experi\antigravity\Aethercut\
├── Cargo.toml                         # Rust Workspace (Edition 2024 / MSRV 1.85+)
├── Cargo.lock
├── .gitignore
├── scripts/
│   ├── setup-dev-windows.ps1          # Prüft/Installiert rustup, LLVM, CMake, VS C++ SDK
│   ├── setup-ffmpeg-lgpl.ps1          # Lädt BtbN LGPL-Shared Dev-Bundle (gepinnte 7.1.x Serie)
│   ├── audit-lgpl.ps1                 # CI/Build-Check: blockt GPL-Symbole (x264/x265)
│   └── gen-test-fixtures.ps1          # Erzeugt deterministische Test-Clips (VFR, Greenscreen, Sync, PDF)
├── third_party/                       # gitignored: ffmpeg-lgpl/, pdfium/, models/, chromium/
├── shaders/                           # WGSL-Shader-Bibliothek (Unit-testbar via naga-Validator!)
│   ├── core/                          # ycbcr_to_linear, transform_blend, dissolve_dip, linear_to_nv12
│   ├── keyer/                         # 8 Passes: upsample, denoise, ibk, dual_matte, refine, despill, comp, diag
│   └── vfx/                           # color_grade, lut3d, scopes, blur_kawase, glow, mosaic, transitions
├── templates/
│   ├── native/                        # JSON-Presets (Lower Third, Kapitelkarte, Merke-Box, Captions)
│   └── web/                           # Offline-HTML-Bundles (KaTeX, Shiki-Code-Diff, Mermaid/Chart.js, Tabellen)
├── crates/
│   ├── aethercut-ir/
│   ├── aethercut-io/
│   ├── aethercut-gpu/
│   ├── aethercut-audio/
│   ├── aethercut-mcp/
│   ├── aethercut-daemon/
│   ├── aethercut-inference/
│   ├── aethercut-ingest/
│   ├── aethercut-keyer/
│   ├── aethercut-linter/
│   ├── aethercut-gfx-native/
│   └── aethercut-gfx-web/
├── web-inspector/                     # Vite + TypeScript + WebCodecs + WebGL2/Canvas2D (Firefox-first)
└── tests/
    ├── e2e/                           # End-to-End MCP-Agent-Szenarien (Phase 1–4)
    └── golden/                        # Referenz-Frames & Metrik-Toleranzen (SSIM/PSNR/LUFS)
```

---

## 3. Phase 0 – Environment-Bootstrap & Test-Fixtures (M0)

### M0: Rechner-Setup, Repo-Init & LGPL-FFmpeg-Verifikation
- **Voraussetzungen auf diesem Rechner installieren:**
  1. `rustup` (`x86_64-pc-windows-msvc`), `LLVM` (für `clang`/`libclang` von `bindgen`), `CMake` (für `whisper-rs` / native C-Crates).
  2. Prüfen, ob in **Visual Studio Build Tools 2019** die Komponente *Desktopentwicklung mit C++* + *Windows 10/11 SDK* aktiv ist (sonst nachinstallieren).
- **LGPL-FFmpeg-Setup (`scripts/setup-ffmpeg-lgpl.ps1`):**
  - Lädt gezielt ein zur `ffmpeg-next`-Version passendes **BtbN `win64-lgpl-shared` Release** (z. B. FFmpeg `7.1.x`, weil `ffmpeg-next` erfahrungsgemäß auf 7.1.x statt brandneuem 8.1 stabil kompiliert) nach `third_party/ffmpeg-lgpl/`.
  - Schreibt eine lokale `.cargo/config.toml` mit `FFMPEG_DIR` und `LIBCLANG_PATH`, sodass `cargo test` out-of-the-box baut.
  - `scripts/audit-lgpl.ps1` prüft `avcodec-*.dll` und `ffmpeg -buildconf`, dass `--enable-gpl` **nicht** aktiv ist.
- **Synthetische Test-Fixtures (`scripts/gen-test-fixtures.ps1`):**
  - `vfr_screencast.mkv`: 10 s 1080p VFR-Video mit Frame-Counter + variablen PTS-Lücken (simuliert OBS/Zoom).
  - `greenscreen_synthetic.mp4`: 5 s 1080p 4:2:0 mit ungleichmäßigem Grün-Gradienten, weichen Haar-Linien, grünem Spill auf Hautton und weißem Brillen-Highlight (`RGB > 0.95`).
  - `sync_cam.mp4` + `sync_ext_mic.wav`: Identisches Sprach-/Testsignal, aber externes Mikro um `+1.37 s` verschoben und `+50 ppm` zeitlich gedriftet + 2 s Stille am Anfang.
  - `demo_slides.pdf`: 3-seitige Vektor-Testfolie mit weißem Hintergrund (`#FFFFFF`) und Corporate-Farben.
- **Abnahme M0:** `cargo check --workspace` grün, `audit-lgpl.ps1` grün, alle 4 Fixtures generiert.

---

## 4. Must-Have Phase 1 – Deterministischer Schnitt-Kern & MCP (M1–M4)

### M1: Projekt-IR, OCC-Transaktionen & Undo-Tree (`crates/aethercut-ir`)
- **Dateien:** `time.rs`, `schema.rs`, `dag.rs`, `anim.rs`, `ops.rs`, `undo.rs`, `persist.rs`.
- **Kern-Crates:** `serde`, `serde_json`, `schemars`, `indexmap`, `uuid`, `thiserror`.
- **Implementierung:**
  - `Tick = i64` mit `TICKS_PER_SEC = 7_056_000_000`; `RationalTime` mit `i128`-Konvertierung für `fps_num/fps_den`, `µs`, Audio-Samples und 5-Frame-NTSC-Audio-Kadenz.
  - `ProjectDocument`, `CanvasSpec`, `Track`, `Clip` (inkl. `ClipAudioSpec` für J-/L-Cuts), `EffectDag` (Zyklus-Prüfung per Kahn-Toposort!), `Animatable<T>` (`Static`, `Keyframes` mit Linear/Hold/CubicBezier/Spring).
  - `IrStore::apply_transaction(base_revision_id, ops, dry_run)` mit Optimistic Concurrency Control, persistentem Undo-Tree + Branch-Checkout, atomarem Save (`.tmp` → `fsync` → `rename`) und `Arc<ProjectDocument>` CoW-Snapshots.
- **Tests:** Property-Tests für `i128`-Timebase (kein Overflow bei 10h-Video), DAG-Zyklus-Ablehnung, OCC-Konflikt-Test, Crash-Safe-Persistenz-Test, generiertes `project_schema_v1.json`.

### M2: Hardware-I/O & Pflicht-VFR-PTS-Index (`crates/aethercut-io`)
- **Dateien:** `probe.rs`, `vfr_index.rs`, `decoder_pool.rs`, `hw_context.rs`, `encoder.rs`, `color_tags.rs`.
- **Kern-Crates:** `ffmpeg-next`, `rusqlite` (`bundled`, `WAL`), `lru`, `sha2`.
- **Implementierung:**
  - Paket-Scan ohne Dekodierung → SQLite-Tabelle `frame_index(asset_hash, stream_idx, pkt_idx, pts_tick, dts_tick, is_keyframe)`.
  - `DecoderPool` (LRU max. 4 offene Instanzen auf 16 GB RAM): `get_frame_at(asset_id, target_tick)` via Nearest-Previous-PTS Hold, `AVHWDeviceContext` (`D3D11VA`/`CUDA` auf GTX 1660 Ti, automatischer CPU-Fallback bei 10-bit 4:2:2 / AV1).
  - `VideoEncoder`: NVENC H.264/H.265 (`h264_nvenc` / `hevc_nvenc`) + Software-Fallback (`libvpx` / `libsvtav1` / `prores_ks`), Pflicht-Schreiben von `bt709` (`1-1-1`, TV-Range) + Audio-AAC/PCM-Muxing + GOP-Segment-Checkpoints.
- **Tests:** Exaktes Frame-Lookup auf `vfr_screencast.mkv` (0 Frames Versatz an PTS-Sprüngen), Roundtrip-Decode→NVENC-Encode, `ffprobe`-Assertion auf `color_primaries=bt709` / `color_trc=bt709` / `color_space=bt709`.

### M3: GPU-Linear-Compositor, VRAM-Arbiter & Audio-Basis (`crates/aethercut-gpu`, `crates/aethercut-audio`)
- **Kern-Crates:** `wgpu`, `naga` (CI-Shader-Validierung!), `bytemuck`, `qoi`, `png`, `rubato`.
- **Implementierung `aethercut-gpu`:**
  - `GpuContext` wählt `PowerPreference::HighPerformance` (DX12 → GTX 1660 Ti).
  - `VramArbiter` (Auto-Cap 70% freier VRAM ≈ 3,4 GB) + `TexturePool` (`Rgba16Float` Default) + `PhaseLock::Render` vs. `PhaseLock::Ingest`.
  - WGSL-Shader (`shaders/core/`): `ycbcr_to_linear.wgsl`, `transform_blend.wgsl` (Linear Premultiplied Porter-Duff `Over` + Blend Modes), `dissolve_dip.wgsl`, `linear_to_nv12.wgsl`.
  - `FrameRenderer::render_frame(snapshot: Arc<ProjectDocument>, tick: Tick) -> RenderedFrame`.
- **Implementierung `aethercut-audio`:**
  - Pull-basierter 48 kHz / 32f Graph, `rubato` Sinc-Resampler für fremde Sample-Rates, automatische **5 ms Equal-Power-Crossfades** an Clip-Grenzen, J-/L-Cut-Offset-Auflösung.
- **Tests:** Alle WGSL-Shader laufen durch `naga`-Validierung; Test für Linear-Premultiplied-Blending (keine dunklen Säume); Audio-Knackser-Test (max. Sample-zu-Sample-Sprung an Schnittgrenze unter Schwelle).

### M4: MCP-Server, CLI-Daemon & Contact-Sheet-Inspektion (`crates/aethercut-mcp`, `crates/aethercut-daemon`)
- **Kern-Crates:** `rmcp`, `tokio`, `clap`, `tracing`, `uuid`.
- **Implementierung:**
  - `aethercut-daemon`: Startet als MCP-STDIO-Server oder Hintergrund-Daemon (`aethercut serve`).
  - `system.capabilities`: Meldet GPU (GTX 1660 Ti), VRAM, HW-Codecs + führt beim Erststart einen **10-Frame-1080p-Mikrobenchmark** durch und cached ihn.
  - MCP-Tools Phase 1: `project.*`, `media.import/probe`, `timeline.*`, `inspect.render_frame` (QOI/PNG < 150 ms), `inspect.render_contact_sheet` (4×3 Grid mit Timecode-Overlay), `render.export_video` (SEP-2663 Task + `notifications/progress` + `jobs.status`/`jobs.cancel` Polling-Fallback).
- **Gate 1 (End-to-End-Abnahme Phase 1):** Automatischer Test lässt einen MCP-Client `vfr_screencast.mkv` + `greenscreen_synthetic.mp4` importieren, mit J-Cut & Dissolve schneiden, Contact-Sheet abrufen und farbtreues MP4 via NVENC exportieren (SSIM ≥ 0.995 gegen Golden-Frame, `ffprobe` bestätigt Rec.709-Tags & A/V-Länge).

---

## 5. Must-Have Phase 2 – Media Intelligence, Multi-Stream-Sync & Firefox Web-Inspector v1 (M5–M7)

### M5: Pure-Rust-Inferenz-Core mit strikter VRAM-Sequenzierung (`crates/aethercut-inference`)
- **Kern-Crates:** `whisper-rs` (Vulkan/CUDA-Feature), `ort` (ONNX Runtime DirectML/CUDA/CPU), `reqwest` (Model-Downloader mit SHA-256 + Lizenz-Manifest).
- **Implementierung:**
  - `ModelManager` mit `--strict-commercial-licenses` (Default `ON`), SHA-256-Verifikation & On-Demand-Download nach `third_party/models/`.
  - `TranscriptProvider`-Trait: Default = **`whisper-rs` (`large-v3-turbo-q5_0`, MIT, ~1,6 GB VRAM)** + **`ort` Silero VAD (MIT)** + **`ort` `wav2vec2` CTC Alignment (Apache-2.0)** + Pausen-/Füllwort-Heuristik.
  - **VRAM-Lifecycle:** Acquire `VramArbiter::acquire_ingest()` → Load Whisper → Run → Drop Whisper → Load wav2vec2 → Align → Drop wav2vec2 → Release Lock. **Peak-VRAM bleibt < 2,2 GB!**
- **Tests:** Transkription + Wort-Alignment auf deutschem Test-Clip; `nvidia-smi`/Allocator-Check bestätigt VRAM-Freigabe nach Ingest.

### M6: Multi-Stream-Sync (VAD + GCC-PHAT + RANSAC), Retakes & Folien-Ingest (`crates/aethercut-ingest`)
- **Kern-Crates:** `rustfft`, `pdfium-render`, `rusqlite`.
- **Implementierung:**
  - **Auto-Sync:** Silero-VAD liefert 3–5 aktive Sprachfenster → GCC-PHAT (`rustfft`, 8 kHz Coarse → 48 kHz Fine + Parabel-Interpolation) → RANSAC-Linear-Regression berechnet `(start_offset_tick, drift_ppm)` → `rubato` kompensiert Drift; Konfidenz-Gate (`SYNC_LOW_CONFIDENCE`); stumme Screencasts erhalten `timeline.set_sync_anchor`.
  - **Retake-Detection & Text-Schnitt:** Gruppiert wiederholte Sätze (`retake_group`), implementiert `timeline.cut_by_transcript`, `timeline.remove_silences` und optionalen *Micro-Punch-In* (108%).
  - **Folien-Ingest:** `pdfium-render` rastert `demo_slides.pdf` verlustfrei auf Zielauflösung; nativer SVG/Markdown-Ingest.
- **Tests:** Sync-Test auf `sync_cam.mp4` + `sync_ext_mic.wav` (`+1.37 s`, `+50 ppm` Drift) muss Offset auf **< 2 ms** und Drift auf **< 5 ppm** exakt rekonstruieren!

### M7: Firefox-Nativer Web-Inspector v1 (`web-inspector/` + `aethercut-daemon`)
- **Backend-Crates:** `axum` (HTTP + WebSocket auf `127.0.0.1:7842`).
- **Frontend-Stack:** Vite + TypeScript (minimalistisch, zero-bloat), Web Worker mit `WebCodecs VideoDecoder` + **WebGL2 / 2D-Canvas** (100% stabil in Mozilla Firefox!).
- **Protokoll & Security:**
  - Strikte `Origin`-Validierung (`http://127.0.0.1:7842`) gegen CSWSH + Session-Token im ersten WS-Handshake-Frame.
  - Live-Scrubbing über **20-Byte Binary-Header + rohe H.264-Proxy-Pakete** (kein fMP4-Muxing!); Pause-Vollbild in **QOI (< 25 ms)**.
  - UI: Frame-Player (J/K/L, Frame-Step), Timeline-Minimap, räumliche Klick-Kommentare `(tick, x_norm, y_norm, text)` → MCP `review.get_human_comments` / `review.request_human_signoff`, A/B-Branch-Umschalter.
- **Gate 2 (Abnahme Phase 2):** Öffnen in **Mozilla Firefox** auf diesem Rechner → flüssiges Scrubbing (< 50 ms), Setzen eines Klick-Kommentars, Auslesen & Umsetzen durch den MCP-Agenten.

---

## 6. Must-Have Phase 3 – 8-Pass GPU Chroma Keyer, Color, VFX & Linter (M8–M10)

### M8: Korrigierte 8-Pass WGSL GPU Chroma-Keying-Pipeline (`crates/aethercut-keyer`)
- **Shader (`shaders/keyer/`):**
  1. `01_chroma_upsample.wgsl` (Y'CbCr 4:2:0 → 4:4:4 Edge-Aware mit Matrix/Range/Siting → `RGB_Encoded`)
  2. `02_key_denoise.wgsl` (Perceptual Bilateral/Temporal *nur* Key-Branch)
  3. `03_ibk_screen_model.wgsl` (FG-Isolation → Multi-Scale Push-Pull ScreenField / Clean-Plate)
  4. `04_dual_matte.wgsl` (Perceptual Color-Difference + Highlight-Soft-Knee + Bezier-Garbage/Holdout → `RG16F`)
  5. `05_matte_refine.wgsl` (**Core-Only** 3×3 Median + JFA-SDF Choke | **Soft-Only** Clip + Gamma → `FinalAlpha`)
  6. `06_despill_premult.wgsl` (Kamera-IDT → Linear Rec.709 Despill mit `0.2126/0.7152/0.0722` → Premultiply)
  7. `07_lightwrap_shadow_comp.wgsl` (Soft Alpha Shadow auf BG → Porter-Duff `Over` → **Inner-Edge Light Wrap** `clamp(a - blur(a), 0, 1) * a`)
  8. `08_chroma_diag.wgsl` (**`u32`-Fixed-Point-Atomics** für deterministische Metriken + 4-Up QOI `< 25 ms`)
- **Zusatzmodule:** `greenscreen_prescan.rs` (5-Frame-Auto-Kalibrierung) + `auto_place.rs` (GPU-Alpha-Bounding-Box → `presenter_full`, `presenter_pip_corner`, `split_explain`).
- **Tests:** Synthetischer Test auf `greenscreen_synthetic.mp4`: `bg_residual_alpha_pct < 0.2%`, weißes Brillen-Highlight bleibt 100% deckend (`fg_core_hole_pct == 0%`), Haar-Soft-Matte erhalten, **Benchmark auf GTX 1660 Ti: ≥ 60 fps bei 1080p `Rgba16Float`!**

### M9: Color Grading, Scopes, VFX-Bibliothek & KLT-Tracker (`crates/aethercut-gpu`)
- **Shader (`shaders/vfx/`):**
  - **Color:** Primary Grading, Secondary HSL-Qualifier, tetraedrische `65³` `.cube` 3D-LUTs, Shot-to-Shot Auto-Color-Match, Dual-Branch-Schutz (Folien/Screencasts unberührt!), GPU-Scopes (Histogramm/Waveform/Vectorscope als QOI + JSON).
  - **VFX & Transitions:** Dual-Kawase/Gaussian/Directional/Radial Blur, Sharpen/Unsharp Mask, Glow/Bloom, Film Grain, Vignette, Drop Shadow, Mosaic/Pixelate, Corner-Pin/2.5D, Motion Blur, Wipe/Slide/Whip Pan/Zoom/Luma Matte.
  - **Masken & Tracker:** Bezier-Masken-Rasterizer + reiner Rust/WGSL **KLT + Planar-Homography-Tracker** (100% kommerziell frei).
- **Tests:** Golden-Frame-SSIM-Tests je Effekt + Test, dass weiße Folie `#FFFFFF` hinter dem Presenter exakt `#FFFFFF` bleibt!

### M10: Deterministischer Video-Linter & Web-Inspector Chroma-Modus (`crates/aethercut-linter`, `web-inspector/`)
- **Linter-Regeln:** Gaps/Black-Frames, A/V-Desync, Chroma-Metrik-Schwellwerte, Presenter↔Grafik-Kollisionen, Safe-Zones (16:9 & 9:16), Untertitel-Tempo (> 22 Z/s), `ORPHANED_ANCHOR`, Visual Pacing (> 18 s statisch), `SYNC_LOW_CONFIDENCE`.
- **Web-Inspector Upgrade:** 1-Klick-Toggle (*Final / Alpha / Spill-Status / Schachbrett / Safe-Zones*) + **Coalesced Live-Slider** (60 Hz Preview-Messages, 1 atomarer OCC-Patch bei `pointerup`).
- **Gate 3 (Abnahme Phase 3):** Agent kalibriert `greenscreen_synthetic.mp4` eigenständig über `inspect.chroma_diagnostic` vor `demo_slides.pdf`, Linter meldet 0 Errors, Live-Slider in Firefox aktualisieren die Vorschau in < 40 ms.

---

## 7. Must-Have Phase 4 – Dual-Motion-Graphics, Erklär-Suite, Audio Pro & i18n (M11–M14)

### M11: Native Rust 2D-Vektor-, Typografie- & Animations-Engine (`crates/aethercut-gfx-native`)
- **Kern-Crates:** `vello_cpu` (SIMD-multithreaded), `parley` (HarfRust + `icu4x`), `taffy` (Flexbox Auto-Layout), `velato` (Lottie), `usvg`/`vello_svg`.
- **Implementierung:**
  - `sRGB → Linear Rec.709` Premultiplied-Alpha-Konvertierung + Upload-Cache in `wgpu`.
  - Pflicht-**Font-Bundler** (`project/assets/fonts/` + SHA-256 in `aethercut.lock`).
  - Animations-Engine: Keyframes, Spring-Physics, Staggering, `trim_path`-Pfeile/Einkreisungen, **Wort-Anker (`word_id`)**.
  - Built-in Erklär-Templates: Lower Thirds, Kapitelkarten, Lernziel-/Merke-Boxen, Word-Level-Untertitel (Clean-Edu-Box/Karaoke), Shortcut-Badges, Klick-Ripples, Fortschrittsbalken.
- **Tests:** Text-Überlauf-Test (langer deutscher Titel skaliert/umbricht sauber via Taffy ohne Clipping), Golden-Frame-Test für Antialiasing auf hellem & dunklem Hintergrund.

### M12: Offline-Isolierte, Deterministische HTML/SVG/Canvas-Bridge (`crates/aethercut-gfx-web`)
- **Kern-Crates:** `chromiumoxide` (oder leichtgewichtiger eigener Tokio-CDP-Client über `tokio-tungstenite`).
- **Implementierung:**
  - On-Demand-Downloader für `chrome-headless-shell` (~160 MB → `third_party/chromium/`); Worker-Cap: max. 2 Tabs auf 16 GB RAM.
  - **Gehärtete Offline-Isolation:** Aktive Chromium-Sandbox + `--host-resolver-rules="MAP * ~NOTFOUND, EXCLUDE 127.0.0.1"` + `--proxy-server="http://127.0.0.1:0"` + CDP `Fetch.enable` + Pflicht-Flags (`--deterministic-mode --run-all-compositor-stages-before-draw --disable-threaded-animation --disable-checker-imaging`).
  - Single-Clock-Contract (`await window.__AETHER_RENDER_FRAME__({ frame, timeSec, props })` + `document.fonts.ready`), Runtime-Probe für `BeginFrameControl` mit `Page.captureScreenshot`-Fallback, **State-Hash-Cache**.
  - Vorinstallierte Offline-Templates (`templates/web/`): **KaTeX**, **Shiki-Code-Diffs**, **Mermaid/Chart.js**, **Tabellen**.
- **Tests:** Netzwerk-Ausbruch-Test (Template versucht `fetch("https://example.com")` → muss hart blockiert werden!), Cache-Hit-Test (10s-Folie mit 3 Schritten = exakt 3 gerenderte Frames).

### M13: Broadcast-Audio-Pro, Smart-Zoom & Change-Triggered PII-Redaktion (`crates/aethercut-audio`, `crates/aethercut-ingest`)
- **Kern-Crates:** `deep-filter` / `tract` (DeepFilterNet 3, MIT/Apache-2.0), `ebur128`, `signalsmith-stretch`, `ort` (RapidOCR/PaddleOCR Apache-2.0).
- **Implementierung:**
  - **Broadcast-Voice-Chain:** HPF 80 Hz → DeepFilterNet 3 (CPU, 0 MB VRAM) → 4-Band-Parametric-EQ → Kompressor → De-Esser → **Sidechain Auto-Ducking** (120 ms Lookahead auf `Music Bus`) → **2-Pass EBU R128 + True-Peak-Brickwall-Limiter (-1.0 dBTP)**.
  - Beat-Grid-Detection, Voice-EQ-Matching über Aufnahmetage, `signalsmith-stretch` für Speed-Ramps.
  - **Smart Zoom & Pan + Spotlight-Dimming** auf ROI-Boxen.
  - **Change-Triggered PII-OCR-Blur:** Frame-Diff-Trigger → lokales ONNX-OCR + Regex/NER (E-Mails, API-Keys, Passwörter) → Mosaic/Blur-Masken + **verpflichtendes Human-Signoff-Gate** im Linter.
- **Tests:** Loudness-Regressionstest (Export landet bei `-16.0 ± 0.5 LUFS` und `True Peak ≤ -1.0 dBTP`), PII-Test auf Screencast mit Fake-API-Key & E-Mail (100% erkannt & geblurrt, Export ohne Signoff blockiert).

### M14: i18n-Varianten, Struktur-Exports, Archivierung & E2E-Abnahme
- **Implementierung:**
  - `@i18n.*`-Auflösung über Native- & Web-Templates (`project.create_locale_variant("en")`).
  - Export von **SRT / WebVTT** + **YouTube/LMS-Kapitelmarkern** (TXT + JSON).
  - `project.collect_archive` (Projekt + Medien + Fonts + LUTs + Web-Bundles) + `aethercut.lock` + Hash-basiertes Auto-Relinking.
- **Gate 4 (Finale End-to-End-Abnahme auf diesem Rechner):**
  - Ein vollautonomer MCP-Agenten-Testlauf verarbeitet Roh-Greenscreen + externes Mikro + VFR-Screencast + PDF-Folie + Musik zu einem fertigen 1080p30-Schulungsvideo (DE + EN-Variante) inkl. KaTeX/Code-Overlay, Untertiteln, PII-Blur und -16 LUFS Broadcast-Ton.
  - **Harte Abnahmekriterien auf GTX 1660 Ti:** Peak-VRAM < 4,0 GB, Peak-RAM < 10 GB, 0 Linter-Errors, SSIM ≥ 0.999 gegen Golden-Frames, LUFS `-16.0 ± 0.5`, True Peak `≤ -1.0 dBTP`, flüssiger Review in Mozilla Firefox.

---

## 8. Empfohlener Startschritt (Wenn du "Go" gibst)

Sobald du den Implementierungsplan abnickst, starten wir sauber und risikofrei mit **M0**:
1. Einrichtung von `D:\A_AI_Experi\antigravity\Aethercut` als Git- & Cargo-Workspace.
2. Installation der fehlenden Build-Tools (`rustup`, `LLVM`, `CMake`) + Download & LGPL-Audit des lokalen BtbN-FFmpeg-Dev-Bundles.
3. Generierung der synthetischen Test-Fixtures (`VFR`, `Greenscreen`, `Sync`, `PDF`) als Basis für **M1–M4 (Phase 1)**.
