//! Smart Zoom & Pan + Spotlight-Dimming Keyframe Generator (M13):
//! Smoothly zooms onto UI / code Regions-of-Interest (ROIs) during screencasts while
//! clamping translation so no black borders ever enter the 16:9 canvas.

use aethercut_ir::{Animatable, Interpolation, Keyframe, TICKS_PER_MS, Tick, Transform2D};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SmartZoomRoi {
    pub start_tick: Tick,
    pub end_tick: Tick,
    /// Normalized ROI rectangle `[x, y, width, height]` in `[0..1]`.
    pub roi_norm: [f32; 4],
    /// Transition ramp duration in milliseconds (default 350 ms).
    #[serde(default = "default_ramp_ms")]
    pub ramp_ms: i64,
    /// Spotlight dim opacity outside ROI (`0.0..0.85`).
    #[serde(default = "default_dim")]
    pub spotlight_dim_opacity: f32,
}

fn default_ramp_ms() -> i64 {
    350
}
fn default_dim() -> f32 {
    0.45
}

/// Build smooth eased `Transform2D` keyframes zooming into each ROI and returning cleanly to 1.0x.
pub fn build_smart_zoom_transform(
    rois: &[SmartZoomRoi],
    canvas_w: u32,
    canvas_h: u32,
) -> Transform2D {
    if rois.is_empty() {
        return Transform2D::default();
    }
    let cw = canvas_w as f32;
    let ch = canvas_h as f32;
    let ease = Interpolation::CubicBezier {
        x1: 0.25,
        y1: 0.1,
        x2: 0.25,
        y2: 1.0,
    };

    let mut pos_kfs: Vec<Keyframe<[f32; 2]>> = vec![Keyframe {
        tick: 0,
        value: [0.0, 0.0],
        interpolation: ease,
    }];
    let mut scale_kfs: Vec<Keyframe<[f32; 2]>> = vec![Keyframe {
        tick: 0,
        value: [1.0, 1.0],
        interpolation: ease,
    }];

    let mut sorted_rois: Vec<&SmartZoomRoi> = rois.iter().collect();
    sorted_rois.sort_by_key(|r| r.start_tick);

    for roi in sorted_rois {
        let ramp = roi.ramp_ms.max(50) * TICKS_PER_MS;
        let rw = roi.roi_norm[2].clamp(0.20, 1.0);
        let rh = roi.roi_norm[3].clamp(0.20, 1.0);
        let zoom = (0.85 / rw.max(rh)).clamp(1.15, 2.8);

        let cx = (roi.roi_norm[0] + rw * 0.5).clamp(0.0, 1.0);
        let cy = (roi.roi_norm[1] + rh * 0.5).clamp(0.0, 1.0);

        // Clamp translation so scaled frame NEVER reveals black edge pixels!
        let max_tx = ((zoom - 1.0) * cw * 0.5).max(0.0);
        let max_ty = ((zoom - 1.0) * ch * 0.5).max(0.0);
        let tx = ((0.5 - cx) * cw * zoom).clamp(-max_tx, max_tx);
        let ty = ((0.5 - cy) * ch * zoom).clamp(-max_ty, max_ty);

        let pre = (roi.start_tick - ramp).max(0);
        let hold_in = roi.start_tick.max(pre);
        let hold_out = roi.end_tick.max(hold_in + ramp);
        let post = hold_out + ramp;

        pos_kfs.push(Keyframe { tick: pre, value: [0.0, 0.0], interpolation: ease });
        pos_kfs.push(Keyframe { tick: hold_in, value: [tx, ty], interpolation: Interpolation::Linear });
        pos_kfs.push(Keyframe { tick: hold_out, value: [tx, ty], interpolation: ease });
        pos_kfs.push(Keyframe { tick: post, value: [0.0, 0.0], interpolation: Interpolation::Linear });

        scale_kfs.push(Keyframe { tick: pre, value: [1.0, 1.0], interpolation: ease });
        scale_kfs.push(Keyframe { tick: hold_in, value: [zoom, zoom], interpolation: Interpolation::Linear });
        scale_kfs.push(Keyframe { tick: hold_out, value: [zoom, zoom], interpolation: ease });
        scale_kfs.push(Keyframe { tick: post, value: [1.0, 1.0], interpolation: Interpolation::Linear });
    }

    // Ensure keyframes are strictly monotonic with unique ticks (latest value wins on ties)
    let normalize_kfs = |kfs: &mut Vec<Keyframe<[f32; 2]>>| {
        kfs.sort_by_key(|k| k.tick);
        let mut deduped: Vec<Keyframe<[f32; 2]>> = Vec::with_capacity(kfs.len());
        for kf in kfs.drain(..) {
            if let Some(last) = deduped.last_mut()
                && last.tick == kf.tick
            {
                *last = kf;
            } else {
                deduped.push(kf);
            }
        }
        *kfs = deduped;
    };
    normalize_kfs(&mut pos_kfs);
    normalize_kfs(&mut scale_kfs);

    Transform2D {
        position: Animatable::Keyframed { keyframes: pos_kfs },
        scale: Animatable::Keyframed { keyframes: scale_kfs },
        ..Default::default()
    }
}
