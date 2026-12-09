//! Automatic Greenscreen Pre-Scan:
//! Samples border strips of a raw RGBA8 frame to estimate dominant screen color,
//! illumination non-uniformity (deciding whether IBK is needed), and initial keyer parameters.

use crate::params::{ChromaKeyParams, KeyMode};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GreenscreenScanResult {
    pub detected_mode: KeyMode,
    pub median_screen_rgb: [f32; 3],
    pub illumination_spread: f32,
    pub recommend_ibk: bool,
    pub suggested_params: ChromaKeyParams,
}

pub fn prescan_greenscreen_rgba(rgba: &[u8], width: u32, height: u32) -> GreenscreenScanResult {
    let w = width as usize;
    let h = height as usize;
    let mut rs = Vec::new();
    let mut gs = Vec::new();
    let mut bs = Vec::new();

    // Sample left, right, and top border strips (10% margin) with stride 4 for speed
    if w >= 2 && h >= 2 {
        let margin_x = (w / 10).max(2).min(w);
        let margin_y = (h / 10).max(2).min(h);
        for y in (0..h).step_by(4) {
            for x in (0..w).step_by(4) {
                if x < margin_x || x >= w.saturating_sub(margin_x) || y < margin_y {
                    let off = (y * w + x) * 4;
                    if off + 3 < rgba.len() {
                        rs.push(rgba[off] as f32 / 255.0);
                        gs.push(rgba[off + 1] as f32 / 255.0);
                        bs.push(rgba[off + 2] as f32 / 255.0);
                    }
                }
            }
        }
    }

    if rs.is_empty() {
        return GreenscreenScanResult {
            detected_mode: KeyMode::Green,
            median_screen_rgb: [0.14, 0.76, 0.16],
            illumination_spread: 0.0,
            recommend_ibk: false,
            suggested_params: ChromaKeyParams::default(),
        };
    }

    rs.sort_by(|a, b| a.total_cmp(b));
    gs.sort_by(|a, b| a.total_cmp(b));
    bs.sort_by(|a, b| a.total_cmp(b));

    let mid = rs.len() / 2;
    let p10 = rs.len() / 10;
    let p90 = (rs.len() * 9) / 10;

    let med = [rs[mid], gs[mid], bs[mid]];
    let detected_mode = if med[1] >= med[2] {
        KeyMode::Green
    } else {
        KeyMode::Blue
    };

    let spread = match detected_mode {
        KeyMode::Green => (gs[p90] - gs[p10]).abs(),
        KeyMode::Blue => (bs[p90] - bs[p10]).abs(),
    };
    let recommend_ibk = spread > 0.06;

    let params = ChromaKeyParams {
        key_mode: detected_mode,
        key_color: med,
        use_ibk: recommend_ibk,
        ..Default::default()
    };

    GreenscreenScanResult {
        detected_mode,
        median_screen_rgb: med,
        illumination_spread: spread,
        recommend_ibk,
        suggested_params: params,
    }
}
