//! Comparing beat by beat: a timeline cut from the beats (see `crate::beats`), so that a diff
//! between A and B is shown where it is, whatever the timing of B.
//!
//! The timeline is a row of pieces: each beat, and (when the gaps are kept) each stretch
//! between two beats. Both videos start each piece together. A, the reference, always plays at
//! its own pace; B plays its range of the piece faster or slower so that it takes as long as
//! A's, within a cap (4× by default). When B can not keep up, the piece is longer and A stands
//! on its last frame ("waits"); when B's range is too short to slow down (a beat B skipped), B
//! plays at 1× and waits, or, for a beat not found on B, stands on the frame where it should
//! be.

use serde::{Deserialize, Serialize};

use crate::beats::{self, Beat, Check};
use crate::decoder::VideoInfo;

/// What the comparison does with the stretches between beats.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Gaps {
    /// B's stretch takes as long as A's (faster or slower, within the cap).
    #[default]
    Fit,
    /// Left out: beat after beat.
    Cut,
    /// Both at their own pace; the shorter one waits.
    Keep,
}

impl Gaps {
    pub const ALL: [Gaps; 3] = [Gaps::Fit, Gaps::Cut, Gaps::Keep];

    pub fn name(self) -> &'static str {
        match self {
            Gaps::Fit => "fit",
            Gaps::Cut => "cut",
            Gaps::Keep => "keep",
        }
    }

    pub fn parse(s: &str) -> Option<Gaps> {
        Gaps::ALL.into_iter().find(|g| g.name().eq_ignore_ascii_case(s.trim()))
    }
}

pub const CAPS: [f64; 3] = [2.0, 4.0, 8.0];
/// How much of A and B a beat shown on its own has around it, in seconds.
pub const ROLL: f64 = 1.0;

fn four() -> f64 {
    4.0
}

fn is_four(x: &f64) -> bool {
    *x == 4.0
}

/// The comparison as the user set it, kept in the project.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub on: bool,
    #[serde(default, skip_serializing_if = "is_default")]
    pub gaps: Gaps,
    /// The most B is sped up, and (one over it) slowed down.
    #[serde(default = "four", skip_serializing_if = "is_four")]
    pub cap: f64,
    /// Only the beats lost or broken, each with the beats around it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub problems: bool,
    /// Only these beats (ids); empty: all.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub beats: Vec<String>,
    /// One beat, over and over, with a second of each video around it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solo: Option<String>,
}

fn is_default<T: Default + PartialEq>(x: &T) -> bool {
    *x == T::default()
}

impl Default for Settings {
    fn default() -> Self {
        Self { on: false, gaps: Gaps::Fit, cap: 4.0, problems: false, beats: Vec::new(), solo: None }
    }
}

impl Settings {
    pub fn is_off(&self) -> bool {
        *self == Settings::default()
    }
}

/// One piece of the timeline.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    /// Where it starts on the timeline, and how long it lasts.
    pub t0: f64,
    pub dur: f64,
    /// The media times it shows of A and of B: from, to (the end of the last frame).
    pub range: [[f64; 2]; 2],
    /// How fast each video plays it (0: stands still).
    pub speed: [f64; 2],
    /// The beat (its index in the list); None for a stretch between beats.
    pub beat: Option<usize>,
    /// B's range is where the beat should be: it is not found on B.
    pub expected: bool,
}

impl Piece {
    fn len(&self, slot: usize) -> f64 {
        (self.range[slot][1] - self.range[slot][0]).max(0.0)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cut {
    pub pieces: Vec<Piece>,
    /// Each video's trim, and the length of a frame of it.
    trim: [[f64; 2]; 2],
    frame: [f64; 2],
    /// Only problems were asked for, but no beat is lost or broken: all are shown.
    pub no_problems: bool,
}

/// Which beats the comparison shows: positions in `list`, in A's order; and whether only
/// problems were asked for but there are none (then it shows them all).
fn chosen(list: &[Beat], order: &[usize], s: &Settings) -> (Vec<usize>, bool) {
    let keep = |i: usize| -> bool {
        if let Some(id) = &s.solo {
            return list[i].is(id);
        }
        if !s.beats.is_empty() {
            return s.beats.iter().any(|id| list[i].is(id));
        }
        true
    };
    let mut out: Vec<usize> = (0..order.len()).filter(|&k| keep(order[k])).collect();
    if s.problems && s.solo.is_none() {
        let bad = |k: usize| matches!(list[order[k]].state, Check::Lost | Check::Broken);
        let only: Vec<usize> = out.iter().copied().filter(|&k| bad(k) || (k > 0 && bad(k - 1)) || order.get(k + 1).is_some_and(|_| bad(k + 1))).collect();
        if only.is_empty() {
            return (out, true);
        }
        out = only;
    }
    (out, false)
}

impl Cut {
    /// None while no beat with frames on A is chosen.
    pub fn new(list: &[Beat], info: [&VideoInfo; 2], trim: [[f64; 2]; 2], s: &Settings) -> Option<Cut> {
        let mut order: Vec<usize> = (0..list.len()).filter(|&i| list[i].a.is_some()).collect();
        order.sort_by_key(|&i| list[i].a.map(|r| r[0]));
        let (chosen, no_problems) = chosen(list, &order, s);
        if chosen.is_empty() {
            return None;
        }
        let cap = s.cap.max(1.0);
        let frame = [info[0].frame_dur(), info[1].frame_dur()];
        let clamp = |slot: usize, t: f64| t.clamp(trim[slot][0], trim[slot][1].max(trim[slot][0]));
        let span = |slot: usize, r: [i64; 2]| {
            let i = info[slot];
            [clamp(slot, i.frame_time(r[0])), clamp(slot, i.frame_time(r[1]) + i.frame_dur())]
        };
        // Each chosen beat's range on A, on B, and whether B's is where it should be.
        let ranges = |k: usize| -> ([[f64; 2]; 2], bool) {
            let i = order[k];
            let b = &list[i];
            let a = span(0, b.a.unwrap_or_default());
            match b.b {
                Some(r) => ([a, span(1, r)], false),
                None => ([a, span(1, beats::expected(list, i, 1, info[1].last_frame()))], true),
            }
        };
        let mut cut = Cut { pieces: Vec::new(), trim, frame, no_problems };
        let between = |r0: [[f64; 2]; 2], r1: [[f64; 2]; 2]| [[r0[0][1], r1[0][0].max(r0[0][1])], [r0[1][1], r1[1][0].max(r0[1][1])]];
        let first = chosen[0];
        let last = *chosen.last().unwrap();
        let roll = s.solo.is_some();
        let gaps = if roll { Gaps::Keep } else { s.gaps };
        let starts = [trim[0][0], trim[1][0]];
        let ends = [trim[0][1], trim[1][1]];
        if roll {
            let (r, _) = ranges(first);
            let from = [clamp(0, r[0][0] - ROLL), clamp(1, r[1][0] - ROLL)];
            cut.push([[from[0], r[0][0]], [from[1], r[1][0]]], None, false, gaps, cap);
        } else if gaps != Gaps::Cut && first == 0 {
            let (r, _) = ranges(first);
            cut.push([[starts[0], r[0][0].max(starts[0])], [starts[1], r[1][0].max(starts[1])]], None, false, gaps, cap);
        }
        for (n, &k) in chosen.iter().enumerate() {
            let (r, expected) = ranges(k);
            cut.push(r, Some(order[k]), expected, gaps, cap);
            match chosen.get(n + 1) {
                Some(&next) if next == k + 1 && gaps != Gaps::Cut => {
                    let (r1, _) = ranges(next);
                    cut.push(between(r, r1), None, false, gaps, cap);
                }
                None if roll => {
                    let to = [clamp(0, r[0][1] + ROLL), clamp(1, r[1][1] + ROLL)];
                    cut.push([[r[0][1], to[0]], [r[1][1], to[1]]], None, false, gaps, cap);
                }
                None if gaps != Gaps::Cut && last == order.len() - 1 => {
                    cut.push([[r[0][1], ends[0].max(r[0][1])], [r[1][1], ends[1].max(r[1][1])]], None, false, gaps, cap);
                }
                _ => {}
            }
        }
        (!cut.pieces.is_empty()).then_some(cut)
    }

    /// Adds a piece after the others, timed as told above.
    fn push(&mut self, range: [[f64; 2]; 2], beat: Option<usize>, expected: bool, gaps: Gaps, cap: f64) {
        let len = range.map(|r| (r[1] - r[0]).max(0.0));
        let (dur, speed) = if beat.is_none() && gaps == Gaps::Keep {
            (len[0].max(len[1]), [1.0, 1.0])
        } else if len[0] < 1e-9 {
            (len[1] / cap, [1.0, cap])
        } else {
            let dur = len[0].max(len[1] / cap);
            let s = len[1] / dur;
            let b = if s >= 1.0 / cap - 1e-9 {
                s
            } else if expected {
                0.0
            } else {
                1.0
            };
            (dur, [1.0, b])
        };
        if dur < 1e-6 {
            return;
        }
        let t0 = self.total();
        self.pieces.push(Piece { t0, dur, range, speed, beat, expected });
    }

    pub fn total(&self) -> f64 {
        self.pieces.last().map_or(0.0, |p| p.t0 + p.dur)
    }

    /// The piece at timeline time `t` (the last one past the end).
    pub fn at(&self, t: f64) -> usize {
        self.pieces.partition_point(|p| p.t0 <= t).saturating_sub(1)
    }

    /// The media time of video `slot` at timeline time `t`, and whether it stands still there.
    pub fn media(&self, slot: usize, t: f64) -> (f64, bool) {
        let p = &self.pieces[self.at(t)];
        let r = p.range[slot];
        let half = self.frame[slot] * 0.5;
        let keep = |m: f64| m.clamp(self.trim[slot][0], (self.trim[slot][1] - 0.0005).max(self.trim[slot][0]));
        if p.speed[slot] <= 0.0 {
            return (keep(r[0]), true);
        }
        let m = r[0] + (t - p.t0).max(0.0) * p.speed[slot];
        let hold = r[1] - half;
        if m >= hold || t >= self.total() {
            (keep(hold), true)
        } else {
            (keep(m), false)
        }
    }

    /// The timeline time at which video `slot` shows media time `m`: the first piece showing
    /// it, else the start of the next piece, else the end.
    pub fn t_of(&self, slot: usize, m: f64) -> f64 {
        for p in &self.pieces {
            let r = p.range[slot];
            if m >= r[0] && m < r[1] && p.speed[slot] > 0.0 {
                return p.t0 + ((m - r[0]) / p.speed[slot]).min(p.dur);
            }
        }
        self.pieces.iter().find(|p| p.range[slot][0] >= m).map_or(self.total(), |p| p.t0)
    }

    /// Whether video `slot` waits in piece `i`: it played its range, the other one has not.
    pub fn waits(&self, slot: usize, t: f64) -> bool {
        let p = &self.pieces[self.at(t)];
        t < self.total() && p.speed[slot] > 0.0 && self.media(slot, t).1 && p.len(slot) / p.speed[slot] < p.dur - 1e-6
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One frame a second, to read times as frames.
    fn info(duration: f64) -> VideoInfo {
        VideoInfo { width: 64, height: 36, aspect: 64.0 / 36.0, duration, fps: 1.0, codec: String::new(), first_pts: 0.0, has_audio: false }
    }

    fn beat(id: &str, a: [i64; 2], b: Option<[i64; 2]>) -> Beat {
        Beat { a: Some(a), b, ..Beat::new(id) }
    }

    fn cut(list: &[Beat], s: &Settings) -> Cut {
        let (a, b) = (info(100.0), info(200.0));
        Cut::new(list, [&a, &b], [[0.0, 100.0], [0.0, 200.0]], s).unwrap()
    }

    #[test]
    fn b_fits_a_beat_by_beat_and_gap_by_gap() {
        // E1: 10 s on A, 20 s on B (B at 2×); the gap 20..40 on A, 40..120 on B (80 s: B at
        // the cap, 4×, A waits); E2: 10 s on both.
        let list = vec![beat("E1", [10, 19], Some([20, 39])), beat("E2", [40, 49], Some([120, 129]))];
        let c = cut(&list, &Settings::default());
        let p: Vec<(f64, f64, [f64; 2])> = c.pieces.iter().map(|p| (p.t0, p.dur, p.speed)).collect();
        // Head: A 0..10, B 0..20 (B 2×); E1; gap: A 20 s, B 80 s; E2; tail: A 50 s, B 70 s.
        assert_eq!(p[0], (0.0, 10.0, [1.0, 2.0]));
        assert_eq!(p[1], (10.0, 10.0, [1.0, 2.0]));
        assert_eq!(p[2], (20.0, 20.0, [1.0, 4.0]));
        assert_eq!(p[3], (40.0, 10.0, [1.0, 1.0]));
        assert_eq!(p[4].1, 50.0);
        // Every beat starts together.
        assert_eq!(c.media(0, 10.0).0, 10.0);
        assert_eq!(c.media(1, 10.0).0, 20.0);
        assert_eq!(c.media(0, 40.0).0, 40.0);
        assert_eq!(c.media(1, 40.0).0, 120.0);
        assert_eq!(c.media(1, 15.0), (30.0, false));
        assert_eq!(c.t_of(1, 30.0), 15.0);
        assert_eq!(c.t_of(0, 45.0), 45.0);
    }

    #[test]
    fn when_b_is_too_long_a_waits() {
        // E1: 10 s on A, 80 s on B: 4× gives 20 s, A waits on its last frame from 10 s on.
        let list = vec![beat("E1", [10, 19], Some([20, 99]))];
        let c = cut(&list, &Settings { gaps: Gaps::Cut, ..Settings::default() });
        assert_eq!(c.pieces.len(), 1);
        assert_eq!((c.pieces[0].dur, c.pieces[0].speed), (20.0, [1.0, 4.0]));
        assert_eq!(c.media(0, 5.0), (15.0, false));
        assert_eq!(c.media(0, 15.0), (19.5, true));
        assert!(c.waits(0, 15.0));
        assert!(!c.waits(1, 15.0));
    }

    #[test]
    fn a_beat_not_on_b_stands_where_it_should_be() {
        // E2 not found: expected between E1 and E3 on B, 30..31 (2 s) against 20 s on A:
        // too short to slow down, B stands on frame 30.
        let list = vec![beat("E1", [0, 9], Some([20, 29])), Beat { state: Check::Lost, ..beat("E2", [10, 29], None) }, beat("E3", [30, 39], Some([32, 41]))];
        let c = cut(&list, &Settings { gaps: Gaps::Cut, ..Settings::default() });
        let p = &c.pieces[1];
        assert_eq!((p.beat, p.expected, p.speed), (Some(1), true, [1.0, 0.0]));
        assert_eq!(c.media(1, 15.0), (30.0, true));
        // Long enough: slowed down to A's length (8 s on B against 20 on A, 0.4×).
        let list = vec![beat("E1", [0, 9], Some([20, 29])), beat("E2", [10, 29], None), beat("E3", [30, 39], Some([38, 47]))];
        let c = cut(&list, &Settings { gaps: Gaps::Cut, ..Settings::default() });
        assert_eq!(c.pieces[1].speed, [1.0, 0.4]);
    }

    #[test]
    fn a_beat_b_skipped_plays_and_waits() {
        // Found on B but 1 s long against 20 s on A: B plays it at 1× and waits.
        let list = vec![beat("E1", [0, 19], Some([5, 5]))];
        let c = cut(&list, &Settings { gaps: Gaps::Cut, ..Settings::default() });
        assert_eq!(c.pieces[0].speed, [1.0, 1.0]);
        assert!(c.waits(1, 10.0));
    }

    #[test]
    fn kept_gaps_play_at_their_pace() {
        let list = vec![beat("E1", [10, 19], Some([10, 19])), beat("E2", [30, 39], Some([60, 69]))];
        let c = cut(&list, &Settings { gaps: Gaps::Keep, ..Settings::default() });
        let g = &c.pieces[2];
        assert_eq!((g.dur, g.speed), (40.0, [1.0, 1.0]));
        assert!(c.waits(0, g.t0 + 30.0));
    }

    #[test]
    fn problems_keep_their_neighbours() {
        let mut list: Vec<Beat> = (0..6).map(|i| beat(&format!("E{i}"), [i * 10, i * 10 + 9], Some([i * 10, i * 10 + 9]))).collect();
        list[3].state = Check::Broken;
        let c = cut(&list, &Settings { problems: true, ..Settings::default() });
        let shown: Vec<usize> = c.pieces.iter().filter_map(|p| p.beat).collect();
        assert_eq!(shown, vec![2, 3, 4]);
        // No head or tail: the first and last beats are not shown.
        assert_eq!(c.pieces.first().unwrap().beat, Some(2));
        assert_eq!(c.pieces.last().unwrap().beat, Some(4));
        assert!(!c.no_problems);
        // None lost or broken: all of them, and it says so.
        list[3].state = Check::Ok;
        let c = cut(&list, &Settings { problems: true, ..Settings::default() });
        assert!(c.no_problems);
        assert_eq!(c.pieces.iter().filter(|p| p.beat.is_some()).count(), 6);
    }

    #[test]
    fn a_beat_on_its_own_has_a_second_around_it() {
        let list = vec![beat("E1", [10, 19], Some([30, 39])), beat("E2", [40, 49], Some([60, 69]))];
        let c = cut(&list, &Settings { solo: Some("e2".into()), ..Settings::default() });
        assert_eq!(c.pieces.len(), 3);
        assert_eq!(c.pieces[0].range, [[39.0, 40.0], [59.0, 60.0]]);
        assert_eq!(c.pieces[1].beat, Some(1));
        assert_eq!(c.pieces[2].range, [[50.0, 51.0], [70.0, 71.0]]);
        assert_eq!(c.total(), 12.0);
    }

    #[test]
    fn settings_round_trip() {
        let s = Settings { on: true, gaps: Gaps::Cut, problems: true, ..Settings::default() };
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(v, serde_json::json!({ "on": true, "gaps": "cut", "problems": true }));
        assert_eq!(serde_json::from_value::<Settings>(v).unwrap(), s);
        assert!(Settings::default().is_off());
    }
}
