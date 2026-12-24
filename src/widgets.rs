//! Custom-painted controls.

use eframe::egui::{
    self, Align2, Color32, CursorIcon, Id, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui, Vec2,
    pos2, vec2,
};

use crate::theme::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Play,
    Pause,
    ToStart,
    StepBack,
    StepFwd,
    Loop,
    Open,
    Close,
    Swap,
    SideBySide,
    Overlay,
    Minimize,
    Maximize,
    Restore,
    Gear,
    Chevron,
    Pen,
    Line,
    Arrow,
    Rect,
    Ellipse,
    /// Three axes from one point.
    Basis,
    Eraser,
    Undo,
    Redo,
    Export,
    Eye,
    EyeOff,
    Trash,
    Plus,
    Link,
    Embed,
    Draw,
    Help,
    MarkIn,
    MarkOut,
    Single,
    Text,
    Library,
    /// Overlay with a dividing line.
    Wipe,
    /// Overlay showing the difference.
    Difference,
    /// Ghosts of the neighbouring frames.
    Onion,
    /// Mirror left to right.
    Flip,
    /// Shades of grey.
    Gray,
    /// A speaker with waves: sound on.
    Sound,
    /// A speaker, crossed out: sound off.
    Muted,
    /// Three dots: more settings.
    More,
    /// Two tracks cut into matching pieces: play A and B as pairs.
    Pair,
}

fn tri(p: &Painter, pts: [Pos2; 3], color: Color32) {
    p.add(Shape::convex_polygon(pts.to_vec(), color, Stroke::NONE));
}

/// Paints `icon` centred at `c`; `s` is half the icon size.
pub fn paint_icon(p: &Painter, c: Pos2, s: f32, icon: Icon, color: Color32) {
    let at = |x: f32, y: f32| pos2(c.x + x * s, c.y + y * s);
    let thin = Stroke::new((s * 0.16).max(1.3), color);
    match icon {
        Icon::Play => tri(p, [at(-0.55, -0.8), at(0.85, 0.0), at(-0.55, 0.8)], color),
        Icon::Pause => {
            p.rect_filled(Rect::from_min_max(at(-0.65, -0.75), at(-0.15, 0.75)), s * 0.1, color);
            p.rect_filled(Rect::from_min_max(at(0.15, -0.75), at(0.65, 0.75)), s * 0.1, color);
        }
        Icon::ToStart => {
            p.rect_filled(Rect::from_min_max(at(-0.85, -0.65), at(-0.6, 0.65)), 1.0, color);
            tri(p, [at(-0.5, 0.0), at(0.2, -0.65), at(0.2, 0.65)], color);
            tri(p, [at(0.15, 0.0), at(0.85, -0.65), at(0.85, 0.65)], color);
        }
        Icon::StepBack => {
            tri(p, [at(-0.7, 0.0), at(0.35, -0.7), at(0.35, 0.7)], color);
            p.rect_filled(Rect::from_min_max(at(0.5, -0.7), at(0.75, 0.7)), 1.0, color);
        }
        Icon::StepFwd => {
            p.rect_filled(Rect::from_min_max(at(-0.75, -0.7), at(-0.5, 0.7)), 1.0, color);
            tri(p, [at(-0.35, -0.7), at(0.7, 0.0), at(-0.35, 0.7)], color);
        }
        Icon::MarkIn | Icon::MarkOut => {
            // "[←" and "→]": the start or the end moves to the current frame.
            let d = if icon == Icon::MarkIn { 1.0 } else { -1.0 };
            let x = -0.62 * d;
            p.add(Shape::line(vec![at(x + 0.32 * d, -0.75), at(x, -0.75), at(x, 0.75), at(x + 0.32 * d, 0.75)], thin));
            p.line_segment([at(-0.02 * d, 0.0), at(0.85 * d, 0.0)], thin);
            tri(p, [at(-0.32 * d, 0.0), at(0.06 * d, -0.36), at(0.06 * d, 0.36)], color);
        }
        Icon::Loop => {
            // Two rounded half-loops with arrow heads, like a "repeat" sign.
            let arc = |cx: f32, cy: f32, a0: f32, a1: f32| -> Vec<Pos2> {
                (0..=8)
                    .map(|i| {
                        let a = a0 + (a1 - a0) * i as f32 / 8.0;
                        at(cx + 0.3 * a.cos(), cy + 0.3 * a.sin())
                    })
                    .collect()
            };
            use std::f32::consts::PI;
            let mut top = vec![at(-0.75, 0.25)];
            top.extend(arc(-0.45, -0.2, PI, 1.5 * PI));
            top.push(at(0.45, -0.5));
            p.add(Shape::line(top, thin));
            tri(p, [at(0.4, -0.82), at(0.85, -0.5), at(0.4, -0.18)], color);
            let mut bottom = vec![at(0.75, -0.25)];
            bottom.extend(arc(0.45, 0.2, 0.0, 0.5 * PI));
            bottom.push(at(-0.45, 0.5));
            p.add(Shape::line(bottom, thin));
            tri(p, [at(-0.4, 0.18), at(-0.85, 0.5), at(-0.4, 0.82)], color);
        }
        Icon::Open => {
            let pts = vec![
                at(-0.85, -0.6),
                at(-0.3, -0.6),
                at(-0.12, -0.38),
                at(0.85, -0.38),
                at(0.85, 0.65),
                at(-0.85, 0.65),
            ];
            p.add(Shape::closed_line(pts, thin));
            p.line_segment([at(-0.85, -0.12), at(0.85, -0.12)], thin);
        }
        Icon::Close => {
            p.line_segment([at(-0.6, -0.6), at(0.6, 0.6)], thin);
            p.line_segment([at(0.6, -0.6), at(-0.6, 0.6)], thin);
        }
        Icon::Swap => {
            p.line_segment([at(-0.8, -0.35), at(0.55, -0.35)], thin);
            tri(p, [at(0.45, -0.7), at(0.9, -0.35), at(0.45, 0.0)], color);
            p.line_segment([at(0.8, 0.35), at(-0.55, 0.35)], thin);
            tri(p, [at(-0.45, 0.0), at(-0.9, 0.35), at(-0.45, 0.7)], color);
        }
        Icon::Text => {
            // A "T".
            p.line_segment([at(-0.7, -0.7), at(0.7, -0.7)], thin);
            p.line_segment([at(0.0, -0.7), at(0.0, 0.75)], thin);
            p.line_segment([at(-0.28, 0.75), at(0.28, 0.75)], thin);
        }
        Icon::Library => {
            // A sidebar with a list next to the picture.
            let r = s * 0.12;
            p.rect_stroke(Rect::from_min_max(at(-0.95, -0.75), at(0.95, 0.75)), r, thin, StrokeKind::Middle);
            p.line_segment([at(-0.3, -0.75), at(-0.3, 0.75)], thin);
            for y in [-0.38, 0.0, 0.38] {
                p.line_segment([at(-0.72, y), at(-0.52, y)], thin);
            }
        }
        Icon::Wipe => {
            let r = s * 0.12;
            let frame = Rect::from_min_max(at(-0.95, -0.6), at(0.95, 0.6));
            p.rect_filled(Rect::from_min_max(at(0.0, -0.6), at(0.95, 0.6)), r, color.gamma_multiply(0.35));
            p.rect_stroke(frame, r, thin, StrokeKind::Middle);
            p.line_segment([at(0.0, -0.85), at(0.0, 0.85)], thin);
        }
        Icon::Difference => {
            p.circle_stroke(at(-0.3, 0.0), s * 0.6, thin);
            p.circle_stroke(at(0.3, 0.0), s * 0.6, thin);
            p.circle_filled(at(0.0, 0.0), s * 0.22, color);
        }
        Icon::Flip => {
            tri(p, [at(-0.2, -0.7), at(-0.2, 0.7), at(-0.95, 0.7)], color);
            let ghost = Stroke::new(thin.width, color.gamma_multiply(0.8));
            p.add(Shape::closed_line(vec![at(0.2, -0.7), at(0.2, 0.7), at(0.95, 0.7)], ghost));
            for k in 0..4 {
                let y = -0.9 + k as f32 * 0.5;
                p.line_segment([at(0.0, y), at(0.0, y + 0.28)], thin);
            }
        }
        Icon::More => {
            for x in [-0.6, 0.0, 0.6] {
                p.circle_filled(at(x, 0.0), s * 0.15, color);
            }
        }
        Icon::Pair => {
            // Two tracks, cut at the same beats.
            for y in [-0.4, 0.4] {
                for (x0, x1) in [(-0.95, -0.4), (-0.2, 0.3), (0.5, 0.95)] {
                    p.rect_filled(Rect::from_min_max(at(x0, y - 0.17), at(x1, y + 0.17)), s * 0.08, color);
                }
            }
        }
        Icon::Gray => {
            p.circle_stroke(at(0.0, 0.0), s * 0.8, thin);
            let mut half = vec![at(0.0, -0.8)];
            for k in 0..=12 {
                let a = -std::f32::consts::FRAC_PI_2 - std::f32::consts::PI * k as f32 / 12.0;
                half.push(at(0.8 * a.cos(), 0.8 * a.sin()));
            }
            p.add(Shape::convex_polygon(half, color, Stroke::NONE));
        }
        Icon::Sound | Icon::Muted => {
            // The speaker: a box and a cone.
            p.add(Shape::convex_polygon(
                vec![at(-0.9, -0.3), at(-0.5, -0.3), at(0.0, -0.75), at(0.0, 0.75), at(-0.5, 0.3), at(-0.9, 0.3)],
                color,
                Stroke::NONE,
            ));
            if icon == Icon::Sound {
                for (r, a) in [(0.45, 0.75), (0.85, 0.85)] {
                    let pts: Vec<Pos2> = (0..=10)
                        .map(|k| {
                            let t = -a + 2.0 * a * k as f32 / 10.0;
                            at(0.05 + r * t.cos(), r * t.sin())
                        })
                        .collect();
                    p.add(Shape::line(pts, thin));
                }
            } else {
                p.line_segment([at(0.3, -0.35), at(0.95, 0.35)], thin);
                p.line_segment([at(0.3, 0.35), at(0.95, -0.35)], thin);
            }
        }
        Icon::Onion => {
            let r = s * 0.12;
            for (i, a) in [(0, 0.3), (1, 0.6)] {
                let d = (i as f32 - 1.0) * 0.32;
                p.rect_stroke(Rect::from_min_max(at(-0.95 - d, -0.6 + d * 0.5), at(0.35 - d, 0.6 + d * 0.5)), r, Stroke::new(thin.width, color.gamma_multiply(a)), StrokeKind::Middle);
            }
            p.rect_stroke(Rect::from_min_max(at(-0.35, -0.6), at(0.95, 0.6)), r, thin, StrokeKind::Middle);
        }
        Icon::Single => {
            p.rect_stroke(Rect::from_min_max(at(-0.95, -0.6), at(0.95, 0.6)), s * 0.12, thin, StrokeKind::Middle);
        }
        Icon::SideBySide => {
            let r = s * 0.12;
            p.rect_stroke(Rect::from_min_max(at(-0.95, -0.6), at(-0.08, 0.6)), r, thin, StrokeKind::Middle);
            p.rect_stroke(Rect::from_min_max(at(0.08, -0.6), at(0.95, 0.6)), r, thin, StrokeKind::Middle);
        }
        Icon::Overlay => {
            let r = s * 0.12;
            p.rect_stroke(Rect::from_min_max(at(-0.95, -0.75), at(0.35, 0.3)), r, thin, StrokeKind::Middle);
            let front = Rect::from_min_max(at(-0.35, -0.3), at(0.95, 0.75));
            p.rect_filled(front, r, color.gamma_multiply(0.35));
            p.rect_stroke(front, r, thin, StrokeKind::Middle);
        }
        // Caption buttons: hairlines, like the system ones.
        Icon::Minimize => {
            p.line_segment([at(-0.6, 0.0), at(0.6, 0.0)], Stroke::new(1.0, color));
        }
        Icon::Maximize => {
            p.rect_stroke(Rect::from_min_max(at(-0.55, -0.55), at(0.55, 0.55)), 1.0, Stroke::new(1.0, color), StrokeKind::Middle);
        }
        Icon::Restore => {
            let hair = Stroke::new(1.0, color);
            p.rect_stroke(Rect::from_min_max(at(-0.6, -0.35), at(0.35, 0.6)), 1.0, hair, StrokeKind::Middle);
            p.add(Shape::line(vec![at(-0.35, -0.35), at(-0.35, -0.6), at(0.6, -0.6), at(0.6, 0.35), at(0.35, 0.35)], hair));
        }
        Icon::Gear => {
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::TAU / 8.0;
                let (c1, s1) = (a.cos(), a.sin());
                p.line_segment([at(c1 * 0.55, s1 * 0.55), at(c1 * 0.92, s1 * 0.92)], Stroke::new(s * 0.26, color));
            }
            p.circle_stroke(c, s * 0.55, thin);
            p.circle_stroke(c, s * 0.2, thin);
        }
        Icon::Chevron => {
            p.add(Shape::line(vec![at(-0.55, -0.25), at(0.0, 0.3), at(0.55, -0.25)], thin));
        }
        Icon::Pen => {
            p.add(Shape::line(
                vec![at(-0.85, 0.45), at(-0.45, -0.25), at(-0.05, 0.25), at(0.35, -0.45), at(0.85, 0.15)],
                thin,
            ));
        }
        Icon::Line => {
            p.line_segment([at(-0.75, 0.75), at(0.75, -0.75)], thin);
        }
        Icon::Arrow => {
            p.line_segment([at(-0.75, 0.75), at(0.7, -0.7)], thin);
            p.add(Shape::line(vec![at(0.0, -0.75), at(0.75, -0.75), at(0.75, 0.0)], thin));
        }
        Icon::Rect => {
            p.rect_stroke(Rect::from_min_max(at(-0.8, -0.6), at(0.8, 0.6)), 1.0, thin, StrokeKind::Middle);
        }
        Icon::Ellipse => {
            let pts = (0..32)
                .map(|i| {
                    let a = i as f32 / 32.0 * std::f32::consts::TAU;
                    at(0.85 * a.cos(), 0.62 * a.sin())
                })
                .collect();
            p.add(Shape::closed_line(pts, thin));
        }
        Icon::Basis => {
            let o = at(-0.15, 0.2);
            for (tip, a, b) in [
                (at(-0.15, -0.95), at(-0.42, -0.6), at(0.12, -0.6)),
                (at(0.95, 0.55), at(0.72, 0.17), at(0.5, 0.67)),
                (at(-0.9, 0.85), at(-0.8, 0.42), at(-0.45, 0.82)),
            ] {
                p.line_segment([o, tip], thin);
                p.add(Shape::line(vec![a, tip, b], thin));
            }
        }
        Icon::Eraser => {
            let body = vec![at(-0.2, -0.75), at(0.85, 0.3), at(0.3, 0.85), at(-0.75, -0.2)];
            p.add(Shape::closed_line(body, thin));
            p.line_segment([at(-0.47, -0.47), at(0.57, 0.57)], thin);
            p.line_segment([at(-0.15, 0.85), at(0.9, 0.85)], thin);
        }
        Icon::Undo | Icon::Redo => {
            let flip = if icon == Icon::Undo { 1.0 } else { -1.0 };
            let at2 = |x: f32, y: f32| at(x * flip, y);
            let mut arc = vec![at2(-0.6, -0.15)];
            for i in 0..=10 {
                let a = -std::f32::consts::FRAC_PI_2 + i as f32 / 10.0 * std::f32::consts::PI;
                arc.push(at2(0.15 + 0.5 * a.cos(), 0.2 + 0.5 * a.sin()));
            }
            arc.push(at2(-0.3, 0.7));
            p.add(Shape::line(arc[1..].to_vec(), thin));
            p.line_segment([at2(0.15, -0.3), at2(-0.6, -0.3)], thin);
            tri(p, [at2(-0.85, -0.3), at2(-0.45, -0.62), at2(-0.45, 0.02)], color);
        }
        Icon::Export => {
            p.add(Shape::line(vec![at(-0.8, 0.1), at(-0.8, 0.8), at(0.8, 0.8), at(0.8, 0.1)], thin));
            p.line_segment([at(0.0, 0.35), at(0.0, -0.6)], thin);
            tri(p, [at(-0.4, -0.35), at(0.0, -0.85), at(0.4, -0.35)], color);
        }
        Icon::Eye | Icon::EyeOff => {
            let top: Vec<Pos2> = (0..=12)
                .map(|i| {
                    let x = -0.9 + 1.8 * i as f32 / 12.0;
                    at(x, -0.55 * (1.0 - (x / 0.9).powi(2)))
                })
                .collect();
            let bottom: Vec<Pos2> = top.iter().rev().map(|q| pos2(q.x, c.y + (c.y - q.y))).collect();
            let mut outline = top;
            outline.extend(bottom);
            p.add(Shape::closed_line(outline, thin));
            p.circle_filled(c, s * 0.24, color);
            if icon == Icon::EyeOff {
                p.line_segment([at(-0.8, -0.8), at(0.8, 0.8)], thin);
            }
        }
        Icon::Trash => {
            p.line_segment([at(-0.8, -0.5), at(0.8, -0.5)], thin);
            p.add(Shape::line(vec![at(-0.3, -0.5), at(-0.3, -0.8), at(0.3, -0.8), at(0.3, -0.5)], thin));
            p.add(Shape::closed_line(vec![at(-0.6, -0.5), at(0.6, -0.5), at(0.48, 0.85), at(-0.48, 0.85)], thin));
        }
        Icon::Plus => {
            p.line_segment([at(-0.7, 0.0), at(0.7, 0.0)], thin);
            p.line_segment([at(0.0, -0.7), at(0.0, 0.7)], thin);
        }
        Icon::Link => {
            let r = s * 0.3;
            p.rect_stroke(Rect::from_min_max(at(-0.95, -0.35), at(0.1, 0.35)), r, thin, StrokeKind::Middle);
            p.rect_stroke(Rect::from_min_max(at(-0.1, -0.35), at(0.95, 0.35)), r, thin, StrokeKind::Middle);
        }
        Icon::Embed => {
            p.add(Shape::closed_line(vec![at(0.0, -0.85), at(0.85, -0.4), at(0.85, 0.5), at(0.0, 0.95), at(-0.85, 0.5), at(-0.85, -0.4)], thin));
            p.add(Shape::line(vec![at(-0.85, -0.4), at(0.0, 0.05), at(0.85, -0.4)], thin));
            p.line_segment([at(0.0, 0.05), at(0.0, 0.95)], thin);
        }
        Icon::Draw => {
            // A pencil.
            let body = vec![at(-0.75, 0.75), at(-0.7, 0.35), at(0.45, -0.8), at(0.8, -0.45), at(-0.35, 0.7)];
            p.add(Shape::closed_line(body, thin));
            p.line_segment([at(0.2, -0.55), at(0.55, -0.2)], thin);
        }
        Icon::Help => {
            p.circle_stroke(c, s * 0.9, thin);
            let mut q = Vec::new();
            for i in 0..=8 {
                let a = std::f32::consts::PI + i as f32 / 8.0 * std::f32::consts::PI * 1.25;
                q.push(at(0.3 * a.cos(), -0.25 + 0.3 * a.sin()));
            }
            q.push(at(0.0, 0.2));
            p.add(Shape::line(q, thin));
            p.circle_filled(at(0.0, 0.5), s * 0.1, color);
        }
    }
}

/// Square, frameless icon button.
pub fn icon_button(ui: &mut Ui, icon: Icon, size: f32, tooltip: &str) -> Response {
    icon_toggle(ui, icon, size, false, tooltip)
}

/// Icon button that can stay highlighted (`on`).
pub fn icon_toggle(ui: &mut Ui, icon: Icon, size: f32, on: bool, tooltip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let enabled = ui.is_enabled();
    let p = ui.painter();
    // "On" gets an accent tint, so the state reads at a glance and not only on hover.
    let (bg, stroke, color) = if !enabled {
        (Color32::TRANSPARENT, Color32::TRANSPARENT, TEXT_FAINT)
    } else if on {
        let fill = if resp.is_pointer_button_down_on() {
            ACCENT.gamma_multiply(0.34)
        } else if resp.hovered() {
            ACCENT.gamma_multiply(0.28)
        } else {
            ACCENT.gamma_multiply(0.2)
        };
        (fill, ACCENT.gamma_multiply(0.55), ACCENT_TEXT)
    } else {
        let fill = if resp.is_pointer_button_down_on() {
            FIELD_ACTIVE
        } else if resp.hovered() {
            FIELD_HOVER
        } else {
            Color32::TRANSPARENT
        };
        (fill, Color32::TRANSPARENT, if resp.hovered() { TEXT } else { TEXT_DIM })
    };
    p.rect(rect, 7.0, bg, Stroke::new(1.0, stroke), StrokeKind::Inside);
    paint_icon(p, rect.center(), size * 0.27, icon, color);
    if enabled { resp.on_hover_text(tooltip).on_hover_cursor(CursorIcon::PointingHand) } else { resp }
}

/// The big round play / pause button.
pub fn play_button(ui: &mut Ui, playing: bool, enabled: bool, tooltip: &str) -> Response {
    let size = 40.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), if enabled { Sense::click() } else { Sense::hover() });
    let p = ui.painter();
    let fill = if !enabled {
        FIELD
    } else if resp.is_pointer_button_down_on() {
        Color32::from_rgb(0xC9, 0xCD, 0xD6)
    } else if resp.hovered() {
        Color32::WHITE
    } else {
        TEXT
    };
    p.circle_filled(rect.center(), size / 2.0, fill);
    let icon = if playing { Icon::Pause } else { Icon::Play };
    let offset = if playing { 0.0 } else { 1.5 };
    paint_icon(p, rect.center() + vec2(offset, 0.0), 8.0, icon, if enabled { BG } else { TEXT_FAINT });
    if enabled {
        resp.on_hover_text(tooltip).on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// Rounded text button; `selected` renders it inverted.
/// A chip with an icon instead of text.
pub fn icon_chip(ui: &mut Ui, icon: Icon, tooltip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(30.0, 26.0), Sense::click());
    let enabled = ui.is_enabled();
    let (fill, color) = if !enabled {
        (FIELD.gamma_multiply(0.6), TEXT_FAINT)
    } else if resp.is_pointer_button_down_on() {
        (FIELD_ACTIVE, TEXT)
    } else if resp.hovered() {
        (FIELD_HOVER, TEXT)
    } else {
        (FIELD, Color32::from_rgb(0xC9, 0xCD, 0xD6))
    };
    ui.painter().rect_filled(rect, 13.0, fill);
    paint_icon(ui.painter(), rect.center(), 6.5, icon, color);
    if enabled { resp.on_hover_text(tooltip).on_hover_cursor(CursorIcon::PointingHand) } else { resp }
}

/// Width of a [`chip`] with `text`.
pub fn chip_width(ui: &Ui, text: &str) -> f32 {
    ui.painter().layout_no_wrap(text.to_owned(), semibold(13.0), TEXT).size().x + 18.0
}

pub fn chip(ui: &mut Ui, text: &str, selected: bool) -> Response {
    let font = if selected { semibold(13.0) } else { regular(13.0) };
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, TEXT);
    let size = vec2(galley.size().x + 18.0, 26.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let enabled = ui.is_enabled();
    let p = ui.painter();
    let (fill, color) = if selected && enabled {
        (TEXT, BG)
    } else if !enabled {
        (FIELD.gamma_multiply(0.6), TEXT_FAINT)
    } else if resp.is_pointer_button_down_on() {
        (FIELD_ACTIVE, TEXT)
    } else if resp.hovered() {
        (FIELD_HOVER, TEXT)
    } else {
        (FIELD, Color32::from_rgb(0xC9, 0xCD, 0xD6))
    };
    p.rect_filled(rect, 13.0, fill);
    p.galley_with_override_text_color(rect.center() - galley.size() / 2.0, galley, color);
    if enabled { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp }
}

/// Text button with an optional leading icon.
pub fn button(ui: &mut Ui, icon: Option<Icon>, text: &str) -> Response {
    let galley = ui.painter().layout_no_wrap(text.to_owned(), regular(13.5), TEXT);
    let icon_w = if icon.is_some() { 20.0 } else { 0.0 };
    let size = vec2(galley.size().x + icon_w + 22.0, 28.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let enabled = ui.is_enabled();
    let p = ui.painter();
    let fill = if !enabled {
        FIELD.gamma_multiply(0.6)
    } else if resp.is_pointer_button_down_on() {
        FIELD_ACTIVE
    } else if resp.hovered() {
        FIELD_HOVER
    } else {
        FIELD
    };
    let color = if enabled { TEXT } else { TEXT_FAINT };
    p.rect_filled(rect, 7.0, fill);
    let mut x = rect.left() + 11.0;
    if let Some(icon) = icon {
        paint_icon(p, pos2(x + 7.0, rect.center().y), 7.0, icon, color);
        x += icon_w;
    }
    p.galley_with_override_text_color(pos2(x, rect.center().y - galley.size().y / 2.0), galley, color);
    if enabled { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp }
}

/// Accent-filled button for the main action of a dialog.
pub fn primary_button(ui: &mut Ui, text: &str) -> Response {
    let galley = ui.painter().layout_no_wrap(text.to_owned(), semibold(13.5), TEXT);
    let size = vec2((galley.size().x + 28.0).max(84.0), 32.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let enabled = ui.is_enabled();
    let p = ui.painter();
    let fill = if !enabled {
        FIELD.gamma_multiply(0.6)
    } else if resp.is_pointer_button_down_on() {
        Color32::from_rgb(0x5F, 0x8F, 0xEE)
    } else if resp.hovered() {
        Color32::from_rgb(0x93, 0xB8, 0xFF)
    } else {
        ACCENT
    };
    p.rect_filled(rect, 8.0, fill);
    p.galley_with_override_text_color(rect.center() - galley.size() / 2.0, galley, if enabled { BG } else { TEXT_FAINT });
    if enabled { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp }
}

/// Button with an icon and a label that stays highlighted while `on`.
pub fn toggle_button(ui: &mut Ui, icon: Icon, text: &str, on: bool) -> Response {
    let galley = ui.painter().layout_no_wrap(text.to_owned(), regular(13.5), TEXT);
    let size = vec2(galley.size().x + 42.0, 30.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let p = ui.painter();
    let (fill, stroke, color) = if on {
        (ACCENT.gamma_multiply(if resp.hovered() { 0.28 } else { 0.2 }), ACCENT.gamma_multiply(0.55), ACCENT_TEXT)
    } else if resp.hovered() {
        (FIELD_HOVER, Color32::TRANSPARENT, TEXT)
    } else {
        (FIELD, Color32::TRANSPARENT, TEXT)
    };
    p.rect(rect, 7.0, fill, Stroke::new(1.0, stroke), StrokeKind::Inside);
    paint_icon(p, pos2(rect.left() + 18.0, rect.center().y), 7.0, icon, color);
    p.galley_with_override_text_color(pos2(rect.left() + 31.0, rect.center().y - galley.size().y / 2.0), galley, color);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// A row of a drop-down menu: optional icon, text, shortcut on the right, check mark.
pub fn menu_item(ui: &mut Ui, icon: Option<Icon>, text: &str, shortcut: &str, checked: bool) -> Response {
    let width = ui.available_width().max(160.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 30.0), Sense::click());
    let enabled = ui.is_enabled();
    let p = ui.painter();
    if enabled && resp.hovered() {
        p.rect_filled(rect, 6.0, FIELD_HOVER);
    }
    let color = if enabled { TEXT } else { TEXT_FAINT };
    let mut x = rect.left() + 10.0;
    let tick = |x: f32| {
        p.add(Shape::line(
            vec![pos2(x, rect.center().y), pos2(x + 4.0, rect.center().y + 4.0), pos2(x + 11.0, rect.center().y - 4.0)],
            Stroke::new(1.6, ACCENT_TEXT),
        ));
    };
    match icon {
        // With an icon, a checked item gets its icon in the accent colour and the tick on the right.
        Some(icon) => {
            let c = if !enabled { TEXT_FAINT } else if checked { ACCENT_TEXT } else { TEXT_DIM };
            paint_icon(p, pos2(x + 7.0, rect.center().y), 7.0, icon, c);
        }
        None if checked => tick(x),
        None => {}
    }
    x += 24.0;
    let mut right = if shortcut.is_empty() {
        0.0
    } else {
        let g = p.layout_no_wrap(shortcut.to_owned(), regular(12.5), TEXT_FAINT);
        let w = g.size().x;
        p.galley(pos2(rect.right() - 10.0 - w, rect.center().y - g.size().y / 2.0), g, TEXT_FAINT);
        w + 16.0
    };
    if icon.is_some() && checked {
        tick(rect.right() - right - 10.0 - 11.0);
        right += 21.0;
    }
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), regular(13.5), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.right() - right - x - 8.0);
    let g = p.layout_job(job);
    p.galley(pos2(x, rect.center().y - g.size().y / 2.0), g, color);
    if enabled { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp }
}

/// Segmented control. Returns true when the selection changed.
pub fn segmented(ui: &mut Ui, options: &[(Icon, &str, &str)], selected: &mut usize) -> bool {
    let pad = 3.0;
    let galleys: Vec<_> = options
        .iter()
        .map(|(_, label, _)| ui.painter().layout_no_wrap((*label).to_owned(), regular(13.5), TEXT))
        .collect();
    let widths: Vec<f32> = galleys.iter().map(|g| if g.size().x > 0.0 { g.size().x + 20.0 + 6.0 + 24.0 } else { 40.0 }).collect();
    let total = widths.iter().sum::<f32>() + pad * 2.0;
    let (rect, area) = ui.allocate_exact_size(vec2(total, 34.0), Sense::hover());
    ui.painter().rect_filled(rect, 9.0, Color32::from_rgb(0x0C, 0x0E, 0x13));
    let mut changed = false;
    let mut x = rect.left() + pad;
    for (i, ((icon, _, tip), galley)) in options.iter().zip(galleys).enumerate() {
        let seg = Rect::from_min_size(pos2(x, rect.top() + pad), vec2(widths[i], rect.height() - pad * 2.0));
        x += widths[i];
        // Ids from this control's own area: two of them can sit in one row.
        let resp = ui.interact(seg, area.id.with(("segment", i)), Sense::click());
        let resp = resp.on_hover_text(*tip).on_hover_cursor(CursorIcon::PointingHand);
        let on = *selected == i;
        let p = ui.painter();
        if on {
            p.rect_filled(seg, 7.0, FIELD_ACTIVE);
        } else if resp.hovered() {
            p.rect_filled(seg, 7.0, FIELD);
        }
        let color = if on { TEXT } else if resp.hovered() { Color32::from_rgb(0xC9, 0xCD, 0xD6) } else { TEXT_DIM };
        let icon_x = if galley.size().x > 0.0 { seg.left() + 12.0 + 10.0 } else { seg.center().x };
        paint_icon(p, pos2(icon_x, seg.center().y), 8.0, *icon, color);
        p.galley_with_override_text_color(
            pos2(seg.left() + 12.0 + 20.0 + 6.0, seg.center().y - galley.size().y / 2.0),
            galley,
            color,
        );
        if resp.clicked() && !on {
            *selected = i;
            changed = true;
        }
    }
    changed
}

/// Horizontal slider for a 0..=1 value painted in `color`.
pub fn slider(ui: &mut Ui, value: &mut f32, width: f32, color: Color32) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(width, 24.0), Sense::click_and_drag());
    let knob_r = 7.0;
    let track = Rect::from_min_max(
        pos2(rect.left() + knob_r, rect.center().y - 2.0),
        pos2(rect.right() - knob_r, rect.center().y + 2.0),
    );
    if let Some(pos) = resp.interact_pointer_pos() {
        if resp.dragged() || resp.clicked() || resp.drag_started() {
            let v = ((pos.x - track.left()) / track.width()).clamp(0.0, 1.0);
            if (v - *value).abs() > f32::EPSILON {
                *value = v;
                resp.mark_changed();
            }
        }
    }
    let p = ui.painter();
    p.rect_filled(track, 2.0, TRACK);
    let x = track.left() + track.width() * *value;
    p.rect_filled(Rect::from_min_max(track.min, pos2(x, track.max.y)), 2.0, color);
    let active = resp.hovered() || resp.dragged();
    p.circle_filled(pos2(x, track.center().y), if active { knob_r + 1.0 } else { knob_r }, TEXT);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

pub struct TimelineOut {
    /// The track: x of time 0 and of the end.
    pub track: Rect,
    pub new_t: Option<f64>,
    pub drag_started: bool,
    pub drag_stopped: bool,
}

/// Shared timeline. `spans` are the lengths of the individual videos.
pub fn timeline(ui: &mut Ui, width: f32, t: f64, total: f64, spans: &[(f64, Color32)]) -> TimelineOut {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 36.0), Sense::click_and_drag());
    let enabled = total > 0.0;
    let knob_r = 7.0;
    let track = Rect::from_min_max(
        pos2(rect.left() + knob_r, rect.center().y - 5.0),
        pos2(rect.right() - knob_r, rect.center().y + 1.0),
    );
    let to_x = |v: f64| track.left() + track.width() * if total > 0.0 { (v / total).clamp(0.0, 1.0) as f32 } else { 0.0 };
    let to_t = |x: f32| ((x - track.left()) / track.width()).clamp(0.0, 1.0) as f64 * total;

    let mut out = TimelineOut { track, new_t: None, drag_started: false, drag_stopped: false };
    if resp.clicked() || resp.drag_started() || resp.drag_stopped() || resp.is_pointer_button_down_on() {
        dlog!(
            "timeline: rect {rect:?} clicked {} started {} dragged {} stopped {} ipp {:?} hover {:?}",
            resp.clicked(),
            resp.drag_started(),
            resp.dragged(),
            resp.drag_stopped(),
            resp.interact_pointer_pos(),
            resp.hover_pos()
        );
    }
    if enabled {
        if let Some(pos) = resp.interact_pointer_pos() {
            if resp.dragged() || resp.clicked() || resp.drag_started() {
                out.new_t = Some(to_t(pos.x));
            }
        }
        out.drag_started = resp.drag_started();
        out.drag_stopped = resp.drag_stopped();
    }

    let p = ui.painter();
    p.rect_filled(track, 3.0, TRACK);
    let x = to_x(t);
    if enabled {
        p.rect_filled(Rect::from_min_max(track.min, pos2(x, track.max.y)), 3.0, Color32::from_rgb(0xD5, 0xD9, 0xE2));
    }
    // Extents of each video under the track.
    let mut y = track.bottom() + 5.0;
    for &(len, color) in spans {
        if len > 0.0 && total > 0.0 {
            let r = Rect::from_min_max(pos2(track.left(), y), pos2(to_x(len), y + 2.0));
            p.rect_filled(r, 1.0, color.gamma_multiply(0.85));
        }
        y += 4.0;
    }
    if enabled {
        let hot = resp.hovered() || resp.dragged();
        if let (true, Some(hover)) = (hot && !resp.dragged(), resp.hover_pos()) {
            let hx = hover.x.clamp(track.left(), track.right());
            p.line_segment([pos2(hx, track.top() - 3.0), pos2(hx, track.bottom() + 3.0)], Stroke::new(1.0, TEXT_DIM));
            let label = fmt_time(to_t(hx), 2);
            let g = p.layout_no_wrap(label, regular(11.5), TEXT);
            let box_rect = Rect::from_center_size(pos2(hx, rect.top() - 6.0), g.size() + vec2(10.0, 4.0));
            let box_rect = box_rect.translate(vec2(
                (rect.left() - box_rect.left()).max(0.0) + (rect.right() - box_rect.right()).min(0.0),
                0.0,
            ));
            let fg = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::unique("timeline-hover")));
            fg.rect_filled(box_rect, 5.0, FIELD_ACTIVE);
            fg.galley(box_rect.center() - g.size() / 2.0, g, TEXT);
        }
        p.circle_filled(pos2(x, track.center().y), if hot { knob_r + 1.0 } else { knob_r }, Color32::WHITE);
    }
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand);
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TrimGrab {
    Start,
    End,
    Seek,
}

#[derive(Default)]
pub struct TrimOut {
    pub start_changed: bool,
    pub end_changed: bool,
    pub seek: Option<f64>,
    pub drag_started: bool,
    pub drag_stopped: bool,
}

/// Per-video bar: whole duration, the selected start..end range and the
/// position of the frame on screen.
#[allow(clippy::too_many_arguments)]
pub fn trim_bar(
    ui: &mut Ui,
    id: Id,
    duration: f64,
    start: &mut f64,
    end: &mut f64,
    min_len: f64,
    pos: Option<f64>,
    color: Color32,
) -> TrimOut {
    let width = ui.available_width();
    let enabled = ui.is_enabled() && duration > 0.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 26.0), if enabled { Sense::click_and_drag() } else { Sense::hover() });
    let pad = 6.0;
    let track = Rect::from_min_max(pos2(rect.left() + pad, rect.center().y - 4.0), pos2(rect.right() - pad, rect.center().y + 4.0));
    let to_x = |v: f64| track.left() + track.width() * if duration > 0.0 { (v / duration).clamp(0.0, 1.0) as f32 } else { 0.0 };
    let to_v = |x: f32| ((x - track.left()) / track.width()).clamp(0.0, 1.0) as f64 * duration;

    let mut out = TrimOut::default();
    let grab_id = id.with("grab");
    if enabled {
        if resp.drag_started() {
            let origin = ui.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos());
            if let Some(p) = origin {
                let (sx, ex) = (to_x(*start), to_x(*end));
                let (ds, de) = ((p.x - sx).abs(), (p.x - ex).abs());
                let grab = if ds <= 9.0 && ds <= de {
                    TrimGrab::Start
                } else if de <= 9.0 {
                    TrimGrab::End
                } else {
                    TrimGrab::Seek
                };
                dlog!("trim grab {grab:?}: origin {p:?} start_x {sx} end_x {ex} rect {rect:?}");
                ui.data_mut(|d| d.insert_temp(grab_id, grab));
                out.drag_started = true;
            }
        }
        let grab: Option<TrimGrab> = if resp.dragged() { ui.data(|d| d.get_temp(grab_id)) } else { None };
        if let Some(p) = resp.interact_pointer_pos() {
            let v = to_v(p.x);
            match grab {
                Some(TrimGrab::Start) => {
                    let nv = v.clamp(0.0, (*end - min_len).max(0.0));
                    if nv != *start {
                        *start = nv;
                        out.start_changed = true;
                    }
                }
                Some(TrimGrab::End) => {
                    let nv = v.clamp((*start + min_len).min(duration), duration);
                    if nv != *end {
                        *end = nv;
                        out.end_changed = true;
                    }
                }
                Some(TrimGrab::Seek) => out.seek = Some(v),
                None if resp.clicked() => out.seek = Some(v),
                None => {}
            }
        }
        if resp.drag_stopped() {
            out.drag_stopped = true;
            ui.data_mut(|d| d.remove::<TrimGrab>(grab_id));
        }
    }

    let p = ui.painter();
    let faint = !enabled;
    p.rect_filled(track, 4.0, if faint { TRACK.gamma_multiply(0.6) } else { TRACK });
    if duration > 0.0 {
        let (sx, ex) = (to_x(*start), to_x(*end));
        let sel = Rect::from_min_max(pos2(sx, track.top()), pos2(ex, track.bottom()));
        p.rect_filled(sel, 4.0, color.gamma_multiply(if faint { 0.25 } else { 0.45 }));

        let hover = resp.hover_pos();
        let grab: Option<TrimGrab> = if resp.dragged() { ui.data(|d| d.get_temp(grab_id)) } else { None };
        for (x, kind) in [(sx, TrimGrab::Start), (ex, TrimGrab::End)] {
            let hot = grab == Some(kind) || (grab.is_none() && hover.is_some_and(|h| (h.x - x).abs() <= 9.0));
            let w = if hot { 5.0 } else { 4.0 };
            let handle = Rect::from_center_size(pos2(x, track.center().y), vec2(w, 18.0));
            p.rect_filled(handle, 2.0, if faint { color.gamma_multiply(0.5) } else { color });
        }
        if let Some(pos) = pos {
            let x = to_x(pos);
            p.line_segment([pos2(x, rect.top() + 2.0), pos2(x, rect.bottom() - 2.0)], Stroke::new(2.0, TEXT));
        }
        if enabled {
            if let Some(h) = hover {
                let near = (h.x - sx).abs() <= 9.0 || (h.x - ex).abs() <= 9.0;
                let cursor = if near || grab.is_some_and(|g| g != TrimGrab::Seek) {
                    CursorIcon::ResizeHorizontal
                } else {
                    CursorIcon::PointingHand
                };
                ui.ctx().set_cursor_icon(cursor);
            }
        }
    }
    out
}

/// Round slot badge with its letter.
pub fn badge(p: &Painter, center: Pos2, radius: f32, slot: usize) {
    p.circle_filled(center, radius, SLOT_COLORS[slot]);
    p.text(center + vec2(0.0, -0.5), Align2::CENTER_CENTER, SLOT_NAMES[slot], semibold(radius * 1.15), BG);
}

/// Formats seconds as `m:ss.xx` / `h:mm:ss.xx` with 2 or 3 fraction digits.
pub fn fmt_time(t: f64, digits: usize) -> String {
    let scale = if digits >= 3 { 1000.0 } else { 100.0 };
    let units = (t.max(0.0) * scale).round() as u64;
    let unit = scale as u64;
    let frac = units % unit;
    let secs = units / unit;
    let (h, m, s) = (secs / 3600, (secs / 60) % 60, secs % 60);
    let frac = if digits >= 3 { format!("{frac:03}") } else { format!("{frac:02}") };
    if h > 0 { format!("{h}:{m:02}:{s:02}.{frac}") } else { format!("{m}:{s:02}.{frac}") }
}

/// Parses `ss`, `m:ss.fff` or `h:mm:ss.fff` (comma or dot) into seconds.
pub fn parse_time(text: &str) -> Option<f64> {
    let text = text.trim().replace(',', ".");
    let parts: Vec<&str> = text.split(':').collect();
    if parts.is_empty() || parts.len() > 3 {
        return None;
    }
    let mut total = 0.0;
    for part in parts {
        let v: f64 = part.trim().parse().ok()?;
        if !v.is_finite() || v < 0.0 {
            return None;
        }
        total = total * 60.0 + v;
    }
    Some(total)
}

pub fn fmt_speed(v: f64) -> String {
    let s = format!("{v:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    format!("{s}×")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_format_and_parse() {
        assert_eq!(fmt_time(0.0, 3), "0:00.000");
        assert_eq!(fmt_time(65.4321, 3), "1:05.432");
        assert_eq!(fmt_time(3723.5, 2), "1:02:03.50");
        assert_eq!(fmt_time(59.9996, 3), "1:00.000");
        assert_eq!(parse_time("1:05.432"), Some(65.432));
        assert_eq!(parse_time(" 12,5 "), Some(12.5));
        assert_eq!(parse_time("1:02:03"), Some(3723.0));
        assert_eq!(parse_time("abc"), None);
        assert_eq!(parse_time("-1"), None);
        assert_eq!(fmt_speed(1.0), "1×");
        assert_eq!(fmt_speed(0.25), "0.25×");
        assert_eq!(fmt_speed(1.5), "1.5×");
    }
}
