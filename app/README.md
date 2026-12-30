# Auto Fan Curve

Fan rpm from max(CPU, GPU) temperature for Windows PCs and laptops: a PowerShell script (`fan-curve.ps1`, run as a
logon task) drives the fan, and a WPF desktop app (`app/`) shows the live state and edits the curve. It is a classic
desktop app, not a UWP (Microsoft Store style) app: a UWP app runs in a sandbox and cannot start or stop the
RazerFanCurve task, which runs elevated (with admin rights, so it may write the fan), or touch the fan.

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
| Razer | Razer Blade laptops: the Rust version (`rust/`) by itself, nothing to download; 1.x through razer-ctl (`razer-cli`), USB id detected | yes, inside the laptop's min/max rpm | yes |
| ThinkPad (the Rust version only, `rust/`) | Lenovo ThinkPads, through their embedded controller; of two fans the first one | yes, in 7 steps from minRpm to maxRpm | yes |
| LibreHardwareMonitor | desktop boards whose fan controller LibreHardwareMonitor can write | yes, where the board allows it | yes, where the controller has auto |
| Monitor only | anything else, or no writable fan found; laptops of other makers (Asus, Dell, HP, MSI) too: each has a hidden way of its own to the fan, and a wrong byte there can stop it | no: temps, fan rpm and room temp are shown, the fan is left alone | not needed |

No writable fan is never a crash: the app and the script fall back to monitor only and say so. The app's Settings panel
(see App below) shows the fan
backend in use ("Fan control: ..." or "Monitor only: ..."). In monitor only and LibreHardwareMonitor mode the Fan card
shows the rpm read back from the board's fan sensors ("-" when none reads), never the curve target.
The LibreHardwareMonitor backend writes board fan headers only: never a pump or cooler header (names with pump, AIO,
liquid, coolant, cooler or water) and never a GPU fan. `"lhmControls": ["CPU Fan", "Chassis Fan #1"]` limits it to those
control names.

Temps, self sufficient: the CPU source is LibreHardwareMonitor (`lhm\` next to the script in the release), which needs the
PawnIO driver; Settings shows the driver state under the CPU source line and installs or updates it on a click (see the
[App](#app) and [Owner steps](#owner-steps) sections below). GPU temp comes from LibreHardwareMonitor (NVIDIA, AMD, Intel), with nvidia-smi as the fallback. When no
CPU temp can be read the app says "the fan follows the GPU temp only", never silently.

## Safety

- Never below the backend's minimum rpm and never above its maximum: curve, boost, floor and ramp are clamped to them.
- No CPU and no GPU temp: the hard ceiling, full speed, until a temp reads again. Another poll error: after 3 failed
  polls in a row the fan goes to `fallbackRpm`, or stays faster when it is or should be (v1.2.5: the fallback never slows a
  fan, and under the hard ceiling it is `maxRpm`, at once; never in monitor only or -DryRun).
- A temp that was read before and is not now goes on counting with its last reading, for the curve, target mode and
  learning, so a lost sensor may make a fan faster, never slower than with that temp still at its last reading (v1.2.5).
  The learner's guards and every step to a faster fan go on; only a step to a slower one waits until the temp is read
  again. What the lost part really does meanwhile nobody can know: the CPU not read for 2 polls is full speed.
- On exit (Ctrl+C, end of the script) the fan goes back to auto mode where the backend has one.
- Turning the power button off in the app stops the task, then runs `fan-curve.ps1 -RestoreAuto` hidden: the fan goes back to auto mode
  where the backend has one (the app shows an error when that restore fails).
- Save checks every value before it writes (see Editing below) and keeps `fan-curve.json.bak`.
- Pumps (v1.1.0, per-header control): a header read as a pump (by name, by `"role": "pump"`, by an earlier detection in
  `hardware.json`, or by its rpm signature: at or above `pumpRpmMin` 2500 rpm while the other fans are at or below
  `fanRpmMax` 1800 rpm) is never written; an empty header (never seen spinning) is never written; a header is first
  written only after its rpm was seen below `pumpRpmMin`. HOW-TO-TUNE.md section 2a.
- Per header, each fan curve reads its own temp (`headers[].source`: cpu, gpu, board, any sensor key, or the hottest
  of several). Razer laptops (razer backend, e.g. Blade 17 2022): per-header control stays off and the single curve runs
  as in v1.0. It also stays off on any backend when the config has Razer keys (`razerCli`, `pid`) or the machine has a
  battery (Win32_Battery, a laptop), so a laptop whose razer-cli stops resolving never gets `"headers"` in its config
  or a `hardware.json`; `"perHeader": true` overrides that (not the razer backend). The app then hides Settings, Fans
  and the dashboard's Fans cards (HOW-TO-TUNE.md section 2a).

## How to add a backend

A backend is one block in `fan-curve.ps1` that answers four things: detect (is this hardware here and writable), limits
(min and max rpm it accepts, and the rpm step), set rpm, and restore auto (or none). Add it to the detection order before
Monitor only, keep its limits inside the safety rules above, and test it with `-SimTemps` / `-DryRun` first (no fan
writes). Open a pull request with the hardware it was tested on.

## Updates

The app checks GitHub Releases (`releases/latest` of ikuyarihS/auto-fan-curve) at start and on
Check for updates, shows the new version when one is out, and Update now downloads `auto-fan-curve-<version>.zip`, swaps
the install folder (your `fan-curve.json` is not in the zip, so it is kept) and starts the app again. It updates where
the running copy lives: the exe's folder, plus fan-curve.ps1, install-task.ps1, fan-curve.example.json and `lhm\` in the
folder that holds fan-curve.ps1 (next to the exe in the release zip, or up to five folders above it, e.g. the repo root
when the app runs from `app\publish`). It never opens a browser: a release with no auto-fan-curve zip only gets a
status-line message. The swap copies every file of the zip (robocopy /IS /IT /IM, also same-size same-time files). In the
split layout it first backs up the root fan-curve.ps1, install-task.ps1, fan-curve.example.json and `lhm\` it overwrites
to `_update\<stage>\_root-backup`, where `<stage>` is the folder the release zip is unpacked to, named
`<release tag>-<yyyyMMddHHmmss>` (the download time, e.g. `_update\v1.0.2-20261210081500`). When the fan task is just being
turned on, off or restarted, the update waits for that to finish before the swap starts (v1.2.5). When the app still runs
60 s after the swap started, nothing is copied; a robocopy exit of
8 or more stops the swap, and `_update\swap.log` ends with `swap FAILED ...` (not `swap done`) and the app is not
restarted. One case is not a failure: a file the running fan task holds open (`lhm\` loaded by its powershell) that is
already byte-equal (SHA-256) to the release copy counts as copied; a held file that differs still fails the swap. `--update` prints `install=release|split|app` (script next
to the exe, above it, none found).
The swap replaces fan-curve.ps1 on disk, but a running RazerFanCurve task keeps running the old fan-curve.ps1 (its
powershell read the script once at start) until the task is restarted. So at its first start after a swap
(`_update\swap.log` ends with `swap done`, or with `robocopy exit N`, N below 8, when the swap script of the app you
updated from, 1.0.1 or older, wrote it) the app restarts a running task itself, with the same stop-and-start the Fan
task section's power button and a Save use (one powershell call reads the task state and runs the stop and the start
only while it reads Running, so a task turned off in Task Scheduler meanwhile stays off; a Save restart does the same),
and appends the outcome to `swap.log` (`fan task restarted by the app after the swap ...`, or `... FAILED: <reason>`;
a line is written before the restart, so a later start never restarts it again). When it cannot (the task is off or not
installed, the restart fails, the older swap script logged `robocopy exit` 8 or more, or the app runs with another
`--config`), the About update line says so, e.g. "Updated:
turn the fan task off and on once (the power button) so it runs the new fan-curve.ps1"; a task that is off runs the new
script when turned on.
When the swap itself stopped (`swap.log` ends with `swap FAILED ...`), the next start shows the reason once on the About
update line and never restarts the task: "The last update did not finish: <reason>. If Check for updates still offers
the update, click Install again. If it reads up to date (the app was replaced, another file was not): turn the fan task
off (the power button; it holds lhm\ open), close the app (also from the tray icon), unpack the release zip from GitHub
Releases over <install folder> (it holds no fan-curve.json, so your settings stay; when fan-curve.ps1 sits in the folder
above, copy fan-curve.ps1 and lhm\ there too), then start the app and turn the task on." A robocopy step can replace
FanCurveApp.exe before a later one fails (lhm\ held by the fan task), so the app may already read up to date with no
Install button: that is why the manual step is named. The start then appends `the app showed the failed swap once:
<reason>` to `swap.log`, so the line shows only once.

Caption test (owner-runnable): `FanCurveApp.exe --why-caption-test [--script <fan-curve.ps1>]` (or
`dotnet run --project app -- --why-caption-test`) runs the "Why the fan is not on the curve" fixtures in
`app/WhyCaptionTest.cs` (the screenshot state fan 4000 / curve 3000 / held 3200 for 40 s: ramp-down only, 150 s; hold
only: 42 s; ramp only: 75 s; both; the room floor equal to the held step: the floor is named, never the hold; on the
curve: no caption) through the app's caption and fan-curve.ps1's own Get-WhyPlain (run hidden by powershell). It prints
PASS/FAIL per fixture and exits 0 = all pass, 1 = a fail, 2 = fan-curve.ps1 not found or not run.
Room estimate (v1.2.3): `FanCurveApp.exe --room-estimate [<fan-curve.json>]` prints the indoor estimate fan-curve.ps1
uses for a config and the ambient.json beside it (`room=20.0 source=outdoor`; source `fixed`, `outdoor` or `roomTempC`).
With the Room-temp floor on it is the Room (est.) value the dashboard shows and the value the script logs as
`ambient=indoor X C`; with `ambientEnabled` false the dashboard hides the card (its value is `-`) and the script logs
`ambient=off`, while the CLI still prints roomTempC (`room=24.0 source=roomTempC` with the defaults; source `fixed` with
roomTempFixed on or outdoorNudge 0), the estimate the script keeps with no outdoor temp. Every on/off key (boostEnabled,
rampDownEnabled, ambientEnabled, roomTempFixed) is read by one rule, the script's Test-CfgOn and the app's
ReactiveStore.ScriptOn (Settings, the dashboard and `--room-estimate` all call it): true, `"true"` (trimmed, any case)
or 1 = on, anything else off; a missing switch is on, a missing roomTempFixed off. `tests/room.tests.ps1` compares the
two (fixtures for 16, 24, 30 and 35 C outside, a stale and a missing ambient.json, one of another place, none with no
location set, one dated 30 min and one 5 min ahead of the clock, an `at` with no UTC offset (local time), ambientEnabled
false, `" true "` (on) and `" False "` (off), a location with string latitude / longitude (nested and flat, also read by
`--location show`), a fixed room (roomTempFixed true, `" True "` or 1; `"yes"` is not fixed), outdoorNudge 0 (fixed), a
v1.2.2 nudge config (outdoorNudge 0.6, outdoorNudgeMaxC 6: not fixed), roomRiseC 3, roomTempC 32 and indoorSetpointC 32,
string-valued keys; and every ambientEnabled on/off value (missing, null, true, false, `"true"`, `" true "`,
`"\tTRUE\n"`, `" false "`, `"yes"`, `"1"`, 1, 1.0, 0, 2, [true]) through `--location show` (ambient=on / off) and
`--room-estimate`, each against the script's Get-CfgOn).
Toast test (v1.2.2): `FanCurveApp.exe --toast-test` runs the cooling-check toast record (`app/HealthToastTest.cs`)
without a window or tray: a warning raised while the app was closed is not marked shown before the tray exists, toasts
once after, not again on the next refresh or a restart, again when raised anew; exit 0 = all pass, 1 = a fail.
CPU target test (v1.2.5): `powershell -NoProfile -ExecutionPolicy Bypass -File tests/target.tests.ps1` drives a changed
target through the fan task's own poll against a thermal model (80 -> 70 -> 75 under a steady load, a load too hot for
the new target, the guards right after a raise) and runs `FanCurveApp.exe --target-test`, the dashboard's "Keep CPU
under" control on temp configs, no window shown.

Process test (v1.2.5): `powershell -NoProfile -ExecutionPolicy Bypass -File tests/process.tests.ps1` ends the app, the
script and their helpers by force at a bad moment and counts programs, handles and threads before and after; it includes
`FanCurveApp.exe --process-test`.

The test files build the app themselves when it is not there or older than its sources, with no build server left running,
and count and end only programs they started, by id and exact start time (`tests/shared.ps1`, tested by
`tests/shared.tests.ps1`).

Fault test (v1.2.5): `powershell -NoProfile -ExecutionPolicy Bypass -File tests/faults.tests.ps1 [-Part
sweep|status|razer|nvidia|lhm|restart]` loses every temp in turn (one poll, for good, on and off, read once in 20 polls, gone
and back), also from a learned slowdown, and compares each fan at every poll with the run that lost nothing, checks what
`fan-auto.json` and the Profile card say about a lost temp, runs the real loop against stub `razer-cli` and `nvidia-smi`
programs that hang or fail and against a made-up LibreHardwareMonitor (two GPUs, a lost board sensor, a fan header that
refuses its write), and ends the app by force in the middle of a task restart (stub cmdlets, never the real task).

Clock probe (read-only, the real CPU): `powershell -NoProfile -ExecutionPolicy Bypass -File tests/probe-lhm-clocks.ps1`
loads LibreHardwareMonitor like the fan task (CPU only, nothing written, the fan task and the app untouched) and prints
every CPU clock sensor and what Get-CpuClock reads from them; run it as admin for the values (`-Fixture <json>`
saves them).
The version lives in `app/FanCurveApp.csproj` (`<Version>`). A release is made by pushing a tag
`v<major>.<minor>.<patch>`: `.github/workflows/release.yml` builds the app with that version, adds the script,
LibreHardwareMonitor, the example config, this README and HOW-TO-TUNE.md, and attaches the zip. Headless check:
`FanCurveApp.exe --update`.
Check for updates (Settings > About) always answers next to the button with the current version first: "Version x.y.z -
checking..." at once, then "Version x.y.z - up to date", "Version x.y.z - update available: a.b.c" with an Install button,
or "Version x.y.z - could not check: <reason>". In v1.0.0 the start check disabled the button and showed nothing until it
ended, with a 5 minute timeout, so a slow GitHub answer left a dead button; now no check disables it, a click during a
running check joins it, and the check gives up after 15 s with its reason (a watchdog ends it 20 s later whatever the
request does). In v1.0.1 the start check ran before the app's message loop, so its answer never reached the label and
About showed "Checking..." until a click; now the start check is posted to the message loop and its answer reaches the
label whether About is open or not (`FanCurveApp.exe --update-ui --app-start` tests that path headless).

## App

The app's design rules (tokens, type, spacing, colours, motion, the health banner and toast) are in
[app/DESIGN.md](DESIGN.md); a UI change follows it.

- Layout: one window, the dashboard plus a Settings side panel (app/DESIGN.md, Layout).
  The dashboard shows the five stat cards, the Fans and Temperatures cards (desktop boards, v1.1.0) and the curve chart (with per-header control running: the Fan curves card instead of the curve chart and the Fan stat card, below), plus one round power toggle in its header (accent ring when the fan task is on, neutral outline when off; hover for the state); the Settings button (top right)
  opens the panel on the right with everything else, one section at a time (Curve, Fans, Task, Tuning, Driver, About):
  task on/off and its state line, the curve point table and presets, the settings groups, the fan backend and CPU temp
  driver box, location, Check for updates and the version, and the log lines. The panel slides in beside the
  dashboard (the window widens when the screen has room) or over it on a narrow window; the dashboard stays visible.
  Back (or Esc) closes it.
- On/off: starts or stops the RazerFanCurve scheduled task and shows its real state (Task Scheduler, polled every 3 s).
  The state line (Settings > Fan task; the power button's tooltip says the same, the tray tip the short word) per Task
  Scheduler state: Running = "On: the RazerFanCurve task is running" (On); Ready = "Off: the RazerFanCurve task is
  stopped" (Off); Queued = "Starting: the task is queued"; Disabled = "The RazerFanCurve task is disabled in Task
  Scheduler" (Off); NotFound = "Not installed: no scheduled task named RazerFanCurve; run install-task.ps1 in an admin
  shell once" (Not installed); Error = "Could not read the fan task state: <reason>"; Unknown = "The fan task state is
  not known: <reason>"; any other state = "Task state <name>".
  Turning it off puts the fan back in auto (`fan-curve.ps1 -RestoreAuto`, run hidden once the task stopped); a Save restart
  does the same only when the task does not come back. The lhm backend needs admin to write its fan controls, so from a
  non-admin app its restore can fail; the app then says so.
- Fans card (v1.1.0, from `fan-status.json` the fan task writes every poll; hidden when there is none, when it is over
  10 minutes old (a file left by an earlier run), and where per-header control never runs: the razer backend, Razer
  keys in the config, a laptop with no `"headers"`):
  one row per board fan header and the pump: the name, its role and source temp ("Radiator, CPU 65.5 °C"), the rpm,
  and the percent the script set as a thin bar (or "Board control" for the pump, an off header or one waiting on the
  pump guard); empty headers in one line under it; "Last status at HH:mm:ss: the fan task is not running" when the file
  is older than 30 s. Fan curves card (shown while `fan-status.json` lists headers): one chart per driven header,
  its curve (temp to percent) as the fan task runs it, the header's source temp named ("Radiator, follows CPU, now
  60.0 °C (smoothed 68.3 °C), set 57%"), drawn as the curve chart is (v1.1.1): numbered points, the dashed "now 60 °C"
  line at the source temp, the curve's value there as a grey dot ("curve 38%"), the dashed set line and ring at the
  percent set ("57% set (1,400 rpm actual)"), and when the two differ the fan task's reason under the chart ("Easing
  down at 57%: 2% a poll at most, curve says 38%."; also hysteresis, the smoothed temp, a stall); the single rpm curve chart and the Fan stat card drive nothing in this
  mode and are hidden. Temperatures card: every temp the script reads (CPU, GPU, board and each board, CPU and GPU
  sensor) by its usual name (VRM MOS, VSoC MOS, PCH, PCIe x16, CCD1, GPU memory junction; never a raw key such as
  `board.vrmmos`, which is in the tooltip as the source key a header can use).
- Cooling health banner (v1.2.2): when fan-status.json (fan-auto.json on the laptop) lists `"health"` warnings (HOW-TO-TUNE.md, Health warnings), a caution banner sits at the top of the dashboard above the stat cards: the warning icon, "Cooling check: N warning(s)", then per warning its plain sentence and "Since 14 Dec 08:04". It is announced to screen readers when it appears, slides in once (static with Windows animations off) and is gone (no gap) once the fan task clears the last warning. A warnings list left by a stopped task stays shown until a running task clears it.
- Health toast (v1.2.2): each new warning id raises one Windows notification from the tray icon (title "Cooling check", the warning's sentence, about 10 s). The ids already shown (with their since time) are kept in `fan-health-toasted.json` beside the config, so a restart of the app does not repeat them; an id that clears drops out of that file, so the same condition raises a toast again if it comes back. Headless renders never toast. A warning raised while the app was closed toasts once when the app starts: nothing is marked as shown before the tray icon exists (the first refresh runs before it; `FanCurveApp.exe --toast-test` checks this without a window).
- Settings > Fans (v1.1.0): pick a header; its role (a header the script reads as a pump stays read-only, the reason
  shows), Set by fan task, temp source (CPU, GPU, board, the hotter of two, or any temp the script reads; full width under its label),
  Min / Max (%), hysteresis, smoothing, step down, and its curve points (temp, percent) with a small chart and the live
  point. Save writes `"headers"` in fan-curve.json (under `fan-curve.json.lock`, old file kept as `.bak`); the
  running fan task applies it within one poll, so a headers-only Save never restarts the task.
- Dashboard stat cards: a grid of equal stat cards, label above, value with a smaller unit on one baseline. CPU, GPU, CPU power
  (the CPU package watts from LibreHardwareMonitor, `cpuPowerW` in fan-status.json; v1.1.1, it replaced the Avg card,
  which mostly equalled CPU) and Fan are the primary cards, each card with its icon; the CPU power card hides when the
  fan task does not report the package power (no sensor, a laptop, the razer backend) and the row re-flows; Room (est.) (the indoor estimate that sets the room-temp floor, logged by the
  script as `ambient=indoor X C`) is the fifth card in the same row, the same size and dial as the others; its detail
  caption (how the value was reached: outdoor + roomRiseC under your AC temp, or your AC temp, or your fixed room temp,
  and the Open-Meteo outdoor temp, location and updated time from ambient.json; no fresh outdoor reading = your room temp
  alone) is in Settings under the task state line.
  Each value is colour coded with a word under it (never colour alone): CPU and GPU on one scale from the saved
  curve, Cool (blue) below curve point 1's temp, Warm (orange) from it up to the temp where the curve reaches max fan,
  Hot (red) at or above that. Fan has its own rpm bands in the same three colours: Low (blue) at or below point 1's
  rpm (the curve's floor, where an idle fan sits), Mid (orange) above it and under max rpm, Max fan (red) at max rpm.
  The % in the word is the fan's own rpm as a share of max rpm (rpm / maxRpm, not (rpm - minRpm) / (maxRpm - minRpm)),
  and the idle point's share (point 1's rpm / maxRpm) is named as the band edge: 4000 of 5000 with point 1 at 2600 reads
  "Mid, 80% of max (idle 52%)", 2600 of 5000 reads "Low, 52% of max (idle 52%)". A cue too long for a narrow card
  is trimmed; hover it for the whole line. CPU power has its own watt bands, the same three colours: Light (blue) under
  45 W, Busy (orange) 45 to 100 W, Heavy (red) 100 W or more. Since v1.2.2 its tooltip also gives the CPU clock of the
  last poll (fan-status.json `cpuMHz` average, `cpuMaxMHz` fastest core) when the fan task reports it; the CPU card also shows it
  under the temp as one line, "4850 MHz avg, 5050 max" (the Rust app since 2.0.6: the fastest core, "Top core 5050 MHz", with the average in the tooltip; the average alone when only that reads; no line and no gap while no
  clock has shown; once one has, a null clock or a report older than 30 s leaves the line's space empty, so the cards
  never jump; fan-auto.json's copy on the laptop).
  Room (est.) is neutral
  unless above 30 °C (orange). The colours hold 4.5:1 on the card on the dark and light theme.
  The Room (est.) card and its caption hide while the Room-temp floor (`ambientEnabled`) is off, since the script then
  applies no room floor; they come back once it is switched on. In target mode (`"mode": "target"`, set only in
  fan-curve.json: the app has no switch for it) the fan follows the CPU and GPU targets, not the curve. CPU is then
  banded on cpuTargetC and GPU on gpuTargetC, with the margin band = target - targetMarginC up to the target (the temps
  where the loop holds its rpm, see Target mode below): Cool (blue) under the margin band, At target (orange) inside it,
  Hot (red) over the target. Fan is neutral (no colour, no curve scale): it reads "Target mode: no curve band", or "Max fan" in red at max rpm.
  The "Last log line" never shows humidity (it drives nothing); the script logs the Open-Meteo reading as
  `ambient: outdoor=X C`.
  The five cards (Room the same size as the others, one dial size) sit in one row at about 900 px and up; narrower,
  they wrap evenly (3+2, then 2+2+1 at the narrowest), every card the same width, never a lone card beside empty space.
  A value scales down inside its own card, so no value meets another at any window width.
- Settings > reactive: Rise boost, Slow ramp-down, Room-temp floor (keys boostEnabled, riseC, boostMinTempC, boostRpm, boostHoldSec,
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
  FANCURVE_GEOCODE_STUB=<file>); `--render <png>` draws the dashboard offscreen (never shown), `--render <png> --expand`
  the dashboard with the Settings panel open (push or overlay by `--width`) and its Tuning groups open, every section
  unless `--section curve|fans|task|tuning|driver|about` picks one (`<png>.form.json`: the number box grid and the panel);
  `--header <match>` opens Settings > Fans on that header (e.g. `--header "System Fan #4 / Pump"` for the pump view)
  instead of the first driven one;
  `--scale 100|150` (default 150) the display scaling the PNG is drawn at;
  `--update-ui [--with-start-check]` clicks Check for updates headless
  (env FANCURVE_UPDATE_FEED=<json file>|fail, FANCURVE_UPDATE_DELAYMS=<ms>) and prints every status text it showed;
  `--render` writes its PNG
  and prints a render-info line. Test inputs: `--live <C>:<rpm>` sets the chart's live temp and fan rpm, `--stats
  <cpu>,<gpu>,<cpu watts>,<rpm>[,<room>]` the hero values (no room = the estimate from the config and ambient.json);
  `<png>.bounds.json` gets the hero card and value boxes with each value's band, colour and cue word, and
  env FANCURVE_CHART_LAYOUT=<file> gets `<file>.texts.json` (every chart text box, the plot, the dots) and
  `<file>.fanline.json` (the fan line's y, label and segments).
- Editing: every value is a number box; its label names the unit ("Min fan (rpm)", "Hold (s)"). Type a value, step it with the Up/Down
  keys or the mouse wheel, or press the - and + steppers inside it; hold Shift for steps of 5 °C or 500 rpm (five
  steps on other boxes). Each box takes its min, max and step from the app's one field table (ConfigStore), the same
  table Save and `--validate` check against: curve temps in 1 °C steps inside 30 to 100, curve rpm in 100 rpm steps
  inside minRpm to maxRpm, min/max/fallback fan inside 2000 to 5000; a value past a limit is clamped to it. Tab moves
  through the boxes in reading order and every box carries an accessible name.
- Curve: the chart on the dashboard (temp across, rpm up) and the table of points in Settings, two number boxes per row
  (°C, rpm), each with - and + steppers drawn from the same icon font (Segoe Fluent Icons, same size and baseline), and
  a trash button at the row end with tooltip and accessible name "Remove point N"; the chart and the table stay in
  sync. On the chart, drag a point to move it (it snaps to 1 °C and 100 rpm, the field steps),
  double-click to add a point, right-click a point to remove it. Live checks: a temp that is not above the row before
  it, or an rpm outside min to max fan, turns that box red with a one-line reason under it, and Save stays disabled
  until it is fixed. Presets Quiet / Balanced / Cool fill the curve in one press, then you fine-tune; each one passes
  `--validate` and stays inside min to max fan and the backend clamp. Their points (temp °C : share of the way from min
  fan to max fan, the rpm snapped to 100 rpm), defined once in `BuiltInPresets` in MainWindow.cs: Quiet 55:0 65:0.1
  72:0.25 78:0.5 83:0.75 88:1; Balanced 50:0 60:0.2 68:0.4 75:0.6 81:0.85 86:1; Cool 45:0.1 55:0.3 62:0.5 70:0.7
  76:0.9 82:1. A
  dot on the chart marks the current temp and fan rpm (the last fan-curve.log line), so you see where you are on the
  curve.
- Settings: the same number boxes, grouped by the explicit group column of the field table (`ConfigStore.Settings`,
  never by words in the key): Curve (min, max and fallback fan), Smoothing and timing (hysteresis, average of samples,
  poll every), Target mode (only while the file says `"mode": "target"`, v1.2.5; other files keep these keys but show no
  box for them, the everyday CPU target is on the dashboard's Profile card: `cpuTargetC` 40 to 100 °C, `gpuTargetC` 40 to 100 °C, `targetMarginC` 0 to 20 °C in 0.5
  steps, `targetGainRpmPerC` 0 to 2000 rpm/°C, `targetMaxStepRpm` and `targetDownStepRpm` 100 to 3000 rpm,
  `targetDownEverySec` 3 to 120 s: the script's clamps with an upper bound the app sets), Backend (verify fan every),
  CPU watch (the `cpuWatch` keys; its CPU load comes from ThrottleStop, HWiNFO or the LHM `CPU Total` load sensor), plus the Room and outdoor switch boxes. Under each box a hint gives its allowed range;
  its tooltip leads with the "symptom it fixes" text, kept in one table (`ConfigStore.Symptoms`, each text the
  HOW-TO-TUNE.md cell verbatim; a probe compares the two). In target mode a target key the file lacks still gets its box,
  at the script default, under a note naming those keys; change one and Save adds that one key to fan-curve.json (every
  other byte kept, `.bak` as usual); left at the default it is never written.
- A key the file does not have yet (a target-mode key in an older config): the window's Save adds it (byte-preserving:
  `"key":  value` after the last top-level value, in the file's own newline and indent, nothing else moves) only when
  the value differs from the script default, so an untouched box writes nothing. The CLI (`--apply`, `--save`) still
  edits only keys already in the file and prints `unknown setting` for any other.
- Typing a number: `3000`, `3,000` and `3 000` read as 3000 in an rpm box (or any box whose range reaches 1000); `63.5`
  and `63,5` (one comma, one digit after it) read as 63.5. `1e4`, `4.5k` or any other text is invalid: the box keeps
  the text, turns red and Save stays off (never a silent fall back to the minimum). One rule for every box
  (`NumberText.TryParse` in ConfigStore.cs).
- Revert discards every unsaved change and puts back the values last loaded. Save checks the curve (temps rising, rpm
  never dropping, rpm in 100 steps inside minRpm to maxRpm, min/max/fallback inside 2000 to 5000), keeps
  fan-curve.json.bak and changes only the edited numbers (every other byte of the file stays as it was).
  fan-curve.ps1 reads its config once at start, so Save restarts a running task.
- Live: last cpu/gpu/fan line of fan-curve.log and the last 8 lines of the cpu-watch log.
- CPU temp driver (PawnIO), in Settings under the CPU source line. Do you need it? Only for the CPU temp through
  LibreHardwareMonitor with no ThrottleStop or HWiNFO source (without it the fan follows the GPU temp only); with an
  older CPU source that works, the fan already works and the driver is optional. The button reads `Install CPU temp driver` (not installed), `Update CPU temp driver
  (installed X, latest Y)` (older than the latest release), `Update CPU temp driver (installed version unknown, latest Y)`
  or `CPU temp driver X (latest)`. A missing driver says "the fan follows the GPU temp only" only when the CPU temp would
  come from LibreHardwareMonitor; with an older source (ThrottleStop, HWiNFO) that works it says the driver lets the app
  read the CPU temp itself. The latest release of
  namazso/PawnIO.Setup is read once per app start in the background; a network failure is a quiet note, never a dialog.
  Nothing runs without the click: it downloads `PawnIO_setup.exe` (https, only from github.com; a redirect only to GitHub's
  download hosts) into a fresh randomly named folder under `%TEMP%`, holds the file open against writes and deletes,
  refuses it unless its Authenticode signature is Valid and its signer is `CN=namazso.eu, O=namazso`, checks both again
  right before it runs it elevated (Windows admin prompt), then deletes the folder. Installed = the PawnIO driver service;
  its version = the PawnIO uninstall entry, else the driver file. Headless: `FanCurveApp.exe --driver check|verify <file>|fetch`
  (fetch never runs it).
- An unknown leading option or a bare word or path (`FanCurveApp.exe --bogus`, `FanCurveApp.exe foo`; the app takes no positional argument) prints a one-line usage error and exits 2; it never opens the window
  and never signals the running app. No arguments opens or shows the window.
- Tray icon: Open, Turn on, Turn off, Exit. Closing the window hides it to the tray.

## Profiles and smart control (v1.2.0)

One click picks how the fans behave; the fan task can also pick for you, learn from what it logs and trim each fan a
little, and you can override any of it.

**Profiles.** Built in: Quiet, Balanced (the curves exactly as drawn, the default), Cool and Game. A profile never
replaces a fan's own curve; it moves it: per role (radiator, case fans, the laptop fan) a temp shift (plus = the curve
starts later, quieter), an offset (percent, or rpm on the laptop), an optional min and max, optionally its own curve,
plus the pump speed (only for a pump you already hold at a fixed speed; it only raises that speed: the pump runs at the
higher of the two) and the targets learning holds (CPU, GPU, board; Balanced holds the CPU at 75 °C, so learning never
trims the radiator down while the CPU is warm; Game and Cool hold 75 °C too with more fan, Quiet 85 °C; a profile without
`cpuTargetC` gets 75 °C). A profile `minPct` of 0 means the fan's own min, never 0%. Edit them or add your own in
Settings > Profiles, or in `fan-curve.json`:

```json
"profile": "Balanced",
"profiles": { "Night": { "cpuTargetC": 88, "case": { "shiftC": 5, "maxPct": 45 }, "laptop": { "maxRpm": 3800 } } },
"autoProfile": { "enabled": true, "holdSec": 60, "rules": [ { "profile": "Game", "processes": ["cs2", "PathOfExile*"], "gpuLoadPct": 85 } ] },
"hardCeilingC": 85, "gpuCeilingC": 87, "learning": true, "thermalLogEverySec": 10, "thermalLogMaxKB": 4096
```

A config entry with a built-in's name (any case) replaces that built-in; Settings > Profiles > Reset to built-in removes it.

**Keep CPU under (v1.2.5).** The dashboard's Profile card has the CPU target on it: "Keep CPU under [-] 75 °C [+]", with
the name of the profile it belongs to (the one that runs now, also when Auto picked it).

- Lower = cooler and louder. - and + step by 1 °C, 40 to 95; or type the number.
- It saves on its own a moment after the last change (one write for a burst of clicks), no Save button, no restart. Only
  that profile's `cpuTargetC` changes in `fan-curve.json`. A built-in with no entry there gets its whole built-in body
  with it, since an entry replaces the built-in.
- The profile switches while a change waits: the number goes to the profile it was typed for.
- A save that fails says why beside the number and shows the number that is really in the file.
- The CPU gauge ("Keep under 75 °C"), the profile buttons' tooltips and Settings > Profiles show the same number at once;
  unsaved edits in Settings stay as they are and are not saved with it.
- A raised number makes the fans slower within about 2 minutes while the CPU is under it (see Learning), as far as the
  profile's `learnDownPct` allows. With learning off the fans do not follow the number; the card says so.

**Switching.** Which profile runs, highest first: the hard ceiling (below) > a fan you hold > a pinned profile >
an auto rule > the default. Auto: the first rule whose game runs (process name, no `.exe`, `*` matches any ending) or
whose GPU load stays at or over `gpuLoadPct` for 20 s; it stays `holdSec` after the game or load ends, then the default
returns. The built-in Game rule (Settings > Profiles > Games) lists `PathOfExile*`, `cs2`, `dota2`, `VALORANT-Win64-Shipping`, `FortniteClient-Win64-Shipping`, `r5apex*`, `eldenring`, `Cyberpunk2077`, `bg3*`, `GTA5`, `RDR2`, `witcher3`, `Overwatch`, `Diablo IV`, `helldivers2`, `HeroesOfTheStorm_x64`, `HeroesOfTheStorm` (Heroes of the Storm since v1.2.1) and switches on a GPU load of 85% too. Pin from the dashboard's Profile card (Auto, Quiet, Balanced, Cool, Game, your own), the tray menu (Profile >),
the hotkey Ctrl+Alt+F (the next profile, pinned; a balloon says which) or `FanCurveApp.exe --profile <name>`.
The card and `fan-auto.json` always say what runs and why ("auto: cs2.exe is running", "pinned", "default").

**Hard ceiling.** CPU at or over `hardCeilingC` (85 °C) or GPU at or over `gpuCeilingC` (87 °C) for 2 polls in a row,
or averaged over the last `avgSamples` polls (at least 2), the CPU temp lost for 2 polls after it was seen, or no temp
at all: every driven fan (and a held pump) runs at full speed (the laptop fan at `maxRpm`, every poll, also with no
temp readable at all), whatever the profile, a pin or learning says, until both temps are 5 °C under
(`ceilingReleaseC`) and neither average is still at or over its limit. While it holds, one poll with no reading for a
temp counts as that temp's last reading since the ceiling fired; a temp with no reading for 2 polls in a row, or not
read since the ceiling fired (a GPU never read), does not hold it, unless it was at or over its limit: that one holds the
ceiling until a real reading of it is 5 °C under, however long it is not read (v1.2.5). What fires it and what ends it:

| Fired by | Ends when |
|---|---|
| CPU at or over `hardCeilingC` (2 polls, or the average) | the CPU reads 5 °C under it; a CPU not read holds it |
| GPU at or over `gpuCeilingC` (2 polls, or the average) | the GPU reads 5 °C under it; a GPU not read holds it (`nvidia-smi` hung, failed or without a number, a GPU gone from LibreHardwareMonitor). With several GPUs each one that was over the limit counts on its own: a cooler one never answers for it, its own reading releases it also while another GPU is gone, and `nvidia-smi` answers only for NVIDIA GPUs and only when it names a temp for each |
| no CPU temp for 2 polls after it was seen | the CPU reads again |
| no temp at all | a temp reads again, and each one that was over its limit reads 5 °C under it |
| the ceiling check itself fails | the check works again, by the rules above |

A sensor that is gone for good is not silent: the Profile card, `fan-auto.json` and the log say it, e.g. "no GPU temp since
14:02:11, last read 92.0 C (limit 87 C): held until it reads under 82 C". Below the limit there is no ceiling, but the
last reading still counts and can hold a fan fast; the card and the fan's `note` in `fan-auto.json` then say "GPU not read
since 14:02:11, last 86.0 C" and that it goes on counting. Turning fan control off and on forgets that last reading; the
card says so in both cases. One raw reading over the limit (a 3 s spike)
does not fire it, and a poll with no reading for a temp neither counts as over nor resets its run (v1.2.4). On every
release, also after a sensor loss, each fan drops straight back to the speed it runs without the ceiling, then the
normal ramp-down. It is logged and shown in red.

**Learning (adjust on the fly).** Every `thermalLogEverySec` the fan task appends one row to `thermal-log.csv` beside
fan-curve.json (time, profile, ceiling, CPU and GPU temp, CPU power, GPU load, then per fan: percent or rpm, rpm read,
source temp, trim, then since v1.2.2 `cpuMHz` and `cpuMaxMHz`, the average effective and the fastest core clock: the
boost check); at `thermalLogMaxKB` it moves to `thermal-log.csv.1` (one old file kept), and a file with older columns
moves there once. From the same samples each
fan learns how many degrees 10% more speed buys at this load (load bins of CPU watts or GPU load) and how long its temp
takes to settle. Then, at most once per settle time, it trims its speed: +1 to +4% while its temp stays over the
profile's target, -1% while it stays 3 °C
or more under (quieter), never past the profile's `learnUpPct` / `learnDownPct` or the fan's min and max. The degrees per 10% are
only shown: they were read under different heat, so they never hold a fan back. Well over the target is another matter:
5 °C or more over the CPU or GPU target for about 20 s takes the fan up by 1 to 3% a second to its `maxPct` (`maxRpm` on
a laptop), past `learnUpPct` and the profile's offset; 3 °C or more over with the whole trim used does it by 1 to 4%
every 30 s. This extra itself is not saved. At the fan's
maximum it turns into trim, 1 to 4% per decision up to `learnUpPct`, so heat that comes back finds it. The rest stays
until the temp was under the target for 90 s, then goes 1 to 5% every 30 s; 1 to 2% where the last 5 minutes were over
the target for no more than a quarter of the time. A pinned fan and learning off have none of it. A negative
trim steps back toward 0 when the temp stays over the target (since v1.2.2, in proportion, not straight to 0): at any
poll, the mean error of the last 20 s 3 °C or more over the target puts it back to 0 at once; else a mean error of the
last 30 s over the target (more than 0 °C) steps it back by the part (°C over / 3) x (1 + the step backs already made
in this overshoot) of the trim, at least ceil(°C over) %, at most once per 30 s; a decision more than 1 °C over the
target does the same only while the 30 s window is not full yet. Each step back sets the fan's floor (the quietest
trim that held the target, per profile, `floors` in `fan-learn.json`), and the trim does not walk under it again; the
floor relaxes 1% after 30 min with every 30 s mean 2 °C or more under the target, and is cleared after 10 min with every
one 6 °C or more under it. Since v1.2.1 a short burst (an X3D CPU jumps 5 to 10 °C for a few seconds and falls back)
keeps those means under their bounds and no longer wipes the trim, so a trim builds up and stays. After a profile switch
the last 30 s are read again against the new profile's targets. Since v1.2.5 `fan-learn.json` also keeps the targets each
fan learned against (`targets`): when one of them changes, up or down, the fan's floor is dropped. After a raise the trim
walks down fast for up to 5 minutes: 2 to 5% once per 30 s while the last 30 s average more than 1 °C under the new
target, a trim over 0 by at least half; every guard above runs first (also while a temp is not read: its last reading
counts, and only the steps to a slower fan wait), and its first step back ends the fast walk. The
walk belongs to the profile whose target was raised: it stops while another profile runs and goes on when it is back.
The hard ceiling still beats every trim. Trims are kept per profile in `fan-learn.json`; a kept trim outside the
active profile's `learnUpPct` / `learnDownPct` (learned before you lowered one) is clamped to them when used and as soon
as the bound is lowered (logged `learn: trim ... -> ...: inside the profile limits`). Off: the dashboard's
"Adjust on the fly" box, the tray, `--learning off`, `"learning": false` in a profile or in the config; reset:
`--learning reset` or Settings > Profiles > Forget what it learned.

**Hold a fan.** Settings > Profiles > Hold a fan (or `--pin "<header>" <pct>`, `--pin-rpm <rpm>` on a laptop) holds it at
20 to 100% until you let it go, never under the fan's own `minPct` (a 20% pin on a fan with min 40% runs at 40%; a fan
is never stopped this way); only the hard ceiling overrides it.

Files beside fan-curve.json, all written by the fan task or the app, none needs editing: `fan-control.json` (the live
choices: pinned profile, held fans, learning on or off, a reset stamp), `fan-auto.json` (the report the app shows),
`fan-learn.json` (what was learned), `thermal-log.csv` (the log). The fan task reads a change to any of them or to
the profile keys of fan-curve.json within one poll, no restart.

## Build from source

Run these from the repo root (any drive):

1. Build: `node app\publish-app.mjs` (dotnet build + publish to `app\publish\FanCurveApp.exe`, needs the .NET 11 Desktop
   runtime that ships with the SDK). Close the app first.
2. Start Menu shortcut: `powershell -ExecutionPolicy Bypass -File app\install-shortcut.ps1` (add `-Desktop` for a desktop
   one too). Undo: same command with `-Remove`.
3. Run "Fan Curve" from the Start Menu. No admin prompt.

The fan task and the app also exist in Rust (`rust/`, 2.2.0, a preview: a pre-release of its own, tag `rust-v2.2.0`): the same settings and files, a
fraction of the memory. Build, shadow mode, switching and what it supports: `rust/README.md` in the repo.

## Driving it from Claude Code / scripts

Every command runs headless (no window) and exits 0 on success. `FanCurveApp.exe --help` and
`powershell -NoProfile -ExecutionPolicy Bypass -File fan-curve.ps1 -Help` list them all.

| Job | Command |
|---|---|
| show the config and the fan backend | `FanCurveApp.exe --show <fan-curve.json>` |
| check a config before using it | `FanCurveApp.exe --validate <fan-curve.json>` (exit 1 + one `invalid:` line per problem; plain JSON only: a comment or a trailing comma is invalid, as the script cannot read it) |
| change values | `FanCurveApp.exe --apply <fan-curve.json> $.minRpm=2600 curve=50:2600,70:4000,85:5000` |
| try a config without touching the fan | `FanCurveApp.exe --simulate <fan-curve.json> 60,70,80:72 [--ambient 32]` |
| list the profiles (as the fan task reads them) | `FanCurveApp.exe --profile list [--json]` or `fan-curve.ps1 -ListProfiles` |
| what runs now and why, holds, learning per fan | `FanCurveApp.exe --profile show` |
| pin a profile, the next one, or back to automatic | `FanCurveApp.exe --profile Quiet`, `--profile next`, `--profile auto` |
| add or change a profile (checked first), remove one | `FanCurveApp.exe --profile save Night "{\"cpuTargetC\":88,\"case\":{\"maxPct\":45}}"`, `--profile delete Night` |
| hold a fan header, let it go | `FanCurveApp.exe --pin "System Fan #1" 45`, `--unpin "System Fan #1"`, `--unpin all` |
| hold the laptop fan | `FanCurveApp.exe --pin-rpm 3500`, `--pin-rpm off` |
| learning on, off, forget it | `FanCurveApp.exe --learning on`, `--learning off`, `--learning reset` |
| a curve from nothing | `fan-curve.ps1 -Config <json> -Generate -DryRun` (prints it), then without `-DryRun` to write it |
| measure the cooling | `fan-curve.ps1 -Calibrate` (admin; stop the scheduled task first, else it exits 4; aborts with exit 3 and restores auto at `calibrateMaxC` or after `calibrateNullMax` reads in a row with no temp) |
| per-header status and config (desktop boards) | `FanCurveApp.exe --headers [--config <json>]` (the live `fan-status.json` and the config's `"headers"`, as JSON) |
| check the per-header config | `FanCurveApp.exe --headers validate [--config <json>]` (exit 1 + one `invalid:` line per problem; plain JSON only, and a bad or duplicate curve point is invalid) |
| try per-header control without hardware | `fan-curve.ps1 -Config <copy> -SimHeaders tests/fixtures/it8689e-idle-load.json` (mocked headers and temps; `tests/per-header.tests.ps1` runs the suite) |
| fan back to auto | `fan-curve.ps1 -RestoreAuto [-Config <json>]` or `FanCurveApp.exe --task restore-auto` (exit 4 while another fan-curve.ps1 holds the fan: the task, or a calibrate run); `--task stop` and the app's power button (off) do this after stopping the task |

Key schema (fan-curve.json; a missing key takes the default):

| Key | Type | Default | Meaning |
|---|---|---|---|
| `backend` | string | `auto` | `auto` (razer, then thinkpad, then lhm, then none), `razer`, `thinkpad` (Lenovo ThinkPads, the Rust version only), `lhm`, `none` (monitor-only) |
| `onExit` | string | `auto` | on exit: the backend's auto mode, or `fallback` (fallbackRpm); a ThinkPad's fan always goes back to its firmware |
| `mode` | string | `curve` | `curve`: rpm from the curve; `target`: closed loop on cpuTargetC / gpuTargetC, the curve as the floor |
| `cpuTargetC`, `gpuTargetC` | number | 75, 70 | target mode and -Generate: the temps to hold |
| `targetMarginC` | number | 3 | target mode: below target minus this the rpm steps down |
| `targetGainRpmPerC`, `targetMaxStepRpm`, `targetDownStepRpm` | number | 100, 400, 200 | target mode: rpm step up per C over target (capped), step down |
| `curve` | [[temp C, rpm], ...] | 6 points 50..86 C | temps rising, rpm never dropping, inside minRpm..maxRpm |
| `minRpm`, `maxRpm`, `fallbackRpm` | number | 2600, 5000, 4000 | fan limits (clamped to the backend: razer 2000..5000, lhm 500..10000); fallbackRpm after 3 failed polls in a row (a fan or read error), never slower than the fan runs or should run (v1.2.5), never in monitor only; it is held to the backend range only, not to minRpm..maxRpm |
| `intervalSec`, `avgSamples`, `hysteresisC`, `verifyEveryLoops` | number | 3, 4, 3, 5 | in that order: intervalSec 3 = seconds between two polls; avgSamples 4 = readings averaged into the value the curve reads; hysteresisC 3 = the hysteresis band in °C (see hysteresisHoldSec); verifyEveryLoops 5 = razer backend only: every 5th poll the script reads the fan back and writes the rpm again when it is not in manual mode at the set rpm (another tool took over; the log line carries `(re-assert)`, in the Rust version at most three times in 10 minutes). On lhm the check compares only the value the script itself set, so it cannot see an outside write (another fan tool such as GIGABYTE Control Center, GCC; HOW-TO-TUNE.md section 2): watch the rpm instead |
| `hysteresisHoldSec` (s) | number, 0..600 | 60 | the hysteresis band holds the last curve step at most this long, then the curve value at the temp is followed |
| `boostEnabled`, `riseC`, `boostMinTempC`, `boostRpm`, `boostHoldSec` | bool, number | true, 2, 65, 400, 15 | rise boost: a rise of riseC C held for 2 polls, only when the averaged temp is at least boostMinTempC (app: Boost from, 40..100); a boost under 20 s drops at once when it ends |
| `rampDownEnabled`, `rampDownStep`, `rampDownEverySec` | bool, number | true, 200, 15 | slow ramp-down |
| `ambientEnabled`, `ambientBaseC`, `ambientRpmPerC`, `ambientEverySec` | bool, number | true, 25, 100, 900 | room-temp floor: indoor estimate above ambientBaseC adds ambientRpmPerC per C (with the defaults the estimate is at most 24 C, so +0 rpm; roomTempC 28 with outdoor 30 C gives 28 C, +300 rpm) |
| `roomTempC` (C) | number, 10..40 | 24 | the temp your AC holds, the warmest the room gets: the estimate is never above it, and is this value with no fresh outdoor reading (no location, a failed fetch, ambient.json missing, of another place, over 2 h old or dated over 10 min ahead of the clock). The older `indoorSetpointC` is read when it is missing. Hot days raise the floor only when this is above `ambientBaseC`. A number written as a string (`"28"`) counts as that number, in the script and the app alike |
| `roomRiseC` (C) | number, 0..10 | 4 | how far an unheated room sits above a cold outdoor temp. The indoor estimate (v1.2.3, deterministic, from the Open-Meteo outdoor temp): indoor = clamp(min(outdoor + roomRiseC, roomTempC), 10, 40), rounded to 0.1 C; with the defaults outdoor 16 C gives 20 C, outdoor 24, 30 and 35 C give 24 C, stale or missing ambient.json gives 24 C |
| `roomTempFixed` | bool | false | true (or `"true"` trimmed, any case, or 1: the one on/off rule) = the estimate is `roomTempC` always, the outdoor temp not used: a set room value wins. The older `outdoorNudge` 0 does the same; `outdoorNudge` > 0 and `outdoorNudgeMaxC` (before 1.2.3: roomTempC moved x0.6 of the gap toward the outdoor temp, up to 6 C) are no longer read |
| `targetDownEverySec` (s) | number, 3..120 | 15 | target mode: at most one down step per this many seconds (rate limit) |
| `locationMode`, `location`, `manualLocation` | string, {name, latitude, longitude} | `auto`, none | where the outdoor temp is read |
| `calibrateMaxC`, `calibrateHoldSec` | number | 90, 60 | -Calibrate safety cap and hold per level |
| `calibrateNullMax` | number, 1.. | 3 | -Calibrate aborts and restores auto after this many temp reads in a row with no CPU and no GPU temp (sensor loss) |
| `cpuSource` | string | `lhm` | CPU temp source: `lhm` = LibreHardwareMonitor (needs the PawnIO driver); an older config may name another source, see Legacy below |
| `razerCli` | path | detected when missing | razer-ctl's razer-cli.exe (razer backend); the Rust version needs none and uses it only when its own way finds no device |
| `razerVia` | string | `auto` | the Rust version only: how a Razer laptop's fan is driven. `auto` = by the program itself, razer-cli only when that finds no device or gets no answer at the start; `direct`, `cli` = that way only. A model nobody tried yet is driven by neither until `backend` is `razer` |
| `pid` | string | none | USB product id of the Razer laptop (e.g. `0x028b`): set = razer-cli drives that device, none = razer-cli finds the device itself. The Rust version finds it either way |
| `perHeader` | true | none | `true` runs per-header control even with Razer keys (`razerCli`, `pid`) or a battery (a desktop on a UPS that Windows lists as a battery); never on the razer backend. Without it those machines keep the single curve and nothing writes `"headers"` or `hardware.json` |
| `lhmDll` | path | detected when missing | LibreHardwareMonitorLib.dll |
| `lhmMinPct` | number, 0..100 | 30 | lhm backend: the rpm is sent as a percent of maxRpm, never below this percent |
| `lhmControls` | [names] | every board fan header | lhm backend: only these fan control names are written (e.g. `["CPU Fan"]`), per-header control included (a header outside it shows mode off); pumps and GPU fans never |
| `headers` | [{match, role, enabled, source, curve, minPct, maxPct, hysteresisC, emaAlpha, stepDownPct}] | generated on the first lhm start | per-header control: each board fan header its own curve (percent by temp), temp source and limits; read again within one poll when the file changes (hot reload, no restart). Fields, defaults and the starting curves: HOW-TO-TUNE.md section 2a |
| `pumpRpmMin`, `fanRpmMax` | number (rpm) | 2500, 1800 | the pump rpm signature: a header at or above pumpRpmMin while every other spinning header is at or below fanRpmMax is a pump (never written) |

Files the script writes next to the config (never edit them): `hardware.json` (on start: the detected headers, their
rpm, role and why, every temp), `fan-status.json` (every poll: per header the name, role, rpm, percent set, mode,
source temp, smoothed temp, and since v1.1.1 `curvePct` (the curve at the source temp), `held` and `heldWhy` (why the
percent set is not `curvePct`: `smoothing`, `hysteresis`, `easing`, `stalled`, `no-temp`, or `""` on the curve); every
temp; since v1.1.1 `cpuPowerW`, the CPU package watts the CPU power card shows, `null` without a power sensor; since
v1.2.2 `cpuMHz` and `cpuMaxMHz`, the average effective and the fastest core clock, `null` without a clock reading). Editing from outside (an LLM or the owner): change `"headers"` in
fan-curve.json only, replace the whole file (write a new file, move it over), and check it with
`FanCurveApp.exe --headers validate`; the running script picks it up within one poll.

Ramp-down bound (curve mode): once temps are steady below, the fan reaches the curve value at that temp (or the
room-temp floor when that is higher) within hysteresisHoldSec + intervalSec + rampDownEverySec * (1 +
ceil((fan rpm - curve rpm) / rampDownStep)) seconds, at most hysteresisHoldSec + intervalSec + rampDownEverySec * (1 +
ceil((maxRpm - minRpm) / rampDownStep)) (defaults 60 + 3 + 15 * 13 = 258 s, about 4 minutes): the hysteresis band holds the
last step at most hysteresisHoldSec, then the fan eases down one rampDownStep per rampDownEverySec. While the fan is
not on the curve value the log line ends in a plain `why="..."` naming only the reasons that act now, every number from
the same poll (the rpm the fan runs at after it, the curve value at the temp, the step the hysteresis band holds and its
time left, rampDownStep and rampDownEverySec), the time being the fan's own path down: no drop below the held step
until the hold ends, then one step per interval from the next drop, rounded up to a poll. The hold is named only when
it makes that time longer than no hold, the ramp-down only when it makes it longer than a direct drop: at 4000 rpm with
the curve at 3000, the band holding 3200 for 40 s and -100 rpm every 15 s (next drop in 12 s), the ramp reaches 3200
long after the hold ends, so only the ramp-down is named (`slow ramp-down: easing down from 4000 rpm, -100 rpm every
15 s; 4000 -> 3000 rpm (the curve value) in about 147 s`); at 3300 rpm (next drop in 3 s) both act
(`hysteresis: the curve step stays at 3200 rpm (the curve at this temp is 3000) for up to 40 s more (temp within 3 C of
the last step); slow ramp-down: easing down from 3300 rpm, -100 rpm every 15 s; 3300 -> 3000 rpm (the curve value) in
about 57 s`). The same poll's numbers are also logged as `whyv="held= left= hfloor= settle= up= step= every= next= poll=
ramp= boost= hc="`. The app's caption under the chart ("Why the fan is not on the curve: ...") is computed by the app
from the chart's own two values, the actual fan rpm and the curve value at the live temp, with the `whyv` numbers;
with a fan-curve.ps1 older than 1.0.2 (no `whyv`) it reads the held step, the ramp clock and the room floor from the
line's `curve=`, `ramp=` and `floor=`, the hold left from its why text (else hysteresisHoldSec) and the step, interval
and poll from the config, and says "about" (other plain reasons, for example `+200 rpm: room is warm`,
`boost: temp rising fast, +400 rpm`), and the Curve chart draws the actual fan rpm as its own ring
marker next to the curve value at the live temp (rounded to 100 rpm and held in min..max fan, as the script reads the
curve), with that line under it. A dashed line in the ring's colour runs across the whole plot at the current fan rpm
(the final value of the last log line), so the gap between the curve dot at the live temp and the fan reads at a
glance; it is labelled by the fan marker's label, or "fan N rpm" at a free end of the line (else the free spot nearest
it) when the live temp is off the chart, and it breaks around every label and point number it would cross. No chart
label ever sits on a curve dot, a point number or the "now" label: when no free spot is left a label is left out (the
Fan card still shows the rpm), and "now N °C" slides along the top margin until it clears the point numbers.
Target mode (`mode` `target`): each poll error = max(cpu - cpuTargetC, gpu - gpuTargetC); the loop steps up only while
above target and rising (not while falling), holds its rpm inside the margin band (from target - targetMarginC up to
the target: hysteresis, so a temp held there by a faster fan keeps that fan, and the why line ends in `inside the
margin: hold`), steps down by targetDownStepRpm at most once per targetDownEverySec below target - margin, and is
clamped to curve..maxRpm every poll (anti-windup: the loop's rpm never runs past these limits, so it never builds up a
surplus that would take many steps to unwind); the log shows target, err, step and the reason. The ramp-down bound
above holds in target mode from the moment temps are steady below target - targetMarginC, with the smaller of
rampDownStep and targetDownStepRpm as the step and the larger of rampDownEverySec and targetDownEverySec as the
interval (defaults: 258 s).

### Legacy (optional): ThrottleStop / HWiNFO

An older `fan-curve.json` keeps working: `cpuSource` `throttlestop` (the default when `throttleStopIni` is set) reads the
ThrottleStop log first (`throttleStopStaleSec`, `throttleStopKeepDays`), then HWiNFO shared memory when `hwinfoEnabled` is
true (`hwinfoExe`, `hwinfoRestartHours`), then LibreHardwareMonitor. The window has no control for these keys and Save
never changes or removes them; Settings shows a CPU temp source picker only for such a config, to switch it to
LibreHardwareMonitor once the CPU temp driver is installed.

## Owner steps

1. The running fan task keeps the old script until it restarts: after updating, turn the task off and on in the app (or
   log off and on). Nothing changes on the live machine before that.
2. Exit behaviour changed: on Ctrl+C or end of the script the fan now goes back to auto mode (`onExit` default
   `"auto"`), where before it was set to the fallback rpm (4000). To keep the old behaviour add `"onExit": "fallback"` to
   your `fan-curve.json`. Turning the power button off in the app stops the task and then puts the fan back in auto (`-RestoreAuto`).
3. CPU temp driver: if CPU temp is missing, click Install CPU temp driver in Settings under the CPU source line (Update CPU temp
   driver when a newer release is out), accept the Windows admin (UAC) prompt, then turn the task off and on. The app
   downloads the official `PawnIO_setup.exe` from the latest GitHub release of namazso/PawnIO.Setup (https from github.com,
   into a fresh folder under `%TEMP%` that is deleted afterwards), refuses it unless its Authenticode signature is Valid
   and its signer is namazso (`CN=namazso.eu, O=namazso`), and runs it only after that click, never at start; the
   installer is not bundled (its redistribution licence is unverified; site https://pawnio.eu). The script logs
   `cpu driver: PawnIO installed|missing`. Undo: uninstall PawnIO from Windows Settings > Apps.
4. Board fans (LibreHardwareMonitor backend): the task must run elevated (install-task.ps1 does this). A pump under a
   generic name is caught by its rpm signature (v1.1.0); to be sure, give it `"role": "pump"` in `"headers"`.
5. First release: push a tag `v1.0.0`; the workflow makes the release the updater finds.
6. v1.0.1 (dashboard and Settings split, HOW-TO-TUNE.md in the zip): main pushes the signed tag `v1.0.1`; the running
   app offers it through Check for updates, then turn the task off and on once (step 1).
7. v1.0.2 (Update now updates in place in every layout): main pushes the signed tag `v1.0.2`. A v1.0.0 or v1.0.1 copy
   in `app\publish` (fan-curve.ps1 at the repo root) cannot reach it from its own button: that code treats this layout as
   a build from source and only opens the release page; no release can change code that already runs. A copy from the
   release zip (exe next to fan-curve.ps1) updates itself from 1.0.0 as before. Shortest path for `app\publish`, once:
   close the app, `git pull` in the repo (brings the new fan-curve.ps1 to the root), `node app/publish-app.mjs` (rebuilds
   `app\publish\FanCurveApp.exe` as 1.0.2), start the app, then turn the task off and on once (step 1). From 1.0.2 on,
   Update now swaps both places itself. The running RazerFanCurve task keeps the old fan-curve.ps1 until it is restarted:
   the app restarts a running task at its first start after the swap and logs it to `_update\swap.log`; when it cannot,
   the About update line tells you to turn the fan task off and on once.
8. v1.1.0 (per-header control, pump-safe, adaptive profile, Fans UI): set GIGABYTE Control Center Smart Fan to Default
   on every header, turn the task off and on once (the new fan-curve.ps1 detects the headers, writes `hardware.json` and
   adds `"headers"` to fan-curve.json), then check each header once as admin (the pump excluded) that a written percent
   moves its rpm; tune the curves from idle and gaming data (HOW-TO-TUNE.md section 2a).
9. v1.2.0 (profiles, auto switching, hard ceiling, learning, thermal log): replace the app and fan-curve.ps1, then turn
   the task off and on once (step 1); until then the old script runs and the Profile card says the fan task has not
   reported. No config change is needed (Balanced = your curves as before, auto switching to Game on, learning on,
   hard ceiling 85 °C CPU, 87 °C GPU). No new scheduled task and no new admin step; the fan task creates
   `fan-auto.json`, `fan-learn.json` and `thermal-log.csv` beside fan-curve.json, the app `fan-control.json`.
   To start without learning, untick "Adjust on the fly" on the dashboard; to keep a game from switching, edit the
   Games list in Settings > Profiles.
10. v1.2.1 (learning on a spiky CPU, Heroes of the Storm): replace the app and fan-curve.ps1, then turn the task off and
   on once (step 1). No config change. A Game auto rule you saved before keeps its own list: add `HeroesOfTheStorm_x64`
   and `HeroesOfTheStorm` to Settings > Profiles > Games if they are not there. A learned settle time over 300 s
   in `fan-learn.json` (1.2.0 kept 1751 s on the 7800X3D) is dropped on start and measured again; trims kept.
11. v1.2.2 (CPU clocks in the thermal log, a learner that settles): replace the app and fan-curve.ps1, then turn the task
   off and on once (step 1). No config change. The first row after it moves the old `thermal-log.csv` (no clock
   columns) to `thermal-log.csv.1` and starts a new one with `cpuMHz,cpuMaxMHz` at the end. Trims in `fan-learn.json`
   are kept; floors start empty and are learned.
12. v1.2.5 (CPU target on the dashboard, a learner that follows a changed target): replace the app and fan-curve.ps1, then
   turn the task off and on once (step 1). No config change. The floors in an older `fan-learn.json` are dropped once (it
   does not say which target they belong to) and learned again; trims are kept.

## Changelog

- 1.2.5: the CPU target is on the dashboard: "Keep CPU under [-] 75 °C [+]" on the Profile card, for the profile that
  runs, saved on its own (that one key of `fan-curve.json`), no restart. The CPU gauge shows it too. Settings > Tuning
  shows the Target mode numbers only while `"mode"` is `"target"`.
  Learner: a changed target drops the floor learned against the old one, and a raised one slows the fans within about
  2 minutes; 1.2.4 kept a 0% floor learned at 70 °C after a raise to 75, so the fans stayed at full speed for an hour or
  more. `fan-learn.json` keeps the targets learned against. The guards (3 °C over for 20 s, the 30 s step back, the
  hard ceiling) are unchanged.
  Processes: a program the app or fan-curve.ps1 starts ends with it, also after a crash or a forced end (a Windows job
  object per program). A `razer-cli` that hangs is ended after 10 s, an `nvidia-smi` after 5 s, and each is tried again after 5, 10,
  20, 40, at most 60 s (no GPU temp from `nvidia-smi` meanwhile); either used to stop the fan loop for good. A write that
  makes the fan faster does not wait for that: it is tried at every poll, 3 s at most. HWiNFO started by the script ends with it, and one that hangs or keeps ending waits
  2, 4, 8 ... at most 60 min. Exit waits for a running turn on, off or restart, so the fan is back in auto first. Three
  programs outlive the app on purpose: the update's swap script, the PawnIO installer (elevated) and the restart of the fan
  task. That last one ends by itself within 60 s and always starts the task again after stopping it, so an app ended by
  force in between no longer leaves the fans without their task: a start that Windows refuses is tried twice a second for
  as long as that program may run, a stop that takes effect late is waited for, and when Windows takes over 20 s to answer
  at all the task is left running. A task you turned off stays off. Update now waits until a
  turn on, off or restart is done; when that took over 60 s the update used to give up.
  Faults: a sensor or a helper that fails never leaves a fan slow. A temp that was over its limit and is not read any more
  holds the hard ceiling until it really reads under it again, and the app and the log say so; 1.2.4 let go after two
  empty readings. Below the limits a lost temp goes on counting with its last reading, for the curve and
  for learning: a fan that had learned to run slower speeds up again when a temp that still reads goes over its target,
  and is never slower than with the lost temp read at that last value; only learning to run slower waits. The Profile
  card and `fan-auto.json` name the lost temp, since when and its last value, and the card says that turning fan control
  off and on ends it. With two GPUs the cooler one no longer answers for a lost hotter one (nor its line in `nvidia-smi`),
  and a GPU that really cooled down releases the ceiling also while another one is gone. A temp source stays with its
  sensor: a board sensor that is lost no longer turns into the next one on the board. Each fan header is written on its
  own: one that refuses its write no longer keeps the others from full speed or sends them all to the board default. A
  write at the ceiling that hangs is tried again at the next poll, also when another tool had taken the fan, and the
  restore on exit is sent at once with `onExit` `fallback` too. A raised target slows the fans only in its own profile, not in the one you switch to.
  Memory: no background GC thread, a young collection after each refresh, nothing drawn while hidden, and a compacting
  collection plus a trimmed working set 5 s after hiding and every 10 minutes while hidden (measured on both versions: private 166 -> 119 MB
  after 500 refreshes with the window open, 164 -> 110 MB hidden, in RAM 240 -> 32 MB hidden; CPU time with the window
  open is about the same).
- 1.2.4: the hard ceiling ignores one-poll spikes and drops back on release. A temp at or over its limit fires it only
  when it holds for 2 polls in a row (6 s at 3 s polls) or its average over the last avgSamples polls (at least 2)
  reaches the limit; 1.2.3 fired on one raw reading (a laptop CPU 67 -> 91 -> 68 C ran the fan at 5000 rpm). A poll
  with no reading for a temp neither counts as over nor resets its run (90, none, 90 fires on the second 90). While the ceiling holds, one poll with no reading for a
  temp counts as its last reading since the ceiling fired, so one lost poll during a real overheat keeps full speed
  (1.2.3 logged a release there and kept the fan up only through its slow ramp-down); a temp with no reading for 2 polls in a row, or not read since the ceiling fired, does not
  hold it (a GPU lost for good or never read keeps the ceiling on only while its average still has a reading at or over the limit). Sensor loss and the release line (both temps ceilingReleaseC under) are unchanged, but while a temp's average is still at
  or over its limit the ceiling holds, so it can release a poll or two later than 1.2.3 (at most avgSamples - 1 polls).
  On every release, also after a sensor-loss ceiling (1.2.3 held 5000 rpm there and ramped down), each fan drops straight back to the
  rpm or percent it runs without the ceiling (the laptop: the curve, not a ramp-down of 200 rpm per 15 s, its rampDownStep, from 5000 for
  about 3.5 min; per header: the curve, not easing 2% a poll from 100%), then the normal ramp-down. No config change:
  replace the app and fan-curve.ps1, then turn the task off and on once.
- 1.2.3: the indoor (room) temp is derived from the outdoor temp. 1.2.2 used a fixed roomTempC (default 26 C) nudged
  toward the outdoor temp by 0.6 of the gap, at most 6 C either way (with the defaults 20 to 32 C; 16 C outside gave
  20 C); 1.2.3 makes it outdoor + roomRiseC (new, 4 C), capped at roomTempC, now the AC temp (default 24 C, was 26 C).
  The estimate (the Room-temp floor, the thermal health check's "CPU hotter over the room", the Room (est.) card) is
  indoor = clamp(min(outdoor + roomRiseC, roomTempC), 10, 40): cold outside, an unheated room sits roomRiseC above the
  outdoor temp (16 C gives 20 C); hot outside, the AC holds roomTempC (30 and 35 C give 24 C). No fresh outdoor temp
  (no location, a failed fetch, ambient.json missing, of another place, over 2 h old or dated over 10 min ahead of the
  clock) = roomTempC; roomTempFixed true (new; or the older outdoorNudge 0) = roomTempC always; outdoorNudge > 0 and
  outdoorNudgeMaxC are no longer read. Hot days no longer raise the fan floor unless roomTempC is raised: the estimate
  never goes above roomTempC, so with roomTempC at or under ambientBaseC (the defaults 24 and 25) the floor adds +0 at
  every outdoor temp, where the 1.2.2 defaults added up to +700 rpm (32 C with 36 C outside); set roomTempC above
  ambientBaseC (40 for a room with no AC) for the floor to rise in hot weather. At the same outdoor temp the estimate
  differs from the 1.2.2 defaults (roomTempC 26, outdoorNudge 0.6, outdoorNudgeMaxC 6) by up to 10 C: 16 C outside
  gives 20 C both; 20 C: 24 C, was 22.4 C; 10 C: 14 C, was 20 C; 6 C and below: 10 C, was 20 C; 30 C: 24 C, was 28.4 C;
  35 C: 24 C, was 31.4 C; 36 C and up: 24 C, was 32 C.
  The thermal bins of fan-health.json keep the room values they were built at: 1.2.2 was not released, but a
  fan-health.json left by a 1.2.2 test build is best deleted once after the update (the baselines build again in 24 h)
  so no bin reads the new room against the old one. The log's ambient= note and start line state how the value was
  reached; the app reads the same keys the same way (ReactiveStore.IndoorParams and IndoorEstimate, the twin of
  Get-IndoorParams and Get-IndoorEstimate; a number written as a string, "28", counts as 28 in both) and uses
  ambient.json only when the script does (the location set, at most 2 h old, at most 10 min ahead);
  `--room-estimate` prints its value; tests/room.tests.ps1 checks the script, its log and the app.

- 1.2.2: CPU clocks are logged, and the learner settles instead of saw-toothing. Clocks: every thermal-log.csv row ends
  with `cpuMHz` (LibreHardwareMonitor `Cores (Average Effective)`, else the mean of the `Core #n (Effective)` clocks,
  else `Cores (Average)`, else the mean of the `Core #n` clocks; `CPU Core #n`, `P-Core #n` and `E-Core #n` count as
  `Core #n`) and `cpuMaxMHz` (the fastest `Core #n` in the sample), read from the CPU the poll already updated
  (no extra process), empty without a clock reading (desktop and laptop alike); fan-status.json and fan-auto.json carry
  them too and the CPU power card's tooltip shows them. The columns are appended at the end, so a reader that takes the
  1.2.1 columns by position still works, and a kept file with the old column line is moved to `thermal-log.csv.1`
  once, so one file never mixes two layouts. Learner: 1.2.1 put a negative trim straight back to 0 whenever the 30 s
  mean went over the target (more than 0 °C; the decision path at more than 1 °C), so under a varying load it walked
  down 1% at a time and jumped back (live log 08:32 to 08:36 at a 75 °C target), while the last 20% of radiator fan buys
  0 to 1 °C. Chosen: a step back in proportion to how far and how long it is over (the part (°C over / 3) x (1 + earlier
  steps in this overshoot) of the trim, at least ceil(°C over) %, once per 30 s), a floor per profile and fan at the
  trim each step back leaves (the trim does not walk under it again; it relaxes 1% per 30 min with every 30 s mean 2 °C
  or more under the target and clears after 10 min 6 °C or more under it), and the fast guard kept: a 20 s mean 3 °C or
  more over (and at least the last 3 samples, two polls) puts the trim back to 0 at once. Both windows are set in seconds,
  never in polls, so at every `intervalSec` (1 to 30 s) a temp held 3 °C or more over is back to 0 within 20 s at 1 to
  10 s polls (18 s at 3 s) and after two polls at 10 to 30 s (24 s at 12 s, 30 s at 15 s):
  never later than max(24 s, 2 polls). The decision path no longer
  steps a negative trim back once the 30 s window is full: in the 1.2.1 `spike` case (GPU 85 °C for two 15 s polls
  after a cool one) a decision over those two polls alone reset the trim to 0. Proof without hardware, deterministic
  (seeded, simulated clock, no LLM): tests/learner.sim.tests.ps1 loads the script's own Step-Learn and drives it against
  a thermal model of the 7800X3D radiator and the Blade 17 fan, and runs the same scenarios on 1.2.1 (git 088baf2) for
  the comparison. 4 h at 3 s polls, 3 seeds each: 45 to 82 W, resets to 0 0 / 0 / 0 (1.2.1: 4 / 5 / 5), trim travel
  0.3 / 0.7 / 1.3 %/h (1.2.1: 44 / 51 / 35), any step back in hours 2 to 4 at most 1 an hour; 70 to 90 W, resets 1 / 1
  / 1 (1.2.1: 19 / 27 / 27), none after the first hour (1.2.1: 5.3 to 6.7 an hour); laptop 15 to 55 W, resets 0 / 0
  (1.2.1: 8 / 5). Time at or over the 85 °C ceiling in hours 2 to 4, summed over the seeds, not above 1.2.1 (45 to 82 W
  423 s against 477 s, 70 to 90 W 1857 s against 1887 s, laptop 0 s both); on each seed within 2 polls of 1.2.1
  (192 s against 186 s on one, less on the others) and the peak within 0.5 °C. Why that one seed shows 6 s more: both
  versions run the identical load and X3D spike schedule (one seeded random drawn in the same order whatever the fan
  does), the die temp alone (without the spike) never reaches 85 °C on either (0 s both), and every poll over 85 °C is a
  spike poll; 8 polls differ, spikes landing within 0.7 °C of 85 °C, 5 over only on 1.2.2 and 3 only on 1.2.1, while the
  mean die temp of 1.2.2 is lower (71.72 against 71.77 °C). The test asserts exactly that per seed (die alone not more,
  mean die not higher, any extra polls only spike polls, at most 2 net), stated in its header. The sim also checks steady loads at 70, 75, 77 and 79 °C (no step
  back, the trim only goes down), a 3, 5 or 8 °C overshoot from in band, 3 °C under and 10 °C under at every
  `intervalSec` from 1 to 30 s (trim back to 0 or more within 20 s at 1 to 10 s polls, two polls at 10 to 30 s; 270
  cases), X3D spikes, the laptop rpm path, a sensor dropout, a restart
  mid-trim (trim and floor kept), corrupt, missing and 1.2.1 learn files, and a profile switch. smart.tests.ps1: the
  1.2.1 reset cases now expect the 20 s guard (`over target for 20 s`), `meandecision` the proportional step (2 °C over
  a -8% trim: +6%), new `stepback`, `clocks` and `lap-clocks`; per-header.tests.ps1 gives its script slice a no-op
  logger (Read-LearnFile now logs a missing fan-learn.json). Game list unchanged.

- 1.2.2 (health warnings): the fan task warns about slow cooling problems, deterministic, no LLM (HOW-TO-TUNE.md
  section 2c). Four checks against baselines it builds from your own readings over the first days (`fan-health.json`):
  `fan-wear` (a fan 10% slower at the same setting; laptop: rpm read back against rpm set, skipped when razer-cli reads
  none; the Rust version reads it itself), `thermal` (the CPU 5 °C hotter over the room at the same power and fan setting, per profile), `pump` (the pump 10% slower) and
  `learn-pinned` (a learner trim at the profile's limit). A warning comes after its 30 min average has stayed over the
  threshold for 4 h, goes after 1 h under half of it, never during the hard ceiling, a profile switch, a stall or a
  sensor dropout; one log line each way; `"health"` in fan-status.json and fan-auto.json lists the raised ones (an empty
  array when all is well). Keys under `"health"` in fan-curve.json (`enabled`, `persistHours`, `clearHours`,
  `baselineHours`, `baselineMinutes`, `fanDropPct`, `pumpDropPct`, `thermalRiseC`, `baselineDays`). Proof without
  hardware: tests/health.tests.ps1 drives the script's own health check against a seeded model of the 7800X3D PC and the
  Blade 17 (6 healthy days with noise, X3D spikes, load changes, restarts, dropouts, profile switches and ceiling hits:
  nothing raised, peak deviation 0.7% and 1.7 °C; a gradual 20% fan loss, a gradual and a sudden +8 °C, a 20% pump drop
  and a pinned trim: raised after the stated delay and cleared on recovery), plus one whole-script run. Gate fixes
  (same release): a raised `learn-pinned` clears 1 h after learning goes off (fan-curve.json, the app, or the active or
  pinned profile) or the stored trim is 2% under the limit, measured or not (it stayed raised forever with learning
  off); a `fan-wear`, `pump` or `thermal` warning no longer measured for 24 h of running (header off, on board control,
  monitor-only, dry-run or waiting, or removed; a stall or a missing reading keeps it) clears, logged
  `cleared: no longer measured`; the thermal check reads the CPU temp over the indoor estimate
  of the Room-temp floor (a hotter room is not a weaker cooler; without an estimate it compares as before and logs that
  once) and bins by profile, 20 W and the fan setting (the learner's trim in 20% steps, or the held speed), not the raw
  fan speed, which follows the temp and hid a sudden +8 °C for 12 h; a warning raised while the app was closed now
  toasts once at start; `fan-health.json`, `fan-health.json.bad` and `fan-health-toasted.json` are in .gitignore. CPU
  clock names: `tests/probe-lhm-clocks.ps1` (read-only, loads LHM like the fan task, CPU only) printed this PC's real
  7800X3D names (`Cores (Average)`, `Cores (Average Effective)`, `Core #1` to `#8` and their `(Effective)`; values
  need admin, the probe ran without it), kept as `tests/fixtures/lhm-clocks-7800x3d.json`; Get-CpuClock reads each of
  them, and the laptop names (`P-Core #n`, `E-Core #n`, `Core #n`, `Cores (Average Effective)`) from
  `tests/fixtures/lhm-clocks-12800h.json`.
- 1.2.1: the learner converges on a spiky CPU. 1.2.0 put a negative trim back to 0 whenever the temp rose 3 °C
  within 20 s; a Ryzen X3D's Tctl does that on every short load burst (75 -> 57 °C within 20 s), so in 4 h of
  Heroes of the Storm every 1% step was wiped and every trim stayed 0. Chosen: the instant reset now reads the mean
  error of the last 30 s window (`learnSustainSec`), checked at any poll, not only at a decision: when that mean is
  over the target, a negative trim goes back to 0 at once. A short burst (a few seconds of +5 to +10 °C, then back)
  keeps the 30 s mean under the target, so it does not reset. A sustained mean over the target, with dips under it or
  not, resets a negative trim to 0 within about 30 s (30 s plus one poll at most; measured 12 to 24 s in the replays
  below), so a learned trim never holds the fans down long while the temp stays over the target (safety first). The
  mean and not the lowest error of the window (the first 1.2.1 build): a temp hovering over the target with one short
  dip per 30 s (80, 80, 80, 72 °C repeating, Game target 75 °C) never had every sample over it, so the trim stayed
  down; the mean resets it 24 s after the hover starts (12 s and 3 s polls). The hard ceiling still wins over any trim:
  CPU at 85 °C (GPU 87 °C) puts every driven fan at full speed at once. The trim steps themselves stay averaged over
  the settle time (20 to 120 s); a decision whose mean is more than 1 C over the target puts a negative trim straight back to 0
  instead of +1 to +4% at a time, and the next one raises it over 0. The any-poll mean check runs before the decision,
  so it is the one that resets in practice; the decision path is a second guard that resets first only when its own
  mean is more than 1 C over the target while the 30 s window is not full yet (the first 30 s after a start). The test followed the
  code here, the code was kept: smart.tests.ps1 `meanover` now expects the 30 s mean reset (it expected the decision
  path reset, which the mean check pre-empts), and a new `meandecision` case covers the decision path. After a profile
  switch (Quiet -> Game) or a target edit, the last 30 s are read again against the new targets, so the reset is not
  up to 30 s late (`profswitch`, `lap-profswitch`). A steady window found more than 300 s after a fan step no longer
  counts as a settle time (the owner's PC had learned 1751 s). The burst boost and the slow ramp-down are unchanged.
  Replay of the owner's 4 h thermal log (its Game rows, 917 polls): trim-back-to-0 events per fan 69 (1.2.0) -> 6 at
  12 s steps and 5 at 3 s steps; final Game trims -5% / -5% (the Game limit); both fans at -5% in 817 of 917 rows at
  12 s (798 at 3 s; 1.2.0: 0). The first 300 Game rows followed by 82 °C held: both -5% trims back to 0 12 s after the
  first 82 °C poll, at 12 s and at 3 s steps. The laptop fan shares the learner and gets the same rule on purpose: the
  same log on the laptop path, resets 91 (1.2.0) -> 6, final trim -5%, -100 rpm in 778 of 917 rows (1.2.0: 4); its
  82 °C overshoot resets the trim 12 s after it starts, then raises it to +4%. Heroes of the Storm
  (`HeroesOfTheStorm_x64`, `HeroesOfTheStorm`) added to the built-in Game rule; smart.tests.ps1 `gamelist` checks that
  app\Profiles.cs DefaultGameProcesses and fan-curve.ps1 Get-DefaultAutoRules list the same games.
- 1.2.0: profiles (Quiet, Balanced, Cool, Game, your own), auto switching, the hard ceiling, fan holds, learning, the
  thermal log.
- 1.1.0 and older: see the Owner steps above.

## License

MIT, see `LICENSE` in the repo root.
