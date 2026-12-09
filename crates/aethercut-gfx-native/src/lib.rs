//! AetherCut Native 2D Motion Graphics Engine (M11):
//! SIMD `vello_cpu 0.3` + `skrifa` TrueType shaping + Safe-Zone Auto-Fit +
//! SHA-256 State-Hash Frame Cache + Font Bundler (`aethercut.lock`).

pub mod fonts;
pub mod templates;

pub use fonts::{FittedTextBlock, FontLibrary, FontLockEntry, LoadedFont, fit_text_block};
pub use templates::{
    NativeOverlayTemplate, RenderedOverlay, parse_hex_color, render_native_template, spring_reveal,
};

use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// Stateful native vector renderer with deterministic SHA-256 frame cache.
pub struct NativeGfxEngine {
    pub fonts: FontLibrary,
    cache: Mutex<HashMap<String, Arc<RenderedOverlay>>>,
    cache_hits: Mutex<u64>,
    render_count: Mutex<u64>,
}

impl NativeGfxEngine {
    pub fn new() -> anyhow::Result<Self> {
        Ok(Self {
            fonts: FontLibrary::discover_system()?,
            cache: Mutex::new(HashMap::new()),
            cache_hits: Mutex::new(0),
            render_count: Mutex::new(0),
        })
    }

    pub fn render_cached(
        &self,
        tpl: &NativeOverlayTemplate,
        width: u32,
        height: u32,
    ) -> anyhow::Result<Arc<RenderedOverlay>> {
        let key_json = serde_json::to_string(&(tpl, width, height))?;
        let key = hex::encode(Sha256::digest(key_json.as_bytes()));
        if let Some(hit) = self.cache.lock().unwrap().get(&key) {
            *self.cache_hits.lock().unwrap() += 1;
            return Ok(hit.clone());
        }
        let rendered = Arc::new(render_native_template(tpl, width, height, &self.fonts));
        self.cache.lock().unwrap().insert(key, rendered.clone());
        *self.render_count.lock().unwrap() += 1;
        Ok(rendered)
    }

    pub fn cache_stats(&self) -> (u64, u64) {
        (*self.render_count.lock().unwrap(), *self.cache_hits.lock().unwrap())
    }

    /// Render overlay to a transparent PNG file (ready for direct Graphics-branch compositing).
    pub fn render_to_png(
        &self,
        tpl: &NativeOverlayTemplate,
        width: u32,
        height: u32,
        out_path: &Path,
    ) -> anyhow::Result<Arc<RenderedOverlay>> {
        let ov = self.render_cached(tpl, width, height)?;
        if let Some(parent) = out_path.parent()
            && !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        write_rgba_png(out_path, ov.width, ov.height, &ov.rgba8)?;
        Ok(ov)
    }
}

pub fn write_rgba_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> anyhow::Result<()> {
    let file = std::fs::File::create(path)?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header()?;
    writer.write_image_data(rgba)?;
    Ok(())
}

/// Convert straight RGBA8 sRGB overlay pixels into Linear Rec.709 premultiplied `f32` RGBA
/// (exact input contract for AetherCut's `Rgba16Float` GPU compositor!).
pub fn srgb_rgba8_to_linear_premult_f32(rgba8: &[u8]) -> Vec<f32> {
    let mut out = Vec::with_capacity(rgba8.len());
    for px in rgba8.as_chunks::<4>().0 {
        let a = px[3] as f32 / 255.0;
        let r = srgb_to_linear(px[0] as f32 / 255.0) * a;
        let g = srgb_to_linear(px[1] as f32 / 255.0) * a;
        let b = srgb_to_linear(px[2] as f32 / 255.0) * a;
        out.extend_from_slice(&[r, g, b, a]);
    }
    out
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_german_title_auto_wraps_inside_safe_zone_without_clipping() {
        let engine = NativeGfxEngine::new().expect("system font discovery");
        let tpl = NativeOverlayTemplate::ChapterCard {
            chapter_label: "KAPITEL 03".into(),
            title: "Donaudampfschifffahrtsgesellschafts-Architekturübersicht für KI-Agenten-Workflows".into(),
            accent_hex: "#3B82F6".into(),
            progress: 1.0,
        };
        let ov = engine.render_cached(&tpl, 1920, 1080).unwrap();
        // Verify bbox stays strictly inside 5% Broadcast Title Safe-Zone
        assert!(ov.content_bbox_px[0] >= 96.0 - 1.0);
        assert!(ov.content_bbox_px[2] <= 1920.0 - 96.0 + 1.0);
        // Verify non-transparent rendered pixels exist (text + card rendered!)
        let opaque_pixels = ov.rgba8.as_chunks::<4>().0.iter().filter(|p| p[3] > 200).count();
        assert!(opaque_pixels > 50_000, "expected rendered chapter card pixels, got {opaque_pixels}");

        // Verify state-hash cache hits on repeated call
        let _ = engine.render_cached(&tpl, 1920, 1080).unwrap();
        assert_eq!(engine.cache_stats(), (1, 1));
    }

    #[test]
    fn lower_third_arrow_subtitle_and_font_bundler_work() {
        let engine = NativeGfxEngine::new().unwrap();
        let lt = engine
            .render_cached(
                &NativeOverlayTemplate::LowerThird {
                    title: "Dr. Max Mustermann".into(),
                    subtitle: "KI-Systemarchitektur · Universität Salzburg".into(),
                    accent_hex: "#22C55E".into(),
                    progress: 0.9,
                    align_right: false,
                },
                1280,
                720,
            )
            .unwrap();
        assert!(lt.rgba8.as_chunks::<4>().0.iter().any(|p| p[3] > 220));

        // Linear premult conversion check: transparent pixel stays 0, opaque white becomes 1.0
        let lin = srgb_rgba8_to_linear_premult_f32(&[0, 0, 0, 0, 255, 255, 255, 255]);
        assert_eq!(&lin[0..4], &[0.0, 0.0, 0.0, 0.0]);
        assert!((lin[4] - 1.0).abs() < 1e-4 && (lin[7] - 1.0).abs() < 1e-4);

        // Font bundler writes assets/fonts/*.ttf + SHA-256 lock entries
        let tmp = std::env::temp_dir().join("aethercut_font_bundle_test");
        let _ = std::fs::remove_dir_all(&tmp);
        let locks = engine.fonts.bundle_into_project(&tmp).unwrap();
        assert_eq!(locks.len(), 3);
        for l in &locks {
            assert_eq!(l.sha256.len(), 64);
            assert!(tmp.join(&l.bundled_rel_path).exists());
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
