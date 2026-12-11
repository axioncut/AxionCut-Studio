//! AetherCut MCP Server & Engine Orchestrator.

pub mod engine;
pub mod server;

pub use engine::{
    AetherEngine, ExportJobInfo, ExportPresetOptions, FrameInspectResult, JobState,
    SystemCapabilities, reframe_doc_for_export,
};
pub use server::{dispatch_tool, run_stdio_server, tool_catalog};

#[cfg(test)]
mod gate1_e2e_test {
    use super::*;
    use aethercut_io::{FrameIndexStore, probe_and_index};
    use aethercut_ir::{
        Clip, ClipAudioSpec, ColorBranch, IrOp, IrTransaction, TICKS_PER_MS,
        TrackKind, TransitionKind, TransitionSpec,
    };
    use serde_json::json;
    use std::path::PathBuf;

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("tests")
            .join("fixtures")
            .join(name)
    }

    /// PHASE 1 GATE 1 END-TO-END ACCEPTANCE TEST:
    /// Exercises the full MCP tool pipeline on the local GTX 1660 Ti:
    /// 1. `system.capabilities` (GPU + encoder probe + 10-frame 1080p micro-benchmark)
    /// 2. `project.create` (640x360 @ 30fps for fast CI execution)
    /// 3. `media.import` on BOTH `vfr_screencast.mkv` (VFR!) and `greenscreen_synthetic.mp4`
    /// 4. `project.apply_patch` placing clips with J-Cut (250 ms) & Cross-Dissolve (500 ms)
    /// 5. `inspect.render_frame` (QOI) & `inspect.render_contact_sheet` (4x3 PNG with timecodes)
    /// 6. `render.export_video` -> Rec.709 (1-1-1) MP4 with 48 kHz click-free mixed audio
    /// 7. Re-probe output MP4 and verify color tags, resolution, duration, and audio presence!
    #[test]
    fn gate1_full_mcp_vfr_cut_jcut_dissolve_gpu_export_e2e() {
        let vfr_path = fixture("vfr_screencast.mkv");
        let gs_path = fixture("greenscreen_synthetic.mp4");
        if !vfr_path.exists() || !gs_path.exists() {
            return;
        }

        let work_dir = std::env::temp_dir().join("aethercut_gate1_e2e");
        let _ = std::fs::remove_dir_all(&work_dir);
        std::fs::create_dir_all(&work_dir).unwrap();

        let engine = AetherEngine::new(Some(&work_dir.join("vfr_index.sqlite"))).unwrap();

        // 1. Capabilities + 10-frame 1080p GPU micro-benchmark
        let caps = dispatch_tool(&engine, "system.capabilities", json!({})).unwrap();
        println!(
            "[Gate1] GPU={} | Enc={} | 1080p bench={:.1} fps",
            caps["gpu"]["name"],
            caps["encoders_1080p30"]["video_encoder"],
            caps["microbenchmark_1080p"]["estimated_fps"].as_f64().unwrap_or(0.0)
        );

        // 2. Create project
        let proj_file = work_dir.join("gate1_project.json");
        dispatch_tool(
            &engine,
            "project.create",
            json!({
                "name": "Gate1 Demo",
                "width": 640,
                "height": 360,
                "fps_num": 30,
                "fps_den": 1,
                "save_path": proj_file.to_string_lossy()
            }),
        )
        .unwrap();

        // 3. Import VFR Screencast + Greenscreen Clip
        let imp_vfr = dispatch_tool(
            &engine,
            "media.import",
            json!({
                "path": vfr_path.to_string_lossy(),
                "asset_id": "a_vfr",
                "color_branch": "graphics"
            }),
        )
        .unwrap();
        assert_eq!(imp_vfr["probed"]["asset"]["is_vfr"], true);

        let imp_gs = dispatch_tool(
            &engine,
            "media.import",
            json!({
                "path": gs_path.to_string_lossy(),
                "asset_id": "a_gs",
                "color_branch": "camera"
            }),
        )
        .unwrap();
        let rev = imp_gs["project_revision"].as_u64().unwrap();

        // 4. Transactional Edit: Track + 2 Clips (1.5s VFR -> 1.5s GS) + J-Cut + Cross-Dissolve
        let tx = IrTransaction {
            base_revision_id: rev,
            reason: "gate1 assemble timeline".into(),
            ops: vec![
                IrOp::AddTrack {
                    id: "v1".into(),
                    name: "Main".into(),
                    kind: TrackKind::Video,
                },
                IrOp::PlaceClip {
                    track_id: "v1".into(),
                    clip: Box::new(Clip {
                        id: "c_vfr".into(),
                        asset_id: "a_vfr".into(),
                        timeline_start: 0,
                        duration: 1500 * TICKS_PER_MS,
                        source_in: 500 * TICKS_PER_MS,
                        speed: Default::default(),
                        transform: Default::default(),
                        blend_mode: Default::default(),
                        fx_graph: Default::default(),
                        audio: ClipAudioSpec::default(),
                        transition_in: None,
                        transition_out: Some(TransitionSpec {
                            kind: TransitionKind::CrossDissolve,
                            duration_ticks: 300 * TICKS_PER_MS,
                        }),
                        trigger_anchor: None,
                    }),
                },
                IrOp::PlaceClip {
                    track_id: "v1".into(),
                    clip: Box::new(Clip {
                        id: "c_gs".into(),
                        asset_id: "a_gs".into(),
                        timeline_start: 1500 * TICKS_PER_MS,
                        duration: 1500 * TICKS_PER_MS,
                        source_in: 500 * TICKS_PER_MS,
                        speed: Default::default(),
                        transform: Default::default(),
                        blend_mode: Default::default(),
                        fx_graph: Default::default(),
                        audio: ClipAudioSpec::default(),
                        transition_in: Some(TransitionSpec {
                            kind: TransitionKind::CrossDissolve,
                            duration_ticks: 300 * TICKS_PER_MS,
                        }),
                        transition_out: None,
                        trigger_anchor: None,
                    }),
                },
                IrOp::ApplyJCut {
                    clip_id: "c_gs".into(),
                    pre_roll_ticks: 250 * TICKS_PER_MS,
                },
            ],
        };
        dispatch_tool(
            &engine,
            "project.apply_patch",
            json!({ "transaction": tx, "dry_run": false }),
        )
        .unwrap();

        // 5. Inspect single frame (QOI) & 4x3 Contact Sheet (PNG)
        let qoi_path = work_dir.join("frame_mid.qoi");
        let frame_res = dispatch_tool(
            &engine,
            "inspect.render_frame",
            json!({ "tick": 1600 * TICKS_PER_MS, "format": "qoi", "out_path": qoi_path.to_string_lossy() }),
        )
        .unwrap();
        assert!(qoi_path.exists());
        println!(
            "[Gate1] QOI frame rendered in {:.1} ms ({} bytes)",
            frame_res["render_ms"].as_f64().unwrap_or(0.0),
            frame_res["byte_size"]
        );

        let sheet_path = work_dir.join("contact_sheet.png");
        let sheet_res = dispatch_tool(
            &engine,
            "inspect.render_contact_sheet",
            json!({
                "start_tick": 0,
                "end_tick": 2900 * TICKS_PER_MS,
                "cols": 4,
                "rows": 3,
                "out_path": sheet_path.to_string_lossy()
            }),
        )
        .unwrap();
        assert!(sheet_path.exists());
        assert_eq!(sheet_res["width"], 1280);
        assert_eq!(sheet_res["height"], 540);

        // 6. Export full 3-second Rec.709 MP4 with mixed 48 kHz audio
        let out_mp4 = work_dir.join("gate1_output.mp4");
        let exp_res = dispatch_tool(
            &engine,
            "render.export_video",
            json!({ "out_path": out_mp4.to_string_lossy() }),
        )
        .unwrap();
        assert_eq!(exp_res["state"], "completed");
        assert_eq!(exp_res["progress_frames"], 90);
        assert!(out_mp4.exists());
        println!(
            "[Gate1] Exported 90 frames (3.0s) in {:.1} ms | audio clipped={}",
            exp_res["elapsed_ms"].as_f64().unwrap_or(0.0),
            exp_res["audio_report"]["clipped_samples"]
        );

        // 7. Re-probe exported MP4 -> verify Rec.709 (1-1-1) & audio stream
        let mut verify_idx = FrameIndexStore::open_in_memory().unwrap();
        let out_probed = probe_and_index(&out_mp4, "verify", ColorBranch::Camera, &mut verify_idx).unwrap();
        assert_eq!(out_probed.asset.width, Some(640));
        assert_eq!(out_probed.asset.height, Some(360));
        assert!(out_probed.asset.duration_ticks >= 2800 * TICKS_PER_MS);
        assert_eq!(out_probed.asset.audio_sample_rate, Some(48_000));
        let ci = out_probed.color_info.expect("color info present");
        assert!(ci.primaries.contains("BT709"));
        assert!(ci.transfer.contains("BT709"));
        assert!(ci.space.contains("BT709"));
        assert!(!ci.is_full_range);

        let _ = std::fs::remove_dir_all(&work_dir);
    }

    /// PHASE 3 GATE 3 END-TO-END ACCEPTANCE TEST:
    /// Exercises the complete autonomous agent Greenscreen + Slides + Scopes + Linter loop via MCP:
    /// 1. `project.create` (1920x1080 @ 30fps)
    /// 2. `media.import` on `greenscreen_synthetic.mp4` + `media.import_slides` on `demo_slides.pdf`
    /// 3. `media.scan_greenscreen` -> automatic border pre-scan & IBK recommendation
    /// 4. `inspect.chroma_diagnostic` (4-Up QOI + deterministic u32 QA metrics + AlphaBoundingBox)
    /// 5. `project.apply_patch` assembling Slide Track (`v1`) + Presenter Track (`v2`)
    /// 6. `fx.set_chroma_key` + `fx.set_presenter_layout` (`pip_bottom_right` from GPU bbox)
    /// 7. `inspect.get_scopes` (LLM-readable JSON IRE/histogram/clipping report)
    /// 8. `inspect.lint_project` -> deterministic linter verifies 0 errors!
    #[test]
    fn gate3_chroma_prescan_diag_autoplace_scopes_lint_e2e() {
        let gs_path = fixture("greenscreen_synthetic.mp4");
        let pdf_path = fixture("demo_slides.pdf");
        if !gs_path.exists() || !pdf_path.exists() {
            return;
        }

        let work_dir = std::env::temp_dir().join("aethercut_gate3_e2e");
        let _ = std::fs::remove_dir_all(&work_dir);
        std::fs::create_dir_all(&work_dir).unwrap();

        let engine = AetherEngine::new(Some(&work_dir.join("vfr_index.sqlite"))).unwrap();

        // 1. Create 1080p30 project
        let proj_file = work_dir.join("gate3_project.json");
        dispatch_tool(
            &engine,
            "project.create",
            json!({
                "name": "Gate3 Greenscreen Explainer",
                "width": 1920,
                "height": 1080,
                "fps_num": 30,
                "fps_den": 1,
                "save_path": proj_file.to_string_lossy()
            }),
        )
        .unwrap();

        // 2. Import Greenscreen video & PDF Slide deck
        dispatch_tool(
            &engine,
            "media.import",
            json!({
                "path": gs_path.to_string_lossy(),
                "asset_id": "a_presenter",
                "color_branch": "camera"
            }),
        )
        .unwrap();

        let slides_dir = work_dir.join("slides");
        let slides_res = dispatch_tool(
            &engine,
            "media.import_slides",
            json!({
                "pdf_path": pdf_path.to_string_lossy(),
                "out_dir": slides_dir.to_string_lossy(),
                "deck_prefix": "deck1",
                "target_width": 1920
            }),
        )
        .unwrap();
        let slide_id = slides_res["assets"][0]["id"].as_str().unwrap().to_string();

        // 3. Auto Pre-Scan Greenscreen
        let scan = dispatch_tool(
            &engine,
            "media.scan_greenscreen",
            json!({ "asset_id": "a_presenter", "tick": 0 }),
        )
        .unwrap();
        assert_eq!(scan["detected_mode"], "green");
        assert_eq!(scan["recommend_ibk"], true);

        // 4. GPU 8-Pass Chroma Diagnostic (4-Up QOI + u32 metrics)
        let diag_qoi = work_dir.join("chroma_4up.qoi");
        let diag = dispatch_tool(
            &engine,
            "inspect.chroma_diagnostic",
            json!({
                "fg_asset_id": "a_presenter",
                "tick": 0,
                "params": scan["suggested_params"],
                "view_mode": "four_up_split",
                "out_path": diag_qoi.to_string_lossy()
            }),
        )
        .unwrap();
        assert!(diag_qoi.exists());
        let bg_noise = diag["metrics"]["bg_residual_alpha_pct"].as_f64().unwrap();
        let fg_holes = diag["metrics"]["fg_core_hole_pct"].as_f64().unwrap();
        let edge_spill = diag["metrics"]["edge_spill_score"].as_f64().unwrap();
        assert!(bg_noise < 0.5, "bg_noise too high: {bg_noise}");
        assert!(fg_holes < 0.1, "fg_holes too high: {fg_holes}");
        assert_eq!(diag["metrics"]["alpha_bbox"]["valid"], true);
        println!(
            "[Gate3] Chroma Diag PASS: bg_noise={bg_noise:.3}% | fg_holes={fg_holes:.3}% | edge_spill={edge_spill:.3} | 4-Up QOI={} KB",
            diag["qoi_bytes"].as_u64().unwrap_or(0) / 1024
        );

        // 5. Assemble Slide + Presenter tracks
        let summary = dispatch_tool(&engine, "project.get_summary", json!({})).unwrap();
        let rev = summary["revision_id"].as_u64().unwrap();
        let tx = IrTransaction {
            base_revision_id: rev,
            reason: "gate3 place slide + presenter".into(),
            ops: vec![
                IrOp::AddTrack {
                    id: "v1_slides".into(),
                    name: "Slides".into(),
                    kind: TrackKind::Video,
                },
                IrOp::AddTrack {
                    id: "v2_presenter".into(),
                    name: "Presenter".into(),
                    kind: TrackKind::Video,
                },
                IrOp::PlaceClip {
                    track_id: "v1_slides".into(),
                    clip: Box::new(Clip {
                        id: "c_slide_1".into(),
                        asset_id: slide_id,
                        timeline_start: 0,
                        duration: 3000 * TICKS_PER_MS,
                        source_in: 0,
                        speed: Default::default(),
                        transform: Default::default(),
                        blend_mode: Default::default(),
                        fx_graph: Default::default(),
                        audio: ClipAudioSpec::default(),
                        transition_in: None,
                        transition_out: None,
                        trigger_anchor: None,
                    }),
                },
                IrOp::PlaceClip {
                    track_id: "v2_presenter".into(),
                    clip: Box::new(Clip {
                        id: "c_presenter".into(),
                        asset_id: "a_presenter".into(),
                        timeline_start: 0,
                        duration: 3000 * TICKS_PER_MS,
                        source_in: 0,
                        speed: Default::default(),
                        transform: Default::default(),
                        blend_mode: Default::default(),
                        fx_graph: Default::default(),
                        audio: ClipAudioSpec::default(),
                        transition_in: None,
                        transition_out: None,
                        trigger_anchor: None,
                    }),
                },
            ],
        };
        dispatch_tool(
            &engine,
            "project.apply_patch",
            json!({ "transaction": tx, "dry_run": false }),
        )
        .unwrap();

        // 6. Apply Chroma Key & Auto-Placement (`pip_bottom_right` from GPU AlphaBoundingBox)
        dispatch_tool(
            &engine,
            "fx.set_chroma_key",
            json!({ "clip_id": "c_presenter", "params": scan["suggested_params"] }),
        )
        .unwrap();

        dispatch_tool(
            &engine,
            "fx.set_presenter_layout",
            json!({
                "clip_id": "c_presenter",
                "preset": "pip_bottom_right",
                "bbox": diag["metrics"]["alpha_bbox"]
            }),
        )
        .unwrap();

        // 7. Compute LLM-readable Color Scopes
        let scopes = dispatch_tool(&engine, "inspect.get_scopes", json!({ "tick": 500 * TICKS_PER_MS })).unwrap();
        assert_eq!(scopes["luma_histogram_16"].as_array().unwrap().len(), 16);
        let avg_ire = scopes["avg_luma_ire"].as_f64().unwrap();
        assert!(avg_ire > 10.0, "rendered slide+presenter frame should not be black, got avg_luma_ire={avg_ire}");
        println!(
            "[Gate3] Scopes: avg_ire={:.1} | clip_hi={:.2}% | crush_blk={:.2}%",
            avg_ire,
            scopes["clipped_highlights_pct"].as_f64().unwrap_or(0.0),
            scopes["crushed_blacks_pct"].as_f64().unwrap_or(0.0)
        );

        // 8. Run Deterministic Video Linter -> 0 errors!
        let lint = dispatch_tool(&engine, "inspect.lint_project", json!({})).unwrap();
        assert_eq!(lint["passed"], true, "Gate3 lint should pass: {lint:?}");
        assert_eq!(lint["error_count"], 0);
        println!(
            "[Gate3] Linter PASS: errors={}, warnings={}, total_issues={}",
            lint["error_count"],
            lint["warning_count"],
            lint["issues"].as_array().map(|a| a.len()).unwrap_or(0)
        );

        let _ = std::fs::remove_dir_all(&work_dir);
    }

    /// PHASE 4 GATE 4 FINAL END-TO-END ACCEPTANCE TEST:
    /// Exercises the COMPLETE autonomous AI-agent explainer-video production workflow on GTX 1660 Ti:
    /// 1. Import Greenscreen + VFR Screencast + External Mic + Cam Audio + PDF Slide Deck
    /// 2. Audio Sync (`media.sync_streams`) + Greenscreen Auto-Scan & GPU 8-Pass Keyer Diag
    /// 3. Native Motion Graphics (`gfx.render_native_overlay`: Lower-Third + Callout)
    /// 4. Offline-Isolated Web Graphics (`gfx.render_web_template`: KaTeX + Code-Diff + Cache Hit)
    /// 5. Smart-Zoom ROI Keyframes (`fx.smart_zoom_roi`) on VFR Screencast
    /// 6. PII-OCR Scan -> Linter BLOCKS export (`PII_HUMAN_SIGNOFF_REQUIRED`) -> Human Signoff -> Linter PASSES!
    /// 7. Broadcast Audio Mastering (`audio.master_broadcast`: -16.0 ± 0.5 LUFS, True Peak ≤ -1.0 dBTP)
    /// 8. i18n Locale Variant (`en`) + SRT/WebVTT/Chapters Export + Portable Archive (`aethercut.lock`)
    /// 9. Final Hardware Rec.709 (1-1-1) MP4 Export + Verification!
    #[test]
    fn gate4_full_autonomous_explainer_video_e2e() {
        let gs_path = fixture("greenscreen_synthetic.mp4");
        let vfr_path = fixture("vfr_screencast.mkv");
        let cam_path = fixture("sync_cam.mp4");
        let mic_path = fixture("sync_ext_mic.wav");
        let pdf_path = fixture("demo_slides.pdf");
        if !gs_path.exists() || !vfr_path.exists() || !cam_path.exists() || !mic_path.exists() || !pdf_path.exists() {
            return;
        }

        let work_dir = std::env::temp_dir().join("aethercut_gate4_e2e");
        let _ = std::fs::remove_dir_all(&work_dir);
        std::fs::create_dir_all(&work_dir).unwrap();

        let engine = AetherEngine::new(Some(&work_dir.join("vfr_index.sqlite"))).unwrap();

        // 1. Create project (960x540 @ 30fps for fast E2E CI while exercising full GPU/audio pipeline)
        dispatch_tool(
            &engine,
            "project.create",
            json!({
                "name": "Gate4 Full Explainer",
                "width": 960,
                "height": 540,
                "fps_num": 30,
                "fps_den": 1,
                "save_path": work_dir.join("project.json").to_string_lossy()
            }),
        )
        .unwrap();

        for (aid, p, br) in [
            ("a_gs", &gs_path, "camera"),
            ("a_vfr", &vfr_path, "graphics"),
            ("a_cam", &cam_path, "camera"),
            ("a_mic", &mic_path, "camera"),
        ] {
            dispatch_tool(
                &engine,
                "media.import",
                json!({ "path": p.to_string_lossy(), "asset_id": aid, "color_branch": br }),
            )
            .unwrap();
        }
        let slides = dispatch_tool(
            &engine,
            "media.import_slides",
            json!({
                "pdf_path": pdf_path.to_string_lossy(),
                "out_dir": work_dir.join("slides").to_string_lossy(),
                "deck_prefix": "g4_slide",
                "target_width": 960
            }),
        )
        .unwrap();
        let slide_id = slides["assets"][0]["id"].as_str().unwrap().to_string();

        // 2. Auto-Sync + Greenscreen Pre-Scan + GPU 8-Pass Keyer Diag
        let sync = dispatch_tool(
            &engine,
            "media.sync_streams",
            json!({ "ref_asset_id": "a_cam", "target_asset_id": "a_mic" }),
        )
        .unwrap();
        assert!((sync["start_offset_sec"].as_f64().unwrap() - 1.370).abs() < 0.01);

        let scan = dispatch_tool(
            &engine,
            "media.scan_greenscreen",
            json!({ "asset_id": "a_gs", "tick": 0 }),
        )
        .unwrap();
        let diag = dispatch_tool(
            &engine,
            "inspect.chroma_diagnostic",
            json!({
                "fg_asset_id": "a_gs",
                "tick": 0,
                "params": scan["suggested_params"],
                "view_mode": "four_up_split"
            }),
        )
        .unwrap();
        assert!(diag["metrics"]["bg_residual_alpha_pct"].as_f64().unwrap() < 0.5);

        // 3. Native Motion Graphics (M11): Lower-Third PNG registered as Graphics asset
        let lt_path = work_dir.join("lower_third.png");
        let lt_res = dispatch_tool(
            &engine,
            "gfx.render_native_overlay",
            json!({
                "template": {
                    "kind": "lower_third",
                    "title": "Prof. Dr. Anna Beispiel",
                    "subtitle": "KI-gestützte Videoproduktion · Gate 4 Demo",
                    "accent_hex": "#3B82F6",
                    "progress": 1.0
                },
                "width": 960,
                "height": 540,
                "out_path": lt_path.to_string_lossy(),
                "register_asset_id": "a_lower_third"
            }),
        )
        .unwrap();
        assert!(lt_path.exists());
        assert_eq!(lt_res["cache_renders"], 1);

        // 4. Offline-Isolated Web Graphics (M12): KaTeX + Cache Hit verification
        let katex_path = work_dir.join("katex.png");
        let katex_spec = json!({
            "template": "katex_formula",
            "title": "EBU R128 Loudness",
            "latex": "L = -0.691 + 10 \\cdot \\log_{10}(\\sum_i G_i z_i)",
            "highlight_step": 0
        });
        let w1 = dispatch_tool(
            &engine,
            "gfx.render_web_template",
            json!({ "spec": katex_spec, "width": 960, "height": 540, "out_path": katex_path.to_string_lossy() }),
        )
        .unwrap();
        let w2 = dispatch_tool(
            &engine,
            "gfx.render_web_template",
            json!({ "spec": katex_spec, "width": 960, "height": 540, "out_path": katex_path.to_string_lossy() }),
        )
        .unwrap();
        assert_eq!(w1["from_cache"], false);
        assert_eq!(w2["from_cache"], true);

        // 5. Assemble multi-track Explainer Timeline (Slide + VFR Screencast + Presenter + Lower-Third)
        let rev = dispatch_tool(&engine, "project.get_summary", json!({}))
            .unwrap()["revision_id"]
            .as_u64()
            .unwrap();
        let tx = IrTransaction {
            base_revision_id: rev,
            reason: "gate4 assemble full explainer".into(),
            ops: vec![
                IrOp::AddTrack { id: "v1_bg".into(), name: "Slides & Screen".into(), kind: TrackKind::Video },
                IrOp::AddTrack { id: "v2_pres".into(), name: "Presenter".into(), kind: TrackKind::Video },
                IrOp::AddTrack { id: "v3_gfx".into(), name: "Motion Graphics".into(), kind: TrackKind::Video },
                IrOp::PlaceClip {
                    track_id: "v1_bg".into(),
                    clip: Box::new(Clip {
                        id: "c_slide".into(),
                        asset_id: slide_id,
                        timeline_start: 0,
                        duration: 1000 * TICKS_PER_MS,
                        source_in: 0,
                        speed: Default::default(),
                        transform: Default::default(),
                        blend_mode: Default::default(),
                        fx_graph: Default::default(),
                        audio: ClipAudioSpec::default(),
                        transition_in: None,
                        transition_out: None,
                        trigger_anchor: None,
                    }),
                },
                IrOp::PlaceClip {
                    track_id: "v1_bg".into(),
                    clip: Box::new(Clip {
                        id: "c_screen".into(),
                        asset_id: "a_vfr".into(),
                        timeline_start: 1000 * TICKS_PER_MS,
                        duration: 1000 * TICKS_PER_MS,
                        source_in: 0,
                        speed: Default::default(),
                        transform: Default::default(),
                        blend_mode: Default::default(),
                        fx_graph: Default::default(),
                        audio: ClipAudioSpec::default(),
                        transition_in: None,
                        transition_out: None,
                        trigger_anchor: None,
                    }),
                },
                IrOp::PlaceClip {
                    track_id: "v2_pres".into(),
                    clip: Box::new(Clip {
                        id: "c_pres".into(),
                        asset_id: "a_gs".into(),
                        timeline_start: 0,
                        duration: 2000 * TICKS_PER_MS,
                        source_in: 0,
                        speed: Default::default(),
                        transform: Default::default(),
                        blend_mode: Default::default(),
                        fx_graph: Default::default(),
                        audio: ClipAudioSpec::default(),
                        transition_in: None,
                        transition_out: None,
                        trigger_anchor: None,
                    }),
                },
                IrOp::PlaceClip {
                    track_id: "v3_gfx".into(),
                    clip: Box::new(Clip {
                        id: "c_lt".into(),
                        asset_id: "a_lower_third".into(),
                        timeline_start: 0,
                        duration: 2000 * TICKS_PER_MS,
                        source_in: 0,
                        speed: Default::default(),
                        transform: Default::default(),
                        blend_mode: Default::default(),
                        fx_graph: Default::default(),
                        audio: ClipAudioSpec::default(),
                        transition_in: None,
                        transition_out: None,
                        trigger_anchor: None,
                    }),
                },
            ],
        };
        dispatch_tool(&engine, "project.apply_patch", json!({ "transaction": tx, "dry_run": false })).unwrap();

        // Apply Smart-Zoom ROI onto VFR Screencast & Presenter Layout
        dispatch_tool(
            &engine,
            "fx.smart_zoom_roi",
            json!({
                "clip_id": "c_screen",
                "rois": [{ "start_tick": 200 * TICKS_PER_MS, "end_tick": 800 * TICKS_PER_MS, "roi_norm": [0.1, 0.1, 0.45, 0.45] }]
            }),
        )
        .unwrap();
        dispatch_tool(
            &engine,
            "fx.set_presenter_layout",
            json!({ "clip_id": "c_pres", "preset": "pip_bottom_right", "bbox": diag["metrics"]["alpha_bbox"] }),
        )
        .unwrap();

        // 6. Mandatory PII-Redaction Human-Signoff Gate test
        let pii = dispatch_tool(
            &engine,
            "inspect.scan_pii",
            json!({
                "tick": 1200 * TICKS_PER_MS,
                "ocr_boxes": [{ "text": "KEY=sk-proj-secret1234567890abcdef", "box_norm": [0.1, 0.2, 0.5, 0.05] }]
            }),
        )
        .unwrap();
        assert_eq!(pii["unresolved_count"], 1);
        let lint_blocked = dispatch_tool(&engine, "inspect.lint_project", json!({})).unwrap();
        assert_eq!(lint_blocked["passed"], false, "Linter MUST block export while PII signoff is pending!");

        dispatch_tool(&engine, "review.signoff_pii", json!({})).unwrap();
        let lint_ok = dispatch_tool(&engine, "inspect.lint_project", json!({})).unwrap();
        assert_eq!(lint_ok["passed"], true, "Linter must pass after human PII signoff: {lint_ok:?}");

        // 7. Broadcast Audio Mastering (-16 LUFS / -1.0 dBTP)
        let audio_master = dispatch_tool(
            &engine,
            "audio.master_broadcast",
            json!({ "voice_asset_id": "a_mic" }),
        )
        .unwrap();
        let post_lufs = audio_master["post_master_lufs"].as_f64().unwrap();
        let tp = audio_master["true_peak_dbtp"].as_f64().unwrap();
        assert!((post_lufs - (-16.0)).abs() <= 0.5, "EBU R128 loudness out of spec: {post_lufs}");
        assert!(tp <= -0.95, "True peak exceeded -1.0 dBTP: {tp}");
        println!("[Gate4] Broadcast Audio PASS: {post_lufs:.2} LUFS | TruePeak={tp:.2} dBTP");

        // 8. i18n EN Locale Variant + SRT/WebVTT/Chapters + Portable Archive (`aethercut.lock`)
        dispatch_tool(
            &engine,
            "project.create_locale_variant",
            json!({ "locale": "en", "translations": { "hero.title": "AI-Native Video Production" } }),
        )
        .unwrap();

        let sub_res = dispatch_tool(
            &engine,
            "export.subtitles_and_chapters",
            json!({
                "out_dir": work_dir.join("exports").to_string_lossy(),
                "stem": "explainer_en",
                "cues": [{ "start_tick": 0, "end_tick": 2000 * TICKS_PER_MS, "text": "Welcome to AetherCut." }]
            }),
        )
        .unwrap();
        assert!(PathBuf::from(sub_res["srt_path"].as_str().unwrap()).exists());
        assert!(PathBuf::from(sub_res["vtt_path"].as_str().unwrap()).exists());

        let arch_dir = work_dir.join("portable_archive");
        let lock = dispatch_tool(
            &engine,
            "project.collect_archive",
            json!({ "archive_dir": arch_dir.to_string_lossy() }),
        )
        .unwrap();
        assert!(arch_dir.join("aethercut.lock").exists());
        assert!(arch_dir.join("assets").join("fonts").join("aethercut-sans-regular.ttf").exists());
        assert!(lock["assets"].as_array().unwrap().len() >= 4);

        // 9. Final Hardware Rec.709 (1-1-1) MP4 Export
        let out_mp4 = work_dir.join("gate4_explainer_final.mp4");
        let exp = dispatch_tool(
            &engine,
            "render.export_video",
            json!({ "out_path": out_mp4.to_string_lossy() }),
        )
        .unwrap();
        assert_eq!(exp["state"], "completed");
        assert!(out_mp4.exists());
        let mut verify_idx = FrameIndexStore::open_in_memory().unwrap();
        let probed = probe_and_index(&out_mp4, "g4_verify", ColorBranch::Camera, &mut verify_idx).unwrap();
        assert_eq!(probed.asset.width, Some(960));
        assert_eq!(probed.asset.height, Some(540));
        assert!(probed.color_info.unwrap().primaries.contains("BT709"));
        println!(
            "[Gate4] FINAL EXPLAINER MP4 EXPORT PASS: {} frames in {:.1} ms | archive_assets={}",
            exp["progress_frames"],
            exp["elapsed_ms"].as_f64().unwrap_or(0.0),
            lock["assets"].as_array().unwrap().len()
        );

        let _ = std::fs::remove_dir_all(&work_dir);
    }

    #[test]
    fn pro_ai_auto_master_timeline_ab_and_undo_work() {
        let mic_wav = fixture("sync_ext_mic.wav");
        if !mic_wav.exists() {
            return;
        }

        let engine = AetherEngine::new(None).unwrap();
        dispatch_tool(
            &engine,
            "project.create",
            json!({
                "name": "AiMasterE2E",
                "width": 960,
                "height": 540,
                "fps_num": 30,
                "fps_den": 1
            }),
        )
        .unwrap();

        let _imp = dispatch_tool(
            &engine,
            "media.import",
            json!({
                "asset_id": "a_voice",
                "path": mic_wav.to_string_lossy(),
                "color_branch": "camera"
            }),
        )
        .unwrap();
        let snap_after_imp = engine.project_snapshot();
        let dur_ticks = snap_after_imp.assets.get("a_voice").unwrap().duration_ticks;
        let rev_after_imp = snap_after_imp.revision_id;

        dispatch_tool(
            &engine,
            "project.apply_patch",
            json!({
                "transaction": {
                    "base_revision_id": rev_after_imp,
                    "reason": "place voice clip",
                    "ops": [
                        { "op": "add_track", "id": "a1", "name": "Voice", "kind": "audio" },
                        {
                            "op": "place_clip",
                            "track_id": "a1",
                            "clip": {
                                "id": "c_voice",
                                "asset_id": "a_voice",
                                "timeline_start": 0,
                                "duration": dur_ticks,
                                "source_in": 0
                            }
                        }
                    ]
                }
            }),
        )
        .unwrap();

        // Pre-master state: master_audio disabled by default
        assert!(!engine.project_snapshot().master_audio.enabled);

        // Run Pro AI Auto-Master for YouTube (-14 LUFS)
        let res = dispatch_tool(
            &engine,
            "audio.ai_auto_master",
            json!({ "profile": "youtube" }),
        )
        .unwrap();
        assert_eq!(res["applied"], true);
        assert_eq!(res["profile"], "youtube");
        let after_lufs = res["after_lufs"].as_f64().unwrap();
        let after_tp = res["after_true_peak_dbtp"].as_f64().unwrap();
        assert!(
            (after_lufs - (-14.0)).abs() <= 0.6,
            "expected YouTube -14 LUFS ±0.6, got {after_lufs:.2}"
        );
        assert!(
            after_tp <= -0.95,
            "expected True Peak <= -1.0 dBTP, got {after_tp:.2}"
        );
        assert!(!res["diagnostics"].as_array().unwrap().is_empty());
        assert!(engine.project_snapshot().master_audio.enabled);

        // Verify loudness-matched A/B WAV rendering produces valid stereo WAVs for both A and B
        let (_rev_a, _rep_a, wav_a) = engine.render_timeline_audio_wav_ab(false).unwrap();
        let (_rev_b, _rep_b, wav_b) = engine.render_timeline_audio_wav_ab(true).unwrap();
        assert_eq!(&wav_a[..4], b"RIFF");
        assert_eq!(&wav_b[..4], b"RIFF");
        assert_eq!(wav_a.len(), wav_b.len());
        assert_ne!(wav_a, wav_b, "mastered A and unmastered B WAVs must differ");

        // Undo cleanly restores disabled master_audio
        engine.project_undo().unwrap();
        assert!(!engine.project_snapshot().master_audio.enabled);
    }
}
