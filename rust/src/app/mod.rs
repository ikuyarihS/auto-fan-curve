//! FanCurveApp.exe: tray, window, headless commands.

pub mod cli;
pub mod glance;
pub mod gui;
mod looks;
pub mod picture;
pub mod plugin;
pub mod raster;
pub mod peak;
pub mod scene;
pub mod state;
pub mod store;
pub mod sys;
pub mod tone;
pub mod tray;
pub mod visible;

use std::path::PathBuf;

pub fn main() -> i32 {
    let a: Vec<String> = std::env::args().skip(1).collect();
    match a.first().map(|s| s.as_str()) {
        Some("--updater") => return crate::update::run::main(a.get(1).map_or("", |s| s.as_str())),
        Some("--version") => {
            println!("{}", crate::version_mark!("FanCurveApp.exe"));
            return 0;
        }
        _ => {}
    }
    if let Some(c) = cli::run(&a) {
        return c;
    }
    let first = a.first().map(|s| s.as_str()).unwrap_or("");
    let known = first.is_empty() || first == "--config" || first == "--window" || first.eq_ignore_ascii_case("--tray") || first == "--run-key" || first.starts_with("--run-key=");
    if !known {
        eprintln!("unknown option {first}: usage FanCurveApp.exe [--config <json>] [--tray] | <command> (--help lists them)");
        return 2;
    }
    let key = match cli::run_key(&a) {
        Ok(k) => k,
        Err(c) => return c,
    };
    let cfg = cli::arg(&a, "--config").map(PathBuf::from).unwrap_or_else(sys::find_config);
    let cfg = std::path::absolute(&cfg).unwrap_or(cfg);
    let about = a.iter().any(|x| x == "--about");
    if first == "--window" {
        return gui::run(cfg, key, about);
    }
    tray::run(cfg, !a.iter().any(|x| x.eq_ignore_ascii_case("--tray")), about, a.iter().any(|x| x == "--after-update"))
}
