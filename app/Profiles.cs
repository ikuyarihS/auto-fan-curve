// v1.2.0 profiles (Quiet / Balanced / Cool / Game and the owner's own), switching and what the automation does: the app's
// side of fan-curve.ps1's profile layer. fan-curve.json "profiles" / "profile" / "autoProfile" hold the definitions (the
// script reads them again within one poll); fan-control.json holds the owner's live choices (pin a profile, pin a fan,
// learning on or off, reset learning); fan-auto.json is the script's report (the active profile and why, the ceiling,
// the learning per fan). app/README.md, "Profiles and smart control".
using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace FanCurveApp
{
    public static class Profiles
    {
        static readonly CultureInfo Inv = CultureInfo.InvariantCulture;
        static readonly JsonSerializerOptions Indented = new JsonSerializerOptions { WriteIndented = true };
        public static readonly string[] BuiltInNames = { "Quiet", "Balanced", "Cool", "Game" };
        // the same values as fan-curve.ps1 Get-BuiltInProfiles and Get-DefaultAutoRules (tests/smart.tests.ps1 compares them)
        static readonly Dictionary<string, string> BuiltInJson = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase)
        {
            ["Quiet"] = "{\"cpuTargetC\":85,\"gpuTargetC\":80,\"boardTargetC\":60,\"learnUpPct\":10,\"learnDownPct\":15,\"radiator\":{\"shiftC\":5,\"offsetPct\":-5,\"maxPct\":75},\"case\":{\"shiftC\":5,\"offsetPct\":-10,\"maxPct\":70},\"laptop\":{\"shiftC\":5,\"offsetRpm\":-300,\"maxRpm\":4200}}",
            ["Balanced"] = "{\"cpuTargetC\":75,\"gpuTargetC\":78,\"boardTargetC\":55,\"learnUpPct\":10,\"learnDownPct\":10}",
            ["Cool"] = "{\"cpuTargetC\":75,\"gpuTargetC\":70,\"boardTargetC\":50,\"learnUpPct\":20,\"learnDownPct\":5,\"radiator\":{\"shiftC\":-5,\"offsetPct\":10,\"minPct\":45},\"case\":{\"shiftC\":-5,\"offsetPct\":10,\"minPct\":45},\"pump\":{\"fixedPct\":100},\"laptop\":{\"shiftC\":-5,\"offsetRpm\":400}}",
            ["Game"] = "{\"cpuTargetC\":75,\"gpuTargetC\":75,\"boardTargetC\":55,\"learnUpPct\":15,\"learnDownPct\":5,\"radiator\":{\"shiftC\":-3,\"offsetPct\":5,\"minPct\":50},\"case\":{\"shiftC\":-3,\"offsetPct\":5,\"minPct\":55},\"pump\":{\"fixedPct\":100},\"laptop\":{\"offsetRpm\":200,\"minRpm\":3500}}",
        };
        // v1.2.1: Heroes of the Storm added; the twin of fan-curve.ps1 Get-DefaultAutoRules (smart.tests.ps1 compares them)
        public static readonly string[] DefaultGameProcesses = { "PathOfExile*", "cs2", "dota2", "VALORANT-Win64-Shipping", "FortniteClient-Win64-Shipping", "r5apex*", "eldenring", "Cyberpunk2077", "bg3*", "GTA5", "RDR2", "witcher3", "Overwatch", "Diablo IV", "helldivers2", "HeroesOfTheStorm_x64", "HeroesOfTheStorm" };
        public const double DefaultGpuLoadPct = 85, DefaultHoldSec = 60, DefaultCeilingC = 85, DefaultGpuCeilingC = 87;
        public static JsonObject BuiltIn(string name) => BuiltInJson.TryGetValue(name ?? "", out var j) ? (JsonObject)JsonNode.Parse(j) : null;
        public static bool IsBuiltIn(string name) => BuiltInJson.ContainsKey((name ?? "").Trim());

        static string Dir(string cfg) => Path.GetDirectoryName(Path.GetFullPath(cfg));
        public static string ControlPath(string cfg) => Path.Combine(Dir(cfg), "fan-control.json");
        public static string AutoPath(string cfg) => Path.Combine(Dir(cfg), "fan-auto.json");
        public static string LearnPath(string cfg) => Path.Combine(Dir(cfg), "fan-learn.json");
        public static string ThermalPath(string cfg) => Path.Combine(Dir(cfg), "thermal-log.csv");

        public sealed class Entry { public string Name = ""; public JsonObject Body; public bool BuiltIn, Overridden; }
        public sealed class Set
        {
            public List<Entry> List = new List<Entry>();
            public string Default = "Balanced";
            public bool AutoOn = true;
            public List<string> Processes = DefaultGameProcesses.ToList();
            public string AutoProfile = "Game";
            public double GpuLoadPct = DefaultGpuLoadPct, HoldSec = DefaultHoldSec;
            public bool Learning = true;
            public double CeilingC = DefaultCeilingC, GpuCeilingC = DefaultGpuCeilingC;
            // the file is there but could not be read (locked, not JSON): the list is only the built-ins
            public bool Unreadable;
            public string Find(string n) => List.FirstOrDefault(e => string.Equals(e.Name, (n ?? "").Trim(), StringComparison.OrdinalIgnoreCase))?.Name;
            public Entry Get(string n) => List.FirstOrDefault(e => string.Equals(e.Name, (n ?? "").Trim(), StringComparison.OrdinalIgnoreCase));
        }

        static JsonObject ReadRoot(string cfgPath)
        {
            try
            {
                var t = File.ReadAllText(cfgPath, Encoding.UTF8);
                if (t.Length > 0 && t[0] == (char)0xFEFF) t = t.Substring(1);
                return JsonNode.Parse(t) as JsonObject;
            }
            catch { return null; }
        }
        static double? Num(JsonNode n) { try { return n is JsonValue v && v.GetValueKind() == JsonValueKind.Number ? v.GetValue<double>() : (double?)null; } catch { return null; } }
        static bool? Bool(JsonNode n) { try { return n is JsonValue v && (v.GetValueKind() == JsonValueKind.True || v.GetValueKind() == JsonValueKind.False) ? v.GetValue<bool>() : (bool?)null; } catch { return null; } }
        static string Str(JsonNode n) { try { return n is JsonValue v && v.GetValueKind() == JsonValueKind.String ? v.GetValue<string>() : null; } catch { return null; } }

        // the profiles as the script reads them: the built-ins in order, a config entry with a built-in's name (any case)
        // replacing it, every other config entry added after them
        public static Set Load(string cfgPath)
        {
            var s = new Set();
            foreach (var n in BuiltInNames) s.List.Add(new Entry { Name = n, Body = BuiltIn(n), BuiltIn = true });
            var root = ReadRoot(cfgPath);
            if (root == null) { s.Unreadable = File.Exists(cfgPath); return s; }
            if (root[KeyOf(root, "profiles")] is JsonObject ps)
                foreach (var kv in ps)
                {
                    var nm = (kv.Key ?? "").Trim();
                    if (nm.Length == 0 || !(kv.Value is JsonObject raw)) continue;
                    var body = (JsonObject)raw.DeepClone();
                    // the script reads "cputargetc" too: one name for it here, so no second spelling is ever added
                    var ck = KeyOf(body, CpuTargetKey);
                    if (ck != CpuTargetKey) { var cv = body[ck]?.DeepClone(); body.Remove(ck); body[CpuTargetKey] = cv; }
                    var e = s.Get(nm);
                    if (e != null) { e.Body = body; e.Overridden = true; }
                    else s.List.Add(new Entry { Name = nm, Body = body });
                }
            s.Default = s.Find(Str(root["profile"])) ?? "Balanced";
            s.Learning = Bool(root["learning"]) ?? true;
            s.CeilingC = Clamp(Num(root["hardCeilingC"]) ?? DefaultCeilingC, 60, 100);
            s.GpuCeilingC = Clamp(Num(root["gpuCeilingC"]) ?? DefaultGpuCeilingC, 60, 100);
            if (root["autoProfile"] is JsonObject a)
            {
                s.AutoOn = Bool(a["enabled"]) ?? true;
                s.HoldSec = Clamp(Num(a["holdSec"]) ?? DefaultHoldSec, 0, 3600);
                if (a["rules"] is JsonArray rs)
                {
                    var r0 = rs.OfType<JsonObject>().FirstOrDefault();
                    s.Processes = new List<string>(); s.GpuLoadPct = 0; s.AutoProfile = "";
                    if (r0 != null)
                    {
                        s.AutoProfile = s.Find(Str(r0["profile"])) ?? "";
                        if (r0["processes"] is JsonArray pa) s.Processes = pa.Select(Str).Where(x => !string.IsNullOrWhiteSpace(x)).Select(x => x.Trim()).ToList();
                        s.GpuLoadPct = Num(r0["gpuLoadPct"]) ?? 0;
                    }
                }
            }
            return s;
        }
        const string CpuTargetKey = "cpuTargetC";
        // the object's own spelling of a key (fan-curve.ps1 reads keys in any case), the plain name when it has none
        static string KeyOf(JsonObject o, string key) => o.Select(kv => kv.Key).FirstOrDefault(k => string.Equals(k, key, StringComparison.OrdinalIgnoreCase)) ?? key;
        // the CPU target a profile runs with (clamped, 75 when it names none), as the script holds it
        public static double CpuTarget(Entry e) => Num(Normalize(e?.Name, e?.Body)[CpuTargetKey]) ?? 75;
        static double Clamp(double v, double lo, double hi) => Math.Max(lo, Math.Min(hi, v));

        // a profile body's rule breaks, empty = valid. The script holds every number inside its range and ignores a bad curve;
        // the app refuses them, so what is saved is what runs
        public static readonly (string Key, double Lo, double Hi, string Unit)[] TopRanges =
        {
            ("cpuTargetC", 40, 95, " C"), ("gpuTargetC", 40, 95, " C"), ("boardTargetC", 30, 90, " C"), ("learnUpPct", 0, 50, "%"), ("learnDownPct", 0, 50, "%"),
        };
        public static readonly (string Key, double Lo, double Hi, string Unit)[] PctRanges = { ("shiftC", -20, 20, " C"), ("offsetPct", -50, 50, "%"), ("minPct", 0, 100, "%"), ("maxPct", 0, 100, "%") };
        public static readonly (string Key, double Lo, double Hi, string Unit)[] RpmRanges = { ("shiftC", -20, 20, " C"), ("offsetRpm", -3000, 3000, " rpm"), ("minRpm", 500, 10000, " rpm"), ("maxRpm", 500, 10000, " rpm") };
        public static List<string> NameErrors(string name, Set set, bool isNew)
        {
            var e = new List<string>();
            var n = (name ?? "").Trim();
            if (n.Length == 0) e.Add("a profile needs a name");
            else if (n.Length > 32) e.Add("a profile name is 32 characters at most");
            else if (n.Any(ch => !(char.IsLetterOrDigit(ch) || ch == ' ' || ch == '-' || ch == '_'))) e.Add("a profile name takes letters, digits, spaces, - and _ only");
            else if (string.Equals(n, "auto", StringComparison.OrdinalIgnoreCase)) e.Add("Auto is the automatic switching, not a profile name");
            else if (isNew && set != null && set.Find(n) != null) e.Add($"there is a profile named {set.Find(n)} already");
            return e;
        }
        public static List<string> Errors(JsonObject p)
        {
            var e = new List<string>();
            if (p == null) { e.Add("a profile is a JSON object"); return e; }
            void Range(JsonObject o, string where, (string Key, double Lo, double Hi, string Unit)[] rs)
            {
                foreach (var r in rs)
                {
                    var n = o[r.Key];
                    if (n == null) continue;
                    var v = Num(n);
                    if (v == null) { e.Add($"{where}{r.Key} is not a number"); continue; }
                    if (v < r.Lo || v > r.Hi) e.Add($"{where}{r.Key} {Shown.Short(v.Value)}{r.Unit} is outside {Shown.Short(r.Lo)} to {Shown.Short(r.Hi)}{r.Unit}");
                }
            }
            Range(p, "", TopRanges);
            if (p["learn"] != null && Bool(p["learn"]) == null) e.Add("learn must be true or false");
            foreach (var role in new[] { "radiator", "case", "laptop" })
            {
                if (p[role] == null) continue;
                if (!(p[role] is JsonObject ro)) { e.Add(role + " must be a JSON object"); continue; }
                bool rpm = role == "laptop";
                Range(ro, role + " ", rpm ? RpmRanges : PctRanges);
                string lo = rpm ? "minRpm" : "minPct", hi = rpm ? "maxRpm" : "maxPct";
                if (Num(ro[lo]) is double a && Num(ro[hi]) is double b && a > b) e.Add($"{role} {lo} {Shown.Short(a)} is above {hi} {Shown.Short(b)}");
                if (ro["curve"] != null && CurveOf(ro["curve"], rpm ? 500 : 0, rpm ? 10000 : 100) == null)
                    e.Add($"{role} curve: 2 to 16 [temp, value] points, temps 0 to 120 C rising, values {(rpm ? "500 to 10000 rpm" : "0 to 100%")} never falling");
            }
            if (p["pump"] != null)
            {
                var po = p["pump"] as JsonObject;
                var fx = po != null ? Num(po["fixedPct"]) : null;
                if (po == null) e.Add("pump must be a JSON object");
                else if (po["fixedPct"] != null && (fx == null || fx != Math.Floor(fx.Value) || fx < 60 || fx > 100)) e.Add("pump fixedPct must be a whole percent from 60 to 100 (a pump is never run under 60%)");
            }
            return e;
        }
        static List<double[]> CurveOf(JsonNode n, double lo, double hi)
        {
            if (!(n is JsonArray a) || a.Count < 2 || a.Count > 16) return null;
            var pts = new List<double[]>();
            foreach (var p in a)
            {
                if (!(p is JsonArray q) || q.Count != 2 || !(Num(q[0]) is double t) || !(Num(q[1]) is double v)) return null;
                if (t < 0 || t > 120 || v < lo || v > hi) return null;
                if (pts.Count > 0 && (t <= pts[^1][0] || v < pts[^1][1])) return null;
                pts.Add(new[] { t, v });
            }
            return pts;
        }

        // the profile as fan-curve.ps1 ConvertTo-Profile holds it (every number clamped, defaults filled): what runs
        public static JsonObject Normalize(string name, JsonObject p)
        {
            double N(JsonObject o, string k, double def, double lo, double hi) => o != null && Num(o[k]) is double v ? Clamp(v, lo, hi) : def;
            JsonNode NN(JsonObject o, string k, double lo, double hi) => o != null && Num(o[k]) is double v ? JsonValue.Create(Clamp(v, lo, hi)) : null;
            JsonNode Curve(JsonObject o, double lo, double hi) { var c = o == null ? null : CurveOf(o["curve"], lo, hi); return c == null ? null : new JsonArray(c.Select(x => (JsonNode)new JsonArray(JsonValue.Create(x[0]), JsonValue.Create(x[1]))).ToArray()); }
            JsonObject Role(JsonObject o, bool rpm) => new JsonObject
            {
                ["shiftC"] = N(o, "shiftC", 0, -20, 20), ["offset"] = rpm ? N(o, "offsetRpm", 0, -3000, 3000) : N(o, "offsetPct", 0, -50, 50),
                ["min"] = rpm ? NN(o, "minRpm", 500, 10000) : NN(o, "minPct", 0, 100), ["max"] = rpm ? NN(o, "maxRpm", 500, 10000) : NN(o, "maxPct", 0, 100),
                ["curve"] = Curve(o, rpm ? 500 : 0, rpm ? 10000 : 100),
            };
            int? fx = null;
            if (p?["pump"] is JsonObject po && Num(po["fixedPct"]) is double f && f == Math.Floor(f) && f >= 60 && f <= 100) fx = (int)f;
            return new JsonObject
            {
                ["name"] = name, ["cpuTargetC"] = N(p, "cpuTargetC", 75, 40, 95), ["gpuTargetC"] = N(p, "gpuTargetC", 78, 40, 95), ["boardTargetC"] = N(p, "boardTargetC", 55, 30, 90),
                ["learn"] = p?["learn"] == null || Bool(p["learn"]) == true, ["learnUpPct"] = N(p, "learnUpPct", 10, 0, 50), ["learnDownPct"] = N(p, "learnDownPct", 10, 0, 50),
                ["radiator"] = Role(p?["radiator"] as JsonObject, false), ["case"] = Role(p?["case"] as JsonObject, false), ["laptop"] = Role(p?["laptop"] as JsonObject, true),
                ["pumpFixedPct"] = fx,
            };
        }

        // fan-curve.json changed under the config lock (the script and the app's other saves take the same lock), the old bytes
        // kept as fan-curve.json.bak, written to a temp file and moved over it; null = saved, else why not
        public static string Edit(string cfgPath, Func<JsonObject, string> edit, Func<Exception, string> say = null, int waitMs = 5000)
        {
            string tmp = null;
            try
            {
                using (ConfigLock.Take(cfgPath, waitMs))
                {
                    var bytes = File.ReadAllBytes(cfgPath);
                    var text = Encoding.UTF8.GetString(bytes, ConfigStore.BomLength(bytes), bytes.Length - ConfigStore.BomLength(bytes));
                    HeaderConfig.ThrowOnCaseDup(text);
                    if (!(JsonNode.Parse(text, null, HeaderConfig.Strict) is JsonObject root)) return "the config has no top-level object";
                    var why = edit(root);
                    if (why != null) return why;
                    File.WriteAllBytes(cfgPath + ".bak", bytes);
                    tmp = cfgPath + "." + Environment.ProcessId + ".tmp";
                    File.WriteAllText(tmp, root.ToJsonString(Indented), new UTF8Encoding(false));
                    File.Move(tmp, cfgPath, true);
                }
                return null;
            }
            catch (Exception ex)
            {
                try { if (tmp != null) File.Delete(tmp); } catch { }
                return say == null ? ex.Message : say(ex);
            }
        }
        // the dashboard's "Keep CPU under": cpuTargetC of one profile, every other key and value of the file kept. A built-in
        // with no entry in the file gets its whole built-in body with it (an entry replaces the built-in, so the key alone
        // would drop its shifts, limits and learn bounds). The value the profile has already writes nothing. null = saved or
        // nothing to save, else why not, in plain words
        const string Same = "\u0001same";
        public static string SaveCpuTarget(string cfgPath, string name, double v)
        {
            v = Math.Round(Clamp(v, TopRanges[0].Lo, TopRanges[0].Hi), 6);
            var why = Edit(cfgPath, root =>
            {
                var pk = KeyOf(root, "profiles");
                var ps = root[pk] as JsonObject;
                if (ps == null && root[pk] != null) return "\"profiles\" in fan-curve.json is not a JSON object";
                var mine = ps == null ? new List<KeyValuePair<string, JsonNode>>() : ps.Where(kv => string.Equals(kv.Key.Trim(), (name ?? "").Trim(), StringComparison.OrdinalIgnoreCase)).ToList();
                // two spellings of one name (" Quiet"): the last one runs, as Load and the script read them
                var body = mine.Select(kv => kv.Value).OfType<JsonObject>().LastOrDefault();
                if (body == null && mine.Count > 0) return "the profile " + name + " in fan-curve.json is not a JSON object";
                if (body == null)
                {
                    var bi = BuiltIn((name ?? "").Trim());
                    if (bi == null) return "there is no profile " + name + " any more";
                    if (Num(bi[CpuTargetKey]) == v) return Same;
                    bi[CpuTargetKey] = v;
                    if (ps == null) root[pk] = ps = new JsonObject();
                    ps[BuiltInNames.First(n => string.Equals(n, name.Trim(), StringComparison.OrdinalIgnoreCase))] = bi;
                    return null;
                }
                var key = KeyOf(body, CpuTargetKey);
                if (Num(body[key]) == v) return Same;
                body[key] = v;
                return null;
            }, ex => PlainWhy(ex, cfgPath), 2000);
            return why == Same ? null : why;
        }
        // a failed file save in plain words
        static string PlainWhy(Exception ex, string cfgPath)
        {
            int code = ex.HResult & 0xFFFF;
            // replacing a file another program holds open is refused as "access denied": opening it alone tells the two apart
            if (ex is UnauthorizedAccessException) try { using (new FileStream(cfgPath, FileMode.Open, FileAccess.Read, FileShare.None)) { } } catch (IOException io) { code = io.HResult & 0xFFFF; ex = io; } catch { }
            if (ex is JsonException) return "fan-curve.json is not valid JSON, so nothing was changed";
            if (ex is FileNotFoundException || ex is DirectoryNotFoundException) return "fan-curve.json is not there";
            if (ex is UnauthorizedAccessException) return "Windows does not let the app change fan-curve.json (is it read-only?)";
            if (ex is IOException && (code == 32 || code == 33)) return "another program is using fan-curve.json";
            if (ex is IOException && (code == 112 || code == 39)) return "the disk is full";
            return "fan-curve.json could not be written (" + ex.Message.TrimEnd('.') + ")";
        }
        public static string SaveProfile(string cfgPath, string name, JsonObject body)
        {
            var errs = Errors(body);
            if (errs.Count > 0) return string.Join("\n", errs);
            return Edit(cfgPath, root =>
            {
                var ps = root["profiles"] as JsonObject;
                if (ps == null) { if (root["profiles"] != null) return "\"profiles\" in fan-curve.json is not a JSON object"; root["profiles"] = ps = new JsonObject(); }
                var old = ps.Select(kv => kv.Key).FirstOrDefault(k => string.Equals(k.Trim(), name.Trim(), StringComparison.OrdinalIgnoreCase));
                if (old != null) ps.Remove(old);
                ps[name.Trim()] = (JsonObject)body.DeepClone();
                return null;
            });
        }
        // a custom profile is removed; a built-in loses the config's entry (back to the built-in values). The default that
        // named a removed custom profile moves to Balanced, an auto rule to Game (the script would fall back the same way
        // for the default, but drop the rule)
        public static string RemoveProfile(string cfgPath, string name) => Edit(cfgPath, root =>
        {
            if (root["profiles"] is JsonObject ps) foreach (var k in ps.Select(kv => kv.Key).Where(k => string.Equals(k.Trim(), name.Trim(), StringComparison.OrdinalIgnoreCase)).ToList()) ps.Remove(k);
            if (!IsBuiltIn(name))
            {
                if (string.Equals(Str(root["profile"])?.Trim(), name.Trim(), StringComparison.OrdinalIgnoreCase)) root["profile"] = "Balanced";
                // an auto rule that switched to the removed profile switches to Game instead, so the rule (its games, its
                // GPU load) keeps working after the delete
                if (root["autoProfile"] is JsonObject a && a["rules"] is JsonArray rs)
                    foreach (var r in rs.OfType<JsonObject>())
                        if (string.Equals(Str(r["profile"])?.Trim(), name.Trim(), StringComparison.OrdinalIgnoreCase)) r["profile"] = "Game";
            }
            return null;
        });
        // the Switching card: the default profile and the first auto rule (any later rules on disk kept as they are)
        public static string SaveSwitching(string cfgPath, string def, bool autoOn, string autoProfile, IList<string> processes, double gpuLoadPct, double holdSec) => Edit(cfgPath, root =>
        {
            root["profile"] = def;
            var a = root["autoProfile"] as JsonObject ?? new JsonObject();
            a["enabled"] = autoOn; a["holdSec"] = holdSec;
            var rules = a["rules"] as JsonArray;
            var rest = rules == null ? new List<JsonNode>() : rules.Skip(1).Select(x => x?.DeepClone()).ToList();
            var r0 = new JsonObject { ["profile"] = autoProfile, ["processes"] = new JsonArray(processes.Select(x => (JsonNode)JsonValue.Create(x)).ToArray()) };
            if (gpuLoadPct > 0) r0["gpuLoadPct"] = gpuLoadPct;
            var all = new List<JsonNode> { r0 }; all.AddRange(rest);
            a["rules"] = new JsonArray(all.ToArray());
            root["autoProfile"] = a;
            return null;
        });
        public static string SaveLearning(string cfgPath, bool on) => Edit(cfgPath, root => { root["learning"] = on; return null; });
        public static string Next(Set s, string current)
        {
            int i = s.List.FindIndex(e => string.Equals(e.Name, current ?? "", StringComparison.OrdinalIgnoreCase));
            return s.List[(i + 1) % s.List.Count].Name;
        }
        public static string NoBom(string t) => t.Length > 0 && t[0] == (char)0xFEFF ? t.Substring(1) : t;
    }

    // fan-control.json: the owner's live choices, read by fan-curve.ps1 within one poll (written by the window, the tray,
    // the hotkey and the --profile / --pin / --learning commands). pin = a profile held over auto switching; pins = fans held
    // at a percent (20 to 100, a fan is never stopped this way); pinRpm = the laptop fan held at an rpm; learning false =
    // the learned trims set aside (kept on disk); resetLearnAt = a new stamp makes the script forget what it learned
    public sealed class ControlState
    {
        public string Pin;
        public bool Learning = true;
        public SortedDictionary<string, int> Pins = new SortedDictionary<string, int>(StringComparer.OrdinalIgnoreCase);
        public int? PinRpm;
        public string ResetLearnAt = "";

        public static ControlState Read(string cfg)
        {
            var c = new ControlState();
            try
            {
                var p = Profiles.ControlPath(cfg);
                if (!File.Exists(p)) return c;
                var t = Profiles.NoBom(File.ReadAllText(p, Encoding.UTF8));
                if (!(JsonNode.Parse(t) is JsonObject o)) return c;
                if (o["pin"] is JsonValue pv && pv.GetValueKind() == JsonValueKind.String && pv.GetValue<string>().Trim().Length > 0) c.Pin = pv.GetValue<string>().Trim();
                if (o["learning"] is JsonValue lv && (lv.GetValueKind() == JsonValueKind.True || lv.GetValueKind() == JsonValueKind.False)) c.Learning = lv.GetValue<bool>();
                if (o["pins"] is JsonObject ps)
                    foreach (var kv in ps)
                        if (kv.Value is JsonValue v && v.GetValueKind() == JsonValueKind.Number) c.Pins[kv.Key] = (int)Math.Round(Math.Max(20, Math.Min(100, v.GetValue<double>())));
                if (o["pinRpm"] is JsonValue rv && rv.GetValueKind() == JsonValueKind.Number) c.PinRpm = (int)Math.Round(Math.Max(500, Math.Min(10000, rv.GetValue<double>())));
                if (o["resetLearnAt"] is JsonValue sv && sv.GetValueKind() == JsonValueKind.String) c.ResetLearnAt = sv.GetValue<string>();
            }
            catch { }
            return c;
        }

        // written to a temp file and moved over fan-control.json (the script never reads half a file); null = written
        public string Write(string cfg)
        {
            try
            {
                var o = new JsonObject
                {
                    ["pin"] = Pin, ["learning"] = Learning,
                    ["pins"] = new JsonObject(Pins.Select(kv => new KeyValuePair<string, JsonNode>(kv.Key, JsonValue.Create(kv.Value)))),
                    ["pinRpm"] = PinRpm, ["resetLearnAt"] = ResetLearnAt,
                };
                var p = Profiles.ControlPath(cfg);
                var tmp = p + "." + Environment.ProcessId + ".tmp";
                File.WriteAllText(tmp, o.ToJsonString(new JsonSerializerOptions { WriteIndented = true }), new UTF8Encoding(false));
                File.Move(tmp, p, true);
                return null;
            }
            catch (Exception ex) { return ex.Message; }
        }
        public static string NewResetStamp() => DateTime.Now.ToString("yyyy-MM-ddTHH:mm:ss", CultureInfo.InvariantCulture);
    }

    // fan-auto.json, the script's report: the active profile and why, the hard ceiling, the learning per fan. Stale (the
    // script is not running) when the file is older than 90 s; the script writes it on a change and every 30 s
    public sealed class AutoState
    {
        public bool Present, Stale;
        public DateTime WrittenAt;
        public string Profile = "", ProfileWhy = "", DefaultProfile = "", Pinned;
        public bool CeilingOn; public string CeilingWhy = "";
        public bool LearningOn; public string LearningWhy = "";
        public double? CpuTargetC, GpuTargetC;
        public List<JsonObject> Fans = new List<JsonObject>();
        // v1.2.2: the CPU clocks and the raised cooling health warnings (the laptop writes no fan-status.json)
        public double? CpuMHz, CpuMaxMHz;
        public List<HealthItem> Health = new List<HealthItem>();

        public static AutoState Read(string cfg)
        {
            var a = new AutoState();
            try
            {
                var p = Profiles.AutoPath(cfg);
                if (!File.Exists(p)) return a;
                a.WrittenAt = File.GetLastWriteTime(p);
                a.Stale = (DateTime.Now - a.WrittenAt).TotalSeconds > 90;
                var text = Profiles.NoBom(File.ReadAllText(p, Encoding.UTF8));
                if (!(JsonNode.Parse(text) is JsonObject o)) return a;
                a.Present = true;
                a.Profile = S(o["profile"]); a.ProfileWhy = S(o["profileWhy"]); a.DefaultProfile = S(o["defaultProfile"]);
                var pin = S(o["pinned"]); a.Pinned = pin.Length > 0 ? pin : null;
                if (o["ceiling"] is JsonObject c) { a.CeilingOn = B(c["active"]); a.CeilingWhy = S(c["why"]); }
                if (o["learning"] is JsonObject l) { a.LearningOn = B(l["on"]); a.LearningWhy = S(l["why"]); }
                if (o["targets"] is JsonObject t) { a.CpuTargetC = D(t["cpuC"]); a.GpuTargetC = D(t["gpuC"]); }
                if (o["fans"] is JsonArray fs) a.Fans = fs.OfType<JsonObject>().ToList();
                a.CpuMHz = D(o["cpuMHz"]); a.CpuMaxMHz = D(o["cpuMaxMHz"]); a.Health = HealthItem.ParseAll(text);
            }
            catch { a.Present = false; }
            return a;
        }
        static string S(JsonNode n) { try { return n is JsonValue v && v.GetValueKind() == JsonValueKind.String ? v.GetValue<string>() : ""; } catch { return ""; } }
        static bool B(JsonNode n) { try { return n is JsonValue v && v.GetValueKind() == JsonValueKind.True; } catch { return false; } }
        public static double? D(JsonNode n) { try { return n is JsonValue v && v.GetValueKind() == JsonValueKind.Number ? v.GetValue<double>() : (double?)null; } catch { return null; } }
        public static string Str(JsonNode n) => S(n);
        public bool Fresh => Present && !Stale;
        // v1.2.5: the temps that are not read any more and count with their last reading, from the fans' notes, each once:
        // "GPU not read since 14:02:11, last 86.0 C"
        public string LostTemps => string.Join("; ", Fans.SelectMany(f => System.Text.RegularExpressions.Regex.Matches(S(f["note"]), @"[^\s;:(]+ not read since [\d:]+, last -?[\d.]+ C").Select(m => m.Value)).Distinct());
        // the profile running now (or within one poll): the pin (the owner's latest choice wins over a report written
        // before it), else the script's report when fresh, else the default
        public string Active(Profiles.Set s, ControlState c) => s.Find(c.Pin) ?? (Fresh && s.Find(Profile) != null ? s.Find(Profile) : s.Default);
    }

    // --profile list [--json] | show | auto | next | <name> | save <name> <json> | delete <name>    --pin <fan> <pct> | --unpin <fan>|all | --pin-rpm <rpm>|off
    // --learning on|off|reset    (each takes --config <json>; changes go to fan-control.json, read by the script within one poll)
    public static class ProfileCli
    {
        static readonly CultureInfo Inv = CultureInfo.InvariantCulture;
        static string Pos(string[] a, int i) => a.Length > i && !a[i].StartsWith("--", StringComparison.Ordinal) ? a[i] : null;

        public static int Run(string[] a, string cfg)
        {
            switch (a[0])
            {
                case "--profile": return ProfileVerb(a, cfg);
                case "--pin": return PinFan(a, cfg);
                case "--unpin": return Unpin(a, cfg);
                case "--pin-rpm": return PinRpm(a, cfg);
                case "--learning": return Learning(a, cfg);
            }
            return 2;
        }

        static int Done(string cfg, ControlState c, string msg)
        {
            var err = c.Write(cfg);
            if (err != null) { Console.Error.WriteLine("could not write " + Profiles.ControlPath(cfg) + ": " + err); return 1; }
            Console.WriteLine(msg);
            return 0;
        }

        public static JsonObject ListJson(Profiles.Set s)
        {
            var ps = new JsonObject();
            foreach (var e in s.List) ps[e.Name] = Profiles.Normalize(e.Name, e.Body);
            return new JsonObject { ["defaultProfile"] = s.Default, ["learning"] = s.Learning, ["hardCeilingC"] = s.CeilingC, ["gpuCeilingC"] = s.GpuCeilingC, ["profiles"] = ps };
        }

        static int ProfileVerb(string[] a, string cfg)
        {
            var verb = Pos(a, 1) ?? "show";
            var s = Profiles.Load(cfg);
            var c = ControlState.Read(cfg);
            var st = AutoState.Read(cfg);
            switch (verb.ToLowerInvariant())
            {
                case "list":
                    if (Array.IndexOf(a, "--json") >= 0) { Console.WriteLine(ListJson(s).ToJsonString(new JsonSerializerOptions { WriteIndented = true })); return 0; }
                    foreach (var e in s.List)
                        Console.WriteLine("profile " + e.Name + " " + (e.BuiltIn ? (e.Overridden ? "built-in, edited" : "built-in") : "custom") +
                            (e.Name == s.Default ? ", default" : "") + (string.Equals(e.Name, c.Pin, StringComparison.OrdinalIgnoreCase) ? ", pinned" : ""));
                    Console.WriteLine("profiles " + s.List.Count + "; auto " + (s.AutoOn ? "on" : "off"));
                    return 0;
                case "show":
                    Console.WriteLine("active " + st.Active(s, c) + (st.Fresh ? " (" + st.ProfileWhy + ")" : " (no report from the script in the last 90 s: " + (c.Pin != null ? "pinned" : "the default") + ")"));
                    Console.WriteLine("pin " + (c.Pin ?? "none") + "; auto " + (s.AutoOn ? "on" : "off") + "; default " + s.Default);
                    Console.WriteLine("ceiling " + (st.Fresh && st.CeilingOn ? "on: " + st.CeilingWhy : "off") + " (CPU " + Shown.Short(s.CeilingC) + " C, GPU " + Shown.Short(s.GpuCeilingC) + " C)");
                    if (st.Fresh && st.LostTemps.Length > 0) Console.WriteLine("lost " + st.LostTemps + ": the last temp goes on counting; turn fan control off and on to end this");
                    Console.WriteLine("learning " + (c.Learning && s.Learning ? "on" : "off") + (st.Fresh && st.LearningWhy.Length > 0 ? " (" + st.LearningWhy + ")" : ""));
                    foreach (var kv in c.Pins) Console.WriteLine("fan pin " + kv.Key + " " + kv.Value + "%");
                    if (c.PinRpm != null) Console.WriteLine("fan pin laptop " + c.PinRpm + " rpm");
                    if (st.Fresh)
                        foreach (var f in st.Fans)
                        {
                            var trim = AutoState.D(f["trimPct"]); var trimR = AutoState.D(f["trimRpm"]);
                            var why = AutoState.Str(f["learnWhy"]);
                            Console.WriteLine("fan " + AutoState.Str(f["name"]) + " trim " + (trim != null ? Shown.Short(trim.Value) + "%" : trimR != null ? Shown.Short(trimR.Value) + " rpm" : "0") + (why.Length > 0 ? ": " + why : ""));
                        }
                    return 0;
                case "auto":
                    c.Pin = null;
                    return Done(cfg, c, "profile auto (" + (s.AutoOn ? "auto switching picks the profile, else " + s.Default : "auto switching is off in the config: " + s.Default + " runs") + ")");
                case "save":
                {
                    string name = Pos(a, 2), body = Pos(a, 3);
                    if (name == null || body == null) { Console.Error.WriteLine("usage: --profile save <name> <profile JSON, e.g. {\"cpuTargetC\":80,\"case\":{\"maxPct\":60}}>"); return 2; }
                    var ne = Profiles.NameErrors(name, s, false);
                    if (ne.Count > 0) { foreach (var x in ne) Console.WriteLine("invalid: " + x); return 3; }
                    JsonObject o;
                    try { o = JsonNode.Parse(body) as JsonObject; } catch (Exception ex) { Console.WriteLine("invalid: not JSON: " + ex.Message); return 3; }
                    var errs = Profiles.Errors(o);
                    if (errs.Count > 0) { foreach (var x in errs) Console.WriteLine("invalid: " + x); return 3; }
                    var err = Profiles.SaveProfile(cfg, s.Find(name) ?? name.Trim(), o);
                    if (err != null) { Console.Error.WriteLine("not saved: " + err); return 1; }
                    Console.WriteLine("saved profile " + (s.Find(name) ?? name.Trim()));
                    return 0;
                }
                case "delete":
                {
                    var n = s.Find(Pos(a, 2));
                    if (n == null) { Console.Error.WriteLine("no profile " + Pos(a, 2)); return 4; }
                    var e = s.Get(n);
                    if (e.BuiltIn && !e.Overridden) { Console.Error.WriteLine(n + " is built in and has no edits to remove"); return 4; }
                    var err = Profiles.RemoveProfile(cfg, n);
                    if (err != null) { Console.Error.WriteLine("not removed: " + err); return 1; }
                    if (string.Equals(c.Pin, n, StringComparison.OrdinalIgnoreCase) && !e.BuiltIn) { c.Pin = null; c.Write(cfg); }
                    Console.WriteLine(e.BuiltIn ? "profile " + n + " back to the built-in values" : "deleted profile " + n);
                    return 0;
                }
                case "next":
                    c.Pin = Profiles.Next(s, st.Active(s, c));
                    return Done(cfg, c, "profile " + c.Pin + " pinned");
                default:
                {
                    var hit = s.Find(verb);
                    if (hit == null) { Console.Error.WriteLine("no profile " + verb + " (" + string.Join(", ", s.List.Select(x => x.Name)) + ")"); return 4; }
                    c.Pin = hit;
                    return Done(cfg, c, "profile " + hit + " pinned");
                }
            }
        }

        public static List<string> FanNames(string cfg)
        {
            // the config's headers and the ones the script last reported (fan-status.json): a header with no config entry runs too
            var names = new List<string>();
            try { names.AddRange(HeaderConfig.Load(cfg).Select(h => AutoState.Str(h["name"]))); } catch { }
            try
            {
                var sp = FanStatus.PathFor(cfg);
                if (File.Exists(sp) && JsonNode.Parse(Profiles.NoBom(File.ReadAllText(sp))) is JsonObject so && so["headers"] is JsonArray hs)
                    names.AddRange(hs.OfType<JsonObject>().Select(h => AutoState.Str(h["name"])));
            }
            catch { }
            return names.Where(x => x.Length > 0).Distinct(StringComparer.OrdinalIgnoreCase).ToList();
        }

        static int PinFan(string[] a, string cfg)
        {
            string fan = Pos(a, 1), v = Pos(a, 2);
            if (fan == null || v == null || !double.TryParse(v.TrimEnd('%'), NumberStyles.Float, Inv, out double pct)) { Console.Error.WriteLine("usage: --pin <fan> <pct 20 to 100>"); return 2; }
            if (pct < 20 || pct > 100) { Console.Error.WriteLine("a fan pin is 20 to 100% (a fan is never stopped this way)"); return 2; }
            var names = FanNames(cfg);
            var hit = names.FirstOrDefault(x => string.Equals(x, fan, StringComparison.OrdinalIgnoreCase));
            if (hit == null) { Console.Error.WriteLine("no fan " + fan + (names.Count > 0 ? " (" + string.Join(", ", names) + ")" : " (the config has no fan headers; the laptop fan takes --pin-rpm)")); return 4; }
            var c = ControlState.Read(cfg);
            c.Pins[hit] = (int)Math.Round(pct);
            return Done(cfg, c, "fan " + hit + " pinned at " + c.Pins[hit] + "% (the hard ceiling still wins)");
        }

        static int Unpin(string[] a, string cfg)
        {
            var fan = Pos(a, 1);
            if (fan == null) { Console.Error.WriteLine("usage: --unpin <fan>|all"); return 2; }
            var c = ControlState.Read(cfg);
            if (string.Equals(fan, "all", StringComparison.OrdinalIgnoreCase)) { c.Pins.Clear(); c.PinRpm = null; return Done(cfg, c, "every fan pin removed"); }
            if (!c.Pins.Remove(fan)) { Console.Error.WriteLine("fan " + fan + " is not pinned"); return 4; }
            return Done(cfg, c, "fan " + fan + " back on its curve");
        }

        static int PinRpm(string[] a, string cfg)
        {
            var v = Pos(a, 1);
            var c = ControlState.Read(cfg);
            if (string.Equals(v, "off", StringComparison.OrdinalIgnoreCase)) { c.PinRpm = null; return Done(cfg, c, "laptop fan back on its curve"); }
            if (v == null || !double.TryParse(v, NumberStyles.Float, Inv, out double r) || r < 500 || r > 10000) { Console.Error.WriteLine("usage: --pin-rpm <500 to 10000>|off"); return 2; }
            c.PinRpm = (int)Math.Round(r);
            return Done(cfg, c, "laptop fan pinned at " + c.PinRpm + " rpm (the hard ceiling still wins)");
        }

        static int Learning(string[] a, string cfg)
        {
            var v = (Pos(a, 1) ?? "").ToLowerInvariant();
            var c = ControlState.Read(cfg);
            switch (v)
            {
                case "on": c.Learning = true; return Done(cfg, c, "learning on");
                case "off": c.Learning = false; return Done(cfg, c, "learning off (the learned trims are kept, set aside)");
                case "reset": c.ResetLearnAt = ControlState.NewResetStamp(); return Done(cfg, c, "learning reset requested at " + c.ResetLearnAt);
            }
            Console.Error.WriteLine("usage: --learning on|off|reset");
            return 2;
        }
    }
}
