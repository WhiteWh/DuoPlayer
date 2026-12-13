//! Sound: the sound track of the video one hears, played in step with the picture.
//!
//! The picture keeps time (`App::t`); the sound follows it. The UI tells the player where the
//! video stands and how fast it goes (`Target`); the player's thread works out which sound is
//! heard when the samples it writes reach the speakers, nudges its pace by up to 1% to stay
//! within a few milliseconds, and jumps when it is far off (a seek, a loop, a stall of the
//! picture). A video played slower or faster sounds lower or higher, like tape.
//!
//! Media Foundation decodes (float, the track's own rate and channels); WASAPI plays (shared
//! mode, float stereo at the device's rate, converted by Windows).

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Media::Audio::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::*;

use crate::decoder::MediaSource;

const HNS: f64 = 10_000_000.0;
const AUDIO_STREAM: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
/// Further off than this, the sound jumps to where the picture is.
const JUMP: f64 = 0.08;
/// Sound written ahead to the device.
const AHEAD: f64 = 0.05;
/// Fade in after a jump, against clicks (seconds).
const FADE: f64 = 0.004;

/// What is to be heard, as the UI sees it at `at`.
#[derive(Clone)]
pub struct Target {
    pub source: Option<MediaSource>,
    pub playing: bool,
    /// Media time at `at`.
    pub media: f64,
    pub at: Instant,
    /// Media seconds per second.
    pub rate: f64,
    /// Silence from this media time on (the end of the trimmed video).
    pub end: f64,
    pub volume: f32,
}

impl Default for Target {
    fn default() -> Self {
        Self { source: None, playing: false, media: 0.0, at: Instant::now(), rate: 1.0, end: f64::INFINITY, volume: 1.0 }
    }
}

impl Target {
    fn media_at(&self, when: Instant) -> f64 {
        if !self.playing {
            return self.media;
        }
        let dt = match when.checked_duration_since(self.at) {
            Some(d) => d.as_secs_f64(),
            None => -(self.at - when).as_secs_f64(),
        };
        self.media + dt * self.rate
    }
}

// ---------------------------------------------------------------------------
// Decoding
// ---------------------------------------------------------------------------

/// The sound track of a video, decoded to float stereo at its own rate.
pub(crate) struct Reader {
    reader: IMFSourceReader,
    pub rate: f64,
    channels: usize,
}

/// Decoded sound: stereo frames from media time `pts`.
pub(crate) struct Chunk {
    pub pts: f64,
    pub frames: Vec<[f32; 2]>,
}

impl Reader {
    /// None: the video has no sound.
    pub(crate) fn open(source: &MediaSource) -> windows::core::Result<Option<Self>> {
        unsafe {
            let reader = MFCreateSourceReaderFromByteStream(&crate::decoder::byte_stream(source)?, None)?;
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            if reader.SetStreamSelection(AUDIO_STREAM, true).is_err() {
                return Ok(None);
            }
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            t.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float)?;
            reader.SetCurrentMediaType(AUDIO_STREAM, None, &t)?;
            let cur = reader.GetCurrentMediaType(AUDIO_STREAM)?;
            let rate = cur.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)? as f64;
            let channels = cur.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)? as usize;
            if cur.GetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE).unwrap_or(32) != 32 || channels == 0 || rate <= 0.0 {
                return Ok(None);
            }
            Ok(Some(Self { reader, rate, channels }))
        }
    }

    pub(crate) fn seek(&mut self, t: f64) -> windows::core::Result<()> {
        let hns = (t.max(0.0) * HNS) as i64;
        unsafe { self.reader.SetCurrentPosition(&windows::core::GUID::zeroed(), &windows::Win32::System::Com::StructuredStorage::PROPVARIANT::from(hns)) }
    }

    /// The next piece of sound; None at the end.
    pub(crate) fn read(&mut self) -> windows::core::Result<Option<Chunk>> {
        for _ in 0..100 {
            let mut flags = 0u32;
            let mut ts = 0i64;
            let mut sample: Option<IMFSample> = None;
            unsafe { self.reader.ReadSample(AUDIO_STREAM, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample))? };
            if flags & (MF_SOURCE_READERF_ERROR.0 | MF_SOURCE_READERF_ENDOFSTREAM.0) as u32 != 0 {
                return Ok(None);
            }
            let Some(sample) = sample else { continue };
            let buffer = unsafe { sample.ConvertToContiguousBuffer()? };
            let mut ptr = std::ptr::null_mut();
            let mut len = 0u32;
            unsafe { buffer.Lock(&mut ptr, None, Some(&mut len))? };
            let floats = unsafe { std::slice::from_raw_parts(ptr as *const f32, len as usize / 4) };
            let ch = self.channels;
            // Mono to both sides; of more channels, the front left and right.
            let frames = floats.chunks_exact(ch).map(|f| if ch == 1 { [f[0], f[0]] } else { [f[0], f[1]] }).collect();
            unsafe { buffer.Unlock()? };
            return Ok(Some(Chunk { pts: ts as f64 / HNS, frames }));
        }
        Ok(None)
    }
}

// ---------------------------------------------------------------------------
// Following the picture
// ---------------------------------------------------------------------------

/// Turns the sound track into the samples heard, following where the picture is.
pub(crate) struct Mixer {
    source: Option<MediaSource>,
    reader: Option<Reader>,
    /// Decoded frames from media time `buf_t0`.
    buf: VecDeque<[f32; 2]>,
    buf_t0: f64,
    eof: bool,
    /// Media time of the next sample written; None until the sound starts.
    pos: Option<f64>,
    /// Gain of the fade in after a jump (0..1).
    fade: f32,
    /// Jumps so far (tests and the log).
    pub jumps: u64,
}

impl Mixer {
    pub(crate) fn new() -> Self {
        Self { source: None, reader: None, buf: VecDeque::new(), buf_t0: 0.0, eof: false, pos: None, fade: 0.0, jumps: 0 }
    }

    /// Opens the sound of `source` if it is another video.
    fn set_source(&mut self, source: Option<&MediaSource>) {
        if self.source.as_ref() == source {
            return;
        }
        self.source = source.cloned();
        self.reader = source.and_then(|s| Reader::open(s).ok().flatten());
        self.buf.clear();
        self.eof = false;
        self.pos = None;
        dlog!("audio source {:?}: {}", self.source.as_ref().map(MediaSource::name), if self.reader.is_some() { "sound" } else { "no sound" });
    }

    /// Media time of the next sample written.
    pub(crate) fn position(&self) -> Option<f64> {
        self.pos
    }

    /// Stops; the next sound starts where the picture is.
    pub(crate) fn halt(&mut self) {
        self.pos = None;
    }

    fn buf_end(&self) -> f64 {
        let rate = self.reader.as_ref().map_or(48_000.0, |r| r.rate);
        self.buf_t0 + self.buf.len() as f64 / rate
    }

    /// Makes the buffer start at or before `t`, seeking if it does not hold it.
    fn reach(&mut self, t: f64) {
        let have = !self.buf.is_empty() && t >= self.buf_t0 && t <= self.buf_end() + 0.25;
        let Some(reader) = &mut self.reader else { return };
        if have {
            return;
        }
        // A little before: the first piece after a seek can start after the time asked for.
        let _ = reader.seek((t - 0.1).max(0.0));
        self.buf.clear();
        self.eof = false;
    }

    /// Decodes until the buffer reaches `until`.
    fn fill(&mut self, until: f64) {
        let Some(reader) = &mut self.reader else { return };
        let rate = reader.rate;
        while !self.eof && (self.buf.is_empty() || self.buf_t0 + self.buf.len() as f64 / rate < until) {
            match reader.read() {
                Ok(Some(mut c)) => {
                    if self.buf.is_empty() {
                        self.buf_t0 = c.pts;
                    } else {
                        let end = self.buf_t0 + self.buf.len() as f64 / rate;
                        let gap = c.pts - end;
                        if gap > 0.5 || gap < -0.5 {
                            self.buf.clear();
                            self.buf_t0 = c.pts;
                        } else if gap > 1.5 / rate {
                            self.buf.extend(std::iter::repeat_n([0.0, 0.0], (gap * rate).round() as usize));
                        } else if gap < -1.5 / rate {
                            let skip = ((-gap * rate).round() as usize).min(c.frames.len());
                            c.frames.drain(..skip);
                        }
                    }
                    self.buf.extend(c.frames);
                }
                Ok(None) | Err(_) => self.eof = true,
            }
        }
    }

    /// Writes stereo frames (interleaved) into `out` for output at `out_rate`: the sound for
    /// media time `want` at the first of them, going at `rate`. Returns whether any is heard.
    pub(crate) fn render(&mut self, out: &mut [f32], out_rate: f64, source: Option<&MediaSource>, want: f64, rate: f64, end: f64, volume: f32) -> bool {
        out.fill(0.0);
        self.set_source(source);
        if self.reader.is_none() || rate <= 0.0 {
            self.pos = None;
            return false;
        }
        let pos = match self.pos {
            Some(p) if (p - want).abs() < JUMP * rate.max(1.0) => p,
            _ => {
                if self.pos.is_some() {
                    self.jumps += 1;
                    dlog!("audio jump {:.3} -> {want:.3}", self.pos.unwrap_or(0.0));
                }
                self.fade = 0.0;
                want
            }
        };
        // Ahead of the picture: a touch slower, behind: faster; never more than 1%.
        let err = pos - want;
        let step = rate * (1.0 - (err * 2.0).clamp(-0.01, 0.01)) / out_rate;
        let frames = out.len() / 2;
        self.reach(pos);
        self.fill(pos + frames as f64 * step + 0.05);
        let src_rate = self.reader.as_ref().map_or(48_000.0, |r| r.rate);
        let fade_step = 1.0 / (FADE * out_rate) as f32;
        let mut heard = false;
        for k in 0..frames {
            let t = pos + k as f64 * step;
            if t < 0.0 || t >= end {
                continue;
            }
            let x = (t - self.buf_t0) * src_rate;
            if x < 0.0 {
                continue;
            }
            let i = x as usize;
            let f = (x - i as f64) as f32;
            let (Some(a), Some(b)) = (self.buf.get(i), self.buf.get(i + 1).or(self.buf.get(i))) else { continue };
            self.fade = (self.fade + fade_step).min(1.0);
            let g = volume * self.fade;
            out[k * 2] = (a[0] + (b[0] - a[0]) * f) * g;
            out[k * 2 + 1] = (a[1] + (b[1] - a[1]) * f) * g;
            heard = true;
        }
        let next = pos + frames as f64 * step;
        self.pos = Some(next);
        // Keep a little behind: the next call may start a sample earlier.
        let keep_from = ((next - 0.02 - self.buf_t0) * src_rate).max(0.0) as usize;
        let drop = keep_from.min(self.buf.len());
        self.buf.drain(..drop);
        self.buf_t0 += drop as f64 / src_rate;
        heard
    }
}

// ---------------------------------------------------------------------------
// Playing
// ---------------------------------------------------------------------------

struct Device {
    client: IAudioClient,
    render: IAudioRenderClient,
    rate: f64,
    frames: u32,
    /// Seconds from writing a sample to hearing it, apart from what is queued.
    latency: f64,
    started: bool,
}

impl Device {
    fn open() -> windows::core::Result<Self> {
        unsafe {
            let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let mix = client.GetMixFormat()?;
            let rate = (*mix).nSamplesPerSec;
            CoTaskMemFree(Some(mix as *const _));
            // Float stereo at the device's rate; Windows maps the channels.
            let format = WAVEFORMATEX {
                wFormatTag: 3, // WAVE_FORMAT_IEEE_FLOAT
                nChannels: 2,
                nSamplesPerSec: rate,
                nAvgBytesPerSec: rate * 8,
                nBlockAlign: 8,
                wBitsPerSample: 32,
                cbSize: 0,
            };
            let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 1_000_000, 0, &format, None)?;
            let frames = client.GetBufferSize()?;
            let render: IAudioRenderClient = client.GetService()?;
            let latency = client.GetStreamLatency().map_or(0.01, |l| l as f64 / HNS);
            dlog!("audio device {rate} Hz, buffer {frames} frames, latency {latency:.4}");
            Ok(Self { client, render, rate: rate as f64, frames, latency, started: false })
        }
    }

    fn stop(&mut self) {
        if self.started {
            unsafe {
                let _ = self.client.Stop();
                let _ = self.client.Reset();
            }
            self.started = false;
        }
    }

    /// Tops the device's queue up to `AHEAD` seconds. Err: the device is gone.
    fn feed(&mut self, mixer: &mut Mixer, target: &Target) -> windows::core::Result<()> {
        unsafe {
            let padding = self.client.GetCurrentPadding()?;
            let want = ((AHEAD * self.rate) as u32).min(self.frames);
            if padding >= want {
                return Ok(());
            }
            let n = want - padding;
            let heard_at = Instant::now() + Duration::from_secs_f64(padding as f64 / self.rate + self.latency);
            let mut out = vec![0f32; n as usize * 2];
            let media = target.media_at(heard_at);
            let before = mixer.position();
            let heard = mixer.render(&mut out, self.rate, target.source.as_ref(), media, target.rate, target.end, target.volume);
            #[cfg(debug_assertions)]
            if let Some(p) = before {
                // Once in a while: how far the sound is from the picture.
                if (p * 4.0).floor() != ((p + n as f64 / self.rate * target.rate) * 4.0).floor() {
                    dlog!("audio at {p:.3}, picture {media:.3}, off {:+.1} ms, heard {heard}", (p - media) * 1000.0);
                }
            }
            #[cfg(not(debug_assertions))]
            let _ = (before, heard);
            let ptr = self.render.GetBuffer(n)?;
            std::ptr::copy_nonoverlapping(out.as_ptr(), ptr as *mut f32, out.len());
            self.render.ReleaseBuffer(n, 0)?;
            if !self.started {
                self.client.Start()?;
                self.started = true;
            }
            Ok(())
        }
    }
}

#[derive(Default)]
struct State {
    target: Target,
    quit: bool,
}

/// The sound player: a thread of its own, told by the UI what is to be heard.
pub struct Audio {
    shared: Arc<(Mutex<State>, Condvar)>,
}

impl Audio {
    pub fn start() -> Self {
        let shared: Arc<(Mutex<State>, Condvar)> = Arc::default();
        let s = shared.clone();
        let _ = std::thread::Builder::new().name("audio".into()).spawn(move || {
            crate::api::mf_thread(|| run(&s));
        });
        Self { shared }
    }

    pub fn set(&self, target: Target) {
        let (lock, cond) = &*self.shared;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        let wake = target.playing && !st.target.playing;
        st.target = target;
        drop(st);
        if wake {
            cond.notify_all();
        }
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        self.shared.0.lock().unwrap_or_else(|e| e.into_inner()).quit = true;
        self.shared.1.notify_all();
    }
}

fn run(shared: &(Mutex<State>, Condvar)) {
    let (lock, cond) = shared;
    let mut mixer = Mixer::new();
    let mut device: Option<Device> = None;
    let mut retry = Instant::now();
    loop {
        let target = {
            let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if st.quit {
                    return;
                }
                if st.target.playing {
                    break;
                }
                // Not playing: let go of the device's stream and wait.
                if let Some(d) = &mut device {
                    d.stop();
                }
                mixer.halt();
                st = cond.wait_timeout(st, Duration::from_millis(200)).unwrap_or_else(|e| e.into_inner()).0;
            }
            st.target.clone()
        };
        if device.is_none() && Instant::now() >= retry {
            match Device::open() {
                Ok(d) => device = Some(d),
                Err(_e) => {
                    dlog!("audio device: {_e}");
                    retry = Instant::now() + Duration::from_secs(2);
                }
            }
        }
        if let Some(d) = &mut device {
            if d.feed(&mut mixer, &target).is_err() {
                // Unplugged, or the default device changed: open it again.
                device = None;
                mixer.halt();
            }
        }
        std::thread::sleep(Duration::from_millis(8));
    }
}

#[cfg(test)]
mod tests {
    //! Run with: DUO_TEST_AUDIO_FILE=beeps.mp4 cargo test --release audio -- --nocapture
    //! (`gen ... audio`: a 40 ms beep at the start of every second).
    use super::*;

    fn file() -> Option<MediaSource> {
        let f = std::env::var("DUO_TEST_AUDIO_FILE").ok()?;
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let _ = MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET);
        }
        Some(MediaSource::File(f.into()))
    }

    /// Plays `secs` seconds from `from` at `rate` in 10 ms pieces, as a device would; returns
    /// the left channel and the number of jumps.
    fn play(m: &mut Mixer, src: &MediaSource, from: f64, rate: f64, secs: f64) -> Vec<f32> {
        let out_rate = 48_000.0;
        let n = 480;
        let mut left = Vec::new();
        let mut t = from;
        while (left.len() as f64) < secs * out_rate {
            let mut out = vec![0f32; n * 2];
            m.render(&mut out, out_rate, Some(src), t, rate, f64::INFINITY, 1.0);
            left.extend(out.chunks(2).map(|f| f[0]));
            t += n as f64 / out_rate * rate;
        }
        left
    }

    /// Output times (s) where a beep starts.
    fn onsets(left: &[f32]) -> Vec<f64> {
        let mut out = Vec::new();
        let mut quiet = 0usize;
        for (i, v) in left.iter().enumerate() {
            if v.abs() > 0.05 {
                if quiet > 2400 {
                    out.push(i as f64 / 48_000.0);
                }
                quiet = 0;
            } else {
                quiet += 1;
            }
        }
        out
    }

    #[test]
    fn follows_the_picture() {
        let Some(src) = file() else {
            eprintln!("DUO_TEST_AUDIO_FILE not set, skipping");
            return;
        };
        let mut m = Mixer::new();
        // From 2.5 s: the beeps of 3 s and 4 s come 0.5 s and 1.5 s in.
        let left = play(&mut m, &src, 2.5, 1.0, 2.0);
        let on = onsets(&left);
        println!("rate 1 from 2.5: {on:?}");
        assert_eq!(on.len(), 2);
        assert!((on[0] - 0.5).abs() < 0.003 && (on[1] - 1.5).abs() < 0.003, "{on:?}");
        assert_eq!(m.jumps, 0);

        // A seek back: one jump, then the beep of 1 s 0.2 s in.
        let left = play(&mut m, &src, 0.8, 1.0, 0.5);
        let on = onsets(&left);
        println!("after a seek to 0.8: {on:?}");
        assert!((on[0] - 0.2).abs() < 0.003, "{on:?}");
        assert_eq!(m.jumps, 1);

        // Half speed from 0.9: the beep of 1 s comes 0.2 s in, twice as long.
        let mut m = Mixer::new();
        let left = play(&mut m, &src, 0.9, 0.5, 0.5);
        let on = onsets(&left);
        println!("rate 0.5 from 0.9: {on:?}");
        assert!((on[0] - 0.2).abs() < 0.004, "{on:?}");
    }

    /// The picture's clock running 0.3% fast: the sound keeps up without jumping.
    #[test]
    fn drift_is_absorbed() {
        let Some(src) = file() else { return };
        let mut m = Mixer::new();
        let (out_rate, n) = (48_000.0, 480usize);
        let mut left = Vec::new();
        let mut t = 0.5;
        while left.len() < 48_000 * 4 {
            let mut out = vec![0f32; n * 2];
            m.render(&mut out, out_rate, Some(&src), t, 1.0, f64::INFINITY, 1.0);
            left.extend(out.chunks(2).map(|f| f[0]));
            t += n as f64 / out_rate * 1.003;
        }
        let on = onsets(&left);
        println!("drifting clock: {on:?}, jumps {}", m.jumps);
        assert_eq!(m.jumps, 0);
        // The last beep (4 s of media) comes when the picture shows it, give or take 5 ms.
        let due = (4.0 - 0.5) / 1.003;
        assert!((on.last().unwrap() - due).abs() < 0.005, "{on:?}, due {due}");
    }
}
