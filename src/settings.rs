//! User settings, kept in `%APPDATA%\DuoPlayer\settings.json`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::i18n::Lang;

const MAX_RECENT: usize = 8;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub lang: Lang,
    /// Recently opened or saved projects, newest first.
    pub recent: Vec<PathBuf>,
    /// The last way projects were saved: embedded videos or links.
    pub embed: bool,
    /// The list of layers under the timeline is collapsed.
    pub layers_collapsed: bool,
    /// Height of the list of layers (0: three rows).
    pub layer_list_height: f32,
    /// Do not look for updates at startup.
    pub no_update_check: bool,
    /// Do not let AI agents connect (the local API is off).
    pub api_off: bool,
    /// Recently opened review folders, newest first.
    pub recent_folders: Vec<PathBuf>,
    /// Do not save opened projects as they change.
    pub no_autosave: bool,
    /// Start empty instead of with what was open last time.
    pub no_restore: bool,
    /// Frames per second of image sequences (0: 24).
    pub seq_fps: f64,
    /// Sound off.
    pub muted: bool,
    /// Whose axes a 3D basis has.
    pub basis_system: crate::basis::System,
    /// Loudness, 0..1 (none: full).
    pub volume: Option<f32>,
}

impl Settings {
    pub fn volume(&self) -> f32 {
        self.volume.unwrap_or(1.0).clamp(0.0, 1.0)
    }

    pub fn seq_fps(&self) -> f64 {
        if self.seq_fps > 0.0 { self.seq_fps } else { 24.0 }
    }
}

fn file() -> Option<PathBuf> {
    // Tests run with settings of their own.
    if let Some(f) = std::env::var_os("DUO_SETTINGS_FILE") {
        return Some(PathBuf::from(f));
    }
    let base = std::env::var_os("APPDATA")?;
    Some(Path::new(&base).join("DuoPlayer").join("settings.json"))
}

impl Settings {
    pub fn load() -> Self {
        // Tests and scripted runs use the defaults, not the user's settings (or a file given).
        #[cfg(debug_assertions)]
        if std::env::var_os("DUO_SCRIPT").is_some() && std::env::var_os("DUO_SETTINGS_FILE").is_none() {
            return Self::default();
        }
        file()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        #[cfg(debug_assertions)]
        if std::env::var_os("DUO_SCRIPT").is_some() && std::env::var_os("DUO_SETTINGS_FILE").is_none() {
            return;
        }
        let Some(f) = file() else { return };
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            let _ = std::fs::write(f, json);
        }
    }

    pub fn add_recent(&mut self, path: &Path) {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        if self.recent.first() == Some(&path) {
            return;
        }
        self.recent.retain(|p| p != &path);
        self.recent.insert(0, path);
        self.recent.truncate(MAX_RECENT);
        self.save();
    }

    pub fn add_recent_folder(&mut self, path: &Path) {
        if self.recent_folders.first().map(PathBuf::as_path) == Some(path) {
            return;
        }
        self.recent_folders.retain(|p| p != path);
        self.recent_folders.insert(0, path.to_path_buf());
        self.recent_folders.truncate(MAX_RECENT);
        self.save();
    }

    pub fn remove_recent(&mut self, path: &Path) {
        self.recent.retain(|p| p != path);
        self.save();
    }
}
