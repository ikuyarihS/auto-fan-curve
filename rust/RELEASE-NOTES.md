**Preview.** The fan task, the tray and the window of Auto Fan Curve rewritten in Rust. It reads and writes the same files as 1.x, so your settings and everything it learned carry over, and you can go back at any time.

- Two programs of 1.2 and 4.7 MB; no .NET, no browser engine, no graphics driver. About 10 MB of private memory for all three processes with the window closed.
- If the control loop crashes or hangs, a watcher hands the fans back to the board and starts it again. Helper programs end with it.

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

- Works with boards that have an ITE Super I/O chip (most Gigabyte boards, some ASRock, MSI and Biostar) and with Razer laptops through razer-cli. On other boards stay on 1.x.
- Needs the PawnIO driver, as 1.x does, and an installed 1.x for its settings file.
- It does not update itself, and 1.x does not offer it as an update.
