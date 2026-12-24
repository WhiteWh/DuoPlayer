//! Beats on screen (see `crate::beats`): a lane under the timeline with each beat where it is
//! on A and on B, coloured by what the check found; the beat at hand with its anchor and
//! state; going from beat to beat; and A following B beat by beat (the sync).

use eframe::egui::{self, Align, Color32, CursorIcon, Id, Label, Layout, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

use super::App;
use crate::beats::{self, Beat, Check, Sync};
use crate::compare::{Cut, Gaps, Settings};
use crate::i18n::{Tr, fill};
use crate::layers::{Layer, Mark, State, Tool};
use crate::project::ViewMode;
use crate::theme::*;
use crate::widgets::{self, Icon};

const LANE_H: f32 = 30.0;
const INFO_H: f32 = 26.0;
const BROKEN: Color32 = Color32::from_rgb(0xF5, 0xC5, 0x42);
/// Comments by agents, told apart from yours.
const AGENT: Color32 = Color32::from_rgb(0xC0, 0x9B, 0xFF);
/// The head line of a comment in a ticket: who, video, frames, state.
const COMMENT_HEAD: f32 = 18.0;

#[derive(Default)]
pub struct BeatsState {
    pub list: Vec<Beat>,
    /// B leads and A follows it beat by beat.
    pub sync: bool,
    /// The comparison beat by beat (see `crate::compare`).
    pub compare: crate::compare::Settings,
    /// The beat last gone to, and the playhead then: it stays the beat at hand until the
    /// playhead moves.
    pub active: Option<(String, f64)>,
    /// The beat a right click opened the menu for.
    menu: Option<usize>,
    /// The left panel shows the beats instead of the clips.
    pub tab: bool,
    filter: Filter,
    /// The beat whose note is being written, and the text so far.
    note_edit: Option<(String, String)>,
    /// The beat the panel last scrolled to.
    shown: Option<String>,
    /// A comment being typed on the beat at hand.
    draft: Option<Draft>,
}

struct Draft {
    beat: String,
    text: String,
    slot: usize,
}

/// A comment about a beat, as its ticket lists it.
struct BeatComment {
    id: u64,
    slot: usize,
    author: String,
    mine: bool,
    from: i64,
    to: i64,
    state: State,
    text: String,
    tip: String,
}

impl BeatComment {
    fn of(l: &Layer, tr: &Tr) -> Self {
        let text: Vec<&str> = l.marks.iter().filter(|m| m.tool == Tool::Text).map(|m| m.text.as_str()).collect();
        let text = if text.is_empty() { if l.name.is_empty() { format!("#{}", l.id) } else { l.name.clone() } } else { text.join("\n") };
        let who = if l.author.is_empty() { tr.you.to_owned() } else { l.author.clone() };
        let mut tip = format!("{who} · {} {}–{}\n{text}", SLOT_NAMES[l.slot], l.from, l.to);
        for r in &l.replies {
            tip.push_str(&format!("\n\n{}: {}", if r.author.is_empty() { tr.you } else { r.author.as_str() }, r.text));
        }
        Self { id: l.id, slot: l.slot, author: l.author.clone(), mine: l.author.is_empty(), from: l.from, to: l.to, state: l.state, text, tip }
    }
}

/// Which beats the panel lists.
#[derive(Clone, Copy, Default, PartialEq)]
enum Filter {
    #[default]
    All,
    Pending,
    Problems,
}

impl Filter {
    fn keeps(self, c: Check) -> bool {
        match self {
            Filter::All => true,
            Filter::Pending => c == Check::Pending,
            Filter::Problems => matches!(c, Check::Lost | Check::Broken),
        }
    }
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
    map: Map,
    /// Where the video ends on the timeline.
    pub(super) len: f64,
}

#[derive(Clone)]
enum Map {
    /// From its start at its speed.
    Linear,
    /// A following B: the sync, B's start and speed.
    Follows(Sync, f64, f64),
    /// The comparison beat by beat, and which video.
    Cut(std::rc::Rc<Cut>, usize),
}

impl Clock {
    /// Whether the video's time is not simply its start plus the timeline's time.
    pub(super) fn synced(&self) -> bool {
        !matches!(self.map, Map::Linear)
    }

    /// Timeline time of media time `m`.
    pub(super) fn t_of(&self, m: f64) -> f64 {
        match &self.map {
            Map::Follows(s, bs, bv) => (s.b_at(m) - bs) / bv,
            Map::Cut(c, slot) => c.t_of(*slot, m),
            Map::Linear => (m - self.start) / self.speed,
        }
    }

    /// Media time at timeline time `t`, kept on the timeline.
    pub(super) fn media_of(&self, t: f64) -> f64 {
        self.media_raw(t.clamp(0.0, self.len))
    }

    /// Media time at timeline time `t`, which may lie off the timeline.
    pub(super) fn media_raw(&self, t: f64) -> f64 {
        match &self.map {
            Map::Follows(s, bs, bv) => s.a_at(bs + t * bv).0,
            Map::Cut(c, slot) => c.media(*slot, t).0,
            Map::Linear => self.start + t * self.speed,
        }
    }
}

impl App {
    /// A following B beat by beat, when the sync is on and a beat is found on both.
    pub(super) fn beat_sync(&self) -> Option<Sync> {
        if !self.beats.sync || self.mode == ViewMode::Single || self.beats.compare.on {
            return None;
        }
        let (a, b) = (&self.slots[0], &self.slots[1]);
        Sync::new(&self.beats.list, a.info()?, b.info()?, (a.start, a.end), b.start)
    }

    /// The comparison beat by beat, when it is on and there is a beat to show.
    pub(super) fn compare_cut(&self) -> Option<Cut> {
        let s = &self.beats.compare;
        if !s.on || self.mode == ViewMode::Single {
            return None;
        }
        let (a, b) = (&self.slots[0], &self.slots[1]);
        Cut::new(&self.beats.list, [a.info()?, b.info()?], [[a.start, a.end], [b.start, b.end]], s)
    }

    pub(super) fn clock(&self, i: usize) -> Clock {
        let s = &self.slots[i];
        if let Some(cut) = self.compare_cut() {
            let len = cut.total();
            return Clock { start: s.start, speed: s.speed, map: Map::Cut(std::rc::Rc::new(cut), i), len };
        }
        let map = match self.beat_sync() {
            Some(sync) if i == 0 => Map::Follows(sync, self.slots[1].start, self.slots[1].speed),
            _ => Map::Linear,
        };
        let mut c = Clock { start: s.start, speed: s.speed, map, len: s.length() };
        if c.synced() {
            c.len = c.t_of(s.end).max(0.0);
        }
        c
    }

    /// Media time of video `i` at timeline time `t`, and whether it stands still there (at its
    /// end, or A waiting for B to reach the next beat).
    pub(super) fn slot_media(&self, i: usize, t: f64) -> (f64, bool) {
        if let Some(cut) = self.compare_cut() {
            return cut.media(i, t.max(0.0));
        }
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
        if let Some(cut) = self.compare_cut() {
            return Some(cut.total());
        }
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
        if let Some(cut) = self.compare_cut() {
            return cut.pieces.iter().find(|p| p.beat == Some(i)).map(|p| p.t0);
        }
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
        // Comparing: the beat's piece, where it starts on both.
        let piece = self.compare_cut().and_then(|c| c.pieces.iter().find(|p| p.beat == Some(i)).map(|p| p.t0));
        let t = piece.unwrap_or_else(|| self.clock(slot).t_of(media));
        self.set_t(t);
        self.beats.active = Some((id, self.t));
    }

    /// Goes to beat `i` as a pair: when nothing would line A and B up on it (no sync by beats,
    /// no comparison), the comparison comes on, so both start the beat together; when the
    /// comparison leaves the beat out, it shows the beat on its own.
    pub(super) fn show_beat(&mut self, i: usize) {
        let pairs = self.mode != ViewMode::Single
            && self.beats.list.get(i).is_some_and(|b| b.a.is_some())
            && self.slots[0].ready()
            && self.slots[1].ready()
            && self.beat_sync().is_none();
        if pairs {
            let id = self.beats.list[i].id.clone();
            if !self.beats.compare.on {
                self.beats.compare.on = true;
                self.beats.compare.solo = None;
            }
            let shown = self.compare_cut().is_some_and(|c| c.pieces.iter().any(|p| p.beat == Some(i)));
            if !shown {
                self.beats.compare.solo = Some(id);
            }
            self.last_tick = None;
        }
        self.go_to_beat(i, None);
    }

    /// The beat at hand: the one last gone to while the playhead stays there, else the one
    /// under the playhead (on B first).
    pub(super) fn current_beat(&self) -> Option<usize> {
        let pinned = self.beats.active.as_ref().filter(|(_, t)| (t - self.t).abs() < 1e-6).and_then(|(id, _)| beats::find(&self.beats.list, id));
        if let Some(cut) = self.compare_cut() {
            return pinned.or(cut.pieces[cut.at(self.t)].beat);
        }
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
        self.show_beat(i);
    }

    /// Changes the comparison (None: on or off), keeping the moment shown on B (on A without B).
    pub(super) fn set_compare(&mut self, new: Option<Settings>) {
        let slot = if self.slots[1].ready() { 1 } else { 0 };
        let m = self.slot_media(slot, self.t).0;
        let s = new.unwrap_or_else(|| {
            let mut s = self.beats.compare.clone();
            s.on = !s.on;
            if !s.on {
                s.solo = None;
            }
            s
        });
        if s.on && self.mode == ViewMode::Single {
            self.mode = ViewMode::SideBySide;
        }
        self.beats.compare = s;
        let t = self.clock(slot).t_of(m);
        self.set_t(t);
        self.last_tick = None;
    }

    /// Beat `i` on A and B, over and over, from the start.
    pub(super) fn compare_beat(&mut self, i: usize) {
        let Some(id) = self.beats.list.get(i).map(|b| b.id.clone()) else { return };
        if self.mode == ViewMode::Single {
            self.mode = ViewMode::SideBySide;
        }
        self.beats.compare = Settings { on: true, solo: Some(id), ..self.beats.compare.clone() };
        self.set_t(0.0);
        self.playing = self.compare_cut().is_some();
        self.last_tick = None;
    }

    /// The comparison switch and its settings, in the row under the beats.
    fn compare_controls(&mut self, ui: &mut Ui) {
        let tr = self.tr();
        let s = self.beats.compare.clone();
        let works = s.on && self.compare_cut().is_some();
        let resp = widgets::icon_button(ui, Icon::Chevron, 22.0, tr.compare_options);
        egui::Popup::menu(&resp).width(300.0).show(|ui| self.compare_menu(ui));
        let no_problems = s.on && s.problems && self.compare_cut().is_some_and(|c| c.no_problems);
        let label = match &s.solo {
            Some(id) if s.on => fill(tr.compare_solo, &[id]),
            _ if no_problems => format!("{} · {}", tr.compare, tr.compare_no_problems),
            _ => tr.compare.to_owned(),
        };
        let chip = check_chip(ui, &label, s.on, if works { ACCENT } else { TEXT_FAINT });
        let tip = if s.on && !works {
            format!("{}\n\n{}", tr.compare_tip, tr.compare_none)
        } else if no_problems {
            format!("{}\n\n{}", tr.compare_tip, tr.compare_no_problems_tip)
        } else {
            tr.compare_tip.to_owned()
        };
        if chip.on_hover_text(tip).clicked() {
            self.set_compare(None);
        }
    }

    fn compare_menu(&mut self, ui: &mut Ui) {
        let tr = self.tr();
        let old = self.beats.compare.clone();
        let mut s = old.clone();
        if widgets::menu_item(ui, None, tr.compare, "C", s.on).clicked() {
            self.set_compare(None);
            return;
        }
        ui.separator();
        ui.label(RichText::new(tr.compare_gaps).font(regular(12.0)).color(TEXT_FAINT));
        for (g, name) in [(Gaps::Fit, tr.compare_gaps_fit), (Gaps::Cut, tr.compare_gaps_cut), (Gaps::Keep, tr.compare_gaps_keep)] {
            if widgets::menu_item(ui, None, name, "", s.gaps == g).clicked() {
                s.gaps = g;
            }
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            ui.label(RichText::new(tr.compare_cap).font(regular(12.0)).color(TEXT_FAINT));
            for c in crate::compare::CAPS {
                if check_chip(ui, &widgets::fmt_speed(c), s.cap == c, ACCENT).clicked() {
                    s.cap = c;
                }
            }
        });
        ui.separator();
        if widgets::menu_item(ui, None, tr.compare_problems, "", s.problems).clicked() {
            s.problems = !s.problems;
            s.solo = None;
        }
        if (s.solo.is_some() || !s.beats.is_empty()) && widgets::menu_item(ui, None, tr.compare_all_beats, "", false).clicked() {
            s.solo = None;
            s.beats.clear();
        }
        if s != old {
            s.on = true;
            self.set_compare(Some(s));
        }
    }

    /// While comparing: the beat, how fast video `idx` plays it, and whether it waits.
    pub(super) fn compare_tag(&self, idx: usize) -> Option<String> {
        let cut = self.compare_cut()?;
        let k = cut.at(self.t);
        Some(self.piece_tag(&cut, k, idx, cut.waits(idx, self.t)))
    }

    /// Piece `k`'s beat, how fast video `idx` plays it, and whether it waits.
    fn piece_tag(&self, cut: &Cut, k: usize, idx: usize, waits: bool) -> String {
        let tr = self.tr();
        let p = &cut.pieces[k];
        let mut parts = Vec::new();
        if let Some(b) = p.beat.and_then(|i| self.beats.list.get(i)) {
            parts.push(b.id.clone());
        }
        let v = p.speed[idx];
        parts.push(if v <= 0.0 { tr.compare_still.to_owned() } else { widgets::fmt_speed((v * 10.0).round() / 10.0) });
        if waits {
            parts.push(tr.compare_waits.to_owned());
        }
        parts.join(" · ")
    }

    /// What piece `k` says over B: a beat not found there, or broken (colour, dashed, text).
    fn piece_alert(&self, cut: &Cut, k: usize) -> Option<(Color32, bool, String)> {
        let tr = self.tr();
        let p = &cut.pieces[k];
        let b = self.beats.list.get(p.beat?)?;
        let (color, dashed, mut text) = if p.expected {
            let r = p.range[1];
            let at = if r[1] - r[0] < 0.05 { short_time(r[0]) } else { format!("{}–{}", short_time(r[0]), short_time(r[1])) };
            (DANGER, true, fill(if b.state == Check::Lost { tr.compare_lost } else { tr.compare_unfound }, &[&b.id, &at]))
        } else if b.state == Check::Broken {
            (BROKEN, false, fill(tr.compare_broken, &[&b.id]))
        } else {
            return None;
        };
        if !b.note.is_empty() {
            text = format!("{text}\n{}", b.note);
        }
        Some((color, dashed, text))
    }

    /// Video `idx` of an export following the comparison: for each piece, its label (and
    /// over B the outline and words of a beat lost or broken), while it plays and while it waits.
    pub(super) fn compare_follow(&self, cut: std::sync::Arc<Cut>, idx: usize) -> crate::export::Follow {
        let rgba = |c: Color32| [c.r(), c.g(), c.b(), 255];
        let text = |at: [f32; 2], color: [u8; 4], size: f32, t: String| Mark { tool: Tool::Text, points: vec![at], color, width: size, text: t, basis: None };
        let marks = (0..cut.pieces.len())
            .map(|k| {
                [false, true].map(|waits| {
                    // At the top right (a box is kept inside the picture), out of the way of
                    // comments, which mostly start at the left.
                    let mut out = vec![text([0.99, 0.025], rgba(SLOT_COLORS[idx]), 0.04, format!("{} {}", SLOT_NAMES[idx], self.piece_tag(&cut, k, idx, waits)))];
                    if let Some((color, _, words)) = self.piece_alert(&cut, k).filter(|_| idx == 1) {
                        out.push(Mark { tool: Tool::Rect, points: vec![[0.004, 0.006], [0.996, 0.994]], color: rgba(color), width: 0.008, text: String::new(), basis: None });
                        let lines = words.lines().count() as f32;
                        out.push(text([0.03, (0.93 - lines * 0.05).max(0.1)], rgba(color), 0.036, words));
                    }
                    out
                })
            })
            .collect();
        crate::export::Follow { cut, slot: idx, marks }
    }

    /// Over B while comparing: a beat not found there outlined where it should be, a broken
    /// one outlined too, with what the check found.
    pub(super) fn compare_overlay(&self, ui: &Ui, rects: [Option<Rect>; 2], area: Rect) {
        let Some(cut) = self.compare_cut() else { return };
        let Some(r) = rects[1] else { return };
        let Some((color, dashed, text)) = self.piece_alert(&cut, cut.at(self.t)) else { return };
        let r = r.intersect(area).shrink(3.0);
        if r.width() < 20.0 || r.height() < 20.0 {
            return;
        }
        let painter = ui.painter_at(area);
        let stroke = Stroke::new(3.0, color);
        if dashed {
            let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
            painter.extend(egui::Shape::dashed_line(&pts, stroke, 12.0, 7.0));
        } else {
            painter.rect_stroke(r, 2.0, stroke, StrokeKind::Inside);
        }
        let g = painter.layout(text, semibold(13.0), TEXT, (r.width() - 48.0).max(60.0));
        let plate = Rect::from_center_size(pos2(r.center().x, r.bottom() - 22.0 - g.size().y / 2.0), g.size() + vec2(24.0, 14.0));
        painter.rect(plate, 8.0, Color32::from_black_alpha(200), Stroke::new(1.5, color), StrokeKind::Inside);
        painter.galley(plate.min + vec2(12.0, 7.0), g, TEXT);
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
        child.add_space(8.0);
        self.compare_controls(&mut child);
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
        let cut = self.compare_cut();
        for (i, b) in self.beats.list.iter().enumerate() {
            // Comparing: where its piece is, on both.
            if let Some(cut) = &cut {
                let mut out = [None; 3];
                if let Some(p) = cut.pieces.iter().find(|p| p.beat == Some(i)) {
                    let x0 = x_of(p.t0);
                    let end = |slot: usize| {
                        let v = p.speed[slot];
                        let len = p.range[slot][1] - p.range[slot][0];
                        x_of(p.t0 + if v > 0.0 { (len / v).min(p.dur) } else { p.dur }).max(x0 + 2.0)
                    };
                    out[0] = Some((x0, end(0)));
                    out[if p.expected { 2 } else { 1 }] = Some((x0, end(1)));
                }
                bars.push(out);
                continue;
            }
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
        // Comparing: the stretches between beats shaded.
        if let Some(cut) = self.compare_cut() {
            for pc in cut.pieces.iter().filter(|pc| pc.beat.is_none()) {
                let (x0, x1) = (x_of(pc.t0), x_of(pc.t0 + pc.dur));
                p.rect_filled(Rect::from_min_max(pos2(x0, ya - 5.0), pos2(x1.max(x0 + 1.0), yb + 5.0)), 0.0, FIELD.gamma_multiply(0.7));
            }
        }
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
                self.show_beat(i);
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
        ui.set_max_width(260.0);
        ui.label(RichText::new(&b.id).strong());
        for c in Check::ALL {
            if widgets::menu_item(ui, None, check_name(tr, c), "", b.state == c).clicked() {
                self.set_check(i, c);
            }
        }
        if b.a.is_some() && self.slots[0].ready() && self.slots[1].ready() {
            ui.separator();
            let solo = self.beats.compare.on && self.beats.compare.solo.as_deref().is_some_and(|id| b.is(id));
            if widgets::menu_item(ui, Some(Icon::Loop), tr.compare_beat, "", solo).on_hover_text(tr.compare_beat_tip).clicked() {
                if solo {
                    self.set_compare(None);
                } else {
                    self.compare_beat(i);
                }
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
        ui.separator();
        if widgets::menu_item(ui, None, tr.beat_edit_note, "", false).clicked() {
            self.beats.note_edit = Some((b.id.clone(), b.note.clone()));
            self.beats.tab = true;
            self.library.panel = true;
        }
        for (slot, name) in [(0, "A"), (1, "B")] {
            if self.slots[slot].ready() && widgets::menu_item(ui, Some(Icon::Pen), &fill(tr.beat_comment_on, &[&name]), "", false).clicked() {
                self.comment_on_beat(i, slot);
            }
        }
        let about: Vec<(u64, usize, String)> = self
            .layers
            .list
            .iter()
            .filter(|l| l.beat.eq_ignore_ascii_case(&b.id))
            .map(|l| (l.id, l.slot, if l.name.is_empty() { format!("#{}", l.id) } else { l.name.clone() }))
            .collect();
        for (id, slot, name) in about {
            let label = fill(tr.beat_open_comment, &[&format!("{} {name}", ["A", "B"][slot])]);
            if widgets::menu_item(ui, None, &label, "", false).clicked() {
                self.go_to_beat(i, Some(slot));
                self.select_layer(id);
            }
        }
    }

    /// A new comment about beat `i` on its frames of video `slot`, ready to draw or type on.
    fn comment_on_beat(&mut self, i: usize, slot: usize) {
        let Some(r) = self.beat_range(i, slot) else { return };
        let id = self.beats.list[i].id.clone();
        self.go_to_beat(i, Some(slot));
        self.add_comment_layer(slot, r[0], r[1], &id);
        self.layers.open = true;
    }

    /// "0:50.0–1:05.0": the seconds of a range of frames on video `slot`.
    fn span_times(&self, slot: usize, r: [i64; 2]) -> String {
        match self.slots[slot].info() {
            Some(info) => format!("{}–{}", short_time(info.frame_time(r[0]) - info.first_pts), short_time(info.frame_time(r[1] + 1) - info.first_pts)),
            None => format!("{}–{}", r[0], r[1]),
        }
    }

    /// The tabs over the left panel when the clip has beats: its projects or clips, and its
    /// beats.
    pub(super) fn panel_tabs(&mut self, ui: &mut Ui) {
        let tr = self.tr();
        let n = self.beats.list.len();
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
        let mut x = row.left() + 2.0;
        for (beats, label, tip) in [(false, tr.projects.to_owned(), None), (true, format!("{} {n}", tr.beats), Some(tr.beats_tab_tip))] {
            let on = self.beats.tab == beats;
            let g = ui.painter().layout_no_wrap(label, if on { semibold(13.5) } else { regular(13.5) }, TEXT);
            let r = Rect::from_min_size(pos2(x, row.top()), vec2(g.size().x + 16.0, row.height()));
            let resp = ui.interact(r, Id::unique(("panel-tab", beats)), Sense::click());
            let p = ui.painter();
            let color = if on { TEXT } else if resp.hovered() { TEXT } else { TEXT_DIM };
            p.galley_with_override_text_color(pos2(r.left() + 8.0, r.center().y - g.size().y / 2.0 - 2.0), g, color);
            if on {
                p.rect_filled(Rect::from_min_max(pos2(r.left() + 6.0, r.bottom() - 3.0), pos2(r.right() - 6.0, r.bottom() - 1.0)), 1.0, ACCENT);
            }
            let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
            let resp = match tip {
                Some(t) => resp.on_hover_text(t),
                None => resp,
            };
            if resp.clicked() {
                self.beats.tab = beats;
            }
            x = r.right() + 2.0;
        }
        ui.painter().line_segment([pos2(row.left(), row.bottom()), pos2(row.right(), row.bottom())], Stroke::new(1.0, TRACK));
        ui.add_space(8.0);
    }

    /// The beats of the clip as a list of tickets: what to look for, where it is on A and B,
    /// what the check found. Click one to go to it; right click for its state, note, comments.
    pub(super) fn beats_panel(&mut self, ui: &mut Ui) {
        let tr = self.tr();
        let total = self.beats.list.len();
        let count = |f: Filter| self.beats.list.iter().filter(|b| f.keeps(b.state)).count();
        let (pending, problems) = (count(Filter::Pending), count(Filter::Problems));
        ui.label(RichText::new(fill(tr.beats_checked, &[&(total - pending), &total])).font(regular(12.5)).color(TEXT_DIM));
        // What the checks found, as a bar: there, broken, lost, then not checked.
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 4.0), Sense::hover());
        let p = ui.painter();
        p.rect_filled(r, 2.0, TRACK);
        let mut x = r.left();
        for c in [Check::Ok, Check::Broken, Check::Lost] {
            let n = self.beats.list.iter().filter(|b| b.state == c).count();
            if n > 0 && total > 0 {
                let w = r.width() * n as f32 / total as f32;
                p.rect_filled(Rect::from_min_size(pos2(x, r.top()), vec2(w, r.height())), 0.0, check_color(c));
                x += w;
            }
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (f, label, n, tip) in
                [(Filter::All, tr.filter_all, total, None), (Filter::Pending, tr.beat_filter_pending, pending, None), (Filter::Problems, tr.beat_filter_problems, problems, Some(tr.beat_filter_problems_tip))]
            {
                let resp = widgets::chip(ui, &format!("{label} {n}"), self.beats.filter == f);
                let resp = match tip {
                    Some(t) => resp.on_hover_text(t),
                    None => resp,
                };
                if resp.clicked() {
                    self.beats.filter = f;
                    self.beats.shown = None;
                }
            }
        });
        ui.add_space(6.0);

        let current = self.current_beat();
        let current_id = current.map(|i| self.beats.list[i].id.clone());
        let scroll = current_id.is_some() && current_id != self.beats.shown;
        if scroll {
            self.beats.shown = current_id.clone();
        }
        let filter = self.beats.filter;
        let rows: Vec<usize> = (0..total).filter(|&i| filter.keeps(self.beats.list[i].state)).collect();
        let mut go = None;
        egui::ScrollArea::vertical().id_salt("beats-panel").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for &i in &rows {
                let resp = self.beat_ticket(ui, i, Some(i) == current);
                if scroll && Some(i) == current {
                    resp.scroll_to_me(Some(Align::Center));
                }
                if resp.clicked() {
                    go = Some(i);
                }
                if resp.secondary_clicked() {
                    self.beats.menu = Some(i);
                }
                let menu = self.beats.menu;
                resp.context_menu(|ui| match menu.filter(|&m| m == i && m < self.beats.list.len()) {
                    Some(m) => self.beat_menu(ui, m),
                    None => ui.close(),
                });
            }
            if rows.is_empty() {
                ui.add_space(12.0);
                ui.label(RichText::new(tr.nothing_here).color(TEXT_FAINT));
            }
        });
        if let Some(i) = go {
            self.show_beat(i);
            self.beats.shown = Some(self.beats.list[i].id.clone());
        }
    }

    /// One beat in the panel: id, state, the anchor, where it is on A and B, the note, the
    /// comments about it (yours and agents'); on the beat at hand a field to add one.
    fn beat_ticket(&mut self, ui: &mut Ui, i: usize, current: bool) -> egui::Response {
        let tr = self.tr();
        let b = self.beats.list[i].clone();
        let width = ui.available_width();
        let inner = width - 22.0;
        let color = check_color(b.state);
        let p = ui.painter().clone();
        let wrapped = |text: String, font: egui::FontId, color: Color32, rows: usize, w: f32| {
            let mut job = egui::text::LayoutJob::simple(text, font, color, w);
            job.wrap.max_rows = rows;
            job.wrap.overflow_character = Some('…');
            p.layout_job(job)
        };
        let id_g = p.layout_no_wrap(b.id.clone(), semibold(13.5), TEXT);
        let state_g = p.layout_no_wrap(check_name(tr, b.state).to_owned(), semibold(12.0), color);
        let kind_g = (!b.kind.is_empty()).then(|| p.layout_no_wrap(b.kind.clone(), regular(12.0), TEXT_FAINT));
        let anchor_g = (!b.text.is_empty()).then(|| wrapped(b.text.clone(), regular(12.5), TEXT_DIM, 2, inner));
        // Where the beat is: with A, as one pair "A … ↔ B …", its frames under it.
        let b_range = b.b.or_else(|| self.slots[1].info().map(|info| beats::expected(&self.beats.list, i, 1, info.last_frame())));
        let b_times = match (b.b, b_range) {
            (Some(r), _) => self.span_times(1, r),
            (None, Some(e)) => format!("{} · {}", tr.beat_not_on_b, fill(tr.beat_expected_short, &[&self.span_times(1, e)])),
            (None, None) => tr.beat_not_on_b.to_owned(),
        };
        let where_text = match b.a {
            Some(r) => format!("A {}  ↔  B {b_times}", self.span_times(0, r)),
            None => format!("B {b_times}"),
        };
        let where_g = wrapped(where_text, regular(12.0), TEXT_DIM, 3, inner);
        let pair = b.a.is_some() && self.slots[0].ready() && self.slots[1].ready();
        let frames = match (b.a, b_range) {
            (Some(a), Some(r)) => format!("{}–{}  ↔  {}–{}{}", a[0], a[1], r[0], r[1], if b.b.is_none() { " ?" } else { "" }),
            (Some(a), None) => format!("{}–{}", a[0], a[1]),
            (None, Some(r)) => format!("{}–{}", r[0], r[1]),
            (None, None) => String::new(),
        };
        let pair_g = pair.then(|| p.layout_no_wrap(tr.beat_pair.to_owned(), regular(11.5), TEXT));
        let pair_w = pair_g.as_ref().map_or(0.0, |g| g.size().x + 30.0);
        let frames_g = wrapped(frames, regular(11.5), TEXT_FAINT, 1, inner - pair_w - 6.0);
        let frames_h = frames_g.size().y.max(if pair { 20.0 } else { 0.0 });
        let note = if b.note.is_empty() { None } else { Some(if b.author.is_empty() { b.note.clone() } else { format!("{}: {}", b.author, b.note) }) };
        let note_g = note.map(|n| wrapped(n, regular(12.5), TEXT, 3, inner));
        let comments: Vec<BeatComment> = self.layers.list.iter().filter(|l| l.beat.eq_ignore_ascii_case(&b.id)).map(|l| BeatComment::of(l, tr)).collect();
        let comment_gs: Vec<_> = comments.iter().map(|c| wrapped(c.text.clone(), regular(12.0), TEXT_DIM, 2, inner - 16.0)).collect();
        let editing = self.beats.note_edit.as_ref().is_some_and(|(id, _)| *id == b.id);

        let mut h = 8.0 + id_g.size().y + 2.0;
        for g in [&anchor_g, &Some(where_g.clone()), &note_g].into_iter().flatten() {
            h += g.size().y + 3.0;
        }
        h += frames_h + 3.0;
        let comments_top = h + 2.0;
        let comment_hs: Vec<f32> = comment_gs.iter().map(|g| COMMENT_HEAD + g.size().y + 8.0).collect();
        h += 2.0 + comment_hs.iter().map(|ch| ch + 3.0).sum::<f32>();
        let edit_h = if editing { 64.0 } else { 0.0 };
        let add_h = if current { 34.0 } else { 0.0 };
        h += 6.0 + edit_h + add_h;
        let (rect, resp) = ui.allocate_exact_size(vec2(width, h), Sense::click());
        let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
        let p = ui.painter().clone();
        if current {
            p.rect_filled(rect, 8.0, FIELD_ACTIVE);
        } else if resp.hovered() {
            p.rect_filled(rect, 8.0, FIELD_HOVER);
        }
        p.rect_filled(Rect::from_min_size(rect.min + vec2(4.0, 8.0), vec2(3.0, rect.height() - 16.0)), 1.5, color);
        let x = rect.left() + 16.0;
        let mut y = rect.top() + 8.0;
        let line_h = id_g.size().y;
        let id_w = id_g.size().x;
        p.galley(pos2(x, y), id_g, TEXT);
        if let Some(k) = kind_g {
            let room = rect.right() - 8.0 - state_g.size().x - 8.0 - (x + id_w + 8.0);
            if k.size().x <= room {
                p.galley(pos2(x + id_w + 8.0, y + (line_h - k.size().y) / 2.0), k, TEXT_FAINT);
            }
        }
        p.galley(pos2(rect.right() - 8.0 - state_g.size().x, y + (line_h - state_g.size().y) / 2.0), state_g, color);
        y += line_h + 2.0;
        let mut play_pair = false;
        for (k, g, c) in [(0, anchor_g, TEXT_DIM), (1, Some(where_g), TEXT_DIM), (2, note_g, TEXT)] {
            if let Some(g) = g {
                let gh = g.size().y;
                p.galley(pos2(x, y), g, c);
                y += gh + 3.0;
            }
            if k != 1 {
                continue;
            }
            // The frames, and a button to play the pair.
            p.galley(pos2(x, y + (frames_h - frames_g.size().y) / 2.0), frames_g.clone(), TEXT_FAINT);
            if let Some(g) = pair_g.clone() {
                let on = self.beats.compare.on && self.beats.compare.solo.as_deref().is_some_and(|id| b.is(id));
                let r = Rect::from_min_size(pos2(rect.right() - 8.0 - pair_w, y), vec2(pair_w, frames_h));
                let pr = ui.interact(r, Id::unique(("beat-pair", i)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tr.beat_pair_tip);
                let fill_c = if on { ACCENT.gamma_multiply(0.35) } else if pr.hovered() { FIELD_HOVER } else { Color32::from_black_alpha(60) };
                p.rect_filled(r, 10.0, fill_c);
                if on {
                    p.rect_stroke(r, 10.0, Stroke::new(1.0, ACCENT), StrokeKind::Inside);
                }
                widgets::paint_icon(&p, pos2(r.left() + 13.0, r.center().y), 5.5, if on { Icon::Pause } else { Icon::Play }, if on { ACCENT } else { TEXT });
                p.galley(pos2(r.left() + 23.0, r.center().y - g.size().y / 2.0), g, TEXT);
                if pr.clicked() {
                    play_pair = true;
                }
            }
            y += frames_h + 3.0;
        }
        if play_pair {
            let on = self.beats.compare.on && self.beats.compare.solo.as_deref().is_some_and(|id| b.is(id));
            if on {
                // Back to the whole comparison, at this beat.
                self.beats.compare.solo = None;
                self.show_beat(i);
            } else {
                self.compare_beat(i);
            }
            self.beats.shown = Some(b.id.clone());
        }

        // The comments about the beat: who, which video, frames, state, text. Click: go to it.
        let mut y = rect.top() + comments_top;
        let mut go_comment = None;
        for ((c, g), ch) in comments.iter().zip(comment_gs).zip(&comment_hs) {
            let r = Rect::from_min_size(pos2(x - 4.0, y), vec2(inner + 4.0, *ch));
            let cr = ui.interact(r, Id::unique(("beat-comment", c.id)), Sense::click());
            p.rect_filled(r, 6.0, if cr.hovered() { FIELD_HOVER } else { Color32::from_black_alpha(60) });
            let head = r.top() + 4.0 + COMMENT_HEAD / 2.0 - 2.0;
            // Who: you in the accent colour, an agent in violet with a mark.
            let (who, who_c) = if c.mine { (tr.you.to_owned(), ACCENT) } else { (c.author.clone(), AGENT) };
            let wg = p.layout_no_wrap(who, semibold(11.0), who_c);
            let mark_w = if c.mine { 0.0 } else { 10.0 };
            let pill = Rect::from_min_size(pos2(r.left() + 4.0, head - 8.0), vec2(wg.size().x + 10.0 + mark_w, 16.0));
            p.rect_filled(pill, 8.0, who_c.gamma_multiply(0.18));
            if !c.mine {
                let d = pos2(pill.left() + 9.0, head);
                p.add(egui::Shape::convex_polygon(vec![d + vec2(0.0, -3.5), d + vec2(3.5, 0.0), d + vec2(0.0, 3.5), d + vec2(-3.5, 0.0)], who_c, Stroke::NONE));
            }
            p.galley(pos2(pill.left() + 5.0 + mark_w, head - wg.size().y / 2.0), wg, who_c);
            widgets::badge(&p, pos2(pill.right() + 11.0, head), 6.5, c.slot);
            let fg = p.layout_no_wrap(format!("{}–{}", c.from, c.to), regular(11.5), TEXT_FAINT);
            p.galley(pos2(pill.right() + 22.0, head - fg.size().y / 2.0), fg, TEXT_FAINT);
            let sc = pos2(r.right() - 12.0, head);
            match c.state {
                State::Open => {
                    p.circle_stroke(sc, 4.5, Stroke::new(1.3, TEXT_DIM));
                }
                State::Fixed => {
                    p.circle_stroke(sc, 4.5, Stroke::new(1.4, ACCENT));
                    p.circle_filled(sc, 2.2, ACCENT);
                }
                State::Accepted => {
                    p.add(egui::Shape::line(vec![sc + vec2(-4.5, 0.0), sc + vec2(-1.3, 3.0), sc + vec2(4.5, -3.5)], Stroke::new(1.8, SUCCESS)));
                }
            }
            p.galley(pos2(r.left() + 8.0, r.top() + 4.0 + COMMENT_HEAD), g, TEXT_DIM);
            let tip = c.tip.clone();
            let cr = cr.on_hover_cursor(CursorIcon::PointingHand).on_hover_ui(move |ui| {
                ui.set_max_width(420.0);
                ui.label(tip);
            });
            if cr.clicked() {
                go_comment = Some(c.id);
            }
            y += ch + 3.0;
        }
        if let Some(id) = go_comment {
            self.go_to_comment(id);
            self.beats.active = Some((b.id.clone(), self.t));
        }

        if editing {
            let r = Rect::from_min_size(pos2(x, y + 2.0), vec2(inner, edit_h - 8.0));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(Layout::top_down(Align::Min)));
            let (mut done, mut cancel) = (false, false);
            if let Some((_, text)) = self.beats.note_edit.as_mut() {
                if child.input(|inp| inp.key_pressed(egui::Key::Enter) && !inp.modifiers.shift) {
                    child.input_mut(|inp| inp.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
                    done = true;
                }
                cancel = child.input(|inp| inp.key_pressed(egui::Key::Escape));
                let edit = child.add(egui::TextEdit::multiline(text).hint_text(tr.beat_note_hint).desired_rows(2).desired_width(inner).font(regular(12.5)));
                if !edit.has_focus() && !edit.lost_focus() {
                    edit.request_focus();
                }
                if edit.lost_focus() && !done && !cancel {
                    done = true;
                }
            }
            if cancel {
                self.beats.note_edit = None;
            } else if done {
                if let Some((id, text)) = self.beats.note_edit.take() {
                    if let Some(k) = beats::find(&self.beats.list, &id) {
                        self.beats.list[k].note = text.trim().to_owned();
                        self.beats.list[k].author.clear();
                    }
                }
            }
            y += edit_h;
        }

        // On the beat at hand: a comment in a line, on A or B.
        if current {
            self.quick_comment(ui, i, Rect::from_min_size(pos2(x - 4.0, y + 4.0), vec2(inner + 4.0, add_h - 6.0)));
        }

        let mut tip = vec![format!("{}{} · {}", b.id, if b.kind.is_empty() { String::new() } else { format!(" · {}", b.kind) }, check_name(tr, b.state))];
        if !b.text.is_empty() {
            tip.push(b.text.clone());
        }
        if !b.note.is_empty() {
            tip.push(b.note.clone());
        }
        resp.on_hover_ui(|ui| {
            ui.set_max_width(420.0);
            ui.label(tip.join("\n\n"));
        })
    }

    /// The field on the beat at hand: type a comment, pick A or B, Enter adds it on the beat's
    /// frames of that video, signed as yours.
    fn quick_comment(&mut self, ui: &mut Ui, i: usize, r: Rect) {
        let tr = self.tr();
        let id = self.beats.list[i].id.clone();
        if self.beats.draft.as_ref().is_none_or(|d| d.beat != id) {
            let slot = if self.slots[1].ready() { 1 } else { 0 };
            self.beats.draft = Some(Draft { beat: id.clone(), text: String::new(), slot });
        }
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(Layout::left_to_right(Align::Center)));
        child.spacing_mut().item_spacing.x = 4.0;
        let mut send = false;
        let mut pick = None;
        let slot = self.beats.draft.as_ref().map_or(1, |d| d.slot);
        for s in 0..2 {
            if !self.slots[s].ready() {
                continue;
            }
            let (br, resp) = child.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
            let p = child.painter();
            if s == slot {
                p.rect_filled(br, 6.0, SLOT_COLORS[s].gamma_multiply(0.3));
                p.rect_stroke(br, 6.0, Stroke::new(1.0, SLOT_COLORS[s]), StrokeKind::Inside);
            } else if resp.hovered() {
                p.rect_filled(br, 6.0, FIELD_HOVER);
            }
            p.text(br.center(), egui::Align2::CENTER_CENTER, SLOT_NAMES[s], semibold(12.0), if s == slot { TEXT } else { TEXT_DIM });
            if resp.on_hover_text(fill(tr.beat_comment_on, &[&SLOT_NAMES[s]])).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                pick = Some(s);
            }
        }
        let Some(d) = self.beats.draft.as_mut() else { return };
        if let Some(s) = pick {
            d.slot = s;
        }
        let edit = child.add(egui::TextEdit::singleline(&mut d.text).hint_text(tr.beat_quick_hint).desired_width(child.available_width()).font(regular(12.5)));
        if edit.lost_focus() && child.input(|inp| inp.key_pressed(egui::Key::Enter)) {
            send = true;
        }
        if send && !d.text.trim().is_empty() {
            let (text, slot) = (d.text.trim().to_owned(), d.slot);
            d.text.clear();
            self.add_beat_comment(i, slot, &text);
            edit.request_focus();
        }
    }

    /// Your comment about beat `i`, as text on its frames of video `slot`.
    fn add_beat_comment(&mut self, i: usize, slot: usize, text: &str) {
        let Some(r) = self.beat_range(i, slot) else { return };
        let id = self.beats.list[i].id.clone();
        let name: String = text.lines().next().unwrap_or("").chars().take(40).collect();
        // Under the text already shown on that video over these frames, so none covers another.
        let aspect = self.slots[slot].info().map_or(16.0 / 9.0, |i| i.width as f32 / i.height.max(1) as f32);
        let bottom = self
            .layers
            .list
            .iter()
            .filter(|l| l.slot == slot && l.visible && l.from <= r[1] && l.to >= r[0])
            .flat_map(|l| l.marks.iter().filter(|m| m.tool == Tool::Text))
            .map(|m| text_bottom(m, aspect))
            .fold(0.0f32, f32::max);
        let y = if bottom > 0.0 { (bottom + 0.012).min(0.9) } else { 0.06 };
        let mark = Mark { tool: Tool::Text, points: vec![[0.04, y]], color: self.layers.color, width: 0.04, text: text.to_owned(), basis: None };
        self.add_comment_layer(slot, r[0], r[1], &id);
        if let Some(l) = self.layers.list.last_mut() {
            l.name = name;
            l.marks.push(mark);
        }
    }

    /// Goes to the first frame of comment `id` on its video and makes it the one drawn on.
    pub(super) fn go_to_comment(&mut self, id: u64) {
        let Some(l) = self.layers.list.iter().find(|l| l.id == id) else { return };
        let (slot, from) = (l.slot, l.from);
        if let Some(info) = self.slots[slot].info() {
            let t = self.clock(slot).t_of(info.frame_time(from));
            if self.mode == ViewMode::Single {
                self.single = slot;
            }
            self.playing = false;
            self.set_t(t);
        }
        self.select_layer(id);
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

/// Roughly where a text comment's box ends, as a fraction of the picture's height: its lines,
/// wrapped as they are drawn, in a picture `aspect` times as wide as it is tall.
fn text_bottom(m: &Mark, aspect: f32) -> f32 {
    let at = m.points.first().copied().unwrap_or([0.0, 0.0]);
    let room = crate::layers::text_wrap(at[0], aspect, m.width);
    let per_line = (room / (m.width * 0.52)).max(1.0);
    let lines: f32 = m.text.lines().map(|l| (l.chars().count() as f32 / per_line).ceil().max(1.0)).sum();
    at[1] + m.width * (lines.max(1.0) * 1.25 + 2.0 * crate::layers::TEXT_PAD[1])
}

/// "1:05.0": minutes, seconds and tenths.
fn short_time(t: f64) -> String {
    let d = (t.max(0.0) * 10.0).round() as u64;
    format!("{}:{:02}.{}", d / 600, (d / 10) % 60, d % 10)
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
