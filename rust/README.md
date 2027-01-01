# Auto Fan Curve in Rust

The fan task, the tray and the window as two small programs. No .NET, no browser engine, no graphics driver.
They read and write the same files as 1.x (`fan-curve.json`, `fan-control.json`, `fan-status.json`, `fan-auto.json`,
`fan-learn.json`, `fan-health.json`, `hardware.json`, the logs), so settings and everything learned carry over, and you
can go back at any time. Since 2.0.6 `fan-auto.json` has one key more, `now`: `cpu`, `gpu`, `avg` (what the curve goes
by), `rpm` and `why` (what the fan does and why while it is not on the curve, or "") of the last poll, and since 2.3.0 `curve`
(the speed the curve asks for, with the profile's and the learned part). The window of a laptop shows it. On a
Razer laptop `measured` stands beside it: false = through `razer-cli`, or on a laptop that
does not tell its real speed: `rpm` is the speed set there and nobody read it.

**A preview.** The normal releases still hold `fan-curve.ps1` and the WPF app; this one is a pre-release of its own
(tag `rust-v2.5.5`), and 1.x does not offer it as an update; 2.x looks for the newest of all releases, pre-releases too. The part that talks to real hardware (`src/board.rs`) has
driven the fans of one real PC only (Gigabyte, ITE IT8689E, Ryzen 7 7800X3D, RTX 5070): start with the shadow mode below.

| Program | Replaces | What runs |
|---|---|---|
| `fan-curve.exe` | `fan-curve.ps1` | a small watcher and the control loop it guards |
| `FanCurveApp.exe` | the WPF app | the tray; the window is a second process that exists only while it is open |

## What is supported

| Hardware | The fans | What the fans need besides this program |
|---|---|---|
| Boards with an ITE Super I/O chip (most Gigabyte boards, some ASRock, MSI and Biostar) | every fan header by its own curve | the PawnIO driver |
| Razer laptops: Blade 14 (2023), Blade 15 (2022), Blade 16 (2023, 2024, 2025), Blade 17 (2022) | both fans by one curve ([below](#razer-laptops)) | nothing |
| Other Razer laptops | the speed is shown; driven only after you turn on "Let this app drive the fans" ([below](#other-razer-laptops)) | nothing |
| Lenovo ThinkPads | the first fan, in 7 steps ([below](#thinkpads)) | the PawnIO driver |
| Boards with a Nuvoton, Fintek or another embedded controller chip | not supported yet: stay on 1.x there | |
| Laptops of other makers (Asus, Dell, HP, MSI, Acer, other Lenovos) | not supported: temperatures are shown, nothing is written | |

- Why nothing is written on other laptops: each maker has its own hidden way to the fan, and it differs from model to model.
  A wrong byte there can stop a fan or change the charging of the battery. So a laptop comes on the list only when its way is
  known, and until then its own firmware keeps the fan. Of the Razer models on it the Blade 17 (2022) is the one this app is
  tried on; the others are the ones razer-cli drives by the same commands.
- Temps: AMD Ryzen and Intel Core CPUs, the board's sensors, NVIDIA and AMD GPUs. Intel GPUs are not read.
- `throttlestop`, `hwinfo` and `lhm` as `cpuSource` work as in 1.x; `lhm` means the CPU's own sensor.

For the CPU temperature, board fan headers and ThinkPads it needs the PawnIO driver (the same as 1.x; the app installs it on a click) and its modules in the folder `pawnio` next to `fan-curve.exe`:
`LpcIO.bin`, `AMDFamily17.bin` (AMD) or `IntelMSR.bin` (Intel), `IsaBridgeEc.bin` (some Gigabyte boards), `LpcACPIEC.bin`
(ThinkPads, from PawnIO.Modules 0.2.12). The release zip holds them; all but the last are the ones 1.x runs. For a build of your own take them from that zip or from the
[PawnIO.Modules releases](https://github.com/namazso/PawnIO.Modules/releases) (LGPL 2.1); they are not in this repo.

### Razer laptops

The program talks to the fan device of the laptop itself. No `razer-cli`, no Razer Synapse and no driver is needed; Synapse may
be installed.

A laptop can have a limit of its own below the speed that is set. The Blade 17 (2022) takes 5000 rpm and says so, but in its
Balanced power mode its fans stop at 3700 rpm, with razer-cli too. They also need up to a minute for a big change. The window
and the log show the speed the fans really have.

- It drives the fans by itself when Windows says that the PC is a Razer laptop (maker Razer, SKU RZ09...), the model is one of
  those in the table, and the device answers every question for both fans.
- Another Razer laptop is left alone until you say otherwise ([below](#other-razer-laptops)). A Razer mouse or keyboard is never
  asked or written.
- The speed is 2000 to 5000 rpm, the same for both fans. The window, the log (`fan=`), `fan-auto.json` and Paceline have the
  speed the fan really has (the faster of the two), and the warning about a fan that gets slower works on it.
- The power mode of the laptop (balanced, performance, silent ...) stays as it is: it is read and written back unchanged, as
  the device takes it together with the fan mode. Nothing else is written.
- When another program (Synapse) puts the fan back to automatic it is set again at the next check, every time; the log says so
  three times in 10 minutes at most.
- `fan-curve.exe -RazerInfo` shows the device, its modes, the speeds set and real and how long each answer takes. It writes
  nothing and may run beside the fan task.
- A model in the table that says no to a question (its real speed, for example) is not driven by itself; it is asked again now
  and then.
- On the models in the table, and with `"backend": "razer"` on the others, `razer-cli` is still used where the own way finds no device or gets no answer at the start, when there is a `razer-cli.exe`
  (`razerCli` in the config, beside the program, on PATH). A run keeps the way it began with. `"razerVia"` in the config forces
  one: `"direct"`, `"cli"`, or `"auto"` (the default). An old config with `razerCli` and `pid` needs no change. Through
  `razer-cli` no real speed is read; the window then says "Set, not read".

#### Other Razer laptops

The window says that the model is new to this app, and has the switch "Let this app drive the fans" beside that. It is off until
you turn it on, and the same switch takes it back. It writes `"backend": "razer"` (or `"auto"`) into `fan-curve.json` and starts
fan control again. Nobody has tried these models, so look at the temperatures now and then at first.

- The laptop must answer two questions for both fans: who runs the fan, and which speed is set. When it does not know one of
  them the fans cannot be driven, and the window says so without the switch.
- Some older models do not know the question for the real speed (`fan-curve.exe -RazerInfo` says "not told"). They can be driven all
  the same. After every write the program reads back who runs the fan and the speed that is set; when they differ from what it
  wrote, the write has failed, and after a few of them the laptop gets its fans back.
- On such a laptop the window says "Set, not read", and no speed is called real anywhere. The warning about a fan that gets
  slower needs a real speed, so there is none. The learned curve goes by the temperatures.
- An answer that is late, lost or broken is not a "does not know": the program asks again.
- The fans go back to the laptop in the same cases as on the models in the table.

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
- On the few models with two fans the first one follows the curve, the other stays with the firmware. Models whose fan works
  another way (L13 Yoga, X13 Yoga, L380, L390, L480, 11e Gen 5, E330, L440, L540, X1 Tablet Gen 2, X9 Gen 1) are recognised and
  left to the firmware.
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

## First install, without 1.x

Unzip the whole release into a folder of its own that stays where it is, start `FanCurveApp.exe` and turn fan control on. The
first time Windows asks for admin rights once: the app makes the fan task `RazerFanCurve` for the programs in this folder, with the
settings of `install-task.ps1` (it starts when you sign in, with admin rights, on battery too). A `fan-curve.json` is made when
there is none. For the CPU temperature install the sensor driver in the app; the reading comes by itself within a minute, also
while fan control runs. On a desktop turn fan control off and on once after that, so the board's fan headers are found.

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
On a Razer laptop it writes two commands only: who runs the fan (with the power mode the laptop is in) and a speed from 2000
to 5000 rpm.

| What goes wrong | What happens |
|---|---|
| the control loop crashes or is ended | the watcher hands the fans back to the board within about a second and starts the loop again after 5, 10, 20 s, at most 5 min |
| the control loop hangs | after 10 s without a sign of life it is ended, then as above. The hand-back is a short program of its own with a time limit and reads no sensor, so a driver that hangs does not hold it up. `-Calibrate` is guarded the same way |
| the watcher is ended | what it started (the loop, or a `-Calibrate`) notices within a second, hands the fans back and ends; when it is stuck in a driver call it is ended after 10 s more and a short program hands them back |
| the control loop cannot be started | the fans are with the board; tried again after the growing pause |
| both are ended at once | the next start, or `fan-curve.exe -RestoreAuto`, hands the headers back from `fan-defaults.json`, where the board's own settings were kept before the first write (the record belongs to one start of Windows, whatever the clock does). Until then they hold the last speed. A Razer fan is on that record too, so it goes back to auto, or is driven on, also when its state cannot be read; it is handed back by whichever way works, the program's own or `razer-cli`, whoever drove it |
| no CPU temp for two polls, no temp at all, or the hard ceiling | every driven fan at 100% |
| a sensor that caused the ceiling is not read any more (its helper hangs, fails or prints nothing) | 100% stays until a real reading is under the release line, however long that takes, also when the loop breaks or Save restarts the task (within 15 min); `fan-auto.json` (`ceiling.why`) and the log say since when it is not read and what it read last |
| one of several GPUs is not read any more | every GPU counts by itself: a lost one with its last value, and a ceiling ends when each GPU that caused it has really read under the line. `nvidia-smi` answers for a lost NVIDIA card only when it names all of them with a temp |
| a source (`board`, `gpu.<name>`) loses its sensor | a name means the best sensor that ever read, as in 1.x: `board` is System, else the first one of the board; one that reads late takes over when it does. Lost, its last value counts, and beside it another one that reads, when that is hotter; a cooler one never stands in for it. The same for the core temp of a GPU, the CPU package temp and the GPU load of the profile rules |
| any other temp, the GPU load or a fan's rpm is not read any more | its last reading goes on counting: no fan is slower than with the reading there. The learner still steps back when a temp that reads is over its target; only what would make a fan slower waits |
| a reading is gone and still counts | the app, `fan-auto.json` (`lost`), the note of the fan and `--profile show` name it: which one, since when, its last value. Turning fan control off and on ends it |
| `razer-cli` hangs while the fan has to get faster (ceiling, fallback, a rising curve) | tried again at every poll, also in the growing pause: at most 3 s each, never two at once |
| the fan device of a Razer laptop does not answer or its driver hangs | a call is given up after 0.6 s and cancelled; it has a thread of its own, so the loop goes on. While it still hangs no second one is made and `razer-cli` is not started either; when it hung at the start, the way is chosen once it has come back. A hand-back waits up to 8 s for it. When it has come back by then and the hand-back fails, `razer-cli` has its turn; when it has not, nothing can reach the fan: it stays on record and is handed back at the next try. Then a pause of 5, 10, 20 s, at most 60 s, but none for a faster fan |
| it is gone (a sleep, a driver that starts again) | looked for again by itself, after 10 s at the latest |
| it is busy, or its answer is for another program that asked at the same time | asked again at once, a few times within 0.25 s |
| a Razer laptop does not take its fan back | 5000 rpm, as a board header gets 100%; it stays on record and is tried again |
| a Razer laptop answers but takes no speed | after 3 tries its own automatic gets the fan back; a speed is tried again every 30 s |
| the laptop or another program has the fan of a Razer laptop | the window, the tray, the log and `fan-auto.json` (`now.has`: `laptop`, `other`, `open` = not known) say so; no speed is called set, a real speed that is read stays shown |
| `fan-curve.exe` runs without the fan task when fan control is turned on | it is asked to stop, hands the fans back and ends, then the task starts. Nothing is ended by force; a copy in another folder is left alone, and the app says which one it is |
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

## Updates

Settings, About has it all. **Update now** stands beside "Version x is out": one press and one question of Windows, then it
downloads, checks and installs, and the window opens again by itself in the new version. **Update by itself** (off until you
turn it on) looks once a day and installs without a question or a window, while fan control is on. **Go back to x** puts the version
before this one in place again. The same from a console: `FanCurveApp.exe --update check|now|back` and `--update auto on|off`.

By itself it waits for a good moment: not in the first 15 minutes after a start or a wake-up, then 5 minutes in a row with CPU
and GPU at least 10 °C under their targets, the graphics card mostly idle, the CPU at 50% or less on average, no game with a profile
rule, no full screen program in front. It also waits while something is recorded or you are in a call, as far as it can see that: a
program uses the microphone or the camera, or a recorder (OBS, Streamlabs, XSplit, Bandicam, Camtasia) is open. One that listens all the time
holds it up for as long as it runs; Update now does not wait for any of this.
By hand it waits only while a temperature that is read is at its hard limit, 10 minutes at most. A temperature that cannot be read is no heat
and holds up neither.

What happens, step by step (`src/update`):

1. The list of releases is read from `api.github.com/repos/ikuyarihS/auto-fan-curve`, over https. Only a higher version counts, with
   the tag `rust-v<version>` and the one file `auto-fan-curve-rust-<version>.zip`. The address of the file is built in the program,
   not taken from the answer.
2. The zip must have the size and the SHA-256 that GitHub gives for it. Each file in it must be one a release may bring:
   the two programs, texts, PawnIO modules; never a setting, another program or a path out of the folder. Both programs must carry
   the version of the tag, and both must run here (`-Version`). Two files of one name are refused. Until now the installed copy was not
   touched. By itself it does not fetch a release that was refused here again, unless its file on GitHub changes.
   One that could not be started, as with a virus scanner that holds it, is not refused: it is tried again the next day.
3. The files that will be replaced are copied to `update\<old version>`, with their SHA-256. `update\journal.json` says what is under
   way, and a task `RazerFanCurve-update` looks after it, once a minute and after each sign-in.
4. The fan task stops and hands the fans back to the board. The files are replaced, each in one step: there is never half a file. The
   fan task starts.
5. The new engine must drive the same fans as the old one within 30 s. Then it is watched for 3 more whole control rounds and 10 s at
   least, at its own "Check every": one that hangs, ends or lets go of a fan has failed. That takes 10 s as a rule, and 90 s with a check
   every 30 s; the fans are driven meanwhile. Time the PC sleeps does not count. Then the window's program follows, the journal is closed and
   the task of step 3 is deleted.

If anything goes wrong from step 4 on, the old files are put back, checked by their SHA-256, the old engine starts, and the card says why. After a power cut
or a crash the task of step 3 does the same. A version that failed is not installed by itself again; one that was only cut off gets one
more try. A file that another program holds (a virus scanner) is not the fault of the version: it is tried again the next day. When the old
files cannot be put back for that reason, the task of step 3 goes on trying, once a minute, and a broken engine is not started meanwhile: the
board has the fans, and the card says so.

- `fan-curve.json`, `fan-control.json`, `fan-learn.json` and the other files of your settings are never written, moved or read by an update.
- An ordinary program cannot steer it. The updater runs with admin rights, takes one word (`now`, `auto`, `back` or `recover`) and
  no address, path or file, ignores every environment variable of ours, and trusts only certificates the PC itself trusts,
  not those of one user. The folder `update` can be written by admins only; one that somebody else made is moved aside.
- That is as good as the folder of the programs. In `Program Files` only admins can write. In a folder every user can write to, another program can
  replace the two programs with or without an update.
- The programs are not signed, so the question of Windows says "Unknown publisher".
- The two programs need a drive with NTFS for it. While the fan task is off the new engine is not tried, only `-Version`, and
  the card says that.
- Known limit: when somebody deletes the task `RazerFanCurve-update` by hand and the power then goes in the middle of the exchange, nothing looks
  at the open journal until the next press of a button. The engine that is there starts at sign-in.
- 2.3.1 and older cannot update themselves: put 2.4.0 in by hand once (exit the app, turn the fan task off, unpack the zip over the old files).
- 2.4.0 and 2.5.0 cannot update themselves on a PC with the same name as its user: put 2.5.1 in by hand once, in the same way.

## Every program it starts

- `razer-cli`, `nvidia-smi` and HWiNFO run in a Windows job object: they end with the fan task, also after a crash. One
  that hangs is ended at its limit and tried again after a growing pause.
- **The one exception: the restart of the fan task** (Save in Settings, `--task restart`). A copy of `FanCurveApp.exe`
  without a window stops and starts the task, outside the window's job on purpose: when the window or the tray is ended by
  force between the two, the task still comes back. It ends by itself, normally in a few seconds. For 60 s from the stop on
  it starts a task that is not running, also when the stop hangs or lands late; refused all that time, it puts the fans back
  on auto and tries once more (at most 2.5 min in all). A second restart, and Turn off, wait
  for the first one.
- **The update** (`FanCurveApp.exe --updater`, no window) runs outside the job of the program that started it, as it stops both on
  its way. It ends by itself: after 25 min at most, 3 min once the exchange began. What it left open the task of the update puts right.
- The window is ended with the tray. A window that stops answering is ended by the tray after 10 to 15 s.
- Exit finishes a running turn on or off first. The PawnIO installer is the one program that may outlive the app.

## As a Paceline plugin

Copy `FanCurveApp.exe` next to `PacelineApp.exe`, and `paceline/auto-fan-curve.json` into Paceline's `plugins` folder.
Paceline then starts `FanCurveApp.exe --plugin`: every 5 s it publishes temps, fan speeds, the profile, warnings and who
sets the fan, and it ends when Paceline ends. It changes nothing; the fan task runs with or without it. Paceline's own
Fans plugin publishes the same signals from the same files: turn it off in Paceline > Plugins to have one sender. The
settings are found through the Start with Windows entry, or name them with `"args": ["--plugin", "--config", "<path>"]`.

## The Overview and its themes

The window opens on the Overview: one live picture of the readings, what they mean in a few words, and the controls of every
day (limit, profile, learning). **All details** has every number and chart, **Settings** the rest. Press a fan or a temperature
in the picture for its own details.

| Theme | What it shows |
|---|---|
| Push (the first one) | heat pushes from the left, each fan pushes back from the right; where they meet is the temperature |
| Streams | the same as fine lines, with the last 8 minutes below; the limit line can be dragged |
| Slabs | the same as large calm shapes, with the last 8 minutes below; the limit line can be dragged |
| Heat against air | the last 8 minutes as a hill, the first fan's air presses on it from above |
| Orbit | the harder a fan works, the closer it runs to the heat; where on its path it is means nothing. A fan without a speed reading, or one that does not turn, stands still where it is, in grey when nothing is read, and the others swing beside it; many fans get numbers with a list of the names beside |
| Threads | the last 8 minutes in rows, each fan is a wave |

- **Theme**, at the top right or in Settings, General, shows a small live picture of each. A press changes it at once; the choice
  is kept in `fan-look.json` beside the settings.
- Everything that moves is a reading: fans turn and air runs by their rpm (slowed down), heat moves with the CPU's watts. No
  reading, no movement, and it says so; a speed that was only set, not read, is no reading: that fan stands still in grey.
  Amber is only what lies over a limit (Heat against air has its own warm colours).
- Every reading has the colour of how it stands: blue is cool or easy, white normal, orange high, red too much, grey not read.
  CPU power and the clock of the top core are measured against the highest this CPU was seen to reach, kept in `fan-peak.json`
  beside the settings. The table is in `rust/src/app/tone.rs`.
- The headline speaks for the part that is furthest over its own limit, the CPU or the GPU. The GPU has a limit when the
  profile sets one (`gpuTargetC`); without one it is never called too hot.
- The last 8 minutes come from `thermal-log.csv` and from what the window read itself; a time nobody read stays empty.
- It moves in 30 even steps a second or a little more, each as long as the same number of the screen's own pictures, and none
  while nothing turns. What moves goes by the time, not by the number of pictures. That takes 8 to 19% of one processor core
  in a window of 2560 x 1440, by theme: Push and Orbit the least, Streams the most. Only the parts of
  the window that changed and that you can see are drawn: what another window surely covers is left out. That is a window with
  the title bar of Windows, or a borderless one whose own pixels are painted whole; one that may be see-through, lets clicks
  through or is drawn by the graphics card alone does not count. And nothing at all is drawn
  while the window is minimised, covered, on another desktop, behind the lock screen or while the screen is off. With
  animations turned off in Windows nothing moves and no page fades.
- One more theme is one more painter in `src/app/looks.rs` and one line in `THEMES` (`src/app/scene.rs`).

## The curve of a laptop

- The chart in All details is the curve that runs: the one of the running profile (`profiles.<name>.laptop.curve`), or the
  base curve (`curve`) when that profile has none. A point you move changes that one; Settings, Fan curve has both.
- A dashed line shows what really runs when that is another speed: what was learned (`learned -700 rpm`) and the shift, offset
  or limits of the profile. "curve ... rpm" in the chart is the fan task's own number, the one in the sentence below it.
- The chart stands at the average of the last `avgSamples` readings, as the fan follows that; the cards show the newest one.

### Short spikes

A single core can jump by 15 °C or more for a reading or two while the PC does nothing more than before. On a laptop with its one
fan such a spike is left out. Fans on the headers of a board follow every reading and learn as in 2.2.0, whatever `spikeC` says.

- In the average: a reading more than `spikeC` (4 °C) over those of the last 30 s raises the fan at once, as any reading. When it
  is gone after a reading or two, and two in a row are back where it was before and not over the target, it no longer counts, and
  the fan goes straight back. While the load or the temperature is over what is usual (the middle of the last 4 minutes) every
  reading counts: a peak in heat that lasts is no spike. That is 2 minutes after a rise; an idle moment of less than 2 minutes
  before a spike changes nothing. "Back" means within 1 °C of the hottest reading before.
  Only real readings count for this. From a lost reading until 3 real ones after it nothing is a spike, and the fan is never
  slower than it would be with `spikeC` 0.
- In what was learned: a trim that makes the fan quieter gives back only a part for it (4% for a mean of 3.3 °C over the target),
  and no floor is set, so the trim is back within minutes. All of it goes back at once when the heat lasts: a third reading in a
  row over the target, a load over the usual one, or a mean over the target (3 °C in 30 s, any in a minute, or more
  than half of 30 s) that does not come from one hot stretch of less than 24 s alone (at most 10% of the squared excess lies outside
  of it). One reading just over the target between two spikes is not one of the row; two are, and so is every row of 24 s or more.
- Heat that lasts at a higher load, and heat that rises without dips, has its fan as early as in 2.2.0; where every second reading
  is a peak it can be a reading later. At unchanged watts, or where none are read, heat that keeps dipping under the target
  looks like spikes at first: its fan can be later than in 2.2.0, mostly some seconds, in the worst case measured 2 to 3 minutes. A spike that comes again within 90 s, at least half as high,
  counts like every other reading, at every "Check every". Under the target a peak that is gone again
  is left out there, also when the temperature is 2 or 3 °C higher than before; that is the point of it.
- The hard ceiling (`hardCeilingC`, `gpuCeilingC`) sees every reading. It knows nothing of spikes.
- `"spikeC"` in `fan-curve.json` (Settings, Advanced: "Short spike from") is the one number for it; 0 turns both parts off.

### A new install on a Razer laptop

It starts with `avgSamples` 10, `rampDownEverySec` 6 and `boostEnabled` false, calmer than on other PCs. The numbers stand in one
place, `first_config` in `src/engine/mod.rs`. A `fan-curve.json` that exists is never changed.

## Differences from 1.x

- A short spike does not keep a laptop's fan fast for minutes (see [Short spikes](#short-spikes)), and a floor of 0% from an older version is
  learned again once. The headers of a board are as before.
- The app updates itself, also without being asked, and can go back one version (see [Updates](#updates)). 1.x installs on a click only.
- A header the board does not take back is run at 100%. 1.x only logs it.
- A lost reading never slows a fan and never ends the ceiling it caused, until fan control is turned off and on; a write for a faster fan does not wait for the
  pause after a hung `razer-cli`; the restart of the fan task outlives its window (all three: see Safety).
- A Razer laptop needs no `razer-cli`, and its real fan speed is shown (see [Razer laptops](#razer-laptops)).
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
py -3 tests\rust_spike.py --exe rust\target\release\fan-curve.exe      # short spikes and heat that lasts, against 2.2.0
py -3 tests\rust_hot.py --exe rust\target\release\fan-curve.exe        # over the target the fans go up, then down calmly
py -3 tests\rust_update.py --dir rust\target\release --newer <2.4.1> <2.4.2>   # updates, refusals, bad versions, power cuts
```

`rust_update.py` has a server on this PC in the place of GitHub. The two folders after `--newer` hold the same two programs, built from a copy of
the tree with a higher version in `Cargo.toml` and `Cargo.lock`. The program knows that server only while it has no admin rights.
`rust_compare.py` shows a case as INTENDED when a reading is lost in it (see above; `--strict` counts it as well);
`--script <fan-curve.ps1>` compares with another script. The tests hold every program they start by its handle: nothing they
did not start is ended or counted. `rust_compare.py --day <thermal-log.csv>` replays a recorded day as well (about an hour: the script is slow).

## Licences

What the reports to a Razer laptop's fan device mean was learned from [razer-ctl](https://github.com/tdakhran/razer-ctl) (MIT,
Copyright (c) 2024 Tarek Dakhran) and its [fork by blauzim](https://github.com/blauzim/razer-ctl), and measured on a Blade 17
(2022); the code here is our own.

This code is MIT, but for two files that come from LibreHardwareMonitor and stay under MPL 2.0, as their first lines say:
`src/board.rs` (how the chips are read and set) and `src/boards.tsv` (board header names, made by
`tools/board-table.py`). All crates are MIT, Apache 2.0, Zlib, BSD, BSL 1.0, Unlicense or
Unicode 3.0. The release zip has all texts in its folder `licences`, also the LGPL 2.1 of the PawnIO modules with the link
to their source; `tools/licences.py` collects the ones of the crates.
