//! Overlay layers in the UI: the layers panel, drawing on the videos, and painting the layers.

use eframe::egui::{
    self, Align, Color32, CornerRadius, CursorIcon, DragValue, Frame, Id, Label, Layout, Margin, Painter, Pos2, Rect,
    RichText, Sense, Shape, Stroke, Ui, pos2, vec2,
};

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
    /// The panel is open and the pointer draws on the videos.
    pub open: bool,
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
}

impl Default for LayersState {
    fn default() -> Self {
        Self {
            open: false,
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
        Self { open: self.open, tool: self.tool, color: self.color, size: self.size, ..Self::default() }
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

    /// Moves the playhead to frame `frame` of video `slot`, if it is inside the trim.
    fn seek_frame(&mut self, slot: usize, frame: i64) {
        let s = &self.slots[slot];
        let Some(info) = s.info() else { return };
        let media = info.frame_time(frame) + info.frame_dur() * 0.5;
        if media >= s.start && media < s.end {
            self.playing = false;
            self.t = ((media - s.start) / s.speed).max(0.0);
        }
    }

    pub(super) fn layers_panel(&mut self, ui: &mut Ui) {
        let tr = self.tr();
        ui.spacing_mut().item_spacing.y = 8.0;
        // Header.
        ui.horizontal(|ui| {
            ui.set_height(30.0);
            ui.label(RichText::new(tr.layers).font(semibold(15.0)).color(TEXT));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let ready: Vec<usize> = (0..2).filter(|&i| self.slots[i].ready()).collect();
                ui.add_enabled_ui(!ready.is_empty(), |ui| {
                    let resp = widgets::icon_button(ui, Icon::Plus, 30.0, &fill(tr.add_layer, &[&"A / B"]));
                    egui::Popup::menu(&resp).width(280.0).show(|ui| {
                        for &i in &ready {
                            if widgets::menu_item(ui, None, &fill(tr.add_layer, &[&SLOT_NAMES[i]]), "", false).clicked() {
                                self.add_layer(i);
                            }
                        }
                    });
                });
                ui.add_space(4.0);
                ui.add_enabled_ui(!self.layers.redo.is_empty(), |ui| {
                    if widgets::icon_button(ui, Icon::Redo, 30.0, tr.redo).clicked() {
                        self.redo();
                    }
                });
                ui.add_enabled_ui(!self.layers.undo.is_empty(), |ui| {
                    if widgets::icon_button(ui, Icon::Undo, 30.0, tr.undo).clicked() {
                        self.undo();
                    }
                });
            });
        });

        // Tools.
        let inner_w = ui.available_width() - 16.0;
        Frame::new().fill(CARD).corner_radius(CornerRadius::same(10)).inner_margin(Margin::same(8)).show(ui, |ui| {
            ui.set_width(inner_w);
            ui.spacing_mut().item_spacing = vec2(2.0, 8.0);
            ui.horizontal(|ui| {
                for (tool, icon, tip) in [
                    (Tool::Pen, Icon::Pen, tr.tool_pen),
                    (Tool::Line, Icon::Line, tr.tool_line),
                    (Tool::Arrow, Icon::Arrow, tr.tool_arrow),
                    (Tool::Rect, Icon::Rect, tr.tool_rect),
                    (Tool::Ellipse, Icon::Ellipse, tr.tool_ellipse),
                    (Tool::Eraser, Icon::Eraser, tr.tool_eraser),
                ] {
                    if widgets::icon_toggle(ui, icon, 36.0, self.layers.tool == tool, tip).clicked() {
                        self.layers.tool = tool;
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for c in PALETTE {
                    let (r, resp) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
                    let p = ui.painter();
                    let on = self.layers.color == c;
                    if on {
                        p.circle_stroke(r.center(), 12.0, Stroke::new(2.0, TEXT));
                    } else if resp.hovered() {
                        p.circle_stroke(r.center(), 12.0, Stroke::new(1.0, TEXT_DIM));
                    }
                    p.circle_filled(r.center(), 8.5, color32(c));
                    p.circle_stroke(r.center(), 8.5, Stroke::new(1.0, Color32::from_white_alpha(40)));
                    if resp.on_hover_text(tr.color).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        self.layers.color = c;
                    }
                }
                let mut c = color32(self.layers.color);
                if ui.color_edit_button_srgba(&mut c).changed() {
                    self.layers.color = c.to_srgba_unmultiplied();
                }
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for (i, &px) in SIZES.iter().enumerate() {
                    let (r, resp) = ui.allocate_exact_size(vec2(34.0, 26.0), Sense::click());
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
        });

        if !self.any_ready() {
            ui.add_space(4.0);
            ui.label(RichText::new(tr.load_video_first).color(TEXT_DIM));
            return;
        }
        if self.layers.list.is_empty() {
            ui.add_space(4.0);
            ui.label(RichText::new(tr.no_layers).color(TEXT_DIM));
            return;
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            let ids: Vec<u64> = self.layers.list.iter().rev().map(|l| l.id).collect();
            for id in ids {
                self.layer_card(ui, id);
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
    }

    fn layer_card(&mut self, ui: &mut Ui, id: u64) {
        let tr = self.tr();
        let Some(index) = self.layers.list.iter().position(|l| l.id == id) else { return };
        let layer = self.layers.list[index].clone();
        let slot = layer.slot;
        let Some(info) = self.slots[slot].info().cloned() else {
            // The video is not loaded: the layer waits for it.
            let inner_w = ui.available_width() - 20.0;
            Frame::new().fill(CARD).corner_radius(CornerRadius::same(10)).inner_margin(Margin::same(10)).show(ui, |ui| {
                ui.set_width(inner_w);
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                    widgets::badge(ui.painter(), r.center(), 9.0, slot);
                    ui.label(RichText::new(layer_title(tr, &layer, index)).color(TEXT_DIM));
                });
            });
            return;
        };
        let frame = self.slots[slot].frame_no().unwrap_or(0);
        let last = info.last_frame();
        let active = self.layers.active == Some(id);
        let shown = layer.shown_at(frame);
        let mut edited = layer.clone();
        let mut delete = false;
        let mut select = false;
        let mut jump: Option<i64> = None;
        let mut save_undo = false;

        let border = if active { ACCENT.gamma_multiply(0.8) } else { BORDER };
        let inner_w = ui.available_width() - 22.0;
        Frame::new()
            .fill(if active { Color32::from_rgb(0x1B, 0x22, 0x30) } else { CARD })
            .stroke(Stroke::new(1.0, border))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.set_width(inner_w);
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let (r, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                    widgets::badge(ui.painter(), r.center(), 9.0, slot);
                    let title = RichText::new(layer_title(tr, &layer, index)).font(semibold(13.5)).color(if layer.visible { TEXT } else { TEXT_FAINT });
                    if ui.add(Label::new(title).sense(Sense::click())).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        select = true;
                    }
                    if !shown && layer.visible {
                        ui.label(RichText::new(tr.not_on_frame).font(regular(11.5)).color(TEXT_FAINT));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        if widgets::icon_button(ui, Icon::Trash, 26.0, tr.delete_layer).clicked() {
                            delete = true;
                        }
                        let (icon, tip) = if layer.visible { (Icon::Eye, tr.hide_layer) } else { (Icon::EyeOff, tr.show_layer) };
                        if widgets::icon_button(ui, icon, 26.0, tip).clicked() {
                            edited.visible = !edited.visible;
                            save_undo = true;
                        }
                        if !layer.marks.is_empty() && widgets::icon_button(ui, Icon::Eraser, 26.0, tr.clear_layer).clicked() {
                            edited.marks.clear();
                            save_undo = true;
                        }
                    });
                });
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.label(RichText::new(tr.from_frame).font(regular(12.5)).color(TEXT_DIM));
                    let r = ui.add_sized([54.0, 24.0], DragValue::new(&mut edited.from).range(0..=edited.to).speed(0.25));
                    save_undo |= r.drag_started() || (r.changed() && !r.dragged());
                    if widgets::icon_button(ui, Icon::Target, 24.0, tr.current_frame_tip).clicked() {
                        edited.from = frame.min(edited.to);
                        save_undo = true;
                    }
                    ui.label(RichText::new(tr.to_frame).font(regular(12.5)).color(TEXT_DIM));
                    let r = ui.add_sized([54.0, 24.0], DragValue::new(&mut edited.to).range(edited.from..=last.max(edited.from)).speed(0.25));
                    save_undo |= r.drag_started() || (r.changed() && !r.dragged());
                    if widgets::icon_button(ui, Icon::Target, 24.0, tr.current_frame_tip).clicked() {
                        edited.to = frame.max(edited.from);
                        save_undo = true;
                    }
                });
                // Range over the whole video, with the current frame.
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 14.0), Sense::click());
                let p = ui.painter();
                let track = Rect::from_min_max(pos2(r.left(), r.center().y - 2.5), pos2(r.right(), r.center().y + 2.5));
                let to_x = |f: f64| track.left() + track.width() * (f / (last + 1).max(1) as f64).clamp(0.0, 1.0) as f32;
                p.rect_filled(track, 2.5, TRACK);
                let range = Rect::from_min_max(pos2(to_x(edited.from as f64), track.top()), pos2(to_x(edited.to as f64 + 1.0).max(to_x(edited.from as f64) + 2.0), track.bottom()));
                p.rect_filled(range, 2.5, if active { ACCENT_TEXT } else { ACCENT.gamma_multiply(0.7) });
                let x = to_x(frame as f64 + 0.5);
                p.line_segment([pos2(x, r.top()), pos2(x, r.bottom())], Stroke::new(1.5, TEXT));
                if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    jump = Some(edited.from);
                    select = true;
                }
                ui.horizontal(|ui| {
                    ui.label(RichText::new(fill(tr.frames_count, &[&(edited.to - edited.from + 1)])).font(regular(12.0)).color(TEXT_FAINT));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if (edited.from != 0 || edited.to != last) && widgets::chip(ui, tr.whole_video, false).on_hover_text(tr.whole_video_tip).clicked() {
                            edited.from = 0;
                            edited.to = last;
                            save_undo = true;
                        }
                    });
                });
            });

        if save_undo {
            self.layers.checkpoint();
        }
        if delete {
            self.layers.checkpoint();
            self.layers.list.retain(|l| l.id != id);
            if active {
                self.layers.active = None;
            }
            return;
        }
        if edited != layer {
            if let Some(l) = self.layers.list.iter_mut().find(|l| l.id == id) {
                *l = edited.clone();
            }
        }
        if select {
            self.layers.active = Some(id);
            if !edited.shown_at(frame) {
                jump.get_or_insert(edited.from);
            }
        }
        if let Some(f) = jump {
            self.seek_frame(slot, f);
        }
    }
}

fn layer_title(tr: &crate::i18n::Tr, layer: &Layer, index: usize) -> String {
    if layer.name.is_empty() { fill(tr.layer_n, &[&(index + 1)]) } else { layer.name.clone() }
}
