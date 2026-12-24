using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.Json.Nodes;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;

namespace FanCurveApp
{
    // FanCurveApp.exe --target-test: the dashboard's "Keep CPU under" control (v1.2.5) on temp copies of a config, the real
    // window built headless (never shown), its real buttons clicked and its real timer waited for. Exit 0 = every check
    // passed; 1 = a check failed (each printed). tests/target.tests.ps1 runs it.
    public sealed partial class MainWindow
    {
        const string TargetTestConfig = "{\"backend\":\"auto\",\"intervalSec\":3,\"avgSamples\":4,\"hysteresisC\":3,\"minRpm\":2600,\"maxRpm\":5000,\"fallbackRpm\":4000,"
            + "\"curve\":[[50,2600],[60,3000],[74,4000],[86,5000]],\"cpuTargetC\":66,\"gpuTargetC\":67,\"note\":\"caf\u00E9 1.50\",\"big\":1.50,"
            + "\"profiles\":{\"Night\":{\"cpuTargetC\":88,\"mine\":[1,2.0],\"case\":{\"shiftC\":5,\"maxPct\":45}}},\"after\":{\"x\":null}}";

        internal static int TargetTest()
        {
            int checks = 0, fails = 0;
            void Check(bool ok, string what) { checks++; if (!ok) fails++; Console.WriteLine((ok ? "PASS " : "FAIL ") + what); }
            string root = Path.Combine(Path.GetTempPath(), "fancurve-target-test-" + Guid.NewGuid().ToString("N"));
            int n = 0;
            string NewCfg(string json = TargetTestConfig, string control = null)
            {
                string d = Path.Combine(root, "c" + ++n); Directory.CreateDirectory(d);
                string p = Path.Combine(d, "fan-curve.json"); File.WriteAllText(p, json);
                if (control != null) File.WriteAllText(Path.Combine(d, "fan-control.json"), control);
                return p;
            }
            JsonObject Read(string p) => (JsonObject)JsonNode.Parse(File.ReadAllText(p));
            // the dispatcher runs for ms; returns how many times the file changed on disk meanwhile
            int Run(string p, int ms)
            {
                int writes = 0; var last = File.GetLastWriteTimeUtc(p);
                var until = DateTime.UtcNow.AddMilliseconds(ms);
                while (DateTime.UtcNow < until)
                {
                    var f = new System.Windows.Threading.DispatcherFrame();
                    System.Windows.Threading.Dispatcher.CurrentDispatcher.BeginInvoke(System.Windows.Threading.DispatcherPriority.Background, new Action(() => f.Continue = false));
                    System.Windows.Threading.Dispatcher.PushFrame(f);
                    var now = File.GetLastWriteTimeUtc(p); if (now != last) { writes++; last = now; }
                    System.Threading.Thread.Sleep(5);
                }
                return writes;
            }
            MainWindow Open(string p)
            {
                var w = new MainWindow(p, true, false);
                var e = (FrameworkElement)w.Content; e.Measure(new Size(900, 6000)); e.Arrange(new Rect(0, 0, 900, 3000)); e.UpdateLayout();
                return w;
            }
            // the file is the one before with only this profile's cpuTargetC changed (body = the whole entry expected when new)
            bool OnlyTarget(JsonObject before, JsonObject after, string name, double v, JsonObject body = null)
            {
                var want = (JsonObject)before.DeepClone();
                if (!(want["profiles"] is JsonObject ps)) want["profiles"] = ps = new JsonObject();
                if (ps[name] == null) ps[name] = body?.DeepClone();
                ps[name]["cpuTargetC"] = v;
                return JsonNode.DeepEquals(want, after);
            }
            int wait = Tokens.TargetSaveMs + 500, typeWait = Tokens.TargetTypeMs + 500;
            string Tip(MainWindow w, int k) => w.profSegs[k].ToolTip as string ?? "";
            try
            {
                // 1 a burst of clicks on a built-in with no entry in the file: every view at once, one write, the whole body kept
                var p = NewCfg(); var was = Read(p); var w = Open(p);
                Check(w.tgtBox.Value == 75 && w.tgtProfText.Text.Contains("Balanced"), "the row shows the running profile's 75 C and names Balanced");
                for (int i = 0; i < 4; i++) w.tgtBox.Click(-1);
                Check(w.cpuKeepText.Text.Contains("71") && Tip(w, 2).Contains("CPU 71 ") && w.edTargetBox.Value == 71, "right after 4 clicks, before the save: gauge, tooltip and profile editor say 71 (" + w.cpuKeepText.Text + " / " + w.edTargetBox.Value + ")");
                Check(JsonNode.DeepEquals(was, Read(p)), "nothing is written while the clicks still come");
                int writes = Run(p, wait);
                Check(writes == 1, "burst: 4 clicks = 1 write (got " + writes + ")");
                Check(OnlyTarget(was, Read(p), "Balanced", 71, Profiles.BuiltIn("Balanced")), "one-key save: only cpuTargetC of Balanced changed, every other key and value stays");
                Check(w.tgtSayRow.Visibility != Visibility.Visible && w.tgtBox.Value == 71 && w.edDelete.IsEnabled, "after the save: no error, 71 stays, the editor offers Reset to built-in");
                w.tgtBox.Click(-1); w.tgtBox.Click(1);
                Check(Run(p, wait) == 0, "down and up again: nothing to save, nothing written");
                foreach (var b in new[] { "Cool", "Game", "Quiet" })
                {
                    p = NewCfg(control: "{\"pin\":\"" + b + "\"}"); was = Read(p); w = Open(p); double v0 = w.tgtBox.Value;
                    w.tgtBox.Click(1); Run(p, wait);
                    Check(OnlyTarget(was, Read(p), b, v0 + 1, Profiles.BuiltIn(b)), "built-in body kept: " + b + " " + v0 + " -> " + (v0 + 1) + " with its fan shifts, limits and learn bounds");
                }
                // 2 a profile with its own entry (any spelling of its key): its other keys stay, no second spelling
                p = NewCfg(control: "{\"pin\":\"night\"}"); was = Read(p); w = Open(p);
                w.tgtBox.Click(-1); Run(p, wait);
                Check(OnlyTarget(was, Read(p), "Night", 87), "custom profile: 88 -> 87, its own other keys kept");
                p = NewCfg("{\"curve\":[[50,2600],[86,5000]],\"minRpm\":2600,\"maxRpm\":5000,\"profiles\":{\"balanced\":{\"CPUTargetC\":70,\"learnUpPct\":3}}}"); w = Open(p);
                double shown0 = w.tgtBox.Value; w.tgtBox.Click(1); Run(p, wait);
                var bal = (JsonObject)Read(p)["profiles"]["balanced"];
                Check(shown0 == 70 && bal.Count == 2 && (double)bal["CPUTargetC"] == 71 && (double)bal["learnUpPct"] == 3, "a key spelled CPUTargetC (the script reads it) is changed in place: " + bal.ToJsonString());
                // 3 typing: taken without Enter once it stands, "7" on the way is not, limits 40 to 95, text is refused
                p = NewCfg(); w = Open(p); was = Read(p);
                var tb = (TextBox)typeof(NumberBox).GetField("box", System.Reflection.BindingFlags.NonPublic | System.Reflection.BindingFlags.Instance).GetValue(w.tgtBox);
                tb.Text = "7"; writes = Run(p, typeWait);
                Check(writes == 0 && tb.Text == "7", "typed 7: not saved, the text stays");
                tb.Text = "72"; Run(p, typeWait + wait);
                Check((double?)Read(p)["profiles"]?["Balanced"]?["cpuTargetC"] == 72, "typed 72 without Enter: saved");
                w.tgtBox.Type("200"); Run(p, wait); Check((double)Read(p)["profiles"]["Balanced"]["cpuTargetC"] == 95, "typed 200 and Enter: 95, the highest");
                w.tgtBox.Click(1); Check(w.tgtBox.Value == 95, "+ stops at 95");
                w.tgtBox.Type("3"); w.tgtBox.Click(-1); Run(p, wait); Check((double)Read(p)["profiles"]["Balanced"]["cpuTargetC"] == 40, "- stops at 40");
                w.tgtBox.Type("abc"); writes = Run(p, wait);
                Check(writes == 0 && w.tgtBox.Error.StartsWith("Not a number") && w.tgtBox.Text == "abc" && w.tgtSayRow.Visibility == Visibility.Visible && w.tgtSay.Text == w.tgtBox.Error, "typed abc: refused beside the box, nothing saved");
                // 4 the profile switches while a change waits: it goes to the profile it was typed for
                p = NewCfg(); was = Read(p); w = Open(p);
                w.tgtBox.Click(1); w.PickProfile("Quiet");
                Check(w.tgtBox.Value == 85 && w.tgtProfText.Text.Contains("Quiet"), "switch while waiting: the box shows Quiet 85 (" + w.tgtBox.Value + ")");
                Run(p, wait);
                Check(OnlyTarget(was, Read(p), "Balanced", 76, Profiles.BuiltIn("Balanced")), "switch while waiting: 76 went to Balanced, Quiet has no entry");
                p = NewCfg(); was = Read(p); w = Open(p);
                w.tgtBox.Click(1);
                File.WriteAllText(Path.Combine(Path.GetDirectoryName(p), "fan-auto.json"), "{\"profile\":\"Game\",\"profileWhy\":\"auto: cs2.exe is running\"}");
                w.RefreshProfiles(); Run(p, wait);
                Check(w.tgtProfText.Text.Contains("Game") && OnlyTarget(was, Read(p), "Balanced", 76, Profiles.BuiltIn("Balanced")), "Auto picks Game while a change waits: saved to Balanced, the row now names Game");
                w.tgtBox.Click(-1); Run(p, wait); Check((double)Read(p)["profiles"]["Game"]["cpuTargetC"] == 74, "the profile Auto picked is the one that is changed next");
                // 5 a failed save: said beside the control, the number that is really in the file shown
                p = NewCfg(); w = Open(p); was = Read(p);
                using (new FileStream(p, FileMode.Open, FileAccess.Read, FileShare.Read)) { w.tgtBox.Click(1); w.tgtBox.Click(1); Run(p, wait); }
                Check(w.tgtSayRow.Visibility == Visibility.Visible && w.tgtSay.Text == "Not saved: another program is using fan-curve.json. Balanced stays at 75 \u00B0C." && w.tgtBox.Value == 75 && w.edTargetBox.Value == 75 && w.cpuKeepText.Text.Contains("75"), "failed save (file in use): " + w.tgtSay.Text + " box " + w.tgtBox.Value);
                Check(JsonNode.DeepEquals(was, Read(p)) && Directory.GetFiles(Path.GetDirectoryName(p), "*.tmp").Length == 0, "failed save: the file is untouched, no temp file left");
                w.tgtBox.Click(1); Check(w.tgtSayRow.Visibility != Visibility.Visible, "the next change clears the message"); Run(p, wait);
                Check((double)Read(p)["profiles"]["Balanced"]["cpuTargetC"] == 76, "and is saved once the file is free");
                using (new FileStream(p, FileMode.Open, FileAccess.Read, FileShare.None)) { w.tgtBox.Click(-1); Run(p, wait + 2200); Check(w.tgtBox.Value == 76 && w.tgtSay.Text.StartsWith("Not saved"), "failed save, the file not even readable: the last number read (76), never a built-in's (" + w.tgtBox.Value + ")"); }
                p = NewCfg(); w = Open(p); File.SetAttributes(p, FileAttributes.ReadOnly);
                w.tgtBox.Click(1); Run(p, wait); File.SetAttributes(p, FileAttributes.Normal);
                Check(w.tgtSay.Text.Contains("read-only") && w.tgtBox.Value == 75, "failed save (read-only): " + w.tgtSay.Text);
                // 6 unsaved edits in Settings: neither lost nor written, the editor shows the new number
                p = NewCfg(); was = Read(p); w = Open(p);
                var up = w.edForm.Children.OfType<FrameworkElement>().SelectMany(Boxes).First(b => b.Field.Label == "Learn up to");
                up.Click(1); w.sliders["$.hysteresisC"].Value = 5; w.swProcs.Text = "mygame";
                w.tgtBox.Click(-1); Run(p, wait);
                Check(up.Value == 11 && w.edWork["learnUpPct"].GetValue<double>() == 11 && w.edStatus.Text.Contains("Not saved yet") && w.swProcs.Text == "mygame" && w.sliders["$.hysteresisC"].Value == 5 && w.edForm.IsAncestorOf(up), "Settings edits kept: learn up 11, games and hysteresis 5 still unsaved");
                Check(w.edTargetBox.Value == 74 && OnlyTarget(was, Read(p), "Balanced", 74, Profiles.BuiltIn("Balanced")), "none of them written; the editor shows 74");
                w.SaveEditor();
                Check((double)Read(p)["profiles"]["Balanced"]["cpuTargetC"] == 74 && (double)Read(p)["profiles"]["Balanced"]["learnUpPct"] == 11, "Save profile then keeps both: 74 and learn up 11");
                w.edTargetBox.Click(1); w.SaveEditor(); Check(w.tgtBox.Value == 75, "a target saved in the editor shows on the dashboard");
                // 7 closing with a change waiting saves it
                p = NewCfg(); w = Open(p); w.tgtBox.Click(1); w.Close();
                Check((double?)Read(p)["profiles"]?["Balanced"]?["cpuTargetC"] == 76, "a change waiting when the window closes is saved");
                // 8 Settings, Tuning: the Target mode group only with "mode": "target"; the keys stay in the file
                bool Group(MainWindow x) => x.settingsPanel.Children.OfType<TextBlock>().Any(t => t.Text == TargetGroup);
                p = NewCfg(); w = Open(p);
                Check(!Group(w) && !w.sliders.ContainsKey("$.cpuTargetC") && !w.sliders.ContainsKey("$.gpuTargetC"), "no \"mode\": the Target mode fields are hidden");
                w.sliders["$.hysteresisC"].Value = 5; w.Save().GetAwaiter().GetResult();
                Check((double)Read(p)["hysteresisC"] == 5 && (double)Read(p)["cpuTargetC"] == 66 && (double)Read(p)["gpuTargetC"] == 67, "a Save there keeps cpuTargetC and gpuTargetC in the file");
                p = NewCfg(TargetTestConfig.Replace("\"cpuTargetC\":66", "\"cpuTargetC\":120")); w = Open(p); w.sliders["$.hysteresisC"].Value = 5; w.Validate();
                Check(w.errorCount == 0 && w.saveBtn.IsEnabled, "a hidden target out of range does not block Save");
                p = NewCfg(TargetTestConfig.Replace("\"backend\"", "\"mode\":\" Target \",\"backend\"")); w = Open(p);
                Check(Group(w) && w.sliders.ContainsKey("$.cpuTargetC") && w.sliders.ContainsKey("$.targetMarginC") && w.sliders["$.cpuTargetC"].Value == 66, "\"mode\": \"target\": every Target mode field shows");
                Check(w.tgtHint.Text.Contains("66"), "and the dashboard says target mode has its own number");
                File.WriteAllText(p, TargetTestConfig.Replace("\"backend\"", "\"mode\":\"curve\",\"backend\"")); w.ShowView(false); w.ShowView(true);
                Check(!Group(w), "\"mode\" edited in the file: the group goes when Settings opens again");
            }
            catch (Exception ex) { Check(false, "error: " + ex); }
            finally { try { Directory.Delete(root, true); } catch { } }
            Console.WriteLine(fails == 0 ? "target-test: " + checks + " checks passed" : "target-test: " + fails + " of " + checks + " checks failed");
            return fails == 0 ? 0 : 1;
        }
        static IEnumerable<NumberBox> Boxes(DependencyObject d)
        {
            if (d is NumberBox nb) { yield return nb; yield break; }
            foreach (var c in LogicalTreeHelper.GetChildren(d)) if (c is DependencyObject x) foreach (var b in Boxes(x)) yield return b;
        }
    }
}
