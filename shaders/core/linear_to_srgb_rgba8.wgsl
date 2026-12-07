// Convert Linear Rec.709 Premultiplied Rgba16Float to sRGB Rgba8Unorm for export / QOI / PNG.

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var dst_tex: texture_storage_2d<rgba8unorm, write>;

fn linear_to_srgb_channel(c: f32) -> f32 {
    let x = clamp(c, 0.0, 1.0);
    if (x <= 0.0031308) {
        return x * 12.92;
    }
    return 1.055 * pow(x, 1.0 / 2.4) - 0.055;
}

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(dst_tex);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    let p = textureLoad(src_tex, vec2<i32>(gid.xy), 0);
    let a = clamp(p.a, 0.0, 1.0);
    var straight = vec3<f32>(0.0);
    if (a > 1e-5) {
        straight = p.rgb / a;
    }
    let srgb = vec3<f32>(
        linear_to_srgb_channel(straight.r),
        linear_to_srgb_channel(straight.g),
        linear_to_srgb_channel(straight.b),
    );
    textureStore(dst_tex, vec2<i32>(gid.xy), vec4<f32>(srgb, a));
}
