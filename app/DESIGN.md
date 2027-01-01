# DESIGN.md - fan-curve app (WPF)
Base: BASE-DESIGN-GUIDE.md (rule IDs refer to it)
Motion: MOTION-GUIDE.md (K IDs refer to it)

The code reads every token below from one place: `MainWindow.Tokens` in `app/MainWindow.cs`. Change a value there and here together.

## Tokens
| Token | Value | Base rule |
|---|---|---|
| color.accent | Windows accent (Fluent `AccentFillColorDefaultBrush`), on the primary action only | C-1, C-2, C-6 |
| color.neutral | Fluent theme brushes (`SubtleFillColorSecondaryBrush`, `SubtleFillColorTertiaryBrush`, `TextFillColorSecondaryBrush`) | C-4, C-7, P-1 |
| color.band.cool dark / light | blue #60CDFF / text #005A9E, graphic #0078D4 (owner: Cool blue; the Rust app writes a normal reading in the text colour, see Fans) | C-8, C-10 |
| color.band.warm dark / light | orange #FFA44F / text #A04000, graphic #CA5D00 (owner: Warm orange) | C-8, C-10 |
| color.band.hot dark / light | red #FF7B72 / text #A82317, graphic #C42B1C (owner: Hot red) | C-8, C-10, C-20 |
| color.band.tint dark / light | the band colour (light: its graphic tone) at alpha 31 / 20 (of 255) as the stat card fill, plus a 1px band edge; every text on it stays 4.5:1 or more, the dial arc and edge 3:1 or more | C-8, C-10 |
| color.text dark / light | primary #FFFFFF / #1A1A1A, secondary #D0D0D0 / #5C5C5C, tertiary #B8B8B8 / #5C5C5C, error #FF99A4 / #C42B1C | C-8 |
| color.page dark / light | #202020 / #F3F3F3 (headless render fallback when the theme gives none) | C-4 |
| color.error | Fluent `SystemFillColorCriticalBrush` (a bad cell: red border plus a one-line reason) | C-20, F-4 |
| font.ui | Segoe UI Variable (system); icons Segoe Fluent Icons, Segoe MDL2 Assets | Y-14, G-4 |
| text.body / text.dense / text.cue | 14px / 12px / 12px | Y-1 |
| text.hero / text.stat / text.title / text.display / text.icon | 28px / 20px / 28px / 40px / 16px, tabular figures | Y-8 |
| space.scale | 2 (S0: small text offsets and the invalid-box border), 4, 8, 12, 16, 20, 24 | Y-2, G-1 |
| radius.sm / md / pill | 4 / 8 / 12px (md: cards; sm: stat cards nested in the hero card, concentric; pill: the preset segment pill) | E-1, E-6, E-7 |
| border.hairline | 1px (card, pill, segmented track and pill, footer and curve dividers) | E-1 |
| box.max | 240px (a number box, settings or curve table, never stretches past this, so the value stays near its label) | G-1 |
| target.min | 32px (number box, remove) | I-1 |
| stepper.inline | 24px (the - and + inside a number box's right edge, Fluent NumberBox style; arrow keys and the wheel step too) | I-1, G-4 |
| row.form / form.label | 40px form row / 128px label column; the control column starts right after it, shared by every row | G-1, G-3 |
| panel.min / panel.max / panel.share | 320px / 440px / 40% of the page (the Settings panel width) | Z-22 |
| dash.min | 560px (the dashboard width kept beside a pushed panel; less = the panel overlays) | Z-22, G-3 |
| color.panel dark / light | #2B2B2B / #FBFBFB (the panel fill, one layer above color.page) | C-4, A-8 |
| dial.stat / dial.stroke | 72px / 6px (CP-31 arc gauges, one size for all five stat cards, Room included; room dial 10 to 40 °C; CPU power dial 0 to 150 W) | CP-31 |
| power.band | CPU power card bands: Light (cool) under 45 W, Busy (warm) 45 to 100 W, Heavy (hot) 100 W or more, colour plus the word (`Tokens.PowerWarmW`, `PowerHotW`, `DialPowerMaxW`); the Rust app measures against the highest power the CPU is known to reach, see "One colour rule" | C-10 |
| card.min | 140px (the narrowest stat card; the even grid below picks the column count from it) | G-1 |
| glyph.add / glyph.remove / glyph.delete | Segoe Fluent Icons U+E710 / U+E738 / U+E74D at text.icon (curve table steppers + and -, and the trash button), one family, size and baseline | G-4, I-1 |
| glyph.settings / glyph.back | Segoe Fluent Icons U+E713 / U+E72B at text.icon (the Settings button, the Back button) | G-4 |
| press.scale | 0.97 | K-16 |
| motion.personality | calm | K-28 |
| motion.feedback | 100ms | K-1, K-16 |
| motion.state | 150ms | K-1 |
| motion.panel | 200ms: the Settings panel slides in from the right, ease-out (reduced motion: fade only); a Tuning group's 200ms opacity fade when it opens | K-1, K-4 |
| motion.entrance | 250ms fade with a short rise, cards staggered 40ms apart, first 8 only (CP-22) | K-1, K-9, K-16 |
| repeat.delay / repeat.interval | 400ms / 80ms (number box step buttons held down) | I-3 |
| balloon | 3000ms (tray hint) | Z-25 |
| motion.reduced | Windows "Show animations" off (`SystemParameters.ClientAreaAnimation` false): fade only, no rise | K-4 |
| tooltip.delay | WPF default (about 400ms) | Z-25 |
| segmented.max | 360px wide (Quiet / Balanced / Cool, CP-28) | Z-10 |
| fans.row | a 40px minimum row: name column (star), rpm column 112px, percent column 112px; 12px between rows, no dividers | G-1, T-3, SL-2 |
| fans.bar | 1.x: 4px percent bar, radius 2px: neutral fill (TextFillColorSecondaryBrush) on a subtle track (ControlStrokeColorDefaultBrush), no accent | C-2, SL-5 |
| temps.cell | 132px wide, value at text.stat over its label at text.dense, 8px across and 12px down between cells, no box | G-1, SL-2 |
| header.chart | 220px tall per-header curve (v1.1.1), drawn by the Curve chart's own code (PlotCurve, one copy): 0 / 25 / 50 / 75 / 100 gridlines with a "%" unit title, x ticks every 10 °C with the source as the axis title ("CPU (°C)"), the curve 2.5px accent with numbered 12px points, the dashed "now N °C" line at the source temp (its label beside the line top, right else left; the left spot may start in the margin up to the y title, never slid next to a point number), the grey curve dot there (curvePct), the caution ring and dashed set line at the percent set labelled "N% set (N rpm actual)" and "curve N%"; v1.1.1: the set label sits next to its own line (on it, above or under it, anywhere along it), never at the end of a leader; only the curve label may take a leader, and a leader never crosses the curve nor runs up or down the now line; narrow: "N% set" and "curve N%" apart first, then merged, then "N% set" alone; the script's heldWhy under it in the why line's style | V-7, D-5 |
| glyph.fans / glyph.temps | Segoe Fluent Icons U+EC4A / U+E9CA (the Fans card and panel section, the Temperatures card) | G-4 |
| color.health.fill dark / light | #433519 / #FFF4CE (the cooling health banner, Fluent InfoBar caution fill; `HealthFillBrush`) | C-8, C-20 |
| color.health.edge dark / light | #6B5522 / #E8D38C (its 1px edge; `HealthEdgeBrush`) | C-8, E-1 |
| color.health.icon dark / light | #FCE100 / #9D5D00 (the warning glyph on the fill, 3:1 or more; light measures 4.77:1; `HealthIconBrush`); the texts on the fill use color.text primary and secondary (light: 15.8:1 and 6.1:1) | C-8, C-10, C-20 |
| glyph.warn | Segoe Fluent Icons U+E7BA at text.icon (the health banner; the same warning glyph as the hard ceiling: both are cautions) | G-4 |
| health.banner | radius.md, border.hairline, padding 16 / 12px, 16px under it, title text.body semibold, each warning text.body with its since line at text.dense (secondary), 8px between warnings | E-1, G-1, Y-1 |
| clock.line | text.cue, secondary, tabular figures, centred under the CPU card's band word: "4850 MHz avg, 5050 max"; the Rust app since 2.0.6: "Top core 5050 MHz" (the average, low with sleeping cores, only in the tooltip); collapsed (no gap) while no clock has shown, its space kept once one has | Y-8, C-8 |
| motion.banner | 250ms (motion.entrance) fade with an 8px drop when the banner appears, ease-out; static with motion.reduced | K-1, K-4, K-22 |
| target.box | 88px (the number between - and + in "Keep CPU under", its unit inside the box; both steppers target.min, 32px, with a ControlStrongStrokeColorDefaultBrush edge, 3:1) | I-1, C-9 |
| target.save | 700ms after the last click, 1500ms after the last typed digit (a number still out of range waits for Enter or leaving the box) | L-8 |
| toast | 10000ms tray balloon with the Warning icon, once per new warning id (`Tokens.ToastMs`) | Z-25, N-1 |

## The Rust window: Settings is a full page (owner 2026-12-25: "Setting UI for fan app is shit btw", "Make it customizable maybe?")
This replaces, for the Rust app (rust/src/app/gui.rs) only, every rule below on the Settings side panel; the 1.x app keeps it.
- Settings takes the whole window (Back or Esc returns to the dashboard). From 700 px a list at the left (icon and word, accent
  bar on the open page), the page beside it at most 720 px wide; narrower, the list is a row on top.
- Pages: General (fan control, start with Windows, temperature colours, learning), Profiles, Fans or Fan curve, Advanced,
  About. Only the one that drives something shows: Fans where each header runs its own curve, Fan curve on a laptop.
  Advanced puts what is not used on this PC under a closed heading that says so.
- One setting is one row: name and one plain sentence at the left, its control in one 176 px column at the right; under
  each other below 400 px. A number box is minus, value with its unit, plus. A choice of on or off is a switch.
- One bar at the bottom holds the only Save and Revert, for every page at once; it says what is wrong or "Not saved yet",
  and is gone when nothing waits. Save is the one accent button (C-2).
- Temperature colours: blue to 55, white, orange from 60, red from 75 °C (for what has no limit of its own, and the curve chart), moved in General (`tempWarmC`, `tempHotC` in fan-curve.json);
  the fan task never reads them, so saving them restarts nothing. Power parts, GPU memory and hot spot keep their own limits.

## The Rust window: the Overview and its themes (owner 2026-12-31: "Build all and let me select tbeme on app")
The first page of the Rust app. The dashboard of the sections below is its page "All details" (without its old title row).
- Row of tabs, 52 px: Overview, All details, Settings at the left; Theme and the switch of fan control at the right; two rows
  in a narrow window. The keyboard reaches Settings and the switch first, then the controls, then the rest;
  what it reaches scrolls into sight.
- Tokens, dark (the Overview is dark in every Windows theme): page #030508, panel and card #0D1217, control #1A222D, edge
  #5F6B75, text #EEF0F2, second text #A7B0B9 (#C3CCD4 on the other pages), blue #6DB8F2 on the switch only, amber #F5BB55 only
  for the shapes of what lies over a limit, the CPU's or the GPU's own; numbers and words take the colour of a reading (see
  Fans). The picked profile is light (#DFE4E8) with dark words. This replaces the greys #202020 to
  #373737 of the Rust app; the 1.x app keeps them.
- Themes, in this order: Push (default), Streams, Slabs, Heat against air (its own warm colours), Orbit, Threads. One layer of
  readings and motion (`scene.rs`), one painter each (`looks.rs`). A fan is one row of a list with the name the app has, 1 to
  many; never a place in a case. A name that is cut keeps the number at its end.
- Words stand on clear ground in every state: the scale of the heat starts right of the large temperatures, and no edge, line or
  dot runs through a text. A test looks at the pixels under every text in all themes, sizes and scales.
- Motion means a reading: angle and air by rpm, heat by watts, shapes glide to a new reading in about 0.4 s while the number is
  the reading at once. While anything moves at least 30 pictures a second in every theme, so many that each stands for the same
  number of the screen's own; none when nothing moves, without a reading, while the window is covered whole, or with "Animation
  effects" off. A speed that was only set is no reading: grey, still, "set, not read"; in Orbit it stands on its path and the others swing beside it. A page, a theme or a panel fades in
  over 160 ms, at once with "Animation effects" off.
- Only changed tiles of 16 px that can be seen are drawn (`picture.rs`, `visible.rs`). One that was covered is drawn when it shows
  again, if it is another one by then.
- Details of one fan or of the temperatures: a panel of 388 px at the right, Close or Esc.

## Layout: dashboard and Settings panel
One window: the dashboard, and Settings as a right side panel (owner 2026-12-10). The Settings button (glyph.settings,
top right of the dashboard) opens or closes it; Back (glyph.back) and Esc close it; in overlay a click on the dimmed
dashboard closes it too. The dashboard stays visible while editing. Chosen over a second window and over the v1.0.1
draft's full-page view swap (a `ContentControl`-style host showing one view at a time): one taskbar entry, the live
numbers stay in sight while a value changes, no second window on the same config.

Rule IDs (BASE-DESIGN-GUIDE.md, section 9 and the rest), each checked on the `--render` PNGs and the `.form.json` file:
- D-1..D-6 (dashboards): the dashboard is the stat cards and the curve chart only; no explanatory paragraph and no raw
  log line on it (the chart's editing hint is the card's tooltip). D-5: each card states its latest value with its
  unit and a band word under it.
- Z-22 (side drawer): the panel is 40% of the page (panel.share), never under 320px or over 440px. Push drawer: when the
  page keeps dash.min (560px) beside the panel, the panel takes its own column and the dashboard narrows; before that
  the window first widens by the panel when the work area has room (and narrows back on close). Narrower, the panel
  overlays the dashboard on the right over a scrim.
- G-3 (density follows use): the dashboard is airy (24px page margin, the large dials); the panel is compact (16px
  margin, 40px form rows, 12px section header labels).
- C-2 (one accent): Save is the one accent action; the selected section shows with a neutral underline and fill.
- V-7 (data ink): the chart card carries no note and no extra border beyond the card hairline; nothing is added to
  the plot this round.
- A-8 (blur and acrylic only where they mean something): the elevation shadow and the scrim are on the overlay panel
  only; the window has the Mica backdrop (DWM, frame and title bar on Windows 11), the page keeps its opaque fill so
  every text stays 4.5:1.
- K-1 (motion durations): the panel slides in over motion.panel (200ms, ease-out, inside 150 to 300ms); reduced motion
  fades only.

Panel: a segmented header (icon over a short word) shows one section at a time: Curve (the point table, presets), Fans
(v1.1.0: the per-header editor), Profiles (v1.2.0: switching, the profile editor, fan holds, learning; see Profiles),
Task (task on/off and its state line, first run, the room caption, Start with Windows, the CPU watch log), Tuning
(the settings groups and Location, open in the window), Driver (the fan backend line, the CPU source line, the CPU temp
driver box, the older-source choice), About (Check for updates with the version, the config path). Headless checks
with no `--section` draw every section; `--render --section curve|task|tuning|driver|about` draws one.
The header fits at every page from 360 px (panel 320 px) up: when one word is wider than its segment, every segment
shows its glyph only (Curve U+E9D2, Fans U+EC4A, Task U+E7E8, Tuning U+E9E9, Driver U+E950, About U+E946), the word
staying its tooltip and accessible name ("Tuning section"); the words come back once all fit (a 900 px page and up
with 6 segments). `--render` writes each segment (shown, word or glyph, name, tooltip) as `tabs` in `<png>.form.json`.
The Fans segment and section are gone where the fan task never runs per-header control (see Fans); 5 segments then.

Form grid (T-3): one label column (form.label) and one control column for every number box, 40px rows; a reactive
switch sits on its own row and its numbers follow as rows with the label indented 24px, disabled while the switch is
off; the - and + steppers sit inside the box (stepper.inline); the unit is in the label, "Name (unit)" (the point
table: in the column header), never beside the box, so every row stays 40px and nothing is cut; the range shows only under a bad value, as its reason.

- Dashboard: the five stat cards (CPU, GPU, CPU power, Fan, Room (est.); CPU power only when the fan task reports it), the Fans and Temperatures cards (v1.1.0, desktop
  boards only: hidden when the fan task wrote no fan-status.json) and the curve chart, nothing else (while
  fan-status.json lists headers: the Fan curves card, one chart per driven header with its source temp and live point
  in the Curve chart's language (v1.1.1: "now" line, set line and ring, numbered points, axis titles, the held reason),
  replaces the curve chart and the Fan stat card, which drive nothing then), plus one round
  icon-only power toggle in the header (power.size 64px, glyph 28px, ring 2px): on = accent ring, accent glyph and an
  accent glow; off = neutral strong-stroke outline; the ring and glyph colours and the glow fade in Tokens.MotionStateMs (150 ms); disabled or busy = 50% opacity. Its tooltip and accessible name
  carry the state ("Fan task: on - click to turn off" / "Fan task: off - click to turn on", else the task state, e.g. not
  installed, with the toggle disabled). No pill and no state sentence (owner steer 2026-12-10; SLEEK-PLAYBOOK SL-1, SL-5).
  Every other control is in the panel.
- Rust app (owner 2026-12-25): a stat card 272px wide or more has its words at the right of the dial and is 92px high;
  a narrower one keeps them below. A speed (laptop fan gauge, rpm of the chart) is coloured as a reading (see Fans): words
  High, Max fan, Stands.
- Rust app, widths (`WIDE`, `PAIR` in `rust/src/app/gui.rs`): a stat card of 212 or more has its words beside the dial, a
  narrower one below it and without "Keep under" (the Profile card has that number); a line that does not fit uses fewer
  words (`shorter`); a shorter last row of cards fills the width. No text of the dashboard is cut (unit test): a column of the Temperatures card is as wide as the longest sensor name, the line
  under a fan's name takes two rows, and "Keep CPU under" stands above its box where one row is too short. From 860 of content width Profile stands beside
  Fans (one curve for all fans: beside the curve), both of one height. Nothing may run out of the window at the right at
  340 to 2000 (unit test).
- Stat cards, even grid: columns = min(5, floor(width / card.min)), rows = ceil(5 / columns), then columns =
  ceil(5 / rows); every card has the same width and height (Room too, same dial.stat), and a short last row is centred.
  Result: 5 in one row at about 900px and up, 3+2 at middle widths, 2+2+1 at the narrowest; never one card on a row
  beside empty space while another row has room for it.
- Check for updates, the v1.0.0 cause: the start check disabled the button and wrote nothing until it ended, with the
  download's 5 minute timeout, so a slow answer left a dead button. Now no check disables it, a click joins a running
  check, and the check has its own 15 s timeout.
- Settings panel: task on/off and its state line, the curve point table and presets, the settings groups, the fan
  backend and CPU temp driver box, location, Check for updates with the version, and the log lines. Every v1.0.0
  control is kept; none is lost in the move.
- Curve table row: point number, °C box with - and + steppers, rpm box with - and + steppers, then a trash button
  (glyph.delete) with tooltip and accessible name "Remove point N"; both steppers use the same icon family and size.
- Check for updates: a click always shows a line next to the button, the current version first: "Version x.y.z -
  checking..." at once, then "Version x.y.z - up to date", "Version x.y.z - update available: a.b.c" with an Install
  button, or "Version x.y.z - could not check: <reason>". At the first start after an update the line also says what
  happened to the fan task (restarted so it runs the new fan-curve.ps1, or turn it off and on once). When the swap
  itself stopped (swap.log ends "swap FAILED ..."), the next start says once "The last update did not finish:
  <reason>." and names what works: click Install again while Check for updates still offers the update, else (the app
  was replaced, another file such as lhm\ was not, so it reads up to date) turn the fan task off, close the app, unpack
  the release zip over the install folder, start the app and turn the task on. Never only "run Update now again".
- CPU temp driver box: one or two short lines saying when the driver is needed (CPU temp through LibreHardwareMonitor
  with no ThrottleStop or HWiNFO source) and when it is optional (an older CPU source works, so the fan already works).

## Fans (v1.1.0)
Owner 2026-12-11: see every fan and pump speed, set each header. Two dashboard cards and one panel section.

- Off on a laptop (gate r2, the owner's Blade 17 2022): Settings > Fans and the dashboard's Fans, Temperatures and Fan
  curves cards are hidden where the fan task never runs per-header control: the razer backend (the config's `backend`
  or the log's `fan backend: razer`), a Razer key in the config (`razerCli`, `pid`), or a battery (a laptop) with no
  `"headers"`; `"perHeader": true` keeps them (not on the razer backend). The dashboard there is the 1.0.2 one: a
  `fan-status.json` beside the config changes no pixel. A `fan-status.json` over 10 minutes old (FanStatus.OldSec, a
  file left by an earlier run) is ignored the same way, so it never hides the curve chart that drives the fan; under
  that, a status over 30 s old keeps the per-header view with its "numbers are old" line.

- Fans card (D-1, D-5, SL-1): one row per header that spins or is driven, the pump last. Left: the header name (text.body
  semibold) over its role and source temp in one secondary line ("Radiator, CPU 65.5 °C"; the pump: "Pump, read only
  (never written)"). Middle: the rpm at text.stat, tabular, with a smaller secondary "rpm". Right: the percent the
  script set (text.dense, tabular) over fans.bar; a header the script does not drive says "Board control" in secondary
  text with no bar (status = text, never colour alone, C-20). The Rust app draws each row's speed as an arc gauge
  instead (owner 2026-12-25; dial.stat, CP-31): the arc is the percent set, the rpm is inside it, the percent sits in
  the gap under it ("Board" when the script does not drive the header); arc, rpm and percent take the fan's colour, the
  temperature the fan follows its own with the word "cool", "warm" or "hot" (C-20). Empty headers are one secondary line under the rows. A
  status older than 30 s adds one line above the rows: "Last status at HH:mm:ss: the fan task is not running, these
  numbers are old." (announced politely, L-8). No accent anywhere on the card (C-2: Save keeps the one accent).
- One colour rule for every reading of the Rust app, page and all themes (owner 2027-01-01: "same. color coding all
  temperatures and readings, i thought we agreed on that", "just the numbers though? dont color code texts unless it's
  value such as calm busy full hot etc?", and of 2.5.3, where what is fine was white: "14 celcius under limit, that should
  be cool, blue color no? / cpu power, no color? / top core, no color? / room est no color? / did you check
  everywhere?"). Four steps and grey, one table, `rust/src/app/tone.rs`:

  | reading | blue: cool, easy | white: the normal middle | orange: high | red: too much |
  |---|---|---|---|---|
  | CPU; GPU or board with a target | 10 under it and lower | to 5 under | from 5 under | from 3 over, or the safety temperature |
  | other sensors | 5 under warm and lower | to warm | from warm | from hot |
  | room | under 25 °C | to 30 | from 30 | from 35 |
  | fan, percent of full | under 50 | to 90, or it stands on purpose | from 90 | it should turn and stands |
  | pump | holds its speed | stands, nobody asks it to turn | the cooling check finds it slower | it stands |
  | CPU power, of the highest known | under 60% | to 80% | from 80% | - |
  | top core clock, of the highest known | within 10%, or power under 45% and the CPU number not orange or red | lower | 15% lower, at the limit; never without a power sensor | - |
  | cooling check | no warnings | - | a warning | - |

  Grey = no reading or an old one. Warm / hot are the Temperature colours (60 / 75), VRM and VSoC MOS 70 / 90, GPU memory
  and hot spot 80 / 95. The state word goes by the colour of the number it speaks of. The highest power and clock: no
  hardware this app reads tells a limit, so they are the third highest reading of `thermal-log.csv`, kept in
  `fan-peak.json` (`peak.rs`), known after an hour of readings with work in it (the highest power at least twice the
  lowest). Until then power is measured against 150 W (a laptop 60 W) and a clock under load is white.
  Only a number with its unit and a word that is itself the value take a colour; names, labels, commas, the sentence under
  the state word, limits, settings and the marks of a scale stay plain. The number as shown decides; a colour holds until 1 °C
  (2%, 0.5 °C room, 3% power or clock) under its border and fades in 0.3 s (at once with "Animation effects" off). Each
  place has its own fade, each value one tone everywhere. "Should turn" = this app drives it now (no dry run, not only
  watched, not off) and asks for more than 0, for longer than a start takes (10 s, a laptop 60 s). Words stay beside the
  colours (C-20), 4.5:1 on their ground (unit test); the blue (#8AB4FF dark, #2F55C8 light) is not the accent of a switch,
  and no reading is underlined or in a box. The tray draws no reading. The line of the curve chart keeps the Temperature
  colours without blue. A test draws every page, drawer, tip and theme with marked colours: a reading that does not ask
  tone.rs fails it, unless it is named in its list `PLAIN`.
- Temperatures card: every temp the script reads (temps.cell): CPU and GPU first (labelled "fan source"), then board,
  then every board, CPU and GPU sensor by its usual name (TempNames: VRM MOS, VSoC MOS, PCH, PCIe x16, ...; never a
  raw key); the tooltip names the source key a header can use.
- Settings > Fans: the header picker (a labelled ComboBox), then the form grid (T-3, form.label): Role, Control (a
  CheckBox "Set by fan task", its label wraps), Temp source (v1.1.1: on the control column like every other field, as
  wide as that column up to box.max; a long choice wraps inside the box on the narrow panel), Min (%), Max (%), Hysteresis (°C), Smoothing, Step down (%); the Role box is
  120 px wide at least (the longest role word), so it fits the 320 px panel; nothing is cut at a 360, 620, 720, 900
  and 1100 px page (the Fans card's header names wrap on a narrow page), 100% and 150%, light and dark (--render
  writes `<png>.clip.json`: every cut text or control);
  Smoothing and Step down carry one secondary line under the box saying what they do. Then the point table (temp and
  percent number boxes in compact mode, the trash button per row, Add point; at most 8 points, at least 2) and the
  header.chart above the form with the live point. A header the script reads as a pump keeps its Role box enabled but
  shows the reason under it (F-10) and hides every other row: it stays read-only whatever is picked. Every number box
  reuses NumberBox (X-1: min, max and step from one Field per row). Validation: HeaderConfig.Errors, shown in the footer
  error line with the rest; Save stays off while any error stands.
- Save: headers first (HeaderConfig.Save under fan-curve.json.lock), then the other values as before; a headers-only
  save says "Fan headers saved; the running fan task applies them within one poll, no restart." and never restarts the
  task.
- Fan curves card (v1.1.1): one or two columns, each row as tall as its own tallest cell: no empty band under a shorter
  cell, no gap under the last row beyond the card padding (`<png>.fans.json` curvesSlack 0).
- Pump view (v1.1.1): `--render --section fans --header "System Fan #4 / Pump"` opens Settings > Fans on the pump; with
  pumpFixedPct set it shows Pump speed (Hold at a fixed speed), Fixed (%) and the warning line, all on the control column.
- Check: `--render --section fans` and the dashboard render at `--scale 100` and `--scale 150`, light and dark; the
  contrast file has no failing text on the dashboard renders (texts under the overlay scrim are dimmed by design).

## Profiles (v1.2.0)
Owner 2026-12-13: presets quiet / cool / game, switch them, total control, automatic and smart. One dashboard card, one
panel section, the tray and a hotkey; every value shown comes from fan-auto.json (the script's report) and
fan-control.json (the owner's live choices), never guessed by the app.

- Profile card (dashboard, under the stat cards, desktop and laptop): a CP-28 segmented control, Auto first, then each
  profile in the script's order (Quiet, Balanced, Cool, Game, then the owner's own); the pinned one (Auto when none)
  carries the pill (ControlFillColorDefaultBrush fill, hairline ControlStrokeColorDefaultBrush edge, semibold): neutral,
  no accent (C-2, Save keeps it). Over 6 choices a ComboBox replaces the track, so nothing wraps or truncates. Left and
  Right move focus between segments; a click pins at once (fan-control.json), no Save. Under it: "Running: <profile>
  (<why from the script>)" (polite live region), the hard ceiling line in the error colour with its reason and what it
  does (assertive live region; text, never colour alone, C-20), since v1.2.5 the lost temp line (glyph.warn and plain text
  colour: a caution, the fan is only faster than it may need; polite live region: which temp, since when, its last value,
  that it goes on counting and that turning fan control off and on ends it), the "Adjust on the fly" checkbox and one secondary line
  per fan with its trim and the learner's reason ("CPU Optional Fan +2%: 1.4 C over target: +2%"), and, when the fan
  task has not reported for 90 s, one secondary line saying a switch applies once it runs. No motion added: a switch
  is a state change shown by the pill and the line (motion only where purposeful).
- Settings > Profiles (segment glyph U+E8AB, 7 segments now; the glyph-only fallback covers the narrow panel): four
  cards in the form grid (T-3, form.label, 40px rows, NumberBox from a Field each, X-1):
  Switching (Default, Auto, Auto profile, Games, GPU load (%), Hold (s), Save switching, the hotkey line),
  Edit profile (Profile picker; CPU, GPU and board targets; learn up and down; per role shift, offset, min, max; pump
  speed behind a checkbox, 60 to 100%; on a laptop the rpm rows instead of radiator, case and pump; Save profile;
  Delete, or Reset to built-in with a reason line when a built-in has no edits (F-10); New profile name + Add profile),
  Hold a fan (per driven header a "Hold at a speed" checkbox and a 20 to 100% box; laptop: rpm 500 to 10000; Let every
  fan go), Learning (the same checkbox, what it does in two sentences, per-fan lines, Forget what it learned).
  Section buttons are standard buttons: the footer Save stays the one accent.
- Tray: Profile > (Auto, then each profile, checked = pinned; its title says what runs) and "Adjust on the fly"
  (checked = on); the tray tip adds the running profile ("Fan curve: Running, Game").
- Hotkey Ctrl+Alt+F (RegisterHotKey, no repeat): pins the next profile and shows a 3 s balloon naming it; a key taken
  by another app is said on the Switching card instead.
- Glyphs: profiles U+E8AB, hard ceiling U+E7BA, learning U+E9D9 (Segoe Fluent Icons, one family and size with the rest).
- Check: `--render` of the dashboard and `--render --expand --section profiles` at 480 and 900 px (1100 px at 150%),
  light and dark, desktop (per-header) and laptop state: clip.json `[]`; contrast fails only on texts under the
  overlay scrim (dimmed by design).

### Keep CPU under (v1.2.5)
Owner 2026-12-23: "have that number somewhere very easy to change". One row on the Profile card, right under the profile
buttons, seen at the default window size without scrolling, hovering or Settings.

- Row: "Keep CPU under" (semibold), -, the number with its unit inside the box, +, "in the <name> profile". It wraps on a
  narrow page, the name last. It always shows the profile that runs (pinned, picked by Auto, or the default). NumberBox
  with `flank`, its range from Profiles.TopRanges (X-1); typing, arrow keys, wheel and a held button work as in every
  number box; no clear button in the focused box.
- Under it one secondary line: "A lower number is cooler and louder." It adds a sentence when learning is off (the fans
  do not follow the number then) and when target mode is on (its own CPU target is in Settings, Tuning).
- No Save button and no accent (C-2). A good save says nothing: the number stands. A failed one shows the warning glyph
  and the reason in the error colour between the row and that line ("Not saved: another program is using fan-curve.json.
  Balanced stays at 75 °C."), assertive live region, and the box goes back to the number in the file; typed text that is
  not a number says so in the same place (C-20, F-4).
- The same number at once: the CPU stat card's line "Keep under 75 °C" (clock.line style, over the clock), that card's
  tooltip, the profile buttons' tooltips and the profile editor's CPU target. The editor's other unsaved edits stay.
- Settings, Tuning: the Target mode group shows only while "mode" is "target" (read again when Settings opens), so there
  is one CPU target to find.
- Check: `--target-test`; `--render` at 480, 620 and 900 px, light and dark: clip.json `[]`, no failing contrast.

## Cooling health banner and CPU clock (v1.2.2)
The fan task's `"health"` array (fan-status.json, fan-auto.json on the laptop; HOW-TO-TUNE.md, Health warnings) shows as
one Fluent InfoBar at the top of the dashboard, above the stat cards, so it is the first thing read (V-1). Caution
colour plus the warning glyph plus the words, never colour alone (C-20). Title "Cooling check: N warning(s)"; per
warning its plain sentence (what is wrong, what to check: Q-1, Q-4) and "Since d MMM HH:mm". No warning = no banner
and no gap. It is a live region (assertive) named "Cooling health warnings" (I-9). It holds no control, so it adds no
tab stop; every function stays where it was. A new warning id also raises one tray toast (the window may be hidden in
the tray); the shown ids sit in fan-health-toasted.json beside the config, an id that clears is re-armed. An id is
marked shown only once a toast could be shown (the tray exists), so a warning raised while the app was closed toasts
once at start.

The CPU clock sits under the CPU temp on its stat card, in the cue style, tabular: "4850 MHz avg, 5050 max" (Rust app: "Top core 5050 MHz"). A null
clock (no sensor, the razer path) shows no line and no gap. Once a clock has shown, a missing one (an old report, one
poll without it) keeps the line's space empty, so the stat card row never jumps.

- Check: `--render` of the dashboard at 900 and 480 px, 100% and 150%, light and dark, with no warning, one, two, and
  clocks null (tests/health.tests.ps1 section 8): clip.json `[]`, `.fans.json` healthShown / healthTitle / health / clock
  match the fixture, no en or em dash in the window text.

## Overrides (by base rule ID)
| Rule | Change | Reason |
|---|---|---|
| Y-3 | 14px body | WPF desktop tool at 96 dpi; Fluent body size is 14px |
| I-1 | 32px targets; the number box steppers 24px inside the box | desktop mouse and keyboard tool; the steppers sit at the 24px floor because arrow keys, Page Up/Down and the wheel step the same box |
| A-7 | no `impeccable detect` | WPF, not HTML: the detector cannot read it; its rules are checked on the `--render` PNGs instead |
| K-16 | hover and press feedback from the Fluent control styles | WPF has no CSS transitions; the Fluent theme animates its own states |
| C-10 | the unfilled dial track is decorative (about 1.2:1) | the value arc (3:1 or more on its card), the number and the band word carry the reading; a strong track would compete with the arc |
| G-1 | window MinWidth 480px | layouts are checked from 480px up; below it Windows never sizes the window |
| Z-11 | number boxes instead of sliders for temp and rpm | exact values; sliders were hard to set (owner) |

## Additions (repo-only rules)
| ID | Rule | Token | Self-check |
|---|---|---|---|
| X-1 | Number boxes read min, max and step from the ConfigStore Field table (or ReactiveStore fields), never a second copy | Field.Min / Max / Step | `--ui-probe` steps and clamps match the Field |
| X-2 | Each number box tooltip carries the HOW-TO-TUNE.md "Symptom it fixes" text | Symptoms table | hysteresisC tooltip says "hunting" |
