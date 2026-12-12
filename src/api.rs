//! Local API for AI agents and scripts: a small HTTP server on 127.0.0.1.
//!
//! An agent reads the user's comments (layers: drawings and text on frame ranges of a video),
//! renders frames with them as PNG, waits for the user to hand comments over, adds comments of
//! its own, and opens or reloads videos (after it renders a new version of an animation).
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

use crate::export::{Input, Overlay};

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

/// A comment an agent adds.
#[derive(Clone, Debug, Deserialize)]
pub struct NewComment {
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
    Delete(u64, Sender<bool>),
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
        let server = Server { shared: shared.clone(), commands: tx, ctx: ctx.clone(), token: token.clone(), port };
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
            ("GET", "/v1/comments") => {
                let s = self.lock();
                let mut v = s.state.clone();
                if let Some(o) = v.as_object_mut() {
                    o.insert("revision".into(), s.revision.into());
                    o.insert("handoff".into(), s.handoff.into());
                }
                Response::json(200, &v)
            }
            ("GET", "/v1/wait") => self.wait(req),
            ("GET", "/v1/shot") => self.shot(req),
            ("POST", "/v1/open") => {
                let files: Vec<PathBuf> = body["files"].as_array().into_iter().flatten().filter_map(|f| f.as_str()).map(PathBuf::from).collect();
                if files.is_empty() || files.len() > 2 {
                    return Response::error(400, "give \"files\": one or two videos, or a .duo project");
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
            ("DELETE", p) if p.starts_with("/v1/comments/") => {
                let Ok(id) = p["/v1/comments/".len()..].parse() else { return Response::error(400, "bad id") };
                let (tx, rx) = channel();
                self.send(Command::Delete(id, tx));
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

    fn shot(&self, req: &Request) -> Response {
        let q = |k: &str| req.query.get(k).map(String::as_str);
        let (input, frame, overlay) = {
            let s = self.lock();
            let layer = q("comment").or(q("layer")).and_then(|v| v.parse::<u64>().ok());
            let found = layer.and_then(|id| s.inputs.iter().flatten().find_map(|i| i.layers.iter().find(|l| l.id == id).map(|l| (i, l))));
            if layer.is_some() && found.is_none() {
                return Response::error(404, "no such comment");
            }
            let video = q("video").and_then(video_index);
            let input = match (found, video) {
                (Some((i, _)), _) => i.clone(),
                (None, Some(v)) => match &s.inputs[v] {
                    Some(i) => i.clone(),
                    None => return Response::error(404, "that video is not open"),
                },
                (None, None) => return Response::error(400, "give video=A|B and frame=N, or comment=ID"),
            };
            let slot = if video.is_some() { video.unwrap() } else { found.map_or(0, |(_, l)| l.slot) };
            let current = s.state["videos"][slot]["frame"].as_i64().unwrap_or(0);
            let at_end = q("at") == Some("end");
            let frame = q("frame").and_then(|v| v.parse().ok()).or(found.map(|(_, l)| if at_end { l.to } else { l.from })).unwrap_or(current);
            let overlay = match q("layers") {
                Some("none") | Some("0") | Some("false") => Overlay::None,
                Some("all") => Overlay::All,
                _ => match found {
                    Some((_, l)) if q("layers") == Some("only") || q("layers").is_none() => Overlay::Only(l.id),
                    _ => Overlay::All,
                },
            };
            (input, frame, overlay)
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
fn mf_thread<R>(f: impl FnOnce() -> R) -> R {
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
            "POST /v1/open": "{files: [a, b]}: open videos or a .duo project",
            "POST /v1/reload": "reopen the videos from disk (after rendering a new version), keeping comments and trims",
            "POST /v1/seek": "{video, frame | time}",
            "POST /v1/play, /v1/pause": "playback"
        }
    })
}
