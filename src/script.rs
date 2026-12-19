//! Debug builds only: scripted input for UI tests, fed through
//! `App::raw_input_hook`. Set `DUO_SCRIPT`, e.g.
//! `wait 1500; click 1000 640; drag 40 760 200 760; key Space; key ArrowRight shift; drop a.mp4|b.mp4`.
//! `path x1 y1 x2 y2 ...` drags through several points (a pen stroke); `glide x y` moves the
//! pointer there in small steps; `wheel x y lines` turns the wheel there (up: positive);
//! `mdrag x0 y0 x1 y1` drags with the middle button. Coordinates are egui
//! points inside the window's client area. With `DUO_CURSOR` set, a mouse cursor is painted
//! where the script points, for screen recordings.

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
        // Where the pointer is, for glides.
        let mut at = pos2(0.0, 0.0);
        for cmd in text.split(';') {
            let cmd = cmd.trim();
            let w: Vec<&str> = cmd.split_whitespace().collect();
            let num = |i: usize| w.get(i).and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0);
            match w.first().copied() {
                Some("wait") => t += Duration::from_millis(num(1) as u64),
                Some("move") => {
                    at = pos2(num(1), num(2));
                    push(&mut t, moved(at));
                }
                Some("glide") => {
                    let to = pos2(num(1), num(2));
                    for i in 1..=12 {
                        let k = i as f32 / 12.0;
                        push(&mut t, moved(at.lerp(to, k * k * (3.0 - 2.0 * k))));
                    }
                    at = to;
                }
                Some("wheel") => {
                    at = pos2(num(1), num(2));
                    push(&mut t, moved(at));
                    push(
                        &mut t,
                        Step::Event(Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Line,
                            delta: egui::vec2(0.0, num(3)),
                            phase: egui::TouchPhase::Move,
                            source: egui::MouseWheelSource::Wheel,
                            modifiers: Modifiers::NONE,
                        }),
                    );
                }
                Some("mdrag") => {
                    let (a, b) = (pos2(num(1), num(2)), pos2(num(3), num(4)));
                    let mid = |pos: Pos2, pressed: bool| Step::Event(Event::PointerButton { pos, button: PointerButton::Middle, pressed, modifiers: Modifiers::NONE });
                    push(&mut t, moved(a));
                    push(&mut t, mid(a, true));
                    for i in 1..=8 {
                        push(&mut t, moved(a.lerp(b, i as f32 / 8.0)));
                    }
                    push(&mut t, mid(b, false));
                    at = b;
                }
                Some("click") => {
                    let p = pos2(num(1), num(2));
                    at = p;
                    push(&mut t, moved(p));
                    push(&mut t, btn(p, true));
                    push(&mut t, btn(p, false));
                }
                Some("rclick") => {
                    let p = pos2(num(1), num(2));
                    at = p;
                    push(&mut t, moved(p));
                    for pressed in [true, false] {
                        push(&mut t, Step::Event(Event::PointerButton { pos: p, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE }));
                    }
                }
                Some("drag") => {
                    let (a, b) = (pos2(num(1), num(2)), pos2(num(3), num(4)));
                    at = b;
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
                Some("path") => {
                    let pts: Vec<Pos2> = (1..w.len()).step_by(2).map(|i| pos2(num(i), num(i + 1))).collect();
                    let Some(&first) = pts.first() else { continue };
                    push(&mut t, moved(first));
                    push(&mut t, btn(first, true));
                    for pair in pts.windows(2) {
                        for i in 1..=3 {
                            push(&mut t, moved(pair[0].lerp(pair[1], i as f32 / 3.0)));
                        }
                    }
                    at = *pts.last().unwrap();
                    push(&mut t, btn(at, false));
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
        if std::env::var_os("DUO_CURSOR").is_some() {
            paint_cursor(ctx);
        }
    }
}

/// An arrow cursor at the pointer, with a ring while the button is down.
fn paint_cursor(ctx: &egui::Context) {
    use egui::{Color32, Shape, Stroke, vec2};
    let (Some(p), down) = ctx.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down())) else { return };
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Debug, egui::Id::unique("script-cursor")));
    if down {
        painter.circle(p, 13.0, Color32::from_rgba_unmultiplied(255, 209, 102, 60), Stroke::new(2.0, Color32::from_rgb(255, 209, 102)));
    }
    let k = 1.15;
    let pts = [(0.0, 0.0), (0.0, 17.0), (4.2, 13.2), (7.2, 19.6), (10.0, 18.4), (7.0, 12.2), (12.4, 12.2)];
    let pts: Vec<Pos2> = pts.iter().map(|&(x, y)| p + vec2(x, y) * k).collect();
    // The arrow is not convex: fill its head and its tail apart.
    painter.add(Shape::convex_polygon(vec![pts[0], pts[1], pts[6]], Color32::WHITE, Stroke::NONE));
    painter.add(Shape::convex_polygon(vec![pts[2], pts[3], pts[4], pts[5]], Color32::WHITE, Stroke::NONE));
    painter.add(Shape::closed_line(pts, Stroke::new(1.3, Color32::BLACK)));
}
