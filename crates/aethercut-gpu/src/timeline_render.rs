//! Timeline-to-GPU frame evaluator connecting `ProjectDocument` + `DecoderPool` + `GpuCompositor`.

use crate::context::GpuError;
use crate::renderer::{CompositeLayer, GpuCompositor, GpuTransitionParams};
use crate::vfx::ColorGradeParams;
use aethercut_io::{DecodedVideoFrame, DecoderPool, FrameIndexStore};
use aethercut_ir::{Clip, EffectOp, ProjectDocument, Tick, TrackKind, TransitionKind};
use std::collections::HashMap;

/// Evaluate all visible video tracks at `tick` and composite them on the GPU into sRGB RGBA8.
pub fn render_timeline_frame(
    doc: &ProjectDocument,
    tick: Tick,
    compositor: &GpuCompositor,
    decoder_pool: &mut DecoderPool,
    index_store: &FrameIndexStore,
    video_stream_map: &HashMap<String, i32>,
) -> Result<Vec<u8>, GpuError> {
    render_timeline_frame_with_fx(
        doc,
        tick,
        compositor,
        decoder_pool,
        index_store,
        video_stream_map,
        &mut |_clip, _frame| {},
    )
}

struct PreparedLayer {
    frame: DecodedVideoFrame,
    pos: [f32; 2],
    scale: [f32; 2],
    rotation_deg: f32,
    anchor: [f32; 2],
    crop: [f32; 4],
    opacity: f32,
    blend_mode: aethercut_ir::BlendMode,
    color_grade: Option<ColorGradeParams>,
    transitions: Vec<GpuTransitionParams>,
}

/// Evaluate all visible video tracks at `tick`, invoking `fx_hook` per decoded clip frame
/// (e.g. for live 8-Pass GPU Chroma Keying) before GPU linear premultiplied compositing.
pub fn render_timeline_frame_with_fx(
    doc: &ProjectDocument,
    tick: Tick,
    compositor: &GpuCompositor,
    decoder_pool: &mut DecoderPool,
    index_store: &FrameIndexStore,
    video_stream_map: &HashMap<String, i32>,
    fx_hook: &mut dyn FnMut(&Clip, &mut DecodedVideoFrame),
) -> Result<Vec<u8>, GpuError> {
    let mut decoded_frames: Vec<PreparedLayer> = Vec::new();

    for track in &doc.tracks {
        if track.muted || matches!(track.kind, TrackKind::Audio) {
            continue;
        }
        for clip in &track.clips {
            if tick < clip.timeline_start || tick >= clip.timeline_end() {
                continue;
            }
            let Some(asset) = doc.assets.get(&clip.asset_id) else {
                continue;
            };
            let v_idx = video_stream_map.get(&asset.sha256).copied().unwrap_or(0);
            let local_tick = tick - clip.timeline_start;
            let raw_speed = clip.speed.evaluate(local_tick);
            let speed = if raw_speed.is_finite() && raw_speed > 0.0 {
                raw_speed.clamp(0.1, 16.0)
            } else {
                1.0
            };
            let src_tick = clip.source_in + ((local_tick as f64) * speed).round() as Tick;

            let mut frame = decoder_pool.decode_video_at(
                &asset.path,
                &asset.sha256,
                v_idx,
                src_tick,
                index_store,
            )?;
            fx_hook(clip, &mut frame);

            let mut opacity = clip.transform.opacity.evaluate(local_tick).clamp(0.0, 1.0);
            let pos = clip.transform.position.evaluate(local_tick);
            let mut transitions: Vec<GpuTransitionParams> = Vec::new();

            // Proportionally clamp transition durations so In & Out never overlap on short clips
            let raw_in = clip
                .transition_in
                .as_ref()
                .map_or(0, |t| t.duration_ticks.max(0));
            let raw_out = clip
                .transition_out
                .as_ref()
                .map_or(0, |t| t.duration_ticks.max(0));
            let tr_sum = raw_in.saturating_add(raw_out);
            let (eff_in, eff_out) = if tr_sum > clip.duration && tr_sum > 0 {
                let scale = (clip.duration.max(0) as f64) / (tr_sum as f64);
                let ei = ((raw_in as f64) * scale).floor() as Tick;
                (ei, (clip.duration - ei).max(0))
            } else {
                (raw_in, raw_out)
            };

            // Evaluate Transition In (100% GPU via transitions.wgsl; CrossDissolve via opacity)
            if let Some(ref tr_in) = clip.transition_in
                && eff_in > 0
                && local_tick < eff_in
            {
                let progress = ((local_tick as f32) / (eff_in as f32)).clamp(0.0, 1.0);
                enqueue_transition(&tr_in.kind, progress, true, &mut opacity, &mut transitions);
            } else if let Some(ref tr_out) = clip.transition_out
                && eff_out > 0
            {
                let remaining = clip.duration - local_tick;
                if remaining < eff_out {
                    let progress = ((remaining as f32) / (eff_out as f32)).clamp(0.0, 1.0);
                    enqueue_transition(&tr_out.kind, progress, false, &mut opacity, &mut transitions);
                }
            }

            let color_grade = clip
                .fx_graph
                .nodes
                .iter()
                .find(|n| n.enabled && matches!(n.op, EffectOp::ColorGradePrimary))
                .and_then(|n| serde_json::from_value::<ColorGradeParams>(n.params.clone()).ok());

            decoded_frames.push(PreparedLayer {
                frame,
                pos,
                scale: clip.transform.scale.evaluate(local_tick),
                rotation_deg: clip.transform.rotation_deg.evaluate(local_tick),
                anchor: clip.transform.anchor,
                crop: clip.transform.crop,
                opacity,
                blend_mode: clip.blend_mode,
                color_grade,
                transitions,
            });
        }
    }

    let layers: Vec<CompositeLayer<'_>> = decoded_frames
        .iter()
        .map(|item| CompositeLayer {
            width: item.frame.width,
            height: item.frame.height,
            rgba8: &item.frame.rgba,
            pos_px: item.pos,
            scale: item.scale,
            rotation_deg: item.rotation_deg,
            anchor: item.anchor,
            crop: item.crop,
            opacity: item.opacity,
            blend_mode: item.blend_mode,
            color_grade: item.color_grade.clone(),
            transitions: &item.transitions,
        })
        .collect();

    compositor.render_layers(doc.canvas.width, doc.canvas.height, &layers)
}

fn direction_vec(dir: &str) -> [f32; 2] {
    match dir.trim().to_ascii_lowercase().as_str() {
        "right" => [-1.0, 0.0],
        "up" => [0.0, 1.0],
        "down" => [0.0, -1.0],
        _ => [1.0, 0.0], // "left"
    }
}

/// Map an IR `TransitionKind` into zero-cost opacity (`CrossDissolve`) or a WGSL GPU pass.
pub fn transition_to_gpu_params(
    kind: &TransitionKind,
    progress: f32,
    is_in: bool,
) -> Option<GpuTransitionParams> {
    let p = if progress.is_finite() {
        progress.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let fin_clamp = |v: f32, def: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { def };
    match kind {
        TransitionKind::CrossDissolve => None,
        TransitionKind::DipToColor { rgba } => Some(GpuTransitionParams {
            mode: 1,
            progress: p,
            is_in,
            params: [0.0; 4],
            dip_rgba: [
                fin_clamp(rgba[0], 0.0),
                fin_clamp(rgba[1], 0.0),
                fin_clamp(rgba[2], 0.0),
                fin_clamp(rgba[3], 1.0),
            ],
        }),
        TransitionKind::Wipe { angle_deg } => {
            let rad = if angle_deg.is_finite() {
                angle_deg.to_radians()
            } else {
                0.0
            };
            Some(GpuTransitionParams {
                mode: 2,
                progress: p,
                is_in,
                params: [rad.cos(), rad.sin(), 0.025, 0.0],
                dip_rgba: [0.0; 4],
            })
        }
        TransitionKind::Slide { direction } => {
            let d = direction_vec(direction);
            Some(GpuTransitionParams {
                mode: 3,
                progress: p,
                is_in,
                params: [d[0], d[1], 0.0, 0.0],
                dip_rgba: [0.0; 4],
            })
        }
        TransitionKind::Zoom {
            scale_factor,
            blur_strength,
        } => {
            let sf = if scale_factor.is_finite() {
                scale_factor.clamp(0.25, 4.0)
            } else {
                1.85
            };
            let bs = if blur_strength.is_finite() {
                blur_strength.clamp(0.0, 1.0)
            } else {
                0.45
            };
            Some(GpuTransitionParams {
                mode: 4,
                progress: p,
                is_in,
                params: [sf, bs, 0.0, 0.0],
                dip_rgba: [0.0; 4],
            })
        }
        TransitionKind::WhipPan {
            direction,
            blur_strength,
        } => {
            let d = direction_vec(direction);
            let bs = if blur_strength.is_finite() {
                blur_strength.clamp(0.0, 1.0)
            } else {
                0.65
            };
            Some(GpuTransitionParams {
                mode: 5,
                progress: p,
                is_in,
                params: [d[0], d[1], bs, 0.0],
                dip_rgba: [0.0; 4],
            })
        }
        TransitionKind::LumaMatte { softness, invert } => {
            let soft = if softness.is_finite() {
                softness.clamp(0.02, 0.5)
            } else {
                0.18
            };
            Some(GpuTransitionParams {
                mode: 6,
                progress: p,
                is_in,
                params: [soft, if *invert { 1.0 } else { 0.0 }, 0.0, 0.0],
                dip_rgba: [0.0; 4],
            })
        }
    }
}

fn enqueue_transition(
    kind: &TransitionKind,
    progress: f32,
    is_in: bool,
    opacity: &mut f32,
    out: &mut Vec<GpuTransitionParams>,
) {
    if matches!(kind, TransitionKind::CrossDissolve) {
        *opacity *= progress.clamp(0.0, 1.0);
    } else if let Some(gpu_tr) = transition_to_gpu_params(kind, progress, is_in) {
        out.push(gpu_tr);
    }
}
