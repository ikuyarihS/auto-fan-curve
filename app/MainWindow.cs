using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.IO;
using System.Linq;
using System.Windows.Input;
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
    public sealed partial class MainWindow : Window
    {
        readonly string cfgPath;
        // CP-31 hero dials (each stat value's value arc and dial size), the CP-28 preset pill and its segments, and the
        // theme the Tokens text and error colours were last applied for (ApplyThemeTokens)
        readonly Dictionary<TextBlock, (SH.Path Arc, double D)> statDials = new Dictionary<TextBlock, (SH.Path, double)>();
        Border presetPill; readonly List<Button> presetSegments = new List<Button>(); int presetSelected = -1;
        bool? tokensDark;
        readonly bool headless;
        Dictionary<string, double> loaded = new Dictionary<string, double>();
        readonly Dictionary<string, Slider> sliders = new Dictionary<string, Slider>();
        // the chart's last plot mapping { L, T, pw, ph, t0, t1, lo, hi } (null until drawn) and the point being dragged
        double[] chartMap;
        int dragIndex = -1;
        readonly StackPanel curvePanel = new StackPanel(), settingsPanel = new StackPanel();
        readonly TextBlock stateText = new TextBlock(), cpuText = Big(), gpuText = Big(), rpmText = Big(),
            metaText = Small(), lastText = Small(), errorText = new TextBlock(), saveText = Small(), pathText = Small();
        readonly TextBox watchBox = new TextBox();
        readonly Button toggleBtn = new Button(), saveBtn = new Button(), revertBtn = new Button();
        // Save/Revert bar: shown only while there is an unsaved change or an error to show, collapsed otherwise
        Border footer;
        string actionError;   // last task restart/toggle error: keeps the bar open until the next edit
        // curve editing, presets and the CPU source toggles
        readonly TextBlock sourceText = new TextBlock { FontSize = Tokens.TextBody, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, Tokens.S2, 0, 0) }, presetText = Small();
        readonly ComboBox cpuSourceBox = new ComboBox(), presetBox = new ComboBox();

        readonly TextBox presetName = new TextBox();
        readonly Button addPointBtn = new Button(), loadPresetBtn = new Button(), savePresetBtn = new Button();
        // reactive switches and numbers (keys as fan-curve.ps1 reads them), the location (auto/manual) and the room temp hero
        readonly Dictionary<string, CheckBox> reSwitch = new Dictionary<string, CheckBox>();
        readonly Dictionary<string, NumberBox> reNum = new Dictionary<string, NumberBox>();
        // the reactive switch rows (and the location block) by Settings group: LoadConfig places them under their header
        readonly Dictionary<string, List<UIElement>> reGroupRows = new Dictionary<string, List<UIElement>>();
        readonly ComboBox locModeBox = new ComboBox(), cityResults = new ComboBox();
        readonly TextBox citySearch = new TextBox(), latBox = new TextBox(), lonBox = new TextBox();
        readonly Button detectBtn = new Button(), citySearchBtn = new Button(), cityUseBtn = new Button();
        readonly TextBlock locNameText = new TextBlock { FontSize = Tokens.TextBody, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, Tokens.S2, 0, Tokens.S0) };

        // the hero values: powerText = CPU power, the package watts from fan-status.json cpuPowerW (v1.1.1, owner: the old
        // Avg tile, the curve input, read as an average of the tiles beside it and mostly equalled CPU, so it was replaced);
        // roomText = Room (est.), the indoor estimate that sets the room-temp floor (the script logs it as ambient=indoor X C)
        readonly TextBlock powerText = new TextBlock { Text = "-" }, roomText = new TextBlock { Text = "-" };
        // the CPU power card: shown only when the fan task reports the package power (no sensor = no card, the row re-flows);
        // powerOverride = --render --stats' third value (tests)
        Border powerCard; double? powerOverride;
        // the Room (est.) card and its caption: shown only while the Room-temp floor is on (ambientEnabled in the config the
        // script reads), since with the floor off the script applies no room floor and the estimate drives nothing
        readonly StackPanel ambGroup = new StackPanel { Margin = new Thickness(0, 0, 0, Tokens.S2) };
        // each hero value's severity cue (a word under the number, so a band never rests on colour alone) and its band
        readonly Dictionary<TextBlock, TextBlock> statCues = new Dictionary<TextBlock, TextBlock>();
        readonly Dictionary<TextBlock, Band> statBands = new Dictionary<TextBlock, Band>();
        bool? renderDark;
        const string GlyphPowerW = "", GlyphRoom = "";
        // the Room (est.) caption is read, not scanned: text.body (DESIGN.md Y-3 override, 14px body), not text.dense
        readonly TextBlock ambText = new TextBlock { FontSize = Tokens.TextBody, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 0, 0, Tokens.S2) };
        ReactiveSettings loadedReactive = new ReactiveSettings();
        Place uiManual = ReactiveStore.Unset(), uiAuto;
        // the hero stat cards (name, card, label, value) for --render's bounds file; the fan backend, PawnIO and first-run lines
        readonly List<(string Name, Border Card, TextBlock Label, TextBlock Value, TextBlock Icon)> statCards = new List<(string, Border, TextBlock, TextBlock, TextBlock)>();
        // the stat card glyphs (Segoe Fluent Icons on Windows 11, Segoe MDL2 Assets on Windows 10: same code points)
        const string GlyphCpu = "", GlyphGpu = "", GlyphFan = "";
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
                case "Fans": return GlyphFans;
                case "Temperatures": return GlyphTemps;
                case "Profile": case "Switching": case "Edit profile": return GlyphProfiles;
                case "Hold a fan": return GlyphFans;
                case "Learning": return GlyphLearn;
                default: return "";
            }
        }
        // every icon placed next to a button or header text (kind, icon), for --render's icon check
        static readonly List<(string Kind, TextBlock Icon)> IconRegistry = new List<(string, TextBlock)>();
        static StackPanel IconLabel(string glyph, string text, string kind, double fontSize = 0, bool semibold = false)
        {
            var sp = new StackPanel { Orientation = Orientation.Horizontal, Tag = "icon" };
            var ic = new TextBlock { Text = glyph, FontFamily = IconFont, FontSize = fontSize > 0 ? Math.Round(fontSize * 0.85) : Tokens.TextBody, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, Tokens.S2, 0) };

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
        readonly StackPanel firstRunBox = new StackPanel { Visibility = Visibility.Collapsed, Margin = new Thickness(0, 0, 0, Tokens.S4) };
        readonly Button updateBtn = new Button(), driverBtn = new Button();
        PawnIo.State driverState;
        bool driverBusy;
        FrameworkElement srcBlockRef, srcNoteRef;
        Expander settingsEx;
        UpdateService.Release pendingUpdate;
        string locNoteMsg = "";
        bool startDetected;
        // --render --expand: the Settings section drawn open (tests and screenshots only)
        public static bool RenderExpand;
        // --render without --expand draws the dashboard view; with it, the Settings side panel open (app/DESIGN.md, Layout)
        public static bool RenderDashboard;
        // the two views of the window and their buttons; the update Install button, the running update check and (for
        // --update-ui) the trail of every update status text
        ScrollViewer dashView, settingsView; bool settingsShown;
        readonly Button settingsBtn = new Button(), backBtn = new Button(), installBtn = new Button();
        Task<UpdateService.Release> updateCheck;
        List<string> updateTrail;
        // the Settings panel (app/DESIGN.md, Layout): a right side panel beside (push) or over (overlay) the dashboard, its
        // slide, the scrim under it when it overlays, the width it added to the window (taken back on close), and its sections
        Border panelBorder, scrim; Grid viewsGrid; readonly TranslateTransform panelSlide = new TranslateTransform();
        bool panelPush; double widened;
        readonly List<StackPanel> sections = new List<StackPanel>(); readonly List<Button> sectionBtns = new List<Button>();
        System.Windows.Controls.Primitives.UniformGrid secHead; int curSection;
        static readonly string[] SectionNames = { "Curve", "Fans", "Profiles", "Fan task", "Tuning", "Driver", "About" }, SectionKeys = { "curve", "fans", "profiles", "task", "tuning", "driver", "about" };
        // Segoe Fluent Icons: AreaChart, Fan, Switch (profiles), PowerButton, Equalizer, Component, Info
        static readonly string[] SectionGlyphs = { "", GlyphFans, GlyphProfiles, "", "", "", "" };
        // --render --section <key>: only that Settings section drawn; --render --width: the page width the panel sizes from
        public static string RenderSection; public static double RenderWidth, RenderDpi = 144;
        // --render --header <name>: Settings > Fans opens on that header (its match or its name, e.g. the pump) instead of the
        // first driven one, so a render (and a test) can land on the pump view
        public static string RenderHeader;
        // --render --close-trace: headless stands in for the slide-out (the panel stays shown until EndClose, as during the
        // real animation), and every StatGrid arrange pass is recorded with its phase and page width
        static bool RenderSlide; static List<TracePass> LayoutTrace; static string TracePhase; static double TracePage;
        sealed class TracePass { public string phase { get; set; } public double page { get; set; } public int cols { get; set; } public double width { get; set; } public int cards { get; set; } }
        // the curve chart, the task state dot and the Start with Windows checkbox (HKCU Run key)
        readonly Canvas chart = new Canvas { ClipToBounds = true, Height = 240 };
        // the ACTUAL fan rpm (last log reading) drawn as its own marker next to the curve value at the live temp, and the
        // script's plain why="..." (logged when the fan differs from the curve) as one line under the chart
        int? liveRpm;
        // the newest reading's log line (null for none, an exit or a fallback line): the caption's held step, hold and ramp
        string whyLine;
        readonly TextBlock whyText = new TextBlock { TextWrapping = TextWrapping.Wrap, FontSize = Tokens.TextBody, Margin = new Thickness(0, Tokens.S2, 0, 0), Visibility = Visibility.Collapsed };
        readonly SH.Ellipse stateDot = new SH.Ellipse { Width = 10, Height = 10 };
        // the state word store (On, Off, Queued, Not installed, Error, Unknown; PillWord): the dashboard shows the state as the
        // round power toggle, these stay for the tray and the Settings task line
        readonly Border pill = new Border();
        readonly TextBlock pillText = new TextBlock();
        // the dashboard power toggle parts (toggleBtn's content): ring, glyph and the accent glow shown when on
        readonly SH.Ellipse powerRing = new SH.Ellipse();
        readonly TextBlock powerGlyph = new TextBlock();
        readonly System.Windows.Media.Effects.DropShadowEffect powerGlow = new System.Windows.Media.Effects.DropShadowEffect();
        readonly CheckBox startupBox = new CheckBox();
        readonly TextBlock startupText = Small();
        FrameworkElement page;
        double? liveTemp;
        // --render --live <C>:<rpm>: the chart's live temp and actual rpm come from the argument, not the log (tests only)
        bool liveFixed;
        public static string RenderLive;
        // --render --stats <cpu>,<gpu>,<cpu watts>,<rpm>[,<room>]: the hero values come from the argument (tests only)
        public static string RenderStats;
        // every text the chart drew (AddLabel), with its box, for the FANCURVE_CHART_LAYOUT ".texts.json" dump
        readonly List<(string Text, Rect Box)> chartTexts = new List<(string Text, Rect Box)>();
        // the chart PlotCurve is drawing now (the Curve chart, a Fan curves chart, the Settings > Fans header chart), its
        // layout dump base and the lines a label keeps off (the curve's segments, the "now" line)
        Canvas plotCanvas; string plotDump;
        readonly List<(Point A, Point B)> plotSegs = new List<(Point A, Point B)>();
        Canvas PlotCanvas => plotCanvas ?? chart;
        bool startupSync, entered;
        bool targetShown;   // the Target mode group is drawn ("mode" was "target" when the file was read)
        readonly bool liveConfig;
        Dictionary<string, string> loadedTexts = new Dictionary<string, string>();
        static readonly (string Value, string Label)[] CpuChoices =
        {
            ("lhm", "LibreHardwareMonitor (built in)"),
        };
        // config keys of the older CPU sources: the script still reads them, the window shows no control for them
        static readonly string[] LegacyPaths = { "$.hwinfoRestartHours" };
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
            // the headless checks (--ui-probe, --smoke) drive the Settings controls, so headless starts in Settings, except a
            // --render without --expand (the dashboard); the window opens on the dashboard
            ShowSection(RenderSection != null ? Math.Max(0, Array.IndexOf(SectionKeys, RenderSection)) : headless ? -1 : 0);
            ShowView(headless && !RenderDashboard);
            SourceInitialized += (s, e) => UseMica();
            PreviewKeyDown += (s, e) => { if (e.Key == Key.Escape && settingsShown) { ShowView(false); e.Handled = true; } };
            LoadConfig();
            RefreshLogs();
            SyncStartup();
            // the CPU temp driver (PawnIO): the installed version now, the latest release once per start in the background
            // (never blocks the window; a network failure is a quiet note). Headless runs read only a test feed, never the network
            driverState = PawnIo.Check(headless && PawnIo.FeedStubbed); ShowDriver();
            // the start checks are posted to the dispatcher: this constructor runs before app.Run, with no synchronization
            // context, so a check started here resumed off the UI thread and its label write threw unseen (v1.0.1: About kept
            // "Checking..." until a click); posted, they resume on the UI thread and update the label, shown or not (--tray too)
            if (!headless) PostCheck(CheckDriverLatest);
            // updates: one check of GitHub Releases at start (never in headless runs: --render, --smoke)
            if (!headless) PostCheck(() => CheckUpdates(false));
            if (headless) return;
            Loaded += (s, e) => Entrance();
            BuildTray();
            RegisterProfileHotkey();
            if (Application.Current != null) Application.Current.SessionEnding += (s, e) => ExitApp(true);
            timer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(3) };
            timer.Tick += (s, e) =>
            {
                tick++; RefreshLogs(); if (IsVisible || tick % 5 == 0) RefreshState();
                // a young collection after each refresh: what the last one drew is given back at once
                GC.Collect(1, GCCollectionMode.Forced, true, false);
                if (!IsVisible && (DateTime.UtcNow - lastTrim).TotalMinutes >= 10) TrimMemory();
            };
            timer.Start();
            IsVisibleChanged += (s, e) => { if (IsVisible) { RefreshLogs(); RefreshState(); } else TrimSoon(); };
            TrimSoon();   // started in the tray: trimmed once the first ticks are done
            // the first task state poll and the after-update task restart are posted too (same cause as the start checks
            // above: an await started here resumes off the UI thread and its label write throws unseen)
            Dispatcher.BeginInvoke(System.Windows.Threading.DispatcherPriority.Background, new Action(RefreshState));
            PostCheck(AfterSwap);
        }

        // v1.2.5 memory: hidden in the tray the app gives back what the open window left behind: a compacting collection that
        // returns free memory to Windows, then the working set trimmed, 5 s after it hides and every 10 minutes while hidden
        // (paged back in on use)
        [System.Runtime.InteropServices.DllImport("psapi.dll")] static extern bool EmptyWorkingSet(IntPtr process);
        DateTime lastTrim = DateTime.MinValue;
        DispatcherTimer trimTimer;   // one, however often the window is hidden and shown
        void TrimSoon()
        {
            lastTrim = DateTime.UtcNow;
            if (trimTimer == null)
            {
                trimTimer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(5) };
                trimTimer.Tick += (s, e) => { trimTimer.Stop(); TrimMemory(); };
            }
            trimTimer.Stop(); trimTimer.Start();
        }
        internal void TrimMemory()
        {
            if (headless || IsVisible) return;
            lastTrim = DateTime.UtcNow;
            GC.Collect(2, GCCollectionMode.Aggressive, true, true);
            GC.WaitForPendingFinalizers();
            try { using (var me = System.Diagnostics.Process.GetCurrentProcess()) EmptyWorkingSet(me.Handle); } catch { }
        }

        // after Update now the swap script starts the app again, but the RazerFanCurve task keeps running the old fan-curve.ps1
        // (its powershell read the script once at start) until the task is restarted. At the first start after a swap
        // (<exe folder>\_update\swap.log ends with "swap done", or with "robocopy exit N", N below 8, when the swap script of
        // the app the update came from, 1.0.1 or older, wrote it) a running task is restarted through the Fan task control
        // (TaskControl.RestartIfRunning, as Save does), and the outcome is logged to swap.log (a line is appended before the restart, so
        // the next start finds no "swap done" last line and never restarts it again). A task that is off, not installed, or a
        // config that is not the task's gets a status line instead. swapNote stays on the About update line.
        // An older swap's "robocopy exit N" of 8 or more (some files may not have been replaced) also gets the status line.
        // FinishSwap holds the logic; --after-swap drives it with a stub task (tests never touch the real one).
        string swapNote;
        async Task AfterSwap()
        {
            var line = await FinishSwap(Path.Combine(UpdateService.InstallDir(), "_update", "swap.log"), liveConfig, () => TaskControl.Query(),
                async () =>
                {
                    // RestartIfRunning reads the state in the same powershell call that runs Stop and Start: a task turned
                    // off in Task Scheduler since FinishSwap read it is left off, never started again by the restart
                    bool left = false;
                    await RunAction(() => { var r = TaskControl.RestartIfRunning(); left = r.Skipped; return r; }, null);
                    if (left) return StoppedBeforeRestart;
                    return actionError == null && task != null && task.Running ? null : (actionError ?? (string.IsNullOrEmpty(task?.Detail) ? "the task did not come back" : task.Detail));
                });
            if (line != null) { swapNote = line; UpdStatus(updateText.Text); }
        }

        // the last swap.log line: "done" = the swap copied everything ("swap done"; the swap script of 1.0.1 and older ends
        // "robocopy exit N", N below 8 = copied), "failed" = that older script's exit of 8 or more, null = no swap to finish
        // (no log, or a log a start already handled), "aborted" = "swap FAILED ..." (the swap script stopped and never started
        // the app: the next manual start shows the reason once, then marks it seen in swap.log)
        internal static string SwapEnd(string last)
        {
            var t = (last ?? "").Trim();
            if (t == "swap done") return "done";
            if (t.StartsWith("swap FAILED", StringComparison.Ordinal)) return "aborted";
            var m = System.Text.RegularExpressions.Regex.Match(t, @"^robocopy exit (\d+)\b");
            if (!m.Success) return null;
            return int.TryParse(m.Groups[1].Value, out var code) && code < 8 ? "done" : "failed";
        }

        const string ToggleHint = "turn the fan task off and on once (the power button) so it runs the new fan-curve.ps1";

        // the restart callback's answer when the task was no longer running right before the restart (it is left off)
        internal const string StoppedBeforeRestart = "\u0001stopped-before-restart";

        // the reason of a "swap FAILED ..." line in plain words: "swap FAILED <code>" = a robocopy step stopped with that exit
        // code; "swap FAILED: <text>" = the swap script's own reason
        internal static string SwapFailReason(string last)
        {
            var r = (last ?? "").Trim();
            r = r.Length >= "swap FAILED".Length ? r.Substring("swap FAILED".Length).TrimStart(':', ' ') : "";
            if (int.TryParse(r, out var code))
                return "a file copy stopped with robocopy exit " + code + " (a file in use, such as lhm\\ loaded by the fan task, differs from the release and could not be replaced)";
            return r.Length == 0 ? "the swap script stopped (see _update\\swap.log)" : r;
        }

        // the status line for a fan task that is not running after a swap, in plain words for every TaskState
        // (Running is handled by the restart; Ready | Queued | Disabled | NotFound | Error | Unknown, or anything else)
        internal static string NotRunningLine(string state)
        {
            switch (state ?? "")
            {
                case "Ready": return "Updated: the fan task is off; it runs the new fan-curve.ps1 when turned on.";
                case "Queued": return "Updated: the fan task is starting; it runs the new fan-curve.ps1 once it starts.";
                case "Disabled": return "Updated: the fan task is disabled in Task Scheduler; enable it there and turn it on, then it runs the new fan-curve.ps1.";
                case "NotFound": return "Updated: the fan task is not installed, so nothing runs fan-curve.ps1 yet; run install-task.ps1 once in an admin PowerShell (it sits next to fan-curve.ps1) to install it.";
                case "Error": return "Updated, but the app could not read the fan task state; " + ToggleHint + ".";
                default: return "Updated, but the fan task state is not known; " + ToggleHint + ".";
            }
        }

        // the first start after a swap: a running fan task is restarted (restart returns null when the task came back, else
        // the reason) so it runs the new fan-curve.ps1. Every outcome appends one line to swap.log, which is also the marker:
        // the log then ends with neither "swap done" nor "robocopy exit N", so a later start does nothing. Returns the status
        // line for the About update line, null when there was no swap to finish.
        internal static async Task<string> FinishSwap(string log, bool live, Func<TaskState> query, Func<Task<string>> restart)
        {
            string last;
            try { if (!File.Exists(log)) return null; last = File.ReadAllLines(log).LastOrDefault(l => l.Trim().Length > 0); } catch { return null; }
            var end = SwapEnd(last);
            if (end == null) return null;
            bool Note(string m) { try { File.AppendAllText(log, m + Environment.NewLine); return true; } catch { return false; } }
            if (end == "aborted")
            {
                // shown once: the appended line is the "seen" mark (the log no longer ends with "swap FAILED"), and the task
                // is never restarted (the install may be mixed: exe new, lhm\ or fan-curve.ps1 old)
                var why = SwapFailReason(last);
                Note("the app showed the failed swap once: " + why);
                // a robocopy step may have replaced FanCurveApp.exe before a later one (lhm\ held by the fan task) stopped: the
                // app then reads up to date and Check for updates shows no Install button, so the line names the step that works
                var dir = Path.GetDirectoryName(Path.GetDirectoryName(Path.GetFullPath(log))) ?? "the app folder";
                return "The last update did not finish: " + why + ". If Check for updates still offers the update, click Install again."
                    + " If it reads up to date (the app was replaced, another file was not): turn the fan task off (the power button; it holds lhm\\ open),"
                    + " close the app (also from the tray icon), unpack the release zip from GitHub Releases over " + dir
                    + " (it holds no fan-curve.json, so your settings stay; when fan-curve.ps1 sits in the folder above, copy fan-curve.ps1 and lhm\\ there too),"
                    + " then start the app and turn the task on.";
            }
            if (end == "failed")
            {
                Note("fan task not restarted after the swap: the older swap script logged " + last.Trim());
                return "Updated, but the older updater logged " + last.Trim() + " (some files may not have been replaced; see _update\\swap.log): " + ToggleHint + ".";
            }
            if (!live) { Note("fan task not restarted after the swap: the app runs with another config"); return "Updated: " + ToggleHint + "."; }
            TaskState st;
            try { st = await Task.Run(query); }
            catch (Exception ex) { st = new TaskState { State = "Unknown", Detail = ex.Message }; }
            if (!st.Running)
            {
                bool off = st.State == "Ready";
                Note(off ? "fan task off after the swap: it runs the new fan-curve.ps1 when turned on" : "fan task not restarted after the swap: state " + st.State);
                return NotRunningLine(st.State);
            }
            // the marker goes in first: when it cannot be written the task is not restarted (no restart on every start)
            if (!Note("fan task restart after the swap: started")) return "Updated: " + ToggleHint + ".";
            // the state is read again right before the restart: a task turned off in Task Scheduler since the read above is
            // left off (a restart would start it again and undo that stop)
            try { st = await Task.Run(query); }
            catch (Exception ex) { st = new TaskState { State = "Unknown", Detail = ex.Message }; }
            if (!st.Running)
            {
                Note("fan task not restarted after the swap: it was no longer running right before the restart (state " + st.State + ")");
                return NotRunningLine(st.State);
            }
            string err;
            try { err = await restart(); } catch (Exception ex) { err = ex.Message; }
            if (err == StoppedBeforeRestart)
            {
                Note("fan task not restarted after the swap: it was turned off right before the restart, so it was left off");
                return NotRunningLine("Ready");
            }
            Note(err == null ? "fan task restarted by the app after the swap: it now runs the new fan-curve.ps1" : "fan task restart after the swap FAILED: " + err);
            return err == null ? "Updated: the fan task was restarted and now runs the new fan-curve.ps1." : "Updated, but the fan task restart failed: " + ToggleHint + ".";
        }

        // design: Segoe UI Variable, type scale 12/14/16/20/28/40, spacing on 4/8, colours only from the Fluent theme
        // resources (light and dark follow the Windows app theme), secondary text as an opaque theme brush (AA contrast)
        static TextBlock Big()
        {
            var t = new TextBlock { FontSize = Tokens.TextDisplay, FontWeight = FontWeights.SemiBold, Text = "-" };
            System.Windows.Documents.Typography.SetNumeralAlignment(t, FontNumeralAlignment.Tabular);
            return t;
        }
        static TextBlock Small()
        {
            var t = new TextBlock { FontSize = Tokens.TextBody, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, Tokens.S1, 0, 0) };
            t.SetResourceReference(TextBlock.ForegroundProperty, "TextFillColorSecondaryBrush");
            return t;
        }

        // press feedback on every button: a short eased scale (Tokens.MotionFeedbackMs down, Tokens.MotionStateMs back); with client area
        // animation off (reduced motion) there is no movement, the theme's colour states remain
        static MainWindow()
        {
            EventManager.RegisterClassHandler(typeof(Button), UIElement.PreviewMouseLeftButtonDownEvent, new MouseButtonEventHandler((s, e) => Press(s as Button, Tokens.PressScale, Tokens.MotionFeedbackMs)), true);
            EventManager.RegisterClassHandler(typeof(Button), UIElement.PreviewMouseLeftButtonUpEvent, new MouseButtonEventHandler((s, e) => Press(s as Button, 1, Tokens.MotionStateMs)), true);
            EventManager.RegisterClassHandler(typeof(Button), UIElement.MouseLeaveEvent, new MouseEventHandler((s, e) => Press(s as Button, 1, Tokens.MotionStateMs)), true);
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
            // CP-22 staggered entrance (K-17, K-28 calm): the cards and the chart card fade up one after another in reading
            // order, MotionStaggerMs apart, only the first EntranceRows staggered (K-9); opacity always, the short rise only
            // with Windows animations on (reduced motion keeps the fade, K-4); nothing waits for it (input works at once)
            var pagePanel = ((object)page as Panel) ?? (((object)page as ContentControl)?.Content as Panel);
            var items = pagePanel != null ? pagePanel.Children.OfType<UIElement>().ToList() : new List<UIElement> { page };
            for (int i = 0; i < items.Count; i++)
            {
                var el = items[i];
                var begin = TimeSpan.FromMilliseconds(Math.Min(i, Tokens.EntranceRows - 1) * Tokens.MotionStaggerMs);
                el.Opacity = 0;
                var fade = Spline(1, Tokens.MotionEntranceMs); fade.BeginTime = begin;
                el.BeginAnimation(OpacityProperty, fade);
                if (!SystemParameters.ClientAreaAnimation) continue;
                var tt = new TranslateTransform(0, Tokens.S2);
                el.RenderTransform = tt;
                var rise = Spline(0, Tokens.MotionEntranceMs); rise.BeginTime = begin;
                tt.BeginAnimation(TranslateTransform.YProperty, rise);
            }
        }

        static Border Card(string title, UIElement content, string note = null)
        {
            var sp = new StackPanel();
            if (title != null) { var hd = IconLabel(SectionGlyph(title), title, "header", Tokens.TextStat, true); hd.Margin = new Thickness(0, 0, 0, note == null ? Tokens.S3 : Tokens.S1); sp.Children.Add(hd); }
            if (note != null)
            {
                var n = new TextBlock { Text = note, FontSize = Tokens.TextBody, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 0, 0, Tokens.S3) };
                n.SetResourceReference(TextBlock.ForegroundProperty, "TextFillColorSecondaryBrush");
                sp.Children.Add(n);
            }
            sp.Children.Add(content);
            var b = new Border { Child = sp, CornerRadius = new CornerRadius(Tokens.RadiusMd), Padding = new Thickness(Tokens.S4), Margin = new Thickness(0, 0, 0, Tokens.S4), BorderThickness = new Thickness(Tokens.Hairline) };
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
                var n = new TextBlock { Text = note, FontSize = Tokens.TextBody, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 0, 0, Tokens.S3) };
                n.SetResourceReference(TextBlock.ForegroundProperty, "TextFillColorSecondaryBrush");
                sp.Children.Add(n);
            }
            sp.Children.Add(content);
            var ex = new Expander
            {
                Header = IconLabel(SectionGlyph(title), title, "header", Tokens.TextStat, true),
                Content = sp, IsExpanded = RenderExpand && title == "Settings", HorizontalAlignment = HorizontalAlignment.Stretch,
                HorizontalContentAlignment = HorizontalAlignment.Stretch, Margin = new Thickness(0, 0, 0, Tokens.S4)
            };
            AutomationProperties.SetName(ex, title);
            // the panel fades in over 200 ms when opened: opacity only, so it also runs under reduced motion
            ex.Expanded += (s, e) => { if (e.OriginalSource != ex) return; sp.Opacity = 0; sp.BeginAnimation(OpacityProperty, Spline(1, Tokens.MotionPanelMs)); };
            return ex;
        }

        // a visible label above a control row, tied to the control for screen readers
        static StackPanel Labelled(string text, FrameworkElement target, UIElement row)
        {
            var sp = new StackPanel { Margin = new Thickness(0, 0, Tokens.S6, Tokens.S2) };
            var l = new TextBlock { Text = text, FontSize = Tokens.TextBody, Margin = new Thickness(0, 0, 0, Tokens.S1) };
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
            var l = new TextBlock { Text = label, FontSize = Tokens.TextBody, TextTrimming = TextTrimming.CharacterEllipsis, VerticalAlignment = VerticalAlignment.Center };
            l.SetResourceReference(TextBlock.ForegroundProperty, "TextFillColorSecondaryBrush");
            var ic = new TextBlock { Text = glyph, FontFamily = IconFont, FontSize = Tokens.TextIcon, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, Tokens.S2, 0) };
            ic.SetResourceReference(TextBlock.ForegroundProperty, "TextFillColorSecondaryBrush");

            var head = new Grid();
            head.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            head.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            Grid.SetColumn(l, 1);
            head.Children.Add(ic); head.Children.Add(l);
            value.FontSize = primary ? Tokens.TextHero : Tokens.TextStat; value.FontWeight = FontWeights.SemiBold; value.Tag = primary;
            System.Windows.Documents.Typography.SetNumeralAlignment(value, FontNumeralAlignment.Tabular);
            // CP-31 arc gauge: a 270 degree track, the value arc over it (its share of the value's range, UpdateDials) in the
            // band colour (bound to the number's colour, so the band, its colour and its cue word keep one source), the number
            // and its unit in the centre, the label and the cue word under the dial; the dial shrinks, never clips (DownOnly)
            // one dial size (dial.stat) for all five cards, Room included
            double dd = Tokens.DialStat;
            var vb = new Viewbox { Child = value, Stretch = Stretch.Uniform, StretchDirection = StretchDirection.DownOnly, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(Tokens.DialStroke + Tokens.S2) };
            var track = new SH.Path { Data = ArcGeometry(dd, 1), StrokeThickness = Tokens.DialStroke, StrokeStartLineCap = PenLineCap.Round, StrokeEndLineCap = PenLineCap.Round };
            track.SetResourceReference(SH.Shape.StrokeProperty, "ControlStrokeColorDefaultBrush");
            var arc = new SH.Path { Data = Geometry.Empty, StrokeThickness = Tokens.DialStroke, StrokeStartLineCap = PenLineCap.Round, StrokeEndLineCap = PenLineCap.Round };
            arc.SetBinding(SH.Shape.StrokeProperty, new System.Windows.Data.Binding("Foreground") { Source = value });
            var dial = new Grid { Width = dd, Height = dd };
            dial.Children.Add(track); dial.Children.Add(arc); dial.Children.Add(vb);
            statDials[value] = (arc, dd);
            var dialBox = new Viewbox { Child = dial, Stretch = Stretch.Uniform, StretchDirection = StretchDirection.DownOnly, HorizontalAlignment = HorizontalAlignment.Center, Margin = new Thickness(0, 0, 0, Tokens.S1) };
            head.HorizontalAlignment = HorizontalAlignment.Center;
            // the severity cue: 12 px under the label, centred, wrapping to a second line when the card is narrow (the Fan
            // cue "Mid, 94% of max (idle 52%)" is wider than a fifth of a 900 px page; never cut short)
            var cue = new TextBlock { Text = "No reading", FontSize = Tokens.TextCue, TextWrapping = TextWrapping.Wrap, TextAlignment = TextAlignment.Center, HorizontalAlignment = HorizontalAlignment.Center, Margin = new Thickness(0, Tokens.S0, 0, 0) };
            cue.SetResourceReference(TextBlock.ForegroundProperty, "TextFillColorSecondaryBrush");
            statCues[value] = cue;
            var sp = new StackPanel(); sp.Children.Add(dialBox); sp.Children.Add(head); sp.Children.Add(cue);
            // a stat card sits inside the hero card: the small radius keeps the nested corners concentric (E-6)
            var b = new Border { Child = sp, Padding = new Thickness(Tokens.S3, Tokens.S2, Tokens.S3, Tokens.S3), CornerRadius = new CornerRadius(Tokens.RadiusSm) };
            b.SetResourceReference(Border.BackgroundProperty, primary ? "SubtleFillColorSecondaryBrush" : "SubtleFillColorTertiaryBrush");
            AutomationProperties.SetName(b, label);
            statCards.Add((label, b, l, value, ic));
            return b;
        }

        // v1.2.2: the cooling health banner (fan-status.json "health", else fan-auto.json on the laptop) and the CPU clock line.
        // The banner is a Fluent InfoBar: caution fill and edge, the warning glyph, a title with the count, then per warning its
        // plain sentence and since when; it is collapsed (no gap) with no warning. A new warning (id, or a new since for the same
        // id after it cleared) also raises one tray toast; the ids already shown are kept in fan-health-toasted.json beside the
        // config, so a restart does not repeat them, and an id that clears is dropped from it (re-armed)
        readonly Border healthBar = new Border { Visibility = Visibility.Collapsed };
        readonly StackPanel healthRows = new StackPanel();
        readonly TextBlock healthTitle = new TextBlock(), clockText = new TextBlock { Visibility = Visibility.Collapsed };
        internal List<HealthItem> healthNow = new List<HealthItem>();
        bool clockSeen;
        const string GlyphWarn = "\uE7BA";
        UIElement BuildHealthBar()
        {
            var icon = new TextBlock { Text = GlyphWarn, FontFamily = IconFont, FontSize = Tokens.TextIcon, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(0, Tokens.S0, Tokens.S3, 0) };
            icon.SetResourceReference(TextBlock.ForegroundProperty, "HealthIconBrush");
            IconRegistry.Add(("health", icon));
            healthTitle.FontSize = Tokens.TextBody; healthTitle.FontWeight = FontWeights.SemiBold; healthTitle.TextWrapping = TextWrapping.Wrap;
            healthTitle.SetResourceReference(TextBlock.ForegroundProperty, "TextFillColorPrimaryBrush");
            var body = new StackPanel(); body.Children.Add(healthTitle); body.Children.Add(healthRows);
            var g = new Grid();
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            Grid.SetColumn(body, 1); g.Children.Add(icon); g.Children.Add(body);
            healthBar.Child = g; healthBar.CornerRadius = new CornerRadius(Tokens.RadiusMd); healthBar.BorderThickness = new Thickness(Tokens.Hairline);
            healthBar.Padding = new Thickness(Tokens.S4, Tokens.S3, Tokens.S4, Tokens.S3); healthBar.Margin = new Thickness(0, 0, 0, Tokens.S4);
            healthBar.SetResourceReference(Border.BackgroundProperty, "HealthFillBrush");
            healthBar.SetResourceReference(Border.BorderBrushProperty, "HealthEdgeBrush");
            AutomationProperties.SetName(healthBar, "Cooling health warnings");
            AutomationProperties.SetLiveSetting(healthBar, AutomationLiveSetting.Assertive);
            clockText.FontSize = Tokens.TextCue; clockText.TextWrapping = TextWrapping.Wrap; clockText.TextAlignment = TextAlignment.Center;
            clockText.HorizontalAlignment = HorizontalAlignment.Center; clockText.Margin = new Thickness(0, Tokens.S0, 0, 0);
            System.Windows.Documents.Typography.SetNumeralAlignment(clockText, FontNumeralAlignment.Tabular);
            clockText.SetResourceReference(TextBlock.ForegroundProperty, "TextFillColorSecondaryBrush");
            AutomationProperties.SetName(clockText, "CPU clock");
            return healthBar;
        }
        // the CPU clock line: "4850 MHz avg, 5050 max" (whole MHz); one of them alone when only one reads; "" = no reading
        internal static string ClockLine(double? mhz, double? maxMhz)
        {
            var ic = CultureInfo.InvariantCulture;
            if (mhz.HasValue && maxMhz.HasValue) return mhz.Value.ToString("0", ic) + " MHz avg, " + maxMhz.Value.ToString("0", ic) + " max";
            if (mhz.HasValue) return mhz.Value.ToString("0", ic) + " MHz avg";
            if (maxMhz.HasValue) return maxMhz.Value.ToString("0", ic) + " MHz max";
            return "";
        }
        // the banner title and each warning's since line ("Since 14 Dec 08:04"; the raw text when it does not parse)
        internal static string HealthTitle(int n) => n == 1 ? "Cooling check: 1 warning" : "Cooling check: " + n.ToString(CultureInfo.InvariantCulture) + " warnings";
        internal static string SinceLine(HealthItem h) => h.SinceAt is DateTime t ? "Since " + t.ToString("d MMM HH:mm", CultureInfo.InvariantCulture) : (h.Since.Length > 0 ? "Since " + h.Since : "");
        // from the fan task's last report: fan-status.json when fresh, else fan-auto.json when fresh (the laptop); the clock
        // only from a fresh report, the warnings also from a status a stopped task left (they hold until the task clears them)
        (List<HealthItem> Items, double? Mhz, double? Max) HealthAndClock()
        {
            List<HealthItem> items = new List<HealthItem>(); double? mhz = null, max = null;
            if (fanStatus != null && !fanStatus.Stale(DateTime.Now)) { items = fanStatus.Health; mhz = fanStatus.CpuMHz; max = fanStatus.CpuMaxMHz; }
            else
            {
                var a = AutoState.Read(cfgPath);
                if (a.Fresh) { items = a.Health; mhz = a.CpuMHz; max = a.CpuMaxMHz; }
                else if (fanStatus != null) items = fanStatus.Health;
                else if (a.Present) items = a.Health;
            }
            return (items, mhz, max);
        }
        void UpdateHealthAndClock()
        {
            var (items, mhz, max) = HealthAndClock();
            var line = ClockLine(mhz, max);
            // no clock yet = no line (no gap); once a clock has shown, a missing one keeps its space (Hidden), so a gap in the
            // reports never moves the stat cards
            if (line.Length > 0) clockSeen = true;
            clockText.Text = line; clockText.Visibility = line.Length > 0 ? Visibility.Visible : (clockSeen ? Visibility.Hidden : Visibility.Collapsed);
            ToolTipService.SetToolTip(clockText, line.Length > 0 ? "CPU clock now: the average effective core clock and the fastest core (from the fan task's status report; the fan task also logs them in thermal-log.csv as cpuMHz and cpuMaxMHz). Near the rated boost under load = it boosts." : null);
            healthNow = items ?? new List<HealthItem>();
            healthRows.Children.Clear();
            foreach (var h in healthNow)
            {
                var msg = new TextBlock { Text = h.Message, FontSize = Tokens.TextBody, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, Tokens.S2, 0, 0) };
                msg.SetResourceReference(TextBlock.ForegroundProperty, "TextFillColorPrimaryBrush");
                healthRows.Children.Add(msg);
                var since = SinceLine(h);
                if (since.Length > 0)
                {
                    var st = new TextBlock { Text = since, FontSize = Tokens.TextDense, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, Tokens.S0, 0, 0) };
                    st.SetResourceReference(TextBlock.ForegroundProperty, "TextFillColorSecondaryBrush");
                    healthRows.Children.Add(st);
                }
            }
            healthTitle.Text = HealthTitle(healthNow.Count);
            bool wasShown = healthBar.Visibility == Visibility.Visible;
            healthBar.Visibility = healthNow.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
            // K-22: the banner slides down 8 px and fades in when it appears (entrance band); static when client-area
            // animations are off or headless
            if (!wasShown && healthNow.Count > 0 && !headless && SystemParameters.ClientAreaAnimation)
            {
                var tt = new TranslateTransform(0, -Tokens.S2); healthBar.RenderTransform = tt;
                var dur = TimeSpan.FromMilliseconds(Tokens.MotionEntranceMs); var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
                tt.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(-Tokens.S2, 0, dur) { EasingFunction = ease });
                healthBar.BeginAnimation(UIElement.OpacityProperty, new DoubleAnimation(0, 1, dur) { EasingFunction = ease });
            }
            ToastNewHealth(healthNow);
        }
        string ToastedPath => Path.Combine(Path.GetDirectoryName(Path.GetFullPath(cfgPath)), "fan-health-toasted.json");
        Dictionary<string, string> toasted;
        void ToastNewHealth(List<HealthItem> items)
        {
            if (headless) return;
            if (toasted == null) toasted = ReadToasted(ToastedPath);
            // v1.2.2 (NOTE 2): the first RefreshLogs runs in the constructor before BuildTray, so with no tray yet nothing is
            // marked toasted (PlanToasts with canToast false): a warning raised while the app was closed toasts once, at the
            // first refresh after the tray exists (the 3 s timer starts after BuildTray)
            var plan = PlanToasts(items, toasted, tray != null);
            if (plan.Fresh.Count > 0)
            {
                string title = plan.Fresh.Count == 1 ? "Cooling check" : "Cooling check: " + plan.Fresh.Count.ToString(CultureInfo.InvariantCulture) + " new warnings";
                string text = plan.Fresh[0].Message + (plan.Fresh.Count > 1 ? " And " + (plan.Fresh.Count - 1).ToString(CultureInfo.InvariantCulture) + " more in the app." : "");
                if (text.Length > 250) text = text.Substring(0, 247) + "...";
                try { tray.ShowBalloonTip(Tokens.ToastMs, title, text, WF.ToolTipIcon.Warning); } catch { }
            }
            if (plan.Next != null)
            {
                toasted = plan.Next;
                try { File.WriteAllText(ToastedPath, System.Text.Json.JsonSerializer.Serialize(plan.Next)); } catch { }
            }
        }
        internal static Dictionary<string, string> ReadToasted(string path)
        {
            var d = new Dictionary<string, string>();
            try { if (File.Exists(path)) d = System.Text.Json.JsonSerializer.Deserialize<Dictionary<string, string>>(File.ReadAllText(path)) ?? d; } catch { }
            return d;
        }
        // which warnings to toast now and what to record as toasted (id -> since; Next null = keep the record as it is).
        // canToast false (no tray or notifier yet): nothing is toasted and nothing is recorded, so the warning still toasts
        // once a notifier exists; a warning toasts again only when its since changes (raised anew)
        internal static (List<HealthItem> Fresh, Dictionary<string, string> Next) PlanToasts(List<HealthItem> items, Dictionary<string, string> toasted, bool canToast)
        {
            items = items ?? new List<HealthItem>(); toasted = toasted ?? new Dictionary<string, string>();
            if (!canToast) return (new List<HealthItem>(), null);
            var fresh = items.Where(i => !toasted.TryGetValue(i.Id, out var s) || s != i.Since).GroupBy(i => i.Id).Select(g => g.First()).ToList();
            var now = items.GroupBy(i => i.Id).ToDictionary(g => g.Key, g => g.First().Since);
            bool same = now.Count == toasted.Count && now.All(kv => toasted.TryGetValue(kv.Key, out var s) && s == kv.Value);
            return (fresh, same ? null : now);
        }

        // equal cards that wrap: as many equal columns (8 px gaps) as fit at StatMinCard px each, the rest wrap to the next
        // row (8 px apart), so no card and no value meets another at any window width (each value also scales down inside
        // its own card, StatCard)
        const double StatMinCard = Tokens.CardMin;
        static Panel StatRow(params Border[] cards)
        {
            var g = new StatGrid();
            foreach (var c in cards) g.Children.Add(c);
            return g;
        }

        sealed class StatGrid : Panel
        {
            const double Gap = 8;
            // only the shown cards take a slot (Room (est.) hides with the Room-temp floor off, leaving no gap)
            List<UIElement> Shown() => InternalChildren.Cast<UIElement>().Where(e => e.Visibility != Visibility.Collapsed).ToList();
            // even wrap: as many columns as fit at card.min, then the fewest rows those need, then the fewest columns that
            // still hold every card in those rows (5 fit: one row; 3 or 4 fit: 3+2; 2 fit: 2+2+1), every card one width
            int Cols(double w)
            {
                int n = Shown().Count;
                if (n == 0 || double.IsInfinity(w)) return Math.Max(1, n);
                int fit = Math.Max(1, Math.Min(n, (int)Math.Floor((w + Gap) / (StatMinCard + Gap))));
                int rows = (n + fit - 1) / fit;
                return (n + rows - 1) / rows;
            }
            double[] RowHeights(int c)
            {
                // one height for every row (the tallest card), so a wrapped card is never shorter than the others
                var s = Shown(); int n = s.Count; var h = new double[Math.Max(1, (n + c - 1) / c)];
                double tall = s.Count > 0 ? s.Max(e => e.DesiredSize.Height) : 0;
                for (int i = 0; i < h.Length; i++) h[i] = tall;
                return h;
            }
            protected override Size MeasureOverride(Size avail)
            {
                int n = InternalChildren.Count; if (n == 0) return new Size(0, 0);
                int c = Cols(avail.Width);
                double cw = double.IsInfinity(avail.Width) ? double.PositiveInfinity : Math.Max(0, (avail.Width - Gap * (c - 1)) / c), maxW = 0;
                foreach (UIElement e in InternalChildren) { e.Measure(new Size(cw, double.PositiveInfinity)); maxW = Math.Max(maxW, e.DesiredSize.Width); }
                var rows = RowHeights(c);
                return new Size(double.IsInfinity(avail.Width) ? maxW * c + Gap * (c - 1) : avail.Width, rows.Sum() + Gap * (rows.Length - 1));
            }
            protected override Size ArrangeOverride(Size final)
            {
                var s = Shown(); int n = s.Count;
                foreach (UIElement e in InternalChildren) if (e.Visibility == Visibility.Collapsed) e.Arrange(new Rect(0, 0, 0, 0));
                if (n == 0) return final;
                int c = Cols(final.Width);
                // --close-trace: every arrange pass of every stat grid, with the page width of its phase
                LayoutTrace?.Add(new TracePass { phase = TracePhase, page = TracePage, cols = c, width = Math.Round(final.Width, 1), cards = n });
                double cw = Math.Max(0, (final.Width - Gap * (c - 1)) / c), y = 0;
                var rows = RowHeights(c);
                for (int i = 0; i < n; i++)
                {
                    int r = i / c, k = i % c;
                    if (k == 0 && r > 0) y += rows[r - 1] + Gap;
                    // a short last row is centred, so its cards never sit beside empty space on one side
                    int inRow = Math.Min(c, n - r * c);
                    double x0 = (c - inRow) * (cw + Gap) / 2;
                    s[i].Arrange(new Rect(x0 + k * (cw + Gap), y, cw, rows[r]));
                }
                return final;
            }
        }

        // a stat value: the number, then the unit at half size (12 px floor) in the secondary text colour; "-" has no unit
        static void SetStat(TextBlock t, string num, string unit)
        {
            t.Inlines.Clear();
            bool none = string.IsNullOrEmpty(num) || num == "-";
            t.Inlines.Add(new System.Windows.Documents.Run(none ? "-" : num));
            if (none || string.IsNullOrEmpty(unit)) return;
            var u = new System.Windows.Documents.Run(" " + unit) { FontSize = Math.Max(Tokens.TextDense, Math.Round(t.FontSize * 0.5)), FontWeight = FontWeights.Normal };
            u.SetResourceReference(System.Windows.Documents.TextElement.ForegroundProperty, "TextFillColorSecondaryBrush");
            t.Inlines.Add(u);
        }

        // a stat value's shown text (its runs): TextBlock.Text keeps the old value once the runs are set through Inlines
        static string StatText(TextBlock t) => string.Concat(t.Inlines.OfType<System.Windows.Documents.Run>().Select(r => r.Text));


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

        // --render: every shown settings and reactive number box (its x, its row's height, its label, the steppers inside it,
        // the range hint shown or not), each reactive switch, the panel (push or overlay) and which section shows, into
        // <png>.form.json for the form-grid and panel probes (app/DESIGN.md, Layout)
        void WriteFormBounds(FrameworkElement root, string path)
        {
            bool Shown(DependencyObject e)
            {
                if (!(e is Visual v) || !v.IsDescendantOf(root)) return false;
                for (var p = e; p != null; p = VisualTreeHelper.GetParent(p))
                    if (p is UIElement u && u.Visibility != Visibility.Visible) return false;
                return true;
            }
            double[] R(FrameworkElement e)
            {
                if (e == null || !Shown(e)) return null;
                var r = e.TransformToAncestor(root).TransformBounds(new Rect(0, 0, e.ActualWidth, e.ActualHeight));
                return new[] { Math.Round(r.X, 2), Math.Round(r.Y, 2), Math.Round(r.Width, 2), Math.Round(r.Height, 2) };
            }
            var all = sliders.Where(kv => kv.Value is NumberBox nb && !nb.Compact).Select(kv => (Key: kv.Key, Box: (NumberBox)kv.Value, Sub: false))
                .Concat(reNum.Select(kv => (Key: "$." + kv.Key, Box: kv.Value, Sub: true)))
                .Where(t => Shown(t.Box)).ToList();
            var boxes = all.Select(t =>
            {
                var row = VisualTreeHelper.GetParent(t.Box) as FrameworkElement;
                var lab = (row as Panel)?.Children.OfType<TextBlock>().FirstOrDefault();
                return new { key = t.Key, sub = t.Sub, box = R(t.Box), row = R(row), label = R(lab), spin = R(t.Box.SpinHost), hint = t.Box.HintShown, enabled = t.Box.IsEnabled };
            }).ToList();
            var o = new
            {
                open = settingsShown, mode = panelPush ? "push" : "overlay", panel = R(panelBorder), dash = R(dashView),
                sections = sections.Select((s, i) => new { key = SectionKeys[i], shown = Shown(s) }).ToArray(),
                // the segmented header: each segment shown or not, and whether it shows its word (else its glyph only)
                tabs = sectionBtns.Select((b, i) => new { key = SectionKeys[i], shown = b.Visibility == Visibility.Visible, word = b.Content is StackPanel st && st.Children.Count > 1 && st.Children[1].Visibility == Visibility.Visible, name = AutomationProperties.GetName(b), tip = b.ToolTip as string }).ToArray(),
                srcNote = (srcNoteRef as TextBlock)?.Text ?? "",
                boxes,
                switches = reSwitch.Where(kv => Shown(kv.Value)).Select(kv => new { key = kv.Key, box = R(kv.Value) }).ToList(),
            };
            File.WriteAllText(path, System.Text.Json.JsonSerializer.Serialize(o));
        }

        // --render: the bounds of every stat card, its label and its value (after any scale-down), relative to the page,
        // for the overlap probe; also the room group's caption
        void WriteStatBounds(FrameworkElement root, string path, int width)
        {
            double[] R(FrameworkElement e)
            {
                // an element of the view not drawn (the dashboard under --expand, Settings without it) is not under root
                if (!e.IsDescendantOf(root)) return new double[] { 0, 0, 0, 0 };
                var r = e.TransformToAncestor(root).TransformBounds(new Rect(0, 0, e.ActualWidth, e.ActualHeight));
                return new[] { Math.Round(r.X, 2), Math.Round(r.Y, 2), Math.Round(r.Width, 2), Math.Round(r.Height, 2) };
            }
            // a hidden card (Room (est.) while the Room-temp floor is off) is not on the page, so it is not listed
            bool shown(DependencyObject e)
            {
                if (e is Visual ve && !ve.IsDescendantOf(root)) return false;
                for (var p = e; p != null; p = VisualTreeHelper.GetParent(p))
                    if (p is UIElement u && u.Visibility != Visibility.Visible) return false;
                return true;
            }
            var stats = statCards.Where(s => shown(s.Card)).Select(s => new Dictionary<string, object>
            {
                ["name"] = s.Name, ["primary"] = s.Value.Tag is bool p && p, ["text"] = StatText(s.Value), ["fontSize"] = s.Value.FontSize,
                ["card"] = R(s.Card), ["label"] = R(s.Label), ["value"] = R(s.Value),
                ["icon"] = R(s.Icon), ["iconFont"] = s.Icon.FontFamily.Source, ["glyph"] = ((int)s.Icon.Text[0]).ToString("X4"),
                ["scale"] = s.Value.ActualWidth > 0 ? Math.Round(R(s.Value)[2] / s.Value.ActualWidth, 3) : 1.0,
                ["band"] = statBands.TryGetValue(s.Value, out var bd) ? bd.ToString().ToLowerInvariant() : "none",
                ["fg"] = s.Value.Foreground is System.Windows.Media.SolidColorBrush fb ? $"#{fb.Color.R:X2}{fb.Color.G:X2}{fb.Color.B:X2}" : "",
                ["cue"] = statCues.TryGetValue(s.Value, out var cu) ? cu.Text : "",
                ["cueBox"] = statCues.TryGetValue(s.Value, out var cb2) ? R(cb2) : null,
            }).ToList();
            bool capOn = shown(ambText);
            var o = new Dictionary<string, object> { ["width"] = width, ["rootWidth"] = Math.Round(root.ActualWidth, 2), ["stats"] = stats, ["caption"] = capOn ? R(ambText) : null, ["captionText"] = capOn ? ambText.Text : "" };
            File.WriteAllText(Path.GetFullPath(path), System.Text.Json.JsonSerializer.Serialize(o));
        }

        // the driver line and its button: Install CPU temp driver (missing), Update CPU temp driver (installed X, latest Y)
        // (older) or (installed version unknown, latest Y); no button when current or when the latest version is unknown
        void ShowDriver()
        {
            var s = driverState ?? PawnIo.Check(false);
            s.LhmCpu = LhmCpu();
            driverText.Text = s.Note;
            var act = s.Action;
            if (act.Length > 0)
            {
                SetIconContent(driverBtn, GlyphDownload, act); AutomationProperties.SetName(driverBtn, act);
                driverBtn.Visibility = Visibility.Visible;
            }
            else driverBtn.Visibility = Visibility.Collapsed;
            driverBtn.IsEnabled = !driverBusy;
        }

        // the CPU temp would come from LibreHardwareMonitor: the script reads it (lhm) or fell to GPU only, else (no source line
        // yet) the config names no older source (throttlestop, hwinfo); an older source that works means a missing driver is not GPU only
        bool LhmCpu()
        {
            var src = LastView?.Source;
            string pref = loadedTexts.TryGetValue("$.cpuSource", out var t) ? t : src?.Pref;
            return PawnIo.LhmCpuFrom(src?.Now, pref);
        }

        async Task CheckDriverLatest()
        {
            var s = await Task.Run(() => PawnIo.Check(true));
            if (driverBusy) return;
            driverState = s; ShowDriver();
        }

        // only a click runs the installer: latest release (https), download, signature must be Valid, then the Windows admin prompt
        async Task DriverClick()
        {
            if (driverBusy) return;
            driverBusy = true; driverBtn.IsEnabled = false;
            try
            {
                var s = driverState;
                if (s?.Latest == null || string.IsNullOrEmpty(s.Latest.AssetUrl))
                {
                    driverText.Text = "Checking the latest PawnIO release...";
                    s = await Task.Run(() => PawnIo.Check(true));
                    driverState = s;
                    if (s.Latest == null) { driverText.Text = s.Note; return; }
                }
                driverText.Text = "Downloading " + PawnIo.AssetName + " (official PawnIO installer, GitHub namazso/PawnIO.Setup)...";
                var prep = await PawnIo.PrepareAsync(s.Latest);
                if (prep.Error != null) { driverText.Text = prep.Error; return; }
                driverText.Text = "Signature valid, signer " + PawnIo.SignerCN + ". Windows asks for admin rights to install the driver...";
                var err = await PawnIo.RunElevatedAsync(prep.File);
                driverState = await Task.Run(() => PawnIo.Check(true));
                ShowDriver();
                driverText.Text = (err == null ? "Driver installed: turn the fan task off and on so the script reads the CPU temp. " : "Not installed: " + err + ". ") + driverState.Note;
            }
            catch (Exception e) { driverText.Text = "Driver install failed: " + e.Message + ". Nothing else was changed."; }
            finally { driverBusy = false; driverBtn.IsEnabled = true; }
        }

        // updates (GitHub Releases, the RecBox flow): UpdateService reads releases/latest at start and on the button; a newer release shows its version
        // and Update now (download, swap the exe folder and fan-curve.ps1 where it lives, restart); a release with no zip gets a status line only
        // v1.0.0 "dead button": the start check set the button disabled and wrote nothing until it ended, and it used the
        // download's HttpClient (5 minute timeout), so a slow or stalled releases/latest request left a greyed button next
        // to the plain "Version 1.0.0" line and a click did nothing. Now no check disables the button, every check writes
        // "Version <current> - checking..." at once (the current version is always on the line), a click during a running
        // check joins it, the check times out after UpdateService.CheckTimeoutSec (a watchdog ends it 20 s later whatever
        // the request does), and every outcome writes one line: "Version <current> - up to date", "Version <current> -
        // update available: v" with the Install button, or "Version <current> - could not check: <reason>".
        async Task CheckUpdates(bool manual)
        {
            UpdStatus(CheckingText);
            try
            {
                if (updateCheck == null || updateCheck.IsCompleted) updateCheck = UpdateService.CheckAsync();
                var check = updateCheck;
                if (await Task.WhenAny(check, Task.Delay(TimeSpan.FromSeconds(UpdateService.CheckTimeoutSec + 20))) != check)
                {
                    if (updateCheck == check) updateCheck = null;
                    throw new TimeoutException();
                }
                var r = await check;
                if (r.Version == null) throw new InvalidDataException("the latest release names no version (tag " + (r.Tag.Length > 0 ? r.Tag : "none") + ")");
                if (UpdateService.IsNewer(r))
                {
                    pendingUpdate = r;
                    installBtn.Visibility = Visibility.Visible;
                    installBtn.ToolTip = !string.IsNullOrEmpty(r.AssetUrl) ? "Download the release zip, swap the app folder and fan-curve.ps1 where it lives, and restart the app"
                        : "This release has no auto-fan-curve zip: Install only says so on the status line";
                    AutomationProperties.SetName(installBtn, "Install " + r.Version);
                    UpdStatus($"Version {UpdateService.Current} - update available: {r.Version}");
                }
                else
                {
                    pendingUpdate = null; installBtn.Visibility = Visibility.Collapsed;
                    UpdStatus($"Version {UpdateService.Current} - up to date");
                }
            }
            catch (Exception e) { UpdStatus($"Version {UpdateService.Current} - could not check: " + UpdateService.Reason(e)); }
        }

        static string CheckingText => $"Version {UpdateService.Current} - checking...";

        // the update status line (and, for --update-ui, the trail of every text it showed); a write from off the UI thread
        // goes through the dispatcher, never a throw that leaves the old text on the line
        void UpdStatus(string s)
        {
            if (!Dispatcher.CheckAccess()) { Dispatcher.BeginInvoke(new Action(() => UpdStatus(s))); return; }
            updateText.Text = swapNote == null || s.EndsWith(swapNote) ? s : s + ". " + swapNote; updateTrail?.Add(s);
        }

        // a start check posted to the dispatcher: it runs once the dispatcher pumps (app.Run), with the UI synchronization
        // context, so every await in it resumes on the UI thread
        void PostCheck(Func<Task> check) => Dispatcher.BeginInvoke(System.Windows.Threading.DispatcherPriority.Background, new Action(() => _ = check()));

        // the Settings panel (app/DESIGN.md, Layout; Z-22, K-1, A-8): false = closed, true = open on the right. The dashboard
        // always stays visible: the panel pushes it when the page keeps dash.min beside the panel (the window first widens by
        // the panel when the work area has room), else it overlays the dashboard over a scrim; it slides in over motion.panel
        void ShowView(bool settings)
        {
            // "mode" changed in the file since it was read: its group comes or goes when Settings opens (never over unsaved edits)
            if (settings && !settingsShown && loaded.Count > 0 && loadError == null && targetShown != TargetModeOn(cfgPath) && Changed().Count == 0 && !HeadersDirty) LoadConfig();
            settingsShown = settings;
            if (dashView == null || settingsView == null || panelBorder == null) return;
            if (headless && RenderWidth <= 0)
            {
                // headless checks with no render width (--ui-probe, --smoke, --update-ui) drive the Settings controls at the
                // page width: the panel spans the page over the dashboard
                Grid.SetColumn(panelBorder, 0); Grid.SetColumnSpan(panelBorder, 2); panelBorder.Width = double.NaN;
                panelBorder.HorizontalAlignment = HorizontalAlignment.Stretch; panelBorder.BorderThickness = new Thickness(0);
                panelBorder.Visibility = settings ? Visibility.Visible : Visibility.Collapsed;
                PaintPanel(renderDark ?? WindowThemeDark());
                return;
            }
            if (settings)
            {
                if (!headless && IsLoaded && WindowState == WindowState.Normal && widened == 0)
                {
                    double w = viewsGrid.ActualWidth, p0 = PanelWidth(w), add = PanelWidth(w + p0);
                    if (w - p0 < Tokens.DashMin && Left + ActualWidth + add <= SystemParameters.WorkArea.Right) { widened = add; Width = ActualWidth + add; }
                }
                LayoutPanel();
                panelBorder.Visibility = Visibility.Visible;
                if (!headless && IsLoaded) Slide(true);
                if (IsLoaded) backBtn.Focus();
            }
            else
            {
                // the panel leaves the dashboard's column before the window gives back the width it added: a pushed panel
                // kept its Auto column through the slide-out, so the shrunk window left the dashboard about 280 px for
                // the length of the slide (the stat cards in one column); it slides out over the full-width dashboard
                UndockPanel();
                if (widened > 0) { Width = Math.Max(MinWidth, ActualWidth - widened); widened = 0; }
                if (!headless && IsLoaded) Slide(false);
                else if (!RenderSlide) EndClose();
                if (IsLoaded) settingsBtn.Focus();
            }
        }

        // closing: the panel takes the overlay slot (both columns, right-aligned, its width kept), so the Auto column
        // holds nothing and the dashboard gets the whole page on the first layout pass
        void UndockPanel()
        {
            Grid.SetColumn(panelBorder, 0); Grid.SetColumnSpan(panelBorder, 2);
            if (!double.IsNaN(panelBorder.Width)) panelBorder.HorizontalAlignment = HorizontalAlignment.Right;
        }

        // the end of the slide-out (or a close with no slide): the panel and the scrim hide
        void EndClose()
        {
            panelBorder.Visibility = Visibility.Collapsed; scrim.Visibility = Visibility.Collapsed;
        }

        // panel width (Z-22): 40% of the page, never under panel.min or over panel.max
        static double PanelWidth(double w) => Math.Max(Tokens.PanelMin, Math.Min(Tokens.PanelMax, Math.Round(w * Tokens.PanelShare)));

        // push when the dashboard keeps dash.min beside the panel, else overlay (scrim and elevation, A-8: on the overlay only)
        void LayoutPanel()
        {
            if (panelBorder == null || (headless && RenderWidth <= 0)) return;
            double w = headless ? RenderWidth : viewsGrid.ActualWidth;
            if (w <= 0) w = Width;
            double p = PanelWidth(w);
            panelPush = w - p >= Tokens.DashMin;
            panelBorder.Width = p; panelBorder.HorizontalAlignment = HorizontalAlignment.Right;
            panelBorder.BorderThickness = new Thickness(1, 0, 0, 0);
            Grid.SetColumn(panelBorder, panelPush ? 1 : 0); Grid.SetColumnSpan(panelBorder, panelPush ? 1 : 2);
            panelBorder.Effect = panelPush ? null : new System.Windows.Media.Effects.DropShadowEffect { BlurRadius = Tokens.S6, ShadowDepth = 0, Opacity = 0.3 };
            scrim.Visibility = settingsShown && !panelPush && !headless ? Visibility.Visible : Visibility.Collapsed;
            PaintPanel(renderDark ?? WindowThemeDark());
        }

        // the panel fill, one layer above the page (Tokens.PanelDark / PanelLight); --render calls it after its theme is set
        public void PaintPanel(bool dark)
        {
            if (panelBorder != null) panelBorder.Background = new SolidColorBrush(dark ? Tokens.PanelDark : Tokens.PanelLight);
        }

        // K-1: slide in from the right over motion.panel, ease-out; reduced motion (Windows animations off): fade only
        void Slide(bool open)
        {
            double p = panelBorder.Width > 0 ? panelBorder.Width : Tokens.PanelMin;
            var ms = TimeSpan.FromMilliseconds(Tokens.MotionPanelMs);
            var ease = new System.Windows.Media.Animation.CubicEase { EasingMode = System.Windows.Media.Animation.EasingMode.EaseOut };
            if (SystemParameters.ClientAreaAnimation)
                panelSlide.BeginAnimation(TranslateTransform.XProperty, new System.Windows.Media.Animation.DoubleAnimation(open ? p : 0, open ? 0 : p, ms) { EasingFunction = ease });
            else { panelSlide.BeginAnimation(TranslateTransform.XProperty, null); panelSlide.X = 0; }
            var fade = new System.Windows.Media.Animation.DoubleAnimation(open ? 0 : 1, open ? 1 : 0, ms) { EasingFunction = ease };
            if (!open) fade.Completed += (s, e) => { if (!settingsShown) EndClose(); };
            panelBorder.BeginAnimation(OpacityProperty, fade);
        }

        // one section of the panel at a time (segmented header); -1 = every section (headless checks with no --section)
        void ShowSection(int i)
        {
            // the Fans section is gone where the fan task never runs per-header control (FansOff): Curve instead
            int fi = Array.IndexOf(SectionKeys, "fans");
            if (fansOff && i == fi) i = 0;
            curSection = i;
            for (int k = 0; k < sections.Count && k < sectionBtns.Count; k++)
            {
                sections[k].Visibility = (i < 0 || k == i) && !(fansOff && k == fi) ? Visibility.Visible : Visibility.Collapsed;
                var b = sectionBtns[k];
                if (k == i) { b.SetResourceReference(Control.BorderBrushProperty, "TextFillColorPrimaryBrush"); b.SetResourceReference(Control.BackgroundProperty, "SubtleFillColorSecondaryBrush"); }
                else { b.BorderBrush = System.Windows.Media.Brushes.Transparent; b.Background = System.Windows.Media.Brushes.Transparent; }
            }
        }

        // the segmented header fits at every panel width (320 px and up): when one word is wider than its segment, every
        // segment shows its glyph only (the word stays its tooltip and accessible name); the words come back once all fit.
        // A segment's room is its content slot, so it does not change with what the segment shows (no flip-flop)
        void FitSectionLabels()
        {
            var shown = sectionBtns.Where(b => b.Visibility == Visibility.Visible).ToList();
            if (shown.Count == 0) return;
            bool fit = true;
            foreach (var b in shown)
            {
                if (!(b.Content is StackPanel st) || st.Children.Count < 2 || !(st.Children[1] is TextBlock w)) return;
                if (!(VisualTreeHelper.GetParent(st) is FrameworkElement cp)) return;   // not templated yet
                double room = System.Windows.Controls.Primitives.LayoutInformation.GetLayoutSlot(cp).Width - cp.Margin.Left - cp.Margin.Right;
                if (room <= 0) return;
                var ft = new FormattedText(w.Text, CultureInfo.CurrentUICulture, w.FlowDirection, new Typeface(w.FontFamily, w.FontStyle, w.FontWeight, w.FontStretch), w.FontSize, Brushes.Black, VisualTreeHelper.GetDpi(w).PixelsPerDip);
                // 1 px spare: the clip check (ClipReport) measures at the render dpi
                if (ft.WidthIncludingTrailingWhitespace > room - 1) { fit = false; break; }
            }
            var vis = fit ? Visibility.Visible : Visibility.Collapsed;
            foreach (var b in sectionBtns)
                if (b.Content is StackPanel st && st.Children.Count > 1 && st.Children[1].Visibility != vis) st.Children[1].Visibility = vis;
        }

        // Mica backdrop (Windows 11 22H2 and later: DWMWA_SYSTEMBACKDROP_TYPE 38 = 2) on the frame and title bar; the page keeps
        // its opaque theme fill so every text stays at 4.5:1; older Windows ignores it
        [System.Runtime.InteropServices.DllImport("dwmapi.dll", EntryPoint = "DwmSetWindowAttribute")]
        static extern int DwmSetAttr(IntPtr hwnd, int attr, ref int value, int size);
        void UseMica()
        {
            try { int v = 2; DwmSetAttr(new System.Windows.Interop.WindowInteropHelper(this).Handle, 38, ref v, sizeof(int)); } catch { }
        }

        // Check for updates: always a fresh check (the Install button acts on a found release)
        Task UpdateClick() => CheckUpdates(true);

        async Task InstallClick()
        {
            if (pendingUpdate == null) { await CheckUpdates(true); return; }
            // the app never opens a browser (owner): a release with no auto-fan-curve zip gets a status-line message only
            if (string.IsNullOrEmpty(pendingUpdate.AssetUrl)) { UpdStatus($"Version {UpdateService.Current} - update available: {pendingUpdate.Version}, but the release has no auto-fan-curve zip to install"); return; }
            installBtn.IsEnabled = false;
            try
            {
                var err = await UpdateService.DownloadAndSwapAsync(pendingUpdate, new Progress<string>(m => UpdStatus(m)), ActionDone);
                if (err != null) { UpdStatus("Update failed: " + err); updating = false; installBtn.IsEnabled = true; return; }
                ExitApp();
            }
            catch (Exception e) { UpdStatus("Update failed: " + UpdateService.Reason(e)); updating = false; installBtn.IsEnabled = true; }
        }

        // v1.2.5: the swap waits 60 s for the app to end, and the app does not end while the fan task is being turned on, off or
        // restarted: so that finishes first, and from then on no new one starts. false = the app is closing
        bool updating;
        async Task<bool> ActionDone()
        {
            if (actionBusy) UpdStatus("Downloaded. The update goes on once the fan task is done turning on, off or restarting...");
            while (actionBusy && !exiting) await Task.Delay(200);
            updating = !exiting;
            return updating;
        }

        // --process-test: the swap starts only after a running task action, and no action starts after it. A zip served on this
        // PC, no real swap; the _update folder it makes beside the test's exe is removed when it was not there before
        internal static void UpdateWaitTest(string cfg, string dir, Action<bool, string> check)
        {
            var disp = System.Windows.Threading.Dispatcher.CurrentDispatcher;
            System.Threading.SynchronizationContext.SetSynchronizationContext(new System.Windows.Threading.DispatcherSynchronizationContext(disp));
            void Pump(Func<bool> until, int ms)
            {
                for (var sw = System.Diagnostics.Stopwatch.StartNew(); sw.ElapsedMilliseconds < ms && !until(); System.Threading.Thread.Sleep(10))
                {
                    var f = new System.Windows.Threading.DispatcherFrame();
                    disp.BeginInvoke(System.Windows.Threading.DispatcherPriority.Background, new Action(() => f.Continue = false));
                    System.Windows.Threading.Dispatcher.PushFrame(f);
                }
            }
            var pack = Path.Combine(dir, "pack"); Directory.CreateDirectory(pack); File.WriteAllText(Path.Combine(pack, "FanCurveApp.exe"), "x");
            var zip = Path.Combine(dir, "a.zip"); System.IO.Compression.ZipFile.CreateFromDirectory(pack, zip);
            var bytes = File.ReadAllBytes(zip);
            var srv = new System.Net.Sockets.TcpListener(System.Net.IPAddress.Loopback, 0); srv.Start();
            var serve = Task.Run(async () =>
            {
                using (var c = await srv.AcceptTcpClientAsync())
                using (var s = c.GetStream())
                {
                    await s.ReadAsync(new byte[8192]);
                    await s.WriteAsync(System.Text.Encoding.ASCII.GetBytes("HTTP/1.1 200 OK\r\nContent-Length: " + bytes.Length + "\r\nConnection: close\r\n\r\n"));
                    await s.WriteAsync(bytes);
                }
            });
            var upd = Path.Combine(UpdateService.InstallDir(), "_update"); bool had = Directory.Exists(upd);
            var real = UpdateService.StartSwap; int swaps = 0, acts = 0;
            var w = new MainWindow(cfg, true, false) { updateTrail = new List<string>() };
            try
            {
                UpdateService.StartSwap = psi => swaps++;
                using (var gate = new System.Threading.ManualResetEventSlim())
                {
                    var act = w.RunAction(() => { gate.Wait(30000); return new TaskState { State = "Running" }; }, null);
                    var rel = new UpdateService.Release { Tag = "v9.9.9", AssetName = "auto-fan-curve-9.9.9.zip", AssetUrl = "http://127.0.0.1:" + ((System.Net.IPEndPoint)srv.LocalEndpoint).Port + "/a.zip" };
                    var up = UpdateService.DownloadAndSwapAsync(rel, null, w.ActionDone);
                    Pump(() => up.IsCompleted || w.updateTrail.Count > 0, 20000); Pump(() => up.IsCompleted, 1000);
                    check(!up.IsCompleted && swaps == 0 && w.updateTrail.Count == 1, "Update now while the fan task is being restarted: downloaded, the swap waits and the app says so (swaps " + swaps + ", \"" + string.Join("|", w.updateTrail) + "\")");
                    gate.Set(); Pump(() => up.IsCompleted, 10000);
                    check(act.IsCompleted && up.IsCompleted && up.Result == null && swaps == 1, "the task action is done: the swap starts, once (swaps " + swaps + ")");
                }
                var late = w.RunAction(() => { acts++; return new TaskState { State = "Running" }; }, null); Pump(() => late.IsCompleted, 3000);
                check(acts == 0, "after the swap started no task action starts");
            }
            finally
            {
                UpdateService.StartSwap = real; srv.Stop(); w.Close();
                if (!had) try { Directory.Delete(upd, true); } catch { }
            }
        }

        // one column, read top to bottom: the live status hero, the curve card (chart, a compact point table, presets
        // folded in a small Expander), then settings and the CPU watch log folded into Expanders (closed by default)
        // around the one-line app row (Start with Windows); the page stays under 1600 px tall at 640 and 960 px wide;
        // Save and Revert sit in a bar under the scrolling page so they stay in reach; the bar shows only while
        // there is an unsaved change, a validation error or a task action error (see Validate), collapsed otherwise
        UIElement BuildUi()
        {
            // dashboard plus a Settings side panel (app/DESIGN.md, Layout): dash = the stat cards and the curve chart only, plus
            // the round power toggle; root = the panel with every other control, one section at a time. Settings opens it, Back or Esc closes it.
            var dash = new StackPanel { Margin = new Thickness(Tokens.S6, Tokens.S5, Tokens.S6, Tokens.S6) };
            var dashHead = new Grid { Margin = new Thickness(0, 0, 0, Tokens.S4) };
            dashHead.ColumnDefinitions.Add(new ColumnDefinition());
            dashHead.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            dashHead.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            dashHead.Children.Add(new TextBlock { Text = "Fan curve", FontSize = Tokens.TextTitle, FontWeight = FontWeights.SemiBold, VerticalAlignment = VerticalAlignment.Center, TextTrimming = TextTrimming.CharacterEllipsis });
            SetIconContent(settingsBtn, Tokens.GlyphSettings, "Settings"); settingsBtn.Padding = Tokens.PadButton; settingsBtn.VerticalAlignment = VerticalAlignment.Center;
            settingsBtn.ToolTip = "Task on/off, curve points and presets, settings, CPU temp driver, location, updates and logs";
            settingsBtn.Click += (s, e) => ShowView(!settingsShown);
            Grid.SetColumn(settingsBtn, 2);
            dashHead.Children.Add(settingsBtn);
            dash.Children.Add(dashHead);

            // the panel is compact (G-3): 16 px page margin against the dashboard's 24
            var root = new StackPanel { Margin = new Thickness(Tokens.S4, Tokens.S4, Tokens.S4, Tokens.S4) };
            var setHead = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 0, 0, Tokens.S1) };
            SetIconContent(backBtn, Tokens.GlyphBack, "Back"); backBtn.Padding = Tokens.PadButton; backBtn.VerticalAlignment = VerticalAlignment.Center; backBtn.Margin = new Thickness(0, 0, Tokens.S3, 0);
            backBtn.ToolTip = "Back to the dashboard (Esc)";
            backBtn.Click += (s, e) => ShowView(false);
            setHead.Children.Add(backBtn);
            setHead.Children.Add(new TextBlock { Text = "Settings", FontSize = Tokens.TextTitle, FontWeight = FontWeights.SemiBold, VerticalAlignment = VerticalAlignment.Center });
            root.Children.Add(setHead);
            var lede = Small(); lede.Text = "The fan script follows the curve on the dashboard. Edit it here, then Save."; lede.Margin = new Thickness(0, 0, 0, Tokens.S4);
            root.Children.Add(lede);

            // live status: the task line (the toggle itself sits on the dashboard header as the round power button),
            // then CPU, GPU and fan as the largest numbers on the page, and the CPU source
            var head = new Grid { Margin = new Thickness(0, 0, 0, Tokens.S4) };
            head.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            head.ColumnDefinitions.Add(new ColumnDefinition());
            head.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            stateDot.Margin = new Thickness(0, 0, Tokens.S2, 0); stateDot.VerticalAlignment = VerticalAlignment.Center;
            stateDot.SetResourceReference(SH.Shape.FillProperty, "ControlStrongFillColorDefaultBrush");
            pillText.Text = "Reading"; pillText.FontSize = Tokens.TextBody; pillText.FontWeight = FontWeights.SemiBold; pillText.VerticalAlignment = VerticalAlignment.Center;
            var pillRow = new StackPanel { Orientation = Orientation.Horizontal };
            pillRow.Children.Add(stateDot); pillRow.Children.Add(pillText);
            pill.Child = pillRow; pill.CornerRadius = new CornerRadius(Tokens.RadiusPill); pill.Padding = new Thickness(Tokens.S3, Tokens.S1, Tokens.S3, Tokens.S1); pill.BorderThickness = new Thickness(Tokens.Hairline);
            pill.VerticalAlignment = VerticalAlignment.Center; pill.Margin = new Thickness(0, 0, Tokens.S3, 0);
            pill.SetResourceReference(Border.BackgroundProperty, "SubtleFillColorSecondaryBrush");
            pill.SetResourceReference(Border.BorderBrushProperty, "ControlStrokeColorDefaultBrush");
            stateText.FontSize = Tokens.TextBody; stateText.Text = "Reading task state"; stateText.TextWrapping = TextWrapping.Wrap;
            stateText.VerticalAlignment = VerticalAlignment.Center; stateText.Margin = new Thickness(0, 0, Tokens.S4, 0);
            Grid.SetColumn(stateText, 1);
            // owner steer 2026-12-10: one round icon-only power toggle on the dashboard header replaces Turn on / Turn off,
            // the On pill and the state sentence (SLEEK-PLAYBOOK SL-1, SL-5; the tooltip and name carry the state, I-10).
            // On: accent ring and glow; off: neutral outline; Tokens.MotionStateMs (150 ms) on the change. stateText still
            // holds the full state for the tooltip and the tray; pill is no longer drawn.
            toggleBtn.Template = (ControlTemplate)System.Windows.Markup.XamlReader.Parse(
                "<ControlTemplate xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation' TargetType='Button'><ContentPresenter/></ControlTemplate>");
            var pwGrid = new Grid { Width = Tokens.PowerSize, Height = Tokens.PowerSize, Background = System.Windows.Media.Brushes.Transparent };
            powerRing.StrokeThickness = Tokens.PowerRing;
            powerRing.SetResourceReference(SH.Shape.StrokeProperty, "ControlStrongStrokeColorDefaultBrush");
            powerRing.SetResourceReference(SH.Shape.FillProperty, "SubtleFillColorTransparentBrush");
            powerGlyph.Text = GlyphPower; powerGlyph.FontFamily = IconFont; powerGlyph.FontSize = Tokens.PowerGlyph;
            powerGlyph.HorizontalAlignment = HorizontalAlignment.Center; powerGlyph.VerticalAlignment = VerticalAlignment.Center;
            powerGlyph.SetResourceReference(TextBlock.ForegroundProperty, "TextFillColorSecondaryBrush");
            powerGlow.BlurRadius = Tokens.S5; powerGlow.ShadowDepth = 0; powerGlow.Opacity = 0; powerRing.Effect = powerGlow;
            pwGrid.Children.Add(powerRing); pwGrid.Children.Add(powerGlyph);
            toggleBtn.Content = pwGrid; toggleBtn.Cursor = Cursors.Hand; toggleBtn.Focusable = true;
            toggleBtn.ToolTip = "Fan task: reading state"; AutomationProperties.SetName(toggleBtn, "Fan task: reading state");
            toggleBtn.VerticalAlignment = VerticalAlignment.Center; toggleBtn.IsEnabled = false;
            toggleBtn.Margin = new Thickness(Tokens.S3, 0, Tokens.S3, 0);
            toggleBtn.Click += async (s, e) => await SetTask(!task.Running);
            Grid.SetColumn(toggleBtn, 1);
            dashHead.Children.Add(toggleBtn);

            // first run (no location yet): one question, the city for the room-temp floor; the fan backend is detected
            var frText = new TextBlock { Text = "First run: the script detects the fan backend and the sensors itself. Pick your city so the outdoor temp sets your room-temp estimate, or skip it (the floor then uses your room temp alone).", TextWrapping = TextWrapping.Wrap, FontSize = Tokens.TextBody };
            var frBtn = new Button { Padding = Tokens.PadButton, HorizontalAlignment = HorizontalAlignment.Left, Margin = new Thickness(0, Tokens.S2, 0, 0) };
            SetIconContent(frBtn, GlyphPin, "Set location");
            frBtn.Click += (s, e) => { if (settingsEx != null) { settingsEx.IsExpanded = true; settingsEx.BringIntoView(); } citySearch.Focus(); };
            firstRunBox.Children.Add(frText); firstRunBox.Children.Add(frBtn);

            // the stat cards: CPU, GPU, CPU power (package watts, when the fan task reports it) and Fan lead (the
            // primary row, larger numbers); Room (est.) (the indoor estimate that sets the floor) is its own group with its
            // detail caption (how the outdoor temp sets it, v1.2.3); equal wrapping columns (StatRow), so nothing overlaps at any width
            var cpuM = StatCard("CPU", GlyphCpu, cpuText, true);
            var gpuM = StatCard("GPU", GlyphGpu, gpuText, true);
            // v1.2.2: the CPU clock under the CPU card's cue (fan-status.json / fan-auto.json cpuMHz, cpuMaxMHz), hidden with no reading
            if (cpuM.Child is StackPanel cpuStack)
            {
                // v1.2.5: the number the Profile card's "Keep CPU under" holds, on the gauge it is about
                cpuKeepText.FontSize = Tokens.TextCue; cpuKeepText.TextWrapping = TextWrapping.Wrap; cpuKeepText.TextAlignment = TextAlignment.Center;
                cpuKeepText.HorizontalAlignment = HorizontalAlignment.Center; cpuKeepText.Margin = new Thickness(0, Tokens.S0, 0, 0); cpuKeepText.Visibility = Visibility.Collapsed;
                System.Windows.Documents.Typography.SetNumeralAlignment(cpuKeepText, FontNumeralAlignment.Tabular);
                cpuKeepText.SetResourceReference(TextBlock.ForegroundProperty, "TextFillColorSecondaryBrush");
                AutomationProperties.SetName(cpuKeepText, "CPU target");
                cpuStack.Children.Add(cpuKeepText); cpuStack.Children.Add(clockText);
            }
            var powerM = StatCard("CPU power", GlyphPowerW, powerText, true);
            ToolTipService.SetToolTip(powerM, PowerTip(null, null));
            powerCard = powerM; powerM.Visibility = Visibility.Collapsed;
            var fanM = StatCard("Fan", GlyphFan, rpmText, true);
            legacyFanCard = fanM;
            var roomM = StatCard("Room (est.)", GlyphRoom, roomText, false);
            // all five in one even grid (StatGrid): Room is the same card and dial size as the others and hides with
            // ambGroup (the Room-temp floor off) without leaving a gap; its detail caption (ambGroup) is in Settings
            roomM.SetBinding(VisibilityProperty, new System.Windows.Data.Binding("Visibility") { Source = ambGroup });
            var primary = StatRow(cpuM, gpuM, powerM, fanM, roomM);
            primary.Margin = new Thickness(0, 0, 0, Tokens.S4);
            ToolTipService.SetToolTip(roomM, "Room (est.): the indoor estimate the Room-temp floor uses (the script logs it as ambient=indoor X C), from the Open-Meteo outdoor temp: outdoor + roomRiseC (default 4 °C: no heating, a closed room sits a little over a cold outdoor temp), at most your AC temp roomTempC (default 24 °C): outdoor 16 °C gives 20 °C, 30 or 35 °C gives 24 °C. No fresh outdoor temp, or roomTempFixed true = roomTempC. Orange above 30 °C.");
            ambText.SetResourceReference(TextBlock.ForegroundProperty, "TextFillColorSecondaryBrush");
            ambText.Margin = new Thickness(0, Tokens.S1, 0, 0);
            ambGroup.Children.Add(ambText);
            SetStat(cpuText, "-", ""); SetStat(gpuText, "-", ""); SetStat(powerText, "-", ""); SetStat(rpmText, "-", ""); SetStat(roomText, "-", "");

            // the fan backend (or monitor-only) and, under the CPU source line, the CPU temp driver (PawnIO): its state and,
            // when it is missing or older than the latest release, Install / Update CPU temp driver (the only way it runs)
            driverText.SetResourceReference(TextBlock.ForegroundProperty, "TextFillColorPrimaryBrush");
            SetIconContent(driverBtn, GlyphDownload, "Install CPU temp driver");
            driverBtn.Padding = new Thickness(Tokens.S3, Tokens.S1, Tokens.S3, Tokens.S1); driverBtn.Margin = new Thickness(0, Tokens.S2, 0, 0);
            driverBtn.HorizontalAlignment = HorizontalAlignment.Left; driverBtn.Visibility = Visibility.Collapsed;
            driverBtn.Click += async (s, e) => await DriverClick();
            var driverBox = new StackPanel { Margin = new Thickness(0, Tokens.S1, 0, 0) };
            driverBox.Children.Add(driverText); driverBox.Children.Add(driverBtn);
            fanCtlText.Margin = new Thickness(0, Tokens.S2, 0, 0);
            var liveBox = new StackPanel();
            liveBox.Children.Add(firstRunBox); liveBox.Children.Add(ambGroup);
            liveBox.Children.Add(fanCtlText); liveBox.Children.Add(sourceText); liveBox.Children.Add(driverBox); liveBox.Children.Add(metaText); liveBox.Children.Add(lastText);
            var hero = Card("Now", liveBox, "From fan-curve.log and ambient.json, refreshed every 3 seconds. The script logs when it changes the fan.");
            hero.Padding = new Thickness(Tokens.S5);
            root.Children.Add(hero);
            // v1.2.2: the cooling health banner over the stat cards, shown only while the fan task reports a warning
            dash.Children.Add(BuildHealthBar());
            dash.Children.Add(primary);
            // v1.2.0: the fan profile (Auto / Quiet / Balanced / Cool / Game / your own), what runs and why, learning
            dash.Children.Add(BuildProfileCard());
            // v1.1.0: every board fan header and the pump (rpm, role, percent set, source temp) and every temp, from fan-status.json
            dash.Children.Add(BuildFansCards());

            // the curve editor, the centrepiece: temp against fan speed drawn from the points below, the live temp marked
            chart.Margin = new Thickness(0, 0, 0, Tokens.S4); chart.Height = 260;
            chart.SizeChanged += (s, e) => DrawChart();
            AutomationProperties.SetName(chart, "Curve chart: fan rpm by temperature");
            // drag a point to move it, double-click to add one, right-click to remove one; the table below edits the same points
            AutomationProperties.SetHelpText(chart, "Drag a point to move it, double-click to add one, right-click to remove one. The table below edits the same points with the keyboard.");
            chart.ToolTip = "Drag a point to move it, double-click to add one, right-click to remove one";
            if (chart.Background == null) chart.Background = Brushes.Transparent;
            chart.MouseLeftButtonDown += ChartDown; chart.MouseMove += ChartMove; chart.MouseLeftButtonUp += ChartUp;
            chart.LostMouseCapture += (o, e) => dragIndex = -1;
            chart.MouseRightButtonUp += ChartRight;
            // the chart and its why line are the dashboard's; the point table, Add point and presets are in Settings
            var chartBox = new StackPanel();
            chartBox.Children.Add(chart);
            AutomationProperties.SetName(whyText, "Why the fan differs from the curve");
            chartBox.Children.Add(whyText);
            // few words on the dashboard (D-1, owner): no note under the chart; the editing hint is the card's tooltip
            var chartCardEl = Card("Curve chart", chartBox);
            legacyChartCard = chartCardEl;
            ToolTipService.SetToolTip(chartCardEl, "Drag a point to move it, double-click to add a point, right-click to remove it; Save keeps the change.");
            dash.Children.Add(chartCardEl);
            var curveBox = new StackPanel();
            curveBox.Children.Add(curvePanel);
            SetIconContent(addPointBtn, GlyphAdd, "Add point"); addPointBtn.Padding = Tokens.PadButton; addPointBtn.Margin = new Thickness(0, Tokens.S2, 0, 0);
            addPointBtn.HorizontalAlignment = HorizontalAlignment.Left;
            addPointBtn.Click += (s, e) => AddPoint();
            curveBox.Children.Add(addPointBtn);
            // presets: each control group has a visible label above it; the name box also shows a placeholder until typed in
            var presetRow = new WrapPanel { Margin = new Thickness(0, Tokens.S2, 0, 0) };
            presetBox.MinWidth = 160; presetBox.Margin = new Thickness(0, 0, Tokens.S2, 0); AutomationProperties.SetName(presetBox, "Preset");
            SetIconContent(loadPresetBtn, GlyphOpen, "Load preset"); loadPresetBtn.Padding = Tokens.PadButton;
            loadPresetBtn.Click += (s, e) => LoadPreset();
            var loadRow = new StackPanel { Orientation = Orientation.Horizontal };
            loadRow.Children.Add(presetBox); loadRow.Children.Add(loadPresetBtn);
            presetRow.Children.Add(Labelled("Preset", presetBox, loadRow));
            presetName.MinWidth = 160; presetName.VerticalContentAlignment = VerticalAlignment.Center;
            AutomationProperties.SetName(presetName, "New preset name");
            var presetHint = new TextBlock { Text = "e.g. Quiet desk", FontSize = Tokens.TextBody, IsHitTestVisible = false, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(Tokens.S3, 0, Tokens.S2, 0) };
            presetHint.SetResourceReference(TextBlock.ForegroundProperty, "TextFillColorSecondaryBrush");
            presetName.TextChanged += (s, e) => presetHint.Visibility = presetName.Text.Length == 0 ? Visibility.Visible : Visibility.Collapsed;
            var nameHost = new Grid { Margin = new Thickness(0, 0, Tokens.S2, 0) };
            nameHost.Children.Add(presetName); nameHost.Children.Add(presetHint);
            SetIconContent(savePresetBtn, GlyphSave, "Save as preset"); savePresetBtn.Padding = Tokens.PadButton;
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
                Header = IconLabel(SectionGlyph("Presets"), "Presets", "header", Tokens.TextBody, true),
                Content = presetBody, IsExpanded = false, HorizontalAlignment = HorizontalAlignment.Stretch,
                HorizontalContentAlignment = HorizontalAlignment.Stretch, Margin = new Thickness(0, Tokens.S3, 0, 0)
            };
            curveBox.Children.Add(QuickPresetRow()); curveBox.Children.Add(presetsEx); curveBox.Children.Add(presetText);
            var curveCardEl = Card("Curve", curveBox, "Fan speed by temperature (the hotter of CPU and GPU, averaged). 2 to 16 points; each point needs a higher temp than the one before, the fan never drops as temp rises and stays inside min to max fan.");
            root.Children.Add(curveCardEl);

            var settingsBox = new StackPanel();
            // CPU temp source: label above a full-width combo with short item labels, so the closed combo shows its whole text at 480 px
            // shown only when fan-curve.json names an older CPU source: LibreHardwareMonitor is the one choice the window offers
            // one short line (owner): the built-in source is the recommended one and needs the driver
            var srcNote = Small(); srcNote.Text = "Recommended: LibreHardwareMonitor (built in), needs the CPU temp driver."; srcNote.Margin = new Thickness(0, Tokens.S1, 0, Tokens.S3);
            cpuSourceBox.HorizontalAlignment = HorizontalAlignment.Stretch; AutomationProperties.SetName(cpuSourceBox, "CPU temp source");
            cpuSourceBox.SelectionChanged += (s, e) => { if (!building) Validate(); };
            var srcBlock = Labelled("CPU temp source", cpuSourceBox, cpuSourceBox); srcBlock.Margin = new Thickness(0);
            settingsBox.Children.Add(srcBlock); settingsBox.Children.Add(srcNote);
            srcBlockRef = srcBlock; srcNoteRef = srcNote;
            srcBlock.Visibility = Visibility.Collapsed; srcNote.Visibility = Visibility.Collapsed;
            settingsBox.Children.Add(settingsPanel);
            // the reactive rows and the location block sit under their Settings group headers (LoadConfig places them)
            var locBlock = BuildReactiveUi();
            if (!reGroupRows.TryGetValue("Room and outdoor", out var roomRows)) reGroupRows["Room and outdoor"] = roomRows = new List<UIElement>();
            roomRows.Add(locBlock);
            settingsEx = Section("Settings", settingsBox, "The script reads these when it starts.");
            root.Children.Add(settingsEx);

            // app: Start with Windows acts at once (HKCU Run key, no admin), apart from the config values that wait for Save
            startupBox.Content = "Start with Windows"; AutomationProperties.SetName(startupBox, "Start with Windows");
            startupBox.Checked += (s, e) => SetStartup(true);
            startupBox.Unchecked += (s, e) => SetStartup(false);
            // one row: the checkbox, then its state line (wraps at narrow widths); how it works is in the help text and tooltip
            const string appNote = "Takes effect at once, for your Windows account only (no admin). Windows then starts the app in the tray, with no window.";
            startupBox.ToolTip = appNote; AutomationProperties.SetHelpText(startupBox, appNote);
            startupBox.VerticalAlignment = VerticalAlignment.Center; startupBox.Margin = new Thickness(0, 0, Tokens.S4, 0);
            startupText.TextWrapping = TextWrapping.Wrap; startupText.VerticalAlignment = VerticalAlignment.Center;
            // updates: the installed version, Check for updates / Update now (GitHub Releases of auto-fan-curve)
            SetIconContent(updateBtn, GlyphSync, "Check for updates"); updateBtn.Padding = Tokens.PadButton; updateBtn.Margin = new Thickness(0, 0, Tokens.S4, 0);
            updateBtn.Click += async (s, e) => await UpdateClick();
            SetIconContent(installBtn, GlyphDownload, "Install"); installBtn.Padding = Tokens.PadButton; installBtn.Margin = new Thickness(Tokens.S4, 0, 0, 0);
            installBtn.Visibility = Visibility.Collapsed; installBtn.Click += async (s, e) => await InstallClick();
            updateText.Text = "Version " + UpdateService.Current; updateText.VerticalAlignment = VerticalAlignment.Center; updateText.Margin = new Thickness(0);
            // a live region: a screen reader reads "Version <current> - checking..." and the outcome too
            AutomationProperties.SetLiveSetting(updateText, AutomationLiveSetting.Polite);
            var updRow = new DockPanel { Margin = new Thickness(0, 0, 0, Tokens.S4) };
            DockPanel.SetDock(updateBtn, Dock.Left); DockPanel.SetDock(installBtn, Dock.Right);
            updRow.Children.Add(updateBtn); updRow.Children.Add(installBtn); updRow.Children.Add(updateText);
            root.Children.Add(updRow);
            var appRow = new Grid();
            appRow.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            appRow.ColumnDefinitions.Add(new ColumnDefinition());
            Grid.SetColumn(startupText, 1);
            appRow.Children.Add(startupBox); appRow.Children.Add(startupText);
            var appCardEl = Card(null, appRow);
            root.Children.Add(appCardEl);

            watchBox.IsReadOnly = true; watchBox.Height = 150; watchBox.FontFamily = new FontFamily("Cascadia Mono, Consolas");
            watchBox.FontSize = Tokens.TextDense; watchBox.TextWrapping = TextWrapping.NoWrap;
            watchBox.HorizontalScrollBarVisibility = ScrollBarVisibility.Auto; watchBox.VerticalScrollBarVisibility = ScrollBarVisibility.Auto;
            var watchSecEl = Section("CPU watch log", watchBox, "Top processes, logged when the CPU is hot or busy.");
            root.Children.Add(watchSecEl);
            pathText.Text = "Config: " + Path.GetFullPath(cfgPath);
            root.Children.Add(pathText);

            // the panel shows one section at a time (app/DESIGN.md, Layout): a segmented header picks Curve, Fans, Task, Tuning,
            // Driver or About; every block built above is sorted into one of them, none dropped
            liveBox.Children.Remove(fanCtlText); liveBox.Children.Remove(sourceText); liveBox.Children.Remove(driverBox);
            settingsBox.Children.Remove(srcBlock); settingsBox.Children.Remove(srcNote);
            var drvBody = new StackPanel();
            drvBody.Children.Add(fanCtlText); drvBody.Children.Add(sourceText); drvBody.Children.Add(driverBox);
            drvBody.Children.Add(srcBlock); drvBody.Children.Add(srcNote);
            var drvCard = Card(null, drvBody);
            root.Children.Clear();
            root.Children.Add(setHead);
            secHead = new System.Windows.Controls.Primitives.UniformGrid { Columns = SectionNames.Length, Margin = new Thickness(0, Tokens.S2, 0, Tokens.S4) };
            AutomationProperties.SetName(secHead, "Settings sections");
            root.Children.Add(secHead);
            var secBlocks = new[]
            {
                new UIElement[] { lede, curveCardEl },
                new UIElement[] { BuildFansEditor() },
                new UIElement[] { BuildProfilesEditor() },
                new UIElement[] { hero, appCardEl, watchSecEl },
                new UIElement[] { settingsEx },
                new UIElement[] { drvCard },
                new UIElement[] { updRow, pathText },
            };
            for (int si = 0; si < secBlocks.Length; si++)
            {
                var secPanel = new StackPanel();
                foreach (var el in secBlocks[si]) secPanel.Children.Add(el);
                AutomationProperties.SetName(secPanel, SectionNames[si]);
                sections.Add(secPanel); root.Children.Add(secPanel);
                var secStack = new StackPanel();
                var secIcon = new TextBlock { Text = SectionGlyphs[si], FontFamily = IconFont, FontSize = Tokens.TextIcon, HorizontalAlignment = HorizontalAlignment.Center };
                var secWord = new TextBlock { Text = SectionNames[si], FontSize = Tokens.TextDense, HorizontalAlignment = HorizontalAlignment.Center, TextTrimming = TextTrimming.CharacterEllipsis };
                secStack.Children.Add(secIcon); secStack.Children.Add(secWord);
                var secBtn = new Button
                {
                    Content = secStack, ToolTip = SectionNames[si], Padding = new Thickness(Tokens.S1, Tokens.S2, Tokens.S1, Tokens.S2),
                    Margin = new Thickness(0, 0, si < secBlocks.Length - 1 ? Tokens.S1 : 0, 0), HorizontalAlignment = HorizontalAlignment.Stretch,
                    HorizontalContentAlignment = HorizontalAlignment.Center, BorderThickness = new Thickness(0, 0, 0, Tokens.S0),
                };
                AutomationProperties.SetName(secBtn, SectionNames[si] + " section");
                int secIdx = si; secBtn.Click += (s, e) => ShowSection(secIdx);
                secBtn.SizeChanged += (s, e) => FitSectionLabels();
                sectionBtns.Add(secBtn); secHead.Children.Add(secBtn);
            }
            // in the window the Tuning groups show open (no wall of closed expanders); headless keeps --expand's choice
            if (!headless) settingsEx.IsExpanded = true;

            errorText.SetResourceReference(TextBlock.ForegroundProperty, "SystemFillColorCriticalBrush"); errorText.TextWrapping = TextWrapping.Wrap; errorText.Margin = new Thickness(0, 0, 0, Tokens.S2);
            var buttons = new StackPanel { Orientation = Orientation.Horizontal };
            SetIconContent(saveBtn, GlyphSave, "Save"); saveBtn.MinWidth = 120; saveBtn.Padding = new Thickness(Tokens.S4, Tokens.S2, Tokens.S4, Tokens.S2);
            saveBtn.SetResourceReference(StyleProperty, "AccentButtonStyle");
            saveBtn.Click += async (s, e) => await Save();
            SetIconContent(revertBtn, GlyphUndo, "Revert"); revertBtn.MinWidth = 100; revertBtn.Padding = new Thickness(Tokens.S4, Tokens.S2, Tokens.S4, Tokens.S2); revertBtn.Margin = new Thickness(Tokens.S2, 0, 0, 0);
            revertBtn.Click += (s, e) => { LoadConfig(); saveText.Text = "Reverted to the file on disk."; };
            buttons.Children.Add(saveBtn); buttons.Children.Add(revertBtn);
            var bar = new StackPanel();
            bar.Children.Add(errorText); bar.Children.Add(buttons); bar.Children.Add(saveText);
            footer = new Border { Child = bar, Visibility = Visibility.Collapsed, Padding = new Thickness(Tokens.S6, Tokens.S3, Tokens.S6, Tokens.S3), BorderThickness = new Thickness(0, Tokens.Hairline, 0, 0) };
            footer.SetResourceReference(Border.BorderBrushProperty, "CardStrokeColorDefaultBrush");
            footer.SetResourceReference(Border.BackgroundProperty, "CardBackgroundFillColorDefaultBrush");
            DockPanel.SetDock(footer, Dock.Bottom);
            page = dash;
            dashView = new ScrollViewer { Content = dash, VerticalScrollBarVisibility = ScrollBarVisibility.Auto };
            settingsView = new ScrollViewer { Content = root, VerticalScrollBarVisibility = ScrollBarVisibility.Auto };
            AutomationProperties.SetName(dashView, "Dashboard"); AutomationProperties.SetName(settingsView, "Settings");
            // the dashboard (column 0) and the Settings panel: column 1 when it pushes, over column 0 when it overlays
            var views = new Grid(); viewsGrid = views;
            views.ColumnDefinitions.Add(new ColumnDefinition());
            views.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            scrim = new Border { Background = new SolidColorBrush(System.Windows.Media.Color.FromArgb(0x4D, 0, 0, 0)), Visibility = Visibility.Collapsed };
            Grid.SetColumnSpan(scrim, 2);
            scrim.MouseLeftButtonDown += (s, e) => ShowView(false);
            panelBorder = new Border { Child = settingsView, RenderTransform = panelSlide, Visibility = Visibility.Collapsed, BorderThickness = new Thickness(1, 0, 0, 0) };
            panelBorder.SetResourceReference(Border.BorderBrushProperty, "ControlStrokeColorDefaultBrush");
            AutomationProperties.SetName(panelBorder, "Settings panel");
            views.Children.Add(dashView); views.Children.Add(scrim); views.Children.Add(panelBorder);
            views.SizeChanged += (s, e) => { if (settingsShown && !headless) LayoutPanel(); };
            var dock = new DockPanel { LastChildFill = true };
            dock.Children.Add(footer);
            dock.Children.Add(views);
            return dock;
        }

        // compact: a cell of the point table (no label column, the column header names it, a narrower value)
        UIElement SliderRow(Field f, double v, bool gapAbove, bool compact = false)
        {
            // the form grid (T-3): a 40 px row, the label column form.label wide, the box in the shared control column after it
            var g = new Grid { Margin = new Thickness(0, gapAbove ? Tokens.S3 : Tokens.S0, 0, Tokens.S0), MinHeight = compact ? 0 : Tokens.RowForm };
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(compact ? 0 : Tokens.FormLabel) });
            g.ColumnDefinitions.Add(new ColumnDefinition());
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });   // the box shows its value; the unit is in the label
            // the unit sits in the label, "Name (unit)" (owner r23): the box row never needs room for a unit beside it
            var label = new TextBlock { Text = NumberBox.WithUnit(f.Label, f.Unit), VerticalAlignment = VerticalAlignment.Center, TextWrapping = TextWrapping.Wrap, ToolTip = NumberBox.WithUnit(f.Label, f.Unit), Visibility = compact ? Visibility.Collapsed : Visibility.Visible };
            // bounds widen to hold an out-of-range value already in the file, so loading never rewrites it; validation flags it
            var s = new NumberBox(f, compact)
            {
                Minimum = Math.Min(f.Min, v), Maximum = Math.Max(f.Max, v), TickFrequency = f.Step, IsSnapToTickEnabled = true,
                SmallChange = f.Step, LargeChange = f.Step * 5, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(Tokens.S2, 0, Tokens.S2, 0),
                // a full row would put the value far from its label on a wide window (box.max in DESIGN.md)
                MaxWidth = Tokens.BoxMax, HorizontalAlignment = HorizontalAlignment.Left,
            };
            s.Value = v;
            AutomationProperties.SetName(s, f.Label);
            var val = new TextBlock { Text = f.Format(v), VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Right, FontWeight = FontWeights.SemiBold };
            s.ValueChanged += (o, e) => { val.Text = f.Format(s.Value); if (!building) Validate(); };
            val.Visibility = Visibility.Collapsed;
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
                    g.ColumnDefinitions[0].Width = new GridLength(narrow ? 0 : Tokens.FormLabel);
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
                // the file's own curve comes back: no built-in preset is selected any more (Revert, a reload)
                ClearPresetSelection();
                loaded = ConfigStore.Load(cfgPath);
                loadedTexts = ConfigStore.LoadTexts(cfgPath);
                // v1.1.0: the "headers" array (Settings, Fans); Revert reloads it with the rest
                LoadHeaders();
                UpdateFansOff();
                sliders.Clear(); curvePanel.Children.Clear(); settingsPanel.Children.Clear();
                // grouped as Curve / Target mode / Room and outdoor / Backend, each group under its own header
                // v1.2.5: the Target mode group only while "mode" is "target" (its numbers drive nothing else); a file that has
                // the keys keeps them, a Save never touches a key it shows no box for
                targetShown = TargetModeOn(cfgPath);
                var setShown = ConfigStore.Settings.Where(x => loaded.ContainsKey(x.Path) && !LegacyPaths.Contains(x.Path) && (targetShown || GroupOf(x.Path) != TargetGroup)).ToList();
                // every group the Field table names shows, the known ones first in their fixed order
                foreach (var setGroup in SettingGroups.Concat(setShown.Select(x => GroupOf(x.Path))).Concat(reGroupRows.Keys).Distinct().ToList())
                {
                    var setFields = setShown.Where(x => GroupOf(x.Path) == setGroup).ToList();
                    reGroupRows.TryGetValue(setGroup, out var reRows);
                    // a target key the file lacks (target mode): a box at the script default (Field.Default), so the group
                    // shows every target number; the window's Save adds that one key (ConfigEdit.InsertMissing) once its value
                    // differs from the default, every other byte of the file kept; a key that cannot be added keeps the hint
                    var missing = setGroup == TargetGroup && targetShown
                        ? ConfigStore.Settings.Where(x => GroupOf(x.Path) == setGroup && !loaded.ContainsKey(x.Path)).ToList() : new List<Field>();
                    var added = missing.Where(x => x.Insertable).ToList();
                    foreach (var mf in added) loaded[mf.Path] = mf.Default;
                    if (setFields.Count == 0 && (reRows == null || reRows.Count == 0) && missing.Count == 0) continue;
                    var gh = new TextBlock { Text = setGroup, FontWeight = FontWeights.SemiBold, FontSize = Tokens.TextBody, Margin = new Thickness(0, settingsPanel.Children.Count > 0 ? Math.Max(0, Tokens.S6 - ((settingsPanel.Children[settingsPanel.Children.Count - 1] as FrameworkElement)?.Margin.Bottom ?? 0)) : 0, 0, Tokens.S1) };   // 24 px seen: minus the row above's own bottom margin (gate r23 B2)
                    AutomationProperties.SetName(gh, setGroup);
                    settingsPanel.Children.Add(gh);
                    if (added.Count > 0)
                    {
                        var an = Small(); an.Margin = new Thickness(0, 0, 0, Tokens.S1);
                        an.Text = "Not in fan-curve.json yet, so these show the script default: " + string.Join(", ", added.Select(x => x.Label)) + ". Change one and Save adds that key to the file.";
                        settingsPanel.Children.Add(an);
                    }
                    foreach (var mf in missing.Where(x => !x.Insertable))
                    {
                        var mh = Small(); mh.Margin = new Thickness(0, 0, 0, Tokens.S1);
                        mh.Text = $"{mf.Label}: \"{mf.Path.Substring(2)}\" is not in fan-curve.json, so the script uses its default (HOW-TO-TUNE.md). Add the key to the file by hand to change it.";
                        settingsPanel.Children.Add(mh);
                    }
                    foreach (var f in ConfigStore.Settings.Where(x => setFields.Contains(x) || added.Contains(x))) settingsPanel.Children.Add(SliderRow(f, loaded[f.Path], false));
                    if (reRows != null) foreach (var el in reRows) settingsPanel.Children.Add(el);
                }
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

        // the settings groups in the order shown: the Field table's groups (ConfigStore.Groups, one list) with the reactive
        // "Room and outdoor" group before Backend, so the render order and UiProbe's group lookup follow Field.Group
        const string TargetGroup = ConfigStore.GroupTarget, RoomGroup = "Room and outdoor";
        static readonly string[] SettingGroups = ConfigStore.Groups.Take(Array.IndexOf(ConfigStore.Groups, ConfigStore.GroupBackend))
            .Concat(new[] { RoomGroup }).Concat(ConfigStore.Groups.Skip(Array.IndexOf(ConfigStore.Groups, ConfigStore.GroupBackend))).ToArray();
        // a reactive switch's group (its numbers follow it); a settings key takes Field.Group, never a path-word match
        static readonly Dictionary<string, string> SwitchGroups = new Dictionary<string, string>
        {
            ["ambientEnabled"] = RoomGroup, ["boostEnabled"] = ConfigStore.GroupCurve, ["rampDownEnabled"] = ConfigStore.GroupCurve,
        };
        static string GroupOf(string path)
        {
            var f = ConfigStore.Settings.FirstOrDefault(x => x.Path == path);
            if (f != null && f.Group.Length > 0) return f.Group;
            return SwitchGroups.TryGetValue(path ?? "", out var k) ? k : ConfigStore.GroupCurve;
        }

        // fan-curve.json runs target mode: "mode" is "target" (trimmed, any case), as the script reads it; unreadable = no
        static bool TargetModeOn(string cfg)
        {
            try
            {
                var b = File.ReadAllBytes(cfg);
                int off = b.Length >= 3 && b[0] == 0xEF && b[1] == 0xBB && b[2] == 0xBF ? 3 : 0;
                using (var d = System.Text.Json.JsonDocument.Parse(new ReadOnlyMemory<byte>(b, off, b.Length - off)))
                    return d.RootElement.TryGetProperty("mode", out var m) && m.ValueKind == System.Text.Json.JsonValueKind.String
                        && string.Equals(m.GetString().Trim(), "target", StringComparison.OrdinalIgnoreCase);
            }
            catch { return false; }
        }

        // a number box (WPF has none): type a value, step it with the arrow keys, the mouse wheel (while focused) or the
        // small - and + buttons by the Field step, Shift (and Page Up/Down) by 5 steps; every value snaps to the step and stays
        // in Minimum..Maximum (RangeBase coerces). It derives from Slider so the editor keeps one value type (sliders,
        // ValueChanged, Minimum/Maximum, the save path); the steps and ranges come from the ConfigStore Field table only.
        internal sealed class NumberBox : Slider
        {
            public readonly Field Field;
            readonly bool compact;
            readonly TextBox box = new TextBox { MinWidth = 64, MinHeight = Tokens.TargetMin, TextAlignment = TextAlignment.Right, VerticalContentAlignment = VerticalAlignment.Center };
            readonly TextBlock hint = Small();
            readonly System.Windows.Controls.Primitives.RepeatButton up = new System.Windows.Controls.Primitives.RepeatButton(), down = new System.Windows.Controls.Primitives.RepeatButton();
            readonly StackPanel root = new StackPanel();
            ContentPresenter host;
            string error = "";

            // the text changed by hand and is not taken yet; Editing: such text (or a rejected one) is in the box
            public event Action TextEdited;
            public bool Editing => box.Text != ConfigStore.FormatNumber(Value) || typedError.Length > 0;
            // show v as the stored value: any text being typed and its error go
            public void Show(double v) { Value = v; box.Text = ConfigStore.FormatNumber(v); SetTyped(""); }
            // take a typed number that is complete and in range; anything else stays as it is in the box
            public void CommitTyped() { if (Editing && ParseNumber(box.Text, Field.Unit, Field.Thousands) is double v && v >= Minimum && v <= Maximum) Commit(); }

            // flank: - and + stand at both sides of the box, the unit inside it (the dashboard's "Keep CPU under [-] 75 °C [+]")
            public NumberBox(Field f, bool compact, bool flank = false)
            {
                Field = f; this.compact = compact;
                Focusable = false; IsTabStop = false;
                Template = new ControlTemplate(typeof(NumberBox)) { VisualTree = new FrameworkElementFactory(typeof(ContentPresenter), "PART_Host") };
                foreach (var (b, glyph, dir) in new[] { (down, "", -1), (up, "", 1) })
                {
                    // - and + from one icon font at one size, centred in the same box, so both glyphs share a baseline
                    b.Content = dir < 0 ? Tokens.GlyphStepDown : Tokens.GlyphStepUp; b.FontFamily = IconFont; b.FontSize = Tokens.TextIcon; b.Width = Tokens.TargetMin; b.Height = Tokens.TargetMin; b.Margin = new Thickness(Tokens.S1, 0, 0, 0);
                    b.Padding = new Thickness(0); b.HorizontalContentAlignment = HorizontalAlignment.Center; b.VerticalContentAlignment = VerticalAlignment.Center;
                    b.IsTabStop = false; b.Delay = Tokens.RepeatDelayMs; b.Interval = Tokens.RepeatIntervalMs;
                    int d = dir; b.Click += (o, e) => StepBy(d, Shift());
                }
                box.PreviewKeyDown += (o, e) => { if (OnKey(e.Key, Shift())) e.Handled = true; };
                box.PreviewMouseWheel += (o, e) => { if (!box.IsKeyboardFocusWithin) return; Wheel(e.Delta, Shift()); e.Handled = true; };
                box.LostKeyboardFocus += (o, e) => Commit();
                hint.TextWrapping = TextWrapping.Wrap; hint.Margin = new Thickness(0, Tokens.S0, 0, 0);
                // one control, Fluent NumberBox style: - and + sit inside the box's right edge (stepper.inline); the unit is in the
                // row's label (WithUnit); arrow keys and the wheel step too
                foreach (var rb in new[] { down, up })
                {
                    rb.Width = Tokens.StepInline; rb.Height = Tokens.StepInline; rb.MinWidth = 0; rb.MinHeight = 0;
                    rb.Padding = new Thickness(0); rb.BorderThickness = new Thickness(0); rb.Background = System.Windows.Media.Brushes.Transparent;
                }
                box.MinWidth = Tokens.BoxText + 2 * Tokens.StepInline + Tokens.S1;
                box.Padding = new Thickness(Tokens.S2, Tokens.S1, 2 * Tokens.StepInline + Tokens.S1, Tokens.S1);
                var spinHost = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, Tokens.S0, 0) };
                spinHost.Children.Add(down); spinHost.Children.Add(up);
                SpinHost = spinHost;
                var boxHost = new Grid();
                boxHost.Children.Add(box); boxHost.Children.Add(spinHost);
                // the box keeps its full width (value plus both steppers) at every panel width (gate r23 B1: the minus covered
                // the value at 330-390 px); no unit beside it, so every form row stays 40 px and nothing is cut
                boxHost.MinWidth = box.MinWidth;
                if (flank)
                {
                    spinHost.Children.Clear(); boxHost.Children.Remove(spinHost); SpinHost = null;
                    var unit = new TextBlock { Text = f.Unit, FontSize = Tokens.TextBody, IsHitTestVisible = false, HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, Tokens.S3, 0) };
                    unit.SetResourceReference(TextBlock.ForegroundProperty, "TextFillColorSecondaryBrush");
                    boxHost.Children.Add(unit);
                    box.MinWidth = boxHost.MinWidth = Tokens.TargetBox; box.Padding = new Thickness(Tokens.S2, Tokens.S1, Tokens.S6 + Tokens.S2, Tokens.S1); box.FontWeight = FontWeights.SemiBold;
                    var line = new StackPanel { Orientation = Orientation.Horizontal };
                    foreach (var rb in new[] { down, up })
                    {
                        rb.Width = rb.Height = Tokens.TargetMin; rb.Margin = new Thickness(rb == up ? Tokens.S1 : 0, 0, rb == down ? Tokens.S1 : 0, 0); rb.BorderThickness = new Thickness(Tokens.Hairline);
                        // the theme's own fill, so hover and press show
                        rb.ClearValue(Control.BackgroundProperty); rb.SetResourceReference(Control.BorderBrushProperty, "ControlStrongStrokeColorDefaultBrush");
                    }
                    line.Children.Add(down); line.Children.Add(boxHost); line.Children.Add(up);
                    // the theme's clear button (an x in a focused box) would cover the unit and widen the box
                    void HideClear(DependencyObject d)
                    {
                        for (int i = 0; i < VisualTreeHelper.GetChildrenCount(d); i++) { var c = VisualTreeHelper.GetChild(d, i); if (c is Button x) x.Visibility = Visibility.Collapsed; else HideClear(c); }
                    }
                    box.GotKeyboardFocus += (o, e) => HideClear(box);
                    root.Children.Add(line);   // its owner shows Error in a line of its own, so the row keeps its height
                }
                else { root.Children.Add(boxHost); root.Children.Add(hint); }
                box.TextChanged += (o, e) => { if (box.Text != ConfigStore.FormatNumber(Value)) TextEdited?.Invoke(); };
                ShowHint();
            }

            // a row label with its unit: "Min fan (rpm)", "Poll every (s)"; no unit = the label alone
            public static string WithUnit(string label, string unit) => string.IsNullOrEmpty(unit) ? label : $"{label} ({unit})";

            static bool Shift() => (Keyboard.Modifiers & ModifierKeys.Shift) != 0;
            public string Text => box.Text;
            public string Tip => box.ToolTip as string ?? "";
            public string Hint => hint.Text;
            // --render's form file: the cell flag, the steppers inside the box, the hint line shown (only for a bad value)
            public bool Compact => compact;
            internal FrameworkElement SpinHost;
            public bool HintShown => hint.Visibility == Visibility.Visible;
            // typed text that is not a number ("1e4", "4.5k"): its reason wins over the range check and stays until the text
            // is fixed, stepped or Escape puts the value back; MarkCells counts it (Save stays off)
            string typedError = "";
            public string Error { get => typedError.Length > 0 ? typedError : error; set { error = value ?? ""; ShowHint(); } }

            string Range => ConfigStore.FormatNumber(Field.Min) + " to " + Field.Format(Field.Max);

            void ShowHint()
            {
                bool bad = Error.Length > 0;
                // the range shows only with a bad value (its reason names it), never a second line under every valid box
                hint.Text = bad ? Error : "";
                hint.Visibility = hint.Text.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
                hint.SetResourceReference(TextBlock.ForegroundProperty, bad ? "SystemFillColorCriticalBrush" : "TextFillColorSecondaryBrush");
                if (bad) { box.SetResourceReference(Control.BorderBrushProperty, "SystemFillColorCriticalBrush"); box.BorderThickness = new Thickness(Tokens.S0); }
                else { box.ClearValue(Control.BorderBrushProperty); box.ClearValue(Control.BorderThicknessProperty); }
                // the tooltip leads with the HOW-TO-TUNE.md "Symptom it fixes" text for this key (ConfigStore.Symptoms, the one copy)
                var sym = ConfigStore.SymptomOf(Field.Path);
                var help = bad ? Error : (sym != null ? "Fixes: " + sym + ". " : "") + "Allowed " + Range + ". Arrow keys or the mouse wheel step it, Shift steps by 5.";
                AutomationProperties.SetHelpText(box, help);
                box.ToolTip = Field.Label + ": " + help;
            }

            public bool OnKey(Key k, bool shift)
            {
                switch (k)
                {
                    case Key.Up: StepBy(1, shift); return true;
                    case Key.Down: StepBy(-1, shift); return true;
                    case Key.PageUp: StepBy(1, true); return true;
                    case Key.PageDown: StepBy(-1, true); return true;
                    case Key.Enter: Commit(); box.SelectAll(); return true;
                    case Key.Escape:
                        if (box.Text == ConfigStore.FormatNumber(Value) && typedError.Length == 0) return false;
                        box.Text = ConfigStore.FormatNumber(Value); SetTyped(""); return true;
                }
                return false;
            }

            public void Wheel(int delta, bool shift) { if (delta != 0) StepBy(Math.Sign(delta), shift); }
            public void StepBy(int dir, bool shift) { Commit(); Value = Stepped(Value, Field.Step, Minimum, Maximum, dir, shift); box.Text = ConfigStore.FormatNumber(Value); SetTyped(""); }
            public void Type(string text) { box.Text = text; Commit(); }
            public void Click(int dir) => (dir > 0 ? up : down).RaiseEvent(new RoutedEventArgs(System.Windows.Controls.Primitives.ButtonBase.ClickEvent));

            // typed text commits on Enter or leaving the box; an untouched box never snaps a loaded value (byte-preserving Save)
            void Commit()
            {
                if (box.Text == ConfigStore.FormatNumber(Value)) { SetTyped(""); return; }
                if (Parse(box.Text, Field.Step, Minimum, Maximum, Field.Unit, Field.Thousands) is double v) { Value = v; box.Text = ConfigStore.FormatNumber(Value); SetTyped(""); }
                // not a number: red with its reason, the typed text kept, the value unchanged (never a silent fall to min)
                else SetTyped("Not a number: type digits, e.g. " + ConfigStore.FormatNumber(Field.Max));
            }

            // a change of the typed-text error re-runs the window's checks (MarkCells, Save) through ValueChanged
            void SetTyped(string e)
            {
                if (typedError == e) return;
                typedError = e; ShowHint();
                RaiseEvent(new RoutedPropertyChangedEventArgs<double>(Value, Value, ValueChangedEvent));
            }

            public static double Snap(double v, double step) => step > 0 ? Math.Round(Math.Round(v / step) * step, 6) : v;
            public static double Stepped(double v, double step, double min, double max, int dir, bool shift) =>
                Math.Max(min, Math.Min(max, Snap(v + dir * step * (shift ? 5 : 1), step)));
            public static double? Parse(string text, double step, double min, double max, string unit = null, bool? thousands = null) =>
                ParseNumber(text, unit, thousands) is double v ? Math.Max(min, Math.Min(max, Snap(v, step))) : (double?)null;

            // typed text: the box's own unit may trail ("75 °C", "3000 rpm"); the number itself is read by the app's one
            // parser (NumberText in ConfigStore, the rule Field.TryParse uses): "3,000" and "3 000" as thousands where the box
            // allows them (Field.Thousands; default: any unit but °C), one comma with one digit after it as a decimal comma
            // ("63,5"); anything else ("1e4", "4.5k", "63,55", "3,00", "abc") is not a number: null
            public static double? ParseNumber(string text, string unit = null, bool? thousands = null)
            {
                var t = (text ?? "").Trim().Replace(' ', ' ').Replace(' ', ' ');
                if (!string.IsNullOrEmpty(unit) && t.EndsWith(unit, StringComparison.OrdinalIgnoreCase)) t = t.Substring(0, t.Length - unit.Length).TrimEnd();
                else if (unit == "°C" && t.Length > 1 && (t.EndsWith("C") || t.EndsWith("c"))) t = t.Substring(0, t.Length - 1).TrimEnd().TrimEnd('°').TrimEnd();
                return NumberText.TryParse(t, thousands ?? (unit != "°C"), out var v) ? v : (double?)null;
            }

            protected override void OnValueChanged(double oldValue, double newValue)
            {
                base.OnValueChanged(oldValue, newValue);
                box.Text = ConfigStore.FormatNumber(newValue);
            }

            public override void OnApplyTemplate()
            {
                base.OnApplyTemplate();
                if (host != null) host.Content = null;
                host = GetTemplateChild("PART_Host") as ContentPresenter;
                if (host != null) host.Content = root;
                var name = AutomationProperties.GetName(this);
                if (!string.IsNullOrEmpty(name)) { AutomationProperties.SetName(box, name); AutomationProperties.SetName(up, "Increase " + name); AutomationProperties.SetName(down, "Decrease " + name); }
                box.Text = ConfigStore.FormatNumber(Value);
            }
        }

        // per cell checks: temps rise row by row, the fan never drops, every curve rpm inside min..max fan, every setting
        // inside its Field range; a bad cell turns red with one short reason; returns the number of bad cells (Save stays off)
        int MarkCells()
        {
            int bad = 0;
            var c = ConfigStore.CurveOf(Current());
            double a = SliderOr("$.minRpm", ConfigStore.HwMinRpm), b = SliderOr("$.maxRpm", ConfigStore.HwMaxRpm);
            double lo = Math.Min(a, b), hi = Math.Max(a, b);
            var cf = ConfigStore.CurveFields(c.Count, lo, hi);
            string N(double v) => ConfigStore.FormatNumber(v);
            for (int i = 0; i < c.Count; i++)
            {
                string te = i > 0 && c[i][0] <= c[i - 1][0] ? $"Must be above point {i} ({N(c[i - 1][0])} °C)" : "";
                string re = c[i][1] < lo || c[i][1] > hi ? $"Outside min to max fan ({N(lo)} to {N(hi)} rpm)"
                    : i > 0 && c[i][1] < c[i - 1][1] ? $"Lower than point {i} ({N(c[i - 1][1])} rpm)" : "";
                // a cell counts when its box shows an error: the order/range reason, or typed text that is not a number
                // (the box keeps that reason over the range check), so "4.5k" in a curve cell keeps Save off too
                bool tBad = te.Length > 0, rBad = re.Length > 0;
                if (sliders.TryGetValue(cf[2 * i].Path, out var ts) && ts is NumberBox tb) { tb.Error = te; tBad = tb.Error.Length > 0; }
                if (sliders.TryGetValue(cf[2 * i + 1].Path, out var rs) && rs is NumberBox rb) { rb.Error = re; rBad = rb.Error.Length > 0; }
                if (tBad) bad++;
                if (rBad) bad++;
            }
            foreach (var kv in sliders.Where(x => !IsCurveKey(x.Key)))
                if (kv.Value is NumberBox nb)
                {
                    var f = nb.Field;
                    nb.Error = nb.Value < f.Min || nb.Value > f.Max ? $"Allowed {N(f.Min)} to {f.Format(f.Max)}" : "";
                    if (nb.Error.Length > 0) bad++;
                }
            // the reactive boxes (rise boost, slow ramp-down, room floor) count too: a typed text that is not a number
            // keeps its box red and Save off, so a Save never writes the old value behind a red box
            foreach (var nb in reNum.Values)
            {
                var f = nb.Field;
                nb.Error = nb.Value < f.Min || nb.Value > f.Max ? $"Allowed {N(f.Min)} to {f.Format(f.Max)}" : "";
                if (nb.Error.Length > 0) bad++;
            }
            return bad;
        }

        // chart pixel -> curve point: the inverse of DrawChart's X and Y, snapped to the Field steps and held inside the
        // plotted temp range and lo..hi rpm; map = { L, T, pw, ph, t0, t1, lo, hi }
        public static double[] ChartToCurve(double x, double y, double[] map, double tStep, double rStep)
        {
            double L = map[0], T = map[1], pw = map[2], ph = map[3], t0 = map[4], t1 = map[5], lo = map[6], hi = map[7];
            double t = t0 + (x - L) / pw * (t1 - t0), r = lo + (1 - (y - T) / ph) * (hi - lo);
            return new[] { Math.Max(t0, Math.Min(t1, NumberBox.Snap(t, tStep))), Math.Max(lo, Math.Min(hi, NumberBox.Snap(r, rStep))) };
        }

        public static double[] CurveToChart(double t, double r, double[] map) =>
            new[] { map[0] + (t - map[4]) / (map[5] - map[4]) * map[2], map[1] + (1 - (r - map[6]) / (map[7] - map[6])) * map[3] };

        int NearestPoint(double x, double y, double radius)
        {
            if (chartMap == null) return -1;
            var c = ConfigStore.CurveOf(Current());
            int best = -1; double bd = radius * radius;
            for (int i = 0; i < c.Count; i++)
            {
                var q = CurveToChart(c[i][0], c[i][1], chartMap);
                double d = (q[0] - x) * (q[0] - x) + (q[1] - y) * (q[1] - y);
                if (d <= bd) { bd = d; best = i; }
            }
            return best;
        }

        void ChartDown(object o, MouseButtonEventArgs e)
        {
            if (chartMap == null) return;
            var p = e.GetPosition(chart);
            if (e.ClickCount == 2) { AddPointAt(p.X, p.Y); e.Handled = true; return; }
            dragIndex = NearestPoint(p.X, p.Y, 14);
            if (dragIndex >= 0) { chart.CaptureMouse(); e.Handled = true; }
        }

        void ChartMove(object o, MouseEventArgs e)
        {
            if (dragIndex < 0) return;
            var p = e.GetPosition(chart);
            DragPointTo(dragIndex, p.X, p.Y);
        }

        void ChartUp(object o, MouseButtonEventArgs e)
        {
            if (dragIndex < 0) return;
            dragIndex = -1; chart.ReleaseMouseCapture(); e.Handled = true;
        }

        void ChartRight(object o, MouseButtonEventArgs e)
        {
            var p = e.GetPosition(chart);
            int i = NearestPoint(p.X, p.Y, 14);
            if (i >= 0) { RemovePoint(i); e.Handled = true; }
        }

        // a drag sets the point's two number boxes (the table), which redraw the chart: one source for both
        void DragPointTo(int i, double x, double y)
        {
            var c = ConfigStore.CurveOf(Current());
            if (chartMap == null || i < 0 || i >= c.Count) return;
            var cf = ConfigStore.CurveFields(c.Count, ConfigStore.HwMinRpm, ConfigStore.HwMaxRpm);
            var v = ChartToCurve(x, y, chartMap, cf[2 * i].Step, cf[2 * i + 1].Step);
            if (sliders.TryGetValue(cf[2 * i].Path, out var ts)) ts.Value = v[0];
            if (sliders.TryGetValue(cf[2 * i + 1].Path, out var rs)) rs.Value = v[1];
        }

        void AddPointAt(double x, double y)
        {
            var c = ConfigStore.CurveOf(Current());
            if (chartMap == null || c.Count >= ConfigStore.MaxPoints) return;
            var cf = ConfigStore.CurveFields(Math.Max(c.Count, 1), ConfigStore.HwMinRpm, ConfigStore.HwMaxRpm);
            var v = ChartToCurve(x, y, chartMap, cf[0].Step, cf[1].Step);
            int at = c.FindIndex(q => q[0] > v[0]);
            c.Insert(at < 0 ? c.Count : at, v);
            BuildCurveRows(c);
            Validate();
        }

        // the built-in presets, defined here only: temps in °C and each point's share between min fan (0) and max fan (1);
        // the rpm is that share of the editor's min..max fan snapped to the rpm step, so a preset stays inside minRpm..maxRpm
        // (which the Field table already holds inside the backend clamp), temps rise and the fan never drops (--validate)
        public static readonly (string Name, string Note, double[] Temps, double[] Share)[] BuiltInPresets =
        {
            ("Quiet", "Fan stays low until the CPU is hot: quieter, runs warmer", new double[] { 55, 65, 72, 78, 83, 88 }, new[] { 0, 0.1, 0.25, 0.5, 0.75, 1.0 }),
            ("Balanced", "The default shape: fan rises evenly from 50 to 86 °C", new double[] { 50, 60, 68, 75, 81, 86 }, new[] { 0, 0.2, 0.4, 0.6, 0.85, 1.0 }),
            ("Cool", "Fan ramps early: cooler, louder", new double[] { 45, 55, 62, 70, 76, 82 }, new[] { 0.1, 0.3, 0.5, 0.7, 0.9, 1.0 }),
        };

        public static List<double[]> PresetCurve(int k, double minRpm, double maxRpm)
        {
            double lo = Math.Min(minRpm, maxRpm), hi = Math.Max(minRpm, maxRpm);
            var p = BuiltInPresets[k];
            var cf = ConfigStore.CurveFields(p.Temps.Length, lo, hi);
            var res = new List<double[]>();
            for (int i = 0; i < p.Temps.Length; i++)
            {
                double t = Math.Max(cf[2 * i].Min, Math.Min(cf[2 * i].Max, p.Temps[i]));
                double r = Math.Max(lo, Math.Min(hi, NumberBox.Snap(lo + p.Share[i] * (hi - lo), cf[2 * i + 1].Step)));
                res.Add(new[] { t, r });
            }
            return res;
        }

        void ApplyBuiltIn(int k)
        {
            BuildCurveRows(PresetCurve(k, SliderOr("$.minRpm", ConfigStore.HwMinRpm), SliderOr("$.maxRpm", ConfigStore.HwMaxRpm)));
            Validate();
            presetText.Text = $"{BuiltInPresets[k].Name} is in the editor. Fine-tune it, then Save (Revert discards it).";
            presetSelected = k; MovePill(true);
        }

        // the CP-28 pill under the preset last put in the editor: slides from the old segment in MotionStateMs (K-20 band),
        // jumps under reduced motion (K-4); the selected segment is also SemiBold and says "selected" (not colour alone)
        // a selected preset stays selected only while the editor holds its curve: a manual edit, a limit change or a
        // reload (Revert) clears the bold, the "selected" status and the pill
        void SyncPresetSelection()
        {
            if (presetSelected < 0) return;
            var want = PresetCurve(presetSelected, SliderOr("$.minRpm", ConfigStore.HwMinRpm), SliderOr("$.maxRpm", ConfigStore.HwMaxRpm));
            if (!ConfigStore.SameCurve(ConfigStore.CurveOf(Current()), want)) ClearPresetSelection();
        }
        void ClearPresetSelection()
        {
            presetSelected = -1;
            foreach (var s in presetSegments) { s.FontWeight = FontWeights.Normal; AutomationProperties.SetItemStatus(s, ""); }
            if (presetPill != null) { ((TranslateTransform)presetPill.RenderTransform).BeginAnimation(TranslateTransform.XProperty, null); presetPill.Opacity = 0; }
            if (presetText.Text.Contains(" is in the editor.")) presetText.Text = "";
        }
        void MovePill(bool animate)
        {
            if (presetPill == null || presetSelected < 0 || presetSelected >= presetSegments.Count) return;
            for (int i = 0; i < presetSegments.Count; i++)
            {
                presetSegments[i].FontWeight = i == presetSelected ? FontWeights.SemiBold : FontWeights.Normal;
                AutomationProperties.SetItemStatus(presetSegments[i], i == presetSelected ? "selected" : "");
            }
            presetPill.Opacity = 1;
            var tt = (TranslateTransform)presetPill.RenderTransform;
            double x = presetSegments[presetSelected].ActualWidth > 0 ? presetSegments[presetSelected].TranslatePoint(new Point(0, 0), presetSegments[0]).X : 0;
            if (animate && !headless && SystemParameters.ClientAreaAnimation) tt.BeginAnimation(TranslateTransform.XProperty, Spline(x, Tokens.MotionStateMs));
            else { tt.BeginAnimation(TranslateTransform.XProperty, null); tt.X = x; }
        }

        UIElement QuickPresetRow()
        {
            // CP-28 segmented control: Quiet / Balanced / Cool in one track with a sliding pill (MovePill); Left/Right move
            // focus between the segments, Enter or Space applies one (a preset rewrites the curve, so focus alone never does);
            // each segment keeps its "<name> preset" automation name; label above, so the track fits at 360 px
            var row = new StackPanel { Margin = new Thickness(0, Tokens.S3, 0, 0) };
            row.Children.Add(new TextBlock { Text = "Start from", Margin = new Thickness(0, 0, 0, Tokens.S1) });
            var track = new Border { CornerRadius = new CornerRadius(Tokens.RadiusMd), Padding = new Thickness(Tokens.S0), BorderThickness = new Thickness(Tokens.Hairline), MaxWidth = Tokens.SegmentedMax, HorizontalAlignment = HorizontalAlignment.Left };
            track.SetResourceReference(Border.BackgroundProperty, "SubtleFillColorSecondaryBrush");
            track.SetResourceReference(Border.BorderBrushProperty, "ControlStrokeColorDefaultBrush");
            var grid = new Grid();
            AutomationProperties.SetName(grid, "Curve presets");
            var pill = new Border { CornerRadius = new CornerRadius(Tokens.RadiusMd - Tokens.S0), Opacity = 0, RenderTransform = new TranslateTransform(), BorderThickness = new Thickness(Tokens.Hairline) };
            pill.SetResourceReference(Border.BackgroundProperty, "ControlFillColorDefaultBrush");
            pill.SetResourceReference(Border.BorderBrushProperty, "ControlStrokeColorDefaultBrush");
            grid.Children.Add(pill);
            presetPill = pill; presetSegments.Clear();
            for (int k = 0; k < BuiltInPresets.Length; k++)
            {
                int kk = k;
                grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
                var b = new Button { Content = BuiltInPresets[k].Name, MinHeight = Tokens.TargetMin, Padding = new Thickness(Tokens.S3, Tokens.S1, Tokens.S3, Tokens.S1), Background = Brushes.Transparent, BorderThickness = new Thickness(0), HorizontalAlignment = HorizontalAlignment.Stretch, ToolTip = BuiltInPresets[k].Note };
                Grid.SetColumn(b, k);
                AutomationProperties.SetName(b, BuiltInPresets[k].Name + " preset");
                AutomationProperties.SetHelpText(b, BuiltInPresets[k].Note);
                b.Click += (s, e) => ApplyBuiltIn(kk);
                b.PreviewKeyDown += (s, e) =>
                {
                    int to = e.Key == Key.Right ? kk + 1 : e.Key == Key.Left ? kk - 1 : e.Key == Key.Home ? 0 : e.Key == Key.End ? presetSegments.Count - 1 : -2;
                    if (to == -2) return;
                    if (to >= 0 && to < presetSegments.Count) presetSegments[to].Focus();
                    e.Handled = true;
                };
                grid.Children.Add(b); presetSegments.Add(b);
            }
            grid.SizeChanged += (s, e) => MovePill(false);
            track.Child = grid; row.Children.Add(track);
            return row;
        }

        // --render <png> --ui-probe <out.json> (tests only, on a --config copy): drives the editor headless and writes what each
        // edit did: number box steps (keys, Shift, wheel, buttons), typing and clamps, cell errors and Save, chart drag snap
        // and the chart dots, the built-in presets, Revert, the live marker; then saves one edit to the --config file
        // the config the RazerFanCurve task runs with sits next to fan-curve.ps1 (the task's folder); a scratch copy does not,
        // even when it is found next to a scratch build (Program.IsLiveConfig walks up from the exe, so it cannot tell them
        // apart). The live config with any exe location is refused; an unreadable path is refused too
        static bool TaskFolderConfig(string cfg)
        {
            try { return File.Exists(Path.Combine(Path.GetDirectoryName(Path.GetFullPath(cfg)), "fan-curve.ps1")); }
            catch { return true; }
        }

        public static int UiProbe(string cfg, string outPath)
        {
            // it saves an edit at the end: never to the config the RazerFanCurve task runs with (Cli also needs --config)
            if (TaskFolderConfig(cfg)) { Console.Error.WriteLine("--ui-probe refuses the live fan-curve.json: pass --config <a scratch copy>"); return 2; }
            var o = new Dictionary<string, object>();
            try
            {
                if (Application.Current == null) new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
                var w = new MainWindow(cfg, true, false);
                var root = w.Content as FrameworkElement;
                void Lay() { if (root != null) { root.Measure(new Size(640, 6000)); root.Arrange(new Rect(0, 0, 640, Math.Max(root.DesiredSize.Height, 100))); root.UpdateLayout(); } w.Validate(); }
                void Reload() { w.LoadConfig(); Lay(); }
                Lay();
                var c = ConfigStore.CurveOf(w.Current()); int n = c.Count;
                var cf = ConfigStore.CurveFields(n, ConfigStore.HwMinRpm, ConfigStore.HwMaxRpm);
                NumberBox Box(int i, int k) => w.sliders[cf[2 * i + k].Path] as NumberBox;
                List<List<double>> Dots() => w.chart.Children.OfType<System.Windows.Shapes.Ellipse>()
                    .Select(e => new List<double> { Canvas.GetLeft(e) + e.Width / 2, Canvas.GetTop(e) + e.Height / 2 })
                    .Where(p => !double.IsNaN(p[0]) && !double.IsNaN(p[1])).ToList();
                object Seq(NumberBox b)
                {
                    var s = new List<double> { b.Value };
                    b.OnKey(Key.Up, false); s.Add(b.Value); b.OnKey(Key.Up, true); s.Add(b.Value);
                    b.OnKey(Key.Down, false); s.Add(b.Value); b.OnKey(Key.Down, true); s.Add(b.Value);
                    b.Wheel(120, false); s.Add(b.Value); b.Wheel(-120, true); s.Add(b.Value);
                    b.Click(1); s.Add(b.Value); b.Click(-1); s.Add(b.Value);
                    return new { step = b.Field.Step, min = b.Minimum, max = b.Maximum, seq = s };
                }
                o["points"] = n;
                o["temp"] = Seq(Box(1, 0)); Reload();
                o["rpm"] = Seq(Box(1, 1)); Reload();
                if (w.sliders.TryGetValue("$.hysteresisC", out var hs) && hs is NumberBox hb) { o["setting"] = Seq(hb); Reload(); }
                var tt = Box(1, 0);
                var typed = new List<object>();
                foreach (var s in new[] { "1000", "-50", "abc", "63.4", "64 °C" }) { double before = tt.Value; tt.Type(s); typed.Add(new { text = s, before, after = tt.Value, shown = tt.Text }); }
                tt.Type("1000"); tt.OnKey(Key.Up, true);
                o["typed"] = new { step = tt.Field.Step, min = tt.Minimum, max = tt.Maximum, rows = typed, atMaxUp = tt.Value };
                Reload();
                o["clean"] = new { errors = w.sliders.Values.OfType<NumberBox>().Select(b => b.Error).Where(x => x.Length > 0).ToList(), save = w.saveBtn.IsEnabled };
                // typed text: thousands and decimal commas read, "1e4" / "4.5k" not a number (red, text kept, Save off)
                o["parse"] = new[] { "3,000", "3 000", "3000 rpm", "63,5", "75 °C", "1e4", "4.5k", "3,00", "abc", "" }
                    .Select(t => new { text = t, value = NumberBox.ParseNumber(t, t.Contains("rpm") || t.Contains("000") ? "rpm" : "°C") }).ToList();
                // one decimal digit only after a decimal comma, in a temp box and an rpm box alike (NumberText)
                o["parseDecimal"] = new[] { ("63,55", "°C"), ("3,00", "rpm"), ("63,5", "°C") }
                    .Select(p => new { text = p.Item1, unit = p.Item2, value = NumberBox.ParseNumber(p.Item1, p.Item2) }).ToList();
                {
                    var ib = Box(0, 1); double before = ib.Value;
                    ib.Type("4.5k");
                    o["typedInvalid"] = new { text = ib.Text, error = ib.Error, value = ib.Value, before, cells = w.MarkCells(), save = w.saveBtn.IsEnabled };
                    ib.Type("3,000");
                    o["typedThousands"] = new { text = ib.Text, error = ib.Error, value = ib.Value };
                    Reload();
                }
                o["groups"] = w.settingsPanel.Children.OfType<TextBlock>().Where(t => t.FontWeight == FontWeights.SemiBold).Select(t => t.Text).ToList();
                Box(n - 1, 0).OnKey(Key.Down, false);
                o["validEdit"] = new { save = w.saveBtn.IsEnabled, cells = w.MarkCells() };
                Reload();
                Box(1, 0).Value = Box(0, 0).Value;
                o["badTemp"] = new { error = Box(1, 0).Error, other = Box(0, 0).Error, save = w.saveBtn.IsEnabled, errors = w.errorCount };
                Reload();
                if (w.sliders.TryGetValue("$.maxRpm", out var mx)) mx.Value = Box(0, 1).Value;
                o["badRpm"] = new { error = Box(n - 1, 1).Error, value = Box(n - 1, 1).Value, max = w.SliderOr("$.maxRpm", 0), save = w.saveBtn.IsEnabled };
                Reload();
                // the other two rpm branches of the cell check: a row under min fan (min fan raised above point 1) and a
                // row lower than the row before it (point 1 raised above point 2); each must mark its cell and disable Save
                if (w.sliders.TryGetValue("$.minRpm", out var mn)) mn.Value = Box(0, 1).Value + cf[1].Step;
                o["lowRpm"] = new { error = Box(0, 1).Error, value = Box(0, 1).Value, min = w.SliderOr("$.minRpm", 0), save = w.saveBtn.IsEnabled };
                Reload();
                Box(0, 1).Value = Box(1, 1).Value + cf[1].Step;
                o["dropRpm"] = new { error = Box(1, 1).Error, value = Box(1, 1).Value, prev = Box(0, 1).Value, other = Box(0, 1).Error, save = w.saveBtn.IsEnabled };
                Reload();
                var map = w.chartMap;
                o["mapping"] = map == null ? null : new[] { new[] { 10.0, 10.0 }, new[] { 100.3, 50.7 }, new[] { 250.0, 120.0 }, new[] { 9999.0, -50.0 } }
                    .Select(p => new { x = p[0], y = p[1], v = ChartToCurve(p[0], p[1], map, cf[0].Step, cf[1].Step) }).ToList();
                if (map != null)
                {
                    var target = new[] { c[1][0] + 0.6, c[1][1] + 70 };
                    var px = CurveToChart(target[0], target[1], map);
                    w.DragPointTo(1, px[0], px[1]);
                    o["drag"] = new { map, target, tStep = cf[2].Step, rStep = cf[3].Step, temp = Box(1, 0).Value, rpm = Box(1, 1).Value, dots = Dots() };
                    Reload();
                    Box(2, 1).OnKey(Key.Up, false);
                    o["sync"] = new { map = w.chartMap, temp = Box(2, 0).Value, rpm = Box(2, 1).Value, dots = Dots() };
                    Reload();
                }
                var pres = new List<object>();
                for (int k = 0; k < BuiltInPresets.Length; k++)
                {
                    w.ApplyBuiltIn(k); var cur = w.Current();
                    pres.Add(new { name = BuiltInPresets[k].Name, curve = ConfigStore.CurveOf(cur), errors = ConfigStore.Validate(cur), cells = w.MarkCells(),
                        min = w.SliderOr("$.minRpm", ConfigStore.HwMinRpm), max = w.SliderOr("$.maxRpm", ConfigStore.HwMaxRpm), save = w.saveBtn.IsEnabled });
                    Reload();
                }
                o["presets"] = pres;
                var c0 = ConfigStore.CurveOf(w.Current());
                w.ApplyBuiltIn(2); Box(0, 0).OnKey(Key.Up, false);
                if (w.sliders.TryGetValue("$.hysteresisC", out var h2)) h2.Value = h2.Maximum;
                int changedBefore = w.Changed().Count;
                w.revertBtn.RaiseEvent(new RoutedEventArgs(System.Windows.Controls.Primitives.ButtonBase.ClickEvent));
                Lay();
                o["revert"] = new { changedBefore, changedAfter = w.Changed().Count, same = ConfigStore.SameCurve(c0, ConfigStore.CurveOf(w.Current())), save = w.saveBtn.IsEnabled };
                // the preset selection follows the curve: Revert and a manual edit both clear it
                {
                    Reload();
                    Func<object> presetState = () => new { selected = w.presetSelected,
                        bold = w.presetSegments.Count(s => s.FontWeight == FontWeights.SemiBold),
                        status = w.presetSegments.Count(s => AutomationProperties.GetItemStatus(s) == "selected"),
                        pill = w.presetPill?.Opacity ?? 0 };
                    w.ApplyBuiltIn(0); Lay();
                    var applied = presetState();
                    w.revertBtn.RaiseEvent(new RoutedEventArgs(System.Windows.Controls.Primitives.ButtonBase.ClickEvent)); Lay();
                    var afterRevert = presetState();
                    w.ApplyBuiltIn(1); Lay();
                    Box(0, 1).OnKey(Key.Up, false); Lay();
                    var afterEdit = presetState();
                    Reload();
                    o["presetSelection"] = new { applied, afterRevert, afterEdit };
                }
                // a reactive box with typed text that is not a number keeps Save off, also after another edit
                if (w.reNum.ContainsKey("boostRpm"))
                {
                    Reload();
                    var rb2 = w.reNum["boostRpm"]; double rb0 = rb2.Value;
                    rb2.Type("4.5k");
                    var okey = new[] { "$.hysteresisC", "$.intervalSec", "$.avgSamples" }.FirstOrDefault(k => w.sliders.ContainsKey(k));
                    double? oto = null;
                    if (okey != null) { var os = w.sliders[okey]; os.Value = os.Value + 1 <= os.Maximum ? os.Value + 1 : os.Value - 1; oto = os.Value; }
                    Lay();
                    o["reactiveTypedInvalid"] = new { key = "boostRpm", text = rb2.Text, error = rb2.Error, value = rb2.Value, before = rb0, other = okey, otherTo = oto, cells = w.MarkCells(), save = w.saveBtn.IsEnabled };
                    rb2.Type(ConfigStore.FormatNumber(rb0));
                    Reload();
                }
                // target mode with a target key the file lacks: a box at the script default, and the window's Save inserts it
                if (TargetModeOn(cfg))
                {
                    Reload();
                    var tkeys = ConfigStore.Settings.Where(x => GroupOf(x.Path) == TargetGroup).Select(x => x.Path).ToList();
                    var fileKeys = ConfigStore.Load(cfg).Keys.ToList();
                    var absentBefore = tkeys.Where(k => !fileKeys.Contains(k)).ToList();
                    var boxesBefore = tkeys.Where(k => w.sliders.ContainsKey(k)).ToList();
                    object ins = null;
                    var absent = absentBefore.FirstOrDefault(k => w.sliders.ContainsKey(k));
                    if (absent != null)
                    {
                        var tbx = w.sliders[absent]; double st = (tbx as NumberBox)?.Field.Step ?? 1;
                        double to = tbx.Value + st <= tbx.Maximum ? tbx.Value + st : tbx.Value - st;
                        tbx.Value = to; Lay();
                        var sr = ConfigStore.Save(cfg, w.Changed());
                        ins = new { key = absent, to, status = sr.Status, errors = sr.Errors, changed = sr.Changed,
                            after = ConfigStore.Load(cfg).TryGetValue(absent, out var av) ? av : (double?)null };
                        Reload();
                    }
                    o["target"] = new { absentBefore, boxes = boxesBefore, insert = ins };
                }
                // the tokens follow the window/app theme or Windows, never the window's own TextFillColorPrimaryBrush
                // (ApplyThemeTokens overrides it): dark, then light, then dark again must each apply
                try
                {
#pragma warning disable WPF0001
                    var tmWas = w.ThemeMode;
                    w.ThemeMode = ThemeMode.Dark; w.ApplyBands(); bool? td1 = w.tokensDark;
                    w.ThemeMode = ThemeMode.Light; w.ApplyBands(); bool? td2 = w.tokensDark;
                    var fgLight = (w.Resources["TextFillColorPrimaryBrush"] as System.Windows.Media.SolidColorBrush)?.Color.ToString();
                    w.ThemeMode = ThemeMode.Dark; w.ApplyBands(); bool? td3 = w.tokensDark;
                    w.ThemeMode = tmWas; w.tokensDark = null; w.ApplyBands();
#pragma warning restore WPF0001
                    o["themeSwitch"] = new { dark = td1, light = td2, darkAgain = td3, primaryLight = fgLight };
                }
                catch (Exception tex) { o["themeSwitch"] = new { error = tex.Message }; }
                w.liveFixed = true; w.liveTemp = 70; w.liveRpm = 3500; Lay();
                o["live"] = new { map = w.chartMap, temp = 70, rpm = 3500, dots = Dots() };
                w.liveFixed = false; w.liveTemp = null; w.liveRpm = null; Reload();
                var sb = w.sliders.TryGetValue("$.hysteresisC", out var hs3) ? hs3 as NumberBox : null;
                // every number box tooltip (settings, curve and reactive), each reactive number's control, hint and group header,
                // and a reactive box's Shift step (restored after)
                o["tooltips"] = w.sliders.Where(kv => kv.Value is NumberBox).Select(kv => new KeyValuePair<string, NumberBox>(kv.Key, (NumberBox)kv.Value))
                    .Concat(w.reNum.Select(kv => new KeyValuePair<string, NumberBox>("$." + kv.Key, kv.Value)))
                    .GroupBy(kv => kv.Key).ToDictionary(g => g.Key, g => g.First().Value.Tip);
                string GroupAbove(DependencyObject e)
                {
                    DependencyObject d = e, p;
                    while ((p = LogicalTreeHelper.GetParent(d)) != null && p != w.settingsPanel) d = p;
                    if (p == null) return null;
                    string g = null;
                    foreach (UIElement c in w.settingsPanel.Children) { if (c is TextBlock t && SettingGroups.Contains(t.Text)) g = t.Text; if (c == d) return g; }
                    return null;
                }
                o["reactive"] = w.reNum.Select(kv => new { key = kv.Key, type = kv.Value.GetType().Name, group = GroupAbove(kv.Value), hint = kv.Value.Hint,
                    step = kv.Value.Field.Step, min = kv.Value.Minimum, max = kv.Value.Maximum }).ToList();
                if (w.reNum.TryGetValue("boostRpm", out var rbox))
                {
                    double b0 = rbox.Value; rbox.OnKey(Key.Up, false); double b1 = rbox.Value; rbox.OnKey(Key.Up, true); double b2 = rbox.Value;
                    o["reactiveStep"] = new { key = "boostRpm", step = rbox.Field.Step, before = b0, up = b1, shiftUp = b2 };
                    w.LoadReactiveUi();
                }
                var fromV = sb?.Value ?? 0;
                sb?.OnKey(Key.Up, false);
                var edit = w.Changed();
                var res = ConfigStore.Save(cfg, edit);
                o["save"] = new { changed = edit.Count, from = fromV, to = sb?.Value ?? 0, result = res?.ToString() };
            }
            catch (Exception ex) { o["error"] = ex.ToString(); }
            File.WriteAllText(outPath, System.Text.Json.JsonSerializer.Serialize(o, new System.Text.Json.JsonSerializerOptions { WriteIndented = true }));
            return o.ContainsKey("error") ? 1 : 0;
        }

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
            // InsertMissing: a target box shown for a key the file lacks adds that key once its value leaves the default
            var e = new ConfigEdit { InsertMissing = true };
            foreach (var kv in sliders)
                if (!IsCurveKey(kv.Key) && Math.Abs(kv.Value.Value - loaded[kv.Key]) > 1e-9) e.Numbers[kv.Key] = kv.Value.Value;
            var cur = ConfigStore.CurveOf(Current());
            if (!ConfigStore.SameCurve(cur, ConfigStore.CurveOf(loaded))) e.Curve = cur;
            var rx = ReadReactiveUi(null);
            if (!rx.SameAs(loadedReactive)) e.Reactive = rx;
            if (cpuSourceBox.IsEnabled && cpuSourceBox.SelectedItem is ComboBoxItem ci && ci.Tag is string src &&
                loadedTexts.TryGetValue("$.cpuSource", out var was) && !string.Equals(src, was.Trim(), StringComparison.OrdinalIgnoreCase))
                e.Strings["$.cpuSource"] = src;
            return e;
        }

        // below these widths the point table stacks temp above fan and a settings row puts its label above the slider
        // (NarrowRow: the form grid fits form.label plus a box in the 40% side panel, so it stacks only under 280 px)
        const double NarrowTable = 440, NarrowRow = 280;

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
                string[] heads = { "#", NumberBox.WithUnit("Temp", cf.Count > 0 ? cf[0].Unit : null), NumberBox.WithUnit("Fan", cf.Count > 1 ? cf[1].Unit : null) };
                var hds = new TextBlock[heads.Length];
                var cells = new List<UIElement[]>();
                for (int c = 0; c < heads.Length; c++)
                {
                    var hd = new TextBlock { Text = heads[c], FontSize = Tokens.TextDense, Margin = new Thickness(c == 0 ? 0 : Tokens.S2, 0, 0, Tokens.S1) };
                    hd.SetResourceReference(TextBlock.ForegroundProperty, "TextFillColorSecondaryBrush");
                    Grid.SetColumn(hd, c); table.Children.Add(hd); hds[c] = hd;
                }
                for (int i = 0; i < pts.Count; i++)
                {
                    int idx = i;
                    var hairline = new Border { BorderThickness = new Thickness(0, Tokens.Hairline, 0, 0), IsHitTestVisible = false };
                    hairline.SetResourceReference(Border.BorderBrushProperty, "DividerStrokeColorDefaultBrush");
                    Grid.SetColumnSpan(hairline, 4); table.Children.Add(hairline);
                    var num = new TextBlock { Text = (i + 1).ToString(CultureInfo.InvariantCulture), FontWeight = FontWeights.SemiBold, VerticalAlignment = VerticalAlignment.Center };
                    table.Children.Add(num);
                    var temp = SliderRow(cf[2 * i], pts[i][0], false, true);
                    var fan = SliderRow(cf[2 * i + 1], pts[i][1], false, true);
                    table.Children.Add(temp); table.Children.Add(fan);
                    var rm = new Button
                    {
                        Content = "", FontFamily = new FontFamily("Segoe Fluent Icons, Segoe MDL2 Assets"), FontSize = Tokens.TextDense, Width = Tokens.TargetMin, Height = Tokens.TargetMin,
                        Padding = new Thickness(0), Margin = new Thickness(Tokens.S2, Tokens.S1, 0, Tokens.S1), IsEnabled = pts.Count > 2, ToolTip = $"Remove point {i + 1}"
                    };
                    AutomationProperties.SetName(rm, $"Remove point {i + 1}");
                    // a trash glyph (glyph.delete), never an unexplained cross, in the steppers' icon font at text.icon, size
                    // target.min; tooltip and accessible name "Remove point N"
                    rm.Width = rm.Height = Tokens.TargetMin; rm.Content = Tokens.GlyphTrash; rm.FontFamily = IconFont; rm.FontSize = Tokens.TextIcon;
                    rm.HorizontalContentAlignment = HorizontalAlignment.Center; rm.VerticalContentAlignment = VerticalAlignment.Center;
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
                    // narrow: one header names both units, "Temp (°C) and fan (rpm)"; wide: each column header has its own
                    hds[1].Text = narrow ? heads[1] + " and " + char.ToLowerInvariant(heads[2][0]) + heads[2].Substring(1) : heads[1];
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
                // an older source an existing config names stays as it is (byte for byte) until LibreHardwareMonitor is picked
                // short text so the closed box (about 200 px wide at 480) shows it whole; the tooltip says where it comes from
                sel = new ComboBoxItem { Content = "Older source (kept)", ToolTip = "Older CPU temp source from fan-curve.json (kept)", Tag = src };
                cpuSourceBox.Items.Add(sel);
            }
            cpuSourceBox.SelectedItem = sel;
            cpuSourceBox.IsEnabled = hasSrc;
            // a config on LibreHardwareMonitor (the default) shows no source control: there is nothing to choose
            var legacy = hasSrc && src.Length > 0 && src != "lhm" ? Visibility.Visible : Visibility.Collapsed;
            if (srcBlockRef != null) { srcBlockRef.Visibility = legacy; srcNoteRef.Visibility = legacy; }
        }

        // ---- reactive + location (Settings) ----
        UIElement BuildReactiveUi()
        {
            // compact: one row per reactive switch (the switch, then its numbers), then two location rows (the page stays < 2400 px at 640)
            var box = new StackPanel { Margin = new Thickness(0, Tokens.S2, 0, 0) };
            RoutedEventHandler changed = (s, e) => { if (!building) { RefreshLocationText(); Validate(); } };
            foreach (var sw in ReactiveStore.Switches)
            {
                var row = new WrapPanel { Margin = new Thickness(0) };
                var cb = new CheckBox { Content = sw.Label, ToolTip = sw.Tip, Width = 150, VerticalAlignment = VerticalAlignment.Center };
                AutomationProperties.SetName(cb, sw.Label);
                cb.Checked += changed; cb.Unchecked += changed;
                reSwitch[sw.Key] = cb; row.Children.Add(cb);
                var subs = new List<UIElement>();
                foreach (var f in ReactiveStore.Fields.Where(x => x.Switch == sw.Key))
                {
                    // a number box like the settings above (steppers inside it, Shift by 5 steps, the range only when bad); min, max and
                    // step come from this ReactiveStore field, the table the script's clamps match, never a second copy
                    var nf = new Field("$." + f.Key, f.Label, f.Min, f.Max, f.Step, f.Unit);
                    var tb = new NumberBox(nf, false)
                    {
                        Minimum = f.Min, Maximum = f.Max, TickFrequency = f.Step, IsSnapToTickEnabled = true,
                        SmallChange = f.Step, LargeChange = f.Step * 5, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(Tokens.S2, 0, 0, 0),
                    };
                    tb.Value = f.Default;
                    AutomationProperties.SetName(tb, f.Label);
                    tb.ValueChanged += (s, e) => { if (!building) Validate(); };
                    reNum[f.Key] = tb;
                    // a sub-option row of the form grid: its label indented 24 px under its switch, its box in the shared
                    // control column, off while the switch is off
                    var cell = new Grid { MinHeight = Tokens.RowForm, ToolTip = f.Tip };
                    cell.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(Tokens.FormLabel) });
                    cell.ColumnDefinitions.Add(new ColumnDefinition());
                    // "Name (unit)"; the unit is one unbreakable piece, so a wrapped label never splits "(°C)" across lines
                    var subLabel = new TextBlock { VerticalAlignment = VerticalAlignment.Center, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(Tokens.S6, 0, Tokens.S2, 0) };
                    subLabel.Inlines.Add(new System.Windows.Documents.Run(f.Label));
                    if (!string.IsNullOrEmpty(f.Unit))
                    {
                        subLabel.Inlines.Add(new System.Windows.Documents.Run(" "));
                        subLabel.Inlines.Add(new System.Windows.Documents.InlineUIContainer(new TextBlock { Text = $"({f.Unit})" }) { BaselineAlignment = BaselineAlignment.Baseline });
                    }
                    cell.Children.Add(subLabel);
                    Grid.SetColumn(tb, 1); tb.VerticalAlignment = VerticalAlignment.Center; tb.HorizontalAlignment = HorizontalAlignment.Left; tb.MaxWidth = Tokens.BoxMax;
                    tb.SetBinding(IsEnabledProperty, new System.Windows.Data.Binding("IsChecked") { Source = cb });
                    cell.Children.Add(tb);
                    subs.Add(cell);
                }
                var grp = GroupOf(sw.Key);
                if (!reGroupRows.TryGetValue(grp, out var gl)) reGroupRows[grp] = gl = new List<UIElement>();
                gl.Add(row); gl.AddRange(subs);
            }

            const string privacyTip = "The outdoor temp is fetched for this place (Open-Meteo); it moves the Room (est.) value. No IP lookup; only the place rounded to 2 decimals (about 1 km) leaves the PC. Room-temp floor off = nothing is fetched.";
            locModeBox.Items.Add(new ComboBoxItem { Content = "Auto (this PC)", Tag = ReactiveStore.ModeAuto });
            locModeBox.Items.Add(new ComboBoxItem { Content = "Manual", Tag = ReactiveStore.ModeManual });
            locModeBox.MinWidth = 130; locModeBox.Margin = new Thickness(0, 0, Tokens.S2, 0); AutomationProperties.SetName(locModeBox, "Location mode");
            locModeBox.ToolTip = "Auto: Windows location of this PC, only when Windows already allows it (never a prompt); else the manual city. Manual: the city searched below. " + privacyTip;
            locModeBox.SelectionChanged += (s, e) =>
            {
                if (building) return;
                if (((locModeBox.SelectedItem as ComboBoxItem)?.Tag as string) == ReactiveStore.ModeAuto && uiAuto == null && !headless) _ = DetectLocation(false);
                RefreshLocationText(); Validate();
            };
            detectBtn.Content = "Detect now"; detectBtn.Padding = Tokens.PadButton;
            detectBtn.ToolTip = "Reads the Windows location now (only if already allowed; no prompt). Rounded to 2 decimals, about 1 km.";
            detectBtn.Click += async (s, e) => await DetectLocation(false);
            detectBtn.Margin = new Thickness(0, 0, Tokens.S3, 0);
            var row1 = new WrapPanel { Margin = new Thickness(0, Tokens.S2, 0, 0) };
            row1.Children.Add(new TextBlock { Text = "Location", FontSize = Tokens.TextBody, FontWeight = FontWeights.SemiBold, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, Tokens.S2 + Tokens.S0, 0), ToolTip = privacyTip });
            row1.Children.Add(locModeBox); row1.Children.Add(detectBtn);

            citySearch.Width = 130; citySearch.Margin = new Thickness(0, 0, Tokens.S2, 0); citySearch.VerticalContentAlignment = VerticalAlignment.Center;
            citySearch.ToolTip = "Manual city (also the fallback when auto cannot locate): a name searched with the Open-Meteo geocoding API, then pick and Use"; AutomationProperties.SetName(citySearch, "City search");
            citySearch.KeyDown += async (s, e) => { if (e.Key == System.Windows.Input.Key.Enter) await SearchCity(); };
            citySearchBtn.Content = "Search"; citySearchBtn.Padding = new Thickness(Tokens.S3, Tokens.S1, Tokens.S3, Tokens.S1); citySearchBtn.Margin = new Thickness(0, 0, Tokens.S2, 0);
            citySearchBtn.Click += async (s, e) => await SearchCity();
            cityResults.MinWidth = 170; cityResults.Margin = new Thickness(0, 0, Tokens.S2, 0); AutomationProperties.SetName(cityResults, "City results");
            cityUseBtn.Content = "Use"; cityUseBtn.Padding = new Thickness(Tokens.S3, Tokens.S1, Tokens.S3, Tokens.S1); cityUseBtn.IsEnabled = false;
            cityUseBtn.Click += (s, e) => UseCity();
            foreach (var (lbl, tb) in new[] { ("Lat", latBox), ("Lon", lonBox) })
            {
                string full = lbl == "Lat" ? "Latitude" : "Longitude";
                tb.Width = 76; tb.VerticalContentAlignment = VerticalAlignment.Center; AutomationProperties.SetName(tb, full);
                tb.ToolTip = full + " of the manual city, editable";
                tb.TextChanged += (s, e) => { if (!building) { RefreshLocationText(); Validate(); } };
                var cell = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, Tokens.S0, Tokens.S3, Tokens.S0), ToolTip = tb.ToolTip };
                cell.Children.Add(new TextBlock { Text = lbl, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, Tokens.S1, 0) });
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
                foreach (var kv in reNum) kv.Value.Value = loadedReactive.Num[kv.Key];
                locModeBox.SelectedIndex = loadedReactive.LocationMode == ReactiveStore.ModeManual ? 1 : 0;
                uiManual = loadedReactive.Manual.Copy();
                uiAuto = ReactiveStore.SourceOf(loadedReactive) == "auto" ? loadedReactive.Location.Copy() : null;
                SetLatLon(uiManual);
            }
            finally { building = was; }
            RefreshLocationText(); UpdateAmbient();
            // refresh at app start (never in the headless modes: tests stub the locator and run it through the CLI)
            // posted like the start checks: LoadConfig runs from the constructor before app.Run (no synchronization context),
            // so an un-posted start resumed off the UI thread and left "Detecting..." and a disabled Detect button forever
            if (!headless && !startDetected) { startDetected = true; if (loadedReactive.LocationMode == ReactiveStore.ModeAuto) PostCheck(() => DetectLocation(true)); }
        }

        // the reactive settings as the controls have them; a number that does not parse is an error (and keeps the loaded value)
        ReactiveSettings ReadReactiveUi(List<string> errs)
        {
            var s = loadedReactive.Copy();
            foreach (var kv in reSwitch) s.On[kv.Key] = kv.Value.IsChecked == true;
            foreach (var f in ReactiveStore.Fields)
            {
                if (!reNum.TryGetValue(f.Key, out var tb)) continue;
                // the box holds a number already (typing is parsed, snapped and clamped by the box)
                s.Num[f.Key] = ReactiveStore.Clamp(f, tb.Value);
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
            // the outdoor temp the script uses: fresh, dated at most 10 min ahead, of the location set (FreshTempC)
            // Room (est.): the indoor estimate as fan-curve.ps1 computes it (and logs it as ambient=indoor X C), v1.2.3:
            // min(outdoor + roomRiseC, roomTempC) held in 10..40 (an unheated room sits a few degrees over a cold outdoor
            // temp; the AC holds roomTempC when it is hot), roomTempC alone with a fixed room or no fresh outdoor temp
            // (ReactiveStore.IndoorEstimate); the outdoor temp shows only in this detail caption
            // Room-temp floor off: fan-curve.ps1 applies no room floor, so the card and its caption leave the header
            // (they come back on the next refresh once the floor is switched on and saved)
            if (!DriveParams(cfgPath).AmbientOn)
            {
                ambGroup.Visibility = Visibility.Collapsed;
                SetStat(roomText, "-", ""); ambText.Text = "";
                ApplyBands();
                return;
            }
            ambGroup.Visibility = Visibility.Visible;
            var ip = ReactiveStore.IndoorParams(cfgPath);
            double? outC = a?.FreshTempC;
            double est = ReactiveStore.IndoorEstimate(ip, outC);
            SetStat(roomText, Shown.Temp(est), "°C");
            // every "4.0 °C" of the caption stays on one line at any width: a no-break space before the ° and a word joiner
            // (U+2060) between the ° and the C (WPF wraps after a ° otherwise)
            string basis = "Room (est.) sets the fan floor: " + (ip.Fixed ? $"your fixed room temp {Shown.Temp(ip.Room)}\u00A0°\u2060C (roomTempFixed), the outdoor temp not used"
                : !outC.HasValue ? $"your room temp {Shown.Temp(ip.Room)}\u00A0°\u2060C, no fresh outdoor temp"
                : outC.Value + ip.Rise <= ip.Room ? $"outdoor +\u00A0{Shown.Temp(ip.Rise)}\u00A0°\u2060C (no heating), under your AC temp {Shown.Temp(ip.Room)}\u00A0°\u2060C"
                : $"your AC temp {Shown.Temp(ip.Room)}\u00A0°\u2060C (outdoor +\u00A0{Shown.Temp(ip.Rise)}\u00A0°\u2060C would be warmer)");
            ambText.Text = basis + (a == null ? " (no outdoor reading yet: the script writes ambient.json next to the config)"
                : a.NoPlace ? " (no location set: pick a city in Settings > Location)"
                : a.OtherPlace ? $" (the last outdoor reading, {a.Name}, is of another place than the location set: the script fetches a new one)"
                : a.Ahead ? $" (the last outdoor reading, {a.Name} {a.At.ToLocalTime():HH:mm}, is dated ahead of this PC's clock)"
                : a.Stale ? $" (the last outdoor reading, {a.Name} {a.At.ToLocalTime():HH:mm}, is over 2 h old)"
                : outC.HasValue ? $" (outdoor {Shown.Temp(outC.Value)}\u00A0°\u2060C, {a.Name}, updated {a.At.ToLocalTime():HH:mm})"
                : $" (no outdoor temp in the last reading, {a.Name})");
            ApplyBands();
        }

        // what drives the fan as fan-curve.ps1 reads it, read only: ambientEnabled (the script's Get-CfgOn rule: missing or
        // null = on, else ReactiveStore.ScriptOn: a JSON true, a string "true" (trimmed, any case) or the number 1 = on; else
        // off; the helper ReactiveStore.Load reads every switch with), mode "target"
        // (trimmed, any case; else curve), cpuTargetC 75, gpuTargetC 70, targetMarginC 3 (at least 0)
        public static (bool AmbientOn, bool Target, double CpuTarget, double GpuTarget, double Margin) DriveParams(string cfg)
        {
            bool amb = true, target = false; double cpu = 75, gpu = 70, margin = 3;
            try
            {
                var b = File.ReadAllBytes(cfg);
                int off = b.Length >= 3 && b[0] == 0xEF && b[1] == 0xBB && b[2] == 0xBF ? 3 : 0;
                using (var d = System.Text.Json.JsonDocument.Parse(new ReadOnlyMemory<byte>(b, off, b.Length - off)))
                {
                    var r = d.RootElement;
                    if (r.TryGetProperty("ambientEnabled", out var a) && a.ValueKind != System.Text.Json.JsonValueKind.Null)
                        amb = ReactiveStore.ScriptOn(a);
                    if (r.TryGetProperty("mode", out var m) && m.ValueKind == System.Text.Json.JsonValueKind.String)
                        target = string.Equals(m.GetString().Trim(), "target", StringComparison.OrdinalIgnoreCase);
                    // as the script's Get-CfgNum ([double]: "75" counts as 75)
                    double num(string k, double def) => r.TryGetProperty(k, out var v) && ReactiveStore.ScriptNum(v, out var x) && double.IsFinite(x) ? x : def;
                    cpu = num("cpuTargetC", 75); gpu = num("gpuTargetC", 70); margin = Math.Max(0, num("targetMarginC", 3));
                }
            }
            catch { }
            return (amb, target, cpu, gpu, margin);
        }

        // the built-in preset into the editor: curve, fan limits, averaging, every reactive switch on with its default
        void LoadBuiltIn()
        {
            bool was = building; building = true;
            try
            {
                foreach (var kv in ReactiveStore.WorkNumbers) if (sliders.TryGetValue(kv.Key, out var sl)) sl.Value = kv.Value;
                foreach (var kv in reSwitch) kv.Value.IsChecked = true;
                foreach (var f in ReactiveStore.Fields) if (reNum.TryGetValue(f.Key, out var tb)) tb.Value = f.Default;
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
            SyncPresetSelection();
            if (loadError != null)
            {
                errorText.Text = loadError; errorText.Visibility = Visibility.Visible; errorCount = 1;
                saveBtn.IsEnabled = revertBtn.IsEnabled = !actionBusy; saveBtn.IsEnabled = false;
                if (footer != null) footer.Visibility = Visibility.Visible;
                return;
            }
            UpdateCurveBounds();
            var errs = ConfigStore.Validate(Current(), targetShown);
            errs.AddRange(HeaderErrors());
            var rerr = new List<string>();
            ReadReactiveUi(rerr);
            errs.AddRange(rerr);
            errorCount = errs.Count;
            int changed = Changed().Count + (HeadersDirty ? 1 : 0);
            errorText.Text = string.Join("\n", errs);
            errorText.Visibility = errs.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
            int cellErrors = MarkCells();
            saveBtn.IsEnabled = errs.Count == 0 && cellErrors == 0 && changed > 0 && !actionBusy;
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
            // v1.1.0: the fan headers first; the running script reads them again within one poll (hot reload), so a
            // headers-only save never restarts the task
            string hdrMsg = null;
            if (HeadersDirty)
            {
                var he = SaveHeaders();
                if (he != null) { errorText.Text = he; errorText.Visibility = Visibility.Visible; return; }
                hdrMsg = "Fan headers saved; the running fan task applies them within one poll, no restart.";
                if (Changed().Count == 0) { saveText.Text = hdrMsg; Validate(); return; }
            }
            SaveResult r;
            try { r = ConfigStore.Save(cfgPath, Changed()); }
            catch (Exception ex) { saveText.Text = "Save failed: " + ex.Message; return; }
            if (r.Status == "invalid")
            {
                errorText.Text = string.Join("\n", r.Errors); errorText.Visibility = Visibility.Visible; return;
            }
            LoadConfig();
            if (r.Status == "unchanged") { saveText.Text = "Nothing changed."; return; }
            string msg = (hdrMsg != null ? hdrMsg + " " : "") + $"Saved {r.Changed.Count} value(s), previous file kept as {Path.GetFileName(cfgPath)}.bak.";
            // a config opened with --config is not the task's: never restart the live task for it
            if (!liveConfig) { saveText.Text = msg + " This is not the task's config, so the RazerFanCurve task was not restarted."; return; }
            // fan-curve.ps1 reads the config once at start, so a running task is restarted to pick it up
            if (!task.Running) { saveText.Text = msg + " Fan control is off; the script reads the new values when turned on."; return; }
            saveText.Text = msg + " Restarting the task so the script reads them.";
            // the task.Running read above is up to 3 s old: RestartIfRunning reads it again in the call that stops and
            // starts it, so a task turned off in Task Scheduler meanwhile stays off
            await RunAction(() => TaskControl.RestartIfRunning(), msg + " Task restarted, the script now uses them.", msg);
        }

        async Task SetTask(bool on) => await RunAction(on ? (Func<TaskState>)TaskControl.Start : TaskControl.Stop, null);

        async Task RunAction(Func<TaskState> act, string doneMsg, string savedMsg = null)
        {
            if (actionBusy || updating) return;
            actionBusy = true; stateSeq++;          // a state poll started before this action is now stale
            toggleBtn.IsEnabled = false; toggleBtn.Opacity = 0.5; Validate(); UpdateTray();
            TaskState st;
            try { st = await Task.Run(act); }
            catch (Exception ex) { st = new TaskState { State = "Error", Detail = ex.Message }; }
            actionBusy = false; stateSeq++;
            if (quitAfter) { ExitApp(); return; }
            ApplyState(st);
            // Save's message: the save itself stands, so keep it and add what the restart did when it did not come back
            if (doneMsg != null) saveText.Text = st.State == "Error" || (!st.Running && st.Detail.Length > 0) ? (savedMsg != null ? savedMsg + " Restart: " : "") + st.Detail : doneMsg;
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
            UpdateTray();
            if (!headless && !IsVisible && LastView != null) return;   // hidden: only the tray; showing the window reads it again
            string detail = st.Detail.Length > 0 ? ": " + st.Detail : "";
            switch (st.State)
            {
                case "Running": stateText.Text = "On: the RazerFanCurve task is running"; break;
                case "Ready": stateText.Text = "Off: the RazerFanCurve task is stopped"; break;
                case "Queued": stateText.Text = "Starting: the task is queued"; break;
                case "Disabled": stateText.Text = "The RazerFanCurve task is disabled in Task Scheduler"; break;
                case "NotFound": stateText.Text = "Not installed" + detail; break;
                // Error and Unknown in plain words like the after-update line (NotRunningLine); only a state outside the list is named
                case "Error": stateText.Text = "Could not read the fan task state" + detail; break;
                case "Unknown": stateText.Text = "The fan task state is not known" + detail; break;
                default: stateText.Text = "Task state " + st.State + detail; break;
            }
            string tip = st.Running ? "Fan task: on - click to turn off" : st.State == "Ready" ? "Fan task: off - click to turn on" : "Fan task: " + stateText.Text;
            toggleBtn.ToolTip = tip; AutomationProperties.SetName(toggleBtn, tip);
            toggleBtn.IsEnabled = st.CanToggle && !actionBusy;
            // ring and glyph colours ease to the new state in MotionStateMs, like the glow (gate r23 B3); the off ring uses the
            // strong stroke so the outline meets 3:1 (C-9); disabled or busy dims the whole toggle
            FadeBrush(b => powerRing.Stroke = b, powerRing.Stroke, st.Running ? "AccentFillColorDefaultBrush" : st.State == "Error" ? "SystemFillColorCriticalBrush" : "ControlStrongStrokeColorDefaultBrush");
            FadeBrush(b => powerGlyph.Foreground = b, powerGlyph.Foreground, st.Running ? "AccentFillColorDefaultBrush" : "TextFillColorSecondaryBrush");
            toggleBtn.Opacity = toggleBtn.IsEnabled ? 1 : 0.5;
            if (TryFindResource("AccentFillColorDefaultBrush") is System.Windows.Media.SolidColorBrush acc) powerGlow.Color = acc.Color;
            powerGlow.BeginAnimation(System.Windows.Media.Effects.DropShadowEffect.OpacityProperty,
                new DoubleAnimation(st.Running ? 0.6 : 0, TimeSpan.FromMilliseconds(Tokens.MotionStateMs)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } });
            stateDot.SetResourceReference(SH.Shape.FillProperty, st.Running ? "SystemFillColorSuccessBrush" : st.State == "Error" ? "SystemFillColorCriticalBrush" : "ControlStrongFillColorDefaultBrush");
            pillText.Text = PillWord(st.State);
            pill.SetResourceReference(Border.BackgroundProperty, st.Running ? "SystemFillColorSuccessBackgroundBrush" : st.State == "Error" ? "SystemFillColorCriticalBackgroundBrush" : "SubtleFillColorSecondaryBrush");
        }

        // set a fresh brush that animates from the current colour to the theme resource's colour over MotionStateMs
        void FadeBrush(Action<System.Windows.Media.Brush> set, System.Windows.Media.Brush cur, string key)
        {
            if (!(TryFindResource(key) is System.Windows.Media.SolidColorBrush to)) return;
            var from = cur is System.Windows.Media.SolidColorBrush cb ? cb.Color : to.Color;
            var b = new System.Windows.Media.SolidColorBrush(from); set(b);
            b.BeginAnimation(System.Windows.Media.SolidColorBrush.ColorProperty,
                new ColorAnimation(to.Color, TimeSpan.FromMilliseconds(Tokens.MotionStateMs)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } });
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

        // the refresh while the window is hidden: nothing is drawn (showing the window runs a whole refresh); only what the tray
        // needs is read: the running profile for its tip and menu, and a new cooling warning for its toast
        void RefreshHidden()
        {
            fanStatus = FanStatus.Read(cfgPath);
            if (fanStatus != null && (fansOff || fanStatus.Old(DateTime.Now))) fanStatus = null;
            ToastNewHealth(HealthAndClock().Items);
            LoadProfileSet();
            ctl = ControlState.Read(cfgPath);
            autoSt = AutoState.Read(cfgPath);
            UpdateTrayProfile();
        }

        void RefreshLogs()
        {
            // LastView: the constructor's first refresh always fills the window
            if (!headless && !IsVisible && LastView != null) { RefreshHidden(); return; }
            LiveView v = null; string logErr = null;
            try { v = LogTail.Read(cfgPath); }
            catch (Exception ex) { logErr = ex.Message; }
            // the log's fan backend (razer) hides Fans before the dashboard reads fan-status.json
            if (v != null) logBackend = v.Source.Backend;
            UpdateFansOff();
            RefreshFans();
            RefreshProfiles();
            if (logErr != null) { lastText.Text = "Log read failed: " + logErr; return; }
            LastView = v;
            var r = v.Reading;
            // every shown number through Shown (temps one decimal, rpm whole): the log carries the sensor's raw float
            SetStat(cpuText, r == null ? "" : Shown.Temp(r.Cpu), "°C");
            SetStat(gpuText, r == null ? "" : Shown.Temp(r.Gpu), "°C");
            SetStat(rpmText, r == null ? "" : Shown.Whole(r.Rpm), "rpm");
            UpdateAmbient();
            if (!liveFixed)
            {
                liveTemp = r != null && double.TryParse(Convert.ToString((object)r.Avg, CultureInfo.InvariantCulture), NumberStyles.Float, CultureInfo.InvariantCulture, out var lt) ? lt : (double?)null;
                liveRpm = r != null && int.TryParse(r.Rpm, NumberStyles.Integer, CultureInfo.InvariantCulture, out var lr) ? lr : (int?)null;
            }
            // the caption is set by DrawChart (WhyCaption), from the same actual rpm and curve value its markers show
            whyLine = r == null || r.State == "exit" || r.State == "fallback" ? null : r.Line;
            whyText.Text = ""; whyText.Visibility = Visibility.Collapsed;
            DrawChart();
            metaText.Text = r == null ? "No reading in " + v.LogPath + " yet"
                : r.State == "exit" ? $"The script exited at {r.Time} and left the fan at {Shown.Whole(r.Rpm)} rpm"
                : r.State == "fallback" ? $"Fallback fan {Shown.Whole(r.Rpm)} rpm at {r.Time}, after repeated errors"
                : r.State == "monitor" ? $"Monitor only: the curve asks for {Shown.Whole(r.Target)} rpm, nothing was written (logged {r.Time})"
                : $"Curve input {Shown.Temp(r.Avg)} °C (the hotter of CPU and GPU, smoothed), logged {r.Time}";
            sourceText.Text = SourceLine(v.Source);
            var cs = v.Source;
            // never a silent fall to GPU only: the source line says so, and a missing PawnIO driver shows its install step
            if (cs.Now == "gpu-only") sourceText.Text = "CPU temp not readable: the fan follows the GPU temp only. " + sourceText.Text;
            // the driver note says GPU only only when the CPU temp would come from LibreHardwareMonitor: redraw it when that changes
            if (driverState != null && !driverBusy && driverState.LhmCpu != LhmCpu()) ShowDriver();
            fanCtlText.Text = BackendLine(cs);

            firstRunBox.Visibility = !loadedReactive.Location.IsSet && !loadedReactive.Manual.IsSet ? Visibility.Visible : Visibility.Collapsed;
            lastText.Text = v.LastLine.Length == 0 ? "" : "Last log line: " + Shown.Line(NoHumidity(v.LastLine));
            watchBox.Text = v.Watch.Count == 0 ? "(no cpu watch entries)" : string.Join(Environment.NewLine, v.Watch.Select(Shown.Line));
        }

        // the humidity strip and outdoor= relabel live in LogText (ConfigStore.cs), shared with the --tail CLI
        internal static string NoHumidity(string line) => LogText.NoHumidity(line);

        // the curve as fan-curve.ps1 reads it: flat below the first point, straight lines between points, flat above the last
        void DrawChart()
        {
            chart.Children.Clear(); chartTexts.Clear(); chartMap = null;
            double w = chart.ActualWidth, h = chart.ActualHeight;
            if (w < 120 || h < 80) return;
            List<double[]> pts;
            try { pts = ConfigStore.CurveOf(Current()); } catch { return; }
            if (pts == null || pts.Count == 0) return;
            var ci = CultureInfo.InvariantCulture;
            double t0 = Math.Min(30, Math.Floor(pts[0][0] / 10) * 10), t1 = Math.Max(100, Math.Ceiling(pts[pts.Count - 1][0] / 10) * 10);
            double lo = Math.Min((double)ConfigStore.HwMinRpm, pts.Min(p => p[1])), hi = Math.Max((double)ConfigStore.HwMaxRpm, pts.Max(p => p[1]));
            lo = Math.Floor(lo / 500) * 500; hi = Math.Ceiling(hi / 500) * 500; if (hi - lo < 500) hi = lo + 500;
            var spec = new PlotSpec
            {
                Canvas = chart, Dump = LayoutDumpPath, Pts = pts, T0 = t0, T1 = t1, Lo = lo, Hi = hi, Step = hi - lo > 3000 ? 1000 : 500,
                YTitle = "rpm", XTitle = "Temperature (°C)", Now = liveTemp, Actual = liveRpm, SameWithin = 50,
            };
            if (liveRpm is int fr && liveTemp is double now && now >= t0 && now <= t1)
            {
                // the curve value at the live temp (as the script reads the curve) and the actual fan rpm, side by side
                double mnR = ConfigStore.HwMinRpm, mxR = ConfigStore.HwMaxRpm;
                try { var cur = Current(); if (cur.TryGetValue("$.minRpm", out var a1)) mnR = a1; if (cur.TryGetValue("$.maxRpm", out var a2)) mxR = a2; } catch { }
                double cv = CurveRpmAt(pts, now, mnR, mxR);
                Dictionary<string, double> cfgNow = null;
                try { cfgNow = Current(); } catch { }
                whyText.Text = WhyCaption(whyLine, fr, (int)Math.Round(cv), cfgNow);
                whyText.Visibility = whyText.Text.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
                if (!string.IsNullOrEmpty(LayoutDumpPath)) { try { File.WriteAllText(LayoutDumpPath + ".why.txt", whyText.Text); } catch { } }
                spec.Curve = cv;
                spec.ActualText = "fan " + Shown.Whole(fr) + " rpm (actual)";
                spec.CurveText = "curve " + Shown.Whole(cv) + " rpm";
                spec.MergedText = "curve " + Shown.Whole(cv) + " / fan " + Shown.Whole(fr) + " rpm";
            }
            else if (liveRpm is int fl) spec.LineText = "fan " + Shown.Whole(fl) + " rpm";
            chartMap = PlotCurve(spec);
        }

        // one curve chart as every chart in the app draws it (the Curve chart's rpm curve, each Fan curves chart's percent
        // curve, the Settings > Fans header chart): one copy of the drawing, so the charts never drift apart
        sealed class PlotSpec
        {
            public Canvas Canvas;
            // the FANCURVE_CHART_LAYOUT dump base for this chart (null: no dump)
            public string Dump;
            // the curve as drawn: [temp, value] with the value in the y axis unit (rpm, percent)
            public List<double[]> Pts;
            public double T0, T1, Lo, Hi, Step;
            public string YTitle, XTitle;
            // the live temp (the "now" line), the actual or set value (the ring and the dashed actual line through it) and
            // the curve value at the live temp (the curve dot; null = none); one label when the two are within SameWithin
            public double? Now, Actual, Curve;
            public double SameWithin;
            public string ActualText, CurveText, MergedText;
            // the ring's last label when neither the two labels nor the merged one find a free spot (null = unlabelled then)
            public string ShortText;
            // the actual line's label when the live temp is not on the chart (null = no actual line then)
            public string LineText;
        }

        // the chart: gridlines with their numbers and the unit title over them, x ticks every 10 °C (20 when tight) with the
        // axis title on its own row, the dashed "now" line at the live temp with its "now N °C" label in the top margin, the
        // curve dot and the actual ring on it with their labels, the dashed actual line through the ring (broken around every
        // label and point number), then the curve with its numbered points on top. Labels keep off the dots, the point
        // numbers, each other, the curve line and the "now" line. Returns the plot mapping { L, T, pw, ph, t0, t1, lo, hi },
        // null when the canvas is too small or there is no curve
        double[] PlotCurve(PlotSpec s)
        {
            var cvs = s.Canvas; plotCanvas = cvs; plotDump = s.Dump; plotSegs.Clear();
            cvs.Children.Clear(); chartTexts.Clear();
            double w = cvs.ActualWidth, h = cvs.ActualHeight > 0 ? cvs.ActualHeight : cvs.Height;
            var pts = s.Pts;
            if (w < 120 || h < 80 || pts == null || pts.Count == 0) return null;
            var ci = CultureInfo.InvariantCulture;
            double t0 = s.T0, t1 = s.T1, lo = s.Lo, hi = s.Hi;
            // B holds two rows under the plot: the tick numbers, then the axis title on its own line
            const double L = 48, R = 16, T = 24, B = 44;
            double pw = w - L - R, ph = h - T - B;
            Func<double, double> X = t => L + (t - t0) / (t1 - t0) * pw;
            Func<double, double> Y = r => T + (1 - (r - lo) / (hi - lo)) * ph;
            var map = new double[] { L, T, pw, ph, t0, t1, lo, hi };
            // the unit title one row over the top gridline's number (its box ends where that number's begins)
            AddLabel(s.YTitle, 0, Math.Min(0, T - 9 - LabelH), L - 8, TextAlignment.Right);
            for (double r = lo; r <= hi + 0.5; r += s.Step)
            {
                AddLine(L, Y(r), L + pw, Y(r), "DividerStrokeColorDefaultBrush", false);
                AddLabel(Shown.Whole(r), 0, Y(r) - 9, L - 8, TextAlignment.Right);
            }
            // x ticks: numbers only in 32 px boxes centred on the tick, every 10 °C (every 20 when 10 °C is under 40 px),
            // so neighbours keep a gap at 480 px; the unit goes in an axis title on the row below the ticks, centred
            // under the plot, so it never shares a line with the first or the last tick at any width
            double tStep = pw / ((t1 - t0) / 10) >= 40 ? 10 : 20;
            for (double t = t0; t <= t1 + 0.5; t += tStep)
                AddLabel(Shown.Whole(t), X(t) - 16, T + ph + 8, 32, TextAlignment.Center);
            double xw = Math.Min(pw, Math.Max(140, LabelWidth(s.XTitle) + 2));
            AddLabel(s.XTitle, L + pw / 2 - xw / 2, T + ph + 26, xw, TextAlignment.Center);
            // the curve as drawn (flat to both edges): labels keep off its segments
            var curvePts = new List<Point> { new Point(X(t0), Y(pts[0][1])) };
            foreach (var p in pts) curvePts.Add(new Point(X(p[0]), Y(p[1])));
            curvePts.Add(new Point(X(t1), Y(pts[pts.Count - 1][1])));
            for (int i = 1; i < curvePts.Count; i++) plotSegs.Add((curvePts[i - 1], curvePts[i]));
            var dots = pts.Select(p => new Point(X(p[0]), Y(p[1]))).ToList();
            bool nowOn = s.Now is double nv && nv >= t0 && nv <= t1;
            // the live markers (the set or actual ring, the curve dot): a point number never sits on one; it moves under its
            // dot when the spot above is taken by a marker (a held header's ring sits right over a point)
            var markRects = new List<Rect>();
            if (nowOn && s.Actual is double fa0)
            {
                markRects.Add(new Rect(X(s.Now.Value) - 9, Y(Math.Max(lo, Math.Min(hi, fa0))) - 9, 18, 18));
                if (s.Curve is double cv0) markRects.Add(new Rect(X(s.Now.Value) - 6, Y(Math.Max(lo, Math.Min(hi, cv0))) - 6, 12, 12));
            }
            Rect NumBox(double x, double y)
            {
                var up = new Rect(x - 12, Math.Max(0, y - 26), 24, LabelH);
                // above, else under, right, left of its dot, else further under; the first that no marker touches
                foreach (var c in new[] { up, new Rect(x - 12, y + 8, 24, LabelH), new Rect(x + 7, y - LabelH / 2, 24, LabelH), new Rect(x - 31, y - LabelH / 2, 24, LabelH), new Rect(x - 12, y + 16, 24, LabelH), new Rect(x + 11, y - LabelH / 2, 24, LabelH), new Rect(x - 35, y - LabelH / 2, 24, LabelH), new Rect(x + 11, y + 4, 24, LabelH), new Rect(x - 35, y + 4, 24, LabelH) })
                    if (c.Top >= 0 && c.Bottom <= T + ph && c.Left >= 0 && !markRects.Any(m => m.IntersectsWith(c)) && !OnNow(c)) return c;
                return up;
            }
            // the dashed "now" line never runs through a point number: the number's ink (the middle 12 px of its box) keeps
            // clear of the line inside the plot
            bool OnNow(Rect c)
            {
                if (!nowOn) return false;
                double xn = X(s.Now.Value);
                return xn > c.X + 5 && xn < c.X + 19 && c.Bottom > T;
            }
            var nums = pts.Select(p => NumBox(X(p[0]), Y(p[1]))).ToList();
            // the markers are drawn over the curve points (a curve dot under a point stays visible)
            var front = new List<UIElement>();
            if (nowOn)
            {
                double now = s.Now.Value;
                AddLine(X(now), T, X(now), T + ph, "TextFillColorSecondaryBrush", true);
                plotSegs.Add((new Point(X(now), T), new Point(X(now), T + ph)));
                // "now N °C" in the top margin beside its line, never on a point number (a dot near the top has its number at y 0)
                string nowText = "now " + Shown.TempC(now);
                var nowBox = NowLabelBox(X(now), LabelWidth(nowText) + 2, L, pw, nums);
                AddLabel(nowText, nowBox.Left, 0, nowBox.Width, TextAlignment.Left);
                if (s.Actual is double fr)
                {
                    double ya = Y(Math.Max(lo, Math.Min(hi, fr)));
                    var marks = new List<(string, double, double)> { (s.ActualText, ya, 8) };
                    if (s.Curve is double cv)
                    {
                        double yc = Y(Math.Max(lo, Math.Min(hi, cv)));
                        // on a curve point the curve dot shrinks to 6 px so the point's own dot still shows around it
                        double cd = dots.Any(d => Math.Abs(d.X - X(now)) < 9 && Math.Abs(d.Y - yc) < 9) ? 6 : 10;
                        var cdot = new SH.Ellipse { Width = cd, Height = cd };
                        cdot.SetResourceReference(SH.Shape.FillProperty, "TextFillColorSecondaryBrush");
                        Canvas.SetLeft(cdot, X(now) - cd / 2); Canvas.SetTop(cdot, yc - cd / 2); cvs.Children.Add(cdot); front.Add(cdot);
                        if (Math.Abs(fr - cv) >= s.SameWithin) marks.Add((s.CurveText, yc, 5));
                    }
                    var act = new SH.Ellipse { Width = 16, Height = 16, StrokeThickness = 3, Fill = System.Windows.Media.Brushes.Transparent };
                    act.SetResourceReference(SH.Shape.StrokeProperty, "SystemFillColorCautionBrush");
                    Canvas.SetLeft(act, X(now) - 8); Canvas.SetTop(act, ya - 8); cvs.Children.Add(act); front.Add(act);
                    // the actual line runs through the ring; its label is the ring's label, and the line breaks around
                    // every label and point number it would cross
                    var fanBoxes = PlaceMarkerLabels(X(now), nowBox, L, T, pw, ph, dots, marks, s.MergedText ?? s.ActualText, nums, s.ShortText);
                    if (fanBoxes.Count == 0 && s.ShortText != null)
                        fanBoxes = PlaceMarkerLabels(X(now), nowBox, L, T, pw, ph, dots, new List<(string, double, double)> { (s.ShortText, ya, 8) }, s.ShortText, nums);
                    DrawFanLine(ya, L, pw, fanBoxes.Concat(nums), fanBoxes.Count > 0 ? fanBoxes[0] : (Rect?)null);
                }
            }
            // the actual value as a dashed line across the whole plot whenever it is known; with no live temp on the chart
            // it is labelled at a free end of the line
            if (s.Actual is double fl && !nowOn && s.LineText != null)
            {
                double yl = Y(Math.Max(lo, Math.Min(hi, fl)));
                var lb = PlaceFanLineLabel(s.LineText, yl, L, T, pw, ph, dots);
                DrawFanLine(yl, L, pw, nums.Concat(lb.IsEmpty ? new Rect[0] : new[] { lb }), lb.IsEmpty ? (Rect?)null : lb);
            }
            var line = new SH.Polyline { StrokeThickness = 2.5, StrokeLineJoin = PenLineJoin.Round };
            line.SetResourceReference(SH.Shape.StrokeProperty, "AccentFillColorDefaultBrush");
            foreach (var p in curvePts) line.Points.Add(p);
            cvs.Children.Add(line);
            for (int i = 0; i < pts.Count; i++)
            {
                double x = X(pts[i][0]), y = Y(pts[i][1]);
                var dot = new SH.Ellipse { Width = 12, Height = 12, StrokeThickness = 2 };
                dot.SetResourceReference(SH.Shape.FillProperty, "AccentFillColorDefaultBrush");
                dot.SetResourceReference(SH.Shape.StrokeProperty, "SolidBackgroundFillColorBaseBrush");
                Canvas.SetLeft(dot, x - 6); Canvas.SetTop(dot, y - 6);
                cvs.Children.Add(dot);
                // the number's box is its measured width (1 px each side), centred over the dot: two points a few degrees
                // apart keep their numbers apart (the label obstacles still keep the full 24 px around each number)
                string num = (i + 1).ToString(ci); double nw = LabelWidth(num) - 2;
                AddLabel(num, nums[i].Left + 12 - nw / 2, nums[i].Top, nw, TextAlignment.Center);
            }
            foreach (var el in front) { cvs.Children.Remove(el); cvs.Children.Add(el); }
            // tests: every drawn text (axis labels, point numbers, "now", marker and fan-line labels) with its box, the
            // plot, the curve dots and the curve line, for the headless overlap probe
            if (string.IsNullOrEmpty(s.Dump)) return map;
            try
            {
                File.WriteAllText(s.Dump + ".texts.json", System.Text.Json.JsonSerializer.Serialize(new
                {
                    plot = new[] { L, T, pw, ph },
                    texts = chartTexts.Select(c => new { text = c.Text, box = new[] { c.Box.X, c.Box.Y, c.Box.Width, c.Box.Height } }).ToList(),
                    dots = dots.Select(d => new[] { d.X, d.Y }).ToList(),
                    line = curvePts.Select(d => new[] { d.X, d.Y }).ToList(),
                    now = nowOn ? X(s.Now.Value) : (double?)null
                }));
            }
            catch { }
            return map;
        }

        // the caption under the chart ("Why the fan is not on the curve: ..."): fan = the actual rpm the chart's fan marker
        // shows, curve = the curve value at the live temp its curve dot shows; the rest comes from the newest log line. A
        // fan-curve.ps1 of 1.0.2 logs whyv="held= left= hfloor= settle= up= step= every= next= poll= ramp= boost= hc=" (exact);
        // an older one does not, so the held step (curve=), the ramp clock (ramp=hold Ns / down) and the room floor (floor=)
        // are read from its line, the hold left from its why text (else hysteresisHoldSec), the step, interval and poll from
        // the config, and the caption says "about". Only reasons that act now are named: the hold when it makes the time
        // longer than no hold, the ramp-down when it makes it longer than a direct drop. The time is the fan's own path from
        // the actual rpm: no drop below the held step until the hold ends, then one step per interval from the next drop,
        // rounded up to a poll; none while a boost runs (as fan-curve.ps1 Get-WhyEta)
        public static string WhyCaption(string line, int fan, int curve, IDictionary<string, double> cfg)
        {
            if (string.IsNullOrEmpty(line) || fan == curve) return "";
            var ic = CultureInfo.InvariantCulture;
            double Cf(string k, double d) => cfg != null && cfg.TryGetValue(k, out var x) && x > 0 ? x : d;
            string Tok(string s, string k)
            {
                var m = System.Text.RegularExpressions.Regex.Match(s, @"(?:^|\s)" + k + @"=([^\s""]*)");
                return m.Success ? m.Groups[1].Value : null;
            }
            double Num(string s, double d) => s != null && double.TryParse(s.TrimStart('+'), NumberStyles.Float, ic, out var x) ? x : d;
            int held, holdFloor, settle, boost; double left, step, every, next, poll; bool rampOn, approx; string hc;
            var wv = System.Text.RegularExpressions.Regex.Match(line, "whyv=\"([^\"]*)\"");
            if (wv.Success)
            {
                string s = wv.Groups[1].Value;
                approx = false;
                held = (int)Num(Tok(s, "held"), curve); left = Num(Tok(s, "left"), 0);
                step = Num(Tok(s, "step"), 100); every = Num(Tok(s, "every"), 15); next = Num(Tok(s, "next"), every); poll = Num(Tok(s, "poll"), 3);
                rampOn = Tok(s, "ramp") != "off"; boost = (int)Num(Tok(s, "boost"), 0); hc = Tok(s, "hc");
                holdFloor = (int)Num(Tok(s, "hfloor"), held);
                // the room floor or target mode lifts the settle point over the script's curve value: the same lift over the chart's
                double up = Num(Tok(s, "up"), curve);
                settle = curve + (int)Math.Max(0, Num(Tok(s, "settle"), up) - up);
            }
            else
            {
                string ct = Tok(line, "curve");
                if (ct == null) return "";
                approx = true;
                held = (int)Num(ct, curve); boost = (int)Num(Tok(line, "boost"), 0);
                int floor = (int)Num(Tok(line, "floor"), 0);
                step = Cf("$.rampDownStep", 100); every = Cf("$.rampDownEverySec", 15); poll = Cf("$.intervalSec", 3);
                hc = Shown.Temp(Cf("$.hysteresisC", 3));
                var lm = System.Text.RegularExpressions.Regex.Match(line, @"up to (\d+) s more");
                left = held > curve ? (lm.Success ? Num(lm.Groups[1].Value, 0) : Cf("$.hysteresisHoldSec", 60)) : 0;
                var rm = System.Text.RegularExpressions.Regex.Match(line, @"(?:^|\s)ramp=(.*?) final=");
                string rp = rm.Success ? rm.Groups[1].Value : "";
                var hm = System.Text.RegularExpressions.Regex.Match(rp, @"^hold (\d+)");
                rampOn = rp != "down direct" && !(cfg != null && cfg.TryGetValue("$.rampDownEnabled", out var ro) && ro == 0);
                next = hm.Success ? Num(hm.Groups[1].Value, every) : every;
                holdFloor = Math.Max(held, floor); settle = Math.Max(curve, floor);
            }
            if (step <= 0) rampOn = false;
            if (poll <= 0) poll = 1;
            double hl = held > curve && left > 0 ? left : 0;
            double Eta(double h, bool ramp)
            {
                if (fan <= settle) return 0;
                if (!ramp) return h > 0 && holdFloor > settle ? h : 0;
                double t = 0, lvl = fan, nx = Math.Max(0, next); int n = 0;
                while (lvl > settle && n++ < 1000)
                {
                    double low = nx < h ? holdFloor : settle;
                    if (low >= lvl) { nx = Math.Max(nx, h); continue; }
                    lvl = Math.Max(low, lvl - step); t = nx; nx += every;
                }
                return t;
            }
            string ab = approx ? "about " : "";
            string F(double v) => Shown.Short(v);
            var parts = new List<string>();
            bool down = boost == 0 && fan > settle;
            double eta = Eta(hl, rampOn);
            if (boost > 0) parts.Add($"boost: temp rising fast, +{boost} rpm");
            if (down && hl > 0 && eta > Eta(0, rampOn))
                parts.Add($"hysteresis: the curve step stays at {held} rpm (the curve at this temp is {curve} rpm) for {ab}{Shown.Whole(Math.Ceiling(hl))} s more"
                    + (string.IsNullOrEmpty(hc) ? "" : $" (temp within {hc} °C of the last step)"));
            // the room floor or target mode also when the fan already sits on it (fan = settle, nothing left to ramp down): a
            // hold of the same step changes nothing then, so the floor is the reason named (fan 3000, floor 3000, curve 2800)
            if (boost == 0 && settle > curve && fan >= settle) parts.Add($"the room floor or target mode keeps it at {settle} rpm, {settle - curve} over the curve");
            if (down && rampOn && eta > Eta(hl, false)) parts.Add($"slow ramp-down: easing down from {fan} rpm, -{Shown.Rpm(step)} rpm every {F(every)} s");
            if (down)
            {
                double e = Math.Ceiling(eta / poll - 1e-9) * poll;
                parts.Add($"{fan} -> {settle} rpm ({(settle == curve ? "the curve value" : "the curve value plus the room floor or target mode")}) "
                    + (e <= 0 ? "on the next poll" : $"in {ab}{F(e)} s"));
            }
            if (parts.Count == 0) parts.Add($"fan {fan} rpm, curve {curve} rpm");
            return "Why the fan is not on the curve: " + string.Join("; ", parts)
                + (approx ? " (about: this older fan-curve.ps1 does not log its hold timer or ramp clock, so they are read from its log line and the config)" : "");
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

        // the severity of each hero value: one scale for CPU and GPU from the saved curve (the one the script reads):
        // Cool below curve point 1's temp, Warm from it up to the temp where the curve reaches max fan, Hot at or above that;
        // Fan by its share of max rpm on the same bands (at or below point 1's rpm, the curve's floor where an idle fan sits,
        // so Cool is reachable; above it up to max fan; at max fan); Room (est.) neutral
        // unless above 30 °C (Warm). Each band is a colour (at least 4.5:1 on its theme's card) plus a word under the value.
        public enum Band { None, Cool, Warm, Hot }
        public const double RoomWarmC = 30;

        // the lowest temp (0.1 °C steps) where CurveRpmAt reaches maxRpm; a curve that never reaches max fan tops out at its last point
        public static double HotTempC(IList<double[]> pts, double minRpm, double maxRpm)
        {
            double last = pts[pts.Count - 1][0];
            for (double t = pts[0][0]; t <= last + 1e-9; t = Math.Round(t + 0.1, 1))
                if (CurveRpmAt(pts, t, minRpm, maxRpm) >= maxRpm) return t;
            return last;
        }

        // the top band is tested first in both, so a curve whose point 1 already sits at max fan (point 1 rpm = maxRpm,
        // point 1 temp = the max-fan temp) reads Hot at max fan, never Cool
        public static Band TempBand(double c, double warmC, double hotC) => c >= hotC ? Band.Hot : c < warmC ? Band.Cool : Band.Warm;
        public static Band FanBand(double rpm, double point1Rpm, double maxRpm) => rpm >= maxRpm ? Band.Hot : rpm <= point1Rpm ? Band.Cool : Band.Warm;

        // owner 2026-12-10: Cool blue, Warm orange, Hot red. Dark: blue 60CDFF, orange FFA44F, red FF7B72; light: blue 005A9E,
        // orange A04000, red A82317 (graphics: BandGraphic). Each stays 4.5:1 or more on its own card tint (BandTintDark / BandTintLight) and on the plain card
        static System.Windows.Media.Color BandColor(Band b, bool dark) =>
            b == Band.Cool ? (dark ? Tokens.CoolDark : Tokens.CoolLight)
            : b == Band.Warm ? (dark ? Tokens.WarmDark : Tokens.WarmLight)
            : (dark ? Tokens.HotDark : Tokens.HotLight);

        static System.Windows.Media.Color BandGraphic(Band b, bool dark) => dark ? BandColor(b, true)
            : b == Band.Cool ? Tokens.CoolGraphicLight : b == Band.Warm ? Tokens.WarmGraphicLight : Tokens.HotGraphicLight;

        // design tokens, one place (app/DESIGN.md lists the same names and values): band colours, spacing, radii, motion
        internal static class Tokens
        {
            public static readonly System.Windows.Media.Color CoolDark = Rgb(0x60, 0xCD, 0xFF), CoolLight = Rgb(0x00, 0x5A, 0x9E),
                WarmDark = Rgb(0xFF, 0xA4, 0x4F), WarmLight = Rgb(0xA0, 0x40, 0x00), HotDark = Rgb(0xFF, 0x7B, 0x72), HotLight = Rgb(0xA8, 0x23, 0x17);
            // a stat card is tinted with its band colour at this opacity (0..255) and edged with it (BandEdge px), so the state
            // reads from the whole card; the band word under the dial keeps colour from being the only signal
            public const byte BandTintDark = 31, BandTintLight = 20;
            // light theme graphics (dial arc, card edge, tint) in a brighter tone than the band text (non-text 3:1 or more on
            // the tinted card, C-10); the dark theme uses the text tone for both
            public static readonly System.Windows.Media.Color CoolGraphicLight = Rgb(0x00, 0x78, 0xD4), WarmGraphicLight = Rgb(0xCA, 0x5D, 0x00), HotGraphicLight = Rgb(0xC4, 0x2B, 0x1C);
            public const double BandEdge = 1, Hairline = 1, BoxMax = 240;
            // text tiers and the error colour per theme, opaque so they measure as rendered (C-15): each is 4.5:1 or more on
            // the page, card and subtle fills of its theme (ApplyThemeTokens puts them over the Fluent keys)
            public static readonly System.Windows.Media.Color TextSecondaryDark = Rgb(0xD0, 0xD0, 0xD0), TextSecondaryLight = Rgb(0x5C, 0x5C, 0x5C),
                TextTertiaryDark = Rgb(0xB8, 0xB8, 0xB8), TextTertiaryLight = Rgb(0x5C, 0x5C, 0x5C),
                // primary text: every text with no tier of its own inherits it from the window (a headless render has no
                // Fluent window style, so without it a title or a glyph would draw in the system default black)
                TextPrimaryDark = Rgb(0xFF, 0xFF, 0xFF), TextPrimaryLight = Rgb(0x1A, 0x1A, 0x1A),
                ErrorDark = Rgb(0xFF, 0x99, 0xA4), ErrorLight = Rgb(0xC4, 0x2B, 0x1C);
            public const double S0 = 2, S1 = 4, S2 = 8, S3 = 12, S4 = 16, S5 = 20, S6 = 24;
            public const double RadiusSm = 4, RadiusMd = 8, RadiusPill = 12;
            public const double TextBody = 14, TextDense = 12, TextCue = 12, TextIcon = 16, TextStat = 20, TextHero = 28, TextTitle = 28, TextDisplay = 40;
            public const double TargetMin = 32, SegmentedMax = 360;
            // CP-31 dials: diameter of the primary and the other stat dials, arc width; room dial range (HOW-TO-TUNE roomTempC)
            public const double DialStat = 72, DialStroke = 6, DialRoomMinC = 10, DialRoomMaxC = 40;
            // the CPU power card (v1.1.1): band edges in watts (light under PowerWarmW, busy up to PowerHotW, heavy from it)
            // and its dial range 0..DialPowerMaxW
            public const double PowerWarmW = 45, PowerHotW = 100, DialPowerMaxW = 150;
            // card.min: the narrowest stat card; StatGrid picks its even column count from it (app/DESIGN.md, Layout)
            public const double CardMin = 140;
            // the Settings panel (Z-22): 40% of the page, never under 320 or over 440; the dashboard keeps dash.min beside a
            // pushed panel, else the panel overlays it; the panel fill is one layer above the page
            public const double PanelMin = 320, PanelMax = 440, PanelShare = 0.4, DashMin = 560;
            public static readonly System.Windows.Media.Color PanelDark = Rgb(0x2B, 0x2B, 0x2B), PanelLight = Rgb(0xFB, 0xFB, 0xFB);
            // the form grid (T-3): 40 px rows, a 128 px label column, the shared control column after it; a sub-option label
            // sits 24 px (S6) in; the steppers inside the box at 24 px; the box's text area 64 px
            public const double RowForm = 40, FormLabel = 128, StepInline = 24, BoxText = 64;
            // Segoe Fluent Icons (Segoe MDL2 Assets on Windows 10, same code points): the steppers - and + (one family, size
            // and baseline), the remove-point trash, the Settings and Back buttons
            public const string GlyphStepDown = "", GlyphStepUp = "", GlyphTrash = "", GlyphSettings = "", GlyphBack = "";
            public const double PressScale = 0.97, IconRenderSize = 32;
            // button padding: 12 across, 6 down (S3, S1 + S0), the Fluent button height kept at 32 (target.min)
            public static readonly Thickness PadButton = new Thickness(S3, S1 + S0, S3, S1 + S0);
            // page fill when the theme gives none (headless render fallback)
            public static readonly System.Windows.Media.Color PageDark = Rgb(0x20, 0x20, 0x20), PageLight = Rgb(0xF3, 0xF3, 0xF3);
            // motion (K-28 calm): feedback, state change (press release, the preset pill), panel, entrance and its stagger
            public const double PowerSize = 64, PowerGlyph = 28, PowerRing = 2;
            public const int MotionFeedbackMs = 100, MotionStateMs = 150, MotionPanelMs = 200, MotionEntranceMs = 250, MotionStaggerMs = 40, EntranceRows = 8;
            // number box step buttons (first repeat, then every) and the tray hint balloon
            public const int RepeatDelayMs = 400, RepeatIntervalMs = 80, BalloonMs = 3000;
            // v1.2.5 "Keep CPU under": the box's width; how long after the last click, or typed digit, the change is saved
            public const double TargetBox = 88;
            public const int TargetSaveMs = 700, TargetTypeMs = 1500;
            // v1.2.2 the cooling health banner (an InfoBar, Fluent caution tones, opaque so text contrast measures as drawn):
            // fill, edge and icon per theme; the toast (a tray balloon, one per new warning) stays up this long
            public static readonly System.Windows.Media.Color WarnFillDark = Rgb(0x43, 0x35, 0x19), WarnFillLight = Rgb(0xFF, 0xF4, 0xCE),
                WarnEdgeDark = Rgb(0x6B, 0x55, 0x22), WarnEdgeLight = Rgb(0xE8, 0xD3, 0x8C), WarnIconDark = Rgb(0xFC, 0xE1, 0x00), WarnIconLight = Rgb(0x9D, 0x5D, 0x00);
            public const int ToastMs = 10000;
        }

        // the "Symptom it fixes" text has one copy in the app: ConfigStore.Symptoms (ConfigStore.SymptomOf)

        // the Tokens text tiers and error colour over the Fluent keys of this window, per theme (every text 4.5:1, C-8)
        void ApplyThemeTokens(bool dark)
        {
            if (tokensDark == dark) return;
            tokensDark = dark;
            Resources["TextFillColorSecondaryBrush"] = FrozenBrush(dark ? Tokens.TextSecondaryDark : Tokens.TextSecondaryLight);
            Resources["TextFillColorTertiaryBrush"] = FrozenBrush(dark ? Tokens.TextTertiaryDark : Tokens.TextTertiaryLight);
            Resources["SystemFillColorCriticalBrush"] = FrozenBrush(dark ? Tokens.ErrorDark : Tokens.ErrorLight);
            Resources["HealthFillBrush"] = FrozenBrush(dark ? Tokens.WarnFillDark : Tokens.WarnFillLight);
            Resources["HealthEdgeBrush"] = FrozenBrush(dark ? Tokens.WarnEdgeDark : Tokens.WarnEdgeLight);
            Resources["HealthIconBrush"] = FrozenBrush(dark ? Tokens.WarnIconDark : Tokens.WarnIconLight);
            var primary = FrozenBrush(dark ? Tokens.TextPrimaryDark : Tokens.TextPrimaryLight);
            Resources["TextFillColorPrimaryBrush"] = primary;
            Foreground = primary;
            if (Content is FrameworkElement ce) System.Windows.Documents.TextElement.SetForeground(ce, primary);
            // re-colour the power ring and glyph for the new theme now, not at the next state poll (gate r23 NOTE 11)
            if (task != null) ApplyState(task);
        }
        static SolidColorBrush FrozenBrush(System.Windows.Media.Color c) { var b = new SolidColorBrush(c); b.Freeze(); return b; }

        // CP-31: each dial's arc = its value's share of its range: temps over the curve temp range of the Field table, rpm
        // over the hardware fan range, the room over DialRoomMinC..DialRoomMaxC; no reading = an empty arc
        void UpdateDials()
        {
            var tf = ConfigStore.CurveFields(2, ConfigStore.HwMinRpm, ConfigStore.HwMaxRpm)[0];
            foreach (var kv in statDials)
            {
                var txt = StatText(kv.Key) ?? "";
                var name = statCards.FirstOrDefault(s => s.Value == kv.Key).Name ?? "";
                bool rpm = txt.Contains("rpm"), room = name.StartsWith("Room", StringComparison.OrdinalIgnoreCase), watts = kv.Key == powerText;
                double lo = rpm ? ConfigStore.HwMinRpm : room ? Tokens.DialRoomMinC : watts ? 0 : tf.Min, hi = rpm ? ConfigStore.HwMaxRpm : room ? Tokens.DialRoomMaxC : watts ? Tokens.DialPowerMaxW : tf.Max;
                double f = StatNumber(kv.Key) is double v && hi > lo ? (v - lo) / (hi - lo) : 0;
                kv.Value.Arc.Data = ArcGeometry(kv.Value.D, f);
            }
        }
        // a 270 degree arc from the lower left, clockwise, share f (0..1) of it, inside a d x d box (stroke inside the box)
        internal static Geometry ArcGeometry(double d, double f)
        {
            f = Math.Max(0, Math.Min(1, f));
            double sweep = 270 * f;
            if (sweep < 0.5) return Geometry.Empty;
            double r = (d - Tokens.DialStroke) / 2, c = d / 2, a0 = 135 * Math.PI / 180, a1 = a0 + sweep * Math.PI / 180;
            var fig = new PathFigure { StartPoint = new Point(c + r * Math.Cos(a0), c + r * Math.Sin(a0)), IsClosed = false, IsFilled = false };
            fig.Segments.Add(new ArcSegment(new Point(c + r * Math.Cos(a1), c + r * Math.Sin(a1)), new Size(r, r), 0, sweep > 180, SweepDirection.Clockwise, true));
            var g = new PathGeometry(); g.Figures.Add(fig); g.Freeze();
            return g;
        }

        // WCAG contrast of every visible, enabled TextBlock (and each Run with its own colour) over the backdrop it sits on,
        // as rendered (alpha and opacity composed): text, colours, ratio and its floor (4.5:1, 3:1 for large text)
        static double Luminance(System.Windows.Media.Color c)
        {
            double L(byte v) { double x = v / 255.0; return x <= 0.03928 ? x / 12.92 : Math.Pow((x + 0.055) / 1.055, 2.4); }
            return 0.2126 * L(c.R) + 0.7152 * L(c.G) + 0.0722 * L(c.B);
        }
        internal static double Contrast(System.Windows.Media.Color a, System.Windows.Media.Color b)
        {
            double x = Luminance(a) + 0.05, y = Luminance(b) + 0.05;
            return Math.Max(x, y) / Math.Min(x, y);
        }
        static string Hex(System.Windows.Media.Color c) => $"#{c.R:X2}{c.G:X2}{c.B:X2}";
        // measured on the drawn pixels (as lp.exe does): inside each text box the most frequent colour is the backdrop, the
        // pixel of highest contrast against it is the ink; a box with one colour only (no ink drawn) is skipped
        internal static List<Dictionary<string, object>> ContrastReport(FrameworkElement root, System.Windows.Media.Imaging.RenderTargetBitmap rtb)
        {
            var res = new List<Dictionary<string, object>>();
            int W = rtb.PixelWidth, H = rtb.PixelHeight;
            var px = new byte[W * H * 4]; rtb.CopyPixels(px, W * 4, 0);
            double sx = W / Math.Max(1, root.ActualWidth), sy = H / Math.Max(1, root.ActualHeight);
            System.Windows.Media.Color Key(int k) => Rgb((byte)(k >> 16), (byte)(k >> 8), (byte)k);
            void Walk(DependencyObject d)
            {
                if (d is UIElement u && (u.Visibility != Visibility.Visible || !u.IsEnabled || u.Opacity <= 0)) return;
                if (d is TextBlock tb && tb.ActualWidth > 0 && tb.ActualHeight > 0 && !string.IsNullOrWhiteSpace(tb.Text))
                {
                    Rect r;
                    try { r = tb.TransformToAncestor(root).TransformBounds(new Rect(0, 0, tb.ActualWidth, tb.ActualHeight)); } catch { r = Rect.Empty; }
                    if (!r.IsEmpty)
                    {
                        int x0 = Math.Max(0, (int)Math.Floor(r.X * sx)), y0 = Math.Max(0, (int)Math.Floor(r.Y * sy));
                        int x1 = Math.Min(W, (int)Math.Ceiling(r.Right * sx)), y1 = Math.Min(H, (int)Math.Ceiling(r.Bottom * sy));
                        var counts = new Dictionary<int, int>();
                        for (int y = y0; y < y1; y++)
                            for (int x = x0; x < x1; x++)
                            {
                                int i = (y * W + x) * 4, k = px[i + 2] << 16 | px[i + 1] << 8 | px[i];
                                counts[k] = counts.TryGetValue(k, out var n) ? n + 1 : 1;
                            }
                        if (counts.Count > 1)
                        {
                            var bg = Key(counts.OrderByDescending(kv => kv.Value).First().Key);
                            var fg = bg; double best = 1;
                            foreach (var k in counts.Keys) { var c = Key(k); var cr = Contrast(c, bg); if (cr > best) { best = cr; fg = c; } }
                            bool large = tb.FontSize >= 24 || (tb.FontSize >= 18.66 && tb.FontWeight.ToOpenTypeWeight() >= 700);
                            double ratio = Math.Round(best, 2), floor = large ? 3 : 4.5;
                            var text = tb.Text.Trim();
                            res.Add(new Dictionary<string, object> { ["text"] = text.Length > 60 ? text.Substring(0, 60) : text, ["fg"] = Hex(fg), ["bg"] = Hex(bg), ["ratio"] = ratio, ["floor"] = floor, ["size"] = tb.FontSize, ["ok"] = ratio >= floor });
                        }
                    }
                }
                for (int i = 0; i < VisualTreeHelper.GetChildrenCount(d); i++) Walk(VisualTreeHelper.GetChild(d, i));
            }
            Walk(root);
            return res;
        }
        static System.Windows.Media.Color Rgb(byte r, byte g, byte b) => System.Windows.Media.Color.FromRgb(r, g, b);

        static double? StatNumber(TextBlock t)
        {
            var m = System.Text.RegularExpressions.Regex.Match(StatText(t), @"^-?\d+(?:\.\d+)?");
            return m.Success && double.TryParse(m.Value, NumberStyles.Float, CultureInfo.InvariantCulture, out var v) ? v : (double?)null;
        }

        // the theme the window shows, read where it is set, never from this window's own brushes (ApplyThemeTokens overrides
        // TextFillColorPrimaryBrush here, so reading it back keeps the first theme after a switch): the window's ThemeMode,
        // else the app's, else the Windows app setting (AppsUseLightTheme 0 = dark)
        bool WindowThemeDark()
        {
#pragma warning disable WPF0001
            string tm = ThemeMode.Value;
            if (string.IsNullOrEmpty(tm) || tm == "None" || tm == "System") tm = Application.Current?.ThemeMode.Value;
#pragma warning restore WPF0001
            if (tm == "Dark") return true;
            if (tm == "Light") return false;
            return SystemDark();
        }

        void ApplyBands()
        {
            ApplyGaugeBands();
            // the Temperatures card and the Fans rows wear the same bands (RepaintTemps, MainWindow.Fans.cs)
            RepaintTemps(renderDark ?? WindowThemeDark());
        }

        // the gauges' temperature scale, read once per refresh: curve mode (warm = curve point 1's temp, hot = the temp
        // where the curve reaches max fan) or target mode (the CPU and GPU targets and their hold margin)
        internal sealed class TempScale { public bool Curve, Target; public double Warm, Hot, CpuTarget, GpuTarget, Margin; }
        TempScale GaugeScale()
        {
            var s = new TempScale();
            List<double[]> pts = null; double mn = ConfigStore.HwMinRpm, mx = ConfigStore.HwMaxRpm;
            try
            {
                pts = ConfigStore.CurveOf(loaded);
                if (loaded.TryGetValue("$.minRpm", out var a)) mn = a;
                if (loaded.TryGetValue("$.maxRpm", out var b)) mx = b;
            }
            catch { pts = null; }
            s.Curve = pts != null && pts.Count > 0;
            if (s.Curve) { s.Warm = pts[0][0]; s.Hot = HotTempC(pts, mn, mx); }
            var dp = DriveParams(cfgPath);
            s.Target = dp.Target; s.CpuTarget = dp.CpuTarget; s.GpuTarget = dp.GpuTarget; s.Margin = dp.Margin;
            return s;
        }

        // the gauges' temperature band and its words, one function for the CPU and GPU gauges and every CPU or GPU
        // reading in the Temperatures card and the Fans rows (kind "cpu", "gpu"): target mode = over the target
        // Hot, under target - margin Cool, between At target; curve mode =
        // TempBand on the curve's warm and hot temps
        internal static (Band Band, string Cue) GaugeTempBand(TempScale s, string kind, double? v)
        {
            if (!v.HasValue) return (Band.None, "No reading");
            if (s.Target)
            {
                double tgt = kind == "gpu" ? s.GpuTarget : s.CpuTarget, lo = tgt - s.Margin;
                string ts = Shown.Temp(tgt), ls = Shown.Temp(lo);
                var b = v.Value > tgt ? Band.Hot : v.Value < lo ? Band.Cool : Band.Warm;
                return (b, b == Band.Cool ? $"Cool, under {ls} °C" : b == Band.Warm ? $"At target, {ls} to {ts} °C" : $"Hot, over {ts} °C target");
            }
            if (!s.Curve) return (Band.None, "No curve to compare");
            return BandWords(TempBand(v.Value, s.Warm, s.Hot), s.Warm, s.Hot);
        }

        // the words of a warm / hot band: "Cool, under W °C", "Warm, W to H °C", "Hot, H °C or more"
        internal static (Band Band, string Cue) BandWords(Band b, double warm, double hot)
        {
            string ws = Shown.Temp(warm), hs = Shown.Temp(hot);
            return (b, b == Band.Cool ? $"Cool, under {ws} °C" : b == Band.Warm ? $"Warm, {ws} to {hs} °C" : b == Band.Hot ? $"Hot, {hs} °C or more" : "No reading");
        }

        // the CPU power card's band: package watts against one table (Tokens.PowerWarmW, PowerHotW), colour plus a word
        internal static (Band Band, string Cue) PowerBand(double? w)
        {
            if (!w.HasValue) return (Band.None, "No reading");
            string ws = Shown.Watts(Tokens.PowerWarmW), hs = Shown.Watts(Tokens.PowerHotW);
            return w.Value >= Tokens.PowerHotW ? (Band.Hot, $"Heavy, {hs} W or more")
                : w.Value >= Tokens.PowerWarmW ? (Band.Warm, $"Busy, {ws} to {hs} W") : (Band.Cool, $"Light, under {ws} W");
        }

        // the CPU power card's tooltip; v1.2.2 adds the CPU clocks of the last poll (fan-status.json cpuMHz, cpuMaxMHz) when
        // the fan task reports them, so a boost can be checked live
        internal static string PowerTip(double? mhz, double? maxMhz)
        {
            var ic = CultureInfo.InvariantCulture;
            string tip = $"CPU package power from LibreHardwareMonitor (fan-status.json cpuPowerW). Light under {Shown.Watts(Tokens.PowerWarmW)} W, busy {Shown.Watts(Tokens.PowerWarmW)} to {Shown.Watts(Tokens.PowerHotW)} W, heavy {Shown.Watts(Tokens.PowerHotW)} W or more. Hidden when the fan task does not report it.";
            if (mhz.HasValue || maxMhz.HasValue)
                tip += "\nCPU clock now: " + (mhz.HasValue ? mhz.Value.ToString("0", ic) + " MHz average" : "no average")
                    + (maxMhz.HasValue ? ", " + maxMhz.Value.ToString("0", ic) + " MHz fastest core" : "") + " (from the fan task's status report; the fan task also logs them in thermal-log.csv as cpuMHz, cpuMaxMHz).";
            return tip;
        }

        // the CPU power card from the fan task's status (or --render --stats): its number, its band, shown only with a reading
        void UpdatePowerStat()
        {
            double? w = powerOverride ?? fanStatus?.CpuPowerW;
            SetStat(powerText, w.HasValue ? Shown.Watts(w.Value) : "", "W");
            if (powerCard != null) powerCard.Visibility = w.HasValue ? Visibility.Visible : Visibility.Collapsed;
            if (powerCard != null) ToolTipService.SetToolTip(powerCard, PowerTip(fanStatus?.CpuMHz, fanStatus?.CpuMaxMHz));
            var (band, cue) = PowerBand(w);
            SetBand(powerText, band, renderDark ?? WindowThemeDark(), cue);
            UpdateDials();
        }

        void ApplyGaugeBands()
        {
            bool dark = renderDark ?? WindowThemeDark();
            // a headless render applies them after its window theme is set (Render), never before it
            if (renderDark == null) ApplyThemeTokens(dark);
            UpdateDials();
            List<double[]> pts = null; double mn = ConfigStore.HwMinRpm, mx = ConfigStore.HwMaxRpm;
            try
            {
                pts = ConfigStore.CurveOf(loaded);
                if (loaded.TryGetValue("$.minRpm", out var a)) mn = a;
                if (loaded.TryGetValue("$.maxRpm", out var b)) mx = b;
            }
            catch { pts = null; }
            bool curve = pts != null && pts.Count > 0;
            var ic = CultureInfo.InvariantCulture;
            double warm = curve ? pts[0][0] : 0, hot = curve ? HotTempC(pts, mn, mx) : 0, rpm1 = curve ? CurveRpmAt(pts, warm, mn, mx) : 0;
            string ws = Shown.Temp(warm), hs = Shown.Temp(hot);
            var dp = DriveParams(cfgPath);
            if (dp.Target)
            {
                // target mode: the fan follows the CPU and GPU temp targets (above a target it steps up, under target - margin
                // it steps down, inside the margin it holds); the curve is only the floor, so Fan gets no curve band
                var gs = GaugeScale();
                SetBand(powerText, PowerBand(StatNumber(powerText)).Band, dark, PowerBand(StatNumber(powerText)).Cue);
                foreach (var (t, kind) in new[] { (cpuText, "cpu"), (gpuText, "gpu") })
                {
                    var (band, cue) = GaugeTempBand(gs, kind, StatNumber(t));
                    SetBand(t, band, dark, cue);
                }
                var tr = StatNumber(rpmText);
                var tfb = tr.HasValue && tr.Value >= mx ? Band.Hot : Band.None;
                SetBand(rpmText, tfb, dark, tfb == Band.Hot ? "Max fan" : tr.HasValue ? "Target mode: no curve band" : "No reading");
                var trm = StatNumber(roomText);
                var trb = trm.HasValue && trm.Value > RoomWarmC ? Band.Warm : Band.None;
                SetBand(roomText, trb, dark, trb == Band.Warm ? $"Warm, over {Shown.TempC(RoomWarmC)}" : trm.HasValue ? $"Normal, {Shown.TempC(RoomWarmC)} or less" : "No reading");
                return;
            }
            var cs = new TempScale { Curve = curve, Warm = warm, Hot = hot };
            SetBand(powerText, PowerBand(StatNumber(powerText)).Band, dark, PowerBand(StatNumber(powerText)).Cue);
            foreach (var (t, kind) in new[] { (cpuText, "cpu"), (gpuText, "gpu") })
            {
                var (band, cue) = GaugeTempBand(cs, kind, StatNumber(t));
                SetBand(t, band, dark, cue);
            }
            var r = StatNumber(rpmText);
            var fb = r.HasValue && curve ? FanBand(r.Value, rpm1, mx) : Band.None;
            string p1 = mx > 0 ? Shown.Whole(rpm1 * 100 / mx) : "0";
            // the % the word names is the fan's own rpm / max fan (4000 of 5000 = 80%); the idle point's share (point 1's
            // rpm / max fan) is the band edge, named as such (v1.0.1 showed only the edge: "Mid, over 52% of max" at 80%)
            string pf = r.HasValue && mx > 0 ? Shown.Whole((double)r.Value * 100 / mx) : "0";
            SetBand(rpmText, fb, dark, fb == Band.Cool ? $"Low, {pf}% of max (idle {p1}%)" : fb == Band.Warm ? $"Mid, {pf}% of max (idle {p1}%)"
                : fb == Band.Hot ? "Max fan" : r.HasValue ? "No curve to compare" : "No reading");
            var rm = StatNumber(roomText);
            var rb = rm.HasValue && rm.Value > RoomWarmC ? Band.Warm : Band.None;
            SetBand(roomText, rb, dark, rb == Band.Warm ? $"Warm, over {Shown.TempC(RoomWarmC)}" : rm.HasValue ? $"Normal, {Shown.TempC(RoomWarmC)} or less" : "No reading");
        }

        void SetBand(TextBlock value, Band band, bool dark, string cue)
        {
            statBands[value] = band;
            statCues.TryGetValue(value, out var c);
            var card = statCards.FirstOrDefault(s => s.Value == value).Card;
            if (band == Band.None)
            {
                value.SetResourceReference(TextBlock.ForegroundProperty, "TextFillColorPrimaryBrush");
                c?.SetResourceReference(TextBlock.ForegroundProperty, "TextFillColorSecondaryBrush");
                if (statDials.TryGetValue(value, out var d0)) d0.Arc.SetBinding(SH.Shape.StrokeProperty, new System.Windows.Data.Binding("Foreground") { Source = value });
                if (card != null)
                {
                    card.SetResourceReference(Border.BackgroundProperty, value.Tag is true ? "SubtleFillColorSecondaryBrush" : "SubtleFillColorTertiaryBrush");
                    card.BorderBrush = null; card.BorderThickness = new Thickness(0);
                }
            }
            else
            {
                var br = new System.Windows.Media.SolidColorBrush(BandColor(band, dark)); br.Freeze();
                var g = BandGraphic(band, dark);
                var gb = new System.Windows.Media.SolidColorBrush(g); gb.Freeze();
                value.Foreground = br;
                if (c != null) c.Foreground = br;
                if (statDials.TryGetValue(value, out var dial)) dial.Arc.Stroke = gb;
                if (card != null)
                {
                    var tint = new System.Windows.Media.SolidColorBrush(System.Windows.Media.Color.FromArgb(dark ? Tokens.BandTintDark : Tokens.BandTintLight, g.R, g.G, g.B)); tint.Freeze();
                    card.Background = tint; card.BorderBrush = gb; card.BorderThickness = new Thickness(Tokens.BandEdge);
                }
            }
            // the cue trims inside a narrow card; the tooltip always carries the whole line
            if (c != null) { c.Text = cue; c.ToolTip = cue; }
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
            var tb = new TextBlock { Text = glyph, FontFamily = IconFont, FontSize = Tokens.IconRenderSize, Foreground = System.Windows.Media.Brushes.Black };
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

        // tests: env FANCURVE_CHART_LAYOUT=<json file> gets the plot box, the obstacles and every marker label as drawn
        public static string LayoutDumpPath = Environment.GetEnvironmentVariable("FANCURVE_CHART_LAYOUT");
        const double LabelH = 16, LabelNear = 24;

        // true when segment a-b touches r or passes through it (Liang-Barsky clip on r grown 0.5 px on each side, so a
        // leader that runs along an edge, or within 0.5 px of one as the sweeps round, counts as a crossing)
        public static bool SegHitsRect(Point a, Point b, Rect r)
        {
            if (r.IsEmpty) return false;
            r.Inflate(0.5, 0.5);
            double t0 = 0, t1 = 1, dx = b.X - a.X, dy = b.Y - a.Y;
            foreach (var (p, q) in new[] { (-dx, a.X - r.Left), (dx, r.Right - a.X), (-dy, a.Y - r.Top), (dy, r.Bottom - a.Y) })
            {
                if (p == 0) { if (q <= 0) return false; continue; }
                double t = q / p;
                if (p < 0) { if (t > t0) t0 = t; } else { if (t < t1) t1 = t; }
                if (t0 >= t1) return false;
            }
            return true;
        }

        // true when segment a-b and segment c-d cross or touch (a leader against a curve segment)
        public static bool SegsCross(Point a, Point b, Point c, Point d)
        {
            static double O(Point p, Point q, Point r) => (q.X - p.X) * (r.Y - p.Y) - (q.Y - p.Y) * (r.X - p.X);
            static bool On(Point p, Point q, Point r) => Math.Min(p.X, q.X) - 0.01 <= r.X && r.X <= Math.Max(p.X, q.X) + 0.01 && Math.Min(p.Y, q.Y) - 0.01 <= r.Y && r.Y <= Math.Max(p.Y, q.Y) + 0.01;
            double o1 = O(a, b, c), o2 = O(a, b, d), o3 = O(c, d, a), o4 = O(c, d, b);
            if (((o1 > 0 && o2 < 0) || (o1 < 0 && o2 > 0)) && ((o3 > 0 && o4 < 0) || (o3 < 0 && o4 > 0))) return true;
            return (o1 == 0 && On(a, b, c)) || (o2 == 0 && On(a, b, d)) || (o3 == 0 && On(c, d, a)) || (o4 == 0 && On(c, d, b));
        }

        // the text width of a chart label as AddLabel draws it (12 px, tabular figures, the chart's font)
        double LabelWidth(string s)
        {
            var t = new TextBlock { Text = s, FontSize = Tokens.TextDense };
            System.Windows.Documents.Typography.SetNumeralAlignment(t, FontNumeralAlignment.Tabular);
            t.FontFamily = (FontFamily)PlotCanvas.GetValue(System.Windows.Documents.TextElement.FontFamilyProperty);
            t.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
            return Math.Ceiling(t.DesiredSize.Width) + 4;
        }

        // the labels of the live markers (actual fan ring, curve dot): each sized to its measured text and set beside its
        // own marker; when that spot is taken (a curve dot or its number, the "now" label, the other label) it flips to the
        // other side, then above or below the marker, before it moves; always inside the plot or its top margin. One that
        // cannot sit within 24 px of its marker takes the nearest free box its marker reaches by a leader line that crosses
        // no dot (but one under its own start), no text and no other marker. When the two labels cannot both be placed
        // that way (in either order), one merged label ("curve N / fan N rpm") takes the nearest such box by either
        // marker. Last, the same three tries again with a leader that, for the other marker only, counts from where it
        // leaves its own marker (the ring and the curve dot overlap when the fan sits within a few hundred rpm of the
        // curve) and is drawn from there; it still crosses no dot, no text and no label from the marker's centre. When
        // even that finds nothing the markers stay unlabelled (the Fan card in the header still shows the rpm).
        // A label never sits on a dot, a text, a marker or a leader.
        List<Rect> PlaceMarkerLabels(double mx, Rect nowBox, double L, double T, double pw, double ph, List<Point> dots, List<(string Text, double My, double R)> marks, string merged, IList<Rect> numBoxes = null, string shortSet = null)
        {
            Rect MarkBox(int k) => new Rect(mx - marks[k].R - 1, marks[k].My - marks[k].R - 1, 2 * marks[k].R + 2, 2 * marks[k].R + 2);
            bool Hit(Rect a, Rect b) => a.Left < b.Right && b.Left < a.Right && a.Top < b.Bottom && b.Top < a.Bottom;
            // a label box keeps off each dot with its number above it, the "now" label and every marker
            var keepOff = new List<Rect>();
            foreach (var d in dots) keepOff.Add(new Rect(d.X - 14, d.Y - 26, 28, 34));
            // the "now" label grown 2 px down: a label is drawn 1 px above its box, so one right under "now" keeps clear of it
            keepOff.Add(new Rect(nowBox.X, nowBox.Y, nowBox.Width, nowBox.Height + 2));
            for (int k = 0; k < marks.Count; k++) keepOff.Add(MarkBox(k));
            // a point number moved under its dot (NumBox) is kept off too
            if (numBoxes != null) foreach (var nb in numBoxes) keepOff.Add(nb);
            // a leader keeps off every text: the point numbers, "now" and the labels placed before it
            var texts = new List<Rect> { nowBox };
            foreach (var d in dots) texts.Add(new Rect(d.X - 12, Math.Max(0, d.Y - 26), 24, LabelH));
            if (numBoxes != null) foreach (var nb in numBoxes) texts.Add(nb);
            double Dist(Rect c, double my)
            {
                double dx = Math.Max(0, Math.Max(c.Left - mx, mx - c.Right)), dy = Math.Max(0, Math.Max(c.Top - my, my - c.Bottom));
                return Math.Sqrt(dx * dx + dy * dy);
            }
            // v1.1.1 (gate note 1): marks[0] is the set (actual) line, drawn across the whole plot: a label of its own just
            // above or under it anywhere along it sits next to its line (the vertical distance only), so it never needs a
            // leader; the curve dot's label (and a merged one) measures to its marker
            double LineDist(Rect c, int k, bool single) => single && k == 0 ? Math.Max(0, Math.Max(c.Top - marks[0].My, marks[0].My - c.Bottom)) : Dist(c, marks[k].My);
            Point LeaderEnd(Rect c, double my) => new Point(Math.Max(c.Left, Math.Min(c.Right, mx)), Math.Max(c.Top, Math.Min(c.Bottom, my)));
            // the leader from marker k to box c crosses no dot (one within 4 px of its start excepted), no text, no placed
            // label and no other marker; a start inside another marker or a number text has no clear leader
            // where the leader from marker k to e leaves the marker (its radius plus 1 px along the leader)
            Point Rim(int k, Point e)
            {
                var a = new Point(mx, marks[k].My); double dx = e.X - a.X, dy = e.Y - a.Y, len = Math.Sqrt(dx * dx + dy * dy), r = marks[k].R + 1;
                return len <= r ? e : new Point(a.X + dx * r / len, a.Y + dy * r / len);
            }
            bool LeaderOk(int k, Rect c, List<Rect> boxes, bool rim)
            {
                var a = new Point(mx, marks[k].My); var e = LeaderEnd(c, marks[k].My);
                foreach (var d in dots)
                {
                    if (Math.Abs(d.X - a.X) <= 4 && Math.Abs(d.Y - a.Y) <= 4) continue;
                    if (SegHitsRect(a, e, new Rect(d.X - 5, d.Y - 5, 10, 10))) return false;
                }
                foreach (var t in texts) if (SegHitsRect(a, e, t)) return false;
                foreach (var p in boxes) if (SegHitsRect(a, e, p)) return false;
                var s = rim ? Rim(k, e) : a;
                for (int j = 0; j < marks.Count; j++) if (j != k && SegHitsRect(s, e, MarkBox(j))) return false;
                // v1.1.1 (gate notes 1, 2): a leader never crosses the curve (counted from where it leaves its own marker:
                // the curve dot sits on the curve) and never runs up or down the "now" line, where it would read as that line
                if (Math.Abs(e.X - a.X) < Math.Max(4, Math.Abs(e.Y - a.Y) / 4)) return false;
                var r0 = Rim(k, e);
                foreach (var sg in plotSegs)
                {
                    if (Math.Abs(sg.A.X - mx) < 0.5 && Math.Abs(sg.B.X - mx) < 0.5) continue;
                    if (SegsCross(r0, e, sg.A, sg.B)) return false;
                }
                return true;
            }
            // one plan: each item (text, the markers it may name) takes a free box within 24 px of one of its markers,
            // else the nearest free box one of its markers reaches by a clear leader; null when an item finds neither
            List<(string Text, Rect Box, int Of, double Dist, bool Leader)> Plan(List<(string Text, int[] Of)> items, bool rim = false)
            {
                var placed = new List<(string Text, Rect Box, int Of, double Dist, bool Leader)>();
                var legs = new List<(Point A, Point B)>();
                foreach (var it in items)
                {
                    double w = LabelWidth(it.Text);
                    bool single = it.Of.Length == 1;
                    var boxes = placed.Select(p => p.Box).ToList();
                    bool Free(Rect c)
                    {
                        if (c.Left < L || c.Right > L + pw || c.Top < 0 || c.Bottom > T + ph) return false;
                        // a label is drawn 1 px above its box: the checks below hold for the drawn text too
                        var cd = new Rect(c.X, c.Y - 1, c.Width, c.Height + 1);
                        foreach (var o in keepOff) if (Hit(cd, o)) return false;
                        foreach (var l in plotSegs) if (SegHitsRect(l.A, l.B, cd)) return false;
                        foreach (var b in boxes) { var gb = b; gb.Inflate(2, 1); if (Hit(c, gb)) return false; }
                        foreach (var l in legs) if (SegHitsRect(l.A, l.B, c)) return false;
                        foreach (var l in plotSegs) if (SegHitsRect(l.A, l.B, c)) return false;
                        // a label beside its marker (no leader) reads as that marker's: its middle is nearer its marker's y
                        // than any other marker's; and a curve label never straddles the actual or set line (marks[0],
                        // drawn across the plot)
                        if (it.Of.Length == 1)
                        {
                            int own = it.Of[0]; double cy = c.Top + c.Height / 2; bool beside = LineDist(c, own, true) <= LabelNear;
                            for (int j = 0; j < marks.Count; j++)
                            {
                                if (j == own) continue;
                                if (beside && Math.Abs(cy - marks[j].My) < Math.Abs(cy - marks[own].My)) return false;
                                if (j == 0 && c.Top - 2 < marks[0].My && c.Bottom + 2 > marks[0].My) return false;
                            }
                        }
                        return true;
                    }
                    Rect? best = null; int bestK = -1; double bestD = double.MaxValue;
                    foreach (int k in it.Of)
                    {
                        if (best != null) break;
                        var m = marks[k]; double g = m.R + 4;
                        double xr = mx + g, xl = mx - g - w, xc = Math.Max(L, Math.Min(L + pw - w, mx - w / 2));
                        bool rFirst = xr + w <= L + pw;
                        var near = new List<Rect>();
                        foreach (double dy in new[] { 0.0, -6, 6, -12, 12 })
                        {
                            near.Add(new Rect(rFirst ? xr : xl, m.My - LabelH / 2 + dy, w, LabelH));
                            near.Add(new Rect(rFirst ? xl : xr, m.My - LabelH / 2 + dy, w, LabelH));
                        }
                        near.Add(new Rect(xc, m.My - m.R - 2 - LabelH, w, LabelH));
                        near.Add(new Rect(xc, m.My + m.R + 2, w, LabelH));
                        foreach (var c in near) if (Free(c) && LineDist(c, k, single) <= LabelNear) { best = c; bestK = k; bestD = LineDist(c, k, single); break; }
                        // the set line's own label: next along its line, above then under it, the nearest to the marker first
                        if (best == null && single && k == 0)
                            for (double dx = 2; best == null && dx <= pw; dx += 2)
                                foreach (var c in new[] { new Rect(xr + dx, m.My - 2 - LabelH, w, LabelH), new Rect(xr + dx, m.My + 2, w, LabelH), new Rect(xl - dx, m.My - 2 - LabelH, w, LabelH), new Rect(xl - dx, m.My + 2, w, LabelH) })
                                    if (Free(c)) { best = c; bestK = k; bestD = LineDist(c, k, single); break; }
                    }
                    if (best == null)
                        for (double y = 0; y + LabelH <= T + ph; y += 2)
                            for (double x = L; x + w <= L + pw; x += 2)
                            {
                                var c = new Rect(x, y, w, LabelH);
                                bool tested = false, free = false;
                                foreach (int k in it.Of)
                                {
                                    double dk = LineDist(c, k, single);
                                    if (dk >= bestD) continue;
                                    if (!tested) { free = Free(c); tested = true; }
                                    if (!free) break;
                                    if (dk <= LabelNear || LeaderOk(k, c, boxes, rim)) { best = c; bestK = k; bestD = dk; }
                                }
                            }
                    if (best == null) return null;
                    bool leader = bestD > LabelNear;
                    if (leader) legs.Add((new Point(mx, marks[bestK].My), LeaderEnd(best.Value, marks[bestK].My)));
                    placed.Add((it.Text, best.Value, bestK, bestD, leader));
                }
                return placed;
            }
            var one = new List<(string Text, int[] Of)>();
            for (int k = 0; k < marks.Count; k++) one.Add((marks[k].Text, new[] { k }));
            var plan = Plan(one);
            if (plan == null && marks.Count == 2) plan = Plan(new List<(string Text, int[] Of)> { one[1], one[0] });
            // v1.1.1 (gate note 1): a narrow chart first keeps the two labels apart, each next to its own line, with the
            // short set text ("N% set"), before one merged label that sits by one marker only
            var two = shortSet != null && marks.Count == 2 ? new List<(string Text, int[] Of)> { (shortSet, new[] { 0 }), one[1] } : null;
            if (plan == null && two != null) plan = Plan(two);
            if (plan == null && two != null) plan = Plan(new List<(string Text, int[] Of)> { two[1], two[0] });
            if (plan == null && marks.Count == 2) plan = Plan(new List<(string Text, int[] Of)> { (merged, new[] { 0, 1 }) });
            // nothing free with a clear leader: the same tries with the leader counted from the marker's rim for the other marker
            bool rimPlan = false;
            if (plan == null)
            {
                rimPlan = true;
                plan = Plan(one, true);
                if (plan == null && marks.Count == 2) plan = Plan(new List<(string Text, int[] Of)> { one[1], one[0] }, true);
                if (plan == null && two != null) plan = Plan(two, true);
                if (plan == null && two != null) plan = Plan(new List<(string Text, int[] Of)> { two[1], two[0] }, true);
                if (plan == null && marks.Count == 2) plan = Plan(new List<(string Text, int[] Of)> { (merged, new[] { 0, 1 }) }, true);
            }
            // still nothing: no label at all rather than one on a dot, a number, "now" or a marker
            if (plan == null) plan = new List<(string Text, Rect Box, int Of, double Dist, bool Leader)>();
            foreach (var p in plan)
            {
                if (p.Leader)
                {
                    var e = LeaderEnd(p.Box, marks[p.Of].My);
                    var s = rimPlan ? Rim(p.Of, e) : new Point(mx, marks[p.Of].My);
                    AddLine(s.X, s.Y, e.X, e.Y, "TextFillColorSecondaryBrush", false);
                }
                AddLabel(p.Text, p.Box.Left, p.Box.Top - 1, p.Box.Width, TextAlignment.Left);
            }
            var drawn = plan.Select(p => p.Box).ToList();
            if (string.IsNullOrEmpty(plotDump)) return drawn;
            // the dump: obstacles are the dots, the "now" label, then the marker each label names (one per label, in
            // label order, as the sweeps read them); every drawn label with its box, marker y, distance and leader
            var obst = dots.Select(d => new Rect(d.X - 14, d.Y - 26, 28, 34)).Concat(new[] { nowBox }).Concat(plan.Select(p => MarkBox(p.Of))).ToList();
            try
            {
                var ic = System.Globalization.CultureInfo.InvariantCulture;
                string R(Rect r) => string.Format(ic, "{{\"x\":{0:0.##},\"y\":{1:0.##},\"w\":{2:0.##},\"h\":{3:0.##}}}", r.X, r.Y, r.Width, r.Height);
                string J(string s) => "\"" + s.Replace("\\", "\\\\").Replace("\"", "\\\"") + "\"";
                var sb = new System.Text.StringBuilder();
                sb.Append(string.Format(ic, "{{\"plot\":{{\"l\":{0:0.##},\"t\":{1:0.##},\"w\":{2:0.##},\"h\":{3:0.##}}},\"mx\":{4:0.##},\"obstacles\":[", L, T, pw, ph, mx));
                sb.Append(string.Join(",", obst.Select(R)));
                sb.Append("],\"labels\":[");
                sb.Append(string.Join(",", plan.Select(p => string.Format(ic, "{{\"text\":{0},\"box\":{1},\"my\":{2:0.##},\"dist\":{3:0.##},\"leader\":{4}}}",
                    J(p.Text), R(p.Box), marks[p.Of].My, p.Dist, p.Leader ? "true" : "false"))));
                sb.Append("]}");
                File.WriteAllText(plotDump, sb.ToString());
            }
            catch { }
            return drawn;
        }

        // the "now" label's box in the top margin (y 0): right of the now line (4 px gap) when it fits in the plot, else left
        // of it; when that spot meets a point number it slides away from the line, both sides in turn, 2 px a step, to the
        // nearest clear spot inside the plot's width; when neither side has one (a narrow chart, a point number at the top
        // on the free side) the clear spot nearest the line anywhere in the top margin, over the line included (the line
        // starts under the margin); none clear: the first spot
        // v1.1.1 (design gate): the left spot may start in the top margin left of the plot up to 2 px past the y-axis title
        // box (it ends at L - 8, right-aligned), so a now line near the left edge keeps its label beside it instead of the
        // label sliding far right past a point number, where it read as that point's
        static Rect NowLabelBox(double x, double w, double L, double pw, List<Rect> nums)
        {
            double xMin = L - 6;
            bool rightFirst = x + 4 + w <= L + pw;
            Rect? first = null;
            bool Clear(Rect c) => !nums.Any(n => c.Left < n.Right + 2 && n.Left - 2 < c.Right && c.Top < n.Bottom && n.Top < c.Bottom);
            for (double d = 0; d <= pw; d += 2)
                foreach (bool right in rightFirst ? new[] { true, false } : new[] { false, true })
                {
                    double cx = right ? x + 4 + d : x - 4 - w - d;
                    if (cx < xMin || cx + w > L + pw) continue;
                    var c = new Rect(cx, 0, w, LabelH);
                    first ??= c;
                    if (Clear(c)) return c;
                }
            var any = Enumerable.Range(0, (int)Math.Max(0, Math.Floor((pw - w) / 2)) + 1).Select(i => new Rect(L + 2 * i, 0, w, LabelH))
                .Where(Clear).OrderBy(c => Math.Abs(c.Left + w / 2 - x)).ToList();
            if (any.Count > 0) return any[0];
            return first ?? new Rect(Math.Max(L, Math.Min(L + pw - w, x + 4)), 0, w, LabelH);
        }

        // the fan line's own label when no live temp is on the chart: "fan N rpm" just above (else just below) the line at
        // its right end, else its left end, else the first free spot along it, else the free spot nearest the line anywhere
        // in the plot; never on a curve dot or a point number (none free: no label, Rect.Empty), and always inside the
        // plot, so it never meets an axis label (they sit outside the plot)
        Rect PlaceFanLineLabel(string text, double y, double L, double T, double pw, double ph, List<Point> dots)
        {
            double w = LabelWidth(text) + 2;
            var keepOff = dots.Select(d => new Rect(d.X - 14, d.Y - 26, 28, 34)).ToList();
            bool Hit(Rect a, Rect b) => a.Left < b.Right && b.Left < a.Right && a.Top < b.Bottom && b.Top < a.Bottom;
            bool Off(Rect c) => !keepOff.Any(k => Hit(c, k)) && !plotSegs.Any(sg => SegHitsRect(sg.A, sg.B, c));
            Rect Box(double x, double top) => new Rect(Math.Max(L, Math.Min(L + pw - w, x)), Math.Max(T, Math.Min(T + ph - LabelH, top)), w, LabelH);
            var xs = new List<double> { L + pw - w - 4, L + 4 };
            for (double x = L + pw - w - 12; x > L + 4; x -= 8) xs.Add(x);
            Rect? box = null;
            foreach (double x in xs)
            {
                foreach (double top in new[] { y - LabelH - 2, y + 2 })
                {
                    var c = Box(x, top);
                    if (Off(c)) { box = c; break; }
                }
                if (box != null) break;
            }
            for (double dy = 4; dy <= ph && box == null; dy += 2)
                foreach (double top in new[] { y - LabelH - 2 - dy, y + 2 + dy })
                {
                    if (top < T || top + LabelH > T + ph) continue;
                    foreach (double x in xs) { var c = Box(x, top); if (Off(c)) { box = c; break; } }
                    if (box != null) break;
                }
            if (box == null) return Rect.Empty;
            var b = box.Value;
            AddLabel(text, b.Left, b.Top - 1, b.Width, TextAlignment.Left);
            return b;
        }

        // the fan line: dashed in the actual-fan colour from the plot's left edge to its right edge at y, broken around
        // every text box it would cross (labels, point numbers). Tests: FANCURVE_CHART_LAYOUT + ".fanline.json" gets the
        // line's y, its label box and the drawn segments
        void DrawFanLine(double y, double L, double pw, IEnumerable<Rect> texts, Rect? label)
        {
            var cuts = texts.Where(r => y >= r.Top - 2 && y <= r.Bottom + 2).Select(r => (A: r.Left - 3, B: r.Right + 3)).OrderBy(c => c.A).ToList();
            var segs = new List<(double A, double B)>();
            double x = L;
            foreach (var c in cuts)
            {
                if (c.A > x) segs.Add((x, Math.Min(c.A, L + pw)));
                x = Math.Max(x, c.B);
            }
            if (x < L + pw) segs.Add((x, L + pw));
            foreach (var s in segs.Where(s => s.B - s.A > 0.5)) AddLine(s.A, y, s.B, y, "SystemFillColorCautionBrush", true);
            if (string.IsNullOrEmpty(plotDump)) return;
            var ic = CultureInfo.InvariantCulture;
            string R(Rect r) => string.Format(ic, "[{0:0.##},{1:0.##},{2:0.##},{3:0.##}]", r.X, r.Y, r.Width, r.Height);
            try
            {
                File.WriteAllText(plotDump + ".fanline.json", string.Format(ic, "{{\"y\":{0:0.##},\"plotLeft\":{1:0.##},\"plotRight\":{2:0.##},\"label\":{3},\"segments\":[{4}]}}",
                    y, L, L + pw, label is Rect lr ? R(lr) : "null", string.Join(",", segs.Select(s => string.Format(ic, "[{0:0.##},{1:0.##}]", s.A, s.B)))));
            }
            catch { }
        }

        void AddLine(double x1, double y1, double x2, double y2, string brush, bool dashed)
        {
            var l = new SH.Line { X1 = x1, Y1 = y1, X2 = x2, Y2 = y2, StrokeThickness = 1, SnapsToDevicePixels = true };
            if (dashed) l.StrokeDashArray = new DoubleCollection { 4, 4 };
            l.SetResourceReference(SH.Shape.StrokeProperty, brush);
            PlotCanvas.Children.Add(l);
        }

        void AddLabel(string text, double x, double y, double width, TextAlignment align)
        {
            chartTexts.Add((text, new Rect(x, y, width, LabelH)));
            var t = new TextBlock { Text = text, FontSize = Tokens.TextDense, Width = width, TextAlignment = align };
            System.Windows.Documents.Typography.SetNumeralAlignment(t, FontNumeralAlignment.Tabular);
            t.SetResourceReference(TextBlock.ForegroundProperty, "TextFillColorSecondaryBrush");
            Canvas.SetLeft(t, x); Canvas.SetTop(t, y);
            PlotCanvas.Children.Add(t);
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
                case "--after-swap":
                    {
                        // tests: the first start after an update with a stub fan task, never the real one:
                        // --after-swap <swap.log> [--task-state <State>, default Running] [--not-live] [--restart-error <reason>]
                        var log = args.Length > 1 ? args[1] : null;
                        if (string.IsNullOrEmpty(log) || log.StartsWith("--")) { Console.Error.WriteLine("--after-swap needs <swap.log>"); return 2; }
                        // --task-state-later: the state every read after the first returns (a stop made during the swap finish)
                        string state = Opt("--task-state") ?? "Running", later = Opt("--task-state-later") ?? state, rerr = Opt("--restart-error");
                        bool restarted = false;
                        int reads = 0;
                        var line = FinishSwap(log, !args.Contains("--not-live"), () => new TaskState { State = reads++ == 0 ? state : later },
                            () => { restarted = true; return Task.FromResult(rerr); }).GetAwaiter().GetResult();
                        Console.WriteLine($"after-swap restarted={(restarted ? "true" : "false")} status={line ?? "none"}");
                        return 0;
                    }
                case "--update-ui":
                    {
                        // tests: Check for updates clicked headless (feed stubbed by FANCURVE_UPDATE_FEED, never the network in
                        // tests); --with-start-check first starts the window's start check, then clicks while it runs (v1.0.0 cause);
                        // --app-start: the real start path instead (v1.0.1 cause): no synchronization context set (the app builds the
                        // window before app.Run), the start check posted as the constructor posts it, no click, the window never shown
                        bool appStart = args.Contains("--app-start");
                        if (Application.Current == null) new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
                        var disp = System.Windows.Threading.Dispatcher.CurrentDispatcher;
                        if (!appStart) System.Threading.SynchronizationContext.SetSynchronizationContext(new System.Windows.Threading.DispatcherSynchronizationContext(disp));
                        var w = new MainWindow(cfg, true, false) { updateTrail = new List<string>() };
                        void Pump()
                        {
                            var f = new System.Windows.Threading.DispatcherFrame();
                            disp.BeginInvoke(System.Windows.Threading.DispatcherPriority.Background, new Action(() => f.Continue = false));
                            System.Windows.Threading.Dispatcher.PushFrame(f);
                        }
                        bool startRunning = false;
                        if (appStart) w.PostCheck(() => w.CheckUpdates(false));
                        else if (args.Contains("--with-start-check")) { _ = w.CheckUpdates(false); startRunning = w.updateCheck != null && !w.updateCheck.IsCompleted; }
                        bool enabledAtClick = w.updateBtn.IsEnabled;
                        if (!appStart) w.updateBtn.RaiseEvent(new RoutedEventArgs(System.Windows.Controls.Primitives.ButtonBase.ClickEvent));
                        var sw = System.Diagnostics.Stopwatch.StartNew();
                        while (sw.ElapsedMilliseconds < 40000 && (w.updateCheck == null || !w.updateCheck.IsCompleted || w.updateTrail.Count == 0 || w.updateTrail[w.updateTrail.Count - 1] == CheckingText))
                        { Pump(); System.Threading.Thread.Sleep(10); }
                        Pump();
                        foreach (var t in w.updateTrail) Console.WriteLine("status " + t);
                        Console.WriteLine("label " + w.updateText.Text);
                        Console.WriteLine($"button enabled-at-click={(enabledAtClick ? "true" : "false")} start-check-running={(startRunning ? "true" : "false")} install={(w.installBtn.Visibility == Visibility.Visible ? "shown" : "hidden")} install-name=\"{AutomationProperties.GetName(w.installBtn)}\"");
                        var last = w.updateTrail.Count > 0 ? w.updateTrail[w.updateTrail.Count - 1] : "";
                        w.Close();
                        return last.Length > 0 && last != CheckingText && w.updateText.Text == last ? 0 : 1;
                    }
                case "--render":
                    {
                        string png = Opt("--render"), theme = (Opt("--theme") ?? "system").ToLowerInvariant();
                        if (string.IsNullOrWhiteSpace(png) || (theme != "dark" && theme != "light" && theme != "system"))
                        { Console.Error.WriteLine("usage: --render <png> [--config <json>] [--theme dark|light|system] [--width <px>] [--live <C>:<rpm>] [--stats <cpu>,<gpu>,<cpu watts>,<rpm>[,<room>]] [--section <name>] [--header <fan header>]"); return 2; }
                        int width = int.TryParse(Opt("--width"), out var wd) && wd >= 360 ? wd : 640;
                        RenderExpand = args.Any(a => a == "--expand");
                        // --section draws one Settings section; the render width sizes the panel (not under --ui-probe, which
                        // drives the Settings controls at the page width)
                        RenderSection = Opt("--section")?.ToLowerInvariant();
                        RenderHeader = Opt("--header");
                        RenderWidth = Opt("--ui-probe") == null ? width : 0;
                        RenderDashboard = !RenderExpand;
                        RenderLive = Opt("--live");
                        RenderStats = Opt("--stats");
                        // --scale 100|150 (default 150): the display scaling the PNG is drawn at (96 or 144 dpi)
                        RenderDpi = Opt("--scale") == "100" ? 96 : 144;
                        if (Opt("--ui-probe") is string uiOut)
                        {
                            // the probe saves an edit: only to a --config copy, never to the config found next to the app
                            if (Opt("--config") == null) { Console.Error.WriteLine("--ui-probe needs --config <a scratch copy>; it never writes the live fan-curve.json"); return 2; }
                            return UiProbe(cfg, uiOut);
                        }
                        if (Opt("--close-trace") is string traceOut) return CloseTrace(cfg, traceOut, width);
                        return Render(cfg, png, theme, width);
                    }
                case "--design-probe":
                    {
                        // --design-probe <dir> [--config <json>] [--theme dark|light|system] [--width <px>]: the design receipt, headless
                        // and offscreen (never shown, nothing saved): dashboard.png, settings.png (the Settings panel open) and
                        // close-trace.json (every card grid pass while Settings closes; exit 1 on a one-column pass at 700 px or more); not the --render --ui-probe editor check
                        string dir = args.Length > 1 && !args[1].StartsWith("--", StringComparison.Ordinal) ? args[1] : null;
                        string theme = (Opt("--theme") ?? "dark").ToLowerInvariant();
                        if (dir == null || (theme != "dark" && theme != "light" && theme != "system"))
                        { Console.Error.WriteLine("usage: --design-probe <dir> [--config <json>] [--theme dark|light|system] [--width <px>]"); return 2; }
                        Directory.CreateDirectory(dir);
                        int width = int.TryParse(Opt("--width"), out var uw) && uw >= 360 ? uw : 900;
                        RenderSection = null; RenderLive = null; RenderStats = null; RenderWidth = width;
                        RenderExpand = false; RenderDashboard = true;
                        int rc = Render(cfg, Path.Combine(dir, "dashboard.png"), theme, width);
                        if (rc != 0) return rc;
                        RenderExpand = true; RenderDashboard = false;
                        rc = Render(cfg, Path.Combine(dir, "settings.png"), theme, width);
                        if (rc != 0) return rc;
                        return CloseTrace(cfg, Path.Combine(dir, "close-trace.json"), width);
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

        // --render <png> --close-trace <json> --width <px>: Settings opened and closed headless, never shown. The page is
        // <px> wide with the panel closed; opening always widens it by the panel (PanelWidth of the page plus the panel, a superset of the real app),
        // closing gives that width back while the panel stays shown as during its slide-out, then the slide ends. Every
        // StatGrid arrange pass goes to <json> as {phase, page, cols, width, cards}: phases open, close (slide running)
        // and idle. Exit 1 when a pass draws one column at a page of 700 px or more, else 0; exit 2 (unmeasured, never a
        // pass) when the close or the idle phase recorded no arrange pass or a pass held no card: no grid was laid out there.
        public static int CloseTrace(string cfg, string outJson, int width)
        {
            if (Application.Current == null) new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
            int wide = (int)Math.Round(width + PanelWidth(width + PanelWidth(width)));
            RenderDashboard = true; RenderExpand = false; RenderSlide = true; RenderWidth = wide;
            LayoutTrace = new List<TracePass>();
            var w = new MainWindow(cfg, true, false);
            var root = (FrameworkElement)w.Content;
            void Lay(string phase, double page)
            {
                TracePhase = phase; TracePage = page;
                for (int i = 0; i < 3; i++)
                {
                    root.Measure(new Size(page, 1200));
                    root.Arrange(new Rect(0, 0, page, 1200));
                    root.UpdateLayout();
                }
                // one more arrange of every shown stat grid: the settled layout of the phase is recorded even when the
                // passes above found nothing to redo
                foreach (var g in Grids(root)) g.InvalidateArrange();
                root.UpdateLayout();
            }
            IEnumerable<StatGrid> Grids(DependencyObject d)
            {
                for (int i = 0; i < VisualTreeHelper.GetChildrenCount(d); i++)
                {
                    var ch = VisualTreeHelper.GetChild(d, i);
                    // only grids that draw: a hidden or collapsed branch (the dashboard collapsed) is never forced to arrange,
                    // so a phase with no shown grid records no pass and the run is unmeasured (exit 2), never a pass
                    if (ch is UIElement u && u.Visibility != Visibility.Visible) continue;
                    if (ch is StatGrid sg) yield return sg;
                    foreach (var x in Grids(ch)) yield return x;
                }
            }
            Lay("closed", width);
            w.ShowView(true);
            Lay("open", wide);
            w.widened = wide - width;
            w.ShowView(false);
            RenderWidth = width;
            Lay("close", width);
            w.EndClose();
            Lay("idle", width);
            var trace = LayoutTrace; LayoutTrace = null; RenderSlide = false;
            bool bad = trace.Any(t => t.cols == 1 && t.page >= 700);
            int closePasses = trace.Count(t => t.phase == "close" && t.cards > 0), idlePasses = trace.Count(t => t.phase == "idle" && t.cards > 0);
            bool unmeasured = closePasses == 0 || idlePasses == 0 || trace.Any(t => t.cards == 0);
            File.WriteAllText(Path.GetFullPath(outJson), System.Text.Json.JsonSerializer.Serialize(new { width, wide, push = w.panelPush, passes = trace, closePasses, idlePasses, unmeasured, oneColumn = bad }));
            if (unmeasured) { Console.Error.WriteLine($"--close-trace unmeasured: close {closePasses} and idle {idlePasses} stat grid passes with cards"); return 2; }
            return bad ? 1 : 0;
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
            w.renderDark = dark;
            if (RenderStats != null)
            {
                // Room (est.) keeps the estimate from the config and ambient.json when the 5th value is absent
                var sv = RenderStats.Split(',');
                if (sv.Length == 4 || sv.Length == 5)
                {
                    SetStat(w.cpuText, Shown.Temp(sv[0]), "°C"); SetStat(w.gpuText, Shown.Temp(sv[1]), "°C");
                    if (double.TryParse(sv[2], NumberStyles.Float, CultureInfo.InvariantCulture, out var pw)) { w.powerOverride = pw; w.UpdatePowerStat(); } SetStat(w.rpmText, Shown.Whole(sv[3]), "rpm");
                    if (sv.Length == 5) SetStat(w.roomText, Shown.Temp(sv[4]), "°C");
                }
            }
            w.ApplyBands();
#pragma warning disable WPF0001
            // the app-level theme too: a headless window is never shown, so its controls resolve the app's dictionaries
            if (theme == "dark") { w.ThemeMode = ThemeMode.Dark; Application.Current.ThemeMode = ThemeMode.Dark; }
            else if (theme == "light") { w.ThemeMode = ThemeMode.Light; Application.Current.ThemeMode = ThemeMode.Light; }
#pragma warning restore WPF0001
            w.ApplyThemeTokens(dark);
            var root = (FrameworkElement)w.Content;
            // the page fill of the asked theme from the Tokens (the app-level Fluent key follows the OS theme headless)
            var bg = new SolidColorBrush(dark ? Tokens.PageDark : Tokens.PageLight);
            if (root is Panel panel) panel.Background = bg;
            w.PaintPanel(dark);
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
            w.WriteFormBounds(root, png + ".form.json");
            w.WriteRenderUi(png + ".ui.json");
            // tests: the CPU temp driver line and button as drawn (states mocked with FANCURVE_PAWNIO_STUB/VERSION/FEED) and
            // every text of the window (labels, combo items, buttons, names, tooltips), one per line
            File.WriteAllText(png + ".driver.json", System.Text.Json.JsonSerializer.Serialize(new
            {
                note = w.driverText.Text,
                button = w.driverBtn.Visibility == Visibility.Visible ? AutomationProperties.GetName(w.driverBtn) : "",
                buttonVisible = w.driverBtn.Visibility == Visibility.Visible,
                sourceVisible = w.srcBlockRef?.Visibility == Visibility.Visible,
            }));
            var allText = new List<string>(); CollectTexts(root, allText);
            File.WriteAllLines(png + ".alltext.txt", allText);
            // tests: every shown text cut short (ellipsis or past its box) and every control cut by its parent: <png>.clip.json
            File.WriteAllText(png + ".clip.json", System.Text.Json.JsonSerializer.Serialize(ClipReport(root, width, dpi: RenderDpi)));
            // tests: the dashboard's per-header view (curves card per driven header, legacy rpm chart and Fan card hidden)
            File.WriteAllText(png + ".fans.json", System.Text.Json.JsonSerializer.Serialize(w.FansReport()));

            double h = Math.Ceiling(root.ActualHeight);
            double dpi = RenderDpi;
            var rtb = new System.Windows.Media.Imaging.RenderTargetBitmap((int)Math.Ceiling(width * dpi / 96), (int)Math.Ceiling(h * dpi / 96), dpi, dpi, PixelFormats.Pbgra32);
            rtb.Render(root);
            // every visible text's contrast as drawn in this theme (D2 probe input): <png>.contrast.json
            File.WriteAllText(png + ".contrast.json", System.Text.Json.JsonSerializer.Serialize(ContrastReport(root, rtb)));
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
            string bandOf(TextBlock t) => w.statBands.TryGetValue(t, out var b) ? b.ToString().ToLowerInvariant() : "none";
            Console.WriteLine($"render-info height={Math.Round(rtb.PixelHeight * 96.0 / dpi)} settings={(RenderExpand ? "open" : "closed")} cpu=\"{StatText(w.cpuText)}\" gpu=\"{StatText(w.gpuText)}\"" +
                $" power=\"{StatText(w.powerText)}\" fan=\"{StatText(w.rpmText)}\" room=\"{StatText(w.roomText)}\"" +
                $" bands=\"cpu:{bandOf(w.cpuText)} gpu:{bandOf(w.gpuText)} power:{bandOf(w.powerText)} fan:{bandOf(w.rpmText)} room:{bandOf(w.roomText)}\"" +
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
            BuildTrayProfile(menu);
            tray.DoubleClick += (s, e) => ShowFromTray();
            UpdateTray();
        }

        void UpdateTray()
        {
            if (tray == null) return;
            // the tray tip says the same friendly word as the pill (PillWord), never the raw TaskState name
            string st = PillWord(task.Running ? "Running" : task.State);
            string tip = quitAfter ? "Fan curve: closing once the fan task is done" : "Fan curve: " + st + TrayProfileWord();
            tray.Text = tip.Length > 63 ? ("Fan curve: " + st).Length > 63 ? "Fan curve" : "Fan curve: " + st : tip;
            trayOn.Enabled = !actionBusy && task.CanToggle && !task.Running;
            trayOff.Enabled = !actionBusy && task.Running;
        }

        static void CollectTexts(DependencyObject d, List<string> o)
        {
            if (d is TextBlock tb && !string.IsNullOrEmpty(tb.Text)) o.Add(tb.Text);
            if (d is TextBox tx && !string.IsNullOrEmpty(tx.Text)) o.Add(tx.Text);
            if (d is ContentControl cc && cc.Content is string cs) o.Add(cs);
            if (d is HeaderedContentControl hc && hc.Header is string hs) o.Add(hs);
            if (d is FrameworkElement fe)
            {
                var n = AutomationProperties.GetName(fe); if (!string.IsNullOrEmpty(n)) o.Add(n);
                if (fe.ToolTip is string tt) o.Add(tt);
            }
            foreach (var c in LogicalTreeHelper.GetChildren(d)) if (c is DependencyObject cd) CollectTexts(cd, o);
        }

        static string SourceLine(SourceInfo s)
        {
            // an older config's extra source is named only when it is on; the default (off) adds nothing
            string hw = string.Equals(s.HwInfo, "true", StringComparison.OrdinalIgnoreCase) ? ", older extra source on" : "";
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

        // Exit while the fan task is being turned on, off or restarted waits for that to finish (each step has its limit): its
        // helper ends with the app, and it is what puts the fan back to auto. now: Windows is shutting down, no waiting
        bool quitAfter;
        void ExitApp(bool now = false)
        {
            if (exiting) return;
            if (actionBusy && !now) { quitAfter = true; Hide(); UpdateTray(); return; }
            exiting = true;
            timer?.Stop(); trimTimer?.Stop(); tgtTimer?.Stop();
            UnregisterProfileHotkey();
            if (tray != null) { tray.Visible = false; tray.Dispose(); }
            Close();
            Application.Current?.Shutdown();
        }

        protected override void OnClosing(CancelEventArgs e)
        {
            SaveTarget();   // a "Keep CPU under" change still waiting is saved before the window hides or the app ends
            if (!exiting && !headless)
            {
                e.Cancel = true;
                Hide();
                if (!hintShown && tray != null)
                {
                    tray.ShowBalloonTip(Tokens.BalloonMs, "Fan Curve", "Still running in the tray. Right-click the icon for on, off and exit.", WF.ToolTipIcon.None);
                    hintShown = true;
                }
                return;
            }
            base.OnClosing(e);
        }
    }
}
