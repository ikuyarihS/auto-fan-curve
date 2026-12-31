//! fan-curve.exe: the control program. Without a switch it is two processes: a small watcher (this one, what the
//! scheduled task starts) and the control loop it starts. When the loop dies or hangs the watcher hands the fans back to
//! the board at once and starts it again after a growing pause; when the watcher is ended the loop hands the fans back
//! itself and ends. The twin of fan-curve.ps1, same switches, same files.

use afc::engine::{self, End, Engine, Opt};
use afc::{files, win};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, Ordering};

/// the watcher this program runs under has ended
static GONE: AtomicBool = AtomicBool::new(false);

const HELP: &str = r#"fan-curve.exe - auto fan curve for Windows PCs and laptops (backends: razer, thinkpad, lhm, none = monitor-only)
Usage: fan-curve.exe [switches]   (the same switches as fan-curve.ps1)
  (no switch)            run the loop (the scheduled task runs this): a small watcher and the control loop it guards
  -Once                  one poll, then exit (the fan is left as set; a ThinkPad's fan goes back to its firmware)
  -DryRun                never write the fan; log what would be set
  -Shadow                run beside another fan program: reads, decides and logs, never writes a fan; its log and status
                         files go to the folder "shadow" next to the config
  -Config <path>         use this fan-curve.json; the log and ambient.json go next to it
  -AmbientOnce           fetch the outdoor temp once (Open-Meteo), write ambient.json, exit 0 ok / 1 failed
  -SimTemps "60,66,74"   test mode: simulated temps per poll ("cpu:gpu" pairs too; "-" = no temp), always dry-run
  -SimStepSec <s>        test mode: simulated seconds per poll (default intervalSec)
  -SimAmbientC <C>       test mode: simulated outdoor temp
  -Generate [-DryRun]    build a curve from the backend's rpm range and cpuTargetC/gpuTargetC; -DryRun prints it, writes nothing
  -Calibrate             step the fan from max to min rpm, log the steady temp of each level; exit 3 on abort,
                         exit 4 when another instance (the fan task) runs
  -RestoreAuto           put the fan back in the backend's auto mode and exit: 0 done, 1 restore failed, 4 another
                         instance holds the fan
  -SimHeaders <json>     test mode: mocked board fan headers and temps per poll
  -SimLoad <json>        test mode: per poll "load" (processes, gpuLoad) and "control" edits of fan-control.json
  -ListProfiles          print the profiles, the auto rules, the hard ceiling and the learning switch as JSON
  -RazerInfo             a Razer laptop: the fan device, its modes, the speeds set and real, the time per answer; reads only
  -Version               the version of this program
  -Help                  this list
Config keys: app/README.md, section "Driving it from Claude Code / scripts". Per-header control: HOW-TO-TUNE.md."#;

const SWITCHES: [&str; 18] = [
    "Once", "DryRun", "Config", "AmbientOnce", "SimTemps", "SimStepSec", "SimAmbientC", "Generate", "Calibrate", "RestoreAuto", "Help", "SimHeaders", "ListProfiles", "SimLoad", "Shadow", "RazerInfo", "Worker", "Version",
];

fn args() -> Result<(Opt, bool, String), String> {
    let mut o = Opt::default();
    let (mut help, mut worker) = (false, String::new());
    let mut a = std::env::args().skip(1);
    while let Some(x) = a.next() {
        let Some(n) = x.strip_prefix("--").or_else(|| x.strip_prefix('-')).or_else(|| (x == "/?").then_some("Help")) else { return Err(format!("unknown argument {x} (-Help lists the switches)")) };
        // as PowerShell reads them: any case, a short form that fits one switch only (the last three have none)
        let hit: Vec<&str> = SWITCHES.iter().copied().filter(|s| s.eq_ignore_ascii_case(n)).collect();
        let hit = if hit.is_empty() && !n.is_empty() { SWITCHES[..15].iter().copied().filter(|s| s.to_lowercase().starts_with(&n.to_lowercase())).collect() } else { hit };
        let [s] = hit[..] else { return Err(format!("unknown switch {x} (-Help lists them)")) };
        let mut val = || a.next().ok_or(format!("-{s} needs a value"));
        match s {
            "Once" => o.once = true,
            "DryRun" => o.dry = true,
            "Shadow" => o.shadow = true,
            "AmbientOnce" => o.ambient_once = true,
            "Generate" => o.generate = true,
            "Calibrate" => o.calibrate = true,
            "RestoreAuto" => o.restore_auto = true,
            "ListProfiles" => o.list_profiles = true,
            "Help" => help = true,
            "Version" => {
                println!("{}", afc::version_mark!("fan-curve.exe"));
                std::process::exit(0);
            }
            "RazerInfo" => std::process::exit(afc::razer::info()),
            "Config" => {
                let v = val()?;
                o.has_config = !v.is_empty();
                o.config = v.into();
            }
            "SimTemps" => o.sim_temps = val()?,
            "SimAmbientC" => o.sim_ambient = val()?,
            "SimHeaders" => o.sim_headers = val()?,
            "SimLoad" => o.sim_load = val()?,
            "SimStepSec" => o.sim_step = val()?.parse().map_err(|_| "-SimStepSec needs a whole number")?,
            _ => worker = val()?,
        }
    }
    if o.has_config {
        o.config = std::path::absolute(&o.config).map_err(|e| e.to_string())?;
    } else {
        o.config = std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.join("fan-curve.json"))).unwrap_or_default();
    }
    Ok((o, help, worker))
}

fn main() {
    win::quiet_crashes();
    let (opt, help, worker) = match args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    if help {
        println!("{HELP}");
        return;
    }
    if opt.generate {
        std::process::exit(Engine::generate(&opt));
    }
    std::process::exit(run(opt, &worker));
}

fn lock_name(shadow: bool) -> String {
    match std::env::var("FANCURVE_TEST_MUTEX") {
        Ok(n) if !n.is_empty() => format!(r"Global\FanCurveTest-{n}{}", if shadow { "-shadow" } else { "" }),
        _ if shadow => r"Global\RazerFanCurveShadow".into(),
        _ => r"Global\RazerFanCurve".into(),
    }
}

fn run(mut opt: Opt, worker: &str) -> i32 {
    // one poll beside the fan task: what that one drives and has on record is not this one's to change
    opt.busy = opt.once && !opt.dry && win::Mutex::exists(&lock_name(false));
    let sim = !opt.sim_temps.is_empty() || !opt.sim_headers.is_empty();
    let one_shot = opt.once || sim || opt.ambient_once || opt.list_profiles;
    let mut lock = None;
    if !one_shot {
        let (l, made) = win::Mutex::new(&lock_name(opt.shadow));
        // the loop's own lock is the watcher's: a second handle, so the name lives until the fans are handed back
        if !made && worker.is_empty() {
            note(&opt, "another instance runs; exit");
            return if opt.calibrate || opt.restore_auto { 4 } else { 0 };
        }
        lock = l;
    }
    // whoever holds real fans; what these start (nvidia-smi, razer-cli) runs as an ordinary program
    if !one_shot && !opt.dry && !opt.shadow {
        win::go_first();
    }
    // every run that stays: the watcher, and -DryRun or -Shadow started by the task scheduler. A calibration is watched by eye
    if !one_shot && worker.is_empty() && !opt.restore_auto && !opt.calibrate {
        win::drop_own_console();
    }
    let watch = !one_shot && worker.is_empty() && !opt.restore_auto && !opt.dry && !opt.shadow;
    if watch {
        return watcher(&opt);
    }
    // under a watcher: signs of life go to its page, and its end is noticed
    if let Some((pid, page)) = worker.split_once(',') {
        let owner = pid.parse().ok().and_then(win::Proc::open);
        if owner.is_none() && !opt.restore_auto {
            note(&opt, "the watcher is gone already; exit");
            return 1;
        }
        let (o, page) = (opt.clone(), page.to_string());
        // in every mode, whatever the program is busy with
        std::thread::spawn(move || guard(o, page, owner));
        let page = worker.split_once(',').unwrap().1;
        if let Some(p) = win::BeatPage::open(page, false) {
            p.use_it();
        }
    }
    let gone = || GONE.load(Ordering::Relaxed);
    let mut e = match Engine::new(opt.clone()) {
        Ok(e) => e,
        Err((c, why)) => {
            note(&opt, &why);
            return c;
        }
    };
    e.guarded = !worker.is_empty();
    // after a crash nobody watches a fan at the fallback speed: always back to the board
    let no_fallback = |e: &mut Engine| e.cfg.set("onExit", "auto".into());
    let code = if opt.list_profiles {
        println!("{}", afc::engine::profile::list_json(&e.pc).pretty());
        0
    } else if opt.ambient_once {
        e.ambient_once()
    } else if opt.restore_auto {
        // for a watcher, nothing on record and no razer fan: the loop had written nothing
        if !worker.is_empty() {
            no_fallback(&mut e);
        }
        if !worker.is_empty() && e.defaults.is_empty() && e.fan != "razer" { 0 } else { e.restore_auto() }
    } else if opt.calibrate {
        e.calibrate(&gone)
    } else {
        // the hand-back runs on every way out, a defect in the loop included
        let end = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| e.run(&gone)));
        if gone() || end.is_err() {
            no_fallback(&mut e);
        }
        e.finish();
        match end {
            Ok(End::OwnerGone) => 1,
            Ok(_) => 0,
            Err(_) => 101,
        }
    };
    drop(lock);
    code
}

/// a line of the watcher, or one from before the log is open
fn note(opt: &Opt, msg: &str) {
    let line = format!("{} {msg}", win::now().log());
    println!("{line}");
    if opt.list_profiles {
        return;
    }
    if let Some(d) = opt.config.parent() {
        let d = if opt.shadow { d.join("shadow") } else { d.to_path_buf() };
        let _ = files::append(&d.join("fan-curve.log"), &format!("{line}\r\n"));
    }
}
/// The program ends when the watcher does. It has the time of the hang limit to hand the fans back itself; when it is stuck
/// (a driver call that never returns) a program of its own does it, for this one may hold the bus lock of the fan chip until
/// it is gone. A hand-back ends itself at its limit, with or without a watcher
fn guard(opt: Opt, page: String, owner: Option<win::Proc>) {
    let ms = env_ms("FANCURVE_TEST_HANGMS", 10_000);
    if opt.restore_auto {
        std::thread::sleep(std::time::Duration::from_millis(3 * ms));
        std::process::exit(1);
    }
    let Some(owner) = owner else { return };
    while !owner.gone(60_000) {}
    GONE.store(true, Ordering::Relaxed);
    std::thread::sleep(std::time::Duration::from_millis(ms));
    note(&opt, "the watcher ended and this program is stuck: ended, the fans go back to board control");
    if let Ok(e) = std::env::current_exe() {
        let _ = Command::new(e).args(restore_args(&opt, &page)).creation_flags(win::NO_WINDOW).spawn();
    }
    std::process::exit(1);
}
fn restore_args(opt: &Opt, page: &str) -> Vec<String> {
    let mut a = vec!["-RestoreAuto".to_string(), "-Worker".into(), format!("{},{page}", std::process::id())];
    if opt.has_config {
        a.extend(["-Config".into(), opt.config.to_string_lossy().into_owned()]);
    }
    a
}
fn env_ms(k: &str, def: u64) -> u64 {
    std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(def)
}

/// starts the control loop, reads its signs of life, hands the fans back when it dies or hangs
fn watcher(opt: &Opt) -> i32 {
    let page = format!(r"Local\FanCurveBeat-{}", std::process::id());
    let Some(beat) = win::BeatPage::open(&page, true) else {
        note(opt, "watcher: no shared memory; exit");
        return 1;
    };
    let hang_ms = env_ms("FANCURVE_TEST_HANGMS", 10_000);
    let base = env_ms("FANCURVE_TEST_PAUSEMS", 5_000);
    let stop = opt.config.with_file_name("fan-curve.stop");
    let mut fails = 0u32;
    loop {
        beat.stamp();
        let began = win::awake_ms();
        let mut c = match start_loop(opt, &page) {
            Ok(c) => Some(c),
            Err(e) => {
                note(opt, &format!("watcher: the control loop did not start: {e}"));
                if opt.calibrate {
                    return 1;
                }
                // the fans are with the board; tried again as after a crash
                None
            }
        };
        if let Some(c) = &mut c {
            let mut hung = false;
            while !win::wait_child(c, 1000) {
                if win::awake_ms().saturating_sub(beat.last()) > hang_ms {
                    hung = true;
                    let _ = c.kill();
                    break;
                }
            }
            let code = if hung && !win::wait_child(c, 5000) { -1 } else { c.wait().ok().and_then(|s| s.code()).unwrap_or(-1) };
            if !hung && code == 0 {
                return 0;
            }
            // a calibration that ended by itself has put the fans back
            if opt.calibrate && !hung && (0..=4).contains(&code) {
                return code;
            }
            hand_back(opt, &page, 3 * hang_ms, &format!("watcher: the control loop {}", if hung { format!("gave no sign of life for {} s and was ended", hang_ms / 1000) } else { format!("ended with code {code}") }));
            if opt.calibrate {
                return 3;
            }
        }
        // a run of 10 min or more was a good one: the pause starts small again
        if win::awake_ms() - began >= 600_000 {
            fails = 0;
        }
        let wait = (base << fails.min(6)).min(60 * base);
        fails += 1;
        note(opt, &format!("watcher: started again in {} s", wait as f64 / 1000.0));
        let until = win::awake_ms() + wait;
        while win::awake_ms() < until {
            if engine::stop_asked(&stop, &opt.config.with_file_name("fan-auto.json")) {
                note(opt, "stop: Turn off asked the fan task to stop; the fans are on board control");
                return 0;
            }
            std::thread::sleep(std::time::Duration::from_millis(500.min(wait)));
        }
    }
}
fn start_loop(opt: &Opt, page: &str) -> std::io::Result<Child> {
    let exe = std::env::current_exe()?;
    let mk = |flags: u32| {
        let mut c = Command::new(&exe);
        if opt.has_config {
            c.arg("-Config").arg(&opt.config);
        }
        if opt.calibrate {
            c.arg("-Calibrate");
        }
        // a calibration writes to the console it was started from
        c.arg("-Worker").arg(format!("{},{page}", std::process::id())).env("FANCURVE_WORKER", "1").creation_flags(flags | if opt.calibrate { 0 } else { win::NO_WINDOW });
        c
    };
    // outside the task's own job when it allows that, so an ended task does not take the loop along before it has
    // handed the fans back (0x01000000 = CREATE_BREAKAWAY_FROM_JOB)
    mk(0x0100_0000).spawn().or_else(|_| mk(0).spawn())
}
/// the headers the dead loop wrote, back to the board; a razer fan back to auto, a ThinkPad's to its firmware. By a program of its own that reads no sensor
/// and has a time limit: what hung the loop never holds up the watcher
fn hand_back(opt: &Opt, page: &str, ms: u64, why: &str) {
    note(opt, why);
    let worker = format!("{},{page}", std::process::id());
    let a = restore_args(opt, page);
    let r = std::env::current_exe().and_then(|e| win::run(&e.to_string_lossy(), &a, ms));
    let ok = match r {
        Ok(Some(o)) => o.code == 0,
        Ok(None) => {
            note(opt, &format!("watcher: the hand-back did not finish in {} s and was ended", ms / 1000));
            false
        }
        // no second program to be had: here
        Err(_) => std::panic::catch_unwind(|| run(Opt { restore_auto: true, calibrate: false, ..opt.clone() }, &worker)).is_ok_and(|c| c == 0),
    };
    if !ok {
        note(opt, "watcher: the fans could not all be handed back; see the lines above");
    }
}
