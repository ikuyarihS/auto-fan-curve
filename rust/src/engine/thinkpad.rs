//! The fan of a Lenovo ThinkPad. Its embedded controller takes no rpm, only a level from 1 to 7, and how fast a level turns
//! differs per model. So minRpm..maxRpm is a scale here: minRpm is level 1, maxRpm is level 7, and what the log and the
//! window show is always the speed the fan reports.
//!
//! In an emergency (the hard ceiling, a lost temperature, three failed polls) the fan goes back to the firmware, not to
//! level 7. Level 7 is the fastest speed a program may set, but on some models the firmware goes faster than that when it is
//! hot, and it has temperature sensors of its own, which still read when ours do not. So only the firmware is never slower
//! than the firmware would be, and it goes on when this program dies in that moment. A curve at its top, with no emergency,
//! is level 7.

use super::*;
use crate::ec::{self, Ec, AUTO};
use crate::fanwrite::{owed, think, think_back, Think, Took, THINK_HOLD};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

type Shared = Arc<Mutex<Ec>>;
/// taken away this often within `TAKEN_SEC`: whoever wants the fan that much keeps it
const TAKEN_MAX: usize = 5;
const TAKEN_SEC: f64 = 600.0;
const TAKEN: &str = "the firmware or another program took the ThinkPad's fan back";
const LEFT: &str = "until fan control is turned off and on";

#[derive(Default)]
pub struct ThinkPad {
    pub ec: Option<Shared>,
    /// this PC is none: not looked for again
    none: bool,
    /// this PC is one, also while its chip does not open: its fan goes over the 5000 rpm of the others
    pub here: bool,
    /// the measured speeds of the levels, from the config
    pub steps: Option<Steps>,
    /// left to the firmware until the next start
    gave_up: bool,
    /// the register's value this program set last and saw there; 0 = not known, set it again
    set: u8,
    /// the last level, for the way down
    level: u8,
    /// when the fan was taken away or did not take a level
    takes: Vec<T>,
    /// polls in a row in which the chip did not answer
    misses: u32,
    /// ms this PC has slept so far
    slept: u64,
    listens: bool,
    said: String,
}

// ---- sleep, sign-out, a closed console: on a thread of its own, also while the loop is busy ----
/// the chip whose fan this program drives
static DRIVEN: Mutex<Option<Shared>> = Mutex::new(None);
static RESUMED: AtomicBool = AtomicBool::new(false);
static QUIT: AtomicBool = AtomicBool::new(false);
/// lines for the log, which belongs to the loop
static NOTES: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Windows signs out or shuts down, or this program was told to close
pub fn quit() -> bool {
    QUIT.load(SeqCst)
}
fn on_session(s: win::Session) {
    let at = win::now().hms();
    let note = |t: String| NOTES.lock().unwrap_or_else(|e| e.into_inner()).push(t);
    let ec = || DRIVEN.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if s == win::Session::Resume {
        if !quit() && THINK_HOLD.swap(false, SeqCst) {
            RESUMED.store(true, SeqCst);
            if ec().is_some_and(|e| owed(&e)) {
                note(format!("fan: awake again at {at}, driven again"));
            }
        }
        return;
    }
    if s == win::Session::End {
        QUIT.store(true, SeqCst);
    }
    // from here on no level is written any more, so the hand-back below is the last word
    let first = !THINK_HOLD.swap(true, SeqCst);
    // a fan that is not on record was left to somebody else, or never ours: not touched
    let mine = ec().filter(|e| owed(e));
    let what = if s == win::Session::End { "sign-out, shutdown or close" } else { "sleep" };
    let r = mine.as_ref().map_or(Ok(()), |e| think_back(e, None, || {}));
    if s == win::Session::End && r.is_ok() {
        // the loop ends by itself now; one that is stuck would be started again by the watcher, into a closing session
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_secs(2));
            std::process::exit(0);
        });
    }
    match r {
        Ok(_) if first && mine.is_some() => note(format!("fan: {what} at {at}, back with the firmware")),
        Ok(_) => {}
        Err(e) => note(format!("fan: WARNING: {what} at {at}, the firmware did not take the fan back: {e}")),
    }
}

/// The speeds of the 7 levels: measured ones from the config (thinkpadRpm), else an even share of minRpm..maxRpm
pub type Steps = [f64; 7];
fn even(min: i32, max: i32) -> Steps {
    std::array::from_fn(|i| min as f64 + (max - min) as f64 * i as f64 / 6.0)
}
/// 7 speeds from the slowest to the fastest level, each at least 100 rpm over the one before; anything else is not used
pub fn steps_of(v: &J) -> Option<Steps> {
    let n: Vec<f64> = v.arr().iter().filter_map(|x| x.dbl()).collect();
    let s: Steps = n.try_into().ok().filter(|_| v.arr().len() == 7)?;
    (s[0] >= 500.0 && s[6] <= 10000.0 && s.windows(2).all(|w| w[1] - w[0] >= 100.0)).then_some(s)
}
/// The level for a wanted speed: the slowest that is fast enough. Up at once; down only when the speed is half a step under
/// the lower level's edge, so a speed near an edge does not hop. `cur` 0 = none yet
fn level(rpm: i32, s: &Steps, cur: u8) -> u8 {
    let r = rpm as f64;
    if r >= s[6] {
        return 7;
    }
    if r <= s[0] {
        return 1;
    }
    let i = (0..6).find(|i| r <= s[i + 1]).unwrap_or(5);
    let at = i as f64 + (r - s[i]) / (s[i + 1] - s[i]);
    let of = |x: f64| 1 + ((x - 1e-9).ceil() as u8).min(6);
    let up = of(at);
    if up >= cur { up } else { of(at + 0.5).min(cur) }
}

/// speeds are asked for in steps of 100 rpm from 2000 on, so the measured ones are compared like that: 5370 is what 5400 gets
fn asked(s: Steps) -> Steps {
    let mut s = s.map(|r| crate::net::away(r / 100.0) * 100.0);
    s[0] = s[0].max(2000.0);
    s
}
fn walk(s: &Steps) -> Vec<i32> {
    let mid = |l: usize| ((s[l - 2] + s[l - 1]) / 200.0).floor() as i32 * 100;
    vec![s[6].ceil() as i32, mid(6), mid(4), mid(2), s[0] as i32]
}

impl Engine {
    /// the chip, opened once; false = this PC is no ThinkPad or the chip cannot be reached (said once)
    fn tp_open(&mut self) -> bool {
        if self.tp.ec.is_none() && !self.tp.none {
            let e = ec::open(&self.here);
            self.tp.here = e.is_some();
            match e {
                None => self.tp.none = true,
                Some(Ok(e)) => self.tp.ec = Some(Arc::new(Mutex::new(e))),
                Some(Err(e)) => self.tp_say(format!("fan: the ThinkPad's embedded controller did not open: {e}")),
            }
        }
        self.tp.ec.is_some()
    }
    fn tp_say(&mut self, t: String) {
        if t != self.tp.said {
            self.log(&t);
            self.tp.said = t;
        }
    }
    /// how often the search for a fan looks again, in polls: soon where there is one that was only busy
    pub fn look_again(&self) -> i64 {
        if self.tp.ec.is_some() && !self.tp.gave_up || self.razer_near() { 10 } else { 100 }
    }
    pub fn find_thinkpad(&mut self) -> bool {
        // read too where another backend is asked for: the speed is shown in any case
        let open = self.tp_open();
        if !["auto", "thinkpad"].contains(&self.backend_pref.as_str()) || self.tp.gave_up {
            return false;
        }
        if !open {
            if self.backend_pref == "thinkpad" && self.tp.none {
                self.tp_say("fan: the config says backend thinkpad, but this PC is not a ThinkPad: no fan is set".into());
            }
            return false;
        }
        if self.opt.busy {
            self.tp_say("fan: another control program holds the ThinkPad's fan: it is only read here".into());
            return false;
        }
        // on record as driven by this program: no read decides whether the fan is ours
        if self.opt.restore_auto && self.defaults.thinkpad.is_some() {
            self.set_backend("thinkpad", "ThinkPad embedded controller".into());
            return true;
        }
        let r = self.tp_ec(|e| Ok((e.fan()?, e.rpm()?)));
        match r {
            Ok((f, r)) if ec::sensible(f, r) => {
                self.set_backend("thinkpad", format!("ThinkPad embedded controller, 7 levels, fan at {r} rpm"));
                self.tp.said.clear();
                true
            }
            Ok((f, r)) => {
                self.tp_say(format!("fan: the ThinkPad's embedded controller reads {f:#04x} at {r} rpm, which is no state to start from: no fan is set"));
                false
            }
            Err(e) => {
                self.tp_say(format!("fan: the ThinkPad's fan cannot be read: {e}"));
                false
            }
        }
    }
    fn tp_ec<R>(&mut self, f: impl FnOnce(&Ec) -> Result<R, String>) -> Result<R, String> {
        let ec = self.tp.ec.clone().ok_or("the ThinkPad's embedded controller is not open")?;
        let r = f(&ec.lock().unwrap_or_else(|e| e.into_inner()));
        win::beat();
        r
    }
    /// this PC's fan is a ThinkPad's and no other backend has it
    fn tp_reads(&self) -> bool {
        self.tp.ec.is_some() && ["thinkpad", "none"].contains(&self.fan)
    }
    /// Some(the speed the fan reports, when it reads) on a ThinkPad
    pub fn tp_rpm(&mut self) -> Option<Option<i32>> {
        self.tp_reads().then(|| self.tp_ec(|e| e.rpm()).ok())
    }
    pub fn tp_cpu(&mut self) -> Option<f64> {
        self.tp.ec.as_ref()?;
        self.tp_ec(|e| Ok(e.cpu())).ok().flatten()
    }
    /// what the fan is set to now, for the log line and fan-auto.json: Some(0) = the firmware runs it, None = not known
    pub fn tp_level(&self) -> Option<u8> {
        (self.fan == "thinkpad" && !self.dry && self.tp.set != 0).then_some(if self.tp.set <= 7 { self.tp.set } else { 0 })
    }
    /// the same as a word of the log line
    pub fn tp_word(&self) -> String {
        match self.tp_level() {
            Some(0) => " level=auto".into(),
            Some(l) => format!(" level={l}"),
            None => String::new(),
        }
    }
    pub fn tp_why(&self) -> String {
        match self.tp_level() {
            Some(0) => "the ThinkPad's firmware runs the fan now".into(),
            Some(l) => format!("this fan has 7 steps, step {l} is the nearest that is fast enough"),
            None => String::new(),
        }
    }
    /// for the check of a fan that got slower: the speed asked for is the one of the level. None while the firmware runs it
    pub fn tp_lap(&self, read: Option<i32>) -> Option<health::Lap> {
        let (min, max) = (self.min_rpm as f64, self.max_rpm as f64);
        let l = self.tp_level().filter(|l| *l > 0)?;
        Some(health::Lap { cmd: self.tp_steps()[l as usize - 1], read: read.map(|r| r as f64), min, max })
    }
    pub fn on_thinkpad(&self) -> bool {
        self.tp_reads()
    }
    /// the levels' speeds as they are asked for
    fn tp_asked(&self) -> Steps {
        self.tp.steps.map(asked).unwrap_or(self.tp_steps())
    }
    fn tp_steps(&self) -> Steps {
        self.tp.steps.unwrap_or(even(self.min_rpm, self.max_rpm))
    }
    /// speeds that walk down through steps 7, 6, 4, 2 and 1: the middle below a step is far enough for the way down
    pub fn tp_calibrate(&self) -> Vec<i32> {
        walk(&self.tp_asked())
    }
    fn tp_goal(&self, rpm: i32) -> u8 {
        // the reason for the firmware and not level 7 is at the top of this file
        if self.ceil { AUTO } else { level(rpm, &self.tp_asked(), self.tp.level) }
    }
    fn tp_notes(&mut self) {
        for t in std::mem::take(&mut *NOTES.lock().unwrap_or_else(|e| e.into_inner())) {
            self.log(&t);
        }
    }

    /// At every poll: is the fan as this program left it, and is that still what it should be? true = set it (again)
    pub fn tp_check(&mut self, want: i32) -> Result<bool, String> {
        self.tp_notes();
        if THINK_HOLD.load(SeqCst) {
            self.tp.set = AUTO;
            return Ok(false);
        }
        // a sleep may have cost the chip its setting: that is nobody taking the fan
        let slept = win::up_ms().saturating_sub(win::awake_ms());
        if RESUMED.swap(false, SeqCst) || slept > self.tp.slept + 3000 {
            self.tp.set = 0;
        }
        self.tp.slept = slept;
        let goal = self.tp_goal(want);
        let reg = match self.tp_ec(|e| e.fan()) {
            Ok(r) => r,
            // Not readable: a change is tried all the same, from the third time on only the hand-back (`tp_miss`). Never an error
            // of the whole poll: the temp and what else there is to show go on
            Err(e) => {
                self.tp_miss(e);
                return Ok(self.tp.misses < 3 && goal != self.tp.set);
            }
        };
        let held = self.tp.set == 0 || reg == self.tp.set || self.tp.set == AUTO && ec::auto(reg);
        if !held && self.tp_lost(TAKEN) {
            return Ok(false);
        }
        if held && self.tp.set != 0 {
            self.tp.misses = 0;
        }
        Ok(!held || goal != self.tp.set)
    }
    /// The fan was taken away, or a level did not get through though the chip answers. true = that was once too often: left to
    /// whoever has it
    fn tp_lost(&mut self, why: &str) -> bool {
        let now = self.steady();
        let window = TAKEN_SEC.max(20.0 * self.interval());
        self.tp.takes.retain(|t| now.since(*t) <= window);
        self.tp.takes.push(now);
        let enough = self.tp.takes.len() >= TAKEN_MAX;
        if enough {
            self.tp_leave(format!("{why} {TAKEN_MAX} times: left to it {LEFT}"));
        }
        enough
    }
    /// the chip did not answer in this poll: said once, from the third time on the fan goes back to the firmware
    fn tp_miss(&mut self, e: String) {
        self.tp.misses += 1;
        if self.tp.misses == 1 {
            self.log(&format!("fan: the ThinkPad's embedded controller does not answer: {e}"));
        }
        if self.tp.misses >= 3 {
            self.tp_fallback();
        }
    }
    /// did the last run leave the fan to somebody else? Then a Turn off has nothing to hand back
    pub fn tp_left(&self) -> bool {
        let Ok((b, _)) = files::tail(&self.log_path, 262144) else { return false };
        let t = String::from_utf8_lossy(&b).into_owned();
        t.lines().rev().filter_map(|l| l.get(20..)).find(|m| m.starts_with("start pid=") || m.starts_with("fan backend: none (") && m.contains(LEFT)).is_some_and(|m| m.contains(LEFT))
    }
    /// stops asking for the fan until the next start
    fn tp_leave(&mut self, why: String) {
        self.tp.gave_up = true;
        // what was learned while the fan was ours; nothing is saved once it is not
        if self.learn_dirty {
            self.save_learn_file();
        }
        self.set_backend("none", why);
        self.log(&format!("fan backend: {} ({})", self.fan, self.fan_why));
        // one that does not go back is tried again at every poll (tp_pending)
        let _ = self.tp_back();
    }
    pub fn tp_set(&mut self, rpm: i32) -> Result<(), String> {
        let goal = self.tp_goal(rpm);
        let ec = self.tp.ec.clone().ok_or("the ThinkPad's embedded controller is not open")?;
        if goal != AUTO && !self.tp.listens {
            // before the first write: from then on a sleep or a sign-out finds the fan to hand back
            *DRIVEN.lock().unwrap_or_else(|e| e.into_inner()) = Some(ec.clone());
            if let Err(e) = win::watch_session(on_session) {
                self.tp_leave(format!("sleep and sign-out cannot be noticed here ({e}): the ThinkPad's fan stays with the firmware"));
                return Ok(());
            }
            self.tp.listens = true;
        }
        self.tp.set = 0;
        let r = think(&ec, if goal == AUTO { Think::Auto } else { Think::Level(goal) }, &mut self.defaults);
        win::beat();
        let why = match r {
            Ok(Took::Yes) => {
                (self.tp.set, self.tp.misses) = (goal, 0);
                if goal != AUTO {
                    self.tp.level = goal;
                    self.drove = true;
                }
                return Ok(());
            }
            // the firmware has the fan until the PC is awake again
            Ok(Took::Held) => {
                self.tp.set = AUTO;
                return Ok(());
            }
            Ok(Took::No(r)) => format!("the fan register reads {r:#04x} after {goal:#04x} was written"),
            Err(ref e) => e.clone(),
        };
        // a calibration measures what it set
        if self.opt.calibrate {
            return Err(why);
        }
        // Not an error of the whole poll (see `tp_check`), but counted: a fan that is never taken is not asked for without end
        match r {
            Err(e) if self.tp.misses > 0 => self.tp_say(format!("fan: the ThinkPad's fan was not set: {e}")),
            Err(e) => {
                self.tp_lost(&format!("the ThinkPad's fan could not be set ({e})"));
            }
            Ok(_) => {
                self.tp_say(format!("fan: the ThinkPad's fan did not take its setting: {why}"));
                // an emergency does not wait: tried for longer, else as fast as it goes
                if !self.tp_lost(TAKEN) && goal == AUTO {
                    let _ = self.tp_back();
                }
            }
        }
        Ok(())
    }
    /// An emergency begins: the fan first, the log after it. A disk that hangs can hold a log line up for seconds. The poll goes
    /// on as usual and finds the fan there
    pub fn tp_emergency(&mut self) {
        if let Some(ec) = self.tp.ec.clone().filter(|_| self.fan == "thinkpad" && !self.dry) {
            let _ = think(&ec, Think::Auto, &mut self.defaults);
            win::beat();
            self.tp.set = 0;
        }
    }
    /// polls that fail: the firmware runs the fan until one works again
    pub fn tp_fallback(&mut self) {
        let Some(ec) = self.tp.ec.clone().filter(|_| self.tp.set != AUTO) else { return };
        let r = think(&ec, Think::Auto, &mut self.defaults);
        win::beat();
        match r {
            Ok(Took::No(_)) => {
                let _ = self.tp_back();
            }
            Ok(_) => {
                self.tp.set = AUTO;
                self.tp_say("fallback: the ThinkPad's fan is back with the firmware until a poll works again".into());
            }
            Err(e) => self.tp_say(format!("fan: WARNING: the firmware did not take the ThinkPad's fan back: {e} (tried again at every poll)")),
        }
    }
    /// the fan back to the firmware, read back; the record goes when that is certain
    pub fn tp_back(&mut self) -> Result<(), String> {
        self.tp_notes();
        let r = if self.tp_open() {
            let ec = self.tp.ec.clone().unwrap();
            think_back(&ec, Some(&mut self.defaults), win::beat)
        } else if self.tp.none {
            // the folder came from another PC: this one has no such fan
            self.defaults.free_thinkpad();
            Ok(())
        } else {
            Err("its embedded controller did not open".into())
        };
        (self.tp.set, self.tp.level) = (0, 0);
        match &r {
            Ok(_) => self.tp.said.clear(),
            Err(e) => self.tp_say(format!("fan: WARNING: the firmware did not take the ThinkPad's fan back: {e}. It is tried again; if this stays, restart the PC")),
        }
        r
    }
    /// a fan that is not driven any more and did not go back yet
    pub fn tp_pending(&mut self) {
        if self.fan != "thinkpad" && self.defaults.thinkpad.is_some() && !self.dry && !self.opt.busy && self.tp_back().is_ok() {
            self.log("fan: the ThinkPad's fan is back with the firmware");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{asked, even, steps_of};
    use crate::json::J;
    fn level(rpm: i32, min: i32, max: i32, cur: u8) -> u8 {
        super::level(rpm, &even(min, max), cur)
    }
    #[test]
    fn measured_speeds_give_the_slowest_level_that_is_fast_enough() {
        let s = steps_of(&J::parse("[3300,3850,4660,4970,5370,5870,7600]").unwrap()).unwrap();
        let at = |r| super::level(r, &s, 0);
        assert_eq!([3000, 3300, 3400, 3850, 4000, 4700, 5000, 5400, 5900, 7600, 8000].map(at), [1, 1, 2, 2, 3, 4, 5, 6, 7, 7, 7]);
        for i in 0..7 {
            assert_eq!(at(s[i] as i32), i as u8 + 1);
        }
        // up and down by 100 rpm around every speed over the slowest one, which is always level 1: it moves once and stays
        for r in (3350..7600).step_by(50) {
            let (mut l, mut moves) = (at(r), 0);
            for k in 0..20 {
                let n = super::level(if k % 2 == 0 { r + 100 } else { r }, &s, l);
                moves += (n != l) as i32;
                l = n;
            }
            assert!(moves <= 1, "{r}: {moves} moves");
        }
        // from full speed all the way down, never slower than asked for
        let mut l = 7;
        for r in (3000..=7600).rev().step_by(100) {
            l = super::level(r, &s, l);
            assert!(l >= at(r));
        }
        assert_eq!(l, 1);
        for bad in ["null", "[]", "[3300,3850,4660,4970,5370,5870]", "[3300,3850,4660,4970,5370,5870,7600,8000]", "[3300,3850,3850,4970,5370,5870,7600]", "[7600,5870,5370,4970,4660,3850,3300]", "[0,3850,4660,4970,5370,5870,7600]", "[3300,\"x\",4660,4970,5370,5870,7600]", "4000"] {
            assert!(steps_of(&J::parse(bad).unwrap()).is_none(), "{bad}");
        }
    }
    #[test]
    fn a_measured_speed_is_reached_by_the_nearest_hundred() {
        for s in ["[3300,3850,4660,4970,5370,5870,7600]", "[3367,3851,4660,4978,5366,5870,7579]", "[1850,2600,3300,4000,4700,5400,6100]", "[3350,3450,3550,3650,3750,3850,3950]"] {
            let raw = steps_of(&J::parse(s).unwrap()).unwrap();
            let a = asked(raw);
            for i in 0..7 {
                let r = (crate::net::away(raw[i] / 100.0) * 100.0).max(2000.0) as i32;
                assert_eq!(super::level(r, &a, 0), i as u8 + 1, "{s}: {r}");
                assert!(i == 6 || super::level(r + 100, &a, 0) > i as u8 + 1, "{s}: {r}");
            }
            // on the way down the loop's lowest speed ends at the slowest level
            assert_eq!(super::level(a[0] as i32, &a, 7), 1, "{s}");
        }
        for s in ["[3300,3850,4660,4970,5370,5870,7600]", "[3367,3851,4660,4978,5366,5870,7579]", "[1850,2600,3300,4000,4700,5400,6100]"] {
            let a = asked(steps_of(&J::parse(s).unwrap()).unwrap());
            let mut l = 0;
            // as set_rpm rounds them
            let v: Vec<u8> = super::walk(&a).into_iter().map(|r| { l = super::level(((crate::net::away(r as f64 / 100.0) * 100.0) as i32).clamp(2000, 8000), &a, l); l }).collect();
            assert_eq!(v, [7, 6, 4, 2, 1], "{s}");
        }
    }
    #[test]
    fn calibrate_walks_through_five_steps() {
        for s in [[3300.0, 3850.0, 4660.0, 4970.0, 5370.0, 5870.0, 7600.0], even(2600, 5000), even(2000, 8000), even(2000, 5000)] {
            let mut l = 0;
            let v: Vec<u8> = super::walk(&s).into_iter().map(|r| { l = super::level(r, &s, l); l }).collect();
            assert_eq!(v, [7, 6, 4, 2, 1], "{s:?}");
        }
    }
    #[test]
    fn levels_rise_with_the_speed_and_do_not_hop() {
        for (min, max) in [(2600, 5000), (2000, 5000), (2600, 2700), (3000, 3000), (2600, 2900)] {
            let mut was = 0;
            for r in (2000..=5000).step_by(100) {
                let l = level(r, min, max, 0);
                assert!((1..=7).contains(&l) && l >= was, "{r} in {min}..{max}: {l} after {was}");
                was = l;
            }
            assert_eq!((level(min - 100, min, max, 5), level(max, min, max, 1), level(max + 100, min, max, 0)), (1, 7, 7), "{min}..{max}");
        }
        assert_eq!([2600, 3000, 3500, 4000, 4600, 5000].map(|r| level(r, 2600, 5000, 0)), [1, 2, 4, 5, 6, 7]);
        // up and down by one step of the curve around every edge: the level moves once and stays
        for edge in (2700..5000).step_by(100) {
            let mut l = level(edge, 2600, 5000, 0);
            let mut moves = 0;
            for i in 0..40 {
                let n = level(if i % 2 == 0 { edge + 100 } else { edge }, 2600, 5000, l);
                moves += (n != l) as i32;
                l = n;
            }
            assert!(moves <= 1, "{edge}: {moves} moves");
        }
        // and all the way down it ends at level 1
        let mut l = 7;
        for r in (2600..=5000).rev().step_by(100) {
            let n = level(r, 2600, 5000, l);
            assert!(n <= l && n >= level(r, 2600, 5000, 0));
            l = n;
        }
        assert_eq!(l, 1);
    }
}
