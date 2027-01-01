//! Where the temps come from: the ThrottleStop log, HWiNFO shared memory, the PC's own sensors, nvidia-smi, the weather;
//! and the two other programs the loop talks to (razer-cli, HWiNFO), each in its own job with a growing pause.

use super::*;
use crate::fanwrite;

/// how often a CPU temp driver that was not there is asked for, and the longest wait when it is there and does not open
const DRIVER_SEC: f64 = 30.0;
const DRIVER_MAX_SEC: f64 = 600.0;
/// is the CPU temp driver installed? One look into the registry
fn driver_there() -> bool {
    match std::env::var("FANCURVE_PAWNIO_STUB") {
        Ok(s) if !s.is_empty() => return s == "installed",
        _ => {}
    }
    let fake = std::env::var("FANCURVE_FAKE_HW").ok().filter(|d| !d.is_empty());
    fake.and_then(|d| hw::FakeMachine::driver(&d)).unwrap_or_else(|| win::reg_key_exists(r"SYSTEM\CurrentControlSet\Services\PawnIO"))
}
/// inside a pause?
pub(super) fn paused(next: Option<net::T>) -> bool {
    next.is_some_and(|n| win::steady() < n)
}
/// the pause (s) before a program that did not answer n times in a row is started again
pub fn hung_wait(n: u32) -> f64 {
    (5.0 * 2f64.powi(n.saturating_sub(1).min(10) as i32)).min(60.0)
}
#[derive(Default)]
pub struct Pause {
    pub(super) hung: u32,
    pub(super) next: Option<T>,
}
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Call {
    Normal,
    Faster,
    HandBack,
}
#[derive(Default)]
pub struct Tstop {
    dir: Option<String>,
    ini_time: u64,
    file: String,
    cols: Option<Cols>,
    len: u64,
    prune_day: Option<T>,
}
#[derive(Clone, Copy, Debug, Default)]
struct Cols {
    date: usize,
    time: usize,
    temp: usize,
    load: usize,
    gpu: Option<usize>,
}
#[derive(Default)]
pub struct Hwinfo {
    child: Option<(std::process::Child, Option<win::Job>)>,
    adopted: Option<win::Proc>,
    started: Option<T>,
    fails: u32,
    next: Option<T>,
    good: Option<T>,
    bad: Option<T>,
}
#[derive(Default)]
pub struct Weather {
    pub out: Option<(f64, J, T)>,
    fetch: Option<(std::sync::mpsc::Receiver<Result<(f64, J), String>>, T)>,
    /// a fetch given up on: no second one beside it until it really ended
    stuck: Option<std::sync::mpsc::Receiver<Result<(f64, J), String>>>,
    next: Option<T>,
    failed: bool,
}
pub struct Indoor {
    pub room: f64,
    pub out: Option<f64>,
    pub why: String,
    pub basis: String,
}

/// the package temp of a CPU, or what stands in for it: (the sensor, C)
pub fn cpu_of(n: &hw::Node) -> Option<(&'static str, f64)> {
    ["CPU Package", "Core (Tctl/Tdie)", "Core Max"].iter().find_map(|k| n.find(Kind::Temperature, k).and_then(|s| s.value).filter(|v| *v > 0.0 && *v < 120.0).map(|v| (*k, v)))
}
fn latin1(b: &[u8]) -> String {
    b.iter().map(|c| *c as char).collect()
}
fn columns(head: &str) -> Option<Cols> {
    let mut c = Cols::default();
    let (mut d, mut t, mut te, mut l) = (false, false, false, false);
    for (i, x) in head.trim_start_matches(['\u{ef}', '\u{bb}', '\u{bf}', '\u{feff}']).split_whitespace().enumerate() {
        if x.eq_ignore_ascii_case("Date") {
            (c.date, d) = (i, true);
        } else if x.eq_ignore_ascii_case("Time") {
            (c.time, t) = (i, true);
        } else if x.eq_ignore_ascii_case("C0%") {
            (c.load, l) = (i, true);
        } else if x.eq_ignore_ascii_case("GPU") {
            c.gpu = Some(i);
        } else if !te && x.ends_with('C') && x.chars().count() <= 4 && x[..x.len() - 1].chars().all(|k| !k.is_ascii_alphanumeric() && k != '%') {
            (c.temp, te) = (i, true);
        }
    }
    (d && t && te && l).then_some(c)
}
/// (time, cpu temp, cpu load, gpu temp)
type Row = (T, f64, Option<f64>, Option<f64>);
fn row(line: &str, c: &Cols) -> Option<Row> {
    let k: Vec<&str> = line.split_whitespace().collect();
    if k.len() <= c.date.max(c.time).max(c.temp).max(c.load) || k[c.date].len() != 10 || k[c.time].len() != 8 {
        return None;
    }
    let at = T::parse(&format!("{} {}", k[c.date], k[c.time]))?;
    let t = k[c.temp].parse::<f64>().ok().filter(|t| *t > 0.0 && *t < 120.0)?;
    let l = k[c.load].parse::<f64>().ok().filter(|l| (0.0..=100.0).contains(l));
    let g = c.gpu.and_then(|g| k.get(g)).and_then(|g| g.parse::<f64>().ok()).filter(|g| *g > 0.0 && *g < 120.0);
    Some((at, t, l, g))
}

impl Engine {
    // ---- razer-cli ----
    /// the config's, one beside this program, on PATH, or the one on record
    pub(super) fn find_razer_cli(&self) -> Option<String> {
        let c = self.cfg.get("razerCli").text();
        [PathBuf::from(&c), self.here.join("razer-cli.exe"), self.here.join("razer-ctl").join("razer-cli.exe")]
            .into_iter()
            .find(|p| !p.as_os_str().is_empty() && p.exists())
            .map(|p| p.to_string_lossy().into_owned())
            .or_else(|| win::on_path("razer-cli.exe"))
            .or(self.defaults.razer.clone().filter(|p| !p.is_empty()))
    }
    /// In the pause after a hang only two kinds of call go out: the hand-back on exit, and a write that makes the fan faster
    /// (the ceiling, the fallback, a rising curve). That one is tried at every poll, one program at a time, ended after 3 s;
    /// it leaves the pause as it is, so a slow razer-cli still gets its full limit after it
    pub(super) fn razer(&mut self, args: &[String], call: Call) -> Result<String, String> {
        let paused = paused(self.razer.cli_pause.next);
        let short = paused && call == Call::Faster;
        if let Some(n) = self.razer.cli_pause.next.filter(|_| paused && call == Call::Normal) {
            return Err(format!("razer-cli did not answer ({} time(s) in a row): next try at {}", self.razer.cli_pause.hung, win::now().plus(n.since(win::steady())).hms()));
        }
        let mut a: Vec<String> = if self.cfg.get("pid").truthy() { vec!["manual".into(), "-p".into(), self.cfg.get("pid").text()] } else { vec!["auto".into()] };
        a.extend_from_slice(args);
        self.razer.cli_no = false;
        let path = self.razer.path.clone().ok_or("razer-cli not found")?;
        // The one place that starts it: never beside a call of our own that is still in the driver. A hand-back waits for that
        // one, as nobody may come after it; the others are tried again anyway
        if !self.razer.rest(if call == Call::HandBack { blade::BACK_MS } else { 0 }) {
            return Err("razer-cli is not started while the last call to the fan device still hangs".into());
        }
        let ms = test_ms("FANCURVE_TEST_RAZERMS", 10000);
        let ms = if short { ms.min(test_ms("FANCURVE_TEST_SAFETYMS", 3000)) } else { ms };
        match win::run(&path, &a, ms).map_err(|e| e.to_string())? {
            None => {
                self.safety_hung |= call == Call::Faster;
                if short {
                    return Err(format!("razer-cli {} did not answer in {} s and was ended; a faster fan does not wait: tried again at the next poll", args.join(" "), net::h1(ms as f64 / 1000.0)));
                }
                self.razer.cli_pause.hung += 1;
                let w = hung_wait(self.razer.cli_pause.hung);
                self.razer.cli_pause.next = Some(win::steady().plus(w));
                Err(format!("razer-cli {} did not answer in {} s and was ended; next try in {} s", args.join(" "), net::n(ms as f64 / 1000.0, 0), net::n(w, 0)))
            }
            Some(r) => {
                self.razer.cli_pause = Pause::default();
                if r.code != 0 {
                    self.razer.cli_no = true;
                    return Err(format!("razer-cli {} exit {}", args.join(" "), r.code));
                }
                Ok(r.out + &r.err)
            }
        }
    }
    /// (manual, rpm per zone), as razer-cli says it
    pub(super) fn cli_state(&mut self) -> Result<(bool, Vec<i32>), String> {
        let resp = |s: String| -> Result<Vec<i32>, String> {
            let r = s.split("Response Packet { status: ").nth(1).ok_or("no response packet")?;
            let st: String = r.chars().take_while(|c| c.is_ascii_digit()).collect();
            let a = r.split("args: [").nth(1).and_then(|x| x.split(']').next()).ok_or("no response packet")?;
            if st != "2" {
                return Err(format!("status {st}"));
            }
            Ok(a.split(',').filter_map(|x| x.trim().parse().ok()).collect())
        };
        let (mut manual, mut rpm) = (true, vec![]);
        for z in ["1", "2"] {
            let q = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
            let a = resp(self.razer(&q(&["cmd", "0x0d82", "0", z, "0", "0"]), Call::Normal)?)?;
            manual &= a.get(3) == Some(&1);
            let r = resp(self.razer(&q(&["cmd", "0x0d81", "0", z, "0"]), Call::Normal)?)?;
            rpm.push(r.get(2).copied().ok_or("a short answer")? * 100);
        }
        Ok((manual, rpm))
    }
    fn find_lhm(&mut self) -> bool {
        if !["auto", "lhm"].contains(&self.backend_pref.as_str()) || self.machine.is_none() {
            return false;
        }
        // a hand-back reads no sensor: the driver that hung may still hang
        if let Some(m) = self.machine.as_deref_mut().filter(|_| !self.opt.restore_auto) {
            for i in 0..m.nodes().len() {
                m.update(i);
                win::beat();
            }
        }
        let c = self.legacy_controls();
        if c.is_empty() {
            return false;
        }
        let m = self.machine.as_deref().unwrap();
        let names = c.iter().map(|a| m.nodes()[a.0].sensors[a.1].name.clone()).collect::<Vec<_>>().join(", ");
        self.set_backend("lhm", format!("LibreHardwareMonitor, {} fan control(s): {names}", c.len()));
        self.legacy = c;
        true
    }
    /// `asked`: the laptop fans have been looked for already
    pub fn select_backend(&mut self, asked: bool) {
        if self.backend_pref == "none" {
            return self.set_backend("none", "backend none: monitor-only".into());
        }
        if !asked && self.find_razer() {
            return;
        }
        if !self.razer.watch.is_empty() {
            return self.set_backend("none", self.razer.watch.clone());
        }
        if !asked && self.find_thinkpad() || self.find_lhm() {
            return;
        }
        self.set_backend("none", "no writable fan found: monitor-only".into());
    }
    pub fn set_backend(&mut self, n: &'static str, why: String) {
        self.fan = n;
        self.fan_why = why;
        (self.fan_min, self.fan_max) = match n {
            "lhm" => (500, 10000),
            "thinkpad" => (2000, 8000),
            // only watched, or not to be reached yet: the same scale as when it is driven
            "none" if self.tp.here => (2000, 8000),
            _ => (2000, 5000),
        };
    }
    fn lhm_pct(&self, rpm: i32) -> f64 {
        net::rint(100.0 * rpm as f64 / self.max_rpm.max(1) as f64).min(100.0).max(self.lhm_min)
    }
    pub fn set_rpm(&mut self, rpm: i32, manual: bool) -> Result<(), String> {
        let rpm = self.valid_rpm(rpm as f64);
        let call = if self.ceil || rpm > self.fan_low { Call::Faster } else { Call::Normal };
        // a write that fails may have got through all the same: until one goes through the lower one counts
        self.fan_low = self.fan_low.min(rpm);
        if self.dry {
            self.log(&format!("dry-run: would set {rpm} rpm"));
            self.fan_low = rpm;
            return Ok(());
        }
        match self.fan {
            "razer" => {
                if !self.razer_set(rpm, manual, call)? {
                    // somebody else has it: it counts as standing still, so the next poll writes again
                    self.fan_low = 0;
                    return Ok(());
                }
            }
            "lhm" if !self.per_header || self.opt.calibrate => {
                self.write_legacy(rpm, false)?;
            }
            "thinkpad" => self.tp_set(rpm)?,
            _ => {}
        }
        self.fan_low = rpm;
        Ok(())
    }
    /// the single curve on board headers: every header gets the write, one that refuses never stops the others (as in
    /// write_failed): tried again at every poll (`only_bad`, from reassert), back to the board from the third time on
    pub fn write_legacy(&mut self, rpm: i32, only_bad: bool) -> Result<(), String> {
        let (p, r) = (self.lhm_pct(rpm), self.rules());
        let (mut took, mut why) = (false, vec![]);
        for at in self.legacy.clone() {
            let k = self.legacy_bad.iter().position(|b| b.0 == at);
            if only_bad && k.is_none() {
                continue;
            }
            let m = self.machine.as_deref_mut().ok_or("no hardware")?;
            let name = m.nodes()[at.0].sensors[at.1].name.clone();
            let Err(e) = fanwrite::set(m, at, p, &r, None, &mut self.defaults) else {
                (took, self.drove) = (true, true);
                self.legacy_bad.retain(|b| b.0 != at);
                continue;
            };
            let k = k.unwrap_or_else(|| {
                self.legacy_bad.push((at, 0));
                self.legacy_bad.len() - 1
            });
            self.legacy_bad[k].1 += 1;
            let n = self.legacy_bad[k].1;
            self.log(&format!("headers: error: {name}: {e}"));
            why.push(e);
            if n >= 3 {
                self.legacy_back(at);
            }
            if n == 3 {
                self.log(&format!("headers: {name}: 3 errors in a row, back to the board default (tried again at every poll)"));
            }
        }
        if why.is_empty() || took && !self.opt.calibrate { Ok(()) } else { Err(why.join(", ")) }
    }
    fn legacy_back(&mut self, at: hw::At) {
        let Some(m) = self.machine.as_deref_mut() else { return };
        let name = m.nodes()[at.0].sensors[at.1].name.clone();
        if let Err((e, full)) = fanwrite::restore(m, at, &mut self.defaults) {
            self.log(&format!("headers: {name} restore failed: {e}"));
            self.log(&format!("headers: {name} {}", if full { "set to 100% instead" } else { "could not be set to 100% either" }));
        }
    }
    /// true while the fan is under our control at `want`
    pub fn fan_held(&mut self, want: i32) -> Result<bool, String> {
        match self.fan {
            "razer" => self.razer_held(want),
            "lhm" if !self.per_header || self.opt.calibrate => {
                let p = self.lhm_pct(want);
                let m = self.machine.as_deref_mut().ok_or("no hardware")?;
                Ok(self.legacy.iter().filter(|a| !self.legacy_bad.iter().any(|b| b.0 == **a)).all(|a| m.held(*a).is_some_and(|v| (v - p).abs() <= 1.0)))
            }
            _ => Ok(true),
        }
    }
    /// the fans handed back: the backend's auto mode, or the fallback rpm (onExit)
    pub fn restore_on_exit(&mut self) -> Result<(), String> {
        // a level holds whatever happens once nobody watches it, so onExit "fallback" is not for this fan
        if self.fan == "thinkpad" && self.defaults.thinkpad.is_none() {
            self.log("exit: the ThinkPad's fan was not driven, it stays as it is");
            return Ok(());
        }
        if self.defaults.thinkpad.is_some() {
            // nobody comes after this one: more than one round
            let mut r = self.tp_back();
            for _ in 0..2 {
                if r.is_err() {
                    r = self.tp_back();
                }
            }
            r?;
            self.log("exit: fan back to auto (thinkpad)");
            return Ok(());
        }
        let mode = self.cfg.get("onExit").text().trim().to_lowercase();
        if self.fan != "razer" && self.fan != "lhm" {
            return Ok(());
        }
        if self.per_header && !self.opt.calibrate && self.fan == "lhm" {
            self.restore_headers_on_exit("lhm, per header");
            return Ok(());
        }
        if mode != "fallback" {
            if self.fan == "razer" {
                // nobody comes after this one: a razer-cli that was only slow gets another try
                if let Err(e) = self.razer_back() {
                    self.log(&format!("exit: {e}; once more"));
                    self.razer_back()?;
                }
            } else {
                let m = self.machine.as_deref_mut().ok_or("no hardware")?;
                let (_, bad) = fanwrite::restore_all(m, &mut self.defaults);
                if !bad.is_empty() {
                    self.restore_fail = bad.clone();
                    return Err(bad.join(", "));
                }
            }
            self.log(&format!("exit: fan back to auto ({})", self.fan));
            return Ok(());
        }
        let f = self.fallback_rpm;
        let r = self.set_rpm(f, false);
        for (at, _) in std::mem::take(&mut self.legacy_bad) {
            self.legacy_back(at);
        }
        r?;
        self.log(&format!("exit: set {f} rpm"));
        Ok(())
    }
    /// measured fan rpm (pumps left out); only reads
    pub fn read_fan_rpm(&mut self) -> Option<i32> {
        if self.per_header {
            return self.hdrs.iter().filter(|h| !h.pump).filter_map(|h| h.rpm).filter(|r| *r > 0.0).reduce(f64::max).map(|r| net::rint(r) as i32);
        }
        if let Some(r) = self.tp_rpm().or_else(|| self.razer_rpm()) {
            return r;
        }
        let m = self.machine.as_deref_mut()?;
        let mut best: Option<f64> = None;
        for i in 0..m.nodes().len() {
            if !m.nodes()[i].ty.board() {
                continue;
            }
            m.update(i);
            win::beat();
            for s in m.nodes()[i].sensors.iter().filter(|s| s.kind == Kind::Fan && !fanwrite::pump_name(&s.name)) {
                best = s.value.filter(|v| *v > 0.0 && best.is_none_or(|b| *v > b)).or(best);
            }
        }
        best.map(|r| net::rint(r) as i32)
    }

    // ---- opening the PC's sensors ----
    pub fn open_hardware(&mut self) {
        let razer = self.find_razer();
        let think = !razer && self.find_thinkpad();
        let r = match std::env::var("FANCURVE_FAKE_HW") {
            Ok(d) if !d.is_empty() => hw::FakeMachine::open(&d).map(|m| Box::new(m) as Box<dyn Machine>),
            _ if std::env::var_os("FANCURVE_NO_HW").is_some() => Err("switched off (FANCURVE_NO_HW)".into()),
            _ if self.opt.restore_auto && think && self.defaults.names().is_empty() => Err("not needed for a ThinkPad fan".into()),
            _ if self.opt.restore_auto => if razer { Err("not needed for a razer fan".into()) } else { crate::board::open_fans(&self.here) },
            _ => crate::board::open(!razer && !think && self.razer.watch.is_empty(), &self.here),
        };
        match r {
            Ok(m) => self.take_machine(m),
            Err(e) => self.log(&format!("hardware access unavailable: {e}")),
        }
        self.pawnio = driver_there();
        self.log(if self.pawnio {
            "cpu driver: PawnIO installed"
        } else {
            "cpu driver: PawnIO missing: the CPU temp cannot be read without it; click Install CPU temp driver in the app (official installer from https://pawnio.eu), then the reading comes by itself"
        });
        if !self.opt.restore_auto && std::env::var_os("FANCURVE_NO_HW").is_none() && self.machine.as_ref().is_none_or(|m| m.cpu_shut()) {
            self.cpu_shut = Some((win::steady().plus(DRIVER_SEC), DRIVER_SEC));
        }
        if !razer && !think {
            self.select_backend(true);
        }
    }
    fn take_machine(&mut self, m: Box<dyn Machine>) {
        self.cpu_node = m.nodes().iter().position(|n| n.ty == hw::Ty::Cpu);
        let gpu = |t: hw::Ty| matches!(t, hw::Ty::GpuNvidia | hw::Ty::GpuAmd | hw::Ty::GpuIntel);
        self.gpu_nodes = (0..m.nodes().len()).filter(|i| gpu(m.nodes()[*i].ty)).collect();
        self.gpu_nodes.sort_by_key(|i| m.nodes()[*i].ty == hw::Ty::GpuIntel);
        self.machine = Some(m);
    }
    /// The CPU sensor did not open at the start, most often as its driver was not installed yet: looked for again, without a
    /// restart. While there is no driver that is one look into the registry every 30 s; a driver that is there and does not open
    /// is tried ever more seldom. The fans and every other sensor stay as they are
    pub(super) fn look_for_driver(&mut self) {
        let Some((at, wait)) = self.cpu_shut else { return };
        let now = win::steady();
        if now.since(at) < 0.0 {
            return;
        }
        if !driver_there() {
            self.pawnio = false;
            self.cpu_shut = Some((now.plus(DRIVER_SEC), DRIVER_SEC));
            return;
        }
        let r = match self.machine.as_deref_mut() {
            Some(m) => m.open_cpu(&self.here),
            // nothing at all was there to read at the start
            None => match std::env::var("FANCURVE_FAKE_HW") {
                Ok(d) if !d.is_empty() => hw::FakeMachine::open(&d).map(|m| Box::new(m) as Box<dyn Machine>),
                _ => crate::board::open(false, &self.here),
            }
            .map(|m| self.take_machine(m)),
        };
        win::beat();
        self.pawnio = true;
        match r {
            Ok(_) => {
                self.cpu_shut = None;
                self.cpu_at = None;
                self.log("cpu driver: PawnIO is there now: the CPU temp is read from here on");
            }
            Err(e) => {
                self.cpu_shut = Some((now.plus(wait), (wait * 2.0).min(DRIVER_MAX_SEC)));
                if self.shut_why != e {
                    self.log(&format!("cpu driver: PawnIO is there, the CPU temp is not read yet: {e}"));
                    self.shut_why = e;
                }
            }
        }
    }
    /// the CPU sensors read at most once per 2 s
    fn refresh_cpu(&mut self, always: bool) -> Option<&hw::Node> {
        let i = self.cpu_node?;
        let now = win::now();
        if always || self.cpu_at.is_none_or(|t| now.since(t) > 2.0 || now < t) {
            self.machine.as_deref_mut()?.update(i);
            win::beat();
            self.cpu_at = Some(now);
        }
        self.machine.as_deref().map(|m| &m.nodes()[i])
    }
    pub fn read_cpu(&mut self) -> Option<f64> {
        self.cpu_load = None;
        self.gpu_log = None;
        if self.cpu_pref == "throttlestop" {
            if let Some((_, t, l, g)) = self.read_tstop() {
                self.cpu_load = l;
                self.gpu_log = g;
                self.source_now = "throttlestop";
                return Some(t);
            }
        }
        if self.hwinfo_on {
            if let Some((Some(t), l)) = self.read_hwinfo() {
                self.cpu_load = l;
                self.source_now = "hwinfo";
                return Some(t);
            }
        }
        let mut hit = None;
        let mut load = None;
        if let Some(n) = self.refresh_cpu(true) {
            load = n.find(Kind::Load, "CPU Total").and_then(|s| s.value).filter(|v| (0.0..=100.0).contains(v));
            hit = cpu_of(n);
        }
        self.cpu_load = load;
        if let Some((k, v)) = hit {
            self.sensor_now = k;
            self.source_now = "lhm";
            return Some(v);
        }
        // a ThinkPad's firmware reads the same place, so it answers for a package temp that is not read
        if let Some(v) = self.tp_cpu() {
            self.sensor_now = "ThinkPad EC";
            self.source_now = "ec";
            return Some(v);
        }
        self.source_now = "gpu-only";
        None
    }
    /// which source and sensor the fan follows, logged on start and on every change
    pub fn log_sources(&mut self) {
        if !self.source_now.is_empty() && self.source_now != self.source_was {
            let w = if self.source_was.is_empty() { String::new() } else { format!(" (was {})", self.source_was) };
            self.log(&format!("cpu source: {}{w}", self.source_now));
            self.source_was = self.source_now;
        }
        if !self.sensor_now.is_empty() && self.sensor_now != self.sensor_was {
            let w = if self.sensor_was.is_empty() { String::new() } else { format!(" (was {})", self.sensor_was) };
            let f = if self.sensor_now == "Core Max" { " (fallback: CPU Package missing or unreadable)" } else { "" };
            self.log(&format!("cpu sensor: {}{f}{w}", self.sensor_now));
            self.sensor_was = self.sensor_now;
        }
    }
    /// the CPU temp. ThrottleStop, HWiNFO and the PC's own package sensor read the same place; "Core Max" is another one: it
    /// stands in when there never was a package temp, and never answers for one that is lost
    pub fn cpu_temp(&mut self) -> Option<f64> {
        let v = self.read_cpu();
        for p in self.parts.iter_mut().filter(|p| !p.gpu) {
            p.v = None;
        }
        if v.is_some() && self.source_now == "lhm" && self.sensor_now == "Core Max" {
            self.part(false, "core max", "Core Max", v);
        } else if v.is_some() {
            self.parts.retain(|p| p.gpu || p.key == "cpu");
            self.part(false, "cpu", "package", v);
        }
        self.sweep(false);
        v
    }
    /// the hottest GPU that reads. Every GPU is a part of its own; the ThrottleStop log and nvidia-smi are further ways to
    /// read them, and answer for a lost one only when they answer for every GPU they can mean
    pub fn gpu_temp(&mut self) -> Option<f64> {
        for p in self.parts.iter_mut().filter(|p| p.gpu) {
            p.v = None;
        }
        let smi = |p: &&Part| p.gpu && p.key.starts_with("smi ");
        if let Some(l) = self.gpu_log {
            // the log knows one GPU. It wins as in 1.x, but with several it never ends a ceiling another one caused
            let many = self.gpu_nodes.len() > 1 || self.parts.iter().filter(smi).count() > 1;
            if !many {
                for p in self.parts.iter_mut().filter(|p| p.gpu) {
                    (p.v, p.last, p.since) = (Some(l), l, None);
                }
            }
            self.part(true, "log", "ThrottleStop", Some(l));
            if !many || !self.parts.iter().any(|p| p.gpu && p.hot && p.key != "log") {
                return Some(l);
            }
        }
        let mut nv = vec![];
        for i in self.gpu_nodes.clone() {
            let Some(m) = self.machine.as_deref_mut() else { break };
            m.update(i);
            win::beat();
            let n = &m.nodes()[i];
            let (key, name, is_nv) = (hw::node_id(m.nodes(), i), n.name.clone(), n.ty == hw::Ty::GpuNvidia);
            // the core temp; another one stands in only on a GPU that has none
            let ok = |v: Option<f64>| v.filter(|v| *v > 0.0 && *v < 120.0);
            let mut l = vec![("GPU Core".to_string(), n.find(Kind::Temperature, "GPU Core").and_then(|s| ok(s.value)))];
            l.extend(n.sensors.iter().filter(|s| s.kind == Kind::Temperature && !s.name.eq_ignore_ascii_case("GPU Core")).map(|s| (s.name.clone(), ok(s.value))));
            if n.find(Kind::Temperature, "GPU Core").is_some() && !self.bound.iter().any(|b| b.0 == key) {
                l.truncate(1);
            }
            let (meant, other) = follow(&mut self.bound, &key, &l, true);
            let v = meant.and_then(|i| l[i].1);
            // while it is lost another one of the same GPU counts beside it, as a part of its own
            let side = format!("{key} side");
            match other {
                Some(i) => self.part(true, &side, &format!("{name}, {}", l[i].0), l[i].1),
                None if v.is_some() => self.parts.retain(|p| !(p.gpu && p.key == side)),
                None => {}
            }
            if is_nv && (v.is_some() || self.parts.iter().any(|p| p.gpu && p.key == key)) {
                nv.push(key.clone());
            }
            self.part(true, &key, &name, v);
        }
        let read = |e: &Self, k: &str| e.parts.iter().any(|p| p.gpu && p.key == k && p.v.is_some());
        // every GPU nvidia-smi ever named is read by itself again
        if nv.iter().all(|k| read(self, k)) && self.parts.iter().filter(smi).count() <= nv.len() {
            self.parts.retain(|p| !smi(&p));
        }
        let best = self.parts.iter().filter(|p| p.gpu).filter_map(|p| p.v).reduce(f64::max);
        let ask = best.is_none_or(|b| self.parts.iter().any(|p| p.gpu && p.key != "log" && p.v.is_none() && (p.hot || p.last > b || smi(&p))));
        if let Some(l) = if ask { self.ask_smi() } else { None } {
            for (k, name, v) in &l {
                self.part(true, k, name, *v);
            }
            // one line per NVIDIA GPU, all with a temp: the hottest of them stands for each one the PC itself lost
            let top = l.iter().filter_map(|x| x.2).reduce(f64::max);
            if l.iter().all(|x| x.2.is_some()) && l.len() >= nv.len() {
                for k in nv.iter().filter(|k| !read(self, k)).cloned().collect::<Vec<_>>() {
                    self.part(true, &k, "", top);
                }
            }
        }
        // the log is off: another reading of every GPU takes its place
        let others = |p: &&Part| p.gpu && p.key != "log";
        if self.gpu_log.is_none() && self.parts.iter().any(|p| others(&p)) && self.parts.iter().filter(others).all(|p| p.v.is_some()) {
            self.parts.retain(|p| !(p.gpu && p.key == "log"));
        }
        self.sweep(true);
        self.parts.iter().filter(|p| p.gpu).filter_map(|p| p.v).reduce(f64::max)
    }
    /// (key, name, temp) per NVIDIA GPU; None: no answer
    fn ask_smi(&mut self) -> Option<Vec<(String, String, Option<f64>)>> {
        if paused(self.nv.next) {
            return None;
        }
        // a simulated PC only has the stand-in in its own folder, never the program of the real one
        let nv = match std::env::var_os("FANCURVE_FAKE_HW") {
            Some(d) => std::path::Path::new(&d).join("nvidia-smi.exe").to_str().filter(|p| std::path::Path::new(p).is_file())?.to_string(),
            None => win::on_path("nvidia-smi.exe")?,
        };
        let ms = test_ms("FANCURVE_TEST_NVMS", 5000);
        // the uuid: when a GPU drops out its line is gone, and the others move up
        let a: Vec<String> = ["--query-gpu=temperature.gpu,uuid", "--format=csv,noheader,nounits"].iter().map(|s| s.to_string()).collect();
        let Some(r) = win::run(&nv, &a, ms).ok()? else {
            self.nv.hung += 1;
            let w = hung_wait(self.nv.hung);
            self.nv.next = Some(win::steady().plus(w));
            self.log(&format!("nvidia-smi did not answer in {} s and was ended; next try in {} s, no GPU temp until then", net::n(ms as f64 / 1000.0, 0), net::n(w, 0)));
            return None;
        };
        self.nv = Pause::default();
        let mut v = vec![];
        for (i, l) in r.out.lines().filter(|l| r.code == 0 && !l.trim().is_empty()).enumerate() {
            let mut f = l.split(',').map(|x| x.trim());
            let t = f.next().and_then(|x| x.parse::<f64>().ok()).filter(|v| *v > 0.0 && *v < 120.0);
            let id = f.next().filter(|u| u.starts_with("GPU-")).map(String::from).unwrap_or(i.to_string());
            v.push((format!("smi {id}"), format!("NVIDIA GPU {}", i + 1), t));
        }
        let bad = if r.code != 0 { format!("failed with exit code {}", r.code) } else if !v.iter().any(|x| x.2.is_some()) { "gave no temperature".into() } else { String::new() };
        if self.nv_bad != bad {
            if !bad.is_empty() {
                self.log(&format!("nvidia-smi {bad}: no GPU temp until it answers"));
            }
            self.nv_bad = bad;
        }
        Some(v)
    }
    pub fn read_gpu_load(&mut self) -> Option<f64> {
        let m = self.machine.as_deref()?;
        let of = |i: usize| m.nodes()[i].find(Kind::Load, "GPU Core").and_then(|s| s.value);
        let v: Vec<(String, Option<f64>)> = self.gpu_nodes.iter().map(|i| (hw::node_id(m.nodes(), *i), of(*i))).collect();
        let (meant, other) = follow(&mut self.bound, GPU_LOAD, &v, false);
        self.load_other = other.and_then(|i| v[i].1);
        meant.and_then(|i| v[i].1)
    }
    pub fn read_cpu_power(&mut self) -> Option<f64> {
        if let Some(s) = &self.sim_hdr {
            return s.get("cpuPowerW").dbl();
        }
        if let Some(s) = self.sim_ld.as_ref().filter(|_| self.sim) {
            // one number, or one per poll
            let w = s.get("cpuPowerW");
            return w.num().or(w.arr().get(self.sim_poll.min(w.arr().len().saturating_sub(1))).and_then(|w| w.num()));
        }
        let n = self.refresh_cpu(false)?;
        ["CPU Package", "Package"].iter().find_map(|k| n.find(Kind::Power, k).and_then(|s| s.value).filter(|v| *v >= 0.0 && *v < 1000.0))
    }
    /// (average effective core clock, highest core clock)
    pub fn read_clock(&mut self) -> (Option<f64>, Option<f64>) {
        if self.sim || self.sim_hdr.is_some() || self.sim_ld.is_some() {
            let s = self.sim_hdr.as_ref().or(self.sim_ld.as_ref());
            return s.map(|s| (s.get("cpuMHz").num(), s.get("cpuMaxMHz").num())).unwrap_or_default();
        }
        let Some(n) = self.refresh_cpu(false) else { return (None, None) };
        let v: Vec<(&str, f64)> = n.sensors.iter().filter(|s| s.kind == Kind::Clock).filter_map(|s| s.value.filter(|v| (100.0..=10000.0).contains(v)).map(|v| (s.name.as_str(), v))).collect();
        let core = |n: &str, tail: &str| {
            let n = ["CPU ", "P-", "E-"].iter().find_map(|p| n.strip_prefix(p)).unwrap_or(n);
            n.strip_prefix("Core #").and_then(|n| n.strip_suffix(tail)).is_some_and(|d| !d.is_empty() && d.bytes().all(|c| c.is_ascii_digit()))
        };
        let of = |tail: &str| v.iter().filter(|x| core(x.0, tail)).map(|x| x.1).collect::<Vec<_>>();
        let named = |a: &str, b: &str| v.iter().rev().find(|x| x.0 == a || x.0 == b).map(|x| x.1);
        let mean = |v: &[f64]| (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64);
        let (raw, eff) = (of(""), of(" (Effective)"));
        let avg = named("Cores (Average Effective)", "Core (Average Effective)").or(mean(&eff)).or(named("Cores (Average)", "Core (Average)")).or(mean(&raw));
        (avg, raw.into_iter().reduce(f64::max).or(eff.into_iter().reduce(f64::max)).or(avg))
    }

    // ---- ThrottleStop log ----
    fn tstop_dir(&mut self) -> Option<String> {
        let ini = PathBuf::from(self.cfg.get("throttleStopIni").text());
        let t = files::mtime(&ini).filter(|_| ini.is_file())?;
        if t != self.ts.ini_time {
            self.ts.ini_time = t;
            self.ts.dir = ini.parent().map(|p| p.join("Logs").to_string_lossy().into_owned());
            for l in latin1(&std::fs::read(&ini).ok()?).lines() {
                if let Some((k, v)) = l.split_once('=') {
                    if k.trim().eq_ignore_ascii_case("LogFileDirectory") && !v.trim().is_empty() {
                        self.ts.dir = Some(v.trim().into());
                        break;
                    }
                }
            }
        }
        self.ts.dir.clone()
    }
    fn read_tstop_file(&mut self, p: &std::path::Path, now: T) -> Option<Row> {
        let (b, len) = files::tail(p, 4096).ok()?;
        if len == 0 {
            return None;
        }
        let name = p.to_string_lossy().into_owned();
        if self.ts.file != name || self.ts.cols.is_none() || len < self.ts.len {
            self.ts.cols = None;
            self.ts.file.clear();
            let mut h = vec![0u8; 1024];
            let mut f = std::fs::OpenOptions::new().read(true).open(p).ok()?;
            let n = std::io::Read::read(&mut f, &mut h).ok()?;
            let h = latin1(&h[..n]);
            self.ts.cols = Some(columns(&h[..h.find('\n')?])?);
            self.ts.file = name;
        }
        self.ts.len = len;
        let c = self.ts.cols?;
        let t = latin1(&b);
        let lines: Vec<&str> = t[..t.rfind('\n')?].split('\n').collect();
        let cut = if len > b.len() as u64 { 1 } else { 0 };
        let r = lines[cut.min(lines.len())..].iter().rev().find_map(|l| row(l, &c))?;
        (now.since(r.0).abs() <= self.ts_stale).then_some(r)
    }
    fn read_tstop(&mut self) -> Option<Row> {
        let dir = PathBuf::from(self.tstop_dir()?);
        let now = win::now();
        let r = self.read_tstop_file(&dir.join(format!("{}.txt", now.date())), now);
        if r.is_none() && now.since(now.midnight()) < self.ts_stale {
            return self.read_tstop_file(&dir.join(format!("{}.txt", now.plus(-86400.0).date())), now);
        }
        r
    }
    /// ThrottleStop's old daily logs, on start and once a day
    pub fn prune_tstop(&mut self) {
        let today = win::now().midnight();
        if self.ts.prune_day == Some(today) {
            return;
        }
        self.ts.prune_day = Some(today);
        let keep = self.cfg.get("throttleStopKeepDays").dbl().map(net::rint).unwrap_or(7.0);
        let Some(dir) = self.tstop_dir().filter(|_| keep > 0.0) else { return };
        let cut = today.plus(-keep * 86400.0);
        let mut gone = vec![];
        for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let n = f.file_name().to_string_lossy().into_owned();
            let Some(d) = n.strip_suffix(".txt").filter(|d| d.len() == 10).and_then(|d| T::parse(&format!("{d} 00:00:00"))) else { continue };
            if d >= cut || d >= today || !f.file_type().is_ok_and(|t| t.is_file()) {
                continue;
            }
            if !self.dry {
                if let Err(e) = std::fs::remove_file(f.path()) {
                    self.log(&format!("throttlestop prune failed {n}: {e}"));
                    continue;
                }
            }
            gone.push(n);
        }
        if !gone.is_empty() {
            self.log(&format!("throttlestop prune{}: {} file(s) older than {keep} days in {dir}: {}", if self.dry { " (dry-run, would delete)" } else { "" }, gone.len(), gone.join(", ")));
        }
    }

    // ---- HWiNFO ----
    /// (cpu temp, cpu load); None when it is not there or its numbers stand still
    fn read_hwinfo(&mut self) -> Option<(Option<f64>, Option<f64>)> {
        let v = win::View::open(r"Global\HWiNFO_SENS_SM2")?;
        let poll = i64::from_le_bytes(v.bytes(12, 8)?.try_into().ok()?);
        let utc = win::now().0 / 1000 - win::tz_minutes() * 60;
        if utc - poll > 30 {
            return None;
        }
        let (off, size, num) = (v.u32(32)? as usize, v.u32(36)? as usize, v.u32(40)? as usize);
        let (mut t, mut l) = (None, None);
        for i in 0..num.min(20000) {
            let b = off + i * size;
            let ty = v.u32(b)?;
            if ty != 1 && ty != 7 {
                continue;
            }
            let label = latin1(&v.bytes(b + 12, 128)?);
            let label = label.split('\0').next().unwrap_or("");
            let val = f64::from_le_bytes(v.bytes(b + 284, 8)?.try_into().ok()?);
            if ty == 1 && t.is_none() && label.eq_ignore_ascii_case("CPU Package") {
                t = Some(val);
            }
            if ty == 7 && l.is_none() && label.eq_ignore_ascii_case("Total CPU Usage") {
                l = Some(val);
            }
        }
        self.hwi.good = Some(win::steady());
        Some((t.filter(|t| *t > 0.0 && *t < 120.0), l))
    }
    /// starts HWiNFO, adopts a copy the owner started, restarts its own before the free 12 h limit
    pub fn keep_hwinfo(&mut self) -> Result<(), String> {
        let exe = self.cfg.get("hwinfoExe").text();
        if exe.is_empty() || !std::path::Path::new(&exe).exists() {
            return Ok(());
        }
        let grow = |n: u32| 2f64.powi(n.min(10) as i32).min(60.0);
        if self.hwi.child.is_some() {
            let answers = self.read_hwinfo().is_some();
            let now = win::steady();
            if answers {
                self.hwi.bad = None;
            } else {
                self.hwi.bad = self.hwi.bad.or(Some(now));
            }
            let dead = self.hwi.child.as_mut().is_some_and(|c| !matches!(c.0.try_wait(), Ok(None)));
            if dead || self.hwi.bad.is_some_and(|b| now.since(b) >= 300.0) {
                if let (Some(g), Some(s)) = (self.hwi.good, self.hwi.started) {
                    if g > s.plus(600.0) {
                        self.hwi.fails = 0;
                    }
                }
                self.hwi.fails += 1;
                let w = grow(self.hwi.fails);
                self.hwi.next = Some(now.plus(w * 60.0));
                self.log(&format!("HWiNFO {}; started again in {} min", if dead { "ended" } else { "gave no reading for 5 min and was ended" }, net::n(w, 0)));
                self.stop_hwinfo();
            }
        }
        let mut running = win::processes().into_iter().any(|p| p.2.eq_ignore_ascii_case("HWiNFO64.exe"));
        if self.hwi.adopted.as_ref().is_some_and(|p| p.gone(0)) {
            self.hwi.adopted = None;
            self.hwi.started = None;
        }
        if running && self.hwi.child.is_none() && self.hwi.adopted.is_none() {
            for p in win::processes().into_iter().filter(|p| p.2.eq_ignore_ascii_case("HWiNFO64.exe")) {
                if let Some(h) = win::Proc::open(p.0).filter(|h| h.path().is_some_and(|x| x.eq_ignore_ascii_case(&exe))) {
                    self.hwi.started = h.times().map(|t| win::steady().plus(t.0.since(win::now())));
                    self.hwi.adopted = Some(h);
                    break;
                }
            }
        }
        let lim = self.cfg.get("hwinfoRestartHours").dbl().unwrap_or(11.0);
        if running && self.hwi.started.is_some_and(|s| win::steady().since(s) >= lim * 3600.0) {
            self.log("HWiNFO restart (shared memory 12 h limit)");
            if let Some(p) = self.hwi.adopted.take() {
                if !p.kill() || !p.gone(5000) {
                    self.log("HWiNFO kill failed");
                }
            }
            self.stop_hwinfo();
            running = win::processes().into_iter().any(|p| p.2.eq_ignore_ascii_case("HWiNFO64.exe"));
            if running {
                self.log("HWiNFO still running after kill; no second copy started");
                return Ok(());
            }
        }
        if !running && self.hwi.next.is_none_or(|n| win::steady() >= n) {
            match win::spawn_in_job(&mut std::process::Command::new(&exe), win::NO_WINDOW) {
                Ok(c) => {
                    self.log(&format!("HWiNFO started pid={}", c.0.id()));
                    self.hwi.child = Some(c);
                    self.hwi.started = Some(win::steady());
                    self.hwi.bad = None;
                }
                Err(e) => {
                    self.hwi.fails += 1;
                    self.hwi.next = Some(win::steady().plus(grow(self.hwi.fails) * 60.0));
                    return Err(e.to_string());
                }
            }
        }
        Ok(())
    }
    pub fn stop_hwinfo(&mut self) {
        if let Some((mut c, job)) = self.hwi.child.take() {
            drop(job);
            let _ = c.kill();
            let _ = c.wait();
        }
        self.hwi.started = None;
        self.hwi.bad = None;
    }

    // ---- busy processes when hot (cpu-watch.log) ----
    pub fn cpu_watch(&mut self, temp: Option<f64>, load: Option<f64>) {
        let w = self.cfg.get("cpuWatch").clone();
        if !w.truthy() {
            return;
        }
        let over = |v: Option<f64>, k: &str| v.is_some_and(|v| v >= w.get(k).dbl().unwrap_or(0.0));
        let now = win::steady();
        if !(over(temp, "tempC") || over(load, "loadPct")) || self.watch_at.is_some_and(|t| now.since(t) < w.get("cooldownSec").dbl().unwrap_or(0.0)) {
            return;
        }
        self.watch_at = Some(now);
        let snap = || win::processes().into_iter().filter_map(|p| win::Proc::open(p.0).and_then(|h| h.times()).map(|t| (p.0, p.2, t.1))).collect::<Vec<_>>();
        let a = snap();
        let t0 = std::time::Instant::now();
        std::thread::sleep(std::time::Duration::from_millis(1000));
        win::beat();
        let b = snap();
        let ms = (t0.elapsed().as_secs_f64() * 1000.0).max(1.0);
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1) as f64;
        let mut top: Vec<(String, u32, f64)> = b.iter().filter_map(|x| a.iter().find(|y| y.0 == x.0).map(|y| (win::bare(&x.1), x.0, (x.2 - y.2) * 100.0 / ms / cores))).collect();
        top.sort_by(|a, b| b.2.total_cmp(&a.2));
        top.truncate(w.get("top").dbl().unwrap_or(0.0).max(0.0) as usize);
        let line = format!(
            "{} temp={} load={} top: {}\r\n",
            win::now().log(),
            temp.map(net::g).unwrap_or("n/a".into()),
            load.map(|l| net::n(l, 0) + "%").unwrap_or("n/a".into()),
            top.iter().map(|t| format!("{}({}) {}%", t.0, t.1, net::n(t.2, 1))).collect::<Vec<_>>().join(", ")
        );
        let name = w.get("log").text();
        // next to the config, where the window reads it
        let p = self.out_dir.join(if name.is_empty() { "cpu-watch.log" } else { &name });
        if files::len(&p) > 1 << 20 {
            let _ = files::move_over(&p, &files::with_ext(&p, ".1"));
        }
        let _ = files::append(&p, &line);
    }

    // ---- the weather and the room ----
    pub fn read_ambient_settings(&mut self) {
        let c = self.cfg.clone();
        self.amb_on = self.con("ambientEnabled");
        self.amb_base = self.cnum("ambientBaseC", 25.0);
        self.amb_per_c = self.cnum("ambientRpmPerC", 100.0).max(0.0);
        self.amb_every = self.cnum("ambientEverySec", 900.0).max(60.0);
        let key = if c.get("roomTempC").is_null() { "indoorSetpointC" } else { "roomTempC" };
        let raw = c.get(key).num().or_else(|| c.get(key).dbl().filter(|_| !c.get(key).is_null()));
        self.room_c = raw.unwrap_or(24.0).clamp(10.0, 40.0);
        self.rise_c = c.get("roomRiseC").dbl().unwrap_or(4.0).clamp(0.0, 10.0);
        self.room_fixed = cfg_on(c.get("roomTempFixed")) || c.get("outdoorNudge").dbl() == Some(0.0);
        if let Some(r) = raw.filter(|r| *r != self.room_c) {
            self.log(&format!("roomTempC {} C is outside 10..40: using {} C", net::g(r), net::g(self.room_c)));
        }
        let lo = c.get("location");
        let pick = |a: &str, b: &str| if lo.truthy() && !lo.get(a).is_null() { lo.get(a).clone() } else { c.get(b).clone() };
        let (la, ln) = (pick("latitude", "latitude"), pick("longitude", "longitude"));
        if !la.is_null() && !ln.is_null() {
            match (la.dbl(), ln.dbl()) {
                (Some(a), Some(b)) if (-90.0..=90.0).contains(&a) && (-180.0..=180.0).contains(&b) => {
                    let nm = if lo.get("name").truthy() { lo.get("name").text() } else { c.get("locationName").text() };
                    self.loc = Some((net::rd(a, 2), net::rd(b, 2), if nm.is_empty() { "custom".into() } else { nm }));
                }
                (Some(a), Some(b)) => self.log(&format!("ambient: location {},{} out of range; outdoor temp not fetched, the room-temp floor uses roomTempC alone", net::g(a), net::g(b))),
                _ => self.log("ambient: location unreadable (not a number); outdoor temp not fetched, the room-temp floor uses roomTempC alone"),
            }
        }
        if self.loc.is_none() && self.amb_on && !self.sim {
            self.log("ambient: no location set: the room-temp floor uses roomTempC alone (pick a city in the app, Settings > Location, to let the outdoor temp move it)");
        }
        if self.amb_on && (self.loc.is_some() || self.sim) {
            self.read_ambient_cache();
        }
    }
    fn read_ambient_cache(&mut self) {
        if !self.amb_path.exists() {
            return;
        }
        let c = match files::read(&self.amb_path).and_then(|t| J::parse(&t)) {
            Ok(c) => c,
            Err(e) => return self.log(&format!("ambient cache unreadable: {e}")),
        };
        let (la, lo, _) = self.loc.clone().unwrap_or((0.0, 0.0, String::new()));
        let near = |k: &str, v: f64| c.get(k).dbl().is_some_and(|x| !c.get(k).is_null() && (x - v).abs() <= 0.011);
        let at = c.get("at").text();
        if let (Some(t), true, Some(mut a)) = (c.get("tempC").dbl().filter(|_| !c.get("tempC").is_null()), near("latitude", la) && near("longitude", lo), T::parse(&at)) {
            // an offset or a Z is that instant; none is local time
            let tail = at.get(19..).unwrap_or("").trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
            let off = if tail.starts_with('Z') {
                Some(0)
            } else if tail.len() >= 6 && (tail.starts_with('+') || tail.starts_with('-')) {
                let (h, m) = (tail[1..3].parse::<i64>().unwrap_or(0), tail[4..6].parse::<i64>().unwrap_or(0));
                Some((h * 60 + m) * if tail.starts_with('-') { -1 } else { 1 })
            } else {
                None
            };
            if let Some(o) = off {
                a = T(a.0 + (win::tz_minutes() - o) * 60_000);
            }
            self.weather.out = Some((t, c.get("humidity").clone(), a));
        }
    }
    fn url(&self) -> Option<String> {
        self.loc.as_ref().map(|l| format!("https://api.open-meteo.com/v1/forecast?latitude={}&longitude={}&current=temperature_2m,relative_humidity_2m", net::g(l.0), net::g(l.1)))
    }
    fn set_ambient(&mut self, t: f64, h: J) {
        let now = self.now();
        self.weather.out = Some((t, h.clone(), now));
        self.weather.failed = false;
        let (la, lo, n) = self.loc.clone().unwrap_or_default();
        let z = win::tz_minutes();
        let at = format!("{}.{:03}{}{:02}:{:02}", now.iso(), now.parts().6, if z < 0 { '-' } else { '+' }, z.abs() / 60, z.abs() % 60);
        let o = obj! { "tempC" => t, "humidity" => h, "at" => at, "name" => &n, "latitude" => la, "longitude" => lo, "source" => "open-meteo outdoor" };
        if let Err(e) = files::write_atomic(&self.amb_path, &o.pretty()) {
            self.log(&format!("ambient cache write failed: {e}"));
        }
        self.log(&format!("ambient: outdoor={} C (Open-Meteo, {n}, {},{})", net::n(t, 1), net::g(la), net::g(lo)));
    }
    fn ambient_fail(&mut self, e: &str) {
        if !self.weather.failed {
            self.log(&format!("ambient fetch failed: {e} (retry every {} s; fan unchanged by ambient)", net::g(self.amb_every)));
        }
        self.weather.failed = true;
    }
    pub fn update_ambient(&mut self) {
        if !self.amb_on {
            return;
        }
        if self.sim {
            if let Ok(t) = self.opt.sim_ambient.parse::<f64>() {
                self.weather.out = Some((t, J::Null, self.now()));
            }
            return;
        }
        let Some(url) = self.url() else { return };
        use std::sync::mpsc::TryRecvError::*;
        let now = win::steady();
        if let Some((rx, t0)) = &self.weather.fetch {
            match rx.try_recv() {
                Err(Empty) if now.since(*t0) < 45.0 => {}
                Err(Empty) => {
                    self.weather.stuck = self.weather.fetch.take().map(|f| f.0);
                    self.ambient_fail("timed out");
                }
                Err(Disconnected) => {
                    self.weather.fetch = None;
                    self.ambient_fail("no answer");
                }
                Ok(r) => {
                    self.weather.fetch = None;
                    match r {
                        Ok((t, h)) => self.set_ambient(t, h),
                        Err(e) => self.ambient_fail(&e),
                    }
                }
            }
            return;
        }
        if let Some(rx) = &self.weather.stuck {
            if matches!(rx.try_recv(), Err(Empty)) {
                return;
            }
            self.weather.stuck = None;
        }
        if self.weather.next.is_some_and(|n| now < n) {
            return;
        }
        self.weather.next = Some(now.plus(self.amb_every));
        let (tx, rx) = std::sync::mpsc::channel();
        if std::thread::Builder::new().stack_size(256 << 10).spawn(move || drop(tx.send(fetch_weather(&url)))).is_ok() {
            self.weather.fetch = Some((rx, now));
        }
    }
    /// -AmbientOnce
    pub fn ambient_once(&mut self) -> i32 {
        let Some(url) = self.url().filter(|_| self.amb_on) else {
            self.log("ambient: off (ambientEnabled false or no location set); nothing fetched");
            return 0;
        };
        match fetch_weather(&url) {
            Ok((t, h)) => {
                self.set_ambient(t, h);
                0
            }
            Err(e) => {
                self.log(&format!("ambient fetch failed: {e}"));
                1
            }
        }
    }
    /// the indoor estimate: min(outdoor + roomRiseC, roomTempC), roomTempC alone with a fixed room or no fresh weather
    pub fn indoor(&self, now: T) -> Indoor {
        let (mut out, mut note, mut why) = (None, "outdoor unknown".to_string(), String::new());
        if !self.amb_on {
            why = "ambientEnabled is false".into();
        } else if let Some((t, _, at)) = &self.weather.out {
            let age = now.since(*at);
            if age > 7200.0 {
                let m = net::rint(age / 60.0);
                note = format!("outdoor stale {m} min");
                why = format!("the outdoor temp is {m} min old");
            } else if age < -600.0 {
                let m = net::rint(-age / 60.0);
                note = format!("outdoor dated {m} min ahead");
                why = format!("the outdoor temp is dated {m} min ahead of the clock");
            } else {
                out = Some(*t);
                note = format!("outdoor {}C", net::f1(*t));
            }
        } else {
            why = "no outdoor temp: no location set, or not fetched yet".into();
        }
        let rs = net::f1(self.room_c);
        let (room, basis) = match out {
            _ if self.room_fixed => (self.room_c, format!("fixed roomTempC {rs}C, {note} not used")),
            None => (self.room_c, format!("roomTempC {rs}C, {note}")),
            Some(o) => {
                let w = o + self.rise_c;
                let r = w.min(self.room_c).clamp(10.0, 40.0);
                let ri = net::f1(self.rise_c);
                (r, if w <= self.room_c { format!("{note} +{ri}C unheated, under the AC cap {rs}C") } else { format!("{note} +{ri}C would be {}C, the AC holds roomTempC {rs}C", net::f1(w)) })
            }
        };
        Indoor { room: net::rd(room, 1), out, why, basis }
    }
    /// (lowest rpm for this room, why)
    pub fn ambient_floor(&self, now: T) -> (i32, String) {
        if !self.amb_on {
            return (self.min_rpm, "off".into());
        }
        let ie = self.indoor(now);
        let src = format!("indoor {}C ({})", net::f1(ie.room), ie.basis);
        if ie.room <= self.amb_base {
            return (self.min_rpm, format!("{src} <= {}C +0", net::g(self.amb_base)));
        }
        let add = net::away(self.amb_per_c * (ie.room - self.amb_base) / 100.0) as i32 * 100;
        let f = self.max_rpm.min(self.min_rpm + add);
        (f, format!("{src} +{}", f - self.min_rpm))
    }
}
/// (temp, humidity)
fn fetch_weather(url: &str) -> Result<(f64, J), String> {
    let (code, b) = win::https_get(url, 10, 1 << 20)?;
    if code != 200 {
        return Err(format!("the server answered {code}"));
    }
    let j = J::parse(&String::from_utf8_lossy(&b))?;
    let c = j.get("current");
    let t = c.get("temperature_2m").num().ok_or("no current.temperature_2m in the answer")?;
    Ok((t, c.get("relative_humidity_2m").num().into()))
}
fn test_ms(k: &str, def: u64) -> u64 {
    std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(def)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn throttlestop_rows() {
        let c = columns("Date Time MULTI C0% CKMOD CHIPM BAT_mW \u{b0}C GPU VID POWER").unwrap();
        let r = row("2026-01-02 10:11:12 36.00 12.5 100 100 0 67 55 1.0 20 PL2", &c).unwrap();
        assert_eq!((r.1, r.2, r.3), (67.0, Some(12.5), Some(55.0)));
        assert!(row("2026-01-02 10:11:12 36.00 12.5 100 100 0 0 55", &c).is_none());
        assert!(columns("Date Time").is_none());
    }
    #[test]
    fn pauses_grow() {
        assert_eq!([1, 2, 3, 4, 5, 9].map(hung_wait), [5.0, 10.0, 20.0, 40.0, 60.0, 60.0]);
    }
}
