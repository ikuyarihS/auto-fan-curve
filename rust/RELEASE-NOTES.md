**Preview.** The fan task, the tray and the window of Auto Fan Curve rewritten in Rust. It reads and writes the same files as 1.x, so your settings and everything it learned carry over, and you can go back at any time.

- Two programs of 2.1 and 7.7 MB; no .NET, no browser engine, no graphics driver. About 10 MB of private memory for all three processes with the window closed.
- If the control loop crashes or hangs, a watcher hands the fans back to the board and starts it again. Helper programs end with it.

**New in 2.5.5: other Razer laptops, and a first install that works by itself.**

- A Razer laptop nobody tried yet has a switch in the window now: "Let this app drive the fans". It is off until you turn it on, and the same switch takes it back. No file to edit.
- Some older Razer laptops do not tell the speed their fans really have. They can be driven now too. The app checks after every change that the laptop took the speed, and the window says "Set, not read".
- When such a laptop does not take a speed, it gets its fans back. When a laptop cannot be driven at all, the window says so and promises nothing.
- When the laptop or another program has the fan, every place says so: the window, the tray, the log and the report. A speed the fan did not take is never called set. This counts for every Razer laptop.
- Turning fan control on takes over from a fan program that was started without the fan task: that one gives the fans back and ends, then the task starts. When that is not possible, the app says what is in the way and what to do.
- CPU temperature: after you install the sensor driver the reading comes by itself within a minute. On a desktop turn fan control off and on once more, so its fan headers are found.
- First install: unzip, start FanCurveApp.exe, turn fan control on. The app makes the fan task itself; Windows asks for admin rights once. If Windows cannot ask, its own reason is shown. Before, this needed a script that was not in the download.
- `fan-curve.exe -RazerInfo` says in plain words whether the fans can be driven.

**New in 2.5.4: every reading says how it stands, also when it is fine.** In 2.5.3 what is fine was plain white. Now there are four steps: blue is cool or easy, white is the normal middle, orange is high, red is too much; grey is not known.

- Temperatures: blue from 10 °C under your limit, white to 5 under, orange from there, red from 3 over. "Calm" or "Cooling down" has the colour of the number it speaks of.
- CPU power: measured against the highest your CPU was seen to reach. Blue under 60% of it, orange from 80%. Until an hour with some work in it was seen, 150 W counts as the highest (60 W on a laptop). It is kept in `fan-peak.json` beside the settings.
- Top core: blue near its highest clock or with hardly any load, orange when it is clearly slower while the CPU is at your limit: heat holds it back. Without a power sensor the clock takes no orange.
- Room: blue under 25 °C, orange from 30, red from 35. Fans: blue under 50%, orange from 90%, red when one should turn and stands. Pump: blue while it holds its speed, orange when it became slower, red when it stands.
- Names, labels, sentences, limits and settings stay plain.

**New in 2.5.3: readings are coloured by how they stand.** Only a number with its unit and a word that is the value (such as "Calm", "Too hot" or "warm") take a colour; names and labels stay plain. White is fine, orange is high (a temperature near or over your limit, a warm room, a fan at 90% or more), red is too much (3 °C or more over your limit or at the safety temperature, a fan that this app drives and that does not start, a pump that stands or is slower than it was), grey is not known. CPU power and clock stay white: high is not bad in itself.

**Fixed in 2.5.2: a window opened from the tray no longer says "Fan control off" while the fan task runs.** It asked Windows only 3 seconds after opening and showed "off" until then, and the switch could not be pressed. Now it asks as it opens, and "not known yet" is never shown as off.

**Fixed in 2.5.1: a PC with the same name as its user can update itself.** "Update now" ended there with "nothing was changed: Windows did not take the task that looks after an update", because Windows took the name of the user for the PC. 2.4.0 and 2.5.0 on such a PC cannot fetch this version: put it in by hand once. Exit the app, turn the fan task off, unpack the zip over the old files and start the app. Any other PC with 2.4.0 or newer updates itself as before.

**New in 2.5.0: the window opens on a live picture.** Heat pushes from the left, each fan pushes back, and where they meet is the temperature. Beside it stand the controls of every day: "Keep CPU under", the profile and learning. Press a fan or a temperature for its details. Every number and chart of before is under "All details", one press away.

**New in 2.5.0: six themes.** Push, Streams, Slabs, Heat against air, Orbit and Threads. Press "Theme" at the top right: each has a small live preview, and one press changes it. Your choice is kept.

**New in 2.5.0: what moves is a real reading.** Fans turn by their rpm and heat moves with the watts of the CPU. A fan that nobody reads stands still in grey, and the window says so. If you turned off "Animation effects" in Windows, nothing moves.

**New in 2.5.0: it stays light.** Only the parts of the picture that change and that you can see are drawn. It rests while the window is minimised, covered by other windows, behind the lock screen or while the screen is off.

**New in 2.5.0: it moves smoothly.** At least 30 even steps a second, as fast on a 60 Hz screen as on a 240 Hz one, in every theme. Numbers and words stand still while the picture moves.

**Fixed in 2.5.0:** with a version newer than the latest release, "Check for updates" now says so, instead of "Up to date" with an older number.

**New in 2.4.0: it updates itself.** Settings, About has "Update now": one press and one question of Windows, then it downloads, checks and installs, and the window opens again in the new version. No page, no zip. If the new version does not drive your fans within 30 seconds, or stops doing so in the first rounds, the old one is put back and started by itself, also after a power cut in the middle, and the card says so. Your settings and what it learned are not touched.

**New in 2.4.0:** "Update by itself" in the same place, off until you turn it on. It looks once a day and installs without a question, but only while the PC is cool and calm: not in a game, not with a full screen program in front, not while the CPU works hard, not in a call or a recording as far as it can see one, not right after a start or a wake-up.

**New in 2.4.0:** "Go back to x" puts the version before this one in place again.

**Coming from 2.3.1 or older:** put this version in by hand one last time. Exit the app, turn the fan task off, unpack the zip over the old files and start the app.

**Fixed in 2.3.1: over the target the fans go up.** With the CPU 11 °C over its target the fans could stay at 70% "for the least noise": a table of past temperatures, read while the PC had more or less to do, said that more fan does not help. That rule is gone, and a table learned before does no harm; nothing has to be reset. 5 °C or more over the CPU or GPU target for about 20 seconds now brings the fans up within about a minute, to full speed if it takes that, also past what the profile takes off ("offsetPct") or lets learning add ("learnUpPct"); 3 to 5 °C over does the same at a slower pace. A highest speed you set for a fan, a pinned fan, "Adjust on the fly" turned off and the limit for too hot work as before, and a short spike still does not make the fans jump. The same goes for the one fan of a laptop. **So the fans get louder under load**, and stay at full speed for as long as the target is out of reach. For less noise raise "Keep CPU under", or set a highest speed for the fan.

**Changed in 2.3.1:** the fans come down slowly after that: they stay up until it was under the target for 90 seconds, then go down 1 to 5% every 30 seconds, so a load that comes and goes does not make them rise and fall. After a load, short bursts now and then do not hold them up: they go down 1 to 2% every 30 seconds. The text says what happens: "11 C over target: fan up to 90%", or "at full speed, still 6 C over: more fan cannot cool it further".

**Fixed in 2.3.0: the fan curve in the window is the one that runs.** A profile can have a curve of its own, and the chart went on showing the base curve: it said "curve 3300" where the fan was on 3500. It now draws the curve of the running profile, a dashed line shows what learning and the profile make of it, and a point you move changes that curve. The number in the chart and the one in the sentence below are the same one. The chart also says that it stands at an average: the CPU card shows the newest reading, so the two can differ.

**Fixed in 2.3.0: a short spike no longer makes a laptop loud for minutes.** One core at 97 °C for one reading, or a few readings of 76 to 83 °C, took everything back that was learned, and the fan stayed fast for a long time. Now the fan goes back to where it was within seconds, and learning gives back a small part only. Heat that lasts brings the fan up as early as before (later only when it keeps dipping back and the load did not rise: mostly some seconds, 2 to 3 minutes in the worst case measured; a spike that comes again within 90 s counts as heat), and the limit for too hot is as it was. The number for it is "Short spike from" in Settings, Advanced; 0 turns it off. Fans on the headers of a PC board are controlled as in 2.2.0.

**Changed in 2.3.0:** the sentence under the chart says what the fan does now, and why: "Cooling down: 3600 rpm, 3500 in about 21 s."

**Changed in 2.3.0:** a new install on a Razer laptop starts calmer: 10 readings averaged, a step down every 6 s, no boost. Your settings stay as they are.

**New in 2.2.0: Razer laptops need no razer-cli and nothing else from Razer.** The app talks to the laptop's fan device itself: no download, no driver. Your settings need no change; a config that names `razerCli` and `pid` takes the new way by itself. A device that does not answer no longer stops fan control: a call ends after 0.6 s, where a hanging razer-cli cost 10 s each time. It drives the Blade 14 (2023), 15 (2022), 16 (2023 to 2025) and 17 (2022) by itself; another Razer laptop shows its speed and is driven once the config says `"backend": "razer"`. Mice and keyboards are never touched.

**New in 2.2.0:** on a Razer laptop the window, the log and Paceline show the speed the fan really has, not the one that was set, and the warning about a fan that gets slower works there too. `fan-curve.exe -RazerInfo` shows the device and its answers and writes nothing. razer-cli is only used where the new way finds no device; `"razerVia"` in the config forces one way (`direct` or `cli`).

**New in 2.2.0:** a Razer laptop that answers but takes no speed gets its own automatic back, so its fan never stays at an old speed. A speed is tried again every 30 s, and the window says so. Tested on one real laptop, a Blade 17 (2022): there the fans stop at 3700 rpm in the Balanced power mode, whatever is set.

**Fixed in 2.2.0:** when another program keeps putting a Razer fan back to automatic, it is set again each time but the log no longer fills up.

**Fixed in 2.2.0:** when the fan control does not answer, the text under the chart says so. Before, it went on showing the last countdown ("in about 3 s"). It also no longer calls the speed the fan is heading for "the curve value", because the chart can show another one for the curve at that second.

**Fixed in 2.1.3:** "The CPU runs hotter than it used to" came up after a cold night. The room is not measured but estimated from the weather, so a cold night looked like a cold room and the CPU as too hot for it. The warning now also needs a CPU that is hotter in real degrees. The other side of it: when your room really is colder than in the first days, a weaker cooler is noticed later.

**Fixed in 2.1.3:** the warning "has needed its full learned boost" no longer comes up when the profile allows the learner less than +10%. With so small a limit a fan at it says nothing about your cooling.

**Fixed in 2.1.3:** "Check for updates" said "the latest release is 1.2.5", because it did not look at the previews, which every 2.x is. It now does, and tells you when a newer 2.x is out.

**Fixed in 2.1.2:** the fan curve chart ended at the set "Max fan". A ThinkPad's fan can be faster than that, and its dot then stuck to the top line. The chart now always reaches the speed the fan really has, and the fan card says when it is over the set maximum instead of "Max fan". A "Min fan" typed over the "Max fan" no longer closes the window.

**New in 2.1.2:** on a ThinkPad the curve can be in real speeds: put the measured speeds of the 7 steps in `thinkpadRpm` (see `rust/README.md`). "Min fan", "Max fan" and the curve go up to 8000 rpm there; a Razer laptop stops at 5000 as before.

**Changed in 2.1.2:** the fan slows down by 200 rpm at a time, not 100, so it is quiet again in half the time after work. A value of your own in Settings stays.

**Fixed in 2.1.1:** on a real ThinkPad about every fourth look at the fan's speed failed: the chip leaves the first question after a rest without an answer, and 2.1.0 waited too long before it asked again. It now asks again at once, and reads every value twice, so that an answer meant for Windows is not taken for ours. When a Razer fan does not go back to automatic on the way out, a second try follows.

**New in 2.1.0: ThinkPads.** Lenovo ThinkPads are found by themselves and their fan follows your curve. On the few models with two fans the first one follows the curve, the other stays with the firmware. Models whose fan works another way (L13 Yoga, X13 Yoga, L380, L390, L480, 11e Gen 5, E330, L440, L540, X1 Tablet Gen 2, X9 Gen 1) are recognised and left to the firmware. The fan has 7 steps instead of an rpm to set: "Min fan" is the slowest step, "Max fan" the fastest, and the window shows the speed the fan really has. The ThinkPad's own firmware gets the fan back when you turn fan control off, before a sleep, a sign-out or a shutdown, after a crash, and whenever it is too hot or no temperature can be read. It was tested on simulated ThinkPads and on one real one (X1 Carbon Gen 11): watch it for the first minutes. It needs the new file `pawnio\LpcACPIEC.bin` from this zip.

**Fixed in 2.1.0:** a fan task that only watches no longer learns. With "backend" set to "none", in a dry run or while the board or the firmware had the fan, it changed its learned trims by temperatures it had no hand in. What was learned before stays as it was, and the Profile card says why nothing is learned.

**Fixed in 2.1.0:** a dry run or the shadow mode started by the task scheduler no longer leaves an empty black window open.

**Fixed in 2.0.6:** on a laptop the window could show an old temperature for minutes: it took the last line of the log, and the log gets a line only when the fan changes. After a short peak of 82 °C it kept showing 82 while the CPU was back at 50. It now shows the fan task's own last reading, at most a few seconds old while the task runs, and Paceline gets the same one. The line "Why the fan is not on the curve" follows it too.

**Changed in 2.0.6:** the CPU card names the clock of the fastest core ("Top core 3600 MHz"). The average of all cores looked broken, as sleeping cores count as almost 0; it is in the tooltip now.

**New in 2.0.5:** the window uses its space at every width from 340 up. The reading cards have their words beside the gauge from 212 points per card, a long line gets shorter words instead of being cut, and from about 900 points the Profile card stands beside the Fans card (on a laptop beside the fan curve).

**Fixed in 2.0.5:** a page in Settings could run into the right edge of the window: with a long choice in a list ("Hotter of GPU and board") at any width, and with the table of curve points in the narrowest window. The dashboard at 340 to 420 is whole too: no cut line under a fan, and the - and + of "Keep CPU under" stay beside their box. In the Temperatures card a long sensor name ("GPU memory junction") is no longer cut.

**New in 2.0.4:** the speeds beside a fan curve have colours too: each has the colour of the curve where it asks for that speed. The fan gauge of a laptop follows the same rule, so 2900 rpm is no longer orange while the curve is still blue there.

**New in 2.0.4:** in a wide window the readings stand beside their gauges, not below them: the cards are 92 points high, not up to 164.

**Fixed in 2.0.3:** the scheduled task no longer leaves an empty black window open; closing that window ended the fan control. The list of the busiest programs in the window follows again (`cpu-watch.log` went to the program's own folder).

**Fixed in 2.0.3:** the fan task runs ahead of ordinary programs. The scheduler starts it below them, and on a PC with a full CPU and disk the loop could wait longer than 10 s for one reading; the watcher then took it for hung, gave the fans back to the board and started it again.

**New in 2.0.3:** every temperature in the window has the colour of its band: cool, warm or hot. That is the numbers in texts and boxes, the temperature scale and the line of a fan curve, and the gauge, the rpm and the percent of each fan, which follow the temperature that fan follows. Warm starts at 60 °C and hot at 75 °C; you can move both in Settings, General.

**New in 2.0.3:** Settings is a full page with a list at the left, a plain sentence at every setting and one Save for everything. It shows the pages your PC uses: Fans on a desktop board, Fan curve on a laptop.

**New in 2.0.2:** each fan and pump in the Fans card is a round gauge: the arc is the percent set, the rpm is inside it.

**Fixed in 2.0.1:** after the PC's clock was set back (a time sync, a dual boot), `thermal-log.csv` got no new rows until the clock had caught up, and `fan-auto.json` was written only when something changed, not every 30 s. The time in "next try at" for a Razer laptop is right too.

**New on real hardware.** Every decision was compared with 1.x on recorded and made-up readings. It has driven real fans on two machines, since 25 December 2026: a PC (Gigabyte, ITE IT8689E, Ryzen 7 7800X3D, RTX 5070: a case fan, a CPU fan and a pump) and a Razer Blade laptop through razer-cli. Before that, in the shadow mode on the PC, it found the same fan headers and read the same temperatures as 1.x within normal noise. Start with the read-only shadow mode yourself: it reads, decides and logs next to your running 1.x and never writes a fan. The steps are in the README, "Try it beside 1.x".

- Works with boards that have an ITE Super I/O chip (most Gigabyte boards, some ASRock, MSI and Biostar), with Razer laptops and with Lenovo ThinkPads. On other boards stay on 1.x. Laptops of other makers (Asus, Dell, HP, MSI) are not supported: temperatures are shown and nothing is written to them, as each has a hidden way of its own to the fan.
- Needs the PawnIO driver, as 1.x does, and an installed 1.x for its settings file.
- It updates itself from 2.4.0 on. 1.x does not offer it as an update.
