// Convert sRGB RGBA8 input texture to Linear Rec.709 Rgba16Float with Premultiplied Alpha.

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var dst_tex: texture_storage_2d<rgba16float, write>;

fn srgb_to_linear_channel(c: f32) -> f32 {
    if (c <= 0.04045) {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(dst_tex);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    let p = textureLoad(src_tex, vec2<i32>(gid.xy), 0);
    let lin = vec3<f32>(
        srgb_to_linear_channel(p.r),
        srgb_to_linear_channel(p.g),
        srgb_to_linear_channel(p.b),
    );
    let a = clamp(p.a, 0.0, 1.0);
    textureStore(dst_tex, vec2<i32>(gid.xy), vec4<f32>(lin * a, a));
}
