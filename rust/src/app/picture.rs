//! A picture as a list of flat shapes, and the part of the window it changes. Each part of 16 x 16 pixels knows what can be
//! seen in it: the edges that run through it, or the one colour that fills it. Only the parts where that is another one now,
//! and that can be seen, are drawn and shown again, from the last shape on that hides all below it.

use super::raster::Raster;
use super::visible::{area, cut, Px};
use egui::epaint::{ClippedPrimitive, Primitive};
use egui::{Color32, Mesh, Rect};
use std::ops::Range;
use std::sync::Arc;

pub const TILE: i32 = 16;
/// drawn in bands at most so high: what lies on top of each other is written while it is still in the processor's own memory
const BAND: i32 = 64;

pub enum Ink {
    Flat(Color32),
    /// one colour for each so many rows from this row on
    Rows(i32, i32, Vec<Color32>),
    /// one colour for each `STEP` columns from this one on, that is a multiple of `STEP`
    Cols(i32, Vec<Color32>),
}
/// a colour that changes from left to right does so in steps so wide: over a whole picture that is as fine as the 256 steps a
/// screen has, and many pixels of one colour are drawn at once
pub const STEP: i32 = 8;
/// triangles of egui: pixels per point, where they are moved to in pixels, which of them, what they are cut to
pub struct Tris {
    pub m: Arc<Mesh>,
    pub ppp: f32,
    pub by: [f32; 2],
    /// a colour for all of it
    pub ink: Color32,
    pub n: Range<usize>,
    pub clip: Px,
}
enum What {
    /// its outlines
    Path(Range<usize>, Ink),
    /// a line through the points of this outline, and half of how wide it is
    Line(usize, f32, Ink),
    /// Colours side by side from left to right, each up to the next of these outlines: lines that run down, all with points at
    /// the same heights. Nothing shines through
    Steps(Range<usize>, Vec<Color32>),
    Tris(Tris),
}
pub struct Item {
    pub at: Px,
    what: What,
}
struct Outline {
    pts: Range<usize>,
    lo: [f32; 2],
    hi: [f32; 2],
}
#[derive(Default)]
pub struct List {
    pub items: Vec<Item>,
    pts: Vec<[f32; 2]>,
    lines: Vec<Outline>,
    /// where the points and the outlines of the shape being made start
    open: (usize, usize),
}
#[inline(always)]
fn mix(h: u64, v: u64) -> u64 {
    (h.rotate_left(5) ^ v).wrapping_mul(0x517c_c1b7_2722_0a95)
}
#[inline(always)]
fn bits(p: [f32; 2]) -> u64 {
    (p[0].to_bits() as u64) << 32 | p[1].to_bits() as u64
}
/// one straight piece of a line: where it starts, its direction, how long it is
struct Piece {
    p: [f32; 2],
    dir: [f32; 2],
    long: f32,
}
impl Piece {
    fn new(p: [f32; 2], q: [f32; 2]) -> Option<Piece> {
        let (x, y) = (q[0] - p[0], q[1] - p[1]);
        let long = (x * x + y * y).sqrt();
        (long > 1e-3).then(|| Piece { p, dir: [x / long, y / long], long })
    }
    /// Which way the line that parts two pieces looks where they meet: it halves the bend, so nothing of it stays empty
    fn bend(&self, other: Option<Piece>) -> [f32; 2] {
        let o = other.map_or(self.dir, |o| o.dir);
        [self.dir[0] + o[0], self.dir[1] + o[1]]
    }
    /// from where to where it reaches between two heights, `far` to each side of its middle and beyond its ends
    #[inline(always)]
    fn across(&self, y0: f32, y1: f32, far: f32) -> (f32, f32) {
        let ([px, py], [dx, dy]) = (self.p, self.dir);
        let (mut a, mut b) = (px.min(px + dx * self.long) - far, px.max(px + dx * self.long) + far);
        if dy.abs() > 1e-3 {
            let at = |y: f32| px + (y - py) * dx / dy;
            let (l, r, w) = (at(y0), at(y1), far / dy.abs());
            (a, b) = (a.max(l.min(r) - w), b.min(l.max(r) + w));
        }
        (a, b)
    }
}
fn ink_id(c: Color32) -> u64 {
    u32::from_le_bytes(c.to_array()) as u64
}
/// what a shape is cut to, as far as that runs through the tile at this place
fn cut_in(at: Px, x: i32, y: i32) -> u64 {
    [(at[0] - x).max(0), (at[1] - y).max(0), (at[2] - x).min(TILE), (at[3] - y).min(TILE)].into_iter().fold(9, |h, v| h << 8 | v as u64)
}
fn round_out(lo: [f32; 2], hi: [f32; 2]) -> Px {
    let f = |v: f32| v.clamp(-1e6, 1e6);
    [f(lo[0]).floor() as i32, f(lo[1]).floor() as i32, f(hi[0]).ceil() as i32, f(hi[1]).ceil() as i32]
}
/// what each tile shows, and from which shape on it has to be drawn (0 = from the ground)
#[derive(Default)]
pub struct Marks {
    cols: i32,
    rows: i32,
    id: Vec<u64>,
    from: Vec<u32>,
    /// for the shape at hand: the edges in each tile, and how often its outlines go around the left side of it
    edges: Vec<u64>,
    wind: Vec<i32>,
    inks: Vec<u64>,
    /// the first and the last tile in each row that an outline runs through or beside
    ends: Vec<(i32, i32)>,
}
impl Marks {
    fn start(&mut self, (cols, rows): (i32, i32), id: u64) {
        let n = (cols * rows) as usize;
        (self.cols, self.rows) = (cols, rows);
        self.id.clear();
        self.id.resize(n, id);
        self.from.clear();
        self.from.resize(n, 0);
    }
    fn put(&mut self, at: Px, id: u64) {
        for y in (at[1] / TILE).max(0)..=((at[3] - 1) / TILE).min(self.rows - 1) {
            for x in (at[0] / TILE).max(0)..=((at[2] - 1) / TILE).min(self.cols - 1) {
                let q = &mut self.id[(y * self.cols + x) as usize];
                *q = mix(*q, id);
            }
        }
    }
}
impl List {
    /// Places are kept to 1/32 of a pixel. That is finer than a screen can show, and what creeps on by less than that is not
    /// drawn again
    pub fn to(&mut self, p: [f32; 2]) {
        self.pts.push(p.map(|v| if v.abs() < 60_000.0 { ((v + 65_536.0) * 32.0 + 0.5) as i32 as f32 / 32.0 - 65_536.0 } else { v }));
    }
    /// ends one outline of the shape
    pub fn close(&mut self) {
        let a = self.lines.last().map_or(0, |l| l.pts.end).max(self.open.0);
        if self.pts.len() > a {
            let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
            for q in &self.pts[a..] {
                lo = [lo[0].min(q[0]), lo[1].min(q[1])];
                hi = [hi[0].max(q[0]), hi[1].max(q[1])];
            }
            self.lines.push(Outline { pts: a..self.pts.len(), lo, hi });
        }
    }
    /// everything closed since the last shape becomes one: where its outlines overlap it is still drawn once
    pub fn fill(&mut self, ink: Ink, clip: Px) {
        self.close();
        let (p, l) = self.open;
        let v = &self.pts[p..];
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for o in &self.lines[l..] {
            lo = [lo[0].min(o.lo[0]), lo[1].min(o.lo[1])];
            hi = [hi[0].max(o.hi[0]), hi[1].max(o.hi[1])];
        }
        let clear = matches!(ink, Ink::Flat(Color32::TRANSPARENT));
        let good = v.len() > 2 && !clear;
        // off the picture first: most of what is not drawn is that
        let at = Some(()).filter(|_| good).and_then(|_| cut(round_out(lo, hi), clip)).filter(|_| v.iter().all(|q| q[0].is_finite() && q[1].is_finite()));
        let Some(at) = at else {
            self.pts.truncate(p);
            self.lines.truncate(l);
            return;
        };
        self.items.push(Item { at, what: What::Path(l..self.lines.len(), ink) });
        self.open = (self.pts.len(), self.lines.len());
    }
    /// the points since the last shape become a line `wide` pixels wide
    pub fn line(&mut self, wide: f32, ink: Ink, clip: Px) {
        self.close();
        let (p, l) = self.open;
        let ok = self.lines.len() == l + 1 && self.pts.len() > p + 1 && self.pts[p..].iter().all(|q| q[0].is_finite() && q[1].is_finite()) && !matches!(ink, Ink::Flat(Color32::TRANSPARENT));
        let at = Some(()).filter(|_| ok).and_then(|_| {
            let (o, far) = (&self.lines[l], wide / 2.0 + 0.5);
            cut(round_out(o.lo.map(|v| v - far), o.hi.map(|v| v + far)), clip)
        });
        match at {
            Some(at) => {
                self.items.push(Item { at, what: What::Line(l, wide / 2.0, ink) });
                self.open = (self.pts.len(), self.lines.len());
            }
            None => {
                self.pts.truncate(p);
                self.lines.truncate(l);
            }
        }
    }
    /// the outlines since the last shape stand side by side, with one of these colours between each two
    pub fn steps(&mut self, v: Vec<Color32>, clip: Px) {
        self.close();
        let (p, l) = self.open;
        let of = &self.lines[l..];
        let n = of.first().map_or(0, |o| o.pts.len());
        let high = |o: &Outline| self.pts[o.pts.clone()].iter().map(|q| q[1]).collect::<Vec<_>>();
        let ok = n > 1 && of.len() == v.len() + 1 && self.pts[p..].iter().all(|q| q[0].is_finite() && q[1].is_finite()) && high(&of[0]).windows(2).all(|y| y[0] < y[1]) && of.iter().all(|o| high(o) == high(&of[0]));
        debug_assert!(ok || of.is_empty());
        let at = Some(()).filter(|_| ok).and_then(|_| {
            let far = of.iter().fold((f32::MAX, f32::MIN), |a, o| (a.0.min(o.lo[0]), a.1.max(o.hi[0])));
            cut(round_out([far.0, of[0].lo[1]], [far.1, of[0].hi[1]]), clip)
        });
        match at {
            Some(at) => {
                self.items.push(Item { at, what: What::Steps(l..self.lines.len(), v) });
                self.open = (self.pts.len(), self.lines.len());
            }
            None => {
                self.pts.truncate(p);
                self.lines.truncate(l);
            }
        }
    }
    /// triangles of egui (points, not pixels), 64 to a part so that each part knows where it lies
    pub fn mesh(&mut self, m: Arc<Mesh>, ppp: f32, by: [f32; 2], ink: Color32, clip: Px) {
        let n = m.indices.len() / 3;
        let ends = |v: &[u32]| {
            let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
            for i in v {
                let v = &m.vertices[*i as usize].pos;
                let p = [v.x * ppp + by[0], v.y * ppp + by[1]];
                lo = [lo[0].min(p[0]), lo[1].min(p[1])];
                hi = [hi[0].max(p[0]), hi[1].max(p[1])];
            }
            (lo, hi)
        };
        // the two halves of a large ground are a part of their own: else all that is near them in the list counts as that large
        let large = |k: usize| {
            let (lo, hi) = ends(&m.indices[k * 3..k * 3 + 3]);
            hi[0] - lo[0] > 400.0 || hi[1] - lo[1] > 400.0
        };
        let mut a = 0;
        while a < n {
            let first = large(a);
            let b = (a + 1..n.min(a + if first { 2 } else { 64 })).find(|k| large(*k) != first).unwrap_or(n.min(a + if first { 2 } else { 64 }));
            let (lo, hi) = ends(&m.indices[a * 3..b * 3]);
            if let Some(at) = cut(round_out(lo, hi), clip) {
                self.items.push(Item { at, what: What::Tris(Tris { m: m.clone(), ppp, by, ink, n: a..b, clip }) });
            }
            a = b;
        }
    }
    pub fn clear(&mut self) {
        self.items.clear();
        self.pts.clear();
        self.lines.clear();
        self.open = (0, 0);
    }
    /// what each tile shows of this list, on top of what it shows already; `order` = the number of its first shape
    fn mark(&self, t: &mut Marks, order: u32) {
        for (k, i) in self.items.iter().enumerate() {
            match &i.what {
                What::Line(l, half, ink) => {
                    let all = |a: &i32, v: &[Color32]| v.iter().fold(mix(5, *a as u64), |h, c| mix(h, ink_id(*c)));
                    let ink = mix(half.to_bits() as u64, match ink {
                        Ink::Flat(c) => ink_id(*c),
                        Ink::Rows(a, _, v) | Ink::Cols(a, v) => all(a, v),
                    });
                    let far = half + 0.5;
                    let pts = &self.pts[self.lines[*l].pts.clone()];
                    for (n, w) in pts.windows(2).enumerate() {
                        let Some(q) = Piece::new(w[0], w[1]) else { continue };
                        // where it ends depends on the pieces beside it too
                        let id = pts[n.saturating_sub(1)..(n + 3).min(pts.len())].iter().fold(mix(ink, (n == 0) as u64), |h, p| mix(h, bits(*p)));
                        let (lo, hi) = ((w[0][1].min(w[1][1]) - far).max(i.at[1] as f32), (w[0][1].max(w[1][1]) + far).min(i.at[3] as f32));
                        let mut y = lo.max(0.0) as i32 / TILE * TILE;
                        while (y as f32) < hi {
                            let (a, b) = q.across(y as f32, (y + TILE) as f32, far);
                            if let Some(at) = cut([a.max(0.0) as i32, y, b.max(0.0) as i32 + 1, y + TILE], i.at) {
                                t.put(at, id);
                            }
                            y += TILE;
                        }
                    }
                }
                What::Steps(l, v) => self.mark_steps(t, i.at, &self.lines[l.clone()], v, order + k as u32),
                What::Path(l, ink) => self.mark_path(t, i.at, &self.lines[l.clone()], ink, order + k as u32),
                // each triangle by itself: else one new word would draw the whole page again that it stands on
                What::Tris(q) => {
                    self.mark_rects(t, q, order + k as u32);
                    for v in q.m.indices[q.n.start * 3..q.n.end * 3].chunks_exact(3) {
                        let (mut lo, mut hi, mut id) = ([f32::MAX; 2], [f32::MIN; 2], mix(4, ink_id(q.ink)));
                        for k in v {
                            let v = &q.m.vertices[*k as usize];
                            let p = [v.pos.x * q.ppp + q.by[0], v.pos.y * q.ppp + q.by[1]];
                            lo = [lo[0].min(p[0]), lo[1].min(p[1])];
                            hi = [hi[0].max(p[0]), hi[1].max(p[1])];
                            id = mix(mix(mix(id, bits(p)), bits([v.uv.x, v.uv.y])), ink_id(v.color));
                        }
                        if let Some(at) = cut(round_out(lo, hi), q.clip) {
                            t.put(at, id);
                        }
                    }
                }
            }
        }
    }
    /// the grounds egui draws, as two triangles each: what lies whole in one that nothing shines through is drawn from there on
    fn mark_rects(&self, t: &mut Marks, q: &Tris, order: u32) {
        if q.ink != Color32::WHITE {
            return;
        }
        for v in q.m.indices[q.n.start * 3..q.n.end * 3].chunks_exact(3).collect::<Vec<_>>().windows(2) {
            let v: Vec<_> = v.iter().flat_map(|v| v.iter()).map(|i| &q.m.vertices[*i as usize]).collect();
            let at = |f: fn(f32, f32) -> f32, x: bool| v.iter().map(|v| if x { v.pos.x } else { v.pos.y }).reduce(f).unwrap_or(0.0);
            let (x0, y0, x1, y1) = (at(f32::min, true), at(f32::min, false), at(f32::max, true), at(f32::max, false));
            let c = v[0].color;
            // six corners of a rectangle, that are three of it each: two halves, unless they are the same one twice
            let whole = c.a() == 255 && v.iter().all(|a| a.color == c && a.uv == v[0].uv && (a.pos.x == x0 || a.pos.x == x1) && (a.pos.y == y0 || a.pos.y == y1));
            let sum = |v: &[&egui::epaint::Vertex]| v.iter().map(|a| a.pos.x + a.pos.y).sum::<f32>();
            if !whole || x1 - x0 < TILE as f32 / q.ppp || (sum(&v[..3]) + sum(&v[3..]) - 3.0 * (x0 + y0 + x1 + y1)).abs() > 0.01 * (x1 + y1) {
                continue;
            }
            let p = |v: f32, by: f32| v * q.ppp + by;
            // whole pixels only
            let r = [(p(x0, q.by[0])).ceil() as i32, p(y0, q.by[1]).ceil() as i32, p(x1, q.by[0]).floor() as i32, p(y1, q.by[1]).floor() as i32];
            let Some(r) = cut(r, q.clip) else { continue };
            for y in (r[1].max(0) + TILE - 1) / TILE..t.rows {
                for x in (r[0].max(0) + TILE - 1) / TILE..t.cols {
                    if ((x + 1) * TILE <= r[2] || x + 1 == t.cols && r[2] >= q.clip[2]) && ((y + 1) * TILE <= r[3] || y + 1 == t.rows && r[3] >= q.clip[3]) {
                        let k = (y * t.cols + x) as usize;
                        (t.id[k], t.from[k]) = (mix(8, ink_id(c)), order);
                    }
                }
            }
        }
    }
    fn mark_steps(&self, t: &mut Marks, at: Px, lines: &[Outline], inks: &[Color32], order: u32) {
        let (c0, c1) = (at[0].max(0) / TILE, ((at[2] - 1) / TILE).min(t.cols - 1));
        let ys = &self.pts[lines[0].pts.clone()];
        let wide = (c1 - c0 + 1).max(0) as usize;
        for r in at[1].max(0) / TILE..=((at[3] - 1) / TILE).min(t.rows - 1) {
            let (y0, y1) = ((r * TILE).max(at[1]) as f32, ((r + 1) * TILE).min(at[3]) as f32);
            // the points around this row of tiles
            let a = ys.partition_point(|q| q[1] <= y0).max(1) - 1;
            let b = (ys.partition_point(|q| q[1] < y1) + 1).min(ys.len());
            t.edges.clear();
            t.edges.resize(wide, 0);
            // the tiles each line runs through
            let mut was = c0 - 1;
            let solid = |t: &mut Marks, a: i32, b: i32, ink: Option<usize>| {
                for c in a.max(c0)..=b.min(c1) {
                    let k = (r * t.cols + c) as usize;
                    let e = t.edges[(c - c0) as usize];
                    let whole = at[0] <= c * TILE && (at[2] >= (c + 1) * TILE || c + 1 == t.cols) && at[1] <= r * TILE && (at[3] >= (r + 1) * TILE || r + 1 == t.rows);
                    match ink {
                        Some(i) if whole && e == 0 => (t.id[k], t.from[k]) = (mix(7, ink_id(inks[i])), order),
                        // a line in it, and all of it is covered
                        Some(_) if whole => (t.id[k], t.from[k]) = (e, order),
                        Some(i) => t.id[k] = mix(mix(mix(t.id[k], e), ink_id(inks[i])), cut_in(at, c * TILE, r * TILE)),
                        None => t.id[k] = mix(mix(t.id[k], e), cut_in(at, c * TILE, r * TILE)),
                    }
                }
            };
            let mut ends = vec![(0, 0); lines.len()];
            for (i, o) in lines.iter().enumerate() {
                let v = &self.pts[o.pts.clone()][a..b];
                let (mut lo, mut hi, mut id) = (f32::MAX, f32::MIN, i as u64);
                for w in v.windows(2) {
                    let s = (w[1][0] - w[0][0]) / (w[1][1] - w[0][1]);
                    let x = [w[0][0] + (w[0][1].max(y0) - w[0][1]) * s, w[0][0] + (w[1][1].min(y1) - w[0][1]) * s];
                    let soft = s.abs().max(1.0) * 0.5 + 0.5;
                    (lo, hi) = (lo.min(x[0].min(x[1]) - soft), hi.max(x[0].max(x[1]) + soft));
                }
                v.iter().for_each(|q| id = mix(id, bits(*q)));
                id = mix(mix(id, i.checked_sub(1).map_or(0, |i| ink_id(inks[i]))), inks.get(i).map_or(0, |c| ink_id(*c)));
                // one that has not one soft pixel inside changes nothing in sight
                ends[i] = if hi - 1.0 <= at[0] as f32 { (c0, c0 - 1) } else if lo + 1.0 >= at[2] as f32 { (c1 + 1, c1) } else { (((lo.max(0.0)) as i32 / TILE).max(c0), (hi.max(0.0) as i32 / TILE).min(c1)) };
                for c in ends[i].0..=ends[i].1 {
                    let e = &mut t.edges[(c - c0) as usize];
                    *e = mix(*e, id) | 1;
                }
            }
            for i in 0..lines.len() {
                let (a, b) = ends[i];
                // the last line and the first have the ground at one side
                let open = i == 0 || i + 1 == lines.len();
                if i > 0 {
                    solid(t, was + 1, a - 1, Some(i - 1));
                }
                let edge = ends[0].1.max(c0 - 1);
                let far = ends[lines.len() - 1].0;
                for c in a.max(was + 1)..=b {
                    solid(t, c, c, if open || c <= edge || c >= far { None } else { Some(i) });
                }
                was = was.max(b);
            }
        }
    }
    fn mark_path(&self, t: &mut Marks, at: Px, lines: &[Outline], ink: &Ink, order: u32) {
        const T: f32 = TILE as f32;
        let (c0, r0) = (at[0].max(0) / TILE, at[1].max(0) / TILE);
        let (w, h) = (((at[2] - 1) / TILE).min(t.cols - 1) - c0 + 1, ((at[3] - 1) / TILE).min(t.rows - 1) - r0 + 1);
        if w <= 0 || h <= 0 {
            return;
        }
        let (left, top) = ((c0 * TILE) as f32, (r0 * TILE) as f32);
        t.ends.clear();
        t.ends.resize(h as usize, (w, -1));
        t.edges.clear();
        t.edges.resize((w * h) as usize, 0);
        t.wind.clear();
        t.wind.resize(((w + 1) * h) as usize, 0);
        for o in lines {
            // one that lies whole at the left goes around nothing here
            if o.hi[0] < left || o.lo[0] >= at[2] as f32 || o.hi[1] <= top || o.lo[1] >= at[3] as f32 {
                continue;
            }
            let v = &self.pts[o.pts.clone()];
            let upright = v.len() == 4 && v[0][1] == v[1][1] && v[1][0] == v[2][0] && v[2][1] == v[3][1] && v[3][0] == v[0][0];
            if upright || o.hi[0] - o.lo[0] <= T || o.hi[1] - o.lo[1] <= T {
                // Small, thin or upright: looked at as a whole. Of an upright one a tile knows only what lies in it, so a
                // tall one that grows a little is drawn again only at its end
                let whole = if upright { 0 } else { v.iter().fold(1, |h, q| mix(h, bits(*q))) };
                let tile = |a: f32| (a / T) as i32;
                let (r1, c1) = (tile(o.hi[1] - top).min(h - 1), tile(o.hi[0] - left).min(w - 1));
                for r in tile((o.lo[1] - top).max(0.0))..=r1 {
                    let c0 = tile((o.lo[0] - left).max(0.0));
                    let e = &mut t.ends[r as usize];
                    *e = (e.0.min(c0), e.1.max(c1));
                    for c in c0..=c1 {
                        let k = (r * w + c) as usize;
                        if !upright {
                            t.edges[k] = mix(t.edges[k], whole);
                            continue;
                        }
                        let (x, y) = (left + c as f32 * T, top + r as f32 * T);
                        let (a, b) = ([o.lo[0].max(x), o.lo[1].max(y)], [o.hi[0].min(x + T), o.hi[1].min(y + T)]);
                        if a == [x, y] && b == [x + T, y + T] {
                            t.wind[(r * (w + 1) + c) as usize] += 1;
                            t.wind[(r * (w + 1) + c + 1) as usize] -= 1;
                        } else if a[0] < b[0] && a[1] < b[1] {
                            t.edges[k] = mix(mix(t.edges[k], bits(a)), bits(b));
                        }
                    }
                }
                continue;
            }
            let mut p = v[v.len() - 1];
            for q in v {
                let (u, d, dir) = if p[1] < q[1] { (p, *q, 1) } else { (*q, p, -1) };
                p = *q;
                if d[1] < top || u[1] >= at[3] as f32 || u[0].min(d[0]) >= at[2] as f32 {
                    continue;
                }
                let id = mix(mix(dir as u64, bits(u)), bits(d));
                let s = if d[1] - u[1] > 1e-4 { (d[0] - u[0]) / (d[1] - u[1]) } else { 0.0 };
                for r in (((u[1] - top) / T) as i32).max(0)..=(((d[1] - top) / T) as i32).min(h - 1) {
                    let y = top + r as f32 * T;
                    let (a, b) = if s == 0.0 { (u[0], d[0]) } else { (u[0] + (y.max(u[1]) - u[1]) * s, u[0] + ((y + T).min(d[1]) - u[1]) * s) };
                    let (a, b) = (((a.min(b) - left - 0.1) / T).floor() as i32, ((a.max(b) - left + 0.1) / T).floor() as i32);
                    let n = &mut t.ends[r as usize];
                    *n = (n.0.min(a.clamp(0, w)), n.1.max((b + 1).min(w - 1)));
                    for c in a.max(0)..=b.min(w - 1) {
                        let e = &mut t.edges[(r * w + c) as usize];
                        *e = mix(*e, id);
                    }
                    // in the part of the tile that is drawn: what begins below that is left out above
                    let mid = (y.max(at[1] as f32) + (y + T).min(at[3] as f32)) / 2.0;
                    if u[1] <= mid && mid < d[1] {
                        let c = ((u[0] + (mid - u[1]) * s - left) / T).floor() as i32 + 1;
                        t.wind[(r * (w + 1) + c.clamp(0, w)) as usize] += dir;
                    }
                }
            }
        }
        // the colours a tile has of it: one for all, or those of its rows or columns
        t.inks.clear();
        let part = |v: &[Color32], a: i32, from: i32, n: i32| (from..from + n).fold(from as u64, |h, y| mix(h, ink_id(v[((y - a).max(0) as usize).min(v.len() - 1)])));
        let solid = match ink {
            Ink::Flat(c) => {
                t.inks.push(ink_id(*c));
                c.a() == 255
            }
            Ink::Rows(a, n, v) => {
                t.inks.extend((0..h).map(|r| ((r0 + r) * TILE..(r0 + r + 1) * TILE).step_by(*n as usize).fold(2, |h, y| mix(h, ink_id(v[(((y - a) / n).max(0) as usize).min(v.len() - 1)])))));
                v.iter().all(|c| c.a() == 255)
            }
            Ink::Cols(a, v) => {
                t.inks.extend((0..w).map(|c| part(v, *a / STEP, (c0 + c) * TILE / STEP, TILE / STEP)));
                v.iter().all(|c| c.a() == 255)
            }
        };
        for r in 0..h {
            let mut n = 0;
            let (first, last) = t.ends[r as usize];
            for c in first..w {
                n += t.wind[(r * (w + 1) + c) as usize];
                // An edge at the right of all that is drawn is not among the edges: up to there the shape goes on
                if c > last && n == 0 {
                    break;
                }
                let e = t.edges[(r * w + c) as usize];
                if e == 0 && n == 0 {
                    continue;
                }
                let ink = t.inks[match ink { Ink::Flat(_) => 0, Ink::Rows(..) => r, _ => c } as usize];
                let (x, y) = ((c0 + c) * TILE, (r0 + r) * TILE);
                let k = ((r0 + r) * t.cols + c0 + c) as usize;
                let whole = at[0] <= x && at[1] <= y && (at[2] >= x + TILE || c0 + c + 1 == t.cols) && (at[3] >= y + TILE || r0 + r + 1 == t.rows);
                if e == 0 && whole && solid {
                    (t.id[k], t.from[k]) = (mix(7, ink), order);
                } else {
                    let what = if e == 0 && whole { ink } else {
                        mix(mix(mix(e, n as u64), ink), cut_in(at, x, y))
                    };
                    t.id[k] = mix(t.id[k], what);
                }
            }
        }
    }
    /// how far each shape that moved is from its place in the picture before, in pixels, the shortest way first
    pub fn moved(&self, was: &List) -> Vec<f32> {
        let mut v = vec![];
        let n = |l: &List, r: &Range<usize>| l.lines[r.start].pts.start..l.lines[r.end - 1].pts.end;
        for (i, a) in self.items.iter().enumerate() {
            let of = |w: &What| match w {
                What::Path(a, _) | What::Steps(a, _) => Some(a.clone()),
                What::Line(a, ..) => Some(*a..a + 1),
                What::Tris(_) => None,
            };
            let Some(a) = of(&a.what) else { continue };
            let p = &self.pts[n(self, &a)];
            // one more or one less before it in the list: it is looked for near its number
            let near = was.items[i.saturating_sub(40).min(was.items.len())..(i + 40).min(was.items.len())].iter().filter_map(|b| Some(&was.pts[n(was, &of(&b.what)?)]).filter(|q| q.len() == p.len()));
            let far = near.map(|q| p.iter().zip(q).map(|(p, q)| (p[0] - q[0]).hypot(p[1] - q[1])).fold(0.0, f32::max)).fold(f32::MAX, f32::min);
            if far > 1e-4 && far < f32::MAX {
                v.push(far);
            }
        }
        v.sort_by(f32::total_cmp);
        v
    }
}
#[cfg(test)]
impl List {
    /// where each text stands, in pixels. One that has faded away more than half is none
    pub fn texts(&self) -> Vec<Px> {
        let mut v: Vec<(&Arc<Mesh>, [f32; 2], Px)> = vec![];
        for i in &self.items {
            if let What::Tris(t) = &i.what {
                if t.ink.a() < 128 {
                    continue;
                }
                match v.last_mut().filter(|l| Arc::ptr_eq(l.0, &t.m) && l.1 == t.by) {
                    Some(l) => l.2 = [l.2[0].min(i.at[0]), l.2[1].min(i.at[1]), l.2[2].max(i.at[2]), l.2[3].max(i.at[3])],
                    None => v.push((&t.m, t.by, i.at)),
                }
            }
        }
        v.into_iter().map(|t| t.2).collect()
    }
    /// the texts at their own place, on whole pixels: not one that rides on something or is on its way
    pub fn still_texts(&self) -> Vec<Px> {
        let mut l = List::default();
        l.items = self.items.iter().filter_map(|i| match &i.what {
            What::Tris(t) if t.by.iter().all(|b| b.fract() == 0.0) => Some(Item { at: i.at, what: What::Tris(Tris { m: t.m.clone(), ppp: t.ppp, by: t.by, ink: t.ink, n: t.n.clone(), clip: t.clip }) }),
            _ => None,
        }).collect();
        l.texts()
    }
    pub fn without_texts(mut self) -> List {
        self.items.retain(|i| !matches!(i.what, What::Tris(_)));
        self
    }
}
pub fn clip_px(r: Rect, ppp: f32) -> Px {
    let q = |v: f32| (v * ppp).round().clamp(0.0, 65535.0) as i32;
    [q(r.min.x), q(r.min.y), q(r.max.x), q(r.max.y)]
}

/// the parts of one frame, in the order they lie on each other: what egui made, and the live pictures in between
pub enum Part {
    /// the shapes and what each tile shows of them: both stay until egui runs again
    Page(List, Marks),
    Live(usize),
}
/// egui's triangles; a live picture stands where its number was put
pub fn parts(prims: Vec<ClippedPrimitive>, ppp: f32, w: i32, h: i32) -> Vec<Part> {
    let mut v: Vec<Part> = vec![];
    let mut l = List::default();
    let done = |l: List, v: &mut Vec<Part>| {
        let mut t = Marks::default();
        t.start(grid(w, h), 0);
        l.mark(&mut t, 1);
        v.push(Part::Page(l, t));
    };
    for p in prims {
        let clip = clip_px(p.clip_rect, ppp);
        match p.primitive {
            Primitive::Mesh(m) => l.mesh(Arc::new(m), ppp, [0.0; 2], Color32::WHITE, [clip[0], clip[1], clip[2].min(w), clip[3].min(h)]),
            Primitive::Callback(c) => {
                if let Some(i) = c.callback.downcast_ref::<usize>() {
                    done(std::mem::take(&mut l), &mut v);
                    v.push(Part::Live(*i));
                }
            }
            _ => {}
        }
    }
    done(l, &mut v);
    v
}
fn grid(w: i32, h: i32) -> (i32, i32) {
    ((w + TILE - 1) / TILE, (h + TILE - 1) / TILE)
}
/// the number of a shape among all of the frame, so that a later one has a higher one; 0 is the ground
fn order(part: usize) -> u32 {
    (part as u32) << 20 | 1
}

/// a part of the window to draw, and the shape to start with
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Spot {
    pub at: Px,
    from: u32,
}
impl Spot {
    pub fn all(at: Px) -> Spot {
        Spot { at, from: 0 }
    }
}
/// what stands in the window
#[derive(Default)]
pub struct Board {
    size: (i32, i32),
    tiles: Vec<u64>,
    /// drawn in part only: the rest of it was covered
    half: Vec<bool>,
    seen: Vec<Px>,
    now: Marks,
}
impl Board {
    /// nothing of it is right any more
    pub fn forget(&mut self) {
        self.tiles.clear();
    }
    /// what to draw so that everything that is seen shows `parts`
    pub fn changed(&mut self, parts: &[Part], live: &[List], bg: Color32, size: (i32, i32), seen: &[Px]) -> Vec<Spot> {
        let (cols, rows) = grid(size.0, size.1);
        let n = (cols * rows) as usize;
        if self.size != size || self.tiles.len() != n {
            (self.size, self.tiles, self.half) = (size, vec![0; n], vec![false; n]);
        }
        if self.seen != seen {
            self.seen = seen.to_vec();
            for i in 0..n {
                if std::mem::take(&mut self.half[i]) {
                    self.tiles[i] = 0;
                }
            }
        }
        let now = &mut self.now;
        now.start((cols, rows), mix(3, ink_id(bg)));
        for (k, p) in parts.iter().enumerate() {
            match p {
                Part::Page(_, t) => {
                    for (i, (id, from)) in t.id.iter().zip(&t.from).enumerate().filter(|t| *t.1 .0 != 0) {
                        if *from != 0 {
                            // the number of a shape of the page, counted from 1
                            (now.id[i], now.from[i]) = (0, order(k) + from - 1);
                        }
                        now.id[i] = mix(now.id[i], *id);
                    }
                }
                Part::Live(i) => {
                    if let Some(l) = live.get(*i) {
                        l.mark(now, order(k));
                    }
                }
            }
        }
        let whole = matches!(seen, [s] if s[0] <= 0 && s[1] <= 0 && s[2] >= size.0 && s[3] >= size.1);
        // what lies side by side and starts with the same shape becomes one
        let mut out: Vec<Spot> = vec![];
        let mut add = |at: Px, from: u32| match out.last_mut().filter(|l| l.from == from && [l.at[2], l.at[1], l.at[3]] == [at[0], at[1], at[3]]) {
            Some(l) => l.at[2] = at[2],
            None => out.push(Spot { at, from }),
        };
        for i in 0..n {
            if now.id[i] == self.tiles[i] {
                continue;
            }
            let (x, y) = (i as i32 % cols * TILE, i as i32 / cols * TILE);
            let t = [x, y, (x + TILE).min(size.0), (y + TILE).min(size.1)];
            if whole {
                self.tiles[i] = now.id[i];
                add(t, now.from[i]);
                continue;
            }
            let v: Vec<Px> = seen.iter().filter_map(|s| cut(*s, t)).collect();
            if !v.is_empty() {
                self.tiles[i] = now.id[i];
                self.half[i] = area(&v) < area(&[t]);
                v.into_iter().for_each(|r| add(r, now.from[i]));
            }
        }
        out
    }
}

/// draws lists into a bitmap, only inside the parts it is told. Each shape is gone through once for each row of tiles, however
/// many parts there are in it
#[derive(Default)]
pub struct Brush {
    /// the parts of the band at hand: from, to, the first shape to draw; and the tiles they lie in, one bit each
    runs: Vec<(i32, i32, u32)>,
    mask: Vec<u64>,
    /// for each tile the first part that ends right of where it starts
    first: Vec<u32>,
    /// how much of each pixel a shape covers, as the change from the pixel at its left, and which of them are not 0
    acc: Vec<f32>,
    bits: Vec<u64>,
}
/// one row of a shape while its outlines are added
struct Row<'a> {
    acc: &'a mut [f32],
    bits: &'a mut [u64],
    wide: f32,
}
impl Row<'_> {
    #[inline(always)]
    fn put(&mut self, k: usize, v: f32) {
        self.acc[k] += v;
        self.bits[k >> 6] |= 1 << (k & 63);
    }
    /// An edge that crosses this row, or `d` of its height, from `a` to `b`: exactly the part of each pixel that lies right of it
    #[inline(always)]
    fn edge(&mut self, a: f32, b: f32, mut d: f32) {
        let (mut l, mut r) = if a < b { (a, b) } else { (b, a) };
        if l >= self.wide {
            return;
        }
        if r <= 0.0 {
            return self.put(0, d);
        }
        if l < 0.0 {
            let k = -l / (r - l);
            self.put(0, d * k);
            (l, d) = (0.0, d * (1.0 - k));
        }
        if r > self.wide {
            (r, d) = (self.wide, d * (self.wide - l) / (r - l));
        }
        let (i, j) = (l as usize, r as usize);
        let from = l - i as f32;
        if j == i || j == i + 1 && r == j as f32 {
            let k = d * (0.5 * (l + r) - i as f32);
            self.put(i, d - k);
            self.put(i + 1, k);
            return;
        }
        // over more than one pixel: the first and the last get a triangle, those between equal steps
        let j = if r == j as f32 { j - 1 } else { j };
        let (s, last) = (d / (r - l), r - j as f32);
        let mut was = 0.5 * s * (1.0 - from) * (1.0 - from);
        self.put(i, was);
        for k in i + 1..j {
            let v = s * (k as f32 + 0.5 - l);
            self.put(k, v - was);
            was = v;
        }
        let v = d - 0.5 * s * last * last;
        self.put(j, v - was);
        self.put(j + 1, d - v);
    }
}
impl Brush {
    /// `spots` do not overlap, and none starts more than a tile above the one before it
    #[allow(clippy::too_many_arguments)]
    pub fn draw(&mut self, raster: &Raster, buf: &mut [u32], w: i32, parts: &[Part], live: &[List], bg: Color32, spots: &[Spot]) {
        let mut ys: Vec<i32> = spots.iter().flat_map(|s| [s.at[1], s.at[3]]).collect();
        ys.sort_unstable();
        ys.dedup();
        let mut first = 0;
        for y in ys.windows(2) {
            while spots.get(first).is_some_and(|s| s.at[3] <= y[0]) {
                first += 1;
            }
            self.runs.clear();
            self.runs.extend(spots[first..].iter().take_while(|s| s.at[1] < y[1] + TILE).filter(|s| s.at[1] < y[1] && s.at[3] > y[0]).map(|s| (s.at[0], s.at[2], s.from)));
            if self.runs.is_empty() {
                continue;
            }
            self.runs.sort_unstable();
            self.mask.clear();
            self.mask.resize((w / TILE / 64 + 1) as usize, 0);
            for (a, b, _) in &self.runs {
                (a / TILE..=(b - 1) / TILE).for_each(|t| self.mask[(t / 64) as usize] |= 1 << (t % 64));
            }
            self.first.clear();
            let mut j = 0;
            for t in 0..=w / TILE {
                while self.runs.get(j).is_some_and(|r| r.1 <= t * TILE) {
                    j += 1;
                }
                self.first.push(j as u32);
            }
            for a in (y[0]..y[1]).step_by(BAND as usize) {
                self.band(raster, buf, w, parts, live, bg, a, (a + BAND).min(y[1]));
            }
        }
    }
    /// is any of these columns drawn?
    #[inline(always)]
    fn hit(&self, a: i32, b: i32) -> bool {
        let (a, b) = (a.max(0) / TILE, ((b - 1).max(0) / TILE).min(self.mask.len() as i32 * 64 - 1));
        let bits = |t: i32| if t < 0 { 0 } else { u64::MAX >> (63 - t.min(63)) };
        (a / 64..=b / 64).any(|i| self.mask[i as usize] & bits(b - i * 64) & !bits(a - i * 64 - 1) != 0)
    }
    #[allow(clippy::too_many_arguments)]
    fn band(&mut self, raster: &Raster, buf: &mut [u32], w: i32, parts: &[Part], live: &[List], bg: Color32, y0: i32, y1: i32) {
        let b = (bg.r() as u32) << 16 | (bg.g() as u32) << 8 | bg.b() as u32;
        for (l, r, _) in self.runs.iter().filter(|r| r.2 == 0) {
            for y in y0..y1 {
                buf[(y * w + l) as usize..(y * w + r) as usize].fill(b);
            }
        }
        let from = self.runs.iter().map(|r| r.2).min().unwrap_or(0);
        let all = [self.runs[0].0, y0, self.runs[self.runs.len() - 1].1, y1];
        for (k, p) in parts.iter().enumerate() {
            let l = match p {
                Part::Page(l, _) => l,
                Part::Live(i) => match live.get(*i) {
                    Some(l) => l,
                    None => continue,
                },
            };
            let skip = (from.saturating_sub(order(k)) as usize).min(l.items.len());
            for (n, i) in l.items.iter().enumerate().skip(skip) {
                let Some(c) = cut(i.at, all).filter(|c| self.hit(c[0], c[2])) else { continue };
                let n = order(k) + n as u32;
                match &i.what {
                    What::Steps(o, v) => self.steps(buf, w, c, &l.pts, &l.lines[o.clone()], v, n),
                    What::Path(o, ink) => self.path(buf, w, c, &l.pts, &l.lines[o.clone()], ink, n),
                    What::Line(o, half, ink) => self.line(buf, w, c, &l.pts[l.lines[*o].pts.clone()], *half, ink, n),
                    What::Tris(t) => {
                        for r in self.runs.iter().filter(|r| r.2 <= n) {
                            if let Some(c) = cut(c, [r.0, y0, r.1, y1]).and_then(|c| cut(c, t.clip)) {
                                raster.triangles(buf, w as usize, (c[0], c[1], c[2], c[3]), t);
                            }
                        }
                    }
                }
            }
        }
    }
    /// fills the outlines (what lies inside any of them), with soft edges. Outlines that overlap go around the same way
    #[allow(clippy::too_many_arguments)]
    fn path(&mut self, buf: &mut [u32], w: i32, c: Px, pts: &[[f32; 2]], lines: &[Outline], ink: &Ink, order: u32) {
        let (left, top, right, low) = (c[0] as f32, c[1] as f32, c[2] as f32, c[3] as f32);
        let (wide, high) = ((c[2] - c[0]) as usize, (c[3] - c[1]) as usize);
        let (n, m) = (wide + 2, (wide + 2) / 64 + 1);
        if self.acc.len() < n * high {
            self.acc.resize(n * high, 0.0);
        }
        if self.bits.len() < m * high {
            self.bits.resize(m * high, 0);
        }
        let mut any = false;
        for o in lines {
            // one that lies whole at one side goes around nothing here
            if o.hi[1] <= top || o.lo[1] >= low || o.hi[0] <= left || o.lo[0] >= right || !self.hit(o.lo[0] as i32, o.hi[0] as i32 + 1) {
                continue;
            }
            any = true;
            let v = &pts[o.pts.clone()];
            let mut p = v[v.len() - 1];
            for q in v {
                let (u, d, dir) = if p[1] < q[1] { (p, *q, 1.0) } else { (*q, p, -1.0) };
                p = *q;
                // what lies at the right changes nothing here
                if d[1] <= top || u[1] >= low || u[1] == d[1] || u[0].min(d[0]) >= right {
                    continue;
                }
                let s = (d[0] - u[0]) / (d[1] - u[1]);
                let (from, to) = (u[1].max(top) - top, d[1].min(low) - top);
                let x = u[0] - left + (top - u[1]) * s;
                let mut y = from;
                let mut r = from as usize;
                while y < to {
                    let end = to.min((r + 1) as f32);
                    let mut row = Row { acc: &mut self.acc[r * n..(r + 1) * n], bits: &mut self.bits[r * m..(r + 1) * m], wide: wide as f32 };
                    row.edge(x + y * s, x + end * s, dir * (end - y));
                    (y, r) = (end, r + 1);
                }
            }
        }
        if !any {
            return;
        }
        for r in 0..high {
            let y = c[1] + r as i32;
            let row = &mut buf[(y * w) as usize..((y + 1) * w) as usize];
            let (mut sum, mut was) = (0.0f32, usize::MAX);
            // one colour for all of this row, or none
            let one = match ink {
                Ink::Flat(c) => Some(tone(*c)),
                Ink::Rows(a, n, v) => Some(tone(v[(((y - a) / n).max(0) as usize).min(v.len() - 1)])),
                Ink::Cols(..) => None,
            };
            let mut j = self.first[(c[0] / TILE) as usize] as usize;
            // from one change to the next it is covered as much
            let mut span = |a: usize, b: usize, sum: f32| {
                let k = sum.abs();
                if k <= 0.004 {
                    return;
                }
                let k = (k.min(1.0) * 256.0 + 0.5) as u32;
                let (a, b) = (c[0] + a as i32, c[0] + b.min(wide) as i32);
                while self.runs.get(j).is_some_and(|q| q.1 <= a) {
                    j += 1;
                }
                for q in self.runs[j..].iter().take_while(|q| q.0 < b) {
                    let (a, b) = (a.max(q.0) as usize, b.min(q.1) as usize);
                    if a >= b || q.2 > order {
                        continue;
                    }
                    match (one, ink) {
                        (Some(s), _) => flat(&mut row[a..b], s, k),
                        (_, Ink::Cols(at, v)) => {
                            let mut a = a;
                            while a < b {
                                let to = ((a as i32 / STEP + 1) * STEP).min(b as i32) as usize;
                                flat(&mut row[a..to], tone(col(v, *at, a as i32)), k);
                                a = to;
                            }
                        }
                        _ => {}
                    }
                }
            };
            for i in 0..m {
                let mut b = std::mem::take(&mut self.bits[r * m + i]);
                while b != 0 {
                    let k = i * 64 + b.trailing_zeros() as usize;
                    b &= b - 1;
                    if was < k {
                        span(was, k, sum);
                    }
                    sum += std::mem::take(&mut self.acc[r * n + k]);
                    was = k;
                }
            }
            if was < wide {
                span(was, wide, sum);
            }
        }
    }
    /// A line, one straight piece after the other. How far a pixel is from its middle says how much of it is covered; where two
    /// pieces meet each pixel belongs to one of them, and only the two ends of the line are soft
    #[allow(clippy::too_many_arguments)]
    fn line(&mut self, buf: &mut [u32], w: i32, c: Px, pts: &[[f32; 2]], half: f32, ink: &Ink, order: u32) {
        let (far, most) = (half + 0.5, (2.0 * half).min(1.0) * 256.0);
        let (left, top, right, low) = (c[0] as f32, c[1] as f32, c[2] as f32, c[3] as f32);
        for (i, e) in pts.windows(2).enumerate() {
            let (lo, hi) = (e[0][1].min(e[1][1]) - far, e[0][1].max(e[1][1]) + far);
            let (x0, x1) = (e[0][0].min(e[1][0]) - far, e[0][0].max(e[1][0]) + far);
            if hi <= top || lo >= low || x1 <= left || x0 >= right || !self.hit(x0 as i32, x1 as i32 + 1) {
                continue;
            }
            let Some(q) = Piece::new(e[0], e[1]) else { continue };
            let (first, last) = (i == 0, i + 2 == pts.len());
            let (dx, dy) = (q.dir[0], q.dir[1]);
            let from = if first { [0.0; 2] } else { q.bend(Piece::new(pts[i - 1], e[0])) };
            let to = if last { [0.0; 2] } else { q.bend(Piece::new(e[1], pts[i + 2])) };
            // more than 0: past its start, past its end
            let begun = |x: f32, y: f32| (x - e[0][0]) * from[0] + (y - e[0][1]) * from[1];
            let done = |x: f32, y: f32| (x - e[1][0]) * to[0] + (y - e[1][1]) * to[1];
            if dx.abs() > dy.abs() && q.long < 32.0 {
                // short and flat, like the pieces of a wave: column by column, each has only a few pixels
                let (slope, high) = (dy / dx, far / dx.abs());
                let mut j = usize::MAX;
                let mut tile = i32::MIN;
                for x in ((x0.max(left) + 0.5) as i32).max(c[0])..((x1.min(right) + 0.5) as i32).min(c[2]) {
                    if x / TILE != tile {
                        tile = x / TILE;
                        j = self.first[tile as usize] as usize;
                    }
                    while self.runs.get(j).is_some_and(|r| r.1 <= x) {
                        j += 1;
                    }
                    let Some(r) = self.runs.get(j) else { break };
                    if r.0 > x || r.2 > order {
                        continue;
                    }
                    let mx = x as f32 + 0.5;
                    let ex = mx - q.p[0];
                    let mid = q.p[1] + ex * slope;
                    let (a, b) = (((mid - high).max(lo).max(top) + 0.5) as i32, ((mid + high).min(hi).min(low).max(0.0) + 0.5) as i32);
                    if a >= b {
                        continue;
                    }
                    let one = match ink {
                        Ink::Flat(c) => tone(*c),
                        Ink::Rows(..) => 0,
                        Ink::Cols(at, v) => tone(col(v, *at, x)),
                    };
                    for y in a..b {
                        let my = y as f32 + 0.5;
                        let ey = my - q.p[1];
                        let (t, n) = (ex * dx + ey * dy, ey * dx - ex * dy);
                        let head = if first { (t + 0.5).min(1.0) } else if begun(mx, my) >= 0.0 { 1.0 } else { 0.0 };
                        let tail = if last { (q.long - t + 0.5).min(1.0) } else if done(mx, my) < 0.0 { 1.0 } else { 0.0 };
                        let much = ((far - n.abs()) * 256.0).min(most) * head.min(tail);
                        if much >= 1.0 {
                            let s = if let Ink::Rows(at, n, v) = ink { tone(v[(((y - at) / n).max(0) as usize).min(v.len() - 1)]) } else { one };
                            let d = &mut buf[(y * w + x) as usize];
                            *d = lay(*d, thin(s, much as u32));
                        }
                    }
                }
                continue;
            }
            // where its middle is in each row, and how wide it is there
            let (slope, wide) = if dy.abs() > 1e-3 { (dx / dy, far / dy.abs()) } else { (0.0, 1e6) };
            for y in ((lo.max(top) + 0.5) as i32).max(c[1])..((hi.min(low) + 0.5) as i32).min(c[3]) {
                let my = y as f32 + 0.5;
                let mid = q.p[0] + (my - q.p[1]) * slope;
                // the pixels whose middle lies in it
                let (a, b) = (((mid - wide).max(x0).max(left) + 0.5) as i32, ((mid + wide).min(x1).min(right).max(0.0) + 0.5) as i32);
                if a >= b {
                    continue;
                }
                for r in self.runs[self.first[(a / TILE) as usize] as usize..].iter().take_while(|r| r.0 < b) {
                    let (a, b) = (a.max(r.0), b.min(r.1));
                    if a >= b || r.2 > order {
                        continue;
                    }
                    let row = &mut buf[(y * w + a) as usize..(y * w + b) as usize];
                    let (ex, ey) = (a as f32 + 0.5 - q.p[0], my - q.p[1]);
                    // along the piece, and away from its middle
                    let (t0, n0) = (ex * dx + ey * dy, ey * dx - ex * dy);
                    let one = match ink {
                        Ink::Flat(c) => Some(tone(*c)),
                        Ink::Rows(a, n, v) => Some(tone(v[(((y - a) / n).max(0) as usize).min(v.len() - 1)])),
                        Ink::Cols(..) => None,
                    };
                    let s = |x: i32| match (one, ink) {
                        (Some(c), _) => c,
                        (_, Ink::Cols(at, v)) => tone(col(v, *at, x)),
                        _ => 0,
                    };
                    let t1 = t0 + (b - a - 1) as f32 * dx;
                    let ends = [a as f32 + 0.5, b as f32 - 0.5];
                    let inside = if first { t0.min(t1) >= 0.5 } else { ends.iter().all(|x| begun(*x, my) > 0.01) };
                    if inside && if last { t0.max(t1) < q.long - 0.5 } else { ends.iter().all(|x| done(*x, my) < -0.01) } {
                        // no end near
                        let mut n = n0;
                        let mut a = a;
                        let mut rest = row;
                        #[cfg(target_arch = "x86_64")]
                        // SAFETY: every x86-64 processor has SSE2
                        unsafe {
                            use std::arch::x86_64::*;
                            let (far, most, all) = (_mm_set1_ps(far), _mm_set1_ps(most), _mm_set1_ps(256.0));
                            let (step, sign) = (_mm_set1_ps(4.0 * dy), _mm_set1_ps(-0.0));
                            let mut m = _mm_sub_ps(_mm_set1_ps(n), _mm_mul_ps(_mm_set_ps(3.0, 2.0, 1.0, 0.0), _mm_set1_ps(dy)));
                            let mut c = one.map(|c| [c; 4]);
                            let mut it = rest.chunks_exact_mut(4);
                            for d in it.by_ref() {
                                let k = _mm_min_ps(_mm_mul_ps(_mm_sub_ps(far, _mm_andnot_ps(sign, m)), all), most);
                                let k = _mm_cvttps_epi32(_mm_max_ps(k, _mm_setzero_ps()));
                                if _mm_movemask_epi8(_mm_cmpgt_epi32(k, _mm_setzero_si128())) != 0 {
                                    if one.is_none() {
                                        let (l, r) = (s(a), s(a + 3));
                                        c = Some(if l == r { [l; 4] } else { [l, s(a + 1), s(a + 2), r] });
                                    }
                                    four(d, k, c.unwrap_or_default());
                                }
                                m = _mm_sub_ps(m, step);
                                a += 4;
                            }
                            rest = it.into_remainder();
                            n = _mm_cvtss_f32(m);
                        }
                        for (d, x) in rest.iter_mut().zip(a..) {
                            let k = ((far - n.abs()) * 256.0).min(most) as i32;
                            n -= dy;
                            if k > 0 {
                                *d = lay(*d, thin(s(x), k as u32));
                            }
                        }
                        continue;
                    }
                    for (k, d) in row.iter_mut().enumerate() {
                        let f = k as f32;
                        let (t, n) = (t0 + f * dx, n0 - f * dy);
                        let head = if first { t + 0.5 } else if begun(a as f32 + 0.5 + f, my) >= 0.0 { 1.0 } else { 0.0 };
                        let tail = if last { q.long - t + 0.5 } else if done(a as f32 + 0.5 + f, my) < 0.0 { 1.0 } else { 0.0 };
                        let much = ((far - n.abs()) * 256.0).min(most) * head.min(tail).clamp(0.0, 1.0);
                        if much >= 1.0 {
                            *d = lay(*d, thin(s(a + k as i32), much as u32));
                        }
                    }
                }
            }
        }
    }
    /// Colours side by side. In each row the next one is laid over the end of the one before, as much as the line between them
    /// leaves of each pixel
    #[allow(clippy::too_many_arguments)]
    fn steps(&mut self, buf: &mut [u32], w: i32, c: Px, pts: &[[f32; 2]], lines: &[Outline], inks: &[Color32], order: u32) {
        let ys = &pts[lines[0].pts.clone()];
        let ink: Vec<u64> = inks.iter().map(|c| tone(*c)).collect();
        let mut j = ys.partition_point(|q| q[1] <= c[1] as f32 + 0.5).clamp(1, ys.len() - 1);
        for y in c[1]..c[3] {
            let my = y as f32 + 0.5;
            while j + 1 < ys.len() && ys[j][1] <= my {
                j += 1;
            }
            let (y0, high) = (ys[j - 1][1], ys[j][1] - ys[j - 1][1]);
            let row = &mut buf[(y * w) as usize..((y + 1) * w) as usize];
            // where line `i` is in this row, and over how many pixels it goes from one side to the other
            let at = |i: usize| {
                let v = &pts[lines[i].pts.clone()];
                let s = (v[j][0] - v[j - 1][0]) / high;
                (v[j - 1][0] + (my - y0) * s, s.abs().max(1.0))
            };
            let mut now = at(0);
            // right of the last line there is nothing, also where all of them run together
            let (x, soft) = at(ink.len());
            let stop = ((x + soft * 0.5 - 0.5).max(0.0).ceil() as i32).min(c[2]);
            for (i, s) in ink.iter().enumerate() {
                let next = at(i + 1);
                let last = i + 1 == ink.len();
                // from the first pixel it has a part of, over the first that is whole, to the last the next line leaves whole
                let from = ((now.0 - now.1 * 0.5 - 0.5).max(0.0) as i32).max(c[0]);
                let end = (((next.0 + if last { -0.5 } else { 0.5 } * next.1 + 0.5).max(0.0)) as i32 + !last as i32).min(stop);
                let full = ((now.0 + now.1 * 0.5 + 0.5).max(0.0) as i32).clamp(from, end.max(from));
                let part = |row: &mut [u32], a: i32, b: i32, k: &dyn Fn(i32) -> f32| {
                    for x in a..b {
                        let r = self.runs[self.first[(x / TILE) as usize] as usize..].iter().find(|r| r.1 > x);
                        if r.is_some_and(|r| r.0 <= x && r.2 <= order) {
                            let k = (k(x).clamp(0.0, 1.0) * 256.0 + 0.5) as u32;
                            row[x as usize] = lay(row[x as usize], thin(*s, k));
                        }
                    }
                };
                part(row, from, full.min(c[2]), &|x| (x as f32 + 0.5 - now.0) / now.1 + 0.5);
                if last {
                    part(row, full.max(end), ((next.0 + next.1 * 0.5 + 0.5).max(0.0) as i32 + 1).min(c[2]), &|x| (next.0 - x as f32 - 0.5) / next.1 + 0.5);
                }
                if full < end {
                    for r in self.runs[self.first[(full / TILE) as usize] as usize..].iter().take_while(|r| r.0 < end).filter(|r| r.2 <= order) {
                        let (a, b) = (full.max(r.0), end.min(r.1));
                        if a < b {
                            row[a as usize..b as usize].fill(pack(*s));
                        }
                    }
                }
                now = next;
            }
        }
    }
}
/// the four parts of a colour, 16 bits apart: one multiplication does all of them
const PARTS: u64 = 0x00FF_00FF_00FF_00FF;
#[inline(always)]
fn tone(c: Color32) -> u64 {
    let [r, g, b, a] = c.to_array().map(|v| v as u64);
    b | r << 16 | g << 32 | a << 48
}
#[inline(always)]
fn thin(s: u64, k: u32) -> u64 {
    (s * k as u64) >> 8 & PARTS
}
#[inline(always)]
fn pack(s: u64) -> u32 {
    (s & 0xFF00FF | s >> 24 & 0xFF00) as u32
}
/// this colour over the pixel
#[inline(always)]
fn lay(d: u32, s: u64) -> u32 {
    let a = s >> 48;
    let d = (d as u64 | (d as u64) << 24) & 0x0000_00FF_00FF_00FF;
    // rounded, so that a colour over itself stays what it is
    pack(s + ((d * (256 - (a + (a >> 7))) + 0x0000_007F_007F_007F) >> 8 & PARTS))
}
/// `k` of 256 parts of a colour over these pixels
#[inline(always)]
fn flat(row: &mut [u32], s: u64, k: u32) {
    let s = thin(s, k);
    if s >> 48 >= 255 {
        row.fill(pack(s));
    } else {
        let mut four = row.chunks_exact_mut(4);
        #[cfg(target_arch = "x86_64")]
        // SAFETY: every x86-64 processor has SSE2, and each piece is four pixels long
        unsafe {
            use std::arch::x86_64::*;
            let a = (s >> 48) as i16;
            let (zero, keep, half) = (_mm_setzero_si128(), _mm_set1_epi16(256 - (a + (a >> 7))), _mm_set1_epi16(127));
            let add = _mm_set1_epi32(pack(s) as i32);
            for d in four.by_ref() {
                let v = _mm_loadu_si128(d.as_ptr().cast());
                let part = |v| _mm_srli_epi16::<8>(_mm_add_epi16(_mm_mullo_epi16(v, keep), half));
                let v = _mm_packus_epi16(part(_mm_unpacklo_epi8(v, zero)), part(_mm_unpackhi_epi8(v, zero)));
                _mm_storeu_si128(d.as_mut_ptr().cast(), _mm_add_epi8(v, add));
            }
        }
        for d in four.into_remainder() {
            *d = lay(*d, s);
        }
    }
}
/// Four pixels of a line: how much of each is covered (0 to 256), and their colours one after the other
#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn four(d: &mut [u32], k: std::arch::x86_64::__m128i, s: [u64; 4]) {
    use std::arch::x86_64::*;
    // SAFETY: every x86-64 processor has SSE2, and `d` is checked to hold four pixels
    unsafe {
        let d = &mut d[..4];
        let k = _mm_packs_epi32(k, k);
        let k = _mm_unpacklo_epi16(k, k);
        let two = |v: __m128i, k: __m128i, a: u64, b: u64| {
            let s = _mm_srli_epi16::<8>(_mm_mullo_epi16(_mm_set_epi64x(b as i64, a as i64), k));
            let a = _mm_shufflehi_epi16::<0xFF>(_mm_shufflelo_epi16::<0xFF>(s));
            let keep = _mm_sub_epi16(_mm_set1_epi16(256), _mm_add_epi16(a, _mm_srli_epi16::<7>(a)));
            // the colours lie blue, red, green: the pixels blue, green, red
            let s = _mm_shufflehi_epi16::<0b11_01_10_00>(_mm_shufflelo_epi16::<0b11_01_10_00>(s));
            let s = _mm_and_si128(s, _mm_set1_epi64x(0x0000_FFFF_FFFF_FFFF));
            _mm_add_epi16(s, _mm_srli_epi16::<8>(_mm_add_epi16(_mm_mullo_epi16(v, keep), _mm_set1_epi16(127))))
        };
        let (v, zero) = (_mm_loadu_si128(d.as_ptr().cast()), _mm_setzero_si128());
        let lo = two(_mm_unpacklo_epi8(v, zero), _mm_unpacklo_epi32(k, k), s[0], s[1]);
        let hi = two(_mm_unpackhi_epi8(v, zero), _mm_unpackhi_epi32(k, k), s[2], s[3]);
        _mm_storeu_si128(d.as_mut_ptr().cast(), _mm_packus_epi16(lo, hi));
    }
}
#[inline(always)]
fn col(v: &[Color32], a: i32, x: i32) -> Color32 {
    v[(((x - a) / STEP).max(0) as usize).min(v.len() - 1)]
}
/// The rectangles in which these parts are shown. Each one takes about as long as so many pixels: two that leave little between
/// them become one
pub fn together(v: &[Spot]) -> Vec<Px> {
    const ONE: i64 = 6000;
    let more = |a: &Px, b: &Px| {
        let u = [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])];
        (area(&[u]) - area(&[*a]) - area(&[*b]), u)
    };
    let mut out: Vec<Px> = vec![];
    let mut row: Vec<Px> = vec![];
    let mut first = 0;
    let mut i = 0;
    while i < v.len() {
        // what starts at one height
        let y = v[i].at[1];
        row.clear();
        while i < v.len() && v[i].at[1] == y {
            match row.last_mut().map(|l| (more(l, &v[i].at), l)).filter(|m| m.0 .0 <= ONE) {
                Some(((_, u), l)) => *l = u,
                None => row.push(v[i].at),
            }
            i += 1;
        }
        let new = out.len();
        for r in &row {
            match out[first..new].iter_mut().map(|l| (more(l, r), l)).filter(|m| m.0 .0 <= ONE).min_by_key(|m| m.0 .0) {
                Some(((_, u), l)) => *l = u,
                None => out.push(*r),
            }
        }
        while first < out.len() && out[first][3] < y {
            first += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn square(l: &mut List, r: [f32; 4], c: Color32) {
        for p in [[r[0], r[1]], [r[2], r[1]], [r[2], r[3]], [r[0], r[3]]] {
            l.to(p);
        }
        l.fill(Ink::Flat(c), [0, 0, 640, 320]);
    }
    fn two(x: f32) -> Vec<List> {
        let mut l = List::default();
        square(&mut l, [10.0, 10.0, 40.0, 40.0], Color32::RED);
        square(&mut l, [x, 100.0, x + 20.0, 120.0], Color32::WHITE);
        vec![l]
    }
    /// four pixels at a time give the same as one after the other
    #[test]
    fn four_at_once_are_the_same() {
        let under = |i: u32| i.wrapping_mul(0x9E37_79B1) >> 8;
        for a in [0u8, 1, 60, 127, 128, 200, 254, 255] {
            let s = tone(Color32::from_rgba_unmultiplied(250, 40, 130, a));
            for k in [1u32, 77, 128, 255, 256] {
                let mut v: Vec<u32> = (0..103).map(under).collect();
                let one: Vec<u32> = v.iter().map(|d| lay(*d, thin(s, k))).collect();
                #[cfg(target_arch = "x86_64")]
                for (i, d) in v.clone().chunks_exact_mut(4).enumerate() {
                    // SAFETY: every x86-64 processor has SSE2
                    four(d, unsafe { std::arch::x86_64::_mm_set1_epi32(k as i32) }, [s; 4]);
                    assert_eq!(d, &one[i * 4..i * 4 + 4], "line, alpha {a}, {k} of 256");
                }
                flat(&mut v, s, k);
                assert_eq!(v, one, "fill, alpha {a}, {k} of 256");
            }
        }
    }
    /// a line that bends has no gap where its pieces meet, whichever way they are drawn
    #[test]
    fn no_gap_at_a_bend() {
        for n in [9, 24, 60] {
            let mut l = List::default();
            (0..=n).for_each(|i| l.to([(i as f32 * 6.2 / n as f32).cos() * 90.0 + 300.4, (i as f32 * 6.2 / n as f32).sin() * 90.0 + 150.7]));
            l.close();
            let pts = l.pts.clone();
            l.line(4.0, Ink::Flat(Color32::WHITE), ALL);
            let mut buf = vec![0u32; 640 * 320];
            Brush::default().draw(&Raster::default(), &mut buf, 640, &[Part::Live(0)], &[l], Color32::BLACK, &[Spot::all(ALL)]);
            for p in &pts[1..n] {
                // the four pixels around each bend lie whole in the line
                for (x, y) in [(-1, -1), (0, -1), (-1, 0), (0, 0)] {
                    let (x, y) = ((p[0] + 0.5) as i32 + x, (p[1] + 0.5) as i32 + y);
                    let k = buf[(y * 640 + x) as usize] & 255;
                    assert!(k > 240, "{n} pieces, {p:?}, pixel {x},{y}: {k} of 255");
                }
            }
        }
    }
    /// a line in short pieces is drawn column by column, one long piece row by row: both look the same
    #[test]
    fn short_pieces_look_like_a_long_one() {
        for (rise, half) in [(0.0, 0.8), (3.3, 0.6), (31.0, 1.4), (-77.0, 1.0), (-140.0, 2.0)] {
            let [a, b] = [1, 25].map(|n| {
                let mut l = List::default();
                (0..=n).for_each(|i| l.to([20.5 + 200.0 * i as f32 / n as f32, 160.3 + rise * i as f32 / n as f32]));
                l.close();
                l.line(half * 2.0, Ink::Flat(Color32::WHITE), ALL);
                let mut buf = vec![0u32; 640 * 320];
                Brush::default().draw(&Raster::default(), &mut buf, 640, &[Part::Live(0)], &[l], Color32::BLACK, &[Spot::all(ALL)]);
                buf
            });
            let lit = a.iter().filter(|p| **p != 0).count();
            assert!(lit > 200, "drawn at all: {lit}");
            let most = a.iter().zip(&b).map(|(a, b)| (a & 255).abs_diff(b & 255)).max();
            assert!(most <= Some(24), "rise {rise}, half {half}: {most:?} of 255 apart");
        }
    }
    const ALL: Px = [0, 0, 640, 320];
    fn px(v: Vec<Spot>) -> Vec<Px> {
        v.into_iter().map(|s| s.at).collect()
    }
    #[test]
    fn only_what_changed_is_drawn_again() {
        let (mut b, parts) = (Board::default(), [Part::Live(0)]);
        let mut go = |x: f32, seen: &[Px]| b.changed(&parts, &two(x), Color32::BLACK, (640, 320), seen);
        assert_eq!(area(&px(go(100.0, &[ALL]))), 640 * 320, "the first time all of it");
        assert!(go(100.0, &[ALL]).is_empty(), "nothing changed, nothing is drawn");
        // the square moved to another tile: the one it left and the one it is in
        let v = px(go(200.0, &[ALL]));
        assert!(v.len() == 4 && v.iter().step_by(2).all(|r| r[0] <= 100 && r[2] >= 120) && v.iter().skip(1).step_by(2).all(|r| r[0] <= 200 && r[2] >= 220) && area(&v) <= 2 * 48 * 48, "{v:?}");
    }
    #[test]
    fn the_covered_half_waits_until_it_is_seen() {
        let (mut b, parts) = (Board::default(), [Part::Live(0)]);
        let mut go = |x: f32, seen: &[Px]| b.changed(&parts, &two(x), Color32::BLACK, (640, 320), seen);
        go(100.0, &[ALL]);
        let left = [0, 0, 300, 320];
        // it moves behind the other window: only the place it left is drawn
        let v = px(go(400.0, &[left]));
        assert!(v.iter().all(|r| r[0] >= 96 && r[2] <= 128) && area(&v) >= 400, "{v:?}");
        assert!(go(450.0, &[left]).is_empty(), "moves where nobody sees it");
        // through a tile that is seen in part: never a pixel beyond the edge
        let v = px(go(290.0, &[left]));
        assert!(!v.is_empty() && v.iter().all(|r| cut(*r, left) == Some(*r)), "{v:?}");
        assert!(go(290.0, &[left]).is_empty());
        // covered whole, then seen again: what is old there, and no more
        assert!(go(500.0, &[]).is_empty());
        let v = px(go(500.0, &[ALL]));
        assert!(v.iter().any(|r| r[0] <= 500 && r[2] >= 520) && area(&v) < 640 * 320 / 2, "{v:?}");
        assert!(go(500.0, &[ALL]).is_empty());
    }
    #[test]
    fn a_shape_covers_what_it_should_and_overlaps_once() {
        let draw = |l: List| {
            let mut b = vec![0u32; 20 * 10];
            let (r, p) = (Raster::default(), [Part::Live(0)]);
            Brush::default().draw(&r, &mut b, 20, &p, &[l], Color32::BLACK, &[Spot::all([0, 0, 20, 10])]);
            b
        };
        let half = Color32::from_rgba_premultiplied(100, 0, 0, 128);
        let mut l = List::default();
        for x in [2.0, 4.0] {
            for p in [[x, 2.0], [x + 5.5, 2.0], [x + 5.5, 6.0], [x, 6.0]] {
                l.to(p);
            }
            l.close();
        }
        l.fill(Ink::Flat(half), [0, 0, 20, 10]);
        let b = draw(l);
        for y in 0..10 {
            for x in 0..20 {
                let want = if (2..6).contains(&y) { if (2..9).contains(&x) { 100 } else if x == 9 { 50 } else { 0 } } else { 0 };
                assert_eq!(b[y * 20 + x] >> 16, want, "{x},{y}");
            }
        }
        // clipped at the left and the right it fills to the edge, no further
        let mut l = List::default();
        for p in [[-50.0, -50.0], [90.0, -50.0], [90.0, 90.0], [-50.0, 90.0]] {
            l.to(p);
        }
        l.fill(Ink::Flat(Color32::WHITE), [3, 1, 17, 9]);
        let b = draw(l);
        assert_eq!(b.iter().filter(|p| **p == 0xffffff).count(), 14 * 8);
        // a number that is none draws nothing
        let mut l = List::default();
        for p in [[f32::NAN, 0.0], [9.0, 0.0], [9.0, 9.0]] {
            l.to(p);
        }
        l.fill(Ink::Flat(Color32::WHITE), [0, 0, 20, 10]);
        assert!(l.items.is_empty() && draw(l).iter().all(|p| *p == 0));
    }
    /// a picture of all kinds of shapes that move a little: large and small, whole and half clear, cut, with holes and colours
    fn busy(k: f32) -> Vec<List> {
        let (mut l, all) = (List::default(), [0, 0, 640, 320]);
        let poly = |l: &mut List, x: f32, y: f32, r: f32, n: usize, a: f32| {
            for i in 0..n {
                let t = a + i as f32 * std::f32::consts::TAU / n as f32;
                l.to([x + t.cos() * r, y + t.sin() * r]);
            }
            l.close();
        };
        square(&mut l, [0.0, 0.0, 640.0, 200.0], Color32::from_rgb(9, 20, 40));
        poly(&mut l, 320.0 + k, 160.0, 150.0, 40, k * 0.1);
        l.fill(Ink::Flat(Color32::from_rgb(60, 70, 80)), all);
        poly(&mut l, 300.0, 160.0 + k * 0.3, 120.0, 40, 0.0);
        l.fill(Ink::Rows(0, 1, (0..320).map(|y| Color32::from_rgb(y as u8, 40, 200)).collect()), [0, 0, 640, 250]);
        poly(&mut l, 310.0, 150.0, 90.0, 5, k * 0.2);
        poly(&mut l, 330.0, 160.0, 60.0, 7, -k * 0.1);
        l.fill(Ink::Flat(Color32::from_rgba_premultiplied(60, 0, 40, 90)), all);
        poly(&mut l, 320.0, 160.0, 300.0, 4, 0.0);
        l.fill(Ink::Cols(0, (0..640 / STEP).map(|x| Color32::from_black_alpha((x * STEP / 4) as u8)).collect()), [100, 30, 500, 300]);
        for i in 0..12 {
            let x = (i as f32 * 57.0 + k * (3.0 + i as f32)) % 660.0 - 20.0;
            square(&mut l, [x, 20.0 + i as f32 * 24.0, x + 40.3, 22.5 + i as f32 * 24.0], if i % 2 == 0 { Color32::WHITE } else { Color32::from_white_alpha(70) });
        }
        for i in 0..40 {
            l.to([i as f32 * 14.0 + 20.3, 200.0 + 90.0 * (i as f32 * 0.7 + k).sin()]);
        }
        l.line(2.2, Ink::Cols(16, (0..70).map(|x| Color32::from_white_alpha(80 + x * 2)).collect()), [30, 0, 610, 280]);
        for i in 0..20 {
            let t = i as f32 * 0.4 + k * 0.05;
            l.to([400.0 + t * 20.0 * t.cos(), 160.0 + t * 15.0 * t.sin()]);
        }
        l.line(1.4, Ink::Rows(8, 8, (0..40).map(|x| Color32::from_white_alpha(250 - x * 4)).collect()), all);
        for i in 0..5 {
            for j in 0..12 {
                l.to([430.0 + i as f32 * (30.0 + k) + 9.0 * (j as f32 * 0.8 + k).sin(), 215.0 + j as f32 * 9.0]);
            }
            l.close();
        }
        l.steps(vec![Color32::RED, Color32::BLUE, Color32::from_rgb(9, 99, 9), Color32::GOLD], [0, 0, 630, 300]);
        square(&mut l, [k * 7.0, 60.0, k * 7.0 + 200.0, 260.0], Color32::from_rgb(1, 90, 3));
        poly(&mut l, 100.0 + k * 7.0, 160.0, 40.0, 5, k);
        l.fill(Ink::Flat(Color32::GOLD), all);
        vec![l]
    }
    #[test]
    fn drawn_piece_by_piece_it_is_the_whole_picture() {
        let (r, parts) = (Raster::default(), [Part::Live(0)]);
        let (w, h) = (640, 320);
        for seen in [vec![ALL], vec![[0, 0, 300, 320], [300, 100, 640, 320]]] {
            let (mut board, mut brush, mut buf) = (Board::default(), Brush::default(), vec![0u32; w * h]);
            let mut drawn = 0;
            for i in 0..60 {
                let l = busy(i as f32 * 0.37);
                let v = board.changed(&parts, &l, Color32::BLACK, (w as i32, h as i32), &seen);
                for s in &v {
                    assert!(area(&seen.iter().filter_map(|a| cut(s.at, *a)).collect::<Vec<_>>()) == area(&[s.at]), "over what covers it: {s:?}");
                    drawn += area(&[s.at]);
                }
                brush.draw(&r, &mut buf, w as i32, &parts, &l, Color32::BLACK, &v);
                let shown = together(&v);
                assert!(v.iter().all(|s| area(&shown.iter().filter_map(|a| cut(s.at, *a)).collect::<Vec<_>>()) >= area(&[s.at])), "all that was drawn is shown");
                let mut whole = vec![0u32; w * h];
                brush.draw(&r, &mut whole, w as i32, &parts, &l, Color32::BLACK, &[Spot::all(ALL)]);
                for s in &seen {
                    for y in s[1]..s[3] {
                        for x in s[0]..s[2] {
                            let k = y as usize * w + x as usize;
                            assert!([16, 8, 0].iter().all(|m| (buf[k] >> m & 255).abs_diff(whole[k] >> m & 255) <= 1), "picture {i}, {x},{y}: {:06x} and {:06x}", buf[k], whole[k]);
                        }
                    }
                }
            }
            assert!(drawn < 60 * (w * h) as i64 * 7 / 10, "{drawn}");
        }
    }
}
