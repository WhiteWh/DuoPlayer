//! Text comments drawn into exported frames with the app's own fonts and text layout (epaint),
//! so they look as on screen.

use std::collections::HashMap;

use eframe::egui::epaint::text::{Fonts, LayoutJob, TextOptions};
use eframe::egui::{Color32, FontFamily, FontId};

use crate::layers::{Mark, TEXT_BG_ALPHA, TEXT_PAD, TEXT_RADIUS};

/// A text box as premultiplied RGBA (colour 0..255, alpha 0..1), ready to blend.
struct Sprite {
    w: usize,
    h: usize,
    px: Vec<[f32; 4]>,
}

pub struct TextRenderer {
    fonts: Fonts,
    /// Boxes by text, font size and colour: an export draws the same ones on many frames.
    cache: HashMap<(String, u32, [u8; 4], u32), Sprite>,
}

impl TextRenderer {
    pub fn new() -> Self {
        let options = TextOptions { max_texture_side: 8192, ..Default::default() };
        Self { fonts: Fonts::new(options, crate::theme::font_definitions()), cache: HashMap::new() }
    }

    /// Draws a text mark of a video shown at `rect` (x, y, width, height in canvas pixels).
    pub fn draw(&mut self, mark: &Mark, canvas: &mut [u8], cw: usize, ch: usize, rect: [f32; 4]) {
        let [rx, ry, rw, rh] = rect;
        let Some(at) = mark.points.first() else { return };
        if mark.text.trim().is_empty() {
            return;
        }
        let font = mark.font_px(rh);
        let wrap = mark.wrap_px(rw, rh);
        let key = (mark.text.clone(), font.to_bits(), mark.color, wrap.to_bits());
        if !self.cache.contains_key(&key) {
            let sprite = self.render(&mark.text, font, mark.color, wrap);
            self.cache.insert(key.clone(), sprite);
        }
        let sprite = &self.cache[&key];
        // Near the right edge the box moves left to stay in the picture, as on screen.
        let x0 = (rx + (at[0] * rw).min(rw - sprite.w as f32).max(0.0)).round() as i64;
        let y0 = (ry + at[1] * rh).round() as i64;
        // Inside the video and the canvas.
        let (cx0, cy0) = (rx.max(0.0).floor() as i64, ry.max(0.0).floor() as i64);
        let cx1 = ((rx + rw).ceil() as i64).min(cw as i64);
        let cy1 = ((ry + rh).ceil() as i64).min(ch as i64);
        for y in 0..sprite.h {
            let cy = y0 + y as i64;
            if cy < cy0 || cy >= cy1 {
                continue;
            }
            for x in 0..sprite.w {
                let cx = x0 + x as i64;
                if cx < cx0 || cx >= cx1 {
                    continue;
                }
                let [r, g, b, a] = sprite.px[y * sprite.w + x];
                if a <= 0.0 {
                    continue;
                }
                let i = (cy as usize * cw + cx as usize) * 4;
                for (c, v) in [r, g, b].into_iter().enumerate() {
                    canvas[i + c] = (canvas[i + c] as f32 * (1.0 - a) + v).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }

    fn render(&mut self, text: &str, font: f32, color: [u8; 4], wrap: f32) -> Sprite {
        let mut view = self.fonts.with_pixels_per_point(1.0);
        let job = LayoutJob::simple(text.to_owned(), FontId::new(font, FontFamily::Proportional), Color32::WHITE, wrap);
        let galley = view.layout_job(job);
        let atlas = view.image();
        let pad = [font * TEXT_PAD[0], font * TEXT_PAD[1]];
        let w = (galley.size().x + 2.0 * pad[0]).ceil().max(1.0) as usize;
        let h = (galley.size().y + 2.0 * pad[1]).ceil().max(1.0) as usize;
        let mut px = vec![[0.0f32; 4]; w * h];

        // The box, with anti-aliased round corners.
        let radius = font * TEXT_RADIUS;
        let bg = TEXT_BG_ALPHA as f32 / 255.0;
        for y in 0..h {
            for x in 0..w {
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                let dx = (radius - fx).max(fx - (w as f32 - radius)).max(0.0);
                let dy = (radius - fy).max(fy - (h as f32 - radius)).max(0.0);
                let cov = (radius - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
                px[y * w + x] = [0.0, 0.0, 0.0, bg * cov];
            }
        }

        // The glyphs: quads of the atlas, sampled bilinearly.
        let [aw, ah] = atlas.resolution();
        let pixels = atlas.pixels();
        let coverage = |u: f32, v: f32| -> f32 {
            let (u, v) = (u - 0.5, v - 0.5);
            let (x0, y0) = (u.floor(), v.floor());
            let (fx, fy) = (u - x0, v - y0);
            let at = |x: f32, y: f32| -> f32 {
                if x < 0.0 || y < 0.0 || x >= aw as f32 || y >= ah as f32 {
                    return 0.0;
                }
                pixels[y as usize * aw + x as usize].a() as f32 / 255.0
            };
            let top = at(x0, y0) * (1.0 - fx) + at(x0 + 1.0, y0) * fx;
            let bottom = at(x0, y0 + 1.0) * (1.0 - fx) + at(x0 + 1.0, y0 + 1.0) * fx;
            top * (1.0 - fy) + bottom * fy
        };
        let [cr, cg, cb, ca] = color.map(f32::from);
        let ca = ca / 255.0;
        for row in &galley.rows {
            let off = [pad[0] + row.pos.x, pad[1] + row.pos.y];
            for quad in row.row.visuals.mesh.vertices.chunks_exact(4) {
                let (mut p0, mut p1) = ([f32::MAX; 2], [f32::MIN; 2]);
                let (mut u0, mut u1) = ([f32::MAX; 2], [f32::MIN; 2]);
                for v in quad {
                    p0 = [p0[0].min(v.pos.x), p0[1].min(v.pos.y)];
                    p1 = [p1[0].max(v.pos.x), p1[1].max(v.pos.y)];
                    u0 = [u0[0].min(v.uv.x), u0[1].min(v.uv.y)];
                    u1 = [u1[0].max(v.uv.x), u1[1].max(v.uv.y)];
                }
                let (pw, ph) = (p1[0] - p0[0], p1[1] - p0[1]);
                if pw <= 0.0 || ph <= 0.0 {
                    continue;
                }
                let (sx, sy) = ((u1[0] - u0[0]) / pw, (u1[1] - u0[1]) / ph);
                let (gx0, gy0) = (off[0] + p0[0], off[1] + p0[1]);
                let xs = (gx0.floor().max(0.0) as usize)..((gx0 + pw).ceil() as usize).min(w);
                let ys = (gy0.floor().max(0.0) as usize)..((gy0 + ph).ceil() as usize).min(h);
                for y in ys {
                    let v = u0[1] + (y as f32 + 0.5 - gy0) * sy;
                    for x in xs.clone() {
                        let u = u0[0] + (x as f32 + 0.5 - gx0) * sx;
                        let a = coverage(u, v) * ca;
                        if a <= 0.0 {
                            continue;
                        }
                        let d = &mut px[y * w + x];
                        *d = [cr * a + d[0] * (1.0 - a), cg * a + d[1] * (1.0 - a), cb * a + d[2] * (1.0 - a), a + d[3] * (1.0 - a)];
                    }
                }
            }
        }
        Sprite { w, h, px }
    }
}
