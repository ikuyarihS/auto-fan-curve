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
        readonly System.Windows.Controls.Primitives.UniformGrid curveGrid = new System.Windows.Controls.Primitives.UniformGrid { Columns = 1 };
        public bool PerHeaderView { get; private set; }
        FanStatus fanStatus;
        List<JsonObject> hdrWork = new List<JsonObject>();
        List<JsonObject> hdrBase = new List<JsonObject>();
        string hdrSaved = "[]", hdrLoadError;
        readonly ComboBox hdrPick = new ComboBox { MinWidth = 200, MaxWidth = Tokens.BoxMax + Tokens.S6 * 2, HorizontalAlignment = HorizontalAlignment.Left };
        readonly StackPanel hdrForm = new StackPanel();
        readonly Canvas hdrChart = new Canvas { Height = 140, ClipToBounds = true, Margin = new Thickness(0, Tokens.S2, 0, Tokens.S3) };
        readonly TextBlock hdrNowText = Small(), hdrNoneText = Small();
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

        static string Pct(double v) => v.ToString("0", Inv) + "%";
        static string Temp(double v) => v.ToString("0.0", Inv) + " °C";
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
            ToolTipService.SetToolTip(curvesCard, "Each driven header's curve: fan percent by its own source temp, as the fan task runs it. The ring is now (smoothed temp, percent set). Edit a curve in Settings, Fans.");
            curveGrid.SizeChanged += (s, e) => { int want = e.NewSize.Width >= 600 && curveGrid.Children.Count > 1 ? 2 : 1; if (curveGrid.Columns != want) curveGrid.Columns = want; };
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
            if (fansCard == null) return;
            fansCard.Visibility = show ? Visibility.Visible : Visibility.Collapsed;
            tempsCard.Visibility = s != null && s.Temps.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
            fanRows.Children.Clear(); tempWrap.Children.Clear(); curveGrid.Children.Clear();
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
                curveGrid.Columns = curveGrid.ActualWidth >= 600 && curveGrid.Children.Count > 1 ? 2 : (curveGrid.ActualWidth == 0 && curveGrid.Children.Count > 1 ? 2 : 1);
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
            sub.Text = h.Role == "pump" ? "Pump, read only (never written)" : RoleWord(h.Role) + ", " + src;
            sub.ToolTip = (h.Note.Length > 0 ? h.Note + ". " : "") + "Role from " + (h.RoleWhy.Length > 0 ? h.RoleWhy : "detection") + ".";
            left.Children.Add(name); left.Children.Add(sub);
            var rpm = new TextBlock { VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Right, Margin = new Thickness(Tokens.S2, 0, Tokens.S4, 0) };
            System.Windows.Documents.Typography.SetNumeralAlignment(rpm, FontNumeralAlignment.Tabular);
            rpm.Inlines.Add(new System.Windows.Documents.Run(h.Rpm != null ? h.Rpm.Value.ToString("#,0", Inv) : "-") { FontSize = Tokens.TextStat, FontWeight = FontWeights.SemiBold });
            var unit = new System.Windows.Documents.Run(" rpm") { FontSize = Tokens.TextDense };
            unit.SetResourceReference(System.Windows.Documents.TextElement.ForegroundProperty, "TextFillColorSecondaryBrush");
            rpm.Inlines.Add(unit);
            Grid.SetColumn(rpm, 1);
            var right = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            string word; double? share = null;
            switch (h.Mode)
            {
                case "software": word = h.Pct != null ? Pct(h.Pct.Value) : "-"; share = h.Pct; break;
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
            AutomationProperties.SetName(g, $"{h.Name}: {(h.Rpm != null ? h.Rpm.Value.ToString("0", Inv) + " rpm" : "no rpm")}, {sub.Text}, {word}");
            return g;
        }

        // one header's curve on the dashboard: its name, what it follows and the reading now, then the chart
        UIElement CurveCell(HeaderRow h)
        {
            var sp = new StackPanel { Margin = new Thickness(0, 0, Tokens.S4, Tokens.S3) };
            var name = new TextBlock { Text = h.Name, FontSize = Tokens.TextBody, FontWeight = FontWeights.SemiBold, TextWrapping = TextWrapping.Wrap };
            var sub = Small(); sub.TextWrapping = TextWrapping.Wrap;
            string now = h.SourceTemp != null ? ", now " + Temp(h.SourceTemp.Value) : "";
            string at = h.Pct != null ? ", set " + Pct(h.Pct.Value) : h.Mode == "default" || h.Mode == "off" || h.Mode == "read-only" ? ", board control" : "";
            sub.Text = RoleWord(h.Role) + ", follows " + SourceWord(h.Source) + now + at;
            var c = new Canvas { Height = 120, ClipToBounds = true, Margin = new Thickness(0, Tokens.S2, 0, 0) };
            var pts = h.Curve; double mn = h.MinPct, mx = h.MaxPct; double? nt = h.SmoothTemp, np = h.Pct;
            c.SizeChanged += (o, e) => DrawCurve(c, pts, mn, mx, nt, np);
            AutomationProperties.SetName(c, h.Name + " curve: fan percent by " + SourceWord(h.Source));
            sp.Children.Add(name); sp.Children.Add(sub); sp.Children.Add(c);
            AutomationProperties.SetName(sp, h.Name + ": " + sub.Text);
            return sp;
        }

        UIElement TempCell(TempRow t)
        {
            var sp = new StackPanel { Width = 132, Margin = new Thickness(0, 0, Tokens.S2, Tokens.S3) };
            var v = new TextBlock { Text = Temp(t.Value), FontSize = Tokens.TextStat, FontWeight = FontWeights.SemiBold };
            System.Windows.Documents.Typography.SetNumeralAlignment(v, FontNumeralAlignment.Tabular);
            string label = t.Key == "cpu" ? "CPU (fan source)" : t.Key == "gpu" ? "GPU (fan source)" : t.Key == "board" ? "Board" : TempNames.Friendly(t.Key, t.Name);
            var l = Small(); l.Text = label; l.TextTrimming = TextTrimming.CharacterEllipsis; l.ToolTip = t.Name + " (source key " + t.Key + ")";
            sp.Children.Add(v); sp.Children.Add(l);
            AutomationProperties.SetName(sp, label + " " + Temp(t.Value));
            return sp;
        }

        // ---- Settings panel: Fans section ----
        StackPanel BuildFansEditor()
        {
            var sp = new StackPanel();
            var intro = Small(); intro.TextWrapping = TextWrapping.Wrap; intro.Margin = new Thickness(0, 0, 0, Tokens.S3);
            intro.Text = "Each fan header runs its own curve from its own temp. Save writes \"headers\" in fan-curve.json; the running fan task applies it within one poll, no restart. A pump is never written.";
            hdrNoneText.TextWrapping = TextWrapping.Wrap;
            hdrNoneText.Text = "No fan headers yet: the fan task detects them on a desktop board (it needs admin) and writes them to fan-curve.json.";
            AutomationProperties.SetName(hdrPick, "Fan header");
            hdrPick.SelectionChanged += (s, e) => { if (hdrBuilding || hdrPick.SelectedIndex < 0) return; hdrIndex = hdrPick.SelectedIndex; BuildHeaderForm(); };
            var pickRow = Labelled("Fan header", hdrPick, hdrPick);
            hdrChart.SizeChanged += (s, e) => DrawHeaderChart();
            AutomationProperties.SetName(hdrChart, "Header curve: fan percent by temperature");
            hdrNowText.TextWrapping = TextWrapping.Wrap;
            sp.Children.Add(intro); sp.Children.Add(hdrNoneText); sp.Children.Add(pickRow); sp.Children.Add(hdrNowText); sp.Children.Add(hdrChart); sp.Children.Add(hdrForm);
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
            foreach (var h in hdrWork) hdrPick.Items.Add(HeaderConfig.Match(h) + "  (" + RoleWord(HeaderConfig.Role(h)) + ")");
            // first load: the first header the fan task drives (radiator, then case fans), not an empty one
            if (!hdrPicked && hdrWork.Count > 0)
            {
                int pick = hdrWork.FindIndex(h => HeaderConfig.Role(h) == "radiator");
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
            if (h != null && hdrIndex < hdrPick.Items.Count) { hdrBuilding = true; hdrPick.Items[hdrIndex] = HeaderConfig.Match(h) + "  (" + RoleWord(HeaderConfig.Role(h)) + ")"; hdrPick.SelectedIndex = hdrIndex; hdrBuilding = false; }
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

        // a label over its control, the control the full width of the panel (for a control wider than the label row leaves)
        static StackPanel StackedRow(string label, FrameworkElement control)
        {
            var sp = new StackPanel { Margin = new Thickness(0, Tokens.S1, 0, Tokens.S2) };
            var l = new TextBlock { Text = label, TextWrapping = TextWrapping.Wrap, FontSize = Tokens.TextBody, Margin = new Thickness(0, 0, 0, Tokens.S1) };
            AutomationProperties.SetLabeledBy(control, l);
            sp.Children.Add(l); sp.Children.Add(control);
            return sp;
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
            if (h == null) { hdrChart.Visibility = Visibility.Collapsed; hdrNowText.Text = ""; return; }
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
                string pumpWhy = st != null && st.Role == "pump" ? "The fan task reads this header as a pump (" + (st.RoleWhy.Length > 0 ? st.RoleWhy : "detected") + "): it is never written, whatever the role says." : null;
                hdrForm.Children.Add(FormRow("Role", roleBox, pumpWhy));
                bool driven = role != "pump" && role != "empty" && role != "ignore" && !lockedPump;
                if (!driven)
                {
                    var why = Small(); why.TextWrapping = TextWrapping.Wrap; why.Margin = new Thickness(0, Tokens.S1, 0, 0);
                    why.Text = role == "pump" || lockedPump ? "Pump: read only. The board keeps its own pump speed." : role == "empty" ? "Empty header: never written." : "Ignored: the board keeps this header.";
                    hdrForm.Children.Add(why);
                    hdrChart.Visibility = Visibility.Collapsed;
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
                // full width under its label (StackedRow): the long choices ("Hotter of GPU and board", "GPU memory junction")
                // fit the narrow panel instead of running past its edge
                var srcBox = new ComboBox { HorizontalAlignment = HorizontalAlignment.Stretch, MaxWidth = Tokens.BoxMax + Tokens.S6 * 2 };
                var keys = new List<string>();
                foreach (var c in SourceChoices) { srcBox.Items.Add(c.Word); keys.Add(c.Key); }
                if (fanStatus != null) foreach (var t in fanStatus.Temps.Where(t => !keys.Contains(t.Key))) { srcBox.Items.Add(TempNames.Friendly(t.Key, t.Name)); keys.Add(t.Key); }
                string cur = string.Join(",", HeaderConfig.Source(h));
                if (cur.Length > 0 && !keys.Contains(cur)) { srcBox.Items.Add(cur); keys.Add(cur); }
                srcBox.SelectedIndex = cur.Length == 0 ? -1 : keys.IndexOf(cur);
                srcBox.SelectionChanged += (s, e) => { if (hdrBuilding || srcBox.SelectedIndex < 0) return; HeaderConfig.SetSource(h, keys[srcBox.SelectedIndex].Split(',')); HeaderChanged(); };
                AutomationProperties.SetName(srcBox, "Temp source");
                hdrForm.Children.Add(StackedRow("Temp source", srcBox));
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
                    hdrForm.Children.Add(row);
                }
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
            string temp = st.SourceTemp != null ? ", " + SourceWord(st.Source) + " " + Temp(st.SourceTemp.Value) + (st.SmoothTemp != null ? " (smoothed " + Temp(st.SmoothTemp.Value) + ")" : "") : "";
            hdrNowText.Text = "Now: " + (st.Rpm != null ? st.Rpm.Value.ToString("#,0", Inv) + " rpm" : "no rpm") + pct + temp + ".";
            DrawHeaderChart();
        }

        // the selected header's curve: temp 20..100 C across, 0..100% up; the live point (smoothed temp, percent set) marked
        void DrawHeaderChart()
        {
            hdrChart.Children.Clear();
            var h = CurHeader;
            if (h == null) return;
            var st = CurStatus;
            DrawCurve(hdrChart, HeaderConfig.Curve(h), HeaderConfig.Num(h, "minPct") ?? 0, HeaderConfig.Num(h, "maxPct") ?? 100,
                st?.SmoothTemp, st != null && st.SmoothTemp != null ? st.Pct : null);
        }

        // a [[temp, percent], ...] curve on a canvas: temp 20..100 C across, 0..100% up, held inside min..max; the live
        // point (smoothed temp, percent set) ringed when both are known
        void DrawCurve(Canvas cv, List<double[]> pts, double mn, double mx, double? nowT, double? nowP)
        {
            cv.Children.Clear();
            double w = cv.ActualWidth, ht = cv.Height;
            if (w < 40) return;
            const double t0 = 20, t1 = 100, padL = 32, padB = 18, padT = 6;
            double pw = w - padL - 4, ph = ht - padB - padT;
            Point P(double t, double p) => new Point(padL + (Math.Max(t0, Math.Min(t1, t)) - t0) / (t1 - t0) * pw, padT + (1 - Math.Max(0, Math.Min(100, p)) / 100.0) * ph);
            Brush Res(string k) => (TryFindResource(k) as Brush) ?? Brushes.Gray;
            var grid = Res("ControlStrokeColorDefaultBrush");
            foreach (var p in new[] { 0.0, 50, 100 })
            {
                var y = P(t0, p).Y;
                cv.Children.Add(new SH.Line { X1 = padL, X2 = padL + pw, Y1 = y, Y2 = y, Stroke = grid, StrokeThickness = 1 });
                var l = new TextBlock { Text = Pct(p), FontSize = Tokens.TextDense, Foreground = Res("TextFillColorSecondaryBrush") };
                Canvas.SetLeft(l, 0); Canvas.SetTop(l, y - 8); cv.Children.Add(l);
            }
            foreach (var t in new[] { 40.0, 60, 80 })
            {
                var x = P(t, 0).X;
                var l = new TextBlock { Text = t.ToString("0", Inv) + "°", FontSize = Tokens.TextDense, Foreground = Res("TextFillColorSecondaryBrush") };
                Canvas.SetLeft(l, x - 8); Canvas.SetTop(l, padT + ph + 2); cv.Children.Add(l);
            }
            if (pts == null || pts.Count == 0) return;
            var line = new SH.Polyline { Stroke = Res("TextFillColorPrimaryBrush"), StrokeThickness = 2, StrokeLineJoin = PenLineJoin.Round };
            double Clamp(double p) => Math.Max(mn, Math.Min(mx, p));
            line.Points.Add(P(t0, Clamp(pts[0][1])));
            foreach (var p in pts) line.Points.Add(P(p[0], Clamp(p[1])));
            line.Points.Add(P(t1, Clamp(pts[pts.Count - 1][1])));
            cv.Children.Add(line);
            foreach (var p in pts)
            {
                var c = P(p[0], Clamp(p[1]));
                var dot = new SH.Ellipse { Width = 6, Height = 6, Fill = Res("TextFillColorPrimaryBrush") };
                Canvas.SetLeft(dot, c.X - 3); Canvas.SetTop(dot, c.Y - 3); cv.Children.Add(dot);
            }
            if (nowT != null && nowP != null)
            {
                var c = P(nowT.Value, nowP.Value);
                var now = new SH.Ellipse { Width = 10, Height = 10, Stroke = Res("TextFillColorPrimaryBrush"), StrokeThickness = 2, Fill = Res("SolidBackgroundFillColorBaseBrush") };
                now.ToolTip = "Now: " + Temp(nowT.Value) + ", " + Pct(nowP.Value);
                Canvas.SetLeft(now, c.X - 5); Canvas.SetTop(now, c.Y - 5); cv.Children.Add(now);
            }
        }

        // --render's per-header receipt: which view the dashboard shows and every curve cell's words
        object FansReport() => new
        {
            perHeader = PerHeaderView,
            fansOff = fansOff,
            legacyChartShown = legacyChartCard != null && legacyChartCard.Visibility == Visibility.Visible,
            legacyFanShown = legacyFanCard != null && legacyFanCard.Visibility == Visibility.Visible,
            curvesShown = curvesCard != null && curvesCard.Visibility == Visibility.Visible,
            curves = curveGrid.Children.OfType<FrameworkElement>().Select(c => AutomationProperties.GetName(c)).ToArray(),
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
