//! `duo`: the command line side of DuoPlayer, for AI agents and scripts.
//!
//! Talks to the running app through its local API (see `src/api.rs`); where it listens and the
//! token are read from `%APPDATA%\DuoPlayer\api.json`. Prints JSON.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

#[path = "../duo_mcp.rs"]
mod mcp;

const HELP: &str = r#"duo - talk to a running DuoPlayer: read the user's comments on a video, with
screenshots, and reply. Made for AI agents polishing animations together with a person.

USAGE
  duo <command> [options]

READ
  status                         the app and the open videos (JSON)
  comments [--text] [--open]     the videos and every comment: video A/B, version, status,
                                 frame range, time, text, shapes, replies. Points are fractions
                                 of the frame ([0,0] top left, [1,1] bottom right); points_px are
                                 pixels of the video. --open: only the ones still to fix
  shots [--out DIR] [--ends] [--clean] [--open] [--height H]
                                 saves DIR/comments.json and, for each comment, a PNG of the
                                 frame it starts on with the comment drawn (--ends: also the frame
                                 it ends on; --clean: also the frame without drawings).
                                 Default DIR: ./duo-shots. Prints the JSON with the file paths
  shot --comment ID [--end] [--layers only|all|none] [--height H] [--out FILE]
  shot --video A|B --frame N [--layers all|none] [--height H] [--out FILE]
                                 one frame as PNG (default FILE: shot.png)

EXPORT
  export OUT.mp4 [--height H] [--fps N] [--layers | --no-layers]
         [--mode side_by_side|overlay|single] [--no-wait]
                                 the view as on screen to an H.264 MP4: trims, speeds, comments,
                                 and the comparison beat by beat when it is on (beats compare).
                                 Waits for it and prints how it ended (--no-wait: at once; then
                                 GET /v1/export, or status, says how it goes)

COMMENT STATUS (each comment is open: to fix; fixed: by you, the person checks; accepted)
  fixed ID [ID...] [--note TEXT] says you fixed them, and how; the person accepts or reopens
  reply ID TEXT                  answers a comment without changing its status
  reopen ID... | accept ID...    sets the status back to open, or to accepted

VERSIONS (renders of the same shot; any two are compared as A and B)
  version VIDEO [--item N]       adds a new render as the next version: shown as B next to the
                                 version before it as A; comments stay on their version.
                                 In a review folder, a file named NAME_v2.mp4, NAME_v3.mp4...
                                 next to NAME.mp4 / NAME_v1.mp4 is added by itself
  compare V1 V2 [--item N]       shows two versions, e.g. duo compare v2 v4

REVIEW FOLDERS (a folder of clips the person goes through and comments one by one)
  open FOLDER                    opens a folder to review: its videos and .duo projects are the
                                 items; files you add to it later show up by themselves
  items [--text]                 the clips: id, name, status (new, seen, done), comments
  add VIDEO [VIDEO] [--name N] [--author NAME] [--open]
                                 adds a clip of one or two videos (A, B: e.g. before / after)
  item ID [--status new|seen|done]
                                 shows that clip to the person, or sets its status
  --item ID                      comments, shots, shot, comment, delete, fixed, reply, version,
                                 beats, beat work on that clip instead of the one on screen; comments and
                                 shots take --all for every clip (shots: a subfolder per clip)

WHO FIXES A CLIP (the person comments on a clip and presses "Send for fixes: NAME")
  assign ITEM|--folder [--to NAME] [--session self|zerus://...] | --nobody
                                 who fixes that clip, or every clip of the folder that has no
                                 agent of its own. With a session (self: the Zerus session this
                                 runs in) the comments are sent into it when the person presses
                                 the button, also while it works or sleeps, and also after it is
                                 started again. Without one: duo wait --sent
  take ITEM [--author NAME]      you are at work on the clip handed over: the person sees it.
                                 A new version or duo fixed ends it: the clip then says
                                 "Updated by agent" until the person opens it.
                                 items lists it: handed_over (sent, delivered, unconfirmed,
                                 taken), updated

BEATS (QA: the events of a reference video A, checked on a new recording B with timing
of its own; one clip per recording: duo add REFERENCE.mp4 RUN.mp4)
  beats import FILE.json [--replace] [--item N]
                                 imports beats onto A: an array, or {"marks" | "beats": [...]};
                                 each has an id, t_s: [from, to] seconds (or frames: [from, to])
                                 on A, anchor (or text), kind. Seconds become frames by the
                                 file's own frame rate. Again: anchors and frames on A change,
                                 what the checks found stays (--replace: start over)
  beats [--text] [--item N]      the beats: frames and seconds on A and B, b_expected (where one
                                 not found on B should be: between its neighbours), state, note,
                                 comments about it
  beat ID [--frames FROM-TO | --time FROM-TO | --not-found] [--state ok|lost|broken|pending]
          [--note TEXT] [--author NAME] [--item N]
                                 where the beat is on B (give some slack; --time in seconds or
                                 M:SS) and what the check found
  beats sync on|off              B plays, A follows it beat by beat: each beat found on both
                                 starts together on both sides (no argument: the other way)
  beats compare [on|off] [--gaps fit|cut|keep] [--cap 2|4|8] [--problems | --all]
                [--beats E1,E5] [--beat ID]
                                 compare beat by beat, to show a diff: each beat starts together
                                 on A and B; A at its pace, B sped up or slowed down to take as
                                 long (up to --cap, 4x); between beats B fits A (fit), is cut
                                 out (cut) or plays at 1x (keep). A beat not found on B: shown
                                 where it should be, outlined in red. --problems: only lost and
                                 broken beats, with their neighbours; --beat: that one over and
                                 over. No argument: how it stands (piece at the playhead, speeds)
  beats --report md [--out FILE.md] [--height H] [--item N]
                                 a report: what is lost or broken (with a PNG of A | B for each
                                 into img/ next to FILE.md), then every beat. No --out: printed
  seek --beat ID [--video A|B]   goes to a beat, on A and B together (the comparison comes on
                                 without the sync by beats; --video: only there); shot --beat ID
                                 [--video A|B] [--end]: its frame on A and B side by side;
                                 comment --beat ID: a comment about it (without --frames it lies
                                 on the beat's frames on that video)

WAIT FOR THE USER
  wait --sent [--timeout S]      until the user sends comments for fixes in DuoPlayer ("items": the
                                 clips handed over); at once if they did while nobody waited
  wait [--since REV] [--timeout S]
                                 until the comments change (REV: "revision" from comments)
                                 No --timeout: waits as long as it takes.

REPLY AND CONTROL
  comment --video A|B (--frames FROM-TO | --frame N) [--text "..."] [--at X,Y]
          [--color '#rrggbb'] [--size F] [--name NAME] [--author NAME]
          [--arrow X0,Y0,X1,Y1]... [--line ...]... [--rect ...]... [--ellipse ...]...
                                 adds a comment (a layer) shown on those frames; X, Y in 0..1.
                                 \n in --text starts a new line; long lines wrap at the edge
                                 of the picture. Prints its id
  delete ID                      removes a comment
  open FILE [FILE]               opens one or two videos (A, B) or a .duo project. open (with a
                                 file or a folder) starts DuoPlayer if it is not running
  reload                         reopens the videos from disk after you render a new version;
                                 comments and trims stay
  seek [--video A|B] (--frame N | --time S)
  play | pause
  api METHOD PATH [JSON]         any API call, e.g.: duo api GET /v1

MCP
  mcp                            serves all of this as MCP tools over stdio, e.g.:
                                 claude mcp add duoplayer -- "C:\path\to\duo.exe" mcp

OPTIONS
  --port P --token T             connect here instead of reading %APPDATA%\DuoPlayer\api.json

TYPICAL LOOP
  duo assign --folder --to "Me" --session self   # in a Zerus session: comments come to you
  duo wait --sent                # else: the person reviews and presses "Send to agent"
  duo shots --open --out review  # read review/comments.json, look at the PNGs
  ... fix the animation, render it next to the old one as walk_v2.mp4 ...
  duo version walk_v2.mp4        # (not needed in a review folder) shown as B, the old one as A
  duo fixed 3 5 --note "Eased the landing, frames 40-60"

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

const NOT_RUNNING: &str = "DuoPlayer is not running (start it), or agents are turned off in its Help menu";
const AGENTS_OFF: &str = "DuoPlayer is running but does not let agents connect: turn on Let AI agents connect in its Help menu";

/// Whether a DuoPlayer process runs, whether or not it answers.
fn app_running() -> bool {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new("tasklist")
        .args(["/FI", "IMAGENAME eq DuoPlayer.exe", "/NH"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).to_ascii_lowercase().contains("duoplayer.exe"))
}

/// Starts the DuoPlayer.exe next to this duo.exe on `files` (a project, a folder, or videos for A
/// and B), when no DuoPlayer runs, and waits until it answers.
fn start_app(files: &[String]) -> Result<Conn, String> {
    if app_running() {
        return Err(AGENTS_OFF.into());
    }
    let mut exe = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("DuoPlayer.exe");
    if !exe.exists() {
        // Where DuoPlayer last ran from (it writes this on start).
        let recorded = std::env::var_os("APPDATA")
            .and_then(|a| std::fs::read(PathBuf::from(a).join("DuoPlayer").join("location.json")).ok())
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| v["app"].as_str().map(PathBuf::from))
            .filter(|p| p.is_file());
        if let Some(p) = recorded {
            exe = p;
        }
    }
    if !exe.exists() {
        return Err(format!("{NOT_RUNNING}. DuoPlayer.exe is not next to duo.exe, so duo cannot start it"));
    }
    // Detached, with no standard handles: under `duo mcp` it must not hold the client's pipes, and
    // it outlives the client's job when the job lets it.
    use std::os::windows::process::CommandExt;
    use std::process::Stdio;
    const DETACHED_PROCESS: u32 = 0x8;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x200;
    const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
    let spawn = |flags: u32| {
        std::process::Command::new(&exe)
            .args(files)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(flags)
            .spawn()
    };
    // Every inheritable handle goes to the child, not only the ones given: keep ours (the
    // client's pipes) out of it, or the client waits for them to close as long as DuoPlayer runs.
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetStdHandle(which: u32) -> isize;
        fn SetHandleInformation(handle: isize, mask: u32, flags: u32) -> i32;
    }
    for which in [-10i32, -11, -12] {
        // SAFETY: plain Win32 calls on this process's standard handles.
        unsafe {
            SetHandleInformation(GetStdHandle(which as u32), 1, 0);
        }
    }
    let flags = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP;
    spawn(flags | CREATE_BREAKAWAY_FROM_JOB).or_else(|_| spawn(flags)).map_err(|e| format!("{}: {e}", exe.display()))?;
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(300));
        if let Ok(conn) = Conn::locate(None, None) {
            if conn.try_json("GET", "/v1/status", None, Duration::from_secs(3)).is_ok() {
                return Ok(conn);
            }
        }
    }
    Err("DuoPlayer was started but does not answer: are agents turned off in its Help menu?".into())
}

/// Opens `files` in the running app, or starts the app on them. A single folder is opened as a
/// review folder.
fn open_files(port: Option<u16>, token: Option<String>, files: &[String]) -> Result<Value, (i32, String)> {
    let body = match files {
        [one] if Path::new(one).is_dir() => json!({ "folder": one }),
        _ => json!({ "files": files }),
    };
    let tried = Conn::locate(port, token.clone()).map_err(|e| (2, e)).and_then(|c| c.try_json("POST", "/v1/open", Some(&body), Duration::from_secs(30)));
    match tried {
        Err((2, e)) if e == NOT_RUNNING && port.is_none() && token.is_none() => {
            let conn = start_app(files).map_err(|e| (2, e))?;
            conn.try_json("GET", "/v1/status", None, Duration::from_secs(30))
        }
        other => other,
    }
}

impl Conn {
    fn find(args: &mut Args) -> Conn {
        let port = args.opt("--port").and_then(|p| p.parse().ok());
        let token = args.opt("--token");
        Conn::locate(port, token).unwrap_or_else(|e| fail(2, e))
    }

    /// Where the app listens: given, or read from its api.json.
    fn locate(port: Option<u16>, token: Option<String>) -> Result<Conn, String> {
        if let (Some(port), Some(token)) = (port, token.clone()) {
            return Ok(Conn { port, token });
        }
        let file = info_file().ok_or(NOT_RUNNING)?;
        let info: Value = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).ok_or(NOT_RUNNING)?;
        Ok(Conn {
            port: port.or(info["port"].as_u64().map(|p| p as u16)).ok_or(NOT_RUNNING)?,
            token: token.or(info["token"].as_str().map(str::to_owned)).unwrap_or_default(),
        })
    }

    /// Makes a request; returns the status and the body.
    fn request(&self, method: &str, path: &str, body: Option<&Value>, timeout: Duration) -> Result<(u16, Vec<u8>), String> {
        let addr = ([127, 0, 0, 1], self.port).into();
        let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(3)).map_err(|_| NOT_RUNNING.to_owned())?;
        let _ = s.set_read_timeout(Some(timeout));
        let body = body.map(|b| serde_json::to_vec(b).unwrap()).unwrap_or_default();
        let head = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            self.port,
            self.token,
            body.len()
        );
        s.write_all(head.as_bytes()).and_then(|_| s.write_all(&body)).map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        s.read_to_end(&mut out).map_err(|e| format!("no answer: {e}"))?;
        let split = out.windows(4).position(|w| w == b"\r\n\r\n").ok_or("bad answer")?;
        let status = String::from_utf8_lossy(&out[..split]).split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
        Ok((status, out[split + 4..].to_vec()))
    }

    /// A JSON answer, or the error it gives (with the exit code it means).
    fn try_json(&self, method: &str, path: &str, body: Option<&Value>, timeout: Duration) -> Result<Value, (i32, String)> {
        let (status, bytes) = self.request(method, path, body, timeout).map_err(|e| (if e == NOT_RUNNING { 2 } else { 1 }, e))?;
        let v: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        if status != 200 {
            let code = if status == 401 || status == 403 { 2 } else { 1 };
            return Err((code, v["error"].as_str().map_or_else(|| format!("HTTP {status}"), str::to_owned)));
        }
        Ok(v)
    }

    fn try_png(&self, path: &str) -> Result<Vec<u8>, String> {
        let (status, bytes) = self.request("GET", path, None, Duration::from_secs(60))?;
        if status != 200 {
            let v: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            return Err(v["error"].as_str().map_or_else(|| format!("HTTP {status}"), str::to_owned));
        }
        Ok(bytes)
    }

    fn json(&self, method: &str, path: &str, body: Option<&Value>) -> Value {
        self.json_timeout(method, path, body, Duration::from_secs(30))
    }

    fn json_timeout(&self, method: &str, path: &str, body: Option<&Value>, timeout: Duration) -> Value {
        self.try_json(method, path, body, timeout).unwrap_or_else(|(code, e)| fail(code, e))
    }

    fn png(&self, path: &str, out: &Path) {
        let bytes = self.try_png(path).unwrap_or_else(|e| fail(1, e));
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

fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn query(pairs: &[(&str, String)]) -> String {
    pairs.iter().map(|(k, v)| format!("{k}={}", enc(v))).collect::<Vec<_>>().join("&")
}

/// Seconds, or M:SS(.s), or H:MM:SS.
fn seconds(s: &str) -> Option<f64> {
    s.trim().split(':').try_fold(0.0, |acc, part| Some(acc * 60.0 + part.trim().parse::<f64>().ok()?))
}

/// M:SS.s
fn clock_text(t: f64) -> String {
    let t = t.max(0.0);
    let m = (t / 60.0).floor();
    format!("{}:{:04.1}", m as i64, t - m * 60.0)
}

/// A JSON file, with or without a byte order mark.
fn read_json(file: &str) -> Value {
    let text = std::fs::read_to_string(file).unwrap_or_else(|e| fail(1, format!("{file}: {e}")));
    serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap_or_else(|e| fail(1, format!("{file}: {e}")))
}

fn main() {
    let mut args = Args(std::env::args().skip(1).collect());
    let cmd = if args.0.is_empty() { "help".to_owned() } else { args.0.remove(0) };
    if matches!(cmd.as_str(), "help" | "-h" | "--help" | "/?") {
        print!("{HELP}");
        return;
    }
    if cmd == "mcp" {
        let port = args.opt("--port").and_then(|p| p.parse().ok());
        let token = args.opt("--token");
        args.done();
        mcp::serve(port, token);
        return;
    }
    if cmd == "open" {
        // Starts DuoPlayer when it is not running.
        let port = args.opt("--port").and_then(|p| p.parse().ok());
        let token = args.opt("--token");
        let files: Vec<String> = args
            .rest()
            .iter()
            .map(|f| std::path::absolute(f).map(|p| p.display().to_string()).unwrap_or_else(|_| f.clone()))
            .collect();
        let folder = matches!(files.as_slice(), [one] if Path::new(one).is_dir());
        if !folder && (files.is_empty() || files.len() > 2) {
            fail(1, "duo open VIDEO [VIDEO], duo open PROJECT.duo or duo open FOLDER");
        }
        print(&open_files(port, token, &files).unwrap_or_else(|(code, e)| fail(code, e)));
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
            let open = args.flag("--open");
            let item = item_arg(&mut args);
            args.done();
            let mut v = conn.json("GET", &comments_path(&item), None);
            if open {
                only_open(&mut v);
            }
            match (text, v["items"].as_array()) {
                (true, Some(items)) => {
                    for (i, it) in items.iter().enumerate() {
                        if i > 0 {
                            println!();
                        }
                        print_text(it);
                    }
                }
                (true, None) => print_text(&v),
                _ => print(&v),
            }
        }
        "items" => {
            let text = args.flag("--text");
            args.done();
            let v = conn.json("GET", "/v1/items", None);
            if !text {
                print(&v);
                return;
            }
            match v["folder"].as_str() {
                None => println!("No review folder is open."),
                Some(f) => println!("{f}: {} of {} done", v["done"], v["total"]),
            }
            for it in v["items"].as_array().into_iter().flatten() {
                let videos: Vec<&str> = it["videos"].as_array().into_iter().flatten().filter_map(|x| x["name"].as_str()).collect();
                println!(
                    "{} #{} [{}] {} - {} comments, {} open{} ({}){}{}{}{}",
                    if it["current"] == true { ">" } else { " " },
                    it["id"],
                    it["status"].as_str().unwrap_or("?"),
                    it["name"].as_str().unwrap_or(""),
                    it["comments"],
                    it["open"],
                    it["versions"].as_u64().map(|n| format!(", {n} versions")).unwrap_or_default(),
                    videos.join(" | "),
                    it["added_by"].as_str().map(|a| format!(" from {a}")).unwrap_or_default(),
                    it["agent"]["name"].as_str().map(|a| format!(", fixed by {a}")).unwrap_or_default(),
                    it["handed_over"]["state"].as_str().map(|s| format!(", HANDED OVER ({s})")).unwrap_or_default(),
                    if it["updated"].is_object() { ", updated, not looked at yet" } else { "" }
                );
            }
        }
        "item" => {
            let status = args.opt("--status");
            let id = args.rest();
            let [id] = id.as_slice() else { fail(1, "duo item ID [--status new|seen|done]") };
            match status {
                Some(s) => print(&conn.json("POST", &format!("/v1/items/{id}"), Some(&json!({ "status": s })))),
                None => print(&conn.json("POST", &format!("/v1/items/{id}/open"), None)),
            }
        }
        "assign" => {
            let folder = args.flag("--folder") | args.flag("--all");
            let nobody = args.flag("--nobody");
            let name = args.opt("--to");
            let session = args.opt("--session").map(|s| if s == "self" { own_session() } else { s });
            let id = args.rest();
            let path = match (folder, id.as_slice()) {
                (true, []) => "/v1/folder".to_owned(),
                (false, [id]) => format!("/v1/items/{id}"),
                _ => fail(1, "duo assign ITEM|--folder [--to NAME] [--session self|zerus://...] | --nobody"),
            };
            if !nobody && name.is_none() && session.is_none() {
                fail(1, "say who: --to NAME and/or --session self (or --nobody)");
            }
            let agent = if nobody { Value::Null } else { json!({ "name": name, "session": session }) };
            print(&conn.json("POST", &path, Some(&json!({ "agent": agent }))));
        }
        "take" => {
            let author = args.opt("--author").unwrap_or_default();
            let id = args.rest();
            let [id] = id.as_slice() else { fail(1, "duo take ITEM [--author NAME]") };
            print(&conn.json("POST", &format!("/v1/items/{id}"), Some(&json!({ "taken": true, "author": author }))));
        }
        "add" => {
            let name = args.opt("--name");
            let author = args.opt("--author");
            let open = args.flag("--open");
            let videos: Vec<String> = args.rest().iter().map(|f| std::path::absolute(f).map(|p| p.display().to_string()).unwrap_or_else(|_| f.clone())).collect();
            if videos.is_empty() || videos.len() > 2 {
                fail(1, "duo add VIDEO [VIDEO] [--name N] [--author NAME] [--open]");
            }
            let mut body = json!({ "videos": videos, "open": open });
            if let Some(n) = name {
                body["name"] = n.into();
            }
            if let Some(a) = author {
                body["author"] = a.into();
            }
            print(&conn.json("POST", "/v1/items", Some(&body)));
        }
        "shots" => shots(&conn, &mut args),
        "shot" => {
            let mut q = Vec::new();
            if let Some(i) = args.opt("--item") {
                q.push(("item", i));
            }
            if let Some(id) = args.opt("--comment") {
                q.push(("comment", id));
                if args.flag("--end") {
                    q.push(("at", "end".into()));
                }
            }
            if let Some(id) = args.opt("--beat") {
                q.push(("beat", id));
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
            if let Some(i) = args.num::<u64>("--item") {
                body["item"] = i.into();
            }
            if let Some(f) = args.opt("--frames") {
                let (a, b) = f.split_once(['-', ':', '–']).unwrap_or((&f, &f));
                let p = |s: &str| s.trim().parse::<i64>().unwrap_or_else(|_| fail(1, format!("--frames: {f}: use FROM-TO")));
                body["frames"] = json!([p(a), p(b)]);
            }
            if let Some(f) = args.num::<i64>("--frame") {
                body["frame"] = f.into();
            }
            for k in ["text", "color", "name", "author", "beat"] {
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
        "fixed" | "reopen" | "accept" | "reply" => {
            let item = args.num::<u64>("--item");
            let author = args.opt("--author");
            let mut note = args.opt("--note");
            let mut rest = args.rest();
            if cmd == "reply" {
                if rest.len() < 2 {
                    fail(1, "duo reply ID TEXT [--item N]");
                }
                note = Some(rest.split_off(1).join(" "));
            }
            if rest.is_empty() {
                fail(1, format!("duo {cmd} ID [ID...] [--note TEXT] [--item N]"));
            }
            let mut body = json!({});
            match cmd.as_str() {
                "fixed" => body["status"] = "fixed".into(),
                "reopen" => body["status"] = "open".into(),
                "accept" => body["status"] = "accepted".into(),
                _ => {}
            }
            if let Some(n) = note {
                body["note"] = n.replace("\\n", "\n").into();
            }
            if let Some(i) = item {
                body["item"] = i.into();
            }
            if let Some(a) = author {
                body["author"] = a.into();
            }
            for id in &rest {
                let id: u64 = id.parse().unwrap_or_else(|_| fail(1, format!("not a comment id: {id}")));
                conn.json("POST", &format!("/v1/comments/{id}"), Some(&body));
            }
            print(&json!({ "ok": true, "comments": rest }));
        }
        "version" => {
            let item = args.num::<u64>("--item");
            let author = args.opt("--author");
            let rest = args.rest();
            let [video] = rest.as_slice() else { fail(1, "duo version VIDEO [--item N] [--author NAME]") };
            let video = std::path::absolute(video).map(|p| p.display().to_string()).unwrap_or_else(|_| video.clone());
            let mut body = json!({ "video": video });
            if let Some(i) = item {
                body["item"] = i.into();
            }
            if let Some(a) = author {
                body["author"] = a.into();
            }
            print(&conn.json("POST", "/v1/versions", Some(&body)));
        }
        "compare" => {
            let item = args.num::<u64>("--item");
            let rest = args.rest();
            let [a, b] = rest.as_slice() else { fail(1, "duo compare VERSION_A VERSION_B [--item N]   e.g. duo compare v2 v3") };
            let mut body = json!({ "a": a, "b": b });
            if let Some(i) = item {
                body["item"] = i.into();
            }
            print(&conn.json("POST", "/v1/versions/show", Some(&body)));
        }
        "delete" => {
            let item = args.opt("--item");
            let id = args.rest();
            let [id] = id.as_slice() else { fail(1, "duo delete ID [--item ITEM]") };
            let q = item.map(|i| format!("?item={i}")).unwrap_or_default();
            print(&conn.json("DELETE", &format!("/v1/comments/{id}{q}"), None));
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
            if let Some(b) = args.opt("--beat") {
                body["beat"] = b.into();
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
        "beats" => beats_cmd(&conn, &mut args),
        "export" => {
            let mut body = json!({});
            if let Some(h) = args.num::<u64>("--height") {
                body["height"] = h.into();
            }
            if let Some(f) = args.num::<u64>("--fps") {
                body["fps"] = f.into();
            }
            if args.flag("--layers") {
                body["layers"] = true.into();
            }
            if args.flag("--no-layers") {
                body["layers"] = false.into();
            }
            if let Some(m) = args.opt("--mode") {
                body["mode"] = m.into();
            }
            let no_wait = args.flag("--no-wait");
            let rest = args.rest();
            let [out] = rest.as_slice() else { fail(1, "duo export OUT.mp4 [--height H] [--fps N] [--layers | --no-layers] [--mode M] [--no-wait]") };
            let out = std::env::current_dir().map(|d| d.join(out)).unwrap_or_else(|_| PathBuf::from(out));
            body["path"] = out.display().to_string().into();
            let started = conn.json("POST", "/v1/export", Some(&body));
            if no_wait {
                print(&started);
                return;
            }
            let id = started["id"].as_u64();
            let frames = started["frames"].as_u64().unwrap_or(0);
            eprintln!("exporting {} frames to {}", frames, out.display());
            let mut shown = 0;
            loop {
                std::thread::sleep(Duration::from_millis(1000));
                let e = conn.json("GET", "/v1/export", None);
                if e["id"].as_u64() != id {
                    continue;
                }
                if e["running"] == true {
                    let done = e["frames_done"].as_u64().unwrap_or(0);
                    if frames > 0 && done * 10 / frames > shown {
                        shown = done * 10 / frames;
                        eprintln!("{}%", shown * 10);
                    }
                    continue;
                }
                print(&e);
                if e["ok"] != true {
                    std::process::exit(1);
                }
                break;
            }
        }
        "beat" => {
            let mut body = json!({});
            if let Some(i) = args.num::<u64>("--item") {
                body["item"] = i.into();
            }
            if let Some(f) = args.opt("--frames") {
                let (a, b) = f.split_once(['-', ':', '–']).unwrap_or((&f, &f));
                let p = |s: &str| s.trim().parse::<i64>().unwrap_or_else(|_| fail(1, format!("--frames: {f}: use FROM-TO")));
                body["frames"] = json!([p(a), p(b)]);
            }
            if let Some(t) = args.opt("--time") {
                let (a, b) = t.split_once(['-', '–']).unwrap_or((&t, &t));
                let p = |s: &str| seconds(s).unwrap_or_else(|| fail(1, format!("--time: {t}: use FROM-TO in seconds or M:SS")));
                body["time"] = json!([p(a), p(b)]);
            }
            if args.flag("--not-found") || args.flag("--unlink") {
                body["frames"] = Value::Null;
            }
            for k in ["state", "note", "author"] {
                if let Some(v) = args.opt(&format!("--{k}")) {
                    body[k] = v.replace("\\n", "\n").into();
                }
            }
            let rest = args.rest();
            let [id] = rest.as_slice() else { fail(1, "duo beat ID [--frames FROM-TO | --time FROM-TO | --not-found] [--state ok|lost|broken|pending] [--note TEXT] [--item N]") };
            print(&conn.json("POST", &format!("/v1/beats/{}", enc(id)), Some(&body)));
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

/// The Zerus session this command runs in.
fn own_session() -> String {
    let out = std::process::Command::new(std::env::var_os("HGS_EXECUTABLE").unwrap_or_else(|| "hgs".into())).args(["self", "--json"]).output();
    let v: Value = out.ok().and_then(|o| serde_json::from_slice(&o.stdout).ok()).unwrap_or(Value::Null);
    match v["uri"].as_str() {
        Some(r) => r.to_owned(),
        None => fail(1, "--session self: this is not a Zerus session (hgs self --json gives no reference)"),
    }
}

/// `--item ID` or `--all`.
fn item_arg(args: &mut Args) -> Option<String> {
    if args.flag("--all") { Some("all".into()) } else { args.opt("--item") }
}

fn comments_path(item: &Option<String>) -> String {
    match item {
        Some(i) => format!("/v1/comments?{}", query(&[("item", i.clone())])),
        None => "/v1/comments".into(),
    }
}

fn shots(conn: &Conn, args: &mut Args) {
    let dir = PathBuf::from(args.opt("--out").unwrap_or_else(|| "duo-shots".into()));
    let ends = args.flag("--ends");
    let clean = args.flag("--clean");
    let open = args.flag("--open");
    let height = args.opt("--height");
    let item = item_arg(args);
    args.done();
    let dir = std::path::absolute(&dir).unwrap_or(dir);
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| fail(1, format!("{}: {e}", dir.display())));
    let mut v = conn.json("GET", &comments_path(&item), None);
    if open {
        only_open(&mut v);
    }
    if item.as_deref() == Some("all") {
        // A subfolder per clip that has comments.
        for it in v["items"].as_array_mut().into_iter().flatten() {
            if it["comments"].as_array().is_none_or(|c| c.is_empty()) {
                continue;
            }
            let id = it["item"]["id"].as_u64().unwrap_or(0);
            let name: String = it["item"]["name"].as_str().unwrap_or("").chars().map(|c| if c.is_alphanumeric() || "-_".contains(c) { c } else { '_' }).take(48).collect();
            let sub = dir.join(format!("{id}-{name}"));
            std::fs::create_dir_all(&sub).unwrap_or_else(|e| fail(1, format!("{}: {e}", sub.display())));
            item_shots(conn, it, &sub, Some(id), ends, clean, &height);
        }
    } else {
        let id = item.and_then(|i| i.parse().ok());
        item_shots(conn, &mut v, &dir, id, ends, clean, &height);
    }
    let file = dir.join("comments.json");
    std::fs::write(&file, serde_json::to_vec_pretty(&v).unwrap()).unwrap_or_else(|e| fail(1, format!("{}: {e}", file.display())));
    print(&v);
}

/// Saves the shots of the comments in `v` (one clip) to `dir`, adding their paths to `v`.
fn item_shots(conn: &Conn, v: &mut Value, dir: &Path, item: Option<u64>, ends: bool, clean: bool, height: &Option<String>) {
    let loaded: Vec<String> = v["videos"].as_array().into_iter().flatten().filter(|x| x["frames"].is_u64()).filter_map(|x| x["id"].as_str().map(str::to_owned)).collect();
    let extra = |q: &mut Vec<(&str, String)>| {
        if let Some(h) = height {
            q.push(("height", h.clone()));
        }
        if let Some(i) = item {
            q.push(("item", i.to_string()));
        }
    };
    for c in v["comments"].as_array_mut().into_iter().flatten() {
        // A comment on a version not on screen has no video to take a shot of.
        let Some(video) = c["video"].as_str().map(str::to_owned) else { continue };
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
}

/// Keeps the comments still to fix.
fn only_open(v: &mut Value) {
    let keep = |c: &mut Value| {
        if let Some(a) = c["comments"].as_array_mut() {
            a.retain(|x| x["status"] == "open");
        }
    };
    match v["items"].as_array_mut() {
        Some(items) => items.iter_mut().for_each(keep),
        None => keep(v),
    }
}

fn print_text(v: &Value) {
    if let Some(it) = v.get("item").filter(|i| i.is_object()) {
        println!("Item #{} {} [{}]", it["id"], it["name"].as_str().unwrap_or(""), it["status"].as_str().unwrap_or("?"));
    }
    for video in v["videos"].as_array().into_iter().flatten().filter(|x| x["open"].as_bool() != Some(false)) {
        if !video["width"].is_u64() {
            let why = if video["missing"] == true { "file not found" } else { "not loaded" };
            println!("Video {}: {} ({why})", video["id"].as_str().unwrap_or("?"), video["name"].as_str().unwrap_or(""));
            continue;
        }
        println!(
            "Video {}{}: {} ({}x{}, {} fps, {} frames)",
            video["id"].as_str().unwrap_or("?"),
            video["version"].as_str().map(|v| format!(" ({v})")).unwrap_or_default(),
            video["name"].as_str().unwrap_or(""),
            video["width"],
            video["height"],
            video["fps"],
            video["frames"]
        );
    }
    let versions: Vec<String> = v["versions"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|x| format!("{}{}", x["label"].as_str().unwrap_or("?"), x["shown"].as_str().map(|s| format!(" (in {s})")).unwrap_or_default()))
        .collect();
    if !versions.is_empty() {
        println!("Versions: {}", versions.join(", "));
    }
    let comments = v["comments"].as_array().cloned().unwrap_or_default();
    if comments.is_empty() {
        println!("No comments.");
    }
    for c in comments {
        let kinds: Vec<&str> = c["marks"].as_array().into_iter().flatten().filter_map(|m| m["type"].as_str()).collect();
        let video = match (c["video"].as_str(), c["version"].as_str()) {
            (Some(v), Some(l)) => format!("{v} ({l})"),
            (Some(v), None) => v.to_owned(),
            (None, Some(l)) => format!("{l}, not shown"),
            (None, None) => "?".to_owned(),
        };
        println!(
            "#{} [{}] {} frames {}-{} by {}: {}{}",
            c["id"],
            c["status"].as_str().unwrap_or("open"),
            video,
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
        for m in c["marks"].as_array().into_iter().flatten().filter(|m| m["type"] == "basis") {
            let t = |k: &str| m[k].as_str().unwrap_or("?").to_owned();
            println!("    3D basis at {}: {} axes ({}); on the picture: {}", m["points"][0], t("system"), t("axis_meaning"), t("on_picture"));
        }
        for r in c["replies"].as_array().into_iter().flatten() {
            println!("    > {}: {}", r["author"].as_str().unwrap_or("?"), r["text"].as_str().unwrap_or(""));
        }
    }
}

fn beats_cmd(conn: &Conn, args: &mut Args) {
    match args.0.first().map(String::as_str) {
        Some("import") => {
            args.0.remove(0);
            let replace = args.flag("--replace");
            let item = args.num::<u64>("--item");
            let rest = args.rest();
            let [file] = rest.as_slice() else { fail(1, "duo beats import FILE.json [--replace] [--item N]") };
            let mut body = json!({ "events": read_json(file), "replace": replace });
            if let Some(i) = item {
                body["item"] = i.into();
            }
            print(&conn.json("POST", "/v1/beats", Some(&body)));
        }
        Some("compare") => {
            args.0.remove(0);
            let mut body = json!({});
            if let Some(g) = args.opt("--gaps") {
                body["gaps"] = g.into();
            }
            if let Some(c) = args.num::<f64>("--cap") {
                body["cap"] = c.into();
            }
            if args.flag("--problems") {
                body["problems"] = true.into();
            }
            if args.flag("--all") {
                body["problems"] = false.into();
                body["beats"] = Value::Null;
                body["beat"] = Value::Null;
            }
            if let Some(b) = args.opt("--beats") {
                body["beats"] = b.into();
            }
            if let Some(b) = args.opt("--beat") {
                body["beat"] = b.into();
            }
            let rest = args.rest();
            match rest.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
                [] => {}
                ["on"] => body["on"] = true.into(),
                ["off"] => body["on"] = false.into(),
                _ => fail(1, "duo beats compare [on|off] [--gaps fit|cut|keep] [--cap N] [--problems | --all] [--beats IDS] [--beat ID]"),
            }
            if body.as_object().is_some_and(|o| o.is_empty()) {
                print(&conn.json("GET", "/v1/compare", None));
            } else {
                print(&conn.json("POST", "/v1/compare", Some(&body)));
            }
        }
        Some("sync") => {
            args.0.remove(0);
            let rest = args.rest();
            let body = match rest.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
                [] => json!({}),
                ["on"] => json!({ "on": true }),
                ["off"] => json!({ "on": false }),
                _ => fail(1, "duo beats sync [on|off]"),
            };
            print(&conn.json("POST", "/v1/beats/sync", Some(&body)));
        }
        _ => {
            let text = args.flag("--text");
            let report = args.opt("--report");
            let out = args.opt("--out");
            let height = args.opt("--height");
            let item = args.opt("--item");
            args.done();
            let path = match &item {
                Some(i) => format!("/v1/beats?{}", query(&[("item", i.clone())])),
                None => "/v1/beats".into(),
            };
            let v = conn.json("GET", &path, None);
            match report.as_deref() {
                Some("md") => beats_report(conn, &v, item, out, height),
                Some(other) => fail(1, format!("--report {other}: only md")),
                None if text => print_beats(&v),
                None => print(&v),
            }
        }
    }
}

/// "frames 240–479 (0:08.0–0:16.0)"
fn range_text(frames: &Value, time: &Value) -> String {
    let f = |i: usize| frames[i].as_i64().map_or("?".into(), |x| x.to_string());
    let t = match (time[0].as_f64(), time[1].as_f64()) {
        (Some(a), Some(b)) => format!(" ({}–{})", clock_text(a), clock_text(b)),
        _ => String::new(),
    };
    format!("frames {}–{}{t}", f(0), f(1))
}

fn b_text(b: &Value) -> String {
    if b["b"].is_array() {
        range_text(&b["b"], &b["b_time"])
    } else if b["b_expected"].is_array() {
        format!("not found; expected in {}", range_text(&b["b_expected"], &b["b_expected_time"]))
    } else {
        "not found".into()
    }
}

fn print_beats(v: &Value) {
    let c = &v["counts"];
    let name = v["item"]["name"].as_str().map(|n| format!(" of {n}")).unwrap_or_default();
    println!(
        "Beats{name}: {} - {} there, {} lost, {} broken, {} not checked. Sync {}.",
        c["total"], c["ok"], c["lost"], c["broken"], c["pending"], if v["sync"] == true { "on" } else { "off" }
    );
    for b in v["beats"].as_array().into_iter().flatten() {
        println!("{} [{}] A {} | B {}", b["id"].as_str().unwrap_or("?"), b["state"].as_str().unwrap_or("?"), range_text(&b["a"], &b["a_time"]), b_text(b));
        if let Some(t) = b["text"].as_str().filter(|t| !t.is_empty()) {
            println!("    {t}");
        }
        if let Some(n) = b["note"].as_str() {
            println!("    > {}: {n}", b["by"].as_str().unwrap_or("?"));
        }
    }
}

/// The beats as Markdown: what is lost or broken, with pictures when written to a file, then
/// every beat.
fn beats_report(conn: &Conn, v: &Value, item: Option<String>, out: Option<String>, height: Option<String>) {
    use std::fmt::Write as _;
    let comments = conn.json("GET", &comments_path(&item), None);
    let comment = |id: u64| comments["comments"].as_array().into_iter().flatten().find(|c| c["id"].as_u64() == Some(id)).cloned();
    let file = out.map(|f| std::path::absolute(&f).unwrap_or_else(|_| PathBuf::from(f)));
    let cell = |s: &str| s.replace('|', "\\|").replace('\n', " ");
    let mut md = String::new();
    let name = v["item"]["name"].as_str().map(|n| format!(": {n}")).unwrap_or_default();
    let _ = writeln!(md, "# Beats{name}\n");
    let video = |i: usize| v["videos"][i]["name"].as_str().unwrap_or("-").to_owned();
    let _ = writeln!(md, "A (reference): {} · B: {}\n", video(0), video(1));
    let c = &v["counts"];
    let _ = writeln!(md, "**{} there · {} lost · {} broken · {} not checked**, of {}\n", c["ok"], c["lost"], c["broken"], c["pending"], c["total"]);
    let beats: Vec<&Value> = v["beats"].as_array().into_iter().flatten().collect();
    let problems: Vec<&&Value> = beats.iter().filter(|b| matches!(b["state"].as_str(), Some("lost") | Some("broken"))).collect();
    if !problems.is_empty() {
        let _ = writeln!(md, "## Lost and broken\n");
    }
    for b in problems {
        let id = b["id"].as_str().unwrap_or("?");
        let kind = b["kind"].as_str().filter(|k| !k.is_empty()).map(|k| format!(" · {k}")).unwrap_or_default();
        let _ = writeln!(md, "### {id} — {}{kind}\n", b["state"].as_str().unwrap_or("?"));
        if let Some(t) = b["text"].as_str().filter(|t| !t.is_empty()) {
            let _ = writeln!(md, "Anchor: {t}\n");
        }
        let _ = writeln!(md, "- A: {}", range_text(&b["a"], &b["a_time"]));
        let _ = writeln!(md, "- B: {}", b_text(b));
        if let Some(n) = b["note"].as_str() {
            let _ = writeln!(md, "- Note ({}): {n}", b["by"].as_str().unwrap_or("?"));
        }
        for cid in b["comments"].as_array().into_iter().flatten().filter_map(Value::as_u64) {
            let Some(cm) = comment(cid) else { continue };
            let text = cm["text"].as_str().filter(|t| !t.is_empty()).unwrap_or(cm["name"].as_str().unwrap_or(""));
            let _ = writeln!(
                md,
                "- Comment #{cid} on {}, frames {}–{} ({}, by {}): {}",
                cm["video"].as_str().unwrap_or("?"),
                cm["frames"][0],
                cm["frames"][1],
                cm["status"].as_str().unwrap_or("open"),
                cm["author"].as_str().unwrap_or("user"),
                text.replace('\n', " ")
            );
        }
        if let Some(dir) = file.as_ref().and_then(|f| f.parent()) {
            let safe: String = id.chars().map(|c| if c.is_alphanumeric() || "-_".contains(c) { c } else { '_' }).collect();
            let rel = format!("img/beat-{safe}.png");
            let mut q = vec![("beat", id.to_owned()), ("height", height.clone().unwrap_or_else(|| "540".into()))];
            if let Some(i) = &item {
                q.push(("item", i.clone()));
            }
            match conn.try_png(&format!("/v1/shot?{}", query(&q))) {
                Ok(png) => {
                    let path = dir.join(&rel);
                    let _ = std::fs::create_dir_all(path.parent().unwrap());
                    std::fs::write(&path, png).unwrap_or_else(|e| fail(1, format!("{}: {e}", path.display())));
                    let _ = writeln!(md, "\n![{id}: A | B]({rel})");
                }
                Err(e) => {
                    let _ = writeln!(md, "\n(no picture: {e})");
                }
            }
        }
        let _ = writeln!(md);
    }
    let _ = writeln!(md, "## All beats\n");
    let _ = writeln!(md, "| Beat | State | A | B | Anchor |");
    let _ = writeln!(md, "|---|---|---|---|---|");
    for b in &beats {
        let frames = |k: &str| match (b[k][0].as_i64(), b[k][1].as_i64()) {
            (Some(x), Some(y)) => format!("{x}–{y}"),
            _ => "—".into(),
        };
        let bcol = if b["b"].is_array() { frames("b") } else { "not found".into() };
        let _ = writeln!(md, "| {} | {} | {} | {} | {} |", b["id"].as_str().unwrap_or("?"), b["state"].as_str().unwrap_or("?"), frames("a"), bcol, cell(b["text"].as_str().unwrap_or("")));
    }
    match file {
        Some(f) => {
            if let Some(d) = f.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            std::fs::write(&f, &md).unwrap_or_else(|e| fail(1, format!("{}: {e}", f.display())));
            print(&json!({ "ok": true, "file": f.display().to_string(), "counts": v["counts"] }));
        }
        None => print!("{md}"),
    }
}
