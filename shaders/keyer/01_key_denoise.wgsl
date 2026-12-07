// Pass 1: Decoupled Key-Branch 3x3 Edge-Preserving Bilateral Denoise (Perceptual Space).
// Smooths 4:2:0 compression & sensor noise ONLY in the matte analysis branch;
// the visible foreground RGB remains 100% sharp and untouched!

struct DenoiseUniforms {
    sigma_color: f32,
    strength: f32,
    _pad0: u32,
    _pad1: u32,
}

@group(0) @binding(0) var src_encoded: texture_2d<f32>;
@group(0) @binding(1) var dst_key_branch: texture_storage_2d<rgba16float, write>;
@group(0) @binding(2) var<uniform> u: DenoiseUniforms;

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(dst_key_branch);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    let coord = vec2<i32>(gid.xy);
    let center = textureLoad(src_encoded, coord, 0);

    if (u.strength <= 0.001) {
        textureStore(dst_key_branch, coord, center);
        return;
    }

    let inv_two_sigma2 = 1.0 / max(2.0 * u.sigma_color * u.sigma_color, 1e-4);
    var acc = vec3<f32>(0.0);
    var wsum = 0.0;

    for (var dy: i32 = -1; dy <= 1; dy = dy + 1) {
        for (var dx: i32 = -1; dx <= 1; dx = dx + 1) {
            let sc = clamp(coord + vec2<i32>(dx, dy), vec2<i32>(0), vec2<i32>(dims) - vec2<i32>(1));
            let s = textureLoad(src_encoded, sc, 0).rgb;
            let diff = s - center.rgb;
            let dist2 = dot(diff, diff);
            let spatial = select(0.5, 1.0, dx == 0 && dy == 0);
            let w = spatial * exp(-dist2 * inv_two_sigma2);
            acc = acc + s * w;
            wsum = wsum + w;
        }
    }

    let denoised = acc / max(wsum, 1e-5);
    let out_rgb = mix(center.rgb, denoised, clamp(u.strength, 0.0, 1.0));
    textureStore(dst_key_branch, coord, vec4<f32>(out_rgb, center.a));
}
