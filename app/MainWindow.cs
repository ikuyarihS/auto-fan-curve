using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.IO;
using System.Linq;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Threading;
using System.Windows.Input;
using System.Windows.Media.Animation;
using System.Globalization;
using Microsoft.Win32;
using SH = System.Windows.Shapes;
using SD = System.Drawing;
using WF = System.Windows.Forms;

namespace FanCurveApp
{
    // Window built in code (no XAML). Closing hides to the tray; Exit is in the tray menu.
    public sealed class MainWindow : Window
    {
        static readonly Brush ErrorBrush = new SolidColorBrush(Color.FromRgb(0xD1, 0x34, 0x38));
        readonly string cfgPath;
        readonly bool headless;
        Dictionary<string, double> loaded = new Dictionary<string, double>();
        readonly Dictionary<string, Slider> sliders = new Dictionary<string, Slider>();
        readonly StackPanel curvePanel = new StackPanel(), settingsPanel = new StackPanel();
        readonly TextBlock stateText = new TextBlock(), cpuText = Big(), gpuText = Big(), rpmText = Big(),
            metaText = Small(), lastText = Small(), errorText = new TextBlock(), saveText = Small(), pathText = Small();
        readonly TextBox watchBox = new TextBox();
        readonly Button toggleBtn = new Button(), saveBtn = new Button(), revertBtn = new Button();
        // Save/Revert bar: shown only while there is an unsaved change or an error to show, collapsed otherwise
        Border footer;
        string actionError;   // last task restart/toggle error: keeps the bar open until the next edit
        // curve editing, presets and the CPU source toggles
        readonly TextBlock sourceText = new TextBlock { FontSize = 14, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 8, 0, 0) }, presetText = Small();
        readonly ComboBox cpuSourceBox = new ComboBox(), presetBox = new ComboBox();
        readonly CheckBox hwinfoBox = new CheckBox();
        readonly TextBox presetName = new TextBox();
        readonly Button addPointBtn = new Button(), loadPresetBtn = new Button(), savePresetBtn = new Button();
        // reactive switches and numbers (keys as fan-curve.ps1 reads them), the location (auto/manual) and the room temp hero
        readonly Dictionary<string, CheckBox> reSwitch = new Dictionary<string, CheckBox>();
        readonly Dictionary<string, TextBox> reNum = new Dictionary<string, TextBox>();
        readonly ComboBox locModeBox = new ComboBox(), cityResults = new ComboBox();
        readonly TextBox citySearch = new TextBox(), latBox = new TextBox(), lonBox = new TextBox();
        readonly Button detectBtn = new Button(), citySearchBtn = new Button(), cityUseBtn = new Button();
        readonly TextBlock locNameText = new TextBlock { FontSize = 14, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 8, 0, 2) };

        readonly TextBlock roomText = new TextBlock { Text = "-" }, humText = new TextBlock { Text = "-" };
        readonly TextBlock ambText = new TextBlock { FontSize = 12, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 0, 0, 8) };
        ReactiveSettings loadedReactive = new ReactiveSettings();
        Place uiManual = ReactiveStore.Unset(), uiAuto;
        // the hero stat cards (name, card, label, value) for --render's bounds file; the fan backend, PawnIO and first-run lines
        readonly List<(string Name, Border Card, TextBlock Label, TextBlock Value, TextBlock Icon)> statCards = new List<(string, Border, TextBlock, TextBlock, TextBlock)>();
        // the stat card glyphs (Segoe Fluent Icons on Windows 11, Segoe MDL2 Assets on Windows 10: same code points)
        const string GlyphCpu = "", GlyphGpu = "", GlyphFan = "", GlyphOutdoor = "", GlyphHumidity = "";
        static readonly FontFamily IconFont = new FontFamily("Segoe Fluent Icons, Segoe MDL2 Assets");
        // main button and section header glyphs (same font, same code points on Windows 10 and 11); --render checks each one
        // is in the icon font and draws ink (WriteRenderUi)
        const string GlyphPower = "", GlyphAdd = "", GlyphOpen = "", GlyphSave = "", GlyphPin = "",
            GlyphSync = "", GlyphDownload = "", GlyphUndo = "";
        static string SectionGlyph(string title)
        {
            switch (title)
            {
                case "Now": return "";
                case "Curve": return "";
                case "Settings": return "";
                case "Presets": return "";
                default: return "";
            }
        }
        // every icon placed next to a button or header text (kind, icon), for --render's icon check
        static readonly List<(string Kind, TextBlock Icon)> IconRegistry = new List<(string, TextBlock)>();
        static StackPanel IconLabel(string glyph, string text, string kind, double fontSize = 0, bool semibold = false)
        {
            var sp = new StackPanel { Orientation = Orientation.Horizontal, Tag = "icon" };
            var ic = new TextBlock { Text = glyph, FontFamily = IconFont, FontSize = fontSize > 0 ? Math.Round(fontSize * 0.85) : 14, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 8, 0) };

            var tx = new TextBlock { Text = text, VerticalAlignment = VerticalAlignment.Center };
            if (fontSize > 0) tx.FontSize = fontSize;
            if (semibold) tx.FontWeight = FontWeights.SemiBold;
            sp.Children.Add(ic); sp.Children.Add(tx);
            IconRegistry.Add((kind, ic));
            return sp;
        }
        // a button's text with its icon; a later text change keeps the icon (no new registry row)
        static void SetIconContent(Button b, string glyph, string text)
        {
            AutomationProperties.SetName(b, text);
            if (b.Content is StackPanel sp && sp.Tag as string == "icon" && sp.Children.Count == 2 && sp.Children[0] is TextBlock gi && sp.Children[1] is TextBlock ti)
            { gi.Text = glyph; ti.Text = text; return; }
            b.Content = IconLabel(glyph, text, "button");
        }
        readonly TextBlock fanCtlText = Small(), driverText = Small(), updateText = Small();
        readonly StackPanel firstRunBox = new StackPanel { Visibility = Visibility.Collapsed, Margin = new Thickness(0, 0, 0, 16) };
        readonly Button updateBtn = new Button();
        Expander settingsEx;
        UpdateService.Release pendingUpdate;
        string locNoteMsg = "";
        bool startDetected;
        // --render --expand: the Settings section drawn open (tests and screenshots only)
        public static bool RenderExpand;
        // the curve chart, the task state dot and the Start with Windows checkbox (HKCU Run key)
        readonly Canvas chart = new Canvas { ClipToBounds = true, Height = 240 };
        // the ACTUAL fan rpm (last log reading) drawn as its own marker next to the curve value at the live temp, and the
        // script's plain why="..." (logged when the fan differs from the curve) as one line under the chart
        int? liveRpm;
        readonly TextBlock whyText = new TextBlock { TextWrapping = TextWrapping.Wrap, FontSize = 13, Margin = new Thickness(0, 6, 0, 0), Visibility = Visibility.Collapsed };
        readonly SH.Ellipse stateDot = new SH.Ellipse { Width = 10, Height = 10 };
        // the state pill around the dot: one friendly word per task state (On, Off, Queued, Not installed, Error, Unknown),
        // never the raw TaskState name, on a tint of the state colour (PillWord)
        readonly Border pill = new Border();
        readonly TextBlock pillText = new TextBlock();
        readonly CheckBox startupBox = new CheckBox();
        readonly TextBlock startupText = Small();
        FrameworkElement page;
        double? liveTemp;
        // --render --live <C>:<rpm>: the chart's live temp and actual rpm come from the argument, not the log (tests only)
        bool liveFixed;
        public static string RenderLive;
        bool startupSync, entered;
        readonly bool liveConfig;
        Dictionary<string, string> loadedTexts = new Dictionary<string, string>();
        static readonly (string Value, string Label)[] CpuChoices =
        {
            ("throttlestop", "ThrottleStop, then HWiNFO, then LHM"),
            ("lhm", "HWiNFO, then LHM (skip ThrottleStop)"),
        };
        WF.NotifyIcon tray;
        WF.ToolStripMenuItem trayOn, trayOff;
        DispatcherTimer timer;
        TaskState task = new TaskState();
        string loadError;
        int stateSeq, tick, errorCount;
        bool stateBusy, actionBusy, exiting, building, hintShown;

        public int FieldCount => sliders.Count;
        public int CurvePoints => ConfigStore.CurveCount(loaded);
        public int ErrorCount => errorCount;
        public bool LoadFailed => loadError != null;
        public LiveView LastView { get; private set; }
        public int PresetCount => presetBox.Items.Count - ReactiveStore.BuiltInPresets.Length;   // presets.json ones

        // liveConfig: cfgPath is the config the RazerFanCurve task runs with; only then does a save restart the task
        public MainWindow(string cfgPath, bool headless, bool liveConfig)
        {
            this.cfgPath = cfgPath; this.headless = headless; this.liveConfig = liveConfig;
            Title = "Fan Curve"; try { using (var ic = MakeIcon()) Icon = System.Windows.Interop.Imaging.CreateBitmapSourceFromHIcon(ic.Handle, System.Windows.Int32Rect.Empty, System.Windows.Media.Imaging.BitmapSizeOptions.FromEmptyOptions()); } catch { } Width = 620; Height = 860; MinWidth = 480; MinHeight = 400;
            FontFamily = new FontFamily("Segoe UI Variable Text, Segoe UI");
            Content = BuildUi();
            LoadConfig();
            RefreshLogs();
            SyncStartup();
            // updates: one check of GitHub Releases at start (never in headless runs: --render, --smoke)
            if (!headless) _ = CheckUpdates(false);
            if (headless) return;
            Loaded += (s, e) => Entrance();
            BuildTray();
            if (Application.Current != null) Application.Current.SessionEnding += (s, e) => ExitApp();
            timer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(3) };
            timer.Tick += (s, e) => { tick++; RefreshLogs(); if (IsVisible || tick % 5 == 0) RefreshState(); };
            timer.Start();
            RefreshState();
        }

        // design: Segoe UI Variable, type scale 12/14/16/20/28/40, spacing on 4/8, colours only from the Fluent theme
        // resources (light and dark follow the Windows app theme), secondary text as an opaque theme brush (AA contrast)
        static TextBlock Big()
        {
            var t = new TextBlock { FontSize = 40, FontWeight = FontWeights.SemiBold, Text = "-" };
            System.Windows.Documents.Typography.SetNumeralAlignment(t, FontNumeralAlignment.Tabular);
            return t;
        }
        static TextBlock Small()
        {
            var t = new TextBlock { FontSize = 14, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 4, 0, 0) };
            t.SetResourceReference(TextBlock.ForegroundProperty, "TextFillColorSecondaryBrush");
            return t;
        }

        // press feedback on every button: a short eased scale (80 ms down, 120 ms back); with client area
        // animation off (reduced motion) there is no movement, the theme's colour states remain
        static MainWindow()
        {
            EventManager.RegisterClassHandler(typeof(Button), UIElement.PreviewMouseLeftButtonDownEvent, new MouseButtonEventHandler((s, e) => Press(s as Button, 0.97, 80)), true);
            EventManager.RegisterClassHandler(typeof(Button), UIElement.PreviewMouseLeftButtonUpEvent, new MouseButtonEventHandler((s, e) => Press(s as Button, 1, 120)), true);
            EventManager.RegisterClassHandler(typeof(Button), UIElement.MouseLeaveEvent, new MouseEventHandler((s, e) => Press(s as Button, 1, 120)), true);
        }

        static void Press(Button b, double to, int ms)
        {
            if (b == null) return;
            var st = b.RenderTransform as ScaleTransform;
            if (!SystemParameters.ClientAreaAnimation)
            {
                if (st != null && !st.IsFrozen) { st.BeginAnimation(ScaleTransform.ScaleXProperty, null); st.BeginAnimation(ScaleTransform.ScaleYProperty, null); st.ScaleX = st.ScaleY = 1; }
                return;
            }
            if (st == null || st.IsFrozen) { st = new ScaleTransform(1, 1); b.RenderTransform = st; b.RenderTransformOrigin = new Point(0.5, 0.5); }
            st.BeginAnimation(ScaleTransform.ScaleXProperty, Spline(to, ms));
            st.BeginAnimation(ScaleTransform.ScaleYProperty, Spline(to, ms));
        }

        // standard easing cubic-bezier(0.2, 0, 0, 1): eased out, never linear; a new input retargets from the current value
        static AnimationTimeline Spline(double to, int ms)
        {
            var a = new DoubleAnimationUsingKeyFrames();
            a.KeyFrames.Add(new SplineDoubleKeyFrame(to, KeyTime.FromTimeSpan(TimeSpan.FromMilliseconds(ms)), new KeySpline(0.2, 0, 0, 1)));
            return a;
        }

        // page entrance on first show: a 250 ms fade with a short rise; reduced motion keeps the fade only
        void Entrance()
        {
            if (entered || page == null) return;
            entered = true;
            page.Opacity = 0;
            page.BeginAnimation(OpacityProperty, Spline(1, 250));
            if (!SystemParameters.ClientAreaAnimation) return;
            var tt = new TranslateTransform(0, 8);
            page.RenderTransform = tt;
            tt.BeginAnimation(TranslateTransform.YProperty, Spline(0, 250));
        }

        static Border Card(string title, UIElement content, string note = null)
        {
            var sp = new StackPanel();
            if (title != null) { var hd = IconLabel(SectionGlyph(title), title, "header", 20, true); hd.Margin = new Thickness(0, 0, 0, note == null ? 12 : 4); sp.Children.Add(hd); }
            if (note != null)
            {
                var n = new TextBlock { Text = note, FontSize = 14, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 0, 0, 12) };
                n.SetResourceReference(TextBlock.ForegroundProperty, "TextFillColorSecondaryBrush");
                sp.Children.Add(n);
            }
            sp.Children.Add(content);
            var b = new Border { Child = sp, CornerRadius = new CornerRadius(8), Padding = new Thickness(16), Margin = new Thickness(0, 0, 0, 16), BorderThickness = new Thickness(1) };
            b.SetResourceReference(Border.BackgroundProperty, "CardBackgroundFillColorDefaultBrush");
            b.SetResourceReference(Border.BorderBrushProperty, "CardStrokeColorDefaultBrush");
            return b;
        }

        // a collapsible card for what is set once and rarely read (settings, logs), so the page is not one long scroll;
        // the Expander header is a button whose open state UI Automation reads (ExpandCollapse pattern)
        Expander Section(string title, UIElement content, string note)
        {
            var sp = new StackPanel();
            if (note != null)
            {
                var n = new TextBlock { Text = note, FontSize = 14, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 0, 0, 12) };
                n.SetResourceReference(TextBlock.ForegroundProperty, "TextFillColorSecondaryBrush");
                sp.Children.Add(n);
            }
            sp.Children.Add(content);
            var ex = new Expander
            {
                Header = IconLabel(SectionGlyph(title), title, "header", 20, true),
                Content = sp, IsExpanded = RenderExpand && title == "Settings", HorizontalAlignment = HorizontalAlignment.Stretch,
                HorizontalContentAlignment = HorizontalAlignment.Stretch, Margin = new Thickness(0, 0, 0, 16)
            };
            AutomationProperties.SetName(ex, title);
            // the panel fades in over 200 ms when opened: opacity only, so it also runs under reduced motion
            ex.Expanded += (s, e) => { if (e.OriginalSource != ex) return; sp.Opacity = 0; sp.BeginAnimation(OpacityProperty, Spline(1, 200)); };
            return ex;
        }

        // a visible label above a control row, tied to the control for screen readers
        static StackPanel Labelled(string text, FrameworkElement target, UIElement row)
        {
            var sp = new StackPanel { Margin = new Thickness(0, 0, 24, 8) };
            var l = new TextBlock { Text = text, FontSize = 14, Margin = new Thickness(0, 0, 0, 4) };
            AutomationProperties.SetLabeledBy(target, l);
            sp.Children.Add(l); sp.Children.Add(row);
            return sp;
        }

        // one stat card: the label above, then the number with a smaller, lighter unit in ONE TextBlock (two runs), so both
        // sit on one baseline; primary cards (CPU, GPU, Fan) 28 px, the room group 20 px (type scale 12/14/16/20/28/40);
        // the value scales down (never up) when a narrow window leaves the card less room, so it never overflows its card
        // the label row: a 16 px glyph, 8 px gap, then the label (trimmed, never past the card)
        Border StatCard(string label, string glyph, TextBlock value, bool primary)
        {
            var l = new TextBlock { Text = label, FontSize = 14, TextTrimming = TextTrimming.CharacterEllipsis, VerticalAlignment = VerticalAlignment.Center };
            l.SetResourceReference(TextBlock.ForegroundProperty, "TextFillColorSecondaryBrush");
            var ic = new TextBlock { Text = glyph, FontFamily = IconFont, FontSize = 16, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 8, 0) };
            ic.SetResourceReference(TextBlock.ForegroundProperty, "TextFillColorSecondaryBrush");

            var head = new Grid();
            head.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            head.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            Grid.SetColumn(l, 1);
            head.Children.Add(ic); head.Children.Add(l);
            value.FontSize = primary ? 28 : 20; value.FontWeight = FontWeights.SemiBold; value.Tag = primary;
            System.Windows.Documents.Typography.SetNumeralAlignment(value, FontNumeralAlignment.Tabular);
            var vb = new Viewbox { Child = value, Stretch = Stretch.Uniform, StretchDirection = StretchDirection.DownOnly, HorizontalAlignment = HorizontalAlignment.Left, Margin = new Thickness(0, 4, 0, 0) };
            var sp = new StackPanel(); sp.Children.Add(head); sp.Children.Add(vb);
            var b = new Border { Child = sp, Padding = new Thickness(12, 8, 12, 12), CornerRadius = new CornerRadius(8) };
            b.SetResourceReference(Border.BackgroundProperty, primary ? "SubtleFillColorSecondaryBrush" : "SubtleFillColorTertiaryBrush");
            AutomationProperties.SetName(b, label);
            statCards.Add((label, b, l, value, ic));
            return b;
        }

        // equal cards: star columns with an 8 px gap column between them, so cards never overlap at any width
        static Grid StatRow(params Border[] cards)
        {
            var g = new Grid();
            for (int i = 0; i < cards.Length; i++)
            {
                if (i > 0) g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(8) });
                g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
                Grid.SetColumn(cards[i], i * 2);
                g.Children.Add(cards[i]);
            }
            return g;
        }

        // a stat value: the number, then the unit at half size (12 px floor) in the secondary text colour; "-" has no unit
        static void SetStat(TextBlock t, string num, string unit)
        {
            t.Inlines.Clear();
            bool none = string.IsNullOrEmpty(num) || num == "-";
            t.Inlines.Add(new System.Windows.Documents.Run(none ? "-" : num));
            if (none || string.IsNullOrEmpty(unit)) return;
            var u = new System.Windows.Documents.Run(" " + unit) { FontSize = Math.Max(12, Math.Round(t.FontSize * 0.5)), FontWeight = FontWeights.Normal };
            u.SetResourceReference(System.Windows.Documents.TextElement.ForegroundProperty, "TextFillColorSecondaryBrush");
            t.Inlines.Add(u);
        }

        // a stat value's shown text (its runs): TextBlock.Text keeps the old value once the runs are set through Inlines
        static string StatText(TextBlock t) => string.Concat(t.Inlines.OfType<System.Windows.Documents.Run>().Select(r => r.Text));

        static void OpenLink(string url)
        {
            try { System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(url) { UseShellExecute = true }); } catch { }
        }

        // the fan backend line of the hero, from the script's last "fan backend: <name> (<why>)" log line
        static string BackendLine(SourceInfo s)
        {
            string why = s.BackendWhy.Length > 0 ? " (" + s.BackendWhy + ")" : "";
            switch (s.Backend)
            {
                case "": return "Fan control: not in the log yet (the script logs its fan backend when it starts)";
                case "razer": return "Fan control: Razer laptop through razer-cli";
                case "lhm": return "Fan control: board fan headers through LibreHardwareMonitor" + why;
                case "none": return "Monitor only: the fan is never changed" + why;
                case "sim": return "Fan control: simulation, nothing is written";
                default: return "Fan control: " + s.Backend + why;
            }
        }

        // --render: the bounds of every stat card, its label and its value (after any scale-down), relative to the page,
        // for the overlap probe; also the room group's caption
        void WriteStatBounds(FrameworkElement root, string path, int width)
        {
            double[] R(FrameworkElement e)
            {
                var r = e.TransformToAncestor(root).TransformBounds(new Rect(0, 0, e.ActualWidth, e.ActualHeight));
                return new[] { Math.Round(r.X, 2), Math.Round(r.Y, 2), Math.Round(r.Width, 2), Math.Round(r.Height, 2) };
            }
            var stats = statCards.Select(s => new Dictionary<string, object>
            {
                ["name"] = s.Name, ["primary"] = s.Value.Tag is bool p && p, ["text"] = StatText(s.Value), ["fontSize"] = s.Value.FontSize,
                ["card"] = R(s.Card), ["label"] = R(s.Label), ["value"] = R(s.Value),
                ["icon"] = R(s.Icon), ["iconFont"] = s.Icon.FontFamily.Source, ["glyph"] = ((int)s.Icon.Text[0]).ToString("X4"),
                ["scale"] = s.Value.ActualWidth > 0 ? Math.Round(R(s.Value)[2] / s.Value.ActualWidth, 3) : 1.0,
            }).ToList();
            var o = new Dictionary<string, object> { ["width"] = width, ["rootWidth"] = Math.Round(root.ActualWidth, 2), ["stats"] = stats, ["caption"] = R(ambText), ["captionText"] = ambText.Text };
            File.WriteAllText(Path.GetFullPath(path), System.Text.Json.JsonSerializer.Serialize(o));
        }

        // updates (GitHub Releases, the RecBox flow): UpdateService reads releases/latest at start and on the button; a newer release shows its version
        // and Update now (download, swap the folder, restart); a build from source opens the release page instead
        async Task CheckUpdates(bool manual)
        {
            updateBtn.IsEnabled = false;
            if (manual) updateText.Text = "Checking GitHub Releases...";
            try
            {
                var r = await UpdateService.CheckAsync();
                if (UpdateService.IsNewer(r))
                {
                    pendingUpdate = r;
                    updateText.Text = $"Version {r.Version} is out (you have {UpdateService.Current}).";
                    SetIconContent(updateBtn, GlyphDownload, UpdateService.InstallDir() != null ? "Update now" : "Open release page");
                }
                else updateText.Text = $"Version {UpdateService.Current}, up to date (checked {DateTime.Now:HH:mm}).";
            }
            catch (Exception e) { updateText.Text = $"Version {UpdateService.Current}. Update check failed: {e.Message}"; }
            finally { updateBtn.IsEnabled = true; }
        }

        async Task UpdateClick()
        {
            if (pendingUpdate == null) { await CheckUpdates(true); return; }
            if (UpdateService.InstallDir() == null) { OpenLink(pendingUpdate.Page); return; }
            updateBtn.IsEnabled = false;
            try
            {
                var err = await UpdateService.DownloadAndSwapAsync(pendingUpdate, new Progress<string>(m => updateText.Text = m));
                if (err != null) { updateText.Text = "Update failed: " + err; updateBtn.IsEnabled = true; return; }
                Application.Current.Shutdown();
            }
            catch (Exception e) { updateText.Text = "Update failed: " + e.Message; updateBtn.IsEnabled = true; }
        }

        // one column, read top to bottom: the live status hero, the curve card (chart, a compact point table, presets
        // folded in a small Expander), then settings and the CPU watch log folded into Expanders (closed by default)
        // around the one-line app row (Start with Windows); the page stays under 1600 px tall at 640 and 960 px wide;
        // Save and Revert sit in a bar under the scrolling page so they stay in reach; the bar shows only while
        // there is an unsaved change, a validation error or a task action error (see Validate), collapsed otherwise
        UIElement BuildUi()
        {
            var root = new StackPanel { Margin = new Thickness(24, 20, 24, 24) };
            root.Children.Add(new TextBlock { Text = "Fan curve", FontSize = 28, FontWeight = FontWeights.SemiBold, Margin = new Thickness(0, 0, 0, 4) });
            var lede = Small(); lede.Text = "The fan script follows the curve below. Edit it, then Save."; lede.Margin = new Thickness(0, 0, 0, 16);
            root.Children.Add(lede);

            // live status, the hero: a state pill (dot plus one word, tinted by state), the task line and its toggle,
            // then CPU, GPU and fan as the largest numbers on the page, and the CPU source
            var head = new Grid { Margin = new Thickness(0, 0, 0, 16) };
            head.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            head.ColumnDefinitions.Add(new ColumnDefinition());
            head.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            stateDot.Margin = new Thickness(0, 0, 8, 0); stateDot.VerticalAlignment = VerticalAlignment.Center;
            stateDot.SetResourceReference(SH.Shape.FillProperty, "ControlStrongFillColorDefaultBrush");
            pillText.Text = "Reading"; pillText.FontSize = 14; pillText.FontWeight = FontWeights.SemiBold; pillText.VerticalAlignment = VerticalAlignment.Center;
            var pillRow = new StackPanel { Orientation = Orientation.Horizontal };
            pillRow.Children.Add(stateDot); pillRow.Children.Add(pillText);
            pill.Child = pillRow; pill.CornerRadius = new CornerRadius(12); pill.Padding = new Thickness(10, 4, 12, 4); pill.BorderThickness = new Thickness(1);
            pill.VerticalAlignment = VerticalAlignment.Center; pill.Margin = new Thickness(0, 0, 12, 0);
            pill.SetResourceReference(Border.BackgroundProperty, "SubtleFillColorSecondaryBrush");
            pill.SetResourceReference(Border.BorderBrushProperty, "ControlStrokeColorDefaultBrush");
            stateText.FontSize = 14; stateText.Text = "Reading task state"; stateText.TextWrapping = TextWrapping.Wrap;
            stateText.VerticalAlignment = VerticalAlignment.Center; stateText.Margin = new Thickness(0, 0, 16, 0);
            Grid.SetColumn(stateText, 1);
            head.Children.Add(pill); head.Children.Add(stateText);
            SetIconContent(toggleBtn, GlyphPower, "Turn on"); toggleBtn.MinWidth = 120; toggleBtn.Padding = new Thickness(16, 8, 16, 8);
            toggleBtn.VerticalAlignment = VerticalAlignment.Center; toggleBtn.IsEnabled = false;
            toggleBtn.Click += async (s, e) => await SetTask(!task.Running);
            Grid.SetColumn(toggleBtn, 2);
            head.Children.Add(toggleBtn);

            // first run (no location yet): one question, the city for the room-temp floor; the fan backend is detected
            var frText = new TextBlock { Text = "First run: the script detects the fan backend and the sensors itself. Pick your city so the outdoor temp can nudge your room-temp estimate, or skip it (the floor then uses your room temp alone).", TextWrapping = TextWrapping.Wrap, FontSize = 14 };
            var frBtn = new Button { Padding = new Thickness(12, 6, 12, 6), HorizontalAlignment = HorizontalAlignment.Left, Margin = new Thickness(0, 8, 0, 0) };
            SetIconContent(frBtn, GlyphPin, "Set location");
            frBtn.Click += (s, e) => { if (settingsEx != null) { settingsEx.IsExpanded = true; settingsEx.BringIntoView(); } citySearch.Focus(); };
            firstRunBox.Children.Add(frText); firstRunBox.Children.Add(frBtn);

            // the stat cards: CPU, GPU and Fan lead (the primary row, larger numbers); room temp and humidity are their own
            // group with the source caption right under it; equal star columns, so nothing overlaps at any window width
            var primary = StatRow(StatCard("CPU", GlyphCpu, cpuText, true), StatCard("GPU", GlyphGpu, gpuText, true), StatCard("Fan", GlyphFan, rpmText, true));
            primary.Margin = new Thickness(0, 0, 0, 12);
            // outdoor temp + humidity at the location, from the script's ambient.json; "-" when unknown or over 2 h old.
            // Labelled outdoor: it is the Open-Meteo value, not the room; the caption names the indoor estimate the floor uses
            var roomM = StatCard("Outdoor temp", GlyphOutdoor, roomText, false);
            ToolTipService.SetToolTip(roomM, "Outdoor temp at the location (Open-Meteo), fetched by the script. It is not the room: the Room-temp floor uses the indoor estimate, your room temp (roomTempC, default 26 °C) nudged at most 1.5 °C by this outdoor value.");
            var humM = StatCard("Outdoor humidity", GlyphHumidity, humText, false);
            ToolTipService.SetToolTip(humM, "Outdoor humidity at the location. Logged and shown only: it does not change the fan.");
            ambText.SetResourceReference(TextBlock.ForegroundProperty, "TextFillColorSecondaryBrush");
            ambText.Margin = new Thickness(0, 4, 0, 0);
            var ambGroup = new StackPanel { Margin = new Thickness(0, 0, 0, 8) };
            ambGroup.Children.Add(StatRow(roomM, humM)); ambGroup.Children.Add(ambText);
            SetStat(cpuText, "-", ""); SetStat(gpuText, "-", ""); SetStat(rpmText, "-", ""); SetStat(roomText, "-", ""); SetStat(humText, "-", "");

            // the fan backend (or monitor-only) and, when LibreHardwareMonitor cannot read the CPU, the PawnIO install step
            // (a link to the official site; the app never installs a driver)
            driverText.Inlines.Add(new System.Windows.Documents.Run("CPU temp needs the PawnIO driver, and it is not installed. Install it from the official site "));
            var pawnLink = new System.Windows.Documents.Hyperlink(new System.Windows.Documents.Run("pawnio.eu")) { NavigateUri = new Uri(PawnIo.InstallUrl) };
            pawnLink.RequestNavigate += (s, e) => OpenLink(PawnIo.InstallUrl);
            driverText.Inlines.Add(pawnLink);
            driverText.Inlines.Add(new System.Windows.Documents.Run(", then turn the fan task off and on. Until then the fan follows the GPU temp only."));
            driverText.SetResourceReference(TextBlock.ForegroundProperty, "TextFillColorPrimaryBrush");
            driverText.Visibility = Visibility.Collapsed;
            fanCtlText.Margin = new Thickness(0, 8, 0, 0);
            var liveBox = new StackPanel();
            liveBox.Children.Add(head); liveBox.Children.Add(firstRunBox); liveBox.Children.Add(primary); liveBox.Children.Add(ambGroup);
            liveBox.Children.Add(fanCtlText); liveBox.Children.Add(sourceText); liveBox.Children.Add(driverText); liveBox.Children.Add(metaText); liveBox.Children.Add(lastText);
            var hero = Card("Now", liveBox, "From fan-curve.log and ambient.json, refreshed every 3 seconds. The script logs when it changes the fan.");
            hero.Padding = new Thickness(20);
            root.Children.Add(hero);

            // the curve editor, the centrepiece: temp against fan speed drawn from the points below, the live temp marked
            chart.Margin = new Thickness(0, 0, 0, 16); chart.Height = 260;
            chart.SizeChanged += (s, e) => DrawChart();
            AutomationProperties.SetName(chart, "Curve chart: fan rpm by temperature");
            var curveBox = new StackPanel();
            curveBox.Children.Add(chart);
            AutomationProperties.SetName(whyText, "Why the fan differs from the curve");
            curveBox.Children.Add(whyText);
            curveBox.Children.Add(curvePanel);
            SetIconContent(addPointBtn, GlyphAdd, "Add point"); addPointBtn.Padding = new Thickness(12, 6, 12, 6); addPointBtn.Margin = new Thickness(0, 8, 0, 0);
            addPointBtn.HorizontalAlignment = HorizontalAlignment.Left;
            addPointBtn.Click += (s, e) => AddPoint();
            curveBox.Children.Add(addPointBtn);
            // presets: each control group has a visible label above it; the name box also shows a placeholder until typed in
            var presetRow = new WrapPanel { Margin = new Thickness(0, 8, 0, 0) };
            presetBox.MinWidth = 160; presetBox.Margin = new Thickness(0, 0, 8, 0); AutomationProperties.SetName(presetBox, "Preset");
            SetIconContent(loadPresetBtn, GlyphOpen, "Load preset"); loadPresetBtn.Padding = new Thickness(12, 6, 12, 6);
            loadPresetBtn.Click += (s, e) => LoadPreset();
            var loadRow = new StackPanel { Orientation = Orientation.Horizontal };
            loadRow.Children.Add(presetBox); loadRow.Children.Add(loadPresetBtn);
            presetRow.Children.Add(Labelled("Preset", presetBox, loadRow));
            presetName.MinWidth = 160; presetName.VerticalContentAlignment = VerticalAlignment.Center;
            AutomationProperties.SetName(presetName, "New preset name");
            var presetHint = new TextBlock { Text = "e.g. Quiet desk", FontSize = 14, IsHitTestVisible = false, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(12, 0, 8, 0) };
            presetHint.SetResourceReference(TextBlock.ForegroundProperty, "TextFillColorSecondaryBrush");
            presetName.TextChanged += (s, e) => presetHint.Visibility = presetName.Text.Length == 0 ? Visibility.Visible : Visibility.Collapsed;
            var nameHost = new Grid { Margin = new Thickness(0, 0, 8, 0) };
            nameHost.Children.Add(presetName); nameHost.Children.Add(presetHint);
            SetIconContent(savePresetBtn, GlyphSave, "Save as preset"); savePresetBtn.Padding = new Thickness(12, 6, 12, 6);
            savePresetBtn.Click += (s, e) => SavePreset();
            var saveRow = new StackPanel { Orientation = Orientation.Horizontal };
            saveRow.Children.Add(nameHost); saveRow.Children.Add(savePresetBtn);
            presetRow.Children.Add(Labelled("New preset name", presetName, saveRow));
            // presets fold into a small Expander (closed by default) so the curve card stays short; the preset status line stays in view
            var presetNote = Small(); presetNote.TextWrapping = TextWrapping.Wrap;
            presetNote.Text = "Presets live in presets.json next to the config: Load puts one in the editor, Save writes it.";
            var presetBody = new StackPanel();
            presetBody.Children.Add(presetNote); presetBody.Children.Add(presetRow);
            var presetsEx = new Expander
            {
                Header = IconLabel(SectionGlyph("Presets"), "Presets", "header", 14, true),
                Content = presetBody, IsExpanded = false, HorizontalAlignment = HorizontalAlignment.Stretch,
                HorizontalContentAlignment = HorizontalAlignment.Stretch, Margin = new Thickness(0, 12, 0, 0)
            };
            curveBox.Children.Add(presetsEx); curveBox.Children.Add(presetText);
            root.Children.Add(Card("Curve", curveBox, "Fan speed by temperature (the hotter of CPU and GPU, averaged). 2 to 16 points; each point needs a higher temp than the one before, the fan never drops as temp rises and stays inside min to max fan."));

            var settingsBox = new StackPanel();
            // CPU temp source: label above a full-width combo with short item labels, so the closed combo shows its whole text at 480 px
            var srcNote = Small(); srcNote.Text = "LHM is LibreHardwareMonitor. HWiNFO is read only when Use HWiNFO is on."; srcNote.Margin = new Thickness(0, 4, 0, 12);
            cpuSourceBox.HorizontalAlignment = HorizontalAlignment.Stretch; AutomationProperties.SetName(cpuSourceBox, "CPU temp source");
            cpuSourceBox.SelectionChanged += (s, e) => { if (!building) Validate(); };
            var srcBlock = Labelled("CPU temp source", cpuSourceBox, cpuSourceBox); srcBlock.Margin = new Thickness(0);
            settingsBox.Children.Add(srcBlock); settingsBox.Children.Add(srcNote);
            // the label wraps, so a 480 px window shows all of it
            const string hwText = "Use HWiNFO (the script starts HWiNFO64 when it runs elevated)";
            hwinfoBox.Content = new TextBlock { Text = hwText, TextWrapping = TextWrapping.Wrap }; hwinfoBox.Margin = new Thickness(0, 0, 0, 12);
            AutomationProperties.SetName(hwinfoBox, hwText);
            hwinfoBox.Checked += (s, e) => { if (!building) Validate(); };
            hwinfoBox.Unchecked += (s, e) => { if (!building) Validate(); };
            settingsBox.Children.Add(hwinfoBox);
            settingsBox.Children.Add(settingsPanel);
            settingsBox.Children.Add(BuildReactiveUi());
            settingsEx = Section("Settings", settingsBox, "The script reads these when it starts.");
            root.Children.Add(settingsEx);

            // app: Start with Windows acts at once (HKCU Run key, no admin), apart from the config values that wait for Save
            startupBox.Content = "Start with Windows"; AutomationProperties.SetName(startupBox, "Start with Windows");
            startupBox.Checked += (s, e) => SetStartup(true);
            startupBox.Unchecked += (s, e) => SetStartup(false);
            // one row: the checkbox, then its state line (wraps at narrow widths); how it works is in the help text and tooltip
            const string appNote = "Takes effect at once, for your Windows account only (no admin). Windows then starts the app in the tray, with no window.";
            startupBox.ToolTip = appNote; AutomationProperties.SetHelpText(startupBox, appNote);
            startupBox.VerticalAlignment = VerticalAlignment.Center; startupBox.Margin = new Thickness(0, 0, 16, 0);
            startupText.TextWrapping = TextWrapping.Wrap; startupText.VerticalAlignment = VerticalAlignment.Center;
            // updates: the installed version, Check for updates / Update now (GitHub Releases of auto-fan-curve)
            SetIconContent(updateBtn, GlyphSync, "Check for updates"); updateBtn.Padding = new Thickness(12, 6, 12, 6); updateBtn.Margin = new Thickness(0, 0, 16, 0);
            updateBtn.Click += async (s, e) => await UpdateClick();
            updateText.Text = "Version " + UpdateService.Current; updateText.VerticalAlignment = VerticalAlignment.Center; updateText.Margin = new Thickness(0);
            var updRow = new DockPanel { Margin = new Thickness(0, 0, 0, 16) };
            DockPanel.SetDock(updateBtn, Dock.Left); updRow.Children.Add(updateBtn); updRow.Children.Add(updateText);
            root.Children.Add(updRow);
            var appRow = new Grid();
            appRow.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            appRow.ColumnDefinitions.Add(new ColumnDefinition());
            Grid.SetColumn(startupText, 1);
            appRow.Children.Add(startupBox); appRow.Children.Add(startupText);
            root.Children.Add(Card(null, appRow));

            watchBox.IsReadOnly = true; watchBox.Height = 150; watchBox.FontFamily = new FontFamily("Cascadia Mono, Consolas");
            watchBox.FontSize = 12; watchBox.TextWrapping = TextWrapping.NoWrap;
            watchBox.HorizontalScrollBarVisibility = ScrollBarVisibility.Auto; watchBox.VerticalScrollBarVisibility = ScrollBarVisibility.Auto;
            root.Children.Add(Section("CPU watch log", watchBox, "Top processes, logged when the CPU is hot or busy."));
            pathText.Text = "Config: " + Path.GetFullPath(cfgPath);
            root.Children.Add(pathText);

            errorText.SetResourceReference(TextBlock.ForegroundProperty, "SystemFillColorCriticalBrush"); errorText.TextWrapping = TextWrapping.Wrap; errorText.Margin = new Thickness(0, 0, 0, 8);
            var buttons = new StackPanel { Orientation = Orientation.Horizontal };
            SetIconContent(saveBtn, GlyphSave, "Save"); saveBtn.MinWidth = 120; saveBtn.Padding = new Thickness(16, 8, 16, 8);
            saveBtn.SetResourceReference(StyleProperty, "AccentButtonStyle");
            saveBtn.Click += async (s, e) => await Save();
            SetIconContent(revertBtn, GlyphUndo, "Revert"); revertBtn.MinWidth = 100; revertBtn.Padding = new Thickness(16, 8, 16, 8); revertBtn.Margin = new Thickness(8, 0, 0, 0);
            revertBtn.Click += (s, e) => { LoadConfig(); saveText.Text = "Reverted to the file on disk."; };
            buttons.Children.Add(saveBtn); buttons.Children.Add(revertBtn);
            var bar = new StackPanel();
            bar.Children.Add(errorText); bar.Children.Add(buttons); bar.Children.Add(saveText);
            footer = new Border { Child = bar, Visibility = Visibility.Collapsed, Padding = new Thickness(24, 12, 24, 12), BorderThickness = new Thickness(0, 1, 0, 0) };
            footer.SetResourceReference(Border.BorderBrushProperty, "CardStrokeColorDefaultBrush");
            footer.SetResourceReference(Border.BackgroundProperty, "CardBackgroundFillColorDefaultBrush");
            DockPanel.SetDock(footer, Dock.Bottom);
            page = root;
            var dock = new DockPanel { LastChildFill = true };
            dock.Children.Add(footer);
            dock.Children.Add(new ScrollViewer { Content = root, VerticalScrollBarVisibility = ScrollBarVisibility.Auto });
            return dock;
        }

        // compact: a cell of the point table (no label column, the column header names it, a narrower value)
        UIElement SliderRow(Field f, double v, bool gapAbove, bool compact = false)
        {
            var g = new Grid { Margin = new Thickness(0, gapAbove ? 12 : 2, 0, 2) };
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(compact ? 0 : 170) });
            g.ColumnDefinitions.Add(new ColumnDefinition());
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(compact ? 72 : 110) });
            var label = new TextBlock { Text = f.Label, VerticalAlignment = VerticalAlignment.Center, Visibility = compact ? Visibility.Collapsed : Visibility.Visible };
            // bounds widen to hold an out-of-range value already in the file, so loading never rewrites it; validation flags it
            var s = new Slider
            {
                Minimum = Math.Min(f.Min, v), Maximum = Math.Max(f.Max, v), TickFrequency = f.Step, IsSnapToTickEnabled = true,
                SmallChange = f.Step, LargeChange = f.Step * 5, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(8, 0, 8, 0),
            };
            s.Value = v;
            AutomationProperties.SetName(s, f.Label);
            var val = new TextBlock { Text = f.Format(v), VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Right, FontWeight = FontWeights.SemiBold };
            s.ValueChanged += (o, e) => { val.Text = f.Format(s.Value); if (!building) Validate(); };
            Grid.SetColumn(s, 1); Grid.SetColumn(val, 2);
            g.Children.Add(label); g.Children.Add(s); g.Children.Add(val);
            if (!compact)
            {
                // under NarrowRow px the label goes above the slider and value, so the slider keeps room for its thumb (480 px)
                g.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
                g.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
                g.SizeChanged += (o, e) =>
                {
                    bool narrow = e.NewSize.Width < NarrowRow;
                    g.ColumnDefinitions[0].Width = new GridLength(narrow ? 0 : 170);
                    Grid.SetColumnSpan(label, narrow ? 3 : 1);
                    Grid.SetRow(s, narrow ? 1 : 0); Grid.SetRow(val, narrow ? 1 : 0);
                };
            }
            sliders[f.Path] = s;
            return g;
        }

        void LoadConfig()
        {
            building = true;
            try
            {
                loadError = null;
                loaded = ConfigStore.Load(cfgPath);
                loadedTexts = ConfigStore.LoadTexts(cfgPath);
                sliders.Clear(); curvePanel.Children.Clear(); settingsPanel.Children.Clear();
                foreach (var f in ConfigStore.Settings.Where(x => loaded.ContainsKey(x.Path)))
                    settingsPanel.Children.Add(SliderRow(f, loaded[f.Path], false));
                BuildCurveRows(ConfigStore.CurveOf(loaded));   // after the settings: its rpm bounds are min/max fan
                LoadToggles();
                LoadReactiveUi();
                RefreshPresets();
            }
            catch (Exception ex) { loaded = new Dictionary<string, double>(); loadError = $"Cannot read {cfgPath}: {ex.Message}"; }
            finally { building = false; }
            Validate();
        }

        static bool IsCurveKey(string k) => k.StartsWith("$.curve.", StringComparison.Ordinal);

        // the editor's values: settings from their sliders, the curve from the point rows (its point count may differ from the file)
        Dictionary<string, double> Current()
        {
            var v = loaded.Where(kv => !IsCurveKey(kv.Key)).ToDictionary(kv => kv.Key, kv => kv.Value);
            foreach (var kv in sliders) v[kv.Key] = kv.Value.Value;
            return v;
        }

        double SliderOr(string key, double fallback) =>
            sliders.TryGetValue(key, out var s) ? s.Value : loaded.TryGetValue(key, out double v) ? v : fallback;

        ConfigEdit Changed()
        {
            var e = new ConfigEdit();
            foreach (var kv in sliders)
                if (!IsCurveKey(kv.Key) && Math.Abs(kv.Value.Value - loaded[kv.Key]) > 1e-9) e.Numbers[kv.Key] = kv.Value.Value;
            var cur = ConfigStore.CurveOf(Current());
            if (!ConfigStore.SameCurve(cur, ConfigStore.CurveOf(loaded))) e.Curve = cur;
            var rx = ReadReactiveUi(null);
            if (!rx.SameAs(loadedReactive)) e.Reactive = rx;
            if (cpuSourceBox.IsEnabled && cpuSourceBox.SelectedItem is ComboBoxItem ci && ci.Tag is string src &&
                loadedTexts.TryGetValue("$.cpuSource", out var was) && !string.Equals(src, was.Trim(), StringComparison.OrdinalIgnoreCase))
                e.Strings["$.cpuSource"] = src;
            if (hwinfoBox.IsEnabled && loadedTexts.TryGetValue("$.hwinfoEnabled", out var hw) && (hwinfoBox.IsChecked == true) != (hw == "true"))
                e.Bools["$.hwinfoEnabled"] = hwinfoBox.IsChecked == true;
            return e;
        }

        // below these widths the point table stacks temp above fan and a settings row puts its label above the slider
        const double NarrowTable = 440, NarrowRow = 440;

        // the point table: one row per curve point (number, temp slider, fan slider, remove), keys $.curve.i.0 / $.curve.i.1
        void BuildCurveRows(List<double[]> pts)
        {
            bool was = building; building = true;
            try
            {
                foreach (var k in sliders.Keys.Where(IsCurveKey).ToList()) sliders.Remove(k);
                curvePanel.Children.Clear();
                var cf = ConfigStore.CurveFields(pts.Count, SliderOr("$.minRpm", ConfigStore.HwMinRpm), SliderOr("$.maxRpm", ConfigStore.HwMaxRpm));
                var table = new Grid();
                table.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(32) });
                table.ColumnDefinitions.Add(new ColumnDefinition());
                var fanCol = new ColumnDefinition();
                table.ColumnDefinitions.Add(fanCol);
                table.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
                string[] heads = { "#", "Temp", "Fan" };
                var hds = new TextBlock[heads.Length];
                var cells = new List<UIElement[]>();
                for (int c = 0; c < heads.Length; c++)
                {
                    var hd = new TextBlock { Text = heads[c], FontSize = 12, Margin = new Thickness(c == 0 ? 0 : 8, 0, 0, 4) };
                    hd.SetResourceReference(TextBlock.ForegroundProperty, "TextFillColorSecondaryBrush");
                    Grid.SetColumn(hd, c); table.Children.Add(hd); hds[c] = hd;
                }
                for (int i = 0; i < pts.Count; i++)
                {
                    int idx = i;
                    var hairline = new Border { BorderThickness = new Thickness(0, 1, 0, 0), IsHitTestVisible = false };
                    hairline.SetResourceReference(Border.BorderBrushProperty, "DividerStrokeColorDefaultBrush");
                    Grid.SetColumnSpan(hairline, 4); table.Children.Add(hairline);
                    var num = new TextBlock { Text = (i + 1).ToString(CultureInfo.InvariantCulture), FontWeight = FontWeights.SemiBold, VerticalAlignment = VerticalAlignment.Center };
                    table.Children.Add(num);
                    var temp = SliderRow(cf[2 * i], pts[i][0], false, true);
                    var fan = SliderRow(cf[2 * i + 1], pts[i][1], false, true);
                    table.Children.Add(temp); table.Children.Add(fan);
                    var rm = new Button
                    {
                        Content = "", FontFamily = new FontFamily("Segoe Fluent Icons, Segoe MDL2 Assets"), FontSize = 12, Width = 32, Height = 32,
                        Padding = new Thickness(0), Margin = new Thickness(8, 4, 0, 4), IsEnabled = pts.Count > 2, ToolTip = $"Remove point {i + 1}"
                    };
                    AutomationProperties.SetName(rm, $"Remove point {i + 1}");
                    rm.Click += (s, e) => RemovePoint(idx);
                    Grid.SetColumn(rm, 3); table.Children.Add(rm);
                    cells.Add(new UIElement[] { hairline, num, temp, fan, rm });
                }
                // wide: one row per point, temp and fan side by side; narrow (table under NarrowTable px): temp above fan,
                // so each slider keeps room for its thumb at both ends (side by side at 480 px left about 75 px per slider)
                bool? narrowNow = null;
                void Layout(bool narrow)
                {
                    if (narrowNow == narrow) return;
                    narrowNow = narrow;
                    fanCol.Width = narrow ? new GridLength(0) : new GridLength(1, GridUnitType.Star);
                    hds[1].Text = narrow ? "Temp and fan" : "Temp";
                    hds[2].Visibility = narrow ? Visibility.Collapsed : Visibility.Visible;
                    table.RowDefinitions.Clear();
                    table.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
                    int per = narrow ? 2 : 1;
                    for (int k = 0; k < cells.Count; k++)
                    {
                        int r = 1 + k * per;
                        for (int q = 0; q < per; q++) table.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
                        var x = cells[k];
                        foreach (var span in new[] { x[0], x[1], x[4] }) { Grid.SetRow(span, r); Grid.SetRowSpan(span, per); }
                        Grid.SetRow(x[2], r); Grid.SetColumn(x[2], 1);
                        Grid.SetRow(x[3], narrow ? r + 1 : r); Grid.SetColumn(x[3], narrow ? 1 : 2);
                    }
                }
                Layout(curvePanel.ActualWidth > 0 && curvePanel.ActualWidth < NarrowTable);
                table.SizeChanged += (s, e) => Layout(e.NewSize.Width < NarrowTable);
                curvePanel.Children.Add(table);
                addPointBtn.IsEnabled = pts.Count < ConfigStore.MaxPoints;
            }
            finally { building = was; }
        }

        void AddPoint()
        {
            var c = ConfigStore.CurveOf(Current());
            if (c.Count >= ConfigStore.MaxPoints) return;
            var last = c.Count > 0 ? c[c.Count - 1] : null;
            c.Add(last == null ? new[] { 55.0, SliderOr("$.minRpm", ConfigStore.HwMinRpm) } : new[] { Math.Min(ConfigStore.MaxTemp, last[0] + 5), last[1] });
            BuildCurveRows(c);
            Validate();
        }

        void RemovePoint(int i)
        {
            var c = ConfigStore.CurveOf(Current());
            if (i < 0 || i >= c.Count || c.Count <= 2) return;
            c.RemoveAt(i);
            BuildCurveRows(c);
            Validate();
        }

        // curve fan sliders follow the min/max fan sliders (widened to hold a value already outside; validation flags it)
        void UpdateCurveBounds()
        {
            double a = SliderOr("$.minRpm", ConfigStore.HwMinRpm), b = SliderOr("$.maxRpm", ConfigStore.HwMaxRpm);
            double lo = Math.Min(a, b), hi = Math.Max(a, b);
            foreach (var kv in sliders.Where(x => IsCurveKey(x.Key) && x.Key.EndsWith(".1", StringComparison.Ordinal)))
            {
                var s = kv.Value;
                s.Maximum = Math.Max(hi, s.Value);
                s.Minimum = Math.Min(lo, s.Value);
            }
        }

        void LoadToggles()
        {
            cpuSourceBox.Items.Clear();
            foreach (var c in CpuChoices) cpuSourceBox.Items.Add(new ComboBoxItem { Content = c.Label, Tag = c.Value });
            bool hasSrc = loadedTexts.TryGetValue("$.cpuSource", out var src);
            src = (src ?? "").Trim().ToLowerInvariant();
            var sel = cpuSourceBox.Items.Cast<ComboBoxItem>().FirstOrDefault(x => (string)x.Tag == src);
            if (sel == null && hasSrc)
            {
                sel = new ComboBoxItem { Content = src == "hwinfo" ? "Skip ThrottleStop: HWiNFO (when on), then LibreHardwareMonitor" : "Other: " + src, Tag = src };
                cpuSourceBox.Items.Add(sel);
            }
            cpuSourceBox.SelectedItem = sel;
            cpuSourceBox.IsEnabled = hasSrc;
            bool hasHw = loadedTexts.TryGetValue("$.hwinfoEnabled", out var hw);
            hwinfoBox.IsChecked = hw == "true";
            hwinfoBox.IsEnabled = hasHw;
        }

        // ---- reactive + location (Settings) ----
        UIElement BuildReactiveUi()
        {
            // compact: one row per reactive switch (the switch, then its numbers), then two location rows (the page stays < 2400 px at 640)
            var box = new StackPanel { Margin = new Thickness(0, 8, 0, 0) };
            RoutedEventHandler changed = (s, e) => { if (!building) { RefreshLocationText(); Validate(); } };
            foreach (var sw in ReactiveStore.Switches)
            {
                var row = new WrapPanel { Margin = new Thickness(0) };
                var cb = new CheckBox { Content = sw.Label, ToolTip = sw.Tip, Width = 150, VerticalAlignment = VerticalAlignment.Center };
                AutomationProperties.SetName(cb, sw.Label);
                cb.Checked += changed; cb.Unchecked += changed;
                reSwitch[sw.Key] = cb; row.Children.Add(cb);
                foreach (var f in ReactiveStore.Fields.Where(x => x.Switch == sw.Key))
                {
                    string tip = $"{f.Tip} {ReactiveStore.F(f.Min)} to {ReactiveStore.F(f.Max)} {f.Unit}.";
                    var tb = new TextBox { Width = 52, ToolTip = tip, VerticalContentAlignment = VerticalAlignment.Center };
                    AutomationProperties.SetName(tb, f.Label);
                    tb.TextChanged += (s, e) => { if (!building) Validate(); };
                    reNum[f.Key] = tb;
                    var cell = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 1, 10, 1), ToolTip = tip };
                    cell.Children.Add(new TextBlock { Text = f.Label, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 4, 0) });
                    cell.Children.Add(tb);
                    cell.Children.Add(new TextBlock { Text = f.Unit, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(4, 0, 0, 0) });
                    row.Children.Add(cell);
                }
                box.Children.Add(row);
            }

            const string privacyTip = "Room temp + humidity are fetched for this place (Open-Meteo, outdoor). No IP lookup; only the place rounded to 2 decimals (about 1 km) leaves the PC. Room-temp floor off = nothing is fetched.";
            locModeBox.Items.Add(new ComboBoxItem { Content = "Auto (this PC)", Tag = ReactiveStore.ModeAuto });
            locModeBox.Items.Add(new ComboBoxItem { Content = "Manual", Tag = ReactiveStore.ModeManual });
            locModeBox.MinWidth = 130; locModeBox.Margin = new Thickness(0, 0, 8, 0); AutomationProperties.SetName(locModeBox, "Location mode");
            locModeBox.ToolTip = "Auto: Windows location of this PC, only when Windows already allows it (never a prompt); else the manual city. Manual: the city searched below. " + privacyTip;
            locModeBox.SelectionChanged += (s, e) =>
            {
                if (building) return;
                if (((locModeBox.SelectedItem as ComboBoxItem)?.Tag as string) == ReactiveStore.ModeAuto && uiAuto == null && !headless) _ = DetectLocation(false);
                RefreshLocationText(); Validate();
            };
            detectBtn.Content = "Detect now"; detectBtn.Padding = new Thickness(12, 6, 12, 6);
            detectBtn.ToolTip = "Reads the Windows location now (only if already allowed; no prompt). Rounded to 2 decimals, about 1 km.";
            detectBtn.Click += async (s, e) => await DetectLocation(false);
            detectBtn.Margin = new Thickness(0, 0, 12, 0);
            var row1 = new WrapPanel { Margin = new Thickness(0, 6, 0, 0) };
            row1.Children.Add(new TextBlock { Text = "Location", FontSize = 14, FontWeight = FontWeights.SemiBold, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 10, 0), ToolTip = privacyTip });
            row1.Children.Add(locModeBox); row1.Children.Add(detectBtn);

            citySearch.Width = 130; citySearch.Margin = new Thickness(0, 0, 8, 0); citySearch.VerticalContentAlignment = VerticalAlignment.Center;
            citySearch.ToolTip = "Manual city (also the fallback when auto cannot locate): a name searched with the Open-Meteo geocoding API, then pick and Use"; AutomationProperties.SetName(citySearch, "City search");
            citySearch.KeyDown += async (s, e) => { if (e.Key == System.Windows.Input.Key.Enter) await SearchCity(); };
            citySearchBtn.Content = "Search"; citySearchBtn.Padding = new Thickness(12, 6, 12, 6); citySearchBtn.Margin = new Thickness(0, 0, 8, 0);
            citySearchBtn.Click += async (s, e) => await SearchCity();
            cityResults.MinWidth = 170; cityResults.Margin = new Thickness(0, 0, 8, 0); AutomationProperties.SetName(cityResults, "City results");
            cityUseBtn.Content = "Use"; cityUseBtn.Padding = new Thickness(12, 6, 12, 6); cityUseBtn.IsEnabled = false;
            cityUseBtn.Click += (s, e) => UseCity();
            foreach (var (lbl, tb) in new[] { ("Lat", latBox), ("Lon", lonBox) })
            {
                string full = lbl == "Lat" ? "Latitude" : "Longitude";
                tb.Width = 76; tb.VerticalContentAlignment = VerticalAlignment.Center; AutomationProperties.SetName(tb, full);
                tb.ToolTip = full + " of the manual city, editable";
                tb.TextChanged += (s, e) => { if (!building) { RefreshLocationText(); Validate(); } };
                var cell = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 2, 10, 2), ToolTip = tb.ToolTip };
                cell.Children.Add(new TextBlock { Text = lbl, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 4, 0) });
                cell.Children.Add(tb);
                row1.Children.Add(cell);
            }
            box.Children.Add(row1);
            box.Children.Add(locNameText);
            var searchRow = new WrapPanel();
            searchRow.Children.Add(citySearch); searchRow.Children.Add(citySearchBtn); searchRow.Children.Add(cityResults); searchRow.Children.Add(cityUseBtn);
            box.Children.Add(searchRow);
            return box;
        }

        void SetLatLon(Place p) { latBox.Text = ReactiveStore.F(p.Latitude); lonBox.Text = ReactiveStore.F(p.Longitude); }

        void LoadReactiveUi()
        {
            try { loadedReactive = ReactiveStore.Load(cfgPath); locNoteMsg = ""; }
            catch (Exception ex) { loadedReactive = new ReactiveSettings(); locNoteMsg = "Reactive settings unreadable: " + ex.Message; }
            bool was = building; building = true;
            try
            {
                foreach (var kv in reSwitch) kv.Value.IsChecked = loadedReactive.On[kv.Key];
                foreach (var kv in reNum) kv.Value.Text = ReactiveStore.F(loadedReactive.Num[kv.Key]);
                locModeBox.SelectedIndex = loadedReactive.LocationMode == ReactiveStore.ModeManual ? 1 : 0;
                uiManual = loadedReactive.Manual.Copy();
                uiAuto = ReactiveStore.SourceOf(loadedReactive) == "auto" ? loadedReactive.Location.Copy() : null;
                SetLatLon(uiManual);
            }
            finally { building = was; }
            RefreshLocationText(); UpdateAmbient();
            // refresh at app start (never in the headless modes: tests stub the locator and run it through the CLI)
            if (!headless && !startDetected) { startDetected = true; if (loadedReactive.LocationMode == ReactiveStore.ModeAuto) _ = DetectLocation(true); }
        }

        // the reactive settings as the controls have them; a number that does not parse is an error (and keeps the loaded value)
        ReactiveSettings ReadReactiveUi(List<string> errs)
        {
            var s = loadedReactive.Copy();
            foreach (var kv in reSwitch) s.On[kv.Key] = kv.Value.IsChecked == true;
            foreach (var f in ReactiveStore.Fields)
            {
                if (!reNum.TryGetValue(f.Key, out var tb)) continue;
                if (double.TryParse(tb.Text.Trim(), NumberStyles.Float, CultureInfo.InvariantCulture, out var v)) s.Num[f.Key] = ReactiveStore.Clamp(f, v);
                else errs?.Add($"{f.Label} ({f.Key}): a number from {ReactiveStore.F(f.Min)} to {ReactiveStore.F(f.Max)} {f.Unit}");
            }
            s.LocationMode = (locModeBox.SelectedItem as ComboBoxItem)?.Tag as string ?? ReactiveStore.ModeAuto;
            var man = uiManual.Copy();
            bool okLa = double.TryParse(latBox.Text.Trim(), NumberStyles.Float, CultureInfo.InvariantCulture, out var la) && la >= -90 && la <= 90;
            bool okLo = double.TryParse(lonBox.Text.Trim(), NumberStyles.Float, CultureInfo.InvariantCulture, out var lo) && lo >= -180 && lo <= 180;
            if (!okLa || !okLo) errs?.Add("Manual city: latitude -90 to 90, longitude -180 to 180");
            // the boxes show the stored city at F() precision: text still equal to that = the stored city, unchanged (keeps its name and full-precision coords)
            else if (latBox.Text.Trim() != ReactiveStore.F(man.Latitude) || lonBox.Text.Trim() != ReactiveStore.F(man.Longitude))
                man = new Place { Name = "custom (" + ReactiveStore.F(la) + ", " + ReactiveStore.F(lo) + ")", Latitude = la, Longitude = lo };
            s.Manual = man;
            s.Location = s.LocationMode == ReactiveStore.ModeManual || uiAuto == null ? man.Copy() : uiAuto.Copy();
            return s;
        }

        void RefreshLocationText()
        {
            var s = ReadReactiveUi(null);
            string src = s.LocationMode == ReactiveStore.ModeManual || uiAuto == null ? "manual" : "auto";
            locNameText.Text = $"{s.Location.Name} ({ReactiveStore.F(s.Location.Latitude)}, {ReactiveStore.F(s.Location.Longitude)})  - {src}";
            string note = locNoteMsg;
            if (note.Length == 0 && s.LocationMode == ReactiveStore.ModeAuto && uiAuto == null) note = "Not located yet - using " + s.Manual.Name;
            if (!s.On["ambientEnabled"]) note = (note + " Room-temp floor is off: nothing is fetched.").Trim();
            if (note.Length > 0) locNameText.Text += ". " + note;
        }

        async Task DetectLocation(bool atStart)
        {
            detectBtn.IsEnabled = false; locNoteMsg = "Detecting..."; RefreshLocationText();
            try
            {
                var cur = ReadReactiveUi(null);
                var r = await ReactiveStore.ResolveAuto(cur, ReactiveStore.MakeLocator(), System.Threading.CancellationToken.None);
                uiAuto = r.Located ? r.Place : null; locNoteMsg = r.Note;
                // at app start in auto mode the resolved place is written at once (only location changes), so the script reads it
                if (atStart && loadedReactive.LocationMode == ReactiveStore.ModeAuto)
                {
                    var w = loadedReactive.Copy(); w.Location = r.Place.Copy();
                    if (!w.Location.Same(loadedReactive.Location)) { ReactiveStore.Write(cfgPath, w); loadedReactive = w; }
                }
            }
            catch (Exception ex) { locNoteMsg = "Detect failed: " + ex.Message; }
            finally { detectBtn.IsEnabled = true; }
            RefreshLocationText(); Validate();
        }

        async Task SearchCity()
        {
            citySearchBtn.IsEnabled = false; cityResults.Items.Clear(); cityUseBtn.IsEnabled = false;
            try
            {
                var list = await ReactiveStore.SearchCity(citySearch.Text, System.Threading.CancellationToken.None);
                foreach (var p in list) cityResults.Items.Add(new ComboBoxItem { Content = p.ToString(), Tag = p });
                if (list.Count > 0) cityResults.SelectedIndex = 0;
                locNoteMsg = list.Count == 0 ? "No city found for " + citySearch.Text.Trim() : list.Count + " found: pick one, then Use";
            }
            catch (Exception ex) { locNoteMsg = "City search failed: " + ex.Message; }
            finally { citySearchBtn.IsEnabled = true; cityUseBtn.IsEnabled = cityResults.Items.Count > 0; }
            RefreshLocationText();
        }

        void UseCity()
        {
            if (!((cityResults.SelectedItem as ComboBoxItem)?.Tag is Place p)) return;
            uiManual = new Place { Name = p.Name, Latitude = p.Latitude, Longitude = p.Longitude };
            bool was = building; building = true;
            try { SetLatLon(uiManual); } finally { building = was; }
            locNoteMsg = p.Name + " is the manual city. Save writes it.";
            RefreshLocationText(); Validate();
        }

        void UpdateAmbient()
        {
            var a = ReactiveStore.ReadAmbient(cfgPath, DateTimeOffset.Now);
            bool ok = a != null && !a.Stale;
            SetStat(roomText, ok && a.TempC.HasValue ? a.TempC.Value.ToString("0.0", CultureInfo.InvariantCulture) : "-", "°C");
            SetStat(humText, ok && a.Humidity.HasValue ? a.Humidity.Value.ToString("0", CultureInfo.InvariantCulture) : "-", "%");
            // the indoor estimate as fan-curve.ps1 computes it: roomTempC + clamp((outdoor - roomTempC) * nudge, -max, +max)
            var ip = IndoorParams(cfgPath);
            double? outC = ok && a.TempC.HasValue ? a.TempC : null;
            double nud = outC.HasValue ? Math.Max(-ip.NudgeMax, Math.Min(ip.NudgeMax, (outC.Value - ip.Room) * ip.Nudge)) : 0;
            var ic = CultureInfo.InvariantCulture;
            string indoor = $"; indoor estimate {Math.Round(ip.Room + nud, 1).ToString("0.0", ic)} °C (your room temp {ip.Room.ToString("0.#", ic)} °C"
                + (outC.HasValue ? $", outdoor nudge {nud.ToString("+0.0;-0.0;0.0", ic)} °C" : ", no outdoor nudge") + ") sets the fan floor";
            ambText.Text = a == null ? "Outdoor temp: no reading yet (the script writes ambient.json next to the config)" + indoor
                : a.Stale ? $"Outdoor temp: the last reading ({a.Name}, {a.At.ToLocalTime():HH:mm}) is over 2 h old" + indoor
                : $"outdoor, {a.Name}, updated {a.At.ToLocalTime():HH:mm}{indoor}";
        }

        // the indoor estimate inputs as fan-curve.ps1 reads them, read only: "roomTempC" (the older indoorSetpointC when it
        // is missing; default 26, held in 10..40), outdoorNudge (0.1, held in 0..1), outdoorNudgeMaxC (1.5, held in 0..5)
        static (double Room, double Nudge, double NudgeMax) IndoorParams(string cfg)
        {
            double room = 26, nudge = 0.1, max = 1.5;
            try
            {
                var b = File.ReadAllBytes(cfg);
                int off = b.Length >= 3 && b[0] == 0xEF && b[1] == 0xBB && b[2] == 0xBF ? 3 : 0;
                using (var d = System.Text.Json.JsonDocument.Parse(new ReadOnlyMemory<byte>(b, off, b.Length - off)))
                {
                    var r = d.RootElement;
                    if (r.TryGetProperty("roomTempC", out var v) && v.ValueKind != System.Text.Json.JsonValueKind.Null) { if (v.TryGetDouble(out var x)) room = x; }
                    else if (r.TryGetProperty("indoorSetpointC", out var v2) && v2.TryGetDouble(out var x2)) room = x2;
                    if (r.TryGetProperty("outdoorNudge", out var n) && n.TryGetDouble(out var nx)) nudge = nx;
                    if (r.TryGetProperty("outdoorNudgeMaxC", out var m) && m.TryGetDouble(out var mx)) max = mx;
                }
            }
            catch { }
            return (Math.Max(10, Math.Min(40, room)), Math.Max(0, Math.Min(1, nudge)), Math.Max(0, Math.Min(5, max)));
        }

        // the built-in preset into the editor: curve, fan limits, averaging, every reactive switch on with its default
        void LoadBuiltIn()
        {
            bool was = building; building = true;
            try
            {
                foreach (var kv in ReactiveStore.WorkNumbers) if (sliders.TryGetValue(kv.Key, out var sl)) sl.Value = kv.Value;
                foreach (var kv in reSwitch) kv.Value.IsChecked = true;
                foreach (var f in ReactiveStore.Fields) if (reNum.TryGetValue(f.Key, out var tb)) tb.Text = ReactiveStore.F(f.Default);
            }
            finally { building = was; }
            BuildCurveRows(ReactiveStore.WorkCurve.Select(p => new[] { p[0], p[1] }).ToList());
            Validate();
            presetText.Text = $"Preset {ReactiveStore.WorkPreset} is in the editor: 6 points, fan 2600 to 5000 (fallback 4000), average of 4, hysteresis 3 °C, poll 3 s, every reactive switch on. Save writes it to the config.";
        }

        void RefreshPresets()
        {
            string keep = presetBox.SelectedItem as string;
            presetBox.Items.Clear();
            foreach (var n in ReactiveStore.BuiltInPresets) presetBox.Items.Add(n);   // built-in first, then presets.json
            try { foreach (var n in ConfigStore.LoadPresets(cfgPath).Keys) presetBox.Items.Add(n); }
            catch (Exception ex) { presetText.Text = "presets.json could not be read: " + ex.Message; }
            if (keep != null && presetBox.Items.Contains(keep)) presetBox.SelectedItem = keep;
            else if (presetBox.Items.Count > 0) presetBox.SelectedIndex = 0;
            loadPresetBtn.IsEnabled = presetBox.Items.Count > 0;
        }

        void LoadPreset()
        {
            if (!(presetBox.SelectedItem is string name)) return;
            if (ReactiveStore.IsBuiltIn(name)) { LoadBuiltIn(); return; }
            try
            {
                if (!ConfigStore.LoadPresets(cfgPath).TryGetValue(name, out var c)) { presetText.Text = $"Preset {name} is no longer in presets.json."; RefreshPresets(); return; }
                BuildCurveRows(c);
                Validate();
                presetText.Text = $"Preset {name} ({c.Count} points) is in the editor. Save writes it to the config.";
            }
            catch (Exception ex) { presetText.Text = "Load failed: " + ex.Message; }
        }

        void SavePreset()
        {
            string name = presetName.Text.Trim();
            try
            {
                var errs = ConfigStore.SavePreset(cfgPath, name, ConfigStore.CurveOf(Current()),
                    SliderOr("$.minRpm", ConfigStore.HwMinRpm), SliderOr("$.maxRpm", ConfigStore.HwMaxRpm));
                if (errs.Count > 0) { presetText.Text = "Preset not saved: " + string.Join("; ", errs); return; }
                RefreshPresets();
                var key = presetBox.Items.Cast<string>().FirstOrDefault(x => string.Equals(x, name, StringComparison.OrdinalIgnoreCase));
                if (key != null) presetBox.SelectedItem = key;
                presetText.Text = $"Saved preset {name} to {ConfigStore.PresetsPath(cfgPath)}.";
            }
            catch (Exception ex) { presetText.Text = "Preset save failed: " + ex.Message; }
        }

        void Validate()
        {
            DrawChart();
            if (loadError != null)
            {
                errorText.Text = loadError; errorText.Visibility = Visibility.Visible; errorCount = 1;
                saveBtn.IsEnabled = revertBtn.IsEnabled = !actionBusy; saveBtn.IsEnabled = false;
                if (footer != null) footer.Visibility = Visibility.Visible;
                return;
            }
            UpdateCurveBounds();
            var errs = ConfigStore.Validate(Current());
            var rerr = new List<string>();
            ReadReactiveUi(rerr);
            errs.AddRange(rerr);
            errorCount = errs.Count;
            int changed = Changed().Count;
            errorText.Text = string.Join("\n", errs);
            errorText.Visibility = errs.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
            saveBtn.IsEnabled = errs.Count == 0 && changed > 0 && !actionBusy;
            revertBtn.IsEnabled = changed > 0 && !actionBusy;
            if (changed > 0) actionError = null;   // a new edit supersedes an old action error
            bool show = changed > 0 || errs.Count > 0 || actionError != null;
            if (footer != null)
            {
                // reopening for a fresh edit: drop the stale "Saved ..." / "Reverted ..." line from last time
                if (show && footer.Visibility != Visibility.Visible && actionError == null) saveText.Text = "";
                if (!show && footer.IsKeyboardFocusWithin) Focus();   // keep keyboard focus inside the window
                footer.Visibility = show ? Visibility.Visible : Visibility.Collapsed;
            }
        }

        async Task Save()
        {
            SaveResult r;
            try { r = ConfigStore.Save(cfgPath, Changed()); }
            catch (Exception ex) { saveText.Text = "Save failed: " + ex.Message; return; }
            if (r.Status == "invalid")
            {
                errorText.Text = string.Join("\n", r.Errors); errorText.Visibility = Visibility.Visible; return;
            }
            LoadConfig();
            if (r.Status == "unchanged") { saveText.Text = "Nothing changed."; return; }
            string msg = $"Saved {r.Changed.Count} value(s), previous file kept as {Path.GetFileName(cfgPath)}.bak.";
            // a config opened with --config is not the task's: never restart the live task for it
            if (!liveConfig) { saveText.Text = msg + " This is not the task's config, so the RazerFanCurve task was not restarted."; return; }
            // fan-curve.ps1 reads the config once at start, so a running task is restarted to pick it up
            if (!task.Running) { saveText.Text = msg + " Fan control is off; the script reads the new values when turned on."; return; }
            saveText.Text = msg + " Restarting the task so the script reads them.";
            await RunAction(() => TaskControl.Restart(), msg + " Task restarted, the script now uses them.");
        }

        async Task SetTask(bool on) => await RunAction(on ? (Func<TaskState>)TaskControl.Start : TaskControl.Stop, null);

        async Task RunAction(Func<TaskState> act, string doneMsg)
        {
            if (actionBusy) return;
            actionBusy = true; stateSeq++;          // a state poll started before this action is now stale
            toggleBtn.IsEnabled = false; Validate(); UpdateTray();
            TaskState st;
            try { st = await Task.Run(act); }
            catch (Exception ex) { st = new TaskState { State = "Error", Detail = ex.Message }; }
            actionBusy = false; stateSeq++;
            ApplyState(st);
            if (doneMsg != null) saveText.Text = st.State == "Error" ? st.Detail : doneMsg;
            else if (st.State == "Error") saveText.Text = st.Detail;
            actionError = st.State == "Error" ? st.Detail : null;
            Validate();
        }

        async void RefreshState()
        {
            if (stateBusy || actionBusy || exiting) return;
            stateBusy = true;
            int seq = stateSeq;
            TaskState st;
            try { st = await Task.Run(() => TaskControl.Query()); }
            catch (Exception ex) { st = new TaskState { State = "Unknown", Detail = ex.Message }; }
            stateBusy = false;
            if (seq != stateSeq || actionBusy || exiting) return;
            ApplyState(st);
        }

        void ApplyState(TaskState st)
        {
            task = st;
            string detail = st.Detail.Length > 0 ? ": " + st.Detail : "";
            switch (st.State)
            {
                case "Running": stateText.Text = "On: the RazerFanCurve task is running"; break;
                case "Ready": stateText.Text = "Off: the RazerFanCurve task is stopped"; break;
                case "Queued": stateText.Text = "Starting: the task is queued"; break;
                case "Disabled": stateText.Text = "The RazerFanCurve task is disabled in Task Scheduler"; break;
                case "NotFound": stateText.Text = "Not installed" + detail; break;
                default: stateText.Text = "Task state " + st.State + detail; break;
            }
            SetIconContent(toggleBtn, GlyphPower, st.Running ? "Turn off" : "Turn on");
            toggleBtn.IsEnabled = st.CanToggle && !actionBusy;
            UpdateTray();
            stateDot.SetResourceReference(SH.Shape.FillProperty, st.Running ? "SystemFillColorSuccessBrush" : st.State == "Error" ? "SystemFillColorCriticalBrush" : "ControlStrongFillColorDefaultBrush");
            pillText.Text = PillWord(st.State);
            pill.SetResourceReference(Border.BackgroundProperty, st.Running ? "SystemFillColorSuccessBackgroundBrush" : st.State == "Error" ? "SystemFillColorCriticalBackgroundBrush" : "SubtleFillColorSecondaryBrush");
        }

        // the pill word for every TaskState (Running | Ready | Queued | Disabled | NotFound | Error | Unknown, or anything else)
        public static string PillWord(string state)
        {
            switch (state ?? "")
            {
                case "Running": return "On";
                case "Ready": case "Disabled": return "Off";
                case "Queued": return "Queued";
                case "NotFound": return "Not installed";
                case "Error": return "Error";
                default: return "Unknown";
            }
        }

        void RefreshLogs()
        {
            LiveView v;
            try { v = LogTail.Read(cfgPath); }
            catch (Exception ex) { lastText.Text = "Log read failed: " + ex.Message; return; }
            LastView = v;
            var r = v.Reading;
            SetStat(cpuText, r == null ? "" : r.Cpu, "°C");
            SetStat(gpuText, r == null ? "" : r.Gpu, "°C");
            SetStat(rpmText, r == null ? "" : r.Rpm, "rpm");
            UpdateAmbient();
            if (!liveFixed)
            {
                liveTemp = r != null && double.TryParse(Convert.ToString((object)r.Avg, CultureInfo.InvariantCulture), NumberStyles.Float, CultureInfo.InvariantCulture, out var lt) ? lt : (double?)null;
                liveRpm = r != null && int.TryParse(r.Rpm, NumberStyles.Integer, CultureInfo.InvariantCulture, out var lr) ? lr : (int?)null;
            }
            var wm = r == null ? null : System.Text.RegularExpressions.Regex.Match(r.Line ?? "", "why=\"([^\"]*)\"");
            whyText.Text = wm != null && wm.Success ? "Why the fan is not on the curve: " + wm.Groups[1].Value : "";
            whyText.Visibility = whyText.Text.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
            DrawChart();
            metaText.Text = r == null ? "No reading in " + v.LogPath + " yet"
                : r.State == "exit" ? $"The script exited at {r.Time} and left the fan at {r.Rpm} rpm"
                : r.State == "fallback" ? $"Fallback fan {r.Rpm} rpm at {r.Time}, after repeated errors"
                : r.State == "monitor" ? $"Monitor only: the curve asks for {r.Target} rpm, nothing was written (logged {r.Time})"
                : $"Average {r.Avg} °C, logged {r.Time}";
            sourceText.Text = SourceLine(v.Source);
            var cs = v.Source;
            // never a silent fall to GPU only: the source line says so, and a missing PawnIO driver shows its install step
            if (cs.Now == "gpu-only") sourceText.Text = "CPU temp not readable: the fan follows the GPU temp only. " + sourceText.Text;
            fanCtlText.Text = BackendLine(cs);
            bool lhmCpu = cs.Now == "gpu-only" || (cs.Now.Length == 0 && cs.Pref != "throttlestop" && cs.Pref != "hwinfo");
            driverText.Visibility = lhmCpu && !PawnIo.Installed() ? Visibility.Visible : Visibility.Collapsed;
            firstRunBox.Visibility = !loadedReactive.Location.IsSet && !loadedReactive.Manual.IsSet ? Visibility.Visible : Visibility.Collapsed;
            lastText.Text = v.LastLine.Length == 0 ? "" : "Last log line: " + v.LastLine;
            watchBox.Text = v.Watch.Count == 0 ? "(no cpu watch entries)" : string.Join(Environment.NewLine, v.Watch);
        }

        // the curve as fan-curve.ps1 reads it: flat below the first point, straight lines between points, flat above the last
        void DrawChart()
        {
            chart.Children.Clear();
            double w = chart.ActualWidth, h = chart.ActualHeight;
            if (w < 120 || h < 80) return;
            List<double[]> pts;
            try { pts = ConfigStore.CurveOf(Current()); } catch { return; }
            if (pts == null || pts.Count == 0) return;
            var ci = CultureInfo.InvariantCulture;
            double t0 = Math.Min(30, Math.Floor(pts[0][0] / 10) * 10), t1 = Math.Max(100, Math.Ceiling(pts[pts.Count - 1][0] / 10) * 10);
            double lo = Math.Min((double)ConfigStore.HwMinRpm, pts.Min(p => p[1])), hi = Math.Max((double)ConfigStore.HwMaxRpm, pts.Max(p => p[1]));
            lo = Math.Floor(lo / 500) * 500; hi = Math.Ceiling(hi / 500) * 500; if (hi - lo < 500) hi = lo + 500;
            // B holds two rows under the plot: the tick numbers, then the axis title on its own line
            const double L = 48, R = 16, T = 24, B = 44;
            double pw = w - L - R, ph = h - T - B;
            Func<double, double> X = t => L + (t - t0) / (t1 - t0) * pw;
            Func<double, double> Y = r => T + (1 - (r - lo) / (hi - lo)) * ph;
            double step = hi - lo > 3000 ? 1000 : 500;
            AddLabel("rpm", 0, 0, L - 8, TextAlignment.Right);
            for (double r = lo; r <= hi + 0.5; r += step)
            {
                AddLine(L, Y(r), L + pw, Y(r), "DividerStrokeColorDefaultBrush", false);
                AddLabel(r.ToString("0", ci), 0, Y(r) - 9, L - 8, TextAlignment.Right);
            }
            // x ticks: numbers only in 32 px boxes centred on the tick, every 10 °C (every 20 when 10 °C is under 40 px),
            // so neighbours keep a gap at 480 px; the unit goes in an axis title on the row below the ticks, centred
            // under the plot, so it never shares a line with the first or the last tick at any width
            double tStep = pw / ((t1 - t0) / 10) >= 40 ? 10 : 20;
            for (double t = t0; t <= t1 + 0.5; t += tStep)
                AddLabel(t.ToString("0", ci), X(t) - 16, T + ph + 8, 32, TextAlignment.Center);
            AddLabel("Temperature (°C)", L + pw / 2 - 70, T + ph + 26, 140, TextAlignment.Center);
            if (liveTemp is double now && now >= t0 && now <= t1)
            {
                AddLine(X(now), T, X(now), T + ph, "TextFillColorSecondaryBrush", true);
                bool right = X(now) + 96 < L + pw;
                AddLabel("now " + now.ToString("0", ci) + " °C", right ? X(now) + 4 : X(now) - 100, 0, 96, right ? TextAlignment.Left : TextAlignment.Right);
                if (liveRpm is int fr && pts.Count > 0)
                {
                    // the curve value at the live temp (as the script reads the curve) and the actual fan rpm, side by side
                    double mnR = ConfigStore.HwMinRpm, mxR = ConfigStore.HwMaxRpm;
                    try { var cur = Current(); if (cur.TryGetValue("$.minRpm", out var a1)) mnR = a1; if (cur.TryGetValue("$.maxRpm", out var a2)) mxR = a2; } catch { }
                    double cv = CurveRpmAt(pts, now, mnR, mxR);
                    double yc = Y(Math.Max(lo, Math.Min(hi, cv))), ya = Y(Math.Max(lo, Math.Min(hi, fr)));
                    var cdot = new SH.Ellipse { Width = 10, Height = 10 };
                    cdot.SetResourceReference(SH.Shape.FillProperty, "TextFillColorSecondaryBrush");
                    Canvas.SetLeft(cdot, X(now) - 5); Canvas.SetTop(cdot, yc - 5); chart.Children.Add(cdot);
                    var act = new SH.Ellipse { Width = 16, Height = 16, StrokeThickness = 3, Fill = System.Windows.Media.Brushes.Transparent };
                    act.SetResourceReference(SH.Shape.StrokeProperty, "SystemFillColorCautionBrush");
                    Canvas.SetLeft(act, X(now) - 8); Canvas.SetTop(act, ya - 8); chart.Children.Add(act);
                    bool rt = X(now) + 132 < L + pw;
                    double lx = rt ? X(now) + 12 : X(now) - 136;
                    var ta = rt ? TextAlignment.Left : TextAlignment.Right;
                    bool same = Math.Abs(fr - cv) < 50;
                    // label rows next to their markers, pushed apart (18 px a row) so none overlaps another, kept under the
                    // "now" label when both sit on the same side, and kept inside the plot
                    var rows = new List<(string Text, double Y)> { ("fan " + fr.ToString("0", ci) + " rpm (actual)", ya - 8) };
                    if (!same) rows.Add(("curve " + cv.ToString("0", ci) + " rpm", yc - 8));
                    rows.Sort((p, q) => p.Y.CompareTo(q.Y));
                    double top = rt == right ? 20 : 0, bottom = Math.Max(top, T + ph - 16);
                    for (int i = 0; i < rows.Count; i++) rows[i] = (rows[i].Text, Math.Max(i == 0 ? top : rows[i - 1].Y + 18, rows[i].Y));
                    for (int i = rows.Count - 1; i >= 0; i--) rows[i] = (rows[i].Text, Math.Min(i == rows.Count - 1 ? bottom : rows[i + 1].Y - 18, rows[i].Y));
                    for (int i = 0; i < rows.Count; i++) rows[i] = (rows[i].Text, Math.Max(i == 0 ? top : rows[i - 1].Y + 18, rows[i].Y));
                    // keep each label clear of the curve dots and their number labels (box x-12..x+12, y-26..y+8):
                    // a label that hits one moves just below it; one pushed past the plot bottom moves just above it
                    for (int i = 0; i < rows.Count; i++)
                    {
                        for (int pass = 0; pass < pts.Count + 1; pass++)
                        {
                            bool moved = false;
                            foreach (var p in pts)
                            {
                                double px = X(p[0]), py = Y(p[1]);
                                bool hitX = lx < px + 14 && lx + 124 > px - 14, hitY = rows[i].Y < py + 8 && rows[i].Y + 18 > py - 26;
                                if (!hitX || !hitY) continue;
                                double down = py + 10, up = py - 46;
                                rows[i] = (rows[i].Text, down + 18 <= T + ph ? down : Math.Max(0, up));
                                moved = true; break;
                            }
                            if (!moved) break;
                        }
                        if (i > 0 && rows[i].Y < rows[i - 1].Y + 18 && rows[i].Y > rows[i - 1].Y - 18) rows[i] = (rows[i].Text, rows[i - 1].Y + 18);
                    }
                    foreach (var rw in rows) AddLabel(rw.Text, lx, rw.Y, 124, ta);
                }
            }
            var line = new SH.Polyline { StrokeThickness = 2.5, StrokeLineJoin = PenLineJoin.Round };
            line.SetResourceReference(SH.Shape.StrokeProperty, "AccentFillColorDefaultBrush");
            line.Points.Add(new Point(X(t0), Y(pts[0][1])));
            foreach (var p in pts) line.Points.Add(new Point(X(p[0]), Y(p[1])));
            line.Points.Add(new Point(X(t1), Y(pts[pts.Count - 1][1])));
            chart.Children.Add(line);
            for (int i = 0; i < pts.Count; i++)
            {
                double x = X(pts[i][0]), y = Y(pts[i][1]);
                var dot = new SH.Ellipse { Width = 12, Height = 12, StrokeThickness = 2 };
                dot.SetResourceReference(SH.Shape.FillProperty, "AccentFillColorDefaultBrush");
                dot.SetResourceReference(SH.Shape.StrokeProperty, "SolidBackgroundFillColorBaseBrush");
                Canvas.SetLeft(dot, x - 6); Canvas.SetTop(dot, y - 6);
                chart.Children.Add(dot);
                AddLabel((i + 1).ToString(ci), x - 12, Math.Max(0, y - 26), 24, TextAlignment.Center);
            }
        }

        // the curve rpm at temp t exactly as fan-curve.ps1 Get-CurveRpm computes it: each point rounded to 100 (away from
        // zero) inside the hardware range, straight lines between points, flat outside them, the result rounded to 100 (to
        // even, as PowerShell [math]::Round) and held in minRpm..maxRpm of the config
        public static double CurveRpmAt(IList<double[]> pts, double t, double minRpm, double maxRpm)
        {
            Func<double, double> valid = x => Math.Max(ConfigStore.HwMinRpm, Math.Min(ConfigStore.HwMaxRpm, Math.Round(x / 100.0, MidpointRounding.AwayFromZero) * 100));
            double r = valid(pts[pts.Count - 1][1]);
            if (t <= pts[0][0]) r = valid(pts[0][1]);
            else if (t < pts[pts.Count - 1][0])
                for (int i = 0; i < pts.Count - 1; i++)
                    if (t >= pts[i][0] && t <= pts[i + 1][0])
                    {
                        double ar = valid(pts[i][1]), br = valid(pts[i + 1][1]);
                        r = ar + (br - ar) * (t - pts[i][0]) / Math.Max(1e-9, pts[i + 1][0] - pts[i][0]);
                        break;
                    }
            r = valid(Math.Round(r / 100.0) * 100);
            return Math.Max(minRpm, Math.Min(maxRpm, r));
        }

        // --render: the chart labels (text and box) and every button, header and stat card icon (glyph in the icon font,
        // ink pixels of the glyph drawn alone, its PNG) into <png>.ui.json, for the label-overlap and icon probes
        void WriteRenderUi(string path)
        {
            var labels = new List<object>();
            foreach (var t in chart.Children.OfType<TextBlock>())
                labels.Add(new { text = t.Text, x = Math.Round(Canvas.GetLeft(t), 2), y = Math.Round(Canvas.GetTop(t), 2), w = Math.Round(t.ActualWidth > 0 ? t.ActualWidth : t.Width, 2), h = Math.Round(t.ActualHeight > 0 ? t.ActualHeight : 16, 2) });
            var dir = path + ".icons";
            Directory.CreateDirectory(dir);
            var icons = new List<object>();
            int n = 0;
            void Add(string kind, string owner, TextBlock icon)
            {
                if (icon == null || string.IsNullOrEmpty(icon.Text)) { icons.Add(new { kind, owner, glyph = "", ink = 0, inFont = false, png = "" }); return; }
                string file = Path.Combine(dir, (n++).ToString(CultureInfo.InvariantCulture) + ".png");
                var g = GlyphCheck(icon.Text, file);
                icons.Add(new { kind, owner, glyph = ((int)icon.Text[0]).ToString("X4"), ink = g.Ink, inFont = g.InFont, png = file });
            }
            foreach (var r in IconRegistry)
                Add(r.Kind, (r.Icon.Parent as StackPanel)?.Children.OfType<TextBlock>().Skip(1).FirstOrDefault()?.Text ?? "", r.Icon);
            foreach (var c in statCards) Add("stat", c.Name, c.Icon);
            File.WriteAllText(path, System.Text.Json.JsonSerializer.Serialize(new { chart = labels, icons }));
        }

        // one glyph drawn alone (32 px, black): ink = pixels with alpha above 32; inFont = the code point is in Segoe Fluent
        // Icons or Segoe MDL2 Assets (not a fallback font's box)
        static (int Ink, bool InFont) GlyphCheck(string glyph, string file)
        {
            var tb = new TextBlock { Text = glyph, FontFamily = IconFont, FontSize = 32, Foreground = System.Windows.Media.Brushes.Black };
            tb.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
            tb.Arrange(new Rect(tb.DesiredSize));
            int pw = Math.Max(1, (int)Math.Ceiling(tb.ActualWidth)), ph = Math.Max(1, (int)Math.Ceiling(tb.ActualHeight));
            var rtb = new System.Windows.Media.Imaging.RenderTargetBitmap(pw, ph, 96, 96, PixelFormats.Pbgra32);
            rtb.Render(tb);
            var px = new byte[pw * ph * 4];
            rtb.CopyPixels(px, pw * 4, 0);
            int ink = 0;
            for (int i = 3; i < px.Length; i += 4) if (px[i] > 32) ink++;
            var enc = new System.Windows.Media.Imaging.PngBitmapEncoder();
            enc.Frames.Add(System.Windows.Media.Imaging.BitmapFrame.Create(rtb));
            using (var fs = File.Create(file)) enc.Save(fs);
            int cp = char.ConvertToUtf32(glyph, 0);
            bool inFont = false;
            foreach (var name in new[] { "Segoe Fluent Icons", "Segoe MDL2 Assets" })
                if (new Typeface(new FontFamily(name), FontStyles.Normal, FontWeights.Normal, FontStretches.Normal).TryGetGlyphTypeface(out var gt) && gt.CharacterToGlyphMap.ContainsKey(cp)) { inFont = true; break; }
            return (ink, inFont);
        }

        void AddLine(double x1, double y1, double x2, double y2, string brush, bool dashed)
        {
            var l = new SH.Line { X1 = x1, Y1 = y1, X2 = x2, Y2 = y2, StrokeThickness = 1, SnapsToDevicePixels = true };
            if (dashed) l.StrokeDashArray = new DoubleCollection { 4, 4 };
            l.SetResourceReference(SH.Shape.StrokeProperty, brush);
            chart.Children.Add(l);
        }

        void AddLabel(string text, double x, double y, double width, TextAlignment align)
        {
            var t = new TextBlock { Text = text, FontSize = 12, Width = width, TextAlignment = align };
            System.Windows.Documents.Typography.SetNumeralAlignment(t, FontNumeralAlignment.Tabular);
            t.SetResourceReference(TextBlock.ForegroundProperty, "TextFillColorSecondaryBrush");
            Canvas.SetLeft(t, x); Canvas.SetTop(t, y);
            chart.Children.Add(t);
        }

        // the checkbox shows the real registry state each time the window opens
        void SyncStartup()
        {
            startupSync = true;
            try
            {
                bool on = StartWithWindows.IsOn(out var val);
                startupBox.IsChecked = on; startupBox.IsEnabled = true;
                startupText.Text = !on ? "Off: Windows does not start the app when you sign in."
                    : string.Equals(val, StartWithWindows.Command(StartWithWindows.ExePath), StringComparison.OrdinalIgnoreCase) ? "On: the app starts in the tray when you sign in to Windows."
                    : "On, but the entry starts " + val + ". Turn it off and on again to point it at this copy.";
            }
            catch (Exception ex) { startupBox.IsEnabled = false; startupText.Text = "Cannot read the startup entry: " + ex.Message; }
            finally { startupSync = false; }
        }

        void SetStartup(bool on)
        {
            if (startupSync) return;
            try { StartWithWindows.Set(on, StartWithWindows.ExePath); }
            catch (Exception ex) { SyncStartup(); startupText.Text = (on ? "Could not turn on: " : "Could not turn off: ") + ex.Message; return; }
            SyncStartup();
        }

        // Start with Windows: HKCU\Software\Microsoft\Windows\CurrentVersion\Run, value FanCurveApp = "<exe>" --tray (per user, no admin).
        // Tests point it at a key under HKCU\Software\FanCurveAppTest (--run-key X or --run-key=X); any other override is refused.
        public static class StartWithWindows
        {
            public const string RunKey = @"Software\Microsoft\Windows\CurrentVersion\Run";
            public const string TestRoot = @"Software\FanCurveAppTest";
            public const string ValueName = "FanCurveApp";
            static string key = RunKey;
            public static string KeyPath => key;

            public static bool UseTestKey(string path)
            {
                string p = (path ?? "").Trim().Replace('/', '\\').Trim('\\');
                foreach (var hive in new[] { "HKCU\\", "HKEY_CURRENT_USER\\" })
                    if (p.StartsWith(hive, StringComparison.OrdinalIgnoreCase)) { p = p.Substring(hive.Length); break; }
                bool under = p.Equals(TestRoot, StringComparison.OrdinalIgnoreCase) || p.StartsWith(TestRoot + "\\", StringComparison.OrdinalIgnoreCase);
                if (!under || p.Split('\\').Any(s => s.Trim().Length == 0 || s.Trim() == "." || s.Trim() == "..")) return false;
                key = p;
                return true;
            }

            public static string ExePath
            {
                get
                {
                    var p = Environment.ProcessPath;
                    if (string.IsNullOrEmpty(p) || Path.GetFileName(p).Equals("dotnet.exe", StringComparison.OrdinalIgnoreCase))
                        p = Path.ChangeExtension(typeof(MainWindow).Assembly.Location, ".exe");
                    return p;
                }
            }

            public static string Command(string exe) => "\"" + exe + "\" --tray";

            public static bool IsOn(out string value)
            {
                using (var k = Registry.CurrentUser.OpenSubKey(key, false))
                    value = k?.GetValue(ValueName) as string;
                return !string.IsNullOrEmpty(value);
            }

            public static void Set(bool on, string exe)
            {
                if (on)
                {
                    using (var k = Registry.CurrentUser.CreateSubKey(key, true))
                        k.SetValue(ValueName, Command(exe), RegistryValueKind.String);
                }
                else
                {
                    using (var k = Registry.CurrentUser.OpenSubKey(key, true))
                        k?.DeleteValue(ValueName, false);
                }
            }
        }

        // FanCurveApp.exe --tray: start hidden in the tray, no window and no balloon (Program skips Show)
        public static bool TrayStart(string[] args) => args.Any(a => string.Equals(a, "--tray", StringComparison.OrdinalIgnoreCase));

        // --run-key <key> or --run-key=<key>, the key under HKCU\Software\FanCurveAppTest: tests only. False (rc 2, the real
        // Run key never used) when the key is outside the test root, the value is missing, the option is given twice, or any
        // other run-key spelling appears (LooksLikeRunKey: -run-key, /run-key, --run_key, --RUN-KEY, --run-key:X, --runkey=X, ...)
        public static bool UseRunKeyArg(string[] args)
        {
            string key = null; int seen = 0;
            for (int i = 0; i < args.Length; i++)
            {
                string a = args[i] ?? "";
                if (!LooksLikeRunKey(a)) continue;
                seen++;
                if (a == "--run-key") { if (i + 1 >= args.Length) return false; key = args[++i]; }
                else if (a.StartsWith("--run-key=", StringComparison.Ordinal)) key = a.Substring("--run-key=".Length);
                else return false;
            }
            if (seen == 0) return true;
            return seen == 1 && StartWithWindows.UseTestKey(key);
        }

        // an option that names the run key in any spelling: leading - or / (or a unicode dash), any case, - _ . or spaces
        // inside, any value form; only the exact --run-key X and --run-key=X are then accepted by UseRunKeyArg
        static bool LooksLikeRunKey(string a)
        {
            string t = (a ?? "").Trim();
            int i = 0;
            while (i < t.Length && (t[i] == '-' || t[i] == '/' || (t[i] >= '‐' && t[i] <= '―') || t[i] == '−')) i++;
            if (i == 0) return false;
            string rest = new string(t.Substring(i).Where(ch => ch != '-' && ch != '_' && ch != '.' && ch != ' ' && !(ch >= '‐' && ch <= '―')).ToArray());
            return rest.StartsWith("runkey", StringComparison.OrdinalIgnoreCase);
        }

        // Headless modes for Program (nothing is shown):
        //   --render <png> [--theme dark|light|system] [--width <px>]   the window drawn offscreen to a PNG
        //   --startup state|on|off [--exe <path>]                        the Start with Windows entry
        //   both take --run-key <HKCU\Software\FanCurveAppTest\...> or --run-key=<...> (tests only)
        public static int Cli(string[] args, string cfg)
        {
            string Opt(string name) { int i = Array.IndexOf(args, name); return i >= 0 && i + 1 < args.Length ? args[i + 1] : null; }
            if (!UseRunKeyArg(args)) { Console.Error.WriteLine(@"--run-key must name a key under HKCU\Software\FanCurveAppTest"); return 2; }
            switch (args.Length > 0 ? args[0] : "")
            {
                case "--render":
                    {
                        string png = Opt("--render"), theme = (Opt("--theme") ?? "system").ToLowerInvariant();
                        if (string.IsNullOrWhiteSpace(png) || (theme != "dark" && theme != "light" && theme != "system"))
                        { Console.Error.WriteLine("usage: --render <png> [--config <json>] [--theme dark|light|system] [--width <px>]"); return 2; }
                        int width = int.TryParse(Opt("--width"), out var wd) && wd >= 360 ? wd : 640;
                        RenderExpand = args.Any(a => a == "--expand");
                        RenderLive = Opt("--live");
                        return Render(cfg, png, theme, width);
                    }
                case "--startup":
                    {
                        string verb = args.Length > 1 && !args[1].StartsWith("--", StringComparison.Ordinal) ? args[1].Trim().ToLowerInvariant() : "state";
                        if (verb != "state" && verb != "on" && verb != "off") { Console.Error.WriteLine("usage: --startup state|on|off [--exe <path>] [--run-key <key>]"); return 2; }
                        try
                        {
                            if (verb == "on") StartWithWindows.Set(true, Opt("--exe") ?? StartWithWindows.ExePath);
                            else if (verb == "off") StartWithWindows.Set(false, null);
                            bool on = StartWithWindows.IsOn(out var val);
                            Console.WriteLine("startup " + (on ? "on" : "off") + " key=HKCU\\" + StartWithWindows.KeyPath + (on ? " value=" + val : ""));
                            return 0;
                        }
                        catch (Exception ex) { Console.Error.WriteLine("startup failed: " + ex.Message); return 1; }
                    }
                default:
                    Console.Error.WriteLine("usage: --render <png> ... | --startup state|on|off ..."); return 2;
            }
        }

        static bool SystemDark()
        {
            try { using (var k = Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")) return k?.GetValue("AppsUseLightTheme") is int v && v == 0; }
            catch { return false; }
        }

        // the window laid out and drawn offscreen (Measure/Arrange + RenderTargetBitmap), never shown, never activated
        public static int Render(string cfg, string png, string theme, int width = 640)
        {
            if (Application.Current == null)
            {
                var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
#pragma warning disable WPF0001
                app.ThemeMode = ThemeMode.System;
#pragma warning restore WPF0001
            }
            var w = new MainWindow(cfg, true, false);
            if (RenderLive != null)
            {
                var lp = RenderLive.Split(':');
                if (lp.Length == 2 && double.TryParse(lp[0], NumberStyles.Float, CultureInfo.InvariantCulture, out var lt0) && int.TryParse(lp[1], NumberStyles.Integer, CultureInfo.InvariantCulture, out var lr0))
                { w.liveFixed = true; w.liveTemp = lt0; w.liveRpm = lr0; }
            }
            bool dark = theme == "dark" || (theme == "system" && SystemDark());
#pragma warning disable WPF0001
            if (theme == "dark") w.ThemeMode = ThemeMode.Dark;
            else if (theme == "light") w.ThemeMode = ThemeMode.Light;
#pragma warning restore WPF0001
            var root = (FrameworkElement)w.Content;
            var bg = w.TryFindResource("ApplicationBackgroundBrush") as Brush ?? new SolidColorBrush(dark ? Color.FromRgb(0x20, 0x20, 0x20) : Color.FromRgb(0xF3, 0xF3, 0xF3));
            if (root is Panel panel) panel.Background = bg;
            for (int i = 0; i < 2; i++)
            {
                root.Measure(new Size(width, double.PositiveInfinity));
                root.Arrange(new Rect(0, 0, width, root.DesiredSize.Height));
                root.UpdateLayout();
                w.DrawChart();
            }
            root.Measure(new Size(width, double.PositiveInfinity));
            root.Arrange(new Rect(0, 0, width, root.DesiredSize.Height));
            root.UpdateLayout();
            w.WriteStatBounds(root, png + ".bounds.json", width);
            w.WriteRenderUi(png + ".ui.json");
            double h = Math.Ceiling(root.ActualHeight);
            const double dpi = 144;
            var rtb = new System.Windows.Media.Imaging.RenderTargetBitmap((int)Math.Ceiling(width * dpi / 96), (int)Math.Ceiling(h * dpi / 96), dpi, dpi, PixelFormats.Pbgra32);
            rtb.Render(root);
            var enc = new System.Windows.Media.Imaging.PngBitmapEncoder();
            enc.Frames.Add(System.Windows.Media.Imaging.BitmapFrame.Create(rtb));
            var full = Path.GetFullPath(png);
            Directory.CreateDirectory(Path.GetDirectoryName(full));
            // written to a unique temp file, then moved over the target: a reader or a second render of the same
            // path never sees a half-written PNG or a locked file (a brief clash is retried for up to 10 s)
            var tmp = full + "." + Environment.ProcessId + "." + Guid.NewGuid().ToString("N") + ".tmp";
            using (var fs = File.Create(tmp)) enc.Save(fs);
            for (int attempt = 0; ; attempt++)
            {
                try { File.Move(tmp, full, true); break; }
                catch (IOException) when (attempt < 100) { System.Threading.Thread.Sleep(100); }
                catch (UnauthorizedAccessException) when (attempt < 100) { System.Threading.Thread.Sleep(100); }
                catch { try { File.Delete(tmp); } catch { } throw; }
            }
            Console.WriteLine($"rendered {full} {rtb.PixelWidth}x{rtb.PixelHeight} theme={(dark ? "dark" : "light")} errors={w.ErrorCount}");
            Console.WriteLine($"render-info height={Math.Round(rtb.PixelHeight * 96.0 / 144)} settings={(RenderExpand ? "open" : "closed")} room=\"{StatText(w.roomText)}\" humidity=\"{StatText(w.humText)}\"" +
                $" ambient=\"{w.ambText.Text}\" switches={w.reSwitch.Count} numbers={w.reNum.Count} location=\"{w.locNameText.Text}\"");
            w.Close();
            return w.LoadFailed ? 1 : 0;
        }

        public static SD.Icon MakeIcon()
        {
            try { var ic = SD.Icon.ExtractAssociatedIcon(Environment.ProcessPath); if (ic != null) return ic; } catch { }
            // fallback when the process carries no icon: the same art as app.ico (build-icon.mjs), drawn at 32 px, 8x8 supersampled
            using (var bmp = new SD.Bitmap(32, 32, SD.Imaging.PixelFormat.Format32bppArgb))
            {
                const int size = 32, S = 8;
                for (int y = 0; y < size; y++)
                    for (int x = 0; x < size; x++)
                    {
                        int r = 0, gr = 0, b = 0, n = 0;
                        for (int sy = 0; sy < S; sy++)
                            for (int sx = 0; sx < S; sx++)
                            {
                                int k = FanShade((x + (sx + 0.5) / S) / size * 2 - 1, (y + (sy + 0.5) / S) / size * 2 - 1, size);
                                if (k == 0) continue;
                                if (k == 2) { r += 0xff; gr += 0xff; b += 0xff; } else { r += 0x1a; gr += 0x5f; b += 0xd0; }
                                n++;
                            }
                        bmp.SetPixel(x, y, n == 0 ? SD.Color.Transparent : SD.Color.FromArgb((int)Math.Round(255.0 * n / (S * S)),
                            (int)Math.Round((double)r / n), (int)Math.Round((double)gr / n), (int)Math.Round((double)b / n)));
                    }
                return SD.Icon.FromHandle(bmp.GetHicon());
            }
        }

        // build-icon.mjs shade() ported: 0 outside, 1 the blue disc, 2 white (rim ring, six curved blades, hub);
        // 16-24 px use the simpler glyph (no ring, bigger hub, blades less bent)
        public static int FanShade(double u, double v, int size)
        {
            const double R_DISC = 0.97, R_DOT = 0.075; const int BLADES = 6;
            double ringOut = -1, ringIn = -1, tip = 0.82, hub = 0.3, sweep = 0.45, width = 1.25;
            if (size > 24)
            {
                double p = 2.0 / size; ringOut = R_DISC - Math.Max(0.05, 1.0 * p); ringIn = ringOut - Math.Max(0.08, 1.1 * p);
                tip = ringIn - Math.Max(0.07, 0.9 * p); hub = Math.Max(0.19, 1.4 * p); sweep = 0.6; width = tip / 0.7;
            }
            double rr = Math.Sqrt(u * u + v * v);
            if (rr > R_DISC) return 0;
            if (rr >= ringIn && rr <= ringOut) return 2;
            if (size > 24 && rr < R_DOT) return 1;
            if (rr <= hub) return 2;
            if (rr >= tip) return 1;
            double t = (rr - hub) / (tip - hub);
            double w = (0.05 + 0.17 * t) * width;
            if (t > 0.7) { double k = (t - 0.7) / 0.3; w *= Math.Sqrt(Math.Max(0, 1 - k * k)); }
            double half = w / rr, a = Math.Atan2(v, u);
            for (int i = 0; i < BLADES; i++)
            {
                double c = -Math.PI / 2 + 2 * Math.PI * i / BLADES + sweep * t;
                double d = (a - c) % (2 * Math.PI);
                if (d > Math.PI) d -= 2 * Math.PI; else if (d < -Math.PI) d += 2 * Math.PI;
                if (Math.Abs(d) <= half) return 2;
            }
            return 1;
        }

        void BuildTray()
        {
            tray = new WF.NotifyIcon { Icon = MakeIcon(), Text = "Fan curve", Visible = true };
            var menu = new WF.ContextMenuStrip();
            menu.Items.Add("Open", null, (s, e) => ShowFromTray());
            trayOn = new WF.ToolStripMenuItem("Turn on", null, async (s, e) => await SetTask(true));
            trayOff = new WF.ToolStripMenuItem("Turn off", null, async (s, e) => await SetTask(false));
            menu.Items.Add(trayOn); menu.Items.Add(trayOff);
            menu.Items.Add(new WF.ToolStripSeparator());
            menu.Items.Add("Exit", null, (s, e) => ExitApp());
            tray.ContextMenuStrip = menu;
            tray.DoubleClick += (s, e) => ShowFromTray();
            UpdateTray();
        }

        void UpdateTray()
        {
            if (tray == null) return;
            // the tray tip says the same friendly word as the pill (PillWord), never the raw TaskState name
            string st = PillWord(task.Running ? "Running" : task.State);
            tray.Text = ("Fan curve: " + st).Length > 63 ? "Fan curve" : "Fan curve: " + st;
            trayOn.Enabled = !actionBusy && task.CanToggle && !task.Running;
            trayOff.Enabled = !actionBusy && task.Running;
        }

        static string SourceLine(SourceInfo s)
        {
            string hw = s.HwInfo.Length == 0 ? "" : string.Equals(s.HwInfo, "true", StringComparison.OrdinalIgnoreCase) ? ", HWiNFO on" : ", HWiNFO off";
            string pref = s.Pref.Length == 0 ? "" : $" (set to {LogTail.SourceLabel(s.Pref)}{hw})";
            if (s.Stopped) return "CPU source: none, the script has stopped" + pref;
            if (s.Now.Length == 0) return (s.StartedAt.Length > 0 ? "CPU source: starting" : "CPU source: not in the log yet") + pref;
            return $"CPU source: {LogTail.SourceLabel(s.Now)} since {s.At}" + pref;
        }

        public void ShowFromTray()
        {
            Show();
            if (WindowState == WindowState.Minimized) WindowState = WindowState.Normal;
            Activate();
            RefreshState();
            SyncStartup();
        }

        void ExitApp()
        {
            if (exiting) return;
            exiting = true;
            timer?.Stop();
            if (tray != null) { tray.Visible = false; tray.Dispose(); }
            Close();
            Application.Current?.Shutdown();
        }

        protected override void OnClosing(CancelEventArgs e)
        {
            if (!exiting && !headless)
            {
                e.Cancel = true;
                Hide();
                if (!hintShown && tray != null)
                {
                    tray.ShowBalloonTip(3000, "Fan Curve", "Still running in the tray. Right-click the icon for on, off and exit.", WF.ToolTipIcon.None);
                    hintShown = true;
                }
                return;
            }
            base.OnClosing(e);
        }
    }
}
