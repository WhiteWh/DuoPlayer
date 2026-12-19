//! The export dialog, its progress and the result.

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::Duration;

use eframe::egui::{self, Align, Id, Layout, RichText, Ui};

use super::{App, modal_frame};
use crate::decoder::MediaSource;
use crate::export::{self, ExportError, ExportJob, Input};
use crate::i18n::fill;
use crate::project::ViewMode;
use crate::theme::*;
use crate::widgets::{self, Icon, fmt_time};

const HEIGHTS: [Option<usize>; 4] = [None, Some(1080), Some(720), Some(480)];
const RATES: [Option<u32>; 6] = [None, Some(24), Some(25), Some(30), Some(50), Some(60)];

#[derive(Default)]
pub struct ExportState {
    dialog: Option<Dialog>,
    job: Option<ExportJob>,
    result: Option<Result<PathBuf, String>>,
    /// The job was asked for by an agent: its result goes to the API, not to a dialog.
    by_agent: bool,
    /// How the last export an agent asked for ended.
    last: Option<serde_json::Value>,
    /// Exports agents asked for so far: each one's id.
    count: u64,
}

struct Dialog {
    mode: ViewMode,
    height: Option<usize>,
    /// None: the videos' own frame rate.
    rate: Option<u32>,
    layers: bool,
}

impl ExportState {
    pub fn modal_open(&self) -> bool {
        self.dialog.is_some() || self.job.is_some() || self.result.is_some()
    }
}

impl App {
    pub(super) fn open_export(&mut self) {
        if self.export.modal_open() {
            return;
        }
        if !self.any_ready() {
            let tr = self.tr();
            self.message = Some((tr.export_title.to_owned(), tr.export_nothing.to_owned()));
            return;
        }
        self.playing = false;
        self.export.dialog = Some(Dialog { mode: self.mode, height: None, rate: None, layers: !self.layers.list.is_empty() });
    }

    /// The export for the API: the one running, or how the last one an agent asked for ended.
    pub(super) fn export_json(&self) -> serde_json::Value {
        match &self.export.job {
            Some(job) => {
                let p = &job.progress;
                serde_json::json!({
                    "running": true,
                    "id": self.export.count,
                    "by_agent": self.export.by_agent,
                    "path": job.path.display().to_string(),
                    "frames_done": p.done.load(Ordering::Relaxed),
                    "frames": p.total.load(Ordering::Relaxed),
                })
            }
            None => self.export.last.clone().unwrap_or(serde_json::json!({ "running": false })),
        }
    }

    /// Starts an export an agent asked for: `{path, height, fps, layers, mode}`.
    pub(super) fn api_export(&mut self, b: &serde_json::Value) -> Result<serde_json::Value, String> {
        if self.export.job.is_some() {
            return Err("an export is already running: see GET /v1/export".into());
        }
        if self.export.modal_open() {
            return Err("the person has the export dialog open".into());
        }
        let mut path = PathBuf::from(b["path"].as_str().filter(|p| !p.trim().is_empty()).ok_or("path: where to write the MP4")?);
        if !path.is_absolute() {
            return Err("path: give a full path".into());
        }
        if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4")) {
            path.set_extension("mp4");
        }
        if path.parent().is_some_and(|d| !d.is_dir()) {
            return Err(format!("no folder {}", path.parent().unwrap().display()));
        }
        if !self.any_ready() {
            return Err("no video is open".into());
        }
        let mode = match b["mode"].as_str() {
            None => self.mode,
            Some("side_by_side" | "side") => ViewMode::SideBySide,
            Some("overlay") => ViewMode::Overlay,
            Some("single") => ViewMode::Single,
            Some(m) => return Err(format!("mode {m:?}: side_by_side, overlay or single")),
        };
        let height = match b.get("height").filter(|v| !v.is_null()) {
            None => None,
            Some(v) => Some(v.as_u64().filter(|h| (120..=2304).contains(h)).ok_or("height: 120 to 2304 pixels")? as usize),
        };
        let rate = match b.get("fps").filter(|v| !v.is_null()) {
            None => None,
            Some(v) => Some(v.as_u64().filter(|f| (1..=120).contains(f)).ok_or("fps: 1 to 120")? as u32),
        };
        let layers = b["layers"].as_bool().unwrap_or(!self.layers.list.is_empty());
        let d = Dialog { mode, height, rate, layers };
        let inputs = self.export_inputs(mode);
        let settings = self.export_settings(&d, path.clone());
        let plan = export::plan(&inputs, &settings).ok_or("nothing to export")?;
        let fps = settings.fps.0 as f64 / settings.fps.1 as f64;
        let compare = inputs.iter().flatten().any(|i| i.follow.is_some());
        self.playing = false;
        self.export.job = Some(ExportJob::start(inputs, settings));
        self.export.by_agent = true;
        self.export.last = None;
        self.export.count += 1;
        Ok(serde_json::json!({
            "started": true,
            "id": self.export.count,
            "path": path.display().to_string(),
            "width": plan.width,
            "height": plan.height,
            "fps": fps,
            "frames": plan.frames,
            "length": (plan.frames as f64 / fps * 100.0).round() / 100.0,
            "compare": compare,
        }))
    }

    pub(super) fn cancel_export(&mut self) {
        if let Some(job) = &self.export.job {
            job.progress.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// The videos exported in `mode`: one in the single mode.
    fn export_inputs(&self, mode: ViewMode) -> [Option<Input>; 2] {
        // The comparison beat by beat, as on screen (not in a single video).
        let cut = if mode == ViewMode::Single { None } else { self.compare_cut().map(std::sync::Arc::new) };
        std::array::from_fn(|i| {
            if mode == ViewMode::Single && i != self.single {
                return None;
            }
            let s = &self.slots[i];
            let (Some(info), Some(source)) = (s.info(), &s.source) else { return None };
            Some(Input {
                source: source.clone(),
                info: info.clone(),
                start: s.start,
                end: s.end,
                speed: s.speed,
                layers: self.layers.list.iter().filter(|l| l.slot == i).cloned().collect(),
                follow: cut.as_ref().map(|c| self.compare_follow(c.clone(), i)),
            })
        })
    }

    /// The highest frame rate of the videos, as played (speed included).
    fn source_fps(&self, mode: ViewMode) -> f64 {
        (0..2)
            .filter(|&i| mode != ViewMode::Single || i == self.single)
            .filter_map(|i| self.slots[i].info().map(|i| i.fps))
            .filter(|f| *f > 0.0)
            .fold(0.0, f64::max)
            .clamp(0.0, 120.0)
    }

    fn export_settings(&self, d: &Dialog, path: PathBuf) -> export::Settings {
        let src = self.source_fps(d.mode);
        let fps = match d.rate {
            Some(r) => (r, 1),
            None if src > 0.0 => export::fps_fraction(src),
            None => (30, 1),
        };
        export::Settings { mode: d.mode, opacity: self.opacity, blend: self.blend, wipe: self.wipe, gain: self.diff_gain, height: d.height, fps, layers: d.layers, path }
    }

    pub(super) fn poll_export(&mut self, ctx: &egui::Context) {
        let Some(job) = &mut self.export.job else { return };
        match job.poll() {
            None => ctx.request_repaint_after(Duration::from_millis(100)),
            Some(r) if self.export.by_agent => {
                let path = job.path.display().to_string();
                self.export.job = None;
                self.export.by_agent = false;
                let id = self.export.count;
                self.export.last = Some(match r {
                    Ok(()) => serde_json::json!({ "running": false, "id": id, "ok": true, "path": path }),
                    Err(ExportError::Cancelled) => serde_json::json!({ "running": false, "id": id, "ok": false, "path": path, "error": "cancelled" }),
                    Err(ExportError::Failed(e)) => serde_json::json!({ "running": false, "id": id, "ok": false, "path": path, "error": e }),
                });
            }
            Some(r) => {
                let path = job.path.clone();
                self.export.job = None;
                self.export.result = match r {
                    Ok(()) => Some(Ok(path)),
                    Err(ExportError::Cancelled) => None,
                    Err(ExportError::Failed(e)) => Some(Err(e)),
                };
            }
        }
    }

    pub(super) fn export_modals(&mut self, ctx: &egui::Context) {
        self.export_dialog(ctx);
        self.export_progress(ctx);
        self.export_result(ctx);
    }

    fn export_dialog(&mut self, ctx: &egui::Context) {
        let tr = self.tr();
        let Some(mut d) = self.export.dialog.take() else { return };
        let both = self.slots.iter().filter(|s| s.ready()).count() == 2;
        let inputs = self.export_inputs(d.mode);
        let src_fps = self.source_fps(d.mode);
        let mut result: Option<bool> = None;
        let modal = egui::Modal::new(Id::unique("export")).frame(modal_frame()).show(ctx, |ui| {
            ui.set_width(480.0);
            ui.label(RichText::new(tr.export_title).font(semibold(18.0)).color(TEXT));
            ui.add_space(14.0);
            let row = |ui: &mut Ui, label: &str, add: &mut dyn FnMut(&mut Ui)| {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(egui::vec2(110.0, 28.0), egui::Sense::hover());
                    ui.painter().text(r.left_center(), egui::Align2::LEFT_CENTER, label, regular(13.5), TEXT_DIM);
                    ui.spacing_mut().item_spacing.x = 6.0;
                    add(ui);
                });
                ui.add_space(6.0);
            };
            if both {
                row(ui, tr.export_layout, &mut |ui| {
                    const MODES: [ViewMode; 3] = [ViewMode::SideBySide, ViewMode::Overlay, ViewMode::Single];
                    let mut m = MODES.iter().position(|&x| x == d.mode).unwrap_or(0);
                    let only = fill(tr.only_video, &[&SLOT_NAMES[self.single]]);
                    let opts = [(Icon::SideBySide, tr.side_by_side, ""), (Icon::Overlay, tr.overlay, ""), (Icon::Single, only.as_str(), "")];
                    if widgets::segmented(ui, &opts, &mut m) {
                        d.mode = MODES[m];
                    }
                });
            }
            row(ui, tr.export_size, &mut |ui| {
                for h in HEIGHTS {
                    let label = h.map_or_else(|| tr.export_original.to_owned(), |h| format!("{h}p"));
                    if widgets::chip(ui, &label, d.height == h).clicked() {
                        d.height = h;
                    }
                }
            });
            row(ui, tr.export_fps, &mut |ui| {
                for r in RATES {
                    let label = match r {
                        Some(r) => r.to_string(),
                        None => format!("{} ({})", tr.export_original, trim_num(src_fps)),
                    };
                    if widgets::chip(ui, &label, d.rate == r).clicked() {
                        d.rate = r;
                    }
                }
            });
            if !self.layers.list.is_empty() {
                ui.checkbox(&mut d.layers, RichText::new(tr.export_layers).color(TEXT));
                ui.add_space(6.0);
            }
            let settings = self.export_settings(&d, PathBuf::new());
            if let Some(plan) = export::plan(&inputs, &settings) {
                let fps = settings.fps.0 as f64 / settings.fps.1 as f64;
                let summary = fill(tr.export_summary, &[&plan.width, &plan.height, &trim_num(fps), &fmt_time(plan.frames as f64 / fps, 2)]);
                ui.add_space(4.0);
                ui.label(RichText::new(summary).font(regular(12.5)).color(TEXT_FAINT));
            }
            if inputs.iter().flatten().any(|i| i.follow.is_some()) {
                ui.label(RichText::new(tr.export_compare).font(regular(12.5)).color(ACCENT_TEXT));
            }
            ui.add_space(14.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::primary_button(ui, tr.export_button).clicked() {
                    result = Some(true);
                }
                if widgets::button(ui, None, tr.cancel).clicked() {
                    result = Some(false);
                }
            });
        });
        if modal.should_close() && result.is_none() {
            result = Some(false);
        }
        match result {
            Some(true) => {
                let name = match &self.project.path {
                    Some(p) => p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
                    None => self
                        .slots
                        .iter()
                        .enumerate()
                        .find(|(i, s)| s.source.is_some() && (d.mode != ViewMode::Single || *i == self.single))
                        .map(|(_, s)| s)
                        .and_then(|s| crate::sequence::stem(std::path::Path::new(&s.name)))
                        .unwrap_or_else(|| "DuoPlayer".into()),
                };
                let mut dialog = rfd::FileDialog::new()
                    .set_title(tr.export_title)
                    .add_filter(tr.mp4_filter, &["mp4"])
                    .set_file_name(format!("{name} (DuoPlayer).mp4"));
                let dir = match &self.project.path {
                    Some(p) => p.parent().map(|p| p.to_path_buf()),
                    None => self.slots.iter().find_map(|s| match &s.source {
                        Some(MediaSource::File(p)) => p.parent().map(|p| p.to_path_buf()),
                        _ => None,
                    }),
                };
                if let Some(dir) = dir {
                    dialog = dialog.set_directory(dir);
                }
                self.last_tick = None;
                match dialog.save_file() {
                    Some(mut path) => {
                        if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4")) {
                            path.set_extension("mp4");
                        }
                        let settings = self.export_settings(&d, path);
                        self.export.job = Some(ExportJob::start(self.export_inputs(d.mode), settings));
                    }
                    None => self.export.dialog = Some(d),
                }
            }
            Some(false) => {}
            None => self.export.dialog = Some(d),
        }
    }

    fn export_progress(&mut self, ctx: &egui::Context) {
        let tr = self.tr();
        let Some(job) = &self.export.job else { return };
        let p = job.progress.clone();
        let (done, total) = (p.done.load(Ordering::Relaxed), p.total.load(Ordering::Relaxed));
        let cancelling = p.cancel.load(Ordering::Relaxed);
        egui::Modal::new(Id::unique("export-progress")).frame(modal_frame()).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(RichText::new(tr.exporting).font(semibold(16.0)).color(TEXT));
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new(job.path.display().to_string()).font(regular(12.0)).color(TEXT_FAINT)).truncate());
            ui.add_space(10.0);
            let frac = if total > 0 { done as f32 / total as f32 } else { 0.0 };
            ui.add(egui::ProgressBar::new(frac).desired_width(420.0).text(fill(tr.frame_of, &[&done, &total])));
            ui.add_space(10.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled_ui(!cancelling, |ui| {
                    if widgets::button(ui, None, tr.cancel).clicked() {
                        p.cancel.store(true, Ordering::Relaxed);
                    }
                });
            });
        });
        ctx.request_repaint_after(Duration::from_millis(100));
    }

    fn export_result(&mut self, ctx: &egui::Context) {
        let tr = self.tr();
        let Some(result) = &self.export.result else { return };
        let mut close = false;
        let modal = egui::Modal::new(Id::unique("export-result")).frame(modal_frame()).show(ctx, |ui| {
            ui.set_width(420.0);
            match result {
                Ok(path) => {
                    ui.label(RichText::new(tr.export_done).font(semibold(17.0)).color(TEXT));
                    ui.add_space(4.0);
                    ui.label(RichText::new(path.display().to_string()).font(regular(12.5)).color(TEXT_DIM));
                    ui.add_space(14.0);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if widgets::primary_button(ui, tr.ok).clicked() {
                            close = true;
                        }
                        if widgets::button(ui, Some(Icon::Open), tr.show_in_folder).clicked() {
                            use std::os::windows::process::CommandExt;
                            let _ = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", path.display())).spawn();
                            close = true;
                        }
                    });
                }
                Err(e) => {
                    ui.label(RichText::new(tr.export_failed).font(semibold(17.0)).color(TEXT));
                    ui.add_space(6.0);
                    ui.label(RichText::new(e).color(TEXT_DIM));
                    ui.add_space(14.0);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        close = widgets::primary_button(ui, tr.ok).clicked();
                    });
                }
            }
        });
        if close || modal.should_close() {
            self.export.result = None;
        }
    }
}

fn trim_num(v: f64) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}
