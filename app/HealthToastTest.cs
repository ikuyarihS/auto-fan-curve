using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;

namespace FanCurveApp
{
    // FanCurveApp.exe --toast-test: the cooling-check toast record (v1.2.2, NOTE 2) without a window or a tray. It runs
    // MainWindow.PlanToasts, the same step ToastNewHealth takes each refresh (canToast = the tray exists), in the order the
    // window runs it: the first refresh in the constructor before BuildTray, then the timer refreshes after it. Exit 0 =
    // every check passed; 1 = a check failed (each printed).
    public static class HealthToastTest
    {
        public static int Run(string[] args)
        {
            int checks = 0, fails = 0;
            void Check(bool ok, string what) { checks++; if (!ok) fails++; Console.WriteLine((ok ? "PASS " : "FAIL ") + what); }
            var warn = new HealthItem { Id = "fan-wear:CPU Optional Fan", Kind = "fan-wear", Target = "CPU Optional Fan", Message = "CPU Optional Fan spins 14% slower than its baseline.", Since = "2026-12-13T22:10:00", Level = "warn" };
            var items = new List<HealthItem> { warn };
            string dir = Path.Combine(Path.GetTempPath(), "fancurve-toast-test-" + Guid.NewGuid().ToString("N"));
            Directory.CreateDirectory(dir);
            string path = Path.Combine(dir, "fan-health-toasted.json");
            try
            {
                // 1 a warning raised while the app was closed: nothing recorded yet
                var rec = MainWindow.ReadToasted(path);
                var p0 = MainWindow.PlanToasts(items, rec, false);
                Check(p0.Fresh.Count == 0 && p0.Next == null, "start, before the tray: no toast and nothing recorded as toasted");
                Check(!File.Exists(path), "start, before the tray: fan-health-toasted.json not written");
                var p1 = MainWindow.PlanToasts(items, rec, true);
                Check(p1.Fresh.Count == 1 && p1.Fresh[0].Id == warn.Id, "first refresh with the tray: the warning toasts once (" + p1.Fresh.Count + " toast)");
                Check(p1.Next != null && p1.Next.TryGetValue(warn.Id, out var s1) && s1 == warn.Since, "first refresh with the tray: recorded as toasted with its since");
                File.WriteAllText(path, System.Text.Json.JsonSerializer.Serialize(p1.Next));
                rec = p1.Next;
                var p2 = MainWindow.PlanToasts(items, rec, true);
                Check(p2.Fresh.Count == 0 && p2.Next == null, "next refresh: no second toast, the record unchanged");
                // 2 the app started again with the same warning: the record read back, no toast before or after the tray
                var back = MainWindow.ReadToasted(path);
                var p3 = MainWindow.PlanToasts(items, back, false); var p4 = MainWindow.PlanToasts(items, back, true);
                Check(p3.Fresh.Count == 0 && p4.Fresh.Count == 0 && p4.Next == null, "restart with the same warning already toasted: no toast");
                // 3 raised anew (a new since): toasts again; cleared: the record drops it, no toast
                var again = new List<HealthItem> { new HealthItem { Id = warn.Id, Kind = warn.Kind, Target = warn.Target, Message = warn.Message, Since = "2026-12-14T09:00:00", Level = "warn" } };
                var p5 = MainWindow.PlanToasts(again, back, true);
                Check(p5.Fresh.Count == 1 && p5.Next[warn.Id] == "2026-12-14T09:00:00", "raised anew (new since): toasts once more");
                var p6 = MainWindow.PlanToasts(new List<HealthItem>(), p5.Next, true);
                Check(p6.Fresh.Count == 0 && p6.Next != null && p6.Next.Count == 0, "cleared: no toast, the record emptied");
                // 4 a corrupt record reads as empty (the warning toasts once the tray exists)
                File.WriteAllText(path, "{ not json");
                var bad = MainWindow.ReadToasted(path);
                Check(bad.Count == 0 && MainWindow.PlanToasts(items, bad, true).Fresh.Count == 1, "corrupt fan-health-toasted.json: read as empty, the warning toasts");
            }
            finally { try { Directory.Delete(dir, true); } catch { } }
            Console.WriteLine(fails == 0 ? "toast-test: " + checks + " checks passed" : "toast-test: " + fails + " of " + checks + " checks failed");
            return fails == 0 ? 0 : 1;
        }
    }
}