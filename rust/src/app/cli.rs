//! The headless commands of FanCurveApp.exe, the same words and exit codes as the 1.x app.

use super::state::{self, Auto, Control, Log};
use super::store::{self, edit, Profiles};
use super::sys::{self, Startup};
use crate::engine::{curve_json, headers::header_errors, profile};
use crate::json::J;
use crate::{files, net, obj, win};
use std::path::{Path, PathBuf};

pub const HELP: &str = r#"FanCurveApp - auto fan curve app (window, tray, headless commands)
Usage: FanCurveApp.exe [command] [options]
  (no command)                     the tray icon and the window (single instance)
  --config <json>                  use this fan-curve.json (default: the one found next to the app)
  --tray                           start in the tray, no window (the Start with Windows entry)
  --help | -h | /?                 this list
Read:
  --show [<json>]                  the config path, its JSON and the fan backend last logged (razer, thinkpad, lhm, none)
  --validate [<json>]              check the config; exit 0 valid, 1 invalid (each problem printed)
  --tail [<json>]                  the last cpu/gpu/fan reading and the cpu source from fan-curve.log
  --find-config                    the config path the app uses
  --headers [validate]             the live fan-status.json and the config's "headers" | check them
  --room-estimate [<json>]         the Room (est.) value: room=<C> source=fixed|outdoor|roomTempC
Change:
  --apply <json> key=value ...     write values (same as --save): $.minRpm=2600, curve=50:2600,70:4000, cpuSource=lhm ...
  --save <json> key=value ...      the same
  --preset list|save|load|delete <json> [name] [curve=...]
  --preset apply <json> "Work (2026-12)"   the built-in preset
  --location show|detect|search <q>|manual <q> [--pick n] [--lat x --lon y --name n] [--config <json>]
Profiles and smart control (written to fan-control.json; the fan task reads it within one poll):
  --profile list [--json] | show   the profiles | the active one and why
  --profile <name> | next | auto   pin a profile | pin the next one | back to automatic
  --profile save <name> <json> | delete <name>   add or change a profile (checked first) | remove it
  --pin <fan> <pct> | --unpin <fan>|all   hold a fan header at 20 to 100% | back on its curve
  --pin-rpm <rpm>|off              hold the laptop fan at an rpm | back on its curve (the hard ceiling still wins); a ThinkPad's
                                   fan at the step for it (1 to 7 between minRpm and maxRpm)
  --learning on|off|reset          the learned trims on | set aside | forgotten
Test:
  --simulate <json> <temps> [--ambient <C>]   run the control program's -SimTemps on a temp copy of the config
  --render <png> [--config <json>] [--theme dark|light|system] [--width <px>] [--height <px>] [--scale 100|150] [--expand]
           [--look push|streams|slabs|air|orbit|threads] [--open fan|temps|theme] [--details]
           [--section curve|fans|profiles|task|tuning|driver|about] [--header <name>] [--frames <n>]
                                   draw offscreen, never shown: the Overview in a theme, all details, or a page of Settings;
                                   --frames says what one picture of the live part costs
  --smoke [--config <json>]        build the window without showing it
Run:
  --task state|start|stop|restart  the fan-curve scheduled task (stop puts the fan back in auto; the first start makes it,
                                   Windows asks once)
  --task restore-auto [--config <json>]   only the fan back to auto
  --startup state|on|off [--exe <path>]   the Start with Windows entry
  --update check                   is a newer version out?
  --update now|back                install the newest version, or go back to the one before (Windows asks once)
  --update auto [on|off]           new versions are installed without asking, at a calm moment
  --driver check|verify <file>|fetch   the CPU temp driver (PawnIO); fetch never runs it
  --plugin [--config <json>]       as a Paceline plugin: started by Paceline, publishes the readings, ends with it
Control program (fan-curve.exe -Help lists its switches): -Once -DryRun -Shadow -Config -AmbientOnce -SimTemps -Generate -Calibrate -RestoreAuto
Config keys: app/README.md, section "Driving it from Claude Code / scripts"."#;

pub fn arg<'a>(a: &'a [String], n: &str) -> Option<&'a str> {
    a.iter().position(|x| x == n).and_then(|i| a.get(i + 1)).map(|s| s.as_str())
}
fn pos(a: &[String], i: usize) -> Option<&str> {
    a.get(i).map(|s| s.as_str()).filter(|s| !s.starts_with("--"))
}
fn full(p: &Path) -> String {
    std::path::absolute(p).unwrap_or(p.into()).display().to_string()
}
macro_rules! fail {
    ($c:expr, $($t:tt)*) => {{ eprintln!($($t)*); return $c }};
}

/// Some(exit code) when the arguments name a command; None = the tray or the window
pub fn run(a: &[String]) -> Option<i32> {
    // --startup may stand anywhere, also as --startup=<verb>
    let mut a: Vec<String> = a.to_vec();
    if let Some(i) = a.iter().position(|x| x.to_lowercase().starts_with("--startup") && (x.len() == 9 || x.as_bytes()[9] == b'=')) {
        let x = a.remove(i);
        let mut h = vec!["--startup".to_string()];
        if let Some((_, v)) = x.split_once('=') {
            h.push(v.to_lowercase());
        } else if a.get(i).is_some_and(|v| !v.starts_with("--")) {
            h.push(a.remove(i).trim().to_lowercase());
        }
        h.extend(a);
        a = h;
    }
    let a = &a[..];
    let cfg = arg(a, "--config").map(PathBuf::from).unwrap_or_else(sys::find_config);
    let at = || pos(a, 1).map(PathBuf::from).unwrap_or(cfg.clone());
    Some(match a.first().map(|s| s.as_str()).unwrap_or("") {
        "--help" | "-h" | "/?" => {
            println!("{HELP}");
            0
        }
        "--find-config" => {
            println!("{}", full(&cfg));
            0
        }
        "--show" => show(&at()),
        "--validate" => validate(&at()),
        "--tail" => tail(&at()),
        "--headers" => headers(a, &cfg),
        "--room-estimate" => {
            let p = at();
            match store::load(&p) {
                Ok(c) => {
                    let (r, s) = state::room(&p, &c);
                    println!("room={} source={s}", net::f1(r));
                    0
                }
                Err(e) => fail!(Some(1), "no config at {}: {e}", full(&p)),
            }
        }
        "--save" | "--apply" => save(a),
        "--preset" => preset(a),
        "--location" => location(a, &cfg),
        "--profile" => prof(a, &cfg),
        "--pin" | "--unpin" | "--pin-rpm" | "--learning" => control(a, &cfg),
        "--simulate" => simulate(a),
        "--task" => task(a, &cfg),
        "--startup" => startup(a),
        "--update" => match pos(a, 1).unwrap_or("check") {
            "check" => match sys::check_update() {
                Ok(r) => {
                    println!("update current={} latest={} newer={} asset={} install=none", sys::VERSION, sys::ver_text(r.ver), Some(r.ver) > sys::ver(sys::VERSION), r.url.rsplit('/').next().filter(|n| !n.is_empty()).unwrap_or("none"));
                    0
                }
                Err(e) => {
                    println!("update check failed: {e}");
                    1
                }
            },
            v @ ("now" | "back") => match crate::update::run::ask_for(if v == "now" { "now" } else { "back" }) {
                Ok(_) => {
                    let s = crate::update::State::read(&crate::update::folder());
                    println!("update {} version={} previous={} {}", s.result, s.version, if s.previous.is_empty() { "none" } else { &s.previous }, s.text);
                    ["failed", "undone"].contains(&s.result.as_str()) as i32
                }
                Err(e) => {
                    println!("{e}");
                    1
                }
            },
            "auto" => {
                let want = pos(a, 2);
                let c = match want {
                    Some(v @ ("on" | "off")) => state::Control::change(&cfg, |c| c.auto_update = v == "on"),
                    None => Ok(state::Control::read(&cfg)),
                    _ => fail!(Some(2), "usage: --update auto [on|off]"),
                };
                match c {
                    Ok(c) => {
                        println!("update auto={}", if c.auto_update { "on" } else { "off" });
                        0
                    }
                    Err(e) => fail!(Some(1), "not saved: {e}"),
                }
            }
            _ => fail!(Some(2), "usage: --update check|now|back|auto [on|off]"),
        },
        "--driver" => driver(a),
        "--plugin" => super::plugin::run(a),
        "--render" | "--smoke" => super::gui::cli(a, &cfg),
        _ => return None,
    })
}

fn show(p: &Path) -> i32 {
    let t = match files::read(p) {
        Ok(t) => t,
        Err(_) => fail!(1, "no config at {} (run the app or fan-curve.exe once to write the defaults)", full(p)),
    };
    println!("config {}", full(p));
    println!("{}", t.trim());
    let l = Log::read(p);
    println!("backend {}{}", if l.backend.is_empty() { "unknown" } else { &l.backend }, if l.backend_why.is_empty() { String::new() } else { format!(" ({})", l.backend_why) });
    0
}
fn validate(p: &Path) -> i32 {
    if !p.exists() {
        fail!(1, "no config at {}", full(p));
    }
    let e = match store::load(p) {
        Ok(c) => store::validate(&c),
        Err(e) => vec![e],
    };
    for x in &e {
        println!("invalid: {x}");
    }
    if e.is_empty() {
        println!("valid {}", full(p));
    }
    !e.is_empty() as i32
}
fn tail(p: &Path) -> i32 {
    let l = Log::read(p);
    if l.time.is_empty() {
        println!("reading none");
    } else {
        // a Razer laptop through razer-cli: the speed set, nobody read it
        let set = if l.rpm_set && l.backend == "razer" { " rpm-is=set" } else { "" };
        // the fan did not take the speed: who has it
        let set = if l.has.is_empty() { set.to_string() } else { format!(" has={}", l.has) };
        println!("reading cpu={} gpu={} avg={} rpm={} time={}{}{set}", l.cpu, l.gpu, l.avg, l.rpm, l.time, if l.state.is_empty() { String::new() } else { format!(" state={}", l.state) });
    }
    println!("source now={} at={} was={} pref={} hwinfo={} stopped={}", l.source, l.source_at, l.source_was, l.pref, l.hwinfo, l.stopped);
    println!("last {}", state::clean_line(&l.last));
    println!("watchlog {}", l.watch_path.file_name().unwrap_or_default().to_string_lossy());
    for w in &l.watch {
        println!("watch {w}");
    }
    0
}
fn headers(a: &[String], cfg: &Path) -> i32 {
    let v = pos(a, 1).unwrap_or("show");
    let c = store::load(cfg);
    match (v, c) {
        ("validate", Err(e)) => {
            println!("invalid: not plain JSON (no comments, no trailing commas): {e}\nheaders 0, errors 1");
            1
        }
        ("validate", Ok(c)) => {
            let e = header_errors(c.get("headers"));
            for x in &e {
                println!("invalid: {x}");
            }
            println!("headers {}, errors {}", c.get("headers").items().len(), e.len());
            !e.is_empty() as i32
        }
        ("show", Err(e)) => fail!(2, "cannot read {}: {e}", cfg.display()),
        ("show", Ok(c)) => {
            let hs: Vec<J> = c.get("headers").items().into_iter().cloned().collect();
            println!("{}", obj! { "config" => full(cfg), "status" => state::read_json(&cfg.with_file_name("fan-status.json")), "headers" => hs }.pretty());
            0
        }
        _ => fail!(2, "--headers show|validate"),
    }
}
fn save(a: &[String]) -> i32 {
    let Some(cfg) = pos(a, 1).map(PathBuf::from) else { fail!(2, "usage: --save <fan-curve.json> path=value ...") };
    let c = match store::load(&cfg) {
        Ok(c) => c,
        Err(e) => fail!(1, "error: {e}"),
    };
    let mut ed = vec![];
    let mut test = c.clone();
    for kv in &a[2..] {
        let Some((k, v)) = kv.split_once('=').filter(|x| !x.0.is_empty()) else { fail!(2, "bad edit {kv}") };
        let k = k.strip_prefix("$.").unwrap_or(k);
        let val: J = match k {
            "curve" => match store::parse_curve(v) {
                Some(c) => curve_json(&c),
                None => fail!(2, "bad curve {v} (want temp:rpm,temp:rpm,...)"),
            },
            "cpuSource" => {
                if !["throttlestop", "lhm", "hwinfo"].contains(&v) {
                    println!("invalid\n  $.cpuSource: {v} is not one of throttlestop, lhm, hwinfo");
                    return 3;
                }
                v.into()
            }
            _ if store::SWITCHES.iter().any(|s| s.0 == k) || k == "hwinfoEnabled" => match v.to_lowercase().as_str() {
                "true" => true.into(),
                "false" => false.into(),
                _ => fail!(2, "bad edit {kv} (want true or false)"),
            },
            _ => match v.parse::<f64>() {
                Ok(n) if n.is_finite() => n.into(),
                _ => fail!(2, "bad edit {kv}"),
            },
        };
        // the command line edits only keys the file has
        if store::at(&c, k).is_null() {
            println!("invalid\n  unknown setting $.{k}");
            return 3;
        }
        ed.push(edit(k, val.clone()));
        if let Some((p, q)) = k.split_once('.') {
            let mut o = test.get(p).clone();
            o.set(q, val);
            test.set(p, o);
        } else {
            test.set(k, val);
        }
    }
    let was = store::validate(&c);
    let e: Vec<String> = store::validate(&test).into_iter().filter(|x| !was.contains(x)).collect();
    if !e.is_empty() {
        println!("invalid");
        for x in e {
            println!("  {x}");
        }
        return 3;
    }
    let changed: Vec<String> = ed.iter().filter(|x| !store::same(store::at(&c, &x.0.join(".")), &x.1)).map(|x| format!("$.{}", x.0.join("."))).collect();
    print_save(store::save(&cfg, &ed), &changed)
}
fn print_save(r: Result<bool, String>, changed: &[String]) -> i32 {
    match r {
        Ok(true) => println!("saved {}", changed.join(",")),
        Ok(false) => println!("unchanged"),
        Err(e) => {
            println!("invalid\n  {e}");
            return 3;
        }
    }
    0
}
fn preset(a: &[String]) -> i32 {
    let (Some(verb), Some(cfg)) = (pos(a, 1), pos(a, 2).map(PathBuf::from)) else { fail!(2, "usage: --preset list|save|load|delete|apply <fan-curve.json> [name] [curve=temp:rpm,...]") };
    let name = pos(a, 3).unwrap_or("").trim().to_string();
    if verb != "list" && name.is_empty() {
        fail!(2, "--preset {verb} needs a name");
    }
    match verb {
        "list" => {
            let v = store::presets(&cfg);
            for (n, c) in &v {
                println!("preset {n} {}", store::curve_text(c));
            }
            println!("presets {} {}", v.len(), cfg.with_file_name("presets.json").display());
            0
        }
        "save" => {
            let c = store::load(&cfg).unwrap_or_default();
            let mut curve = store::curve_of(&c);
            if let Some(x) = a.iter().find_map(|x| x.strip_prefix("curve=")) {
                match store::parse_curve(x) {
                    Some(v) => curve = v,
                    None => fail!(2, "bad curve={x}"),
                }
            }
            let n = |k: &str, d: f64| c.get(k).num().unwrap_or(d);
            let e = store::save_preset(&cfg, &name, &curve, n("minRpm", 2000.0), n("maxRpm", 5000.0));
            if !e.is_empty() {
                println!("invalid");
                for x in e {
                    println!("  {x}");
                }
                return 3;
            }
            println!("saved preset {name} {}", store::curve_text(&curve));
            0
        }
        "load" => match store::presets(&cfg).into_iter().find(|p| p.0.eq_ignore_ascii_case(&name)) {
            Some(p) => {
                let c = store::load(&cfg).unwrap_or_default();
                let n = |k: &str, d: f64| c.get(k).num().unwrap_or(d);
                let e = store::curve_errors(&p.1, n("minRpm", 2000.0), n("maxRpm", 5000.0));
                if !e.is_empty() {
                    println!("invalid");
                    for x in e {
                        println!("  {}", x.1);
                    }
                    return 3;
                }
                print_save(store::save(&cfg, &[edit("curve", curve_json(&p.1))]), &["$.curve".into()])
            }
            None => {
                println!("no preset {name}");
                4
            }
        },
        "delete" => {
            if store::delete_preset(&cfg, &name) {
                println!("deleted preset {name}");
                return 0;
            }
            println!("no preset {name}");
            4
        }
        "apply" => {
            if !name.eq_ignore_ascii_case(store::WORK) {
                fail!(1, "no built-in preset {name} (built-in: {})", store::WORK);
            }
            match store::load(&cfg).and_then(|_| store::save(&cfg, &store::work_edits())) {
                Ok(b) => println!("preset {} {}", store::WORK, if b { "saved" } else { "unchanged" }),
                Err(e) => fail!(1, "apply failed: {e}"),
            }
            0
        }
        _ => fail!(2, "usage: --preset list|save|load|delete|apply <fan-curve.json> [name] [curve=temp:rpm,...]"),
    }
}
fn location(a: &[String], cfg: &Path) -> i32 {
    let c = match store::load(cfg) {
        Ok(c) => c,
        Err(e) => fail!(1, "location failed: {e}"),
    };
    let show = |note: &str| {
        let c = store::load(cfg).unwrap_or_default();
        let (l, m) = (sys::Place::of(c.get("location")), sys::Place::of(c.get("manualLocation")));
        let m = m.or(l.clone());
        let mode = if c.get("locationMode").text().eq_ignore_ascii_case("manual") { "manual" } else { "auto" };
        let own = l.as_ref().map(|p| (p.lat, p.lon)) != m.as_ref().map(|p| (p.lat, p.lon));
        let (n, x, y) = l.map(|p| (p.name, p.lat, p.lon)).unwrap_or_default();
        println!("location mode={mode} source={} name=\"{n}\" lat={} lon={} manual=\"{}\" ambient={}{}", if mode == "auto" && own { "auto" } else { "manual" }, net::g(x), net::g(y), m.map(|p| p.name).unwrap_or_default(), if state::amb_on(&c) { "on" } else { "off" }, if note.is_empty() { String::new() } else { format!(" note=\"{note}\"") });
        0
    };
    let put = |p: &sys::Place, mode: &str, note: &str| {
        let mut e = vec![edit("locationMode", mode), edit("location", p.json())];
        if mode == "manual" {
            e.push(edit("manualLocation", p.json()));
        }
        match store::save(cfg, &e) {
            Ok(_) => show(note),
            Err(e) => fail!(1, "location failed: {e}"),
        }
    };
    let find = |q: &str| sys::search_city(q).map_err(|e| eprintln!("network: {e}"));
    match pos(a, 1).unwrap_or("show") {
        "show" => show(""),
        "detect" => match sys::resolve_auto(&c) {
            (Some(p), w) => put(&p, "auto", &w),
            (None, w) => fail!(1, "location failed: {w}"),
        },
        "search" => {
            let Ok(r) = find(pos(a, 2).unwrap_or("")) else { return 3 };
            for (i, p) in r.iter().enumerate() {
                println!("{} {}", i + 1, p.text());
            }
            println!("results={}", r.len());
            r.is_empty() as i32
        }
        "manual" => {
            if let (Some(x), Some(y)) = (arg(a, "--lat"), arg(a, "--lon")) {
                let (x, y) = (x.parse::<f64>().unwrap_or(f64::NAN), y.parse::<f64>().unwrap_or(f64::NAN));
                return match sys::Place::of(&obj! { "name" => arg(a, "--name").unwrap_or("custom"), "latitude" => x, "longitude" => y }) {
                    Some(p) => put(&p, "manual", ""),
                    None => fail!(1, "location failed: latitude -90 to 90, longitude -180 to 180"),
                };
            }
            let q = pos(a, 2).unwrap_or("");
            let Ok(r) = find(q) else { return 3 };
            let n = arg(a, "--pick").and_then(|x| x.parse::<usize>().ok()).unwrap_or(1);
            match r.get(n.wrapping_sub(1)) {
                Some(p) => put(p, "manual", ""),
                None => fail!(1, "no result {n} for {q}"),
            }
        }
        _ => fail!(2, "usage: --location show|detect|search <query>|manual <query> [--pick n] [--lat x --lon y --name n] [--config <json>]"),
    }
}
fn done(cfg: &Path, f: impl FnOnce(&mut Control), msg: &str) -> i32 {
    match Control::change(cfg, f) {
        Ok(_) => {
            println!("{msg}");
            0
        }
        Err(e) => fail!(1, "could not write {}: {e}", cfg.with_file_name("fan-control.json").display()),
    }
}
fn prof(a: &[String], cfg: &Path) -> i32 {
    let s = Profiles::load(cfg);
    let c = Control::read(cfg);
    let st = Auto::read(cfg);
    let verb = pos(a, 1).unwrap_or("show");
    match verb.to_lowercase().as_str() {
        "list" => {
            if a.iter().any(|x| x == "--json") {
                let j = files::read(cfg).and_then(|t| J::parse(&t)).unwrap_or_default();
                let l = profile::list_json(&profile::read_cfg(&j, &mut |_| {}));
                println!("{}", obj! { "defaultProfile" => l.get("defaultProfile").clone(), "learning" => l.get("learning").clone(), "hardCeilingC" => l.get("hardCeilingC").clone(), "gpuCeilingC" => l.get("gpuCeilingC").clone(), "profiles" => l.get("profiles").clone() }.pretty());
                return 0;
            }
            for e in &s.list {
                let k = if e.edited { "built-in, edited" } else if e.built_in { "built-in" } else { "custom" };
                let pin = c.pin.as_ref().is_some_and(|p| p.eq_ignore_ascii_case(&e.name));
                println!("profile {} {k}{}{}", e.name, if e.name == s.default { ", default" } else { "" }, if pin { ", pinned" } else { "" });
            }
            println!("profiles {}; auto {}", s.list.len(), if s.auto_on { "on" } else { "off" });
            0
        }
        "show" => {
            let on = |b: bool| if b { "on" } else { "off" };
            let why = if st.fresh { st.j.get("profileWhy").text() } else { format!("no report from the fan task in the last 90 s: {}", if c.pin.is_some() { "pinned" } else { "the default" }) };
            println!("active {} ({why})", st.active(&s, &c));
            println!("pin {}; auto {}; default {}", c.pin.as_deref().unwrap_or("none"), on(s.auto_on), s.default);
            println!("ceiling {} (CPU {} C, GPU {} C)", st.ceiling().map(|w| format!("on: {w}")).unwrap_or("off".into()), net::h1(s.ceil_c), net::h1(s.gpu_ceil_c));
            for w in st.lost() {
                println!("lost {w}");
            }
            let lw = st.j.get("learning").get("why").text();
            println!("learning {}{}", on(c.learning && s.learning), if st.fresh && !lw.is_empty() { format!(" ({lw})") } else { String::new() });
            for p in &c.pins {
                println!("fan pin {} {}%", p.0, p.1);
            }
            if let Some(r) = c.pin_rpm {
                println!("fan pin laptop {r} rpm");
            }
            for f in st.j.get("fans").items().iter().filter(|_| st.fresh) {
                let t = f.get("trimPct").num().map(|t| net::h1(t) + "%").or(f.get("trimRpm").num().map(|t| net::h1(t) + " rpm")).unwrap_or("0".into());
                let w = f.get("learnWhy").text();
                println!("fan {} trim {t}{}", f.get("name").text(), if w.is_empty() { String::new() } else { format!(": {w}") });
            }
            0
        }
        "auto" => done(cfg, |c| c.pin = None, &format!("profile auto ({})", if s.auto_on { format!("auto switching picks the profile, else {}", s.default) } else { format!("auto switching is off in the config: {} runs", s.default) })),
        "next" => {
            let n = s.next(&st.active(&s, &c));
            done(cfg, |c| c.pin = Some(n.clone()), &format!("profile {n} pinned"))
        }
        "save" => {
            let (Some(n), Some(b)) = (pos(a, 2), pos(a, 3)) else { fail!(2, "usage: --profile save <name> <profile JSON, e.g. {{\"cpuTargetC\":80,\"case\":{{\"maxPct\":60}}}}>") };
            let j = store::strict(b);
            let e: Vec<String> = match (store::name_errors(n, &s, false), &j) {
                (Some(e), _) => vec![e],
                (_, Err(e)) => vec![format!("not JSON: {e}")],
                (_, Ok(j)) => store::profile_errors(j),
            };
            if !e.is_empty() {
                for x in e {
                    println!("invalid: {x}");
                }
                return 3;
            }
            let n = s.find(n).map(|e| e.name.clone()).unwrap_or(n.trim().into());
            match store::save_profile(cfg, &n, j.unwrap()) {
                Ok(_) => println!("saved profile {n}"),
                Err(e) => fail!(1, "not saved: {e}"),
            }
            0
        }
        "delete" => {
            let n = pos(a, 2).unwrap_or("");
            let Some(e) = s.find(n) else { fail!(4, "no profile {n}") };
            if e.built_in && !e.edited {
                fail!(4, "{} is built in and has no edits to remove", e.name);
            }
            if let Err(x) = store::remove_profile(cfg, &e.name) {
                fail!(1, "not removed: {x}");
            }
            if !e.built_in && c.pin.as_ref().is_some_and(|p| p.eq_ignore_ascii_case(&e.name)) {
                let _ = Control::change(cfg, |c| c.pin = None);
            }
            println!("{}", if e.built_in { format!("profile {} back to the built-in values", e.name) } else { format!("deleted profile {}", e.name) });
            0
        }
        _ => match s.find(verb) {
            Some(e) => done(cfg, |c| c.pin = Some(e.name.clone()), &format!("profile {} pinned", e.name)),
            None => fail!(4, "no profile {verb} ({})", s.list.iter().map(|e| e.name.as_str()).collect::<Vec<_>>().join(", ")),
        },
    }
}
fn control(a: &[String], cfg: &Path) -> i32 {
    let v1 = pos(a, 1);
    match a[0].as_str() {
        "--pin" => {
            let (Some(f), Some(p)) = (v1, pos(a, 2).and_then(|v| v.trim_end_matches('%').parse::<f64>().ok())) else { fail!(2, "usage: --pin <fan> <pct 20 to 100>") };
            if !(20.0..=100.0).contains(&p) {
                fail!(2, "a fan pin is 20 to 100% (a fan is never stopped this way)");
            }
            let names = state::fan_names(cfg);
            let Some(h) = names.iter().find(|n| n.eq_ignore_ascii_case(f)) else {
                fail!(4, "no fan {f}{}", if names.is_empty() { " (the config has no fan headers; the laptop fan takes --pin-rpm)".into() } else { format!(" ({})", names.join(", ")) })
            };
            let p = net::rint(p) as i32;
            done(cfg, |c| { c.pins.retain(|x| !x.0.eq_ignore_ascii_case(h)); c.pins.push((h.clone(), p)) }, &format!("fan {h} pinned at {p}% (the hard ceiling still wins)"))
        }
        "--unpin" => {
            let Some(f) = v1 else { fail!(2, "usage: --unpin <fan>|all") };
            if f.eq_ignore_ascii_case("all") {
                return done(cfg, |c| { c.pins.clear(); c.pin_rpm = None }, "every fan pin removed");
            }
            if !Control::read(cfg).pins.iter().any(|x| x.0.eq_ignore_ascii_case(f)) {
                fail!(4, "fan {f} is not pinned");
            }
            done(cfg, |c| c.pins.retain(|x| !x.0.eq_ignore_ascii_case(f)), &format!("fan {f} back on its curve"))
        }
        "--pin-rpm" => match v1 {
            Some(v) if v.eq_ignore_ascii_case("off") => done(cfg, |c| c.pin_rpm = None, "laptop fan back on its curve"),
            v => match v.and_then(|v| v.parse::<f64>().ok()).filter(|r| (500.0..=10000.0).contains(r)) {
                Some(r) => done(cfg, |c| c.pin_rpm = Some(net::rint(r) as i32), &format!("laptop fan pinned at {} rpm (the hard ceiling still wins)", net::rint(r))),
                None => fail!(2, "usage: --pin-rpm <500 to 10000>|off"),
            },
        },
        _ => match v1.unwrap_or("").to_lowercase().as_str() {
            "on" => done(cfg, |c| c.learning = true, "learning on"),
            "off" => done(cfg, |c| c.learning = false, "learning off (the learned trims are kept, set aside)"),
            "reset" => {
                let t = win::now().iso();
                done(cfg, |c| c.reset_at = t.clone(), &format!("learning reset requested at {t}"))
            }
            _ => fail!(2, "usage: --learning on|off|reset"),
        },
    }
}
fn simulate(a: &[String]) -> i32 {
    let (Some(p), Some(t)) = (pos(a, 1).map(PathBuf::from), a.get(2)) else { fail!(2, "usage: --simulate <fan-curve.json> <temps, e.g. 60,70,80 or 80:72,82:74> [--ambient <C>]") };
    if !p.exists() {
        fail!(1, "no config at {}", full(&p));
    }
    let Some(prog) = sys::control_program(&p) else { fail!(1, "fan-curve.exe not found next to the app or the config") };
    let d = std::env::temp_dir().join(format!("fancurve-sim-{}-{}", std::process::id(), win::awake_ms()));
    let copy = d.join("fan-curve.json");
    if let Err(e) = std::fs::create_dir_all(&d).and_then(|_| std::fs::copy(&p, &copy)) {
        fail!(1, "{e}");
    }
    let mut x: Vec<String> = ["-Config", &copy.to_string_lossy(), "-SimTemps", t].iter().map(|s| s.to_string()).collect();
    if let Some(m) = arg(a, "--ambient") {
        x.extend(["-SimAmbientC".to_string(), m.to_string()]);
    }
    let r = win::run(&prog.to_string_lossy(), &x, 30 * 60000);
    let _ = std::fs::remove_dir_all(&d);
    match r {
        Ok(Some(o)) => {
            print!("{}", o.out);
            eprint!("{}", o.err);
            o.code
        }
        Ok(None) => fail!(1, "the simulation did not finish in 30 minutes and was ended"),
        Err(e) => fail!(1, "{e}"),
    }
}
fn task(a: &[String], cfg: &Path) -> i32 {
    let t = match pos(a, 1).unwrap_or("state") {
        // the helper of a restart (sys::restart): it says how it went, when somebody still listens
        v @ ("finish-restart" | "finish-restart-running") => {
            use std::io::Write;
            let t = sys::finish_restart(v == "finish-restart");
            let _ = writeln!(std::io::stdout(), "{}\t{}", t.state, t.detail);
            return 0;
        }
        "restore-auto" => {
            return match sys::restore_auto(cfg) {
                Ok(_) => {
                    println!("restored auto");
                    0
                }
                Err(e) => {
                    println!("restore failed: {e}");
                    4
                }
            }
        }
        "state" => sys::query(),
        // the admin's side of a first "on" (sys::turn_on)
        "create" => return sys::create_task(pos(a, 2).unwrap_or("")),
        "start" => sys::turn_on(),
        "stop" => sys::stop(),
        "restart" => sys::restart(),
        _ => fail!(2, "usage: --task state|start|stop|restart|restore-auto"),
    };
    println!("{}{}", t.state, if t.detail.is_empty() { String::new() } else { format!(" {}", t.detail) });
    match t.state.as_str() {
        "NotFound" => 5,
        "Error" | "Unknown" => 4,
        // asked to run, and it does not: the reason stands in the line
        "Ready" | "Disabled" if ["start", "restart"].contains(&pos(a, 1).unwrap_or("")) => 4,
        _ => 0,
    }
}
/// the Run key, or the tests' own one (--run-key); Err = a key that is not allowed
pub fn run_key(a: &[String]) -> Result<Startup, i32> {
    let k = a.iter().find_map(|x| x.strip_prefix("--run-key=")).or(arg(a, "--run-key"));
    if k.is_none() && !a.iter().any(|x| x == "--run-key") {
        return Ok(Startup::new());
    }
    k.and_then(Startup::test_key).ok_or_else(|| {
        eprintln!(r"--run-key must name a key under HKCU\Software\FanCurveAppTest");
        2
    })
}
fn startup(a: &[String]) -> i32 {
    let s = match run_key(a) {
        Ok(s) => s,
        Err(c) => return c,
    };
    let exe = arg(a, "--exe").map(String::from).unwrap_or_else(|| std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default());
    let r = match pos(a, 1).unwrap_or("state") {
        "state" => Ok(()),
        "on" => s.set(true, &exe),
        "off" => s.set(false, &exe),
        _ => fail!(2, "usage: --startup state|on|off [--exe <path>] [--run-key <key>]"),
    };
    if let Err(e) = r {
        fail!(1, "startup failed: {e}");
    }
    let v = s.get();
    println!("startup {} key=HKCU\\{}{}", if v.is_some() { "on" } else { "off" }, s.key, v.map(|v| format!(" value={v}")).unwrap_or_default());
    0
}
fn driver(a: &[String]) -> i32 {
    match pos(a, 1).unwrap_or("check") {
        "check" => {
            let l = sys::latest_driver();
            let (v, new) = (sys::driver_version(), l.as_ref().ok().map(|r| r.ver));
            let kind = match (sys::driver_installed(), v, new) {
                (false, ..) => "missing",
                (_, Some(v), Some(n)) if v < n => "older",
                (_, Some(_), Some(_)) => "current",
                _ => "unknown",
            };
            let (text, on) = sys::driver_button(new);
            let here = if kind == "missing" { "no".into() } else { v.map(sys::ver_text).unwrap_or("yes".into()) };
            println!("driver installed={here} latest={} state={kind} button={}", new.map(sys::ver_text).unwrap_or("none".into()), if on { &text } else { "none" });
            println!("note {text}{}", l.err().map(|e| format!(" (latest version not known: {e})")).unwrap_or_default());
            0
        }
        "verify" => {
            let Some(p) = pos(a, 2) else { fail!(2, "usage: --driver verify <file>") };
            let s = sys::signer(Path::new(p));
            let good = sys::verify_driver(Path::new(p)).is_ok();
            println!("signature {}", match &s {
                _ if good => "Valid",
                _ if !Path::new(p).is_file() => "NotFound",
                Ok(_) => "WrongSigner",
                Err(e) if e.contains("800B0100") || e.contains("800B0003") || e.contains("800B0001") => "NotSigned",
                Err(e) if e.contains("80096010") => "HashMismatch",
                Err(_) => "NotTrusted",
            });
            println!("signer {}", s.ok().filter(|s| !s.is_empty()).unwrap_or("none".into()));
            !good as i32
        }
        "fetch" => match sys::fetch_driver() {
            Ok(s) => {
                println!("ready {} (signature Valid, signer namazso; held; not run: the app runs it only on a click)", s.file.display());
                let d = s.file.parent().map(PathBuf::from).unwrap_or_default();
                drop(s);
                println!("removed {}{}", d.display(), if d.exists() { " (still there)" } else { "" });
                d.exists() as i32
            }
            Err(e) => {
                println!("refused: {e}; nothing was run");
                1
            }
        },
        _ => fail!(2, "usage: --driver check|verify <file>|fetch"),
    }
}
