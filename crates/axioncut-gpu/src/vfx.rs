//! M9 Color Grading, `.cube` 3D LUT Tetrahedral Interpolation, Agent-Readable Color Scopes,
//! Shot-to-Shot Continuity Color Match, and Commercial-Safe KLT 2D Point Tracker.

use serde::{Deserialize, Serialize};

pub const WGSL_COLOR_GRADE: &str = include_str!("../../../shaders/vfx/color_grade.wgsl");
pub const WGSL_FX_FILTERS: &str = include_str!("../../../shaders/vfx/fx_filters.wgsl");

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColorGradeParams {
    pub exposure_ev: f32,
    pub contrast: f32,
    pub pivot: f32,
    pub saturation: f32,
    pub temperature: f32,
    pub tint: f32,
    pub lift: [f32; 3],
    pub gamma: [f32; 3],
    pub gain: [f32; 3],
}

impl Default for ColorGradeParams {
    fn default() -> Self {
        Self {
            exposure_ev: 0.0,
            contrast: 1.0,
            pivot: 0.18,
            saturation: 1.0,
            temperature: 0.0,
            tint: 0.0,
            lift: [0.0, 0.0, 0.0],
            gamma: [1.0, 1.0, 1.0],
            gain: [1.0, 1.0, 1.0],
        }
    }
}

/// `.cube` 3D LUT with exact Tetrahedral Interpolation (industry standard over trilinear).
#[derive(Debug, Clone)]
pub struct Lut3d {
    pub size: usize,
    pub data: Vec<[f32; 3]>,
}

impl Lut3d {
    pub fn parse_cube(text: &str) -> Result<Self, String> {
        let mut size: Option<usize> = None;
        let mut data = Vec::new();
        for line in text.lines() {
            let l = line.trim();
            if l.is_empty() || l.starts_with('#') || l.starts_with("TITLE") || l.starts_with("DOMAIN_") {
                continue;
            }
            if let Some(rest) = l.strip_prefix("LUT_3D_SIZE") {
                size = Some(rest.trim().parse::<usize>().map_err(|e| e.to_string())?);
                continue;
            }
            let parts: Vec<&str> = l.split_whitespace().collect();
            if parts.len() == 3 {
                let r = parts[0].parse::<f32>().map_err(|e| e.to_string())?;
                let g = parts[1].parse::<f32>().map_err(|e| e.to_string())?;
                let b = parts[2].parse::<f32>().map_err(|e| e.to_string())?;
                data.push([r, g, b]);
            }
        }
        let n = size.ok_or_else(|| "missing LUT_3D_SIZE".to_string())?;
        if !(2..=129).contains(&n) {
            return Err(format!("invalid LUT_3D_SIZE {n}: must be between 2 and 129"));
        }
        let expected = n
            .checked_mul(n)
            .and_then(|v| v.checked_mul(n))
            .ok_or_else(|| "LUT_3D_SIZE overflow".to_string())?;
        if data.len() != expected {
            return Err(format!("expected {expected} LUT entries, got {}", data.len()));
        }
        Ok(Self { size: n, data })
    }

    #[inline]
    fn at(&self, r: usize, g: usize, b: usize) -> [f32; 3] {
        // Standard `.cube` order: R varies fastest, then G, then B
        self.data[b * self.size * self.size + g * self.size + r]
    }

    /// Tetrahedral 3D-LUT lookup in `[0.0..1.0]^3`.
    pub fn sample_tetrahedral(&self, rgb: [f32; 3]) -> [f32; 3] {
        let max_i = (self.size - 1) as f32;
        let rx = rgb[0].clamp(0.0, 1.0) * max_i;
        let gx = rgb[1].clamp(0.0, 1.0) * max_i;
        let bx = rgb[2].clamp(0.0, 1.0) * max_i;

        let r0 = (rx.floor() as usize).min(self.size - 1);
        let g0 = (gx.floor() as usize).min(self.size - 1);
        let b0 = (bx.floor() as usize).min(self.size - 1);
        let r1 = (r0 + 1).min(self.size - 1);
        let g1 = (g0 + 1).min(self.size - 1);
        let b1 = (b0 + 1).min(self.size - 1);

        let fr = rx - r0 as f32;
        let fg = gx - g0 as f32;
        let fb = bx - b0 as f32;

        let c000 = self.at(r0, g0, b0);
        let c111 = self.at(r1, g1, b1);

        let (c1, c2, w1, w2, w3) = if fr >= fg {
            if fg >= fb {
                (self.at(r1, g0, b0), self.at(r1, g1, b0), fr - fg, fg - fb, fb)
            } else if fr >= fb {
                (self.at(r1, g0, b0), self.at(r1, g0, b1), fr - fb, fb - fg, fg)
            } else {
                (self.at(r0, g0, b1), self.at(r1, g0, b1), fb - fr, fr - fg, fg)
            }
        } else if fb >= fg {
            (self.at(r0, g0, b1), self.at(r0, g1, b1), fb - fg, fg - fr, fr)
        } else if fb >= fr {
            (self.at(r0, g1, b0), self.at(r0, g1, b1), fg - fb, fb - fr, fr)
        } else {
            (self.at(r0, g1, b0), self.at(r1, g1, b0), fg - fr, fr - fb, fb)
        };
        let w0 = 1.0 - w1 - w2 - w3;

        [
            c000[0] * w0 + c1[0] * w1 + c2[0] * w2 + c111[0] * w3,
            c000[1] * w0 + c1[1] * w1 + c2[1] * w2 + c111[1] * w3,
            c000[2] * w0 + c1[2] * w1 + c2[2] * w2 + c111[2] * w3,
        ]
    }
}

/// Structured, LLM-readable video scopes (histogram + IRE exposure + white balance statistics).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ColorScopesReport {
    pub avg_luma_ire: f32,
    pub clipped_highlights_pct: f32,
    pub crushed_blacks_pct: f32,
    pub mean_rgb: [f32; 3],
    pub luma_histogram_16: [u32; 16],
}

pub fn compute_color_scopes(rgba: &[u8]) -> ColorScopesReport {
    let mut hist = [0u32; 16];
    let mut sum_y = 0.0f64;
    let mut sum_r = 0.0f64;
    let mut sum_g = 0.0f64;
    let mut sum_b = 0.0f64;
    let mut clipped = 0u64;
    let mut crushed = 0u64;
    let mut count = 0u64;

    for px in rgba.as_chunks::<4>().0 {
        let r = px[0] as f64 / 255.0;
        let g = px[1] as f64 / 255.0;
        let b = px[2] as f64 / 255.0;
        let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        sum_y += y;
        sum_r += r;
        sum_g += g;
        sum_b += b;
        if y >= 0.99 {
            clipped += 1;
        }
        if y <= 0.01 {
            crushed += 1;
        }
        let bin = ((y * 16.0) as usize).min(15);
        hist[bin] += 1;
        count += 1;
    }

    let n = count.max(1) as f64;
    ColorScopesReport {
        avg_luma_ire: ((sum_y / n) * 100.0) as f32,
        clipped_highlights_pct: ((clipped as f64 / n) * 100.0) as f32,
        crushed_blacks_pct: ((crushed as f64 / n) * 100.0) as f32,
        mean_rgb: [(sum_r / n) as f32, (sum_g / n) as f32, (sum_b / n) as f32],
        luma_histogram_16: hist,
    }
}

/// Shot-to-Shot Continuity Color Match: estimates Exposure + Gain offsets to align `target` to `reference`.
pub fn compute_shot_color_match(ref_rgba: &[u8], target_rgba: &[u8]) -> ColorGradeParams {
    let ref_s = compute_color_scopes(ref_rgba);
    let tgt_s = compute_color_scopes(target_rgba);
    let mut p = ColorGradeParams::default();
    for c in 0..3 {
        let ratio = (ref_s.mean_rgb[c].max(0.02)) / (tgt_s.mean_rgb[c].max(0.02));
        p.gain[c] = ratio.clamp(0.5, 2.0);
    }
    p
}

/// Pure-Rust Commercial-Safe Kanade-Lucas-Tomasi (KLT) 2D Point Tracker.
/// Tracks a `(x, y)` feature point between consecutive grayscale/RGBA frames using
/// iterative Gauss-Newton optical flow over a `(2*half+1)^2` patch.
pub fn track_point_klt(
    prev_rgba: &[u8],
    curr_rgba: &[u8],
    width: u32,
    height: u32,
    point: [f32; 2],
    patch_half: i32,
    max_iters: usize,
) -> Option<[f32; 2]> {
    let w = width as i32;
    let h = height as i32;
    let min_len = (width as usize).saturating_mul(height as usize).saturating_mul(4);
    if w < 2 || h < 2 || prev_rgba.len() < min_len || curr_rgba.len() < min_len {
        return None;
    }
    let luma_at = |buf: &[u8], fx: f32, fy: f32| -> f32 {
        let x0 = (fx.floor() as i32).clamp(0, w - 2);
        let y0 = (fy.floor() as i32).clamp(0, h - 2);
        let ax = (fx - x0 as f32).clamp(0.0, 1.0);
        let ay = (fy - y0 as f32).clamp(0.0, 1.0);
        let sample = |x: i32, y: i32| -> f32 {
            let off = ((y * w + x) * 4) as usize;
            0.299 * buf[off] as f32 + 0.587 * buf[off + 1] as f32 + 0.114 * buf[off + 2] as f32
        };
        let top = sample(x0, y0) * (1.0 - ax) + sample(x0 + 1, y0) * ax;
        let bot = sample(x0, y0 + 1) * (1.0 - ax) + sample(x0 + 1, y0 + 1) * ax;
        top * (1.0 - ay) + bot * ay
    };

    // Precompute spatial gradients & 2x2 structure tensor G on `prev_rgba`
    let mut gxx = 0.0f64;
    let mut gxy = 0.0f64;
    let mut gyy = 0.0f64;
    let mut patch_t = Vec::new();
    let mut patch_ix = Vec::new();
    let mut patch_iy = Vec::new();

    for dy in -patch_half..=patch_half {
        for dx in -patch_half..=patch_half {
            let px = point[0] + dx as f32;
            let py = point[1] + dy as f32;
            let t_val = luma_at(prev_rgba, px, py);
            let ix = 0.5 * (luma_at(prev_rgba, px + 1.0, py) - luma_at(prev_rgba, px - 1.0, py));
            let iy = 0.5 * (luma_at(prev_rgba, px, py + 1.0) - luma_at(prev_rgba, px, py - 1.0));
            gxx += (ix as f64) * (ix as f64);
            gxy += (ix as f64) * (iy as f64);
            gyy += (iy as f64) * (iy as f64);
            patch_t.push(t_val);
            patch_ix.push(ix);
            patch_iy.push(iy);
        }
    }

    let det = gxx * gyy - gxy * gxy;
    if det.abs() < 1e-3 {
        return None; // Flat untrackable texture
    }

    let mut ux = 0.0f32;
    let mut uy = 0.0f32;

    for _ in 0..max_iters {
        let mut bx = 0.0f64;
        let mut by = 0.0f64;
        let mut k = 0usize;
        for dy in -patch_half..=patch_half {
            for dx in -patch_half..=patch_half {
                let cx = point[0] + ux + dx as f32;
                let cy = point[1] + uy + dy as f32;
                let it = patch_t[k] - luma_at(curr_rgba, cx, cy);
                bx += (it as f64) * (patch_ix[k] as f64);
                by += (it as f64) * (patch_iy[k] as f64);
                k += 1;
            }
        }
        let dux = ((gyy * bx - gxy * by) / det) as f32;
        let duy = ((-gxy * bx + gxx * by) / det) as f32;
        ux += dux;
        uy += duy;
        if dux * dux + duy * duy < 1e-4 {
            break;
        }
    }

    Some([point[0] + ux, point[1] + uy])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vfx_and_color_grade_wgsl_validate_with_naga() {
        for (name, src) in [("color_grade", WGSL_COLOR_GRADE), ("fx_filters", WGSL_FX_FILTERS)] {
            let module = naga::front::wgsl::parse_str(src)
                .unwrap_or_else(|e| panic!("WGSL parse failed for {name}: {}", e.emit_to_string(src)));
            let mut validator = naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::all(),
            );
            validator
                .validate(&module)
                .unwrap_or_else(|e| panic!("WGSL validation failed for {name}: {e:?}"));
        }
    }

    #[test]
    fn cube_3d_lut_tetrahedral_identity_and_klt_tracker_work() {
        // 2x2x2 identity .cube LUT
        let cube = "TITLE \"Id\"\nLUT_3D_SIZE 2\n\
            0 0 0\n1 0 0\n0 1 0\n1 1 0\n\
            0 0 1\n1 0 1\n0 1 1\n1 1 1\n";
        let lut = Lut3d::parse_cube(cube).unwrap();
        let res = lut.sample_tetrahedral([0.25, 0.5, 0.75]);
        assert!((res[0] - 0.25).abs() < 1e-5);
        assert!((res[1] - 0.50).abs() < 1e-5);
        assert!((res[2] - 0.75).abs() < 1e-5);

        // KLT point tracker on a Gaussian blob shifted by (+2.5, -1.5) pixels
        let (w, h) = (64u32, 64u32);
        let draw_blob = |cx: f32, cy: f32| -> Vec<u8> {
            let mut buf = vec![0u8; (w * h * 4) as usize];
            for y in 0..h {
                for x in 0..w {
                    let dx = x as f32 - cx;
                    let dy = y as f32 - cy;
                    let v = (255.0 * (-(dx * dx + dy * dy) / 36.0).exp()) as u8;
                    let off = ((y * w + x) * 4) as usize;
                    buf[off] = v;
                    buf[off + 1] = v;
                    buf[off + 2] = v;
                    buf[off + 3] = 255;
                }
            }
            buf
        };
        let f0 = draw_blob(32.0, 32.0);
        let f1 = draw_blob(34.5, 30.5);
        let tracked = track_point_klt(&f0, &f1, w, h, [32.0, 32.0], 8, 20).unwrap();
        assert!((tracked[0] - 34.5).abs() < 0.25, "x={}", tracked[0]);
        assert!((tracked[1] - 30.5).abs() < 0.25, "y={}", tracked[1]);
    }
}
