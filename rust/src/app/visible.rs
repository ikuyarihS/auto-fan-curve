//! Which part of the window can be seen. Windows does not say it, so it is worked out from the windows above it: what is
//! covered is not drawn, and nothing at all while the window is minimised, on another desktop, behind the lock screen or
//! the screen is off.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::Power::*;
use windows_sys::Win32::System::RemoteDesktop::*;
use windows_sys::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// left, top, right, bottom in pixels
pub type Px = [i32; 4];

pub fn cut(a: Px, b: Px) -> Option<Px> {
    let r = [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
    (r[0] < r[2] && r[1] < r[3]).then_some(r)
}
pub fn area(v: &[Px]) -> i64 {
    v.iter().map(|r| (r[2] - r[0]) as i64 * (r[3] - r[1]) as i64).sum()
}
/// what is left of `v` (parts that do not overlap) once `c` lies on top of it
fn without(v: &[Px], c: Px) -> Vec<Px> {
    let mut o = Vec::with_capacity(v.len() + 3);
    for r in v {
        let Some(m) = cut(*r, c) else {
            o.push(*r);
            continue;
        };
        for p in [[r[0], r[1], r[2], m[1]], [r[0], m[3], r[2], r[3]], [r[0], m[1], m[0], m[3]], [m[2], m[1], r[2], m[3]]] {
            if p[0] < p[2] && p[1] < p[3] {
                o.push(p);
            }
        }
    }
    o
}
/// the parts of `own` that no rectangle of `above` covers; they do not overlap
pub fn uncovered(own: &[Px], above: &[Px]) -> Vec<Px> {
    let mut v = own.to_vec();
    for c in above {
        // so many pieces cost more than they save: the rest counts as seen
        if v.is_empty() || v.len() > 48 {
            break;
        }
        v = without(&v, *c);
    }
    v
}

/// tests: the window is on a desktop of its own that nobody sees, so the lock and the screen of this PC say nothing about it
fn test_screen() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("FANCURVE_TEST_SCREEN").is_some())
}
static SCREEN_OFF: AtomicBool = AtomicBool::new(false);
/// from now on `seen` knows when the screen goes off
pub fn watch_screen() {
    unsafe extern "system" fn told(_: *const core::ffi::c_void, kind: u32, what: *const core::ffi::c_void) -> u32 {
        if kind == PBT_POWERSETTINGCHANGE && !what.is_null() {
            let s = &*(what as *const POWERBROADCAST_SETTING);
            // 0 = off, 1 = on, 2 = dimmed
            SCREEN_OFF.store(s.Data[0] == 0, SeqCst);
        }
        0
    }
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        // kept for as long as the program runs
        let p = Box::leak(Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS { Callback: Some(told), Context: std::ptr::null_mut() }));
        let mut h = std::ptr::null_mut();
        PowerSettingRegisterNotification(&GUID_CONSOLE_DISPLAY_STATE, DEVICE_NOTIFY_CALLBACK, p as *mut _ as HANDLE, &mut h);
    });
}
/// this session is locked or another user has the screen; asked once a second, as it is a call to another program
fn locked() -> bool {
    static ASKED: AtomicU64 = AtomicU64::new(0);
    static LOCKED: AtomicBool = AtomicBool::new(false);
    let now = crate::win::awake_ms();
    if test_screen() {
        return false;
    }
    if now.saturating_sub(ASKED.load(SeqCst)) >= 1000 {
        ASKED.store(now, SeqCst);
        LOCKED.store(is_locked(), SeqCst);
    }
    LOCKED.load(SeqCst)
}
fn is_locked() -> bool {
    unsafe {
        let (mut p, mut n) = (std::ptr::null_mut(), 0u32);
        // 0 = this server, u32::MAX = this session
        if WTSQuerySessionInformationW(std::ptr::null_mut(), u32::MAX, WTSSessionInfoEx, &mut p, &mut n) == 0 || p.is_null() {
            return false;
        }
        let i = &*(p as *const WTSINFOEXW);
        let l = i.Data.WTSInfoExLevel1;
        // SessionFlags: 0 = locked, 1 = not, -1 = Windows does not know; SessionState 0 = active
        let r = n as usize >= std::mem::size_of::<WTSINFOEXW>() && i.Level == 1 && (l.SessionFlags == 0 || l.SessionState != WTSActive);
        WTSFreeMemory(p as _);
        r
    }
}
fn dwm<T: Default>(h: HWND, what: i32) -> Option<T> {
    let mut v = T::default();
    (unsafe { DwmGetWindowAttribute(h, what as u32, &mut v as *mut _ as _, std::mem::size_of::<T>() as u32) } == 0).then_some(v)
}
fn cloaked(h: HWND) -> bool {
    dwm::<u32>(h, DWMWA_CLOAKED).is_some_and(|v| v != 0)
}
/// Can this window be seen through without a word of it? Windows tells nobody about glass, blur and a picture made by the
/// graphics card, so only what is surely whole counts as whole: a usual window with the title bar of Windows, or one that
/// says that its ground is Mica, that is never see-through. Also what fills a whole screen and is the one in use, a game or
/// a film: under it nothing shall be drawn. Any other window without that title bar is judged by its own pixels.
unsafe fn doubtful(h: HWND, ex: u32, style: u32, frame: &RECT) -> bool {
    // DWMWA_SYSTEMBACKDROP_TYPE: 2 and 4 = Mica, 3 = acrylic, that shows what is behind it
    match dwm::<u32>(h, 38) {
        Some(2 | 4) => return false,
        Some(3) => return true,
        _ => {}
    }
    if ex & WS_EX_NOREDIRECTIONBITMAP != 0 {
        return true;
    }
    let (mut c, mut o) = (std::mem::zeroed::<RECT>(), POINT { x: 0, y: 0 });
    let bar = style & WS_CAPTION == WS_CAPTION && GetClientRect(h, &mut c) != 0 && ClientToScreen(h, &mut o) != 0 && o.y - frame.top >= 16;
    if bar {
        return false;
    }
    let mut m = std::mem::zeroed::<MONITORINFO>();
    m.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    let whole = GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut m) != 0 && {
        let s = if IsZoomed(h) != 0 { m.rcWork } else { m.rcMonitor };
        frame.left <= s.left && frame.top <= s.top && frame.right >= s.right && frame.bottom >= s.bottom
    };
    !(whole && GetForegroundWindow() == h) && !solid(h, frame)
}
/// how many pixels of a window are looked at, across and down
const LOOK: [usize; 2] = [96, 72];
/// Do these pixels, as the window itself painted them, prove that nothing shows through? Windows does not tell whether a window
/// without a title bar is glass, but the fourth byte of its pixels does:
/// - colour with less alpha than colour is plain painting (GDI), which knows nothing of glass
/// - full alpha is whole, but the screen itself has it too, and that is what is read of a window that has no picture of its
///   own. So at least some plain painting has to be there
/// - all else, also pure black without alpha, is how glass is painted. A thin black line, as in letters, is no hole
fn whole_pixels(v: &[u32], wide: usize) -> bool {
    let plain = |p: u32| (p >> 16 & 255).max(p >> 8 & 255).max(p & 255) > p >> 24;
    let hole = |i: usize| v[i] >> 24 != 255 && !plain(v[i]);
    let holes = |i: usize| hole(i) && hole(i + 1) && hole(i + wide) && hole(i + wide + 1);
    v.iter().any(|p| plain(*p)) && !(0..v.len() / wide - 1).any(|y| (0..wide - 1).any(|x| holes(y * wide + x)))
}
/// the pixels of a window (none = of the screen) in this part of it, thinned out to `LOOK`
unsafe fn pixels(h: HWND, x: i32, y: i32, w: i32, tall: i32) -> Option<Vec<u32>> {
    let mut i = std::mem::zeroed::<BITMAPINFO>();
    i.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    (i.bmiHeader.biWidth, i.bmiHeader.biHeight, i.bmiHeader.biPlanes, i.bmiHeader.biBitCount) = (LOOK[0] as i32, -(LOOK[1] as i32), 1, 32);
    let from = if h.is_null() { GetDC(h) } else { GetWindowDC(h) };
    if from.is_null() {
        return None;
    }
    let mut out = None;
    let to = CreateCompatibleDC(std::ptr::null_mut());
    let mut p = std::ptr::null_mut();
    let b = CreateDIBSection(std::ptr::null_mut(), &i, DIB_RGB_COLORS, &mut p, std::ptr::null_mut(), 0);
    if !to.is_null() && !b.is_null() {
        let was = SelectObject(to, b);
        SetStretchBltMode(to, COLORONCOLOR);
        if StretchBlt(to, 0, 0, LOOK[0] as i32, LOOK[1] as i32, from, x, y, w, tall, SRCCOPY) != 0 {
            GdiFlush();
            out = Some(std::slice::from_raw_parts(p as *const u32, LOOK[0] * LOOK[1]).to_vec());
        }
        SelectObject(to, was);
    }
    DeleteObject(b);
    DeleteDC(to);
    ReleaseDC(h, from);
    out
}
/// a window without the title bar of Windows that is painted whole; looked at once a second, as it takes 2 to 3 ms
unsafe fn solid(h: HWND, frame: &RECT) -> bool {
    type Known = std::collections::HashMap<isize, (u64, Px, bool)>;
    thread_local!(static KNOWN: std::cell::RefCell<Known> = Default::default());
    let (now, r) = (crate::win::awake_ms(), [frame.left, frame.top, frame.right, frame.bottom]);
    if let Some(k) = KNOWN.with(|k| k.borrow().get(&(h as isize)).copied()).filter(|k| now.saturating_sub(k.0) < 1000 && k.1 == r) {
        return k.2;
    }
    let mut w = std::mem::zeroed::<RECT>();
    let is = GetWindowRect(h, &mut w) != 0 && r[2] - r[0] >= 16 && r[3] - r[1] >= 16 && {
        // where the screen itself has no full alpha its pixels could pass for painting: there nobody knows
        let screen = pixels(std::ptr::null_mut(), r[0], r[1], r[2] - r[0], r[3] - r[1]);
        screen.is_none_or(|v| v.iter().all(|p| p >> 24 == 255)) && pixels(h, r[0] - w.left, r[1] - w.top, r[2] - r[0], r[3] - r[1]).is_some_and(|v| whole_pixels(&v, LOOK[0]))
    };
    KNOWN.with(|k| {
        let mut k = k.borrow_mut();
        k.retain(|_, v| now.saturating_sub(v.0) < 10_000);
        k.insert(h as isize, (now, r, is));
    });
    is
}
/// where a window hides what is under it. One that lets something through counts as none, and so does one of which it is
/// not known: a picture too many costs little, a picture that stands still is wrong
unsafe fn covers(h: HWND, own: &[Px], out: &mut Vec<Px>) {
    if IsWindowVisible(h) == 0 || IsIconic(h) != 0 {
        return;
    }
    let (ex, style) = (GetWindowLongW(h, GWL_EXSTYLE) as u32, GetWindowLongW(h, GWL_STYLE) as u32);
    if ex & WS_EX_TRANSPARENT != 0 {
        return;
    }
    if ex & WS_EX_LAYERED != 0 {
        let (mut key, mut alpha, mut how) = (0u32, 0u8, 0u32);
        if GetLayeredWindowAttributes(h, &mut key, &mut alpha, &mut how) == 0 || how & LWA_COLORKEY != 0 || how & LWA_ALPHA != 0 && alpha < 255 {
            return;
        }
    }
    let mut b = std::mem::zeroed::<RECT>();
    // a window with a shape of its own
    if GetWindowRgnBox(h, &mut b) != 0 || cloaked(h) {
        return;
    }
    // the frame that is drawn, without the shadow around it
    if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS as u32, &mut b as *mut _ as _, std::mem::size_of::<RECT>() as u32) != 0 && GetWindowRect(h, &mut b) == 0 {
        return;
    }
    let r = [b.left, b.top, b.right, b.bottom];
    // what is not over this window is not asked about
    if !own.iter().any(|o| cut(*o, r).is_some()) || doubtful(h, ex, style, &b) {
        return;
    }
    if IsZoomed(h) != 0 {
        out.push(r);
    } else {
        // Windows 11 rounds the corners: they show what is under them
        const C: i32 = 12;
        out.push([r[0] + C, r[1], r[2] - C, r[3]]);
        out.push([r[0], r[1] + C, r[2], r[3] - C]);
    }
}
/// the parts of the window's inside that can be seen now, in its own pixels; empty = nothing is drawn
pub fn seen(h: HWND) -> Vec<Px> {
    unsafe {
        let mut c = std::mem::zeroed::<RECT>();
        let mut o = POINT { x: 0, y: 0 };
        if SCREEN_OFF.load(SeqCst) && !test_screen() || IsWindowVisible(h) == 0 || IsIconic(h) != 0 || cloaked(h) || GetClientRect(h, &mut c) == 0 || ClientToScreen(h, &mut o) == 0 || locked() {
            return vec![];
        }
        let me = [o.x, o.y, o.x + c.right, o.y + c.bottom];
        // what hangs over the edge of the screens is not seen either
        unsafe extern "system" fn screen(_: HMONITOR, _: HDC, r: *mut RECT, v: isize) -> i32 {
            let (v, r) = (&mut *(v as *mut Vec<Px>), &*r);
            v.push([r.left, r.top, r.right, r.bottom]);
            1
        }
        let mut all: Vec<Px> = vec![];
        EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(screen), &mut all as *mut _ as isize);
        let own: Vec<Px> = if all.is_empty() { vec![me] } else { all.iter().filter_map(|s| cut(me, *s)).collect() };
        let (mut above, mut w, mut n) = (vec![], GetWindow(h, GW_HWNDPREV), 0);
        while !w.is_null() && n < 2000 {
            covers(w, &own, &mut above);
            w = GetWindow(w, GW_HWNDPREV);
            n += 1;
        }
        uncovered(&own, &above).into_iter().map(|r| [r[0] - o.x, r[1] - o.y, r[2] - o.x, r[3] - o.y]).collect()
    }
}
/// the picture of the window in memory, and how it comes into the window: all that changed in one go, as each go costs as much
/// as a large part of the picture
pub struct Bitmap {
    dc: HDC,
    bits: HBITMAP,
    was: HGDIOBJ,
    px: *mut u32,
    pub size: (i32, i32),
    /// it has been shown: what stands in it stands in the window
    pub shown: bool,
}
impl Bitmap {
    pub fn new(w: i32, h: i32) -> Option<Bitmap> {
        unsafe {
            let mut i = std::mem::zeroed::<BITMAPINFO>();
            i.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            (i.bmiHeader.biWidth, i.bmiHeader.biHeight, i.bmiHeader.biPlanes, i.bmiHeader.biBitCount) = (w, -h, 1, 32);
            let mut p = std::ptr::null_mut();
            let bits = CreateDIBSection(std::ptr::null_mut(), &i, DIB_RGB_COLORS, &mut p, std::ptr::null_mut(), 0);
            if bits.is_null() || p.is_null() {
                return None;
            }
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            if dc.is_null() {
                DeleteObject(bits);
                return None;
            }
            Some(Bitmap { dc, bits, was: SelectObject(dc, bits), px: p as _, size: (w, h), shown: false })
        }
    }
    /// its pixels, 0x00RRGGBB
    pub fn pixels(&mut self) -> &mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.px, self.size.0 as usize * self.size.1 as usize) }
    }
    /// puts these parts of it into the window
    pub fn show(&mut self, h: HWND, v: &[Px]) {
        if v.is_empty() {
            return;
        }
        let r = v.iter().fold([i32::MAX, i32::MAX, 0, 0], |a, r| [a[0].min(r[0]), a[1].min(r[1]), a[2].max(r[2]), a[3].max(r[3])]);
        unsafe {
            let to = GetDC(h);
            if to.is_null() {
                return;
            }
            // RGNDATA: its head of 32 bytes, then the rectangles
            let mut d: Vec<Px> = Vec::with_capacity(v.len() + 2);
            d.push([32, RDH_RECTANGLES as i32, v.len() as i32, v.len() as i32 * 16]);
            d.push(r);
            d.extend(v);
            let part = ExtCreateRegion(std::ptr::null(), d.len() as u32 * 16, d.as_ptr() as _);
            // with no such region the whole of it is shown, that is only slower
            if !part.is_null() {
                SelectClipRgn(to, part);
            }
            let ok = BitBlt(to, r[0], r[1], r[2] - r[0], r[3] - r[1], self.dc, r[0], r[1], SRCCOPY) != 0;
            if !part.is_null() {
                SelectClipRgn(to, std::ptr::null_mut());
                DeleteObject(part);
            }
            ReleaseDC(h, to);
            // Windows has read the pixels before the next ones are written
            GdiFlush();
            ValidateRect(h, std::ptr::null());
            self.shown |= ok;
        }
    }
}
impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.was);
            DeleteObject(self.bits);
            DeleteDC(self.dc);
        }
    }
}
/// "Animation effects" is off in Windows: nothing moves
pub fn still() -> bool {
    let mut on = 1i32;
    unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &mut on as *mut _ as _, 0) != 0 && on == 0 }
}

/// a moment at which the screen began a picture, and how long one takes in seconds, as Windows' own compositor counts them
pub fn screen_beat() -> Option<(std::time::Instant, f64)> {
    use windows_sys::Win32::Graphics::Dwm::{DwmGetCompositionTimingInfo, DWM_TIMING_INFO};
    use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
    unsafe {
        let mut t: DWM_TIMING_INFO = std::mem::zeroed();
        t.cbSize = std::mem::size_of::<DWM_TIMING_INFO>() as u32;
        if DwmGetCompositionTimingInfo(std::ptr::null_mut(), &mut t) < 0 {
            return None;
        }
        let (mut c, mut f) = (0i64, 0i64);
        QueryPerformanceCounter(&mut c);
        let now = std::time::Instant::now();
        QueryPerformanceFrequency(&mut f);
        // it is packed: read as a copy
        let (one, at) = ({ t.qpcRefreshPeriod } as f64 / f as f64, ({ t.qpcVBlank } as i64 - c) as f64 / f as f64);
        if !(0.001..=0.05).contains(&one) || at.abs() > 1.0 {
            return None;
        }
        let d = std::time::Duration::from_secs_f64(at.abs());
        Some((if at < 0.0 { now.checked_sub(d)? } else { now + d }, one))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const W: Px = [100, 100, 1100, 900];
    #[test]
    fn covered_half_covered_whole_and_uncovered_again() {
        assert_eq!(uncovered(&[W], &[]), [W]);
        // a file window over the right half: the left half is all that is seen
        assert_eq!(uncovered(&[W], &[[600, 0, 2000, 2000]]), [[100, 100, 600, 900]]);
        // whole, by one window or by two that share the work
        assert!(uncovered(&[W], &[[0, 0, 2000, 2000]]).is_empty());
        assert!(uncovered(&[W], &[W]).is_empty());
        assert!(uncovered(&[W], &[[0, 0, 600, 2000], [600, 0, 2000, 2000]]).is_empty());
        // it moves away: all of it again
        assert_eq!(uncovered(&[W], &[[1100, 0, 2000, 2000]]), [W]);
    }
    #[test]
    fn what_is_seen_never_overlaps_and_adds_up() {
        let mut seed = 7u32;
        let mut r = |n: i32| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 16) as i32 % n
        };
        for _ in 0..200 {
            let above: Vec<Px> = (0..5).map(|_| { let (x, y) = (r(60), r(60)); [x, y, x + 1 + r(40), y + 1 + r(40)] }).collect();
            let own = [10, 10, 70, 60];
            let v = uncovered(&[own], &above);
            for y in 0..100 {
                for x in 0..100 {
                    let p = [x, y, x + 1, y + 1];
                    let want = cut(own, p).is_some() && !above.iter().any(|a| cut(*a, p).is_some());
                    assert_eq!(v.iter().filter(|q| cut(**q, p).is_some()).count(), want as usize, "{x},{y}: {above:?}");
                }
            }
        }
    }
    #[test]
    fn a_window_in_the_middle_leaves_a_frame() {
        let v = uncovered(&[W], &[[300, 300, 500, 500]]);
        assert_eq!(area(&v), 1000 * 800 - 200 * 200);
    }
    #[link(name = "user32", kind = "raw-dylib")]
    extern "system" {
        fn CreateDesktopW(name: *const u16, dev: *const u16, mode: *const core::ffi::c_void, flags: u32, access: u32, sec: *const core::ffi::c_void) -> HANDLE;
        fn SetThreadDesktop(d: HANDLE) -> i32;
        fn CloseDesktop(d: HANDLE) -> i32;
        fn SetThreadDpiAwarenessContext(c: isize) -> isize;
    }
    #[link(name = "dwmapi", kind = "raw-dylib")]
    extern "system" {
        fn DwmExtendFrameIntoClientArea(h: HWND, margins: *const [i32; 4]) -> i32;
    }
    /// its inside fills the whole frame, as in a program that draws its own title bar
    unsafe extern "system" fn own_frame(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if m == WM_NCCALCSIZE { 0 } else { DefWindowProcW(h, m, w, l) }
    }
    #[test]
    fn only_painted_pixels_prove_a_whole_window() {
        let all = |p: u32| vec![p; 96 * 72];
        let go = |v: &[u32]| whole_pixels(v, 96);
        assert!(go(&all(0x00203040)), "plain painting");
        assert!(!go(&all(0)), "glass");
        assert!(!go(&all(0x80402010)), "half see-through");
        assert!(!go(&all(0xFF203040)), "that can be the screen itself");
        let mut v = all(0x00FFFFFF);
        v[500..900].fill(0xFF102030);
        assert!(go(&v), "a picture with full alpha in it");
        for y in 0..72 {
            v[y * 96 + 40] = 0;
        }
        assert!(go(&v), "a thin black line");
        for y in 30..33 {
            v[y * 96 + 60..y * 96 + 63].fill(0);
        }
        assert!(!go(&v), "a hole");
    }
    #[test]
    fn a_window_that_may_be_seen_through_covers_nothing() {
        std::env::set_var("FANCURVE_TEST_SCREEN", "1");
        // real windows, on a desktop that is never shown
        std::thread::spawn(|| unsafe {
            let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
            let d = CreateDesktopW(wide(&format!("fan-seen-{}", std::process::id())).as_ptr(), std::ptr::null(), std::ptr::null(), 0, 0x1000_0000, std::ptr::null());
            assert!(!d.is_null() && SetThreadDesktop(d) != 0);
            // in true pixels, as the window itself (per monitor, version 2)
            assert!(SetThreadDpiAwarenessContext(-4) != 0);
            let (plain, own) = (wide("STATIC"), wide("fan-own-frame"));
            let mut c = std::mem::zeroed::<WNDCLASSW>();
            c.lpfnWndProc = Some(own_frame);
            c.lpszClassName = own.as_ptr();
            assert!(RegisterClassW(&c) != 0);
            let mk = |cls: &[u16], ex: u32, st: u32, r: Px| CreateWindowExW(ex, cls.as_ptr(), cls.as_ptr(), st | WS_VISIBLE, r[0], r[1], r[2], r[3], std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null());
            let me = mk(&plain, 0, WS_POPUP, [150, 150, 500, 400]);
            let full = 500 * 400;
            assert_eq!(area(&seen(me)), full);
            let set = |h: HWND, what: i32, v: i32| DwmSetWindowAttribute(h, what as u32, &v as *const _ as _, 4);
            let glass = |h: HWND| {
                assert_eq!(DwmExtendFrameIntoClientArea(h, &[-1; 4]), 0);
            };
            let mut bad = vec![];
            let mut go = |what: &str, cls: &[u16], ex: u32, st: u32, covered: bool, f: &dyn Fn(HWND)| {
                let w = mk(cls, ex, st, [50, 50, 800, 700]);
                f(w);
                let a = area(&seen(me));
                DestroyWindow(w);
                assert_eq!(area(&seen(me)), full, "{what}: gone again");
                if a != if covered { 0 } else { full } {
                    bad.push(format!("{what}: {a} of {full} seen"));
                }
            };
            let no = |_: HWND| {};
            let titled = WS_OVERLAPPEDWINDOW;
            go("a usual window", &plain, 0, titled, true, &no);
            go("glass, not layered", &plain, 0, WS_POPUP, false, &glass);
            go("no title bar: nobody knows", &plain, 0, WS_POPUP, false, &no);
            go("a frame of its own: nobody knows", &own, 0, titled, false, &no);
            go("a frame of its own and Mica, that is opaque", &own, 0, titled, true, &|h| { set(h, 38, 2); });
            // painted by itself, as programs do that have no title bar
            let paint = |h: HWND, c: u32, r: Px| {
                let (dc, b) = (GetWindowDC(h), CreateSolidBrush(c));
                assert!(FillRect(dc, &RECT { left: r[0], top: r[1], right: r[2], bottom: r[3] }, b) != 0);
                DeleteObject(b);
                ReleaseDC(h, dc);
            };
            const ALL: Px = [0, 0, 800, 700];
            go("borderless and painted whole", &plain, 0, WS_POPUP, true, &|h| paint(h, 0x302010, ALL));
            go("a frame of its own, painted whole", &own, 0, WS_POPUP | WS_THICKFRAME, true, &|h| paint(h, 0xF0F0F0, ALL));
            go("borderless with a hole of glass", &plain, 0, WS_POPUP, false, &|h| { glass(h); paint(h, 0x302010, ALL); paint(h, 0, [300, 300, 400, 400]); });
            go("glass all over", &plain, 0, WS_POPUP, false, &|h| { glass(h); paint(h, 0, ALL); });
            go("clicks go through it", &plain, WS_EX_TRANSPARENT, WS_POPUP, false, &|h| paint(h, 0x302010, ALL));
            go("borderless, half see-through", &plain, WS_EX_LAYERED, WS_POPUP, false, &|h| { SetLayeredWindowAttributes(h, 0, 128, LWA_ALPHA); paint(h, 0x302010, ALL); });
            go("acrylic", &plain, 0, titled, false, &|h| { set(h, 38, 3); });
            go("drawn without a picture of its own", &plain, WS_EX_NOREDIRECTIONBITMAP, titled, false, &no);
            go("half see-through", &plain, WS_EX_LAYERED, titled, false, &|h| { SetLayeredWindowAttributes(h, 0, 128, LWA_ALPHA); });
            DestroyWindow(me);
            CloseDesktop(d);
            assert!(bad.is_empty(), "{bad:#?}");
        }).join().unwrap();
    }
}
