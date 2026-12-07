# AetherCut – Review-Gehärtete SOTA-Spezifikation (v2.1)

**Projekt:** 100% KI-Agent-Native SOTA Videoeditor- & Compositing-Plattform + Human-in-the-Loop Web-Inspector  
**Status:** Review-Gehärtete Gesamtspezifikation **v2.1** (alle 24 Kritikpunkte aus dem unabhängigen Architektur- & Machbarkeits-Review vollständig aufgelöst)  
**Primärer Fokus:** Greenscreen-, Erklär- & Schulungsvideos (modular erweiterbar auf Social/Marketing/Cinema)

---

## 1. Verbindliche Architekturentscheidungen & Verifizierte SOTA-Matrix

> [!IMPORTANT]
> **Lizenz- & Praxishygiene:** Alle Standard-Komponenten über alle 5 Phasen sind **100% kommerziell nutzbar** (MIT / Apache-2.0 / CC-BY-4.0 / LGPL-dynamisch). Forschungsmodelle mit Non-Commercial-Lizenz (z. B. *CrisperWhisper*, *MatAnyone 2*, *CoTracker3*) sind strikt als **optionale Opt-in / BYOL-Plugins** gekapselt und werden bei `--strict-commercial-licenses` (Default: `ON`) sauber ausgeblendet, ohne Kernfunktionen zu brechen.

| Subsystem | Verifizierte SOTA-Lösung (Commercial-Safe Default) | Optionale Erweiterungen & Plattform-Strategie |
| :--- | :--- | :--- |
| **Core-Daemon & Packaging** | **Rust** Single-Binary-Core-Daemon + on-demand herunterladbare Runtime-Plugins (Chromium, KI-Modelle) | Kein monolithisches Multi-GB-Binary; modulares Plugin-Download-Manifest |
| **GPU-Compositor (Hybrid)** | **`wgpu` (WGSL)** (DX12 auf Windows, Metal auf macOS, Vulkan auf Linux) in **Linear Rec.709 (`Rgba16Float` Default / `Rgba32Float` Master)** | **VRAM-Arbiter / Phase-Scheduler** verhindert OOM auf 8–12 GB GPUs; AI-Nodes nutzen gepoolte **Async-Staging-Ringbuffer** (< 0,5 ms PCIe bei 1080p, keine Vulkan↔CUDA Semaphore-Deadlocks!) |
| **Hardware Video I/O** | **LGPL-FFmpeg (`libavformat`/`libavcodec`)** mit `AVHWDeviceContext` (D3D11VA/NVDEC/VideoToolbox/VAAPI) + VFR-PTS-Index + CI-LGPL-Symbol-Audit | Automatischer CPU-Fallback bei 10-bit 4:2:2 auf älteren GPUs; Software-Fallback **SVT-AV1 / libvpx / ProRes**; optionales `gpu-video` (Vulkan Video) ab Phase 5 auf Linux/Win; OS-Zero-Copy-Handles (`D3D11`/`IOSurface`/`DMA-BUF`) für 4K60 Multi-Stream |
| **Color Management** | **Reine Rust/WGSL Analytische Color-Pipeline** (`Linear Rec.709`, Kamera-IDTs: S-Log3/C-Log/V-Log/Apple Log, tetraedrische `65³` `.cube` 3D-LUTs) + Dual-Branch (Scene vs. Display) + exakte Muxer-Color-Tags (`1-1-1` / `nclc`) | **Phase 5 (Cinema):** Optionales **OpenColorIO v2 + ACES 2.0** via `cxx`-FFI → gebackene Shaper+`65³` `Rgba16Float` LUTs oder `GLSL_VK_4_6 → SPIR-V → naga → WGSL` (Bypass für Folien/Screencasts!) |
| **GPU Chroma Keying** | **Korrigierte 8-Pass WGSL Pipeline** (Y'CbCr 4:2:0 Upsample → Perceptual Keying/IBK → Core-Only-JFA-SDF → Linear Premult Despill → korrekter Inner-Edge Light Wrap + Soft Shadow → `u32`-Diagnostik) | Optionaler AI-Matting-Pass (vor Despill & Composite!): **BiRefNet (MIT)** / Commercial-API-Hook; **MatAnyone 2** (NC) / **SAM2Matting** (NC) nur als Non-Commercial/BYOL-Opt-in (kein GPLv3-RVM!) |
| **Native Motion Graphics & Text** | **`vello_cpu` (SIMD-multithreaded)** + **Parley (HarfRust, Bidi, `icu4x`)** + **Taffy (Flexbox Auto-Layout)** + **Velato (Lottie)** + Pflicht-Font-Bundling (`assets/fonts/`) | Optionales `vello_gpu` (Sparse Strips) sobald stabil; explizite sRGB→Linear-Konvertierung & Premultiplied-Alpha-Übergabe an `wgpu` |
| **Rich-Web Motion Graphics** | **`chrome-headless-shell`** mit echter Netzwerk-Isolation (`--host-resolver-rules`, `--proxy-server`, CDP `Fetch.enable`) + Single-Clock-Contract (`__AETHER_RENDER_FRAME__`) + State-Hash-Cache | Runtime-Feature-Test für `BeginFrameControl` mit automatischem Deterministic-Seek-Fallback (`Page.captureScreenshot`); perfekt für KaTeX, Shiki-Code-Diffs, Mermaid/D3, Tabellen |
| **Speech-to-Text & Alignment** | **`faster-whisper` / `whisper.cpp` (MIT, `large-v3-turbo`) + `wav2vec2` CTC Alignment (Apache-2.0) + Silero VAD (MIT) + Acoustic Filler-Detector** (oder **NVIDIA Parakeet TDT 0.6B v3**, CC-BY-4.0) | **CrisperWhisper** als optionales Non-Commercial / Commercial-BYOL-Plugin für maximale Verbatim-Füllwort-Präzision |
| **Multi-Stream Sync & VFR** | **Silero-VAD-gefiltertes GCC-PHAT** (8 kHz → 48 kHz + parabolische Interpolation) + **RANSAC-Drift-Regression** + LTC/Timecode + **exakter VFR-PTS-Index** | Stumme Screencasts: visueller/Event-Sync-Fallback; exakte Sample-Rate-/Drift-Korrektur via **`rubato`** (Sinc-Resampling) |
| **Audio DSP & Voice Enhance** | **48 kHz / 32-bit Float Bus-Graph** (`Voice`, `Screencast`, `Music`, `SFX` → `Master`): HPF 80 Hz → **DeepFilterNet 3 (MIT/Apache-2.0)** → EQ → Comp → De-Esser → 5 ms Cut-Crossfades → **2-Pass EBU R128 (`ebur128`) + True-Peak-Limiter (-1.0 dBTP)** | **MossFormer2 (MIT)** für Offline-Studio-Bereinigung; **`signalsmith-stretch` (MIT)** für Speed-Ramps; Sidechain Auto-Ducking |
| **Tracking & Optical Flow** | **KLT + CSRT / Planar Homography Tracker** + **`FlowSeek-s` (Apache-2.0)** + **Change-Triggered OCR-PII-Redaktion** | **NVIDIA Optical Flow SDK (OFA)** (RTX-HW); **CoTracker3** (CC-BY-NC) nur als optionales Research-Plugin |
| **Agent-Schnittstelle** | **MCP Server (`rmcp`)** mit `notifications/progress` + **SEP-2663 Tasks (`io.modelcontextprotocol/tasks`)** + automatischer Polling-Fallback (`jobs.status`) | Optimistic Concurrency Control (`base_revision_id`) + Immutable CoW-Snapshots für parallele Render-Jobs |
| **Web-Inspector (v1)** | Lokaler HTTP/WS-Server (`Origin`-geschützt gegen CSWSH) + **20-Byte Binary-Chunk-Stream** → **WebCodecs (`VideoDecoder`)** → **WebGL2 / 2D-Canvas** (100% Firefox-stabil!) | WebGPU optional; Vollbild-/Chroma-Diagnose in **QOI / LZ4-RGBA (< 25 ms)**; Slider-Coalescing; räumliche Timecode-Kommentare |

---

## 2. Leitprinzipien & 3-Klassen-Determinismus-Modell

1. **Sauber definiertes 3-Klassen-Determinismus-Modell (statt unrealistischer SHA-256-Versprechen für HW-Codecs):**
   - **Klasse 1 – Bit-exakt deterministisch:** Projekt-IR, `i128`-Tick-Arithmetik, Schnittliste, Wort-Anker-Auflösung, Video-Linter und der gesamte CPU-Audio-DSP-Graph.
   - **Klasse 2 – Perzeptuell deterministisch (CI-Golden-Tests):** GPU-Compositor, Chroma Keyer, Web-Bridge und Hardware-Encoder werden über **PSNR ≥ 50 dB, SSIM ≥ 0.999 und ΔE2000 < 0.5** (sowie `u32`-Fixed-Point-Atomics in Diagnostik-Shadern) gegen Referenz-Frames verifiziert.
   - **Klasse 3 – Optionaler Software-Reference-Mode:** Für strenge Audit-/Debug-Fälle existiert ein rein CPU-basierter Reference-Renderer + Software-Encoder.
2. **Exakte, overflow-sichere Zeitbasis:** **`7_056_000_000` Ticks/Sekunde** (10× Flicks). Damit sind **alle** relevanten Raten exakt ganzzahlig darstellbar:
   - `23.976 fps (24000/1001)` = `294_294_000` Ticks
   - `29.97 fps (30000/1001)` = `235_435_200` Ticks
   - `24 / 25 / 30 / 50 / 60 fps` = exakt ganzzahlig
   - `1 µs` (MKV / WebM / FFmpeg `AV_TIME_BASE` / WebCodecs) = **`7_056` Ticks** (exakt!)
   - `44.1 / 48 / 96 / 384 kHz` Audio = exakt ganzzahlig
   - Bereich in `i64`: > 41 Jahre; **alle Rational-Multiplikationen laufen zwingend in `i128`**. Für NTSC-Audio (`29.97 fps` @ `48 kHz` = `1601.6` Samples/Frame) nutzt der Audio-Scheduler einen exakten 5-Frame-Kadenz-Akkumulator (`[1602, 1601, 1602, 1601, 1602]`).
3. **Closed-Loop-Wahrnehmung ("Eyes, Ears & Linter"):** Der Agent validiert jede Produktionsphase über Kontaktbögen, 4-Up-Chroma-Diagnostik, JSON-Scopes, LUFS-Berichte und den deterministischen Video-Linter.
4. **Transaktional, Crash-Safe & Concurrency-Safe:** Jede Mutation prüft `base_revision_id` (Optimistic Concurrency Control gegen Race Conditions zwischen Agent & Human-Inspector), schreibt atomar (`.tmp` → `fsync` → `rename`), hält SQLite im `WAL`-Modus und übergibt laufenden Exports einen **Immutable CoW-Snapshot** der Projekt-IR.

---

## 3. Gesamtsystem-Architektur & Crate-Struktur

### 3.1 System-Topologie

```mermaid
flowchart TD
    Agent["KI-Agent (LLM / Multimodal)"] <-->|"MCP (rmcp + SEP-2663 + Polling Fallback)"| CP["aethercut-daemon (Control Plane)"]
    Human["Mensch (Firefox / Browser)"] <-->|"Origin-Verified HTTP/WS (Raw Chunks + QOI + Patches)"| UI["aethercut-web (WebCodecs + WebGL2 Inspector)"]
    UI <--> CP

    subgraph CP["Agentic Control Plane"]
        Tx["OCC Transaktions-Engine (base_revision_id + CoW Snapshots)"]
        Narrative["Narrative / Storyboard Layer"]
        IR["Projekt-IR (7.056e9 Ticks, i128, Undo-Tree, i18n, Lockfile)"]
        Linter["Video-, Chroma-, Layout- & Pacing-Linter"]
        Arbiter["Zentraler GPU/VRAM-Phase-Scheduler"]
    end

    CP --> Ingest["aethercut-ingest + aethercut-inference"]
    CP --> Engine["Core Hybrid Render Engine (Rust)"]
    Engine --> Diag["aethercut-diag (QOI / u32-Metriken / Scopes)"]
    Diag --> CP

    subgraph Ingest["Media Intelligence (Commercial-Safe Core)"]
        Probe["FFprobe + Pflicht-VFR-PTS-Index (SQLite WAL)"]
        Sync["Silero-VAD + GCC-PHAT + RANSAC Drift Sync"]
        STT["faster-whisper / Parakeet + wav2vec2 Alignment + Retakes"]
        Slides["Folien-Ingest (PDF / SVG / Reveal.js + Best-Effort PPTX)"]
        PII["Change-Triggered PII-OCR Scanner"]
    end

    subgraph Engine["Hybrid Render Core (Rust)"]
        Decode["LGPL-FFmpeg HW-Decode (D3D11VA/NVDEC/VideoToolbox/VAAPI)"]
        CamBranch["Camera Branch (IDT -> Keyer -> Grading -> Opt. ACES 2.0)"]
        GfxBranch["Graphics/Screencast Branch (Inverse-sRGB -> Linear Rec.709)"]
        Keyer["8-Pass WGSL Chroma Keyer (Perceptual Key -> Linear Premult)"]
        VecGfx["vello_cpu (SIMD) + Parley (HarfRust) + Taffy + Velato"]
        WebGfx["chrome-headless-shell (Offline-Isolated + Single-Clock + Cache)"]
        AIVfx["Optional AI-VFX via Pooled Async-Staging (BiRefNet / FlowSeek-s)"]
        Comp["wgpu Linear Premultiplied Compositor (Rgba16Float Pool)"]
        AudioDSP["Audio DSP (48 kHz/32f, rubato, DeepFilterNet 3, 2-Pass EBU R128)"]
        Encode["HW-Encode + Rec.709 Color Tags (1-1-1 / nclc) + Binary Stream"]
    end

    Decode --> CamBranch
    Decode --> GfxBranch
    CamBranch --> Keyer --> Comp
    Keyer <-->|"Staging Ringbuffer (Opt.)"| AIVfx
    VecGfx --> GfxBranch
    WebGfx --> GfxBranch
    GfxBranch --> Comp
    Comp --> Encode
    AudioDSP --> Encode
```

### 3.2 Rust-Workspace-Struktur (sauber nach Phasen trennbar)
```text
aethercut/
├── Cargo.toml
├── crates/
│   ├── aethercut-ir/          # 7_056_000_000 Ticks (i128), OCC-Patch, CoW-Snapshots, Undo-Tree, i18n, OTIO
│   ├── aethercut-io/          # LGPL-FFmpeg HW-Decode/Encode, VFR-PTS-Index, Color-Tags, Segment-Checkpointing
│   ├── aethercut-gpu/         # wgpu Device, VRAM-Arbiter & Rgba16Float Pool, Dual-Branch Color, 3D-LUTs
│   ├── aethercut-keyer/       # Korrigierte 8-Pass WGSL Chroma-Keying-Pipeline + u32-Diagnostik + QOI-Export
│   ├── aethercut-audio/       # 48 kHz/32f Bus-Graph, rubato, 5 ms Crossfades, DeepFilterNet 3, 2-Pass ebur128, GCC-PHAT
│   ├── aethercut-inference/   # Leichtgewichtige ONNX/ort/whisper-rs Basis (Phase 2+: STT, VAD, DeepFilterNet, OCR)
│   ├── aethercut-ingest/      # SQLite-WAL Asset-DB, Retakes, Greenscreen-Scan, Folien, Auto-Relinking
│   ├── aethercut-gfx-native/  # vello_cpu (SIMD), Parley (HarfRust), Taffy Auto-Layout, Velato, Font-Bundler
│   ├── aethercut-gfx-web/     # chrome-headless-shell (echte Offline-Isolation, Single-Clock, State-Hash-Cache)
│   ├── aethercut-linter/      # Technik-, Chroma-, Audio-, SafeZone-, Kollisions- & Visual-Pacing-Linter
│   ├── aethercut-ai-vfx/      # Phase 5: Gepoolte Async-Staging-Bridge (BiRefNet, FlowSeek-s, OFA, BYOL-Plugins)
│   ├── aethercut-mcp/         # rmcp Server (Progress Notifications, SEP-2663 Tasks + Polling Fallback)
│   └── aethercut-daemon/      # CLI + Orchestrator + Origin-gesicherter HTTP/WS Server + 10-Frame-Mikrobenchmark
└── web-inspector/             # TypeScript WebCodecs + WebGL2/Canvas2D Review-UI (100% Firefox-kompatibel)
```

---

## 4. Domänen-Engine: Greenscreen-, Erklär- & Schulungsvideos

1. **VFR-sicherer Ingest & Multi-Stream Auto-Sync:**
   - **Pflicht-VFR-Index:** Beim Import werden Paket-PTS-Deltas geprüft und eine exakte Frame-Tabelle `(frame_idx, pts_ticks, dts_ticks, is_keyframe)` in SQLite gespeichert. Die Timeline arbeitet auf festem CFR-Ausgaberaster via **Nearest-Previous-PTS Hold** (verhindert VFR-Drift bei OBS, Zoom, Teams, macOS Screen Recording und iPhones).
   - **VAD + RANSAC GCC-PHAT Sync:** Synchronisiert Kamera, externes Mikro und Screencast-Audio ausschließlich über **Silero-VAD-gefilterte aktive Sprachfenster** (3–5 Fenster über die Gesamtlänge) mit **RANSAC-Linear-Regression** (immun gegen Stille, Intro-Musik und 50-Hz-Brummen!) + LTC/Timecode-Cross-Check + AAC-Priming-Kompensation. Drift-Ausgleich erfolgt sample-genau über **`rubato`** (Sinc-Resampling). Stumme Screencasts nutzen visuelle/Event-Sync-Anker. Bei geringer Korrelationskonfidenz warnt der Linter (`SYNC_LOW_CONFIDENCE`).
2. **Text-Schnitt, Retake-Detection & Jump-Cut-Glättung:**
   - Kommerziell saubere Default-Pipeline (`faster-whisper` / `Parakeet` + `wav2vec2` Forced Alignment + Silero VAD + akustischer Füllwort-Detektor; optional `CrisperWhisper` als Non-Commercial/BYOL-Plugin).
   - Automatische **Retake-Gruppierung**, Pausen-/Füllwort-Entfernung mit **5 ms Equal-Power-Crossfades** und optionalem **Room-Tone-Padding**, sowie Jump-Cut-Kaschierung über *Micro-Punch-In* (100% → 108% mit Augenlinien-Anker) oder Folien-Cutaways mit J-/L-Cut.
3. **Presenter-Compositing & Dual-Branch Color Safety:**
   - **Dual-Branch-Color-Pipeline:** Kamera-Footage durchläuft IDT → Keying → Grading (und in Phase 5 optionales ACES 2.0 Tone-Mapping). **Folien, Screencasts, Vello-Titel und HTML-Komponenten umgehen jede Cinema-ODT** und werden in `Linear Rec.709` direkt darüber/darunter gemischt – reines Weiß (`#FFFFFF`) und Corporate-Design-Farben bleiben 100% unverfälscht!
   - **Auto-Placement & Grounding:** Kontinuierliche Alpha-Bounding-Box-Analyse speist die First-Class-Layouts (`presenter_full`, `presenter_pip_corner`, `split_explain`), verhindert Kollisionen mit Text/Code-Boxen und kombiniert *Background Light Wrap* mit optionalem *Soft Alpha Shadow* vor weißen Folien.
4. **Screencast-, Folien- & Datenschutz-Werkzeuge:**
   - **Folien-Ingest:** Primär **PDF / SVG / Markdown+Reveal.js** (verlustfrei & deterministisch); `.pptx` klar als *Best-Effort-Static-Import* (via optionalem LibreOffice-Plugin).
   - **Smart Zoom & Pan + Spotlight:** Sanfte Kamerafahrten auf ROI-Boxen/Cursor mit Motion Blur, abgedunkelter Umgebung, Shortcut-Badges, Klick-Ripples und `trim_path`-Pfeilen; alle Grafik-Timings an `word_id`-Transkript-Anker gebunden.
   - **Change-Triggered PII-Redaktion (korrigiert für scrollende Screencasts):** Statt blindem Point-Tracking löst jeder signifikante Frame-Diff eine lokale OCR + Regex/NER-Prüfung (E-Mails, API-Keys, Passwörter, Namen) + Bounding-Box-Matching aus und erzeugt Mosaic-/Blur-Masken. Bei PII-Funden erzwingt der Linter ein **Human-Signoff-Gate** vor dem Final-Export!
5. **Didaktik, Continuity, i18n & Portabilität:**
   - **Narrative / Storyboard Layer + Visual-Pacing-Linter** (warnt bei > 18 s statischem Bild ohne visuellen Impuls).
   - **Shot-to-Shot Continuity** (Lab/Rec.709-Farbabgleich + Voice-EQ-/Lautheits-Matching über mehrere Aufnahmetage).
   - **i18n-Varianten-Branching** (`@i18n.*`-Keys für DE/EN + 16:9/9:16-Varianten), **Pluggable Asset-/Overdub-Provider-Hooks** (`synthetic_audio`-Flag), **`project.collect_archive`** + **`aethercut.lock`** sowie **`system.capabilities`** (inkl. 10-Frame-Mikrobenchmark beim Erststart für realistische Renderzeit-Schätzungen).

---

## 5. Korrigierte 8-Pass SOTA GPU Chroma Keying Pipeline (WGSL)

Alle im Review aufgedeckten Mathematik-, Farbraum- und Reihenfolgefehler (C2) sind vollständig behoben. **Vertrag:** Keying läuft im **Perceptual-/Gamma-Raum** (keine Highlight-Löcher an Brillengläsern!), Compositing ab Pass 7 strikt im **Linear Working Space mit Premultiplied Alpha**.

```mermaid
flowchart LR
    In["Raw Y'CbCr Surface (4:2:0 / 4:2:2 / 10-bit)"] --> P1["Pass 1: Edge-Aware Y'CbCr Upsample (Matrix/Range/Siting) -> RGB_Encoded"]
    P1 --> P2["Pass 2: Key-Branch Bilateral/Temporal Denoise (Perceptual)"]
    P1 --> RGBEnc["RGB_Encoded (unglättet, volle Schärfe)"]
    P2 --> P3["Pass 3: FG-Isolation -> IBK Push-Pull ScreenField / CleanPlate"]
    P3 --> P4["Pass 4: Dual Matte (SoftEdge + Core + Highlight Soft-Knee + Vektor-Masks)"]
    P4 --> P5["Pass 5: Core-Only Median+JFA-SDF | Soft-Only Clip+Gamma -> FinalAlpha"]
    P5 --> P6["Pass 6 (Opt.): AI-Matting Refiner / Fallback (Staging Ringbuffer)"]
    RGBEnc --> IDT["IDT -> Linear Working Space"]
    IDT --> P7["Pass 7: Luma-Preserving Despill (exakte Matrix) -> Premultiply Alpha"]
    P6 --> P7
    P7 --> P8["Pass 8: Soft Shadow auf BG -> Porter-Duff Over -> Inner-Edge Light Wrap"]
    BG["Background / Slide Layer (Linear)"] --> P8
    P8 --> P9["Pass 9 (Diag): 4-Up QOI (< 25 ms) + u32-Fixed-Point Metriken"]
```

### Exakte Spezifikation der 8 Passes (+ Diagnostik)

1. **Pass 1 (`chroma_upsample.wgsl`):** Luma-geführtes Joint-Bilateral-Upsampling (`4:2:0 → 4:4:4`) direkt im kodierten Y'CbCr-Raum unter exakter Auswertung von `color_matrix` (BT.601/709/2020), `color_range` (Limited `16–235` vs. Full) und `chroma_siting` (Left / Center / Top-Left) → Ausgabe `RGB_CameraEncoded`.
2. **Pass 2 (`key_denoise.wgsl`):** Entkoppelter 3×3 Edge-Preserving Bilateral + Motion-Adaptive Temporal Filter im Perceptual-Raum *ausschließlich* für den Key-Zweig.
3. **Pass 3 (`ibk_screen_model.wgsl`):**
   - *Clean-Plate-Mode:* Nutzt leeres Greenscreen-Bild.
   - *Auto-IBK-Mode (ohne Henne-Ei-Fehler):* Stufe 3a isoliert Vordergrundpixel per konservativem `green_weight`/`darks`/`lights`-Schwellwert auf `alpha = 0`; erst Stufe 3b füllt die maskierten Lücken per Multi-Scale Push-Pull-Inpainting aus den reinen Hintergrundpixeln.
4. **Pass 4 (`dual_matte.wgsl`):** Color-Difference-Keying im Perceptual-Raum mit **Highlight-Soft-Knee** (schützt weiße Brillenglas-/Haut-Reflexe vor Löchern) → `RG16F (SoftAlpha, CoreAlpha)` unter Einbezug animierbarer Garbage-/Holdout-Vektormasken.
5. **Pass 5 (`matte_refine.wgsl` – strikt getrennt!):**
   - **Nur `CoreAlpha`:** 3×3 Median-Despeckle + Sub-Pixel-Erosion/Dilatation via Jump-Flooding-SDF (garantiert 100% deckende Haut/Kleidung ohne Löcher).
   - **Nur `SoftAlpha`:** Sanftes `smoothstep(clip_black, clip_white)` + `pow(a, matte_gamma)` (bewahrt 1-Pixel-Haare & Motion Blur vollständig!).
   - Kombination: `FinalAlpha = max(soft_refined, core_eroded)`.
6. **Pass 6 (Optional – korrekt VOR Despill & Composite!):** `ai_matting_bridge` über gepoolten Async-Staging-Ringbuffer (Trimap aus Pass 5 für Haar-Refinement oder Zero-Greenscreen-Fallback via `BiRefNet` / Commercial-API / optionales `MatAnyone 2` NC-Plugin).
7. **Pass 7 (`despill_and_premult.wgsl`):** Wendet Kamera-IDT auf den unglätteten Vordergrund an (`Linear Working Space`), entfernt grünen/blauen Spill mit exakten Working-Space-Luma-Gewichten (`Rec.709: 0.2126, 0.7152, 0.0722`; `ACEScg: 0.2722, 0.6741, 0.0537`), restauriert Luma und **premultipliziert verbindlich**: `FG_premult = Despilled_Linear * FinalAlpha`.
8. **Pass 8 (`lightwrap_shadow_comp.wgsl`):**
   - Optionaler weicher *Soft Alpha Shadow* wird zuerst auf den Hintergrund (`BG`) multipliziert.
   - `FG_premult` wird per Porter-Duff `Over` (`FG_premult + BG_shadowed * (1.0 - FinalAlpha)`) darübergelegt.
   - **Korrekter Inner-Edge Light Wrap:** `inner_edge = clamp(FinalAlpha - blur(FinalAlpha), 0.0, 1.0) * FinalAlpha` maskiert den Dual-Kawase-Blur des Hintergrunds **exakt auf die Vordergrundkante** (nicht in den Hintergrund!).
9. **Pass 9 (`chroma_diag.wgsl`):** Berechnet Metriken (`bg_residual_alpha_pct`, `fg_core_hole_pct`, `edge_spill_score`) deterministisch mit **`u32`-Fixed-Point-Atomics** (kein Float-Atomic-Nichtdeterminismus!) und exportiert das 4-Up-Diagnosebild als **QOI / LZ4-RGBA** (< 25 ms).

---

## 6. Dual-Motion-Graphics (Vello-CPU + Offline-Gehärtete HTML-Bridge)

### 6.1 Fast-Path: Native Rust 2D-Engine (`aethercut-gfx-native`)
- **Renderer:** **`vello_cpu` (SIMD-multithreaded)** als absolut stabile, deterministische Primär-Engine → sRGB-to-Linear-Konvertierung + Premultiplied-Alpha-Upload in `wgpu` (optionales `vello_gpu` zuschaltbar).
- **Typografie & Layout:** **Parley** (reines Rust **HarfRust**, `icu4x`, Bidi, Emoji) + **Taffy** (Flexbox Auto-Layout für dynamische Lower Thirds, Callout-Boxen und Word-Captions) + **Velato** (Lottie) + `vello_svg`.
- **Font-Portabilität:** Alle im Projekt verwendeten Schriftarten werden beim Hinzufügen zwingend in `project/assets/fonts/` gebündelt und in `aethercut.lock` gehasht (keine System-Font-Fallback-Überraschungen).

### 6.2 Rich-Web-Path: Gehärtete HTML/SVG/Canvas-Bridge (`aethercut-gfx-web`)
- **Echte Offline-Netzwerk-Isolation (Sicherheits-Fix H4):** Kein `--disable-network-service-sandbox`! Stattdessen aktive Chromium-Sandbox + `--host-resolver-rules="MAP * ~NOTFOUND, EXCLUDE 127.0.0.1"` + `--proxy-server="http://127.0.0.1:0"` + CDP `Fetch.enable` (blockt alle Requests außerhalb des lokalen Asset-Servers; unter Linux zusätzlich Network-Namespace).
- **Deterministische Flags & Single-Clock-Contract:**
  - Pflicht-Flags: `--deterministic-mode --run-all-compositor-stages-before-draw --disable-threaded-animation --disable-checker-imaging --disable-image-animation-resync --disable-new-content-rendering-timeout` (+ `--enable-begin-frame-control`, per Runtime-Capability-Probe verifiziert, mit automatischem `Page.captureScreenshot`-Fallback).
  - **Einheitliches Zeitmodell:** Kein Gegeneinander von Virtual-Time und CSS-Timern – alle Templates implementieren `await window.__AETHER_RENDER_FRAME__({ frame, timeSec, props })` (inkl. `await document.fonts.ready`).
  - **State-Hash-Cache:** Eine 10-Sekunden-Folie mit 3 Aufdeck-Schritten rendert nur **3 Frames** statt 300.

---

## 7. Audio-DSP-, Voice-Chain- & Broadcast-Loudness-Engine (`aethercut-audio`)

- **Internes Format:** 48 kHz, 32-bit Float, Sample-genaue Busse (`Voice`, `Screencast`, `Music`, `SFX`, `Ambience` → `Master`).
- **Sample-Rate- & Drift-Hygiene:** Alle heterogenen Eingänge (16/32 kHz Zoom, 44.1 kHz USB-Mikro, 48 kHz Kamera) sowie GCC-PHAT-Drift-Korrekturen laufen über **`rubato`** (hochwertiges Sinc-Resampling); **`signalsmith-stretch`** (MIT) kommt ausschließlich bei bewussten Speed-Ramps zum Einsatz.
- **Schnitt-Sauberkeit:** Jeder automatische Text-/Pausen-Schnitt setzt standardmäßig **5 ms Equal-Power-Crossfades** plus optionales kurzes **Room-Tone-Padding** (verhindert hörbare Klicks/Knackser und unnatürliche Totenstille).
- **Komplette Broadcast-Voice-Chain (Default für Schulungsvideos):**
  1. High-Pass-Filter (80 Hz)
  2. **DeepFilterNet 3** (MIT/Apache-2.0, 48 kHz Denoise + Dereverb; optional **MossFormer2** für Offline-Studio-Batch)
  3. Parametrischer EQ (Präsenz & Wärme)
  4. Kompressor + De-Esser
  5. Sidechain Auto-Ducking auf `Music Bus` (Lookahead 120 ms, -14 bis -20 dB)
  6. **2-Pass EBU R128 (`ebur128`) + True-Peak-Brickwall-Limiter (-1.0 dBTP):** Pass 1 misst die integrierte Lautheit der fertigen Timeline; Pass 2 wendet den exakten Gain auf Zielwert (**-16 LUFS** E-Learning / **-14 LUFS** YouTube / **-23 LUFS** Broadcast) inkl. True-Peak-Limiting an.

---

## 8. Web-Preview- & Review-Inspector (v1 – 100% Firefox-kompatibel)

- **Security:** Bindet ausschließlich an `127.0.0.1:7842`, erzwingt strikte **`Origin`-Header-Validierung** gegen Cross-Site WebSocket Hijacking (CSWSH) und authentifiziert über ein Session-Token im ersten WebSocket-Handshake-Frame (nicht in der URL).
- **Flüssiges, frame-genaues Scrubbing ohne fMP4-Overhead:**
  - Der Daemon streamt Proxy-H.264-Frames direkt als **rohe Pakete mit 20-Byte-Binary-Header** (`tick_u64, flags, codec_cfg_id, payload_len`) über WebSocket.
  - Der Browser-Web-Worker füttert sie direkt in **`WebCodecs VideoDecoder`** und zeichnet auf **WebGL2 / 2D-Canvas (`drawImage(videoFrame)`)** mit striktem `videoFrame.close()`-Cleanup – läuft **100% stabil in Mozilla Firefox** (Windows/Linux/macOS), Chrome und Safari (WebGPU rein optional).
- **Chroma-Prüfmodus & Coalesced Live-Sliders:**
  - Bei Pause/Inspektion liefert der Daemon das 4-Up- oder Vollbild-Diagnosebild in **QOI / LZ4-RGBA (< 25 ms)**.
  - Slider-Bewegungen senden transiente Preview-Updates (60 Hz) ohne Undo-Flut; erst bei `pointerup` (oder 300 ms Debounce) wird ein einzelner atomarer `apply_patch` mit `base_revision_id` committed.
- **Räumlicher Review-Loop:** Klick ins Bild speichert `(timecode_tick, x_norm, y_norm, comment)` in der Review-Queue. Über MCP (`review.request_human_signoff` mit Task-Status `input_required` bzw. Polling-Fallback) übernimmt der KI-Agent das Feedback direkt.

---

## 9. Realistische 5-Phasen-Umsetzungs-Roadmap (Review-Bereinigt)

| Phase | Fokus & Crates | Hartes Abnahmekriterium |
| :--- | :--- | :--- |
| **Phase 1: Deterministischer Schnitt-Kern & MCP** | `ir` (`7_056_000_000` Ticks, `i128`, OCC-Patches, CoW-Snapshots, Undo-Tree), `io` (nur **LGPL-FFmpeg** + VFR-PTS-Index + HW-Decode/Encode + Rec.709-Color-Tags + CI-LGPL-Audit), `gpu` (`wgpu` Linear-Rec.709-Compositor, `Rgba16Float`-Pool, VRAM-Arbiter), `audio` (48 kHz Mixer, `rubato`, 5 ms Cut-Crossfades), `mcp` (`rmcp` + SEP-2663 + Polling-Fallback), `daemon` (CLI + Mikrobenchmark) | Agent schneidet VFR-Screencast + Kamera frame-genau, prüft Frames als QOI/PNG, exportiert farbtreues Rec.709-MP4 (QuickTime-geprüft) ohne Audio-Knackser |
| **Phase 2: Media Intelligence, Sync & Web-Inspector v1** | `inference` (`ort`/`whisper-rs`), `ingest` (SQLite-WAL, kommerziell sauberes STT `faster-whisper`/`Parakeet` + `wav2vec2` + Silero VAD + optionales CrisperWhisper-Plugin, Retakes, VAD+RANSAC-GCC-PHAT, PDF/SVG/Markdown-Folien), `web-inspector` (Origin-gesicherter Binary-Chunk-WS + WebCodecs + **WebGL2/Canvas2D** in Firefox + räumliche Kommentare) | Kamera + Mikro + VFR-Screencast syncen automatisch; Text-Schnitt & Browser-Review in Mozilla Firefox laufen mit < 50 ms Scrub-Latenz |
| **Phase 3: Korrigierter GPU Chroma Keyer & Studio-Layouts** | `keyer` (korrigierte 8-Pass-Pipeline: Y'CbCr-Upsample → Perceptual Keying/IBK → Core-Only-JFA-SDF → Linear Premult Despill → Inner-Edge Light Wrap + Soft Shadow → `u32`-Diagnostik + QOI), Auto-Placement, `linter` (Technik/Chroma/Kollision/Pacing), Coalesced Live-Chroma-Slider im Web-Inspector | Studio-sauberer Greenscreen vor hellen/dunklen Folien bei > 60 fps (1080p); selbstkorrigierender Agent-Chroma-Loop |
| **Phase 4: Dual-Motion-Graphics, Erklär-Suite, Audio Pro & i18n** | `gfx-native` (`vello_cpu` SIMD + Parley + Taffy + Velato + Font-Bundling), `gfx-web` (`chrome-headless-shell` offline-isoliert + Single-Clock + State-Hash-Cache), Smart-Zoom/Spotlight, Change-Triggered PII-OCR-Blur (+ Signoff-Gate), Audio-Pro (`DeepFilterNet 3`, Broadcast-Voice-Chain, Sidechain-Ducking, 2-Pass-EBU-R128 + True-Peak-Limiter), i18n-Varianten | Vollständig autonom produzierte, sendefähige Erklär- & Schulungsvideos (Code/Formeln/Charts, SRT/WebVTT, LMS-Kapitel, DE/EN) |
| **Phase 5: Cinema Color, AI-VFX & Scale** | Optionales `OCIO v2 / ACES 2.0` (Dual-Branch Scene vs. Display, via gebackener LUT oder SPIR-V→naga), optionales `gpu-video` (Linux/Win), `ai-vfx` (gepoolte Async-Staging-Ringbuffer, KLT/CSRT + `FlowSeek-s` + `BiRefNet` + optionale BYOL/NC-Plugins wie `MatAnyone 2`/`CoTracker3`), Shot-to-Shot-Continuity, OTIO-Adapter, `project.collect_archive`, Multi-Worker-Segment-Render + SSIM/PSNR/LUFS-CI | Vollständige SOTA-Plattform für lokale Workstations & Cloud-Pipelines mit automatisierter Golden-Frame- & Loudness-CI |

---

## Anhang A: Unabhängiges Kritik-Review – Auflösungsprotokoll (24/24 gelöst)

Die v2.0-Spezifikation wurde durch einen unabhängigen Principal-Systems-Architect-Subagenten auf Fehler, Machbarkeit, Browser-/Plattform-Fallen und Lizenzrisiken geprüft. Alle **24 Kritikpunkte** wurden in dieser v2.1 vollständig aufgelöst:

| ID | Schwere | Kritikpunkt des unabhängigen Reviewers | Konkrete Auflösung in v2.1 |
| :--- | :--- | :--- | :--- |
| **C1** | CRITICAL | OpenColorIO v2 besitzt kein `GPU_LANGUAGE_WGSL` | Reine Rust/WGSL Color-Pipeline (Linear Rec.709 + Kamera-IDTs + `65³` 3D-LUTs) als Core; optionales OCIO v2 erst in Phase 5 via gebackener Shaper+LUT oder `GLSL_VK_4_6 → SPIR-V → naga → WGSL` |
| **C2** | CRITICAL | 6 Fehler im GPU Chroma Keyer (invertierter Light Wrap, JFA-SDF zerstört Haare, Pass 8 nach Pass 7, Linear-Highlight-Löcher, Premult-Lücke, IBK Henne-Ei) | Komplett neu geordnete 8-Pass-Pipeline: Y'CbCr-Upsample → Perceptual Keying/Highlight-Soft-Knee → FG-Isolation vor IBK → Core-Only-JFA-SDF → optionaler AI-Pass VOR Despill → Linear Premult Despill (exakte Luma-Matrix) → Soft Shadow → Over → korrekter Inner-Edge Light Wrap |
| **C3** | CRITICAL | Kommerzielle Lizenz-Bombe (CrisperWhisper, MatAnyone 2, SAM2Matting, CoTracker3 sind NC; RVM ist GPLv3) | 100% Commercial-Safe Defaults über alle Phasen (`faster-whisper`/`Parakeet`+`wav2vec2`+Silero VAD, KLT/CSRT+`FlowSeek-s`, `BiRefNet`/Commercial-API, `DeepFilterNet 3`); NC-Modelle strikt als Opt-in/BYOL; RVM gestrichen |
| **C4** | CRITICAL | `gpu-video` hat kein macOS, kein H.265-Decode, kein AV1-Decode & erzwingt Vulkan auf Windows | Phase 1–4 strikt auf LGPL-FFmpeg (`AVHWDeviceContext`: D3D11VA/NVDEC/VideoToolbox/VAAPI); `gpu-video` erst als optionaler Phase-5-Fast-Path |
| **C5** | CRITICAL | VFR-Screencasts (OBS/Zoom/macOS) & stumme Screencasts brechen lineare Drift-Korrektur | Pflicht-VFR-PTS-Index in SQLite + CFR-Ausgaberaster via Nearest-Previous-PTS Hold + visueller/Event-Sync-Fallback für stumme Screencasts |
| **C6** | CRITICAL | „Bit-deterministischer MP4-Export“ mit GPU/HW-Encode/Chromium ist unmöglich | Sauberes 3-Klassen-Determinismus-Modell (Bit-exakt für IR/Audio, Perzeptuell PSNR/SSIM/ΔE2000 für GPU/HW, optionaler CPU-Reference-Mode) + `u32`-Fixed-Point-Atomics |
| **C7** | CRITICAL | Widerspruch: `aethercut-ai` erst in Phase 4, aber Phase 1/3 brauchen STT/OCR | Aufgespalten in schlankes `aethercut-inference` (ab Phase 2, `ort`/`whisper-rs`) und `aethercut-ai-vfx` (Phase 5) |
| **H1** | HIGH | ACES 2.0 ODT verfärbt weiße Folien & Corporate-Design-Farben | Dual-Branch-Color-Pipeline: Display-Referred Folien/Screencasts/Grafiken umgehen jede Cinema-ODT; Linear Rec.709 als Erklärvideo-Default |
| **H2** | HIGH | `wgpu` ↔ CUDA External-Memory-Interop verursacht Semaphore-Deadlocks bei < 3% Gewinn für AI-Nodes | External-Memory für AI-Nodes gestrichen → gepoolte Async-Staging-Ringbuffer (< 0,5 ms/1080p); Zero-Copy nur für HW-Decode → `wgpu` |
| **H3** | HIGH | Firefox WebGPU-in-Worker/ExternalTexture instabil; unnötiger fMP4-Overhead; 4K-PNG > 150 ms; Slider-Undo-Flut; CSWSH | WebGL2/Canvas2D primär (100% Firefox-stabil); 20-Byte Binary-Chunk-Stream statt fMP4; QOI/LZ4-RGBA (< 25 ms); Slider-Coalescing; `Origin`-Validierung + Handshake-Token |
| **H4** | HIGH | `--disable-network-service-sandbox` reißt Sicherheitsloch; Clock-Konflikt bei Chromium | Flag sofort entfernt; echte Offline-Isolation (`--host-resolver-rules`, `--proxy-server`, `Fetch.enable`); Pflicht-Flags + Single-Clock-Contract + Runtime-Capability-Test |
| **H5** | HIGH | `705_600_000` Ticks bricht bei 1 µs (MKV/WebCodecs), `i64`-Overflow, NTSC-Audio-Kadenz | Timebase erhöht auf `7_056_000_000` Ticks/s (1 µs = 7056 exakt!), `i128`-Arithmetik, 5-Frame-NTSC-Sample-Akkumulator, OTIO-Rate-Adapter |
| **H6** | HIGH | Phase 1 massiv überladen (9–14 Mannmonate) | Umgebaut auf realistischen 5-Phasen-Plan mit kleinem, rasch testbarem Phase-1-Schnitt-Kern |
| **H7** | HIGH | Audio-Knackser, Sample-Rate-Mismatch, `signalsmith-stretch`-Fehlgebrauch, fehlende Dynamics & 2-Pass-LUFS | `rubato` für Sample-Rate & Drift; 5 ms Equal-Power-Crossfades + Room-Tone; komplette Broadcast-Voice-Chain + 2-Pass-EBU-R128 + True-Peak-Limiter (-1.0 dBTP) |
| **H8** | HIGH | 8–12 GB VRAM-OOM; 10-bit 4:2:2 HW-Decode-Lücke; OpenH264 Baseline-Qualität; QuickTime-Gamma-Shift | Zentraler VRAM-Phase-Scheduler; `Rgba16Float` Default-Export; 4:2:2 CPU-Fallback; SVT-AV1/libvpx/ProRes statt OpenH264; Pflicht-Color-Tags (`1-1-1` / `nclc`) |
| **M1** | MEDIUM | Concurrent-Mutation-Race (Agent vs. Mensch) & fehlendes Crash-Recovery | Optimistic Concurrency Control (`base_revision_id`), Immutable CoW-Snapshots für Exports, SQLite `WAL`, atomare Writes + Segment-Checkpoints |
| **M2** | MEDIUM | `CoTracker3` versagt bei scrollenden Screencasts (PII-Leak!) | Change-Triggered OCR-Re-Detection + Bounding-Box-Matching + verpflichtendes Human-Signoff-Gate vor Export |
| **M3** | MEDIUM | `vello_gpu` noch unreif; sRGB→Linear-Falle; Font-Drift zwischen Maschinen | `vello_cpu` (SIMD) als Primär-Engine, explizite sRGB→Linear-Konvertierung, Pflicht-Font-Bundling in `assets/fonts/` |
| **M4** | MEDIUM | MCP SEP-2663 noch nicht von allen Clients unterstützt | Handshake-Capability-Check + automatischer Fallback auf `jobs.status`/`jobs.cancel` |
| **M5** | MEDIUM | GCC-PHAT versagt bei Stille/Intro-Musik/Brummen | Silero-VAD-gefilterte Sprachfenster + RANSAC-Linear-Regression + `SYNC_LOW_CONFIDENCE`-Linter-Warnung |
| **L1–L4** | LOW | Single-Binary-Claim, LibreOffice-PPTX-Grenzen, statische Renderzeit-Schätzung, GPL-FFmpeg-Risiko | Modulares Plugin-Packaging, PDF/SVG/Reveal.js als Primär-Ingest, 10-Frame-Mikrobenchmark beim Erststart, CI-LGPL-Buildconf/Symbol-Audit |
