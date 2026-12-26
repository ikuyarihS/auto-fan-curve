//! A ThinkPad's embedded controller (EC): the small chip that runs the fan. It is read and written one byte at a time over
//! two ports it shares with Windows itself, so every step waits for the chip, every wait has an end, and an answer that is
//! there before we asked belongs to Windows: it is left alone. Two are not Windows': our own that came late, and one that
//! nobody fetched for seconds (a program ended in the middle of a read). Left there, they would block every hand-back. Reading is open to everyone (the read command and a register
//! number are all it sends); writing knows one register and needs a `Permit`, which only `fanwrite` can make.

use crate::fanwrite::Permit;
use crate::{hw, win};
use std::cell::Cell;
use std::path::Path;
use std::time::{Duration, Instant};

pub const DATA: u16 = 0x62;
/// status when read, command when written
pub const CMD: u16 = 0x66;
/// the answer of the chip waits to be read
pub const OBF: u8 = 1;
/// the chip has not taken the last byte yet
pub const IBF: u8 = 2;
pub const READ: u8 = 0x80;
pub const WRITE: u8 = 0x81;

/// the fan: bits 2-0 a level 0 to 7, bit 7 = the firmware runs it, bit 6 = no limit (never written)
pub const FAN: u8 = 0x2f;
/// the value of `FAN` that gives the fan back to the firmware
pub const AUTO: u8 = 0x80;
/// the fan's speed: the low byte, the high one after it. Reg 0x31 picks the fan where there are two: never touched, so the other one stays with the firmware
const TACH: u8 = 0x84;
const CPU: u8 = 0x78;

const WAIT_MS: u64 = 50;
const TRIES: u32 = 4;
/// an answer of ours that did not come by then does not come any more
const OWN_MS: u64 = 500;
/// Windows fetches its answers within milliseconds: one that still stands after this long is nobody's
const LEFT_MS: u64 = 2000;

/// the two ports; a test stands in for them
pub trait Ports: Send {
    fn inb(&self, port: u16) -> Option<u8>;
    fn outb(&self, port: u16, v: u8) -> bool;
}
pub struct Ec {
    ports: Box<dyn Ports>,
    /// shared with every other program that talks to the chip
    lock: win::Mutex,
    /// a read was given up after the chip got the register: when. Its answer may still come, and it is ours
    own: Cell<Option<Instant>>,
    /// an answer that is not ours was there at every look since then
    left: Cell<Option<Instant>>,
}

/// does the fan register mean "the firmware runs the fan"?
pub fn auto(v: u8) -> bool {
    v & 0xc0 == AUTO
}
/// a fan register and a speed as a ThinkPad has them: the firmware's own mode or one of the levels 1 to 7. All zero, all one
/// and "no limit" (another program holds the fan) are none
pub fn sensible(fan: u8, rpm: i32) -> bool {
    (auto(fan) && fan & 0x38 == 0 || (1..=7).contains(&fan)) && (0..=0x1fff).contains(&rpm)
}
pub fn is_thinkpad(maker: &str, version: &str) -> bool {
    maker.trim().eq_ignore_ascii_case("LENOVO") && version.trim().starts_with("ThinkPad")
}
/// ThinkPads whose fan register is another one, or that have no fan (the start of the BIOS version, from the quirk list of
/// Linux' thinkpad_acpi): L13 Yoga, X13 Yoga, L380, L390, 11e Gen 5, E330, L440 and L540, X1 Tablet Gen 2, X9 Gen 1; the L480 counts its rpm in another way
pub fn other_fan(bios: &str) -> bool {
    ["R1F", "N2U", "R0R", "R15", "R10", "N2L", "R0T", "R1D", "R0V", "H3", "J4", "N1O", "N4D", "N4C", "R0Q"].iter().any(|m| bios.trim().starts_with(m))
}
pub const OTHER_FAN: &str = "this model's fan works another way: it stays with the firmware";
/// None = this PC is no ThinkPad, and nothing was opened; Err = it is one, but the chip cannot be reached
pub fn open(here: &Path) -> Option<Result<Ec, String>> {
    match std::env::var("FANCURVE_FAKE_HW") {
        Ok(d) if !d.is_empty() => hw::FakeEc::open(&d),
        _ if std::env::var_os("FANCURVE_NO_HW").is_some() => None,
        _ => is_thinkpad(&crate::board::bios("SystemManufacturer"), &crate::board::bios("SystemVersion")).then(|| if other_fan(&crate::board::bios("BIOSVersion")) { Err(OTHER_FAN.into()) } else { crate::board::open_ec(here) }),
    }
}

impl Ec {
    pub fn new(ports: Box<dyn Ports>, lock: &str) -> Result<Ec, String> {
        Ok(Ec { ports, lock: win::Mutex::shared(lock).ok_or(format!("the lock {lock} did not open"))?, own: Cell::new(None), left: Cell::new(None) })
    }
    fn status(&self) -> Result<u8, String> {
        self.ports.inb(CMD).ok_or("the embedded controller's port did not read".into())
    }
    fn out(&self, port: u16, v: u8) -> Result<(), String> {
        if self.ports.outb(port, v) { Ok(()) } else { Err("the embedded controller's port did not take a byte".into()) }
    }
    /// waits until `ok` holds for the status, about 50 ms at most. Looked at once more after the time is up: this thread may
    /// have been the slow one
    fn wait(&self, ok: impl Fn(u8) -> bool, what: &str) -> Result<(), String> {
        let t0 = Instant::now();
        loop {
            let late = t0.elapsed() > Duration::from_millis(WAIT_MS);
            if ok(self.status()?) {
                return Ok(());
            }
            if late {
                return Err(format!("the embedded controller {what}"));
            }
            // it mostly answers within a millisecond
            if t0.elapsed() < Duration::from_millis(5) { std::thread::yield_now() } else { std::thread::sleep(Duration::from_millis(1)) }
        }
    }
    fn taken(&self) -> Result<(), String> {
        self.wait(|s| s & IBF == 0, "is busy")
    }
    fn fetch(&self) -> Result<u8, String> {
        self.ports.inb(DATA).ok_or("the embedded controller's port did not read".into())
    }
    /// Free for a new command? A late answer of ours is fetched and thrown away. One nobody of us asked for is Windows' own:
    /// hands off, tried again later, unless it stood there at every look for 2 s and through this whole wait
    fn free(&self) -> Result<(), String> {
        let t0 = Instant::now();
        let mut why = "is busy";
        loop {
            let late = t0.elapsed() > Duration::from_millis(WAIT_MS);
            let s = self.status()?;
            if s & OBF == 0 {
                self.left.set(None);
                if s & IBF == 0 {
                    // a new question now could get the answer of the old one
                    if self.own.get().is_none_or(|t| t.elapsed() > Duration::from_millis(OWN_MS)) {
                        self.own.set(None);
                        return Ok(());
                    }
                    why = "gave no answer";
                }
            } else if self.own.take().is_some() {
                self.fetch()?;
                continue;
            } else {
                why = "holds an answer for Windows";
                let since = self.left.get().unwrap_or_else(Instant::now);
                self.left.set(Some(since));
                if late && since < t0 && since.elapsed() > Duration::from_millis(LEFT_MS) {
                    self.left.set(None);
                    self.fetch()?;
                    continue;
                }
            }
            if late {
                return Err(format!("the embedded controller {why}"));
            }
            if t0.elapsed() < Duration::from_millis(5) { std::thread::yield_now() } else { std::thread::sleep(Duration::from_millis(1)) }
        }
    }
    fn get(&self, reg: u8) -> Result<u8, String> {
        self.free()?;
        self.out(CMD, READ)?;
        self.taken()?;
        self.own.set(Some(Instant::now()));
        self.out(DATA, reg)?;
        self.taken()?;
        self.wait(|s| s & OBF != 0, "gave no answer")?;
        self.own.set(None);
        self.fetch()
    }
    fn put(&self, reg: u8, v: u8) -> Result<(), String> {
        self.free()?;
        self.out(CMD, WRITE)?;
        self.taken()?;
        self.out(DATA, reg)?;
        self.taken()?;
        self.out(DATA, v)?;
        self.taken()
    }
    /// a few tries, the lock held for each one alone, so others get their turn in between
    fn locked<R>(&self, f: impl Fn() -> Result<R, String>) -> Result<R, String> {
        let mut e = String::new();
        for i in 0..TRIES {
            if i > 0 {
                std::thread::sleep(Duration::from_millis(5 * i as u64));
            }
            if !self.lock.wait(300) {
                return Err("another program holds the embedded controller".into());
            }
            let r = f();
            self.lock.free();
            match r {
                Ok(v) => return Ok(v),
                Err(x) => e = x,
            }
        }
        Err(e)
    }
    /// the fan register
    pub fn fan(&self) -> Result<u8, String> {
        self.locked(|| self.get(FAN))
    }
    /// the fan's real speed; 0 = it stands still
    pub fn rpm(&self) -> Result<i32, String> {
        self.locked(|| {
            let lo = self.get(TACH)?;
            let r = (self.get(TACH + 1)? as i32) << 8 | lo as i32;
            if r > 0x1fff { Err(format!("the fan speed reads {r} rpm, which is none")) } else { Ok(r) }
        })
    }
    /// the CPU temp of the firmware; 0 and 128 = no sensor
    pub fn cpu(&self) -> Option<f64> {
        self.locked(|| self.get(CPU)).ok().filter(|v| (1..120).contains(v)).map(|v| v as f64)
    }
    /// the one write there is: level 1 to 7, or back to the firmware
    pub fn set_fan(&self, v: u8, _permit: Permit) -> Result<(), String> {
        if !matches!(v, 1..=7 | AUTO) {
            return Err(format!("{v:#04x} is never written to the fan"));
        }
        self.locked(|| self.put(FAN, v))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fanwrite::{think, think_back, Defaults, Think};
    use std::path::PathBuf;
    use std::sync::Mutex;

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    const PC: &str = r#""maker":"LENOVO","version":"ThinkPad X1 Carbon Gen 11""#;
    impl Dir {
        fn new(name: &str, ec: &str) -> Dir {
            let d = std::env::temp_dir().join(format!("fancurve-ec-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(d.join("hw")).unwrap();
            let d = Dir(d);
            d.set(ec);
            d
        }
        fn set(&self, ec: &str) {
            std::fs::write(self.0.join("hw").join("pc.json"), format!("{{{PC},\"ec\":{ec}}}")).unwrap();
        }
        fn ec(&self) -> Mutex<Ec> {
            Mutex::new(hw::FakeEc::open(self.0.join("hw").to_str().unwrap()).unwrap().unwrap())
        }
        fn reg(&self) -> String {
            std::fs::read_to_string(self.0.join("hw").join("ec.2f")).unwrap()
        }
        fn log(&self) -> String {
            std::fs::read_to_string(self.0.join("hw").join("ec.log")).unwrap_or_default()
        }
        /// (register, value, was there a record) of every register write
        fn writes(&self) -> Vec<(String, String, bool)> {
            self.log().lines().filter_map(|l| l.split_once(" write ")).map(|(_, r)| r.split(' ').collect::<Vec<_>>()).map(|v| (v[0].into(), v[1].into(), v[2] == "record=1")).collect()
        }
        fn record(&self) -> Defaults {
            Defaults::open(Some(self.0.join("fan-defaults.json")))
        }
    }

    #[test]
    fn which_pc_is_a_thinkpad() {
        assert!(is_thinkpad("LENOVO", "ThinkPad X1 Carbon Gen 11"));
        for (m, v) in [("LENOVO", "IdeaPad 5"), ("LENOVO", "Legion ThinkPad"), ("LENOVO", ""), ("Gigabyte Technology Co., Ltd.", "ThinkPad"), ("", "ThinkPad T480"), ("LENOVO", "Default string")] {
            assert!(!is_thinkpad(m, v), "{m} {v}");
        }
        for (f, r, ok) in [(0x80, 5373, true), (0x80, 0, true), (0x84, 3000, true), (3, 3000, true), (7, 0, true), (0, 0, false), (0xff, 0xffff, false), (0x40, 6000, false), (0xc0, 6000, false), (0x80, 0xffff, false), (0x08, 100, false)] {
            assert_eq!(sensible(f, r), ok, "{f:#x} {r}");
        }
    }
    #[test]
    fn reading_writes_no_register() {
        let d = Dir::new("read", r#"{"regs":{"78":74},"auto":5373,"busy":3}"#);
        let e = d.ec().into_inner().unwrap();
        assert_eq!((e.fan(), e.rpm(), e.cpu()), (Ok(0x80), Ok(5373), Some(74.0)));
        assert!(d.writes().is_empty());
        // the read command, a register number, nothing else, and each byte only when the chip had taken the last one
        let sent: Vec<String> = d.log().lines().map(|l| l.split_once(' ').unwrap().1.to_string()).collect();
        assert_eq!(sent, ["out 66 80", "out 62 2f", "out 66 80", "out 62 84", "out 66 80", "out 62 85", "out 66 80", "out 62 78"]);
        for v in [0, 128, 200] {
            d.set(&format!(r#"{{"regs":{{"78":{v}}}}}"#));
            assert_eq!(e.cpu(), None, "{v} is no temperature");
        }
        d.set(r#"{"auto":40000}"#);
        assert!(e.rpm().is_err());
    }
    #[test]
    fn a_chip_that_does_not_play_along_ends_in_time() {
        for (name, ec, why) in [("busy", r#"{"busy":true}"#, "is busy"), ("mute", r#"{"mute":true}"#, "gave no answer"), ("foreign", r#"{"foreign":true}"#, "an answer for Windows")] {
            let d = Dir::new(name, ec);
            let e = d.ec();
            let mut r = d.record();
            let t = Instant::now();
            assert!(e.lock().unwrap().fan().unwrap_err().contains(why), "{name}");
            assert!(think(&e, Think::Level(3), &mut r).is_err(), "{name}: no state to go back to, no write");
            assert!(t.elapsed().as_millis() < 1500, "{name}: {:?}", t.elapsed());
            assert!(d.writes().is_empty() && !d.log().contains("drained") && !d.log().contains("too early"), "{name}: {}", d.log());
            assert!(r.is_empty(), "{name}");
        }
        // Windows takes its answer in the end: the next try gets through
        let d = Dir::new("foreign-once", r#"{"foreign":2,"auto":3000}"#);
        assert_eq!(d.ec().lock().unwrap().rpm(), Ok(3000));
        assert!(!d.log().contains("drained"));
    }
    #[test]
    fn a_late_answer_of_ours_blocks_nothing() {
        // busy for 300 ms after it got the register: every try of the first read is over by then
        let d = Dir::new("late", r#"{"late":300}"#);
        let e = d.ec();
        assert!(e.lock().unwrap().fan().is_err());
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(e.lock().unwrap().fan(), Ok(0x80), "{}", d.log());
        assert_eq!(e.lock().unwrap().rpm(), Ok(5373), "no answer of another question");
        let mut r = d.record();
        assert_eq!(think(&e, Think::Level(3), &mut r), Ok(crate::fanwrite::Took::Yes));
        d.set(r#"{"late":300,"again":true}"#);
        assert!(e.lock().unwrap().fan().is_err());
        think_back(&e, Some(&mut r), || {}).unwrap();
        assert!(d.reg() == "80" && r.is_empty() && !d.log().contains("drained"), "{}", d.log());
    }
    #[test]
    fn an_answer_nobody_fetches_does_not_keep_the_fan() {
        let d = Dir::new("left", "{}");
        let e = d.ec();
        let mut r = d.record();
        think(&e, Think::Level(3), &mut r).unwrap();
        // a loop was ended in the middle of a read; the program that hands back is another one
        std::fs::write(d.0.join("hw").join("ec.obf"), "").unwrap();
        let e = d.ec();
        assert!(e.lock().unwrap().fan().unwrap_err().contains("an answer for Windows"));
        assert!(!d.log().contains("a left answer"), "not at once: it may be Windows'");
        let t = Instant::now();
        think_back(&e, Some(&mut r), || {}).unwrap();
        assert!(d.reg() == "80" && r.is_empty() && t.elapsed().as_millis() > 1000, "{}", d.log());
        assert_eq!(d.log().matches("a left answer").count(), 1);
    }
    #[test]
    fn what_windows_fetches_itself_is_never_taken() {
        // Windows asks all the time: there is an answer at almost every look, each of them soon gone
        let d = Dir::new("lively", r#"{"foreign":true}"#);
        let e = d.ec();
        let t = Instant::now();
        while t.elapsed().as_millis() < 3500 {
            assert!(e.lock().unwrap().fan().is_err());
        }
        assert!(!d.log().contains("drained"), "{}", d.log());
    }
    #[test]
    fn models_with_the_fan_elsewhere() {
        for b in ["R1FET55W (1.29 )", "N2UET60W", "J4ET", "H3EC", "N1OET", "N4CET", "N4DET", "R0QET"] {
            assert!(other_fan(b), "{b}");
        }
        for b in ["N3XET69W (1.44 )", "N2EET", "N1OX".get(1..).unwrap(), ""] {
            assert!(!other_fan(b), "{b}");
        }
        let d = Dir::new("other", "{}");
        std::fs::write(d.0.join("hw").join("pc.json"), r#"{"maker":"LENOVO","version":"ThinkPad L390","bios":"R10ET","ec":{}}"#).unwrap();
        assert!(hw::FakeEc::open(d.0.join("hw").to_str().unwrap()).unwrap().is_err_and(|e| e == OTHER_FAN));
        assert!(d.log().is_empty());
    }
    #[test]
    fn only_the_levels_and_auto_and_the_record_first() {
        let d = Dir::new("write", "{}");
        let e = d.ec();
        let mut r = d.record();
        for l in 0..=255u8 {
            think(&e, Think::Level(l), &mut r).unwrap();
        }
        assert_eq!(d.record().thinkpad, Some(0x80), "the firmware's own state is on record");
        think_back(&e, Some(&mut r), || {}).unwrap();
        assert!(d.reg() == "80" && r.is_empty() && !d.0.join("fan-defaults.json").exists());
        let w = d.writes();
        assert!(w.iter().all(|w| w.0 == "2f" && w.2 && ["01", "02", "03", "04", "05", "06", "07", "80"].contains(&w.1.as_str())), "{w:?}");
        assert_eq!(w.len(), 8, "a value that is there already is not written again: {w:?}");
        // the raw writer refuses the rest as well, and a fan that is with the firmware is not written at all
        think_back(&e, None, || {}).unwrap();
        assert_eq!(d.writes().len(), 8);
        // no record possible: the fan is not touched
        let mut no = Defaults::open(Some(d.0.join("no-folder").join("fan-defaults.json")));
        assert!(think(&e, Think::Level(2), &mut no).unwrap_err().contains("stays with the firmware"));
        assert_eq!(d.writes().len(), 8);
    }
    #[test]
    fn a_hand_back_that_does_not_take_says_so() {
        let d = Dir::new("refuse", "{}");
        let e = d.ec();
        let mut r = d.record();
        think(&e, Think::Level(2), &mut r).unwrap();
        d.set(r#"{"refuse":[128]}"#);
        let m = think_back(&e, Some(&mut r), || {}).unwrap_err();
        assert!(m.contains("0x02") && m.contains("highest step"), "{m}");
        assert!(d.reg() == "07" && !r.is_empty(), "as fast as it goes, and still on record");
        assert!(d.writes().iter().filter(|w| w.1 == "80").count() > 5, "tried again and again");
        d.set("{}");
        // the next start knows it from the file, whatever start of Windows wrote it
        let f = d.0.join("fan-defaults.json");
        let t = std::fs::read_to_string(&f).unwrap();
        let mut j = crate::json::J::parse(&t).unwrap();
        j.set("bootId", 1.into());
        j.set("up", 1e15.into());
        std::fs::write(&f, j.pretty()).unwrap();
        let mut r = d.record();
        assert_eq!(r.thinkpad, Some(0x80));
        think_back(&e, Some(&mut r), || {}).unwrap();
        assert!(d.reg() == "80" && !f.exists());
    }
}
