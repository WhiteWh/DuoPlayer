//! Overlay layers in the UI: the floating tools, the list of layers under the timeline, drawing
//! on the videos, and painting the layers.

use eframe::egui::{self, Color32, CornerRadius, CursorIcon, Frame, Id, Margin, Painter, Pos2, Rect, Sense, Shape, Stroke, Ui, pos2, vec2};

use super::App;
use crate::i18n::fill;
use crate::layers::{Layer, Mark, Tool};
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
const SIZES: [f32; 5] = [4.0, 7.0, 12.0, 20.0, 32.0];
/// A new layer lasts this long, in seconds of its video.
const NEW_LAYER_SECONDS: f64 = 2.0;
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
            list: Vec::new(),
            next_id: 1,
            active: None,
            tool: Tool::Pen,
            color: PALETTE[0],
            size: 2,
            stroke: None,
            undo: Vec::new(),
            redo: Vec::new(),
            erase_saved: false,
            drag: None,
            edit: None,
            scroll_to: None,
        }
    }
}

/// A mark being drawn.
pub struct Stroke_ {
    slot: usize,
    target: Target,
    mark: Mark,
}

enum Target {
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
            ..Self::default()
        }
    }

    /// Saves the layers for undo, before a change.
    fn checkpoint(&mut self) {
        self.undo.push(self.list.clone());
        if self.undo.len() > UNDO_DEPTH {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    fn get(&self, id: u64) -> Option<&Layer> {
        self.list.iter().find(|l| l.id == id)
    }
}

fn color32(c: [u8; 4]) -> Color32 {
    Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3])
}

/// Paints `mark` for a video drawn in `rect`.
fn paint_mark(p: &Painter, rect: Rect, mark: &Mark) {
    let color = color32(mark.color);
    let w = mark.width_px(rect.height());
    for path in mark.paths([rect.width(), rect.height()]) {
        let pts: Vec<Pos2> = path.points.iter().map(|q| rect.min + vec2(q[0], q[1])).collect();
        match pts.len() {
            0 => {}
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
        }
    }

    pub(super) fn redo(&mut self) {
        let l = &mut self.layers;
        if let Some(next) = l.redo.pop() {
            l.undo.push(std::mem::replace(&mut l.list, next));
            l.stroke = None;
        }
    }

    /// Paints the layers of video `idx` shown on its current frame, and a mark being drawn.
    pub(super) fn paint_layers(&self, ui: &Ui, rect: Rect, idx: usize) {
        let Some(frame) = self.slots[idx].frame_no() else { return };
        let p = ui.painter_at(rect);
        for layer in self.layers.list.iter().filter(|l| l.slot == idx && l.shown_at(frame)) {
            for mark in &layer.marks {
                paint_mark(&p, rect, mark);
            }
        }
        if let Some(s) = self.layers.stroke.as_ref().filter(|s| s.slot == idx) {
            paint_mark(&p, rect, &s.mark);
        }
    }

    /// The video drawn on at `p`.
    fn slot_at(&self, p: Pos2, rects: [Option<Rect>; 2]) -> Option<usize> {
        let inside = |i: usize| rects[i].is_some_and(|r| r.contains(p)) && self.slots[i].ready();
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
    fn target_layer(&self, slot: usize, frame: i64) -> Target {
        let l = &self.layers;
        if let Some(layer) = l.active.and_then(|id| l.get(id)).filter(|x| x.slot == slot && x.shown_at(frame)) {
            return Target::Layer(layer.id);
        }
        if let Some(layer) = l.list.iter().rev().find(|x| x.slot == slot && x.shown_at(frame)) {
            return Target::Layer(layer.id);
        }
        let info = self.slots[slot].info().unwrap();
        let len = (NEW_LAYER_SECONDS / info.frame_dur()).round().max(1.0) as i64;
        Target::New { from: frame, to: (frame + len - 1).min(info.last_frame()).max(frame) }
    }

    /// Pointer input on the videos while the layers panel is open.
    pub(super) fn draw_input(&mut self, ui: &mut Ui, area: Rect, rects: [Option<Rect>; 2]) {
        let Some(canvas) = rects.iter().flatten().copied().reduce(|a, b| a.union(b)) else { return };
        let canvas = canvas.intersect(area);
        let resp = ui.interact(canvas, Id::unique("draw-canvas"), Sense::click_and_drag());
        let tool = self.layers.tool;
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
                let frame = self.slots[slot].frame_no().unwrap_or(0);
                let r = rects[slot].unwrap();
                if tool == Tool::Eraser {
                    self.layers.erase_saved = false;
                    self.erase_at(slot, frame, r, o);
                } else {
                    let target = self.target_layer(slot, frame);
                    let width = SIZES[self.layers.size] / 1080.0;
                    let mark = Mark { tool, points: vec![norm(r, o)], color: self.layers.color, width };
                    self.layers.stroke = Some(Stroke_ { slot, target, mark });
                }
            }
        }
        if resp.dragged() {
            if let Some(p) = resp.interact_pointer_pos() {
                if tool == Tool::Eraser {
                    if let Some(slot) = self.slot_at(p, rects) {
                        let frame = self.slots[slot].frame_no().unwrap_or(0);
                        self.erase_at(slot, frame, rects[slot].unwrap(), p);
                    }
                } else if let Some(s) = &mut self.layers.stroke {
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
        let id = match s.target {
            Target::Layer(id) if self.layers.get(id).is_some() => id,
            Target::Layer(_) => return,
            Target::New { from, to } => {
                let id = self.layers.next_id;
                self.layers.next_id += 1;
                self.layers.list.push(Layer { id, slot: s.slot, name: String::new(), from, to, visible: true, marks: Vec::new() });
                self.layers.scroll_to = Some(id);
                id
            }
        };
        if let Some(layer) = self.layers.list.iter_mut().find(|l| l.id == id) {
            layer.marks.push(s.mark);
        }
        self.layers.active = Some(id);
    }

    /// Removes the marks under `p` on the layers of video `slot` shown at `frame`.
    fn erase_at(&mut self, slot: usize, frame: i64, rect: Rect, p: Pos2) {
        let local = [p.x - rect.left(), p.y - rect.top()];
        let size = [rect.width(), rect.height()];
        let hit = |m: &Mark| m.hit(size, local, 4.0);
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
        if area.response.dragged() || area.response.drag_stopped() {
            self.layers.palette_offset = clamp(r.right_top()) - view.right_top();
        }
    }

    fn palette_contents(&mut self, ui: &mut Ui) {
        let tr = self.tr();
        ui.spacing_mut().item_spacing = vec2(2.0, 6.0);
        let width = 6.0 * 34.0 + 5.0 * 2.0;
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
                (Tool::Eraser, Icon::Eraser, tr.tool_eraser),
            ] {
                if widgets::icon_toggle(ui, icon, 34.0, self.layers.tool == tool, tip).clicked() {
                    self.layers.tool = tool;
                }
            }
        });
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
                }
            }
            ui.add_space(2.0);
            let mut c = color32(self.layers.color);
            if ui.color_edit_button_srgba(&mut c).on_hover_text(tr.custom_color).changed() {
                self.layers.color = c.to_srgba_unmultiplied();
            }
        });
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
                p.circle_filled(r.center(), (px * 0.3).clamp(1.5, 9.0), if on { TEXT } else { TEXT_DIM });
                if resp.on_hover_text(tr.thickness).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    self.layers.size = i;
                }
            }
        });
    }

    fn add_layer(&mut self, slot: usize) {
        let Some(info) = self.slots[slot].info() else { return };
        let frame = self.slots[slot].frame_no().unwrap_or(0);
        let len = (NEW_LAYER_SECONDS / info.frame_dur()).round().max(1.0) as i64;
        let to = (frame + len - 1).min(info.last_frame()).max(frame);
        self.layers.checkpoint();
        let id = self.layers.next_id;
        self.layers.next_id += 1;
        self.layers.list.push(Layer { id, slot, name: String::new(), from: frame, to, visible: true, marks: Vec::new() });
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
        if (!self.layers.open && self.layers.list.is_empty()) || !self.any_ready() {
            return;
        }
        let tr = self.tr();
        let span = (track.left(), track.right());
        let n = self.layers.list.len();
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
        let ready: Vec<usize> = (0..2).filter(|&i| self.slots[i].ready()).collect();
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
        let hint_rect = Rect::from_min_max(pos2(span.0, hr.top()), pos2(span.1, hr.bottom()));
        if n == 0 {
            ui.painter().text(hint_rect.left_center(), egui::Align2::LEFT_CENTER, tr.no_layers, regular(12.5), TEXT_FAINT);
        } else if !self.layers.list_open {
            // Collapsed: where the layers are, at a glance, a lane per video.
            let total = self.total();
            for l in &self.layers.list {
                let s = &self.slots[l.slot];
                let (Some(info), true) = (s.info(), total > 0.0) else { continue };
                let f2t = |f: i64| ((info.frame_time(f) - s.start) / s.speed).clamp(0.0, s.length());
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
                    let ids: Vec<u64> = self.layers.list.iter().map(|l| l.id).collect();
                    for (index, id) in ids.into_iter().enumerate() {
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
        let name_g = p.layout_no_wrap(name, if active { semibold(13.0) } else { regular(13.0) }, TEXT);
        let range_g = p.layout_no_wrap(format!("{}–{}", layer.from, layer.to), regular(12.0), TEXT_FAINT);
        let nw = name_g.size().x;
        let text_color = if layer.visible { TEXT } else { TEXT_FAINT };
        p.galley(pos2(left.left() + 26.0, cy - name_g.size().y / 2.0), name_g, text_color);
        p.galley(pos2(left.left() + 34.0 + nw, cy - range_g.size().y / 2.0), range_g, TEXT_FAINT);
        let name_rect = Rect::from_min_max(pos2(left.left(), row.top()), pos2(left.right() - 52.0, row.bottom()));
        let name_resp = ui.interact(name_rect, Id::unique(("layer-name", id)), Sense::click());
        if name_resp.clicked() {
            self.layers.active = Some(id);
        }

        let mut action: Option<RowAction> = None;
        let trash = Rect::from_center_size(pos2(left.right() - 12.0, cy), vec2(22.0, 22.0));
        let eye = trash.translate(vec2(-24.0, 0.0));
        let (icon, tip) = if layer.visible { (Icon::Eye, tr.hide_layer) } else { (Icon::EyeOff, tr.show_layer) };
        if mini_button(ui, eye, ("layer-eye", id), icon, tip) {
            action = Some(RowAction::Visible(!layer.visible));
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
        let (start, speed, len) = (s.start, s.speed, s.length());
        let fd = info.frame_dur();
        let last = info.last_frame();
        let color = SLOT_COLORS[layer.slot];
        let x_of = |t: f64| track.left() + track.width() * (t / total).clamp(0.0, 1.0) as f32;
        let t_of = |x: f32| ((x - track.left()) / track.width()).clamp(0.0, 1.0) as f64 * total;
        let f2t = |f: i64| (info.frame_time(f) - start) / speed;
        // The frame boundary nearest to timeline time `t`.
        let boundary = |t: f64| ((start + t.clamp(0.0, len) * speed - info.first_pts) / fd).round() as i64;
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
                if let Some(grab) = grab_at(o.x) {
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
                    let f = (from + ((t - t0) * speed / fd).round() as i64).clamp(0, (last - w).max(0));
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
