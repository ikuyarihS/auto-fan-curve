//! The control loop: the decisions of fan-curve.ps1, poll by poll, with its files, its log lines and its order.
//! HOW-TO-TUNE.md explains the rules; the script's own comments say why each one is there.

pub mod blade;
pub mod headers;
pub mod health;
pub mod learn;
pub mod profile;
pub mod sensors;
pub mod thinkpad;

use crate::hw::{self, At, Kind, Machine};
use crate::json::J;
use crate::net::{self, T};
use crate::{fanwrite, files, obj, win};
use std::path::PathBuf;

/// (temp C, percent or rpm)
pub type Curve = Vec<(f64, f64)>;
pub fn curve_json(c: &Curve) -> J {
    J::Arr(c.iter().map(|p| J::Arr(vec![p.0.into(), p.1.into()])).collect())
}

/// a small map with names in any case, in the order they came
#[derive(Clone, Debug, Default)]
pub struct Map<V>(pub Vec<(String, V)>);
impl<V> Map<V> {
    pub fn new() -> Self {
        Map(vec![])
    }
    pub fn get(&self, k: &str) -> Option<&V> {
        self.0.iter().find(|x| x.0.eq_ignore_ascii_case(k)).map(|x| &x.1)
    }
    pub fn set(&mut self, k: &str, v: V) {
        match self.0.iter_mut().find(|x| x.0.eq_ignore_ascii_case(k)) {
            Some(x) => x.1 = v,
            None => self.0.push((k.into(), v)),
        }
    }
    pub fn remove(&mut self, k: &str) {
        self.0.retain(|x| !x.0.eq_ignore_ascii_case(k));
    }
}
impl<V: Default> Map<V> {
    pub fn at(&mut self, k: &str) -> &mut V {
        let i = match self.0.iter().position(|x| x.0.eq_ignore_ascii_case(k)) {
            Some(i) => i,
            None => {
                self.0.push((k.into(), V::default()));
                self.0.len() - 1
            }
        };
        &mut self.0[i].1
    }
}

#[derive(Default, Clone, Debug)]
pub struct Opt {
    pub once: bool,
    pub dry: bool,
    pub config: PathBuf,
    pub has_config: bool,
    pub ambient_once: bool,
    pub sim_temps: String,
    pub sim_step: i64,
    pub sim_ambient: String,
    pub generate: bool,
    pub calibrate: bool,
    pub restore_auto: bool,
    pub sim_headers: String,
    pub list_profiles: bool,
    pub sim_load: String,
    /// reads, decides and logs beside another fan program; its files go to <config folder>\shadow, no fan is written
    pub shadow: bool,
    /// another control program holds the fans while this one takes its one poll
    pub busy: bool,
}

pub struct Engine {
    pub opt: Opt,
    pub cfg: J,
    pub sim: bool,
    pub dry: bool,
    sim_now: T,
    pub here: PathBuf,
    pub out_dir: PathBuf,
    pub cfg_path: PathBuf,
    log_path: PathBuf,
    pub ctl_path: PathBuf,
    pub learn_path: PathBuf,
    pub health_path: PathBuf,
    pub hw_path: PathBuf,
    pub status_path: PathBuf,
    pub amb_path: PathBuf,
    auto_path: PathBuf,
    tlog_path: PathBuf,
    stop_path: PathBuf,
    log_dropped: u32,
    log_drop_at: String,
    log_drop_why: String,
    pub quiet: bool,
    // hardware and backend
    pub machine: Option<Box<dyn Machine>>,
    pub defaults: fanwrite::Defaults,
    pub cpu_node: Option<usize>,
    pub gpu_nodes: Vec<usize>,
    pub board_nodes: Vec<usize>,
    pub cpu_at: Option<T>,
    pub pawnio: bool,
    /// the CPU sensor did not open at the start: when it is looked for again, and the wait between two tries
    cpu_shut: Option<(T, f64)>,
    shut_why: String,
    pub backend_pref: String,
    pub fan: &'static str,
    pub fan_why: String,
    fan_min: i32,
    fan_max: i32,
    pub legacy: Vec<At>,
    pub lhm_min: f64,
    pub allow: Vec<String>,
    pub pump_names: Vec<String>,
    pub razer: blade::RazerFan,
    pub tp: thinkpad::ThinkPad,
    pub nv: sensors::Pause,
    pub nv_bad: String,
    /// the last reading of each GPU
    pub parts: Vec<Part>,
    /// (name, the sensor it means now), see `follow`
    pub bound: Vec<(String, String)>,
    /// another GPU's load while the one the profile rules mean is lost
    pub load_other: Option<f64>,
    /// single curve: headers that refuse writes, and how often in a row
    pub legacy_bad: Vec<(At, u32)>,
    pub ts: sensors::Tstop,
    pub ts_stale: f64,
    pub hwi: sensors::Hwinfo,
    pub hwinfo_on: bool,
    pub cpu_pref: String,
    pub source_now: &'static str,
    pub source_was: &'static str,
    pub sensor_now: &'static str,
    pub sensor_was: &'static str,
    pub cpu_load: Option<f64>,
    pub gpu_log: Option<f64>,
    pub watch_at: Option<T>,
    // headers
    pub hdrs: Vec<headers::Hdr>,
    pub per_header: bool,
    pub pump_rpm_min: f64,
    pub fan_rpm_max: f64,
    pub hdr_time: u64,
    pub hdr_bad: String,
    pub hdr_sig: String,
    pub hw_bad: bool,
    pub restore_fail: Vec<String>,
    pub sim_hdr: Option<std::rc::Rc<J>>,
    pub sim_hdr_idx: usize,
    pub edits_done: Vec<usize>,
    controls_done: Vec<usize>,
    hdr_fail: i32,
    // profiles
    pub pc: profile::ProfCfg,
    pub prof_time: u64,
    pub prof_bad: String,
    pub prof_name: String,
    pub prof_why: String,
    pub ctl: profile::Control,
    pub ctl_time: u64,
    pub ctl_bad: String,
    pub pin_warn: String,
    pub auto_hit: Option<(String, String, i32)>,
    pub auto_until: T,
    pub auto_at: T,
    pub auto_held: bool,
    pub load_since: Vec<(usize, T)>,
    pub sim_poll: usize,
    pub sim_ld: Option<std::rc::Rc<J>>,
    pub gpu_load: Option<f64>,
    pub cpu_w: Option<f64>,
    pub cpu_mhz: Option<f64>,
    pub cpu_max_mhz: Option<f64>,
    // ceiling
    pub ceil: bool,
    pub ceil_why: String,
    pub cpu_seen: bool,
    pub cpu_null: i32,
    pub gpu_null: i32,
    pub over_cpu: i32,
    pub over_gpu: i32,
    pub hist_cpu: Vec<Option<f64>>,
    pub hist_gpu: Vec<Option<f64>>,
    pub ceil_released: bool,
    /// the single-curve rpm and ramp clock without the ceiling
    ceil_shadow: Option<(i32, T)>,
    pub ceil_cpu_last: Option<f64>,
    pub ceil_gpu_last: Option<f64>,
    /// the last real readings; one that is not read any more goes on counting with it
    pub cpu_last: Option<f64>,
    pub gpu_last: Option<f64>,
    pub gpu_lost: Option<T>,
    pub seen: Vec<Seen>,
    /// started by a watcher
    pub guarded: bool,
    pub hot_cpu: bool,
    pub hot_gpu: bool,
    /// the ceiling is held by a temp that is not read (logged once each time)
    pub ceil_loss: bool,
    /// the lowest rpm the fan may be at now (0 = not known): of the last write that went through, or of a later one that
    /// failed. A write over it makes the fan faster: a safety write
    pub fan_low: i32,
    /// a safety write hung in this poll: that was this poll's try
    pub safety_hung: bool,
    want_now: i32,
    // learning, health
    pub learn: learn::Learned,
    pub learn_dirty: bool,
    /// a fan took a speed from this run
    pub drove: bool,
    pub update: Option<crate::update::Watch>,
    /// fan-learn.json could not be read and still lies there
    pub learn_bad: bool,
    pub learn_saved: T,
    pub lap_lr: Option<learn::Learn>,
    pub health: health::Health,
    // room
    pub amb_on: bool,
    pub amb_base: f64,
    pub amb_per_c: f64,
    pub amb_every: f64,
    pub room_c: f64,
    pub rise_c: f64,
    pub room_fixed: bool,
    pub loc: Option<(f64, f64, String)>,
    pub weather: sensors::Weather,
    // the single curve
    pub max_rpm: i32,
    pub min_rpm: i32,
    pub fallback_rpm: i32,
    points: Curve,
    lap_pts: Curve,
    lap_shift: f64,
    lap_off: f64,
    lap_min: i32,
    lap_max: i32,
    lap_trim: i32,
    boost_on: bool,
    rise: f64,
    boost_min_c: f64,
    boost_rpm: i32,
    boost_hold: f64,
    ramp_on: bool,
    ramp_step: i32,
    ramp_every: f64,
    hyst_hold: f64,
    target_mode: bool,
    cpu_target: f64,
    gpu_target: f64,
    tgt_margin: f64,
    tgt_gain: f64,
    tgt_max_step: i32,
    tgt_down_step: i32,
    tgt_down_every: f64,
    tgt_prev: Option<f64>,
    tgt_down_at: T,
    recent: Vec<Reading>,
    /// the last minutes: when, the temperature, the CPU's watts, the GPU's load
    past: Vec<(T, [Option<f64>; 3])>,
    jump: Option<Jump>,
    /// every reading of the last `AGAIN_SEC`, whatever was made of it: was it this hot a moment ago?
    lately: Vec<(T, f64)>,
    pub spike_c: f64,
    /// polls in a row in which every temperature was really read
    real: usize,
    plain: Plain,
    /// the curve's offset with the trim it would have if every reading counted
    lap_plain: f64,
    current: i32,
    loop_n: i64,
    curve_t: i32,
    prev_raw: Option<f64>,
    prev_raw2: Option<f64>,
    boost_until: T,
    /// this poll's average, the one the curve goes by
    avg_now: Option<f64>,
    /// this poll's reason why the fan is not on the curve; "" = it is
    why_now: String,
    /// the speed the curve asks for in this poll, all that the profile and learning do to it included
    curve_now: Option<i32>,
    boost_from: T,
    prev_boost: i32,
    boost_drop: i32,
    drop_why: &'static str,
    last_change: T,
    last_sig: String,
    loop_rpm: i32,
    hyst_since: Option<T>,
    warned_cpu: bool,
    fail_streak: i32,
    sim_list: Vec<(Option<f64>, Option<f64>)>,
    sim_idx: usize,
    tlog_at: T,
    tlog_fail: String,
    tlog_head_ok: bool,
    auto_sig: String,
    auto_wrote: T,
}

/// the higher of two readings, or the one there is
pub fn hotter(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    a.into_iter().chain(b).reduce(f64::max)
}
/// a reading the decisions use: the last value, and since when it is not read any more
pub struct Seen {
    pub key: String,
    pub v: f64,
    pub since: Option<T>,
    /// the poll that used it last
    at: i64,
}
/// Which sensor a name means, at every poll. The rule: the best one in `list` (in order of rank) that ever read, as 1.x takes
/// the first that reads. A better one takes over as soon as it reads; a worse one never answers for one that is lost, it
/// only counts beside its last value. `named`: the first of the list is the one the name asks for, whatever else is there
/// Returns (the sensor meant, when it reads; else the first that does)
pub fn follow(bound: &mut Vec<(String, String)>, key: &str, list: &[(String, Option<f64>)], named: bool) -> (Option<usize>, Option<usize>) {
    let first = list.iter().position(|x| x.1.is_some());
    let b = bound.iter().position(|b| b.0 == key);
    let meant = match b.map(|b| list.iter().position(|x| x.0 == bound[b].1)) {
        None => first,
        Some(Some(at)) if first.is_none_or(|f| f > at) => None,
        Some(Some(_)) => first,
        // gone from the list, its rank with it: only the named one is surely better
        Some(None) => first.filter(|f| named && *f == 0),
    };
    match (meant, b) {
        (Some(m), Some(b)) => bound[b].1 = list[m].0.clone(),
        (Some(m), None) => bound.push((key.into(), list[m].0.clone())),
        _ => return (None, first),
    }
    (meant, None)
}
/// one CPU or GPU sensor by itself: another one never answers for it. The rule for all of them: what reads counts with its
/// reading, what is lost counts with its last one, and a ceiling is over when each sensor that caused it has really read
/// under the release line
pub struct Part {
    pub gpu: bool,
    pub key: String,
    /// its name in the status, when it is not the only one
    pub label: String,
    /// this poll's reading
    pub v: Option<f64>,
    pub last: f64,
    pub since: Option<T>,
    /// it caused the ceiling, or was over its limit while it held
    pub hot: bool,
}
/// a reading that is gone and still counts
pub struct Lost {
    pub key: String,
    pub name: String,
    pub since: T,
    pub last: f64,
    pub text: String,
}
/// Turn off and on (or -RestoreAuto) is a fresh start: nothing that was lost counts on
pub fn forget(auto_path: &std::path::Path) {
    if let Some(mut j) = files::read(auto_path).ok().and_then(|t| J::parse(&t).ok()).filter(|j| j.is_obj()) {
        j.set("last", J::Null);
        let _ = files::write_atomic(auto_path, &j.pretty());
    }
}
/// fan-curve.stop: was it asked for? Takes the request away. "restart" in it (Save) keeps what counts, all else ends it
pub fn stop_asked(stop: &std::path::Path, auto_path: &std::path::Path) -> bool {
    if !stop.exists() {
        return false;
    }
    let keep = std::fs::read_to_string(stop).is_ok_and(|t| t.trim() == "restart");
    let _ = std::fs::remove_file(stop);
    if !keep {
        forget(auto_path);
    }
    true
}
/// the key of the GPU load among the readings
pub const GPU_LOAD: &str = "gpu load";
pub const TLOG_HEAD: &str = "time,profile,ceiling,cpu,gpu,cpuW,gpuLoad,fans,cpuMHz,cpuMaxMHz";
const BOOST_SHORT_SEC: f64 = 20.0;
/// "spikeC" when the config has none: a reading this far over the ones before it, gone after a reading or two, is a short
/// spike. 0 = every reading counts, as in 2.2.0
pub const SPIKE_C: f64 = 4.0;
/// how far back the readings before a jump are looked at
const SPIKE_SEC: f64 = 30.0;
/// A spike that comes again within this time is not a short one but how the load is: every reading counts, as in 2.2.0. In
/// seconds, not readings, so it holds at every "Check every"
const AGAIN_SEC: f64 = 90.0;
/// What is usual is the middle of the last minutes. So for half of this time after a rise every reading counts (noise on heat
/// that lasts is no spike), and an idle moment shorter than that changes nothing
const USUAL_SEC: f64 = 240.0;
const RISE_C: f64 = 3.0;

/// one reading of the hotter of CPU and GPU. `hot`: it is of a jump that may be a short spike
struct Reading {
    at: T,
    v: f64,
    hot: bool,
}
/// a jump of the temperature, and the fan as it was before it
struct Jump {
    from: T,
    run: usize,
    /// readings since that are down again; with two in a row it was a spike
    calm: usize,
    spike: bool,
    /// at or under this it is back where it was: the hottest of the readings before, and 1 C for the noise
    top: f64,
    curve_t: i32,
    hyst_since: Option<T>,
    rpm: i32,
}

pub fn default_config() -> J {
    let c = [(50, 2600), (60, 3000), (68, 3500), (74, 4000), (80, 4600), (86, 5000)];
    obj! { "backend" => "auto", "onExit" => "auto", "intervalSec" => 3, "avgSamples" => 4, "hysteresisC" => 3, "minRpm" => 2600, "maxRpm" => 5000, "fallbackRpm" => 4000, "verifyEveryLoops" => 5,
        "curve" => c.iter().map(|p| J::Arr(vec![p.0.into(), p.1.into()])).collect::<Vec<_>>() }
}
/// The one fan as it would be if every reading counted (spikeC 0), a step per poll beside the real one. While a temperature is
/// not read, and for the first readings after it, the real fan is never slower than this one
#[derive(Default)]
struct Plain {
    curve_t: i32,
    hyst_since: Option<T>,
    loop_rpm: i32,
    down_at: Option<T>,
    rpm: i32,
    at: Option<T>,
}
/// so many real readings after a lost one before anything may be taken for a spike again
pub const REAL_N: usize = 3;
/// The settings of a new install. A Razer laptop starts calmer (tried on a Blade 17, 2026-12-29); its numbers are here and
/// nowhere else. A fan-curve.json that is there is never changed: Settings has the same three
pub fn first_config(razer: bool) -> J {
    let mut d = default_config();
    if razer {
        for (k, v) in [("avgSamples", J::from(10)), ("rampDownEverySec", 6.into()), ("boostEnabled", false.into())] {
            d.set(k, v);
        }
    }
    d
}
/// an on/off value: true, "true" in any case, 1
pub fn cfg_on(v: &J) -> bool {
    match v {
        J::Bool(b) => *b,
        J::Str(s) => s.trim().eq_ignore_ascii_case("true"),
        J::Num(n, _) => *n == 1.0,
        _ => false,
    }
}
fn temp_text(v: Option<f64>) -> String {
    v.map(net::g).unwrap_or_default()
}

/// seconds from `fan` down to `settle`
#[allow(clippy::too_many_arguments)]
fn why_eta(fan: i32, settle: i32, hold_floor: i32, hl: f64, ramp_on: bool, step: i32, every: f64, next_drop: f64) -> f64 {
    if fan <= settle {
        return 0.0;
    }
    if !ramp_on || step <= 0 {
        return if hl > 0.0 && hold_floor > settle { hl } else { 0.0 };
    }
    let (mut t, mut lvl, mut next) = (0.0, fan, next_drop.max(0.0));
    for _ in 0..1000 {
        if lvl <= settle {
            break;
        }
        let low = if next < hl { hold_floor } else { settle };
        if low >= lvl {
            next = next.max(hl);
            continue;
        }
        lvl = low.max(lvl - step);
        t = next;
        next += every;
    }
    t
}
struct Why<'a> {
    fan: i32,
    curve: i32,
    held: i32,
    hold_left: f64,
    boost: i32,
    /// what keeps it over the curve
    extra: Vec<String>,
    /// too hot: the reason of the ceiling
    ceil: Option<&'a str>,
    firmware: bool,
    pin: bool,
    hold_floor: i32,
    settle: i32,
    ramp_on: bool,
    step: i32,
    every: f64,
    next_drop: f64,
    poll: f64,
}
/// the plain sentence the app shows under the chart: what the fan does now, and why. "" = it is on the curve
fn why_plain(w: Why) -> String {
    if let Some(c) = w.ceil {
        let what = if c.starts_with("sensor loss") || c.starts_with("no ") { "A temperature is not read any more" } else { "Too hot" };
        return format!("{what}: {}", if w.firmware { "the ThinkPad's own firmware runs the fan until that is over" } else { "full speed until that is over" });
    }
    if w.fan == w.curve {
        return String::new();
    }
    if w.pin {
        return format!("Held at {} rpm, as you set it; the curve asks for {}", w.fan, w.curve);
    }
    let poll = if w.poll <= 0.0 { 1.0 } else { w.poll };
    let over = w.settle - w.curve;
    let extra = if w.extra.is_empty() { "its slowest speed now".to_string() } else { w.extra.join(" and ") };
    if w.boost > 0 {
        return format!("Warming up fast: {} rpm for a moment, {} over the curve", w.fan, w.fan - w.curve);
    }
    let hl = if w.held > w.curve && w.hold_left > 0.0 { w.hold_left } else { 0.0 };
    if w.fan > w.settle {
        let t = why_eta(w.fan, w.settle, w.hold_floor, hl, w.ramp_on, w.step, w.every, w.next_drop);
        let when = if t > 0.0 { format!("in about {} s", (t / poll).ceil() * poll) } else { "in a moment".into() };
        let stay = if over > 0 { format!("; that is {over} over the curve: {extra}") } else { String::new() };
        return format!("Cooling down: {} rpm, {} {when}{stay}", w.fan, w.settle);
    }
    if over > 0 {
        return format!("{} rpm, {over} over the curve: {extra}", w.fan);
    }
    format!("On the way to {} rpm, the speed of the curve", w.curve)
}

/// how the loop ended
#[derive(PartialEq, Debug)]
pub enum End {
    Stopped,
    Done,
    OwnerGone,
}

impl Engine {
    /// reads the config and sets everything up; Err = (exit code, why)
    pub fn new(mut opt: Opt) -> Result<Engine, (i32, String)> {
        let here = std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.to_path_buf())).unwrap_or_default();
        let temps_given = !opt.sim_temps.is_empty();
        if !opt.sim_headers.is_empty() && !temps_given {
            let s = files::read((&opt.sim_headers).as_ref()).and_then(|t| J::parse(&t)).map_err(|e| (1, format!("{}: {e}", opt.sim_headers)))?;
            let v = |x: &J| x.dbl().filter(|_| !x.is_null()).map(net::g).unwrap_or("-".into());
            opt.sim_temps = s.get("temps").items().iter().map(|r| format!("{}:{}", v(r.get("cpu")), v(r.get("gpu")))).collect::<Vec<_>>().join(",");
            if opt.sim_temps.is_empty() {
                opt.sim_temps = "-".into();
            }
        }
        let sim = !opt.sim_temps.is_empty();
        let dry = opt.dry || sim || opt.shadow;
        let cfg_path = opt.config.clone();
        let dir = cfg_path.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let mut note = String::new();
        let mut cfg = if cfg_path.exists() {
            let c = files::read(&cfg_path).and_then(|t| J::parse(&t)).map_err(|e| (1, format!("config {}: {e}", cfg_path.display())))?;
            if !c.is_obj() {
                return Err((1, format!("config {}: not a JSON object", cfg_path.display())));
            }
            c
        } else {
            let d = first_config(!sim && crate::razer::this_pc());
            note = if !temps_given && !opt.dry && !opt.shadow && !opt.list_profiles {
                match files::write_atomic(&cfg_path, &d.pretty()) {
                    Ok(_) => format!("config: none found, wrote defaults to {}", cfg_path.display()),
                    Err(e) => format!("config: none found, defaults in memory (write failed: {e})"),
                }
            } else {
                "config: none found, defaults in memory".into()
            };
            d
        };
        for (k, v) in default_config().entries() {
            if cfg.get(k).is_null() {
                cfg.set(k, v.clone());
            }
        }
        let out_dir = if opt.shadow { dir.join("shadow") } else { dir.clone() };
        if opt.shadow {
            std::fs::create_dir_all(&out_dir).map_err(|e| (1, e.to_string()))?;
            // starts from what the running program knows; its own files are never changed
            for f in ["fan-learn.json", "fan-health.json", "hardware.json", "ambient.json"] {
                let _ = std::fs::copy(dir.join(f), out_dir.join(f));
            }
        }
        let start = std::env::var("FANCURVE_SIM_START").ok().and_then(|s| T::parse(&s)).unwrap_or_else(win::now);
        let o = |f: &str| out_dir.join(f);
        let pc = profile::read_cfg(&J::Obj(vec![]), &mut |_| {});
        let defaults = fanwrite::Defaults::open(if sim || dry { None } else { Some(o("fan-defaults.json")) });
        let mut e = Engine {
            sim,
            dry,
            sim_now: start,
            here,
            log_path: o("fan-curve.log"),
            ctl_path: dir.join("fan-control.json"),
            learn_path: o("fan-learn.json"),
            health_path: o("fan-health.json"),
            hw_path: o("hardware.json"),
            status_path: o("fan-status.json"),
            amb_path: o("ambient.json"),
            auto_path: o("fan-auto.json"),
            tlog_path: o("thermal-log.csv"),
            stop_path: o("fan-curve.stop"),
            out_dir,
            cfg_path,
            log_dropped: 0,
            log_drop_at: String::new(),
            log_drop_why: String::new(),
            quiet: false,
            machine: None,
            defaults,
            cpu_node: None,
            gpu_nodes: vec![],
            board_nodes: vec![],
            cpu_at: None,
            pawnio: true,
            cpu_shut: None,
            shut_why: String::new(),
            backend_pref: String::new(),
            fan: "none",
            fan_why: "not detected".into(),
            fan_min: 2000,
            fan_max: 5000,
            legacy: vec![],
            lhm_min: 30.0,
            allow: vec![],
            pump_names: vec![],
            razer: Default::default(),
            tp: Default::default(),
            nv: Default::default(),
            nv_bad: String::new(),
            parts: vec![],
            bound: vec![],
            load_other: None,
            legacy_bad: vec![],
            ts: Default::default(),
            ts_stale: 120.0,
            hwi: Default::default(),
            hwinfo_on: cfg.get("hwinfoEnabled").bool() == Some(true),
            cpu_pref: String::new(),
            source_now: "",
            source_was: "",
            sensor_now: "",
            sensor_was: "",
            cpu_load: None,
            gpu_log: None,
            watch_at: None,
            hdrs: vec![],
            per_header: false,
            pump_rpm_min: 2500.0,
            fan_rpm_max: 1800.0,
            hdr_time: 0,
            hdr_bad: String::new(),
            hdr_sig: String::new(),
            hw_bad: false,
            restore_fail: vec![],
            sim_hdr: None,
            sim_hdr_idx: 0,
            edits_done: vec![],
            controls_done: vec![],
            hdr_fail: 0,
            pc,
            prof_time: 0,
            prof_bad: String::new(),
            prof_name: String::new(),
            prof_why: String::new(),
            ctl: Default::default(),
            ctl_time: 0,
            ctl_bad: String::new(),
            pin_warn: String::new(),
            auto_hit: None,
            auto_until: net::T_MIN,
            auto_at: net::T_MIN,
            auto_held: false,
            load_since: vec![],
            sim_poll: 0,
            sim_ld: None,
            gpu_load: None,
            cpu_w: None,
            cpu_mhz: None,
            cpu_max_mhz: None,
            ceil: false,
            ceil_why: String::new(),
            cpu_seen: false,
            cpu_null: 0,
            gpu_null: 0,
            over_cpu: 0,
            over_gpu: 0,
            hist_cpu: vec![],
            hist_gpu: vec![],
            ceil_released: false,
            ceil_shadow: None,
            ceil_cpu_last: None,
            ceil_gpu_last: None,
            cpu_last: None,
            gpu_last: None,
            gpu_lost: None,
            seen: vec![],
            guarded: false,
            hot_cpu: false,
            hot_gpu: false,
            ceil_loss: false,
            fan_low: 0,
            safety_hung: false,
            want_now: 0,
            learn: Default::default(),
            learn_dirty: false,
            drove: false,
            update: Some(crate::update::Watch::new()),
            learn_bad: false,
            learn_saved: net::T_MIN,
            lap_lr: None,
            health: Default::default(),
            amb_on: false,
            amb_base: 25.0,
            amb_per_c: 100.0,
            amb_every: 900.0,
            room_c: 24.0,
            rise_c: 4.0,
            room_fixed: false,
            loc: None,
            weather: Default::default(),
            max_rpm: 5000,
            min_rpm: 2600,
            fallback_rpm: 4000,
            points: vec![],
            lap_pts: vec![],
            lap_shift: 0.0,
            lap_off: 0.0,
            lap_min: 0,
            lap_max: 0,
            lap_trim: 0,
            boost_on: true,
            rise: 2.0,
            boost_min_c: 65.0,
            boost_rpm: 400,
            boost_hold: 15.0,
            ramp_on: true,
            ramp_step: 100,
            ramp_every: 15.0,
            hyst_hold: 60.0,
            target_mode: false,
            cpu_target: 75.0,
            gpu_target: 70.0,
            tgt_margin: 3.0,
            tgt_gain: 100.0,
            tgt_max_step: 400,
            tgt_down_step: 200,
            tgt_down_every: 15.0,
            tgt_prev: None,
            tgt_down_at: net::T_MIN,
            recent: vec![],
            past: vec![],
            jump: None,
            lately: Vec::new(),
            spike_c: SPIKE_C,
            real: 100,
            plain: Plain::default(),
            lap_plain: 0.0,
            current: 0,
            loop_n: 0,
            curve_t: 0,
            prev_raw: None,
            prev_raw2: None,
            boost_until: net::T_MIN,
            avg_now: None,
            why_now: String::new(),
            curve_now: None,
            boost_from: net::T_MIN,
            prev_boost: 0,
            boost_drop: 0,
            drop_why: "short boost",
            last_change: net::T_MIN,
            last_sig: String::new(),
            loop_rpm: 0,
            hyst_since: None,
            warned_cpu: false,
            fail_streak: 0,
            sim_list: vec![],
            sim_idx: 0,
            tlog_at: net::T_MIN,
            tlog_fail: String::new(),
            tlog_head_ok: false,
            auto_sig: String::new(),
            auto_wrote: net::T_MIN,
            opt,
            cfg,
        };
        e.setup(note)?;
        Ok(e)
    }
    fn setup(&mut self, note: String) -> Result<(), (i32, String)> {
        let bp = self.cfg.get("backend").text().trim().to_lowercase();
        self.backend_pref = if bp.is_empty() { "auto".into() } else { bp };
        if !["auto", "razer", "thinkpad", "lhm", "none"].contains(&self.backend_pref.as_str()) {
            self.log(&format!("config: backend '{}' unknown (auto, razer, thinkpad, lhm or none), using auto", self.backend_pref));
            self.backend_pref = "auto".into();
        }
        self.lhm_min = self.cfg.get("lhmMinPct").dbl().filter(|_| !self.cfg.get("lhmMinPct").is_null()).map(net::rint).unwrap_or(30.0).clamp(0.0, 100.0);
        self.allow = self.cfg.get("lhmControls").items().iter().filter(|x| x.truthy()).map(|x| x.text()).collect();
        let c = self.cfg.clone();
        self.set_limits(&c, false, false);
        if self.opt.list_profiles {
            self.pc = profile::read_cfg(&c, &mut |_| {});
            return Ok(());
        }
        self.read_profiles(&c);
        self.prof_time = files::mtime(&self.cfg_path).unwrap_or(0);
        let plain = !self.opt.calibrate && !self.opt.restore_auto && !self.opt.ambient_once;
        if plain {
            self.read_learn_file();
            self.limit_trims();
            self.read_health_file();
            self.resume();
        }
        if !note.is_empty() {
            self.log(&note);
        }
        if self.sim {
            if self.backend_pref == "none" {
                self.set_backend("none", "backend none: monitor-only, simulated".into());
            } else {
                self.set_backend("sim", "simulated, dry-run".into());
            }
        } else if !self.opt.ambient_once {
            self.open_hardware();
            // headers an earlier run wrote and nobody handed back (both programs ended by force): back to the board
            // before anything else, so one that is no longer driven never stays at an old percent
            let left = self.defaults.names();
            let mut stuck = String::new();
            if !self.dry && !self.opt.restore_auto && self.defaults.razer.is_some() && self.fan != "razer" {
                // the config names another backend now: the laptop fan goes back first
                match self.razer_back() {
                    Ok(_) => self.log("fan: left over from an earlier run, the razer fan is back in auto"),
                    Err(e) => stuck = format!("the razer fan of an earlier run is not back in auto: {e}"),
                }
            }
            if !self.dry && !self.opt.restore_auto && !self.opt.busy && self.defaults.thinkpad.is_some() {
                // also when this run drives it again: it starts from the firmware's own state
                match self.tp_back() {
                    Ok(_) => self.log("fan: left over from an earlier run, the ThinkPad's fan is back with the firmware"),
                    Err(e) => stuck = format!("the ThinkPad's fan of an earlier run is not back with the firmware: {e}"),
                }
            }
            if !self.dry && !self.opt.restore_auto && !left.is_empty() {
                if self.machine.is_none() {
                    stuck = "headers of an earlier run are not handed back: the fan chip did not open".into();
                }
                if let Some(m) = self.machine.as_deref_mut() {
                    let (done, bad) = fanwrite::restore_all(m, &mut self.defaults);
                    if !done.is_empty() {
                        self.log(&format!("headers: left over from a run that was ended by force, back to the board default: {}", done.join(", ")));
                    }
                    if !bad.is_empty() {
                        if bad.iter().any(|b| b.ends_with("(the chip did not open)")) {
                            stuck = "headers of an earlier run are not handed back: the fan chip did not open".into();
                        }
                        self.log(&format!("headers: left over from a run that was ended by force, not handed back: {}", bad.join(", ")));
                    }
                }
            }
            // never on with a fan nobody drives and nobody handed back: the watcher tries both again
            if !stuck.is_empty() {
                return Err((5, stuck));
            }
        }
        if self.opt.restore_auto {
            return Ok(());
        }
        let cs = c.get("cpuSource").text().trim().to_lowercase();
        self.cpu_pref = if !cs.is_empty() { cs } else if c.get("throttleStopIni").truthy() { "throttlestop".into() } else { "lhm".into() };
        if !c.get("throttleStopStaleSec").is_null() {
            self.ts_stale = c.get("throttleStopStaleSec").dbl().map(|v| net::rint(v).max(10.0)).unwrap_or(120.0);
        }
        if self.tp.here && !c.get("thinkpadRpm").is_null() {
            self.tp.steps = thinkpad::steps_of(c.get("thinkpadRpm"));
            if self.tp.steps.is_none() {
                self.log("config: thinkpadRpm is not used: it needs the speeds of the 7 steps, from the slowest to the fastest");
            }
        }
        self.max_rpm = self.valid_rpm(self.cnum("maxRpm", 5000.0));
        self.min_rpm = self.max_rpm.min(self.valid_rpm(self.cnum("minRpm", 2600.0)));
        self.fallback_rpm = self.valid_rpm(self.cnum("fallbackRpm", 4000.0));
        for p in c.get("curve").items() {
            if let [t, r, ..] = p.arr() {
                if let (Some(t), Some(r)) = (t.dbl(), r.dbl()) {
                    self.points.push((t, self.valid_rpm(r) as f64));
                }
            }
        }
        if self.points.is_empty() {
            return Err((1, "config: no usable curve".into()));
        }
        self.lap_pts = self.points.clone();
        self.lap_min = self.min_rpm;
        self.lap_max = self.max_rpm;
        let step100 = |v: f64| net::away(v / 100.0) * 100.0;
        self.boost_on = self.con("boostEnabled");
        self.rise = self.cnum("riseC", 2.0);
        self.boost_min_c = self.cnum("boostMinTempC", 65.0).clamp(0.0, 100.0);
        self.boost_rpm = step100(self.cnum("boostRpm", 400.0)).clamp(0.0, 3000.0) as i32;
        self.boost_hold = self.cnum("boostHoldSec", 15.0).max(0.0);
        self.ramp_on = self.con("rampDownEnabled");
        self.ramp_step = step100(self.cnum("rampDownStep", 200.0)).max(100.0) as i32;
        self.ramp_every = self.cnum("rampDownEverySec", 15.0).max(1.0);
        self.read_ambient_settings();
        if self.opt.ambient_once {
            return Ok(());
        }
        // per-header control: detect, write hardware.json, generate "headers" when the config has none
        if !self.sim || !self.opt.sim_headers.is_empty() {
            if !self.opt.sim_headers.is_empty() {
                let s = files::read(self.opt.sim_headers.as_ref()).and_then(|t| J::parse(&t)).map_err(|e| (1, e))?;
                self.sim_hdr = Some(s.into());
                let on = self.fan != "razer" && self.backend_pref != "razer";
                self.init_headers();
                if !on || !self.per_header {
                    // a laptop: the fixture's headers are not used, its temps are
                    self.sim_hdr = None;
                }
            } else {
                self.init_headers();
            }
            if self.per_header {
                let h: Vec<At> = self.hdrs.iter().filter(|h| h.pump || !h.seen).filter_map(|h| h.ctl).collect();
                self.legacy.retain(|a| !h.contains(a));
            }
        }
        if !self.opt.sim_load.is_empty() {
            self.sim_ld = Some(files::read(self.opt.sim_load.as_ref()).and_then(|t| J::parse(&t)).map_err(|e| (1, e))?.into());
        } else if let Some(s) = &self.sim_hdr {
            if !s.get("load").is_null() || !s.get("control").is_null() {
                self.sim_ld = Some(s.clone());
            }
        }
        self.hyst_hold = self.cnum("hysteresisHoldSec", 60.0).clamp(0.0, 600.0);
        self.spike_c = self.cnum("spikeC", SPIKE_C).clamp(0.0, 50.0);
        if self.sim {
            let v = |s: &str| if s == "-" || s.is_empty() { Ok(None) } else { s.parse::<f64>().map(Some).map_err(|_| (1, format!("-SimTemps: {s} is not a temp"))) };
            for t in self.opt.sim_temps.clone().split([',', ';', ' ']).filter(|t| !t.is_empty()) {
                let mut p = t.split(':');
                self.sim_list.push((v(p.next().unwrap_or("-"))?, v(p.next().unwrap_or("-"))?));
            }
        }
        self.banner();
        Ok(())
    }
    fn banner(&mut self) {
        let on = |b: bool| if b { "on" } else { "off" };
        let tf = |b: bool| if b { "True" } else { "False" };
        self.log(&format!("start pid={} admin={} cpu={} dryRun={} cpuSource={} hwinfo={}", std::process::id(), tf(win::is_admin()), tf(self.cpu_node.is_some()), tf(self.dry), self.cpu_pref, tf(self.hwinfo_on)));
        if self.opt.shadow {
            self.log("shadow: reads, decides and logs only; no fan is written, the files go to the shadow folder");
        }
        self.log(&format!("fan backend: {} ({})", self.fan, self.fan_why));
        let g = net::g;
        let (la, lo, nm) = self.loc.clone().unwrap_or((0.0, 0.0, String::new()));
        self.log(&format!(
            "reactive: rpm {}-{} fallback {}; boost={} (rise >= {} C, +{} rpm, {} s); rampDown={} ({} rpm / {} s); ambient={} (base {} C, +{} rpm/C, every {} s, {nm} {},{}); boost gate: avg >= {} C, rise held 2 polls, a boost under 20 s drops at once{}",
            self.min_rpm, self.max_rpm, self.fallback_rpm, on(self.boost_on), g(self.rise), self.boost_rpm, g(self.boost_hold), on(self.ramp_on), self.ramp_step, g(self.ramp_every), on(self.amb_on), g(self.amb_base), g(self.amb_per_c), g(self.amb_every),
            g(la), g(lo), g(self.boost_min_c), if self.sim { " sim" } else { "" }
        ));
        self.target_mode = self.cfg.get("mode").text().trim().eq_ignore_ascii_case("target");
        self.cpu_target = self.cnum("cpuTargetC", 75.0);
        self.gpu_target = self.cnum("gpuTargetC", 70.0);
        self.tgt_margin = self.cnum("targetMarginC", 3.0).max(0.0);
        self.tgt_gain = self.cnum("targetGainRpmPerC", 100.0).max(0.0);
        self.tgt_max_step = net::rint(self.cnum("targetMaxStepRpm", 400.0).max(100.0)) as i32;
        self.tgt_down_step = net::rint(self.cnum("targetDownStepRpm", 200.0).max(100.0)) as i32;
        self.tgt_down_every = self.cnum("targetDownEverySec", 15.0).clamp(3.0, 120.0);
        let t = if self.target_mode {
            format!(
                "target (cpu {} C, gpu {} C, margin {} C, +{} rpm/C up to +{} while above and rising, -{} rpm every {} s below by the margin; the curve is the floor)",
                g(self.cpu_target), g(self.gpu_target), g(self.tgt_margin), g(self.tgt_gain), self.tgt_max_step, self.tgt_down_step, g(self.tgt_down_every)
            )
        } else {
            "curve".into()
        };
        let r = if self.room_fixed {
            format!("fixed room {} C: roomTempFixed true or outdoorNudge 0, the outdoor temp is not used", g(self.room_c))
        } else {
            format!("min(outdoor + {} C, roomTempC {} C), roomTempC alone with no fresh outdoor temp", g(self.rise_c), g(self.room_c))
        };
        self.log(&format!("mode: {t}; ambient floor uses the indoor estimate ({r})"));
    }

    pub fn now(&self) -> T {
        if self.sim {
            self.sim_now
        } else {
            win::now()
        }
    }
    /// the time every wait of the loop is measured with, see `win::steady`
    pub fn steady(&self) -> T {
        if self.sim {
            self.sim_now
        } else {
            win::steady()
        }
    }
    /// what the PC's clock shows at that moment of `steady`
    pub fn clock(&self, t: T) -> T {
        self.now().plus(t.since(self.steady()))
    }
    pub fn cnum(&self, k: &str, d: f64) -> f64 {
        let v = self.cfg.get(k);
        if v.is_null() {
            d
        } else {
            v.dbl().unwrap_or(d)
        }
    }
    pub fn con(&self, k: &str) -> bool {
        self.cfg.get(k).is_null() || cfg_on(self.cfg.get(k))
    }
    /// seconds from one poll to the next
    pub fn step_sec(&self) -> f64 {
        if self.opt.sim_step > 0 { self.opt.sim_step as f64 } else { self.interval() }
    }
    fn interval(&self) -> f64 {
        net::rint(self.cnum("intervalSec", 3.0)).clamp(1.0, 3600.0)
    }
    /// a start within 15 min of the last one (a crash, a hang, Save, Turn off and on): the last readings and a ceiling that
    /// was on count on from fan-auto.json, so a sensor that is not read cannot end a ceiling by way of a restart
    fn resume(&mut self) {
        if self.sim {
            return;
        }
        let j = files::read(&self.auto_path).and_then(|t| J::parse(&t)).unwrap_or_default();
        // by the clock or by the time since Windows started: a clock that steps in between does not end a ceiling
        let up = j.get("last").get("up").num().is_some_and(|u| (0.0..=900e3).contains(&(win::up_ms() as f64 - u)));
        if !j.get("last").is_obj() || !up && !T::parse(&j.get("at").text()).is_some_and(|t| (0.0..=900.0).contains(&win::now().since(t))) {
            return;
        }
        for (k, v) in j.get("last").get("temps").entries() {
            if let [v, since] = v.arr() {
                if let Some(v) = v.num() {
                    self.seen.push(Seen { key: k.clone(), v, since: T::parse(&since.text()), at: -1 });
                }
            }
        }
        for p in j.get("last").get("parts").items() {
            if let (Some(gpu), Some(last)) = (p.get("gpu").bool(), p.get("last").num()) {
                self.parts.push(Part { gpu, key: p.get("key").text(), label: p.get("label").text(), v: None, last, since: T::parse(&p.get("since").text()), hot: p.get("hot").bool() == Some(true) });
            }
        }
        self.bound = j.get("last").get("bound").entries().iter().map(|(k, v)| (k.clone(), v.text())).collect();
        let last = |gpu: bool| self.parts.iter().filter(|p| p.gpu == gpu).map(|p| p.last).reduce(f64::max);
        (self.cpu_last, self.gpu_last) = (last(false), last(true));
        self.gpu_lost = self.parts.iter().filter(|p| p.gpu).filter_map(|p| p.since).min();
        self.cpu_seen = self.cpu_last.is_some();
        if j.get("ceiling").get("active").bool() == Some(true) {
            (self.ceil, self.ceil_why) = (true, j.get("ceiling").get("why").text());
            self.hot_cpu = self.cpu_last.is_some_and(|c| c >= self.pc.ceil_c - self.pc.release_c);
            self.hot_gpu = self.gpu_last.is_some_and(|c| c >= self.pc.gpu_ceil_c - self.pc.release_c);
            self.log(&format!("ceiling: still on after the restart: {}", self.ceil_why));
        }
    }
    /// this poll's reading of one CPU or GPU sensor; one that never read is not kept
    pub fn part(&mut self, gpu: bool, key: &str, label: &str, v: Option<f64>) {
        match (self.parts.iter_mut().find(|p| p.gpu == gpu && p.key == key), v) {
            (Some(p), Some(v)) => (p.v, p.last, p.since) = (Some(v), v, None),
            (Some(p), None) => p.v = None,
            (None, Some(v)) => self.parts.push(Part { gpu, key: key.into(), label: label.into(), v: Some(v), last: v, since: None, hot: false }),
            _ => {}
        }
    }
    /// the sensors that did not read this poll are lost from now on
    fn sweep(&mut self, gpu: bool) {
        let now = self.now();
        for p in self.parts.iter_mut().filter(|p| p.gpu == gpu && p.v.is_none()) {
            p.since = p.since.or(Some(now));
        }
    }
    /// the temp that counts: the hottest of what reads and the last value of what is lost
    fn counted(&self, gpu: bool) -> Option<f64> {
        self.parts.iter().filter(|p| p.gpu == gpu).filter_map(|p| p.v.or(p.since.map(|_| p.last))).reduce(f64::max)
    }
    /// a lost sensor that caused the ceiling: (last value, since when)
    fn holds(&self, gpu: bool) -> Option<(f64, Option<T>)> {
        self.parts.iter().filter(|p| p.gpu == gpu && p.v.is_none() && p.since.is_some() && p.hot).max_by(|a, b| a.last.total_cmp(&b.last)).map(|p| (p.last, p.since))
    }
    /// a reading of this poll; the value that counts: this one, else the last there was
    pub fn see(&mut self, key: &str, v: Option<f64>) -> Option<f64> {
        let (now, at) = (self.now(), self.loop_n);
        let Some(i) = self.seen.iter().position(|s| s.key == key) else {
            if let Some(v) = v {
                self.seen.push(Seen { key: key.into(), v, since: None, at });
            }
            return v;
        };
        let s = &mut self.seen[i];
        s.at = at;
        match v {
            Some(v) => (s.v, s.since) = (v, None),
            None => s.since = s.since.or(Some(now)),
        }
        Some(s.v)
    }
    /// what is not read any more and still counts
    pub fn lost_rows(&self) -> Vec<Lost> {
        let mut v: Vec<Lost> = vec![];
        for gpu in [false, true] {
            let all = self.parts.iter().filter(|p| p.gpu == gpu && !p.key.ends_with(" side")).count();
            for p in self.parts.iter().filter(|p| p.gpu == gpu) {
                let Some(since) = p.since else { continue };
                let w = if gpu { "GPU" } else { "CPU" };
                let name = format!("{}{} temp", w, if (all > 1 || p.key.ends_with(" side")) && !p.label.is_empty() { format!(" ({})", p.label) } else { String::new() });
                v.push(Lost { key: w.to_lowercase(), text: format!("{name} not read since {}, its last value {} C still counts; turning fan control off and on ends it", since.hms(), net::f1(p.last)), name, since, last: p.last });
            }
        }
        let load = |v: f64| self.pc.auto_on && self.ctl.pin.is_none() && self.pc.rules.iter().any(|r| r.gpu_load.is_some_and(|l| v >= l));
        let one = |s: &Seen| {
            let (name, u) = if s.key == GPU_LOAD { ("GPU load".to_string(), "%") } else { (s.key.clone() + " temp", " C") };
            let since = s.since?;
            Some(Lost { key: s.key.clone(), text: format!("{name} not read since {}, its last value {}{u} still counts; turning fan control off and on ends it", since.hms(), net::f1(s.v)), name, since, last: s.v })
        };
        self.seen.iter().filter(|s| if s.key == GPU_LOAD { load(s.v) } else { s.at == self.loop_n }).filter_map(one).for_each(|l| v.push(l));
        v
    }
    /// write the fan again? Yes when a verify poll reads another state, and when a write that failed may have left it under
    /// `have`. A state that cannot be read never stops a write that keeps or makes the fan faster
    fn reassert(&mut self, verify: bool, have: i32, want: i32) -> Result<bool, String> {
        if !self.legacy_bad.is_empty() {
            let _ = self.write_legacy(want, true);
        }
        // looked at in every poll: the firmware may take its fan back at any time
        if self.fan == "thinkpad" {
            return if self.dry { Ok(false) } else { self.tp_check(want) };
        }
        let under = have > 0 && self.fan_low < self.valid_rpm(have as f64);
        if !verify || self.dry || self.fan == "none" {
            return Ok(under && !self.dry);
        }
        match self.fan_held(have) {
            Ok(true) => Ok(under),
            Err(e) if !(self.ceil || under || want > have) => Err(e),
            // another tool has the fan, or nobody knows: until a write goes through it counts as standing still, so the write is
            // tried at every poll, not at the next check, and never waits for a pause
            _ => {
                self.fan_low = 0;
                Ok(true)
            }
        }
    }
    fn verify_every(&self) -> i64 {
        net::rint(self.cnum("verifyEveryLoops", 5.0)).max(1.0) as i64
    }
    /// inside the backend's own limits, steps of 100
    pub fn valid_rpm(&self, r: f64) -> i32 {
        ((net::away(r / 100.0) * 100.0) as i32).min(self.fan_max).max(self.fan_min)
    }

    /// one line to the log and stdout; a line that cannot be written is counted and named by the next one that can
    pub fn log(&mut self, msg: &str) {
        let ts = self.now().log();
        let line = format!("{ts} {msg}");
        if !self.quiet {
            use std::io::Write;
            let _ = writeln!(std::io::stdout(), "{line}");
        }
        if self.opt.list_profiles {
            return;
        }
        let mut err = String::new();
        for _ in 0..3 {
            if files::len(&self.log_path) > 1 << 20 {
                if let Err(e) = files::move_over(&self.log_path, &files::with_ext(&self.log_path, ".1")) {
                    err = e;
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    continue;
                }
            }
            let mut t = format!("{line}\r\n");
            if self.log_dropped > 0 {
                t = format!("{ts} log: {} line(s) could not be written since {} ({})\r\n{t}", self.log_dropped, self.log_drop_at, self.log_drop_why);
            }
            match files::append(&self.log_path, &t) {
                Ok(_) => {
                    self.log_dropped = 0;
                    return;
                }
                Err(e) => err = e.to_string(),
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        if self.log_dropped == 0 {
            self.log_drop_at = ts[11..].into();
            self.log_drop_why = err;
        }
        self.log_dropped += 1;
    }

    // ---- the average the curve goes by ----
    /// a temperature that was read before is not read now: its last value stands in for it
    fn unread(&self) -> bool {
        self.parts.iter().any(|p| p.since.is_some())
    }
    /// One poll into the memory of what is usual here, the only place that fills it: before the learner and the average ask,
    /// and in every poll, also in one with no temperature. A value that only stands in for a reading says nothing: in that poll
    /// every reading counts again, no spike stays open, and what is "before" a jump starts with the readings after it
    fn note_poll(&mut self, now: T) {
        self.past.retain(|p| now.since(p.0) <= USUAL_SEC);
        let t = hotter(self.counted(false), self.counted(true)).filter(|_| !self.unread());
        self.real = if t.is_some() { self.real.saturating_add(1) } else { 0 };
        if t.is_none() {
            self.no_spike();
            self.past.iter_mut().for_each(|p| p.1[0] = None);
        }
        self.past.push((now, [t, self.cpu_w, self.gpu_load]));
    }
    /// The middle one of the last 5 readings, and the usual one: the middle one of the minutes before them. A reading or two
    /// never decide the first, and a short idle moment never the second
    fn usual(&self, k: usize) -> Option<(f64, f64)> {
        let mid = |v: &[f64]| {
            let mut v = v.to_vec();
            v.sort_by(f64::total_cmp);
            v[v.len() / 2]
        };
        let v: Vec<f64> = self.past.iter().filter_map(|p| p.1[k]).collect();
        // too little seen to tell
        let (old, new) = v.split_at(v.len().checked_sub(5).filter(|n| *n >= 3)?);
        Some((mid(new), mid(old)))
    }
    /// is the CPU's or the GPU's load higher than usual?
    pub fn load_risen(&self) -> bool {
        self.usual(1).is_some_and(|(n, u)| n > (u * 1.2).max(u + 3.0)) || self.usual(2).is_some_and(|(n, u)| n > u + 20.0)
    }
    /// Takes a reading in. A jump counts at once, as every reading does. When it is gone after a reading or two, and two in a
    /// row are back where it was before and not over the target, it was a short spike, unless there was one a moment ago: it no longer counts in the average,
    /// and the fan goes straight back to where it was. More hot readings than that, a temperature that climbs, or a
    /// temperature or load over what is usual here, and all of them count again
    fn take_reading(&mut self, v: f64, n: usize, now: T) {
        let over = self.source_err(&self.lap_src()).is_some_and(|e| e > 0.0);
        if self.recent.last().is_some_and(|r| now.since(r.at) > SPIKE_SEC) {
            self.no_spike();
        }
        while self.recent.len() > n.max(4) && now.since(self.recent[0].at) > SPIKE_SEC {
            self.recent.remove(0);
        }
        // only readings since the last lost one, this one not counted
        let since = self.recent.len().saturating_sub(self.real.saturating_sub(1));
        let calm: Vec<f64> = self.recent[since..].iter().filter(|r| !r.hot).map(|r| r.v).collect();
        // "before" is not the bottom of an idle moment either
        let usual = self.usual(0);
        let top = calm.iter().copied().chain(usual.map(|u| u.1)).fold(f64::MIN, f64::max);
        let hot = self.spike_c > 0.0 && calm.len() >= REAL_N && v > top + self.spike_c;
        // was it over what is normal now a moment ago too? Asked of the readings themselves, so it holds whatever they were
        // taken for then: a spike, a burst that counts, heat that lasted, one next to a lost reading
        let mut mid = calm.clone();
        mid.sort_by(f64::total_cmp);
        self.lately.retain(|s| now.since(s.0) <= AGAIN_SEC);
        let again = hot && {
            // at least half as high, or an ordinary reading would do
            let mid = mid[mid.len() / 2];
            self.lately.iter().any(|s| s.1 > mid + self.spike_c.max((v - mid) / 2.0))
        };
        self.lately.push((now, v));
        self.recent.push(Reading { at: now, v, hot });
        if hot {
            if again && self.jump.as_ref().is_none_or(|j| j.spike) {
                return self.no_spike();
            }
            match &mut self.jump {
                Some(j) if j.calm == 0 => j.run += 1,
                // up again before it was known to be over: the fan before the first one counts
                Some(j) if !j.spike => (j.from, j.run, j.calm) = (now, 1, 0),
                _ => self.jump = Some(Jump { from: now, run: 1, calm: 0, spike: false, top: top + 1.0, curve_t: self.curve_t, hyst_since: self.hyst_since, rpm: self.current }),
            }
            let lasts = self.jump.as_ref().is_some_and(|j| j.run > 2 || now.since(j.from) >= 9.0);
            if lasts || self.recent.iter().filter(|r| r.hot).count() > 2 {
                self.no_spike();
            }
            return;
        }
        if self.jump.is_some() && (self.load_risen() || usual.is_none_or(|(n, u)| n > u + RISE_C)) {
            return self.no_spike();
        }
        let Some(j) = &mut self.jump else { return };
        if j.spike || v <= j.top && !over {
            j.calm += 1;
        } else {
            // down from the peak, but not back
            j.calm = 0;
            j.run = 0;
        }
        if j.calm == 2 && !j.spike {
            j.spike = true;
            if self.curve_t > j.curve_t {
                (self.curve_t, self.hyst_since) = (j.curve_t, j.hyst_since.or(Some(j.from)));
            }
            if self.current > j.rpm {
                (self.boost_drop, self.drop_why) = (self.current - j.rpm, "short spike");
            }
        }
        let climbs = j.spike && (over || calm.last().is_some_and(|c| *c > j.top) && v > j.top);
        if climbs || !self.recent.iter().any(|r| r.hot) {
            self.no_spike();
        }
    }
    fn no_spike(&mut self) {
        self.jump = None;
        self.recent.iter_mut().for_each(|r| r.hot = false);
    }
    /// the average of the last `n` readings, without a short spike that is over
    fn average(&self, n: usize) -> f64 {
        let all = &self.recent[self.recent.len().saturating_sub(n)..];
        let over = self.jump.as_ref().is_some_and(|j| j.spike);
        let v: Vec<f64> = all.iter().filter(|r| !(over && r.hot)).map(|r| r.v).collect();
        v.iter().sum::<f64>() / v.len().max(1) as f64
    }

    /// One step of `Plain`: the same rules as in `poll`, with the average of all readings and the trim of 2.2.0. `short`: what a
    /// short boost that ended gives back; `e`: target mode, how far over the target and whether that rises
    fn plain_step(&mut self, n: usize, hc: f64, floor: i32, boost: i32, short: i32, e: Option<(f64, bool)>, now: T) {
        let all = &self.recent[self.recent.len().saturating_sub(n)..];
        let avg = all.iter().map(|r| r.v).sum::<f64>() / all.len().max(1) as f64;
        let own = std::mem::replace(&mut self.lap_off, self.lap_plain);
        let (up, down) = (self.curve_rpm(avg), self.curve_rpm(avg + hc));
        self.lap_off = own;
        let p = &mut self.plain;
        if p.curve_t == 0 || up >= p.curve_t {
            (p.curve_t, p.hyst_since) = (up, None);
        } else if now.since(*p.hyst_since.get_or_insert(now)) >= self.hyst_hold {
            p.curve_t = up;
        } else {
            p.curve_t = p.curve_t.min(down);
        }
        let mut base = p.curve_t;
        if let Some((e, rising)) = e {
            let mut step = 0;
            if p.loop_rpm == 0 {
                p.loop_rpm = p.curve_t;
            }
            if e > 0.0 && rising && p.loop_rpm < self.max_rpm {
                step = self.tgt_max_step.min(((e * self.tgt_gain / 100.0).ceil() * 100.0).max(100.0) as i32);
            } else if e < -self.tgt_margin && p.loop_rpm > p.curve_t && p.down_at.is_none_or(|t| now.since(t) >= self.tgt_down_every) {
                (step, p.down_at) = (-self.tgt_down_step, Some(now));
            }
            p.loop_rpm = (p.loop_rpm + step).min(self.max_rpm).max(p.curve_t);
            base = p.loop_rpm;
        }
        let want = self.max_rpm.min(base.max(floor) + boost);
        let was = p.rpm;
        p.rpm = if was == 0 || want >= was || !self.ramp_on {
            want
        } else if short > 0 {
            want.max(was - short)
        } else if p.at.is_none_or(|t| now.since(t) >= self.ramp_every) {
            want.max(was - self.ramp_step)
        } else {
            was
        };
        if let (Some(r), false) = (self.ctl.pin_rpm, self.per_header) {
            self.plain.rpm = self.valid_rpm(r);
        }
        if self.plain.rpm != was {
            self.plain.at = Some(now);
        }
    }

    // ---- the single curve ----
    /// what the one fan follows, with the last value of what is lost
    fn lap_src(&self) -> Vec<(String, f64)> {
        [("cpu", self.counted(false)), ("gpu", self.counted(true))].into_iter().filter_map(|(k, v)| Some((k.to_string(), v?))).collect()
    }
    fn update_laptop_curve(&mut self) {
        let Some(l) = self.prof().map(|p| p.laptop.clone()) else { return };
        self.lap_pts = match &l.curve {
            Some(c) => c.iter().map(|p| (p.0, self.valid_rpm(p.1) as f64)).collect(),
            None => self.points.clone(),
        };
        self.lap_shift = l.shift;
        let span = (self.max_rpm - self.min_rpm).max(100) as f64;
        let on = self.trims_on() && !self.per_header;
        let mut trim = if on { self.trim("fan") } else { 0.0 };
        let push = self.lap_lr.as_ref().filter(|_| on).map_or(0.0, |lr| lr.push);
        let plain = self.lap_lr.as_ref().filter(|_| on).map_or(trim, |lr| lr.plain_trim(&self.prof_name, trim)) + push;
        trim += push;
        if self.real <= REAL_N {
            trim = plain;
        }
        let rpm = |t: f64| net::away(t * span / 100.0 / 100.0) as i32 * 100;
        self.lap_plain = l.offset + rpm(plain) as f64;
        self.lap_trim = rpm(trim);
        self.lap_off = l.offset + self.lap_trim as f64;
        self.lap_min = self.max_rpm.min(self.min_rpm.max(l.min.map(|m| self.valid_rpm(m)).unwrap_or(self.min_rpm)));
        self.lap_max = self.lap_min.max(self.max_rpm.min(l.max.map(|m| self.valid_rpm(m)).unwrap_or(self.max_rpm)));
    }
    fn curve_rpm(&self, t: f64) -> i32 {
        let r = headers::on_curve(&self.lap_pts, t - self.lap_shift);
        let r = net::rint((r + self.lap_off) / 100.0) * 100.0;
        self.valid_rpm(r).min(self.lap_max).max(self.lap_min)
    }

    // ---- files the app reads ----
    /// (the thermal log's fans column, fan-auto.json's rows)
    fn fan_rows(&mut self, read: Option<i32>, tmax: Option<f64>) -> (String, Vec<J>) {
        let r1 = |v: Option<f64>| v.map(|v| net::rd(v, 1));
        if self.per_header {
            let drv = |m: &str| ["software", "dry-run", "monitor", "fixed"].contains(&m);
            let dash = || "-".to_string();
            let txt = self
                .hdrs
                .iter()
                .filter(|h| drv(h.mode))
                .map(|h| {
                    format!(
                        "{}={}%/{}rpm/{}C/{}",
                        h.name,
                        temp_text(h.st.pct),
                        h.rpm.map(|r| net::rint(r).to_string()).unwrap_or_else(dash),
                        h.raw.map(net::f1).unwrap_or_else(dash),
                        net::signed0(h.eff.as_ref().and_then(|e| e.trim).unwrap_or(0.0))
                    )
                })
                .collect::<Vec<_>>()
                .join("; ");
            let rows = self
                .hdrs
                .iter()
                .filter(|h| h.pump || h.role == "radiator" || h.role == "case")
                .map(|h| {
                    obj! { "name" => &h.name, "role" => &h.role, "mode" => h.mode, "pct" => if drv(h.mode) { h.st.pct } else { None }, "trimPct" => r1(h.eff.as_ref().and_then(|e| e.trim)),
                        "learnWhy" => h.lr.as_ref().map(|l| l.why.clone()).unwrap_or_default(), "gainC10" => r1(h.lr.as_ref().and_then(|l| l.gain)), "settleSec" => self.learn.tau.get(&h.name).map(|t| net::rint(*t)),
                        "floorPct" => r1(self.floor(&h.name)), "pinnedPct" => self.ctl.pins.get(&h.name).copied(), "note" => &h.note }
                })
                .collect();
            return (txt, rows);
        }
        // a speed the fan did not take is none that it has: the log of temperatures and the window get no number for it
        let has = self.razer_has();
        let set = if has.is_empty() { Some(self.current) } else { None };
        let txt = format!("fan={}rpm/{}rpm/{}C/{}", set.map_or("-".into(), |r| r.to_string()), read.map(|r| r.to_string()).unwrap_or("-".into()), tmax.map(net::f1).unwrap_or("-".into()), net::signed0(self.lap_trim as f64));
        let note = if self.ceil { format!("hard ceiling: {}", self.ceil_why) } else if self.ctl.pin_rpm.is_some() { "pinned in the app".into() } else { String::new() };
        let note = std::iter::once(note).chain(self.lost_rows().into_iter().map(|r| r.text)).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("; ");
        let mut row = obj! { "name" => "fan", "role" => "laptop", "mode" => self.fan, "rpm" => set, "trimRpm" => self.lap_trim, "learnWhy" => self.lap_lr.as_ref().map(|l| l.why.clone()).unwrap_or_default(),
            "gainC10" => r1(self.lap_lr.as_ref().and_then(|l| l.gain)), "settleSec" => self.learn.tau.get("fan").map(|t| net::rint(*t)), "floorPct" => r1(self.floor("fan")), "pinnedRpm" => self.ctl.pin_rpm, "note" => note };
        if self.on_thinkpad() || self.razer_reads() {
            row.set("rpm", read.into());
        }
        if self.fan == "razer" && self.razer_reads() {
            row.set("setRpm", set.into());
        }
        if let Some(l) = self.tp_level() {
            // 1 to 7, 0 = the firmware runs it
            row.set("level", (l as i32).into());
        }
        (txt, vec![row])
    }
    fn thermal_row(&mut self, now: T, cpu: Option<f64>, gpu: Option<f64>, fans: &str) {
        if self.pc.tlog_every <= 0.0 || (self.sim && !self.opt.has_config) || self.steady().since(self.tlog_at) < self.pc.tlog_every {
            return;
        }
        self.tlog_at = self.steady();
        let n = |v: Option<f64>, d: usize| v.map(|v| net::fixed(v, d, d)).unwrap_or_default();
        let line = format!(
            "{},{},{},{},{},{},{},\"{}\",{},{}",
            now.log(), self.prof_name.replace([',', '"'], ""), self.ceil as i32, n(cpu, 1), n(gpu, 1), n(self.cpu_w, 1), n(self.gpu_load, 0), fans.replace('"', "'"), n(self.cpu_mhz, 0), n(self.cpu_max_mhz, 0)
        );
        let p = self.tlog_path.clone();
        let old = files::with_ext(&p, ".1");
        let r = (|| -> Result<(), String> {
            let mut new = !p.exists();
            if !new && !self.tlog_head_ok {
                let head = files::read_head(&p);
                if head.trim_end_matches(['\r', '\n']) != TLOG_HEAD {
                    files::move_over(&p, &old)?;
                    new = true;
                    self.log(&format!("thermal log: columns changed (now {TLOG_HEAD}): the older rows are in thermal-log.csv.1"));
                }
            }
            self.tlog_head_ok = true;
            if !new && files::len(&p) as f64 > self.pc.tlog_max_kb * 1024.0 {
                files::move_over(&p, &old)?;
                new = true;
                self.log(&format!("thermal log: rotated at {} KB (the older rows are in thermal-log.csv.1)", net::g(self.pc.tlog_max_kb)));
            }
            files::append(&p, &format!("{}{line}\r\n", if new { format!("{TLOG_HEAD}\r\n") } else { String::new() })).map_err(|e| e.to_string())
        })();
        match r {
            Ok(_) => self.tlog_fail.clear(),
            Err(e) if e != self.tlog_fail => {
                self.log(&format!("thermal log: write failed ({e}); the fans are not affected"));
                self.tlog_fail = e;
            }
            _ => {}
        }
    }
    fn auto_status(&mut self, now: T, fans: Vec<J>, reading: J) {
        if self.sim && !self.opt.has_config {
            return;
        }
        let Some(p) = self.prof() else { return };
        let mut o = obj! { "version" => 1, "pid" => std::process::id() as i64, "profile" => &self.prof_name, "profileWhy" => &self.prof_why, "defaultProfile" => &self.pc.default, "pinned" => self.ctl.pin.clone(),
            "profiles" => self.pc.profiles.iter().map(|p| J::from(&p.name)).collect::<Vec<_>>(), "auto" => obj!{ "enabled" => self.pc.auto_on, "rules" => profile::rules_json(&self.pc) },
            "ceiling" => obj!{ "active" => self.ceil, "why" => if self.ceil { self.ceil_why.clone() } else { String::new() }, "cpuC" => self.pc.ceil_c, "gpuC" => self.pc.gpu_ceil_c },
            "learning" => obj!{ "on" => self.learn_on(), "why" => self.learn_off_why() }, "targets" => obj!{ "cpuC" => p.cpu, "gpuC" => p.gpu, "boardC" => p.board },
            "fans" => fans, "lost" => self.lost_rows().into_iter().map(|r| obj! { "name" => r.name, "since" => r.since.iso(), "last" => net::rd(r.last, 1), "text" => r.text }).collect::<Vec<_>>(), "thermalLog" => "thermal-log.csv", "health" => self.health.items.clone(), "now" => reading };
        let sig = o.compact();
        if sig == self.auto_sig && self.steady().since(self.auto_wrote) < 30.0 {
            return;
        }
        self.auto_sig = sig;
        self.auto_wrote = self.steady();
        o.set("at", now.iso().into());
        o.set("cpuMHz", self.cpu_mhz.map(net::rint).into());
        o.set("cpuMaxMHz", self.cpu_max_mhz.map(net::rint).into());
        o.set("last", obj! { "up" => win::up_ms() as f64, "bound" => J::Obj(self.bound.iter().map(|(k, v)| (k.clone(), J::from(v))).collect()),
            "parts" => self.parts.iter().map(|p| obj! { "gpu" => p.gpu, "key" => &p.key, "label" => &p.label, "last" => net::rd(p.last, 1), "since" => p.since.map(|t| t.iso()), "hot" => p.hot }).collect::<Vec<_>>(), "temps" => J::Obj(self.seen.iter().map(|s| (s.key.clone(), J::Arr(vec![net::rd(s.v, 1).into(), s.since.map(|t| t.iso()).into()]))).collect()) });
        // another program reads it at this moment: again at the next poll, not in 30 s
        if files::write_atomic(&self.auto_path, &o.pretty()).is_err() {
            self.auto_sig.clear();
        }
    }

    // ---- one poll ----
    /// -SimHeaders / -SimLoad "control": fan-control.json written before a poll, as the app does
    fn sim_control(&mut self) {
        let Some(s) = self.sim_ld.clone().filter(|_| self.opt.has_config) else { return };
        for (n, ed) in s.get("control").items().iter().enumerate() {
            if ed.get("poll").dbl() != Some(self.sim_poll as f64) || self.controls_done.contains(&n) {
                continue;
            }
            self.controls_done.push(n);
            if ed.get("remove").truthy() {
                let _ = std::fs::remove_file(&self.ctl_path);
            } else {
                let _ = files::write_atomic(&self.ctl_path, &ed.get("json").pretty());
            }
            self.log(&format!("sim: fan-control.json written before poll {}", self.sim_poll));
        }
    }
    fn poll(&mut self) -> Result<(), String> {
        let (cpu, gpu);
        self.want_now = 0;
        self.safety_hung = false;
        self.tp_pending();
        if self.sim {
            (cpu, gpu) = self.sim_list[self.sim_idx];
            self.sim_idx += 1;
            for (g, v) in [(false, cpu), (true, gpu)] {
                self.part(g, "", "", v);
                self.sweep(g);
            }
        } else {
            if self.hwinfo_on && self.loop_n % 20 == 0 && !self.opt.once && !self.dry {
                if let Err(e) = self.keep_hwinfo() {
                    self.log(&format!("HWiNFO start failed: {e}"));
                }
            }
            self.look_for_driver();
            cpu = self.cpu_temp();
            self.log_sources();
            gpu = self.gpu_temp();
            if cpu.is_none() && !self.warned_cpu && self.loop_n >= 10 {
                self.log(&format!("CPU temp unreadable (ThrottleStop log, HWiNFO and LHM all failed or off){}; using GPU only", if self.pawnio { "" } else { "; the PawnIO driver is missing" }));
                self.warned_cpu = true;
            }
            if let (Some(c), true) = (cpu, self.warned_cpu) {
                self.log(&format!("CPU temp back: {}", net::g(c)));
                self.warned_cpu = false;
            }
            let l = self.cpu_load;
            self.cpu_watch(cpu, l);
        }
        win::beat();
        self.sim_poll = self.sim_idx.saturating_sub(1);
        self.sim_control();
        self.update_profile_config();
        self.gpu_load = if self.sim_ld.is_some() { None } else { self.read_gpu_load() };
        self.cpu_w = self.read_cpu_power();
        (self.cpu_mhz, self.cpu_max_mhz) = self.read_clock();
        let (wall, now) = (self.now(), self.steady());
        self.select_profile(now);
        self.update_ceiling(cpu, gpu);
        self.note_poll(now);
        if let Some(mut lr) = self.lap_lr.take() {
            let (src, gone) = (self.lap_src(), self.unread());
            self.settle_spike(&mut lr, "fan", &src, gone, now);
            self.lap_lr = Some(lr);
        }
        self.update_laptop_curve();
        let verify = self.loop_n % self.verify_every() == 0;
        if self.per_header {
            if self.sim_hdr.is_some() {
                self.sim_hdr_idx = self.sim_poll;
            }
            match self.poll_headers(cpu, gpu, verify) {
                Ok(_) => self.hdr_fail = 0,
                Err(e) => {
                    self.hdr_fail += 1;
                    self.log(&format!("headers: error: {e}"));
                    // never left at a stale low percent
                    if self.hdr_fail >= 3 {
                        self.restore_headers();
                        self.log("headers: 3 errors in a row, written headers back to the board default");
                    }
                }
            }
        }
        if cpu.is_none() && gpu.is_none() {
            return self.poll_no_temp(verify);
        }
        // a temp that was read before and is not now goes on counting with its last reading, so losing the hotter sensor
        // never slows the fan; the learner only takes nothing off meanwhile. One lost CPU poll under the ceiling adds no sample
        let (cpu_c, gpu_c) = (self.counted(false), self.counted(true));
        let lost = self.parts.iter().any(|p| p.since.is_some());
        let tmax = hotter(cpu_c, gpu_c).unwrap_or(0.0);
        let n = net::rint(self.cnum("avgSamples", 4.0)).max(1.0) as usize;
        if self.recent.is_empty() || cpu.is_some() || cpu_c.is_none() || !self.ceil || self.cpu_null >= 2 {
            self.take_reading(tmax, n, now);
        }
        let tavg = self.average(n);
        self.update_ambient();
        // 1 the curve, hysteresis on the way down
        let hc = self.cnum("hysteresisC", 3.0);
        let up = self.curve_rpm(tavg);
        self.curve_now = Some(up);
        let down = self.curve_rpm(tavg + hc);
        if self.curve_t == 0 || up >= self.curve_t {
            self.curve_t = up;
            self.hyst_since = None;
        } else {
            let s = *self.hyst_since.get_or_insert(now);
            if now.since(s) >= self.hyst_hold {
                self.curve_t = up;
            } else if down < self.curve_t {
                self.curve_t = down;
            }
        }
        // 2 the room floor
        let (floor, amb_note) = self.ambient_floor(wall);
        // 3 rise boost: held for two polls and warm
        let rise = self.prev_raw.map(|p| tmax - p).unwrap_or(0.0);
        let held = match (self.prev_raw, self.prev_raw2) {
            (Some(a), Some(b)) => a - b >= self.rise && tmax - b >= self.rise,
            _ => false,
        };
        self.prev_raw2 = self.prev_raw;
        self.prev_raw = Some(tmax);
        // the boost goes by all readings, also when a spike is left out of the average
        let all = &self.recent[self.recent.len().saturating_sub(n)..];
        if self.boost_on && held && all.iter().map(|r| r.v).sum::<f64>() / all.len().max(1) as f64 >= self.boost_min_c {
            if now >= self.boost_until {
                self.boost_from = now;
            }
            self.boost_until = now.plus(self.boost_hold);
        }
        let boost = if self.boost_on && now < self.boost_until { self.boost_rpm } else { 0 };
        let mut short = 0;
        if boost == 0 && self.prev_boost > 0 && self.boost_until.since(self.boost_from) < BOOST_SHORT_SEC {
            short = self.prev_boost;
            (self.boost_drop, self.drop_why) = (self.boost_drop.max(self.prev_boost), "short boost");
        }
        self.prev_boost = boost;
        // 3b target mode
        let mut base = self.curve_t;
        let mut tgt_note = String::new();
        let mut tgt = None;
        if self.target_mode {
            let act;
            let e = [cpu_c.map(|c| c - self.cpu_target), gpu_c.map(|g| g - self.gpu_target)].into_iter().flatten().reduce(f64::max).unwrap_or(0.0);
            if self.loop_rpm == 0 {
                self.loop_rpm = self.curve_t;
            }
            let mut step = 0;
            let rising = self.tgt_prev.is_none_or(|p| e >= p);
            tgt = Some((e, rising));
            if e > 0.0 && rising {
                if self.loop_rpm >= self.max_rpm {
                    act = "at max";
                } else {
                    step = self.tgt_max_step.min(((e * self.tgt_gain / 100.0).ceil() * 100.0).max(100.0) as i32);
                    act = "above and rising";
                }
            } else if e > 0.0 {
                act = "above, falling: hold";
            } else if e < -self.tgt_margin {
                if self.loop_rpm <= self.curve_t {
                    act = "at curve";
                } else if now.since(self.tgt_down_at) >= self.tgt_down_every {
                    step = -self.tgt_down_step;
                    self.tgt_down_at = now;
                    act = "below by the margin";
                } else {
                    act = "below: wait";
                }
            } else {
                act = "inside the margin: hold";
            }
            self.tgt_prev = Some(e);
            self.loop_rpm = (self.loop_rpm + step).min(self.max_rpm).max(self.curve_t);
            base = self.loop_rpm;
            let es = net::f1(e);
            tgt_note = format!(
                " mode=target cpuTarget={} gpuTarget={} err={} step={} ({act}) loop={}",
                net::g(self.cpu_target), net::g(self.gpu_target), if e > 0.0 && es != "0.0" { format!("+{es}") } else { es }, net::signed0(step as f64), self.loop_rpm
            );
        }
        let want = self.max_rpm.min(base.max(floor) + boost);
        // 4 the ramp: up at once, down in steps; under the ceiling it goes on from the rpm it would run without it
        let (mut r_cur, mut r_at, mut from_ceil) = (self.current, self.last_change, false);
        if let Some((r, a)) = self.ceil_shadow.take() {
            (r_cur, r_at) = (r, a);
            from_ceil = !self.ceil;
        }
        let since = now.since(r_at);
        let (mut target, mut ramp);
        if r_cur == 0 || want >= r_cur {
            target = want;
            ramp = if r_cur != 0 && want > r_cur { "up".to_string() } else { "none".into() };
        } else if !self.ramp_on {
            target = want;
            ramp = "down direct".into();
        } else if self.boost_drop > 0 {
            target = want.max(r_cur - self.boost_drop);
            ramp = format!("down -{} ({})", r_cur - target, self.drop_why);
        } else if since >= self.ramp_every {
            target = want.max(r_cur - self.ramp_step);
            ramp = format!("down -{}", r_cur - target);
        } else {
            target = r_cur;
            ramp = format!("hold {}s", net::n(self.ramp_every - since, 0));
        }
        self.boost_drop = 0;
        self.plain_step(n, hc, floor, boost, short, tgt, now);
        if self.real <= REAL_N {
            let p = &self.plain;
            if p.curve_t > self.curve_t {
                (self.curve_t, self.hyst_since) = (p.curve_t, p.hyst_since);
            }
            self.loop_rpm = self.loop_rpm.max(p.loop_rpm);
            if p.rpm > target {
                target = p.rpm;
                ramp = "not read: every reading counts".into();
            }
        }
        if let (Some(p), false) = (self.ctl.pin_rpm, self.per_header) {
            target = self.valid_rpm(p);
            ramp = "pinned".into();
        }
        if from_ceil && target != self.current {
            ramp = format!("ceiling released: {} -> {target}{}", self.current, if ramp != "none" { format!(" ({ramp})") } else { String::new() });
        }
        if self.ceil {
            self.ceil_shadow = Some((target, if target != r_cur { now } else { r_at }));
            target = self.max_rpm;
            ramp = "ceiling".into();
        }
        // the single-curve learner; percent = of minRpm..maxRpm
        if !self.let_go().is_empty() {
            // what was seen before does not count on over the time somebody else ran the fan
            self.lap_lr = None;
        }
        if !self.per_header && !self.ceil && self.ctl.pin_rpm.is_none() && self.learn_on() {
            let src = self.lap_src();
            if let Some(err) = self.source_err(&src) {
                let mut lr = self.lap_lr.take().unwrap_or_else(learn::Learn::new);
                let span = (self.max_rpm - self.min_rpm).max(100) as f64;
                let pct = (target - self.min_rpm) as f64 * 100.0 / span;
                let (a, b, w) = (up >= self.lap_max, up <= self.lap_min, self.cpu_w);
                let top = if self.lap_max >= self.max_rpm { 100.0 } else { (self.lap_max - self.min_rpm) as f64 * 100.0 / span };
                self.step_learn(&mut lr, "fan", err, pct, tmax, w, a, b, top, now, src, lost);
                self.lap_lr = Some(lr);
            }
        }
        self.want_now = target;
        let mut why = format!(
            "curve={} boost=+{boost} (rise {}C{}) ambient={amb_note} floor={floor} ramp={ramp} final={target}{tgt_note}",
            self.curve_t,
            net::n(rise, 1),
            if boost > 0 { format!(" until {}", self.clock(self.boost_until).hms()) } else { String::new() }
        );
        self.why_now.clear();
        let sig = format!("{}|{boost}|{floor}|{want}|{target}{}", self.curve_t, if lost { "|not-read" } else { "" });
        if target != up {
            let mut extra = vec![];
            if self.target_mode && base > self.curve_t {
                extra.push(format!("it keeps the CPU under {} C and the GPU under {} C", net::g(self.cpu_target), net::g(self.gpu_target)));
            }
            if floor > self.min_rpm && floor >= base && floor > up {
                extra.push("the room is warm".into());
            }
            let left = self.hyst_since.filter(|_| self.curve_t > up).map(|s| (self.hyst_hold - now.since(s)).max(0.0)).unwrap_or(0.0);
            let hold_floor = self.max_rpm.min(base.max(floor));
            let settle = self.max_rpm.min((up + (base - self.curve_t).max(0)).max(floor));
            let next = if target != self.current { self.ramp_every } else { (self.ramp_every - now.since(self.last_change)).max(0.0) };
            let hs = self.cfg.get("hysteresisC").text();
            let poll = self.cnum("intervalSec", 3.0);
            let pw = why_plain(Why {
                fan: target, curve: up, held: self.curve_t, hold_left: left, boost, extra, ceil: self.ceil.then_some(self.ceil_why.as_str()), firmware: self.fan == "thinkpad", pin: self.ctl.pin_rpm.is_some() && !self.per_header,
                hold_floor, settle, ramp_on: self.ramp_on, step: self.ramp_step, every: self.ramp_every, next_drop: next, poll,
            });
            if !pw.is_empty() {
                why += &format!(" why=\"{pw}\"");
            }
            self.why_now = pw;
            why += &format!(
                " whyv=\"held={} left={} hfloor={hold_floor} settle={settle} up={up} step={} every={} next={} poll={} ramp={} boost={boost} hc={}\"",
                self.curve_t, net::g(net::rd(left, 1)), self.ramp_step, net::g(self.ramp_every), net::g(net::rd(next, 1)), net::g(poll), if self.ramp_on { "on" } else { "off" }, hs.trim()
            );
        }
        if self.ceil && self.why_now.is_empty() {
            let what = if self.ceil_why.starts_with("sensor loss") || self.ceil_why.starts_with("no ") { "A temperature is not read any more" } else { "Too hot" };
            self.why_now = if self.fan == "thinkpad" { format!("{what}: the firmware has the fan until that is over") } else { format!("{what}: full speed until that is over") };
        }
        if lost {
            let n = self.lost_rows().into_iter().filter(|r| ["cpu", "gpu"].contains(&r.key.as_str())).map(|r| format!("{}, last {} C counts", r.name.trim_end_matches(" temp"), net::f1(r.last)));
            why += &format!(" not-read=\"{}\"", n.collect::<Vec<_>>().join("; "));
        }
        why += &format!(" profile={}{}", self.prof_name, if self.ceil { format!(" ceiling=\"{}\"", self.ceil_why) } else { String::new() });
        if self.fan == "none" {
            why += " monitor-only";
            let every = self.look_again();
            if ["auto", "thinkpad", "razer"].contains(&self.backend_pref.as_str()) && self.loop_n % every == every - 1 {
                self.select_backend(false);
                if self.fan != "none" {
                    self.log(&format!("fan backend: {} ({})", self.fan, self.fan_why));
                }
            }
        }
        let cur = self.current;
        let re = self.reassert(verify, cur, target)?;
        let (tok, fr) = self.fan_token();
        let head = format!("cpu={} gpu={} avg={}", temp_text(cpu), temp_text(gpu), net::n(tavg, 1));
        if self.fan == "none" {
            if target != self.current || self.opt.once || sig != self.last_sig {
                self.log(&format!("{head} target={target} monitor-only{tok} | {why}"));
            }
            if target != self.current {
                self.last_change = now;
            }
            self.current = target;
        } else if target != self.current || re {
            self.set_rpm(target, re)?;
            let tok = tok + &self.tp_word();
            self.say_set(&head, target, &tok, &why, re && target == self.current, target != self.current || self.opt.once);
            if target != self.current {
                self.last_change = now;
            }
            self.current = target;
        } else if self.opt.once || self.sim || sig != self.last_sig {
            self.log(&format!("{head} target={target} unchanged{tok} | {why}"));
        }
        if from_ceil {
            self.last_change = if target != r_cur { now } else { r_at };
        }
        self.last_sig = sig;
        if !self.per_header {
            let lap = if self.on_thinkpad() { self.tp_lap(fr) } else if self.razer_asks() { self.razer_lap() } else { Some(health::Lap { cmd: self.current as f64, read: fr.map(|r| r as f64), min: self.min_rpm as f64, max: self.max_rpm as f64 }) };
            self.update_health(cpu, lap);
        }
        self.avg_now = Some(tavg);
        self.poll_files(wall, cpu, gpu, fr, Some(tmax));
        Ok(())
    }
    /// is the speed read back here? Not of a Razer laptop through razer-cli or one that does not tell it, and not in a simulated run
    fn reads_fan(&self) -> bool {
        ["none", "lhm", "thinkpad"].contains(&self.fan) || self.razer_reads()
    }
    fn fan_token(&mut self) -> (String, Option<i32>) {
        if !self.reads_fan() {
            return (String::new(), None);
        }
        let r = self.read_fan_rpm();
        (format!(" fan={}", r.map(|r| r.to_string()).unwrap_or("-".into())), r)
    }
    fn poll_files(&mut self, now: T, cpu: Option<f64>, gpu: Option<f64>, fr: Option<i32>, tmax: Option<f64>) {
        let (txt, rows) = self.fan_rows(fr, tmax);
        self.thermal_row(now, cpu, gpu, &txt);
        // what the window shows as the reading of now: the log has a line only when something changes
        // through razer-cli, and on a laptop that does not tell its real speed, the speed set is all there is, and "measured" says so. A fan that
        // gives none has none, as in the log. And one that did not take the speed has not got it
        let has = self.razer_has();
        let rpm = if self.reads_fan() { fr.map(f64::from) } else { Some(self.current as f64).filter(|_| has.is_empty()) };
        let n = |v: Option<f64>| -> J { v.map(|v| net::rd(v, 1)).into() };
        let why = if !has.is_empty() { self.razer_has_why().into() } else if self.why_now.is_empty() { self.tp_why() } else { self.why_now.clone() };
        let mut o = obj! { "cpu" => n(cpu), "gpu" => n(gpu), "avg" => n(self.avg_now), "rpm" => n(rpm), "curve" => self.curve_now, "why" => why };
        if self.fan == "razer" || self.razer_reads() {
            o.set("measured", self.razer_reads().into());
        }
        if self.fan == "razer" {
            o.set("has", has.into());
        }
        self.auto_status(now, rows, o);
        if self.learn_dirty && self.let_go().is_empty() && self.steady().since(self.learn_saved) >= 300.0 {
            self.save_learn_file();
        }
        self.fail_streak = 0;
        self.look_after_update(cpu, gpu);
    }
    /// an update asks who drives the fans here; or it is a calm moment to look for one
    fn look_after_update(&mut self, cpu: Option<f64>, gpu: Option<f64>) {
        if self.sim || self.dry || self.opt.once || self.opt.shadow {
            return;
        }
        let Some(mut u) = self.update.take() else { return };
        let game = self.auto_hit.as_ref().is_some_and(|h| h.2 == 1) || self.gpu_load.is_some_and(|l| l >= 30.0);
        let cool = |t: Option<f64>, target: f64| t.is_none_or(|t| t <= target - 10.0);
        // the ceiling is also on when a temperature is lost: that is no heat, unless another one that is read is over its limit
        let over = |t: Option<f64>, lim: f64| t.is_some_and(|t| t >= lim);
        let hot = self.ceil && (!self.ceil_loss || over(cpu, self.pc.ceil_c) || over(gpu, self.pc.gpu_ceil_c));
        let unknown = self.ceil_loss || cpu.is_none() && gpu.is_none() || self.parts.iter().any(|p| p.since.is_some());
        let quiet = cool(cpu, self.cpu_target) && cool(gpu, self.gpu_target) && !hot && self.prev_boost == 0 && !game;
        let n = if self.per_header { self.hdrs.iter().filter(|h| h.ours()).count() as i32 } else { 0 };
        let me = crate::update::Alive { fan: self.fan.into(), n, ours: self.drove && self.razer_has().is_empty(), hot, unknown, every: self.interval().min(crate::update::SLOWEST), ..Default::default() };
        if let Some(l) = u.poll(me, quiet, self.cpu_load, self.ctl.auto_update) {
            self.log(&l);
        }
        self.update = Some(u);
    }
    /// no CPU and no GPU temp: full speed while the ceiling holds (it names the sensor loss)
    fn poll_no_temp(&mut self, verify: bool) -> Result<(), String> {
        if !self.ceil {
            return Err("no temperature readable".into());
        }
        let (wall, now) = (self.now(), self.steady());
        let target = self.max_rpm;
        if self.ceil_shadow.is_none() {
            self.ceil_shadow = Some((self.current, self.last_change));
        }
        let re = self.reassert(verify, self.current, target)?;
        let why = format!("final={target} ramp=ceiling (no temperature readable: the curve cannot run) profile={} ceiling=\"{}\"", self.prof_name, self.ceil_why);
        let sig = format!("notemp|{target}");
        let (tok, fr) = self.fan_token();
        if self.fan == "none" {
            if target != self.current || self.opt.once || self.sim || sig != self.last_sig {
                self.log(&format!("cpu=- gpu=- target={target} monitor-only{tok} | {why}"));
            }
        } else if target != self.current || re {
            self.set_rpm(target, true)?;
            let tok = tok + &self.tp_word();
            self.say_set("cpu=- gpu=-", target, &tok, &why, re && target == self.current, target != self.current || self.opt.once);
        } else if self.opt.once || self.sim || sig != self.last_sig {
            self.log(&format!("cpu=- gpu=- target={target} unchanged{tok} | {why}"));
        }
        if target != self.current {
            self.last_change = now;
        }
        self.current = target;
        self.last_sig = sig;
        self.avg_now = None;
        self.curve_now = None;
        self.why_now = if self.fan == "thinkpad" { String::new() } else { "No temperature is read: full speed until there is one".into() };
        self.poll_files(wall, None, None, fr, None);
        Ok(())
    }

    /// the loop. `owner_gone`: the watcher this program runs under has ended
    pub fn run(&mut self, owner_gone: &dyn Fn() -> bool) -> End {
        if !self.opt.once {
            let _ = std::fs::remove_file(&self.stop_path);
        }
        let step = self.step_sec();
        let stop_at = self.sim_hdr.as_ref().and_then(|s| s.get("stopAtPoll").num());
        loop {
            win::beat();
            if stop_at == Some(self.sim_idx as f64) && self.opt.has_config {
                let _ = std::fs::write(&self.stop_path, "stop");
            }
            if !self.opt.once && stop_asked(&self.stop_path, &self.auto_path) {
                self.log("stop: Turn off asked the fan task to stop; the fans go back to board control before it exits");
                return End::Stopped;
            }
            if thinkpad::quit() {
                self.log("stop: Windows ends the session or asked this program to close; the fan stays with the firmware");
                return End::Stopped;
            }
            if self.sim {
                if self.sim_idx >= self.sim_list.len() {
                    return End::Done;
                }
                if self.sim_idx > 0 {
                    self.sim_now = self.sim_now.plus(step);
                }
            } else {
                self.prune_tstop();
            }
            // a defect in one poll is an error of that poll, never the end of the loop with a slow fan
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.poll())).unwrap_or_else(|p| {
                self.hdr_fail += 1;
                Err(format!("internal: {}", p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default()))
            });
            if let Err(e) = r {
                self.fail_streak += 1;
                let back = self.fan == "thinkpad" && (self.fail_streak >= 3 || self.ceil) && !self.dry;
                if back {
                    // before the log: a disk that hangs never holds the hand-back up
                    self.tp_fallback();
                }
                self.log(&format!("error: {e}"));
                if self.hdr_fail >= 3 && self.per_header {
                    self.restore_headers();
                }
                // the fallback never slows the fan: at least the rpm it has and the one this poll wanted, the max under the
                // ceiling (then at once, not after 3). Not when a safety write hung in this poll: that was its try
                if (self.fail_streak >= 3 || self.ceil) && !self.dry && self.fan != "none" && !self.per_header && !self.safety_hung {
                    if !back {
                        let f = self.fallback_rpm.max(self.current).max(self.want_now).max(if self.ceil { self.max_rpm } else { 0 });
                        if self.set_rpm(f, true).is_ok() {
                            self.current = f;
                            self.last_change = self.steady();
                            // one that did not take it: the log says who has the fan (razer_tell)
                            if self.razer_has().is_empty() {
                                self.log(&format!("fallback {f} rpm"));
                            }
                        }
                    }
                }
                self.razer_tell();
            }
            self.loop_n += 1;
            if self.opt.once {
                return End::Done;
            }
            if !self.sim {
                // short naps: a stop request, the end of the watcher and the sign of life are handled within a second
                let (from, every) = (win::awake_ms(), (self.interval() * 1000.0) as u64);
                loop {
                    let n = win::awake_ms();
                    let mut end = from + every;
                    if let Some(u) = self.update.as_ref().filter(|u| u.asked()) {
                        u.answer();
                        end = end.min(from + (crate::update::SLOWEST * 1000.0) as u64);
                    }
                    if n >= end || self.stop_path.exists() || thinkpad::quit() {
                        break;
                    }
                    if owner_gone() {
                        self.log("stop: the watcher ended; the fans go back to board control");
                        return End::OwnerGone;
                    }
                    std::thread::sleep(std::time::Duration::from_millis((end - n).min(1000)));
                    win::beat();
                }
            }
        }
    }
    /// the fans handed back and everything learned saved; runs on every way out of the loop
    pub fn finish(&mut self) {
        // the speed set on the way out (onExit fallback) is no driving
        let drove = self.drove;
        // one poll leaves the fan as set, but for a ThinkPad's: nobody would watch it
        if (!self.opt.once || self.fan == "thinkpad") && !self.dry {
            if let Err(e) = self.restore_on_exit() {
                self.log(&format!("exit: fan restore failed: {e}"));
            }
        }
        if !self.opt.once {
            if self.sim_hdr.is_some() {
                self.restore_headers_on_exit("sim, per header");
            } else if !self.dry && self.fan != "lhm" {
                self.restore_headers();
            }
        }
        self.drove = drove;
        if self.learn_dirty {
            self.save_learn_file();
        }
        if self.health.dirty {
            self.save_health_file();
        }
        self.stop_hwinfo();
        if let Some(m) = self.machine.as_deref_mut() {
            m.close();
        }
    }

    // ---- one-shot modes ----
    /// -Generate: a starting curve from the backend's rpm range and the temp targets
    pub fn generate(opt: &Opt) -> i32 {
        let cfg = if opt.config.exists() {
            match files::read(&opt.config).and_then(|t| J::parse(&t)) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("config: {e}");
                    return 1;
                }
            }
        } else {
            first_config(opt.sim_temps.is_empty() && crate::razer::this_pc())
        };
        let d = default_config();
        let num = |k: &str, def: f64| cfg.get(k).dbl().filter(|_| !cfg.get(k).is_null()).or(d.get(k).num()).unwrap_or(def);
        let b = cfg.get("backend").text().trim().to_lowercase();
        let b = if b.is_empty() { "auto".to_string() } else { b };
        let (rl, rh) = if b == "lhm" { (500.0, 10000.0) } else if b == "thinkpad" || b == "auto" && crate::ec::this_pc() { (2000.0, 8000.0) } else { (2000.0, 5000.0) };
        let valid = |r: f64| (net::away(r / 100.0) * 100.0).min(rh).max(rl);
        let hi = valid(num("maxRpm", rh));
        let lo = hi.min(valid(num("minRpm", rl)));
        let (tc, tg) = (num("cpuTargetC", 75.0), num("gpuTargetC", 70.0));
        let t = net::rint(tc.min(tg));
        let mut prev = 0.0;
        let mut pts: Curve = vec![];
        for (dt, f) in [(-30.0, 0.0), (-20.0, 0.15), (-12.0, 0.35), (-5.0, 0.55), (0.0, 0.75), (10.0, 1.0)] {
            let r = (net::away((lo + (hi - lo) * f) / 100.0) * 100.0).min(hi).max(lo).max(prev);
            prev = r;
            pts.push((t + dt, r));
        }
        let o = obj! { "backend" => b, "range" => format!("{rl}-{rh}"), "minRpm" => lo, "maxRpm" => hi, "cpuTargetC" => tc, "gpuTargetC" => tg, "curve" => curve_json(&pts) };
        println!("generate: {}", o.compact());
        if opt.dry || !opt.sim_temps.is_empty() {
            println!("generate: dry-run, nothing written");
            return 0;
        }
        let mut raw = cfg;
        if opt.config.exists() {
            if let Err(e) = std::fs::copy(&opt.config, files::with_ext(&opt.config, ".bak")) {
                eprintln!("generate: {e}");
                return 1;
            }
        }
        raw.set("curve", curve_json(&pts));
        if let Err(e) = files::write_atomic(&opt.config, &raw.pretty()) {
            eprintln!("generate: {e}");
            return 1;
        }
        println!("generate: curve written to {} (the old file kept as fan-curve.json.bak)", opt.config.display());
        0
    }
    /// the task's own hand-back newer than its last start line: (when, names that failed)
    fn exit_restored(&self) -> Option<(String, String)> {
        let (b, _) = files::tail(&self.log_path, 262144).ok()?;
        for l in String::from_utf8_lossy(&b).lines().rev() {
            let l = l.trim();
            let (Some(at), Some(m)) = (l.get(..19), l.get(20..)) else { continue };
            if m.starts_with("exit: fan headers partly back to the board default (") {
                return Some((at.into(), m.split(" failed: ").nth(1).unwrap_or("?").trim().into()));
            }
            if m.starts_with("exit: fan headers back to the board default") || m.starts_with("exit: fan back to auto") {
                return Some((at.into(), String::new()));
            }
            if m.starts_with("start pid=") {
                return None;
            }
        }
        None
    }
    /// -RestoreAuto
    pub fn restore_auto(&mut self) -> i32 {
        if self.dry {
            self.log(&format!("restore-auto: dry-run: would restore auto (fan backend {})", self.fan));
            return 0;
        }
        if !self.guarded {
            forget(&self.auto_path);
        }
        let left = self.defaults.names();
        if self.fan == "thinkpad" && self.defaults.is_empty() && self.tp_left() {
            self.log("restore-auto: nothing left to do: the fan task had left the ThinkPad's fan to the firmware or another program");
            return 0;
        }
        if self.fan == "thinkpad" || self.defaults.thinkpad.is_some() {
            if let Err(e) = self.tp_back() {
                self.log(&format!("restore-auto: fan restore failed: {e}"));
                return 1;
            }
            if left.is_empty() && self.defaults.razer.is_none() {
                self.log("restore-auto: fan back to auto (fan backend thinkpad)");
                return 0;
            }
        }
        if self.defaults.razer.is_some() {
            if let Err(e) = self.razer_back() {
                self.log(&format!("restore-auto: fan restore failed: {e}"));
                return 1;
            }
            if left.is_empty() && (self.fan == "none" || self.fan == "razer" && !self.cfg.get("onExit").text().trim().eq_ignore_ascii_case("fallback")) {
                self.log("restore-auto: fan back to auto (fan backend razer)");
                return 0;
            }
        }
        if self.fan == "none" && !self.razer.watch.is_empty() && left.is_empty() {
            self.log("restore-auto: nothing left to do: the fans of this Razer laptop were only watched");
            return 0;
        }
        if self.fan == "none" && self.backend_pref != "none" && left.is_empty() {
            match self.exit_restored() {
                Some((at, f)) if f.is_empty() => {
                    self.log(&format!("restore-auto: nothing left to do: the fan task already put the fans back to board control when it stopped ({at})"));
                    return 0;
                }
                Some((at, f)) => self.log(&format!("restore-auto: restore failed: partial: the fan task put only some fan headers back to board control when it stopped ({at}); not restored: {f}")),
                None if self.backend_pref == "auto" => self.log("restore-auto: restore failed: no fan control found from here (backend auto); a monitor-only PC has nothing to restore, LHM fan control needs admin"),
                None => self.log(&format!("restore-auto: restore failed: fan backend {} did not open (got none)", self.backend_pref)),
            }
            return 1;
        }
        // headers some run wrote and never handed back (a crash, a forced end)
        if !left.is_empty() {
            let bad = match self.machine.as_deref_mut() {
                Some(m) => fanwrite::restore_all(m, &mut self.defaults).1,
                None => left,
            };
            if !bad.is_empty() {
                self.log(&format!("restore-auto: restore failed: partial: not restored: {}", bad.join(", ")));
                return 1;
            }
        }
        match self.restore_on_exit() {
            Ok(_) => {
                self.log(&format!("restore-auto: fan back to auto (fan backend {})", self.fan));
                0
            }
            Err(e) => {
                self.log(&format!("restore-auto: fan restore failed: {e}"));
                1
            }
        }
    }
    /// -Calibrate: five levels from max to min, the steady temp of each; too hot or no temp = stop, fans back to auto
    pub fn calibrate(&mut self, owner_gone: &dyn Fn() -> bool) -> i32 {
        let cap = self.cnum("calibrateMaxC", 90.0);
        let null_max = net::rint(self.cnum("calibrateNullMax", 3.0)).max(1.0) as i32;
        let hold = self.cnum("calibrateHoldSec", 60.0).max(5.0);
        let levels: Vec<i32> = if self.fan == "thinkpad" { self.tp_calibrate() } else { (0..5).map(|i| self.valid_rpm(self.fan_max as f64 - (self.fan_max - self.fan_min) as f64 * i as f64 / 4.0)).collect() };
        let l = levels.iter().map(|l| l.to_string()).collect::<Vec<_>>().join(",");
        self.log(&format!("calibrate: backend {}, levels {l} rpm, hold {} s, safety cap {} C", self.fan, net::g(hold), net::g(cap)));
        if self.fan == "none" {
            self.log("calibrate: monitor-only (no writable fan), nothing to calibrate");
            return 2;
        }
        let (mut null_run, mut idx) = (0, 0);
        let mut res: Vec<(i32, f64)> = vec![];
        let r = (|| -> Result<(), String> {
            for lv in levels {
                self.set_rpm(lv, true).map_err(|e| format!("error: {e}"))?;
                let end = self.steady().plus(hold);
                let mut last = None;
                loop {
                    let (mut t, mut read) = (None, true);
                    if self.sim {
                        if let Some(s) = self.sim_list.get(idx) {
                            t = [s.0, s.1].into_iter().flatten().reduce(f64::max);
                            idx += 1;
                        } else {
                            read = false;
                        }
                        self.sim_now = self.sim_now.plus(hold);
                    } else {
                        for _ in 0..self.interval() as i32 {
                            std::thread::sleep(std::time::Duration::from_secs(1));
                            win::beat();
                            if owner_gone() {
                                self.cfg.set("onExit", "auto".into());
                                return Err("the program that started it has ended".into());
                            }
                        }
                        let c = self.cpu_temp();
                        let g = self.gpu_temp();
                        // one that was read before and is not now: the fans never step down on what the others say
                        t = [c, g].into_iter().flatten().reduce(f64::max).filter(|_| self.parts.iter().all(|p| p.since.is_none()));
                    }
                    match t {
                        None if read => {
                            null_run += 1;
                            self.log(&format!("calibrate: no temp at {lv} rpm ({null_run} of {null_max} in a row)"));
                            if null_run >= null_max {
                                return Err(format!("sensor loss: no temp in {null_run} reads in a row at {lv} rpm"));
                            }
                        }
                        None => {}
                        Some(t) => {
                            null_run = 0;
                            if t >= cap {
                                return Err(format!("temp {} C at {lv} rpm reached the safety cap {} C", net::g(t), net::g(cap)));
                            }
                            last = Some(t);
                        }
                    }
                    if self.sim || self.steady() >= end {
                        break;
                    }
                }
                if self.sim && idx >= self.sim_list.len() && last.is_none() {
                    break;
                }
                if let Some(t) = last {
                    res.push((lv, t));
                    self.log(&format!("calibrate: {lv} rpm -> steady {} C", net::n(t, 1)));
                }
            }
            Ok(())
        })();
        if let Err(e) = &r {
            self.log(&format!("calibrate: ABORT, {e}"));
        }
        if self.dry {
            self.log(&format!("calibrate: dry-run: would restore auto (fan backend {})", self.fan));
        } else {
            match self.restore_on_exit() {
                Ok(_) => self.log("calibrate: restored auto"),
                Err(e) => self.log(&format!("calibrate: fan restore failed: {e}")),
            }
        }
        if r.is_err() {
            return 3;
        }
        let l = res.iter().map(|r| format!("{} rpm = {} C", r.0, net::n(r.1, 1))).collect::<Vec<_>>().join("; ");
        self.log(&format!("calibrate: done, {} level(s): {l}", res.len()));
        0
    }
}

#[cfg(test)]
mod tests {
    use super::{first_config, follow, why_plain, Why};
    #[test]
    fn the_sentence_says_what_the_fan_does_and_why() {
        let w = || Why { fan: 3600, curve: 3500, held: 3500, hold_left: 0.0, boost: 0, extra: vec![], ceil: None, firmware: false, pin: false, hold_floor: 3500, settle: 3500, ramp_on: true, step: 200, every: 6.0, next_drop: 20.0, poll: 3.0 };
        let all = [
            (Why { fan: 3500, ..w() }, ""),
            (w(), "Cooling down: 3600 rpm, 3500 in about 21 s"),
            // the curve step holds first, then it slows
            (Why { fan: 3600, curve: 3300, held: 3600, hold_left: 40.0, hold_floor: 3600, settle: 3300, next_drop: 0.0, ..w() }, "Cooling down: 3600 rpm, 3300 in about 48 s"),
            (Why { ramp_on: false, ..w() }, "Cooling down: 3600 rpm, 3500 in a moment"),
            (Why { fan: 3900, boost: 400, ..w() }, "Warming up fast: 3900 rpm for a moment, 400 over the curve"),
            (Why { fan: 3700, settle: 3700, extra: vec!["the room is warm".into()], ..w() }, "3700 rpm, 200 over the curve: the room is warm"),
            (Why { fan: 3900, settle: 3700, extra: vec!["the room is warm".into()], ..w() }, "Cooling down: 3900 rpm, 3700 in about 21 s; that is 200 over the curve: the room is warm"),
            (Why { fan: 3000, pin: true, ..w() }, "Held at 3000 rpm, as you set it; the curve asks for 3500"),
            (Why { fan: 5000, ceil: Some("CPU 86.0 C at or over 85 C for 2 polls in a row"), ..w() }, "Too hot: full speed until that is over"),
            (Why { fan: 5000, ceil: Some("sensor loss: no CPU temp for 2 polls"), ..w() }, "A temperature is not read any more: full speed until that is over"),
        ];
        for (w, t) in all {
            assert_eq!(why_plain(w), t);
        }
    }
    #[test]
    fn a_new_razer_laptop_starts_calm_and_no_other_pc() {
        let k = |r| ["avgSamples", "rampDownEverySec", "boostEnabled"].map(|k| first_config(r).get(k).compact());
        assert_eq!(k(true), ["10", "6", "false"]);
        assert_eq!(k(false), ["4", "null", "null"]);
    }
    /// every way a sensor comes, goes and comes back: (list now, named, what is meant or L for lost, who stands beside)
    #[test]
    fn a_name_follows_the_best_sensor_that_ever_read() {
        type Step = (&'static [(&'static str, f64)], &'static str, &'static str);
        // 0.0 = there without a value; a name not in the list = not there at all
        let runs: [(&str, bool, &[Step]); 9] = [
            ("the best one late", true, &[(&[("a", 0.0), ("b", 35.0)], "b", ""), (&[("a", 70.0), ("b", 35.0)], "a", ""), (&[("a", 0.0), ("b", 35.0)], "L", "b"), (&[("a", 40.0), ("b", 35.0)], "a", "")]),
            ("the best one late, not even listed", true, &[(&[("a", 0.0), ("b", 35.0)], "b", ""), (&[("a", 0.0), ("c", 5.0)], "L", "c"), (&[("a", 70.0), ("c", 5.0)], "a", "")]),
            ("the best one first", true, &[(&[("a", 70.0), ("b", 35.0)], "a", ""), (&[("a", 0.0), ("b", 35.0)], "L", "b"), (&[("a", 0.0)], "L", ""), (&[("a", 71.0)], "a", "")]),
            ("no named one, the second first", false, &[(&[("a", 0.0), ("b", 5.0)], "b", ""), (&[("a", 95.0), ("b", 5.0)], "a", ""), (&[("a", 0.0), ("b", 5.0)], "L", "b")]),
            ("the worse one goes", false, &[(&[("a", 0.0), ("b", 5.0), ("c", 6.0)], "b", ""), (&[("a", 0.0), ("b", 0.0), ("c", 6.0)], "L", "c"), (&[("a", 9.0), ("b", 0.0), ("c", 6.0)], "a", "")]),
            ("gone from the list", false, &[(&[("a", 50.0), ("b", 5.0)], "a", ""), (&[("b", 5.0)], "L", "b"), (&[("a", 51.0), ("b", 5.0)], "a", "")]),
            ("nothing reads yet", true, &[(&[("a", 0.0), ("b", 0.0)], "L", ""), (&[("a", 0.0), ("b", 7.0)], "b", "")]),
            ("nothing there", false, &[(&[], "L", ""), (&[("b", 7.0)], "b", ""), (&[], "L", "")]),
            ("up twice", false, &[(&[("a", 0.0), ("b", 0.0), ("c", 1.0)], "c", ""), (&[("a", 0.0), ("b", 2.0), ("c", 1.0)], "b", ""), (&[("a", 3.0), ("b", 2.0), ("c", 1.0)], "a", ""), (&[("a", 0.0), ("b", 0.0), ("c", 1.0)], "L", "c")]),
        ];
        for (what, named, steps) in runs {
            let mut bound = vec![("other".to_string(), "b".to_string())];
            for (n, (list, meant, beside)) in steps.iter().enumerate() {
                let l: Vec<(String, Option<f64>)> = list.iter().map(|x| (x.0.to_string(), Some(x.1).filter(|v| *v > 0.0))).collect();
                let (m, o) = follow(&mut bound, "k", &l, named);
                assert_eq!((m.map(|i| list[i].0).unwrap_or("L"), o.map(|i| list[i].0).unwrap_or("")), (*meant, *beside), "{what}, step {n}");
            }
        }
    }
}
