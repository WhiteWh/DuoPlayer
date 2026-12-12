//! `duo`: the command line side of DuoPlayer, for AI agents and scripts.
//!
//! Talks to the running app through its local API (see `src/api.rs`); where it listens and the
//! token are read from `%APPDATA%\DuoPlayer\api.json`. Prints JSON.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const HELP: &str = r#"duo - talk to a running DuoPlayer: read the user's comments on a video, with
screenshots, and reply. Made for AI agents polishing animations together with a person.

USAGE
  duo <command> [options]

READ
  status                         the app and the open videos (JSON)
  comments [--text]              the videos and every comment: video A/B, frame range, time,
                                 text, shapes. Points are fractions of the frame ([0,0] top left,
                                 [1,1] bottom right); points_px are pixels of the video
  shots [--out DIR] [--ends] [--clean] [--height H]
                                 saves DIR/comments.json and, for each comment, a PNG of the
                                 frame it starts on with the comment drawn (--ends: also the frame
                                 it ends on; --clean: also the frame without drawings).
                                 Default DIR: ./duo-shots. Prints the JSON with the file paths
  shot --comment ID [--end] [--layers only|all|none] [--height H] [--out FILE]
  shot --video A|B --frame N [--layers all|none] [--height H] [--out FILE]
                                 one frame as PNG (default FILE: shot.png)

WAIT FOR THE USER
  wait --sent [--timeout S]      until the user presses "Send to agent" in DuoPlayer
  wait [--since REV] [--timeout S]
                                 until the comments change (REV: "revision" from comments)
                                 No --timeout: waits as long as it takes.

REPLY AND CONTROL
  comment --video A|B (--frames FROM-TO | --frame N) [--text "..."] [--at X,Y]
          [--color '#rrggbb'] [--size F] [--name NAME] [--author NAME]
          [--arrow X0,Y0,X1,Y1]... [--line ...]... [--rect ...]... [--ellipse ...]...
                                 adds a comment (a layer) shown on those frames; X, Y in 0..1.
                                 Prints its id
  delete ID                      removes a comment
  open FILE [FILE]               opens one or two videos (A, B) or a .duo project
  reload                         reopens the videos from disk after you render a new version;
                                 comments and trims stay
  seek [--video A|B] (--frame N | --time S)
  play | pause
  api METHOD PATH [JSON]         any API call, e.g.: duo api GET /v1

OPTIONS
  --port P --token T             connect here instead of reading %APPDATA%\DuoPlayer\api.json

TYPICAL LOOP
  duo wait --sent                # the person reviews and presses "Send to agent"
  duo shots --out review         # read review/comments.json, look at the PNGs
  ... fix the animation, render it to the same file ...
  duo reload                     # the person sees the new version
  duo comment --video A --frames 40-60 --text "Eased the landing, check frames 40-60"

Exit codes: 0 done, 1 error, 2 DuoPlayer is not running or does not let agents connect.
"#;

struct Conn {
    port: u16,
    token: String,
}

fn fail(code: i32, msg: impl std::fmt::Display) -> ! {
    eprintln!("duo: {msg}");
    std::process::exit(code);
}

fn info_file() -> Option<PathBuf> {
    if let Some(f) = std::env::var_os("DUO_API_FILE") {
        return Some(PathBuf::from(f));
    }
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("DuoPlayer").join("api.json"))
}

impl Conn {
    fn find(args: &mut Args) -> Conn {
        let port = args.opt("--port").and_then(|p| p.parse().ok());
        let token = args.opt("--token");
        if let (Some(port), Some(token)) = (port, token.clone()) {
            return Conn { port, token };
        }
        let not_running = "DuoPlayer is not running (start it), or agents are turned off in its Help menu";
        let file = info_file().unwrap_or_else(|| fail(2, not_running));
        let info: Value = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_else(|| fail(2, not_running));
        Conn {
            port: port.or(info["port"].as_u64().map(|p| p as u16)).unwrap_or_else(|| fail(2, not_running)),
            token: token.or(info["token"].as_str().map(str::to_owned)).unwrap_or_default(),
        }
    }

    /// Makes a request; returns the status and the body.
    fn call(&self, method: &str, path: &str, body: Option<&Value>, timeout: Duration) -> (u16, Vec<u8>) {
        let addr = ([127, 0, 0, 1], self.port).into();
        let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(3))
            .unwrap_or_else(|_| fail(2, "DuoPlayer is not running (start it), or agents are turned off in its Help menu"));
        let _ = s.set_read_timeout(Some(timeout));
        let body = body.map(|b| serde_json::to_vec(b).unwrap()).unwrap_or_default();
        let head = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            self.port,
            self.token,
            body.len()
        );
        s.write_all(head.as_bytes()).and_then(|_| s.write_all(&body)).unwrap_or_else(|e| fail(1, e));
        let mut out = Vec::new();
        s.read_to_end(&mut out).unwrap_or_else(|e| fail(1, format!("no answer: {e}")));
        let split = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or_else(|| fail(1, "bad answer"));
        let status = String::from_utf8_lossy(&out[..split]).split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
        (status, out[split + 4..].to_vec())
    }

    fn json(&self, method: &str, path: &str, body: Option<&Value>) -> Value {
        self.json_timeout(method, path, body, Duration::from_secs(30))
    }

    fn json_timeout(&self, method: &str, path: &str, body: Option<&Value>, timeout: Duration) -> Value {
        let (status, bytes) = self.call(method, path, body, timeout);
        let v: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        if status != 200 {
            let code = if status == 401 || status == 403 { 2 } else { 1 };
            fail(code, v["error"].as_str().map_or_else(|| format!("HTTP {status}"), str::to_owned));
        }
        v
    }

    fn png(&self, path: &str, out: &Path) {
        let (status, bytes) = self.call("GET", path, None, Duration::from_secs(60));
        if status != 200 {
            let v: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            fail(1, v["error"].as_str().map_or_else(|| format!("HTTP {status}"), str::to_owned));
        }
        if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
            let _ = std::fs::create_dir_all(dir);
        }
        std::fs::write(out, bytes).unwrap_or_else(|e| fail(1, format!("{}: {e}", out.display())));
    }
}

/// Command line arguments, taken as they are used.
struct Args(Vec<String>);

impl Args {
    fn flag(&mut self, name: &str) -> bool {
        let found = self.0.iter().position(|a| a == name);
        if let Some(i) = found {
            self.0.remove(i);
        }
        found.is_some()
    }

    fn opt(&mut self, name: &str) -> Option<String> {
        let i = self.0.iter().position(|a| a == name)?;
        if i + 1 >= self.0.len() {
            fail(1, format!("{name} needs a value"));
        }
        self.0.remove(i);
        Some(self.0.remove(i))
    }

    fn all(&mut self, name: &str) -> Vec<String> {
        std::iter::from_fn(|| self.opt(name)).collect()
    }

    fn num<T: std::str::FromStr>(&mut self, name: &str) -> Option<T> {
        self.opt(name).map(|v| v.parse().unwrap_or_else(|_| fail(1, format!("{name}: not a number: {v}"))))
    }

    fn rest(&mut self) -> Vec<String> {
        std::mem::take(&mut self.0)
    }

    fn done(&self) {
        if let Some(a) = self.0.first() {
            fail(1, format!("unexpected argument: {a} (duo help)"));
        }
    }
}

fn floats(s: &str, n: usize, what: &str) -> Vec<f32> {
    let v: Vec<f32> = s.split(',').filter_map(|p| p.trim().parse().ok()).collect();
    if v.len() != n {
        fail(1, format!("{what}: give {n} numbers separated by commas, e.g. 0.2,0.3,0.6,0.5"));
    }
    v
}

fn print(v: &Value) {
    println!("{}", serde_json::to_string_pretty(v).unwrap());
}

fn query(pairs: &[(&str, String)]) -> String {
    let enc = |s: &str| s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>();
    pairs.iter().map(|(k, v)| format!("{k}={}", enc(v))).collect::<Vec<_>>().join("&")
}

fn main() {
    let mut args = Args(std::env::args().skip(1).collect());
    let cmd = if args.0.is_empty() { "help".to_owned() } else { args.0.remove(0) };
    if matches!(cmd.as_str(), "help" | "-h" | "--help" | "/?") {
        print!("{HELP}");
        return;
    }
    let conn = Conn::find(&mut args);
    match cmd.as_str() {
        "status" => {
            args.done();
            print(&conn.json("GET", "/v1/status", None));
        }
        "comments" => {
            let text = args.flag("--text");
            args.done();
            let v = conn.json("GET", "/v1/comments", None);
            if text { print_text(&v) } else { print(&v) }
        }
        "shots" => shots(&conn, &mut args),
        "shot" => {
            let mut q = Vec::new();
            if let Some(id) = args.opt("--comment") {
                q.push(("comment", id));
                if args.flag("--end") {
                    q.push(("at", "end".into()));
                }
            }
            for k in ["video", "frame", "layers", "height"] {
                if let Some(v) = args.opt(&format!("--{k}")) {
                    q.push((k, v));
                }
            }
            let out = PathBuf::from(args.opt("--out").unwrap_or_else(|| "shot.png".into()));
            args.done();
            conn.png(&format!("/v1/shot?{}", query(&q)), &out);
            print(&json!({ "ok": true, "file": std::path::absolute(&out).unwrap_or(out).display().to_string() }));
        }
        "wait" => {
            let sent = args.flag("--sent");
            let since: Option<u64> = args.num("--since");
            let timeout: Option<f64> = args.num("--timeout");
            args.done();
            let status = conn.json("GET", "/v1/status", None);
            let handoff = status["handoff"].as_u64().unwrap_or(0);
            let since = since.unwrap_or(status["revision"].as_u64().unwrap_or(0));
            let start = Instant::now();
            loop {
                let left = timeout.map_or(300.0, |t| (t - start.elapsed().as_secs_f64()).max(0.0)).min(300.0);
                let mut q = vec![("timeout", format!("{left:.1}"))];
                if sent {
                    q.push(("handoff", handoff.to_string()));
                } else {
                    q.push(("since", since.to_string()));
                }
                let v = conn.json_timeout("GET", &format!("/v1/wait?{}", query(&q)), None, Duration::from_secs_f64(left + 30.0));
                let done = v["changed"].as_bool() == Some(true) && !sent || v["sent"].as_bool() == Some(true);
                let out_of_time = timeout.is_some_and(|t| start.elapsed().as_secs_f64() >= t);
                if done || out_of_time {
                    print(&v);
                    if !done {
                        std::process::exit(1);
                    }
                    return;
                }
            }
        }
        "comment" => {
            let video = args.opt("--video").unwrap_or_else(|| fail(1, "--video A or B is needed"));
            let mut body = json!({ "video": video });
            if let Some(f) = args.opt("--frames") {
                let (a, b) = f.split_once(['-', ':', '–']).unwrap_or((&f, &f));
                let p = |s: &str| s.trim().parse::<i64>().unwrap_or_else(|_| fail(1, format!("--frames: {f}: use FROM-TO")));
                body["frames"] = json!([p(a), p(b)]);
            }
            if let Some(f) = args.num::<i64>("--frame") {
                body["frame"] = f.into();
            }
            for k in ["text", "color", "name", "author"] {
                if let Some(v) = args.opt(&format!("--{k}")) {
                    body[k] = v.replace("\\n", "\n").into();
                }
            }
            if let Some(s) = args.num::<f32>("--size") {
                body["size"] = s.into();
            }
            if let Some(at) = args.opt("--at") {
                body["at"] = floats(&at, 2, "--at").into();
            }
            let mut marks = Vec::new();
            for kind in ["arrow", "line", "rect", "ellipse"] {
                for m in args.all(&format!("--{kind}")) {
                    let v = floats(&m, 4, &format!("--{kind}"));
                    marks.push(json!({ "type": kind, "points": [[v[0], v[1]], [v[2], v[3]]] }));
                }
            }
            body["marks"] = marks.into();
            args.done();
            print(&conn.json("POST", "/v1/comments", Some(&body)));
        }
        "delete" => {
            let id = args.rest();
            let [id] = id.as_slice() else { fail(1, "duo delete ID") };
            print(&conn.json("DELETE", &format!("/v1/comments/{id}"), None));
        }
        "open" => {
            let files: Vec<String> = args
                .rest()
                .iter()
                .map(|f| std::path::absolute(f).map(|p| p.display().to_string()).unwrap_or_else(|_| f.clone()))
                .collect();
            if files.is_empty() || files.len() > 2 {
                fail(1, "duo open VIDEO [VIDEO] or duo open PROJECT.duo");
            }
            print(&conn.json("POST", "/v1/open", Some(&json!({ "files": files }))));
        }
        "reload" | "play" | "pause" => {
            args.done();
            print(&conn.json("POST", &format!("/v1/{cmd}"), None));
        }
        "seek" => {
            let mut body = json!({});
            if let Some(v) = args.opt("--video") {
                body["video"] = v.into();
            }
            if let Some(f) = args.num::<i64>("--frame") {
                body["frame"] = f.into();
            }
            if let Some(t) = args.num::<f64>("--time") {
                body["time"] = t.into();
            }
            args.done();
            print(&conn.json("POST", "/v1/seek", Some(&body)));
        }
        "api" => {
            let rest = args.rest();
            let (method, path) = match rest.as_slice() {
                [m, p, ..] => (m.to_ascii_uppercase(), p.clone()),
                _ => fail(1, "duo api METHOD PATH [JSON]"),
            };
            let body = rest.get(2).map(|b| serde_json::from_str(b).unwrap_or_else(|e| fail(1, format!("JSON: {e}"))));
            print(&conn.json(&method, &path, body.as_ref()));
        }
        other => fail(1, format!("unknown command {other:?} (duo help)")),
    }
}

fn shots(conn: &Conn, args: &mut Args) {
    let dir = PathBuf::from(args.opt("--out").unwrap_or_else(|| "duo-shots".into()));
    let ends = args.flag("--ends");
    let clean = args.flag("--clean");
    let height = args.opt("--height");
    args.done();
    let dir = std::path::absolute(&dir).unwrap_or(dir);
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| fail(1, format!("{}: {e}", dir.display())));
    let mut v = conn.json("GET", "/v1/comments", None);
    let loaded: Vec<String> = v["videos"].as_array().into_iter().flatten().filter(|x| x["frames"].is_u64()).filter_map(|x| x["id"].as_str().map(str::to_owned)).collect();
    let extra = |q: &mut Vec<(&str, String)>| {
        if let Some(h) = &height {
            q.push(("height", h.clone()));
        }
    };
    for c in v["comments"].as_array_mut().into_iter().flatten() {
        let video = c["video"].as_str().unwrap_or("A").to_owned();
        if !loaded.contains(&video) {
            continue;
        }
        let id = c["id"].as_u64().unwrap_or(0);
        let (from, to) = (c["frames"][0].as_i64().unwrap_or(0), c["frames"][1].as_i64().unwrap_or(0));
        let mut shots = serde_json::Map::new();
        let take = |name: String, mut q: Vec<(&str, String)>| {
            extra(&mut q);
            let file = dir.join(name);
            conn.png(&format!("/v1/shot?{}", query(&q)), &file);
            file.display().to_string()
        };
        shots.insert("start".into(), take(format!("comment-{id}-{video}-f{from}.png"), vec![("comment", id.to_string())]).into());
        if ends && to != from {
            shots.insert("end".into(), take(format!("comment-{id}-{video}-f{to}.png"), vec![("comment", id.to_string()), ("at", "end".into())]).into());
        }
        if clean {
            let q = vec![("video", video.clone()), ("frame", from.to_string()), ("layers", "none".into())];
            shots.insert("clean".into(), take(format!("comment-{id}-{video}-f{from}-clean.png"), q).into());
        }
        c["shots"] = shots.into();
    }
    let file = dir.join("comments.json");
    std::fs::write(&file, serde_json::to_vec_pretty(&v).unwrap()).unwrap_or_else(|e| fail(1, format!("{}: {e}", file.display())));
    print(&v);
}

fn print_text(v: &Value) {
    for video in v["videos"].as_array().into_iter().flatten().filter(|x| x["open"].as_bool() == Some(true)) {
        println!(
            "Video {}: {} ({}x{}, {} fps, {} frames)",
            video["id"].as_str().unwrap_or("?"),
            video["name"].as_str().unwrap_or(""),
            video["width"],
            video["height"],
            video["fps"],
            video["frames"]
        );
    }
    let comments = v["comments"].as_array().cloned().unwrap_or_default();
    if comments.is_empty() {
        println!("No comments.");
    }
    for c in comments {
        let kinds: Vec<&str> = c["marks"].as_array().into_iter().flatten().filter_map(|m| m["type"].as_str()).collect();
        println!(
            "#{} {} frames {}-{} by {}: {}{}",
            c["id"],
            c["video"].as_str().unwrap_or("?"),
            c["frames"][0],
            c["frames"][1],
            c["author"].as_str().unwrap_or("user"),
            c["name"].as_str().unwrap_or(""),
            if kinds.is_empty() { String::new() } else { format!(" [{}]", kinds.join(", ")) }
        );
        if let Some(t) = c["text"].as_str().filter(|t| !t.is_empty()) {
            for line in t.lines() {
                println!("    {line}");
            }
        }
    }
}
