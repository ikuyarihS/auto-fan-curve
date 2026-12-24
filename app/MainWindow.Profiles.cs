// Profiles (v1.2.0): the dashboard's Profile card (switch Auto / Quiet / Balanced / Cool / Game / your own in one click,
// the CPU target of the running one, what runs and why, the hard ceiling, learning on or off) and the Settings panel's Profiles section (switching rules,
// the profile editor, fan pins, learning), the tray's Profile menu and the Ctrl+Alt+F hotkey. Live choices go to
// fan-control.json, definitions to fan-curve.json; fan-curve.ps1 reads both within one poll. app/DESIGN.md, "Profiles".
using System;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using System.Text.Json.Nodes;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Media;
using WF = System.Windows.Forms;

namespace FanCurveApp
{
    public sealed partial class MainWindow
    {
        const string GlyphProfiles = "\uE8AB", GlyphCeiling = "\uE7BA", GlyphLearn = "\uE9D9";
        Border profileCard;
        readonly Grid profSegGrid = new Grid();
        readonly Border profSegTrack = new Border();
        readonly ComboBox profPickDash = new ComboBox { MinWidth = 200, MaxWidth = Tokens.BoxMax, HorizontalAlignment = HorizontalAlignment.Left };
        readonly List<Button> profSegs = new List<Button>();
        readonly TextBlock profNowText = new TextBlock { TextWrapping = TextWrapping.Wrap, FontSize = Tokens.TextBody, Margin = new Thickness(0, Tokens.S3, 0, 0) };
        readonly TextBlock profCeilText = new TextBlock { TextWrapping = TextWrapping.Wrap, FontSize = Tokens.TextBody };
        readonly Grid profCeilRow = new Grid { Margin = new Thickness(0, Tokens.S2, 0, 0), Visibility = Visibility.Collapsed };
        // v1.2.5: a temp that is not read any more and goes on counting with its last reading (the fans' notes in fan-auto.json)
        readonly TextBlock profLostText = new TextBlock { TextWrapping = TextWrapping.Wrap, FontSize = Tokens.TextBody };
        readonly Grid profLostRow = new Grid { Margin = new Thickness(0, Tokens.S2, 0, 0), Visibility = Visibility.Collapsed };
        readonly CheckBox learnDash = new CheckBox { Margin = new Thickness(0, Tokens.S3, 0, 0) };
        readonly TextBlock learnDashText = Small(), profStaleText = Small();
        string profSegSig = "";
        bool profBuilding;
        Profiles.Set profSet = new Profiles.Set();
        ControlState ctl = new ControlState();
        AutoState autoSt = new AutoState();
        public string ActiveProfile => autoSt.Active(profSet, ctl);

        // ---- dashboard: "Keep CPU under [-] 75 °C [+]", cpuTargetC of the profile that runs (v1.2.5) ----
        // A change waits TargetSaveMs after the last one, then goes to fan-curve.json on its own (Profiles.SaveCpuTarget: that
        // one key). tgtProfile = the profile the box shows; tgtPend = the change that waits, with the profile it was made
        // for, so a switch in between never moves it to another profile
        NumberBox tgtBox;
        string tgtProfile; (string Name, double V)? tgtPend;
        readonly TextBlock tgtProfText = new TextBlock { FontSize = Tokens.TextBody, VerticalAlignment = VerticalAlignment.Center, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, Tokens.S1, 0, Tokens.S1) };
        readonly TextBlock tgtHint = Small(), tgtSay = Small(), cpuKeepText = new TextBlock();
        readonly TextBlock tgtSayIcon = new TextBlock { Text = GlyphWarn, FontFamily = IconFont, FontSize = Tokens.TextIcon, Margin = new Thickness(0, 0, Tokens.S2, 0), VerticalAlignment = VerticalAlignment.Top };
        readonly DockPanel tgtSayRow = new DockPanel { Margin = new Thickness(0, Tokens.S1, 0, 0), Visibility = Visibility.Collapsed };
        System.Windows.Threading.DispatcherTimer tgtTimer;

        UIElement BuildTargetRow()
        {
            var r = Profiles.TopRanges.First(x => x.Key == "cpuTargetC");
            tgtBox = new NumberBox(new Field("$.profiles.cpuTargetC", "Keep CPU under", r.Lo, r.Hi, 1, "\u00B0C"), false, true)
            { Minimum = r.Lo, Maximum = r.Hi, TickFrequency = 1, SmallChange = 1, LargeChange = 5, Value = 75, Margin = new Thickness(0, 0, Tokens.S3, 0), VerticalAlignment = VerticalAlignment.Center };
            AutomationProperties.SetName(tgtBox, "Keep CPU under (\u00B0C)");
            tgtTimer = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromMilliseconds(Tokens.TargetSaveMs) };
            tgtTimer.Tick += (s, e) => { SaveTarget(); RefreshProfiles(); };
            tgtBox.ValueChanged += (s, e) => { if (profBuilding) return; if (e.NewValue != e.OldValue) TargetChanged(); else SayTarget(tgtBox.Error); };
            // a number still being typed is taken once it stands for a moment and is in range ("7" on the way to "72" is not)
            tgtBox.TextEdited += () => { tgtTimer.Interval = TimeSpan.FromMilliseconds(Tokens.TargetTypeMs); tgtTimer.Stop(); tgtTimer.Start(); };
            var label = new TextBlock { Text = "Keep CPU under", FontSize = Tokens.TextBody, FontWeight = FontWeights.SemiBold, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, Tokens.S3, 0) };
            var row = new WrapPanel();
            row.Children.Add(label); row.Children.Add(tgtBox); row.Children.Add(tgtProfText);
            tgtHint.TextWrapping = tgtSay.TextWrapping = TextWrapping.Wrap; tgtHint.Margin = new Thickness(0, Tokens.S1, 0, 0); tgtSay.Margin = new Thickness(0);
            AutomationProperties.SetLiveSetting(tgtSay, AutomationLiveSetting.Assertive); AutomationProperties.SetLiveSetting(tgtProfText, AutomationLiveSetting.Polite);
            tgtSayIcon.SetResourceReference(TextBlock.ForegroundProperty, "SystemFillColorCriticalBrush");
            tgtSay.SetResourceReference(TextBlock.ForegroundProperty, "SystemFillColorCriticalBrush");
            DockPanel.SetDock(tgtSayIcon, Dock.Left); tgtSayRow.Children.Add(tgtSayIcon); tgtSayRow.Children.Add(tgtSay);
            var sp = new StackPanel { Margin = new Thickness(0, Tokens.S3, 0, 0) };
            sp.Children.Add(row); sp.Children.Add(tgtSayRow); sp.Children.Add(tgtHint);
            return sp;
        }

        // the CPU target a profile has, the change that still waits counted in
        double CpuTargetOf(string name) =>
            tgtPend is (string Name, double V) p && string.Equals(p.Name, name, StringComparison.OrdinalIgnoreCase) ? p.V : Profiles.CpuTarget(profSet.Get(name));

        void TargetChanged()
        {
            if (tgtProfile == null) return;
            tgtPend = (tgtProfile, tgtBox.Value);
            SayTarget(null);
            SyncEditorTarget(tgtProfile, tgtBox.Value, null);
            PaintTargetNumber();
            tgtTimer.Interval = TimeSpan.FromMilliseconds(Tokens.TargetSaveMs); tgtTimer.Stop(); tgtTimer.Start();
        }

        void SayTarget(string text)
        {
            tgtSay.Text = text ?? "";
            tgtSayRow.Visibility = tgtSay.Text.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
        }

        // the waiting change (and a number typed but not entered yet) to the profile it was made for, now
        void SaveTarget()
        {
            if (tgtBox == null) return;
            tgtBox.CommitTyped();
            tgtTimer.Stop();
            if (!(tgtPend is (string Name, double V) p)) return;
            var before = profSet;
            var err = Profiles.SaveCpuTarget(cfgPath, p.Name, p.V);
            tgtPend = null;
            LoadProfileSet();
            if (err != null)
            {
                double real = Profiles.CpuTarget(profSet.Get(p.Name));
                SyncEditorTarget(p.Name, real, p.V);
                SayTarget("Not saved: " + err + "." + (profSet.Get(p.Name) != null ? " " + p.Name + " stays at " + Shown.Short(real) + " \u00B0C." : ""));
                return;
            }
            // a built-in that just got its entry changes the editor's list mark only: its unsaved edits stay, no reload
            if (edPickSig.Length > 0 && edPickSig == EditorSig(before) && before.List.Select(e => e.Name).SequenceEqual(profSet.List.Select(e => e.Name))) { edPickSig = EditorSig(profSet); PaintEditorButtons(); }
        }

        // the profile editor shows the same number; its other unsaved edits stay. onlyIf: only a box that still holds that value
        void SyncEditorTarget(string name, double v, double? onlyIf)
        {
            if (edTargetBox == null || !string.Equals(edCur, name, StringComparison.OrdinalIgnoreCase) || (onlyIf != null && edTargetBox.Value != onlyIf.Value)) return;
            bool was = profBuilding; profBuilding = true;
            edWork["cpuTargetC"] = v; edTargetBox.Show(v);
            profBuilding = was;
        }

        // the number everywhere else it shows: the CPU gauge and the profile buttons' tooltips
        void PaintTargetNumber()
        {
            if (tgtProfile == null) return;
            string v = Shown.Short(CpuTargetOf(tgtProfile)) + " \u00B0C";
            cpuKeepText.Text = "Keep under " + v; cpuKeepText.Visibility = Visibility.Visible;
            var card = statCards.FirstOrDefault(s => s.Value == cpuText).Card;
            if (card != null) ToolTipService.SetToolTip(card, "The fans keep the CPU under " + v + " in the " + tgtProfile + " profile. Change it in the Profile card below.");
            for (int k = 1; k < profSegs.Count && k <= profSet.List.Count; k++) profSegs[k].ToolTip = ProfileTip(profSet.List[k - 1].Name);
        }

        void PaintTarget(string active)
        {
            if (tgtBox == null) return;
            bool other = !string.Equals(active, tgtProfile, StringComparison.OrdinalIgnoreCase);
            tgtProfile = active;
            double v = CpuTargetOf(active);
            bool was = profBuilding; profBuilding = true;
            if (other || (!tgtBox.Editing && tgtBox.Value != v)) tgtBox.Show(v);
            profBuilding = was;
            tgtProfText.Text = "in the " + active + " profile";
            var dp = DriveParams(cfgPath);
            bool on = profSet.Learning && ctl.Learning && Profiles.Normalize(active, profSet.Get(active)?.Body)["learn"].GetValue<bool>();
            tgtHint.Text = "A lower number is cooler and louder." + (on ? "" : " Learning is off for this profile, so the fans do not follow it now.")
                + (dp.Target ? " Target mode is on too: it has its own CPU target (" + Shown.Short(dp.CpuTarget) + " \u00B0C) in Settings, Tuning." : "");
            if (profSet.Unreadable && tgtSay.Text.Length == 0) SayTarget("fan-curve.json cannot be read now: this is the last number read.");
            else if (!profSet.Unreadable && tgtSay.Text.StartsWith("fan-curve.json cannot", StringComparison.Ordinal)) SayTarget(null);
            PaintTargetNumber();
        }

        // the profiles as the file has them; while it cannot be read the last good ones stay (as the fan task does)
        void LoadProfileSet()
        {
            Profiles.Set s;
            try { s = Profiles.Load(cfgPath); } catch { s = new Profiles.Set { Unreadable = true }; foreach (var n in Profiles.BuiltInNames) s.List.Add(new Profiles.Entry { Name = n, Body = Profiles.BuiltIn(n), BuiltIn = true }); }
            if (s.Unreadable && profSet.List.Count > 0) profSet.Unreadable = true; else profSet = s;
        }
        public int ProfileCount => profSet.List.Count;

        // ---- dashboard: the Profile card ----
        UIElement BuildProfileCard()
        {
            var sp = new StackPanel();
            // CP-28 segmented control: Auto first, then each profile; the chosen one carries the pill (neutral, C-2: Save keeps
            // the one accent). Over 6 choices a ComboBox replaces it, so the track never wraps or truncates a name
            profSegTrack.CornerRadius = new CornerRadius(Tokens.RadiusMd); profSegTrack.Padding = new Thickness(Tokens.S0); profSegTrack.BorderThickness = new Thickness(Tokens.Hairline);
            profSegTrack.HorizontalAlignment = HorizontalAlignment.Left;
            profSegTrack.SetResourceReference(Border.BackgroundProperty, "SubtleFillColorSecondaryBrush");
            profSegTrack.SetResourceReference(Border.BorderBrushProperty, "ControlStrokeColorDefaultBrush");
            profSegTrack.Child = profSegGrid;
            AutomationProperties.SetName(profSegGrid, "Fan profile");
            AutomationProperties.SetName(profPickDash, "Fan profile");
            profPickDash.Visibility = Visibility.Collapsed;
            profPickDash.SelectionChanged += (s, e) => { if (profBuilding || profPickDash.SelectedIndex < 0) return; PickProfile(profPickDash.SelectedIndex == 0 ? null : profSet.List[profPickDash.SelectedIndex - 1].Name); };
            AutomationProperties.SetLiveSetting(profNowText, AutomationLiveSetting.Polite);
            AutomationProperties.SetLiveSetting(profCeilText, AutomationLiveSetting.Assertive);
            profCeilText.SetResourceReference(TextBlock.ForegroundProperty, "SystemFillColorCriticalBrush");
            // the ceiling: icon plus text in the error colour (never colour alone, C-20)
            var ceilIcon = new TextBlock { Text = GlyphCeiling, FontFamily = IconFont, FontSize = Tokens.TextIcon, Margin = new Thickness(0, Tokens.S0, Tokens.S2, 0), VerticalAlignment = VerticalAlignment.Top };
            ceilIcon.SetResourceReference(TextBlock.ForegroundProperty, "SystemFillColorCriticalBrush");
            profCeilRow.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto }); profCeilRow.ColumnDefinitions.Add(new ColumnDefinition());
            Grid.SetColumn(profCeilText, 1); profCeilRow.Children.Add(ceilIcon); profCeilRow.Children.Add(profCeilText);
            // a lost temp: the warning icon plus plain text (a caution, no error: the fan is safe, only faster than it may need)
            var lostIcon = new TextBlock { Text = GlyphWarn, FontFamily = IconFont, FontSize = Tokens.TextIcon, Margin = new Thickness(0, Tokens.S0, Tokens.S2, 0), VerticalAlignment = VerticalAlignment.Top };
            AutomationProperties.SetLiveSetting(profLostText, AutomationLiveSetting.Polite);
            profLostRow.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto }); profLostRow.ColumnDefinitions.Add(new ColumnDefinition());
            Grid.SetColumn(profLostText, 1); profLostRow.Children.Add(lostIcon); profLostRow.Children.Add(profLostText);
            learnDash.Content = new TextBlock { Text = "Adjust on the fly (learn from the thermal log)", TextWrapping = TextWrapping.Wrap };
            AutomationProperties.SetName(learnDash, "Adjust on the fly: learn from the thermal log");
            ToolTipService.SetToolTip(learnDash, "On: each fan's speed is trimmed a few percent up or down, inside the profile's limits, from what the thermal log shows a change buys (the least noise that holds the target). Off: the curves run as drawn; what was learned is kept.");
            learnDash.Checked += (s, e) => SetLearning(true); learnDash.Unchecked += (s, e) => SetLearning(false);
            learnDashText.TextWrapping = TextWrapping.Wrap;
            profStaleText.TextWrapping = TextWrapping.Wrap; profStaleText.Visibility = Visibility.Collapsed;
            sp.Children.Add(profSegTrack); sp.Children.Add(profPickDash); sp.Children.Add(BuildTargetRow()); sp.Children.Add(profNowText); sp.Children.Add(profCeilRow); sp.Children.Add(profLostRow);
            sp.Children.Add(learnDash); sp.Children.Add(learnDashText); sp.Children.Add(profStaleText);
            profileCard = Card("Profile", sp);
            AutomationProperties.SetName(profileCard, "Profile");
            ToolTipService.SetToolTip(profileCard, "Auto picks the profile (Game while a game runs or the GPU is busy, else the default); a click pins one until you pick Auto. Ctrl+Alt+F and the tray menu switch too. The hard ceiling (CPU " + Shown.Short(Profiles.DefaultCeilingC) + " \u00B0C by default) runs every fan at full speed whatever is picked.");
            return profileCard;
        }

        void BuildProfileSegments()
        {
            var names = profSet.List.Select(e => e.Name).ToList();
            string sig = string.Join("|", names);
            if (sig == profSegSig) return;
            profSegSig = sig;
            profSegGrid.Children.Clear(); profSegGrid.ColumnDefinitions.Clear(); profSegs.Clear();
            profBuilding = true;
            profPickDash.Items.Clear(); profPickDash.Items.Add("Auto");
            foreach (var n in names) profPickDash.Items.Add(n);
            profBuilding = false;
            bool seg = names.Count + 1 <= 6;
            profSegTrack.Visibility = seg ? Visibility.Visible : Visibility.Collapsed;
            profPickDash.Visibility = seg ? Visibility.Collapsed : Visibility.Visible;
            if (!seg) return;
            var all = new List<string> { null }; all.AddRange(names);
            for (int k = 0; k < all.Count; k++)
            {
                int kk = k; string n = all[k];
                profSegGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
                var b = new Button { Content = n ?? "Auto", MinHeight = Tokens.TargetMin, Padding = new Thickness(Tokens.S3, Tokens.S1, Tokens.S3, Tokens.S1), Background = Brushes.Transparent, BorderThickness = new Thickness(Tokens.Hairline), BorderBrush = Brushes.Transparent, HorizontalAlignment = HorizontalAlignment.Stretch };
                b.ToolTip = n == null ? "Auto: the rules pick (Game while a listed game runs or the GPU is busy), else the default profile" : ProfileTip(n);
                AutomationProperties.SetName(b, (n ?? "Auto") + " profile");
                Grid.SetColumn(b, k);
                b.Click += (s, e) => PickProfile(n);
                b.PreviewKeyDown += (s, e) =>
                {
                    int to = e.Key == System.Windows.Input.Key.Right ? kk + 1 : e.Key == System.Windows.Input.Key.Left ? kk - 1 : -2;
                    if (to == -2) return;
                    if (to >= 0 && to < profSegs.Count) profSegs[to].Focus();
                    e.Handled = true;
                };
                profSegGrid.Children.Add(b); profSegs.Add(b);
            }
        }

        string ProfileTip(string n)
        {
            var p = Profiles.Normalize(n, profSet.Get(n)?.Body);
            double D(JsonNode x) => AutoState.D(x) ?? 0;
            return $"{n}: targets CPU {Shown.Short(CpuTargetOf(n))} \u00B0C, GPU {Shown.Short(D(p["gpuTargetC"]))} \u00B0C. Click to pin it (auto switching waits until you pick Auto).";
        }

        // the pinned segment (or Auto) carries the pill: a neutral fill with a hairline edge
        void PaintProfileSegments()
        {
            string pinned = profSet.Find(ctl.Pin);
            for (int k = 0; k < profSegs.Count; k++)
            {
                string n = k == 0 ? null : profSet.List[k - 1].Name;
                bool on = n == null ? pinned == null : string.Equals(n, pinned, StringComparison.OrdinalIgnoreCase);
                var b = profSegs[k];
                if (on) { b.SetResourceReference(Control.BackgroundProperty, "ControlFillColorDefaultBrush"); b.SetResourceReference(Control.BorderBrushProperty, "ControlStrokeColorDefaultBrush"); b.FontWeight = FontWeights.SemiBold; }
                else { b.Background = Brushes.Transparent; b.BorderBrush = Brushes.Transparent; b.FontWeight = FontWeights.Normal; }
                AutomationProperties.SetItemStatus(b, on ? "selected" : "");
            }
            profBuilding = true;
            int idx = pinned == null ? 0 : profSet.List.FindIndex(e => e.Name == pinned) + 1;
            if (profPickDash.Items.Count > idx) profPickDash.SelectedIndex = idx;
            profBuilding = false;
        }

        void PickProfile(string name)
        {
            if (profBuilding) return;
            var c = ControlState.Read(cfgPath);
            c.Pin = name;
            var err = c.Write(cfgPath);
            if (err != null) { profNowText.Text = "Could not switch: " + err; return; }
            RefreshProfiles();
        }

        void SetLearning(bool on)
        {
            if (profBuilding) return;
            var c = ControlState.Read(cfgPath);
            c.Learning = on;
            var err = c.Write(cfgPath);
            if (err != null) { learnDashText.Text = "Could not change learning: " + err; return; }
            RefreshProfiles();
        }

        static string WhyText(string why) => string.IsNullOrEmpty(why) ? "" : why;

        static string FanTrimLine(JsonObject f)
        {
            string name = AutoState.Str(f["name"]);
            var tp = AutoState.D(f["trimPct"]); var tr = AutoState.D(f["trimRpm"]);
            string trim = tp != null && tp.Value != 0 ? (tp.Value > 0 ? "+" : "") + Shown.Short(tp.Value) + "%" : tr != null && tr.Value != 0 ? (tr.Value > 0 ? "+" : "") + Shown.Whole(tr.Value) + " rpm" : "";
            string why = AutoState.Str(f["learnWhy"]);
            if (trim.Length == 0 && why.Length == 0) return null;
            return (name == "fan" ? "Fan" : name) + (trim.Length > 0 ? " " + trim : "") + (why.Length > 0 ? ": " + why : "");
        }

        // every 3 s with the logs: the profiles (fan-curve.json), the live choices (fan-control.json) and the script's report
        // (fan-auto.json) into the card, the Settings lines and the tray
        void RefreshProfiles()
        {
            LoadProfileSet();
            ctl = ControlState.Read(cfgPath);
            autoSt = AutoState.Read(cfgPath);
            if (profileCard == null) return;
            // the profile switched: a target change that still waits goes to the profile it was made for, before the box
            // shows the other one
            if (tgtProfile != null && !string.Equals(ActiveProfile, tgtProfile, StringComparison.OrdinalIgnoreCase)) { SayTarget(null); SaveTarget(); }
            BuildProfileSegments();
            PaintProfileSegments();
            string active = ActiveProfile;
            PaintTarget(active);
            string why = autoSt.Fresh ? WhyText(autoSt.ProfileWhy) : ctl.Pin != null && profSet.Find(ctl.Pin) != null ? "pinned" : profSet.AutoOn ? "auto: no rule matches, the default runs" : "the default (auto switching is off)";
            profNowText.Text = "Running: " + active + (why.Length > 0 ? " (" + why + ")" : "");
            var a = autoSt;
            bool ceil = a.Fresh && a.CeilingOn;
            profCeilRow.Visibility = ceil ? Visibility.Visible : Visibility.Collapsed;
            // held by a GPU that is not read any more: it does not cool down by itself, so the line says what ends it
            bool gpuGone = ceil && a.CeilingWhy.StartsWith("no GPU temp", StringComparison.Ordinal);
            profCeilText.Text = ceil ? "Hard ceiling: " + a.CeilingWhy + ". Every fan runs at full speed until " + (gpuGone ? "then. If the GPU temp does not come back, turn fan control off and on to end this." : "it cools down.") : "";
            string lost = a.Fresh ? a.LostTemps : "";
            profLostRow.Visibility = lost.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
            profLostText.Text = lost.Length > 0 ? lost + ". Its last temp goes on counting, so the fans may run faster than they need to. If it does not come back, turn fan control off and on to end this." : "";
            profStaleText.Visibility = a.Fresh ? Visibility.Collapsed : Visibility.Visible;
            profStaleText.Text = a.Present ? "The fan task has not reported since " + a.WrittenAt.ToString("HH:mm:ss", CultureInfo.InvariantCulture) + ": a switch applies once it runs." : "The fan task has not reported a profile yet (it writes fan-auto.json once it runs 1.2.0).";
            profBuilding = true;
            learnDash.IsChecked = ctl.Learning;
            profBuilding = false;
            bool cfgOff = !profSet.Learning;
            learnDash.IsEnabled = !cfgOff;
            var lines = a.Fresh ? a.Fans.Select(FanTrimLine).Where(x => x != null).ToList() : new List<string>();
            learnDashText.Text = cfgOff ? "Learning is off in fan-curve.json (\"learning\": false)." : !ctl.Learning ? "Off: the curves run as drawn. What was learned is kept for when it is on again." : lines.Count == 0 ? "Watching: a trim needs a few minutes of steady load first." : string.Join("\n", lines);
            RefreshProfileSettings();
            UpdateTrayProfile();
        }

        // ---- Settings panel: Profiles section ----
        readonly ComboBox swDefault = new ComboBox { MinWidth = 120, MaxWidth = Tokens.BoxMax }, swAutoProf = new ComboBox { MinWidth = 120, MaxWidth = Tokens.BoxMax };
        readonly CheckBox swAuto = new CheckBox();
        readonly TextBox swProcs = new TextBox { TextWrapping = TextWrapping.Wrap, AcceptsReturn = false, MinHeight = Tokens.TargetMin, MaxWidth = Tokens.BoxMax, MinWidth = 120 };
        NumberBox swGpu, swHold;
        readonly Button swSave = new Button(), edSave = new Button(), edAdd = new Button(), edDelete = new Button(), learnResetBtn = new Button(), unpinBtn = new Button();
        readonly TextBlock swStatus = Small(), edStatus = Small(), pinStatus = Small(), learnLines = Small(), hotkeyText = Small(), edDelWhy = Small();
        readonly ComboBox edPick = new ComboBox { MinWidth = 120, MaxWidth = Tokens.BoxMax };
        readonly TextBox edName = new TextBox { MinHeight = Tokens.TargetMin, Width = 160 };
        readonly StackPanel edForm = new StackPanel(), pinRows = new StackPanel();
        readonly CheckBox learnSet = new CheckBox();
        JsonObject edWork = new JsonObject();
        NumberBox edTargetBox;
        static string EditorSig(Profiles.Set s) => string.Join("|", s.List.Select(e => e.Name + (e.Overridden ? "*" : "")));
        string edPickSig = "", pinSig = "", edCur = "Balanced";
        bool swLoaded;
        StackPanel profilesSection;

        static Button PlainButton(Button b, string glyph, string text)
        {
            SetIconContent(b, glyph, text);
            b.Padding = Tokens.PadButton; b.HorizontalAlignment = HorizontalAlignment.Left; b.Margin = new Thickness(0, Tokens.S2, Tokens.S2, 0);
            return b;
        }
        NumberBox PBox(string key, string label, double min, double max, double step, string unit, double v, Action<double> set)
        {
            var nb = new NumberBox(new Field("$.profiles." + key, label, min, max, step, unit), false)
            {
                Minimum = Math.Min(min, v), Maximum = Math.Max(max, v), TickFrequency = step, IsSnapToTickEnabled = true, SmallChange = step, LargeChange = step * 5,
                VerticalAlignment = VerticalAlignment.Center, MaxWidth = Tokens.BoxMax, HorizontalAlignment = HorizontalAlignment.Left,
            };
            nb.Value = v;
            AutomationProperties.SetName(nb, NumberBox.WithUnit(label, unit));
            nb.ValueChanged += (o, e) => { if (profBuilding) return; set(nb.Value); };
            return nb;
        }

        StackPanel BuildProfilesEditor()
        {
            var sp = new StackPanel();
            // switching: the default profile, the auto rule (games and GPU load), how long a switch holds
            var sw = new StackPanel();
            AutomationProperties.SetName(swDefault, "Default profile"); AutomationProperties.SetName(swAutoProf, "Auto profile");
            swAuto.Content = new TextBlock { Text = "Switch automatically", TextWrapping = TextWrapping.Wrap };
            AutomationProperties.SetName(swAuto, "Switch profiles automatically");
            AutomationProperties.SetName(swProcs, "Game processes");
            ToolTipService.SetToolTip(swProcs, "Process names, comma separated, without .exe; * matches any ending (PathOfExile* covers PathOfExile_x64). Seen running = the auto profile.");
            swGpu = PBox("gpuLoadPct", "GPU load", 0, 100, 5, "%", Profiles.DefaultGpuLoadPct, v => { });
            swHold = PBox("holdSec", "Hold", 0, 600, 10, "s", Profiles.DefaultHoldSec, v => { });
            sw.Children.Add(FormRow("Default", swDefault, "Runs when no rule matches and nothing is pinned."));
            sw.Children.Add(FormRow("Auto", swAuto));
            sw.Children.Add(FormRow("Auto profile", swAutoProf));
            sw.Children.Add(FormRow("Games", swProcs, "Comma separated, no .exe; * matches any ending."));
            swProcs.HorizontalAlignment = HorizontalAlignment.Stretch;   // FormRow left-aligns; the box fills the control column up to box.max
            sw.Children.Add(FormRow("GPU load (%)", swGpu, "At or over this for 20 s also switches (0 = off)."));
            sw.Children.Add(FormRow("Hold (s)", swHold, "How long the auto profile stays after the game or load ends."));
            PlainButton(swSave, GlyphSave, "Save switching");
            swSave.Click += (s, e) => SaveSwitching();
            hotkeyText.TextWrapping = TextWrapping.Wrap;
            sw.Children.Add(swSave); sw.Children.Add(swStatus); sw.Children.Add(hotkeyText);
            sp.Children.Add(Card("Switching", sw));

            // the editor: one profile's targets, learning bounds and per-role changes to each fan's own curve
            var ed = new StackPanel();
            AutomationProperties.SetName(edPick, "Profile to edit");
            edPick.SelectionChanged += (s, e) => { if (profBuilding || edPick.SelectedItem == null) return; edCur = (string)edPick.SelectedItem; LoadEditor(); };
            ed.Children.Add(FormRow("Profile", edPick));
            ed.Children.Add(edForm);
            PlainButton(edSave, GlyphSave, "Save profile"); edSave.Click += (s, e) => SaveEditor();
            PlainButton(edDelete, Tokens.GlyphTrash, "Delete"); edDelete.Click += (s, e) => DeleteEditor();
            var edBtns = new WrapPanel(); edBtns.Children.Add(edSave); edBtns.Children.Add(edDelete);
            ed.Children.Add(edBtns); ed.Children.Add(edDelWhy); ed.Children.Add(edStatus);
            AutomationProperties.SetName(edName, "New profile name");
            PlainButton(edAdd, GlyphAdd, "Add profile"); edAdd.Click += (s, e) => AddProfile();
            var addRow = new WrapPanel { Margin = new Thickness(0, Tokens.S3, 0, 0) };
            edName.Margin = new Thickness(0, Tokens.S2, Tokens.S2, 0); edName.VerticalContentAlignment = VerticalAlignment.Center;
            addRow.Children.Add(edName); addRow.Children.Add(edAdd);
            ed.Children.Add(Labelled("New profile (copies the one above)", edName, addRow));
            sp.Children.Add(Card("Edit profile", ed));

            // total control: hold a fan at a speed, whatever the profile says (the hard ceiling still wins)
            var pins = new StackPanel();
            var pinIntro = Small(); pinIntro.Margin = new Thickness(0, 0, 0, Tokens.S2);
            pinIntro.Text = "Hold a fan at a speed you pick, over the profile and learning, until you let it go; never under 20% or the fan's own min. The hard ceiling still runs it at full speed.";
            PlainButton(unpinBtn, Tokens.GlyphBack, "Let every fan go");
            unpinBtn.Click += (s, e) => { var c = ControlState.Read(cfgPath); c.Pins.Clear(); c.PinRpm = null; var err = c.Write(cfgPath); pinStatus.Text = err ?? "Every fan is back on its curve."; pinSig = ""; RefreshProfiles(); };
            pins.Children.Add(pinIntro); pins.Children.Add(pinRows); pins.Children.Add(unpinBtn); pins.Children.Add(pinStatus);
            sp.Children.Add(Card("Hold a fan", pins));

            // learning: on or off, forget it, what it does per fan now
            var le = new StackPanel();
            learnSet.Content = new TextBlock { Text = "Adjust on the fly (learn from the thermal log)", TextWrapping = TextWrapping.Wrap };
            AutomationProperties.SetName(learnSet, "Adjust on the fly: learn from the thermal log");
            learnSet.Checked += (s, e) => SetLearning(true); learnSet.Unchecked += (s, e) => SetLearning(false);
            var leHow = Small(); leHow.Margin = new Thickness(0, Tokens.S2, 0, 0);
            leHow.Text = "The fan task logs temp, fan speed, CPU power and GPU load (thermal-log.csv beside fan-curve.json). From the same readings each fan learns how many degrees 10% more speed buys at this load, and trims its speed a few percent: up when the temp stays over the profile's target, down when it stays well under, never past the profile's limits. Fast rises drop any trim at once.";
            PlainButton(learnResetBtn, GlyphUndo, "Forget what it learned");
            learnResetBtn.Click += (s, e) => { var c = ControlState.Read(cfgPath); c.ResetLearnAt = ControlState.NewResetStamp(); var err = c.Write(cfgPath); learnLines.Text = err ?? "Reset sent: the fan task forgets every trim within one poll."; };
            learnLines.TextWrapping = TextWrapping.Wrap;
            le.Children.Add(learnSet); le.Children.Add(leHow); le.Children.Add(learnLines); le.Children.Add(learnResetBtn);
            sp.Children.Add(Card("Learning", le));
            profilesSection = sp;
            return sp;
        }

        void RefreshProfileSettings()
        {
            if (profilesSection == null) return;
            string sig = EditorSig(profSet);
            if (sig != edPickSig)
            {
                edPickSig = sig;
                profBuilding = true;
                foreach (var cb in new[] { swDefault, edPick }) { cb.Items.Clear(); foreach (var e in profSet.List) cb.Items.Add(e.Name); }
                swAutoProf.Items.Clear(); foreach (var e in profSet.List) swAutoProf.Items.Add(e.Name);
                edCur = profSet.Find(edCur) ?? profSet.Default;
                edPick.SelectedItem = edCur;
                profBuilding = false;
                swLoaded = false;
                LoadEditor();
            }
            if (!swLoaded) LoadSwitching();
            BuildPinRows();
            profBuilding = true;
            learnSet.IsChecked = ctl.Learning; learnSet.IsEnabled = profSet.Learning;
            profBuilding = false;
            var lines = autoSt.Fresh ? autoSt.Fans.Select(FanTrimLine).Where(x => x != null).ToList() : new List<string>();
            if (!learnLines.Text.StartsWith("Reset sent", StringComparison.Ordinal) || lines.Count > 0)
                learnLines.Text = !profSet.Learning ? "Off in fan-curve.json (\"learning\": false): set it true to use the switch." : lines.Count > 0 ? string.Join("\n", lines) : autoSt.Fresh ? "No trim yet: each fan needs a few minutes of steady load first." : "The fan task has not reported yet.";
        }

        void LoadSwitching()
        {
            swLoaded = true;
            profBuilding = true;
            swDefault.SelectedItem = profSet.Default;
            swAuto.IsChecked = profSet.AutoOn;
            swAutoProf.SelectedItem = profSet.Find(profSet.AutoProfile) ?? "Game";
            swProcs.Text = string.Join(", ", profSet.Processes);
            swGpu.Value = Math.Max(0, Math.Min(100, profSet.GpuLoadPct));
            swHold.Value = Math.Max(0, Math.Min(600, profSet.HoldSec));
            profBuilding = false;
        }

        void SaveSwitching()
        {
            var procs = swProcs.Text.Split(new[] { ',', ';', '\n' }, StringSplitOptions.RemoveEmptyEntries).Select(x => x.Trim()).Where(x => x.Length > 0)
                .Select(x => x.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) ? x.Substring(0, x.Length - 4) : x).Distinct(StringComparer.OrdinalIgnoreCase).ToList();
            var err = Profiles.SaveSwitching(cfgPath, (string)swDefault.SelectedItem ?? "Balanced", swAuto.IsChecked == true, (string)swAutoProf.SelectedItem ?? "Game", procs, swGpu.Value, swHold.Value);
            swStatus.Text = err == null ? "Saved: the fan task uses it within one poll, no restart." : "Not saved: " + err;
            if (err == null) { swLoaded = false; RefreshProfiles(); }
        }

        // the edited profile's value at role.key (role null = top level)
        double EdGet(string role, string key, double def)
        {
            var o = role == null ? edWork : edWork[role] as JsonObject;
            return o != null && AutoState.D(o[key]) is double v ? v : def;
        }
        void EdSet(string role, string key, double v, double unset)
        {
            JsonObject o = edWork;
            if (role != null) { o = edWork[role] as JsonObject; if (o == null) { if (v == unset) return; edWork[role] = o = new JsonObject(); } }
            if (v == unset && role != null) o.Remove(key); else o[key] = v;
            if (role != null && o.Count == 0) edWork.Remove(role);
            edStatus.Text = "Not saved yet.";
        }

        void LoadEditor()
        {
            edForm.Children.Clear(); edTargetBox = null;
            var e = profSet.Get(edCur);
            edWork = e?.Body != null ? (JsonObject)e.Body.DeepClone() : new JsonObject();
            profBuilding = true;
            try
            {
                void Row(string role, string key, string label, double min, double max, double step, string unit, double def, double unset, string reason = null)
                {
                    var nb = PBox((role == null ? "" : role + ".") + key, label, min, max, step, unit, EdGet(role, key, def), v => EdSet(role, key, v, unset));
                    if (key == "cpuTargetC") edTargetBox = nb;
                    edForm.Children.Add(FormRow(NumberBox.WithUnit(label, unit), nb, reason));
                }
                Row(null, "cpuTargetC", "CPU target", 40, 95, 1, "\u00B0C", 75, double.NaN, "Learning holds the CPU under this; the curve still sets the base speed.");
                Row(null, "gpuTargetC", "GPU target", 40, 95, 1, "\u00B0C", 78, double.NaN);
                if (!fansOff) Row(null, "boardTargetC", "Board target", 30, 90, 1, "\u00B0C", 55, double.NaN);
                Row(null, "learnUpPct", "Learn up to", 0, 50, 1, "%", 10, double.NaN, "The most learning may add to a fan's speed.");
                Row(null, "learnDownPct", "Learn down to", 0, 50, 1, "%", 10, double.NaN, "The most learning may take off (quieter).");
                if (!fansOff)
                {
                    foreach (var (role, word) in new[] { ("radiator", "Radiator"), ("case", "Case fans") })
                    {
                        Row(role, "shiftC", word + " shift", -20, 20, 1, "\u00B0C", 0, 0, role == "radiator" ? "Plus = the curve starts later (quieter); minus = earlier (cooler)." : null);
                        Row(role, "offsetPct", word + " offset", -50, 50, 1, "%", 0, 0);
                        Row(role, "minPct", word + " min", 0, 100, 1, "%", 0, 0, role == "radiator" ? "0 = the fan's own min; 100 max = the fan's own max." : null);
                        Row(role, "maxPct", word + " max", 0, 100, 1, "%", 100, 100);
                    }
                    var pumpOn = new CheckBox { Content = new TextBlock { Text = "Set the pump speed", TextWrapping = TextWrapping.Wrap }, IsChecked = AutoState.D((edWork["pump"] as JsonObject)?["fixedPct"]) != null };
                    AutomationProperties.SetName(pumpOn, "Set the pump speed in this profile");
                    var pumpBox = PBox("pump.fixedPct", "Pump", 60, 100, 5, "%", EdGet("pump", "fixedPct", 100), v => { edWork["pump"] = new JsonObject { ["fixedPct"] = v }; edStatus.Text = "Not saved yet."; });
                    pumpBox.IsEnabled = pumpOn.IsChecked == true;
                    pumpOn.Checked += (s, a) => { if (profBuilding) return; edWork["pump"] = new JsonObject { ["fixedPct"] = pumpBox.Value }; pumpBox.IsEnabled = true; edStatus.Text = "Not saved yet."; };
                    pumpOn.Unchecked += (s, a) => { if (profBuilding) return; edWork.Remove("pump"); pumpBox.IsEnabled = false; edStatus.Text = "Not saved yet."; };
                    edForm.Children.Add(FormRow("Pump", pumpOn, "Only a pump held at a fixed speed in Settings, Fans. It only raises that speed: the pump runs at the higher of the two."));
                    edForm.Children.Add(FormRow("Pump (%)", pumpBox));
                }
                else
                {
                    Row("laptop", "shiftC", "Fan shift", -20, 20, 1, "\u00B0C", 0, 0, "Plus = the curve starts later (quieter); minus = earlier (cooler).");
                    Row("laptop", "offsetRpm", "Fan offset", -3000, 3000, 100, "rpm", 0, 0);
                    Row("laptop", "minRpm", "Fan min", 0, 10000, 100, "rpm", 0, 0, "0 = the curve's own min and max.");
                    Row("laptop", "maxRpm", "Fan max", 0, 10000, 100, "rpm", 0, 0);
                }
            }
            finally { profBuilding = false; }
            // a change on the dashboard that is not in the file yet
            if (tgtPend != null) SyncEditorTarget(tgtPend.Value.Name, tgtPend.Value.V, null);
            PaintEditorButtons();
            edStatus.Text = "";
        }

        void PaintEditorButtons()
        {
            var e = profSet.Get(edCur);
            bool bi = e != null && e.BuiltIn;
            SetIconContent(edDelete, Tokens.GlyphTrash, bi ? "Reset to built-in" : "Delete");
            edDelete.IsEnabled = e != null && (!bi || e.Overridden);
            edDelWhy.Text = bi && !e.Overridden ? "Built in, no edits to reset." : "";
            edDelWhy.Visibility = edDelWhy.Text.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
        }

        // the editor just wrote (or reset) this whole profile, the dashboard's number in it: nothing waits for it any more
        void DropTarget(string name) { if (tgtPend != null && string.Equals(tgtPend.Value.Name, name, StringComparison.OrdinalIgnoreCase)) { tgtPend = null; tgtTimer.Stop(); } }

        void SaveEditor()
        {
            var errs = Profiles.Errors(edWork);
            if (errs.Count > 0) { edStatus.Text = string.Join("\n", errs); return; }
            var err = Profiles.SaveProfile(cfgPath, edCur, edWork);
            edStatus.Text = err == null ? "Saved " + edCur + ": the fan task uses it within one poll, no restart." : "Not saved: " + err;
            if (err == null) { DropTarget(edCur); edPickSig = ""; RefreshProfiles(); edStatus.Text = "Saved " + edCur + ": the fan task uses it within one poll, no restart."; }
        }

        void DeleteEditor()
        {
            var e = profSet.Get(edCur);
            if (e == null) return;
            var err = Profiles.RemoveProfile(cfgPath, e.Name);
            if (err != null) { edStatus.Text = "Not removed: " + err; return; }
            DropTarget(e.Name);
            if (!e.BuiltIn && string.Equals(ctl.Pin, e.Name, StringComparison.OrdinalIgnoreCase)) { var c = ControlState.Read(cfgPath); c.Pin = null; c.Write(cfgPath); }
            string msg = e.BuiltIn ? e.Name + " is back to its built-in values." : "Deleted " + e.Name + ".";
            if (!e.BuiltIn) edCur = "Balanced";
            edPickSig = ""; RefreshProfiles(); edStatus.Text = msg;
        }

        void AddProfile()
        {
            var name = edName.Text.Trim();
            var errs = Profiles.NameErrors(name, profSet, true);
            if (errs.Count > 0) { edStatus.Text = string.Join("\n", errs); return; }
            var err = Profiles.SaveProfile(cfgPath, name, edWork);
            if (err != null) { edStatus.Text = "Not added: " + err; return; }
            edCur = name; edName.Text = "";
            edPickSig = ""; RefreshProfiles(); edStatus.Text = "Added " + name + " (a copy of the values above).";
        }

        string PinSig(List<string> fans) => string.Join("|", fans) + "#" + string.Join(",", ctl.Pins.Select(kv => kv.Key + "=" + kv.Value)) + "#" + ctl.PinRpm;
        void BuildPinRows()
        {
            var fans = fansOff ? new List<string> { "" } : (fanStatus?.Headers ?? new List<HeaderRow>()).Where(h => h.Role == "radiator" || h.Role == "case").Select(h => h.Name).ToList();
            string sig = PinSig(fans);
            if (sig == pinSig) return;
            pinSig = sig;
            pinRows.Children.Clear();
            if (!fansOff && fans.Count == 0) { var t = Small(); t.Text = "No driven fan header yet: the fan task lists them once it runs per-header control."; pinRows.Children.Add(t); unpinBtn.Visibility = Visibility.Collapsed; return; }
            unpinBtn.Visibility = Visibility.Visible;
            profBuilding = true;
            try
            {
                foreach (var f in fans)
                {
                    bool lap = f.Length == 0;
                    int? cur = lap ? ctl.PinRpm : ctl.Pins.TryGetValue(f, out var p) ? p : (int?)null;
                    var nb = lap ? PBox("pinRpm", "Fan", 500, 10000, 100, "rpm", cur ?? 3500, v => { }) : PBox("pins", f, 20, 100, 5, "%", cur ?? 60, v => { });
                    var on = new CheckBox { Content = new TextBlock { Text = "Hold at a speed", TextWrapping = TextWrapping.Wrap }, IsChecked = cur != null };
                    AutomationProperties.SetName(on, lap ? "Hold the laptop fan at a speed" : "Hold " + f + " at a speed");
                    nb.IsEnabled = cur != null;
                    void Write(bool hold)
                    {
                        if (profBuilding) return;
                        var c = ControlState.Read(cfgPath);
                        if (lap) c.PinRpm = hold ? (int)Math.Round(nb.Value) : (int?)null;
                        else if (hold) c.Pins[f] = (int)Math.Round(nb.Value); else c.Pins.Remove(f);
                        var err = c.Write(cfgPath);
                        nb.IsEnabled = hold;
                        pinStatus.Text = err ?? (hold ? (lap ? "Fan held at " + Shown.Whole(nb.Value) + " rpm." : f + " held at " + Shown.Whole(nb.Value) + "%.") : (lap ? "The fan" : f) + " is back on its curve.");
                        ctl = c; pinSig = PinSig(fans);
                    }
                    on.Checked += (s, a) => Write(true); on.Unchecked += (s, a) => Write(false);
                    nb.ValueChanged += (s, a) => { if (on.IsChecked == true) Write(true); };
                    pinRows.Children.Add(FormRow(lap ? "Laptop fan" : f, on));
                    pinRows.Children.Add(FormRow(lap ? "Speed (rpm)" : "Speed (%)", nb));
                }
            }
            finally { profBuilding = false; }
        }

        // ---- tray: the Profile menu (Auto, each profile, checked = pinned) and Learning ----
        WF.ToolStripMenuItem trayProfile, trayLearn;
        void BuildTrayProfile(WF.ContextMenuStrip menu)
        {
            trayProfile = new WF.ToolStripMenuItem("Profile");
            trayLearn = new WF.ToolStripMenuItem("Adjust on the fly", null, (s, e) => SetLearning(!ctl.Learning));
            menu.Opening += (s, e) => { RefreshProfiles(); FillTrayProfile(); };
            int at = Math.Max(0, menu.Items.Count - 2);   // before the separator and Exit
            menu.Items.Insert(at, trayLearn); menu.Items.Insert(at, trayProfile);
            FillTrayProfile();
        }
        void FillTrayProfile()
        {
            if (trayProfile == null) return;
            string pinned = profSet.Find(ctl.Pin);
            trayProfile.Text = "Profile: " + ActiveProfile + (pinned == null ? " (auto)" : "");
            trayLearn.Checked = ctl.Learning && profSet.Learning; trayLearn.Enabled = profSet.Learning;
            // the items are made again only when they differ (this runs every 3 s), and the old ones are let go
            string sig = string.Join("|", profSet.List.Select(p => p.Name)) + "#" + pinned;
            if (sig == traySig) return;
            traySig = sig;
            var old = trayProfile.DropDownItems.Cast<WF.ToolStripItem>().ToList();
            trayProfile.DropDownItems.Clear();
            if (old.Count > 0) Dispatcher.BeginInvoke(System.Windows.Threading.DispatcherPriority.Background, new Action(() => { foreach (var i in old) i.Dispose(); }));
            var auto = new WF.ToolStripMenuItem("Auto", null, (s, e) => PickProfile(null)) { Checked = pinned == null };
            trayProfile.DropDownItems.Add(auto);
            trayProfile.DropDownItems.Add(new WF.ToolStripSeparator());
            foreach (var p in profSet.List)
            {
                string n = p.Name;
                trayProfile.DropDownItems.Add(new WF.ToolStripMenuItem(n, null, (s, e) => PickProfile(n)) { Checked = string.Equals(n, pinned, StringComparison.OrdinalIgnoreCase) });
            }
        }
        string traySig;
        void UpdateTrayProfile()
        {
            if (tray == null) return;
            UpdateTray();
            if (trayProfile != null && !(tray.ContextMenuStrip?.Visible ?? false)) FillTrayProfile();
        }
        string TrayProfileWord() => profileCard == null ? "" : ", " + ActiveProfile + (autoSt.Fresh && autoSt.CeilingOn ? ", ceiling" : "");

        // ---- Ctrl+Alt+F: the next profile, pinned (a balloon says which); a key taken by another app is said in Settings ----
        const int HotkeyId = 0xAFC1, WmHotkey = 0x0312;
        System.Windows.Interop.HwndSource hotSrc;
        [System.Runtime.InteropServices.DllImport("user32.dll", SetLastError = true)] static extern bool RegisterHotKey(IntPtr hWnd, int id, uint mods, uint vk);
        [System.Runtime.InteropServices.DllImport("user32.dll")] static extern bool UnregisterHotKey(IntPtr hWnd, int id);
        void RegisterProfileHotkey()
        {
            try
            {
                var h = new System.Windows.Interop.WindowInteropHelper(this).EnsureHandle();
                hotSrc = System.Windows.Interop.HwndSource.FromHwnd(h);
                hotSrc?.AddHook(HotkeyHook);
                // MOD_ALT 1 | MOD_CONTROL 2 | MOD_NOREPEAT 0x4000, 'F'
                bool ok = RegisterHotKey(h, HotkeyId, 0x1 | 0x2 | 0x4000, 0x46);
                hotkeyText.Text = ok ? "Ctrl+Alt+F switches to the next profile (and pins it); the tray menu has Auto." : "Ctrl+Alt+F is taken by another app: switch from the tray menu or the dashboard.";
            }
            catch (Exception ex) { hotkeyText.Text = "No hotkey: " + ex.Message; }
        }
        IntPtr HotkeyHook(IntPtr hwnd, int msg, IntPtr wp, IntPtr lp, ref bool handled)
        {
            if (msg == WmHotkey && wp.ToInt32() == HotkeyId)
            {
                handled = true;
                RefreshProfiles();
                string next = Profiles.Next(profSet, ActiveProfile);
                PickProfile(next);
                tray?.ShowBalloonTip(Tokens.BalloonMs, "Fan profile: " + next, "Pinned. Ctrl+Alt+F for the next one; Auto is in the tray menu.", WF.ToolTipIcon.None);
            }
            return IntPtr.Zero;
        }
        void UnregisterProfileHotkey()
        {
            try { if (hotSrc != null) { UnregisterHotKey(hotSrc.Handle, HotkeyId); hotSrc.RemoveHook(HotkeyHook); hotSrc = null; } } catch { }
        }
    }
}
