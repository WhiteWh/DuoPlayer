//! Video decoding through Windows Media Foundation (Source Reader).
//!
//! Every opened video gets its own decoder thread that fills a frame cache: decoded NV12
//! pictures ordered by time, kept within a memory budget. The UI publishes the media time it
//! wants ("desired") and shows the cached frame covering it, so stepping and scrubbing over
//! anything already decoded is instant in both directions. The thread decodes whatever is
//! needed next: the frame at `desired` when it is missing (seeking only when it is far away),
//! otherwise a short read-ahead for playback. While an exact frame is still being decoded the
//! UI shows the nearest cached one, so scrubbing never freezes the picture. Colour conversion
//! happens on the GPU (see `render.rs`).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use eframe::egui;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Variant::VARIANT;
use windows::core::{GUID, Interface};

/// Media Foundation time unit (100 ns) per second.
const HNS: f64 = 10_000_000.0;
/// Tolerance used when comparing timestamps, seconds.
const EPS: f64 = 1e-4;
/// A forward jump shorter than this is decoded through instead of seeking.
const DECODE_THROUGH: f64 = 2.0;
/// Decoded read-ahead kept in front of the playhead, seconds.
const LOOKAHEAD: f64 = 1.0;
/// Decoded ahead at the start of a loop while its end plays, seconds.
const LOOP_HEAD: f64 = 0.5;
/// While the exact frame is decoding, a cached frame at most this far away stands in for it.
const NEAR: f64 = 2.5;

/// Where a video's bytes come from.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum MediaSource {
    File(PathBuf),
    /// A byte range inside another file: a video embedded in a project.
    Region { file: PathBuf, offset: u64, length: u64, name: String },
}

impl MediaSource {
    /// File name shown to the user.
    pub fn name(&self) -> String {
        match self {
            Self::File(p) => crate::sequence::display_name(p),
            Self::Region { name, .. } => name.clone(),
        }
    }
}

/// Why a video could not be opened (the UI words it in the current language).
#[derive(Clone, Debug)]
pub enum VideoError {
    NotFound,
    Unsupported,
    NoDecoder,
    NoVideo,
    Other(String),
    /// Opened, then its frames could not be decoded.
    Decode(String),
}

impl VideoError {
    /// For agents: not_found, unsupported, no_decoder, no_video, open_failed or decode_failed.
    pub fn kind(&self) -> &'static str {
        match self {
            VideoError::NotFound => "not_found",
            VideoError::Unsupported => "unsupported",
            VideoError::NoDecoder => "no_decoder",
            VideoError::NoVideo => "no_video",
            VideoError::Other(_) => "open_failed",
            VideoError::Decode(_) => "decode_failed",
        }
    }

    /// In words, for agents.
    pub fn describe(&self) -> String {
        match self {
            VideoError::NotFound => "the file is not there".into(),
            VideoError::Unsupported => "not a format Windows can read".into(),
            VideoError::NoDecoder => "no decoder for its codec is installed".into(),
            VideoError::NoVideo => "it has no video track".into(),
            VideoError::Other(m) => format!("could not be opened or decoded: {m}"),
            VideoError::Decode(m) => format!("opened, but its frames could not be decoded: {m}"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct VideoInfo {
    pub width: usize,
    pub height: usize,
    /// Display aspect ratio (width / height), pixel aspect ratio included.
    pub aspect: f32,
    pub duration: f64,
    pub fps: f64,
    pub codec: String,
    /// Time of the first frame: not always 0 (Media Foundation ignores the MP4 edit list, so
    /// streams with B-frames start a frame or two late). Frame numbers count from it.
    pub first_pts: f64,
    /// There is a sound track.
    pub has_audio: bool,
}

impl VideoInfo {
    pub fn frame_dur(&self) -> f64 {
        if self.fps > 0.0 { 1.0 / self.fps } else { 1.0 / 30.0 }
    }

    /// Number of the frame shown at `pts` (0 = first frame).
    pub fn frame_index(&self, pts: f64) -> i64 {
        ((pts - self.first_pts) / self.frame_dur() + 0.5).floor().max(0.0) as i64
    }

    /// Number of the last frame.
    pub fn last_frame(&self) -> i64 {
        (((self.duration - self.first_pts) / self.frame_dur()).round() as i64 - 1).max(0)
    }

    /// Start time of frame `n`.
    pub fn frame_time(&self, n: i64) -> f64 {
        self.first_pts + n as f64 * self.frame_dur()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Matrix {
    Bt601,
    Bt709,
    Bt2020,
}

/// How the YUV samples of a picture map to RGB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorSpace {
    pub matrix: Matrix,
    pub full_range: bool,
}

/// Recycles plane buffers so that every frame does not page-fault fresh memory.
#[derive(Default)]
pub struct BufferPool {
    free: Mutex<Vec<Vec<u8>>>,
}

impl BufferPool {
    /// Free buffers kept for reuse, in bytes. Steady decoding recycles one frame at a time.
    const KEEP_BYTES: usize = 64 << 20;

    pub(crate) fn take(&self, len: usize) -> Vec<u8> {
        let mut free = self.free.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = free.iter().position(|b| b.capacity() >= len && b.capacity() <= len + len / 4) {
            let mut b = free.swap_remove(i);
            b.clear();
            return b;
        }
        drop(free);
        Vec::with_capacity(len)
    }

    fn give(&self, buf: Vec<u8>) {
        if buf.capacity() == 0 {
            return;
        }
        let mut free = self.free.lock().unwrap_or_else(|e| e.into_inner());
        let kept: usize = free.iter().map(Vec::capacity).sum();
        if kept + buf.capacity() <= Self::KEEP_BYTES {
            free.push(buf);
        }
    }
}

/// A decoded picture in NV12: a full-size luma plane and a half-size
/// interleaved Cb/Cr plane, both tightly packed.
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub y: Vec<u8>,
    pub uv: Vec<u8>,
    pub color: ColorSpace,
    /// The chroma plane has a pair per pixel (4:4:4, from stills) rather than per 2×2 (4:2:0).
    pub full_chroma: bool,
    pool: Arc<BufferPool>,
}

impl Picture {
    /// Size of the chroma plane in Cb/Cr pairs.
    pub fn chroma_size(&self) -> (usize, usize) {
        if self.full_chroma { (self.width, self.height) } else { (self.width.div_ceil(2), self.height.div_ceil(2)) }
    }

    /// How many pixels share a chroma pair, each way: 1 or 2.
    pub fn chroma_step(&self) -> usize {
        if self.full_chroma { 1 } else { 2 }
    }

    /// A full-range BT.709 4:4:4 picture of 8-bit RGB, without losing colour detail.
    pub(crate) fn from_rgb(width: usize, height: usize, rgb: &[u8], pool: &Arc<BufferPool>) -> Self {
        let mut y = pool.take(width * height);
        let mut uv = pool.take(width * height * 2);
        for px in rgb.chunks_exact(3).take(width * height) {
            let (r, g, b) = (px[0] as f32, px[1] as f32, px[2] as f32);
            let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            y.push((l + 0.5) as u8);
            uv.push(((b - l) / 1.8556 + 128.5).clamp(0.0, 255.0) as u8);
            uv.push(((r - l) / 1.5748 + 128.5).clamp(0.0, 255.0) as u8);
        }
        Self { width, height, y, uv, color: ColorSpace { matrix: Matrix::Bt709, full_range: true }, full_chroma: true, pool: pool.clone() }
    }

    fn bytes(&self) -> usize {
        self.y.capacity() + self.uv.capacity()
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        self.pool.give(std::mem::take(&mut self.y));
        self.pool.give(std::mem::take(&mut self.uv));
    }
}

/// A decoded frame: its time span in the file and the picture.
#[derive(Clone)]
pub struct Frame {
    pub pts: f64,
    pub dur: f64,
    pub picture: Arc<Picture>,
}

// ---------------------------------------------------------------------------
// Frame cache
// ---------------------------------------------------------------------------

/// Cache key: microseconds.
fn key(t: f64) -> i64 {
    (t * 1e6).round() as i64
}

struct Cache {
    frames: BTreeMap<i64, Frame>,
    bytes: usize,
    budget: usize,
    /// Timestamps of the first and last frame of the stream, once seen. The first frame does
    /// not always start at 0 (B-frame delay); it is shown for any earlier time.
    first: Option<f64>,
    last: Option<f64>,
    /// Playing in a loop: the last media time it shows, and the one it starts over from.
    looped: Option<(f64, f64)>,
}

impl Cache {
    fn new() -> Self {
        Self { frames: BTreeMap::new(), bytes: 0, budget: cache_budget(), first: None, last: None, looped: None }
    }

    fn at_or_before(&self, t: f64) -> Option<&Frame> {
        self.frames.range(..=key(t + EPS)).next_back().map(|(_, f)| f)
    }

    fn after(&self, pts: f64) -> Option<&Frame> {
        self.frames.range(key(pts) + 1..).next().map(|(_, f)| f)
    }

    fn is_last(&self, f: &Frame) -> bool {
        self.last.is_some_and(|l| key(l) == key(f.pts))
    }

    /// The frame on screen at media time `t`, if it is decoded.
    fn covering(&self, t: f64) -> Option<&Frame> {
        if let Some(first) = self.first {
            if t < first {
                return self.frames.get(&key(first));
            }
        }
        let f = self.at_or_before(t)?;
        (self.is_last(f) || t < f.pts + f.dur).then_some(f)
    }

    /// The cached frame closest to `t`, within `NEAR`.
    fn nearest(&self, t: f64) -> Option<&Frame> {
        let before = self.at_or_before(t).map(|f| ((t - f.pts - f.dur).max(0.0), f));
        let after = self.frames.range(key(t + EPS) + 1..).next().map(|(_, f)| (f.pts - t, f));
        let best = match (before, after) {
            (Some(a), Some(b)) => Some(if a.0 <= b.0 { a } else { b }),
            (a, b) => a.or(b),
        };
        best.filter(|(d, _)| *d <= NEAR).map(|(_, f)| f)
    }

    /// End of the run of consecutive cached frames starting with the one covering `t`
    /// (infinite when the run reaches the end of the stream).
    fn run_end(&self, t: f64) -> f64 {
        let Some(mut f) = self.covering(t) else { return t };
        loop {
            if self.is_last(f) {
                return f64::INFINITY;
            }
            let end = f.pts + f.dur;
            match self.after(f.pts) {
                Some(n) if n.pts <= end + f.dur * 0.5 => f = n,
                _ => return end,
            }
        }
    }

    /// Whether the read-ahead already takes half of the budget: the frames that follow `t`
    /// without a gap. Those after a gap do not count, they make room for it: once a loop starts
    /// over, the cache is full of the end of the clip.
    fn ahead_full(&self, t: f64) -> bool {
        let end = self.run_end(t);
        let ahead = self.frames.range(key(t)..).take_while(|(_, f)| f.pts < end);
        ahead.map(|(_, f)| f.picture.bytes()).sum::<usize>() * 2 >= self.budget
    }

    /// With the end of the loop near, so that the frames up to it take at most half of the
    /// budget: the span at its start to have decoded when it starts over, at most a quarter.
    fn loop_head(&self, t: f64) -> Option<(f64, f64)> {
        let (end, start) = self.looped.filter(|&(end, start)| t >= start && t <= end && end - t < LOOKAHEAD)?;
        let most = self.fits(t, 4)?.min(LOOP_HEAD);
        (end - t <= self.fits(t, 2)? && most > 0.0).then_some((start, (start + most).min(end)))
    }

    /// How long the frames are that fit one `part`-th of the budget, going by the one at `t`.
    fn fits(&self, t: f64, part: usize) -> Option<f64> {
        let f = self.covering(t)?;
        Some((self.budget / part / f.picture.bytes().max(1)) as f64 * f.dur)
    }

    /// What to decode for playback at `t`, whose frame is there: the end of the read-ahead,
    /// else, when that reaches the end of the loop, the start of the loop.
    fn read_ahead(&self, t: f64) -> Option<f64> {
        let run = self.run_end(t);
        let head = self.loop_head(t);
        if let (Some((start, to)), Some((end, _))) = (head, self.looped) {
            if run > end {
                let ready = self.run_end(start);
                return (ready < to - EPS).then_some(ready);
            }
        }
        (run.is_finite() && run - t < LOOKAHEAD && !self.ahead_full(t)).then_some(run)
    }

    fn contains(&self, pts: f64) -> bool {
        self.frames.contains_key(&key(pts))
    }

    fn insert(&mut self, f: Frame) {
        self.bytes += f.picture.bytes();
        if let Some(old) = self.frames.insert(key(f.pts), f) {
            self.bytes -= old.picture.bytes();
        }
    }

    /// Drops the frames farthest from `t` until the cache fits its budget, but not the
    /// read-ahead (half of the budget at most) nor, near its end, the start of the loop: they
    /// would be decoded again at once, over and over.
    fn evict(&mut self, t: f64) {
        let (from, to) = self.loop_head(t).unwrap_or((t, t));
        // The frame that fills the half is over it.
        let ahead = self.covering(t).zip(self.fits(t, 2)).map_or(t, |(f, half)| t + half.min(LOOKAHEAD) + f.dur);
        while self.bytes > self.budget {
            let spare = |f: &Frame| (f.pts + f.dur <= from || f.pts >= to) && (f.pts <= t || f.pts > ahead);
            let first = self.frames.iter().find(|(_, f)| spare(f));
            let last = self.frames.iter().rev().find(|(_, f)| spare(f));
            let (Some((&k0, f0)), Some((&k1, f1))) = (first, last) else {
                break;
            };
            let (d0, d1) = (t - (f0.pts + f0.dur), f1.pts - t);
            let (k, d) = if d0 >= d1 { (k0, d0) } else { (k1, d1) };
            // Never the frame on screen (read-ahead is capped at half the budget anyway).
            if d <= 0.0 {
                break;
            }
            if let Some(f) = self.frames.remove(&k) {
                self.bytes -= f.picture.bytes();
            }
        }
    }
}

/// Memory for decoded frames per video: a 32nd of the RAM, between 160 and 384 MB. A short
/// clip (960×600, 10 s at 60 fps) fits whole; 1080p keeps ~4 s, 4K ~1 s around the playhead.
fn cache_budget() -> usize {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    let ram = if unsafe { GlobalMemoryStatusEx(&mut m) }.is_ok() { m.ullTotalPhys as usize } else { 8 << 30 };
    (ram / 32).clamp(160 << 20, 384 << 20)
}

// ---------------------------------------------------------------------------
// UI handle
// ---------------------------------------------------------------------------

enum Status {
    Opening,
    Ready(VideoInfo),
    Failed(VideoError),
}

struct State {
    status: Status,
    cache: Cache,
    desired: f64,
    quit: bool,
    /// Reader seeks so far (diagnostics and tests).
    seeks: u64,
    /// Decoding stopped on errors after the file opened.
    failed: Option<VideoError>,
}

struct Shared {
    state: Mutex<State>,
    cond: Condvar,
    pool: Arc<BufferPool>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// UI-side handle of a video being decoded.
pub struct Video {
    shared: Arc<Shared>,
    /// The frame on screen.
    shown: Option<Frame>,
    /// Since when the frame for the requested time has been missing.
    uncovered_since: Option<Instant>,
    pub info: Option<VideoInfo>,
    pub error: Option<VideoError>,
}

impl Video {
    pub fn open(source: MediaSource, ctx: egui::Context) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(State { status: Status::Opening, cache: Cache::new(), desired: 0.0, quit: false, seeks: 0, failed: None }),
            cond: Condvar::new(),
            pool: Arc::new(BufferPool::default()),
        });
        let thread_shared = shared.clone();
        let spawned = std::thread::Builder::new()
            .name("decoder".into())
            .spawn(move || decoder_thread(source, thread_shared, ctx));
        let mut video = Self { shared, shown: None, uncovered_since: None, info: None, error: None };
        if let Err(e) = spawned {
            video.error = Some(VideoError::Other(e.to_string()));
        }
        video
    }

    /// Picks up the result of opening the file. Returns true when it changed.
    pub fn poll_status(&mut self) -> bool {
        if self.error.is_some() {
            return false;
        }
        if self.info.is_some() {
            // Decoding gave up after the file opened.
            let failed = self.shared.lock().failed.clone();
            self.error = failed;
            return self.error.is_some();
        }
        match &self.shared.lock().status {
            Status::Opening => false,
            Status::Ready(info) => {
                self.info = Some(info.clone());
                true
            }
            Status::Failed(e) => {
                self.error = Some(e.clone());
                true
            }
        }
    }

    /// While playing in a loop: the last media time it shows and the one it starts over from, to
    /// have the start decoded by then.
    pub fn set_loop(&self, looped: Option<(f64, f64)>) {
        let mut st = self.shared.lock();
        if st.cache.looped != looped {
            st.cache.looped = looped;
            self.shared.cond.notify_all();
        }
    }

    /// Asks for the frame at media time `desired`. Returns a frame when the picture to show
    /// changed: the exact one if decoded, otherwise the nearest decoded one for now.
    pub fn update(&mut self, desired: f64) -> Option<Frame> {
        self.info.as_ref()?;
        let (covering, pick) = {
            let mut st = self.shared.lock();
            if st.desired != desired {
                st.desired = desired;
                self.shared.cond.notify_all();
            }
            let covering = st.cache.covering(desired).cloned();
            let pick = covering.clone().or_else(|| st.cache.nearest(desired).cloned());
            (covering.is_some(), pick)
        };
        if covering {
            self.uncovered_since = None;
        } else {
            self.uncovered_since.get_or_insert_with(Instant::now);
        }
        let f = pick?;
        if self.shown.as_ref().is_some_and(|s| key(s.pts) == key(f.pts)) {
            return None;
        }
        self.shown = Some(f.clone());
        Some(f)
    }

    /// The frame for the requested time is still being decoded (playback waits for it,
    /// but not forever).
    pub fn waiting(&self) -> bool {
        self.info.is_some() && self.uncovered_since.is_some_and(|t| t.elapsed() < Duration::from_millis(2500))
    }

    /// pts / duration of the frame on screen.
    pub fn shown_frame(&self) -> Option<(f64, f64)> {
        self.shown.as_ref().map(|f| (f.pts, f.dur))
    }

    /// The decoded frames next to the one on screen, nearest first: up to `n` before it and
    /// `n` after it, as far as they follow each other without a gap.
    pub fn neighbors(&self, n: usize) -> (Vec<Frame>, Vec<Frame>) {
        let Some(shown) = &self.shown else { return (Vec::new(), Vec::new()) };
        let st = self.shared.lock();
        let k = key(shown.pts);
        let mut before = Vec::new();
        let mut edge = shown.pts;
        for (_, f) in st.cache.frames.range(..k).rev().take(n) {
            if edge - (f.pts + f.dur) > f.dur * 0.5 {
                break;
            }
            edge = f.pts;
            before.push(f.clone());
        }
        let mut after = Vec::new();
        let mut edge = shown.pts + shown.dur;
        for (_, f) in st.cache.frames.range(k + 1..).take(n) {
            if f.pts - edge > f.dur * 0.5 {
                break;
            }
            edge = f.pts + f.dur;
            after.push(f.clone());
        }
        (before, after)
    }
}

impl Drop for Video {
    fn drop(&mut self) {
        let mut st = self.shared.lock();
        st.quit = true;
        self.shared.cond.notify_all();
    }
}

// ---------------------------------------------------------------------------
// Decoder thread
// ---------------------------------------------------------------------------

fn decoder_thread(source: MediaSource, shared: Arc<Shared>, ctx: egui::Context) {
    unsafe {
        let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let mf = MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).is_ok();
        if let Err(e) = run(&source, &shared, &ctx) {
            let mut st = shared.lock();
            if matches!(st.status, Status::Opening) {
                st.status = Status::Failed(classify(&e));
            } else if !st.quit {
                let msg = e.message();
                st.failed = Some(VideoError::Decode(format!("{} (0x{:08X})", msg.trim(), e.code().0 as u32)));
            }
        }
        // Free the pictures on this thread, not in the UI.
        let frames = std::mem::take(&mut shared.lock().cache.frames);
        drop(frames);
        ctx.request_repaint();
        if mf {
            let _ = MFShutdown();
        }
        if com {
            CoUninitialize();
        }
    }
}

pub(crate) fn classify(e: &windows::core::Error) -> VideoError {
    let code = e.code();
    if code == MF_E_UNSUPPORTED_BYTESTREAM_TYPE {
        VideoError::Unsupported
    } else if code == MF_E_TOPO_CODEC_NOT_FOUND || code == MF_E_INVALIDMEDIATYPE {
        VideoError::NoDecoder
    } else if code == MF_E_INVALIDSTREAMNUMBER {
        VideoError::NoVideo
    } else if code.0 as u32 == 0x8007_0002 || code.0 as u32 == 0x8007_0003 {
        VideoError::NotFound
    } else {
        let msg = e.message();
        let msg = msg.trim();
        VideoError::Other(if msg.is_empty() { format!("0x{:08X}", code.0 as u32) } else { format!("{msg} (0x{:08X})", code.0 as u32) })
    }
}

const VIDEO_STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

/// Where the visible NV12 picture sits inside the decoder's buffers.
struct Layout {
    buf_h: usize,
    stride: usize,
    crop_x: usize,
    crop_y: usize,
    w: usize,
    h: usize,
    color: ColorSpace,
}

/// Where pictures come from: Media Foundation for videos, the files for image sequences.
pub(crate) enum Source {
    Mf(MfSource),
    Images(crate::sequence::Images),
}

pub(crate) struct MfSource {
    reader: IMFSourceReader,
    native: IMFMediaType,
    layout: Layout,
    fps: f64,
    /// How late Media Foundation puts the first frame, taken off every time. It does not apply
    /// an MP4's edit list, so a clip with B-frames (x264 through ffmpeg) starts a few frames
    /// after 0 and would lose as many at the end, and run that much behind a clip without.
    shift: f64,
    /// The first frame, read at opening to find `shift`: the first `read` returns it.
    pending: Option<Sample>,
}

impl Source {
    pub(crate) unsafe fn open(source: &MediaSource) -> windows::core::Result<(Self, VideoInfo)> {
        if let MediaSource::File(path) = source {
            if crate::sequence::is_image(path) {
                let (s, info) = crate::sequence::Images::open(path)?;
                return Ok((Self::Images(s), info));
            }
        }
        let (s, info) = unsafe { MfSource::open(source)? };
        Ok((Self::Mf(s), info))
    }

    /// Whether seeking costs nothing (image sequences).
    pub(crate) fn cheap_seek(&self) -> bool {
        matches!(self, Self::Images(_))
    }

    /// The frame rate the source declares (0 if none).
    pub(crate) fn fps(&self) -> f64 {
        match self {
            Self::Mf(s) => s.fps,
            Self::Images(s) => s.fps(),
        }
    }

    pub(crate) fn seek(&mut self, t: f64) -> windows::core::Result<()> {
        match self {
            Self::Mf(s) => s.seek(t),
            Self::Images(s) => {
                s.seek(t);
                Ok(())
            }
        }
    }

    pub(crate) fn read(&mut self, frame_dur: f64) -> windows::core::Result<Read> {
        match self {
            Self::Mf(s) => s.read(frame_dur),
            Self::Images(s) => Ok(s.read()),
        }
    }

    pub(crate) fn convert(&self, sample: &Sample, pool: &Arc<BufferPool>) -> windows::core::Result<Picture> {
        match (self, &sample.inner) {
            (Self::Mf(s), Inner::Mf(m)) => s.convert(m, pool),
            (Self::Images(s), Inner::Image(i)) => s.convert(*i, pool),
            _ => Err(windows::core::Error::from(MF_E_INVALIDREQUEST)),
        }
    }
}

unsafe fn read_ratio(t: &IMFMediaType, key: &GUID) -> Option<(u32, u32)> {
    let v = unsafe { t.GetUINT64(key) }.ok()?;
    let (a, b) = ((v >> 32) as u32, v as u32);
    (a > 0 && b > 0).then_some((a, b))
}

unsafe fn read_aperture(t: &IMFMediaType) -> Option<(usize, usize, usize, usize)> {
    let mut area = MFVideoArea::default();
    let bytes = unsafe {
        std::slice::from_raw_parts_mut(&mut area as *mut MFVideoArea as *mut u8, size_of::<MFVideoArea>())
    };
    unsafe { t.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, bytes, None) }.ok()?;
    let (x, y) = (area.OffsetX.value.max(0) as usize, area.OffsetY.value.max(0) as usize);
    let (w, h) = (area.Area.cx.max(0) as usize, area.Area.cy.max(0) as usize);
    (w > 0 && h > 0).then_some((x, y, w, h))
}

unsafe fn read_color(types: &[&IMFMediaType], height: usize) -> ColorSpace {
    let get = |key: &GUID| types.iter().find_map(|t| unsafe { t.GetUINT32(key) }.ok());
    let matrix = match get(&MF_MT_YUV_MATRIX).map(|v| v as i32) {
        Some(v) if v == MFVideoTransferMatrix_BT601.0 => Matrix::Bt601,
        Some(v) if v == MFVideoTransferMatrix_BT709.0 => Matrix::Bt709,
        Some(v) if v == MFVideoTransferMatrix_BT2020_10.0 || v == MFVideoTransferMatrix_BT2020_12.0 => Matrix::Bt2020,
        _ if height >= 720 => Matrix::Bt709,
        _ => Matrix::Bt601,
    };
    let full_range = get(&MF_MT_VIDEO_NOMINAL_RANGE).is_some_and(|v| v as i32 == MFNominalRange_0_255.0);
    ColorSpace { matrix, full_range }
}

fn codec_name(subtype: &GUID) -> String {
    let known = match *subtype {
        s if s == MFVideoFormat_H264 => "H.264",
        s if s == MFVideoFormat_HEVC => "HEVC",
        s if s == MFVideoFormat_AV1 => "AV1",
        s if s == MFVideoFormat_VP90 => "VP9",
        s if s == MFVideoFormat_VP80 => "VP8",
        s if s == MFVideoFormat_MP4V || s == MFVideoFormat_M4S2 || s == MFVideoFormat_MP43 => "MPEG-4",
        s if s == MFVideoFormat_MPEG2 => "MPEG-2",
        s if s == MFVideoFormat_WMV1 || s == MFVideoFormat_WMV2 || s == MFVideoFormat_WMV3 => "WMV",
        s if s == MFVideoFormat_WVC1 => "VC-1",
        s if s == MFVideoFormat_MJPG => "MJPEG",
        s if s == MFVideoFormat_H263 => "H.263",
        _ => "",
    };
    if !known.is_empty() {
        return known.to_owned();
    }
    // Media Foundation video subtypes carry the FourCC in their first field.
    let cc = subtype.data1.to_le_bytes();
    if cc.iter().all(|b| b.is_ascii_graphic() || *b == b' ') {
        String::from_utf8_lossy(&cc).trim().to_uppercase()
    } else {
        "?".to_owned()
    }
}

/// Worker threads per video decoder (0 = the decoder's own choice).
///
/// The stock H.264 / HEVC decoders start one worker per logical CPU and keep frames in flight
/// on each. Paused 4K H.264 with a full pipeline on a 32-thread CPU (i9-13980HX):
/// default 854 MB / ~105 fps, 8 workers 590 MB / ~110 fps, 6 workers 519 MB / 97 fps,
/// 4 workers 445 MB / 81 fps. Six keeps headroom for 4K60 up to 1.5x; seeks get faster too.
pub static DECODER_THREADS: AtomicU32 = AtomicU32::new(6);

unsafe fn limit_decoder_threads(reader: &IMFSourceReader) {
    let cpus = std::thread::available_parallelism().map_or(1, |n| n.get()) as u32;
    let n = DECODER_THREADS.load(Ordering::Relaxed);
    if n == 0 || n >= cpus {
        return;
    }
    unsafe {
        let Ok(ex) = reader.cast::<IMFSourceReaderEx>() else { return };
        for i in 0..4 {
            let mut mft: Option<IMFTransform> = None;
            if ex.GetTransformForStream(VIDEO_STREAM, i, None, &mut mft).is_err() {
                break;
            }
            if let Some(api) = mft.and_then(|m| m.cast::<ICodecAPI>().ok()) {
                // VT_I4; the decoder rejects VT_UI4 with E_INVALIDARG.
                let _ = api.SetValue(&CODECAPI_AVDecNumWorkerThreads, &VARIANT::from(n as i32));
            }
        }
    }
}

/// One decoded sample, before conversion.
pub(crate) struct Sample {
    pub pts: f64,
    pub dur: f64,
    inner: Inner,
}

enum Inner {
    Mf(IMFSample),
    /// The frame of an image sequence, decoded on conversion.
    Image(usize),
}

impl Sample {
    pub(crate) fn image(pts: f64, dur: f64, index: usize) -> Self {
        Self { pts, dur, inner: Inner::Image(index) }
    }
}

pub(crate) enum Read {
    Frame(Sample),
    /// Nothing this time (stream tick, gap); read again.
    Again,
    End,
}

/// The bytes of a video for Media Foundation. Through our own stream, which lets other programs
/// write the file meanwhile: a new version can be rendered over it and reloaded.
pub(crate) fn byte_stream(source: &MediaSource) -> windows::core::Result<IMFByteStream> {
    match source {
        MediaSource::File(path) => {
            let len = std::fs::metadata(path)
                .map_err(|e| windows::core::Error::from(windows::core::HRESULT::from_win32(e.raw_os_error().unwrap_or(2) as u32)))?
                .len();
            crate::stream::region_byte_stream(path, 0, len, &source.name())
        }
        MediaSource::Region { file, offset, length, name } => crate::stream::region_byte_stream(file, *offset, *length, name),
    }
}

impl MfSource {
    unsafe fn open(source: &MediaSource) -> windows::core::Result<(Self, VideoInfo)> {
        unsafe {
            let mut attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attrs, 2)?;
            let attrs = attrs.unwrap();
            attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
            let reader = MFCreateSourceReaderFromByteStream(&byte_stream(source)?, &attrs)?;
            let has_audio = reader.GetNativeMediaType(MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32, 0).is_ok();

            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            reader.SetStreamSelection(VIDEO_STREAM, true)?;

            let native = reader.GetNativeMediaType(VIDEO_STREAM, 0)?;
            let codec = codec_name(&native.GetGUID(&MF_MT_SUBTYPE).unwrap_or_default());
            let fps = read_ratio(&native, &MF_MT_FRAME_RATE).map(|(n, d)| n as f64 / d as f64).unwrap_or(0.0);
            let par = read_ratio(&native, &MF_MT_PIXEL_ASPECT_RATIO)
                .map(|(n, d)| n as f32 / d as f32)
                .unwrap_or(1.0);

            let out = MFCreateMediaType()?;
            out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
            reader.SetCurrentMediaType(VIDEO_STREAM, None, &out)?;
            limit_decoder_threads(&reader);

            let duration = reader
                .GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)
                .ok()
                .and_then(|pv: PROPVARIANT| u64::try_from(&pv).ok())
                .map(|d| d as f64 / HNS)
                .unwrap_or(0.0);

            let layout = Self::read_layout(&reader, &native)?;
            let info = VideoInfo {
                width: layout.w,
                height: layout.h,
                aspect: layout.w as f32 * par / layout.h.max(1) as f32,
                duration,
                fps,
                codec,
                first_pts: 0.0,
                has_audio,
            };
            let mut s = Self { reader, native, layout, fps, shift: 0.0, pending: None };
            s.find_shift();
            Ok((s, info))
        }
    }

    unsafe fn read_layout(reader: &IMFSourceReader, native: &IMFMediaType) -> windows::core::Result<Layout> {
        unsafe {
            let cur = reader.GetCurrentMediaType(VIDEO_STREAM)?;
            let (bw, bh) = read_ratio(&cur, &MF_MT_FRAME_SIZE).ok_or_else(|| windows::core::Error::from(MF_E_INVALIDMEDIATYPE))?;
            let (bw, bh) = (bw as usize, bh as usize);
            let fits = |a: &(usize, usize, usize, usize)| a.0 + a.2 <= bw && a.1 + a.3 <= bh;
            let crop = read_aperture(&cur)
                .filter(fits)
                .or_else(|| read_aperture(native).filter(fits))
                .unwrap_or((0, 0, bw, bh));
            let stride = cur
                .GetUINT32(&MF_MT_DEFAULT_STRIDE)
                .ok()
                .map(|s| (s as i32).unsigned_abs() as usize)
                .filter(|&s| s >= bw)
                .unwrap_or(bw);
            Ok(Layout {
                buf_h: bh,
                stride,
                crop_x: crop.0 & !1,
                crop_y: crop.1 & !1,
                w: crop.2,
                h: crop.3,
                color: read_color(&[&cur, native], crop.3),
            })
        }
    }

    /// Reads the first frame: a start a few frames after 0 is the delay of B-frames, which the
    /// edit list (not applied by Media Foundation) takes back. A later start is the clip's own.
    fn find_shift(&mut self) {
        let fd = if self.fps > 0.0 { 1.0 / self.fps } else { 0.0 };
        for _ in 0..1000 {
            match self.read(fd) {
                Ok(Read::Frame(f)) => {
                    let fd = if fd > 0.0 { fd } else { f.dur };
                    if f.pts > EPS && f.pts <= 4.5 * fd {
                        self.shift = f.pts;
                    }
                    self.pending = Some(Sample { pts: f.pts - self.shift, ..f });
                    return;
                }
                Ok(Read::Again) => {}
                Ok(Read::End) | Err(_) => return,
            }
        }
    }

    fn seek(&mut self, t: f64) -> windows::core::Result<()> {
        self.pending = None;
        let hns = ((t.max(0.0) + self.shift) * HNS) as i64;
        let set = |hns: i64| unsafe { self.reader.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(hns)) };
        // With the shift the last frames lie past the duration Media Foundation knows, which
        // refuses them: seek a second earlier and read through.
        set(hns).or_else(|e| if hns > 0 { set((hns - HNS as i64).max(0)) } else { Err(e) })
    }

    /// Decodes the next sample. `frame_dur` is used when the sample carries no duration.
    fn read(&mut self, frame_dur: f64) -> windows::core::Result<Read> {
        if let Some(first) = self.pending.take() {
            return Ok(Read::Frame(first));
        }
        let mut flags = 0u32;
        let mut ts = 0i64;
        let mut sample: Option<IMFSample> = None;
        unsafe { self.reader.ReadSample(VIDEO_STREAM, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample))? };
        if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
            return Err(windows::core::Error::from(MF_E_INVALIDREQUEST));
        }
        if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
            self.layout = unsafe { Self::read_layout(&self.reader, &self.native)? };
        }
        let Some(sample) = sample else {
            return Ok(if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 { Read::End } else { Read::Again });
        };
        let dur = unsafe { sample.GetSampleDuration() }
            .ok()
            .filter(|d| *d > 0)
            .map(|d| d as f64 / HNS)
            .unwrap_or(frame_dur);
        Ok(Read::Frame(Sample { pts: ts as f64 / HNS - self.shift, dur, inner: Inner::Mf(sample) }))
    }

    /// Copies a decoded NV12 sample into a tightly packed picture.
    fn convert(&self, sample: &IMFSample, pool: &Arc<BufferPool>) -> windows::core::Result<Picture> {
        unsafe {
            let l = &self.layout;
            let buffer = sample.GetBufferByIndex(0)?;
            let mut scan0: *mut u8 = std::ptr::null_mut();
            let mut pitch = 0i32;
            let mut len: Option<usize> = None;
            let mut locked_2d: Option<IMF2DBuffer> = None;
            if let Ok(b2) = buffer.cast::<IMF2DBuffer2>() {
                let mut start = std::ptr::null_mut();
                let mut size = 0u32;
                b2.Lock2DSize(MF2DBuffer_LockFlags_Read, &mut scan0, &mut pitch, &mut start, &mut size)?;
                len = Some(size as usize - (scan0 as usize).saturating_sub(start as usize));
                locked_2d = Some(b2.cast()?);
            } else if let Ok(b2d) = buffer.cast::<IMF2DBuffer>() {
                b2d.Lock2D(&mut scan0, &mut pitch)?;
                locked_2d = Some(b2d);
            } else {
                let mut size = 0u32;
                buffer.Lock(&mut scan0, None, Some(&mut size))?;
                pitch = l.stride as i32;
                len = Some(size as usize);
            }

            let result = (|| {
                if pitch <= 0 || scan0.is_null() {
                    return Err(windows::core::Error::from(MF_E_INVALIDMEDIATYPE));
                }
                let pitch = pitch as usize;
                let (cw, ch) = (l.w.div_ceil(2), l.h.div_ceil(2));
                // Luma rows of the padded height, then the chroma rows.
                let mut buf_h = l.buf_h;
                if let Some(len) = len {
                    if pitch * (buf_h + buf_h.div_ceil(2)) > len {
                        buf_h = (len / pitch) * 2 / 3;
                    }
                }
                if l.crop_y + l.h > buf_h || l.crop_x + l.w > pitch || (l.crop_y / 2 + ch) * pitch + buf_h * pitch > len.unwrap_or(usize::MAX) {
                    return Err(windows::core::Error::from(MF_E_INVALIDMEDIATYPE));
                }
                let mut y = pool.take(l.w * l.h);
                for row in 0..l.h {
                    let p = scan0.add((l.crop_y + row) * pitch + l.crop_x);
                    y.extend_from_slice(std::slice::from_raw_parts(p, l.w));
                }
                let uv_base = scan0.add(buf_h * pitch);
                let mut uv = pool.take(cw * ch * 2);
                for row in 0..ch {
                    let p = uv_base.add((l.crop_y / 2 + row) * pitch + l.crop_x);
                    uv.extend_from_slice(std::slice::from_raw_parts(p, cw * 2));
                }
                Ok(Picture { width: l.w, height: l.h, y, uv, color: l.color, full_chroma: false, pool: pool.clone() })
            })();

            match &locked_2d {
                Some(b) => b.Unlock2D()?,
                None => buffer.Unlock()?,
            }
            result
        }
    }
}

fn run(source: &MediaSource, shared: &Shared, ctx: &egui::Context) -> windows::core::Result<()> {
    let (mut src, mut info) = unsafe { Source::open(source)? };
    let mut frame_dur = info.frame_dur();
    let pool = shared.pool.clone();

    // The first frame comes before the video counts as open: its time numbers the frames,
    // and it is on screen right away.
    let mut first = None;
    for _ in 0..1000 {
        match src.read(frame_dur)? {
            Read::Frame(s) => {
                first = Some(s);
                break;
            }
            Read::Again => {}
            Read::End => break,
        }
    }
    let Some(first) = first else { return Err(MF_E_INVALIDSTREAMNUMBER.into()) };
    if src.fps() <= 0.0 {
        frame_dur = first.dur;
    }
    info.first_pts = first.pts;
    // End time of the last frame read: where the reader stands.
    let mut read_end: Option<f64> = Some(first.pts + first.dur);
    let mut last_read: Option<f64> = Some(first.pts);
    {
        let picture = src.convert(&first, &pool)?;
        let mut st = shared.lock();
        st.cache.first = Some(first.pts);
        st.cache.insert(Frame { pts: first.pts, dur: first.dur, picture: Arc::new(picture) });
        st.status = Status::Ready(info);
    }
    drop(first);
    ctx.request_repaint();

    // The next frame read is the first after seeking to `target`.
    let mut fresh: Option<f64> = None;
    // The time last seeked to: the reader comes from the keyframe before it, however far back
    // that is, and is read through up to it rather than seeked again.
    let mut seeked: Option<f64> = None;
    let mut eof = false;
    let mut errors = 0;

    loop {
        // What to decode next: the frame for `desired` if missing, else read-ahead.
        let need = {
            let mut st = shared.lock();
            loop {
                if st.quit {
                    return Ok(());
                }
                let t = st.desired;
                let c = &st.cache;
                let need = if c.covering(t).is_some() {
                    c.read_ahead(t)
                } else {
                    // Past the end of the stream the last frame stands in.
                    Some(c.last.map_or(t, |l| t.min(l)))
                };
                match need {
                    Some(n) if !(eof && read_end.is_some_and(|e| n >= e - EPS) && st.cache.last.is_some()) => break n,
                    _ => st = shared.cond.wait_timeout(st, Duration::from_millis(100)).unwrap_or_else(|e| e.into_inner()).0,
                }
            }
        };

        // Keep reading when the target is just ahead, seek otherwise.
        // A frame of a sequence is as quick to reach by seeking: never decode the ones between.
        let through = if src.cheap_seek() { frame_dur * 0.5 } else { DECODE_THROUGH };
        let ahead = read_end.filter(|_| !eof).is_some_and(|e| need >= e - frame_dur * 0.5 && need < e + through);
        let on_the_way = !eof && seeked.is_some_and(|s| (s - need).abs() < EPS) && read_end.is_some_and(|e| need >= e - frame_dur * 0.5);
        if !ahead && !on_the_way {
            dlog!("dec seek {need:.4} (reader at {read_end:?}, eof {eof})");
            if let Err(e) = src.seek(need) {
                errors += 1;
                if errors > 20 {
                    return Err(e);
                }
                std::thread::sleep(Duration::from_millis(20));
                continue;
            }
            shared.lock().seeks += 1;
            seeked = Some(need);
            read_end = None;
            fresh = Some(need);
            last_read = None;
            eof = false;
        }

        let mut read = src.read(frame_dur);
        for _ in 0..100 {
            if !matches!(read, Ok(Read::Again)) {
                break;
            }
            read = src.read(frame_dur);
        }
        let sample = match read {
            Ok(Read::Frame(s)) => s,
            Ok(Read::Again) => continue,
            Ok(Read::End) => {
                eof = true;
                match last_read {
                    // The frame read just before the end is the last one of the stream.
                    Some(l) => shared.lock().cache.last = Some(l),
                    // Seeked past every frame: read the tail from a bit earlier.
                    None => {
                        errors += 1;
                        if errors > 20 {
                            return Ok(());
                        }
                        read_end = None;
                        let back = (need - DECODE_THROUGH).max(0.0);
                        if src.seek(back).is_ok() {
                            fresh = Some(back);
                            eof = false;
                        }
                    }
                }
                continue;
            }
            Err(e) => {
                errors += 1;
                if errors > 20 {
                    return Err(e);
                }
                eof = true;
                std::thread::sleep(Duration::from_millis(20));
                continue;
            }
        };
        errors = 0;
        if src.fps() <= 0.0 {
            frame_dur = sample.dur;
        }
        // Nothing precedes the first frame after a seek to an earlier time: that is the
        // start of the stream.
        if let Some(target) = fresh.take() {
            if target < 0.5 && sample.pts > target + EPS {
                shared.lock().cache.first = Some(sample.pts);
            }
        }
        last_read = Some(sample.pts);
        read_end = Some(sample.pts + sample.dur);
        // On the way from a keyframe far back only the last frames before the target are kept.
        if seeked.is_some_and(|s| (s - need).abs() < EPS) && sample.pts + sample.dur < need - DECODE_THROUGH {
            continue;
        }

        if shared.lock().cache.contains(sample.pts) {
            continue;
        }
        let Ok(picture) = src.convert(&sample, &pool) else { continue };
        let (pts, dur) = (sample.pts, sample.dur);
        drop(sample);
        let mut st = shared.lock();
        st.cache.insert(Frame { pts, dur, picture: Arc::new(picture) });
        let t = st.desired;
        st.cache.evict(t);
        let wanted = st.cache.covering(t).is_none_or(|f| key(f.pts) == key(pts));
        drop(st);
        dlog!("dec cached {pts:.4}");
        if wanted {
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    //! Run with: DUO_TEST_FILE=clip.mp4 cargo test --release decoder -- --nocapture
    //! Clips from `examples/gen.rs` carry their frame index in the top-left blocks.
    use super::*;

    fn private_mb() -> usize {
        use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
        use windows::Win32::System::Threading::GetCurrentProcess;
        let mut c = PROCESS_MEMORY_COUNTERS::default();
        unsafe {
            let _ = GetProcessMemoryInfo(GetCurrentProcess(), &mut c, size_of::<PROCESS_MEMORY_COUNTERS>() as u32);
        }
        c.PagefileUsage >> 20
    }

    fn frame_index(p: &Picture) -> usize {
        let mut v = 0;
        for b in 0..12 {
            v = (v << 1) | usize::from(p.y[16 * p.width + b * 32 + 16] > 128);
        }
        v
    }

    fn open(path: &str) -> Video {
        let mut v = Video::open(MediaSource::File(PathBuf::from(path)), egui::Context::default());
        while !v.poll_status() {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(v.error.is_none(), "{:?}", v.error);
        v
    }

    fn seeks(v: &Video) -> u64 {
        v.shared.lock().seeks
    }

    /// Waits until the frame covering `desired` is on screen.
    fn settle(v: &mut Video, desired: f64) -> (Frame, Duration) {
        let t0 = Instant::now();
        loop {
            v.update(desired);
            let first = v.shared.lock().cache.first;
            if let Some(f) = &v.shown {
                let before_first = first.is_some_and(|p| desired < p && key(p) == key(f.pts));
                if before_first || (f.pts <= desired + EPS && desired < f.pts + f.dur) {
                    return (f.clone(), t0.elapsed());
                }
            }
            assert!(t0.elapsed() < Duration::from_secs(10), "timeout waiting for {desired}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// A grey picture of `w`×`h`, for cache tests.
    fn blank(w: usize, h: usize) -> Arc<Picture> {
        let color = ColorSpace { matrix: Matrix::Bt709, full_range: false };
        Arc::new(Picture { width: w, height: h, y: vec![128; w * h], uv: vec![128; w * h / 2], color, full_chroma: false, pool: Arc::default() })
    }

    /// After a jump back (a loop starting over) the frames left from the end of the clip are not
    /// read-ahead: they must not stop the decoder from reading ahead.
    #[test]
    fn frames_of_the_end_are_not_read_ahead() {
        let fd = 1.0 / 60.0;
        let mut c = Cache::new();
        let size = blank(64, 64).bytes();
        c.budget = size * 100;
        for n in 200..300 {
            c.insert(Frame { pts: n as f64 * fd, dur: fd, picture: blank(64, 64) });
        }
        // Back at the start, one frame decoded.
        c.insert(Frame { pts: 0.0, dur: fd, picture: blank(64, 64) });
        c.evict(0.0);
        assert!(!c.ahead_full(0.0), "the end of the clip counts as read-ahead");
        // Reading ahead takes half of the budget, and pushes out the end of the clip, not itself.
        let mut n = 1;
        while !c.ahead_full(0.0) {
            c.insert(Frame { pts: n as f64 * fd, dur: fd, picture: blank(64, 64) });
            c.evict(0.0);
            n += 1;
            assert!(n <= 100, "read-ahead never fills");
        }
        assert!((49..=51).contains(&n), "{n} frames ahead");
        assert!((c.run_end(0.0) - n as f64 * fd).abs() < 1e-6, "read-ahead has holes");
        assert!(c.bytes <= c.budget);
    }

    /// Near the end of a loop its start is decoded next, stays in the cache, and does not take
    /// the place of the frames still to play.
    #[test]
    fn the_start_of_a_loop_is_ready_at_its_end() {
        let fd = 1.0 / 60.0;
        let frame = |n: i64| Frame { pts: n as f64 * fd, dur: fd, picture: blank(64, 64) };
        // Room for 7 frames (8K), 32 or 33 (4K), 72 (1440p), 120 or 129 (1080p), of a loop of 300.
        for room in [7, 32, 33, 72, 120, 129] {
            let mut c = Cache::new();
            c.budget = blank(64, 64).bytes() * room;
            c.looped = Some((300.0 * fd - 0.0005, 0.0));
            let mut head_from = None;
            for n in 150..300 {
                let t = (n as f64 + 0.5) * fd;
                if c.covering(t).is_none() {
                    c.insert(frame(n));
                    c.evict(t);
                }
                // The decoder is quick: all it wants before the next tick.
                let mut decoded = 0;
                while let Some(need) = c.read_ahead(t) {
                    let k = (need / fd).round() as i64;
                    if k < 100 && head_from.is_none() {
                        head_from = Some(n);
                    }
                    assert!(k < 100 || head_from.is_none(), "back to frame {k} after the start of the loop");
                    c.insert(frame(k));
                    c.evict(t);
                    decoded += 1;
                    assert!(decoded < 200, "decodes and drops the same frames over and over");
                }
                assert!(c.covering(t).is_some());
                assert!(c.bytes <= c.budget, "{} frames in room for {room}", c.frames.len());
            }
            let ready = (c.run_end(0.0) / fd).round() as usize;
            println!("room for {room}: the start from frame {head_from:?} on, {ready} frames ready");
            assert_eq!(ready, (room / 4).min(30));
        }
    }

    /// Plays clips in a loop the way `App::tick` does (60 ticks a second, the clock stands while
    /// a frame is missing) and measures the pace: timeline seconds per real second, each half
    /// second. Run with DUO_TEST_PACE_FILE=a.mp4[|b.mp4], clips longer than the cache holds.
    #[test]
    fn playback_keeps_its_pace() {
        let Ok(paths) = std::env::var("DUO_TEST_PACE_FILE") else {
            eprintln!("DUO_TEST_PACE_FILE not set, skipping");
            return;
        };
        let mut videos: Vec<Video> = paths.split('|').map(open).collect();
        let total = videos.iter().map(|v| v.info.as_ref().unwrap().duration).fold(0.0, f64::max);
        for v in &mut videos {
            settle(v, 0.0);
        }
        let tick = Duration::from_micros(16_667);
        let mut t = 0.0;
        let mut worst = f64::INFINITY;
        for pass in 0..3 {
            let (mut last, start) = (Instant::now(), Instant::now());
            let (mut mark, mut mark_t) = (Instant::now(), t);
            let (mut stalls, mut at_start, mut paces) = (0, 0.0, Vec::new());
            loop {
                std::thread::sleep(tick.saturating_sub(last.elapsed()));
                let now = Instant::now();
                let dt = (now - last).as_secs_f64();
                last = now;
                if videos.iter().any(Video::waiting) {
                    stalls += 1;
                    if t < 0.05 {
                        at_start += dt;
                    }
                } else {
                    t += dt;
                }
                let end = t >= total;
                if end || t - mark_t >= 0.5 {
                    let real = mark.elapsed().as_secs_f64();
                    if real > 0.2 {
                        paces.push((t - mark_t) / real);
                    }
                    (mark, mark_t) = (Instant::now(), t);
                }
                if end {
                    t = 0.0;
                }
                for v in &mut videos {
                    let last = v.info.as_ref().unwrap().duration - 0.0005;
                    v.set_loop(Some((last, 0.0)));
                    v.update(t.min(last));
                }
                if end {
                    break;
                }
            }
            let list: Vec<String> = paces.iter().map(|p| format!("{p:.2}")).collect();
            println!(
                "pass {pass}: {total:.2} s in {:.2} s, {stalls} ticks standing ({:.0} ms at the start), seeks {:?}, pace {}",
                start.elapsed().as_secs_f64(),
                at_start * 1000.0,
                videos.iter().map(seeks).collect::<Vec<_>>(),
                list.join(" ")
            );
            worst = paces.iter().copied().fold(worst, f64::min);
        }
        assert!(worst > 0.95, "playback slowed down to {worst:.2}x");
    }

    /// Clips whose first frame starts after 0 (B-frame delay): holding the playhead at 0 must
    /// not re-seek over and over. Run with DUO_TEST_OFFSET_FILE=clip.mp4 (x264 with B-frames).
    #[test]
    fn holding_before_first_frame_is_stable() {
        let Ok(path) = std::env::var("DUO_TEST_OFFSET_FILE") else {
            eprintln!("DUO_TEST_OFFSET_FILE not set, skipping");
            return;
        };
        let mut v = open(&path);
        let t0 = Instant::now();
        let mut changes = 0;
        while t0.elapsed() < Duration::from_millis(1000) {
            if v.update(0.0).is_some() {
                changes += 1;
            }
            std::thread::sleep(Duration::from_millis(4));
        }
        println!("first frame {:?}, seeks {}, picture changes {changes}", v.shown_frame(), seeks(&v));
        assert!(v.shown.is_some(), "no frame shown at 0");
        assert!(seeks(&v) <= 1, "re-seeked {} times while holding position 0", seeks(&v));
        assert_eq!(changes, 1, "the picture at 0 kept changing");
    }

    /// The same clip keeps all its frames from 0 to its end: Media Foundation puts the first
    /// frame of x264 with B-frames a few frames late. Run with DUO_TEST_OFFSET_FILE=clip.mp4.
    #[test]
    fn offset_clip_keeps_every_frame() {
        let Ok(path) = std::env::var("DUO_TEST_OFFSET_FILE") else {
            eprintln!("DUO_TEST_OFFSET_FILE not set, skipping");
            return;
        };
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let _ = MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET);
        }
        let (mut src, info) = unsafe { Source::open(&MediaSource::File(PathBuf::from(&path))).unwrap() };
        let mut pts = Vec::new();
        loop {
            match src.read(info.frame_dur()).unwrap() {
                Read::Frame(s) => pts.push(s.pts),
                Read::Again => {}
                Read::End => break,
            }
        }
        println!("{} frames, {:.4}..{:.4}, duration {:.4}", pts.len(), pts[0], pts[pts.len() - 1], info.duration);
        assert!(pts[0].abs() < EPS, "first frame at {}", pts[0]);
        assert_eq!(pts.len() as i64, info.last_frame() + 1, "frames read vs counted");
        // After a seek too.
        src.seek(0.5).unwrap();
        let Read::Frame(s) = src.read(info.frame_dur()).unwrap() else { panic!("nothing after seeking") };
        assert!(s.pts <= 0.5 + EPS, "seeked to {}", s.pts);
    }

    /// Seeks near the end after reading a while, the way a jump to a late beat does.
    /// Run with DUO_TEST_END_FILE=clip.mp4.
    #[test]
    fn seek_near_the_end() {
        let Ok(path) = std::env::var("DUO_TEST_END_FILE") else {
            eprintln!("DUO_TEST_END_FILE not set, skipping");
            return;
        };
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let _ = MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET);
        }
        let (mut src, info) = unsafe { Source::open(&MediaSource::File(PathBuf::from(&path))).unwrap() };
        println!("duration {:.4}, shift {:.4}", info.duration, if let Source::Mf(m) = &src { m.shift } else { 0.0 });
        src.seek(info.duration / 4.0).unwrap();
        for _ in 0..200 {
            let _ = src.read(info.frame_dur());
        }
        for t in [info.duration - info.frame_dur(), info.duration - 0.5, info.duration - 2.0, info.duration / 2.0] {
            let r = src.seek(t);
            let got = match src.read(info.frame_dur()) {
                Ok(Read::Frame(s)) => format!("frame at {:.4}", s.pts),
                Ok(Read::End) => "end".into(),
                Ok(Read::Again) => "again".into(),
                Err(e) => format!("read error {e}"),
            };
            println!("seek {t:.4}: {r:?}, {got}");
            assert!(r.is_ok() && got.starts_with("frame"), "seek to {t}: {r:?}, {got}");
        }
    }

    /// Drags the playhead from the end to the start in 1.5 s (60 updates/s), like a user
    /// scrubbing backward, and reports how often the picture changed and how far it lagged.
    /// Run with DUO_TEST_SCRUB_FILE=clip.mp4.
    #[test]
    fn scrub_backward_responsiveness() {
        let Ok(path) = std::env::var("DUO_TEST_SCRUB_FILE") else {
            eprintln!("DUO_TEST_SCRUB_FILE not set, skipping");
            return;
        };
        let mut v = open(&path);
        let dur = v.info.as_ref().unwrap().duration;
        let fd = v.info.as_ref().unwrap().frame_dur();
        let end = dur - fd;
        settle(&mut v, end);
        let steps = 90;
        let mut shown = Vec::new();
        let mut lag_sum = 0.0;
        let mut lag_max: f64 = 0.0;
        let mut cur: Option<f64> = None;
        for i in 0..=steps {
            let desired = end * (1.0 - i as f64 / steps as f64);
            let t = Instant::now();
            while t.elapsed() < Duration::from_micros(16_667) {
                if let Some(f) = v.update(desired) {
                    cur = Some(f.pts);
                    if shown.last() != Some(&f.pts) {
                        shown.push(f.pts);
                    }
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            let lag = cur.map_or(dur, |p| (p - desired).abs());
            lag_sum += lag;
            lag_max = lag_max.max(lag);
        }
        let (_, settle_t) = settle(&mut v, 0.0);
        println!(
            "scrub back {dur:.2}s clip: {} distinct pictures over {} steps, lag avg {:.3}s max {:.3}s, settle at 0 in {settle_t:?}, seeks {}",
            shown.len(),
            steps + 1,
            lag_sum / (steps + 1) as f64,
            lag_max,
            seeks(&v)
        );
        // Second pass over the same range: everything that fits the cache is instant.
        let t0 = Instant::now();
        let mut hits = 0;
        for i in 0..=steps {
            let desired = end * i as f64 / steps as f64;
            if v.shared.lock().cache.covering(desired).is_some() {
                hits += 1;
            }
        }
        println!("  cached afterwards: {hits}/{} positions ({:?})", steps + 1, t0.elapsed());
    }

    #[test]
    fn decoder_seek_accuracy_and_speed() {
        let Ok(path) = std::env::var("DUO_TEST_FILE") else {
            eprintln!("DUO_TEST_FILE not set, skipping");
            return;
        };
        if let Some(n) = std::env::var("DUO_DEC_THREADS").ok().and_then(|v| v.parse().ok()) {
            DECODER_THREADS.store(n, Ordering::Relaxed);
        }
        let t0 = Instant::now();
        let mut v = open(&path);
        let info = v.info.clone().unwrap();
        println!("open: {:?} -> {info:?}", t0.elapsed());
        let fps = info.fps;

        // Sequential decode as fast as possible.
        let t0 = Instant::now();
        let mut n = 0;
        let mut pos = 0.0;
        let mut bad = 0;
        let mut color = None;
        while pos < info.duration - 0.001 {
            let (f, _) = settle(&mut v, pos);
            if frame_index(&f.picture) != (f.pts * fps).round() as usize {
                bad += 1;
            }
            color = Some(f.picture.color);
            n += 1;
            pos = f.pts + f.dur;
        }
        let el = t0.elapsed().as_secs_f64();
        println!(
            "sequential: {n} frames in {el:.2}s = {:.0} fps, {bad} mismatched, {color:?}; threads {}, private {} MB",
            n as f64 / el,
            DECODER_THREADS.load(Ordering::Relaxed),
            private_mb()
        );
        assert_eq!(bad, 0);

        // Random seeks, forward and backward.
        for &t in &[5.0, 1.0, 7.31, 0.0, info.duration - 0.01, 3.333, 3.4, 2.0, 9.95, 0.5] {
            let t = f64::min(t, info.duration - 0.01);
            let (f, took) = settle(&mut v, t);
            let idx = frame_index(&f.picture);
            let expect = (t * fps + 1e-6).floor() as usize;
            println!("seek {t:7.3}: pts {:.4} frame {idx} (expect {expect}) in {took:?}", f.pts);
            assert_eq!(idx, expect, "wrong frame after seek to {t}");
        }

        // Paused mid-file.
        settle(&mut v, 1.0);
        std::thread::sleep(Duration::from_millis(1500));
        println!("paused at 1.0 s: private {} MB, seeks {}", private_mb(), seeks(&v));
    }
}

