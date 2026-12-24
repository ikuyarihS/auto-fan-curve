//! FanCurveApp.exe: the tray icon, the window and the headless commands. No console window of its own; started from one,
//! it writes there.
#![windows_subsystem = "windows"]

fn main() {
    afc::win::quiet_crashes();
    afc::win::use_parent_console();
    std::process::exit(afc::app::main());
}
