//! Cooling health warnings (fan-health.json): fan wear, thermal, pump, learn-pinned. The rules: HOW-TO-TUNE.md and the
//! comments above Read-HealthFile in fan-curve.ps1. Never touches a fan.

use super::learn::{kind_of, load_bin};
use super::*;

const SETTLE_SEC: f64 = 120.0;
const STEADY_SEC: f64 = 30.0;
const THERMAL_STEADY_SEC: f64 = 60.0;
const EMA_SEC: f64 = 1800.0;
const CLEAR_FRAC: f64 = 0.5;
const PIN_CLEAR_PCT: f64 = 2.0;
/// a smaller learnUpPct is a choice for quiet: a fan at it says nothing about the curve or the cooler
const PIN_MIN_UP: f64 = 10.0;
const GAP_SEC: f64 = 300.0;
const GONE_HOURS: f64 = 24.0;
const FAN_BIN_PCT: f64 = 20.0;

#[derive(Default, Clone, Debug)]
pub struct Base {
    n: f64,
    sec: f64,
    se: f64,
    ne: f64,
    su: f64,
    sy: f64,
    suu: f64,
    suy: f64,
    sa: f64,
    na: f64,
    first: String,
    ready: bool,
    mu: f64,
    my: f64,
    b: f64,
    at: Option<T>,
}
impl Base {
    fn expected(&self, u: f64) -> Option<f64> {
        self.ready.then(|| self.my + self.b * (u - self.mu))
    }
}
#[derive(Default, Clone, Debug)]
pub struct Cond {
    kind: String,
    target: String,
    ema: Option<f64>,
    bad: f64,
    good: f64,
    gone: f64,
    off_at: Option<T>,
    raised: bool,
    since: String,
    start_at: String,
    good_at: String,
    last_at: Option<T>,
    val: Option<f64>,
}
#[derive(Default)]
pub struct Health {
    pub base: Map<Base>,
    pub cond: Map<Cond>,
    pub items: Vec<J>,
    pub dirty: bool,
    pub saved: Option<T>,
    steady: Map<(String, T)>,
    pause_until: Option<T>,
    prof: Option<String>,
    lap_skip: bool,
    off: bool,
    amb_off: Option<bool>,
    /// the checks still measured this poll, sampled or not
    live: Vec<String>,
}
pub struct Sample {
    kind: &'static str,
    target: String,
    key: String,
    u: f64,
    y: f64,
    amb: Option<f64>,
}
/// the single-curve fan: rpm commanded, read back, min, max
pub struct Lap {
    pub cmd: f64,
    pub read: Option<f64>,
    pub min: f64,
    pub max: f64,
}

/// the learner's trim, or the held speed while pinned, in 20% steps
fn fan_bin(pct: f64, pinned: bool, trim: Option<f64>) -> String {
    let (k, v) = if pinned { ('p', pct.clamp(0.0, 100.0)) } else { ('t', trim.unwrap_or(0.0)) };
    format!("{k}{}", (v / FAN_BIN_PCT).floor() * FAN_BIN_PCT + 0.0)
}

/// the room a CPU temp is read against. A cold night lowers the estimate, not always the room: a finished baseline is
/// never read against a colder room than its own, so only a CPU that is hotter in real degrees too can warn
fn room_for(b: Option<&Base>, amb: Option<f64>, room_c: f64) -> f64 {
    let own = b.filter(|b| b.na > 0.0).map(|b| b.sa / b.na);
    match b {
        Some(b) if b.ready => own.map_or(room_c, |o| amb.map_or(o, |a| a.max(o))),
        _ => amb.or(own).unwrap_or(room_c),
    }
}

impl Engine {
    pub fn read_health_file(&mut self) {
        if !self.health_path.exists() {
            return;
        }
        match files::read(&self.health_path).and_then(|t| J::parse(&t)).and_then(|j| if j.is_null() || j.is_arr() { Err("not a JSON object".into()) } else { Ok(j) }) {
            Ok(j) => {
                let d = |v: &J, k: &str| v.get(k).dbl().unwrap_or(0.0);
                for (k, v) in j.get("base").entries() {
                    if let Some(n) = v.get("n").num() {
                        let b = Base {
                            n,
                            sec: d(v, "sec"),
                            se: d(v, "se"),
                            ne: d(v, "ne"),
                            su: d(v, "su"),
                            sy: d(v, "sy"),
                            suu: d(v, "suu"),
                            suy: d(v, "suy"),
                            sa: d(v, "sa"),
                            na: d(v, "na"),
                            first: v.get("first").text(),
                            ready: v.get("ready").bool() == Some(true),
                            mu: d(v, "mu"),
                            my: d(v, "my"),
                            b: d(v, "b"),
                            at: None,
                        };
                        self.health.base.set(k, b);
                    }
                }
                for (k, v) in j.get("cond").entries() {
                    if v.is_null() || k.is_empty() || k == ":" {
                        continue;
                    }
                    let t = |n: &str| v.get(n).text();
                    let c = Cond {
                        kind: t("kind"),
                        target: t("target"),
                        ema: v.get("ema").num(),
                        bad: d(v, "badSec"),
                        good: d(v, "goodSec"),
                        gone: d(v, "goneSec"),
                        raised: v.get("raised").bool() == Some(true),
                        since: t("since"),
                        start_at: t("startAt"),
                        good_at: t("goodAt"),
                        val: v.get("val").num(),
                        ..Default::default()
                    };
                    self.health.cond.set(k, c);
                }
                let (b, c) = (&self.health.base.0, &self.health.cond.0);
                self.log(&format!("health: fan-health.json read: {} baseline bin(s) ({} ready), {} warning(s) raised", b.len(), b.iter().filter(|x| x.1.ready).count(), c.iter().filter(|x| x.1.raised).count()));
            }
            Err(e) => {
                self.log(&format!("health: fan-health.json unreadable ({e}): the baselines start fresh; the file is kept as fan-health.json.bad"));
                let _ = files::move_over(&self.health_path, &files::with_ext(&self.health_path, ".bad"));
            }
        }
        self.health_items();
    }
    pub fn save_health_file(&mut self) {
        if self.sim && !self.opt.has_config {
            return;
        }
        let sorted = |mut v: Vec<(String, J)>| {
            v.sort_by_key(|x| x.0.to_lowercase());
            J::Obj(v)
        };
        let base = self.health.base.0.iter().map(|(k, b)| {
            (
                k.clone(),
                obj! { "n" => b.n, "sec" => net::rint(b.sec), "se" => net::rd(b.se, 3), "ne" => b.ne, "su" => b.su, "sy" => b.sy, "suu" => b.suu, "suy" => b.suy, "sa" => net::rd(b.sa, 2), "na" => b.na,
                    "first" => &b.first, "ready" => b.ready, "mu" => net::rd(b.mu, 4), "my" => net::rd(b.my, 4), "b" => net::rd(b.b, 6) },
            )
        });
        let cond = self.health.cond.0.iter().map(|(k, c)| {
            (
                k.clone(),
                obj! { "kind" => &c.kind, "target" => &c.target, "ema" => c.ema.map(|e| net::rd(e, 3)), "badSec" => net::rint(c.bad), "goodSec" => net::rint(c.good), "goneSec" => net::rint(c.gone),
                    "raised" => c.raised, "since" => &c.since, "startAt" => &c.start_at, "goodAt" => &c.good_at, "val" => c.val.map(|v| net::rd(v, 2)) },
            )
        });
        let o = obj! { "version" => 1, "at" => self.now().iso(),
            "note" => "written by fan-curve: the cooling health baselines (per check, fan and bin: samples, sums, the fitted line; thermal bins also the sum and count of the indoor estimate their samples were taken at) and the state of each warning. Delete it to build the baselines again (a new fan, a new cooler).",
            "base" => sorted(base.collect()), "cond" => sorted(cond.collect()) };
        match files::write_atomic(&self.health_path, &o.compact()) {
            Ok(_) => {
                self.health.dirty = false;
                self.health.saved = Some(self.steady());
            }
            Err(e) => self.log(&format!("health: fan-health.json write failed: {e}")),
        }
    }
    fn health_message(&self, c: &Cond) -> String {
        let v = c.val.unwrap_or(0.0);
        match c.kind.as_str() {
            "fan-wear" if c.target == "fan" => format!("The laptop fan reaches {}% fewer rpm than it used to at the same setting: clean the vents and check the fan.", net::rint(v)),
            "fan-wear" => format!("{} spins {}% slower than it used to at the same speed setting: check it for dust or a worn bearing.", c.target, net::rint(v)),
            "thermal" => format!("The CPU runs {} C hotter than it used to at the same power, fan trim and room temp: check the cooler mount, the thermal paste and the radiator for dust.", net::f1(v)),
            "pump" => format!("The pump ({}) runs {}% slower than it used to: check the pump, its cable and the coolant.", c.target, net::rint(v)),
            "learn-pinned" => format!(
                "{} has needed its full learned boost (+{}%) for {} h or more: the curve is too low for this load, or the cooling is getting weaker.",
                if c.target == "fan" { "The laptop fan" } else { &c.target },
                net::rint(v),
                net::n(self.pc.health.persist_h, 0)
            ),
            _ => String::new(),
        }
    }
    fn health_items(&mut self) {
        let mut v: Vec<(String, J)> = vec![];
        if self.pc.health.enabled {
            for (k, c) in self.health.cond.0.iter().filter(|x| x.1.raised) {
                v.push((k.clone(), obj! { "id" => k, "kind" => &c.kind, "target" => &c.target, "message" => self.health_message(c), "since" => &c.since, "level" => "warn" }));
            }
        }
        v.sort_by_key(|x| x.0.to_lowercase());
        self.health.items = v.into_iter().map(|x| x.1).collect();
    }
    /// the indoor temp a thermal sample is read against
    fn amb_for(&self, b: Option<&Base>, amb: Option<f64>) -> f64 {
        room_for(b, amb, self.room_c)
    }
    fn health_ambient(&mut self, now: T) -> Option<f64> {
        let e = self.indoor(now);
        if e.out.is_some() && self.amb_on {
            if self.health.amb_off == Some(true) {
                self.log(&format!("health: the indoor estimate is back ({} C): the thermal check reads the CPU temp against the room again", net::f1(e.room)));
            }
            self.health.amb_off = Some(false);
            return Some(e.room);
        }
        if self.health.amb_off != Some(true) {
            self.log(&format!(
                "health: no indoor estimate ({}): the thermal check compares the CPU temp as it is, as before 1.2.2, so a hotter room can read as a weaker cooler until the estimate comes back",
                if e.why.is_empty() { "no ambient settings" } else { &e.why }
            ));
        }
        self.health.amb_off = Some(true);
        None
    }
    fn pinned_off_why(&mut self, fan: &str) -> String {
        let off = self.learn_off_why();
        if !off.is_empty() {
            return format!("learning is {off}");
        }
        let Some(lim) = self.prof().map(|p| p.up) else { return "no profile is active".into() };
        if lim < PIN_MIN_UP {
            return format!("the profile limit is +{}% only, so a fan at it is no sign of weak cooling", net::h1(lim));
        }
        let tr = self.trim(fan);
        if tr <= lim - PIN_CLEAR_PCT {
            return format!("the trim is {}%, under the profile limit +{}%", net::signed(tr), net::h1(lim));
        }
        String::new()
    }
    #[allow(clippy::too_many_arguments)]
    fn add_base(&mut self, bk: &str, kind: &str, u: f64, y: f64, now: T, dev: f64, thr: f64, ema: Option<f64>, amb: Option<f64>) {
        let (base_min, base_h, days) = (self.pc.health.base_min, self.pc.health.base_h, self.pc.health.base_days);
        if self.health.base.get(bk).is_none() {
            self.health.base.set(bk, Base { first: now.iso(), ..Default::default() });
        }
        let b = self.health.base.at(bk);
        let dt = b.at.map(|a| now.since(a).clamp(0.0, GAP_SEC)).unwrap_or(0.0);
        b.at = Some(now);
        if !b.ready {
            if let Some(a) = amb {
                b.sa += a;
                b.na += 1.0;
            }
            if let Some(e) = ema {
                b.se += e;
                b.ne += 1.0;
            }
            b.n += 1.0;
            b.sec += dt;
            b.su += u;
            b.sy += y;
            b.suu += u * u;
            b.suy += u * y;
            let first = T::parse(&b.first).unwrap_or(net::T_MIN);
            if b.sec >= base_min * 60.0 && now.since(first) / 3600.0 >= base_h {
                b.mu = b.su / b.n;
                b.my = b.sy / b.n;
                let var = b.suu / b.n - b.mu * b.mu;
                let sl = if var > 0.25 { (b.suy / b.n - b.mu * b.my) / var } else { 0.0 };
                let hi = match kind {
                    "thermal" => 1.5,
                    "pump" => 0.0,
                    _ => (3.0 * b.my.abs() / b.mu.abs().max(1.0)).max(0.0),
                };
                b.b = sl.min(hi).max(0.0);
                b.ready = true;
                if b.ne > 0.0 {
                    let off = b.se / b.n;
                    if kind == "thermal" {
                        b.my -= off;
                    } else {
                        let f = 1.0 - off.clamp(-50.0, 50.0) / 100.0;
                        b.my /= f;
                        b.b /= f;
                    }
                }
            }
            self.health.dirty = true;
            return;
        }
        if dev.abs() < thr * CLEAR_FRAC && dt > 0.0 {
            let e = b.expected(u).unwrap_or(y);
            b.my += (y - e) * (1.0 - (-dt / (days * 86400.0)).exp());
            self.health.dirty = true;
        }
    }
    fn step_health(&mut self, now: T, samples: Vec<Sample>, paused: bool) {
        if !self.pc.health.enabled {
            self.health.items.clear();
            self.health.off = true;
            return;
        }
        if self.health.off {
            self.health.off = false;
            self.health.steady = Map::new();
        }
        if paused {
            self.health.steady = Map::new();
            for c in &mut self.health.cond.0 {
                c.1.off_at = None;
            }
            return;
        }
        let hc = self.pc.health.clone();
        let mut seen: Vec<String> = vec![];
        for s in samples {
            let id = format!("{}:{}", s.kind, s.target);
            seen.push(id.clone());
            if self.health.cond.get(&id).is_none() {
                self.health.cond.set(&id, Cond { kind: s.kind.into(), target: s.target.clone(), ..Default::default() });
            }
            let mut c = self.health.cond.at(&id).clone();
            let dt = c.last_at.map(|a| now.since(a).clamp(0.0, GAP_SEC)).unwrap_or(0.0);
            c.last_at = Some(now);
            if c.gone != 0.0 {
                c.gone = 0.0;
                self.health.dirty = true;
            }
            c.off_at = None;
            let (bad, good);
            if s.kind == "learn-pinned" {
                c.val = Some(s.u);
                bad = s.y >= s.u - 0.05;
                good = s.y <= s.u - PIN_CLEAR_PCT;
            } else {
                // the bin must have held still
                let hold = if s.kind == "thermal" { THERMAL_STEADY_SEC } else { STEADY_SEC };
                let from = self.health.steady.get(&id).filter(|x| x.0.eq_ignore_ascii_case(&s.key)).map(|x| x.1);
                if from.is_none() {
                    self.health.steady.set(&id, (s.key.clone(), now));
                }
                if from.is_none_or(|f| now.since(f) < hold) {
                    *self.health.cond.at(&id) = c;
                    continue;
                }
                let bk = format!("{}|{}|{}", s.kind, s.target, s.key);
                let thr = match s.kind {
                    "thermal" => hc.rise_c,
                    "pump" => hc.pump_drop,
                    _ => hc.fan_drop,
                };
                let th = s.kind == "thermal";
                let y = if th { s.y - self.amb_for(self.health.base.get(&bk), s.amb) } else { s.y };
                let e = self.health.base.get(&bk).and_then(|b| b.expected(s.u));
                let dev = match e {
                    Some(e) if th => y - e,
                    Some(e) if e > 1.0 => (e - y) * 100.0 / e,
                    _ => 0.0,
                };
                self.add_base(&bk, s.kind, s.u, y, now, dev, thr, c.ema, if th { s.amb } else { None });
                if e.is_none() {
                    *self.health.cond.at(&id) = c;
                    continue;
                }
                let m = c.ema.map(|m| m + (dev - m) * (1.0 - (-dt / EMA_SEC).exp())).unwrap_or(dev);
                c.ema = Some(m);
                c.val = Some(m);
                bad = m >= thr;
                good = m < thr * CLEAR_FRAC;
            }
            self.health.dirty = true;
            if !c.raised {
                if bad {
                    if c.start_at.is_empty() {
                        c.start_at = now.iso();
                        c.bad = 0.0;
                    } else {
                        c.bad += dt;
                    }
                    if c.bad >= hc.persist_h * 3600.0 {
                        c.raised = true;
                        c.since = c.start_at.clone();
                        c.good = 0.0;
                        c.good_at.clear();
                        self.log(&format!("health: warning {id} raised (since {}): {}", c.since, self.health_message(&c)));
                        *self.health.cond.at(&id) = c;
                        self.health_items();
                        self.save_health_file();
                        continue;
                    }
                } else {
                    c.bad = 0.0;
                    c.start_at.clear();
                }
                *self.health.cond.at(&id) = c;
            } else {
                let mut done = false;
                if good {
                    if c.good_at.is_empty() {
                        c.good_at = now.iso();
                        c.good = 0.0;
                    } else {
                        c.good += dt;
                    }
                    done = c.good >= hc.clear_h * 3600.0;
                } else {
                    c.good = 0.0;
                    c.good_at.clear();
                }
                let lp = c.kind == "learn-pinned";
                *self.health.cond.at(&id) = c;
                if done {
                    self.clear_health(&id, &format!("back {} for {} h", if lp { "under the profile limit" } else { "within half the threshold of its baseline" }, net::fixed(hc.clear_h, 0, 2)));
                } else {
                    self.health_items();
                }
            }
        }
        // a warning whose check gets no sample this poll
        for i in 0..self.health.cond.0.len() {
            let id = self.health.cond.0[i].0.clone();
            if seen.iter().any(|s| s.eq_ignore_ascii_case(&id)) {
                continue;
            }
            let c = &mut self.health.cond.0[i].1;
            let dt = c.off_at.map(|a| now.since(a).clamp(0.0, GAP_SEC)).unwrap_or(0.0);
            c.off_at = Some(now);
            if c.kind == "learn-pinned" {
                let fan = c.target.clone();
                let why = self.pinned_off_why(&fan);
                let c = &mut self.health.cond.0[i].1;
                if !c.raised {
                    if !why.is_empty() && !c.start_at.is_empty() {
                        c.bad = 0.0;
                        c.start_at.clear();
                        self.health.dirty = true;
                    }
                    continue;
                }
                if why.is_empty() {
                    if !c.good_at.is_empty() {
                        c.good = 0.0;
                        c.good_at.clear();
                        self.health.dirty = true;
                    }
                    continue;
                }
                if c.good_at.is_empty() {
                    c.good_at = now.iso();
                    c.good = 0.0;
                } else {
                    c.good += dt;
                }
                let done = c.good >= hc.clear_h * 3600.0;
                self.health.dirty = true;
                if done {
                    self.clear_health(&id, &format!("{why} for {} h", net::fixed(hc.clear_h, 0, 2)));
                }
            } else if c.raised {
                if self.health.live.iter().any(|l| l.eq_ignore_ascii_case(&id)) {
                    continue;
                }
                c.gone += dt;
                let done = c.gone >= GONE_HOURS * 3600.0;
                if dt > 0.0 {
                    self.health.dirty = true;
                }
                if done {
                    self.clear_health(&id, "no longer measured (for 24 h: the header is off, on board control or gone, or no fan on a CPU source is driven)");
                }
            }
        }
        self.health.steady.0.retain(|x| seen.iter().any(|s| s.eq_ignore_ascii_case(&x.0)));
    }
    fn clear_health(&mut self, id: &str, why: &str) {
        let c = self.health.cond.at(id);
        c.raised = false;
        c.bad = 0.0;
        c.good = 0.0;
        c.gone = 0.0;
        c.good_at.clear();
        c.start_at.clear();
        c.since.clear();
        self.log(&format!("health: warning {id} cleared: {why}"));
        self.health_items();
        self.save_health_file();
    }
    fn health_samples(&mut self, cpu: Option<f64>, lap: Option<&Lap>) -> Vec<Sample> {
        let mut out = vec![];
        let mut live = vec![];
        let mut th_fan: Option<String> = None;
        let mut rad = false;
        let up = self.prof().map(|p| p.up).unwrap_or(0.0);
        let on = self.learn_on();
        let s = |kind, target: &str, key: String, u, y| Sample { kind, target: target.into(), key, u, y, amb: None };
        if self.per_header {
            for h in &self.hdrs {
                if h.pump {
                    live.push(format!("pump:{}", h.name));
                    let Some(r) = h.rpm else { continue };
                    let k = if h.mode == "fixed" { Some(format!("fixed{}", h.last_pct.unwrap_or(0.0))) } else { cpu.map(|c| format!("board{}", (c / 10.0).floor() * 10.0)) };
                    if let Some(k) = k {
                        out.push(s("pump", &h.name, k, 0.0, r));
                    }
                    continue;
                }
                if h.mode != "software" {
                    continue;
                }
                live.push(format!("fan-wear:{}", h.name));
                let cpu_src = h.eff.as_ref().is_some_and(|e| e.source.iter().any(|k| kind_of(k) == "cpu"));
                if cpu_src {
                    live.push("thermal:cpu".into());
                }
                let Some(pct) = h.st.pct else { continue };
                let trim = h.eff.as_ref().and_then(|e| e.trim);
                if !rad && cpu_src && (th_fan.is_none() || h.role == "radiator") {
                    th_fan = Some(fan_bin(pct, h.st.why == "pinned", trim));
                    rad = h.role == "radiator";
                }
                let Some(r) = h.rpm.filter(|r| *r > 0.0) else { continue };
                if h.zero_run >= 1 || h.st.why == "stalled" {
                    continue;
                }
                out.push(s("fan-wear", &h.name, (net::away(pct / 10.0) * 10.0).to_string(), pct, r));
                if let (Some(t), true) = (trim, h.lr.is_some() && on && up >= PIN_MIN_UP && h.st.why != "pinned") {
                    out.push(s("learn-pinned", &h.name, String::new(), up, t));
                }
            }
        } else if let Some(l) = lap {
            live.push("fan-wear:fan".into());
            live.push("thermal:cpu".into());
            // the laptop fan has no trim bin of its own: its setting follows the profile (the key's first part)
            th_fan = Some(String::new());
            if let Some(r) = l.read.filter(|r| *r > 0.0) {
                out.push(s("fan-wear", "fan", (net::rint(l.cmd / 500.0) * 500.0).to_string(), l.cmd, r));
            } else if !self.health.lap_skip {
                self.health.lap_skip = true;
                self.log("health: the laptop fan reports no rpm back: no fan-wear check (thermal and learn-pinned run)");
            }
            if self.lap_lr.is_some() && on && up >= PIN_MIN_UP && self.ctl.pin_rpm.is_none() {
                let t = self.trim("fan");
                out.push(s("learn-pinned", "fan", String::new(), up, t));
            }
        }
        self.health.live = live;
        if let (Some(c), Some(w), Some(f)) = (cpu, self.cpu_w.filter(|w| *w > 0.0), th_fan) {
            let mut x = s("thermal", "cpu", format!("{}|{}|{f}", self.prof_name, load_bin(w)), w, c);
            let now = self.now();
            x.amb = self.health_ambient(now);
            out.push(x);
        }
        out
    }
    /// the health check of this poll
    pub fn update_health(&mut self, cpu: Option<f64>, lap: Option<Lap>) {
        let (wall, now) = (self.now(), self.steady());
        if self.health.pause_until.is_none() {
            self.health.pause_until = Some(now.plus(SETTLE_SEC));
        }
        if self.health.prof.as_ref() != Some(&self.prof_name) {
            if self.health.prof.is_some() {
                self.health.pause_until = Some(now.plus(SETTLE_SEC));
            }
            self.health.prof = Some(self.prof_name.clone());
        }
        if self.ceil {
            self.health.pause_until = Some(now.plus(SETTLE_SEC));
        }
        let pause = self.ceil || self.health.pause_until.is_some_and(|p| now < p);
        let s = if pause { vec![] } else { self.health_samples(cpu, lap.as_ref()) };
        self.step_health(wall, s, pause);
        if self.health.dirty && self.health.saved.is_none_or(|t| now.since(t) >= 300.0) {
            self.save_health_file();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{room_for, Base};
    #[test]
    fn a_cold_night_is_no_weak_cooler() {
        let b = |ready, sa, na| Base { ready, sa, na, ..Default::default() };
        let done = b(true, 215.0, 10.0);
        // the real one: 64.3 C at 50 W in a room of 21.5 C, and the same 64.3 C while the estimate says 13
        assert_eq!(room_for(Some(&done), Some(13.0), 24.0), 21.5);
        // a hotter room is still taken off, and no estimate means the baseline's room
        assert_eq!(room_for(Some(&done), Some(27.0), 24.0), 27.0);
        assert_eq!(room_for(Some(&done), None, 24.0), 21.5);
        // one still being built takes the estimate as it is; one from before any estimate the set room
        assert_eq!(room_for(Some(&b(false, 215.0, 10.0)), Some(13.0), 24.0), 13.0);
        assert_eq!(room_for(Some(&b(true, 0.0, 0.0)), Some(13.0), 24.0), 24.0);
        assert_eq!(room_for(None, None, 24.0), 24.0);
    }
}
