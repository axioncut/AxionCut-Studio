//! Linear Rec.709 Premultiplied GPU Compositor (Rgba16Float) + QOI/PNG + Contact Sheet + Benchmark.

use crate::context::{GpuContext, GpuError, GpuPhase};
use crate::vfx::{ColorGradeParams, WGSL_COLOR_GRADE};
use aethercut_ir::BlendMode;
use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};
use std::time::Instant;

pub const WGSL_RGBA_TO_LINEAR: &str = include_str!("../../../shaders/core/rgba_to_linear.wgsl");
pub const WGSL_TRANSFORM_BLEND: &str = include_str!("../../../shaders/core/transform_blend.wgsl");
pub const WGSL_LINEAR_TO_SRGB: &str = include_str!("../../../shaders/core/linear_to_srgb_rgba8.wgsl");
pub const WGSL_TRANSITIONS: &str = include_str!("../../../shaders/vfx/transitions.wgsl");

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct LayerUniforms {
    canvas_size: [f32; 2],
    src_size: [f32; 2],
    pos_px: [f32; 2],
    scale: [f32; 2],
    anchor: [f32; 2],
    cos_rot: f32,
    sin_rot: f32,
    crop: [f32; 4],
    opacity: f32,
    blend_mode: u32,
    _pad0: u32,
    _pad1: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct GradeUniforms {
    exposure_ev: f32,
    contrast: f32,
    pivot: f32,
    saturation: f32,
    temperature: f32,
    tint: f32,
    _pad0: f32,
    _pad1: f32,
    lift: [f32; 4],
    gamma: [f32; 4],
    gain: [f32; 4],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct TransitionUniforms {
    mode: u32,
    progress: f32,
    is_in: u32,
    _pad0: u32,
    params: [f32; 4],
    dip_rgba: [f32; 4],
}

/// GPU transition pass executed directly in Linear Rec.709 `Rgba16Float` via `transitions.wgsl`.
#[derive(Debug, Clone, Copy)]
pub struct GpuTransitionParams {
    /// `1=DipToColor`, `2=Wipe`, `3=Slide`, `4=Zoom`, `5=WhipPan`, `6=LumaMatte`
    pub mode: u32,
    /// `0.0` = fully hidden/dipped, `1.0` = fully visible (identity pass-through)
    pub progress: f32,
    pub is_in: bool,
    pub params: [f32; 4],
    pub dip_rgba: [f32; 4],
}

/// One compositing layer ready for GPU upload and Linear Premultiplied blending.
pub struct CompositeLayer<'a> {
    pub width: u32,
    pub height: u32,
    pub rgba8: &'a [u8],
    pub pos_px: [f32; 2],
    pub scale: [f32; 2],
    pub rotation_deg: f32,
    pub anchor: [f32; 2],
    pub crop: [f32; 4],
    pub opacity: f32,
    pub blend_mode: BlendMode,
    pub color_grade: Option<ColorGradeParams>,
    pub transitions: &'a [GpuTransitionParams],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BenchmarkResult {
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    pub total_ms: f64,
    pub avg_ms_per_frame: f64,
    pub estimated_fps: f64,
}

pub struct GpuCompositor {
    pub ctx: GpuContext,
    pipe_to_linear: wgpu::ComputePipeline,
    pipe_color_grade: wgpu::ComputePipeline,
    pipe_transition: wgpu::ComputePipeline,
    pipe_blend: wgpu::ComputePipeline,
    pipe_to_srgb: wgpu::ComputePipeline,
    sampler: wgpu::Sampler,
}

impl GpuCompositor {
    pub fn new(ctx: GpuContext) -> Self {
        let make_pipe = |label: &str, wgsl: &str| {
            let shader = ctx.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(wgsl.into()),
            });
            ctx.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(label),
                layout: None,
                module: &shader,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                cache: None,
            })
        };

        let pipe_to_linear = make_pipe("rgba_to_linear", WGSL_RGBA_TO_LINEAR);
        let pipe_color_grade = make_pipe("color_grade", WGSL_COLOR_GRADE);
        let pipe_transition = make_pipe("transitions", WGSL_TRANSITIONS);
        let pipe_blend = make_pipe("transform_blend", WGSL_TRANSFORM_BLEND);
        let pipe_to_srgb = make_pipe("linear_to_srgb", WGSL_LINEAR_TO_SRGB);

        let sampler = ctx.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("linear_clamp_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        Self {
            ctx,
            pipe_to_linear,
            pipe_color_grade,
            pipe_transition,
            pipe_blend,
            pipe_to_srgb,
            sampler,
        }
    }

    /// Composite layers bottom-to-top in Linear Rec.709 `Rgba16Float` Premultiplied Alpha
    /// and read back sRGB `Rgba8` bytes (`width * height * 4`).
    pub fn render_layers(
        &self,
        width: u32,
        height: u32,
        layers: &[CompositeLayer<'_>],
    ) -> Result<Vec<u8>, GpuError> {
        self.ctx.arbiter.set_phase(GpuPhase::RenderExport);

        // Estimate temporary VRAM for 2 ping-pong Rgba16Float canvases + output Rgba8 + active transition scratch
        let canvas_f16_bytes = (width as u64).saturating_mul(height as u64).saturating_mul(8);
        let out_u8_bytes = (width as u64).saturating_mul(height as u64).saturating_mul(4);
        let transition_scratch_bytes: u64 = layers
            .iter()
            .map(|l| {
                let active_tr = l
                    .transitions
                    .iter()
                    .filter(|t| t.mode != 0 && t.progress.is_finite() && t.progress < 0.9999)
                    .count() as u64;
                (l.width as u64)
                    .saturating_mul(l.height as u64)
                    .saturating_mul(8)
                    .saturating_mul(active_tr)
            })
            .fold(0u64, u64::saturating_add);
        let reserve_bytes = canvas_f16_bytes
            .saturating_mul(2)
            .saturating_add(out_u8_bytes)
            .saturating_add(transition_scratch_bytes);
        self.ctx.arbiter.try_reserve(reserve_bytes)?;

        let result = self.render_layers_inner(width, height, layers);
        self.ctx.arbiter.release(reserve_bytes);
        result
    }

    fn render_layers_inner(
        &self,
        width: u32,
        height: u32,
        layers: &[CompositeLayer<'_>],
    ) -> Result<Vec<u8>, GpuError> {
        let dev = &self.ctx.device;
        let queue = &self.ctx.queue;

        let make_canvas = |label: &str| {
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
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::STORAGE_BINDING
                    | wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };

        let mut canvas_a = make_canvas("canvas_a");
        let mut canvas_b = make_canvas("canvas_b");

        let mut encoder = dev.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("compositor_encoder"),
        });

        // Zero-initialize canvas_a directly on the GPU via LoadOp::Clear (no 16.6 MB CPU upload!)
        {
            let clear_view = canvas_a.create_view(&Default::default());
            let _clear_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("clear_canvas_a"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &clear_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
        }

        let wg_x = width.div_ceil(16);
        let wg_y = height.div_ceil(16);

        // Keep temporary buffers/textures alive until command submission
        let mut _keep_alive_textures: Vec<wgpu::Texture> = Vec::new();
        let mut _keep_alive_buffers: Vec<wgpu::Buffer> = Vec::new();

        for (idx, layer) in layers.iter().enumerate() {
            let src_u8 = dev.create_texture(&wgpu::TextureDescriptor {
                label: Some("layer_src_u8"),
                size: wgpu::Extent3d {
                    width: layer.width,
                    height: layer.height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &src_u8,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                layer.rgba8,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(layer.width * 4),
                    rows_per_image: Some(layer.height),
                },
                wgpu::Extent3d {
                    width: layer.width,
                    height: layer.height,
                    depth_or_array_layers: 1,
                },
            );

            let src_lin = dev.create_texture(&wgpu::TextureDescriptor {
                label: Some("layer_src_lin_f16"),
                size: wgpu::Extent3d {
                    width: layer.width,
                    height: layer.height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });

            let src_u8_view = src_u8.create_view(&Default::default());
            let src_lin_view = src_lin.create_view(&Default::default());

            // Pass 1: sRGB RGBA8 -> Linear Rec.709 Rgba16Float Premultiplied
            let bg_lin = dev.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("bg_to_linear"),
                layout: &self.pipe_to_linear.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&src_u8_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&src_lin_view),
                    },
                ],
            });
            {
                let mut cpass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("pass_to_linear"),
                    timestamp_writes: None,
                });
                cpass.set_pipeline(&self.pipe_to_linear);
                cpass.set_bind_group(0, &bg_lin, &[]);
                cpass.dispatch_workgroups(layer.width.div_ceil(16), layer.height.div_ceil(16), 1);
            }

            // Optional Pass 1.5: Primary Color Grading in Linear Rec.709 (Lift/Gamma/Gain/Exposure/Temp/Tint)
            let mut blend_src_view = if let Some(ref grade) = layer.color_grade {
                let graded_lin = dev.create_texture(&wgpu::TextureDescriptor {
                    label: Some("layer_graded_lin_f16"),
                    size: wgpu::Extent3d {
                        width: layer.width,
                        height: layer.height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba16Float,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::STORAGE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                });
                let graded_view = graded_lin.create_view(&Default::default());
                let g_uni = GradeUniforms {
                    exposure_ev: grade.exposure_ev,
                    contrast: grade.contrast,
                    pivot: grade.pivot,
                    saturation: grade.saturation,
                    temperature: grade.temperature,
                    tint: grade.tint,
                    _pad0: 0.0,
                    _pad1: 0.0,
                    lift: [grade.lift[0], grade.lift[1], grade.lift[2], 0.0],
                    gamma: [grade.gamma[0], grade.gamma[1], grade.gamma[2], 1.0],
                    gain: [grade.gain[0], grade.gain[1], grade.gain[2], 1.0],
                };
                let g_buf = dev.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("grade_uniform_buf"),
                    size: std::mem::size_of::<GradeUniforms>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                queue.write_buffer(&g_buf, 0, bytemuck::bytes_of(&g_uni));
                let bg_grade = dev.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("bg_color_grade"),
                    layout: &self.pipe_color_grade.get_bind_group_layout(0),
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&src_lin_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(&graded_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: g_buf.as_entire_binding(),
                        },
                    ],
                });
                {
                    let mut cpass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                        label: Some("pass_color_grade"),
                        timestamp_writes: None,
                    });
                    cpass.set_pipeline(&self.pipe_color_grade);
                    cpass.set_bind_group(0, &bg_grade, &[]);
                    cpass.dispatch_workgroups(layer.width.div_ceil(16), layer.height.div_ceil(16), 1);
                }
                _keep_alive_textures.push(graded_lin);
                _keep_alive_buffers.push(g_buf);
                graded_view
            } else {
                src_lin_view
            };

            // Optional Pass 1.75: WGSL GPU Transitions (DipToColor / Wipe / Slide / Zoom / WhipPan / LumaMatte)
            for tr in layer.transitions {
                let safe_progress = if tr.progress.is_finite() {
                    tr.progress.clamp(0.0, 1.0)
                } else {
                    1.0
                };
                if tr.mode == 0 || safe_progress >= 0.9999 {
                    continue;
                }
                let tr_lin = dev.create_texture(&wgpu::TextureDescriptor {
                    label: Some("layer_transition_lin_f16"),
                    size: wgpu::Extent3d {
                        width: layer.width,
                        height: layer.height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba16Float,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::STORAGE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                });
                let tr_view = tr_lin.create_view(&Default::default());
                let t_uni = TransitionUniforms {
                    mode: tr.mode,
                    progress: safe_progress,
                    is_in: u32::from(tr.is_in),
                    _pad0: 0,
                    params: tr.params,
                    dip_rgba: tr.dip_rgba,
                };
                let t_buf = dev.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("transition_uniform_buf"),
                    size: std::mem::size_of::<TransitionUniforms>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                queue.write_buffer(&t_buf, 0, bytemuck::bytes_of(&t_uni));
                let bg_tr = dev.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("bg_transition"),
                    layout: &self.pipe_transition.get_bind_group_layout(0),
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&blend_src_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&self.sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(&tr_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: t_buf.as_entire_binding(),
                        },
                    ],
                });
                {
                    let mut cpass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                        label: Some("pass_transition"),
                        timestamp_writes: None,
                    });
                    cpass.set_pipeline(&self.pipe_transition);
                    cpass.set_bind_group(0, &bg_tr, &[]);
                    cpass.dispatch_workgroups(layer.width.div_ceil(16), layer.height.div_ceil(16), 1);
                }
                _keep_alive_textures.push(tr_lin);
                _keep_alive_buffers.push(t_buf);
                blend_src_view = tr_view;
            }

            // Pass 2: Transform + Crop + Linear Premultiplied Blend over canvas_a -> canvas_b
            let rad = layer.rotation_deg.to_radians();
            let mode_u32 = match layer.blend_mode {
                BlendMode::Normal => 0,
                BlendMode::Multiply => 1,
                BlendMode::Screen => 2,
                BlendMode::Overlay => 3,
                BlendMode::Add => 4,
                BlendMode::SoftLight => 5,
            };
            let uni = LayerUniforms {
                canvas_size: [width as f32, height as f32],
                src_size: [layer.width as f32, layer.height as f32],
                pos_px: layer.pos_px,
                scale: layer.scale,
                anchor: layer.anchor,
                cos_rot: rad.cos(),
                sin_rot: rad.sin(),
                crop: layer.crop,
                opacity: layer.opacity,
                blend_mode: mode_u32,
                _pad0: idx as u32,
                _pad1: 0,
            };
            let uni_buf = dev.create_buffer(&wgpu::BufferDescriptor {
                label: Some("layer_uniform_buf"),
                size: std::mem::size_of::<LayerUniforms>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            queue.write_buffer(&uni_buf, 0, bytemuck::bytes_of(&uni));

            let bg_view = canvas_a.create_view(&Default::default());
            let out_view = canvas_b.create_view(&Default::default());

            let bg_blend = dev.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("bg_blend"),
                layout: &self.pipe_blend.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&bg_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&blend_src_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(&out_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: uni_buf.as_entire_binding(),
                    },
                ],
            });
            {
                let mut cpass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("pass_blend"),
                    timestamp_writes: None,
                });
                cpass.set_pipeline(&self.pipe_blend);
                cpass.set_bind_group(0, &bg_blend, &[]);
                cpass.dispatch_workgroups(wg_x, wg_y, 1);
            }

            std::mem::swap(&mut canvas_a, &mut canvas_b);
            _keep_alive_textures.push(src_u8);
            _keep_alive_textures.push(src_lin);
            _keep_alive_buffers.push(uni_buf);
        }

        // Final Pass: Linear Rec.709 Rgba16Float -> sRGB Rgba8Unorm
        let out_tex = dev.create_texture(&wgpu::TextureDescriptor {
            label: Some("final_srgb_rgba8"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });

        let final_in_view = canvas_a.create_view(&Default::default());
        let final_out_view = out_tex.create_view(&Default::default());
        let bg_srgb = dev.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bg_to_srgb"),
            layout: &self.pipe_to_srgb.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&final_in_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&final_out_view),
                },
            ],
        });
        {
            let mut cpass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("pass_to_srgb"),
                timestamp_writes: None,
            });
            cpass.set_pipeline(&self.pipe_to_srgb);
            cpass.set_bind_group(0, &bg_srgb, &[]);
            cpass.dispatch_workgroups(wg_x, wg_y, 1);
        }

        // Readback into 256-byte row-aligned staging buffer
        let unpadded_bpr = width * 4;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_bpr = unpadded_bpr.div_ceil(align) * align;
        let staging_size = (padded_bpr as u64) * (height as u64);

        let staging = dev.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback_staging"),
            size: staging_size,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &out_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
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

        queue.submit(Some(encoder.finish()));

        let slice = staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        let _ = dev.poll(wgpu::PollType::wait_indefinitely());
        rx.recv()
            .map_err(|_| GpuError::BufferMap)?
            .map_err(|_| GpuError::BufferMap)?;

        let mapped = slice.get_mapped_range().map_err(|_| GpuError::BufferMap)?;
        let mut out = vec![0u8; (unpadded_bpr as usize) * (height as usize)];
        for y in 0..(height as usize) {
            let s = y * (padded_bpr as usize);
            let d = y * (unpadded_bpr as usize);
            out[d..d + (unpadded_bpr as usize)]
                .copy_from_slice(&mapped[s..s + (unpadded_bpr as usize)]);
        }
        drop(mapped);
        staging.unmap();
        Ok(out)
    }

    /// 10-frame 1080p micro-benchmark (cached by `system.capabilities` for realistic ETA reporting).
    pub fn run_microbenchmark_10_frames(&self) -> Result<BenchmarkResult, GpuError> {
        let w = 1920u32;
        let h = 1080u32;
        let bg = vec![64u8; (w * h * 4) as usize];
        let fg = vec![200u8; (w * h * 4) as usize];
        let layers = [
            CompositeLayer {
                width: w,
                height: h,
                rgba8: &bg,
                pos_px: [0.0, 0.0],
                scale: [1.0, 1.0],
                rotation_deg: 0.0,
                anchor: [0.5, 0.5],
                crop: [0.0; 4],
                opacity: 1.0,
                blend_mode: BlendMode::Normal,
                color_grade: None,
                transitions: &[],
            },
            CompositeLayer {
                width: w,
                height: h,
                rgba8: &fg,
                pos_px: [120.0, 40.0],
                scale: [0.5, 0.5],
                rotation_deg: 0.0,
                anchor: [0.5, 0.5],
                crop: [0.0; 4],
                opacity: 0.85,
                blend_mode: BlendMode::Normal,
                color_grade: None,
                transitions: &[],
            },
        ];

        // Warmup 1 frame (pipeline/driver caches)
        let _ = self.render_layers(w, h, &layers)?;

        let t0 = Instant::now();
        let frames = 10u32;
        for _ in 0..frames {
            let _ = self.render_layers(w, h, &layers)?;
        }
        let total_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let avg_ms = total_ms / (frames as f64);
        Ok(BenchmarkResult {
            width: w,
            height: h,
            frames,
            total_ms,
            avg_ms_per_frame: avg_ms,
            estimated_fps: 1000.0 / avg_ms.max(0.001),
        })
    }
}

/// Fast lossless QOI encoding (< 25 ms for inspection frames & Web-Inspector pause views).
pub fn encode_qoi(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, GpuError> {
    qoi::encode_to_vec(rgba, width, height).map_err(|e| GpuError::Encode(e.to_string()))
}

/// Standard PNG encoding (for multimodal LLM vision tools).
pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, GpuError> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, width, height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        let mut writer = enc
            .write_header()
            .map_err(|e| GpuError::Encode(e.to_string()))?;
        writer
            .write_image_data(rgba)
            .map_err(|e| GpuError::Encode(e.to_string()))?;
    }
    Ok(out)
}

/// Build an MxN contact sheet (filmstrip grid) with crisp nearest-box downsampling
/// and burned-in visual separator bars + tile index badges for low-token AI agent inspection.
pub fn build_contact_sheet(
    tiles: &[(String, u32, u32, Vec<u8>)],
    cols: u32,
    rows: u32,
    tile_w: u32,
    tile_h: u32,
) -> (u32, u32, Vec<u8>) {
    let cols = cols.max(1);
    let rows = rows.max(1);
    let out_w = cols * tile_w;
    let out_h = rows * tile_h;
    let mut out = vec![16u8; (out_w as usize) * (out_h as usize) * 4];
    for px in out.as_chunks_mut::<4>().0 {
        px[3] = 255;
    }

    for (idx, (label, sw, sh, src)) in tiles.iter().enumerate() {
        let c = (idx as u32) % cols;
        let r = (idx as u32) / cols;
        if r >= rows {
            break;
        }
        if *sw == 0 || *sh == 0 {
            continue;
        }
        let ox = c * tile_w;
        let oy = r * tile_h;

        for ty in 0..tile_h {
            let sy = ((ty as u64) * (*sh as u64) / (tile_h as u64)).min((*sh - 1) as u64) as u32;
            for tx in 0..tile_w {
                let sx =
                    ((tx as u64) * (*sw as u64) / (tile_w as u64)).min((*sw - 1) as u64) as u32;
                let s_off = ((sy * *sw + sx) * 4) as usize;
                let d_off = (((oy + ty) * out_w + (ox + tx)) * 4) as usize;
                if s_off + 4 <= src.len() {
                    out[d_off..d_off + 4].copy_from_slice(&src[s_off..s_off + 4]);
                }
            }
        }

        // Draw dark label bar & burn-in ASCII timecode text (3x5 pixel bitmap font)
        let bar_h = 22u32.min(tile_h);
        let bar_w = (label.len() as u32 * 8 + 12).min(tile_w);
        for by in 0..bar_h {
            for bx in 0..bar_w {
                let d_off = (((oy + by) * out_w + (ox + bx)) * 4) as usize;
                out[d_off] /= 4;
                out[d_off + 1] /= 4;
                out[d_off + 2] /= 4;
                out[d_off + 3] = 255;
            }
        }
        draw_tiny_text(&mut out, out_w, out_h, ox + 6, oy + 6, label);
    }

    (out_w, out_h, out)
}

fn draw_tiny_text(buf: &mut [u8], w: u32, h: u32, x0: u32, y0: u32, text: &str) {
    let mut cx = x0;
    for ch in text.chars() {
        let glyph = tiny_glyph_3x5(ch);
        for row in 0..5u32 {
            for col in 0..3u32 {
                if (glyph[row as usize] >> (2 - col)) & 1 == 1 {
                    for dy in 0..2u32 {
                        for dx in 0..2u32 {
                            let px = cx + col * 2 + dx;
                            let py = y0 + row * 2 + dy;
                            if px < w && py < h {
                                let off = ((py * w + px) * 4) as usize;
                                buf[off] = 255;
                                buf[off + 1] = 255;
                                buf[off + 2] = 255;
                                buf[off + 3] = 255;
                            }
                        }
                    }
                }
            }
        }
        cx += 8;
    }
}

fn tiny_glyph_3x5(c: char) -> [u8; 5] {
    match c {
        '0' => [0b111, 0b101, 0b101, 0b101, 0b111],
        '1' => [0b010, 0b110, 0b010, 0b010, 0b111],
        '2' => [0b111, 0b001, 0b111, 0b100, 0b111],
        '3' => [0b111, 0b001, 0b111, 0b001, 0b111],
        '4' => [0b101, 0b101, 0b111, 0b001, 0b001],
        '5' => [0b111, 0b100, 0b111, 0b001, 0b111],
        '6' => [0b111, 0b100, 0b111, 0b101, 0b111],
        '7' => [0b111, 0b001, 0b010, 0b010, 0b010],
        '8' => [0b111, 0b101, 0b111, 0b101, 0b111],
        '9' => [0b111, 0b101, 0b111, 0b001, 0b111],
        ':' => [0b000, 0b010, 0b000, 0b010, 0b000],
        '.' => [0b000, 0b000, 0b000, 0b000, 0b010],
        '-' => [0b000, 0b000, 0b111, 0b000, 0b000],
        _ => [0b000, 0b000, 0b000, 0b000, 0b000],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_core_wgsl_shaders_validate_with_naga() {
        for (name, src) in [
            ("rgba_to_linear", WGSL_RGBA_TO_LINEAR),
            ("transform_blend", WGSL_TRANSFORM_BLEND),
            ("linear_to_srgb", WGSL_LINEAR_TO_SRGB),
            ("transitions", WGSL_TRANSITIONS),
        ] {
            let module = naga::front::wgsl::parse_str(src)
                .unwrap_or_else(|e| panic!("WGSL parse failed for {name}: {}", e.emit_to_string(src)));
            let mut validator = naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::all(),
            );
            validator
                .validate(&module)
                .unwrap_or_else(|e| panic!("WGSL validation failed for {name}: {e:?}"));
        }
    }

    #[test]
    fn gpu_linear_compositor_preserves_pure_white_and_blends_on_local_gpu() {
        let ctx = GpuContext::new_high_performance(crate::context::VramArbiter::DEFAULT_BUDGET_BYTES)
            .expect("GPU adapter available");
        println!(
            "Testing on GPU: {} ({}, {})",
            ctx.adapter_info.name, ctx.adapter_info.backend, ctx.adapter_info.device_type
        );
        let comp = GpuCompositor::new(ctx);

        // Pure white #FFFFFF slide layer must come back exact #FFFFFF (no ACES washout!)
        let white_slide = vec![255u8; 64 * 64 * 4];
        let out = comp
            .render_layers(
                64,
                64,
                &[CompositeLayer {
                    width: 64,
                    height: 64,
                    rgba8: &white_slide,
                    pos_px: [0.0, 0.0],
                    scale: [1.0, 1.0],
                    rotation_deg: 0.0,
                    anchor: [0.5, 0.5],
                    crop: [0.0; 4],
                    opacity: 1.0,
                    blend_mode: BlendMode::Normal,
                    color_grade: None,
                    transitions: &[],
                }],
            )
            .unwrap();
        assert_eq!(&out[0..4], &[255, 255, 255, 255]);

        // Verify live GPU color_grade.wgsl pass shifts RGB gain accurately
        let mid_gray = vec![128u8; 64 * 64 * 4];
        let warm_grade = ColorGradeParams {
            gain: [1.5, 1.0, 0.6],
            ..Default::default()
        };
        let graded = comp
            .render_layers(
                64,
                64,
                &[CompositeLayer {
                    width: 64,
                    height: 64,
                    rgba8: &mid_gray,
                    pos_px: [0.0, 0.0],
                    scale: [1.0, 1.0],
                    rotation_deg: 0.0,
                    anchor: [0.5, 0.5],
                    crop: [0.0; 4],
                    opacity: 1.0,
                    blend_mode: BlendMode::Normal,
                    color_grade: Some(warm_grade),
                    transitions: &[],
                }],
            )
            .unwrap();
        assert!(graded[0] > graded[1] && graded[1] > graded[2], "warm grade did not shift R > G > B: {:?}", &graded[0..4]);

        // Verify ALL 6 WGSL GPU transitions (DipToColor, Wipe, Slide, Zoom, WhipPan, LumaMatte)
        let mut grad_img = vec![0u8; 64 * 64 * 4];
        for y in 0..64usize {
            for x in 0..64usize {
                let off = (y * 64 + x) * 4;
                // Left half dark (40), right half bright (240) to test Wipe, Slide, Zoom, WhipPan & LumaMatte
                let v = if x < 32 { 40u8 } else { 240u8 };
                grad_img[off] = v;
                grad_img[off + 1] = v;
                grad_img[off + 2] = v;
                grad_img[off + 3] = 255;
            }
        }
        let render_tr = |tr: GpuTransitionParams| -> Vec<u8> {
            comp.render_layers(
                64,
                64,
                &[CompositeLayer {
                    width: 64,
                    height: 64,
                    rgba8: &grad_img,
                    pos_px: [0.0, 0.0],
                    scale: [1.0, 1.0],
                    rotation_deg: 0.0,
                    anchor: [0.5, 0.5],
                    crop: [0.0; 4],
                    opacity: 1.0,
                    blend_mode: BlendMode::Normal,
                    color_grade: None,
                    transitions: &[tr],
                }],
            )
            .unwrap()
        };

        // 1. Wipe (angle 0 deg -> left-to-right):
        //    In (is_in=true) at p=0.5: left side visible, right side hidden
        //    Out (is_in=false) at p=0.5: continues sweeping left-to-right (left hidden, right visible!)
        let wipe_mid = render_tr(GpuTransitionParams {
            mode: 2,
            progress: 0.5,
            is_in: true,
            params: [1.0, 0.0, 0.025, 0.0],
            dip_rgba: [0.0; 4],
        });
        assert!(wipe_mid[(32 * 64 + 8) * 4 + 3] > 240, "wipe-in left half should be visible");
        assert!(wipe_mid[(32 * 64 + 56) * 4 + 3] < 15, "wipe-in right half should be hidden");

        let wipe_out_mid = render_tr(GpuTransitionParams {
            mode: 2,
            progress: 0.5,
            is_in: false,
            params: [1.0, 0.0, 0.025, 0.0],
            dip_rgba: [0.0; 4],
        });
        assert!(wipe_out_mid[(32 * 64 + 8) * 4 + 3] < 15, "wipe-out left half should be wiped away");
        assert!(wipe_out_mid[(32 * 64 + 56) * 4 + 3] > 240, "wipe-out right half should remain visible");

        // 2. Slide (left): at p=0.0 fully transparent; at p=1.0 exact pass-through
        let slide_zero = render_tr(GpuTransitionParams {
            mode: 3,
            progress: 0.0,
            is_in: true,
            params: [1.0, 0.0, 0.0, 0.0],
            dip_rgba: [0.0; 4],
        });
        assert_eq!(slide_zero[(32 * 64 + 32) * 4 + 3], 0);
        let slide_full = render_tr(GpuTransitionParams {
            mode: 3,
            progress: 1.0,
            is_in: true,
            params: [1.0, 0.0, 0.0, 0.0],
            dip_rgba: [0.0; 4],
        });
        assert_eq!(slide_full[(32 * 64 + 48) * 4], 240);

        // 3. Zoom with radial blur: at p=0.5 center is visible & non-zero, at p=0.0 transparent
        let zoom_mid = render_tr(GpuTransitionParams {
            mode: 4,
            progress: 0.5,
            is_in: true,
            params: [1.85, 0.45, 0.0, 0.0],
            dip_rgba: [0.0; 4],
        });
        assert!(zoom_mid[(32 * 64 + 32) * 4 + 3] > 200);

        // 4. WhipPan with directional motion blur: at p=0.5 produces visible motion-blurred pixels
        let whip_mid = render_tr(GpuTransitionParams {
            mode: 5,
            progress: 0.5,
            is_in: true,
            params: [1.0, 0.0, 0.65, 0.0],
            dip_rgba: [0.0; 4],
        });
        let whip_non_empty = whip_mid.as_chunks::<4>().0.iter().filter(|px| px[3] > 20).count();
        assert!(whip_non_empty > 500, "whip pan mid frame should have visible pixels");

        // 5. LumaMatte: non-inverted reveals bright half first; inverted reveals dark half first!
        let luma_mid = render_tr(GpuTransitionParams {
            mode: 6,
            progress: 0.35,
            is_in: true,
            params: [0.15, 0.0, 0.0, 0.0],
            dip_rgba: [0.0; 4],
        });
        let a_dark = luma_mid[(32 * 64 + 8) * 4 + 3];
        let a_bright = luma_mid[(32 * 64 + 56) * 4 + 3];
        assert!(
            a_bright > a_dark + 80,
            "LumaMatte should reveal bright pixels before dark ones: bright_a={a_bright}, dark_a={a_dark}"
        );
        let luma_inv = render_tr(GpuTransitionParams {
            mode: 6,
            progress: 0.35,
            is_in: true,
            params: [0.15, 1.0, 0.0, 0.0],
            dip_rgba: [0.0; 4],
        });
        let inv_dark = luma_inv[(32 * 64 + 8) * 4 + 3];
        let inv_bright = luma_inv[(32 * 64 + 56) * 4 + 3];
        assert!(
            inv_dark > inv_bright + 80,
            "Inverted LumaMatte should reveal dark pixels before bright ones: dark_a={inv_dark}, bright_a={inv_bright}"
        );

        // 6. DipToColor (black): at p=0.0 pure opaque black
        let dip_zero = render_tr(GpuTransitionParams {
            mode: 1,
            progress: 0.0,
            is_in: true,
            params: [0.0; 4],
            dip_rgba: [0.0, 0.0, 0.0, 1.0],
        });
        assert_eq!(&dip_zero[(32 * 64 + 48) * 4..(32 * 64 + 48) * 4 + 4], &[0, 0, 0, 255]);

        // Run 10-frame 1080p micro-benchmark on real GTX 1660 Ti!
        let bench = comp.run_microbenchmark_10_frames().unwrap();
        println!(
            "1080p GPU Microbenchmark: {:.2} ms/frame ({:.1} fps)",
            bench.avg_ms_per_frame, bench.estimated_fps
        );
        assert!(bench.estimated_fps > 10.0);
    }
}
