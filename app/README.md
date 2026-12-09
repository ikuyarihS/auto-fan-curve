# Auto Fan Curve

Fan rpm from max(CPU, GPU) temperature for Windows PCs and laptops: a PowerShell script (`fan-curve.ps1`, run as a
logon task) drives the fan, and a WPF desktop app (`app/`) shows the live state and edits the curve. Not UWP: a UWP app
is sandboxed and cannot start or stop the elevated RazerFanCurve task or touch the fan.

## Install

1. Download the latest release from https://github.com/ikuyarihS/auto-fan-curve/releases/latest and unpack it to a folder
   of your choice (any drive). Windows marks downloaded files; `install-task.ps1` and the script clear that mark
   (Unblock-File) so LibreHardwareMonitor loads. Unpacked another way? Run `Get-ChildItem -Recurse | Unblock-File` in the folder.
2. Copy `fan-curve.example.json` to `fan-curve.json` in the same folder. Your `fan-curve.json` is your own config: it is
   never in the repo (`.gitignore` excludes it, the logs, the ambient cache and publish output).
3. In an admin PowerShell run `powershell -ExecutionPolicy Bypass -File install-task.ps1` once: it registers the logon task
   that runs `fan-curve.ps1` elevated and hidden.
4. Start the app. On first run it detects the fan backend and the sensors; what it cannot detect it asks for (tool paths,
   location). Nothing machine-specific (paths, USB ids, city, coordinates) is built in.

## Supported hardware

The fan backend is picked at run time behind one interface; the script logs which one it uses.

| Backend | Hardware | Fan control | Auto mode on exit |
|---|---|---|---|
| Razer | Razer Blade laptops through razer-ctl (`razer-cli`), USB id detected | yes, inside the laptop's min/max rpm | yes |
| LibreHardwareMonitor | desktop boards whose fan controller LibreHardwareMonitor can write | yes, where the board allows it | yes, where the controller has auto |
| Monitor only | anything else, or no writable fan found | no: temps, fan rpm and room temp are shown, the fan is left alone | not needed |

No writable fan is never a crash: the app and the script fall back to monitor only and say so. The hero shows the fan
backend in use ("Fan control: ..." or "Monitor only: ..."). In monitor only and LibreHardwareMonitor mode the Fan card
shows the rpm read back from the board's fan sensors ("-" when none reads), never the curve target.
The LibreHardwareMonitor backend writes board fan headers only: never a pump or cooler header (names with pump, AIO,
liquid, coolant, cooler or water) and never a GPU fan. `"lhmControls": ["CPU Fan", "Chassis Fan #1"]` limits it to those
control names.

Temps without ThrottleStop: the default CPU source is LibreHardwareMonitor (`lhm\` next to the script in the release),
which needs the PawnIO driver (see Owner steps). GPU temp comes from LibreHardwareMonitor (NVIDIA, AMD, Intel), with
nvidia-smi as the fallback. The ThrottleStop log file and HWiNFO shared memory (only when Use HWiNFO is on) stay as
optional extra CPU sources. When no CPU temp can be read the hero says "the fan follows the GPU temp only", never silently.

## Safety

- Never below the backend's minimum rpm and never above its maximum: curve, boost, floor and ramp are clamped to them.
- Sensor loss (no CPU and no GPU temp): the fan goes to `fallbackRpm`.
- On exit (Ctrl+C, end of the script) the fan goes back to auto mode where the backend has one.
- Turn off in the app kills the task, so the script's exit step does not run: the fan stays at its last rpm in manual
  mode until the next start or a reboot.
- Save checks every value before it writes (see Sliders below) and keeps `fan-curve.json.bak`.

## How to add a backend

A backend is one block in `fan-curve.ps1` that answers four things: detect (is this hardware here and writable), limits
(min and max rpm it accepts, and the rpm step), set rpm, and restore auto (or none). Add it to the detection order before
Monitor only, keep its limits inside the safety rules above, and test it with `-SimTemps` / `-DryRun` first (no fan
writes). Open a pull request with the hardware it was tested on.

## Updates

Same flow as RecBox: the app checks GitHub Releases (`releases/latest` of ikuyarihS/auto-fan-curve) at start and on
Check for updates, shows the new version when one is out, and Update now downloads `auto-fan-curve-<version>.zip`, swaps
the install folder (your `fan-curve.json` is not in the zip, so it is kept) and starts the app again. Only a release
install (FanCurveApp.exe next to fan-curve.ps1) swaps itself; a build from source gets a link to the release page.
The version lives in `app/FanCurveApp.csproj` (`<Version>`). A release is made by pushing a tag
`v<major>.<minor>.<patch>`: `.github/workflows/release.yml` builds the app with that version, adds the script,
LibreHardwareMonitor and the example config, and attaches the zip. Headless check: `FanCurveApp.exe --update`.

## App

- On/off: starts or stops the RazerFanCurve scheduled task and shows its real state (Task Scheduler, polled every 3 s).
- Hero: a grid of equal stat cards, label above, value with a smaller unit on one baseline. CPU, GPU and Fan are the
  primary cards, each card with its icon; Outdoor temp and Outdoor humidity (the Open-Meteo values, never called room temp)
  sit in their own group with the source caption (outdoor, location, updated time, the indoor estimate the floor uses),
  from ambient.json the script writes next to the config ("-" when missing or over 2 h old). At narrow window widths the
  cards wrap to 2 rows instead of overlapping. Humidity is shown only, it never changes the fan.
- Settings > reactive: Rise boost, Slow ramp-down, Room-temp floor (keys boostEnabled, riseC, boostRpm, boostHoldSec,
  rampDownEnabled, rampDownStep, rampDownEverySec, ambientEnabled, ambientBaseC, ambientRpmPerC, ambientEverySec; a missing key
  = the script default). Location: locationMode "auto" (default: Windows location, only when Windows already allows it for
  desktop apps, never a prompt; rounded to 2 decimals) or "manual" (Open-Meteo city search or raw lat/lon). The app writes
  location {name, latitude, longitude} for the script and keeps the last manual city in manualLocation (the fallback).
  To use Auto, turn on Settings > Privacy > Location > "Location services" (device level) AND "Let desktop apps access
  your location", then press Detect now; else the manual city is used.
- Built-in preset "Work (2026-12)": curve 50:2600 60:3000 68:3500 74:4000 80:4600 86:5000, min 2600, max 5000, fallback
  4000, average 4, hysteresis 3, poll 3 s, every reactive switch on. Load puts it in the editor; Save (or
  `--preset apply <json> "Work (2026-12)"`) writes it. The build never changes a live fan-curve.json.
- Headless: `--location show|detect|search <q>|manual <q> --config <json>` (tests: env FANCURVE_LOCATOR_STUB=allowed:lat,lon|denied|error,
  FANCURVE_GEOCODE_STUB=<file>); `--render <png> --expand` draws the window offscreen (never shown) with Settings open
  and prints a render-info line.
- Sliders: curve points (temp and rpm) and the main fan-curve.json values. Save checks the curve (temps rising, rpm never
  dropping, rpm in 100 steps inside minRpm to maxRpm, min/max/fallback inside 2000 to 5000), keeps fan-curve.json.bak and
  changes only the edited numbers. fan-curve.ps1 reads its config once at start, so Save restarts a running task.
- Live: last cpu/gpu/fan line of fan-curve.log and the last 8 lines of the cpu-watch log.
- Tray icon: Open, Turn on, Turn off, Exit. Closing the window hides it to the tray.

## Build from source

Run these from the repo root (any drive):

1. Build: `node app\publish-app.mjs` (dotnet build + publish to `app\publish\FanCurveApp.exe`, needs the .NET 11 Desktop
   runtime that ships with the SDK). Close the app first.
2. Start Menu shortcut: `powershell -ExecutionPolicy Bypass -File app\install-shortcut.ps1` (add `-Desktop` for a desktop
   one too). Undo: same command with `-Remove`.
3. Run "Fan Curve" from the Start Menu. No admin prompt.

## Driving it from Claude Code / scripts

Every command runs headless (no window) and exits 0 on success. `FanCurveApp.exe --help` and
`powershell -NoProfile -ExecutionPolicy Bypass -File fan-curve.ps1 -Help` list them all.

| Job | Command |
|---|---|
| show the config and the fan backend | `FanCurveApp.exe --show <fan-curve.json>` |
| check a config before using it | `FanCurveApp.exe --validate <fan-curve.json>` (exit 1 + one `invalid:` line per problem) |
| change values | `FanCurveApp.exe --apply <fan-curve.json> $.minRpm=2600 curve=50:2600,70:4000,85:5000` |
| try a config without touching the fan | `FanCurveApp.exe --simulate <fan-curve.json> 60,70,80:72 [--ambient 32]` |
| a curve from nothing | `fan-curve.ps1 -Config <json> -Generate -DryRun` (prints it), then without `-DryRun` to write it |
| measure the cooling | `fan-curve.ps1 -Calibrate` (admin; stop the scheduled task first; aborts at `calibrateMaxC`) |

Key schema (fan-curve.json; a missing key takes the default):

| Key | Type | Default | Meaning |
|---|---|---|---|
| `backend` | string | `auto` | `auto` (razer, then lhm, then none), `razer`, `lhm`, `none` (monitor-only) |
| `onExit` | string | `auto` | on exit: the backend's auto mode, or `fallback` (fallbackRpm) |
| `mode` | string | `curve` | `curve`: rpm from the curve; `target`: closed loop on cpuTargetC / gpuTargetC, the curve as the floor |
| `cpuTargetC`, `gpuTargetC` | number | 75, 70 | target mode and -Generate: the temps to hold |
| `targetMarginC` | number | 3 | target mode: below target minus this the rpm steps down |
| `targetGainRpmPerC`, `targetMaxStepRpm`, `targetDownStepRpm` | number | 100, 400, 100 | target mode: rpm step up per C over target (capped), step down |
| `curve` | [[temp C, rpm], ...] | 6 points 50..86 C | temps rising, rpm never dropping, inside minRpm..maxRpm |
| `minRpm`, `maxRpm`, `fallbackRpm` | number | 2600, 5000, 4000 | fan limits (clamped to the backend: razer 2000..5000, lhm 500..10000); fallback on sensor loss |
| `intervalSec`, `avgSamples`, `hysteresisC`, `verifyEveryLoops` | number | 3, 4, 3, 5 | poll, averaging, hysteresis, re-check |
| `hysteresisHoldSec` (s) | number, 0..600 | 60 | the hysteresis band holds the last curve step at most this long, then the curve value at the temp is followed |
| `boostEnabled`, `riseC`, `boostRpm`, `boostHoldSec` | bool, number | true, 2, 400, 15 | rise boost |
| `rampDownEnabled`, `rampDownStep`, `rampDownEverySec` | bool, number | true, 100, 15 | slow ramp-down |
| `ambientEnabled`, `ambientBaseC`, `ambientRpmPerC`, `ambientEverySec` | bool, number | true, 25, 100, 900 | room-temp floor: indoor estimate above ambientBaseC adds ambientRpmPerC per C (default room 26 C: +100 rpm) |
| `roomTempC` (C) | number, 10..40 | 26 | your room temp (indoors); drives the room-temp floor. The older `indoorSetpointC` is read when it is missing |
| `outdoorNudge`, `outdoorNudgeMaxC` (C) | number, 0..1 and 0..5 | 0.1, 1.5 | the Open-Meteo OUTDOOR temp only nudges it: indoor = roomTempC + clamp((outdoor - roomTempC) * nudge, -max, +max); no location = roomTempC alone |
| `targetDownEverySec` (s) | number, 3..120 | 15 | target mode: at most one down step per this many seconds (rate limit) |
| `locationMode`, `location`, `manualLocation` | string, {name, latitude, longitude} | `auto`, none | where the outdoor temp is read |
| `calibrateMaxC`, `calibrateHoldSec` | number | 90, 60 | -Calibrate safety cap and hold per level |
| `cpuSource`, `throttleStopIni`, `hwinfoEnabled`, `hwinfoExe`, `razerCli`, `pid`, `lhmDll`, `lhmMinPct`, `lhmControls` | | | sensor and backend paths, all optional (detected when missing) |

Ramp-down bound (curve mode): once temps are steady below, the fan reaches the curve value at that temp (or the
room-temp floor when that is higher) within hysteresisHoldSec + intervalSec + rampDownEverySec * (1 +
ceil((fan rpm - curve rpm) / rampDownStep)) seconds, at most hysteresisHoldSec + intervalSec + rampDownEverySec * (1 +
ceil((maxRpm - minRpm) / rampDownStep)) (defaults 60 + 3 + 15 * 25 = 438 s, about 7 minutes): the hysteresis band holds the
last step at most hysteresisHoldSec, then the fan eases down one rampDownStep per rampDownEverySec. While the fan is
not on the curve value the log line ends in a plain `why="..."` (for example `easing down from a recent peak, -100 rpm
every 15 s; curve wants 3400, reached in about 60 s`, `+200 rpm: room is warm`, `boost: temp rising fast, +400 rpm`,
`hysteresis: holding 3600 rpm for up to 45 s more`), and the Curve chart draws the actual fan rpm as its own ring
marker next to the curve value at the live temp (rounded to 100 rpm and held in min..max fan, as the script reads the
curve), with that line under it.
Target mode (`mode` `target`): each poll error = max(cpu - cpuTargetC, gpu - gpuTargetC); the loop steps up only while
above target and rising (not while falling), holds its rpm inside the margin band (from target - targetMarginC up to
the target: hysteresis, so a temp held there by a faster fan keeps that fan, and the why line ends in `inside the
margin: hold`), steps down by targetDownStepRpm at most once per targetDownEverySec below target - margin, and is
clamped to curve..maxRpm every poll (anti-windup); the log shows target, err, step and the reason. The ramp-down bound
above holds in target mode from the moment temps are steady below target - targetMarginC, with the smaller of
rampDownStep and targetDownStepRpm as the step and the larger of rampDownEverySec and targetDownEverySec as the
interval (defaults: 438 s).

## Owner steps

1. The running fan task keeps the old script until it restarts: after updating, turn the task off and on in the app (or
   log off and on). Nothing changes on the live machine before that.
2. Exit behaviour changed: on Ctrl+C or end of the script the fan now goes back to auto mode (`onExit` default
   `"auto"`), where before it was set to the fallback rpm (4000). To keep the old behaviour add `"onExit": "fallback"` to
   your `fan-curve.json`. Turn off in the app still kills the task, so the fan stays at its last rpm until the next start.
3. CPU temp without ThrottleStop: install the PawnIO driver from the official site https://pawnio.eu (run its installer
   as admin), then turn the task off and on. The app and the script only check for it (the script logs
   `cpu driver: PawnIO installed|missing`); they never install a driver. Undo: uninstall PawnIO from Windows Settings > Apps.
4. Board fans (LibreHardwareMonitor backend): the task must run elevated (install-task.ps1 does this). If a header drives
   a pump under a generic name, list your real fan headers in `"lhmControls"` or set `"backend": "none"`.
5. First release: push a tag `v1.0.0`; the workflow makes the release the updater finds.

## License

MIT, see `LICENSE` in the repo root.
