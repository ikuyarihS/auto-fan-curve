# How to tune the fan curve

A practical guide for the Razer laptop (razer backend), a desktop board (LibreHardwareMonitor backend, "lhm") and, with
the Rust version, a Lenovo ThinkPad (thinkpad backend).
Every key, default and behaviour below is taken from `fan-curve.ps1`, `app/ConfigStore.cs` and `app/README.md`.
A key missing from `fan-curve.json` takes its default. The script reads `fan-curve.json` when it starts: after a
hand edit, turn the task off and on in the app (a Save in the app restarts it for you). The one exception is the
per-header `"headers"` array (section 2a): the running script reads it again within one poll, no restart.

## 1. First run: which backend runs your fan

The app's Settings view (the Settings button at the top right of the dashboard opens it as a side panel; Driver section)
shows the backend the script logged
(`fan backend: <name> (<why>)` in the log):

| App line | Meaning |
|---|---|
| `Fan control: Razer laptop fans, set by this app itself (...)` | razer backend of the Rust version: 2000..5000 rpm in steps of 100, the real speed is shown |
| `Fan control: Razer laptop through razer-cli` | razer backend, 2000..5000 rpm in steps of 100 |
| `This Razer laptop (...) is new to this app: ...` | the Rust version on a Razer laptop nobody tried yet: no fan is set until you turn on "Let this app drive the fans" in the window; the same switch takes it back |
| `Fan control: board fan headers through LibreHardwareMonitor` | lhm backend: board fan headers, rpm sent as a percent of maxRpm |
| `Fan control: ThinkPad fan (...)` | thinkpad backend (the Rust version only): a Lenovo ThinkPad's fan, 7 steps from minRpm to maxRpm |
| `Monitor only: the fan is never changed` | backend none: temps are read, nothing is written |
| `Fan control: not in the log yet ...` | the script has not started or not logged yet |

`backend: auto` (default) tries razer, then thinkpad (the Rust version, on a Lenovo ThinkPad), then lhm, then none. In monitor only the meta line reads
`Monitor only: the curve asks for N rpm, nothing was written`, so you can still watch what the curve would do.

If you see Monitor only:
- On a desktop the lhm backend needs admin to write fan controls: the task must run elevated (`install-task.ps1` does
  this). From a non-admin run nothing is writable.
- The board's fan controller must be one LibreHardwareMonitor can write ("where the board allows it"). If none is
  writable the script logs `no writable fan found: monitor-only`. With `backend: auto` it looks again now and then
  (every 100 polls), so a driver that comes up after logon is picked up.
- Check `"backend"` in fan-curve.json is not `"none"`.
- Do you need the CPU temp driver? Only when the CPU temp comes from LibreHardwareMonitor (`cpuSource` `lhm`, no
  ThrottleStop or HWiNFO source): without it the fan follows the GPU temp only. With an older CPU source that works
  (ThrottleStop, HWiNFO) the fan already works and the driver is optional.
- No CPU temp (Settings says "the fan follows the GPU temp only"): in Settings, click Install CPU temp driver under the
  CPU source line and accept the Windows admin (UAC) prompt, then turn the task off and on (the Rust version reads the CPU by itself within a minute). The app downloads the official PawnIO
  installer and runs it only after that click and only when its signature is valid. The line then shows
  `CPU temp driver X (latest)`, or Update CPU temp driver when a newer release is out. The script logs
  `cpu driver: PawnIO installed|missing`.
- Which CPU temp sensor the fan follows: the script logs the source and the sensor once, then only when it changes:
  `cpu source: lhm`, then `cpu sensor: CPU Package` (AMD Ryzen: `Core (Tctl/Tdie)`, read when `CPU Package` is missing,
v1.1.0). When both are missing it falls back to `Core Max` and logs
  `cpu sensor: Core Max (fallback: CPU Package missing or unreadable)` once (Core Max can read 5-15 C off Package on a
  laptop, so the curve shifts); a later change logs `cpu sensor: <name> (was <old name>)`. Not repeated every poll.
- CPU load on lhm: the script reads the LibreHardwareMonitor `CPU Total` load, so the CPU watch "at load" trigger
  (`cpuWatch.loadPct`, app: CPU watch at load) works without ThrottleStop or HWiNFO.

Headless check, no window: `FanCurveApp.exe --show <fan-curve.json>` shows the config and the fan backend.

Razer laptops: the Rust version drives the fan itself, with no `razer-cli` to download (`rust/README.md`).
`fan-curve.exe -RazerInfo` shows what the laptop's fan device answers and writes nothing.

ThinkPads (the Rust version, `rust/README.md`): the fan has 7 steps instead of an rpm to set, and how fast a step turns
differs per model. `minRpm` is step 1 (the slowest), `maxRpm` is step 7 (the fastest), a speed in between is rounded up to
the next step, so read the curve as "how far between slowest and fastest" and watch the speed the window shows. Too loud at
a temp: lower that curve point until the step changes (one step is a sixth of `maxRpm` minus `minRpm`, 400 rpm with the
defaults). With the measured speeds of the 7 steps in `thinkpadRpm` the curve is in real rpm (`rust/README.md`). At the hard ceiling and with no temperature the ThinkPad's own firmware runs the fan.

## 2. Desktop with GIGABYTE Control Center (GCC) kept for lighting and drivers

GCC and this app both write fan speeds; only one may own the fans.
1. In GCC, set its Smart Fan to a fixed or default profile so it stops changing fan speeds (this is a GCC setting,
   outside this app; the app cannot see or change it). Keep GCC for lighting and driver updates.
2. Start the task (the round power button on the app dashboard), wait for `Fan control: board fan headers through LibreHardwareMonitor`.
3. Watch for a few minutes at idle: on lhm the Fan card shows the rpm read back from the board's fan sensors, and the
   log line carries `fan=<rpm>`.
4. On lhm the script cannot detect GCC: its fan check (`verifyEveryLoops`) compares only the value the script itself
   set, so an outside write never shows up as a `(re-assert)` line and is never undone. Check it by hand: with GCC
   Smart Fan on a fixed or default profile, keep a steady load (or steady idle) and watch the rpm for a few minutes.
   If `fan=<rpm>` drifts away while the logged target (`-> N rpm`, or `target=N unchanged`) stays put, GCC (or
   another tool) is still writing: fix it in GCC. (On lhm `fan=` need not equal the target, since the target is sent
   as a percent of maxRpm: watch for drift, not for the gap.)
5. `(re-assert)` applies to the razer backend only: every `verifyEveryLoops` polls (default 5, so every 15 s at
   `intervalSec` 3) the script reads the fan back and writes the rpm again when it is not in manual mode at the set
   rpm; that log line carries `(re-assert)` after the rpm, before `| why...`. The Rust version writes at most three such
   lines in 10 minutes and says so; the fan is set again every time.
6. If the rpm keeps drifting on lhm, do not fight it: set `"backend": "none"` (monitor only) and let GCC drive the
   fans, or turn GCC's fan control off for good.

Pumps and AIO coolers: the lhm backend never writes a header whose name holds pump, AIO, liquid, coolant, cooler or
water, and never a GPU fan. A pump on a generic name (e.g. a plain "Fan #2") is caught by its rpm signature and kept
read-only (section 2a); to be sure, give it `"role": "pump"` in `"headers"` (or list only your real fan headers in
`"lhmControls": ["CPU Fan", "Chassis Fan #1"]`).

## 2a. Per-header control (desktop boards, v1.1.0)

On a desktop board (lhm backend) every fan header gets its own curve, its own temp source and its own limits, so the
radiator fans can follow the CPU while the case fans follow the GPU. Nothing to install: the script detects the
headers itself on start.

Each fan curve listens to its own temperature: `headers[].source` names it (`cpu`, `gpu`, `board`, any key in
`fan-status.json` `temps`, or several = the hottest of them). The app's Settings, Fans shows and edits it per header.

Laptops: on the razer backend (Razer Blade, e.g. the Blade 17 2022) per-header control stays off (log
`headers: off on the razer backend`): the laptop's fans are driven as one pair from the single curve, exactly as
in v1.0, and the config gets no `"headers"` key. Same install and update path. It also stays off on any other backend
(razer-cli stopped resolving, so auto fell back to lhm or none) when the config has a Razer key (`razerCli`, `pid`) or
the machine has a battery (Win32_Battery present: a laptop; a failed check counts as one), log
`headers: off on a laptop (<reason>)`: nothing is detected, and neither `"headers"` in fan-curve.json nor
`hardware.json` is ever written. `"perHeader": true` in fan-curve.json turns per-header control on anyway (a desktop on
a UPS that Windows lists as a battery); it never does on the razer backend. On these machines the app hides Settings,
Fans and the dashboard's Fans cards. Either `headers: off` line is logged on a real start of the fan task (and in a
`-SimHeaders` test run), not in a plain `-SimTemps` run, which never looks at headers.

This PC (owner's parts list): GIGABYTE B650M AORUS ELITE AX (ITE IT8689E), Ryzen 7 7800X3D, GIGABYTE RTX 5070
WINDFORCE OC SFF, Thermalright Aqua Elite 360 ARGB V3 (3 radiator fans + pump), 4 JUNGLE LEOPARD Prism 6 Pro Reverse
case fans, MIK BARBATOS case. How the headers map (from the rpm the board reports):

| Header | rpm seen | What is on it | Control |
|---|---|---|---|
| CPU Optional Fan | about 1400 | the 3 radiator fans (one tach) | radiator curve from the CPU |
| System Fan #1 | about 1300 | the 4 case fans on a splitter or hub (only one fan reports rpm) | case curve from the hotter of GPU and board |
| System Fan #4 / Pump | about 3200 | the AIO pump | never written |
| CPU Fan, System Fan #2, #3 | 0 | nothing | never written |
| (GPU card) | - | the RTX 5070's own fans | the GPU keeps them; not a board header |

On a splitter all fans get the same percent but only one reports rpm, so the stall check (0 rpm two polls in a row)
sees that one fan only. The radiator reaches 70% at 85 C and 100% only at 90 C (v1.1.1, from the measured example below; 1.1.0 reached
100% at 85 C).

What the script does on start (no LLM, no app needed):
1. Lists every board fan header LibreHardwareMonitor sees, with its rpm, and gives each a role:
   - `pump`: the name holds pump, AIO, liquid, coolant, cooler or water; or `"role": "pump"` in the config; or an
     earlier run detected it (`hardware.json`); or its rpm signature: at or above `pumpRpmMin` (default 2500 rpm)
     while every other spinning header is at or below `fanRpmMax` (default 1800 rpm). A pump is never written, not
     even SetDefault, for the whole run, whatever the config says; the one opt-in exception is
     `headers[].pumpFixedPct` (v1.1.1, below). A pump on a plainly named header ("System Fan #2")
     is caught by the signature at idle and by `hardware.json` on every later start. A header caught as a pump during
     a run (the signature, or `"role": "pump"` added by a reload) is written to `hardware.json` as a pump at once, so
     it stays read-only from every later start on, even when it then reads below `pumpRpmMin` and even when the config
     names it `case` or `radiator`. Once a pump, always a pump: no config role unlocks it. To release a header wrongly
     taken for a pump, stop the fan task, delete its entry from `hardware.json` and set its role in `"headers"`.
     The limit: a plain-named pump that never shows the signature (it always runs below `pumpRpmMin`, or another
     header always spins above `fanRpmMax`) and was never named a pump looks like a case fan and is driven once it was
     seen below `pumpRpmMin`. The script cannot tell it from a fan by rpm alone: give it `"role": "pump"` in
     `"headers"` (or lower `pumpRpmMin` under its idle rpm) before the first real run.
   - `empty`: 0 rpm (nothing plugged in). Never written. A header the script never saw spinning is never written.
   - `radiator`: a header whose name holds CPU (e.g. "CPU Optional Fan").
   - `case`: any other spinning header.
2. Writes `hardware.json` next to the config: what it detected (headers, rpm, role and why, every temp).
3. When `fan-curve.json` has no `"headers"` key, adds a generated `"headers"` array (old file kept as
   `fan-curve.json.bak`). A `"headers"` key already there is never overwritten.
4. Every poll writes `fan-status.json` next to the config: per header the name, role, rpm, percent set, mode,
   source temp and smoothed temp, plus every temp it reads. Since v1.1.1 each header also has `curvePct` (the curve's
   percent at the source temp now, in minPct..maxPct), `held` and `heldWhy` (why the percent set differs: `smoothing`
   = the curve reads the smoothed temp, which lags the source temp; `hysteresis` = on the way down the curve is read
   `hysteresisC` higher, so the step holds; `easing` = at most `stepDownPct` down per poll; `stalled` = a stopped fan
   runs at max; `no-temp` = no source temp, max; `""` = on the curve), and the file has `cpuPowerW` (the CPU package
   power in watts from LibreHardwareMonitor's CPU Package or Package power sensor, 0.1 W; `null` when no sensor gives
   it); `version` stays 1. The app's Fans, Fan curves
   (each driven header's curve, temp to percent, on its own source temp, drawn as the curve chart is: "now" line, set
   line and ring, curve value, `heldWhy` under it) and Temperatures cards show it; while it lists
   headers the dashboard hides the single rpm curve chart and the Fan card, which drive nothing in this mode.

Pump guard: a header is first written only after its rpm was seen below `pumpRpmMin`, so a pump the signature missed
(the run started under load) is not driven before it is caught. The guard is checked against the `pumpRpmMin` in force
now (the lowest rpm seen against it), and pump protection only ever tightens within a run: a reload may lower
`pumpRpmMin` or raise `fanRpmMax` at once, but a looser value (a higher `pumpRpmMin`, a lower `fanRpmMax`) is logged
and waits for the next start, so a reload never opens a write to a header the guard was holding. A driven header that reads 0 rpm two polls in a row
(a stall) runs at its `maxPct`. When the script ends its loop (exit, Ctrl+C) it
puts every header it wrote back to the board default (SetDefault). Each header is written on its own (v1.2.5): one whose
write fails is tried again at every poll and goes to its board default after 3 failures in a row, its `note` in
`fan-status.json` says why, and the other fans go on. A task killed from outside (Task Scheduler End)
ends without that step: the board keeps the last percent until the next start or a reboot.

The `"headers"` array (fan-curve.json). Edit it by hand, from the app (Settings, Fans) or from outside (an LLM): the
running script reads it again within one poll (`config: headers reloaded` in the log), no restart. Every other key
is still read when the script starts. A reload is all or nothing: the whole file is checked first (plain JSON, then
every header against the rules below, the same rules as `FanCurveApp.exe --headers validate`); one bad point, one
duplicate temp or one out-of-range value refuses the whole edit (`config: reload refused` in the log, once per new
problem), the last good headers keep running, and the file is read again every poll until it passes. All or nothing
holds for curves and limits only: what in the refused file only tightens protection still applies at once, as on
start (a header given `"role": "pump"` by any entry that matches it, by name or by id, turns read-only and is
remembered in `hardware.json`; `empty`, `ignore` or `"enabled": false` puts a header back to the board; a lower
`pumpRpmMin` or a higher `fanRpmMax` holds), every poll the refused file stays. On start there is no last good set: an
entry that breaks a rule runs its role's default curve and limits (its role and `enabled` still count), every valid
entry keeps its own curve, and the log names every problem. A `null` element in `"headers"` is no entry (skipped);
`match`, `role` must be strings, `enabled` true or false, `source` a key or a list of keys.

| Field | Type | Default | Meaning |
|---|---|---|---|
| `headers[].match` | string | (required) | the header name as LibreHardwareMonitor shows it (e.g. `CPU Optional Fan`), or `<chip>/<name>` |
| `headers[].role` | string | detected | `radiator`, `case`, `pump` (read only), `empty` (never written), `ignore` (the board keeps it) |
| `headers[].enabled` | bool | true | false = the board keeps this header (SetDefault if it was written) |
| `headers[].source` | string or [strings] | radiator `["cpu"]`, case `["gpu", "board"]` | the temp the curve reads; several keys = the hottest of them. Keys: `cpu`, `gpu`, `board` (the board System sensor, else the first board temp), and every key in `fan-status.json` `temps` (e.g. `board.vrmmos`, `gpu.gpumemoryjunction`, `cpu.ccd1tdie`). A key stays with its sensor: when that one is not read any more its last reading goes on counting, never another sensor's (v1.2.5) |
| `headers[].curve` | [[temp C, percent], ...] | by role, below | 2 points or more (the app adds up to 8), each point exactly two numbers, temps strictly rising (a temp listed twice is refused), temps 0..120, percent never dropping, 0..100 |
| `headers[].minPct`, `headers[].maxPct` | number, 0..100 | 35, 100 | the percent is held inside these |
| `headers[].hysteresisC` | number, 0..20 | 3 | on the way down the curve is read this many C higher (no hunting) |
| `headers[].emaAlpha` | number, 0.05..1 | 0.3 | smoothing: the weight of each new reading (1 = no smoothing; 0.3 settles in about 10 s at 3 s polls) |
| `headers[].stepDownPct` | number, 0.5..100 | 2 | most percent it slows per poll; speeding up is at once |
| `headers[].pumpFixedPct` | whole number, 60..100 | absent | a pump only (v1.1.1, opt in; Settings > Fans, Pump speed, Hold at a fixed speed): the fan task holds the pump at this percent every poll, no curve; absent = the pump is never written. Under 60 or not whole is refused. Put back to the board default when the task stops cleanly (Turn off, the end of a run). With `-DryRun` nothing is written: the log says "dry-run: would set" and `fan-status.json` shows the pump in mode `dry-run`, never `fixed`. A killed task: see below the table |
| `pumpRpmMin`, `fanRpmMax` | number (rpm) | 2500, 1800 | the pump rpm signature (top-level keys, hot reloaded with the headers; within a run only a tighter value applies, a looser one waits for the next start) |

A killed fan task and `pumpFixedPct` (fail-safe high, kept on purpose): a task that is killed (Task Manager, End task,
a crash) never runs its exit restore, so a pump held at `pumpFixedPct` stays at that percent, not
the board's own pump curve. That is the safe side: a pump that runs too fast is louder, never hotter. Its fans go on at
their last percent too. It stays so until the PC restarts (the board takes every header back at boot) or a fan task run
that wrote it stops cleanly: start the task once with `pumpFixedPct` still set and turn it off (a run without the key
never wrote the pump, so it does not put it back). `-RestoreAuto` (the app's Turn off) reports the task's own exit
restore only when the log shows it complete: a partial one (a header whose SetDefault failed) is reported as partial,
with the header names, never as done.

Starting curves (generated for the roles above; values from this PC, see the parts list above):

| Header | Role | Source | Curve (C: %) | Why |
|---|---|---|---|---|
| CPU Optional Fan (the 3 radiator fans) | radiator | `cpu` (Core (Tctl/Tdie), smoothed) | 40: 35, 70: 40, 78: 55, 85: 70, 90: 100 | quiet floor at idle, ramp from about 70 C, 70% at 85 C, full only from 90 C (measured example below) |
| System Fan #1 (the 4 case fans) | case | `gpu`, `board` (the hotter) | 35: 35, 55: 40, 65: 70, 75: 100 | floor 35%, ramp from about 55 C GPU, full from 75 C |
| System Fan #4 / Pump | pump | - | - | never written: the BIOS keeps the pump |
| CPU Fan, System Fan #2, #3 | empty | - | - | 0 rpm, never written |

Tune from data: run the PC at idle 10 to 15 minutes and under a real game 10 to 15 minutes, read `fan-status.json`
(or the Fans card): raise a header's floor if its source temp creeps up at idle, move the ramp start down if the temp
overshoots under load, raise `hysteresisC` or lower `emaAlpha` if the percent hunts.

Example entry:

```json
{ "match": "CPU Optional Fan", "role": "radiator", "enabled": true, "source": ["cpu"],
  "curve": [[40, 35], [70, 40], [78, 55], [85, 70], [90, 100]], "minPct": 35, "maxPct": 100,
  "hysteresisC": 3, "emaAlpha": 0.3, "stepDownPct": 2 }
```

Measured example (this PC, radiator only; the source of the radiator default above). A fixed 8-thread CPU load, about
80 W package power, each radiator speed held 3 minutes and the last 60 s averaged, the pump and case fans unchanged
(from the test's own log). At 50% and 35% the CPU temp was still rising about 0.5 C over
those last 60 s (84.6 to 85.1 C, 86.3 to 86.8 C), so those two rows read a little low:

| Radiator | rpm | CPU (Tctl) |
|---|---|---|
| 100% | 1604 | 82.8 C |
| 70% | 1222 | 83.7 C |
| 50% | 924 | 84.8 C |
| 35% | 677 | 86.3 C |

What it says: on this AIO the CPU temp under a steady load is set mostly by the CPU and the cold plate, not by the
radiator fans. 100% against 70% buys under 1 C (0.9 C) for about 380 rpm more noise; 70% against 35% buys 2.6 C.
So the default curve reaches 70% around the temp this load settles at (85 C) and keeps 100% for the last few degrees
above it (100% at 90 C). To repeat it on your PC: run one fixed load (the same thread count every time), set
the radiator header's curve flat at one percent (e.g. `[[30, 70], [100, 70]]` for 70%; `minPct` at or under it), wait until the CPU temp
holds for a few minutes, note the temp and rpm from `fan-status.json`, then the next percent. The point where a higher
percent stops buying a degree is the top of your useful curve. This example does not change your fan-curve.json: the
default applies only to headers the script generates (a config with no `headers` yet).

The LLM contract (edit from outside): `fan-curve.json` is plain JSON: no comments (`//`, `/* */`) and no trailing
commas. The script reads it with PowerShell's `ConvertFrom-Json`, which refuses both, and a file it cannot read stops the
fan task at its next start. The app's checks (`--validate`, `--headers validate`) are a little stricter than the
script on purpose: they also refuse a key repeated in one object (exactly, or differing only in case) and single-quoted
keys, which `ConvertFrom-Json` partly lets through. Two rare forms pass the app's check and still stop the script: an
empty key (`"": 1`) and a number too big for a double (`1e400`); no normal edit writes either. Change only `"headers"` (and `pumpRpmMin` / `fanRpmMax`) in `fan-curve.json`;
read `fan-status.json` for the live numbers and `hardware.json` for what was detected (both are the script's, rewritten
by it: never edit them). A writer takes `fan-curve.json.lock` while it reads and replaces the file (the script and the
app do; a one-shot edit from outside should write a whole new file and move it over the old one). Check an edit with
`FanCurveApp.exe --headers validate --config <fan-curve.json>` after every edit (exit 0 valid, 1 invalid with one
`invalid:` line per problem; a comment or a trailing comma is invalid too, as is a bad or duplicate curve point);
`FanCurveApp.exe --headers --config <fan-curve.json>` prints the status and the headers as JSON. The running script
refuses an edit that does not parse or breaks a rule and keeps the last good headers (all or nothing, above).

Test without hardware: `fan-curve.ps1 -Config <copy of fan-curve.json> -SimHeaders tests/fixtures/it8689e-idle-load.json`
(mocked headers and temps; the log shows `mock: set <header> <percent>%`); the whole suite:
`powershell -NoProfile -ExecutionPolicy Bypass -File tests/per-header.tests.ps1`.

Before the first real run on a GIGABYTE board: set GCC Smart Fan to Default on every header (section 2), then check
each header once (admin, the pump excluded) that a written percent moves its rpm.

## 2b. Profiles, switching and learning (v1.2.0)

Tune the curves first (sections 2a and 4) with Balanced pinned and learning off (`--profile Balanced`,
`--learning off`): Balanced runs your curves exactly. Then let the profiles and learning work on top.

| Want | Do |
|---|---|
| the whole PC quieter, or the CPU cooler | "Keep CPU under" on the dashboard's Profile card (v1.2.5): raise it for less noise, lower it for a cooler CPU. It is the `cpuTargetC` of the profile that runs, saved at once; after a raise the fans slow within about 2 minutes |
| quieter at light load | Quiet, or raise its `shiftC` (the curve starts later) and lower `case.maxPct` |
| cooler while gaming | Game (auto while a listed game runs or the GPU is at 85% or more), or lower its `cpuTargetC` so learning adds speed sooner |
| a game is not detected | add its process name (Task Manager > Details, without `.exe`) to Settings > Profiles > Games. Built in (v1.2.1): `PathOfExile*`, `cs2`, `dota2`, `VALORANT-Win64-Shipping`, `FortniteClient-Win64-Shipping`, `r5apex*`, `eldenring`, `Cyberpunk2077`, `bg3*`, `GTA5`, `RDR2`, `witcher3`, `Overwatch`, `Diablo IV`, `helldivers2`, `HeroesOfTheStorm_x64`, `HeroesOfTheStorm` |
| the profile flips back and forth | raise `autoProfile.holdSec` (60 s by default) |
| learning adds speed you do not want | lower the profile's `learnUpPct` (0 = none while the temp is near the target; 3 °C or more over it the fan still goes up), set a `maxPct`, or turn learning off |
| learning makes it too quiet and warm | lower the profile's `cpuTargetC` / `gpuTargetC`, or `learnDownPct` to 0 |
| start learning over (new cooler, new paste) | `FanCurveApp.exe --learning reset` |

Rules the script keeps whatever a profile says: Balanced holds the CPU at 75 °C (`cpuTargetC`; Game and Cool 75 °C with
more fan, Quiet 85 °C; a profile without `cpuTargetC` gets 75 °C), so learning adds radiator speed while the CPU is warm
instead of trimming it down. A trim is always inside the active profile's `learnUpPct` / `learnDownPct`: one learned
under a wider bound is clamped when used and as soon as you lower the bound (logged). Only while the CPU or GPU stays well
over its target the fan goes past the trim, to its `maxPct` if needed (since 2.3.1; not saved). A profile's pump speed only raises
the pump's own fixed speed (`pumpFixedPct`): the pump runs at the higher of the two. A profile `minPct` of 0 = the fan's
own min, never 0%. A negative trim steps back toward 0 when the temp stays over the target (v1.2.2; 1.2.1 put it
straight back to 0, so under a varying load it saw-toothed -1, -2 ... -6, 0, down again). At any poll: when the mean
error of the samples of the last 20 s (and at least the last 3 samples: two polls) is 3 °C or more over the target, it
goes back to 0 at once. The windows are set in seconds, never in polls, so this holds at every `intervalSec` (1 to 30 s):
a temp held 3 °C or more over is back to 0 within 20 s at 1 to 10 s polls (18 s at 3 s polls) and after two polls at
10 to 30 s (24 s at 12 s polls, 30 s at 15 s polls), so never later than max(24 s, 2 polls), sooner the further over
(the learner sim sweeps every `intervalSec` from 1 to 30 s); else, when the mean error of the last 30 s is over the target (more than 0 °C,
dips under it or not), it steps back by the part (°C over / 3) x (1 + the step backs already made in this overshoot) of
the trim, at least ceil(°C over) %, never past 0, at most once per 30 s (a -20% trim held 0.5 °C over: +4%, +6%, +5%,
+4%, +1%; 1.5 °C over: +10%, then the rest). A decision whose mean is more than 1 °C over the target steps it back the
same way only while the 30 s window is not full yet (the first 30 s); after that the 30 s mean decides, so one burst
over a short settle time does not. Each step back sets the fan's floor for that profile (`floors` in `fan-learn.json`,
`floorPct` in `fan-auto.json`): the trim does not walk under it again, so it settles at the quietest trim that held the
target under the loads seen. The floor relaxes 1% after 30 min in which every 30 s mean stayed 2 °C or more under the
target, and is cleared after 10 min in which every one stayed 6 °C or more under it (an idle PC goes quiet again). A
short burst (an X3D CPU's 5 to 10 °C jumps for a few seconds) keeps both means under their bounds and changes nothing
(v1.2.1; 1.2.0 reset on any 3 °C rise in 20 s, so no trim was kept). After a profile switch the last 30 s are read
again against the new targets. A changed target (v1.2.5: up or down, from the dashboard, the editor or the file, also
while the task was off) drops the floor learned against the old one: `targets` in `fan-learn.json` says which targets each
fan learned against. After a raise the trim walks down fast for up to 5 min: once per 30 s by the °C under the new target
(2 to 5%; a trim over 0 by at least half) while the 30 s mean is more than 1 °C under it, never past `learnDownPct`.
The guards above run first at every poll, also while a temp is not read, and the first step back ends the fast walk. It runs only in the profile whose
target was raised: another profile is never slowed by it, and it goes on when the raised one is back. `learnDownPct` 5 (Game, Cool) thus
means at most 5% under the curve: raise it in the profile for a quieter result. The hard ceiling still beats every trim. A held fan (`--pin`) never runs under 20% or under the header's own `minPct`. With no temp readable at
all the hard ceiling runs every driven fan at 100% and the laptop fan at `maxRpm`, every poll.

When the hard ceiling fires and lets go (v1.2.4): a temp at or over its limit (CPU `hardCeilingC`, GPU `gpuCeilingC`)
fires it only when it holds for 2 polls in a row (6 s at the default 3 s `intervalSec`) or when its average over the last
`avgSamples` polls (at least 2) is at or over the limit. One raw reading over the limit between normal ones (a 3 s CPU
spike, 67 -> 91 -> 68 C) no longer runs every fan at full speed; a real overheat still fires within 2 polls. The CPU
temp lost for 2 polls, or no temp at all, fires it as before. A poll with no reading for a temp (null) neither counts as
over its limit nor resets its run: CPU 90, no reading, 90 fires on the second 90. The release line is as before (both
temps `ceilingReleaseC`, 5 C, under their limits; while the ceiling holds, one poll with no reading for a temp counts as that temp's last reading since the ceiling fired, so one lost poll during a real overheat keeps it on; a temp with no reading for 2 polls in a row, or not read at all since it fired, such as a GPU never read, does not hold it, unless it was at or over its limit (v1.2.5): that one holds the ceiling until a real reading of it is under the release line, however long it is not read, and the status and the log say so (`no GPU temp since ...`); and the CPU lost for 2 polls fires the sensor-loss ceiling instead), but the average trigger keeps the ceiling on while a temp's average
over the last `avgSamples` polls is still at or over its limit: it can release a poll or two after the raw temps drop
under the release line (at most `avgSamples` - 1 polls, 3 with the default 4; 1.2.3 released on the first poll under
it). On every release, also after a sensor-loss ceiling (no temp at all, or the CPU temp lost), each fan drops straight
back to the speed it runs without the ceiling: the curve with
boost, room floor, a pin and the ramp-down or easing state carried on under the ceiling, poll by poll the same as if the
ceiling had never fired. Only the full speed the ceiling forced is dropped at once; from there the normal ramp-down
applies (`rampDownStep` per `rampDownEverySec` on the laptop, `stepDownPct` a poll per header). 1.2.3 fired on one
reading and then ramped down from 5000 rpm (on the laptop, rampDownStep 200 rpm per 15 s: about 3.5 min) or eased down from 100% (2% a poll).
The log says `ceiling: CPU 90.0 C at or over 85 C for 2 polls in a row` (or `CPU average 87.0 C at or over 85 C`), and
on the laptop the release poll `ramp=ceiling released: 5000 -> N` (N = the rpm it runs without the ceiling).

How to read it: `thermal-log.csv` (one row every 10 s) opens in Excel; the `fans` column holds per fan
`name=percent/rpm/source temp/trim`. The last two columns (v1.2.2) are the CPU clocks: `cpuMHz` (the average effective
core clock) and `cpuMaxMHz` (the fastest core in the sample); a boost shows as `cpuMaxMHz` near the CPU's rated boost
(about 5000 MHz on a 7800X3D, 4800 MHz on a 12800H) while `cpuW` is high; empty = no clock reading (no
LibreHardwareMonitor CPU). A thermal-log.csv written by 1.2.1 or older is moved to `thermal-log.csv.1` once, at the
first row after the update. A trim that sits at the profile's limit for a long time means the curve itself is
too low or too high there: move the curve point and reset learning. `fan-curve.log` says each trim and why
(`learn: CPU Optional Fan (Game): 2.1 C over target: +2%; trim now +2%`), each switch (`profile: Balanced -> Game (auto: cs2.exe is running)`) and each
hard ceiling (`ceiling: CPU 86.0 C ...`).

## 2c. Health warnings (v1.2.2)

The fan task watches for slow cooling problems on its own (a script, no LLM, the same result every time) and warns in
the app, in `fan-curve.log`, and in `"health"` of `fan-status.json` and `fan-auto.json`. Four checks, each against a
baseline of your own hardware that the task builds from its readings over the first days and keeps in `fan-health.json`
beside fan-curve.json:

| Check (`kind`) | What it compares | Warns at (default) | `target` |
| --- | --- | --- | --- |
| `fan-wear` | a driven fan's rpm at a speed setting (10% bins, a straight-line fit of rpm on percent inside the bin); laptop: the rpm read back against the rpm set (500 rpm bins) | 10% slower (`fanDropPct`) | the header name, `fan` on the laptop |
| `thermal` | the CPU temp over the room temp (the indoor estimate) at a CPU package power (bins per profile, 20 W of power and the fan setting, a straight-line fit of temp on W inside the bin) | 5 °C hotter (`thermalRiseC`) | `cpu` |
| `pump` | the pump header's rpm (per fixed percent, or per 10 °C CPU temp bin while the board drives it) | 10% slower (`pumpDropPct`) | the pump header name |
| `learn-pinned` | a learner fan's trim against the active profile's `learnUpPct` | at the limit | the header name, `fan` on the laptop |

The thermal bins (v1.2.2): the active profile (its curve sets another fan speed at the same temp), the package power in
20 W bins, and the fan setting of the CPU's fan (the radiator when it follows the CPU, else the first driven fan on a
CPU source; the laptop fan) in 20% steps: the learner's trim (`t-20` = a trim of -20 to -0.1%, `t0` = 0 to +19.9%, `t20`
= +20%), or the held speed while that fan is pinned in the app (`p40` = held at 40 to 59.9%). So when the learner runs
the fan quieter or faster at the same power, the CPU temp is compared with the baseline of that fan setting and the
baseline of the other is not moved (a new bin is built, anchored to the old ones as below). Not the fan speed itself:
on its curve the fan follows the temp, so a cooler that runs hotter would push its fan into a faster bin whose
baseline was hotter too, and the rise would be hidden (a sudden +8 °C then warned after 12 h instead of 4 to 6 h in the
test model).

The thermal check reads the CPU temp over the room (v1.2.2), so a hotter room (AC off, a heatwave) does not read as a
weaker cooler: it subtracts the indoor estimate the Room-temp floor uses (v1.2.3: min(outdoor + `roomRiseC`,
`roomTempC`) from the fresh outdoor temp, see Room-temp floor; `ambientEnabled` and a place set) and keeps the estimate of the samples
each bin is built from with the bin (their sum `sa` and count `na` in `fan-health.json`). With no estimate (ambient off, no place, or the outdoor temp
more than 2 h old or dated more than 10 min ahead) it compares the CPU temp as it is, as before 1.2.2, read against the room its baseline was built at,
and says so once in the log (`health: no indoor estimate (...): the thermal check compares the CPU temp as it is, as
before 1.2.2, so a hotter room can read as a weaker cooler until the estimate comes back`), and once when the estimate
is back. Bins built before any estimate keep comparing the CPU temp as it is. The Rust version (2.1.3) never reads a finished bin against a colder room than the one it
was built at (the estimate follows the weather, a heated room does not), and has no `learn-pinned` check while `learnUpPct` is under 10. A laptop fan that reports no rpm back (razer-cli gives none; the Rust version reads it itself)
has no `fan-wear` check (logged once: `health: the laptop fan reports no rpm back: no fan-wear check`); its thermal and
learn-pinned checks run.

How a warning comes and goes:
- A sample counts once its bin has held for 30 s (thermal 60 s, the temp follows the power). A bin's baseline is ready
  after `baselineMinutes` (30) minutes of such samples spread over at least `baselineHours` (24) hours, so the first
  warning can come a day or more after the first start. A bin first seen while the check already sees a deviation on its
  other bins is anchored to the old baseline by the mean of that deviation over its samples.
- After that a baseline moves only slowly (time constant `baselineDays`, 30 days) and only from samples within half
  the threshold of it, so a slow loss is not learned away.
- Each warning compares a 30 min average of the deviation with the threshold. It is raised once that average has stayed
  at or over the threshold for `persistHours` (4) hours of samples, and cleared once it has stayed under half the
  threshold for `clearHours` (1) hour: it never flaps between the two. `learn-pinned`: the trim at the limit for
  `persistHours`, cleared after `clearHours` at 2% or more under it, measured or not: also after `clearHours` with
  learning off (`"learning": false` in fan-curve.json, Learning off in the app, or `"learn": false` on the active
  profile, a pinned one included), logged as `health: warning learn-pinned:<fan> cleared: learning is off ... for 1 h`.
  A fan held in the app with learning on keeps the warning while its stored trim stays at the limit.
- A `fan-wear`, `pump` or `thermal` warning no longer measured for 24 h of running clears with one log line
  (`health: warning fan-wear:System Fan #1 cleared: no longer measured (for 24 h: ...)`): its header set off or to board
  control (monitor-only, dry-run or waiting for the pump guard count: the task writes nothing to it), or removed from
  the config or the hardware; for `thermal`, no fan on a CPU source driven by the task. Only
  the hours the fan task runs count (a restart keeps the count in `fan-health.json`); a sample in between starts the
  24 h again.
- Nothing is sampled and no clock moves (the 24 h above included: the warning stays) while the hard ceiling holds and
  for 120 s after it, for 120 s after a start or a profile switch, for a stalled fan (it already runs at its max), a fan
  or pump with no rpm on a header still there, a CPU with no temp or no power reading (a dropout restarts the 30 s /
  60 s hold), or a fan pinned in the app (`learn-pinned` only: its trim does not move while pinned).
- One log line when a warning is raised (`health: warning fan-wear:CPU Optional Fan raised (since ...): CPU Optional Fan
  spins 12% slower than it used to at the same speed setting: check it for dust or a worn bearing.`) and one when it
  clears (`health: warning ... cleared: back within half the threshold of its baseline for 1 h`).

Each item of `"health"` (an empty array when all is well or `health.enabled` is false): `id` (`<kind>:<target>`, the
same for as long as the condition lasts), `kind`, `target`, `message` (one plain sentence), `since` (local time the
deviation first stayed over the threshold, `yyyy-MM-ddTHH:mm:ss`), `level` (`warn`).

The keys, all optional, in fan-curve.json (each number held inside its range, read again when the file changes):

```json
"health": { "enabled": true, "persistHours": 4, "clearHours": 1, "baselineHours": 24, "baselineMinutes": 30,
            "fanDropPct": 10, "pumpDropPct": 10, "thermalRiseC": 5, "baselineDays": 30 }
```

Ranges: `persistHours` and `clearHours` 0.01 to 168, `baselineHours` 0 to 720, `baselineMinutes` 1 to 10000,
`fanDropPct` and `pumpDropPct` 3 to 80, `thermalRiseC` 1 to 30, `baselineDays` 1 to 3650. After a cleaning the warning
clears by itself. After a new fan, pump or cooler, build the baselines again: turn the fan task off, delete
`fan-health.json`, then turn the task on. Delete it only while the task is off: a running task keeps its baselines in
memory and would write them back. An unreadable `fan-health.json` is moved to `fan-health.json.bad` and the baselines
start fresh (logged).

## 3. The knobs

Ranges: "app" = the range the app's number boxes and `--validate` enforce (`app/ConfigStore.cs`); "script" = what the script
clamps to on its own; "suggested" = my advice only, nothing enforces it.

### Curve and limits

| Key | What it does | Default | Safe range | Symptom it fixes |
|---|---|---|---|---|
| `curve` | [[temp C, rpm], ...]: rpm from the averaged max(CPU, GPU) temp, straight lines between points, rounded to 100 rpm | 6 points: 50:2600, 60:3000, 68:3500, 74:4000, 80:4600, 86:5000 | app: 2..16 points, temps 30..100 rising, rpm never dropping, inside minRpm..maxRpm | too loud or too hot at a given temp |
| `mode` | `curve`: rpm from the curve; `target`: closed loop on the targets, the curve as the floor | `curve` | `curve` or `target` (set only in the json, the app has no switch) | you care about a temp, not a curve shape |
| `minRpm` | lowest rpm the curve, boost, room floor and ramp-down set; `fallbackRpm` is not bound by it and can be lower | 2600 | app: 2000..5000; script: razer 2000..5000, lhm 500..10000 | idle too loud (lower it), idle too warm (raise it) |
| `maxRpm` | highest rpm the curve, boost, room floor and ramp-down set (`fallbackRpm` can be above it); on lhm it is also 100 % duty (rpm is sent as rpm / maxRpm percent) | 5000 | app: 2000..5000, at or above minRpm | fan never reaches full speed: put the top curve point at maxRpm (razer: maxRpm 5000 is its top speed; lhm: maxRpm is the 100 % duty scale, so raising it lowers the duty for the same curve rpm) |
| `fallbackRpm` | rpm set after 3 failed polls in a row (a poll fails on a fan or read error; no temp at all is the hard ceiling instead), never slower than the fan runs or should run (v1.2.5; `maxRpm` under the hard ceiling); never in monitor only (`backend` none) or -DryRun; also the rpm `onExit` `fallback` leaves | 4000 | app: 2000..5000 | too loud or too weak when sensors drop |

### Smoothing and timing

| Key | What it does | Default | Safe range | Symptom it fixes |
|---|---|---|---|---|
| `intervalSec` | seconds between two polls | 3 | app: 1..30 | reacts too slowly (lower) or log too busy (raise) |
| `avgSamples` | readings averaged into the temp the curve reads (v1.2.4: also the hard ceiling's average, at least 2) | 4 | app: 1..10 | fan follows every spike (raise), reacts late (lower) |
| `hysteresisC` | on the way down the last curve step holds until the temp is this many C lower | 3 | app: 0..10 | fan hunting up and down around one temp (raise) |
| `hysteresisHoldSec` | the hysteresis hold lasts at most this long, then the curve value at the temp is followed | 60 | script: 0..600 | fan stays high too long after load (lower) |
| `verifyEveryLoops` | razer only (a ThinkPad's fan is looked at in every poll): every Nth poll the fan is read back and rewritten when it is not in manual mode at the set rpm (log `(re-assert)`); on lhm it has no effect on outside writes (it compares only the value the script set) | 5 | app: 1..50 | razer: another tool keeps taking the fan (lower); lhm: none, fix GCC's fan profile (section 2) |

### Rise boost

| Key | What it does | Default | Safe range | Symptom it fixes |
|---|---|---|---|---|
| `boostEnabled` | switch for the boost | true | true / false | fan jumps on every short spike (false) |
| `riseC` | jump of the hottest raw temp since the last poll that starts a boost; the rise must hold for 2 polls in a row (a one-poll jump that falls back is sensor jitter and never boosts) | 2 | app: 1..10 | boost fires too often (raise), load gets hot before the fan reacts (lower) |
| `boostMinTempC` | the boost starts only when the averaged temp (the one the curve uses) is at or above this; below it a rise adds no rpm | 65 | app: 40..100 (Rise boost: Boost from (°C)); script: 0..100 | boost noise at idle or light load (raise), warm load gets hot before the fan reacts (lower) |
| `boostRpm` | extra rpm on top of the curve while boosting | 400 | app and script: 0..3000, steps of 100 | spikes reach the hot band (raise), boost too loud (lower) |
| `boostHoldSec` | how long a boost lasts after the last jump | 15 | app: 0..120 | short bursts of noise (lower) |

### Slow ramp-down

| Key | What it does | Default | Safe range | Symptom it fixes |
|---|---|---|---|---|
| `rampDownEnabled` | switch: on the way down the fan drops at most one step per interval; going up stays immediate. After a boost shorter than about 20 s there is no slow ramp-down: the fan goes straight back to the curve, so a short boost leaves no sawtooth | true | true / false | fan pumping up and down (keep true) |
| `rampDownStep` | largest drop per step | 200 | app: 100..1000, steps of 100 | fan stays loud long after load (raise) |
| `rampDownEverySec` | seconds between two drops | 15 | app: 1..120 | slow to quiet down (lower), audible stepping (raise) |

### Room-temp floor

| Key | What it does | Default | Safe range | Symptom it fixes |
|---|---|---|---|---|
| `ambientEnabled` | switch: raises the minimum fan when the room estimate is above the base; false = nothing fetched, no floor | true | true / false | idle too loud on a warm day (false, or raise the base) |
| `roomTempC` | the temp your AC holds, the warmest the room gets: the estimate is never above it (hot outside = this value); with no fresh outdoor temp the estimate is this value | 24 | app and script: 10..40 | floor wrong for your room in hot weather (set the temp your AC holds) |
| `roomRiseC` | how far an unheated room sits above a cold outdoor temp (body, PC and sun heat in a closed room) | 4 | script: 0..10 | Room (est.) too warm or too cold on a cold day (lower or raise) |
| `roomTempFixed` | true = the estimate is `roomTempC` always, the outdoor temp is not used (a heated home, a room you measured); true, `"true"` (trimmed, any case) or 1 count as true | false | true / false | Room (est.) follows the weather but your room does not (true) |
| `ambientBaseC` | room temp where the floor starts to rise | 25 | app: 15..40 | floor kicks in too early (raise) |
| `ambientRpmPerC` | rpm added to the minimum per C above the base (capped at maxRpm) | 100 | app: 0..500 | room heat makes idle too loud (lower) or too warm (raise) |
| `ambientEverySec` | how often the outdoor temp is fetched (Open-Meteo) | 900 | app: 60..3600; script: at least 60 | none for the fan; network use |
| `outdoorNudge` | before 1.2.3 the share of (outdoor - roomTempC) added to the estimate; since 1.2.3 only 0 is read (= `roomTempFixed` true), any other value is ignored | none | 0 | an old config that pinned the estimate |
| `outdoorNudgeMaxC` | before 1.2.3 the largest move of the estimate; no longer read | none | - | an old config: remove it |
| `indoorSetpointC` | older name of `roomTempC`, read only when `roomTempC` is missing | none | script: 10..40 (same clamp as roomTempC) | an old config: rename it to `roomTempC` |
| `location` | `{ "name", "latitude", "longitude" }`: where the Open-Meteo outdoor temp the estimate is derived from is fetched; only the coordinates rounded to 2 decimals are sent | none: nothing fetched, the estimate is roomTempC alone | script: latitude -90..90, longitude -180..180 (outside = not fetched, logged) | Room (est.) ignores the weather (set it), or you want nothing fetched (leave it unset) |
| `latitude`, `longitude`, `locationName` | flat keys the script reads when `location` lacks them | none | as `location` | an old or hand-made config |
| `locationMode` | read by the app only, never by the script: `auto` = Windows location (only when Windows already allows it), `manual` = city search or raw lat/lon; the app writes the result to `location` | `auto` | `auto` / `manual` | wrong city picked (`manual`) |

Set the location in the app, Settings > Location (the script's log says the same when none is set), or headless:
`FanCurveApp.exe --location detect` or `FanCurveApp.exe --location manual <city> [--pick n]`.

Estimate (v1.2.3, deterministic, from the Open-Meteo outdoor temp alone):

    indoor = clamp(min(outdoor + roomRiseC, roomTempC), 10, 40)     rounded to 0.1 C

- Cold outside: no heating, so a closed room sits `roomRiseC` (4 C) above the outdoor temp. Inside is never far above
  outside when it is cold: outdoor 16 C gives 20 C, whatever `roomTempC` is. (1.2.2 used a fixed `roomTempC`, default
  26 C, nudged toward the outdoor temp by 0.6 of the gap, at most 6 C either way: 20 C at 16 C outside too, 32 C at 36 C.)
- Hot outside: the AC holds the room at `roomTempC` (24 C), so the estimate stops there: outdoor 24, 30 or 35 C all give
  24 C (outdoor 20 C and up reaches the cap).
- No fresh outdoor temp (no location set, a failed fetch, `ambient.json` missing, of another place, more than 2 h
  old or dated more than 10 min ahead of the clock): the estimate is `roomTempC` alone, the warm end, so an unknown
  weather never lowers the fan; the thermal health check then has no estimate and compares the CPU temp as it is.
- A fixed room: `roomTempFixed` true (or the older `outdoorNudge` 0) makes the estimate `roomTempC` always; a value set
  this way wins over the outdoor temp.

| Outdoor | 16 C | 24 C | 30 C | 35 C | stale or missing | `roomTempFixed` true, `roomTempC` 27 |
|---|---|---|---|---|---|---|
| Room (est.), defaults | 20 C | 24 C | 24 C | 24 C | 24 C | 27 C |

Hot days no longer raise the fan floor unless `roomTempC` is raised (since 1.2.3; the estimate never goes above it):
with the defaults (base 25) the floor adds +0 (minRpm) at every outdoor temp; raise `roomTempC` above `ambientBaseC`
(a room the AC holds warmer, or no AC: `roomTempC` 40 lets the estimate follow outdoor + 4 C all the way up) for the
floor to rise in hot weather. The log line of every poll says how the value was reached, e.g.
`ambient=indoor 20.9C (outdoor 16.9C +4.0C unheated, under the AC cap 24.0C) <= 28C +0`, and the start line states
the formula (`ambient floor uses the indoor estimate (min(outdoor + 4 C, roomTempC 24 C), ...)`).
The app's Room (est.) card shows the same value (`FanCurveApp.exe --room-estimate` prints it); `tests/room.tests.ps1`
checks the script, the app and these numbers.

### Target mode (only with `"mode": "target"`)

These are not the profiles' CPU target: that one is "Keep CPU under" on the dashboard (section 2b). The app shows the
boxes below in Settings > Tuning only while `"mode"` is `"target"` (v1.2.5); in any other file the keys stay but show no box.

Each poll error = max(cpu - cpuTargetC, gpu - gpuTargetC). Above target and rising the loop rpm steps up; inside the
margin band (target - targetMarginC up to the target) it holds; below the band it steps down. The curve is the floor,
maxRpm the ceiling; boost, room floor and ramp-down still apply on top.

| Key | What it does | Default | Safe range | Symptom it fixes |
|---|---|---|---|---|
| `cpuTargetC` | CPU temp to hold (also used by -Generate) | 75 | suggested: 65..85; app box 40..100 | CPU sits in the hot band (lower) |
| `gpuTargetC` | GPU temp to hold (also used by -Generate) | 70 | suggested: 60..80; app box 40..100 | GPU sits in the hot band (lower) |
| `targetMarginC` | width of the hold band under the target | 3 | script: at least 0; suggested 2..6; app box 0..20 | fan hunting in target mode (raise) |
| `targetGainRpmPerC` | rpm step up per C over target | 100 | script: at least 0; app box 0..2000 | overshoots the target under load (raise) |
| `targetMaxStepRpm` | cap on one step up | 400 | script: at least 100; app box 100..3000 | fan surges in big jumps (lower) |
| `targetDownStepRpm` | one step down | 200 | script: at least 100; app box 100..3000 | slow to quiet after load (raise) |
| `targetDownEverySec` | at most one down step per this many seconds | 15 | script: 3..120; app box 3..120 | stepping down audible or hunting (raise) |

### Backend and exit

| Key | What it does | Default | Safe range | Symptom it fixes |
|---|---|---|---|---|
| `backend` | `auto` (razer, then thinkpad, then lhm, then none), `razer`, `thinkpad` (Lenovo ThinkPads, the Rust version only), `lhm`, `none` (monitor only) | `auto` | one of the five | wrong backend picked, or hand the fans to GCC (`none`) |
| `onExit` | on exit: the backend's auto mode, or `fallback` (fallbackRpm) | `auto` | `auto` / `fallback` | want a fixed safe rpm after the script ends (`fallback`) |
| `lhmMinPct` | lhm: the percent sent never goes below this | 30 | script: clamped to 0..100; the app has no box for it and `--validate` does not check it | desktop fans stall or click at low duty (raise) |
| `lhmControls` | lhm: only these fan control names are written (per-header control too: a header outside the list shows mode off and is never written; -RestoreAuto resets the same list) | every board fan header | your real fan header names | a header you do not want driven (list the others) |
| `cpuSource` | CPU temp source: `lhm` = LibreHardwareMonitor, which needs the CPU temp driver (section 1); an older config's other sources keep working (app/README.md, Legacy) | `lhm` | `lhm` | CPU temp missing (install the CPU temp driver, section 1) |
| `calibrateHoldSec` | -Calibrate: seconds each of the 5 levels is held before its steady temp is logged | 60 | script: at least 5 | calibrate temps not steady yet (raise) |
| `perHeader` | `true`: per-header control runs even with a Razer key (`razerCli`, `pid`) or a battery (section 2a); never on the razer backend | none (off on a laptop or a Razer config) | `true` only | a desktop on a UPS kept on the single curve (set it) |
| `razerCli` | path of razer-cli.exe for the razer backend; missing or wrong = razer-cli.exe next to the script, in `razer-ctl\`, else on PATH; none found under `backend` auto = the next backend. The Rust version needs none | detected | a real path | razer backend not picked (set it) |
| `razerVia` | the Rust version only: `auto` = the program drives a Razer laptop's fan itself, razer-cli only when that finds no device or gets no answer at the start; `direct` or `cli` = that way only. A model nobody tried yet is driven by neither until `backend` is `razer` (the switch "Let this app drive the fans" in the window) | `auto` | one of the three | one way makes trouble (force the other) |
| `lhmDll` | path of LibreHardwareMonitorLib.dll (board fans and temps); missing or wrong = next to the script or in `lhm\`; none found = no LHM fans and temps | detected | a real path | lhm backend or LHM temps missing (set it) |

## 4. Tuning procedure

1. Back up first: copy `fan-curve.json` to `fan-curve.json.bak-<date>`. (A Save in the app also keeps
   `fan-curve.json.bak`, and `-Generate` keeps the old file as `fan-curve.json.bak`.) Roll back = copy the backup over
   `fan-curve.json`, then turn the task off and on.
2. Start from `fan-curve.example.json` (the defaults above), or press a preset in the app's Settings panel (the Curve
   card, under the point table) and fine-tune
   it: Quiet / Balanced / Cool fill the curve from your min and max fan (each point = temp °C : share of the way from
   min fan to max fan, rpm snapped to 100): Quiet 55:0 65:0.1 72:0.25 78:0.5 83:0.75 88:1 (quieter, runs warmer);
   Balanced 50:0 60:0.2 68:0.4 75:0.6 81:0.85 86:1 (the default shape); Cool 45:0.1 55:0.3 62:0.5 70:0.7 76:0.9 82:1
   (ramps early, louder). Nothing is written until Save; Revert discards it. Or build a curve from the backend's
   range and your targets: `fan-curve.ps1 -Config <json> -Generate -DryRun` prints it, without `-DryRun` it writes it.
3. Try a change without touching the fan: `FanCurveApp.exe --simulate <fan-curve.json> 60,70,80:72 [--ambient 32]`, and
   `FanCurveApp.exe --validate <fan-curve.json>` (exit 1 + one `invalid:` line per problem; plain JSON only, a comment
   or a trailing comma is invalid, as the script cannot read it).
4. Change one knob at a time, apply it (`FanCurveApp.exe --apply <fan-curve.json> $.minRpm=2600` or the number boxes / curve
   table in the app's Settings panel and Save), then test 10 to 15 minutes at idle and 10 to 15 minutes under a real load
   (game, render, build).
   `--apply` edits only keys already in the file (an unknown key prints `invalid`, exit 3): the target-mode keys,
   `hysteresisHoldSec` and the lhm keys are not in `fan-curve.example.json`, so add them by hand first (then turn
   the task off and on).
5. What to watch on the app's dashboard (the stat cards and the curve chart):
   - CPU power card: the CPU package watts (Light under 45 W, Busy 45 to 100 W, Heavy 100 W or more); it shows how hard
     the CPU works, which the temperature follows. Hidden when the fan task does not report it.
   - CPU and GPU cards: Cool (blue) below curve point 1's temp, Warm (orange) up to the temp where the curve reaches
     max fan, Hot (red) at or above it. In target mode CPU and GPU are banded on their targets: At target (orange)
     inside the margin band, Hot (red) over the target.
   - Fan card: Low (blue) at or below point 1's rpm, Mid (orange), Max fan (red) at max rpm.
   - Curve chart: the ring marker is the actual fan rpm next to the curve dot at the live temp, and a dashed line runs
     across the plot at the current fan rpm. A gap between dot and ring means boost, hysteresis, ramp-down or the room
     floor is acting; the log line's `why="..."` says which (e.g. `boost: temp rising fast, +400 rpm`).
6. Write down the change and the result, keep it or roll back, then move to the next knob.

Quiet-first recipe:
- Lower the first curve points (e.g. point 1 and 2 by 200 to 400 rpm) and keep `minRpm` at point 1.
- `avgSamples` 6, `hysteresisC` 4, `rampDownEnabled` true with `rampDownEverySec` 20.
- `boostRpm` 200 or `boostEnabled` false; `ambientBaseC` 27 or `ambientEnabled` false.
- Accept Warm under load; stop when a load test reaches the Hot band.

Cool-first recipe:
- Raise the middle curve points (60 to 80 C) by 300 to 500 rpm, keep the top point at maxRpm.
- Or `"mode": "target"` with `cpuTargetC` 70, `gpuTargetC` 68, `targetMarginC` 3.
- `riseC` 1 and `boostRpm` 600 so a sudden load gets air early.
- Full speed comes from the top curve point at `maxRpm`: on razer keep `maxRpm` 5000 (its top speed); on lhm `maxRpm`
  is the 100 % duty scale, not a measured rpm, so leave it and keep the top point at it (100 % duty).

## 5. Symptoms

| Symptom | Change | Direction |
|---|---|---|
| Fan hunting / oscillating around one temp | `hysteresisC`, `avgSamples`, `rampDownEverySec` | raise |
| Fan hunting in target mode | `targetMarginC`, `targetDownEverySec` | raise |
| Too loud, or CPU too warm, most of the time | "Keep CPU under" on the dashboard's Profile card (v1.2.5) | raise = quieter, lower = cooler |
| Too loud at idle | first curve point and `minRpm` | lower |
| Too loud at idle on a warm day | `ambientRpmPerC` lower or `ambientBaseC` higher (or `ambientEnabled` false) | see left |
| Short bursts of noise on clicks and app starts | `riseC` raise, `boostRpm` or `boostHoldSec` lower | see left |
| Temps hit the hot band under load | middle and top curve points raise, or target mode with lower targets | raise rpm |
| Hot band only at the start of a load | `riseC` lower, `boostRpm` raise | see left |
| Fan never reaches max | top curve point (and boost) up to `maxRpm`; razer: `maxRpm` 5000; lhm: never raise `maxRpm` for this, it lowers the duty | raise the curve |
| Fan stays loud long after the load ends | `rampDownStep` raise, `rampDownEverySec` or `hysteresisHoldSec` lower | see left |
| Desktop fan stalls or clicks at low speed | `lhmMinPct` or `minRpm` | raise |
| Desktop (lhm): `fan=` drifts while the logged target stays put | GCC still writes: set its Smart Fan to a fixed or default profile (the script cannot detect this on lhm) | see section 2 |
| Laptop (razer): `(re-assert)` lines in the log | another tool takes the fan: close it, or `verifyEveryLoops` lower | see section 2 |

## 6. Safety

- Never below the backend's minimum rpm and never above its maximum: curve, boost, floor and ramp are clamped to them
  (razer 2000..5000, lhm 500..10000); curve, boost, floor and ramp also stay inside your minRpm..maxRpm, while
  `fallbackRpm` is held to the backend range only and can be below minRpm.
- No CPU and no GPU temp: the hard ceiling, full speed, until a temp reads again. Another poll error: after 3 failed
  polls in a row the fan goes to `fallbackRpm`, or stays faster when it is or should be (v1.2.5; under the hard ceiling
  `maxRpm`, at once; never in monitor only or -DryRun).
- A temp that was read before and is not now goes on counting with its last reading, for the curve and for learning: the fan may
  run faster than needed, never slower than with that temp read as it last was. Every step that makes a fan faster goes
  on; only a learned step to a slower fan waits until the temp is read again (v1.2.5). The Profile card and the `note` of
  the fan in `fan-auto.json` name the temp, since when and its last value. A sensor that stays away: turn fan control off
  and on, which forgets its last reading.
- The lhm backend never writes a pump or cooler header (pump, AIO, liquid, coolant, cooler, water) and never a GPU fan.
- A `razer-cli` that does not answer within 10 s is ended and tried again after a growing pause (5 to 60 s, v1.2.5); the
  log says `razer-cli ... did not answer`. The fan keeps its last speed meanwhile, as razer-cli is the only way to set it
  there (the Rust version sets it itself: a call ends after 0.6 s);
  a write that makes it faster (the hard ceiling, the fallback, a rising curve) does not wait: it is tried at every poll,
  3 s at most.
  `nvidia-smi` (the GPU temp when LibreHardwareMonitor reads none): the same after 5 s, with no GPU temp until it answers.
  It answers for the NVIDIA GPUs only when it names a temp for each of them, then the hottest one counts.
- On exit (Ctrl+C, end of the script) the fan goes back to auto mode where the backend has one (`onExit` `auto`).
  With `onExit` `fallback` the fallback rpm is set at once too, also right after a `razer-cli` that did not answer (v1.2.5).
  Turning the power button off in the app stops the task and runs `fan-curve.ps1 -RestoreAuto`; headless:
  `FanCurveApp.exe --task restore-auto`.
- Headless commands (no window, exit 0 on success; `FanCurveApp.exe --help` lists them all): `--show`, `--validate`,
  `--apply`, `--simulate`, `fan-curve.ps1 -Generate -DryRun`, and `fan-curve.ps1 -Calibrate` (admin; stop the
  scheduled task first; aborts with exit 3 and restores auto at `calibrateMaxC` or after `calibrateNullMax` reads in a
  row with no temp).
