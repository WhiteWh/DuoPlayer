//! `duo mcp`: DuoPlayer's API as a Model Context Protocol server over stdio, so an agent
//! (Claude Code, Codex and the like) gets its tools without reading the command line help.
//!
//! Messages are JSON-RPC 2.0, one per line. Each tool call runs on a thread of its own: waiting
//! for the user can take minutes, and other requests keep being answered meanwhile.

use std::io::{BufRead, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{Conn, NOT_RUNNING, enc, open_files, query};

const VERSIONS: &[&str] = &["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"];
const LATEST: &str = "2025-06-18";

const INSTRUCTIONS: &str = "DuoPlayer is the video player a person uses to review animation renders: they play \
videos (A and B side by side or overlaid, or one) and leave comments, drawings and text on frame ranges, then press \
\"Send to agent\". Typical loop: wait_for_user; get_comments with status \"open\"; get_shot for each comment to see \
what is meant; fix the animation and render a NEW file next to the old one named NAME_v2.mp4, NAME_v3.mp4... (image \
sequences work too: NAME_v2_0001.png... or a folder NAME_v2 of numbered frames, PNG/JPG/EXR; pass any frame; in a \
review folder it is picked up as the next version and shown as B next to the one before it as A; elsewhere call \
add_version); then set_comment_status \"fixed\" with a note on what you changed. The person checks and accepts or \
reopens. Points are fractions of the frame: [0,0] top left, [1,1] bottom right. \
QA of a recording against a reference: beats are the events video A (the reference) must show, in order; import_beats \
puts them on A from a list of events, get_beats lists them with where each one should be on B (b_expected), seek or \
get_shot with beat shows it, set_beat records where it is on B (a range with slack) and whether it is ok, lost or \
broken; add_comment with beat explains a problem on either video; beat_compare shows the person the diff beat by \
beat (each beat starting together on A and B, B fitted to A's pace, a lost beat outlined where it should be).";

type Out = Arc<Mutex<std::io::Stdout>>;

fn send(out: &Out, msg: &Value) {
    let mut o = out.lock().unwrap_or_else(|e| e.into_inner());
    let _ = writeln!(o, "{msg}");
    let _ = o.flush();
}

pub fn serve(port: Option<u16>, token: Option<String>) {
    let out: Out = Arc::new(Mutex::new(std::io::stdout()));
    let author = Arc::new(Mutex::new(String::from("agent")));
    let stdin = std::io::stdin();
    let mut calls = Vec::new();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                send(&out, &json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": e.to_string() } }));
                continue;
            }
        };
        let id = msg.get("id").cloned();
        let method = msg["method"].as_str().unwrap_or("").to_owned();
        let Some(id) = id else { continue }; // a notification
        let reply = |result: Result<Value, (i64, String)>| match result {
            Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
            Err((code, m)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": m } }),
        };
        match method.as_str() {
            "initialize" => {
                let asked = msg["params"]["protocolVersion"].as_str().unwrap_or(LATEST);
                let version = if VERSIONS.contains(&asked) { asked } else { LATEST };
                if let Some(name) = msg["params"]["clientInfo"]["name"].as_str().filter(|n| !n.trim().is_empty()) {
                    *author.lock().unwrap() = name.chars().take(40).collect();
                }
                send(
                    &out,
                    &reply(Ok(json!({
                        "protocolVersion": version,
                        "capabilities": { "tools": { "listChanged": false } },
                        "serverInfo": { "name": "duoplayer", "title": "DuoPlayer", "version": env!("CARGO_PKG_VERSION") },
                        "instructions": INSTRUCTIONS,
                    }))),
                );
            }
            "ping" => send(&out, &reply(Ok(json!({})))),
            "tools/list" => send(&out, &reply(Ok(json!({ "tools": tools() })))),
            "tools/call" => {
                let (out, author, token) = (out.clone(), author.lock().unwrap().clone(), token.clone());
                let params = msg["params"].clone();
                calls.retain(|c: &std::thread::JoinHandle<()>| !c.is_finished());
                calls.push(std::thread::spawn(move || {
                    let name = params["name"].as_str().unwrap_or("").to_owned();
                    let args = params.get("arguments").cloned().unwrap_or(json!({}));
                    let result = if name == "open" {
                        // Starts DuoPlayer when it is not running.
                        open_tool(port, token, &args)
                    } else {
                        match Conn::locate(port, token) {
                            Ok(conn) => call(&conn, &name, &args, &author),
                            Err(e) => Err(e),
                        }
                        .map_err(|e| if e == NOT_RUNNING { format!("{e}. The open tool starts it on a video, a project or a folder.") } else { e })
                    };
                    let result = match result {
                        Ok(content) => json!({ "content": content, "isError": false }),
                        Err(e) => json!({ "content": [{ "type": "text", "text": e }], "isError": true }),
                    };
                    send(&out, &json!({ "jsonrpc": "2.0", "id": id, "result": result }));
                }));
            }
            _ => send(&out, &reply(Err((-32601, format!("unknown method {method}"))))),
        }
    }
    // Input closed: answer the calls still running before leaving.
    for c in calls {
        let _ = c.join();
    }
}

fn text(v: &Value) -> Vec<Value> {
    vec![json!({ "type": "text", "text": serde_json::to_string_pretty(v).unwrap_or_default() })]
}

fn get(conn: &Conn, path: &str) -> Result<Value, String> {
    conn.try_json("GET", path, None, Duration::from_secs(30)).map_err(|(_, e)| e)
}

fn post(conn: &Conn, path: &str, body: &Value) -> Result<Value, String> {
    conn.try_json("POST", path, Some(body), Duration::from_secs(30)).map_err(|(_, e)| e)
}

/// Copies the listed keys that are set from `args` into a JSON object.
fn pick(args: &Value, keys: &[&str]) -> Value {
    let mut o = serde_json::Map::new();
    for k in keys {
        if let Some(v) = args.get(*k).filter(|v| !v.is_null()) {
            o.insert((*k).to_owned(), v.clone());
        }
    }
    Value::Object(o)
}

fn item_query(args: &Value) -> Option<String> {
    match &args["item"] {
        Value::Number(n) => Some(n.to_string()),
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

fn call(conn: &Conn, name: &str, args: &Value, author: &str) -> Result<Vec<Value>, String> {
    match name {
        "status" => Ok(text(&get(conn, "/v1/status")?)),
        "get_comments" => {
            let path = match item_query(args) {
                Some(i) => format!("/v1/comments?{}", query(&[("item", i)])),
                None => "/v1/comments".into(),
            };
            let mut v = get(conn, &path)?;
            let status = args["status"].as_str().unwrap_or("all");
            if status != "all" {
                let keep = |c: &mut Value| {
                    if let Some(a) = c["comments"].as_array_mut() {
                        a.retain(|x| x["status"] == status);
                    }
                };
                match v["items"].as_array_mut() {
                    Some(items) => items.iter_mut().for_each(keep),
                    None => keep(&mut v),
                }
            }
            Ok(text(&v))
        }
        "get_shot" => {
            let mut q: Vec<(&str, String)> = Vec::new();
            if let Some(i) = item_query(args) {
                q.push(("item", i));
            }
            if let Some(c) = args["comment"].as_u64() {
                q.push(("comment", c.to_string()));
                if args["at_end"] == true {
                    q.push(("at", "end".into()));
                }
            }
            if let Some(b) = args["beat"].as_str() {
                q.push(("beat", b.into()));
                if args["at_end"] == true {
                    q.push(("at", "end".into()));
                }
            }
            if let Some(v) = args["video"].as_str() {
                q.push(("video", v.into()));
            }
            if let Some(f) = args["frame"].as_i64() {
                q.push(("frame", f.to_string()));
            }
            if let Some(l) = args["layers"].as_str() {
                q.push(("layers", l.into()));
            }
            q.push(("height", args["height"].as_u64().unwrap_or(540).clamp(64, 2160).to_string()));
            let png = conn.try_png(&format!("/v1/shot?{}", query(&q)))?;
            let what = q.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(", ");
            Ok(vec![json!({ "type": "image", "data": base64(&png), "mimeType": "image/png" }), json!({ "type": "text", "text": format!("Frame: {what}") })])
        }
        "add_comment" => {
            let mut body = pick(args, &["video", "frames", "frame", "text", "at", "color", "size", "name", "item", "marks", "beat"]);
            body["author"] = args["author"].as_str().unwrap_or(author).into();
            Ok(text(&post(conn, "/v1/comments", &body)?))
        }
        "set_comment_status" => {
            let id = args["id"].as_u64().ok_or("id: the comment's id")?;
            let mut body = pick(args, &["status", "note", "item"]);
            body["author"] = author.into();
            Ok(text(&post(conn, &format!("/v1/comments/{id}"), &body)?))
        }
        "delete_comment" => {
            let id = args["id"].as_u64().ok_or("id: the comment's id")?;
            let q = item_query(args).map(|i| format!("?item={i}")).unwrap_or_default();
            Ok(text(&conn.try_json("DELETE", &format!("/v1/comments/{id}{q}"), None, Duration::from_secs(30)).map_err(|(_, e)| e)?))
        }
        "wait_for_user" => {
            let timeout = args["timeout_seconds"].as_f64().unwrap_or(600.0).clamp(1.0, 3600.0);
            let handoff = get(conn, "/v1/status")?["handoff"].as_u64().unwrap_or(0);
            let start = Instant::now();
            loop {
                let left = (timeout - start.elapsed().as_secs_f64()).clamp(0.0, 300.0);
                let q = query(&[("handoff", handoff.to_string()), ("timeout", format!("{left:.1}"))]);
                let v = conn.try_json("GET", &format!("/v1/wait?{q}"), None, Duration::from_secs_f64(left + 30.0)).map_err(|(_, e)| e)?;
                if v["sent"] == true {
                    return Ok(text(&json!({ "sent": true, "items": v["items"], "next": "take_item for each of items (clips handed over), then get_comments with status \"open\" (and item)" })));
                }
                if start.elapsed().as_secs_f64() >= timeout {
                    return Ok(text(&json!({ "sent": false, "timeout": true })));
                }
            }
        }
        "list_items" => Ok(text(&get(conn, "/v1/items")?)),
        "open_item" => {
            let id = args["id"].as_u64().ok_or("id: the clip's id")?;
            Ok(text(&post(conn, &format!("/v1/items/{id}/open"), &json!({}))?))
        }
        "set_item_status" => {
            let id = args["id"].as_u64().ok_or("id: the clip's id")?;
            Ok(text(&post(conn, &format!("/v1/items/{id}"), &pick(args, &["status"]))?))
        }
        "take_item" => {
            let id = args["id"].as_u64().ok_or("id: the clip's id")?;
            Ok(text(&post(conn, &format!("/v1/items/{id}"), &json!({ "taken": true, "author": args["author"].as_str().unwrap_or(author) }))?))
        }
        "assign_agent" => {
            let path = match args["id"].as_u64() {
                Some(id) => format!("/v1/items/{id}"),
                None => "/v1/folder".into(),
            };
            let agent = if args["nobody"] == true { Value::Null } else { pick(args, &["name", "session"]) };
            Ok(text(&post(conn, &path, &json!({ "agent": agent }))?))
        }
        "add_item" => {
            let mut body = pick(args, &["videos", "name", "open"]);
            body["author"] = author.into();
            Ok(text(&post(conn, "/v1/items", &body)?))
        }
        "add_version" => {
            let mut body = pick(args, &["video", "item"]);
            body["author"] = author.into();
            Ok(text(&post(conn, "/v1/versions", &body)?))
        }
        "compare_versions" => Ok(text(&post(conn, "/v1/versions/show", &pick(args, &["a", "b", "item"]))?)),
        "reload" => Ok(text(&post(conn, "/v1/reload", &json!({}))?)),
        "seek" => Ok(text(&post(conn, "/v1/seek", &pick(args, &["video", "frame", "time", "beat"]))?)),
        "get_beats" => {
            let path = match item_query(args) {
                Some(i) => format!("/v1/beats?{}", query(&[("item", i)])),
                None => "/v1/beats".into(),
            };
            Ok(text(&get(conn, &path)?))
        }
        "import_beats" => {
            let events = match (args["file"].as_str(), args.get("events").filter(|v| !v.is_null())) {
                (Some(f), _) => {
                    let t = std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}"))?;
                    serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).map_err(|e| format!("{f}: {e}"))?
                }
                (None, Some(v)) => v.clone(),
                (None, None) => return Err("give file (a JSON list of events) or events".into()),
            };
            let mut body = pick(args, &["replace", "item"]);
            body["events"] = events;
            Ok(text(&post(conn, "/v1/beats", &body)?))
        }
        "set_beat" => {
            let id = args["id"].as_str().ok_or("id: the beat's id")?;
            let mut body = pick(args, &["frames", "time", "state", "note", "item"]);
            if args["not_found"] == true {
                body["frames"] = Value::Null;
            }
            body["author"] = author.into();
            Ok(text(&post(conn, &format!("/v1/beats/{}", enc(id)), &body)?))
        }
        "beat_sync" => Ok(text(&post(conn, "/v1/beats/sync", &pick(args, &["on"]))?)),
        "export_video" => {
            let mut body = pick(args, &["path", "height", "fps", "layers", "mode"]);
            if body["path"].as_str().is_none_or(|p| p.trim().is_empty()) {
                return Err("path: the full path of the MP4 to write".into());
            }
            if body.get("mode").is_none() {
                body.as_object_mut().unwrap().remove("mode");
            }
            let started = post(conn, "/v1/export", &body)?;
            let id = started["id"].as_u64();
            // Waits for it, up to an hour.
            for _ in 0..3600 {
                std::thread::sleep(std::time::Duration::from_secs(1));
                let e = get(conn, "/v1/export")?;
                if e["id"].as_u64() == id && e["running"] != true {
                    return if e["ok"] == true { Ok(text(&e)) } else { Err(e["error"].as_str().unwrap_or("the export failed").to_owned()) };
                }
            }
            Err("the export is still running after an hour: see GET /v1/export".into())
        }
        "beat_compare" => {
            // Here null means "none": all beats again.
            let body: serde_json::Map<String, Value> =
                ["on", "gaps", "cap", "problems", "beats", "beat"].iter().filter_map(|k| args.get(*k).map(|v| ((*k).to_owned(), v.clone()))).collect();
            Ok(text(&post(conn, "/v1/compare", &Value::Object(body))?))
        }
        other => Err(format!("unknown tool {other}")),
    }
}

fn open_tool(port: Option<u16>, token: Option<String>, args: &Value) -> Result<Vec<Value>, String> {
    let mut files: Vec<String> = args["files"].as_array().into_iter().flatten().filter_map(|f| f.as_str().map(str::to_owned)).collect();
    if let Some(folder) = args["folder"].as_str().filter(|f| !f.is_empty()) {
        files = vec![folder.to_owned()];
    }
    if files.is_empty() || files.len() > 2 {
        return Err("give files (one or two videos, or a .duo project) or folder".into());
    }
    open_files(port, token, &files).map(|v| text(&v)).map_err(|(_, e)| e)
}

fn tools() -> Vec<Value> {
    let item = json!({ "type": "integer", "description": "A clip of the open review folder (see list_items); default: what is on screen" });
    let video = json!({ "type": "string", "enum": ["A", "B"] });
    let point = json!({ "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2 });
    let ro = json!({ "readOnlyHint": true, "openWorldHint": false });
    let rw = json!({ "readOnlyHint": false, "destructiveHint": false, "openWorldHint": false });
    let tool = |name: &str, title: &str, description: &str, properties: Value, required: &[&str], annotations: &Value| {
        json!({
            "name": name,
            "title": title,
            "description": description,
            "inputSchema": { "type": "object", "properties": properties, "required": required },
            "annotations": annotations,
        })
    };
    vec![
        tool("status", "App status", "DuoPlayer's state: the videos on screen (A, B: file, size, fps, frames, trim, version), the view, the review folder and clip on screen.", json!({}), &[], &ro),
        tool(
            "get_comments",
            "Read comments",
            "The person's comments: id, video A/B, version, status (open: to fix; fixed: you fixed it, the person checks; accepted), frame range and time, text, shapes (points are 0..1 of the frame, points_px pixels; a shape of type basis is the 3D pose expected at that point: axes in the camera's space, axis_meaning says which is forward, right and up), replies. Also the videos and versions.",
            json!({
                "item": { "type": ["integer", "string"], "description": "A clip id of the review folder, or \"all\" for every clip; default: what is on screen" },
                "status": { "type": "string", "enum": ["open", "fixed", "accepted", "all"], "description": "Only comments with this status (default all)" }
            }),
            &[],
            &ro,
        ),
        tool(
            "get_shot",
            "Frame as an image",
            "A frame as PNG: the frame a comment starts (or ends) on with the comment drawn, any frame of video A or B, or a beat's first frame on A and B side by side.",
            json!({
                "comment": { "type": "integer", "description": "A comment's id: its first frame, with it drawn" },
                "beat": { "type": "string", "description": "A beat's id: its first frame on A and on B side by side (B where it should be when not found there); with video, on that one only" },
                "at_end": { "type": "boolean", "description": "With comment or beat: its last frame instead" },
                "video": video, "frame": { "type": "integer" },
                "layers": { "type": "string", "enum": ["only", "all", "none"], "description": "Which comments to draw (default: that comment only; all for a plain frame)" },
                "height": { "type": "integer", "description": "Image height in pixels (default 540)" },
                "item": item
            }),
            &[],
            &ro,
        ),
        tool(
            "add_comment",
            "Add a comment",
            "Adds your own comment (a layer) on video A or B for a frame range: text in a box and/or shapes. Returns its id.",
            json!({
                "video": video,
                "frames": { "type": "array", "items": { "type": "integer" }, "minItems": 2, "maxItems": 2, "description": "First and last frame" },
                "frame": { "type": "integer", "description": "One frame (instead of frames); default: the frame on screen" },
                "text": { "type": "string" }, "at": point, "color": { "type": "string", "description": "#rrggbb" },
                "size": { "type": "number", "description": "Text height or line width, fraction of the video height" },
                "name": { "type": "string" },
                "marks": { "type": "array", "items": { "type": "object", "properties": {
                    "type": { "type": "string", "enum": ["arrow", "line", "rect", "ellipse", "pen", "text"] },
                    "points": { "type": "array", "items": point }, "color": { "type": "string" }, "width": { "type": "number" }, "text": { "type": "string" }
                }, "required": ["type", "points"] } },
                "beat": { "type": "string", "description": "The beat it is about; without frames it lies on the beat's frames on that video" },
                "item": item
            }),
            &["video"],
            &rw,
        ),
        tool(
            "set_comment_status",
            "Mark fixed / reply",
            "Sets a comment's status (fixed once you changed the animation; the person then accepts or reopens it) and/or adds a note: what you did, or a question.",
            json!({
                "id": { "type": "integer" },
                "status": { "type": "string", "enum": ["fixed", "open", "accepted"] },
                "note": { "type": "string" },
                "item": item
            }),
            &["id"],
            &rw,
        ),
        tool("delete_comment", "Delete a comment", "Removes a comment.", json!({ "id": { "type": "integer" }, "item": item }), &["id"], &json!({ "destructiveHint": true, "openWorldHint": false })),
        tool(
            "wait_for_user",
            "Wait for the person",
            "Waits until the person sends their comments for fixes in DuoPlayer, or the timeout; returns at once if they did while nobody waited. items: the clips handed over.",
            json!({ "timeout_seconds": { "type": "number", "description": "Default 600, at most 3600" } }),
            &[],
            &ro,
        ),
        tool("list_items", "Review folder clips", "The clips of the open review folder: id, name, status (new, seen, done), comments, open comments, versions, videos, agent (who fixes it), handed_over (sent, delivered, taken: waiting for fixes), updated (what changed since the person last opened it).", json!({}), &[], &ro),
        tool(
            "take_item",
            "Start fixing a clip",
            "Tells the person that you are at work on a clip handed over. A new version or a comment marked fixed ends it: the clip then says \"Updated by agent\" until the person opens it.",
            json!({ "id": { "type": "integer" }, "author": { "type": "string", "description": "Who is at work on it (default: you)" } }),
            &["id"],
            &rw,
        ),
        tool(
            "assign_agent",
            "Who fixes a clip",
            "Sets who fixes a clip, or (without id) every clip of the folder that has no agent of its own: the person gets a button \"Send for fixes: NAME\". With a Zerus session the comments are sent into it.",
            json!({
                "id": { "type": "integer", "description": "The clip; none: the whole folder" },
                "name": { "type": "string" },
                "session": { "type": "string", "description": "zerus://session?... (yours: hgs self --json)" },
                "nobody": { "type": "boolean", "description": "Take the assignment away" }
            }),
            &[],
            &rw,
        ),
        tool("open_item", "Show a clip", "Shows a clip of the review folder to the person.", json!({ "id": { "type": "integer" } }), &["id"], &rw),
        tool(
            "set_item_status",
            "Clip status",
            "Sets a clip's status in the review folder.",
            json!({ "id": { "type": "integer" }, "status": { "type": "string", "enum": ["new", "seen", "done"] } }),
            &["id", "status"],
            &rw,
        ),
        tool(
            "add_item",
            "Add a clip",
            "Adds a clip of one or two videos (A, B: e.g. before and after) to the review folder.",
            json!({ "videos": { "type": "array", "items": { "type": "string" }, "minItems": 1, "maxItems": 2, "description": "Absolute paths" }, "name": { "type": "string" }, "open": { "type": "boolean" } }),
            &["videos"],
            &rw,
        ),
        tool(
            "add_version",
            "Add a version",
            "Adds a new render as the next version of the video: shown as B next to the version before it as A; the comments stay on the version they were made on. Not needed for files named NAME_vN in a review folder.",
            json!({ "video": { "type": "string", "description": "Absolute path of the new render: a video, or any frame of an image sequence" }, "item": item }),
            &["video"],
            &rw,
        ),
        tool(
            "compare_versions",
            "Compare versions",
            "Shows two versions as A and B.",
            json!({ "a": { "type": "string", "description": "Label (v2) or id" }, "b": { "type": "string" }, "item": item }),
            &[],
            &rw,
        ),
        tool(
            "open",
            "Open videos or a folder",
            "Opens one or two videos (A, B) or a .duo project, or a folder of clips to review. Starts DuoPlayer when it is not running.",
            json!({ "files": { "type": "array", "items": { "type": "string" }, "maxItems": 2 }, "folder": { "type": "string" } }),
            &[],
            &rw,
        ),
        tool("reload", "Reload videos", "Reopens the videos on screen from disk after you rendered over the same files; comments and trims stay.", json!({}), &[], &rw),
        tool(
            "seek",
            "Go to a frame",
            "Moves the playhead of the person's player to a frame or time of video A or B, or to a beat.",
            json!({ "video": video, "frame": { "type": "integer" }, "time": { "type": "number" }, "beat": { "type": "string", "description": "A beat's id: goes to its start on A and B together (without the sync by beats the comparison comes on); with video, only on that video" } }),
            &[],
            &rw,
        ),
        tool(
            "get_beats",
            "Read beats",
            "The beats of a clip: the events video A (the reference) must show, in order. Each: id, kind, text (the anchor: what to look for), frames and seconds on A (a, a_time) and on B (b, b_time; null until found), b_expected (where one not found on B should be: between its neighbours), state (pending, ok, lost, broken), note, comments about it. Also counts and whether the sync is on.",
            json!({ "item": item }),
            &[],
            &ro,
        ),
        tool(
            "import_beats",
            "Import beats",
            "Puts a list of events on video A as beats: an array, or an object with marks or beats; each has an id, t_s: [from, to] in seconds (or frames: [from, to]) on A, anchor or text, kind. Seconds become frames by the video's own frame rate. Importing again changes the anchors and frames on A and keeps what the checks found; replace starts over.",
            json!({
                "file": { "type": "string", "description": "Absolute path of a JSON file with the events" },
                "events": { "description": "The events themselves, instead of file" },
                "replace": { "type": "boolean" },
                "item": item
            }),
            &[],
            &rw,
        ),
        tool(
            "set_beat",
            "Check a beat",
            "Records where a beat is on video B and what the check found. Give B's frames (or time in seconds) as a range with some slack; not_found when it is not on B.",
            json!({
                "id": { "type": "string" },
                "frames": { "type": "array", "items": { "type": "integer" }, "minItems": 2, "maxItems": 2, "description": "First and last frame on B" },
                "time": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2, "description": "Seconds on B, instead of frames" },
                "not_found": { "type": "boolean", "description": "It is not on B: drops its frames there" },
                "state": { "type": "string", "enum": ["ok", "lost", "broken", "pending"] },
                "note": { "type": "string", "description": "What the check found, in words" },
                "item": item
            }),
            &["id"],
            &rw,
        ),
        tool(
            "beat_sync",
            "Sync by beats",
            "Turns on (or off) playing B with A following it beat by beat: every beat found on both starts at the same moment on both sides.",
            json!({ "on": { "type": "boolean" } }),
            &["on"],
            &rw,
        ),
        tool(
            "export_video",
            "Export the view to MP4",
            "Writes the view as on screen to an H.264 MP4: side by side or overlay, trims, speeds, comments (layers), and the comparison beat by beat when it is on (beat_compare): a demo of a diff to hand on. Waits until it is written; the person sees its progress and can cancel it.",
            json!({
                "path": { "type": "string", "description": "Full path of the MP4 to write" },
                "height": { "type": "integer", "description": "Output height in pixels; default: the videos' own" },
                "fps": { "type": "integer", "description": "Frame rate; default: the videos' own" },
                "layers": { "type": "boolean", "description": "Draw the comments; default: when there are some" },
                "mode": { "type": "string", "enum": ["side_by_side", "overlay", "single"], "description": "Default: as on screen" }
            }),
            &["path"],
            &rw,
        ),
        tool(
            "beat_compare",
            "Compare beat by beat",
            "Shows the person a diff of A and B beat by beat: each beat starts together on both; A (the reference) at its pace, B sped up or slowed down to take as long, up to cap. Between beats B fits A (gaps fit), is cut out (cut) or plays at 1x (keep). A beat not found on B is shown where it should be, outlined in red. problems: only lost and broken beats with their neighbours; beat: that one over and over; on false: back to the plain timeline. Replies with the piece at the playhead.",
            json!({
                "on": { "type": "boolean", "description": "Default true" },
                "gaps": { "type": "string", "enum": ["fit", "cut", "keep"] },
                "cap": { "type": "number", "description": "How much faster (and, one over it, slower) B may play: 2, 4 (default) or 8" },
                "problems": { "type": "boolean", "description": "Only lost and broken beats, each with the beats around it" },
                "beats": { "type": "array", "items": { "type": "string" }, "description": "Only these beats; null: all" },
                "beat": { "type": "string", "description": "One beat over and over, with a second around it; null: all" }
            }),
            &[],
            &rw,
        ),
    ]
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn base64() {
        assert_eq!(super::base64(b""), "");
        assert_eq!(super::base64(b"f"), "Zg==");
        assert_eq!(super::base64(b"fo"), "Zm8=");
        assert_eq!(super::base64(b"foo"), "Zm9v");
        assert_eq!(super::base64(b"foobar"), "Zm9vYmFy");
    }
}
