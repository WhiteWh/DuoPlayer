//! Review folders: a folder of clips (rendered by an agent, sent by a colleague) to go through
//! and comment one by one.
//!
//! The folder's videos and `.duo` projects are the items. What the reviewer does with each one
//! (trim, view, comments, whether it is done) is kept in one file in the folder,
//! `duoplayer-review.json`, saved as it changes. A `.duo` project in the folder keeps its own
//! state in its own file. Items can also pair two videos (A and B); agents add those.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::decoder::MediaSource;
use crate::project::{self, ProjectData, SlotData, ViewMode};
use crate::sequence;

pub const FILE_NAME: &str = "duoplayer-review.json";
const APP: &str = "DuoPlayer review";
const VERSION: u32 = 1;
const MAX_DEPTH: usize = 3;
const MAX_FILES: usize = 5000;

pub const VIDEO_EXT: &[&str] = &[
    "mp4", "m4v", "mov", "mkv", "avi", "wmv", "webm", "mpg", "mpeg", "ts", "mts", "m2ts", "3gp", "flv", "asf",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// Not opened yet.
    #[default]
    New,
    /// Opened.
    Seen,
    /// Marked as reviewed.
    Done,
}

impl Status {
    pub fn name(self) -> &'static str {
        match self {
            Status::New => "new",
            Status::Seen => "seen",
            Status::Done => "done",
        }
    }

    pub fn parse(s: &str) -> Option<Status> {
        match s.to_ascii_lowercase().as_str() {
            "new" => Some(Status::New),
            "seen" => Some(Status::Seen),
            "done" => Some(Status::Done),
            _ => None,
        }
    }
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// Seconds since 1970, for what is kept in the folder's file.
pub fn now() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Who fixes a clip: the agent the person hands its comments to.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Agent {
    pub name: String,
    /// The Zerus session the comments are sent to (see `crate::zerus`). Empty: the agent
    /// fetches them itself (`duo wait --sent`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub session: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Hand {
    /// Handed over; no agent has it yet.
    #[default]
    Sent,
    /// The message reached the agent's session.
    Delivered,
    /// Sent, but it is not known whether it got there: not to be sent again blindly.
    Unconfirmed,
    /// The agent is at work on it.
    Taken,
}

impl Hand {
    pub fn name(self) -> &'static str {
        match self {
            Hand::Sent => "sent",
            Hand::Delivered => "delivered",
            Hand::Unconfirmed => "unconfirmed",
            Hand::Taken => "taken",
        }
    }
}

/// A clip's comments handed over to be fixed, until the agent updates the clip.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Handoff {
    pub at: u64,
    #[serde(default)]
    pub state: Hand,
    /// Who took it, when they said.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub by: String,
    /// Why the message did not reach the session.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error: String,
}

/// What an agent changed in a clip since the person last looked at it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Update {
    pub at: u64,
    /// The agent's name; empty when not known (a file that appeared in the folder).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub by: String,
    /// The label of the newest version added.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub version: String,
    /// The video was rendered again into the same file.
    #[serde(default, skip_serializing_if = "is_false")]
    pub again: bool,
    /// Comments marked as fixed, answered, and added.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub fixed: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub replies: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub comments: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: u64,
    pub name: String,
    #[serde(default)]
    pub status: Status,
    /// A project of its own, relative to the folder: its state lives in that file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// Otherwise the videos, trim, view and comments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<ProjectData>,
    /// Who added it, when not found in the folder (an agent's name).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub added_by: String,
    /// Taken off the list (its files stay).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// Who fixes this clip, when not the folder's agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<Agent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff: Option<Handoff>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<Update>,
}

impl Item {
    fn new(id: u64, name: String, added_by: &str) -> Self {
        Self {
            id,
            name,
            status: Status::New,
            project: None,
            data: None,
            added_by: added_by.to_owned(),
            hidden: false,
            agent: None,
            handoff: None,
            update: None,
        }
    }

    /// Names who made the update, when it was found in the folder.
    pub fn made_by(&mut self, by: &str) {
        if let Some(u) = self.update.as_mut().filter(|u| u.by.is_empty()) {
            u.by = by.to_owned();
        }
    }

    /// Whether there is something for the person to look at.
    pub fn to_review(&self) -> bool {
        self.status != Status::Done || self.update.is_some()
    }

    /// Notes what an agent (`by`, empty when not known) changed, for the person to see. A new
    /// picture or a fixed comment answers what was handed over.
    pub fn updated(&mut self, by: &str, change: impl FnOnce(&mut Update)) {
        let u = self.update.get_or_insert_with(Update::default);
        u.at = now();
        if !by.is_empty() {
            u.by = by.to_owned();
        }
        change(u);
        if !u.version.is_empty() || u.again || u.fixed > 0 {
            self.handoff = None;
        }
    }

    /// Comments on every version, and how many of them are still to fix.
    pub fn comments(&self) -> (usize, usize) {
        let Some(d) = &self.data else { return (0, 0) };
        (d.all_layers().count(), d.all_layers().filter(|l| l.state == crate::layers::State::Open).count())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct FileData {
    app: String,
    version: u32,
    #[serde(default)]
    current: Option<u64>,
    /// Who fixes the clips that have no agent of their own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    agent: Option<Agent>,
    #[serde(default)]
    items: Vec<Item>,
}

pub struct Workspace {
    pub folder: PathBuf,
    pub items: Vec<Item>,
    pub current: Option<u64>,
    /// Who fixes the clips that have no agent of their own.
    pub agent: Option<Agent>,
    /// What is in the file, to tell when to write it again.
    written: Option<FileData>,
    /// When the clips' videos last changed, and whether they still do: one rendered again into
    /// the same file is an update.
    times: std::collections::HashMap<PathBuf, (Option<SystemTime>, bool)>,
}

fn is_video(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| VIDEO_EXT.iter().any(|v| v.eq_ignore_ascii_case(e)))
}

fn is_project(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case(project::EXTENSION))
}

/// What tells files apart: the path, or for a frame of an image sequence the sequence.
fn key(p: &Path) -> String {
    let p = project::normalize(p);
    match sequence::group_key(&p) {
        Some(k) => format!("seq|{}", k.to_lowercase()),
        None => p.display().to_string().to_lowercase(),
    }
}

/// The videos, image sequences (by their first frame) and projects under `dir`, a few folders
/// deep, sorted. Stills and single numbered pictures are left out: textures, references.
fn list(dir: &Path) -> Vec<PathBuf> {
    let mut out = list_files(dir);
    let mut frames: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for p in out.iter().filter(|p| sequence::is_frame(p)) {
        *frames.entry(key(p)).or_default() += 1;
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|p| !sequence::is_image(p) || (sequence::is_frame(p) && frames[&key(p)] >= 2 && seen.insert(key(p))));
    out
}

fn list_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![(dir.to_path_buf(), 0)];
    while let Some((d, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name();
            let hidden = name.to_string_lossy().starts_with('.');
            match e.file_type() {
                Ok(t) if t.is_dir() && depth + 1 < MAX_DEPTH && !hidden => stack.push((p, depth + 1)),
                Ok(t) if t.is_file() && !hidden && (is_video(&p) || is_project(&p) || sequence::is_frame(&p)) => out.push(p),
                _ => {}
            }
            if out.len() >= MAX_FILES * 4 {
                break;
            }
        }
    }
    out.sort_by_key(|p| natural(&p.display().to_string()));
    out
}

/// Sorts numbers by value: "v2" before "v10".
fn natural(s: &str) -> String {
    let mut out = String::new();
    let mut digits = String::new();
    for c in s.to_lowercase().chars().chain(std::iter::once('\0')) {
        if c.is_ascii_digit() {
            digits.push(c);
            continue;
        }
        if !digits.is_empty() {
            out.push_str(&format!("{:0>12}", digits));
            digits.clear();
        }
        if c != '\0' {
            out.push(c);
        }
    }
    out
}

/// The shot a video is of, for grouping its versions: its folder and name without "_v3". The
/// name of a sequence in a folder of its own (`walk_v2/0001.png`) is the folder's.
fn shot_key(p: &Path) -> String {
    let base = project::shot_name(p);
    let p = if sequence::by_folder(p) { p.parent().unwrap_or(p) } else { p };
    key(&p.with_file_name(base))
}

impl Workspace {
    pub fn file(&self) -> PathBuf {
        self.folder.join(FILE_NAME)
    }

    /// Opens a review folder: what was done there before, and what is new in it.
    pub fn open(folder: &Path) -> std::io::Result<Workspace> {
        let folder = std::path::absolute(folder)?;
        if !folder.is_dir() {
            return Err(std::io::Error::new(std::io::ErrorKind::NotFound, "not a folder"));
        }
        let saved: Option<FileData> = std::fs::read(folder.join(FILE_NAME))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .filter(|f: &FileData| f.app == APP && f.version <= VERSION);
        let mut ws = Workspace {
            folder,
            items: saved.as_ref().map(|f| f.items.clone()).unwrap_or_default(),
            current: saved.as_ref().and_then(|f| f.current),
            agent: saved.as_ref().and_then(|f| f.agent.clone()),
            written: saved,
            times: Default::default(),
        };
        ws.scan(None);
        Ok(ws)
    }

    fn next_id(&self) -> u64 {
        self.items.iter().map(|i| i.id).max().unwrap_or(0) + 1
    }

    /// The files an item uses, as keys.
    fn uses(&self, item: &Item) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(p) = &item.project {
            out.push(key(&self.folder.join(p)));
        }
        if let Some(d) = &item.data {
            for s in d.videos().flatten() {
                if let MediaSource::File(p) = project::resolve_in(&self.folder, s) {
                    out.push(key(&p));
                }
                if let Some(r) = &s.relative {
                    out.push(key(&self.folder.join(r)));
                }
            }
        }
        out
    }

    /// Adds the videos and projects that appeared in the folder. A new version of a video
    /// ("walk_v3" next to "walk_v2") goes into the item of that video; for the item `hold`
    /// (on screen, its state is in the app) it is returned instead. Returns whether anything
    /// was added, and the held versions.
    pub fn scan(&mut self, hold: Option<u64>) -> (bool, Vec<(u64, PathBuf)>) {
        let known: std::collections::HashSet<String> = self.items.iter().flat_map(|i| self.uses(i)).collect();
        let mut added = false;
        let mut held = Vec::new();
        // Clips found now: new as a whole, not updated.
        let first = self.next_id();
        for p in list(&self.folder) {
            if known.contains(&key(&p)) || p.file_name().is_some_and(|n| n == FILE_NAME) {
                continue;
            }
            if (is_video(&p) || sequence::is_frame(&p)) && project::version_of(&p).is_some() {
                if let Some(id) = self.shot_item(&p) {
                    if Some(id) == hold {
                        held.push((id, p));
                    } else {
                        self.add_version(id, &p, "");
                        if let Some(i) = self.get_mut(id).filter(|i| i.id >= first) {
                            i.update = None;
                        }
                    }
                    added = true;
                    continue;
                }
            }
            let rel = project::relative_to(&p, &self.folder).unwrap_or_else(|| p.clone());
            let id = self.next_id();
            let item = if is_project(&p) {
                let name = rel.with_extension("").display().to_string().replace('\\', "/");
                Item { project: Some(rel.display().to_string()), ..Item::new(id, name, "") }
            } else {
                // Named after the shot, not the version ("walk", not "walk_v1").
                let rel = if sequence::by_folder(&p) { rel.parent().map_or(rel.clone(), Path::to_path_buf) } else { rel };
                let name = rel.with_file_name(project::shot_name(&p)).display().to_string().replace('\\', "/");
                Item { data: Some(single(&p, &self.folder)), ..Item::new(id, name, "") }
            };
            self.items.push(item);
            added = true;
        }
        (added, held)
    }

    /// Notes the videos (A and B of each clip) rendered again into the same file since the last
    /// call, once they stop changing: those clips are updated. Not for `hold`, on screen, which is reloaded.
    pub fn rendered_again(&mut self, hold: Option<u64>) -> bool {
        let mut any = false;
        let mut times = std::collections::HashMap::new();
        let folder = self.folder.clone();
        for item in self.items.iter_mut().filter(|i| !i.hidden) {
            let Some(d) = &item.data else { continue };
            let files: Vec<PathBuf> = d
                .slots
                .iter()
                .flatten()
                .filter_map(|s| match project::resolve_in(&folder, s) {
                    MediaSource::File(p) => Some(p),
                    MediaSource::Region { .. } => None,
                })
                .collect();
            for p in files {
                let m = modified(&p);
                let state = match self.times.get(&p) {
                    Some((old, _)) if *old != m => (m, true),
                    Some((_, true)) if m.is_some() => {
                        if Some(item.id) != hold {
                            // A version still being copied when it was found is that version.
                            item.updated("", |u| u.again = u.version.is_empty());
                            any = true;
                        }
                        (m, false)
                    }
                    Some((_, changing)) => (m, *changing),
                    None => (m, false),
                };
                times.insert(p, state);
            }
        }
        self.times = times;
        any
    }

    /// Who fixes `item`: its own agent, else the folder's.
    pub fn agent_of<'a>(&'a self, item: &'a Item) -> Option<&'a Agent> {
        item.agent.as_ref().or(self.agent.as_ref())
    }

    /// The agents named in the folder, to choose from.
    pub fn agents(&self) -> Vec<Agent> {
        let mut out: Vec<Agent> = Vec::new();
        for a in self.agent.iter().chain(self.items.iter().filter_map(|i| i.agent.as_ref())) {
            // The same session has another reference once it is started again.
            if !out.iter().any(|b| a == b || a.name == b.name && crate::zerus::same(&a.session, &b.session)) {
                out.push(a.clone());
            }
        }
        out
    }

    /// The item whose videos are versions of the same shot as `p`.
    fn shot_item(&self, p: &Path) -> Option<u64> {
        let shot = shot_key(p);
        self.items.iter().rev().find_map(|i| {
            let d = i.data.as_ref()?;
            let same = d.videos().flatten().any(|s| match project::resolve_in(&self.folder, s) {
                MediaSource::File(f) => shot_key(&f) == shot,
                MediaSource::Region { .. } => false,
            });
            same.then_some(i.id)
        })
    }

    /// Adds a version to an item that is not on screen: shown as B, next to the one before it
    /// as A; the item is to review again. Returns the version's label.
    pub fn add_version(&mut self, id: u64, video: &Path, by: &str) -> Option<String> {
        let folder = self.folder.clone();
        let item = self.get_mut(id)?;
        let data = item.data.as_mut()?;
        // The same file again (found in the folder, then an agent adds it too): it is that
        // version, and now it is known who made it.
        let want = key(video);
        let is_it = |s: &SlotData| matches!(project::resolve_in(&folder, s), MediaSource::File(p) if key(&p) == want);
        let same = match data.versions.is_empty() {
            true => data.slots.iter().flatten().find(|s| is_it(s)).map(|s| project::version_label(Path::new(&s.name), &[])),
            false => data.versions.iter().find_map(|v| {
                let slot = data.shown.iter().position(|s| *s == Some(v.id)).and_then(|i| data.slots[i].as_ref());
                slot.or(v.video.as_ref()).filter(|s| is_it(s)).map(|_| v.label.clone())
            }),
        };
        if let Some(label) = same {
            item.made_by(by);
            return Some(label);
        }
        let v = data.add_version(project::linked_slot(video, &folder), by);
        let label = data.versions.iter().find(|x| x.id == v).map(|x| x.label.clone())?;
        item.status = Status::New;
        item.updated(by, |u| u.version = label.clone());
        Some(label)
    }

    /// Adds an item of one or two videos (A, B).
    pub fn add(&mut self, videos: &[PathBuf], name: Option<String>, by: &str) -> u64 {
        let id = self.next_id();
        let mut data = single(&videos[0], &self.folder);
        if let Some(b) = videos.get(1) {
            data.slots[1] = Some(project::linked_slot(b, &self.folder));
            data.mode = ViewMode::SideBySide;
        }
        let name = name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| {
            let stem = |p: &PathBuf| sequence::stem(p).unwrap_or_default();
            videos.iter().map(stem).collect::<Vec<_>>().join(" vs ")
        });
        self.items.push(Item { data: Some(data), ..Item::new(id, name, by) });
        id
    }

    pub fn get(&self, id: u64) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id)
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut Item> {
        self.items.iter_mut().find(|i| i.id == id)
    }

    /// The items on the list, in order.
    pub fn shown(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(|i| !i.hidden)
    }

    /// Where an item's videos are.
    pub fn sources(&self, item: &Item) -> [Option<MediaSource>; 2] {
        match &item.data {
            Some(d) => d.slots.each_ref().map(|s| s.as_ref().map(|s| project::resolve_in(&self.folder, s))),
            None => [None, None],
        }
    }

    /// Where an item's versions not on screen are (as `ProjectData::versions`).
    pub fn pool_sources(&self, item: &Item) -> Vec<Option<MediaSource>> {
        match &item.data {
            Some(d) => d.versions.iter().map(|v| v.video.as_ref().map(|s| project::resolve_in(&self.folder, s))).collect(),
            None => Vec::new(),
        }
    }

    /// The project file of an item that has one.
    pub fn project_path(&self, item: &Item) -> Option<PathBuf> {
        item.project.as_ref().map(|p| project::normalize(&self.folder.join(p)))
    }

    /// The video to show for an item in the list: the newest version, else A, else B,
    /// whichever is there.
    pub fn preview(&self, item: &Item) -> Option<MediaSource> {
        let mut sources = match self.project_path(item) {
            Some(p) => project::load(&p).ok()?.sources,
            None => self.sources(item),
        };
        if item.data.as_ref().is_some_and(|d| !d.versions.is_empty()) {
            sources.reverse();
        }
        let found = |s: &&MediaSource| match s {
            MediaSource::File(p) => p.is_file(),
            MediaSource::Region { .. } => true,
        };
        sources.iter().flatten().find(found).or(sources.iter().flatten().next()).cloned()
    }

    /// The file contents, when they changed since last written.
    pub fn pending(&mut self) -> Option<Vec<u8>> {
        let data = FileData { app: APP.into(), version: VERSION, current: self.current, agent: self.agent.clone(), items: self.items.clone() };
        if self.written.as_ref() == Some(&data) {
            return None;
        }
        let bytes = serde_json::to_vec_pretty(&data).ok()?;
        self.written = Some(data);
        Some(bytes)
    }
}

/// A one-video item: the single view of video A.
fn single(video: &Path, folder: &Path) -> ProjectData {
    let mut d = ProjectData::new(ViewMode::Single, 0.5, true, [Some(project::linked_slot(video, folder)), None], Vec::new());
    d.single = 0;
    d
}

/// Writes `bytes` to `path` through a temporary file, so a crash never leaves half a file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

/// When a file last changed, to notice a video rendered again.
pub fn modified(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_and_keep() {
        let dir = std::env::temp_dir().join(format!("duo-ws-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("shots")).unwrap();
        for f in ["b.mp4", "a.mov", "notes.txt", "shots/c.mp4"] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        let mut ws = Workspace::open(&dir).unwrap();
        let names: Vec<&str> = ws.items.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["a", "b", "shots/c"]);
        ws.get_mut(1).unwrap().status = Status::Done;
        let pair = ws.add(&[dir.join("a.mov"), dir.join("b.mp4")], None, "agent");
        let bytes = ws.pending().unwrap();
        assert!(ws.pending().is_none());
        write_atomic(&ws.file(), &bytes).unwrap();

        std::fs::write(dir.join("d.mp4"), b"x").unwrap();
        let ws = Workspace::open(&dir).unwrap();
        assert_eq!(ws.items.len(), 5);
        assert_eq!(ws.get(1).unwrap().status, Status::Done);
        assert_eq!(ws.get(pair).unwrap().name, "a vs b");
        assert_eq!(ws.items.last().unwrap().name, "d");

        // Versions of a shot go into one item: shown as the newest two.
        for f in ["walk_v1.mp4", "walk_v2.mp4", "walk_v10.mp4", "shots/walk_v3.mp4"] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        let mut ws = Workspace::open(&dir).unwrap();
        let walk = ws.items.iter().find(|i| i.name == "walk").unwrap().clone();
        let d = walk.data.as_ref().unwrap();
        let labels: Vec<&str> = d.versions.iter().map(|v| v.label.as_str()).collect();
        assert_eq!(labels, ["v1", "v2", "v10"]);
        assert_eq!((d.shown_label(0), d.shown_label(1)), (Some("v2"), Some("v10")));
        assert!(ws.items.iter().any(|i| i.name == "shots/walk"), "another folder, another shot");
        // On screen: the new version is handed over instead.
        std::fs::write(dir.join("walk_v11.mp4"), b"x").unwrap();
        let (_, held) = ws.scan(Some(walk.id));
        assert_eq!(held, vec![(walk.id, dir.join("walk_v11.mp4"))]);

        // All of it found at once: a new clip, not an updated one.
        assert!(ws.items.iter().all(|i| i.update.is_none()));

        // Not on screen: the clip says it was updated, and what was handed over is answered.
        ws.agent = Some(Agent { name: "Fixer".into(), session: String::new() });
        ws.get_mut(walk.id).unwrap().handoff = Some(Handoff { at: 1, state: Hand::Taken, ..Default::default() });
        ws.scan(None);
        let it = ws.get(walk.id).unwrap().clone();
        assert_eq!(it.update.as_ref().unwrap().version, "v11");
        // The agent adds the file the folder found already: the same version, now with a name.
        let n = it.data.as_ref().unwrap().versions.len();
        assert_eq!(ws.add_version(walk.id, &dir.join("walk_v11.mp4"), "Animator").as_deref(), Some("v11"));
        let it = ws.get(walk.id).unwrap().clone();
        assert_eq!((it.data.as_ref().unwrap().versions.len(), it.update.as_ref().unwrap().by.as_str()), (n, "Animator"));
        assert!(it.handoff.is_none());
        assert_eq!(ws.agent_of(&it).unwrap().name, "Fixer");
        // A file rendered again: noted once it stops changing, on that clip only.
        let a = ws.items.iter().find(|i| i.name == "a").unwrap().id;
        assert!(!ws.rendered_again(None));
        let old = std::fs::File::options().write(true).open(dir.join("a.mov")).unwrap();
        old.set_modified(SystemTime::now() + std::time::Duration::from_secs(60)).unwrap();
        drop(old);
        assert!(!ws.rendered_again(None), "still changing");
        assert!(ws.rendered_again(None));
        assert!(ws.get(a).unwrap().update.as_ref().unwrap().again);
        // An answer alone leaves the hand-over as it is; all of it is kept in the file.
        let i = ws.get_mut(a).unwrap();
        i.update = None;
        i.handoff = Some(Handoff { at: 5, state: Hand::Delivered, ..Default::default() });
        i.updated("Fixer", |u| u.replies += 1);
        assert!(i.handoff.is_some());
        write_atomic(&ws.file(), &ws.pending().unwrap()).unwrap();
        let again = Workspace::open(&dir).unwrap();
        assert_eq!(again.get(a), ws.get(a));
        assert_eq!(again.agent, ws.agent);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
