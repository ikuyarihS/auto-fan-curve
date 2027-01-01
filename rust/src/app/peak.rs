//! The highest power and clock this CPU is known to reach: what its power and clock are measured against.
//!
//! Nothing this app reads tells the CPU's own limits, so it is the highest seen. The fan task's log has a row every 10 s for
//! some days; what was highest in it is kept in fan-peak.json beside the settings, as the log is cut from time to time. The
//! highest is the third highest reading: one false reading, or a jump of a moment, sets no scale.

use super::state;
use crate::json::J;
use crate::{files, win};
use std::io::{Read, Seek, SeekFrom};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

/// so many rows are an hour. Before that the highest is only what happened to run so far
const ENOUGH: f64 = 360.0;
/// so many bytes of the log are taken in at a time: the rest waits for the next reading
const PIECE: u64 = 256 << 10;

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Peaks {
    /// which CPU this is: another one starts anew
    cpu: String,
    /// the time of the last row that was counted, as the log writes it
    at: String,
    /// rows with a power, and rows with a clock: a CPU without a power sensor has a highest clock all the same
    rows: f64,
    clocks: f64,
    /// the three highest, the highest first; 0 = none yet
    watt: [f64; 3],
    mhz: [f64; 3],
    /// the three lowest powers, below 0
    low: [f64; 3],
    started: bool,
    /// where reading stopped: so many bytes of the log (or of the one turned over), which end in this line
    pos: u64,
    mark: Vec<u8>,
}
fn file(cfg: &Path) -> PathBuf {
    cfg.with_file_name("fan-peak.json")
}
fn top(v: &mut [f64; 3], x: f64) {
    if x > v[2] {
        v[2] = x;
        v.sort_by(|a, b| b.total_cmp(a));
    }
}
/// up to `n` bytes from `from` on
fn piece(p: &Path, from: u64, n: u64) -> Option<Vec<u8>> {
    let mut f = std::fs::OpenOptions::new().read(true).share_mode(7).open(p).ok()?;
    f.seek(SeekFrom::Start(from)).ok()?;
    let mut b = vec![];
    f.take(n).read_to_end(&mut b).ok()?;
    Some(b)
}
/// (time, watts, MHz of the top core) of a row
fn row(l: &str) -> Option<(&str, Option<f64>, Option<f64>)> {
    let (head, rest) = l.split_once('"')?;
    let num = |t: Option<&str>, lo: f64, hi: f64| t.and_then(|t| t.trim().parse::<f64>().ok()).filter(|v| (lo..=hi).contains(v));
    let h: Vec<&str> = head.split(',').collect();
    let at = h.first().filter(|t| t.len() == 19 && t.starts_with("20"))?;
    Some((at, num(h.get(5).copied(), 1.0, 1000.0), num(rest.rsplit('"').next()?.split(',').nth(2), 400.0, 10_000.0)))
}
impl Peaks {
    pub fn new(cfg: &Path) -> Peaks {
        let cpu = std::env::var("PROCESSOR_IDENTIFIER").unwrap_or_default();
        let j = state::read_json(&file(cfg));
        if j.get("cpu").text() != cpu || j.get("rows").num().is_none() || j.get("clocks").num().is_none() {
            return Peaks { cpu, low: [-1e9; 3], ..Default::default() };
        }
        let three = |k: &str, no: f64| [0, 1, 2].map(|i| j.get(k).arr().get(i).and_then(|v| v.num()).unwrap_or(no));
        Peaks { cpu, at: j.get("at").text(), rows: j.get("rows").num().unwrap_or(0.0), clocks: j.get("clocks").num().unwrap_or(0.0), watt: three("watt", 0.0), mhz: three("mhz", 0.0), low: three("low", 1e9).map(|v| -v), ..Default::default() }
    }
    /// is this the file that was read so far? Not when it was turned over or shortened
    fn holds(&self, p: &Path) -> bool {
        let n = self.mark.len() as u64;
        n > 0 && piece(p, self.pos - n, n).is_some_and(|b| b == self.mark)
    }
    /// takes in the next whole lines of `p`; how many bytes, 0 = there is no whole line
    fn take(&mut self, p: &Path, now: &str) -> u64 {
        let Some(mut b) = piece(p, self.pos, PIECE) else { return 0 };
        match b.iter().rposition(|c| *c == b'\n') {
            Some(end) => b.truncate(end + 1),
            // no line is that long: it is no log, and is passed over
            None if b.len() as u64 == PIECE => {}
            None => return 0,
        }
        for (at, w, m) in String::from_utf8_lossy(&b).lines().filter_map(row) {
            if at <= self.at.as_str() || at > now {
                continue;
            }
            self.at = at.into();
            if let Some(w) = w {
                self.rows += 1.0;
                top(&mut self.watt, w);
                top(&mut self.low, -w);
            }
            if let Some(m) = m {
                self.clocks += 1.0;
                top(&mut self.mhz, m);
            }
        }
        let last = b[..b.len() - 1].iter().rposition(|c| *c == b'\n').map_or(0, |i| i + 1);
        self.mark = b[last..].to_vec();
        self.pos += b.len() as u64;
        b.len() as u64
    }
    /// reads on from where it stopped; the bytes taken in
    fn read_on(&mut self, log: &Path, now: &str) -> u64 {
        if self.holds(log) {
            return self.take(log, now);
        }
        // the start, or the log is another one now: the rest of the one turned over first
        let old = files::with_ext(log, ".1");
        if !self.holds(&old) {
            (self.pos, self.mark) = (0, vec![]);
        }
        match self.take(&old, now) {
            0 => {
                let was = (self.pos, std::mem::take(&mut self.mark));
                self.pos = 0;
                let n = self.take(log, now);
                // nothing there yet: the place in the old one stays
                if n == 0 {
                    (self.pos, self.mark) = was;
                }
                n
            }
            n => n,
        }
    }
    /// takes in the rows that are new in the log, one piece of them; `keep` = may write
    pub fn read(&mut self, cfg: &Path, keep: bool) {
        let was = self.clone();
        // all of it at the start (the fan task's largest logs are more: the rest follows), then one piece each time
        let pieces = if std::mem::replace(&mut self.started, true) { 1 } else { 128 };
        let now = win::now().log();
        // the clock of the PC was set back: what is written from now on counts
        if self.at > now {
            self.at = now.clone();
        }
        let log = cfg.with_file_name("thermal-log.csv");
        for _ in 0..pieces {
            if self.read_on(&log, &now) == 0 {
                break;
            }
        }
        let hour = |p: &Peaks| ((p.rows / ENOUGH) as u64, (p.clocks / ENOUGH) as u64);
        if keep && ((self.watt, self.mhz, self.low) != (was.watt, was.mhz, was.low) || hour(self) != hour(&was)) {
            let three = |v: [f64; 3]| J::Arr(v.iter().map(|v| (*v).into()).collect());
            let j = crate::obj! { "cpu" => self.cpu.as_str(), "at" => self.at.as_str(), "rows" => self.rows, "clocks" => self.clocks, "watt" => three(self.watt), "mhz" => three(self.mhz), "low" => three(self.low.map(|v| -v)) };
            // not written: the log is read once more at the next start
            let _ = files::write_atomic(&file(cfg), &j.pretty());
        }
    }
    /// The highest power, once it is known well enough: an hour of readings, and it was twice the lowest, so the CPU has
    /// worked in that time. A PC that only ever idled has shown no highest
    pub fn watt(&self) -> Option<f64> {
        (self.rows >= ENOUGH && self.watt[2] >= 2.0 * -self.low[2]).then_some(self.watt[2])
    }
    /// the highest clock of one core: that is reached with one busy core, so an hour is enough
    pub fn mhz(&self) -> Option<f64> {
        (self.clocks >= ENOUGH && self.mhz[2] > 0.0).then_some(self.mhz[2])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_highest_is_known_after_an_hour_with_work_in_it_and_is_kept() {
        let d = std::env::temp_dir().join(format!("fancurve-peak-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let cfg = d.join("fan-curve.json");
        let line = |i: usize, w: f64, m: f64| format!("2026-01-05 {:02}:{:02}:{:02},B,0,50,40,{w},1,\"A=40%/900rpm/50C/0\",400,{m}\n", i / 360, i / 6 % 60, i % 6 * 10);
        let log = |t: &str| std::fs::write(d.join("thermal-log.csv"), t).unwrap();
        let mut p = Peaks::new(&cfg);
        // only idle: no highest, however long
        log(&(0..800).map(|i| line(i, 30.0 + (i % 9) as f64, 5050.0)).collect::<String>());
        p.read(&cfg, true);
        assert_eq!((p.watt(), p.mhz()), (None, Some(5050.0)));
        // one false reading and a jump set no scale, three readings do
        log(&[(800, 900.0), (801, 82.0), (802, 120.0), (803, 82.0)].map(|(i, w)| line(i, w, 4000.0)).concat());
        p.read(&cfg, true);
        assert_eq!(p.watt(), Some(82.0));
        // no row counts twice, and the next start knows it without the log
        p.read(&cfg, true);
        assert_eq!(p.rows, 804.0);
        std::fs::remove_file(d.join("thermal-log.csv")).unwrap();
        let q = Peaks::new(&cfg);
        assert_eq!((q.watt(), q.mhz(), &q.at), (Some(82.0), Some(5050.0), &p.at));
        // the first minutes
        std::fs::remove_file(d.join("fan-peak.json")).unwrap();
        log(&(0..90).map(|i| line(i, if i > 50 { 110.0 } else { 30.0 }, 5000.0)).collect::<String>());
        let mut q = Peaks::new(&cfg);
        q.read(&cfg, false);
        assert_eq!((q.watt(), q.mhz()), (None, None));
        assert!(!d.join("fan-peak.json").exists(), "nothing is written when it must not");
        let _ = std::fs::remove_dir_all(&d);
    }
    #[test]
    fn what_was_written_between_two_reads_is_all_counted() {
        let d = std::env::temp_dir().join(format!("fancurve-peak-gap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let (cfg, log) = (d.join("fan-curve.json"), d.join("thermal-log.csv"));
        let rows = |r: std::ops::Range<usize>, w: f64, m: f64| r.map(|i| format!("2026-01-05 {:02}:{:02}:{:02},B,0,50,40,{w},1,\"A=40%/900rpm/50C/0\",400,{m}\n", i / 360, i / 6 % 60, i % 6 * 10)).collect::<String>();
        let add = |p: &Path, t: String| crate::files::append(p, &t).unwrap();
        // a fresh read of the same files
        let fresh = |p: &mut Peaks| {
            let _ = std::fs::remove_file(d.join("fan-peak.json"));
            let mut q = Peaks::new(&cfg);
            q.read(&cfg, false);
            for _ in 0..20 {
                p.read(&cfg, false);
            }
            assert_eq!((p.watt(), p.mhz(), p.rows, &p.at), (q.watt(), q.mhz(), q.rows, &q.at));
            (p.watt(), p.mhz())
        };
        add(&log, rows(0..400, 30.0, 4000.0) + &rows(400..410, 62.0, 4700.0));
        let mut p = Peaks::new(&cfg);
        p.read(&cfg, false);
        // out of sight for hours, then light work
        add(&log, rows(410..1410, 118.0, 5050.0) + &rows(1410..1710, 40.0, 4000.0));
        assert_eq!(fresh(&mut p), (Some(118.0), Some(5050.0)));
        // more than one piece: not all in one picture
        add(&log, rows(1710..8000, 125.0, 5100.0));
        p.read(&cfg, false);
        assert!(p.at.as_str() < "2026-01-05 22:13:10", "{}", p.at);
        assert_eq!(fresh(&mut p), (Some(125.0), Some(5100.0)));
        // turned over, with rows that were not read yet in the old file
        add(&log, rows(8000..8100, 140.0, 5200.0));
        std::fs::rename(&log, d.join("thermal-log.csv.1")).unwrap();
        add(&log, rows(8100..8110, 40.0, 4000.0));
        assert_eq!(fresh(&mut p), (Some(140.0), Some(5200.0)));
        // shortened, and a row that is only half written
        std::fs::write(&log, rows(8110..8114, 150.0, 5300.0) + "2026-01-05 23:59:00,B,0,50,40,9").unwrap();
        for _ in 0..6 {
            p.read(&cfg, false);
        }
        assert_eq!((p.watt(), p.mhz()), (Some(150.0), Some(5300.0)));
        add(&log, "99,1,\"\",400,6000\n".into());
        p.read(&cfg, false);
        assert_eq!((p.watt[0], p.mhz[0]), (999.0, 6000.0));
        let _ = std::fs::remove_dir_all(&d);
    }
    #[test]
    fn the_highest_clock_is_known_without_a_power_sensor() {
        let d = std::env::temp_dir().join(format!("fancurve-peak-clock-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let cfg = d.join("fan-curve.json");
        let log: String = (0..400).map(|i| format!("2026-01-05 {:02}:{:02}:{:02},B,0,50,40,,1,\"\",400,5050\n", i / 360, i / 6 % 60, i % 6 * 10)).collect();
        std::fs::write(d.join("thermal-log.csv"), log).unwrap();
        let mut p = Peaks::new(&cfg);
        p.read(&cfg, true);
        assert_eq!((p.watt(), p.mhz()), (None, Some(5050.0)));
        assert_eq!(Peaks::new(&cfg).mhz(), Some(5050.0));
        let _ = std::fs::remove_dir_all(&d);
    }
}
