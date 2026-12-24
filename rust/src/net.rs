//! Numbers and dates the way the PowerShell script writes them (.NET Framework rules), so a setting, a log line and a
//! status file read the same from both programs.

/// digits of |x| rounded to 15 significant places, with the decimal exponent of the first digit
fn digits15(x: f64) -> (Vec<u8>, i32) {
    let s = format!("{:.14e}", x.abs());
    let (m, e) = s.split_once('e').unwrap();
    (m.bytes().filter(|b| *b != b'.').map(|b| b - b'0').collect(), e.parse().unwrap())
}

/// fixed notation: at least `min` and at most `max` decimals, half away from zero on the 15 significant digits
pub fn fixed(x: f64, min: usize, max: usize) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    let (d, e) = digits15(x);
    // int part digits then decimals, one digit past `max` decides the rounding
    let mut out: Vec<u8> = Vec::new();
    let at = |i: i32| -> u8 {
        if i < 0 || i as usize >= d.len() {
            0
        } else {
            d[i as usize]
        }
    };
    let int_len = (e + 1).max(1);
    let off = e + 1 - int_len; // 0, or negative for values under 1
    for i in 0..(int_len + max as i32) {
        out.push(at(i + off));
    }
    if at(int_len + max as i32 + off) >= 5 {
        let mut i = out.len();
        loop {
            if i == 0 {
                out.insert(0, 1);
                break;
            }
            i -= 1;
            if out[i] == 9 {
                out[i] = 0;
            } else {
                out[i] += 1;
                break;
            }
        }
    }
    let il = out.len() - max;
    let zero = out.iter().all(|c| *c == 0);
    let mut s = String::new();
    if x < 0.0 && !zero {
        s.push('-');
    }
    let mut started = false;
    for (i, c) in out[..il].iter().enumerate() {
        if *c != 0 || started || i == il - 1 {
            started = true;
            s.push((b'0' + c) as char);
        }
    }
    let mut dec: Vec<u8> = out[il..].to_vec();
    while dec.len() > min && dec.last() == Some(&0) {
        dec.pop();
    }
    if !dec.is_empty() {
        s.push('.');
        for c in dec {
            s.push((b'0' + c) as char);
        }
    }
    s
}

/// "N<d>": fixed decimals with thousands separators
pub fn n(x: f64, d: usize) -> String {
    let s = fixed(x, d, d);
    let (neg, body) = match s.strip_prefix('-') {
        Some(b) => (true, b.to_string()),
        None => (false, s),
    };
    let (i, f) = match body.split_once('.') {
        Some((i, f)) => (i.to_string(), format!(".{f}")),
        None => (body, String::new()),
    };
    let mut o = String::new();
    for (k, c) in i.chars().enumerate() {
        if k > 0 && (i.len() - k) % 3 == 0 {
            o.push(',');
        }
        o.push(c);
    }
    format!("{}{}{}", if neg { "-" } else { "" }, o, f)
}

/// "0.0"
pub fn f1(x: f64) -> String {
    fixed(x, 1, 1)
}
/// "0.#"
pub fn h1(x: f64) -> String {
    fixed(x, 0, 1)
}
/// "+0.#;-0.#;0"
pub fn signed(x: f64) -> String {
    let s = fixed(x.abs(), 0, 1);
    if s == "0" {
        "0".into()
    } else if x > 0.0 {
        format!("+{s}")
    } else {
        format!("-{s}")
    }
}
/// "+0;-0;0"
pub fn signed0(x: f64) -> String {
    let s = fixed(x.abs(), 0, 0);
    if s == "0" {
        "0".into()
    } else if x > 0.0 {
        format!("+{s}")
    } else {
        format!("-{s}")
    }
}

/// a double as [string]$d prints it (15 significant digits)
pub fn g(x: f64) -> String {
    if x == 0.0 {
        return "0".into();
    }
    if !x.is_finite() {
        return fixed(x, 0, 0);
    }
    let (mut d, e) = digits15(x);
    while d.len() > 1 && d.last() == Some(&0) {
        d.pop();
    }
    if e < -5 || e >= 15 {
        let mut s = String::new();
        if x < 0.0 {
            s.push('-');
        }
        s.push((b'0' + d[0]) as char);
        if d.len() > 1 {
            s.push('.');
            for c in &d[1..] {
                s.push((b'0' + c) as char);
            }
        }
        return format!("{s}E{}{:02}", if e < 0 { '-' } else { '+' }, e.abs());
    }
    fixed(x, 0, (d.len() as i32 - 1 - e).max(0) as usize)
}

/// [math]::Round(x): half to even
pub fn rint(x: f64) -> f64 {
    x.round_ties_even()
}
/// [math]::Round(x, d) (.NET Framework: scaled, half to even)
pub fn rd(x: f64, d: i32) -> f64 {
    let p = 10f64.powi(d);
    if x.abs() < 1e16 {
        (x * p).round_ties_even() / p
    } else {
        x
    }
}
/// [math]::Round(x, AwayFromZero)
pub fn away(x: f64) -> f64 {
    x.round()
}

/// local wall-clock time in milliseconds since 1970 (no zone: what Get-Date shows)
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub struct T(pub i64);

/// [datetime]::MinValue
pub const T_MIN: T = T(-62135596800000);

fn civil(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + if m <= 2 { 1 } else { 0 }, m, d)
}
fn days(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
}

impl T {
    pub fn from_parts(y: i64, mo: u32, d: u32, h: u32, mi: u32, s: u32, ms: u32) -> T {
        T((((days(y, mo, d) * 24 + h as i64) * 60 + mi as i64) * 60 + s as i64) * 1000 + ms as i64)
    }
    pub fn parts(self) -> (i64, u32, u32, u32, u32, u32, u32) {
        let day = self.0.div_euclid(86_400_000);
        let r = self.0.rem_euclid(86_400_000);
        let (y, m, d) = civil(day);
        (y, m, d, (r / 3_600_000) as u32, (r / 60_000 % 60) as u32, (r / 1000 % 60) as u32, (r % 1000) as u32)
    }
    /// yyyy-MM-dd HH:mm:ss
    pub fn log(self) -> String {
        let p = self.parts();
        format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", p.0, p.1, p.2, p.3, p.4, p.5)
    }
    /// yyyy-MM-ddTHH:mm:ss
    pub fn iso(self) -> String {
        self.log().replace(' ', "T")
    }
    pub fn hms(self) -> String {
        self.log()[11..].to_string()
    }
    pub fn date(self) -> String {
        self.log()[..10].to_string()
    }
    /// seconds from `o` to self
    pub fn since(self, o: T) -> f64 {
        (self.0 - o.0) as f64 / 1000.0
    }
    pub fn plus(self, sec: f64) -> T {
        T(self.0 + (sec * 1000.0).round() as i64)
    }
    pub fn midnight(self) -> T {
        T(self.0.div_euclid(86_400_000) * 86_400_000)
    }
    /// yyyy-MM-dd[T ]HH:mm:ss[.fff...] without a zone
    pub fn parse(s: &str) -> Option<T> {
        let s = s.trim();
        let b = s.as_bytes();
        if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || (b[10] != b'T' && b[10] != b' ') || b[13] != b':' || b[16] != b':' {
            return None;
        }
        let num = |r: std::ops::Range<usize>| s.get(r).filter(|x| x.bytes().all(|c| c.is_ascii_digit())).and_then(|x| x.parse::<u32>().ok());
        let (y, mo, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
        let (h, mi, se) = (num(11..13)?, num(14..16)?, num(17..19)?);
        if !(1..=12).contains(&mo) || d < 1 || d > dim(y as i64, mo) || h > 23 || mi > 59 || se > 59 {
            return None;
        }
        let mut ms = 0;
        let rest = &s[19..];
        if let Some(f) = rest.strip_prefix('.') {
            let f: String = f.chars().take_while(|c| c.is_ascii_digit()).chain("000".chars()).take(3).collect();
            ms = f.parse().unwrap_or(0);
        }
        Some(T::from_parts(y as i64, mo, d, h, mi, se, ms))
    }
}

pub fn dim(y: i64, m: u32) -> u32 {
    match m {
        2 => {
            if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 {
                29
            } else {
                28
            }
        }
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn formats() {
        assert_eq!(f1(66.25), "66.3");
        assert_eq!(f1(0.05), "0.1");
        assert_eq!(f1(-0.04), "0.0");
        assert_eq!(f1(99.95), "100.0");
        assert_eq!(h1(5.0), "5");
        assert_eq!(h1(0.5), "0.5");
        assert_eq!(n(1799.5, 0), "1,800");
        assert_eq!(n(12.0, 1), "12.0");
        assert_eq!(g(66.125), "66.125");
        assert_eq!(g(0.1 + 0.2), "0.3");
        assert_eq!(g(5000.0), "5000");
        assert_eq!(g(1e-7), "1E-07");
        assert_eq!(signed(-0.04), "0");
        assert_eq!(signed(-4.0), "-4");
        assert_eq!(rd(2.25, 1), 2.2);
        assert_eq!(fixed(0.5, 0, 0), "1");
    }
    #[test]
    fn dates() {
        let t = T::parse("2024-02-29T23:59:58").unwrap();
        assert_eq!(t.plus(2.0).log(), "2024-03-01 00:00:00");
        assert_eq!(T_MIN.log(), "0001-01-01 00:00:00");
        assert!(T::parse("2023-02-29T00:00:00").is_none());
    }
}
