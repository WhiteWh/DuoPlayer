//! The projects panel: a review folder's clips to go through one by one, or the recent
//! projects and folders. Also autosaving: the review folder's file, opened projects, and the
//! session (restored at the next start).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant, SystemTime};

use eframe::egui::{self, Align2, CursorIcon, Frame, Margin, Rect, RichText, Sense, Shape, Stroke, Ui, pos2, vec2};
use serde::{Deserialize, Serialize};

use super::{After, App, Snapshot};
use crate::decoder::MediaSource;
use crate::i18n::{Tr, fill};
use crate::project::{self, ProjectData};
use crate::theme::*;
use crate::widgets::{self, Icon};
use crate::workspace::{self, Agent, Hand, Item, Status, Update, Workspace};

const ROW_H: f32 = 64.0;
const THUMB: egui::Vec2 = vec2(96.0, 54.0);
/// How long the state has to stay the same before it is saved.
const SETTLE: Duration = Duration::from_millis(800);
const PROJECT_SETTLE: Duration = Duration::from_millis(1500);
const SCAN_EVERY: Duration = Duration::from_secs(3);

/// What is on screen and where it lives, to save it once it stops changing.
#[derive(PartialEq)]
struct Seen {
    snap: Snapshot,
    folder: Option<PathBuf>,
    item: Option<u64>,
    project: Option<PathBuf>,
}

/// Done for the settled state: stored in the review folder and the session; project saved.
const STORED: u8 = 1;
const SAVED: u8 = 2;

#[derive(Clone, Copy, PartialEq, Default)]
pub enum Filter {
    #[default]
    All,
    ToReview,
    Done,
}

/// What was open, to open it again at the next start.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Session {
    Folder(PathBuf),
    Project(PathBuf),
    Untitled(ProjectData),
}

/// Where the session is kept; `DUO_SESSION_FILE` moves it (for tests).
fn session_file() -> Option<PathBuf> {
    if let Some(f) = std::env::var_os("DUO_SESSION_FILE") {
        return Some(PathBuf::from(f));
    }
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("DuoPlayer").join("session.json"))
}

/// Scripted test runs leave the session alone unless told where to keep it.
fn session_off(scripted: bool) -> bool {
    scripted && std::env::var_os("DUO_SESSION_FILE").is_none()
}

/// Writes files on a thread of its own, newest last.
struct Writer(Sender<(PathBuf, Vec<u8>)>);

impl Default for Writer {
    fn default() -> Self {
        let (tx, rx) = channel::<(PathBuf, Vec<u8>)>();
        let _ = std::thread::Builder::new().name("autosave".into()).spawn(move || {
            for (path, bytes) in rx {
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                if let Err(_e) = workspace::write_atomic(&path, &bytes) {
                    dlog!("autosave {}: {_e}", path.display());
                }
            }
        });
        Self(tx)
    }
}

#[derive(Default)]
pub struct LibraryState {
    pub ws: Option<Workspace>,
    /// The panel is shown.
    pub panel: bool,
    filter: Filter,
    thumbs: Option<crate::thumbs::Thumbs>,
    previews: HashMap<u64, Option<MediaSource>>,
    recent_previews: HashMap<PathBuf, Option<MediaSource>>,
    last_scan: Option<Instant>,
    /// The current state, since when it is so, and what was done once it settled.
    seen: Option<(Seen, Instant, u8)>,
    session: Option<Session>,
    writer: Writer,
    /// Video files on screen and when they last changed: a changed one is reloaded once it
    /// stops changing.
    watched: HashMap<PathBuf, (Option<SystemTime>, bool)>,
    last_watch: Option<Instant>,
    scroll_to_current: bool,
    pub notice: Option<(String, Instant)>,
    /// What was updated in the clip on screen when the user opened it: no longer news, but
    /// still said while it is on screen.
    pub looked: Option<(u64, Update)>,
}

/// What an update changed: "v5 · fixed: 2".
fn update_text(tr: &Tr, u: &Update) -> String {
    let mut parts = Vec::new();
    if !u.version.is_empty() {
        parts.push(u.version.clone());
    }
    if u.again {
        parts.push(tr.update_again.to_owned());
    }
    for (n, t) in [(u.fixed, tr.update_fixed), (u.replies, tr.update_replies), (u.comments, tr.update_comments)] {
        if n > 0 {
            parts.push(fill(t, &[&n]));
        }
    }
    parts.join(" · ")
}

/// How long ago `at` (seconds since 1970) was.
fn ago(tr: &Tr, at: u64) -> String {
    let m = workspace::now().saturating_sub(at) / 60;
    match m {
        0 => tr.just_now.to_owned(),
        1..60 => fill(tr.minutes_ago, &[&m]),
        60..1440 => fill(tr.hours_ago, &[&(m / 60)]),
        _ => fill(tr.days_ago, &[&(m / 1440)]),
    }
}

/// An agent's name, short enough for a button.
fn short(name: &str) -> String {
    if name.chars().count() > 24 { name.chars().take(23).collect::<String>() + "…" } else { name.to_owned() }
}

impl App {
    fn thumbs(&mut self, ctx: &egui::Context) -> &mut crate::thumbs::Thumbs {
        self.library.thumbs.get_or_insert_with(|| crate::thumbs::Thumbs::new(ctx))
    }

    /// The item on screen, when a review folder is open.
    pub(super) fn current_item(&self) -> Option<&Item> {
        let ws = self.library.ws.as_ref()?;
        ws.get(ws.current?)
    }

    /// Whether the item on screen keeps its state in the review folder's file.
    pub(super) fn in_review_item(&self) -> bool {
        self.current_item().is_some_and(|i| i.data.is_some())
    }

    /// The state of the videos and comments, with the videos' paths, for the folder's file or
    /// the session.
    pub(super) fn linked_data(&self, dir: Option<&Path>) -> ProjectData {
        let mut data = self.project_data();
        let sources = self.all_sources();
        for (s, src) in data.videos_mut().zip(&sources) {
            let (Some(s), Some(MediaSource::File(p))) = (s, src) else { continue };
            let linked = match dir {
                Some(d) => project::linked_slot(p, d),
                None => project::linked_slot(p, p.parent().unwrap_or(Path::new("."))),
            };
            s.path = linked.path;
            s.relative = if dir.is_some() { linked.relative } else { None };
        }
        data
    }

    /// Puts the item on screen back into the review folder's file (written soon after).
    pub(super) fn store_item(&mut self) {
        let Some(ws) = &self.library.ws else { return };
        let Some(id) = ws.current else { return };
        if !self.in_review_item() {
            return;
        }
        let data = self.linked_data(Some(&ws.folder.clone()));
        let ws = self.library.ws.as_mut().unwrap();
        if let Some(item) = ws.get_mut(id) {
            if item.data.as_ref() != Some(&data) {
                item.data = Some(data);
            }
        }
    }

    fn flush_folder(&mut self) {
        self.store_item();
        if let Some(ws) = &mut self.library.ws {
            if let Some(bytes) = ws.pending() {
                let _ = workspace::write_atomic(&ws.file(), &bytes);
            }
        }
    }

    /// Opens a review folder (after the unsaved-changes question, through `request`).
    pub(super) fn open_folder(&mut self, folder: PathBuf, ctx: &egui::Context) {
        self.close_folder();
        match Workspace::open(&folder) {
            Ok(ws) => {
                self.new_project();
                self.settings.add_recent_folder(&ws.folder);
                let first = ws.current.filter(|c| ws.get(*c).is_some_and(|i| !i.hidden)).or_else(|| ws.shown().next().map(|i| i.id));
                self.library.ws = Some(ws);
                self.library.panel = true;
                self.library.previews.clear();
                self.library.last_scan = Some(Instant::now());
                if let Some(id) = first {
                    self.load_item(id, ctx);
                }
                self.library.scroll_to_current = true;
            }
            Err(e) => {
                let tr = self.tr();
                self.message = Some((tr.open_failed.to_owned(), format!("{}\n\n{e}", folder.display())));
            }
        }
    }

    /// Leaves the review folder, saving it; what is on screen stays.
    pub(super) fn close_folder(&mut self) {
        if self.library.ws.is_none() {
            return;
        }
        self.flush_folder();
        self.library.ws = None;
        self.library.previews.clear();
    }

    /// Shows another item: saves the one on screen first.
    pub(super) fn select_item(&mut self, id: u64, ctx: &egui::Context) {
        let Some(ws) = &self.library.ws else { return };
        if self.project.modal_open() {
            return;
        }
        if ws.current == Some(id) {
            self.look(id);
            return;
        }
        if ws.get(id).is_none() {
            return;
        }
        // An item with a project of its own: save it, then come back here.
        if self.current_item().is_some_and(|i| i.project.is_some()) && self.project.path.is_some() && self.dirty() {
            self.save(Some(After::Item(id)));
            return;
        }
        self.store_item();
        self.load_item(id, ctx);
        self.library.scroll_to_current = true;
    }

    /// The user looks at a clip: its update is no longer news.
    fn look(&mut self, id: u64) {
        if let Some(u) = self.library.ws.as_mut().and_then(|w| w.get_mut(id)).and_then(|i| i.update.take()) {
            self.library.looked = Some((id, u));
        }
    }

    pub(super) fn load_item(&mut self, id: u64, ctx: &egui::Context) {
        // What came for the clip that was on screen has been seen.
        if let Some(prev) = self.library.ws.as_ref().and_then(|w| w.current).filter(|&p| p != id) {
            self.look(prev);
        }
        self.library.looked = None;
        self.look(id);
        let Some(ws) = &self.library.ws else { return };
        let Some(item) = ws.get(id).cloned() else { return };
        dlog!("item {id}: {}", item.name);
        match &item.project {
            Some(_) => {
                let path = self.library.ws.as_ref().unwrap().project_path(&item).unwrap();
                self.open_project_file(path, false, ctx);
            }
            None => {
                let ws = self.library.ws.as_ref().unwrap();
                let (sources, pool) = (ws.sources(&item), ws.pool_sources(&item));
                self.new_project();
                if let Some(data) = item.data.clone() {
                    self.apply_project(data, sources, pool, ctx);
                }
                self.project.path = None;
                self.project.saved = Some(self.snapshot());
            }
        }
        let ws = self.library.ws.as_mut().unwrap();
        ws.current = Some(id);
        if let Some(i) = ws.get_mut(id) {
            if i.status == Status::New {
                i.status = Status::Seen;
            }
        }
        self.library.seen = None;
    }

    /// The items shown with the current filter, in order.
    fn listed(&self) -> Vec<u64> {
        let Some(ws) = &self.library.ws else { return Vec::new() };
        ws.shown()
            .filter(|i| match self.library.filter {
                Filter::All => true,
                Filter::ToReview => i.to_review() || Some(i.id) == ws.current,
                Filter::Done => !i.to_review() || Some(i.id) == ws.current,
            })
            .map(|i| i.id)
            .collect()
    }

    /// The previous (-1) or next (1) item on the list.
    pub(super) fn step_item(&mut self, dir: i32, ctx: &egui::Context) {
        let ids = self.listed();
        let Some(ws) = &self.library.ws else { return };
        let pos = ws.current.and_then(|c| ids.iter().position(|&i| i == c));
        let next = match pos {
            Some(p) => ids.get((p as i32 + dir).clamp(0, ids.len() as i32 - 1) as usize).copied(),
            None => ids.first().copied(),
        };
        if let Some(id) = next {
            self.select_item(id, ctx);
        }
    }

    /// Marks the item on screen as reviewed and goes to the next one still to review.
    pub(super) fn done_next(&mut self, ctx: &egui::Context) {
        let tr = self.tr();
        let Some(ws) = &mut self.library.ws else { return };
        let Some(cur) = ws.current else { return };
        if let Some(i) = ws.get_mut(cur) {
            i.status = Status::Done;
            i.update = None;
        }
        let order: Vec<u64> = ws.shown().map(|i| i.id).collect();
        let at = order.iter().position(|&i| i == cur).unwrap_or(0);
        let next = order.iter().cycle().skip(at + 1).take(order.len()).copied().find(|&id| ws.get(id).is_some_and(Item::to_review));
        match next {
            Some(id) => self.select_item(id, ctx),
            None => self.library.notice = Some((tr.all_reviewed.to_owned(), Instant::now())),
        }
    }

    pub(super) fn set_status(&mut self, id: u64, status: Status) {
        if let Some(i) = self.library.ws.as_mut().and_then(|w| w.get_mut(id)) {
            i.status = status;
            if status == Status::Done {
                i.update = None;
            }
        }
    }

    // -----------------------------------------------------------------------
    // Autosave
    // -----------------------------------------------------------------------

    /// Saves what changed once it stops changing: the review folder's file, the project, the
    /// session. Runs every frame.
    pub(super) fn autosave(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let state = Seen {
            snap: self.snapshot(),
            folder: self.library.ws.as_ref().map(|w| w.folder.clone()),
            item: self.library.ws.as_ref().and_then(|w| w.current),
            project: self.project.path.clone(),
        };
        let (settled, done) = match &self.library.seen {
            Some((s, since, done)) if *s == state => (now - *since, *done),
            _ => {
                self.library.seen = Some((state, now, 0));
                (Duration::ZERO, 0)
            }
        };
        let mut handled = done;
        if let Some(t) = self.library.thumbs.as_mut() {
            t.poll(ctx);
        }

        // Once things stop changing: the item on screen goes into the review folder, and the
        // session is noted.
        if settled >= SETTLE && done & STORED == 0 {
            self.store_item();
            let session = self.session();
            if session != self.library.session {
                self.write_session(&session);
                self.library.session = session;
            }
            handled |= STORED;
        } else if done & STORED == 0 {
            ctx.request_repaint_after(SETTLE - settled);
        }

        // A project with a file: saved as it changes, when that is quick (no video to copy).
        if done & SAVED == 0 && self.project.path.is_some() {
            if settled < PROJECT_SETTLE {
                ctx.request_repaint_after(PROJECT_SETTLE - settled);
            } else if !self.project.modal_open() && self.message.is_none() {
                if !self.settings.no_autosave && self.dirty() && self.quick_save() {
                    self.save(None);
                }
                handled |= SAVED;
            }
        }
        if let Some((_, _, d)) = &mut self.library.seen {
            *d = handled;
        }

        // The review folder's file, and new files in the folder.
        if let Some(ws) = &mut self.library.ws {
            if let Some(bytes) = ws.pending() {
                let _ = self.library.writer.0.send((ws.file(), bytes));
            }
            let mut held = Vec::new();
            if self.library.last_scan.is_none_or(|t| now - t >= SCAN_EVERY) {
                self.library.last_scan = Some(now);
                // A new version of the clip on screen is added here, where its state is.
                let hold = ws.current.filter(|c| ws.get(*c).is_some_and(|i| i.data.is_some()));
                let (added, h) = ws.scan(hold);
                held = h;
                if added {
                    self.library.previews.clear();
                }
                // Not while playing: it asks the disk about every clip.
                if !self.playing {
                    ws.rendered_again(hold);
                }
            }
            ctx.request_repaint_after(SCAN_EVERY);
            for (_, path) in held {
                self.version_arrived(MediaSource::File(path), "", ctx);
            }
        }

        self.watch_files(ctx);
    }

    /// A new version of the video on screen: shown next to the one before it, and said so.
    pub(super) fn version_arrived(&mut self, source: MediaSource, author: &str, ctx: &egui::Context) -> String {
        let before = self.versions.len();
        let label = self.add_version(source, author, None, ctx);
        // The same file again: the version it is already.
        let known = before > 0 && self.versions.len() == before;
        self.store_item();
        if known {
            if let Some(i) = self.library.ws.as_mut().and_then(|w| w.get_mut(w.current?)) {
                i.made_by(author);
            }
            return label;
        }
        if let Some(i) = self.library.ws.as_mut().and_then(|w| w.get_mut(w.current?)) {
            i.updated(author, |u| u.version = label.clone());
        }
        let tr = self.tr();
        self.library.notice = Some((fill(tr.new_version, &[&label]), Instant::now()));
        self.library.previews.clear();
        label
    }

    /// Whether saving the project only writes its description: its videos are linked, or
    /// all inside the project file already.
    fn quick_save(&self) -> bool {
        let Some(target) = &self.project.path else { return false };
        let same = |a: &Path| std::fs::canonicalize(a).ok() == std::fs::canonicalize(target).ok();
        self.all_sources().iter().all(|s| match s {
            None => true,
            Some(MediaSource::File(_)) => !self.project.embedded,
            Some(MediaSource::Region { file, .. }) => self.project.embedded && same(file),
        })
    }

    fn session(&self) -> Option<Session> {
        if let Some(ws) = &self.library.ws {
            return Some(Session::Folder(ws.folder.clone()));
        }
        if let Some(p) = &self.project.path {
            return Some(Session::Project(p.clone()));
        }
        let any = self.slots.iter().any(|s| s.source.is_some()) || !self.layers.list.is_empty();
        any.then(|| Session::Untitled(self.linked_data(None)))
    }

    fn write_session(&self, s: &Option<Session>) {
        #[cfg(debug_assertions)]
        if session_off(self.script.is_some()) {
            return;
        }
        let Some(f) = session_file() else { return };
        let bytes = match s {
            Some(s) => serde_json::to_vec_pretty(s).unwrap_or_default(),
            None => b"null".to_vec(),
        };
        let _ = self.library.writer.0.send((f, bytes));
    }

    /// Saves everything now (on exit).
    pub(super) fn save_all_now(&mut self) {
        // A comment still being typed is kept too.
        self.commit_text();
        self.flush_folder();
        let session = self.session();
        #[cfg(debug_assertions)]
        let scripted = self.script.is_some();
        #[cfg(not(debug_assertions))]
        let scripted = false;
        if !session_off(scripted) {
            if let Some(f) = session_file() {
                let bytes = serde_json::to_vec_pretty(&session).unwrap_or_default();
                let _ = workspace::write_atomic(&f, &bytes);
            }
        }
    }

    /// Opens what was open when the app last closed.
    pub(super) fn restore_session(&mut self, scripted: bool, ctx: &egui::Context) {
        if session_off(scripted) {
            return;
        }
        let Some(f) = session_file() else { return };
        let Some(s) = std::fs::read(f).ok().and_then(|b| serde_json::from_slice::<Option<Session>>(&b).ok()).flatten() else { return };
        match s.clone() {
            Session::Folder(p) if p.is_dir() => self.open_folder(p, ctx),
            Session::Project(p) if p.is_file() => self.open_project(p, ctx),
            Session::Untitled(data) => {
                let sources = data.slots.each_ref().map(|s| s.as_ref().map(|s| project::resolve_in(Path::new("."), s)));
                let pool = data.versions.iter().map(|v| v.video.as_ref().map(|s| project::resolve_in(Path::new("."), s))).collect();
                self.apply_project(data, sources, pool, ctx);
                // Not saved anywhere but the session: still asks before it is replaced.
                self.project.saved = None;
            }
            _ => {}
        }
        self.library.session = Some(s);
    }

    /// Reloads a video on screen that was written again (an agent rendered a new version),
    /// once it stops changing.
    fn watch_files(&mut self, ctx: &egui::Context) {
        if self.library.last_watch.is_some_and(|t| t.elapsed() < SCAN_EVERY) {
            return;
        }
        self.library.last_watch = Some(Instant::now());
        let mut watched = HashMap::new();
        for i in 0..2 {
            let Some(MediaSource::File(p)) = self.slots[i].source.clone() else { continue };
            let m = workspace::modified(&p);
            let state = match self.library.watched.get(&p) {
                Some((old, _)) if *old != m => (m, true),
                Some((_, true)) if m.is_some() => {
                    dlog!("reload {}: written again", p.display());
                    self.reopen(i, MediaSource::File(p.clone()), ctx);
                    if let Some(item) = self.library.ws.as_mut().and_then(|w| w.get_mut(w.current?)) {
                        item.updated("", |u| u.again = u.version.is_empty());
                    }
                    (m, false)
                }
                _ => (m, false),
            };
            watched.insert(p, state);
        }
        self.library.watched = watched;
        if !self.library.watched.is_empty() {
            ctx.request_repaint_after(SCAN_EVERY);
        }
    }

    // -----------------------------------------------------------------------
    // Panel
    // -----------------------------------------------------------------------

    pub(super) fn library_panel(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        // A clip with beats: tabs for its projects or clips and for its beats.
        if !self.beats.list.is_empty() {
            self.panel_tabs(ui);
            if self.beats.tab {
                self.beats_panel(ui);
                return;
            }
        }
        if self.library.ws.is_some() {
            self.folder_view(ui, &ctx);
        } else {
            self.recent_view(ui, &ctx);
        }
    }

    fn panel_header(&mut self, ui: &mut Ui, title: &str, sub: &str, close_tip: &str) -> bool {
        let mut close = false;
        ui.horizontal(|ui| {
            widgets::paint_icon(ui.painter(), ui.cursor().min + vec2(8.0, 11.0), 7.0, Icon::Open, TEXT_DIM);
            ui.add_space(22.0);
            let mut job = egui::text::LayoutJob::simple_singleline(title.to_owned(), semibold(14.0), TEXT);
            job.wrap = egui::text::TextWrapping::truncate_at_width(ui.available_width() - 40.0);
            ui.label(job).on_hover_text(sub);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                close = widgets::icon_button(ui, Icon::Close, 26.0, close_tip).clicked();
            });
        });
        close
    }

    fn folder_view(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let tr = self.tr();
        let ws = self.library.ws.as_ref().unwrap();
        let name = ws.folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| ws.folder.display().to_string());
        let path = ws.folder.display().to_string();
        let total = ws.shown().count();
        let done = ws.shown().filter(|i| !i.to_review()).count();
        let updated = ws.shown().filter(|i| i.update.is_some()).count();
        if self.panel_header(ui, &name, &path, tr.close_folder) {
            self.close_folder();
            return;
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.label(RichText::new(fill(tr.reviewed_of, &[&done, &total])).font(regular(12.5)).color(TEXT_DIM));
            if updated > 0 {
                ui.label(RichText::new(" · ").font(regular(12.5)).color(TEXT_DIM));
                ui.label(RichText::new(fill(tr.updated_n, &[&updated])).font(semibold(12.5)).color(ACCENT_TEXT));
            }
        });
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 4.0), Sense::hover());
        ui.painter().rect_filled(r, 2.0, TRACK);
        if total > 0 {
            let w = r.width() * done as f32 / total as f32;
            ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(w, r.height())), 2.0, SUCCESS);
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (f, label, n) in [(Filter::All, tr.filter_all, total), (Filter::ToReview, tr.filter_to_review, total - done), (Filter::Done, tr.filter_done, done)] {
                if widgets::chip(ui, &format!("{label} {n}"), self.library.filter == f).clicked() {
                    self.library.filter = f;
                    self.library.scroll_to_current = true;
                }
            }
        });
        let removed = self.library.ws.as_ref().map_or(0, |w| w.items.iter().filter(|i| i.hidden).count());
        if removed > 0 {
            ui.add_space(2.0);
            let link = ui.add(egui::Label::new(RichText::new(fill(tr.show_removed, &[&removed])).font(regular(12.0)).color(TEXT_FAINT)).sense(Sense::click()));
            if link.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                for i in &mut self.library.ws.as_mut().unwrap().items {
                    i.hidden = false;
                }
            }
        }
        ui.add_space(6.0);

        let ids = self.listed();
        let agent = self.can_hand_off();
        let footer_h = if agent { 86.0 } else { 48.0 };
        let list_h = (ui.available_height() - footer_h).max(ROW_H);
        let current = self.library.ws.as_ref().and_then(|w| w.current);
        let scroll_to = std::mem::take(&mut self.library.scroll_to_current).then(|| current.and_then(|c| ids.iter().position(|&i| i == c))).flatten();
        let mut clicked = None;
        let mut menu: Option<(u64, MenuAction)> = None;
        let mut area = egui::ScrollArea::vertical().id_salt("library-items").max_height(list_h).min_scrolled_height(list_h).auto_shrink([false, false]);
        if let Some(i) = scroll_to {
            let y = (i as f32 * ROW_H - list_h / 2.0 + ROW_H / 2.0).max(0.0);
            area = area.vertical_scroll_offset(y);
        }
        area.show_rows(ui, ROW_H, ids.len(), |ui, range| {
            for &id in &ids[range] {
                let (resp, action) = self.item_row(ui, id, current == Some(id), ctx);
                if resp.clicked() {
                    clicked = Some(id);
                }
                if let Some(a) = action {
                    menu = Some((id, a));
                }
            }
        });
        if ids.is_empty() {
            ui.add_space(-list_h + 20.0);
            ui.label(RichText::new(if total == 0 { tr.folder_empty } else { tr.nothing_here }).color(TEXT_FAINT));
            ui.add_space(list_h - 40.0);
        }
        ui.add_space(8.0);
        let has_current = current.is_some();
        ui.add_enabled_ui(has_current, |ui| {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
            let p = ui.painter();
            let fill_c = if !has_current { FIELD } else if resp.hovered() { ACCENT.gamma_multiply(1.1) } else { ACCENT };
            p.rect_filled(r, 8.0, fill_c);
            let fg = if has_current { BG } else { TEXT_FAINT };
            p.text(r.center(), Align2::CENTER_CENTER, tr.done_next, semibold(13.5), fg);
            if resp.on_hover_text(tr.done_next_tip).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                self.done_next(ctx);
            }
        });
        if agent {
            ui.add_space(4.0);
            let sent = self.agent.sent_at.is_some_and(|t| t.elapsed() < Duration::from_secs(3));
            let (label, tip) = self.hand_off_label();
            let label = if sent { tr.sent.to_owned() } else { label };
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
            ui.painter().rect_filled(r, 8.0, if resp.hovered() { FIELD_HOVER } else { FIELD });
            let mut job = egui::text::LayoutJob::simple_singleline(label, regular(13.0), if sent { SUCCESS } else { TEXT });
            job.wrap = egui::text::TextWrapping::truncate_at_width(r.width() - 16.0);
            let g = ui.painter().layout_job(job);
            ui.painter().galley(r.center() - g.size() / 2.0, g, TEXT);
            if resp.on_hover_text(tip).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                self.send_to_agent(ctx);
            }
            if sent {
                ctx.request_repaint_after(Duration::from_millis(500));
            }
        }
        if let Some((msg, at)) = &self.library.notice {
            if at.elapsed() < Duration::from_secs(4) {
                ui.label(RichText::new(msg).font(regular(12.5)).color(SUCCESS));
                ctx.request_repaint_after(Duration::from_millis(500));
            }
        }
        if let Some(id) = clicked {
            self.select_item(id, ctx);
        }
        if let Some((id, a)) = menu {
            match a {
                MenuAction::Status(s) => self.set_status(id, s),
                MenuAction::Reveal(p) => reveal(&p),
                MenuAction::HandOff => self.hand_off(id, ctx),
                MenuAction::Return => {
                    if let Some(i) = self.library.ws.as_mut().and_then(|w| w.get_mut(id)) {
                        i.handoff = None;
                    }
                }
                MenuAction::FixedBy(a) => {
                    if let Some(i) = self.library.ws.as_mut().and_then(|w| w.get_mut(id)) {
                        i.agent = Some(a);
                    }
                }
                MenuAction::Hide => {
                    if let Some(i) = self.library.ws.as_mut().and_then(|w| w.get_mut(id)) {
                        i.hidden = true;
                    }
                }
            }
        }
    }

    /// Whether there is an agent to hand the comments to: one that fixes the clip on screen, or
    /// one that talked to the app lately.
    pub(super) fn can_hand_off(&self) -> bool {
        self.agent.api.is_some() && (self.agent_active() || self.agent_here().is_some())
    }

    /// Who fixes the clip on screen.
    fn agent_here(&self) -> Option<&Agent> {
        self.library.ws.as_ref()?.agent_of(self.current_item()?)
    }

    /// The text of the button that hands the comments over, and its tooltip.
    pub(super) fn hand_off_label(&self) -> (String, String) {
        let tr = self.tr();
        match (self.agent_here(), self.current_item()) {
            (Some(a), Some(i)) => {
                // How many comments it has not been told about.
                let live = self.layers.list.iter().chain(self.versions.iter().flat_map(|v| v.layers.iter()));
                let news = live.filter(|l| l.is_news()).count();
                let label = if news == 0 && i.handoff.is_some() { tr.hand_off_again } else { tr.hand_off };
                let count = if news > 0 { format!(" · {news}") } else { String::new() };
                (fill(label, &[&short(&a.name)]) + &count, fill(tr.hand_off_tip, &[&Self::agent_text(tr, a)]))
            }
            _ => (tr.send_agent.to_owned(), tr.send_agent_tip.to_owned()),
        }
    }

    /// An agent's name and the session the comments really go to.
    fn agent_text(tr: &Tr, a: &Agent) -> String {
        match crate::zerus::session_name(&a.session) {
            Some(s) => format!("{} ({})", a.name, fill(tr.hand_off_session, &[&s])),
            None => a.name.clone(),
        }
    }

    fn preview_of(&mut self, id: u64) -> Option<MediaSource> {
        if let Some(p) = self.library.previews.get(&id) {
            return p.clone();
        }
        let ws = self.library.ws.as_ref()?;
        let p = ws.get(id).and_then(|i| ws.preview(i));
        self.library.previews.insert(id, p.clone());
        p
    }

    fn item_row(&mut self, ui: &mut Ui, id: u64, current: bool, ctx: &egui::Context) -> (egui::Response, Option<MenuAction>) {
        let tr = self.tr();
        let item = self.library.ws.as_ref().and_then(|w| w.get(id)).cloned().unwrap();
        let preview = self.preview_of(id);
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
        let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
        // Live numbers for the item on screen.
        let (comments, open) = if current && item.data.is_some() {
            let live = self.layers.list.iter().chain(self.versions.iter().flat_map(|v| v.layers.iter()));
            live.fold((0, 0), |(n, o), l| (n + 1, o + (l.state == crate::layers::State::Open) as usize))
        } else {
            item.comments()
        };
        let pool = if current && item.data.is_some() { &self.versions[..] } else { item.data.as_ref().map_or(&[][..], |d| &d.versions[..]) };
        // The newest version's label, when there are several.
        let newest = (pool.len() > 1).then(|| pool.last().map(|v| v.label.chars().take(6).collect::<String>())).flatten();
        let missing = preview.as_ref().is_some_and(|s| matches!(s, MediaSource::File(p) if !p.is_file())) || preview.is_none();
        let thumbs = self.thumbs(ctx);
        let shot = preview.as_ref().filter(|_| !missing).and_then(|s| thumbs.get(s).map(|(t, i)| (t.id(), t.resolution_vec2(), i.duration)));
        let failed = preview.as_ref().is_some_and(|s| thumbs.failed(s));
        let p = ui.painter();
        if current {
            p.rect_filled(rect.shrink2(vec2(0.0, 2.0)), 8.0, FIELD_ACTIVE);
        } else if resp.hovered() {
            p.rect_filled(rect.shrink2(vec2(0.0, 2.0)), 8.0, FIELD_HOVER);
        }
        let tr_rect = Rect::from_min_size(pos2(rect.left() + 6.0, rect.center().y - THUMB.y / 2.0), THUMB);
        p.rect_filled(tr_rect, 5.0, BG);
        if let Some((tex, size, _)) = shot {
            let scale = (THUMB.x / size.x).min(THUMB.y / size.y);
            let r = Rect::from_center_size(tr_rect.center(), size * scale);
            p.add(egui::epaint::RectShape::filled(r, 5.0, egui::Color32::WHITE).with_texture(tex, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0))));
        } else {
            let icon = if missing || failed { Icon::Close } else { Icon::Play };
            widgets::paint_icon(p, tr_rect.center(), 7.0, icon, TEXT_FAINT);
        }
        if let Some(label) = newest {
            let g = p.layout_no_wrap(label, semibold(10.0), TEXT);
            let b = Rect::from_min_size(tr_rect.left_bottom() + vec2(4.0, -18.0), vec2((g.size().x + 10.0).max(30.0), 14.0));
            p.rect_filled(b, 4.0, egui::Color32::from_black_alpha(190));
            p.galley(b.center() - g.size() / 2.0, g, TEXT);
        } else if item.data.as_ref().is_some_and(|d| d.slots[1].is_some()) {
            let b = Rect::from_min_size(tr_rect.left_bottom() + vec2(4.0, -18.0), vec2(30.0, 14.0));
            p.rect_filled(b, 4.0, egui::Color32::from_black_alpha(190));
            p.text(b.center(), Align2::CENTER_CENTER, "A|B", semibold(10.0), TEXT);
        }
        let x = tr_rect.right() + 10.0;
        let right = rect.right() - 26.0;
        // News from the agent, or that the clip is with it: a line of its own.
        let ws = self.library.ws.as_ref().unwrap();
        let fixer = ws.agent_of(&item).cloned();
        let looked = self.library.looked.as_ref().filter(|(i, _)| current && *i == id).map(|(_, u)| u);
        let news = item.update.as_ref().or(looked);
        let y = rect.center().y - if news.is_some() || item.handoff.is_some() { 9.0 } else { 0.0 };
        let mut job = egui::text::LayoutJob::simple_singleline(item.name.clone(), semibold(13.0), if missing { TEXT_DIM } else { TEXT });
        job.wrap = egui::text::TextWrapping::truncate_at_width(right - x);
        let g = p.layout_job(job);
        p.galley(pos2(x, y - 17.0), g, TEXT);
        let mut parts = Vec::new();
        if let Some((_, _, d)) = shot {
            parts.push(widgets::fmt_time(d, 0));
        }
        if missing {
            parts.push(tr.file_missing.to_owned());
        } else if open > 0 {
            parts.push(fill(tr.n_open, &[&open]));
        } else if comments == 1 {
            parts.push(tr.one_comment.to_owned());
        } else if comments > 1 {
            parts.push(fill(tr.n_comments, &[&comments]));
        }
        if !item.added_by.is_empty() {
            parts.push(fill(tr.added_by, &[&item.added_by]));
        }
        let mut job = egui::text::LayoutJob::simple_singleline(parts.join(" · "), regular(12.0), if missing { DANGER } else { TEXT_DIM });
        job.wrap = egui::text::TextWrapping::truncate_at_width(right - x);
        let g = p.layout_job(job);
        p.galley(pos2(x, y + 1.0), g, TEXT_DIM);
        let mut tips = Vec::new();
        if let Some(u) = news {
            let by_agent = !u.by.is_empty() || fixer.is_some();
            let title = if by_agent { tr.updated_by_agent } else { tr.updated };
            let what = update_text(tr, u);
            let who = if u.by.is_empty() { String::new() } else { format!(" ({})", u.by) };
            tips.push(format!("{title}{who}: {what}, {}", ago(tr, u.at)));
            let line = rect.center().y + 18.0;
            let fresh = item.update.is_some();
            let g = p.layout_no_wrap(title.to_owned(), semibold(11.0), if fresh { BG } else { ACCENT_TEXT });
            let pill = Rect::from_min_size(pos2(x, line - 8.0), vec2(g.size().x + 12.0, 16.0));
            p.rect_filled(pill, 8.0, if fresh { ACCENT } else { ACCENT.gamma_multiply(0.18) });
            p.galley(pill.center() - g.size() / 2.0, g, TEXT);
            let left = rect.right() - 6.0 - pill.right() - 6.0;
            if left > 24.0 {
                let mut job = egui::text::LayoutJob::simple_singleline(what, regular(11.5), ACCENT_TEXT);
                job.wrap = egui::text::TextWrapping::truncate_at_width(left);
                let g = p.layout_job(job);
                p.galley(pos2(pill.right() + 6.0, line - g.size().y / 2.0), g, TEXT);
            }
        }
        if let Some(h) = &item.handoff {
            let who = match (&fixer, h.by.is_empty()) {
                (_, false) => h.by.clone(),
                (Some(a), _) => a.name.clone(),
                _ => tr.agents.to_owned(),
            };
            let (t, color) = match h.state {
                Hand::Taken => (tr.handed_taken, ACCENT_TEXT),
                Hand::Unconfirmed => (tr.handed_unsure, DANGER),
                _ if !h.error.is_empty() => (tr.handed_failed, DANGER),
                _ => (tr.handed, TEXT_DIM),
            };
            let text = fill(t, &[&who]);
            tips.push(format!("{text}, {}", ago(tr, h.at)));
            if !h.error.is_empty() {
                tips.push(fill(if h.state == Hand::Unconfirmed { tr.handed_unsure_tip } else { tr.handed_failed_tip }, &[&h.error]));
            }
            if news.is_none() {
                let mut job = egui::text::LayoutJob::simple_singleline(text, regular(12.0), color);
                job.wrap = egui::text::TextWrapping::truncate_at_width(rect.right() - 6.0 - x);
                let g = p.layout_job(job);
                p.galley(pos2(x, rect.center().y + 18.0 - g.size().y / 2.0), g, color);
            }
        } else if let Some(a) = &fixer {
            tips.push(fill(tr.fixes_clip, &[&Self::agent_text(tr, a)]));
        }
        let mark = pos2(rect.right() - 13.0, rect.center().y);
        match item.status {
            Status::New => {
                p.circle_filled(mark, 4.0, ACCENT);
            }
            Status::Done => {
                p.add(Shape::line(vec![mark + vec2(-5.0, 0.0), mark + vec2(-1.5, 3.5), mark + vec2(5.0, -4.0)], Stroke::new(2.0, SUCCESS)));
            }
            Status::Seen => {}
        }
        let tip = match item.status {
            Status::New => tr.status_new,
            Status::Seen => tr.status_seen,
            Status::Done => tr.status_done,
        };
        let hover = preview.as_ref().map_or_else(String::new, |s| match s {
            MediaSource::File(p) => p.display().to_string(),
            MediaSource::Region { file, .. } => file.display().to_string(),
        });
        tips.push(tip.to_owned());
        let resp = resp.on_hover_text(format!("{}\n{}\n{hover}", item.name, tips.join("\n")));
        let mut action = None;
        let file = self.library.ws.as_ref().and_then(|w| w.project_path(&item)).or_else(|| match &preview {
            Some(MediaSource::File(p)) => Some(p.clone()),
            _ => None,
        });
        let fixers = self.library.ws.as_ref().map(|w| w.agents()).unwrap_or_default();
        let hand = self.agent.api.is_some();
        resp.context_menu(|ui| {
            ui.set_min_width(200.0);
            if let Some(a) = fixer.as_ref().filter(|_| hand) {
                let t = if item.handoff.is_some() { tr.hand_off_again } else { tr.hand_off };
                if widgets::menu_item(ui, None, &fill(t, &[&short(&a.name)]), "", false).clicked() {
                    action = Some(MenuAction::HandOff);
                }
            }
            if item.handoff.is_some() && widgets::menu_item(ui, None, tr.hand_off_cancel, "", false).clicked() {
                action = Some(MenuAction::Return);
            }
            // Several agents in the folder: who fixes this clip.
            if fixers.len() > 1 {
                for a in &fixers {
                    if widgets::menu_item(ui, None, &fill(tr.fixes_clip, &[&short(&a.name)]), "", fixer.as_ref() == Some(a)).clicked() {
                        action = Some(MenuAction::FixedBy(a.clone()));
                    }
                }
            }
            if item.status == Status::Done {
                if widgets::menu_item(ui, None, tr.mark_not_done, "", false).clicked() {
                    action = Some(MenuAction::Status(Status::Seen));
                }
            } else if widgets::menu_item(ui, None, tr.mark_done, "", false).clicked() {
                action = Some(MenuAction::Status(Status::Done));
            }
            if let Some(f) = &file {
                if widgets::menu_item(ui, Some(Icon::Open), tr.show_in_folder, "", false).clicked() {
                    action = Some(MenuAction::Reveal(f.clone()));
                }
            }
            if !current && widgets::menu_item(ui, Some(Icon::Trash), tr.remove_from_list, "", false).clicked() {
                action = Some(MenuAction::Hide);
            }
        });
        (resp, action)
    }

    fn recent_view(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let tr = self.tr();
        let mut close = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new(tr.projects).font(semibold(14.0)).color(TEXT));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                close = widgets::icon_button(ui, Icon::Close, 26.0, tr.hide_panel).clicked();
            });
        });
        if close {
            self.library.panel = false;
            return;
        }
        ui.add_space(6.0);
        ui.label(RichText::new(tr.folder_hint).font(regular(12.5)).color(TEXT_DIM));
        ui.add_space(8.0);
        let mut chosen = None;
        if widgets::primary_button(ui, tr.open_folder).clicked() {
            chosen = Some(After::OpenFolderDialog);
        }
        ui.add_space(4.0);
        if widgets::button(ui, Some(Icon::Open), tr.open_project).clicked() {
            chosen = Some(After::OpenDialog);
        }
        let folders = self.settings.recent_folders.clone();
        let projects = self.settings.recent.clone();
        egui::ScrollArea::vertical().id_salt("recent").auto_shrink([false, false]).show(ui, |ui| {
            if !folders.is_empty() {
                ui.add_space(12.0);
                ui.label(RichText::new(tr.recent_folders).font(regular(12.0)).color(TEXT_FAINT));
                for f in &folders {
                    let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| f.display().to_string());
                    if widgets::menu_item(ui, Some(Icon::Open), &name, "", false).on_hover_text(f.display().to_string()).clicked() {
                        chosen = Some(After::OpenFolder(f.clone()));
                    }
                }
            }
            if !projects.is_empty() {
                ui.add_space(12.0);
                ui.label(RichText::new(tr.recent).font(regular(12.0)).color(TEXT_FAINT));
                for f in &projects {
                    if self.project_row(ui, f, ctx).clicked() {
                        chosen = Some(After::Open(f.clone()));
                    }
                }
            }
        });
        if let Some(a) = chosen {
            self.request(a, ctx);
        }
    }

    /// A recent project, with a frame of its first video.
    fn project_row(&mut self, ui: &mut Ui, path: &Path, ctx: &egui::Context) -> egui::Response {
        let current = self.project.path.as_deref() == Some(path);
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
        let preview = self
            .library
            .recent_previews
            .entry(path.to_path_buf())
            .or_insert_with(|| project::load(path).ok().and_then(|l| l.sources.into_iter().flatten().next()))
            .clone();
        let shot = preview.as_ref().and_then(|s| self.thumbs(ctx).get(s).map(|(t, _)| (t.id(), t.resolution_vec2())));
        let p = ui.painter();
        if current {
            p.rect_filled(rect.shrink2(vec2(0.0, 2.0)), 8.0, FIELD_ACTIVE);
        } else if resp.hovered() {
            p.rect_filled(rect.shrink2(vec2(0.0, 2.0)), 8.0, FIELD_HOVER);
        }
        let tr_rect = Rect::from_min_size(pos2(rect.left() + 6.0, rect.center().y - THUMB.y / 2.0), THUMB);
        p.rect_filled(tr_rect, 5.0, BG);
        if let Some((tex, size)) = shot {
            let scale = (THUMB.x / size.x).min(THUMB.y / size.y);
            let r = Rect::from_center_size(tr_rect.center(), size * scale);
            p.add(egui::epaint::RectShape::filled(r, 5.0, egui::Color32::WHITE).with_texture(tex, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0))));
        }
        let x = tr_rect.right() + 10.0;
        let name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut job = egui::text::LayoutJob::simple_singleline(name, semibold(13.0), TEXT);
        job.wrap = egui::text::TextWrapping::truncate_at_width(rect.right() - x - 6.0);
        p.galley(pos2(x, rect.center().y - 17.0), p.layout_job(job), TEXT);
        let dir = path.parent().map(|d| d.display().to_string()).unwrap_or_default();
        let mut job = egui::text::LayoutJob::simple_singleline(dir, regular(12.0), TEXT_FAINT);
        job.wrap = egui::text::TextWrapping::truncate_at_width(rect.right() - x - 6.0);
        p.galley(pos2(x, rect.center().y + 3.0), p.layout_job(job), TEXT_FAINT);
        resp.on_hover_text(path.display().to_string()).on_hover_cursor(CursorIcon::PointingHand)
    }

    /// The panel frame.
    pub(super) fn library_frame() -> Frame {
        Frame::new().fill(PANEL).inner_margin(Margin { left: 12, right: 10, top: 8, bottom: 12 })
    }
}

enum MenuAction {
    Status(Status),
    Reveal(PathBuf),
    Hide,
    /// To the agent that fixes it.
    HandOff,
    /// No longer handed over.
    Return,
    FixedBy(Agent),
}

/// Shows a file in Explorer.
fn reveal(p: &Path) {
    let _ = std::process::Command::new("explorer").arg(format!("/select,{}", p.display())).spawn();
}
