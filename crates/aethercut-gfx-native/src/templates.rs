//! Built-in Native Explainer Motion Graphics Templates rendered via SIMD `vello_cpu 0.3`.
//!
//! Includes: Lower Thirds, Chapter Cards, Callout/Merke Boxes, Word-Level Subtitles,
//! Trim-Path Arrows, Highlight Boxes, Shortcut Badges, Click Ripples, and Progress Bars.

use crate::fonts::{FontLibrary, fit_text_block};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use vello_cpu::color::{AlphaColor, Srgb};
use vello_cpu::kurbo::{BezPath, Circle, Point, Rect, RoundedRect, Shape, Stroke};
use vello_cpu::{Pixmap, RenderContext, Resources};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NativeOverlayTemplate {
    LowerThird {
        title: String,
        subtitle: String,
        #[serde(default = "default_accent_hex")]
        accent_hex: String,
        /// Normalized animation progress `0.0..1.0` (e.g. spring-eased reveal).
        #[serde(default = "default_one")]
        progress: f32,
        #[serde(default)]
        align_right: bool,
    },
    ChapterCard {
        chapter_label: String,
        title: String,
        #[serde(default = "default_accent_hex")]
        accent_hex: String,
        #[serde(default = "default_one")]
        progress: f32,
    },
    CalloutBox {
        badge: String,
        body: String,
        /// Normalized position `(x, y)` in `[0..1]` within Title Safe-Zone.
        #[serde(default = "default_callout_pos")]
        pos_norm: [f32; 2],
        #[serde(default = "default_accent_hex")]
        accent_hex: String,
        #[serde(default = "default_one")]
        progress: f32,
    },
    WordSubtitle {
        words: Vec<String>,
        active_word_idx: usize,
        #[serde(default = "default_accent_hex")]
        highlight_hex: String,
    },
    TrimPathArrow {
        from_norm: [f32; 2],
        to_norm: [f32; 2],
        #[serde(default = "default_amber_hex")]
        color_hex: String,
        #[serde(default = "default_stroke_px")]
        stroke_px: f32,
        /// Trim path progress `0.0..1.0`.
        #[serde(default = "default_one")]
        progress: f32,
    },
    HighlightBox {
        box_norm: [f32; 4], // [x, y, w, h]
        #[serde(default = "default_amber_hex")]
        color_hex: String,
        #[serde(default = "default_stroke_px")]
        stroke_px: f32,
        #[serde(default = "default_one")]
        progress: f32,
    },
    ShortcutBadge {
        keys: Vec<String>,
        #[serde(default = "default_shortcut_pos")]
        pos_norm: [f32; 2],
    },
    ClickRipple {
        pos_norm: [f32; 2],
        #[serde(default = "default_accent_hex")]
        color_hex: String,
        progress: f32,
    },
    ProgressBar {
        /// Overall video progress `0.0..1.0`.
        fraction: f32,
        #[serde(default = "default_accent_hex")]
        accent_hex: String,
        #[serde(default)]
        chapter_markers: Vec<f32>,
    },
}

fn default_accent_hex() -> String {
    "#3B82F6".into()
}
fn default_amber_hex() -> String {
    "#F59E0B".into()
}
fn default_one() -> f32 {
    1.0
}
fn default_stroke_px() -> f32 {
    6.0
}
fn default_callout_pos() -> [f32; 2] {
    [0.06, 0.10]
}
fn default_shortcut_pos() -> [f32; 2] {
    [0.06, 0.84]
}

/// Smooth underdamped spring curve `0..1 -> ~0..1` for snappy native motion graphics.
pub fn spring_reveal(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t >= 0.999 {
        return 1.0;
    }
    let omega = 10.5;
    let zeta = 0.78;
    let decay = (-zeta * omega * t).exp();
    let wd = omega * (1.0 - zeta * zeta).sqrt();
    (1.0 - decay * ((wd * t).cos() + (zeta / (1.0 - zeta * zeta).sqrt()) * (wd * t).sin()))
        .clamp(0.0, 1.08)
}

pub fn parse_hex_color(hex: &str, alpha: f32) -> AlphaColor<Srgb> {
    let clean = hex.trim().trim_start_matches('#');
    if clean.len() == 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&clean[0..2], 16),
            u8::from_str_radix(&clean[2..4], 16),
            u8::from_str_radix(&clean[4..6], 16),
        ) {
            return AlphaColor::<Srgb>::new([
                r as f32 / 255.0,
                g as f32 / 255.0,
                b as f32 / 255.0,
                alpha.clamp(0.0, 1.0),
            ]);
        }
    }
    AlphaColor::<Srgb>::new([0.23, 0.51, 0.96, alpha.clamp(0.0, 1.0)])
}

/// Render result including tightly-packed straight RGBA8 pixels and Safe-Zone layout bounds.
#[derive(Debug, Clone)]
pub struct RenderedOverlay {
    pub width: u32,
    pub height: u32,
    pub rgba8: Vec<u8>,
    pub content_bbox_px: [f32; 4], // [x0, y0, x1, y1]
}

pub fn render_native_template(
    tpl: &NativeOverlayTemplate,
    width: u32,
    height: u32,
    fonts: &FontLibrary,
) -> RenderedOverlay {
    let w = width.min(u16::MAX as u32) as u16;
    let h = height.min(u16::MAX as u32) as u16;
    let fw = width as f64;
    let fh = height as f64;
    let scale = (fh / 1080.0).max(0.35);

    let mut ctx = RenderContext::new(w, h);
    let mut resources = Resources::new();
    let bbox: [f32; 4];

    // 16:9 Broadcast Title Safe-Zone (5% margin on all sides)
    let safe_x = fw * 0.05;
    let safe_y = fh * 0.05;
    let safe_w = fw * 0.90;
    let safe_h = fh * 0.90;

    match tpl {
        NativeOverlayTemplate::LowerThird {
            title,
            subtitle,
            accent_hex,
            progress,
            align_right,
        } => {
            let ease = spring_reveal(*progress) as f64;
            let max_card_w = (safe_w * 0.56).min(960.0 * scale);
            let pad_x = 28.0 * scale;
            let pad_y = 20.0 * scale;
            let accent_w = 10.0 * scale;

            let title_fit = fit_text_block(
                &fonts.bold,
                title,
                (max_card_w - pad_x * 2.0 - accent_w) as f32,
                (110.0 * scale) as f32,
                (40.0 * scale) as f32,
                (20.0 * scale) as f32,
                2,
            );
            let sub_fit = fit_text_block(
                &fonts.regular,
                subtitle,
                (max_card_w - pad_x * 2.0 - accent_w) as f32,
                (70.0 * scale) as f32,
                (26.0 * scale) as f32,
                (16.0 * scale) as f32,
                2,
            );

            let content_w = (title_fit.max_line_width.max(sub_fit.max_line_width) as f64)
                .clamp(280.0 * scale, max_card_w - pad_x * 2.0 - accent_w);
            let card_w = (content_w + pad_x * 2.0 + accent_w).min(safe_w);
            let card_h = (title_fit.total_height as f64 + sub_fit.total_height as f64 + pad_y * 2.0 + 8.0 * scale)
                .min(safe_h * 0.35);

            let slide_offset = (1.0 - ease.min(1.0)) * 90.0 * scale;
            let base_x = if *align_right {
                safe_x + safe_w - card_w + slide_offset
            } else {
                safe_x - slide_offset
            };
            let base_y = safe_y + safe_h - card_h - 18.0 * scale;

            let bg = RoundedRect::new(base_x, base_y, base_x + card_w, base_y + card_h, 12.0 * scale);
            ctx.set_paint(AlphaColor::<Srgb>::new([0.06, 0.09, 0.16, 0.90 * progress.clamp(0.0, 1.0)]));
            ctx.fill_path(&bg.to_path(0.1));

            let bar = RoundedRect::new(base_x, base_y, base_x + accent_w, base_y + card_h, 4.0 * scale);
            ctx.set_paint(parse_hex_color(accent_hex, progress.clamp(0.0, 1.0)));
            ctx.fill_path(&bar.to_path(0.1));

            let text_x = (base_x + accent_w + pad_x) as f32;
            let mut cur_y = (base_y + pad_y) as f32 + title_fit.font_size * 0.9;
            ctx.set_paint(AlphaColor::<Srgb>::new([0.97, 0.98, 1.0, progress.clamp(0.0, 1.0)]));
            for line in &title_fit.lines {
                let (glyphs, _) = fonts.bold.shape_line(line, title_fit.font_size, text_x, cur_y);
                let _ = ctx
                    .glyph_run(&mut resources, &fonts.bold.font_data)
                    .font_size(title_fit.font_size)
                    .fill_glyphs(glyphs.into_iter());
                cur_y += title_fit.line_height;
            }
            cur_y += 4.0 * scale as f32;
            ctx.set_paint(AlphaColor::<Srgb>::new([0.74, 0.82, 0.94, progress.clamp(0.0, 1.0)]));
            for line in &sub_fit.lines {
                let (glyphs, _) = fonts.regular.shape_line(line, sub_fit.font_size, text_x, cur_y);
                let _ = ctx
                    .glyph_run(&mut resources, &fonts.regular.font_data)
                    .font_size(sub_fit.font_size)
                    .fill_glyphs(glyphs.into_iter());
                cur_y += sub_fit.line_height;
            }

            bbox = [
                base_x as f32,
                base_y as f32,
                (base_x + card_w) as f32,
                (base_y + card_h) as f32,
            ];
        }

        NativeOverlayTemplate::ChapterCard {
            chapter_label,
            title,
            accent_hex,
            progress,
        } => {
            let alpha = progress.clamp(0.0, 1.0);
            let card_w = safe_w * 0.84;
            let card_h = safe_h * 0.44;
            let x0 = (fw - card_w) * 0.5;
            let y0 = (fh - card_h) * 0.5;

            let card = RoundedRect::new(x0, y0, x0 + card_w, y0 + card_h, 20.0 * scale);
            ctx.set_paint(AlphaColor::<Srgb>::new([0.05, 0.08, 0.15, 0.94 * alpha]));
            ctx.fill_path(&card.to_path(0.1));

            // Chapter pill
            let pill_font = (24.0 * scale) as f32;
            let pill_tw = fonts.bold.measure_width(chapter_label, pill_font) as f64;
            let pill_w = (pill_tw + 36.0 * scale).min(card_w - 80.0 * scale);
            let pill_h = 44.0 * scale;
            let pill_x = x0 + 48.0 * scale;
            let pill_y = y0 + 42.0 * scale;
            ctx.set_paint(parse_hex_color(accent_hex, alpha));
            ctx.fill_path(&RoundedRect::new(pill_x, pill_y, pill_x + pill_w, pill_y + pill_h, 22.0 * scale).to_path(0.1));

            ctx.set_paint(AlphaColor::<Srgb>::new([1.0, 1.0, 1.0, alpha]));
            let (pg, _) = fonts.bold.shape_line(
                chapter_label,
                pill_font,
                (pill_x + 18.0 * scale) as f32,
                (pill_y + 30.0 * scale) as f32,
            );
            let _ = ctx
                .glyph_run(&mut resources, &fonts.bold.font_data)
                .font_size(pill_font)
                .fill_glyphs(pg.into_iter());

            // Auto-fitted chapter title (handles arbitrarily long German titles cleanly!)
            let title_max_w = (card_w - 96.0 * scale) as f32;
            let title_max_h = (card_h - 140.0 * scale) as f32;
            let fit = fit_text_block(
                &fonts.bold,
                title,
                title_max_w,
                title_max_h,
                (64.0 * scale) as f32,
                (26.0 * scale) as f32,
                3,
            );
            let mut ty = (pill_y + pill_h + 36.0 * scale) as f32 + fit.font_size * 0.85;
            for line in &fit.lines {
                let (glyphs, _) = fonts.bold.shape_line(line, fit.font_size, (x0 + 48.0 * scale) as f32, ty);
                let _ = ctx
                    .glyph_run(&mut resources, &fonts.bold.font_data)
                    .font_size(fit.font_size)
                    .fill_glyphs(glyphs.into_iter());
                ty += fit.line_height;
            }

            bbox = [x0 as f32, y0 as f32, (x0 + card_w) as f32, (y0 + card_h) as f32];
        }

        NativeOverlayTemplate::CalloutBox {
            badge,
            body,
            pos_norm,
            accent_hex,
            progress,
        } => {
            let alpha = progress.clamp(0.0, 1.0);
            let max_w = (safe_w * 0.44).min(720.0 * scale);
            let x0 = (pos_norm[0] as f64 * fw).clamp(safe_x, safe_x + safe_w - max_w);
            let y0 = (pos_norm[1] as f64 * fh).clamp(safe_y, safe_y + safe_h - 140.0 * scale);

            let body_fit = fit_text_block(
                &fonts.regular,
                body,
                (max_w - 56.0 * scale) as f32,
                (safe_h * 0.45) as f32,
                (28.0 * scale) as f32,
                (16.0 * scale) as f32,
                5,
            );
            let box_h = (74.0 * scale + body_fit.total_height as f64).min(safe_h * 0.55);

            ctx.set_paint(AlphaColor::<Srgb>::new([0.07, 0.10, 0.18, 0.92 * alpha]));
            ctx.fill_path(&RoundedRect::new(x0, y0, x0 + max_w, y0 + box_h, 12.0 * scale).to_path(0.1));

            ctx.set_paint(parse_hex_color(accent_hex, alpha));
            ctx.fill_path(&RoundedRect::new(x0, y0, x0 + 8.0 * scale, y0 + box_h, 4.0 * scale).to_path(0.1));

            let badge_sz = (22.0 * scale) as f32;
            let (bg_glyphs, _) = fonts.bold.shape_line(
                badge,
                badge_sz,
                (x0 + 26.0 * scale) as f32,
                (y0 + 34.0 * scale) as f32,
            );
            let _ = ctx
                .glyph_run(&mut resources, &fonts.bold.font_data)
                .font_size(badge_sz)
                .fill_glyphs(bg_glyphs.into_iter());

            ctx.set_paint(AlphaColor::<Srgb>::new([0.95, 0.97, 1.0, alpha]));
            let mut cy = (y0 + 52.0 * scale) as f32 + body_fit.font_size * 0.85;
            for line in &body_fit.lines {
                let (glyphs, _) = fonts.regular.shape_line(line, body_fit.font_size, (x0 + 26.0 * scale) as f32, cy);
                let _ = ctx
                    .glyph_run(&mut resources, &fonts.regular.font_data)
                    .font_size(body_fit.font_size)
                    .fill_glyphs(glyphs.into_iter());
                cy += body_fit.line_height;
            }
            bbox = [x0 as f32, y0 as f32, (x0 + max_w) as f32, (y0 + box_h) as f32];
        }

        NativeOverlayTemplate::WordSubtitle {
            words,
            active_word_idx,
            highlight_hex,
        } => {
            let font_sz = (36.0 * scale) as f32;
            let space_w = fonts.bold.measure_width(" ", font_sz);
            let widths: Vec<f32> = words.iter().map(|w| fonts.bold.measure_width(w, font_sz)).collect();
            let total_w: f32 = widths.iter().sum::<f32>() + space_w * (words.len().saturating_sub(1) as f32);
            let pad_x = (24.0 * scale) as f32;
            let box_w = (total_w + pad_x * 2.0).min(safe_w as f32);
            let box_h = (64.0 * scale) as f32;
            let x0 = ((fw as f32 - box_w) * 0.5).max(safe_x as f32);
            let y0 = (safe_y + safe_h) as f32 - box_h - (16.0 * scale) as f32;

            ctx.set_paint(AlphaColor::<Srgb>::new([0.04, 0.06, 0.11, 0.86]));
            ctx.fill_path(&RoundedRect::new(x0 as f64, y0 as f64, (x0 + box_w) as f64, (y0 + box_h) as f64, 12.0 * scale).to_path(0.1));

            let mut cur_x = x0 + pad_x;
            let baseline_y = y0 + box_h * 0.68;
            for (i, word) in words.iter().enumerate() {
                let ww = widths[i];
                if cur_x + ww > x0 + box_w - pad_x * 0.5 {
                    break;
                }
                if i == *active_word_idx {
                    ctx.set_paint(parse_hex_color(highlight_hex, 0.92));
                    ctx.fill_path(
                        &RoundedRect::new(
                            (cur_x - 6.0 * scale as f32) as f64,
                            (y0 + 10.0 * scale as f32) as f64,
                            (cur_x + ww + 6.0 * scale as f32) as f64,
                            (y0 + box_h - 10.0 * scale as f32) as f64,
                            8.0 * scale,
                        )
                        .to_path(0.1),
                    );
                }
                ctx.set_paint(AlphaColor::<Srgb>::new([1.0, 1.0, 1.0, 1.0]));
                let (glyphs, _) = fonts.bold.shape_line(word, font_sz, cur_x, baseline_y);
                let _ = ctx
                    .glyph_run(&mut resources, &fonts.bold.font_data)
                    .font_size(font_sz)
                    .fill_glyphs(glyphs.into_iter());
                cur_x += ww + space_w;
            }
            bbox = [x0, y0, x0 + box_w, y0 + box_h];
        }

        NativeOverlayTemplate::TrimPathArrow {
            from_norm,
            to_norm,
            color_hex,
            stroke_px,
            progress,
        } => {
            let p = progress.clamp(0.0, 1.0) as f64;
            let p0 = Point::new(from_norm[0] as f64 * fw, from_norm[1] as f64 * fh);
            let p1 = Point::new(to_norm[0] as f64 * fw, to_norm[1] as f64 * fh);
            let cur = Point::new(p0.x + (p1.x - p0.x) * p, p0.y + (p1.y - p0.y) * p);

            let mut path = BezPath::new();
            path.move_to(p0);
            path.line_to(cur);

            ctx.set_paint(parse_hex_color(color_hex, 1.0));
            ctx.set_stroke(Stroke::new(*stroke_px as f64 * scale));
            ctx.stroke_path(&path);

            if p > 0.15 {
                let ang = (p1.y - p0.y).atan2(p1.x - p0.x);
                let head = 22.0 * scale;
                let left = Point::new(cur.x - head * (ang - 0.5).cos(), cur.y - head * (ang - 0.5).sin());
                let right = Point::new(cur.x - head * (ang + 0.5).cos(), cur.y - head * (ang + 0.5).sin());
                let mut head_path = BezPath::new();
                head_path.move_to(cur);
                head_path.line_to(left);
                head_path.line_to(right);
                head_path.close_path();
                ctx.fill_path(&head_path);
            }
            bbox = [
                p0.x.min(p1.x) as f32,
                p0.y.min(p1.y) as f32,
                p0.x.max(p1.x) as f32,
                p0.y.max(p1.y) as f32,
            ];
        }

        NativeOverlayTemplate::HighlightBox {
            box_norm,
            color_hex,
            stroke_px,
            progress,
        } => {
            let alpha = progress.clamp(0.0, 1.0);
            let x0 = box_norm[0] as f64 * fw;
            let y0 = box_norm[1] as f64 * fh;
            let bw = box_norm[2] as f64 * fw;
            let bh = box_norm[3] as f64 * fh;
            let rr = RoundedRect::new(x0, y0, x0 + bw, y0 + bh, 10.0 * scale);
            ctx.set_paint(parse_hex_color(color_hex, 0.14 * alpha));
            ctx.fill_path(&rr.to_path(0.1));
            ctx.set_paint(parse_hex_color(color_hex, alpha));
            ctx.set_stroke(Stroke::new(*stroke_px as f64 * scale));
            ctx.stroke_path(&rr.to_path(0.1));
            bbox = [x0 as f32, y0 as f32, (x0 + bw) as f32, (y0 + bh) as f32];
        }

        NativeOverlayTemplate::ShortcutBadge { keys, pos_norm } => {
            let font_sz = (26.0 * scale) as f32;
            let mut cur_x = (pos_norm[0] as f64 * fw).clamp(safe_x, safe_x + safe_w - 160.0 * scale);
            let y0 = (pos_norm[1] as f64 * fh).clamp(safe_y, safe_y + safe_h - 60.0 * scale);
            let start_x = cur_x;
            let kh = 48.0 * scale;

            for (i, key) in keys.iter().enumerate() {
                let tw = fonts.mono.measure_width(key, font_sz) as f64;
                let kw = tw + 26.0 * scale;
                let rr = RoundedRect::new(cur_x, y0, cur_x + kw, y0 + kh, 8.0 * scale);
                ctx.set_paint(AlphaColor::<Srgb>::new([0.12, 0.16, 0.25, 0.94]));
                ctx.fill_path(&rr.to_path(0.1));
                ctx.set_paint(AlphaColor::<Srgb>::new([0.58, 0.65, 0.78, 0.85]));
                ctx.set_stroke(Stroke::new(2.0 * scale));
                ctx.stroke_path(&rr.to_path(0.1));

                ctx.set_paint(AlphaColor::<Srgb>::new([0.98, 0.99, 1.0, 1.0]));
                let (glyphs, _) = fonts.mono.shape_line(
                    key,
                    font_sz,
                    (cur_x + 13.0 * scale) as f32,
                    (y0 + 33.0 * scale) as f32,
                );
                let _ = ctx
                    .glyph_run(&mut resources, &fonts.mono.font_data)
                    .font_size(font_sz)
                    .fill_glyphs(glyphs.into_iter());
                cur_x += kw + 10.0 * scale;
                if i + 1 < keys.len() {
                    let (pg, _) = fonts.bold.shape_line("+", font_sz, cur_x as f32, (y0 + 33.0 * scale) as f32);
                    let _ = ctx
                        .glyph_run(&mut resources, &fonts.bold.font_data)
                        .font_size(font_sz)
                        .fill_glyphs(pg.into_iter());
                    cur_x += 22.0 * scale;
                }
            }
            bbox = [start_x as f32, y0 as f32, cur_x as f32, (y0 + kh) as f32];
        }

        NativeOverlayTemplate::ClickRipple {
            pos_norm,
            color_hex,
            progress,
        } => {
            let p = progress.clamp(0.0, 1.0);
            let cx = pos_norm[0] as f64 * fw;
            let cy = pos_norm[1] as f64 * fh;
            let r = (12.0 + p as f64 * 54.0) * scale;
            let alpha = (1.0 - p).max(0.0);
            ctx.set_paint(parse_hex_color(color_hex, alpha));
            ctx.set_stroke(Stroke::new(4.0 * scale));
            ctx.stroke_path(&Circle::new((cx, cy), r).to_path(0.1));
            bbox = [(cx - r) as f32, (cy - r) as f32, (cx + r) as f32, (cy + r) as f32];
        }

        NativeOverlayTemplate::ProgressBar {
            fraction,
            accent_hex,
            chapter_markers,
        } => {
            let bar_h = 10.0 * scale;
            let y0 = fh - bar_h;
            ctx.set_paint(AlphaColor::<Srgb>::new([0.08, 0.11, 0.18, 0.85]));
            ctx.fill_rect(&Rect::new(0.0, y0, fw, fh));

            let fill_w = fw * fraction.clamp(0.0, 1.0) as f64;
            ctx.set_paint(parse_hex_color(accent_hex, 1.0));
            ctx.fill_rect(&Rect::new(0.0, y0, fill_w, fh));

            ctx.set_paint(AlphaColor::<Srgb>::new([1.0, 1.0, 1.0, 0.9]));
            for &m in chapter_markers {
                let mx = fw * m.clamp(0.0, 1.0) as f64;
                ctx.fill_rect(&Rect::new(mx - 1.5 * scale, y0, mx + 1.5 * scale, fh));
            }
            bbox = [0.0, y0 as f32, fw as f32, fh as f32];
        }
    }

    let mut target = Pixmap::new(w, h);
    ctx.flush();
    ctx.render(&mut target, &mut resources);

    // Unpremultiply PremulRgba8 -> straight RGBA8 (consistent with AetherCut pipeline)
    let mut rgba8 = Vec::with_capacity((width * height * 4) as usize);
    for px in target.data() {
        if px.a == 0 {
            rgba8.extend_from_slice(&[0, 0, 0, 0]);
        } else if px.a == 255 {
            rgba8.extend_from_slice(&[px.r, px.g, px.b, 255]);
        } else {
            let inv = 255.0 / (px.a as f32);
            rgba8.push(((px.r as f32 * inv).round()).clamp(0.0, 255.0) as u8);
            rgba8.push(((px.g as f32 * inv).round()).clamp(0.0, 255.0) as u8);
            rgba8.push(((px.b as f32 * inv).round()).clamp(0.0, 255.0) as u8);
            rgba8.push(px.a);
        }
    }

    RenderedOverlay {
        width,
        height,
        rgba8,
        content_bbox_px: bbox,
    }
}
