// Pass 7: Deterministic u32 Fixed-Point GPU Reduction for Chroma QA Metrics & Alpha Bounding Box.
// Zero float-atomic nondeterminism (Review C6)!

struct DiagMetricsGpu {
    total_pixels: atomic<u32>,
    bg_pixels: atomic<u32>,
    bg_noise_pixels: atomic<u32>,
    fg_core_pixels: atomic<u32>,
    fg_hole_pixels: atomic<u32>,
    edge_pixels: atomic<u32>,
    edge_spill_fixed_sum: atomic<u32>, // fixed-point * 1000
    bbox_min_x: atomic<u32>,
    bbox_max_x: atomic<u32>,
    bbox_min_y: atomic<u32>,
    bbox_max_y: atomic<u32>,
    _pad0: atomic<u32>,
}

@group(0) @binding(0) var matte_tex: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> m: DiagMetricsGpu;

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(matte_tex);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    let val = textureLoad(matte_tex, vec2<i32>(gid.xy), 0);
    let final_a = val.r;
    let core_a = val.g;
    let spill = val.b;

    atomicAdd(&m.total_pixels, 1u);

    if (final_a < 0.25) {
        atomicAdd(&m.bg_pixels, 1u);
        if (final_a > 0.02) {
            atomicAdd(&m.bg_noise_pixels, 1u);
        }
    } else if (final_a < 0.95) {
        atomicAdd(&m.edge_pixels, 1u);
        let sp_fixed = u32(clamp(spill, 0.0, 1.0) * 1000.0);
        atomicAdd(&m.edge_spill_fixed_sum, sp_fixed);
    }

    if (core_a > 0.5) {
        atomicAdd(&m.fg_core_pixels, 1u);
        if (final_a < 0.98) {
            atomicAdd(&m.fg_hole_pixels, 1u);
        }
    }

    if (final_a > 0.5) {
        atomicMin(&m.bbox_min_x, gid.x);
        atomicMax(&m.bbox_max_x, gid.x);
        atomicMin(&m.bbox_min_y, gid.y);
        atomicMax(&m.bbox_max_y, gid.y);
    }
}
