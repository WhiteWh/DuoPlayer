//! Beats on screen (see `crate::beats`): a lane under the timeline with each beat where it is
//! on A and on B, coloured by what the check found; the beat at hand with its anchor and
//! state; going from beat to beat; and A following B beat by beat (the sync).

use eframe::egui::{self, Align, Color32, CursorIcon, Id, Label, Layout, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

use super::App;
use crate::beats::{self, Beat, Check, Sync};
use crate::i18n::{Tr, fill};
use crate::project::ViewMode;
use crate::theme::*;
use crate::widgets::{self, Icon};

const LANE_H: f32 = 30.0;
const INFO_H: f32 = 26.0;
const BROKEN: Color32 = Color32::from_rgb(0xF5, 0xC5, 0x42);

#[derive(Default)]
pub struct BeatsState {
    pub list: Vec<Beat>,
    /// B leads and A follows it beat by beat.
    pub sync: bool,
    /// The beat last gone to, and the playhead then: it stays the beat at hand until the
    /// playhead moves.
    pub active: Option<(String, f64)>,
    /// The beat a right click opened the menu for.
    menu: Option<usize>,
}

pub fn check_color(c: Check) -> Color32 {
    match c {
        Check::Pending => TEXT_FAINT,
        Check::Ok => SUCCESS,
        Check::Lost => DANGER,
        Check::Broken => BROKEN,
    }
}

pub fn check_name(tr: &Tr, c: Check) -> &'static str {
    match c {
        Check::Pending => tr.check_pending,
        Check::Ok => tr.check_ok,
        Check::Lost => tr.check_lost,
        Check::Broken => tr.check_broken,
    }
}

/// How a video's own time maps to the shared timeline.
#[derive(Clone)]
pub(super) struct Clock {
    start: f64,
    speed: f64,
    /// A following B: the sync, B's start and speed.
    follows: Option<(Sync, f64, f64)>,
    /// Where the video ends on the timeline.
    pub(super) len: f64,
}

impl Clock {
    pub(super) fn synced(&self) -> bool {
        self.follows.is_some()
    }

    /// Timeline time of media time `m`.
    pub(super) fn t_of(&self, m: f64) -> f64 {
        match &self.follows {
            Some((s, bs, bv)) => (s.b_at(m) - bs) / bv,
            None => (m - self.start) / self.speed,
        }
    }

    /// Media time at timeline time `t`, kept on the timeline.
    pub(super) fn media_of(&self, t: f64) -> f64 {
        self.media_raw(t.clamp(0.0, self.len))
    }

    /// Media time at timeline time `t`, which may lie off the timeline.
    pub(super) fn media_raw(&self, t: f64) -> f64 {
        match &self.follows {
            Some((s, bs, bv)) => s.a_at(bs + t * bv).0,
            None => self.start + t * self.speed,
        }
    }
}

impl App {
    /// A following B beat by beat, when the sync is on and a beat is found on both.
    pub(super) fn beat_sync(&self) -> Option<Sync> {
        if !self.beats.sync || self.mode == ViewMode::Single {
            return None;
        }
        let (a, b) = (&self.slots[0], &self.slots[1]);
        Sync::new(&self.beats.list, a.info()?, b.info()?, (a.start, a.end), b.start)
    }

    pub(super) fn clock(&self, i: usize) -> Clock {
        let s = &self.slots[i];
        let follows = if i == 0 { self.beat_sync().map(|sync| (sync, self.slots[1].start, self.slots[1].speed)) } else { None };
        let mut c = Clock { start: s.start, speed: s.speed, follows, len: s.length() };
        if c.follows.is_some() {
            c.len = c.t_of(s.end).max(0.0);
        }
        c
    }

    /// Media time of video `i` at timeline time `t`, and whether it stands still there (at its
    /// end, or A waiting for B to reach the next beat).
    pub(super) fn slot_media(&self, i: usize, t: f64) -> (f64, bool) {
        if i == 0 {
            if let Some(sync) = self.beat_sync() {
                let b = &self.slots[1];
                return sync.a_at(b.start + t.max(0.0) * b.speed);
            }
        }
        let s = &self.slots[i];
        (s.media_time(t), t >= s.length())
    }

    /// The length of the timeline while A follows B.
    pub(super) fn synced_total(&self) -> Option<f64> {
        let sync = self.beat_sync()?;
        let b = &self.slots[1];
        Some(b.length().max((sync.b_end() - b.start) / b.speed))
    }

    /// The frames of beat `i` on video `slot`: its own, or where it should be.
    fn beat_range(&self, i: usize, slot: usize) -> Option<[i64; 2]> {
        let beat = self.beats.list.get(i)?;
        let info = self.slots[slot].info()?;
        Some(beat.on(slot).unwrap_or_else(|| beats::expected(&self.beats.list, i, slot, info.last_frame())))
    }

    /// The video a beat is shown on: B when A follows it or the beat is found there, else A.
    fn beat_slot(&self, i: usize, video: Option<usize>) -> usize {
        let on_b = self.beats.list.get(i).is_some_and(|b| b.b.is_some());
        let slot = video.unwrap_or(if on_b || self.beat_sync().is_some() { 1 } else { 0 });
        if self.slots[slot].ready() { slot } else { 1 - slot }
    }

    /// Where beat `i` starts on the timeline.
    fn beat_t(&self, i: usize) -> Option<f64> {
        let slot = self.beat_slot(i, None);
        let r = self.beat_range(i, slot)?;
        let info = self.slots[slot].info()?;
        Some(self.clock(slot).t_of(info.frame_time(r[0])))
    }

    /// Goes to the start of beat `i` on video `video` (default: see `beat_slot`); with the sync
    /// on, both videos show it.
    pub(super) fn go_to_beat(&mut self, i: usize, video: Option<usize>) {
        let Some(id) = self.beats.list.get(i).map(|b| b.id.clone()) else { return };
        let slot = self.beat_slot(i, video);
        let (Some(r), Some(info)) = (self.beat_range(i, slot), self.slots[slot].info()) else { return };
        let media = info.frame_time(r[0]);
        if self.mode == ViewMode::Single {
            self.single = slot;
        }
        self.playing = false;
        let t = self.clock(slot).t_of(media);
        self.set_t(t);
        self.beats.active = Some((id, self.t));
    }

    /// The beat at hand: the one last gone to while the playhead stays there, else the one
    /// under the playhead (on B first).
    pub(super) fn current_beat(&self) -> Option<usize> {
        let pinned = self.beats.active.as_ref().filter(|(_, t)| (t - self.t).abs() < 1e-6).and_then(|(id, _)| beats::find(&self.beats.list, id));
        pinned.or_else(|| {
            [1, 0].into_iter().filter(|&s| self.in_use(s)).find_map(|s| {
                let f = self.slots[s].frame_no()?;
                self.beats.list.iter().position(|b| b.on(s).is_some_and(|r| f >= r[0] && f <= r[1]))
            })
        })
    }

    /// The beat before (-1) or after (1) the one at hand, or the playhead.
    pub(super) fn step_beat(&mut self, d: i32) {
        let n = self.beats.list.len();
        if n == 0 || !self.any_ready() {
            return;
        }
        let i = match self.current_beat() {
            Some(c) => (c as i32 + d).clamp(0, n as i32 - 1) as usize,
            None => {
                let starts: Vec<Option<f64>> = (0..n).map(|i| self.beat_t(i)).collect();
                let t = self.t;
                if d > 0 {
                    starts.iter().position(|s| s.is_some_and(|s| s > t + 1e-6)).unwrap_or(n - 1)
                } else {
                    starts.iter().rposition(|s| s.is_some_and(|s| s < t - 1e-6)).unwrap_or(0)
                }
            }
        };
        self.go_to_beat(i, None);
    }

    pub(super) fn toggle_beat_sync(&mut self) {
        self.beats.sync = !self.beats.sync;
    }

    /// The user sets what the check of beat `i` found.
    fn set_check(&mut self, i: usize, c: Check) {
        if let Some(b) = self.beats.list.get_mut(i) {
            b.state = c;
            b.author.clear();
        }
    }

    /// Where beat `i` is on B: its start or its end at the frame B shows.
    fn link_here(&mut self, i: usize, end: bool) {
        let Some(f) = self.slots[1].frame_no() else { return };
        let Some(b) = self.beats.list.get_mut(i) else { return };
        let len = b.a.map_or(0, |a| a[1] - a[0]);
        b.b = Some(match (b.b, end) {
            (Some(r), false) => [f, r[1].max(f)],
            (Some(r), true) => [r[0].min(f), f],
            (None, false) => [f, f + len],
            (None, true) => [(f - len).max(0), f],
        });
    }

    /// The lane of beats and the beat at hand, under the timeline.
    pub(super) fn beat_rows(&mut self, ui: &mut Ui, track: Rect) {
        if self.beats.list.is_empty() || !self.any_ready() {
            return;
        }
        let tr = self.tr();
        let span = (track.left(), track.right());
        ui.add_space(2.0);
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), LANE_H), Sense::hover());
        self.beat_header(ui, Rect::from_min_max(row.min, pos2(span.0 - 16.0, row.max.y)));
        let lane = Rect::from_min_max(pos2(span.0, row.top()), pos2(span.1, row.bottom()));
        self.beat_lane(ui, lane);
        let (info, _) = ui.allocate_exact_size(vec2(ui.available_width(), INFO_H), Sense::hover());
        let left = Rect::from_min_max(info.min, pos2(span.0 - 16.0, info.max.y));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(left).layout(Layout::right_to_left(Align::Center)));
        child.spacing_mut().item_spacing.x = 2.0;
        if widgets::icon_button(&mut child, Icon::StepFwd, 24.0, tr.beat_next).clicked() {
            self.step_beat(1);
        }
        if widgets::icon_button(&mut child, Icon::StepBack, 24.0, tr.beat_prev).clicked() {
            self.step_beat(-1);
        }
        let right = Rect::from_min_max(pos2(span.0, info.top()), pos2(span.1, info.bottom()));
        self.beat_info(ui, right);
    }

    /// Title, what the checks found so far, and the sync switch.
    fn beat_header(&mut self, ui: &mut Ui, r: Rect) {
        let tr = self.tr();
        let p = ui.painter();
        let cy = r.center().y + 4.0;
        let title = p.layout_no_wrap(tr.beats.to_owned(), semibold(13.0), TEXT);
        let mut x = r.left() + 6.0;
        let tw = title.size().x;
        p.galley(pos2(x, cy - title.size().y / 2.0), title, TEXT);
        x += tw + 10.0;
        let mut tip = Vec::new();
        for c in Check::ALL {
            let n = self.beats.list.iter().filter(|b| b.state == c).count();
            tip.push(format!("{}: {n}", check_name(tr, c)));
            if n == 0 {
                continue;
            }
            p.circle_filled(pos2(x + 3.0, cy), 3.0, check_color(c));
            let g = p.layout_no_wrap(n.to_string(), regular(12.0), TEXT_DIM);
            let gw = g.size().x;
            p.galley(pos2(x + 9.0, cy - g.size().y / 2.0), g, TEXT_DIM);
            x += 9.0 + gw + 8.0;
        }
        let counts = Rect::from_min_max(pos2(r.left(), r.top()), pos2(x, r.bottom()));
        ui.interact(counts, Id::unique("beat-counts"), Sense::hover()).on_hover_text(tip.join("\n"));

        // The sync switch, at the right of the space.
        let on = self.beats.sync;
        let works = on && self.beat_sync().is_some();
        let g = ui.painter().layout_no_wrap(tr.beat_sync.to_owned(), semibold(12.0), TEXT);
        let w = g.size().x + 18.0;
        let chip = Rect::from_min_size(pos2((r.right() - w).max(x + 6.0), cy - 11.0), vec2(w, 22.0));
        let resp = ui.interact(chip, Id::unique("beat-sync"), Sense::click());
        let (fill_c, text_c) = match (on, works) {
            (true, true) => (ACCENT.gamma_multiply(if resp.hovered() { 0.34 } else { 0.24 }), ACCENT_TEXT),
            (true, false) => (FIELD, TEXT_DIM),
            _ => (if resp.hovered() { FIELD_HOVER } else { FIELD }, TEXT_DIM),
        };
        let p = ui.painter();
        p.rect_filled(chip, 11.0, fill_c);
        if on && !works {
            p.rect_stroke(chip, 11.0, Stroke::new(1.0, ACCENT.gamma_multiply(0.5)), StrokeKind::Inside);
        }
        p.galley_with_override_text_color(chip.center() - g.size() / 2.0, g, text_c);
        let tip = if on && !works { format!("{}\n\n{}", tr.beat_sync_tip, tr.beat_sync_none) } else { tr.beat_sync_tip.to_owned() };
        if resp.on_hover_text(tip).on_hover_cursor(CursorIcon::PointingHand).clicked() {
            self.toggle_beat_sync();
        }
    }

    /// Each beat on the timeline's scale: on A above, on B below; a lost one outlined where
    /// it should be on B.
    fn beat_lane(&mut self, ui: &mut Ui, lane: Rect) {
        let tr = self.tr();
        let total = self.total();
        if total <= 0.0 {
            return;
        }
        let resp = ui.interact(lane, Id::unique("beat-lane"), Sense::click());
        let x_of = |t: f64| lane.left() + lane.width() * (t / total).clamp(0.0, 1.0) as f32;
        let clocks = [self.clock(0), self.clock(1)];
        let current = self.current_beat();
        let (ya, yb) = (lane.top() + 17.0, lane.top() + 23.5);
        // Each beat's bars: (x0, x1) on A, on B, and where it should be on B.
        let mut bars: Vec<[Option<(f32, f32)>; 3]> = Vec::new();
        for (i, b) in self.beats.list.iter().enumerate() {
            let mut out = [None; 3];
            for slot in 0..2 {
                let s = &self.slots[slot];
                let (Some(info), true) = (s.info(), self.in_use(slot)) else { continue };
                let seg = |r: [i64; 2]| {
                    let (t0, t1) = (clocks[slot].t_of(info.frame_time(r[0])), clocks[slot].t_of(info.frame_time(r[1] + 1)));
                    let (x0, x1) = (x_of(t0), x_of(t1));
                    (x0, x1.max(x0 + 2.0))
                };
                if let Some(r) = b.on(slot) {
                    out[slot] = Some(seg(r));
                } else if slot == 1 && b.state == Check::Lost {
                    out[2] = Some(seg(beats::expected(&self.beats.list, i, 1, info.last_frame())));
                }
            }
            bars.push(out);
        }
        let hover = resp.hover_pos().and_then(|h| {
            let near = |s: &Option<(f32, f32)>| s.map(|(a, b)| if h.x >= a - 3.0 && h.x <= b + 3.0 { 0.0 } else { (h.x - a).abs().min((h.x - b).abs()) });
            bars.iter()
                .enumerate()
                .filter_map(|(i, bs)| bs.iter().filter_map(near).reduce(f32::min).map(|d| (i, d)))
                .filter(|(_, d)| *d <= 3.0)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i)
        });

        let p = ui.painter();
        p.line_segment([pos2(lane.left(), yb - 3.0), pos2(lane.right(), yb - 3.0)], Stroke::new(1.0, TRACK));
        let mut label_end = f32::MIN;
        for (i, b) in self.beats.list.iter().enumerate() {
            let hot = Some(i) == current || Some(i) == hover;
            let c = check_color(b.state);
            if let Some((x0, x1)) = bars[i][0] {
                p.rect_filled(Rect::from_min_max(pos2(x0, ya - 2.0), pos2(x1, ya + 1.5)), 1.0, c.gamma_multiply(if hot { 0.9 } else { 0.5 }));
            }
            if let Some((x0, x1)) = bars[i][1] {
                p.rect_filled(Rect::from_min_max(pos2(x0, yb - 2.5), pos2(x1, yb + 2.5)), 1.5, c.gamma_multiply(if hot { 1.0 } else { 0.8 }));
            }
            if let Some((x0, x1)) = bars[i][2] {
                p.rect_stroke(Rect::from_min_max(pos2(x0, yb - 2.5), pos2(x1, yb + 2.5)), 1.5, Stroke::new(1.0, c.gamma_multiply(0.8)), StrokeKind::Inside);
            }
            // The id over the beat, where there is room.
            let Some(x) = bars[i][1].or(bars[i][2]).or(bars[i][0]).map(|s| s.0) else { continue };
            let g = p.layout_no_wrap(b.id.clone(), if hot { semibold(11.0) } else { regular(11.0) }, TEXT);
            if x >= label_end || hot {
                let gw = g.size().x;
                let x = x.min(lane.right() - gw);
                p.galley_with_override_text_color(pos2(x, lane.top() + 1.0), g, if hot { TEXT } else { TEXT_DIM });
                label_end = x + gw + 6.0;
            }
        }
        let px = x_of(self.t);
        p.line_segment([pos2(px, lane.top() + 13.0), pos2(px, lane.bottom())], Stroke::new(1.0, TEXT.gamma_multiply(0.45)));

        if let Some(i) = hover {
            let b = &self.beats.list[i];
            let mut lines = vec![format!("{}{} · {}", b.id, if b.kind.is_empty() { String::new() } else { format!(" · {}", b.kind) }, check_name(tr, b.state))];
            if !b.text.is_empty() {
                lines.push(b.text.clone());
            }
            lines.push(self.beat_frames_text(i));
            if !b.note.is_empty() {
                lines.push(format!("{}{}", if b.author.is_empty() { String::new() } else { format!("{}: ", b.author) }, b.note));
            }
            let n = self.layers.list.iter().filter(|l| l.beat.eq_ignore_ascii_case(&b.id)).count();
            if n > 0 {
                lines.push(fill(tr.beat_comments, &[&n]));
            }
            resp.clone().on_hover_ui(|ui| {
                ui.set_max_width(420.0);
                ui.label(lines.join("\n"));
            });
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if resp.clicked() {
            if let Some(i) = hover {
                self.go_to_beat(i, None);
            }
        }
        if resp.secondary_clicked() {
            self.beats.menu = hover;
        }
        let menu = self.beats.menu;
        resp.context_menu(|ui| {
            let Some(i) = menu.filter(|&i| i < self.beats.list.len()) else {
                ui.close();
                return;
            };
            self.beat_menu(ui, i);
        });
    }

    fn beat_menu(&mut self, ui: &mut Ui, i: usize) {
        let tr = self.tr();
        let b = self.beats.list[i].clone();
        ui.label(RichText::new(&b.id).strong());
        for c in Check::ALL {
            if widgets::menu_item(ui, None, check_name(tr, c), "", b.state == c).clicked() {
                self.set_check(i, c);
            }
        }
        if self.slots[1].ready() {
            ui.separator();
            if widgets::menu_item(ui, Some(Icon::MarkIn), tr.beat_b_start, "", false).clicked() {
                self.link_here(i, false);
            }
            if widgets::menu_item(ui, Some(Icon::MarkOut), tr.beat_b_end, "", false).clicked() {
                self.link_here(i, true);
            }
            if b.b.is_some() && widgets::menu_item(ui, None, tr.beat_unlink, "", false).clicked() {
                self.beats.list[i].b = None;
            }
        }
    }

    /// "A 240–479 · B 1200–1500" (or where it should be on B).
    fn beat_frames_text(&self, i: usize) -> String {
        let tr = self.tr();
        let b = &self.beats.list[i];
        let mut parts = Vec::new();
        if let Some(r) = b.a {
            parts.push(format!("A {}–{}", r[0], r[1]));
        }
        match b.b {
            Some(r) => parts.push(format!("B {}–{}", r[0], r[1])),
            None => match self.slots[1].info() {
                Some(info) => {
                    let e = beats::expected(&self.beats.list, i, 1, info.last_frame());
                    parts.push(fill(tr.beat_expected, &[&e[0], &e[1]]));
                }
                None => parts.push(format!("B {}", tr.beat_not_on_b)),
            },
        }
        parts.join(" · ")
    }

    /// The beat at hand: id, what the check found (chips that set it), the anchor, the frames.
    fn beat_info(&mut self, ui: &mut Ui, r: Rect) {
        let tr = self.tr();
        let Some(i) = self.current_beat() else {
            ui.painter().text(pos2(r.left(), r.center().y), egui::Align2::LEFT_CENTER, tr.beat_hint, regular(12.0), TEXT_FAINT);
            return;
        };
        let b = self.beats.list[i].clone();
        let frames = self.beat_frames_text(i);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(Layout::left_to_right(Align::Center)));
        let ui = &mut child;
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(RichText::new(&b.id).font(semibold(13.0)).color(TEXT));
        if !b.kind.is_empty() {
            ui.label(RichText::new(&b.kind).font(regular(12.0)).color(TEXT_FAINT));
        }
        for c in Check::ALL {
            if check_chip(ui, check_name(tr, c), b.state == c, check_color(c)).clicked() {
                self.set_check(i, c);
            }
        }
        // The frames at the right when there is room for the anchor too; else on hover.
        let fg = ui.painter().layout_no_wrap(frames.clone(), regular(12.0), TEXT_FAINT);
        let with_frames = ui.available_width() - fg.size().x - 12.0 >= 280.0;
        let room = if with_frames { ui.available_width() - fg.size().x - 12.0 } else { ui.available_width() };
        let mut text = b.text.clone();
        if !b.note.is_empty() {
            text = format!("{} — {}", b.note, text);
        }
        let tip = format!("{}\n{frames}", if b.note.is_empty() { b.text.clone() } else { format!("{}\n{}", b.note, b.text) });
        ui.allocate_ui_with_layout(vec2(room.max(0.0), INFO_H), Layout::left_to_right(Align::Center), |ui| {
            ui.add(Label::new(RichText::new(text).font(regular(12.5)).color(TEXT_DIM)).truncate().show_tooltip_when_elided(false)).on_hover_text(tip);
        });
        if with_frames {
            let p = ui.painter();
            p.galley(pos2(r.right() - fg.size().x, r.center().y - fg.size().y / 2.0), fg, TEXT_FAINT);
        }
    }
}

/// A small pill: the state of a beat, filled with its colour when it is the one.
fn check_chip(ui: &mut Ui, text: &str, on: bool, color: Color32) -> egui::Response {
    let g = ui.painter().layout_no_wrap(text.to_owned(), if on { semibold(12.0) } else { regular(12.0) }, TEXT);
    let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 14.0, 20.0), Sense::click());
    let p = ui.painter();
    let (fill_c, text_c) = if on {
        (color.gamma_multiply(0.3), TEXT)
    } else if resp.hovered() {
        (FIELD_HOVER, TEXT)
    } else {
        (FIELD, TEXT_DIM)
    };
    p.rect_filled(rect, 10.0, fill_c);
    if on {
        p.rect_stroke(rect, 10.0, Stroke::new(1.0, color.gamma_multiply(0.8)), StrokeKind::Inside);
    }
    p.galley_with_override_text_color(rect.center() - g.size() / 2.0, g, text_c);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}
