//! Debug builds only: scripted input for UI tests, fed through
//! `App::raw_input_hook`. Set `DUO_SCRIPT`, e.g.
//! `wait 1500; click 1000 640; drag 40 760 200 760; key Space; key ArrowRight shift; drop a.mp4|b.mp4`.
//! Coordinates are egui points inside the window's client area.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2, pos2};

#[derive(Debug)]
struct ScriptFile(PathBuf);

impl egui::DroppedFile for ScriptFile {
    fn path(&self) -> &Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

enum Step {
    Event(Event),
    Drop(Vec<PathBuf>),
}

pub struct Script {
    start: Instant,
    steps: VecDeque<(Duration, Step)>,
}

impl Script {
    pub fn from_env() -> Option<Self> {
        let text = std::env::var("DUO_SCRIPT").ok()?;
        let mut steps = VecDeque::new();
        let mut t = Duration::ZERO;
        let tick = Duration::from_millis(20);
        let mut push = |t: &mut Duration, step: Step| {
            steps.push_back((*t, step));
            *t += tick;
        };
        let btn = |pos: Pos2, pressed: bool| {
            Step::Event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE })
        };
        let moved = |pos: Pos2| Step::Event(Event::PointerMoved(pos));
        for cmd in text.split(';') {
            let cmd = cmd.trim();
            let w: Vec<&str> = cmd.split_whitespace().collect();
            let num = |i: usize| w.get(i).and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0);
            match w.first().copied() {
                Some("wait") => t += Duration::from_millis(num(1) as u64),
                Some("move") => push(&mut t, moved(pos2(num(1), num(2)))),
                Some("click") => {
                    let p = pos2(num(1), num(2));
                    push(&mut t, moved(p));
                    push(&mut t, btn(p, true));
                    push(&mut t, btn(p, false));
                }
                Some("drag") => {
                    let (a, b) = (pos2(num(1), num(2)), pos2(num(3), num(4)));
                    push(&mut t, moved(a));
                    push(&mut t, btn(a, true));
                    for i in 1..=15 {
                        push(&mut t, moved(a.lerp(b, i as f32 / 15.0)));
                    }
                    push(&mut t, btn(b, false));
                }
                Some("key") => {
                    let Some(key) = w.get(1).and_then(|k| Key::from_name(k)) else { continue };
                    let modifiers = match w.get(2).copied() {
                        Some("shift") => Modifiers::SHIFT,
                        Some("ctrl") => Modifiers { ctrl: true, command: true, ..Modifiers::NONE },
                        _ => Modifiers::NONE,
                    };
                    for pressed in [true, false] {
                        push(&mut t, Step::Event(Event::ModifiersChanged(modifiers)));
                        push(&mut t, Step::Event(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }));
                    }
                    push(&mut t, Step::Event(Event::ModifiersChanged(Modifiers::NONE)));
                }
                Some("type") => push(&mut t, Step::Event(Event::Text(cmd[4..].trim().to_owned()))),
                Some("drop") => {
                    let files = cmd[4..].split('|').map(|f| PathBuf::from(f.trim())).collect();
                    push(&mut t, Step::Drop(files));
                }
                _ => {}
            }
        }
        Some(Self { start: Instant::now(), steps })
    }

    /// One step per frame, so that press / move / release always land in separate passes.
    pub fn feed(&mut self, raw: &mut egui::RawInput) {
        if !self.steps.front().is_some_and(|(t, _)| *t <= self.start.elapsed()) {
            return;
        }
        match self.steps.pop_front().unwrap().1 {
            Step::Event(e) => {
                dlog!("script event {e:?}");
                raw.events.push(e);
            }
            Step::Drop(files) => {
                dlog!("script drop {files:?}");
                raw.dropped_files.extend(files.into_iter().map(|f| Arc::new(ScriptFile(f)) as egui::DroppedFileHandle));
            }
        }
    }

    /// Called from `App::logic`: keep frames coming while steps remain.
    pub fn keep_alive(&self, ctx: &egui::Context) {
        if !self.steps.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(10));
        }
    }
}
