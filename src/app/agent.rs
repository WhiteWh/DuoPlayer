//! The app's side of the local API (see `crate::api`): publishes the videos and comments,
//! carries out what agents ask.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use eframe::egui;
use serde_json::{Value, json};

use super::{After, App, is_project};
use crate::theme::SLOT_NAMES;
use crate::api::{Command, NewComment, NewMark, SharedFolder, SharedItem, comments_json, source_json, versions_json};
use crate::beats::{self, Beat};
use crate::compare::Gaps;
use crate::i18n::{Tr, fill};
use crate::zerus::Outcome;
use crate::workspace::{self, Agent, Hand, Handoff, Item, Status, Update};
use crate::decoder::MediaSource;
use crate::export::Input;
use crate::layers::{Layer, Mark, Reply, State, Tool};
use crate::project::{ProjectData, ViewMode};

/// Colour of an agent's comments unless it picks one: cyan, unlike the user's red.
const AGENT_COLOR: [u8; 4] = [90, 200, 250, 255];
const REFRESH: Duration = Duration::from_millis(100);

#[derive(Clone, PartialEq)]
struct SeenItem {
    id: u64,
    status: Status,
    comments: (usize, usize),
    hidden: bool,
    agent: Option<Agent>,
    handoff: Option<Handoff>,
    update: Option<Update>,
}

/// How a message to an agent's session went.
struct Delivery {
    folder: PathBuf,
    item: u64,
    /// When it was handed over.
    at: u64,
    /// The comments it told about, and what they said.
    comments: Vec<(u64, u32)>,
    outcome: Outcome,
}

/// What makes the comments' revision go up.
#[derive(Clone, PartialEq, Default)]
pub struct Seen {
    layers: Vec<Layer>,
    versions: Vec<crate::project::Version>,
    videos: [(Option<MediaSource>, bool, u64); 2],
    /// The review folder: which clip is on screen, and each one's status and comments.
    items: Option<(Option<u64>, Option<Agent>, Vec<SeenItem>)>,
    beats: (Vec<Beat>, bool),
}

#[derive(Default)]
pub struct AgentState {
    pub api: Option<crate::api::Api>,
    seen: Option<Seen>,
    published: Option<Instant>,
    /// When the user last sent the comments, to show it.
    pub sent_at: Option<Instant>,
    /// Tell the agents that wait, once what was handed over is published.
    announce: bool,
    /// Messages on their way to agents' sessions.
    deliveries: Option<(Sender<Delivery>, Receiver<Delivery>)>,
}

/// The longest a comment's text gets in a message to a session, and the most comments in one.
const MSG_TEXT: usize = 400;
const MSG_COMMENTS: usize = 30;

/// The comments to fix in a clip, each with the version (or video) it is on.
fn open_comments(data: &ProjectData) -> Vec<(&Layer, &str)> {
    let on_screen = data.layers.iter().map(|l| (l, data.shown_label(l.slot.min(1)).unwrap_or(SLOT_NAMES[l.slot.min(1)])));
    let pooled = data.versions.iter().filter(|v| v.video.is_some()).flat_map(|v| v.layers.iter().map(move |l| (l, v.label.as_str())));
    on_screen.chain(pooled).filter(|(l, _)| l.state.is_open()).collect()
}

/// What a session is told about a clip handed over: where it is and the new comments (all the
/// open ones when none is new); and which comments those are.
fn handoff_message(tr: &Tr, folder: &std::path::Path, id: u64, name: &str, data: &ProjectData) -> (String, Vec<(u64, u32)>) {
    let newest = data.versions.last().map(|v| v.label.as_str());
    let mut out = fill(tr.msg_head, &[&name, &folder.display(), &id, &newest.map(|l| fill(tr.msg_version, &[&l])).unwrap_or_default()]);
    let shown: Vec<String> = (0..2)
        .filter_map(|i| {
            let s = data.slots[i].as_ref()?;
            Some(format!("{} = {}", SLOT_NAMES[i], data.shown_label(i).map_or_else(|| s.name.clone(), |l| format!("{l} ({})", s.name))))
        })
        .collect();
    if !shown.is_empty() {
        out.push('\n');
        out.push_str(&fill(tr.msg_shown, &[&shown.join(", ")]));
    }
    let open = open_comments(data);
    let any_new = open.iter().any(|(l, _)| l.is_news());
    let (told, known): (Vec<_>, Vec<_>) = open.into_iter().partition(|(l, _)| !any_new || l.is_news());
    out.push_str("\n\n");
    out.push_str(&match (told.is_empty(), any_new) {
        (true, _) => tr.msg_no_comments.to_owned(),
        (_, true) => fill(tr.msg_new_comments, &[&told.len()]),
        _ => fill(tr.msg_comments, &[&told.len()]),
    });
    // One line each, whatever is in the text.
    let line = |t: &str| {
        let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
        if t.chars().count() > MSG_TEXT { t.chars().take(MSG_TEXT).collect::<String>() + "…" } else { t }
    };
    for (l, video) in told.iter().take(MSG_COMMENTS) {
        let texts: Vec<&str> = l.marks.iter().filter(|m| m.tool == Tool::Text).map(|m| m.text.as_str()).collect();
        let drawn = l.marks.iter().any(|m| m.tool != Tool::Text && m.basis.is_none());
        let mut t = line(&texts.join(" / "));
        if t.is_empty() {
            // The name the person gave it says what it is about.
            t = line(&l.name);
        }
        for r in &l.replies {
            let who = if r.author.is_empty() { tr.you_user } else { r.author.as_str() };
            t.push_str(&format!(" | {who}: {}", line(&r.text)));
        }
        if !l.author.is_empty() {
            t = format!("{} — {t}", l.author);
        }
        if drawn {
            t = format!("{t} {}", if texts.is_empty() { tr.msg_drawing } else { tr.msg_and_drawing });
        }
        for b in l.marks.iter().filter_map(|m| m.basis.as_ref()) {
            let [x, y] = b.at.map(|v| (v * 100.0).round());
            t = format!("{t} | {}", fill(tr.msg_basis, &[&x, &y, &b.system.name(), &b.axis_names(tr.basis_axis_words), &b.facing(tr.basis_words)]));
        }
        // Made on an older version: said, or it is taken for one about the newest.
        let on = match newest {
            Some(n) if n != *video => fill(tr.msg_old, &[video, &n]),
            _ => (*video).to_owned(),
        };
        out.push('\n');
        out.push_str(&fill(tr.msg_comment, &[&l.id, &on, &l.frames(), &t.trim()]));
    }
    if told.len() > MSG_COMMENTS {
        out.push('\n');
        out.push_str(&fill(tr.msg_more, &[&(told.len() - MSG_COMMENTS), &id]));
    }
    if !known.is_empty() {
        out.push('\n');
        out.push_str(&fill(tr.msg_known, &[&known.iter().map(|(l, _)| format!("#{}", l.id)).collect::<Vec<_>>().join(", ")]));
    }
    out.push_str("\n\n");
    // Where the tool is: the session may never have used it.
    if let Some(duo) = std::env::current_exe().ok().map(|e| e.with_file_name(crate::update::CLI_ASSET)).filter(|p| p.is_file()) {
        out.push_str(&format!("duo: \"{}\"\n", duo.display()));
    }
    out.push_str(&fill(tr.msg_steps, &[&id, &id, &id, &id]));
    (out, told.iter().map(|(l, _)| (l.id, l.says())).collect())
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
        self.poll_deliveries();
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
            items: self.library.ws.as_ref().map(|w| {
                let item = |i: &Item| SeenItem {
                    id: i.id,
                    status: i.status,
                    comments: i.comments(),
                    hidden: i.hidden,
                    agent: i.agent.clone(),
                    handoff: i.handoff.clone(),
                    update: i.update.clone(),
                };
                (w.current, w.agent.clone(), w.items.iter().map(item).collect())
            }),
            beats: (self.beats.list.clone(), self.beats.sync),
        };
        let changed = self.agent.seen.as_ref() != Some(&seen);
        let due = self.agent.published.is_none_or(|t| t.elapsed() >= REFRESH);
        if !changed && !due && !self.agent.announce {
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
                agent: w.agent.clone(),
                items: w
                    .shown()
                    .map(|i| SharedItem {
                        id: i.id,
                        name: i.name.clone(),
                        status: i.status,
                        added_by: i.added_by.clone(),
                        agent: w.agent_of(i).cloned(),
                        handoff: i.handoff.clone(),
                        update: i.update.clone(),
                        project: w.project_path(i),
                        data: i.data.clone(),
                        sources: w.sources(i),
                    })
                    .collect(),
            })
        });
        let layer_n = self.tr().layer_n;
        let announce = std::mem::take(&mut self.agent.announce);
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
            if announce {
                s.handoff += 1;
            }
        });
        if changed {
            self.agent.seen = Some(seen);
        }
        self.agent.published = Some(Instant::now());
    }

    /// The user hands the comments to the agent: those of the clip on screen in a review folder.
    pub(super) fn send_to_agent(&mut self, ctx: &egui::Context) {
        if self.agent.api.is_none() {
            return;
        }
        match self.current_item().map(|i| i.id) {
            Some(id) => self.hand_off(id, ctx),
            None => {
                self.agent.announce = true;
                self.agent.sent_at = Some(Instant::now());
            }
        }
    }

    /// The user hands a clip of the review folder to the agent that fixes it. It is noted in
    /// the folder's file, told to the agents that wait, and sent to the agent's session. Only
    /// ever done by the user: agents must not send each other messages in their name.
    pub(super) fn hand_off(&mut self, id: u64, ctx: &egui::Context) {
        // A comment still being typed goes too.
        self.commit_text();
        self.store_item();
        let tr = self.tr();
        let on_screen = self.library.ws.as_ref().is_some_and(|w| w.current == Some(id)) && !self.in_review_item();
        let live = on_screen.then(|| self.project_data());
        let Some(ws) = &mut self.library.ws else { return };
        let Some(item) = ws.get(id) else { return };
        let session = ws.agent_of(item).map(|a| a.session.clone()).filter(|s| crate::zerus::is_session(s));
        let at = workspace::now();
        let data = live.or_else(|| item.data.clone()).or_else(|| crate::project::load(&ws.project_path(item)?).ok().map(|l| l.data));
        let empty = || ProjectData::new(ViewMode::Single, 0.5, true, [None, None], Vec::new());
        let (text, comments) = handoff_message(tr, &ws.folder, id, &item.name, &data.unwrap_or_else(empty));
        // With no session to send to, the agent reads the comments itself.
        let told = if session.is_none() { comments.clone() } else { Vec::new() };
        if let Some(session) = session {
            let tx = self.agent.deliveries.get_or_insert_with(channel).0.clone();
            let (folder, ctx) = (ws.folder.clone(), ctx.clone());
            std::thread::spawn(move || {
                let outcome = crate::zerus::send(&session, &text);
                let _ = tx.send(Delivery { folder, item: id, at, comments, outcome });
                ctx.request_repaint();
            });
        }
        let Some(item) = ws.get_mut(id) else { return };
        item.handoff = Some(Handoff { at, ..Default::default() });
        item.update = None;
        self.library.looked = self.library.looked.take().filter(|(i, _)| *i != id);
        self.mark_told(id, &told);
        self.agent.announce = true;
        self.agent.sent_at = Some(Instant::now());
    }

    /// Notes which comments of a clip its agent was told about, and what they said.
    fn mark_told(&mut self, item: u64, comments: &[(u64, u32)]) {
        let mark = |l: &mut Layer| {
            if let Some((_, says)) = comments.iter().find(|(id, _)| *id == l.id) {
                l.sent = *says;
            }
        };
        let Some(ws) = &mut self.library.ws else { return };
        if ws.current == Some(item) {
            self.layers.list.iter_mut().for_each(mark);
            self.versions.iter_mut().flat_map(|v| v.layers.iter_mut()).for_each(mark);
        } else if let Some(d) = ws.get_mut(item).and_then(|i| i.data.as_mut()) {
            d.layers.iter_mut().for_each(mark);
            d.versions.iter_mut().flat_map(|v| v.layers.iter_mut()).for_each(mark);
        }
    }

    /// Notes how the messages to sessions went.
    fn poll_deliveries(&mut self) {
        let Some((_, rx)) = &self.agent.deliveries else { return };
        for d in rx.try_iter().collect::<Vec<_>>() {
            if self.library.ws.as_ref().is_none_or(|w| w.folder != d.folder) {
                continue;
            }
            if d.outcome == Outcome::Delivered {
                self.mark_told(d.item, &d.comments);
            }
            let ws = self.library.ws.as_mut().unwrap();
            // Taken or updated meanwhile, or handed over once more: that is what counts now.
            let Some(h) = ws.get_mut(d.item).and_then(|i| i.handoff.as_mut()).filter(|h| h.at == d.at && h.state == Hand::Sent) else { continue };
            match d.outcome {
                Outcome::Delivered => h.state = Hand::Delivered,
                Outcome::Unconfirmed(e) => {
                    h.state = Hand::Unconfirmed;
                    h.error = e.chars().take(300).collect();
                }
                Outcome::Failed(e) => h.error = e.chars().take(300).collect(),
            }
        }
    }

    /// Notes what an agent changed in clip `item`, or in the one on screen.
    fn agent_updated(&mut self, item: Option<u64>, by: &str, change: impl FnOnce(&mut Update)) {
        let Some(ws) = &mut self.library.ws else { return };
        if let Some(i) = item.or(ws.current).and_then(|id| ws.get_mut(id)) {
            i.updated(by, change);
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
                let (item, by) = (c.item, c.author.clone().unwrap_or_default());
                let r = match c.item {
                    Some(id) if Some(id) != current => self.add_item_comment(id, c),
                    _ => self.add_agent_comment(c),
                };
                if r.is_ok() {
                    self.agent_updated(item, &by, |u| u.comments += 1);
                }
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
                    // An agent shows it: whether the person has looked at the update is not known.
                    let update = self.library.ws.as_ref().and_then(|w| w.get(id)).and_then(|i| i.update.clone());
                    self.select_item(id, ctx);
                    if let (Some(u), Some(i)) = (update, self.library.ws.as_mut().and_then(|w| w.get_mut(id))) {
                        i.update = Some(u);
                    }
                }
                let _ = reply.send(found);
            }
            Command::SetItem { id, status, agent, taken, reply } => {
                let item = self.library.ws.as_mut().and_then(|w| w.get_mut(id));
                let found = item.is_some();
                if let Some(i) = item {
                    if let Some(s) = status {
                        i.status = s;
                    }
                    if let Some(a) = agent {
                        i.agent = a;
                    }
                    if let Some(by) = taken {
                        let h = i.handoff.get_or_insert_with(|| Handoff { at: workspace::now(), ..Default::default() });
                        h.state = Hand::Taken;
                        h.by = by;
                        h.error.clear();
                    }
                }
                let _ = reply.send(found);
            }
            Command::FolderAgent(agent, reply) => {
                let ws = self.library.ws.as_mut();
                let _ = reply.send(ws.is_some());
                if let Some(ws) = ws {
                    ws.agent = agent;
                }
            }
            Command::Delivered(ids) => {
                for id in ids {
                    if let Some(h) = self.library.ws.as_mut().and_then(|w| w.get_mut(id)).and_then(|i| i.handoff.as_mut()).filter(|h| h.state == Hand::Sent) {
                        h.state = Hand::Delivered;
                        h.error.clear();
                    }
                }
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
                let by = author.clone();
                let r = self.resolve_comment(id, item, state, note, author);
                match (&r, state) {
                    (Ok(()), Some(State::Fixed)) => self.agent_updated(item, &by, |u| u.fixed += 1),
                    (Ok(()), None) => self.agent_updated(item, &by, |u| u.replies += 1),
                    _ => {}
                }
                let _ = reply.send(r);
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
            marks.push(Mark { tool: Tool::Text, points: vec![[at[0].clamp(0.0, 0.98), at[1].clamp(0.0, 0.98)]], color, width: size, text: text.to_owned(), basis: None });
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
        Ok(Mark { tool, points, color, width, text, basis: None })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_message_names_the_clip_and_its_open_comments() {
        let mark = |tool, text: &str| Mark { tool, points: vec![[0.1, 0.1], [0.2, 0.2]], color: [255; 4], width: 0.01, text: text.into(), basis: None };
        let basis = Mark::of_basis(crate::basis::Basis::new([0.25, 0.5], crate::basis::System::Unreal), 0.01);
        let open = Layer { name: "Layer".into(), marks: vec![mark(Tool::Text, "the hammer\ngoes into the ground"), mark(Tool::Arrow, "")], ..Layer::new(7, 0, 226, 239) };
        let drawn = Layer { name: "Pose".into(), marks: vec![mark(Tool::Pen, ""), basis], replies: vec![Reply { author: String::new(), text: "still broken".into() }], ..Layer::new(8, 0, 49, 57) };
        let mut fixed = Layer::new(9, 0, 1, 2);
        fixed.set_state(State::Fixed);
        let data = ProjectData::new(ViewMode::Single, 0.5, true, [None, None], vec![open, drawn, fixed]);
        let folder = std::path::Path::new("D:/clips");
        let (m, told) = handoff_message(crate::i18n::Lang::En.tr(), folder, 3, "axe", &data);
        assert_eq!(told.iter().map(|t| t.0).collect::<Vec<_>>(), [7, 8]);
        assert!(m.contains("“axe”") && m.contains("D:/clips; clip id: 3."), "{m}");
        assert!(m.contains("New comments (2):"), "{m}");
        assert!(m.contains("#7 [A, frames: 226–239] the hammer goes into the ground (+ a drawing)"), "{m}");
        assert!(m.contains("#8 [A, frames: 49–57] Pose | the person: still broken (a drawing, see the frame) | 3D basis at 25%, 50% of the frame"), "{m}");
        assert!(m.contains("Unreal axes (X forward, Y right, Z up). On the picture: X right 0.80, to the viewer 0.55"), "{m}");
        assert!(!m.contains("#9") && m.contains("duo take 3") && m.contains("--item 3 --note"), "{m}");
        assert!(!m.contains("{}"), "{m}");
        // Every template has a place for each value, in both languages.
        let (ru, _) = handoff_message(crate::i18n::Lang::Ru.tr(), folder, 3, "axe", &data);
        assert!(!ru.contains("{}") && ru.contains("duo take 3") && ru.contains("кадры: 226–239"), "{ru}");

        // Again: only what is new since; all of it when nothing is.
        let mut data = data;
        data.layers[0].sent = data.layers[0].says();
        let (m, told) = handoff_message(crate::i18n::Lang::En.tr(), folder, 3, "axe", &data);
        assert_eq!(told.len(), 1);
        assert!(m.contains("New comments (1):") && m.contains("still open: #7") && !m.contains("#7 ["), "{m}");
        data.layers[1].sent = data.layers[1].says();
        let (m, told) = handoff_message(crate::i18n::Lang::En.tr(), folder, 3, "axe", &data);
        assert!(told.len() == 2 && m.contains("Comments to fix (2):"), "{m}");
        // Comments on an older version are said to be.
        let video = |n: &str| crate::project::linked_slot(&folder.join(n), folder);
        let mut data = ProjectData::new(ViewMode::Single, 0.5, true, [Some(video("axe_v1.mp4")), None], vec![Layer::new(7, 0, 1, 2)]);
        data.add_version(video("axe_v2.mp4"), "");
        data.add_version(video("axe_v3.mp4"), "");
        let (m, _) = handoff_message(crate::i18n::Lang::En.tr(), folder, 3, "axe", &data);
        assert!(m.contains("A = v2 (axe_v2.mp4), B = v3 (axe_v3.mp4)") && m.contains("#7 [on v1, there is a newer v3, frames: 1–2]"), "{m}");
    }
}
