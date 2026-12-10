# How to tune the fan curve

A practical guide for the Razer laptop (razer backend) and a desktop board (LibreHardwareMonitor backend, "lhm").
Every key, default and behaviour below is taken from `fan-curve.ps1`, `app/ConfigStore.cs` and `app/README.md`.
A key missing from `fan-curve.json` takes its default. The script reads `fan-curve.json` when it starts: after a
hand edit, turn the task off and on in the app (a Save in the app restarts it for you).

## 1. First run: which backend runs your fan

The app's Settings view (the Settings button at the top right of the dashboard opens it as a side panel; Driver section)
shows the backend the script logged
(`fan backend: <name> (<why>)` in the log):

| App line | Meaning |
|---|---|
| `Fan control: Razer laptop through razer-cli` | razer backend, 2000..5000 rpm in steps of 100 |
| `Fan control: board fan headers through LibreHardwareMonitor` | lhm backend: board fan headers, rpm sent as a percent of maxRpm |
| `Monitor only: the fan is never changed` | backend none: temps are read, nothing is written |
| `Fan control: not in the log yet ...` | the script has not started or not logged yet |

`backend: auto` (default) tries razer, then lhm, then none. In monitor only the meta line reads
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
  CPU source line and accept the Windows admin (UAC) prompt, then turn the task off and on. The app downloads the official PawnIO
  installer and runs it only after that click and only when its signature is valid. The line then shows
  `CPU temp driver X (latest)`, or Update CPU temp driver when a newer release is out. The script logs
  `cpu driver: PawnIO installed|missing`.
- Which CPU temp sensor the fan follows: the script logs the source and the sensor once, then only when it changes:
  `cpu source: lhm`, then `cpu sensor: CPU Package`. When `CPU Package` is missing it falls back to `Core Max` and logs
  `cpu sensor: Core Max (fallback: CPU Package missing or unreadable)` once (Core Max can read 5-15 C off Package on a
  laptop, so the curve shifts); a later change logs `cpu sensor: <name> (was <old name>)`. Not repeated every poll.
- CPU load on lhm: the script reads the LibreHardwareMonitor `CPU Total` load, so the CPU watch "at load" trigger
  (`cpuWatch.loadPct`, app: CPU watch at load) works without ThrottleStop or HWiNFO.

Headless check, no window: `FanCurveApp.exe --show <fan-curve.json>` shows the config and the fan backend.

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
   rpm; that log line carries `(re-assert)` after the rpm, before `| why...`.
6. If the rpm keeps drifting on lhm, do not fight it: set `"backend": "none"` (monitor only) and let GCC drive the
   fans, or turn GCC's fan control off for good.

Pumps and AIO coolers: the lhm backend never writes a header whose name holds pump, AIO, liquid, coolant, cooler or
water, and never a GPU fan. If your pump sits on a generic name (e.g. a plain "Fan #2"), list only your real fan
headers in `"lhmControls": ["CPU Fan", "Chassis Fan #1"]`.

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
| `fallbackRpm` | rpm set after 3 failed polls in a row (a poll fails on sensor loss, no CPU and no GPU temp, or on a fan or read error), not at the first loss; never in monitor only (`backend` none) or -DryRun; also the rpm `onExit` `fallback` leaves | 4000 | app: 2000..5000 | too loud or too weak when sensors drop |

### Smoothing and timing

| Key | What it does | Default | Safe range | Symptom it fixes |
|---|---|---|---|---|
| `intervalSec` | seconds between two polls | 3 | app: 1..30 | reacts too slowly (lower) or log too busy (raise) |
| `avgSamples` | readings averaged into the temp the curve reads | 4 | app: 1..10 | fan follows every spike (raise), reacts late (lower) |
| `hysteresisC` | on the way down the last curve step holds until the temp is this many C lower | 3 | app: 0..10 | fan hunting up and down around one temp (raise) |
| `hysteresisHoldSec` | the hysteresis hold lasts at most this long, then the curve value at the temp is followed | 60 | script: 0..600 | fan stays high too long after load (lower) |
| `verifyEveryLoops` | razer only: every Nth poll the fan is read back and rewritten when it is not in manual mode at the set rpm (log `(re-assert)`); on lhm it has no effect on outside writes (it compares only the value the script set) | 5 | app: 1..50 | razer: another tool keeps taking the fan (lower); lhm: none, fix GCC's fan profile (section 2) |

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
| `rampDownStep` | largest drop per step | 100 | app: 100..1000, steps of 100 | fan stays loud long after load (raise) |
| `rampDownEverySec` | seconds between two drops | 15 | app: 1..120 | slow to quiet down (lower), audible stepping (raise) |

### Room-temp floor

| Key | What it does | Default | Safe range | Symptom it fixes |
|---|---|---|---|---|
| `ambientEnabled` | switch: raises the minimum fan when the room estimate is above the base; false = nothing fetched, no floor | true | true / false | idle too loud on a warm day (false, or raise the base) |
| `roomTempC` | your indoor room temp: the base of the estimate the floor uses (the outdoor temp moves it once a location is set; `outdoorNudge` 0 pins it) | 26 | app and script: 10..40 | floor wrong for your room (set your real room temp) |
| `ambientBaseC` | room temp where the floor starts to rise | 25 | app: 15..40 | floor kicks in too early (raise) |
| `ambientRpmPerC` | rpm added to the minimum per C above the base (capped at maxRpm) | 100 | app: 0..500 | room heat makes idle too loud (lower) or too warm (raise) |
| `ambientEverySec` | how often the outdoor temp is fetched (Open-Meteo) | 900 | app: 60..3600; script: at least 60 | none for the fan; network use |
| `outdoorNudge` | share of (outdoor - roomTempC) added to the estimate | 0.6 | script: 0..1 | estimate swings with the weather (lower) |
| `outdoorNudgeMaxC` | largest move of the estimate in C either way | 6 | script: 0..10 | same |
| `indoorSetpointC` | older name of `roomTempC`, read only when `roomTempC` is missing | none | script: 10..40 (same clamp as roomTempC) | an old config: rename it to `roomTempC` |
| `location` | `{ "name", "latitude", "longitude" }`: where the Open-Meteo outdoor temp that moves the estimate is fetched; only the coordinates rounded to 2 decimals are sent | none: nothing fetched, the estimate is roomTempC alone | script: latitude -90..90, longitude -180..180 (outside = not fetched, logged) | Room (est.) ignores the weather (set it), or you want nothing fetched (leave it unset) |
| `latitude`, `longitude`, `locationName` | flat keys the script reads when `location` lacks them | none | as `location` | an old or hand-made config |
| `locationMode` | read by the app only, never by the script: `auto` = Windows location (only when Windows already allows it), `manual` = city search or raw lat/lon; the app writes the result to `location` | `auto` | `auto` / `manual` | wrong city picked (`manual`) |

Set the location in the app, Settings > Location (the script's log says the same when none is set), or headless:
`FanCurveApp.exe --location detect` or `FanCurveApp.exe --location manual <city> [--pick n]`.

Estimate: indoor = roomTempC + clamp((outdoor - roomTempC) * outdoorNudge, -outdoorNudgeMaxC, +outdoorNudgeMaxC).
With no location set nothing is fetched and the estimate is roomTempC alone: with the defaults (room 26, base 25) the
floor is then minRpm + 100. With a location the outdoor temp moves it (defaults nudge 0.6, max 6 C): outdoor 18.5 C
(e.g. Hanoi in winter) gives 26 - 4.5 = 21.5 C, below the base, so the floor adds +0 (minRpm); outdoor 35 C gives 31.4 C,
so the floor is minRpm + 600 (capped at maxRpm). Set `outdoorNudge` 0 to pin the estimate to roomTempC.

### Target mode (only with `"mode": "target"`)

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
| `targetDownStepRpm` | one step down | 100 | script: at least 100; app box 100..3000 | slow to quiet after load (raise) |
| `targetDownEverySec` | at most one down step per this many seconds | 15 | script: 3..120; app box 3..120 | stepping down audible or hunting (raise) |

### Backend and exit

| Key | What it does | Default | Safe range | Symptom it fixes |
|---|---|---|---|---|
| `backend` | `auto` (razer, then lhm, then none), `razer`, `lhm`, `none` (monitor only) | `auto` | one of the four | wrong backend picked, or hand the fans to GCC (`none`) |
| `onExit` | on exit: the backend's auto mode, or `fallback` (fallbackRpm) | `auto` | `auto` / `fallback` | want a fixed safe rpm after the script ends (`fallback`) |
| `lhmMinPct` | lhm: the percent sent never goes below this | 30 | script: clamped to 0..100; the app has no box for it and `--validate` does not check it | desktop fans stall or click at low duty (raise) |
| `lhmControls` | lhm: only these fan control names are written | every board fan header | your real fan header names | a header you do not want driven (list the others) |
| `cpuSource` | CPU temp source: `lhm` = LibreHardwareMonitor, which needs the CPU temp driver (section 1); an older config's other sources keep working (app/README.md, Legacy) | `lhm` | `lhm` | CPU temp missing (install the CPU temp driver, section 1) |
| `calibrateHoldSec` | -Calibrate: seconds each of the 5 levels is held before its steady temp is logged | 60 | script: at least 5 | calibrate temps not steady yet (raise) |
| `razerCli` | path of razer-cli.exe for the razer backend; missing or wrong = razer-cli.exe next to the script, in `razer-ctl\`, else on PATH; none found under `backend` auto = the next backend | detected | a real path | razer backend not picked (set it) |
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
   `FanCurveApp.exe --validate <fan-curve.json>` (exit 1 + one `invalid:` line per problem).
4. Change one knob at a time, apply it (`FanCurveApp.exe --apply <fan-curve.json> $.minRpm=2600` or the number boxes / curve
   table in the app's Settings panel and Save), then test 10 to 15 minutes at idle and 10 to 15 minutes under a real load
   (game, render, build).
   `--apply` edits only keys already in the file (an unknown key prints `invalid`, exit 3): the target-mode keys,
   `hysteresisHoldSec` and the lhm keys are not in `fan-curve.example.json`, so add them by hand first (then turn
   the task off and on).
5. What to watch on the app's dashboard (the stat cards and the curve chart):
   - CPU, GPU and Avg cards: Cool (blue) below curve point 1's temp, Warm (orange) up to the temp where the curve reaches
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
- Sensor loss (no CPU and no GPU temp) or another poll error: after 3 failed polls in a row the fan goes to
  `fallbackRpm` (not at the first loss; never in monitor only or -DryRun).
- The lhm backend never writes a pump or cooler header (pump, AIO, liquid, coolant, cooler, water) and never a GPU fan.
- On exit (Ctrl+C, end of the script) the fan goes back to auto mode where the backend has one (`onExit` `auto`).
  Turning the power button off in the app stops the task and runs `fan-curve.ps1 -RestoreAuto`; headless:
  `FanCurveApp.exe --task restore-auto`.
- Headless commands (no window, exit 0 on success; `FanCurveApp.exe --help` lists them all): `--show`, `--validate`,
  `--apply`, `--simulate`, `fan-curve.ps1 -Generate -DryRun`, and `fan-curve.ps1 -Calibrate` (admin; stop the
  scheduled task first; aborts with exit 3 and restores auto at `calibrateMaxC` or after `calibrateNullMax` reads in a
  row with no temp).
