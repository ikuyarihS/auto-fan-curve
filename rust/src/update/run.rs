//! FanCurveApp.exe --updater now|auto|back|recover: puts another version in place. Only with admin rights.
//!
//! 1 look, download, check: nothing of the installed copy is touched. 2 what is replaced is copied to update\<version>.
//! 3 the journal (update\journal.json) says what is under way, and a task of its own (<fan task>-update) looks after it once
//! a minute and after each sign-in. 4 the engine hands the fans back and ends, its files are replaced one by one (each at
//! once, never half), the new engine starts. 5 it must drive the same fans within 30 s, and go on for several control rounds.
//! 6 the window's program follows.
//! Anything that goes wrong from 3 on, a power cut too, puts the kept files back and starts the old engine.

use super::*;
use crate::app::sys;
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::*;

/// ms: the new engine must drive the fans within this time
const TRIAL: u64 = 30_000;
/// then this many more control rounds must follow, for this long at least (ms), each no later than this after its time (ms)
const ROUNDS: u32 = 3;
const GOES_ON: u64 = 10_000;
const LATE: u64 = 15_000;
/// ms until this program ends itself
static LIMIT: AtomicU64 = AtomicU64::new(u64::MAX);
fn ends_in(sec: u64) {
    LIMIT.store(sec * 1000, SeqCst);
}
/// Time that this program saw go by (ms). While the PC sleeps, or this program stands still, nobody can say what the engine
/// did, so that time does not count
struct Clock {
    last: u64,
    seen: u64,
    /// it stood still at least once
    stood: bool,
}
impl Clock {
    /// longer than any single step between two looks
    const STEP: u64 = 10_000;
    fn new() -> Clock {
        Clock { last: win::up_ms(), seen: 0, stood: false }
    }
    fn ms(&mut self) -> u64 {
        self.tick(win::up_ms())
    }
    fn tick(&mut self, now: u64) -> u64 {
        let d = now.saturating_sub(self.last);
        self.stood |= d > Self::STEP;
        self.seen += d.min(Self::STEP);
        self.last = now;
        self.seen
    }
}

/// a file of a version: its path below the install folder, its SHA-256
type Item = (String, String);
#[derive(Clone, Default, Debug)]
struct Kept {
    version: String,
    files: Vec<Item>,
}
impl Kept {
    fn json(&self) -> J {
        obj! { "version" => &self.version, "files" => J::Obj(self.files.iter().map(|(k, v)| (k.clone(), v.into())).collect()) }
    }
    fn of(j: &J) -> Option<Kept> {
        strict(&j.get("version").text())?;
        Some(Kept { version: j.get("version").text(), files: j.get("files").entries().iter().map(|(k, v)| (k.clone(), v.text())).collect() })
    }
}
/// what only this program reads: what is under way, what is kept, what is not tried again by itself
#[derive(Clone, Default, Debug)]
struct Book {
    /// an exchange has begun and is not over
    open: bool,
    to: String,
    by: String,
    /// the engine ran before
    on: bool,
    back: Option<Kept>,
    /// files the new version brought that were not there before
    added: Vec<String>,
    tries: i32,
    /// why it is taken out again
    why: String,
    prev: Option<Kept>,
    bad: Vec<String>,
    cuts: Vec<String>,
    /// SHA-256 of releases that are not right: not fetched again by itself
    refused: Vec<String>,
}
impl Book {
    fn read(f: &Path) -> Book {
        let j = files::read(&f.join("journal.json")).and_then(|t| J::parse(&t)).unwrap_or_default();
        let v = |k: &str| j.get(k).items().iter().map(|x| x.text()).collect::<Vec<_>>();
        let on = |k: &str| j.get(k).bool() == Some(true);
        Book { open: on("open"), to: j.get("to").text(), by: j.get("by").text(), on: on("on"), back: Kept::of(j.get("back")), added: v("added"), tries: j.get("tries").num().unwrap_or(0.0) as i32, why: j.get("why").text(), prev: Kept::of(j.get("prev")), bad: v("bad"), cuts: v("cuts"), refused: v("refused") }
    }
    fn write(&self, f: &Path) -> Result<(), String> {
        let l = |v: &[String]| J::Arr(v.iter().map(J::from).collect());
        let k = |v: &Option<Kept>| v.as_ref().map_or(J::Null, |k| k.json());
        let o = obj! { "open" => self.open, "to" => &self.to, "by" => &self.by, "on" => self.on, "back" => k(&self.back), "added" => l(&self.added), "tries" => self.tries, "why" => &self.why, "prev" => k(&self.prev), "bad" => l(&self.bad), "cuts" => l(&self.cuts), "refused" => l(&self.refused) };
        // on the disk before anything else goes on
        let t = f.join("journal.new");
        flushed(&t, o.pretty().as_bytes()).and_then(|_| put(&t, &f.join("journal.json"), f)).map_err(|e| format!("the update's own record cannot be written: {e}"))
    }
}

enum End {
    /// not now: it is tried again by itself
    Later(String),
    Fail(String),
    /// this release is not one to install, today or tomorrow
    Refused(String),
}
impl From<String> for End {
    fn from(e: String) -> End {
        End::Fail(e)
    }
}
impl From<&str> for End {
    fn from(e: &str) -> End {
        End::Fail(e.into())
    }
}

/// why the new version is not in place: (words, is it the fault of the version). A file that another program holds, or an
/// engine that did not stop, says nothing about it
type Why = (String, bool);
/// what is tried: a new engine, the old one, or the one that runs already
#[derive(Clone, Copy, PartialEq)]
enum Try {
    New,
    Old,
    Runs,
}

struct Run {
    dir: PathBuf,
    f: PathBuf,
    state: State,
    by: String,
    /// how the update before this one went: (result, text), and the last whole look
    before: (String, String),
    looked: String,
    /// held to the end: nobody renames the folder, no second update runs
    _hold: Vec<std::fs::File>,
}

/// exit codes: 0 done or nothing to do, 1 it failed (update\state.json says why), 3 no safe folder, 5 no admin rights,
/// 6 another update runs, 7 not a good moment
pub fn main(verb: &str) -> i32 {
    if !["now", "auto", "back", "recover"].contains(&verb) {
        eprintln!("usage: --updater now|auto|back|recover");
        return 2;
    }
    if win::is_admin() {
        // nothing that an ordinary program can set counts here, nor in what this one starts
        let own: Vec<_> = std::env::vars_os().map(|v| v.0).filter(|k| k.to_string_lossy().to_uppercase().starts_with("FANCURVE_")).collect();
        own.iter().for_each(|k| std::env::remove_var(k));
    } else if test_server().is_none() || test("FANCURVE_TEST_NOADMIN").is_some() {
        eprintln!("an update needs admin rights");
        return 5;
    }
    let by = if verb == "now" { "hand" } else { verb };
    let mut r = match Run::open(by) {
        Ok(r) => r,
        Err((c, e)) => {
            eprintln!("{e}");
            return c;
        }
    };
    let book = Book::read(&r.f);
    if book.open {
        // and nothing more: this program may be the other version of the two
        r.recover(book);
        return 0;
    }
    if verb == "recover" {
        r.settle();
        return 0;
    }
    r.before = (std::mem::take(&mut r.state.result), std::mem::take(&mut r.state.text));
    r.looked = r.state.looked.clone();
    let e = match if verb == "back" { r.back() } else { r.update() } {
        Ok(()) => return 0,
        Err(e) => e,
    };
    let _ = std::fs::remove_file(r.f.join("ask"));
    let _ = std::fs::remove_dir_all(r.f.join("new"));
    r.state.phase.clear();
    match e {
        End::Later(e) => {
            // how the last one went still counts, and this look does not count for a day
            r.state.looked = r.looked.clone();
            (r.state.result, r.state.text) = r.before.clone();
            eprintln!("{e}");
            r.say();
            7
        }
        End::Fail(e) | End::Refused(e) => {
            if r.state.result != "undone" {
                r.state.result = "failed".into();
                r.state.text = e.clone();
            }
            if verb == "auto" {
                r.log(&format!("not updated: {e}"));
            }
            eprintln!("{e}");
            r.say();
            1
        }
    }
}

// ---- files ----
fn flushed(p: &Path, b: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let go = || -> std::io::Result<()> {
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        let mut f = std::fs::File::create(p)?;
        f.write_all(b)?;
        f.sync_all()
    };
    go().map_err(|e| format!("{}: {e}", p.display()))
}
/// Moves `a` over `b` in one step: whoever looks finds the old file or the new one, never half and never none. Windows does
/// not let go of the only name of a program that runs, so such a one gets a second name in update\held first
fn put(a: &Path, b: &Path, f: &Path) -> Result<(), String> {
    let (wa, wb) = (win::wide(a), win::wide(b));
    let mut e = 0;
    for i in 0..25u32 {
        unsafe {
            if MoveFileExW(wa.as_ptr(), wb.as_ptr(), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH) != 0 {
                return Ok(());
            }
            e = GetLastError();
        }
        if e == ERROR_FILE_NOT_FOUND || e == ERROR_PATH_NOT_FOUND {
            break;
        }
        // a reader (a virus scanner) lets go again; a program that runs does not
        if i % 5 == 1 && b.is_file() {
            let h = f.join("held");
            let _ = std::fs::create_dir_all(&h);
            let _ = std::fs::hard_link(b, h.join(format!("{}-{}", win::awake_ms(), b.file_name().unwrap_or_default().to_string_lossy())));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Err(format!("{} cannot be replaced (Windows error {e})", b.display()))
}
fn is_link(p: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    std::fs::symlink_metadata(p).is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0)
}
/// May a release bring this file? Never one of the owner's settings, never a path that leaves the folder
fn allowed(p: &str) -> bool {
    let parts: Vec<&str> = p.split('/').collect();
    let good = |s: &&str| !s.is_empty() && s.len() < 80 && !s.starts_with('.') && !s.ends_with('.') && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    let stem = |s: &&str| !["con", "prn", "aux", "nul"].contains(&s.split('.').next().unwrap_or("").to_lowercase().as_str());
    if parts.len() > 4 || !parts.iter().all(good) || !parts.iter().all(stem) {
        return false;
    }
    let ext = p.rsplit('/').next().and_then(|n| n.rsplit_once('.')).map(|e| e.1.to_lowercase()).unwrap_or_default();
    match parts[..] {
        [n] => PROGRAMS.contains(&n) || ["md", "txt"].contains(&ext.as_str()),
        [d, ..] => !["update", "shadow", "lhm"].contains(&d.to_lowercase().as_str()) && ["bin", "txt", "md", "html", "json"].contains(&ext.as_str()),
        [] => false,
    }
}

impl Run {
    /// the folder that only admins can write, and the lock in it
    fn open(by: &str) -> Result<Run, (i32, String)> {
        let (dir, f) = (dir(), folder());
        let mut hold = vec![];
        if win::is_admin() {
            let mut last = String::new();
            for _ in 0..3 {
                match win::admin_folder(&f) {
                    Ok(h) => {
                        hold.push(h);
                        break;
                    }
                    Err(e) => last = e,
                }
                // somebody else's folder: out of the way, never used
                let _ = std::fs::rename(&f, dir.join(format!("update.old-{}", win::awake_ms())));
            }
            if hold.is_empty() {
                return Err((3, format!("no safe folder for the update: {last}")));
            }
        } else {
            std::fs::create_dir_all(&f).map_err(|e| (3, e.to_string()))?;
        }
        let lock = win::admin_file(&f.join("lock")).map_err(|_| (6, "another update runs".to_string()))?;
        hold.push(lock);
        let mut state = State::read(&f);
        (state.phase, state.percent) = (String::new(), 0);
        // of the copy in place: this program may be the kept one
        state.version = std::fs::read(dir.join(PROGRAMS[1])).ok().and_then(|b| mark(&b, PROGRAMS[1])).unwrap_or(VERSION.into());
        // a program of ours that hangs lets the lock go, and the update's own task puts things right
        ends_in(25 * 60);
        std::thread::spawn(|| {
            let (mut c, mut was) = (Clock::new(), 0);
            loop {
                std::thread::sleep(Duration::from_millis(500));
                let now = c.ms();
                let left = LIMIT.try_update(SeqCst, SeqCst, |l| Some(l.saturating_sub(now - was))).unwrap_or(0);
                if left <= now - was {
                    std::process::exit(1);
                }
                was = now;
            }
        });
        Ok(Run { dir, f, state, by: by.into(), before: Default::default(), looked: String::new(), _hold: hold })
    }
    fn say(&mut self) {
        self.state.at = win::now().iso();
        self.state.previous = Book::read(&self.f).prev.map(|k| k.version).unwrap_or_default();
        let _ = files::write_atomic(&self.f.join("state.json"), &self.state.json().pretty());
    }
    fn phase(&mut self, p: &str, percent: i32) {
        (self.state.phase, self.state.percent, self.state.by) = (p.into(), percent, self.by.clone());
        self.say();
    }
    /// a line in the fan task's log, so one place tells the whole story
    fn log(&self, t: &str) {
        let _ = files::append(&sys::find_config().with_file_name("fan-curve.log"), &format!("{} update: {t}\r\n", win::now().log()));
    }
    /// tests: the power goes here
    fn cut(&self, at: &str) {
        if test("FANCURVE_TEST_CUT").is_some_and(|c| c == at) {
            std::process::exit(77);
        }
    }

    // ---- the two ways to another version ----
    fn update(&mut self) -> Result<(), End> {
        let auto = self.by == "auto";
        if auto && (full_screen() || recording()) {
            return Err(End::Later("a full screen program is in front, or something is recorded".into()));
        }
        self.state.to.clear();
        self.phase("look", 0);
        // by itself: no network now is no failure, it is tried again
        let net = |e: String| if auto { End::Later(e) } else { End::Fail(e) };
        let rel = newest().map_err(net)?;
        let to = rel.text();
        let looked = |r: &mut Run| r.state.looked = win::now().iso();
        if Some(rel.ver) <= strict(VERSION) {
            looked(self);
            self.state.phase.clear();
            // a look by itself leaves the word on the last update where it is
            (self.state.result, self.state.text) = match auto && self.before.0 != "failed" {
                true => self.before.clone(),
                false => ("none".into(), format!("Up to date: the newest version is {to}.")),
            };
            self.say();
            return Ok(());
        }
        let mut book = Book::read(&self.f);
        if auto && (book.bad.contains(&to) || book.refused.contains(&rel.sha)) {
            looked(self);
            self.state.phase.clear();
            (self.state.result, self.state.text) = self.before.clone();
            self.say();
            return Ok(());
        }
        self.state.to = to.clone();
        self.task_is_ours()?;
        self.phase("download", 0);
        let how = win::Get { redirects: true, pc_roots: true, local: test_server().is_some() };
        let (t0, mut shown, mut said) = (Instant::now(), 0, Instant::now());
        let (c, z) = win::get(&rel.url(), 30, rel.size + 1, &how, &mut |n, _| {
            let p = (n * 100 / rel.size).min(100) as i32;
            if p >= shown + 5 || said.elapsed() > Duration::from_secs(20) {
                (shown, said) = (p, Instant::now());
                self.phase("download", p);
            }
            t0.elapsed() < Duration::from_secs(600)
        })
        .map_err(|e| net(format!("the download broke off: {e}")))?;
        if c != 200 {
            return Err(format!("the download answered {c}").into());
        }
        self.phase("check", 0);
        // from here on a release that is not right is not fetched again every half hour
        looked(self);
        if z.len() != rel.size {
            return Err("the download is not complete".into());
        }
        let items = match self.unpack(&z, &rel) {
            Ok(v) => v,
            Err(e) => {
                if let (true, End::Refused(_)) = (auto, &e) {
                    book.refused.push(rel.sha);
                    // one that cannot be written down is fetched again tomorrow, no more
                    let _ = book.write(&self.f);
                }
                return Err(e);
            }
        };
        self.cut("staged");
        book.bad.retain(|b| !auto || *b != to);
        self.exchange(book, Kept { version: to, files: items })
    }
    fn back(&mut self) -> Result<(), End> {
        let book = Book::read(&self.f);
        let prev = book.prev.clone().ok_or("there is no version to go back to")?;
        self.state.to = prev.version.clone();
        self.phase("check", 0);
        self.task_is_ours()?;
        let _ = std::fs::remove_dir_all(self.f.join("new"));
        self.stage(&prev)?;
        self.runs_here(&prev.version)?;
        self.exchange(book, prev)
    }
    /// a release that is what GitHub says it is, holds what a release may hold and runs here: its files in update/new
    fn unpack(&self, z: &[u8], rel: &Rel) -> Result<Vec<Item>, End> {
        let no = |e: String| Err(End::Refused(e));
        let to = rel.text();
        if win::sha256(z) != rel.sha {
            return no("the download does not match the SHA-256 that GitHub gives for it".into());
        }
        let files = zip::read(z, 256 << 20).map_err(End::Refused)?;
        if let Some(f) = files.iter().find(|f| !allowed(&f.0)) {
            return no(format!("the release holds a file that does not belong there: {}", f.0));
        }
        for n in PROGRAMS {
            let v = files.iter().find(|f| f.0 == n).and_then(|f| mark(&f.1, n));
            if v.as_deref() != Some(&to) {
                return no(format!("{n} in the release is {}, not {to}", v.unwrap_or("of no known version".into())));
            }
        }
        let new = self.f.join("new");
        let _ = std::fs::remove_dir_all(&new);
        let mut items = vec![];
        for (n, b) in &files {
            flushed(&new.join(n), b)?;
            items.push((n.clone(), win::sha256(b)));
        }
        self.runs_here(&to)?;
        Ok(items)
    }
    /// do both programs in update/new run on this PC at all? They only say what they are
    fn runs_here(&self, version: &str) -> Result<(), End> {
        for (n, arg) in PROGRAMS.iter().zip(["-Version", "--version"]) {
            let exe = self.f.join("new").join(n);
            let go = || win::run(&exe.to_string_lossy(), &[arg.to_string()], 20_000);
            // a virus scanner may still look at it
            let r = go().or_else(|_| {
                std::thread::sleep(Duration::from_secs(3));
                go()
            });
            // a program that Windows or a virus scanner does not let start, or holds up, says nothing about the release
            let later = |e: String| End::Fail(format!("the new {n} could not be started: {e}. Perhaps a virus scanner holds it; try again later"));
            let o = match r {
                Ok(Some(o)) => o,
                Ok(None) => return Err(later("no answer in 20 s".into())),
                // no program for this Windows
                Err(e) if e.raw_os_error().is_some_and(|c| [11, 193, 216].contains(&c)) => return Err(End::Refused(format!("the new {n} does not run here: {e}"))),
                Err(e) => return Err(later(e.to_string())),
            };
            if mark(format!("{} ", o.out).as_bytes(), n).as_deref() != Some(version) {
                // ended from outside before its first word; one that Windows itself ended (a part is missing, a crash) is no good
                if o.out.trim().is_empty() && (o.code >= 0 || o.code as u32 == 0xC000_0022) {
                    return Err(later(format!("it ended without a word (exit code {})", o.code)));
                }
                return Err(End::Refused(format!("the new {n} does not run here")));
            }
        }
        Ok(())
    }
    /// a kept version copied to update\new, each file as it was when it was kept
    fn stage(&self, k: &Kept) -> Result<(), String> {
        for (n, sha) in &k.files {
            let b = std::fs::read(self.f.join(&k.version).join(n)).map_err(|e| format!("the kept {n} of {} cannot be read: {e}", k.version))?;
            if win::sha256(&b) != *sha {
                return Err(format!("the kept {n} of {} is not the one that was kept", k.version));
            }
            flushed(&self.f.join("new").join(n), &b)?;
        }
        Ok(())
    }
    /// the fan task must run the engine of this folder, or the exchange would not reach it
    fn task_is_ours(&self) -> Result<(), String> {
        let same = |p: &str| std::path::absolute(p.trim().trim_matches('"')).is_ok_and(|p| p.to_string_lossy().eq_ignore_ascii_case(&self.dir.join(PROGRAMS[0]).to_string_lossy()));
        match sys::task_program()? {
            Some(p) if !same(&p) => Err(format!("the fan task runs another program ({p}), so this copy cannot update it")),
            _ => Ok(()),
        }
    }

    // ---- the exchange ----
    fn exchange(&mut self, mut book: Book, to: Kept) -> Result<(), End> {
        if self.state.version != VERSION {
            return Err("another version was put in place meanwhile. Try again".into());
        }
        // what is replaced, kept
        let keep = Kept { version: VERSION.into(), files: vec![] };
        let place = self.f.join(VERSION);
        let _ = std::fs::remove_dir_all(&place);
        let (mut keep, mut added) = (keep, vec![]);
        for (n, _) in &to.files {
            let p = self.dir.join(n);
            let mut up = Some(p.as_path());
            while let Some(d) = up.filter(|d| d.starts_with(&self.dir) && *d != self.dir) {
                if is_link(d) {
                    return Err(format!("{} is a link, not a file or folder of this program", d.display()).into());
                }
                up = d.parent();
            }
            if !p.exists() {
                added.push(n.clone());
                continue;
            }
            let b = std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))?;
            flushed(&place.join(n), &b)?;
            keep.files.push((n.clone(), win::sha256(&b)));
        }
        if PROGRAMS.iter().any(|n| added.iter().any(|a| a == n)) {
            return Err("this copy is not complete".into());
        }
        let mut on = sys::query().running();
        let was = if on { self.moment()? } else { None };
        on = sys::query().running();
        // no other start or stop of the fan task meanwhile
        let _apart = sys::hold_restart();
        self.phase("install", 0);
        (book.open, book.to, book.by, book.on) = (true, to.version.clone(), self.by.clone(), on);
        (book.back, book.added, book.tries) = (Some(keep), added, 0);
        book.why.clear();
        book.write(&self.f)?;
        self.cut("journal");
        if let Err(e) = sys::set_recovery(&place.join(PROGRAMS[1])) {
            book.open = false;
            book.write(&self.f)?;
            return Err(format!("nothing was changed: Windows did not take the task that looks after an update: {e}").into());
        }
        self.log(&format!("{VERSION} -> {} ({})", to.version, self.by));
        ends_in(180);
        match self.replace(&book, &to, was.as_ref()) {
            Ok(()) => {
                book.open = false;
                book.prev = book.back.take();
                // what a way back would take out again: known until the record is closed on the disk
                let added = std::mem::take(&mut book.added);
                book.bad.retain(|b| *b != to.version);
                book.cuts.retain(|b| *b != to.version);
                if self.by == "back" {
                    // left on purpose: never put in again by itself
                    book.bad.push(VERSION.into());
                }
                // it is all in place; a record that does not go to the disk now would undo it later, so that counts as a failure
                if let Err(e) = book.write(&self.f) {
                    return Err(self.undo(Book { open: true, back: book.prev.take(), added, ..book }, &e, true).into());
                }
                self.cut("done");
                sys::drop_recovery();
                self.log(&format!("{} is in place", to.version));
                self.clean(&book);
                let s = &mut self.state;
                (s.phase, s.version) = (String::new(), to.version.clone());
                (s.result, s.text) = if self.by == "back" { ("back".into(), format!("{} is back.", to.version)) } else { ("updated".into(), format!("Updated to {}.", to.version)) };
                if !on {
                    s.text += " Fan control is off, so it was not tried.";
                }
                self.say();
                Ok(())
            }
            Err((e, guilty)) => Err(self.undo(book, &e, !guilty).into()),
        }
    }
    /// asks the engine that runs what it drives, and waits for a good moment. None = it does not say
    fn moment(&mut self) -> Result<Option<Alive>, End> {
        let auto = self.by == "auto";
        let mut c = Clock::new();
        loop {
            let a = self.ask(20_000);
            if a.as_ref().is_some_and(|a| a.unknown && !a.hot && (a.calm || !auto)) {
                self.log("a temperature is not read. That is no heat, so the update goes on");
            }
            if auto {
                return match a {
                    Some(a) if a.calm && !full_screen() && !recording() => Ok(Some(a)),
                    Some(_) => Err(End::Later("it is not a calm moment any more".into())),
                    None => Err(End::Later("the fan control does not answer".into())),
                };
            }
            match a {
                Some(a) if a.hot => {
                    if c.ms() > 600_000 {
                        return Err("it is too hot for a change now. Try again when the PC is cooler".into());
                    }
                    self.phase("wait", 0);
                    std::thread::sleep(Duration::from_secs(2));
                }
                a => return Ok(a),
            }
        }
    }
    /// a word from the engine: it answers within a second or two, however long its rounds are
    fn ask(&self, ms: u64) -> Option<Alive> {
        let _ = std::fs::remove_file(self.f.join("alive.json"));
        let _ = std::fs::write(self.f.join("ask"), "");
        let mut c = Clock::new();
        while c.ms() < ms {
            if let Some(a) = Alive::read(&self.f) {
                return Some(a);
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        None
    }
    fn replace(&mut self, book: &Book, to: &Kept, was: Option<&Alive>) -> Result<(), Why> {
        let other = |e: String| (e, false);
        if book.on {
            sys::pause(true).map_err(other)?;
        }
        self.cut("stopped");
        self.move_in(to, |n| n != PROGRAMS[1]).map_err(other)?;
        self.cut("engine");
        if book.on {
            self.trial(&to.version, was, Try::New)?;
        }
        self.cut("tried");
        self.move_in(to, |n| n == PROGRAMS[1]).map_err(other)?;
        self.cut("app");
        Ok(())
    }
    /// from update\new into place; the programs last, and each file checked once more
    fn move_in(&self, k: &Kept, which: impl Fn(&str) -> bool) -> Result<(), String> {
        let mut v: Vec<&Item> = k.files.iter().filter(|f| which(&f.0)).collect();
        v.sort_by_key(|f| PROGRAMS.contains(&f.0.as_str()));
        for (n, sha) in v {
            let (a, b) = (self.f.join("new").join(n), self.dir.join(n));
            if win::sha256(&std::fs::read(&a).map_err(|e| format!("{}: {e}", a.display()))?) != *sha {
                return Err(format!("{n} changed on the way"));
            }
            if let Some(d) = b.parent() {
                std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
            }
            put(&a, &b, &self.f)?;
            self.cut(n);
        }
        Ok(())
    }
    /// Starts the engine and sees it drive the fans: the right version, from this folder, as much as the one before it. Its first
    /// word comes within 30 s. A new one must then go on: its `beat` steps forward with each whole control round, and it is
    /// seen for several of them, at its own pace. One that is silent for longer than a round takes, or ends, has failed
    fn trial(&mut self, version: &str, was: Option<&Alive>, how: Try) -> Result<(), Why> {
        let _ = std::fs::remove_file(self.f.join("alive.json"));
        let _ = std::fs::write(self.f.join("ask"), "");
        let mut c = Clock::new();
        let t = if how == Try::Runs { sys::query() } else { sys::start() };
        let r = self.watch(version, was, how == Try::New, &t, &mut c);
        let _ = std::fs::remove_file(self.f.join("ask"));
        // while the PC slept, or this program stood still, nobody saw what the engine did
        r.map_err(|e| (e, !c.stood))
    }
    fn watch(&mut self, version: &str, was: Option<&Alive>, new: bool, t: &sys::Task, c: &mut Clock) -> Result<(), String> {
        /// since it drives the fans
        struct Good {
            pid: u32,
            from: u64,
            beat: u64,
            /// when that beat came, and how many came since the first
            at: u64,
            rounds: u32,
        }
        let (rounds, goes_on) = if new { (ROUNDS, GOES_ON) } else { (0, 4000) };
        let mut why = if t.running() { "it said nothing".to_string() } else { format!("it did not start{}", if t.detail.is_empty() { String::new() } else { format!(" ({})", t.detail) }) };
        let exe = self.dir.join(PROGRAMS[0]).to_string_lossy().to_lowercase();
        let mut good: Option<Good> = None;
        let (mut every, mut said, mut off) = (0, 0, 0);
        loop {
            std::thread::sleep(Duration::from_millis(200));
            let now = c.ms();
            match &good {
                None if now > TRIAL => return Err(why),
                Some(g) if now > g.at + every + LATE => return Err("it stopped after it had begun".into()),
                _ => {}
            }
            if now > said + 20_000 {
                // the window takes one that says nothing for long as ended
                said = now;
                self.say();
            }
            // it is over already: no need to leave the fans with the board for longer. Asked again, as Windows may be about to start it
            off = if ["Running", "Queued"].contains(&sys::query().state.as_str()) { 0 } else { off + 1 };
            if off > 3 {
                return Err(if good.is_some() { "it ended again" } else { "it ended at once" }.into());
            }
            let Some(a) = Alive::read(&self.f) else { continue };
            every = (a.every * 1000.0) as u64;
            let runs = win::Proc::open(a.pid).is_some_and(|p| !p.gone(0) && p.path().is_some_and(|p| p.to_lowercase() == exe));
            if !runs || good.as_ref().is_some_and(|g| g.pid != a.pid) {
                why = "it ended again".into();
                if good.is_some() {
                    return Err(why);
                }
            } else if a.version != version {
                why = format!("version {} runs instead", a.version);
                good = None;
            } else if new && !was.map_or(a.ours || ["none", "thinkpad"].contains(&a.fan.as_str()), |w| a.as_good_as(w)) {
                why = "it does not drive the fans the old one drove".into();
                good = None;
            } else if let Some(g) = &mut good {
                if a.beat > g.beat {
                    (g.beat, g.at, g.rounds) = (a.beat, now, g.rounds + 1);
                    ends_in(every / 1000 + 180);
                }
                if g.rounds >= rounds && now - g.from >= goes_on && off == 0 {
                    return Ok(());
                }
            } else {
                good = Some(Good { pid: a.pid, from: now, beat: a.beat, at: now, rounds: 0 });
                ends_in(every / 1000 + 180);
                if new {
                    said = now;
                    self.phase("try", 0);
                }
            }
        }
    }

    // ---- the way back ----
    /// nothing is open: what an update that was cut off after its last step left behind
    fn settle(&mut self) {
        sys::drop_recovery();
        let book = Book::read(&self.f);
        if !State::read(&self.f).phase.is_empty() {
            self.clean(&book);
            if self.state.version == book.to {
                (self.state.result, self.state.text) = ("updated".into(), format!("Updated to {}.", book.to));
            }
            self.say();
        }
    }
    /// an exchange that nobody finished
    fn recover(&mut self, mut book: Book) {
        let _apart = sys::hold_restart();
        (self.by, self.state.to) = (book.by.clone(), book.to.clone());
        if book.tries > 0 {
            // cut off on the way back: what was decided about the version then still holds
            let again = !book.bad.contains(&book.to);
            self.undo(book, "it was interrupted", again);
        } else if !book.cuts.contains(&book.to) {
            // a power cut says nothing about the version: it gets one more try
            book.cuts.push(book.to.clone());
            self.undo(book, "it was interrupted", true);
        } else {
            self.undo(book, "it was interrupted twice", false);
        }
        self.state.phase.clear();
        self.say();
    }
    /// Puts the kept files back and starts the old engine. Can be cut off anywhere and done again: the record stays open
    /// until it is through, and as long as another program holds a file. `again`: the version may be tried once more by itself
    fn undo(&mut self, mut book: Book, why: &str, again: bool) -> String {
        ends_in(400);
        self.phase("undo", 0);
        let to = book.to.clone();
        if book.tries == 0 || book.why.is_empty() {
            self.log(&format!("{to} is taken out again: {why}"));
            book.why = why.into();
        }
        let why = book.why.clone();
        book.tries += 1;
        let old = book.back.clone().unwrap_or_default();
        if !again && !book.bad.contains(&to) {
            book.bad.push(to.clone());
        }
        let _ = book.write(&self.f);
        let there = |r: &Run, (n, sha): &Item| std::fs::read(r.dir.join(n)).is_ok_and(|b| win::sha256(&b) == *sha);
        let wrong: Vec<Item> = old.files.iter().filter(|f| !there(self, f)).cloned().collect();
        let mut held = vec![];
        // the new engine, or an old one that Windows started meanwhile
        if sys::query().running() && wrong.iter().any(|f| f.0 != PROGRAMS[1]) {
            held.extend(sys::pause(false).err());
        }
        let _ = std::fs::remove_dir_all(self.f.join("new"));
        let part = Kept { files: wrong, ..old.clone() };
        let staged = self.stage(&part);
        if staged.is_ok() {
            // each one that can go back goes back
            for (n, _) in &part.files {
                held.extend(self.move_in(&part, |x| x == n).err());
            }
        }
        for n in book.added.iter().filter(|n| allowed(n)) {
            let _ = std::fs::remove_file(self.dir.join(n));
        }
        self.cut("undone");
        let engine = std::fs::read(self.dir.join(PROGRAMS[0])).ok().and_then(|b| mark(&b, PROGRAMS[0])).unwrap_or_default();
        // hands the fans back: the old engine, also while the new one still lies in its place
        let kept = self.f.join(&old.version).join(PROGRAMS[0]);
        let kept = (engine != old.version && staged.is_ok() && kept.is_file()).then_some(kept);
        let hand_back = || match &kept {
            Some(k) => sys::restore_auto_by(k, &sys::find_config()),
            None => sys::restore_auto(&sys::find_config()),
        };
        if sys::unreturned() && !sys::query().running() {
            let _ = hand_back();
        }
        let (mut more, mut on) = (String::new(), true);
        if book.on {
            let mut r = Err("the one that is there does not work".to_string());
            if sys::query().running() {
                // it may be about to end: an updater that was cut off had just asked it to
                r = self.trial(&engine, None, Try::Runs).map_err(|e| e.0);
                if r.is_err() && sys::query().running() {
                    let _ = sys::pause(true);
                }
            }
            if r.is_err() && (engine == old.version || !book.bad.contains(&engine)) {
                // and one more start
                r = self.trial(&engine, None, Try::Old).map_err(|e| e.0).or_else(|e| if sys::start().running() { Ok(()) } else { Err(e) });
            }
            if let Err(e) = r {
                on = false;
                more = match hand_back() {
                    Ok(()) => format!(" The fan control is off ({e}); the board runs the fans."),
                    Err(b) => format!(" The fan control is off ({e}), and the fans could not be handed back to the board ({b}): restart the PC."),
                };
            }
        }
        // What is not in place yet is tried again by the update's own task, once a minute: for as long as somebody holds a
        // file, but only some times when the kept files are no good or the old engine does not start
        let left = old.files.iter().any(|f| !there(self, f));
        book.open = left && staged.is_ok() || (left || !on) && book.tries < 5;
        let then = if book.open { " It is tried again every minute." } else if on { "" } else { " Turn it on again." };
        let head = if book.bad.contains(&to) { format!("{to} did not work here ({why})") } else { format!("{to} was not installed ({why})") };
        let tail = match left {
            false => format!(", so {} is back.", old.version),
            true => format!(". {} cannot be put back yet: {}.", old.version, staged.err().into_iter().chain(held).collect::<Vec<_>>().join("; ")),
        };
        let text = format!("{head}{tail}{more}{then}");
        if !book.open {
            (book.back, book.added) = (None, vec![]);
        }
        // a record that is still open on the disk keeps its task: that one closes it when the file is let go
        if book.write(&self.f).is_ok() && !book.open {
            sys::drop_recovery();
            self.clean(&book);
        }
        self.state.result = "undone".into();
        if self.state.text != text {
            self.log(&text);
        }
        self.state.text = text.clone();
        text
    }
    /// one version is kept, nothing else
    fn clean(&self, book: &Book) {
        for e in std::fs::read_dir(&self.f).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            let old = strict(&n).is_some() && book.prev.as_ref().is_none_or(|p| p.version != n);
            if old || n == "new" || n == "held" {
                // a second name of a program that still runs stays until the next time
                for x in std::fs::read_dir(e.path()).into_iter().flatten().flatten().filter(|x| x.path().is_file()) {
                    let _ = std::fs::remove_file(x.path());
                }
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
        for n in ["ask", "alive.json"] {
            let _ = std::fs::remove_file(self.f.join(n));
        }
    }
}

/// a game, a film or a talk fills the screen
fn full_screen() -> bool {
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::UI::Shell::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    if let Some(t) = test("FANCURVE_TEST_FULLSCREEN") {
        return t == "1";
    }
    unsafe {
        let mut s = 0;
        if SHQueryUserNotificationState(&mut s) == 0 && [QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN, QUNS_PRESENTATION_MODE].contains(&s) {
            return true;
        }
        let h = GetForegroundWindow();
        if h.is_null() || h == GetDesktopWindow() || h == GetShellWindow() {
            return false;
        }
        let mut c = [0u16; 64];
        let n = GetClassNameW(h, c.as_mut_ptr(), 64) as usize;
        if ["WorkerW", "Progman"].contains(&String::from_utf16_lossy(&c[..n]).as_str()) {
            return false;
        }
        let mut r = std::mem::zeroed::<RECT>();
        let mut m = std::mem::zeroed::<MONITORINFO>();
        m.cbSize = std::mem::size_of_val(&m) as u32;
        // a maximized window leaves the taskbar; one that covers it too is full screen
        GetWindowRect(h, &mut r) != 0 && GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut m) != 0 && IsZoomed(h) == 0 && r.left <= m.rcMonitor.left && r.top <= m.rcMonitor.top && r.right >= m.rcMonitor.right && r.bottom >= m.rcMonitor.bottom
    }
}

/// Is something recorded now, or is there a call? As far as it can be seen from outside: a program uses the microphone or the
/// camera, or a program that is there to record the screen is open
fn recording() -> bool {
    const RECORDERS: [&str; 10] = ["obs64", "obs32", "obs", "streamlabs obs", "streamlabs desktop", "xsplit.core", "bandicam", "bdcam", "camtasiastudio", "camrecorder"];
    if test_server().is_some() {
        // what is open on the PC that runs the tests does not count
        return test("FANCURVE_TEST_RECORDING").is_some_and(|t| t == "1");
    }
    win::processes().iter().any(|p| RECORDERS.contains(&win::bare(&p.2).to_lowercase().as_str())) || !win::listens().is_empty()
}

/// The window's side: starts the updater, with one question of Windows when this program has no admin rights, and waits for it
pub fn ask_for(verb: &'static str) -> Result<(), String> {
    use windows_sys::Win32::System::Threading::*;
    use windows_sys::Win32::UI::Shell::*;
    let exe = dir().join(PROGRAMS[1]);
    let code = if win::is_admin() || test_server().is_some() {
        // outside the window's job: it goes on when the window is closed
        use std::os::windows::process::CommandExt;
        let go = |flags| std::process::Command::new(&exe).args(["--updater", verb]).creation_flags(flags | win::NO_WINDOW).stdin(std::process::Stdio::null()).spawn();
        let mut c = go(win::BREAKAWAY).or_else(|_| go(0)).map_err(|e| format!("Not updated: {e}."))?;
        c.wait().ok().and_then(|s| s.code()).unwrap_or(-1)
    } else {
        unsafe {
            let (v, f, a) = (win::wide("runas"), win::wide(&exe), win::wide(format!("--updater {verb}")));
            let mut i = std::mem::zeroed::<SHELLEXECUTEINFOW>();
            i.cbSize = std::mem::size_of_val(&i) as u32;
            i.fMask = SEE_MASK_NOCLOSEPROCESS;
            (i.lpVerb, i.lpFile, i.lpParameters) = (v.as_ptr(), f.as_ptr(), a.as_ptr());
            if ShellExecuteExW(&mut i) == 0 {
                return Err(if GetLastError() == ERROR_CANCELLED { "Not updated: the question of Windows was answered with No.".into() } else { format!("Not updated: Windows did not start the update (error {}).", GetLastError()) });
            }
            let mut c = 1;
            if !i.hProcess.is_null() {
                WaitForSingleObject(i.hProcess, 26 * 60_000);
                GetExitCodeProcess(i.hProcess, &mut c);
                CloseHandle(i.hProcess);
            }
            c as i32
        }
    };
    match code {
        // what happened is in update\state.json
        0 | 1 | 7 => Ok(()),
        3 => Err("Not updated: Windows gave no safe folder for it beside the program.".into()),
        5 => Err("Not updated: it needs admin rights.".into()),
        6 => Err("An update is under way already.".into()),
        _ => Err("Not updated: the update ended before it was done. What it began is put back within a minute.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_sleep_does_not_count() {
        let mut c = Clock { last: 1000, seen: 0, stood: false };
        assert_eq!((c.tick(1200), c.tick(7700), c.stood), (200, 6700, false));
        assert_eq!((c.tick(3_607_700), c.stood), (6700 + Clock::STEP, true));
        assert_eq!(c.tick(3_607_900), 6900 + Clock::STEP);
    }
    #[test]
    fn a_release_never_brings_a_setting_or_leaves_its_folder() {
        for p in ["fan-curve.exe", "FanCurveApp.exe", "README.md", "pawnio/LpcIO.bin", "licences/RUST-STANDARD-LIBRARY.html", "paceline/auto-fan-curve.json"] {
            assert!(allowed(p), "{p}");
        }
        for p in ["fan-curve.json", "fan-control.json", "fan-learn.json", "x.dll", "other.exe", "pawnio/x.exe", "pawnio/x.dll", "../x.md", "a/../x.md", "/x.md", "C:/x.md", "x.md:y", "update/journal.json", "Update/x.txt", "a//b.txt", "nul.txt", "a/con.bin", "", "a/b/c/d/e.txt", "x.md.", " x.md", "run.ps1", "a/x.ps1"] {
            assert!(!allowed(p), "{p}");
        }
    }
    #[test]
    fn a_program_that_runs_is_replaced_in_one_step() {
        let d = std::env::temp_dir().join(format!("fancurve-put-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let (old, new) = (d.join("a.exe"), d.join("b.exe"));
        let ping = Path::new(&std::env::var("SystemRoot").unwrap()).join("System32/ping.exe");
        std::fs::copy(&ping, &old).unwrap();
        std::fs::write(&new, "new").unwrap();
        use std::os::windows::process::CommandExt;
        let mut c = std::process::Command::new(&old).args(["-n", "60", "127.0.0.1"]).stdout(std::process::Stdio::null()).creation_flags(win::NO_WINDOW).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let r = put(&new, &old, &d);
        let runs = matches!(c.try_wait(), Ok(None));
        let _ = c.kill();
        let _ = c.wait();
        assert_eq!((r, runs, std::fs::read_to_string(&old).unwrap().as_str(), new.exists()), (Ok(()), true, "new", false));
        let _ = std::fs::remove_dir_all(&d);
    }
    #[test]
    fn the_record_comes_back_as_it_was_written() {
        let d = std::env::temp_dir().join(format!("fancurve-book-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let k = Kept { version: "2.4.0".into(), files: vec![("a/b.bin".into(), "12".into())] };
        let b = Book { open: true, to: "2.4.1".into(), by: "auto".into(), on: true, back: Some(k.clone()), added: vec!["x.md".into()], tries: 2, why: "x".into(), prev: Some(k), bad: vec!["2.3.9".into()], cuts: vec!["2.4.1".into()], refused: vec!["ab".into()] };
        b.write(&d).unwrap();
        assert_eq!(format!("{:?}", Book::read(&d)), format!("{b:?}"));
        let _ = std::fs::remove_dir_all(&d);
        assert!(!Book::read(&d).open);
    }
}
