// Pass 2a & 2b: IBK (Image-Based Keyer) Screen Field Estimation without Chicken-and-Egg Leak.
// Entry `isolate_fg` masks foreground pixels to alpha=0 so only pure screen pixels survive.
// Entry `inpaint_step` iteratively diffuses pure screen pixels across masked foreground holes
// to reconstruct uneven lighting, folds, and shadows behind the presenter.

struct IbkUniforms {
    key_color: vec3<f32>,
    screen_balance: f32,
    key_mode: u32, // 0 = green, 1 = blue
    use_ibk: u32,
    step_radius: i32,
    _pad0: u32,
}

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var dst_tex: texture_storage_2d<rgba16float, write>;
@group(0) @binding(2) var<uniform> u: IbkUniforms;

@compute @workgroup_size(16, 16, 1)
fn isolate_fg(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(dst_tex);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    let coord = vec2<i32>(gid.xy);
    if (u.use_ibk == 0u) {
        textureStore(dst_tex, coord, vec4<f32>(u.key_color, 1.0));
        return;
    }

    let p = textureLoad(src_tex, coord, 0).rgb;
    var dominance: f32;
    if (u.key_mode == 0u) {
        dominance = p.g - mix(p.r, p.b, u.screen_balance);
    } else {
        dominance = p.b - mix(p.r, p.g, u.screen_balance);
    }
    // Conservative pure-screen threshold: only pixels clearly belonging to the screen
    // keep alpha = 1.0; all skin/clothing/glasses/edges are masked out (alpha = 0.0)!
    let is_screen = dominance > 0.14 && (p.r + p.g + p.b) > 0.15;
    if (is_screen) {
        textureStore(dst_tex, coord, vec4<f32>(p, 1.0));
    } else {
        textureStore(dst_tex, coord, vec4<f32>(0.0, 0.0, 0.0, 0.0));
    }
}

@compute @workgroup_size(16, 16, 1)
fn inpaint_step(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(dst_tex);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    let coord = vec2<i32>(gid.xy);
    let cur = textureLoad(src_tex, coord, 0);
    if (cur.a > 0.99) {
        textureStore(dst_tex, coord, cur);
        return;
    }

    let r = max(u.step_radius, 1);
    var acc = vec3<f32>(0.0);
    var wsum = 0.0;
    let offsets = array<vec2<i32>, 8>(
        vec2<i32>(-r, 0), vec2<i32>(r, 0), vec2<i32>(0, -r), vec2<i32>(0, r),
        vec2<i32>(-r, -r), vec2<i32>(r, -r), vec2<i32>(-r, r), vec2<i32>(r, r),
    );
    for (var i: i32 = 0; i < 8; i = i + 1) {
        let sc = clamp(coord + offsets[i], vec2<i32>(0), vec2<i32>(dims) - vec2<i32>(1));
        let s = textureLoad(src_tex, sc, 0);
        if (s.a > 0.01) {
            let w = select(0.7, 1.0, i < 4) * s.a;
            acc = acc + s.rgb * w;
            wsum = wsum + w;
        }
    }

    if (wsum > 0.001) {
        textureStore(dst_tex, coord, vec4<f32>(acc / wsum, 0.95));
    } else {
        textureStore(dst_tex, coord, vec4<f32>(u.key_color, 0.0));
    }
}
