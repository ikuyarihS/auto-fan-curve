//! Profiles, auto rules, fan-control.json and the hard ceiling.

use super::*;

#[derive(Clone, Debug, Default)]
pub struct Role {
    pub shift: f64,
    pub offset: f64,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub curve: Option<Curve>,
}
#[derive(Clone, Debug)]
pub struct Prof {
    pub name: String,
    pub cpu: f64,
    pub gpu: f64,
    pub board: f64,
    pub learn: bool,
    pub up: f64,
    pub down: f64,
    pub radiator: Role,
    pub case: Role,
    pub laptop: Role,
    pub pump_fixed: Option<i32>,
}
#[derive(Clone, Debug)]
pub struct Rule {
    pub profile: String,
    pub processes: Vec<String>,
    pub gpu_load: Option<f64>,
}
#[derive(Clone, Debug)]
pub struct HealthCfg {
    pub enabled: bool,
    pub persist_h: f64,
    pub clear_h: f64,
    pub base_h: f64,
    pub base_min: f64,
    pub fan_drop: f64,
    pub pump_drop: f64,
    pub rise_c: f64,
    pub base_days: f64,
}
/// every profile key of fan-curve.json as it is in force
#[derive(Clone, Debug)]
pub struct ProfCfg {
    pub profiles: Vec<Prof>,
    pub default: String,
    pub auto_on: bool,
    pub rules: Vec<Rule>,
    pub hold_sec: f64,
    pub every_sec: f64,
    pub load_sec: f64,
    pub ceil_c: f64,
    pub gpu_ceil_c: f64,
    pub release_c: f64,
    pub learning: bool,
    pub tlog_every: f64,
    pub tlog_max_kb: f64,
    pub health: HealthCfg,
}

/// a number key held inside lo..hi; None when absent or not a number
pub fn pnum(o: &J, k: &str, lo: f64, hi: f64) -> Option<f64> {
    o.get(k).num().map(|v| v.min(hi).max(lo))
}
/// a profile's own curve: 2 to 16 points, temps 0..120 rising, values inside lo..hi never falling
pub fn pcurve(c: &J, lo: f64, hi: f64) -> Option<Curve> {
    if !c.is_arr() {
        return None;
    }
    let mut out: Curve = vec![];
    for p in c.arr() {
        let (t, v) = match p.arr() {
            [a, b] => (a.num()?, b.num()?),
            _ => return None,
        };
        if !(0.0..=120.0).contains(&t) || v < lo || v > hi {
            return None;
        }
        if out.last().is_some_and(|q| t <= q.0 || v < q.1) {
            return None;
        }
        out.push((t, v));
    }
    (2..=16).contains(&out.len()).then_some(out)
}
fn role(r: &J, rpm: bool) -> Role {
    let (o, lo, hi) = if rpm { ("Rpm", 500.0, 10000.0) } else { ("Pct", 0.0, 100.0) };
    let ol = if rpm { 3000.0 } else { 50.0 };
    Role {
        shift: pnum(r, "shiftC", -20.0, 20.0).unwrap_or(0.0),
        offset: pnum(r, &format!("offset{o}"), -ol, ol).unwrap_or(0.0),
        min: pnum(r, &format!("min{o}"), lo, hi),
        max: pnum(r, &format!("max{o}"), lo, hi),
        curve: pcurve(r.get("curve"), lo, hi),
    }
}
pub fn profile(name: &str, p: &J) -> Prof {
    let fx = p.get("pump").get("fixedPct").num().filter(|v| *v == v.floor() && (60.0..=100.0).contains(v)).map(|v| v as i32);
    Prof {
        name: name.into(),
        cpu: pnum(p, "cpuTargetC", 40.0, 95.0).unwrap_or(75.0),
        gpu: pnum(p, "gpuTargetC", 40.0, 95.0).unwrap_or(78.0),
        board: pnum(p, "boardTargetC", 30.0, 90.0).unwrap_or(55.0),
        learn: p.get("learn").is_null() || is_true(p.get("learn")),
        up: pnum(p, "learnUpPct", 0.0, 50.0).unwrap_or(10.0),
        down: pnum(p, "learnDownPct", 0.0, 50.0).unwrap_or(10.0),
        radiator: role(p.get("radiator"), false),
        case: role(p.get("case"), false),
        laptop: role(p.get("laptop"), true),
        pump_fixed: fx,
    }
}
pub fn builtins() -> Vec<(String, J)> {
    vec![
        (
            "Quiet".into(),
            obj! { "cpuTargetC" => 85, "gpuTargetC" => 80, "boardTargetC" => 60, "learnUpPct" => 10, "learnDownPct" => 15,
                "radiator" => obj!{ "shiftC" => 5, "offsetPct" => -5, "maxPct" => 75 }, "case" => obj!{ "shiftC" => 5, "offsetPct" => -10, "maxPct" => 70 },
                "laptop" => obj!{ "shiftC" => 5, "offsetRpm" => -300, "maxRpm" => 4200 } },
        ),
        ("Balanced".into(), obj! { "cpuTargetC" => 75, "gpuTargetC" => 78, "boardTargetC" => 55, "learnUpPct" => 10, "learnDownPct" => 10 }),
        (
            "Cool".into(),
            obj! { "cpuTargetC" => 75, "gpuTargetC" => 70, "boardTargetC" => 50, "learnUpPct" => 20, "learnDownPct" => 5,
                "radiator" => obj!{ "shiftC" => -5, "offsetPct" => 10, "minPct" => 45 }, "case" => obj!{ "shiftC" => -5, "offsetPct" => 10, "minPct" => 45 },
                "pump" => obj!{ "fixedPct" => 100 }, "laptop" => obj!{ "shiftC" => -5, "offsetRpm" => 400 } },
        ),
        (
            "Game".into(),
            obj! { "cpuTargetC" => 75, "gpuTargetC" => 75, "boardTargetC" => 55, "learnUpPct" => 15, "learnDownPct" => 5,
                "radiator" => obj!{ "shiftC" => -3, "offsetPct" => 5, "minPct" => 50 }, "case" => obj!{ "shiftC" => -3, "offsetPct" => 5, "minPct" => 55 },
                "pump" => obj!{ "fixedPct" => 100 }, "laptop" => obj!{ "offsetRpm" => 200, "minRpm" => 3500 } },
        ),
    ]
}
/// the games of the built-in auto rule (twins: fan-curve.ps1 Get-DefaultAutoRules, app/Profiles.cs DefaultGameProcesses)
pub const GAMES: [&str; 17] = [
    "PathOfExile*", "cs2", "dota2", "VALORANT-Win64-Shipping", "FortniteClient-Win64-Shipping", "r5apex*", "eldenring", "Cyberpunk2077", "bg3*", "GTA5", "RDR2", "witcher3", "Overwatch", "Diablo IV", "helldivers2",
    "HeroesOfTheStorm_x64", "HeroesOfTheStorm",
];

/// PowerShell's -like, any case; None when the pattern itself is broken (an unbalanced [)
pub fn like(name: &str, pat: &str) -> Option<bool> {
    #[derive(Debug)]
    enum E {
        Star,
        Any,
        C(char),
        Set(Vec<(char, char)>),
    }
    let low = |c: char| c.to_lowercase().next().unwrap_or(c);
    let p: Vec<char> = pat.chars().collect();
    let mut e = vec![];
    let mut i = 0;
    while i < p.len() {
        match p[i] {
            '`' if i + 1 < p.len() => {
                i += 1;
                e.push(E::C(low(p[i])));
            }
            '*' => e.push(E::Star),
            '?' => e.push(E::Any),
            '[' => {
                let end = p[i + 1..].iter().position(|c| *c == ']')? + i + 1;
                let mut s = vec![];
                let mut k = i + 1;
                while k < end {
                    if k + 2 < end && p[k + 1] == '-' {
                        s.push((low(p[k]), low(p[k + 2])));
                        k += 3;
                    } else {
                        s.push((low(p[k]), low(p[k])));
                        k += 1;
                    }
                }
                e.push(E::Set(s));
                i = end;
            }
            c => e.push(E::C(low(c))),
        }
        i += 1;
    }
    let n: Vec<char> = name.chars().map(low).collect();
    let (mut a, mut b, mut star, mut mark) = (0, 0, None, 0);
    while a < n.len() {
        let hit = match e.get(b) {
            Some(E::Star) => {
                star = Some(b);
                mark = a;
                b += 1;
                continue;
            }
            Some(E::Any) => true,
            Some(E::C(c)) => *c == n[a],
            Some(E::Set(s)) => s.iter().any(|r| r.0 <= n[a] && n[a] <= r.1),
            None => false,
        };
        if hit {
            a += 1;
            b += 1;
        } else if let Some(s) = star {
            mark += 1;
            a = mark;
            b = s + 1;
        } else {
            return Some(false);
        }
    }
    Some(e[b..].iter().all(|x| matches!(x, E::Star)))
}

/// the profile keys of a config; `log` gets a line per value that is not usable
pub fn read_cfg(c: &J, log: &mut dyn FnMut(String)) -> ProfCfg {
    let mut m = builtins();
    for (k, v) in c.get("profiles").entries() {
        let nm = k.trim();
        if nm.is_empty() || !v.is_obj() {
            continue;
        }
        match m.iter_mut().find(|x| x.0.eq_ignore_ascii_case(nm)) {
            Some(x) => x.1 = v.clone(),
            None => m.push((nm.into(), v.clone())),
        }
        for r in ["radiator", "case", "laptop"] {
            let pr = v.get(r);
            let (lo, hi) = if r == "laptop" { (500.0, 10000.0) } else { (0.0, 100.0) };
            if pr.truthy() && !pr.get("curve").is_null() && pcurve(pr.get("curve"), lo, hi).is_none() {
                log(format!("profile {nm}: the {r} curve is not valid (2 to 16 [temp, value] points, temps rising, values never falling): ignored, the fan's own curve runs"));
            }
        }
    }
    let profiles: Vec<Prof> = m.iter().map(|(k, v)| profile(k, v)).collect();
    let find = |n: &str| profiles.iter().find(|p| !n.is_empty() && p.name.eq_ignore_ascii_case(n.trim())).map(|p| p.name.clone());
    let d = c.get("profile").text();
    let hit = find(&d);
    if !d.is_empty() && hit.is_none() {
        log(format!("profile: {d} (fan-curve.json \"profile\") is not a profile: Balanced is the default"));
    }
    let a = c.get("autoProfile");
    let def = J::Arr(vec![obj! { "profile" => "Game", "gpuLoadPct" => 85, "processes" => GAMES.iter().map(|g| J::from(*g)).collect::<Vec<_>>() }]);
    let src = if a.truthy() && !a.get("rules").is_null() { a.get("rules") } else { &def };
    let mut rules = vec![];
    let mut bad = vec![];
    for r in src.items() {
        if !r.truthy() {
            continue;
        }
        let Some(ph) = find(&r.get("profile").text()) else {
            log(format!("profile: auto rule for {} skipped (no such profile)", r.get("profile").text()));
            continue;
        };
        let mut pr = vec![];
        for p in r.get("processes").items() {
            let t = crate::win::bare(p.text().trim());
            if t.is_empty() {
                continue;
            }
            if like("x", &t).is_some() {
                pr.push(t);
            } else {
                pr.push(t.chars().flat_map(|c| if "*?[]".contains(c) { vec!['`', c] } else { vec![c] }).collect());
                bad.push(t);
            }
        }
        rules.push(Rule { profile: ph, processes: pr, gpu_load: pnum(r, "gpuLoadPct", 1.0, 100.0) });
    }
    for b in bad {
        log(format!("profile: auto rule process {b} is not a valid wildcard ([ ] unbalanced): matched as plain text"));
    }
    let on = |v: &J| v.is_null() || is_true(v);
    let mut te = pnum(c, "thermalLogEverySec", 0.0, 3600.0).unwrap_or(10.0);
    if te > 0.0 && te < 3.0 {
        te = 3.0;
    }
    let h = c.get("health");
    ProfCfg {
        default: hit.unwrap_or("Balanced".into()),
        auto_on: !a.truthy() || on(a.get("enabled")),
        rules,
        hold_sec: pnum(a, "holdSec", 0.0, 3600.0).unwrap_or(60.0),
        every_sec: pnum(a, "everySec", 2.0, 60.0).unwrap_or(5.0),
        load_sec: pnum(a, "loadSec", 0.0, 600.0).unwrap_or(20.0),
        ceil_c: pnum(c, "hardCeilingC", 60.0, 100.0).unwrap_or(85.0),
        gpu_ceil_c: pnum(c, "gpuCeilingC", 60.0, 100.0).unwrap_or(87.0),
        release_c: pnum(c, "ceilingReleaseC", 1.0, 20.0).unwrap_or(5.0),
        learning: on(c.get("learning")),
        tlog_every: te,
        tlog_max_kb: pnum(c, "thermalLogMaxKB", 1.0, 102400.0).unwrap_or(4096.0),
        health: HealthCfg {
            enabled: !h.truthy() || on(h.get("enabled")),
            persist_h: pnum(h, "persistHours", 0.01, 168.0).unwrap_or(4.0),
            clear_h: pnum(h, "clearHours", 0.01, 168.0).unwrap_or(1.0),
            base_h: pnum(h, "baselineHours", 0.0, 720.0).unwrap_or(24.0),
            base_min: pnum(h, "baselineMinutes", 1.0, 10000.0).unwrap_or(30.0),
            fan_drop: pnum(h, "fanDropPct", 3.0, 80.0).unwrap_or(10.0),
            pump_drop: pnum(h, "pumpDropPct", 3.0, 80.0).unwrap_or(10.0),
            rise_c: pnum(h, "thermalRiseC", 1.0, 30.0).unwrap_or(5.0),
            base_days: pnum(h, "baselineDays", 1.0, 3650.0).unwrap_or(30.0),
        },
        profiles,
    }
}
/// $v -eq $true as PowerShell compares it
pub fn is_true(v: &J) -> bool {
    match v {
        J::Bool(b) => *b,
        J::Num(n, _) => *n == 1.0,
        J::Str(s) => s.eq_ignore_ascii_case("true"),
        _ => false,
    }
}

/// -ListProfiles
pub fn list_json(p: &ProfCfg) -> J {
    let curve = |c: &Option<Curve>| c.as_ref().map(curve_json);
    let role = |r: &Role| obj! { "shiftC" => r.shift, "offset" => r.offset, "min" => r.min, "max" => r.max, "curve" => curve(&r.curve) };
    let ps = p
        .profiles
        .iter()
        .map(|x| {
            (
                x.name.clone(),
                obj! { "name" => &x.name, "cpuTargetC" => x.cpu, "gpuTargetC" => x.gpu, "boardTargetC" => x.board, "learn" => x.learn, "learnUpPct" => x.up, "learnDownPct" => x.down,
                    "radiator" => role(&x.radiator), "case" => role(&x.case), "laptop" => role(&x.laptop), "pumpFixedPct" => x.pump_fixed },
            )
        })
        .collect();
    obj! { "defaultProfile" => &p.default, "profiles" => J::Obj(ps),
        "auto" => obj!{ "enabled" => p.auto_on, "rules" => rules_json(p), "holdSec" => p.hold_sec, "everySec" => p.every_sec, "loadSec" => p.load_sec },
        "hardCeilingC" => p.ceil_c, "gpuCeilingC" => p.gpu_ceil_c, "ceilingReleaseC" => p.release_c, "learning" => p.learning,
        "thermalLogEverySec" => p.tlog_every, "thermalLogMaxKB" => p.tlog_max_kb }
}
pub fn rules_json(p: &ProfCfg) -> Vec<J> {
    p.rules.iter().map(|r| obj! { "profile" => &r.profile, "processes" => r.processes.iter().map(J::from).collect::<Vec<_>>(), "gpuLoadPct" => r.gpu_load }).collect()
}

/// fan-control.json, the app's live choices
#[derive(Clone, Debug)]
pub struct Control {
    pub pin: Option<String>,
    pub learning: bool,
    pub pins: Map<i32>,
    pub pin_rpm: Option<f64>,
    pub reset_at: String,
    pub auto_update: bool,
}
impl Default for Control {
    fn default() -> Self {
        Control { pin: None, learning: true, pins: Map::new(), pin_rpm: None, reset_at: String::new(), auto_update: false }
    }
}

impl Engine {
    pub fn read_profiles(&mut self, c: &J) {
        let mut lines = vec![];
        self.pc = read_cfg(c, &mut |s| lines.push(s));
        for l in lines {
            self.log(&l);
        }
    }
    pub fn update_profile_config(&mut self) {
        if self.sim && !self.opt.has_config {
            return;
        }
        let Some(t) = files::mtime(&self.cfg_path) else { return };
        if t == self.prof_time {
            return;
        }
        let raw = match files::read(&self.cfg_path).and_then(|t| J::parse(&t)) {
            Ok(r) => r,
            Err(e) => {
                if self.prof_bad != e {
                    self.log(&format!("profile: fan-curve.json unreadable, the last good profiles stay: {e}"));
                    self.prof_bad = e;
                }
                return;
            }
        };
        self.prof_time = t;
        self.prof_bad.clear();
        if !raw.is_obj() {
            return;
        }
        self.read_profiles(&raw);
        self.limit_trims();
        let p = &self.pc;
        let line = format!(
            "profile: settings read: profiles {}; default {}; auto {}; ceiling CPU {} C, GPU {} C; learning {}",
            p.profiles.iter().map(|x| x.name.as_str()).collect::<Vec<_>>().join(", "),
            p.default,
            if p.auto_on { format!("on ({})", p.rules.iter().map(|r| r.profile.as_str()).collect::<Vec<_>>().join(", ")) } else { "off".into() },
            net::g(p.ceil_c),
            net::g(p.gpu_ceil_c),
            if p.learning { "on" } else { "off" }
        );
        self.log(&line);
    }
    fn read_control(&mut self) {
        if self.sim && !self.opt.has_config {
            return;
        }
        let Some(t) = files::mtime(&self.ctl_path) else {
            if !self.ctl_path.exists() && self.ctl_time != 0 {
                self.ctl_time = 0;
                self.ctl = Control { reset_at: std::mem::take(&mut self.ctl.reset_at), ..Default::default() };
                self.log("control: fan-control.json removed: no pins, learning on");
            }
            return;
        };
        if t == self.ctl_time {
            return;
        }
        let raw = match files::read(&self.ctl_path).and_then(|t| J::parse(&t)).and_then(|j| if j.is_obj() { Ok(j) } else { Err("not a JSON object".into()) }) {
            Ok(r) => r,
            Err(e) => {
                if self.ctl_bad != e {
                    self.log(&format!("control: fan-control.json unreadable, the last settings stay: {e}"));
                    self.ctl_bad = e;
                }
                return;
            }
        };
        self.ctl_time = t;
        self.ctl_bad.clear();
        let mut n = Control::default();
        if let Some(p) = raw.get("pin").str().map(str::trim).filter(|p| !p.is_empty()) {
            n.pin = Some(p.into());
        }
        if !raw.get("learning").is_null() {
            n.learning = is_true(raw.get("learning"));
        }
        for (k, v) in raw.get("pins").entries() {
            if let Some(v) = v.num() {
                n.pins.set(k, net::rint(v.clamp(20.0, 100.0)) as i32);
            }
        }
        n.pin_rpm = pnum(&raw, "pinRpm", 500.0, 10000.0);
        if raw.get("resetLearnAt").truthy() {
            n.reset_at = raw.get("resetLearnAt").text();
        }
        n.auto_update = is_true(raw.get("autoUpdate"));
        let mut ps: Vec<_> = n.pins.0.clone();
        ps.sort_by_key(|x| x.0.to_lowercase());
        self.log(&format!(
            "control: pin {}; learning {}; fan pins {}{}",
            n.pin.as_deref().unwrap_or("none"),
            if n.learning { "on" } else { "off" },
            if ps.is_empty() { "none".into() } else { ps.iter().map(|(k, v)| format!("{k}={v}%")).collect::<Vec<_>>().join(", ") },
            n.pin_rpm.map(|r| format!("; laptop fan pinned at {} rpm", net::g(r))).unwrap_or_default()
        ));
        let reset = n.reset_at.clone();
        self.ctl = n;
        if !reset.is_empty() && !reset.eq_ignore_ascii_case(&self.learn.reset_at) {
            self.reset_learning(&reset);
        }
    }
    /// running process names and the GPU load
    fn load_now(&mut self) -> (Vec<String>, Option<f64>) {
        if self.sim || self.sim_ld.is_some() {
            let rows = self.sim_ld.as_ref().map(|s| s.get("load").items()).unwrap_or_default();
            if rows.is_empty() {
                return (vec![], None);
            }
            let r = rows[self.sim_poll.min(rows.len() - 1)];
            return (r.get("processes").items().iter().filter(|p| p.truthy()).map(|p| win::bare(&p.text())).collect(), r.get("gpuLoad").num());
        }
        (win::processes().into_iter().filter(|p| p.0 != 0).map(|p| win::bare(&p.2)).collect(), self.gpu_load)
    }
    pub fn select_profile(&mut self, now: T) {
        self.read_control();
        let mut name = None;
        let mut why = String::new();
        if let Some(p) = self.ctl.pin.clone() {
            if let Some(h) = self.find_profile(&p) {
                name = Some(h);
                why = "pinned (app, tray, hotkey or command line)".into();
            } else if self.pin_warn != p {
                self.log(&format!("control: pin {p} is not a profile: ignored"));
                self.pin_warn = p;
            }
        }
        let auto = self.pc.auto_on && !self.pc.rules.is_empty();
        if name.is_none() && auto {
            if self.sim_ld.is_some() || now.since(self.auto_at) >= self.pc.every_sec {
                self.auto_at = now;
                let (procs, load) = self.load_now();
                // a load that is not read any more goes on counting, as a temp does
                let load = hotter(self.see(GPU_LOAD, load), self.load_other);
                let mut hit = None;
                for (i, r) in self.pc.rules.iter().enumerate() {
                    if let Some(p) = procs.iter().find(|p| r.processes.iter().any(|w| like(p, w) == Some(true))) {
                        hit = Some((r.profile.clone(), format!("auto: {p}.exe is running"), 1));
                        break;
                    }
                    match (r.gpu_load, load) {
                        (Some(l), Some(g)) if g >= l => {
                            let s = match self.load_since.iter().find(|x| x.0 == i) {
                                Some(x) => x.1,
                                None => {
                                    self.load_since.push((i, now));
                                    now
                                }
                            };
                            if now.since(s) >= self.pc.load_sec {
                                hit = Some((r.profile.clone(), format!("auto: GPU load {}% (at or over {}% for {} s)", net::n(g, 0), net::n(l, 0), net::n(self.pc.load_sec, 0)), 2));
                                break;
                            }
                        }
                        _ => self.load_since.retain(|x| x.0 != i),
                    }
                }
                if hit.is_some() {
                    self.auto_hit = hit;
                    self.auto_until = now.plus(self.pc.hold_sec);
                    self.auto_held = false;
                } else if self.auto_hit.is_some() && now >= self.auto_until {
                    self.auto_hit = None;
                } else if self.auto_hit.is_some() {
                    self.auto_held = true;
                }
            }
            if let Some((p, w, kind)) = &self.auto_hit {
                name = Some(p.clone());
                why = w.clone();
                if self.auto_held {
                    let s = if *kind == 1 { why.replace(" is running", " stopped") } else { "auto: GPU load dropped".into() };
                    why = format!("{s}; held until {} (holdSec {} s)", self.clock(self.auto_until).hms(), net::n(self.pc.hold_sec, 0));
                }
            }
        }
        let name = name.unwrap_or_else(|| {
            why = if auto { "default (fan-curve.json \"profile\"; no auto rule matches)".into() } else { "default (fan-curve.json \"profile\")".into() };
            self.pc.default.clone()
        });
        if !name.eq_ignore_ascii_case(&self.prof_name) {
            self.log(&format!("profile: {} -> {name} ({why})", if self.prof_name.is_empty() { "start" } else { &self.prof_name }));
            for lr in self.hdrs.iter_mut().filter_map(|h| h.lr.as_mut()).chain(self.lap_lr.as_mut()) {
                lr.stop_walk();
            }
        }
        self.prof_name = name;
        self.prof_why = why;
    }
    pub fn find_profile(&self, n: &str) -> Option<String> {
        self.pc.profiles.iter().find(|p| p.name.eq_ignore_ascii_case(n.trim())).map(|p| p.name.clone())
    }
    /// the active profile
    pub fn prof(&self) -> Option<&Prof> {
        self.pc.profiles.iter().find(|p| p.name == self.prof_name)
    }

    /// the hard ceiling: over every profile, pin and trim. What fires it and what ends it:
    ///   CPU or GPU at or over its limit (2 polls, or the average): a real reading of that sensor under the release line
    ///   no CPU temp for 2 polls: a CPU reading; no temp at all: a reading, and one of each sensor that was over its limit
    /// A sensor that fired it, or read at or over its limit while it held (hot_cpu, hot_gpu), holds it however long it is
    /// not read: a helper that hangs, fails or returns nothing never ends a ceiling
    /// With several sensors of a kind each one that caused it (Part.hot) has to read under the line itself; meanwhile the
    /// kind counts as not read
    pub fn update_ceiling(&mut self, cpu: Option<f64>, gpu: Option<f64>) {
        let was = self.ceil;
        let (max_c, max_g) = (cpu, gpu);
        let (hc, hg) = (self.holds(false), self.holds(true));
        let (cpu, gpu) = (cpu.filter(|_| hc.is_none()), gpu.filter(|_| hg.is_none()));
        if cpu.is_some() {
            self.cpu_seen = true;
            self.cpu_null = 0;
            self.cpu_last = cpu;
        } else {
            self.cpu_null += 1;
        }
        if gpu.is_some() {
            self.gpu_null = 0;
            self.gpu_last = gpu;
            self.gpu_lost = None;
        } else {
            self.gpu_null += 1;
            self.gpu_lost = self.gpu_lost.or(Some(self.now()));
        }
        if let Some((v, _)) = hc {
            (self.cpu_last, self.hot_cpu) = (Some(v), true);
        }
        if let Some((v, t)) = hg {
            (self.gpu_last, self.gpu_lost, self.hot_gpu) = (Some(v), t, true);
        }
        if let Some(c) = cpu {
            self.over_cpu = if c >= self.pc.ceil_c { self.over_cpu + 1 } else { 0 };
        }
        if let Some(g) = gpu {
            self.over_gpu = if g >= self.pc.gpu_ceil_c { self.over_gpu + 1 } else { 0 };
        }
        let n = self.cfg.get("avgSamples").dbl().map(net::rint).unwrap_or(4.0).max(2.0) as usize;
        let avg = |h: &mut Vec<Option<f64>>, v| {
            h.push(v);
            while h.len() > n {
                h.remove(0);
            }
            let k: Vec<f64> = h.iter().flatten().copied().collect();
            (!k.is_empty()).then(|| k.iter().sum::<f64>() / k.len() as f64)
        };
        let (ca, ga) = (avg(&mut self.hist_cpu, cpu), avg(&mut self.hist_gpu, gpu));
        self.ceil_released = false;
        let trig = |what: &str, v: Option<f64>, a: Option<f64>, run: i32, lim: f64| -> String {
            if let (Some(v), true) = (v, run >= 2) {
                return format!("{what} {} C at or over {} C for {run} polls in a row", net::f1(v), net::h1(lim));
            }
            match a {
                Some(a) if a >= lim => format!("{what} average {} C at or over {} C", net::f1(a), net::h1(lim)),
                _ => String::new(),
            }
        };
        let mut why = trig("CPU", cpu, ca, self.over_cpu, self.pc.ceil_c);
        let gt = trig("GPU", gpu, ga, self.over_gpu, self.pc.gpu_ceil_c);
        let (c_line, g_line) = (self.pc.ceil_c - self.pc.release_c, self.pc.gpu_ceil_c - self.pc.release_c);
        let hot = |was: bool, last: Option<f64>, line: f64, lim: f64, fired: bool| last.is_some_and(|l| l >= line && (was || fired || (self.ceil && l >= lim)));
        (self.hot_cpu, self.hot_gpu) = (hot(self.hot_cpu, self.cpu_last, c_line, self.pc.ceil_c, !why.is_empty()), hot(self.hot_gpu, self.gpu_last, g_line, self.pc.gpu_ceil_c, !gt.is_empty()));
        let (c_lim, g_lim, c_fired, g_fired) = (self.pc.ceil_c, self.pc.gpu_ceil_c, !why.is_empty(), !gt.is_empty());
        for p in &mut self.parts {
            let (line, lim, fired, top) = if p.gpu { (g_line, g_lim, g_fired, max_g) } else { (c_line, c_lim, c_fired, max_c) };
            p.hot = p.last >= line && (p.hot || (was || fired) && p.last >= lim || fired && p.v.is_some() && p.v == top);
        }
        if why.is_empty() {
            why = gt;
        }
        if why.is_empty() && self.cpu_seen && self.cpu_null >= 2 {
            why = format!("sensor loss: no CPU temp for {} polls", self.cpu_null);
        } else if why.is_empty() && cpu.is_none() && gpu.is_none() {
            why = "sensor loss: no temperature".into();
        }
        let mut loss = why.starts_with("sensor loss");
        if why.is_empty() && self.ceil {
            let cv = cpu.or(if self.cpu_null < 2 { self.ceil_cpu_last } else { None });
            let gv = gpu.or(if self.gpu_null < 2 { self.ceil_gpu_last } else { None });
            let ok = |v: Option<f64>, line: f64, hot: bool| v.map_or(!hot, |v| v < line);
            if !(ok(cv, c_line, self.hot_cpu) && ok(gv, g_line, self.hot_gpu)) {
                why = self.ceil_why.clone();
            }
            if gpu.is_none() && self.hot_gpu && self.gpu_null >= 2 {
                loss = true;
                why = format!(
                    "no GPU temp since {}, last read {} C (limit {} C): held until it reads under {} C",
                    self.gpu_lost.map(|t| t.hms()).unwrap_or_default(), self.gpu_last.map(net::f1).unwrap_or_default(), net::h1(self.pc.gpu_ceil_c), net::h1(g_line)
                );
            }
        }
        if self.ceil && loss && !self.ceil_loss {
            self.log(&format!("ceiling: still on, {why}"));
        }
        self.ceil_loss = loss;
        if !why.is_empty() && !self.ceil {
            self.tp_emergency();
            let does = if self.fan == "thinkpad" { "the ThinkPad's firmware runs the fan" } else if !self.razer_has().is_empty() { "full speed is tried, the fan did not take a speed before" } else { "every driven fan at full speed" };
            self.log(&format!("ceiling: {why}: {does} (profile, pins and learning set aside)"));
        } else if why.is_empty() && self.ceil {
            self.log(&format!("ceiling: released (temps {} C under the limits); back to profile {}, the fans straight back to their curve", net::h1(self.pc.release_c), self.prof_name));
            self.ceil_released = true;
        }
        self.ceil = !why.is_empty();
        if self.ceil {
            self.ceil_why = why;
            self.ceil_cpu_last = cpu.or(self.ceil_cpu_last);
            self.ceil_gpu_last = gpu.or(self.ceil_gpu_last);
        } else {
            self.ceil_cpu_last = None;
            self.ceil_gpu_last = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wildcards() {
        for (n, p, w) in [("cs2", "CS2", true), ("PathOfExileSteam", "PathOfExile*", true), ("cs22", "cs2", false), ("a1", "a[0-9]", true), ("a[1", "a`[1", true), ("xay", "?a?", true), ("abcab", "*ab", true)] {
            assert_eq!(like(n, p), Some(w), "{n} {p}");
        }
        assert_eq!(like("x", "MyGame[x64"), None);
    }
}
