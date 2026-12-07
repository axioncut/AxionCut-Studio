// Pass 5: Camera IDT (sRGB -> Linear Rec.709) + Luma-Preserving Despill + Mandatory Premultiply.
// Uses exact Rec.709 linear luma weights (0.2126, 0.7152, 0.0722).
// Output: Linear Rec.709 Premultiplied RGBA16F (`rgb_despilled * alpha, alpha`).

struct DespillUniforms {
    key_mode: u32,       // 0 = green, 1 = blue
    despill_method: u32, // 0 = average(R,B), 1 = max(R,B), 2 = weighted balance
    strength: f32,
    luma_restore: f32,
    bg_tint: vec3<f32>,
    bg_tint_strength: f32,
}

@group(0) @binding(0) var orig_rgb_tex: texture_2d<f32>;
@group(0) @binding(1) var final_matte_tex: texture_2d<f32>;
@group(0) @binding(2) var dst_premult_fg: texture_storage_2d<rgba16float, write>;
@group(0) @binding(3) var<uniform> u: DespillUniforms;

fn srgb_to_linear(c: f32) -> f32 {
    if (c <= 0.04045) {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(dst_premult_fg);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    let coord = vec2<i32>(gid.xy);
    let raw = textureLoad(orig_rgb_tex, coord, 0).rgb;
    let alpha = clamp(textureLoad(final_matte_tex, coord, 0).r, 0.0, 1.0);

    // Apply IDT to unsmoothed original RGB -> Linear Rec.709
    var rgb = vec3<f32>(
        srgb_to_linear(raw.r),
        srgb_to_linear(raw.g),
        srgb_to_linear(raw.b),
    );

    let luma_weights = vec3<f32>(0.2126, 0.7152, 0.0722);
    let orig_luma = dot(rgb, luma_weights);

    var spill = 0.0;
    if (u.key_mode == 0u) {
        var limit: f32;
        if (u.despill_method == 1u) {
            limit = max(rgb.r, rgb.b);
        } else {
            limit = 0.5 * (rgb.r + rgb.b);
        }
        let clamped_g = min(rgb.g, limit);
        spill = max(rgb.g - clamped_g, 0.0) * clamp(u.strength, 0.0, 1.0);
        rgb.g = rgb.g - spill;
    } else {
        var limit: f32;
        if (u.despill_method == 1u) {
            limit = max(rgb.r, rgb.g);
        } else {
            limit = 0.5 * (rgb.r + rgb.g);
        }
        let clamped_b = min(rgb.b, limit);
        spill = max(rgb.b - clamped_b, 0.0) * clamp(u.strength, 0.0, 1.0);
        rgb.b = rgb.b - spill;
    }

    // Luma restoration prevents dark/muddy hair & skin edges after green suppression
    let new_luma = dot(rgb, luma_weights);
    let luma_delta = (orig_luma - new_luma) * clamp(u.luma_restore, 0.0, 1.0);
    rgb = max(rgb + vec3<f32>(luma_delta) + u.bg_tint * (spill * u.bg_tint_strength), vec3<f32>(0.0));

    // Mandatory Premultiply Alpha before any scaling/compositing
    textureStore(dst_premult_fg, coord, vec4<f32>(rgb * alpha, alpha));
}
