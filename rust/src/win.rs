//! Windows calls: time, processes in job objects, the single-instance lock, power and rights, HTTPS.

use crate::net::T;
use std::ffi::OsStr;
use std::io::Read;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicPtr, AtomicU64, Ordering};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Networking::WinHttp::*;
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::System::Power::*;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::SystemInformation::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::System::Time::*;
use windows_sys::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTime;

pub fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}
fn from_wide(b: &[u16]) -> String {
    String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())])
}

/// what the PC's clock shows. The tests set it wrong by the seconds in the file FANCURVE_TEST_CLOCK
pub fn now() -> T {
    static WRONG: std::sync::OnceLock<Option<std::ffi::OsString>> = std::sync::OnceLock::new();
    let by = WRONG.get_or_init(|| std::env::var_os("FANCURVE_TEST_CLOCK")).as_ref().and_then(|p| std::fs::read_to_string(p).ok()?.trim().parse().ok());
    let t = unsafe {
        let mut s = std::mem::zeroed::<SYSTEMTIME>();
        GetLocalTime(&mut s);
        T::from_parts(s.wYear as i64, s.wMonth as u32, s.wDay as u32, s.wHour as u32, s.wMinute as u32, s.wSecond as u32, s.wMilliseconds as u32)
    };
    by.map_or(t, |s| t.plus(s))
}
/// a clock for waits and ages: local time at the first call, then the time that has passed since. Setting the PC's clock
/// (summer time, a correction, another time zone) does not move it. Not for what is written or shown
pub fn steady() -> T {
    static FROM: std::sync::OnceLock<(T, u64)> = std::sync::OnceLock::new();
    let f = FROM.get_or_init(|| (now(), up_ms()));
    T(f.0 .0 + (up_ms() - f.1) as i64)
}
/// minutes local time is ahead of UTC now
pub fn tz_minutes() -> i64 {
    unsafe {
        let mut z = std::mem::zeroed::<TIME_ZONE_INFORMATION>();
        let k = GetTimeZoneInformation(&mut z);
        -(z.Bias + if k == 2 { z.DaylightBias } else { z.StandardBias }) as i64
    }
}
/// ms since Windows started, sleep included; no clock change moves it
pub fn up_ms() -> u64 {
    unsafe { GetTickCount64() }
}
/// the number Windows gives each of its starts
pub fn boot_id() -> Option<f64> {
    use windows_sys::Win32::System::Registry::*;
    let (mut v, mut n) = (0u32, 4u32);
    let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, wide(r"SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management\PrefetchParameters").as_ptr(), wide("BootId").as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), &mut v as *mut u32 as *mut _, &mut n) };
    (r == 0).then_some(v as f64)
}
/// milliseconds the PC has been awake: a sleep does not count, so nothing reads as hung after one
pub fn awake_ms() -> u64 {
    let mut t = 0u64;
    unsafe { QueryUnbiasedInterruptTime(&mut t) };
    t / 10_000
}

// ---- the sign of life the watcher reads ----
static BEAT: AtomicPtr<AtomicU64> = AtomicPtr::new(std::ptr::null_mut());
/// one page shared by the watcher and the control program: the last sign of life (awake_ms)
pub struct BeatPage {
    h: HANDLE,
    p: *mut AtomicU64,
}
unsafe impl Send for BeatPage {}
impl BeatPage {
    pub fn open(name: &str, create: bool) -> Option<BeatPage> {
        unsafe {
            let n = wide(name);
            let h = if create { CreateFileMappingW(INVALID_HANDLE_VALUE, std::ptr::null(), PAGE_READWRITE, 0, 4096, n.as_ptr()) } else { OpenFileMappingW(FILE_MAP_ALL_ACCESS, 0, n.as_ptr()) };
            if h.is_null() {
                return None;
            }
            let p = MapViewOfFile(h, FILE_MAP_ALL_ACCESS, 0, 0, 4096).Value as *mut AtomicU64;
            if p.is_null() {
                CloseHandle(h);
                return None;
            }
            Some(BeatPage { h, p })
        }
    }
    pub fn last(&self) -> u64 {
        unsafe { (*self.p).load(Ordering::Relaxed) }
    }
    pub fn stamp(&self) {
        unsafe { (*self.p).store(awake_ms(), Ordering::Relaxed) }
    }
    /// this process gives its signs of life here from now on
    pub fn use_it(self) {
        BEAT.store(self.p, Ordering::Release);
        std::mem::forget(self);
        beat();
    }
}
impl Drop for BeatPage {
    fn drop(&mut self) {
        unsafe {
            UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.p as *mut _ });
            CloseHandle(self.h);
        }
    }
}
/// "still working": called by the control loop's own thread only, never by a helper thread
pub fn beat() {
    let p = BEAT.load(Ordering::Acquire);
    if !p.is_null() {
        unsafe { (*p).store(awake_ms(), Ordering::Relaxed) }
    }
}

// ---- processes ----
/// Ahead of ordinary programs. The task scheduler starts its programs under them, with slow disk access and memory that is
/// taken first: on a PC with nothing to spare the control loop then waited over 10 s for one poll (2026-12-25, three times)
pub fn go_first() {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    type Set = unsafe extern "system" fn(HANDLE, i32, *const u32, u32) -> i32;
    unsafe {
        let me = GetCurrentProcess();
        SetPriorityClass(me, ABOVE_NORMAL_PRIORITY_CLASS);
        if let Some(f) = GetProcAddress(GetModuleHandleW(wide("ntdll.dll").as_ptr()), c"NtSetInformationProcess".as_ptr() as *const u8) {
            let f: Set = std::mem::transmute(f);
            // disk (33) and memory (39) as an ordinary program has them
            f(me, 33, &2, 4);
            f(me, 39, &5, 4);
        }
    }
}
/// ends every program in it, with all they started, when dropped or when this process ends in any way
pub struct Job(HANDLE);
unsafe impl Send for Job {}
impl Job {
    pub fn new() -> Option<Job> {
        Job::with(0)
    }
    /// a job one program may leave on purpose (BREAKAWAY): the restart of the fan task
    pub fn with_door() -> Option<Job> {
        Job::with(JOB_OBJECT_LIMIT_BREAKAWAY_OK)
    }
    fn with(more: u32) -> Option<Job> {
        unsafe {
            let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if h.is_null() {
                return None;
            }
            let mut i = std::mem::zeroed::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>();
            i.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | more;
            if SetInformationJobObject(h, JobObjectExtendedLimitInformation, &i as *const _ as *const _, std::mem::size_of_val(&i) as u32) == 0 {
                CloseHandle(h);
                return None;
            }
            Some(Job(h))
        }
    }
    pub fn add(&self, c: &Child) -> bool {
        unsafe { AssignProcessToJobObject(self.0, c.as_raw_handle() as HANDLE) != 0 }
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}
pub const NO_WINDOW: u32 = CREATE_NO_WINDOW;
/// out of the job of the program that starts it, when that job has a door
pub const BREAKAWAY: u32 = CREATE_BREAKAWAY_FROM_JOB;

pub struct Out {
    pub code: i32,
    pub out: String,
    pub err: String,
}
/// starts it suspended, puts it in its job, then lets it run: nothing it starts can slip out
pub fn spawn_in_job(c: &mut Command, flags: u32) -> std::io::Result<(Child, Option<Job>)> {
    spawn_in(Job::new(), c, flags)
}
pub fn spawn_in(job: Option<Job>, c: &mut Command, flags: u32) -> std::io::Result<(Child, Option<Job>)> {
    let mut ch = c.creation_flags(flags | CREATE_SUSPENDED).spawn()?;
    if let Some(j) = &job {
        j.add(&ch);
    }
    if !resume(ch.id()) {
        let _ = ch.kill();
        let _ = ch.wait();
        return Err(std::io::Error::other("the program did not start"));
    }
    Ok((ch, job))
}
fn resume(pid: u32) -> bool {
    unsafe {
        let s = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if s == INVALID_HANDLE_VALUE {
            return false;
        }
        let mut e = std::mem::zeroed::<THREADENTRY32>();
        e.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
        let mut ok = false;
        let mut more = Thread32First(s, &mut e);
        while more != 0 {
            if e.th32OwnerProcessID == pid {
                let t = OpenThread(THREAD_SUSPEND_RESUME, 0, e.th32ThreadID);
                if !t.is_null() {
                    ok |= ResumeThread(t) != u32::MAX;
                    CloseHandle(t);
                }
            }
            more = Thread32Next(s, &mut e);
        }
        CloseHandle(s);
        ok
    }
}
/// runs a program hidden and waits at most `ms`; Ok(None) = it did not answer and was ended with all it started
pub fn run(file: &str, args: &[String], ms: u64) -> std::io::Result<Option<Out>> {
    let mut c = if file.to_lowercase().ends_with(".ps1") {
        let mut c = Command::new("powershell.exe");
        c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", file]);
        c
    } else {
        Command::new(file)
    };
    c.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let (mut ch, job) = spawn_in_job(&mut c, NO_WINDOW)?;
    fn read(r: impl Read + Send + 'static) -> std::sync::mpsc::Receiver<String> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut r = r;
            let mut b = vec![];
            let _ = r.read_to_end(&mut b);
            let _ = tx.send(String::from_utf8_lossy(&b).into_owned());
        });
        rx
    }
    let so = read(ch.stdout.take().unwrap());
    let se = read(ch.stderr.take().unwrap());
    let t0 = Instant::now();
    let code = loop {
        beat();
        if wait_handle(ch.as_raw_handle() as HANDLE, 200) {
            break Some(ch.wait()?.code().unwrap_or(-1));
        }
        if t0.elapsed() > Duration::from_millis(ms) {
            break None;
        }
    };
    drop(job); // whatever still runs of it goes now, so the two readers end too
    if code.is_none() {
        let _ = ch.kill();
        let _ = ch.wait();
        return Ok(None);
    }
    let two = Duration::from_secs(2);
    Ok(Some(Out { code: code.unwrap(), out: so.recv_timeout(two).unwrap_or_default(), err: se.recv_timeout(two).unwrap_or_default() }))
}
fn wait_handle(h: HANDLE, ms: u32) -> bool {
    unsafe { WaitForSingleObject(h, ms) == WAIT_OBJECT_0 }
}
pub fn wait_child(c: &Child, ms: u32) -> bool {
    wait_handle(c.as_raw_handle() as HANDLE, ms)
}

/// another process, watched
pub struct Proc(HANDLE);
unsafe impl Send for Proc {}
impl Proc {
    pub fn open(pid: u32) -> Option<Proc> {
        let h = unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE, 0, pid) };
        let h = if h.is_null() { unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) } } else { h };
        (!h.is_null()).then_some(Proc(h))
    }
    pub fn gone(&self, ms: u32) -> bool {
        wait_handle(self.0, ms)
    }
    pub fn kill(&self) -> bool {
        unsafe { TerminateProcess(self.0, 1) != 0 }
    }
    pub fn path(&self) -> Option<String> {
        let mut b = [0u16; 1024];
        let mut n = b.len() as u32;
        (unsafe { QueryFullProcessImageNameW(self.0, 0, b.as_mut_ptr(), &mut n) } != 0).then(|| from_wide(&b[..n as usize]))
    }
    /// start (local clock) and CPU time so far in ms
    pub fn times(&self) -> Option<(T, f64)> {
        unsafe {
            let mut f = [std::mem::zeroed::<FILETIME>(); 4];
            let [c, e, k, u] = &mut f;
            if GetProcessTimes(self.0, c, e, k, u) == 0 {
                return None;
            }
            let v = |x: &FILETIME| ((x.dwHighDateTime as u64) << 32 | x.dwLowDateTime as u64) as i64;
            let start = v(&f[0]) / 10_000 - 11_644_473_600_000 + tz_minutes() * 60_000;
            Some((T(start), (v(&f[2]) + v(&f[3])) as f64 / 10_000.0))
        }
    }
}
/// this process: (CPU time in 100 ns, working set in bytes)
pub fn self_usage() -> (u64, u64) {
    use windows_sys::Win32::System::ProcessStatus::*;
    unsafe {
        let me = GetCurrentProcess();
        let mut f = [std::mem::zeroed::<FILETIME>(); 4];
        let [c, e, k, u] = &mut f;
        GetProcessTimes(me, c, e, k, u);
        let v = |x: &FILETIME| (x.dwHighDateTime as u64) << 32 | x.dwLowDateTime as u64;
        let mut m = std::mem::zeroed::<PROCESS_MEMORY_COUNTERS>();
        m.cb = std::mem::size_of_val(&m) as u32;
        GetProcessMemoryInfo(me, &mut m, m.cb);
        (v(&f[2]) + v(&f[3]), m.WorkingSetSize as u64)
    }
}
impl Drop for Proc {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}
/// every running process: id, parent id, exe name
pub fn processes() -> Vec<(u32, u32, String)> {
    let mut v = vec![];
    unsafe {
        let s = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if s == INVALID_HANDLE_VALUE {
            return v;
        }
        let mut e = std::mem::zeroed::<PROCESSENTRY32W>();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(s, &mut e);
        while more != 0 {
            v.push((e.th32ProcessID, e.th32ParentProcessID, from_wide(&e.szExeFile)));
            more = Process32NextW(s, &mut e);
        }
        CloseHandle(s);
    }
    v
}
/// a process name as .NET gives it (no .exe)
pub fn bare(n: &str) -> String {
    if n.len() > 4 && n.is_char_boundary(n.len() - 4) && n[n.len() - 4..].eq_ignore_ascii_case(".exe") {
        n[..n.len() - 4].into()
    } else {
        n.into()
    }
}

/// a named lock: the first process that makes it holds it until it ends
pub struct Mutex(HANDLE);
unsafe impl Send for Mutex {}
impl Mutex {
    /// (lock, true when this call made it)
    pub fn new(name: &str) -> (Option<Mutex>, bool) {
        unsafe {
            let h = CreateMutexW(std::ptr::null(), 1, wide(name).as_ptr());
            let e = GetLastError();
            if h.is_null() {
                return (None, false);
            }
            (Some(Mutex(h)), e != ERROR_ALREADY_EXISTS)
        }
    }
    /// waits for the lock itself (bus locks shared with other monitoring programs)
    pub fn wait(&self, ms: u32) -> bool {
        let r = unsafe { WaitForSingleObject(self.0, ms) };
        r == WAIT_OBJECT_0 || r == WAIT_ABANDONED
    }
    pub fn free(&self) {
        unsafe { ReleaseMutex(self.0) };
    }
    /// a shared lock made without taking it
    pub fn shared(name: &str) -> Option<Mutex> {
        let h = unsafe { CreateMutexW(std::ptr::null(), 0, wide(name).as_ptr()) };
        (!h.is_null()).then_some(Mutex(h))
    }
    pub fn exists(name: &str) -> bool {
        unsafe {
            let h = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, wide(name).as_ptr());
            if h.is_null() {
                return GetLastError() == ERROR_ACCESS_DENIED;
            }
            CloseHandle(h);
            true
        }
    }
}
impl Drop for Mutex {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

pub fn is_admin() -> bool {
    use windows_sys::Win32::Security::*;
    unsafe {
        let mut t = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut t) == 0 {
            return false;
        }
        let mut e = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut n = 0;
        let ok = GetTokenInformation(t, TokenElevation, &mut e as *mut _ as *mut _, 4, &mut n) != 0;
        CloseHandle(t);
        ok && e.TokenIsElevated != 0
    }
}
/// the name of this PC, as Windows puts it before the accounts it has itself
pub fn pc_name() -> String {
    let mut b = [0u16; 256];
    let mut n = b.len() as u32;
    let ok = unsafe { windows_sys::Win32::System::WindowsProgramming::GetComputerNameW(b.as_mut_ptr(), &mut n) };
    if ok != 0 { from_wide(&b) } else { String::new() }
}
fn sid_text(sid: *mut core::ffi::c_void) -> Option<String> {
    unsafe {
        let mut s = std::ptr::null_mut();
        if windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW(sid, &mut s) == 0 {
            return None;
        }
        let n = (0..).take_while(|i| *s.add(*i) != 0).count();
        let t = String::from_utf16_lossy(std::slice::from_raw_parts(s, n));
        LocalFree(s as _);
        Some(t)
    }
}
/// the SID of who runs this program
pub fn user_sid() -> Option<String> {
    use windows_sys::Win32::Security::*;
    unsafe {
        let mut t = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut t) == 0 {
            return None;
        }
        // TOKEN_USER and the SID behind it: 16 + 68 bytes at most
        let (mut b, mut n) = ([0u64; 16], 0);
        let ok = GetTokenInformation(t, TokenUser, b.as_mut_ptr() as _, std::mem::size_of_val(&b) as u32, &mut n) != 0;
        CloseHandle(t);
        if !ok {
            return None;
        }
        sid_text((*(b.as_ptr() as *const TOKEN_USER)).User.Sid)
    }
}
/// what Windows knows by this name: its SID, and what it is (SidTypeUser, SidTypeDomain ...)
pub fn account(name: &str) -> Option<(String, i32)> {
    use windows_sys::Win32::Security::LookupAccountNameW;
    // a SID takes 68 bytes at most
    let (mut sid, mut dom, mut kind) = ([0u64; 9], [0u16; 1024], 0);
    let (mut a, mut b) = (std::mem::size_of_val(&sid) as u32, dom.len() as u32);
    unsafe {
        if LookupAccountNameW(std::ptr::null(), wide(name).as_ptr(), sid.as_mut_ptr() as _, &mut a, dom.as_mut_ptr(), &mut b, &mut kind) == 0 {
            return None;
        }
        Some((sid_text(sid.as_mut_ptr() as _)?, kind))
    }
}
/// a security descriptor from its text; freed when dropped
struct Rules(*mut core::ffi::c_void);
impl Drop for Rules {
    fn drop(&mut self) {
        unsafe { LocalFree(self.0) };
    }
}
const DACL_AND_OWNER: u32 = windows_sys::Win32::Security::OWNER_SECURITY_INFORMATION | windows_sys::Win32::Security::DACL_SECURITY_INFORMATION;
fn rules(sddl: &str) -> Result<Rules, String> {
    use windows_sys::Win32::Security::Authorization::*;
    let mut d = std::ptr::null_mut();
    let ok = unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(wide(sddl).as_ptr(), SDDL_REVISION_1, &mut d, std::ptr::null_mut()) };
    if ok != 0 { Ok(Rules(d)) } else { Err(std::io::Error::last_os_error().to_string()) }
}
fn rules_text(d: *mut core::ffi::c_void) -> String {
    use windows_sys::Win32::Security::Authorization::*;
    unsafe {
        let (mut s, mut n) = (std::ptr::null_mut(), 0);
        if ConvertSecurityDescriptorToStringSecurityDescriptorW(d, SDDL_REVISION_1, DACL_AND_OWNER, &mut s, &mut n) == 0 {
            return String::new();
        }
        let t = String::from_utf16_lossy(std::slice::from_raw_parts(s, n as usize)).trim_end_matches('\0').to_string();
        LocalFree(s as _);
        t
    }
}
fn open_ruled(p: &std::path::Path, access: u32, share: u32, make: u32, flags: u32, d: Option<&Rules>) -> std::io::Result<std::fs::File> {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    let sa = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: d.map_or(std::ptr::null_mut(), |d| d.0), bInheritHandle: 0 };
    let h = unsafe { windows_sys::Win32::Storage::FileSystem::CreateFileW(wide(p).as_ptr(), access, share, &sa, make, flags, std::ptr::null_mut()) };
    if h == INVALID_HANDLE_VALUE { Err(std::io::Error::last_os_error()) } else { Ok(unsafe { std::fs::File::from_raw_handle(h) }) }
}
/// Admins and Windows itself may write, everybody on the PC may read; whoever owns a file in it gets nothing extra
const ADMIN_FOLDER: &str = "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)(A;OICI;RC;;;OW)";
/// The folder `p` that only admins can write, made when it is not there. Held open: nobody can rename it, or a folder above it,
/// until the handle is dropped. Err = one is there that was made by somebody else, or Windows cannot guard it
pub fn admin_folder(p: &std::path::Path) -> Result<std::fs::File, String> {
    guarded_folder(p, ADMIN_FOLDER)
}
fn guarded_folder(p: &std::path::Path, sddl: &str) -> Result<std::fs::File, String> {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Security::Authorization::*;
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    use windows_sys::Win32::Storage::FileSystem::*;
    let want = rules(sddl)?;
    let sa = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: want.0, bInheritHandle: 0 };
    unsafe {
        if CreateDirectoryW(wide(p).as_ptr(), &sa) == 0 && GetLastError() != ERROR_ALREADY_EXISTS {
            return Err(std::io::Error::last_os_error().to_string());
        }
    }
    let f = open_ruled(p, FILE_GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, None).map_err(|e| e.to_string())?;
    let a = f.metadata().map_err(|e| e.to_string())?.file_attributes();
    if a & FILE_ATTRIBUTE_DIRECTORY == 0 || a & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(format!("{} is no plain folder", p.display()));
    }
    let mut d = std::ptr::null_mut();
    let r = unsafe { GetSecurityInfo(f.as_raw_handle(), SE_FILE_OBJECT, DACL_AND_OWNER, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), &mut d) };
    if r != 0 {
        return Err(format!("Windows error {r}"));
    }
    let have = Rules(d);
    // Windows adds a flag of its own to the text ("AI")
    let plain = |t: String| t.replace("D:PAI(", "D:P(");
    let (have, want) = (plain(rules_text(have.0)), plain(rules_text(want.0)));
    if have.is_empty() || have != want {
        return Err(format!("{} is not guarded: {have}", p.display()));
    }
    Ok(f)
}
/// a file that one program at a time holds; with admin rights nobody else can even open it
pub fn admin_file(p: &std::path::Path) -> Result<std::fs::File, String> {
    use windows_sys::Win32::Storage::FileSystem::*;
    let d = if is_admin() { Some(rules("O:BAD:P(A;;FA;;;SY)(A;;FA;;;BA)")?) } else { None };
    open_ruled(p, FILE_GENERIC_READ | FILE_GENERIC_WRITE, 0, OPEN_ALWAYS, FILE_ATTRIBUTE_NORMAL, d.as_ref()).map_err(|e| e.to_string())
}
/// Some(true) = a battery (a laptop, or a UPS Windows lists as one); None = Windows does not say
pub fn battery() -> Option<bool> {
    unsafe {
        let mut s = std::mem::zeroed::<SYSTEM_POWER_STATUS>();
        if GetSystemPowerStatus(&mut s) == 0 || s.BatteryFlag == 255 {
            return None;
        }
        Some(s.BatteryFlag & 128 == 0)
    }
}
pub fn reg_key_exists(sub: &str) -> bool {
    unsafe {
        let mut k = std::ptr::null_mut();
        let ok = RegOpenKeyExW(HKEY_LOCAL_MACHINE, wide(sub).as_ptr(), 0, KEY_QUERY_VALUE, &mut k) == 0;
        if ok {
            RegCloseKey(k);
        }
        ok
    }
}
/// a text value under HKEY_LOCAL_MACHINE
pub fn reg_text(sub: &str, name: &str) -> Option<String> {
    let mut b = [0u16; 512];
    let mut n = std::mem::size_of_val(&b) as u32;
    let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, wide(sub).as_ptr(), wide(name).as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), b.as_mut_ptr() as *mut _, &mut n) };
    (r == 0).then(|| from_wide(&b))
}
/// The programs that use the microphone, the camera or a screen recording of Windows now, as Windows itself notes it for the
/// signed-in user. A program that is gone does not count, whatever its last note says
pub fn listens() -> Vec<String> {
    const STORE: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore";
    let subs = |path: &str| {
        let mut v = vec![];
        unsafe {
            let mut k = std::ptr::null_mut();
            if RegOpenKeyExW(HKEY_CURRENT_USER, wide(path).as_ptr(), 0, KEY_READ, &mut k) == 0 {
                let mut b = [0u16; 512];
                let mut n = b.len() as u32;
                while RegEnumKeyExW(k, v.len() as u32, b.as_mut_ptr(), &mut n, std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) == 0 {
                    v.push(String::from_utf16_lossy(&b[..n as usize]));
                    n = b.len() as u32;
                }
                RegCloseKey(k);
            }
        }
        v
    };
    let time = |path: &str, name: &str| {
        let (mut t, mut n) = (0u64, 8u32);
        (unsafe { RegGetValueW(HKEY_CURRENT_USER, wide(path).as_ptr(), wide(name).as_ptr(), RRF_RT_REG_QWORD, std::ptr::null_mut(), &mut t as *mut u64 as *mut _, &mut n) } == 0).then_some(t)
    };
    let mut v = vec![];
    let mut run: Option<Vec<String>> = None;
    for what in ["microphone", "webcam", "graphicsCaptureProgrammatic", "graphicsCaptureWithoutBorder"] {
        for own in ["", r"\NonPackaged"] {
            let at = format!(r"{STORE}\{what}{own}");
            for s in subs(&at) {
                let p = format!(r"{at}\{s}");
                if time(&p, "LastUsedTimeStart").is_none_or(|t| t == 0) || time(&p, "LastUsedTimeStop") != Some(0) {
                    continue;
                }
                let exe = s.rsplit('#').next().unwrap_or("").to_lowercase();
                let run = run.get_or_insert_with(|| processes().into_iter().map(|p| p.2.to_lowercase()).collect());
                if own.is_empty() || run.contains(&exe) {
                    v.push(s);
                }
            }
        }
    }
    v
}
/// (idle, all) CPU time of the whole PC so far
pub fn cpu_times() -> (u64, u64) {
    unsafe {
        let mut f = [std::mem::zeroed::<FILETIME>(); 3];
        let [i, k, u] = &mut f;
        GetSystemTimes(i, k, u);
        let v = |x: &FILETIME| (x.dwHighDateTime as u64) << 32 | x.dwLowDateTime as u64;
        (v(&f[0]), v(&f[1]) + v(&f[2]))
    }
}
/// the logical processors of each core (the first 64)
pub fn cores() -> Vec<Vec<usize>> {
    unsafe {
        let mut b = vec![std::mem::zeroed::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION>(); 512];
        let sz = std::mem::size_of::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION>();
        let mut n = (b.len() * sz) as u32;
        if GetLogicalProcessorInformation(b.as_mut_ptr(), &mut n) == 0 {
            return vec![];
        }
        b[..n as usize / sz].iter().filter(|x| x.Relationship == RelationProcessorCore).map(|x| (0..64).filter(|i| x.ProcessorMask >> i & 1 != 0).collect()).collect()
    }
}
/// ends the call another thread of this program waits in, when the driver lets it
pub fn cancel_io<T>(t: &std::thread::JoinHandle<T>) {
    unsafe { windows_sys::Win32::System::IO::CancelSynchronousIo(t.as_raw_handle() as HANDLE) };
}
/// a program on PATH
pub fn on_path(exe: &str) -> Option<String> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(exe)).find(|p| p.is_file()).map(|p| p.to_string_lossy().into_owned())
}
/// no error box when a part crashes: it would hold the crashed process open, fans and all
pub fn quiet_crashes() {
    use windows_sys::Win32::System::Diagnostics::Debug::*;
    unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX) };
}

/// Lets go of a console window made for this program alone (the scheduled task, a double-click): an empty black window that
/// ends the program when somebody closes it. A console shared with a shell stays
pub fn drop_own_console() {
    use windows_sys::Win32::System::Console::*;
    unsafe {
        let mut pids = [0u32; 2];
        if GetConsoleProcessList(pids.as_mut_ptr(), 2) != 1 || FreeConsole() == 0 {
            return;
        }
        // the console's handles are gone with it; output sent to a file or a pipe keeps its own
        for h in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            if windows_sys::Win32::Storage::FileSystem::GetFileType(GetStdHandle(h)) == 0 {
                SetStdHandle(h, std::ptr::null_mut());
            }
        }
    }
}

/// a program without a console writes to the one it was started from, unless its output goes somewhere already
pub fn use_parent_console() {
    use windows_sys::Win32::Storage::FileSystem::*;
    use windows_sys::Win32::System::Console::*;
    unsafe {
        if !GetStdHandle(STD_OUTPUT_HANDLE).is_null() || AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
            return;
        }
        let h = CreateFileW(wide("CONOUT$").as_ptr(), GENERIC_READ | GENERIC_WRITE, FILE_SHARE_WRITE | FILE_SHARE_READ, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut());
        if h != INVALID_HANDLE_VALUE {
            SetStdHandle(STD_OUTPUT_HANDLE, h);
            SetStdHandle(STD_ERROR_HANDLE, h);
        }
    }
}

// ---- sleep, sign-out, a closed window ----
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Session {
    Sleep,
    Resume,
    /// sign-out, shutdown, a closed console, Ctrl+C, a request to close
    End,
}
static ON_SESSION: std::sync::OnceLock<fn(Session)> = std::sync::OnceLock::new();
/// Calls `f` on a thread of its own when the PC goes to sleep, wakes up or ends the session. A program without a window hears of
/// none of it, so this makes one that is never shown. user32.dll is loaded for it only here: a program that has it is told
/// less by its console, and no other PC than one that needs this shall see a difference
pub fn watch_session(f: fn(Session)) -> Result<(), String> {
    if ON_SESSION.set(f).is_err() {
        return Ok(());
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new().stack_size(256 << 10).spawn(move || unsafe { session_window(&tx) }).map_err(|e| e.to_string())?;
    rx.recv_timeout(Duration::from_secs(5)).unwrap_or(Err("no answer from the window".into()))?;
    use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
    unsafe extern "system" fn console(_: u32) -> i32 {
        ON_SESSION.get().inspect(|f| f(Session::End));
        // and on with what Windows does then: the program ends
        0
    }
    unsafe { SetConsoleCtrlHandler(Some(console), 1) };
    Ok(())
}
type WndProc = unsafe extern "system" fn(HWND, u32, usize, isize) -> isize;
unsafe fn session_window(tx: &std::sync::mpsc::Sender<Result<(), String>>) {
    use windows_sys::Win32::System::LibraryLoader::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    static DEFAULT: std::sync::OnceLock<WndProc> = std::sync::OnceLock::new();
    unsafe extern "system" fn proc(h: HWND, m: u32, w: usize, l: isize) -> isize {
        let tell = |s| {
            ON_SESSION.get().inspect(|f| f(s));
        };
        match (m, w as u32) {
            (WM_POWERBROADCAST, PBT_APMSUSPEND) => tell(Session::Sleep),
            (WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND) => tell(Session::Resume),
            (WM_POWERBROADCAST | WM_QUERYENDSESSION, _) => {}
            (WM_ENDSESSION, w) => {
                if w != 0 {
                    tell(Session::End);
                }
                return 0;
            }
            (WM_CLOSE, _) => {
                tell(Session::End);
                return 0;
            }
            _ => return DEFAULT.get().map_or(0, |d| d(h, m, w, l)),
        }
        1
    }
    let made = (|| {
        let dll = LoadLibraryExW(wide("user32.dll").as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        let f = |n: &std::ffi::CStr| GetProcAddress(dll, n.as_ptr() as *const u8);
        type Raw = unsafe extern "system" fn() -> isize;
        let class: unsafe extern "system" fn(*const WNDCLASSW) -> u16 = std::mem::transmute::<Raw, _>(f(c"RegisterClassW")?);
        #[allow(clippy::type_complexity)]
        let make: unsafe extern "system" fn(u32, *const u16, *const u16, u32, i32, i32, i32, i32, HWND, isize, HMODULE, isize) -> HWND = std::mem::transmute::<Raw, _>(f(c"CreateWindowExW")?);
        let next: unsafe extern "system" fn(*mut MSG, HWND, u32, u32) -> i32 = std::mem::transmute::<Raw, _>(f(c"GetMessageW")?);
        let send: unsafe extern "system" fn(*const MSG) -> isize = std::mem::transmute::<Raw, _>(f(c"DispatchMessageW")?);
        let power: unsafe extern "system" fn(HWND, u32) -> isize = std::mem::transmute::<Raw, _>(f(c"RegisterSuspendResumeNotification")?);
        let _ = DEFAULT.set(std::mem::transmute::<Raw, WndProc>(f(c"DefWindowProcW")?));
        let (me, name) = (GetModuleHandleW(std::ptr::null()), wide("AutoFanCurveSession"));
        let mut c = std::mem::zeroed::<WNDCLASSW>();
        (c.lpfnWndProc, c.hInstance, c.lpszClassName) = (Some(proc as WndProc), me, name.as_ptr());
        class(&c);
        let h = make(WS_EX_TOOLWINDOW, name.as_ptr(), name.as_ptr(), WS_POPUP, 0, 0, 0, 0, std::ptr::null_mut(), 0, me, 0);
        // a laptop with Modern Standby tells only who asked for it that it goes to sleep
        (!h.is_null() && power(h, 0) != 0).then_some((next, send))
    })();
    let Some((next, send)) = made else {
        let _ = tx.send(Err(format!("no window for the messages of Windows (Windows error {})", GetLastError())));
        return;
    };
    let _ = tx.send(Ok(()));
    let mut m = std::mem::zeroed::<MSG>();
    while next(&mut m, std::ptr::null_mut(), 0, 0) > 0 {
        send(&m);
    }
}

// ---- HTTPS ----
/// GET over WinHTTP with a limit per step; Err says why. `max` bytes at most
pub fn https_get(url: &str, sec: u32, max: usize) -> Result<(u32, Vec<u8>), String> {
    get(url, sec, max, &Get::default(), &mut |_, _| true)
}
#[derive(Clone, Copy)]
pub struct Get {
    /// go where the answer points to (never from https to http)
    pub redirects: bool,
    /// the server's certificate must also hold with the roots of this PC alone, without the ones a user added for himself
    pub pc_roots: bool,
    /// http, and only to this PC itself (tests)
    pub local: bool,
}
impl Default for Get {
    fn default() -> Get {
        Get { redirects: true, pc_roots: false, local: false }
    }
}
/// `seen(bytes so far, bytes in all or 0)` false = given up
pub fn get(url: &str, sec: u32, max: usize, how: &Get, seen: &mut dyn FnMut(usize, usize) -> bool) -> Result<(u32, Vec<u8>), String> {
    struct H(*mut core::ffi::c_void);
    impl Drop for H {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { WinHttpCloseHandle(self.0) };
            }
        }
    }
    let err = |w: &str| format!("{w} failed (Windows error {})", unsafe { GetLastError() });
    let local = url.strip_prefix("http://127.0.0.1:").filter(|_| how.local);
    let (host, port, path) = match (url.strip_prefix("https://"), local) {
        (Some(r), _) => r.split_once('/').map(|(h, p)| (h, 443, format!("/{p}"))).unwrap_or((r, 443, "/".into())),
        (_, Some(r)) => r.split_once('/').and_then(|(n, p)| Some(("127.0.0.1", n.parse().ok()?, format!("/{p}")))).ok_or("not an address")?,
        _ => return Err("not an https address".into()),
    };
    unsafe {
        let s = H(WinHttpOpen(wide("auto-fan-curve").as_ptr(), if local.is_some() { WINHTTP_ACCESS_TYPE_NO_PROXY } else { WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY }, std::ptr::null(), std::ptr::null(), 0));
        if s.0.is_null() {
            return Err(err("open"));
        }
        let ms = (sec * 1000) as i32;
        WinHttpSetTimeouts(s.0, ms, ms, ms, ms);
        let c = H(WinHttpConnect(s.0, wide(host).as_ptr(), port, 0));
        let r = H(WinHttpOpenRequest(c.0, wide("GET").as_ptr(), wide(&path).as_ptr(), std::ptr::null(), std::ptr::null(), std::ptr::null(), if local.is_some() { 0 } else { WINHTTP_FLAG_SECURE }));
        if r.0.is_null() {
            return Err(err("request"));
        }
        if !how.redirects {
            let v = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
            if WinHttpSetOption(r.0, WINHTTP_OPTION_REDIRECT_POLICY, &v as *const _ as *const _, 4) == 0 {
                return Err(err("request"));
            }
        }
        if WinHttpSendRequest(r.0, std::ptr::null(), 0, std::ptr::null(), 0, 0, 0) == 0 || WinHttpReceiveResponse(r.0, std::ptr::null_mut()) == 0 {
            return Err(err("connection"));
        }
        // after a redirect it is another server that answers, with a certificate of its own
        if how.pc_roots && local.is_none() && !final_host(r.0).is_some_and(|h| pc_trusts(r.0, &h)) {
            return Err("the certificate of the server is not one this PC trusts".into());
        }
        let number = |what: u32| {
            let (mut v, mut n) = (0u32, 4u32);
            let ok = WinHttpQueryHeaders(r.0, what | WINHTTP_QUERY_FLAG_NUMBER, std::ptr::null(), &mut v as *mut _ as *mut _, &mut n, std::ptr::null_mut()) != 0;
            ok.then_some(v)
        };
        let code = number(WINHTTP_QUERY_STATUS_CODE).unwrap_or(0);
        let all = number(WINHTTP_QUERY_CONTENT_LENGTH).unwrap_or(0) as usize;
        let mut out = vec![];
        let mut b = vec![0u8; 16384];
        loop {
            let mut got = 0u32;
            if WinHttpReadData(r.0, b.as_mut_ptr() as *mut _, b.len() as u32, &mut got) == 0 {
                return Err(err("read"));
            }
            if got == 0 {
                break;
            }
            out.extend_from_slice(&b[..got as usize]);
            if out.len() > max {
                return Err("the answer is too large".into());
            }
            if !seen(out.len(), all) {
                return Err("it took too long".into());
            }
        }
        Ok((code, out))
    }
}
/// the server that gave the answer; None = not over https
unsafe fn final_host(request: *mut core::ffi::c_void) -> Option<String> {
    let mut b = vec![0u16; 8192];
    let mut n = (b.len() * 2) as u32;
    if WinHttpQueryOption(request, WINHTTP_OPTION_URL, b.as_mut_ptr() as *mut _, &mut n) == 0 {
        return None;
    }
    let u = String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(0)]);
    let h = u.strip_prefix("https://")?.split(['/', '?', '#']).next()?.trim_end_matches(":443").to_string();
    (!h.is_empty() && h.bytes().all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))).then_some(h)
}
/// does the server's certificate hold for `host` with the roots of the machine only?
unsafe fn pc_trusts(request: *mut core::ffi::c_void, host: &str) -> bool {
    use windows_sys::Win32::Security::Cryptography::*;
    let mut cert: *const CERT_CONTEXT = std::ptr::null();
    let mut n = std::mem::size_of_val(&cert) as u32;
    if WinHttpQueryOption(request, WINHTTP_OPTION_SERVER_CERT_CONTEXT, &mut cert as *mut _ as *mut _, &mut n) == 0 || cert.is_null() {
        return false;
    }
    let mut para = std::mem::zeroed::<CERT_CHAIN_PARA>();
    para.cbSize = std::mem::size_of_val(&para) as u32;
    let mut chain: *mut CERT_CHAIN_CONTEXT = std::ptr::null_mut();
    let mut ok = false;
    // HCCE_LOCAL_MACHINE
    let machine = 1 as HCERTCHAINENGINE;
    if CertGetCertificateChain(machine, cert, std::ptr::null(), (*cert).hCertStore, &para, 0, std::ptr::null(), &mut chain) != 0 {
        let mut name = wide(host);
        let mut ssl = std::mem::zeroed::<HTTPSPolicyCallbackData>();
        ssl.Anonymous.cbStruct = std::mem::size_of_val(&ssl) as u32;
        ssl.dwAuthType = AUTHTYPE_SERVER;
        ssl.pwszServerName = name.as_mut_ptr();
        let mut p = std::mem::zeroed::<CERT_CHAIN_POLICY_PARA>();
        p.cbSize = std::mem::size_of_val(&p) as u32;
        p.pvExtraPolicyPara = &mut ssl as *mut _ as *mut _;
        let mut st = std::mem::zeroed::<CERT_CHAIN_POLICY_STATUS>();
        st.cbSize = std::mem::size_of_val(&st) as u32;
        ok = CertVerifyCertificateChainPolicy(CERT_CHAIN_POLICY_SSL, chain, &p, &mut st) != 0 && st.dwError == 0;
        CertFreeCertificateChain(chain);
    }
    CertFreeCertificateContext(cert);
    ok
}
/// the SHA-256 in hex; "" = Windows could not work it out
pub fn sha256(b: &[u8]) -> String {
    use windows_sys::Win32::Security::Cryptography::*;
    let mut h = [0u8; 32];
    let r = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, std::ptr::null_mut(), 0, b.as_ptr(), b.len() as u32, h.as_mut_ptr(), 32) };
    if r == 0 { h.iter().map(|b| format!("{b:02x}")).collect() } else { String::new() }
}

/// a named shared memory block, read only (HWiNFO)
pub struct View {
    h: HANDLE,
    p: *const u8,
    n: usize,
}
impl View {
    pub fn open(name: &str) -> Option<View> {
        unsafe {
            let h = OpenFileMappingW(FILE_MAP_READ, 0, wide(name).as_ptr());
            if h.is_null() {
                return None;
            }
            let p = MapViewOfFile(h, FILE_MAP_READ, 0, 0, 0).Value as *const u8;
            let mut i = std::mem::zeroed::<MEMORY_BASIC_INFORMATION>();
            if p.is_null() || VirtualQuery(p as *const _, &mut i, std::mem::size_of_val(&i)) == 0 {
                CloseHandle(h);
                return None;
            }
            Some(View { h, p, n: i.RegionSize })
        }
    }
    pub fn bytes(&self, at: usize, n: usize) -> Option<Vec<u8>> {
        if at.checked_add(n)? > self.n {
            return None;
        }
        // another program writes here meanwhile: copied out, never borrowed
        Some((0..n).map(|i| unsafe { std::ptr::read_volatile(self.p.add(at + i)) }).collect())
    }
    pub fn u32(&self, at: usize) -> Option<u32> {
        self.bytes(at, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()))
    }
}
impl Drop for View {
    fn drop(&mut self) {
        unsafe {
            UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.p as *mut _ });
            CloseHandle(self.h);
        }
    }
}

#[cfg(test)]
mod update_tests {
    use super::*;
    /// the same rules as the real folder, but for an owner that a test may name: itself
    #[test]
    fn a_folder_somebody_else_made_is_not_taken() {
        let d = std::env::temp_dir().join(format!("fancurve-guard-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let e = guarded_folder(&d, ADMIN_FOLDER).unwrap_err();
        let owner = e.split_once("not guarded: O:").unwrap().1.split_once("D:").unwrap().0.to_string();
        let own = ADMIN_FOLDER.replacen("O:BA", &format!("O:{owner}"), 1);
        assert!(guarded_folder(&d, &own).is_err(), "the owner is right, who may write is not");
        let p = d.join("update");
        let h = guarded_folder(&p, &own).unwrap();
        assert!(std::fs::rename(&p, d.join("x")).is_err(), "held");
        assert!(guarded_folder(&p, &own).is_ok(), "the second time it is there already");
        assert!(guarded_folder(&p, ADMIN_FOLDER).is_err());
        if !is_admin() {
            assert!(std::fs::write(p.join("x"), "x").is_err(), "an ordinary program does not write there");
        }
        drop(h);
        let _ = std::fs::remove_dir(&p);
        let _ = std::fs::remove_dir_all(&d);
    }
    /// by hand only: the real server, the first bytes of a real release
    #[test]
    #[ignore]
    fn github_answers_and_its_certificates_hold() {
        let r = crate::update::newest().unwrap();
        let mut n = 0;
        let how = Get { redirects: true, pc_roots: true, local: false };
        let e = get(&r.url(), 20, 64 << 20, &how, &mut |b, all| {
            n = b;
            assert_eq!(all, r.size);
            false
        });
        assert_eq!((e, n > 0), (Err("it took too long".into()), true));
        let e = get(&r.url(), 20, 1000, &Get { redirects: false, ..how }, &mut |_, _| true).unwrap();
        assert_eq!(e.0, 302);
    }
}
