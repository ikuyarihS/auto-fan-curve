// Fans: the dashboard's per-header cards (every board fan and pump: rpm, role, percent set, source temp; every temp)
// and the Settings panel's Fans section (each header's role, source, limits and curve, edited in fan-curve.json
// "headers"; the running script reads a save within one poll). app/DESIGN.md, "Fans".
using System;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using System.Text.Json.Nodes;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Media;
using SH = System.Windows.Shapes;

namespace FanCurveApp
{
    public sealed partial class MainWindow
    {
        const string GlyphFans = "", GlyphTemps = "";
        static readonly CultureInfo Inv = CultureInfo.InvariantCulture;
        readonly StackPanel fanRows = new StackPanel();
        readonly TextBlock fanEmptyText = Small(), fanStaleText = Small();
        readonly WrapPanel tempWrap = new WrapPanel();
        Border fansCard, tempsCard, curvesCard;
        // the single rpm curve's chart and Fan stat card: hidden while the fan task runs per-header control (fan-status.json
        // lists headers), where that curve drives nothing; the per-header curves card shows instead
        Border legacyFanCard, legacyChartCard;
        // the Fan curves cells: one or two star columns, each row as tall as its own tallest cell (v1.1.1, gate note 3: a
        // UniformGrid gave every row the tallest cell's height, an empty band under a shorter cell at 390 px)
        readonly Grid curveGrid = new Grid();
        int curveCols = 1;
        void LayoutCurves(int cols)
        {
            curveCols = cols;
            curveGrid.ColumnDefinitions.Clear(); curveGrid.RowDefinitions.Clear();
            for (int i = 0; i < cols; i++) curveGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            int n = curveGrid.Children.Count, rows = (n + cols - 1) / cols;
            for (int r = 0; r < rows; r++) curveGrid.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
            for (int i = 0; i < n; i++)
            {
                var el = (FrameworkElement)curveGrid.Children[i];
                Grid.SetRow(el, i / cols); Grid.SetColumn(el, i % cols);
                // a gap between cells only: none after the last column and none under the last row (the card's own padding)
                el.Margin = new Thickness(0, 0, i % cols == cols - 1 ? 0 : Tokens.S4, i / cols == rows - 1 ? 0 : Tokens.S4);
            }
        }
        public bool PerHeaderView { get; private set; }
        FanStatus fanStatus;
        List<JsonObject> hdrWork = new List<JsonObject>();
        List<JsonObject> hdrBase = new List<JsonObject>();
        string hdrSaved = "[]", hdrLoadError;
        readonly ComboBox hdrPick = new ComboBox { MinWidth = 200, MaxWidth = Tokens.BoxMax + Tokens.S6 * 2, HorizontalAlignment = HorizontalAlignment.Left };
        readonly StackPanel hdrForm = new StackPanel();
        // the header charts (Settings > Fans and each Fan curves cell) are the Curve chart's drawing (PlotCurve), at the
        // height its labels need: two rows under the plot (ticks, axis title), the "now" label row over it
        const double HeaderChartH = 220;
        readonly Canvas hdrChart = new Canvas { Height = HeaderChartH, ClipToBounds = true, Margin = new Thickness(0, Tokens.S2, 0, 0) };
        readonly TextBlock hdrNowText = Small(), hdrNoneText = Small(), hdrWhyText = WhyLine();
        bool hdrBuilding;
        int hdrIndex; bool hdrPicked;
        StackPanel fansEditor;

        // Fans off (Settings > Fans and the dashboard's Fans, Temperatures and Fan curves cards) where the fan task never
        // runs per-header control (fan-curve.ps1 Initialize-Headers, Get-HeaderSkip): the razer backend (the config's
        // "backend" or the log's), Razer keys in the config (razerCli, pid) or a laptop (a battery) with no "headers";
        // "perHeader": true keeps Fans on (except on the razer backend). A laptop's Settings then shows no empty Fans card
        bool fansOff, fansApplied;
        string logBackend = "";
        public bool FansOff => fansOff;

        void UpdateFansOff()
        {
            var k = FansConfigKeys(cfgPath);
            bool off = k.Backend == "razer" || logBackend == "razer" || (!k.PerHeader && (k.RazerKeys || (hdrWork.Count == 0 && HasBattery())));
            if (fansApplied && off == fansOff) return;
            fansOff = off; fansApplied = true;
            int fi = Array.IndexOf(SectionKeys, "fans");
            if (fi >= 0 && fi < sectionBtns.Count) sectionBtns[fi].Visibility = off ? Visibility.Collapsed : Visibility.Visible;
            if (secHead != null) secHead.Columns = Math.Max(1, sectionBtns.Count(b => b.Visibility == Visibility.Visible));
            ShowSection(curSection);
        }

        // the config keys the script's Get-HeaderSkip reads, matched as PowerShell does (key case ignored; razerCli any
        // non-empty value, pid any truthy value, perHeader only a JSON true); an unreadable file = none of them
        static (string Backend, bool RazerKeys, bool PerHeader) FansConfigKeys(string cfgPath)
        {
            try
            {
                using (var d = System.Text.Json.JsonDocument.Parse(System.IO.File.ReadAllText(cfgPath), new System.Text.Json.JsonDocumentOptions { AllowTrailingCommas = true, CommentHandling = System.Text.Json.JsonCommentHandling.Skip }))
                {
                    var o = d.RootElement;
                    if (o.ValueKind != System.Text.Json.JsonValueKind.Object) return ("", false, false);
                    System.Text.Json.JsonElement? Get(string name)
                    {
                        foreach (var p in o.EnumerateObject()) if (string.Equals(p.Name, name, StringComparison.OrdinalIgnoreCase)) return p.Value;
                        return null;
                    }
                    bool Truthy(System.Text.Json.JsonElement? e)
                    {
                        if (e == null) return false;
                        var v = e.Value;
                        switch (v.ValueKind)
                        {
                            case System.Text.Json.JsonValueKind.String: return v.GetString().Length > 0;
                            case System.Text.Json.JsonValueKind.Number: return v.GetDouble() != 0;
                            case System.Text.Json.JsonValueKind.True: return true;
                            case System.Text.Json.JsonValueKind.Array: return v.GetArrayLength() > 0;
                            case System.Text.Json.JsonValueKind.Object: return true;
                            default: return false;
                        }
                    }
                    var b = Get("backend");
                    string backend = b != null && b.Value.ValueKind == System.Text.Json.JsonValueKind.String ? b.Value.GetString().Trim().ToLowerInvariant() : "";
                    var cli = Get("razerCli");
                    bool cliSet = cli != null && cli.Value.ValueKind != System.Text.Json.JsonValueKind.Null && !(cli.Value.ValueKind == System.Text.Json.JsonValueKind.String && cli.Value.GetString().Length == 0);
                    var ph = Get("perHeader");
                    return (backend, cliSet || Truthy(Get("pid")), ph != null && ph.Value.ValueKind == System.Text.Json.JsonValueKind.True);
                }
            }
            catch { return ("", false, false); }
        }

        [System.Runtime.InteropServices.StructLayout(System.Runtime.InteropServices.LayoutKind.Sequential)]
        struct PowerStatus { public byte ACLineStatus, BatteryFlag, BatteryLifePercent, SystemStatusFlag; public int BatteryLifeTime, BatteryFullLifeTime; }
        [System.Runtime.InteropServices.DllImport("kernel32.dll")]
        static extern bool GetSystemPowerStatus(out PowerStatus s);
        // a battery = a laptop (BatteryFlag 128 = no system battery); a failed or unknown (255) read counts as a laptop, as
        // the script's failed Win32_Battery query does. FANCURVE_TEST_BATTERY=1 or 0 is the tests' mock
        static bool HasBattery()
        {
            var t = Environment.GetEnvironmentVariable("FANCURVE_TEST_BATTERY");
            if (t == "0" || t == "1") return t == "1";
            try { return !GetSystemPowerStatus(out var s) || s.BatteryFlag != 128; } catch { return true; }
        }

        public bool HeadersDirty => hdrLoadError == null && HeaderConfig.Text(hdrWork) != hdrSaved;
        public List<string> HeaderErrors() => hdrWork.SelectMany(HeaderConfig.Errors).ToList();

        // the shared formatter (Shown): percent whole, temps one decimal
        static string Pct(double v) => Shown.Pct(v);
        static string Temp(double v) => Shown.TempC(v);
        // the header picker's item: the name, then the role in brackets unless the name already ends with it
        // ("System Fan #4 / Pump", not "System Fan #4 / Pump  (Pump)", which cuts in the 360 px Settings panel)
        static string PickText(JsonObject h)
        {
            string name = HeaderConfig.Match(h), role = RoleWord(HeaderConfig.Role(h));
            return name.EndsWith(role, StringComparison.OrdinalIgnoreCase) ? name : name + "  (" + role + ")";
        }

        static string RoleWord(string r)
        {
            switch (r)
            {
                case "radiator": return "Radiator";
                case "case": return "Case fans";
                case "pump": return "Pump";
                case "empty": return "Empty";
                case "ignore": return "Ignored";
                default: return r.Length > 0 ? char.ToUpperInvariant(r[0]) + r.Substring(1) : "Header";
            }
        }
        // a source key as words: cpu -> CPU, "gpu,board" -> hotter of GPU and board, board.vrmmos -> the temp's own name
        string SourceWord(IList<string> src)
        {
            string one(string k)
            {
                switch (k) { case "cpu": return "CPU"; case "gpu": return "GPU"; case "board": return "board"; }
                var t = fanStatus?.Temps.FirstOrDefault(x => x.Key == k);
                return TempNames.Friendly(k, t?.Name);
            }
            if (src == null || src.Count == 0) return "CPU or GPU";
            if (src.Count == 1) return one(src[0]);
            return "hotter of " + string.Join(" and ", src.Select(one));
        }

        // ---- temperature bands (owner 2026-12-11: every temp colour coded, as the gauges) ----
        // the readings no gauge covers get warm / hot temps of their own, one table, matched by the source key (exact,
        // else the first entry the key starts with); a key in none of them shows no band ("no band for this sensor")
        internal static readonly (string Key, double Warm, double Hot)[] SensorBands =
        {
            ("board.vrmmos", 70, 90), ("board.vsocmos", 70, 90), ("board.vrm", 70, 90),
            ("board.pch", 60, 75), ("board.chipset", 60, 75),
            ("board.pciex", 50, 70), ("board.m2", 50, 70),
            ("board.system", 45, 55), ("board.temperature", 45, 55), ("board", 45, 55),
            ("gpu.gpumemoryjunction", 80, 95), ("gpu.gpumemory", 80, 95), ("gpu.gpuhotspot", 80, 95),
        };
        // the CPU and every CPU sensor (the board's CPU reading too) read on the CPU gauge's scale, the GPU and its core
        // on the GPU gauge's (GaugeTempBand, the gauges' own function); the rest on SensorBands
        internal static (Band Band, string Cue) ReadingBand(TempScale s, string key, double v)
        {
            string k = (key ?? "").ToLowerInvariant();
            if (k == "cpu" || k.StartsWith("cpu.") || k == "board.cpu") return GaugeTempBand(s, "cpu", v);
            if (k == "gpu" || k == "gpu.gpucore") return GaugeTempBand(s, "gpu", v);
            foreach (var e in SensorBands)
                if (k == e.Key || k.StartsWith(e.Key)) return BandWords(TempBand(v, e.Warm, e.Hot), e.Warm, e.Hot);
            return (Band.None, "No band for this sensor");
        }
        // the band word shown beside a coloured temp (colour is never the only cue): Cool, Warm (At target), Hot
        static string BandWord(Band b, string cue) => b == Band.None ? "" : cue.StartsWith("At target") ? "At target" : b.ToString();
        // a header's source temp: the hottest band any of its source keys gives that temp
        (Band Band, string Cue) SourceBand(IList<string> src, double v)
        {
            var best = (Band: Band.None, Cue: "No band for this sensor");
            foreach (var k in src == null || src.Count == 0 ? new[] { "cpu" } : src.ToArray())
            {
                var b = ReadingBand(fanScale, k, v);
                if (b.Band > best.Band || (best.Band == Band.None && b.Band != Band.None)) best = b;
            }
            return best;
        }
        TempScale fanScale = new TempScale();
        // every coloured temp element of the Fans and Temperatures cards with its band, repainted on a theme change
        readonly List<(System.Windows.Documents.TextElement Run, TextBlock Text, Band Band)> tempPaint = new List<(System.Windows.Documents.TextElement, TextBlock, Band)>();
        void PaintTemp(System.Windows.Documents.TextElement run, TextBlock text, Band b, bool dark, string fallbackKey)
        {
            if (b == Band.None)
            {
                run?.SetResourceReference(System.Windows.Documents.TextElement.ForegroundProperty, fallbackKey);
                text?.SetResourceReference(TextBlock.ForegroundProperty, fallbackKey);
                return;
            }
            var br = new SolidColorBrush(BandColor(b, dark)); br.Freeze();
            if (run != null) run.Foreground = br;
            if (text != null) text.Foreground = br;
        }
        void RepaintTemps(bool dark)
        {
            foreach (var p in tempPaint) PaintTemp(p.Run, p.Text, p.Band, dark, p.Text != null && p.Text.FontSize >= Tokens.TextStat ? "TextFillColorPrimaryBrush" : "TextFillColorSecondaryBrush");
        }

        // ---- dashboard ----
        UIElement BuildFansCards()
        {
            var box = new StackPanel();
            fanEmptyText.TextWrapping = TextWrapping.Wrap; fanEmptyText.Margin = new Thickness(0, Tokens.S1, 0, 0);
            fanStaleText.TextWrapping = TextWrapping.Wrap; fanStaleText.Margin = new Thickness(0, 0, 0, Tokens.S3); fanStaleText.Visibility = Visibility.Collapsed;
            AutomationProperties.SetLiveSetting(fanStaleText, AutomationLiveSetting.Polite);
            var fb = new StackPanel();
            fb.Children.Add(fanStaleText); fb.Children.Add(fanRows); fb.Children.Add(fanEmptyText);
            fansCard = Card("Fans", fb);
            AutomationProperties.SetName(fansCard, "Fans");
            ToolTipService.SetToolTip(fansCard, "Every board fan header and the pump, from fan-status.json (written by the fan task every poll). Edit a header's curve in Settings, Fans.");
            tempsCard = Card("Temperatures", tempWrap);
            AutomationProperties.SetName(tempsCard, "Temperatures");
            // one curve per driven header, each on its own source temp, the live point marked (the owner's "curve per fan,
            // listening to which temperature"); two columns when there is room
            curvesCard = Card("Fan curves", curveGrid);
            AutomationProperties.SetName(curvesCard, "Fan curves");
            ToolTipService.SetToolTip(curvesCard, "Each driven header's curve: fan percent by its own source temp, as the fan task runs it. The dashed lines are the source temp now and the percent set; the ring is where they meet, the grey dot the curve's value now. Edit a curve in Settings, Fans.");
            curveGrid.SizeChanged += (s, e) => { int want = e.NewSize.Width >= 600 && curveGrid.Children.Count > 1 ? 2 : 1; if (curveCols != want) LayoutCurves(want); };
            fansCard.Visibility = tempsCard.Visibility = curvesCard.Visibility = Visibility.Collapsed;
            box.Children.Add(fansCard); box.Children.Add(curvesCard); box.Children.Add(tempsCard);
            return box;
        }

        void RefreshFans()
        {
            fanStatus = FanStatus.Read(cfgPath);
            // no per-header view from a file left by an earlier run (over FanStatus.OldSec old) or on a machine where the
            // fan task never runs per-header control (FansOff: Razer, a laptop): the dashboard is the single curve's
            if (fanStatus != null && (fansOff || fanStatus.Old(DateTime.Now))) fanStatus = null;
            var s = fanStatus;
            bool show = s != null && s.Headers.Count > 0;
            UpdatePowerStat();
            UpdateHealthAndClock();
            if (fansCard == null) return;
            fansCard.Visibility = show ? Visibility.Visible : Visibility.Collapsed;
            tempsCard.Visibility = s != null && s.Temps.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
            fanRows.Children.Clear(); tempWrap.Children.Clear(); curveGrid.Children.Clear(); tempPaint.Clear();
            fanScale = GaugeScale();
            // per-header mode: the legacy single rpm curve (chart, Fan card) drives nothing, so it is not shown
            PerHeaderView = show;
            var legacy = show ? Visibility.Collapsed : Visibility.Visible;
            if (legacyFanCard != null) legacyFanCard.Visibility = legacy;
            if (legacyChartCard != null) legacyChartCard.Visibility = legacy;
            curvesCard.Visibility = Visibility.Collapsed;
            if (s == null) { UpdateHeaderNow(); return; }
            bool stale = s.Stale(DateTime.Now);
            fanStaleText.Text = stale ? $"Last status at {s.At:HH:mm:ss}: the fan task is not running, these numbers are old." : "";
            fanStaleText.Visibility = stale ? Visibility.Visible : Visibility.Collapsed;
            var live = s.Headers.Where(h => h.Role != "empty" || (h.Rpm ?? 0) > 0).ToList();
            // the pump last, every fan first in the order the board names them
            foreach (var h in live.Where(h => h.Role != "pump").Concat(live.Where(h => h.Role == "pump"))) fanRows.Children.Add(FanRow(h));
            foreach (var h in live.Where(h => (h.Role == "radiator" || h.Role == "case") && h.Curve.Count >= 2)) curveGrid.Children.Add(CurveCell(h));
            if (curveGrid.Children.Count > 0)
            {
                curvesCard.Visibility = Visibility.Visible;
                LayoutCurves(curveGrid.ActualWidth >= 600 && curveGrid.Children.Count > 1 ? 2 : (curveGrid.ActualWidth == 0 && curveGrid.Children.Count > 1 ? 2 : 1));
            }
            var empty = s.Headers.Except(live).Select(h => h.Name).ToList();
            fanEmptyText.Text = empty.Count > 0 ? "Empty headers (never written): " + string.Join(", ", empty) : "";
            fanEmptyText.Visibility = empty.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
            var order = new[] { "cpu", "gpu", "board" };
            foreach (var t in s.Temps.Where(t => order.Contains(t.Key)).OrderBy(t => Array.IndexOf(order, t.Key)).Concat(s.Temps.Where(t => !order.Contains(t.Key))))
                tempWrap.Children.Add(TempCell(t));
            UpdateHeaderNow();
        }

        // one header: its name and what drives it on the left, the rpm, then the percent set as a thin bar with its number
        // a Fans row under this width stacks: name and source line, then rpm and percent (FanRow)
        const double FanRowNarrow = 440;
        UIElement FanRow(HeaderRow h)
        {
            var g = new Grid { Margin = new Thickness(0, 0, 0, Tokens.S3), MinHeight = Tokens.RowForm };
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(112) });
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(112) });
            var left = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            // the name wraps on a narrow page (360 px: the name column is about 54 px beside the rpm and percent columns)
            var name = new TextBlock { Text = h.Name, FontSize = Tokens.TextBody, FontWeight = FontWeights.SemiBold, TextWrapping = TextWrapping.Wrap, ToolTip = h.Id };
            var sub = Small(); sub.TextTrimming = TextTrimming.CharacterEllipsis;
            string src = h.SourceTemp != null ? SourceWord(h.Source) + " " + Temp(h.SourceTemp.Value) : SourceWord(h.Source);
            sub.Text = h.Role == "pump" ? (h.Mode == "fixed" ? "Pump, held at a fixed speed (pumpFixedPct)" : h.Mode == "dry-run" ? "Pump, dry run: fixed speed not written" : "Pump, read only (never written)") : RoleWord(h.Role) + ", " + src;
            string subWords = sub.Text;
            if (h.Role != "pump" && h.SourceTemp != null)
            {
                // the source temp in its band colour with the band word after it (the gauges' bands, SourceBand)
                var (band, cue) = SourceBand(h.Source, h.SourceTemp.Value);
                string bword = BandWord(band, cue);
                sub.Inlines.Clear();
                sub.Inlines.Add(new System.Windows.Documents.Run(RoleWord(h.Role) + ", " + SourceWord(h.Source) + " "));
                var tr = new System.Windows.Documents.Run(Temp(h.SourceTemp.Value) + (bword.Length > 0 ? ", " + bword.ToLowerInvariant() : ""));
                sub.Inlines.Add(tr);
                PaintTemp(tr, null, band, renderDark ?? WindowThemeDark(), "TextFillColorSecondaryBrush");
                tempPaint.Add((tr, null, band));
                if (bword.Length > 0) subWords += ", " + bword.ToLowerInvariant();
            }
            sub.ToolTip = (h.Note.Length > 0 ? h.Note + ". " : "") + "Role from " + (h.RoleWhy.Length > 0 ? h.RoleWhy : "detection") + ".";
            left.Children.Add(name); left.Children.Add(sub);
            var rpm = new TextBlock { VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Right, Margin = new Thickness(Tokens.S2, 0, Tokens.S4, 0) };
            System.Windows.Documents.Typography.SetNumeralAlignment(rpm, FontNumeralAlignment.Tabular);
            rpm.Inlines.Add(new System.Windows.Documents.Run(h.Rpm != null ? Shown.Rpm(h.Rpm.Value) : "-") { FontSize = Tokens.TextStat, FontWeight = FontWeights.SemiBold });
            var unit = new System.Windows.Documents.Run(" rpm") { FontSize = Tokens.TextDense };
            unit.SetResourceReference(System.Windows.Documents.TextElement.ForegroundProperty, "TextFillColorSecondaryBrush");
            rpm.Inlines.Add(unit);
            Grid.SetColumn(rpm, 1);
            var right = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            string word; double? share = null;
            switch (h.Mode)
            {
                case "software": word = h.Pct != null ? Pct(h.Pct.Value) : "-"; share = h.Pct; break;
                case "fixed": word = h.Pct != null ? "fixed " + Pct(h.Pct.Value) : "fixed"; share = h.Pct; break;
                case "dry-run": word = h.Pct != null ? Pct(h.Pct.Value) + " (dry run)" : "dry run"; share = h.Pct; break;
                case "monitor": word = h.Pct != null ? "would set " + Pct(h.Pct.Value) : "monitor only"; share = h.Pct; break;
                case "read-only": word = "Board control"; break;
                case "off": word = "Off: board control"; break;
                case "default": word = "Board control"; break;
                default: word = h.Mode.Length > 0 ? h.Mode : "-"; break;
            }
            var pctText = new TextBlock { Text = word, FontSize = Tokens.TextDense, HorizontalAlignment = HorizontalAlignment.Right, TextTrimming = TextTrimming.CharacterEllipsis, ToolTip = h.Note.Length > 0 ? h.Note : null };
            System.Windows.Documents.Typography.SetNumeralAlignment(pctText, FontNumeralAlignment.Tabular);
            if (share == null) pctText.SetResourceReference(TextBlock.ForegroundProperty, "TextFillColorSecondaryBrush");
            right.Children.Add(pctText);
            if (share != null)
            {
                // the percent as a 4 px bar: neutral fill on a subtle track, no accent (the accent stays on Save, C-2)
                var track = new Grid { Height = Tokens.S1, Margin = new Thickness(0, Tokens.S1, 0, 0) };
                var bg = new Border { CornerRadius = new CornerRadius(Tokens.S0) };
                bg.SetResourceReference(Border.BackgroundProperty, "ControlStrokeColorDefaultBrush");
                var fill = new Border { CornerRadius = new CornerRadius(Tokens.S0), HorizontalAlignment = HorizontalAlignment.Left };
                fill.SetResourceReference(Border.BackgroundProperty, "TextFillColorSecondaryBrush");
                double f = Math.Max(0, Math.Min(100, share.Value)) / 100.0;
                track.SizeChanged += (o, e) => fill.Width = e.NewSize.Width * f;
                track.Children.Add(bg); track.Children.Add(fill);
                right.Children.Add(track);
            }
            Grid.SetColumn(right, 2);
            g.Children.Add(left); g.Children.Add(rpm); g.Children.Add(right);
            // narrow (under FanRowNarrow px, a 390 px window): the name and its source line take the whole row, the rpm and
            // the percent bar go on a second row under them, so no name or word breaks in a 100 px column
            g.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto }); g.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
            bool? rowNarrow = null;
            void RowLayout(bool narrow)
            {
                if (rowNarrow == narrow) return;
                rowNarrow = narrow;
                Grid.SetColumnSpan(left, narrow ? 3 : 1);
                Grid.SetRow(rpm, narrow ? 1 : 0); Grid.SetColumn(rpm, narrow ? 0 : 1); Grid.SetColumnSpan(rpm, narrow ? 2 : 1);
                rpm.HorizontalAlignment = narrow ? HorizontalAlignment.Left : HorizontalAlignment.Right;
                rpm.Margin = narrow ? new Thickness(0, Tokens.S1, Tokens.S4, 0) : new Thickness(Tokens.S2, 0, Tokens.S4, 0);
                Grid.SetRow(right, narrow ? 1 : 0);
                right.Margin = narrow ? new Thickness(0, Tokens.S1, 0, 0) : new Thickness(0);
            }
            RowLayout(false);
            g.SizeChanged += (o, e) => RowLayout(e.NewSize.Width < FanRowNarrow);
            AutomationProperties.SetName(g, $"{h.Name}: {(h.Rpm != null ? Shown.Whole(h.Rpm.Value) + " rpm" : "no rpm")}, {subWords}, {word}");
            return g;
        }

        // one header's curve on the dashboard: its name, what it follows and the reading now, the chart (the Curve chart's
        // language: numbered points, "now" line, set line and ring), then why the percent set is off the curve, if it is
        UIElement CurveCell(HeaderRow h)
        {
            var sp = new StackPanel { Margin = new Thickness(0, 0, Tokens.S4, Tokens.S4) };
            var name = new TextBlock { Text = h.Name, FontSize = Tokens.TextBody, FontWeight = FontWeights.SemiBold, TextWrapping = TextWrapping.Wrap };
            var sub = Small(); sub.TextWrapping = TextWrapping.Wrap;
            string now = h.SourceTemp != null ? ", now " + Temp(h.SourceTemp.Value) + (h.SmoothTemp != null ? " (smoothed " + Temp(h.SmoothTemp.Value) + ")" : "") : "";
            string at = h.Pct != null ? ", set " + Pct(h.Pct.Value) : h.Mode == "default" || h.Mode == "off" || h.Mode == "read-only" ? ", board control" : "";
            sub.Text = RoleWord(h.Role) + ", follows " + SourceWord(h.Source) + now + at;
            var c = new Canvas { Height = HeaderChartH, ClipToBounds = true, Margin = new Thickness(0, Tokens.S2, 0, 0) };
            string dump = string.IsNullOrEmpty(LayoutDumpPath) ? null : LayoutDumpPath + ".hdr-" + DumpName(h.Name);
            c.SizeChanged += (o, e) => PlotHeader(c, h.Curve, h.MinPct, h.MaxPct, h.Source, h, h.CurvePct, dump);
            AutomationProperties.SetName(c, h.Name + " curve: fan percent by " + SourceWord(h.Source));
            var why = WhyLine();
            why.Text = WhyWords(h);
            why.Visibility = why.Text.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
            sp.Children.Add(name); sp.Children.Add(sub); sp.Children.Add(c); sp.Children.Add(why);
            AutomationProperties.SetName(sp, h.Name + ": " + sub.Text + (why.Text.Length > 0 ? ". " + why.Text : ""));
            return sp;
        }

        // the line under a header chart: why the percent set is not the curve's now, in the fan task's own words (heldWhy
        // in fan-status.json, Get-HeaderHeld), first letter up; "" when it is on the curve or the script is older (1.1.0)
        static string WhyWords(HeaderRow h) => h == null || h.Pct == null || string.IsNullOrEmpty(h.HeldWhy) ? "" : char.ToUpperInvariant(h.HeldWhy[0]) + h.HeldWhy.Substring(1) + ".";
        // the same text style as the Curve chart's why line (whyText): body size, wraps, 4 px under the chart
        static TextBlock WhyLine() => new TextBlock { TextWrapping = TextWrapping.Wrap, FontSize = Tokens.TextBody, Margin = new Thickness(0, Tokens.S1, 0, 0), Visibility = Visibility.Collapsed };
        static string DumpName(string n) => new string((n ?? "").Select(ch => char.IsLetterOrDigit(ch) ? ch : '-').ToArray());

        // a header's percent curve on the Curve chart's drawing (PlotCurve): 0..100% up (25% gridlines, 50% when short),
        // its source temp across (30..100 °C, wider when a point or the temp now is outside); the curve as the script holds
        // it (each point in minPct..maxPct); the "now" line at the source temp, the curve dot there at curvePct (the
        // script's value, never recomputed here), the ring and the dashed set line at the percent set, labelled
        // "N% set (N rpm actual)" and "curve N%"
        void PlotHeader(Canvas c, List<double[]> pts, double mn, double mx, IList<string> src, HeaderRow st, double? curvePct, string dump)
        {
            if (pts == null || pts.Count == 0) { c.Children.Clear(); return; }
            var drawn = pts.Select(p => new[] { p[0], Math.Max(mn, Math.Min(mx, p[1])) }).ToList();
            double t0 = Math.Min(30, Math.Floor(drawn[0][0] / 10) * 10), t1 = Math.Max(100, Math.Ceiling(drawn[drawn.Count - 1][0] / 10) * 10);
            if (st?.SourceTemp is double tn) { t0 = Math.Max(0, Math.Min(t0, Math.Floor(tn / 10) * 10)); t1 = Math.Min(120, Math.Max(t1, Math.Ceiling(tn / 10) * 10)); }
            string sw = SourceWord(src);
            var spec = new PlotSpec
            {
                Canvas = c, Dump = dump, Pts = drawn, T0 = t0, T1 = t1, Lo = 0, Hi = 100, Step = c.Height - 68 >= 120 ? 25 : 50,
                YTitle = "%", XTitle = char.ToUpperInvariant(sw[0]) + sw.Substring(1) + " (°C)", Now = st?.SourceTemp, Actual = st?.Pct,
                Curve = st?.Pct != null ? curvePct : null, SameWithin = 0.5,
            };
            if (st?.Pct is double p0)
            {
                string set = st.Mode == "monitor" ? "would set " + Pct(p0) : Pct(p0) + " set";
                spec.ActualText = set + (st.Rpm != null ? " (" + Shown.Rpm(st.Rpm.Value) + " rpm actual)" : "") + (st.Mode == "dry-run" ? ", dry run" : "");
                spec.CurveText = curvePct != null ? "curve " + Pct(curvePct.Value) : null;
                spec.MergedText = curvePct != null ? "curve " + Pct(curvePct.Value) + " / " + set : null;
                spec.LineText = spec.ShortText = set;
            }
            PlotCurve(spec);
        }

        UIElement TempCell(TempRow t)
        {
            var sp = new StackPanel { Width = 132, Margin = new Thickness(0, 0, Tokens.S2, Tokens.S3) };
            var v = new TextBlock { Text = Temp(t.Value), FontSize = Tokens.TextStat, FontWeight = FontWeights.SemiBold };
            System.Windows.Documents.Typography.SetNumeralAlignment(v, FontNumeralAlignment.Tabular);
            string label = t.Key == "cpu" ? "CPU (fan source)" : t.Key == "gpu" ? "GPU (fan source)" : t.Key == "board" ? "Board" : TempNames.Friendly(t.Key, t.Name);
            var l = Small(); l.Text = label; l.TextTrimming = TextTrimming.CharacterEllipsis; l.ToolTip = t.Name + " (source key " + t.Key + ")";
            // the value in its band colour (the gauges' bands: ReadingBand) and the band word under the label, so colour is
            // never the only cue; the tooltip names the band's range
            var (band, cue) = ReadingBand(fanScale, t.Key, t.Value);
            string bw = BandWord(band, cue);
            var bt = new TextBlock { Text = bw, FontSize = Tokens.TextCue, ToolTip = cue, Visibility = bw.Length > 0 ? Visibility.Visible : Visibility.Collapsed };
            bool dk = renderDark ?? WindowThemeDark();
            PaintTemp(null, v, band, dk, "TextFillColorPrimaryBrush"); PaintTemp(null, bt, band, dk, "TextFillColorSecondaryBrush");
            tempPaint.Add((null, v, band)); tempPaint.Add((null, bt, band));
            sp.ToolTip = cue;
            sp.Children.Add(v); sp.Children.Add(l); sp.Children.Add(bt);
            AutomationProperties.SetName(sp, label + " " + Temp(t.Value) + (bw.Length > 0 ? ", " + cue : ""));
            return sp;
        }

        // ---- Settings panel: Fans section ----
        StackPanel BuildFansEditor()
        {
            var sp = new StackPanel();
            var intro = Small(); intro.TextWrapping = TextWrapping.Wrap; intro.Margin = new Thickness(0, 0, 0, Tokens.S3);
            intro.Text = "Each fan header runs its own curve from its own temp. Save writes \"headers\" in fan-curve.json; the running fan task applies it within one poll, no restart. A pump is never written unless you hold it at a fixed speed (pumpFixedPct, 60% or more).";
            hdrNoneText.TextWrapping = TextWrapping.Wrap;
            hdrNoneText.Text = "No fan headers yet: the fan task detects them on a desktop board (it needs admin) and writes them to fan-curve.json.";
            AutomationProperties.SetName(hdrPick, "Fan header");
            hdrPick.SelectionChanged += (s, e) => { if (hdrBuilding || hdrPick.SelectedIndex < 0) return; hdrIndex = hdrPick.SelectedIndex; BuildHeaderForm(); };
            var pickRow = Labelled("Fan header", hdrPick, hdrPick);
            hdrChart.SizeChanged += (s, e) => DrawHeaderChart();
            AutomationProperties.SetName(hdrChart, "Header curve: fan percent by temperature");
            hdrNowText.TextWrapping = TextWrapping.Wrap;
            var chartGap = new Border { Height = Tokens.S3 };
            sp.Children.Add(intro); sp.Children.Add(hdrNoneText); sp.Children.Add(pickRow); sp.Children.Add(hdrNowText); sp.Children.Add(hdrChart); sp.Children.Add(hdrWhyText); sp.Children.Add(chartGap); sp.Children.Add(hdrForm);
            var card = Card("Fans", sp);
            fansEditor = new StackPanel(); fansEditor.Children.Add(card);
            return fansEditor;
        }

        void LoadHeaders()
        {
            hdrLoadError = null;
            try { hdrWork = HeaderConfig.Load(cfgPath); }
            catch (Exception ex) { hdrWork = new List<JsonObject>(); hdrLoadError = ex.Message; }
            hdrSaved = HeaderConfig.Text(hdrWork);
            hdrBase = hdrWork.Select(h => (JsonObject)h.DeepClone()).ToList();   // the merge baseline for Save
            hdrBuilding = true;
            hdrPick.Items.Clear();
            foreach (var h in hdrWork) hdrPick.Items.Add(PickText(h));
            // first load: the first header the fan task drives (radiator, then case fans), not an empty one
            if (!hdrPicked && hdrWork.Count > 0)
            {
                // --render --header <name>: that header (match or name, case-insensitive), e.g. the pump view
                int pick = string.IsNullOrEmpty(RenderHeader) ? -1 : hdrWork.FindIndex(h => string.Equals(HeaderConfig.Match(h), RenderHeader, StringComparison.OrdinalIgnoreCase));
                if (pick < 0) pick = hdrWork.FindIndex(h => HeaderConfig.Role(h) == "radiator");
                if (pick < 0) pick = hdrWork.FindIndex(h => HeaderConfig.Role(h) == "case");
                hdrIndex = Math.Max(0, pick); hdrPicked = true;
            }
            hdrIndex = hdrWork.Count == 0 ? -1 : Math.Max(0, Math.Min(hdrIndex, hdrWork.Count - 1));
            hdrPick.SelectedIndex = hdrIndex;
            hdrBuilding = false;
            hdrNoneText.Visibility = hdrWork.Count == 0 ? Visibility.Visible : Visibility.Collapsed;
            hdrPick.IsEnabled = hdrWork.Count > 0;
            BuildHeaderForm();
        }

        JsonObject CurHeader => hdrIndex >= 0 && hdrIndex < hdrWork.Count ? hdrWork[hdrIndex] : null;
        HeaderRow CurStatus { get { var h = CurHeader; if (h == null || fanStatus == null) return null; var m = HeaderConfig.Match(h); return fanStatus.Headers.FirstOrDefault(r => string.Equals(r.Name, m, StringComparison.OrdinalIgnoreCase) || string.Equals(r.Id, m, StringComparison.OrdinalIgnoreCase)); } }

        void HeaderChanged()
        {
            if (hdrBuilding) return;
            // the picker word follows a role change
            var h = CurHeader;
            if (h != null && hdrIndex < hdrPick.Items.Count) { hdrBuilding = true; hdrPick.Items[hdrIndex] = PickText(h); hdrPick.SelectedIndex = hdrIndex; hdrBuilding = false; }
            DrawHeaderChart();
            Validate();
        }

        // one form row (T-3): the 128 px label column, the control after it, 40 px high
        static Grid FormRow(string label, FrameworkElement control, string reason = null)
        {
            var g = new Grid { MinHeight = Tokens.RowForm };
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(Tokens.FormLabel) });
            g.ColumnDefinitions.Add(new ColumnDefinition());
            var l = new TextBlock { Text = label, VerticalAlignment = VerticalAlignment.Center, TextWrapping = TextWrapping.Wrap, FontSize = Tokens.TextBody };
            AutomationProperties.SetLabeledBy(control, l);
            var right = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            control.HorizontalAlignment = HorizontalAlignment.Left;
            right.Children.Add(control);
            if (reason != null) { var r = Small(); r.Text = reason; r.TextWrapping = TextWrapping.Wrap; r.Margin = new Thickness(0, Tokens.S0, 0, Tokens.S1); right.Children.Add(r); }
            Grid.SetColumn(right, 1);
            g.Children.Add(l); g.Children.Add(right);
            return g;
        }

        NumberBox HdrBox(string key, string label, double min, double max, double step, string unit, double v, Action<double> set, bool compact = false)
        {
            var f = new Field("$.headers." + key, label, min, max, step, unit);
            var nb = new NumberBox(f, compact)
            {
                Minimum = Math.Min(min, v), Maximum = Math.Max(max, v), TickFrequency = step, IsSnapToTickEnabled = true, SmallChange = step, LargeChange = step * 5,
                VerticalAlignment = VerticalAlignment.Center, MaxWidth = Tokens.BoxMax, HorizontalAlignment = HorizontalAlignment.Left,
            };
            nb.Value = v;
            AutomationProperties.SetName(nb, NumberBox.WithUnit(label, unit));
            nb.ValueChanged += (o, e) => { if (hdrBuilding) return; set(nb.Value); HeaderChanged(); };
            return nb;
        }

        static readonly (string Word, string Key)[] SourceChoices =
        {
            ("CPU", "cpu"), ("GPU", "gpu"), ("Board", "board"), ("Hotter of GPU and board", "gpu,board"), ("Hotter of CPU and GPU", "cpu,gpu"),
        };

        void BuildHeaderForm()
        {
            hdrForm.Children.Clear();
            var h = CurHeader;
            if (h == null) { hdrChart.Visibility = hdrWhyText.Visibility = Visibility.Collapsed; hdrNowText.Text = ""; return; }
            hdrBuilding = true;
            try
            {
                var st = CurStatus;
                string role = HeaderConfig.Role(h);
                bool lockedPump = st != null && st.Role == "pump" && role != "pump";
                // role: a header the script reads as a pump (name or rpm) stays read-only whatever is picked; the reason says so
                // 120 px: the longest role word fits, and the box fits the control column of the 320 px panel (360 px page and up)
                var roleBox = new ComboBox { MinWidth = 120 };
                foreach (var r in HeaderConfig.Roles) roleBox.Items.Add(RoleWord(r));
                roleBox.SelectedIndex = Math.Max(0, Array.IndexOf(HeaderConfig.Roles, role.Length > 0 ? role : "case"));
                roleBox.SelectionChanged += (s, e) => { if (hdrBuilding) return; h["role"] = HeaderConfig.Roles[roleBox.SelectedIndex]; HeaderChanged(); BuildHeaderForm(); };
                AutomationProperties.SetName(roleBox, "Role");
                string pumpWhy = st != null && st.Role == "pump" ? "The fan task reads this header as a pump (" + (st.RoleWhy.Length > 0 ? st.RoleWhy : "detected") + "): it stays a pump whatever the role says, never on a curve (only Hold at a fixed speed writes it)." : null;
                hdrForm.Children.Add(FormRow("Role", roleBox, pumpWhy));
                bool driven = role != "pump" && role != "empty" && role != "ignore" && !lockedPump;
                if (!driven)
                {
                    var why = Small(); why.TextWrapping = TextWrapping.Wrap; why.Margin = new Thickness(0, Tokens.S1, 0, 0);
                    bool fixedOn = role == "pump" && HeaderConfig.Num(h, "pumpFixedPct") != null;
                    why.Text = role == "pump" || lockedPump ? (fixedOn ? "Pump: held at the fixed speed below while the fan task runs; the board takes it back when the task stops. A killed task leaves it at this speed (the safe side) until the PC restarts." : "Pump: read only. The board keeps its own pump speed.")
                        : role == "empty" ? "Empty header: never written." : "Ignored: the board keeps this header.";
                    hdrForm.Children.Add(why);
                    if (role == "pump")
                    {
                        // v1.1.1 pumpFixedPct (opt in): off = never written (the board runs the pump); on = a fixed 60..100%
                        var fx = new CheckBox { Content = new TextBlock { Text = "Hold at a fixed speed", TextWrapping = TextWrapping.Wrap }, IsChecked = fixedOn };
                        AutomationProperties.SetName(fx, "Hold the pump at a fixed speed");
                        fx.Checked += (s, e) => { if (hdrBuilding) return; h["pumpFixedPct"] = JsonNode.Parse("100"); HeaderChanged(); BuildHeaderForm(); };
                        fx.Unchecked += (s, e) => { if (hdrBuilding) return; h.Remove("pumpFixedPct"); HeaderChanged(); BuildHeaderForm(); };
                        hdrForm.Children.Add(FormRow("Pump speed", fx));
                        if (fixedOn)
                            hdrForm.Children.Add(FormRow("Fixed (%)", HdrBox("pumpFixedPct", "Fixed pump speed", 60, 100, 1, "%", HeaderConfig.Num(h, "pumpFixedPct") ?? 100, v => h["pumpFixedPct"] = JsonNode.Parse(((int)Math.Round(v)).ToString(Inv)))));
                        var warn = Small(); warn.TextWrapping = TextWrapping.Wrap; warn.Margin = new Thickness(0, Tokens.S1, 0, 0);
                        warn.Text = "Only when the board's own pump curve is wrong for your cooler. Never under 60%; a pump that stops can overheat the CPU.";
                        hdrForm.Children.Add(warn);
                    }
                    hdrChart.Visibility = hdrWhyText.Visibility = Visibility.Collapsed;
                    return;
                }
                hdrChart.Visibility = Visibility.Visible;
                // a short label that wraps if it must: the panel is 360 px wide at a 900 px page, nothing may be cut
                var en = new CheckBox { Content = new TextBlock { Text = "Set by fan task", TextWrapping = TextWrapping.Wrap }, IsChecked = HeaderConfig.Enabled(h) };
                AutomationProperties.SetName(en, "Set by fan task");
                en.Checked += (s, e) => { if (hdrBuilding) return; h["enabled"] = true; HeaderChanged(); };
                en.Unchecked += (s, e) => { if (hdrBuilding) return; h["enabled"] = false; HeaderChanged(); };
                hdrForm.Children.Add(FormRow("Control", en));
                // source: the usual choices, then every other temp the fan task reads, then the file's own value when it is none of these
                // v1.1.1 (gate note 4): in the form grid like every other field, its left edge on the control column; it fills
                // that column up to box.max and a long choice ("Hotter of GPU and board", "GPU memory junction") wraps inside
                // the box on the narrow panel instead of running past its edge
                var srcBox = new ComboBox { MaxWidth = Tokens.BoxMax };
                var srcItem = new FrameworkElementFactory(typeof(TextBlock));
                srcItem.SetBinding(TextBlock.TextProperty, new System.Windows.Data.Binding());
                srcItem.SetValue(TextBlock.TextWrappingProperty, TextWrapping.Wrap);
                srcBox.ItemTemplate = new DataTemplate { VisualTree = srcItem };
                var keys = new List<string>();
                foreach (var c in SourceChoices) { srcBox.Items.Add(c.Word); keys.Add(c.Key); }
                if (fanStatus != null) foreach (var t in fanStatus.Temps.Where(t => !keys.Contains(t.Key))) { srcBox.Items.Add(TempNames.Friendly(t.Key, t.Name)); keys.Add(t.Key); }
                string cur = string.Join(",", HeaderConfig.Source(h));
                if (cur.Length > 0 && !keys.Contains(cur)) { srcBox.Items.Add(cur); keys.Add(cur); }
                srcBox.SelectedIndex = cur.Length == 0 ? -1 : keys.IndexOf(cur);
                srcBox.SelectionChanged += (s, e) => { if (hdrBuilding || srcBox.SelectedIndex < 0) return; HeaderConfig.SetSource(h, keys[srcBox.SelectedIndex].Split(',')); HeaderChanged(); };
                AutomationProperties.SetName(srcBox, "Temp source");
                hdrForm.Children.Add(FormRow("Temp source", srcBox));
                // left on the control column like the other fields, as wide as that column up to box.max
                ((FrameworkElement)srcBox.Parent).SizeChanged += (s, e) => srcBox.Width = Math.Max(0, Math.Min(e.NewSize.Width, Tokens.BoxMax));
                hdrForm.Children.Add(FormRow("Min (%)", HdrBox("minPct", "Min", 0, 100, 1, "%", HeaderConfig.Num(h, "minPct") ?? 35, v => h["minPct"] = v)));
                hdrForm.Children.Add(FormRow("Max (%)", HdrBox("maxPct", "Max", 0, 100, 1, "%", HeaderConfig.Num(h, "maxPct") ?? 100, v => h["maxPct"] = v)));
                hdrForm.Children.Add(FormRow("Hysteresis (°C)", HdrBox("hysteresisC", "Hysteresis", 0, 20, 0.5, "°C", HeaderConfig.Num(h, "hysteresisC") ?? 3, v => h["hysteresisC"] = v)));
                hdrForm.Children.Add(FormRow("Smoothing", HdrBox("emaAlpha", "Smoothing", 0.05, 1, 0.05, "", HeaderConfig.Num(h, "emaAlpha") ?? 0.3, v => h["emaAlpha"] = Math.Round(v, 2)),
                    "Weight of each new reading: 1 follows at once, 0.3 settles over about 10 s."));
                hdrForm.Children.Add(FormRow("Step down (%)", HdrBox("stepDownPct", "Step down", 0.5, 100, 0.5, "%", HeaderConfig.Num(h, "stepDownPct") ?? 2, v => h["stepDownPct"] = v),
                    "Most it slows per poll; speeding up is at once."));
                // the curve points: temp and percent per row, then Add point
                var pts = HeaderConfig.Curve(h);
                var head = new Grid { Margin = new Thickness(0, Tokens.S3, 0, Tokens.S1) };
                head.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(Tokens.S6) });
                head.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
                head.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
                head.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(Tokens.TargetMin) });
                var h1 = Small(); h1.Text = "Temp (°C)"; Grid.SetColumn(h1, 1);
                var h2 = Small(); h2.Text = "Speed (%)"; Grid.SetColumn(h2, 2);
                head.Children.Add(h1); head.Children.Add(h2);
                hdrForm.Children.Add(head);
                var ptRows = new List<(Grid Row, UIElement N, NumberBox Pb, UIElement Del)>();
                for (int i = 0; i < pts.Count; i++)
                {
                    int k = i;
                    var row = new Grid { Margin = new Thickness(0, 0, 0, Tokens.S1) };
                    foreach (var w in new[] { new GridLength(Tokens.S6), new GridLength(1, GridUnitType.Star), new GridLength(1, GridUnitType.Star), new GridLength(Tokens.TargetMin) }) row.ColumnDefinitions.Add(new ColumnDefinition { Width = w });
                    var n = Small(); n.Text = (i + 1).ToString(Inv); n.VerticalAlignment = VerticalAlignment.Center;
                    var tb = HdrBox("curve.t", $"Point {i + 1} temp", 0, 120, 1, "°C", pts[i][0], v => { var p = HeaderConfig.Curve(h); p[k][0] = v; HeaderConfig.SetCurve(h, p); }, true);
                    var pb = HdrBox("curve.p", $"Point {i + 1} speed", 0, 100, 1, "%", pts[i][1], v => { var p = HeaderConfig.Curve(h); p[k][1] = v; HeaderConfig.SetCurve(h, p); }, true);
                    tb.Margin = new Thickness(0, 0, Tokens.S2, 0); pb.Margin = new Thickness(0, 0, Tokens.S2, 0);
                    var del = new Button { Content = Tokens.GlyphTrash, FontFamily = IconFont, FontSize = Tokens.TextIcon, Width = Tokens.TargetMin, Height = Tokens.TargetMin, Padding = new Thickness(0), IsEnabled = pts.Count > 2, ToolTip = $"Remove point {i + 1}" };
                    AutomationProperties.SetName(del, $"Remove point {i + 1}");
                    del.Click += (s, e) => { var p = HeaderConfig.Curve(h); if (p.Count <= 2) return; p.RemoveAt(k); HeaderConfig.SetCurve(h, p); HeaderChanged(); BuildHeaderForm(); };
                    Grid.SetColumn(tb, 1); Grid.SetColumn(pb, 2); Grid.SetColumn(del, 3);
                    row.Children.Add(n); row.Children.Add(tb); row.Children.Add(pb); row.Children.Add(del);
                    row.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto }); row.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
                    hdrForm.Children.Add(row);
                    ptRows.Add((row, n, pb, del));
                }
                // narrow (a 390 px window: the overlay panel leaves about 288 px): temp above speed in one column, as the Curve
                // point table does, so each box keeps its value and both steppers; wide: side by side
                double ptNeed = Tokens.S6 + 2 * (Tokens.BoxText + 2 * Tokens.StepInline + Tokens.S1 + Tokens.S2) + Tokens.TargetMin;
                bool? ptNarrow = null;
                void PtLayout(bool narrow)
                {
                    if (ptNarrow == narrow) return;
                    ptNarrow = narrow;
                    h1.Text = narrow ? "Temp (°C) and speed (%)" : "Temp (°C)";
                    h2.Visibility = narrow ? Visibility.Collapsed : Visibility.Visible;
                    head.ColumnDefinitions[2].Width = narrow ? new GridLength(0) : new GridLength(1, GridUnitType.Star);
                    foreach (var pr in ptRows)
                    {
                        pr.Row.ColumnDefinitions[2].Width = narrow ? new GridLength(0) : new GridLength(1, GridUnitType.Star);
                        Grid.SetRow(pr.Pb, narrow ? 1 : 0); Grid.SetColumn(pr.Pb, narrow ? 1 : 2);
                        pr.Pb.Margin = new Thickness(0, narrow ? Tokens.S1 : 0, Tokens.S2, 0);
                        Grid.SetRowSpan(pr.N, narrow ? 2 : 1); Grid.SetRowSpan(pr.Del, narrow ? 2 : 1);
                    }
                }
                PtLayout(head.ActualWidth > 0 && head.ActualWidth < ptNeed);
                head.SizeChanged += (s, e) => PtLayout(e.NewSize.Width < ptNeed);
                var add = new Button { Padding = Tokens.PadButton, HorizontalAlignment = HorizontalAlignment.Left, Margin = new Thickness(0, Tokens.S2, 0, 0), IsEnabled = pts.Count < 8 };
                SetIconContent(add, GlyphAdd, "Add point");
                add.Click += (s, e) =>
                {
                    var p = HeaderConfig.Curve(h);
                    var last = p.Count > 0 ? p[p.Count - 1] : new[] { 60.0, 50.0 };
                    p.Add(new[] { Math.Min(120, last[0] + 5), Math.Min(100, last[1]) });
                    HeaderConfig.SetCurve(h, p); HeaderChanged(); BuildHeaderForm();
                };
                hdrForm.Children.Add(add);
            }
            finally { hdrBuilding = false; }
            UpdateHeaderNow();
            DrawHeaderChart();
        }

        void UpdateHeaderNow()
        {
            var st = CurStatus;
            if (CurHeader == null) { hdrNowText.Text = ""; return; }
            if (st == null) { hdrNowText.Text = "Now: no reading (the fan task has not written fan-status.json for this header)."; DrawHeaderChart(); return; }
            string pct = st.Pct != null ? " at " + Pct(st.Pct.Value) : st.Mode == "read-only" || st.Mode == "default" || st.Mode == "off" ? ", board control" : "";
            // a pump follows no temp: its line is the rpm and the percent only
            string temp = st.SourceTemp != null && st.Role != "pump" ? ", " + SourceWord(st.Source) + " " + Temp(st.SourceTemp.Value) + (st.SmoothTemp != null ? " (smoothed " + Temp(st.SmoothTemp.Value) + ")" : "") : "";
            hdrNowText.Text = "Now: " + (st.Rpm != null ? Shown.Rpm(st.Rpm.Value) + " rpm" : "no rpm") + pct + temp + ".";
            DrawHeaderChart();
        }

        // the selected header's curve as it is being edited, on the same chart as the dashboard's (PlotHeader); the curve
        // dot and the why line only while the edit matches the curve the fan task runs (its status), else they would
        // describe a curve that is not on screen
        void DrawHeaderChart()
        {
            hdrChart.Children.Clear();
            var h = CurHeader;
            if (h == null) { hdrWhyText.Visibility = Visibility.Collapsed; return; }
            var st = CurStatus;
            var pts = HeaderConfig.Curve(h);
            double mn = HeaderConfig.Num(h, "minPct") ?? 0, mx = HeaderConfig.Num(h, "maxPct") ?? 100;
            bool same = st != null && st.MinPct == mn && st.MaxPct == mx && st.Curve.Count == pts.Count
                && st.Curve.Zip(pts, (a, b) => a[0] == b[0] && a[1] == b[1]).All(x => x);
            string dump = string.IsNullOrEmpty(LayoutDumpPath) ? null : LayoutDumpPath + ".set-" + DumpName(HeaderConfig.Match(h));
            PlotHeader(hdrChart, pts, mn, mx, HeaderConfig.Source(h), st, same ? st.CurvePct : null, dump);
            hdrWhyText.Text = same && hdrChart.Visibility == Visibility.Visible ? WhyWords(st) : "";
            hdrWhyText.Visibility = hdrWhyText.Text.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
        }

        object[] FormFields()
        {
            var o = new List<object>();
            foreach (var g in hdrForm.Children.OfType<Grid>().Where(g => g.ColumnDefinitions.Count == 2 && g.Visibility == Visibility.Visible))
            {
                var l = g.Children.OfType<TextBlock>().FirstOrDefault();
                var ctl = g.Children.OfType<StackPanel>().FirstOrDefault()?.Children.OfType<FrameworkElement>().FirstOrDefault();
                if (l == null || ctl == null) continue;
                try { var x = ctl.TranslatePoint(new Point(0, 0), hdrForm).X; o.Add(new { label = l.Text, x = Math.Round(x, 1), w = Math.Round(ctl.ActualWidth, 1) }); } catch (InvalidOperationException) { }
            }
            return o.ToArray();
        }

        // --render's per-header receipt: which view the dashboard shows and every curve cell's words
        object FansReport() => new
        {
            perHeader = PerHeaderView,
            fansOff = fansOff,
            legacyChartShown = legacyChartCard != null && legacyChartCard.Visibility == Visibility.Visible,
            legacyFanShown = legacyFanCard != null && legacyFanCard.Visibility == Visibility.Visible,
            curvesShown = curvesCard != null && curvesCard.Visibility == Visibility.Visible,
            // v1.2.2: the cooling health banner (shown, its title and each warning's id and since line) and the CPU clock line
            healthShown = healthBar.Visibility == Visibility.Visible && healthBar.ActualHeight > 0,
            healthTitle = healthTitle.Text,
            health = healthNow.Select(h => new { id = h.Id, kind = h.Kind, message = h.Message, since = SinceLine(h) }).ToArray(),
            clock = clockText.Visibility == Visibility.Visible ? clockText.Text : "",
            curves = curveGrid.Children.OfType<FrameworkElement>().Select(c => AutomationProperties.GetName(c)).ToArray(),
            // v1.1.1 (gate note 3): px of the Fan curves grid that no cell needs (its height minus, per row, the tallest
            // cell's own height with its margins); 0 = no empty band under a cell
            curvesSlack = curveGrid.Children.Count == 0 ? 0 : Math.Round(curveGrid.ActualHeight - curveGrid.Children.OfType<FrameworkElement>()
                .GroupBy(e => Grid.GetRow(e)).Sum(g => g.Max(e => e.DesiredSize.Height)), 1),
            rows = fanRows.Children.OfType<FrameworkElement>().Select(c => AutomationProperties.GetName(c)).ToArray(),
            // v1.1.1 (gate note 4): Settings > Fans, every form row's label and its control's left edge and width (px from the
            // form's left); one shared control column = one x
            fields = FormFields(),
            temps = tempWrap.Children.OfType<FrameworkElement>().Select(c => AutomationProperties.GetName(c)).ToArray(),
        };

        // --render's clip check: every shown one-line text wider than the box it got (ellipsis, or cut), every element the
        // layout cut narrower than itself (a combo box past the panel edge), every element past the page's right edge
        static List<object> ClipReport(FrameworkElement root, double width, double dpi)
        {
            var o = new List<object>();
            void Walk(DependencyObject d)
            {
                if (d is UIElement u && u.Visibility != Visibility.Visible) return;
                if (d is FrameworkElement fe && fe.ActualWidth > 0)
                {
                    string what = fe is TextBlock t0 ? t0.Text : fe is ContentControl c0 && c0.Content is string s0 ? s0 : AutomationProperties.GetName(fe);
                    Rect b;
                    try { b = fe.TransformToAncestor(root).TransformBounds(new Rect(0, 0, fe.ActualWidth, fe.ActualHeight)); } catch { b = Rect.Empty; }
                    if (fe is TextBlock tb && tb.TextWrapping == TextWrapping.NoWrap && !string.IsNullOrEmpty(tb.Text) && tb.Inlines.Count <= 1)
                    {
                        var ft = new FormattedText(tb.Text, CultureInfo.CurrentUICulture, tb.FlowDirection, new Typeface(tb.FontFamily, tb.FontStyle, tb.FontWeight, tb.FontStretch), tb.FontSize, Brushes.Black, dpi / 96.0);
                        double room = tb.ActualWidth - tb.Padding.Left - tb.Padding.Right;
                        if (ft.WidthIncludingTrailingWhitespace > room + 0.5) o.Add(new { kind = "text", text = tb.Text, need = Math.Round(ft.WidthIncludingTrailingWhitespace, 1), got = Math.Round(room, 1) });
                    }
                    var clip = System.Windows.Controls.Primitives.LayoutInformation.GetLayoutClip(fe);
                    if (clip != null && !clip.Bounds.IsEmpty && clip.Bounds.Width + 0.5 < fe.ActualWidth && (fe is Control || fe is TextBlock))
                        o.Add(new { kind = "cut", type = fe.GetType().Name, text = what, need = Math.Round(fe.ActualWidth, 1), got = Math.Round(clip.Bounds.Width, 1) });
                    if (!b.IsEmpty && b.Right > width + 0.5 && (fe is Control || fe is TextBlock))
                        o.Add(new { kind = "outside", type = fe.GetType().Name, text = what, right = Math.Round(b.Right, 1), page = width });
                }
                if (d is Visual || d is System.Windows.Media.Media3D.Visual3D)
                    for (int i = 0; i < VisualTreeHelper.GetChildrenCount(d); i++) Walk(VisualTreeHelper.GetChild(d, i));
            }
            Walk(root);
            return o;
        }

        // Save: the headers first (their own lock and file write); null = saved or nothing to save, else the reason
        string SaveHeaders()
        {
            if (!HeadersDirty) return null;
            string err;
            try { err = HeaderConfig.Save(cfgPath, hdrWork, hdrBase); } catch (Exception ex) { err = "Saving the fan headers failed: " + ex.Message; }
            if (err == null) { int keep = hdrIndex; LoadHeaders(); hdrIndex = keep; }
            return err;
        }
    }
}
