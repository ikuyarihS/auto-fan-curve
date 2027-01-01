//! The tray: one small process with an icon, a menu, the hotkey and the health notifications. The window is a program of
//! its own, started on Open and ended with this one (also after a crash: it lives in a job object); while it is closed
//! no window process exists.

use super::state::{Auto, Control};
use super::store::Profiles;
use super::sys::{self, Task};
use crate::win;
use std::cell::RefCell;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const TRAY: u32 = WM_APP + 1;
const SHOW: u32 = WM_APP + 2;
const HOTKEY: i32 = 0x0AFC;
const TICK: usize = 1;
const OPEN: usize = 1;
const ON: usize = 2;
const OFF: usize = 3;
const LEARN: usize = 4;
const EXIT: usize = 5;
const AUTO: usize = 99;
const PROFILE: usize = 100;

pub fn event_name(cfg: &std::path::Path, what: &str) -> String {
    // a --config copy has a window and a signal of its own (tests, a second config)
    let t = std::env::var("FANCURVE_TEST_APP").unwrap_or_default();
    let _ = cfg;
    format!(r"Local\FanCurveApp{t}{what}")
}

struct Tray {
    cfg: PathBuf,
    hwnd: HWND,
    icon: HICON,
    /// polled on a thread of its own: Task Scheduler can take its time
    task: Arc<Mutex<Task>>,
    busy: Option<Receiver<Task>>,
    /// what runs now is an "on"
    turned_on: bool,
    note: String,
    window: Option<(Child, Option<win::Job>)>,
    window_hint: bool,
    window_fails: u32,
    window_at: u64,
    window_hung: u32,
    /// the next window opens on About (an update brought it back)
    about: bool,
    /// a version whose app did not start: not tried again
    dead: String,
    names: Vec<String>,
    tip: String,
    hotkey: bool,
    quit: bool,
    taskbar_msg: u32,
}
thread_local! { static ME: RefCell<Option<Tray>> = const { RefCell::new(None) }; }

fn put(dst: &mut [u16], s: &str) {
    let v: Vec<u16> = s.encode_utf16().take(dst.len() - 1).collect();
    dst[..v.len()].copy_from_slice(&v);
    dst[v.len()] = 0;
}
/// the fan did not take the speed of this app: who has it
fn not_ours(a: &Auto) -> Option<&'static str> {
    match a.j.get("now").get("has").text().as_str() {
        _ if !a.fresh => None,
        "laptop" => Some(", the laptop has the fan"),
        "other" => Some(", the fan is not as set"),
        "open" => Some(", fan speed not known"),
        _ => None,
    }
}
impl Tray {
    fn data(&self) -> NOTIFYICONDATAW {
        let mut d = unsafe { std::mem::zeroed::<NOTIFYICONDATAW>() };
        d.cbSize = std::mem::size_of_val(&d) as u32;
        d.hWnd = self.hwnd;
        d.uID = 1;
        d
    }
    fn add(&mut self) {
        let mut d = self.data();
        d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        d.uCallbackMessage = TRAY;
        d.hIcon = self.icon;
        put(&mut d.szTip, "Fan curve");
        self.tip.clear();
        unsafe { Shell_NotifyIconW(NIM_ADD, &d) };
    }
    fn balloon(&self, title: &str, text: &str, warn: bool) {
        let mut d = self.data();
        d.uFlags = NIF_INFO;
        d.dwInfoFlags = if warn { NIIF_WARNING } else { NIIF_NONE };
        put(&mut d.szInfoTitle, title);
        put(&mut d.szInfo, text);
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &d) };
    }
    fn read(&self) -> (Profiles, Control, Auto) {
        (Profiles::load(&self.cfg), Control::read(&self.cfg), Auto::read(&self.cfg))
    }
    fn update(&mut self) {
        let (s, c, a) = self.read();
        let t = self.task.lock().unwrap().clone();
        let st = format!("Fan curve: {}", if self.busy.is_some() { "working" } else { t.word() });
        let mut tip = format!("{st}, {}{}", a.active(&s, &c), if let Some(w) = not_ours(&a).filter(|_| t.running()) { w } else if a.ceiling().is_some() { ", ceiling" } else if !a.lost().is_empty() { ", a temp is not read" } else { "" });
        if tip.encode_utf16().count() > 127 {
            tip = st;
        }
        if tip != self.tip {
            let mut d = self.data();
            d.uFlags = NIF_TIP;
            put(&mut d.szTip, &tip);
            unsafe { Shell_NotifyIconW(NIM_MODIFY, &d) };
            self.tip = tip;
        }
    }
    fn tick(&mut self) {
        if let Some(t) = self.busy.as_ref().and_then(|r| r.try_recv().ok()) {
            self.busy = None;
            if t.state == "Error" || t.state == "NotFound" && !t.detail.is_empty() || self.turned_on && !t.running() {
                self.balloon("Fan curve", &t.detail, true);
            }
            self.note = t.detail.clone();
            *self.task.lock().unwrap() = t;
            if self.quit {
                unsafe { PostQuitMessage(0) };
            }
        }
        // the window closed or broke: its process is reaped at once
        if self.window.as_mut().is_some_and(|w| !matches!(w.0.try_wait(), Ok(None))) {
            let ok = self.window.take().is_some_and(|mut w| w.0.wait().is_ok_and(|s| s.success()));
            if ok {
                self.window_fails = 0;
                if !std::mem::replace(&mut self.window_hint, true) {
                    self.balloon("Fan Curve", "Still running in the tray. Right-click the icon for on, off and exit.", false);
                }
            } else {
                self.window_fails += 1;
                self.balloon("Fan Curve", "The window closed because of an error. The fan task is not affected; open it again from the tray.", true);
            }
        }
        // a window that stopped answering is ended, not left behind (a value still in a box is lost then)
        self.window_hung = if self.window.as_ref().is_some_and(|w| hung(w.0.id())) { self.window_hung + 1 } else { 0 };
        if self.window_hung >= 4 {
            self.window_hung = 0;
            if let Some((mut c, job)) = self.window.take() {
                drop(job);
                let _ = c.kill();
                let _ = c.wait();
                self.window_fails += 1;
                self.balloon("Fan Curve", "The window stopped answering and was ended. The fan task is not affected; open it again from the tray.", true);
            }
        }
        for m in sys::new_toasts(&self.cfg) {
            self.balloon("Cooling check", &m, true);
        }
        self.follow_update();
        self.update();
    }
    /// an update put another version of this program in its place: that one takes over, with the window when it was asked for
    /// by hand; one that came by itself waits until the window is closed
    fn follow_update(&mut self) {
        let s = crate::update::State::read(&crate::update::folder());
        let auto = s.by == "auto";
        if s.version.is_empty() || s.version == sys::VERSION || s.version == self.dead || s.busy() || self.busy.is_some() || self.quit || auto && self.window.is_some() {
            return;
        }
        let exe = crate::update::dir().join(crate::update::PROGRAMS[1]);
        if std::fs::read(&exe).ok().and_then(|b| crate::update::mark(&b, crate::update::PROGRAMS[1])).as_ref() != Some(&s.version) {
            return;
        }
        use std::os::windows::process::CommandExt;
        let go = |flags| {
            let mut c = Command::new(&exe);
            c.arg("--config").arg(&self.cfg).arg("--after-update").arg(if auto { "--tray" } else { "--about" });
            c.creation_flags(flags).spawn()
        };
        let ok = go(win::BREAKAWAY).or_else(|_| go(0)).is_ok_and(|c| !win::wait_child(&c, 1500));
        if ok {
            // it waits for this one to end
            self.quit = true;
            unsafe { PostQuitMessage(0) };
        } else {
            self.balloon("Fan Curve", &format!("The window of version {} did not start, so this one stays. The fan task is not affected.", s.version), true);
            self.dead = s.version;
        }
    }
    fn open(&mut self) {
        if let Some(w) = &mut self.window {
            if matches!(w.0.try_wait(), Ok(None)) {
                signal(&event_name(&self.cfg, ".ShowWindow"));
                return;
            }
            self.window = None;
        }
        // a window that breaks every time is not started again in a rush of clicks
        let pause = if self.window_fails == 0 { 0 } else { 1000u64 << self.window_fails.min(6) };
        if win::awake_ms() < self.window_at + pause {
            return;
        }
        self.window_at = win::awake_ms();
        let Ok(exe) = std::env::current_exe() else { return };
        let mut c = Command::new(exe);
        c.arg("--window").arg("--config").arg(&self.cfg);
        if std::mem::take(&mut self.about) {
            c.arg("--about");
        }
        match win::spawn_in(win::Job::with_door(), &mut c, 0) {
            Ok(w) => {
                // the click that opened it may bring it to the front
                unsafe { AllowSetForegroundWindow(w.0.id()) };
                self.window = Some(w);
            }
            Err(e) => self.balloon("Fan Curve", &format!("The window did not open: {e}"), true),
        }
    }
    fn act(&mut self, on: bool) {
        if self.busy.is_some() {
            return;
        }
        let (tx, rx) = channel();
        std::thread::spawn(move || drop(tx.send(if on { sys::turn_on() } else { sys::stop() })));
        (self.busy, self.turned_on) = (Some(rx), on);
        self.update();
    }
    fn pick(&mut self, p: Option<String>) {
        if let Err(e) = Control::change(&self.cfg, |c| c.pin = p) {
            self.balloon("Fan curve", &format!("Not saved: {e}"), true);
        }
        self.update();
    }
    /// the menu as it is now: (menu, texts for the tests)
    fn menu(&mut self) -> HMENU {
        let (s, c, a) = self.read();
        let t = self.task.lock().unwrap().clone();
        let pinned = c.pin.as_ref().and_then(|p| s.find(p)).map(|e| e.name.clone());
        self.names = s.list.iter().map(|e| e.name.clone()).collect();
        unsafe {
            let m = CreatePopupMenu();
            let item = |m: HMENU, id: usize, on: bool, check: bool, s: &str| {
                AppendMenuW(m, MF_STRING | if on { 0 } else { MF_GRAYED } | if check { MF_CHECKED } else { 0 }, id, win::wide(s).as_ptr());
            };
            item(m, OPEN, true, false, "Open");
            SetMenuDefaultItem(m, OPEN as u32, 0);
            item(m, ON, self.busy.is_none() && t.can_toggle() && !t.running(), false, "Turn on");
            item(m, OFF, self.busy.is_none() && t.running(), false, "Turn off");
            let p = CreatePopupMenu();
            item(p, AUTO, true, pinned.is_none(), "Auto");
            AppendMenuW(p, MF_SEPARATOR, 0, std::ptr::null());
            for (i, n) in self.names.iter().enumerate() {
                item(p, PROFILE + i, true, pinned.as_ref() == Some(n), n);
            }
            let l = format!("Profile: {}{}", a.active(&s, &c), if pinned.is_none() { " (auto)" } else { "" });
            AppendMenuW(m, MF_STRING | MF_POPUP, p as usize, win::wide(l).as_ptr());
            item(m, LEARN, s.learning, c.learning && s.learning, "Adjust on the fly");
            AppendMenuW(m, MF_SEPARATOR, 0, std::ptr::null());
            item(m, EXIT, true, false, "Exit");
            m
        }
    }
    fn command(&mut self, id: usize) {
        match id {
            OPEN => self.open(),
            ON => self.act(true),
            OFF => self.act(false),
            LEARN => {
                let _ = Control::change(&self.cfg, |c| c.learning = !c.learning);
            }
            AUTO => self.pick(None),
            EXIT => {
                // a running on or off is finished first
                self.quit = true;
                if self.busy.is_none() {
                    unsafe { PostQuitMessage(0) };
                }
            }
            i if i >= PROFILE => {
                if let Some(n) = self.names.get(i - PROFILE).cloned() {
                    self.pick(Some(n));
                }
            }
            _ => {}
        }
    }
    fn close(&mut self) {
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &self.data());
            if self.hotkey {
                UnregisterHotKey(self.hwnd, HOTKEY);
            }
            DestroyIcon(self.icon);
        }
        if let Some((mut c, job)) = self.window.take() {
            // asked first, so a value still being typed is saved; then ended with the job
            signal(&event_name(&self.cfg, ".CloseWindow"));
            let ok = win::wait_child(&c, 3000);
            drop(job);
            if !ok {
                let _ = c.kill();
            }
            let _ = c.wait();
        }
    }
}
/// does a window of this process not answer within half a second? (four times in a row = it hangs)
fn hung(pid: u32) -> bool {
    struct Look(u32, bool);
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> i32 {
        let (s, mut p) = (&mut *(l as *mut Look), 0);
        GetWindowThreadProcessId(h, &mut p);
        if p == s.0 && IsWindowVisible(h) != 0 {
            // asked itself: IsHungAppWindow says no for one that stopped while it was still starting
            let mut r = 0;
            s.1 |= SendMessageTimeoutW(h, WM_NULL, 0, 0, SMTO_NORMAL, 500, &mut r) == 0;
        }
        1
    }
    let mut s = Look(pid, false);
    unsafe { EnumWindows(Some(each), &mut s as *mut Look as LPARAM) };
    s.1
}
/// sets a named event another part of the app waits on
pub fn signal(name: &str) -> bool {
    unsafe {
        let h = OpenEventW(EVENT_MODIFY_STATE, 0, win::wide(name).as_ptr());
        if h.is_null() {
            return false;
        }
        SetEvent(h);
        CloseHandle(h);
        true
    }
}
/// calls `f` each time the named event is set, from a thread of its own that ends with the process
pub fn on_signal(name: &str, f: impl Fn() + Send + 'static) {
    let h = unsafe { CreateEventW(std::ptr::null(), 0, 0, win::wide(name).as_ptr()) } as usize;
    let _ = std::thread::Builder::new().stack_size(64 << 10).spawn(move || loop {
        if unsafe { WaitForSingleObject(h as HANDLE, INFINITE) } != WAIT_OBJECT_0 {
            return;
        }
        f();
    });
}

/// the fan of the app icon, drawn at any size: BGRA rows from the top
pub fn icon_pixels(n: usize) -> Vec<u8> {
    let mut v = vec![0u8; n * n * 4];
    let c = n as f32 / 2.0;
    for y in 0..n {
        for x in 0..n {
            let mut hit = 0;
            for s in 0..16 {
                let (dx, dy) = ((x as f32 + (s % 4) as f32 / 4.0 + 0.125 - c) / c, (y as f32 + (s / 4) as f32 / 4.0 + 0.125 - c) / c);
                let r = (dx * dx + dy * dy).sqrt();
                // four blades that bend with the radius, and a hub
                let a = (dy.atan2(dx) + r * 1.5).rem_euclid(std::f32::consts::FRAC_PI_2) / std::f32::consts::FRAC_PI_2;
                hit += (r < 0.2 || (r > 0.27 && r < 0.97 && a < 0.62)) as u32;
            }
            let i = (y * n + x) * 4;
            let al = hit * 255 / 16;
            for (k, ch) in [0xFF, 0xCD, 0x60].iter().enumerate() {
                v[i + k] = (ch * al / 255) as u8;
            }
            v[i + 3] = al as u8;
        }
    }
    v
}
fn make_icon() -> HICON {
    unsafe {
        let n = GetSystemMetrics(SM_CXSMICON).max(16);
        let px = icon_pixels(n as usize);
        let mut h = std::mem::zeroed::<BITMAPINFO>();
        h.bmiHeader = BITMAPINFOHEADER { biSize: 40, biWidth: n, biHeight: -n, biPlanes: 1, biBitCount: 32, ..std::mem::zeroed() };
        let mut bits = std::ptr::null_mut();
        let color = CreateDIBSection(std::ptr::null_mut(), &h, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        std::ptr::copy_nonoverlapping(px.as_ptr(), bits as *mut u8, px.len());
        let mask = CreateBitmap(n, n, 1, 1, vec![0u8; (n * n) as usize].as_ptr() as *const _);
        let i = CreateIconIndirect(&ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color });
        DeleteObject(color as _);
        DeleteObject(mask as _);
        i
    }
}

fn with<R>(f: impl FnOnce(&mut Tray) -> R) -> Option<R> {
    ME.with(|m| m.try_borrow_mut().ok().and_then(|mut m| m.as_mut().map(f)))
}
unsafe extern "system" fn wndproc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        TRAY => match l as u32 & 0xffff {
            WM_LBUTTONDBLCLK => {
                with(|t| t.open());
            }
            WM_RBUTTONUP | WM_CONTEXTMENU => {
                if let Some(m) = with(|t| t.menu()) {
                    let mut p = POINT { x: 0, y: 0 };
                    GetCursorPos(&mut p);
                    SetForegroundWindow(h);
                    // outside the borrow: the menu runs its own message loop
                    let id = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, 0, h, std::ptr::null());
                    PostMessageW(h, WM_NULL, 0, 0);
                    DestroyMenu(m);
                    if id > 0 {
                        with(|t| t.command(id as usize));
                    }
                }
            }
            _ => {}
        },
        // the same choice as a click in the menu (tests drive it this way)
        WM_COMMAND => {
            if let Some(m) = with(|t| t.menu()) {
                DestroyMenu(m);
            }
            with(|t| t.command(w));
        }
        WM_TIMER => {
            with(|t| t.tick());
        }
        WM_HOTKEY => {
            with(|t| {
                let (s, c, a) = t.read();
                let n = s.next(&a.active(&s, &c));
                t.pick(Some(n.clone()));
                t.balloon(&format!("Fan profile: {n}"), "Pinned. Ctrl+Alt+F for the next one; Auto is in the tray menu.", false);
            });
        }
        SHOW => {
            with(|t| t.open());
        }
        // (a shutdown that was cancelled says 0)
        WM_CLOSE => PostQuitMessage(0),
        WM_ENDSESSION if w != 0 => PostQuitMessage(0),
        _ => {
            if with(|t| msg == t.taskbar_msg && msg != 0).unwrap_or(false) {
                // Explorer started again: the icon is gone until it is added anew
                with(|t| t.add());
                return 0;
            }
            return DefWindowProcW(h, msg, w, l);
        }
    }
    0
}

/// the tray until Exit. `open` = with the window
/// `after`: the one before this has just been updated and is on its way out
pub fn run(cfg: PathBuf, open: bool, about: bool, after: bool) -> i32 {
    let t0 = win::awake_ms();
    let (lock, first) = loop {
        let (l, first) = win::Mutex::new(&event_name(&cfg, ""));
        if first || !after || win::awake_ms() > t0 + 20_000 {
            break (l, first);
        }
        drop(l);
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    if !first {
        // a second start shows the window of the first
        signal(&event_name(&cfg, ".Show"));
        return 0;
    }
    let _lock = lock;
    if let Err(e) = sys::first_run(&cfg) {
        eprintln!("no config written: {e}");
    }
    unsafe {
        let class = win::wide("FanCurveTray");
        let inst = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: inst, lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
        RegisterClassW(&wc);
        let h = CreateWindowExW(0, class.as_ptr(), win::wide("Fan curve tray").as_ptr(), 0, 0, 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut(), inst, std::ptr::null());
        if h.is_null() {
            return 1;
        }
        let task = Arc::new(Mutex::new(Task { state: "Unknown".into(), detail: "not read yet".into() }));
        let mut t = Tray {
            cfg: cfg.clone(),
            hwnd: h,
            icon: make_icon(),
            task: task.clone(),
            busy: None,
            turned_on: false,
            note: String::new(),
            window: None,
            window_hint: false,
            window_fails: 0,
            window_at: 0,
            window_hung: 0,
            about,
            dead: String::new(),
            names: vec![],
            tip: String::new(),
            hotkey: RegisterHotKey(h, HOTKEY, MOD_ALT | MOD_CONTROL | MOD_NOREPEAT, 0x46) != 0,
            quit: false,
            taskbar_msg: RegisterWindowMessageW(win::wide("TaskbarCreated").as_ptr()),
        };
        t.add();
        if open {
            t.open();
        }
        t.tick();
        ME.with(|m| *m.borrow_mut() = Some(t));
        // one reader for the task state, for as long as the tray runs
        let _ = std::thread::Builder::new().stack_size(256 << 10).spawn(move || loop {
            let q = sys::query();
            *task.lock().unwrap() = q;
            std::thread::sleep(std::time::Duration::from_secs(5));
        });
        let hs = h as usize;
        on_signal(&event_name(&cfg, ".Show"), move || {
            PostMessageW(hs as HWND, SHOW, 0, 0);
        });
        SetTimer(h, TICK, 3000, None);
        let mut m = std::mem::zeroed::<MSG>();
        while GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        KillTimer(h, TICK);
        if let Some(mut t) = ME.with(|m| m.borrow_mut().take()) {
            t.close();
        }
        DestroyWindow(h);
    }
    0
}
