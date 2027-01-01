//! The only place that writes a fan control. Every write passes `allowed`: board fan headers only, never a GPU fan, never
//! a pump (by name, by the config, by an earlier detection) unless the owner opted that pump in with pumpFixedPct, and
//! then never under 60%; never a control outside "lhmControls". A ThinkPad's fan takes a level from 1 to 7 or goes back to its
//! firmware (`think`, `think_back`): never level 0, never "no limit", no other register. A Razer laptop's fan takes 2000 to 5000
//! rpm or goes back to the laptop (`blade`, `blade_back`): its power mode is read and written back as it is, nothing else.
//!
//! Before the first write of a header its own registers are read and kept in fan-defaults.json, so any later process (the
//! watcher after a crash, -RestoreAuto after a forced end) can hand the header back exactly as the board had it.

use crate::ec::{self, Ec};
use crate::hw::{At, Do, Kind, Machine};
use crate::json::J;
use crate::razer::{Blade, Fail, RPM_MAX, RPM_MIN, ZONES};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// the key to every write (`Machine::write`, `Ec::set_fan`, `Blade::put_mode`, `Blade::put_rpm`): its field is private, so no other module can make one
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
    /// Some = this program drives a Razer laptop's fan: whoever hands back or goes on knows it from here, not from a state
    /// that may not read. The text is the razer-cli of this PC, "" when there is none (then `razerDirect` stands in the file)
    pub razer: Option<String>,
    /// the fan register of a ThinkPad's embedded controller before the first write
    pub thinkpad: Option<u8>,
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
        let mut d = Defaults { path, map: vec![], razer: None, thinkpad: None };
        if let Some(j) = d.path.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| J::parse(&t).ok()) {
            // whatever start of Windows wrote it: giving a ThinkPad's fan back to its firmware is right at any time
            d.thinkpad = j.get("thinkpad").str().and_then(unhex).and_then(|b| b.first().copied());
            if same_start((j.get("bootId").num(), j.get("up").num()), crate::win::boot_id(), crate::win::up_ms()) {
                d.razer = j.get("razer").str().map(String::from).or((j.get("razerDirect").bool() == Some(true)).then(String::new));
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
        self.map.is_empty() && self.razer.is_none() && self.thinkpad.is_none()
    }
    /// before the first write of a razer fan, whichever way it goes. `cli`: razer-cli, "" = there is none
    pub fn take_razer(&mut self, cli: &str) -> Result<(), String> {
        if self.razer.as_deref() == Some("") && !cli.is_empty() {
            // on record already, and by now there is a razer-cli
            self.razer = Some(cli.into());
            let _ = self.save();
        }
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
    /// before the first write of a ThinkPad's fan
    fn take_thinkpad(&mut self, reg: u8) -> Result<(), String> {
        OWED.store(true, SeqCst);
        if self.thinkpad.is_none() {
            self.thinkpad = Some(reg);
            if let Err(e) = self.save() {
                self.thinkpad = None;
                OWED.store(false, SeqCst);
                return Err(format!("fan-defaults.json write failed ({e}): the fan stays with the firmware"));
            }
        }
        Ok(())
    }
    pub fn free_thinkpad(&mut self) {
        OWED.store(false, SeqCst);
        if self.thinkpad.take().is_some() {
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
        let mut j = crate::obj! { "note" => "the board's own fan header settings, read before the first write; used to hand the headers back after a crash. Removed on a normal exit", "bootId" => crate::win::boot_id(), "up" => crate::win::up_ms() as f64, "razer" => self.razer.clone().filter(|p| !p.is_empty()), "headers" => h };
        if self.razer.as_deref() == Some("") {
            // up to 2.1.3 any text in "razer" is started as a program
            j.set("razerDirect", true.into());
        }
        if let Some(r) = self.thinkpad {
            j.set("thinkpad", J::Str(hex(&[r])));
        }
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
        Razer::Rpm(r) => vec!["fan".into(), "rpm".into(), r.clamp(RPM_MIN, RPM_MAX).to_string()],
        Razer::Auto => vec!["fan".into(), "auto".into()],
    }
}

/// A Razer laptop's fan to a speed, the program's own way: the mode it is in first, on record before the first write, manual
/// where it is not, then the speed to both zones, then read back. false = it did not stay: another program has it. A fan taken
/// out of automatic here that then takes no speed goes back to it at once: manual without a speed of ours is no state to leave.
/// On a laptop that does not tell its real speed the write counts only when mode and set speed read back as they were written
pub fn blade(b: &Blade, rpm: i32, d: &mut Defaults, cli: &str) -> Result<bool, Fail> {
    let rpm = rpm.clamp(RPM_MIN, RPM_MAX) / 100 * 100;
    let (mut taken, mut no) = (false, None);
    for _ in 0..2 {
        let was = b.last();
        let now = match b.modes() {
            Ok(m) => Some(m),
            // it was in manual mode a moment ago: the speed alone does it. Also while the mode does not read: a fan that is
            // needed faster never waits for a reading. Only a call that still hangs, or a device that is gone, takes no write
            Err(Fail::Refused(_) | Fail::Slow(_)) if !b.stuck() && was.is_some_and(|m| m.iter().all(|m| m.manual)) => None,
            Err(e) => return Err(e),
        };
        d.take_razer(cli).map_err(Fail::Refused)?;
        let mut bad = None;
        let auto: Vec<_> = ZONES.into_iter().zip(now.into_iter().flatten()).filter(|x| !x.1.manual).collect();
        taken |= !auto.is_empty();
        for (z, m) in &auto {
            bad = bad.or(b.put_mode(*z, m.power, true, Permit(())).err());
        }
        if bad.is_none() {
            // one zone that does not take it never stops the other
            for z in ZONES {
                bad = bad.or(b.put_rpm(z, rpm, Permit(())).err());
            }
        }
        if let Some(e) = bad {
            if taken && !b.stuck() {
                let _ = blade_back(b, crate::win::beat);
            }
            return Err(e);
        }
        match b.holds(rpm) {
            Ok(true) => return Ok(true),
            // taken by the laptop, only not to be read
            Err(Fail::Refused(_) | Fail::Slow(_)) if !b.no_real() => return Ok(true),
            Err(e @ Fail::Gone(_)) => return Err(e),
            Err(e) => no = Some(e),
            Ok(false) if b.no_real() && b.last().is_some_and(|m| m.iter().all(|m| m.manual)) => {
                let has = ZONES.map(|z| b.set_rpm(z).map(|r| r.to_string()).unwrap_or("not read".into()));
                no = Some(Fail::Refused(format!("the laptop has the speed {} / {} rpm after {rpm} was written", has[0], has[1])));
            }
            Ok(false) => no = None,
        }
        if b.stuck() {
            break;
        }
    }
    let Some(e) = no else { return Ok(false) };
    if taken && !b.stuck() {
        let _ = blade_back(b, crate::win::beat);
    }
    Err(e)
}
/// A Razer laptop's fan back to the laptop, read back. One that is there already is not written. For up to 3 s while the
/// device gives no answer; Err(Refused) only when it is certain that the fan did not go back
pub fn blade_back(b: &Blade, beat: fn()) -> Result<(), Fail> {
    let t0 = Instant::now();
    let auto = |m: &[crate::razer::Mode; 2]| m.iter().all(|m| !m.manual);
    let mut n = 0;
    loop {
        n += 1;
        let read = b.modes();
        if read.as_ref().is_ok_and(auto) {
            return Ok(());
        }
        let mut why = read.as_ref().err().cloned();
        // the state does not read: written all the same, with the power mode it had
        for (z, m) in ZONES.into_iter().zip(read.as_ref().ok().copied().or(b.last()).into_iter().flatten()) {
            if m.manual || read.is_err() {
                // one zone that does not take it never stops the other
                why = b.put_mode(z, m.power, false, Permit(())).err().or(why);
            }
        }
        let e = match b.modes() {
            Ok(m) if auto(&m) => return Ok(()),
            Ok(_) => Fail::Refused(format!("the fan is still in manual mode after auto was written{}", why.map(|w| format!(" ({w})")).unwrap_or_default())),
            Err(e) => Fail::Slow(why.unwrap_or(e).to_string()),
        };
        beat();
        if n >= 3 && (matches!(e, Fail::Refused(_)) || t0.elapsed() >= Duration::from_secs(3)) {
            return Err(e);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// what a ThinkPad's fan is asked to do; nothing else is ever sent to change it
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Think {
    /// 1 to 7: the firmware's own level 0 stops the fan and is never asked for
    Level(u8),
    /// back to the firmware
    Auto,
}
/// the PC is about to sleep or signs out: no level is written any more, so the hand-back is the last word
pub static THINK_HOLD: AtomicBool = AtomicBool::new(false);
/// a ThinkPad's fan is on record: this program has to give it back. Without it the fan is somebody else's
static OWED: AtomicBool = AtomicBool::new(false);
/// asked with the chip in hand, so never in the middle of a first write
pub fn owed(ec: &Mutex<Ec>) -> bool {
    let _e = chip(ec);
    OWED.load(SeqCst)
}
/// how a write to a ThinkPad's fan went
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Took {
    Yes,
    /// not written: the PC is about to sleep
    Held,
    /// written, but the register reads this: refused, or taken back at once
    No(u8),
}
fn chip(ec: &Mutex<Ec>) -> MutexGuard<'_, Ec> {
    ec.lock().unwrap_or_else(|e| e.into_inner())
}
/// The fan to a level or back to the firmware, read back. The state before the first write goes on record first: no state,
/// or no record, no level; a hand-back only tries to record it
pub fn think(ec: &Mutex<Ec>, what: Think, d: &mut Defaults) -> Result<Took, String> {
    let e = chip(ec);
    let v = match what {
        Think::Level(l) => l.clamp(1, 7),
        Think::Auto => ec::AUTO,
    };
    let is = |r: u8| r == v || what == Think::Auto && ec::auto(r);
    // looked at with the chip in hand: a hand-back for the sleep comes either before this or after the write
    if what != Think::Auto && THINK_HOLD.load(SeqCst) {
        return Ok(Took::Held);
    }
    match e.fan() {
        Ok(r) if is(r) && (what == Think::Auto || d.thinkpad.is_some()) => return Ok(Took::Yes),
        Ok(r) => {
            let kept = d.take_thinkpad(r);
            if what != Think::Auto {
                kept?;
            }
        }
        Err(e) if d.thinkpad.is_none() => return Err(e),
        _ => {}
    }
    let mut last = Err(String::new());
    for _ in 0..3 {
        last = e.set_fan(v, Permit(())).and_then(|_| e.fan()).map(Took::No);
        if matches!(last, Ok(Took::No(r)) if is(r)) {
            return Ok(Took::Yes);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    last
}
/// The fan back to the firmware: read first (one that is there already is not written), then written and read back for up to
/// 3 s. One that does not go back is run at its highest level, as a board header is at 100%, and stays on record
pub fn think_back(ec: &Mutex<Ec>, mut d: Option<&mut Defaults>, beat: fn()) -> Result<(), String> {
    let t0 = Instant::now();
    let why = loop {
        let e = chip(ec);
        match e.fan() {
            Ok(r) if ec::auto(r) => break String::new(),
            // on record before the write here too; a record that fails stops no hand-back
            Ok(r) => {
                let _ = d.as_mut().map(|d| d.take_thinkpad(r));
            }
            Err(_) => {}
        }
        let w = e.set_fan(ec::AUTO, Permit(()));
        let r = e.fan();
        if r.as_ref().is_ok_and(|r| ec::auto(*r)) {
            break String::new();
        }
        if t0.elapsed() >= Duration::from_secs(3) {
            // only when it is certain that it did not go back: never a level over a hand-back that may have worked
            let full = r.is_ok() && e.set_fan(7, Permit(())).is_ok() && e.fan() == Ok(7);
            break match (r, w) {
                (Ok(r), _) => format!("the fan register reads {r:#04x} after 0x80 was written{}", if full { "; run at its highest step instead" } else { "" }),
                (Err(r), _) => r,
            };
        }
        drop(e);
        beat();
        std::thread::sleep(Duration::from_millis(100));
    };
    if !why.is_empty() {
        return Err(why);
    }
    if let Some(d) = d {
        d.free_thinkpad();
    }
    Ok(())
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
