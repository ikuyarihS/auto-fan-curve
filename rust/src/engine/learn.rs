//! The learner: trims per profile and fan, floors, settle times, the sensitivity table (fan-learn.json). The rules and
//! why they are this way: HOW-TO-TUNE.md and the comments above Step-Learn in fan-curve.ps1.

use super::*;

const RETARGET_SEC: f64 = 300.0;
const RETARGET_C: f64 = 1.0;
const SUSTAIN_SEC: f64 = 30.0;
const HARD_SEC: f64 = 20.0;
const HARD_C: f64 = 3.0;
const HARD_MIN_N: usize = 3;
const FLOOR_SEC: f64 = 1800.0;
const QUIET_C: f64 = 2.0;
const IDLE_SEC: f64 = 600.0;
const IDLE_C: f64 = 6.0;

/// what was learned (fan-learn.json)
#[derive(Default, Clone, Debug)]
pub struct Learned {
    pub trims: Map<Map<f64>>,
    pub sens: Map<Map<(f64, i32)>>,
    pub tau: Map<f64>,
    pub floors: Map<Map<f64>>,
    pub targets: Map<Map<Map<f64>>>,
    pub reset_at: String,
}
struct Win {
    at: T,
    temp: f64,
    pct: f64,
    err: Option<f64>,
    src: Vec<(String, f64)>,
    lost: bool,
}
/// one fan's learner between polls
pub struct Learn {
    pub gain: Option<f64>,
    win: Vec<Win>,
    last_pct: Option<f64>,
    change_at: Option<T>,
    err_sum: f64,
    err_n: i32,
    step_at: Option<T>,
    pub why: String,
    tsig: Option<String>,
    back_n: i32,
    back_at: Option<T>,
    quiet_from: Option<T>,
    idle_from: Option<T>,
    fast_from: Option<T>,
    fast_at: Option<T>,
    /// the profile the fast walk belongs to
    fast_prof: String,
    /// percent a fast step took off the trim, still to be taken off the percent held
    pub ease: f64,
}
impl Learn {
    pub fn new() -> Learn {
        Learn {
            gain: None,
            win: vec![],
            last_pct: None,
            change_at: None,
            err_sum: 0.0,
            err_n: 0,
            step_at: None,
            why: "collecting the first samples".into(),
            tsig: None,
            back_n: 0,
            back_at: None,
            quiet_from: None,
            idle_from: None,
            fast_from: None,
            fast_at: None,
            fast_prof: String::new(),
            ease: 0.0,
        }
    }
    /// (lowest, mean) error of the samples of the last `sec` seconds and at least the newest `min_n`; None until the
    /// readings reach back that far
    fn sustained(&self, now: T, sec: f64, min_n: usize) -> Option<(f64, f64)> {
        if self.win.len() < min_n || now.since(self.win[0].at) < sec {
            return None;
        }
        let mut from = self.win.len() - min_n;
        if let Some(i) = self.win.iter().position(|w| now.since(w.at) <= sec + 0.001) {
            from = from.min(i);
        }
        let e: Vec<f64> = self.win[from..].iter().filter_map(|w| w.err).collect();
        if e.is_empty() {
            return None;
        }
        Some((e.iter().copied().fold(f64::MAX, f64::min), e.iter().sum::<f64>() / e.len() as f64))
    }
    /// the fast walk down after a raised target ends here, with what it still wanted to take off
    pub fn stop_walk(&mut self) {
        self.fast_from = None;
        self.ease = 0.0;
    }
    fn restart(&mut self, now: T) {
        self.err_sum = 0.0;
        self.err_n = 0;
        self.step_at = Some(now);
    }
}
/// the step back of a trim under 0 on an overshoot, in proportion to how far and how long it is over
fn back_step(trim: f64, over: f64, n: i32) -> f64 {
    let o = net::rd(over, 1).max(0.0);
    let part = (o * (1 + n.max(0)) as f64 / HARD_C).min(1.0);
    let s = o.ceil().max(1.0).max(net::rd(-trim * part, 6).ceil());
    s.min(-trim).max(0.0)
}
fn sens_key(load: Option<f64>, pct: f64, add: i32) -> String {
    let lb = load.map(|l| ((l / 20.0).floor() * 20.0).to_string()).unwrap_or("na".into());
    format!("{lb}|{}", net::away(pct / 10.0) as i32 * 10 + add)
}
pub fn load_bin(load: f64) -> String {
    ((load / 20.0).floor() * 20.0).to_string()
}

impl Engine {
    pub fn read_learn_file(&mut self) {
        if !self.learn_path.exists() {
            self.log("learn: no fan-learn.json yet: learning starts fresh");
            return;
        }
        let j = match files::read(&self.learn_path).and_then(|t| J::parse(&t)).and_then(|j| if j.is_null() || j.is_arr() { Err("not a JSON object".into()) } else { Ok(j) }) {
            Ok(j) => j,
            Err(e) => {
                self.log(&format!("learn: fan-learn.json unreadable ({e}): learning starts fresh; the file is kept as fan-learn.json.bad"));
                // moved aside when there is something to write in its place: nobody knows yet whether this run sets a fan
                self.learn_bad = true;
                if self.sim {
                    self.learn_aside();
                }
                return;
            }
        };
        let mut l = Learned { reset_at: j.get("resetAt").text(), ..Default::default() };
        for (p, v) in j.get("trims").entries() {
            let m = l.trims.at(p);
            for (f, x) in v.entries() {
                if let Some(x) = x.num() {
                    m.set(f, x.clamp(-50.0, 50.0));
                }
            }
        }
        for (f, v) in j.get("sens").entries() {
            let m = l.sens.at(f);
            for (b, x) in v.entries() {
                if let [a, n] = x.arr() {
                    if let (Some(a), Some(n)) = (a.num(), n.num()) {
                        m.set(b, (a, net::rint(n) as i32));
                    }
                }
            }
        }
        for (f, x) in j.get("tau").entries() {
            if let Some(x) = x.num().filter(|x| (0.0..=300.0).contains(x)) {
                l.tau.set(f, x);
            }
        }
        for (p, v) in j.get("targets").entries() {
            let m = l.targets.at(p);
            for (f, x) in v.entries() {
                let mut t = Map::new();
                for (k, c) in x.entries() {
                    if let Some(c) = c.num() {
                        t.set(k, c);
                    }
                }
                if !t.0.is_empty() {
                    m.set(f, t);
                }
            }
        }
        let mut no_target = 0;
        for (p, v) in j.get("floors").entries() {
            let m = l.floors.at(p);
            for (f, x) in v.entries() {
                if let Some(x) = x.num() {
                    if l.targets.get(p).and_then(|t| t.get(f)).is_none() {
                        no_target += 1;
                        continue;
                    }
                    m.set(f, x.clamp(-50.0, 0.0));
                }
            }
        }
        self.log(&format!(
            "learn: fan-learn.json read: {} trim(s), {} fan(s) with a sensitivity table, {} floor(s)",
            l.trims.0.iter().map(|x| x.1 .0.len()).sum::<usize>(),
            l.sens.0.len(),
            l.floors.0.iter().map(|x| x.1 .0.len()).sum::<usize>()
        ));
        if no_target > 0 {
            self.log(&format!("learn: {no_target} floor(s) from an older version dropped (no target on record for them): learned again"));
        }
        self.learn = l;
    }
    fn learn_aside(&mut self) {
        if std::mem::take(&mut self.learn_bad) {
            let _ = files::move_over(&self.learn_path, &files::with_ext(&self.learn_path, ".bad"));
        }
    }
    /// The one place that touches fan-learn.json. Only a run that has set a fan itself does, and not once it has left it to
    /// somebody else: whoever just watches never changes what the driving program learned, a cut trim, a reset asked for and
    /// a file that cannot be read included. All of that is done by the next run that drives
    pub fn save_learn_file(&mut self) {
        if self.sim && !self.opt.has_config {
            return;
        }
        if !self.sim && (!self.drove || self.fan == "none") {
            return;
        }
        self.learn_aside();
        let l = &self.learn;
        let two = |m: &Map<Map<f64>>, keep: bool| J::Obj(m.0.iter().filter(|x| keep || !x.1 .0.is_empty()).map(|(p, v)| (p.clone(), J::Obj(v.0.iter().map(|(f, x)| (f.clone(), net::rd(*x, 1).into())).collect()))).collect());
        let o = obj! { "version" => 1, "at" => self.now().iso(), "resetAt" => &l.reset_at,
            "note" => "written by fan-curve: what the learner found (trims per profile and fan in percent, steady temp per load and percent bin, settle seconds, floors per profile and fan in percent, the targets in C they were learned against). Reset learning in the app clears it.",
            "trims" => two(&l.trims, true),
            "sens" => J::Obj(l.sens.0.iter().map(|(f, t)| (f.clone(), J::Obj(t.0.iter().map(|(b, v)| (b.clone(), J::Arr(vec![net::rd(v.0, 2).into(), v.1.into()]))).collect()))).collect()),
            "tau" => J::Obj(l.tau.0.iter().map(|(f, x)| (f.clone(), net::rint(*x).into())).collect()),
            "floors" => two(&l.floors, false),
            "targets" => J::Obj(l.targets.0.iter().filter(|x| !x.1.0.is_empty()).map(|(p, v)| (p.clone(), J::Obj(v.0.iter().map(|(f, m)| (f.clone(), J::Obj(m.0.iter().map(|(k, x)| (k.clone(), (*x).into())).collect()))).collect()))).collect()) };
        match files::write_atomic(&self.learn_path, &o.pretty()) {
            Ok(_) => {
                self.learn_dirty = false;
                self.learn_saved = self.steady();
            }
            Err(e) => self.log(&format!("learn: fan-learn.json write failed: {e}")),
        }
    }
    pub fn reset_learning(&mut self, at: &str) {
        self.learn = Learned { reset_at: at.into(), ..Default::default() };
        for h in &mut self.hdrs {
            h.lr = None;
        }
        self.lap_lr = None;
        self.learn_dirty = true;
        self.log(&format!("learn: reset ({at}): every trim, sensitivity table, settle time and floor cleared"));
        self.save_learn_file();
    }
    /// the active profile's trim for a fan, always inside the profile's +up / -down
    pub fn trim(&mut self, fan: &str) -> f64 {
        let Some(v) = self.learn.trims.get(&self.prof_name).and_then(|t| t.get(fan)).copied() else { return 0.0 };
        let Some(p) = self.prof() else { return v };
        let c = p.up.min(v).max(-p.down);
        if c != v {
            let n = self.prof_name.clone();
            self.learn.trims.at(&n).set(fan, c);
            self.learn_dirty = true;
        }
        c
    }
    /// every stored trim inside its own profile's current bounds
    pub fn limit_trims(&mut self) {
        let mut lines = vec![];
        for (pn, t) in self.learn.trims.0.iter_mut() {
            let Some(p) = self.pc.profiles.iter().find(|p| p.name.eq_ignore_ascii_case(pn)) else { continue };
            for (f, v) in t.0.iter_mut() {
                let c = p.up.min(*v).max(-p.down);
                if c != *v {
                    lines.push(format!("learn: trim {f} ({pn}) {}% -> {}%: inside the profile limits +{}% / -{}%", net::signed(*v), net::signed(c), net::h1(p.up), net::h1(p.down)));
                    *v = c;
                    self.learn_dirty = true;
                }
            }
        }
        for l in lines {
            self.log(&l);
        }
    }
    fn set_trim(&mut self, fan: &str, v: f64) {
        let n = self.prof_name.clone();
        self.learn.trims.at(&n).set(fan, v);
        self.learn_dirty = true;
    }
    pub fn floor(&self, fan: &str) -> Option<f64> {
        self.learn.floors.get(&self.prof_name).and_then(|f| f.get(fan)).copied()
    }
    fn set_floor(&mut self, fan: &str, v: Option<f64>) {
        let n = self.prof_name.clone();
        let m = self.learn.floors.at(&n);
        match v {
            Some(v) => m.set(fan, v),
            None => m.remove(fan),
        }
        self.learn_dirty = true;
    }
    /// Why there is nothing to learn from now: this program does not set the fan, so what a temp does says nothing about its
    /// speeds. "" = it does. A simulated run learns as a driven one
    pub fn let_go(&self) -> &'static str {
        if self.sim {
            return "";
        }
        if self.dry {
            return "off while this run only watches: no fan is set";
        }
        match self.fan {
            "none" => "off while no fan is driven here: the readings are only watched",
            "thinkpad" if self.tp_level().is_none_or(|l| l == 0) => "off while the ThinkPad's firmware runs the fan",
            "lhm" if self.per_header && !self.hdrs.iter().any(|h| h.ours()) => "off while the board runs the fans",
            "lhm" if !self.per_header && !self.legacy.is_empty() && self.legacy.iter().all(|a| self.legacy_bad.iter().any(|b| b.0 == *a && b.1 >= 3)) => "off while the board runs the fans",
            "razer" if self.razer.lost => "off while another program or the laptop runs the fan",
            // the first write has not gone through yet
            _ if !self.drove => "off while the fan does not take a speed",
            _ => "",
        }
    }
    /// why nothing is learned now; "" = the learner runs
    pub fn learn_off_why(&self) -> String {
        let off = self.learn_switch();
        if off.is_empty() { self.let_go().into() } else { off }
    }
    /// what was learned counts: also in a run that only watches, so it shows the speeds the driving one would set
    pub fn trims_on(&self) -> bool {
        self.prof().is_some() && self.learn_switch().is_empty()
    }
    /// the switch that has learning off
    fn learn_switch(&self) -> String {
        if !self.pc.learning {
            return "off in fan-curve.json (\"learning\": false)".into();
        }
        if !self.ctl.learning {
            return "off in the app (fan-control.json \"learning\": false)".into();
        }
        if self.prof().is_some_and(|p| !p.learn) {
            return format!("off for profile {} (\"learn\": false)", self.prof_name);
        }
        String::new()
    }
    pub fn learn_on(&self) -> bool {
        self.prof().is_some() && self.learn_off_why().is_empty()
    }
    fn sens_gain(&self, fan: &str, load: Option<f64>, pct: f64) -> Option<f64> {
        let t = self.learn.sens.get(fan)?;
        let (a, b) = (t.get(&sens_key(load, pct, 0))?, t.get(&sens_key(load, pct, 10))?);
        (a.1 >= 3 && b.1 >= 3).then(|| a.0 - b.0)
    }
    pub fn target_of(&self, key: &str) -> f64 {
        let Some(p) = self.prof() else { return 75.0 };
        match kind_of(key) {
            "cpu" => p.cpu,
            "gpu" => p.gpu,
            _ => p.board,
        }
    }
    /// the hottest of the source temps against its own target
    pub fn source_err(&self, src: &[(String, f64)]) -> Option<f64> {
        src.iter().map(|(k, v)| v - self.target_of(k)).reduce(|a, b| if b > a { b } else { a })
    }
    fn learn_targets(&mut self, st: &mut Learn, key: &str, src: &[(String, f64)], now: T) {
        let pn = self.prof_name.clone();
        let mut said = vec![];
        let mut up = false;
        for (k, _) in src {
            let kind = kind_of(k);
            let t = self.target_of(k);
            let had = self.learn.targets.at(&pn).at(key);
            if let Some(o) = had.get(kind).copied() {
                if o == t {
                    continue;
                }
                said.push(format!("{kind} {} -> {} C", net::h1(o), net::h1(t)));
                up |= t > o;
            }
            had.set(kind, t);
            self.learn_dirty = true;
        }
        if said.is_empty() {
            return;
        }
        let fl = self.floor(key);
        if fl.is_some() {
            self.set_floor(key, None);
        }
        st.fast_from = up.then_some(now);
        self.log(&format!(
            "learn: {key} ({pn}): target {}{}{}",
            said.join(", "),
            fl.map(|f| format!(": the floor {}% of the old target is dropped", net::signed(f))).unwrap_or_default(),
            if up { "; slowing the fan while it stays under" } else { "" }
        ));
    }
    /// one poll of one fan's learner. `lost`: one of `src` is not read any more and stands there with its last reading; all
    /// that makes the fan faster runs on, all that makes it slower (a step down, a lower floor, the fast walk) waits, and
    /// nothing goes into the table of steady temps
    #[allow(clippy::too_many_arguments)]
    pub fn step_learn(&mut self, st: &mut Learn, key: &str, err: f64, pct: f64, temp: f64, load: Option<f64>, at_max: bool, at_min: bool, now: T, src: Vec<(String, f64)>, lost: bool) {
        st.gain = self.sens_gain(key, load, pct);
        // the fast walk belongs to the profile whose target was raised: a switch stops it for good, so it never slows a
        // fan under a profile whose target nobody changed
        if st.fast_prof != self.prof_name {
            st.stop_walk();
            st.fast_prof = self.prof_name.clone();
        }
        self.learn_targets(st, key, &src, now);
        let Some(p) = self.prof().cloned() else { return };
        let pn = self.prof_name.clone();
        let tsig = format!("{pn}|{}|{}|{}", p.cpu, p.gpu, p.board);
        if st.tsig.as_ref().is_some_and(|t| *t != tsig) {
            for w in &mut st.win {
                w.err = self.source_err(&w.src);
            }
            st.restart(now);
            st.back_n = 0;
            st.back_at = None;
            st.quiet_from = None;
            st.idle_from = None;
            self.log(&format!("learn: {key} ({pn}): targets changed: the last {} s read again against them", net::n(SUSTAIN_SEC, 0)));
        }
        st.tsig = Some(tsig);
        st.win.push(Win { at: now, temp, pct, err: Some(err), src, lost });
        while st.win.len() > 1 && now.since(st.win[0].at) > 75.0 {
            st.win.remove(0);
        }
        if st.last_pct.is_some_and(|l| (pct - l).abs() >= 5.0) {
            st.change_at = Some(now);
        }
        st.last_pct = Some(pct);
        let first = st.win[0].at;
        if now.since(first) >= 60.0 && !st.win.iter().any(|w| w.lost) {
            let mm = |f: fn(&Win) -> f64| st.win.iter().map(f).fold((f64::MAX, f64::MIN), |a, v| (a.0.min(v), a.1.max(v)));
            let (t0, t1) = mm(|w| w.temp);
            let (p0, p1) = mm(|w| w.pct);
            if t1 - t0 <= 1.0 && p1 - p0 <= 2.0 {
                let mean = st.win.iter().map(|w| w.temp).sum::<f64>() / st.win.len() as f64;
                let t = self.learn.sens.at(key);
                let k = sens_key(load, pct, 0);
                let v = t.get(&k).map(|v| (v.0 + 0.1 * (mean - v.0), (v.1 + 1).min(9999))).unwrap_or((mean, 1));
                t.set(&k, v);
                self.learn_dirty = true;
                if let Some(c) = st.change_at.take() {
                    let settle = first.since(c).max(0.0);
                    if settle <= 300.0 {
                        let v = self.learn.tau.get(key).map(|o| 0.7 * o + 0.3 * settle).unwrap_or(settle);
                        self.learn.tau.set(key, v);
                    }
                }
            }
        }
        let trim = self.trim(key);
        let sus = st.sustained(now, SUSTAIN_SEC, 2);
        if let Some((_, mean)) = sus {
            if mean <= 0.0 {
                st.back_n = 0;
            }
            st.quiet_from = if mean > -QUIET_C { None } else { st.quiet_from.or(Some(now)) };
            st.idle_from = if mean > -IDLE_C { None } else { st.idle_from.or(Some(now)) };
            if lost {
                (st.quiet_from, st.idle_from) = (None, None);
            }
            if let Some(fl) = self.floor(key) {
                let under = |sec: f64, c: f64| format!("{} min with every 30 s mean at least {} C under target", net::n(sec / 60.0, 0), net::n(c, 0));
                let mut fw = String::new();
                if st.idle_from.is_some_and(|f| now.since(f) >= IDLE_SEC) {
                    self.set_floor(key, None);
                    fw = format!("floor {}% cleared: {}", net::signed(fl), under(IDLE_SEC, IDLE_C));
                } else if st.quiet_from.is_some_and(|f| now.since(f) >= FLOOR_SEC) {
                    st.quiet_from = Some(now);
                    if fl - 1.0 <= -p.down {
                        self.set_floor(key, None);
                        fw = format!("floor {}% cleared: {} (the next step is the profile limit -{}%)", net::signed(fl), under(FLOOR_SEC, QUIET_C), net::g(p.down));
                    } else {
                        self.set_floor(key, Some(fl - 1.0));
                        fw = format!("floor {}% -> {}%: {}", net::signed(fl), net::signed(fl - 1.0), under(FLOOR_SEC, QUIET_C));
                    }
                }
                if !fw.is_empty() {
                    self.log(&format!("learn: {key} ({pn}): {fw}"));
                }
            }
        }
        if trim < 0.0 {
            // 3 C or more over for 20 s: back to 0 now
            if let Some((lo, mean)) = st.sustained(now, HARD_SEC, HARD_MIN_N).filter(|h| h.1 >= HARD_C) {
                st.why = if lo >= HARD_C { format!("over target for 20 s (at least {} C over): trim back to 0", net::f1(lo)) } else { format!("over target for 20 s (mean {} C over): trim back to 0", net::f1(mean)) };
                self.set_trim(key, 0.0);
                self.set_floor(key, Some(0.0));
                st.fast_from = None;
                st.back_n += 1;
                st.back_at = Some(now);
                st.restart(now);
                self.log(&format!("learn: {key} ({pn}): {}", st.why));
                return;
            }
            // over for 30 s: step back in proportion, once per 30 s
            if let Some((_, mean)) = sus.filter(|s| s.1 > 0.0) {
                if st.back_at.is_none_or(|b| now.since(b) >= SUSTAIN_SEC) {
                    let step = back_step(trim, mean, st.back_n);
                    let new = trim + step;
                    st.why = format!(
                        "over target for 30 s (mean {} C over): step back +{}%{}",
                        net::fixed(mean, 1, 2),
                        net::h1(step),
                        if st.back_n > 0 { format!(" (step {} of this overshoot)", st.back_n + 1) } else { String::new() }
                    );
                    self.set_trim(key, new);
                    self.set_floor(key, Some(new));
                    st.fast_from = None;
                    st.back_n += 1;
                    st.back_at = Some(now);
                    st.restart(now);
                    self.log(&format!("learn: {key} ({pn}): {}; trim now {}%", st.why, net::signed(new)));
                    return;
                }
            }
        }
        // the fast walk down after a raised target
        if st.fast_from.is_some_and(|f| now.since(f) > RETARGET_SEC) {
            st.fast_from = None;
        }
        if let (Some(_), Some((_, mean))) = (st.fast_from, sus) {
            if mean < -RETARGET_C && err < 0.0 && !lost && !at_min && trim > -p.down {
                if st.fast_at.is_some_and(|f| now.since(f) < SUSTAIN_SEC) {
                    return;
                }
                let mut step = (-mean).floor().clamp(2.0, 5.0);
                if trim > 0.0 {
                    step = step.max((trim / 2.0).ceil());
                }
                let new = (trim - step).max(-p.down);
                st.why = format!("{} C under the raised target: -{}% (quieter)", net::f1(-mean), net::h1(trim - new));
                st.ease += new - trim;
                self.set_trim(key, new);
                st.fast_at = Some(now);
                st.restart(now);
                self.log(&format!("learn: {key} ({pn}): {}; trim now {}%", st.why, net::signed(new)));
                return;
            }
        }
        st.err_sum += err;
        st.err_n += 1;
        let every = if lost { 20.0 } else { self.learn.tau.get(key).copied().unwrap_or(30.0).clamp(20.0, 120.0) };
        let Some(sa) = st.step_at else {
            st.step_at = Some(now);
            return;
        };
        if now.since(sa) < every {
            return;
        }
        let avg = st.err_sum / st.err_n.max(1) as f64;
        st.restart(now);
        let a = net::f1(avg.abs());
        let mut new = trim;
        let gain = self.sens_gain(key, load, pct);
        let why;
        if avg > 1.0 {
            if trim < 0.0 && sus.is_none() {
                let step = back_step(trim, avg, st.back_n);
                new = trim + step;
                self.set_floor(key, Some(new));
                st.fast_from = None;
                st.back_n += 1;
                st.back_at = Some(now);
                why = if new >= 0.0 { format!("{a} C over target with the trim under 0: back to 0") } else { format!("{a} C over target with the trim under 0: step back +{}%", net::h1(step)) };
            } else if trim < 0.0 {
                let m = sus.map(|s| s.1).unwrap_or(0.0);
                why = format!("{a} C over target since the last decision, the 30 s mean {} C {}: the 30 s guard decides, hold", net::f1(m.abs()), if m > 0.0 { "over" } else { "under" });
            } else if at_max {
                why = format!("{a} C over target, the fan is at its max: hold");
            } else if trim >= p.up {
                why = format!("{a} C over target, trim at the profile limit +{}%", net::g(p.up));
            } else if let Some(g) = gain.filter(|g| *g < 0.5 && !lost) {
                why = format!("{a} C over target, but 10% more fan buys only {} C here: hold (least noise)", net::f1(g));
            } else {
                new = p.up.min(trim + net::rint(avg).clamp(1.0, 4.0));
                why = format!("{a} C over target: +{}%", net::g(new - trim));
            }
        } else if lost && avg < -1.0 {
            why = format!("{a} C under target, but a temp is not read: hold");
        } else if avg < -3.0 {
            let fl = self.floor(key);
            if at_min {
                why = format!("{a} C under target, the fan is at its min: hold");
            } else if trim <= -p.down {
                why = format!("{a} C under target, trim at the profile limit -{}%", net::g(p.down));
            } else if let Some(f) = fl.filter(|f| trim <= *f) {
                why = format!("{a} C under target, at the floor {}% (the quietest trim that held the target here): hold", net::signed(f));
            } else {
                new = (trim - 1.0).max(fl.unwrap_or(f64::MIN));
                why = format!("{a} C under target: -{}% (quieter)", net::h1(trim - new));
            }
        } else if avg < -1.0 && trim > 0.0 {
            new = trim - 1.0;
            why = format!("back under target ({a} C): -1%");
        } else {
            why = format!("inside the target band ({a} C {}): hold", if avg >= 0.0 { "over" } else { "under" });
        }
        if new != trim {
            self.set_trim(key, new);
            self.log(&format!("learn: {key} ({pn}): {why}; trim now {}%", net::signed(new)));
        }
        st.why = why;
    }
}
pub fn kind_of(k: &str) -> &'static str {
    let l = k.to_lowercase();
    if l.starts_with("cpu") {
        "cpu"
    } else if l.starts_with("gpu") {
        "gpu"
    } else {
        "board"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn steps_back_in_proportion() {
        // the table in fan-curve.ps1 above Get-BackStep
        let mut t = -20.0;
        let mut s = vec![];
        for n in 0..5 {
            let x = back_step(t, 0.5, n);
            s.push(x);
            t += x;
        }
        assert_eq!(s, [4.0, 6.0, 5.0, 4.0, 1.0]);
        assert_eq!(back_step(-20.0, 1.5, 0), 10.0);
        assert_eq!(back_step(-20.0, 3.0, 0), 20.0);
    }
    #[test]
    fn bins() {
        assert_eq!(sens_key(Some(79.0), 45.0, 0), "60|50");
        assert_eq!(sens_key(None, 44.0, 10), "na|50");
    }
}
