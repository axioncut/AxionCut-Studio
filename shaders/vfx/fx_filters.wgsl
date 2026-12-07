// Standard GPU VFX Filter Library: Blur, Sharpen, Vignette, Mosaic/PII Redaction, Film Grain.

struct FxUniforms {
    mode: u32,       // 0=Blur, 1=Sharpen, 2=Vignette, 3=Mosaic, 4=FilmGrain
    param_a: f32,    // radius / strength / block_size
    param_b: f32,    // softness / seed
    _pad0: u32,
    // Optional normalized mask box [left, top, right, bottom] (used e.g. for PII Mosaic!)
    mask_box: vec4<f32>,
}

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var dst_tex: texture_storage_2d<rgba16float, write>;
@group(0) @binding(2) var<uniform> u: FxUniforms;

fn hash12(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.x, p.y, p.x) * 0.1031);
    p3 = p3 + dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = vec2<i32>(textureDimensions(dst_tex));
    if (i32(gid.x) >= dims.x || i32(gid.y) >= dims.y) {
        return;
    }
    let coord = vec2<i32>(gid.xy);
    let uv = (vec2<f32>(gid.xy) + 0.5) / vec2<f32>(dims);
    let orig = textureLoad(src_tex, coord, 0);

    // Restrict effect to mask_box when defined
    if (uv.x < u.mask_box.x || uv.y < u.mask_box.y || uv.x > u.mask_box.z || uv.y > u.mask_box.w) {
        textureStore(dst_tex, coord, orig);
        return;
    }

    if (u.mode == 0u) {
        // Kawase / Box Blur
        let r = clamp(i32(u.param_a), 1, 12);
        let step = max(r / 3, 1);
        var acc = vec4<f32>(0.0);
        var cnt = 0.0;
        for (var dy: i32 = -r; dy <= r; dy = dy + step) {
            for (var dx: i32 = -r; dx <= r; dx = dx + step) {
                let sc = clamp(coord + vec2<i32>(dx, dy), vec2<i32>(0), dims - vec2<i32>(1));
                acc = acc + textureLoad(src_tex, sc, 0);
                cnt = cnt + 1.0;
            }
        }
        textureStore(dst_tex, coord, acc / max(cnt, 1.0));
        return;
    }

    if (u.mode == 1u) {
        // Unsharp Mask Sharpen
        let up = textureLoad(src_tex, clamp(coord + vec2<i32>(0, -1), vec2<i32>(0), dims - vec2<i32>(1)), 0);
        let dn = textureLoad(src_tex, clamp(coord + vec2<i32>(0, 1), vec2<i32>(0), dims - vec2<i32>(1)), 0);
        let lt = textureLoad(src_tex, clamp(coord + vec2<i32>(-1, 0), vec2<i32>(0), dims - vec2<i32>(1)), 0);
        let rt = textureLoad(src_tex, clamp(coord + vec2<i32>(1, 0), vec2<i32>(0), dims - vec2<i32>(1)), 0);
        let blur = (up + dn + lt + rt) * 0.25;
        let sharp = max(orig.rgb + (orig.rgb - blur.rgb) * u.param_a, vec3<f32>(0.0));
        textureStore(dst_tex, coord, vec4<f32>(sharp, orig.a));
        return;
    }

    if (u.mode == 2u) {
        // Vignette
        let d = length((uv - vec2<f32>(0.5)) * vec2<f32>(1.4, 1.4));
        let vig = 1.0 - smoothstep(1.0 - u.param_b, 1.25, d) * clamp(u.param_a, 0.0, 1.0);
        textureStore(dst_tex, coord, vec4<f32>(orig.rgb * vig, orig.a));
        return;
    }

    if (u.mode == 3u) {
        // Mosaic / Pixelate (PII Redaction!)
        let blk = max(i32(u.param_a), 2);
        let snapped = (coord / blk) * blk + vec2<i32>(blk / 2);
        let sc = clamp(snapped, vec2<i32>(0), dims - vec2<i32>(1));
        textureStore(dst_tex, coord, textureLoad(src_tex, sc, 0));
        return;
    }

    // Mode 4: Temporal Procedural Film Grain
    let g = (hash12(vec2<f32>(gid.xy) + vec2<f32>(u.param_b * 137.0, u.param_b * 293.0)) - 0.5) * u.param_a;
    textureStore(dst_tex, coord, vec4<f32>(max(orig.rgb + vec3<f32>(g), vec3<f32>(0.0)), orig.a));
}
