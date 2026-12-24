//! Sends a message to an agent's session through Zerus (`hgs`), the program that runs agent
//! sessions on this computer: comments handed over in DuoPlayer reach the session that fixes the
//! clip, even when it is not waiting for them. Without `hgs` nothing is sent; agents then fetch
//! the comments themselves (`duo wait --sent`).
//!
//! A session is named by its reference, `zerus://session?...&conversation=ID&run=ID`. The
//! conversation stays the same when the session is started again, the run does not: it is looked
//! up before each message.

use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::mpsc::channel;
use std::time::Duration;

use serde_json::{Value, json};

const SCHEME: &str = "zerus://session?";
/// How long `hgs` may take to answer.
const PATIENCE: Duration = Duration::from_secs(60);

/// A field of a session reference, unescaped.
fn field(reference: &str, name: &str) -> Option<String> {
    let q = reference.trim().strip_prefix(SCHEME)?;
    let v = q.split('&').find_map(|p| p.strip_prefix(name)?.strip_prefix('='))?;
    let mut out = Vec::new();
    let b = v.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| v.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())).flatten();
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8(out).ok().filter(|s| !s.is_empty())
}

/// Whether `s` names a session: a reference with a conversation, on one line.
pub fn is_session(s: &str) -> bool {
    !s.trim().contains(|c: char| c.is_control() || c.is_whitespace() || c == '"') && field(s, "conversation").is_some()
}

/// The session's name in a reference, without the provider: "Game/Lead Animator".
pub fn session_name(reference: &str) -> Option<String> {
    let name = field(reference, "name")?;
    Some(name.split_once('/').map_or(name.clone(), |(_, rest)| rest.to_owned()))
}

/// Whether two references are of the same conversation.
pub fn same(a: &str, b: &str) -> bool {
    field(a, "conversation").is_some_and(|c| field(b, "conversation") == Some(c))
}

/// Runs `hgs` with `input`; its JSON answer, or what went wrong.
fn hgs(args: &[&str], input: Option<Value>) -> Result<Value, String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let spawn = |exe: &std::ffi::OsStr| {
        let mut c = Command::new(exe);
        // DuoPlayer started by an agent has that agent's session in its environment: the message
        // is the person's, not that agent's.
        for (k, _) in std::env::vars_os().filter(|(k, _)| k.to_str().is_some_and(|k| k.starts_with("HGS_") || k.starts_with("ZERUS_"))) {
            c.env_remove(k);
        }
        c.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(CREATE_NO_WINDOW).spawn()
    };
    let at_home = std::env::var_os("USERPROFILE").map(|h| std::path::PathBuf::from(h).join(".local").join("bin").join("hgs.exe"));
    let mut child = spawn("hgs".as_ref()).or_else(|e| at_home.map_or(Err(e), |p| spawn(p.as_os_str()))).map_err(|e| format!("Zerus (hgs): {e}"))?;
    if let (Some(mut stdin), Some(v)) = (child.stdin.take(), input) {
        let _ = stdin.write_all(v.to_string().as_bytes());
    }
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    let out = rx.recv_timeout(PATIENCE).map_err(|_| "Zerus (hgs) does not answer".to_owned())?.map_err(|e| e.to_string())?;
    let v: Option<Value> = serde_json::from_slice(&out.stdout).ok();
    if out.status.success() {
        return v.ok_or_else(|| "Zerus (hgs): unexpected answer".into());
    }
    // It fails when it finds nothing, and says so in its answer.
    if let Some(v) = v.as_ref().filter(|v| v.is_object() && v.get("error").is_none()) {
        return Ok(v.clone());
    }
    let said = v.as_ref().and_then(|v| v["error"].as_str().map(str::to_owned));
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    Err(said.or_else(|| stderr.lines().rev().find(|l| !l.trim().is_empty()).map(|l| l.trim().to_owned())).unwrap_or_else(|| "Zerus (hgs) failed".into()))
}

/// Tries of a call to `hgs` while a session at work keeps it locked for some seconds.
const TRIES: usize = 5;

/// Whether `hgs` only could not look at the session just then.
fn locked(e: &str) -> bool {
    e.contains("state is busy") || e.contains("held its lock")
}

/// `hgs` for calls that change nothing: again while the session is locked.
fn ask(args: &[&str]) -> Result<Value, String> {
    let mut r = hgs(args, None);
    for _ in 1..TRIES {
        if !r.as_ref().is_err_and(|e| locked(e)) {
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
        r = hgs(args, None);
    }
    r
}

/// How a message went.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// The session has it, or takes it once it is done with the message before.
    Delivered,
    /// It may have got there: to be asked about, not sent again.
    Unconfirmed(String),
    /// It did not get there.
    Failed(String),
}

/// Sends `text` to the session `reference`. Blocks: call it on a thread of its own.
pub fn send(reference: &str, text: &str) -> Outcome {
    let (at, msg) = match prepare(reference, text) {
        Ok(m) => m,
        Err(e) => return Outcome::Failed(e),
    };
    let id = msg["request_id"].as_str().unwrap_or("").to_owned();
    let got = |v: &Value| matches!(v["status"].as_str(), Some("submitted" | "queued"));
    let mut said = String::new();
    for _ in 0..TRIES {
        said = match hgs(&["send", &at, "--json"], Some(msg.clone())) {
            Ok(v) if got(&v) => return Outcome::Delivered,
            Ok(v) => format!("Zerus: {}", v["status"].as_str().unwrap_or("unexpected answer")),
            Err(e) => e,
        };
        // Refused, or sent and not confirmed: Zerus knows which.
        match ask(&["send", &at, "--confirm", &id, "--json"]) {
            Ok(v) if got(&v) => return Outcome::Delivered,
            Err(e) if e.contains("no delivery of this request is known") => {}
            _ => return Outcome::Unconfirmed(said),
        }
        // Not sent, only because the session was locked: the same request once more (Zerus
        // takes one request once).
        if !locked(&said) {
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    Outcome::Failed(said)
}

/// Finds the session: its reference now, and the message for it.
fn prepare(reference: &str, text: &str) -> Result<(String, Value), String> {
    let conversation = field(reference, "conversation").ok_or("not a session reference")?;
    let inspect = |r: &str| ask(&["inspect", r]).ok().filter(|v| v["conversation_id"] == conversation.as_str());
    let (at, session) = match inspect(reference) {
        Some(v) => (reference.to_owned(), v),
        // Started again under another name, or on another computer.
        None => {
            let found = ask(&["find", &conversation, "--json"])?;
            let r = found["matches"].as_array().into_iter().flatten().find(|m| m["conversation_id"] == conversation.as_str()).and_then(|m| m["reference"].as_str());
            let r = r.ok_or("the session is not running")?.to_owned();
            let v = inspect(&r).ok_or("the session is not running")?;
            (r, v)
        }
    };
    let mut msg = json!({
        "request_id": request_id(),
        "expected_run_id": session["run_id"],
        "expected_conversation_id": conversation,
        "text": text,
    });
    // Busy, with a message it has not taken yet: this one waits for its turn.
    if session["input_hold_supported"] == true {
        msg["queue_when_unconfirmed"] = true.into();
    }
    Ok((at, msg))
}

/// A random UUID (version 4).
fn request_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    let r = || std::collections::hash_map::RandomState::new().build_hasher().finish();
    let (a, b) = (r(), r());
    format!("{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}", a >> 32, (a >> 16) & 0xffff, a & 0xfff, 0x8000 | ((b >> 48) & 0x3fff), b & 0xffff_ffff_ffff)
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: &str = "zerus://session?machine=1&host=pc&name=claude%2FGame%2FLead%20Animator&conversation=5c1e-1&run=9d";

    #[test]
    fn references() {
        assert!(is_session(R) && is_session(&format!(" {R}\n").trim().to_owned()));
        assert_eq!(session_name(R).unwrap(), "Game/Lead Animator");
        assert!(same(R, "zerus://session?conversation=5c1e-1&run=other"));
        for bad in ["", "Lead Animator", "http://x?conversation=1", "zerus://session?name=x", "zerus://session?conversation=1 --json"] {
            assert!(!is_session(bad), "{bad}");
        }
        assert!(!same("x", "x"));
        assert!(locked("hgs: The session state is busy: another hgs call held its lock for more than 3 s"));
        assert!(!locked("hgs: session identity changed; refresh before sending"));
        let id = request_id();
        assert_eq!((id.len(), id.matches('-').count()), (36, 4));
        assert_ne!(id, request_id());
    }

    /// Sends a real message. Run with DUO_TEST_ZERUS=<reference of your own session>.
    #[test]
    fn a_message_reaches_a_session() {
        let Ok(r) = std::env::var("DUO_TEST_ZERUS") else {
            eprintln!("DUO_TEST_ZERUS not set, skipping");
            return;
        };
        assert_eq!(send(&r, "DuoPlayer test: nothing to do."), Outcome::Delivered);
    }
}
