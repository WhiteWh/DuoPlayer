//! Overlay layers: drawings on top of a video, shown on a range of its frames.
//!
//! Marks are stored in video coordinates normalised to 0..1 (x across the width, y down the
//! height), and line widths as a fraction of the video height, so a drawing looks the same on
//! screen at any window size and in an exported video at any resolution.

use serde::{Deserialize, Serialize};

use crate::basis::Basis;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tool {
    Pen,
    Line,
    Arrow,
    Rect,
    Ellipse,
    Eraser,
    /// A text comment: `points[0]` is the top left of its box.
    Text,
    /// A 3D basis with a box. Only what is picked in the tools: the mark has its `basis`.
    Basis,
}

/// One drawn shape.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    pub tool: Tool,
    /// Pen: every point of the stroke. Other shapes: the two corners / ends.
    pub points: Vec<[f32; 2]>,
    /// sRGB colour with alpha.
    pub color: [u8; 4],
    /// Line width (text: font size) as a fraction of the video height.
    pub width: f32,
    /// The comment of a text mark.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// It is a 3D basis: a pen stroke with no points for versions that do not know them, which
    /// draw nothing and still read the rest of the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub basis: Option<Basis>,
}

/// A text comment sits on a dark rounded box: padding and corner radius in font sizes.
pub const TEXT_PAD: [f32; 2] = [0.42, 0.22];
pub const TEXT_RADIUS: f32 = 0.3;
/// The box: black, this opaque.
pub const TEXT_BG_ALPHA: u8 = 165;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    pub id: u64,
    /// The video the layer belongs to (0 = A, 1 = B).
    pub slot: usize,
    pub name: String,
    /// First and last frame (inclusive) of the video on which the layer is shown.
    pub from: i64,
    pub to: i64,
    #[serde(default = "yes")]
    pub visible: bool,
    #[serde(default)]
    pub marks: Vec<Mark>,
    /// Who made it: empty for the user, else an AI agent's name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
    /// Where the remark is: still to fix, fixed (says whoever fixed it), accepted (the person
    /// checked the fix).
    #[serde(default, skip_serializing_if = "State::is_open")]
    pub state: State,
    /// Answers to the comment, oldest first: what was done about it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replies: Vec<Reply>,
    /// The beat it is about (see `crate::beats`), if any.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub beat: String,
    /// What it said when it was last handed over for fixes (see `Layer::says`); 0: never.
    #[serde(default, skip_serializing_if = "never")]
    pub sent: u32,
}

fn never(sent: &u32) -> bool {
    *sent == 0
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    #[default]
    Open,
    Fixed,
    Accepted,
}

impl State {
    pub fn is_open(&self) -> bool {
        *self == State::Open
    }

    pub fn name(self) -> &'static str {
        match self {
            State::Open => "open",
            State::Fixed => "fixed",
            State::Accepted => "accepted",
        }
    }

    pub fn parse(s: &str) -> Option<State> {
        match s.trim().to_ascii_lowercase().as_str() {
            "open" | "todo" | "reopen" => Some(State::Open),
            "fixed" | "done" | "resolved" => Some(State::Fixed),
            "accepted" | "accept" | "ok" => Some(State::Accepted),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reply {
    /// Empty for the user, else an agent's name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
    pub text: String,
}

fn yes() -> bool {
    true
}

impl Layer {
    pub fn new(id: u64, slot: usize, from: i64, to: i64) -> Self {
        Self { id, slot, name: String::new(), from, to, visible: true, marks: Vec::new(), author: String::new(), state: State::Open, replies: Vec::new(), beat: String::new(), sent: 0 }
    }

    /// Its frames, as text: "12–40", or "12".
    pub fn frames(&self) -> String {
        if self.from == self.to { self.from.to_string() } else { format!("{}–{}", self.from, self.to) }
    }

    pub fn shown_at(&self, frame: i64) -> bool {
        self.visible && frame >= self.from && frame <= self.to
    }

    /// Changes the state; an accepted remark is hidden, one opened again is shown.
    pub fn set_state(&mut self, state: State) {
        if state == self.state {
            return;
        }
        match state {
            State::Accepted => self.visible = false,
            State::Open if self.state == State::Accepted => self.visible = true,
            _ => {}
        }
        self.state = state;
        // Opened again later, it is to be handed over again.
        self.sent = 0;
    }

    /// A number for what the person says with it: where it is, the drawing, the text, their
    /// answers. Another number when any of it changes; never 0.
    pub fn says(&self) -> u32 {
        let mut h: u32 = 0x811c_9dc5;
        let mut add = |bytes: &[u8]| {
            for b in bytes.iter().chain(&[0xff]) {
                h = (h ^ *b as u32).wrapping_mul(0x0100_0193);
            }
        };
        add(&self.from.to_le_bytes());
        add(&self.to.to_le_bytes());
        add(self.name.as_bytes());
        for m in &self.marks {
            add(&[m.tool as u8]);
            add(m.text.as_bytes());
            for p in &m.points {
                add(&p[0].to_bits().to_le_bytes());
                add(&p[1].to_bits().to_le_bytes());
            }
            if let Some(b) = &m.basis {
                for v in b.at.iter().chain(b.axes.iter().flatten()).chain(&b.min).chain(&b.max) {
                    add(&v.to_bits().to_le_bytes());
                }
                add(&[b.system as u8]);
            }
        }
        for r in self.replies.iter().filter(|r| r.author.is_empty()) {
            add(r.text.as_bytes());
        }
        h.max(1)
    }

    /// Whether it is to be fixed and not handed over yet, as it is now.
    pub fn is_news(&self) -> bool {
        self.state.is_open() && (self.sent == 0 || self.sent != self.says())
    }
}

/// A polyline in pixels: points, and whether it closes on itself.
pub struct Path {
    pub points: Vec<[f32; 2]>,
    pub closed: bool,
}

impl Path {
    /// Whether `p` is within `r` of it.
    pub fn near(&self, p: [f32; 2], r: f32) -> bool {
        segments(self).any(|(a, b)| dist_to_segment(p, a, b) <= r)
    }
}

/// What of a mark is drawn in one colour, in pixels.
pub struct Part {
    pub paths: Vec<Path>,
    pub color: [u8; 4],
    /// Line width.
    pub width: f32,
    /// The paths are convex shapes to fill, not lines.
    pub fill: bool,
    /// It is a letter centred at this x: it does not turn in a mirrored view.
    pub letter: Option<f32>,
}

impl Part {
    pub fn lines(paths: Vec<Path>, color: [u8; 4], width: f32) -> Self {
        Self { paths, color, width, fill: false, letter: None }
    }

    pub fn filled(points: Vec<[f32; 2]>, color: [u8; 4]) -> Self {
        Self { paths: vec![Path { points, closed: true }], color, width: 0.0, fill: true, letter: None }
    }
}

/// How deep `p` is inside a convex shape, in pixels; negative outside.
pub fn inside(shape: &[[f32; 2]], p: [f32; 2]) -> f32 {
    let n = shape.len();
    if n < 3 {
        return f32::MIN;
    }
    let side = |i: usize| (shape[i], shape[(i + 1) % n]);
    let area: f32 = (0..n).map(side).map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum();
    let turn = if area < 0.0 { -1.0 } else { 1.0 };
    (0..n).map(side).fold(f32::MAX, |d, (a, b)| {
        let (ex, ey) = (b[0] - a[0], b[1] - a[1]);
        let len = (ex * ex + ey * ey).sqrt();
        if len < 1e-4 { d } else { d.min(turn * (ex * (p[1] - a[1]) - ey * (p[0] - a[0])) / len) }
    })
}

impl Mark {
    /// Line width in pixels for a video drawn `height` pixels tall.
    pub fn width_px(&self, height: f32) -> f32 {
        (self.width * height).max(1.0)
    }

    /// Font size of a text mark in pixels for a video drawn `height` pixels tall.
    pub fn font_px(&self, height: f32) -> f32 {
        (self.width * height).max(3.0)
    }

    /// Where a text mark's lines wrap, in pixels, for a video drawn `w` x `h`: at the right edge
    /// of the picture (at least a third of its width away), less the box's padding. Lines typed
    /// with Enter stay as they are.
    pub fn wrap_px(&self, w: f32, h: f32) -> f32 {
        let at = self.points.first().map_or(0.0, |p| p[0]);
        text_wrap(at, w, self.font_px(h))
    }

    /// A 3D basis; `width` as of other marks.
    pub fn of_basis(basis: Basis, width: f32) -> Self {
        Self { tool: Tool::Pen, points: Vec::new(), color: [255; 4], width, text: String::new(), basis: Some(basis) }
    }

    /// The mark in pixels, back to front, for a video drawn in a `size` box at the origin.
    pub fn parts(&self, size: [f32; 2]) -> Vec<Part> {
        match &self.basis {
            Some(b) => b.parts(size, self.width_px(size[1])),
            None => vec![Part::lines(self.paths(size), self.color, self.width_px(size[1]))],
        }
    }

    /// The outline of the mark in pixels, for a video drawn in a `size` box at the origin.
    pub fn paths(&self, size: [f32; 2]) -> Vec<Path> {
        if let Some(b) = &self.basis {
            return b.lines(size);
        }
        let px = |p: [f32; 2]| [p[0] * size[0], p[1] * size[1]];
        let pts: Vec<[f32; 2]> = self.points.iter().copied().map(px).collect();
        let open = |points| Path { points, closed: false };
        if pts.is_empty() {
            return Vec::new();
        }
        let (a, b) = (pts[0], *pts.last().unwrap());
        match self.tool {
            // Drawn as text, not as lines; a basis was drawn above.
            Tool::Text | Tool::Basis => Vec::new(),
            Tool::Pen | Tool::Eraser => vec![open(pts)],
            Tool::Line => vec![open(vec![a, b])],
            Tool::Arrow => {
                let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                let len = (dx * dx + dy * dy).sqrt();
                if len < 0.5 {
                    return vec![open(vec![a])];
                }
                let w = self.width_px(size[1]);
                let head = (w * 3.5 + size[1] * 0.012).min(len * 0.6);
                let (ux, uy) = (dx / len, dy / len);
                let (c, s) = (0.5f32.cos(), 0.5f32.sin()); // ~29° each side
                let wing = |sign: f32| {
                    let (rx, ry) = (ux * c - uy * s * sign, uy * c + ux * s * sign);
                    [b[0] - rx * head, b[1] - ry * head]
                };
                vec![open(vec![a, b]), open(vec![wing(1.0), b, wing(-1.0)])]
            }
            Tool::Rect => {
                if pts.len() < 2 {
                    return vec![open(vec![a])];
                }
                vec![Path { points: vec![a, [b[0], a[1]], b, [a[0], b[1]]], closed: true }]
            }
            Tool::Ellipse => {
                if pts.len() < 2 {
                    return vec![open(vec![a])];
                }
                let (cx, cy) = ((a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0);
                let (rx, ry) = ((b[0] - a[0]).abs() / 2.0, (b[1] - a[1]).abs() / 2.0);
                let n = ((rx + ry) * 0.6).clamp(24.0, 160.0) as usize;
                let points = (0..n)
                    .map(|i| {
                        let t = i as f32 / n as f32 * std::f32::consts::TAU;
                        [cx + rx * t.cos(), cy + ry * t.sin()]
                    })
                    .collect();
                vec![Path { points, closed: true }]
            }
        }
    }

    /// Whether the point `p` (pixels, same space as `paths`) touches the mark.
    pub fn hit(&self, size: [f32; 2], p: [f32; 2], slack: f32) -> bool {
        let r = self.width_px(size[1]) / 2.0 + slack;
        self.paths(size).iter().any(|path| path.near(p, r))
    }
}

/// The segments of a path; a single point gives one zero-length segment.
fn segments(path: &Path) -> impl Iterator<Item = ([f32; 2], [f32; 2])> + '_ {
    let n = path.points.len();
    let count = match n {
        0 => 0,
        1 => 1,
        _ if path.closed => n,
        _ => n - 1,
    };
    (0..count).map(move |i| (path.points[i], path.points[(i + 1) % n]))
}

fn dist_to_segment(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let (abx, aby) = (b[0] - a[0], b[1] - a[1]);
    let (apx, apy) = (p[0] - a[0], p[1] - a[1]);
    let len2 = abx * abx + aby * aby;
    let t = if len2 > 0.0 { ((apx * abx + apy * aby) / len2).clamp(0.0, 1.0) } else { 0.0 };
    let (dx, dy) = (apx - abx * t, apy - aby * t);
    (dx * dx + dy * dy).sqrt()
}

/// Draws `marks` into an RGBA canvas (`stride` bytes per row), with the video occupying
/// `rect` = (x, y, width, height) in pixels. Anti-aliased, round caps and joins.
pub fn rasterize(marks: &[&Mark], canvas: &mut [u8], canvas_w: usize, canvas_h: usize, rect: [f32; 4]) {
    let [rx, ry, rw, rh] = rect;
    let mut mask: Vec<f32> = Vec::new();
    for part in marks.iter().flat_map(|m| m.parts([rw, rh])) {
        let radius = part.width / 2.0;
        let paths: Vec<Path> = part
            .paths
            .into_iter()
            .map(|p| Path { points: p.points.iter().map(|q| [q[0] + rx, q[1] + ry]).collect(), closed: p.closed })
            .collect();
        // Its bounding box, clipped to the video and the canvas.
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for q in paths.iter().flat_map(|p| p.points.iter()) {
            x0 = x0.min(q[0]);
            y0 = y0.min(q[1]);
            x1 = x1.max(q[0]);
            y1 = y1.max(q[1]);
        }
        let pad = radius + 1.0;
        let bx0 = (x0 - pad).max(rx).max(0.0).floor() as usize;
        let by0 = (y0 - pad).max(ry).max(0.0).floor() as usize;
        let bx1 = ((x1 + pad).min(rx + rw).ceil().max(0.0) as usize).min(canvas_w);
        let by1 = ((y1 + pad).min(ry + rh).ceil().max(0.0) as usize).min(canvas_h);
        if bx1 <= bx0 || by1 <= by0 {
            continue;
        }
        let (bw, bh) = (bx1 - bx0, by1 - by0);
        mask.clear();
        mask.resize(bw * bh, 0.0);
        // Coverage of each segment's capsule; the mask keeps the maximum, so overlapping
        // segments of one mark do not darken.
        for path in &paths {
            if part.fill {
                for (i, m) in mask.iter_mut().enumerate() {
                    let q = [(bx0 + i % bw) as f32 + 0.5, (by0 + i / bw) as f32 + 0.5];
                    *m = m.max((inside(&path.points, q) + 0.5).clamp(0.0, 1.0));
                }
                continue;
            }
            for (a, b) in segments(path) {
                let sx0 = ((a[0].min(b[0]) - pad).floor().max(bx0 as f32) as usize).min(bx1);
                let sy0 = ((a[1].min(b[1]) - pad).floor().max(by0 as f32) as usize).min(by1);
                let sx1 = ((a[0].max(b[0]) + pad).ceil().max(0.0) as usize).clamp(bx0, bx1);
                let sy1 = ((a[1].max(b[1]) + pad).ceil().max(0.0) as usize).clamp(by0, by1);
                for y in sy0..sy1 {
                    for x in sx0..sx1 {
                        let d = dist_to_segment([x as f32 + 0.5, y as f32 + 0.5], a, b);
                        let cov = (radius - d + 0.5).clamp(0.0, 1.0);
                        let m = &mut mask[(y - by0) * bw + (x - bx0)];
                        if cov > *m {
                            *m = cov;
                        }
                    }
                }
            }
        }
        let [cr, cg, cb, ca] = part.color.map(f32::from);
        let alpha = ca / 255.0;
        for y in 0..bh {
            let row = &mut canvas[((by0 + y) * canvas_w + bx0) * 4..((by0 + y) * canvas_w + bx1) * 4];
            for x in 0..bw {
                let a = mask[y * bw + x] * alpha;
                if a <= 0.0 {
                    continue;
                }
                let px = &mut row[x * 4..x * 4 + 3];
                px[0] = (px[0] as f32 + (cr - px[0] as f32) * a).round() as u8;
                px[1] = (px[1] as f32 + (cg - px[1] as f32) * a).round() as u8;
                px[2] = (px[2] as f32 + (cb - px[2] as f32) * a).round() as u8;
            }
        }
    }
}

/// The wrap width of a text box starting at `at` (0..1 of the width) of a picture `w` pixels wide.
pub fn text_wrap(at: f32, w: f32, font: f32) -> f32 {
    (((1.0 - at) * w).max(w / 3.0) - 2.0 * font * TEXT_PAD[0]).max(font * 4.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handed_over_until_it_says_something_else() {
        let mut l = Layer::new(1, 0, 10, 20);
        assert!(l.is_news());
        l.sent = l.says();
        assert!(!l.is_news());
        // An agent's answer is not the person's news; the person's is.
        l.replies.push(Reply { author: "agent".into(), text: "which hand?".into() });
        assert!(!l.is_news());
        l.replies.push(Reply { author: String::new(), text: "the left one".into() });
        assert!(l.is_news());
        l.sent = l.says();
        l.to = 25;
        assert!(l.is_news());
        // Fixed, then opened again: to hand over again.
        l.sent = l.says();
        l.set_state(State::Fixed);
        assert!(!l.is_news());
        l.set_state(State::Open);
        assert!(l.is_news());
    }

    #[test]
    fn rasterizes_a_line_inside_the_video_only() {
        let (w, h) = (40, 20);
        let mut canvas = vec![0u8; w * h * 4];
        let mark = Mark { tool: Tool::Line, points: vec![[0.0, 0.5], [1.0, 0.5]], color: [255, 0, 0, 255], width: 0.2, text: String::new(), basis: None };
        // The video occupies the right half.
        rasterize(&[&mark], &mut canvas, w, h, [20.0, 0.0, 20.0, 20.0]);
        let px = |x: usize, y: usize| &canvas[(y * w + x) * 4..(y * w + x) * 4 + 3];
        assert_eq!(px(30, 10), &[255, 0, 0]);
        assert_eq!(px(10, 10), &[0, 0, 0], "drew outside the video");
        assert_eq!(px(30, 2), &[0, 0, 0]);
    }

    #[test]
    fn a_basis_is_drawn_in_the_colours_of_its_axes() {
        let (w, h) = (400, 400);
        let mark = Mark::of_basis(Basis::new([0.5, 0.5], Default::default()), 12.0 / 1080.0);
        let mut canvas = vec![0u8; w * h * 4];
        rasterize(&[&mark], &mut canvas, w, h, [0.0, 0.0, w as f32, h as f32]);
        for (i, c) in crate::basis::COLORS.iter().enumerate() {
            let n = canvas.chunks_exact(4).filter(|p| p[..3] == c[..3]).count();
            assert!(n > 60, "axis {i}: {n} pixels");
        }
        // Nothing far from it, and nothing outside the video.
        assert!(canvas[..w * 4 * 40].iter().all(|v| *v == 0));
        assert!(mark.hit([400.0, 400.0], [200.0, 200.0], 2.0) && !mark.hit([400.0, 400.0], [20.0, 20.0], 2.0));
    }

    #[test]
    fn a_basis_does_not_break_files_for_older_versions() {
        let mark = Mark::of_basis(Basis::new([0.25, 0.5], Default::default()), 0.01);
        let v = serde_json::to_value(&mark).unwrap();
        // What a version without it reads: a stroke with no points.
        assert_eq!((v["tool"].as_str(), v["points"].as_array().map(Vec::len)), (Some("pen"), Some(0)));
        assert_eq!(serde_json::from_value::<Mark>(v).unwrap(), mark);
        // Turned, it says something else.
        let mut l = Layer::new(1, 0, 5, 5);
        l.marks.push(mark);
        let was = l.says();
        l.marks[0].basis.as_mut().unwrap().rotate([0.0, 0.0, 1.0], 0.2);
        assert_ne!(l.says(), was);
    }

    #[test]
    fn eraser_hits_near_the_stroke() {
        let mark = Mark { tool: Tool::Rect, points: vec![[0.1, 0.1], [0.9, 0.9]], color: [0; 4], width: 0.01, text: String::new(), basis: None };
        assert!(mark.hit([100.0, 100.0], [10.0, 50.0], 2.0));
        assert!(!mark.hit([100.0, 100.0], [50.0, 50.0], 2.0));
    }
}
