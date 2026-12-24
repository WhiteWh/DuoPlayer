#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

/// Debug builds: trace to stderr when `DUO_LOG` is set.
macro_rules! dlog {
    ($($arg:tt)*) => {
        #[cfg(debug_assertions)]
        {
            if std::env::var_os("DUO_LOG").is_some() {
                eprintln!("[{:>8.3}] {}", crate::log_time(), format!($($arg)*));
            }
        }
    };
}

#[cfg(debug_assertions)]
fn log_time() -> f64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_secs_f64()
}

mod api;
mod app;
mod audio;
mod basis;
mod beats;
mod compare;
mod decoder;
mod export;
mod i18n;
mod icon_render;
mod layers;
mod net;
mod project;
mod render;
#[cfg(debug_assertions)]
mod script;
mod sequence;
mod settings;
mod stream;
mod text_render;
mod thumbs;
mod theme;
mod update;
mod workspace;
mod widgets;
mod zerus;

use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui;

fn main() -> eframe::Result {
    // Files passed on the command line (or dropped onto the exe): a project, a review folder,
    // or videos for A and B.
    let files: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).filter(|p| p.exists()).collect();

    let icon = egui::IconData { rgba: icon_render::render_icon(64), width: 64, height: 64 };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("DuoPlayer")
            // The app draws its own title bar.
            .with_decorations(false)
            .with_inner_size([1360.0, 880.0])
            .with_min_inner_size([980.0, 640.0])
            .with_icon(Arc::new(icon)),
        ..Default::default()
    };
    eframe::run_native("DuoPlayer", options, Box::new(|cc| Ok(Box::new(app::App::new(cc, files)))))
}
