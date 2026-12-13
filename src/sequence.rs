//! Image sequences: numbered stills (`walk_0001.png`, `walk_0002.png`...) played as a video, and
//! a single still as a video of one frame. PNG, JPEG, TIFF, BMP, WebP... are read with WIC,
//! OpenEXR with the `exr` crate (Blender's multilayer files too: the combined pass is shown).
//!
//! A file names a sequence by its number at the end: every file next to it with the same name
//! apart from that number is a frame. `walk_v2.png` is not frame 2 of `walk_v`: a number after
//! `_v` is a version (see `project::version_of`), so it stays a still.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use crate::decoder::{BufferPool, Picture, Read, Sample, VideoInfo};

pub const IMAGE_EXT: &[&str] = &["png", "jpg", "jpeg", "bmp", "tif", "tiff", "exr", "webp"];

/// Frames per second of image sequences, times 1000 (set from the settings).
pub static FPS_MILLI: AtomicU32 = AtomicU32::new(24_000);

pub fn fps() -> f64 {
    (FPS_MILLI.load(Ordering::Relaxed) as f64 / 1000.0).clamp(1.0, 240.0)
}

pub fn is_image(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| IMAGE_EXT.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// A file stem as its name and its frame number: "walk_0012" is ("walk_", "0012"), and so is
/// the pattern "walk_####" with "####". No number, or a version number ("walk_v2"), gives an
/// empty number.
fn split(stem: &str) -> (&str, &str) {
    let mut digits = stem.len() - stem.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    if digits == 0 {
        digits = stem.len() - stem.trim_end_matches('#').len();
    }
    let (head, num) = stem.split_at(stem.len() - digits);
    let version = head.strip_suffix(['v', 'V']).is_some_and(|b| b.is_empty() || b.ends_with(['_', '-', '.', ' ']));
    if digits == 0 || digits > 9 || version { (stem, "") } else { (head, num) }
}

/// Whether `p` is one frame of a numbered sequence (not a still on its own).
pub fn is_frame(p: &Path) -> bool {
    is_image(p) && p.file_stem().is_some_and(|s| !split(&s.to_string_lossy()).1.is_empty())
}

/// Whether `p` is a frame of a sequence named after its folder (`render/0001.png`).
pub fn by_folder(p: &Path) -> bool {
    is_image(p) && p.file_stem().is_some_and(|s| {
        let s = s.to_string_lossy();
        let (head, num) = split(&s);
        !num.is_empty() && head.trim_end_matches(['_', '-', '.', ' ']).is_empty()
    })
}

/// `paths` with one frame for each sequence among them: the first.
pub fn distinct(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen = std::collections::HashSet::new();
    paths.into_iter().filter(|p| group_key(p).is_none_or(|k| seen.insert(k))).collect()
}

/// What tells the frames of one sequence apart from other files: folder, name, extension.
pub fn group_key(p: &Path) -> Option<String> {
    let stem = p.file_stem()?.to_string_lossy().into_owned();
    let (head, num) = split(&stem);
    if num.is_empty() || !is_image(p) {
        return None;
    }
    let ext = p.extension()?.to_string_lossy().to_lowercase();
    Some(format!("{}|{}|{}", p.parent().unwrap_or(Path::new("")).display(), head.to_lowercase(), ext))
}

/// The frames of the sequence `path` is part of, in order (`path` alone for a still).
pub fn frames(path: &Path) -> Vec<PathBuf> {
    let Some(key) = group_key(path) else { return vec![path.to_path_buf()] };
    let dir = path.parent().unwrap_or(Path::new("."));
    let mut out: Vec<(u64, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| group_key(p).as_deref() == Some(key.as_str()))
        .filter_map(|p| {
            let stem = p.file_stem()?.to_string_lossy().into_owned();
            Some((split(&stem).1.parse().ok()?, p))
        })
        .collect();
    out.sort();
    out.dedup_by_key(|(n, _)| *n);
    if out.is_empty() {
        return vec![path.to_path_buf()];
    }
    out.into_iter().map(|(_, p)| p).collect()
}

/// The name of what `path` shows, without its frame number: "walk_v2" for `walk_v2_0001.png`,
/// the folder's name for `render/0001.png`. For any other file, its stem.
pub fn stem(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_string_lossy().into_owned();
    if !is_image(path) {
        return Some(stem);
    }
    let (head, num) = split(&stem);
    if num.is_empty() {
        return Some(stem);
    }
    let head = head.trim_end_matches(['_', '-', '.', ' ']);
    if head.is_empty() { path.parent()?.file_name().map(|n| n.to_string_lossy().into_owned()) } else { Some(head.to_owned()) }
}

/// The name shown for `path`: "walk_####.png" for a frame of a sequence.
pub fn display_name(path: &Path) -> String {
    let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
    let Some(stem) = path.file_stem().map(|s| s.to_string_lossy().into_owned()) else { return name };
    let (head, num) = split(&stem);
    if num.is_empty() || !is_image(path) {
        return name;
    }
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let pattern = format!("{head}{}{ext}", "#".repeat(num.len()));
    match path.parent().and_then(|p| p.file_name()).filter(|_| head.is_empty()) {
        Some(dir) => format!("{}/{pattern}", dir.to_string_lossy()),
        None => pattern,
    }
}

fn error(msg: impl AsRef<str>) -> windows::core::Error {
    windows::core::Error::new(windows::Win32::Foundation::E_FAIL, msg.as_ref())
}

/// An 8-bit RGB picture.
pub struct Rgb {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

/// Reads a still as 8-bit RGB; transparent parts over black.
pub fn decode(path: &Path) -> Result<Rgb, String> {
    let exr = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("exr"));
    if exr { decode_exr(path) } else { decode_wic(path) }
}

fn decode_wic(path: &Path) -> Result<Rgb, String> {
    use windows::Win32::Foundation::GENERIC_READ;
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    let msg = |e: windows::core::Error| format!("{}: {}", path.display(), e.message());
    unsafe {
        let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).map_err(msg)?;
        let name = windows::core::HSTRING::from(path.as_os_str());
        let decoder = factory.CreateDecoderFromFilename(&name, None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).map_err(msg)?;
        let frame = decoder.GetFrame(0).map_err(msg)?;
        let conv = factory.CreateFormatConverter().map_err(msg)?;
        conv.Initialize(&frame, &GUID_WICPixelFormat32bppRGBA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).map_err(msg)?;
        let (mut w, mut h) = (0u32, 0u32);
        conv.GetSize(&mut w, &mut h).map_err(msg)?;
        let (w, h) = (w as usize, h as usize);
        if w == 0 || h == 0 {
            return Err(format!("{}: empty picture", path.display()));
        }
        let mut rgba = vec![0u8; w * h * 4];
        conv.CopyPixels(std::ptr::null(), (w * 4) as u32, &mut rgba).map_err(msg)?;
        let mut data = Vec::with_capacity(w * h * 3);
        for px in rgba.chunks_exact(4) {
            let a = px[3] as u32;
            for c in &px[..3] {
                data.push(((*c as u32 * a + 127) / 255) as u8);
            }
        }
        Ok(Rgb { width: w, height: h, data })
    }
}

/// Linear light to an sRGB byte.
fn srgb_exact(v: f32) -> u8 {
    let v = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
    let s = if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0 + 0.5) as u8
}

const LUT_STEPS: usize = 1 << 14;

/// Linear light to an sRGB byte, through a table: a 1080p frame has six million samples.
fn srgb(v: f32) -> u8 {
    static LUT: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    let lut = LUT.get_or_init(|| (0..=LUT_STEPS).map(|i| srgb_exact(i as f32 / LUT_STEPS as f32)).collect());
    let v = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
    lut[(v * LUT_STEPS as f32 + 0.5) as usize]
}

/// The channels to show, by name: plain R, G, B; the combined pass of a multilayer file
/// ("ViewLayer.Combined.R"); else the first channels ending in .R, .G, .B; Y when grey.
fn pick_channels(names: &[String]) -> Option<[usize; 3]> {
    let find = |c: &str| -> Option<usize> {
        let suffix = format!(".{c}");
        names
            .iter()
            .position(|n| n == c)
            .or_else(|| names.iter().position(|n| n.ends_with(&suffix) && n.to_lowercase().contains("combined")))
            .or_else(|| names.iter().position(|n| n.ends_with(&suffix)))
    };
    match (find("R"), find("G"), find("B")) {
        (Some(r), Some(g), Some(b)) => Some([r, g, b]),
        _ => find("Y").map(|y| [y, y, y]),
    }
}

fn decode_exr(path: &Path) -> Result<Rgb, String> {
    decode_exr_fast(path).or_else(|_| decode_exr_all(path))
}

/// Reads only the three channels shown (a render can have dozens of passes).
fn decode_exr_fast(path: &Path) -> Result<Rgb, String> {
    use exr::prelude::*;
    let msg = |e: exr::error::Error| format!("{}: {e}", path.display());
    let meta = exr::meta::MetaData::read_from_file(path, false).map_err(msg)?;
    for header in &meta.headers {
        let names: Vec<String> = header.channels.list.iter().map(|c| c.name.to_string()).collect();
        let Some([r, g, b]) = pick_channels(&names) else { continue };
        let (w, h) = (header.layer_size.0, header.layer_size.1);
        let layer_name = header.own_attributes.layer_name.clone();
        let same_layer = move |l: &Option<Text>| *l == layer_name;
        let put = move |data: &mut Vec<u8>, pos: Vec2<usize>, c: [f32; 3]| {
            let i = (pos.y() * w + pos.x()) * 3;
            if i + 3 <= data.len() {
                data[i] = srgb(c[0]);
                data[i + 1] = srgb(c[1]);
                data[i + 2] = srgb(c[2]);
            }
        };
        let new = |size: Vec2<usize>| vec![0u8; size.width() * size.height() * 3];
        let image = if r == g {
            read()
                .no_deep_data()
                .largest_resolution_level()
                .specific_channels()
                .required(names[r].as_str())
                .collect_pixels(move |size, _| new(size), move |d: &mut Vec<u8>, pos, (y,): (f32,)| put(d, pos, [y, y, y]))
                .all_layers()
                .all_attributes()
                .from_file(path)
                .map_err(msg)?
                .layer_data
                .into_iter()
                .find(|l| same_layer(&l.attributes.layer_name))
                .map(|l| l.channel_data.pixels)
        } else {
            read()
                .no_deep_data()
                .largest_resolution_level()
                .specific_channels()
                .required(names[r].as_str())
                .required(names[g].as_str())
                .required(names[b].as_str())
                .collect_pixels(move |size, _| new(size), move |d: &mut Vec<u8>, pos, (r, g, b): (f32, f32, f32)| put(d, pos, [r, g, b]))
                .all_layers()
                .all_attributes()
                .from_file(path)
                .map_err(msg)?
                .layer_data
                .into_iter()
                .find(|l| same_layer(&l.attributes.layer_name))
                .map(|l| l.channel_data.pixels)
        };
        if let Some(data) = image.filter(|d| d.len() == w * h * 3) {
            return Ok(Rgb { width: w, height: h, data });
        }
    }
    Err(format!("{}: no RGB or Y channels", path.display()))
}

/// Reads every channel: slower, for files the fast way cannot read.
fn decode_exr_all(path: &Path) -> Result<Rgb, String> {
    use exr::prelude::*;
    let msg = |e: exr::error::Error| format!("{}: {e}", path.display());
    let image = read().no_deep_data().largest_resolution_level().all_channels().all_layers().all_attributes().from_file(path).map_err(msg)?;
    for layer in &image.layer_data {
        let list = &layer.channel_data.list;
        let names: Vec<String> = list.iter().map(|c| c.name.to_string()).collect();
        let Some(rgb) = pick_channels(&names) else { continue };
        let (w, h) = (layer.size.0, layer.size.1);
        let planes: Vec<Vec<f32>> = rgb.iter().map(|&i| list[i].sample_data.values_as_f32().collect()).collect();
        if planes.iter().any(|p| p.len() < w * h) {
            continue;
        }
        let mut data = Vec::with_capacity(w * h * 3);
        for i in 0..w * h {
            for p in &planes {
                data.push(srgb(p[i]));
            }
        }
        return Ok(Rgb { width: w, height: h, data });
    }
    Err(format!("{}: no RGB or Y channels", path.display()))
}

/// Nearest-pixel scaling, for a frame that is not the size of the first one.
fn fit(rgb: Rgb, w: usize, h: usize) -> Rgb {
    if rgb.width == w && rgb.height == h {
        return rgb;
    }
    let mut data = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        let sy = (y * rgb.height / h).min(rgb.height - 1);
        for x in 0..w {
            let sx = (x * rgb.width / w).min(rgb.width - 1);
            let i = (sy * rgb.width + sx) * 3;
            data.extend_from_slice(&rgb.data[i..i + 3]);
        }
    }
    Rgb { width: w, height: h, data }
}

/// Decodes the frame at `index` the size of the first.
fn picture(frames: &[PathBuf], index: usize, size: (usize, usize), pool: &Arc<BufferPool>) -> Result<Picture, String> {
    let path = frames.get(index).ok_or("no such frame")?;
    let rgb = fit(decode(path)?, size.0, size.1);
    Ok(Picture::from_rgb(rgb.width, rgb.height, &rgb.data, pool))
}

#[derive(Default)]
struct AheadState {
    /// Frames handed to the workers, not done yet.
    queued: HashSet<usize>,
    done: HashMap<usize, Result<Picture, String>>,
    /// Frames still worth decoding: [lo, hi). A seek leaves the rest behind.
    lo: usize,
    hi: usize,
}

/// Worker threads that decode the frames after the one asked for, while it is shown.
struct Ahead {
    jobs: Sender<usize>,
    state: Arc<(Mutex<AheadState>, Condvar)>,
    depth: usize,
}

impl Ahead {
    fn start(frames: Arc<Vec<PathBuf>>, size: (usize, usize), pool: Arc<BufferPool>) -> Self {
        let threads = std::thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(2, 6);
        let (jobs, rx) = channel::<usize>();
        let rx = Arc::new(Mutex::new(rx));
        let state: Arc<(Mutex<AheadState>, Condvar)> = Arc::default();
        for k in 0..threads {
            let (rx, state, frames, pool) = (rx.clone(), state.clone(), frames.clone(), pool.clone());
            let _ = std::thread::Builder::new().name(format!("frames-{k}")).spawn(move || {
                // WIC is COM.
                let com = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) }.is_ok();
                loop {
                    let Ok(i) = rx.lock().unwrap_or_else(|e| e.into_inner()).recv() else { break };
                    let wanted = {
                        let st = state.0.lock().unwrap_or_else(|e| e.into_inner());
                        i >= st.lo && i < st.hi
                    };
                    let result = wanted.then(|| picture(&frames, i, size, &pool));
                    let mut st = state.0.lock().unwrap_or_else(|e| e.into_inner());
                    st.queued.remove(&i);
                    if let Some(r) = result.filter(|_| i >= st.lo && i < st.hi) {
                        st.done.insert(i, r);
                    }
                    drop(st);
                    state.1.notify_all();
                }
                if com {
                    unsafe { windows::Win32::System::Com::CoUninitialize() };
                }
            });
        }
        Self { jobs, state, depth: threads + 1 }
    }

    /// The picture of frame `i`, decoded already or by now; queues the frames after it.
    /// None: not queued, to decode here.
    fn take(&self, i: usize, count: usize) -> Option<Result<Picture, String>> {
        let (lock, cond) = &*self.state;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        st.lo = i;
        st.hi = i + self.depth * 2 + 1;
        let (lo, hi) = (st.lo, st.hi);
        st.done.retain(|k, _| *k >= lo && *k < hi);
        for j in i + 1..(i + 1 + self.depth).min(count) {
            if !st.queued.contains(&j) && !st.done.contains_key(&j) && self.jobs.send(j).is_ok() {
                st.queued.insert(j);
            }
        }
        loop {
            if let Some(r) = st.done.remove(&i) {
                return Some(r);
            }
            if !st.queued.contains(&i) {
                return None;
            }
            st = cond.wait(st).unwrap_or_else(|e| e.into_inner());
        }
    }
}

/// The frames of a sequence as a source of pictures (see `decoder::Source`).
pub(crate) struct Images {
    frames: Arc<Vec<PathBuf>>,
    fps: f64,
    size: (usize, usize),
    next: usize,
    ahead: OnceLock<Ahead>,
}

impl Images {
    pub(crate) fn open(path: &Path) -> windows::core::Result<(Self, VideoInfo)> {
        if !path.exists() {
            return Err(windows::core::Error::from(windows::core::HRESULT::from_win32(2)));
        }
        let frames = frames(path);
        let first = decode(&frames[0]).map_err(error)?;
        let fps = fps();
        let ext = path.extension().map(|e| e.to_string_lossy().to_uppercase()).unwrap_or_default();
        let ext = if ext == "JPEG" { "JPG".to_owned() } else { ext };
        let info = VideoInfo {
            width: first.width,
            height: first.height,
            aspect: first.width as f32 / first.height.max(1) as f32,
            duration: frames.len() as f64 / fps,
            fps,
            codec: if frames.len() > 1 { format!("{ext} ×{}", frames.len()) } else { ext },
            first_pts: 0.0,
            has_audio: false,
        };
        Ok((Self { frames: Arc::new(frames), fps, size: (first.width, first.height), next: 0, ahead: OnceLock::new() }, info))
    }

    pub(crate) fn fps(&self) -> f64 {
        self.fps
    }

    pub(crate) fn seek(&mut self, t: f64) {
        self.next = ((t.max(0.0) * self.fps + 1e-6).floor() as usize).min(self.frames.len());
    }

    pub(crate) fn read(&mut self) -> Read {
        if self.next >= self.frames.len() {
            return Read::End;
        }
        let i = self.next;
        self.next += 1;
        Read::Frame(Sample::image(i as f64 / self.fps, 1.0 / self.fps, i))
    }

    pub(crate) fn convert(&self, index: usize, pool: &Arc<BufferPool>) -> windows::core::Result<Picture> {
        // A still or the first picture (a preview) needs no workers.
        let ahead = (self.frames.len() > 1 && index > 0 || self.ahead.get().is_some())
            .then(|| self.ahead.get_or_init(|| Ahead::start(self.frames.clone(), self.size, pool.clone())));
        match ahead.and_then(|a| a.take(index, self.frames.len())) {
            Some(r) => r.map_err(error),
            None => picture(&self.frames, index, self.size, pool).map_err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(split("walk_0012"), ("walk_", "0012"));
        assert_eq!(split("walk_v2"), ("walk_v2", ""));
        assert_eq!(split("walk_v2_0003"), ("walk_v2_", "0003"));
        assert_eq!(split("0042"), ("", "0042"));
        assert_eq!(split("render.0001"), ("render.", "0001"));
        assert_eq!(stem(Path::new("a/walk_v2_0001.png")).as_deref(), Some("walk_v2"));
        assert_eq!(stem(Path::new("shots/render/0001.exr")).as_deref(), Some("render"));
        assert_eq!(stem(Path::new("a/walk_v2.png")).as_deref(), Some("walk_v2"));
        assert_eq!(stem(Path::new("a/walk_0001.mp4")).as_deref(), Some("walk_0001"));
        assert_eq!(display_name(Path::new("a/walk_0001.png")), "walk_####.png");
        assert_eq!(display_name(Path::new("a/render/0001.png")), "render/####.png");
        assert_eq!(display_name(Path::new("a/still.jpg")), "still.jpg");
        assert!(is_frame(Path::new("x_001.png")) && !is_frame(Path::new("x_v1.png")) && !is_frame(Path::new("x_001.mp4")));
        assert_eq!(stem(Path::new("walk_v2_####.png")).as_deref(), Some("walk_v2"));
        assert_eq!(stem(Path::new("render/####.png")).as_deref(), Some("render"));
        assert!(by_folder(Path::new("render/0001.png")) && !by_folder(Path::new("walk_0001.png")));
        let d = distinct(vec!["a_01.png".into(), "a_02.png".into(), "b.mp4".into(), "c_01.png".into()]);
        assert_eq!(d, vec![PathBuf::from("a_01.png"), "b.mp4".into(), "c_01.png".into()]);
    }

    /// Blender's multilayer EXR: one part, channels "ViewLayer.<pass>.<channel>".
    #[test]
    fn multilayer_exr() {
        use exr::prelude::*;
        let (w, h) = (4usize, 2usize);
        let plane = |v: f32| FlatSamples::F32(vec![v; w * h]);
        let channels = vec![
            AnyChannel::new("ViewLayer.Depth.Z", plane(5.0)),
            AnyChannel::new("ViewLayer.Combined.R", plane(1.0)),
            AnyChannel::new("ViewLayer.Combined.G", plane(0.214)),
            AnyChannel::new("ViewLayer.Combined.B", plane(0.0)),
            AnyChannel::new("ViewLayer.Combined.A", plane(1.0)),
            AnyChannel::new("ViewLayer.Normal.R", plane(0.0)),
        ];
        let layer = Layer::new((w, h), LayerAttributes::default(), Encoding::FAST_LOSSLESS, AnyChannels::sort(SmallVec::from_vec(channels)));
        let dir = std::env::temp_dir().join(format!("duo-seq-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("shot_0001.exr");
        Image::from_layer(layer).write().to_file(&path).unwrap();
        let rgb = decode(&path).unwrap();
        assert_eq!((rgb.width, rgb.height), (w, h));
        assert_eq!(rgb.data[0], 255);
        assert!((127..=128).contains(&rgb.data[1]), "{}", rgb.data[1]);
        assert_eq!(rgb.data[2], 0);
        assert_eq!(decode_exr_all(&path).unwrap().data, rgb.data);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Decoding time of 1080p frames: cargo test --release sequence::tests::speed -- --ignored --nocapture
    #[test]
    #[ignore]
    fn speed() {
        use exr::prelude::*;
        let (w, h) = (1920usize, 1080usize);
        let plane = |k: f32| FlatSamples::F16((0..w * h).map(|i| f16::from_f32(((i % w) as f32 / w as f32) * k)).collect());
        let mut channels = Vec::new();
        for pass in ["Combined", "Normal", "Vector", "Denoising"] {
            for c in ["R", "G", "B", "A"] {
                channels.push(AnyChannel::new(format!("ViewLayer.{pass}.{c}").as_str(), plane(1.0)));
            }
        }
        let layer = Layer::new((w, h), LayerAttributes::default(), Encoding::SMALL_LOSSLESS, AnyChannels::sort(SmallVec::from_vec(channels)));
        let dir = std::env::temp_dir().join(format!("duo-seq-speed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exr_path = dir.join("big_0001.exr");
        Image::from_layer(layer).write().to_file(&exr_path).unwrap();
        let rgb: Vec<u8> = (0..w * h * 3).map(|i| ((i / 3) % w * 255 / w) as u8 ^ ((i / 3 / w) as u8)).collect();
        let png_path = dir.join("big_0001.png");
        let f = std::fs::File::create(&png_path).unwrap();
        let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w as u32, h as u32);
        enc.set_color(png::ColorType::Rgb);
        enc.write_header().unwrap().write_image_data(&rgb).unwrap();
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let pool = Arc::new(BufferPool::default());
        for path in [&png_path, &exr_path] {
            let t = std::time::Instant::now();
            for _ in 0..5 {
                let r = decode(path).unwrap();
                let _ = Picture::from_rgb(r.width, r.height, &r.data, &pool);
            }
            println!("{}: {:.1} ms a frame ({} KB)", path.display(), t.elapsed().as_secs_f64() * 200.0, std::fs::metadata(path).unwrap().len() / 1024);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// RGB → full-range 4:4:4 → RGB on screen (CPU path) keeps the colours.
    #[test]
    fn picture_round_trip() {
        let pool = Arc::new(BufferPool::default());
        let colors = [[120u8, 40, 40], [0, 0, 0], [255, 255, 255], [10, 200, 90], [250, 120, 40]];
        let rgb: Vec<u8> = colors.iter().flatten().copied().collect();
        let pic = Picture::from_rgb(colors.len(), 1, &rgb, &pool);
        let img = crate::render::to_color_image(&pic);
        for (c, px) in colors.iter().zip(img.pixels()) {
            for (a, b) in c.iter().zip([px.r(), px.g(), px.b()]) {
                assert!(a.abs_diff(b) <= 1, "{c:?} became {px:?}");
            }
        }
    }

    #[test]
    fn srgb_table() {
        for i in 0..=1000 {
            let v = i as f32 / 1000.0;
            assert!(srgb(v).abs_diff(srgb_exact(v)) <= 1, "{v}");
        }
    }

    #[test]
    fn srgb_curve() {
        assert_eq!(srgb(0.0), 0);
        assert_eq!(srgb(1.0), 255);
        assert!((127..=128).contains(&srgb(0.214)));
        assert_eq!(srgb(f32::NAN), 0);
    }
}
