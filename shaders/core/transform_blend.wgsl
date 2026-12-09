// Transform + Crop + Blend compositing in Linear Rec.709 Premultiplied Alpha.

struct LayerUniforms {
    canvas_size: vec2<f32>,
    src_size: vec2<f32>,
    // Position offset in pixels relative to canvas center
    pos_px: vec2<f32>,
    scale: vec2<f32>,
    anchor: vec2<f32>,
    cos_rot: f32,
    sin_rot: f32,
    // Normalized crop [left, top, right, bottom]
    crop: vec4<f32>,
    opacity: f32,
    blend_mode: u32,
    _pad0: u32,
    _pad1: u32,
}

@group(0) @binding(0) var bg_tex: texture_2d<f32>;
@group(0) @binding(1) var fg_tex: texture_2d<f32>;
@group(0) @binding(2) var linear_sampler: sampler;
@group(0) @binding(3) var out_tex: texture_storage_2d<rgba16float, write>;
@group(0) @binding(4) var<uniform> u: LayerUniforms;

fn blend_rgb(bg: vec3<f32>, fg: vec3<f32>, mode: u32) -> vec3<f32> {
    switch mode {
        case 1u: { return bg * fg; } // Multiply
        case 2u: { return vec3<f32>(1.0) - (vec3<f32>(1.0) - bg) * (vec3<f32>(1.0) - fg); } // Screen
        case 3u: { // Overlay
            return select(
                vec3<f32>(1.0) - 2.0 * (vec3<f32>(1.0) - bg) * (vec3<f32>(1.0) - fg),
                2.0 * bg * fg,
                bg < vec3<f32>(0.5),
            );
        }
        case 4u: { return bg + fg; } // Add
        case 5u: { // W3C SoftLight
            let d = select(
                sqrt(max(bg, vec3<f32>(0.0))),
                ((16.0 * bg - 12.0) * bg + 4.0) * bg,
                bg <= vec3<f32>(0.25),
            );
            return select(
                bg + (2.0 * fg - 1.0) * (d - bg),
                bg - (1.0 - 2.0 * fg) * bg * (1.0 - bg),
                fg <= vec3<f32>(0.5),
            );
        }
        default: { return fg; } // Normal
    }
}

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(out_tex);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }

    let bg = textureLoad(bg_tex, vec2<i32>(gid.xy), 0);
    let px = vec2<f32>(f32(gid.x) + 0.5, f32(gid.y) + 0.5);

    // Canvas-centered coordinate with inverse transform into source pixel space
    let anchor_canvas = u.canvas_size * u.anchor + u.pos_px;
    let rel = px - anchor_canvas;

    // Inverse rotation
    let unrot = vec2<f32>(
        rel.x * u.cos_rot + rel.y * u.sin_rot,
        -rel.x * u.sin_rot + rel.y * u.cos_rot,
    );

    // Inverse scale + aspect fit to canvas
    let safe_scale = max(abs(u.scale), vec2<f32>(1e-5, 1e-5));
    let unscaled = unrot / safe_scale;
    let uv = (unscaled + u.canvas_size * u.anchor) / u.canvas_size;

    // Check normalized bounds and crop box
    if (uv.x < u.crop.x || uv.x > (1.0 - u.crop.z) || uv.y < u.crop.y || uv.y > (1.0 - u.crop.w)) {
        textureStore(out_tex, vec2<i32>(gid.xy), bg);
        return;
    }

    let fg_sample = textureSampleLevel(fg_tex, linear_sampler, uv, 0.0);
    let op = clamp(u.opacity, 0.0, 1.0);
    let fg_a = clamp(fg_sample.a * op, 0.0, 1.0);
    let fg_premult = fg_sample.rgb * op;

    if (fg_a <= 1e-6) {
        textureStore(out_tex, vec2<i32>(gid.xy), bg);
        return;
    }

    var out_rgb: vec3<f32>;
    if (u.blend_mode == 0u) {
        // Porter-Duff Over in Linear Premultiplied Alpha
        out_rgb = fg_premult + bg.rgb * (1.0 - fg_a);
    } else {
        let fg_straight = fg_premult / max(fg_a, 1e-5);
        let bg_straight = bg.rgb / max(bg.a, 1e-5);
        let blended = blend_rgb(bg_straight, fg_straight, u.blend_mode);
        out_rgb = blended * fg_a * bg.a + fg_premult * (1.0 - bg.a) + bg.rgb * (1.0 - fg_a);
    }
    let out_a = fg_a + bg.a * (1.0 - fg_a);
    textureStore(out_tex, vec2<i32>(gid.xy), vec4<f32>(out_rgb, out_a));
}
