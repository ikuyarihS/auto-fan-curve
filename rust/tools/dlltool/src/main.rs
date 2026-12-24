//! rustc's own dlltool.exe needs GNU `as`, which the Rust toolchain does not bring. This one writes the import library
//! itself: dlltool -d <def> -D <dll> -l <lib> ... ; put its folder first on PATH, as dlltool.exe. Build time only.
use implib::{Flavor, ImportLibrary, MachineType};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let a: Vec<String> = std::env::args().collect();
    let arg = |n: &str| a.iter().position(|x| x == n).and_then(|i| a.get(i + 1)).cloned().ok_or(format!("{n} is missing"));
    let mut def = std::fs::read_to_string(arg("-d")?)?;
    if !def.contains("LIBRARY") {
        def = format!("LIBRARY \"{}\"\n{def}", arg("-D")?);
    }
    let lib = ImportLibrary::new(&def, MachineType::AMD64, Flavor::Gnu)?;
    let mut out = std::io::Cursor::new(vec![]);
    lib.write_to(&mut out)?;
    let mut b = out.into_inner();
    // several crates bring a library for the same DLL. With one name for all their table heads the linker keeps one head
    // and leaves the others' entries unfilled (a crash at the first call), so each list of functions gets its own name
    let mut h = def.bytes().fold(0xcbf29ce484222325u64, |h, c| (h ^ c as u64).wrapping_mul(0x100000001b3));
    let mut tag = [0u8; 3];
    for t in &mut tag {
        *t = b"0123456789abcdefghijklmnopqrstuvwxyz"[(h % 36) as usize];
        h /= 36;
    }
    for i in 0..b.len().saturating_sub(6) {
        if b[i..].starts_with(b"_head_") || b[i..].starts_with(b"_iname") {
            b[i + 2..i + 5].copy_from_slice(&tag);
        }
    }
    std::fs::write(arg("-l")?, b)?;
    Ok(())
}
