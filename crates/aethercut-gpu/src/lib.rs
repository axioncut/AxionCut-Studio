//! AetherCut GPU Compositor Core:
//! `wgpu` DX12/Metal/Vulkan device, VRAM arbiter, Linear Rec.709 `Rgba16Float` premultiplied
//! compositing, QOI/PNG inspection encoding, contact sheets, and micro-benchmarking.

pub mod context;
pub mod renderer;
pub mod timeline_render;
pub mod vfx;

pub use context::{GpuAdapterInfo, GpuContext, GpuError, GpuPhase, VramArbiter};
pub use renderer::{
    BenchmarkResult, CompositeLayer, GpuCompositor, GpuTransitionParams, WGSL_LINEAR_TO_SRGB,
    WGSL_RGBA_TO_LINEAR, WGSL_TRANSFORM_BLEND, WGSL_TRANSITIONS, build_contact_sheet, encode_png,
    encode_qoi,
};
pub use timeline_render::{render_timeline_frame, render_timeline_frame_with_fx};
pub use vfx::{
    ColorGradeParams, ColorScopesReport, Lut3d, WGSL_COLOR_GRADE, WGSL_FX_FILTERS,
    compute_color_scopes, compute_shot_color_match, track_point_klt,
};
