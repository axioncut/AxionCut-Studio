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
    let mut decoded_frames: Vec<(
        DecodedVideoFrame,
        [f32; 2],
        [f32; 2],
        f32,
        [f32; 2],
        [f32; 4],
        f32,
        aethercut_ir::BlendMode,
        Option<ColorGradeParams>,
    )> = Vec::new();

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
            let src_tick = clip.source_in + local_tick;

            let mut frame = decoder_pool.decode_video_at(
                &asset.path,
                &asset.sha256,
                v_idx,
                src_tick,
                index_store,
            )?;
            fx_hook(clip, &mut frame);

            let mut opacity = clip.transform.opacity.evaluate(local_tick).clamp(0.0, 1.0);

            // Evaluate Transition In (CrossDissolve / DipToColor fade-in)
            if let Some(ref tr_in) = clip.transition_in {
                if local_tick < tr_in.duration_ticks && tr_in.duration_ticks > 0 {
                    let progress = (local_tick as f32) / (tr_in.duration_ticks as f32);
                    match tr_in.kind {
                        TransitionKind::CrossDissolve | TransitionKind::DipToColor { .. } => {
                            opacity *= progress.clamp(0.0, 1.0);
                        }
                        _ => {}
                    }
                }
            }

            // Evaluate Transition Out
            if let Some(ref tr_out) = clip.transition_out {
                let remaining = clip.duration - local_tick;
                if remaining < tr_out.duration_ticks && tr_out.duration_ticks > 0 {
                    let progress = (remaining as f32) / (tr_out.duration_ticks as f32);
                    match tr_out.kind {
                        TransitionKind::CrossDissolve | TransitionKind::DipToColor { .. } => {
                            opacity *= progress.clamp(0.0, 1.0);
                        }
                        _ => {}
                    }
                }
            }

            let color_grade = clip
                .fx_graph
                .nodes
                .iter()
                .find(|n| n.enabled && matches!(n.op, EffectOp::ColorGradePrimary))
                .and_then(|n| serde_json::from_value::<ColorGradeParams>(n.params.clone()).ok());

            decoded_frames.push((
                frame,
                clip.transform.position.evaluate(local_tick),
                clip.transform.scale.evaluate(local_tick),
                clip.transform.rotation_deg.evaluate(local_tick),
                clip.transform.anchor,
                clip.transform.crop,
                opacity,
                clip.blend_mode,
                color_grade,
            ));
        }
    }

    let layers: Vec<CompositeLayer<'_>> = decoded_frames
        .iter()
        .map(|(f, pos, scale, rot, anchor, crop, opacity, blend, grade)| CompositeLayer {
            width: f.width,
            height: f.height,
            rgba8: &f.rgba,
            pos_px: *pos,
            scale: *scale,
            rotation_deg: *rot,
            anchor: *anchor,
            crop: *crop,
            opacity: *opacity,
            blend_mode: *blend,
            color_grade: grade.clone(),
        })
        .collect();

    compositor.render_layers(doc.canvas.width, doc.canvas.height, &layers)
}
