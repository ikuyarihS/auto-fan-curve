//! A zip read from memory: stored and deflated entries, sizes and CRC checked. Windows has a reader only inside its shell.

/// (path with '/', content) of every file; a folder has no entry. Err when anything about the archive is not as it should be
pub fn read(z: &[u8], max: usize) -> Result<Vec<(String, Vec<u8>)>, String> {
    let bad = |w: &str| format!("the zip is broken ({w})");
    let u16 = |at: usize| z.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize).ok_or_else(|| bad("it ends too early"));
    let u32 = |at: usize| z.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize).ok_or_else(|| bad("it ends too early"));
    let end = (0..=z.len().saturating_sub(22)).rev().take(65_558).find(|&i| z[i..].starts_with(b"PK\x05\x06")).ok_or_else(|| bad("no list of files"))?;
    let (n, mut at) = (u16(end + 10)?, u32(end + 16)?);
    let (mut v, mut all) = (vec![], 0usize);
    for _ in 0..n {
        if u32(at)? != 0x0201_4b50 {
            return Err(bad("its list of files"));
        }
        let (flags, how, crc, packed, size) = (u16(at + 8)?, u16(at + 10)?, u32(at + 16)?, u32(at + 20)?, u32(at + 24)?);
        let (nl, xl, cl, head) = (u16(at + 28)?, u16(at + 30)?, u16(at + 32)?, u32(at + 42)?);
        let name = z.get(at + 46..at + 46 + nl).and_then(|b| std::str::from_utf8(b).ok()).ok_or_else(|| bad("a file name"))?.replace('\\', "/");
        at += 46 + nl + xl + cl;
        if name.ends_with('/') {
            continue;
        }
        if flags & 1 != 0 {
            return Err(bad("a file is locked by a password"));
        }
        all = all.saturating_add(size);
        if all > max {
            return Err(bad("it is too large"));
        }
        if u32(head)? != 0x0403_4b50 {
            return Err(bad("a file's head"));
        }
        let from = head + 30 + u16(head + 26)? + u16(head + 28)?;
        let data = z.get(from..from.saturating_add(packed)).ok_or_else(|| bad("it ends too early"))?;
        let out = match how {
            0 => data.to_vec(),
            8 => inflate(data, size).ok_or_else(|| bad(&format!("{name} does not unpack")))?,
            _ => return Err(bad("an unknown way to pack")),
        };
        if out.len() != size || crc32(&out) as usize != crc {
            return Err(bad(&format!("{name} does not add up")));
        }
        v.push((name, out));
    }
    // Windows makes one file of two such names
    let mut names: Vec<String> = v.iter().map(|f| f.0.to_lowercase()).collect();
    names.sort();
    match names.windows(2).find(|n| n[0] == n[1]) {
        Some(n) => Err(bad(&format!("{} is in it twice", n[0]))),
        None => Ok(v),
    }
}
pub fn crc32(b: &[u8]) -> u32 {
    let mut t = [0u32; 256];
    for (i, e) in t.iter_mut().enumerate() {
        *e = (0..8).fold(i as u32, |c, _| if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 });
    }
    !b.iter().fold(!0u32, |c, x| t[((c ^ *x as u32) & 255) as usize] ^ (c >> 8))
}

/// None = broken, or not `size` bytes
fn inflate(data: &[u8], size: usize) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut out = vec![];
    flate2::read::DeflateDecoder::new(data).take(size as u64 + 1).read_to_end(&mut out).ok()?;
    (out.len() == size).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// written by Python's zipfile: a.txt stored "hello", d/b.txt deflated "abcabcabc..." (300 bytes)
    pub fn sample() -> Vec<u8> {
        let mut z = vec![];
        let mut dir = vec![];
        let long: Vec<u8> = b"abc".iter().cycle().take(300).copied().collect();
        // one fixed block: a, b, c, then a copy of 297 bytes from 3 back
        let packed: &[u8] = &[0x4b, 0x4c, 0x4a, 0x4e, 0x1c, 0x45, 0xc4, 0x21, 0x00];
        for (name, how, data, plain) in [("a.txt", 0u16, &b"hello"[..], &b"hello"[..]), ("d\\b.txt", 8, packed, &long[..])] {
            let at = z.len() as u32;
            let mut h = vec![20u8, 0, 0, 0];
            h.extend(how.to_le_bytes());
            h.extend([0; 4]);
            h.extend(crc32(plain).to_le_bytes());
            h.extend((data.len() as u32).to_le_bytes());
            h.extend((plain.len() as u32).to_le_bytes());
            h.extend((name.len() as u16).to_le_bytes());
            h.extend([0, 0]);
            z.extend(b"PK\x03\x04");
            z.extend(&h);
            z.extend(name.as_bytes());
            z.extend(data);
            dir.extend(b"PK\x01\x02\x14\x00");
            dir.extend(&h);
            dir.extend([0; 10]);
            dir.extend(at.to_le_bytes());
            dir.extend(name.as_bytes());
        }
        let at = z.len() as u32;
        z.extend(&dir);
        z.extend(b"PK\x05\x06\0\0\0\0\x02\0\x02\0");
        z.extend((dir.len() as u32).to_le_bytes());
        z.extend(at.to_le_bytes());
        z.extend([0, 0]);
        z
    }
    #[test]
    fn a_whole_zip_is_read_and_a_broken_one_never() {
        let z = sample();
        let v = read(&z, 1 << 20).unwrap();
        assert_eq!(v.iter().map(|f| (f.0.as_str(), f.1.len())).collect::<Vec<_>>(), [("a.txt", 5), ("d/b.txt", 300)]);
        assert!(v[1].1.starts_with(b"abcabc") && v[1].1.ends_with(b"abc"));
        assert!(read(&z, 100).is_err(), "too large");
        // cut anywhere, or one byte of a file changed: never read as whole
        for n in 0..z.len() {
            assert!(read(&z[..n], 1 << 20).is_err(), "cut at {n}");
        }
        for at in [36, 79, 82] {
            let mut b = z.clone();
            b[at] ^= 0x10;
            assert!(read(&b, 1 << 20).is_err(), "byte {at}");
        }
    }
}
