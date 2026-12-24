//! Exports the composition (side by side or overlay, with trim, speed and overlay layers) to
//! an H.264 MP4 through the Media Foundation sink writer.
//!
//! Frames are composed on the CPU: every output frame takes, for each video, the frame the
//! player would show at that moment, scales it into its place (bilinear, supersampled when
//! shrinking), blends B over A in overlay mode, draws the layers, and converts to NV12.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;

use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::core::HSTRING;

use crate::decoder::{BufferPool, ColorSpace, Matrix, MediaSource, Picture, Read, Sample, Source, VideoInfo};
use crate::layers::{Layer, Mark, Tool};
use crate::project::ViewMode;

const EPS: f64 = 1e-4;
const HNS: f64 = 10_000_000.0;
/// Largest frame the H.264 encoders take.
const MAX_W: usize = 4096;
const MAX_H: usize = 2304;

/// One video of the composition, as the player has it.
#[derive(Clone)]
pub struct Input {
    pub source: MediaSource,
    pub info: VideoInfo,
    pub start: f64,
    pub end: f64,
    pub speed: f64,
    pub layers: Vec<Layer>,
    /// The comparison beat by beat, when the video follows it.
    pub follow: Option<Follow>,
}

/// A video of an export following the comparison beat by beat (see `crate::compare`).
#[derive(Clone)]
pub struct Follow {
    pub cut: Arc<crate::compare::Cut>,
    pub slot: usize,
    /// For each piece, what is drawn over the video: while it plays, and while it waits.
    pub marks: Vec<[Vec<Mark>; 2]>,
}

impl Input {
    fn length(&self) -> f64 {
        match &self.follow {
            Some(f) => f.cut.total(),
            None => ((self.end - self.start) / self.speed).max(0.0),
        }
    }

    /// Same as the player: past its end a video holds its last frame.
    fn media_time(&self, t: f64) -> f64 {
        if let Some(f) = &self.follow {
            return f.cut.media(f.slot, t.clamp(0.0, f.cut.total())).0;
        }
        let t = t.clamp(0.0, self.length());
        (self.start + t * self.speed).min(self.end - 0.0005).max(self.start)
    }

    fn display_size(&self) -> (f32, f32) {
        (self.info.height as f32 * self.info.aspect, self.info.height as f32)
    }
}

#[derive(Clone)]
pub struct Settings {
    pub mode: ViewMode,
    pub opacity: f32,
    /// How the overlay combines the videos; the wipe line (0..1); the difference's gain.
    pub blend: crate::project::Blend,
    pub wipe: f32,
    pub gain: f32,
    /// Output height; None: the videos' own.
    pub height: Option<usize>,
    /// Frame rate as a fraction.
    pub fps: (u32, u32),
    pub layers: bool,
    pub path: PathBuf,
}

/// Where each video goes in the output frame.
pub struct Plan {
    pub width: usize,
    pub height: usize,
    /// (x, y, w, h) per slot, in output pixels.
    pub rects: [Option<[f32; 4]>; 2],
    pub frames: u64,
}

fn even(v: f32) -> usize {
    ((v / 2.0).round() as usize * 2).max(2)
}

pub fn plan(inputs: &[Option<Input>; 2], s: &Settings) -> Option<Plan> {
    let present: Vec<usize> = (0..2).filter(|&i| inputs[i].is_some()).collect();
    let first = *present.first()?;
    let size = |i: usize| inputs[i].as_ref().unwrap().display_size();
    let side_by_side = s.mode == ViewMode::SideBySide && present.len() == 2;
    // Natural size, then scaled to the chosen height and the encoder's limits.
    let (nat_h, aspect) = if side_by_side {
        let h = size(0).1.max(size(1).1);
        (h, (size(0).0 / size(0).1 + size(1).0 / size(1).1))
    } else {
        (size(first).1, size(first).0 / size(first).1)
    };
    let mut h = s.height.map_or(nat_h, |h| h as f32);
    h = h.min(MAX_H as f32).min(MAX_W as f32 / aspect);
    let height = even(h);
    let h = height as f32;
    let mut rects = [None, None];
    let width;
    if side_by_side {
        let w0 = even(h * size(0).0 / size(0).1);
        let w1 = even(h * size(1).0 / size(1).1);
        width = w0 + w1;
        rects[0] = Some([0.0, 0.0, w0 as f32, h]);
        rects[1] = Some([w0 as f32, 0.0, w1 as f32, h]);
    } else {
        width = even(h * aspect);
        for &i in &present {
            // Fit inside the frame, centred (the first video fills it).
            let a = size(i).0 / size(i).1;
            let (fw, fh) = if width as f32 / h > a { (h * a, h) } else { (width as f32, width as f32 / a) };
            rects[i] = Some([(width as f32 - fw) / 2.0, (h - fh) / 2.0, fw, fh]);
        }
    }
    let total = present.iter().map(|&i| inputs[i].as_ref().unwrap().length()).fold(0.0, f64::max);
    let frames = ((total * s.fps.0 as f64 / s.fps.1 as f64) - 1e-6).ceil().max(1.0) as u64;
    Some(Plan { width, height, rects, frames })
}

#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub cancel: AtomicBool,
}

#[derive(Debug)]
pub enum ExportError {
    Cancelled,
    Failed(String),
}

impl From<windows::core::Error> for ExportError {
    fn from(e: windows::core::Error) -> Self {
        let msg = e.message();
        ExportError::Failed(format!("{} (0x{:08X})", msg.trim(), e.code().0 as u32))
    }
}

pub struct ExportJob {
    pub progress: Arc<Progress>,
    pub path: PathBuf,
    handle: Option<JoinHandle<Result<(), ExportError>>>,
}

impl ExportJob {
    pub fn start(inputs: [Option<Input>; 2], settings: Settings) -> Self {
        let progress = Arc::new(Progress::default());
        let p = progress.clone();
        let path = settings.path.clone();
        let handle = std::thread::Builder::new()
            .name("export".into())
            .spawn(move || {
                let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
                let mf = unsafe { MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) }.is_ok();
                let r = run(&inputs, &settings, &p);
                if r.is_err() {
                    let _ = std::fs::remove_file(&settings.path);
                }
                unsafe {
                    if mf {
                        let _ = MFShutdown();
                    }
                    if com {
                        CoUninitialize();
                    }
                }
                r
            })
            .ok();
        Self { progress, path, handle }
    }

    pub fn poll(&mut self) -> Option<Result<(), ExportError>> {
        if self.handle.as_ref().is_some_and(|h| !h.is_finished()) {
            return None;
        }
        Some(match self.handle.take()?.join() {
            Ok(r) => r,
            Err(_) => Err(ExportError::Failed("internal error".into())),
        })
    }
}

/// Sequential reader of one video for monotonically increasing times.
struct Track {
    src: Source,
    input: Input,
    pool: Arc<BufferPool>,
    /// The frame for the current time, and its picture once converted.
    cur: Option<Sample>,
    picture: Option<Picture>,
    next: Option<Sample>,
    eof: bool,
}

impl Track {
    fn open(input: &Input) -> Result<Self, ExportError> {
        let (mut src, _) = unsafe { Source::open(&input.source)? };
        src.seek(input.media_time(0.0))?;
        Ok(Self { src, input: input.clone(), pool: Arc::default(), cur: None, picture: None, next: None, eof: false })
    }

    /// Moves to the frame shown at media time `m`.
    fn advance(&mut self, m: f64) -> Result<(), ExportError> {
        let fd = self.input.info.frame_dur();
        // Back, or far ahead (the comparison cuts and repeats): seek there.
        if self.cur.as_ref().is_some_and(|c| m < c.pts - EPS || m > c.pts + 2.0) {
            self.src.seek(m)?;
            (self.cur, self.next, self.picture, self.eof) = (None, None, None, false);
        }
        loop {
            if self.next.is_none() && !self.eof {
                match self.src.read(fd)? {
                    Read::Frame(s) => self.next = Some(s),
                    Read::Again => continue,
                    Read::End => self.eof = true,
                }
            }
            match &self.next {
                Some(n) if n.pts <= m + EPS || self.cur.is_none() => {
                    self.cur = self.next.take();
                    self.picture = None;
                }
                _ => break,
            }
        }
        Ok(())
    }

    fn picture(&mut self) -> Result<Option<&Picture>, ExportError> {
        if self.picture.is_none() {
            if let Some(s) = &self.cur {
                self.picture = Some(self.src.convert(s, &self.pool)?);
            }
        }
        Ok(self.picture.as_ref())
    }
}

fn run(inputs: &[Option<Input>; 2], s: &Settings, progress: &Progress) -> Result<(), ExportError> {
    let plan = plan(inputs, s).ok_or_else(|| ExportError::Failed("nothing to export".into()))?;
    progress.total.store(plan.frames, Ordering::Relaxed);
    let mut tracks: [Option<Track>; 2] = [None, None];
    for i in 0..2 {
        if let Some(input) = &inputs[i] {
            tracks[i] = Some(Track::open(input)?);
        }
    }
    let mut enc = Encoder::create(&s.path, plan.width, plan.height, s.fps)?;
    let (w, h) = (plan.width, plan.height);
    let mut canvas = vec![0u8; w * h * 4];
    // B on its own, for the wipe and the difference.
    let mut second = Vec::new();
    let mut nv12 = vec![0u8; w * h * 3 / 2];
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 16);
    let overlay = s.mode == ViewMode::Overlay;
    let mut text = crate::text_render::TextRenderer::new();

    for k in 0..plan.frames {
        if progress.cancel.load(Ordering::Relaxed) {
            return Err(ExportError::Cancelled);
        }
        let t = k as f64 * s.fps.1 as f64 / s.fps.0 as f64;
        canvas.fill(0);
        use crate::project::Blend;
        let both = tracks.iter().all(Option::is_some);
        let apart = overlay && both && s.blend != Blend::Opacity;
        for (i, alpha) in [(0, 1.0f32), (1, if overlay && tracks[0].is_some() && !apart { s.opacity } else { 1.0 })] {
            let (Some(track), Some(rect)) = (tracks[i].as_mut(), plan.rects[i]) else { continue };
            let m = track.input.media_time(t);
            track.advance(m)?;
            if let Some(pic) = track.picture()? {
                if i == 1 && apart {
                    second.resize(w * h * 4, 0);
                    second.fill(0);
                    blit(pic, &mut second, w, h, rect, 1.0, threads);
                } else {
                    blit(pic, &mut canvas, w, h, rect, alpha, threads);
                }
            }
        }
        if apart && second.len() == canvas.len() {
            match s.blend {
                Blend::Wipe => {
                    let u = union(plan.rects[0], plan.rects[1]);
                    let split = ((u[0] + u[2] * s.wipe.clamp(0.0, 1.0)).round().max(0.0) as usize).min(w);
                    for (dst, src) in canvas.chunks_exact_mut(w * 4).zip(second.chunks_exact(w * 4)) {
                        dst[split * 4..].copy_from_slice(&src[split * 4..]);
                    }
                }
                Blend::Difference => {
                    let gain = s.gain.max(0.0);
                    for (d, b) in canvas.iter_mut().zip(&second) {
                        *d = ((*d as f32 - *b as f32).abs() * gain).min(255.0) as u8;
                    }
                    for px in canvas.chunks_exact_mut(4) {
                        px[3] = 255;
                    }
                }
                Blend::Opacity => {}
            }
        }
        if s.layers {
            for i in 0..2 {
                let (Some(track), Some(rect)) = (tracks[i].as_ref(), plan.rects[i]) else { continue };
                let Some(cur) = &track.cur else { continue };
                let frame = track.input.info.frame_index(cur.pts);
                // Each layer's lines, then its text on top, as on screen.
                for layer in track.input.layers.iter().filter(|l| l.shown_at(frame)) {
                    let marks: Vec<&Mark> = layer.marks.iter().filter(|m| m.tool != Tool::Text).collect();
                    crate::layers::rasterize(&marks, &mut canvas, w, h, rect);
                    for m in layer.marks.iter().filter(|m| m.tool == Tool::Text) {
                        text.draw(m, &mut canvas, w, h, rect);
                    }
                }
            }
        }
        // The comparison: which beat, how fast, who waits; a beat lost or broken outlined.
        for i in 0..2 {
            let (Some(track), Some(rect)) = (tracks[i].as_ref(), plan.rects[i]) else { continue };
            let Some(f) = &track.input.follow else { continue };
            let Some(marks) = f.marks.get(f.cut.at(t)) else { continue };
            let marks = &marks[f.cut.waits(f.slot, t) as usize];
            let lines: Vec<&Mark> = marks.iter().filter(|m| m.tool != Tool::Text).collect();
            crate::layers::rasterize(&lines, &mut canvas, w, h, rect);
            for m in marks.iter().filter(|m| m.tool == Tool::Text) {
                text.draw(m, &mut canvas, w, h, rect);
            }
        }
        to_nv12(&canvas, &mut nv12, w, h, threads);
        enc.write(&nv12, k)?;
        progress.done.store(k + 1, Ordering::Relaxed);
    }
    enc.finish()?;
    Ok(())
}

/// Which layers a still shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Overlay {
    All,
    None,
    Only(u64),
}

/// Frame `frame` of a video as an RGB image, `height` pixels high (None: its own size), with
/// its layers drawn as in an export. Runs on the calling thread, which must have COM and
/// Media Foundation started.
pub fn still(input: &Input, frame: i64, height: Option<usize>, overlay: Overlay) -> Result<(usize, usize, Vec<u8>), ExportError> {
    let info = &input.info;
    let frame = frame.clamp(0, info.last_frame());
    let (dw, dh) = input.display_size();
    let h = height.map_or(dh, |h| h.clamp(16, MAX_H) as f32);
    let (w, h) = (even(dw * h / dh), even(h));
    let mut track = Track::open(input)?;
    let t = info.frame_time(frame);
    track.src.seek(t)?;
    track.advance(t)?;
    let mut canvas = vec![0u8; w * h * 4];
    let rect = [0.0, 0.0, w as f32, h as f32];
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 16);
    if let Some(pic) = track.picture()? {
        blit(pic, &mut canvas, w, h, rect, 1.0, threads);
    }
    let shown = track.cur.as_ref().map_or(frame, |c| info.frame_index(c.pts));
    if overlay != Overlay::None {
        let mut text = crate::text_render::TextRenderer::new();
        let pick = |l: &&Layer| match overlay {
            Overlay::Only(id) => l.id == id && shown >= l.from && shown <= l.to,
            _ => l.shown_at(shown),
        };
        for layer in input.layers.iter().filter(pick) {
            let marks: Vec<&Mark> = layer.marks.iter().filter(|m| m.tool != Tool::Text).collect();
            crate::layers::rasterize(&marks, &mut canvas, w, h, rect);
            for m in layer.marks.iter().filter(|m| m.tool == Tool::Text) {
                text.draw(m, &mut canvas, w, h, rect);
            }
        }
    }
    let rgb = canvas.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    Ok((w, h, rgb))
}

/// An RGB image as PNG.
pub fn png(w: usize, h: usize, rgb: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = ::png::Encoder::new(&mut out, w as u32, h as u32);
    enc.set_color(::png::ColorType::Rgb);
    enc.set_depth(::png::BitDepth::Eight);
    enc.set_compression(::png::Compression::Fast);
    if let Ok(mut writer) = enc.write_header() {
        let _ = writer.write_image_data(rgb);
    }
    out
}

// ---------------------------------------------------------------------------
// Pixels
// ---------------------------------------------------------------------------

/// YUV → RGB coefficients: (y scale, y offset, c scale, r_cr, g_cb, g_cr, b_cb).
fn coefficients(c: ColorSpace) -> [f32; 7] {
    let (kr, kb) = match c.matrix {
        Matrix::Bt601 => (0.299, 0.114),
        Matrix::Bt709 => (0.2126, 0.0722),
        Matrix::Bt2020 => (0.2627, 0.0593),
    };
    let kg = 1.0 - kr - kb;
    let (ys, y0, cs) = if c.full_range { (1.0, 0.0, 1.0) } else { (255.0 / 219.0, 16.0, 255.0 / 224.0) };
    [ys, y0, cs, 2.0 * (1.0 - kr), -2.0 * kb * (1.0 - kb) / kg, -2.0 * kr * (1.0 - kr) / kg, 2.0 * (1.0 - kb)]
}

/// Scales `pic` into `rect` of the RGBA canvas, blending with `alpha`.
/// The rect covering both (x, y, w, h).
fn union(a: Option<[f32; 4]>, b: Option<[f32; 4]>) -> [f32; 4] {
    match (a, b) {
        (Some(a), Some(b)) => {
            let (x0, y0) = (a[0].min(b[0]), a[1].min(b[1]));
            let (x1, y1) = ((a[0] + a[2]).max(b[0] + b[2]), (a[1] + a[3]).max(b[1] + b[3]));
            [x0, y0, x1 - x0, y1 - y0]
        }
        (Some(r), None) | (None, Some(r)) => r,
        (None, None) => [0.0; 4],
    }
}

fn blit(pic: &Picture, canvas: &mut [u8], w: usize, h: usize, rect: [f32; 4], alpha: f32, threads: usize) {
    let [rx, ry, rw, rh] = rect;
    let x0 = rx.round().max(0.0) as usize;
    let y0 = ry.round().max(0.0) as usize;
    let x1 = ((rx + rw).round() as usize).min(w);
    let y1 = ((ry + rh).round() as usize).min(h);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let (sw, sh) = (pic.width as f32, pic.height as f32);
    let (scale_x, scale_y) = (sw / rw, sh / rh);
    // Shrinking: average several taps per pixel.
    let taps_x = scale_x.ceil().clamp(1.0, 4.0) as usize;
    let taps_y = scale_y.ceil().clamp(1.0, 4.0) as usize;
    let k = coefficients(pic.color);
    let (cw, ch) = pic.chroma_size();
    let step = pic.chroma_step() as f32;
    let rows_per = (y1 - y0).div_ceil(threads);
    let region = &mut canvas[y0 * w * 4..y1 * w * 4];
    std::thread::scope(|scope| {
        for (chunk_i, chunk) in region.chunks_mut(rows_per * w * 4).enumerate() {
            scope.spawn(move || {
                let rows = chunk.len() / (w * 4);
                for r in 0..rows {
                    let y = y0 + chunk_i * rows_per + r;
                    let row = &mut chunk[r * w * 4..(r + 1) * w * 4];
                    for x in x0..x1 {
                        let (mut yy, mut uu, mut vv) = (0.0f32, 0.0f32, 0.0f32);
                        for ty in 0..taps_y {
                            let fy = ((y as f32 + (ty as f32 + 0.5) / taps_y as f32) - ry) * scale_y - 0.5;
                            for tx in 0..taps_x {
                                let fx = ((x as f32 + (tx as f32 + 0.5) / taps_x as f32) - rx) * scale_x - 0.5;
                                yy += bilinear(&pic.y, pic.width, pic.height, 1, 0, fx, fy);
                                let (cx, cy) = ((fx + 0.5) / step - 0.5, (fy + 0.5) / step - 0.5);
                                uu += bilinear(&pic.uv, cw, ch, 2, 0, cx, cy);
                                vv += bilinear(&pic.uv, cw, ch, 2, 1, cx, cy);
                            }
                        }
                        let n = (taps_x * taps_y) as f32;
                        let yv = (yy / n - k[1]) * k[0];
                        let (u, v) = ((uu / n - 128.0) * k[2], (vv / n - 128.0) * k[2]);
                        let rgb = [yv + k[3] * v, yv + k[4] * u + k[5] * v, yv + k[6] * u];
                        let px = &mut row[x * 4..x * 4 + 4];
                        for c in 0..3 {
                            let src = rgb[c].clamp(0.0, 255.0);
                            px[c] = (px[c] as f32 + (src - px[c] as f32) * alpha).round() as u8;
                        }
                        px[3] = 255;
                    }
                }
            });
        }
    });
}

/// Bilinear sample of channel `ch` of an interleaved plane (`n` channels per sample).
#[inline]
fn bilinear(plane: &[u8], w: usize, h: usize, n: usize, ch: usize, fx: f32, fy: f32) -> f32 {
    let fx = fx.clamp(0.0, (w - 1) as f32);
    let fy = fy.clamp(0.0, (h - 1) as f32);
    let (ix, iy) = (fx as usize, fy as usize);
    let (ax, ay) = (fx - ix as f32, fy - iy as f32);
    let ix1 = (ix + 1).min(w - 1);
    let iy1 = (iy + 1).min(h - 1);
    let at = |x: usize, y: usize| plane[(y * w + x) * n + ch] as f32;
    let top = at(ix, iy) + (at(ix1, iy) - at(ix, iy)) * ax;
    let bottom = at(ix, iy1) + (at(ix1, iy1) - at(ix, iy1)) * ax;
    top + (bottom - top) * ay
}

/// RGBA → NV12, BT.709 limited range.
fn to_nv12(canvas: &[u8], out: &mut [u8], w: usize, h: usize, threads: usize) {
    let (kr, kb) = (0.2126f32, 0.0722f32);
    let kg = 1.0 - kr - kb;
    let (luma, chroma) = out.split_at_mut(w * h);
    let pairs = h / 2;
    let per = pairs.div_ceil(threads);
    std::thread::scope(|scope| {
        for (ci, (ys, uvs)) in luma.chunks_mut(per * 2 * w).zip(chroma.chunks_mut(per * w)).enumerate() {
            scope.spawn(move || {
                let rows = ys.len() / w;
                for r in 0..rows {
                    let y = ci * per * 2 + r;
                    for x in 0..w {
                        let p = &canvas[(y * w + x) * 4..];
                        let l = kr * p[0] as f32 + kg * p[1] as f32 + kb * p[2] as f32;
                        ys[r * w + x] = (16.0 + l * 219.0 / 255.0).round() as u8;
                    }
                }
                for r in 0..rows / 2 {
                    let y = ci * per * 2 + r * 2;
                    for x in (0..w).step_by(2) {
                        let mut sum = [0.0f32; 3];
                        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                            let p = &canvas[((y + dy) * w + x + dx) * 4..];
                            for c in 0..3 {
                                sum[c] += p[c] as f32 / 4.0;
                            }
                        }
                        let l = kr * sum[0] + kg * sum[1] + kb * sum[2];
                        let cb = (sum[2] - l) / (2.0 * (1.0 - kb));
                        let cr = (sum[0] - l) / (2.0 * (1.0 - kr));
                        uvs[r * w + x] = (128.0 + cb * 224.0 / 255.0).round().clamp(0.0, 255.0) as u8;
                        uvs[r * w + x + 1] = (128.0 + cr * 224.0 / 255.0).round().clamp(0.0, 255.0) as u8;
                    }
                }
            });
        }
    });
}

// ---------------------------------------------------------------------------
// Encoder
// ---------------------------------------------------------------------------

struct Encoder {
    writer: IMFSinkWriter,
    stream: u32,
    width: usize,
    height: usize,
    fps: (u32, u32),
}

impl Encoder {
    fn create(path: &std::path::Path, width: usize, height: usize, fps: (u32, u32)) -> Result<Self, ExportError> {
        let _ = std::fs::remove_file(path);
        // Hardware encoders first; the software one if they refuse the format.
        match Self::create_with(path, width, height, fps, true) {
            Ok(e) => Ok(e),
            Err(_) => {
                let _ = std::fs::remove_file(path);
                Self::create_with(path, width, height, fps, false)
            }
        }
    }

    fn create_with(path: &std::path::Path, width: usize, height: usize, fps: (u32, u32), hardware: bool) -> Result<Self, ExportError> {
        unsafe {
            let mut attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attrs, 3)?;
            let attrs = attrs.unwrap();
            attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, u32::from(hardware))?;
            attrs.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
            attrs.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
            let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, &attrs)?;

            let size = ((width as u64) << 32) | height as u64;
            let rate = ((fps.0 as u64) << 32) | fps.1 as u64;
            let fps_f = fps.0 as f64 / fps.1 as f64;
            let bitrate = (width as f64 * height as f64 * fps_f * 0.14).clamp(2e6, 80e6) as u32;

            let out = MFCreateMediaType()?;
            out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, bitrate)?;
            out.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            out.SetUINT64(&MF_MT_FRAME_SIZE, size)?;
            out.SetUINT64(&MF_MT_FRAME_RATE, rate)?;
            out.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1)?;
            out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
            // The colours as converted (see `to_nv12`), in the stream: players otherwise guess
            // BT.601 for small pictures.
            out.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
            out.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
            out.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
            out.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
            let stream = writer.AddStream(&out)?;

            let input = MFCreateMediaType()?;
            input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            input.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
            input.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            input.SetUINT64(&MF_MT_FRAME_SIZE, size)?;
            input.SetUINT64(&MF_MT_FRAME_RATE, rate)?;
            input.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1)?;
            input.SetUINT32(&MF_MT_DEFAULT_STRIDE, width as u32)?;
            input.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
            input.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
            writer.SetInputMediaType(stream, &input, None)?;
            writer.BeginWriting()?;
            Ok(Self { writer, stream, width, height, fps })
        }
    }

    /// Writes output frame `k`.
    fn write(&mut self, nv12: &[u8], k: u64) -> Result<(), ExportError> {
        debug_assert_eq!(nv12.len(), self.width * self.height * 3 / 2);
        unsafe {
            let buffer = MFCreateMemoryBuffer(nv12.len() as u32)?;
            let mut ptr = std::ptr::null_mut();
            buffer.Lock(&mut ptr, None, None)?;
            std::ptr::copy_nonoverlapping(nv12.as_ptr(), ptr, nv12.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(nv12.len() as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            let t = |k: u64| (k as f64 * self.fps.1 as f64 / self.fps.0 as f64 * HNS).round() as i64;
            sample.SetSampleTime(t(k))?;
            sample.SetSampleDuration(t(k + 1) - t(k))?;
            self.writer.WriteSample(self.stream, &sample)?;
        }
        Ok(())
    }

    fn finish(self) -> Result<(), ExportError> {
        unsafe { self.writer.Finalize()? };
        Ok(())
    }
}

/// The frame rate as a fraction: NTSC rates (29.97…) exactly, others to 1/1000.
pub fn fps_fraction(fps: f64) -> (u32, u32) {
    let ntsc = (fps * 1.001).round();
    if (fps - ntsc / 1.001).abs() < 0.005 && (fps - fps.round()).abs() > 0.005 {
        return ((ntsc as u32) * 1000, 1001);
    }
    let n = (fps * 1000.0).round() as u32;
    let g = gcd(n, 1000);
    (n / g, 1000 / g)
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

#[cfg(test)]
mod tests {
    //! DUO_TEST_EXPORT_A=a.mp4 DUO_TEST_EXPORT_B=b.mp4 cargo test --release export -- --nocapture
    use super::*;

    fn input(path: &str) -> Input {
        let (_, info) = unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let _ = MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET);
            Source::open(&MediaSource::File(path.into())).unwrap()
        };
        Input { source: MediaSource::File(path.into()), end: info.duration, info, start: 0.0, speed: 1.0, layers: Vec::new(), follow: None }
    }

    fn frame_index(p: &Picture) -> usize {
        let mut v = 0;
        for b in 0..12 {
            v = (v << 1) | usize::from(p.y[16 * p.width + b * 32 + 16] > 128);
        }
        v
    }

    #[test]
    fn fractions() {
        assert_eq!(fps_fraction(29.97), (30000, 1001));
        assert_eq!(fps_fraction(30.0), (30, 1));
        assert_eq!(fps_fraction(23.976), (24000, 1001));
        assert_eq!(fps_fraction(12.5), (25, 2));
    }

    /// Writes a frame as a 24-bit BMP, to look at.
    fn dump_bmp(img: &eframe::egui::ColorImage, path: &str) {
        let [w, h] = img.resolution();
        let row = (w * 3).div_ceil(4) * 4;
        let mut out = Vec::with_capacity(54 + row * h);
        let le32 = |v: u32| v.to_le_bytes();
        out.extend_from_slice(b"BM");
        out.extend_from_slice(&le32((54 + row * h) as u32));
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&le32(54));
        out.extend_from_slice(&le32(40));
        out.extend_from_slice(&le32(w as u32));
        out.extend_from_slice(&le32(h as u32));
        out.extend_from_slice(&[1, 0, 24, 0]);
        out.extend_from_slice(&[0; 24]);
        for y in (0..h).rev() {
            for x in 0..w {
                let c = img.pixels()[y * w + x];
                out.extend_from_slice(&[c.b(), c.g(), c.r()]);
            }
            out.resize(out.len() + row - w * 3, 0);
        }
        std::fs::write(path, out).unwrap();
    }

    /// The overlay's difference and wipe: A minus itself is black; the wipe runs.
    #[test]
    fn export_blends() {
        let Ok(a) = std::env::var("DUO_TEST_EXPORT_A") else {
            eprintln!("DUO_TEST_EXPORT_A not set, skipping");
            return;
        };
        let mut ia = input(&a);
        ia.start = 0.0;
        ia.end = 1.0;
        let fps = fps_fraction(ia.info.fps);
        let inputs = [Some(ia.clone()), Some(ia.clone())];
        for (blend, name) in [(crate::project::Blend::Difference, "diff"), (crate::project::Blend::Wipe, "wipe")] {
            let out = std::env::temp_dir().join(format!("duo-export-{name}.mp4"));
            let s = Settings { mode: ViewMode::Overlay, opacity: 0.5, blend, wipe: 0.3, gain: 4.0, height: Some(360), fps, layers: false, path: out.clone() };
            run(&inputs, &s, &Progress::default()).unwrap();
            let (mut src, info) = unsafe { Source::open(&MediaSource::File(out.clone())).unwrap() };
            let pool = Arc::new(BufferPool::default());
            let (mut n, mut brightest) = (0, 0u8);
            loop {
                match src.read(info.frame_dur()).unwrap() {
                    Read::Frame(sm) => {
                        let pic = src.convert(&sm, &pool).unwrap();
                        brightest = brightest.max(*pic.y.iter().max().unwrap());
                        n += 1;
                    }
                    Read::Again => {}
                    Read::End => break,
                }
            }
            println!("{name}: {n} frames, brightest luma {brightest}");
            assert!(n >= 25, "{name}: {n} frames");
            match blend {
                crate::project::Blend::Difference => assert!(brightest < 40, "A - A should be black, luma up to {brightest}"),
                _ => assert!(brightest > 100, "the wipe shows the video"),
            }
        }
    }

    /// An image sequence exports like a video: every frame, in order, in colour.
    #[test]
    fn export_sequence() {
        let dir = std::env::temp_dir().join(format!("duo-seq-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (w, h, n) = (384usize, 216usize, 12usize);
        for k in 0..n {
            // Red, brighter frame by frame; frame index in the top-left blocks (see frame_index).
            let mut rgb = vec![0u8; w * h * 3];
            for y in 0..h {
                for x in 0..w {
                    let i = (y * w + x) * 3;
                    rgb[i] = 120 + k as u8 * 10;
                    rgb[i + 1] = 40;
                    rgb[i + 2] = 40;
                }
            }
            for b in 0..12 {
                if (k >> (11 - b)) & 1 == 1 {
                    for y in 8..24 {
                        for x in b * 32 + 8..b * 32 + 24 {
                            rgb[(y * w + x) * 3..(y * w + x) * 3 + 3].copy_from_slice(&[255, 255, 255]);
                        }
                    }
                }
            }
            let f = std::fs::File::create(dir.join(format!("seq_{:04}.png", k + 1))).unwrap();
            let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w as u32, h as u32);
            enc.set_color(png::ColorType::Rgb);
            enc.write_header().unwrap().write_image_data(&rgb).unwrap();
        }
        let first = dir.join("seq_0001.png");
        let ia = input(first.to_str().unwrap());
        assert_eq!((ia.info.width, ia.info.height, ia.info.last_frame()), (w, h, n as i64 - 1));
        let out = dir.join("out.mp4");
        let fps = fps_fraction(ia.info.fps);
        let s = Settings { mode: ViewMode::Single, opacity: 0.5, blend: Default::default(), wipe: 0.5, gain: 1.0, height: None, fps, layers: false, path: out.clone() };
        run(&[Some(ia), None], &s, &Progress::default()).unwrap();
        let (mut src, info) = unsafe { Source::open(&MediaSource::File(out.clone())).unwrap() };
        let pool = Arc::new(BufferPool::default());
        let mut seen = Vec::new();
        loop {
            match src.read(info.frame_dur()).unwrap() {
                Read::Frame(sm) => {
                    let pic = src.convert(&sm, &pool).unwrap();
                    let img = crate::render::to_color_image(&pic);
                    let c = img.pixels()[(h / 2) * pic.width + pic.width / 2];
                    seen.push((frame_index(&pic), c.r()));
                }
                Read::Again => {}
                Read::End => break,
            }
        }
        println!("{seen:?}");
        assert_eq!(seen.iter().map(|s| s.0).collect::<Vec<_>>(), (0..n).collect::<Vec<_>>());
        // The first frame exactly (BT.709 signalled in the stream); the encoder may lag a
        // little behind small changes of a flat colour.
        for (k, (_, r)) in seen.iter().enumerate() {
            assert!(r.abs_diff(120 + k as u8 * 10) <= if k == 0 { 2 } else { 12 }, "frame {k}: red {r}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn export_composition() {
        let (Ok(a), Ok(b)) = (std::env::var("DUO_TEST_EXPORT_A"), std::env::var("DUO_TEST_EXPORT_B")) else {
            eprintln!("DUO_TEST_EXPORT_A / _B not set, skipping");
            return;
        };
        let dir = std::env::temp_dir();

        // A alone, trimmed 2..4 s at 2x, original size: frame k of the output is frame
        // 2 s + k * 2 frames of A (30 fps clip).
        let mut ia = input(&a);
        ia.start = 2.0;
        ia.end = 4.0;
        ia.speed = 2.0;
        ia.layers = vec![Layer {
            id: 1,
            slot: 0,
            name: "L".into(),
            from: 70,
            to: 80,
            visible: true,
            marks: vec![
                Mark { tool: Tool::Rect, points: vec![[0.5, 0.5], [0.9, 0.9]], color: [255, 0, 0, 255], width: 0.02, text: String::new(), basis: None },
                Mark { tool: Tool::Text, points: vec![[0.05, 0.05]], color: [255, 255, 0, 255], width: 0.05, text: "Comment\nline 2".into(), basis: None },
            ],
            author: String::new(),
            state: Default::default(),
            replies: Vec::new(),
            beat: String::new(),
            sent: 0,
        }];
        let fps = fps_fraction(ia.info.fps);
        let out = dir.join("duo-export-a.mp4");
        let s = Settings { mode: ViewMode::Overlay, opacity: 0.5, blend: Default::default(), wipe: 0.5, gain: 1.0, height: None, fps, layers: true, path: out.clone() };
        let inputs = [Some(ia.clone()), None];
        let p = plan(&inputs, &s).unwrap();
        assert_eq!((p.width, p.height, p.frames), (ia.info.width, ia.info.height, 30));
        let t0 = std::time::Instant::now();
        run(&inputs, &s, &Progress::default()).unwrap();
        println!("A alone: {} frames {}x{} in {:?}", p.frames, p.width, p.height, t0.elapsed());

        let (mut src, info) = unsafe { Source::open(&MediaSource::File(out.clone())).unwrap() };
        let pool = Arc::new(BufferPool::default());
        let mut n = 0;
        let mut red_frames = Vec::new();
        loop {
            match src.read(info.frame_dur()).unwrap() {
                Read::Frame(sm) => {
                    let pic = src.convert(&sm, &pool).unwrap();
                    assert_eq!(frame_index(&pic), 60 + n * 2, "output frame {n}");
                    if n == 6 {
                        if let Ok(path) = std::env::var("DUO_TEST_DUMP") {
                            dump_bmp(&crate::render::to_color_image(&pic), &path);
                        }
                    }
                    // The rectangle's top edge at 50% height, 70% width: red has V >> 128.
                    let (cx, cy) = ((pic.width * 7 / 10) / 2, (pic.height / 2) / 2);
                    if pic.uv[(cy * pic.width.div_ceil(2) + cx) * 2 + 1] > 180 {
                        red_frames.push(60 + n * 2);
                    }
                    n += 1;
                }
                Read::Again => {}
                Read::End => break,
            }
        }
        assert_eq!(n, 30);
        println!("layer drawn on source frames {red_frames:?}");
        assert_eq!(red_frames, (70..=80).step_by(2).collect::<Vec<_>>());

        // Side by side at 720p with B.
        let ib = input(&b);
        let out = dir.join("duo-export-ab.mp4");
        let s = Settings { mode: ViewMode::SideBySide, opacity: 0.5, blend: Default::default(), wipe: 0.5, gain: 1.0, height: Some(720), fps: (30, 1), layers: true, path: out.clone() };
        let inputs = [Some(input(&a)), Some(ib)];
        let p = plan(&inputs, &s).unwrap();
        let t0 = std::time::Instant::now();
        run(&inputs, &s, &Progress::default()).unwrap();
        println!("A|B: {} frames {}x{} in {:?}", p.frames, p.width, p.height, t0.elapsed());
        let (_, info) = unsafe { Source::open(&MediaSource::File(out)).unwrap() };
        assert_eq!((info.width, info.height), (p.width, p.height));
        assert!((info.duration - p.frames as f64 / 30.0).abs() < 0.05, "duration {}", info.duration);
    }
}
