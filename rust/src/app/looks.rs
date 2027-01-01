//! The painters of the themes. Each gets the same readings and motion (`scene.rs`) and draws them its own way. Numbers are
//! the readings, amber is only what lies over the limit, a fan is one row of a list and never a place in the PC.

use super::scene::{ago_text, hex, mix, mix3, rgb, soft, Al, Canvas, Fan, Hit, Rgb, View, AMB, AMBER, DIM, MINUTES, P, PAGE, TEXT};
use super::tone::{state_word, speed};
use crate::net;
use egui::Color32;
use std::cell::Cell;
use std::f32::consts::{PI, TAU};

const SOFT: Color32 = hex(0xE4E8EB);
/// the ground of a Push row at full speed: dark enough for orange and red words on it (4.5)
pub const ROW_FULL: Rgb = [20.0, 58.0, 90.0];
/// a fan whose speed nothing reads: grey in every theme, and it stands
const GREY: Rgb = [84.0, 95.0, 106.0];
fn degrees(t: f64) -> String {
    format!("{}°", net::rint(t))
}
/// a temperature in large digits, its foot at y, and what it is of in the line below
#[allow(clippy::too_many_arguments)]
fn large(c: &mut Canvas, v: &View, gpu: bool, x: f32, y: f32, size: f32, sub: f32) {
    let (t, name, ink, word) = if gpu { (v.s.gpu, "GPU", v.s.ink.gpu, v.s.ink.gpu_word) } else { (v.s.cpu, "CPU", v.s.ink.cpu, v.s.ink.cpu_word) };
    let say = format!("{name}, {}", if t.is_some() { word } else { "no reading" });
    c.text(&t.map_or("-".into(), degrees), x, y, size, ink, Al::Left, true);
    c.lit(&[(state_word(word), ink)], |c| c.text(&say, x + 4.0, y + size * 0.14 + sub, sub, SOFT, Al::Left, false));
}
/// how wide the column of the large temperatures at the left is. The scale starts right of it, so no edge, line or shape of
/// the heat ever runs through them
fn column(c: &Canvas, v: &View, x: f32, sub: f32) -> f32 {
    // "no reading" also stands for a reading that is old, so a number that is there may have it too
    let say = |n: &str, word: &str| c.wide(&format!("{n}, {}", if word == "no reading" { word } else { "normal" }), sub, false);
    let cpu = say("CPU", if v.s.cpu.is_some() { v.s.ink.cpu_word } else { "no reading" });
    cpu.max(v.s.gpu.map_or(0.0, |_| say("GPU", v.s.ink.gpu_word))) + x + 14.0
}
/// the size at which a temperature fits into this much width
fn fit(c: &Canvas, t: Option<f64>, size: f32, room: f32) -> f32 {
    let w = c.wide(if t.is_some_and(|t| t >= 99.5) { "100°" } else { "88°" }, size, true);
    if w > room { size * room / w * 0.96 } else { size }
}
/// how wide the words of the fans are, at most `most`; as wide for every speed, so nothing shifts when one changes
fn words_room(c: &Canvas, v: &View, big: f32, most: f32) -> f32 {
    v.s.fans.iter().map(|f| Fan { name: String::new(), pct: f.pct.map(|_| 100.0), rpm: f.rpm.map(|_| 8888.0), set_only: f.set_only, has: f.has, ..Default::default() }.words()).zip(&v.s.fans).map(|((a, b), f)| c.wide(&a, big, true).max(c.wide(&format!("{}, {b}", f.name), 13.0, false))).fold(60.0, f32::max).min(most)
}
/// "900 rpm" with room for a fourth digit, so that what stands before or behind the number stays where it is
fn steady(t: &str) -> String {
    let n = t.chars().take_while(|c| c.is_ascii_digit()).count();
    if n > 0 && t[n..].starts_with(" rpm") { "\u{2007}".repeat(4usize.saturating_sub(n)) + t } else { t.into() }
}
/// a fan's percent and name, right-aligned at x around the height y, in a row `lh` high
#[allow(clippy::too_many_arguments)]
fn fan_words(c: &mut Canvas, f: &Fan, [ink, rpm]: [Color32; 2], x: f32, y: f32, room: f32, big: f32, lh: f32, quiet: Color32) {
    let (a, b) = f.words();
    let b = steady(&b);
    let one = format!("{}, {b}", f.name);
    if lh < 46.0 {
        let big = 17.0f32.min(big).min(lh * 0.95);
        c.text(&a, x, y + big * 0.35, big, ink, Al::Right, true);
        let w = c.wide(if f.pct.is_some() { "100%" } else { "8888" }, big, true);
        // so many fans that a row is lower than its letters: no name, else each one stands on the next. A press tells it
        if lh >= 13.0 {
            c.lit(&[(speed(&b), rpm)], |c| c.text_in(&one, room - w - 10.0, x - w - 10.0, y + 5.0, 12.0, quiet, Al::Right, false));
        }
    } else if c.wide(&one, 13.0, false) <= room || lh < 66.0 {
        c.text(&a, x, y + big * 0.16, big, ink, Al::Right, true);
        c.lit(&[(speed(&b), rpm)], |c| c.text_in(&one, room, x, y + big * 0.16 + 20.0, 13.0, quiet, Al::Right, false));
    } else {
        c.text(&a, x, y + big * 0.16 - 8.0, big, ink, Al::Right, true);
        c.text_in(&f.name, room, x, y + big * 0.16 + 11.0, 13.0, quiet, Al::Right, false);
        c.lit(&[(speed(&b), rpm)], |c| c.text_lines(&b, room, x, y + big * 0.16 + 27.0, 15.0, 12.0, quiet, Al::Right));
    }
}
fn blue(p: f32, a: f32) -> Color32 {
    rgb(mix3([74.0, 104.0, 130.0], [140.0, 205.0, 252.0], p), a)
}
/// the degrees that get a number on a scale with so many points a degree: not beside the limit, and not on each other
fn ticks(limit: f32, deg: f32) -> impl Iterator<Item = f32> {
    let step = [10, 20, 40].into_iter().find(|s| *s as f32 * deg >= 30.0).unwrap_or(80);
    (50..=90).step_by(step).map(|t| t as f32).filter(move |t| (t - limit).abs() * deg > 22.0)
}
/// the middle of something `wide` that has to stay between two edges
fn between(x: f32, wide: f32, a: f32, b: f32) -> f32 {
    if b - a <= wide { (a + b) / 2.0 } else { x.clamp(a + wide / 2.0, b - wide / 2.0) }
}
type Box4 = [f32; 4];
fn touch(a: Box4, b: Box4) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}
fn limit_text(v: &View) -> String {
    format!("{}° limit", net::rint(v.s.limit))
}
fn gpu_limit_text(v: &View) -> String {
    v.s.gpu_limit.map_or(String::new(), |l| format!("{}° GPU limit", net::rint(l)))
}

// ---- Push ----
pub fn push(c: &mut Canvas, v: &View) {
    let (w, h, m) = (c.w, c.h, v.m);
    let n = m.fans.len();
    let (lh, f) = (h / n as f32, (w / 1040.0).clamp(0.5, 1.1));
    // the CPU has about two thirds of the height, and ends between two fans
    let hc = match (m.gpu, n) {
        (None, _) => h,
        (_, 1) => h * 0.62,
        _ => h * ((n as f32 * 0.64).round().min(n as f32 - 1.0)) / n as f32,
    };
    let r = 44.0f32.min(lh * 0.36).min(w * 0.055);
    let big = 42.0f32.min(lh * 0.42).min(48.0 * f);
    let room = words_room(c, v, big, w * 0.3);
    let edge = 24.0f32.min(w * 0.03);
    let right = edge + 2.0 * r + 14.0 + room + 18.0;
    let (pad, sub) = (22.0f32.min(w * 0.03), if w < 560.0 { 13.0 } else { 16.0 });
    let (size, low_size) = (116.0f32.min(hc * 0.42).min(w * 0.13), 58.0f32.min((h - hc) * 0.42).min(w * 0.1));
    let x0 = (w * 0.205).max(pad + c.wide("88°", size, true) + 10.0).max(column(c, v, pad, sub));
    let deg = ((w - right - x0) / 70.0).max(0.3);
    let x = |t: f32| x0 + (t.clamp(30.0, 104.0) - 30.0) * deg;
    // where the heat ends at this height, pressed in by the fan of that row
    let dent = |y: f32| {
        let i = ((y / lh) as usize).min(n - 1);
        let (t, d) = (&m.fans[i], (PI * (y / lh - i as f32)).sin());
        6.0 - d * d * t.dent * 22.0 - t.p * 3.0 * (y * 0.05 + (t.flow * 4.0 % TAU as f64) as f32).sin()
    };
    let heat = [(m.cpu, 0.0, hc - if m.gpu.is_some() { 4.0 } else { 0.0 }), (m.gpu, hc, h)];
    // the air each fan blows: its colour is how hard it works, how fast it runs is the rpm
    for (i, t) in m.fans.iter().enumerate() {
        let (y, p) = (i as f32 * lh, t.p);
        let low = lh - if i + 1 < n { 4.0 } else { 0.0 };
        c.rect((0.0, y), (w, y + low), if t.lit() { rgb(mix3([12.0, 22.0, 31.0], ROW_FULL, p), 1.0) } else { hex(0x0A0E13) });
        if v.s.turns(i) {
            let (rows, from) = (((lh / 18.0) as i32).max(3), w - right);
            let cols = ((from / 210.0) as i32 + 1).max(2);
            for j in 0..rows {
                let yy = y + (j as f32 + 0.5) * (lh - 4.0) / rows as f32;
                let stop = heat.iter().find(|q| yy >= q.1 && yy < q.2).and_then(|q| q.0).map_or(x0, |t| (x(t) + dent(yy)).max(x0));
                // the numbers of the scale have clear ground
                if yy > h - 24.0 && !c.mini {
                    continue;
                }
                for k in 0..cols {
                    let u = ((t.flow * 0.55 * (1.0 + 0.16 * ((j * 7) % 5) as f64) + j as f64 * 1.381 + k as f64) % cols as f64) as f32;
                    let (e, l) = (from - u * 210.0, mix(14.0, 120.0, p * p) * (1.0 - 0.14 * (j % 3) as f32));
                    let a = soft(0.0, 0.35, u) * (1.0 - 0.48 * u / cols as f32);
                    if e > stop + 4.0 {
                        c.rect(((e - l).max(stop), yy - 1.25), (e, yy + 1.25), blue(p, a * mix(0.22, 0.6, p)));
                    }
                }
            }
        }
        let (fx, cy) = (w - edge - r, y + low / 2.0);
        c.leaves(fx, cy, r, -t.ang, if t.lit() { mix3([74.0, 104.0, 130.0], [140.0, 205.0, 252.0], 0.3 + 0.7 * p) } else { GREY }, if t.lit() { p } else { 0.0 });
        fan_words(c, &v.s.fans[i], v.s.ink.fan(i), fx - r - 14.0, cy, room, big, lh, hex(0xDBE8F3));
        c.hit(Hit::Fan(i), (w - right, y), (w, y + low));
    }
    // the heat, and where it ends is the temperature
    for (g, (t, y, end)) in heat.into_iter().enumerate() {
        let Some(t) = t else {
            if g == 0 {
                // what is not known is said on clear ground
                c.rect((0.0, y), (x0 - 4.0, end), PAGE);
                c.hit(Hit::Temps, (0.0, y), (x0, end));
            }
            continue;
        };
        let (e, over, lim) = (x(t), if g == 0 { v.s.cpu_over() } else { v.s.gpu_over() }, x(if g == 0 { m.limit } else { m.gpu_limit.unwrap_or(104.0) }));
        let body = if over { hex(0x3A270B) } else { rgb(mix3([27.0, 34.0, 45.0], [56.0, 67.0, 82.0], (t - 42.0) / 28.0), 1.0) };
        // the part that never moves is one plain rectangle, so that it is drawn once
        let calm = c.snap_x((e - 30.0).max(0.0).min(if over { lim } else { w }));
        let ys = (0..=48).map(|i| mix(y, end, i as f32 / 48.0));
        let wave = |from: f32, to: f32, gap: f32| ys.clone().map(move |q| (from.max(((e + dent(q)).max(x0) + gap).min(to)), q)).chain([(from, end), (from, y)]);
        c.area(wave(calm, w, 5.0), PAGE);
        c.rect((0.0, y), (calm, end), body);
        c.area(wave(calm, if over { lim } else { w }, 0.0), body);
        if over {
            c.area(wave(lim, w, 0.0), AMBER);
        }
        c.hit(Hit::Temps, (0.0, y), (e.max(60.0), end));
    }
    if m.gpu.is_some() {
        c.rect((0.0, hc - 4.0), (x(m.cpu.unwrap_or(0.0)).min(x(m.gpu.unwrap_or(0.0))), hc), PAGE);
    }
    large(c, v, false, pad, hc / 2.0 + size * 0.26, fit(c, v.s.cpu, size, x0 - pad - 8.0), sub);
    let end = hc - if m.gpu.is_some() { 4.0 } else { 0.0 };
    // a limit that is changed glides there, line and label between the pixels
    let to = c.snap_x(x(v.s.limit as f32));
    let t = to + x(m.limit) - x(v.s.limit as f32);
    c.rect((t - 1.0, 0.0), (t + 1.0, end), Color32::WHITE);
    let wide = c.wide(&limit_text(v), 13.0, true) + 18.0;
    let p = between(to, wide, x0, w - right);
    c.pill(&limit_text(v), (p, 20.0), (between(t, wide, x0, w - right) - p, 0.0), false, 1.0);
    if m.gpu.is_some() {
        large(c, v, true, pad, hc + (h - hc) / 2.0 + low_size * 0.17, fit(c, v.s.gpu, low_size, x0 - pad - 8.0), sub);
        // the GPU has a limit of its own
        if let Some((l, goal)) = m.gpu_limit.zip(v.s.gpu_limit.map(|l| l as f32)) {
            let to = c.snap_x(x(goal));
            let g = to + x(l) - x(goal);
            c.rect((g - 1.0, hc), (g + 1.0, h), rgb([255.0; 3], 0.75));
            if h - hc > 60.0 && !c.mini {
                let say = gpu_limit_text(v);
                let wide = c.wide(&say, 12.0, true) + 14.0;
                let (g, to) = (between(g, wide, x0, w - right), between(to, wide, x0, w - right));
                c.round((g - wide / 2.0, hc + 8.0), (g + wide / 2.0, hc + 28.0), 10.0, PAGE);
                c.text_off(&say, (to, hc + 22.0), (g - to, 0.0), 12.0, TEXT, Al::Mid, true);
            }
        }
    }
    let (low, lim, over) = if m.gpu.is_some() { (m.gpu, v.s.gpu_limit.unwrap_or(200.0) as f32, v.s.gpu_over()) } else { (m.cpu, v.s.limit as f32, v.s.cpu_over()) };
    for d in ticks(lim, deg) {
        // it fades where the heat ends just now
        let a = low.map_or(1.0, |t| soft(24.0, 40.0, (x(t) - x(d)).abs()));
        if a <= 0.0 {
            continue;
        }
        // on the amber part the number is dark
        let dark = over && d > lim && low.is_some_and(|t| t >= d);
        c.rect((x(d) - 0.5, h - 7.0), (x(d) + 0.5, h), rgb([255.0; 3], 0.63 * a));
        c.text(&format!("{d}°"), x(d), h - 12.0, 12.0, rgb(if dark { [29.0, 19.0, 3.0] } else { [228.0, 232.0, 235.0] }, a), Al::Mid, false);
    }
}

// ---- Streams and Slabs: one shape for both ----
struct Geo<'a, 'b> {
    v: &'b View<'a>,
    n: usize,
    lh: f32,
    h: f32,
    /// 30° and 95°: the scale starts right of the large numbers and ends left of the fans' words, what lies beyond stands
    /// at its end. Nothing of the heat leaves this part, so all words have clear ground
    left: f32,
    right: f32,
    /// where the fans' words start
    words: f32,
    xc: f32,
    xg: Option<f32>,
    /// where the GPU's part ends
    hg: f32,
    blend: f32,
    dent: f32,
    rip: (f32, f32, f32),
    r: f32,
    cx: f32,
}
struct Finish {
    dent: f32,
    rip: (f32, f32, f32),
    r: f32,
    most: f32,
    cut: f32,
    blend: f32,
    /// free between the blades and the words, and between the words and the end of the scale
    pad: f32,
    gap: f32,
}
impl<'a, 'b> Geo<'a, 'b> {
    fn new(c: &Canvas, v: &'b View<'a>, h: f32, room: f32, o: Finish) -> Geo<'a, 'b> {
        let (n, m) = (v.m.fans.len(), v.m);
        let lh = h / n as f32;
        let slim = c.w < 560.0;
        let r = (o.r * lh).min(o.most).min(c.w * if slim { 0.11 } else { 0.15 });
        let cx = c.w - o.cut * r;
        let left = (c.w * if slim { 0.24 } else { 0.255 }).max(column(c, v, 20.0f32.min(c.w * 0.03), if slim { 13.0 } else { 15.0 }));
        let words = cx - r - o.pad - room;
        let right = (words - o.gap).max(left + 40.0);
        let x = |t: f32| mix(left, right, ((t - 30.0) / 65.0).clamp(0.0, 1.0));
        let hg = if m.gpu.is_none() { 0.0 } else if n > 1 { ((n as f32 * 0.36).round().max(1.0)) * lh } else { h * 0.38 };
        Geo { v, n, lh, h, left, right, words, xc: m.cpu.map_or(left, x), xg: m.gpu.map(x), hg, blend: if m.cpu.is_some() { o.blend.min(h * 0.12) } else { 0.5 }, dent: o.dent, rip: o.rip, r, cx }
    }
    fn x(&self, t: f32) -> f32 {
        mix(self.left, self.right, ((t - 30.0) / 65.0).clamp(0.0, 1.0))
    }
    /// points for one degree
    fn deg(&self) -> f32 {
        (self.right - self.left) / 65.0
    }
    /// where the heat is known: with no CPU reading only beside the GPU
    fn low(&self) -> f32 {
        if self.v.s.cpu.is_none() { self.hg } else { self.h }
    }
    /// is this place over the limit of the part it belongs to?
    fn amber(&self, p: P) -> bool {
        let (hot, s) = (self.v.s.cpu_over(), self.v.s);
        if self.hg > 0.0 && p.1 < self.hg + if hot { -46.0 } else { 46.0 } { s.gpu_over() && self.v.m.gpu_limit.is_some_and(|l| p.0 > self.x(l)) } else { hot && p.0 > self.x(self.v.m.limit) }
    }
    fn base(&self, y: f32) -> f32 {
        match self.xg {
            Some(g) if self.hg > 0.0 => mix(g, self.xc, soft(self.hg - self.blend, self.hg + self.blend, y)),
            _ => self.xc,
        }
    }
    /// how the fan of this row bends the edge
    fn off(&self, y: f32) -> f32 {
        if y <= 0.0 || y >= self.h {
            return 0.0;
        }
        let i = ((y / self.lh) as usize).min(self.n - 1);
        let (t, e) = (&self.v.m.fans[i], (PI * (y / self.lh - i as f32)).sin());
        let wave = if t.lit() { (self.rip.0 + self.rip.1 * t.p) * (y * self.rip.2 + (t.flow * 2.6 % TAU as f64) as f32).sin() } else { 0.0 };
        e * (-e * t.dent * self.dent - wave)
    }
    /// the edge of the heat, or a line `d` inside it that is less and less bent
    fn edge(&self, y: f32, d: f32) -> f32 {
        // deeper lines draw together before the numbers, none goes past
        let room = (self.base(y) + self.off(y) * (-d / 70.0).exp()).clamp(self.left + 2.0, self.right) - self.left;
        self.left + room * (-d / room).exp()
    }
    fn way(&self, i: usize) {
        let mid = (i as f32 + 0.5) * self.lh;
        self.v.m.fans[i].len.set((self.cx - self.r - self.base(mid) + self.lh * 0.35).max(120.0));
    }
}
const STEPS: usize = 48;
/// the last 8 minutes, now first: (share of the 8 minutes, temperature)
fn past(now: Option<f32>, f: impl Fn(f64) -> Option<f64>) -> Vec<(f32, Option<f32>)> {
    std::iter::once((0.0, now)).chain((1..=STEPS).map(|i| i as f32 / STEPS as f32).map(|u| (u, f(u as f64 * MINUTES).map(|t| t as f32)))).collect()
}
/// parts of a row of readings without a hole in them
fn whole<T: Copy>(v: &[(f32, Option<T>)]) -> Vec<Vec<(f32, T)>> {
    v.split(|q| q.1.is_none()).filter(|s| s.len() > 1).map(|s| s.iter().filter_map(|q| Some((q.0, q.1?))).collect()).collect()
}
/// what stands beside the last 8 minutes, and the scale below them
fn past_words(c: &mut Canvas, v: &View, g: &Geo, low: f32) {
    let (rx, h, slim) = (c.w - 24.0f32.min(c.w * 0.03), c.h, c.w < 560.0);
    c.text("Last 8 minutes", rx, g.h + if slim { 22.0 } else { 34.0 }, 14.0, TEXT, Al::Right, true);
    match v.h.peak() {
        Some((t, ago)) => {
            let say = Some(format!("Peak {}°, {}", net::rint(t), ago_text(ago))).filter(|t| c.wide(t, 13.0, false) < rx - g.right - 10.0).unwrap_or(format!("Peak {}°", net::rint(t)));
            c.lit(&[(&degrees(t), v.s.ink.peak)], |c| c.text(&say, rx, g.h + if slim { 39.0 } else { 53.0 }, 13.0, DIM, Al::Right, false))
        }
        None => c.text("No readings yet", rx, g.h + if slim { 39.0 } else { 53.0 }, 13.0, DIM, Al::Right, false),
    };
    if low > 90.0 {
        c.text("8 min ago", rx, h - 26.0, 12.0, DIM, Al::Right, false);
    }
    for d in ticks(v.s.limit as f32, g.deg()) {
        c.text(&format!("{d}°"), g.x(d), h - 4.0, 12.0, DIM, Al::Mid, false);
    }
}
/// the limit: a line through heat and past, that can be dragged
fn limit_line(c: &mut Canvas, v: &View, g: &Geo, wide: f32) {
    // a limit that is changed glides there, line and label between the pixels
    let way = |c: &Canvas, now: f32, goal: f32| {
        let to = c.snap_x(g.x(goal));
        (to, to + g.x(now) - g.x(goal))
    };
    let (_, t) = way(c, v.m.limit, v.s.limit as f32);
    let y = if g.hg > 0.0 { g.hg + 22.0 } else { 22.0 };
    if let Some((l, goal)) = v.m.gpu_limit.zip(v.s.gpu_limit).filter(|_| g.hg > 40.0) {
        // the GPU has a limit of its own
        let (to, u) = way(c, l, goal as f32);
        c.dash((u, 8.0), (u, g.hg - 12.0), 4.0, 5.0, 1.2, rgb([238.0, 240.0, 242.0], 0.7));
        let say = gpu_limit_text(v);
        let w = c.wide(&say, 12.0, false) + 12.0;
        let (to, u) = (between(to, w, g.left, g.right + 8.0), between(u, w, g.left, g.right + 8.0));
        if !c.mini {
            c.round((u - w / 2.0, 6.0), (u + w / 2.0, 24.0), 9.0, PAGE);
        }
        c.text_off(&say, (to, 19.0), (u - to, 0.0), 12.0, SOFT, Al::Mid, false);
    }
    c.rect((t - wide / 2.0, y), (t + wide / 2.0, c.h - 20.0), Color32::WHITE);
    let (p, to) = (limit_at(c, v, g, v.m.limit), limit_at(c, v, g, v.s.limit as f32));
    c.pill(&limit_text(v), ((to[0] + to[2]) / 2.0, y), (p[0] - to[0], 0.0), true, 1.0);
    c.hit(Hit::Limit(g.x(46.0), g.deg()), (t - 14.0, y - 16.0), (t + 14.0, c.h - 20.0));
    c.hit(Hit::Limit(g.x(46.0), g.deg()), (p[0], y - 16.0), (p[2], y + 16.0));
}
/// where the label of the limit is when that is `limit`
fn limit_at(c: &Canvas, v: &View, g: &Geo, limit: f32) -> Box4 {
    let (w, y) = (c.wide(&limit_text(v), 13.0, true) + 46.0, if g.hg > 0.0 { g.hg + 22.0 } else { 22.0 });
    let x = between(g.x(limit), w, g.left, g.right + 8.0);
    [x - w / 2.0, y - 13.0, x + w / 2.0, y + 13.0]
}
/// CPU and GPU in large digits at the left of their parts
fn on_heat(c: &mut Canvas, v: &View, g: &Geo, cpu: f32, gpu: f32) {
    let f = (c.w / 1040.0).clamp(0.42, 1.1);
    let (x, sub) = (20.0f32.min(c.w * 0.03), if f < 0.6 { 13.0 } else { 15.0 });
    if g.hg > 0.0 || v.s.cpu.is_none() && v.s.gpu.is_some() {
        let z = fit(c, v.s.gpu, (gpu * f).min(g.hg.max(80.0) * 0.4), g.left - x - 8.0);
        large(c, v, true, x, g.hg.max(80.0) / 2.0 + z * 0.2, z, 14.0f32.min(sub));
    }
    let z = fit(c, v.s.cpu, (cpu * f).min((g.h - g.hg) * 0.46), g.left - x - 8.0);
    large(c, v, false, x, mix(g.hg, g.h, 0.5) + z * 0.3, z, sub);
    c.hit(Hit::Temps, (0.0, 0.0), (g.xc.max(80.0), g.h));
    c.hit(Hit::Temps, (0.0, g.h), (c.w, c.h));
}

pub fn streams(c: &mut Canvas, v: &View) {
    let tr = 132.0f32.min(c.h * 0.26);
    let (w, m) = (c.w, v.m);
    let lh = (c.h - tr) / m.fans.len() as f32;
    let big = 30.0f32.min(lh * 0.4).min(w * 0.05).max(15.0);
    let room = if c.mini { 0.0 } else { words_room(c, v, big, w * if w < 560.0 { 0.24 } else { 0.26 }) };
    let g = Geo::new(c, v, c.h - tr, room, Finish { dent: 24.0, rip: (1.2, 4.0, 0.05), r: 0.52, most: 150.0, cut: 0.42, blend: 58.0, pad: 14.0, gap: 14.0 });
    let (h, left) = (g.h, g.left);
    let known = m.cpu.is_some() || m.gpu.is_some();
    let work = ((m.watt.unwrap_or(20.0) - 20.0) / 100.0).clamp(0.0, 1.0);
    // to nothing on the way to the numbers
    let rim: Vec<f32> = (0..=(h / 6.0) as usize + 1).map(|i| left + ((g.edge(i as f32 * 6.0, 0.0) - left) * 0.6).clamp(3.0, 70.0)).collect();
    let fade = |p: P| {
        let (i, u) = ((p.1.max(0.0) / 6.0) as usize, p.1.max(0.0) / 6.0 % 1.0);
        let i = i.min(rim.len() - 2);
        soft(left, mix(rim[i], rim[i + 1], u), p.0)
    };
    let all = c.clip((0.0, 0.0), (w, g.low()));
    if known {
        // the heat: fine lines that travel to the edge, closer together with more watts
        let sp = mix(13.0, 6.5, work);
        let z0 = 1.0 - (m.heat / 62.0 % 1.0) as f32;
        let near: Vec<f32> = (0..=22).map(|i| h * i as f32 / 22.0).collect();
        let mut far = vec![0.0];
        if g.hg > 0.0 {
            far.extend((-5..=5).map(|k| g.hg + k as f32 * g.blend / 5.0));
        }
        far.push(h);
        for k in 0..26 {
            let d = sp * (z0 + k as f32).powf(1.16);
            let al = mix(0.8, 0.3, (k as f32 / 14.0).min(1.0)) * mix(0.85, 1.0, work) * if k == 0 { 1.0 - z0 + 0.2 } else { 1.0 };
            let v: Vec<P> = (if k < 4 && g.blend > 1.0 { &near } else { &far }).iter().map(|y| (g.edge(*y, d), *y)).collect();
            // a line for each part over the limit and under it
            let mut from = 0;
            for i in 1..v.len() {
                let on = |i: usize| g.amber(((v[i - 1].0 + v[i].0) / 2.0, v[i].1));
                if i + 1 == v.len() || on(i + 1) != on(i) {
                    let part = &v[from..=i];
                    if on(i) {
                        c.line(part, 1.5, rgb(AMB, al * 1.5));
                    } else {
                        // to nothing where the numbers are
                        let k = Cell::new(1);
                        let at = |y: f32| {
                            while k.get() + 1 < part.len() && y > part[k.get()].1 {
                                k.set(k.get() + 1);
                            }
                            let (a, b) = (part[k.get() - 1], part[k.get()]);
                            mix(a.0, b.0, ((y - a.1) / (b.1 - a.1)).clamp(0.0, 1.0))
                        };
                        c.fall(part, 1.0, |y| rgb([176.0, 192.0, 206.0], al * fade((at(y), y))));
                    }
                    from = i;
                }
            }
        }
    }
    c.unclip(all);
    // the air: streams out of the blades, as many and as fast as the fan turns
    let cap = 8.6f32.min((if g.n > 3 { 20.0 } else { 23.0 }) / g.n as f32);
    for (i, f) in m.fans.iter().enumerate() {
        g.way(i);
        let (p, cy) = (f.p, (i as f32 + 0.5) * g.lh);
        let col = mix3([70.0, 122.0, 172.0], [118.0, 192.0, 255.0], p);
        let many = if v.s.turns(i) { mix(4.0f32.min(cap), cap, ((p - 0.2) / 0.8).clamp(0.0, 1.0)) } else { 0.0 };
        for sg in [-1.0f32, 1.0] {
            for j in 0..many.ceil() as usize {
                let s = (j as f32 + 0.35) / many;
                if s > 1.0 {
                    continue;
                }
                let al = (many - j as f32).clamp(0.0, 1.0);
                let way = stream(&g, i, sg, s, p);
                let v: Vec<P> = way.iter().map(|q| (q.0, q.1)).collect();
                let n = v.len();
                c.line(&v[..n - 2], 1.1, rgb(col, al * mix(0.55, 0.62, p)));
                c.line(&v[n - 3..], 1.1, rgb(col, al * 0.28));
                // the bright part that runs along it
                let len = way[n - 1].2;
                let q = (f.way + j as f64 * 0.618 + if sg > 0.0 { 0.37 } else { 0.0 }) % 1.0;
                let l = mix(60.0, 120.0, p);
                let head = q as f32 * (len + l);
                let mut a = on_way(&way, head - l);
                for k in 1..=4 {
                    let b = on_way(&way, head - l + l * k as f32 / 4.0);
                    if a != b {
                        c.line(&[a, b], 1.8, rgb(mix3(col, [235.0, 246.0, 255.0], k as f32 / 4.0), al * k as f32 / 4.0));
                    }
                    a = b;
                }
            }
        }
        let line = if f.lit() { col } else { GREY };
        c.blades(g.cx, cy, g.r, -f.ang, 9, if f.lit() { rgb(mix3([22.0, 40.0, 58.0], [38.0, 82.0, 122.0], p), 1.0) } else { hex(0x12181E) }, Some(rgb(line, 0.95)), 0.32);
        c.ring(g.cx, cy, g.r * 0.32, 1.5, rgb(line, 0.9));
        // its speed as an arc: white is what was learned on top
        c.arc(g.cx, cy, g.r + 3.0, 3.0, PI * 0.64, PI * 1.36);
        c.fill(hex(0x22303D));
        let learned = (v.s.fans[i].learned as f32 / 100.0).clamp(0.0, p);
        let at = |p: f32| PI * 0.64 + PI * 0.72 * p;
        c.arc(g.cx, cy, g.r + 3.0, 3.0, at(0.0), at(p - learned));
        c.fill(rgb(line, 1.0));
        if learned > 0.0 {
            c.arc(g.cx, cy, g.r + 3.0, 3.0, at(p - learned), at(p));
            c.fill(Color32::WHITE);
        }
        if !c.mini {
            // no stream runs through the words
            let (up, down) = if g.lh < 46.0 { (12.0, 10.0) } else { (big * 0.62 + if g.lh < 66.0 { 3.0 } else { 11.0 }, big * 0.16 + if g.lh < 66.0 { 26.0 } else { 32.0 }) };
            c.rect((g.words - 6.0, cy - up), (g.cx - g.r - 9.0, cy + down), PAGE);
        }
        fan_words(c, &v.s.fans[i], v.s.ink.fan(i), g.cx - g.r - 14.0, cy, room, big, g.lh, hex(0xC3D2DF));
        c.hit(Hit::Fan(i), (g.cx - g.r - room - 14.0, i as f32 * g.lh), (w, (i + 1) as f32 * g.lh));
    }
    // the edge itself
    if known {
        let e: Vec<P> = (0..=64).map(|k| g.low() * k as f32 / 64.0).map(|y| (g.edge(y, 0.0), y)).collect();
        let mut from = 0;
        for i in 1..e.len() {
            let on = g.amber(e[i]);
            if i + 1 == e.len() || g.amber(e[i + 1]) != on {
                c.line(&e[from..=i], if on { 4.0 } else { 2.5 }, if on { AMBER } else { hex(0xEEF3F7) });
                from = i;
            }
        }
    }
    // and its own past below: the same edge, 8 minutes long
    let y = |u: f32| h + u * (tr - 24.0);
    let limit = v.s.limit as f32;
    c.grain(v.h, tr - 24.0);
    for part in whole(&past(m.cpu, |a| v.h.cpu(a))) {
        for (u, q) in &part {
            let (e, a) = (g.x(*q), mix(0.5, 0.16, *u));
            c.line(&[(left, y(*u)), (e.min(g.x(limit)), y(*u))], 1.0, rgb([176.0, 192.0, 206.0], a));
            if *q > limit {
                c.line(&[(g.x(limit), y(*u)), (e, y(*u))], 1.4, rgb(AMB, mix(1.0, 0.55, *u)));
            }
        }
        for s in part.windows(2) {
            c.line(&[(g.x(s[0].1), y(s[0].0)), (g.x(s[1].1), y(s[1].0))], 2.0, if s[1].1 > limit { AMBER } else { rgb([238.0, 243.0, 247.0], mix(1.0, 0.5, s[1].0)) });
        }
    }
    for part in whole(&past(m.gpu, |a| v.h.gpu(a))) {
        let q: Vec<P> = part.iter().map(|(u, t)| (g.x(*t), y(*u))).collect();
        c.line(&q, 3.0, PAGE);
        c.line(&q, 1.2, hex(0x8393A1));
    }
    // each fan's curve on the same scale, the dot rides on the temperature it follows
    for (i, f) in v.s.fans.iter().enumerate() {
        let (Some(t0), Some(p)) = (f.temp, f.pct) else { continue };
        if f.curve.len() < 2 || g.lh < 46.0 {
            continue;
        }
        let b = (i + 1) as f32 * g.lh - 12.0;
        let py = |p: f64| b - p as f32 / 100.0 * (g.lh - 24.0);
        let mut d = t0.clamp(40.0, 94.0).ceil() + 1.0;
        while d < 94.0 {
            c.stroke(&[(g.x(d as f32), py(curve_at(&f.curve, d))), (g.x(d as f32 + 0.75), py(curve_at(&f.curve, d + 0.75)))], 1.3);
            d += 1.5;
        }
        c.fill(rgb([255.0; 3], 0.44));
        let yy = py(p).clamp(1.0, h - 1.0);
        let x = g.edge(yy, 0.0);
        c.dot(x, yy, 7.0, PAGE);
        c.dot(x, yy, 4.5, Color32::WHITE);
        let (tx, ty) = (g.x(88.0), py(curve_at(&f.curve, 88.0)) + 4.0);
        let me = [tx - 34.0, ty - 13.0, tx + 34.0, ty + 6.0];
        // only where it is free: not under a limit or its label, nor above the picture
        let line = |t: f32| (g.x(t) - tx).abs() < 38.0;
        let a = soft(200.0, 240.0, g.x(92.0) - x);
        if i == 0 && a > 0.0 && !c.mini && me[1] > 26.0 && me[2] < g.right + 8.0 && !line(m.limit) && !m.gpu_limit.is_some_and(line) && !touch(me, limit_at(c, v, &g, m.limit)) {
            c.rect((me[0], me[1]), (me[2], me[3]), rgb([3.0, 5.0, 8.0], a));
            c.text("fan curve", tx, ty, 12.0, rgb([167.0, 176.0, 185.0], a), Al::Mid, false);
        }
    }
    limit_line(c, v, &g, 1.5);
    past_words(c, v, &g, tr);
    on_heat(c, v, &g, 112.0, 46.0);
}
#[allow(clippy::ptr_arg)]
fn curve_at(c: &Vec<(f64, f64)>, t: f64) -> f64 {
    crate::engine::headers::on_curve(c, t)
}
type Way = Vec<(f32, f32, f32)>;
/// one stream: it leaves the blades, runs to the heat, turns and lies down along it
fn stream(g: &Geo, i: usize, sg: f32, s: f32, p: f32) -> Way {
    let (cy, half, r) = ((i as f32 + 0.5) * g.lh, g.lh / 2.0, g.r);
    let gap = 31.0f32.min(r * 0.42);
    let yo = gap + (r * 0.97 - gap) * s;
    let x0 = g.cx - (r * r - yo * yo).max(0.0).sqrt() - 9.0;
    let run = x0 - g.base(cy) - 60.0;
    let end = half - 3.0;
    let y1 = mix(yo, 4.0 + (half - 9.0) * (0.02 + 0.98 * s), soft(110.0, 330.0, run)).min(end);
    let (av, sp) = (end - y1, mix(56.0, 38.0, p));
    let bend = 40.0f32.min(av);
    let xe = g.edge(cy + sg * y1, 0.0) + 8.0 + sp * s;
    let xc = (x0 - 10.0).min(xe + bend * 1.5);
    let u0 = (120.0 / (x0 - xc).max(1.0)).clamp(0.0, 0.8);
    let mut v: Vec<P> = vec![(x0, cy + sg * yo)];
    for k in 0..4 {
        let u = mix(u0, 1.0, k as f32 / 3.0);
        v.push((mix(x0, xc, u), cy + sg * mix(yo, y1, soft(0.0, 1.0, u))));
    }
    for k in 1..=6 {
        let a = k as f32 / 6.0 * PI / 2.0;
        let y = cy + sg * (y1 + bend * (1.0 - a.cos()));
        v.push((g.edge(y, 0.0) + 8.0 + sp * s + (xc - xe) * (1.0 - a.sin()), y));
    }
    let n = ((av - bend) / 22.0).ceil().max(0.0) as usize;
    for k in 1..=n {
        let y = cy + sg * mix(y1 + bend, end, k as f32 / n as f32);
        v.push((g.edge(y, 0.0) + 8.0 + sp * s, y));
    }
    let mut l = 0.0;
    let mut was = v[0];
    v.into_iter().map(|q| {
        l += (q.0 - was.0).hypot(q.1 - was.1);
        was = q;
        (q.0, q.1, l)
    }).collect()
}
fn on_way(v: &Way, d: f32) -> P {
    let d = d.clamp(0.0, v[v.len() - 1].2);
    let k = v.iter().skip(1).position(|q| q.2 >= d).map_or(v.len() - 1, |k| k + 1);
    let (a, b) = (v[k - 1], v[k]);
    let u = (d - a.2) / (b.2 - a.2).max(0.01);
    (mix(a.0, b.0, u), mix(a.1, b.1, u))
}

pub fn slabs(c: &mut Canvas, v: &View) {
    let tr = 134.0f32.min(c.h * 0.26);
    let (w, m) = (c.w, v.m);
    let lh = (c.h - tr) / m.fans.len() as f32;
    let big = 42.0f32.min(lh * 0.42).min(w * 0.06).max(15.0);
    let room = if c.mini { 0.0 } else { words_room(c, v, big, w * if w < 560.0 { 0.24 } else { 0.28 }) };
    let g = Geo::new(c, v, c.h - tr, room, Finish { dent: 34.0, rip: (2.0, 5.0, 0.03), r: 0.58, most: 175.0, cut: 0.25, blend: 60.0, pad: 18.0, gap: 30.0 });
    let h = g.h;
    let work = ((m.watt.unwrap_or(20.0) - 20.0) / 100.0).clamp(0.0, 1.0);
    let known = m.cpu.is_some() || m.gpu.is_some();
    // the air: every fan fills its row. Its steps leave the fan's words and flatten against the heat, as fast as the fan turns
    for (i, f) in m.fans.iter().enumerate() {
        g.way(i);
        let (p, cy, half) = (f.p, (i as f32 + 0.5) * g.lh, g.lh / 2.0 - 2.0);
        let (c0, c1) = if f.lit() { (mix3([8.0, 16.0, 27.0], [8.0, 33.0, 66.0], p), mix3([33.0, 76.0, 120.0], [66.0, 152.0, 240.0], p)) } else { ([10.0, 14.0, 19.0], [18.0, 24.0, 30.0]) };
        let n = if g.lh > 200.0 { 32 } else { 16 };
        let mini = c.mini;
        let wave = |q: f32| {
            let k = 1.0 - (1.0 - q).powf(1.6);
            (0..=n).map(move |j| j as f32 / n as f32 * 2.0 - 1.0).map(move |u| (u, cy + u * half)).map(|(u, y)| (mix(if mini { g.cx - g.r * (u * 1.25).cos() * 1.04 } else { g.words - 6.0 - 16.0 * (u * 1.5).cos() }, g.edge(y, 0.0) + if known { 7.0 } else { 0.0 }, k), y)).collect::<Vec<P>>()
        };
        // step by step from the heat to the blades, each only as wide as it is seen
        const K: usize = 5;
        let fr = (f.way * 2.0 % 1.0) as f32;
        let (mut lines, mut cols) = (vec![wave(1.0)], vec![]);
        for k in (0..K).rev() {
            lines.push(wave((k as f32 + fr) / K as f32));
            cols.push(rgb(if k + 1 == K { c1 } else { mix3(c0, c1, (k as f32 + 1.0 + fr) / K as f32) }, 1.0));
        }
        // the ground of the words and the blades is of one colour that stays
        lines.push(wave(0.0));
        lines.push(lines[0].iter().map(|q| (w, q.1)).collect());
        cols.extend([rgb(mix3(c0, c1, fr / K as f32), 1.0), rgb(c0, 1.0)]);
        c.steps(&lines, cols);
        let was = c.clip((0.0, cy - half), (w, cy + half));
        c.dot(g.cx, cy, g.r, rgb(mix3(c0, [3.0, 5.0, 8.0], 0.5), 1.0));
        c.blades(g.cx, cy, g.r * 0.98, -f.ang, 7, if f.lit() { rgb(mix3([92.0, 146.0, 192.0], [150.0, 210.0, 255.0], p), 1.0) } else { rgb(GREY, 1.0) }, None, 0.3);
        c.unclip(was);
        c.hit(Hit::Fan(i), (g.cx - g.r - room - 18.0, i as f32 * g.lh), (w, (i + 1) as f32 * g.lh));
    }
    // the heat: one body. Its steps travel to the edge with the watts
    let grey = |u: f32| rgb(mix3([84.0, 98.0, 111.0], [15.0, 19.0, 24.0], u.clamp(0.0, 1.0).powf(0.6)), 1.0);
    let z = 1.0 - (m.heat / 150.0 % 1.0) as f32;
    let st = mix(40.0, 62.0, work);
    let side = |d: f32, from: f32| (0..=64).map(|k| h * k as f32 / 64.0).map(|y| (g.edge(y, d).max(from), y)).collect::<Vec<P>>();
    let steps = |c: &mut Canvas, from: f32, n: usize, st: f32, col: &dyn Fn(f32) -> Color32| {
        // one step more than there are colours: the last one is as the ground behind it, so nothing jumps there
        let u = |k: usize| z + k as f32;
        let mut lines = vec![side(0.0, from).iter().map(|q| (from, q.1)).collect()];
        lines.extend((0..=n).rev().map(|k| side(u(k) * st, from)));
        lines.push(side(0.0, from));
        let cols = std::iter::once(col(1.0)).chain((0..=n).rev().map(|k| col(if k == 0 { 0.0 } else { (u(k) - 1.0) / n as f32 }))).collect();
        c.steps(&lines, cols);
    };
    if known {
        let all = c.clip((0.0, 0.0), (w, g.low()));
        steps(c, 0.0, 6, st, &grey);
        c.unclip(all);
        // what is over the limit of its own part
        let (hot, cool) = (v.s.cpu_over(), v.s.gpu_over());
        let mid = if g.hg > 0.0 { g.hg + if hot { -46.0 } else { 46.0 } } else { 0.0 };
        for (on, limit, y0, y1) in [(hot, m.limit, mid, h), (cool, m.gpu_limit.unwrap_or(95.0), 0.0, mid.min(g.low()))] {
            if on {
                let t = g.x(limit);
                let was = c.clip((t, y0), (w, y1));
                steps(c, t, 4, st * 0.62, &|u| rgb(mix3(AMB, [208.0, 142.0, 40.0], u), 1.0));
                c.unclip(was);
            }
        }
    }
    for (i, f) in v.s.fans.iter().enumerate() {
        fan_words(c, f, v.s.ink.fan(i), g.cx - g.r - 18.0, (i as f32 + 0.5) * g.lh, room, big, g.lh, hex(0xE6EFF7));
    }
    // below: the same edge, the last 8 minutes
    let limit = v.s.limit as f32;
    let y = |u: f32| mix(h + 5.0, c.h - 20.0, u);
    c.grain(v.h, tr - 25.0);
    let parts = whole(&past(m.cpu, |a| v.h.cpu(a)));
    let body = |from: f32| parts.iter().map(|p| std::iter::once((from, y(p[0].0))).chain(p.iter().map(|(u, t)| (g.x(*t).max(from), y(*u)))).chain([(from, y(p[p.len() - 1].0))]).collect::<Vec<P>>()).collect::<Vec<_>>();
    let (all, over) = (body(0.0), body(g.x(limit)));
    for p in all {
        c.area(p, hex(0x29323B));
    }
    for p in over {
        c.area(p, AMBER);
    }
    limit_line(c, v, &g, 2.5);
    past_words(c, v, &g, tr);
    on_heat(c, v, &g, 136.0, 50.0);
}

// ---- Heat against air: warm colours of its own ----
const RAMP: [(f32, Rgb); 7] = [(42.0, [52.0, 92.0, 118.0]), (54.0, [84.0, 150.0, 184.0]), (60.0, [150.0, 140.0, 130.0]), (65.0, [232.0, 146.0, 72.0]), (73.0, [255.0, 132.0, 48.0]), (79.0, [255.0, 88.0, 44.0]), (86.0, [255.0, 60.0, 48.0])];
/// the colours stand for warm and hot as the owner set them
fn heat_col(v: &View, t: f32) -> Rgb {
    let (w, h) = (v.s.warm as f32, v.s.hot as f32);
    let t = if t < w { t * 60.0 / w } else { 60.0 + (t - w) * 15.0 / (h - w).max(1.0) };
    let i = RAMP.iter().position(|r| r.0 >= t).unwrap_or(RAMP.len() - 1).max(1);
    let (a, b) = (RAMP[i - 1], RAMP[i]);
    mix3(a.1, b.1, (t - a.0) / (b.0 - a.0))
}
pub fn air(c: &mut Canvas, v: &View) {
    let (w, m, nar) = (c.w, v.m, c.w < 560.0);
    // the fans stand in a row below, two rows when there are many
    let n = v.s.fans.len();
    let wide = w - c.side.x - 16.0;
    let cols = n.min(((wide / 186.0) as usize).max(1));
    let rows = n.div_ceil(cols);
    let below = if nar { 84.0 * rows as f32 } else { (164.0 + c.side.y).max(56.0 * rows as f32) }.min(c.h * 0.5);
    let h = c.h - below;
    let (nx, bot) = (c.snap_x(w * if nar { 0.66 } else { 0.8 }), h - 26.0);
    let cap = h * 0.27;
    const N: usize = 200;
    c.grain(v.h, nx);
    let gpu: Vec<(usize, Option<f32>)> = (0..=N).step_by(2).map(|i| (i, if i == N { m.gpu } else { v.h.gpu((1.0 - i as f64 / N as f64) * MINUTES).map(|t| t as f32) })).collect();
    // the GPU's line and its limit are on the same scale
    let hi = m.top.max(m.limit).max(83.0);
    let y = |t: f32| mix(bot, h * 0.36, (t - 40.0) / (hi - 40.0)).min(bot);
    let temp = |yy: f32| 40.0 + (bot - yy) / (bot - h * 0.36) * (hi - 40.0);
    let page = [3.0, 5.0, 8.0];
    // opaque already: its strength over the page
    let body = |k: f32| move |yy: f32| {
        let t = temp(yy);
        let a = mix(0.28, 1.0, ((t - 40.0) / 40.0).clamp(0.0, 1.0));
        rgb(mix3(page, heat_col(v, t), a * (1.0 - 0.13 * k)), 1.0)
    };
    let x = |i: usize| nx * i as f32 / N as f32;
    // the part near now moves, the rest stands until the next reading
    let live = N * 70 / 100;
    let cut = c.snap_x(x(live));
    let phase = |k: f64| (m.heat * k % TAU as f64) as f32;
    let (a, b) = (phase(0.06), phase(0.04));
    let shake = m.watt.filter(|_| v.s.live).map_or(0.0, |w| (w / 96.0).min(1.6)) * 3.2;
    let rip = |px: f32| if px <= cut { 0.0 } else { (-(nx - px).abs() / (w * 0.07)).exp() * shake * ((px * 0.09 - a).sin() + 0.6 * (px * 0.047 + b).sin()) };
    let now = m.cpu;
    let cpu: Vec<(f32, Option<f32>)> = (0..=N).map(|i| (if i == live { cut } else { x(i) }, if i == N { now } else { v.h.cpu((1.0 - i as f64 / N as f64) * MINUTES).map(|t| t as f32) })).collect();
    // right of now the heat falls away: the edge that lives
    let reach = w * if nar { 0.16 } else { 0.11 };
    let tail = |px: f32| (1.0 - ((px - nx) / reach).clamp(0.0, 1.0)).powf(2.2);
    let falls: Vec<P> = now.map(|t| (1..=30).map(|i| nx + reach * i as f32 / 30.0).map(|px| (px, mix(bot, y(t), tail(px)) + rip(px) * tail(px))).collect()).unwrap_or_default();
    let mut surf: Vec<Vec<P>> = whole(&cpu).into_iter().map(|p| p.into_iter().map(|(px, t)| (px, y(t) + rip(px))).collect()).collect();
    if let Some(l) = surf.last_mut().filter(|l| l[l.len() - 1].0 >= nx - 1.0) {
        l.extend(&falls);
    }
    for s in &surf {
        // cut at one place between two pixels, so both halves meet
        for moving in [false, true] {
            let part: Vec<P> = s.iter().copied().filter(|p| if moving { p.0 >= cut - 0.01 } else { p.0 <= cut + 0.01 }).collect();
            if part.len() < 2 {
                continue;
            }
            let (a, b) = (part[0].0, part[part.len() - 1].0);
            for k in 0..4 {
                let top = part.iter().map(|q| (q.0, mix(q.1, bot, k as f32 * 0.2)));
                c.area_rows(top.chain([(b, bot), (a, bot)]), h * 0.1, bot, body(k as f32));
            }
        }
    }
    // the air hangs from the top and presses down
    let fan = &v.s.fans[0];
    let turn = &m.fans[0];
    let fy = |p: f32| mix(6.0, cap, p);
    let pe = c.snap_x(nx + w * if nar { 0.02 } else { 0.035 });
    let worked: Vec<(f32, Option<f32>)> = (0..=N).map(|i| (x(i), if i == N { fan.push().map(|_| turn.p) } else { v.h.fan(&fan.key, (1.0 - i as f64 / N as f64) * MINUTES).map(|p| p as f32 / 100.0) })).collect();
    let lit = turn.lit();
    let shade = |yy: f32| rgb(if lit { mix3([34.0, 50.0, 61.0], [71.0, 122.0, 150.0], yy / cap) } else { mix3([28.0, 33.0, 38.0], [56.0, 64.0, 72.0], yy / cap) }, 1.0);
    let bright = if lit { hex(0xA9DCF5) } else { rgb(GREY, 1.0) };
    for p in whole(&worked) {
        let mut l: Vec<P> = p.iter().map(|(px, p)| (*px, fy(*p))).collect();
        if l[l.len() - 1].0 >= nx - 1.0 {
            l.push((pe, l[l.len() - 1].1));
        }
        c.area_rows(l.iter().copied().chain([(l[l.len() - 1].0, 0.0), (l[0].0, 0.0)]), 0.0, cap + 2.0, shade);
        c.line(&l, 2.0, bright);
    }
    let gpu: Vec<(f32, Option<f32>)> = gpu.into_iter().map(|(i, t)| (x(i), t)).collect();
    for p in whole(&gpu) {
        let l: Vec<P> = p.iter().map(|(px, t)| (*px, y(*t))).collect();
        c.line(&l, 4.0, rgb([23.0, 25.0, 28.0], 0.8));
        c.line(&l, 1.5, hex(0xF1F3F5));
    }
    // older is dimmer; the two halves apart again
    for (a, b) in [(0.0, cut), (cut, nx)] {
        c.outline([(a, 0.0), (b, 0.0), (b, h), (a, h)]);
        c.fill_cols(a, b, |px| {
            let u = px / nx;
            rgb(page, if u < 0.75 { mix(0.72, 0.12, u / 0.75) } else { mix(0.12, 0.0, (u - 0.75) / 0.25) })
        });
    }
    // the air that falls now and spreads where it meets the heat: how fast is the rpm, how much is how hard the fan works
    if v.s.turns(0) {
        let (from, n) = (nx - w * if nar { 0.2 } else { 0.13 }, if nar { 26 } else { 54 });
        let ground = |px: f32| if px <= nx { v.h.cpu((1.0 - (px / nx) as f64) * MINUTES).map_or(bot, |t| y(t as f32)) } else { now.map_or(bot, |t| mix(bot, y(t), tail(px))) } - 7.0;
        let (p, top) = (turn.p, fy(turn.p));
        for i in 0..n {
            let al = (n as f32 * (0.2 + 0.8 * p) - i as f32).clamp(0.0, 1.0);
            if al == 0.0 {
                continue;
            }
            let px = mix(from, pe - 3.0, (i as f32 * 0.7549) % 1.0);
            let u = ((turn.flow * 0.45 + i as f64 * 0.5698) % 1.0) as f32;
            let l = 0.16 + 0.2 * p;
            let mut pts: Vec<P> = vec![];
            for k in 0..=6 {
                let q = u * 1.25 - l * (1.0 - k as f32 / 6.0);
                if q < 0.0 {
                    continue;
                }
                let (e, d) = ((q / 0.95).min(1.0), (q - 0.55).max(0.0));
                let xx = px + d * d * w * if px > nx { 0.2 } else { -0.22 };
                pts.push((xx, mix(top, ground(xx).max(top), 1.0 - (1.0 - e).powf(1.5))));
            }
            for k in 1..pts.len() {
                let f = k as f32 / pts.len() as f32;
                c.line(&pts[k - 1..=k], 1.0 + 1.6 * f, rgb([186.0, 228.0, 247.0], f * al * (0.35 + 0.5 * p) * ((1.0 - u) / 0.15).min(1.0) * (u / 0.1).min(1.0)));
            }
        }
    }
    // the limit is a tight line that the heat pushes up
    let ty = y(m.limit);
    // where its words belong when all has come to rest
    let rest = { let hi = (v.s.top.max(v.s.limit) as f32).max(83.0); mix(bot, h * 0.36, (v.s.limit as f32 - 40.0) / (hi - 40.0)).min(bot) };
    let mut line: Vec<(P, f32)> = vec![((0.0, ty), 0.0)];
    for part in &surf {
        // where nothing was read nothing pushes: the line stands at the limit there
        line.push(((part[0].0, ty), 0.0));
        for q in part {
            let o = ty - q.1;
            let l = if o > 40.0 { o } else { 6.0 * (1.0 + (o / 6.0).exp()).ln() };
            line.push(((q.0, ty - l - if l > 0.3 { l.min(3.0) } else { 0.0 }), l));
        }
        line.push(((part[part.len() - 1].0, ty), 0.0));
    }
    line.push(((w, ty), 0.0));
    // thicker where it is pushed, in six steps: one line for each
    let step = |l: f32| (((l - 3.0) / 16.0).clamp(0.0, 1.0) * 6.0).round() as i32;
    let mut from = 0;
    for i in 1..line.len() {
        if i + 1 == line.len() || step(line[i + 1].1) != step(line[i].1) {
            let (l, v) = (step(line[i].1) as f32 / 6.0, line[from..=i].iter().map(|p| p.0).collect::<Vec<P>>());
            c.line(&v, 2.0 + 2.6 * l, rgb([255.0, mix(255.0, 236.0, l), mix(255.0, 214.0, l)], 1.0));
            from = i;
        }
    }
    c.dot(w - 6.0, ty, 4.0, Color32::WHITE);
    // the GPU over a limit of its own: that limit, and in amber what of its line lies over it
    if let Some(l) = m.gpu_limit.filter(|_| v.s.gpu_over()) {
        let gy = y(l);
        c.dash((0.0, gy), (nx, gy), 5.0, 5.0, 1.4, rgb([238.0, 240.0, 242.0], 0.8));
        let was = c.clip((0.0, 0.0), (nx + 8.0, gy));
        for p in whole(&gpu) {
            c.line(&p.iter().map(|(px, t)| (*px, y(*t))).collect::<Vec<P>>(), 3.0, AMBER);
        }
        c.unclip(was);
        if let Some(t) = m.gpu {
            c.dot(nx, y(t), 6.0, PAGE);
            c.dot(nx, y(t), 4.5, AMBER);
        }
        if !c.mini {
            let say = format!("GPU limit {} °C", net::rint(v.s.gpu_limit.unwrap_or(0.0)));
            let (wide, x) = (c.wide(&say, 13.0, true), if nar { 10.0 } else { 16.0 });
            // clear of the line of the other limit
            let by = if gy < ty { gy.min(ty - 17.0) } else { gy.max(ty + 17.0) };
            c.round((x, by - 11.0), (x + wide + 16.0, by + 11.0), 11.0, PAGE);
            c.text(&say, x + 8.0, by + 4.5, 13.0, TEXT, Al::Left, true);
        }
    }
    if let Some(t) = now {
        c.line(&[(nx, y(t)), (nx, bot)], 1.0, rgb(page, 0.4));
        c.dot(nx, y(t) + rip(nx), 6.0, Color32::WHITE);
    }
    let edge = if nar { 10.0 } else { 18.0 };
    let big = if nar { 32.0 } else { 56.0 };
    let (say, col, sub) = match v.s.cpu {
        Some(t) => {
            let (word, (cool, warm, hot)) = (v.s.ink.cpu_word, v.s.ink.cpu_at);
            let range = match word {
                _ if nar => String::new(),
                "cool" => format!(", {} °C or less", net::g(cool)),
                "normal" => format!(", {} to {} °C", net::g(cool), net::g(warm)),
                "warm" => format!(", {} to {} °C", net::g(warm), net::g(hot)),
                "hot" => format!(", {} °C or more", net::g(hot)),
                _ => String::new(),
            };
            (format!("{} °C", net::rint(t)), v.s.ink.cpu, format!("CPU, {word}{range}"))
        }
        None => ("-".into(), v.s.ink.cpu, "CPU, no reading".into()),
    };
    // the words keep to the right of the air, so nothing runs through them
    let room = w - edge - pe - 6.0;
    let by = cap * 0.42 + big * 0.2;
    let l = c.wide(&say, big, true);
    c.text(&say, w - edge, by, if l > room { (big * room / l - 2.0).floor() } else { big }, col, Al::Right, true);
    if c.wide(&sub, 14.0, false) <= room {
        c.lit(&[(state_word(v.s.ink.cpu_word), v.s.ink.cpu)], |c| c.text(&sub, w - edge, by + 22.0, 14.0, TEXT, Al::Right, false));
    } else {
        let mut p = sub.splitn(3, ", ");
        let head = p.by_ref().take(2).collect::<Vec<_>>().join(", ");
        c.lit(&[(state_word(v.s.ink.cpu_word), v.s.ink.cpu)], |c| c.text(&head, w - edge, by + 22.0, 13.0, TEXT, Al::Right, false));
        c.text(p.next().unwrap_or(""), w - edge, by + 39.0, 13.0, DIM, Al::Right, false);
    }
    if !c.mini {
        let (n, value) = (c.cut_to(&fan.name, w * 0.4, 14.0, true), fan.words().0);
        let p = value.clone();
        // as wide for 5% as for 100%
        let p = "\u{2007}".repeat(4usize.saturating_sub(p.chars().count())) + &p;
        let say = format!("{n} {p}");
        let l = c.wide(&say, 14.0, true);
        c.round((pe - 22.0 - l, 7.0), (pe - 6.0, 29.0), 11.0, hex(0x0D141A));
        c.lit(&[(&value, v.s.ink.fan(0)[0])], |c| c.text(&say, pe - 14.0, 23.0, 14.0, TEXT, Al::Right, true));
    }
    let say = format!("Limit {} °C", net::rint(v.s.limit));
    if !c.mini {
        c.round((w - edge - c.wide(&say, 14.0, true) - 8.0, ty + 7.0), (w - edge + 8.0, ty + 28.0), 10.0, PAGE);
    }
    c.text_off(&say, (w - edge, rest + 22.0), (0.0, ty - rest), 14.0, Color32::WHITE, Al::Right, true);
    if let Some(g) = v.s.gpu {
        // below the words of the limit, wherever the line ends: a number that rides on it would jump at every reading
        let (gy, to) = ((ty + 46.0).min(bot - 14.0), (rest + 46.0).min(bot - 14.0));
        let say = if nar { format!("GPU {}°", net::rint(g)) } else { format!("GPU {} °C, {}", net::rint(g), v.s.ink.gpu_word) };
        let l = c.wide(&say, 13.0, true);
        if !c.mini {
            c.round((nx + 14.0, gy - 11.0), (nx + 28.0 + l, gy + 11.0), 4.0, hex(0x15181B));
        }
        let t = if nar { degrees(g) } else { format!("{} °C", net::rint(g)) };
        let word = if nar { "" } else { state_word(v.s.ink.gpu_word) };
        c.lit(&[(&t, v.s.ink.gpu), (word, v.s.ink.gpu)], |c| c.text_off(&say, (nx + 21.0, to + 4.5), (0.0, gy - to), 13.0, Color32::WHITE, Al::Left, true));
    }
    c.text("8 min ago", if nar { 10.0 } else { 16.0 }, h - 8.0, 12.0, DIM, Al::Left, false);
    c.text("now", nx, h - 8.0, 12.0, DIM, Al::Mid, false);
    if !v.h.peak().is_some_and(|p| p.1 >= 0.0) {
        let say = if nar { "No CPU readings yet" } else { "No CPU readings of the last 8 minutes yet" };
        let l = c.wide(say, 14.0, false) / 2.0 + 10.0;
        if !c.mini {
            c.round((nx / 2.0 - l, h * 0.6 - 16.0), (nx / 2.0 + l, h * 0.6 + 8.0), 12.0, PAGE);
        }
        c.text(say, nx / 2.0, h * 0.6, 14.0, DIM, Al::Mid, false);
    }
    c.hit(Hit::Temps, (0.0, 0.0), (w, h));
    // the fans
    let (cw, ch) = (wide / cols as f32, (below - 14.0) / rows as f32);
    for (i, f) in m.fans.iter().enumerate() {
        let (x0, y0) = (16.0f32.min(w * 0.03) + (i % cols) as f32 * cw, h + 14.0 + (i / cols) as f32 * ch);
        let r = (ch / 2.0 - 4.0).min(cw * 0.27).min(66.0);
        let (cx, cy) = (x0 + r + 4.0, y0 + ch / 2.0);
        c.dot(cx, cy, r, hex(0x101214));
        for b in 0..7 {
            let ang = f.ang + b as f32 * TAU / 7.0;
            let l = 0.5 + 0.5 * (ang + 0.7).cos();
            let at = |q: f32, a: f32| (cx + r * q * a.sin(), cy - r * q * a.cos());
            let front = (0..=5).map(|k| at((0.27 + k as f32 * 0.14).min(0.965), ang + 0.62 * (k as f32 / 5.0).powf(1.35)));
            let rim = (1..6).map(|k| at(0.965, ang + 0.62 - 0.6 * k as f32 / 6.0));
            let back = (0..=5).rev().map(|k| at((0.27 + k as f32 * 0.14).min(0.965), ang + 0.62 * (k as f32 / 5.0).powf(1.35) - 0.6 + 0.1 * (1.0 - k as f32 / 5.0)));
            let col = if f.lit() { mix3([88.0, 104.0, 118.0], [178.0, 202.0, 220.0], l) } else { mix3([44.0, 52.0, 60.0], [66.0, 76.0, 86.0], l) };
            c.area(front.chain(rim).chain(back), rgb(col, 0.95));
        }
        c.dot(cx, cy, r * 0.27, hex(0x2B3036));
        c.ring(cx, cy, r, 3.0, hex(0x4A535C));
        c.arc(cx, cy, r, 4.0, -PI / 2.0, -PI / 2.0 + TAU * f.p.min(0.9999));
        c.fill(if f.lit() { hex(0xA9DCF5) } else { rgb(GREY, 1.0) });
        let (a, b) = v.s.fans[i].words();
        let b = steady(&b);
        let [ink, rpm] = v.s.ink.fan(i);
        let (tx, room) = (cx + r + 12.0, cw - 2.0 * r - 20.0);
        if (56.0..90.0).contains(&ch) {
            c.text(&a, tx, cy - 10.0, 18.0, ink, Al::Left, true);
            c.text_in(&v.s.fans[i].name, room, tx, cy + 7.0, 12.0, TEXT, Al::Left, false);
            c.lit(&[(speed(&b), rpm)], |c| c.text_lines(&b, room, tx, cy + 23.0, 15.0, 12.0, hex(0xB4BAC1), Al::Left));
        } else if ch < 56.0 {
            c.text(&a, tx, cy - 1.0, 18.0, ink, Al::Left, true);
            c.lit(&[(speed(&b), rpm)], |c| c.text_in(&format!("{}, {b}", v.s.fans[i].name), room, tx, cy + 16.0, 12.0, DIM, Al::Left, false));
        } else {
            c.text(&a, tx, cy - 6.0, 26.0, ink, Al::Left, true);
            c.text_in(&v.s.fans[i].name, room, tx, cy + 15.0, 14.0, TEXT, Al::Left, false);
            c.lit(&[(speed(&b), rpm)], |c| c.text_lines(&b, room, tx, cy + 34.0, 16.0, 13.0, hex(0xB4BAC1), Al::Left));
        }
        c.hit(Hit::Fan(i), (x0, y0), (x0 + cw - 8.0, y0 + ch));
    }
}

// ---- Orbit ----
/// how high the list of the fans is below the ring in a picture this wide
pub fn list_high(n: usize, w: f32) -> f32 {
    n.div_ceil(list_cols(w)) as f32 * 24.0 + 14.0
}
fn list_cols(w: f32) -> usize {
    ((w / 230.0) as usize).clamp(1, 3)
}
/// what stands at a fan in Orbit: (its speed, a second line when nothing reads its rpm)
fn orbit_words(f: &Fan) -> (String, Option<String>) {
    let (a, b) = f.words();
    match (f.pct, f.rpm) {
        (Some(_), r) => (a, (f.set_only || r.is_none() || !f.has.is_empty()).then_some(b)),
        (None, Some(r)) => (steady(&format!("{} rpm", net::rint(r))), None),
        _ => (b, None),
    }
}
/// the ring: where its middle is, and its radius; then where the list of the fans is: (left, top, width of a column, columns,
/// height of a row). The words stand there and never move, at a fan is only its number
type Ring = (f32, f32, f32, Option<(f32, f32, f32, usize, f32)>);
fn ring(c: &Canvas, v: &View) -> Ring {
    let (w, h, n) = (c.w, c.h, v.s.fans.len());
    if c.mini {
        return (w / 2.0, h / 2.0, w.min(h) / 2.0 - 4.0, None);
    }
    let two = v.s.fans.iter().any(|f| orbit_words(f).1.is_some());
    // the list stands beside the ring or below it, where that leaves the larger ring
    let row = if two { 40.0 } else { 24.0 };
    let need = v.s.fans.iter().map(|f| c.wide(&f.name, 13.0, false) + c.wide(if f.pct.is_some() { "100%" } else { "8888 rpm" }, 13.0, true)).fold(0.0, f32::max) + 52.0;
    let lw = need.max(130.0).min(w * 0.36);
    let cols = list_cols(w).min(n);
    let lh = n.div_ceil(cols) as f32 * row + 14.0;
    let (side, below) = (if n as f32 * row > h { 0.0 } else { (w - lw - 24.0).min(h) }, w.min(h - lh));
    if side >= below {
        (lw + 24.0 + (w - lw - 24.0) / 2.0, h / 2.0, (side / 2.0 - 4.0).max(20.0), Some((14.0, (h - n as f32 * row) / 2.0, lw, 1, row)))
    } else {
        let r = (below / 2.0 - 4.0).max(20.0);
        (w / 2.0, (h - lh) / 2.0, r, Some((14.0, h - lh + 8.0, (w - 28.0) / cols as f32, cols, row)))
    }
}
/// the three lines in the middle of the ring: (size, how far its foot is below the middle) of each
struct Middle {
    cpu: P,
    now: P,
    sub: Option<P>,
}
/// Where they stand so that none touches the ring, whose inside has the radius `room`. In a small ring they move together,
/// then the letters get smaller; what still does not fit is left out, the page says it beside the picture
fn middle(c: &Canvas, now: &str, sub: &str, u: f32, room: f32) -> Middle {
    let k = u / 94.0;
    let (head, big, low) = ((15.0 * k + 1.0).max(12.0), 50.0 * k, (14.0 * k + 1.0).max(12.0));
    // digits and capitals are about this high
    let tall = |size: f32| size * 0.74;
    let half = |t: &str, size: f32, bold: bool| c.wide(t, size, bold) / 2.0;
    for (less, k) in [(0.0, 1.0), (1.0, 1.0), (2.0, 1.0), (2.0, 0.92), (2.0, 0.84)] {
        let (head, low, big) = (head - less, low - less, big * k);
        let w = half(sub, low, false);
        if w >= room {
            continue;
        }
        let y = (0.5 * u).max(0.2 * u + 15.0).min((room * room - w * w).sqrt());
        let mid = (0.2 * u).min(y - tall(low) - 3.0);
        let top = (-0.36 * u).min(mid - tall(big) - 3.0);
        let fits = |t: &str, size: f32, y: f32, off: f32| (half(t, size, true) + off).hypot((y - tall(size)).abs().max(y.abs())) <= room;
        if fits("CPU", head, top, 0.0) && fits(now, big, mid, 4.0 * k) {
            return Middle { cpu: (head, top), now: (big, mid), sub: Some((low, y)) };
        }
    }
    Middle { cpu: (head, -0.36 * u), now: (big, 0.2 * u), sub: None }
}
pub fn orbit(c: &mut Canvas, v: &View) {
    let m = v.m;
    let (cx, cy, r, list) = ring(c, v);
    let u = r / 3.42;
    let k = u / 94.0;
    let (n, limit, hot) = (m.fans.len(), v.s.limit as f32, v.s.cpu_over());
    let at = |a: f32, r: f32| (cx + a.cos() * r, cy + a.sin() * r);
    let small = (12.0 * k).clamp(11.0, 12.0);
    c.grain(v.h, TAU * r);
    // the last 8 minutes: 24 steps of 20 seconds, the newest at the top, on to the left
    for i in 0..24 {
        let a1 = -PI / 2.0 - i as f32 * PI / 12.0 - 0.02;
        let a0 = a1 - PI / 12.0 + 0.04;
        c.arc(cx, cy, r - 3.0, 4.0 * k.max(0.6), a0, a1);
        c.fill(if i == 0 { Color32::WHITE } else { hex(0x333D46) });
        if let Some(t) = v.h.cpu((i as f64 + 0.5) * MINUTES / 24.0).map(|t| t as f32) {
            let (wd, f) = (2.0 + ((t - 42.0) / 42.0).clamp(0.0, 1.0) * 15.0 * k, 1.0 - i as f32 / 32.0);
            c.arc(cx, cy, r - 9.0 * k.max(0.7) - wd / 2.0, wd, a0 + 0.03, a1 - 0.03);
            c.fill(if t.round() > limit { rgb(AMB, f) } else { rgb([143.0, 157.0, 170.0], f) });
        }
    }
    // three paths: the harder a fan works, the closer it runs to the heat. Where on its path it is means nothing
    const PATHS: [(f32, &str); 3] = [(2.56, "Slow"), (2.12, "Working"), (1.68, "Full speed")];
    let crowd = (5.0 / n as f32).clamp(0.55, 1.0);
    let q: Vec<(f32, f32, f32)> = m.fans.iter().enumerate().map(|(i, f)| {
        let p = f.p;
        let r = if p < 0.62 { mix(2.56, 2.12, soft(0.28, 0.62, p)) } else { mix(2.12, 1.68, soft(0.62, 0.97, p)) };
        (m.orbit * 1.4 + f.ride - 2.2 + i as f32 * TAU / n as f32, r, (25.0 + 9.0 * p) * k * crowd)
    }).collect();
    // how much is seen of a label of the ring at this place: it fades while a fan passes, with the number at it
    let away = |b: Box4| {
        let far = |p: P| (b[0] - p.0).max(p.0 - b[2]).max(0.0).hypot((b[1] - p.1).max(p.1 - b[3]).max(0.0));
        q.iter().map(|(a, r, d)| soft(3.0, 26.0, (far(at(*a, r * u)) - d - 4.0 * k).min(far(at(*a, r * u + d + 10.0)) - 12.0))).fold(1.0, f32::min)
    };
    let around = |p: P, x: f32, y: f32| [p.0 - x, p.1 - y, p.0 + x, p.1 + y];
    // the limit's own label
    let la = -PI / 2.0 + ((m.limit - 50.0) / 40.0).clamp(0.0, 1.0) * TAU;
    let lb = -PI / 2.0 + ((v.s.limit as f32 - 50.0) / 40.0).clamp(0.0, 1.0) * TAU;
    let (pill, pill_to) = (at(la, 1.4 * u), at(lb, 1.4 * u));
    let pill_box = around(pill, c.wide(&limit_text(v), 13.0, true) / 2.0 + 10.0, 14.0);
    let mut taken = vec![pill_box];
    let mut times = vec![];
    for (i, s) in ["now", "2 min", "4 min", "6 min"].into_iter().enumerate() {
        let p = at(-PI / 2.0 - i as f32 * PI / 2.0, r - if i % 2 == 1 { 46.0 } else { 36.0 } * k.max(0.8));
        let me = around(p, 20.0, 9.0);
        if !taken.iter().any(|t| touch(*t, me)) {
            taken.push(me);
            times.push((s, p, i == 0, away(me)));
        }
    }
    for (r, name) in PATHS {
        if name == "Slow" {
            for i in 0..90 {
                let a = i as f32 * TAU / 90.0;
                c.arc(cx, cy, r * u, 1.5, a, a + TAU / 225.0);
            }
            c.fill(hex(0x27313A));
        } else {
            c.ring(cx, cy, r * u, 1.5, hex(0x27313A));
        }
    }
    for (s, p, now, a) in times.into_iter().filter(|t| t.3 > 0.0) {
        let l = c.wide(s, small, now) / 2.0 + 4.0;
        if !c.mini {
            c.rect((p.0 - l, p.1 - 8.0), (p.0 + l, p.1 + 8.0), rgb([3.0, 5.0, 8.0], a * 2.2));
        }
        c.text(s, p.0, p.1 + 4.0, small, rgb(if now { [238.0, 240.0, 242.0] } else { [167.0, 176.0, 185.0] }, a), Al::Mid, now);
    }
    // the heat: 8 steps of 5 degrees around the middle, the CPU outside, the GPU inside
    let mut steps = |t: f32, r: f32, wide: f32, limit: f32, over: bool| {
        for i in 0..8 {
            let a0 = -PI / 2.0 + i as f32 * PI / 4.0 + 0.045;
            let (sp, d) = (PI / 4.0 - 0.09, 50.0 + i as f32 * 5.0);
            c.arc(cx, cy, r * u, wide * u, a0, a0 + sp);
            c.fill(hex(0x1A222D));
            let v = ((t - d) / 5.0).clamp(0.0, 1.0);
            if v > 0.0 {
                c.arc(cx, cy, r * u, wide * u, a0, a0 + sp * v);
                c.fill(if !over { hex(0xC4CED7) } else if d >= limit - 0.1 { AMBER } else { hex(0xA8803A) });
            }
        }
    };
    match (m.cpu, m.gpu) {
        (a, Some(b)) => {
            steps(a.unwrap_or(0.0), 1.115, 0.085, limit, hot);
            steps(b, 1.005, 0.075, v.s.gpu_limit.unwrap_or(200.0) as f32, v.s.gpu_over());
        }
        (a, None) => steps(a.unwrap_or(0.0), 1.06, 0.19, limit, hot),
    }
    c.line(&[at(la, 0.955 * u), at(la, 1.25 * u)], 2.5, Color32::WHITE);
    // the middle grows with the temperature
    let grown = |t: f32| mix(0.76, 0.88, ((t - 42.0) / 42.0).clamp(0.0, 1.0)) * u;
    let g = grown(m.cpu.unwrap_or(42.0));
    c.dot(cx, cy, g, if hot { hex(0x3A270B) } else { hex(0x11171D) });
    // a small ring has a thin one inside, so the words keep their room
    let line = 4.0 * k.clamp(0.3, 1.0);
    if hot {
        c.ring(cx, cy, g - line / 2.0, line, hex(0xA8782C));
    }
    let sub = match (v.s.cpu, v.s.gpu) {
        (None, None) => "no reading".into(),
        (_, Some(t)) => format!("GPU {}", degrees(t)),
        (Some(_), None) => v.s.ink.cpu_word.to_string(),
    };
    let say = v.s.cpu.map_or("-".into(), degrees);
    let room = |t: f32| if hot { grown(t) - line } else { 0.965 * u } - 1.5;
    // the same room at every temperature, so the words stand; only the smallest ring needs all there is
    let mut lines = middle(c, &say, &sub, u, room(limit));
    if lines.sub.is_none() {
        lines = middle(c, &say, &sub, u, room(v.s.cpu.unwrap_or(0.0) as f32));
    }
    c.text("CPU", cx, cy + lines.cpu.1, lines.cpu.0, TEXT, Al::Mid, true);
    c.text(&say, cx + 4.0 * k, cy + lines.now.1, lines.now.0, v.s.ink.cpu, Al::Mid, true);
    if let Some((size, y)) = lines.sub {
        let ink = if v.s.gpu.is_some() { v.s.ink.gpu } else { v.s.ink.cpu };
        let value = match (v.s.cpu, v.s.gpu) {
            (_, Some(t)) => degrees(t),
            _ => state_word(v.s.ink.cpu_word).to_string(),
        };
        c.lit(&[(&value, ink)], |c| c.text(&sub, cx, cy + y, size, hex(0xC4CED7), Al::Mid, false));
    }
    c.hit(Hit::Temps, (cx - u, cy - u), (cx + u, cy + u));
    let turns = |i: usize| v.s.turns(i);
    for (i, (a, r, d)) in q.iter().enumerate().filter(|q| turns(q.0)) {
        // the trail behind it
        let (l, dd) = (0.1 + m.fans[i].p * 0.5, d / (r * u));
        for j in 0..8 {
            c.arc(cx, cy, r * u, 3.0 * k, a - dd - l * (j + 1) as f32 / 8.0, a - dd - l * j as f32 / 8.0);
            c.fill(rgb([143.0, 157.0, 170.0], 0.75 * (1.0 - j as f32 / 8.0)));
        }
    }
    // the names of the paths fade while a fan passes
    for (r, name) in PATHS {
        let y = cy - r * u;
        let l = c.wide(name, small, false) + 14.0;
        let me = around((cx, y), l / 2.0, 9.0);
        if taken.iter().any(|t| touch(*t, me)) {
            continue;
        }
        taken.push(me);
        // and where the air of one further out runs to the middle
        let air = q.iter().filter(|q| q.1 >= r && q.0.sin() < 0.0).map(|q| soft(l / 2.0 + 0.08 * r * u, l / 2.0 + 0.08 * r * u + 24.0, (q.0.cos() * r * u).abs())).fold(1.0, f32::min);
        let a = away(me).min(air);
        if a > 0.0 {
            if !c.mini {
                c.rect((me[0], me[1]), (me[2], me[3]), rgb([3.0, 5.0, 8.0], a * 2.2));
            }
            c.text(name, cx, y + 4.0, small, rgb([167.0, 176.0, 185.0], a), Al::Mid, false);
        }
    }
    for (i, (a, r, d)) in q.iter().copied().enumerate() {
        let (f, (x, y)) = (&m.fans[i], at(a, r * u));
        // its air, on the way to the middle
        let (e, s0) = (1.2 * u, r * u - d - 3.0);
        if turns(i) && s0 - e >= 8.0 {
            for j in 0..4 {
                for o in [-0.055f32, 0.0, 0.055] {
                    let q = ((f.flow * 0.55 + j as f64 / 4.0 + o.abs() as f64 * 3.0) % 1.0) as f32;
                    let b = mix(s0, e, q);
                    let t = a + o * (1.0 + 0.3 * q);
                    c.line(&[at(t, b), at(t, e.max(b - (5.0 + 9.0 * f.p) * k))], 2.0 * k.max(0.6), rgb(mix3([112.0, 126.0, 139.0], [240.0, 244.0, 247.0], f.p), f.p * 0.9 * (PI * q).sin()));
                }
            }
        }
        c.dot(x, y, d + 4.0 * k, PAGE);
        c.dot(x, y, d, hex(0x2C3741));
        c.leaves(x, y, d * 0.86, f.ang, if f.lit() { [243.0, 245.0, 247.0] } else { GREY }, if f.lit() { f.p } else { 0.0 });
        c.hit(Hit::Fan(i), (x - d - 6.0, y - d - 6.0), (x + d + 6.0, y + d + 6.0));
        if !c.mini && n > 1 {
            // its number in the list rides beside it, between the pixels as it does
            let p = at(a, r * u + d + 10.0);
            c.dot(p.0, p.1, 9.0, PAGE);
            c.text_free(&(i + 1).to_string(), p.0, p.1 + 4.5, 12.0, TEXT);
        }
    }
    c.pill(&limit_text(v), pill_to, (pill.0 - pill_to.0, pill.1 - pill_to.1), false, away(pill_box));
    // the fans with their numbers
    let Some((lx, ly, lw, cols, row)) = list else { return };
    for (i, f) in v.s.fans.iter().enumerate() {
        let per = v.s.fans.len().div_ceil(cols);
        let (x, y) = (lx + (i / per) as f32 * lw, ly + (i % per) as f32 * row);
        let (say, sub) = &orbit_words(f);
        let end = x + lw - 12.0;
        if n > 1 {
            c.text(&(i + 1).to_string(), x + 16.0, y + 16.0, 12.0, TEXT, Al::Right, true);
        }
        let [ink, rpm] = v.s.ink.fan(i);
        c.text(say, end, y + 16.0, 13.0, ink, Al::Right, true);
        let l = c.wide(if f.pct.is_some() { "100%" } else { say }, 13.0, true);
        c.text_in(&f.name, lw - 48.0 - l, x + 26.0, y + 16.0, 13.0, hex(0xC4CED7), Al::Left, false);
        if let Some(s) = sub {
            c.lit(&[(speed(s), rpm)], |c| c.text_in(s, lw - 40.0, x + 26.0, y + 32.0, 12.0, DIM, Al::Left, false));
        }
        c.hit(Hit::Fan(i), (x, y), (x + lw - 6.0, y + row));
    }
}

// ---- Threads ----
pub fn threads(c: &mut Canvas, v: &View) {
    let (w, h, m, nar) = (c.w, c.h, v.m, c.w < 560.0);
    let n = v.s.fans.len();
    let r = c.snap_x(w - if nar { 118.0 } else { 236.0 });
    let bot = h - 26.0;
    let gpu = v.s.gpu.is_some();
    let hc = (h * if gpu { 0.36 } else { 0.46 }).min(if gpu { 210.0 } else { 260.0 });
    let gh = if gpu { (h * 0.17).min(96.0) } else { 0.0 };
    let low = hc + gh;
    let row = (bot - low - 8.0) / n as f32;
    let pad = if nar { 10.0 } else { 24.0 };
    for i in 0..4 {
        let x = r * i as f32 / 4.0;
        if i > 0 {
            c.line(&[(x, 0.0), (x, bot)], 1.0, hex(0x10161B));
        }
        if r > 460.0 || i % 2 == 0 {
            c.text(&format!("{} min ago", 8 - 2 * i), if i == 0 { pad } else { x }, h - 6.0, 12.0, DIM, if i == 0 { Al::Left } else { Al::Mid }, false);
        }
    }
    c.text("now", r, h - 6.0, 12.0, TEXT, Al::Mid, true);
    let (hi, rest) = (m.top.max(m.limit).max(84.0) + 2.0, (v.s.top.max(v.s.limit) as f32).max(84.0) + 2.0);
    let many = (r / 5.0) as usize;
    c.grain(v.h, r);
    let mut rows = |g: bool, base: f32, tall: f32, now: Option<f32>, limit: Option<f32>, goal: f32| {
        let y = |t: f32| base - ((t - 28.0) / (hi - 28.0)).clamp(0.03, 1.0) * tall;
        // with no limit nothing is over it
        let (limit, has) = (limit.unwrap_or(500.0), limit.is_some());
        let yt = if has { y(limit) } else { -1e4 };
        // three shapes: the lines under the limit, those that go over it, and what of them is over it
        let all: Vec<(f32, f32, bool)> = (0..many).filter_map(|i| {
            let x = r - i as f32 * 5.0;
            let ago = (1.0 - (x / r) as f64) * MINUTES;
            let t = if i == 0 { now? } else { if g { v.h.gpu(ago) } else { v.h.cpu(ago) }? as f32 };
            Some((x, y(t), t > limit))
        }).collect();
        for (hot, col) in [(false, [125.0, 139.0, 152.0]), (true, [196.0, 206.0, 215.0])] {
            for (x, top, _) in all.iter().filter(|q| q.2 == hot) {
                let top = top.max(yt.min(base));
                c.outline([(x - 1.0, top), (x + 1.0, top), (x + 1.0, base), (x - 1.0, base)]);
            }
            c.fill_cols(0.0, r, |x| rgb(col, mix(0.4, 1.0, x / r) * 0.8));
        }
        for (x, top, _) in all.iter().filter(|q| q.1 < yt - 3.0) {
            c.outline([(x - 1.5, *top), (x + 1.5, *top), (x + 1.5, yt - 3.0), (x - 1.5, yt - 3.0)]);
        }
        c.fill_cols(0.0, r, |x| rgb(AMB, mix(0.65, 1.0, x / r)));
        if has {
            c.dash((0.0, yt), (r, yt), 2.0, 5.0, 1.2, rgb([238.0, 240.0, 242.0], if g { 0.5 } else { 1.0 }));
        }
        if let Some(t) = if g { m.gpu } else { m.cpu } {
            c.dot(r, y(t), 8.0, PAGE);
            c.dot(r, y(t), 5.5, if if g { v.s.gpu_over() } else { v.s.cpu_over() } { AMBER } else { Color32::WHITE });
        }
        (yt, base - ((goal - 28.0) / (rest - 28.0)).clamp(0.03, 1.0) * tall)
    };
    let yt = rows(false, hc - 6.0, hc - 22.0, m.cpu, Some(m.limit), v.s.limit as f32);
    let yg = if gpu { rows(true, low - 6.0, gh - 14.0, m.gpu, m.gpu_limit, v.s.gpu_limit.unwrap_or(0.0) as f32) } else { (0.0, 0.0) };
    if !c.mini {
        // two labels in the colours of the page: the line runs into them
        for (say, (y, to), on) in [(limit_text(v), yt, true), (gpu_limit_text(v), yg, gpu && v.s.gpu_limit.is_some())] {
            if on {
                let l = c.wide(&say, 13.0, true) + 18.0;
                c.round((pad, y - 12.0), (pad + l, y + 12.0), 12.0, hex(0x1C242B));
                c.text_off(&say, (pad + 9.0, to + 4.5), (0.0, y - to), 13.0, TEXT, Al::Left, true);
            }
        }
    }
    let gap = if nar { 14.0 } else { 26.0 };
    let z = (hc * 0.42).min(88.0).min((w - r) * 0.42);
    large(c, v, false, r + gap, hc / 2.0 + z * 0.3, z, 14.0);
    c.hit(Hit::Temps, (0.0, 0.0), (w, low));
    if gpu {
        let z = 38.0f32.min(gh * 0.42).min((w - r) * 0.3);
        large(c, v, true, r + gap, hc + gh / 2.0 + z * 0.1, z, 13.0);
    }
    // each fan is a wave: how high it swings is how hard it works, how fast it runs is the rpm
    for (i, f) in m.fans.iter().enumerate() {
        let (cy, tall) = (low + 10.0 + row * (i as f32 + 0.5), (row * 0.44).min(60.0));
        let fan = &v.s.fans[i];
        let ph = (f.flow * 4.0 % TAU as f64) as f32;
        let steps = (r / 6.0) as usize;
        let past: Vec<(f32, Option<f32>)> = (0..=steps).map(|j| (r * j as f32 / steps as f32, if j == steps { fan.push().map(|_| f.p) } else { v.h.fan(&fan.key, (1.0 - j as f64 / steps as f64) * MINUTES).map(|p| p as f32 / 100.0) })).collect();
        let parts = whole(&past);
        for s in (0..6).rev() {
            let mut waves: Vec<Vec<P>> = vec![];
            for p in &parts {
                let l: Vec<P> = p.iter().map(|(x, q)| (*x, cy + (q * q * tall + 2.0) * (x * 0.045 - ph + s as f32 * 0.36).sin() * (1.0 - s as f32 * 0.09))).collect();
                waves.push(l);
            }
            let (a, b) = if f.lit() { (blue(0.1, 1.0), blue(f.p, 1.0)) } else { (rgb(GREY, 1.0), rgb(GREY, 1.0)) };
            let k = 1.0 - s as f32 * 0.15;
            let ink = |x: f32| {
                let u = (x / r).clamp(0.0, 1.0);
                let q = |a: u8, b: u8| mix(a as f32, b as f32, u);
                rgb([q(a.r(), b.r()), q(a.g(), b.g()), q(a.b(), b.b())], mix(0.1, k, u))
            };
            for l in &waves {
                c.wave(l, if s > 0 { 1.4 } else { 2.6 }, 0.0, r, ink);
            }
        }
        if f.known {
            let y = cy + (f.p * f.p * tall + 2.0) * (r * 0.045 - ph).sin();
            c.dot(r, y, 8.0, PAGE);
            c.dot(r, y, 5.0, if f.lit() { Color32::WHITE } else { rgb(GREY, 1.0) });
        }
        let (a, b) = fan.words();
        let (b, most) = (steady(&b), if fan.pct.is_some() { "100%" } else { "8888" });
        let [ink, rpm] = v.s.ink.fan(i);
        let z = 34.0f32.min(row * 0.5).min((w - r) * 0.2).max(14.0);
        if nar || row < 40.0 {
            c.text(&a, r + gap, cy + if row < 40.0 { 5.0 } else { 0.0 }, z, ink, Al::Left, true);
            let l = c.wide(most, z, true);
            if row < 40.0 {
                c.text_in(&fan.name, w - r - gap - l - 14.0, r + gap + l + 8.0, cy + 5.0, 12.0, DIM, Al::Left, false);
            } else {
                c.text_in(&fan.name, w - r - gap - 6.0, r + gap, cy + 16.0, 12.0, DIM, Al::Left, false);
                if row >= 84.0 {
                    c.lit(&[(speed(&b), rpm)], |c| c.text_lines(&b, w - r - gap - 6.0, r + gap, cy + 31.0, 15.0, 12.0, DIM, Al::Left));
                }
            }
        } else {
            c.text(&a, r + gap, cy + z * 0.3, z, ink, Al::Left, true);
            let l = c.wide(most, z, true).max(80.0);
            c.text_in(&fan.name, w - r - gap - l - 20.0, r + gap + l + 12.0, cy - 3.0, 14.0, TEXT, Al::Left, true);
            if row < 70.0 {
                c.lit(&[(speed(&b), rpm)], |c| c.text_in(&b, w - r - gap - l - 20.0, r + gap + l + 12.0, cy + 15.0, 13.0, DIM, Al::Left, false));
            } else {
                c.lit(&[(speed(&b), rpm)], |c| c.text_lines(&b, w - r - gap - l - 20.0, r + gap + l + 12.0, cy + 15.0, 16.0, 13.0, DIM, Al::Left));
            }
        }
        c.hit(Hit::Fan(i), (0.0, cy - row / 2.0), (w, cy + row / 2.0));
    }
    if v.h.peak().is_none() {
        c.text("No readings of the last 8 minutes yet", r / 2.0, hc * 0.5, 14.0, DIM, Al::Mid, false);
    }
}
