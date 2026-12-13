//! Project menu, saving (with the choice between linked and embedded videos), opening, and
//! the question about unsaved changes.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Id, Layout, RichText, Sense, Stroke, StrokeKind, Ui, ViewportCommand, pos2, vec2};

use super::{After, App, Snapshot, fmt_bytes, modal_frame};
use crate::decoder::MediaSource;
use crate::i18n::fill;
use crate::project::{self, SaveError, SaveJob, Saved};
use crate::theme::*;
use crate::widgets::{self, Icon};

#[derive(Default)]
pub struct ProjectState {
    /// The project file, once saved or opened.
    pub path: Option<PathBuf>,
    /// Whether the project file holds the videos.
    pub embedded: bool,
    /// The project as last saved or opened.
    pub saved: Option<Snapshot>,
    dialog: Option<SaveDialog>,
    job: Option<Job>,
    finishing: Option<Finishing>,
    prompt: Option<After>,
    allow_close: bool,
    title: String,
}

struct SaveDialog {
    embed: bool,
    then: Option<After>,
}

struct Job {
    job: SaveJob,
    started: Instant,
    snapshot: Snapshot,
    then: Option<After>,
}

/// A finished save waiting to replace the old project file.
struct Finishing {
    saved: Saved,
    snapshot: Snapshot,
    then: Option<After>,
    deadline: Instant,
    /// Slots whose video was closed so the old file could be replaced.
    released: [bool; 2],
}

impl ProjectState {
    pub fn modal_open(&self) -> bool {
        self.dialog.is_some() || self.busy() || self.prompt.is_some()
    }

    fn busy(&self) -> bool {
        self.job.is_some() || self.finishing.is_some()
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

impl App {
    pub(super) fn dirty(&self) -> bool {
        self.project.saved.as_ref() != Some(&self.snapshot())
    }

    /// Whether closing or replacing the project should offer to save it: a saved project
    /// that changed, or a new one with drawings (videos alone are just playback).
    fn needs_prompt(&self) -> bool {
        // An item of a review folder is saved in the folder as it changes.
        self.dirty() && !self.in_review_item() && (self.project.path.is_some() || !self.layers.list.is_empty())
    }

    fn project_name(&self) -> String {
        if let Some(i) = self.current_item().filter(|i| i.data.is_some()) {
            return i.name.clone();
        }
        match &self.project.path {
            Some(p) => p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
            None => self.tr().untitled.to_owned(),
        }
    }

    /// Runs `a`, first asking about unsaved changes if there are any.
    pub(super) fn request(&mut self, a: After, ctx: &egui::Context) {
        if self.project.busy() {
            return;
        }
        if self.needs_prompt() {
            self.project.prompt = Some(a);
        } else {
            self.run_after(a, ctx);
        }
    }

    fn run_after(&mut self, a: After, ctx: &egui::Context) {
        match a {
            After::Close => {
                self.project.allow_close = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            After::New => {
                self.close_folder();
                self.new_project();
            }
            After::OpenFolderDialog => {
                let tr = self.tr();
                let picked = rfd::FileDialog::new().set_title(tr.open_folder).pick_folder();
                self.last_tick = None;
                if let Some(p) = picked {
                    self.open_folder(p, ctx);
                }
            }
            After::OpenFolder(p) => self.open_folder(p, ctx),
            After::Item(id) => self.select_item(id, ctx),
            After::OpenDialog => {
                let tr = self.tr();
                let picked = rfd::FileDialog::new()
                    .set_title(tr.open_project)
                    .add_filter(tr.project_filter, &[project::EXTENSION])
                    .pick_file();
                self.last_tick = None;
                if let Some(p) = picked {
                    self.open_project(p, ctx);
                }
            }
            After::Open(p) => self.open_project(p, ctx),
        }
    }

    pub(super) fn handle_close(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.viewport().close_requested()) || self.project.allow_close {
            return;
        }
        if self.project.busy() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        } else if self.needs_prompt() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.project.prompt = Some(After::Close);
        } else {
            self.cancel_export();
        }
    }

    pub(super) fn save(&mut self, then: Option<After>) {
        // A review folder item is saved in the folder.
        if self.in_review_item() && self.project.path.is_none() {
            self.store_item();
            self.library.notice = Some((self.tr().saved_in_folder.to_owned(), Instant::now()));
            return;
        }
        match self.project.path.clone() {
            Some(p) => self.start_save(p, self.project.embedded, then),
            None => self.save_as_then(then),
        }
    }

    pub(super) fn save_as(&mut self) {
        self.save_as_then(None);
    }

    fn save_as_then(&mut self, then: Option<After>) {
        if self.project.busy() {
            return;
        }
        let embed = if self.project.path.is_some() { self.project.embedded } else { self.settings.embed };
        self.project.dialog = Some(SaveDialog { embed, then });
    }

    fn start_save(&mut self, target: PathBuf, embed: bool, then: Option<After>) {
        if self.project.busy() {
            return;
        }
        let snapshot = self.snapshot();
        let job = SaveJob::start(target, embed, self.project_data(), self.all_sources(), self.project.path.clone());
        self.project.job = Some(Job { job, started: Instant::now(), snapshot, then });
    }

    pub(super) fn poll_jobs(&mut self, ctx: &egui::Context) {
        let tr = self.tr();
        if let Some(job) = &mut self.project.job {
            match job.job.poll() {
                None => ctx.request_repaint_after(Duration::from_millis(100)),
                Some(result) => {
                    let job = self.project.job.take().unwrap();
                    match result {
                        Ok(saved) if saved.tmp.is_none() => self.finish_save(saved, job.snapshot, job.then, [false; 2], ctx),
                        Ok(saved) => {
                            self.project.finishing = Some(Finishing {
                                saved,
                                snapshot: job.snapshot,
                                then: job.then,
                                deadline: Instant::now() + Duration::from_secs(8),
                                released: [false; 2],
                            });
                        }
                        Err(SaveError::Cancelled) => {}
                        Err(SaveError::Io(e)) => self.message = Some((tr.save_failed.to_owned(), e)),
                    }
                }
            }
        }
        if let Some(f) = &mut self.project.finishing {
            let tmp = f.saved.tmp.clone().unwrap();
            let target = f.saved.target.clone();
            match project::commit(&tmp, &target) {
                Ok(()) => {
                    let f = self.project.finishing.take().unwrap();
                    self.finish_save(f.saved, f.snapshot, f.then, f.released, ctx);
                }
                Err(e) => {
                    // Videos playing from the old file may keep it from being replaced.
                    for i in 0..2 {
                        let from_target = matches!(&self.slots[i].source, Some(MediaSource::Region { file, .. }) if same_file(file, &target));
                        if from_target && !f.released[i] {
                            f.released[i] = true;
                            self.slots[i].video = None;
                        }
                    }
                    if Instant::now() > f.deadline {
                        let f = self.project.finishing.take().unwrap();
                        project::discard(&tmp);
                        for i in 0..2 {
                            if f.released[i] {
                                if let Some(src) = self.slots[i].source.clone() {
                                    self.reopen(i, src, ctx);
                                }
                            }
                        }
                        self.message = Some((tr.save_failed.to_owned(), format!("{}\n\n{e}", target.display())));
                    } else {
                        ctx.request_repaint_after(Duration::from_millis(50));
                    }
                }
            }
        }
        self.poll_export(ctx);
    }

    fn finish_save(&mut self, saved: Saved, snapshot: Snapshot, then: Option<After>, released: [bool; 2], ctx: &egui::Context) {
        // Videos now come from where the save put them (inside the new file, or extracted).
        for i in 0..2 {
            let new = saved.sources.get(i).cloned().flatten();
            if (new != self.slots[i].source || released[i]) && self.slots[i].source.is_some() {
                if let Some(src) = new {
                    self.reopen(i, src, ctx);
                }
            }
        }
        if saved.sources.len() == 2 + self.pool.len() {
            self.pool = saved.sources[2..].to_vec();
        }
        let slots = [saved.sources.first().cloned().flatten(), saved.sources.get(1).cloned().flatten()];
        self.project.saved = Some(Snapshot { data: snapshot.data, sources: slots, pool: self.pool.clone() });
        self.project.embedded = saved.embed;
        self.settings.embed = saved.embed;
        self.settings.add_recent(&saved.target);
        // A review folder item saved as a project: from now on the item is that project.
        if self.in_review_item() {
            if let Some(ws) = &mut self.library.ws {
                let rel = project::relative_to(&saved.target, &ws.folder).unwrap_or_else(|| saved.target.clone());
                if let Some(item) = ws.current.and_then(|c| ws.get_mut(c)) {
                    item.project = Some(rel.display().to_string());
                    item.data = None;
                }
            }
        }
        self.project.path = Some(saved.target);
        if let Some(a) = then {
            self.run_after(a, ctx);
        }
    }

    pub(super) fn update_title(&mut self, ctx: &egui::Context) {
        let title = match &self.project.path {
            Some(_) => format!("{}{} — DuoPlayer", self.project_name(), if self.dirty() { " •" } else { "" }),
            None => "DuoPlayer".to_owned(),
        };
        if title != self.project.title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.project.title = title;
        }
    }

    /// The project name in the title bar, with the project menu.
    pub(super) fn project_button(&mut self, ui: &mut Ui) {
        let tr = self.tr();
        let name = self.project_name();
        let dirty = self.needs_prompt() || (self.project.path.is_some() && self.dirty());
        let p = ui.painter();
        let mut job = egui::text::LayoutJob::simple_singleline(name, regular(13.5), TEXT);
        job.wrap = egui::text::TextWrapping::truncate_at_width(190.0);
        let g = p.layout_job(job);
        let dot_w = if dirty { 12.0 } else { 0.0 };
        let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + dot_w + 36.0, 30.0), Sense::click());
        let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
        let p = ui.painter();
        let fill = if open || resp.is_pointer_button_down_on() {
            FIELD_ACTIVE
        } else if resp.hovered() {
            FIELD_HOVER
        } else {
            FIELD
        };
        p.rect_filled(r, 7.0, fill);
        let gw = g.size().x;
        p.galley(pos2(r.left() + 11.0, r.center().y - g.size().y / 2.0), g, TEXT);
        if dirty {
            p.circle_filled(pos2(r.left() + 11.0 + gw + 7.0, r.center().y), 3.0, ACCENT_TEXT);
        }
        widgets::paint_icon(p, pos2(r.right() - 13.0, r.center().y + 1.0), 5.0, Icon::Chevron, TEXT_DIM);
        let hover = match &self.project.path {
            Some(path) => path.display().to_string(),
            None => tr.not_saved_yet.to_owned(),
        };
        let resp = resp.on_hover_text(hover).on_hover_cursor(egui::CursorIcon::PointingHand);

        let mut chosen: Option<After> = None;
        let (mut save, mut save_as) = (false, false);
        let recent = self.settings.recent.clone();
        let folder_open = self.library.ws.is_some();
        let mut close_folder = false;
        egui::Popup::menu(&resp).width(300.0).gap(4.0).show(|ui| {
            if widgets::menu_item(ui, Some(Icon::Plus), tr.new_project, "Ctrl+N", false).clicked() {
                chosen = Some(After::New);
            }
            if widgets::menu_item(ui, Some(Icon::Open), tr.open_project, "Ctrl+O", false).clicked() {
                chosen = Some(After::OpenDialog);
            }
            if widgets::menu_item(ui, Some(Icon::Library), tr.open_folder, "Ctrl+Shift+O", false).clicked() {
                chosen = Some(After::OpenFolderDialog);
            }
            if folder_open && widgets::menu_item(ui, Some(Icon::Close), tr.close_folder, "", false).clicked() {
                close_folder = true;
            }
            ui.separator();
            if widgets::menu_item(ui, None, tr.save, "Ctrl+S", false).clicked() {
                save = true;
            }
            if widgets::menu_item(ui, None, tr.save_as, "Ctrl+Shift+S", false).clicked() {
                save_as = true;
            }
            if !recent.is_empty() {
                ui.separator();
                ui.label(RichText::new(tr.recent).font(regular(12.0)).color(TEXT_FAINT));
                for path in &recent {
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let current = self.project.path.as_ref() == Some(path);
                    if widgets::menu_item(ui, None, &name, "", current).on_hover_text(path.display().to_string()).clicked() {
                        chosen = Some(After::Open(path.clone()));
                    }
                }
            }
        });
        let ctx = ui.ctx().clone();
        if close_folder {
            self.close_folder();
        }
        if save {
            self.save(None);
        }
        if save_as {
            self.save_as();
        }
        if let Some(a) = chosen {
            self.request(a, &ctx);
        }
    }

    pub(super) fn project_modals(&mut self, ctx: &egui::Context) {
        self.save_dialog(ctx);
        self.save_progress(ctx);
        self.unsaved_prompt(ctx);
    }

    fn save_dialog(&mut self, ctx: &egui::Context) {
        let tr = self.tr();
        if self.project.dialog.is_none() {
            return;
        }
        let size: u64 = self.all_sources().iter().flatten().map(project::source_size).sum();
        let Some(dialog) = &mut self.project.dialog else { return };
        let mut embed = dialog.embed;
        let embedded: Vec<&str> = (0..2)
            .filter(|&i| matches!(self.slots[i].source, Some(MediaSource::Region { .. })))
            .map(|i| SLOT_NAMES[i])
            .collect();
        let missing: Vec<&str> = (0..2)
            .filter(|&i| matches!(&self.slots[i].source, Some(MediaSource::File(p)) if !p.is_file()))
            .map(|i| SLOT_NAMES[i])
            .collect();
        let mut result: Option<bool> = None; // Some(true) = save, Some(false) = cancel
        let modal = egui::Modal::new(Id::unique("save-dialog")).frame(modal_frame()).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.label(RichText::new(tr.save_title).font(semibold(18.0)).color(TEXT));
            ui.add_space(12.0);
            for (value, icon, title, desc) in [
                (false, Icon::Link, tr.link_title, tr.link_desc.to_owned()),
                (true, Icon::Embed, tr.embed_title, fill(tr.embed_desc, &[&fmt_bytes(tr, size)])),
            ] {
                if option_card(ui, icon, title, &desc, embed == value) {
                    embed = value;
                }
                ui.add_space(8.0);
            }
            let note = if !embed && !embedded.is_empty() {
                Some(fill(tr.extract_note, &[&embedded.join(", ")]))
            } else if embed && !missing.is_empty() {
                Some(fill(tr.missing_note, &[&missing.join(", ")]))
            } else {
                None
            };
            if let Some(n) = note {
                ui.label(RichText::new(n).font(regular(12.5)).color(if embed { DANGER } else { TEXT_DIM }));
                ui.add_space(6.0);
            }
            ui.add_space(6.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled_ui(!(embed && !missing.is_empty()), |ui| {
                    if widgets::primary_button(ui, tr.choose_location).clicked() {
                        result = Some(true);
                    }
                });
                if widgets::button(ui, None, tr.cancel).clicked() {
                    result = Some(false);
                }
            });
        });
        dialog.embed = embed;
        if modal.should_close() && result.is_none() {
            result = Some(false);
        }
        match result {
            Some(true) => {
                let dialog = self.project.dialog.take().unwrap();
                let default = match &self.project.path {
                    Some(p) => p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                    None => {
                        let base = self.slots.iter().find(|s| s.source.is_some()).map(|s| {
                            Path::new(&s.name).file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
                        });
                        format!("{}.{}", base.unwrap_or_else(|| "DuoPlayer".into()), project::EXTENSION)
                    }
                };
                let mut d = rfd::FileDialog::new().set_title(tr.save_title).add_filter(tr.project_filter, &[project::EXTENSION]).set_file_name(default);
                if let Some(dir) = self.project.path.as_ref().and_then(|p| p.parent()) {
                    d = d.set_directory(dir);
                }
                self.last_tick = None;
                if let Some(mut path) = d.save_file() {
                    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case(project::EXTENSION)) {
                        let mut name = path.file_name().unwrap_or_default().to_os_string();
                        name.push(".");
                        name.push(project::EXTENSION);
                        path.set_file_name(name);
                    }
                    self.start_save(path, dialog.embed, dialog.then);
                }
            }
            Some(false) => self.project.dialog = None,
            None => {}
        }
    }

    fn save_progress(&mut self, ctx: &egui::Context) {
        let tr = self.tr();
        let (done, total, cancel) = match (&self.project.job, &self.project.finishing) {
            (Some(j), _) if j.started.elapsed() > Duration::from_millis(300) => {
                let p = &j.job.progress;
                (p.done.load(std::sync::atomic::Ordering::Relaxed), p.total.load(std::sync::atomic::Ordering::Relaxed), Some(p.clone()))
            }
            (Some(_), _) => {
                ctx.request_repaint_after(Duration::from_millis(50));
                return;
            }
            (None, Some(_)) => (1, 1, None),
            _ => return,
        };
        egui::Modal::new(Id::unique("save-progress")).frame(modal_frame()).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.label(RichText::new(tr.saving).font(semibold(16.0)).color(TEXT));
            ui.add_space(10.0);
            let frac = if total > 0 { done as f32 / total as f32 } else { 0.0 };
            let text = if total > 0 { fill(tr.progress_of, &[&fmt_bytes(tr, done), &fmt_bytes(tr, total)]) } else { String::new() };
            ui.add(egui::ProgressBar::new(frac).desired_width(400.0).text(text));
            ui.add_space(10.0);
            if let Some(p) = &cancel {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::button(ui, None, tr.cancel).clicked() {
                        p.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                });
            }
        });
        ctx.request_repaint_after(Duration::from_millis(100));
    }

    fn unsaved_prompt(&mut self, ctx: &egui::Context) {
        let tr = self.tr();
        let Some(after) = self.project.prompt.clone() else { return };
        let title = match &self.project.path {
            Some(_) => fill(tr.unsaved_title, &[&self.project_name()]),
            None => tr.unsaved_untitled.to_owned(),
        };
        let mut choice: Option<u8> = None; // 0 save, 1 don't save, 2 cancel
        let modal = egui::Modal::new(Id::unique("unsaved")).frame(modal_frame()).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(RichText::new(title).font(semibold(17.0)).color(TEXT));
            ui.add_space(6.0);
            ui.label(RichText::new(tr.unsaved_desc).color(TEXT_DIM));
            ui.add_space(14.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::primary_button(ui, tr.save).clicked() {
                    choice = Some(0);
                }
                if widgets::button(ui, None, tr.dont_save).clicked() {
                    choice = Some(1);
                }
                if widgets::button(ui, None, tr.cancel).clicked() {
                    choice = Some(2);
                }
            });
        });
        if modal.should_close() && choice.is_none() {
            choice = Some(2);
        }
        if let Some(c) = choice {
            self.project.prompt = None;
            match c {
                0 => self.save(Some(after)),
                1 => self.run_after(after, ctx),
                _ => {}
            }
        }
    }
}

/// A selectable card with an icon, a title and a description. Returns true when clicked.
fn option_card(ui: &mut Ui, icon: Icon, title: &str, desc: &str, selected: bool) -> bool {
    let width = ui.available_width();
    let desc_g = ui.painter().layout(desc.to_owned(), regular(12.5), TEXT_DIM, width - 74.0);
    let height = desc_g.size().y + 46.0;
    let (r, resp) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let p = ui.painter();
    let border = if selected { ACCENT } else if resp.hovered() { FIELD_ACTIVE } else { BORDER };
    p.rect(r, 10.0, if selected { ACCENT.gamma_multiply(0.1) } else { FIELD.gamma_multiply(0.6) }, Stroke::new(if selected { 1.5 } else { 1.0 }, border), StrokeKind::Inside);
    widgets::paint_icon(p, pos2(r.left() + 28.0, r.top() + 26.0), 9.0, icon, if selected { ACCENT_TEXT } else { TEXT_DIM });
    p.text(pos2(r.left() + 56.0, r.top() + 14.0), egui::Align2::LEFT_TOP, title, semibold(14.5), TEXT);
    p.galley(pos2(r.left() + 56.0, r.top() + 36.0), desc_g, TEXT_DIM);
    // Radio mark.
    let c = pos2(r.right() - 22.0, r.top() + 22.0);
    p.circle_stroke(c, 7.0, Stroke::new(1.5, if selected { ACCENT } else { TEXT_FAINT }));
    if selected {
        p.circle_filled(c, 3.5, ACCENT);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}
