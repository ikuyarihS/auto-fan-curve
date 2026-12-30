//! Per-header control (desktop boards): detection, the "headers" config with its checks and hot reload, one poll of
//! every header, fan-status.json, hardware.json.

use super::learn::{kind_of, Learn};
use super::*;
use crate::fanwrite;

const ROLES: [&str; 5] = ["radiator", "case", "pump", "empty", "ignore"];

#[derive(Clone, Debug, Default)]
pub struct Set {
    pub enabled: bool,
    pub source: Vec<String>,
    pub curve: Curve,
    pub min: f64,
    pub max: f64,
    pub hyst: f64,
    pub ema: f64,
    pub step: f64,
    pub pump_fixed: Option<i32>,
    pub trim: Option<f64>,
}
#[derive(Clone, Debug, Default)]
pub struct St {
    pub ema: Option<f64>,
    pub pct: Option<f64>,
    pub why: &'static str,
    /// the percent the curve would hold without the ceiling
    pub ceil_pct: Option<f64>,
}
pub struct Hdr {
    pub id: String,
    pub name: String,
    pub hw: String,
    pub fan: Option<At>,
    pub ctl: Option<At>,
    pub rpm: Option<f64>,
    pub min_rpm: Option<f64>,
    pub seen: bool,
    pub below: bool,
    pub pump: bool,
    pub pump_why: String,
    pub role: String,
    pub role_why: String,
    pub detected: (String, String),
    pub set: Set,
    pub eff: Option<Set>,
    pub written: bool,
    pub last_pct: Option<f64>,
    pub st: St,
    pub raw: Option<f64>,
    pub zero_run: i32,
    pub mode: &'static str,
    pub note: String,
    pub lr: Option<Learn>,
    /// writes that failed in a row
    fails: i32,
}
impl Hdr {
    /// a fan that runs at a speed it took from this program
    pub fn ours(&self) -> bool {
        self.written && self.last_pct.is_some() && !self.pump
    }
}
#[derive(Default)]
pub struct Temps {
    pub map: Vec<(String, f64)>,
    names: Vec<String>,
    /// what reads while the sensor a source means is lost: counts beside its last value
    other: Vec<(String, f64)>,
}
impl Temps {
    pub fn get(&self, k: &str) -> Option<f64> {
        self.map.iter().find(|x| x.0.eq_ignore_ascii_case(k)).map(|x| x.1)
    }
    fn put(&mut self, k: &str, v: f64, n: String) {
        if self.get(k).is_none() {
            self.map.push((k.into(), v));
            self.names.push(n);
        }
    }
    fn json(&self) -> Vec<J> {
        self.map.iter().zip(&self.names).map(|((k, v), n)| obj! { "key" => k, "name" => n, "value" => net::rd(*v, 1) }).collect()
    }
}

/// percent on a curve at t: linear between points, flat past the ends
pub fn on_curve(p: &Curve, t: f64) -> f64 {
    let Some(first) = p.first() else { return 100.0 };
    if t <= first.0 {
        return first.1;
    }
    let last = p[p.len() - 1];
    if t >= last.0 {
        return last.1;
    }
    for w in p.windows(2) {
        let (a, b) = (w[0], w[1]);
        if t >= a.0 && t <= b.0 {
            return if b.0 <= a.0 { b.1 } else { a.1 + (b.1 - a.1) * (t - a.0) / (b.0 - a.0) };
        }
    }
    last.1
}
fn held_in(s: &Set, v: f64) -> f64 {
    net::away(v.min(s.max).max(s.min))
}
/// one poll of one header: smoothing, the curve, hysteresis and at most `step` percent on the way down, up at once
pub fn step_pct(st: &mut St, raw: Option<f64>, s: &Set) -> f64 {
    let Some(raw) = raw else {
        let p = net::rint(s.max);
        st.pct = Some(p);
        return p;
    };
    let ema = st.ema.map(|e| e + s.ema * (raw - e)).unwrap_or(raw);
    st.ema = Some(ema);
    let up = on_curve(&s.curve, ema);
    let down = on_curve(&s.curve, ema + s.hyst);
    let (new, why) = match st.pct {
        Some(p) if up < p => {
            if down < p {
                if p - s.step > down {
                    (p - s.step, "easing")
                } else {
                    (down, "down")
                }
            } else {
                (p, "hold")
            }
        }
        _ => (up, "up"),
    };
    st.why = why;
    let p = held_in(s, new);
    st.pct = Some(p);
    p
}
fn default_set(role: &str) -> Set {
    let (source, curve): (Vec<&str>, Curve) = if role == "radiator" {
        (vec!["cpu"], vec![(40.0, 35.0), (70.0, 40.0), (78.0, 55.0), (85.0, 70.0), (90.0, 100.0)])
    } else {
        (vec!["gpu", "board"], vec![(35.0, 35.0), (55.0, 40.0), (65.0, 70.0), (75.0, 100.0)])
    };
    Set { enabled: true, source: source.iter().map(|s| s.to_string()).collect(), curve, min: 35.0, max: 100.0, hyst: 3.0, ema: 0.3, step: 2.0, pump_fixed: None, trim: None }
}
fn hnum(e: &J, k: &str, def: f64, lo: f64, hi: f64) -> f64 {
    let v = e.get(k);
    let v = if v.is_null() { def } else { v.dbl().unwrap_or(def) };
    v.min(hi).max(lo)
}
/// a header entry of the config, normalized
fn settings(e: Option<&J>, role: &str) -> Set {
    let d = default_set(role);
    let mut o = d.clone();
    let none = J::Null;
    let e = e.unwrap_or(&none);
    if !e.get("enabled").is_null() {
        o.enabled = profile::is_true(e.get("enabled"));
    }
    if e.get("source").truthy() {
        o.source = e.get("source").items().iter().map(|s| s.text().trim().to_lowercase()).filter(|s| !s.is_empty()).collect();
    }
    let mut pts: Curve = vec![];
    for p in e.get("curve").items() {
        if let [a, b, ..] = p.arr() {
            if let (Some(a), Some(b)) = (a.dbl(), b.dbl()) {
                pts.push((a, b.clamp(0.0, 100.0)));
            }
        }
    }
    pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut dd: Curve = vec![];
    for q in pts {
        match dd.iter_mut().find(|x| x.0 == q.0) {
            Some(x) => x.1 = x.1.max(q.1),
            None => dd.push(q),
        }
    }
    if !dd.is_empty() {
        o.curve = dd;
    }
    o.min = hnum(e, "minPct", d.min, 0.0, 100.0);
    o.max = hnum(e, "maxPct", 100.0, 0.0, 100.0).max(o.min);
    o.hyst = hnum(e, "hysteresisC", d.hyst, 0.0, 20.0);
    o.ema = hnum(e, "emaAlpha", d.ema, 0.05, 1.0);
    o.step = hnum(e, "stepDownPct", d.step, 0.5, 100.0);
    if o.source.is_empty() {
        o.source = vec!["cpu".into(), "gpu".into()];
    }
    o.pump_fixed = e.get("pumpFixedPct").num().filter(|v| *v == v.floor() && (60.0..=100.0).contains(v)).map(|v| v as i32);
    o
}
fn entry_name(e: &J) -> String {
    let m = e.get("match").text();
    if m.is_empty() {
        e.get("name").text()
    } else {
        m
    }
}
fn entry_role(e: &J) -> String {
    e.get("role").text().trim().to_lowercase()
}
fn matches(h: &Hdr, e: &J) -> bool {
    let m = entry_name(e);
    !m.is_empty() && (m.eq_ignore_ascii_case(&h.name) || m.eq_ignore_ascii_case(&h.id))
}
/// every reason a "headers" array is not valid; empty = valid (the app checks the same rules)
pub fn header_errors(list: &J) -> Vec<String> {
    let mut e = vec![];
    let int = |v: f64| v == v.floor();
    for h in list.items() {
        if !h.is_obj() {
            e.push("a header is not a JSON object".to_string());
            continue;
        }
        let n = entry_name(h);
        if n.is_empty() {
            e.push("a header needs \"match\" (its name, e.g. CPU Optional Fan)".into());
        }
        let who = if n.is_empty() { String::new() } else { format!("{n}: ") };
        for k in ["match", "name", "role"] {
            if !h.get(k).is_null() && h.get(k).str().is_none() {
                e.push(format!("{who}{k} must be a string"));
            }
        }
        if !h.get("enabled").is_null() && h.get("enabled").bool().is_none() {
            e.push(format!("{who}enabled must be true or false"));
        }
        let s = h.get("source");
        if !(s.is_null() || s.str().is_some() || (s.is_arr() && s.arr().iter().all(|x| x.str().is_some()))) {
            e.push(format!("{who}source must be a temp key or a list of temp keys"));
        }
        let role = h.get("role").str().map(|r| r.trim().to_lowercase()).unwrap_or_default();
        if !role.is_empty() && !ROLES.contains(&role.as_str()) {
            e.push(format!("{who}role {role} is not one of {}", ROLES.join(", ")));
        }
        let f = h.get("pumpFixedPct");
        if !f.is_null() {
            match f.num() {
                Some(v) if int(v) => {
                    if !(60.0..=100.0).contains(&v) {
                        e.push(format!("{who}pumpFixedPct {}% is outside 60 to 100% (a pump is never run under 60%)", f.text()));
                    }
                }
                _ => e.push(format!("{who}pumpFixedPct must be a whole percent from 60 to 100")),
            }
            if role != "pump" {
                e.push(format!("{who}pumpFixedPct is for a pump only (role pump)"));
            }
        }
        if ["pump", "empty", "ignore"].contains(&role.as_str()) {
            continue;
        }
        let c = h.get("curve");
        if !c.is_null() {
            if !c.is_arr() {
                e.push(format!("{who}the curve must be a list of [temp, percent] points"));
            }
            if c.arr().len() < 2 {
                e.push(format!("{who}the curve needs at least 2 points"));
            }
            let mut prev: Option<(f64, f64)> = None;
            for (i, p) in c.arr().iter().enumerate() {
                let i = i + 1;
                let (Some(t), Some(v), 2) = (p.arr().first().and_then(J::num), p.arr().get(1).and_then(J::num), p.arr().len()) else {
                    e.push(format!("{who}point {i} is not [temp, percent] (two numbers)"));
                    prev = None;
                    continue;
                };
                if !(0.0..=120.0).contains(&t) {
                    e.push(format!("{who}point {i}: {} C is outside 0 to 120 C", net::g(t)));
                }
                if !(0.0..=100.0).contains(&v) {
                    e.push(format!("{who}point {i}: {}% is outside 0 to 100%", net::g(v)));
                }
                if let Some(q) = prev {
                    if t <= q.0 {
                        e.push(format!("{who}point {i}: {} C must be above point {} ({} C)", net::g(t), i - 1, net::g(q.0)));
                    }
                    if v < q.1 {
                        e.push(format!("{who}point {i}: {}% is below point {} ({}%), the curve must not go down", net::g(v), i - 1, net::g(q.1)));
                    }
                }
                prev = Some((t, v));
            }
        }
        for (k, lo, hi, n, u) in [("minPct", 0.0, 100.0, "min", "%"), ("maxPct", 0.0, 100.0, "max", "%"), ("emaAlpha", 0.05, 1.0, "smoothing", ""), ("hysteresisC", 0.0, 20.0, "hysteresis", " C"), ("stepDownPct", 0.5, 100.0, "step down", "%")] {
            let v = h.get(k);
            if v.is_null() {
                continue;
            }
            match v.num() {
                None => e.push(format!("{who}{k} is not a number")),
                Some(x) if x < lo || x > hi => e.push(format!("{who}{n} {}{u} is outside {} to {}{u}", v.text(), net::g(lo), net::g(hi))),
                _ => {}
            }
        }
        if let (Some(a), Some(b)) = (h.get("minPct").num(), h.get("maxPct").num()) {
            if a > b {
                e.push(format!("{who}min {}% is above max {}%", h.get("minPct").text(), h.get("maxPct").text()));
            }
        }
    }
    e
}

/// why the percent set is not the curve's at the source temp now: (curvePct, held, heldWhy)
fn held(st: &St, raw: Option<f64>, s: &Set, pct: Option<f64>, ceil_why: &str) -> (Option<f64>, &'static str, String) {
    let Some(p) = pct else { return (None, "", String::new()) };
    let Some(raw) = raw else { return (None, "no-temp", format!("no source temp: run at max {p}%")) };
    let at = |t: f64| held_in(s, on_curve(&s.curve, t));
    let c = at(raw);
    if p == c {
        return (Some(c), "", String::new());
    }
    let at_ema = st.ema.map(at).unwrap_or(c);
    let (k, w) = match st.why {
        "ceiling" => ("ceiling", format!("hard ceiling ({ceil_why}): run at {p}%, curve says {c}%")),
        "pinned" => ("pinned", format!("pinned at {p}% in the app, curve says {c}%")),
        "stalled" => ("stalled", format!("stalled at 0 rpm: run at max {p}%, curve says {c}%")),
        w if p < c || p == at_ema || !["easing", "hold", "down"].contains(&w) => (
            "smoothing",
            format!("{} {p}%: follows the smoothed temp {} °C, curve says {c}% at {} °C", if p < c { "catching up at" } else { "easing down at" }, st.ema.map(net::f1).unwrap_or("-".into()), net::f1(raw)),
        ),
        "easing" => ("easing", format!("easing down at {p}%: {}% a poll at most, curve says {c}%", net::h1(s.step))),
        _ => ("hysteresis", format!("held at {p}%: hysteresis, curve says {c}% (on the way down the curve is read {} °C higher)", net::h1(s.hyst))),
    };
    (Some(c), k, w)
}
/// a pump by its rpm: fast while every other spinning header is slow
fn pump_signature(rpm: f64, others: &[f64], pump_min: f64, fan_max: f64) -> bool {
    rpm >= pump_min && others.iter().filter(|o| **o > 0.0).all(|o| *o <= fan_max)
}
fn others(all: &[f64], i: usize) -> Vec<f64> {
    all.iter().enumerate().filter(|x| x.0 != i).map(|x| *x.1).collect()
}

impl Engine {
    pub fn set_limits(&mut self, c: &J, tighten: bool, quiet: bool) {
        let mut pm = hnum(c, "pumpRpmMin", 2500.0, 500.0, 10000.0);
        let mut fm = hnum(c, "fanRpmMax", 1800.0, 300.0, 10000.0);
        if tighten {
            let (p0, f0) = (self.pump_rpm_min, self.fan_rpm_max);
            let mut say = vec![];
            if pm > p0 {
                say.push(("pumpRpmMin", pm, p0));
                pm = p0;
            }
            if fm < f0 {
                say.push(("fanRpmMax", fm, f0));
                fm = f0;
            }
            for (k, v, o) in say.iter().filter(|_| !quiet) {
                self.log(&format!("config: {k} {} is looser than {}: kept at {} until the next start (protection only tightens in a run)", net::g(*v), net::g(*o), net::g(*o)));
            }
        }
        self.pump_rpm_min = pm;
        self.fan_rpm_max = fm;
    }
    /// names an earlier run or the config calls a pump; "*" when the record cannot be read (nothing is written then)
    pub fn known_pumps(&mut self) -> Vec<String> {
        let mut n = vec![];
        if self.hw_path.exists() {
            match files::read(&self.hw_path).and_then(|t| J::parse(&t)) {
                Ok(p) => n.extend(p.get("headers").items().iter().filter(|h| h.get("role").text().eq_ignore_ascii_case("pump")).map(|h| h.get("name").text())),
                Err(e) => {
                    if !self.hw_bad {
                        self.log(&format!("hardware.json: unreadable ({e}): every header read-only, file left as is"));
                    }
                    self.hw_bad = true;
                    n.push("*".into());
                }
            }
        }
        n.extend(self.cfg.get("headers").items().iter().filter(|h| entry_role(h) == "pump").map(|h| entry_name(h)));
        n.retain(|x| !x.is_empty());
        n
    }
    fn known_empty(&mut self) -> Vec<String> {
        if !self.hw_path.exists() {
            return vec![];
        }
        match files::read(&self.hw_path).and_then(|t| J::parse(&t)) {
            Ok(p) => p.get("headers").items().iter().filter(|h| h.get("role").text().eq_ignore_ascii_case("empty")).map(|h| h.get("name").text()).collect(),
            Err(_) => {
                self.hw_bad = true;
                vec!["*".into()]
            }
        }
    }
    /// what `fanwrite` checks every write against
    pub fn rules(&self) -> fanwrite::Rules {
        let mut pumps = self.pump_names.clone();
        pumps.extend(self.hdrs.iter().filter(|h| h.pump).map(|h| h.id.clone()));
        if self.hw_bad {
            pumps.push("*".into());
        }
        fanwrite::Rules { allow: self.allow.clone(), pumps }
    }
    /// the board fan controls the single-curve lhm path may write
    pub fn legacy_controls(&mut self) -> Vec<At> {
        self.pump_names = self.known_pumps();
        let empty = if self.opt.calibrate { self.known_empty() } else { vec![] };
        let r = self.rules();
        let Some(m) = self.machine.as_deref() else { return vec![] };
        let mut v = vec![];
        for (i, n) in m.nodes().iter().enumerate() {
            for (j, s) in n.sensors.iter().enumerate() {
                if s.kind == Kind::Control && fanwrite::allowed(m, (i, j), &r, None).is_ok() && !empty.iter().any(|e| e == "*" || e.eq_ignore_ascii_case(&s.name)) {
                    v.push((i, j));
                }
            }
        }
        v
    }
    /// why per-header control stays off here; "" = it may run
    fn header_skip(&self) -> String {
        if self.cfg.get("perHeader").bool() == Some(true) {
            return String::new();
        }
        let rc = self.cfg.get("razerCli");
        if !rc.is_null() && rc.str() != Some("") {
            return "razerCli in the config".into();
        }
        let p = self.cfg.get("pid");
        if match p {
            J::Arr(v) => !v.is_empty(),
            p => p.truthy(),
        } {
            return "a Razer pid in the config".into();
        }
        let b = match std::env::var("FANCURVE_TEST_BATTERY").as_deref() {
            Ok("1") => Some(true),
            Ok("0") => Some(false),
            _ => win::battery(),
        };
        match b {
            None => "the battery check failed, taken as a laptop".into(),
            Some(true) => "a battery, Win32_Battery".into(),
            Some(false) => String::new(),
        }
    }
    pub fn init_headers(&mut self) {
        if self.fan == "razer" || self.backend_pref == "razer" {
            self.log("headers: off on the razer backend (laptop fans: one curve, as in v1.0)");
            return;
        }
        if !self.razer.watch.is_empty() {
            self.log("headers: off on a Razer laptop (its fans are only watched)");
            return;
        }
        if self.fan == "thinkpad" || self.backend_pref == "thinkpad" {
            self.log("headers: off on the thinkpad backend (a laptop fan: one curve)");
            return;
        }
        let skip = self.header_skip();
        if !skip.is_empty() {
            self.log(&format!("headers: off on a laptop ({skip}): one curve, as in v1.0; \"perHeader\": true in fan-curve.json turns per-header control on"));
            return;
        }
        if let Some(s) = &self.sim_hdr {
            self.machine = Some(Box::new(hw::SimMachine::new(s)));
        }
        let mut raw: Vec<(String, String, String, Option<At>, Option<At>)> = vec![];
        self.board_nodes.clear();
        if let Some(m) = self.machine.as_deref_mut().filter(|_| self.sim_hdr.is_some() || ["lhm", "none"].contains(&self.fan)) {
            for i in 0..m.nodes().len() {
                if !m.nodes()[i].ty.board() {
                    continue;
                }
                m.update(i);
                win::beat();
                let n = &m.nodes()[i];
                let of = |k: Kind| n.sensors.iter().enumerate().filter(move |s| s.1.kind == k);
                let mut used: Vec<usize> = vec![];
                let before = raw.len();
                for (j, f) in of(Kind::Fan) {
                    let c = of(Kind::Control).find(|c| c.1.name.eq_ignore_ascii_case(&f.name)).or_else(|| of(Kind::Control).find(|c| c.1.index == f.index && !used.contains(&c.0))).map(|c| c.0);
                    used.extend(c);
                    raw.push((format!("{}/{}", n.name, f.name), f.name.clone(), n.name.clone(), Some((i, j)), c.map(|c| (i, c))));
                }
                for (j, c) in of(Kind::Control).filter(|c| !used.contains(&c.0)) {
                    raw.push((format!("{}/{}", n.name, c.name), c.name.clone(), n.name.clone(), None, Some((i, j))));
                }
                if raw.len() > before || of(Kind::Temperature).next().is_some() {
                    self.board_nodes.push(i);
                }
            }
        }
        if raw.is_empty() {
            return;
        }
        let known = self.known_pumps();
        self.pump_names = known.clone();
        let star = known.iter().any(|k| k == "*");
        for (id, name, hw, fan, ctl) in raw {
            let k = known.iter().any(|k| k.eq_ignore_ascii_case(&name) || k.eq_ignore_ascii_case(&id));
            self.hdrs.push(Hdr {
                pump: star || k,
                pump_why: if star { "hardware.json unreadable: read-only".into() } else if k { "config or earlier detection".into() } else { String::new() },
                id,
                name,
                hw,
                fan,
                ctl,
                rpm: None,
                min_rpm: None,
                seen: false,
                below: false,
                role: String::new(),
                role_why: String::new(),
                detected: Default::default(),
                set: Set::default(),
                eff: None,
                written: false,
                last_pct: None,
                st: St::default(),
                raw: None,
                zero_run: 0,
                mode: "",
                note: String::new(),
                lr: None,
                fails: 0,
            });
        }
        self.update_rpm();
        let all: Vec<f64> = self.hdrs.iter().map(|h| h.rpm.unwrap_or(0.0)).collect();
        let (pm, fm) = (self.pump_rpm_min, self.fan_rpm_max);
        for (i, h) in self.hdrs.iter_mut().enumerate() {
            let r = all[i];
            let d = if fanwrite::pump_name(&h.name) {
                ("pump", "name".to_string())
            } else if pump_signature(r, &others(&all, i), pm, fm) {
                ("pump", format!("rpm signature ({} rpm, other fans {} rpm or less)", net::n(r, 0), net::n(fm, 0)))
            } else if r <= 0.0 {
                ("empty", "0 rpm".into())
            } else if h.name.to_lowercase().contains("cpu") {
                ("radiator", "CPU header".into())
            } else {
                ("case", "system header".into())
            };
            let mut d = (d.0.to_string(), d.1);
            if h.pump {
                d = ("pump".into(), h.pump_why.clone());
            } else if d.0 == "pump" {
                h.pump = true;
                h.pump_why = d.1.clone();
            }
            h.detected = d;
        }
        self.write_hardware();
        if self.cfg.get("headers").is_null() {
            self.generate_headers();
        }
        self.per_header = true;
        self.read_header_config();
        let l = self.hdrs.iter().map(|h| format!("{}={} ({}, {} rpm)", h.name, h.role, h.role_why, h.rpm.map(|r| net::rint(r).to_string()).unwrap_or("-".into()))).collect::<Vec<_>>().join("; ");
        self.log(&format!("headers: {} detected: {l}", self.hdrs.len()));
    }
    fn update_rpm(&mut self) {
        if let Some(m) = self.machine.as_deref_mut() {
            m.set_poll(self.sim_hdr_idx);
            let nodes: Vec<usize> = if self.sim_hdr.is_some() { vec![0] } else { self.board_nodes.clone() };
            for i in nodes {
                m.update(i);
                win::beat();
            }
            for h in &mut self.hdrs {
                h.rpm = h.fan.and_then(|a| m.nodes()[a.0].sensors[a.1].value);
            }
        }
        for h in &mut self.hdrs {
            if let Some(r) = h.rpm.filter(|r| *r > 0.0) {
                h.seen = true;
                h.min_rpm = Some(h.min_rpm.map(|m| m.min(r)).unwrap_or(r));
            }
            h.below = h.min_rpm.is_some_and(|m| m < self.pump_rpm_min);
        }
    }
    fn write_hardware(&mut self) {
        if (self.sim && !self.opt.has_config) || self.hw_bad {
            return; // never overwrite a safety record that could not be read
        }
        let tm = self.temp_map(None, None);
        let hs: Vec<J> = self
            .hdrs
            .iter()
            .map(|h| {
                let latched = h.pump && h.detected.0 != "pump";
                obj! { "id" => &h.id, "name" => &h.name, "hw" => &h.hw, "rpm" => h.rpm.map(net::rint), "hasControl" => h.ctl.is_some(),
                "role" => if h.pump { "pump" } else { &h.detected.0 }, "why" => if latched { &h.pump_why } else { &h.detected.1 } }
            })
            .collect();
        let o = obj! { "generated" => self.now().iso(),
            "note" => "written by fan-curve on start: what it detected; edit fan-curve.json \"headers\", not this file. One exception: a header with role pump here stays read-only on every start whatever the config says; to release one wrongly taken for a pump, stop the fan task and delete its entry here",
            "pumpRpmMin" => self.pump_rpm_min, "fanRpmMax" => self.fan_rpm_max, "headers" => hs, "temps" => tm.json() };
        if let Err(e) = files::write_atomic(&self.hw_path, &o.pretty()) {
            self.log(&format!("hardware.json: write failed: {e}"));
        }
    }
    fn generate_headers(&mut self) {
        let gen: Vec<J> = self
            .hdrs
            .iter()
            .map(|h| {
                let r = h.detected.0.as_str();
                let mut e = obj! { "match" => &h.name, "role" => r, "enabled" => r == "radiator" || r == "case" };
                if r != "pump" {
                    let d = default_set(r);
                    for (k, v) in [
                        ("source", J::Arr(d.source.iter().map(J::from).collect())),
                        ("curve", curve_json(&d.curve)),
                        ("minPct", d.min.into()),
                        ("maxPct", d.max.into()),
                        ("hysteresisC", d.hyst.into()),
                        ("emaAlpha", d.ema.into()),
                        ("stepDownPct", d.step.into()),
                    ] {
                        e.set(k, v);
                    }
                }
                e
            })
            .collect();
        let n = gen.len();
        self.cfg.set("headers", J::Arr(gen.clone()));
        if (self.sim && !self.opt.has_config) || (self.dry && !self.sim) || !self.cfg_path.exists() {
            self.log("headers: generated in memory (config not written)");
            return;
        }
        let cp = self.cfg_path.clone();
        let r = files::lock_config(&cp, win::beat).and_then(|_l| {
            let mut raw = J::parse(&files::read(&cp)?)?;
            if !raw.get("headers").is_null() || !raw.is_obj() {
                return Ok(false);
            }
            std::fs::copy(&cp, files::with_ext(&cp, ".bak")).map_err(|e| e.to_string())?;
            raw.set("headers", J::Arr(gen));
            files::write_atomic(&cp, &raw.pretty()).map(|_| true)
        });
        match r {
            Ok(true) => self.log(&format!("headers: none in the config, wrote {n} generated header(s) to {} (old file kept as fan-curve.json.bak)", cp.display())),
            Ok(false) => {}
            Err(e) => self.log(&format!("headers: config write failed: {e}")),
        }
        self.hdr_time = files::mtime(&cp).unwrap_or(self.hdr_time);
    }
    /// hot reload, all or nothing; a refused file is read again every poll and still applies what tightens protection
    fn update_header_config(&mut self) {
        if self.sim && !self.opt.has_config {
            return;
        }
        let Some(t) = files::mtime(&self.cfg_path) else { return };
        if t == self.hdr_time {
            return;
        }
        let cp = self.cfg_path.clone();
        let raw = files::lock_config(&cp, win::beat).and_then(|_l| files::read(&cp)).and_then(|t| J::parse(&t));
        let (raw, why) = match raw {
            Err(e) => (J::Null, e),
            Ok(r) if !r.is_obj() => (J::Null, "the config is not a JSON object".into()),
            Ok(r) => {
                let e = header_errors(r.get("headers"));
                let w = if e.is_empty() { String::new() } else { format!("headers not valid: {}", e.join("; ")) };
                (r, w)
            }
        };
        if !why.is_empty() {
            if why != self.hdr_bad {
                self.log(&format!("config: reload refused, the last good headers keep running (read again each poll until fixed): {why}"));
            }
            self.hdr_bad = why;
            if raw.is_obj() {
                self.tighten(&raw);
            }
            return;
        }
        self.hdr_bad.clear();
        self.hdr_time = t;
        self.hdr_sig.clear();
        for k in ["headers", "pumpRpmMin", "fanRpmMax"] {
            self.cfg.set(k, raw.get(k).clone());
        }
        let c = self.cfg.clone();
        self.set_limits(&c, true, false);
        self.read_header_config();
        let l = self.hdrs.iter().map(|h| format!("{}={}{}", h.name, h.role, if h.set.enabled { "" } else { " off" })).collect::<Vec<_>>().join("; ");
        self.log(&format!("config: headers reloaded: {l}"));
    }
    fn tighten(&mut self, raw: &J) {
        self.set_limits(raw, true, true);
        let mut new_pump = false;
        let mut did = vec![];
        for h in &mut self.hdrs {
            let ms: Vec<&J> = raw.get("headers").items().into_iter().filter(|e| e.is_obj() && matches(h, e)).collect();
            if ms.is_empty() {
                continue;
            }
            let roles: Vec<String> = ms.iter().map(|e| entry_role(e)).collect();
            if roles.iter().any(|r| r == "pump") {
                if !h.pump {
                    h.pump = true;
                    h.pump_why = "config".into();
                    new_pump = true;
                }
                h.role = "pump".into();
                h.role_why = h.pump_why.clone();
                did.push(format!("{}=pump", h.name));
                continue;
            }
            if h.pump {
                continue;
            }
            if let Some(r) = roles.iter().find(|r| *r == "empty" || *r == "ignore") {
                h.role = r.clone();
                h.role_why = "config".into();
                did.push(format!("{}={r}", h.name));
            }
            if ms.iter().any(|e| !e.get("enabled").is_null() && e.get("enabled").bool() != Some(true)) {
                h.set.enabled = false;
                did.push(format!("{} off", h.name));
            }
        }
        if new_pump {
            self.write_hardware();
        }
        let sig = format!("{}|{}|{}", did.join("; "), self.pump_rpm_min, self.fan_rpm_max);
        if sig != self.hdr_sig {
            self.hdr_sig = sig;
            if !did.is_empty() {
                self.log(&format!("config: from the refused file, applied only what tightens protection: {}", did.join("; ")));
            }
        }
    }
    fn read_header_config(&mut self) {
        let mut list: Vec<J> = self.cfg.get("headers").items().into_iter().cloned().collect();
        let errs = header_errors(self.cfg.get("headers"));
        if !errs.is_empty() {
            self.log(&format!("config: headers not valid, the entries named run the default curves until fixed: {}", errs.join("; ")));
            list = list
                .into_iter()
                .filter(J::is_obj)
                .map(|e| {
                    if header_errors(&J::Arr(vec![e.clone()])).is_empty() {
                        return e;
                    }
                    let mut x = obj! { "match" => entry_name(&e) };
                    let r = entry_role(&e);
                    if ROLES.contains(&r.as_str()) {
                        x.set("role", r.into());
                    }
                    if !e.get("enabled").is_null() {
                        x.set("enabled", (e.get("enabled").bool() == Some(true)).into());
                    }
                    x
                })
                .collect();
        }
        let mut new_pump = false;
        for h in &mut self.hdrs {
            let e = list.iter().find(|e| matches(h, e));
            let (mut role, mut why) = h.detected.clone();
            if let Some(r) = e.map(entry_role).filter(|r| ROLES.contains(&r.as_str())) {
                role = r;
                why = "config".into();
            }
            if list.iter().any(|e| e.is_obj() && matches(h, e) && entry_role(e) == "pump") {
                role = "pump".into();
            }
            if role == "pump" && !h.pump {
                h.pump = true;
                h.pump_why = "config".into();
                new_pump = true;
            }
            if h.pump {
                role = "pump".into();
                why = h.pump_why.clone();
            }
            h.set = settings(e, &role);
            h.role = role;
            h.role_why = why;
        }
        self.hdr_time = files::mtime(&self.cfg_path).unwrap_or(self.hdr_time);
        if new_pump {
            self.write_hardware();
        }
    }
    /// a write that is only logged
    fn dry_write(&self) -> bool {
        self.dry && self.sim_hdr.as_ref().is_none_or(|s| s.get("dryRun").bool() == Some(true))
    }
    fn set_header(&mut self, i: usize, p: f64) -> Result<(), String> {
        if self.dry_write() {
            self.log(&format!("dry-run: would set {} {p}%", self.hdrs[i].name));
            return Ok(());
        }
        let r = self.rules();
        let h = &self.hdrs[i];
        let fx = if h.pump { Some(p as i32) } else { None };
        let at = h.ctl.ok_or("no fan control on this header")?;
        let m = self.machine.as_deref_mut().ok_or("no hardware")?;
        // marked first: a write that fails half way still gets handed back
        let was = std::mem::replace(&mut self.hdrs[i].written, true);
        match fanwrite::set(m, at, p, &r, fx, &mut self.defaults) {
            Ok(t) => {
                self.hdrs[i].written = was;
                if let Some(t) = t {
                    self.log(&t);
                }
                Ok(())
            }
            Err(e) => Err(format!("{}: {e}", self.hdrs[i].name)),
        }
    }
    /// a header that did not take a write: tried again at every poll, handed back to the board from the third time on; the
    /// other headers go on at their own speed, 100% under the ceiling included
    fn write_failed(&mut self, i: usize, e: String) {
        self.log(&format!("headers: error: {e}"));
        self.hdrs[i].fails += 1;
        self.hdrs[i].mode = "default";
        self.hdrs[i].note = format!("write failed: {e}");
        if self.hdrs[i].fails >= 3 {
            self.restore_header(i);
            if self.hdrs[i].fails == 3 {
                let l = format!("headers: {}: 3 errors in a row, back to the board default (tried again at every poll)", self.hdrs[i].name);
                self.log(&l);
            }
        }
    }
    fn restore_header(&mut self, i: usize) {
        if !self.hdrs[i].written {
            return;
        }
        self.hdrs[i].written = false;
        let name = self.hdrs[i].name.clone();
        if self.dry_write() {
            self.log(&format!("dry-run: would put {name} back to the board default"));
            return;
        }
        let (Some(at), Some(m)) = (self.hdrs[i].ctl, self.machine.as_deref_mut()) else { return };
        match fanwrite::restore(m, at, &mut self.defaults) {
            Ok(Some(t)) => self.log(&t),
            Ok(None) => {}
            Err((e, full)) => {
                self.restore_fail.push(name.clone());
                self.log(&format!("headers: {name} restore failed: {e}"));
                self.log(&format!("headers: {name} {}", if full { "set to 100% instead" } else { "could not be set to 100% either" }));
            }
        }
    }
    pub fn restore_headers(&mut self) {
        for i in 0..self.hdrs.len() {
            self.restore_header(i);
        }
    }
    pub fn restore_headers_on_exit(&mut self, via: &str) {
        self.restore_fail.clear();
        self.restore_headers();
        if self.restore_fail.is_empty() {
            self.log(&format!("exit: fan headers back to the board default ({via})"));
        } else {
            self.log(&format!("exit: fan headers partly back to the board default ({via}): {} failed: {}", self.restore_fail.len(), self.restore_fail.join(", ")));
        }
    }
    fn header_allowed(&self, i: usize) -> bool {
        if self.allow.is_empty() {
            return true;
        }
        let (Some(at), Some(m)) = (self.hdrs[i].ctl, self.machine.as_deref()) else { return false };
        let n = &m.nodes()[at.0].sensors[at.1].name;
        self.allow.iter().any(|a| a.eq_ignore_ascii_case(n))
    }
    /// the board no longer holds what was written (sleep, another tool)
    fn lost(&mut self, i: usize) -> bool {
        let (Some(at), Some(l)) = (self.hdrs[i].ctl, self.hdrs[i].last_pct) else { return false };
        let Some(m) = self.machine.as_deref_mut() else { return false };
        m.held(at).is_none_or(|v| (v - l).abs() > 1.0)
    }
    /// the temps a curve can follow: cpu, gpu, board and every sensor as cpu.<name>, gpu.<name>, board.<name>
    pub fn temp_map(&mut self, cpu: Option<f64>, gpu: Option<f64>) -> Temps {
        let mut t = Temps::default();
        if let Some(c) = cpu {
            t.put("cpu", c, "CPU".into());
        }
        if let Some(g) = gpu {
            t.put("gpu", g, "GPU".into());
        }
        if let Some(s) = &self.sim_hdr {
            let rows = s.get("temps").items();
            if let Some(r) = rows.get(self.sim_hdr_idx.min(rows.len().saturating_sub(1))) {
                for (k, v) in r.entries() {
                    if let (Some(v), false) = (v.dbl(), k.eq_ignore_ascii_case("cpu") || k.eq_ignore_ascii_case("gpu") || v.is_null()) {
                        t.put(k, v, k.clone());
                    }
                }
            }
            return t;
        }
        // every temp sensor in order of rank: (key, sensor, name, reading)
        let mut all: Vec<(String, String, String, Option<f64>)> = vec![];
        if let Some(m) = self.machine.as_deref() {
            for pass in 0..3 {
                for (i, n) in m.nodes().iter().enumerate() {
                    let pre = match pass {
                        0 if Some(i) == self.cpu_node => "cpu",
                        1 if self.gpu_nodes.contains(&i) => "gpu",
                        2 if self.board_nodes.contains(&i) => "board",
                        _ => continue,
                    };
                    for s in n.sensors.iter().filter(|s| s.kind == Kind::Temperature) {
                        let k: String = s.name.to_lowercase().chars().filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit()).collect();
                        let name = format!("{} {}", if pre == "board" { "Board" } else { &n.name }, s.name);
                        all.push((format!("{pre}.{k}"), format!("{}/{}", hw::node_id(m.nodes(), i), s.name), name, s.value.filter(|v| *v > 0.0 && *v < 125.0)));
                    }
                }
            }
        }
        let mut take = |t: &mut Temps, key: &str, l: Vec<&(String, String, String, Option<f64>)>, named: bool| {
            let v: Vec<(String, Option<f64>)> = l.iter().map(|x| (x.1.clone(), x.3)).collect();
            let (meant, other) = follow(&mut self.bound, key, &v, named);
            if let Some(i) = meant {
                t.put(key, v[i].1.unwrap(), if key == "board" { format!("Board ({})", l[i].2) } else { l[i].2.clone() });
            } else if let Some(i) = other {
                t.other.push((key.into(), v[i].1.unwrap()));
            }
        };
        for (i, a) in all.iter().enumerate() {
            if !all[..i].iter().any(|b| b.0 == a.0) {
                take(&mut t, &a.0, all[i..].iter().filter(|b| b.0 == a.0).collect(), false);
            }
        }
        // the board's System sensor, else the first one of the board
        let none = ("board.system".to_string(), String::new(), String::new(), None);
        let mut l: Vec<_> = all.iter().filter(|a| a.0 == "board.system").collect();
        if l.is_empty() {
            l.push(&none);
        }
        l.extend(all.iter().filter(|a| a.0.starts_with("board.") && a.0 != "board.system"));
        take(&mut t, "board", l, true);
        t
    }
    /// the header's settings under the active profile and its learned trim
    fn effective(&mut self, i: usize) -> Set {
        let (role, name, pump) = (self.hdrs[i].role.clone(), self.hdrs[i].name.clone(), self.hdrs[i].pump);
        let mut e = self.hdrs[i].set.clone();
        let Some(p) = self.prof().cloned() else { return e };
        if pump || (role != "radiator" && role != "case") {
            if let (true, Some(a), Some(b)) = (pump, p.pump_fixed, e.pump_fixed) {
                e.pump_fixed = Some(a.max(b));
            }
            return e;
        }
        let r = if role == "radiator" { &p.radiator } else { &p.case };
        let mut trim = if self.trims_on() { self.trim(&name) } else { 0.0 };
        if let Some(lr) = self.hdrs[i].lr.as_ref().filter(|lr| lr.real <= REAL_N && self.trims_on()) {
            trim = lr.plain_trim(&self.prof_name, trim);
        }
        if self.trims_on() {
            trim += self.hdrs[i].lr.as_ref().map_or(0.0, |lr| lr.push);
        }
        let off = r.offset + trim;
        e.curve = r.curve.as_ref().unwrap_or(&e.curve).iter().map(|q| (net::rd(q.0 + r.shift, 1), net::rd((q.1 + off).clamp(0.0, 100.0), 1))).collect();
        if let Some(m) = r.min.filter(|m| *m > 0.0) {
            e.min = m;
        }
        e.max = r.max.unwrap_or(e.max).max(e.min);
        e.trim = Some(trim);
        e
    }
    /// -SimHeaders "edits": the config changed on disk before a poll, as an editor would
    fn sim_edits(&mut self) -> Result<(), String> {
        let Some(s) = self.sim_hdr.clone().filter(|_| self.opt.has_config) else { return Ok(()) };
        for (n, ed) in s.get("edits").items().iter().enumerate() {
            if ed.get("poll").dbl() != Some(self.sim_hdr_idx as f64) || self.edits_done.contains(&n) {
                continue;
            }
            self.edits_done.push(n);
            let cp = self.cfg_path.clone();
            let _l = files::lock_config(&cp, win::beat)?;
            if let Some(t) = ed.get("text").str() {
                std::fs::write(&cp, t).map_err(|e| e.to_string())?;
            } else {
                let mut raw = J::parse(&files::read(&cp)?)?;
                for (k, v) in ed.entries() {
                    if k != "poll" {
                        raw.set(k, if k == "headers" && !v.is_arr() { J::Arr(vec![v.clone()]) } else { v.clone() });
                    }
                }
                files::write_atomic(&cp, &raw.pretty())?;
            }
            drop(_l);
            self.log(&format!("sim: config headers edited before poll {}", self.sim_hdr_idx));
        }
        Ok(())
    }
    /// one poll: rpm, pump latch, temps, percent per header, writes, fan-status.json
    pub fn poll_headers(&mut self, cpu: Option<f64>, gpu: Option<f64>, verify: bool) -> Result<(), String> {
        // short spikes are left out for the one fan of a laptop only: here every reading counts, as in 2.2.0
        self.spike_c = 0.0;
        self.sim_edits()?;
        self.update_header_config();
        self.update_rpm();
        let all: Vec<f64> = self.hdrs.iter().map(|h| h.rpm.unwrap_or(0.0)).collect();
        for i in 0..self.hdrs.len() {
            let h = &self.hdrs[i];
            // the rpm signature is read only while the script does not drive the header
            if h.pump || h.written || h.role == "pump" {
                continue;
            }
            if fanwrite::pump_name(&h.name) || pump_signature(all[i], &others(&all, i), self.pump_rpm_min, self.fan_rpm_max) {
                let r = net::n(all[i], 0);
                let h = &mut self.hdrs[i];
                h.pump = true;
                h.pump_why = format!("rpm signature ({r} rpm)");
                h.role = "pump".into();
                h.role_why = h.pump_why.clone();
                let l = format!("headers: {} reads like a pump ({r} rpm, other fans {} rpm or less): read-only from now on", h.name, net::n(self.fan_rpm_max, 0));
                self.log(&l);
                self.write_hardware();
            }
        }
        let tm = self.temp_map(cpu, gpu);
        let can = self.fan == "lhm" || self.fan == "sim";
        for i in 0..self.hdrs.len() {
            if let Some(mut lr) = self.hdrs[i].lr.take() {
                let (name, set) = (self.hdrs[i].name.clone(), self.hdrs[i].set.source.clone());
                let src: Vec<(String, f64)> = set.iter().filter_map(|k| tm.get(k).map(|v| (k.clone(), v))).collect();
                let gone = self.lost_rows().iter().any(|r| set.iter().any(|k| k.eq_ignore_ascii_case(&r.key)));
                let now = self.steady();
                self.settle_spike(&mut lr, &name, &src, gone, now);
                self.hdrs[i].lr = Some(lr);
            }
            let s = self.effective(i);
            self.hdrs[i].eff = Some(s.clone());
            self.hdrs[i].note.clear();
            self.hdrs[i].raw = s.source.iter().filter_map(|k| tm.get(k)).reduce(f64::max);
            // a source temp that was read before and is not now goes on counting with its last reading, so losing the hotter
            // one never slows the fan (no source temp at all: max, below)
            let mut lost: Vec<(String, f64)> = vec![];
            for k in &s.source {
                if !k.eq_ignore_ascii_case("cpu") && !k.eq_ignore_ascii_case("gpu") {
                    self.see(k, tm.get(k));
                }
            }
            let rows: Vec<Lost> = self.lost_rows().into_iter().filter(|r| s.source.iter().any(|k| k.eq_ignore_ascii_case(&r.key))).collect();
            for r in rows.iter().filter(|_| self.hdrs[i].raw.is_some()) {
                let beside = tm.other.iter().find(|x| x.0.eq_ignore_ascii_case(&r.key)).map(|x| x.1);
                lost.push((r.key.clone(), beside.unwrap_or(r.last).max(r.last)));
            }
            self.hdrs[i].raw = lost.iter().fold(self.hdrs[i].raw, |a, l| hotter(a, Some(l.1)));
            let gone = rows.into_iter().map(|r| r.text).collect::<Vec<_>>().join("; ");
            if self.hdrs[i].pump {
                if let Err(e) = self.poll_pump(i, &s, can, verify) {
                    self.write_failed(i, e);
                }
                continue;
            }
            let (ceil, why) = (self.ceil, self.ceil_why.clone());
            let allowed = self.header_allowed(i);
            let h = &mut self.hdrs[i];
            let off = h.role == "empty" || h.role == "ignore";
            if off || !s.enabled {
                h.mode = if h.role == "empty" { "empty" } else { "off" };
                self.restore_header(i);
                continue;
            }
            if !allowed {
                h.mode = "off";
                h.note = "not in lhmControls: the board keeps it".into();
                self.restore_header(i);
                continue;
            }
            if !h.seen {
                h.mode = "empty";
                h.note = "never spun: not written".into();
                continue;
            }
            if h.ctl.is_none() {
                h.mode = "read-only";
                h.note = "no fan control on this header".into();
                continue;
            }
            // under the ceiling the curve goes on from the percent it would hold without it
            if let Some(p) = h.st.ceil_pct.take() {
                h.st.pct = Some(p);
            }
            if let Some(l) = h.lr.as_mut().filter(|l| l.ease < 0.0) {
                if let Some(p) = h.st.pct {
                    h.st.pct = Some((p + l.ease).ceil().max(s.min));
                }
                l.ease = 0.0;
            }
            let mut pct = match h.st.pct {
                Some(p) if ceil && h.raw.is_none() => p,
                _ => step_pct(&mut h.st, h.raw, &s),
            };
            if h.raw.is_none() {
                h.note = "no source temp: max".into();
            }
            // an rpm that is not read says nothing: a fan taken for stalled stays at its max
            h.zero_run = match h.rpm {
                Some(r) if h.written && r <= 0.0 => h.zero_run + 1,
                None if h.written => h.zero_run,
                _ => 0,
            };
            if h.zero_run >= 2 {
                pct = net::rint(s.max);
                h.st.pct = Some(pct);
                h.st.why = "stalled";
                h.note = "stalled at 0 rpm: max".into();
            }
            if let Some(pin) = self.ctl.pins.get(&h.name).copied().filter(|_| h.zero_run < 2) {
                let lo = h.set.min.max(20.0).ceil();
                pct = (pin as f64).max(lo).min(100.0);
                h.st.pct = Some(pct);
                h.st.why = "pinned";
                h.note = if pct > pin as f64 { format!("pinned at {pin}% in the app, held at the fan's min {pct}%") } else { format!("pinned at {pct}% in the app") };
            }
            if ceil {
                h.st.ceil_pct = h.st.pct;
                pct = 100.0;
                h.st.pct = Some(100.0);
                h.st.why = "ceiling";
                h.note = format!("hard ceiling ({why}): 100%");
            } else if self.ceil_released && h.note.is_empty() {
                h.note = format!("ceiling released: straight back to {pct}%");
            }
            if !gone.is_empty() {
                h.note = if h.note.is_empty() { gone } else { format!("{}; {gone}", h.note) };
            }
            let (raw, swhy, ema) = (h.raw, h.st.why, h.st.ema);
            // a header the board runs teaches nothing, and what was seen before does not count on over the gap
            let ours = self.sim || h.ours();
            if !ours {
                h.lr = None;
            }
            if let (Some(raw), false, true) = (raw, ["pinned", "ceiling", "stalled"].contains(&swhy), ours && self.learn_on()) {
                let src: Vec<(String, f64)> = s.source.iter().filter_map(|k| tm.get(k).map(|v| (k.clone(), v))).chain(lost.iter().cloned()).collect();
                if let Some(err) = self.source_err(&src) {
                    let load = if s.source.iter().any(|k| kind_of(k) == "cpu") { self.cpu_w } else { self.gpu_load };
                    let cur = on_curve(&s.curve, ema.unwrap_or(raw));
                    let mut lr = self.hdrs[i].lr.take().unwrap_or_else(Learn::new);
                    let (name, now) = (self.hdrs[i].name.clone(), self.steady());
                    self.step_learn(&mut lr, &name, err, pct, raw, load, cur >= s.max, cur <= s.min, s.max, now, src, !lost.is_empty());
                    self.hdrs[i].lr = Some(lr);
                }
            }
            let pm = self.pump_rpm_min;
            let h = &mut self.hdrs[i];
            if !can {
                h.mode = "monitor";
                h.note = format!("monitor-only: would set {pct}%");
                continue;
            }
            if !h.written && !h.below {
                h.mode = "default";
                h.note = format!("waiting: not yet seen below {} rpm (pump guard)", net::g(pm));
                continue;
            }
            let (written, last) = (h.written, h.last_pct);
            let re = written && verify && !self.dry && self.lost(i);
            // after a write that failed the header may be at any speed: written again even when the wanted one is the old one
            let new = !written || Some(pct) != last || self.hdrs[i].fails > 0;
            if new || re {
                if let Err(e) = self.set_header(i, pct) {
                    self.write_failed(i, e);
                    continue;
                }
                self.hdrs[i].fails = 0;
                if new {
                    let l = format!(
                        "headers: {} -> {pct}% ({} {}){}{}",
                        self.hdrs[i].name,
                        s.source.join("+"),
                        raw.map(|r| net::f1(r) + " C").unwrap_or("-".into()),
                        if re { " (re-assert)" } else { "" },
                        if self.dry_write() { " (dry-run, not written)" } else { "" }
                    );
                    self.log(&l);
                }
                self.hdrs[i].written = true;
            }
            self.hdrs[i].last_pct = Some(pct);
            self.drove |= !self.dry;
            self.hdrs[i].mode = if self.dry_write() { "dry-run" } else { "software" };
        }
        self.update_health(cpu, None);
        self.write_status(&tm);
        Ok(())
    }
    fn poll_pump(&mut self, i: usize, s: &Set, can: bool, verify: bool) -> Result<(), String> {
        let fx = s.pump_fixed.map(|f| if self.ceil { 100 } else { f });
        if let Some(f) = fx.filter(|f| *f >= 60 && !self.hw_bad && can && self.hdrs[i].ctl.is_some() && self.header_allowed(i)) {
            let f = f as f64;
            let (written, last) = (self.hdrs[i].written, self.hdrs[i].last_pct);
            let re = written && verify && !self.dry && self.lost(i);
            let new = !written || Some(f) != last || self.hdrs[i].fails > 0;
            if new || re {
                self.set_header(i, f)?;
                self.hdrs[i].fails = 0;
                if new {
                    let l = format!("headers: {} -> {f}% (pump fixed, pumpFixedPct){}{}", self.hdrs[i].name, if re { " (re-assert)" } else { "" }, if self.dry_write() { " (dry-run, not written)" } else { "" });
                    self.log(&l);
                }
                self.hdrs[i].written = true;
            }
            let dry = self.dry_write();
            let h = &mut self.hdrs[i];
            h.last_pct = Some(f);
            h.st.pct = Some(f);
            h.mode = if dry { "dry-run" } else { "fixed" };
            h.note = if dry { format!("pump: dry-run, would hold fixed {f}% (pumpFixedPct); nothing written") } else { format!("pump: fixed {f}% (pumpFixedPct)") };
            return Ok(());
        }
        self.hdrs[i].mode = "read-only";
        self.hdrs[i].note = "pump: never written".into();
        self.restore_header(i);
        Ok(())
    }
    fn write_status(&mut self, tm: &Temps) {
        if self.sim && !self.opt.has_config {
            return;
        }
        let hs: Vec<J> = self
            .hdrs
            .iter()
            .map(|h| {
                let s = h.eff.as_ref().unwrap_or(&h.set);
                let now = if ["software", "dry-run", "monitor", "fixed"].contains(&h.mode) { h.st.pct } else { None };
                let (cp, hk, hw) = held(&h.st, h.raw, s, if h.mode == "fixed" || h.pump { None } else { now }, &self.ceil_why);
                obj! { "id" => &h.id, "name" => &h.name, "hw" => &h.hw, "role" => &h.role, "roleWhy" => &h.role_why, "enabled" => s.enabled, "rpm" => h.rpm.map(net::rint), "pct" => now,
                    "mode" => h.mode, "note" => &h.note, "source" => s.source.iter().map(J::from).collect::<Vec<_>>(), "sourceTemp" => h.raw.map(|v| net::rd(v, 1)), "smoothTemp" => h.st.ema.map(|v| net::rd(v, 1)),
                    "curve" => curve_json(&s.curve), "minPct" => s.min, "maxPct" => s.max, "curvePct" => cp, "held" => hk, "heldWhy" => hw, "pumpFixedPct" => s.pump_fixed,
                    "trimPct" => s.trim.map(|t| net::rd(t, 1)), "learnWhy" => h.lr.as_ref().map(|l| l.why.clone()).unwrap_or_default() }
            })
            .collect();
        let o = obj! { "version" => 1, "at" => self.now().iso(), "pid" => std::process::id() as i64, "backend" => self.fan, "dryRun" => self.dry, "pumpRpmMin" => self.pump_rpm_min, "fanRpmMax" => self.fan_rpm_max,
            "profile" => &self.prof_name, "ceiling" => self.ceil, "headers" => hs, "cpuPowerW" => self.cpu_w.map(|w| net::rd(w, 1)), "cpuMHz" => self.cpu_mhz.map(net::rint), "cpuMaxMHz" => self.cpu_max_mhz.map(net::rint),
            "health" => self.health.items.clone(), "temps" => tm.json() };
        let _ = files::write_atomic(&self.status_path, &o.pretty());
    }
}
