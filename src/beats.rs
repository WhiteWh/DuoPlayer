//! Beats: the events a reference video must show, in order (an objective appears, a banner, a
//! line of dialogue, a cutscene), checked on a new recording of the same thing.
//!
//! A is the reference: each beat has its frames there, imported from a list of events. B is the
//! recording under test, with timing of its own: whoever checks it finds each beat on B (a range
//! of B's frames, with some slack), and says whether it is there, lost or broken. Comments can
//! name the beat they are about, on either video.
//!
//! With the sync on, B leads and A follows it beat by beat: every beat found on both starts at
//! the same moment on both sides, whatever happened between beats.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::decoder::VideoInfo;

/// What the check of a beat found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Check {
    /// Not checked yet.
    #[default]
    Pending,
    /// There, as on A.
    Ok,
    /// Missing from B.
    Lost,
    /// There, but wrong.
    Broken,
}

impl Check {
    pub const ALL: [Check; 4] = [Check::Ok, Check::Lost, Check::Broken, Check::Pending];

    pub fn is_pending(&self) -> bool {
        *self == Check::Pending
    }

    pub fn name(self) -> &'static str {
        match self {
            Check::Pending => "pending",
            Check::Ok => "ok",
            Check::Lost => "lost",
            Check::Broken => "broken",
        }
    }

    pub fn parse(s: &str) -> Option<Check> {
        match s.trim().to_ascii_lowercase().as_str() {
            "pending" | "todo" | "unchecked" | "none" => Some(Check::Pending),
            "ok" | "present" | "found" | "pass" | "passed" => Some(Check::Ok),
            "lost" | "missing" | "absent" => Some(Check::Lost),
            "broken" | "bad" | "wrong" | "fail" | "failed" => Some(Check::Broken),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Beat {
    pub id: String,
    /// What to look for: the anchor.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// objective, dialog, cutscene...: free words from the list of events.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub kind: String,
    /// First and last frame (inclusive) on video A and on video B, where known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a: Option<[i64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub b: Option<[i64; 2]>,
    #[serde(default, skip_serializing_if = "Check::is_pending")]
    pub state: Check,
    /// What the check found, in words.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// Who checked it: empty for the user, else an agent's name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
}

impl Beat {
    pub fn new(id: impl Into<String>) -> Self {
        Self { id: id.into(), text: String::new(), kind: String::new(), a: None, b: None, state: Check::Pending, note: String::new(), author: String::new() }
    }

    /// Its frames on video `slot` (0 = A).
    pub fn on(&self, slot: usize) -> Option<[i64; 2]> {
        if slot == 0 { self.a } else { self.b }
    }

    pub fn is(&self, id: &str) -> bool {
        self.id.eq_ignore_ascii_case(id.trim())
    }
}

/// The position of the beat `id` in `beats`.
pub fn find(beats: &[Beat], id: &str) -> Option<usize> {
    beats.iter().position(|b| b.is(id))
}

/// Where beat `i` should be on video `slot` when it has no frames there: from the end of the
/// nearest beat before it that has some to the start of the nearest one after it. `last`: the
/// video's last frame.
pub fn expected(beats: &[Beat], i: usize, slot: usize, last: i64) -> [i64; 2] {
    let from = beats[..i].iter().rev().find_map(|b| b.on(slot)).map_or(0, |r| r[1] + 1).clamp(0, last.max(0));
    let to = beats.get(i + 1..).into_iter().flatten().find_map(|b| b.on(slot)).map_or(last, |r| r[0] - 1).clamp(from, last.max(from));
    [from, to]
}

/// Frames of a time range in seconds: from the frame shown at `t[0]` to the one before `t[1]`.
pub fn frames_of(info: &VideoInfo, t: [f64; 2]) -> [i64; 2] {
    let (t0, t1) = (t[0].min(t[1]).max(0.0), t[0].max(t[1]).max(0.0));
    let last = info.last_frame();
    let from = info.frame_index(info.first_pts + t0).clamp(0, last);
    let to = if t1 > t0 { (info.frame_index(info.first_pts + t1) - 1).clamp(from, last) } else { from };
    [from, to]
}

/// A range of frames or seconds as agents write it: [from, to] or one number.
pub fn pair(v: &Value) -> Option<[f64; 2]> {
    match v {
        Value::Number(n) => n.as_f64().map(|x| [x, x]),
        Value::Array(a) if a.len() == 2 => Some([a[0].as_f64()?, a[1].as_f64()?]),
        Value::Array(a) if a.len() == 1 => a[0].as_f64().map(|x| [x, x]),
        _ => None,
    }
}

/// A range of frame numbers from what `pair` read: whole, in order, not below 0.
pub fn to_frames(f: [f64; 2]) -> [i64; 2] {
    [f[0].min(f[1]).round().max(0.0) as i64, f[0].max(f[1]).round().max(0.0) as i64]
}

/// A beat to import, before its seconds are frames.
#[derive(Clone, Debug, PartialEq)]
pub struct Incoming {
    pub beat: Beat,
    /// Seconds on A, when given instead of frames.
    pub time: Option<[f64; 2]>,
}

/// Reads a list of events: an array of beats, or an object with one in `beats`, `marks` or
/// `events`. Each has an `id`, frames (`frames`, `a`) or seconds (`t_s`, `time`, `seconds`) on
/// A, and text (`text`, `anchor`, `event`, `name`) and `kind`.
pub fn parse_import(v: &Value) -> Result<Vec<Incoming>, String> {
    let list = match v {
        Value::Array(a) => a,
        Value::Object(o) => ["beats", "marks", "events"]
            .iter()
            .find_map(|k| o.get(*k).and_then(Value::as_array))
            .ok_or("no list of beats: give an array, or an object with \"beats\" (or \"marks\", \"events\")")?,
        _ => return Err("no list of beats: give an array, or an object with \"beats\"".into()),
    };
    let mut out: Vec<Incoming> = Vec::new();
    for (n, e) in list.iter().enumerate() {
        let id = match &e["id"] {
            Value::String(s) if !s.trim().is_empty() => s.trim().to_owned(),
            Value::Number(x) => x.to_string(),
            _ => return Err(format!("beat {}: no id", n + 1)),
        };
        if out.iter().any(|b| b.beat.is(&id)) {
            return Err(format!("beat {id} is there twice"));
        }
        let text = ["text", "anchor", "event", "name", "label"].iter().find_map(|k| e[*k].as_str()).unwrap_or("").trim().to_owned();
        let kind = e["kind"].as_str().unwrap_or("").trim().to_owned();
        let frames = ["frames", "a"].iter().find_map(|k| pair(&e[*k]));
        let time = ["t_s", "time", "seconds"].iter().find_map(|k| pair(&e[*k]));
        if frames.is_none() && time.is_none() {
            return Err(format!("beat {id}: give its frames on A (\"frames\": [from, to]) or seconds (\"t_s\": [from, to])"));
        }
        let a = frames.map(to_frames);
        out.push(Incoming { beat: Beat { text, kind, a, ..Beat::new(id) }, time: if a.is_some() { None } else { time } });
    }
    Ok(out)
}

/// What an import changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Merged {
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
}

/// Puts imported beats into `list`. `replace`: they become the list. Otherwise beats with the
/// same id get the new text, kind and frames on A and keep what the check found; the order is
/// the one imported, beats not imported go last.
pub fn merge(list: &mut Vec<Beat>, new: Vec<Beat>, replace: bool) -> Merged {
    if replace {
        let m = Merged { added: new.len(), updated: 0, removed: list.len() };
        *list = new;
        return m;
    }
    let mut m = Merged::default();
    let mut old = std::mem::take(list);
    for b in new {
        match old.iter().position(|o| o.is(&b.id)) {
            Some(i) => {
                let mut o = old.remove(i);
                if o.text != b.text || o.kind != b.kind || o.a != b.a {
                    m.updated += 1;
                }
                (o.text, o.kind, o.a) = (b.text, b.kind, b.a);
                list.push(o);
            }
            None => {
                m.added += 1;
                list.push(b);
            }
        }
    }
    list.extend(old);
    m
}

/// B leading, A following it beat by beat. Times are media times of each video.
#[derive(Clone, Debug, PartialEq)]
pub struct Sync {
    /// The start of each beat found on both: (time on B, time on A), in B's order.
    anchors: Vec<(f64, f64)>,
    /// A's trim, B's start, and the length of a frame of A.
    a_start: f64,
    a_end: f64,
    b_start: f64,
    a_frame: f64,
}

impl Sync {
    /// None while no beat is found on both videos.
    pub fn new(beats: &[Beat], a: &VideoInfo, b: &VideoInfo, a_trim: (f64, f64), b_start: f64) -> Option<Sync> {
        let mut anchors: Vec<(f64, f64)> = beats.iter().filter_map(|x| Some((b.frame_time(x.b?[0]), a.frame_time(x.a?[0])))).collect();
        if anchors.is_empty() {
            return None;
        }
        anchors.sort_by(|p, q| p.0.total_cmp(&q.0));
        anchors.dedup_by(|p, q| (p.0 - q.0).abs() < 1e-9);
        Some(Sync { anchors, a_start: a_trim.0, a_end: a_trim.1, b_start, a_frame: a.frame_dur() })
    }

    /// The time on A to show when B is at `tb` (which may lie past B's end), and whether A
    /// waits there for B to reach the next beat. Up to the first beat A plays from its start;
    /// from each beat on it plays from that beat's start and waits on the frame before the
    /// next one; after the last it plays to its end.
    pub fn a_at(&self, tb: f64) -> (f64, bool) {
        let k = self.anchors.partition_point(|p| p.0 <= tb);
        let (free, next) = match k {
            0 => (self.a_start + (tb - self.b_start), Some(self.anchors[0].1)),
            _ => {
                let (bk, ak) = self.anchors[k - 1];
                (ak + (tb - bk), self.anchors.get(k).map(|n| n.1).filter(|&an| an > ak))
            }
        };
        let (t, waits) = match next {
            Some(an) if free > an - self.a_frame * 0.5 => (an - self.a_frame * 0.5, true),
            _ => (free, false),
        };
        let end = self.a_end - 0.0005;
        (t.clamp(self.a_start, end.max(self.a_start)), waits || t >= end)
    }

    /// The time on B at which A shows `ta`. A times A skips (its stretch between two beats is
    /// longer than B's) go to where B reaches the next beat.
    pub fn b_at(&self, ta: f64) -> f64 {
        let n = self.anchors.len();
        for k in 0..n {
            let (bk, ak) = self.anchors[k];
            let next = self.anchors.get(k + 1);
            let cap = next.map(|p| p.1).filter(|&an| an > ak).unwrap_or(f64::INFINITY);
            if ta >= ak && ta < cap {
                let b = bk + (ta - ak);
                return next.map_or(b, |p| b.min(p.0));
            }
        }
        (self.b_start + (ta - self.a_start)).min(self.anchors[0].0)
    }

    /// Where B is when A, after the last beat, reaches its end.
    pub fn b_end(&self) -> f64 {
        let (bn, an) = *self.anchors.last().unwrap();
        bn + (self.a_end - an).max(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn info(fps: f64, duration: f64) -> VideoInfo {
        VideoInfo { width: 64, height: 36, aspect: 64.0 / 36.0, duration, fps, codec: String::new(), first_pts: 0.0, has_audio: false }
    }

    fn beat(id: &str, a: [i64; 2], b: Option<[i64; 2]>) -> Beat {
        Beat { a: Some(a), b, ..Beat::new(id) }
    }

    #[test]
    fn imports_the_events_format() {
        let v = json!({ "video": "x.mp4", "fps": 30, "marks": [
            { "id": "E0", "t_s": [0, 8], "kind": "loading", "anchor": "black" },
            { "id": "E1", "frames": [240, 479], "text": "cutscene" },
            { "id": 7, "t_s": 12.5 }
        ]});
        let got = parse_import(&v).unwrap();
        assert_eq!(got.len(), 3);
        assert_eq!(got[0].beat.text, "black");
        assert_eq!(got[0].beat.kind, "loading");
        assert_eq!(got[0].time, Some([0.0, 8.0]));
        assert_eq!(got[1].beat.a, Some([240, 479]));
        assert_eq!(got[1].time, None);
        assert_eq!(got[2].beat.id, "7");
        assert_eq!(got[2].time, Some([12.5, 12.5]));
        assert!(parse_import(&json!([{ "id": "E0" }])).is_err());
        assert!(parse_import(&json!([{ "id": "E0", "t_s": 1 }, { "id": "e0", "t_s": 2 }])).is_err());
    }

    #[test]
    fn seconds_become_frames_of_the_video() {
        let v = info(30.0, 283.0);
        assert_eq!(frames_of(&v, [8.0, 16.0]), [240, 479]);
        assert_eq!(frames_of(&v, [280.0, 283.0]), [8400, 8489]);
        assert_eq!(frames_of(&v, [12.5, 12.5]), [375, 375]);
        let v = info(24.0, 10.0);
        assert_eq!(frames_of(&v, [1.0, 2.0]), [24, 47]);
    }

    #[test]
    fn reimport_keeps_the_checks() {
        let mut list = vec![Beat { b: Some([10, 20]), state: Check::Ok, note: "seen".into(), ..beat("E1", [0, 5], None) }, beat("X", [9, 9], None)];
        let new = vec![beat("E0", [0, 1], None), Beat { text: "new text".into(), ..beat("e1", [2, 6], None) }];
        let m = merge(&mut list, new, false);
        assert_eq!(m, Merged { added: 1, updated: 1, removed: 0 });
        let ids: Vec<&str> = list.iter().map(|b| b.id.as_str()).collect();
        assert_eq!(ids, ["E0", "E1", "X"]);
        assert_eq!(list[1].a, Some([2, 6]));
        assert_eq!(list[1].b, Some([10, 20]));
        assert_eq!(list[1].state, Check::Ok);
        assert_eq!(list[1].text, "new text");
        let m = merge(&mut list, vec![beat("E9", [1, 2], None)], true);
        assert_eq!(m, Merged { added: 1, updated: 0, removed: 3 });
        assert_eq!(list.len(), 1);
    }

    #[test]
    fn a_lost_beat_is_looked_for_between_its_neighbours() {
        let list = vec![beat("E0", [0, 9], Some([0, 14])), beat("E1", [10, 19], None), beat("E2", [20, 29], Some([40, 50])), beat("E3", [30, 39], None)];
        assert_eq!(expected(&list, 1, 1, 100), [15, 39]);
        assert_eq!(expected(&list, 3, 1, 100), [51, 100]);
        assert_eq!(expected(&list, 0, 1, 100), [0, 39]);
    }

    #[test]
    fn a_follows_b_beat_by_beat() {
        // One frame a second, to read the times as frames.
        let (a, b) = (info(1.0, 100.0), info(1.0, 200.0));
        // E1 at 10 on A, 30 on B; E2 at 20 on A, 35 on B (B's stretch is shorter); E3 at 40 on A, 70 on B.
        let list = vec![beat("E1", [10, 12], Some([30, 33])), beat("E2", [20, 22], Some([35, 36])), beat("E3", [40, 41], Some([70, 71]))];
        let s = Sync::new(&list, &a, &b, (0.0, 100.0), 0.0).unwrap();
        // Before the first beat A plays from its start, then waits on the frame before E1.
        assert_eq!(s.a_at(5.0), (5.0, false));
        assert_eq!(s.a_at(25.0), (9.5, true));
        // Every beat starts together.
        assert_eq!(s.a_at(30.0), (10.0, false));
        assert_eq!(s.a_at(35.0), (20.0, false));
        assert_eq!(s.a_at(70.0), (40.0, false));
        // A's stretch E2..E3 is 20 s, B's 35 s: A waits before E3.
        assert_eq!(s.a_at(60.0), (39.5, true));
        // After the last beat A plays on to its end, past B's end too.
        assert_eq!(s.a_at(100.0), (70.0, false));
        assert!(s.a_at(130.0).1);
        assert_eq!(s.b_end(), 130.0);
        // Back: where B is when A shows a time; A's skipped stretch (E1..E2 is 10 s on A, 5 on B)
        // goes to E2's start on B.
        assert_eq!(s.b_at(11.0), 31.0);
        assert_eq!(s.b_at(18.0), 35.0);
        assert_eq!(s.b_at(25.0), 40.0);
        assert_eq!(s.b_at(3.0), 3.0);
    }

    #[test]
    fn no_sync_without_a_beat_on_both() {
        let (a, b) = (info(30.0, 10.0), info(30.0, 10.0));
        assert!(Sync::new(&[beat("E1", [1, 2], None)], &a, &b, (0.0, 10.0), 0.0).is_none());
    }
}
