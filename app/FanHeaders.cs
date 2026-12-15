// Per-header fan control (v1.1.0): the script's live status (fan-status.json), its detected profile (hardware.json) and
// the "headers" array of fan-curve.json, read and written here. fan-curve.ps1 owns the status and profile files; the
// app and any outside editor (the owner, an LLM) edit only "headers" in fan-curve.json, and the running script reads an
// edit again within one poll (hot reload). Every config write takes fan-curve.json.lock (ConfigLock), as the script does.
using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Threading;

namespace FanCurveApp
{
    public sealed class HeaderRow
    {
        public string Id = "", Name = "", Hw = "", Role = "", RoleWhy = "", Mode = "", Note = "";
        public bool Enabled;
        public double? Rpm, Pct, SourceTemp, SmoothTemp;
        // v1.1.1 (fan-curve.ps1 Get-HeaderHeld): the curve's percent at the source temp now, and why the percent set is not
        // it ("" = on the curve; smoothing, hysteresis, easing, stalled, no-temp) with the script's own words; a 1.1.0
        // script writes none of them (CurvePct null, Held and HeldWhy "")
        public double? CurvePct, PumpFixedPct;
        public string Held = "", HeldWhy = "";
        public double MinPct, MaxPct = 100;
        public string[] Source = new string[0];
        public List<double[]> Curve = new List<double[]>();
    }

    public sealed class TempRow { public string Key = "", Name = ""; public double Value; }

    // a temp's name for people: the known board, CPU and GPU sensors by their usual words (VRM MOS, PCH, PCIe x16, ...),
    // else the name the script wrote, else the key made readable ("board.vrmmos" is never shown as it is)
    public static class TempNames
    {
        static readonly Dictionary<string, string> Known = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase)
        {
            ["cpu"] = "CPU", ["gpu"] = "GPU", ["board"] = "Board",
            ["board.system"] = "System (board)", ["board.cpu"] = "CPU (board)", ["board.pch"] = "PCH", ["board.chipset"] = "Chipset",
            ["board.vrmmos"] = "VRM MOS", ["board.vsocmos"] = "VSoC MOS", ["board.pciex16"] = "PCIe x16", ["board.pciex4"] = "PCIe x4",
            ["board.pciex1"] = "PCIe x1", ["board.vrm"] = "VRM", ["board.m2"] = "M.2", ["board.temperature1"] = "Board sensor 1",
            ["cpu.coretctltdie"] = "CPU Tctl/Tdie", ["cpu.cputctl"] = "CPU Tctl", ["cpu.coretctl"] = "CPU Tctl", ["cpu.package"] = "CPU package",
            ["cpu.ccd1tdie"] = "CCD1", ["cpu.ccd2tdie"] = "CCD2", ["cpu.ccdsaverage"] = "CCDs average", ["cpu.ccdsmax"] = "CCDs max",
            ["cpu.coremax"] = "CPU core max", ["cpu.coreaverage"] = "CPU core average",
            ["gpu.gpucore"] = "GPU core", ["gpu.gpuhotspot"] = "GPU hot spot", ["gpu.gpumemoryjunction"] = "GPU memory junction", ["gpu.gpumemory"] = "GPU memory",
        };

        public static string Friendly(string key, string name)
        {
            key = key ?? ""; name = name ?? "";
            if (Known.TryGetValue(key, out var w)) return w;
            if (name.Length > 0 && !string.Equals(name, key, StringComparison.OrdinalIgnoreCase)) return name;
            // an unknown key: the part after the group, first letter up ("board.temperature3" -> "Temperature3 (board)")
            int dot = key.IndexOf('.');
            if (dot < 0) return key.Length > 0 ? char.ToUpperInvariant(key[0]) + key.Substring(1) : "Temp";
            string g = key.Substring(0, dot), rest = key.Substring(dot + 1);
            if (rest.Length == 0) return g.ToUpperInvariant();
            return char.ToUpperInvariant(rest[0]) + rest.Substring(1) + " (" + (g == "board" ? "board" : g.ToUpperInvariant()) + ")";
        }
    }

    // v1.2.2: one cooling health warning of fan-status.json / fan-auto.json "health" (the shared contract): id (stable per
    // condition, "<kind>:<target>"), kind (fan-wear, thermal, pump, learn-pinned), target (a fan header name, "cpu", or "fan"
    // on the laptop), message (one plain sentence), since (local time, yyyy-MM-ddTHH:mm:ss), level ("warn")
    public sealed class HealthItem
    {
        public string Id = "", Kind = "", Target = "", Message = "", Since = "", Level = "";
        public DateTime? SinceAt
        {
            get { return DateTime.TryParseExact(Since, "yyyy-MM-ddTHH:mm:ss", CultureInfo.InvariantCulture, DateTimeStyles.AssumeLocal, out var t) ? t : (DateTime?)null; }
        }
        // "health" of a status object: items with an id and a message only (anything else is skipped, never thrown)
        public static List<HealthItem> ParseAll(JsonElement o)
        {
            var list = new List<HealthItem>();
            if (!o.TryGetProperty("health", out var hs) || hs.ValueKind != JsonValueKind.Array) return list;
            foreach (var h in hs.EnumerateArray())
            {
                if (h.ValueKind != JsonValueKind.Object) continue;
                string S(string k) => h.TryGetProperty(k, out var v) && v.ValueKind == JsonValueKind.String ? v.GetString() : "";
                var it = new HealthItem { Id = S("id"), Kind = S("kind"), Target = S("target"), Message = S("message"), Since = S("since"), Level = S("level") };
                if (it.Id.Length > 0 && it.Message.Length > 0) list.Add(it);
            }
            return list;
        }
        public static List<HealthItem> ParseAll(string json)
        {
            try { using (var d = JsonDocument.Parse(json)) return ParseAll(d.RootElement); } catch { return new List<HealthItem>(); }
        }
    }

    public sealed class FanStatus    {
        public DateTime At;
        public string Backend = "";
        public bool DryRun;
        public List<HeaderRow> Headers = new List<HeaderRow>();
        public List<TempRow> Temps = new List<TempRow>();
        // v1.1.1: the CPU package power in watts (cpuPowerW, additive; absent or null = no sensor gives it)
        public double? CpuPowerW;
        // v1.2.2: the CPU clocks in MHz (cpuMHz = average effective core clock, cpuMaxMHz = the highest core clock; additive,
        // absent or null = no reading)
        public double? CpuMHz, CpuMaxMHz;
        // v1.2.2: the raised cooling health warnings ("health", additive; absent = none): fan-curve.ps1 Update-HealthItems
        public List<HealthItem> Health = new List<HealthItem>();
        // the script writes it every poll (3 s by default); older than this = the fan task is not running
        public const double StaleSec = 30;
        public bool Stale(DateTime now) => (now - At).TotalSeconds > StaleSec;
        // older than this = a file left by an earlier run, not a paused task: the dashboard ignores it (the single curve's
        // chart and Fan card show, as with no file), so an old per-header status never hides the curve that drives the fan
        public const double OldSec = 600;
        public bool Old(DateTime now) => (now - At).TotalSeconds > OldSec;

        public static string PathFor(string cfgPath) => Path.Combine(Path.GetDirectoryName(Path.GetFullPath(cfgPath)), "fan-status.json");
        public static string ProfilePathFor(string cfgPath) => Path.Combine(Path.GetDirectoryName(Path.GetFullPath(cfgPath)), "hardware.json");

        // null when the file is missing or unreadable (a PC with no board headers: a laptop, or LHM without admin)
        public static FanStatus Read(string cfgPath)
        {
            string p = PathFor(cfgPath);
            if (!File.Exists(p)) return null;
            string text = null;
            for (int i = 0; i < 3 && text == null; i++)
            {
                try { using (var fs = new FileStream(p, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete)) using (var r = new StreamReader(fs, Encoding.UTF8)) text = r.ReadToEnd(); }
                catch (IOException) { Thread.Sleep(30); }
                catch { return null; }
            }
            if (text == null) return null;
            try { return Parse(text); } catch { return null; }
        }

        public static FanStatus Parse(string json)
        {
            using (var d = JsonDocument.Parse(json, new JsonDocumentOptions { AllowTrailingCommas = true, CommentHandling = JsonCommentHandling.Skip }))
            {
                var o = d.RootElement; var s = new FanStatus();
                if (o.TryGetProperty("at", out var at) && at.ValueKind == JsonValueKind.String)
                    DateTime.TryParseExact(at.GetString(), "yyyy-MM-ddTHH:mm:ss", CultureInfo.InvariantCulture, DateTimeStyles.AssumeLocal, out s.At);
                s.Backend = Str(o, "backend"); s.CpuPowerW = Num(o, "cpuPowerW"); s.CpuMHz = Num(o, "cpuMHz"); s.CpuMaxMHz = Num(o, "cpuMaxMHz"); s.Health = HealthItem.ParseAll(o); s.DryRun = o.TryGetProperty("dryRun", out var dr) && dr.ValueKind == JsonValueKind.True;
                if (o.TryGetProperty("headers", out var hs) && hs.ValueKind == JsonValueKind.Array)
                    foreach (var h in hs.EnumerateArray())
                    {
                        var r = new HeaderRow
                        {
                            Id = Str(h, "id"), Name = Str(h, "name"), Hw = Str(h, "hw"), Role = Str(h, "role"), RoleWhy = Str(h, "roleWhy"),
                            Mode = Str(h, "mode"), Note = Str(h, "note"), Enabled = h.TryGetProperty("enabled", out var en) && en.ValueKind == JsonValueKind.True,
                            Rpm = Num(h, "rpm"), Pct = Num(h, "pct"), SourceTemp = Num(h, "sourceTemp"), SmoothTemp = Num(h, "smoothTemp"),
                            MinPct = Num(h, "minPct") ?? 0, MaxPct = Num(h, "maxPct") ?? 100,
                            CurvePct = Num(h, "curvePct"), Held = Str(h, "held"), HeldWhy = Str(h, "heldWhy"), PumpFixedPct = Num(h, "pumpFixedPct"),
                        };
                        if (h.TryGetProperty("source", out var src))
                            r.Source = src.ValueKind == JsonValueKind.Array ? src.EnumerateArray().Where(x => x.ValueKind == JsonValueKind.String).Select(x => x.GetString()).ToArray()
                                : src.ValueKind == JsonValueKind.String ? new[] { src.GetString() } : new string[0];
                        r.Curve = Points(h, "curve");
                        s.Headers.Add(r);
                    }
                if (o.TryGetProperty("temps", out var ts) && ts.ValueKind == JsonValueKind.Array)
                    foreach (var t in ts.EnumerateArray())
                    {
                        var v = Num(t, "value");
                        if (v != null) s.Temps.Add(new TempRow { Key = Str(t, "key"), Name = Str(t, "name"), Value = v.Value });
                    }
                return s;
            }
        }

        static string Str(JsonElement o, string k) => o.TryGetProperty(k, out var v) && v.ValueKind == JsonValueKind.String ? v.GetString() : "";
        static double? Num(JsonElement o, string k) => o.TryGetProperty(k, out var v) && v.ValueKind == JsonValueKind.Number ? v.GetDouble() : (double?)null;
        static List<double[]> Points(JsonElement o, string k)
        {
            var l = new List<double[]>();
            if (!o.TryGetProperty(k, out var a) || a.ValueKind != JsonValueKind.Array) return l;
            foreach (var p in a.EnumerateArray())
                if (p.ValueKind == JsonValueKind.Array && p.GetArrayLength() >= 2 && p[0].ValueKind == JsonValueKind.Number && p[1].ValueKind == JsonValueKind.Number)
                    l.Add(new[] { p[0].GetDouble(), p[1].GetDouble() });
            return l;
        }
    }

    // fan-curve.json.lock held open with no sharing while a writer reads, changes and replaces the config (the script's
    // Enter-ConfigLock is the same file and the same rule), deleted when released; re-entrant on one thread (a save that
    // holds it may call another writer that takes it too)
    public static class ConfigLock
    {
        [ThreadStatic] static Dictionary<string, int> held;

        sealed class Held : IDisposable
        {
            readonly string key; readonly FileStream fs; bool done;
            public Held(string key, FileStream fs) { this.key = key; this.fs = fs; }
            public void Dispose()
            {
                if (done) return;
                done = true;
                if (--held[key] == 0) { held.Remove(key); fs?.Dispose(); }
            }
        }

        public static IDisposable Take(string cfgPath, int waitMs = 5000)
        {
            string lp = Path.GetFullPath(cfgPath) + ".lock";
            held = held ?? new Dictionary<string, int>(StringComparer.OrdinalIgnoreCase);
            if (held.TryGetValue(lp, out int n) && n > 0) { held[lp] = n + 1; return new Held(lp, null); }
            var until = DateTime.UtcNow.AddMilliseconds(waitMs);
            FileStream fs0;
            while (true)
            {
                try { fs0 = new FileStream(lp, FileMode.OpenOrCreate, FileAccess.ReadWrite, FileShare.None, 1, FileOptions.DeleteOnClose); break; }
                catch (IOException) when (DateTime.UtcNow < until) { Thread.Sleep(100); }
                catch (UnauthorizedAccessException) when (DateTime.UtcNow < until) { Thread.Sleep(100); }
            }
            held[lp] = 1;
            return new Held(lp, fs0);
        }
    }

    // the "headers" array of fan-curve.json: one JSON object per header, unknown keys kept as they are
    public static class HeaderConfig
    {
        public static readonly string[] Roles = { "radiator", "case", "pump", "empty", "ignore" };
        static readonly JsonSerializerOptions Indented = new JsonSerializerOptions { WriteIndented = true };
        // plain JSON only, the rules fan-curve.ps1's ConvertFrom-Json holds: no comments, no trailing commas (a file the
        // app accepted and the script cannot read stops the fan task at its next start)
        public static readonly JsonDocumentOptions Strict = new JsonDocumentOptions { AllowTrailingCommas = false, CommentHandling = JsonCommentHandling.Disallow };
        static string NoBom(string s) => s.Length > 0 && s[0] == (char)0xFEFF ? s.Substring(1) : s;

        // PS 5.1 ConvertFrom-Json refuses an object with two keys that differ only in case ("role" and "Role");
        // System.Text.Json accepts it. First such key found anywhere in the tree, null = none
        public static string CaseDupKey(JsonElement e)
        {
            if (e.ValueKind == JsonValueKind.Object)
            {
                var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
                foreach (var p in e.EnumerateObject())
                {
                    if (!seen.Add(p.Name)) return p.Name;
                    var d = CaseDupKey(p.Value); if (d != null) return d;
                }
            }
            else if (e.ValueKind == JsonValueKind.Array)
                foreach (var x in e.EnumerateArray()) { var d = CaseDupKey(x); if (d != null) return d; }
            return null;
        }
        public static void ThrowOnCaseDup(string json)
        {
            using (var doc = JsonDocument.Parse(json, Strict))
            {
                var k = CaseDupKey(doc.RootElement);
                if (k != null) throw new JsonException("duplicate key \"" + k + "\" (keys differing only in case count as one; fan-curve.ps1 cannot load this file)");
            }
        }
        static JsonNode ParseStrict(string text) { var s = NoBom(text); ThrowOnCaseDup(s); return JsonNode.Parse(s, null, Strict); }

        public static List<JsonObject> Load(string cfgPath)
        {
            var l = new List<JsonObject>();
            var root = ParseStrict(File.ReadAllText(cfgPath));
            if (root is JsonObject o && o["headers"] is JsonArray a)
                foreach (var n in a) if (n is JsonObject h) l.Add((JsonObject)h.DeepClone());
            return l;
        }

        public static string Text(IEnumerable<JsonObject> headers) => new JsonArray(headers.Select(h => (JsonNode)h.DeepClone()).ToArray()).ToJsonString();

        public static string Match(JsonObject h) { try { return (h["match"] ?? h["name"])?.GetValue<string>() ?? ""; } catch { return ""; } }
        public static string Role(JsonObject h) { try { return (h["role"]?.GetValue<string>() ?? "").Trim().ToLowerInvariant(); } catch { return ""; } }
        public static double? Num(JsonObject h, string k) { try { var n = h[k]; return n == null ? (double?)null : n.GetValue<double>(); } catch { return null; } }
        public static bool Enabled(JsonObject h) { try { return h["enabled"]?.GetValue<bool>() ?? true; } catch { return true; } }
        public static string[] Source(JsonObject h)
        {
            var n = h["source"];
            if (n is JsonArray a) return a.Select(x => { try { return x?.GetValue<string>()?.Trim().ToLowerInvariant(); } catch { return null; } }).Where(x => !string.IsNullOrEmpty(x)).ToArray();
            try { var s = n?.GetValue<string>(); return string.IsNullOrWhiteSpace(s) ? new string[0] : new[] { s.Trim().ToLowerInvariant() }; } catch { return new string[0]; }
        }
        public static List<double[]> Curve(JsonObject h)
        {
            var l = new List<double[]>();
            if (h["curve"] is JsonArray a)
                foreach (var p in a)
                    if (p is JsonArray q && q.Count >= 2) { try { l.Add(new[] { q[0].GetValue<double>(), q[1].GetValue<double>() }); } catch { } }
            return l;
        }
        public static void SetCurve(JsonObject h, IEnumerable<double[]> pts) =>
            h["curve"] = new JsonArray(pts.Select(p => (JsonNode)new JsonArray(JsonValue.Create(Math.Round(p[0], 1)), JsonValue.Create(Math.Round(p[1], 1)))).ToArray());
        public static void SetSource(JsonObject h, IEnumerable<string> keys) => h["source"] = new JsonArray(keys.Select(k => (JsonNode)JsonValue.Create(k)).ToArray());

        // the rules the script holds (it clamps a bad value; the app refuses to save one): every reason, empty = valid
        public static List<string> Errors(JsonObject h)
        {
            var e = new List<string>();
            string n = Match(h);
            if (n.Length == 0) e.Add("a header needs \"match\" (its name, e.g. CPU Optional Fan)");
            string who = n.Length > 0 ? n + ": " : "";
            // the types, as the script checks them (Get-HeaderErrors): match and role strings, enabled true/false, source
            // a string or a list of strings
            foreach (var k in new[] { "match", "name", "role" }) if (h[k] != null && !IsKind(h[k], JsonValueKind.String)) e.Add(who + k + " must be a string");
            if (h["enabled"] != null && !IsKind(h["enabled"], JsonValueKind.True) && !IsKind(h["enabled"], JsonValueKind.False)) e.Add(who + "enabled must be true or false");
            var srcN = h["source"];
            if (srcN != null && !IsKind(srcN, JsonValueKind.String) && !(srcN is JsonArray sa && sa.All(x => x != null && IsKind(x, JsonValueKind.String)))) e.Add(who + "source must be a temp key or a list of temp keys");
            string role = Role(h);
            if (role.Length > 0 && !Roles.Contains(role)) e.Add(who + "role " + role + " is not one of " + string.Join(", ", Roles));
            // v1.1.1 pumpFixedPct (the script's Get-HeaderErrors, same rule): a whole percent 60..100, on a pump only
            if (h["pumpFixedPct"] != null)
            {
                var fv = Num(h, "pumpFixedPct");
                if (!IsNum(h["pumpFixedPct"]) || fv == null || fv.Value != Math.Floor(fv.Value)) e.Add(who + "pumpFixedPct must be a whole percent from 60 to 100");
                else if (fv.Value < 60 || fv.Value > 100) e.Add(who + "pumpFixedPct " + F(fv.Value) + "% is outside 60 to 100% (a pump is never run under 60%)");
                if (role != "pump") e.Add(who + "pumpFixedPct is for a pump only (role pump)");
            }
            if (role == "pump" || role == "empty" || role == "ignore") return e;
            var c = Curve(h);
            // every point exactly [temp, percent], two numbers (the script refuses the whole file on a bad point)
            if (h["curve"] != null && !(h["curve"] is JsonArray)) e.Add(who + "the curve must be a list of [temp, percent] points");
            else if (h["curve"] is JsonArray ca)
                for (int i = 0; i < ca.Count; i++)
                    if (!(ca[i] is JsonArray q) || q.Count != 2 || !IsNum(q[0]) || !IsNum(q[1])) e.Add($"{who}point {i + 1} is not [temp, percent] (two numbers)");
            if (h["curve"] != null && c.Count < 2) e.Add(who + "the curve needs at least 2 points");
            for (int i = 0; i < c.Count; i++)
            {
                if (c[i][0] < 0 || c[i][0] > 120) e.Add($"{who}point {i + 1}: {F(c[i][0])} C is outside 0 to 120 C");
                if (c[i][1] < 0 || c[i][1] > 100) e.Add($"{who}point {i + 1}: {F(c[i][1])}% is outside 0 to 100%");
                if (i > 0 && c[i][0] <= c[i - 1][0]) e.Add($"{who}point {i + 1}: {F(c[i][0])} C must be above point {i} ({F(c[i - 1][0])} C)");
                if (i > 0 && c[i][1] < c[i - 1][1]) e.Add($"{who}point {i + 1}: {F(c[i][1])}% is below point {i} ({F(c[i - 1][1])}%), the curve must not go down");
            }
            foreach (var k in new[] { "minPct", "maxPct", "emaAlpha", "hysteresisC", "stepDownPct" })
                if (h[k] != null && !IsNum(h[k])) e.Add(who + k + " is not a number");
            double mn = Num(h, "minPct") ?? 0, mx = Num(h, "maxPct") ?? 100;
            if (mn < 0 || mn > 100) e.Add(who + "min " + F(mn) + "% is outside 0 to 100%");
            if (mx < 0 || mx > 100) e.Add(who + "max " + F(mx) + "% is outside 0 to 100%");
            if (mn > mx) e.Add(who + "min " + F(mn) + "% is above max " + F(mx) + "%");
            var a = Num(h, "emaAlpha"); if (a != null && (a < 0.05 || a > 1)) e.Add(who + "smoothing " + F(a.Value) + " is outside 0.05 to 1");
            var hy = Num(h, "hysteresisC"); if (hy != null && (hy < 0 || hy > 20)) e.Add(who + "hysteresis " + F(hy.Value) + " C is outside 0 to 20 C");
            var sd = Num(h, "stepDownPct"); if (sd != null && (sd < 0.5 || sd > 100)) e.Add(who + "step down " + F(sd.Value) + "% is outside 0.5 to 100%");
            return e;
        }

        static string F(double v) => v.ToString("0.##", CultureInfo.InvariantCulture);
        static bool IsNum(JsonNode n) => n is JsonValue v && v.GetValueKind() == JsonValueKind.Number;
        static bool IsKind(JsonNode n, JsonValueKind k) => n is JsonValue v && v.GetValueKind() == k;

        // the "headers" array's shape, as the script reads it: a list (or absent); a null element is skipped (no entry),
        // any other element that is not an object is an error. Load drops such elements, so validate checks the file
        public static List<string> ShapeErrors(string cfgPath)
        {
            var e = new List<string>();
            var root = ParseStrict(File.ReadAllText(cfgPath)) as JsonObject;
            if (root == null) { e.Add("the config is not a JSON object"); return e; }
            var hs = root["headers"];
            if (hs == null) return e;
            if (!(hs is JsonArray a)) { e.Add("\"headers\" must be a list of header objects"); return e; }
            for (int i = 0; i < a.Count; i++) if (a[i] != null && !(a[i] is JsonObject)) e.Add($"header {i + 1} is not a JSON object");
            return e;
        }

        // saves the app's header edits under the lock as a three-way merge, never as a whole-array replace: "headers" is
        // re-read from disk now, and only the keys the app changed (headers vs baseline, the headers as the app loaded
        // them) are written onto the matching header on disk (by "match"); everything else on disk, an outside edit
        // made after the app loaded (the owner, an LLM) included, is kept. A key changed on both sides takes the app's
        // value (the owner's last click). The merged result is checked again; the old bytes kept as fan-curve.json.bak,
        // the new file written to a temp file and moved over it. null = saved, else why not.
        public static string Save(string cfgPath, IList<JsonObject> headers, IList<JsonObject> baseline = null)
        {
            var errs = headers.SelectMany(Errors).ToList();
            if (errs.Count > 0) return string.Join("\n", errs);
            using (ConfigLock.Take(cfgPath))
            {
                var bytes = File.ReadAllBytes(cfgPath);
                var root = ParseStrict(Encoding.UTF8.GetString(bytes)) as JsonObject;
                if (root == null) return "the config has no top-level object";
                var disk = new List<JsonObject>();
                if (root["headers"] is JsonArray da) foreach (var n in da) if (n is JsonObject h) disk.Add((JsonObject)h.DeepClone());
                var merged = Merge(disk, headers, baseline ?? new List<JsonObject>());
                var merr = merged.SelectMany(Errors).ToList();
                if (merr.Count > 0) return "the headers on disk changed since they were loaded and the merge is not valid (Revert loads them):\n" + string.Join("\n", merr);
                root["headers"] = new JsonArray(merged.Select(h => (JsonNode)h.DeepClone()).ToArray());
                File.WriteAllBytes(cfgPath + ".bak", bytes);
                var tmp = cfgPath + "." + Environment.ProcessId + ".tmp";
                File.WriteAllText(tmp, root.ToJsonString(Indented), new UTF8Encoding(false));
                File.Move(tmp, cfgPath, true);
            }
            return null;
        }

        // disk + (edited - baseline), per header by "match" (case-insensitive), per key; a header the app changed that is
        // gone from disk is added back whole, a header the app did not change is left exactly as on disk
        public static List<JsonObject> Merge(IList<JsonObject> disk, IList<JsonObject> edited, IList<JsonObject> baseline)
        {
            var outList = disk.Select(h => (JsonObject)h.DeepClone()).ToList();
            JsonObject Find(IEnumerable<JsonObject> l, string m) => l.FirstOrDefault(x => string.Equals(Match(x), m, StringComparison.OrdinalIgnoreCase));
            foreach (var ed in edited)
            {
                string m = Match(ed);
                var bs = Find(baseline, m);
                var keys = new HashSet<string>(ed.Select(kv => kv.Key));
                if (bs != null) foreach (var kv in bs) keys.Add(kv.Key);
                var changed = keys.Where(k => bs == null || !JsonNode.DeepEquals(ed[k], bs[k])).ToList();
                if (changed.Count == 0) continue;
                var dk = Find(outList, m);
                if (dk == null) { outList.Add((JsonObject)ed.DeepClone()); continue; }
                foreach (var k in changed)
                {
                    if (ed[k] == null) dk.Remove(k);
                    else dk[k] = ed[k].DeepClone();
                }
            }
            return outList;
        }
        // --headers [show|validate] [--config <json>]: the status the script wrote and the config's headers, as JSON (show),
        // or the config's headers checked against the rules above (validate: exit 0 valid, 1 invalid)
        public static int Cli(string[] args, string cfg)
        {
            string verb = args.Length > 1 && !args[1].StartsWith("--", StringComparison.Ordinal) ? args[1] : "show";
            List<JsonObject> hs;
            try { hs = Load(cfg); }
            catch (JsonException ex) when (verb == "validate")
            {
                // not plain JSON (a comment, a trailing comma): the script cannot read it either, so it is invalid
                Console.WriteLine("invalid: not plain JSON (no comments, no trailing commas): " + ex.Message);
                Console.WriteLine("headers 0, errors 1");
                return 1;
            }
            catch (Exception ex) { Console.Error.WriteLine("cannot read " + cfg + ": " + ex.Message); return verb == "validate" ? 1 : 2; }
            if (verb == "validate")
            {
                var errs = ShapeErrors(cfg).Concat(hs.SelectMany(Errors)).ToList();
                foreach (var e in errs) Console.WriteLine("invalid: " + e);
                Console.WriteLine($"headers {hs.Count}, errors {errs.Count}");
                return errs.Count == 0 ? 0 : 1;
            }
            if (verb != "show") { Console.Error.WriteLine("--headers show|validate"); return 2; }
            JsonNode status = null;
            try { if (File.Exists(FanStatus.PathFor(cfg))) status = JsonNode.Parse(NoBom(File.ReadAllText(FanStatus.PathFor(cfg)))); } catch { }
            var o = new JsonObject
            {
                ["config"] = Path.GetFullPath(cfg),
                ["status"] = status,
                ["headers"] = new JsonArray(hs.Select(h => (JsonNode)h.DeepClone()).ToArray()),
            };
            Console.WriteLine(o.ToJsonString(Indented));
            return 0;
        }
    }
}
