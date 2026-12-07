// Pass 4: Strict Core-Only vs Soft-Only Matte Refinement (Fixes Review C2!).
// - CoreAlpha ONLY receives 3x3 Median Despeckle + Choke Erosion/Dilation (solid skin/clothes)
// - SoftAlpha ONLY receives smoothstep(clip_black, clip_white) + matte_gamma (preserves 1px hairs!)
// - FinalAlpha = max(soft_refined, core_refined)

struct RefineUniforms {
    clip_black: f32,
    clip_white: f32,
    matte_gamma: f32,
    choke_px: f32, // negative = erode core inward, positive = dilate outward
}

@group(0) @binding(0) var dual_matte_tex: texture_2d<f32>;
@group(0) @binding(1) var dst_final_matte: texture_storage_2d<rgba16float, write>;
@group(0) @binding(2) var<uniform> u: RefineUniforms;

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(dst_final_matte);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    let coord = vec2<i32>(gid.xy);
    let center = textureLoad(dual_matte_tex, coord, 0);

    // --- 1. Soft Edge Matte: NO median, NO morphological choke (preserves fine hair strands!) ---
    let cb = clamp(u.clip_black, 0.0, 0.95);
    let cw = max(clamp(u.clip_white, 0.05, 1.0), cb + 0.02);
    let soft_clipped = clamp((center.r - cb) / (cw - cb), 0.0, 1.0);
    let soft_refined = pow(soft_clipped, max(u.matte_gamma, 0.1));

    // --- 2. Core Matte ONLY: 3x3 Median Despeckle + Choke Morphology ---
    var vals: array<f32, 9>;
    var k = 0;
    var min_core = 1.0;
    var max_core = 0.0;
    let rad = max(i32(ceil(abs(u.choke_px))), 1);
    let clamped_rad = min(rad, 4);

    for (var dy: i32 = -1; dy <= 1; dy = dy + 1) {
        for (var dx: i32 = -1; dx <= 1; dx = dx + 1) {
            let sc = clamp(coord + vec2<i32>(dx, dy), vec2<i32>(0), vec2<i32>(dims) - vec2<i32>(1));
            vals[k] = textureLoad(dual_matte_tex, sc, 0).g;
            k = k + 1;
        }
    }
    // Insertion sort 9 elements for exact 3x3 median on CoreAlpha
    for (var i: i32 = 1; i < 9; i = i + 1) {
        let key = vals[i];
        var j = i - 1;
        while (j >= 0 && vals[j] > key) {
            vals[j + 1] = vals[j];
            j = j - 1;
        }
        vals[j + 1] = key;
    }
    let core_median = vals[4];

    for (var dy: i32 = -clamped_rad; dy <= clamped_rad; dy = dy + 1) {
        for (var dx: i32 = -clamped_rad; dx <= clamped_rad; dx = dx + 1) {
            let sc = clamp(coord + vec2<i32>(dx, dy), vec2<i32>(0), vec2<i32>(dims) - vec2<i32>(1));
            let c = textureLoad(dual_matte_tex, sc, 0).g;
            min_core = min(min_core, c);
            max_core = max(max_core, c);
        }
    }

    var core_morphed = core_median;
    if (u.choke_px < -0.01) {
        core_morphed = mix(core_median, min_core, clamp(abs(u.choke_px), 0.0, 1.0));
    } else if (u.choke_px > 0.01) {
        core_morphed = mix(core_median, max_core, clamp(u.choke_px, 0.0, 1.0));
    }
    let core_solid = smoothstep(0.45, 0.70, core_morphed);

    // Combine: hair/edges from SoftAlpha, solid interior guaranteed by CoreAlpha
    let final_alpha = clamp(max(soft_refined, core_solid), 0.0, 1.0);
    textureStore(dst_final_matte, coord, vec4<f32>(final_alpha, core_solid, center.b, soft_refined));
}
