**Preview.** The fan task, the tray and the window of Auto Fan Curve rewritten in Rust. It reads and writes the same files as 1.x, so your settings and everything it learned carry over, and you can go back at any time.

- Two programs of 1.2 and 4.7 MB; no .NET, no browser engine, no graphics driver. About 4 MB of memory with the window closed.
- If the control loop crashes or hangs, a watcher hands the fans back to the board and starts it again. Helper programs end with it.

**Not run on a real board yet.** Every decision was compared with 1.x on recorded and made-up readings, but the part that talks to the hardware is new. Start with the read-only shadow mode: it reads, decides and logs next to your running 1.x and never writes a fan. The steps are in the README, "Try it beside 1.x".

- Works with boards that have an ITE Super I/O chip (most Gigabyte boards, some ASRock, MSI and Biostar) and with Razer laptops through razer-cli. On other boards stay on 1.x.
- Needs the PawnIO driver, as 1.x does, and an installed 1.x for its settings file.
- It does not update itself, and 1.x does not offer it as an update.
