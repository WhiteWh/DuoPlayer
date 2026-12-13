//! Test clip generator (not part of the app): H.264 MP4 through Media Foundation.
//! Every frame carries its index as a strip of black/white blocks in the top-left
//! corner, so decoded frames can be checked against their timestamps.
//!
//! usage: gen <out.mp4> <label> <width> <height> <fps_num> <fps_den> <seconds> <r,g,b> [first] [audio]
//!
//! With "audio": an AAC track, 48 kHz stereo, silent but for a 1 kHz beep of 40 ms at the start of
//! every second (left louder than right), to check that sound and picture stay together.

use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::core::HSTRING;

pub const BITS: usize = 12;
pub const BLOCK: usize = 32;

fn glyph(c: char) -> [u8; 7] {
    match c {
        '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
        ':' => [0, 0b00100, 0b00100, 0, 0b00100, 0b00100, 0],
        '.' => [0, 0, 0, 0, 0, 0b01100, 0b01100],
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        '#' => [0b01010, 0b01010, 0b11111, 0b01010, 0b11111, 0b01010, 0b01010],
        _ => [0; 7],
    }
}

struct Canvas {
    w: usize,
    h: usize,
    px: Vec<u8>, // BGRA, top-down
}

impl Canvas {
    fn rect(&mut self, x0: usize, y0: usize, x1: usize, y1: usize, c: [u8; 3]) {
        for y in y0.min(self.h)..y1.min(self.h) {
            for x in x0.min(self.w)..x1.min(self.w) {
                let i = (y * self.w + x) * 4;
                self.px[i..i + 4].copy_from_slice(&[c[2], c[1], c[0], 255]);
            }
        }
    }
    fn text(&mut self, x: usize, y: usize, scale: usize, s: &str, c: [u8; 3]) {
        for (n, ch) in s.chars().enumerate() {
            let g = glyph(ch);
            let gx = x + n * 6 * scale;
            for (row, bits) in g.iter().enumerate() {
                for col in 0..5 {
                    if bits & (1 << (4 - col)) != 0 {
                        let px = gx + col * scale;
                        let py = y + row * scale;
                        self.rect(px, py, px + scale, py + scale, c);
                    }
                }
            }
        }
    }
}

fn main() -> windows::core::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let out = &a[1];
    let label = &a[2];
    let (w, h): (usize, usize) = (a[3].parse().unwrap(), a[4].parse().unwrap());
    let (fn_, fd): (u32, u32) = (a[5].parse().unwrap(), a[6].parse().unwrap());
    let secs: f64 = a[7].parse().unwrap();
    let rgb: Vec<u8> = a[8].split(',').map(|v| v.parse().unwrap()).collect();
    // Optional: timestamp of the first frame, in frames (like encoders that start at 2 frames
    // because of B-frame reordering). The frame index blocks still count from 0.
    let first: i64 = a.get(9).map_or(0, |v| v.parse().unwrap());
    let audio = a.get(10).is_some_and(|v| v == "audio");
    let fps = fn_ as f64 / fd as f64;
    let frames = (secs * fps).round() as usize;
    let dur_hns = (10_000_000.0 / fps) as i64;

    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET)?;
        let _ = std::fs::remove_file(out);

        let mut attrs = None;
        MFCreateAttributes(&mut attrs, 1)?;
        let attrs: IMFAttributes = attrs.unwrap();
        attrs.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
        let writer = MFCreateSinkWriterFromURL(&HSTRING::from(out.as_str()), None, &attrs)?;

        let size = ((w as u64) << 32) | h as u64;
        let rate = ((fn_ as u64) << 32) | fd as u64;
        let ot = MFCreateMediaType()?;
        ot.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        ot.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
        ot.SetUINT32(&MF_MT_AVG_BITRATE, ((w * h) as f64 * fps * 0.12) as u32)?;
        ot.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        ot.SetUINT64(&MF_MT_FRAME_SIZE, size)?;
        ot.SetUINT64(&MF_MT_FRAME_RATE, rate)?;
        ot.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1)?;
        let stream = writer.AddStream(&ot)?;

        let it = MFCreateMediaType()?;
        it.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        it.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
        it.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        it.SetUINT64(&MF_MT_FRAME_SIZE, size)?;
        it.SetUINT64(&MF_MT_FRAME_RATE, rate)?;
        it.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1)?;
        it.SetUINT32(&MF_MT_DEFAULT_STRIDE, (w * 4) as u32)?;
        writer.SetInputMediaType(stream, &it, None)?;

        const RATE: u32 = 48_000;
        let sound = if audio {
            let ot = MFCreateMediaType()?;
            ot.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            ot.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
            ot.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
            ot.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
            ot.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
            ot.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 24_000)?;
            let s = writer.AddStream(&ot)?;
            let it = MFCreateMediaType()?;
            it.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            it.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
            it.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
            it.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
            it.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
            it.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
            it.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, RATE * 4)?;
            writer.SetInputMediaType(s, &it, None)?;
            Some(s)
        } else {
            None
        };
        let mut audio_written = 0u64;
        writer.BeginWriting()?;

        let base = [rgb[0], rgb[1], rgb[2]];
        let scale = (h / 90).max(2);
        for f in 0..frames {
            let mut c = Canvas { w, h, px: vec![0; w * h * 4] };
            // Dark gradient background with moving stripes.
            for y in 0..h {
                for x in 0..w {
                    let stripe = ((x + y + f * 6) / 40) % 2 == 0;
                    let k = 0.18 + 0.12 * (y as f32 / h as f32) + if stripe { 0.05 } else { 0.0 };
                    let i = (y * w + x) * 4;
                    c.px[i] = (base[2] as f32 * k) as u8;
                    c.px[i + 1] = (base[1] as f32 * k) as u8;
                    c.px[i + 2] = (base[0] as f32 * k) as u8;
                    c.px[i + 3] = 255;
                }
            }
            // Frame index as blocks (MSB first).
            for b in 0..BITS {
                let on = (f >> (BITS - 1 - b)) & 1 == 1;
                let v = if on { 255 } else { 0 };
                c.rect(b * BLOCK, 0, (b + 1) * BLOCK, BLOCK, [v, v, v]);
            }
            let t = f as f64 / fps;
            let tm = format!("{:02}:{:05.2}", (t / 60.0) as u32, t % 60.0);
            c.text(w / 12, h / 4, scale * 3, label, base);
            c.text(w / 12, h / 4 + scale * 30, scale * 2, &format!("F{f:04}"), [235, 235, 235]);
            c.text(w / 12, h / 4 + scale * 50, scale * 2, &tm, [200, 200, 200]);
            // Progress bar.
            let px = ((f + 1) as f64 / frames as f64 * w as f64) as usize;
            c.rect(0, h - h / 40, px, h, base);
            // Moving square (motion check).
            let sx = ((f as f64 / frames as f64) * (w - h / 6) as f64) as usize;
            c.rect(sx, h / 2 + h / 5, sx + h / 6, h / 2 + h / 5 + h / 6, [240, 240, 240]);

            let len = (w * h * 4) as u32;
            let buf = MFCreateMemoryBuffer(len)?;
            let mut p = std::ptr::null_mut();
            buf.Lock(&mut p, None, None)?;
            std::ptr::copy_nonoverlapping(c.px.as_ptr(), p, len as usize);
            buf.Unlock()?;
            buf.SetCurrentLength(len)?;
            let s = MFCreateSample()?;
            s.AddBuffer(&buf)?;
            s.SetSampleTime((f as i64 + first) * 10_000_000 * fd as i64 / fn_ as i64)?;
            s.SetSampleDuration(dur_hns)?;
            writer.WriteSample(stream, &s)?;

            // The sound up to the end of this frame.
            if let Some(astream) = sound {
                let until = (((f + 1) as f64 / fps) * RATE as f64).round() as u64;
                let n = (until - audio_written) as usize;
                let mut pcm = Vec::with_capacity(n * 4);
                for k in 0..n as u64 {
                    let i = audio_written + k;
                    let in_second = i % RATE as u64;
                    let v = if in_second < RATE as u64 / 25 {
                        (2.0 * std::f64::consts::PI * 1000.0 * in_second as f64 / RATE as f64).sin() * 0.5
                    } else {
                        0.0
                    };
                    for ch in [v, v * 0.5] {
                        pcm.extend_from_slice(&((ch * 32767.0) as i16).to_le_bytes());
                    }
                }
                let buf = MFCreateMemoryBuffer(pcm.len() as u32)?;
                let mut p = std::ptr::null_mut();
                buf.Lock(&mut p, None, None)?;
                std::ptr::copy_nonoverlapping(pcm.as_ptr(), p, pcm.len());
                buf.Unlock()?;
                buf.SetCurrentLength(pcm.len() as u32)?;
                let s = MFCreateSample()?;
                s.AddBuffer(&buf)?;
                s.SetSampleTime((audio_written as i64) * 10_000_000 / RATE as i64)?;
                s.SetSampleDuration(n as i64 * 10_000_000 / RATE as i64)?;
                writer.WriteSample(astream, &s)?;
                audio_written = until;
            }
        }
        writer.Finalize()?;
        println!("wrote {out}: {w}x{h} @ {fps:.3} fps, {frames} frames");
    }
    Ok(())
}
