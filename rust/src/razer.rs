//! The fans of a Razer laptop, asked and set by this program itself: a small chip behind one HID interface of the laptop's own
//! USB device takes a feature report of 90 bytes and holds its answer ready some milliseconds later. No driver, no other
//! program. Reading is open to everyone and knows three questions; writing knows two commands and needs a `Permit`, which only
//! `fanwrite` can make.
//!
//! Nothing here can hold the control loop up. The device is opened and asked on one thread of its own; who asks waits a set
//! time, then cancels the call and goes on. While that thread is still stuck in a driver nothing more is given to it, and no
//! second one is made. A device that is gone (a sleep, a driver that starts again) is looked for again at the next question.
//!
//! Which device: one of VID 1532 whose report has the right size, and only on a PC that Windows says is a Razer laptop. One of
//! a model that is not on the list `KNOWN` must also be a part of the PC itself: a mouse or a keyboard is not even asked.
//! What the reports mean comes from razer-ctl (Tarek Dakhran and others, MIT) and from measurements on a Blade 17 (2022).

use crate::fanwrite::Permit;
use crate::{hw, win};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// the report number, then 90 bytes
pub const LEN: usize = 91;
pub type Report = [u8; LEN];
/// the laptops whose fans are driven without being asked for in the config
const KNOWN: [(u16, &str); 6] = [
    (0x028a, "Razer Blade 15 (2022)"),
    (0x028b, "Razer Blade 17 (2022)"),
    (0x029d, "Razer Blade 14 (2023)"),
    (0x029f, "Razer Blade 16 (2023)"),
    (0x02b7, "Razer Blade 16 (2024)"),
    (0x02c6, "Razer Blade 16 (2025)"),
];
/// the switch in the window that lets a model off the list be driven: the texts name it
pub const SWITCH: &str = "Let this app drive the fans";
pub const ZONES: [u8; 2] = [1, 2];
pub const RPM_MIN: i32 = 2000;
pub const RPM_MAX: i32 = 5000;

/// the power mode and who runs the fan
pub const GET_MODE: u16 = 0x0d82;
/// the speed set, in 100 rpm
pub const GET_SET: u16 = 0x0d81;
/// the speed the fan has, in 100 rpm
pub const GET_REAL: u16 = 0x0d88;
pub const PUT_MODE: u16 = 0x0d02;
pub const PUT_SPEED: u16 = 0x0d01;

/// one question with all its tries is over after this, on the device's own thread
const ASK_MS: u64 = 250;
/// who asks waits this long at most: the device may have to be opened again first
const LIMIT_MS: u64 = 600;
/// a cancelled call comes back at once or not at all
const CANCEL_MS: u64 = 50;
/// a real chip has its answer ready after this
const ANSWER_MS: u64 = 2;
/// answers for somebody else in a row
const OTHERS: u32 = 8;

#[derive(Clone, PartialEq, Debug)]
pub enum Fail {
    /// no such device now
    Gone(String),
    /// no answer in time
    Slow(String),
    /// it answered, and the answer is no
    Refused(String),
}
impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let (Fail::Gone(s) | Fail::Slow(s) | Fail::Refused(s)) = self;
        f.write_str(s)
    }
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Mode {
    pub power: u8,
    pub manual: bool,
}

fn crc(r: &Report) -> u8 {
    r[3..89].iter().fold(0, |a, b| a ^ b)
}
/// the bytes of a question; `id` comes back with the answer
pub fn request(id: u8, cmd: u16, args: &[u8]) -> Report {
    let mut r = [0; LEN];
    (r[2], r[6], r[7], r[8]) = (id, args.len() as u8, (cmd >> 8) as u8, cmd as u8);
    r[9..9 + args.len()].copy_from_slice(args);
    r[89] = crc(&r);
    r
}
/// what an answer is worth to who asked
#[derive(PartialEq, Debug)]
enum Heard {
    Yes([u8; 80]),
    /// not ready: looked at again
    NotYet,
    /// another program asked in the same moment, or garbled: asked again
    NotOurs,
    No(u8),
}
fn hear(q: &Report, a: &Report) -> Heard {
    if a[1] <= 1 && a[2] == q[2] {
        return Heard::NotYet;
    }
    if a[2] != q[2] || a[7..9] != q[7..9] || a[89] != crc(a) {
        return Heard::NotOurs;
    }
    match a[1] {
        0 | 1 => Heard::NotYet,
        // the zone comes back too
        2 if a[10] == q[10] => Heard::Yes(a[9..89].try_into().unwrap()),
        2 => Heard::NotOurs,
        s => Heard::No(s),
    }
}

/// the two calls the device knows; the simulated one stands in for them
pub trait Pipe: Send {
    fn set(&mut self, r: &Report) -> Result<(), String>;
    fn get(&mut self) -> Result<Report, String>;
}
/// what was found: its USB product id and the way to it
pub type Found = (u16, Box<dyn Pipe>);
/// looks for the device again; `only`: this product id and no other
pub type Finder = Box<dyn FnMut(Option<u16>) -> Option<Found> + Send>;

/// lives on the device's thread
struct Dev {
    find: Finder,
    open: Option<Found>,
    only: Option<u16>,
    /// for who asks, also when the call that found it was given up
    seen: Arc<Mutex<Option<u16>>>,
    id: u8,
    /// the last question was answered with "I do not know this command"
    unknown: bool,
}
impl Dev {
    fn pipe(&mut self) -> Result<&mut Found, Fail> {
        if self.open.is_none() {
            self.open = (self.find)(self.only);
            // the same device from now on, whatever else is plugged in
            self.only = self.open.as_ref().map(|o| o.0).or(self.only);
            if let Some(o) = &self.open {
                *self.seen.lock().unwrap_or_else(|e| e.into_inner()) = Some(o.0);
            }
        }
        self.open.as_mut().ok_or(Fail::Gone("the laptop's fan device is not there".into()))
    }
    fn ask(&mut self, cmd: u16, args: &[u8], stop: &AtomicBool) -> Result<[u8; 80], Fail> {
        let (t0, zone) = (Instant::now(), args[1]);
        let late = || t0.elapsed() > Duration::from_millis(ASK_MS) || stop.load(SeqCst);
        let nap = |ms: u64| std::thread::sleep(Duration::from_millis(ms));
        let (mut others, mut again) = (0, false);
        let mut why = "was busy";
        self.unknown = false;
        loop {
            self.id = self.id % 254 + 1;
            let q = request(self.id, cmd, args);
            let p = self.pipe()?;
            // nobody waits for it any more: not one more byte is sent
            if stop.load(SeqCst) {
                return Err(Fail::Slow("given up".into()));
            }
            let mut r = p.1.set(&q);
            let mut heard = Heard::NotYet;
            for i in 1..=8 {
                // an answer that took its time is looked at once, unless nobody waits any more: who comes next need not either
                if r.is_err() || stop.load(SeqCst) || i > 1 && late() {
                    break;
                }
                nap(ANSWER_MS * i);
                match p.1.get() {
                    Ok(a) => heard = hear(&q, &a),
                    Err(e) => r = Err(e),
                }
                // an answer to somebody else may only stand there until ours is ready
                if !(heard == Heard::NotYet || heard == Heard::NotOurs && i < 3) {
                    break;
                }
            }
            if let Err(e) = r {
                self.open = None;
                if late() {
                    return Err(Fail::Slow(format!("the fan device did not answer: {e}")));
                }
                // a device that was away has a new handle: once
                if again {
                    return Err(Fail::Gone(format!("the fan device cannot be reached: {e}")));
                }
                again = true;
                continue;
            }
            match heard {
                Heard::Yes(a) => return Ok(a),
                Heard::No(5) => {
                    self.unknown = true;
                    return Err(Fail::Refused(format!("the laptop does not know the command {cmd:#06x} (zone {zone})")));
                }
                Heard::No(s) if s != 4 => return Err(Fail::Refused(format!("the laptop refused the command {cmd:#06x} (zone {zone}, status {s})"))),
                Heard::NotOurs => {
                    others += 1;
                    why = "gave only answers for another program";
                }
                _ => {}
            }
            if late() || others >= OTHERS {
                return Err(Fail::Slow(format!("the fan device {why}")));
            }
            nap(1 + (q[2] % 4) as u64);
        }
    }
}

type Job = Box<dyn FnOnce(&mut Dev) + Send>;
struct Worker {
    tx: Sender<Job>,
    thread: std::thread::JoinHandle<()>,
    /// the call that was given up and has not come back, and when that was
    stuck: Option<(Receiver<()>, Instant)>,
}
/// does the laptop tell the speed its fans really have?
#[derive(Clone, Copy, PartialEq, Debug)]
enum Tells {
    /// not asked yet, or no clear answer
    Open,
    /// it did once: a no after that is a failed reading
    Yes,
    /// it said for both zones that it does not know the question
    No,
}
/// the fan device of this laptop
pub struct Blade {
    w: Mutex<Worker>,
    pid: Arc<Mutex<Option<u16>>>,
    /// both modes as they were last read or set
    last: Mutex<Option<[Mode; 2]>>,
    tells: Mutex<Tells>,
}
impl Blade {
    pub fn new(find: Finder, only: Option<u16>) -> Result<Blade, String> {
        let (tx, rx) = channel::<Job>();
        let id = (std::process::id() as u64 ^ win::up_ms()) as u8;
        let pid = Arc::new(Mutex::new(None));
        let seen = pid.clone();
        let run = move || {
            let mut d = Dev { find, open: None, only, seen, id, unknown: false };
            while let Ok(j) = rx.recv() {
                j(&mut d);
            }
        };
        let thread = std::thread::Builder::new().stack_size(256 << 10).spawn(run).map_err(|e| e.to_string())?;
        Ok(Blade { w: Mutex::new(Worker { tx, thread, stuck: None }), pid, last: Mutex::new(None), tells: Mutex::new(Tells::Open) })
    }
    /// one thing for the device's thread, with an end whatever the driver does
    fn call<R: Send + 'static>(&self, f: impl FnOnce(&mut Dev, &AtomicBool) -> Result<R, Fail> + Send + 'static) -> Result<R, Fail> {
        win::beat();
        let slow = |s: &str| Err(Fail::Slow(s.into()));
        let mut w = self.w.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(s) = &w.stuck {
            if matches!(s.0.recv_timeout(Duration::from_millis(CANCEL_MS)), Err(RecvTimeoutError::Timeout)) {
                return slow("the last call to the fan device still hangs");
            }
            w.stuck = None;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel();
        // dropped when the thread is through with it, whatever became of the answer
        let (done, free) = channel::<()>();
        let s = stop.clone();
        let job: Job = Box::new(move |d| {
            let _done = done;
            let r = f(d, &s);
            let _ = tx.send(r);
        });
        if w.tx.send(job).is_err() {
            return slow("the thread of the fan device has ended");
        }
        let mut r = rx.recv_timeout(Duration::from_millis(LIMIT_MS));
        if matches!(r, Err(RecvTimeoutError::Timeout)) {
            stop.store(true, SeqCst);
            win::cancel_io(&w.thread);
            r = rx.recv_timeout(Duration::from_millis(CANCEL_MS));
        }
        match r {
            Ok(r) => r,
            Err(RecvTimeoutError::Timeout) => {
                w.stuck = Some((free, Instant::now()));
                slow(&format!("the fan device did not answer in {LIMIT_MS} ms and the call was given up"))
            }
            Err(_) => slow("the call to the fan device failed"),
        }
    }
    /// is a call given up that has not come back? Then nobody else may ask the device either
    pub fn stuck(&self) -> bool {
        self.stuck_ms().is_some()
    }
    /// for how long that call has hung since it was given up
    fn stuck_ms(&self) -> Option<u64> {
        let w = self.w.lock().unwrap_or_else(|e| e.into_inner());
        w.stuck.as_ref().filter(|s| matches!(s.0.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty))).map(|s| s.1.elapsed().as_millis() as u64)
    }
    /// Waits for a call that was given up to come back, until it has hung for `ms` in all: one call is waited for once, however
    /// often somebody asks. false = it still hangs
    pub fn rest(&self, ms: u64) -> bool {
        while let Some(t) = self.stuck_ms() {
            if t >= ms {
                return false;
            }
            win::beat();
            std::thread::sleep(Duration::from_millis(50));
        }
        true
    }
    /// the product id of the device once it was there
    pub fn pid(&self) -> Option<u16> {
        *self.pid.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// is there one? Nothing is asked
    pub fn find(&self) -> Result<u16, Fail> {
        self.call(|d, _| d.pipe().map(|p| p.0))
    }
    pub fn known(&self) -> bool {
        self.pid().is_some_and(|p| model(p).is_some())
    }
    pub fn name(&self) -> String {
        let id = self.pid().map(|p| format!("USB id {p:04x}")).unwrap_or("not found yet".into());
        match self.pid().and_then(model) {
            Some(m) => format!("{m}, {id}"),
            None => id,
        }
    }
    fn ask(&self, cmd: u16, args: &'static [u8]) -> Result<[u8; 80], Fail> {
        self.call(move |d, stop| d.ask(cmd, args, stop))
    }
    pub fn mode(&self, zone: u8) -> Result<Mode, Fail> {
        let a = self.ask(GET_MODE, if zone == 1 { &[0, 1, 0, 0] } else { &[0, 2, 0, 0] })?;
        Ok(Mode { power: a[2], manual: a[3] == 1 })
    }
    pub fn modes(&self) -> Result<[Mode; 2], Fail> {
        let m = [self.mode(1)?, self.mode(2)?];
        *self.last.lock().unwrap_or_else(|e| e.into_inner()) = Some(m);
        Ok(m)
    }
    pub fn last(&self) -> Option<[Mode; 2]> {
        *self.last.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// in manual mode at `rpm`, both zones?
    pub fn holds(&self, rpm: i32) -> Result<bool, Fail> {
        Ok(self.modes()?.iter().all(|m| m.manual) && self.set_rpm(1)? == rpm && self.set_rpm(2)? == rpm)
    }
    /// the speed a zone was told to have
    pub fn set_rpm(&self, zone: u8) -> Result<i32, Fail> {
        Ok(self.ask(GET_SET, if zone == 1 { &[0, 1, 0] } else { &[0, 2, 0] })?[2] as i32 * 100)
    }
    /// The speed the fan of a zone really has. Ok(Err) = the laptop does not know the question; a late, lost or broken answer, or
    /// any other no, is a plain Err
    fn real_rpm(&self, zone: u8) -> Result<Result<i32, Fail>, Fail> {
        let r = self.call(move |d, stop| match d.ask(GET_REAL, &[0, zone, 0], stop) {
            Err(e) if d.unknown => Ok(Err(e)),
            r => r.map(|a| Ok(a[2] as i32 * 100)),
        })?;
        if r.is_ok() {
            *self.tells.lock().unwrap_or_else(|e| e.into_inner()) = Tells::Yes;
        }
        Ok(r)
    }
    pub fn real(&self) -> Result<[i32; 2], Fail> {
        match (self.real_rpm(1)?, self.real_rpm(2)?) {
            (Ok(a), Ok(b)) => Ok([a, b]),
            (Err(e), Err(_)) => {
                let mut t = self.tells.lock().unwrap_or_else(|e| e.into_inner());
                if *t == Tells::Open {
                    *t = Tells::No;
                }
                Err(e)
            }
            (Err(e), _) | (_, Err(e)) => Err(e),
        }
    }
    /// it said plainly that it cannot tell its real speed: what was set is all there is to read
    pub fn no_real(&self) -> bool {
        *self.tells.lock().unwrap_or_else(|e| e.into_inner()) == Tells::No
    }
    /// Every question answered for both zones? Only such a device is ever driven. One that does not know the question for the real
    /// speed counts (see `no_real`): mode and set speed are enough to drive a fan and to read back what was written
    pub fn answers(&self) -> Result<(), Fail> {
        for z in ZONES {
            self.mode(z)?;
            self.set_rpm(z)?;
        }
        self.real().map(|_| ()).or_else(|e| if self.no_real() { Ok(()) } else { Err(e) })
    }
    /// the first of the two writes there are: who runs the fan. `power` is the mode the laptop is in, read just before
    pub fn put_mode(&self, zone: u8, power: u8, manual: bool, _permit: Permit) -> Result<(), Fail> {
        self.put(PUT_MODE, [1, zone, power, manual as u8])?;
        if let Some(m) = self.last.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            m[(zone - 1) as usize] = Mode { power, manual };
        }
        Ok(())
    }
    /// the second one: the speed of a zone
    pub fn put_rpm(&self, zone: u8, rpm: i32, _permit: Permit) -> Result<(), Fail> {
        self.put(PUT_SPEED, [0, zone, (rpm.clamp(RPM_MIN, RPM_MAX) / 100) as u8])
    }
    fn put<const N: usize>(&self, cmd: u16, args: [u8; N]) -> Result<(), Fail> {
        if !ZONES.contains(&args[1]) {
            return Err(Fail::Refused(format!("zone {} is never written", args[1])));
        }
        self.call(move |d, stop| d.ask(cmd, &args, stop)).map(|_| ())
    }
}

pub fn model(pid: u16) -> Option<&'static str> {
    KNOWN.iter().find(|k| k.0 == pid).map(|k| k.1)
}
pub fn is_laptop(maker: &str, sku: &str) -> bool {
    maker.trim().eq_ignore_ascii_case("Razer") && sku.trim().get(..4).is_some_and(|s| s.eq_ignore_ascii_case("RZ09"))
}
/// `pid` of the config, as razer-cli reads it: a hexadecimal number with 0x, a decimal one without
pub fn pid_of(s: &str) -> Option<u16> {
    let s = s.trim().to_lowercase();
    match s.strip_prefix("0x") {
        Some(h) => u16::from_str_radix(h, 16).ok(),
        None => s.parse().ok().or_else(|| u16::from_str_radix(&s, 16).ok()),
    }
    .filter(|p| *p != 0)
}
fn fake() -> Option<String> {
    std::env::var("FANCURVE_FAKE_HW").ok().filter(|d| !d.is_empty())
}
/// (maker, SKU) of this PC, or of the simulated one
fn who() -> (String, String) {
    match fake() {
        Some(d) => hw::FakeRazer::who(&d),
        None => (crate::board::bios("SystemManufacturer"), crate::board::bios("SystemSKU")),
    }
}
/// is this PC, or the simulated one, a Razer laptop? Windows says it; no device is asked
pub fn this_pc() -> bool {
    let (maker, sku) = who();
    is_laptop(&maker, &sku)
}
/// None = this PC is no Razer laptop, and nothing was looked for. The device itself is found at the first question
pub fn open(pid: Option<u16>) -> Option<Result<Blade, String>> {
    // a test never opens a device of the PC it runs on
    let off = fake().is_none() && (cfg!(test) || std::env::var_os("FANCURVE_NO_HW").is_some());
    let (maker, sku) = who();
    (!off && is_laptop(&maker, &sku)).then(|| {
        let find: Finder = match fake() {
            Some(d) => Box::new(move |only| hw::FakeRazer::find(&d, only)),
            None => Box::new(hid::find),
        };
        Blade::new(find, pid)
    })
}

/// -RazerInfo: what is there and what it says; nothing is written, on disk neither. 0 = the fans can be driven
pub fn info() -> i32 {
    let (maker, sku) = who();
    let name = |s: &str| if s.trim().is_empty() { "not named".to_string() } else { s.trim().to_string() };
    println!("PC: maker {}, SKU {}", name(&maker), name(&sku));
    let b = match open(None) {
        None => {
            println!("This is no Razer laptop (maker Razer, SKU RZ09...): nothing was looked for.");
            return 1;
        }
        Some(Err(e)) => {
            println!("The device cannot be asked: {e}");
            return 1;
        }
        Some(Ok(b)) => b,
    };
    match b.find() {
        Ok(p) => println!("Device: USB id 1532:{p:04x}, {}", model(p).map(|m| format!("{m}: its fans are driven by themselves")).unwrap_or(format!("a model nobody tried yet: driven only after \"{SWITCH}\" is turned on in the window"))),
        Err(e) => {
            println!("Device: none ({e})");
            return 1;
        }
    }
    let mut ms = vec![];
    let (mut bad, mut unknown) = (0, 0);
    for z in ZONES {
        let mut t = |r: Result<String, Fail>, t0: Instant| {
            let took = t0.elapsed().as_secs_f64() * 1000.0;
            match r {
                Ok(s) => {
                    ms.push(took);
                    format!("{s} ({took:.1} ms)")
                }
                Err(e) => {
                    bad += 1;
                    format!("not read: {e} ({took:.1} ms)")
                }
            }
        };
        let t0 = Instant::now();
        println!("Zone {z}: power mode and fan: {}", t(b.mode(z).map(|m| format!("{} ({}), {}", m.power, power_name(m.power), if m.manual { "manual" } else { "auto" })), t0));
        let t0 = Instant::now();
        println!("Zone {z}: speed set: {}", t(b.set_rpm(z).map(|r| format!("{r} rpm")), t0));
        let t0 = Instant::now();
        match b.real_rpm(z) {
            Ok(Err(_)) => {
                unknown += 1;
                println!("Zone {z}: real speed: not told, the laptop does not know this question ({GET_REAL:#06x})");
            }
            r => println!("Zone {z}: real speed: {}", t(r.and_then(|r| r).map(|r| format!("{r} rpm")), t0)),
        }
    }
    let (lo, hi) = ms.iter().fold((f64::MAX, 0.0f64), |a, m| (a.0.min(*m), a.1.max(*m)));
    println!("Answers: {} of 6{}. Nothing was written.", ms.len(), if ms.is_empty() { String::new() } else { format!(", {lo:.1} to {hi:.1} ms each") });
    if bad == 0 && unknown == 2 {
        let how = if b.known() { "\"backend\": \"razer\" in fan-curve.json".to_string() } else { format!("\"{SWITCH}\" in the window") };
        println!("The fans can be driven without the real speed, with {how}. The window then shows the speed that was set: \"Set, not read\".");
        return 0;
    }
    (bad + unknown > 0) as i32
}
fn power_name(p: u8) -> &'static str {
    match p {
        0 => "balanced",
        2 => "performance",
        4 => "custom",
        5 => "silent",
        6 => "battery",
        7 => "hyperboost",
        _ => "not named",
    }
}

/// the real device
mod hid {
    use super::*;
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
    use windows_sys::Win32::Devices::HumanInterfaceDevice::*;
    use windows_sys::Win32::Devices::Properties::*;
    use windows_sys::Win32::Foundation::*;
    use windows_sys::Win32::Storage::FileSystem::*;

    struct Hid(HANDLE);
    unsafe impl Send for Hid {}
    impl Drop for Hid {
        fn drop(&mut self) {
            unsafe { CloseHandle(self.0) };
        }
    }
    impl Hid {
        /// without any access right: Windows keeps the interface of a keyboard to itself, and a feature report needs none
        fn open(path: &str) -> Option<Hid> {
            let h = unsafe { CreateFileW(win::wide(path).as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut()) };
            (h != INVALID_HANDLE_VALUE).then_some(Hid(h))
        }
        /// the interface that takes the reports; the other ones of the device are keys and a pointer
        fn fits(&self) -> bool {
            unsafe {
                let mut p = std::mem::zeroed();
                if HidD_GetPreparsedData(self.0, &mut p) == 0 {
                    return false;
                }
                let mut c = std::mem::zeroed::<HIDP_CAPS>();
                let ok = HidP_GetCaps(p, &mut c) == HIDP_STATUS_SUCCESS;
                HidD_FreePreparsedData(p);
                ok && c.FeatureReportByteLength as usize == LEN && (c.UsagePage, c.Usage) == (1, 2)
            }
        }
    }
    fn done(ok: bool) -> Result<(), String> {
        if ok { Ok(()) } else { Err(format!("Windows error {}", unsafe { GetLastError() })) }
    }
    impl Pipe for Hid {
        fn set(&mut self, r: &Report) -> Result<(), String> {
            done(unsafe { HidD_SetFeature(self.0, r.as_ptr() as *const _, LEN as u32) } != 0)
        }
        fn get(&mut self) -> Result<Report, String> {
            let mut r = [0; LEN];
            done(unsafe { HidD_GetFeature(self.0, r.as_mut_ptr() as *mut _, LEN as u32) } != 0).map(|_| r)
        }
    }

    /// the names of all HID interfaces that are there now; nothing is opened
    fn paths() -> Vec<String> {
        unsafe {
            let mut g = std::mem::zeroed();
            HidD_GetHidGuid(&mut g);
            // one can come between the two calls
            for _ in 0..3 {
                let mut n = 0u32;
                if CM_Get_Device_Interface_List_SizeW(&mut n, &g, std::ptr::null(), CM_GET_DEVICE_INTERFACE_LIST_PRESENT) != CR_SUCCESS {
                    return vec![];
                }
                let mut b = vec![0u16; n as usize + 1];
                match CM_Get_Device_Interface_ListW(&g, std::ptr::null(), b.as_mut_ptr(), n, CM_GET_DEVICE_INTERFACE_LIST_PRESENT) {
                    CR_SUCCESS => return b.split(|c| *c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect(),
                    CR_BUFFER_SMALL => {}
                    _ => return vec![],
                }
            }
            vec![]
        }
    }
    /// the product id of a Razer device, from the name of its interface
    pub(super) fn razer_pid(path: &str) -> Option<u16> {
        u16::from_str_radix(path.to_lowercase().split_once("vid_1532&pid_")?.1.get(..4)?, 16).ok()
    }
    /// does Windows count it as a part of the PC itself, and not as something plugged in?
    fn inside(path: &str) -> bool {
        unsafe {
            let (mut ty, mut n, mut id) = (0, 1024u32, [0u16; 512]);
            if CM_Get_Device_Interface_PropertyW(win::wide(path).as_ptr(), &DEVPKEY_Device_InstanceId, &mut ty, id.as_mut_ptr() as *mut u8, &mut n, 0) != CR_SUCCESS {
                return false;
            }
            let (mut node, mut yes, mut n) = (0, 0u8, 1u32);
            CM_Locate_DevNodeW(&mut node, id.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) == CR_SUCCESS
                && CM_Get_DevNode_PropertyW(node, &DEVPKEY_Device_InLocalMachineContainer, &mut ty, &mut yes, &mut n, 0) == CR_SUCCESS
                && ty == DEVPROP_TYPE_BOOLEAN
                && yes != 0
        }
    }
    pub fn find(only: Option<u16>) -> Option<Found> {
        let mut v: Vec<(u16, String)> = paths().into_iter().filter_map(|p| Some((razer_pid(&p)?, p))).filter(|x| only.is_none_or(|o| o == x.0)).collect();
        v.sort_by_key(|x| model(x.0).is_none());
        v.into_iter().filter(|x| model(x.0).is_some() || inside(&x.1)).find_map(|(pid, p)| {
            let h = Hid::open(&p).filter(|h| h.fits())?;
            Some((pid, Box::new(h) as Box<dyn Pipe>))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fanwrite::{blade, blade_back, Defaults};
    use std::path::PathBuf;

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    impl Dir {
        fn new(name: &str, razer: &str) -> Dir {
            let d = std::env::temp_dir().join(format!("fancurve-razer-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(d.join("hw")).unwrap();
            let d = Dir(d);
            d.set(razer);
            d
        }
        fn hw(&self) -> String {
            self.0.join("hw").to_string_lossy().into_owned()
        }
        fn set(&self, razer: &str) {
            let t = self.0.join("hw").join("pc.tmp");
            std::fs::write(&t, format!(r#"{{"maker":"Razer","sku":"RZ09-0423","razer":{razer}}}"#)).unwrap();
            std::fs::rename(t, self.0.join("hw").join("pc.json")).unwrap();
        }
        fn blade(&self) -> Blade {
            let d = self.hw();
            Blade::new(Box::new(move |only| hw::FakeRazer::find(&d, only)), None).unwrap()
        }
        fn log(&self) -> String {
            std::fs::read_to_string(self.0.join("hw").join("razer.log")).unwrap_or_default()
        }
        fn writes(&self) -> Vec<String> {
            self.log().lines().filter_map(|l| l.split_once(" write ")).map(|l| l.1.to_string()).collect()
        }
        fn state(&self) -> String {
            std::fs::read_to_string(self.0.join("hw").join("razer.state")).unwrap()
        }
        fn record(&self) -> Defaults {
            Defaults::open(Some(self.0.join("fan-defaults.json")))
        }
    }

    fn back(b: &Blade, d: &mut Defaults) -> Result<(), Fail> {
        blade_back(b, || {}).map(|_| d.free_razer())
    }

    #[test]
    fn the_bytes_of_a_question() {
        let r = request(7, GET_MODE, &[0, 2, 0, 0]);
        assert_eq!((r.len(), &r[..12]), (91, &[0, 0, 7, 0, 0, 0, 4, 0x0d, 0x82, 0, 2, 0][..]));
        // by hand: 4 ^ 0x0d ^ 0x82 ^ 2
        assert_eq!((r[89], r[90]), (4 ^ 0x0d ^ 0x82 ^ 2, 0));
        let mut a = r;
        a[1] = 2;
        assert!(matches!(hear(&r, &a), Heard::Yes(_)), "the status is not in the sum");
        for (what, at, v, want) in [("busy", 1, 1, Heard::NotYet), ("new", 1, 0, Heard::NotYet), ("failed", 1, 3, Heard::No(3)), ("not known", 1, 5, Heard::No(5)), ("another id", 2, 8, Heard::NotOurs), ("a bit fell over", 12, 1, Heard::NotOurs)] {
            let mut b = a;
            b[at] = v;
            assert_eq!(hear(&r, &b), want, "{what}");
        }
        // another command with a right sum of its own
        let mut b = request(7, GET_SET, &[0, 2, 0]);
        b[1] = 2;
        assert_eq!(hear(&r, &b), Heard::NotOurs);
    }
    #[test]
    fn which_pc_and_which_device() {
        assert!(is_laptop("Razer", "RZ09-0423NEG3") && is_laptop("RAZER ", "rz09-0483T"));
        for (m, s) in [("Razer", ""), ("Razer", "RZ03-0339"), ("LENOVO", "RZ09-0423"), ("", ""), ("Gigabyte Technology Co., Ltd.", "Default string")] {
            assert!(!is_laptop(m, s), "{m} {s}");
        }
        assert_eq!(["0x028b", "0X028B", " 651 ", "028b", "0", "", "x", "0x1028b"].map(pid_of), [Some(0x28b), Some(0x28b), Some(651), Some(0x28b), None, None, None, None]);
        assert_eq!(hid::razer_pid(r"\\?\HID#VID_1532&PID_028B&MI_02#7&1#{4d1e55b2}"), Some(0x28b));
        assert_eq!(hid::razer_pid(r"\\?\hid#vid_05ac&pid_110b&mi_04"), None);
        assert!([0x29f, 0x29d, 0x2b7, 0x2c6, 0x28a, 0x28b].iter().all(|p| model(*p).is_some()) && model(0x27b).is_none());
    }
    #[test]
    fn reading_writes_nothing() {
        let d = Dir::new("read", r#"{"pid":"028b","power":[4,4],"real":[3200,3100],"auto":3200}"#);
        let b = d.blade();
        assert_eq!((b.answers(), b.pid(), b.known()), (Ok(()), Some(0x28b), true));
        assert_eq!(b.modes(), Ok([Mode { power: 4, manual: false }; 2]));
        assert_eq!((b.real(), b.set_rpm(1)), (Ok([3200, 3100]), Ok(3200)));
        assert!(d.writes().is_empty() && d.log().lines().all(|l| l.contains(" ask 0d8")), "{}", d.log());
    }
    #[test]
    fn a_device_that_does_not_play_along() {
        // it costs time, not the reading
        for (name, spec) in [("busy", r#"{"busy":3}"#), ("wrong id", r#"{"wrongId":3}"#), ("wrong command", r#"{"wrongCmd":2}"#), ("a bad sum", r#"{"badCrc":2}"#), ("slow", r#"{"slow":60}"#)] {
            let d = Dir::new(&name.replace(' ', "-"), spec);
            let b = d.blade();
            for i in 0..6 {
                let t = Instant::now();
                assert_eq!(b.mode(2), Ok(Mode { power: 0, manual: false }), "{name}, {i}");
                assert!(t.elapsed().as_millis() < 500, "{name}: {:?}", t.elapsed());
            }
        }
        // and when it never gets better the call still ends
        for (name, spec, slow) in [("busy for good", r#"{"busy":true}"#, true), ("only others", r#"{"wrongId":true}"#, true), ("mute", r#"{"slow":5000}"#, true), ("not known", r#"{"status":{"0d82":5}}"#, false), ("fails", r#"{"status":{"0d82":3}}"#, false)] {
            let d = Dir::new(&name.replace(' ', "-"), spec);
            let b = d.blade();
            let t = Instant::now();
            let e = b.mode(1).unwrap_err();
            assert!(t.elapsed().as_millis() < 900 && matches!(e, Fail::Slow(_)) == slow && matches!(e, Fail::Refused(_)) != slow, "{name}: {e:?} {:?}", t.elapsed());
        }
        let d = Dir::new("gone", r#"{"absent":true}"#);
        let b = d.blade();
        assert!(matches!(b.answers(), Err(Fail::Gone(_))) && b.pid().is_none());
        d.set("{}");
        assert_eq!(b.answers(), Ok(()), "found again by itself");
        d.set(r#"{"absent":true}"#);
        assert!(matches!(b.mode(1), Err(Fail::Gone(_))));
        // the laptop's own device, not one that was plugged in meanwhile
        d.set(r#"{"pid":"028a"}"#);
        assert!(matches!(b.mode(1), Err(Fail::Gone(_))));
        d.set("{}");
        assert_eq!(b.mode(1).map(|m| m.manual), Ok(false));
    }
    #[test]
    fn only_a_plain_no_to_the_real_speed_is_enough() {
        // the third laptop: mode and set speed answered, the real speed not known to it
        let d = Dir::new("no-real", r#"{"pid":"0233","status":{"0d88":5}}"#);
        let b = d.blade();
        assert!(!b.no_real(), "not asked yet");
        assert_eq!((b.answers(), b.no_real(), b.known()), (Ok(()), true, false));
        assert!(matches!(b.real(), Err(Fail::Refused(_))) && d.writes().is_empty());
        // late, lost, broken, refused in another way, or another question: as ever
        for (name, spec) in [
            ("fails", r#"{"status":{"0d88":3}}"#),
            ("the set speed", r#"{"status":{"0d81":5}}"#),
            ("the mode", r#"{"status":{"0d82":5}}"#),
            ("all three", r#"{"status":{"0d82":5,"0d81":5,"0d88":5}}"#),
            ("busy", r#"{"busy":true,"status":{"0d88":5}}"#),
            ("for others", r#"{"wrongId":true,"status":{"0d88":5}}"#),
            ("a bad sum", r#"{"badCrc":true,"status":{"0d88":5}}"#),
            ("mute", r#"{"slow":5000,"status":{"0d88":5}}"#),
            ("one zone", r#"{"status":{"0d88 02":5}}"#),
            ("the other zone", r#"{"status":{"0d88 01":5}}"#),
        ] {
            let d = Dir::new(&format!("no-real-{}", name.replace(' ', "-")), spec);
            let b = d.blade();
            assert!(b.answers().is_err() && !b.no_real(), "{name}");
        }
        // once it told a speed, the same no is a reading that failed
        let d = Dir::new("told", "{}");
        let b = d.blade();
        assert_eq!(b.answers(), Ok(()));
        d.set(r#"{"status":{"0d88":5}}"#);
        assert!(matches!(b.answers(), Err(Fail::Refused(_))) && !b.no_real());
    }
    #[test]
    fn without_a_real_speed_the_write_is_read_back() {
        let d = Dir::new("blind", r#"{"pid":"0233","power":[4,0],"status":{"0d88":5}}"#);
        let b = d.blade();
        let mut r = d.record();
        b.answers().unwrap();
        assert_eq!(blade(&b, 3000, &mut r, ""), Ok(true));
        assert!(d.state().contains("4 manual 30 0 manual 30"), "{}", d.state());
        let asked = d.log();
        let after = asked.rsplit(" write ").next().unwrap();
        assert!(after.matches("ask 0d82").count() == 2 && after.matches("ask 0d81").count() == 2, "{asked}");
        // it says yes and has another speed: a failed write
        d.set(r#"{"pid":"0233","keeps":2000,"status":{"0d88":5}}"#);
        let e = blade(&b, 4000, &mut r, "").unwrap_err();
        assert!(matches!(&e, Fail::Refused(t) if t.contains("2000") && t.contains("4000")), "{e}");
        assert!(d.state().contains("manual"), "it was ours before: who calls decides");
        // cannot be read back: not taken for done
        for s in ["0d81", "0d82"] {
            d.set(&format!(r#"{{"pid":"0233","status":{{"0d88":5,"{s}":3}}}}"#));
            assert!(blade(&b, 4000, &mut r, "").is_err(), "{s}");
        }
        d.set(r#"{"pid":"0233","status":{"0d88":5}}"#);
        assert_eq!(back(&b, &mut r), Ok(()));
        // taken out of automatic by a write that failed: back at once
        d.set(r#"{"pid":"0233","keeps":2000,"status":{"0d88":5}}"#);
        assert!(blade(&b, 4000, &mut r, "").is_err() && !d.state().contains("manual"), "{}", d.state());
        // another program has the mode: said as on every other model
        d.set(r#"{"pid":"0233","takesBack":true,"status":{"0d88":5}}"#);
        assert_eq!(blade(&b, 3000, &mut r, ""), Ok(false));
    }
    #[test]
    fn a_driver_that_hangs_holds_nobody_up() {
        let d = Dir::new("hang", r#"{"hang":true}"#);
        let b = d.blade();
        let t = Instant::now();
        assert!(matches!(b.mode(1), Err(Fail::Slow(_))) && t.elapsed().as_millis() < 900, "{:?}", t.elapsed());
        assert!(b.stuck());
        for _ in 0..20 {
            let t = Instant::now();
            assert!(b.mode(1).unwrap_err().to_string().contains("still hangs"));
            assert!(t.elapsed().as_millis() < 300, "{:?}", t.elapsed());
        }
        assert_eq!(d.log().matches(" hangs").count(), 1, "never a second call beside it");
        d.set("{}");
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(b.mode(1).map(|m| m.manual), Ok(false));
        assert!(!b.stuck());
    }
    #[test]
    fn a_write_that_was_given_up_is_not_sent_later() {
        let d = Dir::new("late", "{}");
        let b = d.blade();
        let mut r = d.record();
        assert_eq!(blade(&b, 3000, &mut r, ""), Ok(true));
        d.set(r#"{"hang":true}"#);
        assert!(blade(&b, 5000, &mut r, "").is_err());
        let n = d.writes().len();
        d.set("{}");
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(d.writes().len(), n, "{}", d.log());
        assert_eq!(back(&b, &mut r), Ok(()));
    }
    #[test]
    fn setting_a_speed_keeps_the_power_mode() {
        let d = Dir::new("set", r#"{"power":[4,2]}"#);
        let b = d.blade();
        let mut r = d.record();
        assert_eq!(blade(&b, 3000, &mut r, r"C:\x\razer-cli.exe"), Ok(true));
        assert_eq!(d.writes(), ["0d02 01 01 04 01 record=1", "0d02 01 02 02 01 record=1", "0d01 00 01 1e record=1", "0d01 00 02 1e record=1"]);
        assert_eq!(d.record().razer.as_deref(), Some(r"C:\x\razer-cli.exe"), "2.1.3 finds its razer-cli there");
        // in manual mode already: the power mode is not written again. The limits hold here too
        assert_eq!(blade(&b, 9000, &mut r, ""), Ok(true));
        assert_eq!(d.writes()[4..], ["0d01 00 01 32 record=1", "0d01 00 02 32 record=1"]);
        assert_eq!(blade(&b, 100, &mut r, ""), Ok(true));
        assert!(d.state().contains("20"), "{}", d.state());
        back(&b, &mut r).unwrap();
        assert!(d.writes().ends_with(&["0d02 01 01 04 00 record=1".into(), "0d02 01 02 02 00 record=1".into()]) && !d.0.join("fan-defaults.json").exists());
        // with the laptop already: read, not written
        let n = d.writes().len();
        back(&b, &mut r).unwrap();
        assert_eq!(d.writes().len(), n);
        // no record possible: the fan is not touched
        let mut no = Defaults::open(Some(d.0.join("no-folder").join("fan-defaults.json")));
        assert!(blade(&b, 3000, &mut no, "").unwrap_err().to_string().contains("the fan stays in auto"));
        assert_eq!(d.writes().len(), n);
    }
    #[test]
    fn a_record_without_razer_cli_is_none_for_an_older_version() {
        let d = Dir::new("record", "{}");
        let b = d.blade();
        let mut r = d.record();
        blade(&b, 3000, &mut r, "").unwrap();
        let j = crate::json::J::parse(&std::fs::read_to_string(d.0.join("fan-defaults.json")).unwrap()).unwrap();
        // 2.1.3 would take any text there as a program and never get on
        assert!(j.get("razer").is_null() && j.get("razerDirect").bool() == Some(true));
        assert_eq!(d.record().razer.as_deref(), Some(""), "this version knows the fan is on record");
        back(&b, &mut r).unwrap();
        assert!(!d.0.join("fan-defaults.json").exists());
    }
    #[test]
    fn one_that_takes_it_back_or_refuses() {
        // another program has the fan back in auto before the write is read back
        let d = Dir::new("taken", r#"{"takesBack":true}"#);
        let b = d.blade();
        let mut r = d.record();
        assert_eq!(blade(&b, 3000, &mut r, ""), Ok(false));
        // auto refused: that is said, and the record stays
        let d = Dir::new("refuse", "{}");
        let b = d.blade();
        let mut r = d.record();
        blade(&b, 3000, &mut r, "").unwrap();
        for spec in [r#"{"refuseAuto":true}"#, r#"{"refuseAuto":"quietly"}"#] {
            d.set(spec);
            assert!(matches!(back(&b, &mut r), Err(Fail::Refused(_))) && !r.is_empty(), "{spec}");
        }
        // the state cannot be read any more: written with the power mode it had
        d.set(r#"{"status":{"0d82":3}}"#);
        assert!(back(&b, &mut r).is_err(), "nobody can tell that it worked");
        assert!(d.state().contains("auto") && !r.is_empty(), "{}", d.state());
    }
}
