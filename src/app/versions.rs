//! Versions: renders of the same shot (or any videos to compare) kept together, any two of
//! them on screen as A and B. A new one is shown next to the one before it. The comments stay
//! with the version they were made on.

use std::path::Path;

use eframe::egui;

use super::{App, Ghost, GHOST_TINTS};
use crate::decoder::MediaSource;
use crate::project::{self, SlotData, Version, ViewMode};

impl App {
    /// The first time a version is added: the videos on screen become versions.
    fn ensure_versions(&mut self) {
        if !self.versions.is_empty() {
            return;
        }
        for i in 0..2 {
            if self.slots[i].source.is_none() {
                continue;
            }
            let id = self.versions.len() as u64 + 1;
            let taken: Vec<&str> = self.versions.iter().map(|v| v.label.as_str()).collect();
            let label = project::version_label(Path::new(&self.slots[i].name), &taken);
            self.versions.push(Version { id, label, author: String::new(), video: None, layers: Vec::new() });
            self.pool.push(None);
            self.shown[i] = Some(id);
        }
    }

    /// The file name of a version.
    fn version_name(&self, k: usize) -> String {
        let v = &self.versions[k];
        match self.shown.iter().position(|s| *s == Some(v.id)) {
            Some(i) => self.slots[i].name.clone(),
            None => v.video.as_ref().map(|s| s.name.clone()).unwrap_or_default(),
        }
    }

    /// Adds a version: shown in `slot`, or as B next to the version before it as A. Returns
    /// its label.
    pub(super) fn add_version(&mut self, source: MediaSource, author: &str, slot: Option<usize>, ctx: &egui::Context) -> String {
        self.ensure_versions();
        // The same file again (a review folder picks up a render that an agent or Blender then
        // adds too): it is that version.
        if let Some(label) = self.version_of_source(&source) {
            return label;
        }
        let id = self.versions.iter().map(|v| v.id).max().unwrap_or(0) + 1;
        let name = source.name();
        let taken: Vec<&str> = self.versions.iter().map(|v| v.label.as_str()).collect();
        let label = project::version_label(Path::new(&name), &taken);
        let names: Vec<(u64, String)> = (0..self.versions.len()).map(|k| (self.versions[k].id, self.version_name(k))).collect();
        let video = SlotData { name, path: None, relative: None, embedded: None, start: 0.0, end: None, speed: 1.0 };
        self.versions.push(Version { id, label: label.clone(), author: author.to_owned(), video: Some(video), layers: Vec::new() });
        self.pool.push(Some(source));
        let want = match slot {
            Some(i) => {
                let mut w = self.shown;
                w[i] = Some(id);
                w
            }
            None => [project::previous_version(&names, &self.version_name(self.versions.len() - 1), self.shown), Some(id)],
        };
        self.show_versions(want, ctx);
        if self.mode == ViewMode::Single && want.iter().all(Option::is_some) {
            self.mode = ViewMode::SideBySide;
        }
        dlog!("version {label} added, showing {:?}", self.shown);
        label
    }

    /// The label of the version whose video is `source` (a frame of the same sequence too).
    fn version_of_source(&self, source: &MediaSource) -> Option<String> {
        let key = |s: &MediaSource| match s {
            MediaSource::File(p) => {
                let p = std::path::absolute(p).unwrap_or_else(|_| p.clone());
                crate::sequence::group_key(&p).unwrap_or_else(|| p.display().to_string()).to_lowercase()
            }
            other => format!("{other:?}"),
        };
        let want = key(source);
        self.versions.iter().enumerate().find_map(|(k, v)| {
            let src = match self.shown.iter().position(|s| *s == Some(v.id)) {
                Some(i) => self.slots[i].source.clone(),
                None => self.pool.get(k).cloned().flatten(),
            };
            src.is_some_and(|s| key(&s) == want).then(|| v.label.clone())
        })
    }

    /// Puts the version on screen in `slot` back among the versions, with its comments.
    pub(super) fn stash(&mut self, slot: usize) {
        let Some(id) = self.shown[slot].take() else { return };
        let data = self.slots[slot].data();
        let source = self.slots[slot].source.clone();
        let layers: Vec<_> = self.layers.list.iter().filter(|l| l.slot == slot).cloned().collect();
        self.layers.list.retain(|l| l.slot != slot);
        if let Some(k) = self.versions.iter().position(|v| v.id == id) {
            self.versions[k].video = data;
            self.versions[k].layers = layers;
            self.pool[k] = source;
        }
        self.slots[slot].reset();
    }

    /// Shows version `id` in `slot` (which is empty).
    fn unstash(&mut self, slot: usize, id: u64, ctx: &egui::Context) {
        let Some(k) = self.versions.iter().position(|v| v.id == id) else { return };
        let data = self.versions[k].video.take();
        let layers = std::mem::take(&mut self.versions[k].layers);
        let source = self.pool[k].take();
        if let (Some(data), Some(source)) = (data, source) {
            self.open_slot(slot, data, source, ctx);
        }
        for mut l in layers {
            l.slot = slot;
            self.layers.list.push(l);
        }
        self.shown[slot] = Some(id);
    }

    /// Shows the versions `want` as A and B. A version that only changes sides keeps playing.
    pub(super) fn show_versions(&mut self, mut want: [Option<u64>; 2], ctx: &egui::Context) {
        if want[0].is_some() && want[0] == want[1] {
            want[1] = self.shown[1].filter(|s| Some(*s) != want[0]);
        }
        if want == self.shown {
            return;
        }
        let cur = self.shown;
        let crosses = (want[0].is_some() && want[0] == cur[1]) || (want[1].is_some() && want[1] == cur[0]);
        if crosses {
            self.apply(super::Action::Swap);
        }
        let t = self.t;
        for i in 0..2 {
            if self.shown[i] != want[i] {
                self.stash(i);
            }
        }
        for i in 0..2 {
            if let (None, Some(id)) = (self.shown[i], want[i]) {
                self.unstash(i, id, ctx);
            }
        }
        self.layers.forget_history();
        self.t = t;
        self.playing = false;
    }

    /// Compares the next (1) or the previous (-1) pair of versions.
    pub(super) fn step_versions(&mut self, dir: i32) {
        if self.versions.len() < 2 {
            return;
        }
        let ids: Vec<u64> = self.versions.iter().map(|v| v.id).collect();
        let pos = |id: Option<u64>| id.and_then(|id| ids.iter().position(|&x| x == id));
        let b = pos(self.shown[1]).or(pos(self.shown[0])).unwrap_or(ids.len() - 1) as i32;
        let nb = (b + dir).clamp(1, ids.len() as i32 - 1) as usize;
        let want = [Some(ids[nb - 1]), Some(ids[nb])];
        let ctx = self.ctx.clone();
        self.show_versions(want, &ctx);
    }

    /// The versions for the menu of a slot: id, label, file name, author, comment count, slot
    /// it is shown in.
    pub(super) fn version_list(&self) -> Vec<(u64, String, String, String, usize, Option<usize>)> {
        (0..self.versions.len())
            .map(|k| {
                let v = &self.versions[k];
                let shown = self.shown.iter().position(|s| *s == Some(v.id));
                let comments = match shown {
                    Some(i) => self.layers.list.iter().filter(|l| l.slot == i).count(),
                    None => v.layers.len(),
                };
                (v.id, v.label.clone(), self.version_name(k), v.author.clone(), comments, shown)
            })
            .collect()
    }

    /// Keeps the ghost pictures of the onion skin up to date: the frames next to the one on
    /// screen, while paused.
    pub(super) fn update_ghosts(&mut self, ctx: &egui::Context) {
        let n = self.onion;
        if n == 0 || self.playing || self.mode == ViewMode::Overlay {
            return;
        }
        let mut missing = false;
        for i in 0..2 {
            if !self.in_use(i) {
                continue;
            }
            let slot = &mut self.slots[i];
            let Some(video) = &slot.video else { continue };
            let (before, after) = video.neighbors(n);
            missing |= before.len() < n || after.len() < n;
            while slot.ghosts.len() < 2 * n {
                slot.ghosts.push(Ghost { pts: None, surface: Default::default() });
            }
            for side in 0..2 {
                let frames = if side == 0 { &before } else { &after };
                for d in 0..n {
                    let g = &mut slot.ghosts[side * n + d];
                    match frames.get(d) {
                        Some(f) if g.pts != Some(f.pts) => {
                            g.surface.lock().unwrap_or_else(|e| e.into_inner()).set(f.picture.clone());
                            g.pts = Some(f.pts);
                        }
                        Some(_) => {}
                        None => g.pts = None,
                    }
                }
            }
        }
        if missing {
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
        }
    }

    /// Paints the ghosts of video `idx` over it, farthest first.
    pub(super) fn paint_ghosts(&self, ui: &egui::Ui, rect: egui::Rect, idx: usize, clip: egui::Rect) {
        let n = self.onion;
        let slot = &self.slots[idx];
        if n == 0 || self.playing || slot.ghosts.len() < 2 * n || !slot.has_picture() {
            return;
        }
        let p = ui.painter_at(rect.intersect(clip));
        for d in (0..n).rev() {
            let alpha = 0.34 * (1.0 - d as f32 / (n as f32 + 0.5));
            for side in 0..2 {
                let g = &slot.ghosts[side * n + d];
                if g.pts.is_none() {
                    continue;
                }
                let mode = crate::render::PairMode::Ghost { tint: GHOST_TINTS[side], alpha };
                p.add(crate::render::paint_pair(rect.intersect(clip), [slot.surface.clone(), g.surface.clone()], [rect, rect], self.gpu.clone(), mode, self.view.look));
            }
        }
    }
}
