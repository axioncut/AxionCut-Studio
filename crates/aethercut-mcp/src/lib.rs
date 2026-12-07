//! AetherCut MCP Server & Engine Orchestrator.

pub mod engine;
pub mod server;

pub use engine::{AetherEngine, ExportJobInfo, FrameInspectResult, JobState, SystemCapabilities};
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
                    clip: Clip {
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
                    },
                },
                IrOp::PlaceClip {
                    track_id: "v1".into(),
                    clip: Clip {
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
                    },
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
}
