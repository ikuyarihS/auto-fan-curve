//! The update from the project's own releases on GitHub. Here: what everybody shares (the names, what the window reads, the
//! engine's part). `run`: the program that does it, with admin rights: FanCurveApp.exe --updater.
//!
//! Everything lives in the folder "update" beside the two programs. With admin rights it is made so that only admins can
//! write there; an ordinary program can read how far an update is, and ask for nothing but "the newest release".

pub mod run;
pub mod zip;

use crate::json::J;
use crate::{files, obj, win};
use std::path::{Path, PathBuf};

pub const REPO: &str = "ikuyarihS/auto-fan-curve";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// both programs, the one that holds the fans first
pub const PROGRAMS: [&str; 2] = ["fan-curve.exe", "FanCurveApp.exe"];

/// The mark in a program by which an update knows what it is: "<afc-version fan-curve.exe 2.4.0>". It is what -Version prints
#[macro_export]
macro_rules! version_mark {
    ($name:literal) => {
        std::hint::black_box(concat!("<afc-version ", $name, " ", env!("CARGO_PKG_VERSION"), ">"))
    };
}
fn mark_head(name: &str) -> String {
    ["<afc-", "version ", name, " "].concat()
}
/// the version a program's bytes say they are; None = no mark, or more than one version
pub fn mark(exe: &[u8], name: &str) -> Option<String> {
    let head = mark_head(name);
    let mut found: Option<String> = None;
    for at in (0..exe.len().saturating_sub(head.len())).filter(|&i| exe[i] == b'<' && exe[i..].starts_with(head.as_bytes())) {
        let v: String = exe[at + head.len()..].iter().take(20).take_while(|b| **b != b'>').map(|b| *b as char).collect();
        if strict(&v).is_none() || found.as_ref().is_some_and(|f| *f != v) {
            return None;
        }
        found = Some(v);
    }
    found
}
/// exactly "<number>.<number>.<number>"
pub fn strict(s: &str) -> Option<(u32, u32, u32)> {
    let p: Vec<&str> = s.split('.').collect();
    let n = |t: &str| (!t.is_empty() && t.len() <= 6 && t.bytes().all(|b| b.is_ascii_digit()) && (t.len() == 1 || !t.starts_with('0'))).then(|| t.parse().ok()).flatten();
    match p[..] {
        [a, b, c] => Some((n(a)?, n(b)?, n(c)?)),
        _ => None,
    }
}

/// the folder of the two programs, also for a copy kept in update\<version>
pub fn dir() -> PathBuf {
    let d = std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.to_path_buf())).unwrap_or_default();
    match d.parent() {
        Some(u) if u.file_name().is_some_and(|n| n.eq_ignore_ascii_case("update")) => u.parent().unwrap_or(u).to_path_buf(),
        _ => d,
    }
}
pub fn folder() -> PathBuf {
    dir().join("update")
}

/// A setting only the tests use. A program with admin rights knows none of them: any program can set a user's environment
fn test(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty() && !win::is_admin())
}
/// tests: a server on this PC that stands for GitHub
pub fn test_server() -> Option<String> {
    test("FANCURVE_TEST_UPDATE").filter(|u| u.starts_with("http://127.0.0.1:"))
}

/// a release this program can install
#[derive(Clone, Debug, PartialEq)]
pub struct Rel {
    pub ver: (u32, u32, u32),
    pub size: usize,
    pub sha: String,
}
impl Rel {
    pub fn text(&self) -> String {
        format!("{}.{}.{}", self.ver.0, self.ver.1, self.ver.2)
    }
    /// built here, never taken from the answer
    pub fn url(&self) -> String {
        let v = self.text();
        let host = test_server().unwrap_or(format!("https://github.com/{REPO}/releases"));
        format!("{host}/download/rust-v{v}/auto-fan-curve-rust-{v}.zip")
    }
}
/// the newest release of the list with the right tag, the one expected file and its SHA-256
pub fn pick(list: &J) -> Option<Rel> {
    let of = |j: &J| {
        let v = j.get("tag_name").str()?.strip_prefix("rust-v")?.to_string();
        let ver = strict(&v)?;
        let name = format!("auto-fan-curve-rust-{v}.zip");
        let a = j.get("assets").items().into_iter().find(|a| a.get("name").str() == Some(&name))?.clone();
        let sha = a.get("digest").str()?.strip_prefix("sha256:")?.to_lowercase();
        let size = a.get("size").num().filter(|n| *n > 0.0 && *n < MAX as f64)? as usize;
        (sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit())).then_some(Rel { ver, size, sha })
    };
    list.items().into_iter().filter(|j| !j.get("draft").truthy()).filter_map(of).max_by_key(|r| r.ver)
}
const MAX: usize = 64 << 20;
pub fn newest() -> Result<Rel, String> {
    let test = test_server();
    let url = test.as_ref().map_or(format!("https://api.github.com/repos/{REPO}/releases?per_page=30"), |t| format!("{t}/releases"));
    let how = win::Get { redirects: false, pc_roots: true, local: test.is_some() };
    let (c, b) = win::get(&url, 20, 8 << 20, &how, &mut |_, _| true).map_err(|e| format!("GitHub cannot be reached: {e}"))?;
    if c != 200 {
        return Err(format!("GitHub answered {c}"));
    }
    pick(&J::parse(&String::from_utf8_lossy(&b))?).ok_or("GitHub lists no release that can be installed".into())
}

/// update\state.json: how far an update is and how the last one went, for the window and the tray
#[derive(Clone, Default, Debug, PartialEq)]
pub struct State {
    /// "" = nothing goes on; look, download, check, wait, install, try, undo
    pub phase: String,
    pub percent: i32,
    /// the version that is put in now, or that the last try was about
    pub to: String,
    /// hand, auto or back
    pub by: String,
    /// updated, back, undone, failed, none (nothing newer)
    pub result: String,
    pub text: String,
    /// the version in place, and the one kept to go back to
    pub version: String,
    pub previous: String,
    pub at: String,
    /// the last whole look by itself, "" = the next one is due
    pub looked: String,
}
impl State {
    pub fn read(folder: &Path) -> State {
        let j = files::read(&folder.join("state.json")).and_then(|t| J::parse(&t)).unwrap_or_default();
        let t = |k: &str| j.get(k).text();
        State { phase: t("phase"), percent: j.get("percent").num().unwrap_or(0.0) as i32, to: t("to"), by: t("by"), result: t("result"), text: t("text"), version: t("version"), previous: t("previous"), at: t("at"), looked: t("looked") }
    }
    fn json(&self) -> J {
        obj! { "phase" => &self.phase, "percent" => self.percent, "to" => &self.to, "by" => &self.by, "result" => &self.result, "text" => &self.text, "version" => &self.version, "previous" => &self.previous, "at" => &self.at, "looked" => &self.looked }
    }
    /// does something go on now? A program that was ended says nothing more
    pub fn busy(&self) -> bool {
        !self.phase.is_empty() && age(&self.at).is_some_and(|s| s.abs() < 90.0)
    }
}
fn age(at: &str) -> Option<f64> {
    crate::net::T::parse(at).map(|t| win::now().since(t))
}

/// What the engine says of itself when an update asks (update\ask): who drives which fans, and is it a good moment
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Alive {
    pub version: String,
    pub pid: u32,
    /// thinkpad, razer, lhm, none
    pub fan: String,
    /// board headers under control
    pub n: i32,
    /// a fan took a speed from it
    pub ours: bool,
    /// a temperature that is read is over its hard limit
    pub hot: bool,
    /// a temperature it counts on is not read: no heat, only not known
    pub unknown: bool,
    pub calm: bool,
    /// seconds from one control round to the next
    pub every: f64,
    /// when its last whole control round was over (awake_ms)
    pub beat: u64,
}
impl Alive {
    fn read(folder: &Path) -> Option<Alive> {
        let j = files::read(&folder.join("alive.json")).and_then(|t| J::parse(&t)).ok()?;
        let on = |k: &str| j.get(k).bool() == Some(true);
        Some(Alive { version: j.get("version").text(), pid: j.get("pid").num()? as u32, fan: j.get("fan").text(), n: j.get("n").num()? as i32, ours: on("ours"), hot: on("hot"), unknown: on("unknown"), calm: on("calm"), every: j.get("every").num().unwrap_or(3.0).clamp(1.0, SLOWEST), beat: j.get("beat").num()? as u64 })
    }
    fn json(&self) -> J {
        obj! { "version" => &self.version, "pid" => self.pid as f64, "fan" => &self.fan, "n" => self.n, "ours" => self.ours, "hot" => self.hot, "unknown" => self.unknown, "calm" => self.calm, "every" => self.every, "beat" => self.beat as f64 }
    }
    /// does it do all the engine before it did? A PC that is only watched has nothing to drive
    pub fn as_good_as(&self, old: &Alive) -> bool {
        // a ThinkPad's fan is the firmware's while it is cool
        self.fan == old.fan && self.n >= old.n && (self.ours || !old.ours || self.fan == "thinkpad")
    }
}

/// while an update asks no control round comes later than this (s): one that watches the new engine sees some of them
pub const SLOWEST: f64 = 120.0;
/// more than this share of the CPU in the last minutes is work that nobody should disturb (%)
const BUSY: f64 = 50.0;

/// the engine's part: answers an update that asks, and starts one by itself when the owner wants that and all is calm
pub struct Watch {
    folder: PathBuf,
    /// since when this program runs or the PC is awake
    since: u64,
    asleep: u64,
    calm: Option<u64>,
    /// (when, CPU load in %) of the last minutes
    load: Vec<(u64, f64)>,
    /// CPU time at the last round
    cpu: (u64, u64),
    /// what it said last
    said: Option<Alive>,
    next: u64,
    /// ms: after a start or a wake, calm for, between two looks, between two tries
    times: [u64; 4],
    child: Option<std::process::Child>,
}
impl Watch {
    pub fn new() -> Watch {
        let min = 60_000;
        let t = test("FANCURVE_TEST_UPDATEMS").map(|t| t.split(',').filter_map(|n| n.parse().ok()).collect::<Vec<u64>>());
        let now = win::awake_ms();
        Watch { folder: folder(), since: now, asleep: win::up_ms().saturating_sub(now), calm: None, load: vec![], cpu: (0, 0), said: None, next: 0, times: t.and_then(|t| t.try_into().ok()).unwrap_or([15 * min, 5 * min, 24 * 60 * min, 30 * min]), child: None }
    }
    pub fn asked(&self) -> bool {
        self.folder.join("ask").exists()
    }
    fn say(&self, me: &Alive) {
        let _ = files::write_atomic(&self.folder.join("alive.json"), &me.json().compact());
    }
    /// between two rounds: an update that asks now gets the word of the last round, with that round's `beat`
    pub fn answer(&self) {
        if let Some(me) = self.said.as_ref().filter(|_| self.asked() && !self.folder.join("alive.json").exists()) {
            self.say(me);
        }
    }
    /// at the end of every good poll. `quiet`: cool, nothing at its limit, no game; `load`: of the CPU; `auto`: the switch.
    /// Some = a line for the log
    pub fn poll(&mut self, mut me: Alive, quiet: bool, load: Option<f64>, auto: bool) -> Option<String> {
        let now = win::awake_ms();
        let asleep = win::up_ms().saturating_sub(now);
        if asleep > self.asleep + 5000 {
            self.since = now;
            self.calm = None;
        }
        self.asleep = asleep;
        let from = now.saturating_sub(self.times[1]);
        // no sensor tells the load: Windows does, but never of a simulated PC
        let t = win::cpu_times();
        let (idle, all) = (t.0.saturating_sub(self.cpu.0) as f64, t.1.saturating_sub(self.cpu.1) as f64);
        let windows = (self.cpu.1 > 0 && all > 0.0 && std::env::var_os("FANCURVE_FAKE_HW").is_none()).then(|| 100.0 * (1.0 - idle / all));
        self.cpu = t;
        self.load.extend(load.or(windows).map(|l| (now, l)));
        self.load.retain(|l| l.0 >= from);
        let busy = !self.load.is_empty() && self.load.iter().map(|l| l.1).sum::<f64>() / self.load.len() as f64 > BUSY;
        self.calm = if quiet && !busy { self.calm.or(Some(now)) } else { None };
        let calm = now - self.since >= self.times[0] && self.calm.is_some_and(|t| now - t >= self.times[1]);
        (me.version, me.pid, me.calm, me.beat) = (VERSION.into(), std::process::id(), calm, now);
        if self.asked() {
            self.say(&me);
        }
        self.said = Some(me);
        if self.child.as_mut().is_some_and(|c| !matches!(c.try_wait(), Ok(None))) {
            self.child = None;
        }
        if !auto || !calm || now < self.next || self.child.is_some() {
            return None;
        }
        self.next = now + self.times[3];
        if age(&State::read(&self.folder).looked).is_some_and(|s| s >= 0.0 && s * 1000.0 < self.times[2] as f64) {
            return None;
        }
        if !win::is_admin() && test_server().is_none() {
            return None;
        }
        use std::os::windows::process::CommandExt;
        let exe = dir().join(PROGRAMS[1]);
        // outside every job: this program is ended on the way
        let go = |flags| std::process::Command::new(&exe).args(["--updater", "auto"]).creation_flags(flags | win::NO_WINDOW).spawn();
        match go(win::BREAKAWAY).or_else(|_| go(0)) {
            Ok(c) => {
                self.child = Some(c);
                Some("update: a calm moment: looks for a new version".into())
            }
            Err(e) => Some(format!("update: {} did not start: {e}", exe.display())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    fn rel(tag: &str, name: &str, digest: &str, more: &str) -> String {
        format!(r#"{{"tag_name":"{tag}"{more},"assets":[{{"name":"{name}","size":1000,"digest":"{digest}","browser_download_url":"https://evil.example/x.zip"}}]}}"#)
    }
    #[test]
    fn only_the_expected_file_of_a_right_tag_counts() {
        let sha = format!("sha256:{SHA}");
        let good = rel("rust-v2.4.1", "auto-fan-curve-rust-2.4.1.zip", &sha, "");
        let of = |v: &[&str]| pick(&J::parse(&format!("[{}]", v.join(","))).unwrap()).map(|r| r.text());
        assert_eq!(of(&[&good]), Some("2.4.1".into()));
        let r = pick(&J::parse(&format!("[{good}]")).unwrap()).unwrap();
        assert_eq!(r.url(), "https://github.com/ikuyarihS/auto-fan-curve/releases/download/rust-v2.4.1/auto-fan-curve-rust-2.4.1.zip", "never the address in the answer");
        for bad in [
            rel("v9.0.0", "auto-fan-curve-rust-9.0.0.zip", &sha, ""),
            rel("rust-v9.0.0", "auto-fan-curve-rust-8.0.0.zip", &sha, ""),
            rel("rust-v9.0.0", "other.zip", &sha, ""),
            rel("rust-v9.0", "auto-fan-curve-rust-9.0.zip", &sha, ""),
            rel("rust-v9.0.0-x", "auto-fan-curve-rust-9.0.0-x.zip", &sha, ""),
            rel("rust-v09.0.0", "auto-fan-curve-rust-09.0.0.zip", &sha, ""),
            rel("rust-v9.0.0", "auto-fan-curve-rust-9.0.0.zip", "", ""),
            rel("rust-v9.0.0", "auto-fan-curve-rust-9.0.0.zip", &format!("md5:{SHA}"), ""),
            rel("rust-v9.0.0", "auto-fan-curve-rust-9.0.0.zip", "sha256:12", ""),
            rel("rust-v9.0.0", "auto-fan-curve-rust-9.0.0.zip", &sha, r#","draft":true"#),
        ] {
            assert_eq!(of(&[&bad]), None, "{bad}");
            assert_eq!(of(&[&bad, &good]), Some("2.4.1".into()));
        }
    }
    #[test]
    fn a_program_says_which_version_it_is() {
        let m = |t: &str| mark(format!("xx{t}yy").as_bytes(), "fan-curve.exe");
        let one = format!("{}2.4.1>", mark_head("fan-curve.exe"));
        assert_eq!(m(&one), Some("2.4.1".into()));
        assert_eq!(m(&one.repeat(2)), Some("2.4.1".into()));
        assert_eq!(m(&(one.clone() + &one.replace("2.4.1", "2.4.2"))), None);
        assert_eq!(m(&one.replace("fan-curve.exe", "FanCurveApp.exe")), None);
        assert_eq!(m("nothing"), None);
    }
    #[test]
    fn a_new_engine_must_do_what_the_old_one_did() {
        let a = |fan: &str, n, ours| Alive { fan: fan.into(), n, ours, ..Default::default() };
        assert!(a("lhm", 3, true).as_good_as(&a("lhm", 3, true)));
        assert!(!a("lhm", 2, true).as_good_as(&a("lhm", 3, true)));
        assert!(!a("lhm", 3, false).as_good_as(&a("lhm", 3, true)));
        assert!(!a("none", 0, false).as_good_as(&a("razer", 0, true)));
        assert!(!a("razer", 0, false).as_good_as(&a("razer", 0, true)));
        assert!(a("thinkpad", 0, false).as_good_as(&a("thinkpad", 0, true)));
        assert!(a("none", 0, false).as_good_as(&a("none", 0, false)));
    }
    #[test]
    fn it_starts_nothing_by_itself_before_it_is_calm_and_wanted() {
        let mut w = Watch { folder: std::env::temp_dir().join("fancurve-no-such-folder"), since: win::awake_ms(), asleep: win::up_ms().saturating_sub(win::awake_ms()), calm: None, load: vec![], cpu: (0, 0), said: None, next: u64::MAX, times: [0, 0, 0, 0], child: None };
        // `next` far away: nothing can start here; what counts is `calm`
        w.poll(Alive::default(), true, None, true);
        assert!(w.calm.is_some());
        w.poll(Alive::default(), false, None, true);
        assert!(w.calm.is_none(), "one hot poll starts the count anew");
        // the CPU: what counts is the average of the last minutes
        w.times[1] = 600_000;
        // without the load of the PC this runs on, which the polls above may have read
        w.load.clear();
        for (l, calm) in [(20.0, true), (70.0, true), (90.0, false), (0.0, true), (100.0, false)] {
            w.poll(Alive::default(), true, Some(l), true);
            assert_eq!(w.calm.is_some(), calm, "{l}");
        }
        w.load.clear();
        w.since = 0;
        w.asleep = 0;
        if win::up_ms().saturating_sub(win::awake_ms()) > 5000 {
            w.poll(Alive::default(), true, None, true);
            assert!(w.since > 0, "after a sleep the PC is new again");
        }
    }
}
