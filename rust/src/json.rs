//! A small JSON value that keeps key order and number text, reads what Windows PowerShell's ConvertFrom-Json reads
//! (names match in any case, single quotes and bare names allowed) and answers the script's own questions about a value.

use crate::net;

#[derive(Clone, Debug, PartialEq, Default)]
pub enum J {
    #[default]
    Null,
    Bool(bool),
    /// the value and its text as written
    Num(f64, String),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

static NULL: J = J::Null;

impl From<f64> for J {
    fn from(v: f64) -> J {
        if v.is_finite() {
            J::Num(v, short(v))
        } else {
            J::Null
        }
    }
}
impl From<i64> for J {
    fn from(v: i64) -> J {
        J::Num(v as f64, v.to_string())
    }
}
impl From<i32> for J {
    fn from(v: i32) -> J {
        (v as i64).into()
    }
}
impl From<bool> for J {
    fn from(v: bool) -> J {
        J::Bool(v)
    }
}
impl From<&str> for J {
    fn from(v: &str) -> J {
        J::Str(v.into())
    }
}
impl From<String> for J {
    fn from(v: String) -> J {
        J::Str(v)
    }
}
impl From<&String> for J {
    fn from(v: &String) -> J {
        J::Str(v.clone())
    }
}
impl<T: Into<J>> From<Option<T>> for J {
    fn from(v: Option<T>) -> J {
        v.map(Into::into).unwrap_or(J::Null)
    }
}
impl From<Vec<J>> for J {
    fn from(v: Vec<J>) -> J {
        J::Arr(v)
    }
}

/// shortest text that reads back as the same number
fn short(v: f64) -> String {
    if v == v.trunc() && v.abs() < 1e15 {
        return format!("{}", v as i64);
    }
    format!("{v}")
}

#[macro_export]
macro_rules! obj {
    ($($k:expr => $v:expr),* $(,)?) => { $crate::json::J::Obj(vec![$(($k.to_string(), $crate::json::J::from($v))),*]) };
}

impl J {
    pub fn get(&self, k: &str) -> &J {
        if let J::Obj(v) = self {
            for (n, x) in v {
                if n.eq_ignore_ascii_case(k) {
                    return x;
                }
            }
        }
        &NULL
    }
    pub fn has(&self, k: &str) -> bool {
        matches!(self, J::Obj(v) if v.iter().any(|(n, _)| n.eq_ignore_ascii_case(k)))
    }
    pub fn set(&mut self, k: &str, val: J) {
        if let J::Obj(v) = self {
            for (n, x) in v.iter_mut() {
                if n.eq_ignore_ascii_case(k) {
                    *x = val;
                    return;
                }
            }
            v.push((k.to_string(), val));
        }
    }
    pub fn remove(&mut self, k: &str) {
        if let J::Obj(v) = self {
            v.retain(|(n, _)| !n.eq_ignore_ascii_case(k));
        }
    }
    pub fn is_null(&self) -> bool {
        matches!(self, J::Null)
    }
    pub fn is_obj(&self) -> bool {
        matches!(self, J::Obj(_))
    }
    pub fn is_arr(&self) -> bool {
        matches!(self, J::Arr(_))
    }
    pub fn entries(&self) -> &[(String, J)] {
        if let J::Obj(v) = self {
            v
        } else {
            &[]
        }
    }
    /// @($x) without null entries
    pub fn items(&self) -> Vec<&J> {
        match self {
            J::Null => vec![],
            J::Arr(v) => v.iter().filter(|x| !x.is_null()).collect(),
            x => vec![x],
        }
    }
    pub fn arr(&self) -> &[J] {
        if let J::Arr(v) = self {
            v
        } else {
            &[]
        }
    }
    /// a real number (Test-IsNum)
    pub fn num(&self) -> Option<f64> {
        if let J::Num(v, _) = self {
            Some(*v)
        } else {
            None
        }
    }
    pub fn str(&self) -> Option<&str> {
        if let J::Str(s) = self {
            Some(s)
        } else {
            None
        }
    }
    pub fn bool(&self) -> Option<bool> {
        if let J::Bool(b) = self {
            Some(*b)
        } else {
            None
        }
    }
    /// [double]$x: numbers, booleans and number text convert, anything else does not
    pub fn dbl(&self) -> Option<f64> {
        match self {
            J::Num(v, _) => Some(*v),
            J::Bool(b) => Some(*b as i32 as f64),
            J::Str(s) => {
                let t = s.trim();
                if t.is_empty() {
                    return Some(0.0);
                }
                if !t.bytes().all(|c| c.is_ascii_digit() || b"+-.eE,".contains(&c)) {
                    return None;
                }
                t.replace(',', "").parse().ok()
            }
            J::Arr(v) if v.len() == 1 => None,
            _ => None,
        }
    }
    /// [string]$x
    pub fn text(&self) -> String {
        match self {
            J::Null => String::new(),
            J::Bool(b) => if *b { "True" } else { "False" }.into(),
            J::Num(v, raw) => {
                if raw.contains(['e', 'E']) || raw.len() > 28 {
                    net::g(*v)
                } else {
                    raw.clone()
                }
            }
            J::Str(s) => s.clone(),
            J::Arr(v) => v.iter().map(|x| x.text()).collect::<Vec<_>>().join(" "),
            J::Obj(v) => format!("@{{{}}}", v.iter().map(|(k, x)| format!("{k}={}", x.text())).collect::<Vec<_>>().join("; ")),
        }
    }
    /// PowerShell's if ($x)
    pub fn truthy(&self) -> bool {
        match self {
            J::Null => false,
            J::Bool(b) => *b,
            J::Num(v, _) => *v != 0.0,
            J::Str(s) => !s.is_empty(),
            J::Arr(v) => match v.len() {
                0 => false,
                1 => v[0].truthy(),
                _ => true,
            },
            J::Obj(_) => true,
        }
    }

    pub fn parse(text: &str) -> Result<J, String> {
        let t: Vec<char> = text.trim_start_matches('\u{feff}').chars().collect();
        let mut p = P { t, i: 0 };
        p.ws();
        if p.i >= p.t.len() {
            return Err("the file is empty".into());
        }
        let v = p.val(0)?;
        p.ws();
        if p.i < p.t.len() {
            return Err(format!("Invalid JSON: extra text at {}", p.i));
        }
        Ok(v)
    }
    pub fn compact(&self) -> String {
        let mut o = String::new();
        self.write(&mut o, None);
        o
    }
    pub fn pretty(&self) -> String {
        let mut o = String::new();
        self.write(&mut o, Some(0));
        o
    }
    fn write(&self, o: &mut String, ind: Option<usize>) {
        let nl = |o: &mut String, n: usize| {
            o.push_str("\r\n");
            for _ in 0..n {
                o.push_str("  ");
            }
        };
        match self {
            J::Null => o.push_str("null"),
            J::Bool(b) => o.push_str(if *b { "true" } else { "false" }),
            J::Num(_, raw) => o.push_str(raw),
            J::Str(s) => quote(o, s),
            J::Arr(v) => {
                // a list of plain values stays on one line
                let flat = ind.is_none() || v.iter().all(|x| !matches!(x, J::Arr(_) | J::Obj(_)));
                o.push('[');
                for (i, x) in v.iter().enumerate() {
                    if i > 0 {
                        o.push(',');
                        if flat && ind.is_some() {
                            o.push(' ');
                        }
                    }
                    if !flat {
                        nl(o, ind.unwrap() + 1);
                    }
                    x.write(o, ind.map(|n| n + 1));
                }
                if !flat && !v.is_empty() {
                    nl(o, ind.unwrap());
                }
                o.push(']');
            }
            J::Obj(v) => {
                o.push('{');
                for (i, (k, x)) in v.iter().enumerate() {
                    if i > 0 {
                        o.push(',');
                    }
                    if let Some(n) = ind {
                        nl(o, n + 1);
                    }
                    quote(o, k);
                    o.push(':');
                    if ind.is_some() {
                        o.push(' ');
                    }
                    x.write(o, ind.map(|n| n + 1));
                }
                if let (Some(n), false) = (ind, v.is_empty()) {
                    nl(o, n);
                }
                o.push('}');
            }
        }
    }
}

fn quote(o: &mut String, s: &str) {
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
}

struct P {
    t: Vec<char>,
    i: usize,
}
impl P {
    fn ws(&mut self) {
        while self.i < self.t.len() && self.t[self.i].is_whitespace() {
            self.i += 1;
        }
    }
    fn next(&mut self) -> Option<char> {
        self.ws();
        let c = self.t.get(self.i).copied();
        if c.is_some() {
            self.i += 1;
        }
        c
    }
    fn bad<T>(&self, what: &str) -> Result<T, String> {
        Err(format!("Invalid JSON: {what} at {}", self.i))
    }
    fn val(&mut self, depth: usize) -> Result<J, String> {
        if depth > 100 {
            return self.bad("nested too deep");
        }
        self.ws();
        match self.t.get(self.i) {
            None => self.bad("the text ends too early"),
            Some('{') => {
                self.i += 1;
                let mut v: Vec<(String, J)> = vec![];
                loop {
                    self.ws();
                    match self.t.get(self.i) {
                        None => return self.bad("the object is not closed"),
                        Some('}') if v.is_empty() => {
                            self.i += 1;
                            return Ok(J::Obj(v));
                        }
                        _ => {}
                    }
                    let k = match self.t[self.i] {
                        '"' | '\'' => self.string()?,
                        _ => {
                            let w = self.word();
                            if w.is_empty() {
                                return self.bad("a name is missing");
                            }
                            w
                        }
                    };
                    if self.next() != Some(':') {
                        return self.bad("':' is missing");
                    }
                    let x = self.val(depth + 1)?;
                    if let Some(p) = v.iter().position(|(n, _)| *n == k) {
                        v[p].1 = x;
                    } else if v.iter().any(|(n, _)| n.eq_ignore_ascii_case(&k)) {
                        return Err(format!("the keys '{k}' differ only in case"));
                    } else {
                        v.push((k, x));
                    }
                    match self.next() {
                        Some('}') => return Ok(J::Obj(v)),
                        Some(',') => {}
                        _ => return self.bad("',' or '}' is missing"),
                    }
                }
            }
            Some('[') => {
                self.i += 1;
                let mut v = vec![];
                self.ws();
                if self.t.get(self.i) == Some(&']') {
                    self.i += 1;
                    return Ok(J::Arr(v));
                }
                loop {
                    v.push(self.val(depth + 1)?);
                    match self.next() {
                        Some(']') => return Ok(J::Arr(v)),
                        Some(',') => {}
                        _ => return self.bad("',' or ']' is missing"),
                    }
                }
            }
            Some('"') | Some('\'') => Ok(J::Str(self.string()?)),
            _ => {
                let w = self.word();
                match w.as_str() {
                    "null" => Ok(J::Null),
                    "true" => Ok(J::Bool(true)),
                    "false" => Ok(J::Bool(false)),
                    _ => match w.parse::<f64>() {
                        Ok(v) if v.is_finite() && w.bytes().all(|c| c.is_ascii_digit() || b"+-.eE".contains(&c)) => {
                            // written back as strict JSON
                            let ok = !w.starts_with('+') && !w.starts_with('.') && !w.ends_with('.') && !w.starts_with("-.") && !(w.trim_start_matches('-').len() > 1 && w.trim_start_matches('-').starts_with('0') && !w.contains('.') && !w.contains(['e', 'E']));
                            Ok(J::Num(v, if ok { w } else { short(v) }))
                        }
                        _ => self.bad(&format!("'{}' is not a value", w.chars().take(40).collect::<String>())),
                    },
                }
            }
        }
    }
    fn word(&mut self) -> String {
        let s = self.i;
        while self.i < self.t.len() && (self.t[self.i].is_alphanumeric() || "+-._".contains(self.t[self.i])) {
            self.i += 1;
        }
        self.t[s..self.i].iter().collect()
    }
    fn string(&mut self) -> Result<String, String> {
        let q = self.t[self.i];
        self.i += 1;
        let mut o = String::new();
        while let Some(c) = self.t.get(self.i).copied() {
            self.i += 1;
            if c == q {
                return Ok(o);
            }
            if c != '\\' {
                o.push(c);
                continue;
            }
            let Some(e) = self.t.get(self.i).copied() else { break };
            self.i += 1;
            match e {
                'n' => o.push('\n'),
                'r' => o.push('\r'),
                't' => o.push('\t'),
                'b' => o.push('\u{8}'),
                'f' => o.push('\u{c}'),
                '"' | '\'' | '\\' | '/' => o.push(e),
                'u' => {
                    let mut u = self.hex()?;
                    if (0xD800..0xDC00).contains(&u) && self.t.get(self.i) == Some(&'\\') && self.t.get(self.i + 1) == Some(&'u') {
                        self.i += 2;
                        let lo = self.hex()?;
                        u = 0x10000 + ((u - 0xD800) << 10) + (lo.wrapping_sub(0xDC00) & 0x3FF);
                    }
                    o.push(char::from_u32(u).unwrap_or('\u{fffd}'));
                }
                _ => return self.bad("an unknown escape"),
            }
        }
        self.bad("a text is not closed")
    }
    fn hex(&mut self) -> Result<u32, String> {
        let s: String = self.t.iter().skip(self.i).take(4).collect();
        self.i += 4;
        match u32::from_str_radix(&s, 16) {
            Ok(v) if s.len() == 4 => Ok(v),
            _ => self.bad("a bad \\u escape"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_and_writes() {
        let j = J::parse("\u{feff}{\"a\": 3.50, 'b': [1, -2e1], c: {\"x\": \"\\u00b0C\\n\"}, \"a\": 4.10}").unwrap();
        assert_eq!(j.get("A").text(), "4.10");
        assert_eq!(j.get("b").arr()[1].num(), Some(-20.0));
        assert_eq!(j.get("c").get("x").str(), Some("°C\n"));
        assert_eq!(J::parse(&j.pretty()).unwrap(), j);
        for bad in ["{\"a\":1,}", "[1,]", "{\"a\":1} x", "", "{", "{\"a\":1,\"A\":2}", "[01x]", "nan"] {
            assert!(J::parse(bad).is_err(), "{bad}");
        }
    }
}
