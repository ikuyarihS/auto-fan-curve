//! The only place that writes a fan control. Every write passes `allowed`: board fan headers only, never a GPU fan, never
//! a pump (by name, by the config, by an earlier detection) unless the owner opted that pump in with pumpFixedPct, and
//! then never under 60%; never a control outside "lhmControls".
//!
//! Before the first write of a header its own registers are read and kept in fan-defaults.json, so any later process (the
//! watcher after a crash, -RestoreAuto after a forced end) can hand the header back exactly as the board had it.

use crate::hw::{At, Do, Kind, Machine};
use crate::json::J;
use std::path::PathBuf;

/// the key to `Machine::write`: its field is private, so no other module can make one
pub struct Permit(());

/// a name that means a pump or a cooler: pump|aio|liquid|coolant|cooler|water
pub fn pump_name(s: &str) -> bool {
    let l = s.to_lowercase();
    ["pump", "aio", "liquid", "coolant", "cooler", "water"].iter().any(|k| l.contains(k))
}

/// what the config and earlier runs say about the headers
#[derive(Default, Clone)]
pub struct Rules {
    /// config lhmControls: the only controls that may be written (empty = every board fan header)
    pub allow: Vec<String>,
    /// header names or ids known to be a pump; "*" = nothing may be written
    pub pumps: Vec<String>,
}
fn has(v: &[String], s: &str) -> bool {
    v.iter().any(|x| x.eq_ignore_ascii_case(s))
}

/// Ok, or why this control is never written. `fixed_pump`: the owner's pumpFixedPct for this header
pub fn allowed(m: &dyn Machine, at: At, r: &Rules, fixed_pump: Option<i32>) -> Result<(), String> {
    let node = m.nodes().get(at.0).ok_or("no such chip")?;
    let s = node.sensors.get(at.1).ok_or("no such control")?;
    if s.kind != Kind::Control || !node.ty.board() {
        return Err(format!("{} is not a board fan header", s.name));
    }
    if has(&r.pumps, "*") {
        return Err("hardware.json unreadable: every header read-only".into());
    }
    let id = format!("{}/{}", node.name, s.name);
    let pump = pump_name(&s.name) || pump_name(&node.name) || has(&r.pumps, &s.name) || has(&r.pumps, &id);
    if pump && !fixed_pump.is_some_and(|p| (60..=100).contains(&p)) {
        return Err(format!("{} is a pump: never written", s.name));
    }
    if !r.allow.is_empty() && !has(&r.allow, &s.name) {
        return Err(format!("{} is not in lhmControls", s.name));
    }
    Ok(())
}

/// the registers each written header had before the first write
pub struct Defaults {
    path: Option<PathBuf>,
    map: Vec<(String, Vec<u8>)>,
    /// the razer-cli this program drives a laptop fan with: whoever hands back or goes on knows it from here, not from a
    /// state that may not read
    pub razer: Option<String>,
}
fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 || !s.is_ascii() {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}
/// is a record (start number, ms since that start) from the Windows start that runs now (`id`, `up`)? Never by the clock: a
/// clock that steps (summer time, a time zone, a time sync) must not cost the way back. Not known counts as yes
fn same_start(rec: (Option<f64>, Option<f64>), id: Option<f64>, up: u64) -> bool {
    rec.1.is_none_or(|u| u <= up as f64) && (rec.0.is_none() || id.is_none() || rec.0 == id)
}
impl Defaults {
    /// `path` None keeps them in memory only. A file of an earlier Windows start is ignored: the board has set its
    /// headers up anew since then
    pub fn open(path: Option<PathBuf>) -> Defaults {
        let mut d = Defaults { path, map: vec![], razer: None };
        if let Some(j) = d.path.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| J::parse(&t).ok()) {
            if same_start((j.get("bootId").num(), j.get("up").num()), crate::win::boot_id(), crate::win::up_ms()) {
                d.razer = j.get("razer").str().map(String::from);
                for (k, v) in j.get("headers").entries() {
                    if let Some(b) = v.str().and_then(unhex) {
                        d.map.push((k.clone(), b));
                    }
                }
            }
        }
        d
    }
    pub fn names(&self) -> Vec<String> {
        self.map.iter().map(|x| x.0.clone()).collect()
    }
    /// nothing driven by this program or an earlier one
    pub fn is_empty(&self) -> bool {
        self.map.is_empty() && self.razer.is_none()
    }
    /// before the first write of a razer fan
    pub fn take_razer(&mut self, cli: &str) -> Result<(), String> {
        if self.razer.is_none() {
            self.razer = Some(cli.into());
            if let Err(e) = self.save() {
                self.razer = None;
                return Err(format!("fan-defaults.json write failed ({e}): the fan stays in auto"));
            }
        }
        Ok(())
    }
    pub fn free_razer(&mut self) {
        if self.razer.take().is_some() {
            let _ = self.save();
        }
    }
    fn get(&self, id: &str) -> Option<Vec<u8>> {
        self.map.iter().find(|x| x.0.eq_ignore_ascii_case(id)).map(|x| x.1.clone())
    }
    fn save(&self) -> Result<(), String> {
        let Some(p) = &self.path else { return Ok(()) };
        if self.is_empty() {
            let _ = std::fs::remove_file(p);
            return Ok(());
        }
        let h = J::Obj(self.map.iter().map(|(k, v)| (k.clone(), J::Str(hex(v)))).collect());
        let j = crate::obj! { "note" => "the board's own fan header settings, read before the first write; used to hand the headers back after a crash. Removed on a normal exit", "bootId" => crate::win::boot_id(), "up" => crate::win::up_ms() as f64, "razer" => self.razer.clone(), "headers" => h };
        crate::files::write_atomic(p, &j.pretty())
    }
}

/// what a Razer laptop fan is asked to do, as razer-cli arguments; nothing else is ever sent to change it
pub enum Razer {
    Manual,
    Rpm(i32),
    Auto,
}
pub fn razer(what: Razer) -> Vec<String> {
    match what {
        Razer::Manual => vec!["fan".into(), "manual".into()],
        Razer::Rpm(r) => vec!["fan".into(), "rpm".into(), r.clamp(2000, 5000).to_string()],
        Razer::Auto => vec!["fan".into(), "auto".into()],
    }
}

fn id(m: &dyn Machine, at: At) -> String {
    let n = &m.nodes()[at.0];
    format!("{}/{}", n.name, n.sensors[at.1].name)
}

/// a header to `pct` percent
pub fn set(m: &mut dyn Machine, at: At, pct: f64, r: &Rules, fixed_pump: Option<i32>, d: &mut Defaults) -> Result<Option<String>, String> {
    allowed(m, at, r, fixed_pump)?;
    if !pct.is_finite() {
        return Err("not a percent".into());
    }
    let k = id(m, at);
    if d.get(&k).is_none() {
        let b = m.read_default(at)?;
        d.map.push((k.clone(), b));
        if let Err(e) = d.save() {
            // no record = no way back after a crash: the header stays with the board
            d.map.retain(|x| x.0 != k);
            return Err(format!("fan-defaults.json write failed ({e}): the header stays with the board"));
        }
    }
    let lo = if fixed_pump.is_some() { 60.0 } else { 0.0 };
    m.write(at, &Do::Percent(pct.clamp(lo, 100.0)), Permit(()))
}

/// a header back to the board. When the board does not take it back it is run at 100% (the second value says so)
pub fn restore(m: &mut dyn Machine, at: At, d: &mut Defaults) -> Result<Option<String>, (String, bool)> {
    let k = id(m, at);
    let Some(b) = d.get(&k) else { return Ok(None) };
    match m.write(at, &Do::Default(b), Permit(())) {
        Ok(t) => {
            d.map.retain(|x| !x.0.eq_ignore_ascii_case(&k));
            let _ = d.save();
            Ok(t)
        }
        Err(e) => {
            let full = m.write(at, &Do::Percent(100.0), Permit(())).is_ok();
            Err((e, full))
        }
    }
}

/// every control some process wrote and did not hand back (its registers are in fan-defaults.json), by id
pub fn restore_all(m: &mut dyn Machine, d: &mut Defaults) -> (Vec<String>, Vec<String>) {
    let mut done = vec![];
    let mut bad = vec![];
    for k in d.names() {
        let mut at = None;
        for (i, n) in m.nodes().iter().enumerate() {
            for (j, s) in n.sensors.iter().enumerate() {
                if s.kind == Kind::Control && n.ty.board() && format!("{}/{}", n.name, s.name).eq_ignore_ascii_case(&k) {
                    at = Some((i, j));
                }
            }
        }
        match at.map(|a| restore(m, a, d)) {
            Some(Ok(_)) => done.push(k),
            Some(Err((e, full))) => bad.push(format!("{k} ({e}{})", if full { "; run at 100%" } else { "" })),
            None => bad.push(format!("{k} (the chip did not open)")),
        }
    }
    (done, bad)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hw::{Node, SimMachine, Ty};

    fn sim(names: &[&str]) -> SimMachine {
        let h: Vec<String> = names.iter().map(|n| format!("{{\"name\":\"{n}\",\"rpm\":[1000]}}")).collect();
        SimMachine::new(&J::parse(&format!("{{\"headers\":[{}]}}", h.join(","))).unwrap())
    }
    #[test]
    fn a_record_belongs_to_one_windows_start() {
        assert!(same_start((Some(7.0), Some(1e6)), Some(7.0), 2_000_000));
        assert!(!same_start((Some(6.0), Some(1e6)), Some(7.0), 2_000_000));
        assert!(!same_start((Some(7.0), Some(3e6)), Some(7.0), 2_000_000));
        assert!(same_start((None, Some(1e6)), None, 2_000_000));
    }
    #[test]
    fn a_pump_is_never_written() {
        let mut d = Defaults::open(None);
        let r = Rules::default();
        let mut m = sim(&["CPU Fan", "System Fan #4 / Pump", "AIO", "Fan X"]);
        assert!(set(&mut m, (0, 1), 50.0, &r, None, &mut d).is_ok());
        for at in [(0, 3), (0, 5)] {
            assert!(set(&mut m, at, 100.0, &r, None, &mut d).is_err());
            assert_eq!(m.held(at), None);
        }
        let known = Rules { pumps: vec!["fan x".into()], ..Default::default() };
        assert!(set(&mut m, (0, 7), 100.0, &known, None, &mut d).is_err());
        let blind = Rules { pumps: vec!["*".into()], ..Default::default() };
        assert!(set(&mut m, (0, 1), 100.0, &blind, None, &mut d).is_err());
        // opted in: held, never under 60%
        set(&mut m, (0, 3), 40.0, &r, Some(80), &mut d).unwrap();
        assert_eq!(m.held((0, 3)), Some(60.0));
        assert!(set(&mut m, (0, 3), 100.0, &r, Some(50), &mut d).is_err());
    }
    #[test]
    fn only_board_headers_on_the_list() {
        struct Gpu(Vec<Node>);
        impl Machine for Gpu {
            fn nodes(&self) -> &[Node] {
                &self.0
            }
            fn update(&mut self, _: usize) {}
            fn held(&mut self, _: At) -> Option<f64> {
                None
            }
            fn read_default(&mut self, _: At) -> Result<Vec<u8>, String> {
                Ok(vec![])
            }
            fn write(&mut self, _: At, _: &Do, _: Permit) -> Result<Option<String>, String> {
                panic!("written")
            }
        }
        let s = crate::hw::Sensor { kind: Kind::Control, name: "GPU Fan".into(), index: 0, value: None };
        let mut g = Gpu(vec![Node { ty: Ty::GpuNvidia, name: "x".into(), sensors: vec![s] }]);
        let mut d = Defaults::open(None);
        assert!(set(&mut g, (0, 0), 50.0, &Rules::default(), None, &mut d).is_err());
        let mut m = sim(&["CPU Fan", "System Fan #1"]);
        let r = Rules { allow: vec!["cpu fan".into()], ..Default::default() };
        assert!(set(&mut m, (0, 1), 50.0, &r, None, &mut d).is_ok());
        assert!(set(&mut m, (0, 3), 50.0, &r, None, &mut d).is_err());
    }
}
