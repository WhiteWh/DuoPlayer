//! Local API for AI agents and scripts: a small HTTP server on 127.0.0.1.
//!
//! An agent reads the user's comments (layers: drawings and text on frame ranges of a video),
//! renders frames with them as PNG, waits for the user to hand comments over, adds comments of
//! its own, and opens or reloads videos (after it renders a new version of an animation).
//! With a review folder open it also lists the folder's clips, reads the comments of any or
//! all of them, adds clips (pairs of videos), and moves the user between them.
//!
//! Where to connect is written to `%APPDATA%\DuoPlayer\api.json` (port and a token) while the
//! app runs. Every request carries the token (`Authorization: Bearer <token>`); requests from
//! web pages (an `Origin` header, or a Host other than the loopback address) are refused, so
//! a website cannot reach the API through the browser. The `duo` command line tool wraps it.

use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::decoder::{MediaSource, VideoInfo};
use crate::export::{Input, Overlay};
use crate::layers::{Layer, State, Tool};
use crate::project::ProjectData;
use crate::theme::SLOT_NAMES;
use crate::workspace::Status;

/// Port tried first, so that it stays the same between runs; any free one otherwise.
pub const PREFERRED_PORT: u16 = 47651;
const MAX_BODY: usize = 1 << 20;
const MAX_WAIT: f64 = 600.0;

pub fn info_file() -> Option<PathBuf> {
    if let Some(f) = std::env::var_os("DUO_API_FILE") {
        return Some(PathBuf::from(f));
    }
    let base = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(base).join("DuoPlayer").join("api.json"))
}

/// Records where DuoPlayer is, for plug-ins of other programs (Blender, ComfyUI) to find
/// duo.exe and start it: %APPDATA%\DuoPlayer\location.json. Release builds only.
pub fn write_location() {
    if cfg!(debug_assertions) {
        return;
    }
    let (Some(base), Ok(exe)) = (std::env::var_os("APPDATA"), std::env::current_exe()) else { return };
    let dir = PathBuf::from(base).join("DuoPlayer");
    let _ = std::fs::create_dir_all(&dir);
    let duo = exe.with_file_name("duo.exe");
    let info = json!({
        "app": exe.display().to_string(),
        "duo": duo.is_file().then(|| duo.display().to_string()),
        "version": crate::update::VERSION,
    });
    let _ = crate::workspace::write_atomic(&dir.join("location.json"), &serde_json::to_vec_pretty(&info).unwrap_or_default());
}

/// A comment an agent adds.
#[derive(Clone, Debug, Deserialize)]
pub struct NewComment {
    /// The clip of the review folder; default: the one on screen.
    pub item: Option<u64>,
    /// "A" or "B".
    pub video: String,
    /// First and last frame; or `frame` for one; default: the frame on screen.
    pub frames: Option<[i64; 2]>,
    pub frame: Option<i64>,
    pub name: Option<String>,
    pub author: Option<String>,
    /// A text comment: its text, top left corner (0..1 of the frame), colour, size.
    pub text: Option<String>,
    pub at: Option<[f32; 2]>,
    pub color: Option<String>,
    /// Text height or line width as a fraction of the video height.
    pub size: Option<f32>,
    /// Shapes.
    #[serde(default)]
    pub marks: Vec<NewMark>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct NewMark {
    /// pen, line, arrow, rect, ellipse, text.
    #[serde(rename = "type")]
    pub kind: String,
    /// 0..1 of the frame: the two ends or corners; every point of a pen stroke; text: top left.
    pub points: Vec<[f32; 2]>,
    pub color: Option<String>,
    pub width: Option<f32>,
    pub text: Option<String>,
}

pub enum Command {
    Open(Vec<PathBuf>),
    Reload,
    Seek { video: Option<usize>, frame: Option<i64>, time: Option<f64> },
    Play(bool),
    AddComment(NewComment, Sender<Result<u64, String>>),
    Delete { id: u64, item: Option<u64>, reply: Sender<bool> },
    OpenFolder(PathBuf),
    /// Show a clip of the review folder.
    SelectItem(u64, Sender<bool>),
    SetStatus(u64, Status, Sender<bool>),
    /// Add a clip of one or two videos to the review folder.
    AddItem { videos: Vec<PathBuf>, name: Option<String>, author: String, open: bool, reply: Sender<Result<u64, String>> },
    /// Set a comment's state and/or answer it.
    Resolve { id: u64, item: Option<u64>, state: Option<State>, note: Option<String>, author: String, reply: Sender<Result<(), String>> },
    /// Add a version of the video (of a clip of the review folder); replies with its label.
    AddVersion { item: Option<u64>, video: PathBuf, author: String, reply: Sender<Result<String, String>> },
    /// Show two versions (labels or ids) as A and B.
    ShowVersions { item: Option<u64>, a: Option<String>, b: Option<String>, reply: Sender<Result<(), String>> },
}

/// A clip of the review folder, as the API sees it.
#[derive(Clone)]
pub struct SharedItem {
    pub id: u64,
    pub name: String,
    pub status: Status,
    pub added_by: String,
    /// Its project file, when it has one (its state is there).
    pub project: Option<PathBuf>,
    pub data: Option<ProjectData>,
    pub sources: [Option<MediaSource>; 2],
}

#[derive(Clone)]
pub struct SharedFolder {
    pub path: PathBuf,
    pub current: Option<u64>,
    pub items: Vec<SharedItem>,
}

/// What the app publishes for the API.
#[derive(Default)]
pub struct Shared {
    /// Status, videos and comments (see `App::api_state`).
    pub state: Value,
    pub inputs: [Option<Input>; 2],
    /// Goes up when the comments or the videos change.
    pub revision: u64,
    /// Goes up when the user sends the comments to the agent.
    pub handoff: u64,
    pub last_request: Option<Instant>,
    /// The review folder, if one is open.
    pub folder: Option<SharedFolder>,
    /// Name of a comment that has none ("Comment {}"), in the user's language.
    pub layer_n: &'static str,
}

pub fn round(v: f32) -> f64 {
    (v as f64 * 10000.0).round() / 10000.0
}

pub fn hex(c: [u8; 4]) -> String {
    if c[3] == 255 { format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]) } else { format!("#{:02x}{:02x}{:02x}{:02x}", c[0], c[1], c[2], c[3]) }
}

pub fn tool_name(t: Tool) -> &'static str {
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

/// One comment as agents read them: `video` is A or B when it is on screen, `info` that
/// video's details when known, `version` the version it was made on.
pub fn layer_json(l: &Layer, index: usize, info: Option<&VideoInfo>, layer_n: &str, video: Option<&str>, version: Option<&str>) -> Value {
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
    let name = if l.name.is_empty() { crate::i18n::fill(layer_n, &[&(index + 1)]) } else { l.name.clone() };
    let replies: Vec<Value> = l.replies.iter().map(|r| json!({ "author": if r.author.is_empty() { "user" } else { r.author.as_str() }, "text": r.text })).collect();
    let mut v = json!({
        "id": l.id,
        "video": video,
        "name": name,
        "author": if l.author.is_empty() { "user" } else { l.author.as_str() },
        "status": l.state.name(),
        "frames": [l.from, l.to],
        "visible": l.visible,
        "text": text.join("\n"),
        "marks": marks,
    });
    if let Some(version) = version {
        v["version"] = version.into();
    }
    if !replies.is_empty() {
        v["replies"] = replies.into();
    }
    if let Some(info) = info {
        v["time"] = json!([round(info.frame_time(l.from) as f32), round(info.frame_time(l.to) as f32)]);
    }
    v
}

/// The comments of a project as agents read them: those of the videos on screen (`infos`:
/// their details where known), then those of the versions not on screen.
pub fn comments_json(data: &ProjectData, infos: [Option<&VideoInfo>; 2], layer_n: &str) -> Vec<Value> {
    let mut out: Vec<Value> = data
        .layers
        .iter()
        .enumerate()
        .map(|(index, l)| {
            let slot = l.slot.min(1);
            layer_json(l, index, infos[slot], layer_n, Some(SLOT_NAMES[slot]), data.shown_label(slot))
        })
        .collect();
    for v in data.versions.iter().filter(|v| v.video.is_some()) {
        for (index, l) in v.layers.iter().enumerate() {
            out.push(layer_json(l, index, None, layer_n, None, Some(&v.label)));
        }
    }
    out
}

/// The versions of a project, for agents.
pub fn versions_json(data: &ProjectData) -> Vec<Value> {
    data.versions
        .iter()
        .map(|v| {
            let shown = data.shown.iter().position(|s| *s == Some(v.id));
            let layers: Vec<&Layer> = match shown {
                Some(i) => data.layers.iter().filter(|l| l.slot == i).collect(),
                None => v.layers.iter().collect(),
            };
            let name = match shown {
                Some(i) => data.slots[i].as_ref().map(|s| s.name.clone()),
                None => v.video.as_ref().map(|s| s.name.clone()),
            };
            json!({
                "id": v.id,
                "label": v.label,
                "name": name,
                "author": if v.author.is_empty() { Value::Null } else { v.author.clone().into() },
                "shown": shown.map(|i| SLOT_NAMES[i]),
                "comments": layers.len(),
                "open": layers.iter().filter(|l| l.state == State::Open).count(),
            })
        })
        .collect()
}

/// Where a video is, for agents.
pub fn source_json(o: &mut serde_json::Map<String, Value>, s: &MediaSource) {
    match s {
        MediaSource::File(p) => {
            o.insert("path".into(), p.display().to_string().into());
            o.insert("missing".into(), (!p.is_file()).into());
        }
        MediaSource::Region { file, .. } => {
            o.insert("embedded_in".into(), file.display().to_string().into());
        }
    }
}

pub struct Api {
    pub shared: Arc<(Mutex<Shared>, Condvar)>,
    pub commands: Receiver<Command>,
    pub port: u16,
    token: String,
    stop: Arc<AtomicBool>,
}

fn token() -> String {
    let s = std::collections::hash_map::RandomState::new();
    let mut out = String::new();
    for i in 0..2u64 {
        let mut h = s.build_hasher();
        h.write_u64(i);
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
        h.write_u32(std::process::id());
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out
}

impl Api {
    pub fn start(ctx: &egui::Context) -> Option<Api> {
        let listener = TcpListener::bind(("127.0.0.1", PREFERRED_PORT)).or_else(|_| TcpListener::bind(("127.0.0.1", 0))).ok()?;
        let port = listener.local_addr().ok()?.port();
        let token = token();
        let shared = Arc::new((Mutex::new(Shared::default()), Condvar::new()));
        let (tx, rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let server = Server { shared: shared.clone(), commands: tx, ctx: ctx.clone(), token: token.clone(), port, infos: Default::default() };
        let stopped = stop.clone();
        std::thread::Builder::new()
            .name("api".into())
            .spawn(move || {
                for stream in listener.incoming().flatten() {
                    if stopped.load(Ordering::Relaxed) {
                        break;
                    }
                    let s = server.clone();
                    let _ = std::thread::Builder::new().name("api-request".into()).spawn(move || s.serve(stream));
                }
            })
            .ok()?;
        let api = Api { shared, commands: rx, port, token, stop };
        api.write_info();
        Some(api)
    }

    fn write_info(&self) {
        let Some(f) = info_file() else { return };
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let info = json!({
            "url": format!("http://127.0.0.1:{}", self.port),
            "port": self.port,
            "token": self.token,
            "pid": std::process::id(),
            "version": crate::update::VERSION,
        });
        let _ = std::fs::write(f, serde_json::to_vec_pretty(&info).unwrap_or_default());
    }

    pub fn with<R>(&self, f: impl FnOnce(&mut Shared) -> R) -> R {
        let (m, cv) = &*self.shared;
        let r = f(&mut m.lock().unwrap_or_else(|e| e.into_inner()));
        cv.notify_all();
        r
    }

    /// Whether an agent talked to the app lately.
    pub fn agent_active(&self) -> bool {
        let (m, _) = &*self.shared;
        m.lock().unwrap_or_else(|e| e.into_inner()).last_request.is_some_and(|t| t.elapsed() < Duration::from_secs(15 * 60))
    }
}

impl Drop for Api {
    fn drop(&mut self) {
        // Wake the server so that it sees it has to stop.
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect_timeout(&([127, 0, 0, 1], self.port).into(), Duration::from_millis(200));
        // Only if it is still ours (another instance may have started since).
        let Some(f) = info_file() else { return };
        let ours = std::fs::read(&f)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .is_some_and(|v| v["pid"].as_u64() == Some(std::process::id() as u64));
        if ours {
            let _ = std::fs::remove_file(f);
        }
    }
}

#[derive(Clone)]
struct Server {
    shared: Arc<(Mutex<Shared>, Condvar)>,
    commands: Sender<Command>,
    ctx: egui::Context,
    token: String,
    port: u16,
    /// Details of videos of clips not on screen, read once.
    infos: Arc<Mutex<HashMap<(MediaSource, Option<std::time::SystemTime>), Option<VideoInfo>>>>,
}

/// A clip's state: from its project file, or from the review folder.
fn item_view(it: &SharedItem) -> Option<(ProjectData, [Option<MediaSource>; 2])> {
    match (&it.project, &it.data) {
        (Some(p), _) => crate::project::load(p).ok().map(|l| (l.data, l.sources)),
        (None, Some(d)) => Some((d.clone(), it.sources.clone())),
        _ => None,
    }
}

struct Request {
    method: String,
    path: String,
    query: HashMap<String, String>,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

struct Response {
    status: u16,
    kind: &'static str,
    body: Vec<u8>,
}

impl Response {
    fn json(status: u16, v: &Value) -> Self {
        let mut body = serde_json::to_vec_pretty(v).unwrap_or_default();
        body.push(b'\n');
        Self { status, kind: "application/json; charset=utf-8", body }
    }

    fn error(status: u16, msg: impl Into<String>) -> Self {
        Self::json(status, &json!({ "error": msg.into() }))
    }
}

fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                    out.push(v);
                    i += 2;
                } else {
                    out.push(b'%');
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn read_request(stream: &TcpStream) -> Option<Request> {
    let mut r = BufReader::new(stream);
    let mut line = String::new();
    r.read_line(&mut line).ok()?;
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_owned();
    let target = parts.next()?.to_owned();
    let mut headers = HashMap::new();
    loop {
        let mut h = String::new();
        if r.read_line(&mut h).ok()? == 0 {
            break;
        }
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
        }
        if headers.len() > 64 {
            return None;
        }
    }
    let len: usize = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    if len > MAX_BODY {
        return None;
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body).ok()?;
    let (path, q) = target.split_once('?').unwrap_or((&target, ""));
    let query = q.split('&').filter(|p| !p.is_empty()).map(|p| p.split_once('=').unwrap_or((p, ""))).map(|(k, v)| (unescape(k), unescape(v))).collect();
    Some(Request { method, path: path.trim_end_matches('/').to_owned(), query, headers, body })
}

fn video_index(s: &str) -> Option<usize> {
    match s.trim().to_ascii_uppercase().as_str() {
        "A" | "0" => Some(0),
        "B" | "1" => Some(1),
        _ => None,
    }
}

impl Server {
    fn serve(&self, mut stream: TcpStream) {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let resp = match read_request(&stream) {
            Some(req) => self.handle(&req),
            None => Response::error(400, "bad request"),
        };
        let reason = match resp.status {
            200 => "OK",
            400 => "Bad Request",
            401 => "Unauthorized",
            403 => "Forbidden",
            404 => "Not Found",
            409 => "Conflict",
            _ => "Error",
        };
        let head = format!(
            "HTTP/1.1 {} {reason}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
            resp.status,
            resp.kind,
            resp.body.len()
        );
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.write_all(&resp.body);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.shared.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn send(&self, c: Command) {
        let _ = self.commands.send(c);
        self.ctx.request_repaint();
    }

    fn handle(&self, req: &Request) -> Response {
        // Browsers send an Origin with cross-site requests, and the name they connect to as Host.
        let host = req.headers.get("host").map(String::as_str).unwrap_or("");
        let host_ok = [format!("127.0.0.1:{}", self.port), format!("localhost:{}", self.port)].iter().any(|h| h == host);
        if req.headers.contains_key("origin") || !host_ok {
            return Response::error(403, "requests from web pages are not allowed");
        }
        let auth = req.headers.get("authorization").and_then(|v| v.strip_prefix("Bearer ")).or(req.headers.get("x-duo-token").map(String::as_str));
        if auth != Some(self.token.as_str()) {
            return Response::error(401, "missing or wrong token: see %APPDATA%\\DuoPlayer\\api.json");
        }
        self.lock().last_request = Some(Instant::now());
        let body: Value = if req.body.is_empty() { Value::Null } else { serde_json::from_slice(&req.body).unwrap_or(Value::Null) };
        let q = |k: &str| req.query.get(k).map(String::as_str);
        match (req.method.as_str(), req.path.as_str()) {
            ("GET", "" | "/v1") => Response::json(200, &endpoints()),
            ("GET", "/v1/status") => {
                let s = self.lock();
                let mut v = s.state.clone();
                if let Some(o) = v.as_object_mut() {
                    o.remove("comments");
                    o.insert("revision".into(), s.revision.into());
                    o.insert("handoff".into(), s.handoff.into());
                }
                Response::json(200, &v)
            }
            ("GET", "/v1/comments") => match q("item") {
                None => self.current_comments(),
                Some("all") => self.all_comments(),
                Some(id) => {
                    let Ok(id) = id.parse::<u64>() else { return Response::error(400, "item must be an id or all") };
                    match self.item_comments(id) {
                        Some(v) => Response::json(200, &v),
                        None => Response::error(404, "no such item"),
                    }
                }
            },
            ("GET", "/v1/items") => self.items(),
            ("POST", "/v1/items") => {
                let videos: Vec<PathBuf> = body["videos"].as_array().into_iter().flatten().filter_map(|f| f.as_str()).map(PathBuf::from).collect();
                if videos.is_empty() || videos.len() > 2 {
                    return Response::error(400, "give \"videos\": one or two video files (A, B)");
                }
                if let Some(f) = videos.iter().find(|f| !f.is_file()) {
                    return Response::error(404, format!("no such file: {}", f.display()));
                }
                let (tx, rx) = channel();
                self.send(Command::AddItem {
                    videos,
                    name: body["name"].as_str().map(str::to_owned),
                    author: body["author"].as_str().filter(|a| !a.trim().is_empty()).unwrap_or("agent").to_owned(),
                    open: body["open"].as_bool().unwrap_or(false),
                    reply: tx,
                });
                match rx.recv_timeout(Duration::from_secs(5)) {
                    Ok(Ok(id)) => Response::json(200, &json!({ "ok": true, "id": id })),
                    Ok(Err(e)) => Response::error(409, e),
                    Err(_) => Response::error(503, "the app did not answer"),
                }
            }
            ("POST", p) if p.starts_with("/v1/items/") => {
                let rest = &p["/v1/items/".len()..];
                let (id, open) = match rest.strip_suffix("/open") {
                    Some(id) => (id, true),
                    None => (rest, false),
                };
                let Ok(id) = id.parse::<u64>() else { return Response::error(400, "bad item id") };
                let (tx, rx) = channel();
                if open {
                    self.send(Command::SelectItem(id, tx));
                } else {
                    let Some(status) = body["status"].as_str().and_then(Status::parse) else {
                        return Response::error(400, "give {\"status\": \"new\" | \"seen\" | \"done\"}, or POST /v1/items/ID/open");
                    };
                    self.send(Command::SetStatus(id, status, tx));
                }
                match rx.recv_timeout(Duration::from_secs(5)) {
                    Ok(true) => Response::json(200, &json!({ "ok": true })),
                    Ok(false) => Response::error(404, "no such item (is a review folder open?)"),
                    Err(_) => Response::error(503, "the app did not answer"),
                }
            }
            ("GET", "/v1/wait") => self.wait(req),
            ("GET", "/v1/shot") => self.shot(req),
            ("POST", "/v1/open") => {
                let mut files: Vec<PathBuf> = body["files"].as_array().into_iter().flatten().filter_map(|f| f.as_str()).map(PathBuf::from).collect();
                files.extend(body["folder"].as_str().map(PathBuf::from));
                if let Some(d) = files.iter().find(|f| f.is_dir()) {
                    self.send(Command::OpenFolder(d.clone()));
                    return Response::json(200, &json!({ "ok": true }));
                }
                if files.is_empty() || files.len() > 2 {
                    return Response::error(400, "give \"files\": one or two videos, or a .duo project; or \"folder\": a folder of clips to review");
                }
                if let Some(f) = files.iter().find(|f| !f.is_file()) {
                    return Response::error(404, format!("no such file: {}", f.display()));
                }
                self.send(Command::Open(files));
                Response::json(200, &json!({ "ok": true }))
            }
            ("POST", "/v1/reload") => {
                self.send(Command::Reload);
                Response::json(200, &json!({ "ok": true }))
            }
            ("POST", "/v1/seek") => {
                let video = body["video"].as_str().and_then(video_index);
                self.send(Command::Seek { video, frame: body["frame"].as_i64(), time: body["time"].as_f64() });
                Response::json(200, &json!({ "ok": true }))
            }
            ("POST", "/v1/play") | ("POST", "/v1/pause") => {
                self.send(Command::Play(req.path.ends_with("play")));
                Response::json(200, &json!({ "ok": true }))
            }
            ("POST", "/v1/comments") => {
                let c: NewComment = match serde_json::from_slice(&req.body) {
                    Ok(c) => c,
                    Err(e) => return Response::error(400, e.to_string()),
                };
                let (tx, rx) = channel();
                self.send(Command::AddComment(c, tx));
                match rx.recv_timeout(Duration::from_secs(5)) {
                    Ok(Ok(id)) => Response::json(200, &json!({ "ok": true, "id": id })),
                    Ok(Err(e)) => Response::error(400, e),
                    Err(_) => Response::error(503, "the app did not answer"),
                }
            }
            ("POST", p) if p.starts_with("/v1/comments/") => {
                let Ok(id) = p["/v1/comments/".len()..].parse() else { return Response::error(400, "bad id") };
                let state = match body["status"].as_str() {
                    Some(s) => match State::parse(s) {
                        Some(s) => Some(s),
                        None => return Response::error(400, "status: open, fixed or accepted"),
                    },
                    None => None,
                };
                let note = body["note"].as_str().or(body["reply"].as_str()).map(str::to_owned).filter(|n| !n.trim().is_empty());
                if state.is_none() && note.is_none() {
                    return Response::error(400, "give {\"status\": \"fixed\" | \"open\" | \"accepted\"} and/or {\"note\": TEXT}");
                }
                let item = body["item"].as_u64().or_else(|| q("item").and_then(|v| v.parse().ok()));
                let author = body["author"].as_str().filter(|a| !a.trim().is_empty()).unwrap_or("agent").to_owned();
                let (tx, rx) = channel();
                self.send(Command::Resolve { id, item, state, note, author, reply: tx });
                match rx.recv_timeout(Duration::from_secs(5)) {
                    Ok(Ok(())) => Response::json(200, &json!({ "ok": true })),
                    Ok(Err(e)) => Response::error(404, e),
                    Err(_) => Response::error(503, "the app did not answer"),
                }
            }
            ("POST", "/v1/versions") => {
                let Some(video) = body["video"].as_str().map(PathBuf::from) else {
                    return Response::error(400, "give {\"video\": PATH}: the new render; and \"item\": ID for a clip not on screen");
                };
                if !video.is_file() {
                    return Response::error(404, format!("no such file: {}", video.display()));
                }
                let author = body["author"].as_str().filter(|a| !a.trim().is_empty()).unwrap_or("agent").to_owned();
                let (tx, rx) = channel();
                self.send(Command::AddVersion { item: body["item"].as_u64(), video, author, reply: tx });
                match rx.recv_timeout(Duration::from_secs(5)) {
                    Ok(Ok(label)) => Response::json(200, &json!({ "ok": true, "version": label })),
                    Ok(Err(e)) => Response::error(409, e),
                    Err(_) => Response::error(503, "the app did not answer"),
                }
            }
            ("POST", "/v1/versions/show") => {
                let label = |k: &str| match &body[k] {
                    Value::String(s) => Some(s.clone()),
                    Value::Number(n) => Some(n.to_string()),
                    _ => None,
                };
                let (a, b) = (label("a"), label("b"));
                if a.is_none() && b.is_none() {
                    return Response::error(400, "give {\"a\": \"v2\", \"b\": \"v3\"} (labels or ids)");
                }
                let (tx, rx) = channel();
                self.send(Command::ShowVersions { item: body["item"].as_u64(), a, b, reply: tx });
                match rx.recv_timeout(Duration::from_secs(5)) {
                    Ok(Ok(())) => Response::json(200, &json!({ "ok": true })),
                    Ok(Err(e)) => Response::error(409, e),
                    Err(_) => Response::error(503, "the app did not answer"),
                }
            }
            ("DELETE", p) if p.starts_with("/v1/comments/") => {
                let Ok(id) = p["/v1/comments/".len()..].parse() else { return Response::error(400, "bad id") };
                let item = q("item").and_then(|v| v.parse().ok());
                let (tx, rx) = channel();
                self.send(Command::Delete { id, item, reply: tx });
                match rx.recv_timeout(Duration::from_secs(5)) {
                    Ok(true) => Response::json(200, &json!({ "ok": true })),
                    Ok(false) => Response::error(404, "no such comment"),
                    Err(_) => Response::error(503, "the app did not answer"),
                }
            }
            _ => {
                let _ = q;
                Response::error(404, "no such endpoint: GET /v1 lists them")
            }
        }
    }

    /// Waits until the comments change (`since`: a revision) or the user sends them
    /// (`handoff`: the last handoff seen), at most `timeout` seconds.
    fn wait(&self, req: &Request) -> Response {
        let num = |k: &str| req.query.get(k).and_then(|v| v.parse::<f64>().ok());
        let timeout = Duration::from_secs_f64(num("timeout").unwrap_or(60.0).clamp(0.0, MAX_WAIT));
        let since = num("since").map(|v| v as u64);
        let handoff = num("handoff").map(|v| v as u64);
        let start = Instant::now();
        let (m, cv) = &*self.shared;
        let mut s = m.lock().unwrap_or_else(|e| e.into_inner());
        let since = since.unwrap_or(if handoff.is_some() { u64::MAX } else { s.revision });
        loop {
            let changed = s.revision > since;
            let sent = handoff.is_some_and(|h| s.handoff > h);
            if changed || sent || start.elapsed() >= timeout {
                s.last_request = Some(Instant::now());
                return Response::json(
                    200,
                    &json!({ "revision": s.revision, "handoff": s.handoff, "changed": changed, "sent": sent, "timeout": !(changed || sent) }),
                );
            }
            let left = timeout.saturating_sub(start.elapsed()).min(Duration::from_secs(5));
            s = cv.wait_timeout(s, left).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    /// Details of a video of a clip not on screen.
    fn info(&self, s: &MediaSource) -> Option<VideoInfo> {
        let modified = match s {
            MediaSource::File(p) => crate::workspace::modified(p),
            MediaSource::Region { file, .. } => crate::workspace::modified(file),
        };
        let key = (s.clone(), modified);
        if let Some(i) = self.infos.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return i.clone();
        }
        let info = mf_thread(|| unsafe { crate::decoder::Source::open(s) }.ok().map(|(_, i)| i));
        self.infos.lock().unwrap_or_else(|e| e.into_inner()).insert(key, info.clone());
        info
    }

    fn current_comments(&self) -> Response {
        let s = self.lock();
        let mut v = s.state.clone();
        if let Some(o) = v.as_object_mut() {
            o.insert("revision".into(), s.revision.into());
            o.insert("handoff".into(), s.handoff.into());
        }
        Response::json(200, &v)
    }

    fn item_head(it: &SharedItem, current: bool) -> Value {
        json!({
            "id": it.id,
            "name": it.name,
            "status": it.status.name(),
            "current": current,
            "added_by": if it.added_by.is_empty() { Value::Null } else { it.added_by.clone().into() },
            "project": it.project.as_ref().map(|p| p.display().to_string()),
        })
    }

    /// The videos and comments of a clip; `live` is the app's state when it is on screen.
    fn item_json(&self, it: &SharedItem, current: bool, live: &Value, layer_n: &str) -> Value {
        let head = Self::item_head(it, current);
        if current {
            let mut v = json!({ "item": head, "videos": live["videos"], "comments": live["comments"] });
            if live["versions"].as_array().is_some_and(|a| !a.is_empty()) {
                v["versions"] = live["versions"].clone();
            }
            return v;
        }
        let Some((data, sources)) = item_view(it) else {
            return json!({ "item": head, "videos": [], "comments": [], "error": "its project could not be read" });
        };
        let infos: [Option<VideoInfo>; 2] = std::array::from_fn(|i| sources[i].as_ref().and_then(|s| self.info(s)));
        let videos: Vec<Value> = (0..2)
            .filter_map(|i| {
                let d = data.slots[i].as_ref()?;
                let mut v = json!({ "id": SLOT_NAMES[i], "name": d.name });
                let o = v.as_object_mut().unwrap();
                if let Some(s) = &sources[i] {
                    source_json(o, s);
                }
                if let Some(l) = data.shown_label(i) {
                    o.insert("version".into(), l.into());
                }
                if let Some(info) = &infos[i] {
                    o.insert("width".into(), info.width.into());
                    o.insert("height".into(), info.height.into());
                    o.insert("fps".into(), info.fps.into());
                    o.insert("frames".into(), (info.last_frame() + 1).into());
                    o.insert("duration".into(), info.duration.into());
                    o.insert("trim".into(), json!({ "start": d.start, "end": d.end.unwrap_or(info.duration).min(info.duration), "speed": d.speed }));
                }
                Some(v)
            })
            .collect();
        let comments = comments_json(&data, [infos[0].as_ref(), infos[1].as_ref()], layer_n);
        let mut v = json!({ "item": head, "videos": videos, "comments": comments });
        if !data.versions.is_empty() {
            v["versions"] = versions_json(&data).into();
        }
        v
    }

    fn folder(&self) -> Option<(SharedFolder, Value, &'static str, u64, u64)> {
        let s = self.lock();
        Some((s.folder.clone()?, s.state.clone(), s.layer_n, s.revision, s.handoff))
    }

    fn item_comments(&self, id: u64) -> Option<Value> {
        let (f, live, layer_n, revision, handoff) = self.folder()?;
        let it = f.items.iter().find(|i| i.id == id)?;
        let mut v = self.item_json(it, f.current == Some(id), &live, layer_n);
        v["revision"] = revision.into();
        v["handoff"] = handoff.into();
        Some(v)
    }

    fn all_comments(&self) -> Response {
        let Some((f, live, layer_n, revision, handoff)) = self.folder() else {
            return Response::error(409, "no review folder is open: POST /v1/open {\"folder\": PATH}, or GET /v1/comments for what is on screen");
        };
        let items: Vec<Value> = f.items.iter().map(|it| self.item_json(it, f.current == Some(it.id), &live, layer_n)).collect();
        Response::json(200, &json!({ "folder": f.path.display().to_string(), "current": f.current, "revision": revision, "handoff": handoff, "items": items }))
    }

    fn items(&self) -> Response {
        let Some((f, live, _, revision, handoff)) = self.folder() else {
            return Response::json(200, &json!({ "folder": null, "items": [] }));
        };
        let items: Vec<Value> = f
            .items
            .iter()
            .map(|it| {
                let current = f.current == Some(it.id);
                let mut v = Self::item_head(it, current);
                let view = if current { None } else { item_view(it) };
                let (comments, open, versions) = match (&view, current) {
                    (_, true) => {
                        let c = live["comments"].as_array().cloned().unwrap_or_default();
                        let open = c.iter().filter(|c| c["status"] == "open").count();
                        (c.len(), open, live["versions"].as_array().map_or(0, |a| a.len()))
                    }
                    (Some((d, _)), _) => (d.all_layers().count(), d.all_layers().filter(|l| l.state == State::Open).count(), d.versions.len()),
                    (None, _) => (0, 0, 0),
                };
                let videos: Vec<Value> = match &view {
                    Some((d, sources)) => (0..2)
                        .filter_map(|i| {
                            let slot = d.slots[i].as_ref()?;
                            let mut v = json!({ "id": SLOT_NAMES[i], "name": slot.name });
                            if let Some(s) = &sources[i] {
                                source_json(v.as_object_mut().unwrap(), s);
                            }
                            Some(v)
                        })
                        .collect(),
                    None if current => live["videos"].as_array().cloned().unwrap_or_default().into_iter().filter(|v| v["open"] == true).collect(),
                    None => Vec::new(),
                };
                v["comments"] = comments.into();
                v["open"] = open.into();
                if versions > 0 {
                    v["versions"] = versions.into();
                }
                v["videos"] = videos.into();
                v
            })
            .collect();
        let done = f.items.iter().filter(|i| i.status == Status::Done).count();
        Response::json(
            200,
            &json!({ "folder": f.path.display().to_string(), "current": f.current, "total": f.items.len(), "done": done, "revision": revision, "handoff": handoff, "items": items }),
        )
    }

    fn shot(&self, req: &Request) -> Response {
        let q = |k: &str| req.query.get(k).map(String::as_str);
        let item = match q("item") {
            Some(v) => match v.parse::<u64>() {
                Ok(id) => Some(id),
                Err(_) => return Response::error(400, "item must be an id"),
            },
            None => None,
        };
        // The videos (with their comments and trims) and the frame each one shows.
        let (inputs, frames): ([Option<Input>; 2], [i64; 2]) = {
            let s = self.lock();
            let other = item.filter(|id| s.folder.as_ref().is_none_or(|f| f.current != Some(*id)));
            match other {
                None => (s.inputs.clone(), std::array::from_fn(|i| s.state["videos"][i]["frame"].as_i64().unwrap_or(0))),
                Some(id) => {
                    let Some(it) = s.folder.as_ref().and_then(|f| f.items.iter().find(|i| i.id == id)).cloned() else {
                        return Response::error(404, "no such item");
                    };
                    drop(s);
                    let Some((data, sources)) = item_view(&it) else { return Response::error(500, "its project could not be read") };
                    let inputs = std::array::from_fn(|i| {
                        let (Some(d), Some(src)) = (&data.slots[i], &sources[i]) else { return None };
                        let info = self.info(src)?;
                        Some(Input {
                            source: src.clone(),
                            start: d.start,
                            end: d.end.unwrap_or(info.duration),
                            speed: if d.speed > 0.0 { d.speed } else { 1.0 },
                            layers: data.layers.iter().filter(|l| l.slot == i).cloned().collect(),
                            info,
                        })
                    });
                    (inputs, [0, 0])
                }
            }
        };
        let layer = q("comment").or(q("layer")).and_then(|v| v.parse::<u64>().ok());
        let found = layer.and_then(|id| inputs.iter().flatten().find_map(|i| i.layers.iter().find(|l| l.id == id).map(|l| (i, l))));
        if layer.is_some() && found.is_none() {
            return Response::error(404, "no such comment");
        }
        let video = q("video").and_then(video_index);
        let input = match (found, video) {
            (Some((i, _)), _) => i.clone(),
            (None, Some(v)) => match &inputs[v] {
                Some(i) => i.clone(),
                None => return Response::error(404, "that video is not open"),
            },
            (None, None) => return Response::error(400, "give video=A|B and frame=N, or comment=ID"),
        };
        let slot = video.unwrap_or(found.map_or(0, |(_, l)| l.slot));
        let at_end = q("at") == Some("end");
        let frame = q("frame").and_then(|v| v.parse().ok()).or(found.map(|(_, l)| if at_end { l.to } else { l.from })).unwrap_or(frames[slot.min(1)]);
        let overlay = match q("layers") {
            Some("none") | Some("0") | Some("false") => Overlay::None,
            Some("all") => Overlay::All,
            _ => match found {
                Some((_, l)) if q("layers") == Some("only") || q("layers").is_none() => Overlay::Only(l.id),
                _ => Overlay::All,
            },
        };
        let height = q("height").and_then(|v| v.parse().ok());
        let r = mf_thread(move || crate::export::still(&input, frame, height, overlay));
        match r {
            Ok((w, h, rgb)) => Response { status: 200, kind: "image/png", body: crate::export::png(w, h, &rgb) },
            Err(e) => Response::error(500, format!("{e:?}")),
        }
    }
}

/// Runs `f` with COM and Media Foundation started on this thread.
pub fn mf_thread<R>(f: impl FnOnce() -> R) -> R {
    use windows::Win32::Media::MediaFoundation::{MF_VERSION, MFSTARTUP_NOSOCKET, MFShutdown, MFStartup};
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let mf = unsafe { MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) }.is_ok();
    let r = f();
    unsafe {
        if mf {
            let _ = MFShutdown();
        }
        if com {
            CoUninitialize();
        }
    }
    r
}

fn endpoints() -> Value {
    json!({
        "app": "DuoPlayer",
        "version": crate::update::VERSION,
        "auth": "header Authorization: Bearer <token from %APPDATA%\\DuoPlayer\\api.json>",
        "coordinates": "points are fractions of the video frame: [0,0] top left, [1,1] bottom right; *_px are pixels of the video",
        "endpoints": {
            "GET /v1/status": "app state and the open videos",
            "GET /v1/comments": "status plus every comment: video, frame range, shapes, text",
            "GET /v1/wait?since=REV&handoff=N&timeout=S": "waits until the comments change past revision REV, or the user presses Send to agent (handoff above N)",
            "GET /v1/shot?comment=ID[&at=end][&layers=only|all|none][&height=H]": "PNG of the frame a comment starts (or ends) on, with it drawn",
            "GET /v1/shot?video=A&frame=N[&layers=all|none][&height=H]": "PNG of any frame",
            "POST /v1/comments": "add a comment: {video, frames:[from,to] | frame, text, at:[x,y], color:'#rrggbb', size, name, marks:[{type, points, color, width, text}]}",
            "DELETE /v1/comments/ID": "remove a comment",
            "POST /v1/comments/ID": "{status: fixed|open|accepted, note: TEXT, author}: say a remark is fixed (and how), or answer it",
            "POST /v1/versions": "{video: PATH, item, author}: add a new render as a version: shown as B next to the version before it as A",
            "POST /v1/versions/show": "{a: LABEL, b: LABEL, item}: which two versions to compare (labels like v2, or ids)",
            "POST /v1/open": "{files: [a, b]}: open videos or a .duo project",
            "POST /v1/reload": "reopen the videos from disk (after rendering a new version), keeping comments and trims",
            "POST /v1/seek": "{video, frame | time}",
            "POST /v1/play, /v1/pause": "playback",
            "POST /v1/open {folder: PATH}": "open a folder of clips to review (its videos and .duo projects are the items; new files show up as they appear)",
            "GET /v1/items": "the review folder's clips: id, name, status (new, seen, done), comment count, videos",
            "POST /v1/items": "{videos: [a, b], name, author, open}: add a clip of one or two videos (A, B) to the review folder",
            "POST /v1/items/ID/open": "show that clip",
            "POST /v1/items/ID": "{status: new|seen|done}",
            "GET /v1/comments?item=ID|all": "the comments of one clip of the review folder, or of all of them",
            "GET /v1/shot?item=ID&...": "a frame of a clip that is not on screen (with comment=, video=, frame= as above)",
            "item": "POST /v1/comments and DELETE /v1/comments/ID also take an item (a clip not on screen)",
            "status": "each comment has a status: open (to fix), fixed (by you; the person checks it), accepted (checked); and replies",
            "versions": "files named NAME_v2, NAME_v3... in a review folder are versions of NAME; comments carry the version they were made on"
        }
    })
}
