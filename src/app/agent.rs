//! The app's side of the local API (see `crate::api`): publishes the videos and comments,
//! carries out what agents ask.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui;
use serde_json::{Value, json};

use super::{After, App, is_project};
use crate::theme::SLOT_NAMES;
use crate::api::{Command, NewComment, NewMark};
use crate::decoder::MediaSource;
use crate::export::Input;
use crate::layers::{Layer, Mark, Tool};
use crate::project::ViewMode;

/// Colour of an agent's comments unless it picks one: cyan, unlike the user's red.
const AGENT_COLOR: [u8; 4] = [90, 200, 250, 255];
const REFRESH: Duration = Duration::from_millis(100);

/// What makes the comments' revision go up.
#[derive(Clone, PartialEq, Default)]
pub struct Seen {
    layers: Vec<Layer>,
    videos: [(Option<MediaSource>, bool, u64); 2],
}

#[derive(Default)]
pub struct AgentState {
    pub api: Option<crate::api::Api>,
    seen: Option<Seen>,
    published: Option<Instant>,
    /// When the user last sent the comments, to show it.
    pub sent_at: Option<Instant>,
}

fn round(v: f32) -> f64 {
    (v as f64 * 10000.0).round() / 10000.0
}

fn hex(c: [u8; 4]) -> String {
    if c[3] == 255 { format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]) } else { format!("#{:02x}{:02x}{:02x}{:02x}", c[0], c[1], c[2], c[3]) }
}

fn parse_color(s: &str) -> Option<[u8; 4]> {
    let s = s.trim().trim_start_matches('#');
    let b = |i: usize| u8::from_str_radix(s.get(i..i + 2)?, 16).ok();
    match s.len() {
        6 => Some([b(0)?, b(2)?, b(4)?, 255]),
        8 => Some([b(0)?, b(2)?, b(4)?, b(6)?]),
        _ => None,
    }
}

fn tool_name(t: Tool) -> &'static str {
    match t {
        Tool::Pen => "pen",
        Tool::Line => "line",
        Tool::Arrow => "arrow",
        Tool::Rect => "rect",
        Tool::Ellipse => "ellipse",
        Tool::Text => "text",
        Tool::Eraser => "eraser",
    }
}

fn parse_tool(s: &str) -> Option<Tool> {
    Some(match s.to_ascii_lowercase().as_str() {
        "pen" | "stroke" | "path" => Tool::Pen,
        "line" => Tool::Line,
        "arrow" => Tool::Arrow,
        "rect" | "rectangle" | "box" => Tool::Rect,
        "ellipse" | "circle" | "oval" => Tool::Ellipse,
        "text" => Tool::Text,
        _ => return None,
    })
}

impl App {
    /// Carries out the agents' requests and publishes what changed. Runs every frame.
    pub(super) fn api_sync(&mut self, ctx: &egui::Context) {
        let Some(api) = &self.agent.api else { return };
        let commands: Vec<Command> = api.commands.try_iter().collect();
        for c in commands {
            self.api_command(c, ctx);
        }
        let seen = Seen {
            layers: self.layers.list.clone(),
            videos: std::array::from_fn(|i| {
                let s = &self.slots[i];
                (s.source.clone(), s.ready(), s.duration().to_bits())
            }),
        };
        let changed = self.agent.seen.as_ref() != Some(&seen);
        let due = self.agent.published.is_none_or(|t| t.elapsed() >= REFRESH);
        if !changed && !due {
            return;
        }
        let state = self.api_state();
        let inputs: [Option<Input>; 2] = changed.then(|| {
            std::array::from_fn(|i| {
                let s = &self.slots[i];
                let (Some(info), Some(source)) = (s.info(), &s.source) else { return None };
                Some(Input {
                    source: source.clone(),
                    info: info.clone(),
                    start: s.start,
                    end: s.end,
                    speed: s.speed,
                    layers: self.layers.list.iter().filter(|l| l.slot == i).cloned().collect(),
                })
            })
        }).unwrap_or_default();
        let api = self.agent.api.as_ref().unwrap();
        api.with(|s| {
            s.state = state;
            if changed {
                s.inputs = inputs;
                s.revision += 1;
            }
        });
        if changed {
            self.agent.seen = Some(seen);
        }
        self.agent.published = Some(Instant::now());
    }

    /// The user hands the comments to the agent.
    pub(super) fn send_to_agent(&mut self) {
        if let Some(api) = &self.agent.api {
            api.with(|s| s.handoff += 1);
            self.agent.sent_at = Some(Instant::now());
        }
    }

    pub(super) fn agent_active(&self) -> bool {
        self.agent.api.as_ref().is_some_and(|a| a.agent_active())
    }

    fn layer_name(&self, index: usize, l: &Layer) -> String {
        if l.name.is_empty() { crate::i18n::fill(self.tr().layer_n, &[&(index + 1)]) } else { l.name.clone() }
    }

    /// Status, videos and comments, as agents read them.
    fn api_state(&self) -> Value {
        let videos: Vec<Value> = (0..2)
            .map(|i| {
                let s = &self.slots[i];
                let mut v = json!({ "id": SLOT_NAMES[i], "open": s.source.is_some(), "shown": self.in_use(i) && s.source.is_some() });
                let o = v.as_object_mut().unwrap();
                match &s.source {
                    Some(MediaSource::File(p)) => {
                        o.insert("path".into(), p.display().to_string().into());
                    }
                    Some(MediaSource::Region { file, .. }) => {
                        o.insert("embedded_in".into(), file.display().to_string().into());
                    }
                    None => {}
                }
                if s.source.is_some() {
                    o.insert("name".into(), s.name.clone().into());
                }
                if let Some(e) = s.error() {
                    o.insert("error".into(), format!("{e:?}").into());
                }
                if let Some(info) = s.info() {
                    o.insert("width".into(), info.width.into());
                    o.insert("height".into(), info.height.into());
                    o.insert("fps".into(), info.fps.into());
                    o.insert("frames".into(), (info.last_frame() + 1).into());
                    o.insert("duration".into(), info.duration.into());
                    o.insert("trim".into(), json!({ "start": s.start, "end": s.end.min(info.duration), "speed": s.speed }));
                    if let Some(f) = s.frame_no() {
                        o.insert("frame".into(), f.into());
                    }
                }
                v
            })
            .collect();
        let comments: Vec<Value> = self
            .layers
            .list
            .iter()
            .enumerate()
            .map(|(index, l)| {
                let info = self.slots[l.slot].info();
                let (w, h) = info.map_or((0.0, 0.0), |i| (i.width as f32, i.height as f32));
                let marks: Vec<Value> = l
                    .marks
                    .iter()
                    .map(|m| {
                        let mut v = json!({
                            "type": tool_name(m.tool),
                            "color": hex(m.color),
                            "points": m.points.iter().map(|p| [round(p[0]), round(p[1])]).collect::<Vec<_>>(),
                        });
                        let o = v.as_object_mut().unwrap();
                        if info.is_some() {
                            o.insert("points_px".into(), m.points.iter().map(|p| [(p[0] * w).round(), (p[1] * h).round()]).collect::<Vec<_>>().into());
                        }
                        if m.tool == Tool::Text {
                            o.insert("text".into(), m.text.clone().into());
                            o.insert("size".into(), round(m.width).into());
                        } else {
                            o.insert("width".into(), round(m.width).into());
                        }
                        v
                    })
                    .collect();
                let text: Vec<&str> = l.marks.iter().filter(|m| m.tool == Tool::Text).map(|m| m.text.as_str()).collect();
                let mut v = json!({
                    "id": l.id,
                    "video": SLOT_NAMES[l.slot],
                    "name": self.layer_name(index, l),
                    "author": if l.author.is_empty() { "user" } else { l.author.as_str() },
                    "frames": [l.from, l.to],
                    "visible": l.visible,
                    "text": text.join("\n"),
                    "marks": marks,
                });
                if let Some(info) = info {
                    v["time"] = json!([round(info.frame_time(l.from) as f32), round(info.frame_time(l.to) as f32)]);
                }
                v
            })
            .collect();
        json!({
            "app": "DuoPlayer",
            "version": crate::update::VERSION,
            "mode": match self.mode { ViewMode::SideBySide => "side_by_side", ViewMode::Overlay => "overlay", ViewMode::Single => "single" },
            "single": SLOT_NAMES[self.single],
            "playing": self.playing,
            "time": self.t,
            "project": self.project.path.as_ref().map(|p| p.display().to_string()),
            "videos": videos,
            "comments": comments,
        })
    }

    fn api_command(&mut self, c: Command, ctx: &egui::Context) {
        match c {
            Command::Open(files) => {
                if let Some(p) = files.iter().find(|p| is_project(p)) {
                    self.request(After::Open(p.clone()), ctx);
                } else {
                    for (i, f) in files.into_iter().take(2).enumerate() {
                        self.load(i, MediaSource::File(f), ctx);
                    }
                }
            }
            Command::Reload => {
                for i in 0..2 {
                    if let Some(MediaSource::File(p)) = self.slots[i].source.clone() {
                        self.reopen(i, MediaSource::File(p), ctx);
                    }
                }
            }
            Command::Seek { video, frame, time } => {
                let i = video.unwrap_or(if self.mode == ViewMode::Single { self.single } else { 0 });
                let s = &self.slots[i];
                let Some(info) = s.info() else { return };
                let media = match (frame, time) {
                    (Some(f), _) => info.frame_time(f.clamp(0, info.last_frame())),
                    (None, Some(t)) => t,
                    (None, None) => return,
                };
                if self.mode == ViewMode::Single {
                    self.single = i;
                }
                self.playing = false;
                let t = (media - s.start) / s.speed;
                self.set_t(t);
            }
            Command::Play(on) => {
                if on != self.playing {
                    self.toggle_play();
                }
            }
            Command::AddComment(c, reply) => {
                let _ = reply.send(self.add_agent_comment(c));
            }
            Command::Delete(id, reply) => {
                let found = self.layers.list.iter().any(|l| l.id == id);
                if found {
                    self.layers.checkpoint();
                    self.layers.list.retain(|l| l.id != id);
                    if self.layers.active == Some(id) {
                        self.layers.active = None;
                    }
                }
                let _ = reply.send(found);
            }
        }
        ctx.request_repaint();
    }

    fn add_agent_comment(&mut self, c: NewComment) -> Result<u64, String> {
        let slot = match c.video.trim().to_ascii_uppercase().as_str() {
            "A" => 0,
            "B" => 1,
            _ => return Err("video must be A or B".into()),
        };
        let s = &self.slots[slot];
        let info = s.info().ok_or("that video is not open")?;
        let last = info.last_frame();
        let current = s.frame_no().unwrap_or(0);
        let [mut from, mut to] = c.frames.unwrap_or([c.frame.unwrap_or(current); 2]);
        if from > to {
            std::mem::swap(&mut from, &mut to);
        }
        let (from, to) = (from.clamp(0, last), to.clamp(0, last));
        let color = match &c.color {
            Some(s) => parse_color(s).ok_or("color must be #rrggbb")?,
            None => AGENT_COLOR,
        };
        let mut marks = Vec::new();
        if let Some(text) = c.text.as_deref().filter(|t| !t.trim().is_empty()) {
            let at = c.at.unwrap_or([0.04, 0.06]);
            let size = c.size.unwrap_or(0.04).clamp(0.01, 0.3);
            marks.push(Mark { tool: Tool::Text, points: vec![[at[0].clamp(0.0, 0.98), at[1].clamp(0.0, 0.98)]], color, width: size, text: text.to_owned() });
        }
        for m in &c.marks {
            marks.push(self.agent_mark(m, color, c.size)?);
        }
        if marks.is_empty() {
            return Err("nothing to draw: give text or marks".into());
        }
        let first_line = c.text.as_deref().and_then(|t| t.lines().next()).unwrap_or("").chars().take(40).collect::<String>();
        let name = c.name.clone().unwrap_or(if first_line.is_empty() { "Agent".into() } else { first_line });
        self.layers.checkpoint();
        let id = self.layers.next_id;
        self.layers.next_id += 1;
        let author = c.author.clone().filter(|a| !a.trim().is_empty()).unwrap_or_else(|| "agent".into());
        self.layers.list.push(Layer { id, slot, name, from, to, visible: true, marks, author });
        Ok(id)
    }

    fn agent_mark(&self, m: &NewMark, color: [u8; 4], size: Option<f32>) -> Result<Mark, String> {
        let tool = parse_tool(&m.kind).ok_or_else(|| format!("unknown mark type {:?}: pen, line, arrow, rect, ellipse, text", m.kind))?;
        let need = match tool {
            Tool::Pen => 2..=100_000,
            Tool::Text => 1..=1,
            _ => 2..=2,
        };
        if !need.contains(&m.points.len()) {
            return Err(format!("{}: wrong number of points", m.kind));
        }
        let text = m.text.clone().unwrap_or_default();
        if tool == Tool::Text && text.trim().is_empty() {
            return Err("a text mark needs text".into());
        }
        let color = match &m.color {
            Some(s) => parse_color(s).ok_or("color must be #rrggbb")?,
            None => color,
        };
        let width = m.width.or(size).unwrap_or(if tool == Tool::Text { 0.04 } else { 0.0065 }).clamp(0.001, 0.3);
        let points = m.points.iter().map(|p| [p[0].clamp(-0.5, 1.5), p[1].clamp(-0.5, 1.5)]).collect();
        Ok(Mark { tool, points, color, width, text })
    }

    /// What to start the app with again after an update: the project, else the videos.
    pub(super) fn restart_args(&self) -> Vec<std::ffi::OsString> {
        if let Some(p) = &self.project.path {
            return vec![p.clone().into_os_string()];
        }
        self.slots
            .iter()
            .filter_map(|s| match &s.source {
                Some(MediaSource::File(p)) => Some(PathBuf::from(p).into_os_string()),
                _ => None,
            })
            .collect()
    }
}
