using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Text;
using System.Text.RegularExpressions;

namespace FanCurveApp
{
    // FanCurveApp.exe --why-caption-test [--script <fan-curve.ps1>]: the owner-runnable test of the chart caption "Why the fan
    // is not on the curve". Each fixture is one poll's whyv="..." numbers (as fan-curve.ps1 1.0.2 logs them) plus the actual
    // and curve rpm the chart shows; it runs the app's own MainWindow.WhyCaption and fan-curve.ps1's own Get-WhyEta and
    // Get-WhyPlain (lifted from the script and run by powershell, hidden), and checks the reasons named and the time.
    // Defaults of every fixture: step 100 rpm every 15 s, next drop in 15 s, poll 3 s, hysteresis 3 C.
    public static class WhyCaptionTest
    {
        sealed class Fx
        {
            public string Name; public int Fan, Curve, Held, HFloor, Settle, Up; public double Left; public bool Ramp = true;
            public string[] Has = new string[0], Lacks = new string[0]; public int EtaMin = -1, EtaMax = -1; public bool Empty;
            public string Whyv => $"held={Held} left={Left.ToString(System.Globalization.CultureInfo.InvariantCulture)} hfloor={HFloor} settle={Settle} up={Up} step=100 every=15 next=15 poll=3 ramp={(Ramp ? "on" : "off")} boost=0 hc=3";
        }

        static readonly Fx[] Fixtures =
        {
            // the owner's screenshot: fan 4000, curve 3000, held step 3200 for 40 s more. The fan reaches 3200 only after 120 s,
            // long after the hold ends, so the hold changes nothing and is not named; 4000 -> 3000 = 10 drops of 100, 150 s
            new Fx { Name = "screenshot", Fan = 4000, Curve = 3000, Held = 3200, Left = 40, HFloor = 3200, Settle = 3000, Up = 3000,
                Has = new[] { "slow ramp-down: easing down from 4000 rpm, -100 rpm every 15 s", "4000 -> 3000 rpm" }, Lacks = new[] { "hysteresis", "room floor" }, EtaMin = 150, EtaMax = 150 },
            // hold only (ramp-down off): the fan stays on the held step 3200 for 40 s, then drops to 3000; 40 s rounded up to a 3 s poll
            new Fx { Name = "hold only", Fan = 3200, Curve = 3000, Held = 3200, Left = 40, HFloor = 3200, Settle = 3000, Up = 3000, Ramp = false,
                Has = new[] { "hysteresis: the curve step stays at 3200 rpm", "40 s more", "3200 -> 3000 rpm" }, Lacks = new[] { "ramp-down", "room floor" }, EtaMin = 42, EtaMax = 42 },
            // ramp only (no hold): 3500 -> 3000 = 5 drops of 100 every 15 s
            new Fx { Name = "ramp only", Fan = 3500, Curve = 3000, Held = 3000, Left = 0, HFloor = 3000, Settle = 3000, Up = 3000,
                Has = new[] { "slow ramp-down: easing down from 3500 rpm", "3500 -> 3000 rpm" }, Lacks = new[] { "hysteresis", "room floor" }, EtaMin = 75, EtaMax = 75 },
            // both: 3300 -> 3200 at 15 s, held there until the hold ends at 40 s, then 2 more drops: longer than either alone
            new Fx { Name = "both", Fan = 3300, Curve = 3000, Held = 3200, Left = 40, HFloor = 3200, Settle = 3000, Up = 3000,
                Has = new[] { "hysteresis: the curve step stays at 3200 rpm", "slow ramp-down: easing down from 3300 rpm", "3300 -> 3000 rpm" }, Lacks = new[] { "room floor" }, EtaMin = 46, EtaMax = 78 },
            // floor: the room floor 3000 equals the held step, curve 2800; the fan sits on the floor, nothing ramps, the hold
            // changes nothing: the floor is the reason, never "for up to 40 s more" or a bare "fan 3000 rpm, curve 2800 rpm"
            new Fx { Name = "floor", Fan = 3000, Curve = 2800, Held = 3000, Left = 40, HFloor = 3000, Settle = 3000, Up = 2800,
                Has = new[] { "the room floor or target mode keeps it at 3000 rpm, 200 over the curve" }, Lacks = new[] { "hysteresis", "ramp-down", "fan 3000 rpm, curve 2800 rpm", " -> " } },
            // floor 3200 with the fan on it (settle 3200), curve 2800
            new Fx { Name = "floor 3200", Fan = 3200, Curve = 2800, Held = 3000, Left = 40, HFloor = 3200, Settle = 3200, Up = 2800,
                Has = new[] { "the room floor or target mode keeps it at 3200 rpm, 400 over the curve" }, Lacks = new[] { "hysteresis", "ramp-down", "fan 3200 rpm, curve 2800 rpm" } },
            // on the curve: no caption
            new Fx { Name = "on the curve", Fan = 3000, Curve = 3000, Held = 3000, Left = 0, HFloor = 3000, Settle = 3000, Up = 3000, Empty = true },
        };

        static readonly Regex EtaRx = new Regex(@"-> \d+ rpm \([^)]*\) (?:in (?:about )?(\d+) s|on the next poll)");

        static List<string> Grade(Fx f, string text)
        {
            var bad = new List<string>();
            text = text ?? "";
            if (f.Empty) { if (text.Length > 0) bad.Add("expected no caption"); return bad; }
            if (text.Length == 0) { bad.Add("no caption"); return bad; }
            foreach (var h in f.Has) if (text.IndexOf(h, StringComparison.Ordinal) < 0) bad.Add("lacks \"" + h + "\"");
            foreach (var l in f.Lacks) if (text.IndexOf(l, StringComparison.Ordinal) >= 0) bad.Add("names \"" + l + "\"");
            if (f.EtaMin >= 0)
            {
                var m = EtaRx.Match(text);
                int eta = !m.Success ? -1 : m.Groups[1].Success ? int.Parse(m.Groups[1].Value) : 0;
                if (eta < f.EtaMin || eta > f.EtaMax) bad.Add($"time {eta} s, expected {f.EtaMin}..{f.EtaMax} s");
            }
            return bad;
        }

        static string FindScript(string[] args)
        {
            int i = Array.IndexOf(args, "--script");
            if (i >= 0 && i + 1 < args.Length) return File.Exists(args[i + 1]) ? Path.GetFullPath(args[i + 1]) : null;
            foreach (var start in new[] { AppContext.BaseDirectory, Directory.GetCurrentDirectory() })
            {
                var d = new DirectoryInfo(start);
                for (int n = 0; d != null && n < 8; n++, d = d.Parent)
                {
                    var p = Path.Combine(d.FullName, "fan-curve.ps1");
                    if (File.Exists(p)) return p;
                }
            }
            return null;
        }

        // fan-curve.ps1's Get-WhyPlain for every fixture: the script's own Get-WhyEta and Get-WhyPlain, lifted by their
        // function headers (from "function Get-WhyEta(" to the line after Get-WhyPlain's closing brace) and run hidden
        static Dictionary<string, string> RunScript(string script, out string err)
        {
            err = null;
            var src = File.ReadAllText(script);
            int a = src.IndexOf("function Get-WhyEta(", StringComparison.Ordinal), b = src.IndexOf("function Get-WhyPlain(", StringComparison.Ordinal);
            if (a < 0 || b < a) { err = "Get-WhyEta / Get-WhyPlain not found in " + script; return null; }
            int open = src.IndexOf('{', b), depth = 0, end = -1;
            for (int i = open; i >= 0 && i < src.Length; i++)
            {
                if (src[i] == '{') depth++;
                else if (src[i] == '}' && --depth == 0) { end = i + 1; break; }
            }
            if (end < 0) { err = "Get-WhyPlain has no closing brace"; return null; }
            var sb = new StringBuilder("$ErrorActionPreference = 'Stop'\r\n").Append(src, a, end - a).Append("\r\n");
            foreach (var f in Fixtures)
                sb.Append($"'@@{f.Name}=' + [string](Get-WhyPlain -fan {f.Fan} -curve {f.Curve} -held {f.Held} -holdLeft {f.Left.ToString(System.Globalization.CultureInfo.InvariantCulture)} -holdC '3' -boost 0 -extra @() ")
                  .Append($"-holdFloor {f.HFloor} -settle {f.Settle} -rampOn ${(f.Ramp ? "true" : "false")} -step 100 -every 15 -nextDrop 15 -poll 3)\r\n");
            var tmp = Path.Combine(Path.GetTempPath(), "fancurve-why-caption-" + Guid.NewGuid().ToString("N") + ".ps1");
            try
            {
                File.WriteAllText(tmp, sb.ToString(), new UTF8Encoding(true));
                var psi = new ProcessStartInfo("powershell.exe", "-NoProfile -NonInteractive -ExecutionPolicy Bypass -WindowStyle Hidden -File \"" + tmp + "\"")
                { UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true, RedirectStandardError = true, StandardOutputEncoding = Encoding.UTF8 };
                using (var p = Process.Start(psi))
                {
                    var outText = p.StandardOutput.ReadToEnd(); var errText = p.StandardError.ReadToEnd();
                    p.WaitForExit();
                    if (p.ExitCode != 0) { err = "powershell exit " + p.ExitCode + ": " + errText.Trim(); return null; }
                    var res = new Dictionary<string, string>();
                    foreach (var ln in outText.Split('\n'))
                    {
                        var t = ln.TrimEnd('\r');
                        if (!t.StartsWith("@@")) continue;
                        int eq = t.IndexOf('=');
                        if (eq > 2) res[t.Substring(2, eq - 2)] = t.Substring(eq + 1);
                    }
                    return res;
                }
            }
            catch (Exception e) { err = "powershell did not run: " + e.Message; return null; }
            finally { try { File.Delete(tmp); } catch { } }
        }

        public static int Run(string[] args)
        {
            int checks = 0, fails = 0; bool unmeasured = false;
            foreach (var f in Fixtures)
            {
                var line = "2026-12-10 10:00:00 cpu=61.0 gpu=55.0 avg=61.0 -> " + f.Fan + " rpm whyv=\"" + f.Whyv + "\"";
                var text = MainWindow.WhyCaption(line, f.Fan, f.Curve, null);
                var bad = Grade(f, text); checks++;
                if (bad.Count > 0) fails++;
                Console.WriteLine((bad.Count == 0 ? "PASS" : "FAIL") + " app " + f.Name + ": " + (bad.Count > 0 ? string.Join("; ", bad) + " | " : "") + (text.Length > 0 ? text : "(no caption)"));
            }
            var script = FindScript(args);
            if (script == null) { Console.WriteLine("UNMEASURED fan-curve.ps1: not found (pass --script <path>)"); unmeasured = true; }
            else
            {
                var res = RunScript(script, out var err);
                if (res == null) { Console.WriteLine("UNMEASURED fan-curve.ps1: " + err); unmeasured = true; }
                else foreach (var f in Fixtures)
                {
                    res.TryGetValue(f.Name, out var text);
                    var bad = text == null ? new List<string> { "no output" } : Grade(f, text); checks++;
                    if (bad.Count > 0) fails++;
                    Console.WriteLine((bad.Count == 0 ? "PASS" : "FAIL") + " script " + f.Name + ": " + (bad.Count > 0 ? string.Join("; ", bad) + " | " : "") + (string.IsNullOrEmpty(text) ? "(no why)" : text));
                }
            }
            Console.WriteLine($"RESULT checks={checks} fail={fails}" + (unmeasured ? " unmeasured=fan-curve.ps1" : ""));
            return fails > 0 ? 1 : unmeasured ? 2 : 0;
        }
    }
}
