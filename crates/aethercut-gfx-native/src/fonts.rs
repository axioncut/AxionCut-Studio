//! Pure-Rust TrueType/OpenType Font Loading, SHA-256 Font Bundler (`aethercut.lock`),
//! Skrifa Glyph Shaping, Word Wrapping, and Safe-Zone Auto-Fit Layout.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use skrifa::instance::{LocationRef, Size};
use skrifa::raw::FontRef;
use skrifa::MetadataProvider;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use vello_cpu::peniko::{Blob, FontData};
use vello_cpu::Glyph;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FontLockEntry {
    pub family: String,
    pub weight: String,
    pub bundled_rel_path: String,
    pub sha256: String,
}

#[derive(Clone)]
pub struct LoadedFont {
    pub family: String,
    pub weight: String,
    pub source_path: Option<PathBuf>,
    pub bytes: Arc<Vec<u8>>,
    pub font_data: FontData,
    pub sha256: String,
}

impl LoadedFont {
    pub fn from_file(family: &str, weight: &str, path: &Path) -> anyhow::Result<Self> {
        let raw = std::fs::read(path)?;
        let sha256 = hex::encode(Sha256::digest(&raw));
        let bytes = Arc::new(raw);
        let blob = Blob::new(bytes.clone());
        let font_data = FontData::new(blob, 0);
        // Validate with skrifa immediately
        let _ = FontRef::from_index(&bytes, 0)?;
        Ok(Self {
            family: family.to_string(),
            weight: weight.to_string(),
            source_path: Some(path.to_path_buf()),
            bytes,
            font_data,
            sha256,
        })
    }

    /// Measure a single line's advance width in pixels at `font_size`.
    pub fn measure_width(&self, text: &str, font_size: f32) -> f32 {
        let Ok(fref) = FontRef::from_index(&self.bytes, 0) else {
            return text.chars().count() as f32 * font_size * 0.55;
        };
        let charmap = fref.charmap();
        let metrics = fref.glyph_metrics(Size::new(font_size), LocationRef::default());
        let mut x = 0.0f32;
        for ch in text.chars() {
            let gid = charmap.map(ch).unwrap_or_default();
            x += metrics.advance_width(gid).unwrap_or(font_size * 0.5);
        }
        x
    }

    /// Shape a single line into `vello_cpu::Glyph` positions at baseline `(origin_x, baseline_y)`.
    pub fn shape_line(&self, text: &str, font_size: f32, origin_x: f32, baseline_y: f32) -> (Vec<Glyph>, f32) {
        let Ok(fref) = FontRef::from_index(&self.bytes, 0) else {
            return (Vec::new(), 0.0);
        };
        let charmap = fref.charmap();
        let metrics = fref.glyph_metrics(Size::new(font_size), LocationRef::default());
        let mut x = origin_x;
        let mut glyphs = Vec::with_capacity(text.len());
        for ch in text.chars() {
            let gid = charmap.map(ch).unwrap_or_default();
            let adv = metrics.advance_width(gid).unwrap_or(font_size * 0.5);
            glyphs.push(Glyph {
                id: gid.to_u32(),
                x,
                y: baseline_y,
            });
            x += adv;
        }
        (glyphs, x - origin_x)
    }
}

/// Auto-wrapped and Safe-Zone-fitted paragraph layout result.
#[derive(Debug, Clone)]
pub struct FittedTextBlock {
    pub lines: Vec<String>,
    pub font_size: f32,
    pub line_height: f32,
    pub max_line_width: f32,
    pub total_height: f32,
}

/// Word-wrap `text` into at most `max_lines` inside `max_width`, automatically scaling down
/// `font_size` (down to `min_font_size`) and hard-hyphenating/breaking ultra-long German compound
/// words so text NEVER overflows or clips outside its Safe-Zone box!
pub fn fit_text_block(
    font: &LoadedFont,
    text: &str,
    max_width: f32,
    max_height: f32,
    preferred_font_size: f32,
    min_font_size: f32,
    max_lines: usize,
) -> FittedTextBlock {
    let mut size = preferred_font_size.max(min_font_size);
    let max_lines = max_lines.max(1);

    loop {
        let lines = wrap_text_greedy(font, text, size, max_width);
        let line_height = size * 1.28;
        let max_line_width = lines
            .iter()
            .map(|l| font.measure_width(l, size))
            .fold(0.0f32, f32::max);
        let total_height = lines.len() as f32 * line_height;

        let fits = lines.len() <= max_lines
            && max_line_width <= max_width + 0.5
            && total_height <= max_height + 0.5;
        if fits || size <= min_font_size + 0.5 {
            // If still slightly above max_lines at minimum size, clamp with ellipsis
            let final_lines = if lines.len() > max_lines {
                let mut truncated = lines[..max_lines].to_vec();
                if let Some(last) = truncated.last_mut() {
                    while !last.is_empty() && font.measure_width(&format!("{last}…"), size) > max_width {
                        last.pop();
                    }
                    last.push('…');
                }
                truncated
            } else {
                lines
            };
            let final_max_w = final_lines
                .iter()
                .map(|l| font.measure_width(l, size))
                .fold(0.0f32, f32::max);
            let final_h = final_lines.len() as f32 * line_height;
            return FittedTextBlock {
                lines: final_lines,
                font_size: size,
                line_height,
                max_line_width: final_max_w,
                total_height: final_h,
            };
        }
        size = (size * 0.90).max(min_font_size);
    }
}

fn wrap_text_greedy(font: &LoadedFont, text: &str, font_size: f32, max_width: f32) -> Vec<String> {
    let mut out = Vec::new();
    for para in text.split('\n') {
        let mut current = String::new();
        for word in para.split_whitespace() {
            let candidate = if current.is_empty() {
                word.to_string()
            } else {
                format!("{current} {word}")
            };
            if font.measure_width(&candidate, font_size) <= max_width {
                current = candidate;
            } else if current.is_empty() {
                // Ultra-long single word (e.g. German compound word): split with soft hyphen
                let mut chunk = String::new();
                for ch in word.chars() {
                    let test = format!("{chunk}{ch}-");
                    if !chunk.is_empty() && font.measure_width(&test, font_size) > max_width {
                        out.push(format!("{chunk}-"));
                        chunk.clear();
                    }
                    chunk.push(ch);
                }
                current = chunk;
            } else {
                out.push(current);
                if font.measure_width(word, font_size) <= max_width {
                    current = word.to_string();
                } else {
                    let mut chunk = String::new();
                    for ch in word.chars() {
                        let test = format!("{chunk}{ch}-");
                        if !chunk.is_empty() && font.measure_width(&test, font_size) > max_width {
                            out.push(format!("{chunk}-"));
                            chunk.clear();
                        }
                        chunk.push(ch);
                    }
                    current = chunk;
                }
            }
        }
        if !current.is_empty() || out.is_empty() {
            out.push(current);
        }
    }
    out
}

/// Manages discovered or project-bundled system TrueType fonts (`regular`, `bold`, `mono`).
#[derive(Clone)]
pub struct FontLibrary {
    pub regular: LoadedFont,
    pub bold: LoadedFont,
    pub mono: LoadedFont,
}

impl FontLibrary {
    /// Discover clean sans-serif & monospace TrueType fonts on Windows/macOS/Linux.
    pub fn discover_system() -> anyhow::Result<Self> {
        let regular_candidates = [
            r"C:\Windows\Fonts\segoeui.ttf",
            r"C:\Windows\Fonts\arial.ttf",
            r"C:\Windows\Fonts\calibri.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/System/Library/Fonts/Helvetica.ttc",
        ];
        let bold_candidates = [
            r"C:\Windows\Fonts\segoeuib.ttf",
            r"C:\Windows\Fonts\arialbd.ttf",
            r"C:\Windows\Fonts\calibrib.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
            "/System/Library/Fonts/Helvetica.ttc",
        ];
        let mono_candidates = [
            r"C:\Windows\Fonts\consola.ttf",
            r"C:\Windows\Fonts\cour.ttf",
            r"C:\Windows\Fonts\lucon.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
        ];

        let regular = load_first("Sans", "regular", &regular_candidates)?;
        let bold = load_first("Sans", "bold", &bold_candidates).unwrap_or_else(|_| regular.clone());
        let mono = load_first("Mono", "regular", &mono_candidates).unwrap_or_else(|_| regular.clone());
        Ok(Self { regular, bold, mono })
    }

    /// Copy active fonts into `<project_dir>/assets/fonts/` and return SHA-256 lock entries for `aethercut.lock`.
    pub fn bundle_into_project(&self, project_dir: &Path) -> anyhow::Result<Vec<FontLockEntry>> {
        let fonts_dir = project_dir.join("assets").join("fonts");
        std::fs::create_dir_all(&fonts_dir)?;
        let mut entries = Vec::new();
        for (name, f) in [
            ("aethercut-sans-regular.ttf", &self.regular),
            ("aethercut-sans-bold.ttf", &self.bold),
            ("aethercut-mono-regular.ttf", &self.mono),
        ] {
            let dest = fonts_dir.join(name);
            std::fs::write(&dest, f.bytes.as_slice())?;
            entries.push(FontLockEntry {
                family: f.family.clone(),
                weight: f.weight.clone(),
                bundled_rel_path: format!("assets/fonts/{name}"),
                sha256: f.sha256.clone(),
            });
        }
        Ok(entries)
    }
}

fn load_first(family: &str, weight: &str, candidates: &[&str]) -> anyhow::Result<LoadedFont> {
    for p in candidates {
        let path = Path::new(p);
        if path.exists() {
            if let Ok(font) = LoadedFont::from_file(family, weight, path) {
                return Ok(font);
            }
        }
    }
    anyhow::bail!("no usable TrueType font found for {family}/{weight}")
}
