# Auto Fan Curve in Rust

The fan task, the tray and the window as two small programs. No .NET, no browser engine, no graphics driver.
They read and write the same files as 1.x (`fan-curve.json`, `fan-control.json`, `fan-status.json`, `fan-auto.json`,
`fan-learn.json`, `fan-health.json`, `hardware.json`, the logs), so settings and everything learned carry over, and you
can go back at any time. Since 2.0.6 `fan-auto.json` has one key more, `now`: `cpu`, `gpu`, `avg` (what the curve goes
by), `rpm` and `why` (the reason why the fan is not on the curve, or "") of the last poll. The window of a laptop shows it.

**A preview.** The normal releases still hold `fan-curve.ps1` and the WPF app; this one is a pre-release of its own
(tag `rust-v2.1.3`), and 1.x does not offer it as an update; 2.x looks for the newest of all releases, pre-releases too. The part that talks to real hardware (`src/board.rs`) has
driven the fans of one real PC only (Gigabyte, ITE IT8689E, Ryzen 7 7800X3D, RTX 5070): start with the shadow mode below.

| Program | Replaces | What runs |
|---|---|---|
| `fan-curve.exe` | `fan-curve.ps1` | a small watcher and the control loop it guards |
| `FanCurveApp.exe` | the WPF app | the tray; the window is a second process that exists only while it is open |

## What is supported

- Fan headers: boards with an ITE Super I/O chip (most Gigabyte boards, some ASRock, MSI and Biostar), Razer laptops
  through `razer-cli`, Lenovo ThinkPads through their embedded controller (below). On the few models with two fans the first one follows the curve, the other stays with the firmware. Models whose fan works another way (L13 Yoga, X13 Yoga, L380, L390, L480, 11e Gen 5, E330, L440, L540, X1 Tablet Gen 2, X9 Gen 1) are recognised and left to the firmware. Boards with a Nuvoton,
  Fintek or another embedded controller chip are not supported yet: stay on 1.x there.
- Temps: AMD Ryzen and Intel Core CPUs, the board's sensors, NVIDIA and AMD GPUs. Intel GPUs are not read.
- `throttlestop`, `hwinfo` and `lhm` as `cpuSource` work as in 1.x; `lhm` means the CPU's own sensor.

It needs the PawnIO driver (the same as 1.x) and its modules in the folder `pawnio` next to `fan-curve.exe`:
`LpcIO.bin`, `AMDFamily17.bin` (AMD) or `IntelMSR.bin` (Intel), `IsaBridgeEc.bin` (some Gigabyte boards), `LpcACPIEC.bin`
(ThinkPads, from PawnIO.Modules 0.2.12). The release zip holds them; all but the last are the ones 1.x runs. For a build of your own take them from that zip or from the
[PawnIO.Modules releases](https://github.com/namazso/PawnIO.Modules/releases) (LGPL 2.1); they are not in this repo.

### ThinkPads

`"backend": "auto"` finds the fan when the PC says it is a Lenovo ThinkPad and its embedded controller answers as one;
`"thinkpad"` asks for it by name. No other PC is touched. Driven on one real ThinkPad (X1 Carbon Gen 11) and on simulated ones.

- The fan takes steps, not an rpm: 1 (slowest) to 7 (fastest). How fast a step turns differs per model, so `minRpm` to
  `maxRpm` is a scale here: `minRpm` is step 1, `maxRpm` is step 7, a speed in between is rounded up to the next step. The
  window and the log show the speed the fan reports, never the one asked for (`level=` in the log is the step).
- With the real speeds in the config the scale is a real one: `"thinkpadRpm": [3300, 3850, 4660, 4970, 5370, 5870, 7600]`
  (an X1 Carbon Gen 11; steps 1 to 7, each at least 100 rpm over the one before) with `minRpm` 3300 and `maxRpm` 7600. The
  slowest step that reaches the speed asked for is set, to the nearest 100 rpm (5400 gets the 5370 step). Read them off the window, one step at a time. `minRpm`, `maxRpm`
  and the curve go up to 8000 on a ThinkPad, to 5000 on a Razer laptop.
- The fan goes back to the ThinkPad's own firmware on a stop, a crash or a hang, before a sleep, a sign-out and a shutdown,
  and also at the hard ceiling and when no temperature can be read: the firmware has sensors of its own, and on some models
  it runs the fan faster than step 7. The hand-back is read back and tried again; the log says WARNING when it does not take.
- `onExit` `fallback` does not count on a ThinkPad, and `-Once` hands the fan back as well: a step holds for good when
  nobody watches it.
- Step 0 (fan off) and the mode without a speed limit are never set, and no other register is written.
- When the firmware or another fan program takes the fan back, or does not let it be set, 5 times in 10 minutes, the fan is left to it until fan
  control is turned off and on. Run one fan program only.
- With `"backend": "none"` the speed and the CPU temp are shown and nothing is set. While the fan task is off the window
  reads both itself; that takes admin rights, without them it says so.

## Build

Rust with the `x86_64-pc-windows-gnu` toolchain; no Visual Studio and no MinGW.

```
cd rust\tools\dlltool
cargo build --release
$env:PATH = "$PWD\target\release;$env:PATH"
cd ..\..
cargo build --release
```

The first step makes a small stand-in for `dlltool.exe`: the one in the Rust toolchain needs an assembler it does not
bring. With MinGW on PATH, skip it. The programs are in `rust\target\release`.

## Try it beside 1.x: shadow mode

Unpack the release zip into a new folder `rust` inside the install folder of 1.x. Then, in an admin
PowerShell in the install folder:

```
.\rust\fan-curve.exe -Config "$PWD\fan-curve.json" -Shadow
```

It reads, decides and logs, and never writes a fan. Its files go to a folder `shadow` next to the config, so the running
fan task is not disturbed. Compare `shadow\fan-curve.log` with `fan-curve.log`: the header names, the temps and the
speeds must be the same. It uses what was learned and learns nothing itself. An empty file `shadow\fan-curve.stop` ends it.

## Switch, and back

1. Turn the fan task off in the app, then exit the app from its tray menu.
2. In an admin PowerShell in the install folder:

   ```
   $a = New-ScheduledTaskAction -Execute "$PWD\rust\fan-curve.exe" -Argument "-Config `"$PWD\fan-curve.json`""
   Set-ScheduledTask -TaskName RazerFanCurve -Action $a
   ```

3. Start `rust\FanCurveApp.exe`, turn the fan task on, and turn Start with Windows (Settings, General) off and on once,
   so the entry names this copy.

Back to 1.x: turn off, exit, run `install-task.ps1` in an admin PowerShell, start the old app.

## Safety

`src/fanwrite.rs` is the only module that can write a fan. It writes board fan headers only: never a GPU fan, never a
pump (unless you set `pumpFixedPct`, and then never under 60%), and only the names in `lhmControls` when that list is set.
On a ThinkPad it writes one fan register only, with a step from 1 to 7 or the value that gives the fan back to the firmware.

| What goes wrong | What happens |
|---|---|
| the control loop crashes or is ended | the watcher hands the fans back to the board within about a second and starts the loop again after 5, 10, 20 s, at most 5 min |
| the control loop hangs | after 10 s without a sign of life it is ended, then as above. The hand-back is a short program of its own with a time limit and reads no sensor, so a driver that hangs does not hold it up. `-Calibrate` is guarded the same way |
| the watcher is ended | what it started (the loop, or a `-Calibrate`) notices within a second, hands the fans back and ends; when it is stuck in a driver call it is ended after 10 s more and a short program hands them back |
| the control loop cannot be started | the fans are with the board; tried again after the growing pause |
| both are ended at once | the next start, or `fan-curve.exe -RestoreAuto`, hands the headers back from `fan-defaults.json`, where the board's own settings were kept before the first write (the record belongs to one start of Windows, whatever the clock does). Until then they hold the last speed. A Razer fan is on that record too, so it goes back to auto, or is driven on, also when `razer-cli` cannot read its state |
| no CPU temp for two polls, no temp at all, or the hard ceiling | every driven fan at 100% |
| a sensor that caused the ceiling is not read any more (its helper hangs, fails or prints nothing) | 100% stays until a real reading is under the release line, however long that takes, also when the loop breaks or Save restarts the task (within 15 min); `fan-auto.json` (`ceiling.why`) and the log say since when it is not read and what it read last |
| one of several GPUs is not read any more | every GPU counts by itself: a lost one with its last value, and a ceiling ends when each GPU that caused it has really read under the line. `nvidia-smi` answers for a lost NVIDIA card only when it names all of them with a temp |
| a source (`board`, `gpu.<name>`) loses its sensor | a name means the best sensor that ever read, as in 1.x: `board` is System, else the first one of the board; one that reads late takes over when it does. Lost, its last value counts, and beside it another one that reads, when that is hotter; a cooler one never stands in for it. The same for the core temp of a GPU, the CPU package temp and the GPU load of the profile rules |
| any other temp, the GPU load or a fan's rpm is not read any more | its last reading goes on counting: no fan is slower than with the reading there. The learner still steps back when a temp that reads is over its target; only what would make a fan slower waits |
| a reading is gone and still counts | the app, `fan-auto.json` (`lost`), the note of the fan and `--profile show` name it: which one, since when, its last value. Turning fan control off and on ends it |
| `razer-cli` hangs while the fan has to get faster (ceiling, fallback, a rising curve) | tried again at every poll, also in the growing pause: at most 3 s each, never two at once |
| the state of the fan cannot be read, or another tool has taken the fan | the write goes out all the same, again at every poll until one gets through |
| three failed writes in a row to one header | that header back to the board, tried again at every poll; the others go on (per header and on the single curve) |
| the board does not take a header back | that header at 100% |
| another tool or a sleep takes a header | noticed at the next check, written again |
| the firmware of a ThinkPad takes its fan back | noticed at the next poll, set again; at the 5th time in 10 minutes it keeps it |
| a ThinkPad goes to sleep, signs out or shuts down, or the program is asked to close | the fan goes back to the firmware before Windows goes on, also while the control loop is busy; after a sleep it is driven again |
| the embedded controller of a ThinkPad is busy or holds an answer for Windows | every wait ends after about 50 ms, a few tries, then again at the next poll; one that stood there before we asked is not taken, and one that comes in place of ours is not believed. After three failed polls the fan goes back to the firmware as soon as the chip lets it |
| the embedded controller gives no answer to a read (on a real one nearly always to the first after a rest) | asked again at once, in the same poll; the first answer after that is thrown away, as it could be an old one. Every value is read twice, as an answer Windows asked for can come in that moment |
| it answers no read at all | the hand-back is written all the same, for 3 s; the record stays, as nobody can tell that it worked |
| the embedded controller answers late, or a program was ended in the middle of a read and its answer stands there | a late answer of our own is fetched and thrown away; one that nobody has fetched for 2 s as well (Windows fetches its own within milliseconds) |

## Every program it starts

- `razer-cli`, `nvidia-smi` and HWiNFO run in a Windows job object: they end with the fan task, also after a crash. One
  that hangs is ended at its limit and tried again after a growing pause.
- **The one exception: the restart of the fan task** (Save in Settings, `--task restart`). A copy of `FanCurveApp.exe`
  without a window stops and starts the task, outside the window's job on purpose: when the window or the tray is ended by
  force between the two, the task still comes back. It ends by itself, normally in a few seconds. For 60 s from the stop on
  it starts a task that is not running, also when the stop hangs or lands late; refused all that time, it puts the fans back
  on auto and tries once more (at most 2.5 min in all). A second restart, and Turn off, wait
  for the first one.
- The window is ended with the tray. A window that stops answering is ended by the tray after 10 to 15 s.
- Exit finishes a running turn on or off first. The PawnIO installer is the one program that may outlive the app.

## As a Paceline plugin

Copy `FanCurveApp.exe` next to `PacelineApp.exe`, and `paceline/auto-fan-curve.json` into Paceline's `plugins` folder.
Paceline then starts `FanCurveApp.exe --plugin`: every 5 s it publishes temps, fan speeds, the profile, warnings and who
sets the fan, and it ends when Paceline ends. It changes nothing; the fan task runs with or without it. Paceline's own
Fans plugin publishes the same signals from the same files: turn it off in Paceline > Plugins to have one sender. The
settings are found through the Start with Windows entry, or name them with `"args": ["--plugin", "--config", "<path>"]`.

## Differences from 1.x

- The app checks for updates (at opening and on a click) and opens the release page; it does not install them (the
  release holds the WPF app).
- A header the board does not take back is run at 100%. 1.x only logs it.
- A lost reading never slows a fan and never ends the ceiling it caused, until fan control is turned off and on; a write for a faster fan does not wait for the
  pause after a hung `razer-cli`; the restart of the fan task outlives its window (all three: see Safety).
- Setting the PC's clock (summer time, a correction, another time zone) changes no wait a fan depends on. In 1.x a clock set back
  by an hour stops the learner and the automatic profile switch for that hour; the hard ceiling works in both.
- The fast walk down after a raised target belongs to one fan and one profile: a profile switch ends it, and the profile
  you come back to goes on at the normal pace of the learner. A profile whose target nobody changed keeps its floor.
- A header that does not take three writes goes back to the board alone; 1.x gives every header back.
- A run that does not set the fan (`"backend": "none"`, `-DryRun`, `-Shadow`, a fan or header left to the board or the
  firmware) learns nothing and leaves `fan-learn.json` as it is; the status says why.
- `--save` also takes the switches (`boostEnabled=false`), `--tail` says `stopped=true` after a normal exit, and
  `--render --section <name>` refuses a name it does not know.
- In the window the mouse wheel scrolls and never changes a number box; arrow and page keys step it. Settings is a
  full page instead of a side panel.
- The test options of the WPF app (`--toast-test`, `--process-test`, `--target-test`, `--update-ui` and the like) are gone;
  the tests below replace them.

## Tests

None of them opens hardware, needs admin or shows a window.

```
cd rust; cargo test --release --lib                                    # rules, files, every page clicked and typed into
py -3 tests\rust_compare.py --exe rust\target\release\fan-curve.exe    # every decision against fan-curve.ps1
py -3 tests\rust_faults.py --exe rust\target\release\fan-curve.exe     # each part ended or hung at a bad moment
py -3 tests\rust_app.py --exe rust\target\release\FanCurveApp.exe      # tray, window and plugin on a hidden desktop
```

`rust_compare.py` shows a case as INTENDED when a reading is lost in it (see above; `--strict` counts it as well);
`--script <fan-curve.ps1>` compares with another script. The tests hold every program they start by its handle: nothing they
did not start is ended or counted. `rust_compare.py --day <thermal-log.csv>` replays a recorded day as well (about an hour: the script is slow).

## Licences

This code is MIT, but for two files that come from LibreHardwareMonitor and stay under MPL 2.0, as their first lines say:
`src/board.rs` (how the chips are read and set) and `src/boards.tsv` (board header names, made by
`tools/board-table.py`). All crates are MIT, Apache 2.0, Zlib, BSD, BSL 1.0, Unlicense or
Unicode 3.0. The release zip has all texts in its folder `licences`, also the LGPL 2.1 of the PawnIO modules with the link
to their source; `tools/licences.py` collects the ones of the crates.
