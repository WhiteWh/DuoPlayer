//! Project files (`.duo`): the two videos with their trim and speed, the view settings and
//! the overlay layers.
//!
//! Two forms share the extension:
//! * linked: plain JSON that points at the video files;
//! * embedded: a container with the videos inside, played in place:
//!   `DUOPLAY\0`, u32 version, u32 header capacity, the JSON padded with spaces to the
//!   capacity, then each video at a 4096-aligned offset named in the JSON.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;

use serde::{Deserialize, Serialize};

use crate::decoder::MediaSource;
use crate::layers::Layer;

pub const EXTENSION: &str = "duo";
const MAGIC: &[u8; 8] = b"DUOPLAY\0";
const VERSION: u32 = 1;
const PREFIX: u64 = 16;
const ALIGN: u64 = 4096;
const APP: &str = "DuoPlayer";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewMode {
    SideBySide,
    Overlay,
    /// One video, full size.
    Single,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Blob {
    pub offset: u64,
    pub length: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SlotData {
    /// The original file name.
    pub name: String,
    /// Absolute path of a linked video.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The same, relative to the project folder (found again when both are moved together).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relative: Option<String>,
    /// Where an embedded video sits in the project file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedded: Option<Blob>,
    #[serde(default)]
    pub start: f64,
    /// None: to the end of the video.
    #[serde(default)]
    pub end: Option<f64>,
    #[serde(default = "one")]
    pub speed: f64,
}

fn one() -> f64 {
    1.0
}

/// How the overlay view combines the two videos.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Blend {
    /// B over A, see-through.
    #[default]
    Opacity,
    /// A on one side of a line, B on the other.
    Wipe,
    /// Where the pictures differ, brighter the more they do.
    Difference,
}

/// One video of a project's versions: renders of the same shot, or any videos to compare.
/// Any two of them are shown, as A and B.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Version {
    pub id: u64,
    /// Short name: "v3", or the file name.
    pub label: String,
    /// Who added it, when not the user (an agent's name).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
    /// A version not on screen: the video and its comments. One on screen (named in `shown`)
    /// has them in the project's `slots` and `layers` instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<SlotData>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<Layer>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProjectData {
    pub app: String,
    pub version: u32,
    pub mode: ViewMode,
    pub opacity: f32,
    pub looping: bool,
    pub slots: [Option<SlotData>; 2],
    /// The video shown in the single mode.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub single: usize,
    #[serde(default)]
    pub layers: Vec<Layer>,
    /// The overlay view: how it combines the videos, and where the wipe line is (0..1).
    #[serde(default, skip_serializing_if = "is_default")]
    pub blend: Blend,
    #[serde(default = "half", skip_serializing_if = "is_half")]
    pub wipe: f32,
    /// Every version of the video, oldest first, once there are versions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub versions: Vec<Version>,
    /// The versions shown as A and B.
    #[serde(default, skip_serializing_if = "is_default")]
    pub shown: [Option<u64>; 2],
    /// The events to check, in order: frames on A (the reference), where they are on B and
    /// what the check found (see `crate::beats`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub beats: Vec<crate::beats::Beat>,
    /// B leads and A follows it beat by beat.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub beat_sync: bool,
    /// The comparison beat by beat (see `crate::compare`).
    #[serde(default, skip_serializing_if = "crate::compare::Settings::is_off")]
    pub compare: crate::compare::Settings,
}

fn is_zero(v: &usize) -> bool {
    *v == 0
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

fn half() -> f32 {
    0.5
}

fn is_half(v: &f32) -> bool {
    *v == 0.5
}

impl ProjectData {
    pub fn new(mode: ViewMode, opacity: f32, looping: bool, slots: [Option<SlotData>; 2], layers: Vec<Layer>) -> Self {
        Self {
            app: APP.into(),
            version: VERSION,
            mode,
            opacity,
            looping,
            slots,
            single: 0,
            layers,
            blend: Blend::Opacity,
            wipe: 0.5,
            versions: Vec::new(),
            shown: [None, None],
            beats: Vec::new(),
            beat_sync: false,
            compare: Default::default(),
        }
    }

    /// Every video's description: A, B, then each version that is not on screen (None for
    /// the ones that are).
    pub fn videos(&self) -> impl Iterator<Item = Option<&SlotData>> {
        self.slots.iter().map(Option::as_ref).chain(self.versions.iter().map(|v| v.video.as_ref()))
    }

    pub fn videos_mut(&mut self) -> impl Iterator<Item = Option<&mut SlotData>> {
        self.slots.iter_mut().map(Option::as_mut).chain(self.versions.iter_mut().map(|v| v.video.as_mut()))
    }

    /// The comments of every version.
    pub fn all_layers(&self) -> impl Iterator<Item = &Layer> {
        self.layers.iter().chain(self.versions.iter().flat_map(|v| v.layers.iter()))
    }

    /// The label of the version a slot shows.
    pub fn shown_label(&self, slot: usize) -> Option<&str> {
        let id = self.shown.get(slot).copied().flatten()?;
        self.versions.iter().find(|v| v.id == id).map(|v| v.label.as_str())
    }
}

impl ProjectData {
    /// Takes the video on screen in `slot` back into its version (with its comments).
    fn stash(&mut self, slot: usize) {
        let Some(id) = self.shown[slot].take() else { return };
        let layers: Vec<Layer> = self.layers.iter().filter(|l| l.slot == slot).cloned().collect();
        self.layers.retain(|l| l.slot != slot);
        let video = self.slots[slot].take();
        if let Some(v) = self.versions.iter_mut().find(|v| v.id == id) {
            v.video = video;
            v.layers = layers;
        }
    }

    /// Shows the versions `want` as A and B (None: nothing there).
    pub fn show(&mut self, want: [Option<u64>; 2]) {
        for i in 0..2 {
            if self.shown[i] != want[i] {
                self.stash(i);
            }
        }
        for i in 0..2 {
            let Some(id) = want[i].filter(|_| self.shown[i].is_none()) else { continue };
            let Some(v) = self.versions.iter_mut().find(|v| v.id == id) else { continue };
            self.slots[i] = v.video.take();
            for mut l in std::mem::take(&mut v.layers) {
                l.slot = i;
                self.layers.push(l);
            }
            self.shown[i] = Some(id);
        }
    }

    /// The first time a version is added: the videos on screen become versions.
    fn ensure_versions(&mut self) {
        if !self.versions.is_empty() {
            return;
        }
        for i in 0..2 {
            let Some(s) = &self.slots[i] else { continue };
            let id = self.versions.len() as u64 + 1;
            let label = version_label(Path::new(&s.name), &self.labels());
            self.versions.push(Version { id, label, author: String::new(), video: None, layers: Vec::new() });
            self.shown[i] = Some(id);
        }
    }

    /// Adds a version and shows it as B, next to the one before it as A.
    pub fn add_version(&mut self, video: SlotData, author: &str) -> u64 {
        self.ensure_versions();
        let id = self.versions.iter().map(|v| v.id).max().unwrap_or(0) + 1;
        let name = video.name.clone();
        let names: Vec<(u64, String)> = self
            .versions
            .iter()
            .map(|v| {
                let shown = self.shown.iter().position(|s| *s == Some(v.id));
                let name = match shown {
                    Some(i) => self.slots[i].as_ref().map(|s| s.name.clone()),
                    None => v.video.as_ref().map(|s| s.name.clone()),
                };
                (v.id, name.unwrap_or_default())
            })
            .collect();
        let prev = previous_version(&names, &name, self.shown);
        let label = version_label(Path::new(&name), &self.labels());
        self.versions.push(Version { id, label, author: author.to_owned(), video: Some(video), layers: Vec::new() });
        self.show([prev, Some(id)]);
        if self.mode == ViewMode::Single {
            self.mode = ViewMode::SideBySide;
        }
        id
    }
}

/// Which version to compare a new one with: the newest of the same shot ("walk_v2" for
/// "walk_v3"), else the one shown as B, else A.
pub fn previous_version(versions: &[(u64, String)], new_name: &str, shown: [Option<u64>; 2]) -> Option<u64> {
    let shot = |n: &str| (shot_name(Path::new(n)).to_lowercase(), version_of(Path::new(n)).map_or(0, |(_, k)| k));
    let (base, _) = shot(new_name);
    let same = versions.iter().filter(|(_, n)| shot(n).0 == base).max_by_key(|(id, n)| (shot(n).1, *id)).map(|(id, _)| *id);
    same.or(shown[1]).or(shown[0])
}

/// The version a file name names: "walk_v3.mp4" is version 3 of "walk". Separators: _ - . or
/// a space; "v" in either case.
pub fn version_of(path: &Path) -> Option<(String, u32)> {
    // Of an image sequence, the name without the frame number: "walk_v2" of walk_v2_0001.png.
    let stem = crate::sequence::stem(path)?;
    let stem = without_frame_range(&stem);
    let digits = stem.len() - stem.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    if digits == 0 || digits > 6 {
        return None;
    }
    let head = &stem[..stem.len() - digits];
    let base = head.strip_suffix(['v', 'V'])?;
    let base = base.strip_suffix(['_', '-', '.', ' '])?;
    if base.is_empty() {
        return None;
    }
    Some((base.to_owned(), stem[stem.len() - digits..].parse().ok()?))
}

/// The shot a video is of, by its name: "walk" of walk_v3.mp4, walk_0001-0048.mp4 (Blender's
/// frame range), walk_v2_0001.png (a sequence) and walk.mp4.
pub fn shot_name(path: &Path) -> String {
    version_of(path).map(|(b, _)| b).or_else(|| crate::sequence::stem(path).map(|s| without_frame_range(&s).to_owned())).unwrap_or_default()
}

/// A video's name without the frame range Blender adds to it: "walk_v2" of "walk_v2_0001-0048"
/// and of "walk_v20001-0048" (frames padded to four digits or more, both alike).
fn without_frame_range(stem: &str) -> &str {
    let Some((head, end)) = stem.rsplit_once('-') else { return stem };
    let digits = |s: &str| s.len() - s.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    if end.len() < 4 || digits(end) != end.len() || digits(head) < end.len() {
        return stem;
    }
    head[..head.len() - end.len()].trim_end_matches(['_', '-', '.', ' '])
}

/// The label of a new version: "v3" for a file named NAME_v3 when no version has it yet, else
/// the next number.
pub fn version_label(path: &Path, taken: &[&str]) -> String {
    if let Some((_, n)) = version_of(path) {
        let label = format!("v{n}");
        if !taken.contains(&label.as_str()) {
            return label;
        }
    }
    let last = taken.iter().filter_map(|l| l.strip_prefix('v')?.parse::<u32>().ok()).max().unwrap_or(0);
    format!("v{}", last + 1)
}

impl ProjectData {
    fn labels(&self) -> Vec<&str> {
        self.versions.iter().map(|v| v.label.as_str()).collect()
    }
}

#[derive(Debug)]
pub enum LoadError {
    Io(std::io::Error),
    NotProject,
    Newer,
}

pub struct Loaded {
    pub data: ProjectData,
    pub sources: [Option<MediaSource>; 2],
    /// Where each of `data.versions` is (None: on screen, see `sources`).
    pub pool: Vec<Option<MediaSource>>,
}

/// Reads a project and finds its videos.
pub fn load(path: &Path) -> Result<Loaded, LoadError> {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut f = crate::stream::open_shared(&path).map_err(LoadError::Io)?;
    let len = f.metadata().map_err(LoadError::Io)?.len();
    let mut head = [0u8; PREFIX as usize];
    let n = f.read(&mut head).map_err(LoadError::Io)?;
    let json = if n == head.len() && &head[..8] == MAGIC {
        let version = u32::from_le_bytes(head[8..12].try_into().unwrap());
        let cap = u32::from_le_bytes(head[12..16].try_into().unwrap()) as u64;
        if version > VERSION {
            return Err(LoadError::Newer);
        }
        if cap == 0 || PREFIX + cap > len || cap > 256 << 20 {
            return Err(LoadError::NotProject);
        }
        let mut json = vec![0u8; cap as usize];
        f.read_exact(&mut json).map_err(LoadError::Io)?;
        json
    } else {
        if len > 256 << 20 {
            return Err(LoadError::NotProject);
        }
        f.seek(SeekFrom::Start(0)).map_err(LoadError::Io)?;
        let mut json = Vec::with_capacity(len as usize);
        f.read_to_end(&mut json).map_err(LoadError::Io)?;
        json
    };
    let text = std::str::from_utf8(&json).map_err(|_| LoadError::NotProject)?;
    let value: serde_json::Value = serde_json::from_str(text.trim_end_matches([' ', '\0'])).map_err(|_| LoadError::NotProject)?;
    if value.get("app").and_then(|a| a.as_str()) != Some(APP) {
        return Err(LoadError::NotProject);
    }
    if value.get("version").and_then(|v| v.as_u64()).is_some_and(|v| v > VERSION as u64) {
        return Err(LoadError::Newer);
    }
    let data: ProjectData = serde_json::from_value(value).map_err(|_| LoadError::NotProject)?;
    let sources = data.slots.each_ref().map(|s| s.as_ref().map(|s| resolve(&path, s, len)));
    let pool = data.versions.iter().map(|v| v.video.as_ref().map(|s| resolve(&path, s, len))).collect();
    Ok(Loaded { data, sources, pool })
}

/// Where a slot's video is: inside the project, at its path, next to the project at its
/// relative path, or under its name in the project folder.
fn resolve(project: &Path, s: &SlotData, project_len: u64) -> MediaSource {
    if let Some(b) = &s.embedded {
        if b.offset.checked_add(b.length).is_some_and(|end| end <= project_len) {
            return MediaSource::Region { file: project.to_path_buf(), offset: b.offset, length: b.length, name: s.name.clone() };
        }
    }
    resolve_in(project.parent().unwrap_or(Path::new(".")), s)
}

/// Where a linked video is: at its path, at its path relative to `dir`, or under its name there.
pub fn resolve_in(dir: &Path, s: &SlotData) -> MediaSource {
    let candidates = [
        s.path.as_ref().map(PathBuf::from),
        s.relative.as_ref().map(|r| dir.join(r)),
        Some(dir.join(&s.name)),
    ];
    for c in candidates.iter().flatten() {
        if c.is_file() {
            return MediaSource::File(normalize(c));
        }
    }
    MediaSource::File(candidates.into_iter().flatten().next().unwrap_or_else(|| dir.join(&s.name)))
}

/// Removes `.` and `..` from a path without touching the disk.
pub fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

/// A linked video for a project or review folder in `dir`.
pub fn linked_slot(path: &Path, dir: &Path) -> SlotData {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    SlotData {
        name: crate::sequence::display_name(&abs),
        path: Some(abs.display().to_string()),
        relative: relative_to(&abs, dir).map(|r| r.display().to_string()),
        embedded: None,
        start: 0.0,
        end: None,
        speed: 1.0,
    }
}

/// `path` relative to the folder `base`, if both are on the same drive.
pub fn relative_to(path: &Path, base: &Path) -> Option<PathBuf> {
    let (path, base) = (normalize(path), normalize(base));
    let (p, b): (Vec<_>, Vec<_>) = (path.components().collect(), base.components().collect());
    let same_root = |x: &Component, y: &Component| x.as_os_str().eq_ignore_ascii_case(y.as_os_str());
    if p.first().zip(b.first()).is_none_or(|(x, y)| !same_root(x, y)) {
        return None;
    }
    let common = p.iter().zip(&b).take_while(|(x, y)| x.as_os_str().eq_ignore_ascii_case(y.as_os_str())).count();
    let mut out = PathBuf::new();
    for _ in common..b.len() {
        out.push("..");
    }
    for c in &p[common..] {
        out.push(c);
    }
    Some(out)
}

pub fn source_size(s: &MediaSource) -> u64 {
    match s {
        MediaSource::File(p) => std::fs::metadata(p).map_or(0, |m| m.len()),
        MediaSource::Region { length, .. } => *length,
    }
}

// ---------------------------------------------------------------------------
// Saving (in the background: embedding copies whole videos)
// ---------------------------------------------------------------------------

#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub cancel: AtomicBool,
}

#[derive(Debug)]
pub enum SaveError {
    Cancelled,
    Io(String),
}

impl From<std::io::Error> for SaveError {
    fn from(e: std::io::Error) -> Self {
        SaveError::Io(e.to_string())
    }
}

pub struct Saved {
    pub target: PathBuf,
    /// Written next to the target; the UI renames it over the target once no video plays
    /// from the old file. None: the target was updated in place.
    pub tmp: Option<PathBuf>,
    /// Where the videos are now: A, B, then the versions not on screen (as `videos()`).
    pub sources: Vec<Option<MediaSource>>,
    pub embed: bool,
}

pub struct SaveJob {
    pub progress: Arc<Progress>,
    handle: Option<JoinHandle<Result<Saved, SaveError>>>,
}

impl SaveJob {
    /// `data` describes the project (its videos' path fields are filled in here), `sources`
    /// where the videos are now (A, B, then the versions not on screen, as `videos()`),
    /// `current` the file the project was loaded from.
    pub fn start(target: PathBuf, embed: bool, data: ProjectData, sources: Vec<Option<MediaSource>>, current: Option<PathBuf>) -> Self {
        let progress = Arc::new(Progress::default());
        let p = progress.clone();
        let handle = std::thread::Builder::new()
            .name("save".into())
            .spawn(move || {
                let r = save(&target, embed, data, sources, current.as_deref(), &p);
                if r.is_err() {
                    let _ = std::fs::remove_file(tmp_path(&target));
                }
                r
            })
            .ok();
        Self { progress, handle }
    }

    /// The result, once the job is done.
    pub fn poll(&mut self) -> Option<Result<Saved, SaveError>> {
        if self.handle.as_ref().is_some_and(|h| !h.is_finished()) {
            return None;
        }
        Some(match self.handle.take()?.join() {
            Ok(r) => r,
            Err(_) => Err(SaveError::Io("internal error".into())),
        })
    }
}

fn tmp_path(target: &Path) -> PathBuf {
    let mut name = target.file_name().unwrap_or_default().to_os_string();
    name.push(".saving");
    target.with_file_name(name)
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

fn save(
    target: &Path,
    embed: bool,
    mut data: ProjectData,
    sources: Vec<Option<MediaSource>>,
    current: Option<&Path>,
    progress: &Progress,
) -> Result<Saved, SaveError> {
    let dir = target.parent().unwrap_or(Path::new(".")).to_path_buf();
    if embed {
        // Only the description changed: rewrite the header in place.
        let in_place = current.is_some_and(|c| same_file(c, target))
            && sources.iter().all(|s| match s {
                None => true,
                Some(MediaSource::Region { file, .. }) => same_file(file, target),
                Some(MediaSource::File(p)) => crate::sequence::is_image(p),
            });
        if in_place {
            for (slot, src) in data.videos_mut().zip(&sources) {
                match (slot, src) {
                    (Some(slot), Some(MediaSource::Region { offset, length, .. })) => {
                        slot.path = None;
                        slot.relative = None;
                        slot.embedded = Some(Blob { offset: *offset, length: *length });
                    }
                    (Some(slot), Some(MediaSource::File(p))) => link(slot, p, &dir),
                    _ => {}
                }
            }
            if rewrite_header(target, &data)? {
                return Ok(Saved { target: target.to_path_buf(), tmp: None, sources, embed });
            }
        }
        write_container(target, data, sources, progress)
    } else {
        let mut new_sources = sources.clone();
        let mut created = Vec::new();
        let total: u64 = sources.iter().flatten().filter(|s| matches!(s, MediaSource::Region { .. })).map(source_size).sum();
        progress.total.store(total, Ordering::Relaxed);
        let result = (|| {
            for (i, (slot, src)) in data.videos_mut().zip(&sources).enumerate() {
                let Some(slot) = slot else { continue };
                slot.embedded = None;
                let path = match src {
                    Some(MediaSource::File(p)) => p.clone(),
                    Some(MediaSource::Region { .. }) => {
                        // Embedded videos become files next to the project.
                        let out = free_name(&dir, &slot.name);
                        created.push(out.clone());
                        let mut w = File::create(&out)?;
                        copy_source(src.as_ref().unwrap(), &mut w, progress)?;
                        w.sync_all()?;
                        new_sources[i] = Some(MediaSource::File(out.clone()));
                        out
                    }
                    None => continue,
                };
                link(slot, &path, &dir);
            }
            let tmp = tmp_path(target);
            let json = serde_json::to_vec_pretty(&data).map_err(|e| SaveError::Io(e.to_string()))?;
            let mut f = File::create(&tmp)?;
            f.write_all(&json)?;
            f.sync_all()?;
            Ok(Saved { target: target.to_path_buf(), tmp: Some(tmp), sources: new_sources.clone(), embed })
        })();
        if result.is_err() {
            for f in created {
                let _ = std::fs::remove_file(f);
            }
        }
        result
    }
}

/// A file name in `dir` like `name`, numbered if taken.
fn free_name(dir: &Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    if !p.exists() {
        return p;
    }
    let stem = Path::new(name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = Path::new(name).extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2..)
        .map(|i| dir.join(format!("{stem} ({i}){ext}")))
        .find(|p| !p.exists())
        .unwrap()
}

fn copy_source(src: &MediaSource, w: &mut File, progress: &Progress) -> Result<(), SaveError> {
    let (mut r, mut left) = match src {
        MediaSource::File(p) => {
            let f = crate::stream::open_shared(p)?;
            let len = f.metadata()?.len();
            (f, len)
        }
        MediaSource::Region { file, offset, length, .. } => {
            let mut f = crate::stream::open_shared(file)?;
            f.seek(SeekFrom::Start(*offset))?;
            (f, *length)
        }
    };
    let mut buf = vec![0u8; 4 << 20];
    while left > 0 {
        if progress.cancel.load(Ordering::Relaxed) {
            return Err(SaveError::Cancelled);
        }
        let n = (left as usize).min(buf.len());
        r.read_exact(&mut buf[..n])?;
        w.write_all(&buf[..n])?;
        left -= n as u64;
        progress.done.fetch_add(n as u64, Ordering::Relaxed);
    }
    Ok(())
}

fn header_json(data: &ProjectData) -> Result<Vec<u8>, SaveError> {
    serde_json::to_vec(data).map_err(|e| SaveError::Io(e.to_string()))
}

/// Rewrites the description of an embedded project in place. False if it no longer fits.
fn rewrite_header(target: &Path, data: &ProjectData) -> Result<bool, SaveError> {
    let mut f = std::fs::OpenOptions::new().read(true).write(true).open(target)?;
    let mut head = [0u8; PREFIX as usize];
    f.read_exact(&mut head)?;
    if &head[..8] != MAGIC {
        return Ok(false);
    }
    let cap = u32::from_le_bytes(head[12..16].try_into().unwrap()) as usize;
    let mut json = header_json(data)?;
    if json.len() > cap {
        return Ok(false);
    }
    json.resize(cap, b' ');
    f.seek(SeekFrom::Start(PREFIX))?;
    f.write_all(&json)?;
    f.sync_all()?;
    Ok(true)
}

/// Points `slot` at the file `path`, also relative to the project's folder `dir`.
fn link(slot: &mut SlotData, path: &Path, dir: &Path) {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    slot.embedded = None;
    slot.relative = relative_to(&abs, dir).map(|r| r.to_string_lossy().replace('\\', "/"));
    slot.path = Some(abs.to_string_lossy().into_owned());
}

/// Whether a source stays a file next to the project when the videos are embedded: image
/// sequences are many files.
fn stays_linked(s: &MediaSource) -> bool {
    matches!(s, MediaSource::File(p) if crate::sequence::is_image(p))
}

fn write_container(target: &Path, mut data: ProjectData, sources: Vec<Option<MediaSource>>, progress: &Progress) -> Result<Saved, SaveError> {
    let dir = target.parent().unwrap_or(Path::new(".")).to_path_buf();
    let sizes: Vec<Option<u64>> = sources.iter().map(|s| s.as_ref().filter(|s| !stays_linked(s)).map(source_size)).collect();
    progress.total.store(sizes.iter().flatten().sum(), Ordering::Relaxed);
    let align = |v: u64| v.div_ceil(ALIGN) * ALIGN;
    // Room for the description to grow (more layers) without rewriting the videos.
    let estimate = header_json(&data)?.len() as u64 + 200;
    let cap = align((estimate * 2).max(256 << 10));
    let mut offset = align(PREFIX + cap);
    let mut new_sources: Vec<Option<MediaSource>> = vec![None; sources.len()];
    let mut blobs: Vec<Option<Blob>> = vec![None; sources.len()];
    for (i, mut slot) in data.videos_mut().enumerate() {
        if let (Some(s), Some(Some(src @ MediaSource::File(p)))) = (slot.as_deref_mut(), sources.get(i)) {
            if stays_linked(src) {
                link(s, p, &dir);
                new_sources[i] = Some(src.clone());
                continue;
            }
        }
        let (Some(slot), Some(Some(size))) = (slot, sizes.get(i)) else { continue };
        slot.path = None;
        slot.relative = None;
        slot.embedded = Some(Blob { offset, length: *size });
        blobs[i] = slot.embedded.clone();
        new_sources[i] = Some(MediaSource::Region { file: target.to_path_buf(), offset, length: *size, name: slot.name.clone() });
        offset = align(offset + size);
    }
    let mut json = header_json(&data)?;
    if json.len() as u64 > cap {
        return Err(SaveError::Io("project description too large".into()));
    }
    json.resize(cap as usize, b' ');

    let tmp = tmp_path(target);
    let mut f = File::create(&tmp)?;
    f.write_all(MAGIC)?;
    f.write_all(&VERSION.to_le_bytes())?;
    f.write_all(&(cap as u32).to_le_bytes())?;
    f.write_all(&json)?;
    for (src, blob) in sources.iter().zip(&blobs) {
        let (Some(src), Some(blob)) = (src, blob) else { continue };
        let pos = f.stream_position()?;
        f.write_all(&vec![0u8; (blob.offset - pos) as usize])?;
        copy_source(src, &mut f, progress)?;
        let written = f.stream_position()? - blob.offset;
        if written != blob.length {
            return Err(SaveError::Io("a video changed while saving".into()));
        }
    }
    f.sync_all()?;
    Ok(Saved { target: target.to_path_buf(), tmp: Some(tmp), sources: new_sources, embed: true })
}

/// Moves a finished save over the target. Fails while the old file is still open without
/// shared delete access (a video from it still closing); the caller retries.
pub fn commit(tmp: &Path, target: &Path) -> std::io::Result<()> {
    std::fs::rename(tmp, target)
}

pub fn discard(tmp: &Path) {
    let _ = std::fs::remove_file(tmp);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!("duo-test-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn slot(name: &str) -> SlotData {
        SlotData { name: name.into(), path: None, relative: None, embedded: None, start: 1.5, end: Some(4.0), speed: 2.0 }
    }

    fn run(job: &mut SaveJob) -> Saved {
        loop {
            if let Some(r) = job.poll() {
                let s = r.unwrap();
                if let Some(tmp) = &s.tmp {
                    commit(tmp, &s.target).unwrap();
                }
                return s;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn version_names() {
        assert_eq!(version_of(Path::new("walk_v3.mp4")), Some(("walk".into(), 3)));
        assert_eq!(version_of(Path::new("walk_v3_0001-0048.mp4")), Some(("walk".into(), 3)));
        assert_eq!(version_of(Path::new("walk_v30001-0048.mp4")), Some(("walk".into(), 3)));
        assert_eq!(version_of(Path::new("walk_v3_10001-10250.mp4")), Some(("walk".into(), 3)));
        assert_eq!(version_of(Path::new("walk-v2.mp4")), Some(("walk".into(), 2)));
        assert_eq!(version_of(Path::new("0001-0048.mp4")), None);
        assert_eq!(shot_name(Path::new("walk_0001-0048.mp4")), "walk");
        assert_eq!(shot_name(Path::new("walk_v2_0001.png")), "walk");
        assert_eq!(version_of(Path::new("C:\\x\\Run Cycle V012.mov")), Some(("Run Cycle".into(), 12)));
        assert_eq!(version_of(Path::new("shot-v2.mp4")), Some(("shot".into(), 2)));
        assert_eq!(version_of(Path::new("shot_010.mp4")), None);
        assert_eq!(version_of(Path::new("v2.mp4")), None);
        assert_eq!(version_of(Path::new("dev2.mp4")), None);
        assert_eq!(version_label(Path::new("a_v7.mp4"), &[]), "v7");
        assert_eq!(version_label(Path::new("a_v7.mp4"), &["v7"]), "v8");
        assert_eq!(version_label(Path::new("final.mp4"), &[]), "v1");
        assert_eq!(version_label(Path::new("final.mp4"), &["v1", "v10"]), "v11");
    }

    #[test]
    fn relative_paths() {
        assert_eq!(relative_to(Path::new("C:\\a\\b\\v.mp4"), Path::new("C:\\a\\c")), Some(PathBuf::from("..\\b\\v.mp4")));
        assert_eq!(relative_to(Path::new("C:\\a\\v.mp4"), Path::new("C:\\a")), Some(PathBuf::from("v.mp4")));
        assert_eq!(relative_to(Path::new("D:\\v.mp4"), Path::new("C:\\a")), None);
    }

    #[test]
    fn link_embed_and_back() {
        let d = dir();
        let video = d.join("clip.mp4");
        let bytes: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&video, &bytes).unwrap();
        let data = ProjectData::new(ViewMode::Overlay, 0.3, false, [Some(slot("clip.mp4")), None], Vec::new());

        // Linked.
        let linked = d.join("linked.duo");
        let mut job = SaveJob::start(linked.clone(), false, data.clone(), vec![Some(MediaSource::File(video.clone())), None], None);
        run(&mut job);
        let l = load(&linked).unwrap();
        assert_eq!(l.sources[0], Some(MediaSource::File(video.clone())));
        assert_eq!(l.data.mode, ViewMode::Overlay);
        assert_eq!(l.data.slots[0].as_ref().unwrap().relative.as_deref(), Some("clip.mp4"));

        // Embedded: the video bytes are inside, at the recorded offset.
        let packed = d.join("packed.duo");
        let mut job = SaveJob::start(packed.clone(), true, data.clone(), vec![Some(MediaSource::File(video.clone())), None], None);
        let saved = run(&mut job);
        let l = load(&packed).unwrap();
        let Some(MediaSource::Region { offset, length, .. }) = &l.sources[0] else { panic!("not embedded") };
        assert_eq!(*length, bytes.len() as u64);
        assert_eq!(offset % ALIGN, 0);
        let all = std::fs::read(&packed).unwrap();
        assert_eq!(&all[*offset as usize..(*offset + *length) as usize], &bytes[..]);

        // Changing only the description rewrites the header in place.
        let mut changed = l.data.clone();
        changed.opacity = 0.9;
        let mut job = SaveJob::start(packed.clone(), true, changed, saved.sources.clone(), Some(packed.clone()));
        let again = run(&mut job);
        assert!(again.tmp.is_none(), "expected an in-place update");
        assert_eq!(load(&packed).unwrap().data.opacity, 0.9);

        // Embedded back to linked: the video is extracted next to the project.
        let unpacked = d.join("unpacked.duo");
        let mut job = SaveJob::start(unpacked.clone(), false, l.data.clone(), l.sources.to_vec(), Some(packed.clone()));
        let s = run(&mut job);
        let Some(MediaSource::File(out)) = &s.sources[0] else { panic!() };
        assert_eq!(out, &d.join("clip (2).mp4"));
        assert_eq!(std::fs::read(out).unwrap(), bytes);

        // A version not on screen is embedded too, and found again.
        let mut pooled = data.clone();
        pooled.shown = [Some(2), None];
        pooled.versions = vec![
            Version { id: 1, label: "v1".into(), author: String::new(), video: Some(slot("old.mp4")), layers: vec![Layer::new(5, 0, 1, 2)] },
            Version { id: 2, label: "v2".into(), author: "agent".into(), video: None, layers: Vec::new() },
        ];
        let old = d.join("old.mp4");
        std::fs::write(&old, &bytes[..1000]).unwrap();
        let both = d.join("both.duo");
        let mut job = SaveJob::start(both.clone(), true, pooled, vec![Some(MediaSource::File(video.clone())), None, Some(MediaSource::File(old.clone())), None], None);
        run(&mut job);
        let l = load(&both).unwrap();
        let Some(MediaSource::Region { length, .. }) = &l.pool[0] else { panic!("version not embedded") };
        assert_eq!(*length, 1000);
        assert!(l.pool[1].is_none());
        assert_eq!(l.data.all_layers().count(), 1);
        assert_eq!(l.data.shown_label(0), Some("v2"));

        // An image sequence is not embedded: it stays linked, also on in-place updates.
        let frames = d.join("seq");
        std::fs::create_dir_all(&frames).unwrap();
        for k in 1..=3 {
            std::fs::write(frames.join(format!("walk_{k:04}.png")), b"png").unwrap();
        }
        let first = frames.join("walk_0001.png");
        let mixed = d.join("mixed.duo");
        let srcs = vec![Some(MediaSource::File(video.clone())), Some(MediaSource::File(first.clone()))];
        let two = ProjectData::new(ViewMode::SideBySide, 0.5, false, [Some(slot("clip.mp4")), Some(slot("walk_####.png"))], Vec::new());
        let saved = run(&mut SaveJob::start(mixed.clone(), true, two, srcs, None));
        let l = load(&mixed).unwrap();
        assert!(matches!(l.sources[0], Some(MediaSource::Region { .. })));
        assert_eq!(l.sources[1], Some(MediaSource::File(first.clone())));
        assert_eq!(l.data.slots[1].as_ref().unwrap().relative.as_deref(), Some("seq/walk_0001.png"));
        let mut changed = l.data.clone();
        changed.opacity = 0.7;
        let again = run(&mut SaveJob::start(mixed.clone(), true, changed, saved.sources.clone(), Some(mixed.clone())));
        assert!(again.tmp.is_none(), "expected an in-place update");
        let l = load(&mixed).unwrap();
        assert_eq!((l.data.opacity, l.sources[1].clone()), (0.7, Some(MediaSource::File(first))));

        std::fs::write(d.join("junk.duo"), b"hello").unwrap();
        assert!(matches!(load(&d.join("junk.duo")), Err(LoadError::NotProject)));
        let _ = std::fs::remove_dir_all(&d);
    }
}
