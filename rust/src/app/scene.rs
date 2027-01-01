//! What the live pictures of the Overview show and how it moves: one layer of data and motion for every theme, and the
//! canvas they paint on. A theme is one painter (`looks.rs`) and one line in `THEMES`.
//!
//! Everything here is a real reading. What is not known is `None`, is drawn as nothing and said in words. Only shapes glide
//! to a new reading; every number shown is the reading itself.

use super::looks;
use super::picture::{Ink, List, STEP};
use super::state;
use super::tone::{Colours, Tone};
use super::visible::{cut, Px};
use crate::net::{self, T};
use crate::{files, win};
use egui::{pos2, Color32, Context, FontFamily, FontId, Mesh, Pos2, Rect, TextureId, Vec2};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::f32::consts::{PI, TAU};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

/// where the head line and the numbers stand beside the picture
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Place {
    /// above it, small pictures below
    Top,
    /// above it, one row of controls below
    Row,
    /// in a column at the right
    Side,
    /// above it, the controls in the lower right corner of the picture
    Corner,
}
pub struct Theme {
    /// as it is kept in fan-look.json
    pub id: &'static str,
    pub name: &'static str,
    pub says: &'static str,
    pub place: Place,
    pub paint: fn(&mut Canvas, &View),
}
/// The first one is what a new install shows. One more theme = one more painter and one more line here
pub const THEMES: [Theme; 6] = [
    Theme { id: "push", name: "Push", says: "Heat pushes from the left, each fan pushes back", place: Place::Top, paint: looks::push },
    Theme { id: "streams", name: "Streams", says: "Fine lines of heat and air, with the last 8 minutes", place: Place::Row, paint: looks::streams },
    Theme { id: "slabs", name: "Slabs", says: "Large calm shapes, with the last 8 minutes", place: Place::Row, paint: looks::slabs },
    Theme { id: "air", name: "Heat against air", says: "The last 8 minutes as a hill, the air presses on it", place: Place::Corner, paint: looks::air },
    Theme { id: "orbit", name: "Orbit", says: "The harder a fan works, the closer it runs to the heat", place: Place::Side, paint: looks::orbit },
    Theme { id: "threads", name: "Threads", says: "The last 8 minutes in rows, each fan is a wave", place: Place::Row, paint: looks::threads },
];
fn look_file(cfg: &Path) -> std::path::PathBuf {
    cfg.with_file_name("fan-look.json")
}
/// the theme picked last; none, or one this version does not know = the first
pub fn read_theme(cfg: &Path) -> usize {
    let id = state::read_json(&look_file(cfg)).get("theme").text();
    THEMES.iter().position(|t| t.id == id).unwrap_or(0)
}
pub fn write_theme(cfg: &Path, i: usize) -> Result<(), String> {
    files::write_atomic(&look_file(cfg), &crate::obj! { "theme" => THEMES[i].id }.pretty())
}

// ---- the readings ----
#[derive(Clone, Default, Debug)]
pub struct Fan {
    pub name: String,
    /// what its past is kept under: its name, and which one it is when several have that name
    pub key: String,
    /// its row in the fan task's report, as two rows can have one name
    pub row: usize,
    /// percent of full speed; None = the board sets it, or it is not known
    pub pct: Option<f64>,
    pub rpm: Option<f64>,
    /// the rpm is only the speed set, nothing reads it back
    pub set_only: bool,
    /// who has it when this app drives it and it did not take the speed (state::has); "" = no such thing
    pub has: &'static str,
    /// the temperature it follows
    pub temp: Option<f64>,
    /// (temperature, percent) of the curve it runs
    pub curve: Vec<(f64, f64)>,
    /// percent learned on top of the curve
    pub learned: f64,
    /// a laptop's fan, that turns two to three times as fast as one in a PC
    pub quick: bool,
}
thread_local! {
    /// the letters (size, bold, letter) the pictures used since egui ran last, and whether one of them was not among them before
    static LETTERS: std::cell::RefCell<(std::collections::HashSet<(u32, bool, char)>, bool)> = Default::default();
}
/// egui runs now: it hands over every letter that it draws from here on
pub fn letters_anew() {
    LETTERS.with(|l| l.borrow_mut().0.clear());
    WORDS.with(|w| w.borrow_mut().all.clear());
}
/// a text laid out once: its letters in white, in points from its own corner
struct Word {
    t: String,
    size: u32,
    bold: bool,
    w: f32,
    /// from its top to the line it stands on
    foot: Option<f32>,
    mesh: Arc<Mesh>,
    /// for a place between two pixels: each letter with the clear edge around it
    edged: OnceCell<Arc<Mesh>>,
    /// for each letter the first of its corners in `mesh`
    starts: Vec<usize>,
    /// the same with parts in colours of their own, by (first corner, corner after the last, colour) and between two pixels.
    /// It stays one text
    coloured: RefCell<HashMap<(Vec<(usize, usize, Color32)>, bool), Arc<Mesh>>>,
}
#[derive(Default)]
struct Words {
    /// what they are laid out for: egui's page, the size of the sheet of letters, pixels per point
    of: Option<(Context, u64, [f32; 2], f32)>,
    all: HashMap<u64, Rc<Word>>,
}
thread_local! {
    static WORDS: RefCell<Words> = Default::default();
}
/// has a letter come up since this was asked last?
pub fn new_letters() -> bool {
    LETTERS.with(|l| std::mem::take(&mut l.borrow_mut().1))
}
#[cfg(test)]
thread_local! {
    /// the texts that were cut
    pub static CUT: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(vec![]) };
    /// the texts the pictures wrote, with their colours
    pub static SAID: std::cell::RefCell<Vec<(String, Color32)>> = const { std::cell::RefCell::new(vec![]) };
}
/// the name a fan's past is kept under: `n` others of this name come before it
pub fn fan_key(name: &str, n: usize) -> String {
    if n == 0 { name.into() } else { format!("{name}\n{}", n + 1) }
}
impl Fan {
    /// the speed that was read. One that was only set says nothing about what turns
    pub fn read(&self) -> Option<f64> {
        self.rpm.filter(|_| !self.set_only)
    }
    /// how hard it works, 0 to 1, for the size of what is drawn. A fan the board sets has no percent: its rpm on one fixed scale
    pub fn push(&self) -> Option<f64> {
        self.pct.map(|p| p / 100.0).or(self.rpm.map(|r| r / if self.quick { 5000.0 } else { 2000.0 })).map(|p| p.clamp(0.0, 1.0))
    }
    /// what is written large, and the line under it
    pub fn words(&self) -> (String, String) {
        let n = |v: f64| net::rint(v).to_string();
        let who = crate::app::state::has_short(self.has);
        match (self.pct, self.rpm) {
            (Some(p), Some(r)) if !who.is_empty() => (format!("{}%", n(p)), format!("{} rpm, {who}", n(r))),
            _ if !who.is_empty() => ("-".into(), who.into()),
            (Some(p), Some(r)) if self.set_only => (format!("{}%", n(p)), format!("{} rpm set, not read", n(r))),
            (Some(p), Some(r)) => (format!("{}%", n(p)), format!("{} rpm", n(r))),
            (Some(p), None) => (format!("{}%", n(p)), "no rpm reading".into()),
            (None, Some(r)) => (n(r), "rpm, set by the board".into()),
            _ => ("-".into(), "no reading".into()),
        }
    }
}
#[derive(Clone, Default, Debug)]
pub struct Shot {
    pub cpu: Option<f64>,
    pub gpu: Option<f64>,
    /// "Keep CPU under", and the GPU's own limit when it has one
    pub limit: f64,
    pub gpu_limit: Option<f64>,
    pub watt: Option<f64>,
    pub fans: Vec<Fan>,
    /// a fan task reports now: only then anything moves
    pub live: bool,
    pub warm: f64,
    pub hot: f64,
    /// the highest temperature of the last 8 minutes, for the scale of the pictures of the past
    pub top: f64,
    pub ink: Inks,
}
/// the colours of the readings as they are now (`tone.rs`), and the word that says the same as a temperature's
#[derive(Clone, Debug)]
pub struct Inks {
    pub cpu: Color32,
    pub gpu: Color32,
    pub watt: Color32,
    /// the highest of the last 8 minutes
    pub peak: Color32,
    /// how the CPU and the GPU stand
    pub tones: [Tone; 2],
    pub cpu_word: &'static str,
    pub gpu_word: &'static str,
    /// the last blue temperature of the CPU, and where it turns orange and red
    pub cpu_at: (f64, f64, f64),
    /// for each fan: its large number, and its rpm
    pub fans: Vec<[Color32; 2]>,
}
impl Default for Inks {
    fn default() -> Inks {
        Inks { cpu: Color32::WHITE, gpu: Color32::WHITE, watt: Color32::WHITE, peak: Color32::WHITE, tones: [Tone::Grey; 2], cpu_word: "no reading", gpu_word: "no reading", cpu_at: (55.0, 60.0, 75.0), fans: vec![] }
    }
}
impl Inks {
    pub fn fan(&self, i: usize) -> [Color32; 2] {
        self.fans.get(i).copied().unwrap_or([Color32::WHITE; 2])
    }
}
/// the tones on the dark pictures. The blue leans to violet: the air, a switch and a link are of another blue
pub const INKS: Colours = [DIM, hex(0x8AB4FF), Color32::WHITE, hex(0xFFA44F), hex(0xFF7B72)];
impl Shot {
    pub fn cpu_over(&self) -> bool {
        self.cpu.is_some_and(|t| net::rint(t) > self.limit)
    }
    pub fn gpu_over(&self) -> bool {
        self.gpu.zip(self.gpu_limit).is_some_and(|(t, l)| net::rint(t) > l)
    }
    /// does this fan turn as far as is known? Only a speed that was read, and read now, moves anything
    pub fn turns(&self, i: usize) -> bool {
        self.live && self.fans[i].read().is_some_and(|r| r > 0.0)
    }
}

/// one moment of the last 8 minutes
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Past {
    pub at: i64,
    pub cpu: Option<f64>,
    pub gpu: Option<f64>,
    pub watt: Option<f64>,
    pub fans: Vec<(String, f64)>,
}
pub const MINUTES: f64 = 8.0;
/// two readings further apart than this have nothing between them
const GAP: f64 = 45.0;
#[derive(Default)]
pub struct History {
    /// what the window read itself, a reading every 3 s
    own: Vec<Past>,
    all: Vec<Past>,
    now: i64,
    /// the moment it was read, and the clock of the pictures then
    from: (i64, f64),
    /// where the shapes are now, on their way to the newest reading: the past ends there
    live: Option<Past>,
    /// it goes on in steps of so many ms, see `Canvas::grain`
    grain: Cell<i64>,
}
/// after so many ms the shapes have come to a reading
const JOINS: i64 = 2500;
/// a row of thermal-log.csv, the fan task's own record of every 10 s; `max` = a laptop fan's full speed
pub fn log_row(l: &str, max: f64) -> Option<Past> {
    let (head, rest) = l.split_once('"')?;
    let h: Vec<&str> = head.split(',').collect();
    let at = T::parse(&h.first()?.replace(' ', "T"))?.0;
    // "NaN" and "inf" are words a number can be read from; they are no reading
    let num = |t: &str| t.trim().parse::<f64>().ok().filter(|v| v.is_finite());
    let n = |i: usize| h.get(i).and_then(|v| num(v));
    let mut fans: Vec<(String, f64)> = vec![];
    let rows = rest.split('"').next()?.split("; ").filter_map(|f| {
        // <name>=40%/900rpm/55.0C/+2, a laptop: fan=3000rpm/2900rpm/55.0C/+0 (set, read). A name can hold any sign
        let mut v = f.rsplitn(4, '/');
        let (_, _, read, set) = (v.next()?, v.next()?, v.next()?, v.next()?);
        let (name, set) = set.rsplit_once('=')?;
        let rpm = |t: &str| t.strip_suffix("rpm").and_then(num);
        let p = match set.strip_suffix('%') {
            Some(p) => num(p),
            None => rpm(read).or(rpm(set)).map(|r| r * 100.0 / max.max(1.0)),
        };
        Some((name.to_string(), p.map(|p| p.clamp(0.0, 100.0))))
    });
    let mut names: Vec<String> = vec![];
    for (name, p) in rows {
        let key = fan_key(&name, names.iter().filter(|n| **n == name).count());
        names.push(name);
        fans.extend(p.map(|p| (key, p)));
    }
    Some(Past { at, cpu: n(3), gpu: n(4), watt: n(5), fans })
}
impl History {
    /// the fan task's rows, and the reading of now when there is one
    pub fn read(&mut self, cfg: &Path, max: f64, now: T, s: &Shot) {
        let old = now.0 - (MINUTES * 60_000.0) as i64 - 30_000;
        let log = cfg.with_file_name("thermal-log.csv");
        let mut v = String::new();
        for p in [files::with_ext(&log, ".1"), log] {
            if let Ok((b, _)) = files::tail(&p, 48 << 10) {
                v += &String::from_utf8_lossy(&b);
                v.push('\n');
            }
        }
        if s.live {
            let fans = s.fans.iter().filter_map(|f| Some((f.key.clone(), f.pct?))).collect();
            self.own.push(Past { at: now.0, cpu: s.cpu, gpu: s.gpu, watt: s.watt, fans });
        }
        self.own.retain(|p| p.at > old && p.at <= now.0);
        self.all = v.lines().filter_map(|l| log_row(l, max)).filter(|p| p.at > old && p.at <= now.0).chain(self.own.iter().cloned()).collect();
        self.all.sort_by_key(|p| p.at);
        self.now = now.0;
        self.from = (now.0, f64::NAN);
        self.live = None;
    }
    /// the past as it is at this moment of the pictures' clock
    pub fn glide(&mut self, s: &Shot, m: &Motion, clock: f64) {
        if self.from.1.is_nan() {
            self.from.1 = clock;
        }
        // the next reading comes every 3 s; when none does the past stands
        self.now = self.from.0 + ((clock - self.from.1).clamp(0.0, 6.0) * 1000.0) as i64;
        let fans = s.fans.iter().zip(&m.fans).filter(|f| f.0.pct.is_some()).map(|(f, t)| (f.key.clone(), (t.p as f64 * 1e6).round() / 1e4)).collect();
        self.live = s.live.then(|| Past { at: self.now, cpu: m.cpu.map(|t| t as f64), gpu: m.gpu.map(|t| t as f64), watt: m.watt.map(|t| t as f64), fans });
    }
    /// the highest temperature in it
    pub fn top(&self) -> Option<f64> {
        self.all.iter().flat_map(|p| [p.cpu, p.gpu]).flatten().reduce(f64::max)
    }
    /// a value so many minutes ago, between the two readings around that moment; None = nothing was read then
    pub fn at(&self, ago: f64, f: impl Fn(&Past) -> Option<f64>) -> Option<f64> {
        let g = self.grain.get().max(1);
        let t = self.now.div_euclid(g) * g - (ago * 60_000.0) as i64;
        // what was read just now goes to its place together with the shapes: so the past glides on and never jumps
        let f = |p: &Past| f(self.live.as_ref().filter(|l| p.at > l.at - JOINS).unwrap_or(p));
        let i = self.all.partition_point(|p| p.at < t);
        let one = |p: &Past| ((p.at - t).abs() as f64 <= 15_000.0).then(|| f(p)).flatten();
        match (i.checked_sub(1).and_then(|i| self.all.get(i)), self.all.get(i).or(self.live.as_ref())) {
            (Some(a), Some(b)) if (b.at - a.at) as f64 <= GAP * 1000.0 => match (f(a), f(b)) {
                (Some(x), Some(y)) => Some(x + (y - x) * ((t - a.at) as f64 / (b.at - a.at).max(1) as f64)),
                (x, y) => x.or(y),
            },
            (a, b) => a.and_then(one).or(b.and_then(one)),
        }
    }
    pub fn cpu(&self, ago: f64) -> Option<f64> {
        self.at(ago, |p| p.cpu)
    }
    pub fn gpu(&self, ago: f64) -> Option<f64> {
        self.at(ago, |p| p.gpu)
    }
    /// `name`: what `fan_key` made of it
    pub fn fan(&self, name: &str, ago: f64) -> Option<f64> {
        self.at(ago, |p| p.fans.iter().find(|f| f.0 == name).or(p.fans.first().filter(|f| f.0 == "fan" && name == "Fan")).map(|f| f.1))
    }
    /// the highest CPU temperature and how many minutes ago
    pub fn peak(&self) -> Option<(f64, f64)> {
        self.all.iter().filter(|p| self.now - p.at <= (MINUTES * 60_000.0) as i64).filter_map(|p| Some((p.cpu?, (self.now - p.at) as f64 / 60_000.0))).max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.total_cmp(&a.1)))
    }
    #[cfg(test)]
    pub fn of(all: Vec<Past>, now: i64) -> History {
        History { all, now, ..Default::default() }
    }
}
pub fn ago_text(m: f64) -> String {
    if m < 0.4 { "now".into() } else if m < 1.0 { "under a minute ago".into() } else { format!("{} min ago", net::rint(m)) }
}

// ---- what moves ----
#[derive(Clone, Default)]
pub struct Turn {
    /// how hard it works, on its way to the reading
    pub p: f32,
    pub known: bool,
    /// its rpm is read: what it does is known. Else it is drawn grey and stands
    pub read: bool,
    /// angle, turns and air carried so far, by the real rpm
    pub ang: f32,
    pub flow: f64,
    /// how far the air is along its way in Streams and Slabs; the way's length is what the painter found last
    pub way: f64,
    pub len: Cell<f32>,
    /// Orbit: how far it is from its place in the round. They ride round together; when one of them stands, that one stays
    /// where it is and the others swing beside it, so none runs into it
    pub ride: f32,
    /// how deep it presses into the heat, and how fast that changes
    pub dent: f32,
    speed: f32,
    /// how fast it turns, on its way to the rpm that was read
    rpm: f64,
}
impl Turn {
    /// what it does is known: its colours say how hard it works
    pub fn lit(&self) -> bool {
        self.known && self.read
    }
}
#[derive(Default)]
pub struct Motion {
    pub cpu: Option<f32>,
    pub gpu: Option<f32>,
    pub limit: f32,
    pub gpu_limit: Option<f32>,
    pub fans: Vec<Turn>,
    pub watt: Option<f32>,
    /// the top of the scale of the past
    pub top: f32,
    /// watt seconds so far: the heat moves with them
    pub heat: f64,
    pub orbit: f32,
    /// how far the swing beside a fan that stands has come
    swing: f32,
    /// something is still on its way to the reading
    far: bool,
    at: Option<f64>,
}
/// Pictures a second, at the least, while something moves and is seen. The window shows as many more as its screen needs so
/// that each one stands equally long
pub const RATE: f64 = 30.0;
/// Orbit: how far a fan swings to each side beside one that stands, with `n` of them
pub fn sway(n: usize) -> f32 {
    0.2 * TAU / n.max(1) as f32
}
impl Motion {
    /// on to the moment `now` (seconds of any clock that runs evenly). `still`: nothing moves, the shapes stand at the reading
    pub fn step(&mut self, s: &Shot, now: f64, still: bool) {
        let gone = (now - self.at.unwrap_or(now)).max(0.0);
        let fresh = self.at.is_none() || self.fans.len() != s.fans.len();
        self.at = Some(now);
        if self.fans.len() != s.fans.len() {
            self.fans = (0..s.fans.len()).map(|i| Turn { ang: i as f32 * 0.5, flow: i as f64 * 1.7, way: i as f64 * 0.3, len: Cell::new(300.0), ..Default::default() }).collect();
        }
        // after a pause (covered, asleep) the picture is at once where the readings are, and nothing jumps ahead
        let snap = fresh || still || gone > 1.0;
        let k = if snap { 1.0 } else { 1.0 - (-gone / 0.4).exp() } as f32;
        let dt = if still || gone > 1.0 { 0.0 } else { gone };
        // On the way to a reading: how far is a matter of the time gone by, not of how many pictures were shown. What is nearer
        // than anybody sees is there
        let (mut far, mut more) = (false, false);
        let mut to = |v: &mut f32, want: f64, least: f32| {
            let want = want as f32;
            *v += (want - *v) * k;
            if (*v - want).abs() > least { far = true } else { *v = want }
        };
        let was_watt = self.watt;
        for (v, want, least) in [(&mut self.cpu, s.cpu, 0.004), (&mut self.gpu, s.gpu, 0.004), (&mut self.gpu_limit, s.gpu_limit, 0.004), (&mut self.watt, s.watt.map(|w| w.clamp(0.0, 1000.0)), 0.05)] {
            match (v.as_mut(), want) {
                (Some(v), Some(w)) => to(v, w, least),
                _ => *v = want.map(|w| w as f32),
            }
        }
        for (v, want) in [(&mut self.limit, s.limit), (&mut self.top, s.top)] {
            if *v == 0.0 {
                *v = want as f32;
            }
            to(v, want, 0.004);
        }
        let mut sum = 0.0;
        for (t, f) in self.fans.iter_mut().zip(&s.fans) {
            let p = f.push();
            t.read = f.read().is_some();
            if t.known != p.is_some() {
                (t.known, t.p) = (p.is_some(), p.unwrap_or(0.0) as f32);
            }
            if t.read {
                to(&mut t.p, p.unwrap_or(0.0), 0.0003);
            } else {
                t.p = p.unwrap_or(0.0) as f32;
            }
            // no rpm that was read = nothing turns, nothing glides. Another speed is taken on softly
            let want = f.read().filter(|_| s.live).map(|r| r.clamp(0.0, 12_000.0) * if f.quick { 0.4 } else { 1.0 });
            let was = t.rpm;
            t.rpm = want.map_or(0.0, |w| if (w - was).abs() < 1.0 { w } else { was + (w - was) * k as f64 });
            more |= want.is_some_and(|w| w != t.rpm);
            let rpm = if want.is_some() { (was + t.rpm) / 2.0 } else { 0.0 };
            t.ang = (t.ang + (dt * TAU as f64 * rpm / 5000.0) as f32) % TAU;
            t.flow += dt * rpm / 1000.0;
            t.way += dt * rpm * 0.2 / t.len.get().max(60.0) as f64;
            let turns = want.is_some_and(|w| w > 0.0);
            let want = if turns { t.p * t.p } else { 0.0 };
            if snap || !t.read {
                (t.dent, t.speed) = (want, 0.0);
            }
            // a spring that swings out, solved for any length of time: the same with 30 and with 240 pictures a second
            let (x, v, e, (sin, cos)) = (t.dent - want, t.speed, (-1.6 * dt as f32).exp(), (4.8415 * dt as f32).sin_cos());
            t.dent = want + e * (x * cos + (v + 1.6 * x) / 4.8415 * sin);
            t.speed = e * (v * cos - (1.6 * v + 26.0 * x) / 4.8415 * sin);
            if (t.dent - want).abs() < 0.001 && t.speed.abs() < 0.004 {
                (t.dent, t.speed) = (want, 0.0);
            } else {
                more = true;
            }
            sum += if turns { t.p } else { 0.0 };
        }
        if sum > 0.0 {
            let on = dt as f32 * (0.03 + 0.2 * sum / self.fans.len() as f32);
            let n = self.fans.len();
            // what nobody reads, or does not turn, stands here too
            let all = (0..n).all(|i| s.turns(i));
            if all {
                self.orbit = (self.orbit + on) % (TAU * 5.0);
                self.swing = 0.0;
            } else {
                self.swing = (self.swing + on * 1.4 / sway(n).max(0.4)) % TAU;
            }
            // softly from one to the other
            let (to, k) = (if all { 0.0 } else { sway(n) * self.swing.sin() }, 1.0 - (-dt as f32 / 1.2).exp());
            for (i, t) in self.fans.iter_mut().enumerate() {
                if s.turns(i) {
                    t.ride += (to - t.ride) * k;
                }
            }
        }
        if s.live {
            let w = |w: Option<f32>| w.unwrap_or(0.0).clamp(0.0, 160.0) as f64;
            self.heat += dt * (w(was_watt.or(self.watt)) + w(self.watt)) / 2.0;
        }
        self.far = (far || more) && !still;
    }
    /// does anything move? If not, no picture is drawn until the next reading
    pub fn moves(&self, s: &Shot, still: bool) -> bool {
        !still && (self.far || s.live && (s.watt.is_some_and(|w| w > 0.0) || (0..s.fans.len()).any(|i| s.turns(i))))
    }
}

// ---- the canvas ----
/// what can be pressed in a picture
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    Fan(usize),
    Temps,
    /// the limit, that can be dragged: x of the first and the last degree of its scale
    Limit(f32, f32),
}
pub struct View<'a> {
    pub s: &'a Shot,
    pub m: &'a Motion,
    pub h: &'a History,
}
pub type P = (f32, f32);
pub fn mix(a: f32, b: f32, k: f32) -> f32 {
    a + (b - a) * k
}
/// 0 to 1 with soft ends
pub fn soft(a: f32, b: f32, v: f32) -> f32 {
    let v = ((v - a) / (b - a)).clamp(0.0, 1.0);
    v * v * (3.0 - 2.0 * v)
}
pub type Rgb = [f32; 3];
pub fn mix3(a: Rgb, b: Rgb, k: f32) -> Rgb {
    let k = k.clamp(0.0, 1.0);
    [0, 1, 2].map(|i| mix(a[i], b[i], k))
}
pub fn rgb(c: Rgb, a: f32) -> Color32 {
    let q = c.map(|v| v.clamp(0.0, 255.0) as u8);
    Color32::from_rgba_unmultiplied(q[0], q[1], q[2], (a.clamp(0.0, 1.0) * 255.0) as u8)
}
pub const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}
pub const PAGE: Color32 = hex(0x030508);
pub const TEXT: Color32 = hex(0xEEF0F2);
pub const DIM: Color32 = hex(0xA7B0B9);
pub const AMBER: Color32 = hex(0xF5BB55);
pub const AMB: Rgb = [245.0, 187.0, 85.0];

pub struct Canvas<'a> {
    pub list: List,
    ctx: &'a Context,
    at: Pos2,
    /// points per unit of the drawing, pixels per point
    k: f32,
    ppp: f32,
    clip: Px,
    tex: [f32; 2],
    pub w: f32,
    pub h: f32,
    /// a preview: shapes only, no words
    pub mini: bool,
    /// width kept free in the lower right corner (Place::Corner), and how much more height than usual it needs
    pub side: Vec2,
    pub hits: Vec<(Hit, Rect)>,
    /// the values of the words written now, see `lit`
    lit: Vec<(String, Color32)>,
}
#[derive(Clone, Copy, PartialEq)]
pub enum Al {
    Left,
    Mid,
    Right,
}
impl<'a> Canvas<'a> {
    pub fn new(ctx: &'a Context, r: Rect, clip: Px, w: f32, mini: bool, list: List) -> Canvas<'a> {
        let (ppp, k) = (ctx.pixels_per_point(), r.width() / w);
        let tex = ctx.fonts(|f| f.font_image_resolution()).map(|v| v as f32);
        let of = (ctx.clone(), ctx.cumulative_pass_nr(), tex, ppp);
        WORDS.with(|w| {
            let w = &mut *w.borrow_mut();
            if w.of.as_ref() != Some(&of) {
                w.all.clear();
                w.of = Some(of);
            }
        });
        Canvas { list, ctx, at: r.min, k, ppp, clip, tex, w, h: r.height() / k, mini, side: Vec2::ZERO, hits: vec![], lit: vec![] }
    }
    fn px(&self, p: P) -> [f32; 2] {
        [(self.at.x + p.0 * self.k) * self.ppp, (self.at.y + p.1 * self.k) * self.ppp]
    }
    /// The past is `wide` for its 8 minutes: it creeps by one pixel or two a second. It goes on by a third of a pixel at a
    /// time, which no eye tells from less, and its many lines are not drawn 30 times a second for nothing
    pub fn grain(&self, h: &History, wide: f32) {
        h.grain.set((MINUTES * 60_000.0 / (wide * self.k * self.ppp).max(1.0) as f64 / 3.0) as i64);
    }
    /// onto the nearest line between pixels
    pub fn snap_x(&self, x: f32) -> f32 {
        ((self.px((x, 0.0))[0]).round() / self.ppp - self.at.x) / self.k
    }
    /// everything after this is drawn inside this part only; gives back what it was
    pub fn clip(&mut self, a: P, b: P) -> Px {
        let (p, q) = (self.px(a), self.px(b));
        let r = [p[0].round() as i32, p[1].round() as i32, q[0].round() as i32, q[1].round() as i32];
        let now = cut(self.clip, r).unwrap_or([0; 4]);
        std::mem::replace(&mut self.clip, now)
    }
    pub fn unclip(&mut self, was: Px) {
        self.clip = was;
    }
    pub fn hit(&mut self, h: Hit, a: P, b: P) {
        let r = |p: P| pos2(self.at.x + p.0 * self.k, self.at.y + p.1 * self.k);
        self.hits.push((h, Rect::from_min_max(r(a), r(b))));
    }
    pub fn outline(&mut self, v: impl IntoIterator<Item = P>) {
        for p in v {
            let q = self.px(p);
            self.list.to(q);
        }
        self.list.close();
    }
    pub fn fill(&mut self, c: Color32) {
        self.list.fill(Ink::Flat(c), self.clip);
    }
    pub fn area(&mut self, v: impl IntoIterator<Item = P>, c: Color32) {
        self.outline(v);
        self.fill(c);
    }
    /// filled with one colour per row of pixels: `f` gets the height in the drawing's units
    pub fn area_rows(&mut self, v: impl IntoIterator<Item = P>, y0: f32, y1: f32, f: impl Fn(f32) -> Color32) {
        self.outline(v);
        let (a, b) = (self.px((0.0, y0))[1].floor() as i32, self.px((0.0, y1))[1].ceil() as i32);
        let t = (a..b.max(a + 1)).map(|y| f(((y as f32 + 0.5) / self.ppp - self.at.y) / self.k)).collect();
        self.list.fill(Ink::Rows(a, 1, t), self.clip);
    }
    /// one colour for each few columns of pixels between these places, and the first of the columns
    fn cols(&self, x0: f32, x1: f32, f: impl Fn(f32) -> Color32) -> (i32, Vec<Color32>) {
        let (a, b) = (self.px((x0, 0.0))[0].floor() as i32 / STEP, self.px((x1, 0.0))[0].ceil() as i32 / STEP);
        let mid = STEP as f32 / 2.0;
        (a * STEP, (a..=b.max(a)).map(|x| f((((x * STEP) as f32 + mid) / self.ppp - self.at.x) / self.k)).collect())
    }
    pub fn fill_cols(&mut self, x0: f32, x1: f32, f: impl Fn(f32) -> Color32) {
        let (a, v) = self.cols(x0, x1, f);
        self.list.fill(Ink::Cols(a, v), self.clip);
    }
    /// a line that runs from left to right, with a colour of its own at each place
    pub fn wave(&mut self, v: &[P], w: f32, x0: f32, x1: f32, f: impl Fn(f32) -> Color32) {
        self.outline(v.iter().copied());
        let (a, c) = self.cols(x0, x1, f);
        self.list.line(self.thick(w), Ink::Cols(a, c), self.clip);
    }
    /// a line that runs down, with a colour of its own for each few pixels: `f` gets the height
    pub fn fall(&mut self, v: &[P], w: f32, f: impl Fn(f32) -> Color32) {
        let (Some(a), Some(b)) = (v.first(), v.last()) else { return };
        let (a, b) = (self.px(*a)[1] as i32 / STEP, self.px(*b)[1] as i32 / STEP);
        let c = (a..=b.max(a)).map(|y| f((((y * STEP) as f32 + STEP as f32 / 2.0) / self.ppp - self.at.y) / self.k)).collect();
        self.outline(v.iter().copied());
        self.list.line(self.thick(w), Ink::Rows(a * STEP, STEP, c), self.clip);
    }
    /// colours side by side between these lines, that all run down through the same heights
    pub fn steps(&mut self, v: &[Vec<P>], c: Vec<Color32>) {
        v.iter().for_each(|l| self.outline(l.iter().copied()));
        self.list.steps(c, self.clip);
    }
    /// in pixels, and never thinner than a line that still shows
    fn thick(&self, w: f32) -> f32 {
        (w * self.k * self.ppp).max(0.8)
    }
    pub fn rect(&mut self, a: P, b: P, c: Color32) {
        if b.0 > a.0 && b.1 > a.1 {
            self.area([a, (b.0, a.1), b, (a.0, b.1)], c);
        }
    }
    pub fn round(&mut self, a: P, b: P, r: f32, c: Color32) {
        let r = r.min((b.0 - a.0) / 2.0).min((b.1 - a.1) / 2.0).max(0.0);
        let v = [(b.0 - r, a.1 + r, -PI / 2.0), (b.0 - r, b.1 - r, 0.0), (a.0 + r, b.1 - r, PI / 2.0), (a.0 + r, a.1 + r, PI)].into_iter().flat_map(|(x, y, s)| (0..=5).map(move |i| s + i as f32 * PI / 10.0).map(move |t| (x + t.cos() * r, y + t.sin() * r)));
        self.area(v, c);
    }
    /// the outline of a line through these points; `fill` draws it, together with others made before it
    pub fn stroke(&mut self, v: &[P], w: f32) {
        let half = self.thick(w) / (self.k * self.ppp) / 2.0;
        for q in v.windows(2) {
            let (a, b) = (q[0], q[1]);
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let l = dx.hypot(dy);
            if l < 1e-3 {
                continue;
            }
            let (ux, uy) = (dx / l * half, dy / l * half);
            self.outline([(a.0 - uy, a.1 + ux), (b.0 - uy, b.1 + ux), (b.0 + uy, b.1 - ux), (a.0 + uy, a.1 - ux)]);
        }
    }
    pub fn line(&mut self, v: &[P], w: f32, c: Color32) {
        self.outline(v.iter().copied());
        self.list.line(self.thick(w), Ink::Flat(c), self.clip);
    }
    pub fn dash(&mut self, a: P, b: P, on: f32, off: f32, w: f32, c: Color32) {
        let l = (b.0 - a.0).hypot(b.1 - a.1);
        let at = |d: f32| (mix(a.0, b.0, d / l), mix(a.1, b.1, d / l));
        for i in 0..(l / (on + off)).ceil().max(0.0) as usize {
            let d = i as f32 * (on + off);
            self.stroke(&[at(d), at((d + on).min(l))], w);
        }
        self.fill(c);
    }
    pub fn dot(&mut self, x: f32, y: f32, r: f32, c: Color32) {
        if r > 0.0 {
            let n = ((r * self.k * self.ppp).sqrt() * 5.0).clamp(10.0, 72.0) as usize;
            self.area((0..n).map(|i| i as f32 * TAU / n as f32).map(|a| (x + a.cos() * r, y + a.sin() * r)), c);
        }
    }
    pub fn arc(&mut self, x: f32, y: f32, r: f32, w: f32, a0: f32, a1: f32) {
        if a1 <= a0 || r <= 0.0 {
            return;
        }
        let n = (((r * self.k * self.ppp).sqrt() * 5.0 * (a1 - a0) / TAU).ceil() as usize).clamp(2, 96);
        let (o, i) = (r + w / 2.0, (r - w / 2.0).max(0.0));
        let t = |k: usize| a0 + (a1 - a0) * k as f32 / n as f32;
        self.outline((0..=n).map(|k| (x + t(k).cos() * o, y + t(k).sin() * o)).chain((0..=n).rev().map(|k| (x + t(k).cos() * i, y + t(k).sin() * i))));
    }
    pub fn ring(&mut self, x: f32, y: f32, r: f32, w: f32, c: Color32) {
        // two halves: one outline around a whole ring would close onto itself
        self.arc(x, y, r, w, 0.0, PI + 0.01);
        self.arc(x, y, r, w, PI, TAU + 0.01);
        self.fill(c);
    }
    fn word(&self, t: &str, size: f32, bold: bool) -> Rc<Word> {
        // whole sizes only: a window that is dragged wider would else need new letters for every width
        let size = if size > 30.0 { (size / 4.0).round() * 4.0 } else { size.round() };
        let id = {
            use std::hash::{Hash, Hasher};
            let mut h = std::hash::DefaultHasher::new();
            (t, size as u32, bold).hash(&mut h);
            h.finish()
        };
        if let Some(w) = WORDS.with(|w| w.borrow().all.get(&id).filter(|w| w.t == t && w.size == size as u32 && w.bold == bold).cloned()) {
            return w;
        }
        LETTERS.with(|l| {
            let l = &mut *l.borrow_mut();
            for c in t.chars() {
                l.1 |= l.0.insert((size as u32, bold, c));
            }
        });
        let f = FontId::new(size, if bold { FontFamily::Name("semi".into()) } else { FontFamily::Proportional });
        let (g, zero) = self.ctx.fonts_mut(|v| (v.layout_no_wrap(t.to_string(), f.clone(), Color32::WHITE), v.glyph_width(&f, '0')));
        let mut m = Mesh::with_texture(TextureId::default());
        let mut wide = 0.0f32;
        let mut starts = vec![];
        for r in &g.rows {
            let (n, by): (u32, Vec2) = (m.vertices.len() as u32, r.pos.to_vec2());
            m.indices.extend(r.visuals.mesh.indices.iter().map(|i| i + n));
            m.vertices.extend(r.visuals.mesh.vertices.iter().map(|v| egui::epaint::Vertex { pos: v.pos + by, uv: pos2(v.uv.x / self.tex[0], v.uv.y / self.tex[1]), color: v.color }));
            // Every digit gets the same width. The font moves some of them closer together ("11"), and a number would change its
            // width with its value
            let mut to = 0.0;
            for (i, q) in r.glyphs.iter().enumerate() {
                starts.push((n + q.first_vertex) as usize);
                let own = r.glyphs.get(i + 1).map_or(r.size.x, |n| n.pos.x) - q.pos.x;
                let (step, x) = if q.chr.is_ascii_digit() || q.chr == '\u{2007}' { (zero, to + (zero - q.advance_width) / 2.0) } else { (own, to) };
                if !q.uv_rect.is_nothing() {
                    let k = (n + q.first_vertex) as usize;
                    let by = ((x + q.uv_rect.offset.x) * self.ppp).round() / self.ppp + by.x - m.vertices[k].pos.x;
                    m.vertices[k..k + 4].iter_mut().for_each(|v| v.pos.x += by);
                }
                to += step;
            }
            wide = wide.max(to);
        }
        let foot = g.rows.first().and_then(|r| Some(r.pos.y + r.glyphs.first()?.pos.y));
        let w = Rc::new(Word { t: t.into(), size: size as u32, bold, w: wide, foot, mesh: Arc::new(m), edged: OnceCell::new(), starts, coloured: Default::default() });
        WORDS.with(|q| q.borrow_mut().all.insert(id, w.clone()));
        w
    }
    pub fn wide(&self, t: &str, size: f32, bold: bool) -> f32 {
        self.word(t, size, bold).w
    }
    /// a text with its foot line at `y`; its width
    #[allow(clippy::too_many_arguments)]
    pub fn text(&mut self, t: &str, x: f32, y: f32, size: f32, c: Color32, al: Al, bold: bool) -> f32 {
        self.text_off(t, (x, y), (0.0, 0.0), size, c, al, bold)
    }
    /// A text whose place is at `p`, and that is `off` away from it now, on its way there. At its place it stands on whole
    /// pixels, so its letters are sharp; on the way it glides between them
    #[allow(clippy::too_many_arguments)]
    pub fn text_off(&mut self, t: &str, p: P, off: P, size: f32, c: Color32, al: Al, bold: bool) -> f32 {
        if self.mini || t.is_empty() {
            return 0.0;
        }
        let values: Vec<(&str, Color32)> = self.lit.iter().map(|(s, c)| (s.as_str(), *c)).collect();
        let parts = if values.is_empty() { vec![(0..t.len(), c)] } else { crate::app::tone::parts(t, c, &values) };
        #[cfg(test)]
        SAID.with(|s| s.borrow_mut().extend(parts.iter().map(|p| (t[p.0.clone()].to_string(), p.1))));
        let q = self.word(t, size, bold);
        let Some(foot) = q.foot.filter(|_| c.a() > 0) else { return q.w };
        let x = match al {
            Al::Left => p.0,
            Al::Mid => p.0 - q.w / 2.0,
            Al::Right => p.0 - q.w,
        };
        let at = |place: f32, off: f32| {
            let v = (place * self.ppp).round() + off * self.ppp;
            // the last bit of the way is no way
            if (v - v.round()).abs() < 0.02 { v.round() } else { v }
        };
        let by = [at(self.at.x + x, off.0), at(self.at.y + p.1 - foot, off.1)];
        let m = if by[0].fract() == 0.0 && by[1].fract() == 0.0 { &q.mesh } else {
            q.edged.get_or_init(|| {
                let mut m = Mesh::clone(&q.mesh);
                for v in m.vertices.chunks_exact_mut(4) {
                    let mid = v.iter().fold(Vec2::ZERO, |a, v| a + v.pos.to_vec2()) / 4.0;
                    for v in v {
                        let s = |a: f32, b: f32| if a < b { -1.0 } else { 1.0 };
                        let (x, y) = (s(v.pos.x, mid.x), s(v.pos.y, mid.y));
                        v.pos += Vec2::new(x, y) / self.ppp;
                        v.uv += Vec2::new(x / self.tex[0], y / self.tex[1]);
                    }
                }
                Arc::new(m)
            })
        };
        if parts.len() == 1 {
            self.list.mesh(m.clone(), self.ppp, by, parts[0].1, self.clip);
            return q.w;
        }
        let corner = |byte: usize| q.starts.get(t[..byte].chars().count()).copied().unwrap_or(m.vertices.len());
        let key: Vec<_> = parts.into_iter().map(|(r, c)| (corner(r.start), corner(r.end), c)).collect();
        let one = q.coloured.borrow_mut().entry((key, !Arc::ptr_eq(m, &q.mesh))).or_insert_with_key(|k| {
            let mut x = Mesh::clone(m);
            // the letters are white: their corners take the colour, and the whole is drawn as it is
            for (a, b, c) in &k.0 {
                x.vertices[*a..*b].iter_mut().for_each(|v| v.color = *c);
            }
            Arc::new(x)
        }).clone();
        self.list.mesh(one, self.ppp, by, Color32::WHITE, self.clip);
        q.w
    }
    /// what is written inside has these values in their colours, see `tone::parts`
    pub fn lit<R>(&mut self, values: &[(&str, Color32)], f: impl FnOnce(&mut Canvas) -> R) -> R {
        self.lit = values.iter().map(|v| (v.0.to_string(), v.1)).collect();
        let r = f(self);
        self.lit.clear();
        r
    }
    /// a small text that rides on something: its middle is at (x, y), between the pixels
    pub fn text_free(&mut self, t: &str, x: f32, y: f32, size: f32, c: Color32) {
        let q = self.word(t, size, true);
        let gap = |v: f32| v - (v * self.ppp).round() / self.ppp;
        let off = (gap(self.at.x + x - q.w / 2.0), gap(self.at.y + y - q.foot.unwrap_or(0.0)));
        self.text_off(t, (x, y), off, size, c, Al::Mid, true);
    }
    /// the text, or as many of its first letters and an ellipsis as fit. A number at its end stays: it tells one fan from the next
    pub fn cut_to(&self, t: &str, room: f32, size: f32, bold: bool) -> String {
        if self.wide(t, size, bold) <= room {
            return t.into();
        }
        #[cfg(test)]
        CUT.with(|c| c.borrow_mut().push(t.into()));
        // the most letters that fit, found by halves: a name can have thousands
        let cut = |t: &str, least: usize, end: &str| {
            let say = |n: usize| t.chars().take(n).collect::<String>().trim_end_matches(['.', ' ']).to_string() + "…" + end;
            let fits = |n: usize| self.wide(&say(n), size, bold) <= room;
            let (mut a, mut b) = (least, t.chars().count());
            if a >= b || !fits(a) {
                return None;
            }
            while b - a > 1 {
                let m = (a + b) / 2;
                if fits(m) { a = m } else { b = m }
            }
            Some(say(a))
        };
        let end = t.rsplit_once(' ').filter(|e| e.1.len() < 5 && e.1.contains(|c: char| c.is_ascii_digit()));
        end.and_then(|(a, e)| cut(a, 3, e)).or_else(|| cut(t, 1, "")).unwrap_or("…".into())
    }
    /// a text that is cut to a width, with an ellipsis where it ends early
    #[allow(clippy::too_many_arguments)]
    pub fn text_in(&mut self, t: &str, room: f32, x: f32, y: f32, size: f32, c: Color32, al: Al, bold: bool) -> f32 {
        let s = self.cut_to(t, room, size, bold);
        self.text(&s, x, y, size, c, al, bold)
    }
    /// a text that goes on in a second line, `step` lower, after its comma when one line is too short
    #[allow(clippy::too_many_arguments)]
    pub fn text_lines(&mut self, t: &str, room: f32, x: f32, y: f32, step: f32, size: f32, c: Color32, al: Al) {
        match t.split_once(", ") {
            Some((a, b)) if self.wide(t, size, false) > room => {
                self.text_in(&format!("{a},"), room, x, y, size, c, al, false);
                self.text_in(b, room, x, y + step, size, c, al, false);
            }
            _ => _ = self.text_in(t, room, x, y, size, c, al, false),
        }
    }
    /// a light label with dark words: its middle belongs at `p` and is `off` from there now; `a` = how much of it is seen
    pub fn pill(&mut self, t: &str, p: P, off: P, grips: bool, a: f32) {
        if self.mini || a <= 0.0 {
            return;
        }
        let w = self.wide(t, 13.0, true) + if grips { 46.0 } else { 18.0 };
        let (x, y, dark) = (p.0 + off.0, p.1 + off.1, rgb([15.0, 18.0, 20.0], a));
        if a < 1.0 {
            // nothing shines through it while it fades
            self.round((x - w / 2.0, y - 13.0), (x + w / 2.0, y + 13.0), 13.0, rgb([3.0, 5.0, 8.0], a * 2.2));
        }
        self.round((x - w / 2.0, y - 13.0), (x + w / 2.0, y + 13.0), 13.0, rgb([238.0, 240.0, 242.0], a));
        self.text_off(t, (p.0, p.1 + 4.5), off, 13.0, dark, Al::Mid, true);
        if grips {
            for k in [-1.0, 1.0] {
                let a = x + k * (w / 2.0 - 10.0);
                self.line(&[(a - k * 3.0, y - 4.0), (a + k * 1.5, y), (a - k * 3.0, y + 4.0)], 1.6, dark);
            }
        }
    }
    /// the small fan: five leaves, a trail behind them when it works hard
    pub fn leaves(&mut self, x: f32, y: f32, r: f32, ang: f32, c: Rgb, p: f32) {
        const L: [(P, P, P); 3] = [((0.42, -0.36), (0.7, -0.46), (0.88, -0.34)), ((0.99, -0.2), (0.98, 0.1), (0.86, 0.24)), ((0.66, 0.12), (0.42, 0.1), (0.2, 0.17))];
        let mut leaf = vec![];
        let mut a = (0.2, -0.06);
        for (b, c, d) in L {
            for i in 0..6 {
                let (u, v) = (i as f32 / 6.0, 1.0 - i as f32 / 6.0);
                let f = |a: f32, b: f32, c: f32, d: f32| v * v * v * a + 3.0 * v * v * u * b + 3.0 * v * u * u * c + u * u * u * d;
                leaf.push((f(a.0, b.0, c.0, d.0), f(a.1, b.1, c.1, d.1)));
            }
            a = d;
        }
        leaf.push(a);
        for g in (0..if p > 0.8 { 3 } else if p > 0.5 { 2 } else { 1 }).rev() {
            for i in 0..5 {
                let (s, c) = (ang - g as f32 * 0.2 + i as f32 * TAU / 5.0).sin_cos();
                self.outline(leaf.iter().map(|q| (x + (q.0 * c - q.1 * s) * r, y + (q.0 * s + q.1 * c) * r)));
            }
            self.fill(rgb(c, if g == 0 { 1.0 } else { 0.28 / g as f32 }));
        }
        self.dot(x, y, r * 0.17, rgb(c, 1.0));
    }
    /// the large fan: swept flat blades
    #[allow(clippy::too_many_arguments)]
    pub fn blades(&mut self, x: f32, y: f32, r: f32, ang: f32, n: usize, c: Color32, edge: Option<Color32>, hub: f32) {
        let k = if r * self.k > 110.0 { 14 } else { 9 };
        let w = TAU / n as f32;
        let at = |a: f32, q: f32| (x + a.cos() * q * r, y + a.sin() * q * r);
        let mut fronts = vec![];
        for i in 0..n {
            let a = ang + i as f32 * w;
            let row = |j: usize| {
                let u = j as f32 / k as f32;
                (mix(hub + 0.03, 0.95, u), a + w * 0.95 * u.powf(1.5), u)
            };
            let front: Vec<P> = (0..=k).map(row).map(|(q, s, _)| at(s, q)).collect();
            let back = (0..=k).rev().map(row).map(|(q, s, u)| at(s + w * mix(0.62, 0.72, u), q));
            self.outline(front.iter().copied().chain((1..6).map(|j| at(a + w * (0.95 + 0.12 * j as f32), 0.95))).chain(back).chain([at(a + w * 0.41, hub + 0.03), at(a + w * 0.2, hub + 0.03)]));
            fronts.push(front);
        }
        self.fill(c);
        if let Some(e) = edge {
            for f in fronts {
                self.stroke(&f, 1.5);
            }
            self.fill(e);
        }
    }
}

/// draws a theme into this part of the window; `old`: a list nobody needs any more, for its memory
#[allow(clippy::too_many_arguments)]
pub fn compose(ctx: &Context, theme: usize, v: &View, r: Rect, clip: Px, mini: bool, side: Vec2, mut old: List) -> (List, Vec<(Hit, Rect)>) {
    old.clear();
    // a preview is the picture of a window of a usual size, made small
    let mut c = Canvas::new(ctx, r, clip, if mini { 900.0 } else { r.width() }, mini, old);
    c.side = side;
    if r.width() > 20.0 && r.height() > 20.0 {
        (THEMES[theme].paint)(&mut c, v);
    }
    (c.list, c.hits)
}
/// seconds that go on evenly, for `Motion::step`
pub fn clock() -> f64 {
    clock_at(std::time::Instant::now())
}
pub fn clock_at(t: std::time::Instant) -> f64 {
    static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let t0 = *T0.get_or_init(std::time::Instant::now);
    t.saturating_duration_since(t0).as_secs_f64()
}
pub fn now() -> T {
    win::now()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn shot(cpu: f64, rpm: Option<f64>) -> Shot {
        Shot { cpu: Some(cpu), gpu: Some(40.0), limit: 70.0, gpu_limit: Some(80.0), watt: Some(50.0), live: true, warm: 60.0, hot: 75.0, top: cpu, ink: Default::default(), fans: vec![Fan { name: "Fan".into(), pct: Some(40.0), rpm, ..Default::default() }] }
    }
    #[test]
    fn pictures_are_asked_for_only_while_something_moves() {
        let mut m = Motion::default();
        let mut s = shot(50.0, Some(900.0));
        let mut t = 0.0;
        let mut go = |m: &mut Motion, s: &Shot, sec: f64| {
            let end = t + sec;
            while t < end {
                m.step(s, t, false);
                t += 1.0 / RATE;
            }
            m.moves(s, false)
        };
        assert!(go(&mut m, &s, 3.0), "a fan turns");
        s.cpu = Some(60.0);
        go(&mut m, &s, 1.0);
        assert!((m.cpu.unwrap() - 60.0).abs() < 1.0);
        // no rpm, no watt: nothing moves, and the angle stays
        s.fans[0].rpm = None;
        s.watt = None;
        let a = m.fans[0].ang;
        assert_eq!((go(&mut m, &s, 4.0), m.fans[0].ang), (false, a));
        // a new reading is still gone to
        s.cpu = Some(70.0);
        assert!(go(&mut m, &s, 0.2));
        assert!(!go(&mut m, &s, 5.0) && m.cpu == Some(70.0));
        // old readings do not turn a fan either
        let mut old = shot(70.0, Some(900.0));
        old.live = false;
        go(&mut m, &old, 5.0);
        let a = m.fans[0].ang;
        assert_eq!((go(&mut m, &old, 1.0), m.fans[0].ang), (false, a));
    }
    #[test]
    fn it_moves_the_same_with_30_and_with_240_pictures_a_second() {
        let run = |rate: f64| {
            let (mut m, mut s) = (Motion::default(), shot(50.0, Some(900.0)));
            for i in 0..=(6.0 * rate) as usize {
                let t = i as f64 / rate;
                if t >= 2.0 {
                    s = shot(80.0, Some(1500.0));
                    (s.watt, s.fans[0].pct) = (Some(120.0), Some(90.0));
                }
                m.step(&s, t, false);
            }
            m
        };
        let a = run(30.0);
        for rate in [60.0, 120.0, 144.0, 240.0] {
            let b = run(rate);
            let (p, q) = (&a.fans[0], &b.fans[0]);
            for (what, a, b, most) in [("CPU", a.cpu.unwrap() as f64, b.cpu.unwrap() as f64, 0.01), ("turned", p.flow, q.flow, 0.03), ("way", p.way, q.way, 0.03), ("press", p.dent as f64, q.dent as f64, 0.01), ("heat", a.heat, b.heat, 3.0), ("round", a.orbit as f64, b.orbit as f64, 0.01)] {
                assert!((a - b).abs() < most, "{what} at {rate}: {a} and {b}");
            }
        }
        // and each step is as long as the one before
        let (mut m, s) = (Motion::default(), shot(50.0, Some(900.0)));
        let mut v = vec![];
        for i in 0..90 {
            let was = m.fans.first().map(|t| t.flow);
            m.step(&s, i as f64 / 30.0, false);
            v.extend(was.map(|w| m.fans[0].flow - w));
        }
        let (lo, hi) = v[60..].iter().fold((f64::MAX, 0.0f64), |a, d| (a.0.min(*d), a.1.max(*d)));
        assert!(lo > 0.0 && hi - lo < 1e-9, "{lo} to {hi}");
    }
    #[test]
    fn the_past_glides_on_and_takes_a_new_reading_in_without_a_jump() {
        let base = 1_000_000_000i64;
        let own = |k: i64| Past { at: base + k * 3000, cpu: Some(if k % 2 == 0 { 50.0 } else { 70.0 }), ..Default::default() };
        let (mut m, mut most, mut was) = (Motion::default(), 0.0f64, None::<Vec<f64>>);
        for k in 40..50 {
            let s = shot(own(k).cpu.unwrap(), Some(900.0));
            let mut h = History::of((0..=k).map(own).collect(), base + k * 3000);
            h.from = (h.now, f64::NAN);
            for i in 0..90 {
                let t = k as f64 * 3.0 + i as f64 / 30.0;
                m.step(&s, t, false);
                h.glide(&s, &m, t);
                // the share of the way at 40 places of the last two minutes
                let v: Vec<f64> = (0..40).map(|j| h.cpu(j as f64 * 0.05).unwrap()).collect();
                if let Some(w) = was.filter(|_| k > 41) {
                    most = v.iter().zip(&w).map(|(a, b)| (a - b).abs()).fold(most, f64::max);
                }
                was = Some(v);
            }
        }
        // 20 degrees up and down every 3 s are 0.22 degrees a picture, near now a little more
        assert!(most < 2.0, "a jump of {most} degrees");
    }
    #[test]
    fn a_fan_without_a_reading_stands_on_its_ring() {
        let mut s = shot(50.0, Some(900.0));
        s.fans = vec![s.fans[0].clone(); 4];
        let (mut m, mut t) = (Motion::default(), 0.0);
        let place = |m: &Motion, i: usize| m.orbit * 1.4 + m.fans[i].ride;
        let mut go = |m: &mut Motion, s: &Shot, sec: f64| {
            let (mut most, end) = (0.0f32, t + sec);
            while t < end {
                m.step(s, t, false);
                let was: Vec<f32> = (0..4).map(|i| place(m, i)).collect();
                t += 0.05;
                m.step(s, t, false);
                // the round starts anew after five times
                most = (0..4).map(|i| (place(m, i) - was[i]).abs()).filter(|d| *d < 6.0).fold(most, f32::max);
            }
            most
        };
        go(&mut m, &s, 5.0);
        let a = m.orbit;
        assert!(a > 0.0 && m.fans.iter().all(|t| t.ride == 0.0), "all are read: all ride round together");
        // no reading, only set, or not turning
        for (rpm, set_only) in [(None, false), (Some(900.0), true), (Some(0.0), false)] {
            (s.fans[1].rpm, s.fans[1].set_only) = (rpm, set_only);
            let was = [0, 1].map(|i| place(&m, i));
            let mut far = 0.0f32;
            for _ in 0..200 {
                assert!(go(&mut m, &s, 0.2) < 0.05, "nothing jumps");
                assert_eq!(place(&m, 1), was[1], "it stands");
                far = far.max((place(&m, 0) - was[0]).abs());
                assert!((m.fans[0].ride - m.fans[1].ride).abs() < 2.0 * sway(4), "none runs into it");
            }
            assert!(far > 0.05, "the others move");
            // it is read again: softly back into the round
            s.fans[1] = s.fans[0].clone();
            assert!(go(&mut m, &s, 20.0) < 0.05 && m.fans.iter().all(|t| t.ride.abs() < 1e-3));
        }
        assert!(m.orbit != a);
    }
    #[test]
    fn a_pause_and_less_motion_jump_to_the_reading_and_turn_nothing() {
        let mut m = Motion::default();
        m.step(&shot(50.0, Some(900.0)), 0.0, false);
        m.step(&shot(50.0, Some(900.0)), 0.1, false);
        let a = m.fans[0].ang;
        assert!(a > 0.0);
        m.step(&shot(80.0, Some(900.0)), 600.0, false);
        assert_eq!((m.cpu, m.fans[0].ang), (Some(80.0), a));
        m.step(&shot(60.0, Some(900.0)), 600.1, true);
        assert_eq!((m.cpu, m.fans[0].ang, m.moves(&shot(60.0, Some(900.0)), true)), (Some(60.0), a, false));
    }
    #[test]
    fn the_past_is_what_was_read_and_nothing_else() {
        let r = log_row("2026-12-31 08:00:00,Balanced,0,61.2,45.0,88.0,12,\"CPU Fan=44%/980rpm/61.2C/+2; System Fan #1 / a=b=35%/-rpm/45.0C/0\",4300,5000", 5000.0).unwrap();
        assert_eq!((r.cpu, r.gpu, r.watt), (Some(61.2), Some(45.0), Some(88.0)));
        assert_eq!(r.fans, [("CPU Fan".to_string(), 44.0), ("System Fan #1 / a=b".to_string(), 35.0)]);
        let r = log_row("2026-12-31 08:00:10,Quiet,0,61.2,,,,\"fan=3000rpm/2500rpm/61.2C/+0\",,", 5000.0).unwrap();
        assert_eq!((r.gpu, r.fans[0].1), (None, 50.0));
        assert_eq!(log_row("2026-12-31 08:00:10,Quiet,0,61.2,,,,\"fan=3000rpm/-rpm/61.2C/+0\",,", 5000.0).unwrap().fans[0].1, 60.0);
        assert!(log_row("time,profile,ceiling,cpu,gpu,cpuW,gpuLoad,fans,cpuMHz,cpuMaxMHz", 5000.0).is_none());
        // no numbers, and two fans of one name
        let r = log_row("2026-12-31 08:00:10,Quiet,0,NaN,inf,-inf,,\"A=NaN%/1rpm/2C/0; A=30%/1rpm/2C/0; A=40%/1rpm/2C/0\",,", 5000.0).unwrap();
        assert_eq!((r.cpu, r.gpu, r.watt), (None, None, None));
        assert_eq!(r.fans, [(fan_key("A", 1), 30.0), (fan_key("A", 2), 40.0)]);
        let p = |sec: i64, cpu: Option<f64>| Past { at: sec * 1000, cpu, ..Default::default() };
        let h = History::of(vec![p(0, Some(50.0)), p(10, Some(60.0)), p(200, Some(90.0)), p(210, None), p(400, Some(70.0))], 400_000);
        let at = |sec: f64| h.cpu((400.0 - sec) / 60.0);
        assert_eq!((at(5.0), at(200.0), at(400.0)), (Some(55.0), Some(90.0), Some(70.0)));
        assert_eq!((at(100.0), at(300.0), at(-100.0)), (None, None, None), "nothing was read there");
        assert_eq!(h.peak().map(|p| p.0), Some(90.0));
    }
    #[test]
    fn the_theme_is_kept_and_an_unknown_one_is_the_first() {
        let d = std::env::temp_dir().join(format!("fancurve-look-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let c = d.join("fan-curve.json");
        assert_eq!((read_theme(&c), THEMES[0].id), (0, "push"));
        for i in 0..THEMES.len() {
            write_theme(&c, i).unwrap();
            assert_eq!(read_theme(&c), i);
        }
        for t in ["{\"theme\":\"nope\"}", "{", ""] {
            std::fs::write(d.join("fan-look.json"), t).unwrap();
            assert_eq!(read_theme(&c), 0);
        }
        let _ = std::fs::remove_dir_all(&d);
    }
    #[test]
    fn a_fan_says_what_is_known_of_it() {
        let f = |pct, rpm| Fan { pct, rpm, ..Default::default() }.words();
        let w = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(f(Some(40.0), Some(900.4)), w("40%", "900 rpm"));
        assert_eq!(f(Some(40.0), None), w("40%", "no rpm reading"));
        assert_eq!(f(None, Some(0.0)), w("0", "rpm, set by the board"));
        assert_eq!(f(None, None), w("-", "no reading"));
    }
}
