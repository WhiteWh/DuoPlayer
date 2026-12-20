//! The app's side of the local API (see `crate::api`): publishes the videos and comments,
//! carries out what agents ask.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui;
use serde_json::{Value, json};

use super::{After, App, is_project};
use crate::theme::SLOT_NAMES;
use crate::api::{Command, NewComment, NewMark, SharedFolder, SharedItem, comments_json, source_json, versions_json};
use crate::beats::{self, Beat};
use crate::compare::Gaps;
use crate::workspace::Status;
use crate::decoder::MediaSource;
use crate::export::Input;
use crate::layers::{Layer, Mark, Reply, State, Tool};
use crate::project::ViewMode;

/// Colour of an agent's comments unless it picks one: cyan, unlike the user's red.
const AGENT_COLOR: [u8; 4] = [90, 200, 250, 255];
const REFRESH: Duration = Duration::from_millis(100);

/// What makes the comments' revision go up.
#[derive(Clone, PartialEq, Default)]
pub struct Seen {
    layers: Vec<Layer>,
    versions: Vec<crate::project::Version>,
    videos: [(Option<MediaSource>, bool, u64); 2],
    /// The review folder: which clip is on screen, and each one's status and comments.
    items: Option<(Option<u64>, Vec<(u64, Status, (usize, usize), bool)>)>,
    beats: (Vec<Beat>, bool),
}

#[derive(Default)]
pub struct AgentState {
    pub api: Option<crate::api::Api>,
    seen: Option<Seen>,
    published: Option<Instant>,
    /// When the user last sent the comments, to show it.
    pub sent_at: Option<Instant>,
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
            versions: self.versions.clone(),
            videos: std::array::from_fn(|i| {
                let s = &self.slots[i];
                (s.source.clone(), s.ready(), s.duration().to_bits())
            }),
            items: self.library.ws.as_ref().map(|w| (w.current, w.items.iter().map(|i| (i.id, i.status, i.comments(), i.hidden)).collect())),
            beats: (self.beats.list.clone(), self.beats.sync),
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
                    follow: None,
                })
            })
        }).unwrap_or_default();
        let folder = changed.then(|| {
            self.library.ws.as_ref().map(|w| SharedFolder {
                path: w.folder.clone(),
                current: w.current,
                items: w
                    .shown()
                    .map(|i| SharedItem {
                        id: i.id,
                        name: i.name.clone(),
                        status: i.status,
                        added_by: i.added_by.clone(),
                        project: w.project_path(i),
                        data: i.data.clone(),
                        sources: w.sources(i),
                    })
                    .collect(),
            })
        });
        let layer_n = self.tr().layer_n;
        let api = self.agent.api.as_ref().unwrap();
        api.with(|s| {
            s.state = state;
            s.layer_n = layer_n;
            if let Some(f) = folder {
                s.folder = f;
            }
            if changed {
                s.inputs = inputs;
                s.beats = seen.beats.0.clone();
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

    /// Status, videos and comments, as agents read them.
    fn api_state(&self) -> Value {
        let data = self.project_data();
        let cut = self.compare_cut();
        let videos: Vec<Value> = (0..2)
            .map(|i| {
                let s = &self.slots[i];
                let mut v = json!({ "id": SLOT_NAMES[i], "open": s.source.is_some(), "shown": self.in_use(i) && s.source.is_some() });
                let o = v.as_object_mut().unwrap();
                if let Some(src) = &s.source {
                    source_json(o, src);
                }
                if s.source.is_some() {
                    o.insert("name".into(), s.name.clone().into());
                }
                if let Some(l) = data.shown_label(i) {
                    o.insert("version".into(), l.into());
                }
                if let Some(e) = s.error() {
                    o.insert("error".into(), e.describe().into());
                    o.insert("error_kind".into(), e.kind().into());
                }
                if let Some(info) = s.info() {
                    o.insert("width".into(), info.width.into());
                    o.insert("height".into(), info.height.into());
                    o.insert("fps".into(), info.fps.into());
                    o.insert("frames".into(), (info.last_frame() + 1).into());
                    o.insert("duration".into(), info.duration.into());
                    o.insert("has_audio".into(), info.has_audio.into());
                    o.insert("trim".into(), json!({ "start": s.start, "end": s.end.min(info.duration), "speed": s.speed }));
                    if let Some(f) = s.frame_no() {
                        o.insert("frame".into(), f.into());
                    }
                    // Where this video is, in its own seconds: with beat sync A's time is not the timeline's.
                    let (media, still) = self.slot_media(i, self.t);
                    o.insert("time".into(), ((media * 1000.0).round() / 1000.0).into());
                    let waits = match &cut {
                        Some(c) => c.waits(i, self.t),
                        None => i == 0 && still && self.beat_sync().is_some() && self.t < self.total(),
                    };
                    if waits {
                        o.insert("waiting".into(), true.into());
                    }
                }
                v
            })
            .collect();
        let infos = [self.slots[0].info(), self.slots[1].info()];
        let comments = comments_json(&data, infos, self.tr().layer_n);
        let item = self.current_item().map(|i| json!({ "id": i.id, "name": i.name, "status": i.status.name() }));
        json!({
            "app": "DuoPlayer",
            "version": crate::update::VERSION,
            "mode": match self.mode { ViewMode::SideBySide => "side_by_side", ViewMode::Overlay => "overlay", ViewMode::Single => "single" },
            "single": SLOT_NAMES[self.single],
            "playing": self.playing,
            "time": self.t,
            "project": self.project.path.as_ref().map(|p| p.display().to_string()),
            "folder": self.library.ws.as_ref().map(|w| w.folder.display().to_string()),
            "item": item,
            "videos": videos,
            "versions": versions_json(&data),
            "comments": comments,
            "beat_sync": self.beats.sync,
            "beat_sync_active": self.beat_sync().is_some(),
            "compare": self.compare_json(),
            "export": self.export_json(),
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
                let t = self.clock(i).t_of(media);
                self.set_t(t);
            }
            Command::Play(on) => {
                if on != self.playing {
                    self.toggle_play();
                }
            }
            Command::AddComment(c, reply) => {
                let current = self.library.ws.as_ref().and_then(|w| w.current);
                let r = match c.item {
                    Some(id) if Some(id) != current => self.add_item_comment(id, c),
                    _ => self.add_agent_comment(c),
                };
                let _ = reply.send(r);
            }
            Command::Delete { id, item, reply } => {
                let current = self.library.ws.as_ref().and_then(|w| w.current);
                if let Some(item) = item.filter(|&i| Some(i) != current) {
                    let data = self.library.ws.as_mut().and_then(|w| w.get_mut(item)).and_then(|i| i.data.as_mut());
                    let found = data.is_some_and(|d| {
                        let n = d.layers.len();
                        d.layers.retain(|l| l.id != id);
                        let pooled = d.versions.iter_mut().any(|v| {
                            let n = v.layers.len();
                            v.layers.retain(|l| l.id != id);
                            v.layers.len() != n
                        });
                        d.layers.len() != n || pooled
                    });
                    let _ = reply.send(found);
                    return;
                }
                let found = self.layers.list.iter().any(|l| l.id == id);
                if found {
                    self.layers.checkpoint();
                    self.layers.list.retain(|l| l.id != id);
                    if self.layers.active == Some(id) {
                        self.layers.active = None;
                    }
                }
                let pooled = self.versions.iter_mut().any(|v| {
                    let n = v.layers.len();
                    v.layers.retain(|l| l.id != id);
                    v.layers.len() != n
                });
                let _ = reply.send(found || pooled);
            }
            Command::OpenFolder(p) => self.request(After::OpenFolder(p), ctx),
            Command::SelectItem(id, reply) => {
                let found = self.library.ws.as_ref().is_some_and(|w| w.get(id).is_some());
                if found {
                    self.select_item(id, ctx);
                }
                let _ = reply.send(found);
            }
            Command::SetStatus(id, status, reply) => {
                let found = self.library.ws.as_ref().is_some_and(|w| w.get(id).is_some());
                self.set_status(id, status);
                let _ = reply.send(found);
            }
            Command::AddItem { videos, name, author, open, reply } => {
                let Some(ws) = &mut self.library.ws else {
                    let _ = reply.send(Err("no review folder is open: POST /v1/open {\"folder\": PATH} first".into()));
                    return;
                };
                let id = ws.add(&videos, name, &author);
                if open {
                    self.select_item(id, ctx);
                }
                let _ = reply.send(Ok(id));
            }
            Command::Resolve { id, item, state, note, author, reply } => {
                let _ = reply.send(self.resolve_comment(id, item, state, note, author));
            }
            Command::AddVersion { item, video, author, reply } => {
                let current = self.library.ws.as_ref().and_then(|w| w.current);
                let r = match (item, &mut self.library.ws) {
                    (Some(id), Some(ws)) if Some(id) != current => match ws.get(id) {
                        None => Err("no such item".into()),
                        Some(i) if i.data.is_none() => Err("that item is a project file: open it first (POST /v1/items/ID/open)".into()),
                        Some(_) => ws.add_version(id, &video, &author).ok_or_else(|| "could not add it".to_owned()),
                    },
                    (Some(_), None) => Err("no review folder is open".into()),
                    _ => Ok(self.version_arrived(MediaSource::File(video), &author, ctx)),
                };
                let _ = reply.send(r);
            }
            Command::ShowVersions { item, a, b, reply } => {
                let current = self.library.ws.as_ref().and_then(|w| w.current);
                let r = if item.is_some_and(|i| Some(i) != current) {
                    Err("that clip is not on screen: POST /v1/items/ID/open first".into())
                } else {
                    let find = |l: &Option<String>| -> Result<Option<u64>, String> {
                        let Some(l) = l else { return Ok(None) };
                        self.versions
                            .iter()
                            .find(|v| v.label.eq_ignore_ascii_case(l.trim()) || l.trim().parse::<u64>().is_ok_and(|n| n == v.id))
                            .map(|v| Some(v.id))
                            .ok_or_else(|| format!("no version {l:?}: see \"versions\" in GET /v1/comments"))
                    };
                    match (find(&a), find(&b)) {
                        (Ok(ia), Ok(ib)) => {
                            let want = [ia.or(self.shown[0]), ib.or(self.shown[1])];
                            self.show_versions(want, ctx);
                            Ok(())
                        }
                        (Err(e), _) | (_, Err(e)) => Err(e),
                    }
                };
                let _ = reply.send(r);
            }
            Command::ImportBeats { item, beats: new, replace, reply } => {
                let r = self.beats_of(item).map(|list| {
                    let m = beats::merge(list, new, replace);
                    json!({ "ok": true, "added": m.added, "updated": m.updated, "removed": m.removed, "total": list.len() })
                });
                let _ = reply.send(r);
            }
            Command::SetBeat { item, id, a, b, state, note, author, reply } => {
                let r = self.beats_of(item).and_then(|list| {
                    let beat = list.iter_mut().find(|x| x.is(&id)).ok_or_else(|| format!("no beat {id:?}: see GET /v1/beats"))?;
                    if let Some(a) = a {
                        beat.a = Some(a);
                    }
                    if let Some(b) = b {
                        beat.b = b;
                    }
                    if let Some(s) = state {
                        beat.state = s;
                    }
                    if let Some(n) = note {
                        beat.note = n;
                    }
                    if state.is_some() || !beat.note.is_empty() {
                        beat.author = author;
                    }
                    Ok(beat.clone())
                });
                let _ = reply.send(r);
            }
            Command::SeekBeat { id, video, reply } => {
                let r = match beats::find(&self.beats.list, &id) {
                    Some(i) => {
                        match video {
                            Some(_) => self.go_to_beat(i, video),
                            None => self.show_beat(i),
                        }
                        Ok(())
                    }
                    None => Err(format!("no beat {id:?} in the clip on screen: see GET /v1/beats")),
                };
                let _ = reply.send(r);
            }
            Command::BeatSync(on, reply) => {
                self.beats.sync = on.unwrap_or(!self.beats.sync);
                let _ = reply.send(self.beats.sync);
            }
            Command::Compare(body, reply) => {
                let _ = reply.send(self.api_compare(&body));
            }
            Command::Export(body, reply) => {
                let _ = reply.send(self.api_export(&body));
            }
        }
        ctx.request_repaint();
    }

    /// The comparison beat by beat, as the API shows it.
    fn compare_json(&self) -> Value {
        let s = &self.beats.compare;
        let mut v = json!({
            "on": s.on,
            "gaps": s.gaps.name(),
            "cap": s.cap,
            "problems": s.problems,
            "beats": s.beats,
            "beat": s.solo,
        });
        let Some(cut) = self.compare_cut() else {
            v["active"] = false.into();
            if s.on {
                v["why"] = if self.mode == ViewMode::Single { "the single view shows one video" } else { "no beat to compare: beats need their frames on A, and both videos must be open" }.into();
            }
            return v;
        };
        let id = |i: Option<usize>| i.and_then(|i| self.beats.list.get(i)).map(|b| b.id.clone());
        let k = cut.at(self.t);
        let p = &cut.pieces[k];
        let r3 = |x: f64| (x * 1000.0).round() / 1000.0;
        let waiting: Vec<&str> = [0, 1].into_iter().filter(|&i| cut.waits(i, self.t)).map(|i| SLOT_NAMES[i]).collect();
        v["active"] = true.into();
        if cut.no_problems {
            v["no_problems"] = true.into();
            v["note"] = "no beat is lost or broken: all are shown".into();
        }
        v["length"] = r3(cut.total()).into();
        v["shown"] = cut.pieces.iter().filter_map(|p| id(p.beat)).collect::<Vec<_>>().into();
        v["piece"] = json!({
            "index": k,
            "of": cut.pieces.len(),
            "beat": id(p.beat),
            "kind": if p.beat.is_some() { "beat" } else { "gap" },
            "expected_on_b": p.expected,
            "start": r3(p.t0),
            "length": r3(p.dur),
            "a": p.range[0].map(r3),
            "b": p.range[1].map(r3),
            "speed": p.speed.map(|x| (x * 100.0).round() / 100.0),
            "waiting": waiting,
        });
        v
    }

    /// Changes the comparison as `POST /v1/compare` asks.
    fn api_compare(&mut self, b: &Value) -> Result<Value, String> {
        let mut s = self.beats.compare.clone();
        let known = |id: &str| crate::beats::find(&self.beats.list, id).map(|i| self.beats.list[i].id.clone()).ok_or(format!("no beat {id:?}: see GET /v1/beats"));
        if let Some(g) = b.get("gaps").filter(|v| !v.is_null()) {
            s.gaps = g.as_str().and_then(Gaps::parse).ok_or("gaps: fit, cut or keep")?;
        }
        if let Some(c) = b.get("cap").filter(|v| !v.is_null()) {
            s.cap = c.as_f64().filter(|c| (1.0..=16.0).contains(c)).ok_or("cap: how much faster B may play, 1 to 16 (2, 4, 8)")?;
        }
        if let Some(p) = b.get("problems").filter(|v| !v.is_null()) {
            s.problems = p.as_bool().ok_or("problems: true or false")?;
            s.solo = None;
        }
        match b.get("beats") {
            None => {}
            Some(Value::Null) => s.beats.clear(),
            Some(Value::Array(a)) => {
                s.beats = a.iter().map(|v| v.as_str().ok_or("beats: a list of beat ids".to_owned()).and_then(known)).collect::<Result<_, _>>()?;
                s.solo = None;
            }
            Some(Value::String(t)) => {
                s.beats = t.split(',').map(str::trim).filter(|t| !t.is_empty()).map(known).collect::<Result<_, _>>()?;
                s.solo = None;
            }
            Some(_) => return Err("beats: a list of beat ids".into()),
        }
        let solo = match b.get("beat") {
            Some(Value::String(id)) if !id.trim().is_empty() => Some(known(id)?),
            Some(Value::String(_) | Value::Null) => {
                s.solo = None;
                None
            }
            Some(_) => return Err("beat: a beat id".into()),
            None => None,
        };
        s.on = match b.get("on") {
            None | Some(Value::Null) => true,
            Some(v) => v.as_bool().ok_or("on: true or false")?,
        };
        if !s.on {
            s.solo = None;
        }
        match solo.filter(|_| s.on) {
            Some(id) => {
                let i = crate::beats::find(&self.beats.list, &id).unwrap_or(0);
                self.beats.compare = s;
                self.compare_beat(i);
            }
            None => self.set_compare(Some(s)),
        }
        Ok(self.compare_json())
    }

    /// The beats of the clip on screen, or of clip `item` of the review folder.
    fn beats_of(&mut self, item: Option<u64>) -> Result<&mut Vec<Beat>, String> {
        let current = self.library.ws.as_ref().and_then(|w| w.current);
        match item.filter(|&i| Some(i) != current) {
            None => Ok(&mut self.beats.list),
            Some(item) => {
                let ws = self.library.ws.as_mut().ok_or("no review folder is open")?;
                let it = ws.get_mut(item).ok_or("no such item")?;
                let data = it.data.as_mut().ok_or("that item is a project file: open it first (POST /v1/items/ID/open)")?;
                Ok(&mut data.beats)
            }
        }
    }

    /// The id of the beat a comment names, as the clip has it.
    fn comment_beat(list: &[Beat], c: &NewComment) -> Result<String, String> {
        match &c.beat {
            None => Ok(String::new()),
            Some(id) => list.iter().find(|b| b.is(id)).map(|b| b.id.clone()).ok_or_else(|| format!("no beat {id:?}: see GET /v1/beats")),
        }
    }

    /// A comment on a clip of the review folder that is not on screen.
    fn add_item_comment(&mut self, item: u64, mut c: NewComment) -> Result<u64, String> {
        let slot = match c.video.trim().to_ascii_uppercase().as_str() {
            "A" => 0,
            "B" => 1,
            _ => return Err("video must be A or B".into()),
        };
        let Some(ws) = &self.library.ws else { return Err("no review folder is open".into()) };
        let Some(it) = ws.get(item) else { return Err("no such item".into()) };
        let Some(data) = &it.data else { return Err("that item is a project file: open it first (POST /v1/items/ID/open)".into()) };
        if data.slots[slot].is_none() {
            return Err("that item has no such video".into());
        }
        let next_id = data.all_layers().map(|l| l.id).max().unwrap_or(0) + 1;
        let beat = Self::comment_beat(&data.beats, &c)?;
        c.frames = c.frames.or(c.frame.map(|f| [f, f])).or(Some([0, 0]));
        let (marks, name, author) = self.agent_marks(&c)?;
        let [mut from, mut to] = c.frames.unwrap();
        if from > to {
            std::mem::swap(&mut from, &mut to);
        }
        let layer = Layer { name, marks, author, beat, ..Layer::new(next_id, slot, from.max(0), to.max(0)) };
        let it = self.library.ws.as_mut().and_then(|w| w.get_mut(item)).unwrap();
        it.data.as_mut().unwrap().layers.push(layer);
        Ok(next_id)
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
        let (marks, name, author) = self.agent_marks(&c)?;
        let beat = Self::comment_beat(&self.beats.list, &c)?;
        self.layers.checkpoint();
        let id = self.layers.next_id;
        self.layers.next_id += 1;
        self.layers.list.push(Layer { name, marks, author, beat, ..Layer::new(id, slot, from, to) });
        Ok(id)
    }

    /// Sets the state of a comment and/or answers it: on screen, on a version not on screen,
    /// or on a clip of the review folder that is not on screen.
    fn resolve_comment(&mut self, id: u64, item: Option<u64>, state: Option<State>, note: Option<String>, author: String) -> Result<(), String> {
        let change = |l: &mut Layer| {
            if let Some(s) = state {
                l.set_state(s);
            }
            if let Some(n) = &note {
                l.replies.push(Reply { author: author.clone(), text: n.clone() });
            }
        };
        let current = self.library.ws.as_ref().and_then(|w| w.current);
        if let Some(item) = item.filter(|&i| Some(i) != current) {
            let ws = self.library.ws.as_mut().ok_or("no review folder is open")?;
            let it = ws.get_mut(item).ok_or("no such item")?;
            let data = it.data.as_mut().ok_or("that item is a project file: open it first (POST /v1/items/ID/open)")?;
            let l = data.layers.iter_mut().chain(data.versions.iter_mut().flat_map(|v| v.layers.iter_mut())).find(|l| l.id == id).ok_or("no such comment")?;
            change(l);
            return Ok(());
        }
        if self.layers.list.iter().any(|l| l.id == id) {
            self.layers.checkpoint();
        }
        let l = self.layers.list.iter_mut().chain(self.versions.iter_mut().flat_map(|v| v.layers.iter_mut())).find(|l| l.id == id).ok_or("no such comment")?;
        change(l);
        Ok(())
    }

    /// The shapes, name and author of a comment an agent adds.
    fn agent_marks(&self, c: &NewComment) -> Result<(Vec<Mark>, String, String), String> {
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
        let author = c.author.clone().filter(|a| !a.trim().is_empty()).unwrap_or_else(|| "agent".into());
        Ok((marks, name, author))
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
        if let Some(w) = &self.library.ws {
            return vec![w.folder.clone().into_os_string()];
        }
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
