using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Text;
using System.Text.Json;
using System.Net.Http;
using System.Threading;
using System.Threading.Tasks;

namespace FanCurveApp
{
    // A place the script fetches the outdoor temp for (Open-Meteo; it moves the room estimate): config location { name, latitude, longitude }
    public sealed class Place
    {
        public string Name = ""; public double Latitude, Longitude; public string Detail = "";
        public Place Copy() => new Place { Name = Name, Latitude = Latitude, Longitude = Longitude, Detail = Detail };
        // no built-in place: a place with no name is "not set" (never written, so the script fetches no outdoor temp and the
        // room-temp floor uses roomTempC alone)
        public bool IsSet => !string.IsNullOrEmpty(Name);
        public bool Same(Place o) => o != null && Name == o.Name && Math.Abs(Latitude - o.Latitude) < 1e-9 && Math.Abs(Longitude - o.Longitude) < 1e-9;
        public override string ToString() => Name + (Detail.Length > 0 ? ", " + Detail : "") + " (" + ReactiveStore.F(Latitude) + ", " + ReactiveStore.F(Longitude) + ")";
    }

    // one number of the reactive parts: config key (flat, as fan-curve.ps1 reads it), the switch it belongs to, its range
    public sealed class ReactiveField
    {
        public string Key, Switch, Label, Unit, Tip; public double Min, Max, Step, Default;
        public ReactiveField(string key, string sw, string label, string unit, double min, double max, double step, double def, string tip)
        { Key = key; Switch = sw; Label = label; Unit = unit; Min = min; Max = max; Step = step; Default = def; Tip = tip; }
    }

    // The reactive switches and numbers, the location mode and the places, as the app edits them.
    public sealed class ReactiveSettings
    {
        public Dictionary<string, bool> On = ReactiveStore.Switches.ToDictionary(s => s.Key, s => true);
        public Dictionary<string, double> Num = ReactiveStore.Fields.ToDictionary(f => f.Key, f => f.Default);
        public string LocationMode = "auto";
        public Place Location = ReactiveStore.Unset(), Manual = ReactiveStore.Unset();
        // write every key, also one missing from the file at its default (a preset states all its values); not copied
        public bool Explicit;

        public ReactiveSettings Copy() => new ReactiveSettings
        {
            On = new Dictionary<string, bool>(On), Num = new Dictionary<string, double>(Num), LocationMode = LocationMode,
            Location = Location.Copy(), Manual = Manual.Copy()
        };

        public bool SameAs(ReactiveSettings o) =>
            o != null && LocationMode == o.LocationMode && Location.Same(o.Location) && Manual.Same(o.Manual) &&
            On.All(kv => o.On.TryGetValue(kv.Key, out var b) && b == kv.Value) &&
            Num.All(kv => o.Num.TryGetValue(kv.Key, out var v) && Math.Abs(v - kv.Value) < 1e-9);
    }

    public sealed class LocationResult { public Place Place; public string Source = "manual"; public string Note = ""; public bool Located; }

    // Stale: over 2 h old, or dated more than 10 min ahead of the clock (Ahead); NoPlace: the config has no location;
    // OtherPlace: the reading's latitude / longitude are not the config's location. At is read as fan-curve.ps1
    // Read-AmbientCache reads it: an offset or a Z = that instant, no offset = local time. fan-curve.ps1 uses the outdoor
    // temp in none of these cases (Read-AmbientCache takes no cache of another place nor any with no location set;
    // Get-IndoorEstimate skips one over 2 h old or over 10 min ahead), so FreshTempC, the outdoor temp the estimate uses,
    // is null then. FreshTempC does not look at ambientEnabled: with it false the script uses roomTempC alone, and each
    // caller checks it (MainWindow.DriveParams)
    public sealed class AmbientReading
    {
        public double? TempC; public DateTimeOffset At; public string Name = ""; public bool Stale, Ahead, NoPlace, OtherPlace;
        public double? FreshTempC => Stale || NoPlace || OtherPlace ? null : TempC;
    }

    // where the app finds the place: Windows location (only when access is already Allowed, never a prompt) or a stub (tests)
    public interface ILocator { string Access(); Task<double[]> Locate(CancellationToken ct); }

    public sealed class WindowsLocator : ILocator
    {
        // AppCapability.CheckAccess only reads the status: it never shows the Windows permission prompt
        // (Geolocator.RequestAccessAsync is never called). Anything but Allowed = do not locate.
        public string Access()
        {
            try
            {
                var cap = Windows.Security.Authorization.AppCapabilityAccess.AppCapability.Create("location");
                var st = cap.CheckAccess();
                return st == Windows.Security.Authorization.AppCapabilityAccess.AppCapabilityAccessStatus.Allowed ? "allowed" : st.ToString().ToLowerInvariant();
            }
            catch { return "unknown"; }
        }

        public async Task<double[]> Locate(CancellationToken ct)
        {
            var g = new Windows.Devices.Geolocation.Geolocator { DesiredAccuracy = Windows.Devices.Geolocation.PositionAccuracy.Default };
            var pos = await g.GetGeopositionAsync(TimeSpan.FromMinutes(30), TimeSpan.FromSeconds(10)).AsTask(ct);
            var p = pos.Coordinate.Point.Position;
            return new[] { p.Latitude, p.Longitude };
        }
    }

    // tests: "allowed:48.85660,2.35220" | "denied" | "error"; Locate on a denied stub reports it (a real one would prompt)
    public sealed class StubLocator : ILocator
    {
        readonly string spec;
        public bool LocateCalled;
        public StubLocator(string spec) { this.spec = (spec ?? "").Trim(); }
        public string Access() => spec.StartsWith("allowed", StringComparison.OrdinalIgnoreCase) || spec.StartsWith("error", StringComparison.OrdinalIgnoreCase) ? "allowed" : "denied";
        public Task<double[]> Locate(CancellationToken ct)
        {
            LocateCalled = true;
            if (!spec.StartsWith("allowed:", StringComparison.OrdinalIgnoreCase)) throw new InvalidOperationException("stub locator: no position");
            var parts = spec.Substring(8).Split(',');
            return Task.FromResult(new[] { double.Parse(parts[0], CultureInfo.InvariantCulture), double.Parse(parts[1], CultureInfo.InvariantCulture) });
        }
    }

    public static class ReactiveStore
    {
        public const string ModeAuto = "auto", ModeManual = "manual";
        public static readonly CultureInfo Inv = CultureInfo.InvariantCulture;
        public static string F(double v) => v.ToString("0.####", Inv);
        static string R(double v) => v.ToString("R", Inv);
        public static Place Unset() => new Place();

        // the switches and numbers with the defaults fan-curve.ps1 uses for a missing key
        public static readonly (string Key, string Label, string Tip)[] Switches =
        {
            ("boostEnabled", "Rise boost", "When the hottest temp jumps by the rise or more since the last poll, adds the boost on top of the curve for the hold time, so a sudden load gets air before the average catches up."),
            ("rampDownEnabled", "Slow ramp-down", "On the way down the fan drops at most the step every so many seconds; going up stays immediate. Avoids the fan pumping up and down."),
            ("ambientEnabled", "Room-temp floor", "Raises the minimum fan by the rpm per degree the room temp (est.) is above the base. The estimate comes from the outdoor temp for the location (Open-Meteo) once one is set: a few degrees over it when it is cold (no heating), held at your room temp below when it is hot (the AC). No location = your room temp alone. Off = nothing is fetched."),
        };
        public static readonly ReactiveField[] Fields =
        {
            new ReactiveField("riseC", "boostEnabled", "Rise", "°C", 1, 10, 1, 2, "Temp jump between two polls that starts a boost."),
            new ReactiveField("boostMinTempC", "boostEnabled", "Boost from", "°C", 40, 100, 1, 65, "The boost starts only when the averaged temp is at or above this."),
            new ReactiveField("boostRpm", "boostEnabled", "Boost", "rpm", 0, 3000, 100, 400, "Extra rpm on top of the curve while boosting."),
            new ReactiveField("boostHoldSec", "boostEnabled", "Hold", "s", 0, 120, 1, 15, "How long a boost lasts after the last jump."),
            new ReactiveField("rampDownStep", "rampDownEnabled", "Step", "rpm", 100, 1000, 100, 100, "Largest fan drop per step on the way down."),
            new ReactiveField("rampDownEverySec", "rampDownEnabled", "Every", "s", 1, 120, 1, 15, "Seconds between two drops."),
            new ReactiveField("roomTempC", "ambientEnabled", "Room temp", "°C", 10, 40, 1, 24, "Your AC temp, the warmest the room gets: once a location is set the estimate is the outdoor temp + 4 °C (roomRiseC: no heating, a closed room sits a little over a cold outdoor temp), at most this value (outdoor 16 °C gives 20 °C, 30 or 35 °C gives this). No location or no fresh outdoor temp = this value; roomTempFixed true in fan-curve.json pins the estimate to it."),
            new ReactiveField("ambientBaseC", "ambientEnabled", "Base", "°C", 15, 40, 1, 25, "Room temp where the floor starts to rise."),
            new ReactiveField("ambientRpmPerC", "ambientEnabled", "Per °C", "rpm", 0, 500, 10, 100, "Minimum fan added per degree above the base (capped at max fan)."),
            new ReactiveField("ambientEverySec", "ambientEnabled", "Fetch", "s", 60, 3600, 60, 900, "How often the script fetches the outdoor temp (it moves the Room (est.) value)."),
        };

        // the built-in preset (owner 2026-12, heavy work use): curve, fan limits, averaging and every reactive switch on
        public const string WorkPreset = "Work (2026-12)";
        public static readonly string[] BuiltInPresets = { WorkPreset };
        public static readonly double[][] WorkCurve = { new[] { 50.0, 2600 }, new[] { 60.0, 3000 }, new[] { 68.0, 3500 }, new[] { 74.0, 4000 }, new[] { 80.0, 4600 }, new[] { 86.0, 5000 } };
        public static readonly Dictionary<string, double> WorkNumbers = new Dictionary<string, double>
        {
            ["$.minRpm"] = 2600, ["$.maxRpm"] = 5000, ["$.fallbackRpm"] = 4000, ["$.avgSamples"] = 4, ["$.hysteresisC"] = 3, ["$.intervalSec"] = 3,
        };
        public static bool IsBuiltIn(string name) => BuiltInPresets.Any(n => string.Equals(n, (name ?? "").Trim(), StringComparison.OrdinalIgnoreCase));

        public static ConfigEdit WorkEdit(ReactiveSettings current)
        {
            var r = (current ?? new ReactiveSettings()).Copy();
            foreach (var s in Switches) r.On[s.Key] = true;
            foreach (var f in Fields) r.Num[f.Key] = f.Default;
            r.Explicit = true;
            var e = new ConfigEdit { Curve = WorkCurve.Select(p => new[] { p[0], p[1] }).ToList(), Reactive = r };
            foreach (var kv in WorkNumbers) e.Numbers[kv.Key] = kv.Value;
            return e;
        }

        public static double Clamp(ReactiveField f, double v)
        {
            if (double.IsNaN(v) || double.IsInfinity(v)) v = f.Default;
            v = Math.Round(v / f.Step, MidpointRounding.AwayFromZero) * f.Step;
            return Math.Max(f.Min, Math.Min(f.Max, v));
        }

        public static List<string> Errors(ReactiveSettings s)
        {
            var e = new List<string>();
            if (s.LocationMode != ModeAuto && s.LocationMode != ModeManual) e.Add("Location mode: auto or manual");
            foreach (var p in new[] { ("Location", s.Location), ("Manual city", s.Manual) })
            {
                if (p.Item2 == null || string.IsNullOrWhiteSpace(p.Item2.Name)) e.Add(p.Item1 + ": a name is needed");
                else if (p.Item2.Latitude < -90 || p.Item2.Latitude > 90 || p.Item2.Longitude < -180 || p.Item2.Longitude > 180)
                    e.Add(p.Item1 + ": latitude -90 to 90, longitude -180 to 180");
            }
            return e;
        }

        static JsonDocument ParseJson(byte[] b)
        {
            int off = b.Length >= 3 && b[0] == 0xEF && b[1] == 0xBB && b[2] == 0xBF ? 3 : 0;
            var doc = JsonDocument.Parse(new ReadOnlyMemory<byte>(b, off, b.Length - off), HeaderConfig.Strict);
            var dup = HeaderConfig.CaseDupKey(doc.RootElement);
            if (dup != null) { doc.Dispose(); throw new JsonException("duplicate key \"" + dup + "\" (keys differing only in case count as one; fan-curve.ps1 cannot load this file)"); }
            return doc;
        }

        static Place PlaceOf(JsonElement o)
        {
            if (o.ValueKind != JsonValueKind.Object) return null;
            // each number as the script's [double] cast reads it (ScriptNum: "21.03" = 21.03), as ScriptLocation does
            if (!o.TryGetProperty("latitude", out var la) || !o.TryGetProperty("longitude", out var lo) ||
                !ScriptNum(la, out var lat) || !ScriptNum(lo, out var lon) || !double.IsFinite(lat) || !double.IsFinite(lon)) return null;
            if (lat < -90 || lat > 90 || lon < -180 || lon > 180) return null;
            string nm = o.TryGetProperty("name", out var n) && n.ValueKind == JsonValueKind.String && n.GetString().Trim().Length > 0 ? n.GetString().Trim() : "custom";
            return new Place { Name = nm, Latitude = lat, Longitude = lon };
        }

        // a missing or unreadable key = the script's default (switch on, the default number, no place set, mode auto)
        public static ReactiveSettings Load(string cfgPath)
        {
            var s = new ReactiveSettings();
            using (var d = ParseJson(File.ReadAllBytes(cfgPath)))
            {
                var r = d.RootElement;
                foreach (var sw in Switches)
                    if (r.TryGetProperty(sw.Key, out var v) && v.ValueKind != JsonValueKind.Null) s.On[sw.Key] = ScriptOn(v);
                // a number as the script's Get-CfgNum reads it ([double]: "28" counts as 28)
                foreach (var f in Fields)
                    if (r.TryGetProperty(f.Key, out var v) && ScriptNum(v, out var x) && double.IsFinite(x)) s.Num[f.Key] = Clamp(f, x);
                if (r.TryGetProperty("locationMode", out var m) && m.ValueKind == JsonValueKind.String)
                    s.LocationMode = m.GetString().Trim().ToLowerInvariant() == ModeManual ? ModeManual : ModeAuto;
                Place loc = r.TryGetProperty("location", out var lo) ? PlaceOf(lo) : null;
                if (loc == null && r.TryGetProperty("latitude", out var fla) && r.TryGetProperty("longitude", out var flo) &&
                    ScriptNum(fla, out var a) && ScriptNum(flo, out var b) && a >= -90 && a <= 90 && b >= -180 && b <= 180)
                    loc = new Place { Name = r.TryGetProperty("locationName", out var ln) && ln.ValueKind == JsonValueKind.String ? ln.GetString() : "custom", Latitude = a, Longitude = b };
                Place man = r.TryGetProperty("manualLocation", out var mo) ? PlaceOf(mo) : null;
                if (loc != null) s.Location = loc;
                // the last manual city: manualLocation, else a location chosen by hand before (not an auto "This PC" one), else none
                s.Manual = man ?? (loc != null && !loc.Name.StartsWith("This PC", StringComparison.Ordinal) ? loc.Copy() : Unset());
            }
            return s;
        }

        // "auto" when the stored location came from this PC, else "manual" (manual mode or the auto fallback)
        public static string SourceOf(ReactiveSettings s) =>
            s.LocationMode == ModeAuto && !s.Location.Same(s.Manual) ? "auto" : "manual";

        // ---- write: only the keys whose value differs; every other byte of the file stays ----
        sealed class ValueSpan { public int Start, End; }

        static Dictionary<string, ValueSpan> TopLevel(byte[] b, int off)
        {
            var res = new Dictionary<string, ValueSpan>(StringComparer.Ordinal);
            var rd = new Utf8JsonReader(new ReadOnlySpan<byte>(b, off, b.Length - off), ConfigStore.PlainJson);
            if (!rd.Read() || rd.TokenType != JsonTokenType.StartObject) throw new InvalidDataException("the config is not a JSON object");
            while (rd.Read())
            {
                if (rd.TokenType == JsonTokenType.EndObject && rd.CurrentDepth == 0) break;
                if (rd.TokenType != JsonTokenType.PropertyName) continue;
                string name = rd.GetString();
                rd.Read();
                int start = (int)rd.TokenStartIndex, end;
                if (rd.TokenType == JsonTokenType.StartObject || rd.TokenType == JsonTokenType.StartArray) { rd.Skip(); end = (int)rd.TokenStartIndex + 1; }
                else if (rd.TokenType == JsonTokenType.String) end = start + rd.ValueSpan.Length + 2;
                else end = start + rd.ValueSpan.Length;
                res[name] = new ValueSpan { Start = start + off, End = end + off };
            }
            return res;
        }

        static string PlaceJson(Place p) =>
            "{ \"name\": " + JsonSerializer.Serialize(p.Name) + ", \"latitude\": " + R(p.Latitude) + ", \"longitude\": " + R(p.Longitude) + " }";

        // the keys and literals to write; a missing switch or number is added only when it differs from the default
        // (or Explicit); the location keys (locationMode, location, manualLocation) are the app's: written when missing
        static List<(string Key, string Literal, bool Differs)> Wanted(ReactiveSettings want, ReactiveSettings have, ISet<string> present)
        {
            var dflt = new ReactiveSettings();
            var l = new List<(string, string, bool)>();
            void Add(string key, string lit, bool differsFromFile, bool differsFromDefault) =>
                l.Add((key, lit, present.Contains(key) ? differsFromFile : (want.Explicit || differsFromDefault)));
            foreach (var sw in Switches)
                Add(sw.Key, want.On[sw.Key] ? "true" : "false", want.On[sw.Key] != have.On[sw.Key], want.On[sw.Key] != dflt.On[sw.Key]);
            foreach (var f in Fields)
            {
                double v = Clamp(f, want.Num[f.Key]);
                Add(f.Key, F(v), Math.Abs(v - have.Num[f.Key]) > 1e-9, Math.Abs(v - f.Default) > 1e-9);
            }
            Add("locationMode", JsonSerializer.Serialize(want.LocationMode), want.LocationMode != have.LocationMode, true);
            if (want.Location.IsSet) Add("location", PlaceJson(want.Location), !want.Location.Same(have.Location), true);
            if (want.Manual.IsSet) Add("manualLocation", PlaceJson(want.Manual), !want.Manual.Same(have.Manual), true);
            return l;
        }

        // writes the changed keys (atomic replace); returns the keys written, [] = nothing to do
        // v1.1.0: under fan-curve.json.lock (ConfigLock, re-entrant on one thread: ConfigStore.Save holds it already)
        public static List<string> Write(string cfgPath, ReactiveSettings want)
        {
            using (ConfigLock.Take(cfgPath)) return WriteUnlocked(cfgPath, want);
        }

        static List<string> WriteUnlocked(string cfgPath, ReactiveSettings want)
        {
            var errs = Errors(want);
            if (errs.Count > 0) throw new InvalidDataException(string.Join("; ", errs));
            byte[] b = File.ReadAllBytes(cfgPath);
            int off = b.Length >= 3 && b[0] == 0xEF && b[1] == 0xBB && b[2] == 0xBF ? 3 : 0;
            var spans = TopLevel(b, off);
            var have = Load(cfgPath);
            var todo = Wanted(want, have, new HashSet<string>(spans.Keys)).Where(w => w.Differs).ToList();
            if (todo.Count == 0) return new List<string>();
            string text = Encoding.UTF8.GetString(b, off, b.Length - off);
            var bytes = new List<byte>(b);
            foreach (var w in todo.Where(w => spans.ContainsKey(w.Key)).OrderByDescending(w => spans[w.Key].Start))
            {
                var sp = spans[w.Key];
                bytes.RemoveRange(sp.Start, sp.End - sp.Start);
                bytes.InsertRange(sp.Start, Encoding.UTF8.GetBytes(w.Literal));
            }
            var add = todo.Where(w => !spans.ContainsKey(w.Key)).ToList();
            if (add.Count > 0)
            {
                string nl = text.Contains("\r\n") ? "\r\n" : "\n";
                string indent = "    ";
                int firstQuote = text.IndexOf('"');
                if (firstQuote > 0) { int ls = text.LastIndexOfAny(new[] { '\n', '{' }, firstQuote - 1) + 1; string ind = text.Substring(ls, firstQuote - ls); if (ind.Trim().Length == 0 && ind.Length > 0) indent = ind; }
                int close = bytes.LastIndexOf((byte)'}');
                int last = close - 1;
                while (last > off && (bytes[last] == ' ' || bytes[last] == '\t' || bytes[last] == '\r' || bytes[last] == '\n')) last--;
                bool empty = bytes[last] == (byte)'{';
                var sb = new StringBuilder();
                for (int i = 0; i < add.Count; i++)
                    sb.Append(i == 0 && empty ? "" : ",").Append(nl).Append(indent).Append('"').Append(add[i].Key).Append("\":  ").Append(add[i].Literal);
                bytes.InsertRange(last + 1, Encoding.UTF8.GetBytes(sb.ToString()));
            }
            string tmp = cfgPath + ".tmp";
            File.WriteAllBytes(tmp, bytes.ToArray());
            File.Move(tmp, cfgPath, true);
            return todo.Select(w => w.Key).ToList();
        }

        // ---- location ----
        public static ILocator MakeLocator(string stubSpec = null)
        {
            string spec = stubSpec ?? Environment.GetEnvironmentVariable("FANCURVE_LOCATOR_STUB");
            return string.IsNullOrWhiteSpace(spec) ? (ILocator)new WindowsLocator() : new StubLocator(spec);
        }

        // auto: Windows location only when access is already Allowed (no prompt), rounded to 2 decimals (about 1 km);
        // not allowed or failed = the last manual city. No IP geolocation, no reverse geocoding.
        public static async Task<LocationResult> ResolveAuto(ReactiveSettings s, ILocator loc, CancellationToken ct)
        {
            string access;
            try { access = loc.Access(); } catch { access = "unknown"; }
            if (access != "allowed")
                return new LocationResult { Place = s.Manual.Copy(), Source = "manual", Note = "Windows location off - using " + s.Manual.Name };
            try
            {
                var p = await loc.Locate(ct);
                double la = Math.Round(p[0], 2, MidpointRounding.AwayFromZero), lo = Math.Round(p[1], 2, MidpointRounding.AwayFromZero);
                if (la < -90 || la > 90 || lo < -180 || lo > 180) throw new InvalidDataException("position out of range");
                var place = new Place { Name = "This PC (" + la.ToString("0.00", Inv) + ", " + lo.ToString("0.00", Inv) + ")", Latitude = la, Longitude = lo };
                return new LocationResult { Place = place, Source = "auto", Located = true, Note = "Location from this PC (Windows location), rounded to about 1 km" };
            }
            catch (Exception ex)
            {
                return new LocationResult { Place = s.Manual.Copy(), Source = "manual", Note = "Windows location failed (" + ex.Message + ") - using " + s.Manual.Name };
            }
        }

        static readonly HttpClient http = new HttpClient { Timeout = TimeSpan.FromSeconds(10) };

        // Open-Meteo geocoding (city name search); FANCURVE_GEOCODE_STUB = a file with the same JSON (tests, offline)
        public static async Task<List<Place>> SearchCity(string query, CancellationToken ct)
        {
            var res = new List<Place>();
            query = (query ?? "").Trim();
            if (query.Length < 2) return res;
            string stub = Environment.GetEnvironmentVariable("FANCURVE_GEOCODE_STUB"), body;
            if (!string.IsNullOrWhiteSpace(stub)) body = File.ReadAllText(stub);
            else body = await http.GetStringAsync("https://geocoding-api.open-meteo.com/v1/search?name=" + Uri.EscapeDataString(query) + "&count=8&language=en&format=json", ct);
            using (var d = JsonDocument.Parse(body))
            {
                if (!d.RootElement.TryGetProperty("results", out var arr) || arr.ValueKind != JsonValueKind.Array) return res;
                foreach (var o in arr.EnumerateArray())
                {
                    var p = PlaceOf(o);
                    if (p == null) continue;
                    var det = new List<string>();
                    foreach (var k in new[] { "admin1", "country" })
                        if (o.TryGetProperty(k, out var v) && v.ValueKind == JsonValueKind.String && v.GetString().Length > 0 && v.GetString() != p.Name) det.Add(v.GetString());
                    p.Detail = string.Join(", ", det);
                    res.Add(p);
                }
            }
            return res;
        }

        // ---- the script's ambient cache: ambient.json next to the config { tempC, at, name, ... } (the app reads only these) ----
        public static string AmbientPath(string cfgPath) => Path.Combine(Path.GetDirectoryName(Path.GetFullPath(cfgPath)), "ambient.json");

        public static AmbientReading ReadAmbient(string cfgPath, DateTimeOffset now)
        {
            string p = AmbientPath(cfgPath);
            if (!File.Exists(p)) return null;
            try
            {
                using (var d = ParseJson(File.ReadAllBytes(p)))
                {
                    var r = d.RootElement;
                    var a = new AmbientReading();
                    if (r.TryGetProperty("tempC", out var t) && ScriptNum(t, out var tv) && double.IsFinite(tv)) a.TempC = tv;
                    if (r.TryGetProperty("name", out var n) && n.ValueKind == JsonValueKind.String) a.Name = n.GetString();
                    // 'at': Set-Ambient writes it with ToString('o') from a local clock, so with an offset; read as
                    // fan-curve.ps1 Read-AmbientCache reads it (AssumeLocal): an offset or a Z = that instant, no offset = local time
                    if (!(r.TryGetProperty("at", out var at) && at.ValueKind == JsonValueKind.String &&
                          DateTimeOffset.TryParse(at.GetString(), Inv, DateTimeStyles.AssumeLocal, out var when))) return null;
                    a.At = when;
                    var age = now - when;
                    a.Ahead = age < TimeSpan.FromMinutes(-10);
                    a.Stale = age > TimeSpan.FromHours(2) || a.Ahead;
                    // the place, as fan-curve.ps1 Read-AmbientCache checks it: the cache's latitude and longitude within 0.011 of
                    // the config's location rounded to 2 decimals (the coordinates the script fetches for); no location = not read
                    if (!ScriptLocation(cfgPath, out var lat, out var lon)) a.NoPlace = true;
                    else
                    {
                        double cl = 0, cn = 0;
                        bool hasLa = r.TryGetProperty("latitude", out var cla) && ScriptNum(cla, out cl);
                        bool hasLo = r.TryGetProperty("longitude", out var clo) && ScriptNum(clo, out cn);
                        a.OtherPlace = !hasLa || !hasLo || Math.Abs(cl - Math.Round(lat, 2)) > 0.011 || Math.Abs(cn - Math.Round(lon, 2)) > 0.011;
                    }
                    return a;
                }
            }
            catch { return null; }
        }

        // a JSON value as fan-curve.ps1's [double] cast reads it (Windows PowerShell 5.1): a number; a string in the
        // invariant culture ("28" = 28, spaces around and thousands commas allowed, "" = 0); true = 1, false = 0; anything
        // else (null, an array, an object, "abc", "  ") is not a number. A non-finite value is left to the caller
        public static bool ScriptNum(JsonElement v, out double x)
        {
            x = 0;
            switch (v.ValueKind)
            {
                case JsonValueKind.Number: return v.TryGetDouble(out x);
                case JsonValueKind.True: x = 1; return true;
                case JsonValueKind.False: return true;
                case JsonValueKind.String:
                    string s = v.GetString();
                    return s.Length == 0 || double.TryParse(s, NumberStyles.Float | NumberStyles.AllowThousands, CultureInfo.InvariantCulture, out x);
                default: return false;
            }
        }

        // an on/off key as fan-curve.ps1's Test-CfgOn reads it, the one rule of every on/off key reader in the app (Load for
        // boostEnabled / rampDownEnabled / ambientEnabled, MainWindow.DriveParams for ambientEnabled, IndoorParams for
        // roomTempFixed): a JSON true / false as is; a string trimmed, any case, "true" = on (" true " on, "yes" off); a
        // number == 1 = on (1, 1.0; 0 and 2 off); anything else (an array, an object) off. A missing or null key is the
        // caller's default (a switch: on; roomTempFixed: off), as in the script
        public static bool ScriptOn(JsonElement v)
        {
            switch (v.ValueKind)
            {
                case JsonValueKind.True: return true;
                case JsonValueKind.String: return string.Equals(v.GetString().Trim(), "true", StringComparison.OrdinalIgnoreCase);
                case JsonValueKind.Number: return v.TryGetDouble(out var n) && n == 1;
                default: return false;
            }
        }

        // the location as fan-curve.ps1 reads it: location { latitude, longitude }, else the flat latitude / longitude keys
        // (each key on its own), held in -90..90 and -180..180; false = no location (the script fetches nothing then)
        public static bool ScriptLocation(string cfg, out double lat, out double lon)
        {
            lat = 0; lon = 0;
            try
            {
                var b = File.ReadAllBytes(cfg);
                int off = b.Length >= 3 && b[0] == 0xEF && b[1] == 0xBB && b[2] == 0xBF ? 3 : 0;
                using (var d = JsonDocument.Parse(new ReadOnlyMemory<byte>(b, off, b.Length - off)))
                {
                    var r = d.RootElement;
                    bool lo = r.TryGetProperty("location", out var o) && o.ValueKind == JsonValueKind.Object;
                    JsonElement pick(string k) =>
                        lo && o.TryGetProperty(k, out var v) && v.ValueKind != JsonValueKind.Null ? v
                        : r.TryGetProperty(k, out var f) ? f : default;
                    JsonElement la = pick("latitude"), ln = pick("longitude");
                    if (la.ValueKind == JsonValueKind.Undefined || la.ValueKind == JsonValueKind.Null || ln.ValueKind == JsonValueKind.Undefined || ln.ValueKind == JsonValueKind.Null) return false;
                    if (!ScriptNum(la, out lat) || !ScriptNum(ln, out lon)) return false;
                    return lat >= -90 && lat <= 90 && lon >= -180 && lon <= 180;
                }
            }
            catch { return false; }
        }

        // ---- the indoor estimate (v1.2.3), the twin of fan-curve.ps1 Get-IndoorParams and Get-IndoorEstimate ----
        // the inputs as the script reads them, read only: roomTempC (the older indoorSetpointC when it is missing; default
        // 24, held in 10..40) = the AC temp, the warmest the room gets; roomRiseC (4, held in 0..10) = how far an unheated
        // room sits above the outdoor temp; Fixed = roomTempFixed on (ScriptOn: true, " true ", 1), or the older outdoorNudge 0
        // (roomTempC always).
        // Each number is read as the script's [double] cast reads it (ScriptNum: "28" = 28)
        public static (double Room, double Rise, bool Fixed) IndoorParams(string cfg)
        {
            double room = 24, rise = 4; bool fixedRoom = false;
            try
            {
                var b = File.ReadAllBytes(cfg);
                int off = b.Length >= 3 && b[0] == 0xEF && b[1] == 0xBB && b[2] == 0xBF ? 3 : 0;
                using (var d = JsonDocument.Parse(new ReadOnlyMemory<byte>(b, off, b.Length - off)))
                {
                    var r = d.RootElement;
                    if (r.TryGetProperty("roomTempC", out var v) && v.ValueKind != JsonValueKind.Null) { if (ScriptNum(v, out var x)) room = x; }
                    else if (r.TryGetProperty("indoorSetpointC", out var v2) && ScriptNum(v2, out var x2)) room = x2;
                    if (r.TryGetProperty("roomRiseC", out var s) && ScriptNum(s, out var sx)) rise = sx;
                    fixedRoom = r.TryGetProperty("roomTempFixed", out var fx) && fx.ValueKind != JsonValueKind.Null && ScriptOn(fx);
                    if (!fixedRoom && r.TryGetProperty("outdoorNudge", out var n) && ScriptNum(n, out var nx)) fixedRoom = nx == 0;
                }
            }
            catch { }
            if (double.IsNaN(room) || double.IsInfinity(room)) room = 24;
            if (double.IsNaN(rise) || double.IsInfinity(rise)) rise = 4;
            return (Math.Max(10, Math.Min(40, room)), Math.Max(0, Math.Min(10, rise)), fixedRoom);
        }

        // indoor = clamp(min(outdoor + roomRiseC, roomTempC), 10, 40) from a fresh outdoor temp (outC); roomTempC alone with a
        // fixed room or no fresh outdoor temp (null). Rounded to 0.1 as the script rounds it
        public static double IndoorEstimate((double Room, double Rise, bool Fixed) ip, double? outC)
        {
            double v = ip.Fixed || !outC.HasValue ? ip.Room : Math.Max(10, Math.Min(40, Math.Min(outC.Value + ip.Rise, ip.Room)));
            return Math.Round(v, 1);
        }
    }

    // headless CLI for the location and the built-in preset (used by the checks; no window, no prompt)
    //   --location show|detect|search <query>|manual <query> [--pick <n>] [--lat <x> --lon <y> --name <n>] [--config <json>] [--stub-locator <spec>]
    //   --preset apply <json> "Work (2026-12)"
    public static class ReactiveCli
    {
        static string Opt(string[] args, string name) { int i = Array.IndexOf(args, name); return i >= 0 && i + 1 < args.Length ? args[i + 1] : null; }

        static void Print(ReactiveSettings s, string note)
        {
            Console.WriteLine($"location mode={s.LocationMode} source={ReactiveStore.SourceOf(s)} name=\"{s.Location.Name}\" lat={ReactiveStore.F(s.Location.Latitude)} lon={ReactiveStore.F(s.Location.Longitude)}" +
                $" manual=\"{s.Manual.Name}\" ambient={(s.On["ambientEnabled"] ? "on" : "off")}" + (string.IsNullOrEmpty(note) ? "" : " note=\"" + note + "\""));
        }

        public static int Location(string[] args, string cfg)
        {
            string verb = args.Length > 1 && !args[1].StartsWith("--", StringComparison.Ordinal) ? args[1].ToLowerInvariant() : "show";
            try
            {
                var s = ReactiveStore.Load(cfg);
                switch (verb)
                {
                    case "show": Print(s, null); return 0;
                    case "detect":
                        {
                            var loc = ReactiveStore.MakeLocator(Opt(args, "--stub-locator"));
                            s.LocationMode = ReactiveStore.ModeAuto;
                            var r = ReactiveStore.ResolveAuto(s, loc, CancellationToken.None).GetAwaiter().GetResult();
                            s.Location = r.Place;
                            ReactiveStore.Write(cfg, s);
                            if (loc is StubLocator st && st.LocateCalled && !r.Located && !r.Note.StartsWith("Windows location failed", StringComparison.Ordinal))
                                Console.Error.WriteLine("stub locator: Locate was called");
                            Print(ReactiveStore.Load(cfg), r.Note);
                            return 0;
                        }
                    case "search":
                        {
                            string q = args.Length > 2 ? args[2] : "";
                            var list = ReactiveStore.SearchCity(q, CancellationToken.None).GetAwaiter().GetResult();
                            for (int i = 0; i < list.Count; i++) Console.WriteLine($"{i + 1} {list[i]}");
                            Console.WriteLine($"results={list.Count}");
                            return list.Count > 0 ? 0 : 1;
                        }
                    case "manual":
                        {
                            Place p;
                            string la = Opt(args, "--lat"), lo = Opt(args, "--lon");
                            if (la != null && lo != null)
                                p = new Place { Name = Opt(args, "--name") ?? "custom", Latitude = double.Parse(la, ReactiveStore.Inv), Longitude = double.Parse(lo, ReactiveStore.Inv) };
                            else
                            {
                                string q = args.Length > 2 ? args[2] : "";
                                var list = ReactiveStore.SearchCity(q, CancellationToken.None).GetAwaiter().GetResult();
                                int pick = int.TryParse(Opt(args, "--pick"), out var pk) ? pk : 1;
                                if (pick < 1 || pick > list.Count) { Console.Error.WriteLine($"no result {pick} for {q}"); return 1; }
                                p = list[pick - 1];
                            }
                            s.LocationMode = ReactiveStore.ModeManual; s.Manual = p.Copy(); s.Location = p.Copy();
                            ReactiveStore.Write(cfg, s);
                            Print(ReactiveStore.Load(cfg), null);
                            return 0;
                        }
                }
                Console.Error.WriteLine("usage: --location show|detect|search <query>|manual <query> [--pick n] [--lat x --lon y --name n] [--config <json>] [--stub-locator spec]");
                return 2;
            }
            catch (HttpRequestException ex) { Console.Error.WriteLine("network: " + ex.Message); return 3; }
            catch (TaskCanceledException ex) { Console.Error.WriteLine("network timeout: " + ex.Message); return 3; }
            catch (Exception ex) { Console.Error.WriteLine("location failed: " + ex.Message); return 1; }
        }

        public static int ApplyPreset(string[] args)
        {
            if (args.Length < 4) { Console.Error.WriteLine("usage: --preset apply <json> \"" + ReactiveStore.WorkPreset + "\""); return 2; }
            string cfg = args[2], name = args[3];
            if (!ReactiveStore.IsBuiltIn(name)) { Console.Error.WriteLine($"no built-in preset {name} (built-in: {string.Join(", ", ReactiveStore.BuiltInPresets)})"); return 1; }
            try
            {
                var r = ConfigStore.Save(cfg, ReactiveStore.WorkEdit(ReactiveStore.Load(cfg)));
                if (r.Status == "invalid") { Console.Error.WriteLine("invalid: " + string.Join("; ", r.Errors)); return 1; }
                Console.WriteLine($"preset {ReactiveStore.WorkPreset} {r.Status}" + (r.Changed.Count > 0 ? ": " + string.Join(", ", r.Changed) : ""));
                return 0;
            }
            catch (Exception ex) { Console.Error.WriteLine("apply failed: " + ex.Message); return 1; }
        }

        // --smoke: every new key written with a non-default value to a temp copy, read back equal, the other values kept
        public static string RoundTrip(string cfg)
        {
            string tmp = Path.Combine(Path.GetTempPath(), "fancurve-smoke-" + Environment.ProcessId + ".json");
            try
            {
                File.Copy(cfg, tmp, true);
                var before = ConfigStore.Load(tmp);
                var s = ReactiveStore.Load(tmp);
                foreach (var sw in ReactiveStore.Switches) s.On[sw.Key] = !s.On[sw.Key];
                foreach (var f in ReactiveStore.Fields) s.Num[f.Key] = ReactiveStore.Clamp(f, Math.Abs(s.Num[f.Key] - f.Max) < 1e-9 ? f.Min : s.Num[f.Key] + f.Step);
                s.LocationMode = s.LocationMode == ReactiveStore.ModeAuto ? ReactiveStore.ModeManual : ReactiveStore.ModeAuto;
                s.Manual = new Place { Name = "Da Nang", Latitude = 16.0678, Longitude = 108.2208 };
                s.Location = new Place { Name = "This PC (48.86, 2.35)", Latitude = 48.86, Longitude = 2.35 };
                var keys = ReactiveStore.Write(tmp, s);
                var back = ReactiveStore.Load(tmp);
                if (!back.SameAs(s)) return "reactive roundtrip FAILED (reloaded values differ)";
                var after = ConfigStore.Load(tmp);
                // "other" = every number but the keys this round trip changes on purpose (a config that already holds them,
                // as the live one does once the reactive keys are saved, must not fail on its own values)
                var own = new HashSet<string>(ReactiveStore.Fields.Select(f => f.Key).Concat(ReactiveStore.Switches.Select(w => w.Key))
                    .Concat(new[] { "locationMode", "location", "manualLocation" }), StringComparer.Ordinal);
                string Top(string path) { var t = path.StartsWith("$.", StringComparison.Ordinal) ? path.Substring(2) : path; int i = t.IndexOfAny(new[] { '.', '[' }); return i < 0 ? t : t.Substring(0, i); }
                if (before.Where(kv => !own.Contains(Top(kv.Key))).Any(kv => !after.TryGetValue(kv.Key, out var v) || Math.Abs(v - kv.Value) > 1e-9)) return "reactive roundtrip FAILED (other values changed)";
                if (ReactiveStore.Write(tmp, back).Count != 0) return "reactive roundtrip FAILED (second write not a no-op)";
                return $"reactive roundtrip ok keys={keys.Count}";
            }
            finally { try { File.Delete(tmp); } catch { } }
        }
    }

    public sealed class Field
    {
        public readonly string Path, Label, Unit;
        // the settings group the window shows the box in (an explicit column, never guessed from the path words)
        public readonly string Group;
        public readonly double Min, Max, Step;
        // the value fan-curve.ps1 uses when the key is missing from the file (NaN = none): a window Save may add the key
        public readonly double Default;
        public Field(string path, string label, double min, double max, double step, string unit, string group = "", double def = double.NaN)
        { Path = path; Label = label; Min = min; Max = max; Step = step; Unit = unit; Group = group ?? ""; Default = def; }
        public string Format(double v) => ConfigStore.FormatNumber(v) + (Unit.Length > 0 ? " " + Unit : "");
        // a top-level key with a script default: Save with InsertMissing adds it when the file lacks it
        public bool Insertable => !double.IsNaN(Default) && Path.StartsWith("$.", StringComparison.Ordinal) && Path.IndexOf('.', 2) < 0;
        // typed text of this box: thousands separators only where the range reaches 1000 or the unit is rpm (the one rule
        // the window's number boxes use too: NumberBox.Parse passes Thousands to NumberText)
        public bool Thousands => Unit == "rpm" || Max >= 1000;
        public bool TryParse(string text, out double v) => NumberText.TryParse(text, Thousands, out v);
    }

    // Typed number text, one rule for every box: "3000", "3,000", "3 000" (rpm or any range up to 1000 and more:
    // groups of 3 digits after , or a space), "63.5" or "63,5" (a single comma with one digit after it = decimal comma).
    // "1e4", "4.5k", "0x10", "NaN", "Infinity", an empty box or any other text = invalid (false): the caller keeps the
    // text and marks the box red, never a silent fall back to min.
    public static class NumberText
    {
        static readonly System.Text.RegularExpressions.Regex Plain = new System.Text.RegularExpressions.Regex(@"^[+-]?\d+(\.\d+)?$");
        static readonly System.Text.RegularExpressions.Regex DecimalComma = new System.Text.RegularExpressions.Regex(@"^[+-]?\d+,\d$");
        static readonly System.Text.RegularExpressions.Regex Grouped = new System.Text.RegularExpressions.Regex(@"^[+-]?\d{1,3}([,   ]\d{3})+(\.\d+)?$");

        public static bool TryParse(string text, bool thousands, out double v)
        {
            v = double.NaN;
            string s = (text ?? "").Trim();
            string norm;
            if (s.Length == 0) return false;
            if (Plain.IsMatch(s)) norm = s;
            else if (DecimalComma.IsMatch(s)) norm = s.Replace(',', '.');
            else if (thousands && Grouped.IsMatch(s)) norm = System.Text.RegularExpressions.Regex.Replace(s, @"[,   ]", "");
            else return false;
            if (!double.TryParse(norm, NumberStyles.AllowLeadingSign | NumberStyles.AllowDecimalPoint, CultureInfo.InvariantCulture, out v) ||
                double.IsNaN(v) || double.IsInfinity(v)) { v = double.NaN; return false; }
            return true;
        }
    }

    public sealed class SaveResult
    {
        public string Status = "";               // saved | unchanged | invalid
        public List<string> Errors = new List<string>();
        public List<string> Changed = new List<string>();
    }

    // log text as the app shows or prints it (window "Last log line" and --tail): a log written by an older fan-curve.ps1
    // still ends some lines with the outdoor humidity ("ambient: room=24.5 C humidity=91% (outdoor, ...; humidity does
    // not change the fan)"): humidity drives nothing, so it never reaches the UI or the CLI, and that "room=" value is
    // the outdoor reading, shown as "outdoor=" so it never contradicts the Room (est.) card
    public static class LogText
    {
        public static string NoHumidity(string line) =>
            System.Text.RegularExpressions.Regex.Replace(
                System.Text.RegularExpressions.Regex.Replace(line ?? "", @"\s*;\s*humidity does not change the fan|\s+humidity=\S*", "",
                    System.Text.RegularExpressions.RegexOptions.IgnoreCase),
                @"\bambient: room=", "ambient: outdoor=");
    }

    // One save: number edits by path, the cpuSource choice, the hwinfoEnabled flag, and the whole curve (null = keep).
    public sealed class ConfigEdit
    {
        public Dictionary<string, double> Numbers = new Dictionary<string, double>();
        public Dictionary<string, string> Strings = new Dictionary<string, string>();
        public Dictionary<string, bool> Bools = new Dictionary<string, bool>();
        public List<double[]> Curve;
        // the window's Save: a number edit of a top-level key the file lacks (an Insertable Field, e.g. cpuTargetC) adds
        // that one key before the closing brace; off (the CLI) = an absent key stays "unknown setting"
        public bool InsertMissing;
        // the reactive switches/numbers, locationMode and the location keys (flat, as fan-curve.ps1 reads them); null = keep
        public ReactiveSettings Reactive;
        public int Count => Numbers.Count + Strings.Count + Bools.Count + (Curve != null ? 1 : 0) + (Reactive != null ? 1 : 0);
    }

    public enum TokKind { Number, String, True, False, Null, Object, Array }

    public sealed class Tok
    {
        public int Start, Len;
        public TokKind Kind;
        public string Text = "";                 // string value, or "true"/"false"
    }

    // fan-curve.json is edited in place: only the tokens of changed values are replaced (a number, the cpuSource string,
    // the hwinfoEnabled literal, or the "curve" array when the curve changed); every other byte (BOM, PowerShell
    // ConvertTo-Json indentation, key order, other keys) stays as it was. The curve is written back in the indentation
    // the file already uses, so saving the original points again gives the original bytes.
    public static class ConfigStore
    {
        // Range read from fan-curve.ps1: Get-CurveRpm rounds to 100 rpm and clamps to [minRpm, maxRpm]; Set-FanRpm passes
        // that rpm to razer-cli and Get-FanState reads it back as a byte times 100. The app keeps rpm in 100 rpm steps,
        // minRpm/maxRpm/fallbackRpm in HwMinRpm..HwMaxRpm (hardware range), and every curve rpm in minRpm..maxRpm
        // (the editor slider and the validation use the same minRpm..maxRpm bound).
        public const int RpmStep = 100, HwMinRpm = 2000, HwMaxRpm = 5000, MaxPoints = 16;
        public const double MinTemp = 30, MaxTemp = 100;

        // the settings groups in the order the window shows them (Field.Group is one of these)
        public const string GroupCurve = "Curve", GroupTiming = "Smoothing and timing", GroupTarget = "Target mode",
            GroupBackend = "Backend", GroupCpuWatch = "CPU watch", GroupLegacy = "Legacy";
        public static readonly string[] Groups = { GroupCurve, GroupTiming, GroupTarget, GroupBackend, GroupCpuWatch, GroupLegacy };

        // path, label, min, max, step, unit, group, script default (NaN = not insertable). Target mode ranges: the
        // script clamps (targetMarginC and targetGainRpmPerC at least 0, the two rpm steps at least 100, targetDownEverySec
        // 3..120) with an upper bound the app sets; the temps 40..100 hold HOW-TO-TUNE.md's suggested 65..85 / 60..80
        public static readonly Field[] Settings =
        {
            new Field("$.minRpm", "Min fan", HwMinRpm, HwMaxRpm, RpmStep, "rpm", GroupCurve, 2600),
            new Field("$.maxRpm", "Max fan", HwMinRpm, HwMaxRpm, RpmStep, "rpm", GroupCurve, 5000),
            new Field("$.fallbackRpm", "Fallback fan", HwMinRpm, HwMaxRpm, RpmStep, "rpm", GroupCurve, 4000),
            new Field("$.hysteresisC", "Hysteresis", 0, 10, 1, "°C", GroupTiming, 3),
            new Field("$.avgSamples", "Average of samples", 1, 10, 1, "", GroupTiming, 4),
            new Field("$.intervalSec", "Poll every", 1, 30, 1, "s", GroupTiming, 3),
            new Field("$.cpuTargetC", "CPU target", 40, 100, 1, "°C", GroupTarget, 75),
            new Field("$.gpuTargetC", "GPU target", 40, 100, 1, "°C", GroupTarget, 70),
            new Field("$.targetMarginC", "Hold band under target", 0, 20, 0.5, "°C", GroupTarget, 3),
            new Field("$.targetGainRpmPerC", "Step up per °C over", 0, 2000, 10, "rpm/°C", GroupTarget, 100),
            new Field("$.targetMaxStepRpm", "Largest step up", 100, 3000, RpmStep, "rpm", GroupTarget, 400),
            new Field("$.targetDownStepRpm", "Step down", 100, 3000, RpmStep, "rpm", GroupTarget, 100),
            new Field("$.targetDownEverySec", "Step down at most every", 3, 120, 1, "s", GroupTarget, 15),
            new Field("$.verifyEveryLoops", "Verify fan every", 1, 50, 1, "loops", GroupBackend, 5),
            new Field("$.hwinfoRestartHours", "Restart HWiNFO after", 1, 11, 1, "h", GroupLegacy),
            new Field("$.cpuWatch.tempC", "CPU watch at temp", 50, 100, 1, "°C", GroupCpuWatch),
            new Field("$.cpuWatch.loadPct", "CPU watch at load", 10, 100, 1, "%", GroupCpuWatch),
            new Field("$.cpuWatch.top", "CPU watch logs top", 1, 20, 1, "processes", GroupCpuWatch),
            new Field("$.cpuWatch.cooldownSec", "CPU watch cooldown", 10, 600, 10, "s", GroupCpuWatch),
        };

        // The "Symptom it fixes" column of HOW-TO-TUNE.md by config key, the one copy in the app (a box's tooltip leads
        // with it; a curve cell reads the curve row). Each text is the guide's cell verbatim; app/check-symptoms.py compares them.
        public static readonly IReadOnlyDictionary<string, string> Symptoms = new Dictionary<string, string>
        {
            ["curve"] = "too loud or too hot at a given temp",
            ["minRpm"] = "idle too loud (lower it), idle too warm (raise it)",
            ["maxRpm"] = "fan never reaches full speed: put the top curve point at maxRpm (razer: maxRpm 5000 is its top speed; lhm: maxRpm is the 100 % duty scale, so raising it lowers the duty for the same curve rpm)",
            ["fallbackRpm"] = "too loud or too weak when sensors drop",
            ["intervalSec"] = "reacts too slowly (lower) or log too busy (raise)",
            ["avgSamples"] = "fan follows every spike (raise), reacts late (lower)",
            ["hysteresisC"] = "fan hunting up and down around one temp (raise)",
            ["hysteresisHoldSec"] = "fan stays high too long after load (lower)",
            ["verifyEveryLoops"] = "razer: another tool keeps taking the fan (lower); lhm: none, fix GCC's fan profile (section 2)",
            ["riseC"] = "boost fires too often (raise), load gets hot before the fan reacts (lower)",
            ["boostMinTempC"] = "boost noise at idle or light load (raise), warm load gets hot before the fan reacts (lower)",
            ["boostRpm"] = "spikes reach the hot band (raise), boost too loud (lower)",
            ["boostHoldSec"] = "short bursts of noise (lower)",
            ["rampDownStep"] = "fan stays loud long after load (raise)",
            ["rampDownEverySec"] = "slow to quiet down (lower), audible stepping (raise)",
            ["roomTempC"] = "floor wrong for your room in hot weather (set the temp your AC holds)",
            ["ambientBaseC"] = "floor kicks in too early (raise)",
            ["ambientRpmPerC"] = "room heat makes idle too loud (lower) or too warm (raise)",
            ["ambientEverySec"] = "none for the fan; network use",
            ["cpuTargetC"] = "CPU sits in the hot band (lower)",
            ["gpuTargetC"] = "GPU sits in the hot band (lower)",
            ["targetMarginC"] = "fan hunting in target mode (raise)",
            ["targetGainRpmPerC"] = "overshoots the target under load (raise)",
            ["targetMaxStepRpm"] = "fan surges in big jumps (lower)",
            ["targetDownStepRpm"] = "slow to quiet after load (raise)",
            ["targetDownEverySec"] = "stepping down audible or hunting (raise)",
        };

        // "$.maxRpm", "maxRpm" or a curve cell "$.curve.2.1" -> its symptom text; null = the guide gives none
        public static string SymptomOf(string path)
        {
            var k = (path ?? "").StartsWith("$.", StringComparison.Ordinal) ? path.Substring(2) : path ?? "";
            if (k.StartsWith("curve.", StringComparison.Ordinal)) k = "curve";
            return Symptoms.TryGetValue(k, out var s) ? s : null;
        }

        // string settings with their allowed values (fan-curve.ps1 lowercases cpuSource; any value but throttlestop skips the log)
        public static readonly Dictionary<string, string[]> Choices = new Dictionary<string, string[]>
        {
            ["$.cpuSource"] = new[] { "throttlestop", "lhm", "hwinfo" },
        };
        public static readonly string[] Flags = { "$.hwinfoEnabled" };

        public static string FormatNumber(double v) =>
            Math.Abs(v - Math.Round(v)) < 1e-9 && Math.Abs(v) < 1e15
                ? ((long)Math.Round(v)).ToString(CultureInfo.InvariantCulture)
                : v.ToString("R", CultureInfo.InvariantCulture);

        public static double Get(IDictionary<string, double> v, string key, double fallback) =>
            v.TryGetValue(key, out double x) ? x : fallback;

        public static int CurveCount(IDictionary<string, double> v)
        {
            int n = 0;
            while (v.ContainsKey($"$.curve.{n}.0") && v.ContainsKey($"$.curve.{n}.1")) n++;
            return n;
        }

        public static List<double[]> CurveOf(IDictionary<string, double> v)
        {
            var c = new List<double[]>();
            for (int i = 0, n = CurveCount(v); i < n; i++) c.Add(new[] { v[$"$.curve.{i}.0"], v[$"$.curve.{i}.1"] });
            return c;
        }

        public static void SetCurve(IDictionary<string, double> v, IList<double[]> c)
        {
            foreach (var k in v.Keys.Where(k => k.StartsWith("$.curve.", StringComparison.Ordinal)).ToList()) v.Remove(k);
            for (int i = 0; i < c.Count; i++) { v[$"$.curve.{i}.0"] = c[i][0]; v[$"$.curve.{i}.1"] = c[i][1]; }
        }

        public static bool SameCurve(IList<double[]> a, IList<double[]> b) =>
            a.Count == b.Count && a.Zip(b, (x, y) => Math.Abs(x[0] - y[0]) < 1e-9 && Math.Abs(x[1] - y[1]) < 1e-9).All(ok => ok);

        public static string CurveText(IList<double[]> c) =>
            string.Join(",", c.Select(p => FormatNumber(p[0]) + ":" + FormatNumber(p[1])));

        // "55:3000,65:3500" -> points
        public static bool TryParseCurve(string s, out List<double[]> c)
        {
            c = new List<double[]>();
            foreach (var part in (s ?? "").Split(new[] { ',', ';' }, StringSplitOptions.RemoveEmptyEntries))
            {
                var tr = part.Split(':');
                if (tr.Length != 2 ||
                    !double.TryParse(tr[0].Trim(), NumberStyles.Float, CultureInfo.InvariantCulture, out double t) ||
                    !double.TryParse(tr[1].Trim(), NumberStyles.Float, CultureInfo.InvariantCulture, out double r)) return false;
                c.Add(new[] { t, r });
            }
            return true;
        }

        // curve rpm bound is minRpm..maxRpm of the config (not the 2000..5000 hardware range)
        public static List<Field> CurveFields(int n, double minRpm, double maxRpm)
        {
            double lo = Math.Min(minRpm, maxRpm), hi = Math.Max(minRpm, maxRpm);
            var list = new List<Field>();
            for (int i = 0; i < n; i++)
            {
                list.Add(new Field($"$.curve.{i}.0", $"Point {i + 1} temp", MinTemp, MaxTemp, 1, "°C", GroupCurve));
                list.Add(new Field($"$.curve.{i}.1", $"Point {i + 1} fan", lo, hi, RpmStep, "rpm", GroupCurve));
            }
            return list;
        }

        public static List<Field> AllFields(IDictionary<string, double> v) =>
            CurveFields(CurveCount(v), Get(v, "$.minRpm", HwMinRpm), Get(v, "$.maxRpm", HwMaxRpm))
                .Concat(Settings.Where(f => v.ContainsKey(f.Path))).ToList();

        public static int BomLength(byte[] b) => b.Length >= 3 && b[0] == 0xEF && b[1] == 0xBB && b[2] == 0xBF ? 3 : 0;

        public static Dictionary<string, double> Load(string path)
        {
            var b = File.ReadAllBytes(path);
            int bom = BomLength(b);
            HeaderConfig.ThrowOnCaseDup(Encoding.UTF8.GetString(b, bom, b.Length - bom));   // throws on a key repeated with a different case (the script's ConvertFrom-Json refuses it)
            return Values(b, NumberSpans(b));
        }

        // string and true/false settings by path ("$.cpuSource" -> "throttlestop", "$.hwinfoEnabled" -> "false")
        public static Dictionary<string, string> LoadTexts(string path) =>
            Tokens(File.ReadAllBytes(path)).Where(kv => kv.Value.Kind == TokKind.String || kv.Value.Kind == TokKind.True || kv.Value.Kind == TokKind.False)
                .ToDictionary(kv => kv.Key, kv => kv.Value.Text);

        static Dictionary<string, double> Values(byte[] b, Dictionary<string, (int Start, int Len)> spans) =>
            spans.ToDictionary(kv => kv.Key, kv => ParseAt(b, kv.Value));

        static double ParseAt(byte[] b, (int Start, int Len) s) =>
            double.Parse(Encoding.UTF8.GetString(b, s.Start, s.Len), NumberStyles.Float, CultureInfo.InvariantCulture);

        // fan-curve.json is read as plain JSON only (no comments, no trailing commas), the same rules as the script's
        // ConvertFrom-Json: --validate and the editor refuse a file the fan task could not start with
        public static readonly JsonReaderOptions PlainJson = new JsonReaderOptions { AllowTrailingCommas = false, CommentHandling = JsonCommentHandling.Disallow };

        // path ("$.curve.1.0", "$.cpuWatch.tempC") -> byte span of its number token
        public static Dictionary<string, (int Start, int Len)> NumberSpans(byte[] json) =>
            Tokens(json).Where(kv => kv.Value.Kind == TokKind.Number).ToDictionary(kv => kv.Key, kv => (kv.Value.Start, kv.Value.Len));

        // path -> token span in the file bytes (offsets include a leading UTF-8 BOM); containers span [ to ] / { to }
        public static Dictionary<string, Tok> Tokens(byte[] json)
        {
            var res = new Dictionary<string, Tok>();
            int off = BomLength(json);
            var r = new Utf8JsonReader(new ReadOnlySpan<byte>(json, off, json.Length - off),
                PlainJson);
            var path = new List<string>();
            var kinds = new List<int>();   // -1 object, n >= 0 array (next index)
            var starts = new List<int>();
            string prop = null;
            while (r.Read())
            {
                var t = r.TokenType;
                if (t == JsonTokenType.PropertyName) { prop = r.GetString(); continue; }
                if (t == JsonTokenType.EndObject || t == JsonTokenType.EndArray)
                {
                    int s0 = starts[starts.Count - 1];
                    res[string.Join(".", path)] = new Tok
                    {
                        Start = s0, Len = off + (int)r.TokenStartIndex + 1 - s0,
                        Kind = t == JsonTokenType.EndObject ? TokKind.Object : TokKind.Array,
                    };
                    path.RemoveAt(path.Count - 1); kinds.RemoveAt(kinds.Count - 1); starts.RemoveAt(starts.Count - 1);
                    continue;
                }
                string seg;
                if (kinds.Count == 0) seg = "$";
                else if (kinds[kinds.Count - 1] < 0) seg = prop;
                else { seg = kinds[kinds.Count - 1].ToString(CultureInfo.InvariantCulture); kinds[kinds.Count - 1]++; }
                string full = path.Count == 0 ? seg : string.Join(".", path) + "." + seg;
                int start = off + (int)r.TokenStartIndex;
                switch (t)
                {
                    case JsonTokenType.Number: res[full] = new Tok { Start = start, Len = r.ValueSpan.Length, Kind = TokKind.Number }; break;
                    case JsonTokenType.String: res[full] = new Tok { Start = start, Len = r.ValueSpan.Length + 2, Kind = TokKind.String, Text = r.GetString() }; break;
                    case JsonTokenType.True: res[full] = new Tok { Start = start, Len = 4, Kind = TokKind.True, Text = "true" }; break;
                    case JsonTokenType.False: res[full] = new Tok { Start = start, Len = 5, Kind = TokKind.False, Text = "false" }; break;
                    case JsonTokenType.Null: res[full] = new Tok { Start = start, Len = 4, Kind = TokKind.Null }; break;
                    case JsonTokenType.StartObject: path.Add(seg); kinds.Add(-1); starts.Add(start); break;
                    case JsonTokenType.StartArray: path.Add(seg); kinds.Add(0); starts.Add(start); break;
                }
            }
            return res;
        }

        static void FieldErrors(Field f, double x, List<string> e, bool range = true)
        {
            if (range && (x < f.Min || x > f.Max)) e.Add($"{f.Label}: {FormatNumber(x)} is outside {FormatNumber(f.Min)} to {FormatNumber(f.Max)}");
            if (f.Step >= 1 && Math.Abs(x - Math.Round(x)) > 1e-9) e.Add($"{f.Label}: must be a whole number");
            if (f.Unit == "rpm" && Math.Abs(x % RpmStep) > 1e-9) e.Add($"{f.Label}: must be a multiple of {RpmStep} rpm (the script rounds to {RpmStep})");
        }

        // curve rules: 2..MaxPoints points, temps rising, rpm never going down, every rpm inside minRpm..maxRpm
        public static List<string> CurveErrors(IList<double[]> c, double min, double max)
        {
            var e = new List<string>();
            if (c.Count < 2) e.Add("Curve: needs at least 2 points");
            if (c.Count > MaxPoints) e.Add($"Curve: at most {MaxPoints} points");
            var fields = CurveFields(c.Count, min, max);
            for (int i = 0; i < c.Count; i++)
            {
                double t = c[i][0], r = c[i][1];
                FieldErrors(fields[2 * i], t, e);
                FieldErrors(fields[2 * i + 1], r, e, false);
                if (r < min || r > max)
                    e.Add($"Point {i + 1}: {FormatNumber(r)} rpm is outside min/max fan ({FormatNumber(min)} to {FormatNumber(max)} rpm)");
                if (i == 0) continue;
                double pt = c[i - 1][0], pr = c[i - 1][1];
                if (t <= pt) e.Add($"Point {i + 1}: temp {FormatNumber(t)} °C must be above point {i} ({FormatNumber(pt)} °C)");
                if (r < pr) e.Add($"Point {i + 1}: {FormatNumber(r)} rpm is below point {i} ({FormatNumber(pr)} rpm), the curve must not go down");
            }
            return e;
        }

        // target false: "mode" is not "target", so the Target mode numbers drive nothing, the window hides them and a value
        // out of range there never blocks a save of something else
        public static List<string> Validate(IDictionary<string, double> v, bool target = true)
        {
            var e = new List<string>();
            foreach (var f in Settings.Where(f => v.ContainsKey(f.Path) && (target || f.Group != GroupTarget))) FieldErrors(f, v[f.Path], e);
            double min = Get(v, "$.minRpm", HwMinRpm), max = Get(v, "$.maxRpm", HwMaxRpm);
            if (min > max) e.Add($"Min fan {FormatNumber(min)} rpm is above max fan {FormatNumber(max)} rpm");
            e.AddRange(CurveErrors(CurveOf(v), min, max));
            return e;
        }

        public static SaveResult Save(string path, IDictionary<string, double> edits) =>
            Save(path, new ConfigEdit { Numbers = new Dictionary<string, double>(edits) });

        // Applies edits to the file on disk (re-read now, so values changed elsewhere and not edited here are kept).
        // Writes <file>.bak with the previous bytes before replacing the file; invalid or no-op edits write nothing.
        // v1.1.0: under fan-curve.json.lock (ConfigLock), the lock fan-curve.ps1 takes when it adds or reloads "headers"
        public static SaveResult Save(string path, ConfigEdit edit)
        {
            using (ConfigLock.Take(path)) return SaveUnlocked(path, edit);
        }

        static SaveResult SaveUnlocked(string path, ConfigEdit edit)
        {
            if (edit.Reactive != null) return SaveWithReactive(path, edit);
            var res = new SaveResult();
            byte[] b = File.ReadAllBytes(path);
            var toks = Tokens(b);
            var spans = toks.Where(kv => kv.Value.Kind == TokKind.Number).ToDictionary(kv => kv.Key, kv => (kv.Value.Start, kv.Value.Len));
            var values = Values(b, spans);
            var oldCurve = CurveOf(values);
            var inserts = new List<string>();
            foreach (var kv in edit.Numbers)
            {
                if (!spans.ContainsKey(kv.Key))
                {
                    var nf = edit.InsertMissing ? Settings.FirstOrDefault(f => f.Path == kv.Key && f.Insertable) : null;
                    if (nf == null) res.Errors.Add($"unknown setting {kv.Key}");
                    else if (toks.ContainsKey(kv.Key)) res.Errors.Add($"{kv.Key} is not a number in the file");
                    else { values[kv.Key] = kv.Value; if (Math.Abs(kv.Value - nf.Default) > 1e-9) inserts.Add(kv.Key); }
                }
                else if (edit.Curve != null && kv.Key.StartsWith("$.curve.", StringComparison.Ordinal)) res.Errors.Add($"{kv.Key}: edit the curve as a whole or point by point, not both");
                else values[kv.Key] = kv.Value;
            }
            var strings = new Dictionary<string, string>();
            foreach (var kv in edit.Strings)
            {
                string v = (kv.Value ?? "").Trim().ToLowerInvariant();
                if (!Choices.TryGetValue(kv.Key, out var allowed)) res.Errors.Add($"unknown setting {kv.Key}");
                else if (!toks.TryGetValue(kv.Key, out var tk) || tk.Kind != TokKind.String) res.Errors.Add($"{kv.Key} is not a text value in the file");
                else if (!allowed.Contains(v)) res.Errors.Add($"{kv.Key}: {kv.Value} is not one of {string.Join(", ", allowed)}");
                else strings[kv.Key] = v;
            }
            foreach (var kv in edit.Bools)
            {
                if (!Flags.Contains(kv.Key)) res.Errors.Add($"unknown setting {kv.Key}");
                else if (!toks.TryGetValue(kv.Key, out var tk) || (tk.Kind != TokKind.True && tk.Kind != TokKind.False)) res.Errors.Add($"{kv.Key} is not true/false in the file");
            }
            Tok curveTok = null;
            if (edit.Curve != null)
            {
                if (!toks.TryGetValue("$.curve", out curveTok) || curveTok.Kind != TokKind.Array) res.Errors.Add("no curve array in the file");
                else if (edit.Curve.Any(p => p == null || p.Length != 2)) res.Errors.Add("Curve: every point needs a temp and an rpm");
                else SetCurve(values, edit.Curve);
            }
            bool target = (toks.TryGetValue("$.mode", out var modeTok) && modeTok.Kind == TokKind.String && string.Equals(modeTok.Text.Trim(), "target", StringComparison.OrdinalIgnoreCase))
                || edit.Numbers.Keys.Any(k => Settings.Any(f => f.Path == k && f.Group == GroupTarget));
            if (res.Errors.Count == 0) res.Errors.AddRange(Validate(values, target));
            if (res.Errors.Count > 0) { res.Status = "invalid"; return res; }

            var reps = new List<(int Start, int Len, byte[] Bytes, string Key)>();
            foreach (var kv in edit.Numbers.Where(x => spans.ContainsKey(x.Key)))
                if (Math.Abs(ParseAt(b, spans[kv.Key]) - kv.Value) > 1e-9)
                    reps.Add((spans[kv.Key].Start, spans[kv.Key].Len, Encoding.UTF8.GetBytes(FormatNumber(kv.Value)), kv.Key));
            foreach (var kv in strings)
            {
                var tk = toks[kv.Key];
                if (!string.Equals(tk.Text.Trim(), kv.Value, StringComparison.OrdinalIgnoreCase))
                    reps.Add((tk.Start, tk.Len, JsonSerializer.SerializeToUtf8Bytes(kv.Value), kv.Key));
            }
            foreach (var kv in edit.Bools)
            {
                var tk = toks[kv.Key];
                if ((tk.Kind == TokKind.True) != kv.Value) reps.Add((tk.Start, tk.Len, Encoding.UTF8.GetBytes(kv.Value ? "true" : "false"), kv.Key));
            }
            if (curveTok != null && !SameCurve(oldCurve, edit.Curve))
                reps.Add((curveTok.Start, curveTok.Len, RenderCurve(b, curveTok, edit.Curve), "$.curve"));
            if (inserts.Count > 0)
            {
                // an absent key at a value other than the script default: added after the root object's last value, in the
                // file's own newline and indent, "key":  value as PowerShell ConvertTo-Json writes it; no other byte moves
                var end = RootEnd(b);
                if (end.At < 0) { res.Errors.Add("no top-level object to add " + string.Join(", ", inserts) + " to"); res.Status = "invalid"; return res; }
                for (int i = 0; i < inserts.Count; i++)
                    reps.Add((end.At, 0, Encoding.UTF8.GetBytes((i == 0 && end.Empty ? "" : ",") + end.Nl + end.Indent + "\"" +
                        inserts[i].Substring(2) + "\":  " + FormatNumber(edit.Numbers[inserts[i]])), inserts[i]));
            }
            if (reps.Count == 0) { res.Status = "unchanged"; return res; }

            using (var ms = new MemoryStream())
            {
                int pos = 0;
                foreach (var rp in reps.OrderBy(x => x.Start))
                {
                    ms.Write(b, pos, rp.Start - pos);
                    ms.Write(rp.Bytes, 0, rp.Bytes.Length);
                    pos = rp.Start + rp.Len;
                    res.Changed.Add(rp.Key);
                }
                ms.Write(b, pos, b.Length - pos);
                File.WriteAllBytes(path + ".bak", b);
                string tmp = path + ".tmp";
                File.WriteAllBytes(tmp, ms.ToArray());
                File.Move(tmp, path, true);
            }
            res.Status = "saved";
            return res;
        }

        // where a new top-level key goes: right after the root object's last value (At = -1: no root object)
        static (int At, bool Empty, string Nl, string Indent) RootEnd(byte[] b)
        {
            int off = b.Length >= 3 && b[0] == 0xEF && b[1] == 0xBB && b[2] == 0xBF ? 3 : 0;
            bool Ws(byte c) => c == ' ' || c == '\t' || c == '\r' || c == '\n';
            int s = off; while (s < b.Length && Ws(b[s])) s++;
            int i = b.Length - 1; while (i >= off && Ws(b[i])) i--;
            if (s >= b.Length || b[s] != (byte)'{' || i <= s || b[i] != (byte)'}') return (-1, false, null, null);
            int j = i - 1; while (j > s && Ws(b[j])) j--;
            string text = Encoding.UTF8.GetString(b, off, b.Length - off);
            string nl = text.Contains("\r\n") ? "\r\n" : "\n", indent = "    ";
            int q = text.IndexOf('"');
            if (q > 0)
            {
                int ls = text.LastIndexOfAny(new[] { '\n', '{' }, q - 1) + 1;
                string ind = text.Substring(ls, q - ls);
                if (ind.Length > 0 && ind.Trim().Length == 0) indent = ind;
            }
            return (j + 1, j == s, nl, indent);
        }

        // the curve array in the layout the file uses: PowerShell ConvertTo-Json style (one value per line, indented
        // from the column of the opening bracket) when the array spans lines, else one line
        static byte[] RenderCurve(byte[] b, Tok tk, IList<double[]> c)
        {
            int end = tk.Start + tk.Len;
            int nlAt = Array.IndexOf(b, (byte)'\n', tk.Start, tk.Len);
            if (nlAt < 0)
                return Encoding.UTF8.GetBytes("[" + string.Join(", ", c.Select(p => "[" + FormatNumber(p[0]) + ", " + FormatNumber(p[1]) + "]")) + "]");
            string nl = nlAt > 0 && b[nlAt - 1] == (byte)'\r' ? "\r\n" : "\n";
            int ls = tk.Start;
            while (ls > 0 && b[ls - 1] != (byte)'\n') ls--;
            int col = tk.Start - ls, ic = 0;
            for (int p = nlAt + 1; p < end && (b[p] == (byte)' ' || b[p] == (byte)'\t'); p++) ic++;
            int unit = ic > col ? ic - col : 4;
            string pad1 = new string(' ', col + unit), pad2 = new string(' ', col + 2 * unit);
            var sb = new StringBuilder("[").Append(nl);
            for (int i = 0; i < c.Count; i++)
            {
                sb.Append(pad1).Append('[').Append(nl)
                  .Append(pad2).Append(FormatNumber(c[i][0])).Append(',').Append(nl)
                  .Append(pad2).Append(FormatNumber(c[i][1])).Append(nl)
                  .Append(pad1).Append(']');
                if (i < c.Count - 1) sb.Append(',');
                sb.Append(nl);
            }
            sb.Append(new string(' ', col)).Append(']');
            return Encoding.UTF8.GetBytes(sb.ToString());
        }

        // the token edits first (validated as before), then the reactive keys (changed or added ones only);
        // <file>.bak keeps the bytes from before both
        static SaveResult SaveWithReactive(string path, ConfigEdit edit)
        {
            byte[] before = File.ReadAllBytes(path);
            var errs = ReactiveStore.Errors(edit.Reactive);
            if (errs.Count > 0) return new SaveResult { Status = "invalid", Errors = errs };
            var rest = new ConfigEdit { Numbers = edit.Numbers, Strings = edit.Strings, Bools = edit.Bools, Curve = edit.Curve };
            var r = rest.Count > 0 ? SaveUnlocked(path, rest) : new SaveResult { Status = "unchanged" };
            if (r.Status == "invalid") return r;
            var keys = ReactiveStore.Write(path, edit.Reactive);
            if (keys.Count > 0)
            {
                File.WriteAllBytes(path + ".bak", before);
                r.Changed.AddRange(keys); r.Status = "saved";
            }
            return r;
        }

        // ---- presets: presets.json next to fan-curve.json, { "presets": { "<name>": [[temp, rpm], ...] } } ----
        public static string PresetsPath(string cfgPath) =>
            Path.Combine(Path.GetDirectoryName(Path.GetFullPath(cfgPath)), "presets.json");

        public static SortedDictionary<string, List<double[]>> LoadPresets(string cfgPath)
        {
            var res = new SortedDictionary<string, List<double[]>>(StringComparer.OrdinalIgnoreCase);
            string p = PresetsPath(cfgPath);
            if (!File.Exists(p)) return res;
            var b = File.ReadAllBytes(p);
            int off = BomLength(b);
            if (b.Length - off == 0) return res;
            using (var d = JsonDocument.Parse(new ReadOnlyMemory<byte>(b, off, b.Length - off),
                new JsonDocumentOptions { AllowTrailingCommas = true, CommentHandling = JsonCommentHandling.Skip }))
            {
                if (d.RootElement.ValueKind != JsonValueKind.Object || !d.RootElement.TryGetProperty("presets", out var ps) || ps.ValueKind != JsonValueKind.Object) return res;
                foreach (var pr in ps.EnumerateObject())
                {
                    if (pr.Value.ValueKind != JsonValueKind.Array) continue;
                    var c = new List<double[]>();
                    bool ok = true;
                    foreach (var pt in pr.Value.EnumerateArray())
                    {
                        if (pt.ValueKind != JsonValueKind.Array || pt.GetArrayLength() != 2 ||
                            pt[0].ValueKind != JsonValueKind.Number || pt[1].ValueKind != JsonValueKind.Number) { ok = false; break; }
                        c.Add(new[] { pt[0].GetDouble(), pt[1].GetDouble() });
                    }
                    if (ok) res[pr.Name] = c;
                }
            }
            return res;
        }

        // validates the curve against minRpm..maxRpm (as the editor has them), then adds or replaces the preset; [] = saved
        public static List<string> SavePreset(string cfgPath, string name, IList<double[]> curve, double minRpm, double maxRpm)
        {
            var e = new List<string>();
            name = (name ?? "").Trim();
            if (name.Length == 0 || name.Length > 40) e.Add("Preset name: 1 to 40 characters");
            e.AddRange(CurveErrors(curve, minRpm, maxRpm));
            if (e.Count > 0) return e;
            var all = LoadPresets(cfgPath);
            all[name] = curve.Select(p => new[] { p[0], p[1] }).ToList();
            WritePresets(cfgPath, all);
            return e;
        }

        public static bool DeletePreset(string cfgPath, string name)
        {
            var all = LoadPresets(cfgPath);
            if (!all.Remove((name ?? "").Trim())) return false;
            WritePresets(cfgPath, all);
            return true;
        }

        static void WritePresets(string cfgPath, IDictionary<string, List<double[]>> all)
        {
            string p = PresetsPath(cfgPath);
            using (var ms = new MemoryStream())
            {
                using (var w = new Utf8JsonWriter(ms, new JsonWriterOptions { Indented = true }))
                {
                    w.WriteStartObject();
                    w.WriteStartObject("presets");
                    foreach (var kv in all)
                    {
                        w.WriteStartArray(kv.Key);
                        foreach (var pt in kv.Value) { w.WriteStartArray(); w.WriteNumberValue(pt[0]); w.WriteNumberValue(pt[1]); w.WriteEndArray(); }
                        w.WriteEndArray();
                    }
                    w.WriteEndObject();
                    w.WriteEndObject();
                }
                string tmp = p + ".tmp";
                File.WriteAllBytes(tmp, ms.ToArray());
                File.Move(tmp, p, true);
            }
        }
    }
}
