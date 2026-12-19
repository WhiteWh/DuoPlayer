//! Previews for the list of projects: a frame of each video, decoded on a thread of its own,
//! with the video's details.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::SystemTime;

use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};

use crate::decoder::{MediaSource, VideoInfo};
use crate::export::{Input, Overlay};

/// Preview height in pixels.
const HEIGHT: usize = 108;

type Key = (MediaSource, Option<SystemTime>);

enum Entry {
    Pending,
    Ready { tex: TextureHandle, info: VideoInfo },
    Failed,
}

pub struct Thumbs {
    tx: Sender<Key>,
    rx: Receiver<(Key, Result<(VideoInfo, ColorImage), String>)>,
    entries: HashMap<Key, Entry>,
}

fn key(s: &MediaSource) -> Key {
    let modified = match s {
        MediaSource::File(p) => crate::workspace::modified(p),
        MediaSource::Region { file, .. } => crate::workspace::modified(file),
    };
    (s.clone(), modified)
}

fn render(source: &MediaSource) -> Result<(VideoInfo, ColorImage), String> {
    let (_, info) = unsafe { crate::decoder::Source::open(source) }.map_err(|e| e.message())?;
    let input = Input { source: source.clone(), info: info.clone(), start: 0.0, end: info.duration, speed: 1.0, layers: Vec::new(), follow: None };
    // A frame a quarter in: past fades from black, still telling.
    let frame = info.last_frame() / 4;
    let (w, h, rgb) = crate::export::still(&input, frame, Some(HEIGHT), Overlay::None).map_err(|e| format!("{e:?}"))?;
    Ok((info, ColorImage::from_rgb([w, h], &rgb)))
}

impl Thumbs {
    pub fn new(ctx: &egui::Context) -> Self {
        let (tx, jobs) = channel::<Key>();
        let (done, rx) = channel();
        let ctx = ctx.clone();
        let _ = std::thread::Builder::new().name("thumbs".into()).spawn(move || {
            crate::api::mf_thread(|| {
                for k in jobs {
                    let r = render(&k.0);
                    if done.send((k, r)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            })
        });
        Self { tx, rx, entries: HashMap::new() }
    }

    /// Takes the finished previews.
    pub fn poll(&mut self, ctx: &egui::Context) {
        for (k, r) in self.rx.try_iter() {
            let e = match r {
                Ok((info, img)) => Entry::Ready { tex: ctx.load_texture("thumb", img, TextureOptions::LINEAR), info },
                Err(_) => Entry::Failed,
            };
            self.entries.insert(k, e);
        }
    }

    /// The preview of a video, asked for if there is none yet.
    pub fn get(&mut self, source: &MediaSource) -> Option<(&TextureHandle, &VideoInfo)> {
        let k = key(source);
        if !self.entries.contains_key(&k) {
            self.entries.insert(k.clone(), Entry::Pending);
            let _ = self.tx.send(k.clone());
        }
        match self.entries.get(&k) {
            Some(Entry::Ready { tex, info }) => Some((tex, info)),
            _ => None,
        }
    }

    /// Whether the video could not be read.
    pub fn failed(&self, source: &MediaSource) -> bool {
        matches!(self.entries.get(&key(source)), Some(Entry::Failed))
    }
}
