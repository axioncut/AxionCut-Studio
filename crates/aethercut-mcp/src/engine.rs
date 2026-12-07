//! Core stateful AetherCut Engine orchestrating IR, VFR I/O, GPU Compositor, Audio Mixer,
//! Inspection (Frame & Contact Sheet), and Async Export Jobs.

use aethercut_audio::{AudioMixReport, SourceAudio, render_timeline_audio, resample_stereo_f32};
use aethercut_gpu::{
    BenchmarkResult, ColorScopesReport, GpuAdapterInfo, GpuCompositor, GpuContext, VramArbiter,
    build_contact_sheet, compute_color_scopes, encode_png, encode_qoi, render_timeline_frame,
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
    IngestDb, ImportedSlideDeck, RetakeGroup, ReviewComment, SyncResult,
    build_cut_by_transcript_ops, build_remove_silences_ops, detect_retakes, import_pdf_slides,
    sync_audio_files,
};
use aethercut_io::{
    DecoderPool, ExportConfig, FrameIndexStore, Mp4Exporter, SelectedEncoders,
    decode_audio_pcm_f32, probe_and_index, probe_available_encoders,
};
use aethercut_ir::{
    CanvasSpec, ColorBranch, FrameRate, IrOp, IrStore, IrTransaction, ProjectDocument, Tick,
    format_timecode, load_project, save_atomic,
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
    index_store: Mutex<FrameIndexStore>,
    ingest_db: Mutex<IngestDb>,
    model_manager: ModelManager,
    decoder_pool: Mutex<DecoderPool>,
    video_streams: Mutex<HashMap<String, i32>>,
    compositor: Arc<GpuCompositor>,
    keyer: Arc<GpuChromaKeyer>,
    cached_bench: Mutex<Option<BenchmarkResult>>,
    jobs: Arc<Mutex<HashMap<String, ExportJobInfo>>>,
    cancel_flags: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
}

impl AetherEngine {
    /// Create a new engine backed by a high-performance GPU (`wgpu`) and SQLite VFR/Ingest DB.
    pub fn new(index_db_path: Option<&Path>) -> anyhow::Result<Self> {
        let gpu_ctx = GpuContext::new_high_performance(VramArbiter::DEFAULT_BUDGET_BYTES)?;
        let keyer = Arc::new(GpuChromaKeyer::new(&gpu_ctx));
        let compositor = Arc::new(GpuCompositor::new(gpu_ctx));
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
            index_store: Mutex::new(index_store),
            ingest_db: Mutex::new(ingest_db),
            model_manager: ModelManager::new("third_party/models", true),
            decoder_pool: Mutex::new(DecoderPool::new(4)),
            video_streams: Mutex::new(HashMap::new()),
            compositor,
            keyer,
            cached_bench: Mutex::new(None),
            jobs: Arc::new(Mutex::new(HashMap::new())),
            cancel_flags: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    pub fn system_capabilities(&self) -> anyhow::Result<SystemCapabilities> {
        let mut bench_guard = self.cached_bench.lock().unwrap();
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
        let mut canvas = CanvasSpec::default();
        canvas.width = width;
        canvas.height = height;
        canvas.fps = fps;
        let doc = ProjectDocument::new(name, canvas);
        let summary = doc.compact_summary();
        if let Some(ref p) = save_path {
            save_atomic(&doc, p)?;
        }
        *self.store.lock().unwrap() = IrStore::new(doc);
        *self.project_path.lock().unwrap() = save_path;
        Ok(summary)
    }

    pub fn project_open(&self, path: PathBuf) -> anyhow::Result<serde_json::Value> {
        let doc = load_project(&path)?;
        // Re-index all existing video assets into the SQLite VFR store
        {
            let mut idx = self.index_store.lock().unwrap();
            let mut vs_map = self.video_streams.lock().unwrap();
            for asset in doc.assets.values() {
                if Path::new(&asset.path).exists() {
                    if let Ok(probed) =
                        probe_and_index(&asset.path, &asset.id, asset.color_branch, &mut idx)
                    {
                        if let Some(v_idx) = probed.video_stream_idx {
                            vs_map.insert(probed.asset.sha256, v_idx);
                        }
                    }
                }
            }
        }
        let summary = doc.compact_summary();
        *self.store.lock().unwrap() = IrStore::new(doc);
        *self.project_path.lock().unwrap() = Some(path);
        Ok(summary)
    }

    pub fn project_get_summary(&self) -> serde_json::Value {
        self.store.lock().unwrap().snapshot_cow().compact_summary()
    }

    pub fn project_snapshot(&self) -> Arc<ProjectDocument> {
        self.store.lock().unwrap().snapshot_cow()
    }

    pub fn project_apply_patch(
        &self,
        tx: IrTransaction,
        dry_run: bool,
    ) -> anyhow::Result<serde_json::Value> {
        let mut store = self.store.lock().unwrap();
        if dry_run {
            let draft = store.dry_run(&tx)?;
            return Ok(serde_json::json!({
                "dry_run": true,
                "would_advance_to_revision": draft.revision_id,
                "summary": draft.compact_summary()
            }));
        }
        let committed = store.apply_transaction(tx)?;
        if let Some(ref p) = *self.project_path.lock().unwrap() {
            save_atomic(&committed, p)?;
        }
        Ok(committed.compact_summary())
    }

    pub fn project_undo(&self) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap().undo()?;
        if let Some(ref p) = *self.project_path.lock().unwrap() {
            save_atomic(&doc, p)?;
        }
        Ok(doc.compact_summary())
    }

    pub fn project_redo(&self) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap().redo()?;
        if let Some(ref p) = *self.project_path.lock().unwrap() {
            save_atomic(&doc, p)?;
        }
        Ok(doc.compact_summary())
    }

    pub fn project_create_branch(&self, name: &str) -> anyhow::Result<serde_json::Value> {
        let mut store = self.store.lock().unwrap();
        store.create_branch(name)?;
        Ok(serde_json::json!({
            "active_branch": store.active_branch(),
            "branches": store.list_branches()
        }))
    }

    pub fn project_checkout_branch(&self, name: &str) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap().checkout_branch(name)?;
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
            let mut idx = self.index_store.lock().unwrap();
            probe_and_index(path, asset_id, color_branch, &mut idx)?
        };
        if let Some(v_idx) = probed.video_stream_idx {
            self.video_streams
                .lock()
                .unwrap()
                .insert(probed.asset.sha256.clone(), v_idx);
        }
        let rev = self.store.lock().unwrap().snapshot_cow().revision_id;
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

    /// Render a single frame at `tick` on the GPU and write lossless QOI (< 25 ms) or PNG.
    pub fn inspect_render_frame(
        &self,
        tick: Tick,
        format: &str,
        out_path: &Path,
    ) -> anyhow::Result<FrameInspectResult> {
        let t0 = Instant::now();
        let doc = self.store.lock().unwrap().snapshot_cow();
        let rgba = {
            let mut pool = self.decoder_pool.lock().unwrap();
            let idx = self.index_store.lock().unwrap();
            let vs = self.video_streams.lock().unwrap();
            render_timeline_frame(&doc, tick, &self.compositor, &mut pool, &idx, &vs)?
        };

        let bytes = match format {
            "qoi" => encode_qoi(doc.canvas.width, doc.canvas.height, &rgba)?,
            _ => encode_png(doc.canvas.width, doc.canvas.height, &rgba)?,
        };
        if let Some(parent) = out_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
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
        let doc = self.store.lock().unwrap().snapshot_cow();
        let count = (cols.max(1) * rows.max(1)) as usize;
        let span = (end_tick - start_tick).max(0);

        let mut tiles = Vec::with_capacity(count);
        {
            let mut pool = self.decoder_pool.lock().unwrap();
            let idx = self.index_store.lock().unwrap();
            let vs = self.video_streams.lock().unwrap();
            for i in 0..count {
                let tick = if count <= 1 {
                    start_tick
                } else {
                    start_tick + ((span as i128 * i as i128) / (count as i128 - 1)) as Tick
                };
                let rgba = render_timeline_frame(&doc, tick, &self.compositor, &mut pool, &idx, &vs)?;
                let tc = format_timecode(tick, doc.canvas.fps);
                tiles.push((tc, doc.canvas.width, doc.canvas.height, rgba));
            }
        }

        let (cw, ch, sheet_rgba) = build_contact_sheet(&tiles, cols, rows, 320, 180);
        let png_bytes = encode_png(cw, ch, &sheet_rgba)?;
        if let Some(parent) = out_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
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
        let doc = self.store.lock().unwrap().snapshot_cow();
        let job_id = Uuid::new_v4().to_string();

        let total_ticks = doc.total_duration_ticks();
        let tpf = doc.canvas.fps.ticks_per_frame()?;
        let total_frames = ((total_ticks + tpf - 1) / tpf).max(1) as u64;

        // Decode audio sources for all referenced assets that have audio
        let mut audio_sources: HashMap<String, SourceAudio> = HashMap::new();
        for (aid, asset) in &doc.assets {
            if asset.audio_sample_rate.is_some() {
                if let Ok(buf) = decode_audio_pcm_f32(&asset.path) {
                    audio_sources.insert(
                        aid.clone(),
                        SourceAudio {
                            sample_rate: buf.sample_rate,
                            stereo_f32: buf.samples,
                        },
                    );
                }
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

        {
            let mut pool = self.decoder_pool.lock().unwrap();
            let idx = self.index_store.lock().unwrap();
            let vs = self.video_streams.lock().unwrap();
            for f in 0..total_frames {
                let tick = doc.canvas.fps.frame_to_ticks(f as i64)?;
                let rgba =
                    render_timeline_frame(&doc, tick, &self.compositor, &mut pool, &idx, &vs)?;
                exporter.write_video_rgba8(&rgba)?;
            }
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
        self.jobs.lock().unwrap().insert(job_id, info.clone());
        Ok(info)
    }

    pub fn job_status(&self, job_id: &str) -> Option<ExportJobInfo> {
        self.jobs.lock().unwrap().get(job_id).cloned()
    }

    pub fn job_cancel(&self, job_id: &str) -> bool {
        if let Some(flag) = self.cancel_flags.lock().unwrap().get(job_id) {
            flag.store(true, Ordering::SeqCst);
            return true;
        }
        false
    }

    pub fn list_branches(&self) -> (String, Vec<(String, u64)>) {
        let store = self.store.lock().unwrap();
        (store.active_branch().to_string(), store.list_branches())
    }

    /// Render a single frame on GPU directly into lossless QOI bytes (for Web-Inspector WS/HTTP).
    pub fn render_frame_qoi_bytes(&self, tick: Tick) -> anyhow::Result<(u32, u32, Vec<u8>)> {
        let doc = self.store.lock().unwrap().snapshot_cow();
        let rgba = {
            let mut pool = self.decoder_pool.lock().unwrap();
            let idx = self.index_store.lock().unwrap();
            let vs = self.video_streams.lock().unwrap();
            render_timeline_frame(&doc, tick, &self.compositor, &mut pool, &idx, &vs)?
        };
        let qoi = encode_qoi(doc.canvas.width, doc.canvas.height, &rgba)?;
        Ok((doc.canvas.width, doc.canvas.height, qoi))
    }

    /// Phase 2: Multi-stream VAD + GCC-PHAT + RANSAC audio sync between two registered assets.
    pub fn media_sync_streams(
        &self,
        ref_asset_id: &str,
        target_asset_id: &str,
    ) -> anyhow::Result<SyncResult> {
        let doc = self.store.lock().unwrap().snapshot_cow();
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

    /// Phase 2: VRAM-sequenced STT / VAD-fallback transcription stored in SQLite IngestDb.
    pub fn media_transcribe(&self, asset_id: &str, language: &str) -> anyhow::Result<Transcript> {
        let doc = self.store.lock().unwrap().snapshot_cow();
        let asset = doc
            .assets
            .get(asset_id)
            .ok_or_else(|| anyhow::anyhow!("unknown asset_id: {asset_id}"))?;
        let audio = decode_audio_pcm_f32(&asset.path)?;
        let audio_16k = resample_stereo_f32(&audio.samples, audio.sample_rate, 16_000, 0.0)?;
        let mono_16k = stereo_to_mono(&audio_16k);

        let provider = VadSegmentFallbackProvider;
        let tr = run_vram_sequenced_stt(
            &provider,
            &self.model_manager,
            &self.compositor.ctx.arbiter,
            asset_id,
            language,
            &mono_16k,
        )?;
        self.ingest_db.lock().unwrap().save_transcript(&tr)?;
        Ok(tr)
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
            .unwrap()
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
        let rev = self.store.lock().unwrap().snapshot_cow().revision_id;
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
    pub fn timeline_remove_silences(
        &self,
        track_id: &str,
        asset_id: &str,
        pad_ms: i64,
        micro_punch_in: bool,
    ) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap().snapshot_cow();
        let asset = doc
            .assets
            .get(asset_id)
            .ok_or_else(|| anyhow::anyhow!("unknown asset_id: {asset_id}"))?;
        let audio = decode_audio_pcm_f32(&asset.path)?;
        let mono = stereo_to_mono(&audio.samples);
        let active = AdaptiveEnergyVad::default().detect_activity(&mono, audio.sample_rate);
        let ops = build_remove_silences_ops(track_id, asset_id, &active, pad_ms, micro_punch_in);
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
            .unwrap()
            .load_transcript(asset_id)?
            .ok_or_else(|| anyhow::anyhow!("no transcript stored for '{asset_id}'"))?;
        let drops: std::collections::HashSet<String> = drop_segment_ids.iter().cloned().collect();
        let ops = build_cut_by_transcript_ops(track_id, asset_id, &tr, &drops, pad_ms, micro_punch_in);
        let rev = self.store.lock().unwrap().snapshot_cow().revision_id;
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
        Ok(self.ingest_db.lock().unwrap().list_comments(only_open)?)
    }

    pub fn review_resolve_comment(&self, comment_id: &str) -> anyhow::Result<bool> {
        Ok(self.ingest_db.lock().unwrap().resolve_comment(comment_id)?)
    }

    /// Phase 3: Auto-scan greenscreen border strips for initial key color & IBK decision.
    pub fn media_scan_greenscreen(
        &self,
        asset_id: &str,
        tick: Tick,
    ) -> anyhow::Result<GreenscreenScanResult> {
        let doc = self.store.lock().unwrap().snapshot_cow();
        let asset = doc
            .assets
            .get(asset_id)
            .ok_or_else(|| anyhow::anyhow!("unknown asset_id: {asset_id}"))?;
        let frame = {
            let mut pool = self.decoder_pool.lock().unwrap();
            let idx = self.index_store.lock().unwrap();
            let vs = self.video_streams.lock().unwrap();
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
        let doc = self.store.lock().unwrap().snapshot_cow();
        let fg_asset = doc
            .assets
            .get(fg_asset_id)
            .ok_or_else(|| anyhow::anyhow!("unknown fg_asset_id: {fg_asset_id}"))?;

        let fg_frame = {
            let mut pool = self.decoder_pool.lock().unwrap();
            let idx = self.index_store.lock().unwrap();
            let vs = self.video_streams.lock().unwrap();
            let v_idx = vs.get(&fg_asset.sha256).copied().unwrap_or(0);
            pool.decode_video_at(&fg_asset.path, &fg_asset.sha256, v_idx, tick, &idx)?
        };

        let bg_rgba = if let Some(bg_id) = bg_asset_id {
            if let Some(bg_asset) = doc.assets.get(bg_id) {
                let mut pool = self.decoder_pool.lock().unwrap();
                let idx = self.index_store.lock().unwrap();
                let vs = self.video_streams.lock().unwrap();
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
            if let Some(parent) = p.parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent)?;
                }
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

    /// Phase 3: Write `GpuChromaKey` node into clip's effect DAG atomically.
    pub fn fx_set_chroma_key(
        &self,
        clip_id: &str,
        params: &ChromaKeyParams,
    ) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap().snapshot_cow();
        let dag = aethercut_ir::EffectDag {
            nodes: vec![aethercut_ir::EffectNode {
                id: "chroma_key".into(),
                op: aethercut_ir::EffectOp::GpuChromaKey,
                enabled: true,
                params: serde_json::to_value(params)?,
            }],
            edges: vec![
                aethercut_ir::EffectEdge {
                    from: "source".into(),
                    to: "chroma_key".into(),
                },
                aethercut_ir::EffectEdge {
                    from: "chroma_key".into(),
                    to: "output".into(),
                },
            ],
        };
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

    /// Phase 3: Apply Presenter Auto-Placement preset computed from GPU AlphaBoundingBox.
    pub fn fx_set_presenter_layout(
        &self,
        clip_id: &str,
        preset: PresenterLayoutPreset,
        bbox: AlphaBoundingBox,
    ) -> anyhow::Result<serde_json::Value> {
        let doc = self.store.lock().unwrap().snapshot_cow();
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
        let doc = self.store.lock().unwrap().snapshot_cow();
        let rgba = {
            let mut pool = self.decoder_pool.lock().unwrap();
            let idx = self.index_store.lock().unwrap();
            let vs = self.video_streams.lock().unwrap();
            render_timeline_frame(&doc, tick, &self.compositor, &mut pool, &idx, &vs)?
        };
        Ok(compute_color_scopes(&rgba))
    }

    /// Phase 3: Run deterministic Video Linter across timeline, assets, anchors & pacing.
    pub fn inspect_lint_project(&self, extra_ctx: Option<LintContext>) -> LintReport {
        let doc = self.store.lock().unwrap().snapshot_cow();
        let ctx = extra_ctx.unwrap_or_default();
        lint_project(&doc, &ctx)
    }
}
