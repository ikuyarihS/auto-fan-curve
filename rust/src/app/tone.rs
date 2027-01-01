//! One rule for the colour of every reading: white is normal, orange is high, red is too much, grey is not known.
//! Every number of every theme and of the page asks here, so they cannot disagree. The tray draws no reading.

use egui::Color32;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Tone {
    Grey,
    White,
    Orange,
    Red,
}

impl Tone {
    /// the word that says the same as the colour, for a temperature
    pub fn word(self) -> &'static str {
        match self {
            Tone::Grey => "no reading",
            Tone::White => "cool",
            Tone::Orange => "warm",
            Tone::Red => "hot",
        }
    }
}

/// orange from `orange`, red from `red`; a colour that was reached holds until the value is more than `back` under
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rule {
    pub orange: f64,
    pub red: f64,
    back: f64,
}

/// white up to 5 under the owner's limit, red from 3 over it, where the state word says "Too hot", and at the safety
/// temperature at the latest
pub fn limit(limit: f64, safety: f64) -> Rule {
    let red = (limit + 3.0).min(safety);
    Rule { orange: (limit - 5.0).min(red), red, back: 1.0 }
}
/// a sensor nobody gave a limit: the warm and hot temperatures
pub fn bands(warm: f64, hot: f64) -> Rule {
    Rule { orange: warm.min(hot), red: hot, back: 1.0 }
}
/// the room as it is estimated
pub const ROOM: Rule = Rule { orange: 30.0, red: 35.0, back: 0.5 };
/// a fan's percent of its full speed: high is orange, never red
pub const FAN: Rule = Rule { orange: 90.0, red: f64::INFINITY, back: 2.0 };
/// degrees the CPU or GPU is over its limit, for the state word
pub const OVER: Rule = Rule { orange: 1.0, red: f64::INFINITY, back: 1.0 };

impl Rule {
    /// `v` is the number as it is shown; `was` the tone it had
    pub fn of(&self, v: Option<f64>, was: Tone) -> Tone {
        let Some(v) = v.filter(|v| v.is_finite()) else { return Tone::Grey };
        if v >= self.red || was == Tone::Red && v >= self.red - self.back {
            Tone::Red
        } else if v >= self.orange || was >= Tone::Orange && v >= self.orange - self.back {
            Tone::Orange
        } else {
            Tone::White
        }
    }
}

/// seconds a colour takes to become another
pub const FADE: f64 = 0.3;
/// after so many seconds without being drawn a reading starts anew: what it was long ago says nothing about now
pub const FORGET: f64 = 10.0;
/// so many seconds a fan may take to start: one of a board, and one of a laptop, whose own control is slow
pub const START: f64 = 10.0;
pub const LAP_START: f64 = 60.0;

#[derive(Clone, Copy)]
struct Seen {
    tone: Tone,
    from: Tone,
    since: f64,
    /// when it was drawn last
    at: f64,
    /// when two values fought over it last
    clash: f64,
}

/// What each reading showed last. The fade has one memory for each place a value is drawn at. The hysteresis has one for
/// each value, so that the same value never has two colours at two places. Two values never share a key
#[derive(Default)]
pub struct Tones {
    /// of each place
    seen: RefCell<HashMap<String, Seen>>,
    /// of each value: its tone, and when
    was: RefCell<HashMap<String, (Tone, f64)>>,
    /// since when each fan that should turn stands, and when it was looked at last
    stood: RefCell<HashMap<String, (f64, f64)>>,
    now: Cell<f64>,
    still: Cell<bool>,
    until: Cell<f64>,
}

impl Tones {
    /// the moment that is drawn; `still` = Windows shows no animations
    pub fn at(&self, now: f64, still: bool) {
        self.now.set(now);
        self.still.set(still);
    }
    /// the tone of this value, with the hysteresis
    pub fn tone(&self, value: &str, v: Option<f64>, rule: Rule) -> Tone {
        let now = self.now.get();
        let mut m = self.was.borrow_mut();
        let t = rule.of(v, m.get(value).filter(|w| (now - w.1).abs() <= FORGET).map_or(Tone::Grey, |w| w.0));
        m.insert(value.into(), (t, now));
        t
    }
    /// what is drawn at this place has this tone now; its colour of this moment out of [grey, white, orange, red]
    pub fn set(&self, place: &str, tone: Tone, colours: [Color32; 4]) -> Color32 {
        let now = self.now.get();
        let mut seen = self.seen.borrow_mut();
        let new = Seen { tone, from: tone, since: now, at: now, clash: f64::NEG_INFINITY };
        let s = seen.entry(place.to_string()).or_insert(new);
        if (now - s.at).abs() > FORGET {
            *s = new;
        } else if s.tone != tone {
            // a place whose colour changed only a moment ago is fought over by two values: it would fade for ever
            let clash = if now - s.since < FADE || s.at == now { now } else { s.clash };
            // to and from "not known" there is nothing to blend
            let plain = s.tone == Tone::Grey || tone == Tone::Grey || now - clash <= FORGET;
            *s = Seen { from: if plain { tone } else { s.tone }, clash, ..new };
        }
        s.at = now;
        let k = (now - s.since) / FADE;
        if s.from == s.tone || self.still.get() || !(0.0..1.0).contains(&k) {
            return colours[s.tone as usize];
        }
        self.until.set(self.until.get().max(s.since + FADE));
        colours[s.from as usize].lerp_to_gamma(colours[s.tone as usize], k as f32)
    }
    /// does this fan stand for longer than `start` seconds? `still` = it should turn and does not, now
    pub fn stands(&self, fan: &str, still: bool, start: f64) -> bool {
        let (now, mut m) = (self.now.get(), self.stood.borrow_mut());
        if !still {
            m.remove(fan);
            return false;
        }
        let s = m.entry(fan.into()).or_insert((now, now));
        // nobody looked for a while: it can have turned in between
        if !(0.0..=FORGET).contains(&(now - s.1)) {
            s.0 = now;
        }
        s.1 = now;
        now - s.0 >= start
    }
    /// is a colour still on its way?
    pub fn fading(&self) -> bool {
        !self.still.get() && self.now.get() < self.until.get()
    }
}

/// One line in parts of different colour: each of `values` (in the order they stand in the line, looked for from its end, as
/// a name stands before them) has its own colour, everything else is `base`. Only a number with its unit and a word that is
/// itself the value are ever given one: names, labels and commas stay plain
pub fn parts(t: &str, base: Color32, values: &[(&str, Color32)]) -> Vec<(Range<usize>, Color32)> {
    let (mut v, mut end) = (vec![], t.len());
    for (s, c) in values.iter().rev().filter(|x| !x.0.is_empty()) {
        let Some(i) = t[..end].rfind(s) else { continue };
        if i + s.len() < end {
            v.push((i + s.len()..end, base));
        }
        v.push((i..i + s.len(), *c));
        end = i;
    }
    if end > 0 {
        v.push((0..end, base));
    }
    v.reverse();
    v
}
/// the speed a line about a fan begins with, "900 rpm" of "900 rpm set, not read"; "" when it begins with none
pub fn speed(t: &str) -> &str {
    match t.find(" rpm") {
        Some(i) if t[..i].chars().all(|c| c.is_ascii_digit() || c == '\u{2007}') => &t[..i + 4],
        _ => "",
    }
}
/// the word of a temperature that takes its colour: "warm" and "hot", never "cool"
pub fn high_word(word: &str) -> &str {
    if word == "warm" || word == "hot" { word } else { "" }
}
/// every number with its unit in a line the app wrote itself, with no name in it
pub fn numbers(t: &str) -> Vec<&str> {
    let (mut v, mut i) = (vec![], 0);
    while let Some(a) = t[i..].find(|c: char| c.is_ascii_digit()).map(|a| i + a) {
        let e = t[a..].find(|c: char| !c.is_ascii_digit() && c != '.').map_or(t.len(), |e| a + e);
        let unit = ["%", "°", " °C", " rpm", " W"].into_iter().rev().find(|u| t[e..].starts_with(u));
        i = e + unit.map_or(0, str::len);
        if unit.is_some() {
            v.push(&t[a..i]);
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    const C: [Color32; 4] = [Color32::GRAY, Color32::WHITE, Color32::from_rgb(255, 160, 0), Color32::RED];

    #[test]
    fn a_limit_is_white_to_five_under_and_red_from_three_over_or_at_the_safety_temperature() {
        let r = limit(75.0, 85.0);
        assert_eq!([69.9, 70.0, 77.9, 78.0].map(|v| r.of(Some(v), Tone::Grey)), [Tone::White, Tone::Orange, Tone::Orange, Tone::Red]);
        assert_eq!(limit(85.0, 85.0).of(Some(85.0), Tone::Grey), Tone::Red);
        // a limit above the safety temperature: red from there
        assert_eq!([84.9, 85.0].map(|v| limit(95.0, 85.0).of(Some(v), Tone::Grey)), [Tone::White, Tone::Red]);
        assert_eq!((r.of(None, Tone::Red), r.of(Some(f64::NAN), Tone::Red)), (Tone::Grey, Tone::Grey));
        assert_eq!([29.9, 30.0, 35.0].map(|v| ROOM.of(Some(v), Tone::Grey)), [Tone::White, Tone::Orange, Tone::Red]);
        assert_eq!([89.0, 90.0, 100.0].map(|v| FAN.of(Some(v), Tone::Grey)), [Tone::White, Tone::Orange, Tone::Orange]);
    }
    #[test]
    fn a_value_at_a_border_does_not_flicker() {
        let t = Tones::default();
        let tone = |v| t.tone("cpu", Some(v), limit(75.0, 85.0));
        assert_eq!([69.0, 70.0, 69.0, 68.9, 69.0, 78.0, 77.0, 76.9].map(tone), [Tone::White, Tone::Orange, Tone::Orange, Tone::White, Tone::White, Tone::Red, Tone::Red, Tone::Orange]);
    }
    #[test]
    fn only_the_value_of_a_line_takes_a_colour() {
        let line = |t: &str, v: &[&str]| parts(t, C[1], &v.iter().map(|v| (*v, C[3])).collect::<Vec<_>>()).into_iter().filter(|p| p.1 == C[3]).map(|p| t[p.0].to_string()).collect::<Vec<_>>();
        assert_eq!(line("Fan 100%, 100%", &["100%"]), ["100%"]);
        assert_eq!(line("GPU 82 °C, warm", &["82 °C", "warm"]), ["82 °C", "warm"]);
        assert_eq!(line("System Fan #1, 19…", &["1900 rpm"]), Vec::<String>::new());
        assert_eq!([speed("900 rpm set, not read"), speed("no rpm reading"), speed("rpm, set by the board")], ["900 rpm", "", ""]);
        assert_eq!(numbers("66% set (1254 rpm actual), average 86.0 °C"), ["66%", "1254 rpm", "86.0 °C"]);
    }
    #[test]
    fn no_fade_runs_on_when_two_values_share_a_key() {
        // both in one picture, and each in a picture of its own
        for (step, apart) in [(1.0, 0.0), (0.016, 0.0), (0.016, 0.004), (0.1, 0.05)] {
            let t = Tones::default();
            let mut last = false;
            for i in 0..200 {
                t.at(10.0 + i as f64 * step, false);
                t.set("a", Tone::White, C);
                t.at(10.0 + i as f64 * step + apart, false);
                t.set("a", Tone::Red, C);
                last = t.fading();
                assert!(!last || i as f64 * step <= FADE + step, "{step} {apart}: picture {i}");
            }
            assert!(!last);
        }
    }
    #[test]
    fn a_colour_fades_and_with_less_motion_it_is_there_at_once() {
        let t = Tones::default();
        t.at(1.0, false);
        assert_eq!(t.set("a", Tone::White, C), C[1]);
        t.at(4.0, false);
        assert_eq!(t.set("a", Tone::Red, C), C[1]);
        assert!(t.fading());
        t.at(4.15, false);
        let half = t.set("a", Tone::Red, C);
        assert!(half != C[1] && half != C[3]);
        t.at(4.31, false);
        assert_eq!(t.set("a", Tone::Red, C), C[3]);
        assert!(!t.fading());
        t.at(5.0, true);
        assert_eq!(t.set("a", Tone::White, C), C[1]);
        // and no colour is blended out of "not known"
        t.at(6.0, false);
        assert_eq!(t.set("a", Tone::Grey, C), C[0]);
        assert_eq!(t.set("a", Tone::Orange, C), C[2]);
    }
}
