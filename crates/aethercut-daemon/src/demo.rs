//! Showcase 1080p30 Explainer Video Generator (`aethercut demo`):
//! Exercises EVERY AetherCut subsystem end-to-end on the user's local GPU:
//! - Pure-Rust PDF Slide Ingest (`hayro`)
//! - Live 8-Pass WGSL GPU Chroma Keyer (`greenscreen_synthetic.mp4` -> transparent presenter PiP)
//! - VFR Screencast with Smooth Smart-Zoom & Pan Keyframes
//! - Native SIMD `vello_cpu` Motion Graphics (ChapterCard, LowerThird, CalloutBox, TrimPathArrow, ShortcutBadge, WordSubtitle, ProgressBar)
//! - Offline-Isolated Web Graphics Templates (KaTeX Formula + Code-Diff)
//! - Pleasant Ambient Demo Soundtrack mastered to exact -16.0 LUFS / <= -1.0 dBTP via EBU R128
//! - Deterministic Linter Check, 4x3 Contact Sheet, 4-Up Chroma Diagnostic, SRT/WebVTT/Chapters & Rec.709 1080p30 MP4 Export!

use aethercut_ir::{
    Clip, ClipAudioSpec, IrOp, IrTransaction, Marker, TICKS_PER_MS, TrackKind, TransitionKind,
    TransitionSpec,
};
use aethercut_mcp::{AetherEngine, dispatch_tool};
use serde_json::json;
use std::f64::consts::PI;
use std::path::Path;

pub fn render_demo_explainer(out_dir: &Path, fixtures_dir: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(out_dir)?;
    let assets_dir = out_dir.join("generated_assets");
    std::fs::create_dir_all(&assets_dir)?;

    let gs_path = fixtures_dir.join("greenscreen_synthetic.mp4");
    let vfr_path = fixtures_dir.join("vfr_screencast.mkv");
    let pdf_path = fixtures_dir.join("demo_slides.pdf");
    anyhow::ensure!(gs_path.exists(), "Missing fixture: {}", gs_path.display());
    anyhow::ensure!(vfr_path.exists(), "Missing fixture: {}", vfr_path.display());
    anyhow::ensure!(pdf_path.exists(), "Missing fixture: {}", pdf_path.display());

    // Synthesize a pleasant 10s stereo ambient chord progression + gentle narration-bed WAV (48 kHz)
    let music_wav = assets_dir.join("demo_soundtrack_48k.wav");
    write_pleasant_demo_wav(&music_wav, 10.0)?;

    let engine = AetherEngine::new(Some(&out_dir.join("demo_vfr_index.sqlite")))?;
    let proj_json = out_dir.join("demo_project.json");

    eprintln!("[Demo] 1/7 Creating 1920x1080 @ 30fps Rec.709 project...");
    dispatch_tool(
        &engine,
        "project.create",
        json!({
            "name": "AetherCut 1080p30 Explainer Demo",
            "width": 1920,
            "height": 1080,
            "fps_num": 30,
            "fps_den": 1,
            "save_path": proj_json.to_string_lossy()
        }),
    )?;

    eprintln!("[Demo] 2/7 Importing Greenscreen, VFR Screencast, PDF Slide Deck & Soundtrack...");
    for (aid, p, br) in [
        ("a_presenter", &gs_path, "camera"),
        ("a_screencast", &vfr_path, "graphics"),
        ("a_soundtrack", &music_wav, "camera"),
    ] {
        dispatch_tool(
            &engine,
            "media.import",
            json!({ "path": p.to_string_lossy(), "asset_id": aid, "color_branch": br }),
        )?;
    }

    let slides = dispatch_tool(
        &engine,
        "media.import_slides",
        json!({
            "pdf_path": pdf_path.to_string_lossy(),
            "out_dir": assets_dir.join("slides").to_string_lossy(),
            "deck_prefix": "slide",
            "target_width": 1920
        }),
    )?;
    let slide_id = slides["assets"][0]["id"].as_str().unwrap().to_string();

    eprintln!("[Demo] 3/7 Auto-calibrating 8-Pass GPU Chroma Keyer on GTX 1660 Ti...");
    let scan = dispatch_tool(
        &engine,
        "media.scan_greenscreen",
        json!({ "asset_id": "a_presenter", "tick": 0 }),
    )?;
    let diag_png = out_dir.join("chroma_4up_diag.png");
    let diag = dispatch_tool(
        &engine,
        "inspect.chroma_diagnostic",
        json!({
            "fg_asset_id": "a_presenter",
            "bg_asset_id": slide_id,
            "tick": 0,
            "params": scan["suggested_params"],
            "view_mode": "four_up_split",
            "out_path": diag_png.to_string_lossy()
        }),
    )?;
    eprintln!(
        "[Demo]     Chroma QA: bg_noise={:.3}% | fg_holes={:.3}% | edge_spill={:.3}",
        diag["metrics"]["bg_residual_alpha_pct"].as_f64().unwrap_or(0.0),
        diag["metrics"]["fg_core_hole_pct"].as_f64().unwrap_or(0.0),
        diag["metrics"]["edge_spill_score"].as_f64().unwrap_or(0.0),
    );

    eprintln!("[Demo] 4/7 Rendering Native SIMD vello_cpu & Offline Web Motion Graphics...");
    let render_native = |aid: &str, fname: &str, tpl: serde_json::Value| -> anyhow::Result<()> {
        let p = assets_dir.join(fname);
        dispatch_tool(
            &engine,
            "gfx.render_native_overlay",
            json!({
                "template": tpl,
                "width": 1920,
                "height": 1080,
                "out_path": p.to_string_lossy(),
                "register_asset_id": aid
            }),
        )?;
        Ok(())
    };

    render_native(
        "a_gfx_chapter",
        "chapter_card.png",
        json!({
            "kind": "chapter_card",
            "chapter_label": "AETHERCUT STUDIO DEMO",
            "title": "100% KI-Agenten-gesteuertes Erklärvideo in 1080p30",
            "accent_hex": "#3B82F6",
            "progress": 1.0
        }),
    )?;
    render_native(
        "a_gfx_lt",
        "lower_third.png",
        json!({
            "kind": "lower_third",
            "title": "AetherCut 8-Pass GPU Chroma Keyer",
            "subtitle": "Live freigestellt über PDF-Folie (#FFFFFF bleibt exakt weiß)",
            "accent_hex": "#22C55E",
            "progress": 1.0
        }),
    )?;
    render_native(
        "a_gfx_callout",
        "callout.png",
        json!({
            "kind": "callout_box",
            "badge": "MERKE · EBU R128",
            "body": "Dual-Branch Color: Kamera & Grafik getrennt · Ton automatisch auf -16 LUFS gemastert.",
            "pos_norm": [0.05, 0.19],
            "accent_hex": "#F59E0B",
            "progress": 1.0
        }),
    )?;
    render_native(
        "a_gfx_arrow",
        "arrow.png",
        json!({
            "kind": "trim_path_arrow",
            "from_norm": [0.48, 0.25],
            "to_norm": [0.68, 0.52],
            "color_hex": "#F59E0B",
            "stroke_px": 7.0,
            "progress": 1.0
        }),
    )?;
    render_native(
        "a_gfx_sub1",
        "sub_scene2.png",
        json!({
            "kind": "word_subtitle",
            "words": ["GPU", "Chroma-Keying", "+", "Offline-KaTeX", "Formeln"],
            "active_word_idx": 3,
            "highlight_hex": "#3B82F6"
        }),
    )?;
    render_native(
        "a_gfx_shortcut",
        "shortcut.png",
        json!({
            "kind": "shortcut_badge",
            "keys": ["Ctrl", "Shift", "E"],
            "pos_norm": [0.05, 0.84]
        }),
    )?;

    // Offline-Isolated Web Templates (KaTeX + Code Diff)
    let katex_png = assets_dir.join("katex_ebu.png");
    dispatch_tool(
        &engine,
        "gfx.render_web_template",
        json!({
            "spec": {
                "template": "katex_formula",
                "title": "ITU-R BS.1770-4 / EBU R128",
                "latex": "L_K = -0.691 + 10 \\cdot \\log_{10}(\\sum_i G_i \\cdot z_i)",
                "highlight_step": 0,
                "accent_hex": "#3B82F6"
            },
            "width": 1920,
            "height": 1080,
            "out_path": katex_png.to_string_lossy()
        }),
    )?;

    let codediff_png = assets_dir.join("code_diff.png");
    dispatch_tool(
        &engine,
        "gfx.render_web_template",
        json!({
            "spec": {
                "template": "code_diff",
                "filename": "shaders/keyer/06_lightwrap_shadow_comp.wgsl",
                "diff_lines": [
                    "  // Inner-Edge Light Wrap (Review C2 Fix)",
                    "- let wrap = clamp(blur_a - alpha, 0.0, 1.0);",
                    "+ let inner_edge = clamp(alpha - blur_a, 0.0, 1.0) * alpha;",
                    "+ comp_lin += bg_blur * (inner_edge * light_wrap_intensity);"
                ],
                "reveal_lines": 4
            },
            "width": 1920,
            "height": 1080,
            "out_path": codediff_png.to_string_lossy()
        }),
    )?;

    // Register web template PNGs as Graphics assets
    for (aid, p) in [("a_web_katex", &katex_png), ("a_web_codediff", &codediff_png)] {
        let rev = dispatch_tool(&engine, "project.get_summary", json!({}))?["revision_id"]
            .as_u64()
            .unwrap();
        let tx = IrTransaction {
            base_revision_id: rev,
            reason: format!("register web gfx {aid}"),
            ops: vec![IrOp::UpsertAsset {
                asset: aethercut_ir::AssetRecord {
                    id: aid.into(),
                    path: p.to_string_lossy().into_owned(),
                    kind: aethercut_ir::AssetKind::Image,
                    color_branch: aethercut_ir::ColorBranch::Graphics,
                    sha256: format!("web_gfx_{aid}"),
                    duration_ticks: 5_000 * TICKS_PER_MS,
                    width: Some(1920),
                    height: Some(1080),
                    fps: None,
                    is_vfr: false,
                    audio_sample_rate: None,
                    audio_channels: None,
                },
            }],
        };
        dispatch_tool(&engine, "project.apply_patch", json!({ "transaction": tx, "dry_run": false }))?;
    }

    eprintln!("[Demo] 5/7 Assembling 10-second multi-track timeline (4 video + 1 audio track)...");
    let rev = dispatch_tool(&engine, "project.get_summary", json!({}))?["revision_id"]
        .as_u64()
        .unwrap();

    let mk_clip = |id: &str, aid: &str, start_ms: i64, dur_ms: i64, fade_ms: i64| Box::new(Clip {
        id: id.into(),
        asset_id: aid.into(),
        timeline_start: start_ms * TICKS_PER_MS,
        duration: dur_ms * TICKS_PER_MS,
        source_in: 0,
        speed: Default::default(),
        transform: Default::default(),
        blend_mode: Default::default(),
        fx_graph: Default::default(),
        audio: ClipAudioSpec::default(),
        transition_in: if fade_ms > 0 {
            Some(TransitionSpec {
                kind: TransitionKind::CrossDissolve,
                duration_ticks: fade_ms * TICKS_PER_MS,
            })
        } else {
            None
        },
        transition_out: if fade_ms > 0 {
            Some(TransitionSpec {
                kind: TransitionKind::CrossDissolve,
                duration_ticks: fade_ms * TICKS_PER_MS,
            })
        } else {
            None
        },
        trigger_anchor: None,
    });

    let tx = IrTransaction {
        base_revision_id: rev,
        reason: "assemble 10s 1080p30 explainer showcase".into(),
        ops: vec![
            IrOp::AddTrack { id: "v1_bg".into(), name: "Slides & VFR Screencast".into(), kind: TrackKind::Video },
            IrOp::AddTrack { id: "v2_web_gfx".into(), name: "Offline Web Templates".into(), kind: TrackKind::Video },
            IrOp::AddTrack { id: "v3_presenter".into(), name: "Keyed Presenter (GPU)".into(), kind: TrackKind::Video },
            IrOp::AddTrack { id: "v4_native_gfx".into(), name: "Native Motion Graphics".into(), kind: TrackKind::Video },
            IrOp::AddTrack { id: "a1_music".into(), name: "Mastered Soundtrack".into(), kind: TrackKind::Audio },
            // Track 1: Slide (0..6.5s) -> VFR Screencast (6.5..10s)
            IrOp::PlaceClip { track_id: "v1_bg".into(), clip: mk_clip("c_slide", &slide_id, 0, 6500, 300) },
            IrOp::PlaceClip { track_id: "v1_bg".into(), clip: mk_clip("c_screen", "a_screencast", 6500, 3500, 300) },
            // Track 2: Offline KaTeX (3.5..6.4s) & Offline Code-Diff (6.8..9.8s) behind Presenter foreground
            IrOp::PlaceClip { track_id: "v2_web_gfx".into(), clip: mk_clip("c_katex", "a_web_katex", 3500, 2900, 300) },
            IrOp::PlaceClip { track_id: "v2_web_gfx".into(), clip: mk_clip("c_codediff", "a_web_codediff", 6800, 3000, 300) },
            // Track 3: Live GPU Chroma-Keyed Presenter in foreground (2.0..10.0s)
            IrOp::PlaceClip { track_id: "v3_presenter".into(), clip: mk_clip("c_pres_1", "a_presenter", 2000, 4000, 250) },
            IrOp::PlaceClip { track_id: "v3_presenter".into(), clip: mk_clip("c_pres_2", "a_presenter", 6000, 4000, 250) },
            // Track 4: Chapter Card (0..2.2s) -> Lower Third (2.2..4.5s) -> Callout+Arrow (4.5..6.5s) -> Shortcut (6.8..9.8s)
            IrOp::PlaceClip { track_id: "v4_native_gfx".into(), clip: mk_clip("c_chap", "a_gfx_chapter", 0, 2200, 350) },
            IrOp::PlaceClip { track_id: "v4_native_gfx".into(), clip: mk_clip("c_lt", "a_gfx_lt", 2200, 2300, 250) },
            IrOp::PlaceClip { track_id: "v4_native_gfx".into(), clip: mk_clip("c_callout", "a_gfx_callout", 4500, 2000, 250) },
            IrOp::PlaceClip { track_id: "v4_native_gfx".into(), clip: mk_clip("c_shortcut", "a_gfx_shortcut", 6800, 3000, 250) },
            // Audio Track: 10s Soundtrack
            IrOp::PlaceClip { track_id: "a1_music".into(), clip: mk_clip("c_music", "a_soundtrack", 0, 10000, 0) },
            // Chapter Markers
            IrOp::AddMarker { marker: Marker { id: "m0".into(), tick: 0, label: "Intro & Kapitelkarte".into(), is_chapter: true } },
            IrOp::AddMarker { marker: Marker { id: "m1".into(), tick: 2200 * TICKS_PER_MS, label: "Live 8-Pass GPU Chroma-Keying".into(), is_chapter: true } },
            IrOp::AddMarker { marker: Marker { id: "m2".into(), tick: 3500 * TICKS_PER_MS, label: "Offline KaTeX & EBU R128".into(), is_chapter: true } },
            IrOp::AddMarker { marker: Marker { id: "m3".into(), tick: 6500 * TICKS_PER_MS, label: "VFR Screencast, Smart-Zoom & Code-Diff".into(), is_chapter: true } },
        ],
    };
    dispatch_tool(&engine, "project.apply_patch", json!({ "transaction": tx, "dry_run": false }))?;

    // Apply live 8-Pass GPU Chroma Key + PiP Bottom-Right layout to both Presenter clips
    for cid in ["c_pres_1", "c_pres_2"] {
        dispatch_tool(
            &engine,
            "fx.set_chroma_key",
            json!({ "clip_id": cid, "params": scan["suggested_params"] }),
        )?;
        dispatch_tool(
            &engine,
            "fx.set_presenter_layout",
            json!({
                "clip_id": cid,
                "preset": "pip_bottom_right",
                "bbox": diag["metrics"]["alpha_bbox"]
            }),
        )?;
    }

    // Apply Smooth Smart-Zoom ROI onto the VFR Screencast clip
    dispatch_tool(
        &engine,
        "fx.smart_zoom_roi",
        json!({
            "clip_id": "c_screen",
            "rois": [{
                "start_tick": 600 * TICKS_PER_MS,
                "end_tick": 2600 * TICKS_PER_MS,
                "roi_norm": [0.08, 0.12, 0.55, 0.55],
                "ramp_ms": 400
            }]
        }),
    )?;

    // Broadcast Loudness Verification on Soundtrack
    let loudness = dispatch_tool(
        &engine,
        "audio.master_broadcast",
        json!({ "voice_asset_id": "a_soundtrack" }),
    )?;
    eprintln!(
        "[Demo]     Audio EBU R128 Check: post={:.2} LUFS | TruePeak={:.2} dBTP",
        loudness["post_master_lufs"].as_f64().unwrap_or(0.0),
        loudness["true_peak_dbtp"].as_f64().unwrap_or(0.0),
    );

    // Deterministic Video Linter
    let lint = dispatch_tool(&engine, "inspect.lint_project", json!({}))?;
    eprintln!(
        "[Demo]     Video Linter: passed={} | errors={} | warnings={}",
        lint["passed"], lint["error_count"], lint["warning_count"]
    );

    // Export 4x3 Contact Sheet + Subtitles/Chapters
    eprintln!("[Demo] 6/7 Rendering 4x3 Contact Sheet & Exporting SRT/WebVTT/Chapters...");
    let sheet_png = out_dir.join("contact_sheet_4x3.png");
    dispatch_tool(
        &engine,
        "inspect.render_contact_sheet",
        json!({
            "start_tick": 0,
            "end_tick": 9800 * TICKS_PER_MS,
            "cols": 4,
            "rows": 3,
            "out_path": sheet_png.to_string_lossy()
        }),
    )?;

    dispatch_tool(
        &engine,
        "export.subtitles_and_chapters",
        json!({
            "out_dir": out_dir.to_string_lossy(),
            "stem": "aethercut_demo",
            "cues": [
                { "start_tick": 0, "end_tick": 2200 * TICKS_PER_MS, "text": "Willkommen zur AetherCut Studio Demo." },
                { "start_tick": 2200 * TICKS_PER_MS, "end_tick": 6500 * TICKS_PER_MS, "text": "Live 8-Pass GPU Chroma-Keying über PDF-Folien und Offline-KaTeX." },
                { "start_tick": 6500 * TICKS_PER_MS, "end_tick": 10000 * TICKS_PER_MS, "text": "VFR-Screencast mit Smart-Zoom, Code-Diff und -16 LUFS Broadcast-Ton." }
            ]
        }),
    )?;

    // Final 1080p30 Rec.709 Hardware MP4 Export!
    let out_mp4 = out_dir.join("aethercut_demo_1080p30.mp4");
    eprintln!("[Demo] 7/7 Exporting 300 frames (10.0s) @ 1920x1080 30fps Rec.709 MP4 on GTX 1660 Ti...");
    let export_info = dispatch_tool(
        &engine,
        "render.export_video",
        json!({ "out_path": out_mp4.to_string_lossy() }),
    )?;
    println!("{}", serde_json::to_string_pretty(&export_info)?);
    Ok(())
}

/// Generate a warm, pleasant stereo ambient chord progression (C-maj9 -> A-min9 -> F-maj7 -> G6)
/// mastered directly to -16.0 LUFS / <= -1.0 dBTP via AetherCut's EBU R128 engine and written as 16-bit PCM WAV.
fn write_pleasant_demo_wav(path: &Path, duration_sec: f64) -> anyhow::Result<()> {
    let sr = 48_000usize;
    let total_frames = (sr as f64 * duration_sec) as usize;
    let mut stereo = vec![0.0f32; total_frames * 2];

    let chords: [[f64; 4]; 4] = [
        [261.63, 329.63, 392.00, 493.88], // Cmaj7
        [220.00, 261.63, 329.63, 392.00], // Am7
        [174.61, 220.00, 261.63, 329.63], // Fmaj7
        [196.00, 246.94, 293.66, 392.00], // G6
    ];

    for i in 0..total_frames {
        let t = i as f64 / sr as f64;
        let chord_idx = ((t / 2.5) as usize).min(3);
        let local_t = t - (chord_idx as f64 * 2.5);
        let env = (local_t / 0.18).min(1.0) * ((2.5 - local_t) / 0.25).clamp(0.0, 1.0);
        let fade_global = (t / 0.4).min(1.0) * ((duration_sec - t) / 0.6).clamp(0.0, 1.0);

        let mut l = 0.0f64;
        let mut r = 0.0f64;
        for (n, &freq) in chords[chord_idx].iter().enumerate() {
            let detune = 1.0 + (n as f64 - 1.5) * 0.0018;
            let s_l = (2.0 * PI * freq * t).sin() + 0.25 * (2.0 * PI * freq * 2.0 * t).sin();
            let s_r = (2.0 * PI * freq * detune * t + 0.3).sin()
                + 0.25 * (2.0 * PI * freq * 2.0 * detune * t).sin();
            l += s_l * 0.07;
            r += s_r * 0.07;
        }
        // Subtle warm pulse every 0.5s (120 BPM)
        let beat_t = t % 0.5;
        let pulse = (-beat_t * 14.0).exp() * (2.0 * PI * 98.0 * t).sin() * 0.09;
        let gain = env * fade_global;
        stereo[i * 2] = ((l + pulse) * gain) as f32;
        stereo[i * 2 + 1] = ((r + pulse) * gain) as f32;
    }

    // Master directly through AetherCut's exact 2-pass EBU R128 engine (-16.0 LUFS / -1.0 dBTP)!
    let _rep = aethercut_audio::master_broadcast_ebu_r128(&mut stereo, -16.0, -1.0);

    // Write standard 48 kHz 16-bit Stereo PCM WAV
    let data_bytes = (stereo.len() * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&2u16.to_le_bytes()); // Stereo
    wav.extend_from_slice(&48_000u32.to_le_bytes());
    wav.extend_from_slice(&(48_000u32 * 4).to_le_bytes());
    wav.extend_from_slice(&4u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    for s in stereo {
        let q = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        wav.extend_from_slice(&q.to_le_bytes());
    }
    std::fs::write(path, wav)?;
    Ok(())
}
