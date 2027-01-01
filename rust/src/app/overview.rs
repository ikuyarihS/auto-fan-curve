//! The Overview: the live picture of the theme that is picked, what it says in words, and the few controls used every day.
//! Everything else is one press away: a fan or a temperature opens its details, "All details" has every number.

use crate::app::scene::{self, Hit, Place, Shot, View, AMBER, THEMES};
use super::*;
use crate::app::tone::{state_word, speed};
use crate::app::picture::{clip_px, List};

/// what stands in the window below the row of tabs
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Main {
    Overview,
    Details,
}
/// one live picture on the page
#[derive(Clone, Copy)]
pub struct Pic {
    theme: usize,
    at: Rect,
    pub clip: [i32; 4],
    mini: bool,
    side: Vec2,
}
/// what the picture shows and how it moves
pub struct Show {
    pub theme: usize,
    pub main: Main,
    /// the details of one fan or of the temperatures, over the right side
    pub drawer: Option<Hit>,
    pub picker: bool,
    pub shot: Shot,
    pub hist: scene::History,
    pub motion: scene::Motion,
    pub pics: Vec<Pic>,
    pub lists: Vec<List>,
    /// the pictures before these: how far each shape has moved, and their memory for the next ones
    pub before: Vec<List>,
    /// Windows shows no animations
    pub still: bool,
    /// a drawing without a window has a clock of its own
    pub clock: Option<f64>,
    /// the look the widgets wear now
    pub worn: Option<Look>,
}
impl Show {
    pub fn new(cfg: &Path) -> Show {
        Show { theme: scene::read_theme(cfg), main: Main::Overview, drawer: None, picker: false, shot: Shot::default(), hist: Default::default(), motion: Default::default(), pics: vec![], lists: vec![], before: vec![], still: false, clock: None, worn: None }
    }
}
const NAV: f32 = 52.0;
const GAP: f32 = 16.0;
const LIGHT: Color32 = hex(0xDFE4E8);
const INK: Color32 = hex(0x0F1214);
fn at(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}
fn within<R>(ui: &mut Ui, r: Rect, f: impl FnOnce(&mut Ui) -> R) -> R {
    ui.scope_builder(UiBuilder::new().max_rect(r).layout(Layout::top_down(Align::LEFT)), f).inner
}
/// inside a scroll area: what the keyboard has just reached comes into sight. A click leaves the page where it is
pub fn follow(ui: &mut Ui) {
    let (key, now) = (ui.scope_id().with("follow"), ui.memory(|m| m.focused()));
    let was = ui.data_mut(|d| std::mem::replace(d.get_temp_mut_or_default::<Option<Id>>(key), now));
    if now == was || ui.input(|i| i.pointer.any_down() || i.pointer.time_since_last_click() < 0.3) {
        return;
    }
    if let Some(r) = now.and_then(|i| ui.ctx().read_response(i)).filter(|r| !r.interact_rect.contains_rect(r.rect.shrink(1.0))) {
        ui.scroll_to_rect(r.rect.expand(10.0), None);
    }
}
fn words(ui: &Ui, t: &str, f: FontId, c: Color32, width: f32, rows: usize) -> std::sync::Arc<Galley> {
    let mut j = LayoutJob::simple(t.into(), f, c, width);
    j.wrap.max_rows = rows;
    ui.painter().layout_job(j)
}
/// a name and what is said of it on one line: the name ends in an ellipsis when both do not fit
fn named(ui: &Ui, name: &str, says: &str, size: f32, room: f32) -> String {
    let c = scene::Canvas::new(ui.ctx(), Rect::from_min_size(Pos2::ZERO, vec2(1.0, 1.0)), [0; 4], 1.0, false, List::default());
    // a pixel to spare, as the widths of the two parts are rounded
    c.cut_to(name, room - c.wide(says, size, false) - 1.0, size, false) + says
}
/// how many buttons of these widths stand in each row of a bar
fn per_row(widths: &[f32], w: f32) -> usize {
    (1..=widths.len()).rev().find(|k| widths.chunks(*k).all(|c| c.iter().sum::<f32>() <= w - 6.0)).unwrap_or(1)
}
fn focus_ring(ui: &Ui, r: &Response, l: &Look, at: Rect, round: f32) {
    if r.has_focus() {
        ui.painter().rect_stroke(at, round, Stroke::new(2.0, l.text), StrokeKind::Inside);
    }
}

impl App {
    /// the readings as the pictures want them; what nobody reads is None
    fn read_shot(&self) -> Shot {
        let (cpu, gpu) = self.temps_now();
        let prof = self.live.profiles.prof(&self.live.active());
        let read = self.glanced().is_some_and(|r| r.rpm.is_some() || r.cpu.is_some());
        let status = self.live.status.as_ref();
        let live = status.map_or(state::reported(&self.live.auto, &self.live.log) || read, |s| s.fresh());
        let j = status.map_or(&self.live.auto.j, |s| &s.j);
        let mut fans = vec![];
        if let Some(s) = status {
            // the fan task's log names only the fans it drives or watches: those are counted, so each keeps its own past
            let mut names: Vec<String> = vec![];
            for (row, h) in s.j.get("headers").items().into_iter().enumerate() {
                let name = h.get("name").text();
                let nth = names.iter().filter(|n| **n == name).count();
                let key = if ["software", "dry-run", "monitor", "fixed"].contains(&h.get("mode").text().as_str()) {
                    names.push(name.clone());
                    scene::fan_key(&name, nth)
                } else {
                    format!("{name}\nboard {row}")
                };
                let role = h.get("role").text();
                let (pct, rpm) = (h.get("pct").num(), h.get("rpm").num());
                if role == "pump" || role == "empty" || role == "ignore" && pct.is_none() && rpm.is_none() {
                    continue;
                }
                let curve = h.get("curve").items().iter().filter_map(|p| Some((p.arr().first()?.num()?, p.arr().get(1)?.num()?))).collect();
                fans.push(scene::Fan { name, key, row, pct, rpm, set_only: false, has: "", temp: h.get("sourceTemp").num(), curve, learned: h.get("trimPct").num().unwrap_or(0.0), quick: false });
            }
        } else {
            let max = self.was.num("maxRpm").max(1.0);
            let pct = |r: f64| r * 100.0 / max;
            let run = self.lap_run();
            let saved = self.was.curve_of(&self.live.active());
            let curve: Curve = if saved.len() > 1 { (15..=50).map(|t| t as f64 * 2.0).map(|t| (t, pct(run.at(saved, t)))).collect() } else { vec![] };
            let rows: Vec<J> = self.live.auto.j.get("fans").items().into_iter().filter(|_| self.live.auto.fresh).cloned().collect();
            for i in 0..rows.len().max(1) {
                let row = rows.get(i).cloned().unwrap_or_default();
                let rpm = if i == 0 { self.now()[3] } else { row.get("rpm").num() };
                let name = row.get("name").text();
                let learned = pct(row.get("trimRpm").num().unwrap_or(0.0));
                let name = if name.is_empty() || name == "fan" { "Fan".into() } else { name };
                let key = scene::fan_key(&name, fans.iter().filter(|f: &&scene::Fan| f.name == name).count());
                fans.push(scene::Fan { name, key, row: i, pct: rpm.map(pct), rpm, set_only: self.set_only(), has: if i == 0 { self.has() } else { "" }, temp: self.now()[2].or(cpu), curve: curve.clone(), learned, quick: true });
            }
        }
        if fans.is_empty() {
            fans.push(scene::Fan { name: "Fan".into(), key: "Fan".into(), ..Default::default() });
        }
        let (warm, hot) = self.form.limits();
        // only a limit somebody has set: nothing is over one that nobody knows of
        let gpu_limit = self.live.profiles.find(&self.live.active()).and_then(|e| e.body.get("gpuTargetC").num()).filter(|t| (40.0..=95.0).contains(t));
        let mut shot = Shot { cpu, gpu, limit: self.target.as_ref().map_or(prof.cpu, |t| t.1), gpu_limit, watt: j.get("cpuPowerW").num().filter(|_| live), fans, live, warm, hot, top: self.show.hist.top().unwrap_or(0.0).max(cpu.unwrap_or(0.0)).max(gpu.unwrap_or(0.0)), ink: Default::default() };
        shot.ink = self.inks(&shot);
        shot
    }
    /// the readings are new: the past takes them in
    pub fn remember(&mut self) {
        self.show.shot = self.read_shot();
        let max = self.was.num("maxRpm");
        self.show.hist.read(&self.cfg, max, scene::now(), &self.show.shot);
        self.peaks.read(&self.cfg, !self.headless);
        self.show.shot = self.read_shot();
    }
    fn clock(&self) -> f64 {
        self.show.clock.unwrap_or_else(scene::clock)
    }
    /// what is on the page changed so much that the old picture fades into the new one
    pub fn page_key(&self) -> (Main, bool, u8, usize, Option<u32>, bool) {
        let s = &self.show;
        (s.main, self.open, self.tab as u8, s.theme, s.drawer.map(|d| match d { Hit::Fan(i) => i as u32 + 1, _ => 0 }), s.picker)
    }
    /// the live pictures as they are now, without a new page around them
    pub fn frame(&mut self, ctx: &Context) {
        if self.show.pics.is_empty() {
            self.show.lists.clear();
            return;
        }
        self.move_on();
        std::mem::swap(&mut self.show.lists, &mut self.show.before);
        self.redraw(ctx);
    }
    /// the pictures of this moment once more
    pub fn redraw(&mut self, ctx: &Context) {
        let mut old = std::mem::take(&mut self.show.lists);
        old.resize_with(self.show.pics.len(), List::default);
        self.show.lists = old.into_iter().enumerate().map(|(i, l)| self.compose_in(ctx, i, l).0).collect();
    }
    /// everything that moves is on to this moment
    pub fn move_on(&mut self) {
        let now = self.clock();
        self.tones.at(now, self.show.still);
        self.show.shot.ink = self.inks(&self.show.shot);
        let s = &mut self.show;
        s.motion.step(&s.shot, now, s.still);
        s.hist.glide(&s.shot, &s.motion, now);
    }
    /// do the pictures move?
    pub fn moves(&self) -> bool {
        let s = &self.show;
        !s.pics.is_empty() && (s.motion.moves(&s.shot, s.still) || self.tones.fading())
    }
    pub fn compose(&self, ctx: &Context, i: usize) -> (List, Vec<(Hit, Rect)>) {
        self.compose_in(ctx, i, List::default())
    }
    fn compose_in(&self, ctx: &Context, i: usize, old: List) -> (List, Vec<(Hit, Rect)>) {
        let (s, p) = (&self.show, &self.show.pics[i]);
        scene::compose(ctx, p.theme, &View { s: &s.shot, m: &s.motion, h: &s.hist }, p.at, p.clip, p.mini, p.side, old)
    }
    /// puts a live picture on the page; what can be pressed in it
    fn picture(&mut self, ui: &mut Ui, r: Rect, theme: usize, mini: bool, side: Vec2) -> Vec<(Hit, Rect)> {
        let ppp = ui.ctx().pixels_per_point();
        let i = self.show.pics.len();
        self.show.pics.push(Pic { theme, at: r, clip: clip_px(ui.clip_rect().intersect(r), ppp), mini, side });
        ui.painter().add(Shape::Callback(epaint::PaintCallback { rect: r, callback: std::sync::Arc::new(i) }));
        // drawn here once so that its letters are known to the page; the window draws it again when the page is done
        let (l, hits) = self.compose(ui.ctx(), i);
        self.show.lists.push(l);
        hits
    }

    // ---- words ----
    /// how it stands, in a word or two and one short line
    fn say(&self) -> (String, String, Tone) {
        let s = &self.show.shot;
        if let Some(w) = self.live.auto.ceiling() {
            // a lost sensor alone is no heat
            let tone = if self.live.auto.lost().is_empty() { Tone::Red } else { Tone::Orange };
            // full speed is asked for, and the fan did not take it
            if let Some(t) = match self.has() { "" => None, "laptop" => Some("The laptop has the fan"), _ => Some("The fan is not as set") } {
                return (t.into(), format!("{w}."), tone);
            }
            return ("Full speed for safety".into(), format!("{w}."), tone);
        }
        if !s.live {
            let at = self.live.status.as_ref().map(|s| s.j.get("at").text()).or(Some(self.live.log.time.clone())).and_then(|t| t.get(11..16).map(String::from));
            let last = at.map_or("No readings yet.".into(), |t| format!("Last readings from {t}."));
            return (match self.fans_on() { Some(true) => "No new readings", Some(false) => "Fan control is off", None => "Looking at the fans" }.into(), last, Tone::Grey);
        }
        // it speaks for the part that is furthest over its own limit; with none over for the CPU, as always
        let over = |t: Option<f64>, l: Option<f64>| t.zip(l).map(|(t, l)| (net::rint(t) - l) as i64);
        let (cpu, gpu) = (over(s.cpu, Some(s.limit)), over(s.gpu, s.gpu_limit));
        // the word and the number beside it are one and the same: the word goes by the number's own colour
        let red = s.ink.tones.map(|t| t == Tone::Red);
        let on_gpu = gpu.is_some_and(|g| if red[1] != red[0] { red[1] } else { g > 0 && g > cpu.unwrap_or(0) });
        let (Some(t), Some(o)) = (if on_gpu { (s.gpu, gpu) } else { (s.cpu, cpu) }) else { return ("No CPU reading".into(), "The fans follow what else is read.".into(), Tone::Grey) };
        let too_hot = red[on_gpu as usize];
        let d = match o {
            ..=0 if too_hot => format!("{} at its safety temperature.", if on_gpu { "GPU" } else { "CPU" }),
            1.. if on_gpu => format!("GPU {o} °C over its limit."),
            1.. => format!("{o} °C over your limit."),
            0 => "Right at your limit.".into(),
            _ => format!("{} °C under your limit.", -o),
        };
        let was = if on_gpu { self.show.hist.gpu(0.75) } else { self.show.hist.cpu(0.75) };
        let trend = was.map_or(0.0, |w| t - w);
        let tone = s.ink.tones[on_gpu as usize];
        if too_hot {
            let full = s.fans.iter().all(|f| f.pct.is_some_and(|p| p >= 98.5));
            let more = s.fans.iter().any(|f| self.show.hist.fan(&f.key, 0.75).zip(f.pct).is_some_and(|(a, b)| b >= a + 2.0));
            if trend <= -3.0 {
                return ("Cooling down".into(), d, tone);
            }
            return ("Too hot".into(), format!("{d}{}", if full { " Fans are at full." } else if more { " Fans speed up." } else { "" }), tone);
        }
        // calm is only what is not even near its limit and hot nowhere
        let calm = tone <= Tone::White && o <= 0 && t < s.warm && s.gpu.is_none_or(|g| g < s.hot);
        let w = if trend >= 3.0 { "Getting warmer" } else if trend <= -3.0 { "Cooling down" } else if calm { "Calm" } else { "Holding steady" };
        (w.into(), d, tone)
    }
    /// does learning run, and for which fan (its place in the list, as two can have one name) it changed the most, by how many
    /// percent. Everything on the page that speaks of learning asks here
    fn learned(&self) -> (bool, Option<(usize, f64)>) {
        if !self.live.profiles.learning || !self.live.ctl.learning {
            return (false, None);
        }
        // the first of those that changed as much
        let one = self.show.shot.fans.iter().enumerate().map(|(i, f)| (i, net::rint(f.learned))).filter(|f| f.1 != 0.0).reduce(|a, b| if b.1.abs() > a.1.abs() { b } else { a });
        (true, one)
    }
    /// what was learned in this much width: the name gives way, the number never
    fn learned_words(&self, ui: &Ui, room: f32) -> String {
        match self.learned() {
            (false, _) => "Off, the curves run as drawn".into(),
            (_, None) => "Watching, no change yet".into(),
            (_, Some((i, p))) => named(ui, &self.show.shot.fans[i].name, &format!(" {}% learned", net::signed(p)), 13.0, room),
        }
    }
    /// how the cooling check stands, a word of its own: blue with no warning, orange with one, grey when nothing reports
    fn health_ink(&self, place: &str, n: usize) -> Color32 {
        let tone = if n > 0 { Tone::Orange } else if self.reading_now() { Tone::Blue } else { Tone::Grey };
        self.tones.set(&format!("{place} health"), tone, self.look.inks())
    }
    fn health_words(&self) -> (usize, String) {
        let n = self.live.status.as_ref().map_or(&self.live.auto.j, |s| &s.j).get("health").arr().len();
        (n, match n { 0 => "No warnings".into(), 1 => "1 warning".into(), n => format!("{n} warnings") })
    }
    /// (value, what it is, more words, colour, the colour of a reading in those words) of what stands beside the picture
    fn numbers(&self) -> Vec<(String, String, String, Color32, Option<Color32>)> {
        let s = &self.show.shot;
        let mut v = vec![];
        if s.gpu.is_none() && (0..16).any(|i| self.show.hist.gpu(i as f64 * 0.5).is_some()) {
            v.push(("-".into(), "GPU, no reading".into(), String::new(), self.look.inks()[0], None));
        }
        let (st, auto) = (self.live.status.as_ref(), &self.live.auto);
        let j = st.map_or(&auto.j, |s| &s.j);
        if let Some(w) = s.watt {
            v.push((format!("{} W", net::rint(w)), "CPU power".into(), String::new(), s.ink.watt, None));
        }
        let fresh = st.map_or(auto.fresh, |s| s.fresh());
        let all = |a: Option<f64>| self.clock_ink("numbers", a, false);
        match (j.get("cpuMaxMHz").num().filter(|_| fresh), j.get("cpuMHz").num().filter(|_| fresh)) {
            (Some(b), a) => v.push((format!("{} MHz", net::rint(b)), "Top core".into(), a.map(|a| format!("All cores on average: {} MHz. A sleeping core counts as almost 0.", net::rint(a))).unwrap_or_default(), self.clock_ink("numbers", Some(b), true), Some(all(a)))),
            (None, Some(a)) => v.push((format!("{} MHz", net::rint(a)), "All cores".into(), String::new(), all(Some(a)), None)),
            _ => {}
        }
        if let Some((r, cap)) = &self.live.room {
            v.push((t1(*r), "Room (est.)".into(), cap.clone(), self.temp_ink("numbers room", "room", Some(*r), 1, self.look.inks()).1, None));
        }
        if let Some((row, h)) = self.pump() {
            let what = if h.get("mode").text() == "fixed" { "Pump, held" } else { "Pump, only read" };
            v.push((h.get("rpm").num().map_or("-".into(), |r| format!("{} rpm", net::rint(r))), what.into(), h.get("name").text(), self.pump_ink("numbers", row, &h, self.look.inks()), None));
        }
        v
    }

    // ---- the row of tabs ----
    fn tab_button(&self, ui: &mut Ui, r: Rect, name: &str, on: bool) -> bool {
        let l = &self.look;
        let resp = ui.interact(r, ui.scope_id().with(("tab", name)), Sense::click());
        if on || resp.hovered() {
            ui.painter().rect_filled(r, 4.0, if on { l.control } else { l.control.gamma_multiply(0.6) });
        }
        ui.painter().text(r.center(), Align2::CENTER_CENTER, name, if on { semi(14.0) } else { FontId::proportional(14.0) }, if on || resp.hovered() { l.text } else { l.dim });
        focus_ring(ui, &resp, l, r, 4.0);
        resp.widget_info(|| WidgetInfo::selected(Role::Button, true, on, name));
        resp.clicked()
    }
    fn wide(&self, ui: &Ui, t: &str, f: FontId) -> f32 {
        ui.painter().layout_no_wrap(t.into(), f, self.look.text).size().x
    }
    /// (its height, where each tab stands): two rows in a narrow window
    fn tabs_at(&self, ui: &Ui, r: Rect) -> (f32, [Rect; 5]) {
        let w = |t: &str| self.wide(ui, t, semi(14.0)) + if r.width() < 380.0 { 18.0 } else { 24.0 };
        let y = r.top() + 10.0;
        let (a, b, c) = (w("Overview"), w("All details"), w("Settings"));
        let x = r.left() + 12.0;
        let (t, s) = (w("Theme"), self.wide(ui, "Fan control off", semi(14.0)) + 12.0 + 40.0);
        let two = 12.0 + a + b + c + 8.0 + 16.0 + t + 8.0 + s + GAP > r.width();
        let yy = if two { y + 36.0 } else { y };
        let right = r.right() - GAP;
        (if two { NAV + 36.0 } else { NAV }, [at(x, y, a, 32.0), at(x + a + 4.0, y, b, 32.0), at(x + a + b + 8.0, y, c, 32.0), if two { at(x, yy, t, 32.0) } else { at(right - s - 12.0 - t, yy, t, 32.0) }, at(right - s, yy, s, 32.0)])
    }
    /// Settings and the switch of the fan task come first for the keyboard, as they always did
    fn tabs_first(&mut self, ui: &mut Ui, p: &[Rect; 5]) {
        let l = self.look;
        if self.tab_button(ui, p[2], "Settings", false) {
            self.open = true;
        }
        let known = self.fans_on();
        let on = known == Some(true);
        let can = !self.busy && self.task.can_toggle();
        let resp = ui.interact(p[4], ui.scope_id().with("power"), Sense::click());
        let r = p[4];
        let words = match known { Some(true) => "Fan control on", Some(false) => "Fan control off", None => "Fan control" };
        ui.painter().text(r.left_center(), Align2::LEFT_CENTER, words, semi(14.0), if can { l.text } else { l.dim });
        let b = Rect::from_min_size(pos2(r.right() - 40.0, r.center().y - 10.0), vec2(40.0, 20.0));
        // one blue on every page, whatever the accent of Windows is
        let c = if !on { hex(0x5F6B75) } else if l.dark { hex(0x6DB8F2) } else { hex(0x005FB8) };
        ui.painter().rect_filled(b, 10.0, if can { c } else { c.gamma_multiply(0.5) });
        ui.painter().circle_filled(pos2(if on { b.right() - 10.0 } else { b.left() + 10.0 }, b.center().y), 7.0, l.page);
        focus_ring(ui, &resp, &l, r.expand2(vec2(6.0, 0.0)), 6.0);
        let t = format!("{}. {}", self.task.line(), if !can { "" } else if on { "Press to turn off: the fans go back to the board." } else { "Press to turn on." });
        resp.widget_info(|| WidgetInfo::selected(Role::Button, can, on, format!("{words}. {t}")));
        if resp.on_hover_text(t).clicked() && can {
            if on {
                self.act(ui.ctx(), "Turning off, the fans go back to the board", sys::stop);
            } else {
                self.act(ui.ctx(), "Turning on", sys::turn_on);
            }
        }
    }
    fn tabs_last(&mut self, ui: &mut Ui, p: &[Rect; 5]) {
        let on = self.show.main;
        for (i, n, m) in [(0, "Overview", Main::Overview), (1, "All details", Main::Details)] {
            if self.tab_button(ui, p[i], n, on == m) {
                self.show.main = m;
                (self.show.drawer, self.show.picker) = (None, false);
            }
        }
        if self.tab_button(ui, p[3], "Theme", self.show.picker) {
            // on the page with the numbers it is seen where it works
            self.show.picker = !self.show.picker || on == Main::Details;
            self.show.main = Main::Overview;
            self.show.drawer = None;
        }
    }

    // ---- the controls ----
    fn profile_buttons(&self, ui: &mut Ui, r: Rect) -> Option<Option<String>> {
        let l = &self.look;
        let names: Vec<String> = std::iter::once("Auto".into()).chain(self.live.profiles.list.iter().map(|e| e.name.clone())).collect();
        let pinned = self.live.ctl.pin.as_ref().and_then(|p| self.live.profiles.find(p)).map(|e| e.name.clone());
        let widths: Vec<f32> = names.iter().map(|n| self.wide(ui, n, semi(14.0)) + 12.0).collect();
        let mut hit = None;
        // as many in a row as fit; the rows share the height
        let per = per_row(&widths, r.width());
        ui.painter().rect_filled(r, 6.0, l.control);
        let rows = names.len().div_ceil(per);
        let rh = (r.height() - 6.0) / rows as f32;
        for (k, c) in names.chunks(per).enumerate() {
            let ws = &widths[k * per..k * per + c.len()];
            let more = (r.width() - 6.0 - ws.iter().sum::<f32>()) / c.len() as f32;
            let mut x = r.left() + 3.0;
            for (n, w) in c.iter().zip(ws) {
                let b = at(x, r.top() + 3.0 + k as f32 * rh, w + more, rh);
                x += w + more;
                let on = if n == "Auto" { pinned.is_none() } else { pinned.as_ref() == Some(n) };
                let resp = ui.interact(b, ui.scope_id().with(("profile", n)), Sense::click());
                if on || resp.hovered() {
                    ui.painter().rect_filled(b, 4.0, if on { LIGHT } else { l.edge.gamma_multiply(0.5) });
                }
                let g = words(ui, n, if on { semi(14.0) } else { FontId::proportional(14.0) }, if on { INK } else { l.dim }, b.width() - 8.0, 1);
                ui.painter().galley(b.center() - g.size() / 2.0, g, l.dim);
                if resp.has_focus() {
                    ui.painter().rect_stroke(b.shrink(1.0), 4.0, Stroke::new(2.0, if on { INK } else { l.text }), StrokeKind::Inside);
                }
                resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, format!("Profile {n}")));
                if resp.clicked() {
                    hit = Some((n != "Auto").then(|| n.clone()));
                }
            }
        }
        hit
    }
    /// how high the profile buttons are in a bar this wide: 38 for one row, 32 more for each further one
    fn profile_rows(&self, ui: &Ui, w: f32) -> f32 {
        let names = std::iter::once("Auto").chain(self.live.profiles.list.iter().map(|e| e.name.as_str()));
        let widths: Vec<f32> = names.map(|n| self.wide(ui, n, semi(14.0)) + 12.0).collect();
        widths.len().div_ceil(per_row(&widths, w)) as f32 * 32.0 + 6.0
    }
    /// the profile, "Keep CPU under" and learning, each in its place
    fn controls(&mut self, ui: &mut Ui, seg: Rect, keep: Rect, learn: Rect) {
        let l = self.look;
        let active = self.live.active();
        let pick = self.profile_buttons(ui, seg);
        let mut me = self.target.take();
        let mut tv = me.as_ref().map(|t| t.1).unwrap_or(self.live.profiles.prof(&active).cpu);
        let pinned = self.live.ctl.pin.as_ref().is_some_and(|p| self.live.profiles.find(p).is_some());
        let a = &self.live.auto;
        let why = if a.fresh { a.j.get("profileWhy").text() } else { String::new() };
        let sub = if !self.target_note.is_empty() { self.target_note.clone() } else if pinned { format!("{active}, picked by you") } else { format!("Runs {active} now") };
        let room = keep.width() - 184.0;
        ui.painter().text(keep.left_top(), Align2::LEFT_TOP, "Keep CPU under", semi(14.0), l.text);
        // one line: more would run into what stands below. Why it was not saved stands at the top of the page
        let line = if self.target_note.starts_with("Saved") { format!("Saved for {active}") } else { sub.clone() };
        let g = words(ui, &line, FontId::proportional(13.0), l.dim, room.max(60.0), 1);
        ui.painter().galley(keep.left_top() + vec2(0.0, 19.0), g, l.dim);
        let tip = ui.interact(at(keep.left(), keep.top(), room.max(60.0), 38.0), ui.scope_id().with("keep"), Sense::hover());
        tip.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("Keep CPU under. {sub}")));
        tip.on_hover_text(format!("A lower number is cooler and louder. Running: {active}{}", if why.is_empty() { ".".into() } else { format!(" ({why}).") }));
        let (tch, now) = within(ui, at(keep.right() - 176.0, keep.top() + 1.0, 180.0, 34.0), |ui| ui.horizontal(|ui| (self.number(ui, "target", "Keep CPU under, degrees", &mut tv, 40.0, 95.0, 1.0, true), ui.input(|i| i.key_pressed(Key::Enter)))).inner);
        if tch {
            me = Some((active.clone(), tv, win::awake_ms() + 700));
            self.target_note.clear();
        }
        // learning
        let off = !self.live.profiles.learning;
        let on = self.live.ctl.learning && !off;
        let resp = ui.interact(at(learn.left(), learn.top(), learn.width(), 38.0), ui.scope_id().with("learn"), if off { Sense::hover() } else { Sense::click() });
        let b = at(learn.left(), learn.top() + 1.0, 40.0, 20.0);
        ui.painter().rect_filled(b, 10.0, if on { LIGHT } else { hex(0x5F6B75) });
        ui.painter().circle_filled(pos2(if on { b.right() - 10.0 } else { b.left() + 10.0 }, b.center().y), 7.0, l.page);
        ui.painter().text(pos2(b.right() + 12.0, learn.top()), Align2::LEFT_TOP, "Learn while it runs", FontId::proportional(14.0), l.text);
        let say = self.learned_words(ui, learn.width() - 52.0);
        let g = words(ui, &say, FontId::proportional(13.0), l.dim, learn.width() - 52.0, 1);
        ui.painter().galley(pos2(b.right() + 12.0, learn.top() + 19.0), g, l.dim);
        focus_ring(ui, &resp, &l, at(learn.left() - 4.0, learn.top() - 3.0, learn.width() + 4.0, 43.0), 6.0);
        resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, !off, on, "Adjust on the fly (learn from the thermal log)"));
        let hit = resp.clicked();
        resp.on_hover_text(self.tint(&self.learn_lines().join("\n"), l.text, 13.0));
        self.settle(ui, me, tch, now, &active, pick, hit.then_some(!on));
    }

    // ---- small pictures ----
    fn dock(&mut self, ui: &mut Ui, places: &[Rect]) {
        const NAMES: [&str; 6] = ["Last 8 minutes", "Fan curves", "Learned", "Cooling check", "CPU power", "Pump"];
        let l = self.look;
        let (learns, most) = self.learned();
        let (fan, learned) = most.unwrap_or((0, 0.0));
        let (warn, health) = self.health_words();
        for (i, r) in places.iter().enumerate().filter(|p| p.0 < NAMES.len()) {
            let resp = ui.interact(*r, ui.scope_id().with(("dock", i)), Sense::click());
            let s = &self.show.shot;
            let f = &s.fans[if i == 2 { fan } else { 0 }];
            let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
            p.rect_filled(*r, 8.0, if resp.hovered() { l.control } else { l.card });
            let q = Rect::from_min_max(r.min + vec2(12.0, 8.0), pos2(r.right() - 12.0, r.bottom() - 44.0));
            // the value these words hold, and its colour
            let (mut value, mut ink) = (String::new(), Color32::WHITE);
            let say = match i {
                0 => {
                    let y = |t: f64| q.bottom() - ((t - 38.0) / 50.0).clamp(0.0, 1.0) as f32 * q.height();
                    let (n, yl) = ((q.width() / 4.0) as usize, y(s.limit));
                    for k in 0..n {
                        let x = q.left() + 1.0 + k as f32 * 4.0;
                        let Some(t) = self.show.hist.cpu((1.0 - k as f64 / n as f64) * scene::MINUTES) else { continue };
                        p.line_segment([pos2(x, q.bottom()), pos2(x, y(t).max(yl))], Stroke::new(2.0, hex(0x8F9DAA)));
                        if t > s.limit {
                            p.line_segment([pos2(x, yl), pos2(x, y(t))], Stroke::new(2.0, AMBER));
                        }
                    }
                    p.extend(Shape::dashed_line(&[pos2(q.left(), yl), pos2(q.right(), yl)], Stroke::new(1.0, l.text), 4.0, 4.0));
                    ink = s.ink.peak;
                    match self.show.hist.peak() {
                        Some((t, _)) => {
                            value = format!("{}°", net::rint(t));
                            format!("highest {value}")
                        }
                        None => "no readings yet".into(),
                    }
                }
                1 => {
                    let (x, y) = (|t: f64| q.left() + ((t - 30.0) / 70.0).clamp(0.0, 1.0) as f32 * q.width(), |v: f64| q.bottom() - (v / 100.0).clamp(0.0, 1.0) as f32 * q.height());
                    if f.curve.len() > 1 {
                        for k in 0..35 {
                            let (a, b) = (30.0 + k as f64 * 2.0, 32.0 + k as f64 * 2.0);
                            p.line_segment([pos2(x(a), y(on_curve(&f.curve, a))), pos2(x(b), y(on_curve(&f.curve, b)))], Stroke::new(2.0, if a >= s.limit { AMBER } else { hex(0x8F9DAA) }));
                        }
                    }
                    if let (Some(t), Some(v)) = (f.temp, f.pct) {
                        p.line_segment([pos2(x(t), q.bottom()), pos2(x(t), y(v))], Stroke::new(1.0, hex(0x5F6B75)));
                        p.circle_filled(pos2(x(t), y(v)), 4.5, Color32::WHITE);
                    }
                    ink = s.ink.fan(0)[0];
                    value = f.words().0;
                    named(ui, &f.name, &format!(" {value}"), 12.0, r.width() - 24.0)
                }
                2 => {
                    // one dot is one percent
                    let n = learned.abs() as usize;
                    for k in 0..26 {
                        let c = pos2(q.left() + 4.0 + (k % 13) as f32 * (q.width() - 8.0) / 12.0, q.center().y - 7.0 + (k / 13) as f32 * 14.0);
                        p.circle_filled(c, 3.4, if k < n { l.text } else { hex(0x3A454F) });
                    }
                    if !learns { "off".into() } else if n > 0 { named(ui, &f.name, &format!(" {}%", net::signed(learned)), 12.0, r.width() - 24.0) } else { "watching, no change".into() }
                }
                3 => {
                    let c = q.center();
                    if warn > 0 {
                        p.text(c, Align2::CENTER_CENTER, G_WARN, icon(26.0), AMBER);
                    } else {
                        p.circle_stroke(c, 14.0, Stroke::new(2.0, hex(0x66727D)));
                        p.add(Shape::line(vec![c + vec2(-6.0, 0.0), c + vec2(-1.5, 5.0), c + vec2(6.5, -5.0)], Stroke::new(2.4, l.dim)));
                    }
                    ink = self.health_ink("dock", warn);
                    value = health.to_lowercase();
                    value.clone()
                }
                4 => {
                    let w = q.width() / 24.0;
                    for k in 0..24 {
                        let v = if k == 23 { s.watt } else { self.show.hist.at((1.0 - (k + 1) as f64 / 24.0) * scene::MINUTES, |p| p.watt) };
                        let Some(v) = v else { continue };
                        p.rect_filled(Rect::from_min_max(pos2(q.left() + k as f32 * w, q.bottom() - (v / self.watt_top()).clamp(0.0, 1.0) as f32 * q.height()), pos2(q.left() + (k + 1) as f32 * w - 2.0, q.bottom())), 1.0, if k == 23 { l.text } else { hex(0x66727D) });
                    }
                    ink = s.ink.watt;
                    value = s.watt.map_or(String::new(), |w| format!("{} W", net::rint(w)));
                    if value.is_empty() { "no reading".into() } else { format!("{value} now") }
                }
                _ => {
                    let c = q.center();
                    p.circle_stroke(c, 12.0, Stroke::new(2.0, hex(0x66727D)));
                    p.line_segment([c - vec2(0.0, 7.0), c + vec2(0.0, 7.0)], Stroke::new(3.0, hex(0xC4CED7)));
                    let pump = self.pump();
                    ink = pump.as_ref().map_or(Color32::WHITE, |(row, h)| self.pump_ink("dock", *row, h, self.look.inks()));
                    let say: String = pump.map_or("none found".into(), |(_, h)| h.get("rpm").num().map_or("no reading".into(), |r| format!("{} rpm", net::rint(r))));
                    value = speed(&say).to_string();
                    say
                }
            };
            let cut = |t: &str, f: FontId, c: Color32| words(ui, t, f, c, r.width() - 24.0, 1);
            p.galley(pos2(r.left() + 12.0, r.bottom() - 40.0), cut(NAMES[i], semi(14.0), l.text), l.text);
            let mut j = LayoutJob::simple(say.clone(), FontId::proportional(12.0), l.dim, r.width() - 24.0);
            j.wrap.max_rows = 1;
            p.galley(pos2(r.left() + 12.0, r.bottom() - 22.0), ui.painter().layout_job(light(j, &[(&value, ink)])), l.dim);
            focus_ring(ui, &resp, &l, *r, 8.0);
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{}: {say}", NAMES[i])));
            if resp.clicked() {
                match i {
                    0 | 4 => self.show.drawer = Some(Hit::Temps),
                    1 | 2 => self.show.drawer = Some(Hit::Fan(if i == 2 { fan } else { 0 })),
                    _ => self.show.main = Main::Details,
                }
            }
        }
    }
    fn check_button(&mut self, ui: &mut Ui, r: Rect) {
        let l = self.look;
        let (n, t) = self.health_words();
        let resp = ui.interact(r, ui.scope_id().with("check"), Sense::click());
        let c = pos2(r.left() + 10.0, r.top() + 19.0);
        if n > 0 {
            ui.painter().text(c, Align2::CENTER_CENTER, G_WARN, icon(18.0), AMBER);
        } else {
            ui.painter().circle_stroke(c, 8.5, Stroke::new(1.5, l.dim));
            ui.painter().add(Shape::line(vec![c + vec2(-3.6, 0.0), c + vec2(-1.0, 2.8), c + vec2(3.8, -2.8)], Stroke::new(1.6, l.dim)));
        }
        ui.painter().text(pos2(r.left() + 28.0, r.top()), Align2::LEFT_TOP, "Cooling check", if resp.hovered() { semi(14.0) } else { FontId::proportional(14.0) }, l.text);
        ui.painter().text(pos2(r.left() + 28.0, r.top() + 19.0), Align2::LEFT_TOP, &t, FontId::proportional(13.0), self.health_ink("check", n));
        focus_ring(ui, &resp, &l, r.expand(4.0), 6.0);
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Cooling check: {t}")));
        if resp.clicked() {
            self.show.main = Main::Details;
        }
    }
    fn head(&self, ui: &mut Ui, r: Rect, size: f32) {
        let (h, s, tone) = self.say();
        let ink = self.tones.set("head", tone, self.look.inks());
        let a = words(ui, &h, semi(size), ink, r.width(), 1);
        let y = r.top() + a.size().y;
        ui.painter().galley(r.min, a, ink);
        let b = words(ui, &s, FontId::proportional(if size > 26.0 { 16.0 } else { 14.0 }), hex(0xE4E8EB), r.width(), 2);
        ui.painter().galley(pos2(r.left(), y + 2.0), b, self.look.dim);
        ui.interact(r, ui.scope_id().with("head"), Sense::hover()).widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{h}. {s}")));
    }
    /// the numbers beside the picture: in one row that ends at the right, or in columns
    fn number_blocks(&self, ui: &mut Ui, r: Rect, cols: Option<usize>) {
        let l = &self.look;
        let v = self.numbers();
        let size = if cols.is_some() { 18.0 } else { 20.0 };
        let widths: Vec<f32> = v.iter().map(|n| self.wide(ui, &n.0, semi(size)).max(self.wide(ui, &n.1, FontId::proportional(13.0)))).collect();
        let mut x = r.right() - widths.iter().sum::<f32>() - 28.0 * (v.len().max(1) - 1) as f32;
        for (i, n) in v.iter().enumerate() {
            let p = match cols {
                None => pos2(x, r.top()),
                Some(k) => pos2(r.left() + (i % k) as f32 * r.width() / k as f32, r.top() + (i / k) as f32 * 46.0),
            };
            x += widths[i] + 28.0;
            ui.painter().text(p, Align2::LEFT_TOP, &n.0, semi(size), n.3);
            ui.painter().text(p + vec2(0.0, size + 5.0), Align2::LEFT_TOP, &n.1, FontId::proportional(13.0), hex(0xC3CCD4));
            let resp = ui.interact(Rect::from_min_size(p, vec2(widths[i], 42.0)), ui.scope_id().with(("number", i)), Sense::hover());
            resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{} {}", n.1, n.0)));
            if !n.2.is_empty() {
                // where the room comes from is a sentence about what was put in: plain
                let mine: Vec<(&str, Color32)> = n.4.map(|c| tone::numbers(&n.2).into_iter().map(|v| (v, c)).collect()).unwrap_or_default();
                resp.on_hover_text(light(job(&[(&n.2, FontId::proportional(13.0), l.text)]), &mine));
            }
        }
    }

    // ---- the page ----
    /// the big picture with what can be pressed in it
    fn stage(&mut self, ui: &mut Ui, r: Rect, side: Vec2) -> Vec<(Hit, Rect)> {
        self.picture(ui, r, self.show.theme, false, side)
    }
    fn stage_hits(&mut self, ui: &mut Ui, r: Rect, hits: Vec<(Hit, Rect)>) {
        let l = self.look;
        let mut met: Vec<Hit> = vec![];
        // a limit lies over what is behind it
        for (i, (h, at)) in hits.into_iter().enumerate() {
            let at = at.intersect(r);
            // the same thing can be pressed at two places: the keyboard and a screen reader meet it once
            let once = matches!(h, Hit::Limit(..)) || !met.contains(&h);
            met.push(h);
            let sense = match h {
                Hit::Limit(..) => Sense::DRAG | Sense::CLICK,
                _ if once => Sense::click(),
                _ => Sense::CLICK,
            };
            let resp = ui.interact(at, ui.scope_id().with(("hit", i)), sense);
            match h {
                Hit::Limit(x46, deg) => {
                    let resp = resp.on_hover_cursor(CursorIcon::ResizeHorizontal);
                    if let Some(q) = resp.interact_pointer_pos().filter(|_| resp.dragged()) {
                        let t = net::rint(46.0 + ((q.x - r.left() - x46) / deg) as f64).clamp(45.0, 90.0);
                        if t != self.show.shot.limit {
                            self.target = Some((self.live.active(), t, win::awake_ms() + 700));
                            self.target_note.clear();
                        }
                    }
                    if self.target.is_some() {
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
                    }
                }
                Hit::Fan(k) => {
                    if once {
                        let f = &self.show.shot.fans[k];
                        let say = format!("{}, {}, {}", f.name, f.words().0, f.words().1);
                        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{say}. Press for its details")));
                        focus_ring(ui, &resp, &l, at, 6.0);
                    }
                    if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        self.show.drawer = if self.show.drawer == Some(h) { None } else { Some(h) };
                    }
                }
                Hit::Temps => {
                    if once {
                        let s = &self.show.shot;
                        let t = |n: &str, v: Option<f64>, word: &str| v.map_or(format!("{n} no reading"), |v| format!("{n} {}, {word}", t1(v)));
                        let say = format!("{}{}, limit {} °C", t("CPU", s.cpu, s.ink.cpu_word), s.gpu.map_or(String::new(), |g| format!(", {}", t("GPU", Some(g), s.ink.gpu_word))), net::rint(s.limit));
                        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Temperatures: {say}. Press for all of them")));
                        focus_ring(ui, &resp, &l, at, 6.0);
                    }
                    if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        self.show.drawer = if self.show.drawer == Some(h) { None } else { Some(h) };
                    }
                }
            }
        }
    }
    /// everything but the row of tabs; `r` is all there is for it
    fn overview(&mut self, ui: &mut Ui, r: Rect) {
        let l = self.look;
        self.show.shot = self.read_shot();
        self.move_on();
        let bar = self.bar_height();
        let page = Rect::from_min_max(r.min, pos2(r.right(), r.bottom() - bar));
        let place = THEMES[self.show.theme].place;
        within(ui, page, |ui| {
            ScrollArea::vertical().id_salt("over").max_height(page.height()).min_scrolled_height(page.height()).auto_shrink([false, false]).show(ui, |ui| {
                follow(ui);
                ui.spacing_mut().item_spacing.y = 0.0;
                let w = page.width();
                // what went wrong comes first, as on the page with the numbers
                Frame::NONE.inner_margin(Margin::symmetric(GAP as i8, 0)).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    let note = self.glanced().map(|r| r.note).unwrap_or_default();
                    let lost = self.live.auto.lost().join(" ");
                    let unsaved = Some(self.target_note.clone()).filter(|t| t.starts_with("Not saved")).unwrap_or_default();
                    for t in [self.load_error.clone(), unsaved, if bar > 0.0 { String::new() } else { self.status.clone() }, note, lost] {
                        if !t.is_empty() {
                            ui.add(Label::new(self.tint(&t, l.dim, 14.0)).wrap());
                        }
                    }
                    self.drive_place(ui);
                    self.health(ui);
                });
                let top = ui.next_widget_position().y;
                let left = (page.bottom() - top).max(0.0);
                let x = page.left();
                if w < 900.0 {
                    // one below the other
                    let inner = w - 2.0 * GAP;
                    let n = self.numbers().len();
                    let cols = ((inner / 130.0) as usize).clamp(2, 4);
                    let nums = (n.div_ceil(cols) as f32) * 46.0;
                    let seg = self.profile_rows(ui, inner);
                    let two = inner >= 560.0;
                    let docks = if inner >= 480.0 { 4 } else { 2 };
                    let dock = 6usize.div_ceil(docks) as f32 * 104.0;
                    let low = 14.0 + seg + 14.0 + if two { 40.0 } else { 92.0 } + 14.0 + dock + 8.0;
                    let stage = (left - 66.0 - nums - low).max((w * 0.72).clamp(300.0, 440.0));
                    // there the fans have rows of their own below the picture
                    let rows = self.show.shot.fans.len().div_ceil((((w - 16.0) / 186.0) as usize).max(1)) as f32;
                    let stage = if place == Place::Corner { stage.max(260.0 + 84.0 * rows) } else { stage };
                    // many fans in Orbit have their names in a list below the ring
                    let fans = self.show.shot.fans.len();
                    let stage = if place == Place::Side && fans > 3 { stage.max(w.min(440.0) + crate::app::looks::list_high(fans, w)) } else { stage };
                    let (all, _) = ui.allocate_exact_size(vec2(w, 66.0 + nums + stage + low), Sense::hover());
                    let y = all.top();
                    self.head(ui, at(x + GAP, y + 4.0, inner, 56.0), 26.0);
                    self.number_blocks(ui, at(x + GAP, y + 66.0, inner, nums), Some(cols));
                    let sr = at(x, y + 66.0 + nums, w, stage);
                    let hits = self.stage(ui, sr, Vec2::ZERO);
                    let y = sr.bottom() + 14.0;
                    let k = at(x + GAP, y + seg + 14.0, if two { inner / 2.0 - 12.0 } else { inner }, 38.0);
                    let e = if two { at(x + GAP + inner / 2.0 + 12.0, k.top(), inner / 2.0 - 12.0, 38.0) } else { at(x + GAP, k.bottom() + 14.0, inner, 38.0) };
                    self.controls(ui, at(x + GAP, y, inner, seg), k, e);
                    let (y, dw) = (e.bottom() + 14.0, (inner + 8.0) / docks as f32 - 8.0);
                    let d: Vec<Rect> = (0..6).map(|i| at(x + GAP + (i % docks) as f32 * (dw + 8.0), y + (i / docks) as f32 * 104.0, dw, 96.0)).collect();
                    self.dock(ui, &d);
                    self.stage_hits(ui, sr, hits);
                    return;
                }
                // with many profiles, or little width, the buttons take more rows: what stands below them gives way
                let more = match place {
                    Place::Top => self.profile_rows(ui, 400.0) - 38.0,
                    Place::Corner => self.profile_rows(ui, 340.0) - 38.0,
                    Place::Side => self.profile_rows(ui, 320.0) - 38.0,
                    Place::Row => self.row_height(ui, w - 48.0) - 38.0,
                };
                let blocks = self.numbers().len().div_ceil(3) as f32 * 46.0;
                let least = match place { Place::Side => 548.0 + blocks + more, Place::Row => 540.0 + (more - 52.0).max(0.0), _ => 540.0 + more };
                let (all, _) = ui.allocate_exact_size(vec2(w, left.max(least)), Sense::hover());
                let (y, h) = (all.top(), all.height());
                match place {
                    Place::Top | Place::Row => {
                        self.head(ui, at(x + 24.0, y + 6.0, w * 0.42, 66.0), 30.0);
                        self.number_blocks(ui, at(x + w * 0.45, y + 16.0, w * 0.55 - 24.0, 46.0), None);
                        let low = if place == Place::Top { 176.0 } else { 92.0 } + more;
                        let sr = at(x, y + 84.0, w, h - 84.0 - low);
                        let hits = self.stage(ui, sr, Vec2::ZERO);
                        let b = sr.bottom();
                        if place == Place::Top {
                            let cx = x + w - 24.0 - 400.0;
                            self.controls(ui, at(cx, b + 64.0, 400.0, 38.0 + more), at(cx, b + 16.0, 400.0, 38.0), at(cx, b + 116.0 + more, 400.0, 38.0));
                            let dw = ((cx - 24.0 - x - 24.0) + 8.0) / 4.0 - 8.0;
                            let d: Vec<Rect> = (0..4).map(|i| at(x + 24.0 + i as f32 * (dw + 8.0), b + 16.0, dw, 140.0)).collect();
                            self.dock(ui, &d);
                        } else {
                            self.row(ui, at(x + 24.0, b + 26.0, w - 48.0, 40.0));
                        }
                        self.stage_hits(ui, sr, hits);
                    }
                    Place::Corner => {
                        self.head(ui, at(x + 16.0, y + 4.0, w * 0.42, 66.0), 30.0);
                        self.number_blocks(ui, at(x + w * 0.45, y + 14.0, w * 0.55 - 24.0, 46.0), None);
                        let sr = at(x, y + 78.0, w, h - 78.0);
                        let hits = self.stage(ui, sr, vec2(372.0, more));
                        let (cx, b) = (x + w - 24.0 - 340.0, sr.bottom() - 156.0 - more);
                        self.controls(ui, at(cx, b + 48.0, 340.0, 38.0 + more), at(cx, b, 340.0, 38.0), at(cx, b + 102.0 + more, 196.0, 38.0));
                        self.check_button(ui, at(cx + 212.0, b + 102.0 + more, 128.0, 38.0));
                        self.stage_hits(ui, sr, hits);
                    }
                    Place::Side => {
                        let sw = 352.0;
                        let sr = at(x + 8.0, y, w - sw - 40.0, h - 16.0);
                        let hits = self.stage(ui, sr, Vec2::ZERO);
                        let (cx, mut yy) = (x + w - sw - 16.0, y + 4.0);
                        self.head(ui, at(cx, yy, sw, 80.0), 30.0);
                        yy += 88.0;
                        self.number_blocks(ui, at(cx, yy, sw, blocks), Some(3));
                        yy += blocks + 12.0;
                        ui.painter().rect_filled(at(cx, yy, sw, 176.0 + more), 8.0, l.card);
                        self.controls(ui, at(cx + 16.0, yy + 66.0, sw - 32.0, 38.0 + more), at(cx + 16.0, yy + 16.0, sw - 32.0, 38.0), at(cx + 16.0, yy + 122.0 + more, sw - 32.0, 38.0));
                        yy += 184.0 + more;
                        let (dw, dh) = (sw / 2.0 - 4.0, ((sr.bottom() - yy + 8.0) / 3.0 - 8.0).clamp(76.0, 120.0));
                        let d: Vec<Rect> = (0..6).map(|i| at(cx + (i % 2) as f32 * (dw + 8.0), yy + (i / 2) as f32 * (dh + 8.0), dw, dh)).collect();
                        self.dock(ui, &d);
                        self.stage_hits(ui, sr, hits);
                    }
                }
            });
        });
        if bar > 0.0 {
            within(ui, Rect::from_min_max(pos2(r.left() + GAP, r.bottom() - bar), pos2(r.right() - 10.0, r.bottom())), |ui| self.save_bar(ui));
        }
        if self.show.drawer.is_some() {
            self.drawer(ui, Rect::from_min_max(pos2((page.right() - 388.0).max(page.left()), page.top()), page.max));
        }
        if self.show.picker {
            self.picker(ui, page);
        }
    }
    /// the profiles have this much between the other controls of the row
    fn row_middle(w: f32) -> f32 {
        w - 308.0 - 132.0 - 208.0 - 72.0
    }
    /// 38 when all controls fit beside each other, else the profiles have a line of their own below
    fn row_height(&self, ui: &Ui, w: f32) -> f32 {
        if self.profile_rows(ui, Self::row_middle(w)) <= 38.0 { 38.0 } else { 52.0 + self.profile_rows(ui, w) }
    }
    /// the controls in one row: limit, profiles, learning, the cooling check
    fn row(&mut self, ui: &mut Ui, r: Rect) {
        let (k, c, e) = (308.0, 132.0, 208.0);
        let (sw, h) = (Self::row_middle(r.width()), self.row_height(ui, r.width()));
        let seg = if h <= 38.0 { at(r.left() + k + 24.0, r.top(), sw, h) } else { at(r.left(), r.top() + 52.0, r.width(), h - 52.0) };
        self.controls(ui, seg, at(r.left(), r.top(), k, 38.0), at(r.left() + k + sw + 48.0, r.top(), e, 38.0));
        self.check_button(ui, at(r.right() - c, r.top(), c, 38.0));
    }

    // ---- details of one thing ----
    fn fact(&self, ui: &mut Ui, name: &str, value: &str, c: Color32) {
        self.fact_lit(ui, name, value, c, &[]);
    }
    /// a fact whose words are plain but for the values in them
    fn fact_lit(&self, ui: &mut Ui, name: &str, value: &str, c: Color32, values: &[(&str, Color32)]) {
        let w = ui.available_width();
        let mut j = LayoutJob::simple(value.into(), semi(14.0), c, w * 0.62);
        j.wrap.max_rows = 3;
        let v = ui.painter().layout_job(light(j, values));
        let n = words(ui, name, FontId::proportional(14.0), self.look.dim, w - v.size().x - 12.0, 2);
        let (r, resp) = ui.allocate_exact_size(vec2(w, v.size().y.max(n.size().y) + 4.0), Sense::hover());
        ui.painter().galley(r.min, n, self.look.dim);
        ui.painter().galley(pos2(r.right() - v.size().x, r.top()), v, c);
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{name}: {value}")));
    }
    fn drawer(&mut self, ui: &mut Ui, r: Rect) {
        let l = self.look;
        let Some(what) = self.show.drawer.filter(|h| !matches!(h, Hit::Fan(i) if *i >= self.show.shot.fans.len())) else {
            self.show.drawer = None;
            return;
        };
        // nothing under it can be pressed
        ui.interact(r, ui.scope_id().with("drawer"), Sense::CLICK | Sense::DRAG);
        ui.painter().rect_filled(r, CornerRadius { nw: 8, ne: 0, sw: 8, se: 0 }, l.panel);
        ui.painter().rect_stroke(r, CornerRadius { nw: 8, ne: 0, sw: 8, se: 0 }, Stroke::new(1.0, hex(0x27313A)), StrokeKind::Inside);
        let title = match what {
            Hit::Fan(i) => self.show.shot.fans[i].name.clone(),
            _ => "Temperatures".into(),
        };
        let inner = r.shrink2(vec2(20.0, 16.0));
        within(ui, inner, |ui| {
            ui.set_width(inner.width());
            ui.horizontal(|ui| {
                let g = words(ui, &title, semi(22.0), l.text, inner.width() - 90.0, 1);
                ui.label(g);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let shut = self.button(ui, "", "Close", true).clicked() || ui.input(|i| i.key_pressed(Key::Escape)) && !self.held;
                    if shut {
                        self.show.drawer = None;
                    }
                });
            });
            let h = ui.available_height();
            ScrollArea::vertical().id_salt(("drawer", title.clone(), match what { Hit::Fan(i) => i, _ => 99 })).max_height(h).auto_shrink([false, false]).show(ui, |ui| {
                follow(ui);
                ui.set_width(ui.available_width() - 10.0);
                match what {
                    Hit::Fan(i) => self.fan_facts(ui, i),
                    _ => self.temp_facts(ui),
                }
            });
        });
    }
    fn big_words(&self, ui: &mut Ui, a: &str, b: &str, c: Color32, second: Color32) {
        ui.horizontal(|ui| {
            ui.label(RichText::new(a).font(semi(44.0)).color(c));
            // of the line beside it only a speed takes the second colour
            let plain = if second == self.look.faint { second } else { self.look.dim };
            let mut j = LayoutJob::default();
            j.append(b, 0.0, TextFormat { font_id: FontId::proportional(14.0), color: plain, valign: Align::Center, ..Default::default() });
            ui.add(Label::new(light(j, &[(speed(b), second)])).wrap());
        });
    }
    fn sub_head(&self, ui: &mut Ui, t: &str) {
        ui.add_space(8.0);
        ui.label(RichText::new(t).font(semi(14.0)).color(self.look.text));
    }
    fn fan_facts(&mut self, ui: &mut Ui, i: usize) {
        let l = self.look;
        let f = self.show.shot.fans[i].clone();
        let (a, b) = f.words();
        let [ink, rpm_ink] = self.show.shot.ink.fan(i);
        self.big_words(ui, &a, &b, ink, rpm_ink);
        let head = self.live.status.as_ref().and_then(|s| s.j.get("headers").items().get(f.row).copied().cloned());
        let yes = |t: f64, u: &str| if net::rint(t) == 0.0 { "nothing".to_string() } else { format!("{}{u}", net::signed(net::rint(t))) };
        match head {
            Some(h) => {
                self.header_plot(ui, f.row, &h, None, None, false);
                self.sub_head(ui, "Why this speed");
                let src = Self::follows(&h);
                let temp = h.get("sourceTemp").num();
                let c = self.temp_ink(&format!("facts {} follows", f.row), &self.hot_key(&src), temp, 1, l.inks()).1;
                let say = format!("{}{}", self.source_word(&h.get("source").items().iter().map(|s| s.text()).collect::<Vec<_>>()), temp.map_or(", no reading".into(), |t| format!(", {}", t1(t))));
                self.fact_lit(ui, "Follows", &say, if c == l.faint { c } else { l.text }, &[(&temp.map_or(String::new(), t1), c)]);
                self.fact(ui, "Its curve asks for", &h.get("curvePct").num().map_or("not known".into(), |p| format!("{}%", net::rint(p))), self.ask_ink("facts", f.row, h.get("curvePct").num()));
                self.fact(ui, "Learned on top", &if self.live.ctl.learning && self.live.profiles.learning { yes(f.learned, "%") } else { "off".into() }, l.text);
                self.fact(ui, "Turns at", &f.rpm.map_or("no reading".into(), |r| format!("{} rpm", net::rint(r))), rpm_ink);
                self.fact(ui, "What it cools", &role_word(&h.get("role").text()), l.text);
                let held = self.live.ctl.pins.iter().find(|p| p.0.eq_ignore_ascii_case(&f.name)).map(|p| format!("{}%", p.1));
                self.fact(ui, "Held at one speed", held.as_deref().unwrap_or("no"), l.text);
                let mode = match h.get("mode").text().as_str() { "software" => "this app".to_string(), "dry-run" => "a dry run, nothing is set".into(), "monitor" => "nobody, it is only watched".into(), _ => "the board".into() };
                self.fact(ui, "Set by", &mode, l.text);
                let why = h.get("learnWhy").text();
                if !why.is_empty() {
                    ui.add(Label::new(self.dim(format!("Learning: {why}."))).wrap());
                }
            }
            None => {
                self.curve_card(ui);
                self.sub_head(ui, "Why this speed");
                let now = self.now()[2];
                let follows = self.temp_ink("facts follows", &self.hot_key(&["cpu".into(), "gpu".into()]), now, 1, l.inks()).1;
                let say = format!("hotter of CPU and GPU{}", now.map_or(", no reading".into(), |t| format!(", {}", t1(t))));
                self.fact_lit(ui, "Follows", &say, if follows == l.faint { follows } else { l.text }, &[(&now.map_or(String::new(), t1), follows)]);
                let max = self.was.num("maxRpm").max(1.0);
                self.fact(ui, "Its curve asks for", &self.lap_curve(now).map_or("not known".into(), |r| format!("{} rpm", net::rint(r))), self.ask_ink("facts", 0, self.lap_curve(now).map(|r| r * 100.0 / max)));
                self.fact(ui, "Learned on top", &if self.live.ctl.learning && self.live.profiles.learning { yes(self.lap_row().get("trimRpm").num().unwrap_or(0.0), " rpm") } else { "off".into() }, l.text);
                self.fact(ui, "Held at one speed", &self.live.ctl.pin_rpm.map_or("no".into(), |r| format!("{r} rpm")), l.text);
                if let Some(s) = self.step() {
                    self.fact(ui, "Step", &if s == 0 { "set by the firmware".into() } else { format!("{s} of 7") }, l.text);
                }
            }
        }
    }
    fn temp_facts(&mut self, ui: &mut Ui) {
        let l = self.look;
        let s = self.show.shot.clone();
        self.big_words(ui, &s.cpu.map_or("-".into(), |t| format!("{}°", net::rint(t))), &format!("CPU, your limit is {} °C", net::rint(s.limit)), s.ink.cpu, l.dim);
        self.past_plot(ui);
        self.sub_head(ui, "All readings");
        let one = |ui: &mut Ui, i: usize, name: &str, k: &str, t: Option<f64>| {
            let (tone, c) = self.temp_ink(&format!("facts temps {i}"), k, t, 1, l.inks());
            let say = t.map_or("no reading".into(), |t| if tone == Tone::Grey { t1(t) } else { format!("{}, {}", t1(t), tone.word()) });
            self.fact_lit(ui, name, &say, if tone == Tone::Grey { c } else { l.text }, &[(&t.map_or(String::new(), t1), c), (state_word(tone.word()), c)]);
        };
        let ts: Vec<J> = self.live.status.as_ref().map(|s| s.j.get("temps").items().into_iter().cloned().collect()).unwrap_or_default();
        if ts.is_empty() {
            for (i, (n, k, t)) in [("CPU", "cpu", s.cpu), ("GPU", "gpu", s.gpu)].into_iter().enumerate() {
                one(ui, i, n, k, t);
            }
        }
        for (i, t) in ts.iter().enumerate() {
            let k = t.get("key").text();
            one(ui, i, &temp_name(&k, &t.get("name").text()), &k, t.get("value").num());
        }
        self.sub_head(ui, "PC");
        for (v, n, _, c, _) in self.numbers() {
            self.fact(ui, &n, &v, c);
        }
    }
    /// the CPU's last 8 minutes against the limit
    fn past_plot(&self, ui: &mut Ui) {
        let (l, s, h) = (&self.look, &self.show.shot, &self.show.hist);
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 150.0), Sense::hover());
        let a = Rect::from_min_max(r.min + vec2(34.0, 8.0), r.max - vec2(6.0, 22.0));
        let hi = h.peak().map_or(90.0, |p| p.0.max(90.0));
        let y = |t: f64| a.bottom() - ((t - 30.0) / (hi - 30.0)).clamp(0.0, 1.0) as f32 * a.height();
        let p = ui.painter();
        for t in [40.0, 60.0, 80.0] {
            p.line_segment([pos2(a.left(), y(t)), pos2(a.right(), y(t))], Stroke::new(1.0, hex(0x1D252C)));
            p.text(pos2(a.left() - 6.0, y(t)), Align2::RIGHT_CENTER, format!("{t}°"), FontId::proportional(12.0), l.dim);
        }
        let n = (a.width() / 4.0) as usize;
        let yl = y(s.limit);
        for k in 0..=n {
            let Some(t) = h.cpu((1.0 - k as f64 / n as f64) * scene::MINUTES) else { continue };
            let x = a.left() + k as f32 / n as f32 * a.width();
            p.line_segment([pos2(x, a.bottom()), pos2(x, y(t).max(yl))], Stroke::new(2.0, hex(0x8F9DAA)));
            if t > s.limit {
                p.line_segment([pos2(x, yl), pos2(x, y(t))], Stroke::new(2.0, AMBER));
            }
        }
        p.extend(Shape::dashed_line(&[pos2(a.left(), yl), pos2(a.right(), yl)], Stroke::new(1.0, l.text), 4.0, 4.0));
        p.text(pos2(a.left(), r.bottom()), Align2::LEFT_BOTTOM, "8 min ago", FontId::proportional(12.0), l.dim);
        p.text(pos2(a.right(), r.bottom()), Align2::RIGHT_BOTTOM, "now", FontId::proportional(12.0), l.text);
        let say = h.peak().map_or("Last 8 minutes: no readings yet".into(), |p| format!("Last 8 minutes: highest {}, {}", t1(p.0), scene::ago_text(p.1)));
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, &say));
        // the peak has the colour of a CPU reading
        let all = format!("{say}. Amber is over your limit.");
        let c = self.peak_ink("facts peak", 1, l.inks());
        let f = FontId::proportional(13.0);
        let j = match h.peak().map(|p| t1(p.0)).and_then(|v| all.split_once(&v).map(|(a, b)| (a.to_string(), v.clone(), b.to_string()))) {
            Some((a, v, b)) => job(&[(&a, f.clone(), l.dim), (&v, f.clone(), c), (&b, f, l.dim)]),
            None => self.dim(all),
        };
        ui.add(Label::new(j).wrap());
    }

    // ---- the themes ----
    /// one card for each theme, its picture live
    pub fn theme_cards(&mut self, ui: &mut Ui) {
        let l = self.look;
        if self.show.pics.is_empty() && self.open {
            self.show.shot = self.read_shot();
            self.move_on();
        }
        let w = ui.available_width();
        let cols = if w >= 6.0 * 150.0 { 6 } else if w >= 460.0 { 3 } else { 2 };
        let cw = ((w + 10.0) / cols as f32 - 10.0).floor();
        let (ph, h) = ((cw * 0.6).round(), (cw * 0.6).round() + 72.0);
        for (k, row) in THEMES.chunks(cols).enumerate() {
            let (r, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
            for (j, t) in row.iter().enumerate() {
                let i = k * cols + j;
                let c = at(r.left() + j as f32 * (cw + 10.0), r.top(), cw, h);
                let on = self.show.theme == i;
                let resp = ui.interact(c, ui.scope_id().with(("theme", t.id)), Sense::click());
                ui.painter().rect_filled(c, 8.0, if on || resp.hovered() { l.control } else { l.card });
                let p = Rect::from_min_size(c.min + vec2(4.0, 4.0), vec2(cw - 8.0, ph - 4.0));
                ui.painter().rect_filled(p, 0.0, scene::PAGE);
                self.picture(ui, p, i, true, Vec2::ZERO);
                let name = words(ui, t.name, semi(14.0), l.text, cw - 36.0, 1);
                ui.painter().galley(pos2(c.left() + 8.0, c.top() + ph + 6.0), name, l.text);
                let says = words(ui, t.says, FontId::proportional(12.0), l.dim, cw - 16.0, 3);
                ui.painter().galley(pos2(c.left() + 8.0, c.top() + ph + 25.0), says, l.dim);
                if on {
                    let q = pos2(c.right() - 16.0, c.top() + ph + 15.0);
                    ui.painter().add(Shape::line(vec![q + vec2(-5.0, 0.0), q + vec2(-1.5, 4.0), q + vec2(5.5, -4.5)], Stroke::new(2.0, l.text)));
                    ui.painter().rect_stroke(c, 8.0, Stroke::new(2.0, l.text), StrokeKind::Inside);
                }
                focus_ring(ui, &resp, &l, c.expand(3.0), 10.0);
                resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, format!("Theme {}. {}", t.name, t.says)));
                if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() && !on {
                    self.show.theme = i;
                    if let Err(e) = scene::write_theme(&self.cfg, i) {
                        self.status = format!("The theme is not kept for the next start: {e}");
                    }
                }
            }
            ui.add_space(8.0);
        }
    }
    fn picker(&mut self, ui: &mut Ui, page: Rect) {
        let l = self.look;
        let w = page.width() - 24.0;
        let cols = if w - 32.0 >= 900.0 { 6 } else if w - 32.0 >= 460.0 { 3 } else { 2 };
        let cw = ((w - 32.0 + 10.0) / cols as f32 - 10.0).floor();
        let h = (54.0 + (6.0 / cols as f32) * ((cw * 0.6).round() + 80.0) + 14.0).min(page.height() - 12.0);
        let r = at(page.left() + 12.0, page.top() + 4.0, w, h);
        ui.interact(r, ui.scope_id().with("picker"), Sense::CLICK | Sense::DRAG);
        ui.painter().rect(r, 8.0, l.panel, Stroke::new(1.0, l.edge), StrokeKind::Inside);
        within(ui, r.shrink2(vec2(16.0, 10.0)), |ui| {
            ui.set_width(w - 32.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Theme").font(semi(18.0)).color(l.text));
                if w > 420.0 {
                    ui.label(RichText::new("Your readings, drawn six ways. Press one.").size(13.0).color(l.dim));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if self.button(ui, "", "Close", true).clicked() || ui.input(|i| i.key_pressed(Key::Escape)) && !self.held {
                        self.show.picker = false;
                    }
                });
            });
            let left = ui.available_height();
            ScrollArea::vertical().id_salt("themes").max_height(left).auto_shrink([false, false]).show(ui, |ui| {
                follow(ui);
                ui.set_width(w - 32.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                self.theme_cards(ui)
            });
        });
    }

    /// the window but for Settings
    pub fn main_page(&mut self, ui: &mut Ui) {
        let r = ui.max_rect();
        let (h, tabs) = self.tabs_at(ui, r);
        self.tabs_first(ui, &tabs);
        let body = Rect::from_min_max(pos2(r.left(), r.top() + h), r.max);
        if self.show.main == Main::Overview {
            self.overview(ui, body);
        } else {
            within(ui, Rect::from_min_max(pos2(body.left() + 16.0, body.top()), pos2(body.right() - 10.0, body.bottom())), |ui| {
                // a point moved in the chart waits for Save here too
                let h = ui.available_height() - self.bar_height();
                ScrollArea::vertical().id_salt("dash").max_height(h).min_scrolled_height(h).auto_shrink([false, false]).show(ui, |ui| {
                    follow(ui);
                    ui.set_width(ui.available_width() - 8.0);
                    self.dashboard(ui);
                });
                self.save_bar(ui);
            });
        }
        self.tabs_last(ui, &tabs);
    }
}
