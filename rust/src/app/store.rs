//! fan-curve.json as the app edits it: only the values that change are rewritten, every other byte stays; checks, the
//! field table, presets, profiles.

use crate::engine::profile::{self, builtins, Prof};
use crate::engine::{cfg_on, headers::header_errors, Curve};
use crate::json::J;
use crate::{files, net, obj};
use std::path::{Path, PathBuf};

// ---- byte-preserving edits ----
struct Node {
    start: usize,
    end: usize,
    /// key and value of an object, in order; None = not an object
    kids: Option<Vec<(String, Node)>>,
}
/// strict JSON only: what the script cannot read is refused here, never repaired
struct Scan<'a> {
    b: &'a [u8],
    i: usize,
}
impl Scan<'_> {
    fn ws(&mut self) {
        while self.b.get(self.i).is_some_and(|c| b" \t\r\n".contains(c)) {
            self.i += 1;
        }
    }
    fn bad<T>(&self, w: &str) -> Result<T, String> {
        let line = self.b[..self.i.min(self.b.len())].iter().filter(|c| **c == b'\n').count() + 1;
        Err(format!("{w} on line {line}"))
    }
    fn string(&mut self) -> Result<String, String> {
        let s = self.i;
        self.i += 1;
        loop {
            match self.b.get(self.i) {
                None => return self.bad("a text is not closed"),
                Some(b'\\') => self.i += 2,
                Some(b'"') => break,
                Some(c) if *c < 0x20 => return self.bad("a line break inside a text"),
                _ => self.i += 1,
            }
        }
        self.i += 1;
        J::parse(&String::from_utf8_lossy(&self.b[s..self.i])).map(|j| j.text())
    }
    fn val(&mut self, d: usize) -> Result<Node, String> {
        self.ws();
        let start = self.i;
        if d > 64 {
            return self.bad("nested too deep");
        }
        let mut kids = None;
        match self.b.get(self.i) {
            None => return self.bad("the file ends too early"),
            Some(b'"') => {
                self.string()?;
            }
            Some(c @ (b'{' | b'[')) => {
                let (o, close) = (*c == b'{', if *c == b'{' { b'}' } else { b']' });
                self.i += 1;
                let mut v: Vec<(String, Node)> = vec![];
                self.ws();
                if self.b.get(self.i) == Some(&close) {
                    self.i += 1;
                } else {
                    loop {
                        self.ws();
                        let mut k = String::new();
                        if o {
                            if self.b.get(self.i) != Some(&b'"') {
                                return self.bad("a name in double quotes is missing");
                            }
                            k = self.string()?;
                            if v.iter().any(|x| x.0.eq_ignore_ascii_case(&k)) {
                                return self.bad(&format!("duplicate key \"{k}\" (keys differing only in case count as one)"));
                            }
                            self.ws();
                            if self.b.get(self.i) != Some(&b':') {
                                return self.bad("':' is missing");
                            }
                            self.i += 1;
                        }
                        let n = self.val(d + 1)?;
                        v.push((k, n));
                        self.ws();
                        match self.b.get(self.i) {
                            Some(b',') => self.i += 1,
                            Some(c) if *c == close => {
                                self.i += 1;
                                break;
                            }
                            _ => return self.bad("',' or the closing bracket is missing"),
                        }
                    }
                }
                if o {
                    kids = Some(v);
                }
            }
            _ => {
                while self.b.get(self.i).is_some_and(|c| c.is_ascii_alphanumeric() || b"+-.".contains(c)) {
                    self.i += 1;
                }
                let w = &self.b[start..self.i];
                let num = w.first().is_some_and(|c| c.is_ascii_digit() || *c == b'-') && std::str::from_utf8(w).ok().and_then(|w| w.parse::<f64>().ok()).is_some_and(f64::is_finite) && !w.ends_with(b".") && !w.starts_with(b"-.");
                let zero = w.len() > 1 && w[0] == b'0' && w[1].is_ascii_digit();
                if !(w == b"true" || w == b"false" || w == b"null" || num && !zero) {
                    return self.bad("not a JSON value (no comments, no trailing commas)");
                }
            }
        }
        Ok(Node { start, end: self.i, kids })
    }
}
fn scan(t: &str) -> Result<Node, String> {
    let mut s = Scan { b: t.as_bytes(), i: 0 };
    let n = s.val(0)?;
    s.ws();
    if s.i < t.len() {
        return s.bad("extra text after the end");
    }
    Ok(n)
}
/// plain JSON, as every reader of the config takes it
pub fn strict(t: &str) -> Result<J, String> {
    scan(t.trim_start_matches('\u{feff}'))?;
    J::parse(t)
}
pub type Edit = (Vec<String>, J);
/// `path` set to `v`; J::Null removes the key
pub fn edit(path: &str, v: impl Into<J>) -> Edit {
    (path.split('.').map(String::from).collect(), v.into())
}
fn style(t: &str) -> (&'static str, String) {
    let nl = if t.contains("\r\n") { "\r\n" } else { "\n" };
    let ind = t.lines().skip(1).find(|l| !l.trim().is_empty()).map(|l| l.chars().take_while(|c| *c == ' ' || *c == '\t').collect()).unwrap_or("    ".into());
    (nl, ind)
}
fn put(t: &str, path: &[String], v: &J) -> Result<String, String> {
    let root = scan(t)?;
    let (nl, ind) = style(t);
    let mut n = &root;
    for (d, k) in path.iter().enumerate() {
        let Some(kids) = &n.kids else { return Err(format!("{k}: its parent is not an object")) };
        let last = d == path.len() - 1;
        let at = kids.iter().position(|x| x.0.eq_ignore_ascii_case(k));
        let pad = ind.repeat(d + 1);
        let text = |v: &J| v.pretty().replace("\r\n", &format!("{nl}{pad}"));
        match at {
            Some(i) if last && v.is_null() => {
                // the key with its comma
                let key = |i: usize| if i == 0 { n.start + 1 } else { kids[i - 1].1.end };
                let (a, b) = if i + 1 < kids.len() && i == 0 { (t[..kids[1].1.start].rfind('"').and_then(|e| t[..e].rfind('"')).map(|s| (kids[0].1.start, s)).map(|_| n.start + 1).unwrap(), t[kids[0].1.end..].find(',').map(|c| kids[0].1.end + c + 1).unwrap()) } else { (key(i), kids[i].1.end) };
                return Ok(format!("{}{}", &t[..a], &t[b..]));
            }
            Some(i) if last => {
                let c = &kids[i].1;
                return Ok(format!("{}{}{}", &t[..c.start], text(v), &t[c.end..]));
            }
            Some(i) => n = &kids[i].1,
            None if v.is_null() => return Ok(t.into()),
            None => {
                // the missing part of the path as one new value after the last one
                let mut x = v.clone();
                for p in path[d + 1..].iter().rev() {
                    x = J::Obj(vec![(p.clone(), x)]);
                }
                let line = format!("{nl}{pad}{}: {}", J::from(k).compact(), text(&x));
                return Ok(match kids.last() {
                    Some(l) => format!("{},{line}{}", &t[..l.1.end], &t[l.1.end..]),
                    None => format!("{}{{{line}{nl}{}}}{}", &t[..n.start], ind.repeat(d), &t[n.end..]),
                });
            }
        }
    }
    Ok(t.into())
}
/// all edits or none; true = the file changed. The old file is kept as .bak
pub fn save(cfg: &Path, edits: &[Edit]) -> Result<bool, String> {
    write(cfg, false, |_| Ok(edits.to_vec()))
}
/// the same with the edits made from the file as it is once the lock is held: what changed there meanwhile stays, and
/// what does not go together with it is refused
pub fn save_with(cfg: &Path, edits: impl FnOnce(&J) -> Result<Vec<Edit>, String>) -> Result<bool, String> {
    write(cfg, true, edits)
}
fn write(cfg: &Path, check: bool, edits: impl FnOnce(&J) -> Result<Vec<Edit>, String>) -> Result<bool, String> {
    let _l = files::lock_config(cfg, || {})?;
    let raw = std::fs::read(cfg).map_err(|e| e.to_string())?;
    let raw = String::from_utf8(raw).map_err(|_| "the file is not UTF-8 text")?;
    let bom = raw.starts_with('\u{feff}');
    let mut t = raw.trim_start_matches('\u{feff}').to_string();
    let was = J::parse(&t)?;
    for (p, v) in &edits(&was)? {
        let mut cur = &was;
        for k in p {
            cur = cur.get(k);
        }
        // the same value in other words (3 and 3.0) is no change
        if same(cur, v) {
            continue;
        }
        t = put(&t, p, v)?;
    }
    let (old, new) = (validate(&was), strict(&t)?);
    let bad: Vec<String> = validate(&new).into_iter().filter(|e| check && !old.contains(e)).collect();
    if !bad.is_empty() {
        return Err(bad.join("; "));
    }
    let new = if bom { format!("\u{feff}{t}") } else { t };
    if new == raw {
        return Ok(false);
    }
    std::fs::copy(cfg, files::with_ext(cfg, ".bak")).map_err(|e| format!("backup: {e}"))?;
    files::write_atomic(cfg, &new)?;
    Ok(true)
}
pub fn same(a: &J, b: &J) -> bool {
    match (a, b) {
        (J::Num(x, _), J::Num(y, _)) => x == y,
        (J::Arr(x), J::Arr(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same(p, q)),
        (J::Obj(x), J::Obj(y)) => x.len() == y.len() && x.iter().all(|(k, v)| b.has(k) && same(v, b.get(k))),
        _ => a == b,
    }
}
/// what was changed from `was` to `now`, done to `on`: every key nobody touched here keeps the value it has there
pub fn patch(on: &J, was: &J, now: &J) -> J {
    if same(was, now) {
        return on.clone();
    }
    if !(on.is_obj() && was.is_obj() && now.is_obj()) {
        return now.clone();
    }
    let mut r = on.clone();
    for (k, v) in now.entries() {
        if !was.has(k) || !same(was.get(k), v) {
            r.set(k, patch(on.get(k), was.get(k), v));
        }
    }
    for (k, _) in was.entries().iter().filter(|x| !now.has(&x.0)) {
        r.remove(k);
    }
    r
}
/// the edited header entries on those of the file, found by their name
pub fn patch_headers(on: &J, was: &[J], now: &[J]) -> J {
    let name = |h: &J| if h.get("match").truthy() { h.get("match").text() } else { h.get("name").text() };
    let mut r: Vec<J> = on.items().into_iter().cloned().collect();
    for (i, h) in now.iter().enumerate() {
        let w = was.get(i).unwrap_or(&J::Null);
        if same(w, h) {
            continue;
        }
        match r.iter().position(|x| name(x).eq_ignore_ascii_case(&name(h))) {
            Some(k) => r[k] = patch(&r[k], w, h),
            None => r.push(h.clone()),
        }
    }
    J::Arr(r)
}
pub fn load(cfg: &Path) -> Result<J, String> {
    let j = files::read(cfg).and_then(|t| strict(&t))?;
    if j.is_obj() {
        Ok(j)
    } else {
        Err("not a JSON object".into())
    }
}

// ---- the field table ----
pub struct Field {
    pub key: &'static str,
    pub label: &'static str,
    pub min: f64,
    pub max: f64,
    pub step: f64,
    pub unit: &'static str,
    pub group: &'static str,
    /// the script's default; None = only shown when the file has the key
    pub def: Option<f64>,
    pub tip: &'static str,
}
const fn f(key: &'static str, label: &'static str, min: f64, max: f64, step: f64, unit: &'static str, group: &'static str, def: Option<f64>, tip: &'static str) -> Field {
    Field { key, label, min, max, step, unit, group, def, tip }
}
pub const CURVE: &str = "Curve";
pub const TIMING: &str = "Smoothing and timing";
pub const TARGET: &str = "Target mode";
pub const BACKEND: &str = "Keeping control";
pub const WATCH: &str = "Who heats the CPU";
pub const LEGACY: &str = "Older CPU sources";
/// only the window reads these: no restart of the fan task
pub const COLOURS: &str = "Temperature colours";
/// labels, ranges and texts of app/ConfigStore.cs (Settings, Symptoms, ReactiveStore.Fields)
pub const FIELDS: [Field; 32] = [
    f("minRpm", "Min fan", 2000.0, 8000.0, 100.0, "rpm", CURVE, Some(2600.0), "Too loud when idle: lower it. Too warm when idle: raise it."),
    f("maxRpm", "Max fan", 2000.0, 8000.0, 100.0, "rpm", CURVE, Some(5000.0), "The fan's top speed (at most 5000 on a Razer laptop; on a ThinkPad the speed of its fastest step). Give the last curve point this speed too."),
    f("fallbackRpm", "Without a reading", 2000.0, 8000.0, 100.0, "rpm", CURVE, Some(4000.0), "The speed it runs at while no temperature can be read."),
    f("riseC", "Rise", 1.0, 10.0, 1.0, "°C", "boostEnabled", Some(2.0), "A jump of this much starts the boost. It starts too often: raise it."),
    f("boostMinTempC", "Boost from", 40.0, 100.0, 1.0, "°C", "boostEnabled", Some(65.0), "No boost under this temperature. Boosts at light work: raise it."),
    f("boostRpm", "Boost", 0.0, 3000.0, 100.0, "rpm", "boostEnabled", Some(400.0), "How much faster it runs during a boost. Too loud: lower it."),
    f("boostHoldSec", "Hold", 0.0, 120.0, 1.0, "s", "boostEnabled", Some(15.0), "How long a boost lasts."),
    f("rampDownStep", "Step", 100.0, 1000.0, 100.0, "rpm", "rampDownEnabled", Some(200.0), "How much it slows each time. Stays loud long after work: raise it."),
    f("rampDownEverySec", "Slow down every", 1.0, 120.0, 1.0, "s", "rampDownEnabled", Some(15.0), "How often it slows. You hear the steps: raise it."),
    f("hysteresisC", "Drop before it slows", 0.0, 10.0, 1.0, "°C", TIMING, Some(3.0), "How far the temperature falls before the fan slows. Goes up and down all the time: raise it."),
    f("avgSamples", "Readings to average", 1.0, 10.0, 1.0, "", TIMING, Some(4.0), "More = calmer, less = quicker to react."),
    f("spikeC", "Short spike from", 0.0, 20.0, 1.0, "°C", TIMING, Some(crate::engine::SPIKE_C), "Laptops: a jump this far up that is gone after a reading or two does not keep the fan fast. 0 = every jump counts."),
    f("intervalSec", "Check every", 1.0, 30.0, 1.0, "s", TIMING, Some(3.0), "How often it reads the temperatures and sets the fans. Less = quicker to react."),
    f("cpuTargetC", "CPU target", 40.0, 100.0, 1.0, "°C", TARGET, Some(75.0), "The fan speeds up while the CPU is over this."),
    f("gpuTargetC", "GPU target", 40.0, 100.0, 1.0, "°C", TARGET, Some(70.0), "The fan speeds up while the graphics card is over this."),
    f("targetMarginC", "Hold band under target", 0.0, 20.0, 0.5, "°C", TARGET, Some(3.0), "It holds its speed this far under the target. Goes up and down all the time: raise it."),
    f("targetGainRpmPerC", "Step up per °C over", 0.0, 2000.0, 10.0, "rpm/°C", TARGET, Some(100.0), "How much faster per degree over the target. Gets too hot under work: raise it."),
    f("targetMaxStepRpm", "Largest step up", 100.0, 3000.0, 100.0, "rpm", TARGET, Some(400.0), "The most it speeds up at a time."),
    f("targetDownStepRpm", "Step down", 100.0, 3000.0, 100.0, "rpm", TARGET, Some(200.0), "How much it slows each time. Stays loud long after work: raise it."),
    f("targetDownEverySec", "Step down at most every", 3.0, 120.0, 1.0, "s", TARGET, Some(15.0), "How often it slows. You hear the steps: raise it."),
    f("roomTempC", "Room temp", 10.0, 40.0, 1.0, "°C", "ambientEnabled", Some(24.0), "The temperature your air conditioner holds."),
    f("ambientBaseC", "Base", 15.0, 40.0, 1.0, "°C", "ambientEnabled", Some(25.0), "A room warmer than this raises the slowest speed."),
    f("ambientRpmPerC", "Per °C", 0.0, 500.0, 10.0, "rpm", "ambientEnabled", Some(100.0), "How much faster per degree over that. Too loud when idle: lower it."),
    f("ambientEverySec", "Ask every", 60.0, 3600.0, 60.0, "s", "ambientEnabled", Some(900.0), "How often it asks for the weather."),
    f("verifyEveryLoops", "Set again every", 1.0, 50.0, 1.0, "checks", BACKEND, Some(5.0), "Another program keeps taking the fans: lower it."),
    f("cpuWatch.tempC", "Log from", 50.0, 100.0, 1.0, "°C", WATCH, None, "At this CPU temperature it writes down the busiest programs (About shows them)."),
    f("cpuWatch.loadPct", "Log from load", 10.0, 100.0, 1.0, "%", WATCH, None, "The same at this CPU load."),
    f("cpuWatch.top", "How many programs", 1.0, 20.0, 1.0, "", WATCH, None, ""),
    f("cpuWatch.cooldownSec", "Wait between entries", 10.0, 600.0, 10.0, "s", WATCH, None, ""),
    f("tempWarmC", "Warm from", 30.0, 110.0, 1.0, "°C", COLOURS, Some(60.0), ""),
    f("tempHotC", "Hot from", 30.0, 110.0, 1.0, "°C", COLOURS, Some(75.0), ""),
    f("hwinfoRestartHours", "Restart HWiNFO after", 1.0, 11.0, 1.0, "h", LEGACY, None, ""),
];
pub const SWITCHES: [(&str, &str, &str); 3] = [
    ("boostEnabled", "Rise boost", "When the hottest temp jumps by the rise or more since the last poll, adds the boost on top of the curve for the hold time, so a sudden load gets air before the average catches up."),
    ("rampDownEnabled", "Slow ramp-down", "On the way down the fan drops at most the step every so many seconds; going up stays immediate. Avoids the fan pumping up and down."),
    ("ambientEnabled", "Room-temp floor", "Raises the minimum fan by the rpm per degree the room temp (est.) is above the base. The estimate comes from the outdoor temp for the location (Open-Meteo) once one is set. No location = your room temp alone. Off = nothing is fetched."),
];
pub fn at<'a>(j: &'a J, key: &str) -> &'a J {
    key.split('.').fold(j, |j, k| j.get(k))
}
pub fn field_value(c: &J, f: &Field) -> Option<f64> {
    at(c, f.key).dbl().filter(|_| !at(c, f.key).is_null()).or(f.def)
}
fn field_error(f: &Field, v: f64) -> Option<String> {
    let n = |v: f64| if f.unit.is_empty() { net::g(v) } else { format!("{} {}", net::g(v), f.unit) };
    if v < f.min || v > f.max {
        return Some(format!("{}: {} is outside {} to {}", f.label, net::g(v), net::g(f.min), net::g(f.max)));
    }
    if f.unit == "rpm" && f.step == 100.0 && v % 100.0 != 0.0 {
        return Some(format!("{}: {} is not in steps of 100", f.label, n(v)));
    }
    None
}
pub fn curve_of(c: &J) -> Curve {
    c.get("curve").items().iter().filter_map(|p| Some((p.arr().first()?.dbl()?, p.arr().get(1)?.dbl()?))).collect()
}
/// a profile's own curve of the laptop fan set to `v`; None = the file has no such profile any more
pub fn lap_curve_edit(j: &J, name: &str, v: &Curve) -> Option<Edit> {
    let k = j.get("profiles").entries().iter().find(|x| x.0.trim().eq_ignore_ascii_case(name.trim()))?.0.clone();
    Some((vec!["profiles".into(), k, "laptop".into(), "curve".into()], crate::engine::curve_json(v)))
}
pub fn curve_text(c: &Curve) -> String {
    c.iter().map(|p| format!("{}:{}", net::g(p.0), net::g(p.1))).collect::<Vec<_>>().join(",")
}
pub fn parse_curve(s: &str) -> Option<Curve> {
    let v: Option<Curve> = s.split([',', ';', ' ']).filter(|x| !x.is_empty()).map(|p| p.split_once(':').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))).collect();
    v.filter(|v| !v.is_empty())
}
/// every reason a curve is not valid, with the point it is about (0 = the whole curve)
pub fn curve_errors(c: &Curve, min: f64, max: f64) -> Vec<(usize, String)> {
    let g = net::g;
    let mut e = vec![];
    if c.len() < 2 {
        e.push((0, "Curve: needs at least 2 points".to_string()));
    }
    if c.len() > 16 {
        e.push((0, "Curve: at most 16 points".into()));
    }
    for (i, p) in c.iter().enumerate() {
        let n = i + 1;
        if !(30.0..=100.0).contains(&p.0) {
            e.push((n, format!("Point {n}: {} °C is outside 30 to 100 °C", g(p.0))));
        }
        if p.1 % 100.0 != 0.0 {
            e.push((n, format!("Point {n}: {} rpm is not in steps of 100", g(p.1))));
        }
        if p.1 < min || p.1 > max {
            e.push((n, format!("Point {n}: {} rpm is outside min/max fan ({} to {} rpm)", g(p.1), g(min), g(max))));
        }
        if i > 0 {
            let q = c[i - 1];
            if p.0 <= q.0 {
                e.push((n, format!("Point {n}: temp {} °C must be above point {i} ({} °C)", g(p.0), g(q.0))));
            }
            if p.1 < q.1 {
                e.push((n, format!("Point {n}: {} rpm is below point {i} ({} rpm), the curve must not go down", g(p.1), g(q.1))));
            }
        }
    }
    e
}
/// every reason the config is not valid
pub fn validate(c: &J) -> Vec<String> {
    let mut e: Vec<String> = FIELDS.iter().filter(|f| !at(c, f.key).is_null()).filter_map(|f| match at(c, f.key).num() {
        Some(v) => field_error(f, v),
        None if at(c, f.key).dbl().is_some() => None,
        None => Some(format!("{}: not a number", f.label)),
    }).collect();
    let n = |k: &str, d: f64| c.get(k).num().unwrap_or(d);
    let (min, max) = (n("minRpm", 2000.0), n("maxRpm", 5000.0));
    if min > max {
        e.push(format!("Min fan {} rpm is above max fan {} rpm", net::g(min), net::g(max)));
    }
    e.extend(curve_errors(&curve_of(c), min, max).into_iter().map(|x| x.1));
    e.extend(header_errors(c.get("headers")));
    e.extend(limits_error(n("tempWarmC", 60.0), n("tempHotC", 75.0)));
    e
}
pub fn limits_error(warm: f64, hot: f64) -> Option<String> {
    (warm >= hot).then(|| format!("Warm from {} °C must be under hot from {} °C", net::g(warm), net::g(hot)))
}
/// a typed number: 3000, 3,000 and 3 000 (boxes that reach 1000), 63.5 and 63,5; anything else is no number
pub fn parse_number(t: &str, max: f64) -> Option<f64> {
    let s = t.trim();
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    let body = s.strip_prefix(['-', '+']).unwrap_or(s);
    let plain = |b: &str| match b.split_once('.') {
        Some((a, f)) => digits(a) && digits(f),
        None => digits(b),
    };
    if plain(body) {
        return s.parse().ok();
    }
    if let Some((a, f)) = body.split_once(',') {
        if digits(a) && f.len() == 1 && digits(f) {
            return s.replace(',', ".").parse().ok();
        }
    }
    if max >= 1000.0 {
        let g: Vec<&str> = body.split([',', ' ', '\u{a0}', '\u{202f}']).collect();
        if g.len() > 1 && (1..=3).contains(&g[0].len()) && digits(g[0]) && g[1..].iter().all(|x| x.len() == 3 && digits(x)) {
            return s.chars().filter(|c| c.is_ascii_digit() || "+-.".contains(*c)).collect::<String>().parse().ok();
        }
    }
    None
}

// ---- presets ----
pub const WORK: &str = "Work (2026-12)";
/// Quiet / Balanced / Cool: temp and the share of the way from min to max fan
pub const STARTS: [(&str, [(f64, f64); 6]); 3] = [
    ("Quiet", [(55.0, 0.0), (65.0, 0.1), (72.0, 0.25), (78.0, 0.5), (83.0, 0.75), (88.0, 1.0)]),
    ("Balanced", [(50.0, 0.0), (60.0, 0.2), (68.0, 0.4), (75.0, 0.6), (81.0, 0.85), (86.0, 1.0)]),
    ("Cool", [(45.0, 0.1), (55.0, 0.3), (62.0, 0.5), (70.0, 0.7), (76.0, 0.9), (82.0, 1.0)]),
];
pub fn start_curve(k: usize, min: f64, max: f64) -> Curve {
    STARTS[k].1.iter().map(|p| (p.0, (net::away((min + (max - min) * p.1) / 100.0) * 100.0).clamp(min, max))).collect()
}
pub fn work_edits() -> Vec<Edit> {
    let mut e = vec![edit("curve", crate::engine::curve_json(&vec![(50.0, 2600.0), (60.0, 3000.0), (68.0, 3500.0), (74.0, 4000.0), (80.0, 4600.0), (86.0, 5000.0)]))];
    for (k, v) in [("minRpm", 2600.0), ("maxRpm", 5000.0), ("fallbackRpm", 4000.0), ("avgSamples", 4.0), ("hysteresisC", 3.0), ("intervalSec", 3.0)] {
        e.push(edit(k, v));
    }
    for s in SWITCHES {
        e.push(edit(s.0, true));
        e.extend(FIELDS.iter().filter(|f| f.group == s.0).map(|f| edit(f.key, f.def.unwrap())));
    }
    e
}
fn presets_path(cfg: &Path) -> PathBuf {
    cfg.with_file_name("presets.json")
}
pub fn presets(cfg: &Path) -> Vec<(String, Curve)> {
    let j = files::read(&presets_path(cfg)).and_then(|t| J::parse(&t)).unwrap_or_default();
    let mut v: Vec<(String, Curve)> = j.get("presets").entries().iter().map(|(k, c)| (k.clone(), c.items().iter().filter_map(|p| Some((p.arr().first()?.num()?, p.arr().get(1)?.num()?))).collect())).collect();
    v.sort_by_key(|x| x.0.to_lowercase());
    v
}
pub fn write_presets(cfg: &Path, v: &[(String, Curve)]) -> Result<(), String> {
    let o = obj! { "presets" => J::Obj(v.iter().map(|(k, c)| (k.clone(), crate::engine::curve_json(c))).collect()) };
    files::write_atomic(&presets_path(cfg), &o.pretty())
}
pub fn save_preset(cfg: &Path, name: &str, c: &Curve, min: f64, max: f64) -> Vec<String> {
    let name = name.trim();
    let mut e = vec![];
    if name.is_empty() || name.chars().count() > 40 {
        e.push("Preset name: 1 to 40 characters".to_string());
    }
    if name.eq_ignore_ascii_case(WORK) {
        e.push(format!("{WORK} is built in: pick another name"));
    }
    e.extend(curve_errors(c, min, max).into_iter().map(|x| x.1));
    if e.is_empty() {
        let mut v = presets(cfg);
        v.retain(|x| !x.0.eq_ignore_ascii_case(name));
        v.push((name.into(), c.clone()));
        e.extend(write_presets(cfg, &v).err());
    }
    e
}
pub fn delete_preset(cfg: &Path, name: &str) -> bool {
    let mut v = presets(cfg);
    let n = v.len();
    v.retain(|x| !x.0.eq_ignore_ascii_case(name.trim()));
    v.len() < n && write_presets(cfg, &v).is_ok()
}

// ---- profiles ----
pub struct Entry {
    pub name: String,
    pub body: J,
    pub built_in: bool,
    pub edited: bool,
}
pub struct Profiles {
    pub list: Vec<Entry>,
    pub default: String,
    pub auto_on: bool,
    pub learning: bool,
    pub ceil_c: f64,
    pub gpu_ceil_c: f64,
}
impl Profiles {
    pub fn of(c: &J) -> Profiles {
        let pc = profile::read_cfg(c, &mut |_| {});
        let own = c.get("profiles");
        let bi = builtins();
        let mut list = vec![];
        for p in &pc.profiles {
            let o = own.entries().iter().find(|x| x.0.trim().eq_ignore_ascii_case(&p.name)).map(|x| x.1.clone());
            let b = bi.iter().find(|x| x.0 == p.name).map(|x| x.1.clone());
            list.push(Entry { name: p.name.clone(), built_in: b.is_some(), edited: b.is_some() && o.is_some(), body: o.or(b).unwrap_or(J::Obj(vec![])) });
        }
        Profiles { list, default: pc.default, auto_on: pc.auto_on, learning: pc.learning, ceil_c: pc.ceil_c, gpu_ceil_c: pc.gpu_ceil_c }
    }
    pub fn load(cfg: &Path) -> Profiles {
        Profiles::of(&files::read(cfg).and_then(|t| J::parse(&t)).unwrap_or_default())
    }
    pub fn find(&self, n: &str) -> Option<&Entry> {
        self.list.iter().find(|e| !n.trim().is_empty() && e.name.eq_ignore_ascii_case(n.trim()))
    }
    pub fn prof(&self, n: &str) -> Prof {
        let e = self.find(n);
        profile::profile(n, e.map(|e| &e.body).unwrap_or(&J::Null))
    }
    pub fn next(&self, cur: &str) -> String {
        let i = self.list.iter().position(|e| e.name.eq_ignore_ascii_case(cur)).map(|i| i + 1).unwrap_or(0);
        self.list[i % self.list.len()].name.clone()
    }
}
pub fn name_errors(n: &str, set: &Profiles, new: bool) -> Option<String> {
    let n = n.trim();
    if n.is_empty() {
        Some("a profile needs a name".into())
    } else if n.chars().count() > 32 {
        Some("a profile name is 32 characters at most".into())
    } else if !n.chars().all(|c| c.is_alphanumeric() || " -_".contains(c)) {
        Some("a profile name takes letters, digits, spaces, - and _ only".into())
    } else if n.eq_ignore_ascii_case("auto") {
        Some("Auto is the automatic switching, not a profile name".into())
    } else {
        set.find(n).filter(|_| new).map(|e| format!("there is a profile named {} already", e.name))
    }
}
pub fn profile_errors(p: &J) -> Vec<String> {
    let mut e = vec![];
    if !p.is_obj() {
        return vec!["a profile is a JSON object".into()];
    }
    let mut range = |o: &J, w: &str, rs: &[(&str, f64, f64, &str)]| {
        for (k, lo, hi, u) in rs {
            let v = o.get(k);
            match v.num() {
                None if !v.is_null() => e.push(format!("{w}{k} is not a number")),
                Some(x) if x < *lo || x > *hi => e.push(format!("{w}{k} {}{u} is outside {} to {}{u}", net::h1(x), net::h1(*lo), net::h1(*hi))),
                _ => {}
            }
        }
    };
    range(p, "", &[("cpuTargetC", 40.0, 95.0, " C"), ("gpuTargetC", 40.0, 95.0, " C"), ("boardTargetC", 30.0, 90.0, " C"), ("learnUpPct", 0.0, 50.0, "%"), ("learnDownPct", 0.0, 50.0, "%")]);
    for r in ["radiator", "case"] {
        range(p.get(r), &format!("{r} "), &[("shiftC", -20.0, 20.0, " C"), ("offsetPct", -50.0, 50.0, "%"), ("minPct", 0.0, 100.0, "%"), ("maxPct", 0.0, 100.0, "%")]);
    }
    range(p.get("laptop"), "laptop ", &[("shiftC", -20.0, 20.0, " C"), ("offsetRpm", -3000.0, 3000.0, " rpm"), ("minRpm", 500.0, 10000.0, " rpm"), ("maxRpm", 500.0, 10000.0, " rpm")]);
    if !p.get("learn").is_null() && p.get("learn").bool().is_none() {
        e.push("learn must be true or false".into());
    }
    for r in ["radiator", "case", "laptop"] {
        let o = p.get(r);
        if o.is_null() {
            continue;
        }
        if !o.is_obj() {
            e.push(format!("{r} must be a JSON object"));
            continue;
        }
        let (u, lo, hi, w) = if r == "laptop" { ("Rpm", 500.0, 10000.0, "500 to 10000 rpm") } else { ("Pct", 0.0, 100.0, "0 to 100%") };
        if let (Some(a), Some(b)) = (o.get(&format!("min{u}")).num(), o.get(&format!("max{u}")).num()) {
            if a > b {
                e.push(format!("{r} min{u} {} is above max{u} {}", net::h1(a), net::h1(b)));
            }
        }
        if !o.get("curve").is_null() && profile::pcurve(o.get("curve"), lo, hi).is_none() {
            e.push(format!("{r} curve: 2 to 16 [temp, value] points, temps 0 to 120 C rising, values {w} never falling"));
        }
    }
    let u = p.get("pump");
    if !u.is_null() {
        let x = u.get("fixedPct");
        if !u.is_obj() {
            e.push("pump must be a JSON object".into());
        } else if !x.is_null() && !x.num().is_some_and(|v| v == v.floor() && (60.0..=100.0).contains(&v)) {
            e.push("pump fixedPct must be a whole percent from 60 to 100 (a pump is never run under 60%)".into());
        }
    }
    e
}
/// "Keep CPU under": only this profile's target. A built-in with no entry of its own gets its built-in values first, so
/// nothing else about it changes
pub fn save_cpu_target(cfg: &Path, name: &str, v: f64) -> Result<bool, String> {
    let j = load(cfg)?;
    let set = Profiles::of(&j);
    let e = set.find(name).ok_or("no such profile")?;
    let key = j.get("profiles").entries().iter().find(|x| x.0.trim().eq_ignore_ascii_case(&e.name)).map(|x| x.0.clone());
    let mut b = e.body.clone();
    b.set("cpuTargetC", v.into());
    match key {
        Some(k) => save(cfg, &[(vec!["profiles".into(), k, "cpuTargetC".into()], v.into())]),
        None => save(cfg, &[(vec!["profiles".into(), e.name.clone()], b)]),
    }
}
pub fn profile_edit(j: &J, name: &str, body: J) -> Edit {
    let k = j.get("profiles").entries().iter().find(|x| x.0.trim().eq_ignore_ascii_case(name.trim())).map(|x| x.0.clone()).unwrap_or(name.trim().into());
    (vec!["profiles".into(), k], body)
}
pub fn save_profile(cfg: &Path, name: &str, body: J) -> Result<bool, String> {
    save_with(cfg, |j| Ok(vec![profile_edit(j, name, body)]))
}
pub fn remove_profile(cfg: &Path, name: &str) -> Result<bool, String> {
    // from the file as it is once the lock is held
    write(cfg, false, |j| {
        let k = j.get("profiles").entries().iter().find(|x| x.0.trim().eq_ignore_ascii_case(name.trim())).map(|x| x.0.clone()).ok_or("the config has no entry for it")?;
        let mut e = vec![(vec!["profiles".into(), k], J::Null)];
        if j.get("profile").text().eq_ignore_ascii_case(name.trim()) && !builtins().iter().any(|b| b.0.eq_ignore_ascii_case(name.trim())) {
            e.push(edit("profile", "Balanced"));
        }
        // a game rule that names it would switch to nothing
        if !builtins().iter().any(|b| b.0.eq_ignore_ascii_case(name.trim())) {
            let mut rules: Vec<J> = j.get("autoProfile").get("rules").items().into_iter().cloned().collect();
            let mut hit = false;
            for r in rules.iter_mut().filter(|r| r.get("profile").text().trim().eq_ignore_ascii_case(name.trim())) {
                r.set("profile", "Game".into());
                hit = true;
            }
            if hit {
                e.push(edit("autoProfile.rules", J::Arr(rules)));
            }
        }
        Ok(e)
    })
}

// ---- the room ----
/// (room, rise, fixed): fan-curve.ps1 Get-IndoorParams
pub fn indoor_params(c: &J) -> (f64, f64, bool) {
    let k = if c.get("roomTempC").is_null() { "indoorSetpointC" } else { "roomTempC" };
    let room = c.get(k).dbl().filter(|_| !c.get(k).is_null()).unwrap_or(24.0).clamp(10.0, 40.0);
    let rise = c.get("roomRiseC").dbl().filter(|_| !c.get("roomRiseC").is_null()).unwrap_or(4.0).clamp(0.0, 10.0);
    (room, rise, cfg_on(c.get("roomTempFixed")) || (!c.get("outdoorNudge").is_null() && c.get("outdoorNudge").dbl() == Some(0.0)))
}
pub fn indoor(p: (f64, f64, bool), out: Option<f64>) -> f64 {
    net::rd(
        match out {
            Some(o) if !p.2 => (o + p.1).min(p.0).clamp(10.0, 40.0),
            _ => p.0,
        },
        1,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tmp(t: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("afc-store-{}-{:?}", std::process::id(), std::thread::current().id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("fan-curve.json");
        std::fs::write(&p, t).unwrap();
        p
    }
    #[test]
    fn only_the_edited_bytes_change() {
        let t = "\u{feff}{\r\n    \"minRpm\":  2600,\r\n    \"x\":  [1,2 ,3],\r\n    \"profiles\":  {\"A b\": {\"cpuTargetC\": 70, \"z\": 1.50}},\r\n    \"curve\":  [[50,2600],[60,3000]]\r\n}\r\n";
        let p = tmp(t);
        assert_eq!(save(&p, &[edit("minRpm", 2600.0)]), Ok(false));
        assert!(save(&p, &[edit("minRpm", 2700.0), edit("boostRpm", 300.0)]).unwrap());
        let want = t.replace("2600,\r", "2700,\r").replace("3000]]\r\n}", "3000]],\r\n    \"boostRpm\": 300\r\n}");
        assert_eq!(std::fs::read_to_string(&p).unwrap(), want);
        assert_eq!(std::fs::read_to_string(files::with_ext(&p, ".bak")).unwrap(), t);
        save_cpu_target(&p, "a B", 72.0).unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), want.replace("\"cpuTargetC\": 70", "\"cpuTargetC\": 72"));
        // a built-in keeps its other values
        save_cpu_target(&p, "Quiet", 82.0).unwrap();
        let j = load(&p).unwrap();
        assert_eq!(j.get("profiles").get("Quiet").get("laptop").get("maxRpm").num(), Some(4200.0));
        for k in ["Quiet", "A b"] {
            remove_profile(&p, k).unwrap();
        }
        assert_eq!(load(&p).unwrap().get("profiles").entries().len(), 0);
        assert!(save(&p, &[(vec!["minRpm".into()], J::Null)]).unwrap());
        assert!(load(&p).unwrap().get("minRpm").is_null() && load(&p).unwrap().has("x"));
        let _ = std::fs::remove_dir_all(p.parent().unwrap());
    }
    #[test]
    fn the_colour_limits_stay_in_order() {
        let e = |t: &str| validate(&J::parse(t).unwrap()).iter().filter(|e| e.starts_with("Warm from")).count();
        assert_eq!([r#"{"tempWarmC":90}"#, r#"{"tempHotC":60}"#, r#"{"tempWarmC":65,"tempHotC":80}"#, "{}"].map(e), [1, 1, 0, 0]);
    }
    #[test]
    fn a_patch_is_only_what_changed() {
        let j = |t: &str| J::parse(t).unwrap();
        let r = patch(&j(r#"{"a":9,"b":{"x":1,"y":7},"n":5}"#), &j(r#"{"a":1,"b":{"x":1,"y":2},"d":1}"#), &j(r#"{"a":1,"b":{"x":3,"y":2}}"#));
        assert!(same(&r, &j(r#"{"a":9,"b":{"x":3,"y":7},"n":5}"#)), "{}", r.compact());
    }
    #[test]
    fn strict_only() {
        for b in ["{\"a\":1,}", "{'a':1}", "{\"a\":1 // x\n}", "{\"a\":1,\"A\":2}", "{\"a\":01}", "{a:1}"] {
            assert!(strict(b).is_err(), "{b}");
        }
        let p = tmp("{\"a\":1,}");
        assert!(save(&p, &[edit("a", 2.0)]).is_err());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "{\"a\":1,}");
        let _ = std::fs::remove_dir_all(p.parent().unwrap());
    }
    #[test]
    fn typed_numbers() {
        for (t, m, w) in [("3000", 5000.0, Some(3000.0)), ("3,000", 5000.0, Some(3000.0)), ("3 000", 5000.0, Some(3000.0)), ("63,5", 100.0, Some(63.5)), ("3,000", 100.0, None), ("1e4", 1e5, None), ("4.5k", 1e5, None), ("", 1.0, None), ("-2", 1.0, Some(-2.0))] {
            assert_eq!(parse_number(t, m), w, "{t}");
        }
    }
    #[test]
    fn start_curves_are_valid() {
        for k in 0..3 {
            for (a, b) in [(2600.0, 5000.0), (2000.0, 2300.0)] {
                assert!(curve_errors(&start_curve(k, a, b), a, b).is_empty());
            }
        }
    }
}
