//! Application state, playback clock and layout.

mod about;
mod agent;
mod basis_ui;
mod beats_ui;
mod chrome;
mod draw;
mod export_ui;
mod library;
mod project_ui;
mod versions;
mod welcome;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, DragValue, Frame, Id, Label, Layout, Margin, Rect, RichText,
    Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, pos2, vec2,
};

use crate::decoder::{MediaSource, Video, VideoError, VideoInfo};
use crate::i18n::{Lang, Tr, fill};
use crate::project::{Blend, ProjectData, SlotData, Version, ViewMode};
use crate::render::{self, Gpu, Surface};
use crate::settings::Settings;
use crate::theme::*;
use crate::widgets::{self, Icon, fmt_speed, fmt_time, parse_time};

const VIDEO_EXT: &[&str] = &[
    "mp4", "m4v", "mov", "mkv", "webm", "avi", "wmv", "asf", "mpg", "mpeg", "ts", "mts", "m2ts", "3gp", "3g2", "flv",
];
const SPEED_PRESETS: &[f64] = &[0.25, 0.5, 1.0, 1.5, 2.0];
/// Ghosts of the frames before (warm) and after (cool) the one on screen.
const GHOST_TINTS: [[f32; 3]; 2] = [[1.0, 0.36, 0.3], [0.3, 0.85, 1.0]];
const TEX_OPTIONS: TextureOptions = TextureOptions {
    magnification: egui::TextureFilter::Linear,
    minification: egui::TextureFilter::Linear,
    wrap_mode: egui::TextureWrapMode::ClampToEdge,
    mipmap_mode: Some(egui::TextureFilter::Linear),
};

struct Slot {
    name: String,
    source: Option<MediaSource>,
    video: Option<Video>,
    /// Picture on the GPU (kept across reloads so its textures are reused).
    surface: Arc<Mutex<Surface>>,
    /// Fallback when the shader path is unavailable.
    texture: Option<TextureHandle>,
    start: f64,
    end: f64,
    speed: f64,
    /// Media time currently requested from the decoder.
    pos: f64,
    /// Start / end come from a project (or the same video reopened): they are fitted to the
    /// video when it opens instead of being reset.
    keep_trim: bool,
    /// Neighbouring frames for the onion skin: before the one on screen (nearest first), then
    /// after it; each with the time of the frame it holds.
    ghosts: Vec<Ghost>,
}

struct Ghost {
    pts: Option<f64>,
    surface: Arc<Mutex<Surface>>,
}

impl Slot {
    fn empty() -> Self {
        Self {
            name: String::new(),
            source: None,
            video: None,
            surface: Arc::default(),
            texture: None,
            start: 0.0,
            end: 0.0,
            speed: 1.0,
            pos: 0.0,
            keep_trim: false,
            ghosts: Vec::new(),
        }
    }

    /// Drops the video but keeps the GPU surfaces for reuse.
    fn reset(&mut self) {
        let surface = std::mem::take(&mut self.surface);
        surface.lock().unwrap_or_else(|e| e.into_inner()).reset();
        let mut ghosts = std::mem::take(&mut self.ghosts);
        for g in &mut ghosts {
            g.pts = None;
            g.surface.lock().unwrap_or_else(|e| e.into_inner()).reset();
        }
        *self = Self { surface, ghosts, ..Self::empty() };
    }

    fn has_picture(&self) -> bool {
        self.surface.lock().unwrap_or_else(|e| e.into_inner()).has_picture()
    }

    fn info(&self) -> Option<&VideoInfo> {
        self.video.as_ref()?.info.as_ref()
    }

    fn error(&self) -> Option<&VideoError> {
        self.video.as_ref()?.error.as_ref()
    }

    fn ready(&self) -> bool {
        self.info().is_some()
    }

    fn duration(&self) -> f64 {
        self.info().map_or(0.0, |i| i.duration)
    }

    fn frame_dur(&self) -> f64 {
        self.info().map_or(1.0 / 30.0, |i| i.frame_dur())
    }

    /// Length on the shared timeline.
    fn length(&self) -> f64 {
        if self.ready() { ((self.end - self.start) / self.speed).max(0.0) } else { 0.0 }
    }

    fn media_time(&self, t: f64) -> f64 {
        let t = t.clamp(0.0, self.length());
        (self.start + t * self.speed).min(self.end - 0.0005).max(self.start)
    }

    /// pts / duration of the frame on screen.
    fn shown_frame(&self) -> Option<(f64, f64)> {
        self.video.as_ref()?.shown_frame()
    }

    /// Number of the frame on screen.
    fn frame_no(&self) -> Option<i64> {
        let info = self.info()?;
        Some(info.frame_index(self.shown_frame().map_or(self.pos, |(p, _)| p)))
    }

    fn open(&mut self, source: MediaSource, ctx: &egui::Context) {
        self.name = source.name();
        self.video = Some(Video::open(source.clone(), ctx.clone()));
        self.source = Some(source);
    }

    /// The slot as stored in a project.
    fn data(&self) -> Option<SlotData> {
        self.source.as_ref()?;
        let end = if self.ready() {
            (self.end < self.duration() - 1e-6).then_some(self.end)
        } else {
            self.end.is_finite().then_some(self.end)
        };
        Some(SlotData { name: self.name.clone(), path: None, relative: None, embedded: None, start: self.start, end, speed: self.speed })
    }
}

/// What a project consists of, to tell whether it changed since it was saved.
#[derive(Clone, PartialEq)]
struct Snapshot {
    data: ProjectData,
    sources: [Option<MediaSource>; 2],
    /// Where the versions not on screen are.
    pool: Vec<Option<MediaSource>>,
}

/// What to do once unsaved changes are dealt with.
#[derive(Clone, Debug)]
enum After {
    Close,
    New,
    OpenDialog,
    Open(PathBuf),
    OpenFolderDialog,
    OpenFolder(PathBuf),
    /// Another item of the review folder.
    Item(u64),
}

pub struct App {
    slots: [Slot; 2],
    mode: ViewMode,
    /// The video shown in the single mode.
    single: usize,
    opacity: f32,
    /// How the overlay combines the videos; where the wipe line is (0..1 of the picture);
    /// how much the difference is brightened.
    blend: Blend,
    wipe: f32,
    diff_gain: f32,
    /// Onion skin: ghosts of this many frames on each side of the one on screen (0: off).
    onion: usize,
    /// Zoom, pan, mirror and grey: how the pictures are looked at, the same for both videos.
    view: View,
    /// The versions of the video, when there are several (see `ProjectData::versions`). The
    /// ones not on screen keep their video and comments in here; `pool` says where each one's
    /// video is.
    versions: Vec<Version>,
    pool: Vec<Option<MediaSource>>,
    /// The versions shown as A and B.
    shown: [Option<u64>; 2],
    playing: bool,
    looping: bool,
    /// The sound player, and which video is heard when both are shown.
    audio: crate::audio::Audio,
    audible: usize,
    /// Playhead on the shared timeline, seconds.
    t: f64,
    last_tick: Option<Instant>,
    /// While scrubbing: whether playback should resume afterwards.
    scrub_resume: Option<bool>,
    /// Width of the start / end fields as last drawn: with icons, with text.
    trim_w: [Option<f32>; 2],
    pending_drop: Option<PathBuf>,
    gpu: Arc<Mutex<Gpu>>,
    settings: Settings,

    project: project_ui::ProjectState,
    layers: draw::LayersState,
    /// The events to check on B against A (see `crate::beats`).
    beats: beats_ui::BeatsState,
    export: export_ui::ExportState,
    chrome: chrome::Chrome,
    agent: agent::AgentState,
    library: library::LibraryState,
    updater: crate::update::Updater,
    /// Start the new version once the window closes.
    restart: bool,
    help_open: bool,
    /// The title screen, shown at every start.
    welcome_open: bool,
    /// When the agent instructions or an address were copied, to say so.
    copied: Option<(&'static str, Instant)>,
    /// A message box: title and text.
    message: Option<(String, String)>,

    ctx: egui::Context,

    #[cfg(debug_assertions)]
    script: Option<crate::script::Script>,
}

/// How the pictures are looked at. Only on screen: exports, shots and the API see the frames
/// as they are.
#[derive(Clone, Copy)]
pub(crate) struct View {
    /// 1: the picture fits its area.
    zoom: f32,
    /// Where the picture's centre is moved from the area's centre, in fractions of the area.
    pan: egui::Vec2,
    pub(crate) look: render::Look,
    /// The middle button (or the left one, zoomed in) is dragging the picture.
    panning: bool,
}

impl Default for View {
    fn default() -> Self {
        Self { zoom: 1.0, pan: egui::Vec2::ZERO, look: render::Look::default(), panning: false }
    }
}

const MAX_ZOOM: f32 = 32.0;

impl View {
    /// Zooms by `k` keeping the point `at` of `cell` (the area a video is fitted in) in place.
    fn zoom_at(&mut self, k: f32, at: egui::Pos2, cell: Rect) {
        let zoom = (self.zoom * k).clamp(1.0, MAX_ZOOM);
        if zoom <= 1.0 {
            self.fit();
            return;
        }
        let k = zoom / self.zoom;
        let c = cell.center() + self.pan * cell.size();
        let c = at - (at - c) * k;
        self.zoom = zoom;
        self.pan = (c - cell.center()) / cell.size();
        self.clamp_pan();
    }

    fn pan_by(&mut self, d: egui::Vec2, cell: Rect) {
        self.pan += d / cell.size();
        self.clamp_pan();
    }

    /// Keeps at least part of the picture in its area.
    fn clamp_pan(&mut self) {
        let m = 0.5 * self.zoom;
        self.pan = egui::vec2(self.pan.x.clamp(-m, m), self.pan.y.clamp(-m, m));
    }

    fn fit(&mut self) {
        self.zoom = 1.0;
        self.pan = egui::Vec2::ZERO;
    }

    fn zoomed(&self) -> bool {
        self.zoom > 1.0 || self.pan != egui::Vec2::ZERO
    }
}

enum Action {
    TogglePlay,
    Step(f64),
    Jump(f64),
    Home,
    End,
    Mode(ViewMode),
    ToggleLoop,
    Swap,
    Opacity(f32),
    /// The pair of versions before (-1) or after (1).
    Versions(i32),
    Onion,
    /// The overlay with this blend (again: back to see-through).
    Blend(Blend),
    /// Zoom in (> 1) or out around the middle of the view.
    Zoom(f32),
    Fit,
    Flip,
    Gray,
    Mute,
    /// The beat before (-1) or after (1).
    Beat(i32),
    BeatSync,
    /// The comparison beat by beat on or off.
    Compare,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, files: Vec<PathBuf>) -> Self {
        crate::theme::install(&cc.egui_ctx);
        chrome::round_corners(cc);
        let mut app = Self {
            slots: [Slot::empty(), Slot::empty()],
            mode: ViewMode::SideBySide,
            single: 0,
            opacity: 0.5,
            blend: Blend::Opacity,
            wipe: 0.5,
            diff_gain: 2.0,
            onion: 0,
            view: View::default(),
            versions: Vec::new(),
            pool: Vec::new(),
            shown: [None, None],
            playing: false,
            looping: true,
            audio: crate::audio::Audio::start(),
            audible: 0,
            t: 0.0,
            last_tick: None,
            scrub_resume: None,
            trim_w: [None; 2],
            pending_drop: None,
            gpu: Arc::default(),
            settings: Settings::load(),
            project: Default::default(),
            layers: Default::default(),
            beats: Default::default(),
            export: Default::default(),
            chrome: Default::default(),
            agent: Default::default(),
            library: Default::default(),
            updater: Default::default(),
            restart: false,
            help_open: false,
            welcome_open: true,
            copied: None,
            message: None,
            ctx: cc.egui_ctx.clone(),
            #[cfg(debug_assertions)]
            script: crate::script::Script::from_env(),
        };
        crate::update::cleanup();
        #[cfg(debug_assertions)]
        let scripted = app.script.is_some();
        #[cfg(not(debug_assertions))]
        let scripted = false;
        // Scripted runs see it only when asked to, so that they reach the app.
        app.welcome_open = !scripted || std::env::var_os("DUO_WELCOME").is_some();
        if !app.settings.api_off {
            app.agent.api = crate::api::Api::start(&cc.egui_ctx);
        }
        crate::api::write_location();
        if !app.settings.no_update_check && (!scripted || std::env::var_os("DUO_FAKE_VERSION").is_some()) {
            app.updater.check(&cc.egui_ctx, true);
        }
        crate::sequence::FPS_MILLI.store((app.settings.seq_fps() * 1000.0).round() as u32, std::sync::atomic::Ordering::Relaxed);
        app.layers.list_open = !app.settings.layers_collapsed;
        app.layers.list_height = app.settings.layer_list_height;
        app.project.saved = Some(app.snapshot());
        let ctx = cc.egui_ctx.clone();
        if let Some(d) = files.iter().find(|p| p.is_dir()) {
            app.open_folder(d.clone(), &ctx);
        } else if let Some(p) = files.iter().find(|p| is_project(p)) {
            app.open_project(p.clone(), &ctx);
        } else if files.is_empty() && !app.settings.no_restore {
            app.restore_session(scripted, &ctx);
        } else {
            for (i, path) in crate::sequence::distinct(files).into_iter().take(2).enumerate() {
                app.load(i, MediaSource::File(path), &ctx);
            }
        }
        app
    }

    fn tr(&self) -> &'static Tr {
        self.settings.lang.tr()
    }

    /// Whether video `i` is part of the view: both are, except in the single mode.
    fn in_use(&self, i: usize) -> bool {
        self.mode != ViewMode::Single || i == self.single
    }

    fn total(&self) -> f64 {
        if let Some(t) = self.synced_total() {
            return t;
        }
        (0..2).filter(|&i| self.in_use(i)).map(|i| self.slots[i].length()).fold(0.0, f64::max)
    }

    /// Whether playing starts over at the end.
    fn loops(&self) -> bool {
        self.looping || self.beats.compare.solo.is_some()
    }

    /// While playing in a loop: the last media time video `i` shows and the one it starts over
    /// from. None while it is still to jump on the way there (from beat to beat).
    fn loop_ends(&self, i: usize) -> Option<(f64, f64)> {
        if !self.playing || !self.loops() {
            return None;
        }
        let through = match self.compare_cut() {
            Some(c) => c.at(self.t) + 1 == c.pieces.len(),
            None => i == 1 || self.beat_sync().is_none(),
        };
        through.then(|| (self.slot_media(i, self.total()).0, self.slot_media(i, 0.0).0))
    }

    fn any_ready(&self) -> bool {
        (0..2).any(|i| self.in_use(i) && self.slots[i].ready())
    }

    /// Whether a dialog is open (keyboard shortcuts are off).
    fn modal_open(&self) -> bool {
        self.pending_drop.is_some()
            || self.message.is_some()
            || self.help_open
            || self.welcome_open
            || self.project.modal_open()
            || self.export.modal_open()
    }

    fn load(&mut self, idx: usize, source: MediaSource, ctx: &egui::Context) {
        // With versions, a video opened in a slot is one more version: the old one is kept.
        if !self.versions.is_empty() {
            self.add_version(source, "", Some(idx), ctx);
            return;
        }
        let slot = &mut self.slots[idx];
        // Relinking a missing video keeps the trim and speed it had in the project.
        let keep = slot.keep_trim && matches!(slot.error(), Some(VideoError::NotFound));
        let (start, end, speed) = (slot.start, slot.end, slot.speed);
        slot.reset();
        if keep {
            (slot.start, slot.end, slot.speed, slot.keep_trim) = (start, end, speed, true);
        }
        slot.open(source, ctx);
        self.playing = false;
        self.t = 0.0;
    }

    /// Opens the video of a slot from a new place, keeping its settings and the playhead.
    fn reopen(&mut self, idx: usize, source: MediaSource, ctx: &egui::Context) {
        let slot = &mut self.slots[idx];
        let (start, speed) = (slot.start, slot.speed);
        // An untrimmed end stays "to the end".
        let end = if slot.ready() && slot.end >= slot.duration() - 1e-6 { f64::INFINITY } else { slot.end };
        slot.reset();
        (slot.start, slot.end, slot.speed, slot.keep_trim) = (start, end, speed, true);
        slot.open(source, ctx);
    }

    /// Picks a video file and adds it as a version.
    fn add_version_dialog(&mut self, ctx: &egui::Context) {
        let tr = self.tr();
        self.playing = false;
        let picked = rfd::FileDialog::new()
            .set_title(tr.add_version)
            .add_filter(tr.video_filter, VIDEO_EXT)
            .add_filter(tr.image_filter, crate::sequence::IMAGE_EXT)
            .add_filter(tr.all_files, &["*"])
            .pick_file();
        self.last_tick = None;
        if let Some(path) = picked {
            self.add_version(MediaSource::File(path), "", None, ctx);
        }
    }

    fn clear(&mut self, idx: usize) {
        if self.shown[idx].is_some() {
            // The version stays among the versions.
            self.stash(idx);
            self.layers.forget_history();
        }
        self.slots[idx].reset();
        self.t = self.t.min(self.total());
    }

    fn open_dialog(&mut self, idx: usize, ctx: &egui::Context) {
        let tr = self.tr();
        let was_playing = self.playing;
        self.playing = false;
        let picked = rfd::FileDialog::new()
            .set_title(fill(tr.video_dialog, &[&SLOT_NAMES[idx]]))
            .add_filter(tr.video_filter, VIDEO_EXT)
            .add_filter(tr.image_filter, crate::sequence::IMAGE_EXT)
            .add_filter(tr.all_files, &["*"])
            .pick_file();
        self.last_tick = None;
        match picked {
            Some(path) if is_project(&path) => self.request(After::Open(path), ctx),
            Some(path) => self.load(idx, MediaSource::File(path), ctx),
            None => self.playing = was_playing,
        }
    }

    fn handle_drops(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !dropped.is_empty() {
            self.welcome_open = false;
        }
        if let Some(d) = dropped.iter().find(|p| p.is_dir()) {
            self.request(After::OpenFolder(d.clone()), ctx);
            return;
        }
        // Frames of one sequence dropped together are one video.
        let files: Vec<PathBuf> = crate::sequence::distinct(dropped.into_iter().filter(|p| p.is_file()).collect());
        if let Some(p) = files.iter().find(|p| is_project(p)) {
            self.request(After::Open(p.clone()), ctx);
            return;
        }
        match files.as_slice() {
            [] => {}
            [one] if self.mode == ViewMode::Single => self.load(self.single, MediaSource::File(one.clone()), ctx),
            [one] => {
                if let Some(idx) = self.slots.iter().position(|s| s.video.is_none()) {
                    self.load(idx, MediaSource::File(one.clone()), ctx);
                } else {
                    self.pending_drop = Some(one.clone());
                }
            }
            [a, b, ..] => {
                self.load(0, MediaSource::File(a.clone()), ctx);
                self.load(1, MediaSource::File(b.clone()), ctx);
            }
        }
    }

    fn set_t(&mut self, t: f64) {
        self.t = t.clamp(0.0, self.total());
    }

    fn toggle_play(&mut self) {
        if !self.any_ready() {
            return;
        }
        if !self.playing && self.t >= self.total() - 1e-6 {
            self.t = 0.0;
        }
        self.playing = !self.playing;
        dlog!("toggle_play -> playing {} at t {:.3}", self.playing, self.t);
        self.last_tick = None;
    }

    /// One frame of the video with the shortest frame on the timeline.
    fn frame_step(&self) -> f64 {
        // Comparing, A plays at its pace and B at many: a frame of A.
        if self.compare_cut().is_some() {
            return self.slots[0].frame_dur().min(1.0);
        }
        self.slots
            .iter()
            .filter(|s| s.ready())
            .map(|s| s.frame_dur() / s.speed)
            .fold(f64::INFINITY, f64::min)
            .min(1.0)
    }

    fn apply(&mut self, action: Action) {
        match action {
            Action::TogglePlay => self.toggle_play(),
            Action::Step(n) => {
                self.playing = false;
                let step = self.frame_step();
                if step.is_finite() {
                    self.set_t(self.t + n * step);
                }
            }
            Action::Jump(d) => self.set_t(self.t + d),
            Action::Home => self.set_t(0.0),
            Action::End => {
                self.playing = false;
                self.set_t(self.total());
            }
            Action::Mode(m) => self.mode = m,
            Action::ToggleLoop => self.looping = !self.looping,
            Action::Swap => {
                self.slots.swap(0, 1);
                self.shown.swap(0, 1);
                // Layers and beats stay with their video.
                for l in &mut self.layers.list {
                    l.slot = 1 - l.slot;
                }
                for b in &mut self.beats.list {
                    std::mem::swap(&mut b.a, &mut b.b);
                }
                self.layers.stroke = None;
            }
            Action::Opacity(d) => match self.blend {
                Blend::Opacity => self.opacity = (self.opacity + d).clamp(0.0, 1.0),
                Blend::Wipe => self.wipe = (self.wipe + d).clamp(0.0, 1.0),
                Blend::Difference => self.diff_gain = (self.diff_gain + d * 20.0).clamp(1.0, 8.0),
            },
            Action::Versions(d) => self.step_versions(d),
            Action::Onion => self.onion = if self.onion == 0 { 2 } else { 0 },
            Action::Blend(b) => {
                let again = self.mode == ViewMode::Overlay && self.blend == b;
                self.mode = ViewMode::Overlay;
                self.blend = if again { Blend::Opacity } else { b };
            }
            Action::Zoom(k) => {
                let cell = self.layers.video_clips.iter().flatten().next().copied().unwrap_or(self.layers.viewport);
                let at = cell.center() + self.view.pan * cell.size();
                self.view.zoom_at(k, at, cell);
            }
            Action::Fit => self.view.fit(),
            Action::Flip => self.view.look.flip = !self.view.look.flip,
            Action::Gray => self.view.look.gray = !self.view.look.gray,
            Action::Mute => {
                self.settings.muted = !self.settings.muted;
                self.settings.save();
            }
            Action::Beat(d) => self.step_beat(d),
            Action::BeatSync => self.toggle_beat_sync(),
            Action::Compare => self.set_compare(None),
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() || self.modal_open() {
            return;
        }
        use egui::{Key, Modifiers};
        let none = Modifiers::NONE;
        let shift = Modifiers::SHIFT;
        let cmd = Modifiers::COMMAND;
        let cmd_shift = Modifiers::COMMAND | Modifiers::SHIFT;
        let mut actions = Vec::new();
        let mut after: Option<After> = None;
        let (mut save, mut save_as, mut export, mut undo, mut redo, mut draw) = (false, false, false, false, false, false);
        let mut tool = None;
        let (mut step_item, mut done_next, mut panel) = (0, false, false);
        let folder = self.library.ws.is_some();
        let beats = !self.beats.list.is_empty();
        let basis = self.layers.open && self.layers.tool == crate::layers::Tool::Basis;
        let mut delete = false;
        ctx.input_mut(|i| {
            // Combinations with Ctrl first: plain keys also match them.
            if i.consume_key(cmd_shift, Key::O) {
                after = Some(After::OpenFolderDialog);
            }
            if folder && i.consume_key(cmd, Key::Enter) {
                done_next = true;
            }
            if i.consume_key(cmd_shift, Key::S) {
                save_as = true;
            }
            if i.consume_key(cmd, Key::S) {
                save = true;
            }
            if i.consume_key(cmd, Key::N) {
                after = Some(After::New);
            }
            if i.consume_key(cmd, Key::O) {
                after = Some(After::OpenDialog);
            }
            if i.consume_key(cmd, Key::E) {
                export = true;
            }
            if i.consume_key(cmd_shift, Key::Z) || i.consume_key(cmd, Key::Y) {
                redo = true;
            }
            if i.consume_key(cmd, Key::Z) {
                undo = true;
            }
            if i.modifiers.command || i.modifiers.alt {
                return;
            }
            if i.consume_key(none, Key::Space) {
                actions.push(Action::TogglePlay);
            }
            if i.consume_key(shift, Key::ArrowLeft) {
                actions.push(Action::Jump(-1.0));
            }
            if i.consume_key(shift, Key::ArrowRight) {
                actions.push(Action::Jump(1.0));
            }
            // Shift + , / . (< and >): from beat to beat; before , and . alone, which match too.
            if beats && i.consume_key(shift, Key::Comma) {
                actions.push(Action::Beat(-1));
            }
            if beats && i.consume_key(shift, Key::Period) {
                actions.push(Action::Beat(1));
            }
            if i.consume_key(none, Key::ArrowLeft) || i.consume_key(none, Key::Comma) {
                actions.push(Action::Step(-1.0));
            }
            if i.consume_key(none, Key::ArrowRight) || i.consume_key(none, Key::Period) {
                actions.push(Action::Step(1.0));
            }
            if i.consume_key(none, Key::Home) {
                actions.push(Action::Home);
            }
            if i.consume_key(none, Key::End) {
                actions.push(Action::End);
            }
            if i.consume_key(none, Key::Num1) {
                actions.push(Action::Mode(ViewMode::SideBySide));
            }
            if i.consume_key(none, Key::Num3) {
                actions.push(Action::Mode(ViewMode::Single));
            }
            if i.consume_key(none, Key::Num2) {
                actions.push(Action::Mode(ViewMode::Overlay));
            }
            if i.consume_key(none, Key::W) {
                actions.push(Action::Blend(Blend::Wipe));
            }
            if i.consume_key(none, Key::X) {
                actions.push(Action::Blend(Blend::Difference));
            }
            if i.consume_key(none, Key::L) {
                actions.push(Action::ToggleLoop);
            }
            if beats && i.consume_key(shift, Key::S) {
                actions.push(Action::BeatSync);
            }
            if beats && i.consume_key(none, Key::C) {
                actions.push(Action::Compare);
            }
            if i.consume_key(none, Key::S) {
                actions.push(Action::Swap);
            }
            if i.consume_key(none, Key::ArrowUp) {
                actions.push(Action::Opacity(0.05));
            }
            if i.consume_key(none, Key::ArrowDown) {
                actions.push(Action::Opacity(-0.05));
            }
            if i.consume_key(none, Key::D) {
                draw = true;
            }
            if basis && i.consume_key(none, Key::Delete) {
                delete = true;
            }
            if i.consume_key(none, Key::B) {
                panel = true;
            }
            if i.consume_key(none, Key::OpenBracket) {
                actions.push(Action::Versions(-1));
            }
            if i.consume_key(none, Key::CloseBracket) {
                actions.push(Action::Versions(1));
            }
            if i.consume_key(none, Key::O) {
                actions.push(Action::Onion);
            }
            if i.consume_key(none, Key::H) {
                actions.push(Action::Flip);
            }
            if i.consume_key(none, Key::G) {
                actions.push(Action::Gray);
            }
            if i.consume_key(none, Key::M) {
                actions.push(Action::Mute);
            }
            if i.consume_key(none, Key::Z) || i.consume_key(none, Key::Num0) {
                actions.push(Action::Fit);
            }
            if i.consume_key(none, Key::Plus) || i.consume_key(none, Key::Equals) || i.consume_key(shift, Key::Equals) {
                actions.push(Action::Zoom(1.25));
            }
            if i.consume_key(none, Key::Minus) {
                actions.push(Action::Zoom(0.8));
            }
            if folder && i.consume_key(none, Key::PageUp) {
                step_item = -1;
            }
            if folder && i.consume_key(none, Key::PageDown) {
                step_item = 1;
            }
            for (key, t) in [
                (Key::P, crate::layers::Tool::Pen),
                (Key::A, crate::layers::Tool::Arrow),
                (Key::R, crate::layers::Tool::Basis),
                (Key::T, crate::layers::Tool::Text),
                (Key::E, crate::layers::Tool::Eraser),
            ] {
                if i.consume_key(none, key) {
                    tool = Some(t);
                }
            }
        });
        for a in actions {
            self.apply(a);
        }
        if draw {
            self.layers.open = !self.layers.open;
        }
        if delete {
            self.delete_basis();
        }
        if let Some(t) = tool {
            self.layers.open = true;
            self.layers.tool = t;
        }
        if undo {
            self.undo();
        }
        if redo {
            self.redo();
        }
        if save_as {
            self.save_as();
        } else if save {
            self.save(None);
        }
        if export {
            self.open_export();
        }
        if panel {
            self.library.panel = !self.library.panel;
        }
        if step_item != 0 {
            self.step_item(step_item, ctx);
        }
        if done_next {
            self.done_next(ctx);
        }
        if let Some(a) = after {
            self.request(a, ctx);
        }
    }

    /// Advances the clock and feeds decoded frames into the textures.
    fn tick(&mut self, ctx: &egui::Context) {
        for slot in &mut self.slots {
            let Some(video) = &mut slot.video else { continue };
            if video.poll_status() {
                if let Some(info) = &video.info {
                    let dur = if info.duration > 0.0 { info.duration } else { 3600.0 };
                    if slot.keep_trim {
                        slot.end = slot.end.min(dur);
                        slot.start = slot.start.clamp(0.0, (slot.end - info.frame_dur()).max(0.0));
                        slot.keep_trim = false;
                    } else {
                        slot.start = 0.0;
                        slot.end = dur;
                    }
                }
            }
        }

        let now = Instant::now();
        let dt = self.last_tick.map_or(0.0, |l| (now - l).as_secs_f64()).min(0.25);
        self.last_tick = Some(now);
        // The single mode shows one video: it is the one that is waited for.
        if self.mode == ViewMode::Single && self.slots[self.single].video.is_none() && self.slots[1 - self.single].video.is_some() {
            self.single = 1 - self.single;
        }
        let in_use = [self.in_use(0), self.in_use(1)];
        let waiting = (0..2).any(|i| in_use[i] && self.slots[i].video.as_ref().is_some_and(Video::waiting));
        if self.playing && !waiting && self.scrub_resume.is_none() {
            self.t += dt;
            let total = self.total();
            if self.t >= total {
                if self.loops() && total > 0.0 {
                    self.t = 0.0;
                } else {
                    self.t = total;
                    self.playing = false;
                    dlog!("reached end {total:.3}, stop");
                }
            }
        }
        if !self.any_ready() {
            self.playing = false;
        }

        let t = self.t;
        let gpu_failed = self.gpu.lock().unwrap_or_else(|e| e.into_inner()).failed();
        let media = [self.slot_media(0, t).0, self.slot_media(1, t).0];
        let looped = [self.loop_ends(0), self.loop_ends(1)];
        for (i, slot) in self.slots.iter_mut().enumerate() {
            if !slot.ready() || !in_use[i] {
                continue;
            }
            slot.pos = media[i];
            let pos = slot.pos;
            if let Some(v) = &slot.video {
                v.set_loop(looped[i]);
            }
            if let Some(frame) = slot.video.as_mut().and_then(|v| v.update(pos)) {
                if gpu_failed {
                    let image = render::to_color_image(&frame.picture);
                    match &mut slot.texture {
                        Some(tex) => tex.set(image, TEX_OPTIONS),
                        None => slot.texture = Some(ctx.load_texture(format!("video-{i}"), image, TEX_OPTIONS)),
                    }
                } else {
                    slot.surface.lock().unwrap_or_else(|e| e.into_inner()).set(frame.picture);
                }
            }
        }

        self.update_ghosts(ctx);
        self.update_audio(waiting);
        let loading = self.slots.iter().any(|s| s.video.as_ref().is_some_and(|v| v.info.is_none() && v.error.is_none()));
        if self.playing || waiting || loading {
            ctx.request_repaint();
        }
    }

    /// The project as it is now.
    fn project_data(&self) -> ProjectData {
        let mut data = ProjectData::new(
            self.mode,
            self.opacity,
            self.looping,
            self.slots.each_ref().map(Slot::data),
            self.layers.list.clone(),
        );
        data.single = self.single;
        data.blend = self.blend;
        data.wipe = self.wipe;
        data.versions = self.versions.clone();
        data.shown = self.shown;
        data.beats = self.beats.list.clone();
        data.beat_sync = self.beats.sync;
        data.compare = self.beats.compare.clone();
        data
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot { data: self.project_data(), sources: self.slots.each_ref().map(|s| s.source.clone()), pool: self.pool.clone() }
    }

    /// Where every video is: A, B, then the versions not on screen (as `ProjectData::videos`).
    fn all_sources(&self) -> Vec<Option<MediaSource>> {
        self.slots.iter().map(|s| s.source.clone()).chain(self.pool.iter().cloned()).collect()
    }

    /// Resets everything to an empty project.
    fn new_project(&mut self) {
        for s in &mut self.slots {
            s.reset();
        }
        self.mode = ViewMode::SideBySide;
        self.single = 0;
        self.opacity = 0.5;
        self.blend = Blend::Opacity;
        self.wipe = 0.5;
        self.versions.clear();
        self.pool.clear();
        self.shown = [None, None];
        self.looping = true;
        self.t = 0.0;
        self.playing = false;
        self.layers = self.layers.fresh();
        self.beats = Default::default();
        self.project.path = None;
        self.project.embedded = false;
        self.project.saved = Some(self.snapshot());
    }

    /// Opens a project file, leaving a review folder that is open.
    fn open_project(&mut self, path: PathBuf, ctx: &egui::Context) {
        self.close_folder();
        self.open_project_file(path, true, ctx);
    }

    /// Shows the videos, view and comments of `d`, after clearing what was there. `pool`: where
    /// its versions not on screen are.
    fn apply_project(&mut self, d: crate::project::ProjectData, sources: [Option<MediaSource>; 2], pool: Vec<Option<MediaSource>>, ctx: &egui::Context) {
        self.new_project();
        self.mode = d.mode;
        self.single = d.single.min(1);
        self.opacity = d.opacity.clamp(0.0, 1.0);
        self.looping = d.looping;
        self.blend = d.blend;
        self.wipe = d.wipe.clamp(0.0, 1.0);
        self.beats.list = d.beats;
        self.beats.sync = d.beat_sync;
        self.beats.compare = d.compare.clone();
        for (i, (data, source)) in d.slots.into_iter().zip(sources).enumerate() {
            let (Some(data), Some(source)) = (data, source) else { continue };
            self.open_slot(i, data, source, ctx);
        }
        self.layers.list = d.layers.into_iter().filter(|l| l.slot < 2).collect();
        self.pool = pool;
        self.pool.resize(d.versions.len(), None);
        self.versions = d.versions;
        self.shown = d.shown.map(|s| s.filter(|id| self.versions.iter().any(|v| v.id == *id)));
        let pooled = self.versions.iter().flat_map(|v| v.layers.iter());
        self.layers.next_id = self.layers.list.iter().chain(pooled).map(|l| l.id).max().unwrap_or(0) + 1;
        self.project.embedded = self.all_sources().iter().any(|s| matches!(s, Some(MediaSource::Region { .. })));
    }

    /// Opens a video in a slot with its trim and speed from a project.
    fn open_slot(&mut self, i: usize, data: SlotData, source: MediaSource, ctx: &egui::Context) {
        let slot = &mut self.slots[i];
        slot.reset();
        slot.start = data.start.max(0.0);
        slot.end = data.end.unwrap_or(f64::INFINITY);
        slot.speed = if data.speed > 0.0 { data.speed.clamp(0.05, 8.0) } else { 1.0 };
        slot.keep_trim = true;
        slot.open(source, ctx);
        // A missing video keeps the name it had.
        slot.name = data.name;
    }

    /// Opens a project file; `recent` puts it on the recent list.
    fn open_project_file(&mut self, path: PathBuf, recent: bool, ctx: &egui::Context) {
        let tr = self.tr();
        match crate::project::load(&path) {
            Ok(loaded) => {
                self.apply_project(loaded.data, loaded.sources, loaded.pool, ctx);
                let abs = std::path::absolute(&path).unwrap_or(path);
                if recent {
                    self.settings.add_recent(&abs);
                }
                self.project.path = Some(abs);
                self.project.saved = Some(self.snapshot());
            }
            Err(e) => {
                let text = match e {
                    crate::project::LoadError::Io(e) => e.to_string(),
                    crate::project::LoadError::NotProject => tr.not_a_project.to_owned(),
                    crate::project::LoadError::Newer => tr.newer_project.to_owned(),
                };
                if !path.exists() {
                    self.settings.remove_recent(&path);
                }
                self.message = Some((tr.open_failed.to_owned(), format!("{}\n\n{text}", path.display())));
            }
        }
    }
}

fn is_project(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case(crate::project::EXTENSION))
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        #[cfg(debug_assertions)]
        if let Some(script) = &mut self.script {
            script.feed(raw_input);
        }
        self.chrome.input_hook(ctx, raw_input);
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.chrome.logic(ctx);
        self.handle_close(ctx);
        self.handle_drops(ctx);
        self.shortcuts(ctx);
        self.poll_jobs(ctx);
        self.autosave(ctx);
        self.api_sync(ctx);
        self.tick(ctx);
        self.update_title(ctx);
        #[cfg(debug_assertions)]
        if let Some(script) = &self.script {
            script.keep_alive(ctx);
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Stop serving agents before the new version starts and takes the port.
        dlog!("exit: restart {}", self.restart);
        self.save_all_now();
        self.agent.api = None;
        if self.restart {
            crate::update::restart(self.restart_args());
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let before = (self.t, self.playing, self.slots.each_ref().map(|s| (s.start, s.end, s.speed)));

        egui::Panel::top("titlebar")
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new().fill(PANEL))
            .show(ui, |ui| self.title_bar(ui));
        if self.library.panel {
            egui::Panel::left("library")
                .resizable(true)
                .default_size(300.0)
                .size_range(240.0..=520.0)
                .show_separator_line(true)
                .frame(Self::library_frame())
                .show(ui, |ui| self.library_panel(ui));
        }
        egui::Panel::bottom("slots")
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new().fill(PANEL).inner_margin(Margin { left: 16, right: 16, top: 2, bottom: 14 }))
            .show(ui, |ui| self.slot_cards(ui));
        egui::Panel::bottom("transport")
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new().fill(PANEL).inner_margin(Margin { left: 12, right: 16, top: 10, bottom: 8 }))
            .show(ui, |ui| {
                let track = self.transport(ui);
                self.beat_rows(ui, track);
                self.layer_list(ui, track);
            });
        egui::CentralPanel::no_frame().show(ui, |ui| self.viewport(ui));
        self.text_editor(&ctx);
        self.draw_palette(&ctx);

        self.drop_hint(&ctx);
        self.drop_chooser(&ctx);
        self.project_modals(&ctx);
        self.export_modals(&ctx);
        self.message_box(&ctx);
        self.help_window(&ctx);
        self.welcome_window(&ctx);
        self.chrome.edge_cursor(&ctx);

        let after = (self.t, self.playing, self.slots.each_ref().map(|s| (s.start, s.end, s.speed)));
        if before != after {
            self.t = self.t.clamp(0.0, self.total());
            ctx.request_repaint();
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        egui::Rgba::from(BG).to_array()
    }
}

// ---------------------------------------------------------------------------
// Layout
// ---------------------------------------------------------------------------

impl App {
    fn title_bar(&mut self, ui: &mut Ui) {
        let tr = self.tr();
        let bar = ui.max_rect().with_max_y(ui.max_rect().top() + 50.0);
        ui.advance_cursor_after_rect(bar);
        // Empty parts of the bar move the window; widgets added later take precedence.
        self.chrome.caption_area(ui, bar);
        // The overlay's blend controls take ~260 px more.
        let compact = bar.width() < if self.mode == ViewMode::Overlay { 1520.0 } else { 1260.0 };
        let caption_w = self.chrome.caption_buttons(ui, bar, tr);
        let content = Rect::from_min_max(pos2(bar.left() + 14.0, bar.top()), pos2(bar.right() - caption_w - 8.0, bar.bottom()));
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(content).layout(Layout::left_to_right(Align::Center)));
        ui.set_height(bar.height());
        let ui = &mut ui;

        // Logo mark: two overlapping frames.
        let (r, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
        let p = ui.painter();
        let a = Rect::from_min_size(r.min + vec2(0.0, 3.0), vec2(17.0, 12.0));
        p.rect_filled(a, 3.0, SLOT_COLORS[0]);
        p.rect_filled(a.translate(vec2(9.0, 8.0)), 3.0, SLOT_COLORS[1].gamma_multiply(0.9));
        if !compact {
            ui.add_space(2.0);
            ui.label(RichText::new("DuoPlayer").font(semibold(15.0)).color(TEXT));
        }
        ui.add_space(6.0);
        let on = self.library.panel;
        if widgets::icon_toggle(ui, Icon::Library, 32.0, on, tr.projects_tip).clicked() {
            self.library.panel = !on;
        }
        ui.add_space(4.0);
        self.project_button(ui);
        ui.add_space(14.0);

        const MODES: [ViewMode; 3] = [ViewMode::SideBySide, ViewMode::Overlay, ViewMode::Single];
        let mut mode = MODES.iter().position(|&m| m == self.mode).unwrap_or(0);
        let options = [
            (Icon::SideBySide, if compact { "" } else { tr.side_by_side }, tr.side_by_side_tip),
            (Icon::Overlay, if compact { "" } else { tr.overlay }, tr.overlay_tip),
            (Icon::Single, if compact { "" } else { tr.single }, tr.single_tip),
        ];
        if widgets::segmented(ui, &options, &mut mode) {
            self.mode = MODES[mode];
        }

        // Which video the single mode shows, when there are two.
        if self.mode == ViewMode::Single && self.slots.iter().all(|s| s.video.is_some()) {
            ui.add_space(8.0);
            ui.spacing_mut().item_spacing.x = 2.0;
            for i in 0..2 {
                let (r, resp) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::click());
                let on = self.single == i;
                let p = ui.painter();
                if on {
                    p.rect_filled(r, 7.0, SLOT_COLORS[i].gamma_multiply(0.22));
                } else if resp.hovered() {
                    p.rect_filled(r, 7.0, FIELD_HOVER);
                }
                let badge = p.with_clip_rect(r);
                widgets::badge(&badge, r.center(), 9.0, i);
                if !on {
                    p.circle_filled(r.center(), 9.5, Color32::from_black_alpha(if resp.hovered() { 60 } else { 120 }));
                }
                let name = &self.slots[i].name;
                if resp.on_hover_text(format!("{} — {name}", fill(tr.show_video, &[&SLOT_NAMES[i]]))).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    self.single = i;
                }
            }
            ui.spacing_mut().item_spacing.x = 8.0;
        }

        if self.mode == ViewMode::Overlay {
            use crate::project::Blend;
            ui.add_space(8.0);
            const BLENDS: [Blend; 3] = [Blend::Opacity, Blend::Wipe, Blend::Difference];
            let mut b = BLENDS.iter().position(|&x| x == self.blend).unwrap_or(0);
            let options = [(Icon::Overlay, "", tr.blend_opacity_tip), (Icon::Wipe, "", tr.blend_wipe_tip), (Icon::Difference, "", tr.blend_diff_tip)];
            if widgets::segmented(ui, &options, &mut b) {
                self.blend = BLENDS[b];
            }
            ui.add_space(8.0);
            let w = if compact { 100.0 } else { 130.0 };
            match self.blend {
                Blend::Opacity => {
                    if !compact {
                        ui.label(RichText::new(tr.opacity).color(TEXT_DIM));
                    }
                    let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                    widgets::badge(ui.painter(), r.center(), 8.0, 1);
                    widgets::slider(ui, &mut self.opacity, w, SLOT_COLORS[1]).on_hover_text(tr.opacity_tip);
                    ui.label(RichText::new(format!("{:.0}%", self.opacity * 100.0)).font(semibold(13.5)).color(TEXT));
                }
                Blend::Wipe => {
                    widgets::slider(ui, &mut self.wipe, w, TEXT_DIM).on_hover_text(tr.wipe_tip);
                }
                Blend::Difference => {
                    if !compact {
                        ui.label(RichText::new(tr.gain).color(TEXT_DIM));
                    }
                    let mut v = (self.diff_gain - 1.0) / 7.0;
                    if widgets::slider(ui, &mut v, w, TEXT_DIM).on_hover_text(tr.gain_tip).changed() {
                        self.diff_gain = 1.0 + v * 7.0;
                    }
                    ui.label(RichText::new(format!("×{:.1}", self.diff_gain)).font(semibold(13.5)).color(TEXT));
                }
            }
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            self.help_button(ui);
            self.settings_button(ui);
            ui.add_space(6.0);
            self.update_button(ui);
            let any = self.slots.iter().any(|s| s.video.is_some());
            ui.add_enabled_ui(any, |ui| {
                if widgets::icon_button(ui, Icon::Swap, 32.0, tr.swap_tip).clicked() {
                    self.apply(Action::Swap);
                }
            });
            ui.add_enabled_ui(any && self.mode != ViewMode::Overlay, |ui| {
                let on = self.onion > 0;
                let tip = if self.mode == ViewMode::Overlay { tr.onion_overlay_tip } else { tr.onion_tip };
                let resp = widgets::icon_toggle(ui, Icon::Onion, 32.0, on, tip);
                if resp.clicked() {
                    self.apply(Action::Onion);
                }
                resp.context_menu(|ui| {
                    for n in 1..=3 {
                        if widgets::menu_item(ui, None, &fill(tr.onion_frames, &[&n]), "", self.onion == n).clicked() {
                            self.onion = n;
                        }
                    }
                    if widgets::menu_item(ui, None, tr.onion_off, "", self.onion == 0).clicked() {
                        self.onion = 0;
                    }
                });
            });
            ui.add_enabled_ui(self.any_ready(), |ui| {
                if widgets::button(ui, Some(Icon::Export), tr.export).on_hover_text(tr.export_tip).clicked() {
                    self.open_export();
                }
            });
            if widgets::toggle_button(ui, Icon::Draw, tr.draw, self.layers.open).on_hover_text(tr.draw_tip).clicked() {
                self.layers.open = !self.layers.open;
            }
        });
    }

    fn settings_button(&mut self, ui: &mut Ui) {
        let tr = self.tr();
        let resp = widgets::icon_button(ui, Icon::Gear, 32.0, tr.settings);
        egui::Popup::menu(&resp).width(330.0).show(|ui| {
            ui.label(RichText::new(tr.language).font(semibold(13.0)).color(TEXT_DIM));
            ui.add_space(2.0);
            for lang in Lang::ALL {
                let on = self.settings.lang == lang;
                if widgets::menu_item(ui, None, lang.native_name(), "", on).clicked() && !on {
                    self.settings.lang = lang;
                    self.settings.save();
                    ui.close();
                }
            }
            ui.separator();
            if widgets::menu_item(ui, None, tr.autosave_setting, "", !self.settings.no_autosave).clicked() {
                self.settings.no_autosave = !self.settings.no_autosave;
                self.settings.save();
            }
            if widgets::menu_item(ui, None, tr.restore_setting, "", !self.settings.no_restore).clicked() {
                self.settings.no_restore = !self.settings.no_restore;
                self.settings.save();
            }
            ui.separator();
            ui.label(RichText::new(tr.seq_fps_setting).font(semibold(13.0)).color(TEXT_DIM));
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let now = self.settings.seq_fps();
                for fps in [8.0, 12.0, 16.0, 24.0, 25.0, 30.0, 60.0] {
                    if widgets::chip(ui, &format!("{fps}"), (now - fps).abs() < 1e-3).clicked() && (now - fps).abs() >= 1e-3 {
                        self.settings.seq_fps = fps;
                        self.settings.save();
                        self.set_seq_fps(ui.ctx());
                    }
                }
            });
        });
    }

    /// Applies the frame rate of image sequences: the ones open start over at it.
    fn set_seq_fps(&mut self, ctx: &egui::Context) {
        crate::sequence::FPS_MILLI.store((self.settings.seq_fps() * 1000.0).round() as u32, std::sync::atomic::Ordering::Relaxed);
        for slot in &mut self.slots {
            if let Some(source @ MediaSource::File(p)) = &slot.source {
                if crate::sequence::is_image(p) {
                    slot.video = Some(Video::open(source.clone(), ctx.clone()));
                    slot.keep_trim = false;
                }
            }
        }
        self.set_t(self.t);
    }

    /// Play controls and the shared timeline. Returns the timeline's track.
    fn transport(&mut self, ui: &mut Ui) -> Rect {
        let tr = self.tr();
        let mut track = ui.max_rect();
        let enabled = self.any_ready();
        let total = self.total();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.add_enabled_ui(enabled, |ui| {
                if widgets::icon_button(ui, Icon::ToStart, 34.0, tr.to_start).clicked() {
                    self.apply(Action::Home);
                }
                if widgets::icon_button(ui, Icon::StepBack, 34.0, tr.step_back).clicked() {
                    self.apply(Action::Step(-1.0));
                }
            });
            ui.add_space(2.0);
            if widgets::play_button(ui, self.playing, enabled, if self.playing { tr.pause } else { tr.play }).clicked() {
                self.toggle_play();
            }
            ui.add_space(2.0);
            ui.add_enabled_ui(enabled, |ui| {
                if widgets::icon_button(ui, Icon::StepFwd, 34.0, tr.step_fwd).clicked() {
                    self.apply(Action::Step(1.0));
                }
            });
            // Playing as pairs (the comparison beat by beat), when there are beats to pair.
            if self.pairs_possible() {
                ui.add_space(2.0);
                let on = self.beats.compare.on;
                if widgets::icon_toggle(ui, Icon::Pair, 34.0, on, &format!("{} (C)\n\n{}", tr.pairs, tr.pairs_tip)).clicked() {
                    self.set_compare(None);
                }
            }
            ui.add_space(10.0);

            // Time readout with a fixed width so the timeline does not jitter.
            let (r, _) = ui.allocate_exact_size(vec2(138.0, 36.0), Sense::hover());
            let p = ui.painter();
            let cur = p.layout_no_wrap(fmt_time(self.t, 2), semibold(15.0), TEXT);
            let tot = p.layout_no_wrap(format!(" / {}", fmt_time(total, 2)), regular(13.0), TEXT_DIM);
            let y = r.center().y;
            let cur_w = cur.size().x;
            p.galley(pos2(r.left(), y - cur.size().y / 2.0), cur, TEXT);
            p.galley(pos2(r.left() + cur_w, y - tot.size().y / 2.0 + 1.0), tot, TEXT_DIM);

            let width = (ui.available_width() - 48.0).max(60.0);
            let spans: Vec<(f64, Color32)> = self
                .slots
                .iter()
                .enumerate()
                .filter(|&(i, s)| s.ready() && self.in_use(i))
                .map(|(i, s)| (s.length(), SLOT_COLORS[i]))
                .collect();
            let out = widgets::timeline(ui, width, self.t, total, &spans);
            track = out.track;
            if out.drag_started {
                self.scrub_resume = Some(self.playing);
                self.playing = false;
            }
            // Playing as pairs: the beats on the track, and the playhead snaps to them.
            let starts: Vec<f64> = self.compare_cut().map(|c| c.pieces.iter().filter(|p| p.beat.is_some()).map(|p| p.t0).collect()).unwrap_or_default();
            let x_of = |t: f64| out.track.left() + out.track.width() * (t / total.max(1e-9)) as f32;
            for &t0 in &starts {
                let x = x_of(t0);
                ui.painter().line_segment([pos2(x, out.track.top() - 3.0), pos2(x, out.track.bottom() + 3.0)], Stroke::new(1.0, TEXT_DIM));
            }
            if let Some(mut t) = out.new_t {
                let snap = 8.0 * total / out.track.width().max(1.0) as f64;
                if let Some(&b) = starts.iter().min_by(|a, b| (*a - t).abs().total_cmp(&(*b - t).abs())) {
                    if (b - t).abs() <= snap {
                        t = b;
                    }
                }
                self.t = t;
            }
            if out.drag_stopped {
                self.playing = self.scrub_resume.take().unwrap_or(false);
                self.last_tick = None;
            }
            ui.add_space(6.0);
            // The rest in a menu; the button lights up while loop, mirror or grey is on.
            let any_on = self.looping || self.view.look.flip || self.view.look.gray;
            let resp = widgets::icon_toggle(ui, Icon::More, 34.0, any_on, tr.more);
            egui::Popup::menu(&resp).width(250.0).show(|ui| self.more_menu(ui));
        });
        track
    }

    /// Whether A and B can be played as pairs: both open and a beat on A.
    fn pairs_possible(&self) -> bool {
        self.slots[0].ready() && self.slots[1].ready() && self.beats.list.iter().any(|b| b.a.is_some())
    }

    /// Whether any open video has sound.
    fn any_sound(&self) -> bool {
        self.slots.iter().enumerate().any(|(i, s)| self.in_use(i) && s.info().is_some_and(|info| info.has_audio))
    }

    /// The menu behind the three dots: loop, mirror, grey, playing as pairs, sound.
    fn more_menu(&mut self, ui: &mut Ui) {
        let tr = self.tr();
        if widgets::menu_item(ui, Some(Icon::Loop), tr.menu_loop, "L", self.looping).on_hover_text(if self.looping { tr.loop_on } else { tr.loop_off }).clicked() {
            self.looping = !self.looping;
        }
        if widgets::menu_item(ui, Some(Icon::Flip), tr.menu_flip, "H", self.view.look.flip).on_hover_text(tr.flip_tip).clicked() {
            self.apply(Action::Flip);
        }
        if widgets::menu_item(ui, Some(Icon::Gray), tr.menu_gray, "G", self.view.look.gray).on_hover_text(tr.gray_tip).clicked() {
            self.apply(Action::Gray);
        }
        if self.pairs_possible() {
            ui.separator();
            if widgets::menu_item(ui, Some(Icon::Pair), tr.pairs, "C", self.beats.compare.on).on_hover_text(tr.pairs_tip).clicked() {
                self.set_compare(None);
            }
        }
        // Sound, only when a video has it.
        if self.any_sound() {
            ui.separator();
            let muted = self.settings.muted;
            let mut volume = self.settings.volume();
            let tip = if muted { tr.muted_tip.to_owned() } else { fill(tr.sound_tip, &[&((volume * 100.0).round() as i32)]) };
            if widgets::menu_item(ui, Some(if muted { Icon::Muted } else { Icon::Sound }), tr.menu_sound, "M", !muted).on_hover_text(tip).clicked() {
                self.apply(Action::Mute);
            }
            ui.horizontal(|ui| {
                ui.add_space(30.0);
                let w = ui.available_width() - 56.0;
                if widgets::slider(ui, &mut volume, w, if muted { TEXT_FAINT } else { ACCENT }).changed() {
                    self.settings.volume = Some(volume);
                    self.settings.muted = false;
                    self.settings.save();
                }
                ui.label(RichText::new(format!("{}%", (volume * 100.0).round() as i32)).font(regular(12.5)).color(TEXT_DIM));
            });
        }
    }

    /// The video heard: the one shown alone, else the chosen one.
    fn heard(&self) -> usize {
        if self.mode == ViewMode::Single { self.single } else { self.audible }
    }

    /// Tells the sound player where the video heard stands.
    fn update_audio(&mut self, waiting: bool) {
        let i = self.heard();
        // Standing still: at its end, or A waiting for B to reach the next beat.
        let (media, still) = self.slot_media(i, self.t);
        let slot = &self.slots[i];
        let has_sound = slot.info().is_some_and(|info| info.has_audio);
        let playing = self.playing && !waiting && self.scrub_resume.is_none() && has_sound && !self.settings.muted && !still;
        self.audio.set(crate::audio::Target {
            source: slot.source.clone().filter(|_| has_sound),
            playing,
            media,
            at: self.last_tick.unwrap_or_else(Instant::now),
            rate: slot.speed,
            end: slot.end,
            volume: self.settings.volume(),
        });
    }

    fn slot_cards(&mut self, ui: &mut Ui) {
        if self.mode == ViewMode::Single {
            self.slot_card(ui, self.single);
            return;
        }
        ui.columns(2, |cols| {
            for (i, col) in cols.iter_mut().enumerate() {
                self.slot_card(col, i);
            }
        });
    }

    fn slot_card(&mut self, ui: &mut Ui, idx: usize) {
        let tr = self.tr();
        let ctx = ui.ctx().clone();
        let color = SLOT_COLORS[idx];
        Frame::new()
            .fill(CARD)
            .stroke(Stroke::new(1.0, BORDER))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin { left: 12, right: 12, top: 9, bottom: 10 })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 6.0;
                let ready = self.slots[idx].ready();
                // Until the video opens its length is unknown: the fields would clamp the trim a
                // project set. They are shown disabled and the values are kept.
                let kept = {
                    let s = &self.slots[idx];
                    (s.start, s.end, s.speed, self.t)
                };

                // Header: badge, version, name, speed, position, buttons.
                let mut open = false;
                let mut close = false;
                let versions = if self.shown[idx].is_some() { self.version_list() } else { Vec::new() };
                let mut pick: Option<Option<u64>> = None;
                let mut hear = false;
                let heard = self.heard() == idx;
                let card_w = ui.available_width();
                ui.allocate_ui_with_layout(vec2(card_w, 28.0), Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let has_video = self.slots[idx].video.is_some();
                    if has_video {
                        close = widgets::icon_button(ui, Icon::Close, 28.0, tr.remove_video).clicked();
                    }
                    open = widgets::button(ui, Some(Icon::Open), if has_video { tr.replace } else { tr.open }).clicked();
                    let slot = &self.slots[idx];
                    if slot.ready() {
                        ui.add_space(4.0);
                        let frame = slot.frame_no().unwrap_or(0);
                        ui.label(RichText::new(fill(tr.frame_short, &[&frame])).font(regular(12.5)).color(TEXT_DIM))
                            .on_hover_text(tr.position_tip);
                        ui.label(RichText::new(fmt_time(slot.pos, 3)).font(semibold(13.5)).color(color))
                            .on_hover_text(tr.position_tip);
                    }
                    if has_video {
                        ui.add_space(10.0);
                        // What is left beside the buttons, the position and a name of a few
                        // words; from the card's width, so both cards look the same.
                        let room = card_w - 470.0;
                        ui.add_enabled_ui(ready, |ui| self.speed_control(ui, idx, room));
                    }
                    let slot = &self.slots[idx];
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                        widgets::badge(ui.painter(), r.center(), 11.0, idx);
                        ui.add_space(2.0);
                        if let Some(cur) = versions.iter().find(|v| v.5 == Some(idx)) {
                            pick = version_chip(ui, tr, idx, &cur.1, &versions);
                        }
                        if slot.info().is_some_and(|i| i.has_audio) {
                            // Which video is heard; a click on the other one switches.
                            let both = self.mode != ViewMode::Single;
                            let (r, resp) = ui.allocate_exact_size(vec2(20.0, 20.0), if both { Sense::click() } else { Sense::hover() });
                            let c = if heard { color } else if resp.hovered() { TEXT } else { TEXT_DIM.gamma_multiply(0.6) };
                            widgets::paint_icon(ui.painter(), r.center(), 7.0, Icon::Sound, c);
                            hear = resp.clicked();
                            resp.on_hover_text(if heard { tr.heard_tip } else { tr.hear_tip });
                        }
                        if slot.video.is_some() {
                            if matches!(slot.source, Some(MediaSource::Region { .. })) {
                                let (r, resp) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                                widgets::paint_icon(ui.painter(), r.center(), 6.5, Icon::Embed, TEXT_DIM);
                                resp.on_hover_text(tr.embedded_tip);
                            }
                            ui.add(Label::new(RichText::new(&slot.name).font(semibold(14.5)).color(TEXT)).truncate());
                        } else {
                            ui.label(RichText::new(fill(tr.video_n, &[&SLOT_NAMES[idx]])).font(semibold(14.5)).color(TEXT_DIM));
                        }
                    });
                });
                if hear {
                    self.audible = idx;
                }
                if open {
                    self.open_dialog(idx, &ctx);
                }
                if close {
                    self.clear(idx);
                }
                match pick {
                    Some(Some(id)) => {
                        let mut want = self.shown;
                        want[idx] = Some(id);
                        self.show_versions(want, &ctx);
                    }
                    Some(None) => self.add_version_dialog(&ctx),
                    None => {}
                }

                // Meta line, with the start and end at its right.
                let slot = &self.slots[idx];
                let meta = if let Some(err) = slot.error() {
                    RichText::new(error_text(tr, err)).color(DANGER)
                } else if let Some(info) = slot.info() {
                    let fps = if info.fps > 0.0 {
                        let f = format!("{:.3}", info.fps);
                        format!("{} {}", f.trim_end_matches('0').trim_end_matches('.'), tr.fps)
                    } else {
                        format!("— {}", tr.fps)
                    };
                    RichText::new(format!(
                        "{}×{}  ·  {}  ·  {}  ·  {}",
                        info.width,
                        info.height,
                        fps,
                        info.codec,
                        fmt_time(info.duration, 3)
                    ))
                    .color(TEXT_DIM)
                } else if slot.video.is_some() {
                    RichText::new(tr.opening).color(TEXT_DIM)
                } else {
                    RichText::new(tr.empty_hint).color(TEXT_FAINT)
                };
                let meta = meta.size(12.5);
                if slot.video.is_none() {
                    ui.add(Label::new(meta).truncate());
                    ui.add_enabled_ui(false, |ui| self.trim_controls(ui, idx));
                } else {
                    self.trim_row(ui, idx, meta, ready);
                    ui.add_enabled_ui(ready, |ui| self.trim_controls(ui, idx));
                }
                if !ready {
                    let s = &mut self.slots[idx];
                    (s.start, s.end, s.speed, self.t) = kept;
                }
            });
    }

    /// Speed presets and a custom value, or, when there is no room for them, one button that
    /// opens the presets and drags to adjust.
    fn speed_control(&mut self, ui: &mut Ui, idx: usize, room: f32) {
        let tr = self.tr();
        let gap = 4.0;
        let chips: f32 = SPEED_PRESETS.iter().map(|&v| widgets::chip_width(ui, &fmt_speed(v)) + gap).sum::<f32>();
        let custom = 58.0;
        let label = ui.painter().layout_no_wrap(tr.speed.to_owned(), regular(13.0), TEXT).size().x + 8.0;
        let slot = &mut self.slots[idx];
        if room >= chips + custom {
            let with_label = room >= label + chips + custom;
            let width = chips + custom + if with_label { label } else { 0.0 };
            ui.allocate_ui_with_layout(vec2(width, 28.0), Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = gap;
                if with_label {
                    ui.label(RichText::new(tr.speed).color(TEXT_DIM));
                    ui.add_space(8.0 - gap);
                }
                for &v in SPEED_PRESETS {
                    if widgets::chip(ui, &fmt_speed(v), (slot.speed - v).abs() < 1e-9).on_hover_text(tr.speed).clicked() {
                        slot.speed = v;
                    }
                }
                ui.add_sized(
                    [custom - gap, 26.0],
                    DragValue::new(&mut slot.speed)
                        .range(0.05..=8.0)
                        .speed(0.01)
                        .max_decimals(3)
                        .custom_formatter(|v, _| fmt_speed(v)),
                )
                .on_hover_text(tr.custom_speed_tip);
            });
            return;
        }

        // Compact: "1× ⌄".
        let text = fmt_speed(slot.speed);
        let g = ui.painter().layout_no_wrap(text, semibold(13.0), TEXT);
        let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 34.0, 26.0), Sense::click_and_drag());
        let enabled = ui.is_enabled();
        let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
        let fill = if !enabled {
            FIELD.gamma_multiply(0.6)
        } else if open || resp.is_pointer_button_down_on() {
            FIELD_ACTIVE
        } else if resp.hovered() {
            FIELD_HOVER
        } else {
            FIELD
        };
        let p = ui.painter();
        p.rect_filled(rect, 13.0, fill);
        let fg = if enabled { TEXT } else { TEXT_FAINT };
        p.galley(pos2(rect.left() + 11.0, rect.center().y - g.size().y / 2.0), g, fg);
        let c = pos2(rect.right() - 13.0, rect.center().y);
        p.add(egui::Shape::line(vec![c + vec2(-3.5, -1.5), c + vec2(0.0, 2.0), c + vec2(3.5, -1.5)], Stroke::new(1.4, TEXT_DIM)));
        if resp.dragged() {
            let v = (slot.speed + resp.drag_delta().x as f64 * 0.01).clamp(0.05, 8.0);
            slot.speed = (v * 100.0).round() / 100.0;
        }
        let resp = if enabled {
            resp.on_hover_text(tr.speed_menu_tip).on_hover_cursor(CursorIcon::ResizeHorizontal)
        } else {
            resp
        };
        egui::Popup::menu(&resp).width(150.0).show(|ui| {
            for &v in SPEED_PRESETS {
                if widgets::menu_item(ui, None, &fmt_speed(v), "", (slot.speed - v).abs() < 1e-9).clicked() {
                    slot.speed = v;
                }
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.label(RichText::new(tr.custom_speed).color(TEXT_DIM));
                ui.add_sized(
                    [64.0, 26.0],
                    DragValue::new(&mut slot.speed)
                        .range(0.05..=8.0)
                        .speed(0.01)
                        .max_decimals(3)
                        .custom_formatter(|v, _| fmt_speed(v)),
                )
                .on_hover_text(tr.custom_speed_tip);
            });
        });
    }

    /// The meta line and the start / end fields: in one row when they fit, with "from here" /
    /// "to here" as text or, when short of room, as icons; else in two rows. The choice depends
    /// on the card's width only, so both cards look the same.
    fn trim_row(&mut self, ui: &mut Ui, idx: usize, meta: RichText, ready: bool) {
        let tr = self.tr();
        let avail = ui.available_width();
        // The fields' widths as last drawn; estimates until then.
        let label = |t: &str| ui.painter().layout_no_wrap(t.to_owned(), regular(13.0), TEXT).size().x;
        let fields = label(tr.start) + label(tr.end) + 2.0 * TIME_FIELD_W + 26.0 + 8.0 * 6.0;
        let text_w = self.trim_w[1].unwrap_or(fields + widgets::chip_width(ui, tr.from_here) + widgets::chip_width(ui, tr.to_here));
        let icon_w = self.trim_w[0].unwrap_or(fields + 60.0);
        const META_ROOM: f32 = 250.0;
        let (one_row, text) = if avail - text_w >= META_ROOM {
            (true, true)
        } else if avail - icon_w >= META_ROOM {
            (true, false)
        } else {
            (false, text_w <= avail)
        };
        let fields_row = |ui: &mut Ui, this: &mut Self| {
            let w = if text { text_w } else { icon_w };
            let inner = ui.allocate_ui_with_layout(vec2(w, 26.0), Layout::left_to_right(Align::Center), |ui| {
                ui.add_enabled_ui(ready, |ui| this.trim_fields(ui, idx, text));
                ui.min_rect().width()
            });
            this.trim_w[text as usize] = Some(inner.inner);
        };
        if one_row {
            ui.allocate_ui_with_layout(vec2(avail, 26.0), Layout::right_to_left(Align::Center), |ui| {
                fields_row(ui, self);
                ui.add_space(10.0);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(Label::new(meta).truncate());
                });
            });
        } else {
            ui.add(Label::new(meta).truncate());
            ui.horizontal(|ui| fields_row(ui, self));
        }
    }

    fn trim_fields(&mut self, ui: &mut Ui, idx: usize, text: bool) {
        let tr = self.tr();
        let slot = &mut self.slots[idx];
        let duration = slot.duration();
        let fd = slot.frame_dur();
        let shown = slot.shown_frame();
        let (mut start_edit, mut end_edit, mut reset) = (false, false, false);
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(RichText::new(tr.start).color(TEXT_DIM));
        let max_start = (slot.end - fd).max(0.0);
        if time_field(ui, &mut slot.start, 0.0..=max_start, tr).changed() {
            start_edit = true;
        }
        let from = if text { widgets::chip(ui, tr.from_here, false).on_hover_text(tr.from_here_tip) } else { widgets::icon_chip(ui, Icon::MarkIn, tr.from_here_tip) };
        if from.clicked() {
            if let Some((pts, _)) = shown {
                slot.start = pts.clamp(0.0, max_start);
                start_edit = true;
            }
        }
        ui.add_space(6.0);
        ui.label(RichText::new(tr.end).color(TEXT_DIM));
        let min_end = (slot.start + fd).min(duration);
        if time_field(ui, &mut slot.end, min_end..=duration.max(min_end), tr).changed() {
            end_edit = true;
        }
        let to = if text { widgets::chip(ui, tr.to_here, false).on_hover_text(tr.to_here_tip) } else { widgets::icon_chip(ui, Icon::MarkOut, tr.to_here_tip) };
        if to.clicked() {
            if let Some((pts, dur)) = shown {
                slot.end = (pts + dur).clamp(min_end, duration.max(min_end));
                end_edit = true;
            }
        }
        // Always the same width, so the row does not jump when the trim changes.
        let trimmed = slot.ready() && (slot.start > 0.0 || slot.end < duration);
        let (r, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
        if trimmed {
            let resp = ui.interact(r, Id::unique(("reset-trim", idx)), Sense::click());
            let p = ui.painter();
            if resp.hovered() {
                p.rect_filled(r, 7.0, FIELD_HOVER);
            }
            widgets::paint_icon(p, r.center(), 6.0, Icon::Close, if resp.hovered() { TEXT } else { TEXT_DIM });
            reset = resp.on_hover_text(tr.reset_trim).on_hover_cursor(CursorIcon::PointingHand).clicked();
        }
        if reset {
            slot.start = 0.0;
            slot.end = duration;
        }
        // Trimming re-aligns the playhead so the edited edge is on screen.
        let len = slot.length();
        if start_edit || end_edit {
            self.playing = false;
        }
        if start_edit || reset {
            self.t = 0.0;
        }
        if end_edit {
            self.t = len.max(0.0);
        }
    }

    /// The trim bar.
    fn trim_controls(&mut self, ui: &mut Ui, idx: usize) {
        let color = SLOT_COLORS[idx];
        let clock = self.clock(idx);
        let slot = &mut self.slots[idx];
        let duration = slot.duration();
        let fd = slot.frame_dur();
        let shown = slot.shown_frame();
        let mut retime: Option<f64> = None; // new playhead (timeline time)

        // The playhead, unless the picture is still catching up with it (then the picture's
        // time). Before the first frame (B-frame delay) the playhead stays put.
        let pos = slot.ready().then(|| shown.map_or(slot.pos, |(p, d)| if slot.pos < p + d { slot.pos } else { p }));
        let out = widgets::trim_bar(ui, Id::unique(("trim", idx)), duration, &mut slot.start, &mut slot.end, fd, pos, color);
        if let Some(v) = out.seek {
            if v >= slot.start && v <= slot.end {
                retime = Some(if clock.synced() { clock.t_of(v) } else { (v - slot.start) / slot.speed });
            }
        }
        if out.start_changed {
            retime = Some(0.0);
        }
        if out.end_changed {
            retime = Some(slot.length());
        }
        if out.drag_started {
            self.scrub_resume.get_or_insert(self.playing);
            self.playing = false;
        }
        if out.drag_stopped {
            self.playing = self.scrub_resume.take().unwrap_or(false);
            self.last_tick = None;
        }
        if out.start_changed || out.end_changed {
            self.playing = false;
        }
        if let Some(t) = retime {
            self.t = t.max(0.0);
        }
    }

    fn viewport(&mut self, ui: &mut Ui) {
        let tr = self.tr();
        let rect = ui.available_rect_before_wrap();
        self.layers.viewport = rect;
        self.layers.video_rects = [None, None];
        ui.painter().rect_filled(rect, 0.0, BG);
        let area = rect.shrink2(vec2(14.0, 10.0));
        let both_empty = self.slots.iter().all(|s| s.video.is_none());
        // Where each video is on screen, for drawing, and the area it is fitted in (it shows
        // only there, zoomed in).
        let mut rects: [Option<Rect>; 2] = [None, None];
        let mut clips = [area; 2];

        let gpu_failed = self.gpu.lock().unwrap_or_else(|e| e.into_inner()).failed();
        let both = self.slots.iter().all(|s| s.video.is_some());
        let mut wipe_area = None;
        if self.mode == ViewMode::Single {
            let i = self.single;
            if self.slots[i].video.is_some() {
                self.paint_video(ui, area, i, 1.0, area);
                rects[i] = self.video_rect(ui, area, i);
                if let Some(r) = rects[i].filter(|_| !gpu_failed) {
                    self.paint_ghosts(ui, r, i, area);
                }
            } else {
                self.placeholder(ui, area, i);
            }
        } else if self.mode == ViewMode::SideBySide || both_empty {
            let gap = 10.0;
            let w = (area.width() - gap) / 2.0;
            for i in 0..2 {
                let r = Rect::from_min_size(pos2(area.left() + i as f32 * (w + gap), area.top()), vec2(w, area.height()));
                clips[i] = r;
                if self.slots[i].video.is_some() {
                    self.paint_video(ui, r, i, 1.0, r);
                    rects[i] = self.video_rect(ui, r, i);
                    if let Some(v) = rects[i].filter(|_| !gpu_failed) {
                        self.paint_ghosts(ui, v, i, r);
                    }
                } else {
                    self.placeholder(ui, r, i);
                }
            }
        } else {
            let r = [self.video_rect(ui, area, 0), self.video_rect(ui, area, 1)];
            let pictures = (0..2).all(|i| self.slots[i].has_picture() && self.slots[i].error().is_none());
            match (self.blend, r) {
                (crate::project::Blend::Difference, [Some(ra), Some(rb)]) if both && pictures && !gpu_failed => {
                    let mode = render::PairMode::Difference { gain: self.diff_gain };
                    let surfaces = [self.slots[0].surface.clone(), self.slots[1].surface.clone()];
                    ui.painter_at(area).add(render::paint_pair(ra.union(rb).intersect(area), surfaces, [ra, rb], self.gpu.clone(), mode, self.view.look));
                    rects = r;
                }
                (crate::project::Blend::Wipe, _) if both => {
                    // The part on screen, so that the line stays in view when zoomed in.
                    let u = r.iter().flatten().copied().reduce(|a, b| a.union(b)).unwrap_or(area).intersect(area);
                    let x = u.left() + u.width() * self.wipe;
                    self.paint_video(ui, area, 0, 1.0, Rect::from_min_max(area.min, pos2(x, area.max.y)));
                    self.paint_video(ui, area, 1, 1.0, Rect::from_min_max(pos2(x, area.min.y), area.max));
                    rects = r;
                    wipe_area = Some(u);
                }
                _ => {
                    for i in 0..2 {
                        if self.slots[i].video.is_some() {
                            let alpha = if i == 1 && self.slots[0].video.is_some() { self.opacity } else { 1.0 };
                            self.paint_video(ui, area, i, alpha, area);
                            rects[i] = self.video_rect(ui, area, i);
                        }
                    }
                }
            }
        }
        for i in 0..2 {
            if let Some(r) = rects[i].filter(|_| self.slots[i].has_picture() || self.slots[i].texture.is_some()) {
                self.paint_layers(ui, r, i, clips[i]);
            }
        }
        self.compare_overlay(ui, rects, area);
        self.layers.video_rects = rects;
        self.layers.video_clips = [0, 1].map(|i| rects[i].map(|_| clips[i]));
        self.zoom_pan(ui, area, rects, clips);
        if self.layers.open {
            self.draw_input(ui, area, rects);
        }
        // On top of the drawing input: the wipe line is dragged even while drawing.
        if let Some(u) = wipe_area {
            self.wipe_handle(ui, u);
        }
        if !both_empty {
            self.view_badge(ui, area);
        }
        if self.mode == ViewMode::Single {
            if self.slots[self.single].video.is_some() {
                self.video_label(ui, area, self.single, Align2::LEFT_TOP);
            }
        } else if self.mode == ViewMode::SideBySide || both_empty {
            for i in 0..2 {
                if self.slots[i].video.is_some() {
                    let w = (area.width() - 10.0) / 2.0;
                    let r = Rect::from_min_size(pos2(area.left() + i as f32 * (w + 10.0), area.top()), vec2(w, area.height()));
                    self.video_label(ui, r, i, Align2::LEFT_TOP);
                }
            }
        } else {
            for i in 0..2 {
                if self.slots[i].video.is_some() {
                    let anchor = if i == 0 { Align2::LEFT_TOP } else { Align2::RIGHT_TOP };
                    self.video_label(ui, area, i, anchor);
                }
            }
            if let Some(missing) = self.slots.iter().position(|s| s.video.is_none()) {
                let text = fill(tr.not_loaded, &[&SLOT_NAMES[missing]]);
                let g = ui.painter().layout_no_wrap(text.clone(), regular(13.0), TEXT);
                let r = Rect::from_center_size(pos2(area.center().x, area.bottom() - 34.0), vec2(g.size().x + 64.0, 44.0));
                let resp = ui.interact(r, Id::unique("overlay-missing"), Sense::click());
                let p = ui.painter();
                p.rect(r, 10.0, CARD.gamma_multiply(0.94), Stroke::new(1.0, if resp.hovered() { SLOT_COLORS[missing] } else { BORDER }), StrokeKind::Inside);
                widgets::badge(p, pos2(r.left() + 24.0, r.center().y), 10.0, missing);
                p.text(pos2(r.left() + 44.0, r.center().y), Align2::LEFT_CENTER, text, regular(13.0), TEXT);
                if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    let ctx = ui.ctx().clone();
                    self.open_dialog(missing, &ctx);
                }
            }
        }
    }

    /// The wheel zooms at the pointer (and so does a pinch); the middle button drags the
    /// picture, and so does the left one when zoomed in and not drawing. `clips`: the area
    /// each video is fitted in.
    fn zoom_pan(&mut self, ui: &mut Ui, area: Rect, rects: [Option<Rect>; 2], clips: [Rect; 2]) {
        if rects.iter().all(Option::is_none) {
            self.view.panning = false;
            return;
        }
        let ctx = ui.ctx().clone();
        let layer = ui.layer_id();
        let ours = |p: egui::Pos2| area.contains(p) && ctx.layer_id_at(p) == Some(layer);
        let cell_at = |p: egui::Pos2| clips.iter().copied().find(|c| c.contains(p)).unwrap_or(area);
        let (scroll, pinch, mid_pressed, mid_down, delta, hover) = ui.input(|i| {
            (
                i.smooth_scroll_delta.y,
                i.zoom_delta(),
                i.pointer.button_pressed(egui::PointerButton::Middle),
                i.pointer.middle_down(),
                i.pointer.delta(),
                i.pointer.hover_pos(),
            )
        });
        if let Some(p) = hover.filter(|&p| ours(p)) {
            let k = pinch * (scroll * 0.004).exp();
            if (k - 1.0).abs() > 1e-4 {
                self.view.zoom_at(k, p, cell_at(p));
            }
            if mid_pressed {
                self.view.panning = true;
            }
        }
        if !mid_down {
            self.view.panning = false;
        }
        let cell = hover.map_or(area, cell_at);
        if self.view.panning {
            self.view.pan_by(delta, cell);
            ctx.set_cursor_icon(CursorIcon::Grabbing);
        } else if self.view.zoomed() && !self.layers.open {
            let resp = ui.interact(area, Id::unique("view-pan"), Sense::drag());
            if resp.dragged_by(egui::PointerButton::Primary) {
                self.view.pan_by(resp.drag_delta(), cell);
                ctx.set_cursor_icon(CursorIcon::Grabbing);
            } else if resp.hovered() {
                ctx.set_cursor_icon(CursorIcon::Grab);
            }
        }
    }

    /// Zoom, mirror and grey, while they are on, at the bottom left of the view; a click goes
    /// back to the plain picture.
    fn view_badge(&mut self, ui: &mut Ui, area: Rect) {
        let tr = self.tr();
        let v = self.view;
        if !v.zoomed() && !v.look.flip && !v.look.gray {
            return;
        }
        let mut parts = Vec::new();
        if v.zoomed() {
            parts.push(format!("{:.0}%", v.zoom * 100.0));
        }
        if v.look.flip {
            parts.push(tr.view_mirrored.to_owned());
        }
        if v.look.gray {
            parts.push(tr.view_gray.to_owned());
        }
        let text = parts.join("  ·  ");
        let g = ui.painter().layout_no_wrap(text, semibold(12.5), TEXT);
        let r = Rect::from_min_size(pos2(area.left() + 10.0, area.bottom() - 36.0), vec2(g.size().x + 24.0, 26.0));
        let resp = ui.interact(r, Id::unique("view-badge"), Sense::click());
        let p = ui.painter();
        p.rect(r, 13.0, Color32::from_black_alpha(if resp.hovered() { 210 } else { 165 }), Stroke::new(1.0, if resp.hovered() { TEXT_DIM } else { Color32::TRANSPARENT }), StrokeKind::Inside);
        p.galley(pos2(r.left() + 12.0, r.center().y - g.size().y / 2.0), g, TEXT);
        if resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tr.view_reset_tip).clicked() {
            self.view = View::default();
        }
    }

    /// The rect the video of `idx` occupies inside `area`.
    fn video_rect(&self, ui: &Ui, area: Rect, idx: usize) -> Option<Rect> {
        let aspect = self.slots[idx].info()?.aspect.max(0.01);
        let (aw, ah) = (area.width(), area.height());
        let (w, h) = if aw / ah > aspect { (ah * aspect, ah) } else { (aw, aw / aspect) };
        let r = Rect::from_center_size(area.center() + self.view.pan * area.size(), vec2(w, h) * self.view.zoom);
        let ppp = ui.ctx().pixels_per_point();
        let snap = |v: f32| (v * ppp).round() / ppp;
        Some(Rect::from_min_max(pos2(snap(r.min.x), snap(r.min.y)), pos2(snap(r.max.x), snap(r.max.y))))
    }

    /// The wipe line between A (left) and B (right), dragged to move it.
    fn wipe_handle(&mut self, ui: &mut Ui, u: Rect) {
        let x = u.left() + u.width() * self.wipe;
        let grab = Rect::from_min_max(pos2(x - 8.0, u.top()), pos2(x + 8.0, u.bottom()));
        let resp = ui.interact(grab, Id::unique("wipe-line"), Sense::drag());
        if let Some(pos) = resp.interact_pointer_pos().filter(|_| resp.dragged()) {
            self.wipe = ((pos.x - u.left()) / u.width().max(1.0)).clamp(0.0, 1.0);
        }
        let x = u.left() + u.width() * self.wipe;
        let hot = resp.hovered() || resp.dragged();
        let p = ui.painter();
        p.line_segment([pos2(x, u.top()), pos2(x, u.bottom())], Stroke::new(3.0, Color32::from_black_alpha(120)));
        p.line_segment([pos2(x, u.top()), pos2(x, u.bottom())], Stroke::new(1.5, if hot { TEXT } else { TEXT.gamma_multiply(0.85) }));
        let c = pos2(x, u.center().y);
        p.circle(c, 13.0, CARD.gamma_multiply(0.95), Stroke::new(1.0, if hot { TEXT } else { BORDER }));
        let arrow = |d: f32| [c + vec2(d * 3.0, -4.0), c + vec2(d * 8.0, 0.0), c + vec2(d * 3.0, 4.0)];
        for d in [-1.0, 1.0] {
            p.add(egui::Shape::convex_polygon(arrow(d).to_vec(), TEXT_DIM, Stroke::NONE));
        }
        resp.on_hover_cursor(CursorIcon::ResizeHorizontal).on_hover_text(self.tr().wipe_tip);
    }

    /// Paints video `idx` in `area`, only inside `clip`.
    fn paint_video(&self, ui: &Ui, area: Rect, idx: usize, alpha: f32, clip: Rect) {
        let tr = self.tr();
        let slot = &self.slots[idx];
        let p = ui.painter_at(area.intersect(clip));
        if let Some(err) = slot.error() {
            let r = Rect::from_center_size(area.center(), vec2(area.width().min(420.0), 96.0));
            p.rect(r, 10.0, CARD, Stroke::new(1.0, DANGER.gamma_multiply(0.6)), StrokeKind::Inside);
            p.text(r.center() - vec2(0.0, 18.0), Align2::CENTER_CENTER, tr.cant_open, semibold(15.0), DANGER);
            let g = p.layout(error_text(tr, err), regular(12.5), TEXT_DIM, r.width() - 28.0);
            p.galley(pos2(r.center().x - g.size().x / 2.0, r.center().y - 2.0), g, TEXT_DIM);
            return;
        }
        let gpu_failed = self.gpu.lock().unwrap_or_else(|e| e.into_inner()).failed();
        match (self.video_rect(ui, area, idx), &slot.texture) {
            (Some(r), _) if !gpu_failed && slot.has_picture() => {
                p.add(render::paint(r, area.intersect(clip), slot.surface.clone(), self.gpu.clone(), alpha, self.view.look));
            }
            (Some(r), Some(tex)) if gpu_failed => {
                let uv = if self.view.look.flip { Rect::from_min_max(pos2(1.0, 0.0), pos2(0.0, 1.0)) } else { Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)) };
                p.image(tex.id(), r, uv, Color32::WHITE.gamma_multiply(alpha));
            }
            (r, _) => {
                let r = r.unwrap_or(area);
                p.rect_filled(r, 0.0, Color32::from_rgb(0x0E, 0x10, 0x15));
                p.text(r.center(), Align2::CENTER_CENTER, tr.loading, regular(13.0), TEXT_FAINT);
            }
        }
    }

    fn video_label(&self, ui: &Ui, area: Rect, idx: usize, anchor: Align2) {
        let slot = &self.slots[idx];
        // In overlay mode both labels sit on the common picture area, so a narrow (portrait)
        // video on top does not squeeze its label.
        let r = if self.mode == ViewMode::Overlay {
            (0..2)
                .filter(|&i| self.slots[i].video.is_some())
                .filter_map(|i| self.video_rect(ui, area, i))
                .reduce(|a, b| a.union(b))
                .unwrap_or(area)
        } else {
            self.video_rect(ui, area, idx).unwrap_or(area)
        };
        // Zoomed in: on the part shown.
        let r = r.intersect(area);
        let p = ui.painter_at(area);
        let tag = self.compare_tag(idx).or_else(|| ((slot.speed - 1.0).abs() > 1e-9).then(|| fmt_speed(slot.speed)));
        let speed = tag.map(|t| p.layout_no_wrap(t, semibold(12.5), SLOT_COLORS[idx]));
        let speed_w = speed.as_ref().map_or(0.0, |g| g.size().x + 8.0);
        let share = if self.mode == ViewMode::Overlay { 0.45 } else { 0.9 };
        let max_w = (r.width() * share).max(90.0);
        let mut job = egui::text::LayoutJob::simple_singleline(slot.name.clone(), regular(12.5), TEXT);
        job.wrap = egui::text::TextWrapping::truncate_at_width((max_w - 40.0 - speed_w).max(30.0));
        let g = p.layout_job(job);
        let size = vec2(g.size().x + speed_w + 36.0, 26.0);
        let pos = if anchor == Align2::RIGHT_TOP {
            pos2(r.right() - 10.0 - size.x, r.top() + 10.0)
        } else {
            pos2(r.left() + 10.0, r.top() + 10.0)
        };
        let pill = Rect::from_min_size(pos, size);
        p.rect_filled(pill, 13.0, Color32::from_black_alpha(165));
        widgets::badge(&p, pos2(pill.left() + 13.0, pill.center().y), 8.0, idx);
        let text_x = pill.left() + 27.0;
        let gw = g.size().x;
        p.galley(pos2(text_x, pill.center().y - g.size().y / 2.0), g, TEXT);
        if let Some(sg) = speed {
            p.galley(pos2(text_x + gw + 8.0, pill.center().y - sg.size().y / 2.0), sg, TEXT);
        }
    }

    fn placeholder(&mut self, ui: &mut Ui, r: Rect, idx: usize) {
        let tr = self.tr();
        let resp = ui.interact(r, Id::unique(("placeholder", idx)), Sense::click());
        let hovered = resp.hovered();
        let p = ui.painter_at(r);
        let color = SLOT_COLORS[idx];
        p.rect_filled(r, 12.0, if hovered { Color32::from_rgb(0x11, 0x14, 0x1A) } else { Color32::from_rgb(0x0D, 0x0F, 0x14) });
        let border = if hovered { color.gamma_multiply(0.7) } else { BORDER };
        let inner = r.shrink(1.0);
        let pts = [inner.left_top(), inner.right_top(), inner.right_bottom(), inner.left_bottom(), inner.left_top()];
        p.extend(egui::Shape::dashed_line(&pts, Stroke::new(1.2, border), 7.0, 5.0));

        let c = r.center();
        p.circle_filled(c - vec2(0.0, 34.0), 26.0, color.gamma_multiply(if hovered { 0.28 } else { 0.18 }));
        widgets::badge(&p, c - vec2(0.0, 34.0), 15.0, idx);
        p.text(c + vec2(0.0, 12.0), Align2::CENTER_CENTER, fill(tr.video_n, &[&SLOT_NAMES[idx]]), semibold(16.0), TEXT);
        p.text(c + vec2(0.0, 36.0), Align2::CENTER_CENTER, tr.placeholder_hint, regular(13.0), TEXT_DIM);
        p.text(c + vec2(0.0, 56.0), Align2::CENTER_CENTER, "MP4 · MOV · MKV · AVI · WMV · WebM", regular(11.5), TEXT_FAINT);
        if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            let ctx = ui.ctx().clone();
            self.open_dialog(idx, &ctx);
        }
    }

    fn drop_hint(&self, ctx: &egui::Context) {
        let tr = self.tr();
        let hovered: Vec<Option<PathBuf>> = ctx.input(|i| i.raw.hovered_files.iter().map(|f| f.path.clone()).collect());
        if hovered.is_empty() {
            return;
        }
        let screen = ctx.content_rect();
        let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::unique("drop-hint")));
        p.rect_filled(screen, 0.0, Color32::from_black_alpha(170));
        let r = Rect::from_center_size(screen.center(), vec2(440.0, 120.0));
        p.rect(r, 14.0, CARD, Stroke::new(1.5, TEXT_DIM), StrokeKind::Inside);
        let target = if hovered.iter().flatten().any(|p| is_project(p)) {
            tr.drop_project.to_owned()
        } else if hovered.len() >= 2 {
            tr.drop_two.to_owned()
        } else {
            match self.slots.iter().position(|s| s.video.is_none()) {
                Some(i) => fill(tr.drop_into, &[&SLOT_NAMES[i]]),
                None => tr.drop_ask.to_owned(),
            }
        };
        p.text(r.center() - vec2(0.0, 16.0), Align2::CENTER_CENTER, tr.release, semibold(18.0), TEXT);
        p.text(r.center() + vec2(0.0, 16.0), Align2::CENTER_CENTER, target, regular(13.5), TEXT_DIM);
    }

    fn drop_chooser(&mut self, ctx: &egui::Context) {
        let tr = self.tr();
        let Some(path) = self.pending_drop.clone() else { return };
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut choice: Option<Option<usize>> = None;
        let mut as_version = false;
        let modal = egui::Modal::new(Id::unique("drop-chooser")).frame(modal_frame()).show(ctx, |ui| {
            ui.set_width(360.0);
            ui.label(RichText::new(tr.where_open).font(semibold(17.0)).color(TEXT));
            ui.add(Label::new(RichText::new(&name).color(TEXT_DIM)).truncate());
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                for i in 0..2 {
                    let (r, resp) = ui.allocate_exact_size(vec2(172.0, 64.0), Sense::click());
                    let p = ui.painter();
                    let hovered = resp.hovered();
                    p.rect(
                        r,
                        10.0,
                        if hovered { FIELD_HOVER } else { FIELD },
                        Stroke::new(1.0, if hovered { SLOT_COLORS[i] } else { BORDER }),
                        StrokeKind::Inside,
                    );
                    widgets::badge(p, pos2(r.left() + 26.0, r.center().y), 12.0, i);
                    p.text(pos2(r.left() + 48.0, r.center().y - 9.0), Align2::LEFT_CENTER, fill(tr.into_slot, &[&SLOT_NAMES[i]]), semibold(14.0), TEXT);
                    let mut job = egui::text::LayoutJob::simple_singleline(self.slots[i].name.clone(), regular(11.5), TEXT_DIM);
                    job.wrap = egui::text::TextWrapping::truncate_at_width(r.width() - 58.0);
                    let g = p.layout_job(job);
                    p.galley(pos2(r.left() + 48.0, r.center().y + 2.0), g, TEXT_DIM);
                    if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        choice = Some(Some(i));
                    }
                }
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if widgets::button(ui, Some(Icon::Plus), tr.as_new_version).on_hover_text(tr.as_new_version_tip).clicked() {
                    as_version = true;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::button(ui, None, tr.cancel).clicked() {
                        choice = Some(None);
                    }
                });
            });
        });
        if modal.should_close() && choice.is_none() && !as_version {
            choice = Some(None);
        }
        if as_version {
            self.pending_drop = None;
            self.add_version(MediaSource::File(path), "", None, ctx);
        } else if let Some(c) = choice {
            self.pending_drop = None;
            if let Some(i) = c {
                self.load(i, MediaSource::File(path), ctx);
            }
        }
    }

    fn message_box(&mut self, ctx: &egui::Context) {
        let tr = self.tr();
        let Some((title, text)) = self.message.clone() else { return };
        let mut close = false;
        let modal = egui::Modal::new(Id::unique("message")).frame(modal_frame()).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(RichText::new(title).font(semibold(17.0)).color(TEXT));
            ui.add_space(6.0);
            ui.label(RichText::new(text).color(TEXT_DIM));
            ui.add_space(12.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                close = widgets::primary_button(ui, tr.ok).clicked();
            });
        });
        if close || modal.should_close() {
            self.message = None;
        }
    }
}

/// The version a slot shows, opening the list of versions to pick another one. Returns the
/// pick: Some(id), or None to add a version.
fn version_chip(ui: &mut Ui, tr: &Tr, idx: usize, label: &str, versions: &[(u64, String, String, String, usize, Option<usize>)]) -> Option<Option<u64>> {
    let g = ui.painter().layout_no_wrap(label.to_owned(), semibold(12.5), TEXT);
    let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 30.0, 22.0), Sense::click());
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    let p = ui.painter();
    p.rect(r, 11.0, if open || resp.hovered() { FIELD_HOVER } else { FIELD }, Stroke::new(1.0, SLOT_COLORS[idx].gamma_multiply(0.5)), StrokeKind::Inside);
    p.galley(pos2(r.left() + 10.0, r.center().y - g.size().y / 2.0), g, TEXT);
    widgets::paint_icon(p, pos2(r.right() - 11.0, r.center().y + 1.0), 4.5, Icon::Chevron, TEXT_DIM);
    let resp = resp.on_hover_text(tr.versions_tip).on_hover_cursor(CursorIcon::PointingHand);
    let mut pick = None;
    egui::Popup::menu(&resp).width(320.0).show(|ui| {
        ui.label(RichText::new(fill(tr.versions_in, &[&SLOT_NAMES[idx]])).font(regular(12.0)).color(TEXT_FAINT));
        for (id, label, file, author, comments, shown) in versions.iter().rev() {
            let hint = match shown {
                Some(j) if *j != idx => SLOT_NAMES[*j].to_owned(),
                _ if *comments > 0 => fill(tr.comments_short, &[comments]),
                _ => String::new(),
            };
            let mut text = format!("{label}  ·  {file}");
            if !author.is_empty() {
                text.push_str(&format!("  ·  {author}"));
            }
            if text.chars().count() > 46 {
                text = text.chars().take(45).collect::<String>() + "…";
            }
            if widgets::menu_item(ui, None, &text, &hint, *shown == Some(idx)).on_hover_text(file).clicked() {
                pick = Some(Some(*id));
            }
        }
        ui.separator();
        if widgets::menu_item(ui, Some(Icon::Plus), tr.add_version, "", false).clicked() {
            pick = Some(None);
        }
    });
    pick
}

fn modal_frame() -> Frame {
    Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(20))
}

/// Time input in `m:ss.mmm`, draggable.
const TIME_FIELD_W: f32 = 84.0;

fn time_field(ui: &mut Ui, value: &mut f64, range: std::ops::RangeInclusive<f64>, tr: &Tr) -> egui::Response {
    ui.add_sized(
        [TIME_FIELD_W, 26.0],
        DragValue::new(value)
            .range(range)
            .speed(0.01)
            .custom_formatter(|v, _| fmt_time(v, 3))
            .custom_parser(parse_time),
    )
    .on_hover_text(tr.time_tip)
}

fn error_text(tr: &Tr, e: &VideoError) -> String {
    match e {
        VideoError::NotFound => tr.err_not_found.into(),
        VideoError::Unsupported => tr.err_unsupported.into(),
        VideoError::NoDecoder => tr.err_decoder.into(),
        VideoError::NoVideo => tr.err_no_video.into(),
        VideoError::Other(m) => fill(tr.err_other, &[m]),
        VideoError::Decode(m) => fill(tr.err_decode, &[m]),
    }
}

/// Human-readable size.
fn fmt_bytes(tr: &Tr, b: u64) -> String {
    let b = b as f64;
    if b >= 1e9 {
        format!("{:.1} {}", b / 1e9, tr.bytes_gb)
    } else if b >= 1e6 {
        format!("{:.0} {}", b / 1e6, tr.bytes_mb)
    } else {
        format!("{:.0} {}", (b / 1e3).max(1.0), tr.bytes_kb)
    }
}
