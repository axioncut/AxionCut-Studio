//! Core stateful AetherCut Engine orchestrating IR, VFR I/O, GPU Compositor, Audio Mixer,
//! Inspection (Frame & Contact Sheet), and Async Export Jobs.

use aethercut_audio::{AudioMixReport, SourceAudio, render_timeline_audio};
use aethercut_gpu::{
    BenchmarkResult, GpuAdapterInfo, GpuCompositor, GpuContext, VramArbiter, build_contact_sheet,
    encode_png, encode_qoi, render_timeline_frame,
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
    decoder_pool: Mutex<DecoderPool>,
    video_streams: Mutex<HashMap<String, i32>>,
    compositor: Arc<GpuCompositor>,
    cached_bench: Mutex<Option<BenchmarkResult>>,
    jobs: Arc<Mutex<HashMap<String, ExportJobInfo>>>,
    cancel_flags: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
}

impl AetherEngine {
    /// Create a new engine backed by a high-performance GPU (`wgpu`) and SQLite VFR index.
    pub fn new(index_db_path: Option<&Path>) -> anyhow::Result<Self> {
        let gpu_ctx = GpuContext::new_high_performance(VramArbiter::DEFAULT_BUDGET_BYTES)?;
        let compositor = Arc::new(GpuCompositor::new(gpu_ctx));
        let index_store = match index_db_path {
            Some(p) => FrameIndexStore::open(p)?,
            None => FrameIndexStore::open_in_memory()?,
        };
        let initial_doc = ProjectDocument::new("Untitled", CanvasSpec::default());
        Ok(Self {
            store: Mutex::new(IrStore::new(initial_doc)),
            project_path: Mutex::new(None),
            index_store: Mutex::new(index_store),
            decoder_pool: Mutex::new(DecoderPool::new(4)),
            video_streams: Mutex::new(HashMap::new()),
            compositor,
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
}
