//! Core stateful AetherCut Engine orchestrating IR, VFR I/O, GPU Compositor, Audio Mixer,
//! Inspection (Frame & Contact Sheet), and Async Export Jobs.

use aethercut_audio::{
    AudioMixReport, BroadcastChainConfig, LoudnessReport, MasteringProfile, SourceAudio,
    analyze_master_audio, apply_sidechain_ducking, detect_silence_regions,
    master_broadcast_ebu_r128, measure_ebu_r128_lufs, measure_true_peak_dbtp, plan_ai_mastering,
    process_clip_dsp, process_voice_chain, render_timeline_audio,
    render_timeline_audio_with_options, resample_stereo_f32,
};
use aethercut_gfx_native::{NativeGfxEngine, NativeOverlayTemplate};
use aethercut_gfx_web::{OfflineSandboxConfig, WebGfxBridge, WebTemplateSpec};
use aethercut_gpu::{
    BenchmarkResult, ColorGradeParams, ColorScopesReport, GpuAdapterInfo, GpuCompositor, GpuContext,
    VramArbiter, build_contact_sheet, compute_color_scopes, encode_png, encode_qoi,
    render_timeline_frame_with_fx,
};
use aethercut_keyer::{
    AlphaBoundingBox, ChromaDiagMetrics, ChromaKeyParams, DiagViewMode, GpuChromaKeyer,
    GreenscreenScanResult, PresenterLayoutPreset, compute_presenter_transform,
    prescan_greenscreen_rgba,
};
use aethercut_linter::{LintContext, LintReport, lint_project};
use aethercut_inference::{
    AdaptiveEnergyVad, ModelManager, Transcript, VadEngine, VadSegmentFallbackProvider,
    run_vram_sequenced_stt, stereo_to_mono,
};
use aethercut_ingest::{
    IngestDb, ImportedSlideDeck, OcrTextBox, PiiDetection, PiiScanReport, RetakeGroup,
    ReviewComment, SmartZoomRoi, SyncResult, build_cut_by_transcript_ops,
    build_remove_silences_ops, build_smart_zoom_transform, detect_retakes, import_pdf_slides,
    scan_ocr_boxes_for_pii, sync_audio_files,
};
use aethercut_io::{
    DecoderPool, ExportConfig, FrameIndexStore, Mp4Exporter, SelectedEncoders,
    decode_audio_pcm_f32, probe_and_index, probe_available_encoders,
};
use aethercut_ir::{
    AetherLockManifest, Animatable, CanvasSpec, ChapterEntry, ClipAudioDsp, ColorBranch, FrameRate,
    I18nCatalog, IrOp, IrStore, IrTransaction, Keyframe, MasterBusDsp, ProjectDocument,
    SidechainDuckConfig, SubtitleCue, TICKS_PER_MS, TICKS_PER_SEC, Tick, collect_project_archive,
    export_chapters, export_srt, export_webvtt, format_timecode, load_project, save_atomic,
    ticks_to_samples_floor,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Working,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportJobInfo {
    pub job_id: String,
    pub state: JobState,
    pub progress_frames: u64,
    pub total_frames: u64,
    pub output_path: String,
    pub encoders: Option<SelectedEncoders>,
    pub audio_report: Option<AudioMixReport>,
    pub elapsed_ms: f64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemCapabilities {
    pub version: String,
    pub ticks_per_sec: i64,
    pub gpu: GpuAdapterInfo,
    pub vram_budget_mb: u64,
    pub encoders_1080p30: SelectedEncoders,
    pub microbenchmark_1080p: BenchmarkResult,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrameInspectResult {
    pub tick: Tick,
    pub timecode: String,
    pub width: u32,
    pub height: u32,
    pub format: String,
    pub output_path: String,
    pub byte_size: usize,
    pub render_ms: f64,
}

pub struct AetherEngine {
    store: Mutex<IrStore>,
    project_path: Mutex<Option<PathBuf>>,
    data_dir: PathBuf,
    index_store: Mutex<FrameIndexStore>,
    ingest_db: Mutex<IngestDb>,
    model_manager: ModelManager,
    decoder_pool: Mutex<DecoderPool>,
    video_streams: Mutex<HashMap<String, i32>>,
    audio_source_cache: Mutex<HashMap<String, SourceAudio>>,
    compositor: Arc<GpuCompositor>,
    keyer: Arc<GpuChromaKeyer>,
    gfx_native: Arc<NativeGfxEngine>,
    gfx_web: Arc<WebGfxBridge>,
    pii_detections: Mutex<Vec<PiiDetection>>,
    i18n_catalog: Mutex<I18nCatalog>,
    active_locale: Mutex<String>,
    cached_bench: Mutex<Option<BenchmarkResult>>,
    jobs: Arc<Mutex<HashMap<String, ExportJobInfo>>>,
    cancel_flags: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
}

impl AetherEngine {
    /// Create a new engine backed by a high-performance GPU (`wgpu`) and SQLite VFR/Ingest DB.
    pub fn new(index_db_path: Option<&Path>) -> anyhow::Result<Self> {
        Self::new_with_data_dir(index_db_path, None)
    }

    /// Create a new engine with an explicit writable user data directory (used by installed Windows/macOS builds
    /// so `projects/`, `archives/`, `third_party/models/` & `third_party/chromium/` never write into `Program Files` or `.app`).
    pub fn new_with_data_dir(
        index_db_path: Option<&Path>,
        data_dir: Option<&Path>,
    ) -> anyhow::Result<Self> {
        let base_data_dir = data_dir
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let gpu_ctx = GpuContext::new_high_performance(VramArbiter::DEFAULT_BUDGET_BYTES)?;
        let keyer = Arc::new(GpuChromaKeyer::new(&gpu_ctx));
        let compositor = Arc::new(GpuCompositor::new(gpu_ctx));
        let gfx_native = Arc::new(NativeGfxEngine::new()?);
        let mut web_cfg = OfflineSandboxConfig::default();
        if web_cfg.chromium_binary.is_relative() {
            web_cfg.chromium_binary = base_data_dir.join(&web_cfg.chromium_binary);
        }
        let gfx_web = Arc::new(WebGfxBridge::new(web_cfg)?);
        let (index_store, ingest_db) = match index_db_path {
            Some(p) => (
                FrameIndexStore::open(p)?,
                IngestDb::open(p.with_extension("ingest.sqlite"))?,
            ),
            None => (FrameIndexStore::open_in_memory()?, IngestDb::open_in_memory()?),
        };
        let initial_doc = ProjectDocument::new("Untitled", CanvasSpec::default());
        Ok(Self {
            store: Mutex::new(IrStore::new(initial_doc)),
            project_path: Mutex::new(None),
            model_manager: ModelManager::new(base_data_dir.join("third_party").join("models"), true),
            data_dir: base_data_dir,
            index_store: Mutex::new(index_store),
            ingest_db: Mutex::new(ingest_db),
            decoder_pool: Mutex::new(DecoderPool::new(4)),
            video_streams: Mutex::new(HashMap::new()),
            audio_source_cache: Mutex::new(HashMap::new()),
            compositor,
            keyer,
            gfx_native,
            gfx_web,
            pii_detections: Mutex::new(Vec::new()),
            i18n_catalog: Mutex::new(I18nCatalog::new("de")),
            active_locale: Mutex::new("de".into()),
            cached_bench: Mutex::new(None),
            jobs: Arc::new(Mutex::new(HashMap::new())),
            cancel_flags: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    pub fn system_capabilities(&self) -> anyhow::Result<SystemCapabilities> {
        let mut bench_guard = self.cached_bench.lock().unwrap_or_else(|e| e.into_inner());
        let bench = match &*bench_guard {
            Some(b) => b.clone(),
            None => {
                let b = self.compositor.run_microbenchmark_10_frames()?;
                *bench_guard = Some(b.clone());
                b
            }
        };
        let encoders = probe_available_encoders(1920, 1080, FrameRate::FPS_30)?;
        Ok(SystemCapabilities {
            version: env!("CARGO_PKG_VERSION").into(),
            ticks_per_sec: aethercut_ir::TICKS_PER_SEC,
            gpu: self.compositor.ctx.adapter_info.clone(),
            vram_budget_mb: self.compositor.ctx.arbiter.budget_bytes() / (1024 * 1024),
            encoders_1080p30: encoders,
            microbenchmark_1080p: bench,
        })
    }

    pub fn project_create(
        &self,
        name: &str,
        width: u32,
        height: u32,
        fps: FrameRate,
        save_path: Option<PathBuf>,
    ) -> anyhow::Result<serde_json::Value> {
        let safe_w = (width.clamp(160, 7680) / 2) * 2;
        let safe_h = (height.clamp(90, 4320) / 2) * 2;
        let safe_fps = if fps.num == 0 || fps.den == 0 {
            FrameRate::FPS_30
        } else {
            fps
        };
        let canvas = CanvasSpec {
            width: safe_w,
            height: safe_h,
            fps: safe_fps,
            ..CanvasSpec::default()
        };
        let doc = ProjectDocument::new(name, canvas);
        let summary = doc.compact_summary();
        if let Some(ref p) = save_path {
            save_atomic(&doc, p)?;
        }
        *self.store.lock().unwrap_or_else(|e| e.into_inner()) = IrStore::new(doc);
        *self.project_path.lock().unwrap_or_else(|e| e.into_inner()) = save_path;
        Ok(summary)
    }

    pub fn project_open(&self, path: PathBuf) -> anyhow::Result<serde_json::Value> {
        let doc = load_project(&path)?;
        // Re-index all existing video assets into the SQLite VFR store
        {
            let mut idx = self.index_store.lock().unwrap_or_else(|e| e.into_inner());
            let mut vs_map = self.video_streams.lock().unwrap_or_else(|e| e.into_inner());
            for asset in doc.assets.values() {
                if Path::new(&asset.path).exists()
                    && let Ok(probed) =
                        probe_and_index(&asset.path, &asset.id, asset.color_branch, &mut idx)
                        && let Some(v_idx) = probed.video_stream_idx {
                            vs_map.insert(probed.asset.sha256, v_idx);
                        }
            }
        }
        let summary = doc.compact_summary();
        *self.store.lock().unwrap_or_else(|e| e.into_inner()) = IrStore::new(doc);
        *self.project_path.lock().unwrap_or_else(|e| e.into_inner()) = Some(path);
        Ok(summary)
    }

    pub fn project_get_summary(&self) -> serde_json::Value {
        self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow().compact_summary()
    }

    pub fn project_snapshot(&self) -> Arc<ProjectDocument> {
        self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow()
    }

    pub fn project_dir(&self) -> Option<PathBuf> {
        self.project_path
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
    }

    pub fn project_path(&self) -> Option<PathBuf> {
        self.project_path.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Create a fresh studio project with default V1/A1 tracks and Broadcast LUFS target.
    pub fn project_create_studio(
        &self,
        name: &str,
        width: u32,
        height: u32,
        fps: FrameRate,
        loudness_target_lufs: f32,
        save_path: Option<PathBuf>,
    ) -> anyhow::Result<serde_json::Value> {
        let canvas = CanvasSpec {
            width: width.clamp(320, 7680) & !1,
            height: height.clamp(180, 4320) & !1,
            fps,
            loudness_target_lufs: loudness_target_lufs.clamp(-30.0, -6.0),
            ..CanvasSpec::default()
        };
        let mut doc = ProjectDocument::new(name, canvas);
        doc.tracks.push(aethercut_ir::Track {
            id: "v1_main".into(),
            name: "Video 1".into(),
            kind: aethercut_ir::TrackKind::Video,
            muted: false,
            locked: false,
            clips: Vec::new(),
        });
        doc.tracks.push(aethercut_ir::Track {
            id: "a1_main".into(),
            name: "Audio 1".into(),
            kind: aethercut_ir::TrackKind::Audio,
            muted: false,
            locked: false,
            clips: Vec::new(),
        });
        let summary = doc.compact_summary();
        if let Some(ref p) = save_path {
            if let Some(parent) = p.parent()
                && !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent)?;
                }
            save_atomic(&doc, p)?;
        }
        *self.store.lock().unwrap_or_else(|e| e.into_inner()) = IrStore::new(doc);
        *self.project_path.lock().unwrap_or_else(|e| e.into_inner()) = save_path;
        Ok(summary)
    }

    /// Atomically save the active project snapshot to a new path and make it active.
    pub fn project_save_as(&self, path: PathBuf) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        save_atomic(&doc, &path)?;
        *self.project_path.lock().unwrap_or_else(|e| e.into_inner()) = Some(path.clone());
        Ok(serde_json::json!({
            "saved_path": path.to_string_lossy(),
            "revision_id": doc.revision_id,
            "name": doc.name
        }))
    }

    /// Save active project to its current path (or auto-create under `projects/<safe>.aethercut.json`).
    pub fn project_save_current(&self) -> anyhow::Result<serde_json::Value> {
        let existing = self.project_path.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let target = existing.unwrap_or_else(|| {
            let name = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow().name.clone();
            let safe: String = name
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' })
                .collect();
            self.data_dir
                .join("projects")
                .join(format!("{safe}.aethercut.json"))
        });
        self.project_save_as(target)
    }

    /// Rename the active project atomically (Undo-able) and persist to disk if a project path is bound.
    pub fn project_rename(&self, new_name: &str) -> anyhow::Result<serde_json::Value> {
        let rev = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow().revision_id;
        let summary = self.project_apply_patch(
            IrTransaction {
                base_revision_id: rev,
                reason: format!("project.rename '{new_name}'"),
                ops: vec![IrOp::RenameProject {
                    name: new_name.trim().to_string(),
                }],
            },
            false,
        )?;
        if let Some(p) = self.project_path.lock().unwrap_or_else(|e| e.into_inner()).clone() {
            let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
            save_atomic(&doc, &p)?;
        }
        Ok(summary)
    }

    /// Duplicate the active project snapshot into a sibling copy without switching away (or optionally switch).
    pub fn project_duplicate(&self, new_name: Option<&str>) -> anyhow::Result<serde_json::Value> {
        let mut copy = (*self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow()).clone();
        let base_name = new_name
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("{} (Kopie)", copy.name));
        copy.name = base_name.clone();
        copy.project_id = uuid::Uuid::new_v4();

        let dir = self
            .project_dir()
            .unwrap_or_else(|| self.data_dir.join("projects"));
        std::fs::create_dir_all(&dir)?;
        let safe: String = base_name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' })
            .collect();
        let mut target = dir.join(format!("{safe}.aethercut.json"));
        let mut idx = 2u32;
        while target.exists() {
            target = dir.join(format!("{safe}_{idx}.aethercut.json"));
            idx += 1;
        }
        save_atomic(&copy, &target)?;
        Ok(serde_json::json!({
            "name": copy.name,
            "path": target.to_string_lossy(),
        }))
    }

    /// Export a self-contained backup archive (`project.json` + `aethercut.lock` + copied assets).
    pub fn project_create_backup_archive(&self) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let safe: String = doc
            .name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' })
            .collect();
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let out_dir = self.data_dir.join("archives").join(format!("{safe}_{ts}"));
        let manifest = collect_project_archive(&doc, &out_dir, "de")?;
        Ok(serde_json::json!({
            "archive_dir": out_dir.to_string_lossy(),
            "asset_count": manifest.assets.len(),
            "project_name": doc.name,
        }))
    }

    /// Update a clip's BlendMode, Transitions (In/Out), and/or ClipAudioSpec in 1 atomic OCC patch.
    pub fn clip_set_properties(
        &self,
        clip_id: &str,
        blend_mode: Option<aethercut_ir::BlendMode>,
        transition_in: Option<Option<aethercut_ir::TransitionSpec>>,
        transition_out: Option<Option<aethercut_ir::TransitionSpec>>,
        audio: Option<aethercut_ir::ClipAudioSpec>,
    ) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let mut ops = Vec::new();
        if let Some(bm) = blend_mode {
            ops.push(IrOp::SetClipBlendMode {
                clip_id: clip_id.to_string(),
                blend_mode: bm,
            });
        }
        if let Some(tr_in) = transition_in {
            ops.push(IrOp::SetTransitionIn {
                clip_id: clip_id.to_string(),
                transition: tr_in,
            });
        }
        if let Some(tr_out) = transition_out {
            ops.push(IrOp::SetTransitionOut {
                clip_id: clip_id.to_string(),
                transition: tr_out,
            });
        }
        if let Some(aud) = audio {
            ops.push(IrOp::SetClipAudio {
                clip_id: clip_id.to_string(),
                audio: aud,
            });
        }
        if ops.is_empty() {
            return Ok(doc.compact_summary());
        }
        self.project_apply_patch(
            IrTransaction {
                base_revision_id: doc.revision_id,
                reason: format!("clip.set_properties {clip_id}"),
                ops,
            },
            false,
        )
    }

    /// Set gain (dB) and mute state of a Fairlight audio bus in 1 atomic OCC patch.
    pub fn audio_set_bus(
        &self,
        bus: aethercut_ir::AudioBusId,
        gain_db: f32,
        muted: bool,
    ) -> anyhow::Result<serde_json::Value> {
        let rev = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow().revision_id;
        self.project_apply_patch(
            IrTransaction {
                base_revision_id: rev,
                reason: format!("audio.set_bus {bus:?} {gain_db:+.1}dB muted={muted}"),
                ops: vec![IrOp::SetAudioBus {
                    bus,
                    gain_db: gain_db.clamp(-60.0, 24.0),
                    muted,
                }],
            },
            false,
        )
    }

    /// Configure live sidechain auto-ducking on a Fairlight audio bus in 1 atomic OCC patch.
    pub fn audio_set_bus_ducking(
        &self,
        bus: aethercut_ir::AudioBusId,
        duck: Option<SidechainDuckConfig>,
    ) -> anyhow::Result<serde_json::Value> {
        let rev = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow().revision_id;
        self.project_apply_patch(
            IrTransaction {
                base_revision_id: rev,
                reason: format!("audio.set_bus_ducking {bus:?}"),
                ops: vec![IrOp::SetAudioBusDucking {
                    bus,
                    sidechain_duck: duck,
                }],
            },
            false,
        )
    }

    /// Replace or clear keyframes on a single clip animation channel (`pos_x`, `pos_y`,
    /// `scale_x`, `scale_y`, `rotation_deg`, `opacity`, `gain_db`) in 1 atomic OCC patch.
    pub fn clip_set_keyframes(
        &self,
        clip_id: &str,
        channel: &str,
        mut keyframes: Vec<Keyframe<f32>>,
        static_value: Option<f32>,
    ) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let clip = doc
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .find(|c| c.id == clip_id)
            .ok_or_else(|| anyhow::anyhow!("clip '{clip_id}' not found"))?;

        let clamp_val = |v: f32| -> f32 {
            let v = if v.is_finite() { v } else { 0.0 };
            match channel {
                "opacity" => v.clamp(0.0, 1.0),
                "scale_x" | "scale_y" | "scale_xy" => v.clamp(0.05, 8.0),
                "rotation_deg" => v.clamp(-3600.0, 3600.0),
                "gain_db" => v.clamp(-60.0, 24.0),
                _ => v.clamp(-8000.0, 8000.0),
            }
        };

        // Sanitize, clamp, sort and deduplicate keyframes by tick (last wins).
        for kf in &mut keyframes {
            kf.tick = kf.tick.max(0);
            kf.value = clamp_val(kf.value);
        }
        keyframes.sort_by_key(|k| k.tick);
        let mut deduped: Vec<Keyframe<f32>> = Vec::with_capacity(keyframes.len());
        for kf in keyframes {
            if let Some(last) = deduped.last_mut()
                && last.tick == kf.tick {
                    *last = kf;
                    continue;
                }
            deduped.push(kf);
        }

        let merge_vec2 = |existing: &Animatable<[f32; 2]>,
                          axis: usize,
                          kfs: &[Keyframe<f32>],
                          fallback_static: Option<f32>|
         -> Animatable<[f32; 2]> {
            if kfs.is_empty() {
                let base = existing.evaluate(0);
                let mut v = base;
                if let Some(sv) = fallback_static {
                    v[axis] = clamp_val(sv);
                }
                // Preserve animation on the other axis if it was keyframed
                match existing {
                    Animatable::Static(_) => Animatable::Static(v),
                    Animatable::Keyframed { keyframes: old } => {
                        let other_axis = 1 - axis;
                        let first_other = old.first().map(|k| k.value[other_axis]).unwrap_or(base[other_axis]);
                        let other_animated = old.iter().any(|k| (k.value[other_axis] - first_other).abs() > 1e-4);
                        if !other_animated {
                            Animatable::Static(v)
                        } else {
                            let updated = old
                                .iter()
                                .map(|ok| {
                                    let mut val = ok.value;
                                    val[axis] = v[axis];
                                    Keyframe {
                                        tick: ok.tick,
                                        value: val,
                                        interpolation: ok.interpolation,
                                    }
                                })
                                .collect();
                            Animatable::Keyframed { keyframes: updated }
                        }
                    }
                }
            } else {
                let new_scalar = Animatable::Keyframed {
                    keyframes: kfs.to_vec(),
                };
                // Collect union of ticks so independent X & Y animations stay intact
                let mut ticks: Vec<Tick> = kfs.iter().map(|k| k.tick).collect();
                if let Animatable::Keyframed { keyframes: old } = existing {
                    for ok in old {
                        if !ticks.contains(&ok.tick) {
                            ticks.push(ok.tick);
                        }
                    }
                }
                ticks.sort();
                ticks.dedup();
                let merged: Vec<Keyframe<[f32; 2]>> = ticks
                    .into_iter()
                    .map(|t| {
                        let mut val = existing.evaluate(t);
                        val[axis] = new_scalar.evaluate(t);
                        // Prefer interpolation from the edited channel if exact tick matches
                        let interp = kfs
                            .iter()
                            .find(|k| k.tick == t)
                            .map(|k| k.interpolation)
                            .or_else(|| {
                                if let Animatable::Keyframed { keyframes: old } = existing {
                                    old.iter().find(|k| k.tick == t).map(|k| k.interpolation)
                                } else {
                                    None
                                }
                            })
                            .unwrap_or_default();
                        Keyframe {
                            tick: t,
                            value: val,
                            interpolation: interp,
                        }
                    })
                    .collect();
                Animatable::Keyframed { keyframes: merged }
            }
        };

        let op = match channel {
            "pos_x" | "pos_y" | "scale_x" | "scale_y" | "scale_xy" | "rotation_deg" | "opacity" => {
                let mut tr = clip.transform.clone();
                match channel {
                    "pos_x" => tr.position = merge_vec2(&tr.position, 0, &deduped, static_value),
                    "pos_y" => tr.position = merge_vec2(&tr.position, 1, &deduped, static_value),
                    "scale_x" => tr.scale = merge_vec2(&tr.scale, 0, &deduped, static_value),
                    "scale_y" => tr.scale = merge_vec2(&tr.scale, 1, &deduped, static_value),
                    "scale_xy" => {
                        let tmp = merge_vec2(&tr.scale, 0, &deduped, static_value);
                        tr.scale = merge_vec2(&tmp, 1, &deduped, static_value);
                    }
                    "rotation_deg" => {
                        tr.rotation_deg = if deduped.is_empty() {
                            Animatable::Static(clamp_val(static_value.unwrap_or_else(|| tr.rotation_deg.evaluate(0))))
                        } else {
                            Animatable::Keyframed { keyframes: deduped }
                        };
                    }
                    "opacity" => {
                        tr.opacity = if deduped.is_empty() {
                            Animatable::Static(clamp_val(static_value.unwrap_or_else(|| tr.opacity.evaluate(0))))
                        } else {
                            Animatable::Keyframed { keyframes: deduped }
                        };
                    }
                    _ => unreachable!(),
                }
                IrOp::SetClipTransform {
                    clip_id: clip_id.to_string(),
                    transform: tr,
                }
            }
            "gain_db" => {
                let mut aud = clip.audio.clone();
                aud.gain_db = if deduped.is_empty() {
                    Animatable::Static(clamp_val(static_value.unwrap_or_else(|| aud.gain_db.evaluate(0))))
                } else {
                    Animatable::Keyframed { keyframes: deduped }
                };
                IrOp::SetClipAudio {
                    clip_id: clip_id.to_string(),
                    audio: aud,
                }
            }
            other => {
                anyhow::bail!("unsupported keyframe channel '{other}'");
            }
        };

        self.project_apply_patch(
            IrTransaction {
                base_revision_id: doc.revision_id,
                reason: format!("clip.set_keyframes {clip_id}.{channel}"),
                ops: vec![op],
            },
            false,
        )
    }

    /// Update full clip audio editor parameters (Bus, Pan, Mute, Fades, J/L-Cut, DSP, optional static gain).
    #[allow(clippy::too_many_arguments)]
    pub fn clip_set_audio_editor(
        &self,
        clip_id: &str,
        bus: Option<aethercut_ir::AudioBusId>,
        muted: Option<bool>,
        pan: Option<f32>,
        static_gain_db: Option<f32>,
        fade_in_ms: Option<i64>,
        fade_out_ms: Option<i64>,
        j_cut_ms: Option<i64>,
        l_cut_ms: Option<i64>,
        dsp: Option<ClipAudioDsp>,
    ) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let clip = doc
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .find(|c| c.id == clip_id)
            .ok_or_else(|| anyhow::anyhow!("clip '{clip_id}' not found"))?;
        let mut aud = clip.audio.clone();
        if let Some(b) = bus {
            aud.bus = b;
        }
        if let Some(m) = muted {
            aud.muted = m;
        }
        if let Some(p) = pan {
            aud.pan = p.clamp(-1.0, 1.0);
        }
        if let Some(g) = static_gain_db {
            aud.gain_db = Animatable::Static(g.clamp(-60.0, 24.0));
        }
        if let Some(fi) = fade_in_ms {
            aud.fade_in_ticks = fi.clamp(0, 30_000) * TICKS_PER_MS;
        }
        if let Some(fo) = fade_out_ms {
            aud.fade_out_ticks = fo.clamp(0, 30_000) * TICKS_PER_MS;
        }
        if let Some(j) = j_cut_ms {
            // j_cut_ms >= 0 represents audio pre-roll (stored as negative audio_in_offset_ticks)
            let clamped = j.clamp(0, 10_000) * TICKS_PER_MS;
            let max_head = clip.source_in.min(clip.timeline_start);
            aud.audio_in_offset_ticks = -(clamped.min(max_head));
        }
        if let Some(l) = l_cut_ms {
            aud.audio_out_offset_ticks = l.clamp(0, 10_000) * TICKS_PER_MS;
        }
        if let Some(d) = dsp {
            aud.dsp = d;
        }
        self.project_apply_patch(
            IrTransaction {
                base_revision_id: doc.revision_id,
                reason: format!("clip.set_audio_editor {clip_id}"),
                ops: vec![IrOp::SetClipAudio {
                    clip_id: clip_id.to_string(),
                    audio: aud,
                }],
            },
            false,
        )
    }

    /// Decode a clip's active audio segment at 48 kHz stereo (with DSP applied) for analysis & editor waveform.
    fn decode_clip_audio_48k(
        &self,
        doc: &ProjectDocument,
        clip_id: &str,
        apply_dsp_and_gain: bool,
    ) -> anyhow::Result<(aethercut_ir::Clip, Vec<f32>)> {
        let clip = doc
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .find(|c| c.id == clip_id)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("clip '{clip_id}' not found"))?;
        let asset = doc
            .assets
            .get(&clip.asset_id)
            .ok_or_else(|| anyhow::anyhow!("asset '{}' not found", clip.asset_id))?;

        let cache_key = format!("{}:{}", asset.sha256, asset.path);
        let src = if let Some(cached) = self
            .audio_source_cache
            .lock()
            .unwrap()
            .get(&cache_key)
            .cloned()
        {
            cached
        } else {
            let buf = decode_audio_pcm_f32(&asset.path)?;
            let s = SourceAudio {
                sample_rate: buf.sample_rate,
                stereo_f32: buf.samples,
            };
            self.audio_source_cache
                .lock()
                .unwrap()
                .insert(cache_key, s.clone());
            s
        };

        let resampled = resample_stereo_f32(
            &src.stereo_f32,
            src.sample_rate,
            48_000,
            clip.audio.drift_ppm,
        )?;
        let total_frames = resampled.len() / 2;
        let start_frame = ticks_to_samples_floor(clip.source_in.max(0), 48_000)
            .unwrap_or(0)
            .max(0) as usize;
        let len_frames = ticks_to_samples_floor(clip.duration.max(0), 48_000)
            .unwrap_or(0)
            .max(0) as usize;
        let actual = len_frames.min(total_frames.saturating_sub(start_frame));
        let mut seg = if actual > 0 {
            resampled[start_frame * 2..(start_frame + actual) * 2].to_vec()
        } else {
            Vec::new()
        };

        if apply_dsp_and_gain && !seg.is_empty() {
            if !clip.audio.dsp.is_bypassed() {
                process_clip_dsp(&mut seg, &clip.audio.dsp);
            }
            for i in 0..(seg.len() / 2) {
                let local_tick = ((i as i128 * TICKS_PER_SEC as i128) / 48_000i128) as Tick;
                let g = aethercut_audio::db_to_linear(clip.audio.gain_db.evaluate(local_tick));
                seg[i * 2] *= g;
                seg[i * 2 + 1] *= g;
            }
        }
        Ok((clip, seg))
    }

    /// Analyze a clip's audio: stereo waveform bins, peak/RMS/LUFS/TruePeak metrics, and silence regions.
    pub fn clip_audio_analyze(
        &self,
        clip_id: &str,
        bins: usize,
        silence_threshold_db: f32,
        silence_min_ms: u32,
    ) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let (clip, seg) = self.decode_clip_audio_48k(&doc, clip_id, true)?;
        let n_frames = seg.len() / 2;
        let bins = bins.clamp(32, 600);
        let mut peaks_l = vec![0.0f32; bins];
        let mut peaks_r = vec![0.0f32; bins];
        let mut max_peak = 0.0f32;
        let mut sum_sq = 0.0f64;

        if n_frames > 0 {
            for i in 0..n_frames {
                let l = seg[i * 2].abs();
                let r = seg[i * 2 + 1].abs();
                max_peak = max_peak.max(l).max(r);
                let m = 0.5 * (seg[i * 2] as f64 + seg[i * 2 + 1] as f64);
                sum_sq += m * m;
                let b = ((i as u64 * bins as u64) / n_frames as u64).min((bins - 1) as u64) as usize;
                if l > peaks_l[b] {
                    peaks_l[b] = l;
                }
                if r > peaks_r[b] {
                    peaks_r[b] = r;
                }
            }
        }

        let rms_lin = if n_frames > 0 {
            (sum_sq / n_frames as f64).sqrt() as f32
        } else {
            0.0
        };
        let peak_dbfs = if max_peak > 1e-6 {
            20.0 * max_peak.log10()
        } else {
            -96.0
        };
        let rms_dbfs = if rms_lin > 1e-6 {
            20.0 * rms_lin.log10()
        } else {
            -96.0
        };
        let integrated_lufs = measure_ebu_r128_lufs(&seg) as f32;
        let true_peak_dbtp = measure_true_peak_dbtp(&seg) as f32;
        let silences = detect_silence_regions(&seg, silence_threshold_db, silence_min_ms);

        Ok(serde_json::json!({
            "clip_id": clip.id,
            "duration_ticks": clip.duration,
            "duration_sec": (clip.duration as f64) / (TICKS_PER_SEC as f64),
            "frames": n_frames,
            "peak_dbfs": peak_dbfs,
            "rms_dbfs": rms_dbfs,
            "integrated_lufs": integrated_lufs,
            "true_peak_dbtp": true_peak_dbtp,
            "peaks_l": peaks_l,
            "peaks_r": peaks_r,
            "silences": silences,
            "audio": clip.audio,
        }))
    }

    /// Normalize a single clip's gain (preserving existing gain keyframes by shifting them!)
    /// to either target Peak dBFS (`mode = "peak"`) or target EBU R128 LUFS (`mode = "lufs"`).
    pub fn clip_audio_normalize(
        &self,
        clip_id: &str,
        mode: &str,
        target_db: f32,
    ) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let (clip, seg) = self.decode_clip_audio_48k(&doc, clip_id, true)?;
        if seg.is_empty() {
            return Ok(serde_json::json!({
                "applied": false,
                "delta_db": 0.0,
                "message": "Clip enthält kein dekodierbares Audio."
            }));
        }

        let current_level = if mode == "lufs" {
            measure_ebu_r128_lufs(&seg) as f32
        } else {
            let max_p = seg.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
            if max_p > 1e-6 { 20.0 * max_p.log10() } else { -96.0 }
        };

        if current_level <= -65.0 {
            return Ok(serde_json::json!({
                "applied": false,
                "delta_db": 0.0,
                "message": "Audio-Pegel zu leise für Normalisierung (< -65 dB)."
            }));
        }

        let delta_db = (target_db - current_level).clamp(-24.0, 24.0);
        let mut aud = clip.audio.clone();
        aud.gain_db = match aud.gain_db {
            Animatable::Static(g) => Animatable::Static((g + delta_db).clamp(-60.0, 24.0)),
            Animatable::Keyframed { mut keyframes } => {
                for kf in &mut keyframes {
                    kf.value = (kf.value + delta_db).clamp(-60.0, 24.0);
                }
                Animatable::Keyframed { keyframes }
            }
        };

        self.project_apply_patch(
            IrTransaction {
                base_revision_id: doc.revision_id,
                reason: format!("clip.audio_normalize {clip_id} ({mode} -> {target_db:.1})"),
                ops: vec![IrOp::SetClipAudio {
                    clip_id: clip_id.to_string(),
                    audio: aud,
                }],
            },
            false,
        )?;

        Ok(serde_json::json!({
            "applied": true,
            "mode": mode,
            "before_db": current_level,
            "target_db": target_db,
            "delta_db": delta_db,
            "message": format!("Clip normalisiert ({mode}): {current_level:.1} → {target_db:.1} ({delta_db:+.1} dB)")
        }))
    }

    /// Automatically cut detected silence pauses inside a single clip using atomic RippleDelete ops
    /// (with safety padding around speech so word edges remain clean).
    pub fn clip_audio_remove_silences(
        &self,
        clip_id: &str,
        threshold_db: f32,
        min_duration_ms: u32,
        pad_ms: u32,
    ) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let track_id = doc
            .tracks
            .iter()
            .find(|t| t.clips.iter().any(|c| c.id == clip_id))
            .map(|t| t.id.clone())
            .ok_or_else(|| anyhow::anyhow!("clip '{clip_id}' not found"))?;
        let (clip, seg) = self.decode_clip_audio_48k(&doc, clip_id, true)?;
        let silences = detect_silence_regions(&seg, threshold_db, min_duration_ms);
        let pad_ticks = (pad_ms.min(250) as i64) * TICKS_PER_MS;

        let mut ranges: Vec<(Tick, Tick)> = Vec::new();
        for s in &silences {
            let cut_start = clip.timeline_start + s.start_ticks + pad_ticks;
            let cut_end = clip.timeline_start + s.end_ticks - pad_ticks;
            if cut_end - cut_start >= 80 * TICKS_PER_MS {
                ranges.push((cut_start, cut_end));
            }
        }
        if ranges.is_empty() {
            return Ok(serde_json::json!({
                "removed_count": 0,
                "removed_ms": 0,
                "message": "Keine ausreichend langen Stille-Pausen zum Entfernen gefunden."
            }));
        }

        // Apply ripple deletes from back to front so earlier timeline coordinates stay valid!
        // Include any unlocked companion track containing a linked clip with the same asset
        // overlapping this clip's window so split A/V clips stay in sync!
        ranges.sort_by_key(|r| std::cmp::Reverse(r.0));
        let mut ripple_tracks: Vec<String> = vec![track_id.clone()];
        for tr in &doc.tracks {
            if tr.id == track_id || tr.locked {
                continue;
            }
            let has_linked = tr.clips.iter().any(|c| {
                c.asset_id == clip.asset_id
                    && c.timeline_start < clip.timeline_end()
                    && c.timeline_end() > clip.timeline_start
            });
            if has_linked {
                ripple_tracks.push(tr.id.clone());
            }
        }
        let total_removed_ticks: Tick = ranges.iter().map(|(a, b)| b - a).sum();
        let mut ops: Vec<IrOp> = Vec::with_capacity(ranges.len() * ripple_tracks.len());
        for &(range_start, range_end) in &ranges {
            for tid in &ripple_tracks {
                ops.push(IrOp::RippleDelete {
                    track_id: tid.clone(),
                    range_start,
                    range_end,
                });
            }
        }

        let removed_count = ranges.len();
        self.project_apply_patch(
            IrTransaction {
                base_revision_id: doc.revision_id,
                reason: format!("clip.remove_silences {clip_id} ({removed_count} cuts)"),
                ops,
            },
            false,
        )?;

        let removed_ms = total_removed_ticks / TICKS_PER_MS;
        Ok(serde_json::json!({
            "removed_count": removed_count,
            "removed_ms": removed_ms,
            "message": format!("{removed_count} Stille-Pausen entfernt ({:.2}s gekürzt, Undo-fähig)", removed_ms as f64 / 1000.0)
        }))
    }

    /// Render the active timeline mix into stereo f32 and measure EBU R128 loudness & true peak.
    pub fn render_timeline_audio_f32(&self) -> anyhow::Result<(u64, AudioMixReport, Vec<f32>)> {
        self.render_timeline_audio_f32_opt(false)
    }

    /// Render the active timeline mix into stereo f32 with optional master-bus bypass
    /// (used for clean pre-master AI spectral analysis & loudness-matched A/B listening).
    pub fn render_timeline_audio_f32_opt(
        &self,
        bypass_master: bool,
    ) -> anyhow::Result<(u64, AudioMixReport, Vec<f32>)> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let mut sources: HashMap<String, SourceAudio> = HashMap::new();
        let mut needed_ids: Vec<String> = Vec::new();
        for track in &doc.tracks {
            if track.muted {
                continue;
            }
            for clip in &track.clips {
                if clip.audio.muted {
                    continue;
                }
                if !needed_ids.contains(&clip.asset_id) {
                    needed_ids.push(clip.asset_id.clone());
                }
            }
        }
        for aid in needed_ids {
            let Some(asset) = doc.assets.get(&aid) else {
                continue;
            };
            let may_have_audio = asset.audio_sample_rate.is_some()
                || matches!(
                    asset.kind,
                    aethercut_ir::AssetKind::Audio | aethercut_ir::AssetKind::Video
                );
            if !may_have_audio {
                continue;
            }
            let cache_key = format!("{}:{}", asset.sha256, asset.path);
            let cached = self
                .audio_source_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&cache_key)
                .cloned();
            if let Some(src) = cached {
                sources.insert(aid, src);
                continue;
            }
            if let Ok(buf) = decode_audio_pcm_f32(&asset.path) {
                let src = SourceAudio {
                    sample_rate: buf.sample_rate,
                    stereo_f32: buf.samples,
                };
                {
                    let mut cache = self.audio_source_cache.lock().unwrap_or_else(|e| e.into_inner());
                    if cache.len() > 32 {
                        cache.clear();
                    }
                    cache.insert(cache_key, src.clone());
                }
                sources.insert(aid, src);
            }
        }
        let (mixed, report) = render_timeline_audio_with_options(&doc, &sources, bypass_master)?;
        Ok((doc.revision_id, report, mixed))
    }

    fn detect_active_voice_music_buses(doc: &ProjectDocument) -> (bool, bool) {
        let mut has_voice = false;
        let mut has_music = false;
        for track in &doc.tracks {
            if track.muted {
                continue;
            }
            for clip in &track.clips {
                if clip.audio.muted {
                    continue;
                }
                let bus_muted = doc.audio_buses.get(&clip.audio.bus).is_some_and(|b| b.muted);
                if bus_muted {
                    continue;
                }
                match clip.audio.bus {
                    aethercut_ir::AudioBusId::Voice => has_voice = true,
                    aethercut_ir::AudioBusId::Music => has_music = true,
                    _ => {}
                }
            }
        }
        (has_voice, has_music)
    }

    fn extract_reference_clip_bands(&self, doc: &ProjectDocument, clip_id: &str) -> Option<Vec<f32>> {
        let clip = doc
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .find(|c| c.id == clip_id)?;
        let asset = doc.assets.get(&clip.asset_id)?;
        let buf = decode_audio_pcm_f32(&asset.path).ok()?;
        let pcm_48k = resample_stereo_f32(&buf.samples, buf.sample_rate, 48_000, 0.0).ok()?;
        let rep = analyze_master_audio(&pcm_48k);
        Some(rep.ref_bands_db)
    }

    /// Measure real EBU R128 Integrated Loudness (LUFS), True Peak (dBTP), LRA, RTA & Master DSP state.
    pub fn audio_measure_timeline_ebu_r128(&self) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let (_rev, report, mixed) = self.render_timeline_audio_f32()?;
        let analysis = analyze_master_audio(&mixed);
        let active_target = if doc.master_audio.enabled {
            doc.master_audio.target_lufs
        } else {
            doc.canvas.loudness_target_lufs
        };
        Ok(serde_json::json!({
            "revision_id": doc.revision_id,
            "target_lufs": active_target,
            "integrated_lufs": analysis.integrated_lufs,
            "true_peak_dbtp": analysis.true_peak_dbtp,
            "lra_lu": analysis.lra_lu,
            "short_term_max_lufs": analysis.short_term_max_lufs,
            "momentary_max_lufs": analysis.momentary_max_lufs,
            "crest_factor_db": analysis.crest_factor_db,
            "noise_floor_dbfs": analysis.noise_floor_dbfs,
            "snr_db": analysis.snr_db,
            "phase_correlation": analysis.phase_correlation,
            "hum_detected_hz": analysis.hum_detected_hz,
            "rta_bins_db": analysis.rta_bins_db,
            "peak_dbfs": report.peak_dbfs,
            "clipped_samples": report.clipped_samples,
            "total_frames": report.total_frames,
            "sample_rate": report.sample_rate,
            "audio_buses": doc.audio_buses,
            "master_audio": doc.master_audio,
        }))
    }

    /// Non-mutating AI spectral & dynamic analysis + suggested Pro Mastering plan.
    pub fn audio_master_analyze(
        &self,
        profile_str: Option<&str>,
        target_lufs: Option<f32>,
        reference_clip_id: Option<&str>,
    ) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let (_rev, report, raw_mix) = self.render_timeline_audio_f32_opt(true)?;
        let analysis = analyze_master_audio(&raw_mix);
        let (has_voice, has_music) = Self::detect_active_voice_music_buses(&doc);
        let profile = MasteringProfile::parse(profile_str.unwrap_or(&doc.master_audio.profile));
        let ref_bands = reference_clip_id.and_then(|cid| self.extract_reference_clip_bands(&doc, cid));
        let plan = plan_ai_mastering(
            &analysis,
            profile,
            target_lufs,
            has_voice,
            has_music,
            ref_bands.as_deref(),
        );
        Ok(serde_json::json!({
            "total_frames": report.total_frames,
            "has_voice_bus": has_voice,
            "has_music_bus": has_music,
            "analysis": analysis,
            "plan": plan,
            "current_master_audio": doc.master_audio,
        }))
    }

    /// 1-Click Pro AI Automatic Mastering: analyzes raw pre-master timeline audio (STFT spectrum,
    /// SNR, 50/60 Hz hum, sibilance, LRA, phase, voice/music masking), synthesizes a studio-grade
    /// `MasterBusDsp` chain (HPF, De-Hum, Wiener Denoiser, Vocal Rider, Match EQ, 3-Band LR4 Multiband,
    /// De-Esser, M/S Imager, Tape Warmth, Voice-Carve, 4x True-Peak Lookahead Limiter), and commits
    /// it in 1 atomic Undo-able OCC patch.
    pub fn audio_ai_auto_master(
        &self,
        profile_str: Option<&str>,
        target_lufs: Option<f32>,
        reference_clip_id: Option<&str>,
    ) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let (_rev, report, raw_mix) = self.render_timeline_audio_f32_opt(true)?;
        let pre_analysis = analyze_master_audio(&raw_mix);

        if pre_analysis.integrated_lufs <= -65.0 || report.total_frames == 0 {
            return Ok(serde_json::json!({
                "applied": false,
                "message": "Keine hörbare Audio-Spur auf der Timeline vorhanden.",
                "before_lufs": pre_analysis.integrated_lufs,
                "after_lufs": pre_analysis.integrated_lufs,
                "before_true_peak_dbtp": pre_analysis.true_peak_dbtp,
                "after_true_peak_dbtp": pre_analysis.true_peak_dbtp,
                "delta_db": 0.0,
                "diagnostics": [],
            }));
        }

        let (has_voice, has_music) = Self::detect_active_voice_music_buses(&doc);
        let profile = if let Some(p) = profile_str {
            MasteringProfile::parse(p)
        } else if let Some(t) = target_lufs {
            if t <= -21.0 {
                MasteringProfile::BroadcastEbu
            } else if t <= -17.0 {
                MasteringProfile::Cinema
            } else if t <= -15.0 {
                MasteringProfile::Podcast
            } else if t >= -13.5 {
                MasteringProfile::Reels
            } else {
                MasteringProfile::Youtube
            }
        } else {
            MasteringProfile::parse(&doc.master_audio.profile)
        };
        let ref_bands = reference_clip_id.and_then(|cid| self.extract_reference_clip_bands(&doc, cid));
        let plan = plan_ai_mastering(
            &pre_analysis,
            profile,
            target_lufs,
            has_voice,
            has_music,
            ref_bands.as_deref(),
        );

        self.project_apply_patch(
            IrTransaction {
                base_revision_id: doc.revision_id,
                reason: format!(
                    "fairlight.ai_pro_master profile={} target={:.1} LUFS",
                    plan.profile, plan.master_dsp.target_lufs
                ),
                ops: vec![IrOp::SetMasterAudioDsp {
                    master_audio: Box::new(plan.master_dsp.clone()),
                }],
            },
            false,
        )?;

        let (_rev2, _rep2, post_mix) = self.render_timeline_audio_f32_opt(false)?;
        let post_analysis = analyze_master_audio(&post_mix);
        let delta_db = ((post_analysis.integrated_lufs - pre_analysis.integrated_lufs) * 10.0).round() / 10.0;

        Ok(serde_json::json!({
            "applied": true,
            "profile": plan.profile,
            "profile_label": plan.profile_label,
            "target_lufs": plan.master_dsp.target_lufs,
            "delta_db": delta_db,
            "before_lufs": pre_analysis.integrated_lufs,
            "after_lufs": post_analysis.integrated_lufs,
            "before_true_peak_dbtp": pre_analysis.true_peak_dbtp,
            "after_true_peak_dbtp": post_analysis.true_peak_dbtp,
            "before_lra_lu": pre_analysis.lra_lu,
            "after_lra_lu": post_analysis.lra_lu,
            "master_audio": plan.master_dsp,
            "diagnostics": plan.diagnostics,
            "analysis_before": pre_analysis,
            "analysis_after": post_analysis,
            "message": format!(
                "KI Profi-Mastering ({}): {:.1} → {:.1} LUFS · True Peak {:.1} dBTP · LRA {:.1} LU.",
                plan.profile_label,
                pre_analysis.integrated_lufs,
                post_analysis.integrated_lufs,
                post_analysis.true_peak_dbtp,
                post_analysis.lra_lu,
            ),
        }))
    }

    /// Manually update or reset the non-destructive `MasterBusDsp` in 1 atomic Undo-able OCC patch.
    pub fn audio_set_master_dsp(&self, master_audio: MasterBusDsp) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        self.project_apply_patch(
            IrTransaction {
                base_revision_id: doc.revision_id,
                reason: format!(
                    "fairlight.set_master_dsp enabled={} profile={}",
                    master_audio.enabled, master_audio.profile
                ),
                ops: vec![IrOp::SetMasterAudioDsp {
                    master_audio: Box::new(master_audio),
                }],
            },
            false,
        )?;
        self.audio_measure_timeline_ebu_r128()
    }

    /// 1-Click Fairlight EBU R128 Auto-Mastering (backwards-compatible entry point upgraded to
    /// full non-destructive Pro AI Master Chain with 4x True-Peak Lookahead Limiter).
    pub fn audio_master_timeline_to_lufs(&self, target_lufs: f32) -> anyhow::Result<serde_json::Value> {
        self.audio_ai_auto_master(None, Some(target_lufs.clamp(-24.0, -10.0)), None)
    }

    pub fn project_apply_patch(
        &self,
        tx: IrTransaction,
        dry_run: bool,
    ) -> anyhow::Result<serde_json::Value> {
        let mut store = self.store.lock().unwrap_or_else(|e| e.into_inner());
        if dry_run {
            let draft = store.dry_run(&tx)?;
            return Ok(serde_json::json!({
                "dry_run": true,
                "would_advance_to_revision": draft.revision_id,
                "summary": draft.compact_summary()
            }));
        }
        let committed = store.apply_transaction(tx)?;
        if let Some(ref p) = *self.project_path.lock().unwrap_or_else(|e| e.into_inner()) {
            save_atomic(&committed, p)?;
        }
        Ok(committed.compact_summary())
    }

    pub fn project_undo(&self) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).undo()?;
        if let Some(ref p) = *self.project_path.lock().unwrap_or_else(|e| e.into_inner()) {
            save_atomic(&doc, p)?;
        }
        Ok(doc.compact_summary())
    }

    pub fn project_redo(&self) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).redo()?;
        if let Some(ref p) = *self.project_path.lock().unwrap_or_else(|e| e.into_inner()) {
            save_atomic(&doc, p)?;
        }
        Ok(doc.compact_summary())
    }

    pub fn project_create_branch(&self, name: &str) -> anyhow::Result<serde_json::Value> {
        let mut store = self.store.lock().unwrap_or_else(|e| e.into_inner());
        store.create_branch(name)?;
        Ok(serde_json::json!({
            "active_branch": store.active_branch(),
            "branches": store.list_branches()
        }))
    }

    pub fn project_checkout_branch(&self, name: &str) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).checkout_branch(name)?;
        Ok(doc.compact_summary())
    }

    /// Probe, build mandatory VFR-PTS SQLite index, and register asset in the active IR project.
    pub fn media_import(
        &self,
        path: &Path,
        asset_id: &str,
        color_branch: ColorBranch,
    ) -> anyhow::Result<serde_json::Value> {
        let probed = {
            let mut idx = self.index_store.lock().unwrap_or_else(|e| e.into_inner());
            probe_and_index(path, asset_id, color_branch, &mut idx)?
        };
        if let Some(v_idx) = probed.video_stream_idx {
            self.video_streams
                .lock()
                .unwrap()
                .insert(probed.asset.sha256.clone(), v_idx);
        }
        let rev = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow().revision_id;
        let summary = self.project_apply_patch(
            IrTransaction {
                base_revision_id: rev,
                reason: format!("media.import {asset_id}"),
                ops: vec![IrOp::UpsertAsset {
                    asset: probed.asset.clone(),
                }],
            },
            false,
        )?;
        Ok(serde_json::json!({
            "probed": probed,
            "project_revision": summary["revision_id"]
        }))
    }

    /// Evaluate all active tracks at `tick`, executing live 8-Pass GPU Chroma Keying
    /// for any clip with an enabled `EffectOp::GpuChromaKey` node before linear compositing.
    fn render_doc_frame_live(&self, doc: &ProjectDocument, tick: Tick) -> anyhow::Result<Vec<u8>> {
        let mut pool = self.decoder_pool.lock().unwrap_or_else(|e| e.into_inner());
        let idx = self.index_store.lock().unwrap_or_else(|e| e.into_inner());
        let vs = self.video_streams.lock().unwrap_or_else(|e| e.into_inner());
        let keyer = &self.keyer;
        let gpu_ctx = &self.compositor.ctx;
        let mut dummy_bg: Vec<u8> = Vec::new();
        let rgba = render_timeline_frame_with_fx(
            doc,
            tick,
            &self.compositor,
            &mut pool,
            &idx,
            &vs,
            &mut |clip, frame| {
                if let Some(node) = clip
                    .fx_graph
                    .nodes
                    .iter()
                    .find(|n| n.enabled && matches!(n.op, aethercut_ir::EffectOp::GpuChromaKey))
                {
                    let params: ChromaKeyParams =
                        serde_json::from_value(node.params.clone()).unwrap_or_default();
                    let needed = (frame.width * frame.height * 4) as usize;
                    if dummy_bg.len() != needed {
                        dummy_bg.resize(needed, 0);
                    }
                    if let Ok(keyed) = keyer.run(
                        gpu_ctx,
                        frame.width,
                        frame.height,
                        &frame.rgba,
                        &dummy_bg,
                        &params,
                        DiagViewMode::KeyedRgba,
                    ) {
                        frame.rgba = keyed.rgba8;
                    }
                }
            },
        )?;
        Ok(rgba)
    }

    /// Render a single frame at `tick` on the GPU and write lossless QOI (< 25 ms) or PNG.
    pub fn inspect_render_frame(
        &self,
        tick: Tick,
        format: &str,
        out_path: &Path,
    ) -> anyhow::Result<FrameInspectResult> {
        let t0 = Instant::now();
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let rgba = self.render_doc_frame_live(&doc, tick)?;

        let bytes = match format {
            "qoi" => encode_qoi(doc.canvas.width, doc.canvas.height, &rgba)?,
            _ => encode_png(doc.canvas.width, doc.canvas.height, &rgba)?,
        };
        if let Some(parent) = out_path.parent()
            && !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        std::fs::write(out_path, &bytes)?;

        Ok(FrameInspectResult {
            tick,
            timecode: format_timecode(tick, doc.canvas.fps),
            width: doc.canvas.width,
            height: doc.canvas.height,
            format: format.to_string(),
            output_path: out_path.to_string_lossy().into_owned(),
            byte_size: bytes.len(),
            render_ms: t0.elapsed().as_secs_f64() * 1000.0,
        })
    }

    /// Render an MxN contact sheet (default 4x3 = 12 tiles) with burned-in timecodes.
    pub fn inspect_render_contact_sheet(
        &self,
        start_tick: Tick,
        end_tick: Tick,
        cols: u32,
        rows: u32,
        out_path: &Path,
    ) -> anyhow::Result<FrameInspectResult> {
        let t0 = Instant::now();
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let count = (cols.max(1) * rows.max(1)) as usize;
        let span = (end_tick - start_tick).max(0);

        let mut tiles = Vec::with_capacity(count);
        for i in 0..count {
            let tick = if count <= 1 {
                start_tick
            } else {
                start_tick + ((span as i128 * i as i128) / (count as i128 - 1)) as Tick
            };
            let rgba = self.render_doc_frame_live(&doc, tick)?;
            let tc = format_timecode(tick, doc.canvas.fps);
            tiles.push((tc, doc.canvas.width, doc.canvas.height, rgba));
        }

        let (cw, ch, sheet_rgba) = build_contact_sheet(&tiles, cols, rows, 320, 180);
        let png_bytes = encode_png(cw, ch, &sheet_rgba)?;
        if let Some(parent) = out_path.parent()
            && !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        std::fs::write(out_path, &png_bytes)?;

        Ok(FrameInspectResult {
            tick: start_tick,
            timecode: format_timecode(start_tick, doc.canvas.fps),
            width: cw,
            height: ch,
            format: "png".into(),
            output_path: out_path.to_string_lossy().into_owned(),
            byte_size: png_bytes.len(),
            render_ms: t0.elapsed().as_secs_f64() * 1000.0,
        })
    }

    /// Synchronously export the active timeline CoW snapshot into a Rec.709 MP4 with mixed 48 kHz audio.
    pub fn export_video_sync(&self, out_path: &Path) -> anyhow::Result<ExportJobInfo> {
        let t0 = Instant::now();
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let job_id = Uuid::new_v4().to_string();

        let total_ticks = doc.total_duration_ticks();
        let tpf = doc.canvas.fps.ticks_per_frame()?;
        let total_frames = ((total_ticks + tpf - 1) / tpf).max(1) as u64;

        // Decode audio sources for all referenced assets that have audio
        let mut audio_sources: HashMap<String, SourceAudio> = HashMap::new();
        for (aid, asset) in &doc.assets {
            if asset.audio_sample_rate.is_some()
                && let Ok(buf) = decode_audio_pcm_f32(&asset.path) {
                    audio_sources.insert(
                        aid.clone(),
                        SourceAudio {
                            sample_rate: buf.sample_rate,
                            stereo_f32: buf.samples,
                        },
                    );
                }
        }
        let (mixed_audio, audio_report) = render_timeline_audio(&doc, &audio_sources)?;

        let cfg = ExportConfig {
            width: doc.canvas.width,
            height: doc.canvas.height,
            fps: doc.canvas.fps,
            video_bitrate: 8_000_000,
            audio_sample_rate: doc.canvas.audio_sample_rate,
            audio_bitrate: 192_000,
        };
        let mut exporter = Mp4Exporter::create(out_path, &cfg)?;

        for f in 0..total_frames {
            let tick = doc.canvas.fps.frame_to_ticks(f as i64)?;
            let rgba = self.render_doc_frame_live(&doc, tick)?;
            exporter.write_video_rgba8(&rgba)?;
        }

        if !mixed_audio.is_empty() {
            exporter.write_audio_stereo_f32(&mixed_audio)?;
        }
        let selected_encoders = exporter.finish()?;

        let info = ExportJobInfo {
            job_id: job_id.clone(),
            state: JobState::Completed,
            progress_frames: total_frames,
            total_frames,
            output_path: out_path.to_string_lossy().into_owned(),
            encoders: Some(selected_encoders),
            audio_report: Some(audio_report),
            elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
            error: None,
        };
        self.jobs.lock().unwrap_or_else(|e| e.into_inner()).insert(job_id, info.clone());
        Ok(info)
    }

    /// Asynchronously export the active timeline CoW snapshot into a Rec.709 MP4 with live
    /// per-frame progress updates and cancellation support (used by Studio Deliver Page).
    pub fn export_video_async(
        self: &Arc<Self>,
        out_path: PathBuf,
        video_bitrate: u64,
        audio_bitrate: u64,
    ) -> anyhow::Result<ExportJobInfo> {
        self.export_video_async_with_options(
            out_path,
            video_bitrate,
            audio_bitrate,
            ExportPresetOptions::default(),
        )
    }

    /// Asynchronously export with custom preset resolution/FPS/aspect-reframing (`cover`/`fit`/`stretch`).
    pub fn export_video_async_with_options(
        self: &Arc<Self>,
        out_path: PathBuf,
        video_bitrate: u64,
        audio_bitrate: u64,
        opts: ExportPresetOptions,
    ) -> anyhow::Result<ExportJobInfo> {
        if let Some(parent) = out_path.parent()
            && !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        let base_doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let target_w = opts.target_width.unwrap_or(base_doc.canvas.width);
        let target_h = opts.target_height.unwrap_or(base_doc.canvas.height);
        let target_fps = opts.target_fps.unwrap_or(base_doc.canvas.fps);
        if target_fps.num == 0 || target_fps.den == 0 {
            anyhow::bail!("Ungültige Export-Framerate.");
        }
        let fps_f = target_fps.as_f64();
        if !fps_f.is_finite() || !(1.0..=240.0).contains(&fps_f) {
            anyhow::bail!(
                "Export-Framerate muss zwischen 1 und 240 fps liegen (erhalten: {fps_f:.2})."
            );
        }
        let doc = if target_w != base_doc.canvas.width
            || target_h != base_doc.canvas.height
            || target_fps.num != base_doc.canvas.fps.num
            || target_fps.den != base_doc.canvas.fps.den
        {
            Arc::new(reframe_doc_for_export(
                &base_doc,
                target_w,
                target_h,
                target_fps,
                &opts.reframe_mode,
            )?)
        } else {
            base_doc
        };
        let total_ticks = doc.total_duration_ticks();
        let tpf = doc.canvas.fps.ticks_per_frame()?;
        let total_frames = (((total_ticks as i128) + (tpf as i128) - 1) / (tpf as i128)).max(1) as u64;
        let job_id = Uuid::new_v4().to_string();

        let initial = ExportJobInfo {
            job_id: job_id.clone(),
            state: JobState::Working,
            progress_frames: 0,
            total_frames,
            output_path: out_path.to_string_lossy().into_owned(),
            encoders: None,
            audio_report: None,
            elapsed_ms: 0.0,
            error: None,
        };
        let cancel_flag = Arc::new(AtomicBool::new(false));
        {
            let mut jobs_guard = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
            let mut flags_guard = self.cancel_flags.lock().unwrap_or_else(|e| e.into_inner());
            // Keep export job history bounded (evict completed/failed/cancelled entries beyond 32)
            if jobs_guard.len() >= 32 {
                let stale_ids: Vec<String> = jobs_guard
                    .iter()
                    .filter(|(_, info)| !matches!(info.state, JobState::Working))
                    .map(|(k, _)| k.clone())
                    .take(jobs_guard.len().saturating_sub(24))
                    .collect();
                for sid in stale_ids {
                    jobs_guard.remove(&sid);
                    flags_guard.remove(&sid);
                }
            }
            jobs_guard.insert(job_id.clone(), initial.clone());
            flags_guard.insert(job_id.clone(), cancel_flag.clone());
        }

        let eng = Arc::clone(self);
        let jid = job_id.clone();
        std::thread::spawn(move || {
            let t0 = Instant::now();
            let run = || -> anyhow::Result<(SelectedEncoders, AudioMixReport)> {
                let mut audio_sources: HashMap<String, SourceAudio> = HashMap::new();
                for (aid, asset) in &doc.assets {
                    if (asset.audio_sample_rate.is_some()
                        || matches!(
                            asset.kind,
                            aethercut_ir::AssetKind::Audio | aethercut_ir::AssetKind::Video
                        ))
                        && let Ok(buf) = decode_audio_pcm_f32(&asset.path)
                    {
                        audio_sources.insert(
                            aid.clone(),
                            SourceAudio {
                                sample_rate: buf.sample_rate,
                                stereo_f32: buf.samples,
                            },
                        );
                    }
                }
                let (mixed_audio, audio_report) = render_timeline_audio(&doc, &audio_sources)?;
                let cfg = ExportConfig {
                    width: doc.canvas.width,
                    height: doc.canvas.height,
                    fps: doc.canvas.fps,
                    video_bitrate: video_bitrate.clamp(1_000_000, 60_000_000) as usize,
                    audio_sample_rate: doc.canvas.audio_sample_rate,
                    audio_bitrate: audio_bitrate.clamp(96_000, 512_000) as usize,
                };
                let mut exporter = Mp4Exporter::create(&out_path, &cfg)?;

                for f in 0..total_frames {
                    if cancel_flag.load(Ordering::SeqCst) {
                        anyhow::bail!("__CANCELLED__");
                    }
                    let tick = doc.canvas.fps.frame_to_ticks(f as i64)?;
                    let rgba = eng.render_doc_frame_live(&doc, tick)?;
                    exporter.write_video_rgba8(&rgba)?;
                    if let Some(info) = eng.jobs.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&jid) {
                        info.progress_frames = f + 1;
                        info.elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
                    }
                }
                if cancel_flag.load(Ordering::SeqCst) {
                    anyhow::bail!("__CANCELLED__");
                }
                if !mixed_audio.is_empty() {
                    exporter.write_audio_stereo_f32(&mixed_audio)?;
                }
                let encoders = exporter.finish()?;
                Ok((encoders, audio_report))
            };

            let outcome = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)) {
                Ok(res) => res,
                Err(payload) => {
                    let panic_msg = payload
                        .downcast_ref::<&str>()
                        .map(|s| (*s).to_string())
                        .or_else(|| payload.downcast_ref::<String>().cloned())
                        .unwrap_or_else(|| "unknown panic".into());
                    Err(anyhow::anyhow!("Export worker panicked: {panic_msg}"))
                }
            };

            match outcome {
                Ok((encoders, audio_report)) => {
                    if let Some(info) = eng.jobs.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&jid) {
                        info.state = JobState::Completed;
                        info.progress_frames = total_frames;
                        info.encoders = Some(encoders);
                        info.audio_report = Some(audio_report);
                        info.elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
                    }
                }
                Err(e) => {
                    let msg = e.to_string();
                    let cancelled = msg == "__CANCELLED__" || cancel_flag.load(Ordering::SeqCst);
                    if let Some(info) = eng.jobs.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&jid) {
                        info.state = if cancelled {
                            JobState::Cancelled
                        } else {
                            JobState::Failed
                        };
                        info.elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
                        info.error = if cancelled { None } else { Some(msg) };
                    }
                    if cancelled {
                        let _ = std::fs::remove_file(&out_path);
                    }
                }
            }
        });

        Ok(initial)
    }

    pub fn job_status(&self, job_id: &str) -> Option<ExportJobInfo> {
        self.jobs.lock().unwrap_or_else(|e| e.into_inner()).get(job_id).cloned()
    }

    pub fn job_cancel(&self, job_id: &str) -> bool {
        if let Some(flag) = self.cancel_flags.lock().unwrap_or_else(|e| e.into_inner()).get(job_id) {
            flag.store(true, Ordering::SeqCst);
            return true;
        }
        false
    }

    pub fn list_branches(&self) -> (String, Vec<(String, u64)>) {
        let store = self.store.lock().unwrap_or_else(|e| e.into_inner());
        (store.active_branch().to_string(), store.list_branches())
    }

    /// Render a single frame on GPU directly into lossless QOI bytes (for Web-Inspector WS/HTTP).
    pub fn render_frame_qoi_bytes(&self, tick: Tick) -> anyhow::Result<(u32, u32, Vec<u8>)> {
        self.render_preview_qoi_bytes(tick, None)
    }

    /// Render a single preview frame on GPU, optionally downscaling to `max_width` (e.g. 960px
    /// during active scrubbing/playback for 4x faster QOI encode & WebSocket transfer).
    pub fn render_preview_qoi_bytes(
        &self,
        tick: Tick,
        max_width: Option<u32>,
    ) -> anyhow::Result<(u32, u32, Vec<u8>)> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let rgba = self.render_doc_frame_live(&doc, tick)?;
        let src_w = doc.canvas.width;
        let src_h = doc.canvas.height;
        if let Some(mw) = max_width
            && mw > 0 && mw < src_w {
                let dst_w = mw.max(2) & !1;
                let dst_h = (((src_h as u64 * dst_w as u64) / src_w.max(1) as u64) as u32)
                    .max(2)
                    & !1;
                let scaled = downscale_rgba_box(&rgba, src_w, src_h, dst_w, dst_h, false);
                let qoi = encode_qoi(dst_w, dst_h, &scaled)?;
                return Ok((dst_w, dst_h, qoi));
            }
        let qoi = encode_qoi(src_w, src_h, &rgba)?;
        Ok((src_w, src_h, qoi))
    }

    /// Render a crisp downscaled PNG thumbnail for any video or image asset at `source_tick`.
    /// Transparent pixels (overlays, lower thirds, callouts) are composited over a subtle dark
    /// studio checkerboard so bright graphics remain unmistakably legible on the timeline.
    pub fn render_asset_thumbnail_png(
        &self,
        asset_id: &str,
        source_tick: Tick,
        target_w: u32,
        target_h: u32,
    ) -> anyhow::Result<Vec<u8>> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let asset = doc
            .assets
            .get(asset_id)
            .ok_or_else(|| anyhow::anyhow!("unknown asset_id: {asset_id}"))?;
        if matches!(asset.kind, aethercut_ir::AssetKind::Audio) {
            anyhow::bail!("asset '{asset_id}' is audio-only");
        }
        let clamped_tick = source_tick.clamp(0, asset.duration_ticks.saturating_sub(1).max(0));
        let frame = {
            let mut pool = self.decoder_pool.lock().unwrap_or_else(|e| e.into_inner());
            let idx = self.index_store.lock().unwrap_or_else(|e| e.into_inner());
            let vs = self.video_streams.lock().unwrap_or_else(|e| e.into_inner());
            let v_idx = vs.get(&asset.sha256).copied().unwrap_or(0);
            pool.decode_video_at(&asset.path, &asset.sha256, v_idx, clamped_tick, &idx)?
        };
        let out_w = target_w.clamp(32, 480);
        let out_h = target_h.clamp(18, 270);
        let thumb_rgba = downscale_rgba_box(&frame.rgba, frame.width, frame.height, out_w, out_h, true);
        Ok(encode_png(out_w, out_h, &thumb_rgba)?)
    }

    /// Compute normalized waveform peaks (`0.0..=1.0`) for an audio (or video-with-audio) asset.
    pub fn render_asset_waveform_peaks(
        &self,
        asset_id: &str,
        bins: usize,
    ) -> anyhow::Result<Vec<f32>> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let asset = doc
            .assets
            .get(asset_id)
            .ok_or_else(|| anyhow::anyhow!("unknown asset_id: {asset_id}"))?;
        let audio = decode_audio_pcm_f32(&asset.path)?;
        let bins = bins.clamp(16, 512);
        let ch = audio.channels.max(1) as usize;
        let total_frames = audio.samples.len() / ch;
        if total_frames == 0 {
            return Ok(vec![0.0; bins]);
        }
        let mut peaks = vec![0.0f32; bins];
        let mut max_peak = 0.0001f32;
        for (b, peak_slot) in peaks.iter_mut().enumerate() {
            let f0 = (b * total_frames) / bins;
            let f1 = (((b + 1) * total_frames) / bins).max(f0 + 1).min(total_frames);
            let step = ((f1 - f0) / 256).max(1);
            let mut p = 0.0f32;
            let mut f = f0;
            while f < f1 {
                let base = f * ch;
                for c in 0..ch {
                    p = p.max(audio.samples[base + c].abs());
                }
                f += step;
            }
            *peak_slot = p;
            if p > max_peak {
                max_peak = p;
            }
        }
        for p in &mut peaks {
            *p = (*p / max_peak).clamp(0.0, 1.0);
        }
        Ok(peaks)
    }

    /// Move a clip to a new timeline position (and optionally a different compatible track).
    pub fn timeline_move_clip(
        &self,
        clip_id: &str,
        new_timeline_start: Tick,
        target_track_id: Option<String>,
    ) -> anyhow::Result<serde_json::Value> {
        let rev = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow().revision_id;
        self.project_apply_patch(
            IrTransaction {
                base_revision_id: rev,
                reason: format!("timeline.move_clip {clip_id}"),
                ops: vec![IrOp::MoveClip {
                    clip_id: clip_id.to_string(),
                    target_track_id,
                    new_timeline_start: new_timeline_start.max(0),
                }],
            },
            false,
        )
    }

    /// Trim a clip's start, duration, and/or source_in in 1 atomic OCC transaction.
    pub fn timeline_trim_clip(
        &self,
        clip_id: &str,
        new_timeline_start: Option<Tick>,
        new_duration: Option<Tick>,
        new_source_in: Option<Tick>,
    ) -> anyhow::Result<serde_json::Value> {
        let rev = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow().revision_id;
        self.project_apply_patch(
            IrTransaction {
                base_revision_id: rev,
                reason: format!("timeline.trim_clip {clip_id}"),
                ops: vec![IrOp::TrimClip {
                    clip_id: clip_id.to_string(),
                    new_timeline_start,
                    new_duration,
                    new_source_in,
                }],
            },
            false,
        )
    }

    /// Split a clip at `split_at_tick` into two clips.
    pub fn timeline_split_clip(
        &self,
        clip_id: &str,
        split_at_tick: Tick,
    ) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let mut suffix = 2u32;
        let mut right_id = format!("{clip_id}_p{suffix}");
        while doc
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .any(|c| c.id == right_id)
        {
            suffix += 1;
            right_id = format!("{clip_id}_p{suffix}");
        }
        self.project_apply_patch(
            IrTransaction {
                base_revision_id: doc.revision_id,
                reason: format!("timeline.split_clip {clip_id}"),
                ops: vec![IrOp::SplitClip {
                    clip_id: clip_id.to_string(),
                    split_at_tick,
                    right_clip_id: right_id,
                }],
            },
            false,
        )
    }

    /// Delete a clip from the timeline in 1 atomic OCC transaction.
    pub fn timeline_delete_clip(&self, clip_id: &str) -> anyhow::Result<serde_json::Value> {
        let rev = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow().revision_id;
        self.project_apply_patch(
            IrTransaction {
                base_revision_id: rev,
                reason: format!("timeline.delete_clip {clip_id}"),
                ops: vec![IrOp::RemoveClip {
                    clip_id: clip_id.to_string(),
                }],
            },
            false,
        )
    }

    /// Place an existing media pool asset onto a track at `timeline_start`.
    pub fn timeline_place_asset(
        &self,
        track_id: &str,
        asset_id: &str,
        timeline_start: Tick,
        duration: Option<Tick>,
    ) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let asset = doc
            .assets
            .get(asset_id)
            .ok_or_else(|| anyhow::anyhow!("unknown asset_id: {asset_id}"))?;
        let dur = duration
            .unwrap_or({
                if asset.duration_ticks > 0 {
                    asset.duration_ticks
                } else {
                    5 * aethercut_ir::TICKS_PER_SEC
                }
            })
            .max(aethercut_ir::TICKS_PER_MS * 100);
        let mut idx = 1u32;
        let mut clip_id = format!("c_{asset_id}_{idx}");
        while doc
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .any(|c| c.id == clip_id)
        {
            idx += 1;
            clip_id = format!("c_{asset_id}_{idx}");
        }
        let clip = aethercut_ir::Clip {
            id: clip_id,
            asset_id: asset_id.to_string(),
            timeline_start: timeline_start.max(0),
            duration: dur,
            source_in: 0,
            speed: Default::default(),
            transform: Default::default(),
            blend_mode: Default::default(),
            fx_graph: Default::default(),
            audio: Default::default(),
            transition_in: None,
            transition_out: None,
            trigger_anchor: None,
        };
        self.project_apply_patch(
            IrTransaction {
                base_revision_id: doc.revision_id,
                reason: format!("timeline.place_asset {asset_id} on {track_id}"),
                ops: vec![IrOp::PlaceClip {
                    track_id: track_id.to_string(),
                    clip: Box::new(clip),
                }],
            },
            false,
        )
    }

    /// Mute or unmute a track in 1 atomic OCC transaction.
    pub fn track_set_muted(&self, track_id: &str, muted: bool) -> anyhow::Result<serde_json::Value> {
        let rev = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow().revision_id;
        self.project_apply_patch(
            IrTransaction {
                base_revision_id: rev,
                reason: format!("track.set_muted {track_id}={muted}"),
                ops: vec![IrOp::SetTrackMuted {
                    track_id: track_id.to_string(),
                    muted,
                }],
            },
            false,
        )
    }

    /// Add a new video or audio track to the active timeline in 1 atomic OCC transaction.
    pub fn track_add(
        &self,
        kind: aethercut_ir::TrackKind,
        name: Option<String>,
    ) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let is_audio = matches!(kind, aethercut_ir::TrackKind::Audio);
        let group_count = doc
            .tracks
            .iter()
            .filter(|t| matches!(t.kind, aethercut_ir::TrackKind::Audio) == is_audio)
            .count();
        let prefix = if is_audio { "a" } else { "v" };
        let mut idx = group_count + 1;
        let mut track_id = format!("{prefix}{idx}");
        while doc.tracks.iter().any(|t| t.id == track_id) {
            idx += 1;
            track_id = format!("{prefix}{idx}");
        }
        let final_name = name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                if is_audio {
                    format!("Audio {idx}")
                } else {
                    format!("Video {idx}")
                }
            });
        let summary = self.project_apply_patch(
            IrTransaction {
                base_revision_id: doc.revision_id,
                reason: format!("track.add {track_id} ({final_name})"),
                ops: vec![IrOp::AddTrack {
                    id: track_id.clone(),
                    name: final_name.clone(),
                    kind,
                }],
            },
            false,
        )?;
        Ok(serde_json::json!({
            "track_id": track_id,
            "name": final_name,
            "kind": kind,
            "summary": summary
        }))
    }

    /// Remove a track (and its clips) from the active timeline in 1 atomic OCC transaction.
    pub fn track_remove(&self, track_id: &str) -> anyhow::Result<serde_json::Value> {
        let rev = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow().revision_id;
        self.project_apply_patch(
            IrTransaction {
                base_revision_id: rev,
                reason: format!("track.remove {track_id}"),
                ops: vec![IrOp::RemoveTrack {
                    track_id: track_id.to_string(),
                }],
            },
            false,
        )
    }

    /// Probe & import a local media file with an automatically generated unique `asset_id`.
    pub fn media_import_auto(
        &self,
        path: &Path,
        color_branch: Option<ColorBranch>,
    ) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let raw_stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("media");
        let clean: String = raw_stem
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '_'
                }
            })
            .collect::<String>()
            .trim_matches('_')
            .to_string();
        let base = if clean.is_empty() {
            "a_media".to_string()
        } else {
            format!("a_{}", &clean[..clean.len().min(28)])
        };
        let mut asset_id = base.clone();
        let mut n = 2u32;
        while doc.assets.contains_key(&asset_id) {
            asset_id = format!("{base}_{n}");
            n += 1;
        }
        let branch = color_branch.unwrap_or_else(|| {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp") {
                ColorBranch::Graphics
            } else {
                ColorBranch::Camera
            }
        });
        let imported = self.media_import(path, &asset_id, branch)?;
        Ok(serde_json::json!({
            "asset_id": asset_id,
            "probed": imported["probed"],
            "project_revision": imported["project_revision"]
        }))
    }

    /// Mix all active (unmuted) audio clips on the timeline to 48 kHz stereo 16-bit PCM WAV
    /// for live WebAudio playback in the Studio Web-Inspector.
    pub fn render_timeline_audio_wav(&self) -> anyhow::Result<(u64, AudioMixReport, Vec<u8>)> {
        self.render_timeline_audio_wav_ab(false)
    }

    /// Mix timeline audio to WAV with optional loudness-matched A/B master bypass (`bypass_master = true`).
    pub fn render_timeline_audio_wav_ab(
        &self,
        bypass_master: bool,
    ) -> anyhow::Result<(u64, AudioMixReport, Vec<u8>)> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let (rev, mut report, mut mixed) = self.render_timeline_audio_f32_opt(bypass_master)?;

        // For objective A/B listening, match unmastered B loudness to mastered A target LUFS
        // (strictly headroom-safe, without altering tonal balance or dynamics!).
        if bypass_master && doc.master_audio.enabled && !mixed.is_empty() {
            let raw_lufs = measure_ebu_r128_lufs(&mixed);
            let raw_tp = measure_true_peak_dbtp(&mixed);
            if raw_lufs > -65.0 {
                let desired = (doc.master_audio.target_lufs as f64) - raw_lufs;
                let max_safe = (-0.3 - raw_tp).max(-24.0);
                let gain_db = desired.min(max_safe).clamp(-18.0, 18.0);
                let g = 10.0f64.powf(gain_db / 20.0) as f32;
                let mut peak = 0.0f32;
                for s in &mut mixed {
                    *s = (*s * g).clamp(-1.0, 1.0);
                    peak = peak.max(s.abs());
                }
                report.peak_linear = peak;
                report.peak_dbfs = if peak > 1e-9 { 20.0 * peak.log10() } else { -120.0 };
            }
        }

        let wav = encode_wav_pcm16_stereo(&mixed, report.sample_rate);
        Ok((rev, report, wav))
    }

    /// Atomically toggle solo on a track within its Video or Audio group (single Undo step).
    pub fn track_toggle_solo(&self, track_id: &str) -> anyhow::Result<serde_json::Value> {
        let doc = self
            .store
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .snapshot_cow();
        let target = doc
            .tracks
            .iter()
            .find(|t| t.id == track_id)
            .ok_or_else(|| anyhow::anyhow!("unknown track_id: {track_id}"))?;
        let is_audio = matches!(target.kind, aethercut_ir::TrackKind::Audio);
        let group: Vec<&aethercut_ir::Track> = doc
            .tracks
            .iter()
            .filter(|t| matches!(t.kind, aethercut_ir::TrackKind::Audio) == is_audio)
            .collect();
        let already_soloed = group.len() > 1
            && !target.muted
            && group.iter().all(|t| t.id == track_id || t.muted);

        let mut ops = Vec::new();
        for t in group {
            let want_muted = if already_soloed { false } else { t.id != track_id };
            if t.muted != want_muted {
                ops.push(IrOp::SetTrackMuted {
                    track_id: t.id.clone(),
                    muted: want_muted,
                });
            }
        }
        if ops.is_empty() {
            return Ok(doc.compact_summary());
        }
        self.project_apply_patch(
            IrTransaction {
                base_revision_id: doc.revision_id,
                reason: if already_soloed {
                    format!("track.unsolo {track_id}")
                } else {
                    format!("track.solo {track_id}")
                },
                ops,
            },
            false,
        )
    }

    /// Update a clip's static 2D transform parameters (Position, Scale, Rotation, Opacity).
    #[allow(clippy::too_many_arguments)]
    pub fn clip_set_transform_simple(
        &self,
        clip_id: &str,
        pos_x: f32,
        pos_y: f32,
        scale_x: f32,
        scale_y: f32,
        rotation_deg: f32,
        opacity: f32,
    ) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let existing = doc
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .find(|c| c.id == clip_id)
            .ok_or_else(|| anyhow::anyhow!("unknown clip_id: {clip_id}"))?;
        let mut transform = existing.transform.clone();
        transform.position = aethercut_ir::Animatable::Static([pos_x, pos_y]);
        transform.scale = aethercut_ir::Animatable::Static([scale_x.clamp(0.05, 8.0), scale_y.clamp(0.05, 8.0)]);
        transform.rotation_deg = aethercut_ir::Animatable::Static(rotation_deg);
        transform.opacity = aethercut_ir::Animatable::Static(opacity.clamp(0.0, 1.0));
        self.project_apply_patch(
            IrTransaction {
                base_revision_id: doc.revision_id,
                reason: format!("clip.set_transform {clip_id}"),
                ops: vec![IrOp::SetClipTransform {
                    clip_id: clip_id.to_string(),
                    transform,
                }],
            },
            false,
        )
    }

    /// Phase 2: Multi-stream VAD + GCC-PHAT + RANSAC audio sync between two registered assets.
    pub fn media_sync_streams(
        &self,
        ref_asset_id: &str,
        target_asset_id: &str,
    ) -> anyhow::Result<SyncResult> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let ref_asset = doc
            .assets
            .get(ref_asset_id)
            .ok_or_else(|| anyhow::anyhow!("unknown ref_asset_id: {ref_asset_id}"))?;
        let tgt_asset = doc
            .assets
            .get(target_asset_id)
            .ok_or_else(|| anyhow::anyhow!("unknown target_asset_id: {target_asset_id}"))?;
        Ok(sync_audio_files(&ref_asset.path, &tgt_asset.path)?)
    }

    /// Apply a measured Multi-Cam / External-Mic sync offset + optional clock drift (ppm)
    /// onto the timeline in 1 atomic Undo transaction.
    pub fn timeline_apply_sync_offset(
        &self,
        ref_asset_id: &str,
        target_asset_id: &str,
        start_offset_ticks: Tick,
        drift_ppm: Option<f64>,
        target_clip_id: Option<&str>,
    ) -> anyhow::Result<serde_json::Value> {
        const MAX_SYNC_OFFSET_TICKS: Tick = 24 * 3600 * TICKS_PER_SEC;
        if ref_asset_id == target_asset_id {
            anyhow::bail!("Referenz-Asset und Ziel-Asset müssen unterschiedlich sein.");
        }
        if start_offset_ticks.saturating_abs() > MAX_SYNC_OFFSET_TICKS {
            anyhow::bail!("Sync-Offset überschreitet das Maximum von ±24 Stunden.");
        }
        let validated_drift = match drift_ppm {
            Some(d) => {
                if !d.is_finite() || d.abs() > 5000.0 {
                    anyhow::bail!("Clock-Drift muss endlich und innerhalb ±5000 ppm liegen.");
                }
                Some(d)
            }
            None => None,
        };

        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        if !doc.assets.contains_key(ref_asset_id) {
            anyhow::bail!("Unbekanntes Referenz-Asset: {ref_asset_id}");
        }
        let tgt_asset = doc
            .assets
            .get(target_asset_id)
            .ok_or_else(|| anyhow::anyhow!("Unbekanntes Ziel-Asset: {target_asset_id}"))?
            .clone();

        // Reference time origin on timeline: timeline_start - source_in of first clip using ref_asset_id (or 0)
        let ref_origin: Tick = doc
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .find(|c| c.asset_id == ref_asset_id)
            .map(|c| c.timeline_start.saturating_sub(c.source_in))
            .unwrap_or(0);

        let existing_target = doc.tracks.iter().find_map(|t| {
            t.clips
                .iter()
                .find(|c| {
                    if let Some(cid) = target_clip_id {
                        c.id == cid && c.asset_id == target_asset_id
                    } else {
                        c.asset_id == target_asset_id
                    }
                })
                .map(|c| (t.id.clone(), c.clone()))
        });
        if let Some(cid) = target_clip_id
            && existing_target.is_none()
        {
            anyhow::bail!(
                "Unbekannte Ziel-Clip-ID '{cid}' für Asset '{target_asset_id}'."
            );
        }

        let mut ops: Vec<IrOp> = Vec::new();
        let (applied_clip_id, applied_track_id, final_start, final_source_in, final_drift) =
            if let Some((tid, clip)) = existing_target {
                // Positive `start_offset_ticks` means event occurs LATER in `target` (`t_tgt = t_ref + offset`),
                // so `target` must start EARLIER on the timeline (or advance `source_in`) to align with `ref`!
                let desired_start = ref_origin
                    .saturating_add(clip.source_in)
                    .saturating_sub(start_offset_ticks);
                let (out_start, out_src_in) = if desired_start >= 0 {
                    ops.push(IrOp::MoveClip {
                        clip_id: clip.id.clone(),
                        target_track_id: Some(tid.clone()),
                        new_timeline_start: desired_start,
                    });
                    (desired_start, clip.source_in)
                } else {
                    let trim_shift = desired_start.saturating_neg();
                    if trim_shift >= clip.duration {
                        anyhow::bail!(
                            "Sync-Offset ({:.1} ms) ist größer als die verbleibende Clip-Dauer ({:.1} ms).",
                            trim_shift as f64 / TICKS_PER_MS as f64,
                            clip.duration as f64 / TICKS_PER_MS as f64
                        );
                    }
                    let new_src_in = clip.source_in.saturating_add(trim_shift);
                    let new_dur = clip.duration.saturating_sub(trim_shift);
                    ops.push(IrOp::TrimClip {
                        clip_id: clip.id.clone(),
                        new_timeline_start: Some(0),
                        new_source_in: Some(new_src_in),
                        new_duration: Some(new_dur),
                    });
                    (0, new_src_in)
                };
                let applied_drift = validated_drift.unwrap_or(clip.audio.drift_ppm);
                if let Some(d) = validated_drift {
                    let mut next_audio = clip.audio.clone();
                    next_audio.drift_ppm = d;
                    ops.push(IrOp::SetClipAudio {
                        clip_id: clip.id.clone(),
                        audio: next_audio,
                    });
                }
                (clip.id, tid, out_start, out_src_in, applied_drift)
            } else {
                let is_audio = matches!(tgt_asset.kind, aethercut_ir::AssetKind::Audio);
                let tid = if is_audio {
                    format!("a_sync_{}", sanitize_id_segment(target_asset_id))
                } else {
                    format!("v_sync_{}", sanitize_id_segment(target_asset_id))
                };
                if !doc.tracks.iter().any(|t| t.id == tid) {
                    ops.push(IrOp::AddTrack {
                        id: tid.clone(),
                        name: if is_audio {
                            format!("Sync Audio ({target_asset_id})")
                        } else {
                            format!("Sync Cam ({target_asset_id})")
                        },
                        kind: if is_audio {
                            aethercut_ir::TrackKind::Audio
                        } else {
                            aethercut_ir::TrackKind::Video
                        },
                    });
                }
                let raw_start = ref_origin.saturating_sub(start_offset_ticks);
                let full_dur = tgt_asset.duration_ticks.max(TICKS_PER_SEC);
                let (tl_start, src_in, dur) = if raw_start >= 0 {
                    (raw_start, 0, full_dur)
                } else {
                    let shift = raw_start.saturating_neg();
                    if shift >= full_dur {
                        anyhow::bail!(
                            "Sync-Offset ({:.1} ms) ist größer als die Asset-Dauer ({:.1} ms).",
                            shift as f64 / TICKS_PER_MS as f64,
                            full_dur as f64 / TICKS_PER_MS as f64
                        );
                    }
                    (0, shift, full_dur.saturating_sub(shift))
                };
                let cid = format!("c_sync_{}", Uuid::new_v4().simple());
                let applied_drift = validated_drift.unwrap_or(0.0);
                let clip_audio = aethercut_ir::ClipAudioSpec {
                    drift_ppm: applied_drift,
                    ..Default::default()
                };
                ops.push(IrOp::PlaceClip {
                    track_id: tid.clone(),
                    clip: Box::new(aethercut_ir::Clip {
                        id: cid.clone(),
                        asset_id: target_asset_id.to_string(),
                        timeline_start: tl_start,
                        duration: dur,
                        source_in: src_in,
                        speed: Default::default(),
                        transform: Default::default(),
                        blend_mode: Default::default(),
                        fx_graph: Default::default(),
                        audio: clip_audio,
                        transition_in: None,
                        transition_out: None,
                        trigger_anchor: None,
                    }),
                });
                (cid, tid, tl_start, src_in, applied_drift)
            };

        let summary = self.project_apply_patch(
            IrTransaction {
                base_revision_id: doc.revision_id,
                reason: format!(
                    "Multi-Cam Sync: {target_asset_id} auf {ref_asset_id} ({:.1} ms, {:.1} ppm)",
                    start_offset_ticks as f64 / TICKS_PER_MS as f64,
                    final_drift
                ),
                ops,
            },
            false,
        )?;

        Ok(serde_json::json!({
            "clip_id": applied_clip_id,
            "track_id": applied_track_id,
            "timeline_start": final_start,
            "source_in": final_source_in,
            "drift_ppm": final_drift,
            "summary": summary,
        }))
    }

    /// Phase 2: VRAM-sequenced STT / VAD-fallback transcription stored in SQLite IngestDb.
    pub fn media_transcribe(&self, asset_id: &str, language: &str) -> anyhow::Result<Transcript> {
        self.media_transcribe_with_models_dir(asset_id, language, None)
    }

    /// Live STT transcription that automatically uses local `whisper-rs` (`large-v3-turbo-q5_0`)
    /// when compiled with `--features whisper` and model weights are present, otherwise falls back
    /// cleanly to local energy-VAD segmentation.
    pub fn media_transcribe_with_models_dir(
        &self,
        asset_id: &str,
        language: &str,
        whisper_model_path: Option<&Path>,
    ) -> anyhow::Result<Transcript> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let asset = doc
            .assets
            .get(asset_id)
            .ok_or_else(|| anyhow::anyhow!("unknown asset_id: {asset_id}"))?;
        let audio = decode_audio_pcm_f32(&asset.path)?;
        let audio_16k = resample_stereo_f32(&audio.samples, audio.sample_rate, 16_000, 0.0)?;
        let mono_16k = stereo_to_mono(&audio_16k);

        let tr = {
            #[cfg(feature = "whisper")]
            {
                let whisper_path = whisper_model_path
                    .map(|p| {
                        if p.is_dir() {
                            p.join("ggml-large-v3-turbo-q5_0.bin")
                        } else {
                            p.to_path_buf()
                        }
                    })
                    .unwrap_or_else(|| {
                        self.data_dir
                            .join("third_party")
                            .join("models")
                            .join("ggml-large-v3-turbo-q5_0.bin")
                    });
                if whisper_path.is_file() {
                    let wp = aethercut_inference::stt::WhisperRsProvider {
                        model_path: whisper_path,
                    };
                    run_vram_sequenced_stt(
                        &wp,
                        &self.model_manager,
                        &self.compositor.ctx.arbiter,
                        asset_id,
                        language,
                        &mono_16k,
                    )?
                } else {
                    let provider = VadSegmentFallbackProvider;
                    run_vram_sequenced_stt(
                        &provider,
                        &self.model_manager,
                        &self.compositor.ctx.arbiter,
                        asset_id,
                        language,
                        &mono_16k,
                    )?
                }
            }
            #[cfg(not(feature = "whisper"))]
            {
                let _ = whisper_model_path;
                let provider = VadSegmentFallbackProvider;
                run_vram_sequenced_stt(
                    &provider,
                    &self.model_manager,
                    &self.compositor.ctx.arbiter,
                    asset_id,
                    language,
                    &mono_16k,
                )?
            }
        };
        self.ingest_db
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .save_transcript(&tr)?;
        Ok(tr)
    }

    pub fn media_get_transcript(&self, asset_id: &str) -> anyhow::Result<Option<Transcript>> {
        Ok(self
            .ingest_db
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .load_transcript(asset_id)?)
    }

    pub fn media_save_transcript(&self, transcript: &Transcript) -> anyhow::Result<()> {
        let mut clean = transcript.clone();
        for seg in &mut clean.segments {
            for w in &mut seg.words {
                w.is_filler = aethercut_inference::is_filler_word(&w.text);
            }
        }
        self.ingest_db
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .save_transcript(&clean)?;
        Ok(())
    }

    /// Convert a transcript into broadcast-ready subtitle cues (splitting long segments by word count).
    pub fn build_subtitle_cues_from_transcript(
        transcript: &Transcript,
        max_words_per_cue: usize,
    ) -> Vec<SubtitleCue> {
        let max_w = max_words_per_cue.clamp(1, 16);
        let mut cues = Vec::new();
        for seg in &transcript.segments {
            if seg.words.is_empty() {
                let txt = seg.text.trim();
                if !txt.is_empty() && seg.end_tick > seg.start_tick {
                    cues.push(SubtitleCue {
                        start_tick: seg.start_tick,
                        end_tick: seg.end_tick,
                        text: txt.to_string(),
                    });
                }
                continue;
            }
            for chunk in seg.words.chunks(max_w) {
                if chunk.is_empty() {
                    continue;
                }
                let start_tick = chunk.first().map(|w| w.start_tick).unwrap_or(seg.start_tick);
                let end_tick = chunk
                    .last()
                    .map(|w| w.end_tick)
                    .unwrap_or(seg.end_tick)
                    .max(start_tick.saturating_add(100 * TICKS_PER_MS));
                let text = chunk
                    .iter()
                    .map(|w| w.text.trim())
                    .filter(|t| !t.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                if !text.is_empty() {
                    cues.push(SubtitleCue {
                        start_tick,
                        end_tick,
                        text,
                    });
                }
            }
        }
        cues
    }

    /// Render SRT or WebVTT text directly from a stored asset transcript.
    pub fn export_transcript_subtitles_text(
        &self,
        asset_id: &str,
        format: &str,
        max_words_per_cue: usize,
    ) -> anyhow::Result<(String, usize)> {
        let tr = self
            .media_get_transcript(asset_id)?
            .ok_or_else(|| anyhow::anyhow!("Kein Transkript für Asset '{asset_id}' vorhanden."))?;
        let cues = Self::build_subtitle_cues_from_transcript(&tr, max_words_per_cue);
        let count = cues.len();
        let text = match format.to_ascii_lowercase().as_str() {
            "vtt" | "webvtt" => export_webvtt(&cues),
            _ => export_srt(&cues),
        };
        Ok((text, count))
    }

    /// Render native SIMD `vello_cpu` Word-Level Karaoke Subtitles onto a dedicated overlay track
    /// in a single atomic OCC Undo transaction.
    pub fn timeline_apply_karaoke_subtitles(
        &self,
        asset_id: &str,
        track_id: Option<&str>,
        highlight_hex: &str,
        max_words_per_cue: usize,
    ) -> anyhow::Result<serde_json::Value> {
        let tr = self
            .media_get_transcript(asset_id)?
            .ok_or_else(|| anyhow::anyhow!("Kein Transkript für Asset '{asset_id}' vorhanden."))?;
        if tr.segments.is_empty() {
            anyhow::bail!("Transkript für '{asset_id}' enthält keine Segmente.");
        }

        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let width = doc.canvas.width;
        let height = doc.canvas.height;
        let max_w = max_words_per_cue.clamp(1, 12);
        let safe_asset = sanitize_id_segment(asset_id);

        // Collect all timeline clips referencing `asset_id` so subtitles stay synchronized
        // across trimmed clips, retake cuts, and silence removals!
        let mut ref_clips: Vec<(Tick, Tick, Tick)> = doc
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .filter(|c| c.asset_id == asset_id && c.duration > 0)
            .map(|c| (c.source_in, c.source_in.saturating_add(c.duration), c.timeline_start))
            .collect();
        ref_clips.sort_by_key(|c| c.2);

        let project_scope = sanitize_id_segment(&doc.name);
        let out_dir = self
            .project_dir()
            .unwrap_or_else(|| {
                std::env::temp_dir()
                    .join("aethercut_karaoke")
                    .join(format!("{project_scope}_{}", Uuid::new_v4().simple()))
            })
            .join("subtitles_karaoke")
            .join(&safe_asset);
        std::fs::create_dir_all(&out_dir)?;

        let target_track_id = track_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("g_subtitles")
            .to_string();

        let owned_prefix = format!("c_sub_{safe_asset}_");
        let mut ops: Vec<IrOp> = Vec::new();
        if let Some(existing_track) = doc.tracks.iter().find(|t| t.id == target_track_id) {
            // Only replace previously generated karaoke overlays for this asset (never wipe other assets or video!)
            for old_clip in &existing_track.clips {
                if old_clip.id.starts_with(&owned_prefix) {
                    ops.push(IrOp::RemoveClip {
                        clip_id: old_clip.id.clone(),
                    });
                }
            }
        } else {
            ops.push(IrOp::AddTrack {
                id: target_track_id.clone(),
                name: "Untertitel (Karaoke)".into(),
                kind: aethercut_ir::TrackKind::Video,
            });
        }

        // Map a source word interval [ws, we] onto timeline coordinates via placed clips (or 1:1 if unplaced)
        let map_word_to_timeline = |ws: Tick, we: Tick| -> Option<(Tick, Tick)> {
            if ref_clips.is_empty() {
                let s = ws.max(0);
                let e = we.max(s.saturating_add(1));
                return Some((s, e));
            }
            for &(src_in, src_end, tl_start) in &ref_clips {
                let ov_s = ws.max(src_in);
                let ov_e = we.min(src_end);
                if ov_e > ov_s {
                    let tl_s = tl_start.saturating_add(ov_s.saturating_sub(src_in)).max(0);
                    let tl_e = tl_start.saturating_add(ov_e.saturating_sub(src_in)).max(tl_s.saturating_add(1));
                    return Some((tl_s, tl_e));
                }
            }
            None
        };

        let mut scheduled: Vec<(Vec<String>, usize, Tick, Tick)> = Vec::new();
        let mut cue_count = 0usize;

        for seg in &tr.segments {
            let word_list: Vec<(String, Tick, Tick)> = if seg.words.is_empty() {
                let t = seg.text.trim();
                if t.is_empty() {
                    continue;
                }
                vec![(t.to_string(), seg.start_tick, seg.end_tick)]
            } else {
                seg.words
                    .iter()
                    .filter(|w| !w.text.trim().is_empty())
                    .map(|w| (w.text.trim().to_string(), w.start_tick, w.end_tick))
                    .collect()
            };

            for chunk in word_list.chunks(max_w) {
                let mut mapped_chunk: Vec<(String, Tick, Tick)> = Vec::new();
                for (wtxt, ws, we) in chunk {
                    if let Some((tl_s, tl_e)) = map_word_to_timeline(*ws, *we) {
                        mapped_chunk.push((wtxt.clone(), tl_s, tl_e));
                    }
                }
                if mapped_chunk.is_empty() {
                    continue;
                }
                cue_count += 1;
                let words_str: Vec<String> = mapped_chunk.iter().map(|(t, _, _)| t.clone()).collect();
                for (w_idx, (_, tl_s, tl_e)) in mapped_chunk.into_iter().enumerate() {
                    scheduled.push((words_str.clone(), w_idx, tl_s, tl_e));
                }
            }
        }

        if scheduled.is_empty() {
            anyhow::bail!("Keine sichtbaren Untertitel-Wörter innerhalb der platzierten Clips gefunden.");
        }

        scheduled.sort_by_key(|item| item.2);

        let mut clip_count = 0usize;
        let mut last_end_t: Tick = 0;

        for idx in 0..scheduled.len() {
            let (ref words_str, w_idx, raw_s, raw_e) = scheduled[idx];
            let next_start = scheduled.get(idx + 1).map(|n| n.2);
            let start_t = raw_s.max(last_end_t);
            let desired_end = raw_e.max(start_t.saturating_add(60 * TICKS_PER_MS));
            let end_t = match next_start {
                Some(ns) if ns > start_t => desired_end.min(ns),
                _ => desired_end,
            };
            let dur_t = end_t.saturating_sub(start_t);
            if dur_t <= 0 {
                continue;
            }
            last_end_t = start_t.saturating_add(dur_t);

            let tpl = NativeOverlayTemplate::WordSubtitle {
                words: words_str.clone(),
                active_word_idx: w_idx,
                highlight_hex: highlight_hex.to_string(),
            };
            let aid = format!("sub_{safe_asset}_{clip_count:04}");
            let png_path = out_dir.join(format!("{aid}.png"));
            self.gfx_native.render_to_png(&tpl, width, height, &png_path)?;

            ops.push(IrOp::UpsertAsset {
                asset: aethercut_ir::AssetRecord {
                    id: aid.clone(),
                    path: png_path.to_string_lossy().into_owned(),
                    kind: aethercut_ir::AssetKind::Image,
                    color_branch: ColorBranch::Graphics,
                    sha256: format!("karaoke_{aid}"),
                    duration_ticks: dur_t,
                    width: Some(width),
                    height: Some(height),
                    fps: None,
                    is_vfr: false,
                    audio_sample_rate: None,
                    audio_channels: None,
                },
            });
            ops.push(IrOp::PlaceClip {
                track_id: target_track_id.clone(),
                clip: Box::new(aethercut_ir::Clip {
                    id: format!("c_{aid}"),
                    asset_id: aid,
                    timeline_start: start_t,
                    duration: dur_t,
                    source_in: 0,
                    speed: Default::default(),
                    transform: Default::default(),
                    blend_mode: Default::default(),
                    fx_graph: Default::default(),
                    audio: aethercut_ir::ClipAudioSpec::default(),
                    transition_in: None,
                    transition_out: None,
                    trigger_anchor: None,
                }),
            });
            clip_count += 1;
        }

        if clip_count == 0 {
            anyhow::bail!("Keine darstellbaren Untertitel-Wörter im Transkript gefunden.");
        }

        let summary = self.project_apply_patch(
            IrTransaction {
                base_revision_id: doc.revision_id,
                reason: format!("Karaoke-Untertitel ({clip_count} Wort-Overlays) für {asset_id}"),
                ops,
            },
            false,
        )?;

        Ok(serde_json::json!({
            "track_id": target_track_id,
            "cue_count": cue_count,
            "word_clip_count": clip_count,
            "summary": summary,
        }))
    }

    /// Detect retakes and atomically cut dropped segments out of the timeline.
    pub fn timeline_auto_cut_retakes(
        &self,
        track_id: Option<&str>,
        asset_id: &str,
        drop_segment_ids: Option<&[String]>,
        similarity_threshold: f32,
        pad_ms: i64,
        micro_punch_in: bool,
    ) -> anyhow::Result<serde_json::Value> {
        let tr = self
            .media_get_transcript(asset_id)?
            .ok_or_else(|| anyhow::anyhow!("Kein Transkript für Asset '{asset_id}' vorhanden."))?;

        let drops: std::collections::HashSet<String> = if let Some(explicit) = drop_segment_ids {
            explicit.iter().cloned().collect()
        } else {
            detect_retakes(&tr, similarity_threshold)
                .into_iter()
                .flat_map(|g| g.drop_segment_ids)
                .collect()
        };

        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let resolved_track_id = if let Some(tid) = track_id.filter(|s| !s.trim().is_empty()) {
            tid.to_string()
        } else if let Some(t) = doc
            .tracks
            .iter()
            .find(|t| t.clips.iter().any(|c| c.asset_id == asset_id))
        {
            t.id.clone()
        } else if let Some(t) = doc.tracks.first() {
            t.id.clone()
        } else {
            "v1".to_string()
        };

        let mut ops: Vec<IrOp> = Vec::new();
        if let Some(existing_track) = doc.tracks.iter().find(|t| t.id == resolved_track_id) {
            for c in &existing_track.clips {
                if c.asset_id == asset_id {
                    ops.push(IrOp::RemoveClip {
                        clip_id: c.id.clone(),
                    });
                }
            }
        } else {
            ops.push(IrOp::AddTrack {
                id: resolved_track_id.clone(),
                name: "Video 1".into(),
                kind: aethercut_ir::TrackKind::Video,
            });
        }

        let cut_ops = build_cut_by_transcript_ops(
            &resolved_track_id,
            asset_id,
            &tr,
            &drops,
            pad_ms,
            micro_punch_in,
        );
        let kept_segments = cut_ops.len();
        if kept_segments == 0 {
            anyhow::bail!("Retake-Schnitt abgebrochen: Es würde kein einziges Segment übrig bleiben.");
        }
        ops.extend(cut_ops);

        let summary = self.project_apply_patch(
            IrTransaction {
                base_revision_id: doc.revision_id,
                reason: format!(
                    "Auto-Retake-Schnitt für {asset_id} ({} verworfen, {} behalten)",
                    drops.len(),
                    kept_segments
                ),
                ops,
            },
            false,
        )?;

        Ok(serde_json::json!({
            "track_id": resolved_track_id,
            "dropped_count": drops.len(),
            "kept_segments": kept_segments,
            "summary": summary,
        }))
    }

    /// Phase 2: Detect retakes on a stored transcript.
    pub fn media_detect_retakes(
        &self,
        asset_id: &str,
        similarity_threshold: f32,
    ) -> anyhow::Result<Vec<RetakeGroup>> {
        let tr = self
            .ingest_db
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .load_transcript(asset_id)?
            .ok_or_else(|| anyhow::anyhow!("no transcript stored for '{asset_id}'"))?;
        Ok(detect_retakes(&tr, similarity_threshold))
    }

    /// Phase 2: Pure-Rust PDF slide deck ingest (registers every slide page as Graphics asset).
    pub fn media_import_slides(
        &self,
        pdf_path: &Path,
        out_dir: &Path,
        deck_prefix: &str,
        target_width: u32,
    ) -> anyhow::Result<ImportedSlideDeck> {
        let deck = import_pdf_slides(pdf_path, out_dir, deck_prefix, target_width)?;
        let rev = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow().revision_id;
        let ops: Vec<IrOp> = deck
            .assets
            .iter()
            .cloned()
            .map(|asset| IrOp::UpsertAsset { asset })
            .collect();
        self.project_apply_patch(
            IrTransaction {
                base_revision_id: rev,
                reason: format!("media.import_slides {deck_prefix}"),
                ops,
            },
            false,
        )?;
        Ok(deck)
    }

    /// Phase 2: Remove silences from an asset via VAD and place clean clips onto `track_id`.
    /// Replaces existing clips of `asset_id` on `track_id` and creates `track_id` if absent.
    pub fn timeline_remove_silences(
        &self,
        track_id: &str,
        asset_id: &str,
        pad_ms: i64,
        micro_punch_in: bool,
    ) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let asset = doc
            .assets
            .get(asset_id)
            .ok_or_else(|| anyhow::anyhow!("unknown asset_id: {asset_id}"))?;
        let audio = decode_audio_pcm_f32(&asset.path)?;
        let mono = stereo_to_mono(&audio.samples);
        let active = AdaptiveEnergyVad::default().detect_activity(&mono, audio.sample_rate);
        if active.is_empty() {
            anyhow::bail!("Keine aktive Sprache in '{asset_id}' erkannt — Clip bleibt unverändert.");
        }
        let mut ops: Vec<IrOp> = Vec::new();
        if let Some(existing_track) = doc.tracks.iter().find(|t| t.id == track_id) {
            for c in &existing_track.clips {
                if c.asset_id == asset_id {
                    ops.push(IrOp::RemoveClip {
                        clip_id: c.id.clone(),
                    });
                }
            }
        } else {
            ops.push(IrOp::AddTrack {
                id: track_id.to_string(),
                name: "Video 1".into(),
                kind: aethercut_ir::TrackKind::Video,
            });
        }
        ops.extend(build_remove_silences_ops(
            track_id,
            asset_id,
            &active,
            pad_ms,
            micro_punch_in,
        ));
        let rev = doc.revision_id;
        self.project_apply_patch(
            IrTransaction {
                base_revision_id: rev,
                reason: format!("timeline.remove_silences {asset_id}"),
                ops,
            },
            false,
        )
    }

    /// Phase 2: Transcript-driven cut keeping all non-dropped segments.
    pub fn timeline_cut_by_transcript(
        &self,
        track_id: &str,
        asset_id: &str,
        drop_segment_ids: &[String],
        pad_ms: i64,
        micro_punch_in: bool,
    ) -> anyhow::Result<serde_json::Value> {
        let tr = self
            .ingest_db
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .load_transcript(asset_id)?
            .ok_or_else(|| anyhow::anyhow!("no transcript stored for '{asset_id}'"))?;
        let drops: std::collections::HashSet<String> = drop_segment_ids.iter().cloned().collect();
        let ops = build_cut_by_transcript_ops(track_id, asset_id, &tr, &drops, pad_ms, micro_punch_in);
        let rev = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow().revision_id;
        self.project_apply_patch(
            IrTransaction {
                base_revision_id: rev,
                reason: format!("timeline.cut_by_transcript {asset_id}"),
                ops,
            },
            false,
        )
    }

    /// Phase 2: Spatial Human Review Comment Queue (shared with Firefox Web-Inspector v1).
    pub fn review_add_comment(
        &self,
        tick: Tick,
        x_norm: f32,
        y_norm: f32,
        text: &str,
        author: &str,
    ) -> anyhow::Result<ReviewComment> {
        Ok(self
            .ingest_db
            .lock()
            .unwrap()
            .add_comment(tick, x_norm, y_norm, text, author)?)
    }

    pub fn review_get_comments(&self, only_open: bool) -> anyhow::Result<Vec<ReviewComment>> {
        Ok(self.ingest_db.lock().unwrap_or_else(|e| e.into_inner()).list_comments(only_open)?)
    }

    pub fn review_resolve_comment(&self, comment_id: &str) -> anyhow::Result<bool> {
        Ok(self.ingest_db.lock().unwrap_or_else(|e| e.into_inner()).resolve_comment(comment_id)?)
    }

    /// Phase 3: Auto-scan greenscreen border strips for initial key color & IBK decision.
    pub fn media_scan_greenscreen(
        &self,
        asset_id: &str,
        tick: Tick,
    ) -> anyhow::Result<GreenscreenScanResult> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let asset = doc
            .assets
            .get(asset_id)
            .ok_or_else(|| anyhow::anyhow!("unknown asset_id: {asset_id}"))?;
        let frame = {
            let mut pool = self.decoder_pool.lock().unwrap_or_else(|e| e.into_inner());
            let idx = self.index_store.lock().unwrap_or_else(|e| e.into_inner());
            let vs = self.video_streams.lock().unwrap_or_else(|e| e.into_inner());
            let v_idx = vs.get(&asset.sha256).copied().unwrap_or(0);
            pool.decode_video_at(&asset.path, &asset.sha256, v_idx, tick, &idx)?
        };
        Ok(prescan_greenscreen_rgba(&frame.rgba, frame.width, frame.height))
    }

    /// Phase 3: Run the 8-Pass GPU Chroma Keyer and return diagnostic QOI/PNG + deterministic u32 metrics.
    pub fn inspect_chroma_diagnostic(
        &self,
        fg_asset_id: &str,
        bg_asset_id: Option<&str>,
        tick: Tick,
        params: &ChromaKeyParams,
        view_mode: DiagViewMode,
        out_path: Option<&Path>,
    ) -> anyhow::Result<(ChromaDiagMetrics, Vec<u8>)> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let fg_asset = doc
            .assets
            .get(fg_asset_id)
            .ok_or_else(|| anyhow::anyhow!("unknown fg_asset_id: {fg_asset_id}"))?;

        let fg_frame = {
            let mut pool = self.decoder_pool.lock().unwrap_or_else(|e| e.into_inner());
            let idx = self.index_store.lock().unwrap_or_else(|e| e.into_inner());
            let vs = self.video_streams.lock().unwrap_or_else(|e| e.into_inner());
            let v_idx = vs.get(&fg_asset.sha256).copied().unwrap_or(0);
            pool.decode_video_at(&fg_asset.path, &fg_asset.sha256, v_idx, tick, &idx)?
        };

        let bg_rgba = if let Some(bg_id) = bg_asset_id {
            if let Some(bg_asset) = doc.assets.get(bg_id) {
                let mut pool = self.decoder_pool.lock().unwrap_or_else(|e| e.into_inner());
                let idx = self.index_store.lock().unwrap_or_else(|e| e.into_inner());
                let vs = self.video_streams.lock().unwrap_or_else(|e| e.into_inner());
                let v_idx = vs.get(&bg_asset.sha256).copied().unwrap_or(0);
                match pool.decode_video_at(&bg_asset.path, &bg_asset.sha256, v_idx, tick, &idx) {
                    Ok(f) if f.width == fg_frame.width && f.height == fg_frame.height => f.rgba,
                    _ => vec![255u8; (fg_frame.width * fg_frame.height * 4) as usize],
                }
            } else {
                vec![255u8; (fg_frame.width * fg_frame.height * 4) as usize]
            }
        } else {
            // Default calibration background: pure white slide (#FFFFFF)
            vec![255u8; (fg_frame.width * fg_frame.height * 4) as usize]
        };

        let out = self.keyer.run(
            &self.compositor.ctx,
            fg_frame.width,
            fg_frame.height,
            &fg_frame.rgba,
            &bg_rgba,
            params,
            view_mode,
        )?;
        let qoi = encode_qoi(out.width, out.height, &out.rgba8)?;
        if let Some(p) = out_path {
            if let Some(parent) = p.parent()
                && !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent)?;
                }
            if p.extension().and_then(|e| e.to_str()) == Some("png") {
                let png = encode_png(out.width, out.height, &out.rgba8)?;
                std::fs::write(p, &png)?;
            } else {
                std::fs::write(p, &qoi)?;
            }
        }
        Ok((out.metrics, qoi))
    }

    /// Phase 3: Write/upsert `GpuChromaKey` node into clip's effect DAG atomically (preserving other nodes).
    pub fn fx_set_chroma_key(
        &self,
        clip_id: &str,
        params: &ChromaKeyParams,
    ) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let existing_dag = doc
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .find(|c| c.id == clip_id)
            .ok_or_else(|| anyhow::anyhow!("unknown clip_id: {clip_id}"))?
            .fx_graph
            .clone();
        let dag = upsert_fx_node(
            existing_dag,
            "chroma_key",
            aethercut_ir::EffectOp::GpuChromaKey,
            serde_json::to_value(params)?,
            true,
        );
        self.project_apply_patch(
            IrTransaction {
                base_revision_id: doc.revision_id,
                reason: format!("fx.set_chroma_key {clip_id}"),
                ops: vec![IrOp::SetClipEffectDag {
                    clip_id: clip_id.to_string(),
                    fx_graph: dag,
                }],
            },
            false,
        )
    }

    /// Studio UI v3: Write/upsert `ColorGradePrimary` node into clip's effect DAG atomically.
    pub fn fx_set_color_grade(
        &self,
        clip_id: &str,
        params: &ColorGradeParams,
    ) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let existing_dag = doc
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .find(|c| c.id == clip_id)
            .ok_or_else(|| anyhow::anyhow!("unknown clip_id: {clip_id}"))?
            .fx_graph
            .clone();
        let dag = upsert_fx_node(
            existing_dag,
            "color_grade",
            aethercut_ir::EffectOp::ColorGradePrimary,
            serde_json::to_value(params)?,
            false,
        );
        self.project_apply_patch(
            IrTransaction {
                base_revision_id: doc.revision_id,
                reason: format!("fx.set_color_grade {clip_id}"),
                ops: vec![IrOp::SetClipEffectDag {
                    clip_id: clip_id.to_string(),
                    fx_graph: dag,
                }],
            },
            false,
        )
    }

    /// Studio UI v3: Toggle (bypass/enable) a specific effect node in a clip's DAG.
    pub fn fx_toggle_node(
        &self,
        clip_id: &str,
        node_id: &str,
        enabled: bool,
    ) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let mut dag = doc
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .find(|c| c.id == clip_id)
            .ok_or_else(|| anyhow::anyhow!("unknown clip_id: {clip_id}"))?
            .fx_graph
            .clone();
        let node = dag
            .nodes
            .iter_mut()
            .find(|n| n.id == node_id)
            .ok_or_else(|| anyhow::anyhow!("unknown fx node_id: {node_id}"))?;
        node.enabled = enabled;
        self.project_apply_patch(
            IrTransaction {
                base_revision_id: doc.revision_id,
                reason: format!("fx.toggle_node {clip_id}/{node_id}={enabled}"),
                ops: vec![IrOp::SetClipEffectDag {
                    clip_id: clip_id.to_string(),
                    fx_graph: dag,
                }],
            },
            false,
        )
    }

    /// Studio UI v3: Remove an effect node from a clip's DAG and relink remaining serial chain cleanly.
    pub fn fx_remove_node(
        &self,
        clip_id: &str,
        node_id: &str,
    ) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let mut dag = doc
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .find(|c| c.id == clip_id)
            .ok_or_else(|| anyhow::anyhow!("unknown clip_id: {clip_id}"))?
            .fx_graph
            .clone();
        let before = dag.nodes.len();
        dag.nodes.retain(|n| n.id != node_id);
        if dag.nodes.len() == before {
            anyhow::bail!("unknown fx node_id: {node_id}");
        }
        rebuild_serial_dag_edges(&mut dag);
        self.project_apply_patch(
            IrTransaction {
                base_revision_id: doc.revision_id,
                reason: format!("fx.remove_node {clip_id}/{node_id}"),
                ops: vec![IrOp::SetClipEffectDag {
                    clip_id: clip_id.to_string(),
                    fx_graph: dag,
                }],
            },
            false,
        )
    }

    /// Studio UI v3: Ephemeral GPU live preview of a clip's `ColorGradeParams` (no OCC revision bump!)
    /// returning both the lossless QOI frame and updated real-time `ColorScopesReport`.
    pub fn render_color_preview_qoi(
        &self,
        tick: Tick,
        clip_id: &str,
        params: &ColorGradeParams,
        max_width: Option<u32>,
    ) -> anyhow::Result<(u32, u32, ColorScopesReport, Vec<u8>)> {
        let mut draft_doc = (*self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow()).clone();
        let mut found = false;
        for track in &mut draft_doc.tracks {
            if let Some(clip) = track.clips.iter_mut().find(|c| c.id == clip_id) {
                clip.fx_graph = upsert_fx_node(
                    clip.fx_graph.clone(),
                    "color_grade",
                    aethercut_ir::EffectOp::ColorGradePrimary,
                    serde_json::to_value(params)?,
                    false,
                );
                found = true;
                break;
            }
        }
        if !found {
            anyhow::bail!("unknown clip_id: {clip_id}");
        }
        let rgba = self.render_doc_frame_live(&draft_doc, tick)?;
        let scopes = compute_color_scopes(&rgba);
        let src_w = draft_doc.canvas.width;
        let src_h = draft_doc.canvas.height;
        if let Some(mw) = max_width
            && mw > 0 && mw < src_w {
                let dst_w = mw.max(2) & !1;
                let dst_h = (((src_h as u64 * dst_w as u64) / src_w.max(1) as u64) as u32)
                    .max(2)
                    & !1;
                let scaled = downscale_rgba_box(&rgba, src_w, src_h, dst_w, dst_h, false);
                let qoi = encode_qoi(dst_w, dst_h, &scaled)?;
                return Ok((dst_w, dst_h, scopes, qoi));
            }
        let qoi = encode_qoi(src_w, src_h, &rgba)?;
        Ok((src_w, src_h, scopes, qoi))
    }

    /// Phase 3: Apply Presenter Auto-Placement preset computed from GPU AlphaBoundingBox.
    pub fn fx_set_presenter_layout(
        &self,
        clip_id: &str,
        preset: PresenterLayoutPreset,
        bbox: AlphaBoundingBox,
    ) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let transform =
            compute_presenter_transform(bbox, doc.canvas.width, doc.canvas.height, preset);
        self.project_apply_patch(
            IrTransaction {
                base_revision_id: doc.revision_id,
                reason: format!("fx.set_presenter_layout {clip_id} -> {preset:?}"),
                ops: vec![IrOp::SetClipTransform {
                    clip_id: clip_id.to_string(),
                    transform,
                }],
            },
            false,
        )
    }

    /// Phase 3: Compute agent-readable JSON color scopes at `tick`.
    pub fn inspect_get_scopes(&self, tick: Tick) -> anyhow::Result<ColorScopesReport> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let rgba = self.render_doc_frame_live(&doc, tick)?;
        Ok(compute_color_scopes(&rgba))
    }

    /// Phase 3 + Phase 4: Run deterministic Video Linter (including mandatory PII Human-Signoff Gate).
    pub fn inspect_lint_project(&self, extra_ctx: Option<LintContext>) -> LintReport {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let mut ctx = extra_ctx.unwrap_or_default();
        let unresolved_pii = self
            .pii_detections
            .lock()
            .unwrap()
            .iter()
            .filter(|d| !d.human_approved)
            .count();
        ctx.unresolved_pii_count = ctx.unresolved_pii_count.max(unresolved_pii);
        lint_project(&doc, &ctx)
    }

    /// Phase 4 (M11): Render a native SIMD `vello_cpu` motion graphics overlay to PNG & optionally register as asset.
    pub fn gfx_render_native_overlay(
        &self,
        tpl: &NativeOverlayTemplate,
        width: u32,
        height: u32,
        out_path: &Path,
        register_asset_id: Option<&str>,
    ) -> anyhow::Result<serde_json::Value> {
        let ov = self.gfx_native.render_to_png(tpl, width, height, out_path)?;
        if let Some(aid) = register_asset_id {
            let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
            let asset = aethercut_ir::AssetRecord {
                id: aid.to_string(),
                path: out_path.to_string_lossy().into_owned(),
                kind: aethercut_ir::AssetKind::Image,
                color_branch: ColorBranch::Graphics,
                sha256: format!("native_gfx_{aid}"),
                duration_ticks: 5 * aethercut_ir::TICKS_PER_SEC,
                width: Some(width),
                height: Some(height),
                fps: None,
                is_vfr: false,
                audio_sample_rate: None,
                audio_channels: None,
            };
            self.project_apply_patch(
                IrTransaction {
                    base_revision_id: doc.revision_id,
                    reason: format!("gfx.render_native_overlay {aid}"),
                    ops: vec![IrOp::UpsertAsset { asset }],
                },
                false,
            )?;
        }
        let (renders, hits) = self.gfx_native.cache_stats();
        Ok(serde_json::json!({
            "width": ov.width,
            "height": ov.height,
            "content_bbox_px": ov.content_bbox_px,
            "out_path": out_path.to_string_lossy(),
            "cache_renders": renders,
            "cache_hits": hits,
        }))
    }

    /// Phase 4 (M12): Render an offline-isolated deterministic HTML/SVG/Canvas template via State-Hash Cache.
    pub fn gfx_render_web_template(
        &self,
        spec: &WebTemplateSpec,
        width: u32,
        height: u32,
        out_path: &Path,
    ) -> anyhow::Result<serde_json::Value> {
        let frame = self.gfx_web.render_to_png(spec, width, height, out_path)?;
        let (renders, hits) = self.gfx_web.cache_stats();
        Ok(serde_json::json!({
            "width": frame.width,
            "height": frame.height,
            "state_hash": frame.state_hash,
            "from_cache": frame.from_cache,
            "out_path": out_path.to_string_lossy(),
            "cache_renders": renders,
            "cache_hits": hits,
        }))
    }

    /// Phase 4 (M13): Broadcast Voice Chain + optional Music Sidechain Auto-Ducking + 2-Pass EBU R128 Mastering.
    pub fn audio_master_broadcast(
        &self,
        voice_asset_id: &str,
        music_asset_id: Option<&str>,
        cfg: &BroadcastChainConfig,
    ) -> anyhow::Result<LoudnessReport> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let v_asset = doc
            .assets
            .get(voice_asset_id)
            .ok_or_else(|| anyhow::anyhow!("unknown voice_asset_id: {voice_asset_id}"))?;
        let v_raw = decode_audio_pcm_f32(&v_asset.path)?;
        let mut voice_48k = resample_stereo_f32(&v_raw.samples, v_raw.sample_rate, 48_000, 0.0)?;
        process_voice_chain(&mut voice_48k, cfg, None);

        if let Some(m_id) = music_asset_id
            && let Some(m_asset) = doc.assets.get(m_id) {
                let m_raw = decode_audio_pcm_f32(&m_asset.path)?;
                let mut music_48k = resample_stereo_f32(&m_raw.samples, m_raw.sample_rate, 48_000, 0.0)?;
                apply_sidechain_ducking(&voice_48k, &mut music_48k, -14.0, 120);
                let mix_len = voice_48k.len().min(music_48k.len());
                for i in 0..mix_len {
                    voice_48k[i] += music_48k[i] * 0.25;
                }
            }

        Ok(master_broadcast_ebu_r128(
            &mut voice_48k,
            cfg.target_lufs,
            cfg.max_true_peak_dbtp,
        ))
    }

    /// Phase 4 (M13): Generate smooth eased Smart-Zoom & Pan keyframes for UI/code ROIs on a clip.
    pub fn fx_smart_zoom_roi(
        &self,
        clip_id: &str,
        rois: &[SmartZoomRoi],
    ) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let transform = build_smart_zoom_transform(rois, doc.canvas.width, doc.canvas.height);
        self.project_apply_patch(
            IrTransaction {
                base_revision_id: doc.revision_id,
                reason: format!("fx.smart_zoom_roi {clip_id}"),
                ops: vec![IrOp::SetClipTransform {
                    clip_id: clip_id.to_string(),
                    transform,
                }],
            },
            false,
        )
    }

    /// Phase 4 (M13): Scan OCR boxes for PII & arm the mandatory Human-Signoff Gate in the Linter.
    pub fn inspect_scan_pii(&self, tick: Tick, boxes: &[OcrTextBox]) -> PiiScanReport {
        let detections = scan_ocr_boxes_for_pii(tick, boxes);
        let mut store = self.pii_detections.lock().unwrap_or_else(|e| e.into_inner());
        store.extend(detections.clone());
        let unresolved_count = store.iter().filter(|d| !d.human_approved).count();
        PiiScanReport {
            frames_inspected: 1,
            frames_skipped_static: 0,
            detections,
            unresolved_count,
        }
    }

    /// Phase 4 (M13): Human reviewer signs off redacted PII boxes so Linter unblocks final export.
    pub fn review_signoff_pii(&self, pii_ids: Option<&[String]>) -> usize {
        let mut store = self.pii_detections.lock().unwrap_or_else(|e| e.into_inner());
        let mut approved = 0usize;
        for d in store.iter_mut() {
            let match_id = pii_ids
                .map(|ids| ids.iter().any(|id| id == &d.id))
                .unwrap_or(true);
            if match_id && !d.human_approved {
                d.human_approved = true;
                approved += 1;
            }
        }
        approved
    }

    /// Phase 4 (M14): Create a named i18n locale variant branch (`locale_<lang>`) and update `@i18n.*` table.
    pub fn project_create_locale_variant(
        &self,
        locale: &str,
        translations: &std::collections::HashMap<String, String>,
    ) -> anyhow::Result<serde_json::Value> {
        {
            let mut cat = self.i18n_catalog.lock().unwrap_or_else(|e| e.into_inner());
            for (k, v) in translations {
                cat.insert(locale, k, v);
            }
        }
        *self.active_locale.lock().unwrap_or_else(|e| e.into_inner()) = locale.to_string();
        let branch_name = format!("locale_{locale}");
        self.project_create_branch(&branch_name)?;
        self.project_checkout_branch(&branch_name)
    }

    /// Render YouTube/LMS chapters directly from current project markers (`txt` or `json`).
    pub fn export_chapters_text(&self, format: &str) -> anyhow::Result<(String, usize)> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let (txt, chapters): (String, Vec<ChapterEntry>) = export_chapters(&doc);
        let count = chapters.len();
        let content = match format.to_ascii_lowercase().as_str() {
            "json" => serde_json::to_string_pretty(&chapters)?,
            _ => txt,
        };
        Ok((content, count))
    }

    /// Phase 4 (M14): Export SRT, WebVTT, and YouTube/LMS Chapters (TXT + JSON).
    pub fn export_subtitles_and_chapters(
        &self,
        cues: &[SubtitleCue],
        out_dir: &Path,
        stem: &str,
    ) -> anyhow::Result<serde_json::Value> {
        std::fs::create_dir_all(out_dir)?;
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let srt = export_srt(cues);
        let vtt = export_webvtt(cues);
        let (chap_txt, chapters): (String, Vec<ChapterEntry>) = export_chapters(&doc);

        let srt_path = out_dir.join(format!("{stem}.srt"));
        let vtt_path = out_dir.join(format!("{stem}.vtt"));
        let chap_txt_path = out_dir.join(format!("{stem}.chapters.txt"));
        let chap_json_path = out_dir.join(format!("{stem}.chapters.json"));
        std::fs::write(&srt_path, &srt)?;
        std::fs::write(&vtt_path, &vtt)?;
        std::fs::write(&chap_txt_path, &chap_txt)?;
        std::fs::write(&chap_json_path, serde_json::to_string_pretty(&chapters)?)?;

        Ok(serde_json::json!({
            "srt_path": srt_path.to_string_lossy(),
            "vtt_path": vtt_path.to_string_lossy(),
            "chapters_txt_path": chap_txt_path.to_string_lossy(),
            "chapters_json_path": chap_json_path.to_string_lossy(),
            "cue_count": cues.len(),
            "chapter_count": chapters.len(),
        }))
    }

    /// Phase 4 (M14): Collect portable self-contained archive (`project.json`, `media/*`, `aethercut.lock`, bundled fonts).
    pub fn project_collect_archive(&self, archive_dir: &Path) -> anyhow::Result<AetherLockManifest> {
        let doc = self.store.lock().unwrap_or_else(|e| e.into_inner()).snapshot_cow();
        let locale = self.active_locale.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let _font_locks = self.gfx_native.fonts.bundle_into_project(archive_dir)?;
        collect_project_archive(&doc, archive_dir, &locale)
    }
}

/// Fast area-averaged RGBA8 downscaler for preview frames and timeline thumbnails.
/// When `checkerboard_bg` is true, semi-/fully-transparent pixels are composited over a subtle
/// dark studio grid so white/bright motion-graphics overlays stay clearly recognizable.
fn downscale_rgba_box(
    src: &[u8],
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    checkerboard_bg: bool,
) -> Vec<u8> {
    let sw = src_w.max(1) as usize;
    let sh = src_h.max(1) as usize;
    let dw = dst_w.max(1) as usize;
    let dh = dst_h.max(1) as usize;
    let mut out = vec![0u8; dw * dh * 4];

    // Fast path: exact 2x2 downscale without alpha compositing (1080p -> 540p draft preview)
    if !checkerboard_bg && sw == dw * 2 && sh == dh * 2 && src.len() >= sw * sh * 4 {
        for dy in 0..dh {
            let sy0 = (dy * 2) * sw * 4;
            let sy1 = (dy * 2 + 1) * sw * 4;
            let drow = dy * dw * 4;
            for dx in 0..dw {
                let i00 = sy0 + (dx * 2) * 4;
                let i10 = i00 + 4;
                let i01 = sy1 + (dx * 2) * 4;
                let i11 = i01 + 4;
                let d = drow + dx * 4;
                out[d] = ((src[i00] as u16 + src[i10] as u16 + src[i01] as u16 + src[i11] as u16 + 2) >> 2) as u8;
                out[d + 1] = ((src[i00 + 1] as u16 + src[i10 + 1] as u16 + src[i01 + 1] as u16 + src[i11 + 1] as u16 + 2) >> 2) as u8;
                out[d + 2] = ((src[i00 + 2] as u16 + src[i10 + 2] as u16 + src[i01 + 2] as u16 + src[i11 + 2] as u16 + 2) >> 2) as u8;
                out[d + 3] = 255;
            }
        }
        return out;
    }

    for dy in 0..dh {
        let y0 = (dy * sh) / dh;
        let y1 = (((dy + 1) * sh) / dh).max(y0 + 1).min(sh);
        let y_step = ((y1 - y0) / 4).max(1);
        for dx in 0..dw {
            let x0 = (dx * sw) / dw;
            let x1 = (((dx + 1) * sw) / dw).max(x0 + 1).min(sw);
            let x_step = ((x1 - x0) / 4).max(1);

            let (mut sr, mut sg, mut sb, mut sa, mut cnt) = (0u32, 0u32, 0u32, 0u32, 0u32);
            let mut sy = y0;
            while sy < y1 {
                let row_off = sy * sw * 4;
                let mut sx = x0;
                while sx < x1 {
                    let off = row_off + sx * 4;
                    if off + 4 <= src.len() {
                        sr += src[off] as u32;
                        sg += src[off + 1] as u32;
                        sb += src[off + 2] as u32;
                        sa += src[off + 3] as u32;
                        cnt += 1;
                    }
                    sx += x_step;
                }
                sy += y_step;
            }
            let d = (dy * dw + dx) * 4;
            if cnt == 0 {
                out[d + 3] = 255;
                continue;
            }
            let r = sr / cnt;
            let g = sg / cnt;
            let b = sb / cnt;
            let a = sa / cnt;
            if checkerboard_bg && a < 255 {
                let dark = ((dx / 8) ^ (dy / 8)) & 1 == 0;
                let (br, bg, bb) = if dark { (24u32, 28u32, 36u32) } else { (34u32, 39u32, 50u32) };
                let inv_a = 255 - a;
                out[d] = ((r * a + br * inv_a) / 255) as u8;
                out[d + 1] = ((g * a + bg * inv_a) / 255) as u8;
                out[d + 2] = ((b * a + bb * inv_a) / 255) as u8;
                out[d + 3] = 255;
            } else {
                out[d] = r as u8;
                out[d + 1] = g as u8;
                out[d + 2] = b as u8;
                out[d + 3] = if checkerboard_bg { 255 } else { a as u8 };
            }
        }
    }
            out
}

/// Encode interleaved stereo `f32` PCM (`-1.0..=1.0`) into standard 16-bit signed PCM RIFF WAVE.
fn encode_wav_pcm16_stereo(samples_f32: &[f32], sample_rate: u32) -> Vec<u8> {
    let sr = sample_rate.max(8_000);
    // Guarantee at least 0.1s of valid WAV data so browser AudioContext.decodeAudioData always succeeds
    let min_samples = (sr as usize / 10) * 2;
    let total_samples = samples_f32.len().max(min_samples);
    let data_bytes = (total_samples * 2) as u32;
    let riff_size = 36u32.saturating_add(data_bytes);

    let mut out = Vec::with_capacity(44 + total_samples * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    out.extend_from_slice(&2u16.to_le_bytes()); // Stereo
    out.extend_from_slice(&sr.to_le_bytes());
    out.extend_from_slice(&(sr * 4).to_le_bytes()); // Byte rate = sr * 2ch * 2bytes
    out.extend_from_slice(&4u16.to_le_bytes()); // Block align
    out.extend_from_slice(&16u16.to_le_bytes()); // Bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());

    for i in 0..total_samples {
        let s = samples_f32.get(i).copied().unwrap_or(0.0).clamp(-1.0, 1.0);
        let v = (s * 32767.0).round() as i16;
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

/// Upsert an effect node into a clip's `EffectDag` while preserving all other nodes
/// and rebuilding clean serial edges `source -> n0 -> n1 -> ... -> output`.
fn upsert_fx_node(
    mut dag: aethercut_ir::EffectDag,
    node_id: &str,
    op: aethercut_ir::EffectOp,
    params: serde_json::Value,
    insert_at_front: bool,
) -> aethercut_ir::EffectDag {
    if let Some(existing) = dag.nodes.iter_mut().find(|n| n.id == node_id || n.op == op) {
        existing.enabled = true;
        existing.params = params;
    } else {
        let node = aethercut_ir::EffectNode {
            id: node_id.to_string(),
            op,
            enabled: true,
            params,
        };
        if insert_at_front {
            dag.nodes.insert(0, node);
        } else {
            dag.nodes.push(node);
        }
    }
    rebuild_serial_dag_edges(&mut dag);
    dag
}

fn rebuild_serial_dag_edges(dag: &mut aethercut_ir::EffectDag) {
    dag.edges.clear();
    if dag.nodes.is_empty() {
        return;
    }
    let mut prev = "source".to_string();
    for node in &dag.nodes {
        dag.edges.push(aethercut_ir::EffectEdge {
            from: prev,
            to: node.id.clone(),
        });
        prev = node.id.clone();
    }
    dag.edges.push(aethercut_ir::EffectEdge {
        from: prev,
        to: "output".to_string(),
    });
}

fn sanitize_id_segment(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "asset".to_string()
    } else {
        cleaned
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportPresetOptions {
    pub target_width: Option<u32>,
    pub target_height: Option<u32>,
    pub target_fps: Option<FrameRate>,
    pub reframe_mode: String,
}

impl Default for ExportPresetOptions {
    fn default() -> Self {
        Self {
            target_width: None,
            target_height: None,
            target_fps: None,
            reframe_mode: "cover".into(),
        }
    }
}

/// Clone and adapt a `ProjectDocument` snapshot for a custom export resolution / aspect ratio
/// using uniform canvas-to-canvas reframing (`cover` / `fit` / `stretch`) matching `transform_blend.wgsl`.
/// Graphics overlays (`ColorBranch::Graphics`, `GraphicsNative`, `GraphicsWeb`) automatically use `fit`
/// during `cover` aspect changes so lower-thirds and Karaoke captions never crop off-screen!
pub fn reframe_doc_for_export(
    doc: &ProjectDocument,
    target_width: u32,
    target_height: u32,
    target_fps: FrameRate,
    reframe_mode: &str,
) -> anyhow::Result<ProjectDocument> {
    if !(16..=4096).contains(&target_width)
        || !(16..=4096).contains(&target_height)
        || !target_width.is_multiple_of(2)
        || !target_height.is_multiple_of(2)
    {
        anyhow::bail!(
            "Export-Auflösung muss gerade und zwischen 16 und 4096 px liegen (erhalten: {target_width}x{target_height})."
        );
    }
    if target_fps.num == 0 || target_fps.den == 0 {
        anyhow::bail!("Ungültige Export-Framerate.");
    }
    let fps_f = target_fps.as_f64();
    if !fps_f.is_finite() || !(1.0..=240.0).contains(&fps_f) {
        anyhow::bail!(
            "Export-Framerate muss zwischen 1 und 240 fps liegen (erhalten: {fps_f:.2})."
        );
    }

    let mut out = doc.clone();
    let orig_w = doc.canvas.width.max(1) as f32;
    let orig_h = doc.canvas.height.max(1) as f32;
    let dst_w = target_width as f32;
    let dst_h = target_height as f32;

    out.canvas.width = target_width;
    out.canvas.height = target_height;
    out.canvas.fps = target_fps;

    if target_width == doc.canvas.width && target_height == doc.canvas.height {
        return Ok(out);
    }

    let mode = reframe_mode.trim().to_ascii_lowercase();
    let rx = dst_w / orig_w;
    let ry = dst_h / orig_h;
    let k_fit = rx.min(ry);
    let k_cover = rx.max(ry);

    for track in &mut out.tracks {
        if matches!(track.kind, aethercut_ir::TrackKind::Audio) {
            continue;
        }
        let is_gfx_track = matches!(
            track.kind,
            aethercut_ir::TrackKind::GraphicsNative | aethercut_ir::TrackKind::GraphicsWeb
        );
        for clip in &mut track.clips {
            let is_gfx_asset = out
                .assets
                .get(&clip.asset_id)
                .is_some_and(|a| matches!(a.color_branch, ColorBranch::Graphics));

            if mode == "stretch" {
                transform_anim_vec2(&mut clip.transform.position, rx, ry, 0.0, 0.0);
                continue;
            }

            // Keep captions / lower-thirds fully visible inside 9:16 exports!
            let k = if mode == "fit" || is_gfx_track || is_gfx_asset {
                k_fit
            } else {
                k_cover
            };
            let sx_mul = (k * orig_w) / dst_w;
            let sy_mul = (k * orig_h) / dst_h;
            let anchor = clip.transform.anchor;
            let dx = (k * orig_w - dst_w) * (anchor[0] - 0.5);
            let dy = (k * orig_h - dst_h) * (anchor[1] - 0.5);

            transform_anim_vec2(&mut clip.transform.scale, sx_mul, sy_mul, 0.0, 0.0);
            transform_anim_vec2(&mut clip.transform.position, k, k, dx, dy);
        }
    }

    Ok(out)
}

fn transform_anim_vec2(anim: &mut Animatable<[f32; 2]>, mx: f32, my: f32, bx: f32, by: f32) {
    match anim {
        Animatable::Static(v) => {
            v[0] = v[0] * mx + bx;
            v[1] = v[1] * my + by;
        }
        Animatable::Keyframed { keyframes } => {
            for kf in keyframes {
                kf.value[0] = kf.value[0] * mx + bx;
                kf.value[1] = kf.value[1] * my + by;
            }
        }
    }
}
