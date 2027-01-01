//! The fan of a Razer laptop: which way it is driven, set, read and handed back. The program's own way (`crate::razer`) comes
//! first; razer-cli is there for a laptop where that one finds no device or gets no answer at the start. One run has one way.
//! Only a hand-back may take the other one, after the first has ended: a fan must never be left where it is.

use super::sensors::{hung_wait, paused, Call, Pause};
use super::*;
use crate::fanwrite::{blade, blade_back, Defaults, Razer};
use crate::razer::{self, Blade, Fail};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Via {
    /// not settled: the hand-back of an earlier run picks what works
    #[default]
    Open,
    Direct,
    Cli,
}
/// a fan that is gone is quick to ask for, so the pause stays short: it may be back any moment
const GONE_SEC: f64 = 10.0;
/// a call that hangs at the start gets this long to come back before the way is chosen without it
const HANG_MS: u64 = 3000;
/// and this long before a hand-back goes on to razer-cli. With razer-cli's own limit (10 s) that stays inside the 30 s a
/// hand-back program has
pub(super) const BACK_MS: u64 = 8000;
/// so many lines about a fan that is taken back, in so many seconds
const TAKE_LINES: usize = 3;
const TAKE_SEC: f64 = 600.0;
/// after so many speeds in a row that the laptop did not take, its own automatic has the fan, for so many seconds
const NO_SPEED: u32 = 3;
const REST_SEC: f64 = 30.0;

#[derive(Default)]
pub struct RazerFan {
    /// razer-cli, when there is one
    pub(super) path: Option<String>,
    pub(super) pause: Pause,
    pub(super) cli_pause: Pause,
    /// the last start of razer-cli ran to its end and said no; one that hung or was not even started says nothing
    pub(super) cli_no: bool,
    pub(super) via: Via,
    /// taken without an answer at the start: every question comes before the first write
    unproven: bool,
    /// a call of ours hung at the start, so razer-cli could not be tried: the way is chosen when the call has come back
    open_choice: bool,
    blade: Option<Arc<Blade>>,
    /// this PC is no Razer laptop: not looked for again
    none: bool,
    /// a model nobody tried yet, only watched: the line that says so
    pub(super) watch: String,
    /// the last write did not stay: somebody else has the fan
    pub(super) lost: bool,
    /// who has the fan when this app does not (`Engine::razer_has`)
    has: &'static str,
    /// the same as the log said it last
    told: &'static str,
    /// when a line about a fan taken back was written
    takes: Vec<T>,
    hushed: bool,
    /// the last check of the fan's state got no answer
    blind: bool,
    /// speeds in a row that a laptop which answers did not take
    no_speed: u32,
    /// until then the laptop's own automatic has the fan
    rests: Option<T>,
    /// the real speed of both zones in this poll
    real: Option<[i32; 2]>,
    read: bool,
    /// when the log said that it does not read
    unread_at: Option<T>,
    /// how the lines began that the log has already: a reason in them may change with every look
    said: Vec<String>,
}
impl RazerFan {
    /// the laptop does not tell the speed its fans have
    fn no_real(&self) -> bool {
        self.blade.as_ref().is_some_and(|b| b.no_real())
    }
    /// a call of ours was given up and is still in the driver
    pub(super) fn hangs(&self) -> bool {
        self.blade.as_ref().is_some_and(|b| b.stuck())
    }
    /// waits `ms` at most until none is; false = it still hangs
    pub(super) fn rest(&self, ms: u64) -> bool {
        self.blade.as_ref().is_none_or(|b| b.rest(ms))
    }
}

/// Does it answer what is needed to drive it? A model on the list was measured with its real speed: one that does not tell it is
/// driven only when the config names the backend (`named`), as a model off the list is
fn enough(b: &Blade, named: bool) -> Result<(), Fail> {
    b.answers()?;
    if b.no_real() && b.known() && !named {
        return Err(Fail::Refused("it does not tell its real speed".into()));
    }
    Ok(())
}
/// Who has the fan, in words. `has`: "laptop" = its own automatic, "other" = it is in manual at a speed this app did not set,
/// "open" = the laptop does not say
pub fn who_has(has: &str) -> &'static str {
    match has {
        "laptop" => "the laptop's own automatic has the fan",
        "other" => "another program or the laptop has the fan",
        _ => "it is not known who has the fan",
    }
}
/// what a model off the list said when it was looked at
#[derive(Clone, Copy, PartialEq)]
enum Said {
    /// it answers everything
    All,
    /// all but its real speed
    NoReal,
    /// no to a question that a driven fan needs
    No,
    /// nothing that settles it
    Open,
}

impl Engine {
    fn razer_say(&mut self, t: String) {
        let k: String = t.chars().take(40).collect();
        if !self.razer.said.contains(&k) {
            self.log(&t);
            self.razer.said.push(k);
        }
    }
    /// razerVia of the config: "auto", "direct" or "cli"
    fn razer_via(&mut self) -> &'static str {
        match self.cfg.get("razerVia").text().trim().to_lowercase().as_str() {
            "" | "auto" => "auto",
            "direct" => "direct",
            "cli" => "cli",
            x => {
                self.razer_say(format!("config: razerVia '{x}' unknown (auto, direct or cli), using auto"));
                "auto"
            }
        }
    }
    fn razer_pid(&self) -> Option<u16> {
        let p = self.cfg.get("pid");
        if p.truthy() { razer::pid_of(&p.text()) } else { None }
    }
    /// the laptop's fan device, also while it does not answer; None = this PC is no Razer laptop
    fn blade(&mut self) -> Option<Arc<Blade>> {
        if self.razer.blade.is_none() && !self.razer.none {
            match razer::open(self.razer_pid()) {
                None => self.razer.none = true,
                Some(Ok(b)) => self.razer.blade = Some(Arc::new(b)),
                Some(Err(e)) => self.razer_say(format!("fan: the Razer fan device cannot be asked: {e}")),
            }
        }
        self.razer.blade.clone()
    }
    /// a call the program's own way, with the rules of every call: in the pause after a missing answer only a hand-back and a
    /// write that makes the fan faster go out
    fn direct<R>(&mut self, call: Call, f: impl FnOnce(&Blade, &mut Defaults, &str) -> Result<R, Fail>) -> Result<R, String> {
        let waits = paused(self.razer.pause.next);
        if let Some(n) = self.razer.pause.next.filter(|_| waits && call == Call::Normal) {
            return Err(format!("the Razer fan device did not answer ({} time(s) in a row): next try at {}", self.razer.pause.hung, win::now().plus(n.since(win::steady())).hms()));
        }
        let b = self.blade().ok_or("this PC is no Razer laptop")?;
        let cli = self.razer.path.clone().unwrap_or_default();
        let r = f(&b, &mut self.defaults, &cli);
        win::beat();
        let e = match r {
            Ok(r) => {
                self.razer.pause = Pause::default();
                return Ok(r);
            }
            Err(Fail::Refused(e)) => {
                self.razer.pause = Pause::default();
                return Err(e);
            }
            Err(e) => e,
        };
        self.safety_hung |= call == Call::Faster;
        if waits {
            return Err(format!("{e}{}", if call == Call::Faster { "; a faster fan does not wait: tried again at the next poll" } else { "" }));
        }
        self.razer.pause.hung += 1;
        let w = hung_wait(self.razer.pause.hung).min(if matches!(e, Fail::Gone(_)) { GONE_SEC } else { f64::MAX });
        self.razer.pause.next = Some(win::steady().plus(w));
        Err(format!("{e}; next try in {} s", net::n(w, 0)))
    }
    /// does it answer every question? A few tries: right after a start or a sleep it may be busy
    fn look(&mut self, b: &Blade) -> Result<(), Fail> {
        let named = self.backend_pref == "razer";
        let mut r = enough(b, named);
        for _ in 0..2 {
            if matches!(r, Err(Fail::Gone(_) | Fail::Slow(_))) {
                std::thread::sleep(std::time::Duration::from_millis(150));
                r = enough(b, named);
            }
        }
        r
    }
    /// a model nobody tried is driven only when the config names the backend
    fn may_drive(&self, b: &Blade) -> bool {
        self.backend_pref == "razer" || b.known()
    }
    /// this laptop's model when it is off the list and the config does not name the backend: nobody drives it, whichever way.
    /// The device says it, also one that answers nothing now, else the config
    fn unlisted(&self, b: Option<&Blade>) -> Option<u16> {
        b.and_then(|b| b.pid()).or(self.razer_pid()).filter(|p| self.backend_pref != "razer" && razer::model(*p).is_none())
    }
    /// razerVia cli: the device is not asked anything
    fn cli_only(&self) -> bool {
        self.cfg.get("razerVia").text().trim().eq_ignore_ascii_case("cli")
    }
    fn untried(pid: u16, said: Said) -> String {
        let new = format!("this Razer laptop (USB id {pid:04x}) is new to this app");
        let how = format!("To let the fan follow your curve, turn on \"{}\" in the window", razer::SWITCH);
        match said {
            Said::All => format!("{new}: its fan speed is shown, no fan is set. {how}"),
            Said::NoReal => format!("{new}: it does not tell its fan speed, no fan is set. {how}"),
            Said::No => format!("{new} and does not answer what is needed to set a fan: this app cannot drive its fans"),
            Said::Open => format!("{new}: no fan is set. {how}"),
        }
    }
    pub(super) fn find_razer(&mut self) -> bool {
        self.razer.watch.clear();
        if !["auto", "razer"].contains(&self.backend_pref.as_str()) {
            return false;
        }
        let via = self.razer_via();
        self.razer.path = self.find_razer_cli();
        // configured, or on record as driven by this program: no read decides whether the fan is ours
        let ours = self.backend_pref == "razer" || self.cfg.get("pid").truthy();
        let driven = self.defaults.razer.is_some();
        if self.opt.restore_auto && driven {
            // on record is enough: the hand-back finds the way that works, and has its time for itself
            self.set_backend("razer", "to be handed back".into());
            return true;
        }
        let dev = self.blade();
        if let Some(d) = dev.as_ref().filter(|_| via == "cli" && self.razer_pid().is_none()) {
            // which model it is, nothing more, and only where the config does not say it
            let _ = d.find();
        }
        let b = dev.clone().filter(|_| via != "cli");
        let (mut why, mut refused) = (String::new(), false);
        if let Some(b) = &b {
            // one that came back late once gets longer, or a device that is always late would keep razer-cli out for good
            let ms = if self.razer.open_choice { BACK_MS } else { HANG_MS };
            let mut r = self.look(b);
            if r.is_err() && b.stuck() && b.rest(ms) {
                // it was only slow: once more, and nothing of ours is under way after it
                r = self.look(b);
                b.rest(ms);
            }
            match r {
                Ok(_) if self.may_drive(b) => {
                    (self.razer.via, self.razer.pause, self.razer.unproven) = (Via::Direct, Pause::default(), false);
                    self.razer.said.clear();
                    self.set_backend("razer", Self::direct_why(b));
                    return true;
                }
                Ok(_) => {}
                Err(e) => (why, refused) = (e.to_string(), matches!(e, Fail::Refused(_))),
            }
        }
        // nothing happens to a model off the list, by razer-cli neither; what an earlier run drove is handed back (above, setup)
        if let Some(p) = self.unlisted(dev.as_deref()) {
            if dev.is_some() {
                let said = match &b {
                    Some(_) if refused => Said::No,
                    Some(b) if why.is_empty() => if b.no_real() { Said::NoReal } else { Said::All },
                    _ => Said::Open,
                };
                self.razer.watch = Self::untried(p, said);
                return false;
            }
            if !self.opt.restore_auto {
                if self.razer.path.is_some() {
                    self.razer_say(format!("fan: razer-cli is not used: USB id {p:04x} (pid in the config) is a model nobody tried yet. To drive it turn on \"{}\" in the window", razer::SWITCH));
                }
                return false;
            }
        }
        if self.opt.restore_auto && ours {
            self.set_backend("razer", "to be handed back".into());
            return true;
        }
        let hangs = b.is_some() && self.razer.hangs();
        self.razer.open_choice = hangs && via != "direct" && self.razer.path.is_some();
        if self.razer.open_choice {
            self.razer_say("fan: a call to the laptop's fan device hangs in its driver: razer-cli is not started beside it. Looked at again when the call has come back".into());
        }
        if let Some(p) = self.razer.path.clone().filter(|_| via != "direct" && !hangs) {
            if !why.is_empty() {
                self.razer_say(format!("fan: the laptop's fan device cannot be used directly ({why}): razer-cli is tried"));
            }
            let w = match self.cli_state() {
                Ok(_) => Some(format!("razer-cli answered ({p})")),
                // on a Razer laptop the device is asked again by itself, which needs no other program
                Err(e) if b.is_none() && ours => Some(format!("razer-cli configured, first read failed: {e}")),
                Err(e) if b.is_none() && driven => Some(format!("razer-cli drove this fan before, first read failed: {e}")),
                Err(e) => {
                    self.razer_say(format!("fan: razer-cli found but did not answer: {e}"));
                    None
                }
            };
            if let Some(w) = w {
                (self.razer.via, self.razer.unproven) = (Via::Cli, false);
                let id = dev.as_ref().and_then(|d| d.pid()).or(self.razer_pid()).filter(|p| razer::model(*p).is_none());
                self.set_backend("razer", w + &id.map_or(String::new(), |p| format!(", USB id {p:04x}")));
                return true;
            }
        }
        let Some(b) = b else { return false };
        // one that says no to a question is not driven; one that says nothing yet has to answer them all first
        if !refused && (ours || driven) && (self.may_drive(&b) || driven || self.razer_pid().is_some_and(|p| razer::model(p).is_some())) {
            self.razer.unproven = true;
            (self.razer.via, self.razer.pause) = (Via::Direct, Pause::default());
            // named as far as it is known, so the window can offer the way back; the rest comes with its first answer
            let name = match b.pid() {
                Some(_) => format!("{}, ", b.name()),
                None => self.razer_pid().map_or(String::new(), |p| format!("USB id {p:04x}, ")),
            };
            self.set_backend("razer", format!("direct, {name}first read failed: {why}"));
            return true;
        }
        self.razer_say(format!("fan: the laptop's fan device does not answer every question: {why}: no fan is set"));
        if let Some(p) = b.pid().filter(|p| refused && razer::model(*p).is_none()) {
            self.razer.watch = Self::untried(p, Said::No);
        }
        false
    }
    /// how a laptop that answered is driven: its model, or its id where nobody tried it yet
    fn direct_why(b: &Blade) -> String {
        format!("direct, {}{}", b.name(), if b.no_real() { ", does not tell its real speed" } else { "" })
    }
    /// a Razer laptop that is not driven now: asked for soon again
    pub(super) fn razer_near(&self) -> bool {
        self.razer.hangs() || self.razer.blade.is_some() && !self.cli_only() && (self.razer.watch.is_empty() || self.backend_pref == "razer")
    }
    /// not driven any more: handed back first, when it is on record
    fn razer_leave(&mut self, no: String) -> Result<bool, String> {
        if self.defaults.razer.is_some() {
            self.razer_back()?;
        }
        (self.razer.unproven, self.razer.open_choice) = (false, false);
        self.log(&format!("fan backend: none ({no})"));
        self.set_backend("none", no.clone());
        if self.opt.calibrate { Err(no) } else { Ok(true) }
    }
    /// false = written, but somebody has the fan back already: said once, tried again at every poll
    pub(super) fn razer_set(&mut self, rpm: i32, manual: bool, call: Call) -> Result<bool, String> {
        if self.razer.via == Via::Open {
            // -RestoreAuto with onExit "fallback": the way that hands the fan back is the way to set its last speed
            self.razer_back()?;
            if self.fan != "razer" {
                return Ok(true);
            }
        }
        if self.razer.open_choice && !self.razer.hangs() {
            // nothing was written yet by either way: the start's choice, now that the call has come back
            if !self.find_razer() {
                self.razer.open_choice = true;
                let w = self.razer.watch.clone();
                return self.razer_leave(if w.is_empty() { "the laptop's fan device does not answer every question".into() } else { w });
            }
            if !self.razer.open_choice {
                self.log(&format!("fan backend: {} ({})", self.fan, self.fan_why));
            }
        }
        if self.razer.via != Via::Direct {
            let cli = self.razer.path.clone().unwrap_or_default();
            self.defaults.take_razer(&cli)?;
            if manual {
                self.razer(&fanwrite::razer(Razer::Manual), call)?;
            }
            self.razer(&fanwrite::razer(Razer::Rpm(rpm)), call)?;
            self.drove = true;
            return Ok(true);
        }
        if self.razer.unproven {
            let named = self.backend_pref == "razer";
            let said = self.direct(call, |b, _, _| match enough(b, named) {
                Err(Fail::Refused(e)) => Ok(Err(e)),
                r => r.map(Ok),
            })?;
            let b = self.blade();
            let new = self.unlisted(b.as_deref());
            let no = match (new, said) {
                (Some(p), s) => {
                    let no_real = b.as_ref().is_some_and(|b| b.no_real());
                    self.razer.watch = Self::untried(p, if s.is_err() { Said::No } else if no_real { Said::NoReal } else { Said::All });
                    self.razer.watch.clone()
                }
                (None, Err(e)) => {
                    self.razer_say(format!("fan: the laptop's fan device does not answer every question: {e}"));
                    match b.as_ref().and_then(|b| b.pid()).filter(|p| razer::model(*p).is_none()) {
                        Some(p) => {
                            self.razer.watch = Self::untried(p, Said::No);
                            self.razer.watch.clone()
                        }
                        None => format!("the laptop's fan device does not answer every question: {e}"),
                    }
                }
                (None, Ok(_)) => String::new(),
            };
            if !no.is_empty() {
                return self.razer_leave(no);
            }
            (self.razer.unproven, self.razer.open_choice) = (false, false);
            // the line of the start could not say which laptop it is: the window goes by this one
            if let Some(w) = b.as_deref().map(Self::direct_why).filter(|w| *w != self.fan_why) {
                self.log(&format!("fan backend: razer ({w})"));
                self.set_backend("razer", w);
            }
        }
        if self.razer_rests() && !self.opt.calibrate {
            (self.razer.lost, self.razer.has) = (true, "laptop");
            return Ok(false);
        }
        let tried = call != Call::Normal || !paused(self.razer.pause.next);
        let took = match self.direct(call, |b, d, cli| blade(b, rpm, d, cli)) {
            Err(e) if tried => {
                // nobody reads the speed it has: until a write is read back, nothing is learned from the one that was asked for
                self.razer.lost |= self.razer.no_real();
                let r = self.razer_no_speed(e);
                self.razer.lost |= !self.razer.has.is_empty();
                return r;
            }
            r => r?,
        };
        (self.razer.no_speed, self.razer.rests) = (0, None);
        self.razer.lost = !took;
        self.razer.has = match self.razer.blade.as_ref().and_then(|b| b.last()) {
            _ if took => "",
            Some(m) if m.iter().all(|m| m.manual) => "other",
            _ => "laptop",
        };
        if took {
            self.drove = true;
        } else if self.opt.calibrate {
            return Err("the Razer fan did not take the speed: another program or the laptop has it".into());
        } else {
            self.razer_say("fan: the Razer fan did not take its speed: another program (Razer Synapse?) or the laptop has it back at once. It is tried again at every poll".into());
        }
        Ok(took)
    }
    /// the laptop's own automatic has the fan for a while, as it took no speed
    pub(super) fn razer_rests(&self) -> bool {
        self.fan == "razer" && self.razer.rests.is_some_and(|t| self.steady().since(t) < 0.0)
    }
    /// Who has the fan now, when this app does not ("" = this app): see `who_has`. It is what the last write found, so every place
    /// that tells a speed asks here first: a speed that was asked for and not taken is never called set
    pub(super) fn razer_has(&self) -> &'static str {
        if self.fan != "razer" || self.razer.via != Via::Direct || self.dry || self.sim {
            ""
        } else if self.razer_rests() {
            "laptop"
        } else if self.razer.unproven {
            // not one answer yet, so nothing was written: a report an earlier run left says nothing about the fan
            "open"
        } else {
            self.razer.has
        }
    }
    /// the same as a sentence for the window; "" = this app has it
    pub(super) fn razer_has_why(&self) -> &'static str {
        match self.razer_has() {
            "" => "",
            _ if self.razer_rests() => "the laptop takes no speed now, so its own automatic has the fan; it is tried again every 30 s",
            "laptop" => "the fan does not keep the speed of this app, so the laptop's own automatic has it; it is tried again all the time",
            "other" => "the fan does not keep the speed of this app, so another program or the laptop has it; it is tried again all the time",
            _ => "the laptop does not say whether the fan took the speed; it is tried again all the time",
        }
    }
    /// The line of a poll that wrote the fan. "->" stands only for a speed it has now; who has it instead is said when that or
    /// the speed asked for is another one than before. `new`: another speed than the one of the last poll
    pub(super) fn say_set(&mut self, head: &str, target: i32, tok: &str, why: &str, again: bool, new: bool) {
        let has = self.razer_has();
        let was = std::mem::replace(&mut self.razer.told, has);
        if !has.is_empty() {
            if new || was != has {
                self.log(&format!("{head} target={target} not set, {}{tok} | {why}", who_has(has)));
            }
        } else if !was.is_empty() || !(again && self.razer_hush()) {
            self.log(&format!("{head} -> {target} rpm{tok}{} | {why}", if again { " (re-assert)" } else { "" }));
        }
    }
    /// A poll ended with an error, so it wrote no report: the last one must not go on calling a speed set that the fan has not
    pub(super) fn razer_tell(&mut self) {
        let has = self.razer_has();
        if std::mem::replace(&mut self.razer.told, has) != has && !has.is_empty() {
            self.log(&format!("fan: the speed is not set, {}", who_has(has)));
        }
        let (why, real) = (self.razer_has_why(), self.razer_reads());
        let Some(mut j) = files::read(&self.auto_path).ok().and_then(|t| J::parse(&t).ok()).filter(|j| j.get("now").is_obj()) else { return };
        let mut n = j.get("now").clone();
        if n.get("has").text() == has {
            return;
        }
        let rpm = J::from(if has.is_empty() { Some(self.current as f64).filter(|r| *r > 0.0) } else { None });
        n.set("has", has.into());
        n.set("why", why.into());
        // the real speed is another one too, now that somebody else has the fan
        let now = if real { J::from(self.razer_rpm().flatten()) } else { rpm.clone() };
        n.set("rpm", now.clone());
        let rows = j.get("fans").items().into_iter().cloned().map(|mut r| {
            if real {
                r.set("setRpm", rpm.clone());
            }
            r.set("rpm", now.clone());
            r
        });
        let rows: Vec<J> = rows.collect();
        j.set("now", n);
        j.set("fans", rows.into());
        let _ = files::write_atomic(&self.auto_path, &j.pretty());
        // the next poll that ends well writes the whole report, also when it is the same as the one before
        self.auto_sig.clear();
    }
    /// A speed was not set. A laptop that answers and still takes none, again and again, gets its fan back: in manual it would
    /// stay at an old speed, however hot it gets. One that gives no answer at all is only asked again
    fn razer_no_speed(&mut self, e: String) -> Result<bool, String> {
        let Some(b) = self.razer.blade.clone().filter(|b| !b.stuck() && b.modes().is_ok()) else {
            // one whose real speed is read goes on showing that; of the other nothing at all is known now
            if self.razer.no_real() {
                self.razer.has = "open";
            }
            return Err(e);
        };
        // it did not take the speed: it still has the one set before, or not even that
        self.razer.has = match b.last() {
            Some(m) if m.iter().any(|m| !m.manual) => "laptop",
            _ => match (b.set_rpm(1), b.set_rpm(2)) {
                (Ok(x), Ok(y)) if x == self.current && y == self.current => "",
                (Ok(_), Ok(_)) => "other",
                _ => "open",
            },
        };
        self.razer.no_speed += 1;
        if self.razer.no_speed < NO_SPEED || self.opt.calibrate {
            return Err(e);
        }
        match blade_back(&b, win::beat) {
            Ok(_) => {
                self.razer.rests = Some(self.steady().plus(REST_SEC));
                (self.razer.lost, self.razer.has) = (true, "laptop");
                self.razer_say(format!("fan: WARNING: the laptop takes no speed ({e}): its own automatic has the fan. A speed is tried again every {REST_SEC} s"));
                Ok(false)
            }
            Err(x) => Err(format!("{e}; and it does not go back to automatic: {x}")),
        }
    }
    /// (is it in manual mode at `want` in both zones?)
    pub(super) fn razer_held(&mut self, want: i32) -> Result<bool, String> {
        if self.razer.via == Via::Direct {
            if self.razer_rests() {
                return Ok(true);
            }
            let r = self.direct(Call::Normal, |b, _, _| b.holds(want));
            self.razer.blind = r.is_err();
            return r;
        }
        let (m, r) = self.cli_state()?;
        Ok(m && r.iter().all(|x| *x == want))
    }
    /// Another program takes the fan back again and again: it is set again each time, and the log says so a few times only.
    /// true = no line this time
    pub(super) fn razer_hush(&mut self) -> bool {
        if self.fan != "razer" {
            return false;
        }
        let now = self.steady();
        self.razer.takes.retain(|t| now.since(*t) < TAKE_SEC);
        if self.razer.takes.len() < TAKE_LINES {
            self.razer.takes.push(now);
            self.razer.hushed = false;
            return false;
        }
        if !self.razer.hushed {
            self.razer.hushed = true;
            let w = if self.razer.blind { "the state of the fan does not read" } else { "another program keeps taking the fan back" };
            self.log(&format!("fan: {w}: it is set again each time, the log says so {TAKE_LINES} times in 10 min at most"));
        }
        true
    }

    // ---- the real speed ----
    /// the program asks this laptop's fan device itself
    pub(super) fn razer_asks(&self) -> bool {
        match self.fan {
            "razer" => self.razer.via == Via::Direct,
            "none" => self.razer.blade.is_some() && !self.cli_only(),
            _ => false,
        }
    }
    /// this laptop's speed is read here, not only set
    pub(super) fn razer_reads(&self) -> bool {
        self.razer_asks() && !self.razer.no_real()
    }
    /// Some(the faster of the two fans, when it reads) on a Razer laptop. With "backend" none it is shown as well
    pub(super) fn razer_rpm(&mut self) -> Option<Option<i32>> {
        if self.fan == "none" && !self.sim && self.backend_pref == "none" && self.razer_via() != "cli" {
            self.blade();
        }
        if !self.razer_reads() {
            return None;
        }
        let r = self.direct(Call::Normal, |b, _, _| b.real());
        if self.razer.no_real() {
            self.razer.real = None;
            return None;
        }
        if let Err(e) = &r {
            // with what comes next for it; one that comes and goes fills no log
            let now = self.steady();
            if self.razer.unread_at.is_none_or(|t| now.since(t) >= TAKE_SEC) {
                self.razer.unread_at = Some(now);
                self.log(&format!("fan: the real speed is not read now: {e}"));
            }
        }
        self.razer.real = r.ok();
        self.razer.read |= self.razer.real.is_some();
        Some(self.razer.real.map(|r| r[0].max(r[1])))
    }
    /// for the check of a fan that got slower: the slower of the two, while the speed set is the one they have. A laptop that does
    /// not tell its real speed gives none
    pub(super) fn razer_lap(&self) -> Option<health::Lap> {
        if self.fan != "razer" || self.razer.lost || self.razer.read && self.razer.real.is_none() {
            return None;
        }
        // one that stands still beside one that turns is the worst case, not a missing reading
        let read = self.razer.real.map(|r| if r[0].max(r[1]) > 0 { r[0].min(r[1]).max(1) } else { 0 });
        Some(health::Lap { cmd: self.current as f64, read: read.map(f64::from), min: self.min_rpm as f64, max: self.max_rpm as f64 })
    }

    // ---- the hand-back ----
    /// The razer fan back to its own auto mode, by the way this run has or else by whichever works; one that does not go back
    /// runs as fast as it can
    pub fn razer_back(&mut self) -> Result<(), String> {
        if self.razer.path.is_none() {
            self.razer.path = self.find_razer_cli();
        }
        let first = match self.razer.via {
            Via::Direct => true,
            Via::Cli => false,
            Via::Open => self.razer_via() != "cli",
        };
        // `full`: the way that answers and says no
        let (mut why, mut full) = (vec![], None);
        for direct in [first, !first] {
            let r = if direct {
                let Some(b) = self.blade() else { continue };
                if self.defaults.razer.is_none() && b.find().is_ok() && !self.may_drive(&b) {
                    // not driven by us and never tried: not ours to change, by razer-cli neither
                    return Ok(());
                }
                let r = blade_back(&b, win::beat);
                if matches!(r, Err(Fail::Refused(_))) {
                    full = Some(true);
                }
                r.map_err(|e| e.to_string())
            } else {
                if self.razer.path.is_none() {
                    continue;
                }
                let r = self.razer(&fanwrite::razer(Razer::Auto), Call::HandBack).map(|_| ());
                if self.razer.cli_no {
                    full = full.or(Some(false));
                }
                r
            };
            match r {
                Ok(_) => {
                    // between two loops of one watcher the record stays: the next loop drives on, whether the state reads or not
                    if !(self.guarded && self.opt.restore_auto) {
                        self.defaults.free_razer();
                    }
                    self.razer.via = if direct { Via::Direct } else { Via::Cli };
                    if self.opt.restore_auto {
                        // a model off the list gets no last speed (onExit) either
                        let b = self.blade().inspect(|b| drop(b.find()));
                        if let Some(p) = self.unlisted(b.as_deref()) {
                            self.set_backend("none", Self::untried(p, Said::Open));
                        }
                    }
                    return Ok(());
                }
                Err(e) => why.push(e),
            }
            // a laptop that says no says it to both. Any other failure: the next way, which waits for this one's end itself
            if full == Some(true) {
                break;
            }
        }
        if why.is_empty() {
            return Err("no way to the Razer fan: neither its device nor razer-cli was found".into());
        }
        let ran = match full {
            Some(true) => {
                let cli = self.razer.path.clone().unwrap_or_default();
                self.blade().is_some_and(|b| blade(&b, razer::RPM_MAX, &mut self.defaults, &cli) == Ok(true))
            }
            Some(false) => self.razer(&fanwrite::razer(Razer::Manual), Call::HandBack).is_ok() && self.razer(&fanwrite::razer(Razer::Rpm(razer::RPM_MAX)), Call::HandBack).is_ok(),
            None => false,
        };
        Err(format!("{}{}", why.join("; "), if ran { "; run at 5000 rpm instead" } else { "" }))
    }
}
