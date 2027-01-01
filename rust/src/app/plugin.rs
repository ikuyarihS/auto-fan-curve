//! --plugin: the fan app as a Paceline plugin (rust/paceline/auto-fan-curve.json). A small process Paceline starts next to
//! itself: every 5 s it publishes what the fan task wrote (temps, fan speeds, profile, warnings, who sets the fan) on
//! Paceline's bus at 127.0.0.1. It changes nothing, and it ends the moment Paceline does. The fan task runs as before,
//! with or without it.

use super::state::{Auto, Control, Log, Status};
use super::sys::{self, Startup};
use crate::json::J;
use crate::{net, obj, win};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const NAME: &str = "fan-curve";
const EVERY_MS: u32 = 5000;

/// seconds since a file was written
fn age(p: &Path) -> f64 {
    std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).map(|e| e.as_secs_f64()).unwrap_or(f64::MAX)
}
/// what this program publishes, in the shapes Paceline's own reader of the fan app uses
pub fn signals(cfg: &Path) -> J {
    let st = Status::read(cfg).filter(|_| age(&cfg.with_file_name("fan-status.json")) < 120.0);
    let auto = Auto::read(cfg);
    let log = Log::read(cfg);
    let log_file = cfg.with_file_name("fan-curve.log");
    // a steady fan writes no line in the log for minutes: the fan task's own file is as good a sign of life
    let log_fresh = age(&log_file) < 120.0 || auto.fresh;
    let now = crate::app::state::now(&auto, &log);
    let r1 = |v: f64| net::rd(v, 1);
    let temp = |k: &str, l: Option<f64>| match &st {
        Some(s) => s.j.get("temps").items().iter().find(|t| t.get("key").text() == k).and_then(|t| t.get("value").num()),
        None => l.filter(|_| log_fresh),
    };
    let speeds = st.as_ref().map(|s| s.j.get("headers").items().iter().filter(|h| h.get("role").text() != "empty").filter_map(|h| Some((h.get("name").text(), net::rint(h.get("rpm").num()?).into()))).collect()).unwrap_or_default();
    // a Razer laptop's fan, only where its real speed is read
    let speeds: Vec<(String, J)> = match now[3] {
        Some(r) if st.is_none() && crate::app::state::reported(&auto, &log) && auto.j.get("now").get("measured").bool() == Some(true) => vec![("Laptop fan".into(), net::rint(r).into())],
        _ => speeds,
    };
    let razer = auto.fresh && auto.j.get("fans").items().first().is_some_and(|f| f.get("mode").text() == "razer");
    let health = st.as_ref().map(|s| s.j.get("health")).unwrap_or(auto.j.get("health"));
    let warnings: Vec<J> = health.items().iter().filter(|h| h.is_obj() && (st.is_some() || auto.fresh)).map(|h| obj! { "level" => "warn", "message" => h.get("message").text() }).chain(auto.lost().into_iter().map(|t| obj! { "level" => "warn", "message" => t })).collect();
    let control = match (Control::read(cfg).pin_rpm, now[3]) {
        _ if !log_file.exists() && st.is_none() => J::Null,
        // driven, but the fan did not take the speed: who has it is not this app
        _ if st.is_none() && log_fresh && !crate::app::state::has(&auto, &log).is_empty() => obj! { "by" => "firmware" },
        (Some(r), _) if log_fresh || st.is_some() => obj! { "by" => "app", "rpm" => r, "pinned" => true },
        (_, Some(r)) if log_fresh && log.state.is_empty() => obj! { "by" => "app", "rpm" => net::rint(r) },
        _ if st.as_ref().is_some_and(|s| s.j.get("headers").items().iter().any(|h| h.get("mode").text() == "software")) => obj! { "by" => "app" },
        // driven, but its speed cannot be read now
        _ if razer && log.state.is_empty() => obj! { "by" => "app" },
        _ => obj! { "by" => "firmware" },
    };
    let profile = if auto.fresh { auto.j.get("profile").clone() } else { J::Null };
    obj! {
        "temps.cpu" => temp("cpu", now[0]).map(r1), "temps.gpu" => temp("gpu", now[1]).map(r1), "fans.speeds" => J::Obj(speeds), "fans.profile" => profile,
        "fans.warnings" => warnings, "fans.app_running" => st.is_some() || (log_fresh && log.state != "exit"), "fans.control" => control
    }
}
fn publish(port: u32, body: &str) -> std::io::Result<()> {
    let mut s = std::net::TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], port as u16)), Duration::from_millis(300))?;
    s.set_read_timeout(Some(Duration::from_secs(1)))?;
    s.set_write_timeout(Some(Duration::from_secs(1)))?;
    write!(s, "POST /publish HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Paceline: 1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())?;
    let _ = s.read(&mut [0u8; 512])?;
    Ok(())
}
/// the config: --config, PACELINE_FANS_DIR, the folder the Start with Windows entry names, else next to this program
fn config(a: &[String]) -> PathBuf {
    if let Some(c) = super::cli::arg(a, "--config") {
        return c.into();
    }
    if let Some(d) = std::env::var_os("PACELINE_FANS_DIR") {
        return Path::new(&d).join("fan-curve.json");
    }
    let run = Startup::new().get().and_then(|v| Some(Path::new(v.trim().strip_prefix('"')?.split('"').next()?).parent()?.join("fan-curve.json")));
    run.filter(|p| p.exists()).unwrap_or_else(sys::find_config)
}
pub fn run(a: &[String]) -> i32 {
    let num = |n: &str| std::env::var(n).ok().and_then(|v| v.trim().parse::<u32>().ok());
    let (Some(port), Some(hub)) = (num("PACELINE_BUS_PORT").filter(|p| (1024..=65535).contains(p)), num("PACELINE_HUB_PID")) else {
        eprintln!("--plugin is started by Paceline (it sets PACELINE_BUS_PORT and PACELINE_HUB_PID)");
        return 2;
    };
    // held for good, so a new process with the same number is never taken for Paceline
    let Some(hub) = win::Proc::open(hub) else { return 0 };
    let cfg = config(a);
    let mut was = (win::awake_ms(), win::self_usage().0);
    loop {
        let (now, (cpu, ram)) = (win::awake_ms(), win::self_usage());
        let pct = if now > was.0 { (cpu - was.1) as f64 / 10_000.0 / (now - was.0) as f64 / std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1) as f64 * 100.0 } else { 0.0 };
        was = (now, cpu);
        let body = obj! { "plugin" => NAME, "pid" => std::process::id() as f64, "signals" => signals(&cfg), "cost" => obj! { "cpu_pct" => net::rd(pct, 2), "ram_mb" => net::rd(ram as f64 / 1048576.0, 1) } };
        // a bus that is down or silent costs one short try
        let _ = publish(port, &body.compact());
        if hub.gone(EVERY_MS) {
            return 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dir(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("fancurve-plugin-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    #[test]
    fn a_desktop_and_a_laptop_and_nothing() {
        let d = dir("a");
        let c = d.join("fan-curve.json");
        let s = signals(&c);
        assert!(s.get("temps.cpu").is_null() && s.get("fans.control").is_null() && s.get("fans.app_running").bool() == Some(false));
        let t = win::now();
        crate::files::write_atomic(&d.join("fan-status.json"), &format!(r#"{{"at":"{}","headers":[{{"name":"A","role":"case","rpm":900.4,"mode":"software"}},{{"name":"B","role":"empty","rpm":0}}],"temps":[{{"key":"cpu","value":66.66}}],"health":[{{"message":"dust","since":"x"}}]}}"#, t.iso())).unwrap();
        let s = signals(&c);
        assert_eq!(s.get("temps.cpu").num(), Some(66.7));
        assert_eq!(s.get("fans.speeds").compact(), r#"{"A":900}"#);
        assert_eq!(s.get("fans.control").get("by").text(), "app");
        assert_eq!(s.get("fans.warnings").arr()[0].get("message").text(), "dust");
        // a laptop has only the log; after its exit line the firmware runs the fan
        std::fs::remove_file(d.join("fan-status.json")).unwrap();
        let l = "2026-01-05 08:00:00 cpu=70 gpu=50 avg=70.0 -> 3500 rpm | curve=3500 final=3500 profile=Balanced\n";
        std::fs::write(d.join("fan-curve.log"), l).unwrap();
        let s = signals(&c);
        assert_eq!((s.get("temps.cpu").num(), s.get("fans.control").get("rpm").num()), (Some(70.0), Some(3500.0)));
        // a steady fan: the log's line is old, the fan task's file has the reading of now
        let auto = d.join("fan-auto.json");
        std::fs::write(&auto, format!(r#"{{"at":"{}","now":{{"cpu":51.2,"gpu":48,"avg":50.1,"rpm":2200}}}}"#, win::now().iso())).unwrap();
        let s = signals(&c);
        assert_eq!((s.get("temps.cpu").num(), s.get("fans.control").get("rpm").num()), (Some(51.2), Some(2200.0)));
        std::fs::write(&auto, r#"{"at":"2026-01-05T08:00:00","now":{"cpu":51.2,"gpu":48,"avg":50.1,"rpm":2200}}"#).unwrap();
        assert_eq!(signals(&c).get("temps.cpu").num(), Some(70.0), "a file that is no longer written does not count");
        std::fs::write(&auto, format!(r#"{{"at":"{}","now":{{"cpu":51.2,"rpm":2200}}}}"#, win::now().iso())).unwrap();
        std::fs::write(d.join("fan-curve.log"), format!("{l}2026-01-05 08:00:03 exit: fan back to auto (razer)\n")).unwrap();
        let s = signals(&c);
        assert_eq!((s.get("fans.control").get("by").text().as_str(), s.get("fans.app_running").bool()), ("firmware", Some(false)));
        let _ = std::fs::remove_dir_all(&d);
    }
    #[test]
    fn a_razer_laptop_sends_the_real_speed_only() {
        let d = dir("razer");
        let c = d.join("fan-curve.json");
        std::fs::write(d.join("fan-curve.log"), "2026-01-05 08:00:00 fan backend: razer (direct, x)\n2026-01-05 08:00:00 cpu=70 gpu=50 avg=70.0 -> 3500 rpm fan=3400 | curve=3500\n").unwrap();
        let say = |now: &str| {
            std::fs::write(d.join("fan-auto.json"), format!(r#"{{"at":"{}","fans":[{{"name":"fan","mode":"razer","setRpm":3500}}],"now":{{"cpu":70,{now}}}}}"#, win::now().iso())).unwrap();
            let s = signals(&c);
            (s.get("fans.speeds").compact(), s.get("fans.control").compact())
        };
        assert_eq!(say(r#""rpm":3400,"measured":true"#), (r#"{"Laptop fan":3400}"#.into(), r#"{"by":"app","rpm":3400}"#.into()));
        // not read: nothing is made up, and the app still has the fan
        assert_eq!(say(r#""rpm":null,"measured":true"#), ("{}".into(), r#"{"by":"app"}"#.into()));
        assert_eq!(say(r#""rpm":3500,"measured":false"#), ("{}".into(), r#"{"by":"app","rpm":3500}"#.into()));
        // the fan did not take the speed: its real one where it is read, and not by this app
        assert_eq!(say(r#""rpm":3200,"measured":true,"has":"laptop""#), (r#"{"Laptop fan":3200}"#.into(), r#"{"by":"firmware"}"#.into()));
        assert_eq!(say(r#""rpm":null,"measured":false,"has":"laptop""#), ("{}".into(), r#"{"by":"firmware"}"#.into()));
        let _ = std::fs::remove_dir_all(&d);
    }
}
