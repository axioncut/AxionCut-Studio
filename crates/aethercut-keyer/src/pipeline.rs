//! 8-Pass WGSL GPU Chroma Keying Pipeline executed on `wgpu` (GTX 1660 Ti / Metal / Vulkan).

use crate::params::{
    AlphaBoundingBox, ChromaDiagMetrics, ChromaKeyParams, DespillMethod, DiagViewMode, KeyMode,
};
use aethercut_gpu::{GpuContext, GpuError, GpuPhase, WGSL_RGBA_TO_LINEAR};
use bytemuck::{Pod, Zeroable};

pub const WGSL_KEY_DENOISE: &str = include_str!("../../../shaders/keyer/01_key_denoise.wgsl");
pub const WGSL_IBK_SCREEN: &str = include_str!("../../../shaders/keyer/02_ibk_screen_model.wgsl");
pub const WGSL_DUAL_MATTE: &str = include_str!("../../../shaders/keyer/03_dual_matte.wgsl");
pub const WGSL_MATTE_REFINE: &str = include_str!("../../../shaders/keyer/04_matte_refine.wgsl");
pub const WGSL_DESPILL: &str = include_str!("../../../shaders/keyer/05_despill_premult.wgsl");
pub const WGSL_COMP: &str = include_str!("../../../shaders/keyer/06_lightwrap_shadow_comp.wgsl");
pub const WGSL_DIAG: &str = include_str!("../../../shaders/keyer/07_chroma_diag.wgsl");

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DenoiseUniforms {
    sigma_color: f32,
    strength: f32,
    _pad0: u32,
    _pad1: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct IbkUniforms {
    key_color: [f32; 3],
    screen_balance: f32,
    key_mode: u32,
    use_ibk: u32,
    step_radius: i32,
    _pad0: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DualMatteUniforms {
    key_color: [f32; 3],
    screen_balance: f32,
    key_mode: u32,
    highlight_knee: f32,
    core_gain: f32,
    _pad0: u32,
    garbage_box: [f32; 4],
    holdout_box: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct RefineUniforms {
    clip_black: f32,
    clip_white: f32,
    matte_gamma: f32,
    choke_px: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DespillUniforms {
    key_mode: u32,
    despill_method: u32,
    strength: f32,
    luma_restore: f32,
    bg_tint: [f32; 3],
    bg_tint_strength: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CompUniforms {
    light_wrap_intensity: f32,
    light_wrap_radius_px: i32,
    soft_shadow_opacity: f32,
    soft_shadow_radius_px: i32,
    shadow_offset_px: [f32; 2],
    view_mode: u32,
    _pad0: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct RawDiagMetrics {
    total_pixels: u32,
    bg_pixels: u32,
    bg_noise_pixels: u32,
    fg_core_pixels: u32,
    fg_hole_pixels: u32,
    edge_pixels: u32,
    edge_spill_fixed_sum: u32,
    bbox_min_x: u32,
    bbox_max_x: u32,
    bbox_min_y: u32,
    bbox_max_y: u32,
    _pad0: u32,
}

pub struct ChromaKeyOutput {
    pub width: u32,
    pub height: u32,
    pub rgba8: Vec<u8>,
    pub metrics: ChromaDiagMetrics,
}

pub struct GpuChromaKeyer {
    pipe_bg_to_linear: wgpu::ComputePipeline,
    pipe_denoise: wgpu::ComputePipeline,
    pipe_ibk_isolate: wgpu::ComputePipeline,
    pipe_ibk_inpaint: wgpu::ComputePipeline,
    pipe_dual_matte: wgpu::ComputePipeline,
    pipe_refine: wgpu::ComputePipeline,
    pipe_despill: wgpu::ComputePipeline,
    pipe_comp: wgpu::ComputePipeline,
    pipe_diag: wgpu::ComputePipeline,
}

impl GpuChromaKeyer {
    pub fn new(ctx: &GpuContext) -> Self {
        let make = |label: &str, wgsl: &str, entry: &str| {
            let module = ctx.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(wgsl.into()),
            });
            ctx.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(label),
                layout: None,
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };

        Self {
            pipe_bg_to_linear: make("keyer_bg_to_linear", WGSL_RGBA_TO_LINEAR, "main"),
            pipe_denoise: make("keyer_denoise", WGSL_KEY_DENOISE, "main"),
            pipe_ibk_isolate: make("keyer_ibk_isolate", WGSL_IBK_SCREEN, "isolate_fg"),
            pipe_ibk_inpaint: make("keyer_ibk_inpaint", WGSL_IBK_SCREEN, "inpaint_step"),
            pipe_dual_matte: make("keyer_dual_matte", WGSL_DUAL_MATTE, "main"),
            pipe_refine: make("keyer_matte_refine", WGSL_MATTE_REFINE, "main"),
            pipe_despill: make("keyer_despill_premult", WGSL_DESPILL, "main"),
            pipe_comp: make("keyer_lightwrap_comp", WGSL_COMP, "main"),
            pipe_diag: make("keyer_diag_u32", WGSL_DIAG, "main"),
        }
    }

    /// Execute the full 8-pass GPU chroma keyer on `fg_rgba8` over `bg_rgba8` (`width x height`).
    #[allow(clippy::too_many_arguments)]
    pub fn run(
        &self,
        ctx: &GpuContext,
        width: u32,
        height: u32,
        fg_rgba8: &[u8],
        bg_rgba8: &[u8],
        params: &ChromaKeyParams,
        view_mode: DiagViewMode,
    ) -> Result<ChromaKeyOutput, GpuError> {
        ctx.arbiter.set_phase(GpuPhase::RenderExport);
        let tex_f16 = (width as u64) * (height as u64) * 8;
        let tex_u8 = (width as u64) * (height as u64) * 4;
        let reserve = tex_f16 * 7 + tex_u8 * 3;
        ctx.arbiter.try_reserve(reserve)?;
        let res = self.run_inner(ctx, width, height, fg_rgba8, bg_rgba8, params, view_mode);
        ctx.arbiter.release(reserve);
        res
    }

    #[allow(clippy::too_many_arguments)]
    fn run_inner(
        &self,
        ctx: &GpuContext,
        width: u32,
        height: u32,
        fg_rgba8: &[u8],
        bg_rgba8: &[u8],
        params: &ChromaKeyParams,
        view_mode: DiagViewMode,
    ) -> Result<ChromaKeyOutput, GpuError> {
        let dev = &ctx.device;
        let queue = &ctx.queue;
        let wg_x = width.div_ceil(16);
        let wg_y = height.div_ceil(16);

        let mk_tex = |label: &str, format: wgpu::TextureFormat, usage: wgpu::TextureUsages| {
            dev.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };

        let upload_u8 = |tex: &wgpu::Texture, data: &[u8]| {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width * 4),
                    rows_per_image: Some(height),
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
        };

        let mk_uni = |label: &str, bytes: &[u8]| {
            let b = dev.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: bytes.len() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            queue.write_buffer(&b, 0, bytes);
            b
        };

        let f16_usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING;
        let fg_u8 = mk_tex("fg_u8", wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST);
        let bg_u8 = mk_tex("bg_u8", wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST);
        upload_u8(&fg_u8, fg_rgba8);
        upload_u8(&bg_u8, bg_rgba8);

        let bg_lin = mk_tex("bg_lin", wgpu::TextureFormat::Rgba16Float, f16_usage);
        let key_branch = mk_tex("key_branch", wgpu::TextureFormat::Rgba16Float, f16_usage);
        let mut ibk_a = mk_tex("ibk_a", wgpu::TextureFormat::Rgba16Float, f16_usage);
        let mut ibk_b = mk_tex("ibk_b", wgpu::TextureFormat::Rgba16Float, f16_usage);
        let dual_matte = mk_tex("dual_matte", wgpu::TextureFormat::Rgba16Float, f16_usage);
        let final_matte = mk_tex("final_matte", wgpu::TextureFormat::Rgba16Float, f16_usage);
        let premult_fg = mk_tex("premult_fg", wgpu::TextureFormat::Rgba16Float, f16_usage);
        let out_u8 = mk_tex("keyer_out_u8", wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC);

        let fg_u8_v = fg_u8.create_view(&Default::default());
        let bg_u8_v = bg_u8.create_view(&Default::default());
        let bg_lin_v = bg_lin.create_view(&Default::default());
        let key_branch_v = key_branch.create_view(&Default::default());
        let dual_matte_v = dual_matte.create_view(&Default::default());
        let final_matte_v = final_matte.create_view(&Default::default());
        let premult_fg_v = premult_fg.create_view(&Default::default());
        let out_u8_v = out_u8.create_view(&Default::default());

        let key_mode_u32 = match params.key_mode {
            KeyMode::Green => 0,
            KeyMode::Blue => 1,
        };

        let mut enc = dev.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("chroma_keyer_encoder"),
        });

        // 0) Convert BG sRGB -> Linear Rec.709
        {
            let bg = dev.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &self.pipe_bg_to_linear.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&bg_u8_v) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&bg_lin_v) },
                ],
            });
            let mut cp = enc.begin_compute_pass(&Default::default());
            cp.set_pipeline(&self.pipe_bg_to_linear);
            cp.set_bind_group(0, &bg, &[]);
            cp.dispatch_workgroups(wg_x, wg_y, 1);
        }

        // 1) Key-Branch Bilateral Denoise (Perceptual Space)
        let u_denoise = mk_uni(
            "u_denoise",
            bytemuck::bytes_of(&DenoiseUniforms {
                sigma_color: 0.08,
                strength: params.key_denoise_strength,
                _pad0: 0,
                _pad1: 0,
            }),
        );
        {
            let bg = dev.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &self.pipe_denoise.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&fg_u8_v) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&key_branch_v) },
                    wgpu::BindGroupEntry { binding: 2, resource: u_denoise.as_entire_binding() },
                ],
            });
            let mut cp = enc.begin_compute_pass(&Default::default());
            cp.set_pipeline(&self.pipe_denoise);
            cp.set_bind_group(0, &bg, &[]);
            cp.dispatch_workgroups(wg_x, wg_y, 1);
        }

        // 2a) IBK FG-Isolation -> ibk_a
        let u_ibk_iso = mk_uni(
            "u_ibk_iso",
            bytemuck::bytes_of(&IbkUniforms {
                key_color: params.key_color,
                screen_balance: params.screen_balance,
                key_mode: key_mode_u32,
                use_ibk: if params.use_ibk { 1 } else { 0 },
                step_radius: 1,
                _pad0: 0,
            }),
        );
        {
            let ibk_a_v = ibk_a.create_view(&Default::default());
            let bg = dev.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &self.pipe_ibk_isolate.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&key_branch_v) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&ibk_a_v) },
                    wgpu::BindGroupEntry { binding: 2, resource: u_ibk_iso.as_entire_binding() },
                ],
            });
            let mut cp = enc.begin_compute_pass(&Default::default());
            cp.set_pipeline(&self.pipe_ibk_isolate);
            cp.set_bind_group(0, &bg, &[]);
            cp.dispatch_workgroups(wg_x, wg_y, 1);
        }

        // 2b) IBK Multi-Scale Diffusion Inpainting (coarse-to-fine radii) when IBK enabled
        let mut _ibk_unis = Vec::new();
        if params.use_ibk {
            for radius in [64i32, 32, 16, 8, 4, 2] {
                let u_step = mk_uni(
                    "u_ibk_step",
                    bytemuck::bytes_of(&IbkUniforms {
                        key_color: params.key_color,
                        screen_balance: params.screen_balance,
                        key_mode: key_mode_u32,
                        use_ibk: 1,
                        step_radius: radius,
                        _pad0: 0,
                    }),
                );
                let src_v = ibk_a.create_view(&Default::default());
                let dst_v = ibk_b.create_view(&Default::default());
                let bg = dev.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: &self.pipe_ibk_inpaint.get_bind_group_layout(0),
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&src_v) },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&dst_v) },
                        wgpu::BindGroupEntry { binding: 2, resource: u_step.as_entire_binding() },
                    ],
                });
                {
                    let mut cp = enc.begin_compute_pass(&Default::default());
                    cp.set_pipeline(&self.pipe_ibk_inpaint);
                    cp.set_bind_group(0, &bg, &[]);
                    cp.dispatch_workgroups(wg_x, wg_y, 1);
                }
                std::mem::swap(&mut ibk_a, &mut ibk_b);
                _ibk_unis.push(u_step);
            }
        }
        let screen_field_v = ibk_a.create_view(&Default::default());

        // 3) Dual Matte (Soft Edge + Core + Highlight Soft-Knee + Garbage/Holdout)
        let u_dual = mk_uni(
            "u_dual",
            bytemuck::bytes_of(&DualMatteUniforms {
                key_color: params.key_color,
                screen_balance: params.screen_balance,
                key_mode: key_mode_u32,
                highlight_knee: params.highlight_knee,
                core_gain: 1.8,
                _pad0: 0,
                garbage_box: params.garbage_box,
                holdout_box: params.holdout_box,
            }),
        );
        {
            let bg = dev.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &self.pipe_dual_matte.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&key_branch_v) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&screen_field_v) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&dual_matte_v) },
                    wgpu::BindGroupEntry { binding: 3, resource: u_dual.as_entire_binding() },
                ],
            });
            let mut cp = enc.begin_compute_pass(&Default::default());
            cp.set_pipeline(&self.pipe_dual_matte);
            cp.set_bind_group(0, &bg, &[]);
            cp.dispatch_workgroups(wg_x, wg_y, 1);
        }

        // 4) Strict Core-Only vs Soft-Only Matte Refinement
        let u_refine = mk_uni(
            "u_refine",
            bytemuck::bytes_of(&RefineUniforms {
                clip_black: params.clip_black,
                clip_white: params.clip_white,
                matte_gamma: params.matte_gamma,
                choke_px: params.choke_px,
            }),
        );
        {
            let bg = dev.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &self.pipe_refine.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&dual_matte_v) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&final_matte_v) },
                    wgpu::BindGroupEntry { binding: 2, resource: u_refine.as_entire_binding() },
                ],
            });
            let mut cp = enc.begin_compute_pass(&Default::default());
            cp.set_pipeline(&self.pipe_refine);
            cp.set_bind_group(0, &bg, &[]);
            cp.dispatch_workgroups(wg_x, wg_y, 1);
        }

        // 5) IDT + Luma-Preserving Despill + Mandatory Premultiply Alpha
        let u_despill = mk_uni(
            "u_despill",
            bytemuck::bytes_of(&DespillUniforms {
                key_mode: key_mode_u32,
                despill_method: match params.despill_method {
                    DespillMethod::LumaPreservingAverage => 0,
                    DespillMethod::LumaPreservingMax => 1,
                },
                strength: params.despill_strength,
                luma_restore: params.despill_luma_restore,
                bg_tint: [0.5, 0.5, 0.5],
                bg_tint_strength: 0.05,
            }),
        );
        {
            let bg = dev.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &self.pipe_despill.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&fg_u8_v) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&final_matte_v) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&premult_fg_v) },
                    wgpu::BindGroupEntry { binding: 3, resource: u_despill.as_entire_binding() },
                ],
            });
            let mut cp = enc.begin_compute_pass(&Default::default());
            cp.set_pipeline(&self.pipe_despill);
            cp.set_bind_group(0, &bg, &[]);
            cp.dispatch_workgroups(wg_x, wg_y, 1);
        }

        // 6) Soft Shadow + Porter-Duff Over + Inner-Edge Light Wrap -> sRGB RGBA8
        let u_comp = mk_uni(
            "u_comp",
            bytemuck::bytes_of(&CompUniforms {
                light_wrap_intensity: params.light_wrap_intensity,
                light_wrap_radius_px: params.light_wrap_radius_px,
                soft_shadow_opacity: params.soft_shadow_opacity,
                soft_shadow_radius_px: params.soft_shadow_radius_px,
                shadow_offset_px: params.shadow_offset_px,
                view_mode: view_mode as u32,
                _pad0: 0,
            }),
        );
        {
            let bg = dev.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &self.pipe_comp.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&bg_lin_v) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&premult_fg_v) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&final_matte_v) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&fg_u8_v) },
                    wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&out_u8_v) },
                    wgpu::BindGroupEntry { binding: 5, resource: u_comp.as_entire_binding() },
                ],
            });
            let mut cp = enc.begin_compute_pass(&Default::default());
            cp.set_pipeline(&self.pipe_comp);
            cp.set_bind_group(0, &bg, &[]);
            cp.dispatch_workgroups(wg_x, wg_y, 1);
        }

        // 7) Deterministic u32 Fixed-Point Diagnostic Reduction + Alpha Bounding Box
        let init_metrics = RawDiagMetrics {
            total_pixels: 0,
            bg_pixels: 0,
            bg_noise_pixels: 0,
            fg_core_pixels: 0,
            fg_hole_pixels: 0,
            edge_pixels: 0,
            edge_spill_fixed_sum: 0,
            bbox_min_x: width,
            bbox_max_x: 0,
            bbox_min_y: height,
            bbox_max_y: 0,
            _pad0: 0,
        };
        let metrics_buf = dev.create_buffer(&wgpu::BufferDescriptor {
            label: Some("diag_metrics_gpu"),
            size: std::mem::size_of::<RawDiagMetrics>() as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        queue.write_buffer(&metrics_buf, 0, bytemuck::bytes_of(&init_metrics));
        {
            let bg = dev.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &self.pipe_diag.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&final_matte_v) },
                    wgpu::BindGroupEntry { binding: 1, resource: metrics_buf.as_entire_binding() },
                ],
            });
            let mut cp = enc.begin_compute_pass(&Default::default());
            cp.set_pipeline(&self.pipe_diag);
            cp.set_bind_group(0, &bg, &[]);
            cp.dispatch_workgroups(wg_x, wg_y, 1);
        }

        // Readback output image + diagnostic metrics in a single GPU submit!
        let unpadded_bpr = width * 4;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_bpr = unpadded_bpr.div_ceil(align) * align;
        let img_staging = dev.create_buffer(&wgpu::BufferDescriptor {
            label: Some("keyer_img_staging"),
            size: (padded_bpr as u64) * (height as u64),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let metrics_staging = dev.create_buffer(&wgpu::BufferDescriptor {
            label: Some("keyer_metrics_staging"),
            size: std::mem::size_of::<RawDiagMetrics>() as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &out_u8,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &img_staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_bpr),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        enc.copy_buffer_to_buffer(
            &metrics_buf,
            0,
            &metrics_staging,
            0,
            std::mem::size_of::<RawDiagMetrics>() as u64,
        );

        queue.submit(Some(enc.finish()));

        let img_slice = img_staging.slice(..);
        let met_slice = metrics_staging.slice(..);
        let (tx1, rx1) = std::sync::mpsc::channel();
        let (tx2, rx2) = std::sync::mpsc::channel();
        img_slice.map_async(wgpu::MapMode::Read, move |r| { let _ = tx1.send(r); });
        met_slice.map_async(wgpu::MapMode::Read, move |r| { let _ = tx2.send(r); });
        let _ = dev.poll(wgpu::PollType::wait_indefinitely());
        rx1.recv().map_err(|_| GpuError::BufferMap)?.map_err(|_| GpuError::BufferMap)?;
        rx2.recv().map_err(|_| GpuError::BufferMap)?.map_err(|_| GpuError::BufferMap)?;

        let img_mapped = img_slice.get_mapped_range().map_err(|_| GpuError::BufferMap)?;
        let mut rgba8 = vec![0u8; (unpadded_bpr as usize) * (height as usize)];
        for y in 0..(height as usize) {
            let s = y * (padded_bpr as usize);
            let d = y * (unpadded_bpr as usize);
            rgba8[d..d + (unpadded_bpr as usize)]
                .copy_from_slice(&img_mapped[s..s + (unpadded_bpr as usize)]);
        }
        drop(img_mapped);
        img_staging.unmap();

        let met_mapped = met_slice.get_mapped_range().map_err(|_| GpuError::BufferMap)?;
        let raw_m: RawDiagMetrics = *bytemuck::from_bytes(&met_mapped);
        drop(met_mapped);
        metrics_staging.unmap();

        let total = raw_m.total_pixels.max(1) as f32;
        let bg_px = raw_m.bg_pixels.max(1) as f32;
        let fg_core = raw_m.fg_core_pixels.max(1) as f32;
        let edge_px = raw_m.edge_pixels.max(1) as f32;

        let bg_residual_alpha_pct = (raw_m.bg_noise_pixels as f32 / bg_px) * 100.0;
        let fg_core_hole_pct = (raw_m.fg_hole_pixels as f32 / fg_core) * 100.0;
        let edge_spill_score = (raw_m.edge_spill_fixed_sum as f32 / 1000.0) / edge_px;
        let fg_coverage_pct = (raw_m.fg_core_pixels as f32 / total) * 100.0;

        let bbox_valid = raw_m.bbox_max_x > raw_m.bbox_min_x && raw_m.bbox_max_y > raw_m.bbox_min_y;
        let alpha_bbox = AlphaBoundingBox {
            min_x_norm: if bbox_valid { raw_m.bbox_min_x as f32 / width as f32 } else { 0.0 },
            max_x_norm: if bbox_valid { raw_m.bbox_max_x as f32 / width as f32 } else { 1.0 },
            min_y_norm: if bbox_valid { raw_m.bbox_min_y as f32 / height as f32 } else { 0.0 },
            max_y_norm: if bbox_valid { raw_m.bbox_max_y as f32 / height as f32 } else { 1.0 },
            valid: bbox_valid,
        };

        let mut suggestions = Vec::new();
        if bg_residual_alpha_pct > 0.5 {
            suggestions.push("Increase clip_black by +0.03 or enable use_ibk=true".into());
        }
        if fg_core_hole_pct > 0.2 {
            suggestions.push("Decrease clip_white by -0.05 or increase highlight_knee to 1.0".into());
        }
        if edge_spill_score > 0.15 {
            suggestions.push("Increase despill_strength to 0.90-1.00".into());
        }

        Ok(ChromaKeyOutput {
            width,
            height,
            rgba8,
            metrics: ChromaDiagMetrics {
                bg_residual_alpha_pct,
                fg_core_hole_pct,
                edge_spill_score,
                fg_coverage_pct,
                alpha_bbox,
                suggested_adjustments: suggestions,
            },
        })
    }
}
