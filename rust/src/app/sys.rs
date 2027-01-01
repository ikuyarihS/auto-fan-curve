//! What the app does outside its own files: the scheduled task, the Start with Windows entry, the weather place, the
//! update check, the CPU temp driver.

use super::state;
use crate::json::J;
use crate::{files, net, win};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows_sys::Win32::System::Registry::*;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn exe_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.to_path_buf())).unwrap_or_default()
}
/// a copy kept by an update (update\<version>) looks from the folder of the two programs, as they do
fn up(name: &str) -> Option<PathBuf> {
    crate::update::dir().ancestors().take(6).map(|d| d.join(name)).find(|p| p.is_file())
}
/// fan-curve.json next to the exe or up to five folders above it, else where a first run writes it
pub fn find_config() -> PathBuf {
    up("fan-curve.json").or_else(|| up("fan-curve.ps1").or_else(|| up("fan-curve.exe")).map(|p| p.with_file_name("fan-curve.json"))).unwrap_or_else(|| crate::update::dir().join("fan-curve.json"))
}
/// the config the fan task runs with
pub fn is_live(cfg: &Path) -> bool {
    let full = |p: &Path| std::path::absolute(p).map(|p| p.to_string_lossy().to_lowercase()).unwrap_or_default();
    full(cfg) == full(&find_config())
}
/// the control program: fan-curve.exe, else the script of a 1.x folder
pub fn control_program(cfg: &Path) -> Option<PathBuf> {
    ["fan-curve.exe", "fan-curve.ps1"].iter().find_map(|n| Some(exe_dir().join(n)).filter(|p| p.is_file()).or_else(|| Some(cfg.with_file_name(n)).filter(|p| p.is_file())).or_else(|| up(n)))
}

// ---- the scheduled task ----
#[derive(Clone, Default, Debug)]
pub struct Task {
    /// Running, Ready, Queued, Disabled, NotFound, Error, Unknown
    pub state: String,
    pub detail: String,
}
impl Task {
    fn new(s: &str, d: impl Into<String>) -> Task {
        Task { state: s.into(), detail: d.into() }
    }
    pub fn running(&self) -> bool {
        self.state == "Running"
    }
    pub fn can_toggle(&self) -> bool {
        ["Running", "Ready", "Queued"].contains(&self.state.as_str()) || self.state == "NotFound" && engine().is_some()
    }
    /// the short word (tray tip)
    pub fn word(&self) -> &str {
        match self.state.as_str() {
            "Running" => "On",
            "Ready" | "Disabled" => "Off",
            "Queued" => "Starting",
            "NotFound" => "Not installed",
            _ => "Unknown",
        }
    }
    /// the whole sentence
    pub fn line(&self) -> String {
        let n = task_name();
        match self.state.as_str() {
            "Running" => format!("On: the {n} task is running"),
            "Ready" => format!("Off: the {n} task is stopped"),
            "Queued" => "Starting: the task is queued".into(),
            "Disabled" => format!("The {n} task is disabled in Task Scheduler"),
            "NotFound" if engine().is_some() => "Not set up on this PC yet: the first time it is turned on, Windows asks for admin rights once".into(),
            "NotFound" => NO_ENGINE.into(),
            "Error" => format!("Could not read the fan task state: {}", self.detail),
            _ => format!("The fan task state is not known: {}", self.detail),
        }
    }
}
const NO_ENGINE: &str = "Not set up: fan-curve.exe is not beside this app. Unzip the whole download into one folder first";
/// the control program a fan task of this folder runs
fn engine() -> Option<PathBuf> {
    Some(crate::update::dir().join("fan-curve.exe")).filter(|p| p.is_file())
}
/// COM for every thread of the program, once and until it ends: a server unloaded between two calls would take the
/// objects (an error's text too) with it
fn com() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        let _ = windows::Win32::System::Com::CoIncrementMTAUsage();
    });
}
/// RazerFanCurve; the tests name another one (FANCURVE_TEST_TASK) so they never reach the real task
pub fn task_name() -> String {
    std::env::var("FANCURVE_TEST_TASK").ok().filter(|n| !n.is_empty()).unwrap_or(TASK.into())
}
const TASK: &str = "RazerFanCurve";
fn with_root<R>(f: impl FnOnce(&windows::Win32::System::TaskScheduler::ITaskFolder) -> windows::core::Result<R>) -> windows::core::Result<R> {
    use windows::Win32::System::Com::*;
    use windows::Win32::System::TaskScheduler::*;
    use windows::Win32::System::Variant::VARIANT;
    com();
    unsafe {
        let s: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        let e = VARIANT::default();
        s.Connect(&e, &e, &e, &e)?;
        f(&s.GetFolder(&windows::core::BSTR::from("\\"))?)
    }
}
fn with_task<R>(f: impl FnOnce(&windows::Win32::System::TaskScheduler::IRegisteredTask) -> windows::core::Result<R>) -> Result<R, Task> {
    let r = with_root(|r| unsafe { f(&r.GetTask(&windows::core::BSTR::from(task_name()))?) });
    r.map_err(|e| if e.code().0 as u32 == 0x8007_0002 { Task::new("NotFound", "") } else { Task::new("Error", e.message()) })
}
/// tests: a folder that stands for the task (state.txt, log.txt), so the real one is never reached
fn stub() -> Option<PathBuf> {
    std::env::var_os("FANCURVE_TEST_TASKDIR").filter(|d| !d.is_empty()).map(PathBuf::from)
}
fn stub_row(d: &Path, s: &str) {
    let _ = crate::files::append(&d.join("log.txt"), &format!("{} {s}\n", std::process::id()));
}
/// tests of the update: the file "real" in the stand-in folder makes it start the engine of this folder (a simulated PC)
fn stub_runs(d: &Path) -> bool {
    d.join("real").exists() && !win::is_admin()
}
/// A program a task of Windows starts has nothing of this one. The stand-in starts it itself, so the pipe somebody reads this one's
/// answer from must not go along: it would stay open as long as the fans are driven
fn own_pipes() {
    use windows_sys::Win32::{Foundation::*, System::Console::*};
    for h in [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        unsafe { SetHandleInformation(GetStdHandle(h), HANDLE_FLAG_INHERIT, 0) };
    }
}
fn stub_engine(d: &Path) -> Option<win::Proc> {
    std::fs::read_to_string(d.join("pid.txt")).ok()?.trim().parse().ok().and_then(win::Proc::open).filter(|p| !p.gone(0))
}
pub fn query() -> Task {
    if let Some(d) = stub().filter(|d| stub_runs(d)) {
        return Task::new(if stub_engine(&d).is_some() { "Running" } else { "Ready" }, "");
    }
    if let Some(d) = stub() {
        let mut s = std::fs::read_to_string(d.join("state.txt")).unwrap_or("NotFound".into()).trim().to_string();
        // the stand-in fan task obeys the stop request, unless it is one that does not
        if s == "Running" && find_config().with_file_name("fan-curve.stop").exists() && !d.join("deaf").exists() {
            s = "Ready".into();
            let _ = std::fs::write(d.join("state.txt"), &s);
            stub_row(&d, "stop");
        }
        return Task::new(&s, "");
    }
    match with_task(|t| unsafe { t.State() }) {
        Ok(s) => Task::new(["Unknown", "Disabled", "Queued", "Ready", "Running"].get(s.0 as usize).unwrap_or(&"Unknown"), ""),
        Err(t) => t,
    }
}
fn wait_state(want: &[&str], ms: u64) -> Task {
    let t0 = Instant::now();
    loop {
        let q = query();
        if want.contains(&q.state.as_str()) || q.state == "NotFound" || t0.elapsed() > Duration::from_millis(ms) {
            return q;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}
fn run_task() -> Result<(), Task> {
    if let Some(d) = stub() {
        if query().state == "NotFound" {
            return Err(Task::new("NotFound", ""));
        }
        let left = std::fs::read_to_string(d.join("startfails")).ok().and_then(|n| n.trim().parse::<u32>().ok()).unwrap_or(0);
        if left > 0 {
            let _ = std::fs::write(d.join("startfails"), (left - 1).to_string());
            stub_row(&d, "start refused");
            return Err(Task::new("Error", "refused"));
        }
        if stub_runs(&d) {
            use std::os::windows::process::CommandExt;
            own_pipes();
            let mut c = std::process::Command::new(crate::update::dir().join("fan-curve.exe"));
            c.arg("-Config").arg(find_config()).creation_flags(win::NO_WINDOW).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
            let c = c.spawn().map_err(|e| Task::new("Error", e.to_string()))?;
            let _ = std::fs::write(d.join("pid.txt"), c.id().to_string());
            stub_row(&d, &format!("start {}", c.id()));
            return Ok(());
        }
        let _ = std::fs::write(d.join("state.txt"), "Running");
        stub_row(&d, "start");
        return Ok(());
    }
    with_task(|t| unsafe { t.Run(&windows::Win32::System::Variant::VARIANT::default()).map(|_| ()) })
}
// ---- the first time: there is no fan task yet ----
/// The fan task of install-task.ps1, for the program in this folder: at the sign-in of `sid`, with the highest rights this user
/// has, on battery too, without an end, tried again 3 times when it fails, never twice at once
fn fan_task_xml(exe: &str, cfg: &str, sid: &str) -> String {
    let sid = xml(sid);
    format!(
        r#"<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task"><RegistrationInfo><Description>Auto Fan Curve: reads the temperatures and sets the fans.</Description></RegistrationInfo><Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{sid}</UserId></LogonTrigger></Triggers><Principals><Principal id="A"><UserId>{sid}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel></Principal></Principals><Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><ExecutionTimeLimit>PT0S</ExecutionTimeLimit><RestartOnFailure><Interval>PT1M</Interval><Count>3</Count></RestartOnFailure></Settings><Actions Context="A"><Exec><Command>{}</Command><Arguments>-Config "{}"</Arguments></Exec></Actions></Task>"#,
        xml(exe),
        xml(cfg)
    )
}
fn full(p: &Path) -> String {
    std::path::absolute(p).unwrap_or(p.into()).to_string_lossy().into_owned()
}
/// The admin's side of `make_task` (--task create <sid>). 0 = the task is there, else what Windows said
pub fn create_task(sid: &str) -> i32 {
    let Some(exe) = engine().filter(|_| is_sid(sid)) else { return 2 };
    use windows::Win32::System::TaskScheduler::TASK_CREATE;
    match made(register(&task_name(), &fan_task_xml(&full(&exe), &full(&find_config()), sid), TASK_CREATE.0).map_err(|e| e.code().0)) {
        Ok(_) => {
            // for a user without rights of its own on a task that an admin made. Not beside a fan program that runs already: a
            // second one would end at once, and `turn_on` says what is in the way
            if take_over().is_ok() {
                let _ = run_task();
            }
            0
        }
        Err(c) => c,
    }
}
/// a task that is there already is what was asked for: two "on" at the same moment make one
fn made(r: Result<(), i32>) -> Result<(), i32> {
    const EXISTS: i32 = 0x8007_00B7_u32 as i32;
    r.or_else(|c| if c == EXISTS { Ok(()) } else { Err(c) })
}
/// why no admin rights were given, by the error number of Windows: No is said only when it was answered
fn no_rights(e: u32) -> String {
    match e {
        windows_sys::Win32::Foundation::ERROR_CANCELLED => "the question of Windows was answered with No".into(),
        e => format!("Windows could not ask for admin rights: {}", windows::core::Error::from(windows::core::HRESULT::from_win32(e)).message()),
    }
}
/// Makes the fan task, with one question of Windows when this program has no admin rights. Err = a sentence why not
fn make_task() -> Result<(), String> {
    let exe = engine().ok_or(NO_ENGINE)?;
    let cfg = find_config();
    first_run(&cfg).map_err(|e| format!("Not turned on: the settings cannot be written: {e}"))?;
    let sid = win::user_sid().ok_or("Not turned on: Windows does not say who is signed in")?;
    // a file from a download is marked as such; nobody is there to ask when the task starts it
    for p in [exe.clone(), exe.with_file_name("FanCurveApp.exe")] {
        let mut mark = p.into_os_string();
        mark.push(":Zone.Identifier");
        let _ = std::fs::remove_file(mark);
    }
    if let Some(d) = stub() {
        // the error number of Windows in it; none = answered with No
        if let Ok(t) = std::fs::read_to_string(d.join("denied")) {
            return Err(format!("Not turned on: {}", no_rights(t.trim().parse().unwrap_or(windows_sys::Win32::Foundation::ERROR_CANCELLED))));
        }
        let new = std::fs::OpenOptions::new().write(true).create_new(true).open(d.join("task.xml")).and_then(|mut f| std::io::Write::write_all(&mut f, fan_task_xml(&full(&exe), &full(&cfg), &sid).as_bytes()));
        if new.is_ok() {
            let _ = std::fs::write(d.join("state.txt"), "Ready");
            stub_row(&d, "create");
        }
        return Ok(());
    }
    if task_name() != TASK {
        return Err("Not turned on: a test makes no task".into());
    }
    let code = if win::is_admin() { create_task(&sid) } else { elevated(&["--task", "create", &sid]).map_err(|e| format!("Not turned on: {e}"))? };
    match code {
        0 => Ok(()),
        c => Err(format!("Not turned on: Windows did not make the fan task: {}", windows::core::Error::from(windows::core::HRESULT(c)).message())),
    }
}
/// this program once more, with admin rights and without a window; Err = why it did not get them
fn elevated(args: &[&str]) -> Result<i32, String> {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
    use windows_sys::Win32::UI::Shell::*;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    unsafe {
        let (v, f, a) = (win::wide("runas"), win::wide(exe), win::wide(args.join(" ")));
        let mut i = std::mem::zeroed::<SHELLEXECUTEINFOW>();
        i.cbSize = std::mem::size_of_val(&i) as u32;
        i.fMask = SEE_MASK_NOCLOSEPROCESS;
        (i.lpVerb, i.lpFile, i.lpParameters) = (v.as_ptr(), f.as_ptr(), a.as_ptr());
        if ShellExecuteExW(&mut i) == 0 {
            return Err(no_rights(GetLastError()));
        }
        // one that says nothing in two minutes counts as failed (E_FAIL)
        let mut c = 0x8000_4005;
        if !i.hProcess.is_null() {
            if WaitForSingleObject(i.hProcess, 120_000) == 0 {
                GetExitCodeProcess(i.hProcess, &mut c);
            }
            CloseHandle(i.hProcess);
        }
        Ok(c as i32)
    }
}
/// The owner's "on": the fan task is made first where there is none, and it takes over from a fan program that runs without it.
/// Not running after it: `detail` says why, never nothing
pub fn turn_on() -> Task {
    // one at a time; a second "on" finds it running
    let _one = hold_restart();
    let q = query();
    if q.running() {
        return q;
    }
    if q.state == "NotFound" {
        if let Err(e) = make_task() {
            return Task::new("NotFound", e);
        }
        if query().running() {
            return wait_up(win::now().plus(-5.0));
        }
    }
    match take_over() {
        Err(e) => Task { detail: format!("Not turned on: {e}"), ..query() },
        Ok(other) => {
            let mut t = start();
            if other && t.running() {
                t.detail = "On. A fan program that ran without the fan task was stopped first".into();
            }
            t
        }
    }
}
/// what was saved counts now: a fan task that runs is started again, and a fan program that runs without it makes way for it
pub fn apply() -> Task {
    let mut t = if query().running() { restart_if_running() } else if runs_apart() { turn_on() } else { query() };
    if !t.running() && t.detail.is_empty() {
        t.detail = "Saved. It counts when fan control is turned on".into();
    }
    t
}

// ---- a fan program that runs without the fan task ----
/// every fan-curve.exe that runs now, without the ones it started itself: its process number, and its file when Windows tells it
fn fan_programs() -> Vec<(u32, Option<PathBuf>)> {
    let all: Vec<_> = win::processes().into_iter().filter(|p| p.2.eq_ignore_ascii_case("fan-curve.exe")).collect();
    all.iter().filter(|p| !all.iter().any(|q| q.0 == p.1)).map(|p| (p.0, win::Proc::open(p.0).and_then(|q| q.path()).map(PathBuf::from))).collect()
}
fn same_file(a: &Path, b: &Path) -> bool {
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or(p.into()).to_string_lossy().to_lowercase();
    real(a) == real(b)
}
/// the fan program of this folder runs, and the fan task does not run it
pub fn runs_apart() -> bool {
    let Some(e) = engine() else { return false };
    win::Mutex::exists(&lock_name()) && fan_programs().iter().any(|p| p.1.as_ref().is_some_and(|p| same_file(p, &e))) && !query().running()
}
/// Only one fan program sets the fans: it holds a lock, and a second one ends at once. So before the task starts, one of this
/// folder that runs without it is asked to stop: it hands the fans back first, as in a restart. Nothing is ended by force, and
/// the copy of another folder is not touched. Ok(true) = one was stopped; Err = what is in the way, and what to do
fn take_over() -> Result<bool, String> {
    if wait_lock_free(1500) {
        return Ok(false);
    }
    let e = engine().unwrap_or_default();
    // one whose file Windows does not tell is asked too: only a program that runs with the settings of this folder hears it
    let (ours, others): (Vec<_>, Vec<_>) = fan_programs().into_iter().partition(|p| p.1.as_ref().is_none_or(|p| same_file(p, &e)));
    let mut said = String::new();
    if !ours.is_empty() {
        let (cfg, f) = (find_config(), find_config().with_file_name("fan-curve.stop"));
        match files::write_atomic(&f, "restart") {
            Ok(_) => {
                let free = wait_lock_free(20000);
                let _ = std::fs::remove_file(&f);
                if free {
                    // a record that is still there names fans it did not hand back
                    if unreturned() {
                        let _ = restore_auto(&cfg);
                    }
                    return Ok(true);
                }
            }
            Err(e) => said = format!(" ({e})"),
        }
    } else if wait_lock_free(8000) {
        // one that was on its way out
        return Ok(false);
    }
    let list = |v: Vec<String>| v.join(" or ");
    let deaf: Vec<String> = ours.iter().filter(|p| win::Proc::open(p.0).is_some_and(|q| !q.gone(0))).map(|p| p.0.to_string()).collect();
    Err(if !deaf.is_empty() {
        format!("a fan program that runs without the fan task (process {}) did not stop{said}. End fan-curve.exe in Task Manager or restart the PC, then turn this on again", list(deaf))
    } else if !others.is_empty() {
        let who = others.iter().filter_map(|p| Some(format!("{} (process {})", p.1.as_ref()?.display(), p.0))).collect();
        format!("another copy of this app has the fans: {}. The fan task did not start it, so its own switch cannot stop it. Restart the PC, then turn this on again", list(who))
    } else {
        "another program holds the fan control. Close other copies of this app or restart the PC, then turn this on again".into()
    })
}
pub fn start() -> Task {
    let t0 = win::now();
    if let Err(t) = run_task() {
        return t;
    }
    let t = wait_state(&["Running"], 5000);
    if !t.running() {
        // so fast that nobody saw it run, or it never ran
        return Task::new("Error", ended_at_once(t0));
    }
    wait_up(t0)
}
fn wait_up(t0: crate::net::T) -> Task {
    // a start that ends at once (a bad config, the lock still held) reads Running first
    std::thread::sleep(Duration::from_millis(1500));
    let mut t = query();
    if !t.running() && t.detail.is_empty() {
        t.detail = ended_at_once(t0);
    }
    t
}
/// why a fan program that was started at `t0` does not run any more, in its own last words
fn ended_at_once(t0: crate::net::T) -> String {
    let l = state::Log::read(&find_config());
    let at = l.last.get(..19).and_then(|t| crate::net::T::parse(&t.replace(' ', "T")));
    match l.last.get(20..).filter(|_| at.is_some_and(|t| t.since(t0) >= -2.0)) {
        Some(w) => format!("The fan program did not stay on. Its last words: {}", w.trim_end_matches('.')),
        None => "The fan program did not start, and wrote nothing to fan-curve.log. Start it once more, or restart the PC".into(),
    }
}
fn lock_name() -> String {
    std::env::var("FANCURVE_TEST_MUTEX").ok().filter(|n| !n.is_empty()).map(|n| format!(r"Global\FanCurveTest-{n}")).unwrap_or(r"Global\RazerFanCurve".into())
}
fn wait_lock_free(ms: u64) -> bool {
    let t0 = Instant::now();
    while win::Mutex::exists(&lock_name()) {
        if t0.elapsed() > Duration::from_millis(ms) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    true
}
/// asks the fan task to stop by itself (it hands the fans back on its way out); true = it did. `word`: "stop" ends a lost
/// temp that still counts, "restart" (Save) keeps it
fn ask_stop(cfg: &Path, ms: u64, word: &str) -> bool {
    let f = cfg.with_file_name("fan-curve.stop");
    if !query().running() || files::write_atomic(&f, word).is_err() {
        return false;
    }
    let t = wait_state(&["Ready", "Disabled"], ms);
    let _ = std::fs::remove_file(&f);
    ["Ready", "Disabled"].contains(&t.state.as_str())
}
fn end_task() -> Task {
    let r = match stub() {
        Some(d) if stub_runs(&d) => {
            if let Some(p) = stub_engine(&d) {
                p.kill();
            }
            stub_row(&d, "end");
            Ok(())
        }
        Some(d) => {
            // one that Windows carries out late
            if let Some(s) = std::fs::read_to_string(d.join("latestop")).ok().and_then(|n| n.trim().parse().ok()) {
                std::thread::sleep(Duration::from_secs(s));
            }
            let _ = std::fs::write(d.join("state.txt"), "Ready");
            stub_row(&d, "end");
            if d.join("stophangs").exists() {
                std::thread::sleep(Duration::from_secs(300));
            }
            Ok(())
        }
        None => with_task(|t| unsafe { t.Stop(0) }),
    };
    if let Err(t) = r {
        return t;
    }
    wait_state(&["Ready", "Disabled"], 5000)
}
pub fn stop() -> Task {
    let cfg = find_config();
    // a restart still under way (its window was ended by force) would start the task again after this: it ends first
    let t0 = Instant::now();
    while win::Mutex::exists(&restart_lock()) && t0.elapsed() < Duration::from_secs(150) {
        std::thread::sleep(Duration::from_millis(200));
    }
    let own = ask_stop(&cfg, 20000, "stop");
    if !own {
        let t = end_task();
        if t.state == "Error" || t.state == "NotFound" || t.running() {
            return t;
        }
    }
    wait_lock_free(15000);
    let mut t = query();
    match restore_auto(&cfg) {
        Err(e) => Task::new("Error", format!("the task stopped, but fan auto is not confirmed: {e}")),
        Ok(_) => {
            t.detail = if own { "the fan task put the fans back to board control as it stopped" } else { "fan back to auto" }.into();
            t
        }
    }
}
// ---- what an update asks of the task ----
/// Ends the fan task for a moment: it hands the fans back itself, as in a restart; one that does not is ended, and the fans
/// are handed back for it. `sound`: the program in place is one that can do that
pub fn pause(sound: bool) -> Result<(), String> {
    let cfg = find_config();
    // one that may be broken gets less time to answer: the old one is waiting
    let own = ask_stop(&cfg, if sound { 20000 } else { 6000 }, "restart");
    if !own {
        let t = end_task();
        if t.state == "Error" || t.running() {
            return Err(format!("the fan task did not stop{}", if t.detail.is_empty() { String::new() } else { format!(": {}", t.detail) }));
        }
    }
    if !wait_lock_free(15000) {
        return Err("another fan control runs".into());
    }
    // a record that is still there names fans nobody handed back
    if sound && (!own || unreturned()) {
        restore_auto(&cfg)?;
    }
    Ok(())
}
pub fn unreturned() -> bool {
    find_config().with_file_name("fan-defaults.json").exists()
}
/// no restart of the task by the window while this is held
pub fn hold_restart() -> Option<win::Mutex> {
    let t0 = Instant::now();
    loop {
        let (l, made) = win::Mutex::new(&restart_lock());
        if made || t0.elapsed() > Duration::from_secs(150) {
            return l;
        }
        drop(l);
        std::thread::sleep(Duration::from_millis(200));
    }
}
/// the program the fan task runs; None = there is no such task
pub fn task_program() -> Result<Option<String>, String> {
    use windows::core::Interface;
    use windows::Win32::System::TaskScheduler::*;
    if stub().is_some() {
        return Ok(None);
    }
    let r = with_task(|t| unsafe {
        let a: IExecAction = t.Definition()?.Actions()?.get_Item(1)?.cast()?;
        let mut p = Default::default();
        a.Path(&mut p)?;
        Ok(p.to_string())
    });
    match r {
        Ok(p) => Ok(Some(p)),
        Err(t) if t.state == "NotFound" => Ok(None),
        Err(t) => Err(format!("the fan task cannot be read: {}", t.detail)),
    }
}
fn recovery_name() -> String {
    task_name() + "-update"
}
fn xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}
fn is_sid(s: &str) -> bool {
    let p: Vec<&str> = s.split('-').collect();
    p.len() > 3 && p[0].eq_ignore_ascii_case("S") && p[1..].iter().all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}
/// The SID of the account `name`. The task gives a name without its PC, and on a PC named like its user that name is the PC, no
/// account: then the one of that name on this PC (`pc`) counts. `find`: what Windows knows by a name (win::account);
/// `kinds`: what it may be. Not found: the name as it is
fn account_sid(name: &str, kinds: &[i32], pc: &str, find: &dyn Fn(&str) -> Option<(String, i32)>) -> String {
    if name.is_empty() || is_sid(name) {
        return name.into();
    }
    let of = |n: &str| find(n).filter(|f| kinds.contains(&f.1)).map(|f| f.0);
    of(name).or_else(|| if name.contains('\\') { None } else { of(&format!(r"{pc}\{name}")) }).unwrap_or(name.into())
}
/// the account of the fan task, for the task of an update
fn recovery_account(user: &str, group: &str, pc: &str, find: &dyn Fn(&str) -> Option<(String, i32)>) -> String {
    use windows_sys::Win32::Security::{SidTypeAlias, SidTypeGroup, SidTypeUser, SidTypeWellKnownGroup};
    recovery_who(&account_sid(user, &[SidTypeUser], pc, find), &account_sid(group, &[SidTypeGroup, SidTypeAlias, SidTypeWellKnownGroup], pc, find))
}
fn recovery_who(user: &str, group: &str) -> String {
    match (user, group) {
        ("", "") => "<GroupId>S-1-5-32-544</GroupId>".into(),
        ("", g) => format!("<GroupId>{}</GroupId>", xml(g)),
        (u, _) => format!("<UserId>{}</UserId><LogonType>InteractiveToken</LogonType>", xml(u)),
    }
}
fn recovery_xml(exe: &str, who: &str, from: &str) -> String {
    format!(
        r#"<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task"><RegistrationInfo><Description>Auto Fan Curve: puts the old version back when an update is cut off. Gone when the update is done.</Description></RegistrationInfo><Triggers><LogonTrigger><Enabled>true</Enabled></LogonTrigger><TimeTrigger><Repetition><Interval>PT1M</Interval><StopAtDurationEnd>false</StopAtDurationEnd></Repetition><StartBoundary>{from}</StartBoundary><Enabled>true</Enabled></TimeTrigger></Triggers><Principals><Principal id="A">{who}<RunLevel>HighestAvailable</RunLevel></Principal></Principals><Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><StartWhenAvailable>true</StartWhenAvailable><ExecutionTimeLimit>PT0S</ExecutionTimeLimit><Priority>5</Priority></Settings><Actions Context="A"><Exec><Command>{}</Command><Arguments>--updater recover</Arguments></Exec></Actions></Task>"#,
        xml(exe)
    )
}
/// Windows starts `exe` --updater recover after each sign-in and once a minute, from a minute from now on
pub fn set_recovery(exe: &Path) -> Result<(), String> {
    if let Some(d) = stub() {
        return std::fs::write(d.join("recovery.txt"), exe.to_string_lossy().as_bytes()).map_err(|e| e.to_string());
    }
    use windows::core::BSTR;
    use windows::Win32::System::TaskScheduler::*;
    // the account of the fan task; without one, whichever admin is signed in
    let who = with_task(|t| unsafe {
        let p = t.Definition()?.Principal()?;
        let (mut u, mut g) = (BSTR::new(), BSTR::new());
        p.UserId(&mut u)?;
        let _ = p.GroupId(&mut g);
        Ok((u.to_string(), g.to_string()))
    });
    let (user, group) = who.unwrap_or_default();
    put_recovery(&recovery_xml(&exe.to_string_lossy(), &recovery_account(&user, &group, &win::pc_name(), &win::account), &win::now().plus(60.0).iso()), TASK_CREATE_OR_UPDATE.0)
}
fn put_recovery(xml: &str, how: i32) -> Result<(), String> {
    register(&recovery_name(), xml, how).map_err(|e| e.message())
}
/// `how`: make it, change it, or only look whether Windows would take it (1)
fn register(name: &str, xml: &str, how: i32) -> windows::core::Result<()> {
    use windows::core::BSTR;
    use windows::Win32::System::TaskScheduler::*;
    use windows::Win32::System::Variant::VARIANT;
    let e = VARIANT::default();
    with_root(|f| unsafe { f.RegisterTask(&BSTR::from(name), &BSTR::from(xml), how, &e, &e, TASK_LOGON_NONE, &e).map(|_| ()) }).or_else(|e| match e.code().is_ok() {
        true => Ok(()), // only looked at: fine, and there is no task to hand back
        false => Err(e),
    })
}
pub fn drop_recovery() {
    if let Some(d) = stub() {
        let _ = std::fs::remove_file(d.join("recovery.txt"));
        return;
    }
    let _ = with_root(|f| unsafe { f.DeleteTask(&windows::core::BSTR::from(recovery_name()), 0) });
}

fn restart_lock() -> String {
    lock_name() + ".restart"
}
/// an explicit restart: it starts a task that is off too
pub fn restart() -> Task {
    restart_apart(true)
}
/// Save's restart: a task that is off stays off
pub fn restart_if_running() -> Task {
    restart_apart(false)
}
/// Stop and start of the fan task by a short program of its own, outside the window's job on purpose: a window ended by
/// force in the middle never leaves the fans without their task. It ends by itself (finish_restart), within about a minute
fn restart_apart(always: bool) -> Task {
    use std::os::windows::process::CommandExt;
    if stub().is_some() {
        own_pipes();
    }
    let mk = |flags: u32| {
        let mut c = std::process::Command::new(std::env::current_exe()?);
        c.args(["--task", if always { "finish-restart" } else { "finish-restart-running" }]).creation_flags(win::NO_WINDOW | flags);
        c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn()
    };
    // a job without a door (another program started this one): inside it, as good as it gets
    let c = match mk(win::BREAKAWAY).or_else(|_| mk(0)) {
        Ok(c) => c,
        Err(e) => return Task::new("Error", format!("restart failed: {e}")),
    };
    // it always ends by itself, so waiting for its last word is safe
    let o = c.wait_with_output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    match o.trim().split_once('\t') {
        Some((s, d)) => Task::new(s, d),
        None if !o.trim().is_empty() => Task::new(o.trim(), ""),
        None => {
            let t = query();
            if t.running() { t } else { Task::new("Error", "restart failed: Windows did not answer in time") }
        }
    }
}
/// The helper's side. One rule: from the stop on, for 60 s, a task that is not running is started, whatever the stop does. The
/// stop runs on a thread of its own, so one that hangs or lands late holds nothing up; it is over at once when the stop is
/// done and the task runs. Refused all the time: the fans go back to auto, then one last start. A clock of its own ends the
/// program when Windows does not answer at all
pub fn finish_restart(always: bool) -> Task {
    use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
    const LIMIT: u64 = 60;
    static END: AtomicU64 = AtomicU64::new(u64::MAX);
    // one restart at a time; a second one waits, so the task starts with the newest settings
    let t0 = Instant::now();
    let lock = loop {
        let (l, made) = win::Mutex::new(&restart_lock());
        if made || t0.elapsed() > Duration::from_secs(150) {
            break l;
        }
        drop(l);
        std::thread::sleep(Duration::from_millis(200));
    };
    let ends_in = |s: u64| END.store(win::awake_ms() + s * 1000, SeqCst);
    ends_in(LIMIT);
    std::thread::spawn(|| loop {
        std::thread::sleep(Duration::from_millis(500));
        if win::awake_ms() >= END.load(SeqCst) {
            std::process::exit(1);
        }
    });
    let q = query();
    if !q.running() {
        if !always {
            return q;
        }
        // the longest way: asked, waited for, its fans handed back
        ends_in(LIMIT + 60);
        if q.state != "NotFound" {
            if let Err(e) = take_over() {
                return Task { detail: format!("Not turned on: {e}"), ..query() };
            }
        }
    }
    // counted from the stop: a slow first answer costs none of it
    ends_in(LIMIT + 15);
    let t0 = Instant::now();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let done = !q.running() || ask_stop(&find_config(), 15000, "restart") || ["Ready", "Disabled"].contains(&end_task().state.as_str()) || !query().running();
        if done {
            wait_lock_free(10000);
        }
        let _ = tx.send(done);
    });
    // None: the stop is under way
    let (mut stopped, mut t, mut ours) = (None, Task::default(), false);
    while t0.elapsed() < Duration::from_secs(LIMIT) {
        if stopped.is_none() {
            stopped = rx.recv_timeout(Duration::from_millis(500)).ok();
            // the steps of the stop take 30 s at most; one that takes longer hangs
            if stopped.is_none() && t0.elapsed() < Duration::from_secs(32) {
                continue;
            }
        } else {
            std::thread::sleep(Duration::from_millis(if ours || !t.running() { 700 } else { 0 }));
        }
        t = query();
        if t.state == "NotFound" {
            break;
        }
        if !t.running() && t.state != "Queued" {
            t = start();
            ours |= t.running();
        }
        // a stop that was not confirmed may still land: watched to the end of the limit
        if t.running() && stopped == Some(true) {
            break;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    if t.state != "NotFound" && !query().running() {
        ends_in(75);
        let r = restore_auto(&find_config());
        t = start();
        if !t.running() {
            t = Task::new("Error", format!("Windows did not start the task for {LIMIT} s{}", if r.is_ok() { "; the fans are on board control" } else { ", and fan auto is not confirmed" }));
        }
    } else if stopped == Some(false) && !ours {
        t = Task::new("Error", "the task did not stop: it runs on with the old settings");
    }
    drop(lock);
    t
}
pub fn run_control(cfg: &Path, args: &[&str], ms: u64) -> Result<win::Out, String> {
    run_engine(&control_program(cfg).ok_or("fan-curve.exe not found next to the app")?, cfg, args, ms)
}
fn run_engine(p: &Path, cfg: &Path, args: &[&str], ms: u64) -> Result<win::Out, String> {
    let mut a: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    a.extend(["-Config".to_string(), std::path::absolute(cfg).map_err(|e| e.to_string())?.to_string_lossy().into_owned()]);
    win::run(&p.to_string_lossy(), &a, ms).map_err(|e| e.to_string())?.ok_or(format!("{} did not finish in {} s and was ended", p.display(), ms / 1000))
}
pub fn restore_auto(cfg: &Path) -> Result<(), String> {
    restore_auto_by(&control_program(cfg).ok_or("fan-curve.exe not found next to the app")?, cfg)
}
/// the fans back to the board, by this copy of fan-curve.exe
pub fn restore_auto_by(engine: &Path, cfg: &Path) -> Result<(), String> {
    if !cfg.exists() {
        return Err("no fan-curve.json found, so the fan backend is unknown".into());
    }
    for _ in 0..4 {
        let r = run_engine(engine, cfg, &["-RestoreAuto"], 60000)?;
        match r.code {
            0 => return Ok(()),
            4 => {
                wait_lock_free(5000);
            }
            c => {
                let o = r.out + &r.err;
                let l = o.lines().rev().find(|l| l.contains("restore failed")).or(o.lines().last()).unwrap_or("");
                return Err(format!("-RestoreAuto exit {c}: {l}"));
            }
        }
    }
    Err("another control program still holds the fan (the task, or a calibrate run)".into())
}

// ---- Start with Windows ----
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_TEST: &str = r"Software\FanCurveAppTest";
pub struct Startup {
    pub key: String,
}
impl Startup {
    pub fn new() -> Startup {
        Startup { key: RUN.into() }
    }
    /// tests only: a key under HKCU\Software\FanCurveAppTest, nothing else
    pub fn test_key(p: &str) -> Option<Startup> {
        let p = p.trim().replace('/', "\\");
        let p = p.trim_matches('\\');
        let p = ["HKCU\\", "HKEY_CURRENT_USER\\"].iter().find(|h| p.len() > h.len() && p.is_char_boundary(h.len()) && p[..h.len()].eq_ignore_ascii_case(h)).map(|h| &p[h.len()..]).unwrap_or(p);
        let l = p.to_lowercase();
        let ok = (l == RUN_TEST.to_lowercase() || l.starts_with(&(RUN_TEST.to_lowercase() + "\\"))) && !p.split('\\').any(|s| ["", ".", ".."].contains(&s.trim()));
        ok.then(|| Startup { key: p.into() })
    }
    pub fn command(exe: &str) -> String {
        format!("\"{exe}\" --tray")
    }
    pub fn get(&self) -> Option<String> {
        let mut b = [0u16; 2048];
        let mut n = std::mem::size_of_val(&b) as u32;
        let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, win::wide(&self.key).as_ptr(), win::wide("FanCurveApp").as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), b.as_mut_ptr() as _, &mut n) };
        (r == 0).then(|| String::from_utf16_lossy(&b[..(n as usize / 2).saturating_sub(1)])).filter(|s| !s.is_empty())
    }
    pub fn set(&self, on: bool, exe: &str) -> Result<(), String> {
        let (k, v) = (win::wide(&self.key), win::wide("FanCurveApp"));
        let r = unsafe {
            if on {
                let d = win::wide(Self::command(exe));
                RegSetKeyValueW(HKEY_CURRENT_USER, k.as_ptr(), v.as_ptr(), REG_SZ, d.as_ptr() as _, (d.len() * 2) as u32)
            } else {
                match RegDeleteKeyValueW(HKEY_CURRENT_USER, k.as_ptr(), v.as_ptr()) {
                    2 => 0,
                    r => r,
                }
            }
        };
        if r == 0 {
            Ok(())
        } else {
            Err(std::io::Error::from_raw_os_error(r as i32).to_string())
        }
    }
    pub fn line(&self) -> String {
        let me = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        match self.get() {
            None => "Off: Windows does not start the app when you sign in.".into(),
            Some(v) if v.eq_ignore_ascii_case(&Self::command(&me)) => "On: the app starts in the tray when you sign in to Windows.".into(),
            Some(v) => format!("On, but the entry starts {v}. Turn it off and on again to point it at this copy."),
        }
    }
}

// ---- the place for the outdoor temp ----
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub name: String,
    pub lat: f64,
    pub lon: f64,
}
impl Place {
    pub fn of(j: &J) -> Option<Place> {
        let (a, b) = (j.get("latitude").dbl()?, j.get("longitude").dbl()?);
        let ok = !j.get("latitude").is_null() && !j.get("longitude").is_null() && (-90.0..=90.0).contains(&a) && (-180.0..=180.0).contains(&b);
        let n = j.get("name").text();
        ok.then(|| Place { name: if n.trim().is_empty() { "custom".into() } else { n.trim().into() }, lat: a, lon: b })
    }
    pub fn json(&self) -> J {
        crate::obj! { "name" => &self.name, "latitude" => self.lat, "longitude" => self.lon }
    }
    pub fn text(&self) -> String {
        format!("{} ({}, {})", self.name, net::g(self.lat), net::g(self.lon))
    }
}
/// Open-Meteo city search
pub fn search_city(q: &str) -> Result<Vec<Place>, String> {
    let body = match std::env::var("FANCURVE_GEOCODE_STUB") {
        Ok(f) if !f.is_empty() => std::fs::read_to_string(f).map_err(|e| e.to_string())?,
        _ => {
            let enc: String = q.trim().bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
            let (c, b) = win::https_get(&format!("https://geocoding-api.open-meteo.com/v1/search?name={enc}&count=8&language=en&format=json"), 10, 1 << 20)?;
            if c != 200 {
                return Err(format!("the search answered {c}"));
            }
            String::from_utf8_lossy(&b).into_owned()
        }
    };
    let j = J::parse(&body)?;
    Ok(j.get("results").items().iter().filter_map(|r| {
        let mut p = Place::of(r)?;
        let more: Vec<String> = ["admin1", "country"].iter().map(|k| r.get(k).text()).filter(|t| !t.is_empty() && *t != p.name).collect();
        if !more.is_empty() {
            p.name = format!("{}, {}", p.name, more.join(", "));
        }
        p.lat = net::rd(p.lat, 2);
        p.lon = net::rd(p.lon, 2);
        Some(p)
    }).collect())
}
/// the Windows location, only when Windows already allows it for desktop apps: never a prompt
pub fn windows_location() -> Result<Place, String> {
    let near = |a: f64, b: f64| Place { name: "Windows location".into(), lat: net::rd(a, 2), lon: net::rd(b, 2) };
    if let Ok(s) = std::env::var("FANCURVE_LOCATOR_STUB") {
        let v: Vec<f64> = s.strip_prefix("allowed:").unwrap_or("").split(',').filter_map(|x| x.parse().ok()).collect();
        return if v.len() == 2 { Ok(near(v[0], v[1])) } else { Err(if s == "denied" { "Windows does not allow it for desktop apps".into() } else { "Windows location failed".into() }) };
    }
    const K: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\location";
    let allow = |h: HKEY, k: &str| {
        let mut b = [0u16; 32];
        let mut n = 64;
        let r = unsafe { RegGetValueW(h, win::wide(k).as_ptr(), win::wide("Value").as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), b.as_mut_ptr() as _, &mut n) };
        r == 0 && String::from_utf16_lossy(&b).starts_with("Allow")
    };
    if !(allow(HKEY_LOCAL_MACHINE, K) && allow(HKEY_CURRENT_USER, K) && allow(HKEY_CURRENT_USER, &format!(r"{K}\NonPackaged"))) {
        return Err("Windows does not allow it for desktop apps (Settings > Privacy > Location)".into());
    }
    // on its own thread: a location service that never answers is left behind, not waited for
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let r = (|| -> windows::core::Result<(f64, f64)> {
            use windows::Devices::Geolocation::*;
            com();
            let p = Geolocator::new()?.GetGeopositionAsync()?.join()?.Coordinate()?.Point()?.Position()?;
            Ok((p.Latitude, p.Longitude))
        })();
        let _ = tx.send(r.map_err(|e| e.message()));
    });
    match rx.recv_timeout(Duration::from_secs(20)) {
        Ok(Ok((a, b))) => Ok(near(a, b)),
        Ok(Err(e)) => Err(format!("Windows location failed: {e}")),
        Err(_) => Err("Windows location did not answer in 20 s".into()),
    }
}
/// where the outdoor temp is read, for "auto": the Windows location, else the last manual city
pub fn resolve_auto(c: &J) -> (Option<Place>, String) {
    match windows_location() {
        Ok(p) => (Some(p), "auto, from Windows".into()),
        Err(e) => {
            let m = Place::of(c.get("manualLocation")).or_else(|| Place::of(c.get("location")));
            let n = if m.is_some() { "the last manual city is used" } else { "pick a city" };
            (m, format!("{e}: {n}"))
        }
    }
}

// ---- updates and the driver ----
pub type Ver = (u32, u32, u32);
pub fn ver(s: &str) -> Option<Ver> {
    let mut p = s.trim().trim_start_matches(['v', 'V']).split(['.', '-', '+']).map(|x| x.parse::<u32>());
    Some((p.next()?.ok()?, p.next()?.ok()?, p.next().and_then(|x| x.ok()).unwrap_or(0)))
}
pub fn ver_text(v: Ver) -> String {
    format!("{}.{}.{}", v.0, v.1, v.2)
}
pub const RELEASES: &str = "https://github.com/ikuyarihS/auto-fan-curve/releases";
pub struct Release {
    pub ver: Ver,
    pub url: String,
}
/// the newest of a list of releases that has the file; one still being built has none yet
fn newest(list: &J, asset: &dyn Fn(&str) -> bool) -> Option<Release> {
    let of = |j: &J| {
        let ver = ver(j.get("tag_name").text().trim_start_matches("rust-"))?;
        let url = j.get("assets").items().iter().find(|a| asset(&a.get("name").text())).map(|a| a.get("browser_download_url").text()).unwrap_or_default();
        Some(Release { ver, url })
    };
    let all: Vec<Release> = list.items().into_iter().filter(|j| !j.get("draft").truthy()).filter_map(of).collect();
    all.into_iter().filter(|r| !r.url.is_empty()).max_by_key(|r| r.ver)
}
fn latest(repo: &str, stub: &str, path: &str, asset: &dyn Fn(&str) -> bool) -> Result<Release, String> {
    let body = match std::env::var(stub) {
        Ok(f) if f == "fail" => return Err("no connection (stub)".into()),
        Ok(f) if !f.is_empty() => std::fs::read_to_string(f).map_err(|e| e.to_string())?,
        _ => {
            let (c, b) = win::https_get(&format!("https://api.github.com/repos/{repo}/{path}"), 15, 4 << 20)?;
            match c {
                200 => String::from_utf8_lossy(&b).into_owned(),
                404 => return Err("no release yet".into()),
                c => return Err(format!("GitHub answered {c}")),
            }
        }
    };
    let j = J::parse(&body)?;
    if j.is_arr() {
        return newest(&j, asset).ok_or("the list holds no release to download".into());
    }
    let v = ver(&j.get("tag_name").text()).ok_or("the release has no version")?;
    let url = j.get("assets").items().iter().find(|a| asset(&a.get("name").text())).map(|a| a.get("browser_download_url").text()).unwrap_or_default();
    Ok(Release { ver: v, url })
}
pub fn check_update() -> Result<Release, String> {
    if std::env::var("FANCURVE_UPDATE_FEED").unwrap_or_default().is_empty() {
        // what the update itself would take
        return crate::update::newest().map(|r| Release { ver: r.ver, url: format!("{RELEASES}/tag/rust-v{}", ver_text(r.ver)) });
    }
    // 2.x is out as pre-releases, which releases/latest leaves out
    latest("ikuyarihS/auto-fan-curve", "FANCURVE_UPDATE_FEED", "releases?per_page=30", &|n| n.ends_with(".zip"))
}
pub fn driver_installed() -> bool {
    match std::env::var("FANCURVE_PAWNIO_STUB") {
        Ok(s) if !s.is_empty() => s != "missing",
        _ => win::reg_key_exists(r"SYSTEM\CurrentControlSet\Services\PawnIO"),
    }
}
pub fn driver_version() -> Option<Ver> {
    if let Ok(s) = std::env::var("FANCURVE_PAWNIO_STUB") {
        return ver(&s);
    }
    win::reg_text(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO", "DisplayVersion").and_then(|v| ver(&v))
}
pub fn latest_driver() -> Result<Release, String> {
    latest("namazso/PawnIO.Setup", "FANCURVE_PAWNIO_FEED", "releases/latest", &|n| n.eq_ignore_ascii_case("PawnIO_setup.exe"))
}
/// (button text, can be pressed)
pub fn driver_button(latest: Option<Ver>) -> (String, bool) {
    if !driver_installed() {
        return ("Install CPU temp driver".into(), true);
    }
    match (driver_version(), latest) {
        (Some(v), Some(l)) if v < l => (format!("Update CPU temp driver (installed {}, latest {})", ver_text(v), ver_text(l)), true),
        (Some(v), Some(_)) => (format!("CPU temp driver {} (latest)", ver_text(v)), false),
        (Some(v), None) => (format!("CPU temp driver {} installed", ver_text(v)), false),
        (None, Some(l)) => (format!("Update CPU temp driver (installed version unknown, latest {})", ver_text(l)), true),
        (None, None) => ("CPU temp driver installed".into(), false),
    }
}
/// Ok(signer) when Windows trusts the file's signature
pub fn signer(p: &Path) -> Result<String, String> {
    use windows_sys::Win32::Security::Cryptography::*;
    use windows_sys::Win32::Security::WinTrust::*;
    unsafe {
        let f = win::wide(p);
        let mut fi = std::mem::zeroed::<WINTRUST_FILE_INFO>();
        fi.cbStruct = std::mem::size_of_val(&fi) as u32;
        fi.pcwszFilePath = f.as_ptr();
        let mut d = std::mem::zeroed::<WINTRUST_DATA>();
        d.cbStruct = std::mem::size_of_val(&d) as u32;
        d.dwUIChoice = WTD_UI_NONE;
        d.fdwRevocationChecks = WTD_REVOKE_NONE;
        d.dwUnionChoice = WTD_CHOICE_FILE;
        d.Anonymous.pFile = &mut fi;
        d.dwStateAction = WTD_STATEACTION_VERIFY;
        let mut g = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        let r = WinVerifyTrust(std::ptr::null_mut(), &mut g, &mut d as *mut _ as *mut _);
        let mut name = String::new();
        if r == 0 {
            let pd = WTHelperProvDataFromStateData(d.hWVTStateData);
            let sg = if pd.is_null() { std::ptr::null_mut() } else { WTHelperGetProvSignerFromChain(pd, 0, 0, 0) };
            let c = if sg.is_null() { std::ptr::null_mut() } else { WTHelperGetProvCertFromChain(sg, 0) };
            if !c.is_null() {
                let mut b = [0u16; 512];
                let n = CertNameToStrW(X509_ASN_ENCODING, &(*(*(*c).pCert).pCertInfo).Subject, CERT_X500_NAME_STR, b.as_mut_ptr(), 512);
                name = String::from_utf16_lossy(&b[..(n as usize).saturating_sub(1)]);
            }
        }
        d.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(std::ptr::null_mut(), &mut g, &mut d as *mut _ as *mut _);
        if r != 0 {
            return Err(format!("the signature is not valid (0x{r:08X})"));
        }
        Ok(name)
    }
}
fn pinned(s: &str) -> bool {
    let parts: Vec<&str> = s.split(',').map(str::trim).collect();
    parts.contains(&"CN=namazso.eu") && parts.contains(&"O=namazso")
}
pub fn verify_driver(p: &Path) -> Result<(), String> {
    let s = signer(p)?;
    if pinned(&s) {
        Ok(())
    } else {
        Err(format!("signed by {s}, not by namazso"))
    }
}
/// the official installer in a fresh folder of its own, its signature checked; the folder is gone when dropped
pub struct Setup {
    dir: PathBuf,
    pub file: PathBuf,
    /// held open without write or delete sharing, so the checked file is the one that runs
    hold: Option<std::fs::File>,
}
impl Drop for Setup {
    fn drop(&mut self) {
        self.hold = None;
        // a virus scanner may still read it
        for _ in 0..30 {
            if std::fs::remove_dir_all(&self.dir).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}
pub fn fetch_driver() -> Result<Setup, String> {
    use std::os::windows::fs::OpenOptionsExt;
    let r = latest_driver()?;
    if !r.url.starts_with("https://github.com/namazso/PawnIO.Setup/") {
        return Err("the release names no installer on github.com".into());
    }
    let (c, b) = win::https_get(&r.url, 30, 64 << 20)?;
    if c != 200 || b.len() < 1000 {
        return Err(format!("the download answered {c}"));
    }
    let mut id = [0u8; 16];
    unsafe { windows_sys::Win32::Security::Cryptography::BCryptGenRandom(std::ptr::null_mut(), id.as_mut_ptr(), 16, 2) };
    let dir = std::env::temp_dir().join(format!("pawnio-{}", id.iter().map(|b| format!("{b:02x}")).collect::<String>()));
    std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
    let file = dir.join("PawnIO_setup.exe");
    std::fs::write(&file, b).map_err(|e| e.to_string())?;
    let hold = std::fs::OpenOptions::new().read(true).share_mode(1).open(&file).map_err(|e| e.to_string())?;
    let s = Setup { dir, file, hold: Some(hold) };
    verify_driver(&s.file)?;
    Ok(s)
}
/// runs the installer elevated (Windows asks) and waits for it
pub fn install_driver() -> Result<String, String> {
    use windows_sys::Win32::UI::Shell::*;
    let s = fetch_driver()?;
    verify_driver(&s.file)?;
    unsafe {
        let (v, f) = (win::wide("runas"), win::wide(&s.file));
        let mut i = std::mem::zeroed::<SHELLEXECUTEINFOW>();
        i.cbSize = std::mem::size_of_val(&i) as u32;
        i.fMask = SEE_MASK_NOCLOSEPROCESS;
        i.lpVerb = v.as_ptr();
        i.lpFile = f.as_ptr();
        i.nShow = 1;
        if ShellExecuteExW(&mut i) == 0 {
            return Err(format!("not installed: {}", no_rights(windows_sys::Win32::Foundation::GetLastError())));
        }
        if !i.hProcess.is_null() {
            windows_sys::Win32::System::Threading::WaitForSingleObject(i.hProcess, 600_000);
            windows_sys::Win32::Foundation::CloseHandle(i.hProcess);
        }
    }
    if driver_installed() {
        // the board's fan headers of a desktop are looked for once, when the fan task starts
        Ok(format!("CPU temp driver installed. The CPU temperature comes by itself within a minute.{}", if crate::razer::this_pc() { "" } else { " To set the fans of a desktop PC, turn fan control off and on once." }))
    } else {
        Err("the installer ended, but the driver is not there".into())
    }
}
/// opens a page of ours in the owner's browser
pub fn open_page(url: &str) {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    if url.starts_with("https://github.com/") || url.starts_with("https://pawnio.eu") {
        unsafe { ShellExecuteW(std::ptr::null_mut(), win::wide("open").as_ptr(), win::wide(url).as_ptr(), std::ptr::null(), std::ptr::null(), 1) };
    }
}

/// a config for the first run; an existing file is never touched
pub fn first_run(cfg: &Path) -> Result<bool, String> {
    if cfg.exists() {
        return Ok(false);
    }
    let mut d = crate::engine::first_config(crate::razer::this_pc());
    for (k, v) in [("cpuSource", J::from("lhm")), ("hwinfoEnabled", false.into()), ("boostEnabled", true.into()), ("rampDownEnabled", true.into()), ("ambientEnabled", true.into()), ("roomTempC", 24.into()), ("roomRiseC", 4.into()), ("locationMode", "auto".into())] {
        if !d.has(k) {
            d.set(k, v);
        }
    }
    files::write_atomic(cfg, &d.pretty()).map(|_| true)
}

// ---- the health warnings already shown as a notification ----
/// (warnings to show now, the record to keep): each id once per raise; an id that cleared drops out, so it shows again
/// when it comes back
pub fn plan_toasts(items: &[J], seen: &J) -> (Vec<String>, J) {
    let mut fresh = vec![];
    let mut next = vec![];
    for i in items {
        let (id, since) = (i.get("id").text(), i.get("since").text());
        if id.is_empty() {
            continue;
        }
        if seen.get(&id).text() != since || !seen.has(&id) {
            fresh.push(i.get("message").text());
        }
        next.push((id, J::from(since)));
    }
    (fresh, J::Obj(next))
}
pub fn health_items(cfg: &Path) -> Vec<J> {
    let s = state::read_json(&cfg.with_file_name("fan-status.json"));
    let a = state::read_json(&cfg.with_file_name("fan-auto.json"));
    let j = if s.get("at").text() >= a.get("at").text() && s.has("health") { s } else { a };
    j.get("health").arr().to_vec()
}
pub fn new_toasts(cfg: &Path) -> Vec<String> {
    let p = cfg.with_file_name("fan-health-toasted.json");
    let seen = state::read_json(&p);
    let (f, next) = plan_toasts(&health_items(cfg), &seen);
    if !super::store::same(&next, &seen) && !(next.entries().is_empty() && !p.exists()) {
        let _ = files::write_atomic(&p, &next.pretty());
    }
    f
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_is_said_only_when_it_was_answered_and_a_task_that_exists_is_made() {
        assert!(no_rights(1223).contains("answered with No"));
        for e in [5, 1260, 740, 2] {
            let t = no_rights(e);
            assert!(!t.contains("answered") && t.starts_with("Windows could not ask for admin rights: ") && t.len() > 45, "{t}");
        }
        assert_eq!([made(Ok(())), made(Err(0x8007_00B7_u32 as i32)), made(Err(0x8007_0005_u32 as i32))], [Ok(()), Ok(()), Err(0x8007_0005_u32 as i32)]);
    }
    /// Windows itself reads the task of an update; nothing is registered
    #[test]
    fn windows_takes_the_task_that_looks_after_an_update() {
        std::env::set_var("FANCURVE_TEST_TASK", "FanCurveUnitTest");
        const LOOK_ONLY: i32 = 1;
        for who in ["<GroupId>S-1-5-32-544</GroupId>", "<UserId>S-1-5-18</UserId>", "<UserId>S-1-5-18</UserId><LogonType>InteractiveToken</LogonType>"] {
            let x = recovery_xml(r"C:\Program Files (x86)\a & b\update\2.4.0\FanCurveApp.exe", who, &win::now().plus(60.0).iso());
            assert_eq!(put_recovery(&x, LOOK_ONLY), Ok(()), "{who}");
        }
        assert!(put_recovery("<Task/>", LOOK_ONLY).is_err());
        // whatever a name holds, the task stays whole: at worst Windows does not know the account
        assert_eq!(recovery_who(r"PC\Tom & <Jerry>", "x"), r"<UserId>PC\Tom &amp; &lt;Jerry&gt;</UserId><LogonType>InteractiveToken</LogonType>");
        assert_eq!((recovery_who("", "R&D").as_str(), recovery_who("", "").as_str()), ("<GroupId>R&amp;D</GroupId>", "<GroupId>S-1-5-32-544</GroupId>"));
        let whole = |who: &str| put_recovery(&recovery_xml("a.exe", who, &win::now().iso()), LOOK_ONLY).err().unwrap_or_default();
        let broken = whole("<UserId>Tom & Jerry</UserId>");
        assert!(!broken.is_empty() && whole(&recovery_who("Tom & Jerry", "")) != broken);
    }
    /// what the fan task says about its account, and the account the task of an update names
    #[test]
    fn the_task_of_an_update_names_its_account_by_the_sid() {
        // what Windows would know; 1 a user, 2 to 5 a group, the PC itself, a group of the PC, one that is always there
        let known = [
            ("tom", "S-1-5-21-7", 3), (r"tom\tom", "S-1-5-21-7-1001", 1), // a PC named like its user
            ("Mary Jane", "S-1-5-21-7-1002", 1), (r"CORP\ann", "S-1-5-21-8-1103", 1), (r"AzureAD\Mary Jane", "S-1-12-1-1-2-3-4", 1),
            (r"MicrosoftAccount\ann@example.com", "S-1-11-96-1", 1), ("Users", "S-1-5-32-545", 4), (r"tom\Users", "S-1-5-21-7-1003", 1),
            ("SYSTEM", "S-1-5-18", 5), ("INTERACTIVE", "S-1-5-4", 5), ("Lab", "S-1-5-21-9", 3), (r"tom\Lab", "S-1-5-21-7-1004", 4),
        ];
        let asked = std::cell::RefCell::new(vec![]);
        let find = |n: &str| {
            asked.borrow_mut().push(n.to_string());
            known.iter().find(|k| k.0.eq_ignore_ascii_case(n)).map(|k| (k.1.to_string(), k.2))
        };
        for (name, want, asks) in [
            ("Tom", "S-1-5-21-7-1001", 2),
            ("Mary Jane", "S-1-5-21-7-1002", 1),
            (r"CORP\ann", "S-1-5-21-8-1103", 1),
            (r"AzureAD\Mary Jane", "S-1-12-1-1-2-3-4", 1),
            (r"MicrosoftAccount\ann@example.com", "S-1-11-96-1", 1),
            ("Users", "S-1-5-21-7-1003", 2), // a user named like a group
            ("S-1-5-21-7-1001", "S-1-5-21-7-1001", 0),
            // nothing found, or no user: as it is
            ("Bob & Co", "Bob &amp; Co", 2),
            (r"CORP\bob", r"CORP\bob", 1),
            ("SYSTEM", "SYSTEM", 2),
            ("S-1-x", "S-1-x", 2),
        ] {
            asked.borrow_mut().clear();
            assert_eq!(recovery_account(name, "", "TOM", &find), format!("<UserId>{want}</UserId><LogonType>InteractiveToken</LogonType>"), "{name}");
            assert_eq!(asked.borrow().len(), asks, "{name}: {:?}", asked.borrow());
        }
        // a task of a group stays one of a group
        for (name, want) in [("Users", "S-1-5-32-545"), ("INTERACTIVE", "S-1-5-4"), ("Lab", "S-1-5-21-7-1004"), ("S-1-5-32-544", "S-1-5-32-544"), ("Tom", "Tom"), ("R&D", "R&amp;D"), ("", "S-1-5-32-544")] {
            assert_eq!(recovery_account("", name, "TOM", &find), format!("<GroupId>{want}</GroupId>"), "{name}");
        }
    }
    /// the user of this PC, by the real Windows; nothing is registered
    #[test]
    fn windows_takes_the_sid_of_the_user() {
        std::env::set_var("FANCURVE_TEST_TASK", "FanCurveUnitTest");
        let look = |who: &str| put_recovery(&recovery_xml("a.exe", who, &win::now().plus(60.0).iso()), 1);
        let whoami = std::env::var("SystemRoot").unwrap() + r"\System32\whoami.exe";
        let o = win::run(&whoami, &["/user", "/fo", "csv", "/nh"].map(String::from), 30000).unwrap().unwrap();
        let (name, sid) = o.out.trim().trim_matches('"').split_once("\",\"").expect("whoami");
        let who = recovery_account(name, "", &win::pc_name(), &win::account);
        assert_eq!(who, recovery_who(sid, ""));
        assert_eq!(look(&who), Ok(()));
        // the fault of 2.5.0: the bare name of the PC is no account
        let pc = win::pc_name();
        assert!(win::account(&pc).is_some_and(|a| a.1 != windows_sys::Win32::Security::SidTypeUser));
        assert!(look(&recovery_who(&pc, "")).is_err_and(|e| e.contains("UserId")));
    }
    /// the fan task of a first install: Windows itself reads it; nothing is registered
    #[test]
    fn windows_takes_the_fan_task() {
        let sid = win::user_sid().unwrap();
        assert!(is_sid(&sid) && sid.starts_with("S-1-5-21-") || sid.starts_with("S-1-"), "{sid}");
        let x = fan_task_xml(r"E:\Down & loads\fan-curve.exe", r"E:\Down & loads\fan-curve.json", &sid);
        assert_eq!(register("FanCurveUnitTest", &x, 1).map_err(|e| e.message()), Ok(()));
        for t in ["<LogonTrigger>", "<RunLevel>HighestAvailable<", "<DisallowStartIfOnBatteries>false<", "<StopIfGoingOnBatteries>false<", "<ExecutionTimeLimit>PT0S<", "<Interval>PT1M</Interval><Count>3<", "IgnoreNew", r#"<Arguments>-Config "E:\Down &amp; loads\fan-curve.json"</Arguments>"#] {
            assert!(x.contains(t), "{t}");
        }
        assert!(register("FanCurveUnitTest", &x.replace("PT1M", "1M"), 1).is_err(), "Windows does look at it");
        // no program beside this test: nothing to switch on, and the text says what to do
        let t = Task::new("NotFound", "");
        assert!(!t.can_toggle() && t.line().contains("Unzip the whole download"));
    }
    #[test]
    fn toasts_once_per_raise() {
        let i = |id: &str, s: &str| crate::obj! { "id" => id, "since" => s, "message" => id };
        let (f, r) = plan_toasts(&[i("a", "1"), i("b", "1")], &J::Null);
        assert_eq!(f, ["a", "b"]);
        let (f, r) = plan_toasts(&[i("a", "1")], &r);
        assert!(f.is_empty());
        let (f, _) = plan_toasts(&[i("a", "1"), i("b", "2")], &r);
        assert_eq!(f, ["b"]);
    }
    #[test]
    fn test_run_key_only() {
        assert!(Startup::test_key(r"HKCU\Software\FanCurveAppTest\x").is_some());
        for k in [r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", r"Software\FanCurveAppTest\..\x", r"Software\FanCurveAppTestx", ""] {
            assert!(Startup::test_key(k).is_none(), "{k}");
        }
    }
    #[test]
    fn versions() {
        assert_eq!(ver("v1.2.5"), Some((1, 2, 5)));
        assert!(ver("2.0.0") > ver("1.9.9"));
        let new = |t: &str| newest(&J::parse(t).unwrap(), &|n| n.ends_with(".zip")).map(|r| (r.ver, r.url));
        let one = |tag: &str, more: &str, zip: &str| format!(r#"{{"tag_name":"{tag}"{more},"assets":[{{"name":"a{zip}","browser_download_url":"u-{tag}"}}]}}"#);
        // a pre-release counts, in any order; a draft and one without its file do not
        let l = [one("v1.2.5", "", ".zip"), one("rust-v2.1.3", r#","prerelease":true"#, ".zip"), one("rust-v2.1.10", "", ".zip"), one("rust-v3.0.0", r#","draft":true"#, ".zip"), one("rust-v2.2.0", "", ".txt"), one("nightly", "", ".zip")];
        assert_eq!(new(&format!("[{}]", l.join(","))), Some(((2, 1, 10), "u-rust-v2.1.10".into())));
        assert_eq!(new("[]"), None);
        assert!(pinned("C=HU, O=namazso, CN=namazso.eu") && !pinned("CN=namazso.eu.evil, O=namazso"));
    }
}
