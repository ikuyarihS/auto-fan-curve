using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text;
using System.Text.Json;
using System.Text.RegularExpressions;

namespace FanCurveApp
{
    // State "" = a curve reading; "exit" / "fallback" = a later "exit: set N rpm" / "fallback N rpm" line set the fan
    // State "monitor" = a monitor-only line ("target=N monitor-only"): nothing was written, Rpm is the fan rpm read back
    // ("fan=N") or "-", Target the curve target; an lhm line's "fan=N" (read back) wins over its "-> N rpm" (the target)
    public sealed class Reading { public string Time = "", Cpu = "", Gpu = "", Avg = "", Rpm = "", Line = "", State = "", Target = ""; }

    // The CPU temp source the script reports: the last "cpu source: X (was Y)" line, and the preference and HWiNFO flag
    // of the last "start ... cpuSource=X hwinfo=Y" line (Now is "" between a start line and its first source line).
    public sealed class SourceInfo
    {
        public string Now = "", At = "", Was = "", Pref = "", HwInfo = "", StartedAt = "";
        // the fan backend of the last "fan backend: <name> (<why>)" line since the last start: razer, lhm, none (monitor-only)
        public string Backend = "", BackendWhy = "";
        public bool Stopped;                       // an "exit: set N rpm" line came after the last start
        public SourceInfo Copy() => (SourceInfo)MemberwiseClone();
    }

    public sealed class LiveView
    {
        public Reading Reading;                    // null when the log has no reading line yet
        public string LastLine = "";
        public List<string> Watch = new List<string>();
        public string LogPath = "", WatchPath = "";
        public SourceInfo Source = new SourceInfo();
    }

    // Reads the tail of fan-curve.log ("<ts> cpu=N gpu=N avg=N -> RPM rpm") and of the cpu-watch log, sharing the files
    // with the running script (FileShare.ReadWrite), never locking them.
    public static class LogTail
    {
        static readonly Regex Rx = new Regex(
            @"^(?<ts>.*?)\s*cpu=(?<cpu>\S*) gpu=(?<gpu>\S*) avg=(?<avg>[\d.,]+) (?:-> (?<rpm>\d+) rpm|target=(?<rpm>\d+) unchanged|target=(?<target>\d+) (?<mon>monitor-only))(?: fan=(?<fan>\d+|-))?",
            RegexOptions.Compiled);
        static readonly Regex FanSetRx = new Regex(
            @"^(?<ts>\S+ \S+) (?:(?<exit>exit): set (?<rpm>\d+) rpm|fallback (?<rpm>\d+) rpm)\s*$", RegexOptions.Compiled);
        static readonly Regex SourceRx = new Regex(
            @"^(?<ts>\S+ \S+) cpu source: (?<src>\S+)(?: \(was (?<was>[^)]*)\))?", RegexOptions.Compiled);
        static readonly Regex BackendRx = new Regex(
            @"^(?<ts>\S+ \S+) fan backend: (?<name>\S+)(?: \((?<why>.*)\))?\s*$", RegexOptions.Compiled);
        static readonly Regex StartRx = new Regex(
            @"^(?<ts>\S+ \S+) start pid=\d+ .*?cpuSource=(?<pref>\S*) hwinfo=(?<hw>\S+)", RegexOptions.Compiled);

        // fan-curve.ps1 writes the log with Add-Content -Encoding utf8 (PowerShell 5.1: a BOM at the start of each new file)
        static string Clean(string l) => l.TrimEnd('\r').TrimStart('﻿');

        public static List<string> Tail(string path, int maxLines, int maxBytes = 65536)
        {
            var empty = new List<string>();
            if (!File.Exists(path)) return empty;
            using (var fs = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete))
            {
                long start = Math.Max(0, fs.Length - maxBytes);
                fs.Seek(start, SeekOrigin.Begin);
                var buf = new byte[fs.Length - start];
                int read = 0;
                while (read < buf.Length) { int n = fs.Read(buf, read, buf.Length - read); if (n <= 0) break; read += n; }
                var lines = Encoding.UTF8.GetString(buf, 0, read).Split('\n').Select(Clean).ToList();
                if (start > 0 && lines.Count > 0) lines.RemoveAt(0);   // first line is cut
                lines = lines.Where(l => l.Trim().Length > 0).ToList();
                return lines.Skip(Math.Max(0, lines.Count - maxLines)).ToList();
            }
        }

        // the newest reading; an exit or fallback line after it sets the fan to another rpm, so that rpm wins
        public static Reading Latest(IList<string> lines)
        {
            Match set = null; string setLine = null;
            for (int i = lines.Count - 1; i >= 0; i--)
            {
                string line = Clean(lines[i]);
                if (set == null)
                {
                    var f = FanSetRx.Match(line);
                    if (f.Success) { set = f; setLine = line; continue; }
                }
                var m = Rx.Match(line);
                if (!m.Success) continue;
                var r = new Reading
                {
                    Time = m.Groups["ts"].Value.Trim(), Cpu = m.Groups["cpu"].Value, Gpu = m.Groups["gpu"].Value,
                    Avg = m.Groups["avg"].Value, Rpm = m.Groups["rpm"].Value, Line = line,
                };
                if (m.Groups["mon"].Success) { r.State = "monitor"; r.Target = m.Groups["target"].Value; r.Rpm = "-"; }
                else r.Target = r.Rpm;
                if (m.Groups["fan"].Success) r.Rpm = m.Groups["fan"].Value;
                if (set != null) { r.Rpm = set.Groups["rpm"].Value; r.Time = set.Groups["ts"].Value; r.Line = setLine; r.State = set.Groups["exit"].Success ? "exit" : "fallback"; }
                return r;
            }
            if (set == null) return null;
            return new Reading
            {
                Time = set.Groups["ts"].Value, Cpu = "-", Gpu = "-", Avg = "-", Rpm = set.Groups["rpm"].Value, Line = setLine,
                State = set.Groups["exit"].Success ? "exit" : "fallback",
            };
        }

        // ---- CPU source: the script logs it only on start and on a change, so the whole log (rotated at 1 MB to .1) is
        // scanned once, then only the bytes appended since the last read (offset cached per log path) ----
        sealed class SourceCache { public long Offset = -1; public SourceInfo Info = new SourceInfo(); }
        static readonly Dictionary<string, SourceCache> caches = new Dictionary<string, SourceCache>(StringComparer.OrdinalIgnoreCase);
        static readonly object gate = new object();
        const int MaxScanBytes = 4 << 20;

        public static SourceInfo Source(string logPath)
        {
            lock (gate)
            {
                string key = Path.GetFullPath(logPath);
                if (!caches.TryGetValue(key, out var c)) caches[key] = c = new SourceCache();
                long len = File.Exists(logPath) ? new FileInfo(logPath).Length : 0;
                if (c.Offset < 0 || len < c.Offset)
                {
                    // first read, or the log was rotated or replaced: the previous file holds what came before
                    c.Info = new SourceInfo(); c.Offset = 0;
                    if (File.Exists(logPath + ".1")) Scan(logPath + ".1", 0, c.Info);
                }
                if (len > c.Offset) c.Offset = Scan(logPath, c.Offset, c.Info);
                return c.Info.Copy();
            }
        }

        // applies the complete lines from byte offset `from` on; returns the offset after the last complete line
        static long Scan(string path, long from, SourceInfo s)
        {
            using (var fs = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete))
            {
                long len = fs.Length;
                if (len - from > MaxScanBytes) from = len - MaxScanBytes;
                if (len <= from) return from;
                fs.Seek(from, SeekOrigin.Begin);
                var buf = new byte[len - from];
                int read = 0;
                while (read < buf.Length) { int n = fs.Read(buf, read, buf.Length - read); if (n <= 0) break; read += n; }
                int last = Array.LastIndexOf(buf, (byte)'\n', Math.Max(0, read - 1));
                if (read == 0 || last < 0) return from;
                foreach (var raw in Encoding.UTF8.GetString(buf, 0, last + 1).Split('\n')) Apply(Clean(raw), s);
                return from + last + 1;
            }
        }

        static void Apply(string line, SourceInfo s)
        {
            Match m;
            if ((m = SourceRx.Match(line)).Success)
            { s.Now = m.Groups["src"].Value; s.At = m.Groups["ts"].Value; s.Was = m.Groups["was"].Value; s.Stopped = false; }
            else if ((m = StartRx.Match(line)).Success)
            {
                s.Pref = m.Groups["pref"].Value; s.HwInfo = m.Groups["hw"].Value; s.StartedAt = m.Groups["ts"].Value;
                s.Now = ""; s.At = ""; s.Was = ""; s.Stopped = false; s.Backend = ""; s.BackendWhy = "";
            }
            else if ((m = BackendRx.Match(line)).Success) { s.Backend = m.Groups["name"].Value; s.BackendWhy = m.Groups["why"].Value; }
            else if ((m = FanSetRx.Match(line)).Success && m.Groups["exit"].Success) s.Stopped = true;
        }

        // readable name of a source id, for the window; the older CPU sources an existing config may still name are shown
        // neutrally (the window names no third-party tool), as the CPU temp source combo does
        public static string SourceLabel(string id)
        {
            switch ((id ?? "").ToLowerInvariant())
            {
                case "throttlestop": return "older source (log file)";
                case "hwinfo": return "older source (shared memory)";
                case "lhm": return "LibreHardwareMonitor";
                case "gpu-only": return "none, GPU temp only";
                default: return id ?? "";
            }
        }

        public static string WatchLogName(string cfgPath)
        {
            try
            {
                using (var d = JsonDocument.Parse(File.ReadAllText(cfgPath)))
                {
                    if (d.RootElement.TryGetProperty("cpuWatch", out var w) && w.ValueKind == JsonValueKind.Object &&
                        w.TryGetProperty("log", out var l) && l.ValueKind == JsonValueKind.String && l.GetString().Length > 0)
                        return l.GetString();
                }
            }
            catch { }
            return "cpu-watch.log";
        }

        public static LiveView Read(string cfgPath, int watchLines = 8)
        {
            string dir = Path.GetDirectoryName(Path.GetFullPath(cfgPath));
            var v = new LiveView { LogPath = Path.Combine(dir, "fan-curve.log"), WatchPath = Path.Combine(dir, WatchLogName(cfgPath)) };
            var lines = Tail(v.LogPath, 400);
            v.Reading = Latest(lines);
            v.LastLine = lines.Count > 0 ? lines[lines.Count - 1] : "";
            v.Watch = Tail(v.WatchPath, watchLines);
            v.Source = Source(v.LogPath);
            return v;
        }
    }
}
