// GPU-Accelerated Transitions in Linear Rec.709 Rgba16Float Premultiplied Alpha.
//
// Modes:
//   1u = DipToColor (dip_rgba in sRGB [0..1])
//   2u = Wipe       (params.x = cos(angle), params.y = sin(angle), params.z = feather)
//   3u = Slide      (params.x = dir_x, params.y = dir_y)
//   4u = Zoom       (params.x = scale_factor, params.y = blur_strength)
//   5u = WhipPan    (params.x = dir_x, params.y = dir_y, params.z = blur_strength)
//   6u = LumaMatte  (params.x = softness, params.y = invert 0/1)

struct TransitionUniforms {
    mode: u32,
    progress: f32,
    is_in: u32,
    _pad0: u32,
    params: vec4<f32>,
    dip_rgba: vec4<f32>,
}

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var lin_sampler: sampler;
@group(0) @binding(2) var dst_tex: texture_storage_2d<rgba16float, write>;
@group(0) @binding(3) var<uniform> u: TransitionUniforms;

fn srgb_to_linear_c(c: f32) -> f32 {
    let x = clamp(c, 0.0, 1.0);
    if (x <= 0.04045) {
        return x / 12.92;
    }
    return pow((x + 0.055) / 1.055, 2.4);
}

fn sample_clamped_zero(uv: vec2<f32>) -> vec4<f32> {
    if (uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0) {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    return textureSampleLevel(src_tex, lin_sampler, uv, 0.0);
}

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(dst_tex);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }

    let uv = (vec2<f32>(gid.xy) + vec2<f32>(0.5, 0.5)) / vec2<f32>(dims);
    let p = clamp(u.progress, 0.0, 1.0);
    let src = textureLoad(src_tex, vec2<i32>(gid.xy), 0);

    // Exact pass-through at progress == 1.0 (zero quality loss at transition boundary)
    if (u.mode == 0u || p >= 0.9999) {
        textureStore(dst_tex, vec2<i32>(gid.xy), src);
        return;
    }

    var out_col = src;

    switch u.mode {
        case 1u: {
            // DipToColor in Linear Rec.709 Premultiplied Alpha
            let dip_a = clamp(u.dip_rgba.a, 0.0, 1.0);
            let dip_lin = vec3<f32>(
                srgb_to_linear_c(u.dip_rgba.r),
                srgb_to_linear_c(u.dip_rgba.g),
                srgb_to_linear_c(u.dip_rgba.b),
            ) * dip_a;
            let dip_premult = vec4<f32>(dip_lin, dip_a);
            out_col = mix(dip_premult, src, p);
        }
        case 2u: {
            // Directional GPU Wipe with smooth feather
            if (p <= 0.0001) {
                out_col = vec4<f32>(0.0);
            } else {
                let dx = u.params.x;
                let dy = u.params.y;
                let feather = clamp(u.params.z, 0.002, 0.25);
                let min_proj = min(dx, 0.0) + min(dy, 0.0);
                let max_proj = max(dx, 0.0) + max(dy, 0.0);
                let span = max(max_proj - min_proj, 1e-5);
                let raw_proj = (uv.x * dx + uv.y * dy - min_proj) / span;
                let proj = select(1.0 - raw_proj, raw_proj, u.is_in != 0u);
                let edge = mix(-feather, 1.0 + feather, p);
                let mask = smoothstep(proj - feather, proj + feather, edge);
                out_col = src * mask;
            }
        }
        case 3u: {
            // GPU Slide with quadratic ease-out
            if (p <= 0.0001) {
                out_col = vec4<f32>(0.0);
            } else {
                let ease = 1.0 - (1.0 - p) * (1.0 - p);
                let rem = 1.0 - ease;
                let sign_dir = select(-1.0, 1.0, u.is_in != 0u);
                let shift = vec2<f32>(u.params.x, u.params.y) * rem * sign_dir;
                out_col = sample_clamped_zero(uv + shift);
            }
        }
        case 4u: {
            // GPU Zoom Transition with 9-tap Radial Motion Blur
            if (p <= 0.0001) {
                out_col = vec4<f32>(0.0);
            } else {
                let ease = p * p * (3.0 - 2.0 * p);
                let rem = 1.0 - ease;
                let target_scale = clamp(u.params.x, 0.25, 4.0);
                let blur_str = clamp(u.params.y, 0.0, 1.0);
                let cur_scale = mix(target_scale, 1.0, ease);
                let centered = uv - vec2<f32>(0.5, 0.5);
                let base_uv = centered / max(cur_scale, 0.05) + vec2<f32>(0.5, 0.5);
                let radial_step = centered * (rem * blur_str * 0.14);

                var acc = vec4<f32>(0.0);
                var w_sum = 0.0;
                for (var i = -4; i <= 4; i = i + 1) {
                    let fi = f32(i) / 4.0;
                    let w = 1.0 - abs(fi) * 0.55;
                    acc = acc + sample_clamped_zero(base_uv - radial_step * fi) * w;
                    w_sum = w_sum + w;
                }
                let blurred = acc / max(w_sum, 1e-5);
                let alpha_fade = smoothstep(0.0, 0.45, p);
                out_col = blurred * alpha_fade;
            }
        }
        case 5u: {
            // GPU Whip Pan with high-velocity Cubic Slide + 11-tap Directional Motion Blur
            if (p <= 0.0001) {
                out_col = vec4<f32>(0.0);
            } else {
                let inv_p = 1.0 - p;
                let ease = 1.0 - inv_p * inv_p * inv_p;
                let rem = 1.0 - ease;
                let sign_dir = select(-1.0, 1.0, u.is_in != 0u);
                let dir = vec2<f32>(u.params.x, u.params.y);
                let blur_str = clamp(u.params.z, 0.0, 1.0);
                let shift = dir * rem * sign_dir;
                // Velocity peaks strongly while panning, drops smoothly to 0 at p=1
                let vel = 3.0 * inv_p * inv_p;
                let blur_vec = dir * clamp(vel * blur_str * 0.08, 0.0, 0.22);

                var acc = vec4<f32>(0.0);
                var w_sum = 0.0;
                for (var i = -5; i <= 5; i = i + 1) {
                    let fi = f32(i) / 5.0;
                    let w = 1.0 - abs(fi) * 0.5;
                    acc = acc + sample_clamped_zero(uv + shift + blur_vec * fi) * w;
                    w_sum = w_sum + w;
                }
                let blurred = acc / max(w_sum, 1e-5);
                let edge_fade = smoothstep(0.0, 0.25, p);
                out_col = blurred * edge_fade;
            }
        }
        case 6u: {
            // GPU Luma Matte (perceptual Rec.709 luminance threshold reveal)
            if (p <= 0.0001) {
                out_col = vec4<f32>(0.0);
            } else {
                let softness = clamp(u.params.x, 0.02, 0.5);
                let invert = u.params.y > 0.5;
                let straight = src.rgb / max(src.a, 1e-5);
                let lin_luma = clamp(dot(straight, vec3<f32>(0.2126, 0.7152, 0.0722)), 0.0, 1.0);
                let perc_luma = select(0.0, pow(lin_luma, 1.0 / 2.2), lin_luma > 1e-6);
                // Bright highlights appear first (or shadows first when inverted)
                let key_val = select(1.0 - perc_luma, perc_luma, invert);
                let thresh = mix(-softness, 1.0 + softness, p);
                let mask = smoothstep(key_val - softness, key_val + softness, thresh);
                out_col = src * mask;
            }
        }
        default: {
            out_col = src;
        }
    }

    textureStore(dst_tex, vec2<i32>(gid.xy), out_col);
}
