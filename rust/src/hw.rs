//! What the control loop sees of a PC: hardware nodes with sensors, and fan controls. Reading is open to everyone;
//! writing needs a `Permit`, which only `fanwrite` can make. Real boards are in `board`, the simulated ones here.

use crate::ec::{self, Ec};
use crate::fanwrite::Permit;
use crate::json::J;
use crate::razer::{self, Pipe, Report};
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Temperature,
    Fan,
    Control,
    Load,
    Power,
    Clock,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ty {
    Cpu,
    GpuNvidia,
    GpuAmd,
    GpuIntel,
    Motherboard,
    SuperIO,
    EmbeddedController,
}
impl Ty {
    pub fn board(self) -> bool {
        matches!(self, Ty::Motherboard | Ty::SuperIO | Ty::EmbeddedController)
    }
}
#[derive(Clone, Debug)]
pub struct Sensor {
    pub kind: Kind,
    pub name: String,
    pub index: i32,
    pub value: Option<f64>,
}
#[derive(Clone, Debug)]
pub struct Node {
    pub ty: Ty,
    pub name: String,
    pub sensors: Vec<Sensor>,
}
impl Node {
    pub fn find(&self, k: Kind, name: &str) -> Option<&Sensor> {
        self.sensors.iter().find(|s| s.kind == k && s.name.eq_ignore_ascii_case(name))
    }
}
/// a name for a node that stays when others come or go: its own, and which one of that name it is
pub fn node_id(v: &[Node], i: usize) -> String {
    let k = v[..i].iter().filter(|n| n.name == v[i].name).count();
    if k == 0 { v[i].name.clone() } else { format!("{} #{}", v[i].name, k + 1) }
}
/// node index, sensor index
pub type At = (usize, usize);

/// what a fan control is asked to do; made only by `fanwrite`
#[derive(Clone, Debug)]
pub enum Do {
    /// a fixed percent
    Percent(f64),
    /// the board's own setting, as `read_default` saw it before the first write
    Default(Vec<u8>),
}

pub trait Machine {
    fn nodes(&self) -> &[Node];
    fn update(&mut self, node: usize);
    /// Some(percent) while the control is held by software, None while the board drives it
    fn held(&mut self, at: At) -> Option<f64>;
    /// the control's registers now, to hand it back later
    fn read_default(&mut self, at: At) -> Result<Vec<u8>, String>;
    /// carries out a write; the text is a line for the log (simulated boards)
    fn write(&mut self, at: At, what: &Do, permit: Permit) -> Result<Option<String>, String>;
    /// the CPU's own sensor did not open: its driver is not there, or does not answer
    fn cpu_shut(&self) -> bool {
        false
    }
    /// opens that sensor now; the other ones stay open
    fn open_cpu(&mut self, _here: &std::path::Path) -> Result<(), String> {
        Ok(())
    }
    fn set_poll(&mut self, _i: usize) {}
    fn close(&mut self) {}
}

/// -SimHeaders: board headers from a fixture, rpm per poll
pub struct SimMachine {
    nodes: Vec<Node>,
    rpm: Vec<Vec<f64>>,
    held: Vec<Option<f64>>,
    fail_default: Vec<bool>,
    poll: usize,
}
impl SimMachine {
    pub fn new(spec: &J) -> SimMachine {
        let mut m = SimMachine { nodes: vec![], rpm: vec![], held: vec![], fail_default: vec![], poll: 0 };
        let mut sensors = vec![];
        for (i, e) in spec.get("headers").items().iter().enumerate() {
            let name = e.get("name").text();
            m.rpm.push(e.get("rpm").items().iter().filter_map(|x| x.dbl()).collect());
            m.held.push(None);
            m.fail_default.push(spec.get("failDefault").items().iter().any(|x| x.text().eq_ignore_ascii_case(&name)));
            sensors.push(Sensor { kind: Kind::Fan, name: name.clone(), index: i as i32, value: None });
            if e.get("control").bool() != Some(false) {
                sensors.push(Sensor { kind: Kind::Control, name, index: i as i32, value: None });
            }
        }
        m.nodes.push(Node { ty: Ty::SuperIO, name: "SIM".into(), sensors });
        m.update(0);
        m
    }
}
impl Machine for SimMachine {
    fn nodes(&self) -> &[Node] {
        &self.nodes
    }
    fn update(&mut self, _n: usize) {
        for s in self.nodes[0].sensors.iter_mut().filter(|s| s.kind == Kind::Fan) {
            let r = &self.rpm[s.index as usize];
            s.value = Some(if r.is_empty() { 0.0 } else { r[self.poll.min(r.len() - 1)] });
        }
    }
    fn held(&mut self, at: At) -> Option<f64> {
        self.held[self.nodes[at.0].sensors[at.1].index as usize]
    }
    fn read_default(&mut self, _at: At) -> Result<Vec<u8>, String> {
        Ok(vec![])
    }
    fn write(&mut self, at: At, what: &Do, _p: Permit) -> Result<Option<String>, String> {
        let s = &self.nodes[at.0].sensors[at.1];
        let i = s.index as usize;
        match what {
            Do::Percent(p) => {
                self.held[i] = Some(*p);
                Ok(Some(format!("mock: set {} {}%", s.name, crate::net::g(*p))))
            }
            Do::Default(_) if self.fail_default[i] => Err(format!("mock: {} SetDefault refused", s.name)),
            Do::Default(_) => {
                self.held[i] = None;
                Ok(Some(format!("mock: default {}", s.name)))
            }
        }
    }
    fn set_poll(&mut self, i: usize) {
        self.poll = i;
    }
}

/// A whole simulated PC in a folder, for the fault tests (env FANCURVE_FAKE_HW=<folder>): `pc.json` holds the sensors
/// and is read again on each update; every control is a file `<n>.ctl` ("auto <registers>" or "soft <percent>") that
/// outlives the program, as a chip's registers do. Never opened unless the variable is set, and never beside the real
/// hardware. pc.json: { "cpu": {"name","temps":{..},"power":{..},"load":n}, "gpu": {..}, "headers": [{"name","rpm",
/// "control"}], "board": {"temps"}, "failSet": [names], "failDefault": [names], "hang": true, "crash": true, "cpuDriver": false
/// (the CPU temp driver is not installed; true later = it was installed meanwhile, "broken" = there, and does not open) }
pub struct FakeMachine {
    dir: PathBuf,
    nodes: Vec<Node>,
    spec: J,
    shut: bool,
}
impl FakeMachine {
    pub fn open(dir: &str) -> Result<FakeMachine, String> {
        let mut m = FakeMachine { dir: dir.into(), nodes: vec![], spec: J::Null, shut: false };
        m.read()?;
        let d = m.spec.get("cpuDriver");
        m.shut = !d.is_null() && d.bool() != Some(true);
        if m.shut && m.nodes.iter().all(|n| n.ty == Ty::Cpu || n.sensors.is_empty()) {
            return Err("PawnIO did not open (Windows error 2)".into());
        }
        m.read()?;
        for (i, _) in m.spec.get("headers").items().iter().enumerate() {
            let f = m.dir.join(format!("{i}.ctl"));
            if !f.exists() {
                std::fs::write(f, format!("auto {}", 40 + i)).map_err(|e| e.to_string())?;
            }
        }
        Ok(m)
    }
    /// is the driver of the CPU sensor installed there? None = pc.json does not say
    pub fn driver(dir: &str) -> Option<bool> {
        let j = J::parse(&std::fs::read_to_string(PathBuf::from(dir).join("pc.json")).ok()?).ok()?;
        let d = j.get("cpuDriver");
        (!d.is_null()).then(|| d.bool() != Some(false))
    }
    fn read(&mut self) -> Result<(), String> {
        let t = std::fs::read_to_string(self.dir.join("pc.json")).map_err(|e| e.to_string())?;
        self.spec = J::parse(&t)?;
        let s = &self.spec;
        let mut nodes = vec![];
        let vals = |o: &J, k: &str, kind: Kind, v: &mut Vec<Sensor>| {
            for (n, x) in o.get(k).entries() {
                v.push(Sensor { kind, name: n.clone(), index: v.len() as i32, value: x.num() });
            }
        };
        for (key, ty) in [("cpu", Ty::Cpu), ("gpu", Ty::GpuNvidia), ("gpu2", Ty::GpuNvidia), ("gpuAmd", Ty::GpuAmd)] {
            let c = s.get(key);
            if c.is_obj() {
                let mut v = vec![];
                if !(self.shut && key == "cpu") {
                    vals(c, "temps", Kind::Temperature, &mut v);
                    vals(c, "power", Kind::Power, &mut v);
                }
                vals(c, "load", Kind::Load, &mut v);
                vals(c, "clock", Kind::Clock, &mut v);
                nodes.push(Node { ty, name: c.get("name").text(), sensors: v });
            }
        }
        let mut v = vec![];
        vals(s.get("board"), "temps", Kind::Temperature, &mut v);
        for (i, h) in s.get("headers").items().iter().enumerate() {
            v.push(Sensor { kind: Kind::Fan, name: h.get("name").text(), index: i as i32, value: h.get("rpm").num() });
            if h.get("control").bool() != Some(false) {
                v.push(Sensor { kind: Kind::Control, name: h.get("name").text(), index: i as i32, value: None });
            }
        }
        nodes.push(Node { ty: Ty::SuperIO, name: "FAKE".into(), sensors: v });
        self.nodes = nodes;
        Ok(())
    }
    fn file(&self, at: At) -> PathBuf {
        self.dir.join(format!("{}.ctl", self.nodes[at.0].sensors[at.1].index))
    }
    fn fails(&self, key: &str, at: At) -> bool {
        let n = &self.nodes[at.0].sensors[at.1].name;
        self.spec.get(key).items().iter().any(|x| x.text().eq_ignore_ascii_case(n))
    }
}
impl Machine for FakeMachine {
    fn nodes(&self) -> &[Node] {
        &self.nodes
    }
    fn cpu_shut(&self) -> bool {
        self.shut
    }
    fn open_cpu(&mut self, _here: &std::path::Path) -> Result<(), String> {
        let t = std::fs::read_to_string(self.dir.join("pc.json")).map_err(|e| e.to_string())?;
        if J::parse(&t)?.get("cpuDriver").bool() != Some(true) {
            return Err("PawnIO did not open (Windows error 2)".into());
        }
        self.shut = false;
        Ok(())
    }
    fn update(&mut self, node: usize) {
        let n = self.nodes.len();
        let mut keep = std::mem::take(&mut self.nodes);
        let ok = self.read().is_ok() && self.nodes.len() == n;
        if ok {
            keep[node] = self.nodes[node].clone();
        }
        self.nodes = keep;
        // the control program only, unless a test sets the variable for all: then every process that reads a sensor hangs
        if std::env::var_os("FANCURVE_WORKER").is_some() {
            if self.spec.get("crash").bool() == Some(true) {
                std::process::abort();
            }
            while self.spec.get("hang").bool() == Some(true) {
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            if self.spec.get("panic").bool() == Some(true) {
                panic!("fake: panic");
            }
        }
    }
    fn held(&mut self, at: At) -> Option<f64> {
        std::fs::read_to_string(self.file(at)).ok()?.strip_prefix("soft ")?.trim().parse().ok()
    }
    fn read_default(&mut self, at: At) -> Result<Vec<u8>, String> {
        std::fs::read(self.file(at)).map_err(|e| e.to_string())
    }
    fn write(&mut self, at: At, what: &Do, _p: Permit) -> Result<Option<String>, String> {
        let name = self.nodes[at.0].sensors[at.1].name.clone();
        let (key, b) = match what {
            Do::Percent(p) => ("failSet", format!("soft {}", crate::net::g(*p)).into_bytes()),
            Do::Default(d) => ("failDefault", d.clone()),
        };
        if self.fails(key, at) {
            return Err(format!("fake: {name} refused"));
        }
        std::fs::write(self.file(at), b).map_err(|e| e.to_string())?;
        Ok(None)
    }
}

/// The embedded controller of a simulated ThinkPad (same folder, `pc.json`: "maker", "version" and "ec"), port by port: a byte
/// that comes while the chip is busy, or a read of an answer that belongs to Windows, is a line in the log. The fan register
/// is the file `ec.2f` (two hex digits) and outlives the program as the chip does. `ec.log` has every byte sent
/// ("<pid> out 66 81") and every register written ("<pid> write 2f 03 record=1", 1 = the fan's old state was on record by
/// then). "ec": { "auto": rpm with the firmware, "levels": [8 speeds], "regs": {"78": 74}, "busy": true or for how many looks
/// after each byte, "mute": true (never answers), "foreign": true or for how many looks at first (an answer for Windows),
/// "refuse": [values the fan register does not take], "absent": true (the module does not load) }
pub struct FakeEc {
    dir: PathBuf,
    s: std::cell::RefCell<EcState>,
    /// log lines of the command under way, written in one go: the real chip waits for no disk
    lines: std::cell::RefCell<String>,
}
#[derive(Default)]
struct EcState {
    spec: J,
    /// 0 = waits for a command, 1 = read: the register, 2 = write: the register, 3 = write: the value
    step: u8,
    reg: u8,
    answer: Option<u8>,
    busy: f64,
    foreign: f64,
    /// looks at the status while `foreign` is true: at every eighth Windows has just fetched its answer and asks again
    looks: u32,
    /// `late`: the answer and when it comes; once, or again for a changed spec
    late: Option<(u8, std::time::Instant)>,
    was_late: String,
    /// `lost`: answers so far; every so many is taken by Windows
    answers: u32,
    /// `rests`: the last command; after so many ms without one the first answer is lost
    last: Option<std::time::Instant>,
    /// `windows`: where an answer of ours is lost, one with this value that Windows asked for comes instead, for so many looks
    win: Option<(u8, u32)>,
    rested: bool,
    speed: i32,
}
impl FakeEc {
    /// None = the simulated PC is no ThinkPad
    pub fn open(dir: &str) -> Option<Result<Ec, String>> {
        let dir = PathBuf::from(dir);
        let j = J::parse(&std::fs::read_to_string(dir.join("pc.json")).ok()?).ok()?;
        if !ec::is_thinkpad(&j.get("maker").text(), &j.get("version").text()) {
            return None;
        }
        if ec::other_fan(&j.get("bios").text()) {
            return Some(Err(ec::OTHER_FAN.into()));
        }
        let spec = j.get("ec").clone();
        if !spec.is_obj() || spec.get("absent").bool() == Some(true) {
            return Some(Err("LpcACPIEC.bin: not there".into()));
        }
        let f = dir.join("ec.2f");
        if !f.exists() {
            let _ = std::fs::write(f, "80");
        }
        // a lock of its own: the real one belongs to the real chip of the PC the tests run on
        let lock = format!(r"Local\FanCurveFakeEc-{}", dir.to_string_lossy().to_lowercase().replace(['\\', '/'], "_"));
        let foreign = spec.get("foreign").num().unwrap_or(0.0);
        Some(Ec::new(Box::new(FakeEc { dir, s: EcState { spec, foreign, ..Default::default() }.into(), lines: Default::default() }), &lock))
    }
    fn log(&self, t: &str) {
        *self.lines.borrow_mut() += &format!("{} {t}\n", std::process::id());
    }
    fn flush(&self) {
        let t = std::mem::take(&mut *self.lines.borrow_mut());
        if !t.is_empty() {
            let _ = crate::files::append(&self.dir.join("ec.log"), &t);
        }
    }
    fn fan(&self) -> u8 {
        // the test may be writing it now
        (0..50).find_map(|_| std::fs::read_to_string(self.dir.join("ec.2f")).ok().and_then(|t| u8::from_str_radix(t.trim(), 16).ok()).or_else(|| { std::thread::sleep(std::time::Duration::from_millis(2)); None })).unwrap_or(0xff)
    }
}
impl ec::Ports for FakeEc {
    fn inb(&self, port: u16) -> Option<u8> {
        let s = &mut *self.s.borrow_mut();
        if port == ec::DATA {
            if let Some((v, _)) = s.win.take() {
                self.log("took one for Windows");
                return Some(v);
            }
            if s.answer.is_none() && s.step == 0 && std::fs::remove_file(self.dir.join("ec.obf")).is_ok() {
                self.log("took a left answer");
                self.flush();
                return Some(0x5a);
            }
            if s.answer.is_none() {
                self.log("drained an answer for Windows");
                self.flush();
            }
            return Some(s.answer.take().unwrap_or(0x5a));
        }
        if [0, 9].contains(&s.step) && s.answer.is_none() {
            if let Some(j) = std::fs::read_to_string(self.dir.join("pc.json")).ok().and_then(|t| J::parse(&t).ok()) {
                s.spec = j.get("ec").clone();
            }
        }
        if let Some((a, _)) = s.late.filter(|l| l.1 <= std::time::Instant::now()) {
            (s.answer, s.late) = (Some(a), None);
        }
        if s.late.is_some() {
            return Some(ec::IBF);
        }
        if let Some((v, n)) = s.win {
            s.win = (n > 0).then(|| (v, n - 1));
            return Some(if n > 40 { 0 } else { ec::OBF });
        }
        let on = |k: &str| s.spec.get(k).bool() == Some(true);
        let mut v = 0;
        if on("busy") || s.busy > 0.0 {
            s.busy -= 1.0;
            v |= ec::IBF;
        }
        let lively = s.step == 0 && s.answer.is_none() && on("foreign");
        s.looks += lively as u32;
        if lively && s.looks % 8 == 0 {
            return Some(ec::IBF);
        }
        if s.answer.is_some() || s.step == 0 && (lively || s.foreign > 0.0 || self.dir.join("ec.obf").exists()) {
            v |= ec::OBF;
            s.foreign -= (s.step == 0) as i32 as f64;
        }
        Some(v)
    }
    fn outb(&self, port: u16, v: u8) -> bool {
        let s = &mut *self.s.borrow_mut();
        if port == ec::CMD {
            // of a command that was given up
            self.flush();
        }
        self.log(&format!("out {port:02x} {v:02x}"));
        if s.busy > 0.0 {
            self.log("too early");
        }
        s.busy = s.spec.get("busy").num().unwrap_or(0.0);
        if port == ec::CMD {
            let gap = s.last.replace(std::time::Instant::now()).map_or(f64::MAX, |t| t.elapsed().as_secs_f64() * 1000.0);
            s.rested = s.spec.get("rests").num().is_some_and(|ms| gap > ms);
            s.answer = None;
            s.step = match v {
                ec::READ => 1,
                ec::WRITE => 2,
                _ => 0,
            };
            return true;
        }
        match std::mem::take(&mut s.step) {
            1 => {
                self.flush();
                if v == 0x84 {
                    let f = self.fan();
                    let l = s.spec.get("levels").items().get(f as usize).and_then(|x| x.num());
                    s.speed = if ec::auto(f) { s.spec.get("auto").num().unwrap_or(5373.0) } else { l.unwrap_or(1300.0 + 600.0 * f as f64) } as i32;
                }
                let a = match v {
                    ec::FAN => self.fan(),
                    0x84 => s.speed as u8,
                    0x85 => (s.speed >> 8) as u8,
                    r => s.spec.get("regs").get(&format!("{r:02x}")).num().unwrap_or(0.0) as u8,
                };
                s.answer = Some(a).filter(|_| s.spec.get("mute").bool() != Some(true));
                let late = s.spec.get("late").num().filter(|_| s.was_late != s.spec.pretty());
                if let (Some(ms), Some(a)) = (late, s.answer) {
                    s.was_late = s.spec.pretty();
                    s.late = Some((a, std::time::Instant::now() + std::time::Duration::from_millis(ms as u64)));
                    (s.answer, s.step) = (None, 0);
                    return true;
                }
                if s.answer.is_some() {
                    s.answers += 1;
                    if s.rested || s.spec.get("lost").num().is_some_and(|n| s.answers % (n as u32).max(1) == 0) {
                        self.log("lost");
                        s.answer = None;
                        s.win = s.spec.get("windows").num().map(|v| (v as u8, 60));
                    }
                }
                // one that never answers waits for the next command
                s.step = if s.answer.is_none() { 9 } else { 0 };
            }
            2 => (s.reg, s.step) = (v, 3),
            3 => {
                let rec = self.dir.parent().and_then(|p| std::fs::read_to_string(p.join("fan-defaults.json")).ok()).is_some_and(|t| t.contains("\"thinkpad\""));
                self.log(&format!("write {:02x} {v:02x} record={}", s.reg, rec as i32));
                self.flush();
                if s.reg == ec::FAN && !s.spec.get("refuse").items().iter().any(|x| x.num() == Some(v as f64)) {
                    let _ = std::fs::write(self.dir.join("ec.2f"), format!("{v:02x}"));
                }
            }
            _ => {}
        }
        true
    }
}

/// The fan device of a simulated Razer laptop (same folder, `pc.json`: "maker", "sku" and "razer"), report by report. What it
/// holds is the file `razer.state` ("<power mode> <auto|manual> <speed set / 100>" for zone 1, then zone 2) and outlives the
/// program as the laptop does; a test that writes it is another program that changes the fan. `razer.log` has every question
/// ("<pid> ask 0d82 00 01 00 00"), every write ("<pid> write 0d01 00 01 1e record=1", 1 = the fan was on record by then) and
/// every call that hangs ("<pid> hangs"). "razer": { "pid": "028b", "outside": true (plugged in, not a part of the PC),
/// "power": [0, 0] at first, "auto": the real speed in auto mode (3200), "real": [the real speeds, whatever is set],
/// "busy": true or for how many looks at each answer, "wrongId" / "wrongCmd" / "badCrc": true or every so many answers (another
/// program asked at the same time), "slow": ms per call, "hang": true (until it is false; then the call fails), "absent": true,
/// "status": {"0d82": 5} answered to that command ("0d88 02": for that zone only), "keeps": 2000 (says yes to every speed and
/// has this one), "refuseAuto": true (status 3) or "quietly" (done, it says, and is not),
/// "takesBack": true (another program puts auto back right after every speed) }
pub struct FakeRazer {
    dir: PathBuf,
    spec: J,
    answer: Report,
    looks: u32,
    answers: u32,
}
impl FakeRazer {
    fn json(dir: &std::path::Path) -> J {
        // a test may be writing it now
        for _ in 0..50 {
            if let Some(j) = std::fs::read_to_string(dir.join("pc.json")).ok().and_then(|t| J::parse(&t).ok()) {
                return j;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        J::Null
    }
    /// (maker, SKU) of the simulated PC
    pub fn who(dir: &str) -> (String, String) {
        let j = Self::json(dir.as_ref());
        (j.get("maker").text(), j.get("sku").text())
    }
    /// as `razer::hid::find` does it: a model that is not known only when it is a part of the PC
    pub fn find(dir: &str, only: Option<u16>) -> Option<razer::Found> {
        let dir = PathBuf::from(dir);
        let spec = Self::json(&dir).get("razer").clone();
        let on = |k: &str| spec.get(k).bool() == Some(true);
        if !spec.is_obj() || on("absent") {
            return None;
        }
        let pid = spec.get("pid").num().map(|n| n as u16).or_else(|| u16::from_str_radix(spec.get("pid").text().trim_start_matches("0x"), 16).ok()).unwrap_or(0x028b);
        if only.is_some_and(|o| o != pid) || razer::model(pid).is_none() && on("outside") {
            return None;
        }
        let f = dir.join("razer.state");
        if !f.exists() {
            let p = |i: usize| spec.get("power").items().get(i).and_then(|x| x.num()).unwrap_or(0.0);
            let _ = std::fs::write(f, format!("{} auto 32 {} auto 32", p(0), p(1)));
        }
        Some((pid, Box::new(FakeRazer { dir, spec, answer: [0; razer::LEN], looks: 0, answers: 0 })))
    }
    fn log(&self, t: &str) {
        let _ = crate::files::append(&self.dir.join("razer.log"), &format!("{} {t}\n", std::process::id()));
    }
    /// (power mode, manual?, speed set / 100) per zone
    fn state(&self) -> [(u8, bool, u8); 2] {
        let read = || {
            let t = std::fs::read_to_string(self.dir.join("razer.state")).ok()?;
            let w: Vec<&str> = t.split_whitespace().collect();
            let z = |i: usize| Some((w.get(i)?.parse().ok()?, *w.get(i + 1)? == "manual", w.get(i + 2)?.parse().ok()?));
            Some([z(0)?, z(3)?])
        };
        (0..50).find_map(|_| read().or_else(|| { std::thread::sleep(std::time::Duration::from_millis(2)); None })).unwrap_or_default()
    }
    fn keep(&self, s: [(u8, bool, u8); 2]) {
        let t = s.map(|z| format!("{} {} {}", z.0, if z.1 { "manual" } else { "auto" }, z.2)).join(" ");
        let _ = std::fs::write(self.dir.join("razer.state"), t);
    }
    fn on(&self, k: &str) -> bool {
        self.spec.get(k).bool() == Some(true)
    }
    /// every so many answers, or each of them
    fn nth(&self, k: &str) -> bool {
        self.on(k) || self.spec.get(k).num().is_some_and(|n| self.answers % (n as u32).max(1) == 0)
    }
    fn wait(&mut self) -> Result<(), String> {
        let read = |s: &mut Self| s.spec = Self::json(&s.dir).get("razer").clone();
        read(self);
        if self.on("hang") {
            self.log("hangs");
            while self.on("hang") {
                std::thread::sleep(std::time::Duration::from_millis(50));
                read(self);
            }
            return Err("Windows error 995".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(self.spec.get("slow").num().unwrap_or(0.0) as u64));
        if self.on("absent") || !self.spec.is_obj() { Err("Windows error 1167".into()) } else { Ok(()) }
    }
}
impl Pipe for FakeRazer {
    fn set(&mut self, r: &Report) -> Result<(), String> {
        self.wait()?;
        let cmd = (r[7] as u16) << 8 | r[8] as u16;
        let args = r[9..9 + r[6] as usize].iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ");
        let write = cmd & 0x80 == 0;
        if write {
            let j = self.dir.parent().and_then(|p| std::fs::read_to_string(p.join("fan-defaults.json")).ok()).and_then(|t| J::parse(&t).ok()).unwrap_or_default();
            self.log(&format!("write {cmd:04x} {args} record={}", (j.get("razer").str().is_some() || j.get("razerDirect").bool() == Some(true)) as i32));
        } else {
            self.log(&format!("ask {cmd:04x} {args}"));
        }
        let mut s = self.state();
        let i = (r[10] as usize).clamp(1, 2) - 1;
        let refuse = cmd == razer::PUT_MODE && r[12] == 0 && !self.spec.get("refuseAuto").is_null() && self.spec.get("refuseAuto").bool() != Some(false);
        let st = self.spec.get("status");
        let bad = st.get(&format!("{cmd:04x}")).num().or(st.get(&format!("{cmd:04x} {:02x}", r[10])).num()).map(|n| n as u8).or((refuse && self.on("refuseAuto")).then_some(3));
        let mut a = *r;
        a[1] = bad.unwrap_or(2);
        if bad.is_none() {
            match cmd {
                razer::GET_MODE => (a[11], a[12]) = (s[i].0, s[i].1 as u8),
                razer::GET_SET => a[11] = s[i].2,
                razer::GET_REAL => {
                    let own = self.spec.get("real").items().get(i).and_then(|x| x.num());
                    a[11] = (own.unwrap_or(if s[i].1 { s[i].2 as f64 * 100.0 } else { self.spec.get("auto").num().unwrap_or(3200.0) }) / 100.0) as u8;
                }
                razer::PUT_MODE if !refuse => (s[i].0, s[i].1) = (r[11], r[12] == 1),
                razer::PUT_SPEED => s[i].2 = self.spec.get("keeps").num().map(|k| (k / 100.0) as u8).unwrap_or(r[11]),
                razer::PUT_MODE => {}
                _ => a[1] = 5,
            }
            if cmd == razer::PUT_SPEED && self.on("takesBack") {
                (s[0].1, s[1].1) = (false, false);
            }
            if write {
                self.keep(s);
            }
        }
        a[89] = a[3..89].iter().fold(0, |x, b| x ^ b);
        self.answers += 1;
        self.looks = 0;
        if self.nth("wrongId") {
            a[2] = a[2].wrapping_add(77);
        }
        if self.nth("wrongCmd") {
            // a right answer to another question
            (a[8], a[89]) = (a[8] ^ 1, a[89] ^ 1);
        }
        if self.nth("badCrc") {
            a[89] ^= 0x55;
        }
        self.answer = a;
        Ok(())
    }
    fn get(&mut self) -> Result<Report, String> {
        self.wait()?;
        self.looks += 1;
        let mut a = self.answer;
        if self.on("busy") || self.spec.get("busy").num().is_some_and(|n| self.looks as f64 <= n) {
            a[1] = 1;
        }
        Ok(a)
    }
}
