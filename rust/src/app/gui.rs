//! The window: the Overview (overview.rs), all details and the Settings page (app/DESIGN.md), a process of its own that exists only while it is
//! open. Everything it shows comes from the files the fan task writes; everything it changes goes through `store`.

use super::picture;
use super::raster::Raster;
use super::scene;
use super::glance::{Glance, Reading};
use super::state::{self, Auto, Control, Log, Status};
use super::store::{self, edit, Field, Profiles, FIELDS};
use super::sys::{self, Place, Startup, Task};
use super::tray;
use crate::engine::headers::{header_errors, on_curve};
use crate::engine::{cfg_on, curve_json, Curve};
use crate::json::J;
use crate::net::T;
use crate::update::{self, State};
use crate::{fanwrite, net, obj, win};
use egui::text::{LayoutJob, TextFormat};
use egui::*;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};

#[path = "overview.rs"]
mod overview;
use crate::app::peak::Peaks;
use crate::app::tone::{self, Tone, Tones};
use overview::{Main, Show};

// ---- tokens (app/DESIGN.md) ----
#[derive(Clone, Copy, PartialEq)]
pub struct Look {
    dark: bool,
    page: Color32,
    panel: Color32,
    card: Color32,
    control: Color32,
    edge: Color32,
    text: Color32,
    dim: Color32,
    faint: Color32,
    error: Color32,
    accent: Color32,
    on_accent: Color32,
    cool: Color32,
    warm: Color32,
    hot: Color32,
    ring: Color32,
}
const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}
impl Look {
    fn new(dark: bool) -> Look {
        let a = accent(dark);
        if dark {
            Look { dark, page: hex(0x030508), panel: hex(0x0D1217), card: hex(0x0D1217), control: hex(0x1A222D), edge: hex(0x5F6B75), text: hex(0xEEF0F2), dim: hex(0xC3CCD4), faint: hex(0xA7B0B9), error: hex(0xFF99A4), accent: a, on_accent: Color32::BLACK, cool: hex(0x8AB4FF), warm: hex(0xFFA44F), hot: hex(0xFF7B72), ring: hex(0xFFE000) }
        } else {
            Look { dark, page: hex(0xF3F3F3), panel: hex(0xFBFBFB), card: hex(0xFFFFFF), control: hex(0xF3F3F3), edge: hex(0xC8C8C8), text: hex(0x1A1A1A), dim: hex(0x5C5C5C), faint: hex(0x5C5C5C), error: hex(0xC42B1C), accent: a, on_accent: Color32::WHITE, cool: hex(0x2F55C8), warm: hex(0xA04000), hot: hex(0xA82317), ring: hex(0x8A6D00) }
        }
    }
    /// the Overview is dark in every Windows theme, with a blue of its own
    fn night() -> Look {
        Look { dim: hex(0xA7B0B9), accent: hex(0x6DB8F2), on_accent: hex(0x08222F), ..Look::new(true) }
    }
    fn band(&self, b: Band) -> Color32 {
        match b {
            Band::Warm => self.warm,
            Band::Hot => self.hot,
            Band::Cool | Band::None => self.text,
        }
    }
    /// the tones on this page
    fn inks(&self) -> tone::Colours {
        tone::colours([self.faint, self.cool, self.text, self.warm, self.hot])
    }
}
/// the Windows accent: its light tone on dark, its dark tone on light
fn accent(dark: bool) -> Color32 {
    use windows_sys::Win32::System::Registry::*;
    let mut b = [0u8; 32];
    let mut n = 32u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, win::wide(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent").as_ptr(), win::wide("AccentPalette").as_ptr(), RRF_RT_REG_BINARY, std::ptr::null_mut(), b.as_mut_ptr() as _, &mut n) };
    let i = if dark { 4 } else { 16 };
    if r != 0 || std::env::var_os("FANCURVE_TEST_ACCENT").is_some() {
        return if dark { hex(0x60CDFF) } else { hex(0x005FB8) };
    }
    Color32::from_rgb(b[i], b[i + 1], b[i + 2])
}
pub fn system_dark() -> bool {
    use windows_sys::Win32::System::Registry::*;
    let (mut v, mut n) = (0u32, 4u32);
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, win::wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize").as_ptr(), win::wide("AppsUseLightTheme").as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), &mut v as *mut _ as _, &mut n) };
    r == 0 && v == 0
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum Band {
    None,
    Cool,
    Warm,
    Hot,
}
/// (key, warm, hot) of the parts made to run hotter
const HOT_PARTS: [(&str, f64, f64); 4] = [("board.vrm", 70.0, 90.0), ("board.vsocmos", 70.0, 90.0), ("gpu.gpumemory", 80.0, 95.0), ("gpu.gpuhotspot", 80.0, 95.0)];
fn band(v: f64, warm: f64, hot: f64) -> Band {
    if v >= hot {
        Band::Hot
    } else if v < warm {
        Band::Cool
    } else {
        Band::Warm
    }
}

// Segoe Fluent Icons
const G_SETTINGS: &str = "\u{E713}";
const G_BACK: &str = "\u{E72B}";
const G_ADD: &str = "\u{E710}";
const G_MINUS: &str = "\u{E738}";
const G_TRASH: &str = "\u{E74D}";
const G_FANS: &str = "\u{EC4A}";
const G_TEMPS: &str = "\u{E9CA}";
const G_WARN: &str = "\u{E7BA}";
const G_CPU: &str = "\u{E950}";
const G_GPU: &str = "\u{E7F4}";
const G_WATT: &str = "\u{E945}";
const G_HOME: &str = "\u{E80F}";
const G_PROFILES: &str = "\u{E8AB}";
const G_CURVE: &str = "\u{E9D2}";
const G_TUNE: &str = "\u{E9E9}";
const G_INFO: &str = "\u{E946}";
const G_SAVE: &str = "\u{E74E}";
const G_SYNC: &str = "\u{E895}";
const G_UNDO: &str = "\u{E7A7}";

/// a reading's card this wide has its words beside the gauge, a narrower one below it
const WIDE: f32 = 212.0;
/// a dashboard this wide has two cards side by side
const PAIR: f32 = 860.0;
/// a line of a reading's card in fewer words, for a card too narrow for all of them
fn shorter(t: &str) -> String {
    if let Some((a, _)) = t.split_once(" (idle") {
        a.into()
    } else {
        t.into()
    }
}
const SEMI: &str = "semi";
const ICONS: &str = "icons";
fn semi(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMI.into()))
}
fn icon(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(ICONS.into()))
}
fn fonts() -> FontDefinitions {
    let dir = std::env::var("WINDIR").unwrap_or(r"C:\Windows".into());
    let mut f = FontDefinitions::empty();
    let mut add = |name: &str, files: &[&str], fam: &[FontFamily]| {
        for x in files {
            if let Ok(b) = std::fs::read(Path::new(&dir).join("Fonts").join(x)) {
                f.font_data.insert(name.into(), std::sync::Arc::new(FontData::from_owned(b)));
                for k in fam {
                    f.families.entry(k.clone()).or_default().push(name.into());
                }
                return;
            }
        }
    };
    let (n, i) = (|s: &str| FontFamily::Name(s.into()), ["SegoeIcons.ttf", "segmdl2.ttf"]);
    add("semi", &["seguisb.ttf", "segoeuib.ttf", "arialbd.ttf"], &[n(SEMI)]);
    add("ui", &["segoeui.ttf", "arial.ttf"], &[FontFamily::Proportional, FontFamily::Monospace, n(SEMI)]);
    add("icons", &i, &[n(ICONS), FontFamily::Proportional, n(SEMI)]);
    f
}
fn set_look(ctx: &Context, l: &Look) {
    let l = *l;
    ctx.set_theme(if l.dark { Theme::Dark } else { Theme::Light });
    ctx.all_styles_mut(move |s| {
        s.text_styles = [(TextStyle::Heading, semi(18.0)), (TextStyle::Body, FontId::proportional(14.0)), (TextStyle::Button, FontId::proportional(14.0)), (TextStyle::Small, FontId::proportional(12.0)), (TextStyle::Monospace, FontId::proportional(13.0))].into();
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(12.0, 6.0);
        s.spacing.interact_size = vec2(32.0, 32.0);
        s.spacing.combo_width = 120.0;
        s.spacing.icon_width = 20.0;
        s.spacing.icon_spacing = 8.0;
        s.spacing.scroll.floating = true;
        // nothing moves by itself: no frames spent on it, and nothing to turn off for "Show animations" off
        s.animation_time = 0.0;
        let v = &mut s.visuals;
        *v = if l.dark { Visuals::dark() } else { Visuals::light() };
        v.override_text_color = None;
        v.panel_fill = l.page;
        v.window_fill = l.panel;
        v.extreme_bg_color = l.control;
        v.window_stroke = Stroke::new(1.0, l.edge);
        v.selection.bg_fill = l.accent.gamma_multiply(0.45);
        v.selection.stroke = Stroke::new(1.0, l.accent);
        v.hyperlink_color = l.accent;
        let r = CornerRadius::same(4);
        for (w, fill, line, text) in [
            (&mut v.widgets.noninteractive, l.card, l.edge, l.text),
            (&mut v.widgets.inactive, l.control, l.edge, l.text),
            (&mut v.widgets.hovered, l.control.lerp_to_gamma(l.text, 0.08), l.edge, l.text),
            (&mut v.widgets.active, l.control.lerp_to_gamma(l.text, 0.14), l.edge, l.text),
            (&mut v.widgets.open, l.control, l.edge, l.text),
        ] {
            w.bg_fill = fill;
            w.weak_bg_fill = fill;
            w.bg_stroke = Stroke::new(1.0, line);
            w.fg_stroke = Stroke::new(1.0, text);
            w.corner_radius = r;
            w.expansion = 0.0;
        }
        // the focus ring keyboard users follow
        v.widgets.active.bg_stroke = Stroke::new(1.0, l.accent);
    });
}

// ---- what is on screen ----
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tab {
    General,
    Profiles,
    Fans,
    Curve,
    Advanced,
    About,
}
const TABS: [(Tab, &str, &str); 6] = [
    (Tab::General, "General", G_SETTINGS),
    (Tab::Profiles, "Profiles", G_PROFILES),
    (Tab::Fans, "Fans", G_FANS),
    (Tab::Curve, "Fan curve", G_CURVE),
    (Tab::Advanced, "Advanced", G_TUNE),
    (Tab::About, "About", G_INFO),
];
enum Msg {
    Task(Task, String),
    /// true = the button, false = the look when the window opens
    Update(Result<sys::Release, String>, bool),
    /// the update program ended; Err = it never got to say how it went
    Updated(Result<(), String>),
    Driver(Result<sys::Release, String>),
    Installed(Result<String, String>),
    Cities(Result<Vec<Place>, String>),
    Located(Option<Place>, String),
}
/// the live files, read every 3 s
struct Live {
    cfg: J,
    ctl: Control,
    auto: Auto,
    status: Option<Status>,
    log: Log,
    profiles: Profiles,
    /// (estimate, caption); None = the room floor is off
    room: Option<(f64, String)>,
}
impl Live {
    fn read(p: &Path) -> Live {
        let cfg = state::read_json(p);
        let on = state::amb_on(&cfg);
        let o = state::outdoor(p, &cfg);
        let ip = store::indoor_params(&cfg);
        let f = net::f1;
        let room = on.then(|| {
            let base = if ip.2 {
                format!("your fixed room temp {} °C (roomTempFixed), the outdoor temp not used", f(ip.0))
            } else {
                match &o {
                    None => format!("your room temp {} °C, no fresh outdoor temp", f(ip.0)),
                    Some(x) if x.0 + ip.1 <= ip.0 => format!("outdoor + {} °C (no heating), under your AC temp {} °C", f(ip.1), f(ip.0)),
                    _ => format!("your AC temp {} °C (outdoor + {} °C would be warmer)", f(ip.0), f(ip.1)),
                }
            };
            let tail = match &o {
                Some(x) => format!(" (outdoor {} °C, {}, updated {})", f(x.0), x.1, x.2),
                None if Place::of(cfg.get("location")).is_none() => " (no location set: pick a city in Tuning, Location)".into(),
                None => String::new(),
            };
            (store::indoor(ip, o.as_ref().map(|x| x.0)), format!("Room (est.) sets the fan floor: {base}{tail}"))
        });
        Live { ctl: Control::read(p), auto: Auto::read(p), status: Status::read(p), log: Log::read(p), profiles: Profiles::of(&cfg), room, cfg }
    }
    fn active(&self) -> String {
        self.auto.active(&self.profiles, &self.ctl)
    }
    fn now(&self) -> [Option<f64>; 4] {
        state::now(&self.auto, &self.log)
    }
}
type Switching = (String, bool, String, f64, f64);
type Tried = (Form, J, String, Switching);
/// everything being edited; `was` is what the file held
#[derive(Clone, PartialEq, Default)]
struct Form {
    nums: Vec<(&'static str, f64)>,
    on: Vec<(&'static str, bool)>,
    curve: Curve,
    /// the profiles with a laptop curve of their own: (name, the curve, the one in the file)
    own: Vec<(String, Curve, Curve)>,
    headers: Vec<J>,
    mode: String,
    place: Option<Place>,
}
impl Form {
    fn of(c: &J) -> Form {
        let target = c.get("mode").text().trim().eq_ignore_ascii_case("target");
        Form {
            nums: FIELDS.iter().filter(|f| f.group != store::TARGET || target).filter_map(|f| store::field_value(c, f).map(|v| (f.key, v))).collect(),
            on: store::SWITCHES.iter().map(|s| (s.0, c.get(s.0).is_null() || cfg_on(c.get(s.0)))).collect(),
            curve: store::curve_of(c),
            own: {
                let set = Profiles::of(c);
                set.list.iter().filter_map(|e| set.prof(&e.name).laptop.curve.map(|v| (e.name.clone(), v.clone(), v))).collect()
            },
            headers: c.get("headers").items().into_iter().filter(|h| h.is_obj()).cloned().collect(),
            mode: if c.get("locationMode").text().eq_ignore_ascii_case("manual") { "manual".into() } else { "auto".into() },
            place: Place::of(c.get("location")),
        }
    }
    fn num(&self, k: &str) -> f64 {
        self.nums.iter().find(|x| x.0 == k).map(|x| x.1).or(FIELDS.iter().find(|f| f.key == k).and_then(|f| f.def)).unwrap_or(0.0)
    }
    fn has_own(&self, prof: &str) -> bool {
        self.own.iter().any(|x| x.0.eq_ignore_ascii_case(prof))
    }
    /// the curve this profile runs: its own one, else the base curve
    fn curve_of(&self, prof: &str) -> &Curve {
        self.own.iter().find(|x| x.0.eq_ignore_ascii_case(prof)).map_or(&self.curve, |x| &x.1)
    }
    fn set_curve(&mut self, prof: &str, c: Curve) {
        match self.own.iter_mut().find(|x| x.0.eq_ignore_ascii_case(prof)) {
            Some(x) => x.1 = c,
            None => self.curve = c,
        }
    }
    /// what is wrong with a profile's own curve. A point that was in the file may lie outside the ranges of the boxes: the
    /// fan task takes it, so it does not block a save
    fn own_errors(&self, prof: &str) -> Vec<(usize, String)> {
        let Some((_, c, was)) = self.own.iter().find(|x| x.0.eq_ignore_ascii_case(prof)).filter(|x| x.1 != x.2) else { return vec![] };
        store::curve_errors(c, 500.0, 10000.0).into_iter().filter(|e| e.0 == 0 || e.1.contains(" must ") || !was.contains(&c[e.0 - 1])).collect()
    }
    /// the slowest and the fastest speed; typed one after the other they can be the wrong way round for a while
    fn span(&self) -> (f64, f64) {
        let (a, b) = (self.num("minRpm"), self.num("maxRpm"));
        (a.min(b), a.max(b))
    }
    fn errors(&self) -> Vec<(usize, String)> {
        let (a, b) = (self.num("minRpm"), self.num("maxRpm"));
        let mut e = store::curve_errors(&self.curve, a, b);
        if a > b {
            e.push((0, format!("Min fan {} rpm is above max fan {} rpm", net::g(a), net::g(b))));
        }
        e.extend(self.own.iter().flat_map(|o| self.own_errors(&o.0).into_iter().map(|x| (97, format!("{}: {}", o.0, x.1)))));
        e.extend(header_errors(&J::Arr(self.headers.clone())).into_iter().map(|x| (99, x)));
        let (a, b) = self.limits();
        e.extend(store::limits_error(a, b).map(|x| (98, x)));
        e
    }
    /// warm from, hot from, in °C (standard: owner 2026-12-25, "Bellow 60 is cool, 60-75 is warm, 75+ = hot")
    fn limits(&self) -> (f64, f64) {
        (self.num("tempWarmC"), self.num("tempHotC"))
    }
    /// only what was changed here; `on` = the file as it is now
    fn edits(&self, was: &Form, on: &J) -> Vec<store::Edit> {
        let mut e = vec![];
        for (k, v) in &self.nums {
            if was.nums.iter().find(|x| x.0 == *k).map(|x| x.1) != Some(*v) {
                e.push(edit(k, *v));
            }
        }
        for (k, v) in &self.on {
            if !was.on.contains(&(k, *v)) {
                e.push(edit(k, *v));
            }
        }
        if self.curve != was.curve {
            e.push(edit("curve", curve_json(&self.curve)));
        }
        e.extend(self.own.iter().filter(|o| o.1 != o.2).filter_map(|o| store::lap_curve_edit(on, &o.0, &o.1)));
        if self.headers != was.headers {
            e.push(edit("headers", store::patch_headers(on.get("headers"), &was.headers, &self.headers)));
        }
        if self.mode != was.mode {
            e.push(edit("locationMode", self.mode.as_str()));
        }
        if self.place != was.place {
            if let Some(p) = &self.place {
                e.push(edit("location", p.json()));
                if self.mode == "manual" {
                    e.push(edit("manualLocation", p.json()));
                }
            }
        }
        e
    }
}

pub struct App {
    cfg: PathBuf,
    live_cfg: bool,
    headless: bool,
    startup: Startup,
    look: Look,
    follow_theme: bool,
    live: Live,
    read_at: u64,
    /// when Windows was first asked about the fan task; 0: not yet
    asked_at: u64,
    task: Task,
    /// what the fan task said about a laptop nobody tried yet: it stands on while the task starts again
    drive: Option<state::Drive>,
    busy: bool,
    jobs: Vec<Receiver<Msg>>,
    pub open: bool,
    pub tab: Tab,
    form: Form,
    was: Form,
    load_error: String,
    /// boxes with text that is no number: Save stays off
    /// boxes that hold no number, with the page they are on
    bad: Vec<(Id, Option<Tab>)>,
    /// the boxes of this frame and the page drawn (None = the dashboard)
    drawn: Vec<Id>,
    page: Option<Tab>,
    /// a box or a list was open when this frame began: Escape is for it
    held: bool,
    /// what the last failed save tried
    failed: Option<Tried>,
    status: String,
    header: usize,
    // "Keep CPU under": (profile, value, save when)
    target: Option<(String, f64, u64)>,
    target_note: String,
    // Settings > Profiles
    edit_name: String,
    edit_body: J,
    body_was: J,
    edit_note: String,
    new_name: String,
    games: String,
    sw: (String, bool, String, f64, f64),
    /// the switching settings as the file has them
    sw_was: (String, (String, bool, String, f64, f64)),
    preset_name: String,
    preset_note: String,
    // location
    city: String,
    cities: Vec<Place>,
    city_pick: usize,
    loc_note: String,
    lat: String,
    lon: String,
    // driver, update
    driver_latest: Option<sys::Ver>,
    driver_note: String,
    driver_asked: bool,
    update_note: String,
    update_new: bool,
    update_asked: bool,
    /// how far the update program is, as it says itself
    updater: State,
    updater_at: u64,
    /// "now" or "back": this window started it and waits for its end
    updating: &'static str,
    drag: Option<usize>,
    /// whose curve the chart and the boxes of Settings held in the last frame ("" = the base curve)
    drag_of: String,
    points_of: String,
    /// the curve picked in Settings; None = the one that runs
    curve_pick: Option<String>,
    /// which of two cards side by side is being drawn, and the height each needs
    pair: std::cell::Cell<Option<usize>>,
    pair_h: std::cell::Cell<[f32; 2]>,
    /// the width of the two number boxes of a curve point: less in the narrowest window
    point_w: std::cell::Cell<f32>,
    /// a ThinkPad's readings while no fan task reports them
    glance: Glance,
    /// the Overview and its live pictures
    show: Show,
    tones: Tones,
    peaks: Peaks,
}

fn t1(v: f64) -> String {
    format!("{} °C", net::f1(v))
}
/// every temperature written in a text: where it stands with its unit, what it is of, its value; a difference
/// ("+ 4.0 °C", "rise 2.0C", "3 °C higher", "2 C over target") is none
fn temps_in(s: &str) -> Vec<(std::ops::Range<usize>, String, f64)> {
    let num = |s: &str| s.char_indices().find(|(i, c)| !(c.is_ascii_digit() || (*c == '.' && s[i + 1..].starts_with(|c: char| c.is_ascii_digit())))).map(|x| x.0).unwrap_or(s.len());
    let unit = |s: &str| {
        let t = s.strip_prefix(' ').unwrap_or(s);
        let u = t.strip_prefix("°C").or(t.strip_prefix('C').filter(|x| !x.starts_with(|c: char| c.is_alphanumeric())))?;
        Some(s.len() - u.len())
    };
    let (mut v, mut i) = (vec![], 0);
    while let Some(d) = s[i..].find(|c: char| c.is_ascii_digit()).map(|d| i + d) {
        let e = d + num(&s[d..]);
        i = e;
        let mut pre = &s[..d];
        if pre.ends_with(|c: char| c.is_alphanumeric() || c == '.') {
            continue;
        }
        let neg = pre.strip_suffix('-').filter(|x| !x.ends_with(|c: char| c.is_alphanumeric()));
        pre = neg.unwrap_or(pre);
        let low = pre.to_lowercase();
        let end = if let Some(u) = unit(&s[e..]) {
            e + u
        } else if ["cpu=", "gpu=", "avg=", "outdoor=", "room="].iter().any(|k| low.ends_with(k)) || s[e..].strip_prefix(" to ").or(s[e..].strip_prefix(" -> ")).is_some_and(|x| num(x) > 0 && unit(&x[num(x)..]).is_some()) {
            e
        } else {
            continue;
        };
        let word = low.trim_end();
        const BEFORE: [&str; 6] = ["+", "rise", "rise >=", "within", "margin", "back under target ("];
        const AFTER: [&str; 9] = [" over", " under", " higher", " lower", " hotter", " cooler", " here", " of the last step", " unheated"];
        // "hysteresis 25 C is outside 0 to 20 C": all of it
        let hyst = low.rfind("hysteresis").is_some_and(|at| {
            let t = low[at + 10..].trim_start();
            t.is_empty() || (t.starts_with(|c: char| c.is_ascii_digit()) && !t.contains(','))
        });
        if hyst || BEFORE.iter().any(|b| word.ends_with(b)) || AFTER.iter().any(|a| s[end..].starts_with(a)) {
            continue;
        }
        let Ok(x) = s[d..e].parse::<f64>() else { continue };
        // the log's average is of the hotter one, whatever stands before it
        // "(cpu+board 67.1 C)": the keys themselves, joined
        let key = word.rsplit([' ', '(']).next().unwrap_or("");
        let keys = key.split('+').all(|k| ["cpu", "gpu", "board"].contains(&k.split('.').next().unwrap_or("")) && k.chars().all(|c| c.is_alphanumeric() || c == '.'));
        let of = if keys { key } else if low.ends_with("avg=") { "cpu" } else { [("cpu", "cpu"), ("gpu", "gpu"), ("board", "board"), ("room", "room"), ("door", "room")].iter().filter_map(|k| low.rfind(k.0).map(|at| (at, k.1))).max().map(|x| x.1).unwrap_or("cpu") };
        v.push((pre.len()..end, of.to_string(), if neg.is_some() { -x } else { x }));
    }
    v
}
fn role_word(r: &str) -> String {
    match r {
        "radiator" => "Radiator".into(),
        "case" => "Case fans".into(),
        "pump" => "Pump".into(),
        "empty" => "Empty".into(),
        "ignore" => "Ignored".into(),
        "" => "Header".into(),
        r => r.into(),
    }
}
/// a temp's usual name; never a raw key
fn temp_name(key: &str, name: &str) -> String {
    match key {
        "cpu" => "CPU (fan source)".into(),
        "gpu" => "GPU (fan source)".into(),
        "board" => "Board".into(),
        "cpu.coretctltdie" => "CPU Tctl/Tdie".into(),
        "cpu.cpupackage" => "CPU package".into(),
        "cpu.coremax" => "Hottest core".into(),
        "gpu.gpucore" => "GPU core".into(),
        "gpu.gpuhotspot" => "GPU hot spot".into(),
        "gpu.gpumemoryjunction" => "GPU memory junction".into(),
        "board.system" => "System (board)".into(),
        "board.cpu" => "CPU (board)".into(),
        "board.pciex16" => "PCIe x16".into(),
        "board.vrmmos" => "VRM MOS".into(),
        "board.vsocmos" => "VSoC MOS".into(),
        k => {
            let n = name.strip_prefix("Board ").unwrap_or(name);
            let n = n.replace(" (Tdie)", "");
            // "AMD Ryzen 7 CCD1": the part after the chip's own name
            let n = if k.starts_with("cpu.ccd") { n.rsplit(' ').next().unwrap_or("").into() } else { n };
            if n.is_empty() || n == k {
                k.split('.').nth(1).unwrap_or(k).to_uppercase()
            } else {
                n
            }
        }
    }
}
/// the arc gauge (CP-31): a 270 degree track and the value arc over it
fn dial(p: &egui::Painter, ctr: Pos2, frac: f64, track: Color32, col: Color32) {
    let arc = |f: f64, col: Color32| {
        let n = 48;
        let pts: Vec<Pos2> = (0..=n).map(|i| {
            let a = (135.0 + 270.0 * f * i as f64 / n as f64).to_radians() as f32;
            ctr + vec2(a.cos(), a.sin()) * 33.0
        }).collect();
        p.add(Shape::line(pts, Stroke::new(6.0, col)));
    };
    arc(1.0, track);
    if frac > 0.0 {
        arc(frac.clamp(0.02, 1.0), col);
    }
}
fn job(parts: &[(&str, FontId, Color32)]) -> LayoutJob {
    let mut j = LayoutJob::default();
    for (t, f, c) in parts {
        j.append(t, 0.0, TextFormat { font_id: f.clone(), color: *c, valign: Align::BOTTOM, ..Default::default() });
    }
    j
}
/// the values of a line in their colours, names, labels and commas keep theirs.
/// Only the colours change: the line is laid out, cut and read aloud as before
fn light(mut j: LayoutJob, values: &[(&str, Color32)]) -> LayoutJob {
    let parts = tone::parts(&j.text, Color32::PLACEHOLDER, values);
    let mut v = vec![];
    for s in &j.sections {
        for (r, c) in &parts {
            let (a, b) = (r.start.max(s.byte_range.start.0), r.end.min(s.byte_range.end.0));
            if a < b {
                let mut x = s.clone();
                (x.byte_range.start.0, x.byte_range.end.0) = (a, b);
                if a > s.byte_range.start.0 {
                    x.leading_space = 0.0;
                }
                if *c != Color32::PLACEHOLDER {
                    x.format.color = *c;
                }
                v.push(x);
            }
        }
    }
    j.sections = v;
    j
}
/// what of the line under a card's name is the value itself: its first word, and a percent. A limit named there stays plain
fn cue_values(cue: &str) -> Vec<&str> {
    if cue == "Over the set max" {
        return vec![cue];
    }
    let first = cue.split([',', ' ']).next().unwrap_or("");
    let mut v = if ["Cool", "Normal", "Warm", "Hot", "Low", "Mid", "High", "Stands", "Max", "Light", "Busy", "Heavy", "No"].contains(&first) { vec![first] } else { vec![] };
    if first == "No" {
        return vec![cue];
    }
    // the percent of a fan; what it idles at, behind it, is a setting
    if cue.contains("% of max") {
        v.extend(tone::numbers(cue).first());
    }
    v
}
/// a text box for a screen reader: its name and what it holds
fn box_info(on: bool, text: &str, name: &str) -> WidgetInfo {
    WidgetInfo { label: Some(name.into()), ..WidgetInfo::text_edit(on, text, text, "") }
}
/// "Min fan (rpm)" = ("Min fan", "rpm")
fn split_unit(name: &str) -> (&str, &str) {
    name.strip_suffix(')').and_then(|n| n.rsplit_once(" (")).unwrap_or((name, ""))
}
/// the width of every control at the right of a setting
const CTL: f32 = 176.0;
/// a group of settings: a heading, what it is about, its rows
fn group<R>(l: &Look, ui: &mut Ui, title: &str, desc: impl Into<WidgetText>, f: impl FnOnce(&mut Ui) -> R) -> R {
    let r = Frame::NONE.fill(l.card).corner_radius(8).inner_margin(Margin::symmetric(16, 14)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(title).font(semi(16.0)).color(l.text));
        let d: WidgetText = desc.into();
        if !d.is_empty() {
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.add(Label::new(d).wrap());
            });
        }
        ui.add_space(4.0);
        f(ui)
    });
    ui.add_space(8.0);
    r.inner
}
/// one setting: its name and what it does at the left, its control at the right; under each other where it is narrow
fn line<R>(l: &Look, ui: &mut Ui, label: &str, desc: impl Into<WidgetText>, f: impl FnOnce(&mut Ui) -> R) -> R {
    let full = ui.available_width();
    let side = full >= 400.0;
    let w = if side { full - CTL - 24.0 } else { full };
    let d: WidgetText = desc.into();
    let a = WidgetText::from(RichText::new(label).color(l.text)).into_galley(ui, Some(TextWrapMode::Wrap), w, TextStyle::Body);
    let b = (!d.is_empty()).then(|| d.into_galley(ui, Some(TextWrapMode::Wrap), w, TextStyle::Small));
    let text = a.size().y + b.as_ref().map_or(0.0, |b| b.size().y + 2.0);
    let h = if side { (text + 6.0).max(36.0) } else { text };
    let words = |ui: &mut Ui| {
        let (r, resp) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
        let say = format!("{label}{}", b.as_ref().map(|b| format!(". {}", b.text())).unwrap_or_default());
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, &say));
        let y = r.center().y - text / 2.0;
        let ay = a.size().y;
        ui.painter().galley(pos2(r.left(), y), a, l.text);
        if let Some(b) = b {
            ui.painter().galley(pos2(r.left(), y + ay + 2.0), b, l.dim);
        }
    };
    if side {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            words(ui);
            ui.add_space(24.0);
            ui.allocate_ui_with_layout(vec2(CTL, h), Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                f(ui)
            })
            .inner
        })
        .inner
    } else {
        words(ui);
        let r = ui.horizontal(f).inner;
        ui.add_space(4.0);
        r
    }
}
/// a setting that is on or off
fn toggle_line(l: &Look, ui: &mut Ui, label: &str, desc: impl Into<WidgetText>, v: &mut bool, enabled: bool) -> bool {
    let side = ui.available_width() >= 400.0;
    line(l, ui, label, desc, |ui| {
        if side {
            ui.add_space(CTL - 44.0);
        }
        let (r, resp) = ui.allocate_exact_size(vec2(44.0, 24.0), if enabled { Sense::click() } else { Sense::hover() });
        if resp.clicked() {
            *v = !*v;
        }
        let dim = |c: Color32| if enabled { c } else { c.gamma_multiply(0.4) };
        let (p, b) = (ui.painter(), r.shrink(2.0));
        if *v {
            p.rect_filled(b, 10.0, dim(l.accent));
        } else {
            p.rect(b, 10.0, if resp.hovered() { l.control } else { Color32::TRANSPARENT }, Stroke::new(1.0, dim(l.faint)), StrokeKind::Inside);
        }
        p.circle_filled(pos2(if *v { b.right() - 10.0 } else { b.left() + 10.0 }, b.center().y), 6.0, dim(if *v { l.on_accent } else { l.faint }));
        if resp.has_focus() {
            p.rect_stroke(r, 12.0, Stroke::new(1.0, l.text), StrokeKind::Inside);
        }
        let on = *v;
        resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, enabled, on, label));
        resp.clicked()
    })
}
fn glyph_text(g: &str, t: &str, c: Color32, size: f32) -> LayoutJob {
    let mut j = LayoutJob::default();
    j.append(g, 0.0, TextFormat { font_id: icon(size + 1.0), color: c, valign: Align::Center, ..Default::default() });
    if !t.is_empty() {
        j.append(t, 8.0, TextFormat { font_id: FontId::proportional(size), color: c, valign: Align::Center, ..Default::default() });
    }
    j
}
struct Plot<'a> {
    pts: &'a Curve,
    /// what the temperature axis is of
    of: Vec<String>,
    /// value axis
    lo: f64,
    hi: f64,
    ticks: Vec<f64>,
    unit: &'a str,
    x_title: String,
    now: Option<f64>,
    /// `now` is an average, not the reading the cards show
    avg: bool,
    /// which chart it is, for the colour memory
    place: String,
    /// the value set, with its label and colour
    set: Option<(f64, String, Color32)>,
    /// the curve's own value now, when it is not the one set
    curve_now: Option<(f64, String, Color32)>,
    /// what really runs, with its label, when that is not the curve drawn
    run: Option<(Curve, String)>,
    edit: bool,
    height: f32,
}

/// what a profile and learning make of a curve before the fan runs it (the engine's update_laptop_curve)
struct Run {
    shift: f64,
    off: f64,
    trim: f64,
    min: f64,
    max: f64,
}
impl Run {
    fn at(&self, pts: &Curve, t: f64) -> f64 {
        (on_curve(pts, t - self.shift) + self.off + self.trim).clamp(self.min, self.max)
    }
}
/// the scale of the rpm curve: from, to, the step of its lines. The speed the fan really has is always on it
fn rpm_axis(lo: f64, hi: f64, rpm: Option<f64>) -> (f64, f64, f64) {
    let a = (lo.min(rpm.unwrap_or(lo)) / 500.0).floor() * 500.0;
    let n = ((hi.max(rpm.unwrap_or(hi)) / 500.0).ceil() * 500.0 - a) / 500.0;
    let st = if n > 8.0 { 1000.0 } else { 500.0 };
    (a, a + (n * 500.0 / st).ceil() * st, st)
}
impl App {
    fn new(cfg: PathBuf, startup: Startup, headless: bool, dark: Option<bool>) -> App {
        let live = Live::read(&cfg);
        let mut a = App {
            live_cfg: sys::is_live(&cfg),
            headless,
            startup,
            look: Look::new(dark.unwrap_or_else(system_dark)),
            follow_theme: dark.is_none(),
            live,
            read_at: win::awake_ms(),
            asked_at: 0,
            task: Task { state: "Unknown".into(), detail: "not read yet".into() },
            busy: false,
            jobs: vec![],
            open: false,
            tab: Tab::General,
            form: Form::default(),
            was: Form::default(),
            drive: None,
            load_error: String::new(),
            bad: vec![],
            drawn: vec![],
            page: None,
            held: false,
            failed: None,
            status: String::new(),
            header: 0,
            target: None,
            target_note: String::new(),
            edit_name: String::new(),
            edit_body: J::Null,
            body_was: J::Null,
            edit_note: String::new(),
            new_name: String::new(),
            games: String::new(),
            sw: Default::default(),
            sw_was: Default::default(),
            preset_name: String::new(),
            preset_note: String::new(),
            city: String::new(),
            cities: vec![],
            city_pick: 0,
            loc_note: String::new(),
            lat: String::new(),
            lon: String::new(),
            driver_latest: None,
            driver_note: String::new(),
            driver_asked: false,
            update_note: String::new(),
            update_new: false,
            update_asked: false,
            updater: State::read(&update::folder()),
            updater_at: 0,
            updating: "",
            drag: None, drag_of: String::new(), points_of: String::new(), curve_pick: None, pair: Default::default(), pair_h: Default::default(), point_w: std::cell::Cell::new(116.0),
            glance: Glance::default(),
            show: Show::new(&cfg),
            tones: Default::default(),
            peaks: Peaks::new(&cfg),
            cfg,
        };
        a.load();
        a.remember();
        a
    }
    /// the form from the file; unsaved edits are gone
    fn load(&mut self) {
        match store::load(&self.cfg) {
            Ok(c) => {
                self.load_error.clear();
                self.form = Form::of(&c);
            }
            Err(e) => {
                self.load_error = format!("fan-curve.json cannot be read: {e}. Nothing is saved over it.");
                self.form = Form::of(&self.live.cfg);
            }
        }
        self.was = self.form.clone();
        self.bad.clear();
        self.live = Live::read(&self.cfg);
        self.header = self.form.headers.iter().position(|h| h.get("role").text() == "radiator").or(self.form.headers.iter().position(|h| h.get("role").text() == "case")).unwrap_or(0).min(self.form.headers.len().saturating_sub(1));
        if let Some(p) = &self.form.place {
            self.lat = net::g(p.lat);
            self.lon = net::g(p.lon);
        }
        self.load_switching();
        let n = self.live.active();
        self.pick_edit(&n);
    }
    /// what was typed into the boxes is gone: another fan, profile or curve stands in them now
    fn fresh_boxes(&mut self, ctx: &Context) {
        ctx.data_mut(|d| d.clear());
        self.bad.clear();
    }
    /// the switching and the profile being edited follow the file; what was changed here and not saved stays
    fn follow(&mut self) {
        let (games, sw, was) = (self.games.clone(), self.sw.clone(), self.sw_was.clone());
        self.load_switching();
        let there = |n: &str| self.live.profiles.find(n).is_some();
        if games != was.0 {
            self.games = games;
        }
        // a name of a profile that is gone is no choice any more
        if sw.0 != was.1 .0 && there(&sw.0) {
            self.sw.0 = sw.0;
        }
        if sw.1 != was.1 .1 {
            self.sw.1 = sw.1;
        }
        if sw.2 != was.1 .2 && there(&sw.2) {
            self.sw.2 = sw.2;
        }
        if sw.3 != was.1 .3 {
            self.sw.3 = sw.3;
        }
        if sw.4 != was.1 .4 {
            self.sw.4 = sw.4;
        }
        match self.live.profiles.find(&self.edit_name).map(|e| e.body.clone()) {
            Some(b) if b != self.body_was => {
                let now = store::patch(&b, &self.body_was, &self.edit_body);
                let n = self.edit_name.clone();
                self.pick_edit(&n);
                self.edit_body = now;
            }
            None if self.edit_body == self.body_was => {
                let n = self.live.profiles.default.clone();
                self.pick_edit(&n);
            }
            _ => {}
        }
    }
    fn load_switching(&mut self) {
        let c = &self.live.cfg;
        let r = c.get("autoProfile").get("rules").items().first().cloned().cloned();
        let games = r.as_ref().map(|r| r.get("processes").items().iter().map(|p| p.text()).collect::<Vec<_>>()).unwrap_or(crate::engine::profile::GAMES.iter().map(|s| s.to_string()).collect());
        self.games = games.join(", ");
        let p = &self.live.profiles;
        // a name the file has and no profile goes by is shown as it is: picking another one is a change then
        let ap = r.as_ref().map(|r| r.get("profile").text()).map(|n| p.find(&n).map(|e| e.name.clone()).unwrap_or(n)).unwrap_or("Game".into());
        self.sw = (p.default.clone(), p.auto_on, ap, r.as_ref().map(|r| r.get("gpuLoadPct").num().unwrap_or(0.0)).unwrap_or(85.0), c.get("autoProfile").get("holdSec").num().unwrap_or(60.0));
        self.sw_was = (self.games.clone(), self.sw.clone());
    }
    fn pick_edit(&mut self, n: &str) {
        if let Some(e) = self.live.profiles.find(n) {
            self.edit_name = e.name.clone();
            self.edit_body = e.body.clone();
            self.body_was = e.body.clone();
            self.edit_note = if !e.built_in { "Your own profile.".into() } else if e.edited { "Built in, with your edits.".into() } else { "Built in, no edits to reset.".into() };
        }
    }
    fn job(&mut self, ctx: &Context, f: impl FnOnce() -> Msg + Send + 'static) {
        if self.headless {
            return;
        }
        let (tx, rx) = channel();
        let c = ctx.clone();
        let _ = std::thread::Builder::new().stack_size(512 << 10).spawn(move || {
            let _ = tx.send(f());
            c.request_repaint();
        });
        self.jobs.push(rx);
    }
    fn act(&mut self, ctx: &Context, say: &str, f: fn() -> Task) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.status = say.into();
        self.job(ctx, move || {
            let t = f();
            let d = t.detail.clone();
            Msg::Task(t, d)
        });
    }
    fn messages(&mut self) {
        let mut got = vec![];
        self.jobs.retain(|r| match r.try_recv() {
            Ok(m) => {
                got.push(m);
                false
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => true,
            Err(_) => false,
        });
        for m in got {
            match m {
                Msg::Task(t, d) => {
                    // the 3 s state read says "poll"; an action says how it went
                    if d != "poll" {
                        self.busy = false;
                        self.status = d;
                    }
                    if d_is_poll(&t) && self.busy {
                        continue;
                    }
                    self.task = t;
                }
                // nothing to say about a look nobody asked for, but a new version
                Msg::Update(r, false) if r.as_ref().map_or(true, |r| Some(r.ver) <= sys::ver(sys::VERSION)) => {}
                Msg::Update(r, by_hand) => {
                    (self.update_note, self.update_new) = match r {
                        Ok(r) if Some(r.ver) > sys::ver(sys::VERSION) => (format!("Version {} is out (this is {}).", sys::ver_text(r.ver), sys::VERSION), true),
                        Ok(r) if Some(r.ver) < sys::ver(sys::VERSION) => (format!("This version, {}, is newer than the latest release.", sys::VERSION), false),
                        Ok(r) => (format!("Up to date: the latest release is {}.", sys::ver_text(r.ver)), false),
                        Err(e) => (format!("Update check failed: {e}"), false),
                    };
                    if !by_hand {
                        self.status = format!("{} Settings, About installs it.", self.update_note);
                    }
                }
                Msg::Updated(r) => {
                    self.updating = "";
                    self.updater = State::read(&update::folder());
                    // how it went is in the state; this is what never got that far
                    self.update_note = r.err().unwrap_or_default();
                    self.update_new &= self.updater.result != "none";
                }
                Msg::Driver(r) => match r {
                    Ok(r) => self.driver_latest = Some(r.ver),
                    Err(e) => self.driver_note = format!("The latest driver version is not known: {e}"),
                },
                Msg::Installed(r) => {
                    self.busy = false;
                    self.driver_note = r.unwrap_or_else(|e| e);
                }
                Msg::Cities(r) => match r {
                    Ok(v) => {
                        self.loc_note = if v.is_empty() { "No city found.".into() } else { format!("{} found: pick one, then Use.", v.len()) };
                        self.cities = v;
                        self.city_pick = 0;
                    }
                    Err(e) => self.loc_note = format!("Search failed: {e}"),
                },
                Msg::Located(p, w) => {
                    self.loc_note = w;
                    if p.is_some() {
                        self.form.place = p;
                    }
                }
            }
        }
    }
    /// Does the fan task run? Until Windows has answered, fresh readings say so: a window that has just opened
    /// must not call a running fan control off. None: nobody knows yet
    pub(super) fn fans_on(&self) -> Option<bool> {
        if self.task.state != "Unknown" {
            return Some(self.task.running());
        }
        // a fan task that has just stopped leaves readings that still look fresh; its log says so
        let live = self.live.status.as_ref().map_or(state::reported(&self.live.auto, &self.live.log), |s| s.fresh());
        (live && self.live.log.state != "exit").then_some(true)
    }
    fn ask_task(&mut self, ctx: &Context) {
        self.job(ctx, || Msg::Task(sys::query(), "poll".into()));
    }
    fn refresh(&mut self, ctx: &Context) {
        let now = win::awake_ms();
        // the switch must not wait for the next reading: Windows is asked as the window opens
        if self.asked_at == 0 {
            self.asked_at = now.max(1);
            self.ask_task(ctx);
        }
        let quick = !self.updating.is_empty() || self.updater.busy();
        if now >= self.updater_at + if quick { 300 } else { 3000 } {
            self.updater_at = now;
            self.updater = State::read(&update::folder());
        }
        if quick {
            ctx.request_repaint_after(std::time::Duration::from_millis(300));
        }
        if now >= self.read_at + 3000 || now < self.read_at {
            self.read_at = now;
            self.live = Live::read(&self.cfg);
            if !self.headless && !state::reported(&self.live.auto, &self.live.log) {
                self.glance.ask();
            }
            // the file changed elsewhere (the fan task, an editor): taken over unless something is being edited here
            if self.load_error.is_empty() {
                if let Ok(c) = store::load(&self.cfg) {
                    let f = Form::of(&c);
                    if self.form == self.was && f != self.was {
                        self.form = f;
                        self.was = self.form.clone();
                        self.header = self.header.min(self.form.headers.len().saturating_sub(1));
                    }
                    self.follow();
                }
            }
            if self.jobs.len() < 8 {
                self.ask_task(ctx);
            }
            if self.follow_theme && system_dark() != self.look.dark {
                self.look = Look::new(!self.look.dark);
            }
            self.show.still = super::visible::still();
            self.remember();
        }
        let mut left = (self.read_at + 3000).saturating_sub(now).max(50);
        // the first answer about the fan task can come while the window is not on screen yet, and that call to paint is lost
        if self.task.state == "Unknown" && now < self.asked_at + 3000 {
            left = left.min(100);
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(left));
    }

    // ---- small parts ----
    /// a text in which every temperature has the colour of its band (owner 2026-12-25)
    fn tint(&self, s: &str, c: Color32, size: f32) -> LayoutJob {
        self.tint_of(&[], s, c, size)
    }
    /// the same for a text about one fan or box: every temperature in it is of these sources
    fn tint_of(&self, keys: &[String], s: &str, c: Color32, size: f32) -> LayoutJob {
        let (mut j, mut at) = (LayoutJob::default(), 0);
        let mut add = |t: &str, c: Color32| {
            if !t.is_empty() {
                j.append(t, 0.0, TextFormat { font_id: FontId::proportional(size), color: c, ..Default::default() });
            }
        };
        for (r, of, v) in temps_in(s) {
            add(&s[at..r.start], c);
            let b = if keys.is_empty() { self.hottest(&of.split('+').map(String::from).collect::<Vec<_>>(), v) } else { self.hottest(keys, v) };
            add(&s[r.clone()], if matches!(b, Band::None | Band::Cool) { c } else { self.look.band(b) });
            at = r.end;
        }
        add(&s[at..], c);
        j
    }
    /// a sentence about what is read now: its temperatures have the colour of the reading, not that of a temperature alone
    fn tint_read(&self, place: &str, keys: &[String], s: &str, c: Color32, size: f32) -> LayoutJob {
        let (mut j, mut at) = (LayoutJob::default(), 0);
        let mut add = |t: &str, c: Color32| {
            if !t.is_empty() {
                j.append(t, 0.0, TextFormat { font_id: FontId::proportional(size), color: c, ..Default::default() });
            }
        };
        for (i, (r, _, v)) in temps_in(s).into_iter().enumerate() {
            add(&s[at..r.start], c);
            let (tone, ink) = self.temp_ink(&format!("{place} {i}"), &self.hot_key(keys), Some(v), 1, self.look.inks());
            add(&s[r.clone()], ink);
            at = r.end;
            // the word that says the same takes its colour too
            let word = s[at..].strip_prefix(", ").map(|w| w.split(|c: char| !c.is_alphabetic()).next().unwrap_or(""));
            if let Some(w) = word.filter(|w| *w == tone.word()) {
                add(", ", c);
                add(w, ink);
                at += 2 + w.len();
            }
        }
        add(&s[at..], c);
        j
    }
    fn dim(&self, s: impl Into<String>) -> LayoutJob {
        self.tint(&s.into(), self.look.dim, 13.0)
    }
    fn small(&self, s: impl Into<String>) -> LayoutJob {
        self.tint(&s.into(), self.look.dim, 12.0)
    }
    /// what the temperature in a number box is of; None = the box holds no temperature (a difference is none)
    fn box_of(&self, key: &str) -> Option<Vec<String>> {
        let of = |k: &str| Some(vec![k.to_string()]);
        match key.strip_prefix('p').unwrap_or(key) {
            "target" | "cpuTargetC" | "boostMinTempC" | "cpuWatch.tempC" | "tempWarmC" | "tempHotC" => of("cpu"),
            "gpuTargetC" => of("gpu"),
            "boardTargetC" => of("board"),
            "roomTempC" | "ambientBaseC" => of("room"),
            k if k.strip_prefix("ct").is_some_and(|n| n.parse::<usize>().is_ok()) => of("cpu"),
            k => {
                let (h, n) = k.strip_prefix('h')?.split_once('t')?;
                n.parse::<usize>().ok()?;
                let src = self.form.headers.get(h.parse::<usize>().ok()?)?.get("source").items().iter().map(|s| s.text()).collect::<Vec<_>>();
                Some(if src.is_empty() { vec!["cpu".into(), "gpu".into()] } else { src })
            }
        }
    }
    fn button(&self, ui: &mut Ui, g: &str, t: &str, on: bool) -> Response {
        let c = if on { self.look.text } else { self.look.faint.gamma_multiply(0.6) };
        let r = ui.add_enabled(on, Button::new(glyph_text(g, t, c, 14.0)));
        r.widget_info(|| WidgetInfo::labeled(Role::Button, on, t));
        r
    }
    fn card(&self, ui: &mut Ui, g: &str, title: &str, f: impl FnOnce(&mut Ui)) {
        Frame::NONE.fill(self.look.card).corner_radius(8).inner_margin(Margin::symmetric(16, 14)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(g).font(icon(16.0)).color(self.look.text));
                ui.label(RichText::new(title).font(semi(18.0)).color(self.look.text));
            });
            ui.add_space(2.0);
            f(ui);
        });
        ui.add_space(12.0);
    }
    /// a number with - and +: typed, stepped with the arrow and page keys; red while the text is no number
    #[allow(clippy::too_many_arguments)]
    fn number(&mut self, ui: &mut Ui, key: &str, name: &str, v: &mut f64, lo: f64, hi: f64, step: f64, enabled: bool) -> bool {
        let id = ui.make_persistent_id(("num", key));
        let was = *v;
        let mut text = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| net::g(*v));
        let bad = is_bad(&self.bad, id);
        self.drawn.push(id);
        // a box that is off cannot be put right
        if !enabled && bad {
            self.bad.retain(|x| x.0 != id);
            ui.data_mut(|d| d.remove_temp::<String>(id));
            text = net::g(*v);
        }
        // a colour beside a reading speaks of the reading, and a limit is not one
        let plain = key == "target";
        let ink = self.look.band(self.box_of(key).filter(|_| !plain).map(|k| self.hottest(&k, *v)).unwrap_or(Band::None));
        // the one box of the dashboard has its buttons on both sides
        let big_box = key == "target";
        // the unit stands behind the value: "Min fan (rpm)"; the two boxes of a curve point are smaller
        let (unit, table) = (split_unit(name).1, name.starts_with("Point "));
        let tw = self.point_w.get() - 2.0;
        let bw = if table && tw < 114.0 { 24.0 } else { 28.0 };
        let step_button = |ui: &mut Ui, g: &str, d: f64, n: &str| {
            let b = Button::new(RichText::new(g).font(icon(if big_box { 16.0 } else { 12.0 })).color(if big_box { self.look.text } else { self.look.dim })).fill(Color32::TRANSPARENT);
            let b = ui.add(if big_box { b.min_size(vec2(32.0, 32.0)).stroke(Stroke::new(1.0, self.look.faint)) } else { b.stroke(Stroke::NONE).min_size(vec2(bw, 30.0)) });
            b.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, format!("{name}: {n}")));
            let held = b.is_pointer_button_down_on() && ui.input(|i| i.pointer.press_start_time().is_some_and(|t| i.time - t > 0.4));
            if held {
                ui.ctx().request_repaint_after_secs(0.08);
            }
            if b.clicked() || held { d } else { 0.0 }
        };
        let mut pressed = 0.0;
        if big_box {
            pressed += step_button(ui, G_MINUS, -1.0, "less");
        }
        Frame::NONE.fill(self.look.control).corner_radius(4).stroke(Stroke::new(1.0, if bad { self.look.error } else { self.look.edge })).show(ui, |ui| {
            ui.set_width(if big_box { 78.0 } else if table { tw } else { CTL - 2.0 });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.spacing_mut().button_padding = vec2(4.0, 4.0);
                ui.add_enabled_ui(enabled, |ui| {
                    let mut by = if big_box { 0.0 } else { step_button(ui, G_MINUS, -1.0, "less") };
                    let r = ui.add(TextEdit::singleline(&mut text).id(id).text_color(ink).desired_width(if table { tw - 2.0 * bw - 8.0 } else { 54.0 }).align(if table { Align2::CENTER_CENTER } else { Align2::RIGHT_CENTER }).frame(Frame::NONE).margin(Margin::symmetric(4, 6)));
                    r.widget_info(|| box_info(enabled, &text, name));
                    let big = if ui.input(|i| i.modifiers.shift) { 5.0 } else { 1.0 };
                    if r.has_focus() {
                        let n = |k| ui.input(|i| i.num_presses(k)) as f64;
                        by += n(Key::ArrowUp) - n(Key::ArrowDown) + 5.0 * (n(Key::PageUp) - n(Key::PageDown));
                    }
                    if r.changed() {
                        match store::parse_number(&text, hi) {
                            Some(n) => {
                                self.bad.retain(|x| x.0 != id);
                                *v = n.clamp(lo, hi);
                            }
                            None => {
                                if !is_bad(&self.bad, id) {
                                    self.bad.push((id, self.page));
                                }
                            }
                        }
                        ui.data_mut(|d| d.insert_temp(id, text.clone()));
                    }
                    if big_box {
                        ui.add_space(4.0);
                        ui.label(RichText::new("°C").color(ink));
                    } else {
                        if !table {
                            ui.allocate_ui_with_layout(vec2(CTL - 2.0 - 56.0 - 62.0, 30.0), Layout::left_to_right(Align::Center), |ui| {
                                ui.set_min_width(CTL - 2.0 - 56.0 - 62.0);
                                ui.add_space(if unit == "%" { 0.0 } else { 3.0 });
                                ui.label(RichText::new(unit).color(if ink == self.look.text { self.look.dim } else { ink }).size(13.0));
                            });
                        }
                        by += step_button(ui, G_ADD, 1.0, "more");
                    }
                    if by != 0.0 {
                        // onto the step grid, then on
                        let n = (((*v / step).round() + by * big) * step).clamp(lo, hi);
                        *v = net::rd(n, 4);
                        self.bad.retain(|x| x.0 != id);
                        ui.data_mut(|d| d.remove_temp::<String>(id));
                    }
                    if r.lost_focus() && !is_bad(&self.bad, id) {
                        ui.data_mut(|d| d.remove_temp::<String>(id));
                    }
                    if !r.has_focus() && !is_bad(&self.bad, id) && by == 0.0 && !r.changed() {
                        ui.data_mut(|d| d.remove_temp::<String>(id));
                    }
                });
            });
        });
        if big_box {
            pressed += step_button(ui, G_ADD, 1.0, "more");
            if pressed != 0.0 {
                *v = (net::rint(*v / step) + pressed * if ui.input(|i| i.modifiers.shift) { 5.0 } else { 1.0 }).mul_add(step, 0.0).clamp(lo, hi);
                self.bad.retain(|x| x.0 != id);
                ui.data_mut(|d| d.remove_temp::<String>(id));
            }
        }
        *v != was
    }
    /// one setting that is a number: `name` carries its unit, "Min fan (rpm)"
    #[allow(clippy::too_many_arguments)]
    fn num_line(&mut self, ui: &mut Ui, key: &str, name: &str, desc: &str, v: &mut f64, lo: f64, hi: f64, step: f64, on: bool) -> bool {
        let l = self.look;
        let d = self.small(desc);
        line(&l, ui, split_unit(name).0, d, |ui| self.number(ui, key, name, v, lo, hi, step, on))
    }
    fn check(&self, ui: &mut Ui, v: &mut bool, t: &str) -> bool {
        let l = self.look;
        ui.scope(|ui| {
            if *v {
                let w = &mut ui.style_mut().visuals.widgets;
                for x in [&mut w.inactive, &mut w.hovered, &mut w.active] {
                    x.bg_fill = l.accent;
                    x.fg_stroke = Stroke::new(2.0, l.on_accent);
                }
            } else {
                ui.style_mut().visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, l.faint);
            }
            ui.checkbox(v, RichText::new(t).color(l.text)).changed()
        })
        .inner
    }
    fn combo(&self, ui: &mut Ui, id: &str, name: &str, cur: &str, items: &[String], width: f32) -> Option<usize> {
        let mut hit = None;
        // a long choice is shown as "GPU and board" (its full words are in the list) or in smaller letters, then with an
        // ellipsis: a wider box would widen the whole page
        let fits = |t: &str| ui.painter().layout_no_wrap(t.to_string(), TextStyle::Body.resolve(ui.style()), self.look.text).size().x <= width - 40.0;
        let t = if fits(cur) { cur } else { cur.strip_prefix("Hotter of ").unwrap_or(cur) };
        let say = if fits(t) { RichText::new(t) } else { RichText::new(t).size(12.0) };
        let r = ComboBox::from_id_salt(id).selected_text(say).truncate().width(width).icon(|ui, r, v, open| {
            let (c, d) = (r.center(), if open { -2.0 } else { 2.0 });
            ui.painter().add(Shape::line(vec![c + vec2(-4.0, -d), c + vec2(0.0, d), c + vec2(4.0, -d)], Stroke::new(1.5, v.fg_stroke.color)));
        }).show_ui(ui, |ui| {
            for (i, n) in items.iter().enumerate() {
                if ui.selectable_label(n == cur, n).clicked() {
                    hit = Some(i);
                }
            }
        });
        r.response.widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, name));
        hit
    }

    // ---- readings ----
    fn reading_band(&self, key: &str, v: f64) -> Band {
        let k = key.to_lowercase();
        if k == "room" {
            return if v > 30.0 { Band::Warm } else { Band::Cool };
        }
        let (w, h) = HOT_PARTS.iter().find(|t| k.starts_with(t.0)).map(|t| (t.1, t.2)).unwrap_or(self.form.limits());
        // far out = no real reading
        if (1.0..=115.0).contains(&v) { band(v, w, h) } else { Band::None }
    }
    /// the band of what a fan or a curve follows: by the limits of the source that is the hotter one now (its
    /// temperature is the one shown); with no reading of them, the hottest band of all
    fn hottest(&self, keys: &[String], v: f64) -> Band {
        if let (true, Some(s)) = (keys.len() > 1, &self.live.status) {
            let of = |k: &String| s.j.get("temps").items().iter().find(|t| t.get("key").text() == *k).and_then(|t| t.get("value").num());
            if let Some((k, _)) = keys.iter().filter_map(|k| Some((k, of(k)?))).max_by(|a, b| a.1.total_cmp(&b.1)) {
                return self.reading_band(k, v);
            }
        }
        keys.iter().map(|k| self.reading_band(k, v)).max_by_key(|b| *b as u8).unwrap_or(Band::None)
    }

    // ---- the colour of a reading (tone.rs): every number of every page and picture asks here ----
    /// are the readings of now? Old ones are grey
    fn reading_now(&self) -> bool {
        let read = self.glanced().is_some_and(|r| r.rpm.is_some() || r.cpu.is_some());
        self.live.status.as_ref().map_or(state::reported(&self.live.auto, &self.live.log) || read, |s| s.fresh())
    }
    /// where this sensor turns orange and red: by the owner's limit where there is one
    fn temp_rule(&self, key: &str) -> tone::Rule {
        let k = key.to_lowercase();
        let p = &self.live.profiles;
        let own = |f: &str, lo: f64, hi: f64| p.find(&self.live.active()).and_then(|e| e.body.get(f).num()).filter(|t| (lo..=hi).contains(t));
        let (warm, hot) = self.form.limits();
        match k.as_str() {
            "room" => tone::ROOM,
            "cpu" => tone::limit(self.target.as_ref().map_or_else(|| p.prof(&self.live.active()).cpu, |t| t.1), p.ceil_c),
            "gpu" => own("gpuTargetC", 40.0, 95.0).map_or_else(|| tone::bands(warm, hot.min(p.gpu_ceil_c)), |l| tone::limit(l, p.gpu_ceil_c)),
            "board" => own("boardTargetC", 30.0, 90.0).map_or_else(|| tone::bands(warm, hot), |l| tone::limit(l, f64::INFINITY)),
            k => {
                // parts made to run hotter have limits of their own
                let (w, h) = HOT_PARTS.iter().find(|t| k.starts_with(t.0)).map(|t| (t.1, t.2)).unwrap_or((warm, hot));
                tone::bands(w, h)
            }
        }
    }
    /// The tone and colour of a temperature shown with `dp` (0 or 1) decimals. `place`: where it is drawn and which value it
    /// is there (the reading, a smoothed one, an average); no two values have one place
    fn temp_ink(&self, place: &str, key: &str, v: Option<f64>, dp: usize, colours: tone::Colours) -> (Tone, Color32) {
        // far out = no real reading; the room is estimated here and needs no fan task
        let v = v.filter(|v| (1.0..=115.0).contains(v) && (key == "room" || self.reading_now()));
        let round = |v: f64| if dp == 0 { net::rint(v) } else { (v * 10.0).round() / 10.0 };
        let shown = v.map(round);
        // the sensor's own reading is one value wherever it is drawn
        let own = shown.is_some() && self.sensor(key).map(round) == shown;
        let tone = self.tones.tone(&if own { format!("{}:{dp}", key.to_lowercase()) } else { format!("{place}:{dp}") }, shown, self.temp_rule(key));
        (tone, self.tones.set(place, tone, colours))
    }
    /// what this sensor reads now
    fn sensor(&self, key: &str) -> Option<f64> {
        match key {
            "room" => self.live.room.as_ref().map(|r| r.0),
            "cpu" => self.temps_now().0,
            "gpu" => self.temps_now().1,
            k => self.live.status.as_ref()?.j.get("temps").items().iter().find(|t| t.get("key").text() == k)?.get("value").num(),
        }
    }
    /// of several sources, the one whose temperature is shown: the hotter one now
    fn hot_key(&self, keys: &[String]) -> String {
        let of = |k: &String| self.live.status.as_ref().and_then(|s| s.j.get("temps").items().iter().find(|t| t.get("key").text() == *k).and_then(|t| t.get("value").num()));
        keys.iter().filter_map(|k| Some((k, of(k)?))).max_by(|a, b| a.1.total_cmp(&b.1)).map(|x| x.0).or(keys.first()).cloned().unwrap_or_else(|| "cpu".into())
    }
    /// Should this fan turn now? So many seconds it may take to start; None = no, or not by this app. `row`: its place in what
    /// the fan task reports. Only what this app drives now counts: in a dry run, where it only watches, and with fan control
    /// off, the board or the firmware may well let a fan stand. A pump has to turn whoever drives it
    fn should_turn(&self, row: usize) -> Option<f64> {
        if !self.reading_now() || self.glanced().is_some() {
            return None;
        }
        if let Some(s) = &self.live.status {
            let hs = s.j.get("headers").items();
            let h = hs.get(row)?;
            let (mode, asked) = (h.get("mode").text(), h.get("pct").num().is_some_and(|p| p > 0.0));
            if h.get("role").text() == "pump" {
                return ["fixed", "read-only", "readonly"].contains(&mode.as_str()).then_some(0.0);
            }
            return (mode == "software" && asked).then_some(tone::START);
        }
        let rows = self.live.auto.j.get("fans").items();
        let r = rows.get(row)?;
        let drives = match r.get("mode").text().as_str() {
            "razer" => !self.set_only() && self.has().is_empty(),
            // step 0: its firmware runs it
            "thinkpad" => r.get("level").num().is_some_and(|l| l > 0.0),
            _ => false,
        };
        let asked = r.get("setRpm").num().or(state::curve(&self.live.auto, &self.live.log)).is_some_and(|r| r > 0.0);
        (drives && asked).then_some(tone::LAP_START)
    }
    /// it should turn, and stands for longer than its start takes
    fn stands(&self, row: usize, rpm: Option<f64>) -> bool {
        let start = self.should_turn(row).filter(|_| rpm.is_some_and(|r| net::rint(r) == 0.0));
        self.tones.stands(&row.to_string(), start.is_some(), start.unwrap_or(0.0))
    }
    /// [the large number, the rpm] of the fan in this row: orange from 90% of full, red when it should turn and stands
    fn fan_inks(&self, place: &str, row: usize, pct: Option<f64>, rpm: Option<f64>, set_only: bool, colours: tone::Colours) -> (Tone, [Color32; 2]) {
        let place = format!("{place} fan {row}");
        let now = self.reading_now() && (pct.is_some() || rpm.is_some());
        let full = self.tones.tone(&format!("fan {row}"), pct.map(net::rint).filter(|_| now), tone::FAN);
        let tone = match full {
            _ if !now => Tone::Grey,
            _ if self.stands(row, rpm) => Tone::Red,
            // no percent: nothing says whether that is much. And one that stands because it may is neither good nor bad
            Tone::Grey => Tone::White,
            _ if rpm.or(pct).is_some_and(|v| net::rint(v) == 0.0) => Tone::White,
            t => t,
        };
        let c = self.tones.set(&place, tone, colours);
        (tone, [c, if rpm.is_none() || set_only { colours[0] } else { c }])
    }
    /// what the curve of the fan in this row asks for, in percent of full
    fn ask_ink(&self, place: &str, row: usize, pct: Option<f64>) -> Color32 {
        let tone = self.tones.tone(&format!("curve {row}"), pct.map(net::rint).filter(|_| self.reading_now()), tone::FAN);
        let tone = if pct.map(net::rint) == Some(0.0) { tone.max(Tone::White) } else { tone };
        self.tones.set(&format!("{place} curve {row}"), tone, self.look.inks())
    }
    /// What CPU power is measured against. No hardware this app reads tells its own limit, so it is the highest this app has
    /// seen and kept (`peak.rs`). Until that is known well enough: 150 W for a PC, 60 W for a laptop, which stay as they are
    fn watt_top(&self) -> f64 {
        self.peaks.watt().unwrap_or(if self.per_header() { 150.0 } else { 60.0 })
    }
    fn watt_tone(&self, w: Option<f64>) -> Tone {
        self.tones.tone("watt", w.map(net::rint).filter(|_| self.reading_now()), tone::power(self.watt_top()))
    }
    fn watt_ink(&self, place: &str, w: Option<f64>, colours: tone::Colours) -> (Tone, Color32) {
        let tone = self.watt_tone(w);
        (tone, self.tones.set(&format!("{place} watt"), tone, colours))
    }
    /// The clock of the top core, or of all cores on average (`top` = false). High is good: what counts is whether heat holds
    /// it back. At the limit a low clock is held back, whatever the power. With hardly any load every clock is free, but not
    /// while the CPU number is orange or red. The average counts cores that sleep, so it is never held against the highest;
    /// and with no highest known yet a clock under load is white
    fn clock_ink(&self, place: &str, mhz: Option<f64>, top: bool) -> Color32 {
        let j = self.live.status.as_ref().map_or(&self.live.auto.j, |s| &s.j);
        let watt = j.get("cpuPowerW").num().filter(|_| self.reading_now()).map(net::rint);
        let load = self.tones.tone("load", watt, tone::load(self.watt_top()));
        let limit = self.target.as_ref().map_or_else(|| self.live.profiles.prof(&self.live.active()).cpu, |t| t.1);
        let cpu = self.temps_now().0.filter(|t| (1.0..=115.0).contains(t) && self.reading_now()).map(net::rint);
        // each held for as long as the temperature beside it: one that wobbles at a border does not switch the colour
        let hot = self.tones.tone("cpu:0", cpu, self.temp_rule("cpu")) >= Tone::Orange;
        // without a power sensor nothing is called held back
        let held = self.tones.tone("held", cpu, tone::at_limit(limit)) >= Tone::White && watt.is_some();
        let idle = load == Tone::Blue && !hot;
        let highest = self.peaks.mhz().filter(|_| top);
        // white when nothing tells
        let under = |v: f64| if idle { 0.0 } else { highest.map_or(12.0, |h| 100.0 - v * 100.0 / h) };
        let key = if top { "clock" } else { "clocks" };
        let tone = self.tones.tone(key, mhz.filter(|_| self.reading_now()).map(under), tone::clock(held && highest.is_some()));
        self.tones.set(&format!("{place} {key}"), tone, self.look.inks())
    }
    /// blue while the pump holds its speed, orange when the cooling check finds it clearly slower than it was, red when it stands
    fn pump_ink(&self, place: &str, row: usize, h: &J, colours: tone::Colours) -> Color32 {
        let name = h.get("name").text();
        let health = self.live.status.as_ref().map_or(&self.live.auto.j, |s| &s.j).get("health");
        let slow = health.arr().iter().any(|i| i.get("kind").text() == "pump" && i.get("target").text() == name);
        let rpm = h.get("rpm").num().filter(|_| self.reading_now());
        let tone = match rpm {
            None => Tone::Grey,
            Some(_) if self.stands(row, rpm) => Tone::Red,
            Some(_) if slow => Tone::Orange,
            // nobody asks it to turn now
            Some(r) if net::rint(r) == 0.0 => Tone::White,
            Some(_) => Tone::Blue,
        };
        self.tones.set(&format!("{place} pump {row}"), tone, colours)
    }
    /// the first pump and its row
    fn pump(&self) -> Option<(usize, J)> {
        self.live.status.as_ref()?.j.get("headers").items().into_iter().cloned().enumerate().find(|h| h.1.get("role").text() == "pump")
    }
    /// the highest CPU temperature of the last minutes: it has the colour of a CPU reading
    fn peak_ink(&self, place: &str, dp: usize, colours: tone::Colours) -> Color32 {
        let round = |v: f64| if dp == 0 { net::rint(v) } else { (v * 10.0).round() / 10.0 };
        let tone = self.temp_rule("cpu").of(self.show.hist.peak().map(|p| round(p.0)), Tone::Grey);
        self.tones.set(place, tone, colours)
    }
    /// the colours of the pictures for these readings
    fn inks(&self, s: &crate::app::scene::Shot) -> crate::app::scene::Inks {
        let c = tone::colours(crate::app::scene::INKS);
        let (cpu, gpu) = (self.temp_ink("picture cpu", "cpu", s.cpu, 0, c), self.temp_ink("picture gpu", "gpu", s.gpu, 0, c));
        let rule = self.temp_rule("cpu");
        let fans = s.fans.iter().map(|f| self.fan_inks("picture", f.row, f.pct, f.rpm, f.set_only, c).1).collect();
        crate::app::scene::Inks { cpu: cpu.1, gpu: gpu.1, watt: self.watt_ink("picture", s.watt, c).1, tones: [cpu.0, gpu.0], peak: self.peak_ink("picture peak", 0, c), cpu_word: cpu.0.word(), gpu_word: gpu.0.word(), cpu_at: (rule.cool_to(), rule.orange, rule.red), fans }
    }
    /// what a fan of the status follows; none named = the hotter of CPU and GPU
    fn follows(h: &J) -> Vec<String> {
        let src: Vec<String> = h.get("source").items().iter().map(|s| s.text()).collect();
        if src.is_empty() { vec!["cpu".into(), "gpu".into()] } else { src }
    }
    fn source_word(&self, src: &[String]) -> String {
        let one = |k: &String| match k.as_str() {
            "cpu" => "CPU".to_string(),
            "gpu" => "GPU".into(),
            "board" => "board".into(),
            k => {
                let n = self.live.status.as_ref().and_then(|s| s.j.get("temps").items().iter().find(|t| t.get("key").text() == k).map(|t| t.get("name").text())).unwrap_or_default();
                temp_name(k, &n)
            }
        };
        match src {
            [] => "CPU or GPU".into(),
            [a] => one(a),
            _ => format!("hotter of {}", src.iter().map(one).collect::<Vec<_>>().join(" and ")),
        }
    }
    fn per_header(&self) -> bool {
        self.live.status.is_some()
    }
    /// the fan task drives each board header by its own curve here (it leaves fan-status.json behind, also while it is
    /// off); a laptop has one curve, and headers copied from the example file drive nothing there
    fn own_curves(&self) -> bool {
        self.per_header() || !self.form.headers.is_empty() && self.cfg.with_file_name("fan-status.json").exists()
    }
    /// what was read from the PC itself, while no fan task reports anything
    fn glanced(&self) -> Option<Reading> {
        self.glance.get().filter(|_| !state::reported(&self.live.auto, &self.live.log))
    }
    /// CPU, GPU, what the curve goes by, the fan's rpm
    fn now(&self) -> [Option<f64>; 4] {
        match self.glanced() {
            Some(r) if r.rpm.is_some() || r.cpu.is_some() => [r.cpu, None, r.cpu, r.rpm],
            _ => self.live.now(),
        }
    }
    /// the fan's rpm is only the speed set: nothing reads it back
    fn set_only(&self) -> bool {
        self.glanced().is_none() && state::set_only(&self.live.auto, &self.live.log)
    }
    /// who has the fan when it did not take this app's speed ("" = this app, or none is driven)
    fn has(&self) -> &'static str {
        if self.glanced().is_some() { "" } else { state::has(&self.live.auto, &self.live.log) }
    }
    fn fan_now(&self) -> (Option<f64>, Option<f64>, Option<f64>) {
        let n = self.now();
        (n[0], n[1], n[3])
    }
    /// a ThinkPad's fan has steps, not an rpm to set: Some(0) = its firmware runs it
    fn step(&self) -> Option<u8> {
        if let Some(r) = self.glanced() {
            return r.level;
        }
        self.live.auto.j.get("fans").items().first().and_then(|f| f.get("level").num()).filter(|_| self.live.auto.fresh).map(|l| l as u8)
    }
    fn temps_now(&self) -> (Option<f64>, Option<f64>) {
        if let Some(s) = &self.live.status {
            let g = |k: &str| s.j.get("temps").items().iter().find(|t| t.get("key").text() == k).and_then(|t| t.get("value").num());
            return (g("cpu"), g("gpu"));
        }
        let (c, g, _) = self.fan_now();
        (c, g)
    }

    // ---- all details, the dashboard of the versions before 2.5 ----
    /// the end of a card: two cards side by side get one height, that of the taller one
    fn even(&self, ui: &mut Ui) {
        let Some(k) = self.pair.get() else { return };
        let (mut h, own) = (self.pair_h.get(), ui.min_rect().height());
        if (h[k] - own).abs() > 0.5 {
            h[k] = own;
            self.pair_h.set(h);
            ui.ctx().request_repaint();
        }
        ui.add_space(h[0].max(h[1]) - own);
    }
    fn stat(&self, ui: &mut Ui, w: f32, h: f32, g: &str, name: &str, value: &str, unit: &str, frac: f64, (tone, c): (Tone, Color32), cue: &str, more: &[(String, Option<Color32>)], tip: &(String, Option<Color32>)) {
        let l = &self.look;
        let (r, resp) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
        let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
        let lit = tone >= Tone::Orange;
        p.rect_filled(r, 4.0, l.card);
        if lit {
            p.rect(r, 4.0, c.gamma_multiply(if l.dark { 0.12 } else { 0.08 }), Stroke::new(1.0, c), StrokeKind::Inside);
        }
        let wide = w >= WIDE;
        let ctr = if wide { pos2(r.left() + if w < 260.0 { 44.0 } else { 52.0 }, r.center().y + 3.0) } else { pos2(r.center().x, r.top() + 46.0) };
        dial(&p, ctr, frac, l.text.gamma_multiply(0.12), c);
        // as large as fits inside the ring
        let mut sz = 18.0;
        let ga = loop {
            let ga = p.layout_job(job(&[(value, semi(sz), c), (&format!(" {unit}"), FontId::proportional((sz * 0.6).min(10.0)), c)]));
            if ga.size().x <= 52.0 || sz < 10.0 {
                break ga;
            }
            sz -= 1.0;
        };
        p.galley(ctr - ga.size() / 2.0, ga, c);
        let lines = 1 + more.len();
        let mut y = if wide { r.center().y - (20.0 + 17.0 * lines as f32) / 2.0 } else { r.top() + 84.0 };
        let x = if wide { ctr.x + if w < 260.0 { 44.0 } else { 52.0 } } else { r.center().x };
        let ga = p.layout_job(glyph_text(g, name, l.text, 14.0));
        p.galley(pos2(if wide { x } else { x - ga.size().x / 2.0 }, y), ga, l.text);
        y += 20.0;
        for (i, (t, ink)) in std::iter::once((cue.to_string(), Some(c))).chain(more.iter().cloned()).enumerate() {
            // a limit named under a reading is no reading: only the reading's own colour is on the line
            let line = |t: &str| {
                let mine = if i == 0 { cue_values(t) } else { tone::numbers(t) };
                light(job(&[(t, FontId::proportional(12.0), l.dim)]), &mine.iter().filter_map(|v| Some((*v, ink?))).collect::<Vec<_>>())
            };
            let room = if wide { r.right() - x - 8.0 } else { r.width() - 12.0 };
            let mut j = line(&t);
            if p.layout_job(j.clone()).size().x > room {
                j = line(&shorter(&t));
            }
            j.wrap.max_width = room;
            j.wrap.max_rows = 1;
            j.halign = if wide { Align::Min } else { Align::Center };
            let ga = p.layout_job(j);
            p.galley(pos2(x, y), ga, l.dim);
            y += 17.0;
        }
        let words = format!("{name} {value} {unit}, {cue}");
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, &words));
        // the reading has its colour; the limits named beside it, and where a number comes from, are plain
        let value = format!("{value} {unit}");
        let own = std::iter::once(value.as_str()).filter(|_| !unit.is_empty()).chain(cue_values(cue)).map(|v| (v, c));
        let mine: Vec<(&str, Color32)> = own.chain(tip.1.into_iter().flat_map(|c| tone::numbers(&tip.0).into_iter().map(move |v| (v, c)))).collect();
        let t = if tip.0.is_empty() { words } else { format!("{words}\n{}", tip.0) };
        let j = light(job(&[(&t, FontId::proportional(13.0), l.text)]), &mine);
        resp.on_hover_text(j);
    }
    fn stats(&mut self, ui: &mut Ui) {
        let (cpu, gpu) = self.temps_now();
        let st = self.live.status.clone();
        let auto = self.live.auto.j.clone();
        let src = st.as_ref().map(|s| s.j.clone()).unwrap_or(auto);
        let fresh = st.as_ref().map(|s| s.fresh()).unwrap_or(self.live.auto.fresh);
        let (mhz, max) = (src.get("cpuMHz").num().filter(|_| fresh), src.get("cpuMaxMHz").num().filter(|_| fresh));
        let clock = match (mhz, max) {
            (_, Some(b)) => format!("Top core {} MHz", net::rint(b)),
            (Some(a), None) => format!("{} MHz avg", net::rint(a)),
            _ => String::new(),
        };
        // the average looks broken without its reason, so it is only told here
        let clock_tip = match (mhz, max) {
            (Some(a), Some(_)) => format!("All cores on average: {} MHz. A sleeping core counts as almost 0.", net::rint(a)),
            _ => String::new(),
        };
        let clock_ink = (!clock.is_empty()).then(|| self.clock_ink("card", max.or(mhz), max.is_some()));
        let all_ink = (!clock_tip.is_empty()).then(|| self.clock_ink("card tip", mhz, false));
        let target = self.target.as_ref().map(|t| t.1).unwrap_or_else(|| self.live.profiles.prof(&self.live.active()).cpu);
        /// words, and the colour of the reading in them
        type Words = (String, Option<Color32>);
        type Card = (&'static str, &'static str, String, &'static str, f64, (Tone, Color32), String, Vec<Words>, Words);
        let mut v: Vec<Card> = vec![];
        for (g, n, t, is_gpu) in [(G_CPU, "CPU", cpu, false), (G_GPU, "GPU", gpu, true)] {
            let key = if is_gpu { "gpu" } else { "cpu" };
            let (ink, rule) = (self.temp_ink(&format!("card {key}"), key, t, 1, self.look.inks()), self.temp_rule(key));
            let cue = match ink.0 {
                Tone::Blue => format!("Cool, {} °C or less", net::g(rule.cool_to())),
                Tone::White => format!("Normal, {} to {} °C", net::g(rule.cool_to()), net::g(rule.orange)),
                Tone::Orange => format!("Warm, {} to {} °C", net::g(rule.orange), net::g(rule.red)),
                Tone::Red => format!("Hot, {} °C or more", net::g(rule.red)),
                Tone::Grey => "No reading".into(),
            };
            let mut more = vec![];
            if !is_gpu {
                more.push((format!("Keep under {} °C", net::g(target)), None));
                if !clock.is_empty() {
                    more.push((clock.clone(), clock_ink));
                }
            }
            v.push((g, n, t.map(net::f1).unwrap_or("-".into()), if t.is_some() { "°C" } else { "" }, (t.unwrap_or(30.0) - 30.0) / 70.0, ink, cue, more, if is_gpu { Default::default() } else { (clock_tip.clone(), all_ink) }));
        }
        if let Some(w) = src.get("cpuPowerW").num() {
            let (ink, rule) = (self.watt_ink("card", Some(w), self.look.inks()), tone::power(self.watt_top()));
            let (a, b) = (net::g(rule.cool), net::g(rule.orange));
            let cue = match ink.0 {
                Tone::Blue => format!("Light, under {a} W"),
                Tone::White => format!("Busy, {a} to {b} W"),
                Tone::Grey => "No new reading".into(),
                _ => format!("Heavy, {b} W or more"),
            };
            v.push((G_WATT, "CPU power", net::rint(w).to_string(), "W", w / self.watt_top(), ink, cue, vec![], (clock.clone(), clock_ink)));
        }
        if !self.per_header() {
            let (_, _, rpm) = self.fan_now();
            let curve = self.was.curve_of(&self.live.active());
            let (max, p1) = (self.was.num("maxRpm"), curve.first().map(|p| p.1).unwrap_or(0.0));
            let pc = |r: f64| net::rint(r * 100.0 / max.max(1.0));
            let (b, [ink, _]) = self.fan_inks("card", 0, rpm.map(pc), rpm, self.set_only(), self.look.inks());
            let much = match b {
                _ if rpm.is_none_or(|r| net::rint(r) == 0.0) => "",
                Tone::Blue => "Low, ",
                Tone::White => "Mid, ",
                Tone::Orange => "High, ",
                _ => "",
            };
            let more: Vec<Words> = self.step().map(|l| (if l == 0 { "Set by the firmware".into() } else { format!("Step {l} of 7") }, None)).into_iter().collect();
            let cue = match (rpm, b) {
                _ if !self.has().is_empty() => match self.has() { "laptop" => "The laptop has it", "other" => "Not the speed set", _ => "Speed not known" }.into(),
                (Some(_), Tone::Red) => "Stands, it should turn".into(),
                (Some(r), _) if self.set_only() => format!("Set, not read ({}% of max)", pc(r)),
                // the scale of the settings is not the fan's own
                (Some(r), _) if r > max * 1.05 => "Over the set max".into(),
                (Some(r), _) if r >= max => "Max fan".into(),
                (Some(r), _) => format!("{much}{}% of max (idle {}%)", pc(r), pc(p1)),
                _ => "No reading".to_string(),
            };
            v.push((G_FANS, "Fan", rpm.map(|r| net::rint(r).to_string()).unwrap_or("-".into()), if rpm.is_some() { "rpm" } else { "" }, rpm.unwrap_or(0.0) / max.max(1.0), (b, ink), cue, more, Default::default()));
        }
        if let Some((r, cap)) = self.live.room.clone() {
            let ink = self.temp_ink("card room", "room", Some(r), 1, self.look.inks());
            let cue = match ink.0 {
                Tone::Red => "Hot, 35 °C or more",
                Tone::Orange => "Warm, 30 °C or more",
                Tone::White => "Normal, 25 to 30 °C",
                _ => "Cool, under 25 °C",
            };
            v.push((G_HOME, "Room (est.)", net::f1(r), "°C", (r - 10.0) / 30.0, ink, cue.into(), vec![], (cap, None)));
        }
        let full = ui.available_width();
        let gap = 8.0;
        let mut cols = v.len();
        while cols > 1 && (full - gap * (cols - 1) as f32) / (cols as f32) < 150.0 {
            cols -= 1;
        }
        // never one card alone beside empty space when two rows can share
        if v.len() > cols && v.len() % cols == 1 && cols > 2 {
            cols -= 1;
        }
        let w = (full - gap * (cols - 1) as f32) / cols as f32;
        // one line less where the cards are narrow: the same number has its box in the Profile card right below
        if w < WIDE {
            for c in &mut v {
                c.7.retain(|t| !t.0.starts_with("Keep under"));
            }
        }
        for r in v.chunks(cols) {
            // a shorter last row fills the width too
            let w = (full - gap * (r.len() - 1) as f32) / r.len() as f32;
            let more = r.iter().map(|c| c.7.len()).max().unwrap_or(0) as f32;
            let h = if w >= WIDE { 92.0 } else { 130.0 + 17.0 * more };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for c in r {
                    self.stat(ui, w, h, c.0, c.1, &c.2, c.3, c.4, c.5, &c.6, &c.7, &c.8);
                }
            });
        }
        ui.add_space(4.0);
    }
    fn health(&self, ui: &mut Ui) {
        let items = if let Some(s) = &self.live.status { s.j.get("health").arr().to_vec() } else { self.live.auto.j.get("health").arr().to_vec() };
        if items.is_empty() {
            return;
        }
        let (fill, edge, ic) = if self.look.dark { (hex(0x433519), hex(0x6B5522), hex(0xFCE100)) } else { (hex(0xFFF4CE), hex(0xE8D38C), hex(0x9D5D00)) };
        Frame::NONE.fill(fill).stroke(Stroke::new(1.0, edge)).corner_radius(8).inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(G_WARN).font(icon(16.0)).color(ic));
                ui.label(RichText::new(format!("Cooling check: {} warning{}", items.len(), if items.len() == 1 { "" } else { "s" })).font(semi(14.0)).color(self.look.text));
            });
            for i in &items {
                ui.add(Label::new(self.tint(&i.get("message").text(), self.look.text, 14.0)).wrap());
                if let Some(t) = net::T::parse(&i.get("since").text()) {
                    let p = t.parts();
                    let m = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][(p.1 as usize - 1).min(11)];
                    ui.label(self.small(format!("Since {} {m} {:02}:{:02}", p.2, p.3, p.4)));
                }
            }
        });
        ui.add_space(4.0);
    }
    fn set_control(&mut self, f: impl FnOnce(&mut Control)) {
        match Control::change(&self.cfg, f) {
            Ok(c) => {
                self.live.ctl = c;
                self.status.clear();
            }
            Err(e) => self.status = format!("Not saved: {e}"),
        }
    }
    fn profile_card(&mut self, ui: &mut Ui) {
        let look = self.look;
        let mut pick: Option<Option<String>> = None;
        let names: Vec<String> = self.live.profiles.list.iter().map(|e| e.name.clone()).collect();
        let pinned = self.live.ctl.pin.as_ref().and_then(|p| self.live.profiles.find(p)).map(|e| e.name.clone());
        let active = self.live.active();
        let mut me = std::mem::replace(&mut self.target, None);
        let mut learn = None;
        let (mut tv, mut tch) = (me.as_ref().map(|t| t.1).unwrap_or(self.live.profiles.prof(&active).cpu), false);
        let mut save_now = false;
        // the closure of `card` borrows self, so the parts that change it are settled after it
        let this = &mut *self;
        let g = (G_PROFILES, "Profile");
        Frame::NONE.fill(look.card).corner_radius(8).inner_margin(Margin::symmetric(16, 14)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(g.0).font(icon(16.0)).color(look.text));
                ui.label(RichText::new(g.1).font(semi(18.0)).color(look.text));
            });
            Frame::NONE.fill(look.control).corner_radius(6).inner_margin(Margin::same(3)).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    // the five built-in buttons stay in one row in the narrowest window
                    if ui.available_width() < 304.0 {
                        ui.spacing_mut().button_padding.x = 8.0;
                    }
                    for (i, n) in std::iter::once("Auto".to_string()).chain(names.iter().cloned()).enumerate() {
                        let on = if i == 0 { pinned.is_none() } else { pinned.as_ref() == Some(&n) };
                        let f = if on { semi(14.0) } else { FontId::proportional(14.0) };
                        let b = ui.add(Button::new(RichText::new(&n).font(f).color(look.text)).fill(if on { look.control.lerp_to_gamma(look.text, 0.14) } else { Color32::TRANSPARENT }).stroke(Stroke::NONE).min_size(vec2(44.0, 30.0)));
                        b.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, format!("Profile {n}")));
                        if b.clicked() {
                            pick = Some((i > 0).then(|| n.clone()));
                        }
                    }
                });
            });
            // where the name, the box with its two buttons and the short words do not fit in one row, the name has its own
            let wide = |ui: &Ui, t: &str, f: FontId| ui.painter().layout_no_wrap(t.into(), f, look.text).size().x;
            let (name, body) = (RichText::new("Keep CPU under").font(semi(14.0)).color(look.text), TextStyle::Body.resolve(ui.style()));
            let one = wide(ui, "Keep CPU under", semi(14.0)) + 164.0 + wide(ui, &format!("in {active}"), body.clone()) + 4.0 * ui.spacing().item_spacing.x;
            let one = one <= ui.available_width();
            if !one {
                ui.label(name.clone());
            }
            ui.horizontal_wrapped(|ui| {
                if one {
                    ui.label(name);
                }
                tch = this.number(ui, "target", "Keep CPU under, degrees", &mut tv, 40.0, 95.0, 1.0, true);
                // the short words where the long ones would break in two
                let long = format!("in the {active} profile");
                let t = if wide(ui, &long, body) <= ui.available_size_before_wrap().x { long } else { format!("in {active}") };
                ui.label(RichText::new(t).color(look.text));
                save_now = ui.input(|i| i.key_pressed(Key::Enter));
            });
            ui.label(this.dim(if this.target_note.is_empty() { "A lower number is cooler and louder.".to_string() } else { this.target_note.clone() }));
            let a = &this.live.auto;
            let why = if a.fresh { a.j.get("profileWhy").text() } else if pinned.is_some() { "pinned".into() } else if this.live.profiles.auto_on { "auto: no rule matches, the default runs".into() } else { "the default (auto switching is off)".into() };
            ui.add(Label::new(this.tint(&format!("Running: {active}{}", if why.is_empty() { String::new() } else { format!(" ({why})") }), look.text, 14.0)).wrap());
            let does = if a.j.get("fans").items().first().is_some_and(|f| f.get("mode").text() == "thinkpad") { "The firmware runs the fan" } else if !this.has().is_empty() { "Full speed is tried again and again" } else { "Every fan runs at full speed" };
            if let Some(w) = a.ceiling() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(G_WARN).font(icon(16.0)).color(look.warm));
                    ui.add(Label::new(this.tint(&format!("Hard ceiling: {w}. {does} until it cools down."), look.text, 14.0)).wrap());
                });
            }
            for w in a.lost() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(G_WARN).font(icon(16.0)).color(look.warm));
                    ui.add(Label::new(this.tint(&format!("{w}."), look.text, 14.0)).wrap());
                });
            }
            if !a.fresh {
                let t = a.j.get("at").text();
                ui.add(Label::new(this.dim(if t.len() >= 19 { format!("The fan task has not reported since {}: a switch applies once it runs.", &t[11..19]) } else { "The fan task has not reported a profile yet.".into() })).wrap());
            }
            let off = !this.live.profiles.learning;
            let mut on = this.live.ctl.learning && !off;
            ui.add_enabled_ui(!off, |ui| {
                if this.check(ui, &mut on, "Adjust on the fly (learn from the thermal log)") {
                    learn = Some(on);
                }
            });
            ui.add(Label::new(this.dim(this.learn_lines().join("\n"))).wrap());
            this.even(ui);
        });
        ui.add_space(12.0);
        // saved a moment after the last change, so ten clicks are one write
        if tch {
            me = Some((active.clone(), tv, win::awake_ms() + 700));
            self.target_note.clear();
        }
        self.settle(ui, me, tch, save_now, &active, pick, learn);
    }
    /// what was pressed in the Profile card or on the Overview; `me`: the limit that is not saved yet
    #[allow(clippy::too_many_arguments)]
    fn settle(&mut self, ui: &Ui, me: Option<(String, f64, u64)>, tch: bool, save_now: bool, active: &str, pick: Option<Option<String>>, learn: Option<bool>) {
        self.target = me;
        let due = self.target.as_ref().is_some_and(|t| win::awake_ms() >= t.2 || t.0 != active || (save_now && !tch));
        if due {
            self.save_target();
        } else if self.target.is_some() {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
        }
        if let Some(p) = pick {
            self.save_target();
            self.set_control(|c| c.pin = p);
        }
        if let Some(on) = learn {
            self.set_control(|c| c.learning = on);
        }
    }
    fn save_target(&mut self) {
        let Some((n, v, _)) = self.target.take() else { return };
        if self.headless {
            return;
        }
        self.target_note = match store::save_cpu_target(&self.cfg, &n, v) {
            Ok(true) => format!("Saved: {n} keeps the CPU under {} °C.", net::g(v)),
            Ok(false) => String::new(),
            Err(e) => format!("Not saved: {e}"),
        };
        self.live = Live::read(&self.cfg);
        if n.eq_ignore_ascii_case(&self.edit_name) {
            self.edit_body.set("cpuTargetC", v.into());
            self.body_was.set("cpuTargetC", v.into());
        }
    }
    fn learn_lines(&self) -> Vec<String> {
        if !self.live.profiles.learning {
            return vec!["Learning is off in fan-curve.json (\"learning\": false).".into()];
        }
        if !self.live.ctl.learning {
            return vec!["Off: the curves run as drawn. What was learned is kept for when it is on again.".into()];
        }
        let mut v = vec![];
        let why = self.live.auto.j.get("learning").get("why").text();
        if self.live.auto.fresh && !why.is_empty() {
            v.push(format!("Learning is {why}."));
        }
        for f in self.live.auto.j.get("fans").items().iter().filter(|_| self.live.auto.fresh) {
            let n = f.get("name").text();
            let s = |t: f64, u: &str| if t == 0.0 { String::new() } else { format!(" {}{u}", net::signed(t)) };
            let t = f.get("trimPct").num().map(|t| s(t, "%")).or(f.get("trimRpm").num().map(|t| s(t, " rpm"))).unwrap_or_default();
            let w = f.get("learnWhy").text();
            if !t.is_empty() || !w.is_empty() {
                v.push(format!("{}{t}{}", if n == "fan" { "Fan" } else { &n }, if w.is_empty() { String::new() } else { format!(": {w}") }));
            }
        }
        if v.is_empty() {
            v.push("Watching: a trim needs a few minutes of steady load first.".into());
        }
        v
    }
    fn fans_card(&self, ui: &mut Ui) {
        let Some(st) = &self.live.status else { return };
        self.card(ui, G_FANS, "Fans", |ui| {
            let l = &self.look;
            let hs = st.j.get("headers").items();
            let empty: Vec<String> = hs.iter().filter(|h| h.get("role").text() == "empty").map(|h| h.get("name").text()).collect();
            let order = |h: &(usize, &&J)| h.1.get("role").text() == "pump";
            for (row, h) in hs.iter().enumerate().filter(|h| !order(h)).chain(hs.iter().enumerate().filter(order)).filter(|h| h.1.get("role").text() != "empty") {
                let (role, mode, name) = (h.get("role").text(), h.get("mode").text(), h.get("name").text());
                let src: Vec<String> = h.get("source").items().iter().map(|s| s.text()).collect();
                let w = ui.available_width();
                let (r, resp) = ui.allocate_exact_size(vec2(w, 78.0), Sense::hover());
                let p = ui.painter();
                let left = Rect::from_min_max(pos2(r.left(), r.center().y - 21.0), pos2(r.right() - 88.0, r.bottom()));
                // the name, then one line under it, or two where the window is narrow
                let lines = |mut t: LayoutJob| {
                    t.wrap.max_width = left.width();
                    t.wrap.max_rows = 2;
                    let g = p.layout_job(t);
                    let top = left.top() - if g.rows.len() > 1 { 8.0 } else { 0.0 };
                    let mut n = LayoutJob::simple_singleline(name.clone(), semi(14.0), l.text);
                    n.wrap = egui::text::TextWrapping::truncate_at_width(left.width());
                    p.galley(pos2(left.left(), top), p.layout_job(n), l.text);
                    p.galley(pos2(left.left(), top + 21.0), g, l.text);
                };
                let f = FontId::proportional(13.0);
                let words;
                if role == "pump" {
                    let t = match mode.as_str() {
                        "fixed" => "Pump, held at a fixed speed (pumpFixedPct)",
                        "dry-run" => "Pump, dry run: fixed speed not written",
                        _ => "Pump, read only (never written)",
                    };
                    words = t.to_string();
                    lines(job(&[(t, f, l.dim)]));
                } else {
                    let s = format!("{}{}, {}", role_word(&role), if mode == "dry-run" { ", dry run" } else { "" }, self.source_word(&src));
                    let t = h.get("sourceTemp").num();
                    let (tone, c) = self.temp_ink(&format!("fans {row} follows"), &self.hot_key(&Self::follows(h)), t, 1, l.inks());
                    let tt = t.map(|t| format!(" {}{}", t1(t), if tone == Tone::Grey { String::new() } else { format!(", {}", tone.word()) })).unwrap_or_default();
                    words = format!("{s}{tt}");
                    // a number and its unit stay in one row
                    let j = job(&[(&s, f.clone(), l.dim), (&tt.replace(" °", "\u{a0}°"), f, l.dim)]);
                    let value = t.map_or(String::new(), |t| t1(t).replace(" °", "\u{a0}°"));
                    lines(light(j, &[(&value, c), (tone::state_word(tone.word()), c)]));
                }
                let rpm = h.get("rpm").num().map(|r| net::rint(r).to_string());
                let pct = h.get("pct").num().filter(|_| role != "pump" || mode == "fixed" || mode == "dry-run");
                let [big, turns] = if role == "pump" { [self.pump_ink("fans", row, h, l.inks()); 2] } else { self.fan_inks("fans", row, pct, h.get("rpm").num(), false, l.inks()).1 };
                // the arc = the percent set (of full speed), the rpm inside it, the percent in the gap under it
                let ctr = pos2(r.right() - 38.0, r.center().y);
                dial(p, ctr, pct.unwrap_or(0.0) / 100.0, l.text.gamma_multiply(0.12), big);
                p.text(ctr - vec2(0.0, 5.0), Align2::CENTER_CENTER, rpm.as_deref().unwrap_or("-"), semi(17.0), turns);
                // the unit belongs to its number
                p.text(ctr + vec2(0.0, 10.0), Align2::CENTER_CENTER, "rpm", FontId::proportional(10.0), turns);
                let under = pct.map(|v| format!("{}%", net::rint(v))).unwrap_or("Board".into());
                p.text(ctr + vec2(0.0, 29.0), Align2::CENTER_CENTER, &under, FontId::proportional(12.0), if pct.is_some() { big } else { l.dim });
                let set = match pct {
                    Some(v) => format!(", {}% set{}", net::rint(v), if mode == "dry-run" { " (dry run)" } else { "" }),
                    None => ", speed set by the board".into(),
                };
                let note = h.get("note").text();
                let t = format!("{name}: {words}{}{set}{}. Role from {}.", rpm.as_ref().map(|r| format!(", {r} rpm")).unwrap_or_default(), if note.is_empty() { String::new() } else { format!(". {note}") }, h.get("roleWhy").text());
                resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, &t));
                let (a, b) = (rpm.as_ref().map_or(String::new(), |r| format!("{r} rpm")), pct.map_or(String::new(), |v| format!("{}%", net::rint(v))));
                resp.on_hover_text(light(self.tint_read(&format!("fans {row} tip"), &Self::follows(h), &t, l.text, 13.0), &[(&a, turns), (&b, big)]));
            }
            if !empty.is_empty() {
                ui.add(Label::new(self.dim(format!("Empty headers (never written): {}", empty.join(", ")))).wrap());
            }
            if !st.fresh() {
                ui.label(self.dim(format!("Last status at {}: the fan task is not running", st.j.get("at").text().get(11..19).unwrap_or("-"))));
            }
            self.even(ui);
        });
    }
    fn plot(&mut self, ui: &mut Ui, s: Plot) -> Option<(usize, Option<(f64, f64)>)> {
        let l = self.look;
        let w = ui.available_width();
        let (r, resp) = ui.allocate_exact_size(vec2(w, s.height), if s.edit { Sense::click_and_drag() } else { Sense::hover() });
        let p = ui.painter();
        let left = if s.unit == "rpm" { 42.0 } else { 34.0 };
        let a = Rect::from_min_max(pos2(r.left() + left, r.top() + 30.0), pos2(r.right() - 10.0, r.bottom() - 38.0));
        let (x0, x1) = (30.0, 100.0);
        let px = |t: f64| a.left() + ((t.clamp(x0, x1) - x0) / (x1 - x0)) as f32 * a.width();
        let py = |v: f64| a.bottom() - ((v.clamp(s.lo, s.hi) - s.lo) / (s.hi - s.lo).max(1.0)) as f32 * a.height();
        let heat = |t: f64| l.band(self.hottest(&s.of, t));
        let f = FontId::proportional(12.0);
        p.text(pos2(a.left() - 6.0, r.top() + 20.0), Align2::RIGHT_BOTTOM, s.unit, f.clone(), l.dim);
        for t in &s.ticks {
            p.line_segment([pos2(a.left(), py(*t)), pos2(a.right(), py(*t))], Stroke::new(1.0, l.text.gamma_multiply(0.10)));
            p.text(pos2(a.left() - 8.0, py(*t)), Align2::RIGHT_CENTER, net::g(*t), f.clone(), l.dim);
        }
        let step = if a.width() < 260.0 { 20 } else { 10 };
        for t in (30..=100).step_by(step) {
            p.text(pos2(px(t as f64), a.bottom() + 8.0), Align2::CENTER_TOP, t.to_string(), f.clone(), heat(t as f64));
        }
        p.text(pos2(a.center().x, r.bottom()), Align2::CENTER_BOTTOM, &s.x_title, f.clone(), l.dim);
        let mut used: Vec<Rect> = vec![];
        let back = if self.open && !s.edit && s.height < 220.0 { l.panel } else { l.card };
        if !s.pts.is_empty() {
            let mut v = vec![pos2(a.left(), py(on_curve(s.pts, x0)))];
            v.extend(s.pts.iter().filter(|q| q.0 > x0 && q.0 < x1).map(|q| pos2(px(q.0), py(q.1))));
            v.push(pos2(a.right(), py(on_curve(s.pts, x1))));
            // no label sits on the curve
            for w in v.windows(2) {
                for k in 0..=12 {
                    used.push(Rect::from_center_size(w[0].lerp(w[1], k as f32 / 12.0), vec2(6.0, 6.0)));
                }
            }
            // the curve in the colours of the temperatures it passes: cut in half-degree steps, one line per colour
            let mut ts: Vec<f64> = (0..=140).map(|k| x0 + k as f64 * 0.5).chain(s.pts.iter().map(|q| q.0).filter(|t| (x0..=x1).contains(t))).collect();
            ts.sort_by(f64::total_cmp);
            let at = |t: f64| pos2(px(t), py(on_curve(s.pts, t)));
            let mut run = (heat(x0), vec![at(x0)]);
            for w in ts.windows(2) {
                let c = heat(w[0]);
                if c != run.0 {
                    let done = std::mem::replace(&mut run, (c, vec![at(w[0])]));
                    p.add(Shape::line(done.1, Stroke::new(2.5, done.0)));
                }
                run.1.push(at(w[1]));
            }
            p.add(Shape::line(run.1, Stroke::new(2.5, run.0)));
        }
        if let Some((v, _)) = &s.run {
            let v: Vec<Pos2> = v.iter().map(|q| pos2(px(q.0), py(q.1))).collect();
            used.extend(v.iter().step_by(4).map(|q| Rect::from_center_size(*q, vec2(6.0, 6.0))));
            p.extend(Shape::dashed_line(&v, Stroke::new(1.5, l.text), 6.0, 4.0));
        }
        let place = |used: &mut Vec<Rect>, t: String, c: Color32, spots: &[(Pos2, Align2)]| {
            let plain = if c == l.faint { c } else { l.text };
            let values: Vec<(&str, Color32)> = tone::numbers(&t).into_iter().map(|v| (v, c)).collect();
            let j = light(LayoutJob::simple_singleline(t.clone(), FontId::proportional(12.0), plain), &values);
            let g = p.layout_job(j);
            for (q, al) in spots {
                let b = al.anchor_size(*q, g.size());
                if r.contains_rect(b) && !used.iter().any(|u| u.intersects(b)) {
                    used.push(b);
                    p.rect_filled(b.expand2(vec2(3.0, 0.0)), 0.0, back);
                    p.galley(b.min, g, c);
                    return;
                }
            }
        };
        for (i, q) in s.pts.iter().enumerate().filter(|q| (x0..=x1).contains(&q.1 .0)) {
            let c = pos2(px(q.0), py(q.1));
            p.circle(c, 4.5, heat(q.0), Stroke::new(1.5, l.card));
            place(&mut used, (i + 1).to_string(), l.dim, &[(c - vec2(0.0, 8.0), Align2::CENTER_BOTTOM), (c + vec2(8.0, 4.0), Align2::LEFT_TOP)]);
        }
        if let Some(t) = s.now {
            let x = px(t);
            let read = self.temp_ink(&format!("{} now", s.place), &self.hot_key(&s.of), Some(t), 1, l.inks()).1;
            for k in 0..((a.height() / 7.0) as i32) {
                let y = a.top() + k as f32 * 7.0;
                p.line_segment([pos2(x, y), pos2(x, (y + 4.0).min(a.bottom()))], Stroke::new(1.0, l.dim));
            }
            place(&mut used, format!("{} {}", if s.avg { "average" } else { "now" }, t1(t)), read, &[(pos2(x + 4.0, a.top() - 4.0), Align2::LEFT_BOTTOM), (pos2(x - 4.0, a.top() - 4.0), Align2::RIGHT_BOTTOM)]);
            // the line of the speed set lies under every label
            if let Some((v, ..)) = &s.set {
                let y = py(*v);
                for k in 0..((a.width() / 7.0) as i32) {
                    let q = a.left() + k as f32 * 7.0;
                    p.line_segment([pos2(q, y), pos2((q + 4.0).min(a.right()), y)], Stroke::new(1.0, l.ring));
                }
            }
            if let Some((v, t, ink)) = &s.curve_now {
                let c = pos2(x, py(*v));
                p.circle(c, 5.0, read, Stroke::new(1.5, l.card));
                place(&mut used, t.clone(), *ink, &[(c + vec2(9.0, 0.0), Align2::LEFT_CENTER), (c - vec2(9.0, 0.0), Align2::RIGHT_CENTER), (c + vec2(9.0, 14.0), Align2::LEFT_CENTER)]);
            }
            if let Some((v, t, ink)) = &s.set {
                let c = pos2(x, py(*v));
                p.circle(c, 6.0, read, Stroke::new(3.0, l.ring));
                place(&mut used, t.clone(), *ink, &[(c + vec2(11.0, 5.0), Align2::LEFT_TOP), (c + vec2(-11.0, -5.0), Align2::RIGHT_BOTTOM), (c + vec2(-11.0, 5.0), Align2::RIGHT_TOP), (c + vec2(11.0, -5.0), Align2::LEFT_BOTTOM)]);
            }
        }
        if let Some((v, t)) = &s.run {
            let at = |t: f64| pos2(px(t), py(on_curve(v, t)));
            place(&mut used, t.clone(), l.text, &[(at(80.0) + vec2(12.0, 8.0), Align2::LEFT_TOP), (at(88.0) + vec2(4.0, 8.0), Align2::LEFT_TOP), (at(74.0) + vec2(12.0, 8.0), Align2::LEFT_TOP), (at(40.0) + vec2(0.0, -8.0), Align2::LEFT_BOTTOM), (at(92.0) + vec2(0.0, -8.0), Align2::CENTER_BOTTOM)]);
        }
        let words = format!("Fan curve, {} points: {}{}", s.pts.len(), s.pts.iter().map(|q| format!("{} °C {} {}", net::g(q.0), net::g(q.1), s.unit)).collect::<Vec<_>>().join(", "), s.set.as_ref().map(|x| format!("; now {}", x.1)).unwrap_or_default());
        let words = words + &s.run.as_ref().map(|x| format!("; dashed: {}", x.1)).unwrap_or_default();
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, &words));
        if !s.edit {
            return None;
        }
        // drag a point, double-click adds one, right-click removes one
        let at = |q: Pos2| (net::away(x0 + ((q.x - a.left()) / a.width()) as f64 * (x1 - x0)).clamp(x0, x1), (net::away((s.lo + ((a.bottom() - q.y) / a.height()) as f64 * (s.hi - s.lo)) / 100.0) * 100.0).clamp(s.lo, s.hi));
        let q = resp.interact_pointer_pos()?;
        let near = s.pts.iter().enumerate().map(|(i, k)| (i, pos2(px(k.0), py(k.1)).distance(q))).filter(|x| x.1 < 16.0).min_by(|a, b| a.1.total_cmp(&b.1)).map(|x| x.0);
        if resp.drag_started() {
            self.drag = near;
        }
        if resp.dragged() {
            return self.drag.map(|i| (i, Some(at(q))));
        }
        if resp.drag_stopped() {
            self.drag = None;
        }
        if resp.double_clicked() && near.is_none() {
            return Some((usize::MAX, Some(at(q))));
        }
        if resp.secondary_clicked() {
            return near.map(|i| (i, None));
        }
        None
    }
    fn curves_card(&mut self, ui: &mut Ui) {
        let Some(st) = self.live.status.clone() else { return self.curve_card(ui) };
        let hs: Vec<(usize, J)> = st.j.get("headers").items().into_iter().cloned().enumerate().filter(|(_, h)| ["software", "dry-run", "monitor", "default"].contains(&h.get("mode").text().as_str())).collect();
        if hs.is_empty() {
            return;
        }
        let this = std::cell::RefCell::new(&mut *self);
        let look = this.borrow().look;
        Frame::NONE.fill(look.card).corner_radius(8).inner_margin(Margin::symmetric(16, 14)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(G_CURVE).font(icon(16.0)).color(look.text));
                ui.label(RichText::new("Fan curves").font(semi(18.0)).color(look.text));
            });
            let full = ui.available_width();
            let cols = if full >= 640.0 { 2 } else { 1 };
            let w = (full - 24.0 * (cols - 1) as f32) / cols as f32;
            for r in hs.chunks(cols) {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 24.0;
                    for (row, h) in r {
                        ui.allocate_ui_with_layout(vec2(w, 0.0), Layout::top_down(Align::LEFT), |ui| {
                            ui.set_width(w);
                            this.borrow_mut().header_plot(ui, *row, h, None, None, true);
                        });
                    }
                });
                ui.add_space(4.0);
            }
        });
        ui.add_space(12.0);
    }
    fn header_plot(&mut self, ui: &mut Ui, row: usize, h: &J, edited: Option<&Curve>, limits: Option<(f64, f64)>, title: bool) {
        let src: Vec<String> = h.get("source").items().iter().map(|s| s.text()).collect();
        let sw = self.source_word(&src);
        let own: Curve = h.get("curve").items().iter().filter_map(|p| Some((p.arr().first()?.num()?, p.arr().get(1)?.num()?))).collect();
        let (lo, hi) = limits.unwrap_or((h.get("minPct").num().unwrap_or(0.0), h.get("maxPct").num().unwrap_or(100.0)));
        // drawn as it is driven: each point between the fan's own min and max
        let shown: Curve = edited.unwrap_or(&own).iter().map(|p| (p.0, p.1.min(hi).max(lo))).collect();
        let pts = &shown;
        let same = edited.is_none_or(|e| *e == own) && limits.is_none_or(|l| Some(l.0) == h.get("minPct").num() && Some(l.1) == h.get("maxPct").num());
        let (t, pct, rpm) = (h.get("sourceTemp").num(), h.get("pct").num(), h.get("rpm").num());
        let place = format!("chart {row}");
        let ink = self.fan_inks(&place, row, pct, rpm, false, self.look.inks()).1[0];
        if title {
            ui.label(RichText::new(h.get("name").text()).font(semi(14.0)).color(self.look.text));
            let sm = h.get("smoothTemp").num().map(|s| format!(" (smoothed {})", t1(s))).unwrap_or_default();
            let mut j = self.tint_read(&format!("{place} title"), &Self::follows(h), &format!("{}, follows {sw}{}", role_word(&h.get("role").text()), t.map(|t| format!(", now {}{sm}", t1(t))).unwrap_or_default()), self.look.dim, 13.0);
            j.append(&pct.map(|p| format!(", set {}%", net::rint(p))).unwrap_or(", board control".into()), 0.0, TextFormat { font_id: FontId::proportional(13.0), color: self.look.dim, ..Default::default() });
            let j = light(j, &[(&pct.map_or(String::new(), |p| format!("{}%", net::rint(p))), ink)]);
            ui.add(Label::new(j).wrap());
        }
        let cap = |s: &str| s.chars().next().map(|c| c.to_uppercase().collect::<String>() + &s[c.len_utf8()..]).unwrap_or_default();
        let set = pct.map(|p| (p, format!("{}% set{}", net::rint(p), rpm.map(|r| format!(" ({} rpm actual)", net::rint(r))).unwrap_or_default()), ink));
        let cn = h.get("curvePct").num().filter(|c| same && Some(*c) != pct).map(|c| (c, format!("curve {}%", net::rint(c)), self.ask_ink(&place, row, Some(c))));
        let of = Self::follows(h);
        self.plot(ui, Plot { pts, of, lo: 0.0, hi: 100.0, ticks: vec![0.0, 25.0, 50.0, 75.0, 100.0], unit: "%", x_title: format!("{} (°C)", cap(&sw)), now: t, avg: false, place, set, curve_now: cn, run: None, edit: false, height: if title { 220.0 } else { 210.0 } });
        let why = h.get("heldWhy").text();
        if same && !why.is_empty() {
            ui.add(Label::new(self.tint_of(&Self::follows(h), &format!("{}.", cap(&why)), self.look.dim, 13.0)).wrap());
        }
    }
    /// the first row of what the fan task reports: a laptop's one fan
    fn lap_row(&self) -> J {
        self.live.auto.j.get("fans").items().first().filter(|_| self.live.auto.fresh).cloned().cloned().unwrap_or_default()
    }
    /// what the running profile and learning do to its curve
    fn lap_run(&self) -> Run {
        let p = self.live.profiles.prof(&self.live.active()).laptop;
        let (lo, hi) = self.was.span();
        let min = hi.min(lo.max(p.min.unwrap_or(lo)));
        Run { shift: p.shift, off: p.offset, trim: self.lap_row().get("trimRpm").num().unwrap_or(0.0), min, max: min.max(hi.min(p.max.unwrap_or(hi))) }
    }
    /// the speed set: the fan's own one can be a little off it, or still on its way
    fn lap_set(&self) -> Option<f64> {
        if !self.has().is_empty() {
            return None;
        }
        let r = self.lap_row();
        r.get("setRpm").num().or(r.get("rpm").num().filter(|_| r.get("mode").text() != "thinkpad"))
    }
    /// the speed the curve asks for now: the fan task's own number, so the chart and the sentence never differ
    fn lap_curve(&self, now: Option<f64>) -> Option<f64> {
        if let Some(c) = state::curve(&self.live.auto, &self.live.log) {
            return Some(c);
        }
        // a fan task before 2.3.0 that gives no reason is on its curve
        if state::reported(&self.live.auto, &self.live.log) && state::why(&self.live.auto, &self.live.log).is_empty() && self.lap_row().get("mode").text() != "none" {
            if let Some(r) = self.lap_set() {
                return Some(r);
            }
        }
        let pts = self.was.curve_of(&self.live.active());
        now.filter(|_| pts.len() > 1).map(|t| net::rint(self.lap_run().at(pts, t) / 100.0) * 100.0)
    }
    /// what makes the speed another one than the curve that is drawn
    fn lap_by(&self, r: &Run) -> String {
        let prof = self.live.profiles.prof(&self.live.active()).laptop;
        let set = r.shift != 0.0 || r.off != 0.0 || prof.min.is_some() || prof.max.is_some();
        let mut v = vec![];
        if r.trim != 0.0 {
            v.push(format!("learned {} rpm", net::signed(r.trim)));
        }
        if set {
            v.push(format!("profile {}", self.live.active()));
        }
        v.join(", ")
    }
    /// the sentence under the chart: what the fan does now, and why. "" = said elsewhere on the page
    fn lap_line(&self, now: Option<f64>) -> String {
        let (a, l) = (&self.live.auto, &self.live.log);
        if state::untried(l).is_some() {
            return String::new();
        }
        let (row, mut w) = (self.lap_row(), state::why(a, l));
        let silent = l.state != "exit" && state::no_answer(a, l, win::now()) && !matches!(self.has(), "laptop" | "other");
        if !silent && !state::reported(a, l) {
            return if l.state == "exit" || l.last.is_empty() { "Fan control is off, so this curve does not run now." } else { "Fan control has said nothing for a while, so this can be old." }.into();
        }
        if !silent && row.get("mode").text() == "none" {
            return "This app only watches here: it sets no fan, so the fan does not follow this curve.".into();
        }
        let steady = w.is_empty();
        if steady {
            let Some(c) = self.lap_curve(now) else { return String::new() };
            let r = self.lap_run();
            let d = now.map(|t| c - on_curve(self.was.curve_of(&self.live.active()), t)).filter(|d| d.abs() >= 100.0 && !self.lap_by(&r).is_empty());
            w = match d {
                Some(d) if r.trim < 0.0 && d < 0.0 => format!("Steady: {} rpm, less than the curve drawn, as it stays cool enough ({})", net::g(c), self.lap_by(&r)),
                Some(d) => format!("Steady: {} rpm, {} than the curve drawn ({})", net::g(c), if d < 0.0 { "less" } else { "more" }, self.lap_by(&r)),
                None => format!("Steady: {} rpm, as the curve asks", net::g(c)),
            };
        }
        // the speed the fan really has: never exactly the one set, and a big change takes it up to a minute
        if let (false, Some(set), Some(real)) = (silent, self.lap_set(), self.now()[3]) {
            let d = real - set;
            let blade = row.get("mode").text() == "razer";
            if blade && d <= -150.0 {
                w += &format!(". The fan itself is at {}: it needs up to a minute, or the laptop allows no more in this power mode", net::rint(real));
            } else if blade && d >= 150.0 {
                w += &format!(". The fan itself is still at {}: it needs up to a minute", net::rint(real));
            } else if steady && d.abs() >= 50.0 {
                w += &format!(". The fan itself turns at {}{}", net::rint(real), if blade { ", close enough" } else { "" });
            }
        }
        w[..1].to_uppercase() + &w[1..] + "."
    }
    /// the one rpm curve (a laptop, a monitor-only PC): the chart is the editor. It is the curve of the profile that runs,
    /// or the base curve when that profile has none of its own
    fn curve_card(&mut self, ui: &mut Ui) {
        let look = self.look;
        let who = self.live.active();
        let own = self.form.has_own(&who);
        // another profile took over: a point held now is one of the other curve
        let of = if own { who.clone() } else { String::new() };
        if self.drag_of != of {
            self.drag = None;
            self.drag_of = of;
        }
        let (c, g, rpm) = self.fan_now();
        let n = net::rint(self.was.num("avgSamples"));
        let avg = self.glanced().is_none() && n > 1.0 && self.now()[2].is_some();
        let now = self.now()[2].or(match (c, g) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        });
        let (lo, hi) = self.form.span();
        let mut curve = self.form.curve_of(&who).clone();
        let mut hit = None;
        let run = self.lap_run();
        let saved = self.was.curve_of(&who).clone();
        let runs: Curve = (0..=140).map(|k| 30.0 + k as f64 * 0.5).map(|t| (t, run.at(&saved, t))).collect();
        let edited = curve != saved;
        let differs = saved.len() > 1 && runs.iter().any(|q| (q.1 - on_curve(&curve, q.0).clamp(lo, hi)).abs() >= 50.0);
        let label = if edited { "runs until you save".to_string() } else { self.lap_by(&run) };
        Frame::NONE.fill(look.card).corner_radius(8).inner_margin(Margin::symmetric(16, 14)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(G_CURVE).font(icon(16.0)).color(look.text));
                ui.label(RichText::new("Fan curve").font(semi(18.0)).color(look.text));
            });
            let whose = if own { format!("The curve of profile {who}. ") } else { String::new() };
            ui.add(Label::new(self.dim(format!("{whose}Drag a point to move it, double-click to add one, right-click to remove one. Settings, Fan curve has the numbers."))).wrap());
            let (a, b, st) = rpm_axis(lo, hi, rpm);
            let cn = self.lap_curve(now);
            let pc = |r: f64| r * 100.0 / self.was.num("maxRpm").max(1.0);
            let ink = self.fan_inks("chart", 0, rpm.map(pc), rpm, self.set_only(), look.inks()).1[0];
            let ask = self.ask_ink("chart", 0, cn.map(pc));
            hit = self.plot(ui, Plot {
                pts: &curve, of: vec!["cpu".into()], lo: a, hi: b, ticks: (0..=((b - a) / st) as usize).map(|i| a + st * i as f64).collect(), unit: "rpm", x_title: "Hotter of CPU and GPU, averaged (°C)".into(), now, avg, place: "chart".into(),
                set: rpm.map(|r| (r, format!("{} {} rpm", if self.set_only() { "set" } else { "fan" }, net::rint(r)), ink)), curve_now: cn.filter(|c| rpm.is_none_or(|r| (r - c).abs() >= 50.0)).map(|c| (c, format!("curve {} rpm", net::g(c)), ask)), run: differs.then(|| (runs.clone(), label.clone())), edit: true, height: 300.0,
            });
            if differs {
                ui.add(Label::new(self.dim(if edited { "Dashed line: what runs until you save.".to_string() } else { format!("Dashed line: what really runs ({label}).") })).wrap());
            }
            if let (true, Some(t)) = (avg, now) {
                ui.add(Label::new(self.tint_read("chart average", &["cpu".into(), "gpu".into()], &format!("The {} the average of the last {n} readings, {}. The cards show the newest reading.", if self.has().is_empty() { "fan follows" } else { "curve goes by" }, t1(t)), look.dim, 13.0)).wrap());
            }
            let w = self.lap_line(now);
            if !w.is_empty() {
                ui.add(Label::new(RichText::new(w).color(look.text).size(14.0)).wrap());
            }
            self.even(ui);
        });
        ui.add_space(12.0);
        match hit {
            Some((usize::MAX, Some(p))) if curve.len() < 16 && !curve.iter().any(|q| q.0 == p.0) => {
                curve.push((p.0, p.1.clamp(lo, hi)));
                curve.sort_by(|a, b| a.0.total_cmp(&b.0));
            }
            Some((i, Some(p))) if i < curve.len() => curve[i] = (p.0, p.1.clamp(lo, hi)),
            Some((i, None)) if curve.len() > 2 && i < curve.len() => {
                curve.remove(i);
            }
            _ => return,
        }
        self.form.set_curve(&who, curve);
    }
    fn temps_card(&self, ui: &mut Ui) {
        let Some(st) = &self.live.status else { return };
        let mut ts = st.j.get("temps").items();
        // what the fans follow first
        ts.sort_by_key(|t| ["cpu", "gpu", "board"].iter().position(|k| t.get("key").text() == *k).unwrap_or(3));
        if ts.is_empty() {
            return;
        }
        self.card(ui, G_TEMPS, "Temperatures", |ui| {
            let l = &self.look;
            let full = ui.available_width();
            // a column is as wide as the longest name, so no name is cut
            let need = ts.iter().map(|t| ui.painter().layout_no_wrap(temp_name(&t.get("key").text(), &t.get("name").text()), FontId::proportional(13.0), l.dim).size().x.ceil() + 1.0).fold(124.0, f32::max).min(full);
            let cols = ((full + 8.0) / (need + 8.0)).floor().max(1.0) as usize;
            let w = ((full + 8.0) / cols as f32 - 8.0).min(need.max(150.0));
            for r in ts.chunks(cols) {
                ui.horizontal(|ui| {
                    for t in r {
                        // two parts can have one key
                        let n = ts.iter().position(|x| std::ptr::eq(*x, *t)).unwrap_or(0);
                        let (k, v) = (t.get("key").text(), t.get("value").num());
                        let (tone, c) = self.temp_ink(&format!("temps {n}"), &k, v, 1, l.inks());
                        let word = match tone { Tone::Grey => "No reading", Tone::Blue => "Cool", Tone::White => "Normal", Tone::Orange => "Warm", Tone::Red => "Hot" };
                        let value = v.map_or("-".into(), t1);
                        let n = temp_name(&k, &t.get("name").text());
                        let (q, resp) = ui.allocate_exact_size(vec2(w, 60.0), Sense::hover());
                        let p = ui.painter();
                        p.text(q.min, Align2::LEFT_TOP, &value, semi(18.0), c);
                        let g = p.layout_job(LayoutJob { wrap: egui::text::TextWrapping { max_width: w, max_rows: 1, ..Default::default() }, ..LayoutJob::simple_singleline(n.clone(), FontId::proportional(13.0), l.dim) });
                        p.galley(q.min + vec2(0.0, 25.0), g, l.dim);
                        p.text(q.min + vec2(0.0, 41.0), Align2::LEFT_TOP, word, FontId::proportional(12.0), c);
                        let s = format!("{n} {value}, {word}. Source key: {k}");
                        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, &s));
                        // what was read, and the word it has here
                        resp.on_hover_text(light(job(&[(&s, FontId::proportional(13.0), l.text)]), &[(&value, c), (word, c)]));
                    }
                });
            }
        });
    }
    /// A Razer laptop nobody tried yet: what the fan task says about it, and the switch that lets this app drive its fans. The same
    /// place takes that back. Nothing for a laptop on the list
    pub(super) fn drive_place(&mut self, ui: &mut Ui) {
        let named = state::named(&self.live.cfg);
        if !self.live.log.backend.is_empty() {
            self.drive = state::drive(&self.live.log, named, self.has());
        }
        let Some(d) = self.drive.clone() else { return };
        let l = self.look;
        let mut on = named;
        let hit = Frame::NONE.fill(l.card).corner_radius(8).inner_margin(Margin::symmetric(16, 14)).show(ui, |ui| {
            // the switch stays near its name in a wide window
            ui.set_width(ui.available_width().min(640.0));
            ui.add(Label::new(RichText::new(&d.text).color(l.text).size(14.0)).wrap());
            if !d.switch {
                return false;
            }
            ui.add_space(6.0);
            let about = self.small(if d.new { "Nobody has tried this model yet, so look at the temperatures now and then at first." } else { "Off leaves the fans to the laptop." });
            toggle_line(&l, ui, crate::razer::SWITCH, about, &mut on, !self.busy)
        });
        ui.add_space(8.0);
        if hit.inner {
            self.let_drive(ui.ctx(), on);
        }
    }
    fn let_drive(&mut self, ctx: &Context, on: bool) {
        match store::save_with(&self.cfg, |_| Ok(vec![edit("backend", if on { "razer" } else { "auto" })])) {
            Ok(_) => {
                self.live = Live::read(&self.cfg);
                self.act(ctx, "Saved, restarting the fan task", sys::apply);
            }
            Err(e) => self.status = format!("Not saved: {e}"),
        }
    }
    fn dashboard(&mut self, ui: &mut Ui) {
        let l = self.look;
        for t in [self.load_error.clone(), if self.bar_height() > 0.0 { String::new() } else { self.status.clone() }] {
            if !t.is_empty() {
                ui.add(Label::new(self.tint(&t, l.dim, 14.0)).wrap());
            }
        }
        if let Some(r) = self.glanced().filter(|r| !r.note.is_empty()) {
            ui.add(Label::new(self.tint(&r.note, l.dim, 14.0)).wrap());
        }
        ui.add_space(4.0);
        self.drive_place(ui);
        self.health(ui);
        self.stats(ui);
        // a wide window: the profile beside the fans of a desktop, beside the one curve of a laptop
        let desk = self.per_header();
        if ui.available_width() >= PAIR {
            ui.scope(|ui| {
                let gap = std::mem::replace(&mut ui.spacing_mut().item_spacing.x, 12.0);
                ui.columns(2, |c| {
                    for c in c.iter_mut() {
                        c.spacing_mut().item_spacing.x = gap;
                    }
                    let left = Layout::top_down(Align::LEFT);
                    self.pair.set(Some(0));
                    c[0].with_layout(left, |ui| self.profile_card(ui));
                    self.pair.set(Some(1));
                    c[1].with_layout(left, |ui| if desk { self.fans_card(ui) } else { self.curves_card(ui) });
                    self.pair.set(None);
                });
            });
            // the columns end with a gap of their own
            ui.add_space(-ui.spacing().item_spacing.y);
        } else {
            self.profile_card(ui);
            self.fans_card(ui);
        }
        if desk || ui.available_width() < PAIR {
            self.curves_card(ui);
        }
        self.temps_card(ui);
    }

    // ---- the Settings page ----
    fn field(&mut self, ui: &mut Ui, f: &'static Field) {
        let Some(i) = self.form.nums.iter().position(|x| x.0 == f.key) else { return };
        let name = if f.unit.is_empty() { f.label.to_string() } else { format!("{} ({})", f.label, f.unit) };
        let desc = f.tip;
        let mut v = self.form.nums[i].1;
        if self.num_line(ui, f.key, &name, desc, &mut v, f.min, f.max, f.step, true) {
            self.form.nums[i].1 = v;
        }
    }
    /// something here is not in the file yet
    fn dirty(&self) -> bool {
        self.form != self.was || (&self.games, &self.sw) != (&self.sw_was.0, &self.sw_was.1) || self.edit_body != self.body_was
    }
    fn bar_height(&self) -> f32 {
        if self.dirty() || !self.bad.is_empty() || self.open && !self.status.is_empty() { 52.0 } else { 0.0 }
    }
    /// the one Save of the window: what is not saved yet, or how the last save went
    fn save_bar(&mut self, ui: &mut Ui) {
        if self.bar_height() == 0.0 {
            return;
        }
        let l = self.look;
        let dirty = self.dirty() || !self.bad.is_empty();
        let mut errs: Vec<String> = self.form.errors().into_iter().map(|e| e.1).collect();
        if self.edit_body != self.body_was {
            errs.extend(store::profile_errors(&self.edit_body));
        }
        if !self.bad.is_empty() {
            errs.insert(0, "A box holds no number".into());
        }
        // the reason of a save that failed goes with the next edit
        if self.failed.as_ref().is_some_and(|f| *f != self.tried()) {
            self.failed = None;
            self.status.clear();
        }
        let (t, c) = if !dirty {
            (self.status.clone(), l.dim)
        } else if let Some(e) = errs.first() {
            (e.clone(), l.error)
        } else if self.failed.is_some() {
            (self.status.clone(), l.error)
        } else {
            ("Not saved yet".into(), l.text)
        };
        ui.separator();
        ui.allocate_ui_with_layout(vec2(ui.available_width() - 6.0, 34.0), Layout::right_to_left(Align::Center), |ui| {
            if dirty {
                let on = self.dirty() && errs.is_empty() && !self.busy && self.load_error.is_empty();
                let b = Button::new(glyph_text(G_SAVE, "Save", if on { l.on_accent } else { l.faint }, 14.0)).fill(if on { l.accent } else { l.control });
                let b = ui.add_enabled(on, b);
                b.widget_info(|| WidgetInfo::labeled(Role::Button, on, "Save"));
                if b.clicked() {
                    self.save(ui.ctx());
                }
                if self.button(ui, G_UNDO, "Revert", true).clicked() {
                    self.revert(ui.ctx());
                }
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(Label::new(RichText::new(&t).color(c)).truncate()).on_hover_text(&t);
            });
        });
    }
    fn tried(&self) -> Tried {
        (self.form.clone(), self.edit_body.clone(), self.games.clone(), self.sw.clone())
    }
    fn revert(&mut self, ctx: &Context) {
        let (n, h) = (self.edit_name.clone(), self.header);
        self.fresh_boxes(ctx);
        self.failed = None;
        self.load();
        self.pick_edit(&n);
        self.header = h.min(self.form.headers.len().saturating_sub(1));
        self.status.clear();
    }
    fn settings(&mut self, ui: &mut Ui) {
        let l = self.look;
        ui.horizontal(|ui| {
            if self.button(ui, G_BACK, "Back", true).clicked() || ui.input(|i| i.key_pressed(Key::Escape)) && !self.held {
                self.open = false;
            }
            ui.label(RichText::new("Settings").font(semi(22.0)).color(l.text));
        });
        // a laptop has one curve and no fan headers; where each fan runs its own curve the one curve drives nothing
        let fans = self.own_curves();
        let one = !fans;
        let tabs: Vec<_> = TABS.into_iter().filter(|t| (fans || t.0 != Tab::Fans) && (one || t.0 != Tab::Curve)).collect();
        if !tabs.iter().any(|t| t.0 == self.tab) {
            self.tab = if fans { Tab::Fans } else { Tab::Curve };
        }
        ui.add_space(4.0);
        let wide = ui.available_width() >= 700.0;
        if !wide {
            let w = (ui.available_width() / tabs.len() as f32).floor();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for t in &tabs {
                    self.nav(ui, t, vec2(w, 50.0), false);
                }
            });
        }
        let h = (ui.available_height() - self.bar_height()).max(100.0);
        let full = ui.available_width();
        ui.allocate_ui_with_layout(vec2(full, h), Layout::left_to_right(Align::Min), |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            if wide {
                ui.allocate_ui_with_layout(vec2(176.0, h), Layout::top_down(Align::LEFT), |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    for t in &tabs {
                        self.nav(ui, t, vec2(176.0, 38.0), true);
                    }
                });
                ui.add_space(20.0);
            }
            let w = ui.available_width();
            ui.allocate_ui_with_layout(vec2(w, h), Layout::top_down(Align::LEFT), |ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                ScrollArea::vertical().id_salt(("panel", self.tab as u8)).max_height(h).min_scrolled_height(h).auto_shrink([false, false]).show(ui, |ui| {
                    overview::follow(ui);
                    ui.set_width((ui.available_width() - 8.0).min(720.0));
                    if !self.load_error.is_empty() {
                        ui.add(Label::new(RichText::new(&self.load_error).color(l.error)).wrap());
                    }
                    let errs = self.form.errors();
                    // set here: a click in the list above has just picked it
                    self.page = Some(self.tab);
                    match self.tab {
                        Tab::General => self.tab_general(ui),
                        Tab::Profiles => self.tab_profiles(ui),
                        Tab::Fans => self.tab_fans(ui, &errs),
                        Tab::Curve => self.tab_curve(ui, &errs),
                        Tab::Advanced => self.tab_advanced(ui),
                        Tab::About => self.tab_about(ui),
                    }
                });
            });
        });
        self.save_bar(ui);
    }
    /// one section in the list at the left (wide), or in the row on top
    fn nav(&mut self, ui: &mut Ui, (t, n, g): &(Tab, &'static str, &'static str), size: Vec2, wide: bool) {
        let l = self.look;
        let (r, resp) = ui.allocate_exact_size(size, Sense::click());
        let on = self.tab == *t;
        let p = ui.painter();
        if on || resp.hovered() || resp.has_focus() {
            p.rect_filled(r.shrink(if wide { 0.0 } else { 1.0 }), 4.0, l.text.gamma_multiply(if on { 0.10 } else { 0.05 }));
        }
        let ink = if on { l.accent } else { l.text };
        if wide {
            if on {
                p.rect_filled(Rect::from_min_size(pos2(r.left(), r.center().y - 8.0), vec2(3.0, 16.0)), 2.0, l.accent);
            }
            p.text(pos2(r.left() + 24.0, r.center().y), Align2::CENTER_CENTER, g, icon(16.0), ink);
            p.text(pos2(r.left() + 44.0, r.center().y), Align2::LEFT_CENTER, n, if on { semi(14.0) } else { FontId::proportional(14.0) }, l.text);
        } else {
            p.text(r.center() - vec2(0.0, 9.0), Align2::CENTER_CENTER, g, icon(16.0), ink);
            p.text(r.center() + vec2(0.0, 13.0), Align2::CENTER_CENTER, n, FontId::proportional(if size.x < 62.0 { 10.0 } else { 12.0 }), l.text);
        }
        resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, *n));
        if resp.clicked() {
            self.tab = *t;
        }
    }
    /// everything not saved yet, whichever page it is on; what fails stays in its boxes
    fn save(&mut self, ctx: &Context) {
        let mut restart = false;
        // one write under one lock, onto the file as it is now
        let r = store::save_with(&self.cfg, |c| {
            let mut e = vec![];
            if self.edit_body != self.body_was {
                let set = store::Profiles::of(c);
                let b = store::patch(set.find(&self.edit_name).map(|p| &p.body).unwrap_or(&self.body_was), &self.body_was, &self.edit_body);
                let bad = store::profile_errors(&b);
                if !bad.is_empty() {
                    return Err(bad.join("; "));
                }
                e.push(store::profile_edit(c, &self.edit_name, b));
            }
            e.extend(self.switching(c));
            let set = store::Profiles::of(c);
            if let Some(o) = self.form.own.iter().find(|o| o.1 != o.2 && set.prof(&o.0).laptop.curve.is_none()) {
                return Err(format!("profile {} has no curve of its own any more; press Revert", o.0));
            }
            let f = self.form.edits(&self.was, c);
            // the fan task reads headers and profiles again by itself and never reads the colours; the other keys only when it
            // starts
            restart = f.iter().any(|x| x.0[0] != "headers" && x.0[0] != "profiles" && !FIELDS.iter().any(|f| f.group == store::COLOURS && f.key == x.0[0]));
            e.extend(f);
            Ok(e)
        });
        if let Err(e) = r {
            self.status = format!("Not saved: {e}");
            self.failed = Some(self.tried());
            return;
        }
        self.failed = None;
        if let Ok(c) = store::load(&self.cfg) {
            self.form = Form::of(&c);
        }
        self.was = self.form.clone();
        self.header = self.header.min(self.form.headers.len().saturating_sub(1));
        self.live = Live::read(&self.cfg);
        self.load_switching();
        let n = self.edit_name.clone();
        self.pick_edit(&n);
        self.status = "Saved.".into();
        // also when the fan program runs without its task: it would go on with the old settings
        if restart && self.live_cfg && (self.task.running() || sys::runs_apart()) {
            self.act(ctx, "Saved, restarting the fan task", sys::apply);
        }
    }
    fn tab_curve(&mut self, ui: &mut Ui, errs: &[(usize, String)]) {
        let look = self.look;
        let run = self.live.active();
        let of = |n: &str| if self.form.has_own(n) { n.to_string() } else { String::new() };
        let (who, runs) = (of(self.curve_pick.as_deref().unwrap_or(&run)), of(&run));
        if self.points_of != who {
            // another curve stands in the boxes now
            self.points_of = who.clone();
            self.fresh_boxes(ui.ctx());
        }
        let d = self.dim("How fast the fan runs at each temperature (the hotter of CPU and GPU, averaged). 2 to 16 points, each hotter than the one before.");
        group(&look, ui, "Points", d, |ui| {
            if !self.form.own.is_empty() {
                let keys: Vec<String> = self.form.own.iter().map(|o| o.0.clone()).chain([String::new()]).collect();
                let names: Vec<String> = keys.iter().map(|k| format!("{}{}", if k.is_empty() { "Base curve" } else { k }, if *k == runs { " (runs now)" } else { "" })).collect();
                let cur = keys.iter().position(|k| *k == who).map(|i| names[i].clone()).unwrap_or_default();
                if let Some(i) = line(&look, ui, "Curve of", "A profile with no curve of its own runs the base curve.", |ui| self.combo(ui, "whose", "Curve of", &cur, &names, CTL)) {
                    self.curve_pick = Some(keys[i].clone());
                }
            }
            self.curve_points(ui, errs, &who)
        });
        self.hold(ui);
    }
    /// the heads of the two number columns of a curve
    fn point_head(&self, ui: &mut Ui, unit: &str) {
        // the row: its number, two boxes, the button that removes it, three gaps
        let w = ((ui.available_width() - 16.0 - 3.0 * 6.0 - 40.0) / 2.0).floor().clamp(90.0, 116.0);
        self.point_w.set(w);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.add_space(16.0 + 6.0);
            for t in ["Temp (°C)", unit] {
                ui.add_sized(vec2(w, 16.0), Label::new(self.small(t)));
            }
        });
    }
    /// `who`: the profile whose own curve it is, "" = the base curve
    fn curve_points(&mut self, ui: &mut Ui, errs: &[(usize, String)], who: &str) {
        let look = self.look;
        let own = self.form.own_errors(who);
        let errs = if who.is_empty() { errs } else { &own };
        let mut c = self.form.curve_of(who).clone();
        self.point_head(ui, "Speed (rpm)");
        let (lo, hi) = self.form.span();
        let mut del = None;
        for i in 0..c.len() {
            let mut p = c[i];
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.add_sized(vec2(16.0, 32.0), Label::new(RichText::new((i + 1).to_string()).color(look.dim)));
                self.number(ui, &format!("ct{i}"), &format!("Point {} temp", i + 1), &mut p.0, 30.0, 100.0, 1.0, true);
                self.number(ui, &format!("cr{i}"), &format!("Point {} rpm", i + 1), &mut p.1, lo, hi, 100.0, true);
                let r = ui.add_enabled(c.len() > 2, Button::new(RichText::new(G_TRASH).font(icon(14.0)).color(look.text)));
                r.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Remove point {}", i + 1)));
                if r.on_hover_text(format!("Remove point {}", i + 1)).clicked() {
                    del = Some(i);
                }
            });
            c[i] = p;
            for e in errs.iter().filter(|e| e.0 == i + 1) {
                ui.add(Label::new(RichText::new(&e.1).color(look.error).size(12.0)).wrap());
            }
        }
        if let Some(i) = del {
            c.remove(i);
            self.fresh_boxes(ui.ctx());
        }
        if self.button(ui, G_ADD, "Add point", c.len() < 16).clicked() {
            let l = *c.last().unwrap_or(&(50.0, lo));
            if l.0 < 100.0 {
                c.push(((l.0 + 5.0).min(100.0), l.1.max(lo)));
            }
        }
        ui.add_space(6.0);
        ui.label(RichText::new("Start from a ready curve").color(look.text));
        ui.horizontal(|ui| {
            for (k, s) in store::STARTS.iter().enumerate() {
                if ui.button(s.0).clicked() {
                    c = store::start_curve(k, lo, hi);
                    self.fresh_boxes(ui.ctx());
                }
            }
        });
        ui.add_space(6.0);
        CollapsingHeader::new("Presets").default_open(self.headless).show(ui, |ui| {
            ui.label(self.small("Built in"));
            ui.horizontal(|ui| {
                ui.label(store::WORK);
                if ui.button("Load").clicked() {
                    self.fresh_boxes(ui.ctx());
                    for (p, v) in store::work_edits() {
                        match (p[0].as_str(), &v) {
                            ("curve", _) => c = v.items().iter().map(|q| (q.arr()[0].num().unwrap(), q.arr()[1].num().unwrap())).collect(),
                            (k, J::Num(n, _)) => {
                                if let Some(x) = self.form.nums.iter_mut().find(|x| x.0 == k) {
                                    x.1 = *n;
                                }
                            }
                            (k, _) => {
                                if let Some(x) = self.form.on.iter_mut().find(|x| x.0 == k) {
                                    x.1 = true;
                                }
                            }
                        }
                    }
                    self.preset_note = "Loaded: Save writes it.".into();
                }
            });
            ui.label(self.small("Your own"));
            for (n, v) in store::presets(&self.cfg) {
                ui.horizontal(|ui| {
                    ui.add(Label::new(&n).truncate());
                    if ui.button("Load").clicked() {
                        c = v.clone();
                        self.fresh_boxes(ui.ctx());
                        self.preset_note = format!("{n} loaded: Save writes it.");
                    }
                    if ui.button("Delete").clicked() {
                        store::delete_preset(&self.cfg, &n);
                        self.preset_note = format!("{n} deleted.");
                    }
                });
            }
            ui.horizontal(|ui| {
                let r = ui.add(TextEdit::singleline(&mut self.preset_name).desired_width(140.0).hint_text("Name"));
                r.widget_info(|| box_info(true, &self.preset_name, "Preset name"));
                if ui.button("Save preset").clicked() {
                    let e = store::save_preset(&self.cfg, &self.preset_name, &c, lo, hi);
                    self.preset_note = if e.is_empty() { format!("{} saved.", self.preset_name.trim()) } else { e.join("; ") };
                }
            });
            if !self.preset_note.is_empty() {
                ui.add(Label::new(self.small(self.preset_note.clone())).wrap());
            }
        });
        self.form.set_curve(who, c);
    }
    fn tab_fans(&mut self, ui: &mut Ui, errs: &[(usize, String)]) {
        let look = self.look;
        if self.form.headers.is_empty() {
            group(&look, ui, "Fans", "", |ui| ui.add(Label::new(RichText::new("No fan headers yet: the fan task lists them here on its first run on a desktop board.").color(look.text)).wrap()));
            return;
        }
        let d = self.dim("Each fan follows a temperature of its own. A pump is left to the board unless you hold it at a fixed speed.");
        group(&look, ui, "Fan", d, |ui| self.fan_page(ui, errs));
        self.hold(ui);
    }
    fn fan_page(&mut self, ui: &mut Ui, errs: &[(usize, String)]) {
        let look = self.look;
        let names: Vec<String> = self.form.headers.iter().map(|h| format!("{}  ({})", if h.get("match").truthy() { h.get("match").text() } else { h.get("name").text() }, role_word(&h.get("role").text()))).collect();
        self.header = self.header.min(names.len() - 1);
        if let Some(i) = self.combo(ui, "hdr", "Fan header", &names[self.header], &names, ui.available_width().min(420.0) - 8.0) {
            self.header = i;
            self.fresh_boxes(ui.ctx());
        }
        let i = self.header;
        let mut h = self.form.headers[i].clone();
        let name = if h.get("match").truthy() { h.get("match").text() } else { h.get("name").text() };
        let st = self.live.status.as_ref().and_then(|s| s.j.get("headers").items().into_iter().cloned().enumerate().find(|(_, x)| x.get("name").text().eq_ignore_ascii_case(&name) || x.get("id").text().eq_ignore_ascii_case(&name)));
        let row = st.as_ref().map_or(0, |s| s.0);
        let st = st.map(|s| s.1);
        let is_pump = fanwrite::pump_name(&name) || st.as_ref().is_some_and(|s| s.get("role").text() == "pump") || h.get("role").text() == "pump";
        let curve: Curve = h.get("curve").items().iter().filter_map(|p| Some((p.arr().first()?.num()?, p.arr().get(1)?.num()?))).collect();
        match &st {
            Some(s) => {
                let src: Vec<String> = s.get("source").items().iter().map(|s| s.text()).collect();
                let pct = s.get("pct").num().map(|p| format!(" at {}%", net::rint(p))).unwrap_or(", board control".into());
                let temp = s.get("sourceTemp").num().filter(|_| !is_pump).map(|t| format!(", {} {}", self.source_word(&src), t1(t))).unwrap_or_default();
                let speed = format!("{}{pct}", s.get("rpm").num().map(|r| format!("{} rpm", net::rint(r))).unwrap_or("no rpm".into()));
                let c = if is_pump { self.pump_ink("settings", row, s, self.look.inks()) } else { self.fan_inks("settings", row, s.get("pct").num(), s.get("rpm").num(), false, self.look.inks()).1[0] };
                let mine: Vec<(&str, Color32)> = tone::numbers(&speed).into_iter().map(|v| (v, c)).collect();
                let mut j = light(job(&[("Now: ", FontId::proportional(13.0), self.look.dim), (&speed, FontId::proportional(13.0), self.look.dim)]), &mine);
                for x in self.tint_read("settings follows", &Self::follows(s), &format!("{temp}."), self.look.dim, 13.0).sections {
                    let t = format!("{temp}.");
                    j.append(&t[x.byte_range.start.0..x.byte_range.end.0], 0.0, x.format);
                }
                ui.add(Label::new(j).wrap());
                if !is_pump && !curve.is_empty() {
                    self.header_plot(ui, row, s, Some(&curve), Some((h.get("minPct").num().unwrap_or(0.0), h.get("maxPct").num().unwrap_or(100.0))), false);
                }
            }
            None => {
                ui.add(Label::new(self.dim("Now: no reading (the fan task has not reported this header).")).wrap());
            }
        }
        if is_pump {
            let why = st.as_ref().map(|s| s.get("roleWhy").text()).filter(|w| !w.is_empty()).unwrap_or("its name".into());
            ui.add(Label::new(RichText::new(format!("Pump, known by {why}: its curve is never written.")).color(look.text)).wrap());
            let mut on = h.get("pumpFixedPct").num().is_some();
            if toggle_line(&look, ui, "Hold the pump at a fixed speed", "", &mut on, true) {
                if on {
                    h.set("role", "pump".into());
                    h.set("pumpFixedPct", 100.into());
                } else {
                    h.remove("pumpFixedPct");
                }
            }
            let mut v = h.get("pumpFixedPct").num().unwrap_or(100.0);
            if line(&look, ui, "Pump speed", "60% or more.", |ui| self.number(ui, &format!("pump{i}"), "Pump speed, percent", &mut v, 60.0, 100.0, 1.0, on)) {
                h.set("pumpFixedPct", net::rint(v).into());
            }
            self.form.headers[i] = h;
            return;
        }
        let roles = ["radiator", "case", "empty", "ignore", "pump"];
        let words: Vec<String> = roles.iter().map(|r| role_word(r)).collect();
        line(&look, ui, "What it cools", "Profiles treat radiator and case fans apart.", |ui| {
            if let Some(k) = self.combo(ui, "role", "Role", &role_word(&h.get("role").text()), &words, CTL) {
                h.set("role", roles[k].into());
                if !["radiator", "case"].contains(&roles[k]) {
                    h.set("enabled", false.into());
                }
            }
        });
        let mut on = h.get("enabled").is_null() || h.get("enabled").bool() == Some(true);
        if toggle_line(&look, ui, "Control this fan", "Off leaves it to the board.", &mut on, true) {
            h.set("enabled", on.into());
        }
        let key = h.get("source").items().iter().map(|s| s.text()).collect::<Vec<_>>().join(",");
        let mut ch: Vec<(String, String)> = [("CPU", "cpu"), ("GPU", "gpu"), ("Board", "board"), ("Hotter of GPU and board", "gpu,board"), ("Hotter of CPU and GPU", "cpu,gpu")].iter().map(|x| (x.0.to_string(), x.1.to_string())).collect();
        if let Some(s) = &self.live.status {
            for t in s.j.get("temps").items() {
                let k = t.get("key").text();
                if k.contains('.') {
                    ch.push((temp_name(&k, &t.get("name").text()), k));
                }
            }
        }
        let cur = ch.iter().find(|c| c.1 == key).map(|c| c.0.clone()).unwrap_or(key.clone());
        if let Some(k) = line(&look, ui, "Follows", "The temperature this fan reacts to.", |ui| self.combo(ui, "src", "Temp source", &cur, &ch.iter().map(|c| c.0.clone()).collect::<Vec<_>>(), CTL)) {
            h.set("source", J::Arr(ch[k].1.split(',').map(J::from).collect()));
        }
        for (k, n, lo, hi, step, def, tip) in [
            ("minPct", "Slowest (%)", 0.0, 100.0, 1.0, 35.0, "It never runs slower than this."),
            ("maxPct", "Fastest (%)", 0.0, 100.0, 1.0, 100.0, "It never runs faster, except when something is too hot."),
        ] {
            self.head_num(ui, &mut h, i, k, n, tip, (lo, hi, step, def));
        }
        ui.add_space(4.0);
        ui.label(RichText::new("Curve").font(semi(14.0)).color(look.text));
        self.point_head(ui, "Speed (%)");
        let mut c = curve.clone();
        let mut del = None;
        for k in 0..c.len() {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.add_sized(vec2(16.0, 32.0), Label::new(RichText::new((k + 1).to_string()).color(look.dim)));
                self.number(ui, &format!("h{i}t{k}"), &format!("Point {} temp", k + 1), &mut c[k].0, 0.0, 120.0, 1.0, true);
                self.number(ui, &format!("h{i}p{k}"), &format!("Point {} percent", k + 1), &mut c[k].1, 0.0, 100.0, 1.0, true);
                let r = ui.add_enabled(curve.len() > 2, Button::new(RichText::new(G_TRASH).font(icon(14.0)).color(look.text)));
                r.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Remove point {}", k + 1)));
                if r.clicked() {
                    del = Some(k);
                }
            });
        }
        if let Some(k) = del {
            c.remove(k);
            self.fresh_boxes(ui.ctx());
        }
        if self.button(ui, G_ADD, "Add point", c.len() < 16).clicked() {
            let l = *c.last().unwrap_or(&(40.0, 35.0));
            if l.0 < 120.0 {
                c.push(((l.0 + 5.0).min(120.0), l.1));
            }
        }
        if c != curve {
            h.set("curve", curve_json(&c));
        }
        ui.add_space(4.0);
        CollapsingHeader::new("How it reacts").default_open(self.headless).show_unindented(ui, |ui| {
            for (k, n, lo, hi, step, def, tip) in [
                ("hysteresisC", "Drop before it slows (°C)", 0.0, 20.0, 1.0, 3.0, "How far the temp falls before the fan slows."),
                ("emaAlpha", "Follow speed", 0.05, 1.0, 0.05, 0.3, "1 follows each reading at once, 0.3 settles over about 10 s."),
                ("stepDownPct", "Slow down per step (%)", 0.5, 100.0, 0.5, 2.0, "The most it slows at a time; speeding up is at once."),
            ] {
                self.head_num(ui, &mut h, i, k, n, tip, (lo, hi, step, def));
            }
        });
        self.form.headers[i] = h;
        for e in errs.iter().filter(|e| e.0 == 99) {
            ui.add(Label::new(RichText::new(&e.1).color(look.error).size(12.0)).wrap());
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn head_num(&mut self, ui: &mut Ui, h: &mut J, i: usize, k: &str, n: &str, tip: &str, (lo, hi, step, def): (f64, f64, f64, f64)) {
        let mut v = h.get(k).num().unwrap_or(def);
        if self.num_line(ui, &format!("h{i}{k}"), n, tip, &mut v, lo, hi, step, true) {
            h.set(k, v.into());
        }
    }
    fn body_num(&mut self, ui: &mut Ui, role: &str, key: &str, label: &str, lo: f64, hi: f64, def: f64, tip: &str) {
        let o = if role.is_empty() { &self.edit_body } else { self.edit_body.get(role) };
        let mut v = o.get(key).num().unwrap_or(def);
        if self.num_line(ui, &format!("p{role}{key}"), label, tip, &mut v, lo, hi, if key.ends_with("Rpm") { 100.0 } else { 1.0 }, true) {
            if role.is_empty() {
                self.edit_body.set(key, v.into());
            } else {
                let mut r = self.edit_body.get(role).clone();
                if !r.is_obj() {
                    r = J::Obj(vec![]);
                }
                r.set(key, v.into());
                self.edit_body.set(role, r);
            }
        }
    }
    fn tab_profiles(&mut self, ui: &mut Ui) {
        let look = self.look;
        let names: Vec<String> = self.live.profiles.list.iter().map(|e| e.name.clone()).collect();
        let d = self.dim("One profile while you play, another the rest of the time. A profile you pick yourself (Overview, tray, Ctrl+Alt+F) stays until you pick Auto.");
        group(&look, ui, "Switch by itself", d, |ui| {
            let mut sw = self.sw.clone();
            toggle_line(&look, ui, "Switch automatically", "", &mut sw.1, true);
            line(&look, ui, "While playing", "", |ui| {
                if let Some(i) = self.combo(ui, "swa", "Profile while playing", &sw.2, &names, CTL) {
                    sw.2 = names[i].clone();
                }
            });
            line(&look, ui, "Otherwise", "", |ui| {
                if let Some(i) = self.combo(ui, "swd", "Profile otherwise", &sw.0, &names, CTL) {
                    sw.0 = names[i].clone();
                }
            });
            self.num_line(ui, "sw0", "Also at GPU load (%)", "At this load for 20 s it counts as playing. 0 = off.", &mut sw.3, 0.0, 100.0, 1.0, true);
            self.num_line(ui, "sw1", "Stay after the game (s)", "How long it waits before it switches back.", &mut sw.4, 0.0, 3600.0, 1.0, true);
            self.sw = sw;
            ui.label(RichText::new("Games").color(look.text));
            let r = ui.add(TextEdit::multiline(&mut self.games).desired_width(f32::INFINITY).desired_rows(3));
            r.widget_info(|| box_info(true, &self.games, "Games, comma separated"));
            ui.label(self.small("Program names with commas between, no .exe; * matches any ending."));
        });
        let d = self.dim("How warm and how loud each profile may be.");
        group(&look, ui, "Edit a profile", d, |ui| self.edit_card(ui, &names));
    }
    fn edit_card(&mut self, ui: &mut Ui, names: &[String]) {
        let look = self.look;
        let cur = self.edit_name.clone();
        // another profile would drop what is typed for this one
        let held = self.edit_body != self.body_was;
        let to = line(&look, ui, "Profile", if held { "Save or revert first to pick another one." } else { "" }, |ui| ui.add_enabled_ui(!held, |ui| self.combo(ui, "ep", "Profile to edit", &cur, names, CTL)).inner);
        if let Some(i) = to {
            self.fresh_boxes(ui.ctx());
            self.pick_edit(&names[i]);
        }
        self.body_num(ui, "", "cpuTargetC", "CPU target (°C)", 40.0, 95.0, 75.0, "Learning keeps the CPU under this. Lower is cooler and louder.");
        self.body_num(ui, "", "gpuTargetC", "GPU target (°C)", 40.0, 95.0, 78.0, "The same for the graphics card.");
        self.body_num(ui, "", "boardTargetC", "Board target (°C)", 30.0, 90.0, 55.0, "The same for the mainboard.");
        self.body_num(ui, "", "learnUpPct", "Learning may add (%)", 0.0, 50.0, 10.0, "The most it speeds a fan up over its curve. Well over the target the fan goes higher.");
        self.body_num(ui, "", "learnDownPct", "Learning may take off (%)", 0.0, 50.0, 10.0, "The most it slows a fan under its curve. More is quieter.");
        CollapsingHeader::new("Fan limits in this profile").default_open(self.headless).show_unindented(ui, |ui| self.profile_fans(ui));
        self.profile_ends(ui);
    }
    fn profile_fans(&mut self, ui: &mut Ui) {
        let look = self.look;
        let laptop = !self.own_curves();
        if laptop {
            self.body_num(ui, "laptop", "shiftC", "Fan shift (°C)", -20.0, 20.0, 0.0, "Plus = the curve starts later (quieter); minus = earlier (cooler).");
            self.body_num(ui, "laptop", "offsetRpm", "Fan offset (rpm)", -3000.0, 3000.0, 0.0, "");
            self.body_num(ui, "laptop", "minRpm", "Fan min (rpm)", 500.0, 10000.0, self.was.num("minRpm"), "");
            self.body_num(ui, "laptop", "maxRpm", "Fan max (rpm)", 500.0, 10000.0, self.was.num("maxRpm"), "");
        } else {
            for (r, n) in [("radiator", "Radiator"), ("case", "Case fans")] {
                self.body_num(ui, r, "shiftC", &format!("{n} shift (°C)"), -20.0, 20.0, 0.0, if r == "radiator" { "Plus = the curve starts later (quieter); minus = earlier (cooler)." } else { "" });
                self.body_num(ui, r, "offsetPct", &format!("{n} offset (%)"), -50.0, 50.0, 0.0, "");
                self.body_num(ui, r, "minPct", &format!("{n} min (%)"), 0.0, 100.0, 0.0, if r == "radiator" { "0 = the fan's own min; 100 max = the fan's own max." } else { "" });
                self.body_num(ui, r, "maxPct", &format!("{n} max (%)"), 0.0, 100.0, 100.0, "");
            }
            let mut on = self.edit_body.get("pump").get("fixedPct").num().is_some();
            if toggle_line(&look, ui, "Set the pump speed", "", &mut on, true) {
                if on {
                    self.edit_body.set("pump", obj! { "fixedPct" => 100 });
                } else {
                    self.edit_body.remove("pump");
                }
            }
            if on {
                self.body_num(ui, "pump", "fixedPct", "Pump (%)", 60.0, 100.0, 100.0, "Only for a pump held at a fixed speed in Fans; it only raises that speed.");
            }
        }
    }
    fn profile_ends(&mut self, ui: &mut Ui) {
        let look = self.look;
        let e = self.live.profiles.find(&self.edit_name);
        let (bi, ed) = e.map(|e| (e.built_in, e.edited)).unwrap_or((false, false));
        ui.horizontal_wrapped(|ui| {
            if self.button(ui, G_TRASH, if bi { "Reset to built-in" } else { "Delete profile" }, !bi || ed).clicked() {
                let n = self.edit_name.clone();
                if let Err(e) = store::remove_profile(&self.cfg, &n) {
                    self.edit_note = format!("Not removed: {e}");
                    return;
                }
                if !bi && self.live.ctl.pin.as_ref().is_some_and(|p| p.eq_ignore_ascii_case(&n)) {
                    self.set_control(|c| c.pin = None);
                }
                self.live = Live::read(&self.cfg);
                let next = if bi { n } else { self.live.profiles.default.clone() };
                self.pick_edit(&next);
                self.follow();
                self.fresh_boxes(ui.ctx());
            }
        });
        ui.add(Label::new(self.small(self.edit_note.clone())).wrap());
        ui.label(RichText::new("New profile, a copy of this one").color(look.text));
        ui.horizontal(|ui| {
            let r = ui.add(TextEdit::singleline(&mut self.new_name).desired_width(130.0));
            r.widget_info(|| box_info(true, &self.new_name, "New profile name"));
            if self.button(ui, G_ADD, "Add profile", self.load_error.is_empty()).clicked() {
                let n = self.new_name.trim().to_string();
                match store::name_errors(&n, &self.live.profiles, true).map(Err).unwrap_or_else(|| store::save_profile(&self.cfg, &n, self.edit_body.clone())) {
                    Ok(_) => {
                        self.live = Live::read(&self.cfg);
                        self.pick_edit(&n);
                        self.new_name.clear();
                    }
                    Err(e) => self.edit_note = e,
                }
            }
        });
    }
    /// a fan at a fixed speed until it is let go
    fn hold(&mut self, ui: &mut Ui) {
        let look = self.look;
        let d = self.dim("Over the profile and learning until you let it go; never under 20% or the fan's slowest. Too hot still means full speed.");
        group(&look, ui, "Hold at one speed", d, |ui| self.hold_rows(ui));
    }
    fn hold_rows(&mut self, ui: &mut Ui) {
        let look = self.look;
        let fans: Vec<String> = self.live.status.as_ref().map(|s| s.j.get("headers").items().iter().filter(|h| ["radiator", "case"].contains(&h.get("role").text().as_str())).map(|h| h.get("name").text()).collect()).unwrap_or_default();
        for f in &fans {
            let pin = self.live.ctl.pins.iter().find(|p| p.0.eq_ignore_ascii_case(f)).map(|p| p.1);
            let (mut on, mut v) = (pin.is_some(), pin.unwrap_or(60) as f64);
            let mut ch = false;
            ch |= toggle_line(&look, ui, &format!("Hold {f}"), "", &mut on, true);
            line(&look, ui, "Speed", "", |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ch |= self.number(ui, &format!("pin{f}"), &format!("{f}, speed (%)"), &mut v, 20.0, 100.0, 1.0, on);
            });
            if ch {
                let f = f.clone();
                self.set_control(move |c| {
                    c.pins.retain(|p| !p.0.eq_ignore_ascii_case(&f));
                    if on {
                        c.pins.push((f, net::rint(v) as i32));
                    }
                });
            }
        }
        if fans.is_empty() && self.own_curves() {
            let off = self.live.status.is_none();
            ui.add(Label::new(self.small(if off { "Fan control is off: turn it on in General to hold a fan." } else { "No fan here can be held." })).wrap());
        } else if fans.is_empty() {
            let (mut on, mut v) = (self.live.ctl.pin_rpm.is_some(), self.live.ctl.pin_rpm.unwrap_or(3500) as f64);
            let mut ch = false;
            ch |= toggle_line(&look, ui, "Hold the fan", "", &mut on, true);
            ch |= self.num_line(ui, "pinrpm", "Speed (rpm)", "", &mut v, 2000.0, self.was.num("maxRpm").max(5000.0), 100.0, on);
            if ch {
                self.set_control(move |c| c.pin_rpm = on.then_some(v as i32));
            }
        }
        if self.button(ui, G_BACK, "Let every fan go", !self.live.ctl.pins.is_empty() || self.live.ctl.pin_rpm.is_some()).clicked() {
            self.set_control(|c| {
                c.pins.clear();
                c.pin_rpm = None;
            });
        }
    }
    /// the switching keys that were changed here
    fn switching(&self, c: &J) -> Vec<store::Edit> {
        let (now, (games, was)) = (&self.sw, &self.sw_was);
        let mut e = vec![];
        if now.0 != was.0 {
            e.push(edit("profile", now.0.as_str()));
        }
        if now.1 != was.1 {
            e.push(edit("autoProfile.enabled", now.1));
        }
        if now.4 != was.4 {
            e.push(edit("autoProfile.holdSec", now.4));
        }
        // only the first rule is edited here; any further rule of the file stays
        let mut rules: Vec<J> = c.get("autoProfile").get("rules").items().into_iter().cloned().collect();
        let new = rules.is_empty();
        let (g, p, l) = (self.games != *games, now.2 != was.2, now.3 != was.3);
        if g || p || l || new && now.1 && !was.1 {
            if new {
                rules.push(J::Obj(vec![]));
            }
            let r = &mut rules[0];
            if p || new {
                r.set("profile", now.2.as_str().into());
            }
            if g || new {
                r.set("processes", J::Arr(self.games.split([',', '\n', ';']).map(|p| win::bare(p.trim())).filter(|p| !p.is_empty()).map(J::from).collect()));
            }
            if (l || new) && now.3 > 0.0 {
                r.set("gpuLoadPct", now.3.into());
            } else if l {
                r.remove("gpuLoadPct");
            }
            e.push(edit("autoProfile.rules", J::Arr(rules)));
        }
        e
    }
    fn tab_general(&mut self, ui: &mut Ui) {
        let l = self.look;
        let d = self.small("How the Overview draws your readings. It changes at once.");
        group(&l, ui, "Theme", d, |ui| self.theme_cards(ui));
        group(&l, ui, "Fan control", "", |ui| {
            let mut on = self.fans_on() == Some(true);
            let can = !self.busy && self.task.can_toggle();
            let d = self.small(format!("{}. Off gives the fans back to the board.", self.task.line()));
            if toggle_line(&l, ui, "Control the fans", d, &mut on, can) {
                if on {
                    self.act(ui.ctx(), "Turning on", sys::turn_on);
                } else {
                    self.act(ui.ctx(), "Turning off, the fans go back to the board", sys::stop);
                }
            }
            let mut on = self.startup.get().is_some();
            let d = self.small(self.startup.line());
            if toggle_line(&l, ui, "Start with Windows", d, &mut on, true) {
                let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
                if let Err(e) = self.startup.set(on, &exe) {
                    self.status = format!("Start with Windows: {e}");
                }
            }
        });
        let d = self.dim("Blue is cool, white is normal, orange is warm, red is too hot, grey is not read. The CPU, and a graphics card with a limit of its own, go by their limit: blue to 10 under it, orange from 5 under it, red from 3 over it. Pick where the others change; only the colours change, not the fans.");
        group(&l, ui, "Temperature colours", d, |ui| {
            for (k, d) in [("tempWarmC", "Orange from here up. White just under it, blue from 5 under it."), ("tempHotC", "Red from here up.")] {
                let f = FIELDS.iter().find(|f| f.key == k).unwrap();
                let i = self.form.nums.iter().position(|x| x.0 == k).unwrap();
                let mut v = self.form.nums[i].1;
                if self.num_line(ui, k, &format!("{} ({})", f.label, f.unit), d, &mut v, f.min, f.max, f.step, true) {
                    self.form.nums[i].1 = v;
                }
            }
            for e in self.form.errors().iter().filter(|e| e.0 == 98) {
                ui.add(Label::new(RichText::new(&e.1).color(l.error).size(12.0)).wrap());
            }
            ui.add(Label::new(self.small("The board's power parts and the graphics card's memory and hot spot are made to run hotter and keep limits of their own.")).wrap());
        });
        let d = self.dim("Each fan learns how many degrees 10% more speed buys, then trims its speed a few percent: up when the temp stays over the profile's target, down when it stays well under.");
        group(&l, ui, "Learning", d, |ui| {
            let off = !self.live.profiles.learning;
            let mut on = self.live.ctl.learning && !off;
            if toggle_line(&l, ui, "Adjust on the fly", "", &mut on, !off) {
                self.set_control(|c| c.learning = on);
            }
            ui.add(Label::new(self.small(self.learn_lines().join("\n"))).wrap());
            if self.button(ui, G_UNDO, "Forget what it learned", true).clicked() {
                let t = win::now().iso();
                self.set_control(|c| c.reset_at = t);
                self.status = "Learning starts over within one poll.".into();
            }
        });
    }
    fn tab_advanced(&mut self, ui: &mut Ui) {
        let l = self.look;
        ui.add(Label::new(self.dim("The standard values suit most PCs. Saving a change here restarts the fan task, which takes a few seconds.")).wrap());
        // each fan with a curve of its own: only the timing, the CPU watch and the backend act
        let own = self.own_curves();
        let show = |a: &App, g: &str| FIELDS.iter().any(|f| f.group == g && a.form.nums.iter().any(|n| n.0 == f.key));
        if own {
            group(&l, ui, "Timing", "", |ui| self.field(ui, FIELDS.iter().find(|f| f.key == "intervalSec").unwrap()));
        } else {
            self.one_curve(ui);
        }
        for g in [store::TARGET, store::BACKEND, store::WATCH, store::LEGACY] {
            if show(self, g) {
                group(&l, ui, g, "", |ui| {
                    for f in FIELDS.iter().filter(|f| f.group == g) {
                        self.field(ui, f);
                    }
                });
            }
        }
        if own {
            CollapsingHeader::new("Not used on this PC").default_open(self.headless).show_unindented(ui, |ui| {
                ui.add(Label::new(self.dim("Each fan here runs a curve of its own (Fans). These act only on a PC or laptop with one curve for all fans.")).wrap());
                self.one_curve(ui);
            });
        }
    }
    /// what acts only on the one rpm curve
    fn one_curve(&mut self, ui: &mut Ui) {
        let l = self.look;
        let own = self.own_curves();
        group(&l, ui, "Fan speed", "", |ui| {
            for f in FIELDS.iter().filter(|f| f.group == store::CURVE) {
                self.field(ui, f);
            }
        });
        for k in ["boostEnabled", "rampDownEnabled"] {
            self.switched(ui, k, |_, _| {});
        }
        group(&l, ui, store::TIMING, "", |ui| {
            for f in FIELDS.iter().filter(|f| f.group == store::TIMING && !(own && f.key == "intervalSec")) {
                self.field(ui, f);
            }
        });
        self.switched(ui, "ambientEnabled", |a, ui| a.location(ui));
    }
    /// a switch and, while it is on, its numbers
    fn switched(&mut self, ui: &mut Ui, k: &'static str, more: impl FnOnce(&mut App, &mut Ui)) {
        let l = self.look;
        let s = store::SWITCHES.iter().find(|s| s.0 == k).unwrap();
        let i = self.form.on.iter().position(|x| x.0 == k).unwrap();
        group(&l, ui, s.1, "", |ui| {
            let mut on = self.form.on[i].1;
            let d = self.small(s.2);
            toggle_line(&l, ui, &format!("Use {}", s.1.to_lowercase()), d, &mut on, true);
            self.form.on[i].1 = on;
            if on {
                for f in FIELDS.iter().filter(|f| f.group == k) {
                    self.field(ui, f);
                }
            }
            more(self, ui);
        });
    }
    fn location(&mut self, ui: &mut Ui) {
        let look = self.look;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Location").color(look.text));
            let modes = ["Auto".to_string(), "Manual".to_string()];
            let cur = if self.form.mode == "manual" { 1 } else { 0 };
            if let Some(i) = self.combo(ui, "loc", "Location mode", &modes[cur], &modes, 90.0) {
                self.form.mode = if i == 1 { "manual" } else { "auto" }.into();
            }
            if self.form.mode == "auto" && ui.button("Detect now").clicked() {
                let c = self.live.cfg.clone();
                self.loc_note = "Asking Windows".into();
                self.job(ui.ctx(), move || {
                    let (p, w) = sys::resolve_auto(&c);
                    Msg::Located(p, w)
                });
            }
        });
        ui.add(Label::new(self.dim(self.form.place.as_ref().map(|p| format!("{} - {}", p.text(), self.form.mode)).unwrap_or("No place set: nothing is fetched, the room temp alone counts.".into()))).wrap());
        if self.form.mode == "manual" {
            ui.horizontal(|ui| {
                let r = ui.add(TextEdit::singleline(&mut self.city).desired_width(150.0).hint_text("City"));
                r.widget_info(|| box_info(true, &self.city, "City to search"));
                if (ui.button("Search").clicked() || r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))) && !self.city.trim().is_empty() {
                    let q = self.city.clone();
                    self.loc_note = "Searching".into();
                    self.job(ui.ctx(), move || Msg::Cities(sys::search_city(&q)));
                }
            });
            if !self.cities.is_empty() {
                let v: Vec<String> = self.cities.iter().map(|p| p.text()).collect();
                if let Some(i) = self.combo(ui, "cities", "Cities found", &v[self.city_pick.min(v.len() - 1)], &v, ui.available_width() - 40.0) {
                    self.city_pick = i;
                }
                if ui.button("Use").clicked() {
                    self.form.place = self.cities.get(self.city_pick).cloned();
                    self.loc_note = "Picked: Save keeps it.".into();
                }
            }
            ui.horizontal_wrapped(|ui| {
                for (n, lat) in [("Lat", true), ("Lon", false)] {
                    ui.label(n);
                    let t = if lat { &mut self.lat } else { &mut self.lon };
                    let r = ui.add(TextEdit::singleline(t).desired_width(56.0));
                    r.widget_info(|| box_info(true, if lat { &self.lat } else { &self.lon }, n));
                }
                if ui.button("Use these").clicked() {
                    match (store::parse_number(&self.lat, 90.0), store::parse_number(&self.lon, 180.0)) {
                        (Some(a), Some(b)) if a.abs() <= 90.0 && b.abs() <= 180.0 => {
                            let n = self.form.place.as_ref().filter(|p| p.lat == a && p.lon == b).map(|p| p.name.clone()).unwrap_or("custom".into());
                            self.form.place = Some(Place { name: n, lat: a, lon: b });
                            self.loc_note = "Picked: Save keeps it.".into();
                        }
                        _ => self.loc_note = "Latitude -90 to 90, longitude -180 to 180".into(),
                    }
                }
            });
        }
        if !self.loc_note.is_empty() {
            ui.add(Label::new(self.small(self.loc_note.clone())).wrap());
        }
    }
    /// what goes on with an update now: (words, how far it is)
    fn update_step(&self) -> Option<(String, f32)> {
        let s = &self.updater;
        if !s.busy() {
            // the program is not there yet: Windows asks first
            return (!self.updating.is_empty()).then(|| ("Starting. Windows may ask for your permission".into(), 0.02));
        }
        let to = if s.to.is_empty() { "the new version" } else { &s.to };
        Some(match s.phase.as_str() {
            "look" => ("Looking for the newest version".into(), 0.05),
            "download" => (format!("Downloading {to}: {}%", s.percent), 0.1 + s.percent as f32 * 0.005),
            "check" => (format!("Checking {to}"), 0.65),
            "wait" => (format!("It is too hot to install {to} now. It goes on by itself when the PC is cooler"), 0.7),
            "try" => (format!("{to} runs. It is watched for a few rounds before the old version is let go"), 0.93),
            "undo" => (format!("Taking {to} out again and putting the old version back"), 0.9),
            _ => (format!("Installing {to}. The PC runs its fans itself for some seconds"), 0.85),
        })
    }
    /// how the last update went, when that is still worth a line: (words, it went wrong)
    fn update_result(&self) -> Option<(String, bool)> {
        let s = &self.updater;
        let days = T::parse(&s.at).map(|t| win::now().since(t) / 86400.0)?;
        match s.result.as_str() {
            "updated" | "back" if s.version == sys::VERSION && days < 7.0 => Some((s.text.clone(), false)),
            "updated" | "back" if s.version != sys::VERSION && days < 7.0 => Some((format!("{} The window opens again in a moment.", s.text), false)),
            "undone" if days < 30.0 => Some((s.text.clone(), true)),
            "failed" if days < 1.0 => Some((format!("Not updated: {}.", s.text.trim_end_matches('.')), true)),
            _ => None,
        }
    }
    fn update_card(&mut self, ui: &mut Ui) {
        let look = self.look;
        let step = self.update_step();
        let auto = self.live.ctl.auto_update;
        group(&look, ui, &format!("Auto Fan Curve {}", sys::VERSION), "", |ui| {
            let mut wrong = false;
            if let Some((t, f)) = &step {
                ui.add(Label::new(RichText::new(t).color(look.text)).wrap());
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width().min(420.0), 4.0), Sense::hover());
                resp.widget_info(|| WidgetInfo::labeled(Role::ProgressIndicator, true, format!("{:.0}%", f * 100.0)));
                ui.painter().rect_filled(r, 2.0, look.edge);
                ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(r.width() * f, 4.0)), 2.0, look.accent);
                ui.add_space(4.0);
            } else {
                if let Some((t, bad)) = self.update_result() {
                    wrong = bad;
                    ui.add(Label::new(RichText::new(t).color(if bad { look.error } else { look.text })).wrap());
                }
                if !self.update_note.is_empty() {
                    let more = if self.update_new && auto && !["undone", "back"].contains(&self.updater.result.as_str()) { " It is installed by itself at a calm moment." } else { "" };
                    ui.add(Label::new(self.dim(format!("{}{more}", self.update_note))).wrap());
                }
            }
            let free = step.is_none();
            let mut start = None;
            ui.horizontal_wrapped(|ui| {
                if self.update_new {
                    let b = Button::new(RichText::new("Update now").color(if free { look.on_accent } else { look.faint })).fill(if free { look.accent } else { look.control });
                    if ui.add_enabled(free, b).clicked() {
                        start = Some("now");
                    }
                }
                if self.button(ui, G_SYNC, "Check for updates", free && self.update_note != "Checking").clicked() {
                    self.update_note = "Checking".into();
                    self.job(ui.ctx(), || Msg::Update(sys::check_update(), true));
                }
                let prev = &self.updater.previous;
                if !prev.is_empty() && prev != sys::VERSION && ui.add_enabled(free, Button::new(format!("Go back to {prev}"))).clicked() {
                    start = Some("back");
                }
                if wrong && self.update_new && ui.button("Open the release page").clicked() {
                    sys::open_page(sys::RELEASES);
                }
            });
            if let Some(v) = start {
                self.updating = v;
                self.update_note.clear();
                self.job(ui.ctx(), move || Msg::Updated(update::run::ask_for(v)));
            }
            ui.add_space(4.0);
            let mut on = auto;
            if toggle_line(&look, ui, "Update by itself", "Looks for a new version once a day and installs it without asking, while the PC is cool and no game runs. Fan control must be on.", &mut on, true) {
                self.set_control(|c| c.auto_update = on);
            }
        });
    }
    fn tab_about(&mut self, ui: &mut Ui) {
        let look = self.look;
        if !self.driver_asked && !self.headless {
            self.driver_asked = true;
            self.job(ui.ctx(), || Msg::Driver(sys::latest_driver()));
        }
        self.update_card(ui);
        let d = self.dim("The CPU temp, the board's fan headers and a ThinkPad's fan are read through PawnIO, a signed driver (https://pawnio.eu). Without it the fans follow the GPU temp only and no board header and no ThinkPad fan is set. The fan of a Razer laptop needs no driver and no other program.");
        group(&look, ui, "Sensor driver", d, |ui| {
            let l = &self.live.log;
            for t in [l.backend_line(), l.source_line()] {
                ui.add(Label::new(RichText::new(t).color(look.text)).wrap());
            }
            let (t, on) = sys::driver_button(self.driver_latest);
            if on {
                if self.button(ui, G_CPU, &t, !self.busy).clicked() {
                    self.busy = true;
                    self.driver_note = "Downloading and checking the signature; Windows asks before it runs".into();
                    self.job(ui.ctx(), || Msg::Installed(sys::install_driver()));
                }
            } else {
                ui.label(RichText::new(format!("{t}.")).color(look.text));
            }
            if !self.driver_note.is_empty() {
                ui.add(Label::new(self.dim(self.driver_note.clone())).wrap());
            }
        });
        group(&look, ui, "What the fan task does", "", |ui| {
            if let Some((_, c)) = &self.live.room {
                ui.add(Label::new(self.dim(c.clone())).wrap());
            }
            let l = &self.live.log;
            if !l.time.is_empty() {
                ui.add(Label::new(self.tint_read("settings input", &["cpu".into(), "gpu".into()], &format!("Curve input {} °C (the hotter of CPU and GPU, smoothed), logged {}", l.avg, l.time), self.look.dim, 13.0)).wrap());
            }
            ui.add(Label::new(self.dim(format!("Last log line: {}", if l.last.is_empty() { "none yet".into() } else { state::clean_line(&l.last) }))).wrap());
            CollapsingHeader::new("Busiest programs when the CPU was hot").default_open(self.headless).show(ui, |ui| {
                let w = &self.live.log.watch;
                if w.is_empty() {
                    ui.add(Label::new(self.small("Empty: nothing was logged yet (cpuWatch in fan-curve.json).")).wrap());
                }
                for x in w {
                    ui.add(Label::new(self.small(x.clone())).wrap());
                }
            });
        });
        ui.add(Label::new(self.small(format!("Settings file: {}", self.cfg.display()))).wrap());
        ui.add(Label::new(self.small("MIT licence. Board header names from LibreHardwareMonitor (MPL 2.0). Weather: Open-Meteo.com (CC BY 4.0).")).wrap());
    }

    /// one frame
    pub fn ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.tones.at(self.show.clock.unwrap_or_else(crate::app::scene::clock), self.show.still);
        self.messages();
        if !self.headless {
            self.refresh(&ctx);
            if !std::mem::replace(&mut self.update_asked, true) {
                self.job(&ctx, || Msg::Update(sys::check_update(), false));
            }
        }
        self.drawn.clear();
        self.page = None;
        self.show.pics.clear();
        self.show.lists.clear();
        let (own, over) = (self.look, !self.open && self.show.main == Main::Overview);
        let l = if over { Look::night() } else { own };
        if self.show.worn != Some(l) {
            self.show.worn = Some(l);
            set_look(&ctx, &l);
            *ui.style_mut() = (*ctx.global_style()).clone();
        }
        self.look = l;
        if self.open {
            CentralPanel::default().frame(Frame::NONE.fill(l.page).inner_margin(Margin { left: 16, right: 10, top: 14, bottom: 0 })).show(ui, |ui| self.settings(ui));
        } else {
            CentralPanel::default().frame(Frame::NONE.fill(l.page)).show(ui, |ui| self.main_page(ui));
        }
        self.look = own;
        // another page is drawn at once in its own colours
        if over != (!self.open && self.show.main == Main::Overview) {
            ctx.request_repaint();
        }
        // a box that is gone from its page cannot be put right, so it blocks nothing
        let n = self.bad.len();
        self.bad.retain(|b| self.drawn.contains(&b.0) || b.1 != self.page && b.1.is_some());
        if self.bad.len() != n {
            ctx.request_repaint();
        }
        self.held = ctx.memory(|m| m.focused().is_some()) || Popup::is_any_open(&ctx);
        if self.tones.fading() {
            ctx.request_repaint();
        }
    }
}
fn is_bad(bad: &[(Id, Option<Tab>)], id: Id) -> bool {
    bad.iter().any(|b| b.0 == id)
}
fn d_is_poll(t: &Task) -> bool {
    t.detail == "poll"
}

// ---- offscreen ----
fn arg_num(a: &[String], n: &str, d: f32) -> f32 {
    super::cli::arg(a, n).and_then(|x| x.parse().ok()).unwrap_or(d)
}
/// --render <png> and --smoke: the same window, drawn into memory and never shown
pub fn cli(a: &[String], cfg: &Path) -> i32 {
    let smoke = a[0] == "--smoke";
    if !cfg.exists() {
        eprintln!("no config at {}", cfg.display());
        return 1;
    }
    let cfg = &std::path::absolute(cfg).unwrap_or(cfg.into());
    let dark = match super::cli::arg(a, "--theme") {
        Some("dark") => Some(true),
        Some("light") => Some(false),
        _ => None,
    };
    let mut app = App::new(cfg.to_path_buf(), Startup::new(), true, dark);
    // a drawing never opens the hardware of this PC, only a simulated one
    if std::env::var_os("FANCURVE_FAKE_HW").is_some_and(|d| !d.is_empty()) && !state::reported(&app.live.auto, &app.live.log) {
        app.glance.once();
    }
    if let Some(s) = super::cli::arg(a, "--section") {
        // the names of the sections before 2.0.3 open where their settings are now
        let s = s.to_lowercase();
        let s = [("task", "general"), ("tuning", "advanced"), ("driver", "about")].iter().find(|x| x.0 == s).map_or(s.as_str(), |x| x.1);
        match TABS.iter().find(|t| t.1.to_lowercase().replace("fan ", "") == s) {
            Some(t) => {
                app.tab = t.0;
                app.open = true;
            }
            None => {
                eprintln!("--section general|profiles|fans|curve|advanced|about");
                return 2;
            }
        }
    }
    app.open |= a.iter().any(|x| x == "--expand");
    if let Some(h) = super::cli::arg(a, "--header") {
        match app.form.headers.iter().position(|x| x.get("match").text().eq_ignore_ascii_case(h) || x.get("name").text().eq_ignore_ascii_case(h)) {
            Some(i) => {
                app.header = i;
                app.tab = Tab::Fans;
                app.open = true;
            }
            None => {
                eprintln!("no header {h} in the config");
                return 4;
            }
        }
    }
    if !smoke {
        app.task = sys::query();
    }
    // the card as it is once this version is known to be out
    if let Some(ver) = super::cli::arg(a, "--latest").and_then(sys::ver) {
        let (tx, rx) = channel();
        let _ = tx.send(Msg::Update(Ok(sys::Release { ver, url: String::new() }), true));
        app.jobs.push(rx);
    }
    if let Some(n) = super::cli::arg(a, "--look") {
        match scene::THEMES.iter().position(|t| t.id == n) {
            Some(i) => app.show.theme = i,
            None => {
                eprintln!("--look {}", scene::THEMES.iter().map(|t| t.id).collect::<Vec<_>>().join("|"));
                return 2;
            }
        }
    }
    if a.iter().any(|x| x == "--details") {
        app.show.main = Main::Details;
    }
    match super::cli::arg(a, "--open") {
        Some("fan") => app.show.drawer = Some(scene::Hit::Fan(0)),
        Some("temps") => app.show.drawer = Some(scene::Hit::Temps),
        Some("theme") => app.show.picker = true,
        None => {}
        _ => {
            eprintln!("--open fan|temps|theme");
            return 2;
        }
    }
    app.remember();
    let ppp = arg_num(a, "--scale", 150.0) / 100.0;
    let (w, h) = (arg_num(a, "--width", 1180.0), arg_num(a, "--height", 820.0));
    let ctx = Context::default();
    ctx.set_fonts(fonts());
    set_look(&ctx, &app.look);
    let mut r = Raster::default();
    let mut out = None;
    // a few frames: sizes settle, scroll areas know their content, the fans are on their way
    for i in 0..5 {
        app.show.clock = Some(i as f64 * 0.4);
        let mut inp = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(w, h))), time: Some(i as f64), ..Default::default() };
        inp.viewports.entry(ViewportId::ROOT).or_default().native_pixels_per_point = Some(ppp);
        let mut o = ctx.run_ui(inp, |ui| app.ui(ui));
        r.textures(&o.textures_delta);
        o.textures_delta.clear();
        out = Some(o);
    }
    live_pictures(&mut app, &ctx, &mut r);
    let o = out.unwrap();
    let (pw, ph) = ((w * ppp) as usize, (h * ppp) as usize);
    let parts = picture::parts(ctx.tessellate(o.shapes, ppp), ppp, pw as i32, ph as i32);
    let mut buf = vec![0u32; pw * ph];
    let (mut board, mut brush) = (picture::Board::default(), picture::Brush::default());
    let (size, all) = ((pw as i32, ph as i32), [[0, 0, pw as i32, ph as i32]]);
    let mut look = 0.0;
    let mut draw = |app: &App, r: &Raster| {
        let t = std::time::Instant::now();
        let v = board.changed(&parts, &app.show.lists, app.show.worn.map_or(app.look.page, |l| l.page), size, &all);
        look += t.elapsed().as_secs_f64();
        brush.draw(r, &mut buf, size.0, &parts, &app.show.lists, app.show.worn.map_or(app.look.page, |l| l.page), &v);
        super::visible::area(&v.iter().map(|s| s.at).collect::<Vec<_>>())
    };
    draw(&app, &r);
    // so many pictures more, as the window draws them while the fans turn: what one costs
    let n = arg_num(a, "--frames", 0.0) as usize;
    if n > 0 {
        let (t0, mut px, mut made) = (std::time::Instant::now(), 0, 0.0);
        for i in 0..n {
            app.show.clock = Some(1.6 + i as f64 / scene::RATE);
            let t1 = std::time::Instant::now();
            live_pictures(&mut app, &ctx, &mut r);
            made += t1.elapsed().as_secs_f64();
            px += draw(&app, &r);
        }
        println!("{} pictures, {:.2} ms each ({:.2} to lay out, {:.2} to find what changed), {}% of the window redrawn", n, t0.elapsed().as_secs_f64() * 1000.0 / n as f64, made * 1000.0 / n as f64, look * 1000.0 / n as f64, px * 100 / (n * pw * ph) as i64);
    }
    if smoke {
        println!("ok fields={} curve={} headers={} errors={} profiles={}", app.form.nums.len(), app.form.curve.len(), app.form.headers.len(), app.form.errors().len(), app.live.profiles.list.len());
        return !app.load_error.is_empty() as i32;
    }
    let Some(png) = a.get(1).filter(|p| !p.starts_with("--")) else {
        eprintln!("--render <png>");
        return 2;
    };
    let rgb: Vec<u8> = buf.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect();
    let e = (|| -> Result<(), String> {
        let f = std::fs::File::create(png).map_err(|e| e.to_string())?;
        let mut e = png::Encoder::new(std::io::BufWriter::new(f), pw as u32, ph as u32);
        e.set_color(png::ColorType::Rgb);
        e.write_header().and_then(|mut w| w.write_image_data(&rgb)).map_err(|e| e.to_string())
    })();
    match e {
        Ok(_) => {
            println!("rendered {png} {pw}x{ph}");
            0
        }
        Err(e) => {
            eprintln!("{png}: {e}");
            1
        }
    }
}

/// the live pictures as they are now. A letter that comes up between two runs of egui is fetched here: egui would hand it over
/// with its next page, and a tile that was drawn without it would stay so
fn live_pictures(app: &mut App, ctx: &Context, r: &mut Raster) {
    app.frame(ctx);
    if scene::new_letters() {
        r.letters(ctx.fonts(|f| f.image()));
        // the sheet of letters may have grown: where each one is on it is counted anew
        app.redraw(ctx);
    }
}
// ---- the real window ----
mod shell {
    use super::super::visible;
    use super::picture::{Board, Brush, Part};
    use super::*;
    use std::rc::Rc;
    use winit::application::ApplicationHandler;
    use winit::event::WindowEvent;
    use winit::event_loop::*;
    use winit::window::{Icon, Window, WindowId};

    pub enum Ev {
        Paint,
        Show,
        Close,
        Access(accesskit::Event),
    }
    impl From<egui_winit::accesskit_winit::Event> for Ev {
        fn from(e: egui_winit::accesskit_winit::Event) -> Ev {
            Ev::Access(e)
        }
    }
    use egui_winit::accesskit_winit as accesskit;
    struct Win {
        w: Rc<Window>,
        h: windows_sys::Win32::Foundation::HWND,
        state: egui_winit::State,
        bitmap: Option<visible::Bitmap>,
    }
    /// how long the old page fades into the new one, in seconds
    const FADE: f64 = 0.16;
    /// When the next pictures are due. Each stands for the same number of the screen's own pictures, the most that still make
    /// `scene::RATE` a second: 2 on a screen of 60 Hz, 4 on one of 120. So every step is shown equally long
    pub(super) struct Pace {
        /// a moment at which the screen begins a picture, and how long one takes in seconds
        at: std::time::Instant,
        one: f64,
        /// looked at Windows last
        asked: Option<std::time::Instant>,
    }
    impl Pace {
        pub(super) fn new(at: std::time::Instant, one: f64) -> Pace {
            Pace { at, one, asked: None }
        }
        /// so many of the screen's pictures for one of ours. A screen of "60 Hz" often has 59.94
        pub(super) fn each(one: f64, rate: f64) -> f64 {
            (1.0 / one / (rate * 0.998)).floor().max(1.0)
        }
        /// The moment of the next picture after the one of `was`, and never one that is gone: a picture that comes late is left
        /// out, and the next one stands where it belongs at its own time
        pub(super) fn next(&self, was: std::time::Instant, now: std::time::Instant, rate: f64) -> std::time::Instant {
            let sec = |t: std::time::Instant| if t >= self.at { (t - self.at).as_secs_f64() } else { -(self.at - t).as_secs_f64() };
            let n = Pace::each(self.one, rate);
            let mut k = (sec(was) / self.one).round() + n;
            // the last tenth of a picture is not too late yet
            let late = (sec(now) / self.one - 0.1).ceil();
            if k < late {
                k += ((late - k) / n).ceil() * n;
            }
            let t = k * self.one;
            if t >= 0.0 { self.at + std::time::Duration::from_secs_f64(t) } else { self.at - std::time::Duration::from_secs_f64(-t) }
        }
        /// the screen's own times, once a second: they drift away from the clock of the PC
        fn look(&mut self, w: &Window) {
            let now = std::time::Instant::now();
            if self.asked.is_some_and(|t| (now - t).as_secs_f64() < 1.0) {
                return;
            }
            self.asked = Some(now);
            let hz = w.current_monitor().and_then(|m| m.refresh_rate_millihertz()).map(|h| h as f64 / 1000.0).filter(|h| (20.0..=1000.0).contains(h));
            match (visible::screen_beat(), hz) {
                // the times Windows tells are those of the first screen: right for this one if it is as fast
                (Some((at, one)), hz) if hz.is_none_or(|h| (h * one - 1.0).abs() < 0.03) => (self.at, self.one) = (at, one),
                (_, Some(h)) => self.one = 1.0 / h,
                _ => {}
            }
        }
    }
    #[test]
    fn every_screen_gets_30_even_pictures_or_more() {
        let t0 = std::time::Instant::now() + std::time::Duration::from_secs(100);
        let s = std::time::Duration::from_secs_f64;
        for (hz, want) in [(59.94, 29.97), (60.0, 30.0), (75.0, 37.5), (100.0, 33.333), (119.88, 29.97), (120.0, 30.0), (144.0, 36.0), (165.0, 33.0), (239.76, 29.97), (240.0, 30.0)] {
            let p = Pace::new(t0, 1.0 / hz);
            // woken a little late each time, and once far too late
            let (mut t, mut v) = (t0 - s(0.5), vec![]);
            for i in 0..200 {
                let n = p.next(t, t + s(if i == 100 { 0.1 } else { 0.004 }), scene::RATE);
                v.push((n - t).as_secs_f64());
                t = n;
            }
            for (i, d) in v.iter().enumerate().skip(1) {
                let k = d * want;
                assert!((k - k.round()).abs() < 0.01 && if i == 100 { k > 2.9 } else { (k - 1.0).abs() < 0.01 }, "{hz} Hz, picture {i}: {d}");
            }
        }
        assert_eq!(Pace::each(1.0 / 24.0, scene::RATE), 1.0, "a slow screen gets all it can show");
    }
    /// for the tests: when each picture was meant, when it was shown, how long it took, how far its shapes moved
    struct Proof {
        file: std::path::PathBuf,
        rows: String,
    }
    struct Fade {
        old: Vec<u32>,
        new: Vec<u32>,
        from: f64,
    }
    pub struct Shell {
        pub app: App,
        ctx: Context,
        raster: Raster,
        win: Option<Win>,
        proxy: EventLoopProxy<Ev>,
        next: Option<std::time::Instant>,
        pace: Pace,
        /// the moment the pictures in the window show; none = nothing moved there
        slot: Option<std::time::Instant>,
        /// what can be seen of the window, and when that was asked
        seen: Vec<[i32; 4]>,
        seen_at: Option<std::time::Instant>,
        proof: Option<Proof>,
        /// when egui wants to run again
        page_at: std::time::Instant,
        /// what egui made last, and what of it stands in the window
        parts: Vec<Part>,
        ppp: f32,
        board: Board,
        brush: Brush,
        key: Option<PageKey>,
        /// the title bar is dark
        dark: Option<bool>,
        fade: Option<Fade>,
        /// nothing of the window could be seen when it was looked at last
        hidden: bool,
        /// the window has not been shown yet
        first: bool,
        pub error: String,
    }
    type PageKey = (Main, bool, u8, usize, Option<u32>, bool);
    /// does the old page fade into the new one? Not where Windows shows no animations
    fn fades(was: Option<PageKey>, key: PageKey, still: bool) -> bool {
        !still && was.is_some_and(|k| k != key)
    }
    #[test]
    fn a_page_fades_only_where_things_may_move() {
        let (a, b) = ((Main::Overview, false, 0, 0, None, false), (Main::Details, false, 0, 0, None, false));
        assert!(fades(Some(a), b, false) && !fades(Some(a), a, false) && !fades(None, a, false));
        assert!(!fades(Some(a), b, true), "less motion: the new page is there at once");
    }
    fn soon(sec: f64) -> std::time::Instant {
        std::time::Instant::now() + std::time::Duration::from_secs_f64(sec.clamp(0.0, 3600.0))
    }
    impl Shell {
        pub fn new(app: App, ctx: Context, proxy: EventLoopProxy<Ev>) -> Shell {
            Shell { app, ctx, raster: Raster::default(), win: None, proxy, next: None, pace: Pace::new(std::time::Instant::now(), 1.0 / 60.0), slot: None, seen: vec![], seen_at: None, proof: std::env::var_os("FANCURVE_TEST_FRAMES").map(|f| Proof { file: f.into(), rows: String::new() }), page_at: soon(0.0), parts: vec![], ppp: 1.0, board: Board::default(), brush: Brush::default(), key: None, dark: None, fade: None, hidden: false, first: true, error: String::new() }
        }
        /// `page`: egui runs, else only the live pictures move on. What nobody can see is not drawn
        fn paint(&mut self, page: bool) {
            let Some(w) = &mut self.win else { return };
            let size = w.w.inner_size();
            if size.width == 0 || size.height == 0 {
                // minimised: looked at again when Windows says that it is back
                self.hidden = true;
                self.next = Some(soon(0.5));
                return;
            };
            let size = (size.width as i32, size.height as i32);
            let all = [0, 0, size.0, size.1];
            let began = std::time::Instant::now();
            // what lies over it is looked for ten times a second, not for each picture
            if self.first {
                self.seen = vec![all];
            } else if page || self.hidden || self.seen_at.is_none_or(|t| (began - t).as_secs_f64() > 0.095) {
                (self.seen, self.seen_at) = (visible::seen(w.h), Some(began));
            }
            let seen = self.seen.clone();
            // back in sight: the readings are old by now
            let page = page || self.hidden && !seen.is_empty();
            // another size: what egui made last has the tiles of the old one
            let page = page || w.bitmap.as_ref().is_none_or(|b| b.size != size);
            self.hidden = seen.is_empty();
            // Everything in the window shows one moment: the one its picture was meant for, not the one it was drawn at. A page
            // that egui makes in between shows the moment of the last picture, so no step is longer than another
            let due = self.next.is_some_and(|t| t <= began);
            let slot = match self.next.filter(|_| due && self.slot.is_some()) {
                Some(t) if (began - t).as_secs_f64() < 0.1 => t,
                _ => self.slot.filter(|t| !due && (began - *t).as_secs_f64() < 0.1).unwrap_or(began),
            };
            let steps = self.slot != Some(slot);
            self.app.show.clock = Some(scene::clock_at(slot));
            if page {
                let inp = w.state.take_egui_input(&w.w);
                let app = &mut self.app;
                scene::letters_anew();
                let mut o = self.ctx.run_ui(inp, |ui| app.ui(ui));
                w.state.handle_platform_output(&w.w, o.platform_output);
                self.raster.textures(&o.textures_delta);
                o.textures_delta.clear();
                self.ppp = o.pixels_per_point;
                // the title bar goes with the page below it
                let dark = self.app.show.worn.map(|l| l.dark);
                if self.dark != dark {
                    self.dark = dark;
                    w.w.set_theme(dark.map(|d| if d { winit::window::Theme::Dark } else { winit::window::Theme::Light }));
                }
                self.parts = picture::parts(self.ctx.tessellate(o.shapes, self.ppp), self.ppp, size.0, size.1);
                let d = o.viewport_output.get(&ViewportId::ROOT).map(|v| v.repaint_delay).unwrap_or(std::time::Duration::MAX);
                self.page_at = soon(d.as_secs_f64().min(3600.0));
            }
            if self.hidden {
                self.fade = None;
                self.slot = None;
                self.next = Some(soon(0.5));
                return;
            }
            if steps || page {
                live_pictures(&mut self.app, &self.ctx, &mut self.raster);
            }
            let bg = self.app.show.worn.map_or(self.app.look.page, |l| l.page);
            let key = self.app.page_key();
            if w.bitmap.as_ref().is_none_or(|b| b.size != size) {
                // the old one goes first: two of them are twice the memory
                w.bitmap = None;
                w.bitmap = visible::Bitmap::new(size.0, size.1);
            }
            if let Some(m) = &mut w.bitmap {
                let (new, b) = (!m.shown, m.pixels());
                let now = scene::clock();
                if new {
                    self.board.forget();
                    self.fade = None;
                } else if fades(self.key, key, self.app.show.still) {
                    self.fade = Some(Fade { old: b.to_vec(), new: vec![0; b.len()], from: now - 0.03 });
                }
                self.key = Some(key);
                let k = self.fade.as_ref().filter(|_| !self.app.show.still).map_or(1.0, |f| (now - f.from) / FADE);
                let v: Vec<visible::Px> = if let Some(f) = self.fade.as_mut().filter(|f| k < 1.0 && f.old.len() == b.len()) {
                    let k = (k * k * (3.0 - 2.0 * k) * 256.0) as u32;
                    for r in &seen {
                        self.brush.draw(&self.raster, &mut f.new, size.0, &self.parts, &self.app.show.lists, bg, &[picture::Spot::all(*r)]);
                        for y in r[1]..r[3] {
                            let q = (y * size.0 + r[0]) as usize..(y * size.0 + r[2]) as usize;
                            for ((d, a), n) in b[q.clone()].iter_mut().zip(&f.old[q.clone()]).zip(&f.new[q]) {
                                let c = |m: u32| ((a & m) * (256 - k) + (n & m) * k) >> 8 & m;
                                *d = c(0xff00ff) | c(0xff00);
                            }
                        }
                    }
                    self.board.forget();
                    seen.clone()
                } else {
                    self.fade = None;
                    let v = self.board.changed(&self.parts, &self.app.show.lists, bg, size, &seen);
                    self.brush.draw(&self.raster, b, size.0, &self.parts, &self.app.show.lists, bg, &v);
                    picture::together(&v)
                };
                m.show(w.h, &v);
            }
            if let Some(p) = self.proof.as_mut().filter(|_| steps) {
                let done = std::time::Instant::now();
                let far = self.app.show.lists.first().zip(self.app.show.before.first()).map(|(a, b)| a.moved(b)).unwrap_or_default();
                let at = |k: f64| far.get((far.len() as f64 * k) as usize).copied().unwrap_or(0.0);
                p.rows += &format!("{:.6} {:.6} {:.3} {} {:.4} {:.4} {}\n", scene::clock_at(slot), scene::clock_at(done), (done - began).as_secs_f64() * 1000.0, far.len(), at(0.5), at(0.95), page as u8);
                if p.rows.len() > 4000 {
                    let _ = crate::files::append(&p.file, &std::mem::take(&mut p.rows));
                }
            }
            // the next picture: a fade, what moves, or a look whether what covered a part of it is gone
            let now = std::time::Instant::now();
            let rate = if self.fade.is_some() { Some(2.0 * scene::RATE) } else if self.app.moves() { Some(scene::RATE) } else { None };
            self.next = match rate {
                Some(r) => {
                    self.slot = Some(slot);
                    self.pace.look(&w.w);
                    Some(self.pace.next(slot, now, r))
                }
                None => {
                    self.slot = None;
                    Some(soon(if visible::area(&seen) < visible::area(&[all]) { 0.25 } else { 3600.0 }))
                }
            };
        }
        fn close(&mut self, el: &ActiveEventLoop) {
            // a "Keep CPU under" change still waiting is saved first
            self.app.save_target();
            el.exit();
        }
    }
    impl ApplicationHandler<Ev> for Shell {
        fn resumed(&mut self, el: &ActiveEventLoop) {
            if self.win.is_some() {
                return;
            }
            let n = 48;
            let mut px = tray::icon_pixels(n);
            px.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
            let a = Window::default_attributes()
                .with_title("Fan curve")
                .with_inner_size(winit::dpi::LogicalSize::new(1180.0, 820.0))
                .with_min_inner_size(winit::dpi::LogicalSize::new(340.0, 420.0))
                .with_visible(false)
                .with_theme(Some(if self.app.look.dark { winit::window::Theme::Dark } else { winit::window::Theme::Light }))
                .with_window_icon(Icon::from_rgba(px, n as u32, n as u32).ok());
            let r = (|| -> Result<Win, String> {
                let w = Rc::new(el.create_window(a).map_err(|e| e.to_string())?);
                let mut state = egui_winit::State::new(self.ctx.clone(), ViewportId::ROOT, &w, Some(w.scale_factor() as f32), None, Some(8192));
                state.init_accesskit(el, &w, self.proxy.clone());
                use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
                let h = match w.window_handle().map_err(|e| e.to_string())?.as_raw() {
                    RawWindowHandle::Win32(h) => h.hwnd.get() as _,
                    _ => return Err("no window of Windows".into()),
                };
                Ok(Win { w, h, state, bitmap: None })
            })();
            match r {
                Ok(w) => {
                    self.win = Some(w);
                    visible::watch_screen();
                    self.paint(true);
                    // what was drawn before the window is there is not kept by it
                    self.board.forget();
                    if let Some(w) = &self.win {
                        w.w.set_visible(true);
                        w.w.focus_window();
                        w.w.request_redraw();
                    }
                }
                Err(e) => {
                    self.error = e;
                    el.exit();
                }
            }
        }
        fn user_event(&mut self, el: &ActiveEventLoop, e: Ev) {
            match e {
                Ev::Close => self.close(el),
                Ev::Show => {
                    if let Some(w) = &self.win {
                        w.w.set_minimized(false);
                        w.w.focus_window();
                        w.w.request_redraw();
                    }
                }
                Ev::Paint => {
                    if let Some(w) = &self.win {
                        w.w.request_redraw();
                    }
                }
                Ev::Access(e) => {
                    match e.window_event {
                        // a screen reader is there: the page is described to it from the next picture on
                        accesskit::WindowEvent::InitialTreeRequested => self.ctx.enable_accesskit(),
                        accesskit::WindowEvent::ActionRequested(r) => {
                            if let Some(w) = &mut self.win {
                                w.state.on_accesskit_action_request(r);
                            }
                        }
                        accesskit::WindowEvent::AccessibilityDeactivated => self.ctx.disable_accesskit(),
                    }
                    if let Some(w) = &self.win {
                        w.w.request_redraw();
                    }
                }
            }
        }
        fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, e: WindowEvent) {
            match &e {
                WindowEvent::CloseRequested => return self.close(el),
                WindowEvent::RedrawRequested => {
                    // a picture that is due in a moment comes first: the page would hold it up
                    if self.slot.is_some() && self.next.is_some_and(|t| t <= soon(0.004)) {
                        self.page_at = soon(0.0);
                        return;
                    }
                    self.paint(true);
                    // the first one the window really shows
                    if std::mem::take(&mut self.first) {
                        self.next = Some(soon(0.1));
                    }
                    return;
                }
                // Windows may have thrown away what stood there
                WindowEvent::Resized(_) | WindowEvent::Focused(true) => {
                    self.board.forget();
                    self.seen_at = None;
                }
                _ => {}
            }
            if let Some(w) = &mut self.win {
                if w.state.on_window_event(&w.w, &e).repaint || matches!(e, WindowEvent::Resized(_)) {
                    w.w.request_redraw();
                }
            }
        }
        fn about_to_wait(&mut self, el: &ActiveEventLoop) {
            let now = std::time::Instant::now();
            if let Some(at) = self.next.filter(|_| self.win.is_some()) {
                // egui's page is made after a picture, not just before one
                let page = !self.hidden && self.page_at <= now && (self.slot.is_none() || at > soon(0.006));
                if page || at <= now {
                    // a "Keep CPU under" change is saved also when the window went out of sight before its time
                    if self.hidden && self.app.target.as_ref().is_some_and(|t| win::awake_ms() >= t.2) {
                        self.app.save_target();
                    }
                    self.paint(page);
                }
            }
            match self.next {
                Some(at) => {
                    let now = std::time::Instant::now();
                    // a page that is due waits for the picture that comes first
                    let first = self.hidden || self.slot.is_some() && self.page_at <= now && at <= soon(0.006);
                    el.set_control_flow(ControlFlow::WaitUntil(if first { at } else { at.min(self.page_at) }))
                }
                None => el.set_control_flow(ControlFlow::Wait),
            }
        }
    }
}
pub fn run(cfg: PathBuf, key: Startup, about: bool) -> i32 {
    use winit::event_loop::EventLoop;
    let el = match EventLoop::<shell::Ev>::with_user_event().build() {
        Ok(e) => e,
        Err(e) => {
            eprintln!("window: {e}");
            return 1;
        }
    };
    let ctx = Context::default();
    ctx.set_fonts(fonts());
    let mut app = App::new(cfg.clone(), key, false, None);
    app.show.still = super::visible::still();
    if about {
        (app.open, app.tab) = (true, Tab::About);
    }
    set_look(&ctx, &app.look);
    let p = el.create_proxy();
    let q = std::sync::Mutex::new(p.clone());
    ctx.set_request_repaint_callback(move |i| {
        // from a worker thread; the window's own frames plan their next one themselves
        if i.delay.is_zero() {
            let _ = q.lock().unwrap().send_event(shell::Ev::Paint);
        }
    });
    for (n, show) in [(".ShowWindow", true), (".CloseWindow", false)] {
        let q = p.clone();
        tray::on_signal(&tray::event_name(&cfg, n), move || {
            let _ = q.send_event(if show { shell::Ev::Show } else { shell::Ev::Close });
        });
    }
    let mut s = shell::Shell::new(app, ctx, p);
    if let Err(e) = el.run_app(&mut s) {
        eprintln!("window: {e}");
        return 1;
    }
    if !s.error.is_empty() {
        eprintln!("window: {}", s.error);
        return 1;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    /// the page without a window: found by accessible name, clicked and typed into as a person would
    struct Page {
        app: App,
        ctx: Context,
        dir: PathBuf,
        t: f64,
        w: f32,
        h: f32,
        nodes: Vec<(String, Rect, bool)>,
    }
    impl Page {
        fn new(name: &str, cfg: &str, files: &[(&str, &str)]) -> Page {
            let dir = std::env::temp_dir().join(format!("fancurve-gui-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let c = dir.join("fan-curve.json");
            std::fs::write(&c, cfg).unwrap();
            for f in files {
                std::fs::write(dir.join(f.0), f.1.replace("2026-01-05T08:00:00", &win::now().iso())).unwrap();
            }
            // never the real task: nothing here starts a thread, and the name does not exist
            std::env::set_var("FANCURVE_TEST_TASK", "FanCurveUnitTest");
            let mut app = App::new(c, Startup::test_key(r"Software\FanCurveAppTest\unit").unwrap(), true, Some(true));
            app.headless = false;
            app.show.main = Main::Details;
            app.read_at = u64::MAX / 2;
            app.update_asked = true;
            app.asked_at = 1;
            let ctx = Context::default();
            ctx.set_fonts(fonts());
            set_look(&ctx, &app.look);
            ctx.enable_accesskit();
            let mut p = Page { app, ctx, dir, t: 0.0, w: 1180.0, h: 4000.0, nodes: vec![] };
            p.frame(vec![]);
            p.frame(vec![]);
            p
        }
        fn frame(&mut self, events: Vec<Event>) {
            self.t += 0.1;
            // no 3 s refresh here: the files change only when a test says so
            self.app.read_at = win::awake_ms();
            let i = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(self.w, self.h))), time: Some(self.t), events, focused: true, ..Default::default() };
            let app = &mut self.app;
            let o = self.ctx.run_ui(i, |ui| app.ui(ui));
            if let Some(u) = o.platform_output.accesskit_update {
                self.nodes = u.nodes.iter().filter_map(|(_, n)| Some((n.label().or(n.value())?.to_string(), n.bounds()?, n.role() == Role::TextInput))).map(|(l, b, i)| (l, Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32)), i)).collect();
            }
        }
        /// a text box before a plain label of the same name
        fn at(&self, name: &str) -> Pos2 {
            self.nodes.iter().filter(|n| n.0 == name).max_by_key(|n| n.2).unwrap_or_else(|| panic!("no {name} on the page: {:?}", self.nodes.iter().map(|n| &n.0).collect::<Vec<_>>())).1.center()
        }
        fn press(&mut self, q: Pos2, b: PointerButton) {
            let e = |pressed| Event::PointerButton { pos: q, button: b, pressed, modifiers: Modifiers::NONE };
            self.frame(vec![Event::PointerMoved(q)]);
            self.frame(vec![e(true)]);
            self.frame(vec![e(false)]);
            self.frame(vec![]);
        }
        fn click(&mut self, name: &str) {
            let q = self.at(name);
            self.press(q, PointerButton::Primary);
        }
        fn type_in(&mut self, name: &str, text: &str) {
            self.click(name);
            self.frame(vec![Event::Key { key: Key::A, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND }]);
            self.frame(vec![Event::Text(text.into())]);
            self.frame(vec![]);
        }
        fn cfg(&self) -> J {
            store::load(&self.app.cfg).unwrap()
        }
        fn ctl(&self) -> Control {
            Control::read(&self.app.cfg)
        }
        fn has(&self, name: &str) -> bool {
            self.nodes.iter().any(|n| n.0.contains(name))
        }
    }
    impl Drop for Page {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
    const CFG: &str = include_str!("../../../fan-curve.example.json");
    const HDR: &str = r#"{"intervalSec":3,"minRpm":2600,"maxRpm":5000,"curve":[[50,2600],[86,5000]],"headers":[{"match":"System Fan #1","role":"case","enabled":true,"source":["gpu","board"],"minPct":35,"maxPct":100,"curve":[[35,35],[55,40],[75,100]]},{"match":"System Fan #4 / Pump","role":"pump","enabled":false}]}"#;
    #[test]
    fn every_temperature_of_a_text_is_found_and_no_difference() {
        let f = |s: &str| temps_in(s).into_iter().map(|(r, of, _)| format!("{of}:{}", &s[r])).collect::<Vec<_>>().join("|");
        assert_eq!(f("Warm, 50.0 to 85.3 °C"), "cpu:50.0|cpu:85.3 °C");
        assert_eq!(f("Case fans, follows hotter of GPU and board, now 45.4 °C (smoothed 45.1 °C), set 40%"), "board:45.4 °C|board:45.1 °C");
        assert_eq!(f("held at 70%: hysteresis, curve says 68% (on the way down the curve is read 3 °C higher)"), "");
        assert_eq!(f("Room (est.): outdoor + 4.0 °C (no heating), under your AC temp 24.0 °C (outdoor -3.5 °C, Hanoi)"), "room:24.0 °C|room:-3.5 °C");
        assert_eq!(f("2026-12-25 11:52:42 cpu=67.1 gpu=45.4 avg=67.3 -> 3500 rpm fan=1442 | boost=+0 (rise 0.9C) ambient=indoor 21.3C (outdoor 17.3C +4.0C unheated) <= 25C +0"), "cpu:67.1|gpu:45.4|cpu:67.3|room:21.3C|room:17.3C|room:25C");
        assert_eq!(f("cpu average 96.0 C at or over 95 C, 12 Cores, 30 to 40 rpm"), "cpu:96.0 C|cpu:95 C");
        // what the fan task writes about a distance to a temperature
        for t in ["9.2 C under target, at the floor -12% (the quietest trim that held the target here): hold", "over target for 20 s (at least 3.4 C over): trim back to 0", "over target for 30 s (mean 1.25 C over): step back +2%",
            "4.0 C under the raised target: -3% (quieter)", "2.0 C over target since the last decision, the 30 s mean 1.1 C under: the 30 s guard decides, hold", "11 C over target: fan up to 90%", "3.5 C over target: +4%, more than the profile's +20%",
            "at full speed, still 6 C over: more fan cannot cool it further", "at the highest speed set for this fan (60%), still 6 C over", "cooling down (2.0 C over target): the fan stays up for now", "back under target (4.0 C): -4%",
            "back under target (1.5 C): -1%", "inside the target band (0.4 C over): hold", "5 min with every 30 s mean at least 3 C under target", "The CPU runs 11.0 C hotter than it used to at the same power", "(temp within 3 C of the last step)",
            "rise >= 2 C, +300 rpm, 20 s", "margin 3 C, +100 rpm/C up to +900", "ceiling: released (temps 5 C under the limits)", "hysteresis 25 C is outside 0 to 20 C"] {
            assert_eq!(f(t), "", "{t}");
        }
        assert_eq!(f("CPU 70 -> 75 C, 1400 rpm -> steady 71.2 C"), "cpu:70|cpu:75 C|cpu:71.2 C");
        assert_eq!(f("no GPU temp since 10:00, last read 81 C (limit 90 C): held until it reads under 85 C"), "gpu:81 C|gpu:90 C|gpu:85 C");
        assert_eq!(f("follows the smoothed temp 61.9 °C, curve says 75% at 62.8 °C"), "cpu:61.9 °C|cpu:62.8 °C");
        assert_eq!(f("headers: System Fan #1 -> 69% (cpu+board 67.1 C), Fan 2 -> 40% (board.vrmmos 62 C)"), "cpu+board:67.1 C|board.vrmmos:62 C");
        assert_eq!(f("min(outdoor + 4 C, roomTempC 24 C)"), "room:24 C");
        assert_eq!(temps_in("outdoor -3.5 °C")[0].2, -3.5);
    }
    #[test]
    fn a_fan_of_two_sources_takes_the_limits_of_the_hotter_one() {
        let mut p = Page::new("two", CFG, &[]);
        let k = ["cpu".to_string(), "gpu.gpuhotspot".to_string()];
        let mut at = |cpu: f64, board: f64| {
            let now = win::now().iso();
            let s = format!(r#"{{"version":1,"at":"{now}","headers":[{{"name":"A"}}],"temps":[{{"key":"cpu","value":{cpu}}},{{"key":"gpu.gpuhotspot","value":{board}}}]}}"#);
            std::fs::write(p.app.cfg.with_file_name("fan-status.json"), s).unwrap();
            p.app.live = Live::read(&p.app.cfg);
            assert!(p.app.live.status.is_some());
            (p.app.hottest(&k, 60.0), p.app.reading_band("cpu", 60.0), p.app.reading_band("gpu.gpuhotspot", 60.0))
        };
        let (b, cpu, board) = at(60.0, 37.0);
        assert!(b == cpu && b != board);
        let (b, _, board) = at(40.0, 60.0);
        assert!(b == board);
        assert!([59.9, 60.0, 74.9, 75.0].map(|t| p.app.reading_band("cpu", t)) == [Band::Cool, Band::Warm, Band::Warm, Band::Hot]);
    }
    const STATUS: &str = r#"{"version":1,"at":"2026-01-05T08:00:00","backend":"lhm","headers":[{"name":"System Fan #1","role":"case","enabled":true,"rpm":900,"pct":40,"mode":"software","source":["gpu","board"],"sourceTemp":55,"curve":[[35,35],[55,40],[75,100]],"minPct":35,"maxPct":100},{"name":"System Fan #4 / Pump","role":"pump","roleWhy":"config","rpm":3100,"mode":"readonly"}],"temps":[{"key":"cpu","name":"CPU","value":60},{"key":"gpu.gpumemoryjunction","name":"NVIDIA GeForce RTX 5070 GPU Memory Junction","value":62},{"key":"gpu.gpuhotspot","name":"GPU Hot Spot","value":58},{"key":"board.system","name":"Board System","value":41}],"health":[]}"#;

    #[test]
    fn profile_buttons_pin_and_let_go() {
        let mut p = Page::new("pin", CFG, &[]);
        p.click("Profile Quiet");
        assert_eq!(p.ctl().pin.as_deref(), Some("Quiet"));
        p.click("Profile Auto");
        assert_eq!(p.ctl().pin, None);
        p.click("Adjust on the fly (learn from the thermal log)");
        assert!(!p.ctl().learning);
    }
    #[test]
    fn keep_cpu_under_is_saved_once_for_the_profile_that_ran() {
        let mut p = Page::new("target", CFG, &[]);
        let was = std::fs::read_to_string(&p.app.cfg).unwrap();
        p.click("Keep CPU under, degrees: less");
        p.click("Keep CPU under, degrees: less");
        assert_eq!(std::fs::read_to_string(&p.app.cfg).unwrap(), was, "not on every click");
        p.app.target.as_mut().unwrap().2 = 0;
        p.frame(vec![]);
        assert_eq!(p.cfg().get("profiles").get("Balanced").get("cpuTargetC").num(), Some(73.0));
        // another profile takes over while a change waits: the change goes to the one it was made for
        p.click("Keep CPU under, degrees: more");
        p.click("Profile Quiet");
        assert_eq!(p.cfg().get("profiles").get("Balanced").get("cpuTargetC").num(), Some(74.0));
        assert!(p.cfg().get("profiles").get("Quiet").get("cpuTargetC").is_null() || p.cfg().get("profiles").get("Quiet").get("cpuTargetC").num() != Some(74.0));
        // text that is no number is not saved
        p.type_in("Keep CPU under, degrees", "7x");
        assert!(p.app.target.is_none());
    }
    #[test]
    fn a_box_with_no_number_blocks_save_and_revert_brings_it_back() {
        let mut p = Page::new("box", CFG, &[]);
        p.click("Settings");
        p.click("Advanced");
        p.type_in("Min fan (rpm)", "abc");
        assert_eq!(p.app.bad.len(), 1);
        p.click("Save");
        assert_eq!(p.cfg().get("minRpm").num(), Some(2600.0));
        p.click("Revert");
        assert!(p.app.bad.is_empty() && p.app.form == p.app.was);
        p.type_in("Min fan (rpm)", "2,500");
        p.click("Save");
        assert_eq!(p.cfg().get("minRpm").num(), Some(2500.0));
        // the rest of the file is as it was
        let (a, b) = (J::parse(CFG).unwrap(), p.cfg());
        assert_eq!(a.get("curve").text(), b.get("curve").text());
        // over the max: refused with a reason, Save off
        p.type_in("Min fan (rpm)", "6000");
        p.type_in("Max fan (rpm)", "5000");
        p.click("Save");
        p.click("Fan curve");
        p.type_in("Point 1 rpm", "5500");
        assert_eq!(p.cfg().get("minRpm").num(), Some(2500.0));
        p.click("Back");
        assert!(!p.app.open);
    }
    #[test]
    fn a_fan_curve_is_edited_and_a_pump_is_not() {
        let mut p = Page::new("fans", HDR, &[("fan-status.json", STATUS)]);
        p.click("Settings");
        assert!(p.app.tab == Tab::General && !p.has("Fan curve"));
        p.click("Fans");
        p.type_in("Point 1 percent", "38");
        p.click("Save");
        assert_eq!(p.cfg().get("headers").arr()[0].get("curve").arr()[0].arr()[1].num(), Some(38.0));
        // the pump: no curve, no role to pick, only the fixed speed of 60% or more
        p.app.header = 1;
        p.frame(vec![]);
        p.frame(vec![]);
        assert!(!p.has("Point 1 percent") && !p.has("Temp source"));
        p.click("Hold the pump at a fixed speed");
        p.type_in("Pump speed, percent", "20");
        p.click("Save");
        assert_eq!(p.cfg().get("headers").arr()[1].get("pumpFixedPct").num(), Some(60.0));
    }
    #[test]
    fn the_speed_the_fan_has_is_always_on_the_chart() {
        assert_eq!(rpm_axis(2600.0, 5000.0, None), (2500.0, 5000.0, 500.0));
        assert_eq!(rpm_axis(2600.0, 5000.0, Some(4000.0)), (2500.0, 5000.0, 500.0));
        assert_eq!(rpm_axis(2600.0, 5000.0, Some(7579.0)), (2500.0, 8500.0, 1000.0));
        assert_eq!(rpm_axis(3300.0, 7600.0, Some(2300.0)), (2000.0, 8000.0, 1000.0));
        assert_eq!(rpm_axis(3300.0, 7600.0, Some(0.0)), (0.0, 8000.0, 1000.0));
        for (lo, hi) in [(2000.0, 5000.0), (2600.0, 5000.0), (3300.0, 7600.0), (2000.0, 8000.0), (3000.0, 3000.0)] {
            for r in (0..=9000).step_by(50) {
                let (a, b, st) = rpm_axis(lo, hi, Some(r as f64));
                assert!(a <= lo && a <= r as f64 && b >= hi && b >= r as f64 && ((b - a) / st).fract() == 0.0 && (b - a) / st <= 10.0, "{lo}..{hi} at {r}: {a}..{b} by {st}");
            }
        }
    }
    #[test]
    fn a_fan_is_orange_near_full_and_grey_where_nothing_is_read() {
        let p = Page::new("fanink", CFG, &[("fan-status.json", THREE)]);
        // colours are there at once, without the fade
        let (a, c) = (&p.app, p.app.look.inks());
        let n = std::cell::Cell::new(0.0);
        let f = |pct, rpm, set_only| {
            // long enough apart that nothing holds
            n.set(n.get() + 100.0);
            a.tones.at(n.get(), true);
            a.fan_inks("x", 0, pct, rpm, set_only, c).1
        };
        assert_eq!(f(Some(40.0), Some(900.0), false), [c[1]; 2]);
        assert_eq!(f(Some(50.0), Some(900.0), false), [c[2]; 2]);
        assert_eq!(f(Some(89.6), Some(2000.0), false), [c[3]; 2]);
        assert_eq!(f(Some(40.0), Some(900.0), true), [c[1], c[0]]);
        // it stands, and may still be starting; and the board sets it: neither good nor bad
        assert_eq!(f(Some(40.0), Some(0.0), false), [c[2]; 2]);
        assert_eq!(f(None, Some(900.0), false), [c[2]; 2]);
        assert_eq!(f(None, None, false), [c[0]; 2]);
    }
    /// every piece of text of one frame, of the page and of the big picture, with its colour
    fn written(p: &mut Page) -> Vec<(String, Color32)> {
        fn walk(s: &Shape, v: &mut Vec<(String, Color32)>) {
            match s {
                Shape::Vec(a) => a.iter().for_each(|s| walk(s, v)),
                Shape::Text(t) => {
                    for x in &t.galley.job.sections {
                        let c = t.override_text_color.unwrap_or(if x.format.color == Color32::PLACEHOLDER { t.fallback_color } else { x.format.color });
                        v.push((t.galley.job.text[x.byte_range.start.0..x.byte_range.end.0].into(), c));
                    }
                }
                _ => {}
            }
        }
        scene::SAID.with(|s| s.borrow_mut().clear());
        let mut v = vec![];
        for _ in 0..2 {
            let i = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(p.w, p.h))), focused: true, ..Default::default() };
            let app = &mut p.app;
            app.read_at = win::awake_ms();
            v.clear();
            p.ctx.run_ui(i, |ui| app.ui(ui)).shapes.iter().for_each(|s| walk(&s.shape, &mut v));
        }
        v.extend(scene::SAID.with(|s| s.take()));
        v
    }
    /// the pieces of text of these frames, each with its colour and the whole text it is a part of ("" in a picture)
    fn pieces(p: &mut Page, events: Vec<Event>) -> Vec<(String, Color32, String)> {
        fn walk(s: &Shape, v: &mut Vec<(String, Color32, String)>) {
            match s {
                Shape::Vec(a) => a.iter().for_each(|s| walk(s, v)),
                Shape::Text(t) => {
                    for x in &t.galley.job.sections {
                        let c = t.override_text_color.unwrap_or(if x.format.color == Color32::PLACEHOLDER { t.fallback_color } else { x.format.color });
                        v.push((t.galley.job.text[x.byte_range.start.0..x.byte_range.end.0].into(), c, t.galley.job.text.clone()));
                    }
                }
                _ => {}
            }
        }
        let mut v = vec![];
        let hover = !events.is_empty();
        for e in [events, vec![], vec![]].into_iter().skip(!hover as usize) {
            scene::SAID.with(|s| s.borrow_mut().clear());
            p.t += 0.7;
            p.app.read_at = win::awake_ms();
            let i = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(p.w, p.h))), time: Some(p.t), events: e, focused: true, ..Default::default() };
            let app = &mut p.app;
            let o = p.ctx.run_ui(i, |ui| app.ui(ui));
            if let Some(u) = &o.platform_output.accesskit_update {
                p.nodes = u.nodes.iter().filter_map(|(_, n)| Some((n.label().or(n.value())?.to_string(), n.bounds()?, n.role() == Role::TextInput))).map(|(l, b, i)| (l, Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32)), i)).collect();
            }
            v.clear();
            o.shapes.iter().for_each(|s| walk(&s.shape, &mut v));
        }
        v.extend(scene::SAID.with(|s| s.take()).into_iter().map(|(t, c)| (t, c, String::new())));
        v
    }
    /// What is a number with a unit, or a word like one of a state, and is no reading: it stays plain. Everything else has to
    /// have a tone, so a new place that forgets it fails below. Add here only what somebody sets, a mark of a scale, or a
    /// sentence, and add it to places.md of the change too. (a part of this piece of text, why)
    const PLAIN: [(&str, &str); 23] = [
        ("limit", "a limit you set"), ("Limit ", "a limit you set"), ("Keep under", "a limit you set"),
        ("Held at", "a sentence"), ("of max (idle", "the idle speed is a setting; the percent before it has its colour"),
        ("Warm from", "a setting"), ("Hot from", "a setting"),
        (" or less", "the borders of a colour"), (" or more", "the borders of a colour"), (", under ", "the borders of a colour"),
        (", 65 to 70 °C", "the borders of a colour"), (", 70 to 78 °C", "the borders of a colour"), (", 90 to 120 W", "the borders of a colour"),
        ("outdoor", "where the room comes from, a sentence"), ("The pump turns", "the message of the cooling check"),
        ("Steady: ", "a sentence"), ("trims its speed", "a sentence"), ("never under 20%", "a sentence"),
        ("How warm and how loud", "a sentence"), ("something is too hot", "a sentence"), ("when idle", "a sentence"),
        ("when the CPU was hot", "a sentence"), ("while the PC is cool", "a sentence"),
    ];
    /// what in this piece of text looks like a reading: a number with a unit, or a word that says how something stands
    fn like_a_reading(t: &str) -> Option<String> {
        const UNITS: [&str; 8] = ["%", "°", " °C", "\u{a0}°C", " rpm", " W", " MHz", " °"];
        const STATES: [&str; 22] = ["cool", "normal", "warm", "hot", "Cool", "Normal", "Warm", "Hot", "Calm", "Too hot", "Cooling down", "Getting warmer", "Holding steady", "Full speed for safety", "Light", "Busy", "Heavy", "Low", "Mid", "High", "Stands", "no warnings"];
        let mut i = 0;
        while let Some(a) = t[i..].find(|c: char| c.is_ascii_digit()).map(|a| i + a) {
            let e = t[a..].find(|c: char| !c.is_ascii_digit() && c != '.').map_or(t.len(), |e| a + e);
            // "+3%" is a change, neither much nor little
            if !t[..a].ends_with(['+', '-']) && UNITS.iter().any(|u| t[e..].starts_with(u)) {
                return Some(t[a..].chars().take(12).collect());
            }
            i = e;
        }
        let words = format!(" {} ", t.replace([',', '.', ':', '(', ')', '\n'], " "));
        STATES.iter().filter(|s| words.contains(&format!(" {s} "))).max_by_key(|s| s.len()).map(|s| s.to_string())
    }
    /// The state of everything that is read, in many states of the PC, on every page, in every theme, drawer and tip. The
    /// tones have colours here that nothing else has: a reading drawn in any other colour, be it plain white, is found
    #[test]
    fn a_new_place_that_shows_a_reading_without_a_tone_is_found() {
        struct Off;
        impl Drop for Off {
            fn drop(&mut self) {
                tone::MARK.with(|m| m.set(false));
            }
        }
        let _off = Off;
        tone::MARK.with(|m| m.set(true));
        let (mut seen, mut tones, mut used) = (0, std::collections::HashSet::new(), std::collections::HashSet::new());
        // numbers no scale and no setting has: a piece with one of them is that reading, with its unit or without
        let mut bad = std::collections::BTreeMap::new();
        let mut look = |p: &mut Page, who: &str, events: Vec<Event>, own: &[&str]| {
            for (t, c, all) in pieces(p, events) {
                let icon = t.chars().all(|c| ('\u{e000}'..='\u{f8ff}').contains(&c));
                if let (Some(k), false) = (tone::MARKS.iter().position(|m| *m == c), icon || t.trim().is_empty()) {
                    (seen, _) = (seen + 1, tones.insert(k));
                    // and a name or a label never has one
                    let n = t.trim_matches([' ', '\u{2007}', '\u{a0}']);
                    let bare = n.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
                    let unit = ["", "%", "°", "°C", "rpm", "W", "MHz"].contains(&bare.trim_start_matches([' ', '\u{a0}']));
                    let word = ["-", "no reading", "No reading", "No new reading", "No new readings", "No CPU reading", "no rpm reading", "No warnings", "1 warning", "no warnings", "Max fan", "Max", "Over the set max", "Fan control is off", "Looking at the fans", "now", "average", "not known"].contains(&n);
                    if !(unit || word || like_a_reading(n).is_some_and(|w| w == n)) {
                        bad.entry(format!("{t:?} of {all:?} is no value, and has a tone")).or_insert(who.to_string());
                    }
                    continue;
                }
                // what is typed or stands on an axis is a number alone
                let (whole, mine) = (if all.is_empty() { &t } else { &all }, own.iter().find(|n| t.contains(**n)).map(|n| n.to_string()));
                // the scales of the pictures: 50°, 60°
                let mark = t.strip_suffix('°').is_some_and(|n| n.len() == 2 && n.ends_with('0')) || t == "Cool" && who.contains("settings");
                let plain = like_a_reading(&t).and(PLAIN.iter().position(|x| t.contains(x.0)));
                used.extend(plain);
                if let Some(w) = mine.or(like_a_reading(&t).filter(|_| !mark && plain.is_none())) {
                    bad.entry(format!("{w:?} in {t:?} of {whole:?} has no tone")).or_insert(who.to_string());
                }
            }
        };
        let pages = |p: &mut Page, who: &str, own: &[&str], tips: bool, look: &mut dyn FnMut(&mut Page, &str, Vec<Event>, &[&str])| {
            p.ctx.all_styles_mut(|s| s.interaction.tooltip_delay = 0.0);
            // "Cool" is also the name of a profile, and in Settings of a ready curve
            p.app.live.profiles.list.iter_mut().filter(|e| e.name == "Cool").for_each(|e| e.name = "Ice".into());
            p.app.show.still = true;
            let over = |p: &mut Page, who: String, look: &mut dyn FnMut(&mut Page, &str, Vec<Event>, &[&str])| {
                look(p, &who, vec![], own);
                if tips {
                    let mut at: Vec<Pos2> = p.nodes.iter().filter(|n| n.1.width() < 700.0 && n.1.height() < 300.0).map(|n| n.1.center()).collect();
                    at.dedup();
                    for q in at {
                        look(p, &format!("{who}, tip at {q:?}"), vec![Event::PointerMoved(q)], own);
                    }
                    look(p, &who, vec![Event::PointerGone], own);
                }
            };
            for size in [(1180.0, 820.0), (520.0, 900.0)] {
                (p.app.open, p.app.show.main, p.app.show.drawer) = (false, Main::Overview, None);
                (p.w, p.h) = size;
                for i in 0..scene::THEMES.len() {
                    p.app.show.theme = i;
                    let fans = p.app.show.shot.fans.len();
                    for d in std::iter::once(None).chain([Some(scene::Hit::Temps)]).chain((0..fans).map(|f| Some(scene::Hit::Fan(f)))).take(if i == 0 { 9 } else { 1 }) {
                        p.app.show.drawer = d;
                        if tips && i == 0 && size.0 > 600.0 { over(p, format!("{who}, {} {d:?}", scene::THEMES[i].id), look) } else { look(p, &format!("{who}, {size:?} {} {d:?}", scene::THEMES[i].id), vec![], own) }
                    }
                    p.app.show.drawer = None;
                }
                (p.app.show.main, p.h) = (Main::Details, 4000.0);
                if size.0 > 600.0 { over(p, format!("{who}, details"), look) } else { look(p, &format!("{who}, narrow details"), vec![], own) }
                p.app.open = true;
                for tab in [Tab::General, Tab::Fans, Tab::Profiles, Tab::Curve, Tab::Advanced, Tab::About] {
                    p.app.tab = tab;
                    look(p, &format!("{who}, settings {}", tab as u8), vec![], own);
                }
            }
            p.app.open = false;
        };
        // a PC: cool, near the limit, over it, too hot, nothing read, old readings
        let board = |p: &mut Page, cpu: Option<f64>, pct: f64, rpm: f64, pump: f64, w: f64, health: &str, old: bool| {
            let n = |v: Option<f64>| v.map_or("null".into(), |v| v.to_string());
            let at = if old { win::now().plus(-900.0).iso() } else { win::now().iso() };
            let g = cpu.map(|c| c - 8.4);
            let fan = |name: &str, more: &str| format!(r#"{{"name":"{name}","role":"case","pct":{pct},"rpm":{rpm},"curvePct":{},"trimPct":3,"source":["cpu"],"sourceTemp":{},"smoothTemp":{},"curve":[[40,26],[88,100]]{more}}}"#, pct - 1.0, n(cpu), n(cpu.map(|c| c - 0.3)));
            let s = format!(r#"{{"version":1,"at":"{at}","headers":[{},{},{{"name":"Rear","role":"case","rpm":713,"mode":"default","source":["gpu"]}},{{"name":"Pump","role":"pump","pct":{},"rpm":{pump},"mode":"fixed"}}],"cpuPowerW":{w},"cpuMHz":1312,"cpuMaxMHz":4913,"temps":[{{"key":"cpu","name":"CPU","value":{}}},{{"key":"gpu","name":"GPU","value":{}}},{{"key":"board.vrmmos","name":"VRM MOS","value":{}}}],"health":[{health}]}}"#,
                fan("System Fan #1", r#","mode":"software","heldWhy":"held at 41%: hysteresis, curve says 38%""#), fan("Front", r#","mode":"monitor""#), pct + 2.0, n(cpu), n(g), n(g));
            std::fs::write(p.app.cfg.with_file_name("fan-status.json"), s).unwrap();
            let log: String = (1..30).rev().map(|i| format!("{},Balanced,0,{},{},{w},10,\"System Fan #1={pct}%/{rpm}rpm/50C/+0\",1312,4913\n", win::now().plus(-10.0 * i as f64).log(), cpu.map_or(String::new(), |v| v.to_string()), g.map_or(String::new(), |v| v.to_string()))).collect();
            std::fs::write(p.app.cfg.with_file_name("thermal-log.csv"), log).unwrap();
            p.app.live = Live::read(&p.app.cfg);
            p.app.live.room = Some((21.7, "your AC temp 24 °C (outdoor + 4 °C would be warmer)".into()));
            p.app.show.hist = Default::default();
            p.app.remember();
        };
        let slow = r#"{"kind":"pump","target":"Pump","message":"The pump turns at 2000 rpm, it was 3200 rpm","since":"2026-01-05T08:00:00"}"#;
        for (who, cpu, pct, rpm, pump, w, health, old) in [("cool", Some(53.3), 41.0, 817.0, 3127.0, 47.0, "", false), ("near", Some(66.3), 63.0, 1217.0, 3127.0, 93.0, "", false), ("over", Some(76.3), 93.0, 1817.0, 2011.0, 133.0, slow, false),
            ("too hot", Some(91.3), 99.0, 1917.0, 0.0, 143.0, slow, false), ("none", None, 41.0, 817.0, 3127.0, 47.0, "", false), ("old", Some(53.3), 41.0, 817.0, 3127.0, 47.0, "", true)] {
            let mut p = Page::new(&format!("places-{}", who.replace(' ', "-")), HDR, &[]);
            board(&mut p, cpu, pct, rpm, pump, w, health, old);
            let text = [rpm, pump, w].map(|v| v.to_string());
            let t = cpu.map_or("713".into(), |c| format!("{c:.1}"));
            // 0 and 47 are also numbers of a scale or a time
            let own: Vec<&str> = text.iter().map(|t| t.as_str()).filter(|t| t.len() > 2).chain([t.as_str(), "4913", "1312", "21.7", "713"]).collect();
            pages(&mut p, who, &own, who == "cool" || who == "over", &mut look);
        }
        // a laptop, with its one curve, at rest and at its limit
        for (who, cpu, rpm) in [("laptop", 51.3, 2317), ("hot laptop", 84.3, 4917)] {
            let auto = format!(r#"{{"at":"{}","profile":"Balanced","cpuPowerW":23,"cpuMHz":1312,"cpuMaxMHz":4913,"fans":[{{"name":"fan","mode":"razer","rpm":{rpm},"setRpm":{rpm}}}],"now":{{"cpu":{cpu},"gpu":44.7,"avg":{},"rpm":{rpm},"curve":2600,"measured":true,"why":""}}}}"#, win::now().iso(), cpu - 1.2);
            let mut p = Page::new("places-lap", CFG, &[("fan-auto.json", &auto), ("fan-curve.log", "2026-01-05 08:00:00 fan backend: razer (direct, x)\n")]);
            p.app.remember();
            let (t, r, a) = (format!("{cpu:.1}"), rpm.to_string(), format!("{:.1}", cpu - 1.2));
            pages(&mut p, who, &[&t, &r, &a, "4913", "1312"], who == "laptop", &mut look);
        }
        assert!(bad.is_empty(), "a reading asks tone.rs; what is none goes into PLAIN with its reason:\n{}", bad.iter().map(|(a, b)| format!("{b}: {a}\n")).collect::<String>());
        // and the list has nothing that is not drawn, so that it cannot hide what comes later
        let idle: Vec<_> = PLAIN.iter().enumerate().filter(|x| !used.contains(&x.0)).map(|x| x.1.0).collect();
        assert!(idle.is_empty(), "not needed in PLAIN: {idle:?}");
        assert!(seen > 2000 && tones.len() == 5, "{seen} values, tones {tones:?}");
    }
    /// The owner's screen: 14 under the limit, 42 W, the top core at its highest, a cool room, a pump that holds its speed.
    /// And what each of them turns to, with the state word always like the CPU's number
    #[test]
    fn what_is_cool_or_easy_is_blue_and_each_reading_has_its_own_steps() {
        let mut p = Page::new("steps", HDR, &[]);
        p.app.show.main = Main::Overview;
        (p.w, p.h) = (1180.0, 820.0);
        let limit = p.app.live.profiles.prof(&p.app.live.active()).cpu;
        let page = p.app.look.inks();
        // (under the limit, W, top core MHz, room, pump rpm, slow) -> the word and the tones of CPU, W, MHz, room, pump
        use Tone::*;
        for (i, (under, w, mhz, room, pump, slow, highest, word, want)) in [
            (14.0, 42.0, 5050.0, 21.9, 3261.0, false, true, "", [Blue, Blue, Blue, Blue, Blue]),
            (14.0, 36.0, 1200.0, 24.9, 3261.0, false, true, "", [Blue, Blue, Blue, Blue, Blue]),
            // until the highest is known: 150 W, and no clock is held against anything
            (14.0, 42.0, 1200.0, 25.0, 3261.0, false, false, "", [Blue, Blue, Blue, White, Blue]),
            (14.0, 90.0, 3000.0, 25.0, 3261.0, false, false, "", [Blue, White, White, White, Blue]),
            (7.0, 60.0, 4000.0, 30.0, 2000.0, true, true, "", [White, White, White, Orange, Orange]),
            // as slow as before, and now at the limit: heat holds it back
            (-1.0, 70.0, 4000.0, 35.0, 3261.0, false, true, "", [Orange, Orange, Orange, Red, Blue]),
            (-9.0, 83.0, 5000.0, 21.9, 3261.0, false, true, "Too hot", [Red, Orange, Blue, Blue, Blue]),
        ].into_iter().enumerate() {
            let cpu = limit - under;
            let health = if slow { r#"{"kind":"pump","target":"Pump","message":"The pump turns at 2000 rpm, it was 3261 rpm","since":"2026-01-05T08:00:00"}"# } else { "" };
            let s = format!(r#"{{"version":1,"at":"{}","headers":[{{"name":"Pump","role":"pump","rpm":{pump},"mode":"fixed"}}],"cpuPowerW":{w},"cpuMaxMHz":{mhz},"temps":[{{"key":"cpu","name":"CPU","value":{cpu}}}],"health":[{health}]}}"#, win::now().iso());
            std::fs::write(p.app.cfg.with_file_name("fan-status.json"), s).unwrap();
            let past: String = (1..if highest { 400 } else { 40 }).rev().map(|i| format!("{},Balanced,0,{cpu},,{},10,\"\",400,5050\n", win::now().plus(-10.0 * i as f64).log(), if i % 2 == 0 { 30 } else { 83 })).collect();
            std::fs::write(p.app.cfg.with_file_name("thermal-log.csv"), past).unwrap();
            let _ = std::fs::remove_file(p.app.cfg.with_file_name("fan-peak.json"));
            p.app.live = Live::read(&p.app.cfg);
            p.app.live.room = Some((room, String::new()));
            (p.app.peaks, p.app.tones, p.app.show.hist, p.app.show.motion) = (crate::app::peak::Peaks::new(&p.app.cfg), Default::default(), Default::default(), Default::default());
            p.app.remember();
            let t = written(&mut p);
            let has = |s: &str, k: Tone| {
                let c: Vec<Color32> = t.iter().filter(|x| x.0 == s).map(|x| x.1).collect();
                let big = crate::app::scene::INKS;
                assert!(!c.is_empty() && c.iter().all(|c| [page[k as usize], big[k as usize]].contains(c)), "{i}: {s:?} is not {k:?}: {c:?} in {t:?}");
            };
            for (v, k) in [format!("{w} W"), format!("{mhz} MHz"), format!("{room:.1} °C"), format!("{pump} rpm")].iter().zip(&want[1..]) {
                has(v, *k);
            }
            has(&format!("{cpu}°"), want[0]);
            let said = ["Calm", "Cooling down", "Holding steady", "Getting warmer", "Too hot"].into_iter().find(|s| t.iter().any(|x| x.0 == *s)).expect("a state word");
            assert!(word.is_empty() || said == word, "{i}: {said}");
            has(said, want[0]);
        }
    }
    #[test]
    fn the_clock_of_a_cpu_at_its_limit_does_not_flicker() {
        let mut p = Page::new("held", HDR, &[]);
        p.app.show.main = Main::Overview;
        (p.w, p.h) = (1180.0, 820.0);
        let limit = p.app.live.profiles.prof(&p.app.live.active()).cpu;
        let past: String = (1..400).rev().map(|i| format!("{},Balanced,0,50,,{},10,\"\",400,5050\n", win::now().plus(-10.0 * i as f64).log(), if i % 2 == 0 { 30 } else { 83 })).collect();
        std::fs::write(p.app.cfg.with_file_name("thermal-log.csv"), past).unwrap();
        // at the limit, a little under it and back, then clearly under it
        for (i, (under, orange)) in [(0.4, true), (0.6, true), (0.4, true), (0.6, true), (3.0, false), (0.6, false)].into_iter().enumerate() {
            let s = format!(r#"{{"version":1,"at":"{}","headers":[{{"name":"Pump","role":"pump","rpm":3000,"mode":"fixed"}}],"cpuPowerW":70,"cpuMaxMHz":4200,"temps":[{{"key":"cpu","name":"CPU","value":{}}}],"health":[]}}"#, win::now().iso(), limit - under);
            std::fs::write(p.app.cfg.with_file_name("fan-status.json"), s).unwrap();
            p.app.live = Live::read(&p.app.cfg);
            p.app.remember();
            let t = written(&mut p);
            let c: Vec<Color32> = t.iter().filter(|x| x.0 == "4200 MHz").map(|x| x.1).collect();
            let want = [p.app.look.inks()[Tone::Orange as usize], crate::app::scene::INKS[Tone::Orange as usize]];
            assert!(!c.is_empty() && c.iter().all(|c| want.contains(c) == orange), "{i}: {c:?}");
        }
    }
    #[test]
    fn a_clock_held_back_by_heat_is_orange_whatever_the_power_is() {
        let mut p = Page::new("throttle", HDR, &[]);
        p.app.show.main = Main::Overview;
        (p.w, p.h) = (1180.0, 820.0);
        assert_eq!(p.app.live.profiles.prof(&p.app.live.active()).cpu, 75.0);
        // the highest: 83 W and 5050 MHz
        let past: String = (1..400).rev().map(|i| format!("{},Balanced,0,50,,{},10,\"\",400,5050\n", win::now().plus(-10.0 * i as f64).log(), if i % 2 == 0 { 30 } else { 83 })).collect();
        std::fs::write(p.app.cfg.with_file_name("thermal-log.csv"), past).unwrap();
        let mut clock = |cpu: f64, w: f64, mhz: f64, anew: bool, want: Tone| {
            let s = format!(r#"{{"version":1,"at":"{}","headers":[{{"name":"Pump","role":"pump","rpm":3000,"mode":"fixed"}}],"cpuPowerW":{w},"cpuMaxMHz":{mhz},"temps":[{{"key":"cpu","name":"CPU","value":{cpu}}}],"health":[]}}"#, win::now().iso());
            std::fs::write(p.app.cfg.with_file_name("fan-status.json"), s).unwrap();
            p.app.live = Live::read(&p.app.cfg);
            if anew {
                p.app.tones = Default::default();
            }
            p.app.remember();
            let t = written(&mut p);
            let c: Vec<Color32> = t.iter().filter(|x| x.0 == format!("{mhz} MHz")).map(|x| x.1).collect();
            let ok = [p.app.look.inks()[want as usize], crate::app::scene::INKS[want as usize]];
            assert!(!c.is_empty() && c.iter().all(|c| ok.contains(c)), "{cpu} C, {w} W, {mhz} MHz is not {want:?}: {c:?}");
        };
        use Tone::*;
        clock(75.0, 49.0, 3500.0, true, Orange);
        clock(77.0, 42.0, 3000.0, true, Orange);
        clock(80.0, 45.0, 3000.0, true, Orange);
        clock(67.0, 49.0, 3500.0, true, White);
        clock(45.0, 20.0, 3000.0, true, Blue);
        // from held back to idle, one step after the other: white lies between
        clock(75.0, 49.0, 3500.0, true, Orange);
        clock(75.0, 46.0, 3500.0, false, Orange);
        clock(75.0, 20.0, 3500.0, false, Orange);
        clock(72.0, 20.0, 3500.0, false, White);
        // the CPU number holds its orange down to here
        clock(69.0, 20.0, 3500.0, false, White);
        clock(60.0, 20.0, 3500.0, false, Blue);
        // "hardly any load" has its own small hold: under 37 W of 83, loaded until more than 2 under that
        clock(60.0, 36.0, 3500.0, false, Blue);
        clock(60.0, 38.0, 3500.0, false, White);
        clock(60.0, 35.0, 3500.0, false, White);
        clock(60.0, 34.0, 3500.0, false, Blue);
    }
    /// hot, cool and unread readings on every page and in every theme: no reading is written without its colour
    #[test]
    fn no_reading_is_drawn_without_the_colour_of_the_rule() {
        // a header of the config, so that Settings, Fans has its line about it
        let names = ["System Fan #1".to_string(), "Front".to_string()];
        let l = Look::new(true);
        let toned = [l.warm, l.hot];
        for (case, cpu, gpu, pct) in [("hot", Some(97.0), Some(91.0), 93.0), ("cool", Some(52.0), Some(47.0), 41.0), ("none", None, None, 41.0)] {
            let mut p = Page::new(&format!("tone-{case}"), HDR, &[]);
            readings(&mut p, cpu, gpu, pct, &names);
            p.app.show.main = Main::Overview;
            (p.w, p.h) = (1180.0, 820.0);
            let mut pages: Vec<(String, Vec<(String, Color32)>)> = vec![];
            for i in 0..scene::THEMES.len() {
                p.app.show.theme = i;
                for d in [None, Some(scene::Hit::Temps), Some(scene::Hit::Fan(0))] {
                    p.app.show.drawer = d;
                    pages.push((format!("{} {d:?}", scene::THEMES[i].id), written(&mut p)));
                }
            }
            p.app.show.drawer = None;
            (p.app.show.main, p.h) = (Main::Details, 4000.0);
            pages.push(("details".into(), written(&mut p)));
            (p.app.open, p.app.tab) = (true, Tab::Fans);
            pages.push(("settings, fans".into(), written(&mut p)));
            for (page, t) in &pages {
                // a limit and the temperature scale of a chart are no readings: only what was read is looked at
                let lit = |n: &&(String, Color32)| toned.contains(&n.1);
                if case != "hot" {
                    let off: Vec<_> = t.iter().filter(|t| ["52", "47", "41%", "820"].iter().any(|n| t.0.contains(n)) || t.0 == "-" || t.0.contains("no reading")).filter(lit).collect();
                    assert!(off.is_empty(), "{case}, {page}: {off:?}");
                    continue;
                }
                let plain: Vec<_> = t.iter().filter(|t| ["97", "91", "93%", "1860"].iter().any(|n| t.0.contains(n)) && !toned.contains(&t.1)).collect();
                assert!(plain.is_empty(), "{page}: {plain:?}");
                assert!(t.iter().any(|t| lit(&t)), "{page}: nothing is coloured");
            }
        }
    }
    /// too hot, every theme, page and drawer, wide and narrow: what has a colour of the rule is a number with its unit, or
    /// a word that is itself the value. No name and no label ever is
    #[test]
    fn no_name_or_label_is_drawn_in_a_tone_colour() {
        let names = ["System Fan #1".to_string(), "Front".to_string()];
        let l = Look::new(true);
        let toned = [l.warm, l.hot, scene::INKS[3], scene::INKS[4]];
        let words = ["Too hot", "Holding steady", "Calm", "Getting warmer", "Cooling down", "Full speed for safety", "hot", "warm", "Hot", "Warm", "High", "Stands", "Max", "Over the set max", "°C", "%", "rpm"];
        let value = |t: &str| {
            let t = t.trim_matches([' ', '\u{2007}', '\u{a0}']);
            let n = t.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
            words.contains(&t) || n.len() < t.len() && ["", "%", "°", "°C", "rpm", "W", "MHz"].contains(&n.trim_start_matches([' ', '\u{a0}']))
                // a warning sign is a picture, not a word
                || t.chars().all(|c| ('\u{e000}'..='\u{f8ff}').contains(&c))
        };
        let mut p = Page::new("tone-names", HDR, &[]);
        readings(&mut p, Some(97.0), Some(91.0), 93.0, &names);
        for size in [(1180.0, 820.0), (520.0, 900.0)] {
            let mut pages: Vec<(String, Vec<(String, Color32)>)> = vec![];
            (p.app.open, p.app.show.main) = (false, Main::Overview);
            (p.w, p.h) = size;
            for i in 0..scene::THEMES.len() {
                p.app.show.theme = i;
                for d in [None, Some(scene::Hit::Temps), Some(scene::Hit::Fan(0))] {
                    p.app.show.drawer = d;
                    pages.push((format!("{} {d:?}", scene::THEMES[i].id), written(&mut p)));
                }
            }
            p.app.show.drawer = None;
            p.app.show.picker = true;
            pages.push(("theme picker".into(), written(&mut p)));
            p.app.show.picker = false;
            (p.app.show.main, p.h) = (Main::Details, 4000.0);
            pages.push(("details".into(), written(&mut p)));
            p.app.open = true;
            for tab in [Tab::General, Tab::Fans] {
                p.app.tab = tab;
                pages.push((format!("settings {}", tab as u8), written(&mut p)));
            }
            for (page, t) in &pages {
                let off: Vec<_> = t.iter().filter(|t| toned.contains(&t.1) && !t.0.trim().is_empty() && !value(&t.0)).collect();
                assert!(off.is_empty(), "{size:?}, {page}: {off:?}");
            }
        }
    }
    /// the page after `n` frames that are a second apart; no colour may be on its way in two of them
    fn later(p: &mut Page, n: usize) -> Vec<(String, Color32)> {
        let (mut t, mut was) = (vec![], false);
        for _ in 0..n {
            let at = p.app.show.clock.unwrap_or(1000.0) + 1.0;
            p.app.show.clock = Some(at);
            t = written(p);
            let fades = p.app.tones.fading();
            assert!(!fades || !was, "a fade runs on");
            was = fades;
        }
        t
    }
    /// every piece that holds this text has one of these colours; None = neither orange nor red
    fn toned(t: &[(String, Color32)], text: &str, want: Option<Color32>, who: &str) {
        let l = Look::new(true);
        let mut of: Vec<_> = t.iter().filter(|t| t.0.trim().starts_with(text)).collect();
        if want.is_none() && of.is_empty() {
            // a line in one colour is one piece
            of = t.iter().filter(|t| t.0.contains(text)).collect();
        }
        assert!(!of.is_empty(), "{who}: no {text} on the page: {t:?}");
        // the big pictures have a red and an orange of their own
        let same = |c: Color32| match want {
            Some(w) => c == w || w == l.hot && c == scene::INKS[4] || w == l.warm && c == scene::INKS[3],
            None => ![l.hot, l.warm, scene::INKS[3], scene::INKS[4]].contains(&c),
        };
        assert!(of.iter().all(|t| same(t.1)), "{who}: {text} should be {want:?}: {of:?}");
    }
    /// fans of a board: (name, percent, rpm, mode, percent of the curve), all on the CPU
    fn board(p: &mut Page, now: f64, smooth: f64, fans: &[(&str, f64, f64, &str, f64)]) {
        let hs: Vec<String> = fans.iter().map(|f| format!(r#"{{"name":"{}","role":"case","pct":{},"rpm":{},"mode":"{}","curvePct":{},"source":["cpu"],"sourceTemp":{now},"smoothTemp":{smooth},"curve":[[40,26],[88,100]]}}"#, f.0, f.1, f.2, f.3, f.4)).collect();
        let s = format!(r#"{{"version":1,"at":"{}","headers":[{}],"temps":[{{"key":"cpu","name":"CPU","value":{now}}}],"health":[]}}"#, win::now().iso(), hs.join(","));
        std::fs::write(p.app.cfg.with_file_name("fan-status.json"), s).unwrap();
        p.app.live = Live::read(&p.app.cfg);
        p.app.remember();
    }
    #[test]
    fn two_values_of_one_sensor_or_of_one_name_keep_their_own_colours() {
        let l = Look::new(true);
        let (red, orange) = (Some(l.hot), Some(l.warm));
        for (now, smooth, a, b) in [(82.0, 82.0, red, red), (82.0, 76.0, red, orange), (76.0, 82.0, orange, red), (72.0, 66.0, orange, None), (66.0, 72.0, None, orange)] {
            let mut p = Page::new("two-temps", CFG, &[]);
            board(&mut p, now, smooth, &[("Fan A", 50.0, 900.0, "software", 50.0)]);
            let t = later(&mut p, 20);
            toned(&t, &format!("{now:.1}"), a, "now");
            toned(&t, &format!("{smooth:.1}"), b, "smoothed");
        }
        // two fans of one name
        let mut p = Page::new("two-fans", CFG, &[]);
        board(&mut p, 50.0, 50.0, &[("Fan A", 95.0, 1900.0, "software", 94.0), ("Fan A", 40.0, 800.0, "software", 91.0)]);
        for main in [Main::Details, Main::Overview] {
            p.app.show.main = main;
            let t = later(&mut p, 20);
            toned(&t, "95%", orange, "the first fan");
            toned(&t, "40%", None, "the second fan");
            if main == Main::Details {
                toned(&t, "1900", orange, "the first fan");
                toned(&t, "800", None, "the second fan");
                toned(&t, "curve ", None, "a label");
                toned(&t, "91%", orange, "what the second curve asks for");
            }
        }
        // a laptop: the reading and the average
        for (now, avg, a, b) in [(82.0, 72.0, red, orange), (72.0, 82.0, orange, red), (67.0, 61.0, orange, None), (61.0, 67.0, None, orange)] {
            let mut p = lap("two-lap", "Balanced", r#","rpm":2800,"setRpm":2800"#, r#","rpm":2790,"curve":2800,"why":"""#);
            let f = p.app.cfg.with_file_name("fan-auto.json");
            std::fs::write(&f, std::fs::read_to_string(&f).unwrap().replace(r#""cpu":65,"avg":65"#, &format!(r#""cpu":{now},"avg":{avg}"#))).unwrap();
            p.app.live = Live::read(&p.app.cfg);
            p.app.remember();
            let t = later(&mut p, 20);
            toned(&t, &format!("{now:.1}"), a, "the reading");
            // the chart and the sentence under it
            assert!(t.iter().filter(|t| t.0.contains(&format!("{avg:.1}"))).count() >= 2);
            toned(&t, &format!("{avg:.1}"), b, "the average");
        }
    }
    #[test]
    fn only_a_fan_this_app_drives_is_red_for_standing() {
        let l = Look::new(true);
        for (mode, pct, red) in [("software", 35.0, true), ("software", 0.0, false), ("dry-run", 35.0, false), ("monitor", 35.0, false), ("default", 35.0, false), ("off", 35.0, false), ("read-only", 35.0, false)] {
            let mut p = Page::new("stands", HDR, &[]);
            board(&mut p, 45.0, 45.0, &[("System Fan #1", pct, 0.0, mode, if pct > 0.0 { 60.0 } else { 0.0 })]);
            let all = |p: &mut Page, n: usize, want: Option<Color32>| {
                for (main, drawer, open) in [(Main::Details, None, false), (Main::Overview, None, false), (Main::Overview, Some(scene::Hit::Fan(0)), false), (Main::Details, None, true)] {
                    (p.app.show.main, p.app.show.drawer, p.app.open, p.app.tab) = (main, drawer, open, Tab::Fans);
                    let t = later(p, n);
                    // All details has no chart of a fan the board keeps
                    let chart = open || main == Main::Overview || !["off", "read-only"].contains(&mode);
                    toned(&t, if chart { "0 rpm" } else { "0" }, want, &format!("{mode} {pct} {main:?} {drawer:?} {open}"));
                    toned(&t, &format!("{pct}%"), want, &format!("{mode} {pct} {main:?} {drawer:?} {open}"));
                }
            };
            // it may still be starting
            all(&mut p, 2, None);
            all(&mut p, 12, red.then_some(l.hot));
            // it turns
            board(&mut p, 45.0, 45.0, &[("System Fan #1", pct, 600.0, mode, pct)]);
            (p.app.show.main, p.app.show.drawer, p.app.open) = (Main::Details, None, false);
            toned(&later(&mut p, 3), "600", None, mode);
            // and a new start has its time again
            board(&mut p, 45.0, 45.0, &[("System Fan #1", pct, 0.0, mode, if pct > 0.0 { 60.0 } else { 0.0 })]);
            toned(&later(&mut p, 3), &format!("{pct}%"), None, mode);
        }
        let auto = |mode: &str, more: &str| format!(r#"{{"at":"{}","fans":[{{"name":"fan","mode":"{mode}"{more}}}],"now":{{"cpu":60,"avg":60,"rpm":0,"curve":3000,"measured":true}}}}"#, win::now().iso());
        for (mode, more, red) in [("razer", r#","setRpm":3000"#, true), ("thinkpad", r#","level":3"#, true), ("thinkpad", r#","level":0"#, false), ("none", "", false), ("sim", "", false)] {
            let mut p = Page::new("stands-lap", CFG, &[("fan-auto.json", &auto(mode, more))]);
            assert!(!p.has("Stands"), "{mode}: it may still be starting");
            let t = later(&mut p, 75);
            // the temperature scale of the chart is red by itself
            let red_read = |t: &&(String, Color32)| t.1 == l.hot && !["80", "90", "100"].contains(&t.0.as_str());
            let of: Vec<_> = t.iter().filter(red_read).collect();
            assert_eq!(of.iter().any(|t| t.0 == "0"), red, "{mode}{more}: {of:?}");
            assert_eq!(of.iter().any(|t| t.0 == "Stands"), red, "{mode}{more}: {of:?}");
            assert_eq!(!of.is_empty(), red, "{mode}{more}: {of:?}");
            // fan control is off: what stood last is no fault
            std::fs::write(p.app.cfg.with_file_name("fan-curve.log"), "2026-01-05 08:00:03 exit: fan back to auto\n").unwrap();
            p.app.live = Live::read(&p.app.cfg);
            p.app.glance.set(Some(Reading { cpu: Some(45.0), rpm: Some(0.0), level: None, note: String::new() }));
            p.app.remember();
            let t = later(&mut p, 75);
            let of: Vec<_> = t.iter().filter(red_read).collect();
            assert!(of.is_empty(), "{mode}{more}, control off: {of:?}");
        }
    }
    #[test]
    fn near_full_is_the_same_on_every_number_of_a_laptop() {
        let l = Look::new(true);
        // 4480 of 5000 is 89.6%, shown as 90%; then down to 88%, where the colour holds, and 87%
        let mut p = lap("full-lap", "Balanced", r#","rpm":4480,"setRpm":4480"#, r#","rpm":4480,"curve":4470,"why":"""#);
        for (main, drawer) in [(Main::Details, None), (Main::Overview, Some(scene::Hit::Fan(0)))] {
            for (rpm, curve, want) in [(4480, 4478, Some(l.warm)), (4400, 4390, Some(l.warm)), (4340, 4330, None), (4400, 4390, None)] {
                let f = |fans: String, now: String| format!(r#"{{"at":"{}","profile":"Balanced","fans":[{{"name":"fan","mode":"razer"{fans}}}],"now":{{"cpu":55,"avg":55,"measured":true{now}}}}}"#, win::now().iso());
                std::fs::write(p.app.cfg.with_file_name("fan-auto.json"), f(format!(r#","rpm":{rpm},"setRpm":{rpm}"#), format!(r#","rpm":{rpm},"curve":{curve},"why":"""#))).unwrap();
                p.app.live = Live::read(&p.app.cfg);
                p.app.remember();
                (p.app.show.main, p.app.show.drawer) = (main, drawer);
                let t = later(&mut p, 3);
                toned(&t, &rpm.to_string(), want, &format!("{main:?} {rpm}"));
                if drawer.is_some() {
                    toned(&t, &curve.to_string(), want, &format!("{main:?} curve {curve}"));
                }
            }
        }
    }
    #[test]
    fn too_hot_and_the_number_beside_it_are_red_together() {
        let mut p = Page::new("word", CFG, &[]);
        p.app.show.main = Main::Overview;
        (p.w, p.h) = (1180.0, 820.0);
        let mut seen = [0; 2];
        for t in (130..=180).chain((130..180).rev()).map(|t| t as f64 / 2.0) {
            board(&mut p, t, t, &[("Fan A", 50.0, 900.0, "software", 50.0)]);
            // the reading goes up by less than a word of its own would need
            p.app.show.hist = Default::default();
            let w = later(&mut p, 2);
            let hot = w.iter().any(|t| t.0 == "Too hot");
            let red = w.iter().filter(|x| x.0 == format!("{}°", net::rint(t))).any(|t| t.1 == scene::INKS[4]);
            assert_eq!(hot, red, "{t}: {w:?}");
            seen[hot as usize] += 1;
        }
        assert!(seen[0] > 10 && seen[1] > 10, "{seen:?}");
    }
    #[test]
    fn every_colour_of_a_reading_can_be_read_on_its_ground() {
        let light = |c: Color32| {
            let f = |v: u8| {
                let v = v as f64 / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
        };
        let ratio = |a, b| (light(a).max(light(b)) + 0.05) / (light(a).min(light(b)) + 0.05);
        for l in [Look::new(true), Look::new(false), Look::night()] {
            for c in l.inks() {
                for g in [l.page, l.panel, l.card] {
                    assert!(ratio(c, g) >= 4.5, "{c:?} on {g:?}");
                }
            }
        }
        let row = crate::app::looks::ROW_FULL.map(|v| v as u8);
        // grey is a reading nobody has: its row is unlit, so it never stands on the blue. The last is the heat of Push just
        // under the limit, the lightest ground a blue number has
        for (i, c) in scene::INKS.into_iter().enumerate() {
            for g in [scene::PAGE, hex(0x3A270B), Color32::from_rgb(row[0], row[1], row[2]), hex(0x2E3846)].into_iter().take(if i == 0 { 2 } else { 4 }) {
                assert!(ratio(c, g) >= 4.5, "{c:?} on {g:?}");
            }
        }
    }
    #[test]
    fn colour_limits_are_yours_and_the_fan_task_goes_on() {
        let mut p = Page::new("limits", CFG, &[]);
        assert!([59.9, 60.0, 74.9, 75.0].map(|t| p.app.reading_band("cpu", t)) == [Band::Cool, Band::Warm, Band::Warm, Band::Hot]);
        p.app.live_cfg = true;
        p.app.task.state = "Running".into();
        p.click("Settings");
        p.type_in("Warm from (°C)", "65");
        p.type_in("Hot from (°C)", "80");
        assert!(p.app.reading_band("cpu", 64.0) == Band::Cool && p.app.reading_band("gpu", 79.0) == Band::Warm);
        p.click("Save");
        assert_eq!((p.cfg().get("tempWarmC").num(), p.cfg().get("tempHotC").num()), (Some(65.0), Some(80.0)));
        assert!(!p.app.busy, "a colour is no reason to restart the fan task");
        // the wrong way round is refused with its reason
        p.type_in("Warm from (°C)", "85");
        assert!(p.has("Warm from 85 °C must be under hot from 80 °C"));
        p.click("Save");
        assert_eq!(p.cfg().get("tempWarmC").num(), Some(65.0));
    }
    #[test]
    fn one_save_writes_every_page_and_revert_drops_every_page() {
        let mut p = Page::new("onesave", CFG, &[]);
        p.click("Settings");
        p.click("Profiles");
        let to = p.app.edit_name.clone();
        p.type_in("Stay after the game (s)", "90");
        p.type_in("GPU target (°C)", "71");
        p.click("Advanced");
        p.type_in("Check every (s)", "5");
        p.click("Save");
        let c = p.cfg();
        assert_eq!((c.get("autoProfile").get("holdSec").num(), c.get("profiles").get(&to).get("gpuTargetC").num(), c.get("intervalSec").num()), (Some(90.0), Some(71.0), Some(5.0)));
        assert!(!p.app.dirty() && !p.has("Revert"));
        p.click("Profiles");
        p.type_in("GPU target (°C)", "60");
        p.type_in("Stay after the game (s)", "10");
        p.click("Revert");
        assert!(!p.app.dirty() && p.app.edit_name == to);
        assert_eq!((p.app.edit_body.get("gpuTargetC").num(), p.app.sw.4), (Some(71.0), 90.0));
    }
    /// a frame that reads the files again, as every 3 s
    fn reread(p: &mut Page) {
        p.app.read_at = 0;
        p.app.refresh(&p.ctx.clone());
        p.frame(vec![]);
    }
    fn write(p: &Page, f: impl FnOnce(&mut J)) {
        let mut c = p.cfg();
        f(&mut c);
        std::fs::write(&p.app.cfg, c.compact()).unwrap();
    }
    #[test]
    fn a_bad_box_that_is_gone_blocks_nothing() {
        // the removed point of the one curve: the bad one, and the last one with the bad one before it
        for (bad, gone) in [("Point 2 temp", "Remove point 2"), ("Point 3 temp", "Remove point 1"), ("Point 3 rpm", "Quiet")] {
            let mut p = Page::new("gone", CFG, &[]);
            p.click("Settings");
            p.click("Fan curve");
            p.type_in(bad, "abc");
            assert_eq!(p.app.bad.len(), 1);
            p.click(gone);
            p.frame(vec![]);
            assert!(p.app.bad.is_empty() && !p.has("A box holds no number"), "{bad} after {gone}");
            let n = p.app.form.curve.clone();
            p.click("Save");
            assert_eq!(store::curve_of(&p.cfg()), n, "{bad} after {gone}");
        }
        // another fan stands in the boxes
        let mut p = Page::new("gone2", HDR, &[("fan-status.json", STATUS)]);
        p.click("Settings");
        p.click("Fans");
        p.type_in("Point 1 percent", "x");
        p.app.header = 1;
        p.frame(vec![]);
        p.frame(vec![]);
        assert!(p.app.bad.is_empty());
        // on another page it still blocks: it is there when one goes back
        let mut p = Page::new("gone3", CFG, &[]);
        p.click("Settings");
        p.click("Advanced");
        p.type_in("Min fan (rpm)", "x");
        p.click("General");
        assert!(p.app.bad.len() == 1 && p.has("A box holds no number"));
    }
    #[test]
    fn a_save_leaves_what_changed_elsewhere() {
        for seen in [false, true] {
            let mut p = Page::new("else", CFG, &[]);
            p.click("Settings");
            p.click("Profiles");
            let to = p.app.edit_name.clone();
            p.type_in("GPU target (°C)", "71");
            p.type_in("Stay after the game (s)", "90");
            write(&p, |c| {
                let mut b = store::Profiles::of(c).find(&to).unwrap().body.clone();
                b.set("cpuTargetC", 66.into());
                let mut all = c.get("profiles").clone();
                if !all.is_obj() {
                    all = J::Obj(vec![]);
                }
                all.set(&to, b);
                c.set("profiles", all);
                c.set("profile", "Quiet".into());
                c.set("intervalSec", 7.into());
            });
            if seen {
                reread(&mut p);
                assert_eq!((p.app.edit_body.get("cpuTargetC").num(), p.app.edit_body.get("gpuTargetC").num(), p.app.sw.0.as_str()), (Some(66.0), Some(71.0), "Quiet"));
            }
            p.click("Save");
            let c = p.cfg();
            let b = c.get("profiles").get(&to);
            assert_eq!((b.get("cpuTargetC").num(), b.get("gpuTargetC").num()), (Some(66.0), Some(71.0)));
            assert_eq!((c.get("profile").text().as_str(), c.get("autoProfile").get("holdSec").num(), c.get("intervalSec").num()), ("Quiet", Some(90.0), Some(7.0)));
            assert!(!p.app.dirty() && p.app.form.num("intervalSec") == 7.0);
        }
        // one fan here, another one there
        let two = HDR.replace(r#"{"match":"System Fan #4"#, r#"{"match":"CPU Fan","role":"radiator","enabled":true,"source":["cpu"],"minPct":30,"maxPct":100,"curve":[[35,35],[75,100]]},{"match":"System Fan #4"#);
        let mut p = Page::new("else2", &two, &[("fan-status.json", STATUS)]);
        p.app.header = 0;
        p.click("Settings");
        p.click("Fans");
        p.type_in("Slowest (%)", "40");
        let now = std::fs::read_to_string(&p.app.cfg).unwrap().replace(r#""minPct":30"#, r#""minPct":44"#).replace(r#""maxPct":100,"curve":[[35,35],[55"#, r#""maxPct":90,"curve":[[35,35],[55"#);
        std::fs::write(&p.app.cfg, now).unwrap();
        p.click("Save");
        let h: Vec<_> = p.cfg().get("headers").arr().iter().map(|h| (h.get("minPct").num(), h.get("maxPct").num())).collect();
        assert_eq!(h[..2], [(Some(40.0), Some(90.0)), (Some(44.0), Some(100.0))]);
    }
    #[test]
    fn a_deleted_profile_never_comes_back() {
        let mut p = Page::new("deldef", CFG, &[]);
        store::save_profile(&p.app.cfg, "Mine", obj! { "cpuTargetC" => 70 }).unwrap();
        store::save(&p.app.cfg, &[edit("profile", "Mine")]).unwrap();
        reread(&mut p);
        assert_eq!(p.app.sw.0, "Mine");
        p.click("Settings");
        p.click("Profiles");
        p.app.pick_edit("Mine");
        p.type_in("Stay after the game (s)", "90");
        p.click("Delete profile");
        assert!(p.app.sw.0 == "Balanced" && p.app.sw.4 == 90.0);
        p.click("Save");
        let c = p.cfg();
        assert_eq!((c.get("profile").text().as_str(), c.get("autoProfile").get("holdSec").num(), c.get("profiles").has("Mine")), ("Balanced", Some(90.0), false));
    }
    #[test]
    fn a_deleted_game_profile_leaves_a_rule_that_works() {
        let mut p = Page::new("delgame", CFG, &[]);
        store::save_profile(&p.app.cfg, "Mine", obj! { "cpuTargetC" => 70 }).unwrap();
        reread(&mut p);
        p.click("Settings");
        p.click("Profiles");
        p.app.sw.2 = "Mine".into();
        p.frame(vec![]);
        p.click("Save");
        let rule = |p: &Page| p.cfg().get("autoProfile").get("rules").arr()[0].get("profile").text();
        assert_eq!(rule(&p), "Mine");
        p.app.pick_edit("Mine");
        p.type_in("GPU target (°C)", "71");
        // locked: nothing is lost
        let l = crate::files::lock_config(&p.app.cfg, || {}).ok().unwrap();
        p.click("Delete profile");
        assert!(p.app.edit_name == "Mine" && p.app.edit_body.get("gpuTargetC").num() == Some(71.0) && p.app.edit_note.starts_with("Not removed"));
        drop(l);
        p.click("Delete profile");
        assert!(rule(&p) == "Game" && p.app.sw.2 == "Game" && !p.app.dirty());
        // a name from elsewhere that no profile has: shown, and another pick is saved
        write(&p, |c| {
            let mut a = c.get("autoProfile").clone();
            let mut r = a.get("rules").arr()[0].clone();
            r.set("profile", "Nope".into());
            a.set("rules", J::Arr(vec![r]));
            c.set("autoProfile", a);
        });
        reread(&mut p);
        assert!(p.app.sw.2 == "Nope" && !p.app.dirty());
        p.app.sw.2 = "Game".into();
        p.frame(vec![]);
        p.click("Save");
        assert_eq!(rule(&p), "Game");
    }
    #[test]
    fn a_box_that_is_switched_off_blocks_nothing() {
        let mut p = Page::new("boxoff", CFG, &[]);
        // the switch itself, not the text of its row
        let toggle = |p: &mut Page| {
            let q = p.nodes.iter().filter(|n| n.0 == "Hold the fan").min_by_key(|n| n.1.width() as i32).unwrap().1.center();
            p.press(q, PointerButton::Primary);
        };
        p.click("Settings");
        p.click("Fan curve");
        toggle(&mut p);
        p.type_in("Speed (rpm)", "x");
        assert_eq!(p.app.bad.len(), 1);
        toggle(&mut p);
        p.frame(vec![]);
        assert!(p.app.bad.is_empty());
    }
    #[test]
    fn a_locked_file_is_waited_for_once_and_the_newest_reason_shows() {
        let mut p = Page::new("lock", CFG, &[]);
        p.click("Settings");
        p.click("Profiles");
        p.type_in("GPU target (°C)", "71");
        p.type_in("Stay after the game (s)", "90");
        p.click("Advanced");
        p.type_in("Check every (s)", "5");
        let l = crate::files::lock_config(&p.app.cfg, || {}).ok().unwrap();
        let t = std::time::Instant::now();
        p.click("Save");
        assert!(t.elapsed().as_secs() < 9 && p.app.status.matches("busy").count() == 1, "{}", p.app.status);
        assert!(p.app.dirty() && p.has("Not saved: "));
        drop(l);
        p.type_in("Min fan (rpm)", "x");
        assert!(p.has("A box holds no number") && !p.has("Not saved: "));
        p.type_in("Min fan (rpm)", "2500");
        assert!(p.has("Not saved yet"));
        p.click("Save");
        assert!(!p.app.dirty() && p.cfg().get("minRpm").num() == Some(2500.0));
    }
    #[test]
    fn escape_leaves_the_box_first() {
        let esc = || Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        let mut p = Page::new("esc", CFG, &[]);
        p.click("Settings");
        p.click("Advanced");
        p.click("Min fan (rpm)");
        p.frame(vec![esc()]);
        assert!(p.app.open);
        p.frame(vec![]);
        p.frame(vec![esc()]);
        assert!(!p.app.open);
        p.frame(vec![]);
        p.click("Settings");
        p.click("Profiles");
        p.click("Profile to edit");
        p.frame(vec![esc()]);
        assert!(p.app.open);
    }
    #[test]
    fn fans_of_their_own_are_no_one_fan_to_hold() {
        let mut p = Page::new("holdoff", HDR, &[("fan-status.json", "{}")]);
        p.app.live.status = None;
        p.click("Settings");
        p.click("Fans");
        assert!(p.has("Fan control is off") && !p.has("Hold the fan"));
    }
    #[test]
    fn a_broken_config_is_never_saved_over() {
        let mut p = Page::new("broken", "{\"minRpm\": 2600,, }", &[]);
        assert!(!p.app.load_error.is_empty());
        p.click("Settings");
        p.click("Advanced");
        p.click("Min fan (rpm): less");
        p.click("Save");
        assert_eq!(std::fs::read_to_string(&p.app.cfg).unwrap(), "{\"minRpm\": 2600,, }");
    }
    #[test]
    fn a_new_version_is_named_and_an_old_one_is_not() {
        let mut p = Page::new("update", CFG, &[]);
        let mut say = |tag: &str, by_hand| {
            let (tx, rx) = channel();
            tx.send(Msg::Update(sys::ver(tag).map(|ver| sys::Release { ver, url: String::new() }).ok_or("no network".into()), by_hand)).unwrap();
            p.app.jobs.push(rx);
            p.app.status.clear();
            p.app.update_note.clear();
            p.frame(vec![]);
            (p.app.status.clone(), p.app.update_note.clone())
        };
        assert!(say("99.0.0", false).0.contains("99.0.0"));
        assert_eq!(say("1.0.0", false), Default::default());
        assert_eq!(say("x", false), Default::default());
        assert!(say("x", true).1.contains("no network"));
        // the newest release may be older than this program: then that is all there is to say
        assert_eq!(say("1.0.0", true).1, format!("This version, {}, is newer than the latest release.", sys::VERSION));
        assert_eq!(say(sys::VERSION, true).1, format!("Up to date: the latest release is {}.", sys::VERSION));
    }
    #[test]
    fn the_about_card_says_what_an_update_does() {
        let mut p = Page::new("updater", CFG, &[]);
        (p.app.open, p.app.tab) = (true, Tab::About);
        p.frame(vec![]);
        p.frame(vec![]);
        assert!(!p.has("Update now") && p.has("Check for updates") && !p.has("Go back to"));
        assert!(!p.ctl().auto_update, "off for whoever never asked for it");
        p.click("Update by itself");
        assert!(p.ctl().auto_update);
        p.click("Update by itself");
        assert!(!p.ctl().auto_update);
        let (tx, rx) = channel();
        tx.send(Msg::Update(Ok(sys::Release { ver: (99, 0, 0), url: String::new() }), true)).unwrap();
        p.app.jobs.push(rx);
        p.frame(vec![]);
        p.frame(vec![]);
        assert!(p.has("Version 99.0.0 is out") && p.has("Update now") && !p.has("Open the release page"));
        let now = win::now().iso();
        let mut show = |phase: &str, result: &str, text: &str, version: &str, previous: &str, at: &str| {
            p.app.updater = update::State { phase: phase.into(), percent: 40, to: "99.0.0".into(), result: result.into(), text: text.into(), version: version.into(), previous: previous.into(), at: at.into(), ..Default::default() };
            p.app.updater_at = u64::MAX / 2;
            p.frame(vec![]);
            p.frame(vec![]);
            texts(&p).into_iter().cloned().collect::<Vec<_>>().join("\n")
        };
        for (phase, words) in [("look", "Looking for"), ("download", "Downloading 99.0.0: 40%"), ("check", "Checking 99.0.0"), ("wait", "too hot"), ("install", "Installing 99.0.0"), ("try", "99.0.0 runs"), ("undo", "Taking 99.0.0 out")] {
            assert!(show(phase, "", "", sys::VERSION, "", &now).contains(words), "{phase}");
        }
        assert!(!show("install", "", "", sys::VERSION, "", "2026-01-01T00:00:00").contains("Installing"), "an update that was ended is over");
        let t = show("", "updated", "Updated to X.", sys::VERSION, "1.9.0", &now);
        assert!(t.contains("Updated to X.") && t.contains("Go back to 1.9.0") && !t.contains("Open the release page"));
        let t = show("", "undone", "99.0.0 did not work here (it said nothing), so 2 is back.", sys::VERSION, "", &now);
        assert!(t.contains("did not work here") && t.contains("Open the release page") && !t.contains("Go back to"));
        assert!(show("", "failed", "GitHub cannot be reached", sys::VERSION, "", &now).contains("Not updated: GitHub cannot be reached."));
        let before = std::fs::read_to_string(p.app.cfg.with_file_name("fan-control.json")).unwrap();
        assert!(!before.contains("autoUpdate"), "{before}");
    }
    #[test]
    fn a_laptop_shows_the_reading_of_now_not_the_logs_last_line() {
        let log = "2026-01-05 08:00:00 cpu=82 gpu=47 avg=55.8 -> 2200 rpm (re-assert) | curve=2200 final=2200 why=\"hysteresis: 53 s more\" profile=Balanced\n";
        let auto = format!(r#"{{"at":"{}","cpuMHz":248,"cpuMaxMHz":3600,"now":{{"cpu":51,"gpu":48,"avg":49,"rpm":2300,"why":""}}}}"#, win::now().iso());
        let mut p = Page::new("now", CFG, &[("fan-curve.log", log), ("fan-auto.json", &auto)]);
        p.frame(vec![]);
        p.frame(vec![]);
        assert_eq!(p.app.live.now(), [Some(51.0), Some(48.0), Some(49.0), Some(2300.0)]);
        assert!(p.has("CPU 51.0 °C, Cool") && p.has("Fan 2300 rpm") && !p.has("82"));
        assert_eq!((p.app.live.log.why.as_str(), state::why(&p.app.live.auto, &p.app.live.log).as_str()), ("hysteresis: 53 s more", ""), "the old line's reason is gone too");
    }
    /// a laptop whose running profile has a curve of its own, and what its fan task reports
    fn lap(name: &str, active: &str, fans: &str, now: &str) -> Page {
        let cfg = CFG.replace("\"minRpm\":  2600", "\"minRpm\": 2200").replacen('{', r#"{"profiles":{"Balanced":{"cpuTargetC":70,"learnDownPct":25,"laptop":{"curve":[[45,2200],[55,2900],[62,3300],[70,3900],[76,4600],[82,5000]]}}},"#, 1);
        let auto = format!(r#"{{"at":"{}","profile":"{active}","fans":[{{"name":"fan","mode":"razer"{fans}}}],"now":{{"cpu":65,"avg":65,"measured":true{now}}}}}"#, win::now().iso());
        Page::new(name, &cfg, &[("fan-auto.json", &auto), ("fan-curve.log", "2026-01-05 08:00:00 fan backend: razer (direct, x)\n")])
    }
    fn texts(p: &Page) -> Vec<&String> {
        p.nodes.iter().map(|n| &n.0).collect()
    }
    /// drags the point at (temp, rpm) of the chart to another place
    fn drag(p: &mut Page, from: (f64, f64), to: (f64, f64)) {
        let r = p.nodes.iter().find(|n| n.0.starts_with("Fan curve, ")).unwrap().1;
        let (a, hi) = (Rect::from_min_max(pos2(r.left() + 42.0, r.top() + 30.0), pos2(r.right() - 10.0, r.bottom() - 38.0)), 5000.0);
        let at = |q: (f64, f64)| pos2(a.left() + ((q.0 - 30.0) / 70.0) as f32 * a.width(), a.bottom() - ((q.1 - 2000.0) / (hi - 2000.0)) as f32 * a.height());
        let e = |q, pressed| Event::PointerButton { pos: q, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        p.frame(vec![Event::PointerMoved(at(from))]);
        p.frame(vec![e(at(from), true)]);
        for k in 1..=5 {
            let q = at(from).lerp(at(to), k as f32 / 5.0);
            p.frame(vec![Event::PointerMoved(q)]);
        }
        p.frame(vec![e(at(to), false)]);
        p.frame(vec![]);
    }
    #[test]
    fn the_chart_is_the_curve_that_runs_and_a_drag_changes_that_one() {
        let mut p = lap("runs", "Balanced", r#","rpm":2800,"setRpm":2800,"trimRpm":-700"#, r#","rpm":2790,"curve":2800,"why":"""#);
        assert!(p.has("Fan curve, 6 points: 45 °C 2200 rpm, 55 °C 2900 rpm") && p.has("dashed: learned -700 rpm") && p.has("The curve of profile Balanced."), "{:?}", texts(&p));
        assert!(p.has("Steady: 2800 rpm, less than the curve drawn, as it stays cool enough (learned -700 rpm)."), "{:?}", texts(&p));
        assert!(p.has("The fan follows the average of the last 4 readings, 65.0 °C. The cards show the newest reading."), "{:?}", texts(&p));
        assert!(p.has("Dashed line: what really runs (learned -700 rpm).") && !p.has("not on the curve"));
        let base = store::curve_of(&p.cfg());
        drag(&mut p, (62.0, 3300.0), (62.0, 3500.0));
        assert!(p.app.dirty() && p.has("Dashed line: what runs until you save."), "{:?}", texts(&p));
        p.click("Save");
        let c = p.cfg();
        assert_eq!(c.get("profiles").get("Balanced").get("laptop").get("curve").compact(), "[[45,2200],[55,2900],[62,3500],[70,3900],[76,4600],[82,5000]]");
        assert_eq!((store::curve_of(&c), c.get("profiles").get("Balanced").get("learnDownPct").num()), (base, Some(25.0)));
        assert!(!p.app.dirty());
        // Settings has the numbers of the same curve, and the base curve beside it
        p.click("Settings");
        p.click("Fan curve");
        p.type_in("Point 1 rpm", "2400");
        p.click("Save");
        assert_eq!(p.cfg().get("profiles").get("Balanced").get("laptop").get("curve").arr()[0].compact(), "[45,2400]");
        p.app.curve_pick = Some(String::new());
        p.frame(vec![]);
        p.type_in("Point 1 rpm", "2500");
        p.click("Save");
        let c = p.cfg();
        assert_eq!((store::curve_of(&c)[0], c.get("profiles").get("Balanced").get("laptop").get("curve").arr()[0].compact()), ((50.0, 2500.0), "[45,2400]".into()));
    }
    #[test]
    fn a_profile_without_a_curve_runs_and_edits_the_base_curve() {
        let mut p = lap("base", "Quiet", r#","rpm":2900,"setRpm":2900,"trimRpm":0"#, r#","rpm":2900,"curve":2700,"why":"Cooling down: 2900 rpm, 2700 in about 21 s""#);
        assert!(p.has("Fan curve, 6 points: 50 °C 2600 rpm") && p.has("dashed: profile Quiet") && !p.has("The curve of profile") && p.has("Cooling down: 2900 rpm, 2700 in about 21 s."), "{:?}", texts(&p));
        let own = p.cfg().get("profiles").compact();
        drag(&mut p, (68.0, 3500.0), (68.0, 3700.0));
        p.click("Save");
        assert_eq!((store::curve_of(&p.cfg())[2], p.cfg().get("profiles").compact()), ((68.0, 3700.0), own));
    }
    #[test]
    fn a_profile_that_takes_over_while_a_point_is_held_keeps_its_points() {
        let mut p = lap("switch", "Balanced", "", r#","curve":3500"#);
        p.app.drag = Some(2);
        p.app.live.auto.j.set("profile", "Quiet".into());
        p.frame(vec![]);
        assert!(p.app.drag.is_none() && !p.app.dirty());
        // what was drawn for the first one stays its own
        p.app.form.set_curve("Balanced", vec![(45.0, 2200.0), (80.0, 5000.0)]);
        p.frame(vec![]);
        p.click("Save");
        assert_eq!(p.cfg().get("profiles").get("Balanced").get("laptop").get("curve").compact(), "[[45,2200],[80,5000]]");
        // a curve that is gone from the file is not written back
        p.app.form.set_curve("Balanced", vec![(45.0, 2300.0), (80.0, 5000.0)]);
        write(&p, |c| c.remove("profiles"));
        p.frame(vec![]);
        p.click("Save");
        assert!(p.cfg().get("profiles").is_null() && p.app.status.contains("has no curve of its own any more"), "{}", p.app.status);
    }
    #[test]
    fn the_sentence_and_the_chart_have_one_number() {
        let set = |r: i32| format!(r#","rpm":{r},"setRpm":{r},"trimRpm":0"#);
        for (fans, now, want) in [
            (set(3600), r#","rpm":3600,"curve":3300,"why":"Cooling down: 3600 rpm, 3300 in about 21 s""#, "Cooling down: 3600 rpm, 3300 in about 21 s."),
            // as a fan task before 2.3.0 says it
            (set(3600), r#","rpm":3600,"why":"hysteresis: the curve step stays at 3600 rpm (the curve at this temp is 3500) for up to 20 s more (temp within 3 C of the last step); 3600 -> 3500 rpm in about 21 s""#, "Cooling down: 3600 rpm, 3500 in about 21 s."),
            (set(3500), r#","rpm":3500,"why":"""#, "Steady: 3500 rpm, as the curve asks."),
            (set(3500), r#","rpm":3430,"curve":3500,"why":"""#, "Steady: 3500 rpm, as the curve asks. The fan itself turns at 3430, close enough."),
            (set(4600), r#","rpm":3700,"curve":4600,"why":"""#, "The fan itself is at 3700: it needs up to a minute, or the laptop allows no more in this power mode."),
            (set(3000), r#","rpm":3000,"curve":3500,"why":"Held at 3000 rpm, as you set it; the curve asks for 3500""#, "Held at 3000 rpm, as you set it; the curve asks for 3500."),
        ] {
            let p = lap("sentence", "Balanced", &fans, now);
            assert!(p.has(want), "{want}: {:?}", texts(&p));
            assert!(!p.has("ysteresis") && !p.has("not on the curve"));
        }
        // off: no old countdown
        let mut p = lap("off", "Balanced", &set(3600), r#","rpm":3600,"curve":3300,"why":"Cooling down: 3600 rpm, 3300 in about 21 s""#);
        p.app.live.log.state = "exit".into();
        p.frame(vec![]);
        p.frame(vec![]);
        assert!(p.has("Fan control is off, so this curve does not run now.") && !p.has("Cooling down"), "{:?}", texts(&p));
    }
    #[test]
    fn a_thinkpad_shows_its_speed_with_the_fan_task_on_and_off() {
        let log = "2026-01-05 08:00:00 cpu=60 gpu= avg=60.0 -> 3000 rpm fan=2500 level=2 | curve=3000 final=3000 profile=Balanced\n";
        let auto = |fans: &str| format!(r#"{{"at":"{}","fans":[{{"name":"fan","mode":"thinkpad"{fans}}}],"ceiling":{{"active":true,"why":"CPU 96 C"}},"now":{{"cpu":60,"avg":60,"rpm":2512,"why":""}}}}"#, win::now().iso());
        let mut p = Page::new("think", CFG, &[("fan-curve.log", log), ("fan-auto.json", &auto(",\"level\":2"))]);
        p.app.glance.set(Some(Reading { cpu: Some(40.0), rpm: Some(9.0), level: Some(0), note: "no".into() }));
        p.frame(vec![]);
        // a fan task that reports is what counts: the speed the fan has, never the one asked for
        assert_eq!(p.app.now(), [Some(60.0), None, Some(60.0), Some(2512.0)]);
        p.frame(vec![]);
        assert!(p.has("Fan 2512 rpm") && !p.has("Fan 3000 rpm") && p.app.step() == Some(2) && p.has("The firmware runs the fan until it cools down"), "{:?}", p.nodes.iter().map(|n| &n.0).collect::<Vec<_>>());
        // it stopped: what is read now, not its last line
        std::fs::write(p.app.cfg.with_file_name("fan-curve.log"), format!("{log}2026-01-05 08:00:03 exit: fan back to auto (thinkpad)\n")).unwrap();
        p.app.live = Live::read(&p.app.cfg);
        p.app.glance.set(Some(Reading { cpu: Some(74.0), rpm: Some(5373.0), level: Some(0), note: String::new() }));
        p.frame(vec![]);
        p.frame(vec![]);
        assert!(p.has("CPU 74.0 °C, Warm") && p.has("Fan 5373 rpm") && p.app.step() == Some(0));
        // no rights to read: said, beside the last ones
        p.app.glance.set(Some(Reading { note: "The fan task is off, so these are old".into(), ..Default::default() }));
        p.frame(vec![]);
        p.frame(vec![]);
        assert!(p.has("The fan task is off, so these are old") && p.has("CPU 60.0"));
    }
    #[test]
    fn a_razer_laptop_never_shows_the_speed_set_as_a_reading() {
        let log = |b: &str| format!("2026-01-05 08:00:00 fan backend: {b}\n");
        let auto = |mode: &str, m: &str| format!(r#"{{"at":"{}","fans":[{{"name":"fan","mode":"{mode}"{}}}],"now":{{"cpu":60,"avg":60,"rpm":2900{m}}}}}"#, win::now().iso(), if m.contains("true") && mode == "razer" { ",\"setRpm\":3000" } else { "" });
        let page = |b: &str, mode: &str, m: &str| Page::new("razer", CFG, &[("fan-curve.log", &log(b)), ("fan-auto.json", &auto(mode, m))]);
        let p = page("razer (direct, Razer Blade 17 (2022), USB id 028b)", "razer", r#","measured":true"#);
        assert!(p.has("Fan 2900 rpm, Mid, 58% of max") && !p.has("Set, not read") && !p.has("not on the curve"), "{:?}", p.nodes.iter().map(|n| &n.0).collect::<Vec<_>>());
        drop(p);
        let p = page("razer (razer-cli answered (x))", "razer", r#","measured":false"#);
        assert!(p.has("Fan 2900 rpm, Set, not read (58% of max)"), "{:?}", p.nodes.iter().map(|n| &n.0).collect::<Vec<_>>());
        drop(p);
        // one nobody tried: its speed, and one plain line about what to do
        let p = page("none (this Razer laptop (USB id 0270) is new to this app: its fan speed is shown, no fan is set. To let it)", "none", r#","measured":true"#);
        assert!(p.has("Fan 2900 rpm, Mid, 58% of max") && p.has("This Razer laptop (USB id 0270) is new") && !p.has("not on the curve"), "{:?}", p.nodes.iter().map(|n| &n.0).collect::<Vec<_>>());
    }
    /// whoever has the fan, every place says the same, and a speed that was not taken is called set nowhere
    #[test]
    fn a_fan_this_app_has_not_got_is_told_the_same_everywhere() {
        let log = |id: &str| format!("2026-01-05 08:00:00 fan backend: razer (direct, {id})\n");
        let auto = |has: &str, why: &str, rpm: &str, real: bool| format!(r#"{{"at":"{}","ceiling":{{"active":true,"why":"CPU 95.0 C at or over 85 C"}},"fans":[{{"name":"fan","mode":"razer","rpm":{rpm}}}],"now":{{"cpu":95,"avg":95,"rpm":{rpm},"curve":5000,"measured":{real},"has":"{has}","why":"{why}"}}}}"#, win::now().iso());
        let (new, known) = ("USB id 0233, does not tell its real speed", "Razer Blade 17 (2022), USB id 028b");
        for (k, (id, has, why, rpm, card, over, text)) in [
            (new, "laptop", "the fan does not keep the speed of this app, so the laptop's own automatic has it", "null", "The laptop has it", "the laptop has it", "the laptop's own automatic has them now"),
            (new, "other", "the fan does not keep the speed of this app, so another program or the laptop has it", "null", "Not the speed set", "not the speed set", "another program or the laptop has them now"),
            (new, "open", "the laptop does not say whether the fan took the speed", "null", "Speed not known", "speed not known", "does not say now whether they take a speed"),
            (known, "laptop", "the fan does not keep the speed of this app, so the laptop's own automatic has it", "3200", "The laptop has it", "3200 rpm, the laptop has it", ""),
        ].into_iter().enumerate() {
            let files = [("fan-curve.log", log(id)), ("fan-auto.json", auto(has, why, rpm, rpm != "null"))];
            let f: Vec<(&str, &str)> = files.iter().map(|f| (f.0, f.1.as_str())).collect();
            for first in [false, true] {
                let mut p = Page::new(&format!("has-{k}-{first}"), &CFG.replacen("\"auto\"", "\"razer\"", 1), &f);
                if first {
                    p.app.show.main = Main::Overview;
                    p.frame(vec![]);
                    p.frame(vec![]);
                }
                let t = texts(&p);
                assert!(!t.iter().any(|t| t.contains("set, not read") || t.contains("Set, not read") || t.contains("set 5000") || t.contains("as the curve asks") || t.contains("because you turned that on") || t.contains("full speed until") || t.contains("runs at full speed") || t.contains("Full speed for safety") || t.contains("Fans are at full")), "{k} {first}: {t:?}");
                assert!(p.has(if first { over } else { card }), "{k} {first}: {t:?}");
                assert!(text.is_empty() || p.has(text), "{k} {first}: {t:?}");
                assert!(first || p.has(&(why[..1].to_uppercase() + &why[1..])), "{k}: {t:?}");
                assert_eq!(p.has(crate::razer::SWITCH), id == new);
            }
        }
    }
    #[test]
    fn a_laptop_nobody_tried_is_let_in_and_out_by_one_switch() {
        const S: &str = crate::razer::SWITCH;
        let new = "2026-01-05 08:00:00 fan backend: none (this Razer laptop (USB id 0233) is new to this app: it does not tell its fan speed, no fan is set. To let the fan follow your curve, turn on \"Let this app drive the fans\" in the window)\n";
        let on = "2026-01-05 08:00:00 fan backend: razer (direct, USB id 0233, does not tell its real speed)\n";
        let auto = format!(r#"{{"at":"{}","fans":[{{"name":"fan","mode":"razer","rpm":2900}}],"now":{{"cpu":60,"avg":60,"rpm":2900,"curve":2900,"measured":false}}}}"#, win::now().iso());
        for over in [false, true] {
            let mut p = Page::new(&format!("let-{over}"), CFG, &[("fan-curve.log", new)]);
            if over {
                p.app.show.main = Main::Overview;
            }
            let again = |p: &mut Page, log: &str| {
                std::fs::write(p.dir.join("fan-curve.log"), log).unwrap();
                p.app.live = Live::read(&p.app.cfg);
                // the unit test has no fan task: what a restart would report is above
                p.app.busy = false;
                p.frame(vec![]);
                p.frame(vec![]);
            };
            again(&mut p, new);
            assert!(p.has("it does not tell its fan speed, no fan is set") && p.has("turn this on") && p.has("Nobody has tried this model yet") && !p.has("in the window") && !p.has("fan-curve.json"), "{:?}", texts(&p));
            assert!(!state::named(&p.cfg()), "off until it is asked for");
            p.click(S);
            assert!(p.cfg().get("backend").text() == "razer" && p.app.status.starts_with("Saved"), "{}", p.app.status);
            // while the task starts its log names no way yet: the place stays
            again(&mut p, "2026-01-05 08:00:00 start pid=1\n");
            assert!(p.has(S));
            std::fs::write(p.dir.join("fan-auto.json"), &auto).unwrap();
            again(&mut p, on);
            assert!(p.has("This app drives its fans because you turned that on") && !p.has("no fan is set"), "{:?}", texts(&p));
            assert!(p.has(if over { "rpm set, not read" } else { "Fan 2900 rpm, Set, not read (58% of max)" }), "{:?}", texts(&p));
            p.click(S);
            assert_eq!(p.cfg().get("backend").text(), "auto");
        }
        // one that cannot be driven is not offered it; a laptop on the list, and another PC, have no such place
        for log in ["2026-01-05 08:00:00 fan backend: none (this Razer laptop (USB id 0233) is new to this app and does not answer what is needed to set a fan: this app cannot drive its fans)\n", "2026-01-05 08:00:00 fan backend: razer (direct, Razer Blade 17 (2022), USB id 028b)\n", "2026-01-05 08:00:00 fan backend: lhm (x)\n"] {
            assert!(!Page::new("let-none", CFG, &[("fan-curve.log", log)]).has(S), "{log}");
        }
    }
    #[test]
    fn a_line_too_long_for_its_card_says_less() {
        assert_eq!(shorter("Low, 54% of max (idle 44%)"), "Low, 54% of max");
        assert_eq!(shorter("Warm, 60 to 75 °C"), "Warm, 60 to 75 °C");
    }
    #[test]
    fn a_wide_window_has_two_cards_side_by_side() {
        for (w, side) in [(800.0, false), (900.0, true), (1920.0, true)] {
            let mut p = Page::new("pair", HDR, &[("fan-status.json", STATUS)]);
            p.w = w;
            p.frame(vec![]);
            p.frame(vec![]);
            let (a, b) = (p.at("Profile"), p.at("Fans"));
            assert_eq!((a.y - b.y).abs() < 1.0 && b.x > w / 2.0, side, "{w}: {a} {b}");
        }
    }
    #[test]
    fn no_sensor_name_is_cut_at_any_width() {
        let mut p = Page::new("names", HDR, &[("fan-status.json", STATUS)]);
        for w in (340..=1920).step_by(4) {
            for _ in 0..2 {
                let i = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(w as f32, 1500.0))), ..Default::default() };
                let app = &mut p.app;
                let o = p.ctx.run_ui(i, |ui| app.ui(ui));
                o.shapes.iter().for_each(|s| whole(&s.shape, w as f32));
            }
        }
    }
    #[test]
    fn the_last_row_of_cards_fills_the_width() {
        let cfg = CFG.replace("\"ambientEnabled\":  true", "\"ambientEnabled\": false");
        assert_ne!(cfg, CFG);
        for w in [340.0, 400.0, 480.0, 640.0] {
            let mut p = Page::new("last-row", &cfg, &[]);
            p.w = w;
            // CPU, GPU and fan: three cards in two columns
            p.frame(vec![]);
            p.frame(vec![]);
            let right = p.nodes.iter().find(|n| n.0.starts_with("Fan -")).unwrap().1.right();
            assert!(right > w - 40.0, "{w}: {right}");
        }
    }
    /// the Overview as it opens, with the readings of a PC with three fans and a pump
    const THREE: &str = r#"{"version":1,"at":"2026-01-05T08:00:00","headers":[{"name":"CPU Fan","role":"radiator","rpm":1500,"pct":80,"mode":"software","source":["cpu"],"sourceTemp":82,"curve":[[40,26],[88,100]],"curvePct":80,"trimPct":0},{"name":"System Fan #1","role":"case","rpm":900,"pct":40,"mode":"software","source":["gpu"],"sourceTemp":55,"curve":[[35,35],[75,100]]},{"name":"System Fan #2","role":"case","rpm":700,"mode":"default","source":["gpu"]},{"name":"Empty one","role":"empty"},{"name":"System Fan #4 / Pump","role":"pump","rpm":3100,"mode":"readonly"}],"cpuPowerW":88,"temps":[{"key":"cpu","name":"CPU","value":82},{"key":"gpu","name":"GPU","value":55}],"health":[]}"#;
    fn over(name: &str, files: &[(&str, &str)]) -> Page {
        let mut p = Page::new(name, CFG, files);
        p.app.show.main = Main::Overview;
        p.app.remember();
        p.frame(vec![]);
        p.frame(vec![]);
        p
    }
    #[test]
    fn the_window_opens_on_the_overview_with_every_fan_and_no_guess() {
        let d = std::env::temp_dir().join(format!("fancurve-first-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("fan-curve.json"), CFG).unwrap();
        let a = App::new(d.join("fan-curve.json"), Startup::test_key(r"Software\FanCurveAppTest\unit").unwrap(), true, Some(true));
        assert!(a.show.main == Main::Overview && a.show.theme == 0 && !a.open);
        let _ = std::fs::remove_dir_all(&d);
        let p = over("over", &[("fan-status.json", THREE)]);
        for t in ["CPU Fan, 80%, 1500 rpm", "System Fan #1, 40%, 900 rpm", "System Fan #2, 700, rpm, set by the board", "CPU power 88 W", "Pump, only read 3100 rpm", "Temperatures: CPU 82.0 °C, hot, GPU 55.0 °C, cool"] {
            assert!(p.has(t), "{t}: {:?}", texts(&p));
        }
        assert!(!p.has("Empty one") && p.app.show.shot.fans.len() == 3);
        // nothing is read: said, no number made up, nothing moves
        let p = over("over-none", &[]);
        assert!(p.has("Fan, -, no reading") && p.has("Temperatures: CPU no reading") && p.has("Looking at the fans. No readings yet."), "{:?}", texts(&p));
        assert!(!p.app.moves());
        // a laptop: one fan, by its real speed
        let auto = format!(r#"{{"at":"{}","fans":[{{"name":"fan","mode":"razer"}}],"now":{{"cpu":60,"avg":60,"rpm":2500,"measured":true}}}}"#, win::now().iso());
        let p = over("over-lap", &[("fan-auto.json", &auto)]);
        assert!(p.has("Fan, 50%, 2500 rpm") && p.app.show.shot.fans.len() == 1 && p.app.moves(), "{:?}", texts(&p));
        // two rows of the fan task are two fans; the second one gives no speed
        let auto = auto.replace(r#""mode":"razer"}]"#, r#""mode":"razer"},{"name":"GPU fan","mode":"razer"}]"#);
        let p = over("over-lap2", &[("fan-auto.json", &auto)]);
        assert!(p.has("Fan, 50%, 2500 rpm") && p.has("GPU fan, -, no reading"), "{:?}", texts(&p));
    }
    #[test]
    fn a_window_that_just_opened_never_calls_a_running_fan_control_off() {
        // fresh readings, Windows not asked yet: on, and it cannot be pressed before the answer
        let mut p = over("sw-early", &[("fan-status.json", THREE)]);
        assert!(p.app.task.state == "Unknown" && p.has("Fan control on") && !p.has("Fan control off"), "{:?}", texts(&p));
        // the answer counts from then on, whatever the readings say
        p.app.task.state = "Ready".into();
        p.frame(vec![]);
        assert!(p.has("Fan control off") && !p.has("Fan control on"));
        p.app.task.state = "Running".into();
        p.frame(vec![]);
        assert!(p.has("Fan control on"));
        // no readings and no answer: neither on nor off
        let p = over("sw-none", &[]);
        assert!(!p.has("Fan control on") && !p.has("Fan control off") && !p.has("Fan control is off") && p.has("Fan control"), "{:?}", texts(&p));
        // stopped a moment ago: the readings still look fresh, the log says exit
        let log = format!("{} exit: fan headers back to the board default (test)\n", win::now().iso().replace('T', " "));
        let p = over("sw-exit", &[("fan-status.json", THREE), ("fan-curve.log", &log)]);
        assert!(p.app.live.log.state == "exit" && !p.has("Fan control on"), "{:?}", texts(&p));
        // Windows is asked in the first frame, not at the next reading, and the page looks for the answer soon
        let mut p = over("sw-ask", &[("fan-status.json", THREE)]);
        let wait = |p: &mut Page| {
            p.app.read_at = win::awake_ms();
            let o = p.ctx.run_ui(Default::default(), |ui| p.app.refresh(&ui.ctx().clone()));
            o.viewport_output[&ViewportId::ROOT].repaint_delay.as_millis()
        };
        assert!(p.app.jobs.is_empty());
        p.app.asked_at = 0;
        assert!(wait(&mut p) <= 100 && p.app.jobs.len() == 1);
        assert!(wait(&mut p) <= 100 && p.app.jobs.len() == 1, "asked once");
        for _ in 0..200 {
            p.frame(vec![]);
            if p.app.task.state != "Unknown" {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(p.app.task.state != "Unknown" && p.has("Fan control off"), "{}", p.app.task.state);
        assert!(wait(&mut p) > 1000);
        // an answer that never comes does not keep the page busy
        p.app.task.state = "Unknown".into();
        p.app.asked_at = win::awake_ms().saturating_sub(3001).max(1);
        assert!(wait(&mut p) > 1000);
    }
    #[test]
    fn a_theme_is_one_press_away_and_kept() {
        let mut p = over("theme", &[("fan-status.json", THREE)]);
        for (i, t) in scene::THEMES.iter().enumerate().rev() {
            p.app.show.picker = false;
            p.frame(vec![]);
            p.click("Theme");
            assert_eq!(p.app.show.pics.len(), 1 + scene::THEMES.len(), "a live preview of each");
            let turn = p.app.show.motion.orbit;
            p.click(&format!("Theme {}. {}", t.name, t.says));
            assert_eq!((p.app.show.theme, scene::read_theme(&p.app.cfg)), (i, i));
            assert!(p.app.show.motion.orbit >= turn, "nothing starts again");
            assert!(p.has("CPU Fan, 80%, 1500 rpm"), "{}: {:?}", t.name, texts(&p));
        }
        // in Settings too
        p.click("Close");
        p.click("Settings");
        let t = &scene::THEMES[4];
        p.click(&format!("Theme {}. {}", t.name, t.says));
        assert_eq!(scene::read_theme(&p.app.cfg), 4);
        p.click("Back");
        assert_eq!(p.app.show.theme, 4);
    }
    #[test]
    fn the_overview_has_the_controls_of_every_day() {
        for i in 0..scene::THEMES.len() {
            let mut p = over(&format!("controls{i}"), &[("fan-status.json", THREE)]);
            p.app.show.theme = i;
            p.frame(vec![]);
            p.frame(vec![]);
            p.click("Profile Quiet");
            assert_eq!(p.ctl().pin.as_deref(), Some("Quiet"));
            p.click("Profile Auto");
            assert_eq!(p.ctl().pin, None);
            p.click("Adjust on the fly (learn from the thermal log)");
            assert!(!p.ctl().learning);
            p.click("Keep CPU under, degrees: less");
            p.app.target.as_mut().unwrap().2 = 0;
            p.frame(vec![]);
            assert_eq!(p.cfg().get("profiles").get("Balanced").get("cpuTargetC").num(), Some(74.0));
            // a fan opens its details, and they close
            p.click("CPU Fan, 80%, 1500 rpm. Press for its details");
            assert!(p.app.show.drawer == Some(scene::Hit::Fan(0)) && p.has("Its curve asks for: 80%"), "{:?}", texts(&p));
            p.click("Close");
            assert_eq!(p.app.show.drawer, None);
            p.app.show.drawer = Some(scene::Hit::Temps);
            p.frame(vec![]);
            p.frame(vec![]);
            assert!(p.has("GPU (fan source): 55.0 °C, cool"), "{:?}", texts(&p));
            p.click("Close");
            p.click("All details");
            p.frame(vec![]);
            assert!(p.app.show.main == Main::Details && p.has("Fan curves") && p.has("System Fan #4 / Pump"));
        }
    }
    #[test]
    fn every_profile_button_has_room_for_its_name() {
        let own = CFG.replacen('{', r#"{"profiles":{"Night":{"cpuTargetC":72},"Movie time":{"cpuTargetC":72},"Work":{"cpuTargetC":72}},"#, 1);
        for (n, cfg) in [(5, CFG), (8, &own)] {
            let mut p = Page::new(&format!("names{n}"), cfg, &[("fan-status.json", THREE)]);
            p.app.show.main = Main::Overview;
            for w in [340.0, 480.0, 700.0, 900.0, 1000.0, 1100.0, 1180.0, 1400.0, 2000.0] {
                for i in 0..scene::THEMES.len() {
                    (p.w, p.app.show.theme) = (w, i);
                    p.frame(vec![]);
                    p.frame(vec![]);
                    let b: Vec<_> = p.nodes.iter().filter(|n| n.0.starts_with("Profile ")).collect();
                    assert_eq!(b.len(), n, "{w}, theme {i}");
                    for (k, a) in b.iter().enumerate() {
                        assert!(a.1.height() > 30.0, "{w}, theme {i}: {} is {} high", a.0, a.1.height());
                        // nothing else that can be pressed or read lies on it
                        for o in p.nodes.iter().filter(|o| o.0 != a.0 && ["Profile ", "Keep CPU", "Adjust", "Cooling", "Last 8", "Learned", "Fan curves", "CPU power", "Pump"].iter().any(|t| o.0.starts_with(t))) {
                            assert!(!o.1.shrink(1.0).intersects(a.1.shrink(1.0)), "{w}, theme {i}, {k}: {} on {}", o.0, a.0);
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn the_limit_line_is_dragged_and_saved_once() {
        for i in [1, 2] {
            let mut p = over(&format!("drag{i}"), &[("fan-status.json", THREE)]);
            p.app.show.theme = i;
            p.w = 1180.0;
            p.frame(vec![]);
            p.frame(vec![]);
            let was = std::fs::read_to_string(&p.app.cfg).unwrap();
            // the scale is what the picture itself says; the line runs on below the fans
            let hits = p.app.compose(&p.ctx, 0).1;
            let (x46, deg, y) = hits.iter().find_map(|(h, r)| if let scene::Hit::Limit(x, d) = h { Some((*x, *d, r.bottom() - 60.0)) } else { None }).unwrap();
            let at = |t: f32| pos2(x46 + (t - 46.0) * deg, y);
            let e = |q, pressed| Event::PointerButton { pos: q, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            p.frame(vec![Event::PointerMoved(at(75.0))]);
            p.frame(vec![e(at(75.0), true)]);
            for t in [73.0, 70.0, 66.0] {
                p.frame(vec![Event::PointerMoved(at(t))]);
            }
            p.frame(vec![e(at(66.0), false)]);
            p.frame(vec![]);
            assert_eq!(p.app.target.as_ref().map(|t| t.1), Some(66.0), "{i}");
            assert_eq!(std::fs::read_to_string(&p.app.cfg).unwrap(), was, "not while it is dragged");
            p.app.target.as_mut().unwrap().2 = 0;
            p.frame(vec![]);
            assert_eq!(p.cfg().get("profiles").get("Balanced").get("cpuTargetC").num(), Some(66.0));
        }
    }
    #[test]
    fn every_theme_draws_at_every_width_with_one_to_eight_fans() {
        for n in [1, 2, 3, 8] {
            for w in [340.0, 480.0, 700.0, 899.0, 900.0, 1180.0, 2000.0] {
                let s = J::parse(THREE).unwrap();
                let mut s2 = s.clone();
                let one = s.get("headers").arr()[0].clone();
                s2.set("headers", J::Arr((0..n).map(|i| { let mut h = one.clone(); h.set("name", format!("System Fan #{i}").into()); h }).collect()));
                let mut p = over(&format!("draw{n}-{w}"), &[("fan-status.json", &s2.compact())]);
                for i in 0..scene::THEMES.len() {
                    p.app.show.theme = i;
                    for _ in 0..2 {
                        let r = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(w, 820.0))), ..Default::default() };
                        let app = &mut p.app;
                        let o = p.ctx.run_ui(r, |ui| app.ui(ui));
                        for (_, n) in o.platform_output.accesskit_update.iter().flat_map(|u| &u.nodes) {
                            let x = n.bounds().map(|b| b.x1).unwrap_or(0.0);
                            if let Some(t) = n.label().or(n.value()) {
                                assert!(x <= w as f64 + 0.5, "{w}, theme {i}: {t} ends at {x}");
                            }
                        }
                    }
                    assert!(!p.app.show.lists[0].items.is_empty());
                    assert_eq!(p.app.show.shot.fans.len(), n);
                }
            }
        }
    }
    /// what the fan task of a PC with these temperatures and fans reports now
    fn report(p: &mut Page, cpu: Option<f64>, gpu: Option<f64>, pct: f64, names: &[String]) {
        let v = |t: Option<f64>| t.map_or("null".into(), |t| t.to_string());
        let rpm = pct * 20.0;
        let hs: Vec<String> = names.iter().map(|n| format!(r#"{{"name":"{n}","role":"case","rpm":{rpm},"pct":{pct},"mode":"software","source":["cpu"],"sourceTemp":{},"curve":[[40,26],[88,100]]}}"#, v(cpu.or(gpu)))).collect();
        let s = format!(r#"{{"version":1,"at":"{}","headers":[{}],"cpuPowerW":{},"temps":[{{"key":"cpu","name":"CPU","value":{}}},{{"key":"gpu","name":"GPU","value":{}}}],"health":[]}}"#, win::now().iso(), hs.join(","), pct + 20.0, v(cpu), v(gpu));
        std::fs::write(p.app.cfg.with_file_name("fan-status.json"), s).unwrap();
        p.app.live = Live::read(&p.app.cfg);
    }
    /// the same, and as much of the past as the pictures look back
    fn readings(p: &mut Page, cpu: Option<f64>, gpu: Option<f64>, pct: f64, names: &[String]) {
        report(p, cpu, gpu, pct, names);
        let rpm = pct * 20.0;
        let t = |t: Option<f64>| t.map_or(String::new(), |t| t.to_string());
        let fans = names.iter().map(|n| format!("{n}={pct}%/{rpm}rpm/50C/+0")).collect::<Vec<_>>().join("; ");
        // only the last 5 minutes: the rest was never read
        let log: String = (1..30).rev().map(|i| format!("{},Balanced,0,{},{},60,10,\"{fans}\",4000,4500\n", win::now().plus(-10.0 * i as f64).log(), t(cpu), t(gpu))).collect();
        std::fs::write(p.app.cfg.with_file_name("thermal-log.csv"), log).unwrap();
        p.app.live = Live::read(&p.app.cfg);
        (p.app.show.hist, p.app.show.motion) = Default::default();
        p.app.remember();
    }
    /// the big picture in a window of this size: (where its texts stand, the pixels under them, their width)
    fn stage(p: &mut Page, w: f32, h: f32, ppp: f32, at: f64) -> (Vec<[i32; 4]>, Vec<u32>, i32) {
        p.app.show.clock = Some(at);
        let i = || {
            let mut i = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(w, h))), ..Default::default() };
            i.viewports.entry(ViewportId::ROOT).or_default().native_pixels_per_point = Some(ppp);
            i
        };
        for _ in 0..2 {
            let app = &mut p.app;
            app.read_at = win::awake_ms();
            p.ctx.run_ui(i(), |ui| app.ui(ui)).textures_delta.clear();
        }
        let ctx = p.ctx.clone();
        p.app.show.clock = Some(at + 0.7);
        p.app.frame(&ctx);
        let l = p.app.show.lists.remove(0);
        let (t, l) = (l.texts(), l.without_texts());
        let (pw, ph) = ((w * ppp) as i32, (h * ppp) as i32);
        let mut buf = vec![0; (pw * ph) as usize];
        picture::Brush::default().draw(&Raster::default(), &mut buf, pw, &[picture::Part::Live(0)], &[l], scene::PAGE, &[picture::Spot::all([0, 0, pw, ph])]);
        (t.into_iter().filter(|t| t[2] <= pw && t[3] <= ph).collect(), buf, pw)
    }
    /// texts something runs through: what lies under one has to be of one colour
    fn unclear(t: &[[i32; 4]], buf: &[u32], w: i32) -> Vec<[i32; 4]> {
        t.iter().copied().filter(|t| {
            let (mut lo, mut hi) = ([255u32; 3], [0u32; 3]);
            for y in t[1] + 1..t[3] - 1 {
                for x in t[0]..t[2] {
                    for (k, m) in [16, 8, 0].into_iter().enumerate() {
                        let v = buf[(y * w + x) as usize] >> m & 255;
                        (lo[k], hi[k]) = (lo[k].min(v), hi[k].max(v));
                    }
                }
            }
            (0..3).any(|k| hi[k] > lo[k] + 24)
        }).collect()
    }
    fn on_each_other(t: &[[i32; 4]]) -> Vec<([i32; 4], [i32; 4])> {
        let s = |t: [i32; 4]| [t[0] + 1, t[1] + 2, t[2] - 1, t[3] - 2];
        (0..t.len()).flat_map(|i| (0..i).map(move |j| (t[j], t[i]))).filter(|(a, b)| super::super::visible::cut(s(*a), s(*b)).is_some()).collect()
    }
    #[test]
    fn words_and_numbers_stay_where_they_are_while_all_moves() {
        let mut p = over("steady", &[]);
        let ctx = p.ctx.clone();
        for theme in 0..scene::THEMES.len() {
            p.app.show.theme = theme;
            for (w, h, ppp) in [(1180.0, 820.0, 1.25), (1180.0, 820.0, 1.0), (640.0, 1300.0, 1.5)] {
                // the speeds and temperatures change with every reading, their digits too
                let mut was: Option<Vec<[i32; 4]>> = None;
                for (k, (cpu, gpu, pct)) in [(58.0, 51.0, 45.0), (59.0, 49.0, 52.0), (57.0, 52.0, 48.0)].into_iter().enumerate() {
                    readings(&mut p, Some(cpu), Some(gpu), pct, &fan_list(3, "Fan"));
                    let at = 100.0 * k as f64;
                    stage(&mut p, w, h, ppp, at);
                    for j in 0..40 {
                        p.app.show.clock = Some(at + 1.0 + j as f64 / 30.0);
                        p.app.frame(&ctx);
                        // the numbers that ride beside the fans of Orbit are no words
                        let t: Vec<_> = p.app.show.lists[0].still_texts();
                        assert!(t.len() > 4);
                        for a in was.iter().flatten() {
                            // one that is there again stands where it stood; its foot and the side it is held at stay
                            if let Some(b) = t.iter().find(|b| (b[1] - a[1]).abs() < 4 && (b[0] - a[0]).abs() < 4 && (b[2] - a[2]).abs() < 4) {
                                // one digit begins a little further left than another within its own width
                                let free = 1 + (a[3] - a[1]) / 20;
                                assert!((b[3] - a[3]).abs() < free && ((b[0] - a[0]).abs() <= free || (b[2] - a[2]).abs() <= free || (b[0] + b[2] - a[0] - a[2]).abs() <= 2), "theme {theme}, {w} at {ppp}: {a:?} went to {b:?}");
                            }
                        }
                        was = Some(t);
                    }
                }
            }
        }
        // every digit is as wide as the others, and so is the space that stands for one
        p.frame(vec![]);
        let c = scene::Canvas::new(&ctx, Rect::from_min_size(Pos2::ZERO, vec2(340.0, 420.0)), [0, 0, 340, 420], 340.0, false, picture::List::default());
        for (size, bold) in [(12.0, false), (13.0, false), (14.0, true), (17.0, true), (30.0, true), (56.0, true), (112.0, true)] {
            let one = c.wide("0000", size, bold);
            for d in ["1111", "2222", "3333", "4444", "5555", "6666", "7777", "8888", "9999", "\u{2007}\u{2007}\u{2007}\u{2007}"] {
                assert!((c.wide(d, size, bold) - one).abs() < 0.6, "{d:?} at {size}: {} and {one}", c.wide(d, size, bold));
            }
        }
    }
    fn fan_list(n: usize, name: &str) -> Vec<String> {
        (1..=n).map(|i| format!("{name} #{i}")).collect()
    }
    #[test]
    fn words_stand_on_clear_ground_in_every_state() {
        let mut p = over("clear", &[]);
        let mut bad: Vec<String> = vec![];
        for theme in 0..scene::THEMES.len() {
            p.app.show.theme = theme;
            for (w, h, ppp, n) in [(340.0, 1500.0, 1.0, 2), (340.0, 1500.0, 1.5, 3), (640.0, 1300.0, 1.25, 3), (900.0, 640.0, 1.5, 3), (1180.0, 820.0, 1.0, 3), (1180.0, 820.0, 1.25, 1), (1180.0, 820.0, 1.25, 8), (1900.0, 1000.0, 1.0, 3)] {
                for (cpu, gpu, pct) in [(Some(24.0), Some(22.0), 20.0), (Some(31.0), Some(38.0), 30.0), (Some(44.0), None, 60.0), (Some(46.0), Some(44.0), 100.0), (Some(55.0), Some(50.0), 50.0), (Some(88.0), Some(60.0), 90.0), (Some(100.0), Some(97.0), 100.0), (None, Some(48.0), 40.0), (Some(60.0), Some(90.0), 80.0), (None, None, 30.0)] {
                    readings(&mut p, cpu, gpu, pct, &fan_list(n, "System Fan"));
                    let (t, buf, pw) = stage(&mut p, w, h, ppp, 5.0 + pct / 7.0);
                    assert!(t.len() > 4, "{} texts", t.len());
                    let who = format!("theme {theme}, {w} x {h} at {ppp}, {n} fans, CPU {cpu:?} GPU {gpu:?} {pct}%");
                    bad.extend(unclear(&t, &buf, pw).iter().map(|t| format!("{who}: something runs through the text at {t:?}")));
                    bad.extend(on_each_other(&t).iter().map(|t| format!("{who}: texts on each other {t:?}")));
                }
            }
        }
        assert!(bad.is_empty(), "{} places:\n{}", bad.len(), bad.iter().step_by(bad.len() / 40 + 1).cloned().collect::<Vec<_>>().join("\n"));
    }
    #[test]
    fn forty_fans_in_rows_never_write_over_each_other() {
        let mut p = over("forty", &[]);
        let mut bad = vec![];
        for theme in 0..3 {
            p.app.show.theme = theme;
            for n in [8, 16, 24, 40] {
                for (w, h, ppp) in [(340.0, 420.0, 1.5), (480.0, 820.0, 1.0), (640.0, 820.0, 1.25), (1180.0, 820.0, 1.25)] {
                    readings(&mut p, Some(60.0), Some(50.0), 45.0, &fan_list(n, "System Fan"));
                    let (t, ..) = stage(&mut p, w, h, ppp, 5.0);
                    bad.extend(on_each_other(&t).iter().map(|t| format!("theme {theme}, {n} fans, {w} x {h} at {ppp}: {t:?}")));
                }
            }
        }
        assert!(bad.is_empty(), "{} places:\n{}", bad.len(), bad.iter().step_by(bad.len() / 20 + 1).cloned().collect::<Vec<_>>().join("\n"));
    }
    #[test]
    fn many_fans_in_orbit_never_write_over_each_other() {
        let mut p = over("many", &[]);
        p.app.show.theme = 4;
        let mut bad = vec![];
        for n in [2, 3, 6, 8, 12, 16] {
            for name in ["Fan", "System Fan with a rather long name"] {
                for (w, h, ppp) in [(340.0, 420.0, 1.5), (340.0, 1700.0, 1.5), (900.0, 640.0, 1.0), (1180.0, 820.0, 1.25)] {
                    let names = fan_list(n, name);
                    readings(&mut p, Some(60.0), Some(50.0), 45.0, &names);
                    for k in 0..12 {
                        p.app.show.motion.orbit = k as f32 * 0.37;
                        let (t, ..) = stage(&mut p, w, h, ppp, 2.0 * k as f64);
                        bad.extend(on_each_other(&t).iter().map(|t| format!("{n} x {name}, {w} at {ppp}, turn {k}: {t:?}")));
                    }
                    (p.w, p.h) = (w, 2400.0);
                    p.frame(vec![]);
                    p.frame(vec![]);
                    for f in &names {
                        assert!(p.has(&format!("{f}, 45%, 900 rpm")), "{f} of {n} at {w}: {:?}", texts(&p));
                    }
                }
            }
        }
        assert!(bad.is_empty(), "{} places:\n{}", bad.len(), bad.iter().take(30).cloned().collect::<Vec<_>>().join("\n"));
    }
    #[test]
    fn a_fan_whose_speed_is_only_set_stands_still_and_looks_it() {
        let auto = |m: &str| format!(r#"{{"at":"{}","fans":[{{"name":"fan","mode":"razer","rpm":3000}}],"now":{{"cpu":60,"avg":60,"rpm":3000{m}}}}}"#, win::now().iso());
        let mut look = vec![];
        for (k, m) in [r#","measured":false"#, r#","measured":true"#].into_iter().enumerate() {
            let mut p = over(&format!("set-only{k}"), &[("fan-auto.json", &auto(m))]);
            for i in 0..scene::THEMES.len() {
                (p.app.show.theme, p.w) = (i, 1180.0);
                p.frame(vec![]);
                p.frame(vec![]);
                assert_eq!(p.has("Fan, 60%, 3000 rpm set, not read"), k == 0, "{:?}", texts(&p));
                let ctx = p.ctx.clone();
                p.app.show.clock = Some(100.0 * (i + 1) as f64);
                p.app.frame(&ctx);
                let at = |p: &Page| { let t = &p.app.show.motion.fans[0]; (t.ang, t.flow, t.way, t.dent, p.app.show.motion.orbit) };
                let was = at(&p);
                for j in 1..6 {
                    p.app.show.clock = Some(100.0 * (i + 1) as f64 + j as f64 * 0.1);
                    p.app.frame(&ctx);
                }
                assert_eq!(at(&p) == was, k == 0, "theme {i}, {m}: {was:?} {:?}", at(&p));
                assert_eq!(p.app.moves(), k != 0, "theme {i}: pictures asked for");
                let (_, buf, w) = stage(&mut p, 1180.0, 820.0, 1.0, 0.0);
                look.push((buf, w));
            }
            // another speed is set: nothing glides either
            if k == 0 {
                let f = p.app.cfg.with_file_name("fan-auto.json");
                std::fs::write(&f, auto(m).replace("3000", "4500")).unwrap();
                p.app.live = Live::read(&p.app.cfg);
                p.app.show.clock = Some(5000.0);
                p.frame(vec![]);
                // past the fade of the percent, which is near full now
                p.app.show.clock = Some(5001.0);
                p.frame(vec![]);
                assert!(p.has("Fan, 90%, 4500 rpm set, not read") && !p.app.moves());
            }
        }
        // grey instead of blue: far less blue in the still picture
        let blue = |b: &[u32]| b.iter().filter(|p| (*p & 255) > (*p >> 16 & 255) + 40).count();
        for i in 0..scene::THEMES.len() {
            if i != 4 {
                assert!(blue(&look[i].0) * 3 < blue(&look[i + 6].0), "theme {i}: {} {}", blue(&look[i].0), blue(&look[i + 6].0));
            }
            assert!(look[i].0 != look[i + 6].0);
        }
    }
    #[test]
    fn set_not_read_is_never_cut_short() {
        let auto = format!(r#"{{"at":"{}","fans":[{{"name":"fan","mode":"razer","rpm":3000}}],"now":{{"cpu":60,"avg":60,"rpm":3000,"measured":false}}}}"#, win::now().iso());
        let mut p = over("set-words", &[("fan-auto.json", &auto)]);
        for i in 0..scene::THEMES.len() {
            p.app.show.theme = i;
            for (w, h, ppp) in [(340.0, 420.0, 1.5), (340.0, 1500.0, 1.0), (640.0, 1300.0, 1.25), (900.0, 640.0, 1.5), (1180.0, 820.0, 1.25)] {
                scene::CUT.with(|c| c.borrow_mut().clear());
                let (t, buf, pw) = stage(&mut p, w, h, ppp, 0.0);
                let cut = scene::CUT.with(|c| c.take());
                assert!(!cut.iter().any(|t| t.contains("set") || t.contains("read")), "theme {i}, {w} at {ppp}: {cut:?}");
                assert!(h < 500.0 || (unclear(&t, &buf, pw).is_empty() && on_each_other(&t).is_empty()), "theme {i}, {w} at {ppp}: {:?} {:?}", unclear(&t, &buf, pw), on_each_other(&t));
            }
        }
    }
    #[test]
    fn the_middle_of_orbit_keeps_clear_of_its_ring() {
        let mut p = over("middle", &[]);
        p.app.show.theme = 4;
        let mut bad = vec![];
        for (w, h, ppp) in [(340.0, 420.0, 1.5), (340.0, 420.0, 1.0), (400.0, 420.0, 1.25), (640.0, 480.0, 1.5), (900.0, 640.0, 1.5), (1180.0, 820.0, 1.0)] {
            for (cpu, gpu) in [(Some(62.0), Some(90.0)), (Some(92.0), Some(90.0)), (Some(100.0), Some(100.0)), (Some(92.0), None), (None, Some(90.0)), (None, None)] {
                readings(&mut p, cpu, gpu, 60.0, &fan_list(3, "Fan"));
                // the whole ring, also what is below the edge of the smallest window
                stage(&mut p, w, h, ppp, 3.0);
                let who = format!("{w} x {h} at {ppp}, CPU {cpu:?} GPU {gpu:?}");
                p.app.show.pics[0].clip = [0, 0, 4000, 4000];
                let (l, hits) = p.app.compose(&p.ctx, 0);
                let ring = hits.iter().find(|h| h.0 == scene::Hit::Temps).unwrap().1;
                let (o, r) = (ring.center() * ppp, ring.width() / 2.0 * ppp * 0.9675);
                let words: Vec<_> = l.texts().into_iter().filter(|t| (o.x - (t[0] + t[2]) as f32 / 2.0).hypot(o.y - (t[1] + t[3]) as f32 / 2.0) < r).collect();
                assert!(words.len() == 3, "{who}: {} lines", words.len());
                for t in &words {
                    // the letters stand on their foot line: free space above and below them is part of the box
                    let (dx, high) = ((o.x - t[0] as f32).max(t[2] as f32 - o.x), (t[3] - t[1]) as f32);
                    let dy = (o.y - (t[1] as f32 + high * 0.24)).max(t[3] as f32 - high * 0.22 - o.y);
                    if dx.hypot(dy) > r {
                        bad.push(format!("{who}: {t:?} is {:.1} from the middle, the ring {r:.1}", dx.hypot(dy)));
                    }
                }
                bad.extend(on_each_other(&words).iter().filter(|(a, b)| a[3].min(b[3]) - a[1].max(b[1]) > (a[3] - a[1]).min(b[3] - b[1]) / 2).map(|t| format!("{who}: on each other {t:?}")));
            }
        }
        assert!(bad.is_empty(), "{} places:\n{}", bad.len(), bad.join("\n"));
    }
    /// two fans of one name, both learned, and one of the longest name
    fn learnt(name: &str) -> String {
        let f = |t: f64| format!(r#"{{"name":"{name}","role":"case","rpm":900,"pct":45,"mode":"software","source":["cpu"],"sourceTemp":60,"curve":[[40,26],[88,100]],"curvePct":45,"trimPct":{t}}}"#);
        format!(r#"{{"version":1,"at":"{}","headers":[{},{}],"cpuPowerW":60,"temps":[{{"key":"cpu","name":"CPU","value":60}}],"health":[]}}"#, win::now().iso(), f(1.0), f(3.0))
    }
    /// every text of the page: (as it is seen, is it cut by egui)
    fn seen_words(p: &mut Page, w: f32, h: f32) -> Vec<(String, bool)> {
        fn all(s: &Shape, o: &mut Vec<(String, bool)>) {
            match s {
                Shape::Vec(v) => v.iter().for_each(|s| all(s, o)),
                Shape::Text(t) => o.push((t.galley.job.text.clone(), t.galley.elided)),
                _ => {}
            }
        }
        let mut v = vec![];
        for _ in 0..2 {
            p.app.read_at = win::awake_ms();
            let (app, i) = (&mut p.app, RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(w, h))), ..Default::default() });
            let mut o = p.ctx.run_ui(i, |ui| app.ui(ui));
            o.textures_delta.clear();
            v.clear();
            o.shapes.iter().for_each(|s| all(&s.shape, &mut v));
        }
        v
    }
    #[test]
    fn two_fans_of_one_name_have_one_learned_value() {
        let mut p = over("learnt-two", &[("fan-status.json", &learnt("CPU Fan"))]);
        let v = seen_words(&mut p, 1180.0, 820.0);
        for t in ["CPU Fan +3% learned", "CPU Fan +3%"] {
            assert!(v.contains(&(t.into(), false)), "{t}: {v:?}");
        }
        assert!(!v.iter().any(|t| t.0.contains("+1%")), "{v:?}");
        // the tile opens the fan it speaks of
        p.click("Learned: CPU Fan +3%");
        assert!(p.app.show.drawer == Some(scene::Hit::Fan(1)) && p.has("Learned on top: +3%"), "{:?}", texts(&p));
        // off is off in both
        p.app.show.drawer = None;
        p.app.live.ctl.learning = false;
        let v = seen_words(&mut p, 1180.0, 820.0);
        assert!(v.iter().any(|t| t.0 == "off") && v.iter().any(|t| t.0.starts_with("Off, ")), "{v:?}");
    }
    #[test]
    fn a_very_long_name_ends_where_its_place_ends() {
        let long = "Radiator push pull fans at the front behind the dust filter ".repeat(8);
        for name in [long.trim().to_string(), long.replace(' ', ""), format!("{}#12", "W".repeat(3000))] {
            let mut p = over("learnt-long", &[("fan-status.json", &learnt(&name))]);
            for theme in 0..scene::THEMES.len() {
                p.app.show.theme = theme;
                for w in [340.0, 480.0, 640.0, 900.0, 1180.0] {
                    let v = seen_words(&mut p, w, 2400.0);
                    let who = format!("theme {theme}, {w}, {} letters", name.len());
                    // the value is never what is cut, in no theme and at no width
                    assert!(v.iter().any(|t| t.0.contains('…') && t.0.ends_with(" +3% learned") && !t.1), "{who}: {:?}", v.iter().filter(|t| t.0.contains("learned")).collect::<Vec<_>>());
                    assert!(!v.iter().any(|t| t.1 && (t.0.ends_with('%') || t.0.contains("learned"))), "{who}");
                }
                if name.len() > 1000 {
                    continue;
                }
                for (w, h, ppp) in [(340.0, 1500.0, 1.5), (640.0, 1300.0, 1.25), (900.0, 640.0, 1.0), (1180.0, 820.0, 1.0)] {
                    for n in [1, 3, 8] {
                        readings(&mut p, Some(60.0), Some(50.0), 45.0, &vec![name.clone(); n]);
                        let (t, buf, pw) = stage(&mut p, w, h, ppp, 3.0);
                        let who = format!("theme {theme}, {w} at {ppp}, {n} fans");
                        assert!(t.iter().all(|t| t[0] >= 0), "{who}: over the left edge");
                        assert!(unclear(&t, &buf, pw).is_empty() && on_each_other(&t).is_empty(), "{who}: {:?} {:?}", unclear(&t, &buf, pw), on_each_other(&t));
                    }
                }
                std::fs::write(p.app.cfg.with_file_name("fan-status.json"), learnt(&name)).unwrap();
                p.app.live = Live::read(&p.app.cfg);
                p.app.remember();
            }
        }
    }
    #[test]
    fn a_name_that_is_cut_keeps_its_number() {
        let mut p = over("cut", &[]);
        p.frame(vec![]);
        let c = scene::Canvas::new(&p.ctx, Rect::from_min_size(Pos2::ZERO, vec2(340.0, 420.0)), [0, 0, 340, 420], 340.0, false, picture::List::default());
        let two = ["System Fan #1", "System Fan #2"].map(|n| c.cut_to(n, 66.0, 13.0, false));
        assert!(two[0] != two[1] && two[0].starts_with("Sys") && two[0].ends_with("…#1"), "{two:?}");
        assert!(c.cut_to("Radiator at the front", 66.0, 13.0, false).ends_with("…"));
    }
    #[test]
    fn the_headline_speaks_for_the_part_furthest_over_its_limit() {
        let mut p = over("headline", &[]);
        let gpu = |g: f64| format!(r#"{{"cpuTargetC":70,"gpuTargetC":{g}}}"#);
        let set = |p: &Page, b: &str| std::fs::write(&p.app.cfg, CFG.replacen('{', &format!(r#"{{"profiles":{{"Balanced":{b}}},"#), 1)).unwrap();
        set(&p, &gpu(75.0));
        let say = |p: &mut Page, cpu: Option<f64>, g: Option<f64>| {
            readings(p, cpu, g, 50.0, &fan_list(3, "Fan"));
            p.frame(vec![]);
            p.frame(vec![]);
            let r = p.nodes.iter().find(|n| n.0.contains("limit.") || n.0.starts_with("No CPU reading")).map(|n| n.0.clone());
            r.unwrap_or_else(|| panic!("{:?}", texts(p)))
        };
        assert_eq!(say(&mut p, Some(55.0), Some(90.0)), "Too hot. GPU 15 °C over its limit.");
        assert_eq!(say(&mut p, Some(82.0), Some(80.0)), "Too hot. 12 °C over your limit.");
        assert_eq!(say(&mut p, Some(72.0), Some(90.0)), "Too hot. GPU 15 °C over its limit.");
        assert_eq!(say(&mut p, None, Some(90.0)), "Too hot. GPU 15 °C over its limit.");
        assert_eq!(say(&mut p, Some(55.0), Some(70.0)), "Calm. 15 °C under your limit.");
        assert_eq!(say(&mut p, Some(55.0), Some(75.4)), "Holding steady. 15 °C under your limit.", "at its limit, not over it");
        // a little over is not calm either
        assert_eq!(say(&mut p, Some(50.0), Some(77.0)), "Holding steady. GPU 2 °C over its limit.");
        assert!(say(&mut p, None, Some(60.0)).starts_with("No CPU reading"));
        // no limit of its own: never over one
        set(&p, r#"{"cpuTargetC":70}"#);
        assert_eq!(say(&mut p, Some(55.0), Some(90.0)).split(". ").last(), Some("15 °C under your limit."));
    }
    #[test]
    fn heat_against_air_marks_the_gpu_over_its_own_limit() {
        let mut p = over("air-gpu", &[]);
        p.app.show.theme = 3;
        let amber = |b: &[u32]| b.iter().filter(|p| **p == 0xF5BB55).count();
        let mut go = |own: &str, g: f64| {
            std::fs::write(&p.app.cfg, CFG.replacen('{', &format!(r#"{{"profiles":{{"Balanced":{{"cpuTargetC":70{own}}}}},"#), 1)).unwrap();
            readings(&mut p, Some(55.0), Some(g), 50.0, &fan_list(3, "Fan"));
            let (t, buf, _) = stage(&mut p, 1180.0, 820.0, 1.0, 3.0);
            (t.len(), amber(&buf))
        };
        let (calm, over, none) = (go(r#","gpuTargetC":75"#, 60.0), go(r#","gpuTargetC":75"#, 90.0), go("", 90.0));
        assert_eq!((calm.1, none.1), (0, 0), "nothing over, or no limit: no amber");
        assert!(over.1 > 200 && over.0 == calm.0 + 1, "its line and the words of its limit: {calm:?} {over:?}");
    }
    #[test]
    fn a_value_that_is_no_number_never_reaches_the_screen() {
        let at = |s: f64| win::now().plus(-s).log();
        let csv = format!("{},B,0,NaN,inf,-inf,12,\"fan=NaN%/1rpm/2C/0\"\n{},B,0,70,60,90,12,\"fan=40%/900rpm/2C/0\"\n{},B,0,NaN,NaN,NaN,12,\"fan=NaNrpm/NaNrpm/2C/0\"\n", at(60.0), at(40.0), at(20.0));
        let log = format!("{} fan backend: razer (direct, x)\n{} cpu=NaN gpu=inf avg=NaN -> NaN rpm fan=NaN | curve=NaN final=NaN why=\"NaN C\" profile=Balanced\n", at(10.0), at(5.0));
        let mut p = over("nan", &[("thermal-log.csv", &csv), ("fan-curve.log", &log), ("fan-auto.json", &format!(r#"{{"at":"{}"}}"#, win::now().iso()))]);
        for i in 0..scene::THEMES.len() {
            p.app.show.theme = i;
            for (main, d, open) in [(Main::Overview, None, false), (Main::Overview, Some(scene::Hit::Fan(0)), false), (Main::Overview, Some(scene::Hit::Temps), false), (Main::Details, None, false), (Main::Details, None, true)] {
                (p.app.show.main, p.app.show.drawer, p.app.open, p.app.tab) = (main, d, open, Tab::About);
                p.frame(vec![]);
                p.frame(vec![]);
                let bad: Vec<_> = texts(&p).into_iter().filter(|t| t.contains("NaN") || t.split(|c: char| !c.is_alphabetic()).any(|w| w == "inf")).collect();
                assert!(bad.is_empty(), "theme {i}, {main:?}, {d:?}: {bad:?}");
            }
        }
        assert_eq!(p.app.show.hist.peak().map(|p| p.0), Some(70.0));
    }
    #[test]
    fn a_name_of_dots_is_cut_and_nothing_breaks() {
        let mut p = over("dots", &[]);
        let names = [".".repeat(80), format!("{}x", ".".repeat(70)), format!("{} . . . .", "A".repeat(60)), "...".into()];
        for w in [340.0, 900.0, 1180.0] {
            for i in 0..scene::THEMES.len() {
                p.app.show.theme = i;
                readings(&mut p, Some(60.0), Some(50.0), 45.0, &names);
                stage(&mut p, w, 1500.0, 1.0, 1.0);
            }
        }
    }
    #[test]
    fn the_second_fan_of_one_name_opens_its_own_details() {
        let s = THREE.replace("System Fan #1", "CPU Fan").replace(r#""curve":[[35,35],[75,100]]},"#, r#""curve":[[35,35],[75,100]],"curvePct":41},"#);
        let mut p = over("one-name", &[("fan-status.json", &s)]);
        for i in 0..scene::THEMES.len() {
            (p.app.show.theme, p.app.show.drawer) = (i, None);
            p.frame(vec![]);
            p.frame(vec![]);
            p.click("CPU Fan, 40%, 900 rpm. Press for its details");
            assert!(p.has("Its curve asks for: 41%") && p.has("Turns at: 900 rpm") && p.has("What it cools: Case fans") && !p.has("Its curve asks for: 80%"), "theme {i}: {:?}", texts(&p));
        }
        // and its own past
        let s = &p.app.show;
        assert_eq!([0, 1].map(|i| s.hist.fan(&s.shot.fans[i].key, 0.0)), [Some(80.0), Some(40.0)]);
    }
    #[test]
    fn every_control_can_be_pressed_in_the_smallest_window() {
        for i in 0..scene::THEMES.len() {
            let mut p = over(&format!("small{i}"), &[("fan-status.json", THREE)]);
            (p.app.show.theme, p.w, p.h) = (i, 340.0, 420.0);
            p.frame(vec![]);
            p.frame(vec![]);
            // down to it as with the wheel, then pressed
            let press = |p: &mut Page, name: &str| {
                for _ in 0..60 {
                    let r = p.nodes.iter().find(|n| n.0.starts_with(name)).unwrap_or_else(|| panic!("no {name}: {:?}", texts(p))).1;
                    if r.top() >= 100.0 && r.bottom() <= 416.0 {
                        assert!(r.left() >= 0.0 && r.right() <= 340.0, "{name}: {r}");
                        let over: Vec<_> = p.nodes.iter().filter(|o| o.1 != r && o.1.height() < 120.0 && ["Profile ", "Keep CPU", "Adjust", "Last 8", "Fan curves"].iter().any(|t| o.0.starts_with(t)) && !(name.starts_with("Keep") && o.0.starts_with("Keep")) && o.1.shrink(1.0).intersects(r.shrink(1.0))).map(|o| &o.0).collect();
                        assert!(over.is_empty(), "theme {i}: {over:?} on {name}");
                        let q = r.center();
                        p.press(q, PointerButton::Primary);
                        return;
                    }
                    let d = if r.top() < 100.0 { 60.0 } else { -60.0 };
                    p.frame(vec![Event::PointerMoved(pos2(170.0, 300.0)), Event::MouseWheel { unit: MouseWheelUnit::Point, delta: vec2(0.0, d), phase: TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: Modifiers::NONE }]);
                    for _ in 0..4 {
                        p.frame(vec![]);
                    }
                }
                panic!("theme {i}: {name} never comes into sight");
            };
            for n in ["Quiet", "Balanced", "Cool", "Game"] {
                press(&mut p, &format!("Profile {n}"));
                assert_eq!(p.ctl().pin.as_deref(), Some(n), "theme {i}");
            }
            press(&mut p, "Profile Auto");
            assert_eq!(p.ctl().pin, None);
            press(&mut p, "Adjust on the fly");
            assert!(!p.ctl().learning);
            press(&mut p, "Keep CPU under, degrees: less");
            assert_eq!(p.app.target.as_ref().map(|t| t.1), Some(74.0));
            press(&mut p, "Cooling check");
            assert!(p.app.show.main == Main::Details);
        }
    }
    #[test]
    fn letters_that_come_up_between_two_pages_are_drawn_whole() {
        let mut p = over("letters", &[]);
        p.app.show.theme = 4;
        readings(&mut p, Some(60.0), Some(50.0), 45.0, &fan_list(3, "Fan"));
        p.app.show.clock = Some(1.0);
        let ctx = Context::default();
        ctx.set_fonts(fonts());
        set_look(&ctx, &p.app.look);
        let mut r = Raster::default();
        for _ in 0..2 {
            scene::letters_anew();
            p.app.read_at = win::awake_ms();
            let app = &mut p.app;
            let i = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1180.0, 820.0))), ..Default::default() };
            let mut o = ctx.run_ui(i, |ui| app.ui(ui));
            r.textures(&o.textures_delta);
            o.textures_delta.clear();
        }
        let draw = |r: &Raster, app: &App| {
            let mut b = vec![0; 1180 * 820];
            picture::Brush::default().draw(r, &mut b, 1180, &[picture::Part::Live(0)], &app.show.lists, scene::PAGE, &[picture::Spot::all([0, 0, 1180, 820])]);
            b
        };
        // no page any more, but words that were not there before
        for (k, name) in ["Fan", "Qxjz", "WVKY & GJ", "ßäöü"].into_iter().enumerate() {
            p.app.show.motion.orbit = k as f32 * 0.5;
            p.app.show.shot.fans[0].name = name.into();
            live_pictures(&mut p.app, &ctx, &mut r);
            let mut all = Raster::default();
            all.letters(ctx.fonts(|f| f.image()));
            assert!(draw(&r, &p.app) == draw(&all, &p.app), "{name}: letters are missing");
        }
    }
    /// Random readings while random parts of the window are covered: once nothing covers it the window shows what a fresh
    /// drawing of that moment shows. A soft edge that is drawn in parts may be rounded the other way, and two can lie on each
    /// other: 2 of 255
    #[test]
    fn what_was_covered_is_right_when_it_shows_again() {
        std::thread::scope(|s| {
            for theme in 0..scene::THEMES.len() {
                s.spawn(move || (0..2).for_each(|seed| covered_and_shown(theme, seed, 250)));
            }
        });
    }
    fn covered_and_shown(theme: usize, seed: u32, steps: usize) {
        let name = scene::THEMES[theme].id;
        let mut p = over(&format!("covered-{name}-{seed}"), &[]);
        p.app.show.theme = theme;
        let fans = fan_list(3, "System Fan #");
        readings(&mut p, Some(50.0), Some(45.0), 40.0, &fans);
        // as large as the window opens, at 125 %
        let (ppp, w, h) = (1.25, 1475, 1025);
        let size = (w, h);
        let all = [0, 0, w, h];
        let ctx = Context::default();
        ctx.set_fonts(fonts());
        set_look(&ctx, &p.app.look);
        let mut r = Raster::default();
        let page = |p: &mut Page, r: &mut Raster| {
            let mut i = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(w as f32 / ppp, h as f32 / ppp))), ..Default::default() };
            i.viewports.entry(ViewportId::ROOT).or_default().native_pixels_per_point = Some(ppp);
            scene::letters_anew();
            p.app.read_at = win::awake_ms();
            let app = &mut p.app;
            let mut o = ctx.run_ui(i, |ui| app.ui(ui));
            r.textures(&o.textures_delta);
            o.textures_delta.clear();
            picture::parts(ctx.tessellate(o.shapes, ppp), ppp, w, h)
        };
        let mut dice = 77 + theme as u32 + 100 * seed;
        let mut any = |n: i32| {
            dice = dice.wrapping_mul(1664525).wrapping_add(1013904223);
            (dice >> 16) as i32 % n
        };
        let (mut board, mut brush, mut clock) = (picture::Board::default(), picture::Brush::default(), 1.0);
        // the bitmap, and what of it was put into the window
        let (mut buf, mut shown, mut fresh) = (vec![0u32; (w * h) as usize], vec![0u32; (w * h) as usize], vec![0u32; (w * h) as usize]);
        let off = |a: u32, b: u32| [16, 8, 0].iter().map(|m| (a >> m & 255).abs_diff(b >> m & 255)).max().unwrap_or(0);
        let mut looked = 0;
        for k in 0..steps {
            let above: Vec<[i32; 4]> = match any(4) {
                0 => vec![all],
                1 => vec![[any(w), 0, w, h]],
                2 => (0..3).map(|_| { let (x, y) = (any(w), any(h)); [x, y, x + 100 + any(700), y + 100 + any(500)] }).collect(),
                _ => vec![],
            };
            if any(3) > 0 {
                report(&mut p, Some(40.0 + any(55) as f64), Some(35.0 + any(55) as f64), any(101) as f64, &fans);
                p.app.remember();
            }
            // a few pictures on the way to the readings, or at once there after a pause
            for part in 0..2 {
                clock += [0.034, 0.3, 3.0][any(3) as usize];
                p.app.show.clock = Some(clock);
                let parts = page(&mut p, &mut r);
                live_pictures(&mut p.app, &ctx, &mut r);
                let seen = if part == 0 { super::super::visible::uncovered(&[all], &above) } else { vec![all] };
                let bg = p.app.show.worn.map_or(p.app.look.page, |l| l.page);
                // covered whole the window draws nothing at all
                if seen.is_empty() {
                    continue;
                }
                let v = board.changed(&parts, &p.app.show.lists, bg, size, &seen);
                brush.draw(&r, &mut buf, w, &parts, &p.app.show.lists, bg, &v);
                for q in picture::together(&v) {
                    for y in q[1]..q[3] {
                        let q = (y * w + q[0]) as usize..(y * w + q[2]) as usize;
                        shown[q.clone()].copy_from_slice(&buf[q]);
                    }
                }
                if part == 0 {
                    continue;
                }
                picture::Brush::default().draw(&r, &mut fresh, w, &parts, &p.app.show.lists, bg, &[picture::Spot::all(all)]);
                looked += 1;
                for (what, b) in [("bitmap", &buf), ("window", &shown)] {
                    let bad: Vec<usize> = (0..b.len()).filter(|i| b[*i] != fresh[*i] && off(b[*i], fresh[*i]) > 2).collect();
                    let far = bad.iter().map(|i| off(b[*i], fresh[*i])).max();
                    let mut tiles: Vec<_> = bad.iter().map(|i| (*i as i32 % w / 16 * 16, *i as i32 / w / 16 * 16)).collect();
                    tiles.sort_unstable();
                    tiles.dedup();
                    assert!(bad.is_empty(), "{name}, seed {seed}, step {k}, {what}: {} pixels are old, by up to {far:?}, in tiles {:?}, covered by {above:?}", bad.len(), &tiles[..tiles.len().min(12)]);
                }
            }
        }
        assert_eq!(looked, steps);
    }
    #[test]
    fn the_note_of_a_saved_limit_stays_above_what_is_below_it() {
        for (i, w) in (0..scene::THEMES.len()).flat_map(|i| [(i, 340.0), (i, 1180.0)]) {
            let mut p = over(&format!("note{i}-{w}"), &[("fan-status.json", THREE)]);
            (p.app.show.theme, p.w, p.h) = (i, w, 1500.0);
            for (note, top) in [("Saved: Balanced keeps the CPU under 70 °C.", false), ("Not saved: the file is held by another program, and that takes a few more words to say", true)] {
                p.app.target_note = note.into();
                p.frame(vec![]);
                p.frame(vec![]);
                let keep = p.nodes.iter().find(|n| n.0 == format!("Keep CPU under. {note}")).expect("the note").1;
                p.app.read_at = win::awake_ms();
                let (app, input) = (&mut p.app, RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(w, 1500.0))), ..Default::default() });
                let mut o = p.ctx.run_ui(input, |ui| app.ui(ui));
                o.textures_delta.clear();
                let mut low = 0.0f32;
                for s in &o.shapes {
                    if let Shape::Text(t) = &s.shape {
                        let r = t.galley.rect.translate(t.pos.to_vec2());
                        if t.galley.job.text.contains("aved") && r.top() > keep.top() {
                            low = low.max(r.bottom());
                        }
                    }
                }
                assert!(low > 0.0 && low <= keep.bottom() + 1.0, "theme {i}, {w}: {low} below {keep}");
                assert_eq!(p.nodes.iter().any(|n| n.0 == note), top, "the whole reason at the top");
            }
        }
    }
    #[test]
    fn the_keyboard_brings_what_it_reaches_into_sight() {
        for i in 0..scene::THEMES.len() {
            let mut p = over(&format!("tab{i}"), &[("fan-status.json", THREE)]);
            (p.app.show.theme, p.w, p.h) = (i, 340.0, 420.0);
            p.frame(vec![]);
            p.frame(vec![]);
            let mut seen = 0;
            for _ in 0..40 {
                p.frame(vec![Event::Key { key: Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
                for _ in 0..40 {
                    p.frame(vec![]);
                }
                let r = p.ctx.memory(|m| m.focused()).and_then(|f| p.ctx.read_response(f)).expect("something has the keyboard");
                assert!(r.interact_rect.height() > r.rect.height().min(200.0) - 2.0, "theme {i}: {:?} of {:?} is in sight", r.interact_rect, r.rect);
                seen += (r.rect.width() > 0.0) as u32;
            }
            assert_eq!(seen, 40);
        }
    }
    // four tests, so they run side by side
    #[test]
    fn every_page_draws_narrow_dark() {
        every_page_draws([340.0, 400.0, 480.0, 640.0], true);
    }
    #[test]
    fn every_page_draws_narrow_light() {
        every_page_draws([340.0, 400.0, 480.0, 640.0], false);
    }
    #[test]
    fn every_page_draws_wide_dark() {
        every_page_draws([880.0, 960.0, 1180.0, 2000.0], true);
    }
    #[test]
    fn every_page_draws_wide_light() {
        every_page_draws([880.0, 960.0, 1180.0, 2000.0], false);
    }
    fn whole(s: &Shape, w: f32) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|s| whole(s, w)),
            Shape::Text(t) => assert!(!t.galley.elided, "{w}: cut: {}", t.galley.job.text),
            _ => {}
        }
    }
    #[test]
    fn the_target_box_keeps_its_buttons_and_words_together() {
        for w in (340..=480).step_by(10) {
            let mut p = Page::new("target-row", HDR, &[("fan-status.json", STATUS)]);
            p.w = w as f32;
            p.frame(vec![]);
            p.frame(vec![]);
            let (less, more) = (p.at("Keep CPU under, degrees: less"), p.at("Keep CPU under, degrees: more"));
            let words = p.nodes.iter().find(|n| n.0.starts_with("in ")).unwrap().1;
            assert!((less.y - more.y).abs() < 2.0 && words.height() < 40.0 && (words.center().y - more.y).abs() < 4.0, "{w}: {less} {more} {words}");
        }
    }
    fn every_page_draws(widths: [f32; 4], dark: bool) {
        for w in widths {
            {
                for files in [&[("fan-status.json", STATUS)][..], &[]] {
                    let mut p = Page::new(&format!("draw{dark}{w}"), if files.is_empty() { CFG } else { HDR }, files);
                    p.app.look = Look::new(dark);
                    set_look(&p.ctx, &p.app.look);
                    // the dashboard, then each settings page
                    for t in [None].into_iter().chain(TABS.iter().map(|t| Some(t.0))) {
                        p.app.open = t.is_some();
                        if let Some(t) = t {
                            p.app.tab = t;
                        }
                        p.app.headless = true;
                        for _ in 0..3 {
                            let i = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(w, 900.0))), ..Default::default() };
                            let app = &mut p.app;
                            let o = p.ctx.run_ui(i, |ui| app.ui(ui));
                            // no text of the dashboard is cut
                            if t.is_none() {
                                o.shapes.iter().for_each(|s| whole(&s.shape, w));
                            }
                            assert!(!p.ctx.tessellate(o.shapes, 1.0).is_empty());
                            // nothing runs into the margin at the right
                            for (_, n) in o.platform_output.accesskit_update.iter().flat_map(|u| &u.nodes) {
                                let x = n.bounds().map(|b| b.x1).unwrap_or(0.0);
                                // a text or a button, not the areas around them
                                if let Some(t) = n.label().or(n.value()) {
                                    assert!(x <= w as f64 - 14.0, "{w}: {t} ends at {x}");
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
