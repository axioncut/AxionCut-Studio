//! Timeline-to-GPU frame evaluator connecting `ProjectDocument` + `DecoderPool` + `GpuCompositor`.

use crate::context::GpuError;
use crate::renderer::{CompositeLayer, GpuCompositor};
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
            let mut pos = clip.transform.position.evaluate(local_tick);

            // Evaluate Transition In (CrossDissolve / DipToColor / Wipe / Slide)
            if let Some(ref tr_in) = clip.transition_in
                && local_tick < tr_in.duration_ticks
                && tr_in.duration_ticks > 0
            {
                let progress = ((local_tick as f32) / (tr_in.duration_ticks as f32)).clamp(0.0, 1.0);
                apply_transition(
                    &mut frame,
                    &mut opacity,
                    &mut pos,
                    doc.canvas.width as f32,
                    doc.canvas.height as f32,
                    &tr_in.kind,
                    progress,
                    true,
                );
            }

            // Evaluate Transition Out (CrossDissolve / DipToColor / Wipe / Slide)
            if let Some(ref tr_out) = clip.transition_out {
                let remaining = clip.duration - local_tick;
                if remaining < tr_out.duration_ticks && tr_out.duration_ticks > 0 {
                    let progress =
                        ((remaining as f32) / (tr_out.duration_ticks as f32)).clamp(0.0, 1.0);
                    apply_transition(
                        &mut frame,
                        &mut opacity,
                        &mut pos,
                        doc.canvas.width as f32,
                        doc.canvas.height as f32,
                        &tr_out.kind,
                        progress,
                        false,
                    );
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
        })
        .collect();

    compositor.render_layers(doc.canvas.width, doc.canvas.height, &layers)
}

/// Apply `CrossDissolve`, `DipToColor { rgba }`, `Wipe { angle_deg }`, or `Slide { direction }`
/// to a decoded RGBA8 clip frame + transform state.
#[allow(clippy::too_many_arguments)]
fn apply_transition(
    frame: &mut DecodedVideoFrame,
    opacity: &mut f32,
    pos: &mut [f32; 2],
    canvas_w: f32,
    canvas_h: f32,
    kind: &TransitionKind,
    progress: f32,
    is_in: bool,
) {
    let p = progress.clamp(0.0, 1.0);
    match kind {
        TransitionKind::CrossDissolve => {
            *opacity *= p;
        }
        TransitionKind::DipToColor { rgba } => {
            // Blend clip pixels from target dip color (p = 0) into source image (p = 1)
            let cr = (rgba[0].clamp(0.0, 1.0) * 255.0).round();
            let cg = (rgba[1].clamp(0.0, 1.0) * 255.0).round();
            let cb = (rgba[2].clamp(0.0, 1.0) * 255.0).round();
            let ca = (rgba[3].clamp(0.0, 1.0) * 255.0).round();
            let inv = 1.0 - p;
            for px in frame.rgba.as_chunks_mut::<4>().0 {
                px[0] = (px[0] as f32 * p + cr * inv).clamp(0.0, 255.0) as u8;
                px[1] = (px[1] as f32 * p + cg * inv).clamp(0.0, 255.0) as u8;
                px[2] = (px[2] as f32 * p + cb * inv).clamp(0.0, 255.0) as u8;
                px[3] = (px[3] as f32 * p + ca * inv).clamp(0.0, 255.0) as u8;
            }
        }
        TransitionKind::Wipe { angle_deg } => {
            let w = frame.width as usize;
            let h = frame.height as usize;
            if w == 0 || h == 0 || frame.rgba.len() < w * h * 4 {
                return;
            }
            let rad = angle_deg.to_radians();
            let dx = rad.cos();
            let dy = rad.sin();
            let min_proj = dx.min(0.0) + dy.min(0.0);
            let max_proj = dx.max(0.0) + dy.max(0.0);
            let span = (max_proj - min_proj).max(1e-5);
            let feather = 0.02f32;
            let inv_w = 1.0 / (w as f32);
            let inv_h = 1.0 / (h as f32);
            for y in 0..h {
                let ny = (y as f32 + 0.5) * inv_h;
                let row_off = y * w * 4;
                for x in 0..w {
                    let nx = (x as f32 + 0.5) * inv_w;
                    let proj = (nx * dx + ny * dy - min_proj) / span;
                    let mask = ((p - proj) / feather + 0.5).clamp(0.0, 1.0);
                    let a_idx = row_off + x * 4 + 3;
                    frame.rgba[a_idx] = ((frame.rgba[a_idx] as f32) * mask).round() as u8;
                }
            }
        }
        TransitionKind::Slide { direction } => {
            let ease = 1.0 - (1.0 - p) * (1.0 - p);
            let remaining = 1.0 - ease;
            let sign = if is_in { -1.0 } else { 1.0 };
            match direction.to_ascii_lowercase().as_str() {
                "right" => pos[0] -= sign * canvas_w * remaining,
                "up" => pos[1] += sign * canvas_h * remaining,
                "down" => pos[1] -= sign * canvas_h * remaining,
                _ => pos[0] += sign * canvas_w * remaining,
            }
        }
    }
}
