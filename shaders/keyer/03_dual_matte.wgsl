// Pass 3: Perceptual Dual Matte (Soft Edge + Core Matte) with Highlight Soft-Knee Protection
// and Garbage / Holdout Mask Boxes.
// Output RGBA16F: R = SoftAlpha, G = CoreAlpha, B = SpillScore, A = RawAlpha.

struct DualMatteUniforms {
    key_color: vec3<f32>,
    screen_balance: f32,
    key_mode: u32,        // 0 = green, 1 = blue
    highlight_knee: f32,  // protects bright white glasses/skin reflections from holes!
    core_gain: f32,       // aggressive core solidity boost
    _pad0: u32,
    // Normalized [left, top, right, bottom] inside which presenter lives (outside = 0 alpha)
    garbage_box: vec4<f32>,
    // Optional holdout box [left, top, right, bottom] (if right > left, forces alpha = 1)
    holdout_box: vec4<f32>,
}

@group(0) @binding(0) var key_branch_tex: texture_2d<f32>;
@group(0) @binding(1) var screen_field_tex: texture_2d<f32>;
@group(0) @binding(2) var dst_dual_matte: texture_storage_2d<rgba16float, write>;
@group(0) @binding(3) var<uniform> u: DualMatteUniforms;

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(dst_dual_matte);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    let coord = vec2<i32>(gid.xy);
    let uv = (vec2<f32>(gid.xy) + 0.5) / vec2<f32>(dims);

    // 1. Garbage Matte (outside active studio region -> guaranteed 0.0)
    if (uv.x < u.garbage_box.x || uv.y < u.garbage_box.y || uv.x > u.garbage_box.z || uv.y > u.garbage_box.w) {
        textureStore(dst_dual_matte, coord, vec4<f32>(0.0, 0.0, 0.0, 0.0));
        return;
    }

    // 2. Holdout Matte (protects green props / logos inside foreground)
    if (u.holdout_box.z > u.holdout_box.x && u.holdout_box.w > u.holdout_box.y) {
        if (uv.x >= u.holdout_box.x && uv.y >= u.holdout_box.y && uv.x <= u.holdout_box.z && uv.y <= u.holdout_box.w) {
            textureStore(dst_dual_matte, coord, vec4<f32>(1.0, 1.0, 0.0, 1.0));
            return;
        }
    }

    let pix = textureLoad(key_branch_tex, coord, 0).rgb;
    let scr_sample = textureLoad(screen_field_tex, coord, 0);
    let scr = select(u.key_color, scr_sample.rgb, scr_sample.a > 0.1);

    var d_pix: f32;
    var d_scr: f32;
    var bg_other_min: f32;
    if (u.key_mode == 0u) {
        d_pix = pix.g - mix(pix.r, pix.b, u.screen_balance);
        d_scr = max(scr.g - mix(scr.r, scr.b, u.screen_balance), 0.08);
        bg_other_min = min(pix.r, pix.b);
    } else {
        d_pix = pix.b - mix(pix.r, pix.g, u.screen_balance);
        d_scr = max(scr.b - mix(scr.r, scr.g, u.screen_balance), 0.08);
        bg_other_min = min(pix.r, pix.g);
    }

    // Highlight Soft-Knee Protection:
    // Bright neutral specular highlights (e.g. white glasses reflection R=0.97, G=0.99, B=0.97)
    // have high min(R,B) and tiny relative green excess -> force alpha solidly to 1.0!
    let max_c = max(max(pix.r, pix.g), pix.b);
    let min_c = min(min(pix.r, pix.g), pix.b);
    let chroma = max_c - min_c;
    let is_bright_neutral = smoothstep(0.75, 0.90, bg_other_min) * (1.0 - smoothstep(0.05, 0.18, chroma));
    let knee_atten = 1.0 - is_bright_neutral * clamp(u.highlight_knee, 0.0, 1.0);

    let effective_d = max(d_pix, 0.0) * knee_atten;
    let screen_ratio = clamp(effective_d / d_scr, 0.0, 1.0);

    // Soft Edge Matte preserves fine hair & semi-transparent motion blur
    let soft_alpha = 1.0 - screen_ratio;

    // Core Matte uses steeper foreground lock to eliminate holes inside skin/clothing
    let core_alpha = clamp(1.0 - screen_ratio * u.core_gain, 0.0, 1.0);
    let spill_score = clamp(max(d_pix, 0.0) * soft_alpha, 0.0, 1.0);

    textureStore(dst_dual_matte, coord, vec4<f32>(soft_alpha, core_alpha, spill_score, soft_alpha));
}
