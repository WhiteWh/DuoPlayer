//! A 3D basis with a box, put on a point of a frame to show how something should be turned there.
//!
//! Its axes are kept in the camera's space, as seen on the picture: right, up, towards the
//! viewer. Lengths are in heights of the video, so it looks the same at any size. The real lens
//! is not known: the perspective is a mild one around the basis' own origin, there to tell near
//! from far.

use serde::{Deserialize, Serialize};

use crate::layers::{Part, Path};

pub type V3 = [f32; 3];

/// X red, Y green, Z blue.
pub const COLORS: [[u8; 4]; 3] = [[0xFF, 0x3B, 0x44, 0xFF], [0x5F, 0xD0, 0x2B, 0xFF], [0x3D, 0x8B, 0xFF, 0xFF]];
pub const NAMES: [&str; 3] = ["X", "Y", "Z"];
/// How far the viewer is.
const CAMERA: f32 = 1.8;
/// How far an axis sticks out of the box.
const ARROW: f32 = 0.038;
/// Half the side of a new box.
const HALF: f32 = 0.07;
/// The thinnest and the longest the box gets.
const BOX_MIN: f32 = 0.01;
const BOX_MAX: f32 = 1.5;

/// Whose axes they are: which of them is forward, right and up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum System {
    #[default]
    Unreal,
    Unity,
    Blender,
    Maya,
}

impl System {
    pub const ALL: [System; 4] = [System::Unreal, System::Unity, System::Blender, System::Maya];

    pub fn name(self) -> &'static str {
        match self {
            System::Unreal => "Unreal",
            System::Unity => "Unity",
            System::Blender => "Blender",
            System::Maya => "Maya",
        }
    }

    /// What X, Y and Z are: right (0), up (1) or forward (2), or the opposite (-1.0).
    fn map(self) -> [(usize, f32); 3] {
        match self {
            System::Unreal => [(2, 1.0), (0, 1.0), (1, 1.0)],
            System::Unity => [(0, 1.0), (1, 1.0), (2, 1.0)],
            System::Blender => [(0, 1.0), (2, 1.0), (1, 1.0)],
            System::Maya => [(0, 1.0), (1, 1.0), (2, -1.0)],
        }
    }

    /// Left-handed: Unreal and Unity.
    pub fn is_left(self) -> bool {
        matches!(self, System::Unreal | System::Unity)
    }

    /// What X, Y and Z are, in `words` (right, left, up, down, forward, back; separated by tabs).
    pub fn directions(self, words: &str) -> [&str; 3] {
        self.map().map(|(k, sign)| words.split('\t').nth(k * 2 + (sign < 0.0) as usize).unwrap_or(""))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Basis {
    /// The origin, 0..1 of the frame.
    pub at: [f32; 2],
    /// X, Y and Z, each of length one: right, up, towards the viewer.
    pub axes: [V3; 3],
    /// Where the box starts and ends along each axis, from the origin.
    pub min: V3,
    pub max: V3,
    #[serde(default)]
    pub system: System,
}

fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn unit(a: V3) -> V3 {
    let l = dot(a, a).sqrt();
    if l > 1e-6 { a.map(|v| v / l) } else { [0.0, 0.0, 1.0] }
}

fn add(a: V3, b: V3, k: f32) -> V3 {
    [a[0] + b[0] * k, a[1] + b[1] * k, a[2] + b[2] * k]
}

/// Two directions square to `a` and to each other, the second a quarter turn after the first.
pub fn around(a: V3) -> (V3, V3) {
    let helper = if a[1].abs() < 0.8 { [0.0, 1.0, 0.0] } else { [1.0, 0.0, 0.0] };
    let b = unit(cross(helper, a));
    (b, cross(a, b))
}

impl Basis {
    /// Something that looks to the right and a little at the viewer, seen from a little above.
    pub fn new(at: [f32; 2], system: System) -> Self {
        let axes = [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]];
        let mut b = Self { at, axes, min: [-HALF; 3], max: [HALF; 3], system: System::Unreal };
        b.rotate([0.0, 1.0, 0.0], -0.65);
        b.rotate([1.0, 0.0, 0.0], 0.42);
        b.convert(system);
        b
    }

    pub fn is_left(&self) -> bool {
        dot(self.axes[0], cross(self.axes[1], self.axes[2])) < 0.0
    }

    /// The same pose with the axes of another program: its forward stays forward, the box where
    /// it was.
    pub fn convert(&mut self, to: System) {
        let old = *self;
        for (i, (k, sign)) in to.map().into_iter().enumerate() {
            // The old axis along the same line, and whether it goes the same way.
            let Some((j, was)) = old.system.map().into_iter().enumerate().find_map(|(j, m)| (m.0 == k).then_some((j, m.1))) else { continue };
            let same = was == sign;
            self.axes[i] = if same { old.axes[j] } else { old.axes[j].map(|v| -v) };
            (self.min[i], self.max[i]) = if same { (old.min[j], old.max[j]) } else { (-old.max[j], -old.min[j]) };
        }
        self.system = to;
    }

    /// Turns it by `angle` around `about` (length one, in the camera's space): counter-clockwise
    /// when `about` looks at the viewer.
    pub fn rotate(&mut self, about: V3, angle: f32) {
        let left = self.is_left();
        let (s, c) = angle.sin_cos();
        let turn = |v: V3| add(add(v.map(|x| x * c), cross(about, v), s), about, dot(about, v) * (1.0 - c));
        let x = unit(turn(self.axes[0]));
        let y = turn(self.axes[1]);
        // Square again: many small turns add up errors.
        let y = unit(add(y, x, -dot(x, y)));
        let z = cross(x, y);
        self.axes = [x, y, if left { z.map(|v| -v) } else { z }];
    }

    /// Turns it the shortest way so that axis `i` looks along `to`.
    pub fn aim(&mut self, i: usize, to: V3) {
        let from = self.axes[i];
        let about = cross(from, to);
        let s = dot(about, about).sqrt();
        if s > 1e-6 {
            self.rotate(about.map(|v| v / s), s.atan2(dot(from, to)));
        }
    }

    /// The direction in which the tip of axis `i` is at `p` (pixels from the origin, y down) on a
    /// video `h` pixels tall; on the viewer's side of the picture when `near`.
    pub fn tip_at(&self, i: usize, p: [f32; 2], h: f32, near: bool) -> V3 {
        let len = self.arrow(i);
        let (x, y) = (p[0] / (len * h), -p[1] / (len * h));
        let mut t = 0.0;
        let mut out = [1.0, 0.0, 0.0];
        for _ in 0..6 {
            let k = (CAMERA - len * t) / CAMERA;
            let (x, y) = (x * k, y * k);
            let r2 = x * x + y * y;
            t = if r2 < 1.0 { (1.0 - r2).sqrt() * if near { 1.0 } else { -1.0 } } else { 0.0 };
            out = unit([x, y, t]);
        }
        out
    }

    /// Moves the side of the box along axis `i` (its end when `max`) by `d`; the opposite side as
    /// well when `both`.
    pub fn stretch(&mut self, i: usize, max: bool, d: f32, both: bool) {
        let d = if max { d } else { -d };
        // Outwards by `d`.
        if max || both {
            self.max[i] = (self.max[i] + d).clamp(-BOX_MAX, BOX_MAX);
        }
        if !max || both {
            self.min[i] = (self.min[i] - d).clamp(-BOX_MAX, BOX_MAX);
        }
        if self.max[i] - self.min[i] < BOX_MIN {
            if both {
                let c = (self.max[i] + self.min[i]) / 2.0;
                (self.min[i], self.max[i]) = (c - BOX_MIN / 2.0, c + BOX_MIN / 2.0);
            } else if max {
                self.max[i] = self.min[i] + BOX_MIN;
            } else {
                self.min[i] = self.max[i] - BOX_MIN;
            }
        }
    }

    /// Puts the origin in the middle of the box, which stays where it is seen on a video drawn
    /// `size` pixels.
    pub fn center(&mut self, size: [f32; 2]) {
        let mid: V3 = std::array::from_fn(|i| (self.min[i] + self.max[i]) / 2.0);
        if mid.iter().all(|v| v.abs() < 1e-6) {
            return;
        }
        let c = self.camera(mid);
        let at = self.flat(c, size);
        // The middle is now as far as the origin was: drawn larger when it was nearer.
        let k = CAMERA / (CAMERA - c[2]).max(0.35);
        for i in 0..3 {
            let half = ((self.max[i] - self.min[i]) / 2.0 * k).min(BOX_MAX);
            (self.min[i], self.max[i]) = (-half, half);
        }
        self.at = [at[0] / size[0], at[1] / size[1]];
    }

    /// How far the corners of the box are from the origin on the picture, at most, in pixels.
    pub fn reach(&self, size: [f32; 2]) -> f32 {
        let c = self.project([0.0; 3], size);
        let corners = [false, true].into_iter().flat_map(|max| self.side_corners(0, max, size));
        corners.map(|p| ((p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2)).sqrt()).fold(0.0, f32::max)
    }

    /// The box of the same shape, reaching `far` from the origin.
    pub fn resize(&mut self, far: f32) {
        let now = self.min.iter().chain(&self.max).fold(0.0f32, |a, v| a.max(v.abs())).max(BOX_MIN);
        let k = far.clamp(BOX_MIN, 1.0) / now;
        for i in 0..3 {
            self.min[i] *= k;
            self.max[i] = (self.max[i] * k).max(self.min[i] + BOX_MIN);
        }
    }

    /// How long axis `i` is drawn.
    pub fn arrow(&self, i: usize) -> f32 {
        self.max[i].max(0.0) + ARROW
    }

    /// A point given along X, Y and Z, in the camera's space from the origin.
    fn camera(&self, p: V3) -> V3 {
        let [x, y, z] = self.axes;
        add(add(x.map(|v| v * p[0]), y, p[1]), z, p[2])
    }

    /// A point of the camera's space from the origin, on a video drawn `size` pixels.
    fn flat(&self, c: V3, size: [f32; 2]) -> [f32; 2] {
        let k = CAMERA / (CAMERA - c[2]).max(0.35) * size[1];
        [self.at[0] * size[0] + c[0] * k, self.at[1] * size[1] - c[1] * k]
    }

    /// A point given along X, Y and Z, on a video drawn `size` pixels.
    pub fn project(&self, p: V3, size: [f32; 2]) -> [f32; 2] {
        self.flat(self.camera(p), size)
    }

    /// The tip of axis `i`.
    pub fn tip(&self, i: usize, size: [f32; 2]) -> [f32; 2] {
        let mut p = [0.0; 3];
        p[i] = self.arrow(i);
        self.project(p, size)
    }

    /// The middle of a side of the box.
    fn side(&self, i: usize, max: bool) -> V3 {
        let mut p: V3 = std::array::from_fn(|k| (self.min[k] + self.max[k]) / 2.0);
        p[i] = if max { self.max[i] } else { self.min[i] };
        p
    }

    pub fn side_at(&self, i: usize, max: bool, size: [f32; 2]) -> [f32; 2] {
        self.project(self.side(i, max), size)
    }

    /// Whether the viewer sees that side of the box from outside.
    pub fn side_seen(&self, i: usize, max: bool) -> bool {
        let out = if max { 1.0 } else { -1.0 };
        let eye = add([0.0, 0.0, CAMERA], self.camera(self.side(i, max)), -1.0);
        dot(self.axes[i], eye) * out > 0.0
    }

    /// The corners of that side, in order.
    fn side_corners(&self, i: usize, max: bool, size: [f32; 2]) -> Vec<[f32; 2]> {
        let (j, k) = ((i + 1) % 3, (i + 2) % 3);
        [(false, false), (true, false), (true, true), (false, true)]
            .iter()
            .map(|&(a, b)| {
                let mut p = [0.0; 3];
                p[i] = if max { self.max[i] } else { self.min[i] };
                p[j] = if a { self.max[j] } else { self.min[j] };
                p[k] = if b { self.max[k] } else { self.min[k] };
                self.project(p, size)
            })
            .collect()
    }

    /// The edges of the box: the axis each goes along, its ends, whether the viewer sees it.
    fn edges(&self, size: [f32; 2]) -> Vec<(usize, Vec<[f32; 2]>, bool)> {
        let mut out = Vec::with_capacity(12);
        for i in 0..3 {
            let (j, k) = ((i + 1) % 3, (i + 2) % 3);
            for (a, b) in [(false, false), (true, false), (true, true), (false, true)] {
                let mut p = [0.0; 3];
                p[j] = if a { self.max[j] } else { self.min[j] };
                p[k] = if b { self.max[k] } else { self.min[k] };
                let ends = [self.min[i], self.max[i]].map(|v| {
                    p[i] = v;
                    self.project(p, size)
                });
                out.push((i, ends.to_vec(), self.side_seen(j, a) || self.side_seen(k, b)));
            }
        }
        out
    }

    /// Its lines: the axes and the edges of the box.
    pub fn lines(&self, size: [f32; 2]) -> Vec<Path> {
        let axes = (0..3).map(|i| vec![self.project([0.0; 3], size), self.tip(i, size)]);
        axes.chain(self.edges(size).into_iter().map(|e| e.1)).map(|points| Path { points, closed: false }).collect()
    }

    /// Whether `p` (pixels) is on it: near a line, or on a side of the box.
    pub fn covers(&self, size: [f32; 2], p: [f32; 2], slack: f32) -> bool {
        let sides = (0..6).map(|n| self.side_corners(n / 2, n % 2 == 1, size));
        sides.into_iter().any(|c| crate::layers::inside(&c, p) > 0.0) || self.lines(size).iter().any(|l| l.near(p, slack))
    }

    /// How it is drawn on a video drawn `size` pixels, back to front; `w` is the line width.
    pub fn parts(&self, size: [f32; 2], w: f32) -> Vec<Part> {
        let h = size[1];
        let (axis_w, edge_w) = ((w * 0.34).max(1.4), (w * 0.3).max(1.2));
        // Arrowheads and letters grow with the line width picked, slower than it.
        let grow = (w / h * 90.0).sqrt().clamp(0.7, 1.8);
        let line = |points: Vec<[f32; 2]>| Path { points, closed: false };
        let faded = |i: usize, a: u8| [COLORS[i][0], COLORS[i][1], COLORS[i][2], a];
        let dark = [0, 0, 0, 120];
        let mut out: Vec<Part> = Vec::new();

        // The far edges of the box, then its near sides, slightly tinted: which corner is the
        // near one is seen at once.
        let edges = self.edges(size);
        for i in 0..3 {
            let far: Vec<Path> = edges.iter().filter(|e| e.0 == i && !e.2).map(|e| line(e.1.clone())).collect();
            out.push(Part::lines(far, faded(i, 110), (edge_w * 0.6).max(1.0)));
        }
        for n in 0..6 {
            let (i, max) = (n / 2, n % 2 == 1);
            if self.side_seen(i, max) {
                out.push(Part::filled(self.side_corners(i, max, size), faded(i, 46)));
            }
        }

        let mut axes: Vec<usize> = (0..3).collect();
        axes.sort_by(|&a, &b| (self.axes[a][2] * self.arrow(a)).total_cmp(&(self.axes[b][2] * self.arrow(b))));
        let (away, near): (Vec<usize>, Vec<usize>) = axes.into_iter().partition(|&i| self.axes[i][2] < 0.0);
        let arrow = |out: &mut Vec<Part>, i: usize| {
            let len = self.arrow(i);
            let r = (axis_w * 1.5 / h).max(0.0066 * grow);
            let base = len - (r * 2.8).min(len * 0.7);
            let along = |v: f32| {
                let mut p = [0.0; 3];
                p[i] = v;
                p
            };
            let shaft = vec![self.project([0.0; 3], size), self.project(along(base), size)];
            // The head is a cone: its outline, whichever way it looks.
            let (b, c) = around(self.axes[i]);
            let mut cone: Vec<[f32; 2]> = (0..20)
                .map(|n| {
                    let (s, k) = (n as f32 / 20.0 * std::f32::consts::TAU).sin_cos();
                    self.flat(add(add(self.camera(along(base)), b, k * r), c, s * r), size)
                })
                .collect();
            cone.push(self.tip(i, size));
            let cone = hull(cone);
            out.push(Part::lines(vec![line(shaft.clone()), Path { points: cone.clone(), closed: true }], dark, axis_w + 2.0));
            out.push(Part::lines(vec![line(shaft)], COLORS[i], axis_w));
            out.push(Part::filled(cone, COLORS[i]));
        };
        away.iter().for_each(|&i| arrow(&mut out, i));
        out.push(Part::lines(edges.iter().filter(|e| e.2).map(|e| line(e.1.clone())).collect(), dark, edge_w + 2.0));
        for i in 0..3 {
            out.push(Part::lines(edges.iter().filter(|e| e.0 == i && e.2).map(|e| line(e.1.clone())).collect(), COLORS[i], edge_w));
        }
        near.iter().for_each(|&i| arrow(&mut out, i));

        // The origin.
        let c = self.project([0.0; 3], size);
        out.push(Part::lines(vec![line(vec![c])], dark, axis_w * 2.2 + 3.0));
        out.push(Part::lines(vec![line(vec![c])], [255; 4], axis_w * 2.2));

        // The letters, past the tips.
        let s = (h * 0.0072 * grow).max(3.4);
        for i in away.into_iter().chain(near) {
            let tip = self.tip(i, size);
            let (dx, dy) = (tip[0] - c[0], tip[1] - c[1]);
            let l = (dx * dx + dy * dy).sqrt();
            // Beside the tip when the axis looks at the viewer.
            let (ux, uy) = if l > s { (dx / l, dy / l) } else { (0.7, -0.7) };
            let at = [tip[0] + ux * s * 2.2, tip[1] + uy * s * 2.2];
            let p = |x: f32, y: f32| [at[0] + x * s * 0.75, at[1] + y * s];
            let strokes = match i {
                0 => vec![line(vec![p(-1.0, -1.0), p(1.0, 1.0)]), line(vec![p(1.0, -1.0), p(-1.0, 1.0)])],
                1 => vec![line(vec![p(-1.0, -1.0), p(0.0, 0.0), p(1.0, -1.0)]), line(vec![p(0.0, 0.0), p(0.0, 1.0)])],
                _ => vec![line(vec![p(-1.0, -1.0), p(1.0, -1.0), p(-1.0, 1.0), p(1.0, 1.0)])],
            };
            let copy = strokes.iter().map(|q| line(q.points.clone())).collect();
            let lw = (s * 0.34).max(1.4);
            out.push(Part { letter: Some(at[0]), ..Part::lines(copy, [0, 0, 0, 190], lw + 2.4) });
            out.push(Part { letter: Some(at[0]), ..Part::lines(strokes, COLORS[i], lw) });
        }
        out
    }

    /// What each axis is in its program: "X forward, Y right, Z up"; `words` as `directions` takes.
    pub fn axis_names(&self, words: &str) -> String {
        let d = self.system.directions(words);
        (0..3).map(|i| format!("{} {}", NAMES[i], d[i])).collect::<Vec<_>>().join(", ")
    }

    /// Where each axis looks on the picture, in `words` (right, left, up, down, to the viewer,
    /// away; separated by tabs), the main direction first: "X right 0.80, down 0.24, ...".
    pub fn facing(&self, words: &str) -> String {
        let words: Vec<&str> = words.split('\t').collect();
        let one = |i: usize| {
            let mut c: Vec<(usize, f32)> = self.axes[i].iter().copied().enumerate().filter(|(_, v)| v.abs() >= 0.05).collect();
            c.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
            let c: Vec<String> = c.iter().map(|&(k, v)| format!("{} {:.2}", words.get(k * 2 + (v < 0.0) as usize).unwrap_or(&""), v.abs())).collect();
            format!("{} {}", NAMES[i], c.join(", "))
        };
        (0..3).map(one).collect::<Vec<_>>().join("; ")
    }
}

/// The convex outline of `pts`.
fn hull(mut pts: Vec<[f32; 2]>) -> Vec<[f32; 2]> {
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    pts.dedup();
    if pts.len() < 3 {
        return pts;
    }
    let turn = |o: [f32; 2], a: [f32; 2], b: [f32; 2]| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let half = |pts: &mut dyn Iterator<Item = [f32; 2]>| {
        let mut out: Vec<[f32; 2]> = Vec::new();
        for p in pts {
            while out.len() >= 2 && turn(out[out.len() - 2], out[out.len() - 1], p) <= 0.0 {
                out.pop();
            }
            out.push(p);
        }
        out.pop();
        out
    };
    let mut out = half(&mut pts.iter().copied());
    out.extend(half(&mut pts.iter().rev().copied()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(b: &Basis) -> bool {
        (0..3).all(|i| (dot(b.axes[i], b.axes[i]) - 1.0).abs() < 1e-4 && dot(b.axes[i], b.axes[(i + 1) % 3]).abs() < 1e-4)
    }

    #[test]
    fn stays_square_and_keeps_its_hand() {
        for system in System::ALL {
            let left = system.is_left();
            let mut b = Basis::new([0.5, 0.5], system);
            assert_eq!(b.is_left(), left, "{system:?}");
            for n in 0..2000 {
                b.rotate(b.axes[n % 3], 0.037);
                b.rotate([0.6, 0.0, 0.8], -0.021);
            }
            assert!(square(&b) && b.is_left() == left, "{b:?}");
            // Around its own axis, that axis stays.
            let z = b.axes[2];
            b.rotate(z, 1.0);
            assert!(dot(z, b.axes[2]) > 0.9999);
        }
    }

    #[test]
    fn every_program_has_its_axes_for_the_same_pose() {
        let mut unreal = Basis::new([0.5, 0.5], System::Unreal);
        assert!(unreal.axes[2][1] > 0.8, "Z is not up");
        assert!(unreal.axes[0][0] > 0.5 && unreal.axes[0][2] > 0.0, "X is not to the right and near");
        // A long box forward.
        unreal.max[0] = 0.4;
        let [forward, right, up] = unreal.axes;
        let as_ = |s: System| {
            let mut b = unreal;
            b.convert(s);
            assert_eq!((b.system, b.is_left()), (s, s.is_left()), "{s:?}");
            b
        };
        assert_eq!(as_(System::Unity).axes, [right, up, forward]);
        assert_eq!(as_(System::Unity).max, [HALF, HALF, 0.4]);
        assert_eq!(as_(System::Blender).axes, [right, forward, up]);
        assert_eq!(as_(System::Maya).axes, [right, up, forward.map(|v| -v)]);
        assert_eq!((as_(System::Maya).min[2], as_(System::Maya).max[2]), (-0.4, HALF));
        // And back.
        let mut back = as_(System::Maya);
        back.convert(System::Unreal);
        assert_eq!(back, unreal);
        let words = "right\tleft\tup\tdown\tforward\tback";
        assert_eq!(System::Unreal.directions(words), ["forward", "right", "up"]);
        assert_eq!(System::Maya.directions(words), ["right", "up", "back"]);
    }

    #[test]
    fn the_tip_goes_where_it_is_pulled() {
        let size = [1600.0, 900.0];
        let mut b = Basis::new([0.5, 0.5], System::Unreal);
        for (i, p) in [(0, [60.0, -40.0]), (1, [-30.0, 70.0]), (2, [10.0, -90.0])] {
            let to = b.tip_at(i, p, size[1], b.axes[i][2] >= 0.0);
            b.aim(i, to);
            let tip = b.tip(i, size);
            assert!((tip[0] - 800.0 - p[0]).abs() < 1.5 && (tip[1] - 450.0 - p[1]).abs() < 1.5, "{i}: {tip:?}");
            assert!(square(&b) && b.is_left());
        }
        // Past its reach it lies in the plane of the picture.
        let to = b.tip_at(0, [5000.0, 0.0], size[1], true);
        assert!(to[0] > 0.999 && to[2].abs() < 0.01, "{to:?}");
    }

    #[test]
    fn the_box_moves_one_side_or_both() {
        let mut b = Basis::new([0.5, 0.5], System::Unreal);
        b.stretch(0, true, 0.1, false);
        assert!((b.max[0] - 0.17).abs() < 1e-5 && b.min[0] == -HALF);
        b.stretch(1, false, -0.1, true);
        assert!((b.max[1] - 0.17).abs() < 1e-5 && (b.min[1] + 0.17).abs() < 1e-5);
        // The origin goes to the middle, the box stays in its place on the picture.
        let size = [1600.0, 900.0];
        let mut c = b;
        c.stretch(0, true, 0.2, false);
        let was: Vec<_> = (0..6).map(|n| c.side_at(n / 2, n % 2 == 1, size)).collect();
        c.center(size);
        assert!((0..3).all(|i| c.min[i] == -c.max[i]) && c.at != b.at);
        for (n, p) in was.iter().enumerate() {
            let q = c.side_at(n / 2, n % 2 == 1, size);
            assert!((p[0] - q[0]).abs() < 9.0 && (p[1] - q[1]).abs() < 9.0, "side {n}: {p:?} {q:?}");
        }
        let again = c;
        c.center(size);
        assert_eq!(c, again);
        // Never inside out.
        b.stretch(2, true, -5.0, false);
        assert!(b.max[2] > b.min[2]);
        // Three sides of a box are seen from a corner.
        let b = Basis::new([0.5, 0.5], System::Unreal);
        assert_eq!((0..6).filter(|n| b.side_seen(n / 2, n % 2 == 1)).count(), 3);
        assert_eq!(b.edges([100.0, 100.0]).iter().filter(|e| e.2).count(), 9);
    }

    #[test]
    fn says_where_the_axes_look() {
        let b = Basis { at: [0.5, 0.5], axes: [[0.0, -0.6, 0.8], [1.0, 0.0, 0.0], [0.0, 0.8, 0.6]], min: [-0.1; 3], max: [0.1; 3], system: System::Unreal };
        let words = "right\tleft\tup\tdown\tto the viewer\taway";
        assert_eq!(b.facing(words), "X to the viewer 0.80, down 0.60; Y right 1.00; Z up 0.80, to the viewer 0.60");
    }
}
