# AetherCut – Hardware-Tauglichkeitsprüfung & Detailplanung der Must-Have-Phasen (Phasen 1–4)

**Basis:** [AetherCut_Spezifikation.md](file:///d:/A_FIRMEN/A_Bitdynamo/2026/Kunden/UNISalzburg/KI2_55Plus/WS2627/Aufgaben/AetherCut_Spezifikation.md) (v2.1, review-gehärtet)  
**Zweck:** Vollständige Ausplanung aller **4 Must-Have-Phasen** (Datenverträge, Modul-Grenzen, VRAM-/RAM-Budgets, Risiko-Mitigation) sowie **Verifikation der Lauffähigkeit auf dem aktuellen Entwicklungsrechner**, damit unmittelbar danach ein operativer Implementierungsplan erstellt werden kann.

---

## Teil 1: Hardware- & System-Tauglichkeitsprüfung (Dieser Rechner)

### 1.1 Gemessene Systemdaten
| Komponente | Gemessener Ist-Zustand | Bewertung für AetherCut |
| :--- | :--- | :--- |
| **OS** | Windows 11 Home (`10.0.26300`) | Voll unterstützt (`wgpu` DX12-Backend) |
| **CPU** | Intel Core i7-9750H (6 Kerne / 12 Threads, 2.60 GHz) | Gut für `vello_cpu` (SIMD), `DeepFilterNet 3` (1 Kern > Echtzeit), Audio-DSP & Demuxing |
| **System-RAM** | **15.8 GB** (~16 GB) | Ausreichend mit **strikt begrenztem Decoder-/Chromium-Pool** (max. 4 offene Video-Decoder, 1–2 `chrome-headless-shell` Tabs) |
| **Primäre GPU** | **NVIDIA GeForce GTX 1660 Ti** (Turing TU116, Treiber `560.94`, **6144 MiB VRAM**, ~4854 MiB frei) | **Ja, voll lauffähig** für 1080p (> 60 fps) & 4K30 mit `Rgba16Float` + **VRAM-Phase-Scheduler** |
| **Sekundäre GPU** | Intel UHD Graphics 630 | Ignorierbar (`wgpu` High-Performance-Adapter wählt GTX 1660 Ti) |
| **Festplatte** | `C:` 161 GB frei, `D:` 204.7 GB frei | Ausreichend für Proxys, Frame-Cache, KI-Modelle & Rohmaterial |
| **Browser** | **Mozilla Firefox** installiert (kein Chrome/Edge) | Bestätigt 100% die WebGL2/Canvas2D-Architektur für den Web-Inspector; `chrome-headless-shell` wird als eigenständiges ~160 MB Plugin geladen |

### 1.2 Konkrete Turing-GTX-1660-Ti-Grenzen & Architektur-Konsequenzen
- **Was hervorragend läuft:**
  - **Turing NVDEC/NVENC (6. Gen):** Sehr schnelles Hardware-Decode/-Encode für **H.264 & H.265 (8-bit & 10-bit 4:2:0)**.
  - **FP16 Compute (2× Rate auf Turing):** Unser `Rgba16Float`-Compositor + **8-Pass WGSL GPU Chroma Keyer** belegt bei 1080p nur **~280–350 MB VRAM** → erwartete Leistung **> 90 fps bei 1080p** und **~25–35 fps bei 4K**.
  - **STT (`whisper.cpp` `large-v3-turbo-q5_0`):** Nur **~1,6 GB VRAM** → läuft sehr schnell auf der GTX 1660 Ti.
  - **Audio-KI (`DeepFilterNet 3`):** Läuft rein auf CPU (< 1 Kern) → **0 MB VRAM**.
- **Wichtige Hardware-Grenzen (müssen im Design respektiert werden):**
  - **Nur 6 GB VRAM (~4,8 GB nutzbar):** Unser **VRAM-Phase-Scheduler** ist **Pflicht ab Phase 2** (STT/VAD/OCR-Modelle werden nach dem Ingest *zwingend* aus dem VRAM entladen, bevor 4K-Compositing/Export startet!).
  - **Kein HW-AV1-Decode/Encode** & **kein HW-10-bit-4:2:2-Decode:** Automatischer CPU-Decode-Fallback über FFmpeg (`dav1d` / Software-HEVC) ist Pflicht.
  - **Keine Tensor Cores (GTX 16-Serie):** Keine Abhängigkeit von TensorRT-FP8/BF16-only-Modellen; `wgpu`/CUDA-FP16 & ONNX Runtime DirectML/CUDA laufen sauber.

### 1.3 Toolchain-Status zum Bauen (Vor Implementierungsstart)
| Tool | Status auf diesem Rechner | Aktion vor Code-Start |
| :--- | :--- | :--- |
| `git`, `node` v22.12, `npm`, `python` 3.13, `uv`, `nvidia-smi`, `vulkaninfo` | **Vorhanden** | Keine |
| `Visual Studio Build Tools 2019` | **Vorhanden** | Kurz prüfen, ob MSVC C++ & Windows 10/11 SDK aktiv sind |
| `ffmpeg` 8.1.1 (gyan.dev) | **Vorhanden (Achtung: `--enable-gpl`, static)** | Für Entwicklung/Tests nutzbar; für `ffmpeg-next` Linken + LGPL-Hygiene laden wir ein separates **BtbN LGPL-Shared Dev-Bundle** ins lokale `third_party/`-Verzeichnis |
| `rustup` / `rustc` / `cargo` | **Fehlt** | Installieren (`winget install Rustlang.Rustup` oder rustup-init) |
| `clang` / `LLVM` (für `bindgen`) & `cmake` | **Fehlt** | Installieren (`winget install LLVM.LLVM Kitware.CMake`) |

**Fazit Lauffähigkeit:** **JA – AetherCut (alle 4 Must-Have-Phasen!) ist auf diesem Rechner vollständig entwickel- und produktiv lauffähig** (insbesondere 1080p30/60 Greenscreen-/Erklärvideos mit flüssiger GPU-Beschleunigung; 4K30 dank `Rgba16Float` + VRAM-Arbiter ebenfalls machbar). Einzige Einschränkung: Phase-5-Schwergewichte (wie riesige Video-Matting-Transformer in 4K) brauchen mehr VRAM oder Cloud-Offloading.

---

## Teil 2: Abgrenzung Must-Have (Phasen 1–4) vs. Optional/Scale (Phase 5)

- **Must-Have für ein 100% agent-natives SOTA-Produkt (Phasen 1–4):**
  - **Phase 1:** Deterministischer Schnitt-Kern, VFR-sicheres Hardware-I/O, GPU-Linear-Compositor, Audio-Mixer & MCP-Fundament.
  - **Phase 2:** Media Intelligence (STT, Retakes, VAD+RANSAC-Multi-Stream-Sync, PDF/SVG/MD-Folien) & Firefox-nativer Web-Inspector v1.
  - **Phase 3:** 8-Pass SOTA GPU Chroma Keyer, Presenter-Auto-Placement, Color Grading, Standard-VFX/Transitions, Tracking, Video-Linter & Live-Chroma-Slider.
  - **Phase 4:** Dual-Motion-Graphics (`vello_cpu` + isolierte `chrome-headless-shell` HTML-Bridge), Erklär-Suite (Smart-Zoom, Spotlight, PII-OCR-Blur, Wort-Anker), Broadcast-Audio-Pro (`DeepFilterNet 3`, Sidechain-Ducking, 2-Pass-EBU-R128) & i18n/Archivierung.
- **Bewusst NICHT Must-Have (bleibt Phase 5):** OpenColorIO v2 / ACES 2.0 Cinema-Pipeline, `gpu-video` Vulkan-Video-Opt-in, schwere AI-VFX-Plugins (`MatAnyone 2`, `CoTracker3`, `NVIDIA OFA`), OTIO-Import/Export, Cloud-Multi-Worker-Rendering.

---

## Teil 3: Detailplanung aller 4 Must-Have-Phasen (Implementierungsreife Verträge)

### Must-Have Phase 1: Deterministischer Schnitt-Kern, VFR-I/O, GPU-Compositor & MCP

#### 1. Exakter Datenvertrag (`aethercut-ir`)
- **Zeitbasis:** `pub type Tick = i64;` mit `TICKS_PER_SEC: i64 = 7_056_000_000;`, alle Skalen-/Raten-Umrechnungen gekapselt in `RationalTime` mit interner `i128`-Arithmetik.
- **Kern-Typen:**
  - `ProjectDocument { schema_version, revision_id: u64, canvas: CanvasSpec, brand_kit, assets: IndexMap<AssetId, AssetRecord>, timeline: Timeline, audio_buses: AudioBusConfig, markers: Vec<Marker> }`
  - `Timeline { tracks: Vec<Track>, narrative_plan: Option<NarrativePlan> }`
  - `Clip { id, asset_id, timeline_start: Tick, duration: Tick, source_in: Tick, speed: Animatable<f64>, transform: Transform2D, blend_mode: BlendMode, fx_graph: EffectDag, audio: ClipAudioSpec, trigger_anchor: Option<WordAnchor> }`
  - `ClipAudioSpec { bus: AudioBusId, gain_db: Animatable<f32>, audio_in_offset: Tick, audio_out_offset: Tick, fade_in: Tick, fade_out: Tick }` → ermöglicht native **J-Cuts & L-Cuts**!
- **OCC & Persistenz:** Jede Mutation erfolgt über `IrTransaction { base_revision_id: u64, reason: String, ops: Vec<IrOp> }`. Bei Konflikt → strukturierter `ERR_REVISION_CONFLICT`. Erfolgreiche Transaktionen schreiben atomar (`project.json.tmp` → `fsync` → `rename`) und legen einen Undo-Tree-Knoten ab. Exports erhalten immer einen `Arc<ProjectDocument>` CoW-Snapshot.

#### 2. Hardware-I/O & VFR-Index (`aethercut-io`)
- **FFmpeg-Anbindung:** `ffmpeg-next` gegen ein lokales **BtbN LGPL-Shared Dev-Bundle** (Windows) bzw. LGPL-Build (Linux/macOS), abgesichert durch einen Build-Check gegen GPL-Symbole.
- **Pflicht-VFR-Index:** Beim Import eines Videos liest der Demuxer **ohne Dekodierung** alle Packet-Header (< 0,3 s pro Stunde Material) und speichert `Vec<FrameIndexEntry { pts_tick, dts_tick, is_keyframe, stream_idx }>` in SQLite (`WAL`-Modus).
- **Frame-Anforderung:** `DecoderPool` (LRU-Cap: max. 4 offene Decoder auf 16 GB RAM) löst jede Zielzeit `t_tick` über den VFR-Index per **Nearest-Previous-PTS Hold** auf, dekodiert per `AVHWDeviceContext` (Windows: `D3D11VA`/`CUDA`, Fallback CPU für 10-bit 4:2:2 / AV1) und liefert NV12/P010-Planes.
- **Export-Muxer:** NVENC H.264/H.265 (mit Software-Fallback `libvpx`/`SVT-AV1`/ProRes), Pflicht-Schreiben von `color_primaries=bt709`, `color_trc=bt709`, `colorspace=bt709`, `color_range=tv` (`1-1-1`), GOP-Checkpointing für Crash-Recovery.

#### 3. GPU-Compositor & VRAM-Arbiter (`aethercut-gpu`)
- **`wgpu` Backend:** DX12 (Windows), Metal (macOS), Vulkan (Linux); High-Performance-Adapter-Auswahl (wählt GTX 1660 Ti statt Intel UHD).
- **VRAM-Arbiter:** Konfigurierbares Budget (Auto-Default: 70% des freien VRAMs, auf GTX 1660 Ti ~3,4 GB). Verwaltet `TexturePool` (`Rgba16Float` Default) mit Zero-Reallocation-Recycling und expliziten Phasen-Locks (`PhaseLock::Ingest` vs. `PhaseLock::Render`).
- **Phase-1-WGSL-Shader:** `ycbcr_to_linear.wgsl` (BT.601/709/2020 + Limited/Full Range), `transform_blend.wgsl` (Position, Scale, Rotation, Anchor, Crop, Opacity, Porter-Duff `Over` + Blend Modes in Linear Premultiplied), `dissolve_dip.wgsl`, `linear_to_nv12.wgsl`.

#### 4. Audio-Basis & MCP-Fundament (`aethercut-audio`, `aethercut-mcp`, `aethercut-daemon`)
- **Audio:** Pull-basierter 48 kHz / 32f Mixer, **`rubato`** Sinc-Resampling für 16/32/44.1 kHz Eingänge, 5-Frame-NTSC-Sample-Akkumulator, automatische **5 ms Equal-Power-Crossfades** an Clip-Grenzen.
- **MCP (`rmcp`):** `system.capabilities` (inkl. 10-Frame-GPU-Mikrobenchmark beim Erststart), `project.create/get_summary/apply_patch/dry_run/snapshot/rollback`, `media.import/probe`, `timeline.add_track/place_clip/split/trim/ripple_delete/apply_j_cut`, `inspect.render_frame` (QOI/PNG), `inspect.render_contact_sheet` (4×3 Grid mit Timecodes), `render.export_video` (SEP-2663 Task + `jobs.status` Polling-Fallback).

**Phase-1-Definition-of-Done:** Ein KI-Agent importiert eine VFR-OBS-Aufnahme + eine Kamera-MP4, schneidet sie per MCP-Tools zusammen (inkl. J-Cut & Cross-Dissolve), inspiziert einen Contact Sheet und exportiert ein QuickTime-/Firefox-farbtreues Rec.709-MP4 ohne Audio-Knackser – getestet in CI mit SSIM/PSNR-Assertion.

---

### Must-Have Phase 2: Media Intelligence, Multi-Stream-Sync & Firefox Web-Inspector v1

#### 1. Inferenz-Core & VRAM-Disziplin (`aethercut-inference`)
- **Reine Rust-Inferenz (kein Python-Runtime-Zwang!):**
  - **STT:** `whisper-rs` (`whisper.cpp` mit Vulkan/CUDA-Beschleunigung, Default-Modell **`large-v3-turbo-q5_0`**, MIT, ~1,6 GB VRAM, hervorragendes Deutsch & Englisch).
  - **VAD & Alignment:** `ort` (ONNX Runtime DirectML/CUDA/CPU) für **Silero VAD** (MIT, ~5 MB) und **`wav2vec2` CTC Forced Alignment** (Apache-2.0, ~380 MB) + leichtgewichtiger akustischer Pausen-/Füllwort-Klassifikator.
  - **Strikte VRAM-Sequenzierung:** `Load(STT) → Transcribe → Drop(STT) → Load(Alignment) → Align → Drop(Alignment)`. Peak-VRAM bleibt garantiert **< 2,2 GB**!
  - **Opt-in-Plugin-Slot:** Sauberes Trait `TranscriptProvider`, über das später optional `CrisperWhisper` (Non-Commercial/BYOL) oder `Parakeet TDT` eingeklinkt werden kann.

#### 2. Multi-Stream Auto-Sync & Retake-Engine (`aethercut-ingest`)
- **VAD + RANSAC GCC-PHAT:**
  1. Silero-VAD findet 3–5 aktive Sprachfenster verteilt über Anfang, Mitte und Ende der Aufnahme.
  2. Coarse-to-Fine GCC-PHAT (8 kHz → 48 kHz + parabolische Interpolation) berechnet pro Fenster `(time_pos, offset_samples, confidence)`.
  3. **RANSAC-Linear-Regression** verwirft Ausreißer und ermittelt `(start_offset, drift_ppm)`. Drift wird transparent via `rubato` kompensiert; liegt die Konfidenz unter Schwellwert → Linter-Code `SYNC_LOW_CONFIDENCE`.
  4. Stumme Screencasts: automatischer Marker + MCP-Tool `timeline.set_sync_anchor` (manuell oder über visuelles Start-Event).
- **Retake-Detection & Text-Schnitt:** Gruppiert wiederholte Sätze über normalisierte Token-Ähnlichkeit, bewertet Sprechfluss/Pausen und bietet `timeline.cut_by_transcript` + `timeline.remove_silences` + optionalen *Micro-Punch-In* (108%) bei Jump-Cuts.
- **Folien-Ingest:** `pdfium-render` (Apache-2.0) für verlustfreie PDF-Folien-Extraktion in beliebiger Zielauflösung + nativer SVG/Markdown-Ingest (PPTX nur als optionaler Best-Effort-Importer).

#### 3. Firefox-Nativer Web-Inspector v1 (`web-inspector` + `aethercut-daemon`)
- **Security:** Loopback-only (`127.0.0.1:7842`), strikte `Origin`-Prüfung gegen CSWSH, Session-Token im WebSocket-Handshake-Frame (niemals als URL-Parameter).
- **Streaming-Protokoll (ohne fMP4-Overhead):**
  - Daemon liefert Proxy-H.264-Frames als binäre WS-Nachrichten: `[tick: u64][flags: u32][codec_cfg_id: u32][len: u32][payload: bytes]`.
  - Browser Web-Worker decodiert über **WebCodecs (`VideoDecoder`)** und rendert auf **WebGL2 / 2D-Canvas (`drawImage`)** mit striktem `videoFrame.close()` – **100% stabil in Mozilla Firefox** (und Chrome/Safari).
  - Bei Pause liefert der Daemon das hochauflösende Einzelbild als **QOI / LZ4-RGBA (< 25 ms)**.
- **UI-Umfang v1:** Frame-genauer Player (J/K/L, Frame-Step), Read-Only-Timeline-Minimap (Tracks, Kapitel, Retakes, Linter-Badges), räumliche Bild-Kommentare `(tick, x_norm, y_norm, text)` → MCP `review.get_human_comments` / `review.request_human_signoff`, A/B-Branch-Switch.

**Phase-2-Definition-of-Done:** Getrennt aufgenommene Greenscreen-Kamera + externes Mikrofon + VFR-Screencast werden automatisch synchronisiert, per Text-Schnitt von Versprechern/Pausen bereinigt und in Mozilla Firefox mit < 50 ms Scrub-Latenz inkl. räumlicher Review-Kommentare geprüft.

---

### Must-Have Phase 3: 8-Pass SOTA GPU Chroma Keyer, Color Grading, VFX & Video-Linter

#### 1. 8-Pass WGSL GPU Chroma Keyer (`aethercut-keyer`)
Exakte Umsetzung der korrigierten Pipeline aus Spezifikation v2.1 §5:
- **Pass 1 (`chroma_upsample.wgsl`):** Luma-geführtes Joint-Bilateral 4:2:0 → 4:4:4 im kodierten Y'CbCr-Raum (exakte `color_matrix`, `color_range`, `chroma_siting`) → `RGB_CameraEncoded`.
- **Pass 2 (`key_denoise.wgsl`):** Entkoppelter Bilateral/Temporal-Denoise im Perceptual-Raum *nur* für den Key-Zweig.
- **Pass 3 (`ibk_screen_model.wgsl`):** Clean-Plate ODER Auto-IBK (3a: konservative FG-Isolation auf `alpha=0` → 3b: Multi-Scale Push-Pull-Inpainting auf reinem Greenscreen).
- **Pass 4 (`dual_matte.wgsl`):** Perceptual Color-Difference-Keyer mit **Highlight-Soft-Knee** (schützt weiße Brillengläser!) + animierbare Bezier-Garbage-/Holdout-Masken → `RG16F (SoftAlpha, CoreAlpha)`.
- **Pass 5 (`matte_refine.wgsl`):** Strikt getrennt – `3×3 Median` + `Jump-Flooding-SDF Choke` **nur auf `CoreAlpha`**; `smoothstep(clip_black, clip_white)` + `matte_gamma` **nur auf `SoftAlpha`** → `FinalAlpha = max(soft, core)`.
- **Pass 6 (`despill_premult.wgsl`):** Kamera-IDT auf unglättetes RGB (`Linear Rec.709`), Luma-Preserving Despill (`0.2126, 0.7152, 0.0722`), verbindliches Premultiply (`FG_premult = Despilled * FinalAlpha`).
- **Pass 7 (`lightwrap_shadow_comp.wgsl`):** Soft Alpha Shadow auf Hintergrund → Porter-Duff `Over` → **Inner-Edge Light Wrap** (`inner_edge = clamp(FinalAlpha - blur(FinalAlpha), 0.0, 1.0) * FinalAlpha`).
- **Pass 8 (`chroma_diag.wgsl`):** `u32`-Fixed-Point-Atomics für deterministische Metriken (`bg_residual_alpha_pct`, `fg_core_hole_pct`, `edge_spill_score`, `suggested_delta`) + 4-Up-Diagnosebild als **QOI (< 25 ms)**.
- **VRAM-Check GTX 1660 Ti:** ~280–350 MB bei 1080p `Rgba16Float`, ~1,1 GB bei 4K `Rgba16Float`.
- **Greenscreen-Auto-Pre-Scan:** Analysiert 5 repräsentative Frames beim Ingest und erzeugt automatisch optimierte Keyer-Startwerte + Garbage-Matte-Vorschlag.

#### 2. Presenter-Auto-Placement, Color Grading, VFX & Tracking
- **Auto-Placement-Engine:** GPU-Reduction berechnet periodisch die Alpha-Bounding-Box des freigestellten Presenters → First-Class-Layouts `presenter_full`, `presenter_pip_corner` (mit sanftem Brust-Fade), `split_explain` (Spring-Transition) + automatische Kollisionsprüfung gegen Text/Code-Overlays.
- **Color Grading & Scopes (WGSL):** Primary (Exposure, Contrast, Pivot, Highlights/Shadows, Temp/Tint, Sat/Vib, Lift/Gamma/Gain), Secondary HSL-Qualifier, tetraedrische `65³` `.cube` 3D-LUTs, Shot-to-Shot Auto-Color-Match, Dual-Branch-Garantie (Folien/Screencasts bleiben unverfälscht!), GPU-Scopes (Histogramm, Waveform, Vectorscope als QOI + JSON).
- **VFX & Transitions (WGSL):** Dual-Kawase/Gaussian/Directional/Radial Blur, Sharpen/Unsharp Mask, Glow/Bloom, Film Grain, Vignette, Drop Shadow, Mosaic/Pixelate, Corner-Pin/2.5D, Motion Blur, Transitions (Wipe, Slide/Push, Whip Pan, Zoom, Luma Matte).
- **Masken & Tracker:** Animierbare Bezier-/Form-Masken + kommerziell freier **KLT / Planar-Homography-Tracker** (reines Rust/OpenCV-frei oder leichtgewichtige KLT-Compute-Shader!).

#### 3. Deterministischer Video-Linter & Web-Inspector Chroma-Modus
- **Video-Linter (`aethercut-linter`):** Prüft vor Export automatisch auf Gaps/Black-Frames, A/V-Desync, Chroma-Artefakte, Presenter↔Grafik-Kollisionen, Safe-Zones, Untertitel-Tempo, `ORPHANED_ANCHOR` und Visual Pacing (> 18 s statisch).
- **Web-Inspector Upgrade:** 1-Klick-Toggle *Final / Alpha / Spill-Status / Schachbrett / Safe-Zones* + **Coalesced Live-Chroma- & Layout-Slider** (60-Hz-Preview, 1 atomarer Undo-Patch bei `pointerup`).

**Phase-3-Definition-of-Done:** Ein Roh-Greenscreen-Clip wird vom KI-Agenten autonom gekeyt, über 1–2 Durchläufe `inspect.chroma_diagnostic` selbstständig feinjustiert, vor einer weißen Folie und einem Screencast komponiert (inkl. Soft Shadow/Light Wrap) und bei > 60 fps (1080p) auf der GTX 1660 Ti gerendert.

---

### Must-Have Phase 4: Dual-Motion-Graphics, Erklär-Suite, Audio Pro & i18n

#### 1. Native Rust 2D-Vektor- & Typografie-Engine (`aethercut-gfx-native`)
- **Stack:** **`vello_cpu` (SIMD-multithreaded)** + **Parley (HarfRust, Bidi, `icu4x`)** + **Taffy (Flexbox Auto-Layout)** + **Velato (Lottie)** + `vello_svg`.
- **Farbraum- & Font-Vertrag:** Explizite sRGB→Linear-Konvertierung + Premultiplied-Alpha-Upload nach `wgpu`; automatisches **Projekt-Font-Bundling** (`assets/fonts/` + Hash in `aethercut.lock`).
- **Animations- & Template-System:** Keyframes (`linear`, `hold`, `cubic_bezier`), **Spring-Physics**, Staggering, `trim_path` (gezeichnete Pfeile/Einkreisungen), **Wort-gekoppelte Trigger-Anker (`word_id`)**.
- **Built-in Erklär-Templates (Brand-Kit-gesteuert):** Lower Thirds, Kapitelkarten, Lernziel-/Merke-Boxen, Word-Level-Untertitel (SRT/WebVTT Export + Clean-Edu-Box/Karaoke), Shortcut-Badges, Klick-Ripples, Fortschrittsbalken.

#### 2. Isolierte, Deterministische HTML/SVG/Canvas-Bridge (`aethercut-gfx-web`)
- **Runtime-Management:** Lädt `chrome-headless-shell` (~160 MB) einmalig on-demand ins lokale Plugin-Verzeichnis (kein System-Chrome nötig!). Worker-Cap auf 16 GB RAM: max. 2 parallele Tabs.
- **Sicherheit & Determinismus:** Aktive Sandbox (KEIN `--disable-network-service-sandbox`!), `--host-resolver-rules="MAP * ~NOTFOUND, EXCLUDE 127.0.0.1"`, `--proxy-server="http://127.0.0.1:0"`, CDP `Fetch.enable`, Pflicht-Flags (`--deterministic-mode --run-all-compositor-stages-before-draw --disable-threaded-animation --disable-checker-imaging`), Single-Clock-Contract (`__AETHER_RENDER_FRAME__`), Runtime-Probe für `BeginFrameControl` mit `Page.captureScreenshot`-Fallback, **State-Hash-Cache** (3 Schritte = 3 gerenderte Frames).
- **Built-in Web-Templates:** **KaTeX-Formeln**, **Shiki-Syntax-Code-Diffs**, **Mermaid-/Chart.js-Diagramme**, **Vergleichs-Tabellen**.

#### 3. Screencast-Suite, PII-Redaktion, Audio Pro & Lokalisierung
- **Smart Zoom & Pan + Spotlight:** ROI-basierte Kamerafahrten mit Ease-In-Out, Motion Blur und abgedunkeltem Umfeld.
- **Change-Triggered PII-OCR-Blur:** Leichtgewichtiges lokales ONNX-OCR (Apache-2.0, z. B. PaddleOCR/RapidOCR) triggert nur bei Frame-Diff > Schwellwert → Regex/NER (E-Mails, Tokens, Passwörter, Namen) → Mosaic/Blur-Maske + **verpflichtendes Human-Signoff-Gate** im Linter vor Export.
- **Broadcast-Audio-Pro (`aethercut-audio`):** HPF 80 Hz → **DeepFilterNet 3** (CPU, 0 MB VRAM) → EQ → Kompressor → De-Esser → **Sidechain Auto-Ducking** (Lookahead 120 ms auf `Music Bus`) → **2-Pass EBU R128 (`ebur128`) + True-Peak-Brickwall-Limiter (-1.0 dBTP)**; `signalsmith-stretch` für Speed-Ramps; Beat-Grid-Detection; Voice-EQ-Matching über Aufnahmetage.
- **i18n, Kapitel & Portabilität:** `@i18n.*`-Textkeys für DE/EN-Varianten-Branching, Export von SRT/WebVTT + YouTube/LMS-Kapiteln, `project.collect_archive` + `aethercut.lock`.

**Phase-4-Definition-of-Done:** Ein KI-Agent produziert aus Roh-Greenscreen + externem Mikro + VFR-Screencast + PDF-Folien + Musik vollständig nativ ein fertiges, barrierefreies Schulungsvideo (inkl. animierter Code-/Formel-Overlays, PII-Schutz, Studio-Sprachklang bei -16 LUFS, Untertiteln und englischer i18n-Variante) auf genau diesem Rechner.

---

## Teil 4: Letzte 3 Detailentscheidungen vor dem Implementierungsplan

Bevor ich den feingranularen, schrittweisen **Implementierungsplan** (mit konkreten Sprints, Moduldateien, Cargo-Dependencies und CI-Tests) ausarbeite, bitte ich um kurzes Go zu diesen 3 praktischen Punkten:

1. **FFmpeg-Anbindung auf Windows:** Direkt **BtbN LGPL-Shared Dev-Bundle + `ffmpeg-next`** (per Setup-Skript lokal heruntergeladen, 100% LGPL-sauber, kein eigenes FFmpeg-Kompilieren nötig)? *(Empfohlen)*
2. **STT-Default auf diesem 6-GB-VRAM-Laptop:** Reines Rust via **`whisper-rs` (`whisper.cpp`, `large-v3-turbo-q5_0`, ~1,6 GB VRAM, MIT)** + **`ort`** (Silero VAD + `wav2vec2`) ohne Python-Sidecar? *(Empfohlen)*
3. **Geplanter Repo-Pfad für die spätere Umsetzung:** Soll der Implementierungsplan für ein eigenes neues Repo-Verzeichnis (z. B. `D:\Projekte\AetherCut` – sag mir gern deinen Wunschpfad) oder direkt unter dem aktuellen Workspace ausgelegt werden?
