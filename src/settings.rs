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
}

fn file() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA")?;
    Some(Path::new(&base).join("DuoPlayer").join("settings.json"))
}

impl Settings {
    pub fn load() -> Self {
        // Tests and scripted runs use the defaults, not the user's settings.
        #[cfg(debug_assertions)]
        if std::env::var_os("DUO_SCRIPT").is_some() {
            return Self::default();
        }
        file()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        #[cfg(debug_assertions)]
        if std::env::var_os("DUO_SCRIPT").is_some() {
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
        self.recent.retain(|p| p != &path);
        self.recent.insert(0, path);
        self.recent.truncate(MAX_RECENT);
        self.save();
    }

    pub fn remove_recent(&mut self, path: &Path) {
        self.recent.retain(|p| p != path);
        self.save();
    }
}
