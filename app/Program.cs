using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Threading;

namespace FanCurveApp
{
    // FanCurveApp.exe                    the window (single instance) with the tray icon
    // FanCurveApp.exe --config <json>    the same, for another fan-curve.json (a config that is not the task's own:
    //                                    saving never restarts the RazerFanCurve task)
    // FanCurveApp.exe --tray             start hidden in the tray, no window (the Start with Windows entry uses it)
    // A second launch shows the running window (signal on Local\FanCurveApp.Show) and exits.
    // An unknown leading option (FanCurveApp.exe --bogus) prints a one-line usage error and exits 2: no window, no signal.
    //   --render <png> [--config <json>] [--theme dark|light|system] [--width <px>]   the window drawn offscreen, never shown
    //   --startup state|on|off [--exe <path>]   the Start with Windows entry (HKCU Run key, value FanCurveApp)
    //   --run-key <HKCU\Software\FanCurveAppTest\...>   tests only: use that key instead of the Run key
    // Headless modes (no window, used by the checks):
    //   --find-config | --tail [<json>] | --task state|start|stop|restart | --smoke [--config <json>]
    //   --save <json> path=value ... | curve=55:3000,65:3500,... | cpuSource=throttlestop|lhm|hwinfo | hwinfoEnabled=true|false
    //   --preset list <json> | --preset save <json> <name> [curve=...] | --preset load <json> <name> | --preset delete <json> <name>
    //   --preset apply <json> "Work (2026-12)"   the built-in preset: curve, fan limits, averaging, every reactive switch on
    //   --location show|detect|search <q>|manual <q> [--pick n] [--lat x --lon y --name n] [--config <json>] [--stub-locator spec]
    public static class Program
    {
        [STAThread]
        public static int Main(string[] args)
        {
            try { return Run(args); }
            catch (Exception ex) { Console.Error.WriteLine("error: " + ex.Message); return 1; }
        }

        static string Arg(string[] a, string name)
        {
            int i = Array.IndexOf(a, name);
            return i >= 0 && i + 1 < a.Length ? a[i + 1] : null;
        }

        // fan-curve.json next to the exe or up to five folders above it (app/publish -> the fan-curve folder)
        public static string FindConfig()
        {
            var dir = new DirectoryInfo(AppContext.BaseDirectory);
            for (int i = 0; dir != null && i < 6; i++, dir = dir.Parent)
            {
                var p = Path.Combine(dir.FullName, "fan-curve.json");
                if (File.Exists(p)) return p;
            }
            // none found: fan-curve.json next to fan-curve.ps1 (the release folder, or up from app\publish), else next to the exe
            var up = new DirectoryInfo(AppContext.BaseDirectory);
            for (int i = 0; up != null && i < 6; i++, up = up.Parent)
                if (File.Exists(Path.Combine(up.FullName, "fan-curve.ps1"))) return Path.Combine(up.FullName, "fan-curve.json");
            return Path.Combine(AppContext.BaseDirectory, "fan-curve.json");
        }

        // the leading options the window path accepts
        static bool WindowOption(string a) =>
            a == "--config" || string.Equals(a, "--tray", StringComparison.OrdinalIgnoreCase) || a == "--run-key" || a.StartsWith("--run-key=", StringComparison.Ordinal);

        // the config the RazerFanCurve task runs with (the one found next to the app); a --config copy is not it
        public static bool IsLiveConfig(string cfg)
        {
            try { return string.Equals(Path.GetFullPath(cfg), Path.GetFullPath(FindConfig()), StringComparison.OrdinalIgnoreCase); }
            catch { return false; }
        }

        // --startup may come anywhere and as --startup=<verb>: it is moved to the front with its verb (lower case),
        // so "--run-key <key> --startup on" never falls through to the window path
        static string[] NormalizeStartup(string[] args)
        {
            var list = new System.Collections.Generic.List<string>(args);
            int s = -1;
            for (int i = 0; i < list.Count; i++)
            {
                string a = list[i] ?? "";
                if (a.StartsWith("--startup=", StringComparison.OrdinalIgnoreCase)) { list[i] = "--startup"; list.Insert(i + 1, a.Substring(10)); s = i; break; }
                if (string.Equals(a, "--startup", StringComparison.OrdinalIgnoreCase)) { list[i] = "--startup"; s = i; break; }
            }
            if (s < 0) return args;
            int n = s + 1 < list.Count && !(list[s + 1] ?? "").StartsWith("--", StringComparison.Ordinal) ? 2 : 1;
            var head = list.GetRange(s, n);
            list.RemoveRange(s, n);
            list.InsertRange(0, head);
            if (n == 2) list[1] = list[1].Trim().ToLowerInvariant();
            return list.ToArray();
        }

        static int Run(string[] args)
        {
            args = NormalizeStartup(args);
            string mode = args.Length > 0 ? args[0] : "";
            string cfg = Arg(args, "--config") ?? FindConfig();
            switch (mode)
            {
                case "--help": case "-h": case "/?": Console.WriteLine(HelpText); return 0;
                case "--show": return CliShow(args, cfg);
                case "--validate": return CliValidate(args, cfg);
                case "--apply": return CliSave(args);
                case "--simulate": return CliSimulate(args, cfg);
                case "--find-config": Console.WriteLine(Path.GetFullPath(cfg)); return 0;
                case "--headers": return HeaderConfig.Cli(args, cfg);
                case "--profile": case "--pin": case "--unpin": case "--pin-rpm": case "--learning": return ProfileCli.Run(args, cfg);
                case "--update": return UpdateService.Cli(args);
                case "--save": return CliSave(args);
                case "--preset": return args.Length > 1 && args[1] == "apply" ? ReactiveCli.ApplyPreset(args) : CliPreset(args);
                case "--location": return ReactiveCli.Location(args, cfg);
                case "--tail": return CliTail(args.Length > 1 && !args[1].StartsWith("--") ? args[1] : cfg);
                case "--task": return CliTask(args.Length > 1 ? args[1] : "state", cfg);
                case "--driver": return PawnIo.Cli(args, cfg);
                case "--smoke": return Smoke(cfg);
                case "--render": NewApp(); return MainWindow.Cli(args, cfg);
                case "--update-ui": NewApp(); return MainWindow.Cli(args, cfg);
                case "--design-probe": NewApp(); return MainWindow.Cli(args, cfg);
                case "--startup": return MainWindow.Cli(args, cfg);
                case "--after-swap": return MainWindow.Cli(args, cfg);
                case "--why-caption-test": return WhyCaptionTest.Run(args);
                case "--toast-test": return HealthToastTest.Run(args);
                case "--process-test": if (args.Length < 3) NewApp(); return ProcessTest.Run(args);
                case "--target-test": NewApp(); return MainWindow.TargetTest();
                case "--room-estimate": return CliRoom(args, cfg);
            }
            // the window path takes only --config <json>, --tray and the tests' --run-key: any other leading argument (an
            // unknown option or a bare word / path; the app takes no positional argument) is a usage error (rc 2) that never
            // opens the window and never signals the running copy
            if (mode.Length > 0 && !WindowOption(mode))
            { Console.Error.WriteLine("unknown option " + mode + ": usage FanCurveApp.exe [--config <json>] [--tray] | <command> (--help lists them)"); return 2; }
            if (!MainWindow.UseRunKeyArg(args)) { Console.Error.WriteLine(@"--run-key must name a key under HKCU\Software\FanCurveAppTest"); return 2; }
            using (var mutex = new Mutex(true, @"Local\FanCurveApp", out bool first))
            using (var show = new EventWaitHandle(false, EventResetMode.AutoReset, @"Local\FanCurveApp.Show"))
            {
                // a second launch is not silent: it asks the running copy to show its window, then exits
                if (!first) { show.Set(); return 0; }
                // first run: no config yet, so the generic defaults are written (backend auto, no paths, no place)
                FirstRun.EnsureConfig(cfg);
                var app = NewApp();
                var w = new MainWindow(cfg, false, IsLiveConfig(cfg));
                // --tray: tray icon only, no window and no balloon; Open or a second launch shows the window
                if (!MainWindow.TrayStart(args)) w.Show();
                var listen = new Thread(() =>
                {
                    while (show.WaitOne())
                    {
                        if (w.Dispatcher.HasShutdownStarted) break;
                        w.Dispatcher.BeginInvoke(new Action(w.ShowFromTray));
                    }
                }) { IsBackground = true, Name = "show-signal" };
                listen.Start();
                return app.Run();
            }
        }

        static System.Windows.Application NewApp()
        {
            var app = new System.Windows.Application { ShutdownMode = System.Windows.ShutdownMode.OnExplicitShutdown };
#pragma warning disable WPF0001
            app.ThemeMode = System.Windows.ThemeMode.System;
#pragma warning restore WPF0001
            return app;
        }

        // --help: every command, for people and for agents (Claude Code, scripts); the key schema is in app/README.md
        const string HelpText =
@"FanCurveApp - auto fan curve app (window, tray, headless commands)
Usage: FanCurveApp.exe [command] [options]
  (no command)                     the window (single instance) with the tray icon
  --config <json>                  use this fan-curve.json (default: the one found next to the app)
  --tray                           start hidden in the tray (the Start with Windows entry)
  --help | -h | /?                 this list
Read:
  --show [<json>]                  the config path, its JSON and the fan backend the script last logged
  --validate [<json>]              check the config: curve (temps rising, rpm never dropping, inside minRpm..maxRpm),
                                   fan limits; exit 0 valid, 1 invalid (each problem printed)
  --tail [<json>]                  the last cpu/gpu/fan reading and the cpu source from fan-curve.log
  --find-config                    the config path the app uses
Change:
  --apply <json> key=value ...     write values (same as --save): $.minRpm=2600, curve=50:2600,70:4000, cpuSource=lhm ...
  --save <json> key=value ...      the same
  --preset list|save|load|delete <json> [name] [curve=...]
  --preset apply <json> ""Work (2026-12)""   the built-in preset
  --location show|detect|search <q>|manual <q> [--pick n] [--lat x --lon y --name n] [--config <json>]
Profiles and smart control (written to fan-control.json; fan-curve.ps1 reads it within one poll):
  --profile list [--json] | show   the profiles (built-in Quiet, Balanced, Cool, Game and your own); the active one and why
  --profile <name> | next | auto   pin a profile (over auto switching) | pin the next one | back to automatic
  --profile save <name> <json> | delete <name>   add or change a profile (checked first) | remove it (a built-in: back to its values)
  --pin <fan> <pct> | --unpin <fan>|all   hold a fan header at 20 to 100% (never under its own min) | back on its curve
  --pin-rpm <rpm>|off              hold the laptop fan at an rpm | back on its curve (the hard ceiling still wins)
  --learning on|off|reset          the learned trims on | set aside | forgotten
Test:
  --simulate <json> <temps> [--ambient <C>]   run fan-curve.ps1 -SimTemps on a temp copy of the config (dry-run,
                                   the fan is never written, the real log is untouched) and print its log
  --render <png> [--config <json>] [--theme dark|light|system] [--width <px>] [--expand] [--live <C>:<rpm>]
                                   draw offscreen, never shown (--live: chart temp and actual rpm for tests)
  --design-probe <dir> [--config <json>] [--theme dark|light|system] [--width <px>]   design receipt, offscreen: dashboard.png,
                                   settings.png and close-trace.json (exit 1 on a one-column card pass while Settings closes)
  --update-ui [--config <json>] [--with-start-check | --app-start]   click Check for updates headless (FANCURVE_UPDATE_FEED
                                   stub) and print every status text it showed; --app-start: no click, the start check
                                   posted as the app posts it, with no synchronization context (the real start path)
  --why-caption-test [--script <fan-curve.ps1>]   the chart caption fixtures (screenshot, hold only, ramp only,
                                   both, floor, on the curve) through the app's caption and fan-curve.ps1 Get-WhyPlain;
                                   prints PASS/FAIL per fixture, exit 0 = all pass, 1 = a fail, 2 = not measured
  --room-estimate [<json>]         the Room (est.) value for the config and the ambient.json beside it (v1.2.3):
                                   room=<C> source=fixed|outdoor|roomTempC, the same value fan-curve.ps1 logs
  --toast-test                     the cooling-check toast record (no window, no tray): a warning raised while the app
                                   was closed toasts once after the tray exists; exit 0 = all pass, 1 = a fail
  --target-test                    the dashboard's ""Keep CPU under"" control on temp copies of a config (no window shown):
                                   what it saves, when, and what it leaves alone; exit 0 = all pass, 1 = a fail
  --process-test                   nothing is left behind: a helper that hangs, an app ended by force, repeated windows and
                                   helper runs with handles and threads counted; exit 0 = all pass, 1 = a fail
  --smoke [--config <json>]        build the window without showing it
Run:
  --task state|start|stop|restart  the fan-curve scheduled task (stop puts the fan back in auto)
  --task restore-auto [--config <json>]   only the fan back to auto (fan-curve.ps1 -RestoreAuto, hidden)
  --startup state|on|off [--exe <path>]   the Start with Windows entry
  --update check|<...>             GitHub Releases update check
  --driver check|verify <file>|fetch   the CPU temp driver (PawnIO): installed/latest version and the button the window
                                   shows; the installer's signature; download + signature check (never runs it)
Script (fan-curve.ps1 -Help lists its switches): -Once -DryRun -Config -AmbientOnce -SimTemps -Generate -Calibrate -RestoreAuto
Config keys: app/README.md, section ""Driving it from Claude Code / scripts"".";

        // a config path given right after the command, else the default config
        static string CfgArg(string[] a, string cfg) => a.Length > 1 && !a[1].StartsWith("--", StringComparison.Ordinal) ? a[1] : cfg;

        // v1.2.3: the indoor estimate the script uses for a config and the ambient.json beside it (the twin of the
        // script's ambient=indoor X C and, with the Room-temp floor on, the Room (est.) value the dashboard shows; with
        // ambientEnabled false the dashboard shows "-" and this prints roomTempC; tests/room.tests.ps1 compares the
        // two): room=<C> source=fixed|outdoor|roomTempC
        static int CliRoom(string[] a, string cfg)
        {
            string p = CfgArg(a, cfg);
            if (!File.Exists(p)) { Console.Error.WriteLine("no config at " + Path.GetFullPath(p)); return 1; }
            var amb = ReactiveStore.ReadAmbient(p, DateTimeOffset.Now);
            // ambientEnabled false: fan-curve.ps1 uses no outdoor temp (it logs ambient=off; its estimate is roomTempC)
            double? outC = MainWindow.DriveParams(p).AmbientOn ? amb?.FreshTempC : null;
            var ip = ReactiveStore.IndoorParams(p);
            double est = ReactiveStore.IndoorEstimate(ip, outC);
            Console.WriteLine("room=" + est.ToString("0.0", CultureInfo.InvariantCulture) + " source=" + (ip.Fixed ? "fixed" : outC.HasValue ? "outdoor" : "roomTempC"));
            return 0;
        }

        static int CliShow(string[] a, string cfg)
        {
            string p = CfgArg(a, cfg);
            if (!File.Exists(p)) { Console.Error.WriteLine("no config at " + Path.GetFullPath(p) + " (run the app or fan-curve.ps1 once to write the defaults)"); return 1; }
            Console.WriteLine("config " + Path.GetFullPath(p));
            Console.WriteLine(File.ReadAllText(p).Trim().TrimStart('﻿'));
            string backend = "unknown";
            try { var s = LogTail.Read(p).Source; if (s.Backend.Length > 0) backend = s.Backend + (s.BackendWhy.Length > 0 ? " (" + s.BackendWhy + ")" : ""); } catch { }
            Console.WriteLine("backend " + backend);
            return 0;
        }

        static int CliValidate(string[] a, string cfg)
        {
            string p = CfgArg(a, cfg);
            if (!File.Exists(p)) { Console.Error.WriteLine("no config at " + Path.GetFullPath(p)); return 1; }
            Dictionary<string, double> v;
            try { v = ConfigStore.Load(p); }
            catch (Exception e) { Console.WriteLine("invalid: " + e.Message); return 1; }
            var errs = ConfigStore.Validate(v);
            double min = v.TryGetValue("$.minRpm", out var mn) ? mn : 2000, max = v.TryGetValue("$.maxRpm", out var mx) ? mx : 5000;
            errs.AddRange(ConfigStore.CurveErrors(ConfigStore.CurveOf(v), min, max));
            errs = errs.Distinct().ToList();
            foreach (var e in errs) Console.WriteLine("invalid: " + e);
            if (errs.Count > 0) return 1;
            Console.WriteLine("valid " + Path.GetFullPath(p));
            return 0;
        }

        // fan-curve.ps1 next to the config, else next to the exe or up to five folders above it
        static string FindScript(string cfg)
        {
            var c = Path.Combine(Path.GetDirectoryName(Path.GetFullPath(cfg)), "fan-curve.ps1");
            if (File.Exists(c)) return c;
            var up = new DirectoryInfo(AppContext.BaseDirectory);
            for (int i = 0; up != null && i < 6; i++, up = up.Parent)
                if (File.Exists(Path.Combine(up.FullName, "fan-curve.ps1"))) return Path.Combine(up.FullName, "fan-curve.ps1");
            return null;
        }

        static int CliSimulate(string[] a, string cfg)
        {
            if (a.Length < 3) { Console.Error.WriteLine("usage: --simulate <fan-curve.json> <temps, e.g. 60,70,80 or 80:72,82:74> [--ambient <C>]"); return 2; }
            string p = a[1], temps = a[2], amb = Arg(a, "--ambient");
            if (!File.Exists(p)) { Console.Error.WriteLine("no config at " + Path.GetFullPath(p)); return 1; }
            string ps1 = FindScript(p);
            if (ps1 == null) { Console.Error.WriteLine("fan-curve.ps1 not found next to the config or the app"); return 1; }
            string dir = Path.Combine(Path.GetTempPath(), "fancurve-sim-" + Guid.NewGuid().ToString("N"));
            Directory.CreateDirectory(dir);
            try
            {
                string copy = Path.Combine(dir, "fan-curve.json");
                File.Copy(p, copy);
                var psi = new System.Diagnostics.ProcessStartInfo("powershell.exe");
                foreach (var x in new[] { "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", ps1, "-Config", copy, "-SimTemps", temps }) psi.ArgumentList.Add(x);
                if (!string.IsNullOrEmpty(amb)) { psi.ArgumentList.Add("-SimAmbientC"); psi.ArgumentList.Add(amb); }
                var pr = Helper.Run(psi, 30 * 60000);
                Console.Write(pr.Out);
                if (pr.Err.Length > 0) Console.Error.Write(pr.Err);
                if (pr.TimedOut) Console.Error.WriteLine("the simulation did not finish in 30 minutes and was ended");
                return pr.TimedOut ? 1 : pr.Code;
            }
            finally { try { Directory.Delete(dir, true); } catch { } }
        }

        static int CliSave(string[] a)
        {
            if (a.Length < 2) { Console.Error.WriteLine("usage: --save <fan-curve.json> path=value ..."); return 2; }
            var edit = new ConfigEdit();
            foreach (var kv in a.Skip(2))
            {
                int i = kv.IndexOf('=');
                if (i <= 0) { Console.Error.WriteLine("bad edit " + kv); return 2; }
                string key = kv.Substring(0, i), val = kv.Substring(i + 1);
                string k = key.StartsWith("$.", StringComparison.Ordinal) ? key : "$." + key;
                if (k == "$.curve")
                {
                    if (!ConfigStore.TryParseCurve(val, out var c)) { Console.Error.WriteLine("bad curve " + val + " (want temp:rpm,temp:rpm,...)"); return 2; }
                    edit.Curve = c;
                }
                else if (ConfigStore.Choices.ContainsKey(k)) edit.Strings[k] = val;
                else if (ConfigStore.Flags.Contains(k))
                {
                    if (!bool.TryParse(val, out bool f)) { Console.Error.WriteLine("bad edit " + kv + " (want true or false)"); return 2; }
                    edit.Bools[k] = f;
                }
                else if (double.TryParse(val, NumberStyles.Float, CultureInfo.InvariantCulture, out double v)) edit.Numbers[k] = v;
                else { Console.Error.WriteLine("bad edit " + kv); return 2; }
            }
            return PrintSave(ConfigStore.Save(a[1], edit));
        }

        static int PrintSave(SaveResult r)
        {
            Console.WriteLine(r.Status + (r.Changed.Count > 0 ? " " + string.Join(",", r.Changed) : ""));
            foreach (var e in r.Errors) Console.WriteLine("  " + e);
            return r.Status == "invalid" ? 3 : 0;
        }

        static int CliPreset(string[] a)
        {
            if (a.Length < 3) { Console.Error.WriteLine("usage: --preset list|save|load|delete <fan-curve.json> [name] [curve=temp:rpm,...]"); return 2; }
            string verb = a[1], cfg = a[2], name = a.Length > 3 ? a[3] : null;
            if (verb != "list" && string.IsNullOrWhiteSpace(name)) { Console.Error.WriteLine("--preset " + verb + " needs a name"); return 2; }
            switch (verb)
            {
                case "list":
                {
                    var all = ConfigStore.LoadPresets(cfg);
                    foreach (var kv in all) Console.WriteLine("preset " + kv.Key + " " + ConfigStore.CurveText(kv.Value));
                    Console.WriteLine("presets " + all.Count + " " + ConfigStore.PresetsPath(cfg));
                    return 0;
                }
                case "save":
                {
                    var v = ConfigStore.Load(cfg);
                    var curve = ConfigStore.CurveOf(v);
                    string arg = a.Skip(4).FirstOrDefault(x => x.StartsWith("curve=", StringComparison.Ordinal));
                    if (arg != null && !ConfigStore.TryParseCurve(arg.Substring(6), out curve)) { Console.Error.WriteLine("bad " + arg); return 2; }
                    var errs = ConfigStore.SavePreset(cfg, name, curve, ConfigStore.Get(v, "$.minRpm", ConfigStore.HwMinRpm), ConfigStore.Get(v, "$.maxRpm", ConfigStore.HwMaxRpm));
                    if (errs.Count > 0) { Console.WriteLine("invalid"); foreach (var e in errs) Console.WriteLine("  " + e); return 3; }
                    Console.WriteLine("saved preset " + name.Trim() + " " + ConfigStore.CurveText(curve));
                    return 0;
                }
                case "load":
                {
                    if (!ConfigStore.LoadPresets(cfg).TryGetValue(name.Trim(), out var c)) { Console.WriteLine("no preset " + name); return 4; }
                    return PrintSave(ConfigStore.Save(cfg, new ConfigEdit { Curve = c }));
                }
                case "delete":
                    if (!ConfigStore.DeletePreset(cfg, name)) { Console.WriteLine("no preset " + name); return 4; }
                    Console.WriteLine("deleted preset " + name.Trim());
                    return 0;
                default: Console.Error.WriteLine("usage: --preset list|save|load|delete <fan-curve.json> [name] [curve=temp:rpm,...]"); return 2;
            }
        }

        static int CliTail(string cfg)
        {
            var v = LogTail.Read(cfg);
            var r = v.Reading;
            Console.WriteLine(r == null ? "reading none" : $"reading cpu={r.Cpu} gpu={r.Gpu} avg={r.Avg} rpm={r.Rpm} time={r.Time}" + (r.State.Length > 0 ? " state=" + r.State : ""));
            var s = v.Source;
            Console.WriteLine($"source now={s.Now} at={s.At} was={s.Was} pref={s.Pref} hwinfo={s.HwInfo} stopped={(s.Stopped ? "true" : "false")}");
            Console.WriteLine("last " + LogText.NoHumidity(v.LastLine));
            Console.WriteLine("watchlog " + Path.GetFileName(v.WatchPath));
            foreach (var l in v.Watch) Console.WriteLine("watch " + l);
            return 0;
        }

        static int CliTask(string verb, string cfg)
        {
            TaskState st;
            switch (verb)
            {
                case "restore-auto":
                    {
                        var err = TaskControl.RestoreAuto(cfg);
                        Console.WriteLine(err == null ? "restored auto" : "restore failed: " + err);
                        return err == null ? 0 : 4;
                    }
                case "state": st = TaskControl.Query(); break;
                case "start": st = TaskControl.Start(); break;
                case "stop": st = TaskControl.Stop(); break;
                case "restart": st = TaskControl.Restart(); break;
                default: Console.Error.WriteLine("usage: --task state|start|stop|restart|restore-auto"); return 2;
            }
            Console.WriteLine(st.State + (st.Detail.Length > 0 ? " " + st.Detail : ""));
            return st.State == "NotFound" ? 5 : st.State == "Error" || st.State == "Unknown" ? 4 : 0;
        }

        // builds the window and the tray icon image without showing anything, loads the config and the logs once
        static int Smoke(string cfg)
        {
            NewApp();
            bool live = IsLiveConfig(cfg);
            var w = new MainWindow(cfg, true, live);
            using (MainWindow.MakeIcon()) { }
            var r = w.LastView?.Reading;
            var src = w.LastView?.Source;
            Console.WriteLine($"ok fields={w.FieldCount} curve={w.CurvePoints} errors={w.ErrorCount} reading={(r == null ? "none" : r.Rpm)}" +
                $" live={(live ? "true" : "false")} source={(src == null || src.Now.Length == 0 ? "none" : src.Now)} presets={w.PresetCount}");
            w.Close();
            if (w.LoadFailed) return 1;
            string rt = ReactiveCli.RoundTrip(cfg);
            Console.WriteLine(rt);
            return rt.Contains("FAILED") ? 1 : 0;
        }
    }
}
