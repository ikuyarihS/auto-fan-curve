//! What the control loop sees of a PC: hardware nodes with sensors, and fan controls. Reading is open to everyone;
//! writing needs a `Permit`, which only `fanwrite` can make. Real boards are in `board`, the simulated ones here.

use crate::fanwrite::Permit;
use crate::json::J;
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
/// "control"}], "board": {"temps"}, "failSet": [names], "failDefault": [names], "hang": true, "crash": true }
pub struct FakeMachine {
    dir: PathBuf,
    nodes: Vec<Node>,
    spec: J,
}
impl FakeMachine {
    pub fn open(dir: &str) -> Result<FakeMachine, String> {
        let mut m = FakeMachine { dir: dir.into(), nodes: vec![], spec: J::Null };
        m.read()?;
        for (i, _) in m.spec.get("headers").items().iter().enumerate() {
            let f = m.dir.join(format!("{i}.ctl"));
            if !f.exists() {
                std::fs::write(f, format!("auto {}", 40 + i)).map_err(|e| e.to_string())?;
            }
        }
        Ok(m)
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
                vals(c, "temps", Kind::Temperature, &mut v);
                vals(c, "power", Kind::Power, &mut v);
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
