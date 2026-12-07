// Primary Color Grading in Linear Rec.709 (Camera Branch ONLY; Graphics/Slides bypass!).

struct GradeUniforms {
    exposure_ev: f32,
    contrast: f32,
    pivot: f32,
    saturation: f32,
    temperature: f32,
    tint: f32,
    _pad0: f32,
    _pad1: f32,
    lift: vec4<f32>,
    gamma: vec4<f32>,
    gain: vec4<f32>,
}

@group(0) @binding(0) var src_linear: texture_2d<f32>;
@group(0) @binding(1) var dst_linear: texture_storage_2d<rgba16float, write>;
@group(0) @binding(2) var<uniform> u: GradeUniforms;

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(dst_linear);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    let coord = vec2<i32>(gid.xy);
    let p = textureLoad(src_linear, coord, 0);
    let a = clamp(p.a, 0.0, 1.0);
    var rgb = select(vec3<f32>(0.0), p.rgb / max(a, 1e-5), a > 1e-5);

    // 1. Exposure (photographic stops in linear space)
    rgb = rgb * exp2(u.exposure_ev);

    // 2. White Balance (Temperature & Tint)
    let wb = vec3<f32>(
        1.0 + u.temperature * 0.15,
        1.0 + u.tint * 0.10,
        1.0 - u.temperature * 0.15,
    );
    rgb = rgb * max(wb, vec3<f32>(0.1));

    // 3. Lift / Gamma / Gain
    rgb = max(rgb * u.gain.rgb + u.lift.rgb, vec3<f32>(0.0));
    let inv_gamma = vec3<f32>(1.0) / max(u.gamma.rgb, vec3<f32>(0.1));
    rgb = pow(max(rgb, vec3<f32>(1e-6)), inv_gamma);

    // 4. Contrast around linear mid-gray pivot (0.18 default)
    let piv = max(u.pivot, 0.01);
    rgb = max((rgb - piv) * u.contrast + piv, vec3<f32>(0.0));

    // 5. Saturation (Rec.709 linear luma weights)
    let luma = dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    rgb = max(mix(vec3<f32>(luma), rgb, u.saturation), vec3<f32>(0.0));

    textureStore(dst_linear, coord, vec4<f32>(rgb * a, a));
}
