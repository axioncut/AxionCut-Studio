//! AetherCut GPU Compositor Core:
//! `wgpu` DX12/Metal/Vulkan device, VRAM arbiter, Linear Rec.709 `Rgba16Float` premultiplied
//! compositing, QOI/PNG inspection encoding, contact sheets, and micro-benchmarking.

pub mod context;
pub mod renderer;
pub mod timeline_render;

pub use context::{GpuAdapterInfo, GpuContext, GpuError, GpuPhase, VramArbiter};
pub use renderer::{
    BenchmarkResult, CompositeLayer, GpuCompositor, WGSL_LINEAR_TO_SRGB, WGSL_RGBA_TO_LINEAR,
    WGSL_TRANSFORM_BLEND, build_contact_sheet, encode_png, encode_qoi,
};
pub use timeline_render::render_timeline_frame;
