//! Parameter contracts, Diagnostic QA Metrics, Auto-Placement Presets & Agent Suggestions.

use aethercut_ir::{Animatable, Transform2D};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum KeyMode {
    Green,
    Blue,
}

impl Default for KeyMode {
    fn default() -> Self {
        Self::Green
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DespillMethod {
    LumaPreservingAverage,
    LumaPreservingMax,
}

impl Default for DespillMethod {
    fn default() -> Self {
        Self::LumaPreservingAverage
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DiagViewMode {
    Final = 0,
    AlphaMatte = 1,
    StatusMap = 2,
    Checkerboard = 3,
    FourUpSplit = 4,
    KeyedRgba = 5,
}

impl Default for DiagViewMode {
    fn default() -> Self {
        Self::Final
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChromaKeyParams {
    #[serde(default)]
    pub key_mode: KeyMode,
    /// Estimated screen RGB in `[0.0..1.0]` (sRGB encoded).
    #[serde(default = "default_green_key")]
    pub key_color: [f32; 3],
    #[serde(default = "default_half")]
    pub screen_balance: f32,
    /// Enables IBK foreground-isolated push-pull screen field estimation for uneven lighting.
    #[serde(default = "default_true")]
    pub use_ibk: bool,
    /// Decoupled key-branch bilateral denoise strength `[0..1]` (never blurs visible RGB!).
    #[serde(default = "default_denoise")]
    pub key_denoise_strength: f32,
    /// Highlight soft-knee protection against holes in bright white glasses/skin reflections.
    #[serde(default = "default_one")]
    pub highlight_knee: f32,
    #[serde(default = "default_clip_black")]
    pub clip_black: f32,
    #[serde(default = "default_clip_white")]
    pub clip_white: f32,
    #[serde(default = "default_one")]
    pub matte_gamma: f32,
    /// Core-only choke in pixels (`-4.0..4.0`); negative erodes core inward, never destroys hair!
    #[serde(default)]
    pub choke_px: f32,
    #[serde(default)]
    pub despill_method: DespillMethod,
    #[serde(default = "default_despill")]
    pub despill_strength: f32,
    #[serde(default = "default_luma_restore")]
    pub despill_luma_restore: f32,
    /// Inner-edge light wrap intensity `[0..1]`.
    #[serde(default = "default_light_wrap")]
    pub light_wrap_intensity: f32,
    #[serde(default = "default_light_wrap_radius")]
    pub light_wrap_radius_px: i32,
    /// Optional grounding soft shadow behind presenter silhouette (ideal over white slides!).
    #[serde(default = "default_shadow_opacity")]
    pub soft_shadow_opacity: f32,
    #[serde(default = "default_shadow_radius")]
    pub soft_shadow_radius_px: i32,
    #[serde(default = "default_shadow_offset")]
    pub shadow_offset_px: [f32; 2],
    /// Normalized active box `[left, top, right, bottom]` outside which alpha is forced to 0.
    #[serde(default = "default_full_box")]
    pub garbage_box: [f32; 4],
    /// Optional holdout box `[left, top, right, bottom]` inside which alpha is forced to 1.
    #[serde(default)]
    pub holdout_box: [f32; 4],
}

fn default_green_key() -> [f32; 3] {
    [0.14, 0.76, 0.16]
}
fn default_half() -> f32 {
    0.5
}
fn default_true() -> bool {
    true
}
fn default_denoise() -> f32 {
    0.35
}
fn default_one() -> f32 {
    1.0
}
fn default_clip_black() -> f32 {
    0.08
}
fn default_clip_white() -> f32 {
    0.86
}
fn default_despill() -> f32 {
    0.85
}
fn default_luma_restore() -> f32 {
    0.85
}
fn default_light_wrap() -> f32 {
    0.18
}
fn default_light_wrap_radius() -> i32 {
    10
}
fn default_shadow_opacity() -> f32 {
    0.22
}
fn default_shadow_radius() -> i32 {
    12
}
fn default_shadow_offset() -> [f32; 2] {
    [8.0, 10.0]
}
fn default_full_box() -> [f32; 4] {
    [0.0, 0.0, 1.0, 1.0]
}

impl Default for ChromaKeyParams {
    fn default() -> Self {
        Self {
            key_mode: KeyMode::Green,
            key_color: default_green_key(),
            screen_balance: default_half(),
            use_ibk: true,
            key_denoise_strength: default_denoise(),
            highlight_knee: 1.0,
            clip_black: default_clip_black(),
            clip_white: default_clip_white(),
            matte_gamma: 1.0,
            choke_px: 0.0,
            despill_method: DespillMethod::LumaPreservingAverage,
            despill_strength: default_despill(),
            despill_luma_restore: default_luma_restore(),
            light_wrap_intensity: default_light_wrap(),
            light_wrap_radius_px: default_light_wrap_radius(),
            soft_shadow_opacity: default_shadow_opacity(),
            soft_shadow_radius_px: default_shadow_radius(),
            shadow_offset_px: default_shadow_offset(),
            garbage_box: default_full_box(),
            holdout_box: [0.0, 0.0, 0.0, 0.0],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AlphaBoundingBox {
    pub min_x_norm: f32,
    pub max_x_norm: f32,
    pub min_y_norm: f32,
    pub max_y_norm: f32,
    pub valid: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ChromaDiagMetrics {
    pub bg_residual_alpha_pct: f32,
    pub fg_core_hole_pct: f32,
    pub edge_spill_score: f32,
    pub fg_coverage_pct: f32,
    pub alpha_bbox: AlphaBoundingBox,
    /// Actionable parameter delta hints so an AI agent can self-correct in 1-2 iterations!
    pub suggested_adjustments: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PresenterLayoutPreset {
    PresenterFull,
    PipBottomRight,
    PipBottomLeft,
    SplitExplainRight,
}

/// Compute exact `Transform2D` placing the keyed presenter cleanly using their real GPU `AlphaBoundingBox`.
pub fn compute_presenter_transform(
    bbox: AlphaBoundingBox,
    canvas_w: u32,
    canvas_h: u32,
    preset: PresenterLayoutPreset,
) -> Transform2D {
    let cw = canvas_w as f32;
    let ch = canvas_h as f32;
    let cx = if bbox.valid {
        0.5 * (bbox.min_x_norm + bbox.max_x_norm)
    } else {
        0.5
    };
    let cy = if bbox.valid {
        0.5 * (bbox.min_y_norm + bbox.max_y_norm)
    } else {
        0.5
    };
    let bh = if bbox.valid {
        (bbox.max_y_norm - bbox.min_y_norm).max(0.15)
    } else {
        0.7
    };

    match preset {
        PresenterLayoutPreset::PresenterFull => Transform2D {
            position: Animatable::Static([(0.5 - cx) * cw, (0.55 - cy) * ch]),
            scale: Animatable::Static([1.0, 1.0]),
            ..Default::default()
        },
        PresenterLayoutPreset::PipBottomRight => {
            let target_h = 0.52;
            let s = (target_h / bh).clamp(0.35, 0.75);
            let target_cx = 0.80;
            let target_bottom = 0.98;
            let cur_bottom_offset = if bbox.valid { bbox.max_y_norm - 0.5 } else { 0.45 };
            let cur_cx_offset = cx - 0.5;
            let pos_x = (target_cx - 0.5) * cw - cur_cx_offset * cw * s;
            let pos_y = (target_bottom - 0.5) * ch - cur_bottom_offset * ch * s;
            Transform2D {
                position: Animatable::Static([pos_x, pos_y]),
                scale: Animatable::Static([s, s]),
                ..Default::default()
            }
        }
        PresenterLayoutPreset::PipBottomLeft => {
            let target_h = 0.52;
            let s = (target_h / bh).clamp(0.35, 0.75);
            let target_cx = 0.20;
            let target_bottom = 0.98;
            let cur_bottom_offset = if bbox.valid { bbox.max_y_norm - 0.5 } else { 0.45 };
            let cur_cx_offset = cx - 0.5;
            let pos_x = (target_cx - 0.5) * cw - cur_cx_offset * cw * s;
            let pos_y = (target_bottom - 0.5) * ch - cur_bottom_offset * ch * s;
            Transform2D {
                position: Animatable::Static([pos_x, pos_y]),
                scale: Animatable::Static([s, s]),
                ..Default::default()
            }
        }
        PresenterLayoutPreset::SplitExplainRight => {
            let s = 0.78;
            let pos_x = 0.28 * cw - (cx - 0.5) * cw * s;
            let pos_y = 0.05 * ch;
            Transform2D {
                position: Animatable::Static([pos_x, pos_y]),
                scale: Animatable::Static([s, s]),
                ..Default::default()
            }
        }
    }
}
