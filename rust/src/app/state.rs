//! What the fan task reports, read for the window, the tray and the command line.

use super::store::{self, Profiles};
use crate::engine::profile::is_true;
use crate::json::J;
use crate::net::{self, T};
use crate::{files, obj, win};
use std::path::{Path, PathBuf};

pub fn read_json(p: &Path) -> J {
    files::read(p).and_then(|t| J::parse(&t)).unwrap_or_default()
}

/// fan-control.json: the owner's live choices, applied by the fan task within one poll
#[derive(Clone, Debug, PartialEq)]
pub struct Control {
    pub pin: Option<String>,
    pub learning: bool,
    pub pins: Vec<(String, i32)>,
    pub pin_rpm: Option<i32>,
    pub reset_at: String,
    /// new versions are installed without asking
    pub auto_update: bool,
}
impl Control {
    pub fn read(cfg: &Path) -> Control {
        let j = read_json(&cfg.with_file_name("fan-control.json"));
        Control {
            pin: j.get("pin").str().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
            learning: j.get("learning").is_null() || is_true(j.get("learning")),
            pins: j.get("pins").entries().iter().filter_map(|(k, v)| v.num().map(|v| (k.clone(), net::rint(v.clamp(20.0, 100.0)) as i32))).collect(),
            pin_rpm: j.get("pinRpm").num().map(|v| v.clamp(500.0, 10000.0) as i32),
            reset_at: j.get("resetLearnAt").text(),
            auto_update: is_true(j.get("autoUpdate")),
        }
    }
    pub fn write(&self, cfg: &Path) -> Result<(), String> {
        let mut o = obj! { "pin" => self.pin.clone(), "learning" => self.learning, "pins" => J::Obj(self.pins.iter().map(|(k, v)| (k.clone(), (*v).into())).collect()), "pinRpm" => self.pin_rpm, "resetLearnAt" => &self.reset_at };
        if self.auto_update {
            o.set("autoUpdate", true.into());
        }
        files::write_atomic(&cfg.with_file_name("fan-control.json"), &o.pretty())
    }
    /// read, changed and written in one go, so a click here never undoes one made elsewhere a moment before
    pub fn change(cfg: &Path, f: impl FnOnce(&mut Control)) -> Result<Control, String> {
        let _l = files::lock_config(&cfg.with_file_name("fan-control.json"), || {})?;
        let mut c = Control::read(cfg);
        f(&mut c);
        c.write(cfg)?;
        Ok(c)
    }
}

/// fan-auto.json: what the automation does and why
#[derive(Clone, Default)]
pub struct Auto {
    pub j: J,
    pub fresh: bool,
}
impl Auto {
    pub fn read(cfg: &Path) -> Auto {
        let j = read_json(&cfg.with_file_name("fan-auto.json"));
        let fresh = T::parse(&j.get("at").text()).is_some_and(|t| win::now().since(t).abs() <= 90.0);
        Auto { j, fresh }
    }
    pub fn active(&self, s: &Profiles, c: &Control) -> String {
        if self.fresh {
            if let Some(e) = s.find(&self.j.get("profile").text()) {
                return e.name.clone();
            }
        }
        c.pin.as_ref().and_then(|p| s.find(p)).map(|e| e.name.clone()).unwrap_or(s.default.clone())
    }
    /// temps that are not read any more and still count, a sentence each
    pub fn lost(&self) -> Vec<String> {
        if self.fresh { self.j.get("lost").items().iter().map(|r| r.get("text").text()).filter(|t| !t.is_empty()).collect() } else { vec![] }
    }
    pub fn ceiling(&self) -> Option<String> {
        let c = self.j.get("ceiling");
        (self.fresh && c.get("active").bool() == Some(true)).then(|| c.get("why").text())
    }
}

/// fan-status.json: one row per board header
#[derive(Clone, Default)]
pub struct Status {
    pub j: J,
    pub age: f64,
}
impl Status {
    /// None when there is none or it is over 10 minutes old
    pub fn read(cfg: &Path) -> Option<Status> {
        let j = read_json(&cfg.with_file_name("fan-status.json"));
        let age = win::now().since(T::parse(&j.get("at").text())?);
        (age <= 600.0 && j.get("headers").items().iter().any(|h| h.is_obj())).then_some(Status { j, age })
    }
    pub fn fresh(&self) -> bool {
        self.age <= 30.0
    }
}

/// the fan task's last poll. None = it has stopped or fallen back, or is one before 2.0.6: then the log is all there is.
/// While it runs the log is not used: a steady fan writes no line for minutes, so its last one is old.
fn polled<'a>(a: &'a Auto, l: &Log) -> Option<&'a J> {
    let n = a.j.get("now");
    (a.fresh && n.is_obj() && !matches!(l.state.as_str(), "exit" | "fallback")).then_some(n)
}
/// the last thing in the log is a fan that did not answer, later than the last report: a countdown in that one is no longer true
pub fn no_answer(a: &Auto, l: &Log, now: T) -> bool {
    // whoever drives the fan says so at every poll: an old line is from one that has ended
    let new = |t: T| now.since(t) <= 90.0 && T::parse(&a.j.get("at").text()).is_none_or(|at| t.since(at) > 0.0);
    let fan = ["fan device", "razer-cli", "the laptop has the speed", "the laptop refused the command", "the laptop does not know the command"];
    l.last.contains(" error: ") && fan.iter().any(|t| l.last.contains(t)) && l.last.get(..19).and_then(|t| T::parse(&t.replace(' ', "T"))).is_some_and(new)
}
/// The words of a fan task before 2.3.0 ("hysteresis: the curve step ...; 3600 -> 3500 rpm in about 21 s") in those of now
fn plain(w: String) -> String {
    if !["hysteresis: ", "slow ramp-down: ", " -> "].iter().any(|t| w.contains(t)) {
        return w;
    }
    w.split("; ").find_map(|p| p.split_once(" -> ")).map(|(a, b)| format!("Cooling down: {a} rpm, {}", b.replacen(" rpm", "", 1))).unwrap_or("Cooling down".into())
}
/// the speed the curve asks for now, with all that the profile and learning do to it, as the fan task says it
pub fn curve(a: &Auto, l: &Log) -> Option<f64> {
    polled(a, l)?.get("curve").num()
}
/// Who has the fan of a Razer laptop when this app does not: "laptop", "other" or "open" (engine::blade::who_has), as the fan task
/// says it. "" = this app has it, or none is driven. Every place that tells a speed asks here
pub fn has(a: &Auto, l: &Log) -> &'static str {
    let t = match polled(a, l) {
        Some(n) => n.get("has").text(),
        None if l.state == "exit" || l.backend != "razer" => String::new(),
        None => l.has.clone(),
    };
    ["laptop", "other", "open"].into_iter().find(|k| *k == t).unwrap_or("")
}
/// the same in few words, for a card or the line under a fan
pub fn has_short(has: &str) -> &'static str {
    match has {
        "" => "",
        "laptop" => "the laptop has it",
        "other" => "not the speed set",
        _ => "speed not known",
    }
}
/// why the fan is not on the curve, as the fan task says it; "" = it says nothing
pub fn why(a: &Auto, l: &Log) -> String {
    let has = has(a, l);
    if matches!(has, "laptop" | "other") {
        let w = polled(a, l).map(|n| n.get("why").text()).unwrap_or_default();
        return if w.is_empty() { crate::engine::blade::who_has(has).into() } else { w };
    }
    if l.state != "exit" && no_answer(a, l, win::now()) {
        return "the fan control does not answer now, so the speed stays as it was; it is tried again and again".into();
    }
    plain(polled(a, l).map_or_else(|| l.why.clone(), |n| n.get("why").text()))
}
/// CPU, GPU, their average that the curve goes by, and the fan's rpm
pub fn now(a: &Auto, l: &Log) -> [Option<f64>; 4] {
    if let Some(n) = polled(a, l) {
        return ["cpu", "gpu", "avg", "rpm"].map(|k| n.get(k).num());
    }
    [&l.cpu, &l.gpu, &l.avg, &l.rpm].map(|t| t.replace(',', "").parse().ok().filter(|v: &f64| v.is_finite()))
}
/// is the fan's rpm only the speed set? A Razer laptop through razer-cli reads none back, and an older fan task says nothing about it
pub fn set_only(a: &Auto, l: &Log) -> bool {
    if !has(a, l).is_empty() {
        return false;
    }
    match polled(a, l) {
        Some(n) => n.get("measured").bool() != Some(true) && a.j.get("fans").items().first().is_some_and(|f| f.get("mode").text() == "razer"),
        None => l.rpm_set && l.backend == "razer",
    }
}
/// a Razer laptop nobody tried yet: what to do to have its fan driven, as the fan task says it
pub fn untried(l: &Log) -> Option<String> {
    (l.backend == "none" && l.backend_why.starts_with("this Razer laptop")).then(|| format!("T{}.", &l.backend_why[1..]))
}
/// what the window says about a Razer laptop nobody tried yet, and whether the switch that lets this app drive it stands there
#[derive(Clone, Debug, PartialEq)]
pub struct Drive {
    pub text: String,
    pub switch: bool,
    /// it is known to be a model nobody tried
    pub new: bool,
}
/// does the config name the backend? Only then a model off the list is driven
pub fn named(c: &J) -> bool {
    c.get("backend").text().trim().eq_ignore_ascii_case("razer")
}
/// None = a laptop on the list, or another PC. `has`: who has its fan when this app does not
pub fn drive(l: &Log, named: bool, has: &str) -> Option<Drive> {
    if let Some(text) = untried(l) {
        // one that cannot be driven has no switch, unless it is on and can be taken back
        let switch = named || text.contains(crate::razer::SWITCH);
        // the log names the window; here the switch is right below
        return Some(Drive { text: text.replace(&format!("turn on \"{}\" in the window", crate::razer::SWITCH), "turn this on"), switch, new: true });
    }
    if !named || l.backend != "razer" {
        return None;
    }
    let waits = l.backend_why.contains("first read failed");
    let Some(id) = l.backend_why.split("USB id ").nth(1).and_then(|t| t.get(..4)) else {
        // whatever the laptop says later: what was turned on here can be taken back here
        return l.backend_why.starts_with("direct, first read failed").then(|| Drive { text: "The fan device of this laptop has not answered yet, so its model is not known. This app drives its fans when it answers, because you turned that on.".into(), switch: true, new: false });
    };
    if u16::from_str_radix(id, 16).ok().and_then(crate::razer::model).is_some() {
        return None;
    }
    let does = match has {
        "" | "open" if waits => "It has not answered yet. This app drives its fans when it answers, because you turned that on.",
        "" => "This app drives its fans because you turned that on.",
        "laptop" => "You let this app drive its fans, but the laptop's own automatic has them now.",
        "other" => "You let this app drive its fans, but another program or the laptop has them now.",
        _ => "You let this app drive its fans, but the laptop does not say now whether they take a speed.",
    };
    Some(Drive { text: format!("This Razer laptop (USB id {id}) is new to this app. {does}"), switch: true, new: true })
}
/// does a fan task report the readings now? One that ended leaves its last ones behind
pub fn reported(a: &Auto, l: &Log) -> bool {
    a.fresh && l.state != "exit"
}

/// the last poll line and the source lines of fan-curve.log
#[derive(Clone, Default, Debug)]
pub struct Log {
    pub cpu: String,
    pub gpu: String,
    pub avg: String,
    pub rpm: String,
    /// it is the speed asked for: the line has none that was read
    pub rpm_set: bool,
    /// who has the fan when the speed asked for was not taken (`has`)
    pub has: String,
    pub time: String,
    /// monitor, fallback, exit or ""
    pub state: String,
    pub why: String,
    pub last: String,
    pub source: String,
    pub source_at: String,
    pub source_was: String,
    pub pref: String,
    pub hwinfo: String,
    pub started_at: String,
    pub backend: String,
    pub backend_why: String,
    pub stopped: bool,
    pub ambient: String,
    pub watch: Vec<String>,
    pub watch_path: PathBuf,
}
fn word(s: &str, k: &str) -> String {
    s.split(k).nth(1).map(|r| r.split(' ').next().unwrap_or("").to_string()).unwrap_or_default()
}
/// who has the fan, in a line that says that a speed was not set; "" = it does not say so
fn who(line: &str) -> String {
    let Some(t) = line.split(" not set, ").nth(1) else { return String::new() };
    ["laptop", "other", "open"].into_iter().find(|k| t.starts_with(crate::engine::blade::who_has(k))).unwrap_or("").into()
}
/// "NaN" and "inf" are what a program writes where it has no number: a dash for people
fn no_nan(l: &str) -> String {
    let low = l.to_ascii_lowercase();
    if !low.contains("nan") && !low.contains("inf") {
        return l.into();
    }
    let mut o = String::with_capacity(l.len());
    let mut rest = l;
    while let Some(c) = rest.chars().next() {
        let n = rest.find(|c: char| !c.is_alphanumeric()).unwrap_or(rest.len());
        // a sign before it goes with it; a number's unit can stand right behind it
        let w = &rest[..n];
        let word = ["NaN", "nan", "Infinity", "infinity", "inf"].into_iter().find(|k| w == *k || w.strip_prefix(k).is_some_and(|u| ["C", "rpm", "W"].contains(&u)));
        match word {
            Some(k) => {
                if o.ends_with(['-', '+']) {
                    o.pop();
                }
                o.push('-');
                rest = &rest[k.len()..];
                let unit = rest.find(|c: char| !c.is_alphanumeric()).unwrap_or(rest.len());
                o += &rest[..unit];
                rest = &rest[unit..];
            }
            None => {
                let n = n.max(c.len_utf8());
                o += &rest[..n];
                rest = &rest[n..];
            }
        }
    }
    o
}
fn tail_lines(p: &Path, bytes: u64) -> Vec<String> {
    let Ok((b, len)) = files::tail(p, bytes) else { return vec![] };
    let t = String::from_utf8_lossy(&b).into_owned();
    let mut v: Vec<String> = t.lines().filter(|l| !l.trim().is_empty()).map(|l| no_nan(l.trim_start_matches('\u{feff}'))).collect();
    if len > bytes && !v.is_empty() {
        v.remove(0);
    }
    v
}
impl Log {
    pub fn read(cfg: &Path) -> Log {
        let p = cfg.with_file_name("fan-curve.log");
        let mut l = Log::default();
        let mut lines = tail_lines(&p, 256 << 10);
        // the start line of a long run can be further back
        if !lines.iter().any(|x| x.get(20..).is_some_and(|m| m.starts_with("start pid="))) {
            lines = tail_lines(&files::with_ext(&p, ".1"), 1 << 20);
            lines.extend(tail_lines(&p, 1 << 20));
        }
        for x in &lines {
            let (Some(ts), Some(m)) = (x.get(..19), x.get(20..)) else { continue };
            l.last = x.clone();
            if m.starts_with("cpu=") {
                if m.contains(" avg=") || m.contains("-> ") || m.contains(" target=") {
                    l.cpu = word(m, "cpu=");
                    l.gpu = word(m, " gpu=");
                    l.avg = word(m, " avg=");
                    l.state = if m.contains(" monitor-only") { "monitor".into() } else { String::new() };
                    l.rpm = if m.contains("-> ") && !m.contains(" target=") { word(m, "-> ") } else { word(m, " target=") };
                    let head = m.split(" | ").next().unwrap_or("");
                    l.rpm_set = !head.contains(" fan=");
                    l.has = who(head);
                    if !l.rpm_set {
                        l.rpm = word(head, " fan=");
                    } else if l.state == "monitor" || !l.has.is_empty() {
                        l.rpm = "-".into();
                    }
                    l.time = ts.into();
                    l.why = m.split(" why=\"").nth(1).and_then(|w| w.split('"').next()).unwrap_or("").into();
                    if let Some(a) = m.split(" ambient=").nth(1).and_then(|a| a.split(" floor=").next()) {
                        l.ambient = a.into();
                    }
                }
            } else if m.starts_with("fan: the speed is not set, ") {
                l.has = who(m);
                if l.rpm_set {
                    l.rpm = "-".into();
                }
            } else if let Some(r) = m.strip_prefix("cpu source: ") {
                l.source = r.split(' ').next().unwrap_or("").into();
                l.source_at = ts.into();
                l.source_was = r.split("(was ").nth(1).map(|w| w.trim_end_matches(')').into()).unwrap_or_default();
                l.stopped = false;
            } else if m.starts_with("start pid=") {
                l.pref = word(m, "cpuSource=");
                l.hwinfo = word(m, "hwinfo=");
                l.started_at = ts.into();
                l.source.clear();
                l.source_at.clear();
                l.source_was.clear();
                l.backend.clear();
                l.backend_why.clear();
                l.has.clear();
                l.stopped = false;
            } else if let Some(r) = m.strip_prefix("fan backend: ") {
                let (n, w) = r.split_once(" (").unwrap_or((r, ""));
                l.backend = n.into();
                l.backend_why = w.strip_suffix(')').unwrap_or(w).into();
            } else if m.starts_with("exit: ") {
                l.stopped = true;
                l.state = "exit".into();
                if let Some(r) = m.strip_prefix("exit: set ") {
                    l.rpm = r.split(' ').next().unwrap_or("").into();
                    l.rpm_set = true;
                }
            } else if let Some(r) = m.strip_prefix("fallback ") {
                l.rpm = r.split(' ').next().unwrap_or("").into();
                l.rpm_set = true;
                l.has.clear();
                l.state = "fallback".into();
            }
        }
        let w = read_json(cfg).get("cpuWatch").get("log").text();
        l.watch_path = cfg.with_file_name(if w.is_empty() { "cpu-watch.log" } else { &w });
        l.watch = tail_lines(&l.watch_path, 16 << 10);
        l.watch = l.watch.split_off(l.watch.len().saturating_sub(8));
        l
    }
    pub fn source_line(&self) -> String {
        let hw = if self.hwinfo.eq_ignore_ascii_case("true") { ", older extra source on" } else { "" };
        let pref = if self.pref.is_empty() { String::new() } else { format!(" (set to {}{hw})", source_label(&self.pref)) };
        if self.stopped {
            return format!("CPU source: none, the fan program has stopped{pref}");
        }
        if self.source.is_empty() {
            return format!("CPU source: {}{pref}", if self.started_at.is_empty() { "not in the log yet" } else { "starting" });
        }
        format!("CPU source: {} since {}{pref}", source_label(&self.source), self.source_at)
    }
    pub fn backend_line(&self) -> String {
        match self.backend.as_str() {
            "lhm" => format!("Fan control: board fan headers ({})", self.backend_why.replace("LibreHardwareMonitor, ", "")),
            "razer" => match self.backend_why.strip_prefix("direct, ") {
                Some(w) => format!("Fan control: Razer laptop fans, set by this app itself ({w})"),
                None => "Fan control: Razer laptop fans through razer-cli".into(),
            },
            "thinkpad" => format!("Fan control: ThinkPad fan ({})", self.backend_why),
            "none" if untried(self).is_some() => untried(self).unwrap_or_default(),
            "none" => format!("Fan control: none, temps are shown and no fan is set ({})", self.backend_why),
            "" => "Fan control: not in the log yet".into(),
            b => format!("Fan control: {b}"),
        }
    }
}
pub fn source_label(s: &str) -> String {
    match s.to_lowercase().as_str() {
        "throttlestop" => "older source (log file)".into(),
        "hwinfo" => "older source (shared memory)".into(),
        "lhm" => "the CPU's own sensor (PawnIO)".into(),
        "ec" => "the ThinkPad's own sensor (embedded controller)".into(),
        "gpu-only" => "none, GPU temp only".into(),
        _ => s.into(),
    }
}
/// a log line for people: no humidity, temps to one decimal
pub fn clean_line(l: &str) -> String {
    l.split(' ').filter(|w| !w.starts_with("humidity=") && !w.starts_with("rh=")).map(|w| match w.split_once('=') {
        Some((k, v)) if ["cpu", "gpu", "avg", "outdoor", "room"].contains(&k) => v.parse::<f64>().map(|v| format!("{k}={}", net::f1(v))).unwrap_or(w.into()),
        _ => w.to_string(),
    }).collect::<Vec<_>>().join(" ")
}

/// ambient.json: (outdoor temp, place, "updated" time) when it is fresh and of the configured place
pub fn outdoor(cfg: &Path, c: &J) -> Option<(f64, String, String)> {
    let a = read_json(&cfg.with_file_name("ambient.json"));
    let near = |k: &str| {
        let w = if c.get("location").get(k).is_null() { c.get(k) } else { c.get("location").get(k) };
        a.get(k).num().zip(w.dbl()).is_some_and(|(x, y)| (x - net::rd(y, 2)).abs() <= 0.011)
    };
    let at = a.get("at").text();
    let t = T::parse(&at)?;
    let off = at.get(19..).unwrap_or("").trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let mut t = t;
    if off.starts_with('Z') {
        t = T(t.0 + win::tz_minutes() * 60000);
    } else if off.len() == 6 {
        let m = off[1..3].parse::<i64>().ok()? * 60 + off[4..6].parse::<i64>().ok()?;
        t = T(t.0 + (win::tz_minutes() - if off.starts_with('-') { -m } else { m }) * 60000);
    }
    let age = win::now().since(t);
    (near("latitude") && near("longitude") && (-600.0..=7200.0).contains(&age)).then(|| Some((a.get("tempC").num()?, a.get("name").text(), t.hms()[..5].to_string())))?
}
pub fn amb_on(c: &J) -> bool {
    c.get("ambientEnabled").is_null() || crate::engine::cfg_on(c.get("ambientEnabled"))
}
/// (estimate, where from)
pub fn room(cfg: &Path, c: &J) -> (f64, &'static str) {
    let p = store::indoor_params(c);
    let o = if amb_on(c) { outdoor(cfg, c).map(|o| o.0) } else { None };
    (store::indoor(p, o), if p.2 { "fixed" } else if o.is_some() { "outdoor" } else { "roomTempC" })
}
/// every fan header the config or the fan task knows
pub fn fan_names(cfg: &Path) -> Vec<String> {
    let mut v: Vec<String> = vec![];
    let c = read_json(cfg);
    let s = read_json(&cfg.with_file_name("fan-status.json"));
    for (o, k) in [(&c, "match"), (&c, "name"), (&s, "name")] {
        for h in o.get("headers").items() {
            let n = h.get(k).text();
            if !n.is_empty() && !v.iter().any(|x| x.eq_ignore_ascii_case(&n)) {
                v.push(n);
            }
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_word_for_no_number_becomes_a_dash_and_other_words_stay() {
        assert_eq!(no_nan("cpu=NaN gpu=-inf avg=NaNC -> NaN rpm fan=infinityrpm | 40%"), "cpu=- gpu=- avg=-C -> - rpm fan=-rpm | 40%");
        for t in ["info: Nanjing, fan \"Banana\" infeed", "Infinity Fan 2x", "°C, in\u{e9}", ""] {
            assert_eq!(no_nan(t).replace('-', "Infinity"), t);
        }
    }
    #[test]
    fn a_razer_laptop_says_what_its_speed_is_and_who_sets_it() {
        let d = std::env::temp_dir().join(format!("fancurve-state-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let c = d.join("fan-curve.json");
        let log = |t: &str| {
            std::fs::write(d.join("fan-curve.log"), format!("2026-01-05 08:00:00 start pid=1\n{t}")).unwrap();
            Log::read(&c)
        };
        let none = Auto::default();
        let l = log("2026-01-05 08:00:00 fan backend: razer (direct, Razer Blade 17 (2022), USB id 028b)\n2026-01-05 08:00:03 cpu=60 gpu=50 avg=60 -> 3000 rpm fan=2900 | curve=3000\n");
        assert_eq!(l.backend_line(), "Fan control: Razer laptop fans, set by this app itself (Razer Blade 17 (2022), USB id 028b)");
        assert!(l.rpm == "2900" && !set_only(&none, &l) && untried(&l).is_none());
        let l = log("2026-01-05 08:00:00 fan backend: razer (razer-cli answered (C:\\x\\razer-cli.exe))\n2026-01-05 08:00:03 cpu=60 gpu=50 avg=60 -> 3000 rpm | curve=3000\n");
        assert!(l.backend_line().ends_with("through razer-cli") && l.rpm == "3000" && set_only(&none, &l));
        // the fan task's own file: who read it says so, and one before that did not read it
        for (measured, set) in [(",\"measured\":true", false), (",\"measured\":false", true), ("", true)] {
            std::fs::write(d.join("fan-auto.json"), format!(r#"{{"at":"{}","fans":[{{"mode":"razer"}}],"now":{{"rpm":3000{measured}}}}}"#, win::now().iso())).unwrap();
            assert_eq!(set_only(&Auto::read(&c), &l), set, "{measured}");
        }
        // a fan that does not answer: said, and no countdown that is no longer true; a later report ends it, so does a dead fan task
        let auto = |ago: f64| Auto { j: J::parse(&format!(r#"{{"at":"{}","fans":[],"now":{{"rpm":3000,"why":"in about 3 s"}}}}"#, win::now().plus(-ago).iso())).unwrap(), fresh: ago <= 90.0 };
        let err = |ago: f64, t: &str| log(&format!("{} error: {t}\n", win::now().plus(-ago).iso().replace('T', " ")));
        for t in ["razer-cli fan rpm 3000 did not answer in 10 s and was ended", "the fan device was busy; a faster fan does not wait", "the fan device gave only answers for another program", "the last call to the fan device still hangs", "the laptop's fan device is not there; next try in 5 s", "the laptop refused the command 0x0d01 (zone 1, status 3)"] {
            assert!(why(&auto(20.0), &err(5.0, t)).starts_with("the fan control does not answer now"), "{t}");
            assert!(why(&auto(200.0), &err(5.0, t)).starts_with("the fan control does not answer now"), "{t}");
            assert_eq!((why(&auto(2.0), &err(5.0, t)).as_str(), why(&auto(400.0), &err(300.0, t)).contains("answer now")), ("in about 3 s", false), "{t}");
        }
        assert_eq!(why(&auto(20.0), &err(5.0, "nvidia-smi did not answer")), "in about 3 s");
        let l = log("2026-01-05 08:00:00 fan backend: none (this Razer laptop (USB id 0270) is new to this app: its fan speed is shown, no fan is set. To let it)\n");
        assert_eq!(l.backend_line(), "This Razer laptop (USB id 0270) is new to this app: its fan speed is shown, no fan is set. To let it.");
        // the switch stands where the fans can be driven, and where it is on; a laptop on the list and another PC have none
        let at = |b: &str, named: bool| drive(&log(&format!("2026-01-05 08:00:00 fan backend: {b}\n")), named, "").map(|d| d.switch);
        let can = "none (this Razer laptop (USB id 0233) is new to this app: it does not tell its fan speed, no fan is set. To let the fan follow your curve, turn on \"Let this app drive the fans\" in the window)";
        let not = "none (this Razer laptop (USB id 0233) is new to this app and does not answer what is needed to set a fan: this app cannot drive its fans)";
        assert_eq!([at(can, false), at(can, true), at(not, false), at(not, true)], [Some(true), Some(true), Some(false), Some(true)]);
        let on = "razer (direct, USB id 0233, does not tell its real speed)";
        assert_eq!([at(on, true), at(on, false), at("razer (direct, Razer Blade 17 (2022), USB id 028b)", true), at("lhm (x)", true), at("none (no writable fan found: monitor-only)", true)], [Some(true), None, None, None, None]);
        // a model off the list keeps its way back, whatever it said at the start and whichever way drives it
        for b in ["razer (direct, USB id 0233, first read failed: the fan device was busy)", "razer (razer-cli answered (x), USB id 0233)", "razer (direct, first read failed: the laptop's fan device is not there)"] {
            assert_eq!((at(b, true), at(b, false)), (Some(true), None), "{b}");
        }
        assert_eq!(at("razer (direct, USB id 028b, first read failed: the laptop's fan device is not there)", true), None);
        let _ = std::fs::remove_file(d.join("fan-auto.json"));
        // the speed was not taken: the line names who has the fan, and no number is called set
        for (h, who) in [("laptop", "the laptop's own automatic has the fan"), ("other", "another program or the laptop has the fan")] {
            let on = "2026-01-05 08:00:00 fan backend: razer (direct, USB id 0233, does not tell its real speed)\n";
            for line in [format!("2026-01-05 08:00:03 cpu=60 gpu=50 avg=60 target=3000 not set, {who} | curve=3000\n"), format!("2026-01-05 08:00:03 cpu=60 gpu=50 avg=60 -> 3000 rpm | curve=3000\n2026-01-05 08:00:06 fan: the speed is not set, {who}\n")] {
                let l = log(&format!("{on}{line}"));
                assert_eq!((has(&none, &l), l.rpm.as_str(), set_only(&none, &l), now(&none, &l)[3], why(&none, &l).as_str()), (h, "-", false, None, who), "{line}");
                assert!(drive(&l, true, h).unwrap().text.contains("You let this app drive its fans, but"));
                let l = log(&format!("{on}{line}2026-01-05 08:00:09 cpu=60 gpu=50 avg=60 -> 3000 rpm | curve=3000\n"));
                assert_eq!((has(&none, &l), l.rpm.as_str(), set_only(&none, &l)), ("", "3000", true), "{line}");
            }
        }
        assert!(log("2026-01-05 08:00:00 fan backend: none (backend none: monitor-only)\n").backend_line().starts_with("Fan control: none"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
