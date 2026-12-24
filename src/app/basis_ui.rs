//! Placing and turning a 3D basis on a frame: its rings, tips, the sides of its box, its origin.

use eframe::egui::{self, Color32, CursorIcon, Painter, Pos2, Rect, Shape, Stroke, Ui, pos2, vec2};

use super::App;
use super::draw::{DEFAULT_SIZE, SIZES, mirror};
use crate::basis::{Basis, COLORS, NAMES, System, V3, around};
use crate::layers::{Mark, Tool};
use crate::theme::*;

/// What is grabbed.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Handle {
    /// The origin or the box: moves it all.
    Move,
    /// The tip of an axis: the axis follows the pointer.
    Tip(usize),
    /// A side of the box, and whether it is the far end along its axis.
    Side(usize, bool),
    /// The ring around an axis (3: around the line of sight).
    Ring(usize),
    /// Anywhere else: turns it like a ball.
    Free,
    /// Being placed: how big it is.
    Size,
}

pub struct BasisDrag {
    handle: Handle,
    slot: usize,
    /// As it was, and where it was grabbed (in the video's pixels on screen).
    start: Basis,
    grab: [f32; 2],
    last: [f32; 2],
    /// How far it is turned by a ring.
    angle: f32,
}

/// Turns by a ring stop at these with Shift.
const SNAP: f32 = std::f32::consts::PI / 12.0;

/// The rings are of one size on screen, larger around a large box.
fn ring_radius(b: &Basis, size: [f32; 2]) -> f32 {
    let r = (size[1] * 0.2).clamp(56.0, 112.0);
    r.max((b.reach(size) * 1.15).min(size[1] * 0.42))
}

/// Whether that side of the box has its square: the ones seen, and the far ones when they are
/// not in the way of the rest.
fn side_shown(b: &Basis, i: usize, max: bool, size: [f32; 2]) -> bool {
    b.side_seen(i, max) || dist(b.side_at(i, max, size), b.project([0.0; 3], size)) >= 52.0
}

/// The direction ring `i` goes around.
fn ring_axis(b: &Basis, i: usize) -> V3 {
    if i < 3 { b.axes[i] } else { [0.0, 0.0, 1.0] }
}

/// A ring's points around the origin in pixels, and how near each is to the viewer.
fn ring(b: &Basis, i: usize, size: [f32; 2]) -> Vec<([f32; 2], f32)> {
    let c = b.project([0.0; 3], size);
    // The one around the line of sight is outside the others.
    let r = ring_radius(b, size) * if i == 3 { 1.16 } else { 1.0 };
    let (u, v) = around(ring_axis(b, i));
    (0..=72)
        .map(|n| {
            let (s, k) = (n as f32 / 72.0 * std::f32::consts::TAU).sin_cos();
            let p: V3 = std::array::from_fn(|q| u[q] * k + v[q] * s);
            ([c[0] + p[0] * r, c[1] - p[1] * r], p[2])
        })
        .collect()
}

fn dist(a: [f32; 2], b: [f32; 2]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// What of the basis is under `p`.
fn handle_at(b: &Basis, size: [f32; 2], p: [f32; 2]) -> Handle {
    if dist(b.project([0.0; 3], size), p) <= 9.0 {
        return Handle::Move;
    }
    let tips = (0..3).map(|i| (Handle::Tip(i), dist(b.tip(i, size), p), 11.0));
    let sides = (0..6).map(|n| (n / 2, n % 2 == 1)).filter(|&(i, max)| side_shown(b, i, max, size));
    let sides = sides.map(|(i, max)| (Handle::Side(i, max), dist(b.side_at(i, max, size), p), 8.0));
    if let Some(h) = tips.chain(sides).filter(|h| h.1 <= h.2).min_by(|a, b| a.1.total_cmp(&b.1)) {
        return h.0;
    }
    // Anywhere on the box moves it; a ring can be taken outside of it, unless it is too large.
    let on_box = b.covers(size, p, 4.0);
    let around_box = ring_radius(b, size) >= b.reach(size);
    if on_box && around_box {
        return Handle::Move;
    }
    // The near half of a ring before the far half of another.
    let near = |i: usize| ring(b, i, size).iter().map(|q| dist(q.0, p) + if q.1 < -0.05 { 3.0 } else { 0.0 }).fold(f32::MAX, f32::min);
    match (0..4).map(|i| (i, near(i))).min_by(|a, b| a.1.total_cmp(&b.1)) {
        Some((i, d)) if d <= if on_box { 5.0 } else { 8.0 } => Handle::Ring(i),
        _ if on_box => Handle::Move,
        _ => Handle::Free,
    }
}

/// How far ring `i` is turned when the pointer goes from `from` to `to`; `grab` is where the ring
/// was taken.
fn ring_turn(start: &Basis, i: usize, size: [f32; 2], grab: [f32; 2], from: [f32; 2], to: [f32; 2]) -> f32 {
    let axis = ring_axis(start, i);
    let (u, v) = around(axis);
    let c = start.project([0.0; 3], size);
    if axis[2].abs() >= 0.3 {
        // The ring is open enough: the angle in its plane.
        let angle = |p: [f32; 2]| {
            let (x, y) = (p[0] - c[0], c[1] - p[1]);
            ((u[0] * y - u[1] * x) / axis[2]).atan2((x * v[1] - y * v[0]) / axis[2])
        };
        let d = angle(to) - angle(from);
        return (d + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
    }
    // Seen from its edge: along the ring where it was taken.
    let r = ring_radius(start, size);
    let points = ring(start, i, size);
    let n = (0..72).min_by(|&a, &b| {
        let d = |n: usize| dist(points[n].0, grab) + if points[n].1 < 0.0 { 3.0 } else { 0.0 };
        d(a).total_cmp(&d(b))
    });
    let (s, k) = (n.unwrap_or(0) as f32 / 72.0 * std::f32::consts::TAU).sin_cos();
    let along = [(v[0] * k - u[0] * s) * r, -(v[1] * k - u[1] * s) * r];
    let len2 = (along[0] * along[0] + along[1] * along[1]).max(0.25 * r * r);
    ((to[0] - from[0]) * along[0] + (to[1] - from[1]) * along[1]) / len2
}

impl App {
    fn basis_ref(&self, (id, i): (u64, usize)) -> Option<&Basis> {
        self.layers.list.iter().find(|l| l.id == id)?.marks.get(i)?.basis.as_ref()
    }

    fn basis_mark(&mut self, (id, i): (u64, usize)) -> Option<&mut Mark> {
        self.layers.list.iter_mut().find(|l| l.id == id)?.marks.get_mut(i).filter(|m| m.basis.is_some())
    }

    /// The basis being worked on, when it is on the frame of video `slot` on screen.
    fn basis_on(&self, slot: usize) -> Option<(u64, usize)> {
        let key = self.layers.basis_sel?;
        let frame = self.slots[slot].frame_no()?;
        let l = self.layers.list.iter().find(|l| l.id == key.0)?;
        (l.slot == slot && l.shown_at(frame) && self.basis_ref(key).is_some()).then_some(key)
    }

    /// The topmost basis of video `slot` under `p`.
    fn basis_at(&self, slot: usize, size: [f32; 2], p: [f32; 2]) -> Option<(u64, usize)> {
        let frame = self.slots[slot].frame_no()?;
        self.layers.list.iter().rev().filter(|l| l.slot == slot && l.shown_at(frame)).find_map(|l| {
            let i = l.marks.iter().rposition(|m| m.basis.is_some_and(|b| b.covers(size, p, 7.0)))?;
            Some((l.id, i))
        })
    }

    /// The 3D basis tool: a click places one or picks one, a drag turns, moves or resizes it.
    pub(super) fn basis_input(&mut self, ui: &mut Ui, resp: &egui::Response, rects: [Option<Rect>; 2]) {
        let local = |r: Rect, p: Pos2| [p.x - r.left(), p.y - r.top()];
        let dims = |r: Rect| [r.width(), r.height()];

        self.layers.basis_hover = None;
        if self.layers.basis_drag.is_none() {
            if let Some((h, slot)) = resp.hover_pos().and_then(|h| Some((h, self.slot_at(h, rects)?))) {
                let r = rects[slot].unwrap();
                let p = local(r, self.unflip(rects, slot, h));
                let on = self.basis_on(slot).and_then(|k| self.basis_ref(k)).map(|b| handle_at(b, dims(r), p));
                self.layers.basis_hover = on;
                ui.ctx().set_cursor_icon(match on {
                    Some(Handle::Move) => CursorIcon::Move,
                    Some(Handle::Tip(_) | Handle::Side(..)) => CursorIcon::PointingHand,
                    Some(_) => CursorIcon::Grab,
                    None if self.basis_at(slot, dims(r), p).is_some() => CursorIcon::PointingHand,
                    None => CursorIcon::Crosshair,
                });
            }
        } else {
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        }

        if resp.drag_started() {
            let origin = ui.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos());
            if let Some((o, slot)) = origin.and_then(|o| Some((o, self.slot_at(o, rects)?))) {
                self.playing = false;
                let r = rects[slot].unwrap();
                let (size, p) = (dims(r), local(r, self.unflip(rects, slot, o)));
                let selected = self.basis_on(slot).and_then(|k| Some((k, handle_at(self.basis_ref(k)?, size, p))));
                let grabbed = match selected {
                    Some((k, h)) if h != Handle::Free => Some((k, h)),
                    // Another one is moved, the ground around turns the one picked.
                    _ => match self.basis_at(slot, size, p).filter(|k| selected.map(|s| s.0) != Some(*k)) {
                        Some(k) => Some((k, Handle::Move)),
                        None => selected,
                    },
                };
                let (key, handle) = match grabbed {
                    Some((k, h)) => {
                        self.layers.checkpoint();
                        (Some(k), h)
                    }
                    None => (self.place_basis(slot, [p[0] / size[0], p[1] / size[1]]), Handle::Size),
                };
                if let Some(mut start) = key.and_then(|k| self.basis_ref(k).copied()) {
                    start.center(size);
                    self.layers.basis_sel = key;
                    self.layers.active = key.map(|k| k.0);
                    self.layers.basis_drag = Some(BasisDrag { handle, slot, start, grab: p, last: p, angle: 0.0 });
                }
            }
        }

        if let (true, Some(at)) = (resp.dragged(), resp.interact_pointer_pos()) {
            let shift = ui.input(|i| i.modifiers.shift);
            let picked = self.layers.basis_drag.as_ref().and_then(|d| Some((d.slot, rects[d.slot]?)));
            if let (Some((slot, r)), Some(key)) = (picked, self.layers.basis_sel) {
                let p = local(r, self.unflip(rects, slot, at));
                if let (Some(d), Some(now)) = (&mut self.layers.basis_drag, self.layers.list.iter().find(|l| l.id == key.0).and_then(|l| l.marks.get(key.1)?.basis)) {
                    let b = drag(d, now, dims(r), p, shift);
                    if let Some(m) = self.basis_mark(key) {
                        m.basis = Some(b);
                    }
                    self.layers.basis_last = Some(b);
                }
            }
        }
        if resp.drag_stopped() {
            self.layers.basis_drag = None;
        }

        if resp.clicked() {
            let Some(at) = resp.interact_pointer_pos() else { return };
            let Some(slot) = self.slot_at(at, rects) else { return };
            self.playing = false;
            let r = rects[slot].unwrap();
            let (size, p) = (dims(r), local(r, self.unflip(rects, slot, at)));
            let selected = self.basis_on(slot);
            match (self.basis_at(slot, size, p), selected) {
                (Some(k), _) if Some(k) != selected => {
                    self.layers.basis_sel = Some(k);
                    self.layers.active = Some(k.0);
                    self.layers.basis_last = self.basis_ref(k).copied();
                }
                (Some(_), _) => {}
                // A click past the rings is done with it.
                (None, Some(k)) => {
                    let near = self.basis_ref(k).is_some_and(|b| dist(b.project([0.0; 3], size), p) <= ring_radius(b, size) * 1.3);
                    if !near {
                        self.layers.basis_sel = None;
                    }
                }
                (None, None) => {
                    self.place_basis(slot, [p[0] / size[0], p[1] / size[1]]);
                }
            }
        }
    }

    /// Puts a basis at `at` on the frame on screen, turned and sized as the last one was.
    fn place_basis(&mut self, slot: usize, at: [f32; 2]) -> Option<(u64, usize)> {
        let frame = self.slots[slot].frame_no()?;
        let system = self.settings.basis_system;
        let mut b = self.layers.basis_last.unwrap_or_else(|| Basis::new(at, system));
        b.convert(system);
        b.center([16.0, 9.0]);
        b.at = at.map(|v| v.clamp(0.0, 1.0));
        let target = self.target_layer(slot, frame);
        self.layers.checkpoint();
        let id = self.resolve_target(slot, target)?;
        let width = SIZES[self.layers.size] / 1080.0;
        let l = self.layers.list.iter_mut().find(|l| l.id == id)?;
        l.marks.push(Mark::of_basis(b, width));
        let key = (id, l.marks.len() - 1);
        self.layers.active = Some(id);
        self.layers.basis_sel = Some(key);
        self.layers.basis_last = Some(b);
        Some(key)
    }

    /// The basis picked, on whichever video it is.
    fn basis_picked(&self) -> Option<(u64, usize)> {
        if !self.layers.open || self.layers.tool != Tool::Basis {
            return None;
        }
        self.basis_on(0).or_else(|| self.basis_on(1))
    }

    fn change_basis(&mut self, f: impl FnOnce(&mut Mark)) {
        let Some(key) = self.basis_picked() else { return };
        self.layers.checkpoint();
        if let Some(m) = self.basis_mark(key) {
            f(m);
            self.layers.basis_last = m.basis;
        }
    }

    /// The line width picked: also for the basis being worked on.
    pub(super) fn restyle_basis(&mut self, size: usize) {
        self.change_basis(|m| m.width = SIZES[size] / 1080.0);
    }

    /// Turned as a new one; with `all`, its box and lines as of a new one too. It stays where it
    /// is, with the same program's axes. The next one is placed like that as well.
    pub(super) fn reset_basis(&mut self, all: bool) {
        let fresh = |b: &mut Basis| {
            let new = Basis::new(b.at, b.system);
            *b = if all { new } else { Basis { axes: new.axes, ..*b } };
        };
        if all {
            self.layers.size = DEFAULT_SIZE;
        }
        if let Some(b) = &mut self.layers.basis_last {
            fresh(b);
        }
        self.change_basis(|m| {
            if let Some(b) = &mut m.basis {
                fresh(b);
            }
            if all {
                m.width = SIZES[DEFAULT_SIZE] / 1080.0;
            }
        });
    }

    /// The program whose axes the basis being worked on has, else those of the next one.
    pub(super) fn basis_system(&self) -> System {
        self.basis_picked().and_then(|k| self.basis_ref(k)).map_or(self.settings.basis_system, |b| b.system)
    }

    pub(super) fn set_basis_system(&mut self, system: System) {
        if self.settings.basis_system != system {
            self.settings.basis_system = system;
            self.settings.save();
        }
        if self.basis_picked().is_some() && self.basis_system() != system {
            self.change_basis(|m| {
                if let Some(b) = &mut m.basis {
                    b.convert(system);
                }
            });
        }
    }

    /// Removes the basis being worked on; false when there is none.
    pub(super) fn delete_basis(&mut self) -> bool {
        let Some(key) = self.basis_picked() else { return false };
        self.layers.checkpoint();
        if let Some(l) = self.layers.list.iter_mut().find(|l| l.id == key.0) {
            l.marks.remove(key.1);
        }
        self.layers.basis_sel = None;
        self.layers.basis_drag = None;
        true
    }

    /// The rings and handles of the basis being worked on, over the video in `rect`.
    pub(super) fn paint_basis_handles(&self, p: &Painter, rect: Rect, idx: usize) {
        if self.playing || self.basis_picked().is_none() {
            return;
        }
        let Some(b) = self.basis_on(idx).and_then(|k| self.basis_ref(k)) else { return };
        let size = [rect.width(), rect.height()];
        let flip = self.view.look.flip;
        let at = |q: [f32; 2]| {
            let q = pos2(rect.left() + q[0], rect.top() + q[1]);
            if flip { mirror(rect, q) } else { q }
        };
        let drag = self.layers.basis_drag.as_ref().filter(|d| d.slot == idx);
        let hot = drag.map(|d| d.handle).or(self.layers.basis_hover);
        let color = |i: usize| COLORS.get(i).map_or(Color32::from_gray(225), |c| Color32::from_rgb(c[0], c[1], c[2]));

        for i in 0..4 {
            // While a ring turns, the others are out of the way.
            if drag.is_some_and(|d| d.handle != Handle::Ring(i)) {
                continue;
            }
            let on = hot == Some(Handle::Ring(i));
            let points = ring(b, i, size);
            let w = if on { 3.4 } else { 2.0 };
            for near in [false, true] {
                let c = if near { color(i) } else { color(i).gamma_multiply(if on { 0.55 } else { 0.28 }) };
                // Each stretch of the ring in one piece: see-through lines do not add up at joints.
                let mut runs: Vec<Vec<Pos2>> = Vec::new();
                let mut open = false;
                for s in points.windows(2) {
                    let here = (s[0].1 + s[1].1 >= -1e-4) == near;
                    if here && !open {
                        runs.push(vec![at(s[0].0)]);
                    }
                    if let (true, Some(run)) = (here, runs.last_mut()) {
                        run.push(at(s[1].0));
                    }
                    open = here;
                }
                if near {
                    p.extend(runs.iter().map(|r| Shape::line(r.clone(), Stroke::new(w + 1.6, Color32::from_black_alpha(90)))));
                }
                p.extend(runs.into_iter().map(|r| Shape::line(r, Stroke::new(w, c))));
            }
        }
        if drag.is_none_or(|d| matches!(d.handle, Handle::Side(..) | Handle::Size)) {
            for n in 0..6 {
                let (i, max) = (n / 2, n % 2 == 1);
                if !side_shown(b, i, max, size) {
                    continue;
                }
                let on = hot == Some(Handle::Side(i, max));
                let q = Rect::from_center_size(at(b.side_at(i, max, size)), egui::Vec2::splat(if on { 10.0 } else { 7.0 }));
                let a = if on || b.side_seen(i, max) { 1.0 } else { 0.5 };
                p.rect_filled(q.expand(1.2), 2.5, Color32::from_black_alpha((170.0 * a) as u8));
                p.rect_filled(q, 2.0, if on { Color32::WHITE } else { color(i).gamma_multiply(a) });
            }
        }
        if let Some(Handle::Tip(i)) = hot {
            p.circle_stroke(at(b.tip(i, size)), 8.0, Stroke::new(2.0, Color32::WHITE));
        }
        if hot == Some(Handle::Move) {
            p.circle_stroke(at(b.project([0.0; 3], size)), 9.0, Stroke::new(2.0, Color32::WHITE));
        }
        // What each axis is in that program, past its letter; out of the way while it is turned.
        if drag.is_none() {
            let c = at(b.project([0.0; 3], size));
            for (i, word) in b.system.directions(self.tr().basis_axis_words).into_iter().enumerate() {
                let tip = at(b.tip(i, size));
                let d = tip - c;
                let out = if d.length() > 8.0 { d.normalized() } else { vec2(0.7, -0.7) };
                let g = p.layout_no_wrap(word.to_owned(), semibold(10.5), color(i));
                let half = (g.size() + vec2(8.0, 2.0)) / 2.0;
                // Past the letter, by the box' own reach in that direction.
                let reach = (size[1] * 0.0072).max(3.4) * 4.0 + half.x * out.x.abs() + half.y * out.y.abs();
                let r = Rect::from_center_size(tip + out * reach, half * 2.0);
                p.rect_filled(r, 5.0, Color32::from_black_alpha(165));
                p.galley(r.center() - g.size() / 2.0, g, color(i));
            }
        }
        // How far it is turned, next to the pointer.
        if let Some(d) = drag {
            if let Handle::Ring(i) = d.handle {
                // By the rule of the hand the system is of.
                let sign = if i < 3 && b.is_left() { -1.0 } else { 1.0 };
                let deg = (d.angle * sign).to_degrees().round() + 0.0;
                let text = format!("{}{deg:+.0}°", NAMES.get(i).map(|n| format!("{n} ")).unwrap_or_default());
                let g = p.layout_no_wrap(text, semibold(14.0), color(i));
                let r = Rect::from_min_size(at(d.last) + vec2(16.0, -30.0), g.size() + vec2(14.0, 8.0));
                p.rect_filled(r, 6.0, Color32::from_black_alpha(200));
                p.galley(r.min + vec2(7.0, 4.0), g, color(i));
            }
        }
    }
}

/// The basis with what is grabbed pulled to `p`.
fn drag(d: &mut BasisDrag, now: Basis, size: [f32; 2], p: [f32; 2], shift: bool) -> Basis {
    let h = size[1];
    let from = std::mem::replace(&mut d.last, p);
    let moved = [p[0] - d.grab[0], p[1] - d.grab[1]];
    let mut b = d.start;
    match d.handle {
        Handle::Move => {
            b.at = [0, 1].map(|k| (b.at[k] + moved[k] / size[k]).clamp(0.0, 1.0));
        }
        Handle::Tip(i) => {
            let (c, tip) = (b.project([0.0; 3], size), b.tip(i, size));
            let to = b.tip_at(i, [tip[0] + moved[0] - c[0], tip[1] + moved[1] - c[1]], h, b.axes[i][2] >= 0.0);
            b.aim(i, to);
        }
        Handle::Side(i, max) => {
            // Along the axis as it is seen; not too fast when it looks at the viewer.
            let along = [b.axes[i][0] * h, -b.axes[i][1] * h];
            let len2 = (along[0] * along[0] + along[1] * along[1]).max(0.1 * h * h);
            let other = b.side_at(i, !max, size);
            b.stretch(i, max, (moved[0] * along[0] + moved[1] * along[1]) / len2, shift);
            if !shift {
                // The origin stays in the middle, the opposite side where it is.
                b.center(size);
                let now = b.side_at(i, !max, size);
                b.at = [0, 1].map(|k| b.at[k] + (other[k] - now[k]) / size[k]);
            }
        }
        Handle::Ring(i) => {
            d.angle += ring_turn(&d.start, i, size, d.grab, from, p);
            let angle = if shift { (d.angle / SNAP).round() * SNAP } else { d.angle };
            b.rotate(ring_axis(&d.start, i), angle);
        }
        Handle::Free => {
            b = now;
            let (dx, dy) = (p[0] - from[0], from[1] - p[1]);
            let len = (dx * dx + dy * dy).sqrt();
            if len > 0.0 {
                b.rotate([-dy / len, dx / len, 0.0], len / ring_radius(&d.start, size));
            }
        }
        Handle::Size => b.resize(dist(d.grab, p) / h),
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: [f32; 2] = [1280.0, 720.0];

    fn grab(b: &Basis, handle: Handle, p: [f32; 2]) -> BasisDrag {
        BasisDrag { handle, slot: 0, start: *b, grab: p, last: p, angle: 0.0 }
    }

    #[test]
    fn a_ring_turns_around_its_axis_after_the_pointer() {
        let b = Basis::new([0.5, 0.5], System::Unreal);
        for i in 0..4 {
            // From one point of the ring's near side to the next ones: it turns by as much.
            let points = ring(&b, i, SIZE);
            let start = (0..72).max_by(|&a, &c| points[a].1.total_cmp(&points[c].1)).unwrap();
            let mut d = grab(&b, Handle::Ring(i), points[start].0);
            let mut now = b;
            for n in 1..=6 {
                now = drag(&mut d, now, SIZE, points[(start + n) % 72].0, false);
            }
            assert!((d.angle.to_degrees() - 30.0).abs() < 2.0, "ring {i}: {}", d.angle.to_degrees());
            if i < 3 {
                let kept: f32 = (0..3).map(|k| now.axes[i][k] * b.axes[i][k]).sum();
                assert!(kept > 0.9999, "axis {i} moved");
            }
            // With Shift: in steps.
            let now = drag(&mut d, now, SIZE, points[(start + 7) % 72].0, true);
            let mut want = b;
            want.rotate(ring_axis(&b, i), 2.0 * SNAP);
            assert!((0..9).all(|k| (now.axes[k / 3][k % 3] - want.axes[k / 3][k % 3]).abs() < 1e-3), "ring {i}");
        }
    }

    #[test]
    fn a_ring_seen_from_its_edge_turns_too() {
        // Z straight up: its ring is a line across.
        let b = Basis { axes: [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]], ..Basis::new([0.5, 0.5], System::Unreal) };
        let c = b.project([0.0; 3], SIZE);
        let mut d = grab(&b, Handle::Ring(2), c);
        let now = drag(&mut d, b, SIZE, [c[0] + ring_radius(&b, SIZE) * 0.5, c[1]], false);
        assert!((d.angle.abs() - 0.5).abs() < 0.06, "{}", d.angle);
        // What was near goes with the pointer, to the right.
        assert!(now.axes[1][0] > 0.4, "{:?}", now.axes);
    }

    #[test]
    fn every_handle_is_found_and_does_its_part() {
        let b = Basis::new([0.4, 0.6], System::Unreal);
        let c = b.project([0.0; 3], SIZE);
        assert_eq!(handle_at(&b, SIZE, c), Handle::Move);
        for i in 0..3 {
            assert_eq!(handle_at(&b, SIZE, b.tip(i, SIZE)), Handle::Tip(i));
            // Of a small box only the sides seen can be taken: more of it is there to move it by.
            for max in [false, true] {
                let at = handle_at(&b, SIZE, b.side_at(i, max, SIZE));
                assert_eq!(at, if b.side_seen(i, max) { Handle::Side(i, max) } else { Handle::Move });
            }
            // And the whole ring outside of it.
            assert!(ring(&b, i, SIZE).iter().any(|q| handle_at(&b, SIZE, q.0) == Handle::Ring(i)));
        }
        // Between the origin, the squares and the edges: the box itself.
        let q = b.project([0.045, 0.07, -0.045], SIZE);
        assert_eq!(handle_at(&b, SIZE, q), Handle::Move);
        assert_eq!(handle_at(&b, SIZE, [c[0] + ring_radius(&b, SIZE) * 1.16, c[1]]), Handle::Ring(3));
        // Larger than the rings can get: they are taken over it.
        let big = Basis { min: [-0.6; 3], max: [0.6; 3], ..b };
        assert!((0..4).all(|i| ring(&big, i, SIZE).iter().any(|q| handle_at(&big, SIZE, q.0) == Handle::Ring(i))));
        assert_eq!(handle_at(&b, SIZE, [c[0] + 300.0, c[1]]), Handle::Free);

        let moved = drag(&mut grab(&b, Handle::Move, c), b, SIZE, [c[0] + 128.0, c[1] - 72.0], false);
        assert!((moved.at[0] - 0.5).abs() < 1e-5 && (moved.at[1] - 0.5).abs() < 1e-5 && moved.axes == b.axes);
        // A side of the box goes about as far as the pointer along its axis.
        let q = b.side_at(0, true, SIZE);
        let to = [q[0] + b.axes[0][0] * 100.0, q[1] - b.axes[0][1] * 100.0];
        let longer = drag(&mut grab(&b, Handle::Side(0, true), q), b, SIZE, to, false);
        assert!(longer.max[0] > b.max[0] + 0.05 && (longer.max[1] - b.max[1]).abs() < 0.01, "{longer:?}");
        // The origin is in its middle again, the other end has not moved.
        assert!((0..3).all(|i| longer.min[i] == -longer.max[i]) && longer.at[0] > b.at[0] + 0.02, "{longer:?}");
        assert!(dist(longer.side_at(0, false, SIZE), b.side_at(0, false, SIZE)) < 0.5);
        assert!(dist(longer.side_at(0, true, SIZE), to) < 12.0, "{:?} {to:?}", longer.side_at(0, true, SIZE));
        let both = drag(&mut grab(&b, Handle::Side(0, true), q), b, SIZE, to, true);
        assert!(both.at == b.at && both.min[0] == -both.max[0] && both.max[0] > longer.max[0], "{both:?}");
        // Pulled to the right, the near side goes to the right.
        let turned = drag(&mut grab(&b, Handle::Free, [0.0, 0.0]), b, SIZE, [20.0, 0.0], false);
        assert!(turned.axes[0][2] < b.axes[0][2] && turned.is_left());
    }
}
