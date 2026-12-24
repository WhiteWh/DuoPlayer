//! Overlay layers in the UI: the floating tools, the list of layers under the timeline, drawing
//! on the videos, and painting the layers.

use eframe::egui::{self, Color32, CornerRadius, CursorIcon, Frame, Id, Margin, Painter, Pos2, Rect, Sense, Shape, Stroke, Ui, pos2, vec2};

use super::App;
use crate::basis::System;
use crate::i18n::fill;
use crate::layers::{Layer, Mark, Part, State, TEXT_BG_ALPHA, TEXT_PAD, TEXT_RADIUS, Tool};
use crate::project::ViewMode;
use crate::theme::*;
use crate::widgets::{self, Icon};

const PALETTE: [[u8; 4]; 7] = [
    [0xFF, 0x45, 0x3A, 0xFF],
    [0xFF, 0x9F, 0x0A, 0xFF],
    [0xFF, 0xD6, 0x0A, 0xFF],
    [0x30, 0xD1, 0x58, 0xFF],
    [0x64, 0xD2, 0xFF, 0xFF],
    [0xFF, 0xFF, 0xFF, 0xFF],
    [0x10, 0x10, 0x10, 0xFF],
];
/// Line widths, in pixels of a 1080-pixel-tall video.
pub(super) const SIZES: [f32; 5] = [4.0, 7.0, 12.0, 20.0, 32.0];
/// The one picked at first.
pub(super) const DEFAULT_SIZE: usize = 2;
/// Font sizes of text comments, in pixels of a 1080-pixel-tall video.
const TEXT_SIZES: [f32; 5] = [24.0, 32.0, 44.0, 60.0, 84.0];
const UNDO_DEPTH: usize = 100;

pub struct LayersState {
    /// Drawing mode: the tools are shown and the pointer draws on the videos.
    pub open: bool,
    /// The list of layers under the timeline is expanded.
    pub list_open: bool,
    /// Height of the visible part of the list; 0: three rows.
    pub list_height: f32,
    /// The video area, where the tools float.
    pub viewport: Rect,
    /// Where the tools are: their top right corner from the top right of the video area.
    palette_offset: egui::Vec2,
    palette_size: egui::Vec2,
    /// Where the tools are on screen (last frame).
    palette_rect: Rect,
    pub list: Vec<Layer>,
    pub next_id: u64,
    /// The layer being drawn on.
    pub active: Option<u64>,
    pub tool: Tool,
    pub color: [u8; 4],
    pub size: usize,
    pub stroke: Option<Stroke_>,
    undo: Vec<Vec<Layer>>,
    redo: Vec<Vec<Layer>>,
    /// The eraser has saved an undo step for the current drag.
    erase_saved: bool,
    /// A range handle or bar being dragged in the list.
    drag: Option<RangeDrag>,
    /// A range end being typed in.
    edit: Option<RangeEdit>,
    /// Scroll the list to this layer (just created).
    scroll_to: Option<u64>,
    /// Where the videos are on screen (this frame), and the part of the screen each one shows
    /// in (smaller than its rect when zoomed in).
    pub video_rects: [Option<Rect>; 2],
    pub video_clips: [Option<Rect>; 2],
    /// A text comment being typed.
    text_edit: Option<TextEditing>,
    /// A text comment being moved: its layer and index, and where it was grabbed.
    text_drag: Option<(u64, usize, [f32; 2])>,
    /// The text comment last placed or edited: the colour and size picked apply to it.
    text_sel: Option<(u64, usize)>,
    /// The 3D basis being worked on (layer, index), what of it is dragged or under the pointer,
    /// and the last one: the next is placed the same way.
    pub(super) basis_sel: Option<(u64, usize)>,
    pub(super) basis_drag: Option<super::basis_ui::BasisDrag>,
    pub(super) basis_hover: Option<super::basis_ui::Handle>,
    pub(super) basis_last: Option<crate::basis::Basis>,
}

struct TextEditing {
    slot: usize,
    target: Target,
    /// The comment being changed (layer, index), or None for a new one.
    existing: Option<(u64, usize)>,
    /// Top left of the box, normalised.
    pos: [f32; 2],
    text: String,
    color: [u8; 4],
    width: f32,
    focus: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Grab {
    From,
    To,
    Move,
}

struct RangeDrag {
    id: u64,
    grab: Grab,
    from: i64,
    to: i64,
    /// Timeline time where the drag started.
    t0: f64,
}

struct RangeEdit {
    id: u64,
    end: Grab,
    text: String,
    focus: bool,
}

impl Default for LayersState {
    fn default() -> Self {
        Self {
            open: false,
            list_open: true,
            list_height: 0.0,
            viewport: Rect::NOTHING,
            palette_offset: vec2(-12.0, 12.0),
            palette_size: vec2(240.0, 150.0),
            palette_rect: Rect::NOTHING,
            list: Vec::new(),
            next_id: 1,
            active: None,
            tool: Tool::Pen,
            color: PALETTE[0],
            size: DEFAULT_SIZE,
            stroke: None,
            undo: Vec::new(),
            redo: Vec::new(),
            erase_saved: false,
            drag: None,
            edit: None,
            scroll_to: None,
            video_rects: [None, None],
            video_clips: [None, None],
            text_edit: None,
            text_drag: None,
            text_sel: None,
            basis_sel: None,
            basis_drag: None,
            basis_hover: None,
            basis_last: None,
        }
    }
}

/// A mark being drawn.
pub struct Stroke_ {
    slot: usize,
    target: Target,
    mark: Mark,
}

pub(super) enum Target {
    Layer(u64),
    New { from: i64, to: i64 },
}

impl LayersState {
    /// No layers, the same tools.
    pub fn fresh(&self) -> Self {
        Self {
            open: self.open,
            list_open: self.list_open,
            list_height: self.list_height,
            viewport: self.viewport,
            palette_offset: self.palette_offset,
            palette_size: self.palette_size,
            tool: self.tool,
            color: self.color,
            size: self.size,
            basis_last: self.basis_last,
            ..Self::default()
        }
    }

    /// Saves the layers for undo, before a change.
    pub(super) fn checkpoint(&mut self) {
        self.undo.push(self.list.clone());
        if self.undo.len() > UNDO_DEPTH {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    fn get(&self, id: u64) -> Option<&Layer> {
        self.list.iter().find(|l| l.id == id)
    }

    /// Forgets undo and the layer being worked on: the layers on screen were swapped for
    /// others (another version).
    pub(super) fn forget_history(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.active = None;
        self.stroke = None;
        self.drag = None;
        self.edit = None;
        self.text_edit = None;
        self.text_drag = None;
        self.text_sel = None;
        self.basis_sel = None;
        self.basis_drag = None;
    }
}

fn color32(c: [u8; 4]) -> Color32 {
    Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3])
}

/// Paints `mark` for a video drawn in `rect`.
/// The box of a text comment on a video drawn at `rect`, and its laid-out text.
fn text_box(p: &Painter, rect: Rect, mark: &Mark) -> (Rect, std::sync::Arc<egui::Galley>) {
    let font = mark.font_px(rect.height());
    let g = p.layout(mark.text.clone(), regular(font), color32(mark.color), mark.wrap_px(rect.width(), rect.height()));
    let at = mark.points.first().copied().unwrap_or([0.0, 0.0]);
    let pad = vec2(font * TEXT_PAD[0], font * TEXT_PAD[1]);
    let size = g.size() + 2.0 * pad;
    // Near the right edge the box moves left to stay in the picture.
    let x = (at[0] * rect.width()).min(rect.width() - size.x).max(0.0);
    let min = rect.min + vec2(x, at[1] * rect.height());
    (Rect::from_min_size(min, size), g)
}

/// `p` mirrored left to right inside `rect`: from the screen of a mirrored view to the frame,
/// and back.
pub(super) fn mirror(rect: Rect, p: Pos2) -> Pos2 {
    pos2(rect.left() + rect.right() - p.x, p.y)
}

fn mirror_box(rect: Rect, b: Rect) -> Rect {
    Rect::from_min_max(pos2(rect.left() + rect.right() - b.right(), b.top()), pos2(rect.left() + rect.right() - b.left(), b.bottom()))
}

/// A text comment stays readable in a mirrored view: its box moves, the letters do not turn.
fn paint_text(p: &Painter, rect: Rect, mark: &Mark, selected: bool, flip: bool) {
    let font = mark.font_px(rect.height());
    let (r, g) = text_box(p, rect, mark);
    let r = if flip { mirror_box(rect, r) } else { r };
    p.rect_filled(r, font * TEXT_RADIUS, Color32::from_black_alpha(TEXT_BG_ALPHA));
    p.galley(r.min + vec2(font * TEXT_PAD[0], font * TEXT_PAD[1]), g, color32(mark.color));
    if selected {
        p.rect_stroke(r.expand(2.0), font * TEXT_RADIUS + 2.0, Stroke::new(1.0, Color32::from_white_alpha(150)), egui::StrokeKind::Outside);
    }
}

fn paint_mark(p: &Painter, rect: Rect, mark: &Mark, flip: bool) {
    for part in mark.parts([rect.width(), rect.height()]) {
        paint_part(p, rect, &part, flip);
    }
}

fn paint_part(p: &Painter, rect: Rect, part: &Part, flip: bool) {
    let color = color32(part.color);
    let w = part.width;
    for path in &part.paths {
        let x = |q: f32| match part.letter {
            // Where it is in the mirror, readable.
            Some(mid) if flip => rect.right() - mid + (q - mid),
            _ if flip => rect.right() - q,
            _ => rect.left() + q,
        };
        let pts: Vec<Pos2> = path.points.iter().map(|q| pos2(x(q[0]), rect.top() + q[1])).collect();
        match pts.len() {
            0 => {}
            _ if part.fill => {
                p.add(Shape::convex_polygon(pts, color, Stroke::NONE));
            }
            1 => {
                p.circle_filled(pts[0], w / 2.0, color);
            }
            _ if path.closed => {
                p.add(Shape::closed_line(pts, Stroke::new(w, color)));
            }
            _ => {
                // Round caps and joins, like the exported video.
                if w > 3.0 {
                    for q in &pts {
                        p.circle_filled(*q, w / 2.0, color);
                    }
                }
                p.add(Shape::line(pts, Stroke::new(w, color)));
            }
        }
    }
}

impl App {
    pub(super) fn undo(&mut self) {
        let l = &mut self.layers;
        if let Some(prev) = l.undo.pop() {
            l.redo.push(std::mem::replace(&mut l.list, prev));
            l.stroke = None;
            l.text_sel = None;
        }
    }

    pub(super) fn redo(&mut self) {
        let l = &mut self.layers;
        if let Some(next) = l.redo.pop() {
            l.undo.push(std::mem::replace(&mut l.list, next));
            l.stroke = None;
            l.text_sel = None;
        }
    }

    /// Paints the layers of video `idx` shown on its current frame, and a mark being drawn;
    /// only inside `clip`.
    pub(super) fn paint_layers(&self, ui: &Ui, rect: Rect, idx: usize, clip: Rect) {
        let Some(frame) = self.slots[idx].frame_no() else { return };
        let p = ui.painter_at(rect.intersect(clip));
        let flip = self.view.look.flip;
        let editing = self.layers.text_edit.as_ref().and_then(|e| e.existing);
        let selected = self.layers.text_sel.filter(|_| self.layers.open && self.layers.tool == Tool::Text);
        for layer in self.layers.list.iter().filter(|l| l.slot == idx && l.shown_at(frame)) {
            // Lines first, the layer's text on top (as exported).
            for mark in layer.marks.iter().filter(|m| m.tool != Tool::Text) {
                paint_mark(&p, rect, mark, flip);
            }
            for (i, mark) in layer.marks.iter().enumerate().filter(|(_, m)| m.tool == Tool::Text) {
                if editing != Some((layer.id, i)) {
                    paint_text(&p, rect, mark, selected == Some((layer.id, i)), flip);
                }
            }
        }
        if let Some(s) = self.layers.stroke.as_ref().filter(|s| s.slot == idx) {
            paint_mark(&p, rect, &s.mark, flip);
        }
        self.paint_basis_handles(&p, rect, idx);
    }

    /// The video drawn on at `p` (a point on screen).
    pub(super) fn slot_at(&self, p: Pos2, rects: [Option<Rect>; 2]) -> Option<usize> {
        let clips = self.layers.video_clips;
        let inside = |i: usize| rects[i].is_some_and(|r| r.contains(p)) && clips[i].is_none_or(|c| c.contains(p)) && self.slots[i].ready();
        if self.mode == ViewMode::Overlay {
            // The selected layer's video first, then the one on top.
            if let Some(slot) = self.layers.active.and_then(|id| self.layers.get(id)).map(|l| l.slot) {
                if inside(slot) {
                    return Some(slot);
                }
            }
            return [1, 0].into_iter().find(|&i| inside(i));
        }
        (0..2).find(|&i| inside(i))
    }

    /// The layer a new mark on video `slot` at `frame` goes to.
    pub(super) fn target_layer(&self, slot: usize, frame: i64) -> Target {
        let l = &self.layers;
        if let Some(layer) = l.active.and_then(|id| l.get(id)).filter(|x| x.slot == slot && x.shown_at(frame)) {
            return Target::Layer(layer.id);
        }
        if let Some(layer) = l.list.iter().rev().find(|x| x.slot == slot && x.shown_at(frame)) {
            return Target::Layer(layer.id);
        }
        // On that frame alone: stretched when the remark is about more.
        Target::New { from: frame, to: frame }
    }

    /// A point on screen as a point of video `slot`'s picture, when the view is mirrored.
    pub(super) fn unflip(&self, rects: [Option<Rect>; 2], slot: usize, p: Pos2) -> Pos2 {
        match rects[slot] {
            Some(r) if self.view.look.flip => mirror(r, p),
            _ => p,
        }
    }

    /// Pointer input on the videos while the layers panel is open.
    pub(super) fn draw_input(&mut self, ui: &mut Ui, area: Rect, rects: [Option<Rect>; 2]) {
        let Some(canvas) = rects.iter().flatten().copied().reduce(|a, b| a.union(b)) else { return };
        let canvas = canvas.intersect(area);
        let resp = ui.interact(canvas, Id::unique("draw-canvas"), Sense::click_and_drag());
        // The middle button moves the picture.
        if self.view.panning {
            return;
        }
        let tool = self.layers.tool;
        if tool == Tool::Text {
            self.text_input(ui, &resp, rects);
            return;
        }
        if tool == Tool::Basis {
            self.basis_input(ui, &resp, rects);
            return;
        }
        if let Some(h) = resp.hover_pos() {
            if self.slot_at(h, rects).is_some() {
                ui.ctx().set_cursor_icon(if tool == Tool::Eraser { CursorIcon::Cell } else { CursorIcon::Crosshair });
            }
        }
        let norm = |r: Rect, p: Pos2| [((p.x - r.left()) / r.width()).clamp(0.0, 1.0), ((p.y - r.top()) / r.height()).clamp(0.0, 1.0)];

        if resp.drag_started() || resp.clicked() {
            let origin = ui.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos());
            if let Some((o, slot)) = origin.and_then(|o| Some((o, self.slot_at(o, rects)?))) {
                self.playing = false;
                let o = self.unflip(rects, slot, o);
                let frame = self.slots[slot].frame_no().unwrap_or(0);
                let r = rects[slot].unwrap();
                if tool == Tool::Eraser {
                    self.layers.erase_saved = false;
                    self.erase_at(ui.painter(), slot, frame, r, o);
                } else {
                    let target = self.target_layer(slot, frame);
                    let width = SIZES[self.layers.size] / 1080.0;
                    let mark = Mark { tool, points: vec![norm(r, o)], color: self.layers.color, width, text: String::new(), basis: None };
                    self.layers.stroke = Some(Stroke_ { slot, target, mark });
                }
            }
        }
        if resp.dragged() {
            if let Some(p) = resp.interact_pointer_pos() {
                if tool == Tool::Eraser {
                    if let Some(slot) = self.slot_at(p, rects) {
                        let frame = self.slots[slot].frame_no().unwrap_or(0);
                        let p = self.unflip(rects, slot, p);
                        self.erase_at(ui.painter(), slot, frame, rects[slot].unwrap(), p);
                    }
                } else if let Some(slot) = self.layers.stroke.as_ref().map(|s| s.slot) {
                    let p = self.unflip(rects, slot, p);
                    let Some(s) = &mut self.layers.stroke else { return };
                    let r = rects[s.slot].unwrap_or(canvas);
                    let q = norm(r, p);
                    if tool == Tool::Pen {
                        let last = *s.mark.points.last().unwrap();
                        let d = vec2((q[0] - last[0]) * r.width(), (q[1] - last[1]) * r.height()).length();
                        if d >= 1.5 {
                            s.mark.points.push(q);
                        }
                    } else {
                        s.mark.points.truncate(1);
                        s.mark.points.push(q);
                    }
                }
            }
        }
        if resp.drag_stopped() || resp.clicked() {
            self.commit_stroke();
        }
    }

    fn commit_stroke(&mut self) {
        let Some(s) = self.layers.stroke.take() else { return };
        // A shape needs two distinct points; a pen click leaves a dot.
        let pts = &s.mark.points;
        let size = self.slots[s.slot].info().map_or([1.0, 1.0], |i| [i.width as f32, i.height as f32]);
        let moved = pts.len() >= 2 && {
            let (a, b) = (pts[0], pts[pts.len() - 1]);
            ((a[0] - b[0]) * size[0]).abs() + ((a[1] - b[1]) * size[1]).abs() > 2.0
        };
        if s.mark.tool != Tool::Pen && !moved {
            return;
        }
        self.layers.checkpoint();
        let Some(id) = self.resolve_target(s.slot, s.target) else { return };
        if let Some(layer) = self.layers.list.iter_mut().find(|l| l.id == id) {
            layer.marks.push(s.mark);
        }
        self.layers.active = Some(id);
    }

    /// The layer a mark goes to, created if it is a new one.
    pub(super) fn resolve_target(&mut self, slot: usize, target: Target) -> Option<u64> {
        match target {
            Target::Layer(id) => self.layers.get(id).map(|l| l.id),
            Target::New { from, to } => {
                let id = self.layers.next_id;
                self.layers.next_id += 1;
                self.layers.list.push(Layer::new(id, slot, from, to));
                self.layers.scroll_to = Some(id);
                Some(id)
            }
        }
    }

    /// The text comment of video `slot` under `p`, topmost first.
    fn text_at(&self, painter: &Painter, slot: usize, p: Pos2, rect: Rect) -> Option<(u64, usize)> {
        let frame = self.slots[slot].frame_no()?;
        self.layers.list.iter().rev().filter(|l| l.slot == slot && l.shown_at(frame)).find_map(|l| {
            l.marks
                .iter()
                .enumerate()
                .rev()
                .find(|(_, m)| m.tool == Tool::Text && text_box(painter, rect, m).0.contains(p))
                .map(|(i, _)| (l.id, i))
        })
    }

    fn text_mark_mut(&mut self, (id, i): (u64, usize)) -> Option<&mut Mark> {
        self.layers.list.iter_mut().find(|l| l.id == id)?.marks.get_mut(i).filter(|m| m.tool == Tool::Text)
    }

    /// The text tool: a click types a new comment or edits one; a drag moves one.
    fn text_input(&mut self, ui: &mut Ui, resp: &egui::Response, rects: [Option<Rect>; 2]) {
        let painter = ui.painter().clone();
        let hover = resp.hover_pos().and_then(|h| Some((h, self.slot_at(h, rects)?)));
        if let Some((h, slot)) = hover {
            let h = self.unflip(rects, slot, h);
            let on_text = self.text_at(&painter, slot, h, rects[slot].unwrap()).is_some();
            ui.ctx().set_cursor_icon(if self.layers.text_drag.is_some() {
                CursorIcon::Grabbing
            } else if on_text {
                CursorIcon::Move
            } else {
                CursorIcon::Text
            });
        }
        if resp.drag_started() {
            let origin = ui.input(|i| i.pointer.press_origin());
            if let Some((o, slot)) = origin.and_then(|o| Some((o, self.slot_at(o, rects)?))) {
                let r = rects[slot].unwrap();
                let o = self.unflip(rects, slot, o);
                if let Some(key) = self.text_at(&painter, slot, o, r) {
                    self.commit_text();
                    self.layers.checkpoint();
                    let at = self.text_mark_mut(key).map(|m| m.points[0]).unwrap_or_default();
                    let grab = [(o.x - r.left()) / r.width() - at[0], (o.y - r.top()) / r.height() - at[1]];
                    self.layers.text_drag = Some((key.0, key.1, grab));
                    self.layers.text_sel = Some(key);
                    self.layers.active = Some(key.0);
                    self.playing = false;
                }
            }
        }
        if let (Some((id, i, grab)), Some(p)) = (self.layers.text_drag, resp.interact_pointer_pos()) {
            let slot = self.layers.get(id).map(|l| l.slot);
            if let Some((slot, r)) = slot.and_then(|s| Some((s, rects[s]?))) {
                let p = self.unflip(rects, slot, p);
                let at = [((p.x - r.left()) / r.width() - grab[0]).clamp(0.0, 0.98), ((p.y - r.top()) / r.height() - grab[1]).clamp(0.0, 0.98)];
                if let Some(m) = self.text_mark_mut((id, i)) {
                    m.points[0] = at;
                }
            }
        }
        if resp.drag_stopped() {
            self.layers.text_drag = None;
        }
        if !resp.clicked() {
            return;
        }
        // A click while typing only finishes the comment.
        if self.layers.text_edit.is_some() {
            self.commit_text();
            return;
        }
        let Some(p) = resp.interact_pointer_pos() else { return };
        let Some(slot) = self.slot_at(p, rects) else { return };
        let r = rects[slot].unwrap();
        let p = self.unflip(rects, slot, p);
        self.playing = false;
        if let Some(key) = self.text_at(&painter, slot, p, r) {
            let Some(m) = self.text_mark_mut(key) else { return };
            let (pos, text, color, width) = (m.points[0], m.text.clone(), m.color, m.width);
            self.layers.text_edit = Some(TextEditing { slot, target: Target::Layer(key.0), existing: Some(key), pos, text, color, width, focus: true });
            self.layers.text_sel = Some(key);
            return;
        }
        let frame = self.slots[slot].frame_no().unwrap_or(0);
        let target = self.target_layer(slot, frame);
        let width = TEXT_SIZES[self.layers.size] / 1080.0;
        let font = width * r.height();
        // The caret where the click was.
        let at = p - vec2(font * TEXT_PAD[0], font * (TEXT_PAD[1] + 0.6));
        let pos = [((at.x - r.left()) / r.width()).clamp(0.0, 0.98), ((at.y - r.top()) / r.height()).clamp(0.0, 0.98)];
        self.layers.text_edit =
            Some(TextEditing { slot, target, existing: None, pos, text: String::new(), color: self.layers.color, width, focus: true });
    }

    /// Ends typing: keeps the comment, or removes it when it was emptied.
    pub(super) fn commit_text(&mut self) {
        let Some(e) = self.layers.text_edit.take() else { return };
        let text = e.text.trim_end().to_owned();
        let empty = text.trim().is_empty();
        match e.existing {
            Some(key) => {
                let Some(m) = self.text_mark_mut(key) else { return };
                if !empty && m.text == text && m.color == e.color && m.width == e.width {
                    return;
                }
                self.layers.checkpoint();
                if empty {
                    if let Some(l) = self.layers.list.iter_mut().find(|l| l.id == key.0) {
                        l.marks.remove(key.1);
                    }
                    self.layers.text_sel = None;
                } else if let Some(m) = self.text_mark_mut(key) {
                    (m.text, m.color, m.width) = (text, e.color, e.width);
                }
            }
            None if empty => {}
            None => {
                self.layers.checkpoint();
                let Some(id) = self.resolve_target(e.slot, e.target) else { return };
                let Some(l) = self.layers.list.iter_mut().find(|l| l.id == id) else { return };
                l.marks.push(Mark { tool: Tool::Text, points: vec![e.pos], color: e.color, width: e.width, text, basis: None });
                self.layers.text_sel = Some((id, l.marks.len() - 1));
                self.layers.active = Some(id);
            }
        }
    }

    /// The box a comment is typed in, where it will be on the video.
    pub(super) fn text_editor(&mut self, ctx: &egui::Context) {
        if self.layers.text_edit.is_none() {
            return;
        }
        if !self.layers.open || self.layers.tool != Tool::Text {
            self.commit_text();
            return;
        }
        let rect = self.layers.text_edit.as_ref().and_then(|e| self.layers.video_rects[e.slot]);
        let Some(rect) = rect else {
            self.commit_text();
            return;
        };
        let (mut commit, mut cancel) = (false, false);
        let palette = self.layers.palette_rect;
        let e = self.layers.text_edit.as_mut().unwrap();
        let font = e.width * rect.height();
        let pad = vec2(font * TEXT_PAD[0], font * TEXT_PAD[1]);
        // As the comment will be drawn: moved left when it would run past the right edge.
        let box_w = {
            let wrap = crate::layers::text_wrap(e.pos[0], rect.width(), font);
            ctx.fonts_mut(|f| f.layout(e.text.clone(), regular(font), TEXT, wrap)).size().x + font * 0.8 + 2.0 * pad.x
        };
        let x = (e.pos[0] * rect.width()).min(rect.width() - box_w).max(0.0);
        let pos = rect.min + vec2(x, e.pos[1] * rect.height());
        // Mirrored view: the box grows to the left from the mirrored corner, as it is drawn.
        let (pos, pivot) = if self.view.look.flip { (mirror(rect, pos), egui::Align2::RIGHT_TOP) } else { (pos, egui::Align2::LEFT_TOP) };
        egui::Area::new(Id::unique("text-comment-edit")).fixed_pos(pos).pivot(pivot).order(egui::Order::Foreground).show(ctx, |ui| {
            // Enter finishes, Shift+Enter starts a new line.
            if ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift) {
                ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
                commit = true;
            }
            cancel = ui.input(|i| i.key_pressed(egui::Key::Escape));
            // As wide as the text and a bit for the caret, wrapping where the comment will.
            let margin = Margin::symmetric(pad.x.round().clamp(0.0, 120.0) as i8, pad.y.round().clamp(0.0, 120.0) as i8);
            let wrap = crate::layers::text_wrap(e.pos[0], rect.width(), font);
            let text_w = ui.painter().layout(e.text.clone(), regular(font), TEXT, wrap).size().x;
            let width = text_w.min(wrap) + font * 0.8 + margin.sum().x;
            ui.set_max_width(width);
            let color = color32(e.color);
            let mut layouter = |ui: &Ui, text: &dyn egui::TextBuffer, _wrap: f32| {
                ui.painter().layout_job(egui::text::LayoutJob::simple(text.as_str().to_owned(), regular(font), color, wrap))
            };
            let bg = ui.painter().add(Shape::Noop);
            let resp = ui.add(
                egui::TextEdit::multiline(&mut e.text)
                    .font(regular(font))
                    .text_color(color)
                    .frame(Frame::new())
                    .margin(margin)
                    .desired_rows(1)
                    .desired_width(width)
                    .layouter(&mut layouter),
            );
            ui.painter().set(bg, Shape::rect_filled(resp.rect, font * TEXT_RADIUS, Color32::from_black_alpha(TEXT_BG_ALPHA)));
            ui.painter().rect_stroke(resp.rect.expand(2.0), font * TEXT_RADIUS + 2.0, Stroke::new(1.0, Color32::from_white_alpha(170)), egui::StrokeKind::Outside);
            if e.focus {
                resp.request_focus();
                e.focus = false;
            } else if resp.lost_focus() {
                // Picking a colour or a size keeps typing.
                let on_tools = ui.input(|i| i.pointer.interact_pos()).is_some_and(|p| palette.contains(p));
                if on_tools {
                    e.focus = true;
                } else {
                    commit = true;
                }
            }
        });
        if cancel {
            self.layers.text_edit = None;
        } else if commit {
            self.commit_text();
        }
    }

    /// The colour or size picked: also for the comment being typed or the one last placed.
    fn restyle_text(&mut self, color: Option<[u8; 4]>, size: Option<usize>) {
        if self.layers.tool != Tool::Text {
            return;
        }
        let width = size.map(|i| TEXT_SIZES[i] / 1080.0);
        if let Some(e) = &mut self.layers.text_edit {
            e.color = color.unwrap_or(e.color);
            e.width = width.unwrap_or(e.width);
            e.focus = true;
            return;
        }
        let Some(key) = self.layers.text_sel else { return };
        if self.text_mark_mut(key).is_none() {
            return;
        }
        self.layers.checkpoint();
        if let Some(m) = self.text_mark_mut(key) {
            m.color = color.unwrap_or(m.color);
            m.width = width.unwrap_or(m.width);
        }
    }

    /// Removes the marks under `p` on the layers of video `slot` shown at `frame`.
    fn erase_at(&mut self, painter: &Painter, slot: usize, frame: i64, rect: Rect, p: Pos2) {
        let local = [p.x - rect.left(), p.y - rect.top()];
        let size = [rect.width(), rect.height()];
        let hit = |m: &Mark| if m.tool == Tool::Text { text_box(painter, rect, m).0.expand(4.0).contains(p) } else { m.hit(size, local, 4.0) };
        let any = self.layers.list.iter().filter(|l| l.slot == slot && l.shown_at(frame)).any(|l| l.marks.iter().any(hit));
        if !any {
            return;
        }
        if !self.layers.erase_saved {
            self.layers.checkpoint();
            self.layers.erase_saved = true;
        }
        for l in self.layers.list.iter_mut().filter(|l| l.slot == slot && l.shown_at(frame)) {
            l.marks.retain(|m| !hit(m));
        }
    }
}

// ---------------------------------------------------------------------------
// Floating tools and the list of layers under the timeline
// ---------------------------------------------------------------------------

const ROW_H: f32 = 26.0;
const DEFAULT_ROWS: f32 = 3.0;

/// A typed range end: a frame number, or a time in the video (`m:ss.mmm`).
fn parse_frame(text: &str, info: &crate::decoder::VideoInfo) -> Option<i64> {
    let text = text.trim();
    if let Ok(n) = text.parse::<i64>() {
        return Some(n);
    }
    let t = crate::widgets::parse_time(text)?;
    Some(((t - info.first_pts) / info.frame_dur() + 1e-6).floor().max(0.0) as i64)
}

/// A small frameless icon button at `rect`.
fn mini_button(ui: &mut Ui, rect: Rect, salt: impl std::hash::Hash + std::fmt::Debug, icon: Icon, tip: &str) -> bool {
    let resp = ui.interact(rect, Id::unique(salt), Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, 5.0, FIELD_HOVER);
    }
    widgets::paint_icon(p, rect.center(), 6.0, icon, if resp.hovered() { TEXT } else { TEXT_DIM });
    resp.on_hover_text(tip).on_hover_cursor(CursorIcon::PointingHand).clicked()
}

enum RowAction {
    Range(i64, i64),
    Visible(bool),
    Clear,
    Delete,
    State(State),
}

/// Where a remark is: a ring (to fix), a blue ring with a dot (fixed, to check), a green tick
/// (accepted). A click accepts it, or opens it again.
fn state_button(ui: &mut Ui, rect: Rect, layer: &Layer, tr: &crate::i18n::Tr, replies: &[String]) -> Option<State> {
    let resp = ui.interact(rect, Id::unique(("layer-state", layer.id)), Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, 5.0, FIELD_HOVER);
    }
    let c = rect.center();
    match layer.state {
        State::Open => {
            p.circle_stroke(c, 5.5, Stroke::new(1.4, if resp.hovered() { TEXT } else { TEXT_DIM }));
        }
        State::Fixed => {
            p.circle_stroke(c, 5.5, Stroke::new(1.6, ACCENT));
            p.circle_filled(c, 2.6, ACCENT);
        }
        State::Accepted => {
            p.add(Shape::line(vec![c + vec2(-5.0, 0.0), c + vec2(-1.5, 3.5), c + vec2(5.0, -4.0)], Stroke::new(2.0, SUCCESS)));
        }
    }
    let who = layer.replies.iter().rev().find(|r| !r.author.is_empty()).map_or("agent", |r| r.author.as_str());
    let mut tip = match layer.state {
        State::Open => tr.state_open_tip.to_owned(),
        State::Fixed => fill(tr.state_fixed_tip, &[&who]),
        State::Accepted => tr.state_accepted_tip.to_owned(),
    };
    if !replies.is_empty() {
        tip = format!("{tip}\n\n{}", replies.join("\n"));
    }
    let clicked = resp.on_hover_text(tip).on_hover_cursor(CursorIcon::PointingHand).clicked();
    clicked.then_some(if layer.state == State::Accepted { State::Open } else { State::Accepted })
}

impl App {
    /// The drawing tools, floating over the videos (top right at first; drag to move).
    pub(super) fn draw_palette(&mut self, ctx: &egui::Context) {
        let view = self.layers.viewport;
        if !self.layers.open || !view.is_positive() {
            return;
        }
        // Kept at the same place from the top right of the videos, and inside them.
        let size = self.layers.palette_size;
        let clamp = |p: Pos2| pos2(p.x.max(view.left() + size.x).min(view.right()), p.y.min(view.bottom() - size.y).max(view.top()));
        let pos = clamp(view.right_top() + self.layers.palette_offset);
        let area = egui::Area::new(Id::unique("draw-palette"))
            .current_pos(pos)
            .pivot(egui::Align2::RIGHT_TOP)
            .constrain(false)
            .movable(true)
            .show(ctx, |ui| {
                Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(0x18, 0x1C, 0x24, 242))
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin { left: 8, right: 8, top: 4, bottom: 8 })
                    .shadow(egui::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(110) })
                    .show(ui, |ui| self.palette_contents(ui));
            });
        let r = area.response.rect;
        self.layers.palette_size = r.size();
        self.layers.palette_rect = r;
        if area.response.dragged() || area.response.drag_stopped() {
            self.layers.palette_offset = clamp(r.right_top()) - view.right_top();
        }
    }

    fn palette_contents(&mut self, ui: &mut Ui) {
        let tr = self.tr();
        ui.spacing_mut().item_spacing = vec2(2.0, 6.0);
        let width = 8.0 * 34.0 + 7.0 * 2.0;
        // Grip, undo / redo, close.
        ui.horizontal(|ui| {
            ui.set_width(width);
            let (r, resp) = ui.allocate_exact_size(vec2(width - 3.0 * 26.0 - 6.0, 24.0), Sense::hover());
            let p = ui.painter();
            for i in 0..3 {
                for j in 0..2 {
                    let c = pos2(r.left() + 8.0 + i as f32 * 5.0, r.center().y - 2.5 + j as f32 * 5.0);
                    p.circle_filled(c, 1.3, if resp.hovered() { TEXT_DIM } else { TEXT_FAINT });
                }
            }
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::Grab);
            }
            resp.on_hover_text(tr.palette_grip);
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.add_enabled_ui(!self.layers.undo.is_empty(), |ui| {
                if widgets::icon_button(ui, Icon::Undo, 24.0, tr.undo).clicked() {
                    self.undo();
                }
            });
            ui.add_enabled_ui(!self.layers.redo.is_empty(), |ui| {
                if widgets::icon_button(ui, Icon::Redo, 24.0, tr.redo).clicked() {
                    self.redo();
                }
            });
            if widgets::icon_button(ui, Icon::Close, 24.0, tr.finish_drawing).clicked() {
                self.layers.open = false;
            }
        });
        ui.horizontal(|ui| {
            for (tool, icon, tip) in [
                (Tool::Pen, Icon::Pen, tr.tool_pen),
                (Tool::Line, Icon::Line, tr.tool_line),
                (Tool::Arrow, Icon::Arrow, tr.tool_arrow),
                (Tool::Rect, Icon::Rect, tr.tool_rect),
                (Tool::Ellipse, Icon::Ellipse, tr.tool_ellipse),
                (Tool::Basis, Icon::Basis, tr.tool_basis),
                (Tool::Text, Icon::Text, tr.tool_text),
                (Tool::Eraser, Icon::Eraser, tr.tool_eraser),
            ] {
                if widgets::icon_toggle(ui, icon, 34.0, self.layers.tool == tool, tip).clicked() {
                    self.layers.tool = tool;
                }
            }
        });
        // A basis has the colours of its axes: whose axes they are instead, and what each is there.
        if self.layers.tool == Tool::Basis {
            let now = self.basis_system();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for system in System::ALL {
                    let tip = match system {
                        System::Unreal => tr.basis_unreal,
                        System::Unity => tr.basis_unity,
                        System::Blender => tr.basis_blender,
                        System::Maya => tr.basis_maya,
                    };
                    if widgets::chip(ui, system.name(), now == system).on_hover_text(tip).clicked() {
                        self.set_basis_system(system);
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                ui.add_space(2.0);
                for (i, word) in now.directions(tr.basis_axis_words).into_iter().enumerate() {
                    let text = format!("{} {word}", crate::basis::NAMES[i]);
                    ui.label(egui::RichText::new(text).font(semibold(13.0)).color(color32(crate::basis::COLORS[i])));
                }
                let hand = if now.is_left() { tr.basis_left } else { tr.basis_right };
                ui.label(egui::RichText::new(hand).font(regular(12.0)).color(TEXT_DIM));
            });
        } else {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                for c in PALETTE {
                    let (r, resp) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
                    let p = ui.painter();
                    if self.layers.color == c {
                        p.circle_stroke(r.center(), 11.0, Stroke::new(2.0, TEXT));
                    } else if resp.hovered() {
                        p.circle_stroke(r.center(), 11.0, Stroke::new(1.0, TEXT_DIM));
                    }
                    p.circle_filled(r.center(), 8.0, color32(c));
                    p.circle_stroke(r.center(), 8.0, Stroke::new(1.0, Color32::from_white_alpha(40)));
                    if resp.on_hover_text(tr.color).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        self.layers.color = c;
                        self.restyle_text(Some(c), None);
                    }
                }
                ui.add_space(2.0);
                let mut c = color32(self.layers.color);
                if ui.color_edit_button_srgba(&mut c).on_hover_text(tr.custom_color).changed() {
                    self.layers.color = c.to_srgba_unmultiplied();
                    self.restyle_text(Some(self.layers.color), None);
                }
            });
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (i, &px) in SIZES.iter().enumerate() {
                let (r, resp) = ui.allocate_exact_size(vec2(34.0, 24.0), Sense::click());
                let p = ui.painter();
                let on = self.layers.size == i;
                if on {
                    p.rect_filled(r, 6.0, FIELD_ACTIVE);
                } else if resp.hovered() {
                    p.rect_filled(r, 6.0, FIELD_HOVER);
                }
                let fg = if on { TEXT } else { TEXT_DIM };
                if self.layers.tool == Tool::Text {
                    p.text(r.center(), egui::Align2::CENTER_CENTER, "A", regular(9.0 + i as f32 * 2.6), fg);
                } else {
                    p.circle_filled(r.center(), (px * 0.3).clamp(1.5, 9.0), fg);
                }
                if resp.on_hover_text(tr.thickness).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    self.layers.size = i;
                    self.restyle_text(None, Some(i));
                    self.restyle_basis(i);
                }
            }
            if self.layers.tool == Tool::Basis {
                ui.add_space(8.0);
                ui.spacing_mut().item_spacing.x = 4.0;
                if widgets::chip(ui, "0°", false).on_hover_text(tr.basis_reset_turn).clicked() {
                    self.reset_basis(false);
                }
                if widgets::chip(ui, tr.basis_reset, false).on_hover_text(tr.basis_reset_tip).clicked() {
                    self.reset_basis(true);
                }
            }
        });
    }

    fn add_layer(&mut self, slot: usize) {
        if self.slots[slot].info().is_none() {
            return;
        }
        let frame = self.slots[slot].frame_no().unwrap_or(0);
        self.layers.checkpoint();
        let id = self.layers.next_id;
        self.layers.next_id += 1;
        self.layers.list.push(Layer::new(id, slot, frame, frame));
        self.select_layer(id);
    }

    /// A new comment on video `slot` over frames `from..=to`, about `beat` (or none), to draw on.
    pub(super) fn add_comment_layer(&mut self, slot: usize, from: i64, to: i64, beat: &str) {
        self.layers.checkpoint();
        let id = self.layers.next_id;
        self.layers.next_id += 1;
        self.layers.list.push(Layer { beat: beat.to_owned(), ..Layer::new(id, slot, from, to) });
        self.select_layer(id);
    }

    /// Makes a comment the one drawn on, and shows it in the list.
    pub(super) fn select_layer(&mut self, id: u64) {
        self.layers.active = Some(id);
        self.layers.scroll_to = Some(id);
        self.layers.list_open = true;
    }

    fn save_list_settings(&mut self) {
        self.settings.layers_collapsed = !self.layers.list_open;
        self.settings.layer_list_height = self.layers.list_height;
        self.settings.save();
    }

    /// The layers under the timeline: a thin row per layer with its frames on the timeline's
    /// time scale. The handles at the range ends drag; double-click one to type a frame.
    pub(super) fn layer_list(&mut self, ui: &mut Ui, track: Rect) {
        // The single mode lists the layers of its video only.
        let ids: Vec<u64> = self.layers.list.iter().filter(|l| self.in_use(l.slot)).map(|l| l.id).collect();
        if (!self.layers.open && ids.is_empty()) || !self.any_ready() {
            return;
        }
        let tr = self.tr();
        let span = (track.left(), track.right());
        let n = ids.len();
        let full = (n as f32 * ROW_H).max(ROW_H);
        let max = (ui.ctx().content_rect().height() * 0.4).max(ROW_H * 2.0);
        let wanted = if self.layers.list_height > 0.0 { self.layers.list_height } else { DEFAULT_ROWS * ROW_H };
        let height = wanted.clamp(ROW_H, full.min(max));

        // The top edge resizes the list: drag up to see more rows.
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 10.0), if self.layers.list_open && n > 1 { Sense::click_and_drag() } else { Sense::hover() });
        if self.layers.list_open && n > 1 {
            let hot = resp.hovered() || resp.dragged();
            ui.painter().rect_filled(Rect::from_center_size(r.center(), vec2(40.0, 3.0)), 1.5, if hot { TEXT_DIM } else { BORDER });
            if hot {
                ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
            }
            if resp.dragged() {
                self.layers.list_height = (height - resp.drag_delta().y).clamp(ROW_H, full.min(max));
            }
            if resp.double_clicked() {
                self.layers.list_height = 0.0;
                self.save_list_settings();
            } else if resp.drag_stopped() {
                self.save_list_settings();
            }
            resp.on_hover_text(tr.resize_list);
        }

        // Header: show / hide, count, add.
        let (hr, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
        let p = ui.painter();
        let title = p.layout_no_wrap(tr.layers.to_owned(), semibold(13.0), TEXT);
        let count = p.layout_no_wrap(format!("{n}"), regular(12.0), TEXT_FAINT);
        let toggle = Rect::from_min_size(hr.min, vec2(28.0 + title.size().x + count.size().x + 10.0, hr.height()));
        let resp = ui.interact(toggle, Id::unique("layers-toggle"), Sense::click());
        let p = ui.painter();
        if resp.hovered() {
            p.rect_filled(toggle, 6.0, FIELD_HOVER);
        }
        let c = pos2(toggle.left() + 13.0, toggle.center().y);
        let chev = Stroke::new(1.5, TEXT_DIM);
        if self.layers.list_open {
            p.add(Shape::line(vec![c + vec2(-4.0, -2.0), c + vec2(0.0, 2.5), c + vec2(4.0, -2.0)], chev));
        } else {
            p.add(Shape::line(vec![c + vec2(-2.0, -4.0), c + vec2(2.5, 0.0), c + vec2(-2.0, 4.0)], chev));
        }
        let tw = title.size().x;
        p.galley(pos2(toggle.left() + 24.0, toggle.center().y - title.size().y / 2.0), title, TEXT);
        p.galley(pos2(toggle.left() + 30.0 + tw, toggle.center().y - count.size().y / 2.0), count, TEXT_FAINT);
        if resp.on_hover_text(if self.layers.list_open { tr.hide_list } else { tr.show_list }).on_hover_cursor(CursorIcon::PointingHand).clicked() {
            self.layers.list_open = !self.layers.list_open;
            self.save_list_settings();
        }
        let plus = Rect::from_center_size(pos2(toggle.right() + 16.0, hr.center().y), vec2(24.0, 22.0));
        let resp = ui.interact(plus, Id::unique("layers-add"), Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(plus, 5.0, FIELD_HOVER);
        }
        widgets::paint_icon(ui.painter(), plus.center(), 6.0, Icon::Plus, if resp.hovered() { TEXT } else { TEXT_DIM });
        let resp = resp.on_hover_text(tr.add_layer).on_hover_cursor(CursorIcon::PointingHand);
        let ready: Vec<usize> = (0..2).filter(|&i| self.in_use(i) && self.slots[i].ready()).collect();
        if ready.len() == 1 {
            if resp.clicked() {
                self.add_layer(ready[0]);
            }
        } else {
            egui::Popup::menu(&resp).width(190.0).show(|ui| {
                for &i in &ready {
                    if widgets::menu_item(ui, None, &fill(tr.layer_on, &[&SLOT_NAMES[i]]), "", false).clicked() {
                        self.add_layer(i);
                    }
                }
            });
        }
        // An agent is around: the user can hand the comments over.
        if self.can_hand_off() && n > 0 {
            let sent = self.agent.sent_at.is_some_and(|t| t.elapsed().as_secs_f32() < 3.0);
            let (label, tip) = self.hand_off_label();
            let label = if sent { tr.sent.to_owned() } else { label };
            let g = ui.painter().layout_no_wrap(label, semibold(12.0), ACCENT_TEXT);
            let w = g.size().x + 20.0;
            let right = (span.0 - 10.0).max(plus.right() + 8.0 + w);
            let r = Rect::from_min_size(pos2(right - w, hr.center().y - 11.0), vec2(w, 22.0));
            let resp = ui.interact(r, Id::unique("send-to-agent"), Sense::click());
            let p = ui.painter();
            p.rect_filled(r, 6.0, if resp.hovered() { ACCENT.gamma_multiply(0.32) } else { ACCENT.gamma_multiply(0.2) });
            p.galley(r.center() - g.size() / 2.0, g, ACCENT_TEXT);
            if resp.on_hover_text(tip).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                self.send_to_agent(ui.ctx());
            }
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
        }
        let hint_rect = Rect::from_min_max(pos2(span.0, hr.top()), pos2(span.1, hr.bottom()));
        if n == 0 {
            ui.painter().text(hint_rect.left_center(), egui::Align2::LEFT_CENTER, tr.no_layers, regular(12.5), TEXT_FAINT);
        } else if !self.layers.list_open {
            // Collapsed: where the layers are, at a glance, a lane per video.
            let total = self.total();
            let clocks = [self.clock(0), self.clock(1)];
            for l in self.layers.list.iter().filter(|l| ids.contains(&l.id)) {
                let s = &self.slots[l.slot];
                let (Some(info), true) = (s.info(), total > 0.0) else { continue };
                let clock = &clocks[l.slot];
                let f2t = |f: i64| clock.t_of(info.frame_time(f)).clamp(0.0, clock.len);
                let x = |t: f64| hint_rect.left() + hint_rect.width() * (t / total) as f32;
                let (a, b) = (x(f2t(l.from)), x(f2t(l.to + 1)));
                let y = hint_rect.center().y + if l.slot == 0 { -3.0 } else { 3.0 };
                let bar = Rect::from_min_max(pos2(a, y - 1.5), pos2(b.max(a + 2.0), y + 1.5));
                ui.painter().rect_filled(bar, 1.0, SLOT_COLORS[l.slot].gamma_multiply(if l.visible { 0.8 } else { 0.3 }));
            }
        }

        if self.layers.list_open && n > 0 {
            // The rows' space is taken first: the panel only grows to what its content takes.
            let height = height.min(full);
            let (rows, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
            ui.scope_builder(egui::UiBuilder::new().max_rect(rows), |ui| {
                egui::ScrollArea::vertical().id_salt("layer-rows").min_scrolled_height(0.0).max_height(height).auto_shrink([false, false]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for id in ids {
                        // Numbered as in the whole list, in every view.
                        let index = self.layers.list.iter().position(|l| l.id == id).unwrap_or(0);
                        self.layer_row(ui, id, index, span);
                    }
                });
            });
        }
    }

    fn layer_row(&mut self, ui: &mut Ui, id: u64, index: usize, span: (f32, f32)) {
        let tr = self.tr();
        let Some(layer) = self.layers.get(id).cloned() else { return };
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
        if self.layers.scroll_to == Some(id) {
            ui.scroll_to_rect(row, None);
            self.layers.scroll_to = None;
        }
        let active = self.layers.active == Some(id);
        let p = ui.painter();
        if active {
            p.rect_filled(row.shrink2(vec2(0.0, 1.0)), 6.0, Color32::from_rgb(0x1B, 0x22, 0x30));
        }
        let cy = row.center().y;
        let left = Rect::from_min_max(row.min, pos2(span.0 - 16.0, row.max.y));
        widgets::badge(p, pos2(left.left() + 12.0, cy), 7.0, layer.slot);
        let name = if layer.name.is_empty() { fill(tr.layer_n, &[&(index + 1)]) } else { layer.name.clone() };
        // The name up to the buttons, cut with an ellipsis; the frames after it while they fit.
        let range_g = p.layout_no_wrap(layer.frames(), regular(12.0), TEXT_FAINT);
        let room = (left.right() - 80.0 - (left.left() + 26.0)).max(0.0);
        let font = if active { semibold(13.0) } else { regular(13.0) };
        let full_w = p.layout_no_wrap(name.clone(), font.clone(), TEXT).size().x;
        let with_range = full_w + 8.0 + range_g.size().x <= room || room - range_g.size().x - 8.0 >= 120.0;
        let name_room = if with_range { (room - range_g.size().x - 8.0).max(0.0) } else { room };
        let mut job = egui::text::LayoutJob::simple_singleline(name.clone(), font, TEXT);
        job.wrap = egui::text::TextWrapping { max_width: name_room, max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
        let name_g = p.layout_job(job);
        let cut = full_w > name_room + 0.5;
        let nw = name_g.size().x;
        let text_color = if layer.visible { TEXT } else { TEXT_FAINT };
        p.galley(pos2(left.left() + 26.0, cy - name_g.size().y / 2.0), name_g, text_color);
        if with_range {
            p.galley(pos2(left.left() + 34.0 + nw, cy - range_g.size().y / 2.0), range_g, TEXT_FAINT);
        }
        let name_rect = Rect::from_min_max(pos2(left.left(), row.top()), pos2(left.right() - 76.0, row.bottom()));
        let name_resp = ui.interact(name_rect, Id::unique(("layer-name", id)), Sense::click());
        let name_resp = if cut { name_resp.on_hover_text(format!("{name}\n{}", layer.frames())) } else { name_resp };
        if name_resp.clicked() {
            self.layers.active = Some(id);
        }
        let replies: Vec<String> = layer
            .replies
            .iter()
            .map(|r| format!("{}: {}", if r.author.is_empty() { tr.you } else { r.author.as_str() }, r.text))
            .collect();
        let name_resp = if replies.is_empty() { name_resp } else { name_resp.on_hover_text(format!("{}\n{}", tr.replies, replies.join("\n"))) };

        let mut action: Option<RowAction> = None;
        let trash = Rect::from_center_size(pos2(left.right() - 12.0, cy), vec2(22.0, 22.0));
        let eye = trash.translate(vec2(-24.0, 0.0));
        let (icon, tip) = if layer.visible { (Icon::Eye, tr.hide_layer) } else { (Icon::EyeOff, tr.show_layer) };
        if mini_button(ui, eye, ("layer-eye", id), icon, tip) {
            action = Some(RowAction::Visible(!layer.visible));
        }
        let state_r = eye.translate(vec2(-24.0, 0.0));
        if let Some(s) = state_button(ui, state_r, &layer, tr, &replies) {
            action = Some(RowAction::State(s));
        }
        if mini_button(ui, trash, ("layer-trash", id), Icon::Trash, tr.delete_layer) {
            action = Some(RowAction::Delete);
        }

        let track = Rect::from_min_max(pos2(span.0, row.top()), pos2(span.1, row.bottom()));
        let track_resp = self.range_track(ui, track, &layer, active, &mut action);

        // Right click: more.
        let frame = self.slots[layer.slot].frame_no();
        let last = self.slots[layer.slot].info().map(|i| i.last_frame());
        for resp in [name_resp, track_resp] {
            resp.context_menu(|ui| {
                if let (Some(f), Some(last)) = (frame, last) {
                    if widgets::menu_item(ui, None, tr.start_here, "", false).clicked() {
                        action = Some(RowAction::Range(f.min(layer.to), layer.to));
                    }
                    if widgets::menu_item(ui, None, tr.end_here, "", false).clicked() {
                        action = Some(RowAction::Range(layer.from, f.max(layer.from)));
                    }
                    if widgets::menu_item(ui, None, tr.whole_video, "", false).clicked() {
                        action = Some(RowAction::Range(0, last));
                    }
                }
                if !layer.marks.is_empty() && widgets::menu_item(ui, Some(Icon::Eraser), tr.clear_layer, "", false).clicked() {
                    action = Some(RowAction::Clear);
                }
                ui.separator();
                for (state, label) in [(State::Accepted, tr.accept), (State::Fixed, tr.mark_fixed), (State::Open, tr.reopen)] {
                    if layer.state != state && widgets::menu_item(ui, None, label, "", false).clicked() {
                        action = Some(RowAction::State(state));
                    }
                }
                ui.separator();
                if widgets::menu_item(ui, Some(Icon::Trash), tr.delete_layer, "", false).clicked() {
                    action = Some(RowAction::Delete);
                }
            });
        }

        let Some(action) = action else { return };
        if matches!(action, RowAction::Range(..)) && self.layers.drag.as_ref().is_some_and(|d| d.id == id) {
            // Dragging: the undo step was saved when the drag started.
        } else {
            self.layers.checkpoint();
        }
        match action {
            RowAction::Delete => {
                self.layers.list.retain(|l| l.id != id);
                if active {
                    self.layers.active = None;
                }
            }
            other => {
                if let Some(l) = self.layers.list.iter_mut().find(|l| l.id == id) {
                    match other {
                        RowAction::Range(a, b) => (l.from, l.to) = (a, b),
                        RowAction::Visible(v) => l.visible = v,
                        RowAction::Clear => l.marks.clear(),
                        RowAction::State(s) => l.set_state(s),
                        RowAction::Delete => {}
                    }
                }
            }
        }
    }

    /// The frame range of a layer on the timeline's scale, with handles.
    fn range_track(&mut self, ui: &mut Ui, track: Rect, layer: &Layer, active: bool, action: &mut Option<RowAction>) -> egui::Response {
        let tr = self.tr();
        let id = layer.id;
        let resp = ui.interact(track, Id::unique(("layer-track", id)), Sense::click_and_drag());
        let cy = track.center().y;
        let total = self.total();
        let s = &self.slots[layer.slot];
        let Some(info) = s.info().cloned().filter(|_| total > 0.0) else {
            ui.painter().text(pos2(track.left(), cy), egui::Align2::LEFT_CENTER, fill(tr.video_missing, &[&SLOT_NAMES[layer.slot]]), regular(12.0), TEXT_FAINT);
            return resp;
        };
        // A following B beat by beat maps through the sync.
        let clock = self.clock(layer.slot);
        let len = clock.len;
        let fd = info.frame_dur();
        let last = info.last_frame();
        let color = SLOT_COLORS[layer.slot];
        let x_of = |t: f64| track.left() + track.width() * (t / total).clamp(0.0, 1.0) as f32;
        let t_of = |x: f32| ((x - track.left()) / track.width()).clamp(0.0, 1.0) as f64 * total;
        let f2t = |f: i64| clock.t_of(info.frame_time(f));
        // The frame boundary nearest to timeline time `t`.
        let boundary = |t: f64| ((clock.media_of(t) - info.first_pts) / fd).round() as i64;
        let on_span = |t: f64| (-1e-9..=len + 1e-9).contains(&t);

        let (ta, tb) = (f2t(layer.from), f2t(layer.to + 1));
        let (xa, xb) = (x_of(ta.max(0.0)), x_of(tb.min(len)).max(x_of(ta.max(0.0)) + 2.0));
        let inside = tb > 0.0 && ta < len;
        let grab_at = |x: f32| -> Option<Grab> {
            let (da, db) = ((x - xa).abs(), (x - xb).abs());
            if on_span(ta) && da <= 6.0 && (da <= db || !on_span(tb)) {
                Some(Grab::From)
            } else if on_span(tb) && db <= 6.0 {
                Some(Grab::To)
            } else if inside && x > xa && x < xb {
                Some(Grab::Move)
            } else {
                None
            }
        };

        if resp.drag_started() {
            if let Some(o) = ui.input(|i| i.pointer.press_origin()) {
                // A range too narrow to aim at an end (a comment on one frame): the way it is
                // dragged says which end.
                let way = ui.input(|i| i.pointer.latest_pos()).map_or(0.0, |p| p.x - o.x);
                let grab = match grab_at(o.x) {
                    Some(Grab::From | Grab::To) if xb - xa < 12.0 && way != 0.0 => Some(if way > 0.0 { Grab::To } else { Grab::From }),
                    g => g,
                };
                if let Some(grab) = grab {
                    self.layers.checkpoint();
                    self.layers.drag = Some(RangeDrag { id, grab, from: layer.from, to: layer.to, t0: t_of(o.x) });
                }
                self.layers.active = Some(id);
            }
        }
        let dragging = self.layers.drag.as_ref().filter(|d| d.id == id).map(|d| (d.grab, d.from, d.to, d.t0));
        let mut range = (layer.from, layer.to);
        if let (Some((grab, from, to, t0)), Some(pos), true) = (dragging, resp.interact_pointer_pos(), resp.dragged()) {
            let t = t_of(pos.x);
            range = match grab {
                Grab::From => (boundary(t).clamp(0, to), to),
                Grab::To => (from, (boundary(t) - 1).clamp(from, last)),
                Grab::Move => {
                    let w = to - from;
                    let f = (from + ((clock.media_raw(t) - clock.media_raw(t0)) / fd).round() as i64).clamp(0, (last - w).max(0));
                    (f, f + w)
                }
            };
            if range != (layer.from, layer.to) {
                *action = Some(RowAction::Range(range.0, range.1));
            }
        }
        if resp.drag_stopped() && dragging.is_some() {
            self.layers.drag = None;
        }
        // A drag off the layer scrubs, as on the timeline.
        if dragging.is_none() && resp.dragged() {
            if let Some(p) = resp.interact_pointer_pos() {
                self.t = t_of(p.x);
                self.playing = false;
            }
        }
        let hover_grab = dragging.map(|d| Some(d.0)).unwrap_or_else(|| resp.hover_pos().and_then(|h| grab_at(h.x)));
        if resp.double_clicked() {
            if let Some(g @ (Grab::From | Grab::To)) = resp.interact_pointer_pos().and_then(|p| grab_at(p.x)) {
                let v = if g == Grab::From { layer.from } else { layer.to };
                self.layers.edit = Some(RangeEdit { id, end: g, text: v.to_string(), focus: true });
            }
        } else if resp.clicked() {
            self.layers.active = Some(id);
            // A click off the handles moves the playhead, as on the timeline.
            if let Some(p) = resp.interact_pointer_pos() {
                if !matches!(grab_at(p.x), Some(Grab::From | Grab::To)) {
                    self.t = t_of(p.x);
                    self.playing = false;
                }
            }
        }

        // Painting, with the range as dragged.
        let p = ui.painter();
        p.line_segment([pos2(track.left(), cy), pos2(track.right(), cy)], Stroke::new(1.0, TRACK));
        p.rect_filled(Rect::from_min_max(pos2(x_of(0.0), cy - 6.0), pos2(x_of(len), cy + 6.0)), 3.0, color.gamma_multiply(0.08));
        let (ta, tb) = (f2t(range.0), f2t(range.1 + 1));
        if tb > 0.0 && ta < len {
            let (xa, xb) = (x_of(ta.max(0.0)), x_of(tb.min(len)).max(x_of(ta.max(0.0)) + 2.0));
            let fill_c = if !layer.visible {
                color.gamma_multiply(0.18)
            } else if active {
                color.gamma_multiply(0.85)
            } else {
                color.gamma_multiply(0.5)
            };
            p.rect_filled(Rect::from_min_max(pos2(xa, cy - 5.0), pos2(xb, cy + 5.0)), 3.0, fill_c);
            for (x, t, g) in [(xa, ta, Grab::From), (xb, tb, Grab::To)] {
                if !on_span(t) {
                    // The range goes on outside the trim.
                    let d = if g == Grab::From { -1.0 } else { 1.0 };
                    p.add(Shape::convex_polygon(
                        vec![pos2(x + d * 6.0, cy), pos2(x + d * 1.0, cy - 4.0), pos2(x + d * 1.0, cy + 4.0)],
                        fill_c,
                        Stroke::NONE,
                    ));
                    continue;
                }
                let hot = hover_grab == Some(g);
                let w = if hot { 4.0 } else { 3.0 };
                p.rect_filled(Rect::from_center_size(pos2(x, cy), vec2(w, ROW_H - 6.0)), 1.5, if active || hot { TEXT } else { TEXT_DIM });
            }
        } else {
            let x = if tb <= 0.0 { x_of(0.0) } else { x_of(len) };
            p.circle_filled(pos2(x, cy), 3.0, color.gamma_multiply(0.6));
        }
        let px = x_of(self.t);
        p.line_segment([pos2(px, track.top()), pos2(px, track.bottom())], Stroke::new(1.0, TEXT.gamma_multiply(0.45)));

        // Typing a range end.
        if let Some(e) = self.layers.edit.as_mut().filter(|e| e.id == id) {
            let t = if e.end == Grab::From { f2t(range.0) } else { f2t(range.1 + 1) };
            let x = x_of(t.clamp(0.0, len)).clamp(track.left() + 34.0, track.right() - 34.0);
            let r = Rect::from_center_size(pos2(x, cy), vec2(66.0, 22.0));
            let edit = egui::TextEdit::singleline(&mut e.text)
                .desired_width(58.0)
                .font(regular(12.5))
                .align(egui::Align2::CENTER_CENTER)
                .margin(vec2(4.0, 2.0));
            let er = ui.put(r, edit);
            if e.focus {
                // Focused with the old value selected, so typing replaces it.
                er.request_focus();
                let mut state = egui::text_edit::TextEditState::load(ui.ctx(), er.id).unwrap_or_default();
                state.cursor.set_char_range(Some(egui::text_selection::CCursorRange::select_all_str(&e.text)));
                state.store(ui.ctx(), er.id);
                e.focus = false;
            }
            if er.lost_focus() {
                let cancel = ui.input(|i| i.key_pressed(egui::Key::Escape));
                let (end, text) = (e.end, e.text.clone());
                self.layers.edit = None;
                if let Some(f) = parse_frame(&text, &info).filter(|_| !cancel) {
                    let (a, b) = if end == Grab::From { (f.clamp(0, layer.to), layer.to) } else { (layer.from, f.clamp(layer.from, last)) };
                    *action = Some(RowAction::Range(a, b));
                }
            }
        }

        let resp = match hover_grab {
            Some(Grab::From | Grab::To) => resp.on_hover_cursor(CursorIcon::ResizeHorizontal),
            Some(Grab::Move) => resp.on_hover_cursor(if dragging.is_some() { CursorIcon::Grabbing } else { CursorIcon::Grab }),
            None => resp.on_hover_cursor(CursorIcon::PointingHand),
        };
        if dragging.is_none() && self.layers.edit.is_none() {
            let tip = match hover_grab {
                Some(Grab::From) => Some(fill(tr.handle_from, &[&layer.from, &crate::widgets::fmt_time(info.frame_time(layer.from), 3)])),
                Some(Grab::To) => Some(fill(tr.handle_to, &[&layer.to, &crate::widgets::fmt_time(info.frame_time(layer.to), 3)])),
                Some(Grab::Move) => Some(fill(tr.bar_tip, &[&layer.from, &layer.to])),
                None if !inside => Some(tr.outside_trim.to_owned()),
                None => None,
            };
            if let Some(tip) = tip {
                return resp.on_hover_text(tip);
            }
        }
        resp
    }
}
