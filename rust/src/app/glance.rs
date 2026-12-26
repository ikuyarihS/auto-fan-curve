//! A ThinkPad's fan speed and CPU temp for the window while no fan task reports them (it is off, disabled or has ended).
//! Read straight from the PC on a thread of its own, only while the window asks, and only read: nothing here can set a fan.
//! The driver answers to admin rights only; without them the window says so.

use crate::ec::{self, Ec};
use crate::hw::{FakeMachine, Machine, Ty};
use crate::{board, engine::sensors::cpu_of, win};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Reading {
    pub cpu: Option<f64>,
    pub rpm: Option<f64>,
    /// 0 = the firmware runs the fan, else the level it stands at
    pub level: Option<u8>,
    /// why there is no reading
    pub note: String,
}
#[derive(Default)]
struct Shared {
    last: Mutex<Option<(u64, Reading)>>,
    asked: AtomicU64,
    on: AtomicBool,
    /// this PC is no ThinkPad: never looked at again
    none: AtomicBool,
}
#[derive(Clone, Default)]
pub struct Glance(Arc<Shared>);

struct Reader {
    ec: Ec,
    cpu: Option<Box<dyn Machine>>,
}
impl Reader {
    fn open() -> Option<Result<Reader, String>> {
        let here = std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from)).unwrap_or_default();
        Some(ec::open(&here)?.map(|ec| {
            let cpu = match std::env::var("FANCURVE_FAKE_HW") {
                Ok(d) if !d.is_empty() => FakeMachine::open(&d).map(|m| Box::new(m) as Box<dyn Machine>),
                _ => board::open_cpu(&here),
            };
            Reader { ec, cpu: cpu.ok() }
        }))
    }
    fn read(&mut self) -> Reading {
        let cpu = self.cpu.as_deref_mut().and_then(|m| {
            let i = m.nodes().iter().position(|n| n.ty == Ty::Cpu)?;
            m.update(i);
            cpu_of(&m.nodes()[i]).map(|x| x.1)
        });
        let (rpm, fan) = (self.ec.rpm(), self.ec.fan());
        let note = rpm.as_ref().err().map(|e| format!("The fan speed cannot be read now: {e}.")).unwrap_or_default();
        Reading { cpu: cpu.or_else(|| self.ec.cpu()), rpm: rpm.ok().map(f64::from), level: fan.ok().and_then(|f| if ec::auto(f) { Some(0) } else { Some(f).filter(|f| (1..=7).contains(f)) }), note }
    }
}
fn no_access(e: &str) -> Reading {
    let why = if e.contains("admin rights") { "reading them now takes admin rights: turn the fan task on, or start this app as administrator".into() } else { format!("they cannot be read now ({e})") };
    Reading { note: format!("The fan task is off, so the readings here are its last ones; {why}."), ..Default::default() }
}

impl Glance {
    /// the reading of the last seconds
    pub fn get(&self) -> Option<Reading> {
        self.0.last.lock().unwrap_or_else(|e| e.into_inner()).as_ref().filter(|l| win::awake_ms().saturating_sub(l.0) < 10_000).map(|l| l.1.clone())
    }
    pub fn set(&self, r: Option<Reading>) {
        *self.0.last.lock().unwrap_or_else(|e| e.into_inner()) = r.map(|r| (win::awake_ms(), r));
    }
    /// one reading, here and now (the drawing without a window)
    pub fn once(&self) {
        self.set(Reader::open().map(|r| r.map_or_else(|e| no_access(&e), |mut r| r.read())));
    }
    /// the window wants readings: they come every 3 s, and stop by themselves 10 s after the last call
    pub fn ask(&self) {
        let s = &self.0;
        s.asked.store(win::awake_ms(), SeqCst);
        if s.none.load(SeqCst) || s.on.swap(true, SeqCst) {
            return;
        }
        let me = self.clone();
        let run = move || {
            let wanted = |s: &Shared| win::awake_ms().saturating_sub(s.asked.load(SeqCst)) < 10_000;
            let mut r = match Reader::open() {
                None => {
                    me.0.none.store(true, SeqCst);
                    None
                }
                Some(Ok(r)) => Some(r),
                // tried again when it is asked for after a pause, here kept as it is
                Some(Err(e)) => {
                    for _ in 0..20 {
                        if !wanted(&me.0) {
                            break;
                        }
                        me.set(Some(no_access(&e)));
                        std::thread::sleep(Duration::from_secs(3));
                    }
                    None
                }
            };
            while let Some(r) = r.as_mut().filter(|_| wanted(&me.0)) {
                me.set(Some(r.read()));
                std::thread::sleep(Duration::from_secs(3));
            }
            me.0.on.store(false, SeqCst);
        };
        if std::thread::Builder::new().stack_size(512 << 10).spawn(run).is_err() {
            s.on.store(false, SeqCst);
        }
    }
}
