//! The real PC: CPU temps, power and clocks through PawnIO, ITE Super I/O fan headers through PawnIO, NVIDIA and AMD GPU
//! temps through the driver's own library. Register numbers and the order of the accesses follow LibreHardwareMonitor
//! v0.9.6 (IT87XX, Amd17Cpu, IntelCpu, IsaBridgeGigabyteController), so the numbers and the
//! header names are the ones fan-curve.ps1 sees. As a port of LibreHardwareMonitor code this file is under the Mozilla
//! Public License 2.0 (http://mozilla.org/MPL/2.0/), Copyright (C) LibreHardwareMonitor and Contributors; the rest is MIT.
//!
//! Reading and writing are checked on one real board (Gigabyte, ITE IT8689E, Ryzen 7 7800X3D, RTX 5070), the other chips on none.
//! -Shadow is the first step on a real PC: it reads and logs, and `Ite::write` is never reached.

use crate::fanwrite::Permit;
use crate::hw::*;
use crate::win;
use std::path::Path;
use std::time::Instant;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::LibraryLoader::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::System::IO::DeviceIoControl;

// ---- PawnIO: a signed driver that runs signed modules (LGPL 2.1, https://pawnio.eu) ----
struct Pawn(HANDLE);
impl Drop for Pawn {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}
impl Pawn {
    fn load(here: &Path, module: &str) -> Result<Pawn, String> {
        let f = here.join("pawnio").join(module);
        let bin = std::fs::read(&f).map_err(|e| format!("{}: {e}", f.display()))?;
        unsafe {
            let n = win::wide(r"\\?\GLOBALROOT\Device\PawnIO");
            let h = CreateFileW(n.as_ptr(), GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut());
            if h == INVALID_HANDLE_VALUE {
                let e = GetLastError();
                return Err(if e == ERROR_ACCESS_DENIED { "PawnIO needs admin rights".into() } else { format!("PawnIO did not open (Windows error {e})") });
            }
            let p = Pawn(h);
            let mut n = 0;
            if DeviceIoControl(h, (41394 << 16) | (0x821 << 2), bin.as_ptr() as _, bin.len() as u32, std::ptr::null_mut(), 0, &mut n, std::ptr::null_mut()) == 0 {
                return Err(format!("PawnIO refused {module} (Windows error {})", GetLastError()));
            }
            Ok(p)
        }
    }
    fn call(&self, name: &str, input: &[u64], out: usize) -> Option<Vec<u64>> {
        let mut b = vec![0u8; 32 + input.len() * 8];
        b[..name.len()].copy_from_slice(name.as_bytes());
        for (i, v) in input.iter().enumerate() {
            b[32 + i * 8..40 + i * 8].copy_from_slice(&v.to_le_bytes());
        }
        let mut o = vec![0u64; out.max(1)];
        let mut n = 0;
        let ok = unsafe { DeviceIoControl(self.0, (41394 << 16) | (0x841 << 2), b.as_ptr() as _, b.len() as u32, o.as_mut_ptr() as _, (out * 8) as u32, &mut n, std::ptr::null_mut()) };
        (ok != 0).then_some(o)
    }
    fn one(&self, name: &str, input: u64) -> Option<u64> {
        self.call(name, &[input], 1).map(|v| v[0])
    }
}

// ---- the embedded controller of a ThinkPad ----
struct EcPorts(Pawn);
// a device handle: any thread may use it, and `ec::Ec` is used by one at a time
unsafe impl Send for EcPorts {}
impl crate::ec::Ports for EcPorts {
    fn inb(&self, port: u16) -> Option<u8> {
        self.0.one("ioctl_pio_read", port as u64).map(|v| v as u8)
    }
    fn outb(&self, port: u16, v: u8) -> bool {
        self.0.call("ioctl_pio_write", &[port as u64, v as u64], 0).is_some()
    }
}
/// only `ec::open` calls it, on a ThinkPad
pub fn open_ec(here: &Path) -> Result<crate::ec::Ec, String> {
    crate::ec::Ec::new(Box::new(EcPorts(Pawn::load(here, "LpcACPIEC.bin")?)), r"Global\Access_EC")
}

// ---- ITE Super I/O ----
/// the port accesses a chip needs; a test stands in for them
trait Port {
    fn inb(&self, port: u16) -> Option<u8>;
    fn outb(&self, port: u16, v: u8) -> bool;
}
struct Lpc(Pawn);
impl Port for Lpc {
    fn inb(&self, port: u16) -> Option<u8> {
        self.0.one("ioctl_pio_inb", port as u64).map(|v| v as u8)
    }
    fn outb(&self, port: u16, v: u8) -> bool {
        self.0.call("ioctl_pio_outb", &[port as u64, v as u64], 0).is_some()
    }
}
struct Chip {
    id: u16,
    name: &'static str,
    /// the group of names in boards.tsv
    group: &'static str,
    temps: usize,
    fans: usize,
    ctls: usize,
}
/// chips with an 8-bit PWM register beside the control register; any other one stays read by nobody here
const CHIPS: [Chip; 16] = [
    Chip { id: 0x8613, name: "ITE IT8613E", group: "B", temps: 4, fans: 5, ctls: 4 },
    Chip { id: 0x8620, name: "ITE IT8620E", group: "B", temps: 3, fans: 5, ctls: 5 },
    Chip { id: 0x8625, name: "ITE IT8625E", group: "B", temps: 3, fans: 6, ctls: 6 },
    Chip { id: 0x8628, name: "ITE IT8628E", group: "B", temps: 6, fans: 6, ctls: 6 },
    Chip { id: 0x8631, name: "ITE IT8631E", group: "B", temps: 2, fans: 2, ctls: 2 },
    Chip { id: 0x8638, name: "ITE IT8638E", group: "B", temps: 2, fans: 2, ctls: 2 },
    Chip { id: 0x8655, name: "ITE IT8655E", group: "B", temps: 6, fans: 3, ctls: 3 },
    Chip { id: 0x8665, name: "ITE IT8665E", group: "B", temps: 6, fans: 6, ctls: 6 },
    Chip { id: 0x8686, name: "ITE IT8686E", group: "B", temps: 6, fans: 6, ctls: 5 },
    Chip { id: 0x8688, name: "ITE IT8688E", group: "B", temps: 6, fans: 6, ctls: 5 },
    Chip { id: 0x8689, name: "ITE IT8689E", group: "B", temps: 6, fans: 6, ctls: 6 },
    Chip { id: 0x8696, name: "ITE IT8696E", group: "B", temps: 6, fans: 6, ctls: 6 },
    Chip { id: 0x8721, name: "ITE IT8721F", group: "B", temps: 3, fans: 5, ctls: 3 },
    Chip { id: 0x8728, name: "ITE IT8728F", group: "B", temps: 3, fans: 5, ctls: 3 },
    Chip { id: 0x8733, name: "ITE IT8791E/IT8792E/IT8795E", group: "C", temps: 3, fans: 3, ctls: 3 },
    Chip { id: 0x8695, name: "ITE IT87952E", group: "C", temps: 3, fans: 3, ctls: 3 },
];
const PWM_EXT: [u8; 6] = [0x63, 0x6b, 0x73, 0x7b, 0xa3, 0xab];
const MAIN_CTRL: u8 = 0x13;

struct Ite<P: Port> {
    chip: &'static Chip,
    port: P,
    base: u16,
    off: [bool; 6],
    /// the second chip of some Gigabyte boards has a fan controller of its own that must stand back while we write
    gigabyte: Option<std::path::PathBuf>,
}
impl<P: Port> Ite<P> {
    fn pwm(&self) -> [u8; 6] {
        match self.chip.id {
            0x8665 | 0x8625 => [0x15, 0x16, 0x17, 0x1e, 0x1f, 0x92],
            _ => [0x15, 0x16, 0x17, 0x7f, 0xa7, 0xaf],
        }
    }
    fn r(&self, reg: u8) -> Option<u8> {
        if !self.port.outb(self.base + 5, reg) {
            return None;
        }
        let v = self.port.inb(self.base + 6)?;
        // the register number reads back, else another program moved it in between
        (self.port.inb(self.base + 5)? == reg || self.chip.id == 0x8688).then_some(v)
    }
    fn w(&self, reg: u8, v: u8) -> Result<(), String> {
        if self.port.outb(self.base + 5, reg) && self.port.outb(self.base + 6, v) {
            let _ = self.port.inb(self.base + 5);
            return Ok(());
        }
        Err(format!("{}: register {reg:#x} not written", self.chip.name))
    }
    fn rr(&self, reg: u8) -> Result<u8, String> {
        self.r(reg).ok_or(format!("{}: register {reg:#x} not readable", self.chip.name))
    }
    fn init(&mut self) -> bool {
        if !matches!(self.r(0x58), Some(0x90 | 0x7f)) {
            return false;
        }
        let id = self.chip.id;
        if self.r(0).is_none_or(|c| c & 0x10 == 0 && id != 0x8655 && id != 0x8665) {
            return false;
        }
        let Some(m) = self.r(0x0c) else { return false };
        if self.chip.fans >= 5 {
            self.off[3] = m & 0x10 == 0;
            self.off[4] = m & 0x20 == 0;
        }
        if self.chip.fans >= 6 {
            self.off[5] = if id == 0x8665 { self.r(0x0b).is_some_and(|m| m & 8 == 0) } else { m & 4 == 0 };
        }
        true
    }
    fn update(&self, s: &mut [Sensor]) {
        // sleep can leave another bank selected
        if matches!(self.chip.id, 0x8655 | 0x8665) {
            if let Some(b) = self.r(6) {
                let _ = self.w(6, b & 0x9f);
            }
        }
        let alt = matches!(self.chip.id, 0x8665 | 0x8625);
        let lo = [0x0d, 0x0e, 0x0f, 0x80, 0x82, if alt { 0x93 } else { 0x4c }];
        let hi = [0x18, 0x19, 0x1a, 0x81, 0x83, if alt { 0x94 } else { 0x4d }];
        for x in s {
            let i = x.index as usize;
            match x.kind {
                Kind::Temperature => {
                    if let Some(v) = self.r(0x29 + i as u8) {
                        x.value = (1..127).contains(&v).then_some(v as f64);
                    }
                }
                Kind::Fan if !self.off[i] => {
                    if let (Some(a), Some(b)) = (self.r(lo[i]), self.r(hi[i])) {
                        x.value = match (b as u32) << 8 | a as u32 {
                            0..=0x3f => None,
                            0xffff => Some(0.0),
                            c => Some((1.35e6f32 / (c * 2) as f32) as f64),
                        };
                    }
                }
                _ => {}
            }
        }
    }
    fn held(&self, i: usize) -> Option<f64> {
        if self.r(self.pwm()[i])? & 0x80 != 0 {
            return None;
        }
        self.r(PWM_EXT[i]).map(|v| (v as f64 * 100.0 / 255.0).round())
    }
    /// [control register, PWM register, main control register, Gigabyte controller on (2 = none)]
    fn read_default(&self, i: usize) -> Result<Vec<u8>, String> {
        let gb = match &self.gigabyte {
            Some(d) => Gigabyte::open(d).and_then(|g| g.enabled()).map(|e| e as u8).unwrap_or(2),
            None => 2,
        };
        Ok(vec![self.rr(self.pwm()[i])?, self.rr(PWM_EXT[i])?, self.rr(MAIN_CTRL)?, gb])
    }
    fn write(&self, i: usize, what: &Do) -> Result<(), String> {
        let bit = 1u8 << i;
        match what {
            Do::Percent(p) => {
                if let Some(g) = self.gigabyte.as_ref().and_then(|d| Gigabyte::open(d)) {
                    g.enable(false)?;
                }
                let c = self.rr(self.pwm()[i])?;
                if i < 3 {
                    let m = self.rr(MAIN_CTRL)?;
                    if m & bit == 0 {
                        self.w(MAIN_CTRL, m | bit)?;
                    }
                }
                self.w(self.pwm()[i], if self.chip.id == 0x8689 { 0x7f } else { c & 0x7f })?;
                self.w(PWM_EXT[i], (*p as f32 * 2.55) as u8)
            }
            Do::Default(d) => {
                let [c, e, m, gb] = d[..] else { return Err("the kept registers are not readable".into()) };
                self.w(self.pwm()[i], c)?;
                if i < 3 {
                    let now = self.rr(MAIN_CTRL)?;
                    if (now ^ m) & bit != 0 {
                        self.w(MAIN_CTRL, now ^ bit)?;
                    }
                }
                self.w(PWM_EXT[i], e)?;
                if self.r(self.pwm()[i]).is_some_and(|x| x & 0x80 != c & 0x80) {
                    return Err(format!("{}: the control did not go back to the board", self.chip.name));
                }
                if let (1, Some(g)) = (gb, self.gigabyte.as_ref().and_then(|d| Gigabyte::open(d))) {
                    g.enable(true)?;
                }
                Ok(())
            }
        }
    }
}

/// the fan controller in the second ITE chip of some Gigabyte boards, reached over the ISA bridge; opened only to write
struct Gigabyte(Pawn);
impl Gigabyte {
    const REG: u64 = 0x947;
    fn open(here: &Path) -> Option<Gigabyte> {
        let g = Gigabyte(Pawn::load(here, "IsaBridgeEc.bin").ok()?);
        let m = g.0.call("ioctl_find_superio_mmio", &[], 6)?;
        (m[0] != 0 || m[3] != 0).then_some(g)
    }
    fn with<R>(&self, f: impl FnOnce() -> Option<R>) -> Option<R> {
        self.0.call("ioctl_map_superio_mmio", &[], 0)?;
        let r = self.0.call("ioctl_iomem_mmio_set_state", &[2], 0).and_then(|_| f());
        self.0.call("ioctl_iomem_mmio_set_state", &[-1i64 as u64], 0);
        self.0.call("ioctl_unmap_superio_mmio", &[], 0);
        r
    }
    fn read(&self) -> Option<u8> {
        self.0.call("ioctl_access_superio_mmio", &[1, Self::REG, 1, 0, 0], 1).map(|v| v[0] as u8).filter(|v| *v != 0xff)
    }
    fn enabled(&self) -> Option<bool> {
        self.with(|| self.read()).map(|v| v != 0)
    }
    fn enable(&self, on: bool) -> Result<(), String> {
        let r = self.with(|| {
            // 0xff: this board has no such controller
            let Some(v) = self.read() else { return Some(false) };
            if (v != 0) == on {
                return Some(false);
            }
            self.0.call("ioctl_access_superio_mmio", &[1, Self::REG, 1, 1, on as u64], 1).map(|_| true)
        });
        match r {
            Some(true) => std::thread::sleep(std::time::Duration::from_millis(500)),
            Some(false) => {}
            None => return Err("the Gigabyte fan controller did not answer".into()),
        }
        Ok(())
    }
}

/// (index, name) lists of a board: temps, fans, controls
type Names = [Vec<(i32, String)>; 3];
fn board_names(maker: &str, board: &str, c: &Chip) -> Names {
    let mut any = None;
    for l in include_str!("boards.tsv").lines().filter(|l| !l.starts_with('#')) {
        let f: Vec<&str> = l.split('\t').collect();
        let [mk, bd, g, t, fa, ct] = f[..] else { continue };
        if g != c.group || mk != maker {
            continue;
        }
        let list = |s: &str| s.split(';').filter_map(|x| x.split_once('=')).filter_map(|(i, n)| Some((i.parse().ok()?, n.to_string()))).collect();
        let hit = [list(t), list(fa), list(ct)];
        if bd.eq_ignore_ascii_case(board) {
            return hit;
        }
        if bd == "*" {
            any = Some(hit);
        }
    }
    any.unwrap_or_else(|| [("Temperature", c.temps), ("Fan", c.fans), ("Fan", c.ctls)].map(|(n, k)| (0..k as i32).map(|i| (i, format!("{n} #{}", i + 1))).collect()))
}
fn maker(s: &str) -> &'static str {
    let l = s.to_lowercase();
    [("gigabyte", "Gigabyte"), ("asus", "ASUS"), ("asrock", "ASRock"), ("micro-star", "MSI"), ("msi", "MSI"), ("biostar", "Biostar"), ("dfi", "DFI"), ("elitegroup", "ECS"), ("ecs", "ECS"), ("evga", "EVGA"), ("shuttle", "Shuttle"), ("epox", "EPoX"), ("abit", "Abit"), ("intel", "Intel")]
        .iter()
        .find(|x| l.starts_with(x.0))
        .map(|x| x.1)
        .unwrap_or("*")
}
pub fn bios(key: &str) -> String {
    win::reg_text(r"HARDWARE\DESCRIPTION\System\BIOS", key).unwrap_or_default().trim().to_string()
}
fn find_ite(here: &Path, isa: &win::Mutex) -> Vec<(Ite<Lpc>, Vec<Sensor>)> {
    let mut v = vec![];
    let (mk, bd) = (maker(&bios("BaseBoardManufacturer")), bios("BaseBoardProduct"));
    for (slot, reg) in [(0u64, 0x2eu16), (1, 0x4e)] {
        let Ok(p) = Pawn::load(here, "LpcIO.bin") else { break };
        if !isa.wait(200) {
            continue;
        }
        let r = (|| {
            p.call("ioctl_select_slot", &[slot], 0)?;
            let io = Lpc(p);
            let word = |r: u8| io.0.one("ioctl_superio_inw", r as u64).map(|v| v as u16);
            // a second chip left open by the firmware is read as it is: entering it again confuses it
            let mut id = if reg == 0x4e { word(0x20).filter(|i| *i != 0 && *i != 0xffff) } else { None };
            if id.is_none() {
                for b in [0x87, 0x01, 0x55, if reg == 0x4e { 0xaa } else { 0x55 }] {
                    io.outb(reg, b);
                }
                id = word(0x20);
            }
            let chip = CHIPS.iter().find(|c| Some(c.id) == id);
            let mut out = None;
            if let Some(chip) = chip {
                io.0.call("ioctl_find_bars", &[], 0);
                io.0.call("ioctl_superio_outb", &[7, 4], 0);
                let a = word(0x60);
                std::thread::sleep(std::time::Duration::from_millis(1));
                out = a.filter(|a| word(0x60) == Some(*a) && *a >= 0x100 && a & 0xf007 == 0).map(|a| (chip, a));
                // the shared memory device is on: the chip may run a Gigabyte fan controller
                io.0.call("ioctl_superio_outb", &[7, 0xf], 0);
            }
            let smfi = io.0.one("ioctl_superio_inb", 0x30).unwrap_or(0) != 0;
            // the chip at 0x4e is never closed again: some boards stop answering there
            if reg != 0x4e {
                io.0.call("ioctl_superio_outb", &[2, 2], 0);
            }
            let (chip, base) = out?;
            let mut c = Ite { chip, port: io, base, off: [false; 6], gigabyte: (reg == 0x4e && mk == "Gigabyte" && chip.group == "C" && smfi).then(|| here.to_path_buf()) };
            c.init().then_some(c)
        })();
        isa.free();
        if let Some(c) = r {
            let n = board_names(mk, &bd, c.chip);
            let mut s = vec![];
            for (list, (kind, max)) in n.into_iter().zip([(Kind::Temperature, c.chip.temps), (Kind::Fan, c.chip.fans), (Kind::Control, c.chip.ctls)]) {
                s.extend(list.into_iter().filter(|x| (x.0 as usize) < max).map(|(index, name)| Sensor { kind, name, index, value: None }));
            }
            v.push((c, s));
        }
    }
    v
}

// ---- CPU ----
struct Cpu {
    msr: Option<Pawn>,
    amd: bool,
    model: u32,
    family: u32,
    offset: f64,
    pci: Option<win::Mutex>,
    energy: Option<(u32, Instant)>,
    /// per logical processor: aperf, mperf, when
    perf: Vec<Option<(u64, u64, Instant)>>,
    cores: Vec<Vec<usize>>,
    times: (u64, u64),
}
fn cpuid(l: u32) -> [u32; 4] {
    #[allow(unused_unsafe)]
    let r = unsafe { core::arch::x86_64::__cpuid(l) };
    [r.eax, r.ebx, r.ecx, r.edx]
}
fn cpu_name() -> String {
    let mut b = vec![];
    for l in 0x8000_0002..=0x8000_0004u32 {
        for r in cpuid(l) {
            b.extend_from_slice(&r.to_le_bytes());
        }
    }
    let s = String::from_utf8_lossy(&b).split('\0').next().unwrap_or("").replace("(R)", "").replace("(TM)", "").replace("CPU", "");
    let s = s.split(" with ").next().unwrap_or("").split('@').next().unwrap_or("").replace("Processor", "");
    s.split_whitespace().filter(|w| !w.ends_with("-Core")).collect::<Vec<_>>().join(" ")
}
fn on_cpu<R>(i: usize, f: impl FnOnce() -> R) -> R {
    unsafe {
        let old = SetThreadAffinityMask(GetCurrentThread(), 1usize << i);
        let r = f();
        if old != 0 {
            SetThreadAffinityMask(GetCurrentThread(), old);
        }
        r
    }
}
impl Cpu {
    fn open(here: &Path) -> (Cpu, String, Option<String>) {
        let v = cpuid(0);
        let amd = v[1] == 0x6874_7541; // "Auth"
        let a = cpuid(1)[0];
        let mut family = a >> 8 & 0xf;
        let mut model = a >> 4 & 0xf;
        if family == 0xf {
            family += a >> 20 & 0xff;
        }
        if family >= 6 {
            model |= a >> 12 & 0xf0;
        }
        let name = cpu_name();
        let offset = [("1600X", -20.0), ("1700X", -20.0), ("1800X", -20.0), ("Threadripper 19", -27.0), ("Threadripper 29", -27.0), ("2700X", -10.0)].iter().find(|x| amd && name.contains(x.0)).map(|x| x.1).unwrap_or(0.0);
        let mut c = Cpu { msr: None, amd, model, family, offset, pci: win::Mutex::shared(r"Global\Access_PCI"), energy: None, perf: vec![None; 64], cores: win::cores(), times: win::cpu_times() };
        c.cores.truncate(64);
        let e = match Pawn::load(here, c.module()) {
            Ok(p) => {
                c.msr = Some(p);
                None
            }
            Err(e) => Some(e),
        };
        (c, name, e)
    }
    fn module(&self) -> &'static str {
        if self.amd { "AMDFamily17.bin" } else { "IntelMSR.bin" }
    }
    fn rd(&self, r: u32) -> Option<u64> {
        self.msr.as_ref()?.one("ioctl_read_msr", r as u64)
    }
    fn smn(&self, a: u32) -> Option<u32> {
        self.msr.as_ref()?.one("ioctl_read_smn", a as u64).map(|v| v as u32)
    }
    fn update(&mut self, s: &mut Vec<Sensor>) {
        let mut out: Vec<(Kind, String, Option<f64>)> = vec![];
        let t = win::cpu_times();
        let (idle, all) = (t.0.wrapping_sub(self.times.0), t.1.wrapping_sub(self.times.1));
        if all > 0 {
            self.times = t;
            out.push((Kind::Load, "CPU Total".into(), Some((100.0 * (1.0 - idle as f64 / all as f64)).clamp(0.0, 100.0))));
        }
        if self.amd {
            self.amd_temps(&mut out);
        } else {
            self.intel_temps(&mut out);
        }
        let (unit, pkg) = if self.amd { (0xC001_0299, 0xC001_029B) } else { (0x606, 0x611) };
        if let (Some(u), Some(e)) = (self.rd(unit), self.rd(pkg)) {
            let (e, now) = (e as u32, Instant::now());
            if let Some((p, at)) = self.energy.replace((e, now)) {
                let sec = now.duration_since(at).as_secs_f64();
                if sec > 0.05 {
                    let w = 0.5f64.powi((u >> 8 & 0x1f) as i32) * e.wrapping_sub(p) as f64 / sec;
                    out.push((Kind::Power, if self.amd { "Package" } else { "CPU Package" }.into(), Some(w as f32 as f64)));
                }
            }
        }
        self.clocks(&mut out);
        *s = out.into_iter().enumerate().map(|(i, (kind, name, value))| Sensor { kind, name, index: i as i32, value }).collect();
    }
    fn amd_temps(&mut self, out: &mut Vec<(Kind, String, Option<f64>)>) {
        if !self.pci.as_ref().is_none_or(|p| p.wait(50)) {
            return;
        }
        if let Some(t) = self.smn(0x59800).filter(|t| *t != 0 && *t != u32::MAX) {
            let mut c = (t >> 21) as f64 * 0.125;
            if t & 0x80000 != 0 {
                c -= 49.0;
            }
            if self.offset < 0.0 {
                out.push((Kind::Temperature, "Core (Tctl)".into(), Some(c)));
                out.push((Kind::Temperature, "Core (Tdie)".into(), Some(c + self.offset)));
            } else {
                out.push((Kind::Temperature, "Core (Tctl/Tdie)".into(), Some(c)));
            }
        }
        let base = match self.model {
            0x61 | 0x44 => 0x59b08,
            0x31 | 0x71 | 0x21 => 0x59954,
            _ => 0,
        };
        let mut ccd = vec![];
        for i in 0..if base == 0 { 0 } else { 8 } {
            let r = self.smn(base + i * 4).unwrap_or(0) & 0xfff;
            let c = r as f64 * 0.125 - 305.0;
            if r > 0 && c < 125.0 {
                out.push((Kind::Temperature, format!("CCD{} (Tdie)", i + 1), Some(c)));
                ccd.push(c);
            }
        }
        if ccd.len() > 1 {
            out.push((Kind::Temperature, "CCDs Max (Tdie)".into(), ccd.iter().copied().reduce(f64::max)));
            out.push((Kind::Temperature, "CCDs Average (Tdie)".into(), Some(ccd.iter().sum::<f64>() / ccd.len() as f64)));
        }
        if let Some(p) = &self.pci {
            p.free();
        }
    }
    fn intel_temps(&mut self, out: &mut Vec<(Kind, String, Option<f64>)>) {
        let tj = self.rd(0x1a2).map(|v| (v >> 16 & 0xff) as f64).filter(|t| *t >= 60.0).unwrap_or(100.0);
        // valid bit 31, degrees under the limit in 22:16
        let read = |v: u64| (v & 0x8000_0000 != 0).then(|| tj - (v >> 16 & 0x7f) as f64);
        if let Some(t) = self.rd(0x1b1).and_then(read) {
            out.push((Kind::Temperature, "CPU Package".into(), Some(t)));
        }
        let v: Vec<f64> = self.cores.iter().filter_map(|c| on_cpu(c[0], || self.rd(0x19c)).and_then(read)).collect();
        for (i, t) in v.iter().enumerate() {
            out.push((Kind::Temperature, format!("CPU Core #{}", i + 1), Some(*t)));
        }
        if let Some(m) = v.iter().copied().reduce(f64::max) {
            out.push((Kind::Temperature, "Core Max".into(), Some(m)));
            out.push((Kind::Temperature, "Core Average".into(), Some(v.iter().sum::<f64>() / v.len() as f64)));
        }
    }
    fn clocks(&mut self, out: &mut Vec<(Kind, String, Option<f64>)>) {
        if self.msr.is_none() {
            return;
        }
        let (mp, ap) = if self.amd { (0xC000_00E7, 0xC000_00E8) } else { (0xe7, 0xe8) };
        let mut eff = vec![];
        let mut raw = vec![];
        for (n, c) in self.cores.clone().iter().enumerate() {
            let mut e = vec![];
            for (k, &t) in c.iter().enumerate() {
                let (m, a, p) = on_cpu(t, || (self.rd(mp), self.rd(ap), if k == 0 { self.rd(if self.amd { 0xC001_0293 } else { 0x198 }) } else { None }));
                let (Some(m), Some(a)) = (m, a) else { continue };
                let now = Instant::now();
                let was = self.perf[t].replace((a, m, now));
                let (da, dm, us) = match was {
                    Some((a0, m0, t0)) if a > a0 && m > m0 => ((a - a0) as f64, (m - m0) as f64, now.duration_since(t0).as_micros() as f64),
                    _ => continue,
                };
                if us <= 0.0 || da > 20e9 || dm > 20e9 {
                    continue;
                }
                e.push((da / us).round());
                if let Some(p) = p {
                    let mut c = if !self.amd {
                        (p >> 8 & 0xff) as f64 * 100.0
                    } else if self.family == 0x1a {
                        (p & 0xfff) as f64 * 5.0
                    } else {
                        (p & 0xff) as f64 / ((p >> 8 & 0x3f) as f64).max(1.0) * 200.0
                    };
                    if self.amd && da < dm {
                        c *= da / dm;
                    }
                    out.push((Kind::Clock, format!("{}Core #{}", if self.amd { "" } else { "CPU " }, n + 1), Some(c.round())));
                    raw.push(c);
                }
            }
            if !e.is_empty() {
                let m = e.iter().sum::<f64>() / e.len() as f64;
                out.push((Kind::Clock, format!("Core #{} (Effective)", n + 1), Some(m)));
                eff.push(m);
            }
        }
        for (n, v) in [("Cores (Average)", raw), ("Cores (Average Effective)", eff)] {
            if !v.is_empty() {
                out.push((Kind::Clock, n.into(), Some((v.iter().sum::<f64>() / v.len() as f64).round())));
            }
        }
    }
}

// ---- GPU, through the driver's own library ----
type Raw = *mut core::ffi::c_void;
unsafe fn sym(dll: HMODULE, name: &str) -> Option<unsafe extern "system" fn() -> isize> {
    GetProcAddress(dll, format!("{name}\0").as_ptr())
}
unsafe fn system_dll(n: &str) -> Option<HMODULE> {
    let h = LoadLibraryExW(win::wide(n).as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
    (!h.is_null()).then_some(h)
}
struct Nv {
    settings: unsafe extern "C" fn(Raw, u32, *mut [u32; 17]) -> i32,
    sensors: Option<unsafe extern "C" fn(Raw, *mut [u32; 42]) -> i32>,
    load: Option<unsafe extern "C" fn(Raw, *mut [u32; 18]) -> i32>,
}
struct NvGpu {
    h: Raw,
    mask: u32,
    name: String,
}
fn nv_open() -> Option<(Nv, Vec<NvGpu>)> {
    unsafe {
        let d = system_dll("nvapi64.dll")?;
        let q: unsafe extern "C" fn(u32) -> *const core::ffi::c_void = std::mem::transmute(sym(d, "nvapi_QueryInterface")?);
        let f = |id: u32| Some(q(id)).filter(|p| !p.is_null());
        let init: unsafe extern "C" fn() -> i32 = std::mem::transmute(f(0x0150E828)?);
        if init() != 0 {
            return None;
        }
        let list: unsafe extern "C" fn(*mut Raw, *mut u32) -> i32 = std::mem::transmute(f(0xE5AC921F)?);
        let mut hs = [std::ptr::null_mut(); 64];
        let mut n = 0;
        if list(hs.as_mut_ptr(), &mut n) != 0 {
            return None;
        }
        let nv = Nv {
            settings: std::mem::transmute::<*const core::ffi::c_void, unsafe extern "C" fn(Raw, u32, *mut [u32; 17]) -> i32>(f(0xE3640A56)?),
            sensors: f(0x65FE3AAD).map(|p| std::mem::transmute::<*const core::ffi::c_void, unsafe extern "C" fn(Raw, *mut [u32; 42]) -> i32>(p)),
            load: f(0x60DED2ED).map(|p| std::mem::transmute::<*const core::ffi::c_void, unsafe extern "C" fn(Raw, *mut [u32; 18]) -> i32>(p)),
        };
        let mut v = vec![];
        for h in &hs[..(n as usize).min(64)] {
            let mut nm = [0u8; 64];
            if let Some(p) = f(0xCEEE8E9F) {
                let name: unsafe extern "C" fn(Raw, *mut u8) -> i32 = std::mem::transmute(p);
                name(*h, nm.as_mut_ptr());
            }
            let nm = String::from_utf8_lossy(&nm).split('\0').next().unwrap_or("").trim().to_string();
            let mut mask = 0;
            for b in 0..32 {
                if nv.sensors.is_none_or(|s| s(*h, &mut sens(1 << b)) != 0) {
                    break;
                }
                mask |= 1 << b;
            }
            v.push(NvGpu { h: *h, mask, name: if nm.to_uppercase().starts_with("NVIDIA") { nm } else { format!("NVIDIA {nm}") } });
        }
        Some((nv, v))
    }
}
/// NvThermalSensors: version, mask, 8 reserved, 32 temps in 1/256 C
fn sens(mask: u32) -> [u32; 42] {
    let mut a = [0; 42];
    a[0] = 42 * 4 | 2 << 16;
    a[1] = mask;
    a
}
fn nv_update(nv: &Nv, g: &NvGpu, s: &mut Vec<Sensor>) {
    let mut v: Vec<(Kind, &str, f64)> = vec![];
    unsafe {
        // version, count, 3 x (controller, min, max, current, target); target 1 = the GPU
        let mut t = [0u32; 17];
        t[0] = 17 * 4 | 2 << 16;
        let mut core = None;
        if (nv.settings)(g.h, 15, &mut t) == 0 {
            core = (0..t[1].min(3) as usize).find(|i| t[2 + i * 5 + 4] == 1).map(|i| t[2 + i * 5 + 3] as i32 as f64);
        }
        let mut a = sens(g.mask);
        let (mut hot, mut mem) = (0.0, 0.0);
        if g.mask != 0 && nv.sensors.is_some_and(|f| f(g.h, &mut a) == 0) {
            let at = |i: usize| a[10 + i] as i32 as f64 / 256.0;
            let up = g.name.to_uppercase();
            if up.starts_with("NVIDIA GEFORCE RTX 50") {
                core = Some(at(1)).filter(|c| *c > 0.0).or(core);
                mem = at(2);
            } else {
                hot = at(1);
                mem = at(if up.starts_with("NVIDIA GEFORCE RTX 40") { 7 } else { 9 });
            }
        }
        v.extend(core.map(|c| (Kind::Temperature, "GPU Core", c)));
        for (n, t) in [("GPU Hot Spot", hot), ("GPU Memory Junction", mem)] {
            if t != 0.0 {
                v.push((Kind::Temperature, n, t));
            }
        }
        // version, flags, 8 x (present, percent); the first is the graphics engine
        let mut l = [0u32; 18];
        l[0] = 18 * 4 | 1 << 16;
        if nv.load.is_some_and(|f| f(g.h, &mut l) == 0) && l[2] & 1 != 0 {
            v.push((Kind::Load, "GPU Core", l[3] as f64));
        }
    }
    *s = v.into_iter().enumerate().map(|(i, (kind, n, value))| Sensor { kind, name: n.into(), index: i as i32, value: Some(value) }).collect();
}
struct Adl {
    ctx: Raw,
    pmlog: unsafe extern "C" fn(Raw, i32, *mut [i32; 513]) -> i32,
    ids: Vec<i32>,
}
unsafe extern "C" fn adl_alloc(n: i32) -> Raw {
    use windows_sys::Win32::System::Memory::*;
    HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, n.max(0) as usize)
}
fn adl_open() -> Option<Adl> {
    unsafe {
        let d = system_dll("atiadlxx.dll")?;
        let make: unsafe extern "C" fn(unsafe extern "C" fn(i32) -> Raw, i32, *mut Raw) -> i32 = std::mem::transmute(sym(d, "ADL2_Main_Control_Create")?);
        let count: unsafe extern "C" fn(Raw, *mut i32) -> i32 = std::mem::transmute(sym(d, "ADL2_Adapter_NumberOfAdapters_Get")?);
        let pmlog: unsafe extern "C" fn(Raw, i32, *mut [i32; 513]) -> i32 = std::mem::transmute(sym(d, "ADL2_New_QueryPMLogData_Get")?);
        let mut ctx = std::ptr::null_mut();
        let mut n = 0;
        if make(adl_alloc, 1, &mut ctx) != 0 || count(ctx, &mut n) != 0 {
            return None;
        }
        // several adapters are one GPU's outputs: the first that answers stands for it
        let id = (0..n.min(64)).find(|i| {
            let mut b = [0i32; 513];
            pmlog(ctx, *i, &mut b) == 0 && b[1 + 8 * 2] != 0
        })?;
        Some(Adl { ctx, pmlog, ids: vec![id] })
    }
}

// ---- the machine ----
enum Part {
    Cpu(Box<Cpu>),
    Nv(usize),
    Amd(usize),
    Ite(Box<Ite<Lpc>>),
}
struct Real {
    nodes: Vec<Node>,
    parts: Vec<Part>,
    nv: Option<(Nv, Vec<NvGpu>)>,
    adl: Option<Adl>,
    isa: Option<win::Mutex>,
}

/// the fan chips alone, no sensor read: a hand-back never waits for a driver that hangs
pub fn open_fans(here: &Path) -> Result<Box<dyn Machine>, String> {
    let mut m = Real { nodes: vec![], parts: vec![], nv: None, adl: None, isa: win::Mutex::shared(r"Global\Access_ISABUS.HTP.Method") };
    m.add_chips(here);
    if m.nodes.is_empty() {
        return Err("no fan chip opened".into());
    }
    Ok(Box::new(m))
}
/// the CPU alone, for a look at its temp
pub fn open_cpu(here: &Path) -> Result<Box<dyn Machine>, String> {
    let (c, name, err) = Cpu::open(here);
    match err {
        Some(e) => Err(e),
        None => Ok(Box::new(Real { nodes: vec![Node { ty: Ty::Cpu, name, sensors: vec![] }], parts: vec![Part::Cpu(Box::new(c))], nv: None, adl: None, isa: None })),
    }
}
pub fn open(board: bool, here: &Path) -> Result<Box<dyn Machine>, String> {
    let mut m = Real { nodes: vec![], parts: vec![], nv: nv_open(), adl: None, isa: win::Mutex::shared(r"Global\Access_ISABUS.HTP.Method") };
    let (c, name, err) = Cpu::open(here);
    m.nodes.push(Node { ty: Ty::Cpu, name, sensors: vec![] });
    m.parts.push(Part::Cpu(Box::new(c)));
    for (i, g) in m.nv.iter().flat_map(|n| n.1.iter().enumerate()) {
        m.nodes.push(Node { ty: Ty::GpuNvidia, name: g.name.clone(), sensors: vec![] });
        m.parts.push(Part::Nv(i));
    }
    if m.nv.is_none() {
        m.adl = adl_open();
        for i in 0..m.adl.as_ref().map(|a| a.ids.len()).unwrap_or(0) {
            m.nodes.push(Node { ty: Ty::GpuAmd, name: "AMD Radeon".into(), sensors: vec![] });
            m.parts.push(Part::Amd(i));
        }
    }
    if board {
        m.add_chips(here);
    }
    for i in 0..m.nodes.len() {
        m.update(i);
    }
    // without the driver there is still the GPU (its own library); with neither there is nothing to read
    match err {
        Some(e) if m.nodes.len() == 1 => Err(e),
        _ => Ok(Box::new(m)),
    }
}
impl Real {
    fn add_chips(&mut self, here: &Path) {
        let Some(isa) = self.isa.as_ref() else { return };
        for (c, sensors) in find_ite(here, isa) {
            self.nodes.push(Node { ty: Ty::SuperIO, name: c.chip.name.into(), sensors });
            self.parts.push(Part::Ite(Box::new(c)));
        }
    }
    fn ite<R>(&mut self, at: At, f: impl FnOnce(&Ite<Lpc>, usize) -> Result<R, String>) -> Result<R, String> {
        let (Some(Part::Ite(c)), Some(s), Some(isa)) = (self.parts.get(at.0), self.nodes.get(at.0).and_then(|n| n.sensors.get(at.1)), self.isa.as_ref()) else { return Err("not a fan header".into()) };
        if s.kind != Kind::Control || s.index as usize >= c.chip.ctls {
            return Err("not a fan control".into());
        }
        if !isa.wait(500) {
            return Err("another program holds the board's bus".into());
        }
        let r = f(c, s.index as usize);
        isa.free();
        r
    }
}
impl Machine for Real {
    fn nodes(&self) -> &[Node] {
        &self.nodes
    }
    fn cpu_shut(&self) -> bool {
        self.parts.iter().any(|p| matches!(p, Part::Cpu(c) if c.msr.is_none()))
    }
    fn open_cpu(&mut self, here: &Path) -> Result<(), String> {
        for p in &mut self.parts {
            if let Part::Cpu(c) = p {
                if c.msr.is_none() {
                    c.msr = Some(Pawn::load(here, c.module())?);
                }
            }
        }
        Ok(())
    }
    fn update(&mut self, i: usize) {
        let s = &mut self.nodes[i].sensors;
        match &mut self.parts[i] {
            Part::Cpu(c) => c.update(s),
            Part::Nv(k) => {
                if let Some((nv, g)) = &self.nv {
                    nv_update(nv, &g[*k], s);
                }
            }
            Part::Amd(k) => {
                if let Some(a) = &self.adl {
                    let mut b = [0i32; 513];
                    s.clear();
                    if unsafe { (a.pmlog)(a.ctx, a.ids[*k], &mut b) } == 0 {
                        for (kind, n, x) in [(Kind::Temperature, "GPU Core", 8), (Kind::Temperature, "GPU Hot Spot", 27), (Kind::Load, "GPU Core", 19)] {
                            if b[1 + x * 2] != 0 {
                                s.push(Sensor { kind, name: n.into(), index: x as i32, value: Some(b[2 + x * 2] as f64) });
                            }
                        }
                    }
                }
            }
            Part::Ite(c) => {
                if let Some(isa) = self.isa.as_ref().filter(|m| m.wait(50)) {
                    c.update(s);
                    isa.free();
                }
            }
        }
    }
    fn held(&mut self, at: At) -> Option<f64> {
        self.ite(at, |c, i| Ok(c.held(i))).ok().flatten()
    }
    fn read_default(&mut self, at: At) -> Result<Vec<u8>, String> {
        self.ite(at, |c, i| c.read_default(i))
    }
    fn write(&mut self, at: At, what: &Do, _p: Permit) -> Result<Option<String>, String> {
        self.ite(at, |c, i| c.write(i, what)).map(|_| None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// an ITE chip in memory: 256 registers behind the address and data ports
    struct Mem(RefCell<(u8, [u8; 256], Vec<u8>)>);
    impl Port for Mem {
        fn inb(&self, p: u16) -> Option<u8> {
            let m = self.0.borrow();
            Some(if p == 0xa45 { m.0 } else { m.1[m.0 as usize] })
        }
        fn outb(&self, p: u16, v: u8) -> bool {
            let mut m = self.0.borrow_mut();
            if p == 0xa45 {
                m.0 = v;
            } else {
                let r = m.0;
                m.1[r as usize] = v;
                m.2.push(r);
            }
            true
        }
    }
    fn it8689() -> Ite<Mem> {
        let mut r = [0u8; 256];
        for (a, v) in [(0x58, 0x90), (0, 0x10), (0x0c, 0x34), (0x2b, 55), (0x29, 0x80), (0x0e, 0x46), (0x19, 0x02), (0x13, 0x07), (0x15, 0xa2), (0x16, 0xa1), (0x63, 0x40), (0x6b, 0x55), (0x7f, 0x80), (0xab, 0x30), (0xaf, 0x83)] {
            r[a] = v;
        }
        let mut c = Ite { chip: CHIPS.iter().find(|c| c.id == 0x8689).unwrap(), port: Mem(RefCell::new((0, r, vec![]))), base: 0xa40, off: [false; 6], gigabyte: None };
        assert!(c.init());
        c
    }
    #[test]
    fn ite_reads_and_hands_back() {
        let c = it8689();
        let s = |kind, index| Sensor { kind, name: String::new(), index, value: None };
        let mut v = [s(Kind::Temperature, 2), s(Kind::Temperature, 0), s(Kind::Fan, 1), s(Kind::Fan, 0)];
        c.update(&mut v);
        assert_eq!(v[0].value, Some(55.0));
        assert_eq!(v[1].value, None); // 0x80 = no sensor
        assert_eq!(v[2].value.unwrap().round(), 1160.0);
        assert_eq!(v[3].value, None);
        assert!(c.port.0.borrow().2.is_empty(), "reading wrote a register");
        // headers 0 (with a main control bit) and 5 (without): set, held, handed back exactly
        let before = c.port.0.borrow().1;
        for i in [0, 1, 5] {
            assert_eq!(c.held(i), None);
            let d = c.read_default(i).unwrap();
            c.write(i, &Do::Percent(60.0)).unwrap();
            assert_eq!(c.held(i), Some(60.0));
            c.write(i, &Do::Default(d)).unwrap();
            assert_eq!(c.held(i), None);
        }
        assert_eq!(before, c.port.0.borrow().1);
        // only the registers of those headers were ever written
        let mut w = c.port.0.borrow().2.clone();
        w.sort();
        w.dedup();
        assert_eq!(w, [0x15, 0x16, 0x63, 0x6b, 0xab, 0xaf]);
    }
    #[test]
    fn names_as_in_lhm() {
        let c = CHIPS.iter().find(|c| c.id == 0x8689).unwrap();
        let n = board_names("Gigabyte", "B650 AORUS ELITE AX", c);
        assert_eq!(n[2][4], (4, "System Fan #4 / Pump".to_string()));
        assert_eq!(board_names("*", "?", c)[1][0].1, "Fan #1");
        assert_eq!(maker("Gigabyte Technology Co., Ltd."), "Gigabyte");
        // every pump of the table is one by name
        for l in include_str!("boards.tsv").lines().filter(|l| l.to_lowercase().contains("pump")) {
            assert!(crate::fanwrite::pump_name(l));
        }
    }
}
