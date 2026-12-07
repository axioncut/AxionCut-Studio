//! Pure-Rust PDF Slide Ingest (`hayro` 0.9, zero external C DLLs!) & Markdown Deck Parser.
//!
//! Renders every PDF slide page as a high-resolution PNG asset tagged `ColorBranch::Graphics`
//! so pure white (`#FFFFFF`) and corporate colors bypass any cinema ODT.

use aethercut_ir::{AssetKind, AssetRecord, ColorBranch, TICKS_PER_SEC};
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Arc;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum SlideError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("PDF parse error: {0}")]
    PdfParse(String),
    #[error("PNG encode error: {0}")]
    Png(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportedSlideDeck {
    pub source_path: String,
    pub page_count: usize,
    pub assets: Vec<AssetRecord>,
}

/// Render all pages of a PDF slide deck into target-width PNG assets (preserving aspect ratio).
pub fn import_pdf_slides(
    pdf_path: impl AsRef<Path>,
    out_dir: impl AsRef<Path>,
    deck_prefix: &str,
    target_width: u32,
) -> Result<ImportedSlideDeck, SlideError> {
    let pdf_path = pdf_path.as_ref();
    let out_dir = out_dir.as_ref();
    std::fs::create_dir_all(out_dir)?;

    let bytes = std::fs::read(pdf_path)?;
    let pdf = Pdf::new(Arc::new(bytes)).map_err(|e| SlideError::PdfParse(format!("{e:?}")))?;
    let pages = pdf.pages();
    let mut assets = Vec::with_capacity(pages.len());

    let cache = RenderCache::new();
    let interp_settings = InterpreterSettings::default();
    let render_settings = RenderSettings::default();

    for (idx, page) in pages.iter().enumerate() {
        let (pw, _ph) = page.render_dimensions();
        let scale = if pw > 0.0 {
            (target_width as f32) / pw
        } else {
            1.0
        };

        let pixmap_settings = PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: hayro::vello_cpu::color::palette::css::WHITE,
        };

        let pixmap = render(page, &cache, &interp_settings, &render_settings, &pixmap_settings);
        let out_w = pixmap.width() as u32;
        let out_h = pixmap.height() as u32;
        let mut rgba = Vec::with_capacity((out_w * out_h * 4) as usize);
        for px in pixmap.data() {
            if px.a == 255 || px.a == 0 {
                rgba.extend_from_slice(&[px.r, px.g, px.b, px.a]);
            } else {
                let a = px.a as u16;
                rgba.push(((px.r as u16 * 255) / a).min(255) as u8);
                rgba.push(((px.g as u16 * 255) / a).min(255) as u8);
                rgba.push(((px.b as u16 * 255) / a).min(255) as u8);
                rgba.push(px.a);
            }
        }

        let out_file = out_dir.join(format!("{deck_prefix}_p{:02}.png", idx + 1));
        write_png(&out_file, out_w, out_h, &rgba)?;
        let sha256 = aethercut_io::sha256_file(&out_file).unwrap_or_default();

        assets.push(AssetRecord {
            id: format!("{deck_prefix}_p{:02}", idx + 1),
            path: out_file.to_string_lossy().into_owned(),
            sha256,
            kind: AssetKind::SlidePdf,
            color_branch: ColorBranch::Graphics,
            duration_ticks: 10 * TICKS_PER_SEC, // default 10s display duration
            width: Some(out_w),
            height: Some(out_h),
            fps: None,
            is_vfr: false,
            audio_sample_rate: None,
            audio_channels: None,
        });
    }

    Ok(ImportedSlideDeck {
        source_path: pdf_path.to_string_lossy().into_owned(),
        page_count: assets.len(),
        assets,
    })
}

fn write_png(path: &Path, w: u32, h: u32, rgba: &[u8]) -> Result<(), SlideError> {
    let file = std::fs::File::create(path)?;
    let mut enc = png::Encoder::new(file, w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc
        .write_header()
        .map_err(|e| SlideError::Png(e.to_string()))?;
    writer
        .write_image_data(rgba)
        .map_err(|e| SlideError::Png(e.to_string()))?;
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarkdownSlide {
    pub index: usize,
    pub title: String,
    pub bullets: Vec<String>,
    pub raw_markdown: String,
}

/// Parse Reveal.js / Marp style `---`-separated Markdown slide decks.
pub fn parse_markdown_slides(markdown: &str) -> Vec<MarkdownSlide> {
    markdown
        .split("\n---")
        .enumerate()
        .map(|(idx, raw)| {
            let trimmed = raw.trim().trim_start_matches("---").trim();
            let mut title = String::new();
            let mut bullets = Vec::new();
            for line in trimmed.lines() {
                let l = line.trim();
                if title.is_empty() && l.starts_with('#') {
                    title = l.trim_start_matches('#').trim().to_string();
                } else if l.starts_with("- ") || l.starts_with("* ") {
                    bullets.push(l[2..].trim().to_string());
                }
            }
            MarkdownSlide {
                index: idx,
                title,
                bullets,
                raw_markdown: trimmed.to_string(),
            }
        })
        .filter(|s| !s.raw_markdown.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn pdf_slide_ingest_renders_demo_slides_with_pure_white() {
        let pdf = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("tests")
            .join("fixtures")
            .join("demo_slides.pdf");
        if !pdf.exists() {
            return;
        }
        let out_dir = std::env::temp_dir().join("aethercut_m6_slides_test");
        let _ = std::fs::remove_dir_all(&out_dir);
        let deck = import_pdf_slides(&pdf, &out_dir, "demo", 960).unwrap();
        assert_eq!(deck.page_count, 2);
        assert_eq!(deck.assets[0].color_branch, ColorBranch::Graphics);
        assert_eq!(deck.assets[0].width, Some(960));
        assert_eq!(deck.assets[0].height, Some(540));

        // Verify bottom-right pixel of Slide 1 is pure white (#FFFFFF)
        let dec = png::Decoder::new(std::fs::File::open(&deck.assets[0].path).unwrap());
        let mut reader = dec.read_info().unwrap();
        let mut buf = vec![0u8; reader.output_buffer_size()];
        let info = reader.next_frame(&mut buf).unwrap();
        let last_px = &buf[(info.buffer_size() - 4)..info.buffer_size()];
        assert_eq!(last_px, &[255, 255, 255, 255]);
        let _ = std::fs::remove_dir_all(&out_dir);
    }
}
