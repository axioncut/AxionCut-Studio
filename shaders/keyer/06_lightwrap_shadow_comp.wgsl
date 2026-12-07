// Pass 6: Grounding Soft Alpha Shadow -> Porter-Duff Over -> Correct Inner-Edge Light Wrap!
// Fixes Review C2: Light Wrap mask is `clamp(alpha - blurred_alpha, 0, 1) * alpha` so
// background ambient light wraps ONTO the foreground edge, NEVER into the empty background!

struct CompUniforms {
    light_wrap_intensity: f32,
    light_wrap_radius_px: i32,
    soft_shadow_opacity: f32,
    soft_shadow_radius_px: i32,
    shadow_offset_px: vec2<f32>,
    view_mode: u32, // 0=Final, 1=Alpha, 2=StatusMap, 3=Checkerboard, 4=4-Up Split
    _pad0: u32,
}

@group(0) @binding(0) var bg_linear_tex: texture_2d<f32>;
@group(0) @binding(1) var fg_premult_tex: texture_2d<f32>;
@group(0) @binding(2) var matte_tex: texture_2d<f32>;
@group(0) @binding(3) var orig_srgb_tex: texture_2d<f32>;
@group(0) @binding(4) var dst_srgb_out: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(5) var<uniform> u: CompUniforms;

fn linear_to_srgb_c(c: f32) -> f32 {
    let x = clamp(c, 0.0, 1.0);
    if (x <= 0.0031308) {
        return x * 12.92;
    }
    return 1.055 * pow(x, 1.0 / 2.4) - 0.055;
}

fn linear_to_srgb(v: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(linear_to_srgb_c(v.r), linear_to_srgb_c(v.g), linear_to_srgb_c(v.b));
}

fn sample_box_alpha(coord: vec2<i32>, dims: vec2<i32>, radius: i32) -> f32 {
    let r = clamp(radius, 1, 16);
    let step = max(r / 3, 1);
    var sum = 0.0;
    var cnt = 0.0;
    for (var dy: i32 = -r; dy <= r; dy = dy + step) {
        for (var dx: i32 = -r; dx <= r; dx = dx + step) {
            let sc = clamp(coord + vec2<i32>(dx, dy), vec2<i32>(0), dims - vec2<i32>(1));
            sum = sum + textureLoad(matte_tex, sc, 0).r;
            cnt = cnt + 1.0;
        }
    }
    return sum / max(cnt, 1.0);
}

fn sample_box_bg(coord: vec2<i32>, dims: vec2<i32>, radius: i32) -> vec3<f32> {
    let r = clamp(radius, 1, 16);
    let step = max(r / 3, 1);
    var sum = vec3<f32>(0.0);
    var cnt = 0.0;
    for (var dy: i32 = -r; dy <= r; dy = dy + step) {
        for (var dx: i32 = -r; dx <= r; dx = dx + step) {
            let sc = clamp(coord + vec2<i32>(dx, dy), vec2<i32>(0), dims - vec2<i32>(1));
            sum = sum + textureLoad(bg_linear_tex, sc, 0).rgb;
            cnt = cnt + 1.0;
        }
    }
    return sum / max(cnt, 1.0);
}

fn render_mode_at(coord: vec2<i32>, dims: vec2<i32>, mode: u32) -> vec4<f32> {
    let m = textureLoad(matte_tex, coord, 0);
    let alpha = clamp(m.r, 0.0, 1.0);
    let spill = m.b;

    if (mode == 1u) {
        // Pure Alpha Matte view (S/W)
        return vec4<f32>(vec3<f32>(alpha), 1.0);
    }
    if (mode == 5u) {
        // Straight sRGB + real keyed Alpha for direct multi-track compositing
        if (alpha <= 0.001) {
            return vec4<f32>(0.0, 0.0, 0.0, 0.0);
        }
        let fg_p = textureLoad(fg_premult_tex, coord, 0);
        let straight_lin = fg_p.rgb / max(alpha, 0.001);
        return vec4<f32>(linear_to_srgb(straight_lin), alpha);
    }
    if (mode == 2u) {
        // Diagnostic Status Map:
        // Cyan = residual background noise (0.01..0.20)
        // Yellow = semi-transparent edge / hair (0.20..0.95)
        // Red = spill detected on foreground
        // White = solid core foreground, Black = clean background
        if (alpha <= 0.01) {
            return vec4<f32>(0.0, 0.0, 0.0, 1.0);
        } else if (alpha < 0.20) {
            return vec4<f32>(0.0, 0.85, 1.0, 1.0);
        } else if (alpha < 0.95) {
            return vec4<f32>(1.0, 0.85, 0.1, 1.0);
        } else if (spill > 0.08) {
            return vec4<f32>(1.0, 0.2, 0.2, 1.0);
        }
        return vec4<f32>(1.0, 1.0, 1.0, 1.0);
    }

    let fg = textureLoad(fg_premult_tex, coord, 0);
    var bg_lin: vec3<f32>;
    if (mode == 3u) {
        // Checkerboard background in linear space
        let chk = ((coord.x / 16) + (coord.y / 16)) & 1;
        bg_lin = select(vec3<f32>(0.18), vec3<f32>(0.42), chk == 1);
    } else {
        bg_lin = textureLoad(bg_linear_tex, coord, 0).rgb;
    }

    // 1. Optional Soft Alpha Shadow multiplied onto background BEFORE placing foreground
    if (u.soft_shadow_opacity > 0.001 && mode == 0u) {
        let sh_coord = clamp(
            coord - vec2<i32>(i32(u.shadow_offset_px.x), i32(u.shadow_offset_px.y)),
            vec2<i32>(0),
            dims - vec2<i32>(1),
        );
        let sh_alpha = sample_box_alpha(sh_coord, dims, u.soft_shadow_radius_px);
        bg_lin = bg_lin * (1.0 - sh_alpha * clamp(u.soft_shadow_opacity, 0.0, 0.85));
    }

    // 2. Porter-Duff Over in Linear Premultiplied space
    var comp_lin = fg.rgb + bg_lin * (1.0 - alpha);

    // 3. Correct Inner-Edge Light Wrap: wraps blurred BG onto foreground edge ONLY!
    if (u.light_wrap_intensity > 0.001 && alpha > 0.01 && mode == 0u) {
        let blur_a = sample_box_alpha(coord, dims, u.light_wrap_radius_px);
        let inner_edge = clamp(alpha - blur_a, 0.0, 1.0) * alpha;
        let bg_blur = sample_box_bg(coord, dims, u.light_wrap_radius_px);
        comp_lin = comp_lin + bg_blur * (inner_edge * u.light_wrap_intensity);
    }

    return vec4<f32>(linear_to_srgb(comp_lin), 1.0);
}

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = vec2<i32>(textureDimensions(dst_srgb_out));
    if (i32(gid.x) >= dims.x || i32(gid.y) >= dims.y) {
        return;
    }
    let coord = vec2<i32>(gid.xy);

    if (u.view_mode == 4u) {
        // 4-Up Split Diagnostic View:
        // Top-Left: Original | Top-Right: Alpha Matte (S/W)
        // Bottom-Left: Status Map | Bottom-Right: Final Composite
        let half = dims / 2;
        let qx = i32(gid.x) >= half.x;
        let qy = i32(gid.y) >= half.y;
        let src_c = clamp((coord % half) * 2, vec2<i32>(0), dims - vec2<i32>(1));
        var col: vec4<f32>;
        if (!qx && !qy) {
            col = vec4<f32>(textureLoad(orig_srgb_tex, src_c, 0).rgb, 1.0);
        } else if (qx && !qy) {
            col = render_mode_at(src_c, dims, 1u);
        } else if (!qx && qy) {
            col = render_mode_at(src_c, dims, 2u);
        } else {
            col = render_mode_at(src_c, dims, 0u);
        }
        textureStore(dst_srgb_out, coord, col);
        return;
    }

    let col = render_mode_at(coord, dims, u.view_mode);
    textureStore(dst_srgb_out, coord, col);
}
